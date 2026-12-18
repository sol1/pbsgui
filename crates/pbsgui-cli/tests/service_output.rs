use clap::Parser;
use pbsgui_cli::{args::Cli, client::output};
use pbsgui_ipc::Reply;
#[test]
fn enrollment_credentials_require_explicit_reveal_for_terminal_and_json_output() {
    let reply = Reply::BackupServiceManagement {
        view: serde_json::json!({"enrollment":{"token":"fixture-private-service-token","agent_name":"db01"}}),
    };
    for json in [false, true] {
        let mut hidden = Vec::new();
        output(&reply, json, false, &mut hidden).unwrap();
        let hidden = String::from_utf8(hidden).unwrap();
        assert!(!hidden.contains("fixture-private-service-token"));
        assert!(hidden.contains("<redacted>"));
    }
    let mut revealed = Vec::new();
    output(&reply, true, true, &mut revealed).unwrap();
    assert!(String::from_utf8(revealed)
        .unwrap()
        .contains("fixture-private-service-token"));
}
#[test]
fn documented_service_commands_parse_without_opening_a_connection() {
    for args in [
        vec!["services", "list"],
        vec!["services", "show", "db01"],
        vec![
            "services",
            "configure",
            "db01",
            "--writer",
            "DOMAIN\\sqlsvc",
        ],
        vec![
            "--reveal",
            "services",
            "enroll",
            "db01",
            "--controller",
            "manager:8317",
        ],
    ] {
        assert!(Cli::try_parse_from(std::iter::once("pbsgui-cli").chain(args)).is_ok());
    }
}
