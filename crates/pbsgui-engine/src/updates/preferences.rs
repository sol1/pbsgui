//! Only the release-check source is persisted; this is not an update policy.

use std::io::Read;
use std::path::Path;
use std::sync::Mutex;

use anyhow::{bail, Context, Result};
use pbsgui_ipc::ReleaseChannel;
use serde::{Deserialize, Serialize};

static LOCK: Mutex<()> = Mutex::new(());
const MAX_SETTINGS: u64 = 4096;

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Preferences {
    channel: Option<ReleaseChannel>,
    // Accept an earlier repository-style choice, never an arbitrary URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    repository: Option<ReleaseChannel>,
}

fn read(path: &Path) -> Result<ReleaseChannel> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(ReleaseChannel::Original),
        Err(e) => return Err(e).context("reading release channel settings"),
    };
    let mut bytes = Vec::new();
    file.take(MAX_SETTINGS + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SETTINGS {
        bail!("release channel settings exceed 4 KiB; file was preserved");
    }
    let prefs: Preferences = serde_json::from_slice(&bytes)
        .context("invalid release channel settings; file was preserved")?;
    match (prefs.channel, prefs.repository) {
        (Some(a), Some(b)) if a != b => bail!("conflicting release channels; file was preserved"),
        (a, b) => Ok(a.or(b).unwrap_or_default()),
    }
}

fn write(path: &Path, channel: ReleaseChannel) -> Result<()> {
    // Refuse to overwrite unreadable, malformed or conflicting existing settings.
    read(path)?;
    let bytes = serde_json::to_vec_pretty(&Preferences {
        channel: Some(channel),
        repository: None,
    })?;
    crate::signed::write_atomic(path, &bytes)
}

pub fn load() -> Result<ReleaseChannel> {
    let _guard = LOCK.lock().unwrap();
    read(&crate::config::config_dir().join("update-check.json"))
}

pub fn save(channel: ReleaseChannel) -> Result<()> {
    let _guard = LOCK.lock().unwrap();
    write(
        &crate::config::config_dir().join("update-check.json"),
        channel,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_empty_preferences_default_to_original_without_writing() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("check.json");
        assert_eq!(read(&path).unwrap(), ReleaseChannel::Original);
        assert!(!path.exists());
        std::fs::write(&path, b"{}").unwrap();
        assert_eq!(read(&path).unwrap(), ReleaseChannel::Original);
        assert_eq!(std::fs::read(&path).unwrap(), b"{}");
    }

    #[test]
    fn explicit_and_legacy_cs_choices_survive_loading_and_atomic_save() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("check.json");
        for json in [
            r#"{"channel":"cs"}"#,
            r#"{"repository":"Cormier-Solutions-LLC/pbsgui"}"#,
            r#"{"repository":"cormierconsulting/pbsgui"}"#,
        ] {
            std::fs::write(&path, json).unwrap();
            assert_eq!(read(&path).unwrap(), ReleaseChannel::Cs);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), json);
            write(&path, ReleaseChannel::Cs).unwrap();
            assert_eq!(read(&path).unwrap(), ReleaseChannel::Cs);
        }
        write(&path, ReleaseChannel::Original).unwrap();
        assert_eq!(read(&path).unwrap(), ReleaseChannel::Original);
    }

    #[test]
    fn bad_settings_are_preserved_and_cannot_be_silently_reset() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("check.json");
        for bytes in [
            b"broken".to_vec(),
            br#"{"channel":"arbitrary"}"#.to_vec(),
            br#"{"repository":"https://example.invalid"}"#.to_vec(),
            br#"{"channel":"original","repository":"cormierconsulting/pbsgui"}"#.to_vec(),
            vec![b' '; 4097],
        ] {
            std::fs::write(&path, &bytes).unwrap();
            assert!(read(&path).is_err());
            assert!(write(&path, ReleaseChannel::Original).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
    }
}
