# Second video round: the gpui page now hands Media Foundation a D3D11 device,
# and Edge's throwaway profile already exists, so its first-run work is done.
$ErrorActionPreference = 'Stop'
$s = $PSScriptRoot
$clip = "$(Split-Path -Parent $PSScriptRoot)\gpui-library\target\release\clip.exe"
$edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
$profileDir = Join-Path $s 'video-test\edge-profile'
$page = 'file:///' + ((Join-Path $s 'video-test\index.html') -replace '\\', '/')
$edgeArgs = @("--user-data-dir=`"$profileDir`"", "--app=$page", '--window-size=1180,760', '--no-first-run',
  '--no-default-browser-check', '--autoplay-policy=no-user-gesture-required', '--disable-background-mode',
  '--disable-features=msEdgeStartupBoost')
function Stop-TestEdge {
  Start-Sleep -Seconds 2
  $left = @(Get-CimInstance Win32_Process -Filter "Name='msedge.exe'" | Where-Object { $_.CommandLine -like "*$profileDir*" })
  foreach ($p in $left) { Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue }
}

if (Get-Process LogonUI -ErrorAction SilentlyContinue) { 'SESSION LOCKED'; return }
'===== gpui clip page: CPU ====='
& "$s\run-all.ps1" -Only video-gpui | Select-Object -Skip 1 | Where-Object { $_ -notmatch '=====' }
'===== gpui clip page: GPU engines ====='
& "$s\gpu-engines.ps1" -Exe $clip
Start-Sleep -Seconds 3
'===== Edge (warm profile): CPU ====='
& "$s\run-all.ps1" -Only video-edge | Where-Object { $_ -notmatch '=====' }
Stop-TestEdge
'===== Edge (warm profile): GPU engines ====='
try { & "$s\gpu-engines.ps1" -Exe $edge -ArgumentList $edgeArgs } finally { Stop-TestEdge }
'===== done ====='
