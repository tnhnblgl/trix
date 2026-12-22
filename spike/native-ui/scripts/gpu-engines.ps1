# While a program plays video, reports how busy each GPU engine is on its
# behalf, summed over its process tree. Video decoded by the GPU shows up as
# VideoDecode; a near-zero VideoDecode with high CPU means software decoding.
# Uses the WMI perf class: its property names are not localised, unlike
# Get-Counter paths on a Turkish Windows.
param(
  [Parameter(Mandatory = $true)][string]$Exe,
  [string[]]$ArgumentList = @(),
  [int]$WarmSec = 8,
  [int]$Samples = 6
)
$ErrorActionPreference = 'Stop'
if ($ArgumentList.Count -gt 0) { $p = Start-Process $Exe -ArgumentList $ArgumentList -PassThru } else { $p = Start-Process $Exe -PassThru }
try {
  Start-Sleep -Seconds $WarmSec
  $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId
  $tree = New-Object 'System.Collections.Generic.HashSet[int]'; [void]$tree.Add($p.Id)
  do { $grew = $false; foreach ($x in $all) { if ($tree.Contains([int]$x.ParentProcessId) -and $tree.Add([int]$x.ProcessId)) { $grew = $true } } } while ($grew)
  $sum = @{}
  for ($i = 0; $i -lt $Samples; $i++) {
    Start-Sleep -Seconds 1
    foreach ($e in Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine) {
      if ($e.Name -match '^pid_(\d+)_.*engtype_(.+)$' -and $tree.Contains([int]$Matches[1])) {
        $sum[$Matches[2]] = $sum[$Matches[2]] + [double]$e.UtilizationPercentage
      }
    }
  }
  "$([IO.Path]::GetFileName($Exe)): $($tree.Count) processes; average GPU engine use over $Samples s:"
  foreach ($k in ($sum.Keys | Sort-Object)) { "  {0,-14} {1,6:N1} %" -f $k, ($sum[$k] / $Samples) }
} finally {
  if (-not $p.HasExited) { [void]$p.CloseMainWindow(); if (-not $p.WaitForExit(5000)) { Stop-Process -Id $p.Id -Force } }
}
