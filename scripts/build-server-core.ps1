[CmdletBinding()]
param([switch]$SkipBuild, [string]$Version = 'development')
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
        } finally { $env:RUSTFLAGS = $previousRustFlags }
    }
    $packageDir = Join-Path $repoDir "dist/pbsgui-server-core-$Version"
    New-Item -ItemType Directory -Force -Path $packageDir | Out-Null
    foreach ($binary in @('pbsgui-engine.exe', 'pbsgui-web.exe', 'pbsgui-config.exe', 'pbsgui-cli.exe')) {
        Copy-Item -LiteralPath (Join-Path $repoDir "target/release/$binary") -Destination $packageDir -Force
    }
    Copy-Item -LiteralPath (Join-Path $repoDir 'LICENSE') -Destination $packageDir -Force
    Copy-Item -LiteralPath (Join-Path $repoDir 'docs/SERVER-CORE.md') -Destination $packageDir -Force
    Copy-Item -LiteralPath (Join-Path $repoDir 'docs/CLI.md') -Destination $packageDir -Force
    Copy-Item -LiteralPath (Join-Path $repoDir 'scripts/Install-ServerCore.ps1') -Destination $packageDir -Force
    $archive = Join-Path $repoDir "dist/pbsgui-server-core-$Version-windows-x64.zip"
    Compress-Archive -Path "$packageDir/*" -DestinationPath $archive -Force
    $digest = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
    "$digest  $([IO.Path]::GetFileName($archive))" | Set-Content -LiteralPath "$archive.sha256" -Encoding ascii
    Write-Output $archive
} finally { Pop-Location }
