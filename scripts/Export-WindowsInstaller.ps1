#requires -Version 5.1
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidatePattern('^[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z]+(?:[.-][0-9A-Za-z]+)*)?(?:\+[0-9A-Za-z]+(?:[.-][0-9A-Za-z]+)*)?$')]
    [string]$Version,
    [Parameter(Mandatory)][ValidateSet('Offline','Online')][string]$Variant,
    [string]$BundleDirectory = (Join-Path $PSScriptRoot '../target/release/bundle/nsis'),
    [string]$OutputDirectory = (Join-Path $PSScriptRoot '../dist')
)
$ErrorActionPreference='Stop'
$installers=@(Get-ChildItem -LiteralPath $BundleDirectory -Filter '*_x64-setup.exe' -File)
if ($installers.Count -ne 1) { throw 'Expected exactly one x64 NSIS installer; clean stale bundle outputs before exporting.' }
$suffix=if ($Variant -eq 'Online') { '-online' } else { '' }
$name="pbsgui_${Version}_x64-setup$suffix.exe"
New-Item -ItemType Directory -Force -Path $OutputDirectory | Out-Null
$destination=Join-Path ([IO.Path]::GetFullPath($OutputDirectory)) $name
# Copy signed bytes without modifying them, and refuse to replace another build.
[IO.File]::Copy($installers[0].FullName,$destination,$false)
Get-Item -LiteralPath $destination
