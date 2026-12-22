# Measures one desktop UI the same way for every candidate:
#   time to a visible window, time to first painted content, memory of the UI's
#   own process tree after it settles, idle CPU, and a screenshot of the window.
# Usage: measure-ui.ps1 -Exe <path> -OutPng <path> [-Names trix-ui,msedgewebview2] [-Keep]
#        [-ArgumentList '--flag', 'x'] [-ScreenGrab]
# -ScreenGrab photographs the screen instead of asking the window to print
# itself, for content PrintWindow cannot see (video in a child window).
param(
  [Parameter(Mandatory = $true)][string]$Exe,
  [Parameter(Mandatory = $true)][string]$OutPng,
  [string[]]$Names = @(),
  [string[]]$ArgumentList = @(),
  [int]$SettleSec = 8,
  [int]$CpuSec = 20,
  [switch]$ScreenGrab,
  [switch]$Keep
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class MeasureWin {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  [DllImport("kernel32.dll")] static extern bool QueryProcessCycleTime(IntPtr h, out ulong cycles);
  // CPU cycles the process has used. Unlike CPU time this does not grow when
  // Windows moves a background process to a slow efficiency core.
  public static ulong Cycles(int pid) {
    IntPtr h = OpenProcess(0x1000, false, pid); // PROCESS_QUERY_LIMITED_INFORMATION
    if (h == IntPtr.Zero) return 0;
    ulong c; bool ok = QueryProcessCycleTime(h, out c); CloseHandle(h);
    return ok ? c : 0;
  }
  // The process's largest visible top-level window. MainWindowHandle can name
  // a small helper window that some frameworks show for a moment at startup.
  public static IntPtr Largest(uint pid) {
    IntPtr best = IntPtr.Zero; long bestArea = 0;
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid && IsWindowVisible(h)) {
        RECT r; GetWindowRect(h, out r);
        long a = (long)(r.R - r.L) * (r.B - r.T);
        if (r.R - r.L >= 300 && r.B - r.T >= 200 && a > bestArea) { best = h; bestArea = a; }
      }
      return true;
    }, IntPtr.Zero);
    return best;
  }
}
"@
[MeasureWin]::SetProcessDPIAware() | Out-Null

$exeName = [IO.Path]::GetFileNameWithoutExtension($Exe)
if ($Names.Count -eq 0) { $Names = @($exeName) }

function Get-TreeIds([int]$rootId) {
  $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId
  $set = New-Object 'System.Collections.Generic.HashSet[int]'
  [void]$set.Add($rootId)
  $changed = $true
  while ($changed) {
    $changed = $false
    foreach ($p in $all) {
      if ($set.Contains([int]$p.ParentProcessId) -and -not $set.Contains([int]$p.ProcessId)) {
        [void]$set.Add([int]$p.ProcessId); $changed = $true
      }
    }
  }
  # The comma keeps PowerShell from unrolling a one-element set into a bare int.
  return ,$set
}

function Grab([IntPtr]$hwnd) {
  $r = New-Object MeasureWin+RECT
  [MeasureWin]::GetWindowRect($hwnd, [ref]$r) | Out-Null
  $w = $r.R - $r.L; $h = $r.B - $r.T
  if ($w -lt 100 -or $h -lt 100) { return $null }
  # PrintWindow with PW_RENDERFULLCONTENT (2) asks DWM for the window's own
  # surface, so the capture is right even when another window covers it --
  # a screen grab of the window's rectangle photographs whatever is on top.
  $bmp = New-Object System.Drawing.Bitmap $w, $h
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $hdc = $g.GetHdc()
  $ok = [MeasureWin]::PrintWindow($hwnd, $hdc, 2)
  $g.ReleaseHdc($hdc)
  $g.Dispose()
  if (-not $ok) { $bmp.Dispose(); return $null }
  return $bmp
}

function Spread($bmp) {
  $w = $bmp.Width; $h = $bmp.Height; $min = 999; $max = -1
  for ($y = [int]($h * 0.15); $y -lt $h * 0.9; $y += [int]($h / 14)) {
    for ($x = [int]($w * 0.1); $x -lt $w * 0.95; $x += [int]($w / 16)) {
      $c = $bmp.GetPixel($x, $y)
      $l = ($c.R * 299 + $c.G * 587 + $c.B * 114) / 1000
      if ($l -lt $min) { $min = $l }; if ($l -gt $max) { $max = $l }
    }
  }
  return $max - $min
}

$sw = [Diagnostics.Stopwatch]::StartNew()
if ($ArgumentList.Count -gt 0) {
  $proc = Start-Process -FilePath $Exe -ArgumentList $ArgumentList -WorkingDirectory (Split-Path $Exe) -PassThru
} else {
  $proc = Start-Process -FilePath $Exe -WorkingDirectory (Split-Path $Exe) -PassThru
}
$hwnd = [IntPtr]::Zero
while ($sw.ElapsedMilliseconds -lt 20000) {
  $hwnd = [MeasureWin]::Largest([uint32]$proc.Id)
  if ($hwnd -ne [IntPtr]::Zero) { break }
  Start-Sleep -Milliseconds 10
}
$tWindow = $sw.ElapsedMilliseconds
if ($hwnd -eq [IntPtr]::Zero) { throw "no visible window within 20 s" }

$tContent = -1
while ($sw.ElapsedMilliseconds -lt 25000) {
  $h = [MeasureWin]::Largest([uint32]$proc.Id)
  if ($h -ne [IntPtr]::Zero) { $hwnd = $h }
  $bmp = Grab $hwnd
  if ($bmp) { $s = Spread $bmp; $bmp.Dispose(); if ($s -gt 40) { $tContent = $sw.ElapsedMilliseconds; break } }
  Start-Sleep -Milliseconds 20
}

Start-Sleep -Seconds $SettleSec
$tree = Get-TreeIds $proc.Id
$procs = @(Get-Process | Where-Object { $tree.Contains($_.Id) -and ($Names -contains $_.ProcessName) })
# Which GPU's user-mode driver the UI loaded: on a hybrid laptop a UI that
# wakes the discrete GPU costs battery the integrated one would not.
$drivers = @{ 'nvwgf2umx' = 'NVIDIA D3D'; 'nvoglv64' = 'NVIDIA OpenGL'; 'nvldumdx' = 'NVIDIA D3D';
  'igd10iumd64' = 'Intel D3D11'; 'igd12umd64' = 'Intel D3D12'; 'ig9icd64' = 'Intel OpenGL'; 'igxelpicd64' = 'Intel OpenGL' }
$gpu = @(foreach ($p in $procs) {
  try { foreach ($m in $p.Modules) { $n = [IO.Path]::GetFileNameWithoutExtension($m.ModuleName).ToLower(); if ($drivers.ContainsKey($n)) { $drivers[$n] } } } catch {}
}) | Sort-Object -Unique
$gpuText = if ($gpu.Count -gt 0) { $gpu -join ', ' } else { 'none found' }
$ws = [math]::Round((($procs | Measure-Object WorkingSet64 -Sum).Sum) / 1MB, 1)
$priv = [math]::Round((($procs | Measure-Object PrivateMemorySize64 -Sum).Sum) / 1MB, 1)

function Measure-Cpu($procs, [int]$seconds) {
  $t0 = ($procs | ForEach-Object { $_.Refresh(); $_.TotalProcessorTime.TotalMilliseconds } | Measure-Object -Sum).Sum
  $k0 = [double]0; foreach ($p in $procs) { $k0 += [MeasureWin]::Cycles($p.Id) }
  Start-Sleep -Seconds $seconds
  $t1 = ($procs | ForEach-Object { $_.Refresh(); $_.TotalProcessorTime.TotalMilliseconds } | Measure-Object -Sum).Sum
  $k1 = [double]0; foreach ($p in $procs) { $k1 += [MeasureWin]::Cycles($p.Id) }
  return [pscustomobject]@{
    ms = [math]::Round(($t1 - $t0) / $seconds, 2)
    mcycles = [math]::Round(($k1 - $k0) / $seconds / 1e6, 1)
  }
}

$wasForeground = ([MeasureWin]::GetForegroundWindow() -eq $hwnd)
$idle = Measure-Cpu $procs $CpuSec

$h = [MeasureWin]::Largest([uint32]$proc.Id)
if ($h -ne [IntPtr]::Zero) { $hwnd = $h }
[MeasureWin]::SetForegroundWindow($hwnd) | Out-Null
Start-Sleep -Milliseconds 400
if ($ScreenGrab) {
  $r = New-Object MeasureWin+RECT
  [MeasureWin]::GetWindowRect($hwnd, [ref]$r) | Out-Null
  $bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($r.L, $r.T, 0, 0, $bmp.Size)
  $g.Dispose()
} else {
  $bmp = Grab $hwnd
}
if ($bmp) { $bmp.Save($OutPng, [System.Drawing.Imaging.ImageFormat]::Png); $shot = "$($bmp.Width)x$($bmp.Height)"; $bmp.Dispose() } else { $shot = 'none' }

# The state that matters while gaming: the window minimised.
[MeasureWin]::ShowWindow($hwnd, 6) | Out-Null   # SW_MINIMIZE
Start-Sleep -Seconds 3
$min = Measure-Cpu $procs $CpuSec

$exeMb = [math]::Round((Get-Item $Exe).Length / 1MB, 2)
[pscustomobject]@{
  exe = $exeName; exe_mb = $exeMb; window_ms = $tWindow; content_ms = $tContent
  processes = $procs.Count; working_set_mb = $ws; private_mb = $priv; gpu_driver = $gpuText
  idle_cpu_ms_per_s = $idle.ms; idle_mcycles_per_s = $idle.mcycles; idle_was_foreground = $wasForeground
  minimized_cpu_ms_per_s = $min.ms; minimized_mcycles_per_s = $min.mcycles; screenshot = $shot
} | Format-List | Out-String -Width 200

if (-not $Keep) {
  $proc.CloseMainWindow() | Out-Null
  if (-not $proc.WaitForExit(5000)) { Stop-Process -Id $proc.Id -Force }
  "closed $exeName"
}
