#requires -Version 7.0
[CmdletBinding()]
param(
    [ValidateSet('Offline','Package','LiveReadOnly','LiveFiles','LiveSql','LivePbs')]
    [string]$Profile = 'Offline',
    [string]$OutputDirectory,
    [string]$PackagePath,
    [string]$BinaryDirectory,
    [string]$PbsServerId,
    [string]$ExpectedRepository,
    [string]$SqlConnectionId,
    [string]$ExpectedSqlServer,
    [string]$WebUrl,
    [string]$WebAccessKeyFile
)
$ErrorActionPreference = 'Stop'
$script:OperationalRepo = Split-Path $PSScriptRoot -Parent
if (-not $OutputDirectory) { $OutputDirectory = Join-Path $script:OperationalRepo ("artifacts/operational/" + [DateTimeOffset]::UtcNow.ToString('yyyyMMdd-HHmmss') + '-' + [Guid]::NewGuid().ToString('N').Substring(0,8)) }
$script:OperationalOutput = [IO.Path]::GetFullPath($OutputDirectory)
New-Item -ItemType Directory -Force -Path $script:OperationalOutput | Out-Null
. "$PSScriptRoot/operational/Common.ps1"
$script:OperationalMetadata=@{ platform=[Runtime.InteropServices.RuntimeInformation]::OSDescription; source_commit='unknown'; working_tree_dirty=$null }
if (Get-Command git -ErrorAction SilentlyContinue) {
    $revision=Invoke-OperationalTool 'git' @('rev-parse','HEAD') -AllowFailure -TimeoutSeconds 10
    if ($revision.ExitCode -eq 0) {
        $script:OperationalMetadata.source_commit=$revision.Stdout.Trim()
        $tree=Invoke-OperationalTool 'git' @('status','--porcelain') -AllowFailure -TimeoutSeconds 10
        $script:OperationalMetadata.working_tree_dirty=-not [string]::IsNullOrWhiteSpace($tree.Stdout)
    }
}
$cliName = if ($IsWindows) {'pbsgui-cli.exe'} else {'pbsgui-cli'}
if (-not $BinaryDirectory) { $BinaryDirectory = Join-Path $script:OperationalRepo 'target/debug' }
$cli = Join-Path ([IO.Path]::GetFullPath($BinaryDirectory)) $cliName

if ($Profile -eq 'Offline' -or $Profile -eq 'LivePbs') {
    $cargo = (Get-Command cargo -ErrorAction SilentlyContinue).Source
    if (-not $cargo) {
        $cargoBase = if ($IsWindows) { $env:USERPROFILE } else { $env:HOME }
        $cargo = Join-Path $cargoBase $(if ($IsWindows) {'.cargo/bin/cargo.exe'} else {'.cargo/bin/cargo'})
    }
}

switch ($Profile) {
    'Offline' {
        Invoke-OperationalCheck 'OFF-01' 'Rust formatting' { Invoke-OperationalTool $cargo @('fmt','--all','--','--check') | Out-Null }
        Invoke-OperationalCheck 'OFF-02' 'PBS protocol, encryption and chunk formats' { Invoke-OperationalTool $cargo @('test','--locked','-p','pbs-client') | Out-Null }
        Invoke-OperationalCheck 'OFF-03' 'Engine scenarios and legacy regressions' { Invoke-OperationalTool $cargo @('test','--locked','-p','pbsgui-engine','--bin','pbsgui-engine') | Out-Null }
        Invoke-OperationalCheck 'OFF-04' 'Core, web and CLI regression suites' { Invoke-OperationalTool $cargo @('test','--locked','-p','pbsgui-core','-p','pbsgui-web','-p','pbsgui-cli') | Out-Null }
        Invoke-OperationalCheck 'OFF-05' 'Browser adapter regression suite' {
            $node = (Get-Command node -ErrorAction Stop).Source
            $browserTests=@(Get-ChildItem -LiteralPath (Join-Path $script:OperationalRepo 'ui/tests') -Filter '*.test.cjs' | ForEach-Object FullName)
            Invoke-OperationalTool $node (@('--test')+$browserTests) | Out-Null
        }
        Invoke-OperationalCheck 'OFF-06' 'Build CLI used by interoperability checks' { Invoke-OperationalTool $cargo @('build','--locked','-p','pbsgui-cli') | Out-Null }
        Invoke-OperationalCheck 'OFF-07' 'Real engine, HTTP host and CLI interoperability' {
            Assert-Operational (Test-Path -LiteralPath $cli -PathType Leaf) 'CLI binary is missing; build stage must pass.'
            $interop=Invoke-OperationalTool $cargo @('test','--locked','-p','pbsgui-engine','--bin','pbsgui-engine','operational::interfaces','--','--ignored') -Environment @{PBSGUI_CLI_BINARY=$cli}
            Assert-Operational ($interop.Stdout -match 'test result: ok\. [1-9][0-9]* passed') 'Interoperability selection executed no tests.'
        }
        $canTestPipes = -not $IsWindows
        if ($IsWindows) { $canTestPipes = ([Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) }
        if ($canTestPipes) { Invoke-OperationalCheck 'OFF-08' 'Production IPC listener round trips' { Invoke-OperationalTool $cargo @('test','--locked','-p','pbsgui-ipc') | Out-Null } }
        else { Add-OperationalSkip 'OFF-08' 'Production IPC listener round trips' 'Production Windows pipes require elevation. The randomly named interoperability pipes use only the test user ACL.' }
        Invoke-OperationalCheck 'OFF-09' 'Runner failure reporting and live-target preflight' {
            . "$PSScriptRoot/operational/Runner.ps1"
            Test-OperationalRunnerFailure
        }
        Invoke-OperationalCheck 'OFF-10' 'Installer component selection and upgrade preflight' {
            Invoke-OperationalTool ([Environment]::ProcessPath) @('-NoProfile','-File',(Join-Path $PSScriptRoot 'Test-InstallerNames.ps1')) | Out-Null
            Invoke-OperationalTool ([Environment]::ProcessPath) @('-NoProfile','-File',(Join-Path $PSScriptRoot 'Test-Installer.ps1')) | Out-Null
            Invoke-OperationalTool ([Environment]::ProcessPath) @('-NoProfile','-File',(Join-Path $PSScriptRoot 'Test-Maintenance.ps1')) | Out-Null
        }
        Invoke-OperationalCheck 'OFF-13' 'Offline restricted SQL credential script generation' {
            Invoke-OperationalTool ([Environment]::ProcessPath) @('-NoProfile','-File',(Join-Path $PSScriptRoot 'Test-SqlCredentials.ps1')) | Out-Null
        }
        if ($IsWindows) {
            Invoke-OperationalCheck 'OFF-15' 'Updater staging, component preservation and archive safety' {
                Invoke-OperationalTool ([Environment]::ProcessPath) @('-NoProfile','-File',(Join-Path $PSScriptRoot 'Test-Updates.ps1')) | Out-Null
            }
        }
        if ($IsWindows -and $canTestPipes) {
            Invoke-OperationalCheck 'OFF-11' 'Configuration ownership, ACLs and reparse rejection' {
                $security=Invoke-OperationalTool $cargo @('test','--locked','-p','pbsgui-core','security_hardening','--','--ignored')
                Assert-Operational ($security.Stdout -match 'test result: ok\. [1-9][0-9]* passed') 'Windows ACL selection executed no tests.'
            }
        } else { Add-OperationalSkip 'OFF-11' 'Configuration ownership, ACLs and reparse rejection' 'Requires an elevated Windows process; only isolated fixture paths are changed.' }
        if ($IsWindows -and $canTestPipes) {
            Invoke-OperationalCheck 'OFF-12' 'Native Windows Firewall create, re-enable and ownership guard' {
                $firewall=Invoke-OperationalTool $cargo @('test','--locked','-p','pbsgui-engine','--bin','pbsgui-engine','firewall_native','--','--ignored')
                Assert-Operational ($firewall.Stdout -match 'test result: ok\. [1-9][0-9]* passed') 'Windows Firewall selection executed no tests.'
            }
        } else { Add-OperationalSkip 'OFF-12' 'Native Windows Firewall create, re-enable and ownership guard' 'Requires elevated disposable Windows; only a UUID-named fixture rule is changed and removed.' }
        if ($IsWindows -and $canTestPipes) {
            Invoke-OperationalCheck 'OFF-14' 'Managed SQL service staging ownership and native ACL safety' {
                $staging=Invoke-OperationalTool $cargo @('test','--locked','-p','pbsgui-engine','--bin','pbsgui-engine','managed_service_native_acl','--','--ignored')
                Assert-Operational ($staging.Stdout -match 'test result: ok\. [1-9][0-9]* passed') 'Managed service ACL selection executed no tests.'
            }
        } else { Add-OperationalSkip 'OFF-14' 'Managed SQL service staging ownership and native ACL safety' 'Requires elevated disposable Windows; only a newly created private fixture directory is changed.' }
        Add-OperationalSkip 'LIVE' 'Live PBS / SQL / Windows services' 'Choose an explicit live profile and disposable test targets; offline success does not qualify production recovery.'
    }
    'Package' {
        Invoke-OperationalCheck 'PKG-01' 'Portable archive and native host lifecycle' {
            Assert-Operational (-not [string]::IsNullOrWhiteSpace($PackagePath)) '-PackagePath is required.'
            . "$PSScriptRoot/operational/Package.ps1"
            Test-OperationalPackage ([IO.Path]::GetFullPath($PackagePath))
        }
    }
    'LiveReadOnly' {
        Invoke-OperationalCheck 'READ-01' 'Installed engine connectivity' { Invoke-OperationalTool $cli @('--json','status') -TimeoutSeconds 60 | Out-Null }
        Invoke-OperationalCheck 'READ-02' 'Installed job/connection inventories' {
            foreach ($group in @('jobs','pbs','sql')) { Invoke-OperationalTool $cli @('--json',$group,'list') -TimeoutSeconds 60 | Out-Null }
        }
        if ($PbsServerId) { Invoke-OperationalCheck 'READ-03' 'Saved PBS connection readiness' { Invoke-OperationalTool $cli @('--json','pbs','test',$PbsServerId) -TimeoutSeconds 120 | Out-Null } }
        else { Add-OperationalSkip 'READ-03' 'Saved PBS connection readiness' 'No -PbsServerId selected.' }
        if ($SqlConnectionId) { Invoke-OperationalCheck 'READ-04' 'SQL probe and readiness' {
            Invoke-OperationalTool $cli @('--json','sql','probe',$SqlConnectionId) -TimeoutSeconds 120 | Out-Null
            $readiness=(Invoke-OperationalTool $cli @('--json','sql','check',$SqlConnectionId) -TimeoutSeconds 120).Stdout | ConvertFrom-Json
            Assert-Operational (@($readiness.checks).Count -gt 0) 'SQL readiness returned no checks.'
            Assert-Operational (@($readiness.checks | Where-Object status -eq fail).Count -eq 0) 'SQL readiness returned failing checks.'
        } }
        else { Add-OperationalSkip 'READ-04' 'SQL probe and readiness' 'No -SqlConnectionId selected.' }
        if ($IsWindows -and (Get-Service 'pbsgui-engine' -ErrorAction SilentlyContinue)) {
            Invoke-OperationalCheck 'READ-05' 'Installed Windows engine service status' { Invoke-OperationalTool $cli @('engine-service','status') -TimeoutSeconds 45 | Out-Null }
        } else { Add-OperationalSkip 'READ-05' 'Installed Windows engine service status' 'No Windows engine service is installed on this host.' }
        if ($WebUrl) {
            Invoke-OperationalCheck 'READ-06' 'Deployed web host readiness and authenticated API' {
                Assert-Operational (-not [string]::IsNullOrWhiteSpace($WebAccessKeyFile)) '-WebAccessKeyFile is required with -WebUrl.'
                $uri=[Uri]$WebUrl
                Assert-Operational ($uri.Scheme -in 'http','https') 'Deployed web checks require an HTTP or HTTPS URL.'
                $url=$WebUrl.TrimEnd('/')
                . "$PSScriptRoot/operational/Package.ps1"
                $client=[Net.Http.HttpClient]::new(); $client.Timeout=[TimeSpan]::FromSeconds(10)
                $headers=@{Origin=$url;'X-PBSGui-Client'='web'}
                try {
                    Assert-Operational ((Invoke-OperationalHttp $client GET "$url/health/ready" '').Status -eq 200) 'Deployed web host cannot reach its engine.'
                    $key=(Get-Content -LiteralPath $WebAccessKeyFile -Raw).Trim().TrimStart([char]0xfeff)
                    $login=Invoke-OperationalHttp $client POST "$url/api/session" (@{key=$key}|ConvertTo-Json -Compress) $headers
                    Assert-Operational ($login.Status -eq 200) 'Deployed web authentication failed.'
                    $headers.Cookie=$login.Cookie.Split(';')[0]
                    Assert-Operational ((Invoke-OperationalHttp $client GET "$url/api/info" '' $headers).Status -eq 200) 'Deployed authenticated API failed.'
                } finally {
                    if ($headers.Cookie) { Invoke-OperationalHttp $client DELETE "$url/api/session" '' $headers | Out-Null }
                    $client.Dispose()
                }
            }
        } else { Add-OperationalSkip 'READ-06' 'Deployed web host readiness and authenticated API' 'No -WebUrl selected.' }
    }
    'LivePbs' {
        Invoke-OperationalCheck 'PBS-01' 'Live PBS fixed, deduplicated and encrypted byte round trips' {
            foreach ($name in @('PBS_REPOSITORY','PBS_PASSWORD','PBS_FINGERPRINT')) { Assert-Operational (-not [string]::IsNullOrWhiteSpace([Environment]::GetEnvironmentVariable($name))) "Required environment variable $name is missing." }
            Assert-Operational (-not [string]::IsNullOrWhiteSpace($ExpectedRepository)) '-ExpectedRepository must identify the disposable PBS test target.'
            Assert-Operational ($env:PBS_REPOSITORY -ceq $ExpectedRepository) 'PBS repository does not match the explicitly selected test target.'
            $live=Invoke-OperationalTool $cargo @('test','--locked','-p','pbs-client','--test','live_roundtrip','--','--ignored','--nocapture')
            Assert-Operational ($live.Stdout -match 'test result: ok\. [1-9][0-9]* passed') 'Live PBS selection executed no tests.'
        }
    }
    { $_ -in @('LiveFiles','LiveSql') } {
        Invoke-OperationalCheck 'RECOVERY-01' 'Live backup and verified restore into disposable destinations' {
            Assert-Operational (-not [string]::IsNullOrWhiteSpace($PbsServerId)) '-PbsServerId is required.'
            Assert-Operational (-not [string]::IsNullOrWhiteSpace($ExpectedRepository)) '-ExpectedRepository is required.'
            . "$PSScriptRoot/operational/Recovery.ps1"
            Test-OperationalRecovery -Mode $Profile -Cli $cli -PbsServerId $PbsServerId -ExpectedRepository $ExpectedRepository -SqlConnectionId $SqlConnectionId -ExpectedSqlServer $ExpectedSqlServer
        }
    }
}
$failures = Write-OperationalReport $Profile
if ($failures) { exit 1 }
# Expected negative native checks must not leak their exit code to a caller
# invoking this script repeatedly (such as the CI package loop).
$global:LASTEXITCODE = 0
