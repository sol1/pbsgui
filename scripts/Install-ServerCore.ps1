# Compatibility entry point for the Server Core ZIP.
[CmdletBinding()]
param(
    [string]$InstallDirectory = "$env:ProgramFiles\PBSGui",
    [ValidateSet('Desktop','Web','Cli','All')][string]$Components,
    [switch]$CliOnly,
    [switch]$NonInteractive,
    [switch]$AddToPath,
    [switch]$OpenFirewall,
    [string]$FirewallRemoteAddress='LocalSubnet'
)
& "$PSScriptRoot/Install-PBSGui.ps1" @PSBoundParameters
