//! Authenticated web-host configuration; never expose key hashes or private PEMs.
use std::{
    net::TcpListener,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{mpsc, Mutex as AsyncMutex};

use crate::{
    config::{hash, Config},
    server::{self, App},
    tls,
};

type Problem = (StatusCode, Json<Value>);
fn problem(status: StatusCode, message: impl ToString) -> Problem {
    (status, Json(json!({"error": message.to_string()})))
}

#[derive(Clone, Default)]
pub(crate) struct RestartStatus {
    pub pending: bool,
    pub error: Option<String>,
}

pub(crate) struct Restart {
    pub saved: Config,
    pub runtime: Config,
    pub tls: Option<axum_server::tls_rustls::RustlsConfig>,
    pub listener: Option<TcpListener>,
}

#[derive(Clone)]
pub(crate) struct Context {
    pub path: PathBuf,
    pub active: Config,
    pub active_certificate: Certificate,
    pub gate: Arc<AsyncMutex<()>>,
    pub restart: Option<mpsc::Sender<Restart>>,
    pub status: Arc<Mutex<RestartStatus>>,
}

impl Context {
    pub fn new(path: PathBuf, active: Config) -> Self {
        let active_certificate = certificate(&active, &path);
        Self {
            path,
            active,
            active_certificate,
            gate: Arc::new(AsyncMutex::new(())),
            restart: None,
            status: Arc::new(Mutex::new(RestartStatus::default())),
        }
    }

    fn load(&self) -> Result<Config, Problem> {
        Config::load(&self.path).map_err(|_| {
            problem(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Cannot read valid web settings. Check the configuration using pbsgui-config.",
            )
        })
    }

    fn checked(&self, expected: &str) -> Result<Config, Problem> {
        if self.status.lock().unwrap().pending {
            return Err(problem(
                StatusCode::CONFLICT,
                "A web restart is already in progress.",
            ));
        }
        let config = self.load()?;
        if revision(&config) != expected {
            return Err(problem(
                StatusCode::CONFLICT,
                "Settings changed since this page was loaded. Reload settings and try again.",
            ));
        }
        Ok(config)
    }

    fn view(&self, saved: &Config) -> View {
        let state = self.status.lock().unwrap().clone();
        let selected = certificate(saved, &self.path);
        View {
            deployment_version: crate::deployment_version(),
            firewall_command: crate::firewall::command(saved.listen.port()),
            firewall_target: crate::firewall::target_server(),
            saved: Options::from(saved),
            active: Options::from(&self.active),
            restart_required: revision(saved) != revision(&self.active)
                || selected != self.active_certificate,
            certificate: selected,
            active_certificate: self.active_certificate.clone(),
            revision: revision(saved),
            can_restart: self.restart.is_some(),
            restart_in_progress: state.pending,
            last_restart_error: state.error,
        }
    }
}

#[derive(Serialize, PartialEq, Eq)]
pub(crate) struct Options {
    listen: std::net::SocketAddr,
    public_url: String,
    enforce_tls: bool,
    restrict_public_url: bool,
    session_minutes: u64,
}
impl From<&Config> for Options {
    fn from(c: &Config) -> Self {
        Self {
            listen: c.listen,
            public_url: c.public_url.clone(),
            enforce_tls: c.enforce_tls,
            restrict_public_url: c.restrict_public_url,
            session_minutes: c.session_minutes,
        }
    }
}

#[derive(Clone, Serialize, PartialEq, Eq)]
pub(crate) struct Certificate {
    mode: &'static str,
    fingerprint_sha256: Option<String>,
}

fn certificate(config: &Config, path: &std::path::Path) -> Certificate {
    let automatic = tls::machine_paths(path).ok().map(|paths| paths.0);
    let selected = config.certificate.as_ref().or(automatic.as_ref());
    Certificate {
        mode: if config.certificate.is_some() {
            "custom"
        } else {
            "machine"
        },
        fingerprint_sha256: selected
            .and_then(|path| tls::fingerprint(path).ok())
            .map(|digest| digest.iter().map(|b| format!("{b:02x}")).collect()),
    }
}

fn revision(config: &Config) -> String {
    hash(&serde_json::to_string(config).expect("serializable configuration"))
}

#[derive(Serialize)]
pub(crate) struct View {
    deployment_version: &'static str,
    firewall_command: String,
    firewall_target: String,
    saved: Options,
    active: Options,
    certificate: Certificate,
    active_certificate: Certificate,
    revision: String,
    restart_required: bool,
    can_restart: bool,
    restart_in_progress: bool,
    last_restart_error: Option<String>,
}

fn context(app: &App) -> Result<&Context, Problem> {
    app.settings.as_ref().ok_or_else(|| {
        problem(
            StatusCode::SERVICE_UNAVAILABLE,
            "This embedded host has no configuration file. Use pbsgui-config.",
        )
    })
}

pub(crate) async fn get(State(app): State<App>) -> Result<Json<View>, Problem> {
    let context = context(&app)?;
    Ok(Json(context.view(&context.load()?)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Update {
    revision: String,
    listen: std::net::SocketAddr,
    public_url: String,
    enforce_tls: bool,
    restrict_public_url: bool,
    session_minutes: u64,
}

pub(crate) async fn save(
    State(app): State<App>,
    Json(update): Json<Update>,
) -> Result<Json<View>, Problem> {
    let context = context(&app)?;
    let _guard = context.gate.lock().await;
    let mut config = context.checked(&update.revision)?;
    if update.public_url.len() > 2048 {
        return Err(problem(
            StatusCode::BAD_REQUEST,
            "Browser URL must be at most 2048 bytes.",
        ));
    }
    config.listen = update.listen;
    config.public_url = update.public_url;
    config.enforce_tls = update.enforce_tls;
    config.restrict_public_url = update.restrict_public_url;
    config.session_minutes = update.session_minutes;
    config
        .validate()
        .map_err(|error| problem(StatusCode::BAD_REQUEST, error))?;
    config.save(&context.path).map_err(|_| {
        problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not save web settings.",
        )
    })?;
    tracing::info!("web administrator saved listener/session settings; restart required");
    Ok(Json(context.view(&config)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Upload {
    revision: String,
    certificate_pem: String,
    private_key_pem: String,
}

pub(crate) async fn install_certificate(
    State(app): State<App>,
    Json(upload): Json<Upload>,
) -> Result<Json<View>, Problem> {
    if !app.config.enforce_tls {
        return Err(problem(StatusCode::FORBIDDEN, "Certificate uploads require HTTPS. Enable TLS with the automatic machine certificate and restart first, or install the pair locally using pbsgui-config."));
    }
    let context = context(&app)?;
    let _guard = context.gate.lock().await;
    let mut config = context.checked(&upload.revision)?;
    tls::install_pem(&mut config, &context.path, upload.certificate_pem.as_bytes(), upload.private_key_pem.as_bytes())
        .await.map_err(|_| problem(StatusCode::BAD_REQUEST, "Invalid certificate/private-key pair, or the protected certificate files could not be saved. No certificate was selected."))?;
    tracing::info!("web administrator installed a certificate; TLS enforcement unchanged");
    Ok(Json(context.view(&config)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Revision {
    revision: String,
}

pub(crate) async fn machine_certificate(
    State(app): State<App>,
    Json(input): Json<Revision>,
) -> Result<Json<View>, Problem> {
    let context = context(&app)?;
    let _guard = context.gate.lock().await;
    let mut config = context.checked(&input.revision)?;
    config.certificate = None;
    config.private_key = None;
    config.save(&context.path).map_err(|_| {
        problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not select the machine certificate.",
        )
    })?;
    tracing::info!(
        "web administrator selected automatic machine certificate; TLS enforcement unchanged"
    );
    Ok(Json(context.view(&config)))
}

pub(crate) async fn restart(
    State(app): State<App>,
    Json(input): Json<Revision>,
) -> Result<(StatusCode, Json<Value>), Problem> {
    let context = context(&app)?;
    let _guard = context.gate.lock().await;
    let saved = context.checked(&input.revision)?;
    let sender = context.restart.as_ref().ok_or_else(|| {
        problem(
            StatusCode::NOT_IMPLEMENTED,
            "Restart this embedded host locally.",
        )
    })?;
    if !saved.enabled {
        return Err(problem(
            StatusCode::BAD_REQUEST,
            "Web interface is disabled in the configuration. Enable it locally with pbsgui-config.",
        ));
    }
    let mut runtime = saved.clone();
    tls::prepare(&mut runtime, &context.path)
        .await
        .map_err(|_| {
            problem(
                StatusCode::BAD_REQUEST,
                "TLS identity is invalid or unavailable. The current listener is unchanged.",
            )
        })?;
    let tls = server::runtime_tls(&runtime).await.map_err(|_| {
        problem(
            StatusCode::BAD_REQUEST,
            "Could not prepare TLS. The current listener is unchanged.",
        )
    })?;
    // Reserve a changed port before stopping the old listener. Changing only
    // the bind IP on the same port can require releasing the current socket;
    // the host restores the old listener if that later bind fails.
    let listener = if saved.listen != context.active.listen {
        match TcpListener::bind(saved.listen) {
            Ok(listener) => Some(listener),
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse && saved.listen.port() == context.active.listen.port() => None,
            Err(_) => return Err(problem(StatusCode::CONFLICT, "The requested listener cannot be opened. Check the IP address and port; the current listener is unchanged.")),
        }
    } else {
        None
    };
    context.status.lock().unwrap().pending = true;
    if sender
        .try_send(Restart {
            saved,
            runtime,
            tls,
            listener,
        })
        .is_err()
    {
        context.status.lock().unwrap().pending = false;
        return Err(problem(
            StatusCode::CONFLICT,
            "A restart could not be queued. The current listener is unchanged.",
        ));
    }
    tracing::info!("web administrator requested listener restart; sessions will be revoked");
    Ok((StatusCode::ACCEPTED, Json(json!({"restarting":true}))))
}

pub(crate) async fn test(
    State(app): State<App>,
) -> Result<Json<crate::diagnostics::Report>, Problem> {
    let context = context(&app)?;
    let report = crate::diagnostics::run(&app.config, &context.path, None, false, false, 3).await;
    tracing::info!(
        passed = report.passed(),
        "web administrator tested the active listener"
    );
    Ok(Json(report))
}

pub(crate) async fn firewall(
    State(app): State<App>,
    Json(input): Json<Revision>,
) -> Result<Json<crate::firewall::Report>, Problem> {
    let context = context(&app)?;
    let _guard = context.gate.lock().await;
    let saved = context.checked(&input.revision)?;
    Ok(Json(crate::firewall::try_enable(saved.listen.port()).await))
}
