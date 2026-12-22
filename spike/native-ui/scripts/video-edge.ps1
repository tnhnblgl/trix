# Plays the test clip in Edge's engine (what WebView2 runs) in a throwaway
# profile, measures it like every other candidate, then closes only that
# profile's processes. The user's own Edge is never touched.
$ErrorActionPreference = 'Stop'
$s = $PSScriptRoot
$edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
$profileDir = Join-Path $s 'video-test\edge-profile'
$page = 'file:///' + ((Join-Path $s 'video-test\index.html') -replace '\\', '/')

function Get-ProfileProcesses {
  @(Get-CimInstance Win32_Process -Filter "Name='msedge.exe'" | Where-Object { $_.CommandLine -like "*$profileDir*" })
}

try {
  & "$s\measure-ui.ps1" -Exe $edge -OutPng "$s\video-edge.png" -Names msedge -ScreenGrab -SettleSec 6 `
    -ArgumentList "--user-data-dir=`"$profileDir`"", "--app=$page", '--window-size=1180,760', `
      '--no-first-run', '--no-default-browser-check', '--autoplay-policy=no-user-gesture-required', `
      '--disable-background-mode', '--disable-features=msEdgeStartupBoost'
} finally {
  Start-Sleep -Seconds 2
  $left = Get-ProfileProcesses
  foreach ($p in $left) { Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue }
  "test-profile processes stopped: $($left.Count)"
}
