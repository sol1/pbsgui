//! Every application data request, including raw local IPC, passes this boundary.
use anyhow::{ensure, Context};
use pbsgui_core::accounts::{digest, random_secret, Store};
use pbsgui_ipc::{LocalUser, Reply, Request, Responder, UserRole};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Session {
    username: String,
    revision: u64,
    expires: Instant,
}
struct State {
    sessions: HashMap<String, Session>,
    attempts: u32,
    window: Instant,
}
pub struct Auth {
    store: Store,
    state: Mutex<State>,
    hash_slots: Arc<tokio::sync::Semaphore>,
}
impl Auth {
    pub fn machine() -> anyhow::Result<Arc<Self>> {
        let store = Store::machine();
        if !store.initialized()? {
            store.setup_key()?;
        }
        Ok(Self::with_store(store))
    }
    pub fn with_store(store: Store) -> Arc<Self> {
        Arc::new(Self {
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
        if let Request::AuthUnlock { key } = &request {
            ensure!(
                !self.store.initialized()? && self.store.check_setup_key(key)?,
                "Invalid initial access key or setup already completed"
            );
            return Ok(Reply::AuthStatus { initialized: false });
        }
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
    fn validate(&self, token: &str) -> anyhow::Result<LocalUser> {
        ensure!(token.len() == 64, "Sign in with username and password");
        let state = self.state.lock().unwrap();
        let session = state
            .sessions
            .get(&digest(token))
            .filter(|s| s.expires > Instant::now())
            .context("Session expired; sign in again")?;
        let user = self.store.user(&session.username)?;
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
                let reply = self
                    .store
                    .initialized()
                    .map(|initialized| Reply::AuthStatus { initialized });
                send(&mut responder, reply).await;
                return;
            }
            request @ (Request::AuthLogin { .. }
            | Request::AuthBootstrap { .. }
            | Request::AuthUnlock { .. }) => {
                let reply = self.credentials(request).await;
                send(&mut responder, reply).await;
                return;
            }
            Request::Authenticated { token, request } => match self.validate(&token) {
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
        let reply = match request {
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
    if matches!(
        request,
        Request::ListUsers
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
            | Request::ListSqlPending
    )
}

#[cfg(test)]
mod tests;
