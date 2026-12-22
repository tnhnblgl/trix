# A/B: the same clip, same build, played into a standalone window (A) and
# into a child of gpui's DirectComposition window (B).
$ErrorActionPreference = 'Stop'
$s = $PSScriptRoot
$clip = "$(Split-Path -Parent $PSScriptRoot)\gpui-library\target\release\clip.exe"
if (Get-Process LogonUI -ErrorAction SilentlyContinue) { 'SESSION LOCKED'; return }
function Pick($out) { ($out | Out-String) -split "`r?`n" | Where-Object { $_ -match '^(idle_|minimized_|working_set)' } }
'===== A: standalone video window ====='
$env:TRIX_VIDEO_TOPLEVEL = '1'
try { Pick (& "$s\measure-ui.ps1" -Exe $clip -OutPng "$s\video-toplevel.png" -SettleSec 5 -CpuSec 15) }
finally { Remove-Item Env:TRIX_VIDEO_TOPLEVEL -ErrorAction SilentlyContinue }
Start-Sleep -Seconds 3
'===== B: child of the gpui window ====='
Pick (& "$s\measure-ui.ps1" -Exe $clip -OutPng "$s\video-child.png" -SettleSec 5 -CpuSec 15)
"left: $(@(Get-Process clip -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $clip }).Count)"
