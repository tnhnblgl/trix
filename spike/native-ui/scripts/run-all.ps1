# Runs the Phase 0 measurements one after another, so no two candidates ever
# compete for the machine. Each step is isolated: one failing does not stop the rest.
param([string[]]$Only = @())
$ErrorActionPreference = 'Stop'
$s = $PSScriptRoot
$spike = Split-Path -Parent $PSScriptRoot

$steps = [ordered]@{
  'gpui-patched' = { & "$s\measure-ui.ps1" -Exe "$spike\gpui-library\target\release\spike-gpui-library.exe" -OutPng "$s\gpui-library.png" }
  'gpui-stock'   = { & "$s\measure-ui.ps1" -Exe "$s\spike-gpui-library-stock.exe" -OutPng "$s\gpui-library-stock.png" }
  'tauri'        = { & "$s\baseline-with-daemon.ps1" }
  'slint'        = { & "$s\measure-ui.ps1" -Exe "$spike\slint-library\target\release\spike-slint-library.exe" -OutPng "$s\slint-library.png" }
  # Slint's Skia renderer, built into its own target folder; the variable makes
  # Slint pick it over FemtoVG.
  'slint-skia'   = {
    $env:SLINT_BACKEND = 'winit-skia'
    try { & "$s\measure-ui.ps1" -Exe "$spike\slint-library\target-skia\release\spike-slint-library.exe" -OutPng "$s\slint-skia.png" }
    finally { Remove-Item Env:SLINT_BACKEND -ErrorAction SilentlyContinue }
  }
  'video-gpui'   = { & "$s\measure-ui.ps1" -Exe "$spike\gpui-library\target\release\clip.exe" -OutPng "$s\video-gpui.png" -ScreenGrab -SettleSec 6 }
  'video-edge'   = { & "$s\video-edge.ps1" }
}

if (Get-Process LogonUI -ErrorAction SilentlyContinue) { 'SESSION LOCKED - nothing measured'; return }
foreach ($name in $steps.Keys) {
  if ($Only.Count -gt 0 -and $Only -notcontains $name) { continue }
  "===== $name ====="
  try { & $steps[$name] } catch { "FAILED: $($_.Exception.Message)" }
  $left = @(Get-Process spike-gpui-library, spike-slint-library, clip, trix-ui, trix-daemon -ErrorAction SilentlyContinue)
  if ($left.Count -gt 0) { "WARNING leftover: $($left.ProcessName -join ', ')" }
  Start-Sleep -Seconds 3
}
"===== done ====="
