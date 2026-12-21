Set-StrictMode -Version 2.0
$ErrorActionPreference='Stop'
Import-Module (Join-Path $PSScriptRoot 'PBSGui.Maintenance.psm1') -Scope Local

function Assert-PBSGuiAdministrator {
    $identity=[Security.Principal.WindowsIdentity]::GetCurrent()
    $principal=New-Object Security.Principal.WindowsPrincipal($identity)
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Run the installer from an elevated administrator console.' }
}
function Test-PBSGuiServerCore {
    (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion' -Name InstallationType).InstallationType -eq 'Server Core'
}
function Test-PBSGuiWebView {
    $key='Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
    foreach ($path in @("HKLM:\SOFTWARE\$key","HKLM:\SOFTWARE\WOW6432Node\$key","HKCU:\SOFTWARE\$key")) {
        $value=Get-ItemProperty -LiteralPath $path -Name pv -ErrorAction SilentlyContinue
        if ($value -and $value.pv -and $value.pv -ne '0.0.0.0') { return $true }
    }
    return $false
}
function Get-PBSGuiInstallPlan {
    param([string]$PayloadDirectory,[string]$InstallDirectory,[ValidateSet('Service','Desktop','Web','Cli','All','Existing')][string]$Components)
    if (-not $Components) { throw 'A component selection is required.' }
    if (-not [IO.Path]::IsPathRooted($InstallDirectory)) { throw 'Installation directory must be an absolute path.' }
    $selected=if ($Components -eq 'All') { @('Desktop','Web','Cli') } else { @($Components) }
    if ($Components -eq 'Existing') {
        if (-not (Test-Path -LiteralPath (Join-Path $InstallDirectory 'pbsgui-engine.exe') -PathType Leaf)) { throw 'No existing PBSGui engine was found.' }
        if (Test-Path -LiteralPath (Join-Path $env:ProgramData 'pbsgui/managed-service.json')) { $selected=@('Service') }
        else {
            $selected=@()
            foreach ($entry in @(@('Desktop','pbsgui.exe'),@('Web','pbsgui-web.exe'),@('Cli','pbsgui-cli.exe'))) {
                if (Test-Path -LiteralPath (Join-Path $InstallDirectory $entry[1]) -PathType Leaf) { $selected+= $entry[0] }
            }
            if (-not $selected.Count) { throw 'Cannot determine installed interfaces; use the interactive installer.' }
        }
    }
    $files=@('pbsgui-engine.exe','Install-PBSGui.ps1','PBSGui.Installer.psm1','Manage-PBSGui.ps1','PBSGui.Maintenance.psm1')
    if ('Desktop' -in $selected) { $files+= 'pbsgui.exe' }
    if ('Web' -in $selected) { $files+= @('pbsgui-web.exe','pbsgui-config.exe') }
    if ('Cli' -in $selected) { $files+= 'pbsgui-cli.exe' }
    foreach ($file in $files) {
        if (-not (Test-Path -LiteralPath (Join-Path $PayloadDirectory $file) -PathType Leaf)) { throw "Package is missing $file. Desktop/All require the unified Windows package; headless ZIPs support Web or Cli." }
    }
    foreach ($guide in @('LICENSE','INSTALLATION.md','SECURITY-VALIDATION.md','SERVER-CORE.md','CLI.md','LOCAL-ACCOUNTS.md','SQL-CREDENTIALS.md','SERVICE.md','CONFIGURATION-BACKUP.md','UPDATES.md','New-PBSGuiSqlCredentialScript.ps1')) {
        if (Test-Path -LiteralPath (Join-Path $PayloadDirectory $guide)) { $files+=$guide }
    }
    foreach ($name in @('metadata-state.sql','metadata-backup.sql','metadata-topology.sql')) {
        $file=Join-Path 'sql-metadata' $name
        if(Test-Path -LiteralPath (Join-Path $PayloadDirectory $file)) { $files+=$file }
    }
    [pscustomobject]@{ Components=$selected; Files=$files; PayloadDirectory=[IO.Path]::GetFullPath($PayloadDirectory); InstallDirectory=[IO.Path]::GetFullPath($InstallDirectory) }
}
function Invoke-PBSGuiBinary {
    param([string]$Path,[string[]]$Arguments)
    & $Path @Arguments | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "$([IO.Path]::GetFileName($Path)) failed (exit $LASTEXITCODE)." }
}
function Assert-PBSGuiServiceLocation {
    param([string]$Name,[string]$Directory)
    # Inspect the local service registry directly. Installation/removal never
    # requires a WinRM/CIM session or another computer's credentials.
    $record=Get-ItemProperty -LiteralPath ("HKLM:\SYSTEM\CurrentControlSet\Services\"+$Name) -Name ImagePath -ErrorAction SilentlyContinue
    $service=if ($record) { [pscustomobject]@{PathName=[Environment]::ExpandEnvironmentVariables($record.ImagePath)} } else { $null }
    if ($service) {
        $allowed=@((Join-Path $Directory "$Name.exe"))
        if ($Name -eq 'pbsgui-engine') { $allowed+=Join-Path $Directory 'pbsgui-engine-x86_64-pc-windows-msvc.exe' }
        $matches=$false
        foreach ($path in $allowed) {
            if ($service.PathName -ieq ('"'+$path+'" service run') -or $service.PathName -ieq ($path+' service run')) { $matches=$true }
        }
        if (-not $matches) { throw "$Name is registered at a different binary location ($($service.PathName)). Use that installation directory or explicitly uninstall the old service first." }
    }
    return $service
}
function Stop-PBSGuiService {
    param([string]$Name)
    $service=Get-Service -Name $Name -ErrorAction SilentlyContinue
    if ($service -and $service.Status -ne 'Stopped') {
        Stop-Service -Name $Name -ErrorAction Stop
        $service.WaitForStatus('Stopped',[TimeSpan]::FromSeconds(30))
    }
}
function Initialize-PBSGuiWeb {
    param([string]$InstallDirectory,[switch]$SkipFirewallQuestion)
    Assert-PBSGuiAdministrator
    Assert-PBSGuiServiceLocation 'pbsgui-web' $InstallDirectory | Out-Null
    Invoke-PBSGuiBinary (Join-Path $InstallDirectory 'pbsgui-config.exe') @()
    Invoke-PBSGuiBinary (Join-Path $InstallDirectory 'pbsgui-web.exe') @('service','install')
    $config=Get-Content -LiteralPath (Join-Path $env:ProgramData 'pbsgui/web.json') -Raw | ConvertFrom-Json
    if ($config.enabled) { Invoke-PBSGuiBinary (Join-Path $InstallDirectory 'pbsgui-web.exe') @('service','restart') }
    else { Stop-PBSGuiService 'pbsgui-web'; Write-Host 'Web listener is disabled in configuration.' }
    $options=Read-PBSGuiInstallOptions $InstallDirectory
    if ($options.open_firewall -or (-not $SkipFirewallQuestion -and (Read-Host 'Allow incoming web access through Windows Firewall (Domain/Private, local subnet)? [y/N]') -match '^(y|yes)$')) {
        Enable-PBSGuiFirewall $InstallDirectory $options.firewall_remote_address
    }
}
function Read-PBSGuiInstallOptions {
    param([string]$Directory)
    $path=Join-Path $Directory 'install-options.json'
    if (Test-Path -LiteralPath $path) { return Get-Content -LiteralPath $path -Raw | ConvertFrom-Json }
    [pscustomobject]@{path_added=$false;open_firewall=$false;firewall_remote_address='LocalSubnet';firewall_created=$false}
}
function Add-PBSGuiPath {
    param([string]$Directory)
    $current=Get-PBSGuiMachinePath
    foreach ($entry in ($current -split ';')) {
        if ([Environment]::ExpandEnvironmentVariables($entry).TrimEnd('\','/') -ieq $Directory.TrimEnd('\','/')) { return $false }
    }
    Set-PBSGuiMachinePath ($current.TrimEnd(';')+';'+$Directory)
    $env:PATH=$env:PATH.TrimEnd(';')+';'+$Directory
    Send-PBSGuiEnvironmentChange
    return $true
}
function Get-PBSGuiMachinePath { [string][Environment]::GetEnvironmentVariable('Path','Machine') }
function Set-PBSGuiMachinePath { param([string]$Value); [Environment]::SetEnvironmentVariable('Path',$Value,'Machine') }
function Send-PBSGuiEnvironmentChange {
    if (-not ('PBSGui.InstallerEnvironment' -as [type])) {
        Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; namespace PBSGui { public static class InstallerEnvironment { [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr SendMessageTimeout(IntPtr h, uint m, UIntPtr w, string l, uint f, uint t, out UIntPtr r); } }'
    }
    $result=[UIntPtr]::Zero
    [PBSGui.InstallerEnvironment]::SendMessageTimeout([IntPtr]0xffff,0x1a,[UIntPtr]::Zero,'Environment',2,2000,[ref]$result) | Out-Null
}
function Enable-PBSGuiFirewall {
    param([string]$Directory,[string]$RemoteAddress='LocalSubnet')
    $config=Get-Content -LiteralPath (Join-Path $env:ProgramData 'pbsgui/web.json') -Raw | ConvertFrom-Json
    if (-not $config.enabled) { Write-Host 'Firewall unchanged because the web listener is disabled.'; return }
    if ($config.listen -notmatch ':(\d+)$') { throw 'Invalid configured web listener.' }
    $port=[int]$Matches[1]
    if ($port -lt 1 -or $port -gt 65535) { throw 'Invalid configured web port.' }
    $rules=@(Get-NetFirewallRule -PolicyStore PersistentStore -Name 'PBSGui-Web' -ErrorAction SilentlyContinue)
    $options=Read-PBSGuiInstallOptions $Directory
    if ($rules.Count -gt 1) { throw 'Multiple PBSGui-Web firewall rules exist; no firewall changes made.' }
    if ($rules.Count -eq 1) {
        $programs=@($rules[0] | Get-NetFirewallApplicationFilter -ErrorAction Stop | ForEach-Object Program)
        if (-not (Test-PBSGuiInstallerFirewallRule $rules[0] $programs $Directory $options.firewall_created)) { throw 'A PBSGui-Web firewall rule already exists outside this installer. No firewall changes made.' }
        $rules[0] | Set-NetFirewallRule -Enabled True -Direction Inbound -Action Allow -Protocol TCP -LocalPort $port -Program (Join-Path $Directory 'pbsgui-web.exe') -Profile Domain,Private -RemoteAddress ($RemoteAddress -split ',') -ErrorAction Stop | Out-Null
    } else {
        New-NetFirewallRule -PolicyStore PersistentStore -Name 'PBSGui-Web' -DisplayName 'PBSGui web administration' -Group 'PBSGui Installer Web Access' -Direction Inbound -Action Allow -Protocol TCP -LocalPort $port -Program (Join-Path $Directory 'pbsgui-web.exe') -Profile Domain,Private -RemoteAddress ($RemoteAddress -split ',') -ErrorAction Stop | Out-Null
    }
    $options.firewall_created=$true
    $options.open_firewall=$true
    $options.firewall_remote_address=$RemoteAddress
    $options | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $Directory 'install-options.json') -Encoding utf8
    Write-Host "Allowed web TCP port $port on Domain/Private networks for $RemoteAddress."
}
function Assert-PBSGuiDesktopClosed {
    param([string]$Directory)
    foreach ($process in @(Get-Process -Name pbsgui -ErrorAction SilentlyContinue)) {
        if ($process.Path -ieq (Join-Path $Directory 'pbsgui.exe')) { throw 'Close the PBSGui desktop application (including its tray icon) before upgrading or uninstalling.' }
    }
}
function Install-PBSGuiComponents {
    param($Plan,[switch]$NonInteractive,[switch]$AddToPath,[switch]$OpenFirewall,[string]$FirewallRemoteAddress='LocalSubnet',[switch]$EnableWinRM,[string]$EnrollmentFile,[string]$ServiceStagingDirectory)
    Assert-PBSGuiAdministrator
    $serviceOnly='Service' -in $Plan.Components
    if (-not $serviceOnly -and ($EnrollmentFile -or $ServiceStagingDirectory)) { throw 'Enrollment and service staging options require -Components Service.' }
    if (-not $serviceOnly -and (Test-Path -LiteralPath (Join-Path $env:ProgramData 'pbsgui/managed-service.json'))) { throw 'This is a service-only SQL host. Install PBSGui management on another computer, or explicitly uninstall/wipe this role before converting it.' }
    $serviceSetup=@('service-setup')
    if ($EnrollmentFile) { $serviceSetup+=@('--enrollment',[IO.Path]::GetFullPath($EnrollmentFile)) }
    if ($ServiceStagingDirectory) { $serviceSetup+=@('--staging-directory',$ServiceStagingDirectory) }
    if ($serviceOnly) { Invoke-PBSGuiBinary (Join-Path $Plan.PayloadDirectory 'pbsgui-engine.exe') $serviceSetup }
    if ('Desktop' -in $Plan.Components) {
        if (Test-PBSGuiServerCore) { throw 'The original desktop UI requires Windows Desktop Experience. Choose Web or Cli on Server Core.' }
        if (-not (Test-PBSGuiWebView)) { throw 'The desktop UI requires Microsoft Edge WebView2. Use the unified graphical installer to install the runtime, or install the official runtime first.' }
    }
    $engine=Assert-PBSGuiServiceLocation 'pbsgui-engine' $Plan.InstallDirectory
    Assert-PBSGuiServiceLocation 'pbsgui-web' $Plan.InstallDirectory | Out-Null
    $web=Get-Service 'pbsgui-web' -ErrorAction SilentlyContinue
    if ('Web' -notin $Plan.Components -and $web -and $web.Status -ne 'Stopped') { throw 'An active web service depends on the engine. Choose Web/All to upgrade both, or stop the web service before installing another interface.' }
    Assert-PBSGuiDesktopClosed $Plan.InstallDirectory
    if ($OpenFirewall -and 'Web' -notin $Plan.Components) { throw 'Firewall setup requires the Web or All selection.' }
    if (-not $NonInteractive -and -not $AddToPath) { $AddToPath=(Read-Host 'Add PBSGui to the system PATH? [y/N]') -match '^(y|yes)$' }
    if (-not $NonInteractive -and 'Web' -in $Plan.Components -and -not $OpenFirewall) { $OpenFirewall=(Read-Host 'Allow incoming web access through Windows Firewall (Domain/Private, local subnet)? [y/N]') -match '^(y|yes)$' }
    if ('Web' -in $Plan.Components -and (Test-Path -LiteralPath (Join-Path $env:ProgramData 'pbsgui/web.json'))) {
        Invoke-PBSGuiBinary (Join-Path $Plan.PayloadDirectory 'pbsgui-config.exe') @('check-config')
        Write-Host 'Existing web configuration will be retained. Sign in with pbsgui-config after upgrading to review settings.'
    }
    if (-not $NonInteractive -and -not $EnableWinRM) { $EnableWinRM=(Read-Host 'Enable Windows PowerShell remoting (WinRM) for remote administration? [y/N]') -match '^(y|yes)$' }
    if ($EnableWinRM) {
        Import-Module (Join-Path $Plan.PayloadDirectory 'PBSGui.Maintenance.psm1') -Force
        Enable-PBSGuiWinRM
    }
    # All validation above precedes service interruption or file replacement.
    if ('Web' -in $Plan.Components) { Stop-PBSGuiService 'pbsgui-web' }
    Stop-PBSGuiService 'pbsgui-engine'
    New-Item -ItemType Directory -Force -Path $Plan.InstallDirectory | Out-Null
    foreach ($file in $Plan.Files) {
        $source=Join-Path $Plan.PayloadDirectory $file
        $destination=Join-Path $Plan.InstallDirectory $file
        if ([IO.Path]::GetFullPath($source) -ine [IO.Path]::GetFullPath($destination)) { New-Item -ItemType Directory -Force -Path (Split-Path $destination -Parent) | Out-Null; Copy-Item -LiteralPath $source -Destination $destination -Force }
    }
    $options=Read-PBSGuiInstallOptions $Plan.InstallDirectory
    if ($AddToPath) { $options.path_added=(Add-PBSGuiPath $Plan.InstallDirectory) -or $options.path_added }
    if ($OpenFirewall) { $options.open_firewall=$true; $options.firewall_remote_address=$FirewallRemoteAddress }
    $options | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $Plan.InstallDirectory 'install-options.json') -Encoding utf8
    if ($serviceOnly) { Invoke-PBSGuiBinary (Join-Path $Plan.InstallDirectory 'pbsgui-engine.exe') ($serviceSetup+@('--apply')) }
    if ($engine -and $engine.PathName -like '*pbsgui-engine-x86_64-pc-windows-msvc.exe*') {
        Invoke-PBSGuiBinary (Join-Path $Plan.InstallDirectory 'pbsgui-engine-x86_64-pc-windows-msvc.exe') @('service','uninstall')
    }
    Invoke-PBSGuiBinary (Join-Path $Plan.InstallDirectory 'pbsgui-engine.exe') @('service','install')
    $service=Get-Service 'pbsgui-engine' -ErrorAction Stop
    $service.WaitForStatus('Running',[TimeSpan]::FromSeconds(30))
    if ('Web' -in $Plan.Components) {
        $configPath=Join-Path $env:ProgramData 'pbsgui/web.json'
        if (-not (Test-Path -LiteralPath $configPath)) {
            if ($NonInteractive) {
                Write-Host 'Web binaries installed; configuration is required before the web service can be registered or started.'
                Write-Host "Run Install-PBSGui.ps1 -ConfigureWebOnly -InstallDirectory `"$($Plan.InstallDirectory)`" from this installation."
                return
            }
            Initialize-PBSGuiWeb -InstallDirectory $Plan.InstallDirectory -SkipFirewallQuestion
        } else {
            Invoke-PBSGuiBinary (Join-Path $Plan.InstallDirectory 'pbsgui-web.exe') @('service','install')
            $config=Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json
            if ($config.enabled) { Invoke-PBSGuiBinary (Join-Path $Plan.InstallDirectory 'pbsgui-web.exe') @('service','start') }
            if ($options.open_firewall) { Enable-PBSGuiFirewall $Plan.InstallDirectory $options.firewall_remote_address }
        }
    }
    Write-Host "Installed: $($Plan.Components -join ', ') and shared engine in $($Plan.InstallDirectory)."
    Write-Host 'Existing unselected interfaces and all backup configuration/credentials are preserved.'
}
function Uninstall-PBSGuiServices {
    param([string]$InstallDirectory)
    Assert-PBSGuiAdministrator
    $web=Assert-PBSGuiServiceLocation 'pbsgui-web' $InstallDirectory
    $engine=Assert-PBSGuiServiceLocation 'pbsgui-engine' $InstallDirectory
    Assert-PBSGuiDesktopClosed $InstallDirectory
    if ($web) { Invoke-PBSGuiBinary (Join-Path $InstallDirectory 'pbsgui-web.exe') @('service','uninstall') }
    if ($engine) {
        $name=if ($engine.PathName -like '*pbsgui-engine-x86_64-pc-windows-msvc.exe*') { 'pbsgui-engine-x86_64-pc-windows-msvc.exe' } else { 'pbsgui-engine.exe' }
        Invoke-PBSGuiBinary (Join-Path $InstallDirectory $name) @('service','uninstall')
    }
    $options=Read-PBSGuiInstallOptions $InstallDirectory
    if ($options.firewall_created) {
        $rules=@(Get-NetFirewallRule -PolicyStore PersistentStore -Name 'PBSGui-Web' -ErrorAction SilentlyContinue)
        foreach ($rule in $rules) {
            $programs=@($rule | Get-NetFirewallApplicationFilter -ErrorAction Stop | ForEach-Object Program)
            if ($rules.Count -eq 1 -and (Test-PBSGuiInstallerFirewallRule $rule $programs $InstallDirectory $true)) { $rule | Remove-NetFirewallRule -ErrorAction Stop }
            else { Write-Warning 'PBSGui-Web firewall ownership is unverified; preserving it for manual review.' }
        }
    }
    if ($options.path_added) {
        $current=Get-PBSGuiMachinePath
        $remaining=@($current -split ';' | Where-Object { [Environment]::ExpandEnvironmentVariables($_).TrimEnd('\','/') -ine $InstallDirectory.TrimEnd('\','/') })
        Set-PBSGuiMachinePath ($remaining -join ';')
        Send-PBSGuiEnvironmentChange
    }
    Write-Host 'Services removed. Backup configuration, credentials and encryption keys are preserved.'
}
Export-ModuleMember -Function Get-PBSGuiInstallPlan,Install-PBSGuiComponents,Initialize-PBSGuiWeb,Uninstall-PBSGuiServices
