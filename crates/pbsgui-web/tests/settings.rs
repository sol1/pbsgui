mod support;
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use pbsgui_web::{config::Config, server::router_with_settings};
use serde_json::{json, Value};
use tower::ServiceExt;

fn request(method: &str, path: &str, cookie: Option<&str>, value: Value) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .header("x-pbsgui-client", "web");
    if let Some(cookie) = cookie {
        builder = builder.header("cookie", cookie);
    }
    builder.body(Body::from(value.to_string())).unwrap()
}

async fn call(
    app: &axum::Router,
    method: &str,
    path: &str,
    cookie: Option<&str>,
    value: Value,
) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(request(method, path, cookie, value))
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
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
    response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

fn update(view: &Value) -> Value {
    let mut input = view["saved"].clone();
    input["revision"] = view["revision"].clone();
    input
}

#[tokio::test]
async fn settings_are_authenticated_redacted_validated_and_staged_with_concurrency_checks() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("web.json");
    let mut config = Config::default();
    let _engine = support::attach(&mut config);
    let key = config.rotate_key();
    let original_hash = config.access_key_hash.clone();
    config.save(&path).unwrap();
    let app = router_with_settings(config.clone(), path.clone());
    for (method, route) in [
        ("GET", "/api/settings"),
        ("PUT", "/api/settings"),
        ("POST", "/api/settings/certificate"),
        ("POST", "/api/settings/certificate/machine"),
        ("POST", "/api/settings/restart"),
        ("POST", "/api/settings/test"),
        ("POST", "/api/settings/firewall"),
    ] {
        assert_eq!(
            call(&app, method, route, None, json!({})).await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    let cookie = login(&app, &key).await;
    let (_, view) = call(&app, "GET", "/api/settings", Some(&cookie), Value::Null).await;
    assert!(!view.to_string().contains(&key));
    assert!(!view.to_string().contains(&original_hash));
    assert!(!view.to_string().contains("private_key"));
    assert_eq!(view["certificate"]["mode"], "machine");
    assert_eq!(view["restart_required"], false);
    assert_eq!(view["deployment_version"], pbsgui_web::deployment_version());
    assert_eq!(view["firewall_command"],"New-NetFirewallRule -DisplayName 'PBSGui web 8079' -Direction Inbound -Protocol TCP -LocalPort 8079 -Action Allow");
    assert!(view["firewall_target"]
        .as_str()
        .is_some_and(|name| !name.is_empty()));
    let mut no_header = request("PUT", "/api/settings", Some(&cookie), update(&view));
    no_header.headers_mut().remove("x-pbsgui-client");
    assert_eq!(
        app.clone().oneshot(no_header).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let before = std::fs::read(&path).unwrap();
    for (field, value) in [
        ("session_minutes", json!(0)),
        ("session_minutes", json!(1441)),
        ("listen", json!("0.0.0.0:0")),
        ("access_key_hash", json!("forbidden")),
        ("engine_socket", json!("forbidden")),
        ("certificate", json!("C:\\secret.pem")),
    ] {
        let mut input = update(&view);
        input[field] = value;
        let status = call(&app, "PUT", "/api/settings", Some(&cookie), input)
            .await
            .0;
        assert!(status == StatusCode::BAD_REQUEST || status == StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
    let mut input = update(&view);
    input["session_minutes"] = json!(90);
    input["enforce_tls"] = json!(true);
    input["listen"] = json!("0.0.0.0:8585");
    let (status, saved) = call(&app, "PUT", "/api/settings", Some(&cookie), input.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["firewall_command"],"New-NetFirewallRule -DisplayName 'PBSGui web 8585' -Direction Inbound -Protocol TCP -LocalPort 8585 -Action Allow");
    assert_eq!(saved["active"]["session_minutes"], 30);
    assert_eq!(saved["active"]["enforce_tls"], false);
    assert_eq!(saved["saved"]["enforce_tls"], true);
    assert_eq!(saved["restart_required"], true);
    assert_eq!(Config::load(&path).unwrap().access_key_hash, original_hash);
    assert_eq!(
        call(&app, "PUT", "/api/settings", Some(&cookie), input)
            .await
            .0,
        StatusCode::CONFLICT
    );
    // A CLI key rotation also invalidates a stale web revision, preserving the new key.
    let mut rotated = Config::load(&path).unwrap();
    rotated.rotate_key();
    rotated.save(&path).unwrap();
    assert_eq!(
        call(&app, "PUT", "/api/settings", Some(&cookie), update(&saved))
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        Config::load(&path).unwrap().access_key_hash,
        rotated.access_key_hash
    );
}

#[tokio::test]
async fn certificate_upload_requires_active_https_and_never_echoes_pems_or_changes_tls() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("web.json");
    let mut config = Config::default();
    let _engine = support::attach(&mut config);
    let key = config.rotate_key();
    config.save(&path).unwrap();
    let http = router_with_settings(config.clone(), path.clone());
    let cookie = login(&http, &key).await;
    let (_, view) = call(&http, "GET", "/api/settings", Some(&cookie), Value::Null).await;
    let identity = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let pem = identity.key_pair.serialize_pem();
    let input = json!({"revision":view["revision"],"certificate_pem":identity.cert.pem(),"private_key_pem":pem});
    assert_eq!(
        call(
            &http,
            "POST",
            "/api/settings/certificate",
            Some(&cookie),
            input
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert!(!directory.path().join("web-tls").exists());
    // Simulate an HTTPS router; actual TLS reloads are exercised below too.
    config.enforce_tls = true;
    config.save(&path).unwrap();
    let https = router_with_settings(config, path.clone());
    let cookie = login(&https, &key).await;
    let (_, view) = call(&https, "GET", "/api/settings", Some(&cookie), Value::Null).await;
    let before = std::fs::read(&path).unwrap();
    let bad = json!({"revision":view["revision"],"certificate_pem":"invalid","private_key_pem":"PRIVATE-KEY-MUST-NOT-BE-ECHOED"});
    let (status, failure) = call(
        &https,
        "POST",
        "/api/settings/certificate",
        Some(&cookie),
        bad,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(!failure
        .to_string()
        .contains("PRIVATE-KEY-MUST-NOT-BE-ECHOED"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let input = json!({"revision":view["revision"],"certificate_pem":identity.cert.pem(),"private_key_pem":pem});
    let (status, installed) = call(
        &https,
        "POST",
        "/api/settings/certificate",
        Some(&cookie),
        input,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!installed.to_string().contains(&pem));
    assert_eq!(installed["certificate"]["mode"], "custom");
    assert_eq!(installed["saved"]["enforce_tls"], true);
    assert_eq!(installed["restart_required"], true);
    let saved = Config::load(&path).unwrap();
    assert_eq!(
        std::fs::read(saved.private_key.unwrap()).unwrap(),
        pem.as_bytes()
    );
    let (status, selected) = call(
        &https,
        "POST",
        "/api/settings/certificate/machine",
        Some(&cookie),
        json!({"revision":installed["revision"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(selected["certificate"]["mode"], "machine");
    assert_eq!(selected["saved"]["enforce_tls"], true);
    assert!(Config::load(&path).unwrap().certificate.is_none());
}

fn free_address() -> std::net::SocketAddr {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
}

async fn wait(client: &reqwest::Client, url: &str) {
    for _ in 0..100 {
        if let Ok(response) = client.get(format!("{url}/health/live")).send().await {
            if response.status() == StatusCode::OK {
                return;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("listener did not start at {url}");
}

async fn native_login(client: &reqwest::Client, url: &str, _key: &str) -> String {
    let response = client
        .post(format!("{url}/api/session"))
        .header("x-pbsgui-client", "web")
        .header("content-type", "application/json")
        .body(support::credentials().to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    response.bytes().await.unwrap();
    cookie
}

async fn native_call(
    client: &reqwest::Client,
    url: &str,
    cookie: &str,
    method: reqwest::Method,
    path: &str,
    value: Value,
) -> (StatusCode, Value) {
    let response = client
        .request(method, format!("{url}{path}"))
        .header("cookie", cookie)
        .header("x-pbsgui-client", "web")
        .header("content-type", "application/json")
        .body(value.to_string())
        .send()
        .await
        .unwrap();
    let status = response.status();
    (
        status,
        serde_json::from_str(&response.text().await.unwrap()).unwrap(),
    )
}

#[tokio::test]
async fn native_restart_moves_ports_switches_tls_and_revokes_sessions_without_restarting_process() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("web.json");
    let mut config = Config {
        listen: free_address(),
        ..Config::default()
    };
    let _engine = support::attach(&mut config);
    let key = config.rotate_key();
    config.save(&path).unwrap();
    let host = tokio::spawn(pbsgui_web::server::serve_config(path.clone()));
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .unwrap();
    let first = format!("http://{}", config.listen);
    wait(&http, &first).await;
    let cookie = native_login(&http, &first, &key).await;
    let (_, view) = native_call(
        &http,
        &first,
        &cookie,
        reqwest::Method::GET,
        "/api/settings",
        Value::Null,
    )
    .await;
    assert_eq!(view["can_restart"], true);
    let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut input = update(&view);
    input["listen"] = json!(busy.local_addr().unwrap().to_string());
    let (_, saved) = native_call(
        &http,
        &first,
        &cookie,
        reqwest::Method::PUT,
        "/api/settings",
        input,
    )
    .await;
    let (status, _) = native_call(
        &http,
        &first,
        &cookie,
        reqwest::Method::POST,
        "/api/settings/restart",
        json!({"revision":saved["revision"]}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    wait(&http, &first).await;
    // A free new port is reserved before the current listener is stopped.
    let address = free_address();
    let mut input = update(&saved);
    input["listen"] = json!(address.to_string());
    input["session_minutes"] = json!(90);
    let (_, saved) = native_call(
        &http,
        &first,
        &cookie,
        reqwest::Method::PUT,
        "/api/settings",
        input,
    )
    .await;
    assert_eq!(
        native_call(
            &http,
            &first,
            &cookie,
            reqwest::Method::POST,
            "/api/settings/restart",
            json!({"revision":saved["revision"]})
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    let second = format!("http://{address}");
    wait(&http, &second).await;
    assert_eq!(
        native_call(
            &http,
            &second,
            &cookie,
            reqwest::Method::GET,
            "/api/settings",
            Value::Null
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let cookie = native_login(&http, &second, &key).await;
    let (_, view) = native_call(
        &http,
        &second,
        &cookie,
        reqwest::Method::GET,
        "/api/settings",
        Value::Null,
    )
    .await;
    assert_eq!(view["active"]["session_minutes"], 90);
    assert_eq!(view["restart_required"], false);
    let mut input = update(&view);
    input["listen"] = json!(format!("0.0.0.0:{}", address.port()));
    input["enforce_tls"] = json!(true);
    let (_, saved) = native_call(
        &http,
        &second,
        &cookie,
        reqwest::Method::PUT,
        "/api/settings",
        input,
    )
    .await;
    assert_eq!(
        native_call(
            &http,
            &second,
            &cookie,
            reqwest::Method::POST,
            "/api/settings/restart",
            json!({"revision":saved["revision"]})
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    let (machine, _) = pbsgui_web::tls::machine_paths(&path).unwrap();
    let tls = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .add_root_certificate(
            reqwest::Certificate::from_pem(&std::fs::read(machine).unwrap()).unwrap(),
        )
        .build()
        .unwrap();
    let secure = format!("https://{address}");
    wait(&tls, &secure).await;
    assert_eq!(
        native_call(
            &tls,
            &secure,
            &cookie,
            reqwest::Method::GET,
            "/api/settings",
            Value::Null
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let cookie = native_login(&tls, &secure, &key).await;
    let (_, view) = native_call(
        &tls,
        &secure,
        &cookie,
        reqwest::Method::GET,
        "/api/settings",
        Value::Null,
    )
    .await;
    assert_eq!(view["active"]["enforce_tls"], true);
    assert_eq!(view["restart_required"], false);
    assert!(
        view["certificate"]["fingerprint_sha256"]
            .as_str()
            .unwrap()
            .len()
            == 64
    );
    assert_eq!(
        view["active"]["listen"],
        format!("0.0.0.0:{}", address.port())
    );
    let machine_client = tls.clone();
    let identity = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let (status, installed) = native_call(&tls, &secure, &cookie, reqwest::Method::POST, "/api/settings/certificate", json!({"revision":view["revision"],"certificate_pem":identity.cert.pem(),"private_key_pem":identity.key_pair.serialize_pem()})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(installed["saved"]["enforce_tls"], true);
    wait(&machine_client, &secure).await; // Installation alone keeps the old TLS identity active.
    assert_eq!(
        native_call(
            &tls,
            &secure,
            &cookie,
            reqwest::Method::POST,
            "/api/settings/restart",
            json!({"revision":installed["revision"]})
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    let tls = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .add_root_certificate(
            reqwest::Certificate::from_pem(identity.cert.pem().as_bytes()).unwrap(),
        )
        .build()
        .unwrap();
    wait(&tls, &secure).await;
    let cookie = native_login(&tls, &secure, &key).await;
    let (_, view) = native_call(
        &tls,
        &secure,
        &cookie,
        reqwest::Method::GET,
        "/api/settings",
        Value::Null,
    )
    .await;
    assert_eq!(view["active_certificate"]["mode"], "custom");
    assert_eq!(view["restart_required"], false);
    let (_, selected) = native_call(
        &tls,
        &secure,
        &cookie,
        reqwest::Method::POST,
        "/api/settings/certificate/machine",
        json!({"revision":view["revision"]}),
    )
    .await;
    assert_eq!(selected["saved"]["enforce_tls"], true);
    assert_eq!(
        native_call(
            &tls,
            &secure,
            &cookie,
            reqwest::Method::POST,
            "/api/settings/restart",
            json!({"revision":selected["revision"]})
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    let tls = machine_client;
    wait(&tls, &secure).await;
    let cookie = native_login(&tls, &secure, &key).await;
    let (_, view) = native_call(
        &tls,
        &secure,
        &cookie,
        reqwest::Method::GET,
        "/api/settings",
        Value::Null,
    )
    .await;
    assert_eq!(view["active_certificate"]["mode"], "machine");
    let mut input = update(&view);
    input["enforce_tls"] = json!(false);
    let (_, saved) = native_call(
        &tls,
        &secure,
        &cookie,
        reqwest::Method::PUT,
        "/api/settings",
        input,
    )
    .await;
    assert_eq!(
        native_call(
            &tls,
            &secure,
            &cookie,
            reqwest::Method::POST,
            "/api/settings/restart",
            json!({"revision":saved["revision"]})
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    wait(&http, &second).await;
    assert_eq!(
        native_call(
            &http,
            &second,
            &cookie,
            reqwest::Method::GET,
            "/api/settings",
            Value::Null
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert!(!host.is_finished());
    host.abort();
    let _ = host.await;
}

#[tokio::test]
async fn same_port_rebind_preserves_a_working_listener_when_another_address_is_busy() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("web.json");
    let mut config = Config {
        listen: free_address(),
        ..Config::default()
    };
    let _engine = support::attach(&mut config);
    let key = config.rotate_key();
    config.save(&path).unwrap();
    let host = tokio::spawn(pbsgui_web::server::serve_config(path));
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .unwrap();
    let url = format!("http://{}", config.listen);
    wait(&client, &url).await;
    // This second address can coexist with the old loopback-only listener, but
    // prevents replacing it with an all-interfaces listener on the same port.
    let _blocker =
        std::net::TcpListener::bind((std::net::Ipv4Addr::new(127, 0, 0, 2), config.listen.port()))
            .unwrap();
    let cookie = native_login(&client, &url, &key).await;
    let (_, view) = native_call(
        &client,
        &url,
        &cookie,
        reqwest::Method::GET,
        "/api/settings",
        Value::Null,
    )
    .await;
    let mut input = update(&view);
    input["listen"] = json!(format!("0.0.0.0:{}", config.listen.port()));
    let (_, saved) = native_call(
        &client,
        &url,
        &cookie,
        reqwest::Method::PUT,
        "/api/settings",
        input,
    )
    .await;
    assert_eq!(
        native_call(
            &client,
            &url,
            &cookie,
            reqwest::Method::POST,
            "/api/settings/restart",
            json!({"revision":saved["revision"]})
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    // Revocation of the old cookie proves the replacement router is serving,
    // rather than observing the old listener before it finishes draining.
    let mut restarted = false;
    for _ in 0..100 {
        if let Ok(response) = client
            .get(format!("{url}/api/settings"))
            .header("cookie", &cookie)
            .send()
            .await
        {
            if response.status() == StatusCode::UNAUTHORIZED {
                restarted = true;
                break;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(restarted, "old session was not revoked after rollback");
    let cookie = native_login(&client, &url, &key).await;
    let (_, view) = native_call(
        &client,
        &url,
        &cookie,
        reqwest::Method::GET,
        "/api/settings",
        Value::Null,
    )
    .await;
    assert_eq!(view["saved"]["listen"], saved["saved"]["listen"]);
    if view["active"]["listen"] == saved["saved"]["listen"] {
        // Windows can permit a wildcard bind alongside a specific-address
        // listener. In that case the new reserved listener is usable directly.
        assert!(view["last_restart_error"].is_null());
        assert_eq!(view["restart_required"], false);
    } else {
        assert_eq!(view["active"]["listen"], config.listen.to_string());
        assert!(view["last_restart_error"]
            .as_str()
            .unwrap()
            .contains("restored"));
        assert_eq!(view["restart_required"], true);
    }
    assert!(!host.is_finished());
    host.abort();
    let _ = host.await;
}
