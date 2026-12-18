//! Secret storage (PBS token secrets, SMTP passwords, the store-signing key, ...).
//!
//! On Windows the secret lives in the OS credential store (Windows Credential
//! Manager) via the `keyring` crate, under the active [`crate::Profile`]'s
//! `keyring_service` - it never touches a config file. On other platforms
//! (development only) a plaintext fallback file is used, with a warning, so the
//! engines still build and run.

#[cfg(all(windows, not(test)))]
mod imp {
    use keyring::{Entry, Error};

    fn service() -> &'static str {
        crate::profile().keyring_service
    }
    pub fn snapshot() -> anyhow::Result<std::collections::BTreeMap<String, String>> {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::ERROR_NOT_FOUND;
        use windows::Win32::Security::Credentials::{
            CredEnumerateW, CredFree, CREDENTIALW, CRED_ENUMERATE_FLAGS,
        };
        let mut count = 0;
        let mut entries: *mut *mut CREDENTIALW = std::ptr::null_mut();
        // Enumerate names only; keyring decodes secrets using its own native format.
        if let Err(error) = unsafe {
            CredEnumerateW(
                PCWSTR::null(),
                CRED_ENUMERATE_FLAGS(0),
                &mut count,
                &mut entries,
            )
        } {
            if error.code() == ERROR_NOT_FOUND.to_hresult() {
                return Ok(Default::default());
            }
            return Err(error.into());
        }
        struct NativeEntries(*mut *mut CREDENTIALW);
        impl Drop for NativeEntries {
            fn drop(&mut self) {
                unsafe { CredFree(self.0.cast()) }
            }
        }
        let _guard = NativeEntries(entries);
        if count == 0 {
            return Ok(Default::default());
        }
        anyhow::ensure!(count <= 16384, "Too many credential records");
        let suffix = format!(".{}", service());
        let mut result = std::collections::BTreeMap::new();
        for entry in unsafe { std::slice::from_raw_parts(entries, count as usize) } {
            let target = unsafe { (**entry).TargetName.to_string() }?;
            if let Some(key) = target.strip_suffix(&suffix) {
                if let Some(value) = get(key)? {
                    result.insert(key.to_owned(), value);
                }
            }
        }
        Ok(result)
    }

    pub fn set(key: &str, secret: &str) -> anyhow::Result<()> {
        Entry::new(service(), key)?.set_password(secret)?;
        Ok(())
    }

    pub fn get(key: &str) -> anyhow::Result<Option<String>> {
        match Entry::new(service(), key)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(Error::NoEntry) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn delete(key: &str) -> anyhow::Result<()> {
        match Entry::new(service(), key)?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(all(not(windows), not(test)))]
mod imp {
    //! Insecure development fallback. The product runs on Windows, where secrets
    //! go to the Credential Manager instead of this file.
    use std::collections::HashMap;

    use crate::config::config_dir;

    fn path() -> std::path::PathBuf {
        config_dir().join("secrets-dev.json")
    }

    fn load() -> HashMap<String, String> {
        std::fs::read(path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn store(map: &HashMap<String, String>) -> anyhow::Result<()> {
        std::fs::create_dir_all(config_dir())?;
        std::fs::write(path(), serde_json::to_vec_pretty(map)?)?;
        Ok(())
    }

    pub fn set(key: &str, secret: &str) -> anyhow::Result<()> {
        tracing::warn!("storing secret in an insecure dev file (non-Windows build)");
        let mut map = load();
        map.insert(key.to_string(), secret.to_string());
        store(&map)
    }

    pub fn get(key: &str) -> anyhow::Result<Option<String>> {
        Ok(load().get(key).cloned())
    }
    pub fn snapshot() -> anyhow::Result<std::collections::BTreeMap<String, String>> {
        Ok(load().into_iter().collect())
    }

    pub fn delete(key: &str) -> anyhow::Result<()> {
        let mut map = load();
        map.remove(key);
        store(&map)
    }
}

pub use imp::{delete, get, set, snapshot};

// Unit tests must never read or modify an installed engine's credential store.
#[cfg(test)]
mod imp {
    use std::{
        collections::HashMap,
        sync::{Mutex, OnceLock},
    };
    fn store() -> &'static Mutex<HashMap<String, String>> {
        static STORE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
        STORE.get_or_init(Mutex::default)
    }
    pub fn set(key: &str, secret: &str) -> anyhow::Result<()> {
        store().lock().unwrap().insert(key.into(), secret.into());
        Ok(())
    }
    pub fn get(key: &str) -> anyhow::Result<Option<String>> {
        Ok(store().lock().unwrap().get(key).cloned())
    }
    pub fn snapshot() -> anyhow::Result<std::collections::BTreeMap<String, String>> {
        Ok(store()
            .lock()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect())
    }
    pub fn delete(key: &str) -> anyhow::Result<()> {
        store().lock().unwrap().remove(key);
        Ok(())
    }
}
