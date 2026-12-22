<#
.SYNOPSIS
    Runs every gate that needs the screen, one after the other, and keeps what they say.

.DESCRIPTION
    They open the real window, move the real mouse for half a minute, and measure. So
    nobody may use the computer meanwhile, for about ten minutes, and Trix must not be
    running. When it says that the computer can be used again, one gate is left, which
    only talks to the recorder.

      app-smoke.ps1 -Mouse             everything the window can do
      update-rehearsal.ps1 -Window     the updates, up to the window that opens at the end
      measure-window.ps1               what the window costs
      recorder-states-smoke.ps1        the recorder on its own

    Build first:
        powershell -File scripts\build-app.ps1
        cargo build --release -p trix-cli

.PARAMETER OldTrix
    A folder with the programs of a 1.x release, as they were unzipped.

.PARAMETER Results
    Where to keep what they say, with pictures of the window. Emptied first.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$OldTrix,
    [string]$Results
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
if (-not $Results) { $Results = Join-Path $RepoRoot 'target\gates' }
$OldTrix = (Resolve-Path -LiteralPath $OldTrix).ProviderPath
if (Get-Process LogonUI -ErrorAction SilentlyContinue) { throw 'the screen is locked. Unlock it and run this again.' }
$running = @(Get-Process -Name 'Trix', 'trix-daemon', 'trix-ui' -ErrorAction SilentlyContinue)
if ($running.Count -gt 0) { throw "Trix is running (PID $($running.Id -join ', ')). Quit it from its tray icon and run this again." }
if (Test-Path -LiteralPath $Results) { Remove-Item -Recurse -Force -LiteralPath $Results }
$null = New-Item -ItemType Directory -Force "$Results\pictures"

$failed = @()
# In a process of its own: each of them changes settings of its process, and ends it.
function Invoke-Gate {
    param([string]$Script, [string]$Arguments)
    $log = "$Results\$($Script -replace '\.ps1$').txt"
    $clock = [Diagnostics.Stopwatch]::StartNew()
    cmd /c "powershell -NoProfile -ExecutionPolicy Bypass -Command `"& '$PSScriptRoot\$Script' $Arguments; exit `$LASTEXITCODE`" > `"$log`" 2>&1"
    $works = $LASTEXITCODE -eq 0
    if (-not $works) { $script:failed += $Script }
    Write-Host ("{0}  {1}  [{2:N0} s]" -f $(if ($works) { 'PASS' } else { 'FAIL' }), $Script, $clock.Elapsed.TotalSeconds) `
        -ForegroundColor $(if ($works) { 'Green' } else { 'Red' })
    Get-Content -LiteralPath $log | Where-Object { $_ -match '\[FAIL\]|\[ -- \]|see trouble|broke off' } | ForEach-Object { Write-Host "  $($_.Trim())" }
}

Write-Host "Begun at $(Get-Date -Format 'HH:mm'). Please leave the mouse and the keyboard alone."
Invoke-Gate 'app-smoke.ps1' "-OldRecorder '$OldTrix\trix-daemon.exe' -Pictures '$Results\pictures' -Mouse"
Invoke-Gate 'update-rehearsal.ps1' "-OldTrix '$OldTrix' -Window"
Invoke-Gate 'measure-window.ps1' "-OutFile '$Results\window-cost.jsonl' -Picture '$Results\measured.png'"
Write-Host "The computer can be used again, since $(Get-Date -Format 'HH:mm')."
Invoke-Gate 'recorder-states-smoke.ps1' "-DaemonPath '$RepoRoot\target\app\Trix.exe' -DaemonArgs '--background'"

if ($failed.Count -gt 0) { Write-Host "NOT READY: $($failed -join ', '). See $Results" -ForegroundColor Red; exit 1 }
Write-Host "ALL GATES PASSED. See $Results" -ForegroundColor Green
