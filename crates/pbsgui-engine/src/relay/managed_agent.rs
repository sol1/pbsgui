//! Service-only enrollment and SQL-host configuration. No local application IPC.
use super::{
    management::Enrollment,
    proto::{ControlMsg, ManagedAction},
    setup,
};
use anyhow::{ensure, Context};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
pub(super) static STAGING_GATE: tokio::sync::RwLock<()> = tokio::sync::RwLock::const_new(());

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    schema: u32,
    staging_root: String,
    #[serde(default)]
    staging_initialized: bool,
}
#[derive(Serialize, Deserialize)]
struct SqlService {
    name: String,
    account: String,
}
fn policy_path() -> PathBuf {
    crate::config::config_dir().join("managed-service.json")
}
fn pending_path() -> PathBuf {
    crate::config::config_dir().join("service-enrollment.pending.json")
}
pub fn enabled() -> bool {
    policy_path().exists()
}
fn read_bounded(path: &Path) -> anyhow::Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(65537)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= 65536,
        "Service configuration exceeds its size limit"
    );
    Ok(bytes)
}
fn policy() -> anyhow::Result<Policy> {
    let p: Policy = serde_json::from_slice(&read_bounded(&policy_path())?)
        .map_err(|_| anyhow::anyhow!("Invalid managed service configuration"))?;
    ensure!(p.schema == 1, "Unsupported managed service configuration");
    validate_root(Path::new(&p.staging_root))?;
    Ok(p)
}
fn validate_root(path: &Path) -> anyhow::Result<()> {
    ensure!(
        path.is_absolute() && !path.to_string_lossy().starts_with("\\\\"),
        "Service staging must be an absolute local dedicated folder"
    );
    ensure!(
        path.components()
            .all(|c| !matches!(c, std::path::Component::ParentDir)),
        "Parent traversal is not allowed in service staging"
    );
    fn normalized(path: &Path) -> String {
        let path = path.canonicalize().unwrap_or_else(|_| {
            path.parent()
                .and_then(|p| p.canonicalize().ok())
                .map(|p| p.join(path.file_name().unwrap_or_default()))
                .unwrap_or_else(|| path.to_path_buf())
        });
        path.to_string_lossy()
            .replace('/', "\\")
            .trim_start_matches("\\\\?\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    }
    let full = normalized(path);
    let config = normalized(&crate::config::config_dir());
    ensure!(
        path.file_name().is_some()
            && path.parent().is_some()
            && full != config
            && !full.starts_with(&(config.clone() + "\\"))
            && !config.starts_with(&(full.clone() + "\\")),
        "Staging must be outside application configuration and its parents"
    );
    for key in ["ProgramData", "SystemRoot", "ProgramFiles", "USERPROFILE"] {
        if let Some(value) = std::env::var_os(key) {
            let forbidden = normalized(Path::new(&value));
            ensure!(
                full != forbidden
                    && (key == "ProgramData" || !full.starts_with(&(forbidden + "\\"))),
                "Use a dedicated staging folder outside protected application/Windows/user folders"
            );
        }
    }
    let mut current = Some(path);
    while let Some(p) = current {
        if let Ok(metadata) = std::fs::symlink_metadata(p) {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                ensure!(
                    metadata.file_attributes() & 0x400 == 0,
                    "Service staging cannot use reparse points"
                );
            }
            ensure!(
                !metadata.file_type().is_symlink(),
                "Service staging cannot use symbolic links"
            );
        }
        current = p.parent();
    }
    Ok(())
}
pub fn prepare(enrollment: Option<&Path>, root: Option<&Path>, apply: bool) -> anyhow::Result<()> {
    let old = if enabled() { Some(policy()?) } else { None };
    if old.is_none() {
        ensure!(!crate::config::config_dir().join("web.json").exists() && !crate::config::config_dir().join("users.json").exists() && crate::connstore::sql_connections().list().is_empty() && crate::connstore::pbs_servers().list().is_empty() && crate::jobstore::JobStore::load().list().is_empty(),"This host is a PBSGui management installation. Install the service-only package on a separate SQL host; existing application settings were preserved");
    }
    let root = root
        .map(Path::to_path_buf)
        .or_else(|| old.as_ref().map(|p| PathBuf::from(&p.staging_root)))
        .unwrap_or_else(|| {
            crate::config::config_dir()
                .parent()
                .unwrap()
                .join("PBSGuiSqlStaging")
        });
    validate_root(&root)?;
    if let Some(old) = &old {
        ensure!(
            Path::new(&old.staging_root) == root,
            "Preserve the existing service staging root during upgrades"
        );
    }
    let bundle = if let Some(path) = enrollment {
        let bundle: Enrollment = serde_json::from_slice(&read_bounded(path)?)
            .map_err(|_| anyhow::anyhow!("Invalid service enrollment file"))?;
        bundle.validate()?;
        Some(bundle)
    } else {
        None
    };
    if apply {
        crate::config::ensure_dirs()?;
        if let Some(bundle) = bundle {
            crate::signed::write_atomic(&pending_path(), &serde_json::to_vec(&bundle)?)?;
        }
        crate::signed::write_atomic(
            &policy_path(),
            &serde_json::to_vec_pretty(&Policy {
                schema: 1,
                staging_root: root.to_string_lossy().into_owned(),
                staging_initialized: old.is_some_and(|p| p.staging_initialized),
            })?,
        )?;
        println!("Service-only role saved. Enrollment credentials are imported by the Windows service into its own credential vault and the protected pending copy is removed.");
    } else {
        println!("Service-only setup preflight passed. No settings changed.");
    }
    Ok(())
}
fn consume_enrollment() -> anyhow::Result<()> {
    if !pending_path().exists() {
        return Ok(());
    }
    let enrollment: Enrollment = serde_json::from_slice(&read_bounded(&pending_path())?)
        .map_err(|_| anyhow::anyhow!("Invalid pending service enrollment"))?;
    enrollment.validate()?;
    crate::secrets::set(setup::AGENT_TOKEN_KEY, &enrollment.token)?;
    ensure!(
        crate::secrets::get(setup::AGENT_TOKEN_KEY)?.as_deref() == Some(&enrollment.token),
        "Could not verify service credential storage"
    );
    let file = setup::AgentFile {
        proxy_addr: enrollment.proxy_addr,
        proxy_fingerprint: enrollment.proxy_fingerprint,
        agent_name: enrollment.agent_name,
    };
    crate::signed::write_atomic(
        &setup::agent_file_path(),
        &serde_json::to_vec_pretty(&file)?,
    )?;
    std::fs::remove_file(pending_path())?;
    Ok(())
}
pub async fn run() -> anyhow::Result<()> {
    policy()?;
    consume_enrollment()?;
    if let Some(f) = setup::load_agent_file() {
        let token = crate::secrets::get(setup::AGENT_TOKEN_KEY)?.context(
            "No service enrollment credential is stored; import an enrollment file during setup",
        )?;
        let cfg = super::agent::AgentConfig {
            proxy_addr: f.proxy_addr,
            proxy_fingerprint: f.proxy_fingerprint,
            agent_name: f.agent_name,
            token,
        };
        super::agent::run_agent(
            cfg,
            std::sync::Arc::new(super::agent::VdiDeviceRunner),
            tokio_util::sync::CancellationToken::new(),
        )
        .await;
    } else {
        tracing::info!("Service-only installation is waiting for enrollment. Download an enrollment file from PBSGui Backup Services and import it with service setup.");
        std::future::pending::<()>().await;
    }
    Ok(())
}
fn validate_writers(services: &[SqlService], writers: &[String]) -> anyhow::Result<()> {
    ensure!(
        !writers.is_empty() && writers.len() <= 64,
        "Select the local SQL service accounts allowed to write"
    );
    ensure!(
        writers
            .iter()
            .all(|w| services.iter().any(|s| s.account.eq_ignore_ascii_case(w))),
        "Writer identities must match SQL Database Engine services installed on this host"
    );
    Ok(())
}
async fn query(action: ManagedAction) -> anyhow::Result<Value> {
    let mut p = policy()?;
    let services: Vec<SqlService> = serde_json::from_value(
        windows_setup(&p.staging_root, None, p.staging_initialized, None).await?,
    )
    .context("Reading SQL service identities")?;
    let current = crate::config::config_dir().join("relay-staging.json");
    if let ManagedAction::Configure { writer_identities } = action {
        let _guard = STAGING_GATE.try_write().map_err(|_| {
            anyhow::anyhow!("Wait for active staging transfers before changing SQL service access")
        })?;
        validate_writers(&services, &writer_identities)?;
        windows_setup(
            &p.staging_root,
            Some(&writer_identities),
            p.staging_initialized,
            Some(&services),
        )
        .await?;
        p.staging_initialized = true;
        crate::signed::write_atomic(&policy_path(), &serde_json::to_vec_pretty(&p)?)?;
        let stage = pbsgui_ipc::SqlStaging {
            sql_path: p.staging_root.clone(),
            read_path: p.staging_root.clone(),
            databases: vec![],
            log_backups: false,
            follow_primary: false,
            writer_identities,
        };
        crate::signed::write_atomic(&current, &serde_json::to_vec_pretty(&stage)?)?;
    }
    let stage = if current.exists() {
        Some(serde_json::from_slice::<pbsgui_ipc::SqlStaging>(
            &read_bounded(&current)?,
        )?)
    } else {
        None
    };
    Ok(
        json!({"staging_root":p.staging_root,"sql_services":services,"writer_identities":stage.map(|s|s.writer_identities).unwrap_or_default(),"configured":current.exists(),"build":option_env!("PBSGUI_BUILD").unwrap_or("development")}),
    )
}
pub async fn serve(
    stream: &mut tokio_rustls::client::TlsStream<tokio::net::TcpStream>,
    action: ManagedAction,
) -> anyhow::Result<u64> {
    let view = query(action).await?;
    super::proto::write_control(stream, &ControlMsg::ManagedInfo { view }).await?;
    super::proto::write_control(
        stream,
        &ControlMsg::End {
            ok: true,
            error: None,
        },
    )
    .await?;
    Ok(0)
}

#[cfg(windows)]
async fn windows_setup(
    root: &str,
    writers: Option<&[String]>,
    initialized: bool,
    services: Option<&[SqlService]>,
) -> anyhow::Result<Value> {
    use base64::Engine;
    let data = base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(
        &json!({"root":root,"writers":writers,"initialized":initialized,"services":services}),
    )?);
    let script=r#"$ErrorActionPreference='Stop'
[Console]::OutputEncoding=New-Object Text.UTF8Encoding($false)
$env:PSModulePath="$PSHOME\Modules;$env:SystemRoot\System32\WindowsPowerShell\v1.0\Modules"
$data=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('@@DATA@@'))|ConvertFrom-Json
$services=if($null -ne $data.services){@($data.services)}else{@(Get-ChildItem 'HKLM:\SYSTEM\CurrentControlSet\Services' | Where-Object {$_.PSChildName -eq 'MSSQLSERVER' -or $_.PSChildName -like 'MSSQL$*'} | ForEach-Object {$r=Get-ItemProperty -LiteralPath $_.PSPath; $account=$r.ObjectName; if($account -eq 'LocalSystem'){$account='NT AUTHORITY\SYSTEM'}; [pscustomobject]@{name=$_.PSChildName;account=$account}})}
if ($null -ne $data.writers) {
 $root=[IO.Path]::GetFullPath($data.root)
 $marker=Join-Path $root '.pbsgui-service-staging'
 $trusted=@('S-1-5-18','S-1-5-32-544')
 $identity=[Security.Principal.WindowsIdentity]::GetCurrent()
 if(([Security.Principal.WindowsPrincipal]::new($identity)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)){$trusted+=$identity.User.Value}
 try{$trusted+=([Security.Principal.NTAccount]'NT SERVICE\TrustedInstaller').Translate([Security.Principal.SecurityIdentifier]).Value}catch{}
 $danger=[Security.AccessControl.FileSystemRights]'DeleteSubdirectoriesAndFiles,Delete,ChangePermissions,TakeOwnership'
 $ancestor=$root
 while($ancestor){
   if(Test-Path -LiteralPath $ancestor){
     $item=Get-Item -LiteralPath $ancestor -Force
     if(-not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)){throw 'Unsafe staging ancestor'}
     $existingAcl=Get-Acl -LiteralPath $ancestor
     if($existingAcl.GetOwner([Security.Principal.SecurityIdentifier]).Value -notin $trusted){throw 'Staging ancestors must be administrator-owned'}
     foreach($rule in $existingAcl.GetAccessRules($true,$true,[Security.Principal.SecurityIdentifier])){
       if($rule.AccessControlType -eq 'Allow' -and -not ($rule.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly) -and $rule.IdentityReference.Value -notin $trusted -and ($rule.FileSystemRights -band $danger)){throw 'An untrusted identity can replace a staging ancestor; choose a protected parent folder'}
     }
   }
   $next=Split-Path $ancestor -Parent
   if($next -eq $ancestor){break};$ancestor=$next
 }
 if (Test-Path -LiteralPath $root) {
   if (-not $data.initialized) {throw 'Use a new dedicated staging folder; an existing folder cannot be adopted remotely'}
   $item=Get-Item -LiteralPath $root -Force
   if (-not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {throw 'Unsafe staging folder'}
   $owner=(Get-Acl -LiteralPath $root).GetOwner([Security.Principal.SecurityIdentifier]).Value
   if ($owner -notin @('S-1-5-18','S-1-5-32-544')) {throw 'Staging folder must be owned by Administrators or SYSTEM'}
 }
 $acl=New-Object Security.AccessControl.DirectorySecurity
 $acl.SetOwner((New-Object Security.Principal.SecurityIdentifier('S-1-5-32-544')))
 $acl.SetAccessRuleProtection($true,$false)
 foreach ($sid in @('S-1-5-18','S-1-5-32-544')) {
   $acl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule((New-Object Security.Principal.SecurityIdentifier($sid)),'FullControl','ContainerInherit,ObjectInherit','None','Allow')))
 }
 foreach ($writer in $data.writers) {
   if (-not @($services | Where-Object {$_.account -ieq $writer}).Count) {throw 'Writer is not a local SQL Database Engine service identity'}
   $sid=(New-Object Security.Principal.NTAccount($writer)).Translate([Security.Principal.SecurityIdentifier])
   if ($sid.Value -notin @('S-1-5-18','S-1-5-32-544')) {
      $acl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule($sid,'ReadAndExecute,Write','None','None','Allow')))
      $acl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule($sid,'Modify','ContainerInherit,ObjectInherit','InheritOnly','Allow')))
   }
 }
 if(Test-Path -LiteralPath $root){Set-Acl -LiteralPath $root -AclObject $acl}
 else{[IO.Directory]::CreateDirectory($root,$acl)|Out-Null}
 [IO.File]::WriteAllText($marker,'PBSGui managed SQL staging v1')
}
ConvertTo-Json -InputObject @($services) -Compress
"#.replace("@@DATA@@",&data);
    let encoded = base64::engine::general_purpose::STANDARD.encode(
        script
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    let exe = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"))
        .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let mut cmd = tokio::process::Command::new(exe);
    cmd.args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded])
        .creation_flags(0x08000000)
        .kill_on_drop(true);
    let result = tokio::time::timeout(std::time::Duration::from_secs(30), cmd.output())
        .await
        .context("SQL service setup timed out")??;
    ensure!(
        result.status.success(),
        "SQL host staging setup failed: {}",
        String::from_utf8_lossy(&result.stderr).trim()
    );
    Ok(serde_json::from_slice(&result.stdout)?)
}
#[cfg(not(windows))]
async fn windows_setup(
    _root: &str,
    _writers: Option<&[String]>,
    _initialized: bool,
    _services: Option<&[SqlService]>,
) -> anyhow::Result<Value> {
    anyhow::bail!("Managed SQL host services require Windows")
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "requires elevated disposable Windows staging ACL fixture; selected by OFF-14"]
    async fn managed_service_native_acl_protects_root_and_preserves_unrelated_folders(
    ) -> anyhow::Result<()> {
        use anyhow::{ensure, Context};
        let parent = std::env::var_os("ProgramData")
            .map(std::path::PathBuf::from)
            .context("ProgramData missing")?;
        let fixture = tempfile::Builder::new()
            .prefix("PBSGui-service-acl-test-")
            .tempdir_in(&parent)?;
        let base = fixture.path().to_path_buf();
        ensure!(
            base.canonicalize()?.starts_with(parent.canonicalize()?),
            "Fixture escaped ProgramData"
        );
        let root = base.join("staging");
        let services = vec![super::SqlService {
            name: "permission-fixture-only".into(),
            account: "NT AUTHORITY\\LOCAL SERVICE".into(),
        }];
        let writers = vec![services[0].account.clone()];
        super::validate_writers(&services, &writers)?;
        super::windows_setup(
            root.to_str().unwrap(),
            Some(&writers),
            false,
            Some(&services),
        )
        .await?;
        let quoted = root.to_string_lossy().replace('\'', "''");
        let verify=crate::port_access::powershell(format!(r"$ErrorActionPreference='Stop';$env:PSModulePath=$PSHOME+'\Modules;'+$env:SystemRoot+'\System32\WindowsPowerShell\v1.0\Modules';$acl=Get-Acl -LiteralPath '{quoted}';if(-not $acl.AreAccessRulesProtected){{throw 'Inheritance remained enabled'}};if($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -ne 'S-1-5-32-544'){{throw 'Wrong owner'}};foreach($r in $acl.GetAccessRules($true,$true,[Security.Principal.SecurityIdentifier])){{if($r.IdentityReference.Value -notin @('S-1-5-18','S-1-5-32-544','S-1-5-19')){{throw 'Unexpected staging principal'}};if($r.IdentityReference.Value -eq 'S-1-5-19' -and -not ($r.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly) -and ($r.FileSystemRights -band [Security.AccessControl.FileSystemRights]::Delete)){{throw 'SQL writer can replace the staging root'}}}};'Protected staging ACL verified'")).await?;
        ensure!(verify.success, "{}", verify.stderr);
        super::windows_setup(
            root.to_str().unwrap(),
            Some(&writers),
            true,
            Some(&services),
        )
        .await?;
        let unrelated = base.join("unrelated");
        std::fs::create_dir(&unrelated)?;
        std::fs::write(unrelated.join("keep.txt"), b"preserve this unrelated file")?;
        ensure!(
            super::windows_setup(
                unrelated.to_str().unwrap(),
                Some(&writers),
                false,
                Some(&services)
            )
            .await
            .is_err(),
            "Adopted an unrelated existing directory"
        );
        ensure!(
            std::fs::read(unrelated.join("keep.txt"))? == b"preserve this unrelated file",
            "Unrelated contents changed"
        );
        let link = base.join("junction");
        let create = crate::port_access::powershell(format!(
            "New-Item -ItemType Junction -Path '{}' -Target '{}' -ErrorAction Stop | Out-Null",
            link.to_string_lossy().replace('\'', "''"),
            unrelated.to_string_lossy().replace('\'', "''")
        ))
        .await?;
        ensure!(
            create.success,
            "Could not create the isolated junction fixture"
        );
        ensure!(
            super::windows_setup(
                link.to_str().unwrap(),
                Some(&writers),
                true,
                Some(&services)
            )
            .await
            .is_err(),
            "Configured staging through a junction"
        );
        std::fs::remove_dir(&link)?;
        ensure!(
            std::fs::read(unrelated.join("keep.txt"))? == b"preserve this unrelated file",
            "Junction target changed"
        );
        Ok(())
    }
    #[test]
    fn only_actual_local_sql_service_accounts_can_receive_staging_write_access() {
        let services = vec![super::SqlService {
            name: "MSSQLSERVER".into(),
            account: "DOMAIN\\sqlsvc".into(),
        }];
        assert!(super::validate_writers(&services, &["domain\\SQLSVC".into()]).is_ok());
        for writers in [
            vec![],
            vec!["Everyone".into()],
            vec!["DOMAIN\\unrelated".into()],
        ] {
            assert!(super::validate_writers(&services, &writers).is_err());
        }
    }
    #[test]
    fn pending_enrollment_is_imported_then_removed_without_persisting_token_in_role_files() {
        let name = format!("unit-{}", uuid::Uuid::new_v4().simple());
        let enrollment = super::Enrollment {
            schema: 1,
            agent_name: name.clone(),
            proxy_addr: "127.0.0.1:8317".into(),
            proxy_fingerprint: "a".repeat(64),
            token: "b".repeat(64),
        };
        std::fs::create_dir_all(crate::config::config_dir()).unwrap();
        let previous = std::fs::read(super::setup::agent_file_path()).ok();
        std::fs::write(
            super::pending_path(),
            serde_json::to_vec(&enrollment).unwrap(),
        )
        .unwrap();
        super::consume_enrollment().unwrap();
        assert!(!super::pending_path().exists());
        assert_eq!(
            crate::secrets::get(super::setup::AGENT_TOKEN_KEY)
                .unwrap()
                .as_deref(),
            Some(enrollment.token.as_str())
        );
        let saved = std::fs::read_to_string(super::setup::agent_file_path()).unwrap();
        assert!(saved.contains(&name) && !saved.contains(&enrollment.token));
        crate::secrets::delete(super::setup::AGENT_TOKEN_KEY).unwrap();
        if let Some(bytes) = previous {
            std::fs::write(super::setup::agent_file_path(), bytes).unwrap();
        } else {
            std::fs::remove_file(super::setup::agent_file_path()).unwrap();
        }
    }
}
