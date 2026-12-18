//! Shared provisioning used by explicit browser credentials and invoking-user helpers.
use super::probe::{connect, SqlClient};
use anyhow::{ensure, Context};
use pbsgui_ipc::{SqlAuth, SqlConnection, SqlProvisionPlan, SqlReplica, SqlTemporaryCredentials};
use serde_json::{json, Value};
const CERT: &str = "PBSGui_Backup_Metadata_v12";
const CERT_LOGIN: &str = "PBSGui_Backup_Metadata_v12_Login";
pub const STATE: &str = include_str!("metadata-state.sql");
pub const META: &str = include_str!("metadata-backup.sql");
pub const TOPOLOGY: &str = include_str!("metadata-topology.sql");
pub fn ident(value: &str) -> String {
    format!("[{}]", value.replace(']', "]]"))
}
pub fn literal(value: &str) -> String {
    format!("N'{}'", value.replace('\'', "''"))
}
fn generated_password() -> String {
    // Retain 256 random bits and guarantee all four password complexity classes.
    format!("Q9!m{}", pbsgui_core::accounts::random_secret())
}
fn normalized(server: &str) -> (String, String) {
    let (host, instance) = server.split_once('\\').unwrap_or((server, ""));
    let instance = if instance.eq_ignore_ascii_case("MSSQLSERVER") {
        ""
    } else {
        instance
    };
    (
        host.trim_end_matches('.').to_ascii_lowercase(),
        instance.to_ascii_lowercase(),
    )
}
pub fn same_server(left: &str, right: &str) -> bool {
    let (left, li) = normalized(left);
    let (right, ri) = normalized(right);
    li == ri
        && (left == right
            || ((!left.contains('.') || !right.contains('.'))
                && left.split('.').next() == right.split('.').next()))
}
pub fn targets(plan: &SqlProvisionPlan) -> Vec<SqlReplica> {
    let mut out = vec![SqlReplica {
        server: plan.connection.server.clone(),
        relay_agent: plan.connection.relay_agent.clone(),
        port: plan.connection.port,
        trust_server_certificate: plan.connection.trust_server_certificate.clone(),
    }];
    for replica in &plan.connection.replicas {
        if !out.iter().any(|r| same_server(&r.server, &replica.server)) {
            out.push(replica.clone());
        }
    }
    out
}
fn validate(plan: &SqlProvisionPlan) -> anyhow::Result<()> {
    ensure!(plan.databases.len() <= 256, "Select one or more databases");
    ensure!(
        plan.login_name.encode_utf16().count() <= 128
            && !plan.login_name.trim().is_empty()
            && !plan.login_name.chars().any(char::is_control),
        "Enter a valid login name"
    );
    for db in &plan.databases {
        ensure!(
            db.encode_utf16().count() <= 128
                && !db.is_empty()
                && !db.chars().any(char::is_control)
                && !db.eq_ignore_ascii_case("tempdb"),
            "Invalid backup database"
        );
    }
    let stage = plan
        .connection
        .staging
        .as_ref()
        .context("Configure SQL staging and its local/shared read path before provisioning")?;
    ensure!(
        !stage.sql_path.is_empty() && !stage.read_path.is_empty(),
        "Both SQL-visible staging and engine-readable staging paths are required"
    );
    ensure!(targets(plan).len() <= 32, "Too many replica targets");
    Ok(())
}
async fn login(
    target: &SqlReplica,
    creds: &SqlTemporaryCredentials,
    invoker: bool,
) -> anyhow::Result<SqlClient> {
    ensure!(invoker||!matches!(creds.auth,SqlAuth::Integrated),"Browser/engine provisioning requires explicit temporary SQL or Windows credentials; integrated setup must run as the invoking desktop/CLI user");
    connect(
        &target.server,
        target.port,
        &creds.auth,
        creds.password.as_deref(),
        target.trust_server_certificate.as_ref(),
    )
    .await
    .map_err(|e| redact(e, creds.password.as_deref()))
}
fn redact(error: anyhow::Error, secret: Option<&str>) -> anyhow::Error {
    let text = format!("{error:#}");
    anyhow::anyhow!(match secret.filter(|s| !s.is_empty()) {
        Some(s) => text.replace(s, "[redacted]"),
        None => text,
    })
}
async fn rows(client: &mut SqlClient, sql: String) -> anyhow::Result<Vec<tiberius::Row>> {
    Ok(client.simple_query(sql).await?.into_first_result().await?)
}
fn text(row: &tiberius::Row, column: &str) -> String {
    row.get::<&str, _>(column).unwrap_or_default().to_string()
}
pub async fn preview(
    plan: &SqlProvisionPlan,
    creds: &SqlTemporaryCredentials,
    invoker: bool,
) -> anyhow::Result<Value> {
    preview_inner(plan, creds, invoker).await.map_err(|e| {
        redact(
            redact(e, creds.password.as_deref()),
            plan.windows_password.as_deref(),
        )
    })
}
async fn preview_inner(
    plan: &SqlProvisionPlan,
    creds: &SqlTemporaryCredentials,
    invoker: bool,
) -> anyhow::Result<Value> {
    validate(plan)?;
    let mut views = Vec::new();
    let mut available = Vec::<String>::new();
    let mut discovered = Vec::<SqlReplica>::new();
    let known = targets(plan);
    for target in &known {
        let mut client = login(target, creds, invoker).await?;
        let query=format!("SELECT SUSER_SNAME() AS identity_name,CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(128)) AS product_version,CAST(SERVERPROPERTY('IsIntegratedSecurityOnly') AS int) AS windows_only,CAST(HAS_PERMS_BY_NAME(NULL,NULL,'CONTROL SERVER') AS int) AS can_provision,CAST(CASE WHEN SUSER_ID({}) IS NULL THEN 0 ELSE 1 END AS int) AS login_exists",literal(plan.windows_account.as_deref().unwrap_or(&plan.login_name)));
        let row = rows(&mut client, query)
            .await?
            .into_iter()
            .next()
            .context("Instance identity unavailable")?;
        let identity = text(&row, "identity_name");
        if views.is_empty() {
            for db in rows(
                &mut client,
                "SELECT name FROM sys.databases WHERE database_id<>2 AND state=0 ORDER BY name"
                    .into(),
            )
            .await?
            {
                available.push(text(&db, "name"));
            }
        }
        let mixed = row.get::<i32, _>("windows_only") == Some(0);
        let server_permission = row.get::<i32, _>("can_provision") == Some(1);
        let exists = row.get::<i32, _>("login_exists") == Some(1);
        let mut dbs = Vec::new();
        for db in &plan.databases {
            let query=format!("SELECT CAST(HAS_PERMS_BY_NAME({db},'DATABASE','CONTROL') AS int) AS can_grant,CAST(DATABASEPROPERTYEX({db},'Updateability') AS nvarchar(128)) AS updateability,CAST(sys.fn_hadr_is_primary_replica({db}) AS int) AS is_primary;",db=literal(db));
            let row = rows(&mut client, query)
                .await?
                .into_iter()
                .next()
                .context("Database permissions unavailable")?;
            let is_secondary = row.get::<i32, _>("is_primary") == Some(0);
            dbs.push(json!({"database":db,"can_grant":row.get::<i32,_>("can_grant")==Some(1),"writable":!is_secondary && text(&row,"updateability")=="READ_WRITE","is_secondary":is_secondary}));
            let topology=format!("SELECT DISTINCT ar.replica_server_name FROM sys.databases d JOIN sys.availability_replicas local_replica ON local_replica.replica_id=d.replica_id JOIN sys.availability_replicas ar ON ar.group_id=local_replica.group_id WHERE d.name={}",literal(db));
            for row in rows(&mut client, topology).await? {
                let server = text(&row, "replica_server_name");
                if !server.is_empty() && !discovered.iter().any(|r| same_server(&r.server, &server))
                {
                    let saved = known
                        .iter()
                        .find(|r| same_server(&r.server, &server))
                        .cloned();
                    discovered.push(saved.unwrap_or(SqlReplica {
                        server,
                        relay_agent: None,
                        port: plan.connection.port,
                        trust_server_certificate: None,
                    }));
                }
            }
        }
        let service=rows(&mut client,"SELECT TOP 1 service_account FROM sys.dm_server_services WHERE servicename LIKE 'SQL Server (%'".into()).await.ok().and_then(|r|r.into_iter().next()).map(|r|text(&r,"service_account")).unwrap_or_default();
        views.push(json!({"server":target.server,"port":target.port.unwrap_or(1433),"identity":identity,"product_version":text(&row,"product_version"),"mixed_mode":mixed,"can_provision":server_permission,"login_exists":exists,"databases":dbs,"sql_service_identity":service}));
    }
    let missing: Vec<_> = discovered
        .iter()
        .filter(|r| !known.iter().any(|k| same_server(&r.server, &k.server)))
        .cloned()
        .collect();
    let mut clean = plan.clone();
    clean.windows_password = None;
    let token = pbsgui_core::accounts::digest(&serde_json::to_string(
        &json!({"plan":clean,"targets":views,"discovered":discovered}),
    )?);
    let databases_without_writable_primary: Vec<_> = plan
        .databases
        .iter()
        .filter(|database| {
            !views.iter().any(|v| {
                v["databases"].as_array().is_some_and(|dbs| {
                    dbs.iter().any(|d| {
                        d["database"].as_str() == Some(database.as_str()) && d["writable"] == true
                    })
                })
            })
        })
        .cloned()
        .collect();
    let allowed = views.iter().all(|v| {
        v["can_provision"] == true
            && (plan.repair_metadata
                || (v["login_exists"] == false
                    && (plan.windows_account.is_some() || v["mixed_mode"] == true)
                    && v["databases"].as_array().is_some_and(|dbs| {
                        dbs.iter().all(|d| {
                            d["is_secondary"] == true
                                || (d["writable"] == true && d["can_grant"] == true)
                        })
                    })))
    }) && missing.is_empty()
        && (plan.repair_metadata || databases_without_writable_primary.is_empty())
        && !plan.databases.is_empty();
    Ok(
        json!({"available_databases":available,"staging_commands":super::native::setup_commands(plan.connection.staging.as_ref().unwrap()),"engine_host":std::env::var("COMPUTERNAME").unwrap_or_default(),"identity":views.first().and_then(|v|v.get("identity")),"targets":views,"discovered_replicas":discovered,"unreviewed_replicas":missing,"databases_without_writable_primary":databases_without_writable_primary,"can_apply":allowed,"preview_token":token,"login_name":plan.windows_account.as_deref().unwrap_or(&plan.login_name),"databases":plan.databases,"log_backups":plan.log_backups,"sql_preview":grant_preview(plan),"instructions":"Review all discovered replica ports and certificates, then preview again. CONTROL SERVER is required on each instance; selected-database CONTROL is required only on writable primaries. AG secondaries receive database users and grants through replication. Every selected database needs an approved writable primary. Existing logins are never overwritten/adopted. Windows-only instances require an existing dedicated Windows identity or manual setup; mixed mode is never changed."}),
    )
}
pub fn grant_preview(plan: &SqlProvisionPlan) -> String {
    if plan.repair_metadata {
        return "Repair immutable certificate-signed metadata helpers on all reviewed instances. Grant VIEW SERVER STATE and VIEW ANY DEFINITION only to the metadata certificate principal (plus VIEW SERVER PERFORMANCE STATE on SQL Server 2022+). No runtime login, user, password or saved connection is changed.".into();
    }
    let login = plan.windows_account.as_deref().unwrap_or(&plan.login_name);
    let mut out=match &plan.windows_account{Some(_)=>format!("CREATE LOGIN {} FROM WINDOWS;\n",ident(login)),None=>format!("CREATE LOGIN {} WITH PASSWORD = N'<generated securely at apply>', SID = <same generated SID on all replicas>, CHECK_POLICY = ON, CHECK_EXPIRATION = OFF;\n",ident(login))};
    out.push_str("-- Install immutable certificate-signed master metadata procedures; grant runtime EXECUTE only.\n-- The metadata certificate principal receives bounded metadata-read rights; the runtime login receives no server-state grants.\n");
    for db in &plan.databases {
        if db.eq_ignore_ascii_case("master") {
            out.push_str(&format!("USE master; GRANT CONNECT,BACKUP DATABASE{} TO {}; -- Retain bounded helper EXECUTE rights.\n",if plan.log_backups{",BACKUP LOG"}else{""},ident(login)));
            continue;
        }
        out.push_str(&format!("-- Run database grants only on its writable primary; AG replication carries the user/SID.\nUSE {};\nCREATE USER {} FOR LOGIN {};\nGRANT CONNECT, BACKUP DATABASE{} TO {};\nDENY SELECT, INSERT, UPDATE, DELETE, EXECUTE TO {};\n",ident(db),ident(login),ident(login),if plan.log_backups{", BACKUP LOG"}else{""},ident(login),ident(login)));
    }
    out
}
async fn install_metadata(client: &mut SqlClient) -> anyhow::Result<()> {
    let password = generated_password();
    let sql=format!("USE master; IF CERT_ID({cert}) IS NULL CREATE CERTIFICATE {ci} ENCRYPTION BY PASSWORD={pw} WITH SUBJECT=N'PBSGui bounded backup metadata'; IF SUSER_ID({login}) IS NULL CREATE LOGIN {li} FROM CERTIFICATE {ci}; IF NOT EXISTS(SELECT 1 FROM sys.server_principals WHERE name={login} AND type='C') THROW 51010,'Metadata principal name is already in use',1; GRANT VIEW SERVER STATE, VIEW ANY DEFINITION TO {li}; IF TRY_CONVERT(int,SERVERPROPERTY('ProductMajorVersion'))>=16 EXEC(N'GRANT VIEW SERVER PERFORMANCE STATE TO {li}'); DECLARE @binary nvarchar(max)=CONVERT(nvarchar(max),CERTENCODED(CERT_ID({cert})),1); IF NOT EXISTS(SELECT 1 FROM msdb.sys.certificates WHERE name={cert}) EXEC(N'USE msdb; CREATE CERTIFICATE {ci} FROM BINARY = '+@binary); IF (SELECT thumbprint FROM master.sys.certificates WHERE name={cert})<>(SELECT thumbprint FROM msdb.sys.certificates WHERE name={cert}) THROW 51011,'Metadata certificate mismatch',1; EXEC(N'USE msdb; IF USER_ID({quoted_cert}) IS NULL CREATE USER {ci} FROM CERTIFICATE {ci}; GRANT SELECT ON dbo.backupset TO {ci}; GRANT SELECT ON dbo.backupmediafamily TO {ci}; GRANT SELECT ON dbo.backupfile TO {ci};');",cert=literal(CERT),ci=ident(CERT),pw=literal(&password),login=literal(CERT_LOGIN),li=ident(CERT_LOGIN),quoted_cert=literal(CERT).replace('\'',"''"));
    client.simple_query(sql).await?.into_results().await?;
    for (name, module) in [
        ("pbsgui_v12_state", STATE),
        ("pbsgui_v12_backup", META),
        ("pbsgui_v12_topology", TOPOLOGY),
    ] {
        let sql=format!("USE master; DECLARE @module nvarchar(max)={module}; IF OBJECT_ID({object},N'P') IS NULL EXEC(@module); ELSE IF REPLACE(OBJECT_DEFINITION(OBJECT_ID({object})),NCHAR(13)+NCHAR(10),NCHAR(10)) COLLATE Latin1_General_100_BIN2<>@module COLLATE Latin1_General_100_BIN2 THROW 51012,'An existing metadata procedure differs; review it rather than overwriting',1; IF NOT EXISTS(SELECT 1 FROM sys.crypt_properties cp JOIN sys.certificates c ON c.thumbprint=cp.thumbprint WHERE cp.major_id=OBJECT_ID({object}) AND c.name={cert}) ADD SIGNATURE TO OBJECT::dbo.{proc} BY CERTIFICATE {ci} WITH PASSWORD={pw};",module=literal(module.replace("\r\n","\n").trim_end()),object=literal(&format!("dbo.{name}")),proc=ident(name),cert=literal(CERT),ci=ident(CERT),pw=literal(&password));
        client.simple_query(sql).await?.into_results().await?;
    }
    Ok(())
}
pub struct Applied {
    pub connection: SqlConnection,
    pub password: Option<String>,
    pub message: String,
}
pub async fn repair_metadata(
    plan: &SqlProvisionPlan,
    creds: &SqlTemporaryCredentials,
    token: &str,
    confirmed: bool,
    invoker: bool,
) -> anyhow::Result<pbsgui_ipc::Reply> {
    ensure!(
        plan.repair_metadata && confirmed,
        "Preview and confirm metadata helper repair"
    );
    let view = preview(plan, creds, invoker).await?;
    ensure!(
        view["preview_token"].as_str() == Some(token) && view["can_apply"] == true,
        "Provisioning state changed or repair is blocked; preview again"
    );
    for target in targets(plan) {
        let operation = async {
            let mut client = login(&target, creds, invoker).await?;
            install_metadata(&mut client).await
        }
        .await;
        operation
            .map_err(|e| redact(e, creds.password.as_deref()))
            .with_context(|| format!("Metadata helper repair stopped on {}", target.server))?;
    }
    Ok(pbsgui_ipc::Reply::Finished { success: true, message: "SQL metadata helpers repaired on all reviewed instances. Existing backup logins, users, passwords and connection settings were preserved. Retry backup readiness.".into() })
}
pub async fn apply(
    plan: &SqlProvisionPlan,
    creds: &SqlTemporaryCredentials,
    token: &str,
    confirmed: bool,
    invoker: bool,
) -> anyhow::Result<Applied> {
    ensure!(!plan.repair_metadata, "Use the metadata repair operation");
    ensure!(!plan.windows_integrated,"Supply a dedicated Windows runtime account and its password. Service/computer-identity mapping requires the offline manual instructions, with a review of existing service-account privileges.");
    ensure!(
        confirmed,
        "Preview and explicitly confirm the credential changes before applying"
    );
    let view = preview(plan, creds, invoker).await?;
    ensure!(
        view["preview_token"].as_str() == Some(token),
        "Provisioning state changed; preview again before applying"
    );
    ensure!(view["can_apply"]==true,"Provisioning is not ready. Review permissions, existing-login conflicts, mixed mode, replica ports and certificate acceptance");
    if plan.windows_account.is_some() {
        ensure!(plan.windows_integrated||plan.windows_password.as_ref().is_some_and(|p|!p.is_empty()),"Enter the dedicated Windows runtime account password, or explicitly choose the engine service identity. No domain account is created.");
    }
    let password = if plan.windows_account.is_some() {
        plan.windows_password.clone()
    } else {
        Some(generated_password())
    };
    let sid = format!(
        "0x{}",
        uuid::Uuid::new_v4()
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    let login_name = plan.windows_account.as_deref().unwrap_or(&plan.login_name);
    let mut completed = Vec::new();
    for target in targets(plan) {
        let operation=async{
   let mut client=login(&target,creds,invoker).await?;install_metadata(&mut client).await?;
   let create=match &plan.windows_account{Some(_)=>format!("CREATE LOGIN {} FROM WINDOWS;",ident(login_name)),None=>format!("CREATE LOGIN {} WITH PASSWORD={},SID={sid},CHECK_POLICY=ON,CHECK_EXPIRATION=OFF;",ident(login_name),literal(password.as_deref().unwrap_or_default()))};
   // Each instance is transactional. Cross-instance partial results are reported.
   let mut sql=format!("USE master; SET XACT_ABORT ON; BEGIN TRANSACTION; IF SUSER_ID({name}) IS NOT NULL THROW 51020,'The requested login already exists; its password/permissions were not changed',1; {create} IF USER_ID({name}) IS NOT NULL THROW 51021,'Master user name already exists',1; CREATE USER {user} FOR LOGIN {user}; GRANT EXECUTE ON dbo.pbsgui_v12_state TO {user}; GRANT EXECUTE ON dbo.pbsgui_v12_backup TO {user}; GRANT EXECUTE ON dbo.pbsgui_v12_topology TO {user};",name=literal(login_name),user=ident(login_name));
   for db in &plan.databases{if db.eq_ignore_ascii_case("master") {sql.push_str(&format!(" GRANT CONNECT,BACKUP DATABASE{} TO {};",if plan.log_backups{",BACKUP LOG"}else{""},ident(login_name)));continue;}sql.push_str(&format!(" IF DATABASEPROPERTYEX({db},'Updateability')='READ_WRITE' BEGIN EXEC({grant}); END;",db=literal(db),grant=literal(&format!("USE {}; IF USER_ID({}) IS NOT NULL THROW 51022,'Database user already exists; review the conflict',1; CREATE USER {} FOR LOGIN {}; GRANT CONNECT,BACKUP DATABASE{} TO {}; DENY SELECT,INSERT,UPDATE,DELETE,EXECUTE TO {};",ident(db),literal(login_name),ident(login_name),ident(login_name),if plan.log_backups{",BACKUP LOG"}else{""},ident(login_name),ident(login_name)))));}
   sql.push_str(" COMMIT TRANSACTION;");client.simple_query(sql).await?.into_results().await?;Ok::<_,anyhow::Error>(())
  }.await;
        if let Err(error) = operation {
            let error = redact(
                redact(error, creds.password.as_deref()),
                password.as_deref(),
            );
            anyhow::bail!("Provisioning stopped on {}: {}. Already completed instances: {}. No existing password was reset. Review/remove only the newly created unused database users and login on those instances before retrying with this name; metadata helper installation is retained. Do not remove accounts used by existing jobs.",target.server,error,completed.join(", "));
        }
        completed.push(target.server);
    }
    let mut connection = plan.connection.clone();
    connection.auth = match &plan.windows_account {
        Some(name) if !plan.windows_integrated => SqlAuth::WindowsAccount {
            username: name.clone(),
        },
        Some(_) => SqlAuth::Integrated,
        None => SqlAuth::SqlLogin {
            username: plan.login_name.clone(),
        },
    };
    let stage = connection
        .staging
        .as_mut()
        .context("Missing staging configuration")?;
    stage.databases = plan.databases.clone();
    stage.log_backups = plan.log_backups;
    Ok(Applied{connection,password,message:format!("Created scoped credentials on {}. Database grants are applied on writable primaries and replicate with AG databases. Configure/verify staging-share permissions for the SQL service identities, then run backup readiness. No provisioning password was retained.",completed.join(", "))})
}
pub fn save_applied(applied: Applied) -> anyhow::Result<pbsgui_ipc::Reply> {
    let id = applied.connection.id.clone();
    if let Some(password) = &applied.password {
        crate::secrets::set(&crate::connstore::sql_secret_key(&id),password).context("SQL account was created, but its runtime secret could not be saved. The connection was not switched. Review the newly created unused login and remove it before re-running setup; do not reset/adopt existing logins.")?;
    }
    crate::connstore::sql_connections().save(applied.connection.clone()).context("SQL credentials were created and the runtime secret was stored, but the connection record could not be saved. Retry saving the connection with the same ID and a blank secret; do not recreate/reset the SQL login.")?;
    Ok(pbsgui_ipc::Reply::SqlProvisioned {
        connection: applied.connection,
        message: applied.message,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reflected_temporary_credentials_are_redacted_from_errors() {
        let error = anyhow::anyhow!("SQL returned provision-secret and runtime-secret");
        let clean = redact(
            redact(error, Some("provision-secret")),
            Some("runtime-secret"),
        )
        .to_string();
        assert!(!clean.contains("provision-secret") && !clean.contains("runtime-secret"));
        assert!(clean.contains("[redacted]"));
    }
    #[test]
    fn endpoint_matching_preserves_domains_instances_and_default_aliases() {
        assert!(same_server("DB01", "db01.example.test"));
        assert!(same_server("DB01\\MSSQLSERVER", "db01.example.test."));
        assert!(!same_server("db01.first.test", "db01.second.test"));
        assert!(!same_server("DB01\\ONE", "DB01\\TWO"));
        assert_eq!(ident("name]quoted"), "[name]]quoted]");
        assert_eq!(literal("name'quoted"), "N'name''quoted'");
    }
}
