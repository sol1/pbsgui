//! Native SQL backups with durable staging, exact history correlation and primary routing.
use super::{
    plan::{PlanKind, Role},
    probe::{self, SqlClient},
    provision::{self, ident, literal},
};
use anyhow::{ensure, Context};
use pbs_client::{BackupStats, CryptConfig};
use pbsgui_ipc::{Reply, SqlBackupType, SqlConnection, SqlReplica, SqlStaging};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{File, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};
use tokio::sync::mpsc::Sender;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    version: u32,
    operation: String,
    connection_id: String,
    job_id: String,
    database: String,
    source: SqlReplica,
    sql_file: String,
    read_file: String,
    #[serde(default)]
    relay_agent: Option<String>,
    kind: SqlBackupType,
    copy_only: bool,
    snapshot_time: i64,
    pbs_server: Option<String>,
    backup_id: String,
    output_file: Option<String>,
    #[serde(default)]
    meta: Option<Value>,
    #[serde(default)]
    bytes: u64,
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    uploaded: bool,
    #[serde(default)]
    known_failed: bool,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Checkpoint {
    #[serde(default)]
    job_id: String,
    #[serde(default)]
    pbs_server: Option<String>,
    #[serde(default)]
    backup_id: String,
    #[serde(default)]
    output_folder: Option<String>,
    #[serde(default)]
    full_uploaded: bool,
    #[serde(default)]
    fork: String,
    #[serde(default)]
    last_time: i64,
}
#[derive(Clone)]
pub struct State {
    pub role: Role,
    pub preferred: bool,
    pub simple: bool,
    pub read_only: bool,
    pub fork: String,
    pub can_log: bool,
}

fn root() -> PathBuf {
    crate::config::config_dir().join("pending-sql")
}
fn key(connection: &str, database: &str) -> String {
    pbsgui_core::accounts::digest(&format!("{connection}\0{database}"))
}
fn journal_path(connection: &str, database: &str) -> PathBuf {
    root().join(format!("{}.pending.json", key(connection, database)))
}
fn checkpoint_path(connection: &str, database: &str) -> PathBuf {
    root().join(format!("{}.checkpoint.json", key(connection, database)))
}
fn load<T: serde::de::DeserializeOwned>(path: &Path) -> anyhow::Result<Option<T>> {
    match std::fs::read(path) {
        Ok(bytes) => {
            ensure!(bytes.len() <= 1024 * 1024, "SQL journal is too large");
            let envelope: Value = serde_json::from_slice(&bytes)?;
            ensure!(
                envelope.get("mac").is_some() && envelope.get("data").is_some(),
                "SQL journal signature is missing; preserve it and recover locally"
            );
            Ok(Some(crate::signed::deserialize(&bytes)?))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn save<T: Serialize>(path: &Path, value: &T) -> anyhow::Result<()> {
    std::fs::create_dir_all(root())?;
    crate::signed::write_atomic(path, &crate::signed::serialize(value)?)
}
fn store(j: &Journal) -> anyhow::Result<()> {
    save(&journal_path(&j.connection_id, &j.database), j)
}
fn lock_for(connection: &str, database: &str) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .entry(key(connection, database))
        .or_default()
        .clone()
}
pub fn pending() -> anyhow::Result<Vec<Value>> {
    let mut result = Vec::new();
    if !root().exists() {
        return Ok(result);
    }
    for entry in std::fs::read_dir(root())? {
        let path = entry?.path();
        if path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().ends_with(".pending.json"))
        {
            if let Some(j) = load::<Journal>(&path)? {
                result.push(json!({"operation":j.operation,"job_id":j.job_id,"connection_id":j.connection_id,"database":j.database,"source":j.source.server,"kind":j.kind,"staged_file":j.read_file,"completed":j.meta.is_some(),"uploaded":j.uploaded,"bytes":j.bytes,"pbs_server":j.pbs_server}));
            }
        }
    }
    Ok(result)
}
pub fn has_pending_job(job: &str) -> anyhow::Result<bool> {
    Ok(pending()?.iter().any(|p| p["job_id"].as_str() == Some(job)))
}
pub fn has_pending_pbs(server: &str) -> anyhow::Result<bool> {
    Ok(pending()?
        .iter()
        .any(|p| p["pbs_server"].as_str() == Some(server)))
}

/// Recover access without retargeting a backup. Passwords live outside the
/// profile; certificate pins may be explicitly reviewed and rotated in place.
pub(crate) fn recovery_compatible(old: &SqlConnection, new: &SqlConnection) -> bool {
    fn stable(connection: &SqlConnection) -> Value {
        let mut value = serde_json::to_value(connection).expect("SQL profile serialization");
        value.as_object_mut().unwrap().remove("name");
        value
            .as_object_mut()
            .unwrap()
            .remove("trust_server_certificate");
        for replica in value["replicas"].as_array_mut().unwrap() {
            replica
                .as_object_mut()
                .unwrap()
                .remove("trust_server_certificate");
        }
        value
    }
    stable(old) == stable(new)
}

fn recovery_target(connection: &SqlConnection, source: &SqlReplica) -> SqlReplica {
    all_targets(connection)
        .into_iter()
        .find(|t| provision::same_server(&t.server, &source.server) && t.port == source.port)
        .unwrap_or_else(|| source.clone())
}

pub async fn module(
    client: &mut SqlClient,
    name: &str,
    definition: &str,
    parameters: &[(&str, String)],
) -> anyhow::Result<Vec<Vec<tiberius::Row>>> {
    let object = format!("master.dbo.{name}");
    let query=format!("SELECT CAST(CASE WHEN OBJECT_ID({},'P') IS NULL THEN 0 ELSE 1 END AS int) AS available,CAST(HAS_PERMS_BY_NAME(NULL,NULL,'CONTROL SERVER') AS int) AS legacy_admin",literal(&object));
    let row = client
        .simple_query(query)
        .await?
        .into_row()
        .await?
        .context("Cannot inspect SQL metadata helpers")?;
    let available = row.get::<i32, _>("available") == Some(1);
    let legacy = row.get::<i32, _>("legacy_admin") == Some(1);
    let sql = if available {
        format!(
            "EXEC master.dbo.{} {};",
            ident(name),
            parameters
                .iter()
                .map(|(name, value)| format!("@{name}={}", literal(value)))
                .collect::<Vec<_>>()
                .join(",")
        )
    } else {
        ensure!(legacy,"Install the scoped SQL metadata helpers using Create required credentials or the offline SQL setup script; do not grant server-state/sysadmin to the backup login");
        let definition = definition.replace("\r\n", "\n");
        let start = definition
            .find("\nBEGIN\n")
            .context("Invalid metadata definition")?
            + 7;
        let body = definition[start..]
            .trim_end()
            .strip_suffix("END")
            .context("Invalid metadata definition")?;
        let declarations = parameters
            .iter()
            .map(|(name, value)| format!("DECLARE @{name} nvarchar(260)={};", literal(value)))
            .collect::<Vec<_>>()
            .join("\n");
        format!("USE master;{declarations}\n{body}")
    };
    Ok(client.simple_query(sql).await?.into_results().await?)
}
fn text(row: &tiberius::Row, column: &str) -> String {
    row.get::<&str, _>(column).unwrap_or_default().to_string()
}
pub async fn state(client: &mut SqlClient, database: &str) -> anyhow::Result<State> {
    let results = module(
        client,
        "pbsgui_v12_state",
        provision::STATE,
        &[("database", database.into())],
    )
    .await?;
    let row = results
        .first()
        .and_then(|r| r.first())
        .context("Selected database is not visible to the backup login")?;
    ensure!(
        text(row, "state_desc") == "ONLINE",
        "Database is not ONLINE"
    );
    let in_ag = row.get::<i32, _>("in_ag") == Some(1);
    let role = match text(row, "role_desc").as_str() {
        _ if !in_ag => Role::Standalone,
        "PRIMARY" => Role::Primary,
        "SECONDARY" => Role::Secondary,
        _ => anyhow::bail!(
            "Availability group role is resolving or unavailable; no backup was started"
        ),
    };
    let preferred = if row.get::<i32, _>("basic") == Some(1) {
        role == Role::Primary
    } else {
        !in_ag || row.get::<i32, _>("preferred") == Some(1)
    };
    Ok(State {
        role,
        preferred,
        simple: text(row, "recovery_model_desc") == "SIMPLE",
        read_only: row.get::<i32, _>("read_only") == Some(1),
        fork: text(row, "recovery_fork"),
        can_log: row.get::<i32, _>("can_log") == Some(1),
    })
}
fn all_targets(connection: &SqlConnection) -> Vec<SqlReplica> {
    let mut result = vec![SqlReplica {
        server: connection.server.clone(),
        relay_agent: connection.relay_agent.clone(),
        port: connection.port,
        trust_server_certificate: connection.trust_server_certificate.clone(),
    }];
    for target in &connection.replicas {
        if !result
            .iter()
            .any(|t| provision::same_server(&t.server, &target.server))
        {
            result.push(target.clone());
        }
    }
    result
}
async fn connect_target(
    connection: &SqlConnection,
    password: Option<&str>,
    target: &SqlReplica,
) -> anyhow::Result<SqlClient> {
    probe::connect(
        &target.server,
        target.port,
        &connection.auth,
        password,
        target.trust_server_certificate.as_ref(),
    )
    .await
}
fn choose_candidate(states: &[State], plan: PlanKind, needs_full: bool) -> Option<usize> {
    if plan == PlanKind::PointInTime && needs_full {
        states
            .iter()
            .position(|s| matches!(s.role, Role::Primary | Role::Standalone))
    } else {
        states.iter().position(|s| s.preferred)
    }
}
async fn route(
    connection: &SqlConnection,
    password: Option<&str>,
    database: &str,
    plan: PlanKind,
    run: crate::backup::SqlRun,
    full: bool,
) -> anyhow::Result<(SqlReplica, SqlClient, State, SqlBackupType, bool)> {
    let stage=connection.staging.as_ref().context("Open the SQL connection and configure native backup staging; privileged VDI backup fallback is disabled")?;
    ensure!(stage.databases.iter().any(|db|db==database),"Database {database} is not in this connection's approved backup scope; update credential/staging setup");
    let targets = all_targets(connection);
    let mut candidates = Vec::new();
    let mut errors = Vec::new();
    for target in &targets {
        match connect_target(connection, password, target).await {
            Ok(mut client) => match state(&mut client, database).await {
                Ok(state) => candidates.push((target.clone(), client, state)),
                Err(e) => errors.push(format!("{}: {e:#}", target.server)),
            },
            Err(e) => errors.push(format!("{}: {e:#}", target.server)),
        };
        if !stage.follow_primary {
            break;
        }
    }
    ensure!(
        !candidates.is_empty(),
        "No approved SQL replica is ready: {}",
        errors.join("; ")
    );
    let needs_full = matches!(run, crate::backup::SqlRun::Full) || !full;
    let states: Vec<_> = candidates.iter().map(|(_, _, s)| s.clone()).collect();
    let index = choose_candidate(&states, plan, needs_full);
    let index = index.with_context(|| {
        let requirement = if plan == PlanKind::PointInTime && needs_full {
            "a point-in-time base full requires an approved PRIMARY or standalone database"
        } else {
            "SQL Server must identify an approved endpoint as its preferred backup replica"
        };
        let reachable = candidates.iter().map(|(target, _, state)| format!("{}: role={:?}, preferred={}", target.server, state.role, state.preferred)).collect::<Vec<_>>().join("; ");
        format!("No approved replica meets this backup's requirements: {requirement}. Reachable endpoints: {reachable}. Endpoint errors: {}. Review the primary/secondary endpoints and Follow primary setting in the original SQL connection. If Always On metadata is unavailable, preview and apply Repair metadata helpers using temporary administrator credentials; no new backup login is needed", if errors.is_empty() { "none".into() } else { errors.join("; ") })
    })?;
    let (target, client, state) = candidates.swap_remove(index);
    let kind = if plan == PlanKind::PointInTime && !needs_full {
        SqlBackupType::Log
    } else {
        SqlBackupType::Full
    };
    if kind == SqlBackupType::Log {
        ensure!(
            stage.log_backups && state.can_log,
            "BACKUP LOG is not provisioned for {database}"
        );
        ensure!(!state.simple&&!state.read_only,"No transaction-log backup is available for SIMPLE/read-only database {database}; use full restore points or have an administrator configure FULL recovery");
    }
    let copy_only = kind == SqlBackupType::Full
        && (plan == PlanKind::SecondaryCopy || state.role == Role::Secondary);
    Ok((target, client, state, kind, copy_only))
}

pub(crate) fn no_reparse(path: &Path) -> anyhow::Result<()> {
    for ancestor in path.ancestors() {
        if let Ok(metadata) = std::fs::symlink_metadata(ancestor) {
            ensure!(
                !metadata.file_type().is_symlink(),
                "Staging paths must not contain symbolic links"
            );
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                ensure!(
                    metadata.file_attributes() & 0x400 == 0,
                    "Staging paths must not contain reparse points"
                );
            }
        }
    }
    Ok(())
}
pub fn confined(root: &Path, file: &str) -> anyhow::Result<PathBuf> {
    let (id, ext) = file
        .rsplit_once('.')
        .context("Invalid staging operation file")?;
    uuid::Uuid::parse_str(id)?;
    ensure!(
        matches!(ext, "bak" | "trn"),
        "Invalid staging file extension"
    );
    ensure!(root.is_absolute(), "Staging path must be absolute");
    no_reparse(root)?;
    let root = root
        .canonicalize()
        .context("Create the dedicated staging folder/share before starting a backup")?;
    let config = crate::config::config_dir();
    if let Ok(config) = config.canonicalize() {
        ensure!(!root.starts_with(&config)&&!config.starts_with(&root),"SQL writers must not be granted access to the application configuration directory or its parents");
    }
    let path = root.join(file);
    no_reparse(&path)?;
    ensure!(
        path.parent() == Some(root.as_path()),
        "Staging file escaped its root"
    );
    Ok(path)
}
pub(crate) fn open_staged(path: &Path) -> anyhow::Result<File> {
    no_reparse(path)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1);
    }
    let file = options.open(path)?;
    ensure!(
        file.metadata()?.is_file(),
        "Staging source is not a regular file"
    );
    Ok(file)
}
pub(crate) fn file_info(path: &Path) -> anyhow::Result<(u64, String)> {
    let mut file = open_staged(path)?;
    let mut hash = Sha256::new();
    let bytes = std::io::copy(&mut file, &mut hash_writer(&mut hash))?;
    Ok((bytes, format!("{:x}", hash.finalize())))
}
fn hash_writer(hash: &mut Sha256) -> impl std::io::Write + '_ {
    struct Writer<'a>(&'a mut Sha256);
    impl std::io::Write for Writer<'_> {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.update(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    Writer(hash)
}
struct VerifiedReader<R> {
    inner: R,
    expected_size: u64,
    expected_hash: String,
    hash: Sha256,
    count: u64,
    done: bool,
}
impl<R: Read> Read for VerifiedReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buffer)?;
        if n == 0 && !buffer.is_empty() && !self.done {
            if self.count != self.expected_size
                || format!("{:x}", self.hash.clone().finalize()) != self.expected_hash
            {
                return Err(std::io::Error::other(
                    "Staged SQL file is truncated or changed; snapshot was not finalized",
                ));
            }
            self.done = true;
        } else {
            self.hash.update(&buffer[..n]);
            self.count += n as u64;
        }
        Ok(n)
    }
}

#[cfg(windows)]
fn free_space(path: &Path) -> anyhow::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{core::PCWSTR, Win32::Storage::FileSystem::GetDiskFreeSpaceExW};
    let p: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0u64;
    unsafe {
        GetDiskFreeSpaceExW(PCWSTR(p.as_ptr()), Some(&mut free), None, None)?;
    }
    Ok(free)
}
#[cfg(not(windows))]
fn free_space(path: &Path) -> anyhow::Result<u64> {
    let output = std::process::Command::new("df")
        .args(["-Pk", "--"])
        .arg(path)
        .output()?;
    ensure!(
        output.status.success(),
        "Could not check staging disk space"
    );
    let text = String::from_utf8(output.stdout)?;
    let free = text
        .lines()
        .last()
        .and_then(|l| l.split_whitespace().nth(3))
        .context("Invalid disk-space response")?
        .parse::<u64>()?;
    Ok(free.saturating_mul(1024))
}
pub async fn staging_preflight(stage: &SqlStaging) -> anyhow::Result<Value> {
    let probe = confined(
        Path::new(&stage.read_path),
        &format!("{}.bak", uuid::Uuid::new_v4()),
    )?;
    let directory = probe.parent().context("No staging parent")?;
    #[cfg(windows)]
    {
        let writers = stage
            .writer_identities
            .iter()
            .map(|w| format!("'{}'", w.replace('\'', "''")))
            .collect::<Vec<_>>()
            .join(",");
        let script=format!("$ErrorActionPreference='Stop'; $root='{}'; $allowed=@('S-1-5-18','S-1-5-32-544'); foreach($name in @({writers})) {{$sid=([Security.Principal.NTAccount]$name).Translate([Security.Principal.SecurityIdentifier]).Value;if($sid -in @('S-1-1-0','S-1-5-11','S-1-5-32-545','S-1-5-32-546')){{throw 'Broad staging identities are not allowed'}};$allowed+=$sid}}; $acl=Get-Acl -LiteralPath $root; $owner=([Security.Principal.NTAccount]$acl.Owner).Translate([Security.Principal.SecurityIdentifier]).Value; if($owner -notin $allowed){{throw 'Set staging owner to Administrators or SYSTEM'}}; foreach($rule in $acl.GetAccessRules($true,$true,[Security.Principal.SecurityIdentifier])){{if($rule.AccessControlType -eq 'Allow' -and $rule.IdentityReference.Value -notin $allowed){{throw ('Unexpected staging access: '+$rule.IdentityReference.Value)}}}}; 'Staging ACL passed'",directory.display().to_string().replace('\'',"''"));
        let result = crate::port_access::powershell(script).await?;
        ensure!(result.success,"Restricted staging ACL check failed: {}. Use the setup commands; only SQL service identities, SYSTEM and Administrators may access staging",result.stderr.trim());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            std::fs::metadata(directory)?.permissions().mode() & 0o077 == 0,
            "Staging permissions must exclude group/other access"
        );
    }
    let mut test = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&probe)
        .context("Engine cannot create staging files")?;
    use std::io::Write;
    test.write_all(b"PBSGui staging access check")?;
    test.sync_all()?;
    drop(test);
    let result = std::fs::read(&probe);
    std::fs::remove_file(&probe)?;
    ensure!(
        result? == b"PBSGui staging access check",
        "Staging read/write check failed"
    );
    let free = free_space(directory)?;
    ensure!(
        free >= 64 * 1024 * 1024,
        "Insufficient staging disk space (minimum 64 MiB free)"
    );
    Ok(
        json!({"read_path":directory,"sql_path":stage.sql_path,"free_bytes":free,"message":"Engine read/ACL/free-space checks passed. SQL service write access is confirmed by the actual native BACKUP; review the share and SQL service identity permissions."}),
    )
}
pub fn setup_commands(stage: &SqlStaging) -> String {
    let path = stage.read_path.replace('\'', "''");
    let mut text=format!("# Run elevated on the PBSGui staging host. Use a dedicated folder outside application configuration.\nNew-Item -ItemType Directory -Force -Path '{path}'\nicacls '{path}' /inheritance:r /setowner '*S-1-5-32-544'\nicacls '{path}' /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F'");
    for writer in &stage.writer_identities {
        text.push_str(&format!(
            " '{}'",
            format!("{}:(OI)(CI)M", writer).replace('\'', "''")
        ));
    }
    text.push_str("\n# For an agent-free remote SQL host, publish this folder as the UNC share used by sql_path.\n# Grant Change access only to the listed SQL service identities; require SMB encryption.\n# Example (replace the share name to match sql_path):\n");
    let writers = stage
        .writer_identities
        .iter()
        .map(|w| format!("'{}'", w.replace('\'', "''")))
        .collect::<Vec<_>>()
        .join(",");
    text.push_str(&format!("New-SmbShare -Name 'PBSGuiSqlStaging$' -Path '{path}' -FullAccess 'BUILTIN\\Administrators','NT AUTHORITY\\SYSTEM' -ChangeAccess @({writers}) -EncryptData $true\n# Restrict SMB firewall access to the SQL hosts using your existing Windows network policy.\n"));
    text
}

async fn read_meta(client: &mut SqlClient, j: &Journal) -> anyhow::Result<(Option<Value>, bool)> {
    let operation = format!("PBSGui/{}", j.operation);
    let results = module(
        client,
        "pbsgui_v12_backup",
        provision::META,
        &[
            ("database", j.database.clone()),
            ("operation", operation),
            ("device", j.sql_file.clone()),
        ],
    )
    .await?;
    let active = results
        .get(2)
        .and_then(|r| r.first())
        .and_then(|r| r.get::<i32, _>("active_operations"))
        .unwrap_or(0)
        > 0;
    let Some(row) = results.first().and_then(|r| r.first()) else {
        return Ok((None, active));
    };
    let first = text(row, "first_lsn");
    let last = text(row, "last_lsn");
    ensure!(
        first.parse::<u128>().unwrap_or(0) > 0 && last.parse::<u128>().unwrap_or(0) > 0,
        "SQL returned missing/invalid LSN metadata"
    );
    let kind = if text(row, "btype") == "L" {
        "log"
    } else {
        "full"
    };
    ensure!(
        (j.kind == SqlBackupType::Log) == (kind == "log"),
        "SQL backup type does not match the operation"
    );
    let files:Vec<Value>=results.get(1).into_iter().flatten().map(|r|json!({"logical":text(r,"logical_name"),"physical":text(r,"physical_name"),"is_log":text(r,"file_type")=="L"})).collect();
    ensure!(
        !files.is_empty(),
        "SQL backup file metadata is missing; snapshot will not be finalized"
    );
    Ok((
        Some(
            json!({"kind":kind,"backup_time":row.get::<i64,_>("finish_unix").context("Missing SQL finish time")?,"first_lsn":first,"last_lsn":last,"database_backup_lsn":text(row,"db_backup_lsn"),"files":files,"operation_id":j.operation,"recovery_fork_guid":text(row,"recovery_fork"),"family_guid":text(row,"family_guid"),"source_server":j.source.server}),
        ),
        active,
    ))
}
async fn complete_metadata(
    connection: &SqlConnection,
    password: Option<&str>,
    j: &mut Journal,
) -> anyhow::Result<()> {
    let target = recovery_target(connection, &j.source);
    let mut client = connect_target(connection, password, &target).await?;
    let (meta, active) = read_meta(&mut client, j).await?;
    if let Some(meta) = meta {
        j.meta = Some(meta);
        store(j)?;
        return Ok(());
    }
    ensure!(
        !active,
        "The previous SQL BACKUP operation is still running; no additional backup will be started"
    );
    anyhow::bail!("Pending SQL operation {} has no exact completed history metadata. Its staging files were preserved and no new backup will be started. Reconcile this operation before resuming the log chain",j.operation)
}
async fn issue(
    connection: &SqlConnection,
    password: Option<&str>,
    j: &mut Journal,
    client: &mut SqlClient,
) -> anyhow::Result<()> {
    let what = if j.kind == SqlBackupType::Log {
        "LOG"
    } else {
        "DATABASE"
    };
    let operation = format!("PBSGui/{}", j.operation);
    let sql=format!("DECLARE @operation nvarchar(128)={op}; DECLARE @context varbinary(128)=CONVERT(varbinary(128),@operation); SET CONTEXT_INFO @context; BACKUP {what} {db} TO DISK={path} WITH NAME={op},CHECKSUM,NO_COMPRESSION{copy};",op=literal(&operation),db=ident(&j.database),path=literal(&j.sql_file),copy=if j.copy_only{",COPY_ONLY"}else{""});
    let result = async {
        client
            .simple_query(sql)
            .await?
            .into_results()
            .await
            .map(|_| ())
    }
    .await;
    if let Err(error) = result {
        j.known_failed = matches!(&error, tiberius::error::Error::Server(_));
        store(j)?;
        return Err(error.into());
    }
    complete_metadata(connection, password, j).await
}
fn staged_file(j: &Journal) -> anyhow::Result<PathBuf> {
    let path = Path::new(&j.read_file);
    let name = path
        .file_name()
        .context("Missing staging filename")?
        .to_str()
        .context("Invalid staging filename")?;
    ensure!(
        name.starts_with(&j.operation),
        "Staging operation does not match its filename"
    );
    confined(path.parent().context("No staging root")?, name)
}
fn relay() -> anyhow::Result<&'static crate::relay::server::RelayServer> {
    crate::relay::server::global()
        .context("Native staging needs the configured relay proxy running")
}
fn validate_relay_host(sql_host: &str, agent_host: &str) -> anyhow::Result<()> {
    ensure!(!sql_host.is_empty() && !agent_host.is_empty() && provision::same_server(sql_host,agent_host),"Relay staging is on {agent_host}, but the connected SQL instance runs on {sql_host}. Select the relay on the SQL host or use UNC staging. No native backup was started.");
    Ok(())
}
fn operation_file(j: &Journal) -> String {
    format!(
        "{}.{}",
        j.operation,
        if j.kind == SqlBackupType::Log {
            "trn"
        } else {
            "bak"
        }
    )
}
async fn source_info(j: &Journal) -> anyhow::Result<(u64, String)> {
    if let Some(agent) = &j.relay_agent {
        let (info, _) = relay()?
            .stage(
                agent,
                crate::relay::proto::StageAction::Info,
                &operation_file(j),
            )
            .await?;
        Ok((
            info["bytes"].as_u64().context("Missing relay size")?,
            info["sha256"]
                .as_str()
                .context("Missing relay checksum")?
                .into(),
        ))
    } else {
        let p = staged_file(j)?;
        tokio::task::spawn_blocking(move || file_info(&p)).await?
    }
}
async fn source_reader(j: &Journal) -> anyhow::Result<Box<dyn Read + Send>> {
    if let Some(agent) = &j.relay_agent {
        let (info, reader) = relay()?
            .stage(
                agent,
                crate::relay::proto::StageAction::Read,
                &operation_file(j),
            )
            .await?;
        ensure!(
            info["bytes"].as_u64() == Some(j.bytes)
                && info["sha256"].as_str() == Some(j.sha256.as_str()),
            "Relay file changed after SQL metadata was recorded"
        );
        Ok(Box::new(
            reader.context("Relay did not provide a file stream")?,
        ))
    } else {
        Ok(Box::new(open_staged(&staged_file(j)?)?))
    }
}
async fn remove_source(j: &Journal) -> anyhow::Result<()> {
    if let Some(agent) = &j.relay_agent {
        relay()?
            .stage(
                agent,
                crate::relay::proto::StageAction::Remove,
                &operation_file(j),
            )
            .await?;
    } else {
        let path = staged_file(j)?;
        if path.exists() {
            std::fs::remove_file(path)?;
        }
    }
    Ok(())
}
async fn upload(
    j: &mut Journal,
    crypt: Option<CryptConfig>,
    compress: bool,
    events: &Sender<Reply>,
    cancel: &CancellationToken,
) -> anyhow::Result<BackupStats> {
    if j.sha256.is_empty() {
        let (bytes, hash) = source_info(j).await?;
        ensure!(bytes > 0, "SQL staging file is empty");
        j.bytes = bytes;
        j.sha256 = hash;
        j.meta.as_mut().context("SQL metadata is missing")?["staging_sha256"] = json!(j.sha256);
        store(j)?;
    }
    let meta = j
        .meta
        .as_ref()
        .context("SQL metadata is missing; snapshot cannot be finalized")?;
    if let Some(server) = &j.pbs_server {
        let (group, archive) =
            crate::backup::sql_group_and_archive(&j.backup_id, &j.database, j.kind);
        let params = crate::backup::pbs_session_params(server, &group, "host", j.snapshot_time)?;
        // If finish succeeded but its acknowledgement was lost, prove the exact operation.
        if let Ok(mut reader) = pbs_client::ReaderClient::connect(&params).await {
            if let Ok(bytes) = reader
                .download_blob(super::backupmeta::META_BLOB_NAME, crypt.as_ref())
                .await
            {
                if let Ok(existing) = serde_json::from_slice::<Value>(&bytes) {
                    ensure!(
                        existing["operation_id"].as_str() == Some(&j.operation)
                            && existing["staging_sha256"].as_str() == Some(&j.sha256),
                        "PBS snapshot time is occupied by a different operation"
                    );
                    j.uploaded = true;
                    store(j)?;
                    return Ok(BackupStats {
                        bytes: j.bytes,
                        ..Default::default()
                    });
                }
            }
        }
        let file = source_reader(j).await?;
        let reader = VerifiedReader {
            inner: file,
            expected_size: j.bytes,
            expected_hash: j.sha256.clone(),
            hash: Sha256::new(),
            count: 0,
            done: false,
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        tx.send((
            super::backupmeta::META_BLOB_NAME.into(),
            serde_json::to_vec(meta)?,
        ))
        .map_err(|_| anyhow::anyhow!("Could not attach SQL metadata"))?;
        let future = pbs_client::backup_dynamic_reader(
            &params,
            &archive,
            true,
            compress,
            reader,
            j.bytes,
            Some(rx),
            crypt,
            crate::backup::progress_reporter(events.clone(), j.job_id.clone()),
        );
        let result = tokio::select! {r=future=>r?,_=cancel.cancelled()=>anyhow::bail!("Upload cancelled; completed SQL backup and metadata remain staged for retry")};
        j.uploaded = true;
        store(j)?;
        Ok(result)
    } else {
        let output = PathBuf::from(
            j.output_file
                .as_ref()
                .context("Missing folder destination")?,
        );
        let source = source_reader(j).await?;
        let expected = j.sha256.clone();
        let size = j.bytes;
        tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            if let Some(parent) = output.parent() {
                std::fs::create_dir_all(parent)?;
            }
            if output.exists() {
                ensure!(
                    file_info(&output)? == (size, expected.clone()),
                    "Existing destination differs from the pending SQL operation"
                );
                return Ok(());
            }
            let temp = output.with_extension("bak.partial");
            if temp.exists() {
                no_reparse(&temp)?;
                std::fs::remove_file(&temp)?;
            }
            let mut source = VerifiedReader {
                inner: source,
                expected_size: size,
                expected_hash: expected,
                hash: Sha256::new(),
                count: 0,
                done: false,
            };
            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&temp)?;
            std::io::copy(&mut source, &mut file)?;
            file.sync_all()?;
            drop(file);
            ensure!(
                !output.exists(),
                "Destination backup already exists; refusing overwrite"
            );
            std::fs::rename(temp, output)?;
            Ok(())
        })
        .await??;
        crate::signed::write_atomic(
            Path::new(&format!("{}.meta.json", j.output_file.as_ref().unwrap())),
            &serde_json::to_vec_pretty(meta)?,
        )?;
        j.uploaded = true;
        store(j)?;
        Ok(BackupStats {
            bytes: j.bytes,
            ..Default::default()
        })
    }
}
async fn finish(j: &Journal) -> anyhow::Result<()> {
    ensure!(j.uploaded, "Cannot remove an uncommitted backup");
    let mut checkpoint =
        load::<Checkpoint>(&checkpoint_path(&j.connection_id, &j.database))?.unwrap_or_default();
    checkpoint.last_time = j.snapshot_time;
    checkpoint.job_id = j.job_id.clone();
    checkpoint.pbs_server = j.pbs_server.clone();
    checkpoint.backup_id = j.backup_id.clone();
    checkpoint.output_folder = j
        .output_file
        .as_ref()
        .and_then(|p| Path::new(p).parent())
        .map(|p| p.to_string_lossy().into_owned());
    if j.kind == SqlBackupType::Full {
        checkpoint.full_uploaded = true;
        checkpoint.fork = j
            .meta
            .as_ref()
            .and_then(|m| m["recovery_fork_guid"].as_str())
            .unwrap_or_default()
            .into();
        crate::sqlsched::record_full(&j.job_id, crate::config::unix_now());
    }
    save(&checkpoint_path(&j.connection_id, &j.database), &checkpoint)?;
    remove_source(j).await?;
    std::fs::remove_file(journal_path(&j.connection_id, &j.database))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn one(
    connection: &SqlConnection,
    password: Option<&str>,
    database: &str,
    plan: PlanKind,
    run: crate::backup::SqlRun,
    server: Option<&str>,
    backup_id: &str,
    job: &str,
    folder: Option<&str>,
    crypt: Option<CryptConfig>,
    compress: bool,
    events: &Sender<Reply>,
    cancel: &CancellationToken,
) -> anyhow::Result<BackupStats> {
    let gate = lock_for(&connection.id, database);
    let _guard = gate.lock().await;
    if let Some(mut journal) = load::<Journal>(&journal_path(&connection.id, database))? {
        ensure!(journal.version==1&&journal.job_id==job,"An unresolved backup for this database belongs to another job; retry that job before creating more backups");
        let mut failed_without_completion = false;
        if journal.meta.is_none() && journal.known_failed {
            let target = recovery_target(connection, &journal.source);
            let mut client = connect_target(connection, password, &target).await?;
            let (meta, active) = read_meta(&mut client, &journal).await?;
            ensure!(!active, "The previous SQL operation is still active");
            if let Some(meta) = meta {
                journal.meta = Some(meta);
                store(&journal)?;
            } else {
                failed_without_completion = true;
            }
        }
        if failed_without_completion {
            remove_source(&journal).await?;
            std::fs::remove_file(journal_path(&connection.id, database))?;
            let mut checkpoint =
                load::<Checkpoint>(&checkpoint_path(&connection.id, database))?.unwrap_or_default();
            checkpoint.full_uploaded = false;
            save(&checkpoint_path(&connection.id, database), &checkpoint)?;
        } else {
            if journal.meta.is_none() {
                complete_metadata(connection, password, &mut journal).await?;
            }
            let stats = if journal.uploaded {
                BackupStats {
                    bytes: journal.bytes,
                    ..Default::default()
                }
            } else {
                upload(&mut journal, crypt, compress, events, cancel).await?
            };
            finish(&journal).await?;
            return Ok(stats);
        }
    }
    let mut checkpoint =
        load::<Checkpoint>(&checkpoint_path(&connection.id, database))?.unwrap_or_default();
    if checkpoint.job_id != job
        || checkpoint.pbs_server.as_deref() != server
        || checkpoint.backup_id != backup_id
        || checkpoint.output_folder.as_deref() != folder
    {
        checkpoint.full_uploaded = false;
    }
    let (target, mut client, state, mut kind, mut copy_only) = route(
        connection,
        password,
        database,
        plan,
        run,
        checkpoint.full_uploaded,
    )
    .await?;
    if kind == SqlBackupType::Log && !checkpoint.fork.is_empty() && checkpoint.fork != state.fork {
        let routed = route(
            connection,
            password,
            database,
            plan,
            crate::backup::SqlRun::Full,
            false,
        )
        .await?;
        client = routed.1;
        kind = SqlBackupType::Full;
        copy_only = false;
        return create_and_upload(
            connection,
            password,
            database,
            routed.0,
            client,
            kind,
            copy_only,
            server,
            backup_id,
            job,
            folder,
            crypt,
            compress,
            events,
            cancel,
            checkpoint.last_time,
        )
        .await;
    }
    create_and_upload(
        connection,
        password,
        database,
        target,
        client,
        kind,
        copy_only,
        server,
        backup_id,
        job,
        folder,
        crypt,
        compress,
        events,
        cancel,
        checkpoint.last_time,
    )
    .await
}
#[allow(clippy::too_many_arguments)]
async fn create_and_upload(
    connection: &SqlConnection,
    password: Option<&str>,
    database: &str,
    target: SqlReplica,
    mut client: SqlClient,
    kind: SqlBackupType,
    copy_only: bool,
    server: Option<&str>,
    backup_id: &str,
    job: &str,
    folder: Option<&str>,
    crypt: Option<CryptConfig>,
    compress: bool,
    events: &Sender<Reply>,
    cancel: &CancellationToken,
    last: i64,
) -> anyhow::Result<BackupStats> {
    let stage = connection
        .staging
        .as_ref()
        .context("Configure native staging")?;
    let relay_agent = target.relay_agent.clone();
    let operation = uuid::Uuid::new_v4().to_string();
    let extension = if kind == SqlBackupType::Log {
        "trn"
    } else {
        "bak"
    };
    let filename = format!("{operation}.{extension}");
    let machine=client.simple_query("SELECT CAST(ISNULL(SERVERPROPERTY('ComputerNamePhysicalNetBIOS'),SERVERPROPERTY('MachineName')) AS nvarchar(128)) AS machine_name").await?.into_row().await?.context("Cannot determine physical SQL host")?;
    let sql_machine = text(&machine, "machine_name");
    let preflight = if let Some(agent) = &relay_agent {
        let host = relay()?
            .agents()
            .into_iter()
            .find(|a| a.name == *agent)
            .context("Configured relay is not connected")?
            .host;
        validate_relay_host(&sql_machine, &host)?;
        relay()?
            .stage(agent, crate::relay::proto::StageAction::Prepare, &filename)
            .await?
            .0
    } else {
        // A local drive on DB02 is not the local drive on the DB01 engine.
        let local = std::env::var("COMPUTERNAME").unwrap_or_default();
        ensure!(provision::same_server(&sql_machine,&local)||stage.sql_path.starts_with("\\\\")||stage.sql_path.starts_with("//"),"Remote SQL needs a UNC SQL-visible path on the staging host; a local drive path would write on the remote SQL machine. Configure a relay or a protected UNC share.");
        staging_preflight(stage).await?
    };
    let estimate = probe::data_size_bytes(&mut client, database)
        .await
        .unwrap_or(64 * 1024 * 1024);
    ensure!(
        preflight["free_bytes"].as_u64().unwrap_or(0) >= estimate.saturating_add(64 * 1024 * 1024),
        "Insufficient free space for the selected SQL backup"
    );
    let (sql_file, read_file) = if relay_agent.is_some() {
        let root = preflight["sql_root"]
            .as_str()
            .context("Relay staging root missing")?;
        (
            format!("{}\\{filename}", root.trim_end_matches(['\\', '/'])),
            format!("relay://{}/{filename}", relay_agent.as_deref().unwrap()),
        )
    } else {
        let path = confined(Path::new(&stage.read_path), &filename)?;
        ensure!(!path.exists(), "Staging operation already exists");
        (
            format!(
                "{}\\{filename}",
                stage.sql_path.trim_end_matches(['\\', '/'])
            ),
            path.display().to_string(),
        )
    };
    ensure!(
        sql_file.encode_utf16().count() <= 260 && !sql_file.chars().any(char::is_control),
        "SQL staging path is invalid or longer than 260 characters"
    );
    let output_file = folder.map(|root| {
        Path::new(root)
            .join(format!(
                "{}-{operation}.bak",
                crate::backup::sanitize(database)
            ))
            .display()
            .to_string()
    });
    let mut journal = Journal {
        version: 1,
        operation,
        connection_id: connection.id.clone(),
        job_id: job.into(),
        database: database.into(),
        source: target,
        sql_file,
        read_file,
        relay_agent,
        kind,
        copy_only,
        snapshot_time: crate::config::unix_now().max(last + 1),
        pbs_server: server.map(str::to_owned),
        backup_id: backup_id.into(),
        output_file,
        meta: None,
        bytes: 0,
        sha256: String::new(),
        uploaded: false,
        known_failed: false,
    };
    store(&journal)?;
    let _=events.send(Reply::Log{line:format!("Native {:?} backup of [{database}] on {} (operation {}); completed files remain staged until destination commit",kind,journal.source.server,journal.operation)}).await;
    tokio::select! {r=issue(connection,password,&mut journal,&mut client)=>r?,_=cancel.cancelled()=>anyhow::bail!("SQL operation cancelled; its journal was preserved for reconciliation before any further backup")};
    let stats = upload(&mut journal, crypt, compress, events, cancel).await?;
    finish(&journal).await?;
    Ok(stats)
}
#[allow(clippy::too_many_arguments)]
pub async fn backup_job(
    connection_id: &str,
    databases: &[String],
    plan: PlanKind,
    run: crate::backup::SqlRun,
    server: Option<&str>,
    backup_id: &str,
    job: &str,
    folder: Option<&str>,
    crypt: Option<CryptConfig>,
    compress: bool,
    events: &Sender<Reply>,
    cancel: &CancellationToken,
) -> anyhow::Result<(String, Option<BackupStats>, bool)> {
    ensure!(!databases.is_empty(), "Select backup databases");
    let connection = crate::connstore::sql_connections()
        .get(connection_id)
        .context("Saved SQL connection not found")?;
    let password = crate::secrets::get(&crate::connstore::sql_secret_key(connection_id))?;
    let mut total = BackupStats::default();
    let mut completed = 0;
    let mut failures = Vec::new();
    for database in databases {
        if cancel.is_cancelled() {
            anyhow::bail!("Cancelled; completed pending backups are preserved");
        }
        match one(
            &connection,
            password.as_deref(),
            database,
            plan,
            run,
            server,
            backup_id,
            job,
            folder,
            crypt.clone(),
            compress,
            events,
            cancel,
        )
        .await
        {
            Ok(stats) => {
                completed += 1;
                total.chunks += stats.chunks;
                total.reused += stats.reused;
                total.uploaded += stats.uploaded;
                total.bytes += stats.bytes;
                total.uploaded_bytes += stats.uploaded_bytes;
                total.stored_bytes += stats.stored_bytes;
            }
            Err(e) => {
                let message = format!("[{database}]: {e:#}");
                let _ = events
                    .send(Reply::Log {
                        line: message.clone(),
                    })
                    .await;
                failures.push(message);
            }
        }
    }
    ensure!(
        failures.is_empty(),
        "Created/uploaded {completed} backup(s); remaining databases need attention: {}",
        failures.join("; ")
    );
    ensure!(completed > 0, "No SQL backups were created");
    Ok((
        format!("Backed up {completed} database(s) using native staged backups"),
        Some(total),
        false,
    ))
}

pub async fn readiness(
    connection: &SqlConnection,
    password: Option<&str>,
    databases: &[String],
) -> Vec<pbsgui_ipc::SqlCheck> {
    let mut checks = Vec::new();
    let result = async {
        let stage = connection
            .staging
            .as_ref()
            .context("Configure native staging using Create required credentials")?;
        if let Some(agent)=&connection.relay_agent {
            relay()?.stage(agent,crate::relay::proto::StageAction::Prepare,&format!("{}.bak",uuid::Uuid::new_v4())).await?;
        } else { staging_preflight(stage).await?; }
        ensure!(!databases.is_empty(),"Select databases for backup readiness");
        for db in databases {
            let (_, mut client, _, _, _) = route(
                connection,
                password,
                db,
                PlanKind::PointInTime,
                crate::backup::SqlRun::Full,
                true,
            )
            .await?;
            let query=format!("USE {}; SELECT CAST(IS_MEMBER('db_owner') AS int) AS owner_role,CAST(HAS_PERMS_BY_NAME({},'DATABASE','CONTROL') AS int) AS control_db",ident(db),literal(db));
            let row = client.simple_query(query).await?.into_row().await?;
            if let Some(row) = row {
                if row.get::<i32,_>("owner_role")==Some(1)||row.get::<i32,_>("control_db")==Some(1) {
                    checks.push(pbsgui_ipc::SqlCheck{name:format!("Excessive privileges: {db}"),status:pbsgui_ipc::CheckStatus::Warn,detail:"Backup login has database ownership/control; routine backups need only selected backup permissions".into(),hint:Some("Create restricted credentials rather than using an owner/admin account".into())});
                }
            }
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    checks.push(pbsgui_ipc::SqlCheck{name:"Native backup readiness".into(),status:if result.is_ok(){pbsgui_ipc::CheckStatus::Ok}else{pbsgui_ipc::CheckStatus::Fail},detail:result.err().map(|e|format!("{e:#}")).unwrap_or_else(||"Selected database permissions, replica routing and local staging checks passed".into()),hint:Some("SQL service write access is verified by BACKUP itself. Provision only CONNECT/BACKUP DATABASE and optional BACKUP LOG; never add sysadmin to fix routine backups.".into())});
    checks
}

#[cfg(test)]
mod tests;
