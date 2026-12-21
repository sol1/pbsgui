//! pbsgui backup engine.
//!
//! Does the backup work: archives a job's sources and streams them to a Proxmox
//! Backup Server (deduplicated) using the clean-room [`pbs_client`] crate, and
//! serves the GUI over a local socket (a named pipe on Windows; see
//! [`pbsgui_ipc`]). A built-in scheduler runs due jobs.
//!
//! Modes:
//!   - `serve` runs the engine in the foreground (for development).
//!   - `service install|uninstall|run` manages/runs the Windows Service, so
//!     scheduled backups run unattended whether or not the GUI is open.

mod archive;
mod auth;
mod backup;
mod changedet;
mod configuration;
mod connstore;
mod enckey;
mod handler;
mod jobstore;
mod metrics;
mod netdest;
mod notify;
mod pbs_setup;
mod port_access;
mod relay;
mod restore;
mod scheduler;
#[cfg(windows)]
mod service;
mod sql;
mod sqlsched;
#[cfg(test)]
mod test_tls;
mod updates;

// The config directory, OS secret store, and signed on-disk stores live in the
// shared core crate now, parameterized by a per-app profile. Re-export them under
// the old `crate::` paths so the rest of the engine is unchanged; this engine uses
// the default profile (its own identity), so behavior is identical.
#[cfg(not(test))]
pub(crate) use pbsgui_core::{config, secrets, signed};
mod proxmox_auth;

use std::sync::Arc;

use clap::{Parser, Subcommand};

use crate::jobstore::JobStore;

#[derive(Parser)]
#[command(name = "pbsgui-engine", version, about = "pbsgui backup engine")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Generate a single-use local admin token, valid for ten minutes. Run elevated.
    AdminToken,
    /// Prepare a service-only SQL host. Enrollment credentials are read from a file, never arguments.
    ServiceSetup {
        #[arg(long)]
        enrollment: Option<std::path::PathBuf>,
        #[arg(long)]
        staging_directory: Option<std::path::PathBuf>,
        /// Save the approved role/enrollment. Without this, only preflight checks run.
        #[arg(long)]
        apply: bool,
        /// Isolated development/operational instance; never the installed service state.
        #[arg(long)]
        data_directory: Option<std::path::PathBuf>,
    },
    /// Run the service-only agent in the foreground (diagnostics/operational tests).
    ServeService {
        #[arg(long)]
        data_directory: Option<std::path::PathBuf>,
    },
    /// Internal stdin/stdout provisioning helper, preserving the invoking OS identity.
    SqlProvision {
        #[arg(long,default_value=pbsgui_ipc::DEFAULT_SOCKET)]
        socket: String,
    },
    /// Run the engine in the foreground (for development).
    Serve {
        /// Isolated foreground instance directory; also isolates its credential namespace.
        #[arg(long)]
        data_directory: Option<std::path::PathBuf>,
        /// Socket base name the GUI connects to.
        #[arg(long, default_value_t = pbsgui_ipc::DEFAULT_SOCKET.to_string())]
        socket: String,
    },
    /// Manage or run the Windows Service.
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },
    /// Configure the SQL backup relay (thin agent on the SQL host, heavy
    /// proxy elsewhere).
    Relay {
        #[command(subcommand)]
        action: RelayAction,
    },
    /// Print version and platform information.
    Version,
    /// Show or try to apply a Windows Firewall rule for the web administration port.
    #[command(alias = "enable-port-access")]
    PortAccess(port_access::Options),
}

#[derive(Subcommand)]
enum RelayAction {
    /// Configure this agent's protected native SQL staging folder locally.
    Staging {
        #[arg(long)]
        directory: String,
        #[arg(long, required = true)]
        writer: Vec<String>,
    },
    /// On the proxy: configure an agent name, generate its token, and print
    /// the matching `relay join` command for the SQL host.
    AddAgent { name: String },
    /// On the SQL host: point this machine's agent at its proxy.
    Join {
        /// The proxy's relay listener, `host:port`.
        #[arg(long)]
        proxy: String,
        /// The proxy's relay certificate fingerprint (printed by add-agent).
        #[arg(long)]
        fingerprint: String,
        /// This agent's name in the proxy's registry.
        #[arg(long)]
        name: String,
        /// The token add-agent generated for this name.
        #[arg(long)]
        token: String,
    },
    /// Show this install's relay roles.
    Show,
}

#[derive(Subcommand, Clone, Copy)]
enum ServiceAction {
    /// Register the service and start it (run elevated).
    Install,
    /// Stop and remove the service (run elevated).
    Uninstall,
    /// Run as the service (invoked by the Service Control Manager).
    Run,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    pbs_client::install_tls_provider();
    pbsgui_core::tls::install_policy();
    init_tracing();
    let command = Cli::parse().command;
    if !matches!(&command, Command::PortAccess(_)) {
        apply_worker_limit();
    }
    match command {
        Command::AdminToken => {
            println!(
                "Local admin token (one use, expires in 10 minutes):\n{}",
                pbsgui_core::recovery::Recovery::generate_local()?
            );
            Ok(())
        }
        Command::SqlProvision { socket } => sql::provision_cli::run(&socket).await,
        Command::Serve {
            socket,
            data_directory,
        } => {
            let _instance_lock = isolate_instance(data_directory)?;
            config::ensure_dirs()?;
            configuration::apply_pending()?;
            let store = Arc::new(JobStore::load());
            tracing::info!(socket, "engine serving IPC");
            run_engine(store, &socket).await
        }
        Command::Service { action } => run_service(action),
        Command::ServiceSetup {
            enrollment,
            staging_directory,
            apply,
            data_directory,
        } => {
            let _instance = isolate_instance(data_directory)?;
            relay::managed_agent::prepare(
                enrollment.as_deref(),
                staging_directory.as_deref(),
                apply,
            )
        }
        Command::ServeService { data_directory } => {
            let _instance = isolate_instance(data_directory)?;
            config::ensure_dirs()?;
            tokio::select! {r=relay::managed_agent::run()=>r,_=tokio::signal::ctrl_c()=>Ok(())}
        }
        Command::PortAccess(options) => port_access::execute(options).await,
        Command::Relay { action } => match action {
            RelayAction::Staging { directory, writer } => {
                relay::staging::configure(directory, writer)
            }
            RelayAction::AddAgent { name } => relay::setup::cli_add_agent(&name),
            RelayAction::Join {
                proxy,
                fingerprint,
                name,
                token,
            } => relay::setup::cli_join(&proxy, &fingerprint, &name, &token),
            RelayAction::Show => relay::setup::cli_show(),
        },
        Command::Version => {
            println!(
                "pbsgui-engine {} build {} ({})",
                env!("CARGO_PKG_VERSION"),
                option_env!("PBSGUI_BUILD").unwrap_or("dev"),
                std::env::consts::OS
            );
            Ok(())
        }
    }
}

// Validate before hardening ACLs: an instance must never adopt a filesystem
// root, installed-service directory or an unrelated nonempty folder.
fn isolate_instance(
    directory: Option<std::path::PathBuf>,
) -> anyhow::Result<Option<std::fs::File>> {
    use anyhow::Context;
    let Some(path) = directory.map(validate_instance_directory).transpose()? else {
        return Ok(None);
    };
    let text = path
        .to_str()
        .context("Data directory must be UTF-8")?
        .to_string();
    let namespace = format!(
        "pbsgui-instance-{}",
        pbsgui_core::accounts::digest(&text.to_ascii_lowercase())
    );
    pbsgui_core::set_profile(pbsgui_core::Profile {
        config_subdir: Box::leak(text.into_boxed_str()),
        keyring_service: Box::leak(namespace.into_boxed_str()),
    });
    config::ensure_dirs()?;
    let marker = path.join("foreground-instance.txt");
    if !marker.exists() {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(marker)?;
        file.write_all(b"PBSGui isolated foreground instance v1\n")?;
        file.sync_all()?;
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .read(true)
        .open(path.join("foreground-instance.lock"))?;
    lock.try_lock()
        .map_err(|_| anyhow::anyhow!("This foreground instance directory is already in use"))?;
    Ok(Some(lock))
}
fn validate_instance_directory(path: std::path::PathBuf) -> anyhow::Result<std::path::PathBuf> {
    use anyhow::ensure;
    ensure!(
        path.is_absolute()
            && path.file_name().is_some()
            && !path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir)),
        "Use an absolute dedicated instance folder, never a root or a path containing .."
    );
    for ancestor in path.ancestors() {
        if let Ok(meta) = std::fs::symlink_metadata(ancestor) {
            ensure!(
                !meta.file_type().is_symlink(),
                "Instance folders must not contain symlinks/reparse points"
            );
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                ensure!(
                    meta.file_attributes() & 0x400 == 0,
                    "Instance folders must not contain reparse points"
                );
            }
        }
    }
    let path = if path.exists() {
        path.canonicalize()?
    } else {
        path
    };
    let installed = config::config_dir();
    let installed = installed.canonicalize().unwrap_or(installed);
    ensure!(
        path.to_string_lossy().to_ascii_lowercase()
            != installed.to_string_lossy().to_ascii_lowercase(),
        "The installed service directory cannot be used as an isolated instance"
    );
    if path.exists() {
        ensure!(path.is_dir(), "Instance path is not a directory");
        let marker = path.join("foreground-instance.txt");
        let claimed = if marker.exists() {
            ensure!(
                std::fs::symlink_metadata(&marker)?.file_type().is_file(),
                "Invalid instance marker"
            );
            ensure!(
                std::fs::read(&marker)? == b"PBSGui isolated foreground instance v1\n",
                "Invalid instance marker"
            );
            true
        } else {
            false
        };
        if !claimed {
            for entry in std::fs::read_dir(&path)? {
                let entry = entry?;
                ensure!(entry.file_type()?.is_file() && matches!(entry.file_name().to_str(),Some("web.json"|"users.lock"|"bootstrap-key.txt")),"Use a new/empty dedicated folder; this directory contains unrelated data and its ACLs were not changed");
            }
        }
    }
    std::fs::create_dir_all(&path)?;
    Ok(path.canonicalize()?)
}
#[cfg(test)]
mod instance_tests {
    #[test]
    fn instance_preflight_rejects_roots_and_unrelated_data_before_any_acl_change() {
        let dir = tempfile::tempdir().unwrap();
        assert!(super::validate_instance_directory(dir.path().to_path_buf()).is_ok());
        std::fs::write(dir.path().join("unrelated.txt"), "keep this data").unwrap();
        assert!(super::validate_instance_directory(dir.path().to_path_buf()).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("unrelated.txt")).unwrap(),
            "keep this data"
        );
        assert!(
            super::validate_instance_directory(std::path::PathBuf::from(if cfg!(windows) {
                "C:\\"
            } else {
                "/"
            }))
            .is_err()
        );
        assert!(super::validate_instance_directory(std::path::PathBuf::from("relative")).is_err());
        std::fs::write(
            dir.path().join("foreground-instance.txt"),
            "PBSGui isolated foreground instance v1\n",
        )
        .unwrap();
        assert!(super::validate_instance_directory(dir.path().to_path_buf()).is_ok());
    }
}

/// Run the scheduler and the IPC server until the process stops.
pub(crate) async fn run_engine(store: Arc<JobStore>, socket: &str) -> anyhow::Result<()> {
    updates::initialize();
    tokio::spawn(updates::run());
    let auth = auth::Auth::machine()?;
    let scheduler_store = store.clone();
    tokio::spawn(async move { scheduler::run(scheduler_store).await });

    // VSS writers call back into the requester over COM, which needs the
    // process-wide security level set before any other COM use (SQL VDI).
    #[cfg(windows)]
    pbsgui_vss::init_process_security();

    // Start the metrics exporter if it is configured (off by default).
    metrics::apply(store.clone());

    // Start the relay roles this install is configured for (off by default):
    // the listener if this machine is a proxy, the agent if it serves VDI
    // sessions for one.
    relay::setup::start().await;

    let name = pbsgui_ipc::socket_name(socket)?;
    pbsgui_ipc::serve(name, move |request, responder| {
        let store = store.clone();
        let auth = auth.clone();
        async move { auth.handle(store, request, responder).await }
    })
    .await?;
    Ok(())
}

#[cfg(windows)]
fn run_service(action: ServiceAction) -> anyhow::Result<()> {
    match action {
        ServiceAction::Install => service::install(),
        ServiceAction::Uninstall => service::uninstall(),
        ServiceAction::Run => service::run(),
    }
}

#[cfg(not(windows))]
fn run_service(_action: ServiceAction) -> anyhow::Result<()> {
    anyhow::bail!("service mode is only available on Windows")
}

fn init_tracing() {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_env("PBSGUI_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
}

/// Backup and restore compress/decompress and encrypt/decrypt each chunk on a
/// blocking thread; by default the client runs half the machine's cores in
/// parallel so a run leaves CPU headroom for a live database server. Set
/// `PBSGUI_WORKER_LIMIT` to a positive integer to override (e.g. widen it for a
/// dedicated backup window).
fn apply_worker_limit() {
    if let Ok(v) = std::env::var("PBSGUI_WORKER_LIMIT") {
        match v.trim().parse::<usize>() {
            Ok(n) if n > 0 => {
                pbs_client::set_pipeline_width(n);
                tracing::info!("backup/restore worker limit set to {n} (PBSGUI_WORKER_LIMIT)");
            }
            _ => tracing::warn!(
                "ignoring invalid PBSGUI_WORKER_LIMIT={v:?} (want a positive integer)"
            ),
        }
    }
}

// Compile the real stores against in-memory credentials and a temporary config
// directory for tests. Release builds use pbsgui-core and OS credentials.
#[cfg(test)]
#[path = "../../pbsgui-core/src/secrets.rs"]
mod secrets;
#[cfg(test)]
#[path = "../../pbsgui-core/src/signed.rs"]
mod signed;
#[cfg(test)]
mod config {
    pub use pbsgui_core::config::unix_now;
    pub fn config_dir() -> std::path::PathBuf {
        static DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
        DIR.get_or_init(|| {
            std::env::temp_dir().join(format!("pbsgui-engine-tests-{}", uuid::Uuid::new_v4()))
        })
        .clone()
    }
    pub fn ensure_dirs() -> anyhow::Result<()> {
        std::fs::create_dir_all(config_dir())?;
        Ok(())
    }
}
#[cfg(test)]
mod operational;
