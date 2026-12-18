pub mod config;
pub mod diagnostics;
pub mod firewall;
mod redirect;
pub mod server;
#[cfg(windows)]
mod service;
mod settings;
pub mod tls;

use anyhow::Context;
use clap::{Parser, Subcommand};
use config::Config;
/// The deployed executable's build, independent of numeric installer metadata.
pub fn deployment_version() -> &'static str {
    option_env!("PBSGUI_BUILD").unwrap_or(concat!("development (", env!("CARGO_PKG_VERSION"), ")"))
}
use std::{
    io::{self, Write},
    path::PathBuf,
};

#[derive(Parser)]
#[command(
    version = deployment_version(),
    about = "PBSGui headless web interface and console configuration"
)]
struct Cli {
    #[arg(long, global = true)]
    username: Option<String>,
    #[arg(long, global = true)]
    password_file: Option<PathBuf>,
    /// Configuration file. Windows services always use the machine default.
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Generate a single-use local admin token, valid for ten minutes. Run elevated.
    AdminToken,
    /// Create or reset a permanent local administrator. Requires local Windows administration.
    LocalAdmin,
    /// Validate local service configuration without opening application data or changing services.
    CheckConfig,
    /// Print the initial master-setup key locally; unavailable after claiming.
    BootstrapKey,
    /// Show the configured port's PowerShell rule, or explicitly try enabling it.
    Firewall {
        #[arg(long, conflicts_with = "show_command")]
        try_enable: bool,
        #[arg(long)]
        show_command: bool,
    },
    /// Run the web interface in the foreground.
    Serve,
    /// Interactive console to configure and manage the web interface.
    Configure,
    /// Show listener settings (never the access key hash).
    Show,
    /// Generate a new administrator access key. Restart to revoke sessions.
    ResetKey,
    /// Set listener options without an interactive console. Restart to apply.
    Set {
        #[arg(long)]
        listen: Option<std::net::SocketAddr>,
        #[arg(long)]
        public_url: Option<String>,
        #[arg(long)]
        enforce_tls: Option<bool>,
        #[arg(long)]
        restrict_public_url: Option<bool>,
        #[arg(long)]
        certificate: Option<PathBuf>,
        #[arg(long)]
        private_key: Option<PathBuf>,
        #[arg(long)]
        session_minutes: Option<u64>,
        #[arg(long)]
        engine_socket: Option<String>,
        #[arg(long)]
        enabled: Option<bool>,
        #[arg(long, conflicts_with_all = ["certificate", "private_key"])]
        clear_tls: bool,
    },
    /// Install a replacement certificate separately from listener configuration.
    Certificate {
        #[command(subcommand)]
        action: CertificateAction,
    },
    /// Diagnose the configured port, web transport and engine readiness.
    Test {
        #[arg(long)]
        host: Option<String>,
        #[arg(long, conflicts_with_all = ["host", "require_engine"])]
        preflight: bool,
        #[arg(long)]
        require_engine: bool,
        #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u64).range(1..=60))]
        timeout_seconds: u64,
        #[arg(long)]
        json: bool,
    },
    /// Install, remove, start, stop, restart or inspect the Windows web service.
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },
}

#[derive(Subcommand)]
enum CertificateAction {
    /// Validate and copy a PEM pair into protected machine configuration storage.
    Install {
        #[arg(long)]
        certificate: PathBuf,
        #[arg(long)]
        private_key: PathBuf,
    },
    /// Use the automatic self-signed machine identity on the next TLS startup.
    Machine,
    /// Show the selected certificate path and public fingerprint.
    Show,
}

#[derive(Subcommand, Clone, Copy)]
pub enum ServiceAction {
    Install,
    Uninstall,
    Start,
    Stop,
    Restart,
    Status,
    Run,
}

pub async fn cli(config_console: bool) -> anyhow::Result<()> {
    pbsgui_core::console::prepare()?;
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("PBSGUI_LOG")
                .unwrap_or_else(|_| "info".into()),
        )
        .init();
    let args = Cli::parse();
    let custom_config = args.config.is_some();
    let path = args.config.unwrap_or_else(config::default_path);
    if !custom_config {
        pbsgui_core::config::ensure_dirs()?;
    }
    let command = args.command.unwrap_or(if config_console {
        Command::Configure
    } else {
        Command::Serve
    });
    if matches!(&command, Command::AdminToken) {
        println!(
            "Local admin token (one use, expires in 10 minutes):\n{}",
            pbsgui_core::recovery::Recovery::generate_local()?
        );
        return Ok(());
    }
    if matches!(&command, Command::Configure) {
        eprintln!("Deployment: {}", deployment_version());
    }
    let accounts = pbsgui_core::accounts::Store::at(path.with_file_name("users.json"));
    if matches!(&command, Command::LocalAdmin) {
        pbsgui_core::recovery::require_os_admin()?;
        let name = args.username.as_deref().unwrap_or("admin");
        let password = if let Some(file) = args.password_file.as_ref() {
            let bytes = std::fs::read(file)?;
            anyhow::ensure!(bytes.len() <= 1024, "Password file too large");
            String::from_utf8(bytes)?
                .trim_end_matches(['\r', '\n'])
                .to_owned()
        } else {
            let password = rpassword::prompt_password(
                "New permanent local administrator password (12+ characters): ",
            )?;
            anyhow::ensure!(
                password == rpassword::prompt_password("Confirm local administrator password: ")?,
                "Passwords do not match"
            );
            password
        };
        if accounts.initialized()? {
            accounts.save(
                name,
                pbsgui_core::accounts::Role::Admin,
                true,
                Some(&password),
            )?;
        } else {
            accounts.bootstrap(&accounts.setup_key()?, name, &password)?;
        }
        println!("Local administrator {name} saved. This account remains available when Proxmox or its certificate is unavailable.");
        return Ok(());
    }
    let machine_action = matches!(
        &command,
        Command::Serve | Command::Service { .. } | Command::CheckConfig
    );
    let bootstrap_action = matches!(&command, Command::BootstrapKey)
        || (!accounts.initialized()?
            && matches!(&command, Command::ResetKey | Command::Service { .. }));
    if !machine_action && !bootstrap_action {
        let user = config_sign_in(&accounts, args.username, args.password_file).await?;
        let admin_action = matches!(&command, Command::ResetKey | Command::Service { .. });
        let view_action = matches!(
            &command,
            Command::Show
                | Command::Certificate {
                    action: CertificateAction::Show
                }
                | Command::Firewall {
                    try_enable: false,
                    ..
                }
                | Command::Service {
                    action: ServiceAction::Status
                }
        );
        anyhow::ensure!(
            view_action
                || if admin_action {
                    user.role == pbsgui_core::accounts::Role::Admin
                } else {
                    user.role.can_configure()
                },
            "Config or Admin role required; service and access-key changes require Admin"
        );
        eprintln!("Signed in: {} ({:?})", user.username, user.role);
    }
    match command {
        Command::AdminToken | Command::LocalAdmin => unreachable!(),
        Command::CheckConfig => {
            Config::load(&path)?.validate()?;
            println!("Local service configuration is valid.");
            Ok(())
        }
        Command::BootstrapKey => {
            println!("Initial access key: {}", accounts.setup_key()?);
            println!("Enter this key to create the master administrator. It does not grant application access by itself.");
            Ok(())
        }
        Command::Firewall { try_enable, .. } => {
            let port = Config::load(&path)?.listen.port();
            println!(
                "# Run in elevated PowerShell on {}:\n{}",
                firewall::target_server(),
                firewall::command(port)
            );
            if try_enable {
                let report = firewall::try_enable(port).await;
                println!("{}", report.message);
                anyhow::ensure!(
                    report.success,
                    "Automatic firewall configuration failed; use the command above."
                );
            }
            Ok(())
        }
        Command::Serve => server::serve_config(path).await,
        Command::Configure => configure(&path).await,
        Command::Show => {
            show(&Config::load(&path)?);
            Ok(())
        }
        Command::ResetKey => {
            let mut c = load_or_new(&path)?;
            let key = c.rotate_key();
            c.save(&path)?;
            print_key(&key);
            Ok(())
        }
        Command::Set {
            listen,
            public_url,
            enforce_tls,
            restrict_public_url,
            certificate,
            private_key,
            session_minutes,
            engine_socket,
            enabled,
            clear_tls,
        } => {
            let mut c = Config::load(&path)?;
            if let Some(v) = listen {
                c.listen = v;
            }
            if let Some(v) = public_url {
                c.public_url = v;
            }
            if let Some(value) = enforce_tls {
                c.enforce_tls = value;
            }
            if let Some(value) = restrict_public_url {
                c.restrict_public_url = value;
            }
            if let Some(v) = certificate {
                c.certificate = Some(absolute_file(v)?);
            }
            if let Some(v) = private_key {
                c.private_key = Some(absolute_file(v)?);
            }
            if let Some(v) = session_minutes {
                c.session_minutes = v;
            }
            if let Some(v) = engine_socket {
                c.engine_socket = v;
            }
            if let Some(v) = enabled {
                c.enabled = v;
            }
            if clear_tls {
                c.enforce_tls = false;
                c.certificate = None;
                c.private_key = None;
            }
            c.save(&path)?;
            println!(
                "Saved {}. Restart the web service to apply.",
                path.display()
            );
            Ok(())
        }
        Command::Certificate { action } => {
            let mut config = Config::load(&path)?;
            match action {
                CertificateAction::Install {
                    certificate,
                    private_key,
                } => {
                    tls::install(&mut config, &path, &certificate, &private_key).await?;
                    println!("Certificate installed. TLS enforcement is unchanged ({}). Restart to apply.", config.enforce_tls);
                }
                CertificateAction::Machine => {
                    config.certificate = None;
                    config.private_key = None;
                    config.save(&path)?;
                    println!("Automatic machine certificate selected. Restart to apply; TLS enforcement is unchanged.");
                }
                CertificateAction::Show => show_certificate(&config, &path)?,
            }
            Ok(())
        }
        Command::Test {
            host,
            preflight,
            require_engine,
            timeout_seconds,
            json,
        } => {
            let report = diagnostics::run(
                &Config::load(&path)?,
                &path,
                host.as_deref(),
                preflight,
                require_engine,
                timeout_seconds,
            )
            .await;
            report.print(json)?;
            anyhow::ensure!(
                report.passed(),
                "one or more configuration/network checks failed"
            );
            Ok(())
        }
        Command::Service { action } => {
            if custom_config {
                anyhow::bail!(
                    "Windows service commands use the machine default configuration; omit --config"
                );
            }
            manage_service(action)
        }
    }
}

async fn config_sign_in(
    accounts: &pbsgui_core::accounts::Store,
    name: Option<String>,
    password_file: Option<PathBuf>,
) -> anyhow::Result<pbsgui_core::accounts::User> {
    use std::io::IsTerminal;
    if !pbsgui_core::recovery::provider_configured()
        && !pbsgui_core::config::config_dir()
            .join("admin-recovery.json")
            .exists()
        && !accounts.initialized()?
    {
        anyhow::ensure!(io::stdin().is_terminal(),"Create the master administrator interactively using pbsgui-config, or use pbsgui-cli with initial access-key/password files");
        println!("Initial access key: {}", accounts.setup_key()?);
        let key = rpassword::prompt_password("Enter initial access key: ")?;
        anyhow::ensure!(
            accounts.check_setup_key(&key)?,
            "Invalid initial access key"
        );
        let name = prompt("Master administrator username", "admin")?;
        let password = rpassword::prompt_password("Master password (12+ bytes): ")?;
        let confirm = rpassword::prompt_password("Confirm master password: ")?;
        anyhow::ensure!(password == confirm, "Passwords do not match");
        return accounts.bootstrap(&key, &name, &password);
    }
    let name = match name {
        Some(name) => name,
        None => {
            anyhow::ensure!(
                io::stdin().is_terminal(),
                "Supply --username and --password-file"
            );
            println!("Use a saved local administrator, or user@realm for Proxmox sign-in.");
            prompt("Application username", "admin")?
        }
    };
    let password = match password_file {
        Some(path) => {
            let bytes = std::fs::read(path)?;
            anyhow::ensure!(bytes.len() <= 1024, "Password file too large");
            String::from_utf8(bytes)?
                .trim_end_matches(['\r', '\n'])
                .to_string()
        }
        None => {
            anyhow::ensure!(io::stdin().is_terminal(), "Supply --password-file");
            rpassword::prompt_password("Application password: ")?
        }
    };
    if !name.contains('@') {
        return pbsgui_core::recovery::console_login_using(accounts, &name, &password);
    }
    if pbsgui_core::recovery::provider_configured() {
        use pbsgui_ipc::{Reply, Request};
        let socket = pbsgui_ipc::socket_name(pbsgui_ipc::DEFAULT_SOCKET)?;
        let mut request = Request::AuthLogin {
            username: name.clone(),
            password,
        };
        loop {
            let mut result = None;
            pbsgui_ipc::transport::send_request_async(socket.clone(), &request, |reply| {
                result = Some(reply);
                std::future::ready(true)
            })
            .await?;
            match result.context("Engine did not respond")? {
                Reply::AuthSession { user, .. } => return Ok(user),
                Reply::ProxmoxAuth { view } => {
                    let challenge = view["challenge"]
                        .as_str()
                        .context("Invalid MFA challenge")?
                        .to_owned();
                    request = Request::AuthProxmox {
                        username: name.clone(),
                        password: rpassword::prompt_password(
                            "Proxmox MFA response (totp:123456 or recovery:CODE): ",
                        )?,
                        challenge: Some(challenge),
                    };
                }
                Reply::Error { message } => anyhow::bail!("{message}"),
                _ => anyhow::bail!("Engine did not confirm Proxmox authentication"),
            }
        }
    }
    accounts.verify(&name, &password)
}

fn load_or_new(path: &std::path::Path) -> anyhow::Result<Config> {
    if path.exists() {
        Config::load(path)
    } else {
        Ok(Config::default())
    }
}

fn print_key(key: &str) {
    println!("Initial setup access key (shown once):\n{key}\nStore it securely. It is used only for first master-administrator creation. Existing accounts sign in with username and password.");
}

fn show(c: &Config) {
    println!("Deployment: {}", deployment_version());
    println!("Enabled: {}\nListen: {}\nEnforce TLS: {}\nRestrict public URL: {}\nBrowser URL hint: {}\nTLS certificate: {}\nPrivate key: {}\nSession: {} minutes\nEngine socket: {}\nAccess key: configured", c.enabled, c.listen, c.enforce_tls, c.restrict_public_url, c.public_url,
        c.certificate.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "automatic machine certificate (generated when TLS starts)".into()),
        c.private_key.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "none".into()), c.session_minutes, c.engine_socket);
}

fn show_certificate(config: &Config, path: &std::path::Path) -> anyhow::Result<()> {
    let (cert, _) = tls::machine_paths(path)?;
    let cert = config.certificate.as_ref().unwrap_or(&cert);
    println!("Certificate: {}", cert.display());
    if cert.exists() {
        println!(
            "SHA256: {}",
            tls::fingerprint(cert)?
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
    } else if config.certificate.is_some() {
        anyhow::bail!("selected certificate file is missing; install a replacement or select the machine certificate");
    } else {
        println!("Automatic identity will be generated at first TLS startup.");
    }
    Ok(())
}

fn prompt(label: &str, current: &str) -> anyhow::Result<String> {
    pbsgui_core::console::prepare()?;
    print!("{label} [{current}]: ");
    io::stdout().flush()?;
    let mut answer = String::new();
    if io::stdin().read_line(&mut answer)? == 0 {
        anyhow::bail!("console input closed; no changes saved");
    }
    let value = answer.trim();
    Ok(if value.is_empty() {
        current.into()
    } else {
        value.into()
    })
}

fn absolute_file(path: PathBuf) -> anyhow::Result<PathBuf> {
    path.canonicalize()
        .with_context(|| format!("file not found: {}", path.display()))
}

async fn configure(path: &std::path::Path) -> anyhow::Result<()> {
    println!("Deployment: {}", deployment_version());
    println!("PBSGui web configuration — {}", path.display());
    if !path.exists() {
        println!("Create initial all-interface HTTP configuration and administrator access key.");
        let mut c = Config::default();
        let key = c.rotate_key();
        c.save(path)?;
        print_key(&key);
    }
    loop {
        println!("\n1 Show settings\n2 Configure listener, TLS enforcement and sessions\n3 Rotate access key\n4 Enable / disable web interface\n5 Install web service\n6 Start web service\n7 Stop web service\n8 Restart web service\n9 Service status\n10 Remove web service\n11 Install certificate\n12 Use automatic machine certificate\n13 Test running web interface\n14 Test configuration and port availability before startup\n15 Show certificate fingerprint\n16 Show configured-port firewall command\n17 Try to enable configured port (Domain/Private)\n0 Exit");
        let choice = prompt("Choice", "0")?;
        let result: anyhow::Result<()> = async {
            match choice.as_str() {
                "0" => return Ok(()),
                "1" => show(&Config::load(path)?),
                "2" => {
                    let mut c = Config::load(path)?;
                    c.listen = prompt("Listen IP:port", &c.listen.to_string())?.parse()?;
                    c.public_url = prompt("Optional browser URL hint", &c.public_url)?;
                    let tls = prompt(
                        "Enforce TLS? yes/no (certificate installation is a separate step)",
                        if c.enforce_tls { "yes" } else { "no" },
                    )?;
                    match tls.as_str() {
                        "yes" => c.enforce_tls = true,
                        "no" => c.enforce_tls = false,
                        _ => anyhow::bail!("enter yes or no"),
                    }
                    c.restrict_public_url = match prompt(
                        "Restrict to the browser URL? yes/no",
                        if c.restrict_public_url { "yes" } else { "no" },
                    )?
                    .as_str()
                    {
                        "yes" => true,
                        "no" => false,
                        _ => anyhow::bail!("enter yes or no"),
                    };
                    c.session_minutes =
                        prompt("Session minutes (1–1440)", &c.session_minutes.to_string())?
                            .parse()?;
                    c.engine_socket = prompt("Engine socket", &c.engine_socket)?;
                    c.save(path)?;
                    println!("Settings saved. Restart the web service to apply.");
                }
                "3" => {
                    let mut c = Config::load(path)?;
                    let key = c.rotate_key();
                    c.save(path)?;
                    print_key(&key);
                }
                "4" => {
                    let mut c = Config::load(path)?;
                    c.enabled = !c.enabled;
                    c.save(path)?;
                    println!("Enabled: {}. Restart the web service to apply.", c.enabled);
                }
                "5" | "6" | "7" | "8" | "9" | "10" => {
                    if path != config::default_path() {
                        anyhow::bail!(
                            "service management requires the default machine configuration"
                        );
                    }
                    let action = match choice.as_str() {
                        "5" => ServiceAction::Install,
                        "6" => ServiceAction::Start,
                        "7" => ServiceAction::Stop,
                        "8" => ServiceAction::Restart,
                        "9" => ServiceAction::Status,
                        _ => ServiceAction::Uninstall,
                    };
                    manage_service(action)?;
                }
                "11" => {
                    let mut config = Config::load(path)?;
                    let cert = absolute_file(prompt("PEM certificate file", "")?.into())?;
                    let key = absolute_file(prompt("PEM private key file", "")?.into())?;
                    tls::install(&mut config, path, &cert, &key).await?;
                    println!("Certificate installed; TLS enforcement unchanged. Restart to apply.");
                }
                "12" => {
                    let mut config = Config::load(path)?;
                    config.certificate = None;
                    config.private_key = None;
                    config.save(path)?;
                    println!("Machine certificate selected. Restart to apply.");
                }
                "13" | "14" => {
                    let report = diagnostics::run(
                        &Config::load(path)?,
                        path,
                        None,
                        choice == "14",
                        false,
                        3,
                    )
                    .await;
                    report.print(false)?;
                }
                "15" => show_certificate(&Config::load(path)?, path)?,
                "16" | "17" => {
                    let port = Config::load(path)?.listen.port();
                    println!(
                        "# Run in elevated PowerShell on {}:\n{}",
                        firewall::target_server(),
                        firewall::command(port)
                    );
                    if choice == "17" {
                        let report = firewall::try_enable(port).await;
                        println!("{}", report.message);
                    }
                }
                _ => anyhow::bail!("choose a menu entry"),
            }
            Ok(())
        }
        .await;
        if let Err(e) = result {
            println!("Error: {e:#}");
        }
        if choice == "0" {
            return Ok(());
        }
    }
}

#[cfg(windows)]
fn manage_service(action: ServiceAction) -> anyhow::Result<()> {
    service::manage(action)
}
#[cfg(not(windows))]
fn manage_service(_action: ServiceAction) -> anyhow::Result<()> {
    anyhow::bail!("Windows service management is available on Windows only")
}
