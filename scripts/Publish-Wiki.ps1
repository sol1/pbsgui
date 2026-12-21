#requires -Version 7.0
[CmdletBinding()]
param(
    [string]$Repository = 'Cormier-Solutions-LLC/pbsgui',
    [string]$Branch = 'codex/development',
    [string]$WikiDirectory,
    [switch]$GenerateOnly
)
$ErrorActionPreference='Stop'
if ($Repository -notmatch '^[a-zA-Z0-9_.-]+/[a-zA-Z0-9_.-]+$') { throw 'Repository must be owner/name.' }
$repoRoot=Split-Path $PSScriptRoot -Parent
if (-not $WikiDirectory) { $WikiDirectory=Join-Path ([IO.Path]::GetTempPath()) ('pbsgui-wiki-' + [Guid]::NewGuid().ToString('N')) }
$WikiDirectory=[IO.Path]::GetFullPath($WikiDirectory)
$remote="https://github.com/$Repository.wiki.git"
$wikiBase="https://github.com/$Repository/wiki"
$repoBase="https://github.com/$Repository"
if (-not $GenerateOnly) {
    if (-not (Test-Path -LiteralPath (Join-Path $WikiDirectory '.git'))) {
        & git clone $remote $WikiDirectory
        if ($LASTEXITCODE -ne 0) { throw 'Wiki clone failed. If the wiki is new, create its Home page once in a signed-in GitHub browser, then rerun this command.' }
    }
    $actualRemote=& git -C $WikiDirectory remote get-url origin
    if ($LASTEXITCODE -ne 0 -or $actualRemote.TrimEnd('/') -ne $remote) { throw 'Wiki checkout origin does not match the selected fork.' }
    $pending=& git -C $WikiDirectory status --porcelain
    if ($LASTEXITCODE -ne 0) { throw 'Could not inspect the wiki checkout.' }
    if ($pending) { throw 'Wiki checkout has pending changes. Preserve them before running the publisher.' }
    & git -C $WikiDirectory pull --ff-only
    if ($LASTEXITCODE -ne 0) { throw 'Could not update the wiki checkout without conflicts.' }
} else { New-Item -ItemType Directory -Force -Path $WikiDirectory | Out-Null }

$mapping=@{ 'PROXMOX-AUTH.md'='Proxmox-Authentication'; 'SERVICE.md'='Backup-Services'; 'LOCAL-ACCOUNTS.md'='Local-Accounts'; 'SQL-CREDENTIALS.md'='SQL-Credentials'; 'SECURITY-VALIDATION.md'='Security-Validation'; 'INSTALLATION.md'='Installation-Choices'; 'SERVER-CORE.md'='Windows-Server-Core'; 'CLI.md'='CLI-Reference'; 'OPERATIONAL-TESTS.md'='Operational-Testing'; 'TESTING.md'='Manual-Integration-Checklist' }
$banner="> Applies to [$Branch]($repoBase/tree/$Branch). Check the [published releases]($repoBase/releases) for packaged versions and their validation status.`n`n"
foreach ($source in Get-ChildItem -LiteralPath (Join-Path $repoRoot 'docs/wiki') -Filter '*.md') {
    $content=[IO.File]::ReadAllText($source.FullName).Replace('{{wiki}}',$wikiBase).Replace('{{repo}}',$repoBase).Replace('{{branch}}',$Branch)
    [IO.File]::WriteAllText((Join-Path $WikiDirectory $source.Name),$content)
}
foreach ($name in $mapping.Keys) {
    $content=[IO.File]::ReadAllText((Join-Path $repoRoot "docs/$name"))
    $content=[regex]::Replace($content,'\]\(([^)]+\.md)(#[^)]*)?\)',{
        param($match)
        $path=$match.Groups[1].Value
        if ($path -match '^https?://') { return $match.Value }
        $file=[IO.Path]::GetFileName($path)
        $anchor=$match.Groups[2].Value
        if ($mapping.ContainsKey($file)) { return "]($wikiBase/$($mapping[$file])$anchor)" }
        return "]($repoBase/blob/$Branch/docs/$path$anchor)"
    })
    $content=$banner + $content + "`n`n---`n[Maintained source guide]($repoBase/blob/$Branch/docs/$name) · [Wiki home]($wikiBase)`n"
    [IO.File]::WriteAllText((Join-Path $WikiDirectory "$($mapping[$name]).md"),$content)
}
Write-Host "Generated wiki pages in $WikiDirectory"
if ($GenerateOnly) { return }
& git -C $WikiDirectory add -- '*.md'
if ($LASTEXITCODE -ne 0) { throw 'Could not stage wiki pages.' }
& git -C $WikiDirectory diff --cached --quiet
if ($LASTEXITCODE -eq 0) { Write-Host 'Wiki is already current.'; return }
if ($LASTEXITCODE -ne 1) { throw 'Could not inspect staged wiki changes.' }
$message=Join-Path $WikiDirectory '.git/pbsgui-wiki-message.txt'
[IO.File]::WriteAllText($message,"Document Server Core setup, web configuration, CLI and operational validation`n`n- Add setup, configuration, backup/restore and troubleshooting guides`n- Publish full CLI reference and operational test catalog with navigation`n")
& git -C $WikiDirectory commit -F $message
if ($LASTEXITCODE -ne 0) { throw 'Wiki commit failed.' }
& git -C $WikiDirectory push origin HEAD
if ($LASTEXITCODE -ne 0) { throw 'Wiki push failed; the prepared commit remains in the wiki checkout.' }
Write-Host "Published $wikiBase"
