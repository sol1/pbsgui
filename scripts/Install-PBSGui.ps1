# Run from an extracted package in elevated Windows PowerShell (5.1 or later).
[CmdletBinding()]
param(
    [string]$InstallDirectory = "$env:ProgramFiles\PBSGui",
    [ValidateSet('Desktop','Web','Cli','All')][string]$Components,
    [switch]$CliOnly,
    [switch]$NonInteractive,
    [switch]$AddToPath,
    [switch]$OpenFirewall,
    [string]$FirewallRemoteAddress='LocalSubnet',
    [switch]$ConfigureWebOnly,
    [switch]$Uninstall,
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
        else { Uninstall-PBSGuiServices -InstallDirectory $InstallDirectory }
        return
    }
    if ($CliOnly) {
        if ($Components -and $Components -ne 'Cli') { throw '-CliOnly cannot be combined with another component selection.' }
        $Components='Cli'
    }
    if (-not $Components) {
        if ($NonInteractive -or $PlanOnly -or [Console]::IsInputRedirected) { throw 'Specify -Components Desktop, Web, Cli or All for unattended installation.' }
        Write-Host 'PBSGui installation (the shared backup engine is always installed)'
        Write-Host '1. Original desktop   2. Web interface   3. CLI   4. All three'
        if (-not (Test-Path -LiteralPath "$PSScriptRoot/pbsgui.exe")) { Write-Host 'This headless ZIP contains Web and CLI. Desktop/All need the unified Windows package.' }
        $choices=@{'1'='Desktop';'2'='Web';'3'='Cli';'4'='All'}
        do { $choice=Read-Host 'Choose 1-4 (or Q to cancel)'; if ($choice -eq 'q') { return } } until ($choices.ContainsKey($choice))
        $Components=$choices[$choice]
    }
    $plan=Get-PBSGuiInstallPlan -PayloadDirectory $PSScriptRoot -InstallDirectory $InstallDirectory -Components $Components
    if ($PlanOnly) { $plan; return }
    Install-PBSGuiComponents -Plan $plan -NonInteractive:$NonInteractive -AddToPath:$AddToPath -OpenFirewall:$OpenFirewall -FirewallRemoteAddress $FirewallRemoteAddress
} catch { Write-Error $_; exit 1 }
