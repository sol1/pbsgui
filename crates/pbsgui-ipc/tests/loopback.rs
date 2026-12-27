//! Round-trip the IPC transport over a real local socket on the test machine.

use std::time::Duration;

use pbsgui_ipc::transport::{self, Responder};
use pbsgui_ipc::{Job, JobDestination, JobSource, Reply, Request, Schedule};

async fn demo_handler(request: Request, mut responder: Responder) {
    match request {
        Request::Ping => {
            let _ = responder.send(&Reply::Pong).await;
        }
        Request::CheckUpdates {
            include_prereleases,
            channel,
        } => {
            let channel = channel.unwrap_or_default();
            let tag = match channel {
                pbsgui_ipc::ReleaseChannel::Original => "v0.4.0",
                pbsgui_ipc::ReleaseChannel::Cs => "v0.4.0-cs.rc.9",
            };
            let _ = responder
                .send(&Reply::UpdateCheck {
                    check: pbsgui_ipc::UpdateCheck {
                        channel,
                        source_switch: channel == pbsgui_ipc::ReleaseChannel::Cs,
                        installed_version: "0.3.0".into(),
                        include_prereleases,
                        available: Some(pbsgui_ipc::AvailableRelease {
                            version: tag.trim_start_matches('v').into(),
                            url: format!(
                                "https://github.com/{}/releases/tag/{tag}",
                                channel.repository()
                            ),
                        }),
                    },
                })
                .await;
        }
        Request::GetReleaseChannel => {
            let _ = responder
                .send(&Reply::ReleaseChannel {
                    channel: pbsgui_ipc::ReleaseChannel::Cs,
                })
                .await;
        }
        Request::SaveReleaseChannel { channel } => {
            let _ = responder.send(&Reply::ReleaseChannel { channel }).await;
        }
        Request::ListJobs => {
            let _ = responder.send(&Reply::Jobs { jobs: vec![] }).await;
        }
        Request::SaveJob { job } => {
            let _ = responder.send(&Reply::Saved { id: job.id }).await;
        }
        Request::DeleteJob { .. } => {
            let _ = responder.send(&Reply::Deleted).await;
        }
        Request::RunJob { id } => {
            let _ = responder.send(&Reply::Accepted { job_id: id }).await;
            let _ = responder
                .send(&Reply::Progress {
                    fraction: 0.5,
                    message: "halfway".into(),
                })
                .await;
            let _ = responder
                .send(&Reply::Finished {
                    success: true,
                    message: "done".into(),
                })
                .await;
        }
        Request::CancelJob { .. } => {
            let _ = responder
                .send(&Reply::Finished {
                    success: false,
                    message: "no run in progress".into(),
                })
                .await;
        }
        Request::ListRunning => {
            let _ = responder.send(&Reply::Running { jobs: vec![] }).await;
        }
        Request::ListSnapshots { .. } => {
            let _ = responder
                .send(&Reply::Snapshots { snapshots: vec![] })
                .await;
        }
        Request::ListFiles { .. } => {
            let _ = responder.send(&Reply::Files { files: vec![] }).await;
        }
        Request::Restore { .. } => {
            let _ = responder
                .send(&Reply::Finished {
                    success: true,
                    message: "restored".into(),
                })
                .await;
        }
        Request::DiscoverSql { .. } => {
            let _ = responder
                .send(&Reply::SqlInstances { instances: vec![] })
                .await;
        }
        Request::ProbeSql { .. } => {
            let _ = responder
                .send(&Reply::Error {
                    message: "probe not supported in loopback test".into(),
                })
                .await;
        }
        Request::CheckSql { .. } => {
            let _ = responder.send(&Reply::SqlChecks { checks: vec![] }).await;
        }
        Request::ListSqlSnapshots { .. } => {
            let _ = responder
                .send(&Reply::Snapshots { snapshots: vec![] })
                .await;
        }
        Request::GetSqlRestoreWindow { .. } => {
            let _ = responder
                .send(&Reply::SqlRestoreWindow {
                    window: pbsgui_ipc::SqlRestoreWindow {
                        full_points: vec![],
                        pit_earliest: None,
                        pit_latest: None,
                        log_count: 0,
                        log_total_size: None,
                    },
                })
                .await;
        }
        Request::RestoreSql { .. } => {
            let _ = responder
                .send(&Reply::Finished {
                    success: true,
                    message: "restored".into(),
                })
                .await;
        }
        Request::RestoreSqlToFile { .. } => {
            let _ = responder
                .send(&Reply::Finished {
                    success: true,
                    message: "saved".into(),
                })
                .await;
        }
        Request::ListSqlConnections => {
            let _ = responder
                .send(&Reply::SqlConnections {
                    connections: vec![],
                })
                .await;
        }
        Request::SaveSqlConnection { connection, .. } => {
            let _ = responder.send(&Reply::Saved { id: connection.id }).await;
        }
        Request::DeleteSqlConnection { .. } => {
            let _ = responder.send(&Reply::Deleted).await;
        }
        Request::ListPbsServers => {
            let _ = responder.send(&Reply::PbsServers { servers: vec![] }).await;
        }
        Request::SavePbsServer { server, .. } => {
            let _ = responder.send(&Reply::Saved { id: server.id }).await;
        }
        Request::DeletePbsServer { .. } => {
            let _ = responder.send(&Reply::Deleted).await;
        }
        Request::TestPbsServer { .. } => {
            let _ = responder
                .send(&Reply::Finished {
                    success: true,
                    message: "ok".into(),
                })
                .await;
        }
        Request::GenerateEncryptionKey { .. }
        | Request::ImportEncryptionKey { .. }
        | Request::GetEncryptionKey { .. }
        | Request::ClearEncryptionKey { .. } => {
            let _ = responder.send(&Reply::EncryptionKey { info: None }).await;
        }
        Request::GetNotifications => {
            let _ = responder
                .send(&Reply::Notifications {
                    settings: sample_notifications(),
                    has_smtp_password: false,
                    has_webhook_url: false,
                })
                .await;
        }
        Request::SaveNotifications { .. } => {
            let _ = responder
                .send(&Reply::Saved {
                    id: "notify".into(),
                })
                .await;
        }
        Request::TestNotification { .. } => {
            let _ = responder
                .send(&Reply::Finished {
                    success: true,
                    message: "test sent".into(),
                })
                .await;
        }
        Request::GetMetrics => {
            let _ = responder
                .send(&Reply::Metrics {
                    settings: pbsgui_ipc::MetricsSettings {
                        mode: pbsgui_ipc::MetricsMode::Off,
                        port: 9654,
                        bind: "127.0.0.1".into(),
                        textfile_dir: String::new(),
                    },
                })
                .await;
        }
        Request::SaveMetrics { settings } => {
            let _ = responder.send(&Reply::Metrics { settings }).await;
        }
        Request::ListRelayAgents => {
            let _ = responder.send(&Reply::RelayAgents { agents: vec![] }).await;
        }
    }
}

fn sample_notifications() -> pbsgui_ipc::NotificationSettings {
    use pbsgui_ipc::{EmailSecurity, EmailSettings, NotificationSettings, WebhookSettings};
    NotificationSettings {
        on_success: false,
        on_failure: true,
        on_stall: true,
        email: EmailSettings {
            enabled: false,
            host: String::new(),
            port: 587,
            security: EmailSecurity::Starttls,
            username: String::new(),
            from: String::new(),
            to: vec![],
        },
        webhook: WebhookSettings { enabled: false },
    }
}

async fn collect(base: &str, request: Request) -> Vec<Reply> {
    let mut last_err = None;
    for _ in 0..50 {
        let name = transport::socket_name(base).unwrap();
        let mut replies = Vec::new();
        match transport::send_request(name, &request, |r| replies.push(r)).await {
            Ok(()) => return replies,
            Err(e) => {
                last_err = Some(e);
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    }
    panic!("could not connect: {last_err:?}");
}

fn sample_job() -> Job {
    Job {
        id: "job-1".into(),
        name: "Docs".into(),
        source: JobSource::Files {
            sources: vec!["C:/data".into()],
            excludes: vec![],
            change_detection: false,
        },
        destination: JobDestination::Pbs {
            server_id: "s".into(),
            backup_id: "myhost".into(),
        },
        schedule: Schedule::Daily {
            hour: 2,
            minute: 30,
        },
        last_run: None,
        last_status: None,
        encrypted: false,
        compress: true,
    }
}

#[tokio::test]
async fn ping_pong() {
    let base = "pbsgui-test-ping";
    let name = transport::socket_name(base).unwrap();
    tokio::spawn(async move {
        let _ = transport::serve(name, demo_handler).await;
    });
    assert_eq!(collect(base, Request::Ping).await, vec![Reply::Pong]);
}

#[tokio::test]
async fn save_then_run_streams_progress() {
    let base = "pbsgui-test-jobs";
    let name = transport::socket_name(base).unwrap();
    tokio::spawn(async move {
        let _ = transport::serve(name, demo_handler).await;
    });

    let saved = collect(base, Request::SaveJob { job: sample_job() }).await;
    assert_eq!(saved, vec![Reply::Saved { id: "job-1".into() }]);

    let run = collect(base, Request::RunJob { id: "job-1".into() }).await;
    assert!(matches!(run.first(), Some(Reply::Accepted { .. })));
    assert!(run.iter().any(|r| matches!(r, Reply::Progress { .. })));
    assert!(matches!(
        run.last(),
        Some(Reply::Finished { success: true, .. })
    ));
}

#[tokio::test]
async fn release_check_returns_one_terminal_reply() {
    let base = format!("pbsgui-test-updates-{}", std::process::id());
    let name = transport::socket_name(&base).unwrap();
    let server = tokio::spawn(async move { transport::serve(name, demo_handler).await });
    let replies = tokio::time::timeout(
        Duration::from_secs(3),
        collect(
            &base,
            Request::CheckUpdates {
                include_prereleases: true,
                channel: Some(pbsgui_ipc::ReleaseChannel::Cs),
            },
        ),
    )
    .await
    .unwrap();
    assert_eq!(replies.len(), 1);
    assert!(replies[0].is_terminal());
    let Reply::UpdateCheck { check } = &replies[0] else {
        panic!("unexpected reply")
    };
    assert_eq!(check.installed_version, "0.3.0");
    assert!(check.include_prereleases);
    assert_eq!(check.channel, pbsgui_ipc::ReleaseChannel::Cs);
    assert!(check.source_switch);
    assert_eq!(check.available.as_ref().unwrap().version, "0.4.0-cs.rc.9");
    server.abort();
}
