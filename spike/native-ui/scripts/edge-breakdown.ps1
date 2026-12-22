# CPU cycles per Edge process type while the test clip plays, so the cost of
# the video (GPU process + page renderer, which WebView2 runs too) can be told
# apart from the browser's own background work in a throwaway profile.
$ErrorActionPreference = 'Stop'
$s = $PSScriptRoot
$edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
$profileDir = Join-Path $s 'video-test\edge-profile'
$page = 'file:///' + ((Join-Path $s 'video-test\index.html') -replace '\\', '/')
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Cyc {
  [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint a, bool i, int p);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  [DllImport("kernel32.dll")] static extern bool QueryProcessCycleTime(IntPtr h, out ulong c);
  public static ulong Of(int pid) { IntPtr h = OpenProcess(0x1000, false, pid); if (h == IntPtr.Zero) return 0;
    ulong c; bool ok = QueryProcessCycleTime(h, out c); CloseHandle(h); return ok ? c : 0; }
}
'@
function Get-Profile { @(Get-CimInstance Win32_Process -Filter "Name='msedge.exe'" | Where-Object { $_.CommandLine -like "*$profileDir*" }) }
function Kind($cmd) {
  if ($cmd -match '--type=([\w-]+)') {
    $t = $Matches[1]
    if ($t -eq 'utility' -and $cmd -match '--utility-sub-type=([\w.]+)') { return "utility:$($Matches[1])" }
    return $t
  }
  return 'browser'
}
if (Get-Process LogonUI -ErrorAction SilentlyContinue) { 'SESSION LOCKED'; return }
$p = Start-Process $edge -ArgumentList "--user-data-dir=`"$profileDir`"", "--app=$page", '--window-size=1180,760',
  '--no-first-run', '--no-default-browser-check', '--autoplay-policy=no-user-gesture-required',
  '--disable-background-mode', '--disable-features=msEdgeStartupBoost' -PassThru
try {
  Start-Sleep -Seconds 10
  $procs = Get-Profile
  $before = @{}; foreach ($x in $procs) { $before[[int]$x.ProcessId] = [Cyc]::Of([int]$x.ProcessId) }
  $sec = 15
  Start-Sleep -Seconds $sec
  $rows = foreach ($x in $procs) {
    $id = [int]$x.ProcessId
    [pscustomobject]@{ kind = (Kind $x.CommandLine); mcycles_per_s = [math]::Round(([double][Cyc]::Of($id) - $before[$id]) / $sec / 1e6, 1) }
  }
  $rows | Group-Object kind | ForEach-Object {
    [pscustomobject]@{ kind = $_.Name; processes = $_.Count; mcycles_per_s = [math]::Round(($_.Group | Measure-Object mcycles_per_s -Sum).Sum, 1) }
  } | Sort-Object mcycles_per_s -Descending | Format-Table -AutoSize | Out-String -Width 120
  "total: $([math]::Round(($rows | Measure-Object mcycles_per_s -Sum).Sum, 1)) Mcycles/s over $($rows.Count) processes"
} finally {
  foreach ($x in Get-Profile) { Stop-Process -Id $x.ProcessId -Force -ErrorAction SilentlyContinue }
}
