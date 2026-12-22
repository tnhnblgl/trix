# Measures the installed Tauri UI on its real library screen: the daemon has to
# be running for the UI to list clips, so start it first, measure, then shut it
# down over the control pipe the same way the app's own Quit does.
param(
  [string]$Install = "$env:USERPROFILE\Desktop\trixapp",
  [string]$OutPng = "$PSScriptRoot\baseline-tauri-library.png"
)
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path

function Test-Pipe { [System.IO.Directory]::GetFiles('\\.\pipe\') -contains '\\.\pipe\trix-control' }

if (Test-Pipe) { throw 'a Trix daemon is already running; not touching it' }
$daemon = Start-Process -FilePath (Join-Path $Install 'trix-daemon.exe') -WorkingDirectory $Install -PassThru
$sw = [Diagnostics.Stopwatch]::StartNew()
while (-not (Test-Pipe)) {
  if ($sw.ElapsedMilliseconds -gt 15000) { throw 'daemon pipe did not appear within 15 s' }
  Start-Sleep -Milliseconds 100
}
"daemon up after $($sw.ElapsedMilliseconds) ms (pid $($daemon.Id))"

try {
  & (Join-Path $here 'measure-ui.ps1') -Exe (Join-Path $Install 'trix-ui.exe') -OutPng $OutPng -Names trix-ui, msedgewebview2
}
finally {
  $client = New-Object System.IO.Pipes.NamedPipeClientStream('.', 'trix-control', [System.IO.Pipes.PipeDirection]::InOut)
  $client.Connect(5000)
  $writer = New-Object System.IO.StreamWriter($client)
  $reader = New-Object System.IO.StreamReader($client)
  $writer.AutoFlush = $true
  $writer.WriteLine('{"id":1,"cmd":"shutdown"}')
  "shutdown reply: $($reader.ReadLine())"
  $client.Dispose()
  if (-not $daemon.WaitForExit(10000)) { "daemon still running after 10 s" } else { "daemon exited" }
  $left = @(Get-Process trix-ui, trix-daemon -ErrorAction SilentlyContinue)
  "leftover trix processes: $($left.Count)"
}
