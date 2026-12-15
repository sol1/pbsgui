//! Explicit live PBS tests. Ignored by default. Missing credentials fail when
//! selected; they must never look like a successful backup validation.
//! Set PBS_REPOSITORY, PBS_PASSWORD, PBS_FINGERPRINT and use a disposable target.
//! Remote snapshots use unique pbsgui-ops-* groups and are retained for inspection.
use pbs_client::{
    session::{
        backup_dynamic_file, backup_dynamic_file_with_progress, backup_fixed_image, ReaderClient,
        SessionParams,
    },
    CryptConfig, Repository,
};
use std::time::{SystemTime, UNIX_EPOCH};

fn target(label: &str) -> SessionParams {
    let required = |name: &str| {
        std::env::var(name)
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| panic!("{name} is required when running ignored live PBS tests"))
    };
    let repo: Repository = required("PBS_REPOSITORY")
        .parse()
        .expect("valid repository");
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let group = format!("pbsgui-ops-{label}-{}", uuid::Uuid::new_v4());
    eprintln!("Live test snapshot group: {group}");
    SessionParams::from_repository(
        &repo,
        required("PBS_PASSWORD"),
        required("PBS_FINGERPRINT"),
        "host",
        group,
        now,
    )
    .expect("session parameters")
}

#[tokio::test]
#[ignore = "requires an explicitly selected disposable PBS target and credentials"]
async fn fixed_image_backup_and_restore() {
    let params = target("fixed");
    let image: Vec<u8> = (0..(8u32 * 1024 * 1024 + 7))
        .map(|i| (i % 251) as u8)
        .collect();
    backup_fixed_image(&params, "data.img.fidx", &image)
        .await
        .expect("backup");
    let mut reader = ReaderClient::connect(&params)
        .await
        .expect("reader connect");
    assert_eq!(
        reader
            .restore_fixed_image("data.img.fidx", None)
            .await
            .expect("restore"),
        image
    );
}

#[tokio::test]
#[ignore = "requires an explicitly selected disposable PBS target and credentials"]
async fn dynamic_dedup_backup_and_restore() {
    let params = target("dedup");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("payload.bin");
    let mut data: Vec<u8> = (0..16u32 * 1024 * 1024)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    std::fs::write(&path, &data).unwrap();
    backup_dynamic_file(&params, "data.didx", &path, true)
        .await
        .expect("first backup");
    for byte in data.iter_mut().take(50) {
        *byte = byte.wrapping_add(1);
    }
    std::fs::write(&path, &data).unwrap();
    let mut next = params.clone();
    next.backup_time += 10;
    let stats = backup_dynamic_file(&next, "data.didx", &path, true)
        .await
        .expect("second backup");
    assert!(stats.reused > 0, "second run must reuse chunks");
    let mut reader = ReaderClient::connect(&next).await.expect("reader connect");
    assert_eq!(
        reader
            .restore_dynamic_archive("data.didx", None)
            .await
            .expect("restore"),
        data
    );
}

#[tokio::test]
#[ignore = "requires an explicitly selected disposable PBS target and credentials"]
async fn encrypted_compressed_backup_restores_only_with_the_correct_key() {
    let params = target("encrypted");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("payload.bin");
    let data = b"encrypted recovery fixture\n".repeat(65536);
    std::fs::write(&path, &data).unwrap();
    let key = CryptConfig::new(pbs_client::crypt::random_key().unwrap());
    backup_dynamic_file_with_progress(
        &params,
        "encrypted.didx",
        &path,
        true,
        true,
        None,
        Some(key.clone()),
        |_| {},
    )
    .await
    .expect("encrypted backup");
    let mut reader = ReaderClient::connect(&params)
        .await
        .expect("reader connect");
    assert_eq!(
        reader
            .restore_dynamic_archive("encrypted.didx", Some(&key))
            .await
            .expect("encrypted restore"),
        data
    );
    let wrong = CryptConfig::new(pbs_client::crypt::random_key().unwrap());
    assert!(reader
        .restore_dynamic_archive("encrypted.didx", Some(&wrong))
        .await
        .is_err());
}
