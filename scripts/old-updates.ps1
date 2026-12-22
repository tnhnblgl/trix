<#
.SYNOPSIS
    Says how often Trix 1.x has updated itself to each release of 2.x.

.DESCRIPTION
    Every 2.x release has a second zip, trix-v<version>-win-x64.zip, which nobody needs but
    the updater of 1.x. GitHub counts how often each file was downloaded, so the count of
    that one says how many still came from 1.x.

    When a release has been out for some weeks and hardly anybody has fetched that zip,
    hardly anybody opens a 1.x any more. Then it can go: untick "Also attach the zip that
    Trix 1.x updates itself with" when starting the workflow "Release zip", or make that
    the default in .github\workflows\release.yml.

    Whoever has not opened Trix for months is in no count. They will not be told of new
    versions after that, and have to download one by hand.

.PARAMETER Answer
    A file with an answer of GitHub, to try this out without asking.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\old-updates.ps1
#>
[CmdletBinding()]
param([string]$Repository = 'tnhnblgl/trix', [string]$Answer)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$releases = if ($Answer) { Get-Content -LiteralPath $Answer -Raw | ConvertFrom-Json }
else {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    Invoke-RestMethod "https://api.github.com/repos/$Repository/releases?per_page=100" -UserAgent 'release-counter'
}

$rows = foreach ($release in $releases) {
    $version = $release.tag_name -replace '^v'
    if ($release.draft -or $version -match '^[01]\.') { continue }
    $count = { param($name) $asset = @($release.assets | Where-Object { $_.name -eq $name }); if ($asset) { $asset[0].download_count } else { 'none' } }
    [PSCustomObject]@{
        Release          = $version
        Published        = ([datetime]$release.published_at).ToString('yyyy-MM-dd')
        'From Trix 1.x'  = & $count "trix-v$version-win-x64.zip"
        'By 2.x or hand' = & $count "Trix-$version-Windows.zip"
    }
}
if ($rows) { $rows | Format-Table -AutoSize }
else { Write-Host "$Repository has no release of 2.x yet." }
