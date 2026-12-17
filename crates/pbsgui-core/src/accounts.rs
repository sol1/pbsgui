//! Local application identities. Passwords never leave this module as records.
use anyhow::{ensure, Context};
use argon2::{password_hash::SaltString, Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs::OpenOptions, io::Write, path::PathBuf};
use subtle::ConstantTimeEq;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Admin,
    Config,
    ReadOnly,
}
impl Role {
    pub fn can_configure(self) -> bool {
        matches!(self, Self::Admin | Self::Config)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct User {
    pub username: String,
    pub role: Role,
    pub enabled: bool,
    pub master: bool,
    pub revision: u64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    user: User,
    password_hash: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Database {
    version: u32,
    users: Vec<Record>,
}
impl Default for Database {
    fn default() -> Self {
        Self {
            version: 1,
            users: Vec::new(),
        }
    }
}

#[derive(Clone)]
pub struct Store {
    path: PathBuf,
}
pub fn random_secret() -> String {
    let mut b = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}
pub fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
fn username(value: &str) -> anyhow::Result<String> {
    let value = value.trim().to_ascii_lowercase();
    ensure!(
        (3..=64).contains(&value.len())
            && value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)),
        "Username must be 3–64 letters, numbers, dots, underscores or hyphens"
    );
    Ok(value)
}
fn password_hash(password: &str) -> anyhow::Result<String> {
    ensure!(
        (12..=256).contains(&password.len()),
        "Password must be 12–256 UTF-8 bytes"
    );
    let salt = SaltString::generate(&mut rand::rngs::OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|v| v.to_string())
        .map_err(|_| anyhow::anyhow!("Could not hash password"))
}
impl Store {
    pub fn directory(&self) -> &std::path::Path {
        self.path.parent().expect("account store has a directory")
    }
    pub fn recovery(&self) -> crate::recovery::Recovery {
        crate::recovery::Recovery::at(self.path.with_file_name("admin-recovery.json"))
    }
    pub fn machine() -> Self {
        Self {
            path: crate::config::config_dir().join("users.json"),
        }
    }
    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }
    fn locked<T>(
        &self,
        f: impl FnOnce(&mut Database) -> anyhow::Result<(T, bool)>,
    ) -> anyhow::Result<T> {
        let parent = self.path.parent().context("Account store has no parent")?;
        std::fs::create_dir_all(parent)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.path.with_extension("lock"))?;
        lock.lock()?;
        let mut db = match std::fs::read(&self.path) {
            Ok(bytes) => {
                ensure!(bytes.len() <= 1024 * 1024, "Account store too large");
                serde_json::from_slice::<Database>(&bytes).context(
                    "Account store is damaged; recover locally rather than recreating users",
                )?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Database::default(),
            Err(e) => return Err(e.into()),
        };
        ensure!(
            db.version == 1 && db.users.len() <= 128,
            "Unsupported account store"
        );
        let (result, changed) = f(&mut db)?;
        if changed {
            let temp = self.path.with_extension(format!("{}.new", random_secret()));
            let mut options = OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&temp)?;
            file.write_all(&serde_json::to_vec_pretty(&db)?)?;
            file.sync_all()?;
            drop(file);
            // MoveFileEx replacement is atomic on Windows, rename replaces on Unix.
            #[cfg(windows)]
            {
                use std::os::windows::ffi::OsStrExt;
                use windows::core::PCWSTR;
                use windows::Win32::Storage::FileSystem::{
                    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
                };
                let from: Vec<u16> = temp.as_os_str().encode_wide().chain(Some(0)).collect();
                let to: Vec<u16> = self.path.as_os_str().encode_wide().chain(Some(0)).collect();
                unsafe {
                    MoveFileExW(
                        PCWSTR(from.as_ptr()),
                        PCWSTR(to.as_ptr()),
                        MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                    )?;
                }
            }
            #[cfg(not(windows))]
            std::fs::rename(&temp, &self.path)?;
        }
        Ok(result)
    }
    pub fn initialized(&self) -> anyhow::Result<bool> {
        self.locked(|db| Ok((!db.users.is_empty(), false)))
    }
    pub fn users(&self) -> anyhow::Result<Vec<User>> {
        self.locked(|db| Ok((db.users.iter().map(|r| r.user.clone()).collect(), false)))
    }
    pub fn user(&self, name: &str) -> anyhow::Result<User> {
        let name = username(name)?;
        self.locked(|db| {
            Ok((
                db.users
                    .iter()
                    .find(|r| r.user.username == name && r.user.enabled)
                    .context("Account is unavailable")?
                    .user
                    .clone(),
                false,
            ))
        })
    }
    pub fn verify(&self, name: &str, password: &str) -> anyhow::Result<User> {
        ensure!(password.len() <= 256, "Invalid username or password");
        let name = username(name).unwrap_or_default();
        self.locked(|db| {
            let record = db.users.iter().find(|r| r.user.username == name);
            let dummy;
            let encoded = match record {
                Some(r) => &r.password_hash,
                None => {
                    dummy = password_hash("dummy-unavailable-account-password")?;
                    &dummy
                }
            };
            let parsed = PasswordHash::new(encoded)
                .map_err(|_| anyhow::anyhow!("Account password record is damaged"))?;
            let valid = Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok();
            ensure!(
                valid && record.is_some_and(|r| r.user.enabled),
                "Invalid username or password"
            );
            Ok((record.unwrap().user.clone(), false))
        })
    }
    pub fn bootstrap(&self, key: &str, name: &str, password: &str) -> anyhow::Result<User> {
        ensure!(self.check_setup_key(key)?, "Invalid initial access key");
        let name = username(name)?;
        let hash = password_hash(password)?;
        self.locked(|db| {
            ensure!(
                db.users.is_empty(),
                "Master administrator already exists; sign in with username and password"
            );
            let user = User {
                username: name,
                role: Role::Admin,
                enabled: true,
                master: true,
                revision: 1,
            };
            db.users.push(Record {
                user: user.clone(),
                password_hash: hash,
            });
            Ok((user, true))
        })
    }
    pub fn save(
        &self,
        name: &str,
        role: Role,
        enabled: bool,
        password: Option<&str>,
    ) -> anyhow::Result<User> {
        let name = username(name)?;
        let hash = password.map(password_hash).transpose()?;
        self.locked(|db| {
            if let Some(record) = db.users.iter_mut().find(|r| r.user.username == name) {
                ensure!(
                    !record.user.master || (role == Role::Admin && enabled),
                    "The master administrator must remain enabled with the Admin role"
                );
                record.user.role = role;
                record.user.enabled = enabled;
                record.user.revision += 1;
                if let Some(hash) = hash {
                    record.password_hash = hash;
                }
                let user = record.user.clone();
                ensure!(
                    db.users
                        .iter()
                        .any(|r| r.user.enabled && r.user.role == Role::Admin),
                    "At least one enabled administrator is required"
                );
                Ok((user, true))
            } else {
                ensure!(db.users.len() < 128, "Account limit reached");
                let hash = hash.context("A password is required for a new user")?;
                let user = User {
                    username: name,
                    role,
                    enabled,
                    master: false,
                    revision: 1,
                };
                db.users.push(Record {
                    user: user.clone(),
                    password_hash: hash,
                });
                Ok((user, true))
            }
        })
    }
    pub fn delete(&self, name: &str) -> anyhow::Result<()> {
        let name = username(name)?;
        self.locked(|db| {
            let record = db
                .users
                .iter()
                .find(|r| r.user.username == name)
                .context("User not found")?;
            ensure!(
                !record.user.master,
                "Cannot delete the master administrator"
            );
            db.users.retain(|r| r.user.username != name);
            ensure!(
                db.users
                    .iter()
                    .any(|r| r.user.enabled && r.user.role == Role::Admin),
                "At least one enabled administrator is required"
            );
            Ok(((), true))
        })
    }
    pub fn change_password(&self, name: &str, current: &str, password: &str) -> anyhow::Result<()> {
        let name = username(name)?;
        let hash = password_hash(password)?;
        self.locked(|db| {
            let r = db
                .users
                .iter_mut()
                .find(|r| r.user.username == name && r.user.enabled)
                .context("Account unavailable")?;
            let parsed = PasswordHash::new(&r.password_hash)
                .map_err(|_| anyhow::anyhow!("Account password record is damaged"))?;
            ensure!(
                Argon2::default()
                    .verify_password(current.as_bytes(), &parsed)
                    .is_ok(),
                "Invalid current password"
            );
            r.password_hash = hash;
            r.user.revision += 1;
            Ok(((), true))
        })
    }
    pub fn setup_key(&self) -> anyhow::Result<String> {
        if self.path == Self::machine().path {
            crate::config::ensure_dirs()?;
        }
        ensure!(!self.initialized()?, "Master administrator already exists");
        let file = self.path.with_file_name("bootstrap-key.txt");
        match std::fs::read_to_string(&file) {
            Ok(key) => Ok(key.trim().to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let key = random_secret();
                let mut options = OpenOptions::new();
                options.create_new(true).write(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                let mut out = options.open(file)?;
                out.write_all(key.as_bytes())?;
                out.sync_all()?;
                Ok(key)
            }
            Err(e) => Err(e.into()),
        }
    }
    pub fn check_setup_key(&self, key: &str) -> anyhow::Result<bool> {
        let candidate = digest(key);
        let parent = self.path.parent().context("No account directory")?;
        if let Ok(bytes) = std::fs::read(parent.join("web.json")) {
            if bytes.len() <= 1024 * 1024 {
                if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                    if let Some(hash) = value.get("access_key_hash").and_then(|v| v.as_str()) {
                        if bool::from(candidate.as_bytes().ct_eq(hash.as_bytes())) {
                            return Ok(true);
                        }
                    }
                }
            }
        }
        if let Ok(value) = std::fs::read_to_string(parent.join("bootstrap-key.txt")) {
            return Ok(bool::from(
                candidate.as_bytes().ct_eq(digest(value.trim()).as_bytes()),
            ));
        }
        Ok(false)
    }
}
