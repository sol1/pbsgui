#requires -Version 7.0
# Fixture bytes only: no installer is executed and no machine settings change.
$ErrorActionPreference='Stop'
$fixture=Join-Path $PSScriptRoot ('../artifacts/installer-names/'+[Guid]::NewGuid().ToString('N'))
$bundle=Join-Path $fixture 'bundle'
$output=Join-Path $fixture 'dist'
New-Item -ItemType Directory -Path $bundle -Force | Out-Null
$source=Join-Path $bundle 'pbsgui_0.4.0_x64-setup.exe'
[IO.File]::WriteAllBytes($source,[byte[]](0,1,2,255,13,10))
$original=(Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash
$export=Join-Path $PSScriptRoot 'Export-WindowsInstaller.ps1'
function Expect-Failure([scriptblock]$Action) {
    $failed=$false
    try { & $Action | Out-Null } catch { $failed=$true }
    if (-not $failed) { throw 'An unsafe/ambiguous export was accepted.' }
}
foreach ($version in @('0.4.0-cormier-core.4','0.4.0-cormier-core.5','0.4.0','0.0.42-ci.12345.2-gabc1234')) {
    foreach ($variant in @('Offline','Online')) {
        $file=& $export -Version $version -Variant $variant -BundleDirectory $bundle -OutputDirectory $output
        $suffix=if ($variant -eq 'Online') { '-online' } else { '' }
        if ($file.Name -cne "pbsgui_${version}_x64-setup$suffix.exe") { throw "Incomplete installer identity: $($file.Name)" }
        if ((Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash -ne $original) { throw 'Export changed the installer bytes.' }
    }
}
# A repeated destination must fail without replacing the existing download.
[IO.File]::WriteAllText($source,'a different build')
Expect-Failure { & $export -Version '0.4.0-cormier-core.5' -Variant Offline -BundleDirectory $bundle -OutputDirectory $output }
$existing=Join-Path $output 'pbsgui_0.4.0-cormier-core.5_x64-setup.exe'
if ((Get-FileHash -LiteralPath $existing -Algorithm SHA256).Hash -ne $original) { throw 'Existing installer was overwritten.' }
foreach ($invalid in @('../escape','0.4.0/escape','0.4.0 bad','v0.4.0-cormier-core.5','')) {
    Expect-Failure { & $export -Version $invalid -Variant Offline -BundleDirectory $bundle -OutputDirectory $output }
}
[IO.File]::WriteAllText((Join-Path $bundle 'pbsgui_0.3.0_x64-setup.exe'),'stale bundle')
Expect-Failure { & $export -Version '0.4.0-cormier-core.6' -Variant Offline -BundleDirectory $bundle -OutputDirectory $output }
if (@(Get-ChildItem -LiteralPath $output -File).Count -ne 8) { throw 'A rejected export created an extra installer.' }
Write-Output 'PASS full release/CI identities, distinct versions/variants, unchanged bytes, overwrite and invalid/ambiguous input guards.'
