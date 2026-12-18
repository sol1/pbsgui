//! Proxmox VE authenticates people; PBSGui grants application roles separately.
use anyhow::{ensure, Context};
use pbsgui_ipc::{LocalUser, UserRole};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};

pub const GROUP: &str = "PBS-SQL-Backup";
static WRITE_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
struct RealmCache {
    revision: String,
    read_at: std::time::Instant,
    realms: Value,
}
static REALMS: tokio::sync::Mutex<Option<RealmCache>> = tokio::sync::Mutex::const_new(None);
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub version: u32,
    pub endpoint: String,
    pub sha256: String,
    pub reader: String,
    pub secret_key: String,
    pub revision: String,
    pub roles: BTreeMap<String, UserRole>,
}
pub fn load() -> anyhow::Result<Option<Policy>> {
    let path = crate::config::config_dir().join("proxmox-auth.json");
    load_path(&path)
}
pub(crate) fn load_path(path: &std::path::Path) -> anyhow::Result<Option<Policy>> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        bytes.len() <= 65536,
        "Proxmox sign-in configuration is too large"
    );
    let p: Policy = serde_json::from_slice(&bytes)
        .context("Proxmox sign-in configuration is damaged; recover with a local admin token")?;
    ensure!(
        p.version == 1 && p.roles.len() <= 256,
        "Unsupported Proxmox sign-in configuration"
    );
    endpoint(&p.endpoint)?;
    client(&p)?;
    Ok(Some(p))
}
fn save(p: &Policy) -> anyhow::Result<()> {
    save_path(&crate::config::config_dir().join("proxmox-auth.json"), p)
}
fn save_path(path: &std::path::Path, p: &Policy) -> anyhow::Result<()> {
    crate::signed::write_atomic(path, &serde_json::to_vec_pretty(p)?)
}
pub fn endpoint(value: &str) -> anyhow::Result<url::Url> {
    let u = url::Url::parse(value)
        .context("Enter a Proxmox VE HTTPS origin, for example https://pve.example:8006")?;
    ensure!(
        u.scheme() == "https"
            && u.host_str().is_some()
            && u.username().is_empty()
            && u.password().is_none()
            && u.path() == "/"
            && u.query().is_none()
            && u.fragment().is_none(),
        "Proxmox endpoint must be an HTTPS origin without credentials, a path, query or fragment"
    );
    ensure!(
        u.host_str() != Some("0.0.0.0") && u.host_str() != Some("[::]"),
        "Use a reachable Proxmox hostname"
    );
    Ok(u)
}
fn client(p: &Policy) -> anyhow::Result<reqwest::Client> {
    ensure!(
        pbsgui_core::tls::ignored()
            || (p.sha256.len() == 64 && p.sha256.bytes().all(|b| b.is_ascii_hexdigit())),
        "Preview and accept the Proxmox certificate first"
    );
    let tls = pbs_client::session::pinned_tls_config(&p.sha256)?;
    Ok(reqwest::Client::builder()
        .use_preconfigured_tls((*tls).clone())
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()?)
}
async fn call(
    p: &Policy,
    method: reqwest::Method,
    path: &str,
    form: &[(&str, String)],
    ticket: Option<(&str, &str)>,
    reader: bool,
) -> anyhow::Result<Value> {
    let mut r = client(p)?.request(
        method.clone(),
        format!("{}/api2/json{path}", p.endpoint.trim_end_matches('/')),
    );
    if let Some((ticket, csrf)) = ticket {
        ensure!(
            !ticket.contains(['\r', '\n', ';']),
            "Invalid Proxmox ticket"
        );
        r = r.header(reqwest::header::COOKIE, format!("PVEAuthCookie={ticket}"));
        if method != reqwest::Method::GET {
            r = r.header("CSRFPreventionToken", csrf);
        }
    }
    if reader {
        let secret = crate::secrets::get(&p.secret_key)?
            .context("Proxmox group-reader credential unavailable; rejoin through setup")?;
        r = r.header(
            reqwest::header::AUTHORIZATION,
            format!("PVEAPIToken={}={secret}", p.reader),
        );
    }
    if method != reqwest::Method::GET {
        r = r.form(form);
    }
    let mut response = r
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("Proxmox VE is unreachable or its certificate changed"))?;
    ensure!(
        response.status().is_success(),
        "Proxmox VE rejected authentication or the requested operation (HTTP {})",
        response.status().as_u16()
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= 1024 * 1024,
            "Proxmox response exceeds 1 MiB"
        );
        bytes.extend_from_slice(&chunk);
    }
    let body: Value = serde_json::from_slice(&bytes).context("Invalid Proxmox response")?;
    body.get("data")
        .cloned()
        .context("Proxmox response is missing data")
}
pub async fn preview(origin: &str) -> anyhow::Result<Value> {
    let u = endpoint(origin)?;
    let host = u.host_str().unwrap().trim_matches(['[', ']']);
    let port = u.port_or_known_default().unwrap();
    let der = tokio::time::timeout(
        Duration::from_secs(15),
        pbs_client::session::preview_certificate(host, port),
    )
    .await??;
    let info = crate::sql::certificate::describe(host, port, &der)?;
    Ok(serde_json::to_value(info)?)
}
pub async fn ticket(
    p: &Policy,
    username: &str,
    password: &str,
    challenge: Option<&str>,
) -> anyhow::Result<Value> {
    ensure!(
        (1..=256).contains(&username.len())
            && username.contains('@')
            && !username.chars().any(char::is_control),
        "Use a Proxmox user@realm identity"
    );
    ensure!(
        !password.is_empty()
            && password.len() <= 16384
            && challenge.is_none_or(|v| v.len() <= 16384),
        "Invalid Proxmox credentials or MFA response"
    );
    let mut form = vec![
        ("username", username.to_owned()),
        ("password", password.to_owned()),
    ];
    if let Some(c) = challenge {
        form.push(("tfa-challenge", c.to_owned()));
    }
    let data = call(
        p,
        reqwest::Method::POST,
        "/access/ticket",
        &form,
        None,
        false,
    )
    .await?;
    let principal = data["username"]
        .as_str()
        .context("Proxmox did not return an authenticated identity")?;
    ensure!(
        (1..=256).contains(&principal.len())
            && principal.contains('@')
            && !principal.chars().any(char::is_control),
        "Proxmox returned an invalid identity"
    );
    ensure!(
        data["ticket"].as_str().is_some(),
        "Proxmox did not issue a ticket"
    );
    Ok(data)
}
pub fn needs_mfa(data: &Value) -> bool {
    data.get("NeedTFA")
        .is_some_and(|v| v == &json!(1) || v == &json!(true))
        || data["ticket"]
            .as_str()
            .is_some_and(|t| t.starts_with("PVE:!tfa!"))
}
pub async fn openid_start(p: &Policy, realm: &str, redirect_url: &str) -> anyhow::Result<Value> {
    endpoint(redirect_url)?;
    ensure!(
        realm.len() <= 64 && !realm.is_empty(),
        "Select a Proxmox OpenID realm"
    );
    let value = call(
        p,
        reqwest::Method::POST,
        "/access/openid/auth-url",
        &[
            ("realm", realm.into()),
            ("redirect-url", redirect_url.into()),
        ],
        None,
        false,
    )
    .await?;
    let u = url::Url::parse(
        value
            .as_str()
            .context("Proxmox did not return an OpenID URL")?,
    )?;
    ensure!(
        u.scheme() == "https" && u.username().is_empty() && u.password().is_none(),
        "Proxmox returned an unsafe OpenID URL"
    );
    let state = u
        .query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, v)| v.into_owned())
        .context("OpenID URL is missing state")?;
    ensure!(state.len() <= 1024, "OpenID state is too large");
    Ok(json!({"url":u.as_str(),"state":state}))
}
pub async fn openid_finish(
    p: &Policy,
    state: &str,
    code: &str,
    redirect_url: &str,
) -> anyhow::Result<Value> {
    endpoint(redirect_url)?;
    ensure!(
        !state.is_empty() && state.len() <= 1024 && !code.is_empty() && code.len() <= 4096,
        "Invalid OpenID response"
    );
    let result = call(
        p,
        reqwest::Method::POST,
        "/access/openid/login",
        &[
            ("state", state.into()),
            ("code", code.into()),
            ("redirect-url", redirect_url.into()),
        ],
        None,
        false,
    )
    .await?;
    ensure!(
        !needs_mfa(&result),
        "Complete Proxmox MFA before accessing PBSGui"
    );
    Ok(result)
}
pub async fn public() -> anyhow::Result<Value> {
    match load()? {
        None => Ok(json!({"enabled":false})),
        Some(p) => {
            let mut cache = REALMS.lock().await;
            if let Some(c) = cache.as_ref().filter(|c| {
                c.revision == p.revision && c.read_at.elapsed() < Duration::from_secs(60)
            }) {
                return Ok(
                    json!({"enabled":true,"endpoint":p.endpoint,"group":GROUP,"realms":c.realms}),
                );
            }
            let realms = tokio::time::timeout(
                Duration::from_secs(2),
                call(
                    &p,
                    reqwest::Method::GET,
                    "/access/domains",
                    &[],
                    None,
                    false,
                ),
            )
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_else(|| json!([]));
            *cache = Some(RealmCache {
                revision: p.revision.clone(),
                read_at: std::time::Instant::now(),
                realms: realms.clone(),
            });
            Ok(json!({"enabled":true,"endpoint":p.endpoint,"group":GROUP,"realms":realms}))
        }
    }
}
pub async fn members(p: &Policy) -> anyhow::Result<Vec<String>> {
    let groups = call(p, reqwest::Method::GET, "/access/groups", &[], None, true).await?;
    let group = groups
        .as_array()
        .context("Invalid Proxmox groups response")?
        .iter()
        .find(|v| v["groupid"] == GROUP)
        .context("PBS SQL Backup access group is unavailable")?;
    Ok(group["users"]
        .as_str()
        .unwrap_or_default()
        .split(',')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect())
}
pub async fn authorize(p: &Policy, username: &str) -> anyhow::Result<LocalUser> {
    ensure!(
        members(p).await?.iter().any(|u| u == username),
        "Membership in the Proxmox PBS-SQL-Backup group is required"
    );
    Ok(LocalUser {
        username: username.into(),
        role: p.roles.get(username).copied().unwrap_or(UserRole::ReadOnly),
        enabled: true,
        master: false,
        revision: 1,
    })
}
pub async fn join(
    origin: &str,
    sha256: &str,
    password: &str,
    challenge: Option<&str>,
) -> anyhow::Result<Value> {
    let _gate = WRITE_GATE.lock().await;
    let mut p = Policy {
        version: 1,
        endpoint: endpoint(origin)?.origin().ascii_serialization(),
        sha256: sha256.into(),
        reader: String::new(),
        secret_key: format!("proxmox-reader:{}", uuid::Uuid::new_v4()),
        revision: pbsgui_core::accounts::random_secret(),
        roles: BTreeMap::from([("root@pam".into(), UserRole::Admin)]),
    };
    let auth = ticket(&p, "root@pam", password, challenge).await?;
    ensure!(
        auth["username"].as_str() == Some("root@pam"),
        "Joining requires authentication as root@pam"
    );
    if needs_mfa(&auth) {
        return Ok(json!({"challenge":auth["ticket"],"mfa_required":true}));
    }
    let ticket = auth["ticket"].as_str().unwrap();
    let csrf = auth["CSRFPreventionToken"]
        .as_str()
        .context("Proxmox did not return a CSRF token")?;
    let root = Some((ticket, csrf));
    let groups = call(&p, reqwest::Method::GET, "/access/groups", &[], root, false).await?;
    if !groups
        .as_array()
        .context("Invalid groups response")?
        .iter()
        .any(|g| g["groupid"] == GROUP)
    {
        call(
            &p,
            reqwest::Method::POST,
            "/access/groups",
            &[
                ("groupid", GROUP.into()),
                ("comment", "PBS SQL Backup".into()),
            ],
            root,
            false,
        )
        .await?;
    }
    call(
        &p,
        reqwest::Method::PUT,
        "/access/users/root@pam",
        &[("groups", GROUP.into()), ("append", "1".into())],
        root,
        false,
    )
    .await?;
    let user = format!(
        "pbsgui-auth-{}@pve",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    );
    call(
        &p,
        reqwest::Method::POST,
        "/access/users",
        &[
            ("userid", user.clone()),
            ("enable", "1".into()),
            ("comment", "PBSGui access-group reader; no password".into()),
        ],
        root,
        false,
    )
    .await?;
    let result: anyhow::Result<()> = async {
        call(
            &p,
            reqwest::Method::PUT,
            "/access/acl",
            &[
                ("path", format!("/access/groups/{GROUP}")),
                ("users", user.clone()),
                ("roles", "PVEAuditor".into()),
                ("propagate", "0".into()),
            ],
            root,
            false,
        )
        .await?;
        let token = call(
            &p,
            reqwest::Method::POST,
            &format!("/access/users/{user}/token/pbsgui"),
            &[
                ("privsep", "0".into()),
                ("comment", "Read only PBSGui access group".into()),
            ],
            root,
            false,
        )
        .await?;
        p.reader = format!("{user}!pbsgui");
        let secret = token["value"]
            .as_str()
            .context("Proxmox did not return the reader token")?;
        crate::secrets::set(&p.secret_key, secret)?;
        ensure!(
            members(&p).await?.iter().any(|u| u == "root@pam"),
            "Cannot read the PBSGui access group with the scoped credential"
        );
        save(&p)?;
        Ok(())
    }
    .await;
    if let Err(e) = result {
        let _ = call(
            &p,
            reqwest::Method::DELETE,
            &format!("/access/users/{user}"),
            &[],
            root,
            false,
        )
        .await;
        let _ = crate::secrets::delete(&p.secret_key);
        return Err(e);
    }
    Ok(
        json!({"joined":true,"endpoint":p.endpoint,"group":GROUP,"reader":p.reader,"initial_admin":"root@pam"}),
    )
}
pub async fn settings() -> anyhow::Result<Value> {
    let p = load()?.context("Proxmox sign-in is not configured")?;
    let active=tokio::time::timeout(Duration::from_secs(2),members(&p)).await.unwrap_or_else(|_|Err(anyhow::anyhow!("Proxmox membership lookup timed out. Local administrators can repair certificate trust here.")));
    Ok(
        json!({"endpoint":p.endpoint,"sha256":p.sha256,"group":GROUP,"roles":p.roles,"members":active.as_ref().cloned().unwrap_or_default(),"membership_error":active.err().map(|e|e.to_string()),"reader":p.reader}),
    )
}
pub async fn trust(origin: &str, sha256: &str, confirmed: bool) -> anyhow::Result<()> {
    ensure!(
        confirmed,
        "Preview and confirm the Proxmox certificate first"
    );
    let _gate = WRITE_GATE.lock().await;
    let p = load()?.context("Proxmox sign-in is not configured")?;
    let p = accepted_policy(p, origin, sha256).await?;
    save(&p)?;
    *REALMS.lock().await = None;
    Ok(())
}
async fn accepted_policy(mut p: Policy, origin: &str, sha256: &str) -> anyhow::Result<Policy> {
    ensure!(
        endpoint(origin)?.origin() == endpoint(&p.endpoint)?.origin(),
        "Certificate updates must use the saved Proxmox endpoint; use Connect to change providers"
    );
    if !pbsgui_core::tls::ignored() || !sha256.is_empty() {
        p.sha256 = sha256.into();
    }
    client(&p)?;
    ensure!(
        pbsgui_core::tls::ignored()
            || preview(origin).await?["sha256"]
                .as_str()
                .is_some_and(|observed| observed.eq_ignore_ascii_case(sha256)),
        "The Proxmox certificate changed since preview; preview and accept it again"
    );
    p.revision = pbsgui_core::accounts::random_secret();
    Ok(p)
}
pub async fn set_role(username: &str, role: UserRole) -> anyhow::Result<()> {
    let _gate = WRITE_GATE.lock().await;
    let mut p = load()?.context("Proxmox sign-in is not configured")?;
    let active = members(&p).await?;
    ensure!(
        active.iter().any(|u| u == username),
        "Add this identity to PBS-SQL-Backup in Proxmox first"
    );
    ensure!(
        p.roles.len() < 256 || p.roles.contains_key(username),
        "Role mapping limit reached"
    );
    p.roles.insert(username.into(), role);
    ensure!(
        p.roles
            .iter()
            .any(|(name, r)| *r == UserRole::Admin && active.contains(name)),
        "At least one Admin mapping is required"
    );
    p.revision = pbsgui_core::accounts::random_secret();
    save(&p)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_non_origin_endpoints_and_accepts_pinned_https() {
        for u in [
            "http://pve:8006",
            "https://user:secret@pve:8006",
            "https://pve/path",
            "https://pve/?x=1",
            "https://pve/#x",
        ] {
            assert!(endpoint(u).is_err());
        }
        assert!(endpoint("https://pve.example:8006").is_ok());
    }
    #[test]
    fn incomplete_mfa_ticket_never_counts_as_success() {
        assert!(needs_mfa(&json!({"NeedTFA":1,"ticket":"challenge"})));
        assert!(needs_mfa(&json!({"ticket":"PVE:!tfa!data"})));
        assert!(!needs_mfa(&json!({"ticket":"PVE:root@pam:completed"})));
    }
}
#[cfg(test)]
#[path = "proxmox_auth_tests.rs"]
mod network_tests;
