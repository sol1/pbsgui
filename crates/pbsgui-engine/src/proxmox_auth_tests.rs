use super::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn pinned_proxmox_login_preserves_mfa_and_enforces_live_group_membership() {
    let dir = tempfile::tempdir().unwrap();
    let tls = crate::relay::tls::server_tls(dir.path()).unwrap();
    let fingerprint = tls.fingerprint.replace(':', "");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let members = Arc::new(Mutex::new(vec!["operator@pam".to_string()]));
    let requests = Arc::new(AtomicUsize::new(0));
    let task = tokio::spawn({
        let members = members.clone();
        let requests = requests.clone();
        async move {
            loop {
                let (tcp, _) = listener.accept().await.unwrap();
                let acceptor = tls.acceptor.clone();
                let members = members.clone();
                let requests = requests.clone();
                tokio::spawn(async move {
                    let Ok(mut stream) = acceptor.accept(tcp).await else {
                        return;
                    };
                    let mut header = Vec::new();
                    let mut byte = [0];
                    while !header.ends_with(b"\r\n\r\n") {
                        if header.len() > 16384 || stream.read_exact(&mut byte).await.is_err() {
                            return;
                        }
                        header.push(byte[0]);
                    }
                    let header = String::from_utf8(header).unwrap();
                    let length = header
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|v| v.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    assert!(length < 32768);
                    let mut body = vec![0; length];
                    stream.read_exact(&mut body).await.unwrap();
                    requests.fetch_add(1, Ordering::SeqCst);
                    let fields: BTreeMap<_, _> =
                        url::form_urlencoded::parse(&body).into_owned().collect();
                    let (status, data) = if header.starts_with("POST /api2/json/access/ticket ") {
                        let supplied = fields.get("username").unwrap();
                        let username = if supplied.eq_ignore_ascii_case("operator@pam") {
                            "operator@pam"
                        } else {
                            supplied.as_str()
                        };
                        match fields.get("password").map(String::as_str) {
                            Some("fixture-password") => (
                                200,
                                json!({"username":username,"ticket":"PVE:!tfa!challenge","NeedTFA":1}),
                            ),
                            Some("totp:123456")
                                if fields.get("tfa-challenge").map(String::as_str)
                                    == Some("PVE:!tfa!challenge") =>
                            {
                                (
                                    200,
                                    json!({"username":username,"ticket":"PVE:operator@pam:full-ticket","CSRFPreventionToken":"csrf"}),
                                )
                            }
                            _ => (401, Value::Null),
                        }
                    } else if header.starts_with("POST /api2/json/access/openid/auth-url ") {
                        assert_eq!(
                            fields.get("redirect-url").map(String::as_str),
                            Some("https://app.example:8079")
                        );
                        (
                            200,
                            json!("https://idp.example/authorize?state=fixture-signed-state"),
                        )
                    } else if header.starts_with("POST /api2/json/access/openid/login ") {
                        if fields.get("state").map(String::as_str) == Some("fixture-signed-state")
                            && fields.get("code").map(String::as_str) == Some("fixture-code")
                        {
                            (
                                200,
                                json!({"username":"operator@pam","ticket":"PVE:operator@pam:full-ticket"}),
                            )
                        } else {
                            (401, Value::Null)
                        }
                    } else if header.starts_with("GET /api2/json/access/groups ") {
                        assert!(header.to_ascii_lowercase().contains(
                            "authorization: pveapitoken=reader@pve!token=reader-fixture-secret"
                        ));
                        (
                            200,
                            json!([{"groupid":GROUP,"users":members.lock().unwrap().join(",")}]),
                        )
                    } else {
                        (404, Value::Null)
                    };
                    let body = serde_json::to_string(&json!({"data":data})).unwrap();
                    let response=format!("HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        }
    });
    let key = format!("proxmox-reader-test:{}", uuid::Uuid::new_v4());
    crate::secrets::set(&key, "reader-fixture-secret").unwrap();
    let p = Policy {
        version: 1,
        endpoint: format!("https://{address}"),
        sha256: fingerprint,
        reader: "reader@pve!token".into(),
        secret_key: key.clone(),
        revision: "revision".into(),
        roles: BTreeMap::new(),
    };
    let policy_file = dir.path().join("proxmox-auth.json");
    save_path(&policy_file, &p).unwrap();
    let p = load_path(&policy_file).unwrap().unwrap();
    assert_eq!(p.sha256, tls.fingerprint.replace(':', ""));
    assert!(
        accepted_policy(p.clone(), "https://other.example:8006", &p.sha256)
            .await
            .is_err()
    );
    assert!(accepted_policy(p.clone(), &p.endpoint, &"0".repeat(64))
        .await
        .is_err());
    let updated = accepted_policy(p.clone(), &p.endpoint, &p.sha256)
        .await
        .unwrap();
    assert_eq!(updated.reader, p.reader);
    assert_eq!(updated.secret_key, p.secret_key);
    assert_eq!(updated.roles, p.roles);
    assert_ne!(updated.revision, p.revision);
    save_path(&policy_file, &updated).unwrap();
    let p = load_path(&policy_file).unwrap().unwrap();
    let challenge = ticket(&p, "operator@pam", "fixture-password", None)
        .await
        .unwrap();
    assert!(needs_mfa(&challenge));
    let canonical = ticket(&p, "OPERATOR@pam", "fixture-password", None)
        .await
        .unwrap();
    assert_eq!(canonical["username"], "operator@pam");
    assert!(ticket(&p, "operator@pam", "totp:123456", None)
        .await
        .is_err());
    let completed = ticket(
        &p,
        "operator@pam",
        "totp:123456",
        Some(challenge["ticket"].as_str().unwrap()),
    )
    .await
    .unwrap();
    assert!(!needs_mfa(&completed));
    let flow = openid_start(&p, "oidc", "https://app.example:8079")
        .await
        .unwrap();
    assert_eq!(flow["state"], "fixture-signed-state");
    assert!(openid_finish(
        &p,
        "wrong-state",
        "fixture-code",
        "https://app.example:8079"
    )
    .await
    .is_err());
    assert_eq!(
        openid_finish(
            &p,
            "fixture-signed-state",
            "fixture-code",
            "https://app.example:8079"
        )
        .await
        .unwrap()["username"],
        "operator@pam"
    );
    assert_eq!(
        authorize(&p, "operator@pam").await.unwrap().role,
        UserRole::ReadOnly
    );
    assert!(authorize(&p, "outsider@pam").await.is_err());
    members.lock().unwrap().clear();
    assert!(authorize(&p, "operator@pam").await.is_err());
    let before = requests.load(Ordering::SeqCst);
    let wrong = Policy {
        sha256: "0".repeat(64),
        ..p
    };
    assert!(ticket(&wrong, "operator@pam", "fixture-password", None)
        .await
        .is_err());
    assert_eq!(
        requests.load(Ordering::SeqCst),
        before,
        "Credentials reached a peer with the wrong certificate"
    );
    crate::secrets::delete(&key).unwrap();
    task.abort();
}
