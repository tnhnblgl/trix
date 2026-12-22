<#
.SYNOPSIS
    Fills a folder with made-up clips and screenshots, for the gates that need a
    library.

.DESCRIPTION
    They show painted sunsets, so nobody's screen has to be recorded, and their
    sound is silence. A test of trix-window writes six of them, 1920x1200 at 60 fps,
    to target\samples, one more that is half a minute long, and a picture of each.
    It does that once. Every clip is a hard link to one of the six, so 200 of them
    need no more room than that.

    "Sunset 1" is the newest clip and from today. Every fifth one is a favourite.

.PARAMETER Folder
    The clips folder. It must not hold anything yet.

.PARAMETER PerDay
    How many clips there are from today, from yesterday, and so on.

.PARAMETER LongFirst
    The newest clip is the long one. The others last four seconds.

.PARAMETER Shots
    How many screenshots there are besides, from the same times as the clips.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Folder,
    [int]$Count = 12,
    [int]$PerDay = 4,
    [switch]$LongFirst,
    [int]$Shots = 0
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
$samples = Join-Path $RepoRoot 'target\samples'
$kinds = 6
$wanted = @(foreach ($name in @(0..($kinds - 1)) + 'long') { "$name.mp4"; "$name.jpg" }) +
    @(0..($kinds - 1) | ForEach-Object { "shot-$_.jpg" })
if (@($wanted | Where-Object { -not (Test-Path -LiteralPath (Join-Path $samples $_)) }).Count -gt 0) {
    Write-Host '  writing the sample videos, this once'
    Push-Location $RepoRoot
    try {
        # What cargo says goes to the other stream, which PowerShell would take for errors.
        cmd /c 'cargo test -p trix-window --lib --locked -- --ignored --exact video::sample::samples >nul 2>&1'
        if ($LASTEXITCODE -ne 0) { throw 'the sample videos could not be written: cargo test -p trix-window --lib -- --ignored --exact video::sample::samples' }
    }
    finally { Pop-Location }
}

if ((Test-Path -LiteralPath $Folder) -and @(Get-ChildItem -LiteralPath $Folder -Force).Count -gt 0) {
    throw "$Folder is not empty"
}
$null = New-Item -ItemType Directory -Force -Path $Folder
$Folder = (Resolve-Path -LiteralPath $Folder).ProviderPath

$plain = [System.Globalization.CultureInfo]::InvariantCulture
$now = Get-Date

# When the one with this number was made. The first is the newest.
function Get-Moment {
    param([int]$Number)
    $day = [math]::Floor(($Number - 1) / $PerDay)
    $place = ($Number - 1) % $PerDay
    # Today ends now, the other days at midnight.
    $begin = $now.Date.AddDays(-$day)
    $length = if ($day -eq 0) { [math]::Max(($now - $begin).TotalSeconds, $PerDay + 1) } else { 86400 }
    $begin.AddSeconds([math]::Floor($length * ($PerDay - $place) / ($PerDay + 1)))
}

function Add-Link {
    param([string]$To, [string]$Sample)
    $null = New-Item -ItemType HardLink -Path (Join-Path $Folder $To) -Value (Join-Path $samples $Sample)
}

foreach ($number in 1..$Count) {
    $made = Get-Moment $number
    $id = $made.ToString('yyyyMMdd_HHmmss', $plain)
    $long = $LongFirst -and $number -eq 1
    $kind = if ($long) { 'long' } else { ($number - 1) % $kinds }
    foreach ($ending in 'mp4', 'jpg') { Add-Link "$id.$ending" "$kind.$ending" }
    $meta = [ordered]@{
        id = $id
        title = "Sunset $number"
        created = $made.ToString('yyyy-MM-ddTHH:mm:sszzz', $plain)
        duration_ms = if ($long) { 30000 } else { 4000 }
        bytes = (Get-Item -LiteralPath (Join-Path $samples "$kind.mp4")).Length
        width = 1920
        height = 1200
        fps = 60
        encoder = 'H264 Encoder MFT'
        has_audio = $true
        favorite = ($number % 5 -eq 0)
    }
    [System.IO.File]::WriteAllText((Join-Path $Folder "$id.json"), ($meta | ConvertTo-Json))
}

if ($Shots -gt 0) {
    $null = New-Item -ItemType Directory -Path (Join-Path $Folder 'Screenshots')
    foreach ($number in 1..$Shots) {
        $id = (Get-Moment $number).ToString('yyyyMMdd_HHmmss', $plain)
        $kind = ($number - 1) % $kinds
        Add-Link "Screenshots\$id.jpg" "shot-$kind.jpg"
        # The small picture of a clip shows the same sunset.
        Add-Link "Screenshots\$id.thumb.jpg" "$kind.jpg"
    }
}
