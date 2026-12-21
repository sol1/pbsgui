//! Every application data request, including raw local IPC, passes this boundary.
use anyhow::{ensure, Context};
use pbsgui_core::accounts::{digest, random_secret, Store};
use pbsgui_ipc::{LocalUser, Reply, Request, Responder, UserRole};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone)]
enum Identity {
    Local,
    Recovery(String),
    Proxmox { revision: String, ticket: String },
}
#[derive(Clone)]
struct Session {
    username: String,
    revision: u64,
    expires: Instant,
    identity: Identity,
}
struct State {
    sessions: HashMap<String, Session>,
    attempts: u32,
    window: Instant,
}
pub struct Auth {
    store: Store,
    recovery: pbsgui_core::recovery::Recovery,
    state: Mutex<State>,
    hash_slots: Arc<tokio::sync::Semaphore>,
}
impl Auth {
    fn provider(&self) -> anyhow::Result<Option<crate::proxmox_auth::Policy>> {
        crate::proxmox_auth::load_path(&self.store.directory().join("proxmox-auth.json"))
    }
    pub fn machine() -> anyhow::Result<Arc<Self>> {
        let store = Store::machine();
        if !store.recovery().exists()
            && !crate::config::config_dir()
                .join("proxmox-auth.json")
                .exists()
            && !store.initialized()?
        {
            store.setup_key()?;
        }
        Ok(Self::with_store(store))
    }
    pub fn with_store(store: Store) -> Arc<Self> {
        Arc::new(Self {
            recovery: store.recovery(),
            store,
            state: Mutex::new(State {
                sessions: HashMap::new(),
                attempts: 0,
                window: Instant::now(),
            }),
            hash_slots: Arc::new(tokio::sync::Semaphore::new(4)),
        })
    }
    async fn credentials(&self, request: Request) -> anyhow::Result<Reply> {
        {
            let mut state = self.state.lock().unwrap();
            if state.window.elapsed() >= Duration::from_secs(60) {
                state.attempts = 0;
                state.window = Instant::now();
            }
            ensure!(
                state.attempts < 10,
                "Too many sign-in attempts; wait one minute"
            );
            state.attempts += 1;
        }
        let _slot = self
            .hash_slots
            .clone()
            .try_acquire_owned()
            .context("Sign-in is busy; try again")?;
        if let Request::AuthLogin { username, password } = &request {
            if !username.contains('@') {
                if username == "admin" && self.recovery.exists() {
                    if let Ok(generation) = self.recovery.consume(username, password) {
                        return self.issue(
                            LocalUser {
                                username: "admin".into(),
                                role: UserRole::Admin,
                                enabled: true,
                                master: true,
                                revision: 1,
                            },
                            Identity::Recovery(generation),
                        );
                    }
                }
                let store = self.store.clone();
                let name = username.clone();
                let password = password.clone();
                let user =
                    tokio::task::spawn_blocking(move || store.verify(&name, &password)).await??;
                ensure!(
                    !self.store.directory().join("proxmox-auth.json").exists()
                        || user.role == UserRole::Admin,
                    "Use Proxmox sign-in; only local administrators remain available for recovery"
                );
                return self.issue(user, Identity::Local);
            }
        }
        if let Request::AuthUnlock { key } = &request {
            ensure!(
                self.provider()?.is_none()
                    && !self.store.initialized()?
                    && self.store.check_setup_key(key)?,
                "Invalid initial access key or setup already completed"
            );
            return Ok(Reply::AuthStatus { initialized: false });
        }
        let provider = self.provider()?;
        let (user, identity) = match request {
            Request::AuthOpenIdStart {
                realm,
                redirect_url,
            } => {
                return crate::proxmox_auth::openid_start(
                    &provider.context("Proxmox sign-in is not configured")?,
                    &realm,
                    &redirect_url,
                )
                .await
                .map(|view| Reply::ProxmoxAuth { view })
            }
            Request::AuthOpenIdFinish {
                state,
                code,
                redirect_url,
            } => {
                let p = provider.context("Proxmox sign-in is not configured")?;
                let result =
                    crate::proxmox_auth::openid_finish(&p, &state, &code, &redirect_url).await?;
                let username = result["username"]
                    .as_str()
                    .context("Proxmox did not return an OpenID identity")?;
                let user = crate::proxmox_auth::authorize(&p, username).await?;
                return self.issue(
                    user,
                    Identity::Proxmox {
                        revision: p.revision,
                        ticket: result["ticket"]
                            .as_str()
                            .context("Proxmox did not return an OpenID ticket")?
                            .into(),
                    },
                );
            }
            Request::AuthLogin { username, password }
            | Request::AuthProxmox {
                username,
                password,
                challenge: None,
            } if provider.is_some() => {
                return self
                    .proxmox_login(provider.unwrap(), &username, &password, None)
                    .await;
            }
            Request::AuthProxmox {
                username,
                password,
                challenge,
            } => {
                return self
                    .proxmox_login(
                        provider.context("Proxmox sign-in is not configured")?,
                        &username,
                        &password,
                        challenge.as_deref(),
                    )
                    .await;
            }
            request => {
                ensure!(provider.is_none(),"Local passwords and access-key setup are disabled; use Proxmox or a CLI-generated admin token");
                let store = self.store.clone();
                let user = tokio::task::spawn_blocking(move || match request {
                    Request::AuthLogin { username, password } => store.verify(&username, &password),
                    Request::AuthBootstrap {
                        key,
                        username,
                        password,
                    } => store.bootstrap(&key, &username, &password),
                    _ => anyhow::bail!("Invalid authentication request"),
                })
                .await??;
                (user, Identity::Local)
            }
        };
        self.issue(user, identity)
    }
    async fn proxmox_login(
        &self,
        p: crate::proxmox_auth::Policy,
        username: &str,
        password: &str,
        challenge: Option<&str>,
    ) -> anyhow::Result<Reply> {
        let result = crate::proxmox_auth::ticket(&p, username, password, challenge).await?;
        if crate::proxmox_auth::needs_mfa(&result) {
            return Ok(Reply::ProxmoxAuth {
                view: serde_json::json!({"mfa_required":true,"challenge":result["ticket"]}),
            });
        }
        let principal = result["username"]
            .as_str()
            .context("Proxmox did not return an identity")?;
        let user = crate::proxmox_auth::authorize(&p, principal).await?;
        self.issue(
            user,
            Identity::Proxmox {
                revision: p.revision,
                ticket: result["ticket"].as_str().unwrap().into(),
            },
        )
    }
    fn issue(&self, user: LocalUser, identity: Identity) -> anyhow::Result<Reply> {
        let minutes = std::fs::read(pbsgui_core::config::config_dir().join("web.json"))
            .ok()
            .filter(|v| v.len() <= 1024 * 1024)
            .and_then(|v| serde_json::from_slice::<serde_json::Value>(&v).ok())
            .and_then(|v| v.get("session_minutes").and_then(|v| v.as_u64()))
            .filter(|v| (1..=1440).contains(v))
            .unwrap_or(30);
        let ttl = Duration::from_secs(minutes * 60);
        let token = random_secret();
        let mut state = self.state.lock().unwrap();
        state.sessions.retain(|_, s| s.expires > Instant::now());
        ensure!(
            state.sessions.len() < 512,
            "Application session limit reached"
        );
        state.sessions.insert(
            digest(&token),
            Session {
                username: user.username.clone(),
                revision: user.revision,
                expires: Instant::now() + ttl,
                identity,
            },
        );
        Ok(Reply::AuthSession {
            token,
            user,
            expires_unix: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
                + ttl.as_secs(),
        })
    }
    async fn validate(&self, token: &str) -> anyhow::Result<LocalUser> {
        ensure!(token.len() == 64, "Sign in with username and password");
        let session = self
            .state
            .lock()
            .unwrap()
            .sessions
            .get(&digest(token))
            .filter(|s| s.expires > Instant::now())
            .cloned()
            .context("Session expired; sign in again")?;
        match session.identity {
            Identity::Recovery(generation) => {
                ensure!(
                    self.recovery.valid_session(&generation)?,
                    "Recovery session was revoked; generate a fresh token locally"
                );
                return Ok(LocalUser {
                    username: "admin".into(),
                    role: UserRole::Admin,
                    enabled: true,
                    master: true,
                    revision: 1,
                });
            }
            Identity::Proxmox { revision, ticket } => {
                let p = self
                    .provider()?
                    .context("Proxmox sign-in configuration changed")?;
                ensure!(
                    p.revision == revision,
                    "Proxmox role configuration changed; sign in again"
                );
                let result =
                    crate::proxmox_auth::ticket(&p, &session.username, &ticket, None).await?;
                ensure!(
                    !crate::proxmox_auth::needs_mfa(&result),
                    "Proxmox requires complete MFA authentication"
                );
                return crate::proxmox_auth::authorize(&p, &session.username).await;
            }
            Identity::Local => {}
        }
        let user = self.store.user(&session.username)?;
        ensure!(
            !self.store.directory().join("proxmox-auth.json").exists()
                || user.role == UserRole::Admin,
            "Use Proxmox sign-in; only local administrators remain available for recovery"
        );
        ensure!(
            user.revision == session.revision,
            "Credentials or role changed; sign in again"
        );
        Ok(user)
    }
    pub async fn handle(
        self: Arc<Self>,
        store: Arc<crate::jobstore::JobStore>,
        request: Request,
        mut responder: Responder,
    ) {
        let outcome: anyhow::Result<Option<(Request, LocalUser)>> = match request {
            Request::Ping => {
                let _ = responder.send(&Reply::Pong).await;
                return;
            }
            Request::AuthStatus => {
                let reply = if self.recovery.exists()
                    || crate::config::config_dir()
                        .join("proxmox-auth.json")
                        .exists()
                {
                    Ok(Reply::AuthStatus { initialized: true })
                } else {
                    self.store
                        .initialized()
                        .map(|initialized| Reply::AuthStatus { initialized })
                };
                send(&mut responder, reply).await;
                return;
            }
            Request::AuthProvider => {
                send(
                    &mut responder,
                    crate::proxmox_auth::public()
                        .await
                        .map(|view| Reply::ProxmoxAuth { view }),
                )
                .await;
                return;
            }
            request @ (Request::AuthLogin { .. }
            | Request::AuthOpenIdStart { .. }
            | Request::AuthOpenIdFinish { .. }
            | Request::AuthProxmox { .. }
            | Request::AuthBootstrap { .. }
            | Request::AuthUnlock { .. }) => {
                let reply = self.credentials(request).await;
                send(&mut responder, reply).await;
                return;
            }
            Request::Authenticated { token, request } => match self.validate(&token).await {
                Err(e) => Err(e),
                Ok(user) => {
                    if matches!(*request, Request::AuthLogout) {
                        self.state.lock().unwrap().sessions.remove(&digest(&token));
                        let _ = responder
                            .send(&Reply::Finished {
                                success: true,
                                message: "Signed out".into(),
                            })
                            .await;
                        return;
                    }
                    Ok(Some((*request, user)))
                }
            },
            _ => Err(anyhow::anyhow!(
                "Sign in with a local username and password before accessing the application"
            )),
        };
        let (request, user) = match outcome {
            Ok(Some(value)) => value,
            Ok(None) => return,
            Err(e) => {
                send(&mut responder, Err(e)).await;
                return;
            }
        };
        if !allowed(user.role, &request) {
            send(
                &mut responder,
                Err(anyhow::anyhow!(
                    "Your {:?} role does not permit this operation",
                    user.role
                )),
            )
            .await;
            return;
        }
        let _update_activity = if !crate::updates::is_request(&request)
            && !matches!(&request, Request::RunJob { .. })
        {
            let guard = crate::updates::ACTIVITY.read().await;
            if crate::updates::installing() {
                send(
                    &mut responder,
                    Err(anyhow::anyhow!(
                        "Application update installation is in progress; reconnect shortly"
                    )),
                )
                .await;
                return;
            }
            Some(guard)
        } else {
            None
        };
        let _configuration_guard = if crate::configuration::writes_configuration(&request) {
            Some(crate::configuration::GATE.write().await)
        } else {
            None
        };
        let reply = match request {
            Request::GetUpdates => crate::updates::status().map(|view| Reply::Updates { view }),
            Request::SaveUpdateSettings { settings } => crate::updates::configure(settings).await.map(|view| Reply::Updates { view }),
            Request::CheckUpdates => crate::updates::action("check").await.map(|view| Reply::Updates { view }),
            Request::DownloadUpdate => crate::updates::action("download").await.map(|view| Reply::Updates { view }),
            Request::InstallUpdate => crate::updates::action("install").await.map(|view| Reply::Updates { view }),
            Request::GetTlsSettings => Ok(Reply::TlsSettings { ignore_certificate_errors: pbsgui_core::tls::ignored() }),
            Request::SaveTlsSettings { ignore_certificate_errors } => pbsgui_core::tls::save(ignore_certificate_errors).map(|_| Reply::TlsSettings { ignore_certificate_errors }),
            Request::GetProxmoxAuth=>crate::proxmox_auth::settings().await.map(|view|Reply::ProxmoxAuth{view}),
            Request::PreviewProxmoxCertificate{endpoint}=>crate::proxmox_auth::preview(&endpoint).await.map(|view|Reply::ProxmoxAuth{view}),
            Request::TrustProxmoxCertificate{endpoint,sha256,confirmed}=>crate::proxmox_auth::trust(&endpoint,&sha256,confirmed).await.map(|_|Reply::Finished{success:true,message:"Proxmox certificate trust saved permanently. Sign in again through Proxmox.".into()}),
            Request::JoinProxmox{endpoint,sha256,password,challenge}=>crate::proxmox_auth::join(&endpoint,&sha256,&password,challenge.as_deref()).await.map(|view|Reply::ProxmoxAuth{view}),
            Request::SetProxmoxRole{username,role}=>crate::proxmox_auth::set_role(&username,role).await.map(|_|Reply::Finished{success:true,message:"Proxmox role saved; sign in again".into()}),
            Request::ListUsers|Request::SaveUser{..}|Request::DeleteUser{..}|Request::ChangePassword{..} if user.username.contains('@') && crate::proxmox_auth::load().is_ok_and(|p|p.is_some())=>Err(anyhow::anyhow!("Manage identities and passwords in Proxmox; manage PBSGui roles in Proxmox authentication settings")),
            Request::AuthWhoami => Ok(Reply::AuthUser { user }),
            Request::ListUsers => self.store.users().map(|users| Reply::Users { users }),
            Request::SaveUser {
                username,
                role,
                enabled,
                password,
            } => {
                let accounts = self.store.clone();
                tokio::task::spawn_blocking(move || {
                    accounts
                        .save(&username, role, enabled, password.as_deref())
                        .map(|user| Reply::AuthUser { user })
                })
                .await
                .unwrap_or_else(|e| Err(e.into()))
            }
            Request::DeleteUser { username } => {
                self.store.delete(&username).map(|_| Reply::Deleted)
            }
            Request::ChangePassword { current, password } => {
                let accounts = self.store.clone();
                tokio::task::spawn_blocking(move || {
                    accounts
                        .change_password(&user.username, &current, &password)
                        .map(|_| Reply::Finished {
                            success: true,
                            message: "Password changed; sign in again".into(),
                        })
                })
                .await
                .unwrap_or_else(|e| Err(e.into()))
            }
            Request::GetEncryptionKey { job_id } if user.role != UserRole::Admin => {
                crate::enckey::get(&job_id).map(|info| Reply::EncryptionKey {
                    info: info.map(|mut i| {
                        i.key.clear();
                        i
                    }),
                })
            }
            request => {
                crate::handler::handle(store, request, responder).await;
                return;
            }
        };
        send(&mut responder, reply).await;
    }
}
async fn send(responder: &mut Responder, result: anyhow::Result<Reply>) {
    let reply = result.unwrap_or_else(|e| Reply::Error {
        message: format!("{e:#}"),
    });
    let _ = responder.send(&reply).await;
}
fn allowed(role: UserRole, request: &Request) -> bool {
    if matches!(
        request,
        Request::Authenticated { .. }
            | Request::AuthProvider
            | Request::AuthOpenIdStart { .. }
            | Request::AuthOpenIdFinish { .. }
            | Request::AuthProxmox { .. }
            | Request::AuthStatus
            | Request::AuthUnlock { .. }
            | Request::AuthBootstrap { .. }
            | Request::AuthLogin { .. }
    ) {
        return false;
    }
    if role == UserRole::Admin {
        return true;
    }
    if matches!(request,Request::SaveJob{job} if matches!(job.source,pbsgui_ipc::JobSource::Configuration))
    {
        return false;
    }
    if matches!(
        request,
        Request::ListUsers
            | Request::SaveUpdateSettings { .. }
            | Request::CheckUpdates
            | Request::DownloadUpdate
            | Request::InstallUpdate
            | Request::SaveTlsSettings { .. }
            | Request::GetProxmoxAuth
            | Request::PreviewProxmoxCertificate { .. }
            | Request::TrustProxmoxCertificate { .. }
            | Request::BackupConfiguration { .. }
            | Request::InspectConfigurationBackup { .. }
            | Request::RestoreConfiguration { .. }
            | Request::SaveConfigurationJob { .. }
            | Request::JoinProxmox { .. }
            | Request::SetProxmoxRole { .. }
            | Request::EnrollBackupService { .. }
            | Request::RemoveBackupService { .. }
            | Request::SaveUser { .. }
            | Request::DeleteUser { .. }
            | Request::RunJob { .. }
            | Request::CancelJob { .. }
            | Request::Restore { .. }
            | Request::RestoreSql { .. }
            | Request::RestoreSqlToFile { .. }
    ) {
        return false;
    }
    if role == UserRole::Config {
        return true;
    }
    matches!(
        request,
        Request::Ping
            | Request::AuthWhoami
            | Request::AuthLogout
            | Request::ChangePassword { .. }
            | Request::ListJobs
            | Request::ListRunning
            | Request::ListSnapshots { .. }
            | Request::ListFiles { .. }
            | Request::ListSqlSnapshots { .. }
            | Request::GetSqlRestoreWindow { .. }
            | Request::ListSqlConnections
            | Request::ListPbsServers
            | Request::ListRelayAgents
            | Request::GetBackupServiceSetup
            | Request::GetBackupServiceConfig { .. }
            | Request::GetEncryptionKey { .. }
            | Request::GetNotifications
            | Request::GetMetrics
            | Request::GetTlsSettings
            | Request::GetUpdates
            | Request::ListSqlPending
    )
}

#[cfg(test)]
mod tests;
