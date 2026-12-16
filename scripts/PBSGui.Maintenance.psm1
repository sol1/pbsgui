Set-StrictMode -Version 2.0
$ErrorActionPreference='Stop'

function Assert-PBSGuiLocalAdministrator {
    $principal=New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Run locally on the target server in an elevated Windows PowerShell console. WinRM is not required.' }
}
function Assert-PBSGuiTarget {
    param([string]$ExpectedComputerName)
    if ($ExpectedComputerName -and $ExpectedComputerName -ine $env:COMPUTERNAME) { throw "Wrong computer: expected $ExpectedComputerName, running on $env:COMPUTERNAME. No changes made." }
}
function Get-PBSGuiLocalServices {
    # Get-Service uses the local service manager, without a WinRM connection.
    @(Get-Service -Name 'pbsgui-web','pbsgui-engine' -ErrorAction SilentlyContinue)
}
function Get-PBSGuiServiceRecord {
    param([string]$Name)
    Get-ItemProperty -LiteralPath ("HKLM:\SYSTEM\CurrentControlSet\Services\"+$Name) -ErrorAction Stop
}
function Get-PBSGuiBinaryDirectory {
    param([string]$ImagePath)
    $expanded=[Environment]::ExpandEnvironmentVariables($ImagePath)
    if ($expanded -notmatch '^"?(.+\\pbsgui-(?:web|engine(?:-x86_64-pc-windows-msvc)?)\.exe)"?\s+service\s+run\s*$') { throw "Unrecognized PBSGui service executable. Review the local service registration before removal." }
    Split-Path $Matches[1] -Parent
}
function Get-PBSGuiRegistrations {
    $bases=@('HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall','HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall','HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall')
    foreach ($hive in @(Get-ChildItem -LiteralPath 'Registry::HKEY_USERS')) {
        if ($hive.PSChildName -match '^S-1-5-21-[0-9-]+$') {
            $bases+=@("$($hive.PSPath)\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall","$($hive.PSPath)\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall")
        }
    }
    foreach ($base in ($bases | Select-Object -Unique)) {
        $path=Join-Path $base 'pbsgui'
        if (Test-Path -LiteralPath $path) { Get-ItemProperty -LiteralPath $path }
    }
}
function Test-PBSGuiInstallerFirewallRule {
    param($Rule,[string[]]$Programs,[string]$Directory,[bool]$InstallerCreated=$false)
    if ($Rule.Name -cne 'PBSGui-Web' -or $Programs.Count -ne 1) { return $false }
    # New installs carry an explicit owner group. Older installers need BOTH
    # their saved creation record and the exact application path, never a label.
    $marked=$Rule.Group -ceq 'PBSGui Installer Web Access'
    $legacy=-not $Rule.Group -and $Rule.DisplayName -ceq 'PBSGui web administration' -and $InstallerCreated
    if (-not ($marked -or $legacy)) { return $false }
    try {
        $expected=[IO.Path]::GetFullPath((Join-Path $Directory 'pbsgui-web.exe'))
        $actual=[IO.Path]::GetFullPath([Environment]::ExpandEnvironmentVariables($Programs[0]))
        return $actual -ieq $expected
    } catch { return $false }
}
function Get-PBSGuiOwnedFirewallRules {
    param([string[]]$InstallDirectories=@())
    @(Get-NetFirewallRule -PolicyStore PersistentStore -ErrorAction Stop | Where-Object {
        $rule=$_
        if ($rule.Name -ceq 'PBSGui-WinRM' -and $rule.Group -ceq 'PBSGui Remote Management') { return $true }
        if ($rule.Name -cmatch '^PBSGui-Web-Port-([1-9][0-9]{0,4})$' -and $rule.Group -ceq 'PBSGui Engine Port Access' -and [int]$Matches[1] -le 65535) { return $true }
        if ($rule.Name -cne 'PBSGui-Web') { return $false }
        if ($rule.Group -ceq 'PBSGui Installer Web Access') { return $true }
        if ($rule.Group) { return $false }
        foreach ($directory in $InstallDirectories) {
            $record=Join-Path $directory 'install-options.json'
            if (-not (Test-Path -LiteralPath $record -PathType Leaf)) { continue }
            try {
                $options=Get-Content -LiteralPath $record -Raw | ConvertFrom-Json
                $created=$options.PSObject.Properties['firewall_created']
                if (-not $created -or $created.Value -isnot [bool] -or -not $created.Value) { continue }
                $programs=@($rule | Get-NetFirewallApplicationFilter -ErrorAction Stop | ForEach-Object Program)
                if (Test-PBSGuiInstallerFirewallRule $rule $programs $directory $true) { return $true }
            } catch { Write-Warning 'Could not verify a legacy PBSGui-Web firewall rule; preserving it for manual review.' }
        }
        return $false
    })
}
function Get-PBSGuiLocalInventory {
    param([string]$InstallDirectory)
    $directories=@("$env:ProgramFiles\PBSGui")
    if (${env:ProgramFiles(x86)}) { $directories+="${env:ProgramFiles(x86)}\PBSGui" }
    if ($InstallDirectory) { $directories+=$InstallDirectory }
    foreach ($root in @(Get-PBSGuiProfileRoots)) {
        $directories+=@((Join-Path $root 'AppData\Local\PBSGui'),(Join-Path $root 'AppData\Local\Programs\PBSGui'))
    }
    $accounts=@()
    $services=@(Get-PBSGuiLocalServices)
    foreach ($service in $services) {
        $record=Get-PBSGuiServiceRecord $service.Name
        $directories+=Get-PBSGuiBinaryDirectory $record.ImagePath
        $accounts+=$record.ObjectName
    }
    $registrations=@(Get-PBSGuiRegistrations)
    foreach ($registration in $registrations) {
        if ($registration.PSObject.Properties['InstallLocation'] -and $registration.InstallLocation) { $directories+=$registration.InstallLocation }
    }
    $directories=@($directories | ForEach-Object { [IO.Path]::GetFullPath($_).TrimEnd('\') } | Select-Object -Unique)
    $directories=@($directories | Where-Object {
        $candidate=$_
        @('pbsgui-engine.exe','pbsgui-engine-x86_64-pc-windows-msvc.exe','pbsgui.exe','pbsgui-web.exe','pbsgui-cli.exe','pbsgui-config.exe') | Where-Object { Test-Path -LiteralPath (Join-Path $candidate $_) -PathType Leaf }
    })
    [pscustomobject]@{
        ComputerName=$env:COMPUTERNAME
        InstallDirectories=@($directories | Where-Object { Test-Path -LiteralPath $_ })
        Services=$services
        ServiceAccounts=@($accounts | Select-Object -Unique)
        Registrations=$registrations
        FirewallRules=@(Get-PBSGuiOwnedFirewallRules -InstallDirectories $directories)
        StateDirectory=(Join-Path $env:ProgramData 'pbsgui')
    }
}
function Test-PBSGuiWinRM {
    param([string]$ComputerName='localhost',[Management.Automation.PSCredential]$Credential,[switch]$UseSSL)
    $arguments=@{ComputerName=$ComputerName;Authentication='Negotiate';ErrorAction='Stop'}
    if ($Credential) { $arguments.Credential=$Credential }
    if ($UseSSL) { $arguments.UseSSL=$true }
    try {
        Test-WSMan @arguments | Out-Null
        [pscustomobject]@{ComputerName=$ComputerName;Success=$true;Message='WinRM authenticated successfully. This does not grant PBSGui web access.'}
    } catch {
        [pscustomobject]@{ComputerName=$ComputerName;Success=$false;Message="WinRM check failed: $($_.Exception.Message) No install/uninstall was attempted. Run PBSGui maintenance locally on that server, or check client credentials, domain trust/SPN, WinRM listener and firewall. Enabling a listener alone does not fix authentication. Use -Credential (Get-Credential) for an explicit account; no password is stored by PBSGui."}
    }
}
function Enable-PBSGuiWinRM {
    param([string[]]$RemoteAddress=@('LocalSubnet'))
    Assert-PBSGuiLocalAdministrator
    $owned=Get-NetFirewallRule -Name 'PBSGui-WinRM' -ErrorAction SilentlyContinue
    if ($owned -and $owned.Group -ne 'PBSGui Remote Management') { throw 'PBSGui-WinRM is owned by another configuration. No WinRM setup attempted.' }
    $before=@{}
    foreach ($rule in @(Get-NetFirewallRule -Name 'WINRM-*' -ErrorAction SilentlyContinue)) { $before[$rule.Name]=$rule.Enabled }
    # Keep Windows authentication defaults. Restore built-in firewall enablement
    # after Windows setup and grant access through an app-owned removable rule.
    try { Enable-PSRemoting -Force -ErrorAction Stop }
    finally {
        foreach ($rule in @(Get-NetFirewallRule -Name 'WINRM-*' -ErrorAction SilentlyContinue)) {
            $enabled=if ($before.ContainsKey($rule.Name)) { $before[$rule.Name] } else { 'False' }
            Set-NetFirewallRule -Name $rule.Name -Enabled $enabled -ErrorAction Stop | Out-Null
        }
    }
    if ($owned) {
        Set-NetFirewallRule -Name 'PBSGui-WinRM' -Enabled True -Direction Inbound -Action Allow -Protocol TCP -LocalPort 5985 -Service WinRM -Profile Domain,Private -RemoteAddress $RemoteAddress -ErrorAction Stop | Out-Null
    } else {
        New-NetFirewallRule -Name 'PBSGui-WinRM' -DisplayName 'PBSGui Windows remote management' -Group 'PBSGui Remote Management' -Enabled True -Direction Inbound -Action Allow -Protocol TCP -LocalPort 5985 -Service WinRM -Profile Domain,Private -RemoteAddress $RemoteAddress -ErrorAction Stop | Out-Null
    }
    $result=Test-PBSGuiWinRM
    $result
    if (-not $result.Success) { throw 'WinRM setup ran but its authenticated local check failed. See the diagnostic above; PBSGui install has not started.' }
    Write-Host "WinRM enabled with a PBSGui-owned TCP 5985 rule (Domain/Private; $($RemoteAddress -join ',')). Uninstall removes this rule. Existing built-in firewall enablement is preserved."
    Write-Host 'The shared Windows WinRM service/listeners remain configured on uninstall; no PBSGui-owned firewall access remains.'
    Write-Host 'From the administrator workstation, validate: Test-WSMan SERVER -Authentication Negotiate -Credential (Get-Credential)'
}
function Assert-PBSGuiSafeTree {
    param([string]$Path)
    if (-not [IO.Path]::IsPathRooted($Path) -or $Path.StartsWith('\\')) { throw 'Removal requires an absolute local path.' }
    $full=[IO.Path]::GetFullPath($Path).TrimEnd('\')
    $blocked=@([IO.Path]::GetPathRoot($full).TrimEnd('\'),$env:SystemRoot,$env:ProgramFiles,${env:ProgramFiles(x86)},$env:ProgramData,$env:USERPROFILE,(Split-Path $env:USERPROFILE -Parent))
    if ($full -in $blocked) { throw "Refusing broad removal target: $full" }
    $ancestor=$full
    while ($ancestor) {
        if (Test-Path -LiteralPath $ancestor) {
            if ((Get-Item -LiteralPath $ancestor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Refusing reparse point: $ancestor" }
        }
        $parent=Split-Path $ancestor -Parent
        if ($parent -eq $ancestor) { break }; $ancestor=$parent
    }
    if (Test-Path -LiteralPath $full) {
        # Walk one level at a time and reject links BEFORE considering children.
        $pending=New-Object 'Collections.Generic.Stack[string]'; $pending.Push($full)
        while ($pending.Count) {
            foreach ($item in @(Get-ChildItem -LiteralPath $pending.Pop() -Force -ErrorAction Stop)) {
                if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Refusing reparse point: $($item.FullName)" }
                if ($item.PSIsContainer) { $pending.Push($item.FullName) }
            }
        }
    }
    return $full
}
function Get-PBSGuiCredentialPurgeScript {
    # Only the target name is marshalled. Secret blobs are never read or logged.
    @'
$ErrorActionPreference='Stop'
Add-Type -TypeDefinition @"
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
public static class PBSGuiCredentialPurge {
  [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)]
  struct Header { public uint Flags; public uint Type; public string TargetName; }
  [DllImport("advapi32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
  static extern bool CredEnumerate(string filter, uint flags, out uint count, out IntPtr credentials);
  [DllImport("advapi32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
  static extern bool CredDelete(string target, uint type, uint flags);
  [DllImport("advapi32.dll")] static extern void CredFree(IntPtr credentials);
  public static int Purge() {
    uint count; IntPtr credentials; int removed=0;
    if (!CredEnumerate(null,0,out count,out credentials)) {
      int error=Marshal.GetLastWin32Error(); if (error==1168) return 0;
      throw new Win32Exception(error);
    }
    try {
      for (int i=0;i<count;i++) {
        var header=(Header)Marshal.PtrToStructure(Marshal.ReadIntPtr(credentials,i*IntPtr.Size),typeof(Header));
        if (header.Type==1 && header.TargetName.EndsWith(".pbsgui",StringComparison.OrdinalIgnoreCase)) {
          if (!CredDelete(header.TargetName,1,0)) throw new Win32Exception(Marshal.GetLastWin32Error());
          removed++;
        }
      }
      return removed;
    } finally { CredFree(credentials); }
  }
}
"@
[PBSGuiCredentialPurge]::Purge()
'@
}
function Remove-PBSGuiCurrentCredentials {
    if (-not ('PBSGuiCredentialPurge' -as [type])) { return & ([scriptblock]::Create((Get-PBSGuiCredentialPurgeScript))) }
    [PBSGuiCredentialPurge]::Purge()
}
function Remove-PBSGuiSystemCredentials {
    $taskName='PBSGui-Wipe-'+[Guid]::NewGuid().ToString('N')
    $directory=Join-Path $env:ProgramData $taskName
    if (Test-Path -LiteralPath $directory) { throw 'Temporary SYSTEM helper directory already exists.' }
    New-Item -ItemType Directory -Path $directory | Out-Null
    try {
        $acl=New-Object Security.AccessControl.DirectorySecurity
        $acl.SetAccessRuleProtection($true,$false)
        foreach ($sid in @('S-1-5-18','S-1-5-32-544')) {
            $identity=New-Object Security.Principal.SecurityIdentifier($sid)
            $acl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule($identity,'FullControl','ContainerInherit,ObjectInherit','None','Allow')))
        }
        Set-Acl -LiteralPath $directory -AclObject $acl
        $helper=Join-Path $directory 'purge.ps1'; $result=Join-Path $directory 'result.txt'
        $script=(Get-PBSGuiCredentialPurgeScript).TrimEnd()+" | Set-Content -LiteralPath '"+$result.Replace("'","''")+"' -Encoding ascii"
        Set-Content -LiteralPath $helper -Value $script -Encoding UTF8
        $powershell=Join-Path ([Environment]::SystemDirectory) 'WindowsPowerShell\v1.0\powershell.exe'
        $action=New-ScheduledTaskAction -Execute $powershell -Argument ('-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "'+$helper+'"')
        $principal=New-ScheduledTaskPrincipal -UserId 'SYSTEM' -LogonType ServiceAccount -RunLevel Highest
        $settings=New-ScheduledTaskSettingsSet -ExecutionTimeLimit (New-TimeSpan -Minutes 1)
        Register-ScheduledTask -TaskName $taskName -Action $action -Principal $principal -Settings $settings -ErrorAction Stop | Out-Null
        Start-ScheduledTask -TaskName $taskName
        $deadline=[DateTime]::UtcNow.AddSeconds(45)
        while (-not (Test-Path -LiteralPath $result) -and [DateTime]::UtcNow -lt $deadline) { Start-Sleep -Milliseconds 250 }
        if (-not (Test-Path -LiteralPath $result)) { throw 'SYSTEM credential cleanup failed or timed out. Wipe is incomplete; application data has not been deleted.' }
        $count=0
        if (-not [int]::TryParse((Get-Content -LiteralPath $result -Raw).Trim(),[ref]$count)) { throw 'Invalid SYSTEM cleanup result.' }
        return $count
    } finally {
        $task=Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue
        if ($task) { Stop-ScheduledTask -TaskName $taskName -ErrorAction Stop; Unregister-ScheduledTask -TaskName $taskName -Confirm:$false -ErrorAction Stop }
        $safe=Assert-PBSGuiSafeTree $directory
        Remove-Item -LiteralPath $safe -Recurse -Force
    }
}
function Remove-PBSGuiServiceRegistration {
    param([string]$Name)
    $service=Get-Service -Name $Name -ErrorAction SilentlyContinue
    if ($service) {
        if ($service.Status -ne 'Stopped') { Stop-Service -Name $Name -ErrorAction Stop; $service.WaitForStatus('Stopped',[TimeSpan]::FromSeconds(30)) }
        & (Join-Path ([Environment]::SystemDirectory) 'sc.exe') delete $Name | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "Failed to remove $Name. Wipe is incomplete." }
        $service.Dispose()
        $deadline=[DateTime]::UtcNow.AddSeconds(30)
        while ((Get-Service -Name $Name -ErrorAction SilentlyContinue) -and [DateTime]::UtcNow -lt $deadline) { Start-Sleep -Milliseconds 250 }
        if (Get-Service -Name $Name -ErrorAction SilentlyContinue) { throw "$Name is marked for deletion; close service-management handles and retry. Removal is incomplete." }
    }
}
function Get-PBSGuiUserStateDirectories {
    foreach ($root in @(Get-PBSGuiProfileRoots)) {
        foreach ($suffix in @('AppData\Local\au.com.sol1.pbsgui','AppData\Roaming\au.com.sol1.pbsgui')) { Join-Path $root $suffix }
    }
}
function Get-PBSGuiProfileRoots {
    foreach ($profile in @(Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\*')) { [Environment]::ExpandEnvironmentVariables($profile.ProfileImagePath) }
}
function Remove-PBSGuiPathEntries {
    param([string[]]$Directories)
    foreach ($scope in @('Machine','User')) {
        $path=[string][Environment]::GetEnvironmentVariable('Path',$scope)
        $remaining=@($path -split ';' | Where-Object { [Environment]::ExpandEnvironmentVariables($_).TrimEnd('\','/') -notin $Directories })
        if (($remaining -join ';') -ne $path) { [Environment]::SetEnvironmentVariable('Path',($remaining -join ';'),$scope) }
    }
}
function Remove-PBSGuiLocalInstallation {
    param([string]$InstallDirectory,[string]$ExpectedComputerName,[switch]$Wipe,[switch]$FromUninstaller)
    Assert-PBSGuiTarget $ExpectedComputerName
    Assert-PBSGuiLocalAdministrator
    $inventory=Get-PBSGuiLocalInventory $InstallDirectory
    if ($Wipe) {
        foreach ($account in $inventory.ServiceAccounts) {
            if ($account -notin @('LocalSystem','NT AUTHORITY\SYSTEM')) { throw "Cannot fully wipe credentials for custom service account $account. Run its credential cleanup under that identity first. No services stopped." }
        }
    }
    $files=@('pbsgui.exe','pbsgui-engine.exe','pbsgui-engine-x86_64-pc-windows-msvc.exe','pbsgui-web.exe','pbsgui-config.exe','pbsgui-cli.exe','Install-PBSGui.ps1','Install-ServerCore.ps1','PBSGui.Installer.psm1','Manage-PBSGui.ps1','PBSGui.Maintenance.psm1','Verify-WebViewInstaller.ps1','install-options.json','LICENSE','INSTALLATION.md','SECURITY-VALIDATION.md','SERVER-CORE.md','CLI.md','LOCAL-ACCOUNTS.md','SQL-CREDENTIALS.md','New-PBSGuiSqlCredentialScript.ps1','sql-metadata/metadata-state.sql','sql-metadata/metadata-backup.sql','sql-metadata/metadata-topology.sql')
    $files+='SERVICE.md'
    if (-not $FromUninstaller) { $files+='uninstall.exe' }
    # Verify ALL targets before the first mutation. Install roots are not deleted
    # recursively; only the allowlisted application files are removed there.
    $directories=@($inventory.InstallDirectories | ForEach-Object { Assert-PBSGuiSafeTree $_ })
    $state=@()
    if ($Wipe) {
        $state+=Assert-PBSGuiSafeTree $inventory.StateDirectory
        foreach ($path in @(Get-PBSGuiUserStateDirectories)) { $state+=Assert-PBSGuiSafeTree $path }
    }
    foreach ($service in $inventory.Services) { $service.Dispose() }
    foreach ($name in @('pbsgui-web','pbsgui-engine')) {
        Remove-PBSGuiServiceRegistration $name
    }
    foreach ($directory in $directories) {
        foreach ($process in @(Get-Process -Name 'pbsgui','pbsgui-cli','pbsgui-config','pbsgui-web','pbsgui-engine','pbsgui-engine-x86_64-pc-windows-msvc' -ErrorAction SilentlyContinue)) {
            if ($process.Path -and (Split-Path $process.Path -Parent) -ieq $directory) { Stop-Process -Id $process.Id -Force -ErrorAction Stop; $process.WaitForExit(10000) | Out-Null }
        }
    }
    if ($Wipe) {
        $systemCount=Remove-PBSGuiSystemCredentials
        $userCount=Remove-PBSGuiCurrentCredentials
        Write-Host "Deleted PBSGui credentials: SYSTEM=$systemCount; current account=$userCount."
        Write-Warning 'Windows vaults for other user accounts require cleanup while signed in as those accounts. Historical custom-account credentials cannot be verified from this identity.'
    }
    foreach ($rule in $inventory.FirewallRules) { $rule | Remove-NetFirewallRule -ErrorAction Stop }
    Remove-PBSGuiPathEntries $directories
    foreach ($directory in $directories) {
        foreach ($file in $files) {
            $target=Join-Path $directory $file
            if (Test-Path -LiteralPath $target) { Remove-Item -LiteralPath $target -Force -ErrorAction Stop }
        }
        $metadata=Join-Path $directory 'sql-metadata'
        if ((Test-Path -LiteralPath $metadata) -and -not @(Get-ChildItem -LiteralPath $metadata -Force).Count) { Remove-Item -LiteralPath $metadata -Force }
        # The running NSIS uninstaller removes itself after this helper returns.
        if (-not @(Get-ChildItem -LiteralPath $directory -Force).Count) { Remove-Item -LiteralPath $directory -Force }
    }
    foreach ($path in $state) { if (Test-Path -LiteralPath $path) { $safe=Assert-PBSGuiSafeTree $path; Remove-Item -LiteralPath $safe -Recurse -Force } }
    foreach ($registration in $inventory.Registrations) { if (Test-Path -LiteralPath $registration.PSPath) { Remove-Item -LiteralPath $registration.PSPath -Force -ErrorAction Stop } }
    $links=@((Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\PBSGui'),(Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\PBSGui'))
    foreach ($folder in $links) {
        if (Test-Path -LiteralPath $folder) {
            $safe=Assert-PBSGuiSafeTree $folder
            foreach ($name in @('PBSGui - Desktop.lnk','PBSGui - CLI.lnk','PBSGui - Configure Web.lnk')) {
                $link=Join-Path $safe $name
                if (Test-Path -LiteralPath $link) { Remove-Item -LiteralPath $link -Force }
            }
            if (-not @(Get-ChildItem -LiteralPath $safe -Force).Count) { Remove-Item -LiteralPath $safe -Force }
        }
    }
    foreach ($root in @($env:PUBLIC,$env:USERPROFILE)) {
        if ($root) {
            $link=Join-Path $root 'Desktop\pbsgui.lnk'
            if (Test-Path -LiteralPath $link) { Assert-PBSGuiSafeTree (Split-Path $link -Parent) | Out-Null; Remove-Item -LiteralPath $link -Force }
        }
    }
    foreach ($root in @($env:ProgramData,$env:APPDATA)) {
        $link=Join-Path $root 'Microsoft\Windows\Start Menu\Programs\pbsgui.lnk'
        if (Test-Path -LiteralPath $link) { Assert-PBSGuiSafeTree (Split-Path $link -Parent) | Out-Null; Remove-Item -LiteralPath $link -Force }
    }
    if (@(Get-PBSGuiLocalServices).Count -or @(Get-PBSGuiOwnedFirewallRules).Count) { throw 'PBSGui services or firewall rules remain. Removal is incomplete.' }
    if ($Wipe) { Write-Host 'Local PBSGui applications, rules, state and SYSTEM/current-user credentials removed. Other-user vault cleanup must be verified separately.' }
    else { Write-Host 'Local PBSGui applications and firewall rules removed. Configuration and stored credentials preserved. Use -Wipe for destructive state/key removal.' }
    Write-Host 'Shared Windows WinRM/WebView2 and remote PBS backups/SQL databases were not removed.'
}
Export-ModuleMember -Function Get-PBSGuiLocalInventory,Test-PBSGuiWinRM,Enable-PBSGuiWinRM,Remove-PBSGuiLocalInstallation,Remove-PBSGuiCurrentCredentials,Assert-PBSGuiTarget,Test-PBSGuiInstallerFirewallRule
