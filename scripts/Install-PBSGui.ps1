# Run from an extracted package in elevated Windows PowerShell (5.1 or later).
[CmdletBinding()]
param(
    [string]$InstallDirectory = "$env:ProgramFiles\PBSGui",
    [ValidateSet('Service','Desktop','Web','Cli','All','Existing')][string]$Components,
    [switch]$CliOnly,
    [switch]$NonInteractive,
    [switch]$AddToPath,
    [switch]$OpenFirewall,
    [switch]$EnableWinRM,
    [string]$EnrollmentFile,
    [string]$ServiceStagingDirectory,
    [string]$FirewallRemoteAddress='LocalSubnet',
    [switch]$ConfigureWebOnly,
    [switch]$Uninstall,
    [switch]$Wipe,
    [switch]$Inventory,
    [switch]$FromUninstaller,
    [ValidateSet('Web','Cli')][string]$LaunchInterface,
    [switch]$PlanOnly
)
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -lt 6) {
    # Do not inherit PowerShell 7 (or user-writable) module overrides in an
    # elevated Windows PowerShell child launched by the installer.
    $env:PSModulePath=@("$PSHOME\Modules","$env:SystemRoot\System32\WindowsPowerShell\v1.0\Modules") -join ';'
}
Import-Module "$PSScriptRoot/PBSGui.Installer.psm1" -Force
try {
    if ($FromUninstaller -and -not $Uninstall) { throw '-FromUninstaller requires -Uninstall.' }
    if ($Uninstall -and $EnableWinRM) { throw 'WinRM setup is separate from uninstall.' }
    if ($Inventory) {
        Import-Module "$PSScriptRoot/PBSGui.Maintenance.psm1" -Force
        Get-PBSGuiLocalInventory $InstallDirectory | Format-List
        return
    }
    if ($Wipe -and -not $Uninstall) { throw '-Wipe requires -Uninstall.' }
    if (-not $Components -and -not $CliOnly -and -not $Uninstall -and -not $ConfigureWebOnly -and -not $LaunchInterface -and -not $PlanOnly -and -not $NonInteractive -and -not [Console]::IsInputRedirected) {
        Write-Host 'PBSGui local setup: 1 Install/upgrade  2 Inventory  3 Uninstall  4 Full wipe  5 WinRM check/setup  0 Exit'
        $operation=Read-Host 'Operation [1]'
        switch ($operation) {
            '0' { return }
            '2' { & "$PSScriptRoot/Manage-PBSGui.ps1" -Operation Inventory -InstallDirectory $InstallDirectory; return }
            '3' { $Uninstall=$true }
            '4' {
                if ((Read-Host 'Delete PBSGui settings, credentials and encryption keys permanently? Type WIPE') -cne 'WIPE') { return }
                $Uninstall=$true; $Wipe=$true
            }
            '5' {
                & "$PSScriptRoot/Manage-PBSGui.ps1" -Operation CheckWinRM
                if ((Read-Host 'Enable Windows PowerShell remoting locally? [y/N]') -match '^(y|yes)$') { & "$PSScriptRoot/Manage-PBSGui.ps1" -Operation EnableWinRM }
                return
            }
            { $_ -notin @('','1') } { throw 'Unknown setup operation.' }
        }
    }
    if ($LaunchInterface) {
        if ($LaunchInterface -eq 'Cli') { Start-Process -FilePath (Join-Path $InstallDirectory 'pbsgui-cli.exe') -Verb RunAs }
        else {
            Start-Process -FilePath powershell.exe -Verb RunAs -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File',('"'+$PSCommandPath+'"'),'-ConfigureWebOnly','-InstallDirectory',('"'+$InstallDirectory+'"'))
        }
        return
    }
    if ($ConfigureWebOnly -or $Uninstall) {
        if ($Components -or $CliOnly -or $PlanOnly -or ($ConfigureWebOnly -and $Uninstall)) { throw 'Choose one installer operation.' }
        if ($ConfigureWebOnly) { Initialize-PBSGuiWeb -InstallDirectory $InstallDirectory }
        else {
            Import-Module "$PSScriptRoot/PBSGui.Maintenance.psm1" -Force
            Remove-PBSGuiLocalInstallation -InstallDirectory $InstallDirectory -Wipe:$Wipe -FromUninstaller:$FromUninstaller
        }
        return
    }
    if ($CliOnly) {
        if ($Components -and $Components -ne 'Cli') { throw '-CliOnly cannot be combined with another component selection.' }
        $Components='Cli'
    }
    if (-not $Components) {
        if ($NonInteractive -or $PlanOnly -or [Console]::IsInputRedirected) { throw 'Specify -Components Service, Desktop, Web, Cli or All for unattended installation.' }
        Write-Host 'PBSGui installation (the shared backup engine is always installed)'
        Write-Host '1. Original desktop   2. Web interface   3. CLI   4. All three   5. Backup service only (SQL host)'
        if (-not (Test-Path -LiteralPath "$PSScriptRoot/pbsgui.exe")) { Write-Host 'This headless ZIP contains Web and CLI. Desktop/All need the unified Windows package.' }
        $choices=@{'1'='Desktop';'2'='Web';'3'='Cli';'4'='All';'5'='Service'}
        do { $choice=Read-Host 'Choose 1-5 (or Q to cancel)'; if ($choice -eq 'q') { return } } until ($choices.ContainsKey($choice))
        $Components=$choices[$choice]
    }
    $plan=Get-PBSGuiInstallPlan -PayloadDirectory $PSScriptRoot -InstallDirectory $InstallDirectory -Components $Components
    if ($PlanOnly) { $plan; return }
    Install-PBSGuiComponents -Plan $plan -NonInteractive:$NonInteractive -AddToPath:$AddToPath -OpenFirewall:$OpenFirewall -FirewallRemoteAddress $FirewallRemoteAddress -EnableWinRM:$EnableWinRM -EnrollmentFile $EnrollmentFile -ServiceStagingDirectory $ServiceStagingDirectory
} catch { Write-Error $_; exit 1 }
