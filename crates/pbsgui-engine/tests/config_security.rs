use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn foreground_engine_stops_when_configuration_cannot_be_secured() {
    let fixture = tempfile::tempdir().unwrap();
    std::fs::write(fixture.path().join("pbsgui"), b"not a directory").unwrap();
    let socket = format!("pbsgui-permissions-test-{}", uuid::Uuid::new_v4());
    let mut command = Command::new(env!("CARGO_BIN_EXE_pbsgui-engine"));
    command
        .args(["serve", "--socket", &socket])
        .env("RUST_LOG", "error")
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    command.env("ProgramData", fixture.path());
    #[cfg(not(windows))]
    command.env("XDG_CONFIG_HOME", fixture.path());
    let mut child = command.spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let exited = loop {
        if child.try_wait().unwrap().is_some() {
            break true;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            break false;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let result = child.wait_with_output().unwrap();
    assert!(
        exited,
        "engine continued running with unverified configuration"
    );
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr)
            .contains("could not secure configuration directory"),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        std::fs::read(fixture.path().join("pbsgui")).unwrap(),
        b"not a directory"
    );
}
