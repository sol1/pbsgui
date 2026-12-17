#requires -Version 7.0
[CmdletBinding()]
param([string]$MakeNsis)
# Execute only the real resource-extraction block. No services or machine settings change.
$ErrorActionPreference='Stop'
$repo=Split-Path $PSScriptRoot -Parent
if (-not $IsWindows) { throw 'NSIS extraction verification requires Windows.' }
if (-not $MakeNsis) {
    $MakeNsis=Get-ChildItem -Path (Join-Path $env:LOCALAPPDATA 'tauri/NSIS-*/makensis.exe') -ErrorAction SilentlyContinue |
        Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName
}
if (-not $MakeNsis -or -not (Test-Path -LiteralPath $MakeNsis)) { throw 'Pass -MakeNsis or build the Tauri installer first to download its NSIS compiler.' }
$fixture=Join-Path $repo ('artifacts/nsis-payload/'+[Guid]::NewGuid().ToString('N'))
$extracted=Join-Path $fixture 'extracted'
New-Item -ItemType Directory -Path $extracted -Force | Out-Null
function Nsis-String([string]$Value) { $Value.Replace('$','$$').Replace('"','$\"') }
$template=Get-Content -LiteralPath (Join-Path $repo 'src-tauri/installer.nsi') -Raw
$resourceBlock=[regex]::Match($template,'(?s)\{\{#each resources\}\}(.*?)\{\{/each\}\}')
if (-not $resourceBlock.Success) { throw 'Installer resource extraction block not found.' }
$config=Get-Content -LiteralPath (Join-Path $repo 'src-tauri/engine-sidecar.conf.json') -Raw | ConvertFrom-Json
$extract=[Collections.Generic.List[string]]::new()
$capture=[Collections.Generic.List[string]]::new()
foreach ($resource in $config.bundle.resources.PSObject.Properties) {
    $source=[IO.Path]::GetFullPath((Join-Path (Join-Path $repo 'src-tauri') $resource.Name))
    $target=$resource.Value.Replace('/','\')
    $extract.Add($resourceBlock.Groups[1].Value.Replace('{{this.[1]}}',(Nsis-String $target)).Replace('{{no-escape @key}}',(Nsis-String $source)))
    $destination=Join-Path $extracted $target
    $capture.Add('CreateDirectory "'+(Nsis-String (Split-Path $destination -Parent))+'"')
    $capture.Add('CopyFiles /SILENT "$PLUGINSDIR\payload\'+(Nsis-String $target)+'" "'+(Nsis-String $destination)+'"')
}
$exe=Join-Path $fixture 'extract.exe'
$script=@'
Unicode true
RequestExecutionLevel user
SilentInstall silent
!include FileFunc.nsh
OutFile "__EXE__"
Section
 InitPluginsDir
 SetOutPath "$PLUGINSDIR\payload"
__EXTRACT__
__CAPTURE__
SectionEnd
'@
$script=$script.Replace('__EXE__',(Nsis-String $exe)).Replace('__EXTRACT__',($extract -join "`r`n")).Replace('__CAPTURE__',($capture -join "`r`n"))
$scriptPath=Join-Path $fixture 'extract.nsi'
Set-Content -LiteralPath $scriptPath -Value $script -Encoding utf8
& $MakeNsis /V2 $scriptPath
if ($LASTEXITCODE -ne 0) { throw 'NSIS payload fixture compilation failed.' }
$process=Start-Process -FilePath $exe -WindowStyle Hidden -Wait -PassThru
if ($process.ExitCode -ne 0) { throw "NSIS payload extraction failed (exit $($process.ExitCode))." }
foreach ($resource in $config.bundle.resources.PSObject.Properties) {
    $source=Join-Path (Join-Path $repo 'src-tauri') $resource.Name
    $destination=Join-Path $extracted $resource.Value
    if (-not (Test-Path -LiteralPath $destination -PathType Leaf)) { throw "NSIS did not extract $($resource.Value)." }
    if ((Get-FileHash -LiteralPath $source).Hash -ne (Get-FileHash -LiteralPath $destination).Hash) { throw "NSIS changed $($resource.Value)." }
}
Write-Output "NSIS extracted all $($config.bundle.resources.PSObject.Properties.Name.Count) resources with matching hashes, including nested SQL metadata files."
