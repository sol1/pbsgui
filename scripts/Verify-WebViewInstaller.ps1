[CmdletBinding()]
param([Parameter(Mandatory)][string]$Path)
$ErrorActionPreference='Stop'
if ($PSVersionTable.PSVersion.Major -lt 6) {
    $env:PSModulePath=@("$PSHOME\Modules","$env:SystemRoot\System32\WindowsPowerShell\v1.0\Modules") -join ';'
}
$signature=Get-AuthenticodeSignature -LiteralPath $Path
if ($signature.Status -ne 'Valid' -or -not $signature.SignerCertificate -or $signature.SignerCertificate.Subject -notmatch '(?:^|,\s*)O=Microsoft Corporation(?:,|$)') {
    throw 'WebView2 installer must have a valid trusted Microsoft Corporation Authenticode signature.'
}
