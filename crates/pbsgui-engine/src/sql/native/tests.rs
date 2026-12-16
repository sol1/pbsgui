use super::*;
#[test]
fn relay_mapping_must_match_the_physical_sql_host_before_backups_start() {
    assert!(validate_relay_host("DB02", "db02.example.test").is_ok());
    assert!(validate_relay_host("DB02", "DB01").is_err());
    assert!(validate_relay_host("DB02", "").is_err());
}
#[test]
fn pending_recovery_allows_reviewed_certificate_updates_but_never_retargets_backups() {
    let old:SqlConnection=serde_json::from_value(json!({"id":"fixture","name":"SQL","server":"DB01","port":1433,"auth":{"kind":"sql_login","username":"pbsBackupUser"},"failover_cluster":false,"relay_agent":null,"trust_server_certificate":{"sha256":"a".repeat(64)},"replicas":[{"server":"DB02","port":1433,"trust_server_certificate":{"sha256":"a".repeat(64)}}]})).unwrap();
    let source = old.replicas[0].clone();
    let mut new = old.clone();
    new.name = "Renamed profile".into();
    new.trust_server_certificate = Some(pbsgui_ipc::SqlCertificateTrust {
        sha256: "b".repeat(64),
    });
    new.replicas[0].trust_server_certificate = new.trust_server_certificate.clone();
    assert!(recovery_compatible(&old, &new));
    assert_eq!(
        recovery_target(&new, &source).trust_server_certificate,
        new.trust_server_certificate
    );
    let mut changed = new.clone();
    changed.server = "other-server".into();
    assert!(!recovery_compatible(&old, &changed));
    let mut changed = new.clone();
    changed.port = Some(1434);
    assert!(!recovery_compatible(&old, &changed));
    let mut changed = new.clone();
    changed.auth = pbsgui_ipc::SqlAuth::SqlLogin {
        username: "different-login".into(),
    };
    assert!(!recovery_compatible(&old, &changed));
    let mut changed = new;
    changed.replicas[0].relay_agent = Some("different-agent".into());
    assert!(!recovery_compatible(&old, &changed));
}
fn checked(bytes: &[u8], size: u64, hash: &str) -> VerifiedReader<std::io::Cursor<Vec<u8>>> {
    VerifiedReader {
        inner: std::io::Cursor::new(bytes.to_vec()),
        expected_size: size,
        expected_hash: hash.into(),
        hash: Sha256::new(),
        count: 0,
        done: false,
    }
}
#[test]
fn transfer_never_reports_eof_for_truncated_changed_or_extended_sql_files() {
    let bytes = b"complete native SQL backup fixture";
    let hash = format!("{:x}", Sha256::digest(bytes));
    let mut good = checked(bytes, bytes.len() as u64, &hash);
    let mut result = vec![];
    good.read_to_end(&mut result).unwrap();
    assert_eq!(result, bytes);
    for (value, size, digest) in [
        (bytes.as_slice(), bytes.len() as u64 + 1, hash.as_str()),
        (&bytes[..10], bytes.len() as u64, hash.as_str()),
        (bytes.as_slice(), bytes.len() as u64, "different-checksum"),
    ] {
        assert!(checked(value, size, digest)
            .read_to_end(&mut vec![])
            .is_err());
    }
}
#[test]
fn staging_paths_cannot_escape_or_cross_reparse_points() {
    let dir = tempfile::tempdir().unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    assert_eq!(
        confined(dir.path(), &format!("{id}.bak")).unwrap(),
        dir.path().canonicalize().unwrap().join(format!("{id}.bak"))
    );
    for name in [
        "../escape.bak",
        "../../config.json",
        "not-a-uuid.bak",
        &format!("{id}.pem"),
    ] {
        assert!(confined(dir.path(), name).is_err());
    }
    #[cfg(unix)]
    {
        let other = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(other.path(), dir.path().join("link")).unwrap();
        assert!(confined(&dir.path().join("link"), &format!("{id}.bak")).is_err());
    }
}
#[test]
fn pending_journal_requires_a_valid_signature_and_exact_operation_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pending.json");
    let value = serde_json::json!({"job":"fixture","operation":uuid::Uuid::new_v4().to_string()});
    std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    assert!(load::<Value>(&path).is_err());
    std::fs::write(&path, crate::signed::serialize(&value).unwrap()).unwrap();
    assert_eq!(load::<Value>(&path).unwrap().unwrap(), value);
    let mut envelope: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    envelope["data"] = json!("{\"job\":\"changed\"}");
    std::fs::write(&path, serde_json::to_vec(&envelope).unwrap()).unwrap();
    assert!(load::<Value>(&path).is_err());
}
#[test]
fn point_in_time_full_follows_primary_without_a_second_saved_connection() {
    let state = |role, preferred| State {
        role,
        preferred,
        simple: false,
        read_only: false,
        fork: "same-fork".into(),
        can_log: true,
    };
    let replicas = [state(Role::Secondary, true), state(Role::Primary, false)];
    assert_eq!(
        choose_candidate(&replicas, PlanKind::PointInTime, true),
        Some(1)
    );
    assert_eq!(
        choose_candidate(&replicas, PlanKind::PointInTime, false),
        Some(0)
    );
    assert_eq!(
        choose_candidate(&replicas, PlanKind::RestorePoints, true),
        Some(0)
    );
    assert_eq!(
        choose_candidate(&replicas[..1], PlanKind::PointInTime, true),
        None
    );
    assert_eq!(
        choose_candidate(
            &[state(Role::Standalone, true)],
            PlanKind::PointInTime,
            true
        ),
        Some(0)
    );
}
#[test]
fn offline_staging_commands_quote_paths_and_restrict_share_writers() {
    let stage = SqlStaging {
        sql_path: r"\\DB01\PBSGuiSqlStaging$".into(),
        read_path: r"C:\SQL's staging".into(),
        databases: vec!["Orders".into()],
        log_backups: true,
        follow_primary: true,
        writer_identities: vec![r"DOMAIN\DB02$".into()],
    };
    let command = setup_commands(&stage);
    assert!(command.contains("SQL''s staging"));
    assert!(command.contains("-EncryptData $true"));
    assert!(command.contains(r"DOMAIN\DB02$"));
    assert!(!command.contains("Everyone"));
    assert!(!command.contains("-RemoteAddress Any"));
}
