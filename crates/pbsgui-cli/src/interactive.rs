use crate::{
    client::{safe, Client},
    document, engine_service, execute, get_pbs, get_sql, hidden, read_json, sibling,
};
use anyhow::{bail, Context};
use pbsgui_ipc::*;
use std::io::{self, Write};

fn ask(label: &str, current: &str) -> anyhow::Result<String> {
    print!("{label} [{}]: ", safe(current));
    io::stdout().flush()?;
    let mut line = String::new();
    if io::stdin().read_line(&mut line)? == 0 {
        bail!("input closed; form not saved");
    }
    let value = line.trim();
    if value == ":back" {
        bail!("cancelled; form not saved");
    }
    Ok(match value {
        "" => current.to_string(),
        "-" => String::new(),
        _ => value.to_string(),
    })
}

fn required(label: &str, current: &str) -> anyhow::Result<String> {
    let value = ask(label, current)?;
    if value.is_empty() {
        bail!("{label} is required");
    }
    Ok(value)
}

fn yes(label: &str, current: bool) -> anyhow::Result<bool> {
    match ask(label, if current { "yes" } else { "no" })?
        .to_lowercase()
        .as_str()
    {
        "yes" | "y" => Ok(true),
        "no" | "n" => Ok(false),
        _ => bail!("enter yes or no"),
    }
}

pub(crate) fn confirm(label: &str) -> anyhow::Result<bool> {
    yes(label, false)
}

fn number(label: &str, current: u64, min: u64, max: u64) -> anyhow::Result<u64> {
    let value: u64 = ask(label, &current.to_string())?
        .parse()
        .context("enter a whole number")?;
    if !(min..=max).contains(&value) {
        bail!("{label} must be between {min} and {max}");
    }
    Ok(value)
}

fn lines(label: &str, current: &[String]) -> anyhow::Result<Vec<String>> {
    println!("{label}: one per line; blank finishes, first blank keeps current, '-' clears.");
    if !current.is_empty() {
        document(&current, false)?;
    }
    let mut result = Vec::new();
    loop {
        print!("> ");
        io::stdout().flush()?;
        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 {
            bail!("input closed; form not saved");
        }
        let value = line.trim();
        if value == ":back" {
            bail!("cancelled; form not saved");
        }
        if value.is_empty() {
            return Ok(if result.is_empty() {
                current.to_vec()
            } else {
                result
            });
        }
        if value == "-" && result.is_empty() {
            return Ok(Vec::new());
        }
        result.push(value.to_string());
    }
}

fn select(label: &str, rows: &[(String, String)], current: &str) -> anyhow::Result<String> {
    if rows.is_empty() {
        bail!("no {label} configured; create a connection first");
    }
    for (i, (id, name)) in rows.iter().enumerate() {
        println!("{}  {} ({})", i + 1, safe(name), safe(id));
    }
    let default = rows.iter().position(|(id, _)| id == current).unwrap_or(0) + 1;
    let selection = ask(label, &default.to_string())?;
    if let Ok(index) = selection.parse::<usize>() {
        if let Some((id, _)) = index.checked_sub(1).and_then(|i| rows.get(i)) {
            return Ok(id.clone());
        }
    }
    if rows.iter().any(|(id, _)| id == &selection) {
        return Ok(selection);
    }
    bail!("select a listed number or id")
}

fn paths(values: Vec<String>) -> anyhow::Result<Vec<String>> {
    if values.is_empty()
        || values
            .iter()
            .any(|p| !std::path::Path::new(p).is_absolute())
    {
        bail!("enter absolute paths on the backup server (drive/UNC paths on Windows)");
    }
    Ok(values)
}

pub(crate) fn schedule(current: Option<&Schedule>) -> anyhow::Result<Schedule> {
    let default = match current {
        Some(Schedule::Interval { .. }) => 1,
        Some(Schedule::Daily { .. }) => 2,
        Some(Schedule::Weekly { .. }) => 3,
        Some(Schedule::Monthly { .. }) => 4,
        _ => 0,
    };
    println!("Schedule: 0 Manual  1 Interval  2 Daily  3 Weekly  4 Monthly (server local time)");
    let kind = number("Schedule", default, 0, 4)?;
    if kind == 0 {
        return Ok(Schedule::Manual);
    }
    if kind == 1 {
        let minutes = if let Some(Schedule::Interval { minutes }) = current {
            *minutes
        } else {
            1440
        };
        return Ok(Schedule::Interval {
            minutes: number("Interval minutes", minutes.into(), 1, u32::MAX.into())? as u32,
        });
    }
    let (hour, minute) = match current {
        Some(
            Schedule::Daily { hour, minute }
            | Schedule::Weekly { hour, minute, .. }
            | Schedule::Monthly { hour, minute, .. },
        ) => (*hour, *minute),
        _ => (2, 0),
    };
    let hour = number("Hour (0–23)", hour.into(), 0, 23)? as u8;
    let minute = number("Minute (0–59)", minute.into(), 0, 59)? as u8;
    Ok(match kind {
        2 => Schedule::Daily { hour, minute },
        3 => {
            let default = match current {
                Some(Schedule::Weekly { days, .. }) => {
                    days.iter().map(u8::to_string).collect::<Vec<_>>().join(",")
                }
                _ => "1,2,3,4,5".into(),
            };
            let value = required(
                "Weekdays, comma separated (0 Sunday through 6 Saturday)",
                &default,
            )?;
            let mut days: Vec<u8> = value
                .split(',')
                .map(|v| v.trim().parse())
                .collect::<Result<_, _>>()?;
            if days.is_empty() || days.iter().any(|d| *d > 6) {
                bail!("weekdays must be in 0–6");
            }
            days.sort();
            days.dedup();
            Schedule::Weekly { days, hour, minute }
        }
        _ => {
            let day = if let Some(Schedule::Monthly { day, .. }) = current {
                *day
            } else {
                1
            };
            Schedule::Monthly {
                day: number("Day of month", day.into(), 1, 31)? as u8,
                hour,
                minute,
            }
        }
    })
}

pub(crate) async fn job(client: &Client, existing: Option<Job>) -> anyhow::Result<()> {
    println!("Job wizard. Enter retains a value; '-' clears an optional value. No settings are saved until confirmation.");
    let mut job = existing.unwrap_or_else(|| Job {
        id: uuid::Uuid::new_v4().to_string(),
        name: String::new(),
        source: JobSource::Files {
            sources: Vec::new(),
            excludes: Vec::new(),
            change_detection: false,
        },
        destination: JobDestination::Pbs {
            server_id: String::new(),
            backup_id: String::new(),
        },
        schedule: Schedule::Manual,
        last_run: None,
        last_status: None,
        encrypted: false,
        compress: true,
    });
    job.name = required("Job name", &job.name)?;
    println!("Source: 1 Files and folders  2 SQL databases  3 PBSGui configuration (Admin)");
    let kind = number(
        "Source",
        if matches!(job.source, JobSource::Sql { .. }) {
            2
        } else if matches!(job.source, JobSource::Configuration) {
            3
        } else {
            1
        },
        1,
        3,
    )?;
    job.source = if kind == 3 {
        JobSource::Configuration
    } else if kind == 1 {
        let (sources, excludes, change_detection) = match &job.source {
            JobSource::Files {
                sources,
                excludes,
                change_detection,
            } => (sources.clone(), excludes.clone(), *change_detection),
            _ => (vec![], vec![], false),
        };
        JobSource::Files {
            sources: paths(lines("Source paths", &sources)?)?,
            excludes: lines("Exclude globs", &excludes)?,
            change_detection: yes("Skip unchanged sources?", change_detection)?,
        }
    } else {
        let connections = match client.query(Request::ListSqlConnections).await? {
            Reply::SqlConnections { connections } => connections,
            _ => bail!("engine did not return SQL connections"),
        };
        let (current_id, databases, protection) = match &job.source {
            JobSource::Sql {
                connection_id,
                databases,
                protection,
            } => (
                connection_id.clone(),
                databases.clone(),
                Some(protection.clone()),
            ),
            _ => (String::new(), Vec::new(), None),
        };
        let connection_id = select(
            "SQL connection",
            &connections
                .iter()
                .map(|c| (c.id.clone(), c.name.clone()))
                .collect::<Vec<_>>(),
            &current_id,
        )?;
        if yes("Probe available databases?", true)? {
            let c = connections.iter().find(|c| c.id == connection_id).unwrap();
            match client
                .query(Request::ProbeSql {
                    server: c.server.clone(),
                    port: c.port,
                    auth: c.auth.clone(),
                    password: None,
                    trust_server_certificate: c.trust_server_certificate.clone(),
                    connection_id: Some(c.id.clone()),
                })
                .await
            {
                Ok(reply) => client.display(&reply)?,
                Err(error) => println!(
                    "Probe failed: {}. You can enter database names below.",
                    safe(&error.to_string())
                ),
            }
        }
        let databases = lines("Database names", &databases)?;
        if databases.is_empty() {
            bail!("select at least one database");
        }
        println!("Protection: 1 Point in time  2 Full restore points  3 Secondary copy");
        let default = match protection {
            Some(SqlProtection::PointInTime { .. }) => 1,
            Some(SqlProtection::SecondaryCopy { .. }) => 3,
            _ => 2,
        };
        let choice = number("Protection", default, 1, 3)?;
        let old_schedule = match &protection {
            Some(SqlProtection::PointInTime { full, .. }) => Some(full),
            Some(
                SqlProtection::DailyRestorePoints { schedule }
                | SqlProtection::SecondaryCopy { schedule },
            ) => Some(schedule),
            _ => None,
        };
        let schedule = schedule(old_schedule)?;
        let protection = match choice {
            1 => {
                let old = match protection {
                    Some(SqlProtection::PointInTime {
                        log_interval_minutes,
                        ..
                    }) => log_interval_minutes,
                    _ => 15,
                };
                SqlProtection::PointInTime {
                    full: schedule,
                    log_interval_minutes: number("Log interval minutes", old.into(), 1, 10080)?
                        as u32,
                }
            }
            2 => SqlProtection::DailyRestorePoints { schedule },
            _ => SqlProtection::SecondaryCopy { schedule },
        };
        JobSource::Sql {
            connection_id,
            databases,
            protection,
        }
    };
    let folder = if kind == 2 {
        println!("Destination: 1 PBS server  2 Local/UNC folder");
        number(
            "Destination",
            if matches!(job.destination, JobDestination::Folder { .. }) {
                2
            } else {
                1
            },
            1,
            2,
        )? == 2
    } else {
        false
    };
    job.destination = if folder {
        let old = match &job.destination {
            JobDestination::Folder { path } => path.as_str(),
            _ => "",
        };
        JobDestination::Folder {
            path: paths(vec![required("Destination folder", old)?])?.remove(0),
        }
    } else {
        let servers = match client.query(Request::ListPbsServers).await? {
            Reply::PbsServers { servers } => servers,
            _ => bail!("engine did not return PBS servers"),
        };
        let (old, backup_id) = match &job.destination {
            JobDestination::Pbs {
                server_id,
                backup_id,
            } => (server_id.as_str(), backup_id.clone()),
            _ => ("", String::new()),
        };
        let server_id = select(
            "PBS server",
            &servers
                .iter()
                .map(|s| (s.id.clone(), s.name.clone()))
                .collect::<Vec<_>>(),
            old,
        )?;
        let suggested: String = job
            .name
            .to_lowercase()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "._-".contains(c) {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        JobDestination::Pbs {
            server_id,
            backup_id: required(
                "Backup group id",
                if backup_id.is_empty() {
                    &suggested
                } else {
                    &backup_id
                },
            )?,
        }
    };
    job.schedule = if kind == 1 {
        schedule(Some(&job.schedule))?
    } else {
        Schedule::Manual
    };
    job.compress = yes("Compress backup?", job.compress)?;
    job.encrypted = if matches!(job.source, JobSource::Configuration) {
        false
    } else {
        yes("Encrypt backup?", job.encrypted)?
    };
    document(&job, false)?;
    if !confirm("Save this job?")? {
        return Ok(());
    }
    if job.encrypted {
        match client
            .query(Request::GetEncryptionKey {
                job_id: job.id.clone(),
            })
            .await?
        {
            Reply::EncryptionKey { info: None } => {
                if !confirm("Generate and display a new key ONCE now? Copy it into a password manager before continuing")? { bail!("job not saved; import an existing key or allow key generation"); }
                let mut reveal = client.clone();
                reveal.reveal = true;
                reveal
                    .execute(Request::GenerateEncryptionKey {
                        job_id: job.id.clone(),
                    })
                    .await?;
                if !confirm("Have you stored the key securely? Save the job?")? {
                    return Ok(());
                }
            }
            Reply::EncryptionKey { info: Some(_) } => {}
            _ => bail!("engine did not return key status"),
        }
    }
    if matches!(job.source, JobSource::Configuration) {
        let password = crate::hidden("Recovery password (blank keeps an existing job's password)")?
            .filter(|v| !v.is_empty());
        if let Some(password) = &password {
            anyhow::ensure!(
                crate::hidden("Confirm recovery password")?.as_deref() == Some(password.as_str()),
                "Recovery passwords do not match"
            );
        }
        client
            .execute(Request::SaveConfigurationJob { job, password })
            .await?;
    } else {
        client.execute(Request::SaveJob { job }).await?;
    }
    Ok(())
}

pub(crate) async fn pbs(client: &Client, existing: Option<PbsServer>) -> anyhow::Result<()> {
    let is_new = existing.is_none();
    let mut server = existing.unwrap_or_else(|| PbsServer {
        id: uuid::Uuid::new_v4().to_string(),
        name: String::new(),
        repository: String::new(),
        fingerprint: String::new(),
    });
    server.name = required("Connection name", &server.name)?;
    let guided = yes(
        "Use guided PBS setup? (no = Advanced repository entry)",
        true,
    )?;
    let secret = if guided {
        let parsed = if is_new {
            None
        } else {
            match client
                .query(Request::ParsePbsRepository {
                    repository: server.repository.clone(),
                })
                .await
            {
                Ok(Reply::PbsRepositoryParts {
                    connection,
                    datastore,
                    namespace,
                }) => Some((connection, datastore, namespace)),
                _ => None,
            }
        };
        let mut connection = parsed
            .as_ref()
            .map(|value| value.0.clone())
            .unwrap_or(PbsSetup {
                host: String::new(),
                port: 8007,
                username: String::new(),
                realm: "pbs".into(),
                token_name: "pbsgui".into(),
            });
        connection.host = required("PBS hostname or IP", &connection.host)?;
        connection.port = number("PBS HTTPS port", connection.port.into(), 1, 65535)? as u16;
        connection.username = required("API token user", &connection.username)?;
        connection.realm = required(
            "Realm (pbs, pam or your configured realm)",
            &connection.realm,
        )?;
        connection.token_name = required("API token name", &connection.token_name)?;
        let certificate = match client
            .query(Request::PreviewPbsCertificate {
                host: connection.host.clone(),
                port: connection.port,
            })
            .await?
        {
            Reply::PbsCertificatePreview { certificate } => certificate,
            _ => bail!("Engine returned no PBS certificate"),
        };
        document(&certificate, false)?;
        if !confirm("Compare this fingerprint with PBS, then accept this exact certificate?")? {
            bail!("Certificate not accepted; connection unchanged");
        }
        server.fingerprint = certificate.sha256;
        let secret =
            hidden("API token secret (blank keeps the saved secret for the same server/identity)")?;
        if secret.is_none() && parsed.as_ref().is_none_or(|value| value.0 != connection) {
            bail!("Enter the token secret for this server and token identity");
        }
        let response = client
            .query(Request::BrowsePbs {
                connection: connection.clone(),
                fingerprint: server.fingerprint.clone(),
                secret: secret.clone(),
                server_id: (!is_new).then(|| server.id.clone()),
                datastore: None,
            })
            .await?;
        let (stores, mut namespaces, selected, mut warnings) = match response {
            Reply::PbsBrowse {
                datastores,
                namespaces,
                selected_datastore,
                warnings,
            } => (datastores, namespaces, selected_datastore, warnings),
            _ => bail!("Engine returned no PBS destinations"),
        };
        let prior_store = parsed.as_ref().map(|value| value.1.as_str()).unwrap_or("");
        let datastore = if !stores.is_empty() && yes("Select a listed datastore?", true)? {
            select(
                "PBS datastore",
                &stores
                    .into_iter()
                    .map(|name| (name.clone(), name))
                    .collect::<Vec<_>>(),
                prior_store,
            )?
        } else {
            required("Datastore name", prior_store)?
        };
        if selected.as_deref() != Some(datastore.as_str()) {
            if let Reply::PbsBrowse {
                namespaces: values,
                warnings: notes,
                ..
            } = client
                .query(Request::BrowsePbs {
                    connection: connection.clone(),
                    fingerprint: server.fingerprint.clone(),
                    secret: secret.clone(),
                    server_id: (!is_new).then(|| server.id.clone()),
                    datastore: Some(datastore.clone()),
                })
                .await?
            {
                namespaces = values;
                warnings = notes;
            }
        }
        for warning in warnings {
            println!("{}", safe(&warning));
        }
        let previous = parsed
            .as_ref()
            .and_then(|value| value.2.as_deref())
            .unwrap_or("");
        let namespace = if !namespaces.is_empty() && yes("Select a listed namespace?", true)? {
            select(
                "PBS namespace",
                &namespaces
                    .into_iter()
                    .map(|name| {
                        (
                            name.clone(),
                            if name.is_empty() {
                                "Root namespace".into()
                            } else {
                                name
                            },
                        )
                    })
                    .collect::<Vec<_>>(),
                previous,
            )?
        } else {
            ask("Namespace (blank root; '-' clears)", previous)?
        };
        let host = connection
            .host
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']');
        let host = if host.contains(':') {
            format!("[{host}]")
        } else {
            host.to_string()
        };
        server.repository = format!(
            "{}@{}!{}@{}:{}:{}{}",
            connection.username,
            connection.realm,
            connection.token_name,
            host,
            connection.port,
            datastore,
            if namespace.is_empty() {
                String::new()
            } else {
                format!("/{namespace}")
            }
        );
        secret
    } else {
        server.repository = required(
            "PBS repository (user@realm!token@host:8007:datastore)",
            &server.repository,
        )?;
        server.fingerprint = required("TLS SHA-256 fingerprint", &server.fingerprint)?;
        hidden("PBS token secret")?
    };
    if is_new && secret.is_none() {
        bail!("a new PBS connection needs its token secret");
    }
    if confirm("Save PBS connection?")? {
        if guided {
            client
                .execute(Request::TestPbsServer {
                    server: server.clone(),
                    secret: secret.clone(),
                })
                .await?;
        }
        client
            .execute(Request::SavePbsServer { server, secret })
            .await?;
    }
    Ok(())
}

pub(crate) async fn sql(client: &Client, existing: Option<SqlConnection>) -> anyhow::Result<()> {
    let is_new = existing.is_none();
    let mut c = existing.unwrap_or_else(|| SqlConnection {
        staging: None,
        replicas: Vec::new(),
        id: uuid::Uuid::new_v4().to_string(),
        name: String::new(),
        server: String::new(),
        port: None,
        auth: SqlAuth::Integrated,
        failover_cluster: false,
        relay_agent: None,
        trust_server_certificate: None,
    });
    c.name = required("Connection name", &c.name)?;
    c.server = required("SQL server / HOST\\INSTANCE", &c.server)?;
    let port = ask(
        "TCP port (blank auto-detect, '-' clears)",
        &c.port.map(|p| p.to_string()).unwrap_or_default(),
    )?;
    c.port = if port.is_empty() {
        None
    } else {
        let port: u16 = port.parse()?;
        if port == 0 {
            bail!("port must be 1–65535");
        }
        Some(port)
    };
    let (auth, username) = match &c.auth {
        SqlAuth::Integrated => (1, ""),
        SqlAuth::SqlLogin { username } => (2, username.as_str()),
        SqlAuth::WindowsAccount { username } => (3, username.as_str()),
        SqlAuth::AzureAd { username } => (4, username.as_str()),
    };
    println!(
        "Authentication: 1 Engine service identity  2 SQL login  3 Windows account  4 Entra token"
    );
    let auth = number("Authentication", auth, 1, 4)?;
    c.auth = if auth == 1 {
        SqlAuth::Integrated
    } else {
        let username = required("Username", username)?;
        match auth {
            2 => SqlAuth::SqlLogin { username },
            3 => SqlAuth::WindowsAccount { username },
            _ => SqlAuth::AzureAd { username },
        }
    };
    let secret = if auth == 1 {
        None
    } else {
        hidden("SQL password / Entra token")?
    };
    if is_new && auth != 1 && secret.is_none() {
        bail!("a new login needs its secret");
    }
    if yes(
        "Trust a previewed server certificate even if it is invalid?",
        c.trust_server_certificate.is_some(),
    )? {
        let certificate = match client
            .query(Request::PreviewSqlCertificate {
                server: c.server.clone(),
                port: c.port,
            })
            .await?
        {
            Reply::SqlCertificatePreview { certificate } => certificate,
            _ => bail!("Engine returned no SQL certificate"),
        };
        println!("SQL certificate for {}:{}\nSubject: {}\nIssuer: {}\nValid from: {}\nValid until: {}\nNames: {}\nSHA-256: {}\n{}",certificate.server,certificate.port,certificate.subject,certificate.issuer,certificate.not_before,certificate.not_after,certificate.dns_names.join(", "),certificate.sha256,certificate.pem);
        if !confirm("Accept this exact certificate without CA, hostname or date validation?")? {
            bail!("Certificate was not accepted; connection unchanged");
        }
        c.trust_server_certificate = Some(pbsgui_ipc::SqlCertificateTrust {
            sha256: certificate.sha256,
        });
    } else {
        c.trust_server_certificate = None;
    }
    c.failover_cluster = yes("Failover Cluster Instance?", c.failover_cluster)?;
    let relay = ask(
        "Relay agent (blank none, '-' clears)",
        c.relay_agent.as_deref().unwrap_or(""),
    )?;
    c.relay_agent = if relay.is_empty() { None } else { Some(relay) };
    if yes("Configure native backup staging?", c.staging.is_some())? {
        c.staging = Some(staging(c.staging.take())?);
    }
    if confirm("Save SQL connection?")? {
        client
            .execute(Request::SaveSqlConnection {
                connection: c,
                secret,
            })
            .await?;
    }
    Ok(())
}

fn staging(existing: Option<SqlStaging>) -> anyhow::Result<SqlStaging> {
    let old = existing.unwrap_or(SqlStaging {
        sql_path: String::new(),
        read_path: String::new(),
        databases: vec![],
        log_backups: true,
        follow_primary: true,
        writer_identities: vec![],
    });
    println!("Agent-free remote SQL needs a UNC SQL-visible path on this engine host. Relay connections use the root configured locally by relay staging.");
    Ok(SqlStaging {
        sql_path: required(
            "SQL-visible staging folder (e.g. \\\\DB01\\PBSGuiSqlStaging$)",
            &old.sql_path,
        )?,
        read_path: required(
            "Engine-readable staging folder (e.g. C:\\PBSGuiSqlStaging)",
            &old.read_path,
        )?,
        writer_identities: lines(
            "SQL service/domain computer identities allowed to write",
            &old.writer_identities,
        )?,
        databases: lines("Selected backup databases", &old.databases)?,
        log_backups: yes("Grant transaction-log backup capability?", old.log_backups)?,
        follow_primary: yes(
            "Follow current primary / eligible backup replica?",
            old.follow_primary,
        )?,
    })
}
fn temporary_sql() -> anyhow::Result<SqlTemporaryCredentials> {
    let windows = yes(
        "Use temporary Windows administrator credentials (no = SQL login)?",
        false,
    )?;
    let username = required("Temporary administrator username", "")?;
    let password = hidden("Temporary administrator password")?.context("Password required")?;
    Ok(SqlTemporaryCredentials {
        auth: if windows {
            SqlAuth::WindowsAccount { username }
        } else {
            SqlAuth::SqlLogin { username }
        },
        password: Some(password),
    })
}
async fn review_replica(client: &Client, mut replica: SqlReplica) -> anyhow::Result<SqlReplica> {
    replica.server = required("Replica server", &replica.server)?;
    replica.port = Some(number(
        "Replica TCP port",
        u64::from(replica.port.unwrap_or(1433)),
        1,
        65535,
    )? as u16);
    let relay = ask(
        "Replica relay agent (blank for agent-free UNC)",
        replica.relay_agent.as_deref().unwrap_or(""),
    )?;
    replica.relay_agent = if relay.is_empty() { None } else { Some(relay) };
    if yes(
        "Preview and accept a certificate even if invalid?",
        replica.trust_server_certificate.is_some(),
    )? {
        let Reply::SqlCertificatePreview { certificate } = client
            .query(Request::PreviewSqlCertificate {
                server: replica.server.clone(),
                port: replica.port,
            })
            .await?
        else {
            bail!("Certificate unavailable")
        };
        document(&certificate, false)?;
        anyhow::ensure!(
            confirm("Accept this exact certificate without CA/name/date validation?")?,
            "Certificate was not accepted"
        );
        replica.trust_server_certificate = Some(SqlCertificateTrust {
            sha256: certificate.sha256,
        });
    } else {
        replica.trust_server_certificate = None;
    }
    Ok(replica)
}
pub(crate) async fn sql_credentials(client: &Client, id: Option<String>) -> anyhow::Result<()> {
    let connection = if let Some(id) = id {
        get_sql(client, &id).await?
    } else {
        let Reply::SqlConnections { connections } =
            client.query(Request::ListSqlConnections).await?
        else {
            bail!("No connections")
        };
        let rows = connections
            .into_iter()
            .map(|c| (c.id, c.name))
            .collect::<Vec<_>>();
        get_sql(client, &select("SQL connection", &rows, "")?).await?
    };
    let mut connection = connection;
    connection.staging = Some(staging(connection.staging.take())?);
    let login_name = required("New backup login", "pbsBackupUser")?;
    let windows = yes(
        "Map an existing dedicated Windows runtime account instead of generating a SQL login?",
        false,
    )?;
    let windows_account = if windows {
        Some(required("Existing dedicated Windows account", "")?)
    } else {
        None
    };
    let windows_password = if windows {
        Some(hidden("Dedicated Windows runtime password")?.context("Runtime password required")?)
    } else {
        None
    };
    let stage = connection.staging.as_ref().unwrap();
    let mut plan = SqlProvisionPlan {
        connection: connection.clone(),
        repair_metadata: false,
        login_name,
        windows_account,
        windows_password,
        windows_integrated: false,
        databases: stage.databases.clone(),
        log_backups: stage.log_backups,
    };
    let mut provision = SqlTemporaryCredentials {
        auth: SqlAuth::Integrated,
        password: None,
    };
    println!("Trying the actual invoking Windows user; this is not the engine service identity.");
    loop {
        let reply = client
            .query(Request::SqlProvisionPreview {
                plan: plan.clone(),
                provision: provision.clone(),
            })
            .await;
        let view = match reply {
            Ok(Reply::SqlProvisionPreview { view }) => view,
            Ok(_) => bail!("SQL provisioning preview unavailable"),
            Err(e) => {
                println!("{}", safe(&e.to_string()));
                if !confirm("Try separate temporary administrator credentials?")? {
                    return Err(e);
                }
                provision = temporary_sql()?;
                continue;
            }
        };
        document(&view, false)?;
        if let Some(script) = view["staging_commands"].as_str() {
            println!("\n{script}");
        }
        let missing: Vec<SqlReplica> = serde_json::from_value(view["unreviewed_replicas"].clone())?;
        if !missing.is_empty() {
            println!("Review all discovered endpoints within this single saved connection.");
            for replica in missing {
                plan.connection
                    .replicas
                    .push(review_replica(client, replica).await?);
            }
            continue;
        }
        if plan.databases.is_empty() {
            plan.databases = lines(
                "Choose databases from the displayed available_databases",
                &[],
            )?;
            anyhow::ensure!(!plan.databases.is_empty(), "Select a database");
            plan.connection.staging.as_mut().unwrap().databases = plan.databases.clone();
            continue;
        }
        if view["can_apply"] != true {
            if confirm("Retry using temporary SQL or Windows administrator credentials?")? {
                provision = temporary_sql()?;
                continue;
            }
            bail!("Setup not applied. Resolve permission/login/mixed-mode conflicts using the preview and offline instructions.");
        }
        if confirm("Create this new scoped account and apply only the previewed grants?")? {
            client
                .execute(Request::SqlProvisionApply {
                    plan,
                    provision,
                    preview_token: view["preview_token"]
                        .as_str()
                        .context("No preview token")?
                        .into(),
                    confirmed: true,
                })
                .await?;
        }
        return Ok(());
    }
}

pub(crate) async fn notifications(client: &Client) -> anyhow::Result<()> {
    let mut settings = match client.query(Request::GetNotifications).await? {
        Reply::Notifications { settings, .. } => settings,
        _ => bail!("engine did not return notification settings"),
    };
    settings.on_success = yes("Notify on success?", settings.on_success)?;
    settings.on_failure = yes("Notify on failure?", settings.on_failure)?;
    settings.on_stall = yes("Notify on a stalled SQL log chain?", settings.on_stall)?;
    settings.email.enabled = yes("Enable email?", settings.email.enabled)?;
    let smtp_password = if settings.email.enabled {
        settings.email.host = required("SMTP host", &settings.email.host)?;
        settings.email.port = number("SMTP port", settings.email.port.into(), 1, 65535)? as u16;
        println!("SMTP security: 1 STARTTLS  2 TLS  3 None (trusted relay only)");
        let security = match settings.email.security {
            EmailSecurity::Starttls => 1,
            EmailSecurity::Tls => 2,
            EmailSecurity::None => 3,
        };
        settings.email.security = match number("SMTP security", security, 1, 3)? {
            1 => EmailSecurity::Starttls,
            2 => EmailSecurity::Tls,
            _ => EmailSecurity::None,
        };
        settings.email.username = ask(
            "SMTP username (optional, '-' clears)",
            &settings.email.username,
        )?;
        settings.email.from = required("From address", &settings.email.from)?;
        settings.email.to = lines("Recipient addresses", &settings.email.to)?;
        if settings.email.to.is_empty() {
            bail!("email requires at least one recipient");
        }
        if yes("Set/change SMTP password?", false)? {
            hidden("SMTP password")?
        } else {
            None
        }
    } else {
        None
    };
    settings.webhook.enabled = yes("Enable webhook?", settings.webhook.enabled)?;
    let webhook_url = if settings.webhook.enabled && yes("Set/change webhook URL?", false)? {
        hidden("Webhook URL")?
    } else {
        None
    };
    if confirm("Save notification settings?")? {
        client
            .execute(Request::SaveNotifications {
                settings,
                smtp_password,
                webhook_url,
            })
            .await?;
    }
    Ok(())
}

pub(crate) async fn metrics(client: &Client) -> anyhow::Result<()> {
    let mut settings = match client.query(Request::GetMetrics).await? {
        Reply::Metrics { settings } => settings,
        _ => bail!("engine did not return metrics settings"),
    };
    println!("Metrics: 0 Off  1 Prometheus HTTP endpoint  2 Textfile");
    let default = match settings.mode {
        MetricsMode::Off => 0,
        MetricsMode::Endpoint => 1,
        MetricsMode::Textfile => 2,
    };
    settings.mode = match number("Mode", default, 0, 2)? {
        0 => MetricsMode::Off,
        1 => MetricsMode::Endpoint,
        _ => MetricsMode::Textfile,
    };
    match settings.mode {
        MetricsMode::Endpoint => {
            settings.bind = required("Bind address", &settings.bind)?;
            settings.port = number("Port", settings.port.into(), 1, 65535)? as u16;
        }
        MetricsMode::Textfile => {
            settings.textfile_dir = paths(vec![required(
                "Textfile directory",
                &settings.textfile_dir,
            )?])?
            .remove(0);
        }
        _ => {}
    }
    if confirm("Save metrics settings?")? {
        client.execute(Request::SaveMetrics { settings }).await?;
    }
    Ok(())
}

async fn choose_job(client: &Client) -> anyhow::Result<Job> {
    let jobs = match client.query(Request::ListJobs).await? {
        Reply::Jobs { jobs } => jobs,
        _ => bail!("engine did not return jobs"),
    };
    let id = select(
        "Job",
        &jobs
            .iter()
            .map(|j| (j.id.clone(), j.name.clone()))
            .collect::<Vec<_>>(),
        "",
    )?;
    jobs.into_iter()
        .find(|j| j.id == id)
        .context("job no longer available")
}

async fn restore(client: &Client) -> anyhow::Result<()> {
    let job = choose_job(client).await?;
    let job_id = job.id;
    let request = match job.source {
        JobSource::Files { .. } | JobSource::Configuration => {
            client.display(
                &client
                    .query(Request::ListSnapshots {
                        job_id: job_id.clone(),
                    })
                    .await?,
            )?;
            let backup_time = number("Snapshot time (Unix seconds)", 0, 1, i64::MAX as u64)? as i64;
            client.display(
                &client
                    .query(Request::ListFiles {
                        job_id: job_id.clone(),
                        backup_time,
                    })
                    .await?,
            )?;
            let files = lines("Archive paths (leave empty for full restore)", &[])?;
            let destination = paths(vec![required("Destination folder on server", "")?])?.remove(0);
            let dest_credentials = destination_credentials()?;
            Request::Restore {
                job_id,
                backup_time,
                files: if files.is_empty() { None } else { Some(files) },
                destination,
                dest_credentials,
            }
        }
        JobSource::Sql { databases, .. } => {
            let database = select(
                "Database",
                &databases
                    .iter()
                    .map(|d| (d.clone(), d.clone()))
                    .collect::<Vec<_>>(),
                "",
            )?;
            client.display(
                &client
                    .query(Request::GetSqlRestoreWindow {
                        job_id: job_id.clone(),
                        database: database.clone(),
                    })
                    .await?,
            )?;
            println!("Restore point: 1 Full snapshot  2 Point in time");
            let pit = number("Restore point", 1, 1, 2)? == 2;
            let timestamp =
                number("Restore timestamp (Unix seconds)", 0, 1, i64::MAX as u64)? as i64;
            let point = if pit {
                SqlRestorePoint::PointInTime {
                    unix_time: timestamp,
                }
            } else {
                SqlRestorePoint::Full {
                    backup_time: timestamp,
                }
            };
            println!("Target: 1 SQL instance (WITH REPLACE)  2 Native backup files in folder");
            if number("Target", 2, 1, 2)? == 1 {
                let target_database = required(
                    "Target database (will be overwritten if it exists)",
                    &database,
                )?;
                let target_connection =
                    ask("Target SQL connection id (blank original instance)", "")?;
                Request::RestoreSql {
                    restore_credentials: Some(pbsgui_ipc::SqlTemporaryCredentials {
                        auth: if yes("Use a Windows restore account?", false)? {
                            SqlAuth::WindowsAccount {
                                username: required("Temporary elevated SQL restore username", "")?,
                            }
                        } else {
                            SqlAuth::SqlLogin {
                                username: required("Temporary elevated SQL restore username", "")?,
                            }
                        },
                        password: Some(
                            crate::hidden("Temporary elevated SQL restore password")?
                                .context("Restore password is required")?,
                        ),
                    }),
                    job_id,
                    database,
                    target_database,
                    point,
                    target_connection_id: if target_connection.is_empty() {
                        None
                    } else {
                        Some(target_connection)
                    },
                }
            } else {
                Request::RestoreSqlToFile {
                    job_id,
                    database,
                    point,
                    destination: paths(vec![required("Destination folder", "")?])?.remove(0),
                    dest_credentials: destination_credentials()?,
                }
            }
        }
    };
    // Local confirmation works with a redirected interactive session too.
    if confirm("Restore now? Existing target data may be overwritten")? {
        execute(client, request, true).await?;
    }
    Ok(())
}

fn destination_credentials() -> anyhow::Result<Option<DestCredentials>> {
    if !yes(
        "Supply separate credentials for the destination share?",
        false,
    )? {
        return Ok(None);
    }
    Ok(Some(DestCredentials {
        username: required("Destination username", "")?,
        password: hidden("Destination password")?.context("password is required")?,
    }))
}

pub(crate) async fn menu(client: &Client) -> anyhow::Result<()> {
    println!("PBSGui terminal interface\nEngine socket: {}\nAll paths refer to this server. Windows engine access requires an elevated console.\nEnter :back in a non-secret field to cancel a form.", safe(&client.socket));
    loop {
        println!("\n1 Status / running jobs\n2 Jobs\n3 PBS connections\n4 SQL connections and discovery\n5 Browse and restore\n6 Encryption keys\n7 Notifications\n8 Metrics\n9 Backup services\n10 Web interface configuration\n11 Backup engine service\n12 Advanced JSON request\n0 Exit");
        let choice = ask("Choice", "0")?;
        if choice == "0" {
            return Ok(());
        }
        let result = async {
            match choice.as_str() {
                "1" => { client.execute(Request::Ping).await?; client.execute(Request::ListRunning).await?; }
                "2" => jobs_menu(client).await?,
                "3" => pbs_menu(client).await?,
                "4" => sql_menu(client).await?,
                "5" => restore(client).await?,
                "6" => keys_menu(client).await?,
                "7" => {
                    println!("1 Show  2 Configure  3 Test email  4 Test webhook  0 Back");
                    match ask("Notification action", "0")?.as_str() {
                        "1" => { client.execute(Request::GetNotifications).await?; }
                        "2" => notifications(client).await?,
                        "3" => { client.execute(Request::TestNotification { channel: NotifyChannel::Email }).await?; }
                        "4" => { client.execute(Request::TestNotification { channel: NotifyChannel::Webhook }).await?; }
                        "0" => {}, _ => bail!("choose a listed action"),
                    }
                }
                "8" => {
                    println!("1 Show  2 Configure  0 Back");
                    match ask("Metrics action", "0")?.as_str() { "1" => { client.execute(Request::GetMetrics).await?; }, "2" => metrics(client).await?, "0" => {}, _ => bail!("choose a listed action") }
                }
                "9" => backup_services_menu(client).await?,
                "10" => sibling("pbsgui-config", vec![])?,
                "11" => {
                    use crate::args::ServiceAction;
                    println!("1 Status  2 Start  3 Stop  4 Restart  5 Install  6 Uninstall  0 Back");
                    let value = ask("Service action", "0")?;
                    if value != "0" {
                        let action = match value.as_str() { "1" => ServiceAction::Status, "2" => ServiceAction::Start, "3" => ServiceAction::Stop, "4" => ServiceAction::Restart, "5" => ServiceAction::Install, "6" => ServiceAction::Uninstall, _ => bail!("choose a listed action") };
                        if matches!(action, ServiceAction::Status) || confirm("Apply this engine service change? Stopping/restarting interrupts active work")? { engine_service(action)?; }
                    }
                }
                "12" => {
                    let file = required("JSON request file", "")?;
                    let request: Request = read_json(std::path::Path::new(&file))?;
                    if matches!(request, Request::GenerateEncryptionKey { .. }) { bail!("use the Encryption keys menu to generate and back up a key"); }
                    if confirm("Send this request? It may change configuration or overwrite data")? { execute(client, request, true).await?; }
                }
                _ => bail!("choose a listed menu entry"),
            }
            Ok::<(), anyhow::Error>(())
        }.await;
        if let Err(error) = result {
            println!("Error: {}", safe(&format!("{error:#}")));
        }
    }
}

async fn jobs_menu(client: &Client) -> anyhow::Result<()> {
    println!("1 List  2 Create  3 Edit  4 Run  5 Cancel run  6 Delete  7 Details  8 Browse snapshots  0 Back");
    let action = ask("Job action", "0")?;
    if action == "0" {
        return Ok(());
    }
    if action == "1" {
        client.execute(Request::ListJobs).await?;
        return Ok(());
    }
    if action == "2" {
        return job(client, None).await;
    }
    let selected = choose_job(client).await?;
    match action.as_str() {
        "3" => job(client, Some(selected)).await?,
        "4" => {
            client.execute(Request::RunJob { id: selected.id }).await?;
        }
        "5" => {
            client
                .execute(Request::CancelJob { id: selected.id })
                .await?;
        }
        "6" => {
            if confirm("Delete job configuration and its encryption key? Keep a backup of the key")?
            {
                execute(client, Request::DeleteJob { id: selected.id }, true).await?;
            }
        }
        "7" => document(&selected, false)?,
        "8" => {
            let request = match selected.source {
                JobSource::Sql { databases, .. } => Request::ListSqlSnapshots {
                    job_id: selected.id,
                    database: select(
                        "Database",
                        &databases
                            .into_iter()
                            .map(|d| (d.clone(), d))
                            .collect::<Vec<_>>(),
                        "",
                    )?,
                },
                _ => Request::ListSnapshots {
                    job_id: selected.id,
                },
            };
            client.execute(request).await?;
        }
        _ => bail!("choose a listed action"),
    }
    Ok(())
}

async fn pbs_menu(client: &Client) -> anyhow::Result<()> {
    println!("1 List  2 Add  3 Edit  4 Test  5 Delete  0 Back");
    let action = ask("PBS action", "0")?;
    match action.as_str() {
        "0" => return Ok(()),
        "1" => {
            client.execute(Request::ListPbsServers).await?;
            return Ok(());
        }
        "2" => return pbs(client, None).await,
        _ => {}
    }
    let reply = client.query(Request::ListPbsServers).await?;
    let servers = match reply {
        Reply::PbsServers { servers } => servers,
        _ => bail!("engine did not return servers"),
    };
    let id = select(
        "PBS server",
        &servers
            .into_iter()
            .map(|s| (s.id, s.name))
            .collect::<Vec<_>>(),
        "",
    )?;
    match action.as_str() {
        "3" => pbs(client, Some(get_pbs(client, &id).await?)).await?,
        "4" => {
            client
                .execute(Request::TestPbsServer {
                    server: get_pbs(client, &id).await?,
                    secret: None,
                })
                .await?;
        }
        "5" => {
            if confirm("Delete this PBS connection and its saved secret?")? {
                execute(client, Request::DeletePbsServer { id }, true).await?;
            }
        }
        _ => bail!("choose a listed action"),
    }
    Ok(())
}

async fn sql_menu(client: &Client) -> anyhow::Result<()> {
    println!("1 List  2 Add  3 Edit  4 Probe databases  5 Readiness checks  6 Discover instances  7 Delete  8 Create required credentials  9 Pending uploads  0 Back");
    let action = ask("SQL action", "0")?;
    match action.as_str() {
        "0" => return Ok(()),
        "1" => {
            client.execute(Request::ListSqlConnections).await?;
            return Ok(());
        }
        "2" => return sql(client, None).await,
        "8" => return sql_credentials(client, None).await,
        "9" => {
            client.execute(Request::ListSqlPending).await?;
            return Ok(());
        }
        "6" => {
            let include_network = yes("Include network discovery?", false)?;
            let targets = if include_network {
                lines("Target hosts/subnets", &[])?
            } else {
                vec![]
            };
            client
                .execute(Request::DiscoverSql {
                    include_network,
                    targets,
                })
                .await?;
            return Ok(());
        }
        _ => {}
    }
    let connections = match client.query(Request::ListSqlConnections).await? {
        Reply::SqlConnections { connections } => connections,
        _ => bail!("engine did not return connections"),
    };
    let id = select(
        "SQL connection",
        &connections
            .into_iter()
            .map(|c| (c.id, c.name))
            .collect::<Vec<_>>(),
        "",
    )?;
    let c = get_sql(client, &id).await?;
    match action.as_str() {
        "3" => sql(client, Some(c)).await?,
        "4" => {
            client
                .execute(Request::ProbeSql {
                    server: c.server,
                    port: c.port,
                    auth: c.auth,
                    password: None,
                    trust_server_certificate: c.trust_server_certificate.clone(),
                    connection_id: Some(c.id),
                })
                .await?;
        }
        "5" => {
            client
                .execute(Request::CheckSql {
                    server: c.server,
                    port: c.port,
                    auth: c.auth,
                    password: None,
                    trust_server_certificate: c.trust_server_certificate.clone(),
                    connection_id: Some(c.id),
                })
                .await?;
        }
        "7" => {
            if confirm("Delete this SQL connection and its saved secret?")? {
                execute(client, Request::DeleteSqlConnection { id }, true).await?;
            }
        }
        _ => bail!("choose a listed action"),
    }
    Ok(())
}

async fn keys_menu(client: &Client) -> anyhow::Result<()> {
    println!("1 Fingerprint/status  2 Generate (display once)  3 Import  4 Delete  0 Back");
    let action = ask("Key action", "0")?;
    if action == "0" {
        return Ok(());
    }
    let job = choose_job(client).await?.id;
    match action.as_str() {
        "1" => {
            client
                .execute(Request::GetEncryptionKey { job_id: job })
                .await?;
        }
        "2" => {
            if confirm("Generate and display a new key ONCE? Store it in a password manager now")? {
                let mut reveal = client.clone();
                reveal.reveal = true;
                execute(
                    &reveal,
                    Request::GenerateEncryptionKey { job_id: job },
                    true,
                )
                .await?;
            }
        }
        "3" => {
            let key = hidden("Base64 key")?.context("key is required")?;
            if confirm("Replace this job's encryption key? Existing backups still require their original key")? { execute(client, Request::ImportEncryptionKey { job_id: job, key }, true).await?; }
        }
        "4" => {
            if confirm(
                "Delete this encryption key? Backups cannot be restored without a saved copy",
            )? {
                execute(client, Request::ClearEncryptionKey { job_id: job }, true).await?;
            }
        }
        _ => bail!("choose a listed action"),
    }
    Ok(())
}

async fn backup_services_menu(client: &Client) -> anyhow::Result<()> {
    println!("1 List/status  2 Controller setup  3 View SQL-host setup  4 Configure SQL writers  5 Enroll service  6 Unlink registration  0 Back");
    match ask("Backup services", "0")?.as_str() {
        "0" => {}
        "1" => {
            client.execute(Request::ListRelayAgents).await?;
        }
        "2" => {
            client.execute(Request::GetBackupServiceSetup).await?;
        }
        "3" => {
            client
                .execute(Request::GetBackupServiceConfig {
                    name: required("Service name", "")?,
                })
                .await?;
        }
        "4" => {
            let name = required("Service name", "")?;
            client
                .execute(Request::GetBackupServiceConfig { name: name.clone() })
                .await?;
            let writer_identities=required("Select discovered SQL service accounts (separate multiple accounts with semicolons)","")?.split(';').map(|v|v.trim().to_string()).filter(|v|!v.is_empty()).collect();
            if confirm("Save access for these SQL Database Engine service accounts?")? {
                client
                    .execute(Request::ConfigureBackupService {
                        name,
                        writer_identities,
                    })
                    .await?;
            }
        }
        "5" => {
            if !client.reveal {
                bail!("Run pbsgui-cli --reveal for explicit private enrollment output, or download the enrollment file from the web/desktop Backup Services page");
            }
            let name = required("Unique SQL-host service name", "")?;
            let controller = required("Controller reachable hostname:port", "")?;
            if confirm("Create and display this private enrollment? Save only view.enrollment to the SQL-host enrollment file")?{client.execute(Request::EnrollBackupService{name,controller,confirmed:true}).await?;}
        }
        "6" => {
            let name = required("Service to unlink", "")?;
            if confirm(
                "Revoke this registration only? Remote software/staged backups are preserved",
            )? {
                client
                    .execute(Request::RemoveBackupService { name })
                    .await?;
            }
        }
        _ => bail!("Choose a listed service action"),
    }
    Ok(())
}
