# Run from an extracted Server Core package in an elevated Windows PowerShell.
[CmdletBinding()]
param([string]$InstallDirectory = "$env:ProgramFiles\PBSGui", [switch]$CliOnly)
$ErrorActionPreference = 'Stop'
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = New-Object Security.Principal.WindowsPrincipal($identity)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Run this script from an elevated administrator console.'
}
$installPath = [IO.Path]::GetFullPath($InstallDirectory)
$services = if ($CliOnly) { @('pbsgui-engine') } else { @('pbsgui-engine', 'pbsgui-web') }
foreach ($name in $services) {
    $existing = Get-CimInstance Win32_Service -Filter "Name='$name'"
    $expected = Join-Path $installPath "$name.exe"
    if ($existing -and $existing.PathName -notlike "*`"$expected`"*" -and $existing.PathName -notlike "$expected *") {
        throw "$name is installed at a different location ($($existing.PathName)). Use that installation directory, or uninstall that service before migrating. Existing backup configuration is preserved in ProgramData."
    }
}
if ($CliOnly) {
    $webService = Get-Service -Name 'pbsgui-web' -ErrorAction SilentlyContinue
    if ($webService -and $webService.Status -ne 'Stopped') {
        throw 'An active web service depends on this engine. Use the full installer to upgrade both, or stop the web service before a CLI-only upgrade.'
    }
}
foreach ($name in @('pbsgui-web', 'pbsgui-engine')) {
    if ($name -notin $services) { continue }
    $existing = Get-Service -Name $name -ErrorAction SilentlyContinue
    if ($existing -and $existing.Status -ne 'Stopped') {
        Stop-Service -Name $name
        $existing.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
    }
}
New-Item -ItemType Directory -Force -Path $installPath | Out-Null
$binaries = if ($CliOnly) { @('pbsgui-engine.exe', 'pbsgui-cli.exe') } else { @('pbsgui-engine.exe', 'pbsgui-web.exe', 'pbsgui-config.exe', 'pbsgui-cli.exe') }
foreach ($binary in $binaries) {
    $source = Join-Path $PSScriptRoot $binary
    $destination = Join-Path $installPath $binary
    if ([IO.Path]::GetFullPath($source) -ne [IO.Path]::GetFullPath($destination)) {
        Copy-Item -LiteralPath $source -Destination $destination -Force
    }
}
& "$installPath/pbsgui-engine.exe" service install
if ($LASTEXITCODE -ne 0) { throw 'Backup engine service installation failed.' }
if ($CliOnly) {
    Write-Host "Installed engine and terminal interface. Run $installPath\pbsgui-cli.exe from an elevated console."
    return
}
if (-not (Test-Path -LiteralPath "$env:ProgramData/pbsgui/web.json")) {
    & "$installPath/pbsgui-config.exe"
    if ($LASTEXITCODE -ne 0) { throw 'Web configuration failed.' }
}
& "$installPath/pbsgui-web.exe" service install
if ($LASTEXITCODE -ne 0) { throw 'Web service installation failed.' }
& "$installPath/pbsgui-web.exe" service start
if ($LASTEXITCODE -ne 0) { throw 'Web service startup failed. Configure and enable it with pbsgui-config.exe.' }
& "$installPath/pbsgui-config.exe" show
Write-Host "Installed. Manage the web interface with $installPath\pbsgui-config.exe."
