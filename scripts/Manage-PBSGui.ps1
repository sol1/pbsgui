# Local Server Core maintenance; no remote session is needed for removal.
#requires -Version 5.1
[CmdletBinding()]
param(
    [ValidateSet('Inventory','CheckWinRM','EnableWinRM','Uninstall','PurgeCurrentUserCredentials')][string]$Operation='Inventory',
    [string]$InstallDirectory,
    [string]$ExpectedComputerName,
    [string]$ComputerName='localhost',
    [Management.Automation.PSCredential]$Credential,
    [switch]$UseSSL,
    [string[]]$WinRMRemoteAddress=@('LocalSubnet'),
    [switch]$Wipe
)
$ErrorActionPreference='Stop'
if ($PSVersionTable.PSVersion.Major -lt 6) { $env:PSModulePath="$PSHOME\Modules;$env:SystemRoot\System32\WindowsPowerShell\v1.0\Modules" }
Import-Module "$PSScriptRoot/PBSGui.Maintenance.psm1" -Force
try {
    Assert-PBSGuiTarget $ExpectedComputerName
    if ($Wipe -and $Operation -ne 'Uninstall') { throw '-Wipe requires -Operation Uninstall.' }
    if ($ComputerName -ne 'localhost' -and $Operation -ne 'CheckWinRM') { throw 'Only CheckWinRM accepts a remote ComputerName. Run all changes locally on the target server.' }
    switch ($Operation) {
        Inventory { Get-PBSGuiLocalInventory $InstallDirectory | Format-List }
        CheckWinRM {
            $result=Test-PBSGuiWinRM -ComputerName $ComputerName -Credential $Credential -UseSSL:$UseSSL
            $result | Format-List
            if (-not $result.Success) { exit 1 }
        }
        EnableWinRM { Enable-PBSGuiWinRM -RemoteAddress $WinRMRemoteAddress }
        Uninstall { Remove-PBSGuiLocalInstallation -InstallDirectory $InstallDirectory -ExpectedComputerName $ExpectedComputerName -Wipe:$Wipe }
        PurgeCurrentUserCredentials { Remove-PBSGuiCurrentCredentials }
    }
} catch { Write-Error $_; exit 1 }
