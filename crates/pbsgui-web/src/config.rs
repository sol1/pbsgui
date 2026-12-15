use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
};

use anyhow::{bail, Context};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub enabled: bool,
    pub listen: SocketAddr,
    /// Exact browser origin, also used to reject DNS rebinding and CSRF.
    pub public_url: String,
    pub certificate: Option<PathBuf>,
    pub private_key: Option<PathBuf>,
    pub access_key_hash: String,
    pub session_minutes: u64,
    pub engine_socket: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            listen: "127.0.0.1:8079".parse().unwrap(),
            public_url: "http://127.0.0.1:8079".into(),
            certificate: None,
            private_key: None,
            access_key_hash: String::new(),
            session_minutes: 30,
            engine_socket: pbsgui_ipc::DEFAULT_SOCKET.into(),
        }
    }
}

impl Config {
    pub fn validate(&self) -> anyhow::Result<()> {
        let url = url::Url::parse(&self.public_url).context("invalid public URL")?;
        let tls = self.certificate.is_some() && self.private_key.is_some();
        if self.certificate.is_some() != self.private_key.is_some() {
            bail!("both a PEM certificate and private key are required for TLS");
        }
        if !self.listen.ip().is_loopback() && !tls {
            bail!("remote access requires TLS; configure a certificate and private key");
        }
        if url.scheme() != if tls { "https" } else { "http" }
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || self.public_url != url.origin().ascii_serialization()
        {
            bail!("public URL must be an origin, such as https://backup.example:8079 (no trailing slash)");
        }
        if self.listen.port() == 0 || url.port_or_known_default() != Some(self.listen.port()) {
            bail!("public URL port must match the listener port");
        }
        if self.access_key_hash.len() != 64
            || !self.access_key_hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            bail!("no valid access key; run pbsgui-config and rotate the access key");
        }
        if !(1..=1440).contains(&self.session_minutes) {
            bail!("session length must be between 1 and 1440 minutes");
        }
        if self.engine_socket.is_empty() {
            bail!("engine socket cannot be empty");
        }
        Ok(())
    }

    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let data = std::fs::read(path)
            .with_context(|| format!("read {}; run pbsgui-config first", path.display()))?;
        let config: Self = serde_json::from_slice(&data).context("invalid web configuration")?;
        config.validate()?;
        Ok(config)
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        self.validate()?;
        // Write a complete document before replacement so a failed write does not
        // truncate the currently usable configuration. The directory is admin-only.
        let temporary = path.with_extension("json.new");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        use std::io::Write;
        let mut file = options.open(&temporary)?;
        file.write_all(&serde_json::to_vec_pretty(self)?)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(temporary, path)?;
        Ok(())
    }

    pub fn rotate_key(&mut self) -> String {
        let key = random_key();
        self.access_key_hash = hash(&key);
        key
    }
}

pub fn hash(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

pub fn random_key() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn default_path() -> PathBuf {
    pbsgui_core::config::config_dir().join("web.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsecured_remote_listener_and_invalid_origins() {
        let mut c = Config::default();
        c.rotate_key();
        assert!(c.validate().is_ok());
        c.listen = "0.0.0.0:8079".parse().unwrap();
        assert!(c.validate().is_err());
        c.certificate = Some("cert.pem".into());
        c.private_key = Some("key.pem".into());
        c.public_url = "https://backup.example:8079".into();
        assert!(c.validate().is_ok());
        for bad in [
            "https://backup.example:8079/",
            "https://user:pass@backup.example:8079",
            "https://backup.example:8079/path",
            "https://backup.example:9000",
            "http://backup.example:8079",
        ] {
            c.public_url = bad.into();
            assert!(c.validate().is_err(), "{bad}");
        }
    }

    #[test]
    fn rotation_and_persistence_store_only_the_digest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("web.json");
        let mut c = Config::default();
        let key = c.rotate_key();
        c.save(&path).unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains(&key));
        assert_eq!(Config::load(&path).unwrap().access_key_hash, hash(&key));
        let new_key = c.rotate_key();
        c.save(&path).unwrap();
        assert_ne!(new_key, key);
        assert_eq!(Config::load(&path).unwrap().access_key_hash, hash(&new_key));
    }
}
