pub mod config;
pub mod server;
#[cfg(windows)]
mod service;

use anyhow::Context;
use clap::{Parser, Subcommand};
use config::Config;
use std::{
    io::{self, Write},
    path::PathBuf,
};

#[derive(Parser)]
#[command(
    version,
    about = "PBSGui headless web interface and console configuration"
)]
struct Cli {
    /// Configuration file. Windows services always use the machine default.
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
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
    /// Install, remove, start, stop, restart or inspect the Windows web service.
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },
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
    match command {
        Command::Serve => server::serve(Config::load(&path)?).await,
        Command::Configure => configure(&path),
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

fn load_or_new(path: &std::path::Path) -> anyhow::Result<Config> {
    if path.exists() {
        Config::load(path)
    } else {
        Ok(Config::default())
    }
}

fn print_key(key: &str) {
    println!("Administrator access key (shown once):\n{key}\nStore it securely. Restart the web service to apply and revoke existing sessions.");
}

fn show(c: &Config) {
    println!("Enabled: {}\nListen: {}\nBrowser URL: {}\nTLS certificate: {}\nPrivate key: {}\nSession: {} minutes\nEngine socket: {}\nAccess key: configured", c.enabled, c.listen, c.public_url,
        c.certificate.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "none (loopback only)".into()),
        c.private_key.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "none".into()), c.session_minutes, c.engine_socket);
}

fn prompt(label: &str, current: &str) -> anyhow::Result<String> {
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

fn configure(path: &std::path::Path) -> anyhow::Result<()> {
    println!("PBSGui web configuration — {}", path.display());
    if !path.exists() {
        println!("Create initial loopback configuration and administrator access key.");
        let mut c = Config::default();
        let key = c.rotate_key();
        c.save(path)?;
        print_key(&key);
    }
    loop {
        println!("\n1 Show settings\n2 Configure listener, TLS and sessions\n3 Rotate access key\n4 Enable / disable web interface\n5 Install web service\n6 Start web service\n7 Stop web service\n8 Restart web service\n9 Service status\n10 Remove web service\n0 Exit");
        let choice = prompt("Choice", "0")?;
        let result = (|| -> anyhow::Result<()> {
            match choice.as_str() {
                "0" => return Ok(()),
                "1" => show(&Config::load(path)?),
                "2" => {
                    let mut c = Config::load(path)?;
                    c.listen = prompt("Listen IP:port", &c.listen.to_string())?.parse()?;
                    c.public_url = prompt(
                        "Browser URL (origin only, no trailing slash)",
                        &c.public_url,
                    )?;
                    let tls = prompt(
                        "Use HTTPS? yes/no",
                        if c.certificate.is_some() { "yes" } else { "no" },
                    )?;
                    match tls.as_str() {
                        "yes" => {
                            let cert = c
                                .certificate
                                .as_ref()
                                .map(|p| p.display().to_string())
                                .unwrap_or_default();
                            let key = c
                                .private_key
                                .as_ref()
                                .map(|p| p.display().to_string())
                                .unwrap_or_default();
                            c.certificate = Some(absolute_file(
                                prompt("PEM certificate file", &cert)?.into(),
                            )?);
                            c.private_key =
                                Some(absolute_file(prompt("PEM private key file", &key)?.into())?);
                        }
                        "no" => {
                            c.certificate = None;
                            c.private_key = None;
                        }
                        _ => anyhow::bail!("enter yes or no"),
                    }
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
                _ => anyhow::bail!("choose a menu entry"),
            }
            Ok(())
        })();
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
