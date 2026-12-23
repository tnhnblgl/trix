<#
.SYNOPSIS
    The recorder of Trix.exe with real recordings: its files, its limits, its memory.

.DESCRIPTION
    recorder-states-smoke.ps1 proves that it says so when it cannot record, and
    arm-cycle-leak.ps1 that an arm/disarm round trip gives back what it took. This
    proves that a clip arrives with all three of its files and is first in the
    library, that the ring reports itself honestly, that a second recorder is kept
    out for as long as this one records, that the disk ceiling deletes the right
    clips and spares favourites, that a clips folder is tried out before it is
    accepted, that the recorder stays inside its memory ceilings, and that it says
    goodbye when it is asked to leave.

    Everything runs against a SCRATCH clip library and a SCRATCH %APPDATA%.
    That is not tidiness. This gate deliberately drives the disk ceiling until
    it deletes clips, and pointing that at a real library would delete a real
    person's recordings. It also rewrites config.toml, which strips the
    comments out of the reference file shipped in %APPDATA%\trix.

    Records the real screen for about half a minute, without a sound. The clips
    live in the scratch library and are deleted with it.

    Requires a freshly built program:
        powershell -File scripts\build-app.ps1

.PARAMETER DaemonArgs
    What the recorder is started with. Trix.exe is also the window without it.

.PARAMETER Autostart
    Tries "Start with Windows" as well. That is the one thing that cannot be
    redirected: HKCU\...\Run with the value name "Trix" is the production path.
    The value is there for about a second.

.PARAMETER KeepArtifacts
    Leave the scratch library in place instead of deleting it, to play a clip or
    to look at what a failed check has produced.
#>
[CmdletBinding()]
param(
    [string]$DaemonPath,
    [string[]]$DaemonArgs = @('--background'),
    [int]$ReplaySeconds = 8,
    [switch]$Autostart,
    [switch]$KeepArtifacts
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$script:NextId = 1
$script:Checks = New-Object System.Collections.Generic.List[object]

$RepoRoot = Split-Path -Parent $PSScriptRoot
if (-not $DaemonPath) { $DaemonPath = Join-Path $RepoRoot 'target\app\Trix.exe' }

$RunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'

# --- May it run? --------------------------------------------------------------

. (Join-Path $PSScriptRoot 'newest-source.ps1')
. (Join-Path $PSScriptRoot 'moving-window.ps1')
# Windows delivers no pictures of a locked desktop.
if (Get-Process LogonUI -ErrorAction SilentlyContinue) { throw 'the screen is locked. Unlock it and run this again.' }
if (-not (Test-Path -LiteralPath $DaemonPath)) {
    throw "not built: $DaemonPath`nRun: powershell -File scripts\build-app.ps1"
}
$DaemonPath = (Resolve-Path -LiteralPath $DaemonPath).ProviderPath
$newestSource = Get-NewestSourceFile -RepoRoot $RepoRoot
$daemonWrite = (Get-Item -LiteralPath $DaemonPath).LastWriteTime
if ($daemonWrite -lt $newestSource.LastWriteTime) {
    throw ("$(Split-Path -Leaf $DaemonPath) ($daemonWrite) is older than $($newestSource.Name) " +
           "($($newestSource.LastWriteTime)). Build it again.")
}
Write-Host "the program is fresh (built $daemonWrite, newest source $($newestSource.Name) $($newestSource.LastWriteTime))"

# Refused rather than killed: it may be armed and recording for someone.
$running = @(Get-Process -Name 'Trix', 'trix-daemon', 'trix-ui' -ErrorAction SilentlyContinue)
if ($running.Count -gt 0) {
    throw "Trix is already running (PID $($running.Id -join ', ')). Quit it from its tray icon and run this again."
}
if ($Autostart -and (Get-ItemProperty -Path $RunKey -Name 'Trix' -ErrorAction SilentlyContinue)) {
    throw ("HKCU\...\Run already has a Trix value. This gate asserts that it creates " +
           "and removes that value, and will not overwrite one you set yourself.")
}

# --- Checks -------------------------------------------------------------------

function Check {
    param([Parameter(Mandatory)][string]$Name, [Parameter(Mandatory)][bool]$Condition, [string]$Detail = '')
    $status = if ($Condition) { 'PASS' } else { 'FAIL' }
    $line = "  [$status] $Name"
    # Only on FAIL. $Detail is remediation text, so appending it to a PASS
    # produces a healthy receipt that reads like a failure -- which is what
    # plan 2's gate did, and scannability is the whole point of this artefact.
    if ($Detail -and -not $Condition) { $line += " -- $Detail" }
    if ($Condition) { Write-Host $line -ForegroundColor Green } else { Write-Host $line -ForegroundColor Red }
    $script:Checks.Add([PSCustomObject]@{ Name = $Name; Passed = $Condition; Detail = $Detail })
}

# tracing-subscriber has no TTY detection of its own -- colour is gated only on
# the NO_COLOR environment variable -- so redirecting the daemon's
# output to a file does not disable it, and DefaultVisitor::record_debug
# writes a field's name and its "=" in separate SGR escape sequences. That
# makes a plain 'frames=\d+ dropped=\d+ paced=\d+' match fail against
# redirected output whenever NO_COLOR happens to be unset in the shell that
# runs this script -- which is this gate's own stage-3 failure, confirmed by
# running it both ways on the same build. Fixed here, where counters are
# read back out of a log file, rather than by adding .with_ansi(false)
# to the daemon's init_tracing: that would also strip colour from the
# author's own interactive terminal, which is theirs to decide, not a side
# effect of making this script's regex match.
function Strip-AnsiCodes {
    param([Parameter(ValueFromPipeline)][string]$Line)
    process { $Line -replace '\x1B\[[0-9;]*m', '' }
}

# Deliberately NOT fail-fast: this gate arms real
# hardware, writes real clips and touches the registry, so a run that stops at
# the first failure costs a minute to learn one fact and leaves the rest
# unmeasured. Every check runs, the receipt lists all of them, and the cleanup
# in `finally` always happens.

# --- Pipe client --------------------------------------------------------------

function Connect-TrixControl {
    param([int]$TimeoutMs = 5000)
    $pipe = New-Object System.IO.Pipes.NamedPipeClientStream(
        '.', 'trix-control',
        [System.IO.Pipes.PipeDirection]::InOut,
        [System.IO.Pipes.PipeOptions]::Asynchronous)
    $pipe.Connect($TimeoutMs)
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    $reader = New-Object System.IO.StreamReader($pipe, $utf8, $false, 4096, $true)
    $writer = New-Object System.IO.StreamWriter($pipe, $utf8, 4096, $true)
    $writer.AutoFlush = $true
    [PSCustomObject]@{ Pipe = $pipe; Reader = $reader; Writer = $writer }
}

# Correlated by id: responses share the stream with events, so a line without
# our id is skipped rather than mistaken for the answer.
function Send-TrixCommand {
    param(
        [Parameter(Mandatory)]$Conn,
        [Parameter(Mandatory)][string]$Cmd,
        [hashtable]$Arguments = @{},
        [int]$TimeoutMs = 60000
    )
    $id = $script:NextId
    $script:NextId++
    $payload = [ordered]@{ id = $id; cmd = $Cmd }
    foreach ($key in $Arguments.Keys) { $payload[$key] = $Arguments[$key] }
    $Conn.Writer.Write(($payload | ConvertTo-Json -Compress -Depth 10))
    $Conn.Writer.Write("`n")
    $Conn.Writer.Flush()

    $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
    while ($true) {
        $remainingMs = [int](($deadline - [DateTime]::UtcNow).TotalMilliseconds)
        if ($remainingMs -le 0) { throw "timed out waiting for a response to id=$id ($Cmd)" }
        $task = $Conn.Reader.ReadLineAsync()
        if (-not $task.Wait($remainingMs)) { throw "read timed out for id=$id ($Cmd)" }
        $line = $task.Result
        if ($null -eq $line) { throw "control pipe closed while waiting for id=$id ($Cmd)" }
        if (-not $line.Trim()) { continue }
        $obj = $line | ConvertFrom-Json
        if ($obj.PSObject.Properties.Name -notcontains 'id') { continue }
        if ($obj.PSObject.Properties.Name -notcontains 'ok') { continue }
        if ($obj.id -ne $id) { continue }
        return $obj
    }
}

function Invoke-Ok {
    param($Conn, [string]$Cmd, [hashtable]$Arguments = @{}, [int]$TimeoutMs = 60000)
    $r = Send-TrixCommand -Conn $Conn -Cmd $Cmd -Arguments $Arguments -TimeoutMs $TimeoutMs
    if (-not $r.ok) { throw "$Cmd failed: $($r.error)" }
    $r.data
}

# The slot that keeps a second recorder out is a mutex (`acquire_single_instance`
# in `control.rs`), and it is there for as long as somebody has it.
function Test-RecordingSlot {
    [System.Threading.Mutex]$slot = $null
    $taken = [System.Threading.Mutex]::TryOpenExisting('Local\trix-capture-single-instance', [ref]$slot)
    if ($slot) { $slot.Dispose() }
    $taken
}

# --- Scratch library ----------------------------------------------------------

$scratch = Join-Path $env:TEMP "trix-daemon-smoke-$PID"
$clipDir = Join-Path $scratch 'clips'
New-Item -ItemType Directory -Force (Join-Path $scratch 'trix') | Out-Null
New-Item -ItemType Directory -Force $clipDir | Out-Null

# Three fake clips, old enough to sort before anything this run records, sized
# so the 1 GB ceiling has to delete something. Sparse: NTFS reports the logical
# length that `library::scan` reads, without committing 1.2 GB of real disk.
$fakeIds = @('20200101_000001', '20200101_000002', '20200101_000003')
foreach ($id in $fakeIds) {
    $p = Join-Path $clipDir "$id.mp4"
    [System.IO.File]::Create($p).Close()
    & fsutil sparse setflag $p | Out-Null
    $fs = [System.IO.File]::OpenWrite($p)
    $fs.SetLength(400MB)
    $fs.Close()
}

$outLog = Join-Path $scratch 'daemon.out.log'
$errLog = Join-Path $scratch 'daemon.err.log'

# `max_library_gb = 0` to start: the ceiling is switched on mid-run, once the
# clip checks are done, so it cannot delete the clip they are inspecting.
#
# `clip_hotkey` is deliberately NOT the default. Alt+F10 is owned by the NVIDIA
# overlay on at least one development machine, and a gate that fails because
# somebody else holds a hotkey is measuring the wrong thing.
@"
replay_seconds = $ReplaySeconds
clip_dir = '$clipDir'
max_library_gb = 0
stats_seconds = 1
clip_hotkey = "ctrl+alt+shift+f9"
clip_sound = false
screenshot_sound = false
discord_presence = false
"@ | Out-File -FilePath (Join-Path $scratch 'trix\config.toml') -Encoding utf8

$env:APPDATA = $scratch

# --- Run ----------------------------------------------------------------------

Write-Host "starting $DaemonPath"
Write-Host "scratch library: $clipDir"
''
$daemon = Start-Process -FilePath $DaemonPath -ArgumentList ($DaemonArgs + '-v') -PassThru -WindowStyle Hidden `
    -RedirectStandardOutput $outLog -RedirectStandardError $errLog

$ready = $false
$deadline = (Get-Date).AddSeconds(15)
while ((Get-Date) -lt $deadline) {
    try {
        $probe = New-Object System.IO.Pipes.NamedPipeClientStream('.', 'trix-control', [System.IO.Pipes.PipeDirection]::InOut)
        $probe.Connect(250); $probe.Dispose(); $ready = $true; break
    } catch { Start-Sleep -Milliseconds 200 }
}
if (-not $ready) { throw "daemon never opened the control pipe; see $errLog" }

function Get-WorkingSetMB {
    param([int]$DaemonPid)
    $p = Get-Process -Id $DaemonPid
    $p.Refresh()
    [math]::Round($p.WorkingSet64 / 1MB, 1)
}

function Get-DaemonCounters {
    $line = (Get-Content $outLog, $errLog -ErrorAction SilentlyContinue | Strip-AnsiCodes |
        Where-Object { $_ -match 'frames=\d+ dropped=\d+ paced=\d+' } | Select-Object -Last 1)
    if ($line -match '^\s*(\S+).*frames=(\d+) dropped=(\d+) paced=(\d+)') {
        return [PSCustomObject]@{
            at = [DateTimeOffset]::Parse($Matches[1], [cultureinfo]::InvariantCulture)
            frames = [int]$Matches[2]; dropped = [int]$Matches[3]; paced = [int]$Matches[4]
        }
    }
    return $null
}

function Wait-ForRing {
    param($Conn, [double]$WantSeconds, [int]$TimeoutSeconds = 90)
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $deadline) {
        $st = Invoke-Ok $Conn 'status'
        if ($st.ring_seconds_used -ge $WantSeconds) { return $st }
        Start-Sleep -Milliseconds 400
    }
    throw ("the ring never reached $WantSeconds s in $TimeoutSeconds s. No frames are being " +
           "delivered: check the display is not asleep and that monitor_index names a real monitor.")
}

$conn = $null
$moving = $null
try {
    $conn = Connect-TrixControl

    # --- §10.1 idle ceiling ---------------------------------------------------
    Start-Sleep -Seconds 3
    $idleMB = Get-WorkingSetMB $daemon.Id
    Check "idle working set is under 30 MB (§10.1)  [$idleMB MB]" ($idleMB -lt 30) `
        "idle is where the daemon spends nearly all its life; this is the ceiling that carries the product's promise"

    # --- arm ------------------------------------------------------------------
    $armed = Invoke-Ok $conn 'arm'
    Check 'arm reports an encoder by name' ([bool]$armed.encoder) `
        'arm must not answer with a null encoder'
    Write-Host "        encoder: $($armed.encoder)"
    Check 'nobody else can record now' (Test-RecordingSlot)

    # The driver settles first, then the ring is confirmed full. Both matter
    # before the sample: a ring still growing and an allocator still ramping
    # both read low, and the clip below needs a full ring to have a duration
    # worth checking.
    $moving = Start-MovingWindow $scratch
    Start-Sleep -Seconds 5
    $early = Get-DaemonCounters
    $moved = Get-Moves $moving
    Start-Sleep -Seconds 5
    $late = Get-DaemonCounters
    $moved = ((Get-Moves $moving) - $moved) / 5
    $rate = if ($early -and $late -and $late.at -gt $early.at) { ($late.frames - $early.frames) / ($late.at - $early.at).TotalSeconds } else { 0 }
    Check ('the screen changes often enough, or the rest says little  [{0:N0} pictures a second]' -f $rate) ($rate -ge 50) `
        ('the small window at the top left changed {0:N0} times a second where it could be seen' -f $moved)
    $st = Wait-ForRing $conn ($ReplaySeconds * 0.95)
    $armedMB = Get-WorkingSetMB $daemon.Id
    Check "armed working set is under 200 MB (§10.1)  [$armedMB MB]" ($armedMB -lt 200) `
        'most of this is the GPU vendor stack, but the ceiling is what catches a leak or a stray buffer'

    # --- ring honesty ---------------------------------------------------------
    Check ("ring_seconds_used <= ring_seconds_total  [$($st.ring_seconds_used) / $($st.ring_seconds_total)]") `
        ($st.ring_seconds_used -le $st.ring_seconds_total) `
        'a progress bar divides one by the other and would render past 100%'

    # --- the clip and all three of its files ----------------------------------
    $clip = Invoke-Ok $conn 'clip'
    $id = $clip.id
    Check 'clip returned an id' ([bool]$id)
    $mp4 = Join-Path $clipDir "$id.mp4"
    $json = Join-Path $clipDir "$id.json"
    $jpg = Join-Path $clipDir "$id.jpg"
    Check 'the .mp4 exists' (Test-Path -LiteralPath $mp4)
    Check 'the .json sidecar exists' (Test-Path -LiteralPath $json)
    Check 'the .jpg thumbnail exists (§5.3)' (Test-Path -LiteralPath $jpg) `
        'a clip with no preview is a hole in the library grid'

    if (Test-Path -LiteralPath $jpg) {
        Add-Type -AssemblyName System.Drawing
        $img = [System.Drawing.Image]::FromFile($jpg)
        $tw = $img.Width; $th = $img.Height
        $img.Dispose()
        Check "the thumbnail decodes as an image  [${tw}x${th}]" (($tw -gt 0) -and ($th -gt 0))
    }

    # Said to be UTF-8, because without a BOM it is read as the ANSI code page.
    $sidecar = Get-Content -Raw -Encoding UTF8 -LiteralPath $json | ConvertFrom-Json
    $keys = 'id', 'title', 'created', 'duration_ms', 'bytes', 'width', 'height', 'fps', 'encoder', 'has_audio', 'favorite'
    $odd = @(Compare-Object $keys @($sidecar.PSObject.Properties.Name) | ForEach-Object { $_.InputObject })
    Check 'the .json has the eleven keys of a clip without a game' ($odd.Count -eq 0) "missing or unknown: $($odd -join ', ')"
    Check 'and names the encoder that arm did' ($sidecar.encoder -eq $armed.encoder) "$($sidecar.encoder), $($armed.encoder)"
    $list = Invoke-Ok $conn 'library.list' @{ offset = 0; limit = 50 }
    Check 'the clip is the first one in the library' (@($list.clips)[0].id -eq $id)

    # --- duration ------------------------------------------------------------
    # NOT a percentage band. The ring evicts whole GOPs because a clip cannot
    # start mid-GOP, so it holds between `replay_seconds` and `replay_seconds`
    # plus one keyframe interval. A keyframe comes every `fps` pictures, so that
    # is an ABSOLUTE overshoot of a second at most while the screen changes
    # often enough, not a proportional one. A 10% band happens to fit a 20 s
    # ring and cannot fit an 8 s one, and it also permits a clip that is too
    # SHORT, which is the failure that actually costs the user footage.
    $want = $ReplaySeconds * 1000
    $got = $clip.duration_ms
    $floor = $want - 100
    $ceil = $want + 1200
    Check "clip duration is at least replay_seconds  [$got ms >= $floor ms]" ($got -ge $floor) `
        'a clip shorter than configured has lost footage the user asked for'
    Check "clip duration overshoots by under one GOP  [$got ms <= $ceil ms]" ($got -le $ceil) `
        'the one-second GOP pin is what bounds this; a larger overshoot means it is not being applied'

    # --- dropped frames --------------------------------------------------------
    $daemonCounters = Get-DaemonCounters
    Check 'the daemon reported frame counters' ([bool]$daemonCounters)
    if ($daemonCounters) {
        $dropRate = $daemonCounters.dropped / [math]::Max($daemonCounters.frames, 1)
        Check ("it dropped next to none  [{0} of {1}]" -f $daemonCounters.dropped, $daemonCounters.frames) ($dropRate -le 0.02) `
            'nothing else wants the graphics card here, so the encoder should keep up'
    }

    $null = Invoke-Ok $conn 'disarm'
    Check 'and somebody else can once it has stopped' (-not (Test-RecordingSlot))
    Start-Sleep -Seconds 5

    # --- the disk ceiling -----------------------------------------------------
    # Switched on only now, so it cannot have deleted the clip checked above.
    $favId = $fakeIds[0]
    $doomedId = $fakeIds[1]
    $sparedId = $fakeIds[2]
    $null = Invoke-Ok $conn 'library.favorite' @{ clip_id = $favId; favorite = $true }
    $null = Invoke-Ok $conn 'config.set' @{ values = @{ max_library_gb = 1 } }

    $null = Invoke-Ok $conn 'arm'
    # Only enough footage to have something to save; this clip exists to
    # trigger the ceiling, not to be measured.
    $null = Wait-ForRing $conn 1.0
    $ceilingClip = Invoke-Ok $conn 'clip'
    $null = Invoke-Ok $conn 'disarm'
    Start-Sleep -Seconds 2

    Check "the ceiling deleted the oldest non-favourite  [$doomedId]" `
        (-not (Test-Path -LiteralPath (Join-Path $clipDir "$doomedId.mp4"))) `
        'spec §5.4: over the ceiling, oldest non-favourites go first'
    Check "the ceiling spared the favourite  [$favId]" `
        (Test-Path -LiteralPath (Join-Path $clipDir "$favId.mp4")) `
        'a favourite is the user saying "never delete this"'
    Check "the ceiling stopped once it was under  [$sparedId kept]" `
        (Test-Path -LiteralPath (Join-Path $clipDir "$sparedId.mp4")) `
        'the ceiling must delete the minimum, not empty the library'
    Check 'the clip that triggered the ceiling survived it' `
        (Test-Path -LiteralPath (Join-Path $clipDir "$($ceilingClip.id).mp4")) `
        'pruning must never eat the clip the user just asked for'

    # --- autostart is the registry --------------------------------------------
    if ($Autostart) {
        $null = Invoke-Ok $conn 'config.set' @{ values = @{ autostart = $true } }
        $runValue = (Get-ItemProperty -Path $RunKey -Name 'Trix' -ErrorAction SilentlyContinue).Trix
        Check 'config.set autostart=true creates the Run value (§7.3)' ([bool]$runValue)
        Check 'it starts this program as the recorder, in quotes' `
            ($runValue -eq "`"$DaemonPath`" $DaemonArgs".Trim()) `
            "an unquoted path with spaces is parsed as a command plus arguments; got $runValue"
        $cfg = Invoke-Ok $conn 'config.get'
        Check 'config.get reports autostart on' ([bool]$cfg.autostart)

        # The point of the design: the registry decides, not the file.
        Remove-ItemProperty -Path $RunKey -Name 'Trix' -ErrorAction SilentlyContinue
        $cfg = Invoke-Ok $conn 'config.get'
        Check 'deleting the Run value behind the daemon flips config.get to off' (-not $cfg.autostart) `
            'the registry is the source of truth; a settings page must not keep showing the toggle on'
        $null = Invoke-Ok $conn 'config.set' @{ values = @{ autostart = $false } }
        Check 'no Run value is left behind' `
            (-not (Get-ItemProperty -Path $RunKey -Name 'Trix' -ErrorAction SilentlyContinue))
    }

    # --- the clip directory is proved, not assumed ----------------------------
    # `clip_dir` is the one setting whose value can be wrong in a way that
    # checking the *string* would never catch: a typo and an unplugged drive
    # are both perfectly well-formed paths. Accepting one aims every future
    # clip at a folder that swallows it, and the user finds out at the moment
    # they wanted the clip. So the daemon proves the folder by writing to it.
    $moved = Join-Path $scratch 'moved-clips\Trix'
    Check 'the new clips folder does not exist yet' (-not (Test-Path -LiteralPath $moved))
    $set = Invoke-Ok $conn 'config.set' @{ values = @{ clip_dir = $moved } }
    Check 'config.set creates the clip directory it accepted' (Test-Path -LiteralPath $moved) $moved
    Check 'changing clip_dir needs no re-arm' ($set.requires_rearm.Count -eq 0) `
        'clip_dir is read per clip; a UI must not prompt to restart capture for it'
    $probes = @(Get-ChildItem -LiteralPath $moved -Force -ErrorAction SilentlyContinue)
    # Piped rather than `$probes.Name`: `Check`'s detail argument is evaluated
    # on the passing path too, and member enumeration over an empty array is an
    # error under `Set-StrictMode -Version Latest`.
    $probeNames = ($probes | ForEach-Object { $_.Name }) -join ', '
    Check 'the writability probe is cleaned up' ($probes.Count -eq 0) "left behind: $probeNames"

    # A directory whose parent is a *file* can never be created. It is the
    # portable stand-in for the real cases -- an unplugged drive, a folder that
    # needs admin -- neither of which a gate can conjure on demand.
    $blocker = Join-Path $scratch 'blocker'
    'not a directory' | Out-File -FilePath $blocker -Encoding utf8
    $refused = Send-TrixCommand $conn 'config.set' `
        @{ values = @{ clip_dir = (Join-Path $blocker 'clips') } }
    Check 'config.set refuses a clip directory it cannot create' (-not $refused.ok) `
        ($refused | ConvertTo-Json -Compress)
    $cfg = Invoke-Ok $conn 'config.get'
    Check 'a refused clip_dir leaves the working one in force' ($cfg.clip_dir -eq $moved) `
        "config.get reports $($cfg.clip_dir); a half-applied settings write is the bug this guards"

    # --- the goodbye ----------------------------------------------------------
    # Without that word a window takes it for a crash, and starts the next one.
    $null = Invoke-Ok $conn 'shutdown'
    $lastWords = @()
    while ($true) {
        $task = $conn.Reader.ReadLineAsync()
        if (-not $task.Wait(5000)) { throw 'the pipe is still open 5 s after shutdown' }
        if ($null -eq $task.Result) { break }
        $said = ($task.Result | ConvertFrom-Json).PSObject.Properties['event']
        if ($said) { $lastWords += $said.Value }
    }
    Check "it says 'quitting' before the pipe closes" ($lastWords -contains 'quitting') "it said: $($lastWords -join ', ')"
    Check 'and then it ends by itself' ($daemon.WaitForExit(10000))
}
finally {
    Stop-MovingWindow $moving
    if ($conn) {
        try { $conn.Reader.Dispose() } catch { }
        try { $conn.Writer.Dispose() } catch { }
        try { $conn.Pipe.Dispose() } catch { }
    }
    if (-not $daemon.HasExited) { $daemon.Kill(); $null = $daemon.WaitForExit(5000) }
    # Belt and braces: the registry is the one thing here that is NOT scratch.
    if ($Autostart) { Remove-ItemProperty -Path $RunKey -Name 'Trix' -ErrorAction SilentlyContinue }
}

# --- Receipt ------------------------------------------------------------------

''
$passed = @($script:Checks | Where-Object { $_.Passed }).Count
$failed = @($script:Checks | Where-Object { -not $_.Passed }).Count

if ($KeepArtifacts) {
    Write-Host "scratch library kept at $clipDir"
} else {
    Remove-Item -Recurse -Force $scratch -ErrorAction SilentlyContinue
}

''
if ($failed -gt 0) {
    Write-Host "RECORDER GATE FAILED  ($passed passed, $failed failed)" -ForegroundColor Red
    foreach ($c in $script:Checks | Where-Object { -not $_.Passed }) {
        Write-Host "  - $($c.Name)" -ForegroundColor Red
    }
    exit 1
}
Write-Host "RECORDER GATE PASSED  ($passed checks)" -ForegroundColor Green
