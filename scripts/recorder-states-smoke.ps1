<#
.SYNOPSIS
    Gate for 2.0 step 1: the recorder says when it is not recording, and goes
    back to recording by itself.

.DESCRIPTION
    Starts the real trix-daemon.exe twice and puts real obstacles in its way: a
    monitor that is not there, a `trix-cli replay` that holds the recording slot, a
    clips folder that cannot be created. `status` has to name each one, and the
    recording has to come back without another `arm`, unless it was paused.

    Not here, because only a person can do it: changing the resolution,
    restarting the graphics driver, unplugging a monitor.

    Everything runs in a scratch %APPDATA% with a scratch clips folder, and no
    clip is saved. One Windows notification ("Trix is not recording") shows up on
    purpose. Takes about a minute.

    Requires a freshly built workspace:
        cargo build --release --workspace

.PARAMETER DaemonArgs
    What the recorder is started with. `--background` with Trix.exe, which is
    also the window.
#>
[CmdletBinding()]
param(
    [string]$DaemonPath,
    [string[]]$DaemonArgs = @(),
    [string]$CliPath
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
if (-not $DaemonPath) { $DaemonPath = Join-Path $RepoRoot 'target\release\trix-daemon.exe' }
if (-not $CliPath) { $CliPath = Join-Path $RepoRoot 'target\release\trix-cli.exe' }

# `recorder.rs`: the wait before a failed recording is tried again.
$FirstRetrySeconds = 10

# --- Freshness ----------------------------------------------------------------
# Taken from protocol-smoke.ps1 by AST, like in the other gates, so that they
# all mean the same by "fresh".

$smoke = Join-Path $PSScriptRoot 'protocol-smoke.ps1'
$ast = [System.Management.Automation.Language.Parser]::ParseFile($smoke, [ref]$null, [ref]$null)
$fn = $ast.FindAll({ param($n)
    $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
    $n.Name -eq 'Get-NewestSourceFile' }, $true) | Select-Object -First 1
if (-not $fn) { throw 'Get-NewestSourceFile not found in protocol-smoke.ps1' }
. ([scriptblock]::Create($fn.Extent.Text))

foreach ($exe in @($DaemonPath, $CliPath)) {
    if (-not (Test-Path -LiteralPath $exe)) { throw "not built: $exe`nRun: cargo build --release --workspace" }
}
$newestSource = Get-NewestSourceFile -RepoRoot $RepoRoot
if ((Get-Item -LiteralPath $DaemonPath).LastWriteTime -lt $newestSource.LastWriteTime) {
    throw "$(Split-Path -Leaf $DaemonPath) is older than $($newestSource.Name). Build it again."
}
# Refused rather than killed: it may be recording for someone.
$running = @(Get-Process -Name 'Trix', 'trix-daemon', 'trix-cli' -ErrorAction SilentlyContinue)
if ($running.Count -gt 0) { throw "Trix is already running (PID $($running.Id -join ', ')). Close it and run this again." }

# --- Checks -------------------------------------------------------------------

$script:Failed = 0
$script:Passed = 0
function Check {
    param([Parameter(Mandatory)][string]$Name, [Parameter(Mandatory)][bool]$Condition, [string]$Detail = '')
    if ($Condition) {
        $script:Passed++
        Write-Host "  [PASS] $Name" -ForegroundColor Green
    } else {
        $script:Failed++
        Write-Host "  [FAIL] $Name$(if ($Detail) { " -- $Detail" })" -ForegroundColor Red
    }
}

# --- The daemon and its pipe --------------------------------------------------

Add-Type -Namespace TrixGate -Name Native -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode)]
public static extern IntPtr FindWindowW(string className, string title);
[DllImport("user32.dll")]
public static extern bool PostMessageW(IntPtr hwnd, uint message, IntPtr wparam, IntPtr lparam);
'@
$WM_CLOSE = 0x0010

# What the daemon has said about recording without being asked, as "armed" or
# "-> not_recording (busy)".
$script:Events = New-Object System.Collections.Generic.List[string]
$script:NextId = 1

# The next line from the daemon, or $null once it has closed the pipe.
function Receive-Message {
    param($Conn, [int]$TimeoutMs = 60000)
    $task = $Conn.Reader.ReadLineAsync()
    if (-not $task.Wait($TimeoutMs)) { throw "nothing came from the daemon for $TimeoutMs ms" }
    if ($null -eq $task.Result) { return $null }
    $message = $task.Result | ConvertFrom-Json
    if ($message.PSObject.Properties['event']) {
        if ($message.event -in 'armed', 'disarmed', 'restarted') { $script:Events.Add($message.event) }
        if ($message.event -eq 'state_changed') {
            $problem = $message.data.problem
            $script:Events.Add("-> $($message.data.state)$(if ($problem) { " ($($problem.reason))" })")
        }
    }
    $message
}

function Send-Command {
    param($Conn, [string]$Cmd, [hashtable]$Arguments = @{})
    $id = $script:NextId++
    $request = @{ id = $id; cmd = $Cmd } + $Arguments
    $Conn.Writer.Write(($request | ConvertTo-Json -Compress -Depth 5) + "`n")
    while ($true) {
        $message = Receive-Message $Conn
        if ($null -eq $message) { throw "the daemon closed the pipe instead of answering $Cmd" }
        if ($message.PSObject.Properties['id'] -and $message.id -eq $id) { return $message }
    }
}

function Get-Error { param($Response) if ($Response.ok) { '(it worked)' } else { $Response.error } }

# Asks for the state until it is the wanted one, and returns the last answer.
function Wait-ForState {
    param($Conn, [string]$State, [double]$Seconds)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        $status = (Send-Command $Conn 'status').data
        if ($status.state -eq $State -or $clock.Elapsed.TotalSeconds -ge $Seconds) { return $status }
        Start-Sleep -Milliseconds 100
    }
}

function Get-Reason { param($Status) if ($Status.problem) { $Status.problem.reason } else { '(none)' } }

# The events up to and including $Last, which are then forgotten. An event can
# come a moment after the first answer that shows the same thing.
function Read-Events {
    param($Conn, [string]$Last)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while (($script:Events.Count -eq 0 -or $script:Events[-1] -ne $Last) -and $clock.Elapsed.TotalSeconds -lt 5) {
        $null = Send-Command $Conn 'status'
        Start-Sleep -Milliseconds 50
    }
    $script:Events -join ', '
    $script:Events.Clear()
}

# Listens until the daemon is gone, so that its last words are in $Events too.
function Wait-ForExit {
    param($Run)
    while ($null -ne (Receive-Message $Run.Conn 15000)) { }
    $Run.Process.WaitForExit(15000) | Out-Null
}

function Start-Daemon {
    param([string]$Name, [string]$Settings)
    $home_ = Join-Path $scratch $Name
    New-Item -ItemType Directory -Force (Join-Path $home_ 'trix') | Out-Null
    $clips = Join-Path $home_ 'clips'
    @"
clip_dir = '$clips'
replay_seconds = 5
clip_hotkey = "ctrl+alt+shift+f9"
screenshot_hotkey = "ctrl+alt+shift+f8"
clip_sound = false
screenshot_sound = false
discord_presence = false
check_for_updates = false
$Settings
"@ | Out-File -FilePath (Join-Path $home_ 'trix\config.toml') -Encoding utf8
    $log = Join-Path $home_ 'daemon.log'
    $env:APPDATA = $home_
    $process = Start-Process -FilePath $DaemonPath -ArgumentList ($DaemonArgs + '-v') -PassThru -WindowStyle Hidden `
        -RedirectStandardOutput $log -RedirectStandardError "$log.err"
    # Keeps the handle, without which .NET forgets the exit code.
    $null = $process.Handle
    $script:Daemon = $process
    [PSCustomObject]@{ Process = $process; Clips = $clips; Log = $log; Conn = $null }
}

function Connect-Daemon {
    param($Run)
    $pipe = New-Object System.IO.Pipes.NamedPipeClientStream(
        '.', 'trix-control', [System.IO.Pipes.PipeDirection]::InOut, [System.IO.Pipes.PipeOptions]::Asynchronous)
    $pipe.Connect(15000)
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    $writer = New-Object System.IO.StreamWriter($pipe, $utf8)
    $writer.AutoFlush = $true
    $Run.Conn = [PSCustomObject]@{ Reader = New-Object System.IO.StreamReader($pipe, $utf8); Writer = $writer }
    $script:Events.Clear()
}

# The log so far. Opened for sharing, because the daemon is still writing it.
function Get-Log {
    param($Run)
    $file = [System.IO.File]::Open($Run.Log, 'Open', 'Read', 'ReadWrite')
    $reader = New-Object System.IO.StreamReader($file)
    try { $reader.ReadToEnd() } finally { $reader.Dispose() }
}

function Wait-ForText {
    param([scriptblock]$Text, [string]$Pattern, [double]$Seconds)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($clock.Elapsed.TotalSeconds -lt $Seconds) {
        if ((& $Text) -match $Pattern) { return $true }
        Start-Sleep -Milliseconds 100
    }
    $false
}

# --- Run ----------------------------------------------------------------------

$scratch = Join-Path $env:TEMP "trix-recorder-states-$PID"
$before = @{ APPDATA = $env:APPDATA; NO_COLOR = $env:NO_COLOR }
$script:Daemon = $null
$cli = $null
# The log is searched for plain text, and colour codes would split it.
$env:NO_COLOR = '1'
try {
    'A monitor that is not there, at startup and with no window open'
    $sinceStart = [Diagnostics.Stopwatch]::StartNew()
    $run = Start-Daemon 'monitor' "auto_arm = true`nmonitor_index = 9"
    $told = Wait-ForText { if (Test-Path -LiteralPath $run.Log) { Get-Log $run } } 'notification shown' $FirstRetrySeconds
    Check 'a Windows notification is shown' $told (Get-Log $run)
    Connect-Daemon $run
    $status = (Send-Command $run.Conn 'status').data
    Check 'status says why it is not recording' `
        ($status.state -eq 'not_recording' -and (Get-Reason $status) -eq 'monitor' -and -not $status.armed) `
        ($status | ConvertTo-Json -Compress)

    $null = Send-Command $run.Conn 'config.set' @{ values = @{ monitor_index = 0 } }
    $status = Wait-ForState $run.Conn 'ready' $FirstRetrySeconds
    Check ("another monitor is tried at once, not at the next retry  [ready {0:N1} s after start]" -f $sinceStart.Elapsed.TotalSeconds) `
        ($status.armed -and $sinceStart.Elapsed.TotalSeconds -lt $FirstRetrySeconds) ($status | ConvertTo-Json -Compress)
    $heard = Read-Events $run.Conn '-> ready'
    Check 'clients heard of it' ($heard -eq 'armed, -> ready') $heard

    $null = Send-Command $run.Conn 'shutdown'
    Wait-ForExit $run
    Check 'closing Trix while it records is not reported as a loss' `
        ($run.Process.ExitCode -eq 0 -and -not ($script:Events -match 'not_recording')) `
        "exit code $($run.Process.ExitCode), events: $($script:Events -join ', ')"
    Check 'the loss was told once' ([regex]::Matches((Get-Log $run), 'notification shown').Count -eq 1)

    ''
    'Another recording in the way'
    $run = Start-Daemon 'slot' ''
    Connect-Daemon $run
    $status = (Send-Command $run.Conn 'status').data
    Check 'it starts idle' ($status.state -eq 'idle' -and -not $status.armed -and (Get-Reason $status) -eq '(none)') `
        ($status | ConvertTo-Json -Compress)

    # A config of its own with another hotkey: the daemon holds the first one,
    # and `trix-cli replay` gives up when it cannot have its hotkey.
    $cliHome = Join-Path $scratch 'cli'
    New-Item -ItemType Directory -Force (Join-Path $cliHome 'trix') | Out-Null
    "clip_dir = '$(Join-Path $cliHome 'clips')'`nclip_hotkey = ""ctrl+alt+shift+f7""" |
        Out-File -FilePath (Join-Path $cliHome 'trix\config.toml') -Encoding utf8
    $cliLog = Join-Path $cliHome 'cli.log'
    $env:APPDATA = $cliHome
    $cli = Start-Process -FilePath $CliPath -ArgumentList 'replay', '--exit-after', '5' -PassThru -WindowStyle Hidden `
        -RedirectStandardOutput $cliLog -RedirectStandardError "$cliLog.err"
    $holding = Wait-ForText { Get-Content -LiteralPath $cliLog -Raw -ErrorAction SilentlyContinue } 'replay buffer running' 20
    if (-not $holding) { throw "trix-cli replay did not start: $(Get-Content -LiteralPath "$cliLog.err" -Raw)" }

    $answer = Send-Command $run.Conn 'arm'
    Check 'arm says that another recording is running' ((Get-Error $answer) -match 'already running') (Get-Error $answer)
    $status = (Send-Command $run.Conn 'status').data
    Check 'status says so too' ($status.state -eq 'not_recording' -and (Get-Reason $status) -eq 'busy') `
        ($status | ConvertTo-Json -Compress)
    $answer = Send-Command $run.Conn 'clip'
    Check 'clip says why there is nothing to save' ((Get-Error $answer) -match '^not recording: .*already running') (Get-Error $answer)

    # Two attempts' worth: the first may still come before the other one is done.
    $status = Wait-ForState $run.Conn 'ready' ($FirstRetrySeconds * 3 + 10)
    Check 'it records by itself once the other one has finished' ([bool]$status.armed) ($status | ConvertTo-Json -Compress)
    $heard = Read-Events $run.Conn '-> ready'
    Check 'clients heard of both' ($heard -eq '-> not_recording (busy), armed, -> ready') $heard

    ''
    'A clips folder that cannot be created, and a pause'
    $null = Send-Command $run.Conn 'disarm'
    $status = (Send-Command $run.Conn 'status').data
    Check 'a pause is a pause' ($status.state -eq 'paused' -and -not $status.armed) ($status | ConvertTo-Json -Compress)

    Remove-Item -LiteralPath $run.Clips -Recurse -Force
    [System.IO.File]::WriteAllText($run.Clips, 'a file where the folder should be')
    $answer = Send-Command $run.Conn 'arm'
    $status = (Send-Command $run.Conn 'status').data
    Check 'status names the clips folder' ((Get-Reason $status) -eq 'clip_dir') (Get-Error $answer)
    Remove-Item -LiteralPath $run.Clips
    $status = Wait-ForState $run.Conn 'ready' ($FirstRetrySeconds + 10)
    Check 'it records by itself once the folder is possible' ([bool]$status.armed) ($status | ConvertTo-Json -Compress)

    $null = Send-Command $run.Conn 'disarm'
    Remove-Item -LiteralPath $run.Clips -Recurse -Force
    [System.IO.File]::WriteAllText($run.Clips, 'a file where the folder should be')
    $null = Send-Command $run.Conn 'arm'
    $null = Send-Command $run.Conn 'disarm'
    Remove-Item -LiteralPath $run.Clips
    $null = Read-Events $run.Conn '-> paused'
    # Nothing may happen, and only the time of the next attempt shows that.
    Start-Sleep -Seconds ($FirstRetrySeconds + 2)
    $status = (Send-Command $run.Conn 'status').data
    Check 'a pause also ends the attempts' ($status.state -eq 'paused' -and $script:Events.Count -eq 0) `
        "$($status.state), events: $($script:Events -join ', ')"

    ''
    'Closing from outside'
    $null = Send-Command $run.Conn 'arm'
    $null = Read-Events $run.Conn '-> ready'
    # Found by name means it is a top-level window, the only kind that hears
    # Explorer say that the taskbar is back and icons have to be added again.
    $window = [TrixGate.Native]::FindWindowW('TrixDaemonWindow', 'Trix')
    Check 'the hidden window can hear that the taskbar was restarted' ($window -ne [IntPtr]::Zero)
    $null = [TrixGate.Native]::PostMessageW($window, $WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
    Wait-ForExit $run
    Check 'a request to close ends the whole recorder, in order' `
        ($run.Process.HasExited -and $run.Process.ExitCode -eq 0 -and -not ($script:Events -match 'not_recording')) `
        "events: $($script:Events -join ', ')"
}
finally {
    foreach ($process in @($script:Daemon, $cli)) {
        if ($process -and -not $process.HasExited) { $process.Kill(); $process.WaitForExit(5000) | Out-Null }
    }
    $env:APPDATA = $before.APPDATA
    $env:NO_COLOR = $before.NO_COLOR
    if ($script:Failed -eq 0) { Remove-Item -Recurse -Force $scratch -ErrorAction SilentlyContinue }
    else { Write-Host "logs kept in $scratch" }
}

''
if ($script:Failed -gt 0) {
    Write-Host "RECORDER STATES GATE FAILED  ($script:Passed passed, $script:Failed failed)" -ForegroundColor Red
    exit 1
}
Write-Host "RECORDER STATES GATE PASSED  ($script:Passed checks)" -ForegroundColor Green
