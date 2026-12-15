//! Real engine handler + real HTTP host + CLI subprocess, with test-only local
//! transport and credential backends. No backup/SQL/VSS operation is started.
use interprocess::local_socket::{tokio::prelude::*, ListenerOptions};
use pbsgui_ipc::{Request, Responder};
use serde_json::{json, Value};
use std::{process::Stdio, sync::Arc, time::Duration};
use tokio::io::{AsyncBufReadExt, BufReader};

struct Fixture {
    _dir: tempfile::TempDir,
    socket: String,
    url: String,
    cookie: String,
    key: String,
    config: pbsgui_web::config::Config,
    engine: tokio::task::JoinHandle<()>,
    web: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl Fixture {
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(crate::jobstore::JobStore::with_path(
            dir.path().join("jobs.json"),
        ));
        let socket = format!("pbsgui-ops-{}", uuid::Uuid::new_v4());
        // Test user's default DACL only for this randomly named fixture pipe.
        let listener = ListenerOptions::new()
            .name(pbsgui_ipc::socket_name(&socket).unwrap())
            .create_tokio()
            .unwrap();
        let engine = tokio::spawn(async move {
            loop {
                let conn = listener.accept().await.unwrap();
                let store = store.clone();
                tokio::spawn(async move {
                    let (read, write) = tokio::io::split(conn);
                    let mut line = String::new();
                    BufReader::new(read).read_line(&mut line).await.unwrap();
                    let request: Request = serde_json::from_str(&line).unwrap();
                    crate::handler::handle(store, request, Responder::from_writer(write)).await;
                });
            }
        });
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut config = pbsgui_web::config::Config {
            listen: format!("127.0.0.1:{port}").parse().unwrap(),
            public_url: format!("http://127.0.0.1:{port}"),
            engine_socket: socket.clone(),
            ..Default::default()
        };
        let key = config.rotate_key();
        let url = config.public_url.clone();
        let c = config.clone();
        let web = tokio::spawn(pbsgui_web::server::serve(c));
        for _ in 0..200 {
            if reqwest::get(format!("{url}/health/live")).await.is_ok() {
                break;
            }
            assert!(!web.is_finished(), "HTTP host failed to start");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let mut fixture = Self {
            _dir: dir,
            socket,
            url,
            cookie: String::new(),
            key,
            config,
            engine,
            web,
        };
        fixture.login().await;
        fixture
    }

    async fn login(&mut self) {
        let response = reqwest::Client::new()
            .post(format!("{}/api/session", self.url))
            .header("origin", &self.url)
            .header("x-pbsgui-client", "web")
            .json(&json!({"key":self.key}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        self.cookie = response.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .into();
    }

    async fn web_request(&self, request: Value) -> Value {
        let response = reqwest::Client::new()
            .post(format!("{}/api/request", self.url))
            .header("origin", &self.url)
            .header("x-pbsgui-client", "web")
            .header("cookie", &self.cookie)
            .json(&request)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let body = response.text().await.unwrap();
        serde_json::from_str(body.lines().last().expect("terminal reply")).unwrap()
    }

    async fn cli(&self, args: &[&str]) -> std::process::Output {
        let binary = std::env::var_os("PBSGUI_CLI_BINARY")
            .expect("runner must set PBSGUI_CLI_BINARY to a built CLI executable");
        tokio::time::timeout(
            Duration::from_secs(15),
            tokio::process::Command::new(binary)
                .args(["--socket", &self.socket, "--json", "--timeout", "10"])
                .args(args)
                .stdin(Stdio::null())
                .output(),
        )
        .await
        .unwrap()
        .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.web.abort();
        self.engine.abort();
    }
}

#[tokio::test]
#[ignore = "operational runner builds CLI and sets PBSGUI_CLI_BINARY"]
async fn operational_web_cli_share_real_engine_job_state_and_validation() {
    let fixture = Fixture::start().await;
    let job = super::job("ops-shared-job");
    let file = fixture._dir.path().join("job.json");
    std::fs::write(&file, serde_json::to_vec(&job).unwrap()).unwrap();
    let result = fixture
        .cli(&["jobs", "save", "--file", file.to_str().unwrap()])
        .await;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let jobs = fixture.web_request(json!({"request":"list_jobs"})).await;
    assert_eq!(jobs["jobs"][0]["id"], job.id);
    let mut updated = serde_json::to_value(&job).unwrap();
    updated["name"] = "Edited from HTTP".into();
    assert_eq!(
        fixture
            .web_request(json!({"request":"save_job","job":updated}))
            .await["reply"],
        "saved"
    );
    let cli = fixture.cli(&["jobs", "get", &job.id]).await;
    assert!(cli.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&cli.stdout).unwrap()["name"],
        "Edited from HTTP"
    );
    updated["schedule"] = json!({"kind":"interval","minutes":0});
    assert_eq!(
        fixture
            .web_request(json!({"request":"save_job","job":updated}))
            .await["reply"],
        "error"
    );
    // A rejected update must not poison the engine's prior stored definition.
    assert_eq!(
        fixture.web_request(json!({"request":"list_jobs"})).await["jobs"][0]["schedule"]["kind"],
        "manual"
    );
    let refused = fixture.cli(&["jobs", "delete", &job.id]).await;
    assert!(!refused.status.success());
    assert_eq!(
        fixture.web_request(json!({"request":"list_jobs"})).await["jobs"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(fixture
        .cli(&["--yes", "jobs", "delete", &job.id])
        .await
        .status
        .success());
    assert!(
        fixture.web_request(json!({"request":"list_jobs"})).await["jobs"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(!fixture
        .cli(&["jobs", "run", "nonexistent-job"])
        .await
        .status
        .success());
}

#[tokio::test]
#[ignore = "operational runner builds CLI and sets PBSGUI_CLI_BINARY"]
async fn operational_connection_secrets_remain_server_side_across_interfaces() {
    let fixture = Fixture::start().await;
    let id = format!("ops-{}", uuid::Uuid::new_v4());
    let server = json!({"id":id,"name":"Operational test","repository":"u@pbs!t@127.0.0.1:1:disposable","fingerprint":"test-fingerprint"});
    assert_eq!(fixture.web_request(json!({"request":"save_pbs_server","server":server,"secret":"ops-secret-not-for-stdout"})).await["reply"], "saved");
    let result = fixture.cli(&["pbs", "get", &id]).await;
    assert!(result.status.success());
    assert!(!String::from_utf8_lossy(&result.stdout).contains("ops-secret-not-for-stdout"));
    assert_eq!(
        crate::secrets::get(&crate::connstore::pbs_secret_key(&id))
            .unwrap()
            .as_deref(),
        Some("ops-secret-not-for-stdout")
    );
    assert_eq!(
        fixture
            .web_request(json!({"request":"save_pbs_server","server":server,"secret":null}))
            .await["reply"],
        "saved"
    );
    assert!(crate::secrets::get(&crate::connstore::pbs_secret_key(&id))
        .unwrap()
        .is_some());
    assert!(fixture
        .cli(&["--yes", "pbs", "delete", &id])
        .await
        .status
        .success());
    assert!(crate::secrets::get(&crate::connstore::pbs_secret_key(&id))
        .unwrap()
        .is_none());
}

#[tokio::test]
#[ignore = "operational runner builds CLI and sets PBSGUI_CLI_BINARY"]
async fn operational_web_restart_revokes_sessions_without_breaking_cli_access() {
    let mut fixture = Fixture::start().await;
    let old_cookie = fixture.cookie.clone();
    fixture.web.abort();
    let _ = (&mut fixture.web).await;
    let config = fixture.config.clone();
    fixture.web = tokio::spawn(pbsgui_web::server::serve(config));
    for _ in 0..200 {
        if reqwest::get(format!("{}/health/live", fixture.url))
            .await
            .is_ok()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let response = reqwest::Client::new()
        .get(format!("{}/api/info", fixture.url))
        .header("cookie", old_cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    assert!(fixture.cli(&["status"]).await.status.success());
    fixture.login().await;
    assert_eq!(
        fixture.web_request(json!({"request":"ping"})).await["reply"],
        "pong"
    );
    fixture.web.abort();
    assert!(fixture.cli(&["status"]).await.status.success());
}
