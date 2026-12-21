#requires -Version 7.0
# Validate real update archives in isolated folders; never stop services or install binaries.
$ErrorActionPreference='Stop'
$repo=Split-Path $PSScriptRoot -Parent
$fixture=Join-Path $repo ('artifacts/update-tests/'+[Guid]::NewGuid().ToString('N'))
$updater=Join-Path $fixture 'updates'
$payload=Join-Path $fixture 'package'
$installed=Join-Path $fixture 'installed'
foreach($folder in @($updater,$payload,$installed)) { New-Item -ItemType Directory -Path $folder -Force | Out-Null }
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'Update-PBSGui.ps1') -Destination $updater
foreach($name in @('Install-PBSGui.ps1','PBSGui.Installer.psm1','PBSGui.Maintenance.psm1','Manage-PBSGui.ps1')) { Copy-Item -LiteralPath (Join-Path $PSScriptRoot $name) -Destination $payload }
foreach($name in @('pbsgui-engine.exe','pbsgui.exe','pbsgui-web.exe','pbsgui-config.exe','pbsgui-cli.exe')) { Set-Content -LiteralPath (Join-Path $payload $name) -Value 'fixture executable - never run' }
foreach($name in @('pbsgui-engine.exe','pbsgui-web.exe','pbsgui-config.exe')) { Copy-Item -LiteralPath (Join-Path $payload $name) -Destination $installed }
function Assert($Condition,[string]$Message) { if (-not $Condition) { throw $Message } }
function Manifest([string]$Package,[string]$Result='result.json') {
    $path=Join-Path $updater 'manifest.json'
    @{package=$Package;sha256=(Get-FileHash -LiteralPath $Package).Hash;install_directory=$installed;version='v0.4.0-cormier-core.99';result_path=(Join-Path $updater $Result)} | ConvertTo-Json | Set-Content -LiteralPath $path -Encoding utf8
    return $path
}
$archive=Join-Path $updater 'package.zip'
Compress-Archive -Path "$payload/*" -DestinationPath $archive
$manifest=Manifest $archive
$oldProgramData=$env:ProgramData
$env:ProgramData=Join-Path $fixture 'program-data'
try {
    $plan=& (Join-Path $updater 'Update-PBSGui.ps1') -ManifestPath $manifest -ValidateOnly
    Assert (($plan.Components -join ',') -eq 'Web') 'Upgrade added an unselected interface.'
    Assert (-not ('pbsgui.exe' -in $plan.Files) -and -not ('pbsgui-cli.exe' -in $plan.Files)) 'Upgrade selected uninstalled binaries.'
    Assert (-not (Test-Path -LiteralPath (Join-Path $updater 'result.json'))) 'Validation attempted an installation.'
    # Run rejections in child PowerShell processes so helper exit codes stay isolated.
    $document=Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json
    $document.sha256='0'*64
    $document | ConvertTo-Json | Set-Content -LiteralPath $manifest -Encoding utf8
    $output=& pwsh -NoProfile -File (Join-Path $updater 'Update-PBSGui.ps1') -ManifestPath $manifest -ValidateOnly 2>&1
    Assert ($LASTEXITCODE -ne 0 -and ($output -join "`n") -match 'SHA-256 verification failed') 'Corrupted package was not rejected.'
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    foreach($badName in @('../escaped.txt','C:/absolute.txt','CON.txt','bad.txt:stream')) {
        $badArchive=Join-Path $updater ([Guid]::NewGuid().ToString('N')+'.zip')
        $zip=[IO.Compression.ZipFile]::Open($badArchive,[IO.Compression.ZipArchiveMode]::Create)
        try { $entry=$zip.CreateEntry($badName);$writer=[IO.StreamWriter]::new($entry.Open());try{$writer.Write('unsafe')}finally{$writer.Dispose()} } finally { $zip.Dispose() }
        $badManifest=Manifest $badArchive
        $output=& pwsh -NoProfile -File (Join-Path $updater 'Update-PBSGui.ps1') -ManifestPath $badManifest -ValidateOnly 2>&1
        Assert ($LASTEXITCODE -ne 0 -and ($output -join "`n") -match 'Unsafe') "Unsafe archive path was accepted: $badName"
    }
    Assert (-not (Test-Path -LiteralPath (Join-Path $fixture 'escaped.txt'))) 'Archive escaped staging.'
    Write-Output 'Passed updater staging, component preservation, checksum and 4 unsafe archive path scenarios. No machine services or credentials were changed.'
} finally { $env:ProgramData=$oldProgramData }
# Negative fixtures run native children that intentionally exit 1. Do not leak
# their status into the surrounding GitHub Actions PowerShell wrapper on success.
$global:LASTEXITCODE=0
