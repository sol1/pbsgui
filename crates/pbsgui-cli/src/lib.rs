pub mod args;
pub mod client;
mod interactive;

use anyhow::{bail, Context};
use args::*;
use clap::Parser;
use client::Client;
use pbsgui_ipc::*;
use serde::de::DeserializeOwned;
use std::{
    io::{self, IsTerminal, Read, Write},
    path::Path,
    time::Duration,
};

pub async fn run() -> anyhow::Result<()> {
    pbsgui_ipc::console::prepare()?;
    let args = Cli::parse();
    let mut client = Client {
        token: None,
        socket: args.socket,
        json: args.json,
        reveal: args.reveal,
        timeout: args.timeout,
    };
    let command = args.command.unwrap_or(Command::Interactive);
    if matches!(&command, Command::AdminToken) {
        println!(
            "Local admin token (one use, expires in 10 minutes):\n{}",
            pbsgui_ipc::recovery::Recovery::generate_local()?
        );
        return Ok(());
    }
    if matches!(&command, Command::BootstrapKey) {
        pbsgui_core_config_key()?;
        return Ok(());
    }
    if matches!(&command, Command::EngineService { .. }) {
        let name = match &args.username {
            Some(v) => v.clone(),
            None => app_prompt("Application username")?,
        };
        let password = match &args.password_file {
            Some(p) => app_password_file(p)?,
            None => hidden("Application password")?.context("Password required")?,
        };
        let user = pbsgui_ipc::recovery::console_login(&name, &password)?;
        if user.role != UserRole::Admin {
            bail!("Admin role required to manage the engine service");
        }
    }
    if !matches!(
        &command,
        Command::Web { .. } | Command::EngineService { .. }
    ) {
        app_login(
            &mut client,
            args.username,
            args.password_file,
            args.access_key_file,
        )
        .await?;
    }
    if client.json
        && matches!(
            &command,
            Command::Interactive
                | Command::Jobs {
                    action: Jobs::Create | Jobs::Edit { .. } | Jobs::Schedule { .. }
                }
                | Command::Pbs {
                    action: Pbs::Add | Pbs::Edit { .. }
                }
                | Command::Sql {
                    action: Sql::Add | Sql::Edit { .. }
                }
                | Command::Notifications {
                    action: Notifications::Configure
                }
                | Command::Metrics {
                    action: Metrics::Configure
                }
                | Command::Web { .. }
                | Command::EngineService { .. }
        )
    {
        bail!("--json is for engine data commands; guided forms and service/configuration consoles use text output");
    }
    match command {
        Command::AdminToken => unreachable!(),
        Command::Updates { action } => {
            let request = match action {
                Updates::Status => Request::GetUpdates,
                Updates::Check => Request::CheckUpdates,
                Updates::Download => Request::DownloadUpdate,
                Updates::Install => Request::InstallUpdate,
                Updates::Configure { file } => Request::SaveUpdateSettings {
                    settings: read_json(&file)?,
                },
            };
            execute(&client, request, args.yes).await?;
        }
        Command::Configuration {
            action,
            recovery_password_file,
        } => {
            let confirm_password = recovery_password_file.is_none()
                && matches!(
                    &action,
                    Configuration::Export { .. } | Configuration::Schedule { .. }
                );
            let password = match recovery_password_file {
                Some(path) => app_password_file(&path)?,
                None => hidden("Configuration recovery password (12+ characters)")?
                    .context("Recovery password required")?,
            };
            if confirm_password {
                anyhow::ensure!(
                    hidden("Confirm configuration recovery password")?.as_deref()
                        == Some(password.as_str()),
                    "Recovery passwords do not match"
                );
            }
            match action {
                Configuration::Export { output } => {
                    let reply = client
                        .query(Request::BackupConfiguration { password })
                        .await?;
                    let Reply::ConfigurationBackup { view } = reply else {
                        bail!("Engine returned no configuration backup")
                    };
                    let data = view["data"].as_str().context("Backup data missing")?;
                    let mut options = std::fs::OpenOptions::new();
                    options.write(true).create_new(true);
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::OpenOptionsExt;
                        options.mode(0o600);
                    }
                    let mut file = options.open(&output)?;
                    file.write_all(data.as_bytes())?;
                    file.sync_all()?;
                    eprintln!("Encrypted configuration backup saved: {}", output.display());
                }
                Configuration::Inspect { file } => {
                    client
                        .execute(Request::InspectConfigurationBackup {
                            data: configuration_data(&file)?,
                            password,
                        })
                        .await?;
                }
                Configuration::Restore {
                    file,
                    resume_schedules,
                } => {
                    let data = configuration_data(&file)?;
                    client
                        .execute(Request::InspectConfigurationBackup {
                            data: data.clone(),
                            password: password.clone(),
                        })
                        .await?;
                    if args.yes||interactive::confirm("Replace configuration and credentials at the next engine restart? A rollback backup will be saved")? {client.execute(Request::RestoreConfiguration{data,password,confirmed:true,resume_schedules}).await?;}
                }
                Configuration::Schedule { job_file } => {
                    client
                        .execute(Request::SaveConfigurationJob {
                            job: read_json(&job_file)?,
                            password: Some(password),
                        })
                        .await?;
                }
            }
        }
        Command::Proxmox { action } => {
            match action {
                Proxmox::Trust { endpoint, sha256 } => {
                    if args.yes||interactive::confirm("Permanently trust this exact certificate for the saved Proxmox endpoint?")? {client.execute(Request::TrustProxmoxCertificate{endpoint,sha256,confirmed:true}).await?;}
                }
                Proxmox::Show => {
                    client.execute(Request::GetProxmoxAuth).await?;
                }
                Proxmox::Preview { endpoint } => {
                    client
                        .execute(Request::PreviewProxmoxCertificate { endpoint })
                        .await?;
                }
                Proxmox::Role { username, role } => {
                    let role = match role.as_str() {
                        "admin" => UserRole::Admin,
                        "config" => UserRole::Config,
                        _ => UserRole::ReadOnly,
                    };
                    client
                        .execute(Request::SetProxmoxRole { username, role })
                        .await?;
                }
                Proxmox::Join { endpoint, sha256 } => {
                    if !args.yes && !interactive::confirm("Join Proxmox, create the PBS-SQL-Backup access group and a scoped group-reader identity, then disable local password sign-in?")?{bail!("Cancelled");}
                    let mut password = hidden(
                        "Proxmox root@pam password (or fully authenticated Proxmox ticket)",
                    )?
                    .context("Root authentication required")?;
                    let mut challenge = None;
                    loop {
                        let reply = client
                            .query(Request::JoinProxmox {
                                endpoint: endpoint.clone(),
                                sha256: sha256.clone(),
                                password,
                                challenge,
                            })
                            .await?;
                        if let Reply::ProxmoxAuth { view } = &reply {
                            if let Some(c) = view["challenge"].as_str() {
                                challenge = Some(c.to_owned());
                                password =
                                    hidden("Proxmox MFA response (totp:123456 or recovery:CODE)")?
                                        .context("MFA required")?;
                                continue;
                            }
                        }
                        client.display(&reply)?;
                        break;
                    }
                }
            }
        }
        Command::BootstrapKey => unreachable!("bootstrap handled locally"),
        Command::Users { action } => match action {
            Users::List => {
                client.execute(Request::ListUsers).await?;
            }
            Users::Save {
                username,
                role,
                enabled,
                new_password_file,
                prompt_password,
            } => {
                let password = if let Some(path) = new_password_file {
                    Some(app_password_file(&path)?)
                } else if prompt_password {
                    hidden("New password (12+ bytes)")?
                } else {
                    None
                };
                let role = match role.as_str() {
                    "admin" => UserRole::Admin,
                    "config" => UserRole::Config,
                    _ => UserRole::ReadOnly,
                };
                client
                    .execute(Request::SaveUser {
                        username,
                        role,
                        enabled,
                        password,
                    })
                    .await?;
            }
            Users::Delete { username } => {
                if !args.yes {
                    bail!("Use --yes to confirm deleting an application user");
                }
                client.execute(Request::DeleteUser { username }).await?;
            }
        },
        Command::Password => {
            let current = hidden("Current password")?.context("Password required")?;
            let password = hidden("New password (12+ bytes)")?.context("Password required")?;
            let confirm = hidden("Confirm new password")?.context("Password required")?;
            if password != confirm {
                bail!("Passwords did not match");
            }
            client
                .execute(Request::ChangePassword { current, password })
                .await?;
        }
        Command::Interactive => {
            if client.json {
                bail!("interactive mode does not support --json; choose a command");
            }
            interactive::menu(&client).await?;
        }
        Command::Status => {
            client.execute(Request::Ping).await?;
            client.execute(Request::ListRunning).await?;
        }
        Command::Jobs { action } => match action {
            Jobs::List => {
                client.execute(Request::ListJobs).await?;
            }
            Jobs::Get { id } => document(&get_job(&client, &id).await?, client.json)?,
            Jobs::Create => interactive::job(&client, None).await?,
            Jobs::Edit { id } => {
                let job = get_job(&client, &id).await?;
                interactive::job(&client, Some(job)).await?;
            }
            Jobs::Schedule { id } => {
                let mut job = get_job(&client, &id).await?;
                if matches!(job.source, JobSource::Sql { .. }) {
                    bail!("SQL job schedules belong to its protection plan; use jobs edit or jobs save");
                }
                job.schedule = interactive::schedule(Some(&job.schedule))?;
                if interactive::confirm("Save this schedule?")? {
                    client.execute(Request::SaveJob { job }).await?;
                }
            }
            Jobs::Save { file } => {
                client
                    .execute(Request::SaveJob {
                        job: read_json(&file)?,
                    })
                    .await?;
            }
            Jobs::Delete { id } => {
                execute(&client, Request::DeleteJob { id }, args.yes).await?;
            }
            Jobs::Run { id } => {
                client.execute(Request::RunJob { id }).await?;
            }
            Jobs::Cancel { id } => {
                client.execute(Request::CancelJob { id }).await?;
            }
            Jobs::Running => {
                client.execute(Request::ListRunning).await?;
            }
            Jobs::Watch { interval } => loop {
                client.execute(Request::ListRunning).await?;
                tokio::select! {
                    _ = client::interrupted() => break,
                    _ = tokio::time::sleep(Duration::from_secs(interval)) => {},
                }
            },
        },
        Command::Pbs { action } => match action {
            Pbs::Certificate { host, port } => {
                client
                    .execute(Request::PreviewPbsCertificate { host, port })
                    .await?;
            }
            Pbs::Browse {
                id,
                datastore,
                secret,
            } => {
                let server = get_pbs(&client, &id).await?;
                let connection = match client
                    .query(Request::ParsePbsRepository {
                        repository: server.repository,
                    })
                    .await?
                {
                    Reply::PbsRepositoryParts { connection, .. } => connection,
                    _ => bail!("Engine returned no PBS connection fields"),
                };
                client
                    .execute(Request::BrowsePbs {
                        connection,
                        fingerprint: server.fingerprint,
                        secret: secret.read("PBS token secret", false)?,
                        server_id: Some(id),
                        datastore,
                    })
                    .await?;
            }
            Pbs::List => {
                client.execute(Request::ListPbsServers).await?;
            }
            Pbs::Get { id } => document(&get_pbs(&client, &id).await?, client.json)?,
            Pbs::Add => interactive::pbs(&client, None).await?,
            Pbs::Edit { id } => {
                let server = get_pbs(&client, &id).await?;
                interactive::pbs(&client, Some(server)).await?;
            }
            Pbs::Save { file, secret } => {
                client
                    .execute(Request::SavePbsServer {
                        server: read_json(&file)?,
                        secret: secret.read("PBS token secret", false)?,
                    })
                    .await?;
            }
            Pbs::Delete { id } => {
                execute(&client, Request::DeletePbsServer { id }, args.yes).await?;
            }
            Pbs::Test { id, secret } => {
                client
                    .execute(Request::TestPbsServer {
                        server: get_pbs(&client, &id).await?,
                        secret: secret.read("PBS token secret", false)?,
                    })
                    .await?;
            }
        },
        Command::Sql { action } => {
            match action {
                Sql::Credentials {
                    id,
                    plan,
                    provision,
                    apply,
                } => {
                    if let Some(path) = plan {
                        let plan: pbsgui_ipc::SqlProvisionPlan = read_json(&path)?;
                        let provision = match provision {
                            Some(path) => read_json(&path)?,
                            None => pbsgui_ipc::SqlTemporaryCredentials {
                                auth: SqlAuth::Integrated,
                                password: None,
                            },
                        };
                        let reply = client
                            .execute(Request::SqlProvisionPreview {
                                plan: plan.clone(),
                                provision: provision.clone(),
                            })
                            .await?;
                        if apply {
                            let Reply::SqlProvisionPreview { view } = reply else {
                                anyhow::bail!("No provisioning preview returned")
                            };
                            anyhow::ensure!(view["can_apply"]==true,"Review missing replicas, permissions and login conflicts before applying");
                            if args.yes||interactive::confirm("Create the previewed new SQL backup account and database grants?")? {
                            client.execute(Request::SqlProvisionApply{plan,provision,preview_token:view["preview_token"].as_str().context("No preview token")?.into(),confirmed:true}).await?;
                        }
                        }
                    } else {
                        interactive::sql_credentials(&client, id).await?;
                    }
                }
                Sql::Pending => {
                    client.execute(Request::ListSqlPending).await?;
                }
                Sql::Readiness { id, databases } => {
                    let c = get_sql(&client, &id).await?;
                    let databases = if databases.is_empty() {
                        c.staging
                            .context("Configure native staging first")?
                            .databases
                    } else {
                        databases
                    };
                    client
                        .execute(Request::CheckSqlBackup {
                            connection_id: id,
                            databases,
                        })
                        .await?;
                }
                Sql::Certificate { server, port } => {
                    client
                        .execute(Request::PreviewSqlCertificate { server, port })
                        .await?;
                }
                Sql::List => {
                    client.execute(Request::ListSqlConnections).await?;
                }
                Sql::Get { id } => document(&get_sql(&client, &id).await?, client.json)?,
                Sql::Add => interactive::sql(&client, None).await?,
                Sql::Edit { id } => {
                    let connection = get_sql(&client, &id).await?;
                    interactive::sql(&client, Some(connection)).await?;
                }
                Sql::Save { file, secret } => {
                    client
                        .execute(Request::SaveSqlConnection {
                            connection: read_json(&file)?,
                            secret: secret.read("SQL password", false)?,
                        })
                        .await?;
                }
                Sql::Delete { id } => {
                    execute(&client, Request::DeleteSqlConnection { id }, args.yes).await?;
                }
                Sql::Discover { network, targets } => {
                    client
                        .execute(Request::DiscoverSql {
                            include_network: network,
                            targets,
                        })
                        .await?;
                }
                Sql::Probe { id, secret } => {
                    let c = get_sql(&client, &id).await?;
                    client
                        .execute(Request::ProbeSql {
                            server: c.server,
                            port: c.port,
                            auth: c.auth,
                            password: secret.read("SQL password", false)?,
                            connection_id: Some(c.id),
                            trust_server_certificate: c.trust_server_certificate,
                        })
                        .await?;
                }
                Sql::Check { id, secret } => {
                    let c = get_sql(&client, &id).await?;
                    client
                        .execute(Request::CheckSql {
                            server: c.server,
                            port: c.port,
                            auth: c.auth,
                            password: secret.read("SQL password", false)?,
                            connection_id: Some(c.id),
                            trust_server_certificate: c.trust_server_certificate,
                        })
                        .await?;
                }
            }
        }
        Command::Snapshots { action } => {
            let request = match action {
                Snapshots::List { job, database } => match database {
                    Some(database) => Request::ListSqlSnapshots {
                        job_id: job,
                        database,
                    },
                    None => Request::ListSnapshots { job_id: job },
                },
                Snapshots::Files { job, backup_time } => Request::ListFiles {
                    job_id: job,
                    backup_time,
                },
                Snapshots::Window { job, database } => Request::GetSqlRestoreWindow {
                    job_id: job,
                    database,
                },
            };
            client.execute(request).await?;
        }
        Command::Restore { action } => {
            let request = match action {
                Restore::Files {
                    job,
                    backup_time,
                    destination,
                    files,
                    credentials,
                } => Request::Restore {
                    job_id: job,
                    backup_time,
                    destination,
                    files: if files.is_empty() { None } else { Some(files) },
                    dest_credentials: credentials.read()?,
                },
                Restore::Sql {
                    restore_username,
                    restore_password_file,
                    restore_windows,
                    job,
                    database,
                    target_database,
                    target_connection,
                    point,
                } => Request::RestoreSql {
                    restore_credentials: Some(SqlTemporaryCredentials {
                        auth: if restore_windows {
                            SqlAuth::WindowsAccount {
                                username: restore_username,
                            }
                        } else {
                            SqlAuth::SqlLogin {
                                username: restore_username,
                            }
                        },
                        password: Some(match restore_password_file {
                            Some(path) => app_password_file(&path)?,
                            None => rpassword::prompt_password(
                                "Temporary elevated SQL restore password: ",
                            )?,
                        }),
                    }),
                    job_id: job,
                    database,
                    target_database,
                    target_connection_id: target_connection,
                    point: point.value()?,
                },
                Restore::SqlFiles {
                    job,
                    database,
                    destination,
                    point,
                    credentials,
                } => Request::RestoreSqlToFile {
                    job_id: job,
                    database,
                    destination,
                    point: point.value()?,
                    dest_credentials: credentials.read()?,
                },
            };
            execute(&client, request, args.yes).await?;
        }
        Command::Keys { action } => {
            let request = match action {
                Keys::Show { job } => Request::GetEncryptionKey { job_id: job },
                Keys::Generate { job } => Request::GenerateEncryptionKey { job_id: job },
                Keys::Import { job, secret } => Request::ImportEncryptionKey {
                    job_id: job,
                    key: secret.read("Base64 encryption key", true)?.unwrap(),
                },
                Keys::Clear { job } => Request::ClearEncryptionKey { job_id: job },
            };
            execute(&client, request, args.yes).await?;
        }
        Command::Notifications { action } => match action {
            Notifications::Show => {
                client.execute(Request::GetNotifications).await?;
            }
            Notifications::Configure => interactive::notifications(&client).await?,
            Notifications::Save {
                file,
                smtp_password_file,
                webhook_url_file,
            } => {
                client
                    .execute(Request::SaveNotifications {
                        settings: read_json(&file)?,
                        smtp_password: smtp_password_file
                            .as_deref()
                            .map(read_secret)
                            .transpose()?,
                        webhook_url: webhook_url_file.as_deref().map(read_secret).transpose()?,
                    })
                    .await?;
            }
            Notifications::Test { channel } => {
                client
                    .execute(Request::TestNotification {
                        channel: match channel {
                            Channel::Email => NotifyChannel::Email,
                            Channel::Webhook => NotifyChannel::Webhook,
                        },
                    })
                    .await?;
            }
        },
        Command::Metrics { action } => match action {
            Metrics::Show => {
                client.execute(Request::GetMetrics).await?;
            }
            Metrics::Configure => interactive::metrics(&client).await?,
            Metrics::Save { file } => {
                client
                    .execute(Request::SaveMetrics {
                        settings: read_json(&file)?,
                    })
                    .await?;
            }
        },
        Command::Relay => {
            client.execute(Request::ListRelayAgents).await?;
        }
        Command::Services { action } => match action {
            Services::List => {
                client.execute(Request::ListRelayAgents).await?;
            }
            Services::Setup => {
                client.execute(Request::GetBackupServiceSetup).await?;
            }
            Services::Show { name } => {
                client
                    .execute(Request::GetBackupServiceConfig { name })
                    .await?;
            }
            Services::Configure {
                name,
                writer_identities,
            } => {
                client
                    .execute(Request::ConfigureBackupService {
                        name,
                        writer_identities,
                    })
                    .await?;
            }
            Services::Unlink { name } => {
                execute(&client, Request::RemoveBackupService { name }, args.yes).await?;
            }
            Services::Enroll { name, controller } => {
                if !client.reveal {
                    bail!("Enrollment credentials are private. Use --reveal explicitly, or download a private enrollment file from the web/desktop Backup Services page");
                }
                if args.yes || interactive::confirm("Create and display this private service enrollment? Save only the view.enrollment object to a private file")? {
                    client.execute(Request::EnrollBackupService{name,controller,confirmed:true}).await?;
                }
            }
        },
        Command::EngineService { action } => engine_service(action)?,
        Command::Web { args } => sibling("pbsgui-config", args)?,
        Command::Request { file } => {
            execute(&client, read_json(&file)?, args.yes).await?;
        }
    }
    if client.token.is_some() {
        let _ = client.query(Request::AuthLogout).await;
    }
    Ok(())
}

fn configuration_data(path: &Path) -> anyhow::Result<String> {
    anyhow::ensure!(
        std::fs::metadata(path)?.len() <= 24 * 1024 * 1024,
        "Configuration backup file exceeds 24 MiB"
    );
    Ok(std::fs::read_to_string(path)?)
}
fn app_password_file(path: &Path) -> anyhow::Result<String> {
    let bytes = std::fs::read(path)?;
    if bytes.len() > 1024 {
        bail!("Password file is too large");
    }
    Ok(String::from_utf8(bytes)?
        .trim_end_matches(['\r', '\n'])
        .to_string())
}
fn app_prompt(label: &str) -> anyhow::Result<String> {
    if !io::stdin().is_terminal() {
        bail!("Supply --username and --password-file for unattended application sign-in");
    }
    print!("{label}: ");
    io::stdout().flush()?;
    let mut value = String::new();
    io::stdin().read_line(&mut value)?;
    Ok(value.trim().to_string())
}
async fn app_login(
    client: &mut Client,
    username: Option<String>,
    password_file: Option<std::path::PathBuf>,
    key_file: Option<std::path::PathBuf>,
) -> anyhow::Result<()> {
    let initialized = match client.query(Request::AuthStatus).await? {
        Reply::AuthStatus { initialized } => initialized,
        _ => bail!("Engine does not support application accounts; install matching components"),
    };
    let key = if initialized {
        None
    } else {
        eprintln!("Initial setup: enter the access key, then create the master administrator. Run pbsgui-cli bootstrap-key locally if no web access key exists.");
        let key = match key_file {
            Some(path) => app_password_file(&path)?,
            None => hidden("Initial access key")?.context("Access key required")?,
        };
        client
            .query(Request::AuthUnlock { key: key.clone() })
            .await?;
        Some(key)
    };
    let name = match username {
        Some(name) => name,
        None => app_prompt("Application username")?,
    };
    let prompted = password_file.is_none();
    let password = match password_file {
        Some(path) => app_password_file(&path)?,
        None => {
            hidden("Application password (12+ bytes for setup)")?.context("Password required")?
        }
    };
    if !initialized
        && prompted
        && hidden("Confirm master administrator password")?.as_deref() != Some(password.as_str())
    {
        bail!("Passwords did not match");
    }
    let request = if let Some(key) = key {
        Request::AuthBootstrap {
            key,
            username: name.clone(),
            password,
        }
    } else {
        Request::AuthLogin {
            username: name.clone(),
            password,
        }
    };
    let mut reply = client.query(request).await?;
    while let Reply::ProxmoxAuth { view } = &reply {
        let challenge = view["challenge"]
            .as_str()
            .context("Unexpected Proxmox authentication response")?
            .to_owned();
        let password = hidden("Proxmox MFA response (totp:123456 or recovery:CODE)")?
            .context("MFA required")?;
        reply = client
            .query(Request::AuthProxmox {
                username: name.clone(),
                password,
                challenge: Some(challenge),
            })
            .await?;
    }
    match reply {
        Reply::AuthSession { token, user, .. } => {
            client.token = Some(token);
            eprintln!("Signed in as {} ({:?})", user.username, user.role);
        }
        _ => bail!("Engine did not confirm application sign-in"),
    };
    Ok(())
}

impl Secret {
    pub fn read(&self, label: &str, required: bool) -> anyhow::Result<Option<String>> {
        let value = if let Some(path) = &self.secret_file {
            Some(read_secret(path)?)
        } else if self.prompt_secret {
            hidden(label)?
        } else {
            None
        };
        if required && value.is_none() {
            bail!("supply --secret-file or --prompt-secret for {label}");
        }
        Ok(value)
    }
}

impl Point {
    pub fn value(self) -> anyhow::Result<SqlRestorePoint> {
        match (self.backup_time, self.unix_time) {
            (Some(backup_time), None) if backup_time > 0 => {
                Ok(SqlRestorePoint::Full { backup_time })
            }
            (None, Some(unix_time)) if unix_time > 0 => {
                Ok(SqlRestorePoint::PointInTime { unix_time })
            }
            _ => bail!("choose one positive --backup-time or --unix-time"),
        }
    }
}

impl DestinationCredentials {
    pub fn read(self) -> anyhow::Result<Option<DestCredentials>> {
        let password = self
            .secret
            .read("Destination password", self.destination_user.is_some())?;
        match (self.destination_user, password) {
            (Some(username), Some(password)) => Ok(Some(DestCredentials { username, password })),
            (None, None) => Ok(None),
            _ => bail!("destination credentials require both --destination-user and a secret"),
        }
    }
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> anyhow::Result<T> {
    let text = read_text(path)?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|error| {
        anyhow::anyhow!(
            "invalid JSON input/schema at line {}, column {}; see the CLI guide",
            error.line(),
            error.column()
        )
    })
}

fn read_text(path: &Path) -> anyhow::Result<String> {
    let mut text = String::new();
    if path == Path::new("-") {
        io::stdin().read_to_string(&mut text)?;
    } else {
        text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    }
    Ok(text)
}

fn read_secret(path: &Path) -> anyhow::Result<String> {
    let value = read_text(path)?
        .trim_start_matches('\u{feff}')
        .trim_end_matches(['\r', '\n'])
        .to_string();
    if value.is_empty() || value.contains(['\r', '\n']) {
        bail!("secret input must contain one nonempty line");
    }
    Ok(value)
}

pub(crate) fn hidden(label: &str) -> anyhow::Result<Option<String>> {
    if !io::stdin().is_terminal() {
        bail!("hidden input requires a terminal; use a secret file or stdin for scripts");
    }
    let value = rpassword::prompt_password(format!("{label} (blank leaves empty): "))?;
    Ok(if value.is_empty() { None } else { Some(value) })
}

pub(crate) fn document(value: &impl serde::Serialize, json: bool) -> anyhow::Result<()> {
    let text = if json {
        serde_json::to_string(value)?
    } else {
        serde_json::to_string_pretty(value)?
    };
    writeln!(io::stdout().lock(), "{text}")?;
    Ok(())
}

pub fn destructive(request: &Request) -> bool {
    matches!(
        request,
        Request::DeleteJob { .. }
            | Request::RemoveBackupService { .. }
            | Request::DeletePbsServer { .. }
            | Request::DeleteSqlConnection { .. }
            | Request::Restore { .. }
            | Request::RestoreSql { .. }
            | Request::RestoreSqlToFile { .. }
            | Request::RestoreConfiguration { .. }
            | Request::TrustProxmoxCertificate { .. }
            | Request::SaveTlsSettings { .. }
            | Request::InstallUpdate
            | Request::ClearEncryptionKey { .. }
            | Request::ImportEncryptionKey { .. }
    )
}

pub(crate) async fn execute(client: &Client, request: Request, yes: bool) -> anyhow::Result<Reply> {
    match &request {
        Request::Restore { destination, .. } | Request::RestoreSqlToFile { destination, .. }
            if !std::path::Path::new(destination).is_absolute() =>
        {
            bail!("restore destination must be an absolute path on this server")
        }
        Request::RestoreSql {
            target_database, ..
        } if target_database.trim().is_empty() => bail!("target database cannot be empty"),
        _ => {}
    }
    if matches!(request, Request::GenerateEncryptionKey { .. }) && !client.reveal {
        bail!("key generation requires --reveal: the engine only exports a new key once; store it securely");
    }
    if destructive(&request) && !yes {
        if !io::stdin().is_terminal() {
            bail!("this operation requires --yes in scripts; no request was sent");
        }
        let message = match &request {
            Request::DeleteJob { id } => format!(
                "Delete job {} and its encryption key? Save a copy of that key first",
                client::safe(id)
            ),
            Request::DeletePbsServer { id } => format!(
                "Delete PBS connection {} and its saved secret?",
                client::safe(id)
            ),
            Request::DeleteSqlConnection { id } => format!(
                "Delete SQL connection {} and its saved secret?",
                client::safe(id)
            ),
            Request::Restore {
                job_id,
                destination,
                ..
            } => format!(
                "Restore job {} into {}? Existing destination files may be overwritten",
                client::safe(job_id),
                client::safe(destination)
            ),
            Request::RestoreSql {
                target_database, ..
            } => format!(
                "Restore WITH REPLACE into database {}? Its current data will be overwritten",
                client::safe(target_database)
            ),
            Request::RestoreSqlToFile { destination, .. } => format!(
                "Write SQL backup files into {}? Existing destination files may be overwritten",
                client::safe(destination)
            ),
            Request::ClearEncryptionKey { job_id } => format!(
                "Delete key for job {}? Old backups need a saved copy of this key",
                client::safe(job_id)
            ),
            Request::ImportEncryptionKey { job_id, .. } => format!(
                "Replace key for job {}? Old backups still require their original key",
                client::safe(job_id)
            ),
            Request::RestoreConfiguration{..}=>"Stage replacement of application configuration and credentials for the next engine restart?".into(),
            Request::TrustProxmoxCertificate{endpoint,..}=>format!("Replace the saved certificate pin for {}?",client::safe(endpoint)),
            Request::SaveTlsSettings { ignore_certificate_errors } => format!("Set global Ignore TLS certificate errors to {ignore_certificate_errors}?"),
            Request::InstallUpdate => "Install the downloaded application update and restart PBSGui services?".into(),
            _ => unreachable!("destructive requests handled above"),
        };
        if !interactive::confirm(&message)? {
            bail!("cancelled; no request was sent");
        }
    }
    client.execute(request).await
}

pub(crate) async fn get_job(client: &Client, id: &str) -> anyhow::Result<Job> {
    match client.query(Request::ListJobs).await? {
        Reply::Jobs { jobs } => jobs
            .into_iter()
            .find(|j| j.id == id)
            .with_context(|| format!("job {} not found", client::safe(id))),
        _ => bail!("engine did not return jobs"),
    }
}
pub(crate) async fn get_pbs(client: &Client, id: &str) -> anyhow::Result<PbsServer> {
    match client.query(Request::ListPbsServers).await? {
        Reply::PbsServers { servers } => servers
            .into_iter()
            .find(|s| s.id == id)
            .with_context(|| format!("PBS server {} not found", client::safe(id))),
        _ => bail!("engine did not return PBS servers"),
    }
}
pub(crate) async fn get_sql(client: &Client, id: &str) -> anyhow::Result<SqlConnection> {
    match client.query(Request::ListSqlConnections).await? {
        Reply::SqlConnections { connections } => connections
            .into_iter()
            .find(|c| c.id == id)
            .with_context(|| format!("SQL connection {} not found", client::safe(id))),
        _ => bail!("engine did not return SQL connections"),
    }
}

pub(crate) fn sibling(name: &str, args: Vec<std::ffi::OsString>) -> anyhow::Result<()> {
    let binary =
        std::env::current_exe()?.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    let status = std::process::Command::new(&binary)
        .args(args)
        .status()
        .with_context(|| {
            format!(
                "launch {}; keep the package binaries together",
                binary.display()
            )
        })?;
    if !status.success() {
        bail!("{name} returned {status}");
    }
    Ok(())
}

pub(crate) fn engine_service(action: ServiceAction) -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        if matches!(action, ServiceAction::Install | ServiceAction::Uninstall) {
            return sibling(
                "pbsgui-engine",
                vec![
                    "service".into(),
                    if matches!(action, ServiceAction::Install) {
                        "install"
                    } else {
                        "uninstall"
                    }
                    .into(),
                ],
            );
        }
        use windows_service::{
            service::{ServiceAccess, ServiceState},
            service_manager::{ServiceManager, ServiceManagerAccess},
        };
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
        let access = ServiceAccess::QUERY_STATUS
            | match action {
                ServiceAction::Start => ServiceAccess::START,
                ServiceAction::Stop => ServiceAccess::STOP,
                ServiceAction::Restart => ServiceAccess::START | ServiceAccess::STOP,
                _ => ServiceAccess::empty(),
            };
        let service = manager.open_service("pbsgui-engine", access)?;
        let wait = |desired: ServiceState| -> anyhow::Result<()> {
            for _ in 0..150 {
                let state = service.query_status()?.current_state;
                if state == desired {
                    return Ok(());
                }
                if desired == ServiceState::Running && state == ServiceState::Stopped {
                    bail!("engine stopped during startup");
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            bail!("engine service did not reach {desired:?} within 30 seconds");
        };
        if matches!(action, ServiceAction::Stop | ServiceAction::Restart) {
            let state = service.query_status()?.current_state;
            if state != ServiceState::Stopped {
                if state != ServiceState::StopPending {
                    service.stop()?;
                }
                wait(ServiceState::Stopped)?;
            }
        }
        if matches!(action, ServiceAction::Start | ServiceAction::Restart)
            && service.query_status()?.current_state != ServiceState::Running
        {
            service.start::<&str>(&[])?;
            wait(ServiceState::Running)?;
        }
        println!(
            "Backup engine service: {:?}",
            service.query_status()?.current_state
        );
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = action;
        bail!("engine service management is available on Windows only")
    }
}

fn pbsgui_core_config_key() -> anyhow::Result<()> {
    println!(
        "Initial access key: {}",
        pbsgui_ipc::accounts::Store::machine().setup_key()?
    );
    Ok(())
}
