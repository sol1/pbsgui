#requires -Version 5.1
# All destructive tests target generated fixtures. Machine APIs are mocked.
$ErrorActionPreference='Stop'
$repo=Split-Path $PSScriptRoot -Parent
function Assert($Condition,[string]$Message) { if (-not $Condition) { throw $Message } }
function Expect-Failure([scriptblock]$Action,[string]$Pattern) {
    try { & $Action; throw 'Expected failure was not raised.' } catch { if ($_.Exception.Message -notmatch $Pattern) { throw } }
}
function New-TestModule { Import-Module "$PSScriptRoot/PBSGui.Maintenance.psm1" -Force -PassThru }
$passed=0
$module=New-TestModule
& $module {
    function script:Test-WSMan { param($ComputerName,$Authentication,$Credential,$UseSSL,$ErrorAction); throw 'Negotiate authentication failed: 0x80090350' }
    function script:Enable-PSRemoting { throw 'UNSAFE: diagnostic enabled remoting' }
    $result=Test-PBSGuiWinRM -ComputerName ausdbprod01
    if ($result.Success -or $result.Message -notmatch '0x80090350' -or $result.Message -notmatch 'No install/uninstall was attempted' -or $result.Message -notmatch 'credentials') { throw 'Authentication failure was misreported.' }
}
$passed++
$module=New-TestModule
& $module {
    $script:calls=0
    function script:Assert-PBSGuiLocalAdministrator { }
    function script:Enable-PSRemoting { param([switch]$Force,$ErrorAction); if (-not $Force) { throw 'Missing explicit setup mode' }; $script:calls++ }
    function script:Test-WSMan { param($ComputerName,$Authentication,$Credential,$UseSSL,$ErrorAction); if ($Authentication -ne 'Negotiate') { throw 'Authentication weakened' } }
    Enable-PBSGuiWinRM | Out-Null
    if ($script:calls -ne 1) { throw 'Opt-in setup did not execute exactly once.' }
}
$passed++
$module=New-TestModule
& $module {
    function script:Get-NetFirewallRule {
        param($ErrorAction)
        foreach ($item in @(
            @('PBSGui-Web','PBSGui web administration',''),
            @('PBSGui-Web-Port-8097','helper','PBSGui Engine Port Access'),
            @('{manual-guid}','PBSGui web 8097',''),
            @('foreign','Other application',''),
            @('PBSGui-Web-Port-9999','Foreign helper owner','Other group')
        )) { [pscustomobject]@{Name=$item[0];DisplayName=$item[1];Group=$item[2]} }
    }
    $names=@(Get-PBSGuiOwnedFirewallRules | ForEach-Object Name)
    if ($names.Count -ne 3 -or 'foreign' -in $names -or 'PBSGui-Web-Port-9999' -in $names) { throw 'Firewall ownership filtering failed' }
}
$passed++
# Explicit credentials and SSL must be forwarded; never serialize the password.
$module=New-TestModule
& $module {
    $secret=ConvertTo-SecureString 'fixture-only' -AsPlainText -Force
    $script:credential=New-Object Management.Automation.PSCredential('DOMAIN\fixture',$secret)
    function script:Test-WSMan {
        param($ComputerName,$Authentication,$Credential,[switch]$UseSSL,$ErrorAction)
        if ($ComputerName -ne 'fixture' -or -not $UseSSL -or $Credential -ne $script:credential) { throw 'Connection arguments lost' }
    }
    $result=Test-PBSGuiWinRM -ComputerName fixture -Credential $script:credential -UseSSL
    if (-not $result.Success -or ($result | ConvertTo-Json) -match 'fixture-only') { throw 'Credential forwarding/result failed' }
}
$passed++
if ($env:OS -eq 'Windows_NT') {
    $fixture=Join-Path $repo ('artifacts/maintenance-tests/'+[Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $fixture -Force | Out-Null
    foreach ($wipe in @($false,$true)) {
        $directory=Join-Path $fixture "install-$wipe"; $state=Join-Path $fixture "state-$wipe"
        New-Item -ItemType Directory -Path $directory,$state | Out-Null
        foreach ($name in @('pbsgui-engine.exe','pbsgui-web.exe','uninstall.exe','unrelated.txt')) { Set-Content -LiteralPath (Join-Path $directory $name) fixture }
        Set-Content -LiteralPath (Join-Path $state 'web.json') fixture
        $module=New-TestModule
        & $module {
            param($directory,$state)
            $script:inventory=[pscustomobject]@{InstallDirectories=@($directory);StateDirectory=$state;ServiceAccounts=@('LocalSystem');Services=@();Registrations=@();FirewallRules=@([pscustomobject]@{Name='PBSGui-Web'})}
            $script:events=New-Object 'Collections.Generic.List[string]'
            function script:Assert-PBSGuiLocalAdministrator { }
            function script:Get-PBSGuiLocalInventory { param($InstallDirectory); $script:inventory }
            function script:Get-PBSGuiUserStateDirectories { @() }
            function script:Get-Process { param($Name,$ErrorAction); @() }
            function script:Remove-PBSGuiServiceRegistration { param($Name); $script:events.Add("remove:$Name") }
            function script:Remove-PBSGuiSystemCredentials { $script:events.Add('credentials:SYSTEM'); 2 }
            function script:Remove-PBSGuiCurrentCredentials { $script:events.Add('credentials:current'); 1 }
            function script:Remove-NetFirewallRule { param([Parameter(ValueFromPipeline)]$InputObject); process { $script:events.Add('firewall') } }
            function script:Remove-PBSGuiPathEntries { param($Directories); $script:events.Add('path') }
            function script:Get-PBSGuiLocalServices { @() }
            function script:Get-PBSGuiOwnedFirewallRules { @() }
        } $directory $state
        # Isolate shortcut locations too, even though there are no links to remove.
        $savedData=$env:ProgramData; $savedAppData=$env:APPDATA; $savedPublic=$env:PUBLIC; $savedUserProfile=$env:USERPROFILE
        try {
            $env:ProgramData=$fixture; $env:APPDATA=$fixture; $env:PUBLIC=$fixture; $env:USERPROFILE=$fixture
            Remove-PBSGuiLocalInstallation -Wipe:$wipe -ExpectedComputerName $env:COMPUTERNAME
        } finally { $env:ProgramData=$savedData; $env:APPDATA=$savedAppData; $env:PUBLIC=$savedPublic; $env:USERPROFILE=$savedUserProfile }
        $events=& $module { $script:events.ToArray() }
        Assert ($events[0] -eq 'remove:pbsgui-web' -and $events[1] -eq 'remove:pbsgui-engine') 'Service removal order changed.'
        Assert ('firewall' -in $events -and 'path' -in $events) 'Uninstall left application exposure/path behind.'
        Assert (('credentials:SYSTEM' -in $events) -eq $wipe) 'SYSTEM credentials did not follow wipe selection.'
        Assert (('credentials:current' -in $events) -eq $wipe) 'Current-user credentials did not follow wipe selection.'
        Assert ((Test-Path -LiteralPath $state) -eq (-not $wipe)) 'State deletion did not follow wipe selection.'
        Assert (Test-Path -LiteralPath (Join-Path $directory 'unrelated.txt')) 'Unrelated custom-directory data removed.'
        Assert (-not (Test-Path -LiteralPath (Join-Path $directory 'pbsgui-engine.exe'))) 'Application binary remains.'
        Assert (-not (Test-Path -LiteralPath (Join-Path $directory 'uninstall.exe'))) 'Inactive uninstaller remains.'
        $passed++
    }
    $module=New-TestModule
    & $module {
        param($fixture)
        function script:Assert-PBSGuiLocalAdministrator { }
        function script:Get-PBSGuiLocalInventory { param($InstallDirectory); [pscustomobject]@{ServiceAccounts=@('DOMAIN\custom')} }
        function script:Remove-PBSGuiServiceRegistration { throw 'UNSAFE: service stopped before preflight' }
        try { Remove-PBSGuiLocalInstallation -Wipe; throw 'Custom account accepted' } catch { if ($_.Exception.Message -notmatch 'custom service account') { throw } }
        try { Assert-PBSGuiTarget 'not-this-machine'; throw 'Wrong machine accepted' } catch { if ($_.Exception.Message -notmatch 'Wrong computer') { throw } }
        foreach ($path in @($env:SystemRoot,$env:ProgramFiles,[IO.Path]::GetPathRoot($fixture))) {
            try { Assert-PBSGuiSafeTree $path; throw 'Broad path accepted' } catch { if ($_.Exception.Message -notmatch 'broad removal') { throw } }
        }
        $link=Join-Path $fixture 'junction'; $outside=Join-Path $fixture 'outside'
        New-Item -ItemType Directory -Path $outside | Out-Null
        Set-Content (Join-Path $outside 'keep.txt') fixture
        New-Item -ItemType Junction -Path $link -Target $outside | Out-Null
        try { Assert-PBSGuiSafeTree $link; throw 'Junction accepted' } catch { if ($_.Exception.Message -notmatch 'reparse') { throw } }
        if (-not (Test-Path -LiteralPath (Join-Path $outside 'keep.txt'))) { throw 'Junction target modified' }
        # Native type compilation only; never enumerate/delete real credentials.
        $script=Get-PBSGuiCredentialPurgeScript
        $compileOnly=$script.Substring(0,$script.LastIndexOf('[PBSGuiCredentialPurge]::Purge()'))
        & ([scriptblock]::Create($compileOnly))
    } $fixture
    $passed++
    # Exercise the actual SYSTEM task/ACL/timeout/cleanup path on elevated CI,
    # substituting a numeric fixture payload that never touches a credential vault.
    $elevated=([Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    if ($elevated) {
        $module=New-TestModule
        & $module {
            function script:Get-PBSGuiCredentialPurgeScript { '42' }
            if ((Remove-PBSGuiSystemCredentials) -ne 42) { throw 'SYSTEM fixture helper failed' }
        }
        $passed++
    } else { Write-Output 'SKIP SYSTEM scheduled-task fixture: elevation required.' }
}
# These tests must never depend on a machine's WinRM or credentials.
Write-Output "Passed $passed maintenance scenarios. No machine services, firewall, WinRM or credential stores changed."
