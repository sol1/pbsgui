#![allow(dead_code)] // Shared by test binaries with different fixture needs.
use interprocess::local_socket::{tokio::prelude::*, ListenerOptions};
use pbsgui_ipc::{LocalUser, Reply, Request, UserRole};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
pub const PASSWORD: &str = "fixture-application-password";
pub fn user() -> LocalUser {
    LocalUser {
        username: "fixture-admin".into(),
        role: UserRole::Admin,
        enabled: true,
        master: true,
        revision: 1,
    }
}
pub fn credentials() -> serde_json::Value {
    serde_json::json!({"action":"login","username":"fixture-admin","password":PASSWORD})
}
pub fn auth_reply(request: &Request) -> Option<Reply> {
    match request {
        Request::Ping => Some(Reply::Pong),
        Request::AuthStatus => Some(Reply::AuthStatus { initialized: true }),
        Request::AuthLogin { username, password } => {
            Some(if username == "fixture-admin" && password == PASSWORD {
                Reply::AuthSession {
                    token: "a".repeat(64),
                    user: user(),
                    expires_unix: u64::MAX,
                }
            } else {
                Reply::Error {
                    message: "Invalid username or password".into(),
                }
            })
        }
        Request::Authenticated { token, request } if token == &"a".repeat(64) => match **request {
            Request::AuthWhoami => Some(Reply::AuthUser { user: user() }),
            Request::AuthLogout => Some(Reply::Finished {
                success: true,
                message: "Signed out".into(),
            }),
            _ => None,
        },
        _ => Some(Reply::Error {
            message: "Authentication required".into(),
        }),
    }
}
pub struct Engine(tokio::task::JoinHandle<()>);
impl Drop for Engine {
    fn drop(&mut self) {
        self.0.abort();
    }
}
pub fn attach(config: &mut pbsgui_web::config::Config) -> Engine {
    config.engine_socket = format!(
        "pbsgui-web-auth-fixture-{}",
        pbsgui_web::config::random_key()
    );
    let listener = ListenerOptions::new()
        .name(pbsgui_ipc::socket_name(&config.engine_socket).unwrap())
        .create_tokio()
        .unwrap();
    Engine(tokio::spawn(async move {
        loop {
            let conn = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut conn = BufReader::new(conn);
                let mut line = String::new();
                conn.read_line(&mut line).await.unwrap();
                let request: Request = serde_json::from_str(&line).unwrap();
                let reply=auth_reply(&request).unwrap_or(Reply::Error{message:"Adapter-only fixture: engine business operations are covered by real engine interoperability tests".into()});
                let mut bytes = serde_json::to_vec(&reply).unwrap();
                bytes.push(b'\n');
                conn.get_mut().write_all(&bytes).await.unwrap();
            });
        }
    }))
}
pub fn config_account(path: &std::path::Path) -> std::path::PathBuf {
    let accounts = pbsgui_core::accounts::Store::at(path.with_file_name("users.json"));
    if !accounts.initialized().unwrap() {
        let key = accounts.setup_key().unwrap();
        accounts.bootstrap(&key, "fixture-admin", PASSWORD).unwrap();
    }
    let file = path.with_file_name("fixture-application-password.txt");
    std::fs::write(&file, PASSWORD).unwrap();
    file
}
