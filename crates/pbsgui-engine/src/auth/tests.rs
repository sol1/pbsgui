use super::*;
#[tokio::test]
async fn local_administrator_still_signs_in_and_works_with_a_damaged_provider() {
    let f = Fixture::new();
    f.master().await;
    std::fs::write(
        f._dir.path().join("proxmox-auth.json"),
        b"broken certificate/provider data",
    )
    .unwrap();
    let reply = f
        .call(Request::AuthLogin {
            username: "master".into(),
            password: "master fixture password".into(),
        })
        .await;
    let Reply::AuthSession { token, .. } = reply else {
        panic!("{reply:?}")
    };
    assert!(matches!(
        f.send(&token, Request::ListJobs).await,
        Reply::Jobs { .. }
    ));
    assert!(matches!(
        f.call(Request::AuthLogin {
            username: "master".into(),
            password: "wrong password".into()
        })
        .await,
        Reply::Error { .. }
    ));
}
#[test]
fn configuration_recovery_is_admin_only() {
    for request in [
        Request::BackupConfiguration {
            password: "fixture".into(),
        },
        Request::InspectConfigurationBackup {
            data: "fixture".into(),
            password: "fixture".into(),
        },
        Request::RestoreConfiguration {
            data: "fixture".into(),
            password: "fixture".into(),
            confirmed: true,
            resume_schedules: false,
        },
    ] {
        assert!(allowed(UserRole::Admin, &request));
        assert!(!allowed(UserRole::Config, &request));
        assert!(!allowed(UserRole::ReadOnly, &request));
    }
}
#[tokio::test]
async fn one_use_recovery_admin_does_not_need_a_local_password_record_and_rotation_revokes_it() {
    let f = Fixture::new();
    let token = pbsgui_core::accounts::random_secret();
    let path = f._dir.path().join("admin-recovery.json");
    let record = serde_json::json!({"version":1,"generation":"first","hash":digest(&token),"expires":u64::MAX,"consumed":false});
    std::fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
    assert!(matches!(
        f.call(Request::AuthStatus).await,
        Reply::AuthStatus { initialized: true }
    ));
    let session = match f
        .call(Request::AuthLogin {
            username: "admin".into(),
            password: token.clone(),
        })
        .await
    {
        Reply::AuthSession { token, user, .. } => {
            assert_eq!(user.role, UserRole::Admin);
            token
        }
        r => panic!("{r:?}"),
    };
    assert!(matches!(
        f.call(Request::AuthLogin {
            username: "admin".into(),
            password: token
        })
        .await,
        Reply::Error { .. }
    ));
    assert!(matches!(
        f.send(&session, Request::ListJobs).await,
        Reply::Jobs { .. }
    ));
    let mut rotated = record;
    rotated["generation"] = "second".into();
    std::fs::write(path, serde_json::to_vec(&rotated).unwrap()).unwrap();
    assert!(matches!(
        f.send(&session, Request::ListJobs).await,
        Reply::Error { .. }
    ));
}
#[test]
fn only_admin_can_join_proxmox_and_assign_application_roles() {
    for request in [
        Request::GetProxmoxAuth,
        Request::JoinProxmox {
            endpoint: "https://pve:8006".into(),
            sha256: "a".repeat(64),
            password: "fixture".into(),
            challenge: None,
        },
        Request::SetProxmoxRole {
            username: "user@pam".into(),
            role: UserRole::Admin,
        },
    ] {
        assert!(allowed(UserRole::Admin, &request));
        assert!(!allowed(UserRole::Config, &request));
        assert!(!allowed(UserRole::ReadOnly, &request));
    }
    for role in [UserRole::Admin, UserRole::Config, UserRole::ReadOnly] {
        assert!(!allowed(
            role,
            &Request::AuthProxmox {
                username: "user@pam".into(),
                password: "fixture".into(),
                challenge: None
            }
        ));
    }
}
#[test]
fn service_enrollment_requires_admin_while_config_can_manage_setup_and_readonly_can_view() {
    let enroll = Request::EnrollBackupService {
        name: "db01".into(),
        controller: "proxy:8317".into(),
        confirmed: true,
    };
    let configure = Request::ConfigureBackupService {
        name: "db01".into(),
        writer_identities: vec!["DOMAIN\\sql".into()],
    };
    let status = Request::GetBackupServiceConfig {
        name: "db01".into(),
    };
    assert!(allowed(UserRole::Admin, &enroll));
    assert!(!allowed(UserRole::Config, &enroll));
    assert!(!allowed(UserRole::ReadOnly, &enroll));
    assert!(allowed(UserRole::Config, &configure));
    assert!(!allowed(UserRole::ReadOnly, &configure));
    assert!(allowed(UserRole::ReadOnly, &status));
}
use tokio::io::{AsyncBufReadExt, BufReader};
struct Fixture {
    _dir: tempfile::TempDir,
    auth: Arc<Auth>,
    jobs: Arc<crate::jobstore::JobStore>,
    key: String,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("users.json"));
        let key = store.setup_key().unwrap();
        let auth = Auth::with_store(store);
        let jobs = Arc::new(crate::jobstore::JobStore::with_path(
            dir.path().join("jobs.json"),
        ));
        Self {
            _dir: dir,
            auth,
            jobs,
            key,
        }
    }
    async fn call(&self, request: Request) -> Reply {
        let (read, write) = tokio::io::duplex(65536);
        let auth = self.auth.clone();
        let jobs = self.jobs.clone();
        let task = tokio::spawn(async move {
            auth.handle(jobs, request, Responder::from_writer(write))
                .await;
        });
        let mut line = String::new();
        BufReader::new(read).read_line(&mut line).await.unwrap();
        task.await.unwrap();
        serde_json::from_str(&line).unwrap()
    }
    async fn master(&self) -> String {
        match self
            .call(Request::AuthBootstrap {
                key: self.key.clone(),
                username: "master".into(),
                password: "master fixture password".into(),
            })
            .await
        {
            Reply::AuthSession { token, .. } => token,
            r => panic!("{r:?}"),
        }
    }
    async fn login(&self, name: &str) -> String {
        match self
            .call(Request::AuthLogin {
                username: name.into(),
                password: "operator fixture password".into(),
            })
            .await
        {
            Reply::AuthSession { token, .. } => token,
            r => panic!("{r:?}"),
        }
    }
    async fn send(&self, token: &str, request: Request) -> Reply {
        self.call(Request::Authenticated {
            token: token.into(),
            request: Box::new(request),
        })
        .await
    }
}
#[tokio::test]
async fn key_unlock_never_grants_application_access_and_nested_auth_is_rejected() {
    let f = Fixture::new();
    assert!(matches!(
        f.call(Request::AuthUnlock { key: f.key.clone() }).await,
        Reply::AuthStatus { initialized: false }
    ));
    for request in [
        Request::ListJobs,
        Request::ListUsers,
        Request::ListSqlConnections,
    ] {
        assert!(matches!(f.call(request).await, Reply::Error { .. }));
    }
    let token = f.master().await;
    assert!(matches!(
        f.send(&token, Request::ListJobs).await,
        Reply::Jobs { .. }
    ));
    assert!(matches!(
        f.send(
            &token,
            Request::Authenticated {
                token: token.clone(),
                request: Box::new(Request::ListJobs)
            }
        )
        .await,
        Reply::Error { .. }
    ));
    assert!(matches!(
        f.call(Request::AuthBootstrap {
            key: f.key.clone(),
            username: "other".into(),
            password: "second fixture password".into()
        })
        .await,
        Reply::Error { .. }
    ));
    let encoded = serde_json::to_value(Request::Authenticated {
        token: token.clone(),
        request: Box::new(Request::ListJobs),
    })
    .unwrap();
    assert_eq!(encoded["request"], "authenticated");
    assert_eq!(encoded["operation"]["request"], "list_jobs");
}
#[tokio::test]
async fn roles_are_enforced_on_raw_ipc_and_password_changes_revoke_sessions() {
    let f = Fixture::new();
    let admin = f.master().await;
    for (name, role) in [
        ("operator", UserRole::Config),
        ("auditor", UserRole::ReadOnly),
    ] {
        assert!(matches!(
            f.send(
                &admin,
                Request::SaveUser {
                    username: name.into(),
                    role,
                    enabled: true,
                    password: Some("operator fixture password".into())
                }
            )
            .await,
            Reply::AuthUser { .. }
        ));
    }
    let config = f.login("operator").await;
    let read = f.login("auditor").await;
    for token in [&config, &read] {
        for request in [
            Request::RunJob {
                id: "missing".into(),
            },
            Request::CancelJob {
                id: "missing".into(),
            },
            Request::ListUsers,
        ] {
            let Reply::Error { message } = f.send(token, request).await else {
                panic!("Role bypass")
            };
            assert!(message.contains("role"));
        }
    }
    assert!(matches!(
        f.send(
            &read,
            Request::SaveMetrics {
                settings: pbsgui_ipc::MetricsSettings {
                    mode: pbsgui_ipc::MetricsMode::Off,
                    port: 9654,
                    bind: "127.0.0.1".into(),
                    textfile_dir: String::new()
                }
            }
        )
        .await,
        Reply::Error { .. }
    ));
    let mut job = crate::operational::job("auth-config-schedule");
    job.schedule = pbsgui_ipc::Schedule::Interval { minutes: 15 };
    assert!(matches!(
        f.send(&config, Request::SaveJob { job: job.clone() }).await,
        Reply::Saved { .. }
    ));
    assert!(matches!(
        f.jobs.get(&job.id).unwrap().schedule,
        pbsgui_ipc::Schedule::Interval { minutes: 15 }
    ));
    assert!(matches!(
        f.send(&read, Request::ListJobs).await,
        Reply::Jobs { .. }
    ));
    assert!(matches!(
        f.send(
            &config,
            Request::ChangePassword {
                current: "operator fixture password".into(),
                password: "changed fixture password".into()
            }
        )
        .await,
        Reply::Finished { success: true, .. }
    ));
    assert!(matches!(
        f.send(&config, Request::ListJobs).await,
        Reply::Error { .. }
    ));
    assert!(matches!(
        f.send(&read, Request::AuthLogout).await,
        Reply::Finished { success: true, .. }
    ));
    assert!(matches!(
        f.send(&read, Request::ListJobs).await,
        Reply::Error { .. }
    ));
}
#[tokio::test]
async fn role_revision_expiry_restart_and_rate_limit_fail_closed() {
    let f = Fixture::new();
    let admin = f.master().await;
    f.auth
        .state
        .lock()
        .unwrap()
        .sessions
        .get_mut(&digest(&admin))
        .unwrap()
        .expires = Instant::now() - Duration::from_secs(1);
    assert!(matches!(
        f.send(&admin, Request::ListJobs).await,
        Reply::Error { .. }
    ));
    let other = Auth::with_store(f.auth.store.clone());
    assert!(other.validate(&admin).await.is_err());
    for _ in 0..9 {
        let _ = f
            .call(Request::AuthLogin {
                username: "missing".into(),
                password: "wrong fixture password".into(),
            })
            .await;
    }
    let Reply::Error { message } = f
        .call(Request::AuthLogin {
            username: "missing".into(),
            password: "wrong fixture password".into(),
        })
        .await
    else {
        panic!()
    };
    assert!(message.contains("Too many"));
}
#[test]
fn update_installation_and_policy_changes_require_admin() {
    use pbsgui_ipc::{Request, UpdateSettings, UserRole};
    for request in [
        Request::SaveUpdateSettings {
            settings: UpdateSettings::default(),
        },
        Request::CheckUpdates,
        Request::DownloadUpdate,
        Request::InstallUpdate,
    ] {
        assert!(super::allowed(UserRole::Admin, &request));
        assert!(!super::allowed(UserRole::Config, &request));
        assert!(!super::allowed(UserRole::ReadOnly, &request));
    }
    assert!(super::allowed(UserRole::ReadOnly, &Request::GetUpdates));
}
