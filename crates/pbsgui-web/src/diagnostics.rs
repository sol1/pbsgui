use crate::{config::Config, tls};
use serde::Serialize;
use std::{
    net::{IpAddr, SocketAddr, TcpListener},
    path::Path,
    time::Duration,
};

#[derive(Serialize)]
pub struct Check {
    pub name: String,
    pub passed: bool,
    pub detail: String,
}
#[derive(Default, Serialize)]
pub struct Report {
    pub checks: Vec<Check>,
    pub warnings: Vec<String>,
}
impl Report {
    pub fn passed(&self) -> bool {
        self.checks.iter().all(|check| check.passed)
    }
    fn add(&mut self, name: &str, result: anyhow::Result<String>) {
        let (passed, detail) = match result {
            Ok(detail) => (true, detail),
            Err(error) => (false, format!("{error:#}")),
        };
        self.checks.push(Check {
            name: name.into(),
            passed,
            detail,
        });
    }
    pub fn print(&self, json: bool) -> anyhow::Result<()> {
        if json {
            println!("{}", serde_json::to_string_pretty(self)?);
        } else {
            for check in &self.checks {
                println!(
                    "{} {}: {}",
                    if check.passed { "PASS" } else { "FAIL" },
                    check.name,
                    check.detail
                );
            }
            for warning in &self.warnings {
                println!("WARN {warning}");
            }
        }
        Ok(())
    }
}

pub async fn run(
    config: &Config,
    path: &Path,
    host: Option<&str>,
    preflight: bool,
    require_engine: bool,
    seconds: u64,
) -> Report {
    let mut report = Report::default();
    report.add("configuration", config.validate().map(|_| "valid".into()));
    if !report.passed() {
        return report;
    }
    if !config.enabled {
        report.add("enabled", Err(anyhow::anyhow!("web interface is disabled")));
        return report;
    }
    let (certificate, private_key) = match (&config.certificate, &config.private_key) {
        (Some(cert), Some(key)) => (cert.clone(), key.clone()),
        _ => match tls::machine_paths(path) {
            Ok(paths) => paths,
            Err(error) => {
                report.add("certificate", Err(error));
                return report;
            }
        },
    };
    if config.enforce_tls {
        if preflight
            && config.certificate.is_none()
            && !certificate.exists()
            && !private_key.exists()
        {
            report.add(
                "certificate",
                Ok("machine certificate will be generated at first HTTPS startup".into()),
            );
        } else {
            report.add(
                "certificate",
                async {
                    tls::validate_pair(
                        &std::fs::read(&certificate)?,
                        &std::fs::read(&private_key)?,
                    )
                    .await?;
                    anyhow::Ok("certificate and private key match; CA trust is not required".into())
                }
                .await,
            );
        }
    }
    if preflight {
        report.add(
            "port available",
            TcpListener::bind(config.listen)
                .map(|listener| {
                    drop(listener);
                    format!("{} can be bound on this machine", config.listen)
                })
                .map_err(Into::into),
        );
        return report;
    }
    let timeout = Duration::from_secs(seconds);
    let default_host = if config.listen.ip().is_unspecified() {
        if config.listen.is_ipv4() {
            "127.0.0.1".into()
        } else {
            "::1".into()
        }
    } else {
        config.listen.ip().to_string()
    };
    let host = host.unwrap_or(&default_host);
    let tcp = tokio::time::timeout(
        timeout,
        tokio::net::TcpStream::connect((host, config.listen.port())),
    )
    .await;
    match tcp {
        Ok(Ok(stream)) => {
            let peer = match stream.peer_addr() {
                Ok(peer) => peer,
                Err(error) => {
                    report.add("TCP port open", Err(error.into()));
                    return report;
                }
            };
            report.add("TCP port open", Ok(format!("{peer} accepted a connection")));
        }
        Ok(Err(error)) => {
            report.add("TCP port open", Err(error.into()));
            return report;
        }
        Err(_) => {
            report.add(
                "TCP port open",
                Err(anyhow::anyhow!("connection timed out after {seconds}s")),
            );
            return report;
        }
    };
    let scheme = if config.enforce_tls { "https" } else { "http" };
    let address = host
        .parse::<IpAddr>()
        .map(|ip| SocketAddr::new(ip, config.listen.port()).to_string())
        .unwrap_or_else(|_| format!("{host}:{}", config.listen.port()));
    let url = format!("{scheme}://{address}");
    let expected_host = config.restrict_public_url.then(|| {
        let public = url::Url::parse(&config.public_url).expect("validated URL");
        public[url::Position::BeforeHost..url::Position::AfterPort].to_owned()
    });
    let client = (|| -> anyhow::Result<reqwest::Client> {
        let mut builder = reqwest::Client::builder()
            .http1_only()
            .no_proxy()
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::none());
        if config.enforce_tls {
            builder = builder
                .use_preconfigured_tls(tls::diagnostic_client(tls::fingerprint(&certificate)?)?);
        }
        Ok(builder.build()?)
    })();
    let client = match client {
        Ok(client) => client,
        Err(error) => {
            report.add("transport", Err(error));
            return report;
        }
    };
    let request = |endpoint: &str| {
        let request = client.get(format!("{url}{endpoint}"));
        if let Some(host) = &expected_host {
            request.header(reqwest::header::HOST, host)
        } else {
            request
        }
    };
    let health = async {
        let response = request("/health/live").send().await?;
        anyhow::ensure!(
            response.status().is_success(),
            "health endpoint returned {}",
            response.status()
        );
        let body: serde_json::Value = serde_json::from_slice(&response.bytes().await?)?;
        anyhow::ensure!(
            body["status"] == "ok",
            "port belongs to another service, not PBSGui"
        );
        anyhow::Ok(format!(
            "PBSGui health endpoint passed over {scheme}{}",
            if config.enforce_tls {
                " with the expected certificate pin"
            } else {
                ""
            }
        ))
    }
    .await;
    report.add("web transport", health);
    if report.passed() {
        let readiness = async {
            let response = request("/health/ready").send().await?;
            anyhow::ensure!(
                response.status().is_success(),
                "engine readiness returned {}",
                response.status()
            );
            anyhow::Ok("engine is reachable through the web host".into())
        }
        .await;
        if require_engine || readiness.is_ok() {
            report.add("engine readiness", readiness);
        } else {
            report.warnings.push(
                "engine is unavailable; use --require-engine to make this a failing check".into(),
            );
        }
    }
    report.warnings.push(format!("A local TCP check cannot prove inbound firewall/routing access. From another Windows machine run Test-NetConnection SERVER -Port {}.", config.listen.port()));
    report
}
