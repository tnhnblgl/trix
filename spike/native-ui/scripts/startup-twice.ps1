# Launches each UI twice in a row and reports only startup times. A slow
# first launch and fast second one points at a one-time cost (an antivirus
# scan of a freshly built exe, cold file cache) rather than the toolkit.
$ErrorActionPreference = 'Stop'
$s = $PSScriptRoot
$spike = Split-Path -Parent $PSScriptRoot
$apps = [ordered]@{
  gpui  = "$spike\gpui-library\target\release\spike-gpui-library.exe"
  slint = "$spike\slint-library\target\release\spike-slint-library.exe"
}
if (Get-Process LogonUI -ErrorAction SilentlyContinue) { 'SESSION LOCKED'; return }
foreach ($name in $apps.Keys) {
  foreach ($run in 1, 2) {
    $out = & "$s\measure-ui.ps1" -Exe $apps[$name] -OutPng "$s\startup-$name-$run.png" -SettleSec 1 -CpuSec 1 | Out-String
    $w = if ($out -match 'window_ms\s+:\s+(\d+)') { $Matches[1] } else { '?' }
    $c = if ($out -match 'content_ms\s+:\s+(-?\d+)') { $Matches[1] } else { '?' }
    "{0,-6} run {1}: window {2} ms, content {3} ms" -f $name, $run, $w, $c
    Start-Sleep -Seconds 4
  }
}
