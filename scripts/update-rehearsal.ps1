<#
.SYNOPSIS
    Rehearses the updates: from Trix 1.x to this build, and from one 2.x to the next.

.DESCRIPTION
    The updater of 1.x is on users' computers and cannot be changed any more. So this runs
    that very code: it is taken out of git as it was released, and nothing in it is changed
    but the address of GitHub, which is a small server on this computer here. It replaces
    the real programs of a 1.x release, with its real recorder running, by the zips that
    ship-zip.ps1 makes.

    What it goes through: the update from 1.x, with the recorder running and without; one
    that fails halfway and is undone; the new zip unpacked by hand over an old folder; the
    update from a 2.x to a newer one, and a failed one; and a release without the zip for
    1.x.

    Nothing appears on the screen but a tray icon now and then. In place of a window opens
    trix-app\examples\no_window.rs, which is Trix in everything else. -Window uses the real
    one. The recorders are told to record a monitor that does not exist, so they record
    nothing. Everything happens in a scratch folder with scratch settings, and nothing is
    sent anywhere.

    Takes about a minute and a half, and some minutes more the first time, for building.

.PARAMETER OldTrix
    A folder with the programs of a 1.x release, as they were unzipped. They are copied.

.PARAMETER Old
    Whose updater to run, as git knows it. The code is the same from 0.5.3 to 1.6.1, but
    for one thing: before 1.4.0 it also brings a LICENSE along.

.PARAMETER Window
    Opens the real window at the end of every update. Build it first:
    powershell -File scripts\build-app.ps1
    It also goes through what somebody sees whose computer cannot draw that window: a
    message box, which this closes again.

.PARAMETER Only
    Runs only the scenarios whose name fits.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$OldTrix,
    [string[]]$Old = @('60bcf5f', 'v1.3.0'),
    [string]$Only,
    [switch]$Window
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
$OldTrix = (Resolve-Path -LiteralPath $OldTrix).ProviderPath
# It is written into the updaters when they are built.
$Port = 47611

# --- May it run? ----------------------------------------------------------------

# Refused rather than killed: it may be recording for someone.
$running = @(Get-Process -Name 'Trix', 'trix-daemon', 'trix-ui' -ErrorAction SilentlyContinue)
if ($running.Count -gt 0) { throw "Trix is running (PID $($running.Id -join ', ')). Quit it and run this again." }
# An update moves this over to the new recorder, and here that is one in a scratch folder.
$run = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
if ($run.PSObject.Properties['Trix']) { throw 'Trix starts with Windows here. Switch that off in its settings first, or this would change it.' }

# --- Borrowed -------------------------------------------------------------------

$path = Join-Path $PSScriptRoot 'recorder-states-smoke.ps1'
$ast = [System.Management.Automation.Language.Parser]::ParseFile($path, [ref]$null, [ref]$null)
$borrowed = foreach ($name in 'Check', 'Receive-Message', 'Send-Command', 'Connect-Daemon') {
    $function = $ast.FindAll({ param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name }, $true) |
        Select-Object -First 1
    if (-not $function) { throw "$name not found in recorder-states-smoke.ps1" }
    $function.Extent.Text
}
. ([scriptblock]::Create($borrowed -join "`n"))
$script:Failed = 0
$script:Passed = 0
$script:Events = New-Object System.Collections.Generic.List[string]
$script:NextId = 1

# --- Building -------------------------------------------------------------------

$sources = Join-Path $RepoRoot 'target\rehearsal\src'

# Only if it is another text: cargo goes by when a file was written.
function Set-Source {
    param([string]$Name, [string]$Text)
    $file = Join-Path $sources $Name
    $null = New-Item -ItemType Directory -Force (Split-Path -Parent $file)
    if ((Test-Path -LiteralPath $file) -and [System.IO.File]::ReadAllText($file) -ceq $Text) { return }
    [System.IO.File]::WriteAllText($file, $Text, (New-Object System.Text.UTF8Encoding($false)))
}

# Every change has to hit exactly as often as it says, or it is not the code it was
# written for.
function Edit-Text {
    param([string]$Text, [object[]]$Changes)
    foreach ($change in $Changes) {
        $from, $to, $times = $change
        $found = ([regex]::Matches($Text, [regex]::Escape($from))).Count
        if ($found -ne $times) { throw "'$from' is there $found times and not $times" }
        $Text = $Text.Replace($from, $to)
    }
    $Text
}

# The address, and nothing else.
$ToCheck = @(
    , @('concat!("https://api.github.com/repos/"', "concat!(`"http://127.0.0.1:$Port/repos/`"", 1)
    , @('concat!("https://github.com/", repo!()', "concat!(`"http://127.0.0.1:$Port/`", repo!()", 2)
)
$ToDownload = @(
    , @('["api.github.com", "github.com"]', '["127.0.0.1", "127.0.0.1"]', 1)
    , @('url.strip_prefix("https://")', 'url.strip_prefix("http://")', 1)
)

function Read-Source { param([string]$Name) [System.IO.File]::ReadAllText((Join-Path $RepoRoot $Name)) }
# As it was released. What git says comes in the encoding of the console otherwise.
function Read-Released {
    param([string]$Revision, [string]$Name)
    $asked = New-Object System.Diagnostics.ProcessStartInfo 'git', "-C `"$RepoRoot`" show ${Revision}:$Name"
    $asked.UseShellExecute = $false; $asked.RedirectStandardOutput = $true
    $asked.StandardOutputEncoding = [System.Text.Encoding]::UTF8
    $git = [System.Diagnostics.Process]::Start($asked)
    $text = $git.StandardOutput.ReadToEnd()
    $git.WaitForExit()
    if ($git.ExitCode -ne 0) { throw "git has no $Name in $Revision" }
    $text
}
function Get-Version { param([string]$CargoToml) [regex]::Match($CargoToml, '(?m)^version = "(.+?)"').Groups[1].Value }

$version = Get-Version (Read-Source 'Cargo.toml')
# The one that updates itself to this build. Any older one will do, and there is none yet.
$before = $version -replace '-.*$', '-alpha'
if ($before -eq $version) { throw "nothing is older than $version" }

function Write-Sources {
    $crates = 'trix-app', 'trix-client', 'trix-core', 'trix-daemon', 'trix-pipe', 'trix-proto', 'trix-share'
    # Without the window there is no gpui to build, and these two cannot do without it.
    $leftOut = 'crates\trix-app\src\main.rs', 'crates\trix-app\examples\scaled.rs'
    foreach ($crate in $crates) {
        $folder = Join-Path $RepoRoot "crates\$crate"
        foreach ($file in Get-ChildItem -LiteralPath $folder -Recurse -File) {
            $name = "crates\$crate" + $file.FullName.Substring($folder.Length)
            if ($name -in $leftOut) { continue }
            if ($file.Extension -in '.rs', '.toml') { Set-Source $name (Read-Source $name) }
            else {
                $to = Join-Path $sources $name
                $null = New-Item -ItemType Directory -Force (Split-Path -Parent $to)
                Copy-Item -LiteralPath $file.FullName $to
            }
        }
        # What has gone since the last time goes here as well. Cargo would go on building
        # a program out of a src\main.rs.
        $copied = Join-Path $sources "crates\$crate"
        foreach ($file in Get-ChildItem -LiteralPath $copied -Recurse -File) {
            $name = $file.FullName.Substring($copied.Length)
            if (-not (Test-Path -LiteralPath "$folder$name")) { Remove-Item -LiteralPath $file.FullName }
        }
    }
    $update = 'crates\trix-client\src\update'
    Set-Source "$update\check.rs" (Edit-Text (Read-Source "$update\check.rs") $ToCheck)
    Set-Source "$update\download.rs" (Edit-Text (Read-Source "$update\download.rs") $ToDownload)
    $app = 'crates\trix-app\Cargo.toml'
    Set-Source $app (Edit-Text (Read-Source $app) @(
            , @("trix-window = { path = `"../trix-window`" }", '', 1)
            , @('path = "src/main.rs"', 'path = "examples/no_window.rs"', 1)))

    # The windows of 1.x.
    $members = foreach ($revision in $Old) {
        $folder = "old-$revision" -replace '[^a-z0-9-]', '-'
        foreach ($file in 'daemon.rs', 'pipe.rs', 'pipe_reader.rs', 'update/mod.rs', 'update/swap.rs', 'update/verify.rs') {
            Set-Source "$folder\src\$file" (Read-Released $revision "crates/trix-ui/src/$file")
        }
        Set-Source "$folder\src\update\check.rs" (Edit-Text (Read-Released $revision 'crates/trix-ui/src/update/check.rs') $ToCheck)
        Set-Source "$folder\src\update\download.rs" (Edit-Text (Read-Released $revision 'crates/trix-ui/src/update/download.rs') $ToDownload)
        Set-Source "$folder\src\main.rs" (Read-Source 'scripts\update-rehearsal\old.rs')
        # Its own list of what it needs, with a Tauri that is none. And its own version:
        # that is what it compares the newest release with.
        $toml = Read-Released $revision 'crates/trix-ui/Cargo.toml'
        $its = Get-Version (Read-Released $revision 'Cargo.toml')
        $toml = $toml -replace '(?s)\[build-dependencies\].*?(?=\[dependencies\])', '' -replace '(?s)\[dev-dependencies\].*$', ''
        $toml = $toml -replace '(?m)^tauri = .*$', 'tauri = { path = "../tauri" }' -replace '(?m)^tauri-plugin.*$', ''
        $toml = $toml -replace '(?m)^name = "trix-ui"', "name = `"$folder`"" -replace 'version\.workspace = true', "version = `"$its`""
        $toml = $toml -replace '\.\./trix-proto', '../crates/trix-proto'
        Set-Source "$folder\Cargo.toml" $toml
        $folder
    }
    $package = "[package]`nname = `"{0}`"`nversion = `"0.0.0`"`nedition = `"2024`"`n"
    Set-Source 'tauri\Cargo.toml' (($package -f 'tauri') + "[dependencies]`nserde = `"1`"`nserde_json = `"1`"`ntauri-macros = { path = `"../tauri-macros`" }`n")
    Set-Source 'tauri\src\lib.rs' (Read-Source 'scripts\update-rehearsal\tauri.rs')
    Set-Source 'tauri-macros\Cargo.toml' (($package -f 'tauri-macros') + "[lib]`nproc-macro = true`n")
    Set-Source 'tauri-macros\src\lib.rs' (Read-Source 'scripts\update-rehearsal\tauri_macros.rs')
    Set-Source 'github\Cargo.toml' ($package -f 'github')
    Set-Source 'github\src\main.rs' (Read-Source 'scripts\update-rehearsal\github.rs')

    $workspace = Read-Source 'Cargo.toml'
    $all = @($crates | ForEach-Object { "crates/$_" }) + $members + 'tauri', 'tauri-macros', 'github'
    $list = @($all | ForEach-Object { '"' + $_ + '"' }) -join ', '
    $workspace = $workspace -replace '(?m)^members = \[.*\]\r?$', "members = [$list]"
    $workspace = $workspace -replace '(?m)^exclude = .*$', '' -replace '(?s)\[patch\.crates-io\].*?(?=\[profile\.release\])', ''
    $workspace = $workspace -replace [regex]::Escape("version = `"$version`""), "version = `"$before`""
    # Nobody measures it, so it may be built quickly.
    $workspace = $workspace -replace 'opt-level = 3', 'opt-level = 1' -replace 'lto = "fat"', 'lto = false' -replace 'codegen-units = 1\b', 'codegen-units = 16'
    Set-Source 'Cargo.toml' $workspace
    if (-not (Test-Path -LiteralPath (Join-Path $sources 'Cargo.lock'))) {
        Copy-Item -LiteralPath (Join-Path $RepoRoot 'Cargo.lock') $sources
    }
    $members
}

function Invoke-Cargo {
    param([string]$In, [string[]]$Arguments)
    Push-Location $In
    # What cargo says goes to the other stream, which PowerShell would take for errors.
    try { cmd /c "cargo $($Arguments -join ' ') 2>&1" | Where-Object { $_ -match '^(error|warning: unused)|^\s+-->' } | Out-Host }
    finally { Pop-Location }
    if ($LASTEXITCODE -ne 0) { throw "cargo $($Arguments -join ' ') failed in $In" }
}

'Building'
$oldWindows = @(Write-Sources)
Invoke-Cargo $sources 'build', '--release', '--offline', '--quiet'
$built = Join-Path $sources 'target\release'
Invoke-Cargo $RepoRoot 'build', '--release', '--locked', '--quiet', '-p', 'trix-app', '--example', 'no_window'
$noWindow = Join-Path $RepoRoot 'target\release\examples\no_window.exe'
$new = if ($Window) { Join-Path $RepoRoot 'target\app\Trix.exe' } else { $noWindow }
if (-not (Test-Path -LiteralPath $new)) { throw "not built: $new" }

# --- Helpers --------------------------------------------------------------------

function Wait-For {
    param([scriptblock]$What, [double]$Seconds)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        $answer = & $What
        if ($answer) { return $answer }
        if ($clock.Elapsed.TotalSeconds -ge $Seconds) { return $null }
        Start-Sleep -Milliseconds 100
    }
}

function Get-Hash { param([string]$File) if (Test-Path -LiteralPath $File) { (Get-FileHash -LiteralPath $File).Hash } }
$newHash = Get-Hash $new

# A folder with Trix in it, as somebody has it, and settings to go with it.
function New-Trix {
    param([string]$Name, [hashtable]$Programs)
    $home_ = Join-Path $work $Name
    # With a blank in it, as in most of them.
    $folder = Join-Path $home_ 'My Trix'
    $clips = Join-Path $home_ 'clips'
    $browser = Join-Path $home_ 'local\dev.trix.desktop\EBWebView'
    $null = foreach ($one in $folder, $clips, "$home_\roaming\trix", "$browser\Default") { New-Item -ItemType Directory -Force $one }
    foreach ($program in $Programs.Keys) { Copy-Item -LiteralPath $Programs[$program] (Join-Path $folder $program) }
    [System.IO.File]::WriteAllText("$folder\README.txt", 'the README before')
    [System.IO.File]::WriteAllText("$folder\my notes.txt", 'mine')
    [System.IO.File]::WriteAllText("$clips\20261201_120000.mp4", 'a clip')
    [System.IO.File]::WriteAllText("$browser\Default\Preferences", '{}')
    $settings = @"
clip_dir = '$clips'
monitor_index = 9
replay_seconds = 5
clip_hotkey = "ctrl+alt+shift+f9"
screenshot_hotkey = "ctrl+alt+shift+f8"
clip_sound = false
screenshot_sound = false
discord_presence = false
check_for_updates = false
"@
    [System.IO.File]::WriteAllText("$home_\roaming\trix\config.toml", $settings)
    $env:APPDATA = "$home_\roaming"
    $env:LOCALAPPDATA = "$home_\local"
    $env:TRIX_NO_WINDOW = "$home_\window.txt"
    [PSCustomObject]@{ Folder = $folder; Settings = $settings; Home = $home_; Log = "$home_\window.txt"; Browser = Split-Path -Parent $browser }
}

function Start-Hidden {
    param($Trix, [string]$Program, [string[]]$Arguments, [string]$Says)
    $options = @{ FilePath = (Join-Path $Trix.Folder $Program); PassThru = $true; WindowStyle = 'Hidden' }
    if ($Arguments) { $options.ArgumentList = $Arguments }
    if ($Says) { $options.RedirectStandardOutput = $Says }
    $process = Start-Process @options
    # Keeps the handle, without which .NET forgets the exit code.
    $null = $process.Handle
    $process
}

# What the recorder says of itself, or nothing if there is none.
function Get-RecorderVersion {
    # By the list of all pipes: opening one that is not there waits for it.
    if (@([System.IO.Directory]::GetFiles('\\.\pipe\') -like '*\trix-control').Count -eq 0) { return $null }
    try {
        $asking = [PSCustomObject]@{ Conn = $null }
        Connect-Daemon $asking
        $version_ = (Send-Command $asking.Conn 'status').data.version
        $asking.Conn.Reader.Dispose()
        $version_
    }
    # It was just leaving, or just coming.
    catch { $null }
}
function Wait-ForRecorder { param([string]$Version, [double]$Seconds = 15) [bool](Wait-For { (Get-RecorderVersion) -eq $Version } $Seconds) }

function Start-Recorder {
    param($Trix, [string]$Program, [string]$Version, [string[]]$Arguments)
    $null = Start-Hidden $Trix $Program $Arguments
    if (-not (Wait-ForRecorder $Version)) { throw "the recorder of $Version does not answer" }
}

# What the windows without a window have written down: all of it, or the lines that fit.
function Get-Log {
    param($Trix, [string]$Pattern = '')
    if (Test-Path -LiteralPath $Trix.Log) { Get-Content -LiteralPath $Trix.Log | Where-Object { $_ -match $Pattern } }
}
function Get-Story { param($Trix) @(Get-Log $Trix) -join '; ' }
$Opens = "^$([regex]::Escape($version)) opens as "

# Whether so many windows of this build have opened. There is only one program here with
# a real one: the new Trix.
function Wait-ForWindow {
    param($Trix, [int]$Count = 1, [double]$Seconds = 30)
    if ($Window) {
        return [bool](Wait-For {
                @(Get-Ours | ForEach-Object { Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue } |
                        Where-Object { $_.MainWindowHandle -ne [IntPtr]::Zero }).Count -ge 1 } $Seconds)
    }
    [bool](Wait-For { @(Get-Log $Trix $Opens).Count -eq $Count } $Seconds)
}

function Join-Names { param([string[]]$Names) @($Names | ForEach-Object { $_.ToLowerInvariant() } | Sort-Object) -join ', ' }
function Get-Names { param($Trix) Join-Names (Get-ChildItem -LiteralPath $Trix.Folder -Force).Name }

function Get-Ours {
    Get-CimInstance Win32_Process -Filter "Name = 'Trix.exe' OR Name = 'trix-daemon.exe' OR Name = 'trix-ui.exe'" |
        Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($work, [StringComparison]::OrdinalIgnoreCase) }
}
# Windows first: one that is still there may start its recorder again.
function Stop-Ours {
    foreach ($one in @(Get-Ours | Sort-Object { $_.CommandLine -match '--background' -or $_.Name -eq 'trix-daemon.exe' })) {
        Stop-Process -Id $one.ProcessId -Force -ErrorAction SilentlyContinue
        Wait-Process -Id $one.ProcessId -Timeout 5 -ErrorAction SilentlyContinue
    }
}

# What must be true after every update, however it came about.
function Test-Updated {
    param($Trix, [string[]]$Programs)
    $names = Join-Names ($Programs + 'my notes.txt', 'README.txt')
    Check 'the new recorder runs' (Wait-ForRecorder $version) "$(Get-RecorderVersion)"
    # That goes last. Nothing is looked at before: a program that is being read cannot be
    # replaced, and Trix would have to wait for this.
    Check 'the browser data of the old window is gone' ([bool](Wait-For { -not (Test-Path -LiteralPath $Trix.Browser) } 20))
    Check "only what is needed is left  [$names]" ([bool](Wait-For { (Get-Names $Trix) -eq $names } 5)) (Get-Names $Trix)
    $is = foreach ($program in 'Trix.exe', 'trix-ui.exe') { $hash = Get-Hash (Join-Path $Trix.Folder $program); -not $hash -or $hash -eq $newHash }
    Check 'every program is the new one' ($is -notcontains $false) "$($is -join ', ')"
    $readme = Get-Content -Raw -LiteralPath (Join-Path $Trix.Folder 'README.txt')
    Check 'and so is the README' ($readme -match [regex]::Escape(($version -replace '-.*$'))) $readme.Substring(0, 40)
    $settings = Get-Content -Raw -LiteralPath "$($Trix.Home)\roaming\trix\config.toml"
    Check 'the settings and the clips are as they were' `
        ($settings -eq $Trix.Settings -and (Get-Content -Raw -LiteralPath "$($Trix.Home)\clips\20261201_120000.mp4") -eq 'a clip') $settings
}

function Test-Untouched {
    param($Trix, [hashtable]$Programs)
    $is = foreach ($program in $Programs.Keys) { (Get-Hash (Join-Path $Trix.Folder $program)) -eq (Get-Hash $Programs[$program]) }
    Check 'every program is the old one' ($is -notcontains $false) (Get-Names $Trix)
    Check 'and so is the README' ((Get-Content -Raw -LiteralPath (Join-Path $Trix.Folder 'README.txt')) -eq 'the README before')
    Check 'no new window has opened' (@(Get-Log $Trix $Opens).Count -eq 0) (Get-Story $Trix)
}

function Invoke-Scenario {
    param([string]$Title, [scriptblock]$What)
    if ($Only -and $Title -notmatch $Only) { return }
    ''
    $Title
    try { . $What }
    catch {
        $script:Failed++
        Write-Host "  [FAIL] it broke off in line $($_.InvocationInfo.ScriptLineNumber) -- $($_.Exception.Message)" -ForegroundColor Red
    }
    finally { Stop-Ours }
}

function Start-GitHub {
    param([string]$Folder)
    $server = Start-Process -FilePath (Join-Path $built 'github.exe') -ArgumentList $Port, "v$version", "`"$Folder`"" `
        -PassThru -WindowStyle Hidden -RedirectStandardOutput "$Folder.log"
    if (-not (Wait-For { (Get-Content -LiteralPath "$Folder.log" -ErrorAction SilentlyContinue) -match 'ready' } 5)) { throw "nothing listens on port $Port" }
    $server
}

# --- Run ------------------------------------------------------------------------

# Not in %TEMP%: a Trix that runs there leaves everything as it is.
$work = Join-Path $RepoRoot "target\rehearsal\run-$PID"
$kept = @{ APPDATA = $env:APPDATA; LOCALAPPDATA = $env:LOCALAPPDATA }
$github = $null
try {
    ''
    'The files of a release'
    $stage = Join-Path $work 'stage'
    $null = New-Item -ItemType Directory -Force "$stage\Trix"
    Copy-Item -LiteralPath $new "$stage\Trix\Trix.exe"
    Copy-Item -LiteralPath (Join-Path $RepoRoot 'docs\ship\README.txt') "$stage\Trix"
    [System.IO.File]::WriteAllText("$stage\release.json", (ConvertTo-Json @{ version = $version; suffix = ''; skippedTests = $true }))
    $ship = Join-Path $PSScriptRoot 'ship-zip.ps1'
    $both = Join-Path $work 'both'; $alone = Join-Path $work 'alone'
    # Its own checks are shown only when one of them fails.
    & $ship -FromStage -StageDir $stage -OutDir $both 6>$null
    & $ship -FromStage -StageDir $stage -OutDir $alone -WithoutTrix1 6>$null
    Check 'both zips and their checksums' ((@(Get-ChildItem $both).Name -join ', ') -eq "SHA256SUMS.txt, Trix-$version-Windows.zip, trix-v$version-win-x64.zip") `
        (@(Get-ChildItem $both).Name -join ', ')
    Check 'or without the one for 1.x' ((@(Get-ChildItem $alone).Name -join ', ') -eq "SHA256SUMS.txt, Trix-$version-Windows.zip") `
        (@(Get-ChildItem $alone).Name -join ', ')

    $github = Start-GitHub $both
    $after1x = 'Trix.exe', 'trix-ui.exe'
    foreach ($oldWindow in $oldWindows) {
        # Whose window it is. The other two programs come from the same release for all of
        # them: the updater only starts and stops those.
        $programs = @{
            'trix.exe' = "$OldTrix\trix.exe"; 'trix-daemon.exe' = "$OldTrix\trix-daemon.exe"
            'trix-ui.exe' = "$built\$oldWindow.exe"
        }
        $its = Get-Version ([System.IO.File]::ReadAllText("$sources\$oldWindow\Cargo.toml"))
        Invoke-Scenario "Trix $its updates itself while it runs" {
            $trix = New-Trix $oldWindow $programs
            $oldVersion = $null
            $null = Start-Hidden $trix 'trix-daemon.exe'
            $oldVersion = Wait-For { Get-RecorderVersion } 15
            Check "the recorder of $oldVersion runs" ([bool]$oldVersion -and $oldVersion -ne $version)
            $says = "$($trix.Home)\old window.txt"
            $process = Start-Hidden $trix 'trix-ui.exe' -Says $says
            $left = $process.WaitForExit(60000)
            $said = Get-Content -Raw -LiteralPath $says
            Check 'the old window finds it, installs it and leaves' `
                ($left -and $process.ExitCode -eq 0 -and $said -match "offers $([regex]::Escape($version))" -and $said -match 'restarting') $said
            Check 'the new window opens' (Wait-ForWindow $trix) (Get-Story $trix)
            Test-Updated $trix $after1x
            # A shortcut from the days of 1.x.
            if (-not $Window) {
                $null = Start-Hidden $trix 'trix-ui.exe'
                Check 'an old shortcut opens the new Trix' (Wait-ForWindow $trix 2) (Get-Story $trix)
                Check 'and not under its old name' (@(Get-Log $trix "$Opens.*\\trix\.exe ").Count -eq 2) (Get-Story $trix)
            }
        }
    }

    $first = $oldWindows[0]
    $programs = @{
        'trix.exe' = "$OldTrix\trix.exe"; 'trix-daemon.exe' = "$OldTrix\trix-daemon.exe"
        'trix-ui.exe' = "$built\$first.exe"
    }
    Invoke-Scenario '1.x updates itself without a recorder' {
        $trix = New-Trix 'recorder off' $programs
        $process = Start-Hidden $trix 'trix-ui.exe' -Says "$($trix.Home)\old window.txt"
        Check 'the old window leaves' ($process.WaitForExit(60000) -and $process.ExitCode -eq 0)
        Check 'the new window opens' (Wait-ForWindow $trix) (Get-Story $trix)
        if (-not $Window) { Check 'nobody has started a recorder until then' (@(Get-Log $trix 'beside no recorder').Count -eq 1) (Get-Story $trix) }
        Test-Updated $trix $after1x
    }

    Invoke-Scenario 'An update from 1.x that fails halfway' {
        $trix = New-Trix 'failed' $programs
        # Two of the three programs have been replaced by the time it finds out.
        $null = New-Item -ItemType Directory "$($trix.Folder)\trix-ui.exe.old\in the way"
        $null = Start-Hidden $trix 'trix-daemon.exe'
        $oldVersion = Wait-For { Get-RecorderVersion } 15
        $says = "$($trix.Home)\old window.txt"
        $process = Start-Hidden $trix 'trix-ui.exe' -Says $says
        $null = $process.WaitForExit(60000)
        $said = Get-Content -Raw -LiteralPath $says
        Check 'the old window says that nothing has changed' ($said -match 'failed: .*still installed') $said
        Check 'its recorder runs again' ($oldVersion -and (Wait-ForRecorder $oldVersion)) "$(Get-RecorderVersion)"
        Test-Untouched $trix $programs
    }

    Invoke-Scenario 'Unzipped by hand over an old folder' {
        $trix = New-Trix 'by hand' @{
            'trix.exe' = "$OldTrix\trix.exe"; 'trix-daemon.exe' = "$OldTrix\trix-daemon.exe"; 'trix-ui.exe' = "$OldTrix\trix-ui.exe"
        }
        $null = Start-Hidden $trix 'trix-daemon.exe'
        $oldVersion = Wait-For { Get-RecorderVersion } 15
        $unzipped = Join-Path $trix.Home 'unzipped'
        Expand-Archive -LiteralPath "$both\Trix-$version-Windows.zip" -DestinationPath $unzipped
        Copy-Item -Path "$unzipped\Trix\*" -Destination $trix.Folder -Force
        # Started hidden, a program hides its first window as well.
        if ($Window) { $null = Start-Process -FilePath "$($trix.Folder)\Trix.exe" -PassThru }
        else { $null = Start-Hidden $trix 'Trix.exe' }
        Check 'the new window opens' (Wait-ForWindow $trix) (Get-Story $trix)
        if (-not $Window) {
            $saw = Wait-For { Get-Log $trix "^recorder $([regex]::Escape($oldVersion))$" } 10
            Check "it finds the recorder of $oldVersion, which makes room" ([bool]$saw) (Get-Story $trix)
        }
        Test-Updated $trix $after1x
    }

    $github.Kill(); $null = $github.WaitForExit(5000)
    $github = Start-GitHub $alone

    Invoke-Scenario 'A release without the zip for 1.x' {
        $trix = New-Trix 'not told' $programs
        $says = "$($trix.Home)\old window.txt"
        $process = Start-Hidden $trix 'trix-ui.exe' -Says $says
        $null = $process.WaitForExit(30000)
        $said = Get-Content -Raw -LiteralPath $says
        Check '1.x is not told of it, and complains about nothing' ($said -match 'nothing to offer' -and $said -notmatch 'failed') $said
        Test-Untouched $trix $programs
    }

    $programs = @{ 'Trix.exe' = "$built\Trix.exe" }
    Invoke-Scenario "Trix $before updates itself while it runs" {
        $trix = New-Trix 'newer' $programs
        Start-Recorder $trix 'Trix.exe' $before '--background'
        $process = Start-Hidden $trix 'Trix.exe' '--update'
        Check 'the old window leaves' ($process.WaitForExit(60000) -and $process.ExitCode -eq 0) (Get-Story $trix)
        Check 'the new window opens' (Wait-ForWindow $trix) (Get-Story $trix)
        Test-Updated $trix 'Trix.exe'
    }

    if ($Window) {
        Add-Type -Namespace TrixGate -Name Box -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode)]
public static extern IntPtr FindWindowW(string className, string title);
[DllImport("user32.dll")]
public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint process);
[DllImport("user32.dll", CharSet = CharSet.Unicode)]
public static extern uint GetDlgItemTextW(IntPtr dialog, int id, System.Text.StringBuilder text, int size);
[DllImport("user32.dll")]
public static extern bool PostMessageW(IntPtr hwnd, uint message, IntPtr wparam, IntPtr lparam);
'@
        Invoke-Scenario 'A window that cannot open' {
            $trix = New-Trix 'broken' @{ 'Trix.exe' = $noWindow; 'trix-ui.exe.old' = "$OldTrix\trix-ui.exe" }
            $process = Start-Process -FilePath "$($trix.Folder)\Trix.exe" -ArgumentList '--broken' -PassThru
            $null = $process.Handle
            $box = Wait-For {
                $found = [TrixGate.Box]::FindWindowW('#32770', 'Trix'); $owner = [uint32]0
                $null = [TrixGate.Box]::GetWindowThreadProcessId($found, [ref]$owner)
                if ($owner -eq $process.Id) { $found }
            } 10
            $text = New-Object System.Text.StringBuilder 2000
            # Windows' own number for the text of a message box.
            if ($box) { $null = [TrixGate.Box]::GetDlgItemTextW($box, 0xFFFF, $text, $text.Capacity) }
            Check 'Trix says why, and where the version before is' ("$text" -match 'no Direct3D device' -and "$text".Contains($trix.Folder)) "$text"
            if ($box) { $null = [TrixGate.Box]::PostMessageW($box, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) }
            Check 'and ends once that is read' ($process.WaitForExit(20000))
            Check 'nothing of the version before has been cleared away' (Test-Path -LiteralPath "$($trix.Folder)\trix-ui.exe.old")
        }
    }

    Invoke-Scenario 'An update from 2.x that fails' {
        $trix = New-Trix 'failed 2' $programs
        $null = New-Item -ItemType Directory "$($trix.Folder)\Trix.exe.old\in the way"
        Start-Recorder $trix 'Trix.exe' $before '--background'
        $process = Start-Hidden $trix 'Trix.exe' '--update'
        $null = Wait-For { Get-Log $trix '^failed' } 60
        Check 'the window says that nothing has changed' (@(Get-Log $trix '^failed: .*still there').Count -eq 1) (Get-Story $trix)
        Check 'its recorder runs again' (Wait-ForRecorder $before) "$(Get-RecorderVersion)"
        Test-Untouched $trix $programs
    }
}
finally {
    Stop-Ours
    if ($github -and -not $github.HasExited) { $github.Kill(); $null = $github.WaitForExit(5000) }
    $env:APPDATA = $kept.APPDATA; $env:LOCALAPPDATA = $kept.LOCALAPPDATA
    Remove-Item Env:\TRIX_NO_WINDOW -ErrorAction SilentlyContinue
    if ($script:Failed -eq 0) { Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue }
    else { Write-Host "everything kept in $work" }
}

''
if ($script:Failed -gt 0) {
    Write-Host "UPDATE REHEARSAL FAILED  ($script:Passed passed, $script:Failed failed)" -ForegroundColor Red
    exit 1
}
Write-Host "UPDATE REHEARSAL PASSED  ($script:Passed checks)" -ForegroundColor Green
