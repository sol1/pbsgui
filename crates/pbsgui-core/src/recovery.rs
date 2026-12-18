//! Local, single-use administrator recovery credentials. Never store the plaintext token.
use anyhow::{ensure, Context};
use serde::{Deserialize, Serialize};
use std::{
    fs::OpenOptions,
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
};
use subtle::ConstantTimeEq;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u32,
    generation: String,
    hash: String,
    expires: u64,
    consumed: bool,
}
pub struct Recovery {
    path: PathBuf,
}
impl Recovery {
    pub fn exists(&self) -> bool {
        self.path.exists()
    }
    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }
    pub fn machine() -> Self {
        Self {
            path: crate::config::config_dir().join("admin-recovery.json"),
        }
    }
    fn locked<T>(
        &self,
        reset: bool,
        action: impl FnOnce(Option<Record>) -> anyhow::Result<(T, Option<Record>)>,
    ) -> anyhow::Result<T> {
        let mut options = OpenOptions::new();
        options.create(true).truncate(false).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&self.path)?;
        file.lock()?;
        let mut bytes = Vec::new();
        (&mut file).take(4097).read_to_end(&mut bytes)?;
        ensure!(
            reset || bytes.len() <= 4096,
            "Recovery credential record is too large"
        );
        let record = if reset || bytes.is_empty() {
            None
        } else {
            let r: Record = serde_json::from_slice(&bytes)
                .context("Recovery record is damaged; generate a new token locally")?;
            ensure!(r.version == 1, "Unsupported recovery record");
            Some(r)
        };
        let (value, changed) = action(record)?;
        if let Some(record) = changed {
            let bytes = serde_json::to_vec(&record)?;
            file.seek(SeekFrom::Start(0))?;
            file.set_len(0)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        Ok(value)
    }
    fn generate(&self) -> anyhow::Result<String> {
        let token = crate::accounts::random_secret();
        self.locked(true, |_| {
            Ok((
                token.clone(),
                Some(Record {
                    version: 1,
                    generation: crate::accounts::random_secret(),
                    hash: crate::accounts::digest(&token),
                    expires: now() + 600,
                    consumed: false,
                }),
            ))
        })
    }
    pub fn generate_local() -> anyhow::Result<String> {
        require_os_admin()?;
        crate::config::ensure_dirs()?;
        Self::machine().generate()
    }
    pub fn consume(&self, username: &str, token: &str) -> anyhow::Result<String> {
        ensure!(
            username == "admin" && token.len() == 64,
            "Invalid recovery username or token"
        );
        self.locked(false, |record| {
            let mut r =
                record.context("No recovery token; generate one locally with admin-token")?;
            ensure!(
                !r.consumed
                    && r.expires > now()
                    && bool::from(
                        r.hash
                            .as_bytes()
                            .ct_eq(crate::accounts::digest(token).as_bytes())
                    ),
                "Recovery token is invalid, expired or already used"
            );
            r.consumed = true;
            Ok((r.generation.clone(), Some(r)))
        })
    }
    pub fn valid_session(&self, generation: &str) -> anyhow::Result<bool> {
        self.locked(false, |r| {
            Ok((
                r.is_some_and(|r| r.consumed && r.generation == generation),
                None,
            ))
        })
    }
}
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn provider_configured() -> bool {
    crate::config::config_dir()
        .join("proxmox-auth.json")
        .exists()
}
pub fn console_login(username: &str, password: &str) -> anyhow::Result<crate::accounts::User> {
    console_login_using(&crate::accounts::Store::machine(), username, password)
}
pub fn console_login_using(
    store: &crate::accounts::Store,
    username: &str,
    password: &str,
) -> anyhow::Result<crate::accounts::User> {
    if username == "admin"
        && store.recovery().exists()
        && store.recovery().consume(username, password).is_ok()
    {
        return Ok(crate::accounts::User {
            username: "admin".into(),
            role: crate::accounts::Role::Admin,
            enabled: true,
            master: true,
            revision: 1,
        });
    }
    let user = store.verify(username, password)?;
    ensure!(
        !store.directory().join("proxmox-auth.json").exists()
            || user.role == crate::accounts::Role::Admin,
        "Use Proxmox sign-in; only local administrators remain available for recovery"
    );
    Ok(user)
}
pub fn require_os_admin() -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::BOOL;
        use windows::Win32::Security::{
            CheckTokenMembership, CreateWellKnownSid, WinBuiltinAdministratorsSid, PSID,
            SECURITY_MAX_SID_SIZE,
        };
        let mut sid = [0u8; SECURITY_MAX_SID_SIZE as usize];
        let mut size = sid.len() as u32;
        let mut member = BOOL(0);
        unsafe {
            CreateWellKnownSid(
                WinBuiltinAdministratorsSid,
                None,
                PSID(sid.as_mut_ptr().cast()),
                &mut size,
            )?;
            CheckTokenMembership(None, PSID(sid.as_mut_ptr().cast()), &mut member)?;
        }
        ensure!(
            member.as_bool(),
            "Run admin-token locally in an elevated Administrator terminal"
        );
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            std::fs::metadata("/proc/self")?.uid() == 0,
            "Run admin-token as root"
        );
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    #[test]
    fn permanent_local_admin_works_when_provider_is_broken_and_an_old_token_exists() {
        use crate::accounts::{Role, Store};
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("users.json"));
        let setup = store.setup_key().unwrap();
        store
            .bootstrap(&setup, "admin", "fixture admin password")
            .unwrap();
        store
            .save(
                "operator",
                Role::Config,
                true,
                Some("fixture operator password"),
            )
            .unwrap();
        std::fs::write(
            dir.path().join("proxmox-auth.json"),
            "broken provider certificate configuration",
        )
        .unwrap();
        store.recovery().generate().unwrap();
        assert_eq!(
            super::console_login_using(&store, "admin", "fixture admin password")
                .unwrap()
                .role,
            Role::Admin
        );
        assert!(super::console_login_using(&store, "admin", "wrong password").is_err());
        assert!(
            super::console_login_using(&store, "operator", "fixture operator password").is_err()
        );
    }
    use super::*;
    #[test]
    fn token_is_hashed_single_use_and_rotation_revokes_old_session() {
        let dir = tempfile::tempdir().unwrap();
        let recovery = Recovery {
            path: dir.path().join("token.json"),
        };
        let token = recovery.generate().unwrap();
        assert!(!std::fs::read_to_string(&recovery.path)
            .unwrap()
            .contains(&token));
        assert!(recovery.consume("other", &token).is_err());
        let generation = recovery.consume("admin", &token).unwrap();
        assert!(recovery.consume("admin", &token).is_err());
        assert!(recovery.valid_session(&generation).unwrap());
        recovery.generate().unwrap();
        assert!(!recovery.valid_session(&generation).unwrap());
    }
    #[test]
    fn expired_and_damaged_tokens_fail_closed_but_local_generation_repairs_the_record() {
        let dir = tempfile::tempdir().unwrap();
        let recovery = Recovery {
            path: dir.path().join("token.json"),
        };
        let token = recovery.generate().unwrap();
        recovery
            .locked(false, |r| {
                let mut r = r.unwrap();
                r.expires = 0;
                Ok(((), Some(r)))
            })
            .unwrap();
        assert!(recovery.consume("admin", &token).is_err());
        std::fs::write(&recovery.path, b"damaged").unwrap();
        assert!(recovery.consume("admin", &token).is_err());
        let new = recovery.generate().unwrap();
        assert!(recovery.consume("admin", &new).is_ok());
    }
    #[test]
    fn concurrent_consumers_cannot_reuse_token() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("token.json");
        let token = Recovery { path: path.clone() }.generate().unwrap();
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let path = path.clone();
                let token = token.clone();
                std::thread::spawn(move || Recovery { path }.consume("admin", &token).is_ok())
            })
            .collect();
        assert_eq!(
            handles
                .into_iter()
                .map(|h| h.join().unwrap())
                .filter(|ok| *ok)
                .count(),
            1
        );
    }
}
