[CmdletBinding()]
param(
    [Parameter(Mandatory)][string[]]$Databases,
    [string]$LoginName = 'pbsBackupUser',
    [switch]$LogBackups,
    [string]$WindowsAccount,
    # For an AG use the SAME explicitly supplied SID/password on every replica.
    # Without these, a standalone script generates both inside SQL Server.
    [string]$LoginSid,
    [string]$MetadataDirectory = (Join-Path $PSScriptRoot 'sql-metadata')
)
$ErrorActionPreference='Stop'
function Sql-Literal([string]$Value) { "N'" + $Value.Replace("'","''") + "'" }
function Sql-Name([string]$Value) {
    if ([string]::IsNullOrWhiteSpace($Value) -or $Value.Length -gt 128 -or $Value -match '[\x00-\x1F\x7F]') { throw 'Invalid SQL identifier.' }
    '[' + $Value.Replace(']',']]') + ']'
}
if ($LoginSid -and $LoginSid -notmatch '^0x[0-9a-fA-F]{32}$') { throw 'LoginSid must be a 16-byte hex SID.' }
if (-not $Databases.Count -or $Databases.Count -gt 256 -or 'tempdb' -in $Databases) { throw 'Choose 1-256 backup databases; tempdb cannot be backed up.' }
if ($WindowsAccount) { $LoginName=$WindowsAccount }
$name=Sql-Name $LoginName
$literal=Sql-Literal $LoginName
$sql=[Collections.Generic.List[string]]::new()
$sql.Add('-- Review before executing. Run on each instance as a TEMPORARY provisioning administrator.')
$sql.Add('-- Generated runtime password is shown ONCE locally. Never retain provisioning credentials.')
$sql.Add('-- For AGs: supply the same LoginSid, and replace @runtimePassword below with the SAME secure password on all replicas.')
$sql.Add("USE master; SET NOCOUNT ON; SET XACT_ABORT ON;")
$sql.Add("IF SUSER_ID($literal) IS NOT NULL THROW 51020,'Login already exists; nothing was reset or adopted',1;")
if (-not $WindowsAccount) {
    $sql.Add("IF SERVERPROPERTY('IsIntegratedSecurityOnly')<>0 THROW 51021,'Mixed mode required. Map an existing dedicated Windows account instead; do not automatically enable mixed mode',1;")
}
$sql.Add("DECLARE @certificatePassword nvarchar(128)=CONVERT(nvarchar(128),CRYPT_GEN_RANDOM(32),2);")
$sql.Add("IF CERT_ID(N'PBSGui_Backup_Metadata_v12') IS NULL EXEC(N'CREATE CERTIFICATE [PBSGui_Backup_Metadata_v12] ENCRYPTION BY PASSWORD='''+@certificatePassword+N''' WITH SUBJECT=N''PBSGui bounded backup metadata''');")
$sql.Add("IF SUSER_ID(N'PBSGui_Backup_Metadata_v12_Login') IS NULL CREATE LOGIN [PBSGui_Backup_Metadata_v12_Login] FROM CERTIFICATE [PBSGui_Backup_Metadata_v12];")
$sql.Add("IF NOT EXISTS(SELECT 1 FROM sys.server_principals WHERE name=N'PBSGui_Backup_Metadata_v12_Login' AND type='C') THROW 51022,'Metadata principal conflict',1;")
$sql.Add("GRANT VIEW SERVER STATE TO [PBSGui_Backup_Metadata_v12_Login]; GRANT VIEW ANY DEFINITION TO [PBSGui_Backup_Metadata_v12_Login]; IF TRY_CONVERT(int,SERVERPROPERTY('ProductMajorVersion'))>=16 EXEC(N'GRANT VIEW SERVER PERFORMANCE STATE TO [PBSGui_Backup_Metadata_v12_Login]');")
$sql.Add("DECLARE @binary nvarchar(max)=CONVERT(nvarchar(max),CERTENCODED(CERT_ID(N'PBSGui_Backup_Metadata_v12')),1); IF NOT EXISTS(SELECT 1 FROM msdb.sys.certificates WHERE name=N'PBSGui_Backup_Metadata_v12') EXEC(N'USE msdb; CREATE CERTIFICATE [PBSGui_Backup_Metadata_v12] FROM BINARY = '+@binary);")
$sql.Add("IF (SELECT thumbprint FROM master.sys.certificates WHERE name=N'PBSGui_Backup_Metadata_v12')<>(SELECT thumbprint FROM msdb.sys.certificates WHERE name=N'PBSGui_Backup_Metadata_v12') THROW 51023,'Metadata certificate mismatch',1;")
$sql.Add("EXEC(N'USE msdb; IF USER_ID(N''PBSGui_Backup_Metadata_v12'') IS NULL CREATE USER [PBSGui_Backup_Metadata_v12] FROM CERTIFICATE [PBSGui_Backup_Metadata_v12]; GRANT SELECT ON dbo.backupset TO [PBSGui_Backup_Metadata_v12]; GRANT SELECT ON dbo.backupmediafamily TO [PBSGui_Backup_Metadata_v12]; GRANT SELECT ON dbo.backupfile TO [PBSGui_Backup_Metadata_v12];');")
foreach ($module in @(@('metadata-state.sql','pbsgui_v12_state'),@('metadata-backup.sql','pbsgui_v12_backup'),@('metadata-topology.sql','pbsgui_v12_topology'))) {
    $definition=([IO.File]::ReadAllText((Join-Path $MetadataDirectory $module[0]))).Replace("`r`n","`n").TrimEnd()
    $body=Sql-Literal $definition
    $object=Sql-Literal ('dbo.'+$module[1])
    $proc='dbo.'+(Sql-Name $module[1])
    $sql.Add("DECLARE @module_$($module[1]) nvarchar(max)=$body; IF OBJECT_ID($object,N'P') IS NULL EXEC(@module_$($module[1])); ELSE IF REPLACE(OBJECT_DEFINITION(OBJECT_ID($object)),NCHAR(13)+NCHAR(10),NCHAR(10)) COLLATE Latin1_General_100_BIN2<>@module_$($module[1]) COLLATE Latin1_General_100_BIN2 THROW 51024,'Existing metadata module differs; review rather than overwrite',1;")
    $sql.Add("IF NOT EXISTS(SELECT 1 FROM sys.crypt_properties cp JOIN sys.certificates c ON c.thumbprint=cp.thumbprint WHERE cp.major_id=OBJECT_ID($object) AND c.name=N'PBSGui_Backup_Metadata_v12') EXEC(N'ADD SIGNATURE TO OBJECT::$proc BY CERTIFICATE [PBSGui_Backup_Metadata_v12] WITH PASSWORD='''+@certificatePassword+N'''');")
}
if ($LoginSid -and -not $WindowsAccount) {
    $sql.Add("DECLARE @runtimePassword nvarchar(128)=N'<REPLACE_WITH_SAME_SECURE_PASSWORD_ON_ALL_REPLICAS>'; IF @runtimePassword=N'<REPLACE_WITH_SAME_SECURE_PASSWORD_ON_ALL_REPLICAS>' THROW 51026,'Set the same runtime password on every replica before running',1;")
} else {
    $sql.Add('DECLARE @runtimePassword nvarchar(128)=N''Pbs9!''+CONVERT(nvarchar(128),CRYPT_GEN_RANDOM(32),2);')
}
$sidExpression=if($LoginSid){$LoginSid}else{'CRYPT_GEN_RANDOM(16)'}
$sql.Add("DECLARE @runtimeSid varbinary(16)=$sidExpression;")
$sql.Add('BEGIN TRANSACTION;')
if ($WindowsAccount) {
    $sql.Add("CREATE LOGIN $name FROM WINDOWS;")
} else {
    $sql.Add("EXEC(N'CREATE LOGIN $name WITH PASSWORD='''+@runtimePassword+N''', SID='+CONVERT(nvarchar(max),@runtimeSid,1)+N', CHECK_POLICY=ON,CHECK_EXPIRATION=OFF;');")
}
$sql.Add("CREATE USER $name FOR LOGIN $name; GRANT EXECUTE ON dbo.pbsgui_v12_state TO $name; GRANT EXECUTE ON dbo.pbsgui_v12_backup TO $name; GRANT EXECUTE ON dbo.pbsgui_v12_topology TO $name;")
foreach ($database in $Databases) {
    $db=Sql-Name $database; $dbLiteral=Sql-Literal $database
    $log=if($LogBackups){',BACKUP LOG'}else{''}
    $grant=if($database -ieq 'master'){"USE master; GRANT CONNECT,BACKUP DATABASE$log TO $name;"}else{"USE $db; IF USER_ID($literal) IS NOT NULL THROW 51025,'Database user exists; review conflict',1; CREATE USER $name FOR LOGIN $name; GRANT CONNECT,BACKUP DATABASE$log TO $name; DENY SELECT,INSERT,UPDATE,DELETE,EXECUTE TO $name;"}
    $sql.Add("IF DATABASEPROPERTYEX($dbLiteral,'Updateability')='READ_WRITE' EXEC($(Sql-Literal $grant)); -- Database users are provisioned on writable primaries.")
}
$sql.Add('COMMIT TRANSACTION;')
if (-not $WindowsAccount) { $sql.Add("SELECT $literal AS backup_login,@runtimePassword AS runtime_password,CONVERT(nvarchar(max),@runtimeSid,1) AS login_sid; -- Save only in engine secret store, then clear this output.") }
$sql -join "`r`n"
