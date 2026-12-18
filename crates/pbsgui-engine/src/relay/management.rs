//! Authenticated controller-side enrollment and bounded service configuration.
use super::{proto::ManagedAction, server, setup};
use anyhow::{ensure, Context};
use pbsgui_ipc::Request;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

static GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enrollment {
    pub schema: u32,
    pub agent_name: String,
    pub proxy_addr: String,
    pub proxy_fingerprint: String,
    pub token: String,
}
impl Enrollment {
    pub fn validate(&self) -> anyhow::Result<()> {
        ensure!(self.schema == 1, "Unsupported service enrollment format");
        validate_name(&self.agent_name)?;
        validate_controller(&self.proxy_addr)?;
        ensure!(
            self.proxy_fingerprint.len() == 64
                && self
                    .proxy_fingerprint
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit()),
            "Invalid controller certificate fingerprint"
        );
        ensure!(
            self.token.len() == 64 && self.token.bytes().all(|c| c.is_ascii_hexdigit()),
            "Invalid service enrollment credential"
        );
        Ok(())
    }
}
fn validate_name(name: &str) -> anyhow::Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 64
            && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'),
        "Service names use 1-64 letters, digits or dashes"
    );
    Ok(())
}
fn validate_controller(address: &str) -> anyhow::Result<u16> {
    ensure!(
        address.len() <= 255
            && !address.chars().any(char::is_whitespace)
            && !address.contains(['@', '/', '\\', '?', '#']),
        "Enter the reachable controller hostname:port"
    );
    let url = url::Url::parse(&format!("https://{address}"))?;
    ensure!(
        url.host_str()
            .is_some_and(|h| !matches!(h, "0.0.0.0" | "::" | "[::]" | "*")),
        "Use a reachable controller hostname, not an all-interface listen address"
    );
    let port = address
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse::<u16>().ok())
        .context("Include the controller relay port, normally 8317")?;
    ensure!(port > 0, "Invalid controller port");
    Ok(port)
}
fn file() -> anyhow::Result<setup::ServerFile> {
    match std::fs::read(setup::server_file_path()) {
        Ok(bytes) => {
            ensure!(
                bytes.len() <= 65536,
                "Controller service registry is too large"
            );
            let file: setup::ServerFile = serde_json::from_slice(&bytes)
                .context("Invalid controller service registry; existing settings were preserved")?;
            ensure!(
                file.port > 0 && file.agents.len() <= 256,
                "Invalid controller service registry"
            );
            let mut names = std::collections::HashSet::new();
            for name in &file.agents {
                validate_name(name)?;
                ensure!(
                    names.insert(name.to_ascii_lowercase()),
                    "Duplicate service names in the controller registry"
                );
            }
            Ok(file)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(setup::ServerFile {
            enabled: true,
            bind: "0.0.0.0".into(),
            port: 8317,
            agents: vec![],
        }),
        Err(e) => Err(e.into()),
    }
}
fn registered_name(name: &str) -> anyhow::Result<String> {
    file()?
        .agents
        .into_iter()
        .find(|n| n.eq_ignore_ascii_case(name))
        .context("Backup service is not enrolled")
}
fn view() -> anyhow::Result<Value> {
    let f = file()?;
    Ok(
        json!({"bind":f.bind,"port":f.port,"enabled":f.enabled,"listening":server::global().is_some(),"agents":setup::agent_infos(),"build":option_env!("PBSGUI_BUILD").unwrap_or("development")}),
    )
}
pub async fn handle(request: Request) -> anyhow::Result<Value> {
    match request {
        Request::GetBackupServiceSetup => view(),
        Request::EnrollBackupService {
            name,
            controller,
            confirmed,
        } => {
            ensure!(confirmed, "Review and confirm this service enrollment");
            validate_name(&name)?;
            let port = validate_controller(&controller)?;
            let _guard = GATE.lock().await;
            crate::config::ensure_dirs()?;
            let mut f = file()?;
            ensure!(!f.agents.iter().any(|n|n.eq_ignore_ascii_case(&name)),"This service name is already enrolled; unlink the old registration before enrolling a replacement");
            ensure!(
                f.agents.len() < 256,
                "Controller service registration limit reached"
            );
            if !setup::server_file_path().exists() {
                f.port = port;
            }
            ensure!(
                f.enabled && f.port == port,
                "The reachable controller address must use its enabled relay port {}",
                f.port
            );
            let tls = super::tls::server_tls(&setup::tls_dir())?;
            if server::global().is_none() {
                setup::start_server(&f).await?;
            }
            ensure!(
                !server::global().unwrap().has_credential(&name)
                    && crate::secrets::get(&setup::agent_token_key(&name))?.is_none(),
                "An existing service credential needs local review; no credential was replaced"
            );
            let token = format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            );
            crate::secrets::set(&setup::agent_token_key(&name), &token)?;
            f.agents.push(name.clone());
            if let Err(error) = crate::signed::write_atomic(
                &setup::server_file_path(),
                &serde_json::to_vec_pretty(&f)?,
            ) {
                let _ = crate::secrets::delete(&setup::agent_token_key(&name));
                return Err(error);
            }
            server::global()
                .context("Relay listener did not start")?
                .add_credential(name.clone(), token.clone())?;
            let enrollment = Enrollment {
                schema: 1,
                agent_name: name,
                proxy_addr: controller,
                proxy_fingerprint: tls.fingerprint,
                token,
            };
            Ok(json!({"enrollment":enrollment,"setup":view()?}))
        }
        Request::RemoveBackupService { name } => {
            validate_name(&name)?;
            let _guard = GATE.lock().await;
            let name = registered_name(&name)?;
            ensure!(
                !crate::connstore::sql_connections().list().iter().any(|c| c
                    .relay_agent
                    .as_deref()
                    == Some(name.as_str())
                    || c.replicas
                        .iter()
                        .any(|r| r.relay_agent.as_deref() == Some(name.as_str()))),
                "Remove this service's SQL connection/replica bindings before unlinking it"
            );
            let mut f = file()?;
            if let Some(server) = server::global() {
                server.remove_credential(&name)?;
            }
            f.agents.retain(|n| n != &name);
            crate::signed::write_atomic(
                &setup::server_file_path(),
                &serde_json::to_vec_pretty(&f)?,
            )?;
            crate::secrets::delete(&setup::agent_token_key(&name))?;
            Ok(
                json!({"message":"Service registration revoked. No remote software or staged backup files were removed.","setup":view()?}),
            )
        }
        Request::GetBackupServiceConfig { name } => {
            let name = registered_name(&name)?;
            server::global()
                .context("Relay listener is not running")?
                .manage(&name, ManagedAction::Status)
                .await
        }
        Request::ConfigureBackupService {
            name,
            writer_identities,
        } => {
            let name = registered_name(&name)?;
            let connections = crate::connstore::sql_connections().list();
            let bound: Vec<_> = connections
                .iter()
                .filter(|c| {
                    c.relay_agent.as_deref() == Some(name.as_str())
                        || c.replicas
                            .iter()
                            .any(|r| r.relay_agent.as_deref() == Some(name.as_str()))
                })
                .map(|c| c.id.as_str())
                .collect();
            ensure!(
                !crate::sql::native::pending()?
                    .iter()
                    .any(|p| p["connection_id"]
                        .as_str()
                        .is_some_and(|id| bound.contains(&id))),
                "Finish or recover pending SQL backups before changing service staging access"
            );
            server::global()
                .context("Relay listener is not running")?
                .manage(&name, ManagedAction::Configure { writer_identities })
                .await
        }
        _ => anyhow::bail!("Unsupported backup service operation"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn enrollment_rejects_shell_fragments_bad_ports_and_wildcard_hosts() {
        for name in ["", "a b", "a;Write-Host", "../agent"] {
            assert!(super::validate_name(name).is_err());
        }
        for host in [
            "0.0.0.0:8317",
            "[::]:8317",
            "host",
            "host:99999",
            "user@host:8317",
            "host:8317/path",
        ] {
            assert!(super::validate_controller(host).is_err(), "{host}");
        }
        assert_eq!(super::validate_controller("dbproxy:8317").unwrap(), 8317);
    }
}
