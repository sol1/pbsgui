use super::*;
use serde_json::json;

fn connection(host: &str, port: u16) -> PbsSetup {
    PbsSetup {
        host: host.into(),
        port,
        username: "backup".into(),
        realm: "pbs".into(),
        token_name: "pbsgui".into(),
    }
}

#[test]
fn repository_parts_roundtrip_ipv6_and_nested_namespaces_without_manual_syntax() {
    let setup = connection("::1", 8007);
    let repo = repository(&setup, "store", Some("team/project")).unwrap();
    assert_eq!(
        repo.to_string(),
        "backup@pbs!pbsgui@[::1]:8007:store/team/project"
    );
    let Reply::PbsRepositoryParts {
        connection,
        datastore,
        namespace,
    } = parse(&repo.to_string()).unwrap()
    else {
        panic!("wrong parts reply")
    };
    assert_eq!(connection, setup);
    assert_eq!(datastore, "store");
    assert_eq!(namespace.as_deref(), Some("team/project"));
    assert!(parse("legacy-local-store").is_err());
    for host in [
        "https://host/path",
        "host\r\nInjected: true",
        "host@other",
        "",
    ] {
        assert!(repository(&self::connection(host, 8007), "store", None).is_err());
    }
    assert!(repository(&self::connection("localhost", 0), "store", None).is_err());
    for namespace in [
        "../other",
        "team//project",
        "team/../project",
        "team\\project",
    ] {
        assert!(repository(&setup, "store", Some(namespace)).is_err());
    }
}

#[tokio::test]
async fn certificate_preview_sends_no_http_or_credentials_then_pinned_discovery_lists_destinations()
{
    let server = crate::test_tls::Pbs::start(|request| {
        if request.starts_with("GET /api2/json/admin/datastore HTTP") {
            (200, json!({"data":[{"store":"store"},{"store":"archive"}]}))
        } else {
            (200, json!({"data":[{"ns":"team/project"}]}))
        }
    })
    .await;
    let preview = preview("127.0.0.1", server.address.port()).await.unwrap();
    assert_eq!(preview.sha256, server.fingerprint());
    assert!(preview.not_after.contains("2020"));
    tokio::task::yield_now().await;
    assert!(
        server.requests.lock().unwrap().is_empty(),
        "preview must not send HTTP or token credentials"
    );
    let reply = browse(
        connection("127.0.0.1", server.address.port()),
        preview.sha256,
        Some("fixture-secret-not-real".into()),
        None,
        None,
    )
    .await
    .unwrap();
    let Reply::PbsBrowse {
        datastores,
        namespaces,
        selected_datastore,
        warnings,
    } = &reply
    else {
        panic!("wrong reply")
    };
    assert_eq!(datastores, &["archive", "store"]);
    assert_eq!(namespaces, &["team/project"]);
    assert_eq!(selected_datastore.as_deref(), Some("archive"));
    assert!(warnings.is_empty());
    let requests = server.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|request| request
        .contains("Authorization: PBSAPIToken=backup@pbs!pbsgui:fixture-secret-not-real\r\n")));
    assert!(requests[1]
        .starts_with("GET /api2/json/admin/datastore/archive/namespace?max-depth=7 HTTP"));
    assert!(!serde_json::to_string(&reply)
        .unwrap()
        .contains("fixture-secret-not-real"));
}

#[tokio::test]
async fn wrong_pin_and_header_injection_are_rejected_before_credentials_leave_the_client() {
    let server = crate::test_tls::Pbs::start(|_| (200, json!({"data":[]}))).await;
    let error = browse(
        connection("127.0.0.1", server.address.port()),
        "0".repeat(64),
        Some("fixture-secret".into()),
        None,
        None,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("fingerprint"));
    assert!(server.requests.lock().unwrap().is_empty());
    let api = ApiClient {
        host: "127.0.0.1".into(),
        port: server.address.port(),
        auth_id: "u@pbs!t\r\nInjected: yes".into(),
        secret: "fixture-secret".into(),
        fingerprint: server.fingerprint(),
    };
    assert!(api
        .list_datastores()
        .await
        .unwrap_err()
        .to_string()
        .contains("control characters"));
    assert!(server.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn remote_errors_cannot_echo_secrets_and_namespace_discovery_has_manual_fallback() {
    let server = crate::test_tls::Pbs::start(|request| {
        if request.starts_with("GET /api2/json/admin/datastore HTTP") {
            (200, json!({"data":[{"store":"store"}]}))
        } else {
            (403, json!({"error":"fixture-secret-not-real is forbidden"}))
        }
    })
    .await;
    let reply = browse(
        connection("127.0.0.1", server.address.port()),
        server.fingerprint(),
        Some("fixture-secret-not-real".into()),
        None,
        None,
    )
    .await
    .unwrap();
    let Reply::PbsBrowse {
        warnings,
        namespaces,
        ..
    } = &reply
    else {
        panic!("wrong reply")
    };
    assert!(namespaces.is_empty());
    assert!(warnings[0].contains("manually"));
    assert!(!serde_json::to_string(&reply)
        .unwrap()
        .contains("fixture-secret-not-real"));
    let server =
        crate::test_tls::Pbs::start(|_| (401, json!({"error":"fixture-secret-not-real rejected"})))
            .await;
    let error = browse(
        connection("127.0.0.1", server.address.port()),
        server.fingerprint(),
        Some("fixture-secret-not-real".into()),
        None,
        None,
    )
    .await
    .unwrap_err();
    assert!(!format!("{error:#}").contains("fixture-secret-not-real"));
}
