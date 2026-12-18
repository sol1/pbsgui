# Exercise failure reporting without contacting a service or creating a backup.
function Test-OperationalRunnerFailure {
    $pwsh=[Environment]::ProcessPath
    $root=Join-Path $script:OperationalRepo ('artifacts/runner-self-check/' + [Guid]::NewGuid().ToString('N'))
    foreach ($profile in @('Package','LiveFiles','LiveSql')) {
        $directory=Join-Path $root $profile
        $result=Invoke-OperationalTool $pwsh @('-NoProfile','-File',(Join-Path $script:OperationalRepo 'scripts/Test-Operational.ps1'),'-Profile',$profile,'-OutputDirectory',$directory) -AllowFailure -TimeoutSeconds 30
        Assert-Operational ($result.ExitCode -eq 1) "Missing $profile inputs did not fail closed."
        $report=Get-Content -LiteralPath (Join-Path $directory 'results.json') -Raw | ConvertFrom-Json
        Assert-Operational ($report.status -eq 'failed' -and $report.failed -eq 1 -and $report.passed -eq 0) "Missing $profile inputs produced a false passing report."
        $xml=[xml](Get-Content -LiteralPath (Join-Path $directory 'junit.xml') -Raw)
        Assert-Operational ([int]$xml.testsuite.failures -eq 1) "JUnit did not record the $profile failure."
    }
    'Missing target/package parameters fail closed and produce failing JSON/JUnit evidence.'
}
