//! Persisted, machine-local fallback identity and separately installed PEM pairs.
use crate::config::{random_key, Config};
use anyhow::{bail, Context};
use rustls::pki_types::{pem::PemObject, CertificateDer};
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

fn directory(path: &Path) -> anyhow::Result<PathBuf> {
    let dir = path
        .parent()
        .context("configuration has no parent directory")?
        .join("web-tls");
    std::fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(dir)
}

fn write_private(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

pub fn machine_paths(path: &Path) -> anyhow::Result<(PathBuf, PathBuf)> {
    let dir = path
        .parent()
        .context("configuration has no parent directory")?
        .join("web-tls");
    Ok((dir.join("machine-cert.pem"), dir.join("machine-key.pem")))
}

pub async fn validate_pair(cert: &[u8], key: &[u8]) -> anyhow::Result<()> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    axum_server::tls_rustls::RustlsConfig::from_pem(cert.to_vec(), key.to_vec())
        .await
        .context("invalid certificate/private-key pair")?;
    Ok(())
}

/// Resolve the automatic certificate without changing the saved transport mode.
pub async fn prepare(config: &mut Config, path: &Path) -> anyhow::Result<()> {
    if !config.enforce_tls {
        return Ok(());
    }
    if config.certificate.is_none() {
        let (cert, key) = machine_paths(path)?;
        if !cert.exists() && !key.exists() {
            directory(path)?;
            let mut names = vec!["localhost".into(), "127.0.0.1".into(), "::1".into()];
            if let Ok(name) = std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")) {
                if !name.is_empty() {
                    names.push(name);
                }
            }
            if !config.listen.ip().is_unspecified() {
                names.push(config.listen.ip().to_string());
            }
            if let Ok(url) = url::Url::parse(&config.public_url) {
                if let Some(host) = url.host_str() {
                    names.push(host.into());
                }
            }
            names.sort();
            names.dedup();
            let identity = rcgen::generate_simple_self_signed(names)?;
            write_private(&key, identity.key_pair.serialize_pem().as_bytes())?;
            if let Err(error) = write_private(&cert, identity.cert.pem().as_bytes()) {
                let _ = std::fs::remove_file(&key);
                return Err(error);
            }
        }
        if !cert.exists() || !key.exists() {
            bail!(
                "machine certificate is incomplete; install a replacement certificate separately"
            );
        }
        config.certificate = Some(cert);
        config.private_key = Some(key);
    }
    validate_pair(
        &std::fs::read(config.certificate.as_ref().unwrap())?,
        &std::fs::read(config.private_key.as_ref().unwrap())?,
    )
    .await
}

/// Validate before touching active settings; retain the previous pair on failure.
pub async fn install(
    config: &mut Config,
    path: &Path,
    certificate: &Path,
    private_key: &Path,
) -> anyhow::Result<()> {
    let cert = std::fs::read(certificate).context("read certificate PEM")?;
    let key = std::fs::read(private_key).context("read private-key PEM")?;
    install_pem(config, path, &cert, &key).await
}

/// Install an uploaded pair without accepting client-supplied server file paths.
pub async fn install_pem(
    config: &mut Config,
    path: &Path,
    cert: &[u8],
    key: &[u8],
) -> anyhow::Result<()> {
    validate_pair(cert, key).await?;
    let dir = directory(path)?;
    let id = random_key();
    let cert_path = dir.join(format!("installed-{id}-cert.pem"));
    let key_path = dir.join(format!("installed-{id}-key.pem"));
    write_private(&key_path, key)?;
    let result = (|| {
        write_private(&cert_path, cert)?;
        let mut next = config.clone();
        next.certificate = Some(cert_path.canonicalize()?);
        next.private_key = Some(key_path.canonicalize()?);
        next.save(path)?;
        *config = next;
        anyhow::Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(key_path);
        let _ = std::fs::remove_file(cert_path);
    }
    result
}

pub fn fingerprint(path: &Path) -> anyhow::Result<[u8; 32]> {
    let cert = CertificateDer::from_pem_slice(&std::fs::read(path)?)?;
    Ok(Sha256::digest(cert.as_ref()).into())
}

/// Diagnostics trust exactly the configured certificate, including the automatic
/// self-signed identity. They still verify TLS handshake signatures; neither CA
/// trust nor a configured public hostname is required for this local pin check.
#[derive(Debug)]
struct PinnedCertificate {
    expected: [u8; 32],
    algorithms: rustls::crypto::WebPkiSupportedAlgorithms,
}
impl rustls::client::danger::ServerCertVerifier for PinnedCertificate {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        use subtle::ConstantTimeEq;
        if bool::from(
            self.expected
                .ct_eq(&<[u8; 32]>::from(Sha256::digest(cert.as_ref()))),
        ) {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(
                "listener certificate fingerprint does not match this configuration".into(),
            ))
        }
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, signature, &self.algorithms)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, signature, &self.algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

pub fn diagnostic_client(expected: [u8; 32]) -> anyhow::Result<rustls::ClientConfig> {
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    let algorithms = provider.signature_verification_algorithms;
    Ok(
        rustls::ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(PinnedCertificate {
                expected,
                algorithms,
            }))
            .with_no_client_auth(),
    )
}
