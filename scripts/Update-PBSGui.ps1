#requires -Version 5.1
[CmdletBinding()]
param([Parameter(Mandatory)][string]$ManifestPath,[switch]$ValidateOnly)
$ErrorActionPreference='Stop'
$updateRoot=[IO.Path]::GetFullPath($PSScriptRoot).TrimEnd('\')
$resultPath=$null
$interrupted=$false
$backup=$null
$plan=$null
$webWasRunning=$false
$deferred=$false
function Assert-Under([string]$Path,[string]$Root) {
    $absolute=[IO.Path]::GetFullPath($Path)
    $prefix=[IO.Path]::GetFullPath($Root).TrimEnd('\')+'\'
    if (-not $absolute.StartsWith($prefix,[StringComparison]::OrdinalIgnoreCase)) { throw 'Update path escapes its protected staging directory.' }
    $cursor=Get-Item -LiteralPath $absolute -Force -ErrorAction SilentlyContinue
    if (-not $cursor) { $cursor=Get-Item -LiteralPath (Split-Path $absolute -Parent) -Force -ErrorAction SilentlyContinue }
    while($cursor) {
        if ($cursor.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Update paths cannot contain reparse points.' }
        if ($cursor.PSIsContainer) { $cursor=$cursor.Parent } else { $cursor=$cursor.Directory }
    }
    return $absolute
}
function Write-Result([bool]$Success,[string]$Message) {
    if (-not $resultPath) { return }
    $json=@{success=$Success;message=$Message;deferred=$deferred;finished_at=[DateTime]::UtcNow.ToString('o')} | ConvertTo-Json
    $temporary=$resultPath+'.tmp'
    [IO.File]::WriteAllText($temporary,$json,(New-Object Text.UTF8Encoding($false)))
    Move-Item -LiteralPath $temporary -Destination $resultPath -Force
}
try {
    $manifestFile=Assert-Under $ManifestPath $updateRoot
    $manifest=Get-Content -LiteralPath $manifestFile -Raw -Encoding UTF8 | ConvertFrom-Json
    $resultPath=Assert-Under $manifest.result_path $updateRoot
    $package=Assert-Under $manifest.package $updateRoot
    if ($manifest.sha256 -notmatch '^[a-fA-F0-9]{64}$' -or (Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash -ine $manifest.sha256) { throw 'Update package SHA-256 verification failed.' }
    if ($manifest.version -notmatch '^v?[0-9]+\.[0-9]+\.[0-9]+[a-zA-Z0-9.+_-]*$') { throw 'Invalid update version.' }
    if (-not [IO.Path]::IsPathRooted($manifest.install_directory)) { throw 'Installation directory must be absolute.' }
    $installDirectory=[IO.Path]::GetFullPath($manifest.install_directory).TrimEnd('\')
    if ($installDirectory -eq [IO.Path]::GetPathRoot($installDirectory).TrimEnd('\')) { throw 'Installation directory cannot be a drive root.' }
    $payload=Assert-Under (Join-Path $updateRoot ('payload-'+[Guid]::NewGuid().ToString('N'))) $updateRoot
    New-Item -ItemType Directory -Path $payload | Out-Null
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive=[IO.Compression.ZipFile]::OpenRead($package)
    try {
        if ($archive.Entries.Count -gt 2048) { throw 'Update archive contains too many files.' }
        $declared=0L
        foreach($entry in $archive.Entries) {
            $relative=$entry.FullName.Replace('/','\')
            if ([IO.Path]::IsPathRooted($relative) -or $relative -match '[\x00-\x1F:]' -or @($relative.Split('\') | Where-Object { $_ -in @('.','..') }).Count) { throw 'Unsafe update archive path.' }
            foreach($part in $relative.Split('\')) {
                if ($part -and ($part.EndsWith('.') -or $part.EndsWith(' ') -or $part -match '^(CON|PRN|AUX|NUL|COM[0-9]|LPT[0-9])(\.|$)')) { throw 'Unsafe Windows filename in update archive.' }
            }
            if ((($entry.ExternalAttributes -shr 16) -band 0xF000) -eq 0xA000) { throw 'Update archive contains a symbolic link.' }
            $declared+=$entry.Length
            if ($declared -gt 268435456) { throw 'Expanded update archive exceeds 256 MiB.' }
            $destination=Assert-Under (Join-Path $payload $relative) $payload
            if ($relative.EndsWith('\')) { New-Item -ItemType Directory -Path $destination -Force | Out-Null; continue }
            New-Item -ItemType Directory -Path (Split-Path $destination -Parent) -Force | Out-Null
            $inputStream=$entry.Open()
            $outputStream=[IO.File]::Open($destination,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write)
            try {
                $buffer=New-Object byte[] 65536
                $written=0L
                while(($count=$inputStream.Read($buffer,0,$buffer.Length)) -gt 0) {
                    $written+=$count
                    if ($written -gt $entry.Length) { throw 'Update archive entry exceeds its declared length.' }
                    $outputStream.Write($buffer,0,$count)
                }
                if ($written -ne $entry.Length) { throw 'Incomplete update archive entry.' }
            } finally { $outputStream.Dispose();$inputStream.Dispose() }
        }
    } finally { $archive.Dispose() }
    Import-Module (Join-Path $payload 'PBSGui.Installer.psm1') -Force
    $plan=Get-PBSGuiInstallPlan -PayloadDirectory $payload -InstallDirectory $installDirectory -Components Existing
    if ($ValidateOnly) { $plan; return }
    $identity=[Security.Principal.WindowsIdentity]::GetCurrent()
    if (-not (New-Object Security.Principal.WindowsPrincipal($identity)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'The update helper requires an elevated engine service.' }
    Start-Transcript -LiteralPath (Join-Path $updateRoot 'update.log') -Append | Out-Null
    # Allow a manual CLI request to receive its reply and exit before checking locks.
    Start-Sleep -Seconds 3
    foreach($name in @('pbsgui','pbsgui-cli','pbsgui-config')) {
        foreach($process in @(Get-Process -Name $name -ErrorAction SilentlyContinue)) {
            if ($process.Path -and [IO.Path]::GetFullPath($process.Path).StartsWith($installDirectory+'\',[StringComparison]::OrdinalIgnoreCase)) {
                $deferred=$true;throw 'Update deferred: close PBSGui desktop, CLI and configuration console windows. The web interface can remain open.'
            }
        }
    }
    $engineProcesses=@(Get-Process -Name 'pbsgui-engine' -ErrorAction SilentlyContinue | Where-Object { $_.Path -and [IO.Path]::GetFullPath($_.Path) -ieq (Join-Path $installDirectory 'pbsgui-engine.exe') })
    if ($engineProcesses.Count -gt 1) { $deferred=$true;throw 'Update deferred: another engine helper is active, such as SQL credential provisioning.' }
    $serviceKey=Get-ItemProperty -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Services\pbsgui-engine' -Name ImagePath
    if ($serviceKey.ImagePath -notlike ('*'+(Join-Path $installDirectory 'pbsgui-engine.exe')+'*')) { throw 'The engine service belongs to another installation.' }
    $web=Get-Service -Name 'pbsgui-web' -ErrorAction SilentlyContinue
    $webWasRunning=$web -and $web.Status -eq 'Running'
    $backup=Assert-Under (Join-Path $updateRoot ('rollback-'+[Guid]::NewGuid().ToString('N'))) $updateRoot
    New-Item -ItemType Directory -Path $backup | Out-Null
    foreach($file in $plan.Files) {
        $source=Join-Path $installDirectory $file
        if (Test-Path -LiteralPath $source -PathType Leaf) {
            $target=Join-Path $backup $file
            New-Item -ItemType Directory -Path (Split-Path $target -Parent) -Force | Out-Null
            Copy-Item -LiteralPath $source -Destination $target -Force
        }
    }
    $interrupted=$true
    & (Join-Path $payload 'Install-PBSGui.ps1') -InstallDirectory $installDirectory -Components Existing -NonInteractive
    if ($LASTEXITCODE -ne 0) { throw "Update installer failed (exit $LASTEXITCODE)." }
    $engine=Get-Service -Name 'pbsgui-engine' -ErrorAction Stop
    $engine.WaitForStatus('Running',[TimeSpan]::FromSeconds(60))
    if ($webWasRunning) { (Get-Service -Name 'pbsgui-web').WaitForStatus('Running',[TimeSpan]::FromSeconds(60)) }
    $uninstall='HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\pbsgui'
    if (Test-Path -LiteralPath $uninstall) { Set-ItemProperty -LiteralPath $uninstall -Name DisplayVersion -Value $manifest.version.TrimStart('v') }
    Write-Result $true ("Updated to "+$manifest.version+". Previous program files are preserved in "+$backup)
} catch {
    $message=$_.Exception.Message
    if ($interrupted -and $backup -and $plan) {
        try {
            foreach($serviceName in @('pbsgui-web','pbsgui-engine')) {
                $service=Get-Service -Name $serviceName -ErrorAction SilentlyContinue
                if ($service -and $service.Status -ne 'Stopped') { Stop-Service -InputObject $service -Force;$service.WaitForStatus('Stopped',[TimeSpan]::FromSeconds(60)) }
            }
            foreach($file in $plan.Files) {
                $source=Join-Path $backup $file
                if (Test-Path -LiteralPath $source -PathType Leaf) { Copy-Item -LiteralPath $source -Destination (Join-Path $installDirectory $file) -Force }
            }
            Start-Service -Name 'pbsgui-engine'
            if ($webWasRunning) { Start-Service -Name 'pbsgui-web' }
            $message+=' Previous program files were restored and services restarted.'
        } catch { $message+=' Rollback requires attention: '+$_.Exception.Message }
    }
    Write-Result $false $message
    Write-Error $message
    exit 1
} finally {
    if (-not $ValidateOnly) { try { Stop-Transcript | Out-Null } catch {} }
}
