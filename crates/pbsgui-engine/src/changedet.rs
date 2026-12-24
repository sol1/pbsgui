//! Change detection: fingerprint a job's sources by file size + mtime so a run
//! can be skipped when nothing changed since the last successful backup.

use std::path::{Path, PathBuf};

use glob::Pattern;
use sha2::{Digest, Sha256};

use crate::archive::excluded;
use crate::config::config_dir;

/// SHA-256 over the sorted (path, size, mtime) of every source file.
pub fn fingerprint(sources: &[String], excludes: &[String]) -> anyhow::Result<[u8; 32]> {
    let patterns: Vec<Pattern> = excludes
        .iter()
        .filter_map(|e| Pattern::new(e).ok())
        .collect();

    let mut items: Vec<(String, u64, u128)> = Vec::new();
    for source in sources {
        let root = Path::new(source);
        if root.is_dir() {
            for entry in walkdir::WalkDir::new(root).follow_links(false) {
                let entry = entry?;
                let path = entry.path();
                if excluded(path, &patterns) {
                    continue;
                }
                if entry.file_type().is_file() {
                    let md = entry.metadata()?;
                    items.push((
                        path.to_string_lossy().replace('\\', "/"),
                        md.len(),
                        mtime_nanos(&md),
                    ));
                }
            }
        } else if root.is_file() && !excluded(root, &patterns) {
            let md = std::fs::metadata(root)?;
            items.push((source.clone(), md.len(), mtime_nanos(&md)));
        }
    }
    items.sort();

    let mut hasher = Sha256::new();
    for (path, size, mtime) in &items {
        hasher.update(path.as_bytes());
        hasher.update(b"\0");
        hasher.update(size.to_le_bytes());
        hasher.update(mtime.to_le_bytes());
    }
    Ok(hasher.finalize().into())
}

/// The last successful fingerprint for a job, if recorded.
pub fn load(job_id: &str) -> Option<[u8; 32]> {
    let bytes = std::fs::read(state_path(job_id)).ok()?;
    bytes.as_slice().try_into().ok()
}

/// Record the fingerprint of a successful run.
pub fn save(job_id: &str, fingerprint: &[u8; 32]) -> anyhow::Result<()> {
    let path = state_path(job_id);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, fingerprint)?;
    Ok(())
}

fn state_path(job_id: &str) -> PathBuf {
    config_dir().join("state").join(format!("{job_id}.fp"))
}

fn mtime_nanos(md: &std::fs::Metadata) -> u128 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{File, FileTimes};
    use std::time::{Duration, UNIX_EPOCH};

    fn set_modified(path: &Path, nanos: u32) {
        let time = UNIX_EPOCH + Duration::new(1_700_000_000, nanos);
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(FileTimes::new().set_modified(time))
            .unwrap();
    }

    fn rapid_same_size_edit_is_detected(directory_source: bool) {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("data.txt");
        std::fs::write(&path, b"first").unwrap();
        set_modified(&path, 100_000_000);
        let source = if directory_source {
            fixture.path()
        } else {
            &path
        };
        let sources = vec![source.to_string_lossy().into_owned()];
        let before = fingerprint(&sources, &[]).unwrap();
        let before_metadata = std::fs::metadata(&path).unwrap();
        std::fs::write(&path, b"other").unwrap();
        set_modified(&path, 900_000_000);
        let after_metadata = std::fs::metadata(&path).unwrap();
        let before_time = before_metadata
            .modified()
            .unwrap()
            .duration_since(UNIX_EPOCH)
            .unwrap();
        let after_time = after_metadata
            .modified()
            .unwrap()
            .duration_since(UNIX_EPOCH)
            .unwrap();
        assert_eq!(before_metadata.len(), after_metadata.len());
        assert_eq!(before_time.as_secs(), after_time.as_secs());
        assert_ne!(before_time.subsec_nanos(), after_time.subsec_nanos());
        assert_ne!(before, fingerprint(&sources, &[]).unwrap());
    }

    #[test]
    fn rapid_same_size_file_edit_is_detected() {
        rapid_same_size_edit_is_detected(false);
    }

    #[test]
    fn rapid_same_size_directory_edit_is_detected() {
        rapid_same_size_edit_is_detected(true);
    }

    #[test]
    fn unchanged_metadata_and_excluded_edits_preserve_the_fingerprint() {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().to_string_lossy().into_owned();
        let sources = vec![source];
        let path = fixture.path().join("data.txt");
        std::fs::write(&path, b"first").unwrap();
        let before = fingerprint(&sources, &[]).unwrap();
        assert_eq!(before, fingerprint(&sources, &[]).unwrap());
        std::fs::write(fixture.path().join("ignored.tmp"), b"ignored").unwrap();
        let excludes = vec!["*.tmp".into()];
        assert_eq!(before, fingerprint(&sources, &excludes).unwrap());
    }
}
