#requires -Version 7.0
# Installer orchestration tests use fixture files and mocked Windows services only.
$ErrorActionPreference='Stop'
$repo=Split-Path $PSScriptRoot -Parent
$fixture=Join-Path $repo ('artifacts/installer-tests/'+[Guid]::NewGuid().ToString('N'))
$payload=Join-Path $fixture 'payload'
New-Item -ItemType Directory -Path $payload -Force | Out-Null
$originalProgramData=$env:ProgramData
$env:ProgramData=Join-Path $fixture 'default-program-data'
try {
foreach ($name in @('pbsgui-engine.exe','pbsgui.exe','pbsgui-web.exe','pbsgui-config.exe','pbsgui-cli.exe','Install-PBSGui.ps1','PBSGui.Installer.psm1','Manage-PBSGui.ps1','PBSGui.Maintenance.psm1')) { Set-Content -LiteralPath (Join-Path $payload $name) -Value 'fixture' }
function Assert($Condition,[string]$Message) { if (-not $Condition) { throw $Message } }
function Expect-Failure([scriptblock]$Action,[string]$Pattern) {
    try { & $Action; throw 'Expected failure was not raised.' } catch { if ($_.Exception.Message -notmatch $Pattern) { throw } }
}
function New-TestModule {
    Import-Module (Join-Path $repo 'scripts/PBSGui.Installer.psm1') -Force -PassThru
}
$passed=0
foreach ($mode in @('Service','Desktop','Web','Cli','All')) {
    $module=New-TestModule
    $destination=Join-Path $fixture $mode
    $plan=Get-PBSGuiInstallPlan $payload $destination $mode
    $expected=@('pbsgui-engine.exe','Install-PBSGui.ps1','PBSGui.Installer.psm1','Manage-PBSGui.ps1','PBSGui.Maintenance.psm1')
    if ($mode -in @('Desktop','All')) { $expected+='pbsgui.exe' }
    if ($mode -in @('Web','All')) { $expected+=@('pbsgui-web.exe','pbsgui-config.exe') }
    if ($mode -in @('Cli','All')) { $expected+='pbsgui-cli.exe' }
    Assert (-not (Compare-Object $expected $plan.Files)) "Incorrect payload selection for $mode."
    & $module {
        $script:events=[Collections.Generic.List[string]]::new()
        function script:Assert-PBSGuiAdministrator { }
        function script:Test-PBSGuiServerCore { return $false }
        function script:Test-PBSGuiWebView { $script:events.Add('webview-check'); return $true }
        function script:Assert-PBSGuiServiceLocation { param($Name,$Directory); return $null }
        function script:Get-Process { param($Name,$ErrorAction); return @() }
        function script:Get-Service {
            param($Name,$ErrorAction)
            if ($Name -eq 'pbsgui-web') { return $null }
            $service=[pscustomobject]@{Status='Running'}
            $service | Add-Member ScriptMethod WaitForStatus { param($state,$timeout); if ($state -ne 'Running') { throw 'Unexpected wait.' } }
            return $service
        }
        function script:Stop-PBSGuiService { param($Name); $script:events.Add("stop:$Name") }
        function script:Invoke-PBSGuiBinary { param($Path,$Arguments); $script:events.Add(([IO.Path]::GetFileName($Path))+':'+($Arguments -join ' ')) }
        function script:Initialize-PBSGuiWeb { param($InstallDirectory); $script:events.Add('configure-web') }
    }
    # Force first-install behavior without reading or changing machine config.
    $savedData=$env:ProgramData
    try {
        $env:ProgramData=Join-Path $fixture 'empty-program-data'
        Install-PBSGuiComponents $plan -NonInteractive
    } finally { $env:ProgramData=$savedData }
    foreach ($file in $expected) { Assert (Test-Path -LiteralPath (Join-Path $destination $file)) "$mode failed to copy $file." }
    Assert (@(Get-ChildItem $destination).Count -eq ($expected.Count+1)) "$mode copied an unselected interface."
    $events=& $module { $script:events.ToArray() }
    Assert ('pbsgui-engine.exe:service install' -in $events) "$mode did not install the shared engine."
    Assert (('webview-check' -in $events) -eq ($mode -in @('Desktop','All'))) "$mode has the wrong WebView prerequisite."
    Assert (-not ($events -match 'configure-web|pbsgui-web.exe:service start')) "$mode silently configured new web access."
    if ($mode -in @('Web','All')) { Assert ($events[($events.IndexOf('stop:pbsgui-engine')-1)] -eq 'stop:pbsgui-web') 'Web must stop before engine.' }
    $passed++
}
# Package errors must be caught without requiring elevation or stopping a service.
$module=New-TestModule
Expect-Failure { Get-PBSGuiInstallPlan $payload 'relative/path' Cli } 'absolute'
$headless=Join-Path $fixture 'headless'
New-Item -ItemType Directory -Path $headless | Out-Null
foreach ($name in @('pbsgui-engine.exe','Install-PBSGui.ps1','PBSGui.Installer.psm1','Manage-PBSGui.ps1','PBSGui.Maintenance.psm1')) { Copy-Item (Join-Path $payload $name) $headless }
Expect-Failure { Get-PBSGuiInstallPlan $headless (Join-Path $fixture 'missing') All } 'missing pbsgui.exe'
$passed++
# Upgrade failures must occur before any service stops or files are replaced.
foreach ($scenario in @('core','no-webview','foreign-service','dependent-web','desktop-running')) {
    $module=New-TestModule
    $plan=Get-PBSGuiInstallPlan $payload (Join-Path $fixture "blocked-$scenario") Desktop
    & $module {
        function script:Assert-PBSGuiAdministrator { }
        function script:Test-PBSGuiServerCore { return $false }
        function script:Test-PBSGuiWebView { return $true }
        function script:Assert-PBSGuiServiceLocation { param($Name,$Directory); return $null }
        function script:Get-Service { param($Name,$ErrorAction); return $null }
        function script:Get-Process { param($Name,$ErrorAction); return @() }
        function script:Stop-PBSGuiService { throw 'UNSAFE: service mutation before preflight.' }
    }
    switch ($scenario) {
        core { & $module { function script:Test-PBSGuiServerCore { return $true } }; $pattern='Desktop Experience' }
        no-webview { & $module { function script:Test-PBSGuiWebView { return $false } }; $pattern='WebView2' }
        foreign-service { & $module { function script:Assert-PBSGuiServiceLocation { throw 'different binary location' } }; $pattern='different binary' }
        dependent-web { & $module { function script:Get-Service { param($Name,$ErrorAction); [pscustomobject]@{Status='Running'} } }; $pattern='active web service' }
        desktop-running { & $module { param($path); $script:desktopPath=$path; function script:Get-Process { param($Name,$ErrorAction); [pscustomobject]@{Path=$script:desktopPath} } } (Join-Path $plan.InstallDirectory 'pbsgui.exe'); $pattern='tray icon' }
    }
    Expect-Failure { Install-PBSGuiComponents $plan -NonInteractive } $pattern
    Assert (-not (Test-Path $plan.InstallDirectory)) "$scenario created installation files before validation."
    $passed++
}
# Validate actual service path matching, including the legacy sidecar suffix.
$module=New-TestModule
& $module {
    param($directory)
    function script:Get-ItemProperty { param($LiteralPath,$Name,$ErrorAction); [pscustomobject]@{ImagePath=$script:servicePath} }
    function script:Get-CimInstance { throw 'UNSAFE: local installer used CIM/WinRM' }
    foreach ($file in @('pbsgui-engine.exe','pbsgui-engine-x86_64-pc-windows-msvc.exe')) {
        $script:servicePath='"'+(Join-Path $directory $file)+'" service run'
        Assert-PBSGuiServiceLocation 'pbsgui-engine' $directory | Out-Null
    }
    $script:servicePath='"'+(Join-Path $directory 'other/pbsgui-engine.exe')+'" service run'
    try { Assert-PBSGuiServiceLocation 'pbsgui-engine' $directory; throw 'Foreign location accepted.' } catch { if ($_.Exception.Message -notmatch 'different binary') { throw } }
} (Join-Path $fixture 'service paths')
$passed++
# Existing web settings and unrelated interfaces must survive an upgrade.
foreach ($enabled in @($true,$false)) {
    $module=New-TestModule
    $directory=Join-Path $fixture "web-upgrade-$enabled"
    $plan=Get-PBSGuiInstallPlan $payload $directory Web
    New-Item -ItemType Directory -Path $directory -Force | Out-Null
    Set-Content (Join-Path $directory 'pbsgui-cli.exe') 'previous-cli'
    $programData=Join-Path $fixture "settings-$enabled"
    New-Item -ItemType Directory -Path (Join-Path $programData 'pbsgui') -Force | Out-Null
    $configPath=Join-Path $programData 'pbsgui/web.json'
    $settings=@{enabled=$enabled;existing='preserve-me'} | ConvertTo-Json
    Set-Content $configPath $settings
    & $module {
        $script:events=[Collections.Generic.List[string]]::new()
        function script:Assert-PBSGuiAdministrator { }
        function script:Assert-PBSGuiServiceLocation { param($Name,$Directory); return $null }
        function script:Assert-PBSGuiDesktopClosed { }
        function script:Get-Service {
            param($Name,$ErrorAction)
            $service=[pscustomobject]@{Status='Running'}
            $service | Add-Member ScriptMethod WaitForStatus { param($state,$timeout) }
            return $service
        }
        function script:Stop-PBSGuiService { param($Name); $script:events.Add("stop:$Name") }
        function script:Invoke-PBSGuiBinary { param($Path,$Arguments); $script:events.Add(([IO.Path]::GetFileName($Path))+':'+($Arguments -join ' ')) }
    }
    $savedData=$env:ProgramData
    try { $env:ProgramData=$programData; Install-PBSGuiComponents $plan -NonInteractive } finally { $env:ProgramData=$savedData }
    $events=& $module { $script:events.ToArray() }
    Assert (($events -contains 'pbsgui-web.exe:service start') -eq $enabled) 'Web startup must respect enabled configuration.'
    Assert ($events[0] -eq 'pbsgui-config.exe:check-config') 'Validate saved web configuration before service interruption.'
    Assert ((Get-Content $configPath -Raw).Trim() -eq $settings.Trim()) 'Upgrade changed existing web settings.'
    Assert ((Get-Content (Join-Path $directory 'pbsgui-cli.exe') -Raw).Trim() -eq 'previous-cli') 'Upgrade replaced unselected CLI.'
    $passed++
}
# Exercise the real PATH and firewall helpers with machine APIs replaced.
$module=New-TestModule
$savedPath=$env:PATH
try {
    & $module {
        param($directory)
        $script:machinePath='C:\Windows;C:\Other'
        function script:Get-PBSGuiMachinePath { $script:machinePath }
        function script:Set-PBSGuiMachinePath { param($Value); $script:machinePath=$Value }
        function script:Send-PBSGuiEnvironmentChange { }
        if (-not (Add-PBSGuiPath $directory)) { throw 'PATH was not extended.' }
        if (Add-PBSGuiPath ($directory.ToUpperInvariant()+'/')) { throw 'Duplicate PATH entry was added.' }
        if ($script:machinePath -ne ('C:\Windows;C:\Other;'+$directory)) { throw 'Unrelated PATH entries were changed.' }
    } (Join-Path $fixture 'path with spaces')
} finally { $env:PATH=$savedPath }
$passed++
$firewallInstall=Join-Path $fixture 'firewall-install'
$firewallData=Join-Path $fixture 'firewall-data'
New-Item -ItemType Directory -Force -Path $firewallInstall,(Join-Path $firewallData 'pbsgui') | Out-Null
Set-Content (Join-Path $firewallData 'pbsgui/web.json') '{"enabled":true,"listen":"[::]:9443","public_url":"unused hint"}'
& $module {
    function script:Get-NetFirewallRule { param($Name,$PolicyStore,$ErrorAction); if ($PolicyStore -ne 'PersistentStore') { throw 'Wrong policy store' }; return @() }
    function script:New-NetFirewallRule {
        param($Name,$DisplayName,$Group,$PolicyStore,$Direction,$Action,$Protocol,$LocalPort,$Program,$Profile,$RemoteAddress,$ErrorAction)
        if ($Name -cne 'PBSGui-Web' -or $Group -cne 'PBSGui Installer Web Access' -or $PolicyStore -ne 'PersistentStore') { throw 'Missing installer firewall ownership.' }
        if ($LocalPort -ne 9443 -or $Protocol -ne 'TCP' -or $Direction -ne 'Inbound' -or $Action -ne 'Allow') { throw 'Incorrect firewall protocol/port.' }
        if (($Profile -join ',') -ne 'Domain,Private' -or ($RemoteAddress -join ',') -ne 'LocalSubnet') { throw 'Firewall scope was widened.' }
        $script:firewallCalls++
    }
    $script:firewallCalls=0
}
$savedData=$env:ProgramData
try {
    $env:ProgramData=$firewallData
    & $module { param($directory); Enable-PBSGuiFirewall $directory } $firewallInstall
    $options=Get-Content (Join-Path $firewallInstall 'install-options.json') -Raw | ConvertFrom-Json
    Assert $options.firewall_created 'Firewall ownership was not recorded for uninstall.'
    Set-Content (Join-Path $firewallData 'pbsgui/web.json') '{"enabled":false,"listen":"0.0.0.0:9443","public_url":""}'
    & $module { param($directory); Enable-PBSGuiFirewall $directory; if ($script:firewallCalls -ne 1) { throw 'Disabled web listener opened a port.' } } $firewallInstall
} finally { $env:ProgramData=$savedData }
$passed++
# Upgrade/uninstall must preserve a rule replaced by an administrator, even
# when an old creation flag exists. Never remove/recreate rules during upgrade.
Set-Content (Join-Path $firewallData 'pbsgui/web.json') '{"enabled":true,"listen":"0.0.0.0:9443"}'
foreach ($scenario in @('legacy-owned','marked-owned','foreign-group','foreign-program','unrecorded','duplicate')) {
    $module=New-TestModule
    & $module {
        param($directory,$scenario)
        $script:changed=New-Object 'Collections.Generic.List[string]'
        $script:ownedProgram=Join-Path $directory 'pbsgui-web.exe'
        $group=if ($scenario -eq 'marked-owned') { 'PBSGui Installer Web Access' } elseif ($scenario -eq 'foreign-group') { 'Other application' } else { '' }
        $script:rule=[pscustomobject]@{Name='PBSGui-Web';DisplayName='PBSGui web administration';Group=$group}
        if ($scenario -eq 'foreign-program') { $script:ownedProgram=Join-Path $directory 'other.exe' }
        $script:duplicate=$scenario -eq 'duplicate'
        function script:Get-NetFirewallRule {
            param($Name,$PolicyStore,$ErrorAction)
            if ($PolicyStore -ne 'PersistentStore' -or $Name -cne 'PBSGui-Web') { throw 'Broad firewall query' }
            $script:rule
            if ($script:duplicate) { $script:rule }
        }
        function script:Get-NetFirewallApplicationFilter { param([Parameter(ValueFromPipeline)]$InputObject); process { [pscustomobject]@{Program=$script:ownedProgram} } }
        function script:Set-NetFirewallRule {
            param([Parameter(ValueFromPipeline)]$InputObject,$Enabled,$Direction,$Action,$Protocol,$LocalPort,$Program,$Profile,$RemoteAddress)
            process { if ($InputObject -ne $script:rule) { throw 'Changed a different rule' }; $script:changed.Add('update') }
        }
        function script:Remove-NetFirewallRule { param([Parameter(ValueFromPipeline)]$InputObject); process { if ($InputObject -ne $script:rule) { throw 'Removed a different rule' }; $script:changed.Add('remove') } }
        function script:New-NetFirewallRule { throw 'Existing rule deleted/recreated' }
        function script:Assert-PBSGuiAdministrator { }
        function script:Assert-PBSGuiServiceLocation { return $null }
        function script:Stop-PBSGuiService { }
        function script:Get-PBSGuiMachinePath { '' }
        function script:Send-PBSGuiEnvironmentChange { }
    } $firewallInstall $scenario
    $created=$scenario -ne 'unrecorded'
    @{firewall_created=$created;open_firewall=$false;path_added=$false;firewall_remote_address='LocalSubnet'} | ConvertTo-Json | Set-Content (Join-Path $firewallInstall 'install-options.json')
    $savedData=$env:ProgramData
    try {
        $env:ProgramData=$firewallData
        if ($scenario -in @('legacy-owned','marked-owned')) { & $module { param($d); Enable-PBSGuiFirewall $d } $firewallInstall }
        else { Expect-Failure { & $module { param($d); Enable-PBSGuiFirewall $d } $firewallInstall } 'outside this installer|Multiple PBSGui-Web' }
        Uninstall-PBSGuiServices $firewallInstall
    } finally { $env:ProgramData=$savedData }
    $changes=& $module { $script:changed.ToArray() }
    if ($scenario -in @('legacy-owned','marked-owned')) { Assert (($changes -join ',') -eq 'update,remove') 'Owned rule update/removal failed.' }
    else { Assert ($changes.Count -eq 0) 'Foreign/ambiguous firewall rule was modified.' }
    $passed++
}
Remove-Module PBSGui.Installer
Write-Output "Passed $passed installer scenarios. No machine services or credentials were changed."
} finally { $env:ProgramData=$originalProgramData }
