[CmdletBinding()]
param()
$ErrorActionPreference='Stop'
$metadata=Join-Path (Split-Path $PSScriptRoot -Parent) 'crates/pbsgui-engine/src/sql'
$generator=Join-Path $PSScriptRoot 'New-PBSGuiSqlCredentialScript.ps1'
function Assert([bool]$Condition,[string]$Message){if(-not $Condition){throw $Message}}
$script=& $generator -Databases @('Orders','Quoted]Db') -LoginName "backup'login" -LogBackups -MetadataDirectory $metadata
Assert ($script.Contains("GRANT CONNECT,BACKUP DATABASE,BACKUP LOG TO [backup''login]")) 'Missing scoped log-backup grant.'
Assert ($script.Contains('USE [Quoted]]Db]')) 'Database identifier escaping failed.'
Assert ($script.Contains("SUSER_ID(N'backup''login')")) 'Login literal escaping failed.'
Assert ($script.Contains('CRYPT_GEN_RANDOM(32)')) 'Runtime password is not generated cryptographically.'
Assert ($script.Contains('Login already exists; nothing was reset or adopted')) 'Existing-login conflict guard missing.'
Assert ($script.Contains('DENY SELECT,INSERT,UPDATE,DELETE,EXECUTE')) 'Runtime table/execute restrictions missing.'
Assert (-not $script.Contains('ADD SERVER ROLE') -and -not $script.Contains('ALTER SERVER ROLE')) 'Runtime account received a server role.'
Assert ($script.Contains('GRANT VIEW SERVER STATE TO [PBSGui_Backup_Metadata_v12_Login]')) 'Metadata signing principal lacks its bounded module capability.'
Assert (-not $script.Contains('GRANT VIEW SERVER STATE TO [backup''login]')) 'Runtime account received broad server-state rights.'
Assert ($script.Contains('bs.name=@operation') -and $script.Contains('mf.physical_device_name=@device')) 'Exact backup-history correlation missing.'
$windows=& $generator -Databases @('Orders') -WindowsAccount 'DOMAINBackup' -MetadataDirectory $metadata
Assert ($windows.Contains('CREATE LOGIN [DOMAINBackup] FROM WINDOWS;')) 'Existing Windows mapping missing.'
Assert (-not $windows.Contains('CREATE LOGIN [DOMAINBackup] WITH PASSWORD')) 'Windows mapping attempted a SQL password.'
$ag=& $generator -Databases @('Orders') -LoginSid '0x00112233445566778899aabbccddeeff' -MetadataDirectory $metadata
Assert ($ag.Contains('Set the same runtime password on every replica before running')) 'Manual AG setup could silently generate different passwords.'
$rejected=$false
try { & $generator -Databases @('tempdb') -MetadataDirectory $metadata | Out-Null } catch { $rejected=$true }
Assert $rejected 'tempdb was accepted for backup.'
Write-Output 'Offline SQL script generation, scoped grants, escaping, existing-login guards and AG consistency checks passed. Live SQL execution is not implied.'
