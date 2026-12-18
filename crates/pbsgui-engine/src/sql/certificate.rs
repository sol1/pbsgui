//! Inspect and pin the TLS peer before any SQL credentials are sent.
use anyhow::Context;
use base64::Engine;
use pbsgui_ipc::{SqlCertificatePreview, SqlCertificateTrust};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use tokio_util::compat::TokioAsyncWriteCompatExt;
use x509_parser::prelude::*;

#[cfg(test)]
mod tests;

pub fn fingerprint(der: &[u8]) -> String {
    Sha256::digest(der)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn validate(trust: Option<&SqlCertificateTrust>) -> anyhow::Result<()> {
    if pbsgui_core::tls::ignored() {
        return Ok(());
    }
    if let Some(trust) = trust {
        anyhow::ensure!(
            trust.sha256.len() == 64 && trust.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
            "Preview and explicitly accept the SQL server certificate before trusting it."
        );
    }
    Ok(())
}

pub fn configure(
    config: &mut tiberius::Config,
    trust: Option<&SqlCertificateTrust>,
) -> anyhow::Result<()> {
    if pbsgui_core::tls::ignored() {
        config.trust_cert();
        return Ok(());
    }
    validate(trust)?;
    if let Some(trust) = trust {
        let expected = trust.sha256.clone();
        config.trust_cert();
        config.server_certificate_validator(move |der| {
            if !fingerprint(der).eq_ignore_ascii_case(&expected) {
                return Err(tiberius::error::Error::Tls("SQL server certificate changed. Preview and accept the new certificate before reconnecting.".into()));
            }
            Ok(())
        });
    }
    Ok(())
}

pub async fn preview(server: &str, port: Option<u16>) -> anyhow::Result<SqlCertificatePreview> {
    let host = server.split('\\').next().unwrap_or(server).trim();
    anyhow::ensure!(!host.is_empty(), "Enter a SQL server host.");
    let port = port.unwrap_or(1433);
    anyhow::ensure!(port != 0, "SQL port must be 1–65535.");
    let observed = Arc::new(Mutex::new(None::<Vec<u8>>));
    let captured = observed.clone();
    let mut config = tiberius::Config::new();
    config.host(host);
    config.port(port);
    config.encryption(tiberius::EncryptionLevel::Required);
    config.trust_cert();
    config.server_certificate_validator(move |der| {
        if der.len() <= 65536 {
            *captured.lock().unwrap() = Some(der.to_vec());
        }
        // Always stop before LOGIN7; the preview has no credentials.
        Err(tiberius::error::Error::Tls(
            "Certificate preview complete; login intentionally stopped.".into(),
        ))
    });
    let result = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        let tcp = tokio::net::TcpStream::connect((host, port)).await?;
        tcp.set_nodelay(true)?;
        tiberius::Client::connect(config, tcp.compat_write()).await
    })
    .await
    .context("SQL certificate preview timed out")?;
    let der = observed.lock().unwrap().take().with_context(|| {
        format!(
            "Could not preview SQL TLS certificate: {}",
            result.err().map(|e| e.to_string()).unwrap_or_default()
        )
    })?;
    describe(server, port, &der)
}

pub(crate) fn describe(
    server: &str,
    port: u16,
    der: &[u8],
) -> anyhow::Result<SqlCertificatePreview> {
    let (_, cert) = parse_x509_certificate(der)
        .map_err(|_| anyhow::anyhow!("Server supplied an unreadable X.509 certificate"))?;
    let dns_names = cert
        .subject_alternative_name()
        .ok()
        .flatten()
        .map(|ext| {
            ext.value
                .general_names
                .iter()
                .map(|name| format!("{name}"))
                .collect()
        })
        .unwrap_or_default();
    let encoded = base64::engine::general_purpose::STANDARD.encode(der);
    let lines = encoded
        .as_bytes()
        .chunks(64)
        .map(|line| std::str::from_utf8(line).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    Ok(SqlCertificatePreview {
        server: server.to_string(),
        port,
        sha256: fingerprint(der),
        subject: cert.subject().to_string(),
        issuer: cert.issuer().to_string(),
        not_before: cert.validity().not_before.to_string(),
        not_after: cert.validity().not_after.to_string(),
        dns_names,
        pem: format!("-----BEGIN CERTIFICATE-----\n{lines}\n-----END CERTIFICATE-----\n"),
    })
}
