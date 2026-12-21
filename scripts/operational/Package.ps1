# Native package tests only use temporary files, loopback ports and child processes.
function Invoke-OperationalHttp($Client, [string]$Method, [string]$Url, [string]$Body, [hashtable]$Headers = @{}) {
    $request = [Net.Http.HttpRequestMessage]::new([Net.Http.HttpMethod]::new($Method), $Url)
    $request.Version=$Client.DefaultRequestVersion; $request.VersionPolicy=$Client.DefaultVersionPolicy
    try {
        foreach ($name in $Headers.Keys) { [void]$request.Headers.TryAddWithoutValidation($name, [string]$Headers[$name]) }
        if ($Body) { $request.Content = [Net.Http.StringContent]::new($Body, [Text.Encoding]::UTF8, 'application/json') }
        $response = $Client.SendAsync($request).GetAwaiter().GetResult()
        try {
            $cookie = if ($response.Headers.Contains('Set-Cookie')) { [string]::Join(';', $response.Headers.GetValues('Set-Cookie')) } else {''}
            return [pscustomobject]@{ Status=[int]$response.StatusCode; Body=$response.Content.ReadAsStringAsync().GetAwaiter().GetResult(); Cookie=$cookie; Version=$response.Version.ToString() }
        } finally { $response.Dispose() }
    } finally { $request.Dispose() }
}

function Start-OperationalWeb([string]$Executable, [string]$Config) {
    $info = [Diagnostics.ProcessStartInfo]::new(); $info.FileName=$Executable
    $info.UseShellExecute=$false; $info.CreateNoWindow=$true
    $info.RedirectStandardOutput=$true; $info.RedirectStandardError=$true
    foreach ($argument in @('--config',$Config,'serve')) { $info.ArgumentList.Add($argument) }
    $process = [Diagnostics.Process]::new(); $process.StartInfo=$info
    [void]$process.Start()
    return [pscustomobject]@{ Process=$process; Stdout=$process.StandardOutput.ReadToEndAsync(); Stderr=$process.StandardError.ReadToEndAsync() }
}

function Stop-OperationalWeb($Web) {
    if ($Web) {
        try { if (-not $Web.Process.HasExited) { $Web.Process.Kill($true) }; $Web.Process.WaitForExit() }
        finally { $Web.Process.Dispose() }
    }
}

function Get-OperationalPort {
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    try { $listener.Start(); return $listener.LocalEndpoint.Port } finally { $listener.Stop() }
}

function Wait-OperationalWeb($Web, $Client, [string]$Url) {
    for ($attempt=0; $attempt -lt 100; $attempt++) {
        Assert-Operational (-not $Web.Process.HasExited) 'Native web host exited during startup.'
        try { if ((Invoke-OperationalHttp $Client GET "$Url/health/live" '').Status -eq 200) { return } } catch { }
        Start-Sleep -Milliseconds 100
    }
    throw 'Native web host did not become healthy within its startup deadline.'
}

function Test-OperationalPackage([string]$ArchivePath) {
    if ([IO.Path]::GetFileName($ArchivePath).StartsWith('pbsgui-service-')) { Test-OperationalServicePackage $ArchivePath; return }
    $engine=$null
    try {
    Assert-Operational $IsWindows 'Native Windows package checks must run on Windows.'
    Assert-Operational (Test-Path -LiteralPath $ArchivePath -PathType Leaf) 'Package archive is missing.'
    Assert-Operational (Test-Path -LiteralPath "$ArchivePath.sha256" -PathType Leaf) 'Package checksum file is missing.'
    $expected = ((Get-Content -LiteralPath "$ArchivePath.sha256" -Raw).Trim() -split '\s+')[0]
    Assert-Operational ((Get-FileHash -LiteralPath $ArchivePath -Algorithm SHA256).Hash -ieq $expected) 'Package checksum does not match.'
    $script:OperationalMetadata.package_sha256=$expected.ToLowerInvariant()
    $package = Join-Path $script:OperationalOutput 'package'
    Assert-Operational (-not (Test-Path -LiteralPath $package)) 'Package extraction directory already exists; use a fresh output directory.'
    $required = @('pbsgui-engine.exe','pbsgui-web.exe','pbsgui-config.exe','pbsgui-cli.exe','Install-ServerCore.ps1','Install-PBSGui.ps1','PBSGui.Installer.psm1','Manage-PBSGui.ps1','PBSGui.Maintenance.psm1','INSTALLATION.md','SECURITY-VALIDATION.md','SERVER-CORE.md','CLI.md','LICENSE','LOCAL-ACCOUNTS.md','SQL-CREDENTIALS.md','SERVICE.md','CONFIGURATION-BACKUP.md','UPDATES.md','New-PBSGuiSqlCredentialScript.ps1','sql-metadata/metadata-state.sql','sql-metadata/metadata-backup.sql','sql-metadata/metadata-topology.sql')
    $zip = [IO.Compression.ZipFile]::OpenRead($ArchivePath)
    try {
        $names = @($zip.Entries | ForEach-Object { $_.FullName.Replace('\','/') })
        foreach ($name in $required) { Assert-Operational ($name -cin $names) "Package is missing $name." }
        $allowed=$required+@('pbsgui.exe','sql-metadata/')
        Assert-Operational (@($names | Where-Object { $_ -notin $allowed }).Count -eq 0) 'Package contains unexpected files.'
        Assert-Operational (@($names | Select-Object -Unique).Count -eq $names.Count) 'Package contains duplicate entries.'
    } finally { $zip.Dispose() }
    [IO.Compression.ZipFile]::ExtractToDirectory($ArchivePath,$package)
    Import-Module (Join-Path $package 'PBSGui.Installer.psm1') -Force
    foreach ($selection in @('Web','Cli')) {
        $plan=Get-PBSGuiInstallPlan $package (Join-Path $script:OperationalOutput 'planned-install') $selection
        Assert-Operational ('pbsgui-engine.exe' -in $plan.Files) 'Install plan omitted shared engine.'
        Invoke-OperationalTool 'powershell.exe' @('-NoProfile','-ExecutionPolicy','Bypass','-File',(Join-Path $package 'Install-PBSGui.ps1'),'-Components',$selection,'-PlanOnly','-InstallDirectory',(Join-Path $script:OperationalOutput 'planned-install')) | Out-Null
    }
    if ('pbsgui.exe' -in $names) {
        foreach ($selection in @('Desktop','All')) {
            Get-PBSGuiInstallPlan $package (Join-Path $script:OperationalOutput 'planned-install') $selection | Out-Null
            Invoke-OperationalTool 'powershell.exe' @('-NoProfile','-ExecutionPolicy','Bypass','-File',(Join-Path $package 'Install-PBSGui.ps1'),'-Components',$selection,'-PlanOnly','-InstallDirectory',(Join-Path $script:OperationalOutput 'planned-install')) | Out-Null
        }
    }
    Remove-Module PBSGui.Installer
    foreach ($name in @('pbsgui-cli.exe','pbsgui-web.exe','pbsgui-config.exe')) { Invoke-OperationalTool (Join-Path $package $name) @('--version') | Out-Null }
    Invoke-OperationalTool (Join-Path $package 'pbsgui-engine.exe') @('version') | Out-Null
    $firewallCommand=Invoke-OperationalTool (Join-Path $package 'pbsgui-engine.exe') @('port-access','--port','8097','--show-command')
    Assert-Operational ($firewallCommand.Stdout.StartsWith('# Run in PowerShell as Administrator.')) 'Firewall command output is not a saveable PowerShell script.'
    Assert-Operational ($firewallCommand.Stdout.Contains('-LocalPort 8097')) 'Firewall helper did not retain the requested port.'
    $instanceDirectory=Join-Path $script:OperationalOutput 'instance'
    New-Item -ItemType Directory -Force -Path $instanceDirectory | Out-Null
    $configFile = Join-Path $instanceDirectory 'web.json'
    $configExe = Join-Path $package 'pbsgui-config.exe'
    $webExe = Join-Path $package 'pbsgui-web.exe'
    $initial = Invoke-OperationalTool $configExe @('--config',$configFile,'reset-key') -SensitiveOutput
    $key = [regex]::Match($initial.Stdout, '(?m)^[0-9a-f]{64}\r?$').Value.Trim()
    Assert-Operational ($key.Length -eq 64) 'Configuration console did not generate an access key.'
    $config = Get-Content -LiteralPath $configFile -Raw | ConvertFrom-Json
    Assert-Operational (-not (Get-Content -LiteralPath $configFile -Raw).Contains($key)) 'Configuration persisted the raw access key.'
    $config.engine_socket='pbsgui-native-package-'+[Guid]::NewGuid().ToString('N')
    $config | ConvertTo-Json | Set-Content -LiteralPath $configFile -Encoding utf8
    $passwordFile=Join-Path $script:OperationalOutput 'fixture-application-password.txt'
    $accessFile=Join-Path $script:OperationalOutput 'fixture-initial-key.txt'
    [IO.File]::WriteAllText($passwordFile,('Fixture!'+[Guid]::NewGuid().ToString('N')))
    [IO.File]::WriteAllText($accessFile,$key)
    $configAuth=@('--username','fixture-admin','--password-file',$passwordFile)
    $engineInfo=[Diagnostics.ProcessStartInfo]::new();$engineInfo.FileName=Join-Path $package 'pbsgui-engine.exe'
    $engineInfo.UseShellExecute=$false;$engineInfo.CreateNoWindow=$true;$engineInfo.RedirectStandardOutput=$true;$engineInfo.RedirectStandardError=$true
    foreach($arg in @('serve','--socket',$config.engine_socket,'--data-directory',$instanceDirectory)){$engineInfo.ArgumentList.Add($arg)}
    $process=[Diagnostics.Process]::new();$process.StartInfo=$engineInfo;[void]$process.Start()
    $engine=[pscustomobject]@{Process=$process;Stdout=$process.StandardOutput.ReadToEndAsync();Stderr=$process.StandardError.ReadToEndAsync()}
    $signedIn=$false
    for($attempt=0;$attempt -lt 50;$attempt++){
        if($process.HasExited){throw ('Isolated native engine failed: '+$engine.Stderr.GetAwaiter().GetResult())}
        $bootstrap=Invoke-OperationalTool (Join-Path $package 'pbsgui-cli.exe') (@('--socket',$config.engine_socket)+$configAuth+@('--access-key-file',$accessFile,'--json','status')) -AllowFailure -SensitiveOutput -TimeoutSeconds 10
        if($bootstrap.ExitCode -eq 0){$signedIn=$true;break}
        Start-Sleep -Milliseconds 100
    }
    Assert-Operational $signedIn 'Packaged CLI could not create/sign in the first administrator through the real engine.'
    $show = Invoke-OperationalTool $configExe (@('--config',$configFile)+$configAuth+@('show'))
    $deployment = [regex]::Match($show.Stdout, '(?m)^Deployment: (.+)\r?$').Groups[1].Value.Trim()
    Assert-Operational (-not [string]::IsNullOrWhiteSpace($deployment)) 'Configuration did not identify its deployment version.'
    Assert-Operational (-not $show.Stdout.Contains($key) -and -not $show.Stdout.Contains($config.access_key_hash)) 'Show command exposed access credentials.'
    $config.listen = "127.0.0.1:$(Get-OperationalPort)"
    $config.public_url = "http://$($config.listen)"
    # Keep the uniquely named isolated engine pipe for all native checks.
    $config | ConvertTo-Json | Set-Content -LiteralPath $configFile -Encoding utf8
    $listenerPort = ([Net.IPEndPoint]::Parse($config.listen)).Port
    $manualFirewall = "New-NetFirewallRule -DisplayName 'PBSGui web $listenerPort' -Direction Inbound -Protocol TCP -LocalPort $listenerPort -Action Allow"
    $configFirewall = Invoke-OperationalTool $configExe (@('--config',$configFile)+$configAuth+@('firewall','--show-command'))
    Assert-Operational ($configFirewall.Stdout.StartsWith('# Run in elevated PowerShell on ')) 'Configuration firewall output is not a runnable PowerShell script.'
    Assert-Operational ($configFirewall.Stdout.Contains($manualFirewall)) 'Configuration firewall command did not use the saved listener port.'
    $client = [Net.Http.HttpClient]::new([Net.Http.HttpClientHandler]::new())
    $client.Timeout = [TimeSpan]::FromSeconds(5)
    $web = $null
    try {
        $web = Start-OperationalWeb $webExe $configFile
        Wait-OperationalWeb $web $client $config.public_url
        $url = $config.public_url
        Assert-Operational ((Invoke-OperationalHttp $client GET "$url/api/info" '').Status -eq 401) 'Unauthenticated API access succeeded.'
        Assert-Operational ((Invoke-OperationalHttp $client GET "$url/api/settings" '').Status -eq 401) 'Unauthenticated web settings access succeeded.'
        Assert-Operational ((Invoke-OperationalHttp $client GET "$url/health/ready" '').Status -eq 200) 'Packaged engine did not report ready.'
        $keyOnly=Invoke-OperationalHttp $client POST "$url/api/session" (@{key=$key}|ConvertTo-Json -Compress) @{Origin=$url;'X-PBSGui-Client'='web'}
        Assert-Operational ($keyOnly.Status -eq 401 -and -not $keyOnly.Cookie) 'The initial key incorrectly granted access without username/password.'
        $headers = @{Origin=$url; 'X-PBSGui-Client'='web'}
        $login = Invoke-OperationalHttp $client POST "$url/api/session" (@{action='login';username='fixture-admin';password=[IO.File]::ReadAllText($passwordFile)}|ConvertTo-Json -Compress) $headers
        Assert-Operational ($login.Status -eq 200 -and $login.Cookie.Contains('HttpOnly') -and $login.Cookie.Contains('SameSite=Strict')) 'Sign-in or cookie protection failed.'
        $cookie = $login.Cookie.Split(';')[0]; $headers.Cookie=$cookie
        $settingsResponse=Invoke-OperationalHttp $client GET "$url/api/settings" '' $headers
        Assert-Operational ($settingsResponse.Status -eq 200) 'Packaged host is missing authenticated web settings.'
        $settings=$settingsResponse.Body | ConvertFrom-Json
        Assert-Operational ($settings.deployment_version -eq $deployment) 'Browser and console deployment identities differ.'
        Assert-Operational ($settings.firewall_command -eq $manualFirewall) 'Browser firewall command did not use the saved listener port.'
        Assert-Operational ($settings.can_restart -and $settings.active.listen -eq $config.listen -and -not $settings.active.enforce_tls) 'Packaged settings do not describe the active HTTP listener.'
        Assert-Operational (-not $settingsResponse.Body.Contains($key) -and -not $settingsResponse.Body.Contains($config.access_key_hash)) 'Web settings exposed administrator credentials.'
        Assert-Operational ((Invoke-OperationalHttp $client GET "$url/api/info" '' $headers).Status -eq 200) 'Authenticated API access failed.'
        $badOrigin = @{Origin='https://untrusted.invalid';'X-PBSGui-Client'='web';Cookie=$cookie}
        Assert-Operational ((Invoke-OperationalHttp $client POST "$url/api/request" '{"request":"ping"}' $badOrigin).Status -eq 200) 'Default listener rejected an authenticated alternate origin.'
        $noClient=@{Origin=$url;Cookie=$cookie}
        Assert-Operational ((Invoke-OperationalHttp $client POST "$url/api/request" '{"request":"ping"}' $noClient).Status -eq 403) 'Request without the application client header was accepted.'
        Invoke-OperationalTool $configExe (@('--config',$configFile)+$configAuth+@('test','--json')) | Out-Null
        Assert-Operational ((Invoke-OperationalHttp $client POST "$url/api/request" '{"request":"not-an-engine-command"}' $headers).Status -eq 422) 'Malformed engine command was accepted.'
        Assert-Operational ((Invoke-OperationalHttp $client DELETE "$url/api/session" '' $headers).Status -eq 204) 'Sign-out failed.'
        Assert-Operational ((Invoke-OperationalHttp $client GET "$url/api/info" '' $headers).Status -eq 401) 'Signed-out cookie remained usable.'
        $login = Invoke-OperationalHttp $client POST "$url/api/session" (@{action='login';username='fixture-admin';password=[IO.File]::ReadAllText($passwordFile)}|ConvertTo-Json -Compress) @{Origin=$url;'X-PBSGui-Client'='web'}
        $headers.Cookie=$login.Cookie.Split(';')[0]
        Stop-OperationalWeb $web; $web=$null
        $web=Start-OperationalWeb $webExe $configFile; Wait-OperationalWeb $web $client $url
        Assert-Operational ((Invoke-OperationalHttp $client GET "$url/api/info" '' $headers).Status -eq 401) 'Web restart retained a previous session.'
        'Native HTTP authentication, web settings/redaction, any-origin access, port diagnostics, client-header/schema rejection, logout and restart passed.'
    } finally { Stop-OperationalWeb $web; $client.Dispose() }

    # Trust only this generated fixture certificate in this client. No Windows
    # certificate store or global certificate-validation setting is changed.
    if (-not ('PBSGui.OperationalCertificate' -as [type])) {
        Add-Type -TypeDefinition @'
namespace PBSGui {
  public static class OperationalCertificate {
    public static System.Net.Http.HttpClient Client(string digest) {
      var handler = new System.Net.Http.HttpClientHandler { UseCookies = false, AllowAutoRedirect = false };
      handler.ServerCertificateCustomValidationCallback = (request, cert, chain, errors) =>
        cert != null && cert.GetCertHashString(System.Security.Cryptography.HashAlgorithmName.SHA256) == digest;
      return new System.Net.Http.HttpClient(handler) { Timeout = System.TimeSpan.FromSeconds(5) };
    }
  }
}
'@
    }
    $rsa=[Security.Cryptography.RSA]::Create(2048)
    $request=[Security.Cryptography.X509Certificates.CertificateRequest]::new('CN=127.0.0.1',$rsa,[Security.Cryptography.HashAlgorithmName]::SHA256,[Security.Cryptography.RSASignaturePadding]::Pkcs1)
    $san=[Security.Cryptography.X509Certificates.SubjectAlternativeNameBuilder]::new(); $san.AddIpAddress([Net.IPAddress]::Loopback); $request.CertificateExtensions.Add($san.Build())
    $cert=$request.CreateSelfSigned([DateTimeOffset]::UtcNow.AddMinutes(-1),[DateTimeOffset]::UtcNow.AddDays(1))
    $certFile=Join-Path $script:OperationalOutput 'fixture-cert.pem'; $keyFile=Join-Path $script:OperationalOutput 'fixture-key.pem'
    [IO.File]::WriteAllText($certFile,$cert.ExportCertificatePem()); [IO.File]::WriteAllText($keyFile,$rsa.ExportPkcs8PrivateKeyPem())
    $config.listen="127.0.0.1:$(Get-OperationalPort)"; $config.public_url="https://$($config.listen)"; $config.certificate=$certFile; $config.private_key=$keyFile
    $config.enforce_tls=$true
    $config | ConvertTo-Json | Set-Content -LiteralPath $configFile -Encoding utf8
    $client=[PBSGui.OperationalCertificate]::Client($cert.GetCertHashString([Security.Cryptography.HashAlgorithmName]::SHA256))
    $client.DefaultRequestVersion=[Version]'2.0'; $client.DefaultVersionPolicy=[Net.Http.HttpVersionPolicy]::RequestVersionExact
    $web=$null
    try {
        $web=Start-OperationalWeb $webExe $configFile; Wait-OperationalWeb $web $client $config.public_url
        $headers=@{Origin=$config.public_url;'X-PBSGui-Client'='web'}
        $login=Invoke-OperationalHttp $client POST "$($config.public_url)/api/session" (@{action='login';username='fixture-admin';password=[IO.File]::ReadAllText($passwordFile)}|ConvertTo-Json -Compress) $headers
        Assert-Operational ($login.Status -eq 200 -and $login.Version -eq '2.0' -and $login.Cookie.Contains('; Secure')) 'HTTPS / HTTP/2 sign-in or Secure cookie failed.'
        $headers.Cookie=$login.Cookie.Split(';')[0]
        $tlsSettings=Invoke-OperationalHttp $client GET "$($config.public_url)/api/settings" '' $headers
        Assert-Operational ($tlsSettings.Status -eq 200 -and ($tlsSettings.Body | ConvertFrom-Json).active.enforce_tls) 'Packaged settings did not report active HTTPS.'
        Assert-Operational ((Invoke-OperationalHttp $client GET "$($config.public_url)/api/info" '' $headers).Status -eq 200) 'HTTP/2 authenticated API request failed.'
        Invoke-OperationalTool $configExe (@('--config',$configFile)+$configAuth+@('test','--json')) | Out-Null
        'Native TLS, certificate pin, negotiated HTTP/2 and authenticated API access passed.'
    } finally {
        Stop-OperationalWeb $web; $client.Dispose(); $cert.Dispose(); $rsa.Dispose()
        Remove-Item -LiteralPath $keyFile,$certFile -ErrorAction SilentlyContinue
    }
    } finally {
        Stop-OperationalWeb $engine
        $fixtureRoot=[IO.Path]::GetFullPath($script:OperationalOutput).TrimEnd('\','/')+[IO.Path]::DirectorySeparatorChar
        foreach($name in @('fixture-application-password.txt','fixture-initial-key.txt')) {
            $secretPath=[IO.Path]::GetFullPath((Join-Path $fixtureRoot $name))
            if(-not $secretPath.StartsWith($fixtureRoot,[StringComparison]::OrdinalIgnoreCase)){throw 'Fixture cleanup escaped its root.'}
            if(Test-Path -LiteralPath $secretPath){Remove-Item -LiteralPath $secretPath -Force}
        }
    }
}

function Test-OperationalServicePackage([string]$ArchivePath) {
    Assert-Operational $IsWindows 'Native service package checks require Windows.'
    $expected=((Get-Content -LiteralPath ($ArchivePath+'.sha256') -Raw).Trim() -split '\s+')[0]
    Assert-Operational ((Get-FileHash -LiteralPath $ArchivePath -Algorithm SHA256).Hash -ieq $expected) 'Service archive checksum mismatch.'
    $required=@('pbsgui-engine.exe','Install-PBSGui.ps1','PBSGui.Installer.psm1','Manage-PBSGui.ps1','PBSGui.Maintenance.psm1','SERVICE.md','LICENSE')
    $zip=[IO.Compression.ZipFile]::OpenRead($ArchivePath)
    try {
        $names=@($zip.Entries | ForEach-Object FullName)
        Assert-Operational (-not (Compare-Object $required $names)) 'Service package includes missing/extra components.'
        Assert-Operational ($names.Count -eq $required.Count) 'Service package includes duplicate entries.'
    } finally {$zip.Dispose()}
    $package=Join-Path $script:OperationalOutput 'package'
    Assert-Operational (-not (Test-Path -LiteralPath $package)) 'Use a fresh package fixture directory.'
    [IO.Compression.ZipFile]::ExtractToDirectory($ArchivePath,$package)
    $engine=Join-Path $package 'pbsgui-engine.exe'
    Invoke-OperationalTool $engine @('version') | Out-Null
    Invoke-OperationalTool 'powershell.exe' @('-NoProfile','-ExecutionPolicy','Bypass','-File',(Join-Path $package 'Install-PBSGui.ps1'),'-Components','Service','-PlanOnly','-InstallDirectory',(Join-Path $script:OperationalOutput 'planned-service')) | Out-Null
    $instance=Join-Path $script:OperationalOutput 'isolated-service'
    $staging=Join-Path $script:OperationalOutput 'approved-staging'
    Invoke-OperationalTool $engine @('service-setup','--data-directory',$instance,'--staging-directory',$staging) | Out-Null
    Assert-Operational (-not (Test-Path -LiteralPath (Join-Path $instance 'managed-service.json'))) 'Preflight saved the service role.'
    Invoke-OperationalTool $engine @('service-setup','--data-directory',$instance,'--staging-directory',$staging,'--apply') | Out-Null
    $role=Get-Content -LiteralPath (Join-Path $instance 'managed-service.json') -Raw | ConvertFrom-Json
    Assert-Operational ($role.staging_root -eq $staging) 'Service did not retain its locally approved root.'
    $info=[Diagnostics.ProcessStartInfo]::new();$info.FileName=$engine;$info.UseShellExecute=$false;$info.CreateNoWindow=$true
    $info.RedirectStandardOutput=$true;$info.RedirectStandardError=$true
    foreach($arg in @('serve-service','--data-directory',$instance)){$info.ArgumentList.Add($arg)}
    $child=[Diagnostics.Process]::new();$child.StartInfo=$info
    try {
        [void]$child.Start();$stdout=$child.StandardOutput.ReadToEndAsync();$stderr=$child.StandardError.ReadToEndAsync()
        Assert-Operational (-not $child.WaitForExit(2000)) 'Unenrolled service did not remain available for setup.'
        Assert-Operational (-not (Test-Path -LiteralPath $staging)) 'Unconfigured service changed an unapproved staging folder.'
        Assert-Operational (-not (Test-Path -LiteralPath (Join-Path $instance 'users.json'))) 'Service-only role created local application users.'
        $child.Kill($true);$child.WaitForExit()
        $logs=$stdout.GetAwaiter().GetResult()+$stderr.GetAwaiter().GetResult()
        Assert-Operational ($logs -notmatch 'engine serving IPC') 'Service-only role started a local application interface.'
    } finally {if(-not $child.HasExited){$child.Kill($true);$child.WaitForExit()};$child.Dispose()}
    $script:OperationalMetadata.package_sha256=$expected.ToLowerInvariant()
}
