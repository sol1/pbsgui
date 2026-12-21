[CmdletBinding()]
param([switch]$SkipBuild, [string]$Version = 'development', [switch]$IncludeDesktop)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Build this package on Windows.' }
if ($Version -notmatch '^[a-zA-Z0-9._-]+$') { throw 'Version may contain letters, numbers, periods, underscores and hyphens only.' }
$repoDir = Split-Path $PSScriptRoot -Parent
Push-Location $repoDir
try {
    if (-not $SkipBuild) {
        $previousRustFlags = $env:RUSTFLAGS
        try {
            $env:RUSTFLAGS = "$previousRustFlags -C target-feature=+crt-static".Trim()
            cargo build --locked --release -p pbsgui-engine -p pbsgui-web -p pbsgui-cli
            if ($LASTEXITCODE -ne 0) { throw 'Server Core build failed.' }
            if ($IncludeDesktop) {
                cargo build --locked --release -p pbsgui
                if ($LASTEXITCODE -ne 0) { throw 'Desktop build failed.' }
            }
        } finally { $env:RUSTFLAGS = $previousRustFlags }
    }
    $packageName=if ($IncludeDesktop) { 'pbsgui-windows' } else { 'pbsgui-server-core' }
    $packageDir = Join-Path $repoDir "dist/$packageName-$Version"
    New-Item -ItemType Directory -Force -Path $packageDir | Out-Null
    foreach ($binary in @('pbsgui-engine.exe', 'pbsgui-web.exe', 'pbsgui-config.exe', 'pbsgui-cli.exe')) {
        Copy-Item -LiteralPath (Join-Path $repoDir "target/release/$binary") -Destination $packageDir -Force
    }
    if ($IncludeDesktop) { Copy-Item -LiteralPath (Join-Path $repoDir 'target/release/pbsgui.exe') -Destination $packageDir -Force }
    foreach ($name in @('Install-PBSGui.ps1','PBSGui.Installer.psm1','Manage-PBSGui.ps1','PBSGui.Maintenance.psm1')) {
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot $name) -Destination $packageDir -Force
    }
    Copy-Item -LiteralPath (Join-Path $repoDir 'LICENSE') -Destination $packageDir -Force
    Copy-Item -LiteralPath (Join-Path $repoDir 'docs/SERVER-CORE.md') -Destination $packageDir -Force
    Copy-Item -LiteralPath (Join-Path $repoDir 'docs/CLI.md') -Destination $packageDir -Force
    foreach ($name in @('LOCAL-ACCOUNTS.md','SQL-CREDENTIALS.md','SERVICE.md','CONFIGURATION-BACKUP.md','UPDATES.md')) {
        Copy-Item -LiteralPath (Join-Path $repoDir "docs/$name") -Destination $packageDir -Force
    }
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'New-PBSGuiSqlCredentialScript.ps1') -Destination $packageDir -Force
    $metadataDir=Join-Path $packageDir 'sql-metadata'
    New-Item -ItemType Directory -Force -Path $metadataDir | Out-Null
    foreach ($name in @('metadata-state.sql','metadata-backup.sql','metadata-topology.sql')) {
        Copy-Item -LiteralPath (Join-Path $repoDir "crates/pbsgui-engine/src/sql/$name") -Destination $metadataDir -Force
    }
    Copy-Item -LiteralPath (Join-Path $repoDir 'docs/INSTALLATION.md') -Destination $packageDir -Force
    Copy-Item -LiteralPath (Join-Path $repoDir 'docs/SECURITY-VALIDATION.md') -Destination $packageDir -Force
    Copy-Item -LiteralPath (Join-Path $repoDir 'scripts/Install-ServerCore.ps1') -Destination $packageDir -Force
    $archive = Join-Path $repoDir "dist/$packageName-$Version-windows-x64.zip"
    Compress-Archive -Path "$packageDir/*" -DestinationPath $archive -Force
    $digest = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
    "$digest  $([IO.Path]::GetFileName($archive))" | Set-Content -LiteralPath "$archive.sha256" -Encoding ascii
    Write-Output $archive
} finally { Pop-Location }
