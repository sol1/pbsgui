//! Operational workflows using the real archive, crypto, restore and store code.
//! All files are disposable fixtures; no PBS, SQL instance or service is touched.
use crate::{archive, changedet, jobstore::JobStore, restore};
use pbs_client::{blob, CryptConfig};
use pbsgui_ipc::{Job, JobDestination, JobSource, Schedule};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, sync::Arc};

mod interfaces;

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    std::fs::create_dir_all(source.join("nested")).unwrap();
    std::fs::write(source.join("empty.txt"), []).unwrap();
    std::fs::write(
        source.join("nested/ünicode.txt"),
        "Restore this exact text: café\n",
    )
    .unwrap();
    std::fs::write(
        source.join("binary.bin"),
        (0..131_079).map(|i| (i % 251) as u8).collect::<Vec<_>>(),
    )
    .unwrap();
    std::fs::write(source.join("skip.tmp"), "excluded").unwrap();
    dir
}

fn pack(source: &std::path::Path) -> (Vec<u8>, archive::ArchiveReport) {
    let mut tar = Vec::new();
    let report = archive::write_tar(
        &[source.display().to_string()],
        &["*.tmp".into()],
        &|_| None,
        &mut tar,
    )
    .unwrap();
    (tar, report)
}

fn compare(source: &std::path::Path, restored: &std::path::Path) {
    for relative in ["empty.txt", "nested/ünicode.txt", "binary.bin"] {
        let expected = std::fs::read(source.join(relative)).unwrap();
        let actual = std::fs::read(restored.join("source").join(relative)).unwrap();
        assert_eq!(
            Sha256::digest(&actual),
            Sha256::digest(&expected),
            "{relative}"
        );
    }
    assert!(!restored.join("source/skip.tmp").exists());
}

#[test]
fn operational_archive_compress_encrypt_restore_matches_source_hashes() {
    let dir = fixture();
    let source = dir.path().join("source");
    let (tar, report) = pack(&source);
    assert!(report.skipped.is_empty());
    assert_eq!(report.entries.len(), 3);
    for encrypted in [false, true] {
        let key = CryptConfig::new([7; 32]);
        let encoded = if encrypted {
            key.encrypt_compressed_blob(&tar).unwrap()
        } else {
            blob::encode_auto(&tar)
        };
        let restored_tar = if encrypted {
            key.decrypt_blob(&encoded).unwrap()
        } else {
            blob::decode(&encoded).unwrap()
        };
        let destination = dir.path().join(format!("restore-{encrypted}"));
        assert_eq!(
            restore::extract(&restored_tar, None, &destination).unwrap(),
            3
        );
        compare(&source, &destination);
    }
}

#[test]
fn operational_selected_restore_does_not_materialize_unselected_files() {
    let dir = fixture();
    let (tar, _) = pack(&dir.path().join("source"));
    let catalog = restore::list_tar(&tar).unwrap();
    let selected = HashSet::from(["source/nested/ünicode.txt".to_string()]);
    assert!(catalog.iter().any(|f| selected.contains(&f.path)));
    let destination = dir.path().join("selected");
    assert_eq!(
        restore::extract(&tar, Some(&selected), &destination).unwrap(),
        1
    );
    assert!(destination.join("source/nested/ünicode.txt").is_file());
    assert!(!destination.join("source/binary.bin").exists());
    assert!(!destination.join("source/empty.txt").exists());
}

#[test]
fn operational_corruption_and_wrong_keys_fail_before_extraction() {
    let dir = fixture();
    let (tar, _) = pack(&dir.path().join("source"));
    let key = CryptConfig::new([7; 32]);
    let mut encoded = key.encrypt_compressed_blob(&tar).unwrap();
    assert!(CryptConfig::new([9; 32]).decrypt_blob(&encoded).is_err());
    let last = encoded.len() - 1;
    encoded[last] ^= 1;
    assert!(key.decrypt_blob(&encoded).is_err());
    assert!(!dir.path().join("restore").exists());
}

#[test]
fn operational_repeat_archives_and_change_detection_are_consistent() {
    let dir = fixture();
    let source = dir.path().join("source");
    let sources = vec![source.display().to_string()];
    let excludes = vec!["*.tmp".to_string()];
    let original = changedet::fingerprint(&sources, &excludes).unwrap();
    assert_eq!(
        pack(&source).0,
        pack(&source).0,
        "unchanged sources must deduplicate"
    );
    std::fs::write(source.join("skip.tmp"), "excluded changes do not count").unwrap();
    assert_eq!(
        changedet::fingerprint(&sources, &excludes).unwrap(),
        original
    );
    std::fs::write(source.join("binary.bin"), "different length").unwrap();
    assert_ne!(
        changedet::fingerprint(&sources, &excludes).unwrap(),
        original
    );
}

#[test]
fn operational_same_size_edits_within_one_second_are_not_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("rapid-edit.txt");
    std::fs::write(&file, b"first").unwrap();
    let set_time = |nanos| {
        std::fs::OpenOptions::new()
            .write(true)
            .open(&file)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(
                std::time::UNIX_EPOCH + std::time::Duration::new(1_700_000_000, nanos),
            ))
            .unwrap();
    };
    set_time(100);
    let sources = vec![file.display().to_string()];
    let before = changedet::fingerprint(&sources, &[]).unwrap();
    std::fs::write(&file, b"other").unwrap();
    set_time(200);
    assert_ne!(
        changedet::fingerprint(&sources, &[]).unwrap(),
        before,
        "a distinct modification time must not be rounded down to a whole second"
    );
}

#[test]
fn operational_restore_rejects_traversal_outside_the_destination() {
    let dir = tempfile::tempdir().unwrap();
    let mut header = tar::Header::new_gnu();
    header.set_size(3);
    header.set_mode(0o644);
    // Construct the hostile wire header directly: Builder::append_data rejects
    // traversal before writing it, whereas this models an untrusted archive.
    header.as_mut_bytes()[..14].copy_from_slice(b"../outside.txt");
    header.set_cksum();
    let mut builder = tar::Builder::new(Vec::new());
    builder.append(&header, b"bad".as_slice()).unwrap();
    let archive = builder.into_inner().unwrap();
    let result = restore::extract(&archive, None, &dir.path().join("destination"));
    assert!(result.is_err() || result.unwrap() == 0);
    assert!(!dir.path().join("outside.txt").exists());
}

#[test]
fn operational_missing_sources_are_reported_while_readable_files_survive() {
    let dir = fixture();
    let mut tar = Vec::new();
    let report = archive::write_tar(
        &[
            dir.path().join("source").display().to_string(),
            dir.path().join("missing").display().to_string(),
        ],
        &["*.tmp".into()],
        &|_| None,
        &mut tar,
    )
    .unwrap();
    assert_eq!(report.skipped.len(), 1);
    let destination = dir.path().join("recovery");
    restore::extract(&tar, None, &destination).unwrap();
    compare(&dir.path().join("source"), &destination);
}

pub(crate) fn job(id: &str) -> Job {
    Job {
        id: id.into(),
        name: id.into(),
        source: JobSource::Files {
            sources: vec!["/test".into()],
            excludes: vec![],
            change_detection: false,
        },
        destination: JobDestination::Pbs {
            server_id: "test-only".into(),
            backup_id: id.into(),
        },
        schedule: Schedule::Manual,
        last_run: None,
        last_status: None,
        encrypted: false,
        compress: true,
    }
}

#[test]
fn operational_concurrent_job_updates_survive_reload_and_corruption_is_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("jobs.json");
    let store = Arc::new(JobStore::with_path(path.clone()));
    std::thread::scope(|scope| {
        for n in 0..16 {
            let store = store.clone();
            scope.spawn(move || store.save_job(job(&format!("job-{n}"))).unwrap());
        }
    });
    assert_eq!(JobStore::with_path(path.clone()).list().len(), 16);
    let mut envelope: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    envelope["data"] = "[]".into();
    let corrupt = serde_json::to_vec(&envelope).unwrap();
    std::fs::write(&path, &corrupt).unwrap();
    let refused = JobStore::with_path(path.clone());
    assert!(refused.load_error().is_some());
    assert!(refused.save_job(job("must-not-write")).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), corrupt);
}
