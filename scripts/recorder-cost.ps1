<#
.SYNOPSIS
    Measures what the recorder costs: memory, CPU and lost frames.

.DESCRIPTION
    Against one freshly started recorder: not recording, recording with no window
    open, (with -UiPath) recording with Trix's window open, and recording on the
    small cores of the processor. That last one is how it runs for its users: Windows
    does that to a program that was opened like any other and has no window, and never
    to what a script starts.

    The limits in docs/superpowers/specs/2026-12-18-trix-native-app-design.md §10
    compare a new build with what this script gave for 1.6.1. Compare only runs
    made on the same machine, with the same graphics card and the same -Seconds:
    most of a recording process's memory belongs to the graphics driver.

    Everything runs against a scratch %APPDATA% and a scratch library of 200
    made-up clips. Your settings and your clips are not touched, and nothing is
    saved. A small moving window is shown while it records, because Windows
    delivers frames only when the screen changes.

    Do not use the computer while it runs.

.PARAMETER Gpu
    Asks Windows to run the recorder on the power-saving or the high-performance
    graphics card. That is a per-program setting in the registry, so the recorder
    is copied to target\recorder-cost first and the setting is made for that copy
    and removed again afterwards. The window of Trix.exe is the same program, so it
    runs on that card too.

.PARAMETER Check
    Holds it against the limits in section 10 of that spec, and fails above them.
    They are for the computer Trix is made on: what 1.6.1 needed there.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\recorder-cost.ps1 `
        -DaemonPath C:\trixapp\trix-daemon.exe -UiPath C:\trixapp\trix-ui.exe -Label 1.6.1
#>
param(
    [string]$DaemonPath,
    [string[]]$DaemonArgs,
    [string]$UiPath,
    [ValidateSet('default', 'power-saving', 'high-performance')][string]$Gpu = 'default',
    [int]$Seconds = 60,
    [string]$Label = '',
    [switch]$Check,
    [string]$OutFile
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
if (-not $DaemonPath) { $DaemonPath = Join-Path $RepoRoot 'target\app\Trix.exe' }
# The recorder of 1.x is a program of its own.
if ($null -eq $DaemonArgs) { $DaemonArgs = @(if ((Split-Path -Leaf $DaemonPath) -eq 'Trix.exe') { '--background' }) }
if (-not (Test-Path -LiteralPath $DaemonPath)) { throw "no recorder at $DaemonPath" }
if ($UiPath -and -not (Test-Path -LiteralPath $UiPath)) { throw "no window program at $UiPath" }
$isOneProgram = $UiPath -and (Resolve-Path -LiteralPath $UiPath).ProviderPath -eq (Resolve-Path -LiteralPath $DaemonPath).ProviderPath
if (Get-Process LogonUI -ErrorAction SilentlyContinue) {
    throw 'the screen is locked: Windows delivers no frames to a locked session. Unlock it and run again.'
}
$running = @(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Name -in 'trix', 'trix-daemon', 'trix-ui' })
if ($running.Count -gt 0) {
    throw ("Trix is running (" + (($running | ForEach-Object { "$($_.Name) $($_.Id)" }) -join ', ') + '). Close it first.')
}

. (Join-Path $PSScriptRoot 'moving-window.ps1')
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class RecorderCost {
  [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  [DllImport("kernel32.dll")] static extern bool QueryProcessCycleTime(IntPtr h, out ulong cycles);
  // Finer than CPU time, and just that: the same work needs a third more of these on a
  // small core. See measure-window.ps1.
  public static ulong Cycles(int pid) {
    IntPtr h = OpenProcess(0x1000, false, pid);
    if (h == IntPtr.Zero) return 0;
    ulong c; bool ok = QueryProcessCycleTime(h, out c); CloseHandle(h);
    return ok ? c : 0;
  }

  [StructLayout(LayoutKind.Sequential)] struct THROTTLING { public uint Version, Control, State; }
  [DllImport("kernel32.dll")] static extern bool SetProcessInformation(IntPtr h, int what, ref THROTTLING info, int size);
  // As slowly as Windows can run it, and always on the small cores.
  public static bool Slow(int pid) {
    IntPtr h = OpenProcess(0x0200, false, pid);
    if (h == IntPtr.Zero) return false;
    var slow = new THROTTLING { Version = 1, Control = 1, State = 1 };
    bool ok = SetProcessInformation(h, 4, ref slow, 12); CloseHandle(h);
    return ok;
  }
}
"@

$scratch = Join-Path $env:TEMP "trix-recorder-cost-$PID"
$clipDir = Join-Path $scratch 'clips'
New-Item -ItemType Directory -Force (Join-Path $scratch 'trix') | Out-Null
New-Item -ItemType Directory -Force $clipDir | Out-Null

# Discord presence and the update check are off so nothing but the recorder is
# measured; the sounds are off because nobody asked to hear them; the hotkeys are
# ones no other program owns.
@"
clip_dir = '$clipDir'
replay_seconds = 15
stats_seconds = 1
clip_hotkey = "ctrl+alt+shift+f9"
screenshot_hotkey = "ctrl+alt+shift+f8"
clip_sound = false
screenshot_sound = false
discord_presence = false
check_for_updates = false
"@ | Out-File -FilePath (Join-Path $scratch 'trix\config.toml') -Encoding utf8

# A library of the size the spec's limits are written for. One picture, 200 names.
$picture = Join-Path $scratch 'thumb.jpg'
$bmp = New-Object System.Drawing.Bitmap 480, 300
$g = [System.Drawing.Graphics]::FromImage($bmp)
$brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
    (New-Object System.Drawing.Rectangle 0, 0, 480, 300),
    [System.Drawing.Color]::SteelBlue, [System.Drawing.Color]::DarkOrange, 35.0)
$g.FillRectangle($brush, 0, 0, 480, 300)
$g.Dispose(); $brush.Dispose()
$bmp.Save($picture, [System.Drawing.Imaging.ImageFormat]::Jpeg); $bmp.Dispose()
$newest = [DateTime]::new(2026, 12, 1, 20, 0, 0)
for ($i = 0; $i -lt 200; $i++) {
    $at = $newest.AddMinutes(-97 * $i)
    $id = $at.ToString('yyyyMMdd_HHmmss')
    [System.IO.File]::WriteAllText((Join-Path $clipDir "$id.mp4"), 'not a real clip')
    [System.IO.File]::Copy($picture, (Join-Path $clipDir "$id.jpg"))
    $meta = [ordered]@{
        id = $id; title = "clip_$id"; created = $at.ToString('yyyy-MM-ddTHH:mm:ss') + '+03:00'
        duration_ms = 15000; bytes = 15; width = 1920; height = 1200; fps = 60
        encoder = 'test'; has_audio = $true; favorite = ($i % 9 -eq 0)
    }
    [System.IO.File]::WriteAllText((Join-Path $clipDir "$id.json"), ($meta | ConvertTo-Json -Compress))
}

# --- The graphics card --------------------------------------------------------

$prefKey = 'HKCU:\Software\Microsoft\DirectX\UserGpuPreferences'
$prefName = $null
if ($Gpu -ne 'default') {
    $copyDir = Join-Path $RepoRoot 'target\recorder-cost'
    New-Item -ItemType Directory -Force $copyDir | Out-Null
    $copy = Join-Path $copyDir (Split-Path -Leaf $DaemonPath)
    Copy-Item -LiteralPath $DaemonPath -Destination $copy -Force
    $DaemonPath = $copy
    if ($isOneProgram) {
        # A window sends a recorder from another folder away.
        $UiPath = $copy
        # And this one is only being tried out: see build-app.ps1.
        $null = New-Item -ItemType File -Force (Join-Path $copyDir '.cargo-lock')
    }
    if (-not (Test-Path $prefKey)) { New-Item -Path $prefKey -Force | Out-Null }
    if ($null -ne (Get-ItemProperty -Path $prefKey -Name $copy -ErrorAction SilentlyContinue)) {
        throw "a graphics preference for $copy already exists; remove it first"
    }
    $prefName = $copy
    $value = if ($Gpu -eq 'power-saving') { 'GpuPreference=1;' } else { 'GpuPreference=2;' }
    New-ItemProperty -Path $prefKey -Name $prefName -Value $value -PropertyType String | Out-Null
}

# --- Pipe client --------------------------------------------------------------

$script:NextId = 1
$script:Pending = $null
$script:Stats = New-Object System.Collections.Generic.Queue[object]

function Read-Message {
    param([int]$TimeoutMs)
    if ($null -eq $script:Pending) { $script:Pending = $script:Reader.ReadLineAsync() }
    if (-not $script:Pending.Wait($TimeoutMs)) { return $null }
    $line = $script:Pending.Result
    $script:Pending = $null
    if ($null -eq $line) { throw 'the recorder closed the connection' }
    if (-not $line.Trim()) { return $null }
    return $line | ConvertFrom-Json
}

function Send-Command {
    param([string]$Cmd, [hashtable]$Arguments = @{}, [int]$TimeoutMs = 60000)
    $id = $script:NextId; $script:NextId++
    $payload = [ordered]@{ id = $id; cmd = $Cmd }
    foreach ($key in $Arguments.Keys) { $payload[$key] = $Arguments[$key] }
    $script:Writer.Write((($payload | ConvertTo-Json -Compress -Depth 6) + "`n"))
    $script:Writer.Flush()
    $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
    while ([DateTime]::UtcNow -lt $deadline) {
        $message = Read-Message 500
        if ($null -eq $message) { continue }
        $names = $message.PSObject.Properties.Name
        if ($names -contains 'event') { if ($message.event -eq 'stats') { $script:Stats.Enqueue($message.data) }; continue }
        if ($message.id -ne $id) { continue }
        if (-not $message.ok) { throw "$Cmd failed: $($message.error)" }
        return $message.data
    }
    throw "no answer to $Cmd"
}

function Read-Stats {
    param([int]$TimeoutMs)
    $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
    while ($script:Stats.Count -eq 0 -and [DateTime]::UtcNow -lt $deadline) {
        $message = Read-Message 500
        if ($null -eq $message) { continue }
        if (($message.PSObject.Properties.Name -contains 'event') -and $message.event -eq 'stats') {
            $script:Stats.Enqueue($message.data)
        }
    }
    if ($script:Stats.Count -eq 0) { return $null }
    return $script:Stats.Dequeue()
}

function Get-Median { param([double[]]$Values) $s = @($Values | Sort-Object); $s[[int][math]::Floor(($s.Count - 1) / 2)] }

function Measure-Phase {
    param([string]$Name, [int]$ForSeconds, [switch]$Recording)
    $working = New-Object System.Collections.Generic.List[double]
    $private = New-Object System.Collections.Generic.List[double]
    $first = $null; $last = $null; $handles = 0; $threads = 0
    $firstAt = [TimeSpan]::Zero; $lastAt = [TimeSpan]::Zero
    # One statistics message arrived for every second of waiting before this
    # phase. They are read and dropped, or the phase would count those frames.
    if ($Recording) { while ($null -ne (Read-Message 300)) { } }
    $script:Stats.Clear()
    $moved = Get-Moves $moving
    $cycles = [RecorderCost]::Cycles($daemon.Id)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($clock.Elapsed.TotalSeconds -lt $ForSeconds) {
        if ($Recording) {
            $sample = Read-Stats 5000
            if ($null -eq $sample) { throw "$Name`: no statistics for five seconds, so nothing is being recorded" }
            if ($null -eq $first) { $first = $sample; $firstAt = $clock.Elapsed }
            $last = $sample; $lastAt = $clock.Elapsed
        } else { Start-Sleep -Milliseconds 1000 }
        $p = Get-Process -Id $daemon.Id
        $working.Add($p.WorkingSet64 / 1MB); $private.Add($p.PrivateMemorySize64 / 1MB)
        $handles = $p.HandleCount; $threads = $p.Threads.Count
    }
    $perSecond = ([RecorderCost]::Cycles($daemon.Id) - $cycles) / $clock.Elapsed.TotalSeconds / 1e6
    $moved = ((Get-Moves $moving) - $moved) / $clock.Elapsed.TotalSeconds
    # Not from Get-Counter: those names are translated on a non-English Windows.
    # A process that has not touched the graphics card has no entry at all.
    $dedicated = 0.0; $shared = 0.0
    Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -like "pid_$($daemon.Id)_*" } |
        ForEach-Object { $dedicated += $_.DedicatedUsage / 1MB; $shared += $_.SharedUsage / 1MB }
    $result = [ordered]@{
        label = $Label; gpu = $Gpu; phase = $Name
        working_mb = [math]::Round((Get-Median $working), 1)
        private_mb = [math]::Round((Get-Median $private), 1)
        gpu_dedicated_mb = [math]::Round($dedicated, 1); gpu_shared_mb = [math]::Round($shared, 1)
        mcycles_per_s = [math]::Round($perSecond, 1); threads = $threads; handles = $handles
        encoder = ''; frames = 0; dropped = 0; paced = 0; fps = 0
    }
    if ($Recording) {
        $result.encoder = "$($last.encoder)"
        $result.frames = $last.frames - $first.frames
        $result.dropped = $last.dropped - $first.dropped
        $result.paced = $last.paced - $first.paced
        $result.fps = [math]::Round($result.frames / [math]::Max(1, ($lastAt - $firstAt).TotalSeconds), 1)
        if ($result.fps -lt 50) {
            throw ("$Name`: only $($result.fps) frames per second reached the recorder, so this run compares with " +
                "nothing. $($result.paced) more came too early to be used, and the small window at the top left " +
                "changed $([int]$moved) times a second where it could be seen.")
        }
    }
    $row = [PSCustomObject]$result
    $script:Results.Add($row)
    Write-Host ("  {0,-26} working {1,6} MB  private {2,6} MB  cpu {3,6} M cycles/s  frames {4} lost {5}" -f `
            $Name, $row.working_mb, $row.private_mb, $row.mcycles_per_s, $row.frames, $row.dropped)
}

# What it has said last about its work for one frame, without its colours.
function Show-FrameWork {
    $said = Get-Content -LiteralPath (Join-Path $scratch 'out.log') |
        ForEach-Object { $_ -replace '\x1B\[[0-9;]*m' } | Where-Object { $_ -match 'latency=' } | Select-Object -Last 1
    if ($said -match 'latency=(n=\d+ p50\S+ p99\S+ max\S+)') { Write-Host "    its work for one frame   $($Matches[1])" }
}

# Starts the recorder and connects to it.
function Open-Recorder {
    $start = @{
        FilePath = $DaemonPath; PassThru = $true; WindowStyle = 'Hidden'
        RedirectStandardOutput = (Join-Path $scratch 'out.log'); RedirectStandardError = (Join-Path $scratch 'err.log')
    }
    if ($DaemonArgs.Count -gt 0) { $start.ArgumentList = $DaemonArgs }
    $script:daemon = Start-Process @start

    $script:pipe = New-Object System.IO.Pipes.NamedPipeClientStream('.', 'trix-control',
        [System.IO.Pipes.PipeDirection]::InOut, [System.IO.Pipes.PipeOptions]::Asynchronous)
    $script:pipe.Connect(15000)
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    $script:Reader = New-Object System.IO.StreamReader($script:pipe, $utf8, $false, 4096, $true)
    $script:Writer = New-Object System.IO.StreamWriter($script:pipe, $utf8, 4096, $true)
}

# --- Run ----------------------------------------------------------------------

$script:Results = New-Object System.Collections.Generic.List[object]
$daemon = $null; $ui = $null; $moving = $null; $pipe = $null
$realAppData = $env:APPDATA
try {
    $env:APPDATA = $scratch
    if ($prefName) {
        # What a file that was just copied is read for the first time counts with
        # everything around it: 10 MB more for an idle Trix.exe, 4 MB more for a
        # recording one. So the copy is started, and records, once before.
        Open-Recorder
        $null = Send-Command 'arm'
        Start-Sleep -Seconds 5
        $null = Send-Command 'shutdown'
        $null = $daemon.WaitForExit(10000)
        $pipe.Dispose()
        $script:Pending = $null
    }
    Open-Recorder

    $version = (Send-Command 'status').version
    Write-Host "recorder $version, $Seconds s per phase, graphics card: $Gpu"
    Start-Sleep -Seconds 5
    Measure-Phase 'not recording' ([math]::Min($Seconds, 20))

    $null = Send-Command 'stats.subscribe' @{ enabled = $true }
    $null = Send-Command 'arm'
    $moving = Start-MovingWindow $scratch

    # The buffer has to be full and the driver settled: both read low before.
    Start-Sleep -Seconds 25
    Measure-Phase 'recording, window closed' $Seconds -Recording

    if ($UiPath) {
        $ui = Start-Process -FilePath $UiPath -WorkingDirectory (Split-Path -Parent $UiPath) -PassThru
        Start-Sleep -Seconds 12
        if ($ui.HasExited) { throw "the window program ended by itself (exit code $($ui.ExitCode))" }
        Measure-Phase 'recording, window open' $Seconds -Recording
        $null = $ui.CloseMainWindow()
        if (-not $ui.WaitForExit(5000)) { throw 'the window does not close' }
    }
    $null = Send-Command 'disarm'
    Show-FrameWork

    # A recording of its own, so that its frames are counted from the beginning.
    if (-not [RecorderCost]::Slow($daemon.Id)) { throw 'the recorder cannot be put on the small cores' }
    $null = Send-Command 'arm'
    Start-Sleep -Seconds 5
    Measure-Phase 'recording, small cores' $Seconds -Recording
    $null = Send-Command 'disarm'
    Show-FrameWork
    $null = Send-Command 'shutdown'
    $null = $daemon.WaitForExit(10000)
}
finally {
    $env:APPDATA = $realAppData
    if ($ui -and -not $ui.HasExited) {
        $null = $ui.CloseMainWindow()
        if (-not $ui.WaitForExit(5000)) { $ui.Kill() }
    }
    Stop-MovingWindow $moving
    if ($pipe) { $pipe.Dispose() }
    if ($daemon -and -not $daemon.HasExited) { $daemon.Kill(); $null = $daemon.WaitForExit(5000) }
    if ($prefName) { Remove-ItemProperty -Path $prefKey -Name $prefName -ErrorAction SilentlyContinue }
    Remove-Item -Recurse -Force $scratch -ErrorAction SilentlyContinue
}

# Named here: of what is only piped to it, Format-Table shows ten columns.
$script:Results | Format-Table phase, encoder, working_mb, private_mb, gpu_dedicated_mb, gpu_shared_mb, `
    mcycles_per_s, frames, dropped, paced, fps -AutoSize | Out-String -Width 220
if ($OutFile) {
    $script:Results | ForEach-Object { $_ | ConvertTo-Json -Compress } | Out-File -FilePath $OutFile -Append -Encoding utf8
    Write-Host "written to $OutFile"
}
if (-not $Check) { exit 0 }

# 1.6.1 on 2026-12-18, in megabytes. It lost no frame, but one in some thousands can
# go to whatever else the computer is doing. On Intel it has needed up to 177.3 since,
# so what is over the limit is no more than a reason to measure both again.
$old = @{ NVIDIA = 88.8; Intel = 174.7 }
$failed = 0
foreach ($row in $script:Results | Where-Object { $_.encoder }) {
    $maker = $old.Keys | Where-Object { $row.encoder -match $_ }
    if (-not $maker) { throw "there is no limit for $($row.encoder)" }
    $lines = @(, @("$($row.frames) frames, $($row.dropped) lost", ($row.dropped -le [math]::Ceiling($row.frames / 1000))))
    if ($row.phase -match 'closed') {
        $lines += , @("$($row.working_mb) MB, 1.6.1 needed $($old[$maker]) MB", ($row.working_mb -le $old[$maker] + 2))
    }
    foreach ($line in $lines) {
        $text, $works = $line
        if (-not $works) { $failed++ }
        Write-Host "  [$(if ($works) { 'PASS' } else { 'FAIL' })] $maker, $($row.phase): $text" -ForegroundColor $(if ($works) { 'Green' } else { 'Red' })
    }
}
if ($failed -gt 0) { Write-Host 'RECORDER COST: OVER THE LIMIT' -ForegroundColor Red; exit 1 }
Write-Host 'RECORDER COST: WITHIN THE LIMITS' -ForegroundColor Green
