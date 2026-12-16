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
    let args = Cli::parse();
    let client = Client {
        socket: args.socket,
        json: args.json,
        reveal: args.reveal,
        timeout: args.timeout,
    };
    let command = args.command.unwrap_or(Command::Interactive);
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
        Command::Sql { action } => match action {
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
        },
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
                    job,
                    database,
                    target_database,
                    target_connection,
                    point,
                } => Request::RestoreSql {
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
        Command::EngineService { action } => engine_service(action)?,
        Command::Web { args } => sibling("pbsgui-config", args)?,
        Command::Request { file } => {
            execute(&client, read_json(&file)?, args.yes).await?;
        }
    }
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
    let value = rpassword::prompt_password(format!("{label} (blank keeps stored value): "))?;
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
            | Request::DeletePbsServer { .. }
            | Request::DeleteSqlConnection { .. }
            | Request::Restore { .. }
            | Request::RestoreSql { .. }
            | Request::RestoreSqlToFile { .. }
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
