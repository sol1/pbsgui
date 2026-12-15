# Explicit live profiles only. Generated resources use unique names and Manual
# schedules. Backups, databases and fixture directories are retained for review.
function Invoke-RecoveryCli([string]$Cli, [string[]]$Arguments) {
    $result=Invoke-OperationalTool $Cli (@('--json','--timeout','600') + $Arguments) -TimeoutSeconds 660
    $replies=@($result.Stdout -split '\r?\n' | Where-Object { $_.Trim() } | ForEach-Object { $_ | ConvertFrom-Json })
    Assert-Operational ($replies.Count -gt 0) 'CLI returned no operation result.'
    return $replies[-1]
}

function Test-OperationalRecovery {
    param([string]$Mode,[string]$Cli,[string]$PbsServerId,[string]$ExpectedRepository,[string]$SqlConnectionId,[string]$ExpectedSqlServer)
    Assert-Operational $IsWindows 'Live engine backup/restore scenarios require Windows.'
    if ($Mode -eq 'LiveSql') { Assert-Operational (-not [string]::IsNullOrWhiteSpace($SqlConnectionId) -and -not [string]::IsNullOrWhiteSpace($ExpectedSqlServer)) 'LiveSql requires -SqlConnectionId and -ExpectedSqlServer.' }
    $pbs=Invoke-RecoveryCli $Cli @('pbs','get',$PbsServerId)
    Assert-Operational ($pbs.repository -ceq $ExpectedRepository) 'Saved PBS connection does not match the explicitly selected disposable repository.'
    Invoke-RecoveryCli $Cli @('pbs','test',$PbsServerId) | Out-Null
    $runId='pbsgui-ops-' + [Guid]::NewGuid().ToString('N')
    $database=$null; $target=$null
    $workspace=Join-Path $script:OperationalOutput $runId
    New-Item -ItemType Directory -Path $workspace | Out-Null
    $job=@{id=$runId;name=$runId;schedule=@{kind='manual'};compress=$true;encrypted=$false;destination=@{type='pbs';server_id=$PbsServerId;backup_id=$runId}}
    if ($Mode -eq 'LiveFiles') {
        $source=Join-Path $workspace 'source'; New-Item -ItemType Directory -Path $source | Out-Null
        [IO.File]::WriteAllBytes((Join-Path $source 'empty.txt'),[byte[]]@())
        [IO.File]::WriteAllText((Join-Path $source 'ünicode.txt'),'Exact UTF-8 recovery fixture: café')
        $payload=[byte[]]::new(1048583); for ($i=0;$i -lt $payload.Length;$i++) { $payload[$i]=$i % 251 }
        [IO.File]::WriteAllBytes((Join-Path $source 'payload.bin'),$payload)
        [IO.File]::WriteAllText((Join-Path $source 'skip.tmp'),'must be excluded')
        $job.source=@{type='files';sources=@($source);excludes=@('*.tmp');change_detection=$true}
    } else {
        Assert-Operational (-not [string]::IsNullOrWhiteSpace($SqlConnectionId) -and -not [string]::IsNullOrWhiteSpace($ExpectedSqlServer)) 'LiveSql requires -SqlConnectionId and -ExpectedSqlServer.'
        $connection=Invoke-RecoveryCli $Cli @('sql','get',$SqlConnectionId)
        Assert-Operational ($connection.server -ceq $ExpectedSqlServer) 'Saved SQL connection does not match the explicitly selected disposable SQL server.'
        $checks=Invoke-RecoveryCli $Cli @('sql','check',$SqlConnectionId)
        Assert-Operational (@($checks.checks | Where-Object status -eq fail).Count -eq 0) 'SQL readiness checks failed.'
        $sqlcmd=(Get-Command sqlcmd -ErrorAction Stop).Source
        $server=$connection.server; if ($connection.port) { $server="$server,$($connection.port)" }
        $database='pbsgui_ops_' + [Guid]::NewGuid().ToString('N')
        $target=$database + '_restored'
        @{job_id=$runId;source_database=$database;restored_database=$target;workspace=$workspace;note='Test resources are retained, including after failure.'} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $script:OperationalOutput 'live-resources.json') -Encoding utf8
        # sqlcmd uses the operator's integrated identity; the engine uses its
        # saved connection. Neither password is put on a process command line.
        $query="SET NOCOUNT ON; IF DB_ID('$database') IS NOT NULL OR DB_ID('$target') IS NOT NULL THROW 50001, 'Test database name already exists', 1; CREATE DATABASE [$database];"
        Invoke-OperationalTool $sqlcmd @('-S',$server,'-E','-b','-h','-1','-w','4096','-Q',$query) | Out-Null
        $seed='SET NOCOUNT ON; CREATE TABLE dbo.pbsgui_ops_probe(id int PRIMARY KEY, marker nvarchar(40) NOT NULL); INSERT dbo.pbsgui_ops_probe VALUES(1,N''before-full''),(2,N''second-marker''),(3,N''third-marker'');'
        Invoke-OperationalTool $sqlcmd @('-S',$server,'-d',$database,'-E','-b','-h','-1','-w','4096','-Q',$seed) | Out-Null
        $query='SET NOCOUNT ON; SELECT id,marker FROM dbo.pbsgui_ops_probe ORDER BY id FOR JSON PATH;'
        $before=(Invoke-OperationalTool $sqlcmd @('-S',$server,'-d',$database,'-E','-b','-h','-1','-w','4096','-Q',$query)).Stdout.Trim()
        Assert-Operational (($before | ConvertFrom-Json).Count -eq 3) 'SQL seed rows were not established.'
        $job.source=@{type='sql';connection_id=$SqlConnectionId;databases=@($database);protection=@{plan='daily_restore_points';schedule=@{kind='manual'}}}
    }
    $jobFile=Join-Path $workspace 'job.json'; $job | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $jobFile -Encoding utf8
    $resources=[ordered]@{job_id=$runId;pbs_server_id=$PbsServerId;workspace=$workspace;source_database=$database;restored_database=$target;note='Generated resources and PBS snapshots are retained. No automatic remote deletion.'}
    $resources | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $script:OperationalOutput 'live-resources.json') -Encoding utf8
    Invoke-RecoveryCli $Cli @('jobs','save','--file',$jobFile) | Out-Null
    $run=Invoke-RecoveryCli $Cli @('jobs','run',$runId)
    Assert-Operational ($run.reply -eq 'finished' -and $run.success) 'Backup did not finish successfully.'
    $snapshotArguments=@('snapshots','list',$runId); if ($Mode -eq 'LiveSql') { $snapshotArguments+=@('--database',$database) }
    $snapshots=Invoke-RecoveryCli $Cli $snapshotArguments
    $snapshot=@($snapshots.snapshots | Sort-Object backup_time -Descending)[0]
    Assert-Operational ($null -ne $snapshot -and $snapshot.backup_time -gt 0) 'Completed backup has no browsable snapshot.'
    $timestamp=[string]$snapshot.backup_time
    if ($Mode -eq 'LiveFiles') {
        $restored=Join-Path $workspace 'restored'
        Invoke-RecoveryCli $Cli @('--yes','restore','files',$runId,'--backup-time',$timestamp,'--destination',$restored) | Out-Null
        $files=@('empty.txt','ünicode.txt','payload.bin')
        foreach ($name in $files) {
            $destination=Join-Path $restored "source/$name"
            Assert-Operational (Test-Path -LiteralPath $destination -PathType Leaf) "Restored file missing: $name"
            Assert-Operational ((Get-FileHash -LiteralPath (Join-Path $source $name)).Hash -eq (Get-FileHash -LiteralPath $destination).Hash) "Restored hash mismatch: $name"
        }
        Assert-Operational (@(Get-ChildItem -LiteralPath $restored -File -Recurse).Count -eq 3) 'Full restore contains unexpected files or failed to exclude skip.tmp.'
        $selected=Join-Path $workspace 'selected'
        Invoke-RecoveryCli $Cli @('--yes','restore','files',$runId,'--backup-time',$timestamp,'--destination',$selected,'--path','source/payload.bin') | Out-Null
        Assert-Operational (@(Get-ChildItem -LiteralPath $selected -File -Recurse).Count -eq 1) 'Selective restore materialized unselected files.'
        Assert-Operational ((Get-FileHash -LiteralPath (Join-Path $selected 'source/payload.bin')).Hash -eq (Get-FileHash -LiteralPath (Join-Path $source 'payload.bin')).Hash) 'Selective restore hash mismatch.'
        $repeat=Invoke-RecoveryCli $Cli @('jobs','run',$runId)
        Assert-Operational ($repeat.message -match 'no changes') 'Unchanged second backup was not skipped.'
    } else {
        Invoke-RecoveryCli $Cli @('--yes','restore','sql',$runId,$database,'--backup-time',$timestamp,'--target-database',$target,'--target-connection',$SqlConnectionId) | Out-Null
        $after=(Invoke-OperationalTool $sqlcmd @('-S',$server,'-d',$target,'-E','-b','-h','-1','-w','4096','-Q',$query)).Stdout.Trim()
        Assert-Operational ($after -ceq $before) 'Restored SQL rows do not match the seeded source rows.'
        Invoke-OperationalTool $sqlcmd @('-S',$server,'-d',$target,'-E','-b','-h','-1','-Q','DBCC CHECKDB WITH NO_INFOMSGS, ALL_ERRORMSGS;') | Out-Null
    }
    "Verified $Mode backup and recovery. Generated resources: live-resources.json. Manual jobs and test data are retained."
}
