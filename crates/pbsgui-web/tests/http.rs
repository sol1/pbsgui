mod support;
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use interprocess::local_socket::{tokio::prelude::*, ListenerOptions};
use pbsgui_web::{config::Config, server::router};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tower::ServiceExt;

fn configuration() -> (Config, String, support::Engine) {
    let mut config = Config {
        public_url: "http://127.0.0.1:8079".into(),
        restrict_public_url: true,
        ..Config::default()
    };
    let engine = support::attach(&mut config);
    let key = config.rotate_key();
    (config, key, engine)
}

fn request(method: &str, path: &str, cookie: Option<&str>, value: Value) -> Request<Body> {
    let mut r = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:8079")
        .header("origin", "http://127.0.0.1:8079")
        .header("x-pbsgui-client", "web")
        .header("content-type", "application/json");
    if let Some(cookie) = cookie {
        r = r.header("cookie", cookie);
    }
    r.body(Body::from(value.to_string())).unwrap()
}

async fn login(app: &axum::Router, _key: &str) -> String {
    let response = app
        .clone()
        .oneshot(request(
            "POST",
            "/api/session",
            None,
            support::credentials(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let header = response.headers()["set-cookie"].to_str().unwrap();
    assert!(header.contains("HttpOnly; SameSite=Strict"));
    header.split(';').next().unwrap().to_string()
}

#[tokio::test]
async fn authentication_origin_host_and_logout_protect_privileged_api() {
    let (config, key, _engine) = configuration();
    let app = router(config);
    let response = app
        .clone()
        .oneshot(request(
            "POST",
            "/api/request",
            None,
            json!({"request":"list_jobs"}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let cookie = login(&app, &key).await;
    for (header, value) in [
        ("origin", "https://attacker.example"),
        ("host", "attacker.example"),
        ("x-pbsgui-client", "wrong"),
    ] {
        let mut r = request(
            "POST",
            "/api/request",
            Some(&cookie),
            json!({"request":"list_jobs"}),
        );
        r.headers_mut().insert(header, value.parse().unwrap());
        assert_eq!(
            app.clone().oneshot(r).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
    }
    let mut no_origin = request(
        "POST",
        "/api/request",
        Some(&cookie),
        json!({"request":"list_jobs"}),
    );
    no_origin.headers_mut().remove("origin");
    assert_eq!(
        app.clone().oneshot(no_origin).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.clone()
            .oneshot(request("GET", "/api/info", Some(&cookie), Value::Null))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        app.clone()
            .oneshot(request(
                "DELETE",
                "/api/session",
                Some(&cookie),
                Value::Null
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.clone()
            .oneshot(request("GET", "/api/info", Some(&cookie), Value::Null))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn http2_authority_is_validated_without_requiring_an_http1_host_header() {
    let (config, _key, _engine) = configuration();
    let app = router(config);
    let h2 = |authority: &str, host: Option<&str>| {
        let mut request = Request::builder()
            .version(axum::http::Version::HTTP_2)
            .method("POST")
            .uri(format!("http://{authority}/api/session"))
            .header("origin", "http://127.0.0.1:8079")
            .header("x-pbsgui-client", "web")
            .header("content-type", "application/json");
        if let Some(host) = host {
            request = request.header("host", host);
        }
        request
            .body(Body::from(support::credentials().to_string()))
            .unwrap()
    };
    assert_eq!(
        app.clone()
            .oneshot(h2("127.0.0.1:8079", None))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        app.clone()
            .oneshot(h2("attacker.example", None))
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.oneshot(h2("127.0.0.1:8079", Some("attacker.example")))
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn invalid_passwords_are_rate_limited_and_request_schema_is_validated() {
    let (config, key, _engine) = configuration();
    let app = router(config);
    let cookie = login(&app, &key).await;
    for body in [
        json!({"request":"execute_shell","command":"anything"}),
        json!({"request":"save_job"}),
    ] {
        assert_eq!(
            app.clone()
                .oneshot(request("POST", "/api/request", Some(&cookie), body))
                .await
                .unwrap()
                .status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    for _ in 0..9 {
        assert_eq!(
            app.clone()
                .oneshot(request(
                    "POST",
                    "/api/session",
                    None,
                    json!({"username":"fixture-admin","password":"wrong"})
                ))
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        app.clone()
            .oneshot(request(
                "POST",
                "/api/session",
                None,
                support::credentials()
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn https_uses_secure_cookies_and_a_restart_revokes_existing_sessions() {
    let (mut config, _key, _engine) = configuration();
    config.certificate = Some("cert.pem".into());
    config.enforce_tls = true;
    config.private_key = Some("key.pem".into());
    config.public_url = "https://127.0.0.1:8079".into();
    let app = router(config.clone());
    let mut r = request("POST", "/api/session", None, support::credentials());
    r.headers_mut()
        .insert("origin", "https://127.0.0.1:8079".parse().unwrap());
    let response = app.oneshot(r).await.unwrap();
    let cookie = response.headers()["set-cookie"].to_str().unwrap();
    assert!(cookie.contains("; Secure"));
    let restarted = router(config);
    let mut r = request(
        "GET",
        "/api/info",
        Some(cookie.split(';').next().unwrap()),
        Value::Null,
    );
    r.headers_mut()
        .insert("origin", "https://127.0.0.1:8079".parse().unwrap());
    assert_eq!(
        restarted.oneshot(r).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn default_accepts_any_hostname_and_origin_but_still_requires_credentials_and_client_header()
{
    let mut config = Config::default();
    let _engine = support::attach(&mut config);
    config.rotate_key();
    config.public_url = "an unused hint, not a restriction".into();
    let app = router(config);
    for (host, origin) in [
        ("server-a:8079", "http://server-a:8079"),
        ("192.0.2.4:8079", "https://another-name.example"),
        ("alias.internal:8079", "null"),
    ] {
        let mut login_request = request("POST", "/api/session", None, support::credentials());
        login_request
            .headers_mut()
            .insert("host", host.parse().unwrap());
        login_request
            .headers_mut()
            .insert("origin", origin.parse().unwrap());
        let response = app.clone().oneshot(login_request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let cookie = response.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let mut info = request("GET", "/api/info", Some(cookie), Value::Null);
        info.headers_mut()
            .insert("host", "different-name:8079".parse().unwrap());
        info.headers_mut().remove("origin");
        assert_eq!(
            app.clone().oneshot(info).await.unwrap().status(),
            StatusCode::OK
        );
    }
    let mut no_origin = request("POST", "/api/session", None, support::credentials());
    no_origin.headers_mut().remove("origin");
    assert_eq!(
        app.clone().oneshot(no_origin).await.unwrap().status(),
        StatusCode::OK
    );
    let mut form = request("POST", "/api/session", None, support::credentials());
    form.headers_mut().remove("x-pbsgui-client");
    assert_eq!(
        app.clone().oneshot(form).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.oneshot(request("GET", "/api/info", None, Value::Null))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn forwards_typed_requests_and_streams_progress_before_completion() {
    let (mut config, key, _engine) = configuration();
    config.engine_socket = format!("pbsgui-web-test-{}", pbsgui_web::config::random_key());
    let name = pbsgui_ipc::socket_name(&config.engine_socket).unwrap();
    let (finish_tx, finish_rx) = tokio::sync::watch::channel(false);
    // Test-only pipe with the current user's default DACL. Production pipes
    // remain SYSTEM/Administrators-only; their tests require an elevated shell.
    let listener = ListenerOptions::new().name(name).create_tokio().unwrap();
    let server = tokio::spawn(async move {
        loop {
            let conn = listener.accept().await.unwrap();
            let mut finish_rx = finish_rx.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(conn);
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                let request: pbsgui_ipc::Request = serde_json::from_str(&line).unwrap();
                let conn = reader.get_mut();
                if let Some(reply) = support::auth_reply(&request) {
                    let mut bytes = serde_json::to_vec(&reply).unwrap();
                    bytes.push(b'\n');
                    conn.write_all(&bytes).await.unwrap();
                    return;
                }
                let request = match request {
                    pbsgui_ipc::Request::Authenticated { request, .. } => *request,
                    _ => unreachable!(),
                };
                match request {
                    pbsgui_ipc::Request::Ping => {
                        conn.write_all(b"{\"reply\":\"pong\"}\n").await.unwrap();
                    }
                    pbsgui_ipc::Request::RunJob { id } => {
                        assert_eq!(id, "test-job");
                        conn.write_all(
                            b"{\"reply\":\"progress\",\"fraction\":0.5,\"message\":\"halfway\"}\n",
                        )
                        .await
                        .unwrap();
                        conn.flush().await.unwrap();
                        finish_rx.changed().await.unwrap();
                        conn.write_all(
                            b"{\"reply\":\"finished\",\"success\":true,\"message\":\"done\"}\n",
                        )
                        .await
                        .unwrap();
                    }
                    _ => panic!("unexpected request"),
                }
            });
        }
    });
    // Wait for IPC readiness without relying on machine timing.
    for _ in 0..100 {
        let name = pbsgui_ipc::socket_name(&config.engine_socket).unwrap();
        if pbsgui_ipc::send_request(name, &pbsgui_ipc::Request::Ping, |_| {})
            .await
            .is_ok()
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let app = router(config);
    let cookie = login(&app, &key).await;
    assert_eq!(
        app.clone()
            .oneshot(request("GET", "/health/ready", None, Value::Null))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let response = app
        .oneshot(request(
            "POST",
            "/api/request",
            Some(&cookie),
            json!({"request":"run_job","id":"test-job"}),
        ))
        .await
        .unwrap();
    assert_eq!(response.headers()["content-type"], "application/x-ndjson");
    let mut body = response.into_body();
    let frame = tokio::time::timeout(std::time::Duration::from_secs(3), body.frame())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let first: Value = serde_json::from_slice(&frame.into_data().unwrap()).unwrap();
    assert_eq!(first["message"], "halfway");
    finish_tx.send(true).unwrap();
    let remaining = body.collect().await.unwrap().to_bytes();
    assert!(String::from_utf8(remaining.to_vec())
        .unwrap()
        .contains("finished"));
    server.abort();
}

#[tokio::test]
async fn reports_unavailable_engine_and_serves_bundled_ui_without_desktop_dependencies() {
    let (mut config, _, _engine) = configuration();
    config.engine_socket = format!("missing-{}", pbsgui_web::config::random_key());
    let app = router(config);
    assert_eq!(
        app.clone()
            .oneshot(request("GET", "/health/ready", None, Value::Null))
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    for path in [
        "/",
        "/transport.js",
        "/main.js",
        "/styles.css",
        "/health/live",
    ] {
        let response = app
            .clone()
            .oneshot(request("GET", path, None, Value::Null))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert!(response.headers().contains_key("content-security-policy"));
    }
    assert_eq!(
        app.oneshot(request("GET", "/../../web.json", None, Value::Null))
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
}
