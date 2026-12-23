<#
.SYNOPSIS
    Runs every gate that needs the screen, one after the other, and keeps what they say.

.DESCRIPTION
    They open the real window, move the real mouse for half a minute, and measure. So
    nobody may use the computer meanwhile, for about a quarter of an hour, and Trix must
    not be running. When it says that the computer can be used again, the recorder is
    tried out on its own, which takes five minutes more.

      app-smoke.ps1 -Mouse             everything the window can do
      update-rehearsal.ps1 -Window     the updates, up to the window that opens at the end
      measure-window.ps1               what the window costs
      recorder-cost.ps1                what recording costs, on both graphics cards
      recorder-states-smoke.ps1        the recorder with something in its way
      daemon-smoke.ps1                 its clips, its limits, its memory
      arm-cycle-leak.ps1               whether it gives back what it takes

    What is on the screen while the cost of recording is measured goes no further than
    the memory of the recorder. daemon-smoke.ps1 saves two clips of it, without a sound,
    and deletes them again.

    Build first:
        powershell -File scripts\build-app.ps1

.PARAMETER OldTrix
    A folder with the programs of a 1.x release, as they were unzipped.

.PARAMETER Results
    Where to keep what they say, with pictures of the window. Emptied first, unless
    only some of them run.

.PARAMETER Only
    Runs only the gates whose name fits, like 'measure|cost'.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$OldTrix,
    [string]$Results,
    [string]$Only
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
if (-not $Results) { $Results = Join-Path $RepoRoot 'target\gates' }
$OldTrix = (Resolve-Path -LiteralPath $OldTrix).ProviderPath
if (Get-Process LogonUI -ErrorAction SilentlyContinue) { throw 'the screen is locked. Unlock it and run this again.' }
$running = @(Get-Process -Name 'Trix', 'trix-daemon', 'trix-ui' -ErrorAction SilentlyContinue)
if ($running.Count -gt 0) { throw "Trix is running (PID $($running.Id -join ', ')). Quit it from its tray icon and run this again." }
# On its battery it soon turns the screen off, and measures something else.
if (@(Get-CimInstance Win32_Battery | Where-Object { $_.BatteryStatus -eq 1 }).Count -gt 0) {
    throw 'the computer runs on its battery. Plug it in and run this again.'
}
if (-not $Only -and (Test-Path -LiteralPath $Results)) { Remove-Item -Recurse -Force -LiteralPath $Results }
$null = New-Item -ItemType Directory -Force "$Results\pictures"

$failed = @()
$ran = 0
# In a process of its own: each of them changes settings of its process, and ends it.
function Invoke-Gate {
    param([string]$Script, [string]$Arguments, [string]$Name = ($Script -replace '\.ps1$'))
    if ($Only -and $Name -notmatch $Only) { return }
    $script:ran++
    $log = "$Results\$Name.txt"
    $clock = [Diagnostics.Stopwatch]::StartNew()
    cmd /c "powershell -NoProfile -ExecutionPolicy Bypass -Command `"& '$PSScriptRoot\$Script' $Arguments; exit `$LASTEXITCODE`" > `"$log`" 2>&1"
    $works = $LASTEXITCODE -eq 0
    if (-not $works) { $script:failed += $Name }
    Write-Host ("{0}  {1}  [{2:N0} s]" -f $(if ($works) { 'PASS' } else { 'FAIL' }), $Name, $clock.Elapsed.TotalSeconds) `
        -ForegroundColor $(if ($works) { 'Green' } else { 'Red' })
    Get-Content -LiteralPath $log | Where-Object { $_ -match '\[FAIL\]|\[ -- \]|see trouble|broke off' } | ForEach-Object { Write-Host "  $($_.Trim())" }
}

Write-Host "Begun at $(Get-Date -Format 'HH:mm'). Please leave the mouse and the keyboard alone."
Invoke-Gate 'app-smoke.ps1' "-OldRecorder '$OldTrix\trix-daemon.exe' -Pictures '$Results\pictures' -Mouse"
# Only where the window is what matters. All of it runs without one, whenever it is needed.
Invoke-Gate 'update-rehearsal.ps1' "-OldTrix '$OldTrix' -Old '60bcf5f' -Only 'while it runs|by hand|cannot open' -Window"
Invoke-Gate 'measure-window.ps1' "-OutFile '$Results\window-cost.jsonl' -Picture '$Results\measured.png'"
$app = "$RepoRoot\target\app\Trix.exe"
foreach ($card in 'high-performance', 'power-saving') {
    $name = "recorder-cost-$card"
    $how = "-Seconds 30 -Gpu $card -OutFile '$Results\recorder-cost.jsonl'"
    Invoke-Gate 'recorder-cost.ps1' "-UiPath '$app' -Label new -Check $how" $name
    if ($name -notin $failed) { continue }
    # Most of that memory is the graphics driver's. It needs up to 3 MB more in one run
    # than in the next, and a new one may need more for good, both for 1.6.1 as well. So
    # what counts then is what that one needs now.
    Invoke-Gate 'recorder-cost.ps1' "-DaemonPath '$OldTrix\trix-daemon.exe' -Label old $how" "$name-of-1.x"
    $rows = @(Get-Content -LiteralPath "$Results\recorder-cost.jsonl" | ForEach-Object { $_ | ConvertFrom-Json } |
            Where-Object { $_.gpu -eq $card -and $_.phase -eq 'recording, window closed' })
    $new = @($rows | Where-Object { $_.label -eq 'new' })[-1].working_mb
    $old = @($rows | Where-Object { $_.label -eq 'old' })[-1].working_mb
    $else = @(Get-Content -LiteralPath "$Results\$name.txt" | Where-Object { $_ -match '\[FAIL\]' -and $_ -notmatch 'MB, 1\.6\.1 needed' })
    if ("$name-of-1.x" -notin $failed -and $else.Count -eq 0 -and $new -le $old + 2) {
        $failed = @($failed | Where-Object { $_ -ne $name })
        Write-Host "PASS  $name after all: $new MB, and 1.6.1 needs $old MB now" -ForegroundColor Green
    }
}
Write-Host "The computer can be used again, since $(Get-Date -Format 'HH:mm')."
Invoke-Gate 'recorder-states-smoke.ps1'
Invoke-Gate 'daemon-smoke.ps1'
Invoke-Gate 'arm-cycle-leak.ps1'

if ($ran -eq 0) { throw "no gate fits '$Only'" }
if ($failed.Count -gt 0) { Write-Host "NOT READY: $($failed -join ', '). See $Results" -ForegroundColor Red; exit 1 }
Write-Host "ALL GATES PASSED. See $Results" -ForegroundColor Green
