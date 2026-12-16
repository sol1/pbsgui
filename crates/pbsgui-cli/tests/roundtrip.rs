use interprocess::local_socket::{tokio::prelude::*, ListenerOptions};
use pbsgui_ipc::{Reply, Request};
use serde_json::{json, Value};
use std::{
    process::{Output, Stdio},
    sync::{Arc, Mutex},
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

struct Engine {
    socket: String,
    requests: Arc<Mutex<Vec<Request>>>,
    task: tokio::task::JoinHandle<()>,
    password: tempfile::NamedTempFile,
}

impl Engine {
    fn start(handler: impl Fn(&Request) -> Vec<Reply> + Send + Sync + 'static) -> Self {
        let socket = format!("pbsgui-cli-test-{}", uuid::Uuid::new_v4());
        // Isolated test pipe with the test user's default ACL. Production
        // SYSTEM/Administrators-only pipe permissions are unchanged.
        let listener = ListenerOptions::new()
            .name(pbsgui_ipc::socket_name(&socket).unwrap())
            .create_tokio()
            .unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let saved = requests.clone();
        let handler = Arc::new(handler);
        let task = tokio::spawn(async move {
            loop {
                let conn = listener.accept().await.unwrap();
                let saved = saved.clone();
                let handler = handler.clone();
                tokio::spawn(async move {
                    let mut conn = BufReader::new(conn);
                    let mut line = String::new();
                    conn.read_line(&mut line).await.unwrap();
                    let request: Request = serde_json::from_str(&line).unwrap();
                    let replies = match request {
                        Request::AuthStatus => vec![Reply::AuthStatus { initialized: true }],
                        Request::AuthLogin { username, password }
                            if username == "fixture-admin"
                                && password == "fixture-application-password" =>
                        {
                            vec![Reply::AuthSession {
                                token: "a".repeat(64),
                                user: pbsgui_ipc::LocalUser {
                                    username,
                                    role: pbsgui_ipc::UserRole::Admin,
                                    enabled: true,
                                    master: true,
                                    revision: 1,
                                },
                                expires_unix: u64::MAX,
                            }]
                        }
                        Request::Authenticated { token, request } if token == "a".repeat(64) => {
                            if matches!(*request, Request::AuthLogout) {
                                vec![Reply::Finished {
                                    success: true,
                                    message: "Signed out".into(),
                                }]
                            } else {
                                let replies = handler(&request);
                                saved.lock().unwrap().push(*request);
                                replies
                            }
                        }
                        _ => vec![Reply::Error {
                            message: "Application sign-in required".into(),
                        }],
                    };
                    for reply in replies {
                        let mut bytes = serde_json::to_vec(&reply).unwrap();
                        bytes.push(b'\n');
                        conn.get_mut().write_all(&bytes).await.unwrap();
                        conn.get_mut().flush().await.unwrap();
                    }
                });
            }
        });
        let password = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(password.path(), "fixture-application-password").unwrap();
        Self {
            password,
            socket,
            requests,
            task,
        }
    }

    fn command(&self) -> tokio::process::Command {
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_pbsgui-cli"));
        command
            .args([
                "--socket",
                &self.socket,
                "--timeout",
                "5",
                "--username",
                "fixture-admin",
                "--password-file",
            ])
            .arg(self.password.path())
            .stdin(Stdio::null());
        command
    }
    async fn run(&self, args: &[&str]) -> Output {
        self.command().args(args).output().await.unwrap()
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[tokio::test]
async fn commands_stream_replies_and_report_failed_and_incomplete_runs() {
    let engine = Engine::start(|request| match request {
        Request::RunJob { id } => {
            let mut replies = vec![
                Reply::Accepted { job_id: id.clone() },
                Reply::Progress {
                    fraction: 0.5,
                    message: "halfway".into(),
                },
            ];
            if id != "truncated" {
                replies.push(Reply::Finished {
                    success: id != "fail",
                    message: "done".into(),
                });
            }
            replies
        }
        _ => vec![Reply::Error {
            message: "unexpected".into(),
        }],
    });
    let output = engine.run(&["--json", "jobs", "run", "ok"]).await;
    assert!(output.status.success());
    let replies: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        replies
            .iter()
            .map(|r| r["reply"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["accepted", "progress", "finished"]
    );
    for id in ["fail", "truncated"] {
        let output = engine.run(&["--json", "jobs", "run", id]).await;
        assert!(!output.status.success());
        if id == "truncated" {
            assert!(String::from_utf8_lossy(&output.stderr).contains("before completion"));
        }
    }
}

#[tokio::test]
async fn script_restores_require_confirmation_and_preserve_restore_point_and_target() {
    let engine = Engine::start(|_| {
        vec![Reply::Finished {
            success: true,
            message: "restored".into(),
        }]
    });
    let args = [
        "restore",
        "sql",
        "job",
        "source",
        "--target-database",
        "copy",
        "--target-connection",
        "other",
        "--unix-time",
        "123456",
        "--restore-username",
        "temporary-restore-admin",
        "--restore-password-file",
        engine.password.path().to_str().unwrap(),
    ];
    let refused = engine.run(&args).await;
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--yes"));
    assert!(engine.requests.lock().unwrap().is_empty());
    let confirmed = engine
        .command()
        .args(["--yes", "--json"])
        .args(args)
        .output()
        .await
        .unwrap();
    assert!(confirmed.status.success());
    assert!(
        matches!(&engine.requests.lock().unwrap()[0], Request::RestoreSql { job_id, target_database, target_connection_id: Some(target), point: pbsgui_ipc::SqlRestorePoint::PointInTime { unix_time: 123456 }, .. } if job_id == "job" && target_database == "copy" && target == "other")
    );
}

#[tokio::test]
async fn secrets_are_loaded_from_files_and_are_not_echoed_or_exposed_in_parse_errors() {
    let engine = Engine::start(|_| vec![Reply::Saved { id: "pbs".into() }]);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("server.json");
    let secret = dir.path().join("secret.txt");
    std::fs::write(&file, json!({"id":"pbs","name":"backup","repository":"u@pbs!t@server:8007:store","fingerprint":"fingerprint"}).to_string()).unwrap();
    std::fs::write(&secret, "\u{feff}do-not-echo-this\r\n").unwrap();
    let output = engine
        .command()
        .args(["--json", "pbs", "save", "--file"])
        .arg(&file)
        .arg("--secret-file")
        .arg(&secret)
        .output()
        .await
        .unwrap();
    assert!(output.status.success());
    assert!(!String::from_utf8_lossy(&output.stdout).contains("do-not-echo-this"));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("do-not-echo-this"));
    assert!(
        matches!(&engine.requests.lock().unwrap()[0], Request::SavePbsServer { secret: Some(value), .. } if value == "do-not-echo-this")
    );
    std::fs::write(&file, r#"{"request":"do-not-echo-this"}"#).unwrap();
    let error = engine
        .command()
        .args(["request", "--file"])
        .arg(&file)
        .output()
        .await
        .unwrap();
    assert!(!error.status.success());
    assert!(!String::from_utf8_lossy(&error.stderr).contains("do-not-echo-this"));
}

#[tokio::test]
async fn key_generation_requires_once_only_export_and_other_key_output_is_redacted() {
    let engine = Engine::start(|_| {
        vec![Reply::EncryptionKey {
            info: Some(pbsgui_ipc::EncryptionKeyInfo {
                key: "raw-test-key".into(),
                fingerprint: "fp".into(),
            }),
        }]
    });
    let refused = engine.run(&["keys", "generate", "job"]).await;
    assert!(!refused.status.success());
    assert!(engine.requests.lock().unwrap().is_empty());
    let generate = engine
        .run(&["--json", "--reveal", "keys", "generate", "job"])
        .await;
    assert!(generate.status.success());
    assert!(String::from_utf8_lossy(&generate.stdout).contains("raw-test-key"));
    let status = engine.run(&["--json", "keys", "show", "job"]).await;
    assert!(status.status.success());
    assert!(!String::from_utf8_lossy(&status.stdout).contains("raw-test-key"));
}

#[tokio::test]
async fn interactive_job_wizard_saves_a_real_typed_job_without_json_authoring() {
    let engine = Engine::start(|request| match request {
        Request::ListPbsServers => vec![Reply::PbsServers {
            servers: vec![pbsgui_ipc::PbsServer {
                id: "pbs".into(),
                name: "Backup".into(),
                repository: "repo".into(),
                fingerprint: "fp".into(),
            }],
        }],
        Request::SaveJob { job } => vec![Reply::Saved { id: job.id.clone() }],
        _ => vec![Reply::Error {
            message: "unexpected wizard request".into(),
        }],
    });
    let source = tempfile::tempdir().unwrap();
    // Main > Jobs > Create; source list; no excludes/detection; destination;
    // manual schedule; compression on; encryption off; save; exit main.
    let answers = format!(
        "2\n2\nNightly files\n1\n{}\n\n\nno\n1\nnightly-files\n0\nyes\nno\nyes\n0\n",
        source.path().display()
    );
    let mut child = engine
        .command()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(answers.as_bytes())
        .await
        .unwrap();
    let output = child.wait_with_output().await.unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let requests = engine.requests.lock().unwrap();
    let job = requests
        .iter()
        .find_map(|r| {
            if let Request::SaveJob { job } = r {
                Some(job)
            } else {
                None
            }
        })
        .unwrap();
    assert_eq!(job.name, "Nightly files");
    assert_eq!(job.schedule, pbsgui_ipc::Schedule::Manual);
    assert!(
        matches!(&job.destination, pbsgui_ipc::JobDestination::Pbs { server_id, backup_id } if server_id == "pbs" && backup_id == "nightly-files")
    );
}

#[tokio::test]
async fn eof_or_cancelled_wizard_never_saves_configuration() {
    let engine = Engine::start(|_| {
        vec![Reply::Error {
            message: "should not contact engine".into(),
        }]
    });
    let mut child = engine
        .command()
        .args(["jobs", "create"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b":back\n")
        .await
        .unwrap();
    let output = child.wait_with_output().await.unwrap();
    assert!(!output.status.success());
    assert!(engine.requests.lock().unwrap().is_empty());
    let eof = engine.run(&["jobs", "create"]).await;
    assert!(!eof.status.success());
    assert!(String::from_utf8_lossy(&eof.stderr).contains("input closed"));
    assert!(engine.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn stdin_requests_use_the_same_confirmation_rules_as_named_commands() {
    let engine = Engine::start(|_| vec![Reply::Pong]);
    for (input, allowed) in [
        (r#"{"request":"ping"}"#, true),
        (r#"{"request":"delete_job","id":"j"}"#, false),
    ] {
        let mut child = engine
            .command()
            .args(["--json", "request", "--file", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .await
            .unwrap();
        let output = child.wait_with_output().await.unwrap();
        assert_eq!(output.status.success(), allowed);
        if allowed {
            assert_eq!(
                serde_json::from_slice::<Value>(&output.stdout).unwrap()["reply"],
                "pong"
            );
        } else {
            assert!(String::from_utf8_lossy(&output.stderr).contains("--yes"));
        }
    }
    assert_eq!(engine.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn an_unresponsive_engine_obeys_the_cli_deadline() {
    let socket = format!("pbsgui-cli-timeout-{}", uuid::Uuid::new_v4());
    let listener = ListenerOptions::new()
        .name(pbsgui_ipc::socket_name(&socket).unwrap())
        .create_tokio()
        .unwrap();
    let server = tokio::spawn(async move {
        let _connection = listener.accept().await.unwrap();
        std::future::pending::<()>().await;
    });
    let result = tokio::process::Command::new(env!("CARGO_BIN_EXE_pbsgui-cli"))
        .args(["--socket", &socket, "--timeout", "1", "status"])
        .output()
        .await
        .unwrap();
    server.abort();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("timed out"));
}
