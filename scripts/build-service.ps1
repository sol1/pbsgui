#requires -Version 5.1
[CmdletBinding()]
param([Parameter(Mandatory)][ValidatePattern('^[a-zA-Z0-9._-]+$')][string]$Version,[switch]$SkipBuild,[switch]$SkipInstaller,[string]$MakeNsis,[string]$BinaryDirectory)
$ErrorActionPreference='Stop'
$repo=Split-Path $PSScriptRoot -Parent
Push-Location $repo
try {
    $versionName=$Version.TrimStart('v')
    $numeric=($versionName -split '-')[0]
    if(-not $SkipInstaller -and $numeric -notmatch '^\d+\.\d+\.\d+$'){throw 'A service installer requires a numeric semantic version with an optional suffix'}
    if (-not $SkipBuild) {
        $oldRustFlags=$env:RUSTFLAGS;$oldBuild=$env:PBSGUI_BUILD;$oldVersion=$env:PBSGUI_VERSION
        try{
            $env:RUSTFLAGS="$oldRustFlags -C target-feature=+crt-static".Trim()
            $env:PBSGUI_VERSION=$numeric
            if(-not $env:PBSGUI_BUILD){$short=git rev-parse --short HEAD;$env:PBSGUI_BUILD="$versionName ($short)"}
            cargo build --locked --release -p pbsgui-engine
            if($LASTEXITCODE -ne 0){throw 'Backup service build failed'}
        }finally{$env:RUSTFLAGS=$oldRustFlags;$env:PBSGUI_BUILD=$oldBuild;$env:PBSGUI_VERSION=$oldVersion}
    }
    $name="pbsgui-service-$Version-windows-x64"
    $stage=Join-Path $repo "dist/$name"
    if(Test-Path -LiteralPath $stage){throw 'Service package directory already exists; use a unique build version'}
    New-Item -ItemType Directory -Path $stage | Out-Null
    if(-not $BinaryDirectory){$BinaryDirectory=if($env:CARGO_TARGET_DIR){Join-Path $env:CARGO_TARGET_DIR 'release'}else{Join-Path $repo 'target/release'}}
    Copy-Item -LiteralPath (Join-Path $BinaryDirectory 'pbsgui-engine.exe') -Destination $stage
    foreach($file in @('Install-PBSGui.ps1','PBSGui.Installer.psm1','Manage-PBSGui.ps1','PBSGui.Maintenance.psm1')){Copy-Item -LiteralPath (Join-Path $PSScriptRoot $file) -Destination $stage}
    Copy-Item -LiteralPath docs/SERVICE.md,LICENSE -Destination $stage
    $archive=Join-Path $repo "dist/$name.zip"
    Compress-Archive -Path "$stage/*" -DestinationPath $archive
    $sha=(Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
    "$sha  $name.zip" | Set-Content -LiteralPath "$archive.sha256" -Encoding ascii
    if(-not $SkipInstaller){
        if(-not $MakeNsis){
            $command=Get-Command makensis.exe -ErrorAction SilentlyContinue
            if($command){$MakeNsis=$command.Source}
            else{$MakeNsis=Get-ChildItem -LiteralPath (Join-Path $env:LOCALAPPDATA 'tauri') -Filter makensis.exe -File -Recurse -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty FullName}
        }
        if(-not $MakeNsis -or -not (Test-Path -LiteralPath $MakeNsis)){throw 'NSIS was not found. Build the main installer first, or pass -MakeNsis.'}
        $output=Join-Path $repo "dist/pbsgui-service_${versionName}_x64-setup.exe"
        if(Test-Path -LiteralPath $output){throw 'Refusing to overwrite a versioned service installer'}
        $numeric=($versionName -split '-')[0]
        $compilerArguments=@("/DPAYLOAD=$stage","/DOUTFILE=$output","/DFULLVERSION=$versionName","/DPRODUCTVERSION=$numeric.0")
        $signScript=Join-Path $repo 'src-tauri/sign-windows.ps1'
        if($env:SIGNING_ENABLED -eq 'true'){$compilerArguments+=('/DUNINSTALLER_SIGN=powershell.exe -NoProfile -ExecutionPolicy Bypass -File "'+$signScript+'" "%1"')}
        & $MakeNsis @compilerArguments (Join-Path $repo 'src-tauri/service-installer.nsi')
        if($LASTEXITCODE -ne 0){throw 'Service-only NSIS installer failed'}
        if($env:SIGNING_ENABLED -eq 'true'){& $signScript $output;if($LASTEXITCODE -ne 0){throw 'Service installer signing failed'}}
    }
    Write-Output $archive
} finally {Pop-Location}
