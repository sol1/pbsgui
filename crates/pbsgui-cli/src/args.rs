use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "pbsgui-cli",
    version,
    about = "PBSGui backup administration from a terminal",
    after_help = "Without a command, opens the interactive menu. Run elevated on Windows to reach the engine. Use --help on any subcommand for examples and options."
)]
pub struct Cli {
    /// Local application account. Passwords are prompted, or read from a file.
    #[arg(long, global = true)]
    pub username: Option<String>,
    #[arg(long, global = true)]
    pub password_file: Option<PathBuf>,
    /// Initial access key, used only for first master administrator creation.
    #[arg(long, global = true)]
    pub access_key_file: Option<PathBuf>,
    #[arg(long, global = true, default_value = pbsgui_ipc::DEFAULT_SOCKET)]
    pub socket: String,
    /// Emit newline-delimited JSON replies for scripts.
    #[arg(long, global = true)]
    pub json: bool,
    /// Confirm deletes, restores and key replacement without prompting.
    #[arg(long, short = 'y', global = true)]
    pub yes: bool,
    /// Show newly generated/imported keys once. Stored keys expose only fingerprints.
    #[arg(long, global = true)]
    pub reveal: bool,
    /// Request deadline. Default: 30 seconds; backup/restore: 24 hours.
    #[arg(long, global = true, value_parser = clap::value_parser!(u64).range(1..))]
    pub timeout: Option<u64>,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Generate a one-use local admin token. Requires an elevated local terminal.
    AdminToken,
    /// Check, download, schedule and install GitHub application updates.
    Updates {
        #[command(subcommand)]
        action: Updates,
    },
    /// Export, inspect, restore or schedule password-encrypted application configuration backups.
    Configuration {
        #[arg(long)]
        recovery_password_file: Option<PathBuf>,
        #[command(subcommand)]
        action: Configuration,
    },
    /// Configure Proxmox VE authentication and application roles.
    Proxmox {
        #[command(subcommand)]
        action: Proxmox,
    },
    /// Print/create the initial key locally, only before master creation.
    BootstrapKey,
    Users {
        #[command(subcommand)]
        action: Users,
    },
    /// Change your password; revokes your current sessions.
    Password,
    /// Open guided terminal menus for every backup operation.
    Interactive,
    /// Check the engine and show active jobs.
    Status,
    /// Create, edit, schedule, run and monitor backup jobs.
    Jobs {
        #[command(subcommand)]
        action: Jobs,
    },
    /// Manage saved Proxmox Backup Server connections.
    Pbs {
        #[command(subcommand)]
        action: Pbs,
    },
    /// Manage SQL connections, discovery and readiness checks.
    Sql {
        #[command(subcommand)]
        action: Sql,
    },
    /// Browse file or database snapshots and archive contents.
    Snapshots {
        #[command(subcommand)]
        action: Snapshots,
    },
    /// Restore files, SQL databases, or native SQL backup files.
    Restore {
        #[command(subcommand)]
        action: Restore,
    },
    /// Manage backup encryption keys (redacted unless --reveal).
    Keys {
        #[command(subcommand)]
        action: Keys,
    },
    /// Manage and test SMTP/webhook notifications.
    Notifications {
        #[command(subcommand)]
        action: Notifications,
    },
    /// Configure Prometheus endpoint or textfile metrics.
    Metrics {
        #[command(subcommand)]
        action: Metrics,
    },
    /// List relay agents and their connection status.
    Relay,
    /// Manage separately installed SQL-host backup services.
    Services {
        #[command(subcommand)]
        action: Services,
    },
    /// Manage the Windows backup engine service.
    EngineService {
        #[command(subcommand)]
        action: ServiceAction,
    },
    /// Launch the web configuration console, or pass its commands through.
    Web {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<std::ffi::OsString>,
    },
    /// Send a typed engine request from a JSON file, or '-' for stdin.
    Request {
        #[arg(long)]
        file: PathBuf,
    },
}

#[derive(Subcommand)]
pub enum Updates {
    Status,
    Check,
    Download,
    /// Restart installed Windows services to apply the verified update.
    Install,
    /// Save UpdateSettings from a JSON file.
    Configure {
        #[arg(long)]
        file: PathBuf,
    },
}

#[derive(Subcommand)]
pub enum Proxmox {
    /// Permanently update the certificate pin for the existing provider.
    Trust {
        endpoint: String,
        #[arg(long)]
        sha256: String,
    },
    Show,
    Preview {
        endpoint: String,
    },
    Join {
        endpoint: String,
        #[arg(long)]
        sha256: String,
    },
    Role {
        username: String,
        #[arg(value_parser=["admin","config","read_only"])]
        role: String,
    },
}

#[derive(Subcommand)]
pub enum Configuration {
    Export {
        output: PathBuf,
    },
    Inspect {
        file: PathBuf,
    },
    Restore {
        file: PathBuf,
        #[arg(long)]
        resume_schedules: bool,
    },
    /// Create a configuration backup job from a JSON Job document.
    Schedule {
        job_file: PathBuf,
    },
}

#[derive(Subcommand)]
pub enum Services {
    List,
    Setup,
    /// Generate a private enrollment (requires Admin and explicit --reveal).
    Enroll {
        name: String,
        #[arg(long)]
        controller: String,
    },
    Show {
        name: String,
    },
    Configure {
        name: String,
        #[arg(long = "writer", required = true)]
        writer_identities: Vec<String>,
    },
    /// Revoke a registration without uninstalling software or removing staging files.
    Unlink {
        name: String,
    },
}

#[derive(Subcommand)]
pub enum Users {
    List,
    Save {
        username: String,
        #[arg(long,value_parser=["admin","config","read-only"])]
        role: String,
        #[arg(long,default_value_t=true,action=clap::ArgAction::Set)]
        enabled: bool,
        #[arg(long)]
        new_password_file: Option<PathBuf>,
        #[arg(long)]
        prompt_password: bool,
    },
    Delete {
        username: String,
    },
}

#[derive(Subcommand)]
pub enum Jobs {
    List,
    Get {
        id: String,
    },
    /// Create a job with guided prompts.
    Create,
    Edit {
        id: String,
    },
    Schedule {
        id: String,
    },
    /// Save a complete Job JSON object (create or update by id).
    Save {
        #[arg(long)]
        file: PathBuf,
    },
    Delete {
        id: String,
    },
    Run {
        id: String,
    },
    Cancel {
        id: String,
    },
    Running,
    /// Poll currently running jobs; Ctrl+C exits monitoring.
    Watch {
        #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u64).range(1..))]
        interval: u64,
    },
}

#[derive(Args, Default)]
pub struct Secret {
    /// Read a secret from a UTF-8 file, or '-' for stdin; never echo it.
    #[arg(long, conflicts_with = "prompt_secret")]
    pub secret_file: Option<PathBuf>,
    /// Read the secret using a hidden terminal prompt.
    #[arg(long)]
    pub prompt_secret: bool,
}

#[derive(Subcommand)]
pub enum Pbs {
    /// Preview the PBS TLS certificate without sending credentials.
    Certificate {
        host: String,
        #[arg(long, default_value_t = 8007)]
        port: u16,
    },
    /// List accessible destinations using a saved connection's token and pin.
    Browse {
        id: String,
        #[arg(long)]
        datastore: Option<String>,
        #[command(flatten)]
        secret: Secret,
    },
    List,
    Get {
        id: String,
    },
    Add,
    Edit {
        id: String,
    },
    Save {
        #[arg(long)]
        file: PathBuf,
        #[command(flatten)]
        secret: Secret,
    },
    Delete {
        id: String,
    },
    Test {
        id: String,
        #[command(flatten)]
        secret: Secret,
    },
}

#[derive(Subcommand)]
pub enum Sql {
    /// Guided restricted credentials; --plan supplies a SqlProvisionPlan JSON instead.
    Credentials {
        id: Option<String>,
        #[arg(long)]
        plan: Option<PathBuf>,
        /// Temporary SqlTemporaryCredentials JSON; omit to try the invoking Windows user.
        #[arg(long)]
        provision: Option<PathBuf>,
        /// Apply after displaying and confirming the current preview.
        #[arg(long)]
        apply: bool,
    },
    Pending,
    Readiness {
        id: String,
        #[arg(long = "database")]
        databases: Vec<String>,
    },
    /// Preview the SQL TLS certificate without authenticating.
    Certificate {
        server: String,
        #[arg(long)]
        port: Option<u16>,
    },
    List,
    Get {
        id: String,
    },
    Add,
    Edit {
        id: String,
    },
    Save {
        #[arg(long)]
        file: PathBuf,
        #[command(flatten)]
        secret: Secret,
    },
    Delete {
        id: String,
    },
    Discover {
        #[arg(long)]
        network: bool,
        #[arg(long = "target")]
        targets: Vec<String>,
    },
    Probe {
        id: String,
        #[command(flatten)]
        secret: Secret,
    },
    Check {
        id: String,
        #[command(flatten)]
        secret: Secret,
    },
}

#[derive(Subcommand)]
pub enum Snapshots {
    List {
        job: String,
        #[arg(long)]
        database: Option<String>,
    },
    Files {
        job: String,
        #[arg(long)]
        backup_time: i64,
    },
    Window {
        job: String,
        database: String,
    },
}

#[derive(Args)]
#[group(required = true, multiple = false)]
pub struct Point {
    /// Full snapshot timestamp (Unix seconds).
    #[arg(long)]
    pub backup_time: Option<i64>,
    /// Point-in-time restore timestamp (Unix seconds).
    #[arg(long)]
    pub unix_time: Option<i64>,
}

#[derive(Args, Default)]
pub struct DestinationCredentials {
    #[arg(long)]
    pub destination_user: Option<String>,
    #[command(flatten)]
    pub secret: Secret,
}

#[derive(Subcommand)]
pub enum Restore {
    Files {
        job: String,
        #[arg(long)]
        backup_time: i64,
        #[arg(long)]
        destination: String,
        /// Archive paths to restore; omit to restore all files.
        #[arg(long = "path")]
        files: Vec<String>,
        #[command(flatten)]
        credentials: DestinationCredentials,
    },
    /// Restore WITH REPLACE into a SQL instance, overwriting its target database.
    Sql {
        job: String,
        database: String,
        #[arg(long)]
        restore_username: String,
        #[arg(long)]
        restore_password_file: Option<PathBuf>,
        #[arg(long)]
        restore_windows: bool,
        #[arg(long)]
        target_database: String,
        #[arg(long)]
        target_connection: Option<String>,
        #[command(flatten)]
        point: Point,
    },
    SqlFiles {
        job: String,
        database: String,
        #[arg(long)]
        destination: String,
        #[command(flatten)]
        point: Point,
        #[command(flatten)]
        credentials: DestinationCredentials,
    },
}

#[derive(Subcommand)]
pub enum Keys {
    /// Show the stored fingerprint; the engine does not export existing raw keys.
    Show {
        job: String,
    },
    /// Generate and display a key once; requires --reveal so it can be backed up.
    Generate {
        job: String,
    },
    Import {
        job: String,
        #[command(flatten)]
        secret: Secret,
    },
    Clear {
        job: String,
    },
}

#[derive(Subcommand)]
pub enum Notifications {
    Show,
    Configure,
    Save {
        #[arg(long)]
        file: PathBuf,
        #[arg(long)]
        smtp_password_file: Option<PathBuf>,
        #[arg(long)]
        webhook_url_file: Option<PathBuf>,
    },
    Test {
        #[arg(value_enum)]
        channel: Channel,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Channel {
    Email,
    Webhook,
}

#[derive(Subcommand)]
pub enum Metrics {
    Show,
    Configure,
    Save {
        #[arg(long)]
        file: PathBuf,
    },
}

#[derive(Clone, Copy, Subcommand)]
pub enum ServiceAction {
    Install,
    Uninstall,
    Start,
    Stop,
    Restart,
    Status,
}
