# Logs, once a second, the CPU cycles used by the touchpad test apps while they
# run. Stops 3 minutes after the last one closes, or after -TimeoutMin.
param([int]$TimeoutMin = 90, [Parameter(Mandatory = $true)][string]$Out,
  [string[]]$Names = @('data_table-after', 'data_table-no-touchpad-fix'))
$ErrorActionPreference = 'Stop'
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class TouchpadCycles {
  [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  [DllImport("kernel32.dll")] static extern bool QueryProcessCycleTime(IntPtr h, out ulong cycles);
  public static ulong Cycles(int pid) {
    IntPtr h = OpenProcess(0x1000, false, pid);
    if (h == IntPtr.Zero) return 0;
    ulong c; bool ok = QueryProcessCycleTime(h, out c); CloseHandle(h);
    return ok ? c : 0;
  }
}
"@
$inv = [Globalization.CultureInfo]::InvariantCulture
$names = $Names
$deadline = (Get-Date).AddMinutes($TimeoutMin)
$utf8 = New-Object System.Text.UTF8Encoding $false
[IO.File]::WriteAllText($Out, "time,process,pid,mcycles_per_s`n", $utf8)
$last = @{}
$seen = $false
$lastSeen = Get-Date
while ((Get-Date) -lt $deadline) {
  $procs = @(Get-Process -Name $names -ErrorAction SilentlyContinue)
  if ($procs.Count -gt 0) { $seen = $true; $lastSeen = Get-Date }
  elseif ($seen -and ((Get-Date) - $lastSeen).TotalMinutes -ge 3) { break }
  foreach ($p in $procs) {
    $now = [Diagnostics.Stopwatch]::GetTimestamp()
    $c = [TouchpadCycles]::Cycles($p.Id)
    if ($last.ContainsKey($p.Id)) {
      $prev = $last[$p.Id]
      $sec = ($now - $prev[1]) / [Diagnostics.Stopwatch]::Frequency
      $rate = ($c - $prev[0]) / 1e6 / $sec
      $line = [string]::Format($inv, "{0:HH:mm:ss},{1},{2},{3:F1}`n", (Get-Date), $p.ProcessName, $p.Id, $rate)
      [IO.File]::AppendAllText($Out, $line, $utf8)
    }
    $last[$p.Id] = @($c, $now)
  }
  Start-Sleep -Milliseconds 1000
}
"done" | Write-Output
