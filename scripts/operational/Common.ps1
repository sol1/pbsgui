#requires -Version 7.0
$script:OperationalResults = [Collections.Generic.List[object]]::new()
$script:OperationalLog = $null

function Assert-Operational([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Invoke-OperationalTool {
    param([string]$Executable, [string[]]$Arguments = @(), [int]$TimeoutSeconds = 900,
          [hashtable]$Environment = @{}, [switch]$SensitiveOutput, [switch]$AllowFailure)
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $Executable
    $info.WorkingDirectory = $script:OperationalRepo
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    foreach ($name in $Environment.Keys) { $info.Environment[$name] = $Environment[$name] }
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $info
    try {
        [void]$process.Start()
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit($TimeoutSeconds * 1000)) {
            $process.Kill($true)
            $process.WaitForExit()
            throw 'Test process exceeded its deadline and was stopped.'
        }
        $output = $stdout.GetAwaiter().GetResult()
        $errorOutput = $stderr.GetAwaiter().GetResult()
        if ($script:OperationalLog) {
            if ($SensitiveOutput) { Add-Content -LiteralPath $script:OperationalLog -Value 'Sensitive command output omitted.' }
            else { Add-Content -LiteralPath $script:OperationalLog -Value ($output + $errorOutput) }
        }
        if ($process.ExitCode -ne 0 -and -not $AllowFailure) {
            throw "Test command returned exit code $($process.ExitCode); see the stage log."
        }
        return [pscustomobject]@{ ExitCode = $process.ExitCode; Stdout = $output; Stderr = $errorOutput }
    } finally { $process.Dispose() }
}

function Invoke-OperationalCheck([string]$Id, [string]$Name, [scriptblock]$Action) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $script:OperationalLog = Join-Path $script:OperationalOutput "$Id.log"
    $status = 'passed'; $detail = ''
    try { & $Action | Out-String | Add-Content -LiteralPath $script:OperationalLog }
    catch { $status = 'failed'; $detail = $_.Exception.Message; Add-Content -LiteralPath $script:OperationalLog -Value $detail }
    finally { $watch.Stop(); $script:OperationalLog = $null }
    $script:OperationalResults.Add([pscustomobject]@{ id=$Id; name=$Name; status=$status; seconds=[Math]::Round($watch.Elapsed.TotalSeconds,3); detail=$detail; log="$Id.log" })
    Write-Host "$($status.ToUpperInvariant()) $Id — $Name"
}

function Add-OperationalSkip([string]$Id, [string]$Name, [string]$Reason) {
    $script:OperationalResults.Add([pscustomobject]@{ id=$Id; name=$Name; status='skipped'; seconds=0; detail=$Reason; log=$null })
}

function Write-OperationalReport([string]$Profile) {
    $failed = @($script:OperationalResults | Where-Object status -eq failed).Count
    $skipped = @($script:OperationalResults | Where-Object status -eq skipped).Count
    $report = [ordered]@{
        profile=$Profile; generated_utc=[DateTimeOffset]::UtcNow.ToString('o')
        status=$(if ($failed) {'failed'} else {'passed'})
        metadata=$script:OperationalMetadata
        passed=@($script:OperationalResults | Where-Object status -eq passed).Count
        failed=$failed; skipped=$skipped; checks=@($script:OperationalResults.ToArray())
    }
    $report | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $script:OperationalOutput 'results.json') -Encoding utf8
    $settings = [Xml.XmlWriterSettings]::new(); $settings.Indent=$true
    $xml = [Xml.XmlWriter]::Create((Join-Path $script:OperationalOutput 'junit.xml'), $settings)
    try {
        $xml.WriteStartDocument(); $xml.WriteStartElement('testsuite')
        $xml.WriteAttributeString('name', "PBSGui $Profile operational checks")
        $xml.WriteAttributeString('tests', $script:OperationalResults.Count.ToString())
        $xml.WriteAttributeString('failures', $failed.ToString()); $xml.WriteAttributeString('skipped', $skipped.ToString())
        foreach ($check in $script:OperationalResults) {
            $xml.WriteStartElement('testcase'); $xml.WriteAttributeString('name',$check.id)
            $xml.WriteAttributeString('classname',$Profile)
            $xml.WriteAttributeString('time',$check.seconds.ToString([Globalization.CultureInfo]::InvariantCulture))
            if ($check.status -eq 'failed') { $xml.WriteElementString('failure',$check.detail) }
            if ($check.status -eq 'skipped') { $xml.WriteElementString('skipped',$check.detail) }
            $xml.WriteEndElement()
        }
        $xml.WriteEndElement(); $xml.WriteEndDocument()
    } finally { $xml.Dispose() }
    Write-Host "Results: $script:OperationalOutput ($($report.passed) passed, $failed failed, $skipped skipped)"
    return $failed
}
