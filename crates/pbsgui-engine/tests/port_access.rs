use std::process::{Command, Stdio};

#[test]
fn printed_and_redirected_commands_are_safe_to_save_and_do_not_require_elevation() {
    for flags in [vec!["--show-command"], vec![]] {
        let isolated = tempfile::tempdir().unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_pbsgui-engine"))
            .args(["port-access", "--port", "8097"])
            .args(flags)
            .env("PBSGUI_WORKER_LIMIT", "2")
            .env("ProgramData", isolated.path())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.starts_with("# Run in PowerShell as Administrator."));
        assert!(text.contains("-LocalPort 8097"));
        assert!(text.contains("-Profile Domain,Private"));
        assert!(text.contains("belongs to another administrator"));
        assert_eq!(
            std::fs::read_dir(isolated.path()).unwrap().count(),
            0,
            "printing a rule created machine configuration"
        );
    }
}

#[cfg(not(windows))]
#[test]
fn unsupported_automatic_setup_fails_and_prints_the_manual_command() {
    let output = Command::new(env!("CARGO_BIN_EXE_pbsgui-engine"))
        .args(["port-access", "--port", "8097", "--try-enable"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Windows only"));
    assert!(String::from_utf8_lossy(&output.stdout).contains("New-NetFirewallRule"));
}
