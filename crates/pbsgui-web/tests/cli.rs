mod support;
use std::process::{Command, Stdio};

fn cli(path: &std::path::Path) -> Command {
    let password = support::config_account(path);
    let mut command = Command::new(env!("CARGO_BIN_EXE_pbsgui-config"));
    command
        .arg("--username")
        .arg("fixture-admin")
        .arg("--password-file")
        .arg(password)
        .arg("--config")
        .arg(path);
    command
}

#[test]
fn console_initializes_rotates_and_rejects_invalid_updates_without_overwriting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("web.json");
    let first = cli(&path).arg("reset-key").output().unwrap();
    assert!(first.status.success());
    let before = std::fs::read_to_string(&path).unwrap();
    let config = pbsgui_web::config::Config::load(&path).unwrap();
    let shown = cli(&path).arg("show").output().unwrap();
    let shown = String::from_utf8(shown.stdout).unwrap();
    assert!(shown.contains("0.0.0.0:8079"));
    assert!(shown.contains("Enforce TLS: false"));
    assert!(shown.contains(&format!("Deployment: {}", pbsgui_web::deployment_version())));
    assert!(!shown.contains(&config.access_key_hash));
    assert!(!shown.contains("Administrator access key (shown once)"));
    let invalid = cli(&path)
        .args(["set", "--listen", "0.0.0.0:0"])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    let rotated = cli(&path).arg("reset-key").output().unwrap();
    assert!(rotated.status.success());
    assert_ne!(
        pbsgui_web::config::Config::load(&path)
            .unwrap()
            .access_key_hash,
        config.access_key_hash
    );
    let service = cli(&path).args(["service", "install"]).output().unwrap();
    assert!(!service.status.success());
    assert!(String::from_utf8_lossy(&service.stderr).contains("omit --config"));
}

#[test]
fn console_shows_deployment_at_entry_and_prints_the_saved_ports_manual_command() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("web.json");
    assert!(cli(&path)
        .arg("reset-key")
        .output()
        .unwrap()
        .status
        .success());
    assert!(cli(&path)
        .args(["set", "--listen", "0.0.0.0:8585"])
        .output()
        .unwrap()
        .status
        .success());
    let output = cli(&path)
        .args(["firewall", "--show-command"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let printed = String::from_utf8(output.stdout).unwrap();
    assert!(printed.contains("New-NetFirewallRule -DisplayName 'PBSGui web 8585' -Direction Inbound -Protocol TCP -LocalPort 8585 -Action Allow"));
    assert!(printed.contains("elevated PowerShell"));
    let mut child = cli(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"1\n16\n0\n")
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success());
    let printed = String::from_utf8(result.stdout).unwrap();
    assert!(
        printed
            .matches(&format!("Deployment: {}", pbsgui_web::deployment_version()))
            .count()
            >= 2
    );
    assert!(printed.contains("16 Show configured-port firewall command"));
    assert!(printed.contains("-LocalPort 8585 -Action Allow"));
}

#[test]
fn console_menu_can_disable_a_listener_without_the_web_host_running() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("web.json");
    assert!(cli(&path)
        .arg("reset-key")
        .output()
        .unwrap()
        .status
        .success());
    let mut child = cli(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child.stdin.take().unwrap().write_all(b"4\n0\n").unwrap();
    assert!(child.wait_with_output().unwrap().status.success());
    assert!(!pbsgui_web::config::Config::load(&path).unwrap().enabled);
    let serve = Command::new(env!("CARGO_BIN_EXE_pbsgui-web"))
        .arg("--config")
        .arg(&path)
        .arg("serve")
        .output()
        .unwrap();
    assert!(!serve.status.success());
    assert!(String::from_utf8_lossy(&serve.stderr).contains("disabled"));
}
