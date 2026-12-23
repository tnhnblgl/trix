<#
.SYNOPSIS
    Measures what the Trix window costs, and holds it against the limits in
    docs/superpowers/specs/2026-12-18-trix-native-app-design.md section 10.

.DESCRIPTION
    With a library of made-up clips and screenshots: how long the window takes to
    show them, with their pictures, how much memory it needs, also once somebody has
    scrolled through all of them, and how much work it does: while nobody touches it,
    on the screen and minimised, which is what a game pays for a window that was left
    open, while a clip plays, in the list and on its page, and on the other screens.

    The recorder runs beside it as a program of its own and is not counted:
    scripts\recorder-cost.ps1 measures that one.

    Everything runs in a scratch %APPDATA%. Do not use the computer while it
    runs. Takes about four minutes.

    Build first: powershell -File scripts\build-app.ps1

.PARAMETER Starts
    How often the window is opened to time it. The middle value counts.

.PARAMETER Picture
    Where to save what the window shows at the moment the clock is stopped. What it
    shows while the other screens are measured is saved beside that.
#>
[CmdletBinding()]
param(
    [string]$AppPath,
    [int]$Starts = 5,
    [int]$Seconds = 10,
    [int]$Count = 200,
    [int]$Shots = 60,
    [string]$OutFile,
    [string]$Picture
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
if (-not $AppPath) { $AppPath = Join-Path $RepoRoot 'target\app\Trix.exe' }
if (-not (Test-Path -LiteralPath $AppPath)) { throw "not built: $AppPath`nRun: powershell -File scripts\build-app.ps1" }
$AppPath = (Resolve-Path -LiteralPath $AppPath).ProviderPath
# Its window would clear away what the 1.x that is installed here has in %LOCALAPPDATA%.
if (-not (Test-Path -LiteralPath (Join-Path (Split-Path -Parent $AppPath) '.cargo-lock'))) {
    throw "$AppPath does not know that it is only being tried out.`nRun: powershell -File scripts\build-app.ps1"
}
if (Get-Process LogonUI -ErrorAction SilentlyContinue) { throw 'the screen is locked, so no window is drawn. Unlock it and run again.' }
$running = @(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Name -in 'trix', 'trix-daemon', 'trix-ui' })
if ($running.Count -gt 0) { throw "Trix is running (PID $($running.Id -join ', ')). Close it and run this again." }

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class WindowCost {
  [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr dc, uint flags);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hwnd, int command);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hwnd);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out RECT rect);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hwnd, uint message, IntPtr wide, IntPtr lng);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string name, string title);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
  delegate bool Each(IntPtr hwnd, IntPtr data);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each each, IntPtr data);
  [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
  [DllImport("kernel32.dll")] static extern bool QueryProcessCycleTime(IntPtr handle, out ulong cycles);
  public struct RECT { public int Left, Top, Right, Bottom; }

  // Finer than CPU time, and just that: Windows counts at the same speed (2.4 GHz here)
  // whatever the processor does. So the same work needs a third more of these on a small
  // core, and a tenth more on a day on which the processor is slower.
  public static ulong Cycles(int pid) {
    IntPtr handle = OpenProcess(0x1000, false, pid);
    if (handle == IntPtr.Zero) return 0;
    ulong cycles; bool ok = QueryProcessCycleTime(handle, out cycles); CloseHandle(handle);
    return ok ? cycles : 0;
  }

  [DllImport("kernel32.dll")] static extern IntPtr OpenThread(uint access, bool inherit, int tid);
  [DllImport("kernel32.dll")] static extern bool QueryThreadCycleTime(IntPtr handle, out ulong cycles);
  [DllImport("ntdll.dll")] static extern int NtQueryInformationThread(IntPtr handle, int what, out IntPtr value, int size, IntPtr got);

  // What every thread has used so far, by its number and the file its code is in. That
  // tells the threads of the graphics driver and of Windows' decoder from Trix's own.
  public static Dictionary<string, ulong> Threads(int pid) {
    var process = System.Diagnostics.Process.GetProcessById(pid);
    var used = new Dictionary<string, ulong>();
    foreach (System.Diagnostics.ProcessThread thread in process.Threads) {
      IntPtr handle = OpenThread(0x0040, false, thread.Id);
      if (handle == IntPtr.Zero) continue;
      ulong cycles; IntPtr start; string file = "";
      QueryThreadCycleTime(handle, out cycles);
      NtQueryInformationThread(handle, 9, out start, IntPtr.Size, IntPtr.Zero);
      CloseHandle(handle);
      foreach (System.Diagnostics.ProcessModule module in process.Modules) {
        long into = start.ToInt64() - module.BaseAddress.ToInt64();
        if (into >= 0 && into < module.ModuleMemorySize) file = module.FileName;
      }
      used[thread.Id + " " + file] = cycles;
    }
    return used;
  }

  public static void Press(IntPtr hwnd, int key) {
    PostMessageW(hwnd, 0x0100, (IntPtr)key, (IntPtr)1);
    PostMessageW(hwnd, 0x0101, (IntPtr)key, (IntPtr)0xC0000001L);
  }

  // Without the pointer.
  public static void Click(IntPtr hwnd, int x, int y) {
    IntPtr at = (IntPtr)(y << 16 | x & 0xFFFF);
    PostMessageW(hwnd, 0x0201, (IntPtr)1, at);
    PostMessageW(hwnd, 0x0202, IntPtr.Zero, at);
  }

  // One notch of the mouse wheel over the middle of the window. The pointer stays
  // where it is.
  public static void Turn(IntPtr hwnd, bool down) {
    RECT rect; GetWindowRect(hwnd, out rect);
    int x = (rect.Left + rect.Right) / 2, y = (rect.Top + rect.Bottom) / 2;
    PostMessageW(hwnd, 0x020A, (IntPtr)((down ? -120 : 120) << 16), (IntPtr)(y << 16 | x & 0xFFFF));
  }

  public static bool HasVideo(IntPtr hwnd) {
    IntPtr video = FindWindowExW(hwnd, IntPtr.Zero, "TrixVideo", null);
    return video != IntPtr.Zero && IsWindowVisible(video);
  }

  // Asked of Windows directly: Process.MainWindowHandle takes far longer, and
  // this is what the clock is waiting for.
  public static IntPtr Find(int pid) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((hwnd, data) => {
      uint owner; GetWindowThreadProcessId(hwnd, out owner);
      if (owner != pid || !IsWindowVisible(hwnd)) return true;
      RECT rect; GetWindowRect(hwnd, out rect);
      if (rect.Right - rect.Left < 400) return true;
      found = hwnd; return false;
    }, IntPtr.Zero);
    return found;
  }
}
"@
# Without this the pictures are scaled, and their size is not the window's.
$null = [WindowCost]::SetThreadDpiAwarenessContext([IntPtr]-4)

function Get-Image {
    param([IntPtr]$Hwnd)
    $rect = New-Object WindowCost+RECT
    $null = [WindowCost]::GetClientRect($Hwnd, [ref]$rect)
    $bitmap = New-Object System.Drawing.Bitmap $rect.Right, $rect.Bottom
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $dc = $graphics.GetHdc()
    $null = [WindowCost]::PrintWindow($Hwnd, $dc, 3)
    $graphics.ReleaseHdc($dc); $graphics.Dispose()
    $bitmap
}

# Whether the clips at the top of the list are there, every one with its picture.
# The pictures are sunsets, and no two lines of a sky have the same colour. The
# place of a picture that is still missing has one colour only.
function Test-Clips {
    param([IntPtr]$Hwnd, [string]$SaveTo)
    $bitmap = Get-Image $Hwnd
    $scale = [WindowCost]::GetDpiForWindow($Hwnd) / 96
    # Left and top of the latest clip and of the first row under it, at 100 %.
    $missing = foreach ($place in (60, 90), (60, 470), (344, 470), (628, 470), (911, 470)) {
        $colours = New-Object 'System.Collections.Generic.HashSet[int]'
        foreach ($down in 0..40) {
            $null = $colours.Add($bitmap.GetPixel([int]($place[0] * $scale), [int](($place[1] + $down) * $scale)).ToArgb())
        }
        if ($colours.Count -lt 8) { $place }
    }
    if ($SaveTo) { $bitmap.Save($SaveTo) }
    $bitmap.Dispose()
    -not $missing
}

function Open-Window {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $process = Start-Process -FilePath $AppPath -PassThru
    $hwnd = [IntPtr]::Zero
    while ($hwnd -eq [IntPtr]::Zero) {
        if ($process.HasExited) { throw "Trix ended with exit code $($process.ExitCode) instead of opening" }
        if ($clock.Elapsed.TotalSeconds -gt 20) { throw 'no window after 20 s' }
        $hwnd = [WindowCost]::Find($process.Id)
    }
    $visible = $clock.ElapsedMilliseconds
    while (-not (Test-Clips $hwnd)) {
        if ($clock.Elapsed.TotalSeconds -gt 25) { throw 'the clips do not show up' }
    }
    [PSCustomObject]@{ Process = $process; Hwnd = $hwnd; Visible = $visible; Content = $clock.ElapsedMilliseconds }
}

function Close-Window {
    param($Window)
    $null = $Window.Process.CloseMainWindow()
    if (-not $Window.Process.WaitForExit(5000)) { throw 'the window does not close' }
}

function Measure-Work {
    param($Window)
    $threads = [WindowCost]::Threads($Window.Process.Id)
    $before = [WindowCost]::Cycles($Window.Process.Id)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Seconds $Seconds
    $all = ([WindowCost]::Cycles($Window.Process.Id) - $before) / $clock.Elapsed.TotalSeconds / 1e6
    $driver = 0.0; $decoder = 0.0
    $now = [WindowCost]::Threads($Window.Process.Id)
    foreach ($thread in $now.Keys) {
        $was = 0; $null = $threads.TryGetValue($thread, [ref]$was)
        $used = ($now[$thread] - $was) / $clock.Elapsed.TotalSeconds / 1e6
        if ($thread -match '\\DriverStore\\') { $driver = [math]::Max($driver, $used) }
        if ($thread -match '\\msmpeg2vdec\.dll$') { $decoder += $used }
    }
    # The busiest thread of the graphics driver, and all of the decoder.
    [PSCustomObject]@{ All = [math]::Round($all, 1); Driver = $driver; Decoder = $decoder }
}

# A thread of the graphics driver works in every program with a Direct3D device, also in
# one that does nothing. NVIDIA's needs 1.1 to 2.9 of these, more on one day than on the
# next, and so does everything Windows does for a video. A limit cannot know that. So
# what is over its limit is held against what that needed at the same moment. For more
# devices than -Devices says, or for a driver that is kept busy, there is no allowance.
function Add-Rest {
    param([string]$What, $Window, [double]$Limit, [int]$Devices = 1)
    $work = Measure-Work $Window
    $own = $work.All - $Devices * [math]::Min($work.Driver, 3)
    Add-Row $What $work.All 'M cycles/s' $Limit ("{0:N1} without the graphics driver" -f $own) ($own -le 1 + $Devices / 2)
}

# Whatever the day, a clip costs 4.3 times what Windows' decoder needs in the list, and
# 5.8 to 6.1 times that on its page, where it is larger.
function Add-Playing {
    param([string]$What, $Window, [double]$Most)
    $work = Measure-Work $Window
    $times = if ($work.Decoder -gt 0) { $work.All / [math]::Min($work.Decoder, 70) } else { 99 }
    Add-Row $What $work.All 'M cycles/s' 350 ("{0:N1} times the decoder" -f $times) ($times -le $Most)
}

# The working set: that is what the 372-388 MB of the old window were. What it has
# asked for is more, about half of it by the graphics driver, and has no limit.
function Show-Memory {
    param($Window, [string]$When)
    $Window.Process.Refresh()
    $used = [math]::Round($Window.Process.WorkingSet64 / 1MB, 1)
    Write-Host ("  memory        {0:N1} MB, asked for {1:N1} MB: {2}" -f $used, ($Window.Process.PrivateMemorySize64 / 1MB), $When)
    $used
}

function Add-Memory {
    param($Window, [string]$When)
    Add-Row "memory, $When" (Show-Memory $Window $When) 'MB' 100
}

# Presses a key and waits until a video has begun to play.
function Start-Video {
    param($Window, [int]$Key, [string]$Name)
    [WindowCost]::Press($Window.Hwnd, $Key)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while (-not [WindowCost]::HasVideo($Window.Hwnd)) {
        if ($clock.Elapsed.TotalSeconds -gt 5) { throw 'the clip does not play' }
    }
    Write-Host ("  a clip plays  {0} ms after {1}" -f $clock.ElapsedMilliseconds, $Name)
    Start-Sleep -Seconds 2
}

# The graphics driver hands back what a video needed only after a while, and works for
# it. What stays is known once it is done.
function Wait-ForDriver { Start-Sleep -Seconds 15 }

function Get-Middle { param([double[]]$Values) @($Values | Sort-Object)[[int][math]::Floor(($Values.Count - 1) / 2)] }

$script:Rows = New-Object System.Collections.Generic.List[object]
# Written down at once: what has been measured is not lost if something breaks off later.
function Add-Row {
    param([string]$What, [double]$Value, [string]$Unit, [double]$Limit, [string]$That, [bool]$IsUsual)
    $row = [PSCustomObject]@{ What = $What; Value = $Value; Unit = $Unit; Limit = $Limit; That = $That; Kept = ($Value -le $Limit -or $IsUsual) }
    $script:Rows.Add($row)
    if ($Unit -ne 'MB') { Write-Host ("  {0,-13} {1:N1} {2}{3}" -f $What, $Value, $Unit, $(if ($That) { ", $That" })) }
    if ($OutFile) { $row | ConvertTo-Json -Compress | Out-File -FilePath $OutFile -Append -Encoding utf8 }
}

$scratch = Join-Path $env:TEMP "trix-window-cost-$PID"
$clips = Join-Path $scratch 'clips'
New-Item -ItemType Directory -Force (Join-Path $scratch 'trix') | Out-Null
& (Join-Path $PSScriptRoot 'sample-library.ps1') -Folder $clips -Count $Count -PerDay 5 -LongFirst -Shots $Shots
@"
clip_dir = '$clips'
clip_hotkey = "ctrl+alt+shift+f9"
screenshot_hotkey = "ctrl+alt+shift+f8"
clip_sound = false
screenshot_sound = false
discord_presence = false
check_for_updates = false
"@ | Out-File -FilePath (Join-Path $scratch 'trix\config.toml') -Encoding utf8

$before = $env:APPDATA
$recorder = $null; $window = $null
try {
    $env:APPDATA = $scratch
    $recorder = Start-Process -FilePath $AppPath -ArgumentList '--background' -PassThru -WindowStyle Hidden
    # Once for nothing: Windows looks a new program over before it runs.
    $window = Open-Window; Start-Sleep -Seconds 1; Close-Window $window
    $opened = @(foreach ($i in 1..$Starts) {
            $window = Open-Window; Start-Sleep -Milliseconds 500; Close-Window $window
            $window
        })
    Write-Host ("  window after {0} ms" -f (($opened | ForEach-Object Visible) -join ', '))
    Write-Host ("  clips after  {0} ms" -f (($opened | ForEach-Object Content) -join ', '))
    Add-Row 'start to the clips' (Get-Middle @($opened | ForEach-Object Content)) 'ms' 500

    $window = Open-Window
    if ($Picture) { $null = Test-Clips $window.Hwnd $Picture }
    Start-Sleep -Seconds 8
    Add-Memory $window 'just opened'
    Add-Rest 'nobody touches it' $window 4
    $null = [WindowCost]::ShowWindow($window.Hwnd, 6)
    Start-Sleep -Seconds 3
    if (-not [WindowCost]::IsIconic($window.Hwnd)) { throw 'the window does not minimise' }
    Add-Rest 'minimised' $window 4
    $null = [WindowCost]::ShowWindow($window.Hwnd, 9)
    Start-Sleep -Seconds 1

    # Page Down until the end, and back to the top.
    foreach ($page in 1..($Count / 5)) { [WindowCost]::Press($window.Hwnd, 0x22); Start-Sleep -Milliseconds 100 }
    [WindowCost]::Press($window.Hwnd, 0x24)
    Start-Sleep -Seconds 3
    Add-Memory $window 'after all clips'
    # Down for a second, up for a second, and so on. Every notch is a new picture.
    $start = [WindowCost]::Cycles($window.Process.Id); $notches = 0
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($clock.Elapsed.TotalSeconds -lt 6) {
        [WindowCost]::Turn($window.Hwnd, [math]::Floor($clock.Elapsed.TotalSeconds) % 2 -eq 0)
        $notches++; Start-Sleep -Milliseconds 15
    }
    $cost = ([WindowCost]::Cycles($window.Process.Id) - $start) / 1e6
    Write-Host ("  scrolling     {0:N1} M cycles a notch, {1:N0} M cycles/s" -f ($cost / $notches), ($cost / $clock.Elapsed.TotalSeconds))
    [WindowCost]::Press($window.Hwnd, 0x24)
    Start-Sleep -Seconds 1
    [WindowCost]::Press($window.Hwnd, 0x27)
    Start-Video $window 0x20 'Space'
    Add-Playing 'a clip plays in the list' $window 4.8
    if (-not [WindowCost]::HasVideo($window.Hwnd)) { throw 'the clip has stopped meanwhile' }
    $null = Show-Memory $window 'a clip plays'
    [WindowCost]::Press($window.Hwnd, 0x1B)
    Wait-ForDriver
    Add-Memory $window 'after playing'
    Add-Rest 'nobody touches it, after playing' $window 4

    # There it plays once, so this has to be the newest one, which is long.
    [WindowCost]::Press($window.Hwnd, 0x24)
    Start-Video $window 0x0D 'Enter'
    Add-Playing 'a clip plays on its page' $window 6.6
    if (-not [WindowCost]::HasVideo($window.Hwnd)) { throw 'the page is gone' }
    $null = Show-Memory $window 'a clip plays on its page'
    [WindowCost]::Press($window.Hwnd, 0x20)
    Wait-ForDriver
    # An open video is a second Direct3D device.
    Add-Rest 'it is paused there' $window 6.5 -Devices 2
    # How it is left behind a game more often than not.
    $null = [WindowCost]::ShowWindow($window.Hwnd, 6)
    Wait-ForDriver
    Add-Memory $window 'minimised, with a clip open'
    Add-Rest 'minimised, with a clip open' $window 4
    $null = [WindowCost]::ShowWindow($window.Hwnd, 9)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while (-not [WindowCost]::HasVideo($window.Hwnd)) { if ($clock.Elapsed.TotalSeconds -gt 5) { throw 'the clip is not back' } }
    Write-Host ("  the clip is back {0} ms after the window" -f $clock.ElapsedMilliseconds)
    [WindowCost]::Press($window.Hwnd, 0x1B)
    Wait-ForDriver
    Add-Memory $window 'after the page'

    # The other screens, by where their tabs are at 100 %.
    $scale = [WindowCost]::GetDpiForWindow($window.Hwnd) / 96
    function Open-Tab {
        param([int]$X)
        [WindowCost]::Click($window.Hwnd, [int]($X * $scale), [int](24 * $scale))
        Start-Sleep -Seconds 1
    }
    function Save-View {
        param([string]$Name)
        if (-not $Picture) { return }
        $bitmap = Get-Image $window.Hwnd
        $bitmap.Save([System.IO.Path]::ChangeExtension($Picture, "$Name.png")); $bitmap.Dispose()
    }
    Open-Tab 168
    foreach ($page in 1..($Shots / 5)) { [WindowCost]::Press($window.Hwnd, 0x22); Start-Sleep -Milliseconds 100 }
    [WindowCost]::Press($window.Hwnd, 0x24)
    Wait-ForDriver
    Save-View 'shots'
    Add-Memory $window 'after all screenshots'
    [WindowCost]::Press($window.Hwnd, 0x0D)
    Start-Sleep -Seconds 2
    Save-View 'shot'
    Add-Rest 'a screenshot is open' $window 4
    $null = Show-Memory $window 'a screenshot is open'
    Open-Tab 233
    Save-View 'settings'
    Add-Rest 'the settings, nobody touches them' $window 4
    # One page on is the level of the microphone, which moves.
    [WindowCost]::Press($window.Hwnd, 0x22)
    Start-Sleep -Seconds 1
    Save-View 'microphone'
    Write-Host ("  the level of the microphone: {0} M cycles/s" -f (Measure-Work $window).All)
    Add-Memory $window 'after the settings'
    Close-Window $window
}
finally {
    foreach ($process in @($(if ($window) { $window.Process }), $recorder)) {
        if ($process -and -not $process.HasExited) { $process.Kill(); $null = $process.WaitForExit(5000) }
    }
    $env:APPDATA = $before
    Remove-Item -Recurse -Force $scratch -ErrorAction SilentlyContinue
}

$script:Rows | Format-Table What, Value, Unit, Limit, That, Kept -AutoSize | Out-String -Width 140
foreach ($row in $script:Rows | Where-Object { $_.Kept -and $_.Value -gt $_.Limit }) {
    Write-Host "  over its limit, but not because of Trix: $($row.What), $($row.That)" -ForegroundColor Yellow
}
if (@($script:Rows | Where-Object { -not $_.Kept }).Count -gt 0) {
    Write-Host 'WINDOW COST: OVER THE LIMIT' -ForegroundColor Red
    exit 1
}
Write-Host 'WINDOW COST: WITHIN THE LIMITS' -ForegroundColor Green
