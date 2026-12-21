use std::{
    collections::HashMap,
    convert::Infallible,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use pbsgui_ipc::{Reply, Request as EngineRequest};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{mpsc, Semaphore};
use tokio_stream::wrappers::ReceiverStream;

use crate::config::{hash, random_key, Config};

struct Auth {
    sessions: HashMap<String, WebSession>,
    attempts: u32,
    window: Instant,
}
struct WebSession {
    expires: Instant,
    engine_token: String,
}

#[derive(Clone)]
pub(crate) struct App {
    pub(crate) config: Config,
    pub(crate) settings: Option<crate::settings::Context>,
    auth: Arc<Mutex<Auth>>,
    // Limit privileged concurrent calls and keep long runs off the HTTP worker.
    calls: Arc<Semaphore>,
}

pub fn router(config: Config) -> Router {
    configured_router(config, None)
}

/// Configuration-backed router for embedding/tests, without a restart driver.
pub fn router_with_settings(config: Config, path: std::path::PathBuf) -> Router {
    let settings = crate::settings::Context::new(path, config.clone());
    configured_router(config, Some(settings))
}

fn configured_router(config: Config, settings: Option<crate::settings::Context>) -> Router {
    let app = App {
        config,
        settings,
        auth: Arc::new(Mutex::new(Auth {
            sessions: HashMap::new(),
            attempts: 0,
            window: Instant::now(),
        })),
        calls: Arc::new(Semaphore::new(32)),
    };
    Router::new()
        .route(
            "/",
            get(|| async {
                asset(
                    "text/html; charset=utf-8",
                    include_str!("../../../ui/index.html"),
                )
            }),
        )
        .route(
            "/styles.css",
            get(|| async {
                asset(
                    "text/css; charset=utf-8",
                    include_str!("../../../ui/styles.css"),
                )
            }),
        )
        .route(
            "/main.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_str!("../../../ui/main.js"),
                )
            }),
        )
        .route(
            "/transport.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_str!("../../../ui/transport.js"),
                )
            }),
        )
        .route(
            "/sql-native.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_str!("../../../ui/sql-native.js"),
                )
            }),
        )
        .route(
            "/accounts.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_str!("../../../ui/accounts.js"),
                )
            }),
        )
        .route("/api/session", post(login).delete(logout).get(session))
        .route(
            "/services.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_str!("../../../ui/services.js"),
                )
            }),
        )
        .route("/api/info", get(info))
        .route(
            "/updates.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_str!("../../../ui/updates.js"),
                )
            }),
        )
        .route(
            "/tls-settings.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_str!("../../../ui/tls-settings.js"),
                )
            }),
        )
        .route(
            "/configuration.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_str!("../../../ui/configuration.js"),
                )
            }),
        )
        .route(
            "/api/settings",
            get(crate::settings::get).put(crate::settings::save),
        )
        .route(
            "/api/settings/certificate",
            post(crate::settings::install_certificate),
        )
        .route(
            "/api/settings/certificate/machine",
            post(crate::settings::machine_certificate),
        )
        .route("/api/settings/restart", post(crate::settings::restart))
        .route("/api/settings/test", post(crate::settings::test))
        .route("/api/settings/firewall", post(crate::settings::firewall))
        .route(
            "/api/request",
            post(engine_request).layer(DefaultBodyLimit::max(32 * 1024 * 1024)),
        )
        .route(
            "/health/live",
            get(|| async { Json(json!({"status": "ok"})) }),
        )
        .route("/health/ready", get(ready))
        .fallback(|| async { StatusCode::NOT_FOUND })
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .layer(middleware::from_fn_with_state(app.clone(), protect))
        .with_state(app)
}

fn asset(content_type: &'static str, content: &'static str) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, content_type)], content)
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({"error": message}))).into_response()
}

fn session_key(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .find_map(|item| item.trim().strip_prefix("pbsgui_session=").map(hash))
}

fn engine_token(app: &App, headers: &HeaderMap) -> Option<String> {
    let key = session_key(headers)?;
    let mut auth = app.auth.lock().unwrap();
    auth.sessions
        .retain(|_, session| session.expires > Instant::now());
    auth.sessions.get(&key).map(|s| s.engine_token.clone())
}

pub(crate) async fn engine_query(app: &App, request: EngineRequest) -> Result<Reply, String> {
    let name = pbsgui_ipc::socket_name(&app.config.engine_socket).map_err(|e| e.to_string())?;
    let mut terminal = None;
    tokio::time::timeout(
        Duration::from_secs(15),
        pbsgui_ipc::send_request(name, &request, |reply| {
            if reply.is_terminal() {
                terminal = Some(reply)
            }
        }),
    )
    .await
    .map_err(|_| "Engine request timed out".to_string())?
    .map_err(|_| {
        "Backup engine is unavailable; install/start matching engine components".to_string()
    })?;
    match terminal {
        Some(Reply::Error { message }) => Err(message),
        Some(reply) => Ok(reply),
        None => Err("Engine returned no completion".into()),
    }
}
async fn current_user(app: &App, headers: &HeaderMap) -> Result<pbsgui_ipc::LocalUser, String> {
    let token = engine_token(app, headers).ok_or("Sign in")?;
    match engine_query(
        app,
        EngineRequest::Authenticated {
            token,
            request: Box::new(EngineRequest::AuthWhoami),
        },
    )
    .await?
    {
        Reply::AuthUser { user } => Ok(user),
        _ => Err("Sign in".into()),
    }
}

async fn protect(State(app): State<App>, request: Request, next: Next) -> Response {
    let url = app
        .config
        .restrict_public_url
        .then(|| url::Url::parse(&app.config.public_url).expect("validated URL"));
    let expected_host = url
        .as_ref()
        .map(|url| &url[url::Position::BeforeHost..url::Position::AfterPort]);
    let path = request.uri().path();
    let headers = request.headers();
    // HTTP/2 carries :authority in the URI instead of a Host header. Validate
    // both when supplied, so conflicting HTTP/1 absolute-form hosts also fail.
    let host_header = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    let host = request
        .uri()
        .authority()
        .map(|a| a.as_str())
        .or(host_header);
    let origin = headers.get(header::ORIGIN).and_then(|h| h.to_str().ok());
    let safe =
        request.method() == axum::http::Method::GET || request.method() == axum::http::Method::HEAD;
    let caller = if path.starts_with("/api/") && path != "/api/session" {
        current_user(&app, headers).await.ok()
    } else {
        None
    };
    let mut response = if app.config.restrict_public_url
        && (host != expected_host || host_header.is_some_and(|h| Some(h) != expected_host))
    {
        error(StatusCode::FORBIDDEN, "use the configured public URL")
    } else if (app.config.restrict_public_url
        && (origin.is_some_and(|o| o != app.config.public_url)
            || (!safe && origin != Some(app.config.public_url.as_str()))))
        || (!safe && headers.get("x-pbsgui-client").and_then(|v| v.to_str().ok()) != Some("web"))
    {
        error(StatusCode::FORBIDDEN, "same-origin requests required")
    } else if path.starts_with("/api/") && path != "/api/session" && caller.is_none() {
        error(
            StatusCode::UNAUTHORIZED,
            "sign in to manage this backup server",
        )
    } else if path.starts_with("/api/settings")
        && !safe
        && !caller.as_ref().is_some_and(|u| u.role.can_configure())
    {
        error(
            StatusCode::FORBIDDEN,
            "Config or Admin role required to change settings",
        )
    } else if path == "/api/settings/certificate" && !safe && !app.config.enforce_tls {
        error(StatusCode::FORBIDDEN, "Certificate uploads require HTTPS. Enable TLS with the automatic machine certificate and restart first, or install the pair locally using pbsgui-config.")
    } else {
        next.run(request).await
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    headers.insert("x-content-type-options", "nosniff".parse().unwrap());
    headers.insert("referrer-policy", "no-referrer".parse().unwrap());
    headers.insert("x-frame-options", "DENY".parse().unwrap());
    headers.insert("content-security-policy", "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'".parse().unwrap());
    response
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Login {
    #[serde(default)]
    action: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    challenge: Option<String>,
    #[serde(default)]
    realm: String,
    #[serde(default)]
    redirect_url: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    code: String,
}

async fn login(State(app): State<App>, Json(login): Json<Login>) -> Response {
    if !app.config.enforce_tls && login.username.contains('@') {
        return error(
            StatusCode::FORBIDDEN,
            "Proxmox sign-in requires HTTPS; enable TLS using pbsgui-config or sign in locally.",
        );
    }
    {
        let mut auth = app.auth.lock().unwrap();
        if auth.window.elapsed() >= Duration::from_secs(60) {
            auth.window = Instant::now();
            auth.attempts = 0;
        }
        if auth.attempts >= 10 {
            return error(
                StatusCode::TOO_MANY_REQUESTS,
                "Too many sign-in attempts; wait one minute",
            );
        }
        auth.attempts += 1;
    }
    let request = match login.action.as_str() {
        "openid_start" | "openid_finish" if !app.config.enforce_tls => {
            return error(StatusCode::FORBIDDEN, "OpenID sign-in requires HTTPS")
        }
        "openid_start" => EngineRequest::AuthOpenIdStart {
            realm: login.realm,
            redirect_url: login.redirect_url,
        },
        "openid_finish" => EngineRequest::AuthOpenIdFinish {
            state: login.state,
            code: login.code,
            redirect_url: login.redirect_url,
        },
        "provider" => EngineRequest::AuthProvider,
        "proxmox" => {
            if !app.config.enforce_tls {
                return error(StatusCode::FORBIDDEN,"Proxmox sign-in requires HTTPS. Enable TLS using pbsgui-config, or use the local desktop/CLI.");
            }
            EngineRequest::AuthProxmox {
                username: login.username,
                password: login.password,
                challenge: login.challenge,
            }
        }
        "unlock" => EngineRequest::AuthUnlock { key: login.key },
        "bootstrap" => EngineRequest::AuthBootstrap {
            key: login.key,
            username: login.username,
            password: login.password,
        },
        "" | "login" => EngineRequest::AuthLogin {
            username: login.username,
            password: login.password,
        },
        _ => return error(StatusCode::BAD_REQUEST, "Unknown authentication action"),
    };
    let reply = match engine_query(&app, request).await {
        Ok(reply) => reply,
        Err(message) => return error(StatusCode::UNAUTHORIZED, &message),
    };
    let (engine_token, user) = match reply {
        Reply::ProxmoxAuth { view } => {
            return Json(json!({"authenticated":false,"provider":view})).into_response()
        }
        Reply::AuthStatus { initialized: false } => {
            return Json(json!({"authenticated":false,"initialized":false,"setup":true}))
                .into_response()
        }
        Reply::AuthSession { token, user, .. } => (token, user),
        _ => {
            return error(
                StatusCode::UNAUTHORIZED,
                "Matching account-aware engine required",
            )
        }
    };
    let mut auth = app.auth.lock().unwrap();
    auth.sessions
        .retain(|_, session| session.expires > Instant::now());
    if auth.sessions.len() >= 32 {
        return error(
            StatusCode::TOO_MANY_REQUESTS,
            "session limit reached; sign out an existing session or restart the web service",
        );
    }
    let key = random_key();
    let seconds = app.config.session_minutes * 60;
    auth.sessions.insert(
        hash(&key),
        WebSession {
            expires: Instant::now() + Duration::from_secs(seconds),
            engine_token,
        },
    );
    let secure = if app.config.enforce_tls {
        "; Secure"
    } else {
        ""
    };
    let cookie = format!(
        "pbsgui_session={key}; HttpOnly; SameSite=Strict; Path=/; Max-Age={seconds}{secure}"
    );
    (
        [(header::SET_COOKIE, cookie)],
        Json(json!({"authenticated":true,"user":user})),
    )
        .into_response()
}

async fn logout(State(app): State<App>, headers: HeaderMap) -> impl IntoResponse {
    let session =
        session_key(&headers).and_then(|key| app.auth.lock().unwrap().sessions.remove(&key));
    if let Some(session) = session {
        let _ = engine_query(
            &app,
            EngineRequest::Authenticated {
                token: session.engine_token,
                request: Box::new(EngineRequest::AuthLogout),
            },
        )
        .await;
    }
    (
        [(
            header::SET_COOKIE,
            "pbsgui_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0",
        )],
        StatusCode::NO_CONTENT,
    )
}

async fn session(State(app): State<App>, headers: HeaderMap) -> Response {
    if let Ok(user) = current_user(&app, &headers).await {
        let provider = match engine_query(&app, EngineRequest::AuthProvider).await {
            Ok(Reply::ProxmoxAuth { view }) => view,
            _ => serde_json::Value::Null,
        };
        return Json(json!({"authenticated":true,"user":user,"provider":provider})).into_response();
    }
    match engine_query(&app, EngineRequest::AuthStatus).await {
        Ok(Reply::AuthStatus { initialized }) => {
            let provider = match engine_query(&app, EngineRequest::AuthProvider).await {
                Ok(Reply::ProxmoxAuth { view }) => view,
                _ => serde_json::Value::Null,
            };
            Json(json!({"authenticated":false,"initialized":initialized,"provider":provider}))
                .into_response()
        }
        Ok(_) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Upgrade all components to the same account-aware version",
        ),
        Err(message) => error(StatusCode::SERVICE_UNAVAILABLE, &message),
    }
}

async fn info(State(app): State<App>) -> Json<serde_json::Value> {
    Json(
        json!({"version":env!("CARGO_PKG_VERSION"), "build":option_env!("PBSGUI_BUILD").unwrap_or("dev"), "public_url":app.config.public_url}),
    )
}

async fn ping(app: &App) -> bool {
    let Ok(name) = pbsgui_ipc::socket_name(&app.config.engine_socket) else {
        return false;
    };
    let mut pong = false;
    let result = tokio::time::timeout(
        Duration::from_secs(3),
        pbsgui_ipc::send_request(name, &EngineRequest::Ping, |r| {
            pong |= matches!(r, Reply::Pong)
        }),
    )
    .await;
    matches!(result, Ok(Ok(()))) && pong
}

async fn ready(State(app): State<App>) -> Response {
    if ping(&app).await {
        Json(json!({"status":"ready"})).into_response()
    } else {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "backup engine is not reachable",
        )
    }
}

async fn engine_request(
    State(app): State<App>,
    headers: HeaderMap,
    Json(request): Json<EngineRequest>,
) -> Response {
    if !app.config.enforce_tls
        && matches!(
            &request,
            EngineRequest::SqlProvisionPreview { .. }
                | EngineRequest::BackupConfiguration { .. }
                | EngineRequest::InspectConfigurationBackup { .. }
                | EngineRequest::RestoreConfiguration { .. }
                | EngineRequest::SaveConfigurationJob { .. }
                | EngineRequest::EnrollBackupService { .. }
                | EngineRequest::JoinProxmox { .. }
                | EngineRequest::SqlProvisionApply { .. }
                | EngineRequest::RestoreSql { .. }
        )
    {
        return error(StatusCode::FORBIDDEN,"Service enrollment and temporary SQL provisioning/restore credentials require HTTPS. Enable TLS using the automatic machine certificate, or use local desktop/CLI setup.");
    }
    let Some(token) = engine_token(&app, &headers) else {
        return error(StatusCode::UNAUTHORIZED, "Sign in");
    };
    let request = EngineRequest::Authenticated {
        token,
        request: Box::new(request),
    };
    let Ok(permit) = app.calls.clone().try_acquire_owned() else {
        return error(
            StatusCode::TOO_MANY_REQUESTS,
            "too many active engine requests",
        );
    };
    let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(32);
    tokio::spawn(async move {
        let _permit = permit;
        let result = async {
            let name = pbsgui_ipc::socket_name(&app.config.engine_socket)?;
            pbsgui_ipc::transport::send_request_async(name, &request, |reply| {
                let tx = tx.clone();
                async move { tx.send(Ok(reply_line(&reply))).await.is_ok() }
            })
            .await
        };
        tokio::select! {
            result = tokio::time::timeout(Duration::from_secs(24 * 60 * 60), result) => {
                let message = match result {
                    Ok(Ok(())) => return,
                    Ok(Err(_)) => "backup engine connection failed; check that pbsgui-engine is running",
                    Err(_) => "engine request timed out",
                };
                let _ = tx.send(Ok(reply_line(&Reply::Error { message: message.into() }))).await;
            }
            _ = tx.closed() => {}
        }
    });
    (
        [(header::CONTENT_TYPE, "application/x-ndjson")],
        Body::from_stream(ReceiverStream::new(rx)),
    )
        .into_response()
}

fn reply_line(reply: &Reply) -> Bytes {
    let mut bytes = serde_json::to_vec(reply).expect("serializable IPC reply");
    bytes.push(b'\n');
    bytes.into()
}

pub(crate) async fn runtime_tls(
    config: &Config,
) -> anyhow::Result<Option<axum_server::tls_rustls::RustlsConfig>> {
    match (config.enforce_tls, &config.certificate, &config.private_key) {
        (true, Some(cert), Some(key)) => Ok(Some(
            axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key).await?,
        )),
        (true, _, _) => anyhow::bail!("TLS identity was not prepared before starting the listener"),
        _ => Ok(None),
    }
}

async fn run_listener(
    listener: std::net::TcpListener,
    tls: Option<axum_server::tls_rustls::RustlsConfig>,
    handle: axum_server::Handle<std::net::SocketAddr>,
    app: Router,
    redirect_origin: Option<String>,
) -> anyhow::Result<()> {
    listener.set_nonblocking(true)?;
    match tls {
        Some(tls) => {
            axum_server::from_tcp_rustls(listener, tls)?
                .map(|tls| crate::redirect::RedirectAcceptor::new(tls, redirect_origin))
                .handle(handle)
                .serve(app.into_make_service())
                .await?
        }
        None => {
            axum_server::from_tcp(listener)?
                .handle(handle)
                .serve(app.into_make_service())
                .await?
        }
    }
    Ok(())
}

/// Run a configuration-backed host. Restart only the listener, keeping the
/// Windows service/process alive; replacing its router also revokes sessions.
pub async fn serve_config(path: std::path::PathBuf) -> anyhow::Result<()> {
    serve_config_with_ready(path, None).await
}

pub(crate) async fn serve_config_with_ready(
    path: std::path::PathBuf,
    mut ready: Option<tokio::sync::oneshot::Sender<()>>,
) -> anyhow::Result<()> {
    let path = path.canonicalize()?;
    let mut active = Config::load(&path)?;
    anyhow::ensure!(
        active.enabled,
        "web interface is disabled; enable it with pbsgui-config"
    );
    let mut runtime = active.clone();
    crate::tls::prepare(&mut runtime, &path).await?;
    let mut tls = runtime_tls(&runtime).await?;
    let mut listener = Some(std::net::TcpListener::bind(active.listen)?);
    let (sender, mut receiver) = mpsc::channel::<crate::settings::Restart>(1);
    let gate = Arc::new(tokio::sync::Mutex::new(()));
    let status = Arc::new(Mutex::new(crate::settings::RestartStatus::default()));
    let console = ready.is_none();
    let stop = async move {
        if console {
            if tokio::signal::ctrl_c().await.is_err() {
                std::future::pending::<()>().await;
            }
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::pin!(stop);
    loop {
        let mut context = crate::settings::Context::new(path.clone(), active.clone());
        context.gate = gate.clone();
        context.status = status.clone();
        context.restart = Some(sender.clone());
        let app = configured_router(runtime.clone(), Some(context));
        let next = {
            let handle = axum_server::Handle::new();
            let server = run_listener(
                listener.as_ref().unwrap().try_clone()?,
                tls.clone(),
                handle.clone(),
                app,
                active
                    .restrict_public_url
                    .then(|| active.public_url.clone()),
            );
            tokio::pin!(server);
            tracing::info!(listen = %active.listen, enforce_tls = active.enforce_tls, "web interface listening");
            if let Some(ready) = ready.take() {
                let _ = ready.send(());
            }
            let next = tokio::select! {
                result = &mut server => return result,
                _ = &mut stop => { handle.graceful_shutdown(Some(Duration::from_secs(5))); return server.await; },
                next = receiver.recv() => next.expect("host retains restart sender"),
            };
            // Complete the accepted restart response before replacing the router.
            handle.graceful_shutdown(Some(Duration::from_secs(5)));
            server.await?;
            next
        };
        if next.saved.listen != active.listen {
            let replacement = match next.listener {
                Some(listener) => Ok(listener),
                None => {
                    drop(listener.take());
                    std::net::TcpListener::bind(next.saved.listen)
                }
            };
            match replacement {
                Ok(replacement) => listener = Some(replacement),
                Err(error) => {
                    listener = Some(std::net::TcpListener::bind(active.listen)?);
                    let mut state = status.lock().unwrap();
                    state.pending = false;
                    state.error = Some("Could not open the saved listener. The previous listener has been restored; saved settings are still pending.".into());
                    tracing::warn!(%error, "web listener restart failed; restored previous listener");
                    continue;
                }
            }
        }
        active = next.saved;
        runtime = next.runtime;
        tls = next.tls;
        let mut state = status.lock().unwrap();
        state.pending = false;
        state.error = None;
    }
}

pub async fn serve(config: Config) -> anyhow::Result<()> {
    serve_with_ready(config, None).await
}

pub(crate) async fn serve_with_ready(
    config: Config,
    ready: Option<tokio::sync::oneshot::Sender<()>>,
) -> anyhow::Result<()> {
    config.validate()?;
    if !config.enabled {
        anyhow::bail!("web interface is disabled; enable it with pbsgui-config");
    }
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let listener = std::net::TcpListener::bind(config.listen)?;
    listener.set_nonblocking(true)?;
    let tls = match (config.enforce_tls, &config.certificate, &config.private_key) {
        (true, Some(cert), Some(key)) => {
            Some(axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key).await?)
        }
        (true, _, _) => anyhow::bail!("TLS identity was not prepared before starting the listener"),
        _ => None,
    };
    let handle = axum_server::Handle::new();
    // SCM controls shutdown in service mode; a service has no console signal
    // source. A failed console-handler registration must not stop the listener.
    if ready.is_none() {
        let shutdown = handle.clone();
        tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                shutdown.graceful_shutdown(Some(Duration::from_secs(5)));
            }
        });
    }
    tracing::info!(listen = %config.listen, enforce_tls = config.enforce_tls, "web interface listening");
    if let Some(ready) = ready {
        let _ = ready.send(());
    }
    let app = router(config.clone()).into_make_service();
    match tls {
        Some(tls) => {
            axum_server::from_tcp_rustls(listener, tls)?
                .map(|tls| {
                    crate::redirect::RedirectAcceptor::new(
                        tls,
                        config
                            .restrict_public_url
                            .then(|| config.public_url.clone()),
                    )
                })
                .handle(handle)
                .serve(app)
                .await?;
        }
        _ => {
            axum_server::from_tcp(listener)?
                .handle(handle)
                .serve(app)
                .await?;
        }
    }
    Ok(())
}
