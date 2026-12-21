//! Portable, password-encrypted application configuration and credential recovery.
use anyhow::{ensure, Context};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
const MAX: usize = 8 * 1024 * 1024;
const PENDING: &str = "configuration-restore.json";
const PASSWORD: &str = "configuration-restore-password";
pub static GATE: tokio::sync::RwLock<()> = tokio::sync::RwLock::const_new(());
pub fn writes_configuration(request: &pbsgui_ipc::Request) -> bool {
    use pbsgui_ipc::Request::*;
    matches!(
        request,
        SaveJob { .. }
            | DeleteJob { .. }
            | SaveSqlConnection { .. }
            | DeleteSqlConnection { .. }
            | SavePbsServer { .. }
            | DeletePbsServer { .. }
            | GenerateEncryptionKey { .. }
            | ImportEncryptionKey { .. }
            | ClearEncryptionKey { .. }
            | SaveNotifications { .. }
            | SaveMetrics { .. }
            | SaveTlsSettings { .. }
            | SqlProvisionApply { .. }
            | JoinProxmox { .. }
            | TrustProxmoxCertificate { .. }
            | SetProxmoxRole { .. }
            | SaveUser { .. }
            | DeleteUser { .. }
            | ChangePassword { .. }
            | EnrollBackupService { .. }
            | RemoveBackupService { .. }
            | ConfigureBackupService { .. }
            | RestoreConfiguration { .. }
            | SaveConfigurationJob { .. }
    )
}
fn store_value(
    bytes: &[u8],
    credentials: &BTreeMap<String, String>,
) -> anyhow::Result<serde_json::Value> {
    use hmac::Mac;
    let value: serde_json::Value = serde_json::from_slice(bytes)?;
    if value.get("mac").is_some() && value.get("data").is_some() {
        let key = STANDARD.decode(
            credentials
                .get("store-hmac")
                .context("Configuration backup is missing the store signing key")?,
        )?;
        ensure!(key.len() == 32, "Invalid store signing key");
        let data = value["data"]
            .as_str()
            .context("Invalid signed configuration data")?;
        let tag = STANDARD.decode(
            value["mac"]
                .as_str()
                .context("Invalid configuration signature")?,
        )?;
        let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(&key)
            .map_err(|_| anyhow::anyhow!("Invalid store signing key"))?;
        mac.update(data.as_bytes());
        mac.verify_slice(&tag)
            .map_err(|_| anyhow::anyhow!("Configuration backup contains a damaged signed store"))?;
        return Ok(serde_json::from_str(data)?);
    }
    Ok(value)
}
fn sign_value<T: Serialize>(
    value: &T,
    credentials: &BTreeMap<String, String>,
) -> anyhow::Result<Vec<u8>> {
    use hmac::Mac;
    let Some(key) = credentials.get("store-hmac") else {
        return Ok(serde_json::to_vec_pretty(value)?);
    };
    let data = serde_json::to_string_pretty(value)?;
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(&STANDARD.decode(key)?)
        .map_err(|_| anyhow::anyhow!("Invalid store signing key"))?;
    mac.update(data.as_bytes());
    Ok(serde_json::to_vec_pretty(
        &serde_json::json!({"data":data,"mac":STANDARD.encode(mac.finalize().into_bytes())}),
    )?)
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    version: u32,
    created: i64,
    files: BTreeMap<String, String>,
    credentials: BTreeMap<String, String>,
    web_tls: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    format: String,
    version: u32,
    salt: String,
    data: String,
}
#[derive(Serialize, Deserialize)]
struct Pending {
    data: String,
    resume_schedules: bool,
}
pub fn password_key(job: &str) -> String {
    format!("configuration-password:{job}")
}
pub fn restore_pending() -> bool {
    crate::config::config_dir().join(PENDING).exists()
}
fn path(root: &Path, name: &str) -> anyhow::Result<PathBuf> {
    ensure!(
        !name.is_empty() && name.len() <= 240,
        "Invalid configuration path"
    );
    for part in name.split('/') {
        ensure!(
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.contains(['\\', ':'])
                && !part.ends_with(['.', ' '])
                && !part.chars().any(char::is_control),
            "Unsafe configuration path"
        );
        let stem = part.split('.').next().unwrap().to_ascii_uppercase();
        ensure!(
            !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                && !(stem.len() == 4
                    && (stem.starts_with("COM") || stem.starts_with("LPT"))
                    && stem.as_bytes()[3].is_ascii_digit()),
            "Reserved configuration path"
        );
    }
    let target = root.join(name);
    for ancestor in target.ancestors().take_while(|p| p.starts_with(root)) {
        if let Ok(meta) = std::fs::symlink_metadata(ancestor) {
            ensure!(
                !meta.file_type().is_symlink(),
                "Configuration paths cannot contain symbolic links"
            );
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                ensure!(
                    meta.file_attributes() & 0x400 == 0,
                    "Configuration paths cannot contain reparse points"
                );
            }
        }
    }
    Ok(target)
}
fn included(name: &str) -> bool {
    let first = name.split('/').next().unwrap_or("");
    !matches!(
        first,
        "pending-sql"
            | "updates"
            | "updates-state.json"
            | "changedet"
            | "state"
            | "logs"
            | "admin-recovery.json"
            | "secrets-dev.json"
            | PENDING
    ) && !first.starts_with("configuration-before-restore")
        && !name.ends_with(".lock")
        && !name.ends_with(".log")
        && !name.contains(".tmp")
}
fn files(root: &Path) -> anyhow::Result<BTreeMap<String, String>> {
    let mut result = BTreeMap::new();
    let mut size = 0usize;
    for entry in walkdir::WalkDir::new(root)
        .min_depth(1)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            e.path()
                .strip_prefix(root)
                .map(|p| included(&p.to_string_lossy().replace('\\', "/")))
                .unwrap_or(false)
        })
    {
        let entry = entry?;
        let name = entry
            .path()
            .strip_prefix(root)?
            .to_str()
            .context("Configuration filename is not UTF-8")?
            .replace('\\', "/");
        path(root, &name)?;
        if !entry.file_type().is_file() {
            continue;
        }
        ensure!(
            entry.metadata()?.len() <= MAX as u64,
            "Configuration file exceeds 8 MiB"
        );
        let bytes = std::fs::read(entry.path())?;
        size += bytes.len();
        ensure!(
            size <= MAX && result.len() < 2048,
            "Configuration backup exceeds its size/file limit"
        );
        result.insert(name, STANDARD.encode(bytes));
    }
    Ok(result)
}
fn derive(password: &str, salt: &[u8]) -> anyhow::Result<pbs_client::CryptConfig> {
    ensure!(
        (12..=256).contains(&password.len()),
        "Recovery password must be 12–256 bytes"
    );
    ensure!(salt.len() == 32, "Invalid configuration backup salt");
    let mut key = [0u8; 32];
    argon2::Argon2::new(
        argon2::Algorithm::Argon2id,
        argon2::Version::V0x13,
        argon2::Params::new(19 * 1024, 2, 1, Some(32))
            .map_err(|_| anyhow::anyhow!("Invalid recovery key parameters"))?,
    )
    .hash_password_into(password.as_bytes(), salt, &mut key)
    .map_err(|_| anyhow::anyhow!("Cannot derive configuration recovery key"))?;
    Ok(pbs_client::CryptConfig::new(key))
}
fn seal(snapshot: &Snapshot, password: &str) -> anyhow::Result<String> {
    let bytes = serde_json::to_vec(snapshot)?;
    ensure!(bytes.len() <= MAX * 2, "Configuration backup is too large");
    let salt = pbs_client::random_key()?;
    let crypt = derive(password, &salt)?;
    Ok(serde_json::to_string(&Envelope {
        format: "pbsgui-configuration".into(),
        version: 1,
        salt: STANDARD.encode(salt),
        data: STANDARD.encode(crypt.encrypt_blob(&bytes)?),
    })?)
}
fn open(data: &str, password: &str) -> anyhow::Result<Snapshot> {
    ensure!(data.len() <= MAX * 3, "Configuration backup is too large");
    let envelope: Envelope = serde_json::from_str(data).context("Invalid configuration backup")?;
    ensure!(
        envelope.format == "pbsgui-configuration" && envelope.version == 1,
        "Unsupported configuration backup"
    );
    let crypt = derive(password, &STANDARD.decode(envelope.salt)?)?;
    let bytes = crypt
        .decrypt_blob(&STANDARD.decode(envelope.data)?)
        .map_err(|_| anyhow::anyhow!("Wrong recovery password or damaged configuration backup"))?;
    ensure!(bytes.len() <= MAX * 2, "Configuration backup is too large");
    let snapshot: Snapshot = serde_json::from_slice(&bytes)?;
    ensure!(
        snapshot.version == 1 && snapshot.files.len() <= 2048 && snapshot.credentials.len() <= 4096,
        "Unsupported configuration snapshot"
    );
    let mut size = 0usize;
    for (name, value) in &snapshot.files {
        ensure!(included(name), "Backup contains runtime/recovery state");
        path(Path::new("."), name)?;
        let bytes = STANDARD.decode(value)?;
        if name.ends_with(".json") {
            store_value(&bytes, &snapshot.credentials)?;
        }
        size += bytes.len();
    }
    ensure!(size <= MAX, "Configuration files exceed 8 MiB");
    for (key, value) in &snapshot.credentials {
        ensure!(
            !key.is_empty()
                && key.len() <= 512
                && !key.chars().any(char::is_control)
                && value.len() <= 65536
                && !key.starts_with("configuration-restore"),
            "Invalid configuration credential"
        );
    }
    Ok(snapshot)
}
pub fn export_at(root: &Path, password: &str) -> anyhow::Result<String> {
    let mut captured = files(root)?;
    let credentials: BTreeMap<String, String> = crate::secrets::snapshot()?
        .into_iter()
        .filter(|(k, _)| !k.starts_with("configuration-restore"))
        .collect();
    for (name, value) in &captured {
        if name.ends_with(".json") {
            store_value(&STANDARD.decode(value)?, &credentials)?;
        }
    }
    let original = captured.clone();
    let mut web_tls = false;
    if let Some(web) = captured.get("web.json") {
        let web: serde_json::Value = serde_json::from_slice(&STANDARD.decode(web)?)?;
        if let (Some(cert), Some(key)) = (web["certificate"].as_str(), web["private_key"].as_str())
        {
            for (source, name) in [
                (cert, "web-tls/configuration-cert.pem"),
                (key, "web-tls/configuration-key.pem"),
            ] {
                let meta = std::fs::symlink_metadata(source)?;
                ensure!(
                    meta.is_file() && !meta.file_type().is_symlink() && meta.len() <= 65536,
                    "Invalid configured web certificate/key"
                );
                captured.insert(name.into(), STANDARD.encode(std::fs::read(source)?));
            }
            web_tls = true;
        }
    }
    ensure!(
        files(root)? == original,
        "Configuration changed during backup; retry"
    );
    ensure!(
        captured.len() <= 2048
            && captured
                .values()
                .map(|v| STANDARD.decode(v).map(|b| b.len()))
                .collect::<Result<Vec<_>, _>>()?
                .iter()
                .sum::<usize>()
                <= MAX,
        "Configuration backup exceeds 8 MiB"
    );
    seal(
        &Snapshot {
            version: 1,
            created: crate::config::unix_now(),
            files: captured,
            credentials,
            web_tls,
        },
        password,
    )
}
pub fn export(password: &str) -> anyhow::Result<String> {
    let _guard = GATE.blocking_read();
    export_at(&crate::config::config_dir(), password)
}
pub fn inspect(data: &str, password: &str) -> anyhow::Result<serde_json::Value> {
    let snapshot = open(data, password)?;
    Ok(
        serde_json::json!({"created":snapshot.created,"files":snapshot.files.len(),"credentials":snapshot.credentials.len(),"message":"Includes settings, jobs, connections, certificate pins, credentials and backup encryption keys. SQL pending operations and one-use admin tokens are excluded."}),
    )
}
pub fn stage(
    data: String,
    password: String,
    confirmed: bool,
    resume_schedules: bool,
) -> anyhow::Result<()> {
    ensure!(
        confirmed,
        "Review and confirm configuration restoration first"
    );
    open(&data, &password)?;
    ensure!(
        crate::backup::running_snapshot().is_empty() && crate::sql::native::pending()?.is_empty(),
        "Finish active backups and pending SQL uploads before restoring configuration"
    );
    let root = crate::config::config_dir();
    ensure!(
        !root.join(PENDING).exists(),
        "A configuration restore is already staged; restart the engine first"
    );
    // Preserve even damaged current stores; recovery must not depend on their signatures.
    let rollback = seal(
        &Snapshot {
            version: 1,
            created: crate::config::unix_now(),
            files: files(&root)?,
            credentials: crate::secrets::snapshot()?
                .into_iter()
                .filter(|(key, _)| !key.starts_with("configuration-restore"))
                .collect(),
            web_tls: false,
        },
        &password,
    )?;
    crate::signed::write_atomic(
        &root.join("configuration-before-restore.pbsgui"),
        rollback.as_bytes(),
    )?;
    crate::secrets::set(PASSWORD, &password)?;
    crate::signed::write_atomic(
        &root.join(PENDING),
        &serde_json::to_vec(&Pending {
            data,
            resume_schedules,
        })?,
    )
}
/// Called before any stores/signing keys are loaded. Failed restores keep the engine stopped and are retryable.
pub fn apply_pending() -> anyhow::Result<()> {
    apply_pending_at(&crate::config::config_dir())
}
fn apply_pending_at(root: &Path) -> anyhow::Result<()> {
    let pending = root.join(PENDING);
    if !pending.exists() {
        return Ok(());
    }
    let sql = root.join("pending-sql");
    if sql.exists() {
        ensure!(
            !std::fs::read_dir(sql)?
                .filter_map(Result::ok)
                .any(|e| e.file_name().to_string_lossy().ends_with(".pending.json")),
            "Pending SQL backups must be recovered before applying a configuration restore"
        );
    }
    let record: Pending = serde_json::from_slice(&std::fs::read(&pending)?)?;
    let password =
        crate::secrets::get(PASSWORD)?.context("Configuration restore credential unavailable")?;
    let snapshot = open(&record.data, &password)?;
    for name in snapshot.files.keys() {
        path(root, name)?;
    }
    for (key, value) in &snapshot.credentials {
        crate::secrets::set(key, value)?;
    }
    for name in files(root)?.keys() {
        if !snapshot.files.contains_key(name) {
            std::fs::remove_file(path(root, name)?)?;
        }
    }
    for (name, value) in &snapshot.files {
        let target = path(root, name)?;
        std::fs::create_dir_all(target.parent().unwrap())?;
        let mut bytes = STANDARD.decode(value)?;
        if name == "update-settings.json" && !record.resume_schedules {
            let mut settings: pbsgui_ipc::UpdateSettings =
                serde_json::from_value(store_value(&bytes, &snapshot.credentials)?)?;
            settings.auto_install = false;
            bytes = sign_value(&settings, &snapshot.credentials)?;
        }
        if name == "jobs.json" && !record.resume_schedules {
            let mut jobs: Vec<pbsgui_ipc::Job> =
                serde_json::from_value(store_value(&bytes, &snapshot.credentials)?)?;
            for job in &mut jobs {
                job.schedule = pbsgui_ipc::Schedule::Manual;
                if let pbsgui_ipc::JobSource::Sql { protection, .. } = &mut job.source {
                    *protection = match protection {
                        pbsgui_ipc::SqlProtection::SecondaryCopy { .. } => {
                            pbsgui_ipc::SqlProtection::SecondaryCopy {
                                schedule: pbsgui_ipc::Schedule::Manual,
                            }
                        }
                        _ => pbsgui_ipc::SqlProtection::DailyRestorePoints {
                            schedule: pbsgui_ipc::Schedule::Manual,
                        },
                    };
                }
            }
            bytes = sign_value(&jobs, &snapshot.credentials)?;
        }
        if name == "web.json" && snapshot.web_tls {
            let mut web: serde_json::Value = serde_json::from_slice(&bytes)?;
            web["certificate"] = root
                .join("web-tls/configuration-cert.pem")
                .to_string_lossy()
                .into_owned()
                .into();
            web["private_key"] = root
                .join("web-tls/configuration-key.pem")
                .to_string_lossy()
                .into_owned()
                .into();
            bytes = serde_json::to_vec_pretty(&web)?;
        }
        crate::signed::write_atomic(&target, &bytes)?;
    }
    let state = path(root, "state")?;
    if state.is_dir() {
        for entry in std::fs::read_dir(state)? {
            let entry = entry?;
            if entry.file_type()?.is_file()
                && entry.path().extension().is_some_and(|ext| ext == "fp")
            {
                std::fs::remove_file(entry.path())?;
            }
        }
    }
    std::fs::remove_file(pending)?;
    let _ = crate::secrets::delete(PASSWORD);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const PASS: &str = "fixture recovery password";
    #[test]
    fn encrypted_backup_roundtrip_keeps_credentials_private_and_rejects_damage() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("settings.json"),
            br#"{"value":"private-config"}"#,
        )
        .unwrap();
        crate::secrets::set("configuration-test:secret", "private-token").unwrap();
        let data = export_at(dir.path(), PASS).unwrap();
        assert!(!data.contains("private-config") && !data.contains("private-token"));
        let snapshot = open(&data, PASS).unwrap();
        assert_eq!(
            snapshot.credentials["configuration-test:secret"],
            "private-token"
        );
        assert!(open(&data, "incorrect recovery password").is_err());
        let mut envelope: Envelope = serde_json::from_str(&data).unwrap();
        let mut bytes = STANDARD.decode(&envelope.data).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        envelope.data = STANDARD.encode(bytes);
        assert!(open(&serde_json::to_string(&envelope).unwrap(), PASS).is_err());
        crate::secrets::delete("configuration-test:secret").unwrap();
    }
    #[test]
    fn restored_configuration_rebases_tls_and_imports_credentials_into_a_different_directory() {
        let destination = tempfile::tempdir().unwrap();
        let key = "configuration-test:restored-secret";
        let mut snapshot = Snapshot {
            version: 1,
            created: 1,
            web_tls: true,
            files: BTreeMap::from([
                (
                    "web.json".into(),
                    STANDARD.encode(
                        br#"{"certificate":"C:\\old\\cert.pem","private_key":"C:\\old\\key.pem"}"#,
                    ),
                ),
                (
                    "web-tls/configuration-cert.pem".into(),
                    STANDARD.encode("fixture certificate"),
                ),
                (
                    "web-tls/configuration-key.pem".into(),
                    STANDARD.encode("fixture private key"),
                ),
            ]),
            credentials: BTreeMap::from([(key.into(), "fixture restored secret".into())]),
        };
        snapshot.files.insert("jobs.json".into(),STANDARD.encode(serde_json::to_vec(&serde_json::json!([{"id":"fixture","name":"fixture","source":{"type":"files","sources":["C:\\Data"]},"destination":{"type":"pbs","server_id":"pbs","backup_id":"fixture"},"schedule":{"kind":"daily","hour":2,"minute":0},"encrypted":false,"compress":true}])).unwrap()));
        snapshot.files.insert(
            "update-settings.json".into(),
            STANDARD.encode(
                serde_json::to_vec(&pbsgui_ipc::UpdateSettings {
                    auto_download: true,
                    auto_install: true,
                    ..Default::default()
                })
                .unwrap(),
            ),
        );
        let record = Pending {
            data: seal(&snapshot, PASS).unwrap(),
            resume_schedules: false,
        };
        std::fs::write(destination.path().join("obsolete.json"), "{}").unwrap();
        std::fs::create_dir(destination.path().join("state")).unwrap();
        std::fs::write(
            destination.path().join("state/fixture.fp"),
            "stale fingerprint",
        )
        .unwrap();
        std::fs::write(
            destination.path().join(PENDING),
            serde_json::to_vec(&record).unwrap(),
        )
        .unwrap();
        crate::secrets::set(PASSWORD, PASS).unwrap();
        apply_pending_at(destination.path()).unwrap();
        assert!(!destination.path().join(PENDING).exists());
        assert!(!destination.path().join("obsolete.json").exists());
        assert!(!destination.path().join("state/fixture.fp").exists());
        let jobs: Vec<pbsgui_ipc::Job> =
            serde_json::from_slice(&std::fs::read(destination.path().join("jobs.json")).unwrap())
                .unwrap();
        assert_eq!(jobs[0].schedule, pbsgui_ipc::Schedule::Manual);
        let updates: pbsgui_ipc::UpdateSettings = serde_json::from_value(
            store_value(
                &std::fs::read(destination.path().join("update-settings.json")).unwrap(),
                &snapshot.credentials,
            )
            .unwrap(),
        )
        .unwrap();
        assert!(!updates.auto_install);
        let web: serde_json::Value =
            serde_json::from_slice(&std::fs::read(destination.path().join("web.json")).unwrap())
                .unwrap();
        assert_eq!(
            web["certificate"],
            destination
                .path()
                .join("web-tls/configuration-cert.pem")
                .to_string_lossy()
                .as_ref()
        );
        assert_eq!(
            crate::secrets::get(key).unwrap().as_deref(),
            Some("fixture restored secret")
        );
        crate::secrets::delete(key).unwrap();
    }
    #[test]
    fn archives_reject_traversal_runtime_state_and_symbolic_links() {
        for name in [
            "../outside",
            "/absolute",
            "C:/outside",
            "safe/../../outside",
            "safe\\outside",
            "NUL.json",
            "safe/COM1",
            "safe./file",
        ] {
            assert!(path(Path::new("."), name).is_err(), "{name}");
        }
        let snapshot = Snapshot {
            version: 1,
            created: 1,
            web_tls: false,
            files: BTreeMap::from([("admin-recovery.json".into(), STANDARD.encode("{}"))]),
            credentials: BTreeMap::new(),
        };
        assert!(open(&seal(&snapshot, PASS).unwrap(), PASS).is_err());
        #[cfg(unix)]
        {
            let dir = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink("/etc/passwd", dir.path().join("credentials")).unwrap();
            assert!(export_at(dir.path(), PASS).is_err());
        }
    }
    #[test]
    fn imported_store_signatures_use_the_archived_key_and_reject_mismatched_credentials() {
        let credentials = BTreeMap::from([("store-hmac".into(), STANDARD.encode([7u8; 32]))]);
        let bytes = sign_value(&serde_json::json!([]), &credentials).unwrap();
        let mut snapshot = Snapshot {
            version: 1,
            created: 1,
            web_tls: false,
            files: BTreeMap::from([("jobs.json".into(), STANDARD.encode(bytes))]),
            credentials,
        };
        assert!(open(&seal(&snapshot, PASS).unwrap(), PASS).is_ok());
        snapshot
            .credentials
            .insert("store-hmac".into(), STANDARD.encode([9u8; 32]));
        assert!(open(&seal(&snapshot, PASS).unwrap(), PASS).is_err());
    }
}
