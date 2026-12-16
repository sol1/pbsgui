mod support;
use pbsgui_web::{config::Config, tls};
use std::{
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    time::{Duration, Instant},
};

fn cli(path: &Path, args: &[&str]) -> Output {
    let password = support::config_account(path);
    Command::new(env!("CARGO_BIN_EXE_pbsgui-config"))
        .args(["--username", "fixture-admin", "--password-file"])
        .arg(password)
        .arg("--config")
        .arg(path)
        .args(args)
        .output()
        .unwrap()
}
fn success(output: Output) -> Output {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}
fn fixture(dir: &Path) -> (PathBuf, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let path = dir.join("web.json");
    success(cli(&path, &["reset-key"]));
    success(cli(
        &path,
        &[
            "set",
            "--listen",
            &format!("127.0.0.1:{port}"),
            "--engine-socket",
            &format!("intentionally-missing-{port}"),
        ],
    ));
    (path, port)
}
struct Host(Child);
impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn start(path: &Path, port: u16) -> Host {
    let mut host = Host(
        Command::new(env!("CARGO_BIN_EXE_pbsgui-web"))
            .arg("--config")
            .arg(path)
            .arg("serve")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = host.0.try_wait().unwrap() {
            use std::io::Read;
            let mut error = String::new();
            host.0
                .stderr
                .take()
                .unwrap()
                .read_to_string(&mut error)
                .unwrap();
            panic!("web host exited {status}: {error}");
        }
        if std::net::TcpStream::connect_timeout(
            &format!("127.0.0.1:{port}").parse().unwrap(),
            Duration::from_millis(50),
        )
        .is_ok()
        {
            return host;
        }
        assert!(Instant::now() < deadline, "web listener startup timed out");
        std::thread::sleep(Duration::from_millis(20));
    }
}
fn report(path: &Path, args: &[&str]) -> (bool, serde_json::Value) {
    let output = cli(path, args);
    let value = serde_json::from_slice(&output.stdout).unwrap_or_else(|_| {
        panic!(
            "no JSON report: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    (output.status.success(), value)
}

#[test]
fn configuration_separates_tls_enforcement_and_certificate_installation() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = fixture(dir.path());
    let config = Config::load(&path).unwrap();
    assert!(!config.enforce_tls && !config.restrict_public_url);
    success(cli(
        &path,
        &[
            "set",
            "--listen",
            "0.0.0.0:8079",
            "--public-url",
            "optional hint",
            "--enforce-tls",
            "true",
        ],
    ));
    let config = Config::load(&path).unwrap();
    assert!(config.enforce_tls);
    assert!(config.certificate.is_none());
    assert!(
        !tls::machine_paths(&path).unwrap().0.exists(),
        "setting TLS must not install a certificate"
    );
    success(cli(&path, &["set", "--enforce-tls", "false"]));
    assert!(!Config::load(&path).unwrap().enforce_tls);
}

#[test]
fn diagnostics_distinguish_closed_available_occupied_and_live_web_ports() {
    let dir = tempfile::tempdir().unwrap();
    let (path, port) = fixture(dir.path());
    success(cli(&path, &["test", "--preflight", "--json"]));
    let (passed, closed) = report(&path, &["test", "--json", "--timeout-seconds", "1"]);
    assert!(
        !passed
            && closed["checks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["name"] == "TCP port open" && c["passed"] == false)
    );
    let occupied = TcpListener::bind(("127.0.0.1", port)).unwrap();
    assert!(!cli(&path, &["test", "--preflight"]).status.success());
    let (passed, foreign) = report(&path, &["test", "--json", "--timeout-seconds", "1"]);
    assert!(!passed);
    assert!(foreign["checks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["name"] == "TCP port open" && c["passed"] == true));
    assert!(foreign["checks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["name"] == "web transport" && c["passed"] == false));
    drop(occupied);
    let host = start(&path, port);
    success(cli(&path, &["test", "--host", "127.0.0.1", "--json"]));
    assert!(!cli(&path, &["test", "--preflight"]).status.success());
    assert!(!cli(&path, &["test", "--require-engine"]).status.success());
    drop(host);
    success(cli(&path, &["test", "--preflight"]));
}

#[test]
fn diagnostics_check_the_requested_socket_even_with_a_nonresolving_restricted_hostname() {
    let dir = tempfile::tempdir().unwrap();
    let (path, port) = fixture(dir.path());
    success(cli(
        &path,
        &[
            "set",
            "--public-url",
            &format!("http://configured-only.invalid:{port}"),
            "--restrict-public-url",
            "true",
        ],
    ));
    let _host = start(&path, port);
    success(cli(&path, &["test", "--host", "127.0.0.1"]));
}

#[test]
fn automatic_machine_tls_survives_restart_and_checks_the_actual_transport() {
    let dir = tempfile::tempdir().unwrap();
    let (path, port) = fixture(dir.path());
    success(cli(&path, &["set", "--enforce-tls", "true"]));
    success(cli(&path, &["test", "--preflight"]));
    let host = start(&path, port);
    success(cli(&path, &["test", "--json"]));
    let (cert, key) = tls::machine_paths(&path).unwrap();
    let first = std::fs::read(&cert).unwrap();
    assert!(key.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&key).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    success(cli(&path, &["set", "--enforce-tls", "false"]));
    assert!(
        !cli(&path, &["test", "--timeout-seconds", "1"])
            .status
            .success(),
        "an open TLS port must not be misreported as working HTTP"
    );
    drop(host);
    let http = start(&path, port);
    success(cli(&path, &["test"]));
    drop(http);
    success(cli(&path, &["set", "--enforce-tls", "true"]));
    let _host = start(&path, port);
    success(cli(&path, &["test"]));
    assert_eq!(first, std::fs::read(cert).unwrap());
}

#[test]
fn certificate_import_is_validated_copied_and_does_not_enable_tls() {
    let dir = tempfile::tempdir().unwrap();
    let (path, port) = fixture(dir.path());
    let cert = dir.path().join("supplied.pem");
    let key = dir.path().join("supplied-key.pem");
    let identity =
        rcgen::generate_simple_self_signed(vec!["unrelated-host.example".into()]).unwrap();
    std::fs::write(&cert, identity.cert.pem()).unwrap();
    std::fs::write(&key, identity.key_pair.serialize_pem()).unwrap();
    success(cli(
        &path,
        &[
            "certificate",
            "install",
            "--certificate",
            cert.to_str().unwrap(),
            "--private-key",
            key.to_str().unwrap(),
        ],
    ));
    let saved = std::fs::read(&path).unwrap();
    assert!(!Config::load(&path).unwrap().enforce_tls);
    let bad = rcgen::generate_simple_self_signed(vec!["wrong.example".into()]).unwrap();
    std::fs::write(&key, bad.key_pair.serialize_pem()).unwrap();
    assert!(!cli(
        &path,
        &[
            "certificate",
            "install",
            "--certificate",
            cert.to_str().unwrap(),
            "--private-key",
            key.to_str().unwrap()
        ]
    )
    .status
    .success());
    assert_eq!(std::fs::read(&path).unwrap(), saved);
    std::fs::remove_file(cert).unwrap();
    std::fs::remove_file(key).unwrap();
    let http = start(&path, port);
    success(cli(&path, &["test"]));
    drop(http);
    success(cli(&path, &["set", "--enforce-tls", "true"]));
    let host = start(&path, port);
    success(cli(&path, &["test"])); // Pinned local identity does not need CA trust or matching public URL.
    let replacement_cert = dir.path().join("replacement.pem");
    let replacement_key = dir.path().join("replacement-key.pem");
    std::fs::write(&replacement_cert, bad.cert.pem()).unwrap();
    std::fs::write(&replacement_key, bad.key_pair.serialize_pem()).unwrap();
    success(cli(
        &path,
        &[
            "certificate",
            "install",
            "--certificate",
            replacement_cert.to_str().unwrap(),
            "--private-key",
            replacement_key.to_str().unwrap(),
        ],
    ));
    let (passed, changed) = report(&path, &["test", "--json"]);
    assert!(
        !passed
            && changed["checks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["name"] == "web transport" && c["passed"] == false),
        "a valid but different certificate must fail the live pin check"
    );
    success(cli(&path, &["certificate", "machine"]));
    assert!(
        !cli(&path, &["test"]).status.success(),
        "changed selected identity must not trust the still-running old certificate"
    );
    drop(host);
    let _machine = start(&path, port);
    success(cli(&path, &["test"]));
}

#[test]
fn tls_listener_redirects_plain_http_without_serving_app_or_authentication() {
    use std::io::{Read, Write};
    let dir = tempfile::tempdir().unwrap();
    let (path, port) = fixture(dir.path());
    success(cli(&path, &["set", "--enforce-tls", "true"]));
    let host = start(&path, port);
    for (method, path) in [("GET", "/?tab=settings"), ("POST", "/api/session")] {
        let mut socket = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        write!(socket,"{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        let mut reply = String::new();
        socket.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 307"), "{reply}");
        assert!(
            reply
                .to_ascii_lowercase()
                .contains(&format!("location: https://127.0.0.1:{port}{path}")),
            "{reply}"
        );
        assert!(!reply.to_ascii_lowercase().contains("set-cookie:"));
        assert!(!reply.contains("<!DOCTYPE") && !reply.contains("engine_token"));
    }
    success(cli(&path, &["test"])); // HTTPS still works on this same port.
    drop(host);
    success(cli(&path, &["set", "--enforce-tls", "false"]));
    let _host = start(&path, port);
    let mut socket = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    write!(
        socket,
        "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut reply = String::new();
    socket.read_to_string(&mut reply).unwrap();
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
    assert!(!reply.to_ascii_lowercase().contains("location: https://"));
}
