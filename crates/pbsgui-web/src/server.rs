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
use subtle::ConstantTimeEq;
use tokio::sync::{mpsc, Semaphore};
use tokio_stream::wrappers::ReceiverStream;

use crate::config::{hash, random_key, Config};

struct Auth {
    sessions: HashMap<String, Instant>,
    attempts: u32,
    window: Instant,
}

#[derive(Clone)]
struct App {
    config: Config,
    auth: Arc<Mutex<Auth>>,
    // Limit privileged concurrent calls and keep long runs off the HTTP worker.
    calls: Arc<Semaphore>,
}

pub fn router(config: Config) -> Router {
    let app = App {
        config,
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
        .route("/api/session", post(login).delete(logout).get(session))
        .route("/api/info", get(info))
        .route("/api/request", post(engine_request))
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

fn authenticated(app: &App, headers: &HeaderMap) -> bool {
    let Some(key) = session_key(headers) else {
        return false;
    };
    let mut auth = app.auth.lock().unwrap();
    auth.sessions.retain(|_, expires| *expires > Instant::now());
    auth.sessions.contains_key(&key)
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
    } else if path.starts_with("/api/") && path != "/api/session" && !authenticated(&app, headers) {
        error(
            StatusCode::UNAUTHORIZED,
            "sign in to manage this backup server",
        )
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
struct Login {
    key: String,
}

async fn login(State(app): State<App>, Json(login): Json<Login>) -> Response {
    let mut auth = app.auth.lock().unwrap();
    if auth.window.elapsed() >= Duration::from_secs(60) {
        auth.window = Instant::now();
        auth.attempts = 0;
    }
    if auth.attempts >= 10 {
        return error(
            StatusCode::TOO_MANY_REQUESTS,
            "too many sign-in attempts; wait one minute",
        );
    }
    auth.attempts += 1;
    if !bool::from(
        hash(&login.key)
            .as_bytes()
            .ct_eq(app.config.access_key_hash.as_bytes()),
    ) {
        return error(StatusCode::UNAUTHORIZED, "invalid access key");
    }
    auth.sessions.retain(|_, expires| *expires > Instant::now());
    if auth.sessions.len() >= 32 {
        return error(
            StatusCode::TOO_MANY_REQUESTS,
            "session limit reached; sign out an existing session or restart the web service",
        );
    }
    let key = random_key();
    let seconds = app.config.session_minutes * 60;
    auth.sessions
        .insert(hash(&key), Instant::now() + Duration::from_secs(seconds));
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
        Json(json!({"authenticated":true})),
    )
        .into_response()
}

async fn logout(State(app): State<App>, headers: HeaderMap) -> impl IntoResponse {
    if let Some(key) = session_key(&headers) {
        app.auth.lock().unwrap().sessions.remove(&key);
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
    if authenticated(&app, &headers) {
        Json(json!({"authenticated":true})).into_response()
    } else {
        error(StatusCode::UNAUTHORIZED, "sign in")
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

async fn engine_request(State(app): State<App>, Json(request): Json<EngineRequest>) -> Response {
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
