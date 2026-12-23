<#
.SYNOPSIS
    Gate for 2.0: the real window of Trix.exe, with its real recorder.

.DESCRIPTION
    Opens Trix.exe and uses it through UI Automation, the interface screen
    readers use, so every check also proves that a person who cannot see the
    window can do the same. What it goes through: the first run, recording that
    starts by itself, pausing and resuming, the keyboard, starting Trix a second
    time, closing and reopening, a recorder that crashes once and then again, a
    library of clips with everything that can be done there, the page of a clip with
    trimming and fullscreen, the screenshots, the settings and how a recording
    takes them up, a game with settings of its own, somebody else's recorder in the
    way, a clips folder that cannot be used, quitting.

    Nothing is typed or clicked for real, unless -Mouse is given. Keys are posted
    to the window's own queue, so whatever else is on the screen is left alone.

    Everything runs in a scratch %APPDATA% with a scratch clips folder. Only the
    first run begins with the folder everybody has, and reads what is in it, until
    it is given another one. The screen is never saved: the clips and screenshots
    are made up by sample-library.ps1, and their sound is silence. Tray icons come
    and go, one Windows notification ("Trix is not recording") may show up, and
    text on the clipboard is put back. Takes about three minutes.

    What goes wrong in one scenario does not keep the others from running.

    Requires:
        powershell -File scripts\build-app.ps1

.PARAMETER OldRecorder
    The trix-daemon.exe of a 1.x release. With it, the gate also checks that
    Trix.exe takes that one's place.

.PARAMETER Pictures
    A folder for pictures of the window in each state. After a check that fails it
    also gets what the window shows and tells at that moment.

.PARAMETER Only
    Runs only the scenarios whose name fits, like 'first run|screenshots'.

.PARAMETER Mouse
    Also uses the real mouse, for about half a minute: whether it reaches what
    lies under a video, and whether the pointer goes in fullscreen, shows only then.
    Nobody may touch it meanwhile. It only ever clicks on the window under test.
#>
[CmdletBinding()]
param(
    [string]$AppPath,
    [string]$OldRecorder,
    [string]$Pictures,
    [string]$Only,
    [switch]$Mouse
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
if (-not $AppPath) { $AppPath = Join-Path $RepoRoot 'target\app\Trix.exe' }
if (-not (Test-Path -LiteralPath $AppPath)) { throw "not built: $AppPath`nRun: powershell -File scripts\build-app.ps1" }
$AppPath = (Resolve-Path -LiteralPath $AppPath).ProviderPath
# Its window would clear away what the 1.x that is installed here has in %LOCALAPPDATA%.
if (-not (Test-Path -LiteralPath (Join-Path (Split-Path -Parent $AppPath) '.cargo-lock'))) {
    throw "$AppPath does not know that it is only being tried out.`nRun: powershell -File scripts\build-app.ps1"
}

# --- Borrowed -----------------------------------------------------------------
# From the other gates by AST, so that they all mean the same by "fresh", and
# speak to the recorder in the same way.

function Get-FunctionsFrom {
    param([string]$Script, [string[]]$Names)
    $path = Join-Path $PSScriptRoot $Script
    $ast = [System.Management.Automation.Language.Parser]::ParseFile($path, [ref]$null, [ref]$null)
    foreach ($name in $Names) {
        $found = $ast.FindAll({ param($n)
            $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name }, $true) |
            Select-Object -First 1
        if (-not $found) { throw "$name not found in $Script" }
        $found.Extent.Text
    }
}
. (Join-Path $PSScriptRoot 'newest-source.ps1')
. ([scriptblock]::Create((Get-FunctionsFrom 'recorder-states-smoke.ps1' @(
    'Check', 'Receive-Message', 'Send-Command', 'Get-Reason', 'Wait-ForState', 'Connect-Daemon')) -join "`n"))
$script:Failed = 0
$script:Passed = 0
$script:Events = New-Object System.Collections.Generic.List[string]
$script:NextId = 1

$newestSource = Get-NewestSourceFile -RepoRoot $RepoRoot
if ((Get-Item -LiteralPath $AppPath).LastWriteTime -lt $newestSource.LastWriteTime) {
    throw "Trix.exe is older than $($newestSource.Name).`nRun: powershell -File scripts\build-app.ps1"
}
# Refused rather than killed: it may be recording for someone.
$running = @(Get-Process -Name 'Trix', 'trix-daemon', 'trix-ui' -ErrorAction SilentlyContinue)
if ($running.Count -gt 0) { throw "Trix is already running (PID $($running.Id -join ', ')). Close it and run this again." }

# --- The window ---------------------------------------------------------------

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing, System.Windows.Forms
Add-Type -Namespace TrixGate -Name Window -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode)]
public static extern IntPtr FindWindowW(string className, string title);
[DllImport("user32.dll")]
public static extern bool PostMessageW(IntPtr hwnd, uint message, IntPtr wparam, IntPtr lparam);
[DllImport("user32.dll", EntryPoint = "SendMessageW", CharSet = CharSet.Unicode)]
public static extern IntPtr SendText(IntPtr hwnd, uint message, IntPtr wparam, string text);
[DllImport("user32.dll", CharSet = CharSet.Unicode)]
public static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string className, string title);
[DllImport("user32.dll")]
public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")]
public static extern bool IsWindowVisible(IntPtr hwnd);
[DllImport("user32.dll")]
public static extern bool IsIconic(IntPtr hwnd);
[DllImport("user32.dll")]
public static extern bool ShowWindow(IntPtr hwnd, int command);
[DllImport("user32.dll")]
public static extern bool IsZoomed(IntPtr hwnd);
[DllImport("user32.dll")]
public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
[DllImport("user32.dll")]
public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
[DllImport("user32.dll")]
public static extern bool PrintWindow(IntPtr hwnd, IntPtr dc, uint flags);
[DllImport("user32.dll")]
public static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int width, int height, uint flags);
[DllImport("user32.dll")]
public static extern IntPtr WindowFromPoint(POINT at);
[DllImport("user32.dll")]
public static extern IntPtr GetAncestor(IntPtr hwnd, uint which);
[DllImport("user32.dll")]
public static extern bool GetCursorPos(out POINT at);
[DllImport("user32.dll")]
public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll", EntryPoint = "mouse_event")]
public static extern void MouseEvent(uint what, int x, int y, int data, IntPtr extra);
[DllImport("user32.dll")]
public static extern bool GetCursorInfo(ref CURSORINFO info);
[DllImport("user32.dll")]
public static extern bool RegisterHotKey(IntPtr hwnd, int id, uint modifiers, uint key);
[DllImport("user32.dll")]
public static extern bool UnregisterHotKey(IntPtr hwnd, int id);
public struct RECT { public int Left, Top, Right, Bottom; }
public struct POINT { public int X, Y; }
public struct CURSORINFO { public int Size; public int Flags; public IntPtr Cursor; public POINT At; }
[DllImport("kernel32.dll")]
public static extern bool GetProcessInformation(IntPtr process, int what, ref THROTTLING info, int size);
public struct THROTTLING { public uint Version, Control, State; }
'@
$WM_KEYDOWN = 0x0100; $WM_KEYUP = 0x0101; $WM_LBUTTONUP = 0x0202
$WM_NCHITTEST = 0x0084; $WM_SETTEXT = 0x000C; $BM_CLICK = 0x00F5; $WM_CHAR = 0x0102
$VK_TAB = 0x09; $VK_RETURN = 0x0D; $VK_ESCAPE = 0x1B; $VK_SPACE = 0x20
$VK_UP = 0x26; $VK_RIGHT = 0x27; $VK_DOWN = 0x28; $VK_DELETE = 0x2E; $VK_APPS = 0x5D
$VK_I = 0x49; $VK_O = 0x4F; $VK_8 = 0x38
# On hardly any keyboard, and nobody misses them for a moment.
$VK_F23 = 0x86; $VK_F24 = 0x87
# `tray.rs`: what Windows sends the recorder when its icon is clicked.
$WM_TRIX_TRAY = 0x8001
# And when a hotkey is pressed. `window.rs` calls the one for clips 1.
$WM_HOTKEY = 0x0312; $CLIP_HOTKEY = 1

$Uia = [System.Windows.Automation.AutomationElement]
$Gone = [System.Windows.Automation.ElementNotAvailableException]

# Asks until there is an answer, and returns that, or $null once time is up.
function Wait-For {
    param([scriptblock]$What, [double]$Seconds)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        $answer = & $What
        if ($answer) { return $answer }
        if ($clock.Elapsed.TotalSeconds -ge $Seconds) { return $null }
        Start-Sleep -Milliseconds 50
    }
}

# Whether Windows has been told not to slow it down.
function Test-FullSpeed {
    param($Process)
    $info = New-Object TrixGate.Window+THROTTLING
    $info.Version = 1
    [TrixGate.Window]::GetProcessInformation($Process.Handle, 4, [ref]$info, 12) -and $info.Control -eq 1 -and $info.State -eq 0
}

function Find-Window {
    param($Process)
    Wait-For {
        $Process.Refresh()
        if ($Process.HasExited) { throw "Trix ended with exit code $($Process.ExitCode) instead of opening" }
        if ($Process.MainWindowHandle -ne [IntPtr]::Zero) { $Process.MainWindowHandle }
    } 15
}

function Start-App {
    $process = Start-Process -FilePath $AppPath -PassThru
    # Keeps the handle, without which .NET forgets the exit code.
    $null = $process.Handle
    $handle = Find-Window $process
    if (-not $handle) { throw 'Trix opened no window within 15 s' }
    [PSCustomObject]@{ Process = $process; Handle = $handle; Root = $Uia::FromHandle($handle) }
}

# The first control whose name fits. The tree is asked anew every time: the
# window changes while it is being read.
function Find-Control {
    param($App, [string]$Name)
    foreach ($control in $App.Root.FindAll('Descendants', [System.Windows.Automation.Condition]::TrueCondition)) {
        try { if ($control.Current.Name -match $Name) { return $control } }
        catch { if ($_.Exception.GetBaseException() -isnot $Gone) { throw } }
    }
}

function Press {
    param($App, [string]$Name)
    $control = Wait-For { Find-Control $App $Name } 5
    if (-not $control) { throw "there is no '$Name' to press" }
    $way = $null
    if ($control.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$way)) { $way.Invoke() }
    # One of several.
    elseif ($control.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$way)) { $way.Select() }
    # A list to choose from.
    elseif ($control.TryGetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$way)) { $way.Expand() }
    # A switch, or a button that stays pressed.
    else { $control.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle() }
}

# The names of all controls of one kind, in their order.
function Get-Names {
    param($App, [System.Windows.Automation.ControlType]$Kind)
    $only = New-Object System.Windows.Automation.PropertyCondition $Uia::ControlTypeProperty, $Kind
    foreach ($control in $App.Root.FindAll('Descendants', $only)) {
        try { $control.Current.Name }
        catch { if ($_.Exception.GetBaseException() -isnot $Gone) { throw } }
    }
}
function Get-Clips { param($App) Get-Names $App ([System.Windows.Automation.ControlType]::ListItem) }
# How much text is there to be read, and says nothing to a screen reader.
function Get-Silent { param($App) @(Get-Names $App ([System.Windows.Automation.ControlType]::Text) | Where-Object { -not $_ }).Count }
# What the recorder has written down about a clip, and how many of its files are left.
# Both look into the $clips and $ids of the scenario that asks.
function Get-Saved { param([string]$Title) Get-Content -Raw -Encoding UTF8 -LiteralPath (Join-Path $clips "$($ids[$Title]).json") | ConvertFrom-Json }
function Get-Left { param([string]$Title) @(Get-ChildItem -LiteralPath $clips -Filter "$($ids[$Title]).*").Count }
# Something can be typed only once its field has been drawn.
function Wait-ForField {
    param($App, [string]$Name)
    [bool](Wait-For { @(Get-Names $App ([System.Windows.Automation.ControlType]::Edit)) -contains $Name } 3)
}
function Wait-ForClips {
    param($App, [int]$Count, [double]$Seconds = 5)
    [bool](Wait-For { @(Get-Clips $App).Count -eq $Count } $Seconds)
}

$Pill = '^(Ready|Paused|Not recording|Starting|Pausing)'
function Wait-ForPill {
    param($App, [string]$Name, [double]$Seconds = 5)
    [bool](Wait-For { $pill_ = Find-Control $App $Pill; $pill_ -and $pill_.Current.Name -eq $Name } $Seconds)
}
function Get-PillName { param($App) $pill_ = Find-Control $App $Pill; if ($pill_) { $pill_.Current.Name } else { '(no pill)' } }

function Send-Key {
    param($App, [int]$Key)
    $null = [TrixGate.Window]::PostMessageW($App.Handle, $WM_KEYDOWN, [IntPtr]$Key, [IntPtr]1)
    $null = [TrixGate.Window]::PostMessageW($App.Handle, $WM_KEYUP, [IntPtr]$Key, [IntPtr]0xC0000001L)
}
# Letters, as they arrive once Windows has made them of keys.
function Send-Text {
    param($App, [string]$Text)
    foreach ($letter in $Text.ToCharArray()) { $null = [TrixGate.Window]::PostMessageW($App.Handle, $WM_CHAR, [IntPtr][int]$letter, [IntPtr]1) }
}
# It is scrolled into sight before it is clicked, and hears keys only after that.
function Set-ClipHotkey {
    param($App, [int]$Key)
    Press $App '^Clip hotkey$'
    $null = Test-There $App '^Esc leaves it as it is'
    Send-Key $App $Key
}
function Get-Focused {
    param($App)
    foreach ($control in $App.Root.FindAll('Descendants', [System.Windows.Automation.Condition]::TrueCondition)) {
        try { if ($control.Current.HasKeyboardFocus) { return $control.Current.Name } }
        catch { if ($_.Exception.GetBaseException() -isnot $Gone) { throw } }
    }
    '(nothing)'
}
# The keyboard goes to another control a moment after the key.
function Wait-ForFocus {
    param($App, [string]$Name, [double]$Seconds = 3)
    [bool](Wait-For { (Get-Focused $App) -match $Name } $Seconds)
}

# The windows videos play in: all of them, or only those that can be seen.
function Get-Videos {
    param($App, [switch]$Visible)
    $video = [IntPtr]::Zero
    while ($true) {
        $video = [TrixGate.Window]::FindWindowExW($App.Handle, $video, 'TrixVideo', [NullString]::Value)
        if ($video -eq [IntPtr]::Zero) { return }
        if (-not $Visible -or [TrixGate.Window]::IsWindowVisible($video)) { $video }
    }
}
function Wait-ForVideo { param($App) [bool](Wait-For { @(Get-Videos $App -Visible).Count -eq 1 } 5) }
function Wait-ForNoVideo { param($App) [bool](Wait-For { @(Get-Videos $App -Visible).Count -eq 0 } 1) }
# The mouse has to reach the card under the video. -1 is HTTRANSPARENT.
function Test-LetsTheMouseThrough {
    param($App)
    $videos = @(Get-Videos $App -Visible)
    $videos.Count -eq 1 -and [TrixGate.Window]::SendText($videos[0], $WM_NCHITTEST, [IntPtr]::Zero, [NullString]::Value) -eq [IntPtr]-1
}

# A slider as a screen reader knows it: it has a value, and takes another one.
function Get-Slider {
    param($App, [string]$Name)
    $control = Wait-For { Find-Control $App "^$Name$" } 3
    if (-not $control) { throw "there is no slider '$Name'" }
    $control.GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern)
}
function Get-Value { param($App, [string]$Name) [math]::Round((Get-Slider $App $Name).Current.Value, 3) }
function Set-Value { param($App, [string]$Name, [double]$To) (Get-Slider $App $Name).SetValue($To) }
function Wait-ForValue {
    param($App, [string]$Name, [double]$Value, [double]$Give = 0)
    [bool](Wait-For { [math]::Abs((Get-Value $App $Name) - $Value) -le $Give } 3)
}
function Test-There { param($App, [string]$Name, [double]$Seconds = 3) [bool](Wait-For { Find-Control $App $Name } $Seconds) }
function Test-NotThere { param($App, [string]$Name, [double]$Seconds = 3) [bool](Wait-For { -not (Find-Control $App $Name) } $Seconds) }

# --- The mouse, only with -Mouse -----------------------------------------------

function Move-MouseTo {
    param($App, [double]$X, [double]$Y)
    $at = New-Object TrixGate.Window+POINT
    $at.X = [int]$X; $at.Y = [int]$Y
    # Never on what belongs to somebody else.
    $there = [TrixGate.Window]::GetAncestor([TrixGate.Window]::WindowFromPoint($at), 2)
    if ($there -ne $App.Handle) { throw "another window is at $($at.X), $($at.Y)" }
    $null = [TrixGate.Window]::SetCursorPos($at.X, $at.Y)
    Start-Sleep -Milliseconds 100
}
function Get-Box {
    param($App, [string]$Name)
    $control = Wait-For { Find-Control $App $Name } 3
    if (-not $control) { throw "there is no '$Name' to point at" }
    $control.Current.BoundingRectangle
}
# To a place in a control, as parts of its width and height.
function Move-Mouse {
    param($App, [string]$Name, [double]$Across = 0.5, [double]$Down = 0.5)
    $box = Get-Box $App $Name
    Move-MouseTo $App ($box.Left + $Across * $box.Width) ($box.Top + $Down * $box.Height)
}
function Send-Click {
    foreach ($what in 0x0002, 0x0004) { [TrixGate.Window]::MouseEvent($what, 0, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 30 }
}
function Send-Wheel { param([int]$Notches) [TrixGate.Window]::MouseEvent(0x0800, 0, 0, 120 * $Notches, [IntPtr]::Zero) }
# Takes a control by its middle and moves it so far to the right.
function Send-Drag {
    param($App, [string]$Name, [double]$By)
    $box = Get-Box $App $Name
    $x = $box.Left + $box.Width / 2; $y = $box.Top + $box.Height / 2
    Move-MouseTo $App $x $y
    [TrixGate.Window]::MouseEvent(0x0002, 0, 0, 0, [IntPtr]::Zero)
    try { foreach ($part in 0.25, 0.5, 0.75, 1.0) { Move-MouseTo $App ($x + $part * $By) $y } }
    finally { [TrixGate.Window]::MouseEvent(0x0004, 0, 0, 0, [IntPtr]::Zero) }
}
function Test-Pointer {
    $info = New-Object TrixGate.Window+CURSORINFO
    $info.Size = [System.Runtime.InteropServices.Marshal]::SizeOf($info)
    $null = [TrixGate.Window]::GetCursorInfo([ref]$info)
    $info.Flags -ne 0
}

function Close-App {
    param($App)
    $null = $App.Process.CloseMainWindow()
    $App.Process.WaitForExit(5000)
}

# Everything that runs from the Trix.exe under test, apart from one window. To be
# called as @(Get-Recorders ...), because PowerShell hands out a list of one as that
# one.
function Get-Recorders {
    param($App)
    Get-Process -Name 'Trix' -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -eq $AppPath -and (-not $App -or $_.Id -ne $App.Process.Id) }
}
function Get-Recorder {
    param($App)
    $found = Wait-For { $all = @(Get-Recorders $App); if ($all.Count -eq 1) { $all[0] } } 5
    if (-not $found) { throw "there should be one recorder, and there are $(@(Get-Recorders $App).Count)" }
    $null = $found.Handle
    $found
}

# Answers the dialog that asks for a folder. Returns whether there is one.
function Select-Folder {
    param($App, [string]$Folder)
    $dialog = Wait-For { $App.Root.FindFirst('Descendants', (New-Object System.Windows.Automation.PropertyCondition $Uia::ClassNameProperty, '#32770')) } 5
    if (-not $dialog) {
        # Not inside the window when that was not the active one.
        $mine = New-Object System.Windows.Automation.AndCondition @(
            (New-Object System.Windows.Automation.PropertyCondition $Uia::ClassNameProperty, '#32770'),
            (New-Object System.Windows.Automation.PropertyCondition $Uia::ProcessIdProperty, $App.Process.Id))
        $dialog = Wait-For { $Uia::RootElement.FindFirst('Children', $mine) } 5
    }
    if (-not $dialog) { return $false }
    New-Item -ItemType Directory -Force $Folder | Out-Null
    # Windows' own numbers for the field with the folder and the button for OK:
    # the names beside them are in the language of Windows. They are plain Win32
    # controls, which take messages and offer nothing to press to a screen reader.
    $field, $yes = foreach ($id in '1152', '1') {
        $numbered = New-Object System.Windows.Automation.PropertyCondition $Uia::AutomationIdProperty, $id
        $found = Wait-For {
            $dialog.FindAll('Descendants', $numbered) |
                Where-Object { $_.Current.NativeWindowHandle -and $_.Current.ClassName -in 'Edit', 'Button' } |
                Select-Object -First 1
        } 5
        if (-not $found) { throw "the folder dialog has no control $id" }
        [IntPtr]$found.Current.NativeWindowHandle
    }
    $null = [TrixGate.Window]::SendText($field, $WM_SETTEXT, [IntPtr]::Zero, $Folder)
    $null = [TrixGate.Window]::PostMessageW($yes, $BM_CLICK, [IntPtr]::Zero, [IntPtr]::Zero)
    $true
}

# Does something that puts something on the clipboard, which belongs to whoever sits
# here. Plain text can be put back afterwards. If there is anything else on it, this
# is left out.
function Use-Clipboard {
    param([scriptblock]$What)
    $held = [System.Windows.Forms.Clipboard]::GetDataObject()
    $kinds = if ($held) { @($held.GetFormats($false)) } else { @() }
    if (@($kinds | Where-Object { $_ -notin 'UnicodeText', 'Text', 'OEMText', 'Locale' }).Count -gt 0) {
        Write-Host '  [ -- ] left out: what is on the clipboard could not be put back'
        return
    }
    $text = [System.Windows.Forms.Clipboard]::GetText()
    try { & $What }
    finally { if ($text) { [System.Windows.Forms.Clipboard]::SetText($text) } else { [System.Windows.Forms.Clipboard]::Clear() } }
}

function Save-Picture {
    param($App, [string]$Name)
    if (-not $Pictures) { return }
    New-Item -ItemType Directory -Force $Pictures | Out-Null
    # Let the last change reach the screen.
    Start-Sleep -Milliseconds 300
    # Per monitor, or Windows hands this old program a scaled-down picture.
    $null = [TrixGate.Window]::SetThreadDpiAwarenessContext([IntPtr](-4))
    $rect = New-Object TrixGate.Window+RECT
    $null = [TrixGate.Window]::GetWindowRect($App.Handle, [ref]$rect)
    $bitmap = New-Object System.Drawing.Bitmap ($rect.Right - $rect.Left), ($rect.Bottom - $rect.Top)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $dc = $graphics.GetHdc()
    $null = [TrixGate.Window]::PrintWindow($App.Handle, $dc, 2)
    $graphics.ReleaseHdc($dc); $graphics.Dispose()
    $bitmap.Save((Join-Path $Pictures "$Name.png")); $bitmap.Dispose()
}

# Nobody is watching when a check fails. So this keeps what there was to see, and what
# a screen reader would have been told.
Rename-Item Function:\Check Write-Check
function Check {
    param([Parameter(Mandatory)][string]$Name, [Parameter(Mandatory)][bool]$Condition, [string]$Detail = '')
    Write-Check $Name $Condition $Detail
    if (-not $Condition) { Save-Trouble }
}
function Save-Trouble {
    $shown = Get-Variable app -ValueOnly -ErrorAction SilentlyContinue
    if (-not $Pictures -or -not $shown -or $shown.Process.HasExited) { return }
    $name = 'trouble-{0:00}' -f $script:Failed
    try {
        Save-Picture $shown $name
        $controls = $shown.Root.FindAll('Descendants', [System.Windows.Automation.Condition]::TrueCondition)
        $told = foreach ($control in $controls) {
            try {
                $it = $control.Current
                "$($it.ControlType.ProgrammaticName -replace '^ControlType\.')  '$($it.Name)'$(if ($it.HasKeyboardFocus) { '  <- the keyboard' })"
            }
            catch { }
        }
        $told | Out-File -FilePath (Join-Path $Pictures "$name.txt") -Encoding utf8
        Write-Host "         see $name.png and $name.txt"
    }
    catch { Write-Host "         and nothing could be kept of it: $($_.Exception.Message)" }
}

# Ends everything that runs from the Trix.exe under test. Windows first: one that is
# still there starts its recorder again.
function Stop-Ours {
    $mine = @(Get-CimInstance Win32_Process -Filter "Name = 'Trix.exe'" | Where-Object { $_.ExecutablePath -eq $AppPath })
    $windows, $recorders = $mine.Where({ $_.CommandLine -notmatch '--background' }, 'Split')
    foreach ($left in @($windows) + @($recorders) | Where-Object { $_ }) {
        Stop-Process -Id $left.ProcessId -Force -ErrorAction SilentlyContinue
        Wait-Process -Id $left.ProcessId -Timeout 5 -ErrorAction SilentlyContinue
    }
    if ($script:Stranger -and -not $script:Stranger.HasExited) {
        $script:Stranger.Kill(); $script:Stranger.WaitForExit(5000) | Out-Null
    }
}

# One that breaks off counts as failed, and the next one begins from nothing.
function Invoke-Scenario {
    param([string]$Title, [scriptblock]$What)
    if ($Only -and $Title -notmatch $Only) { return }
    ''
    $Title
    try { . $What }
    catch {
        $script:Failed++
        Write-Host "  [FAIL] it broke off in line $($_.InvocationInfo.ScriptLineNumber) -- $($_.Exception.Message)" -ForegroundColor Red
        Save-Trouble
        $null = [TrixGate.Window]::UnregisterHotKey([IntPtr]::Zero, 1)
        Stop-Ours
    }
}

# A scratch profile. `clips` is left for the scenario to create or to spoil.
function Use-Profile {
    param([string]$Name, [switch]$NeverUsed)
    $home_ = Join-Path $scratch $Name
    New-Item -ItemType Directory -Force (Join-Path $home_ 'trix') | Out-Null
    $clips = Join-Path $home_ 'clips'
    $env:APPDATA = $home_
    if ($NeverUsed) { return $clips }
    [System.IO.File]::WriteAllText((Join-Path $home_ 'trix\config.toml'), @"
clip_dir = '$clips'
replay_seconds = 5
clip_hotkey = "ctrl+alt+shift+f9"
screenshot_hotkey = "ctrl+alt+shift+f8"
clip_sound = false
screenshot_sound = false
discord_presence = false
check_for_updates = false
"@)
    $clips
}

function Connect-Recorder {
    $run = [PSCustomObject]@{ Conn = $null }
    Connect-Daemon $run
    $run.Conn
}
function Get-Settings { param($Conn) (Send-Command $Conn 'config.get').data }
function Wait-ForSetting {
    param($Conn, [string]$Name, $Value, [double]$Seconds = 3)
    [bool](Wait-For { (Get-Settings $Conn).$Name -eq $Value } $Seconds)
}

# --- Run ----------------------------------------------------------------------

$scratch = Join-Path $env:TEMP "trix-app-smoke-$PID"
$before = $env:APPDATA
$script:Stranger = $null
$expected = (Select-String -LiteralPath (Join-Path $RepoRoot 'Cargo.toml') -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
# The real sizes of the monitors, not those Windows tells programs that cannot scale.
$real = @(Get-CimInstance Win32_VideoController | Where-Object { $_.CurrentHorizontalResolution } |
    ForEach-Object { "$($_.CurrentHorizontalResolution)x$($_.CurrentVerticalResolution)" })
try {
    'Version'
    # The way the updater of 1.x asks, with a pipe in place of a console.
    $asked = New-Object System.Diagnostics.ProcessStartInfo $AppPath, '--version'
    $asked.UseShellExecute = $false; $asked.RedirectStandardOutput = $true
    $answering = [System.Diagnostics.Process]::Start($asked)
    $version = $answering.StandardOutput.ReadToEnd().Trim()
    $answering.WaitForExit(5000) | Out-Null
    $info = (Get-Item -LiteralPath $AppPath).VersionInfo
    Check 'Trix.exe says which version it is' ($version -eq "trix $expected") "'$version', expected 'trix $expected'"
    Check 'Windows calls it Trix' ($info.FileDescription -eq 'Trix' -and $info.ProductVersion -eq $expected) `
        "'$($info.FileDescription)' $($info.ProductVersion)"

    Invoke-Scenario 'The first run' {
        $clips = Use-Profile 'new' -NeverUsed
        $app = Start-App
        $asks = Test-There $app '^Which screen do you play on\?$' 10
        $conn = Connect-Recorder
        # Nobody's friends have to read on Discord that this is running.
        $null = Send-Command $conn 'config.set' @{ values = @{ discord_presence = $false } }
        Check 'it asks for the screen, and nothing is recorded yet' ($asks -and (Send-Command $conn 'status').data.state -eq 'idle')
        Check 'there is nowhere else to go' (-not (Find-Control $app '^(Clips|Shots|Settings)$') -and -not (Find-Control $app $Pill))
        Save-Picture $app 'first-run'
        Press $app '^Next$'
        $null = Test-There $app '^Press your clip hotkey$'
        # A hotkey that belongs to another program, which is this one.
        $isOurs = [TrixGate.Window]::RegisterHotKey([IntPtr]::Zero, 1, 0, $VK_F23)
        Set-ClipHotkey $app $VK_F23
        $isTaken = Test-There $app '^F23 is already taken by another program'
        Save-Picture $app 'first-run-taken'
        $null = [TrixGate.Window]::UnregisterHotKey([IntPtr]::Zero, 1)
        Set-ClipHotkey $app $VK_F24
        Check 'it says that a hotkey is taken, and another one is not' ($isOurs -and $isTaken -and (Test-There $app '^Waiting for a press'))
        $null = [TrixGate.Window]::PostMessageW([TrixGate.Window]::FindWindowW('TrixDaemonWindow', 'Trix'), $WM_HOTKEY, [IntPtr]$CLIP_HOTKEY, [IntPtr]::Zero)
        Check 'and that it was heard' (Test-There $app '^Trix received it\.$')
        Press $app '^Next$'
        $null = Test-There $app '^Where should clips go\?$'
        Press $app '^Choose another folder$'
        $chosen = (Select-Folder $app $clips) -and (Wait-ForSetting $conn 'clip_dir' $clips)
        Save-Picture $app 'first-run-folder'
        Press $app '^Finish$'
        Check 'then it records' ($chosen -and (Wait-ForPill $app 'Ready' 10)) (Get-PillName $app)
        $set = Get-Settings $conn
        Check 'with what was chosen' ($set.clip_hotkey -eq 'f24' -and $set.monitor_index -eq 0 -and $set.clip_dir -eq $clips) ($set | ConvertTo-Json -Compress)
        Check 'and the clips are there, of which there are none' (Test-There $app '^Clips$')
        Save-Picture $app 'first-run-done'
        $null = Send-Command $conn 'shutdown'
        $null = $app.Process.WaitForExit(5000)
        $null = Wait-For { @(Get-Recorders $null).Count -eq 0 } 10
    }

    Invoke-Scenario 'Opening' {
        $null = Use-Profile 'first'
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $app = Start-App
        $isReady = Wait-ForPill $app 'Ready' 10
        Check ('recording starts by itself  [{0:N1} s after the start]' -f $clock.Elapsed.TotalSeconds) $isReady (Get-PillName $app)
        $recorder = Get-Recorder $app
        $conn = Connect-Recorder
        $status = (Send-Command $conn 'status').data
        Check 'the recorder agrees' ($status.state -eq 'ready' -and $status.version -eq $expected) ($status | ConvertTo-Json -Compress)
        # It lives in a program now that tells Windows it can handle scaling. Its
        # own answers must still be in real pixels.
        $told = @((Send-Command $conn 'monitors.list').data.monitors | ForEach-Object { "$($_.width)x$($_.height)" })
        Check 'the monitor has its real size' ($real.Count -ge 1 -and $told -contains $real[0]) "$($told -join ', '), really $($real -join ', ')"
        Save-Picture $app 'ready'

        ''
        'The pill'
        Press $app '^Ready$'
        Check 'a press pauses' (Wait-ForPill $app 'Paused') (Get-PillName $app)
        Check 'and the recorder has paused' ((Send-Command $conn 'status').data.state -eq 'paused')
        Save-Picture $app 'paused'
        Press $app '^Paused$'
        Check 'another press resumes' (Wait-ForPill $app 'Ready' 10) (Get-PillName $app)
        $null = Send-Command $conn 'disarm'
        Check 'it follows a pause from elsewhere' (Wait-ForPill $app 'Paused') (Get-PillName $app)
        $null = Send-Command $conn 'arm'
        Check 'and a resume' (Wait-ForPill $app 'Ready' 10) (Get-PillName $app)

        ''
        'The keyboard'
        $visited = foreach ($i in 1..4) {
            $was = Get-Focused $app
            Send-Key $app $VK_TAB
            $null = Wait-For { (Get-Focused $app) -ne $was } 2
            Get-Focused $app
        }
        Check 'Tab goes from tab to tab and on to the pill' (($visited -join ', ') -eq 'Clips, Shots, Settings, Ready') ($visited -join ', ')
        Save-Picture $app 'keyboard'
        Send-Key $app $VK_SPACE
        Check 'Space pauses' (Wait-ForPill $app 'Paused') (Get-PillName $app)
        Check 'and the keyboard stays on the pill' ((Get-Focused $app) -eq 'Paused') (Get-Focused $app)
        Send-Key $app $VK_RETURN
        Check 'Enter resumes' (Wait-ForPill $app 'Ready' 10) (Get-PillName $app)
        $tab = Find-Control $app '^Settings$'
        $tab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
        $opened = Wait-For { (Find-Control $app '^Settings$').GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Current.IsSelected } 2
        Check 'a tab opens and says that it is open' ([bool]$opened)

        ''
        'The buttons every window has, pressed by a screen reader'
        Press $app '^Maximize$'
        Check 'Maximize fills the screen' ([bool](Wait-For { [TrixGate.Window]::IsZoomed($app.Handle) } 3))
        Press $app '^Restore$'
        Check 'Restore undoes it' ([bool](Wait-For { -not [TrixGate.Window]::IsZoomed($app.Handle) } 3))
        Press $app '^Minimize$'
        Check 'Minimize puts it away' ([bool](Wait-For { [TrixGate.Window]::IsIconic($app.Handle) } 3))

        ''
        'Starting Trix again'
        $again = Start-Process -FilePath $AppPath -PassThru
        $null = $again.Handle
        Check 'the second one leaves' ($again.WaitForExit(5000) -and $again.ExitCode -eq 0)
        $restored = Wait-For { -not [TrixGate.Window]::IsIconic($app.Handle) } 2
        Check 'and the first window is back from the taskbar' ([bool]$restored)
        Check 'there is still one window and one recorder' (@(Get-Recorders $app).Count -eq 1) "$(@(Get-Recorders $app).Count) others"

        ''
        'Closing and opening'
        Press $app '^Ready$'
        $null = Wait-ForPill $app 'Paused'
        Check 'the window closes' ((Close-App $app) -and $app.Process.ExitCode -eq 0)
        Check 'and the recorder stays' (-not $recorder.HasExited)
        # The way the tray icon opens it.
        $tray = [TrixGate.Window]::FindWindowW('TrixDaemonWindow', 'Trix')
        $null = [TrixGate.Window]::PostMessageW($tray, $WM_TRIX_TRAY, [IntPtr]::Zero, [IntPtr]$WM_LBUTTONUP)
        $process = Wait-For { $all = @(Get-Recorders $null | Where-Object { $_.Id -ne $recorder.Id }); if ($all.Count -eq 1) { $all[0] } } 5
        if (-not $process) { throw 'a click on the tray icon opened nothing' }
        $null = $process.Handle
        $handle = Find-Window $process
        $app = [PSCustomObject]@{ Process = $process; Handle = $handle; Root = $Uia::FromHandle($handle) }
        # What takes a second otherwise, for a recorder that nobody can see (`speed.rs`).
        # One that a script has started does not show it, so there is no use in timing it.
        Check 'a click on the tray icon opens it at full speed' (Test-FullSpeed $process)
        Check 'and the pause has lasted' (Wait-ForPill $app 'Paused') (Get-PillName $app)
        Check 'full speed ends once it is open' ([bool](Wait-For { -not (Test-FullSpeed $process) } 8))
        Check 'and is not for the recorder' (-not (Test-FullSpeed $recorder))
        Check 'with the same recorder' ((Get-Recorder $app).Id -eq $recorder.Id)
        Press $app '^Paused$'
        $null = Wait-ForPill $app 'Ready' 10

        ''
        'A recorder that crashes'
        $recorder.Kill()
        $null = Wait-For { $recorder.HasExited } 5
        $second = Wait-For { $all = @(Get-Recorders $app); if ($all.Count -eq 1 -and $all[0].Id -ne $recorder.Id) { $all[0] } } 10
        Check 'is brought back' ([bool]$second)
        Check 'and records again' (Wait-ForPill $app 'Ready' 10) (Get-PillName $app)
        $second.Kill()
        $why = Wait-For { Find-Control $app '^The recorder stopped$' } 5
        Check 'the second time, the window says so and waits' ([bool]$why) (Get-PillName $app)
        Check 'without starting another' (@(Get-Recorders $app).Count -eq 0)
        Save-Picture $app 'stopped'
        Press $app '^Start$'
        Check 'Start brings it back' (Wait-ForPill $app 'Ready' 10) (Get-PillName $app)

        ''
        'Quitting'
        $recorder = Get-Recorder $app
        $conn = Connect-Recorder
        $null = Send-Command $conn 'shutdown'
        Check 'the window goes with the recorder' ($app.Process.WaitForExit(5000) -and $app.Process.ExitCode -eq 0)
        Check 'the recorder ends in order' ($recorder.WaitForExit(5000) -and $recorder.ExitCode -eq 0)
        Check 'and nobody starts another' (@(Get-Recorders $null).Count -eq 0)
    }

    Invoke-Scenario 'A library of clips' {
        $clips = Use-Profile 'clips'
        & (Join-Path $PSScriptRoot 'sample-library.ps1') -Folder $clips
        $ids = @{}
        foreach ($file in Get-ChildItem -LiteralPath $clips -Filter '*.json') {
            $ids[(Get-Content -Raw -LiteralPath $file.FullName | ConvertFrom-Json).title] = $file.BaseName
        }

        $app = Start-App
        Check 'all clips are there' (Wait-ForClips $app 12 10) "$(@(Get-Clips $app).Count)"
        $latest = @(Get-Clips $app)[0]
        Check 'a screen reader hears title, length, day, time and size' ($latest -match '^Sunset 1, 0:04, Today \d\d?:\d\d( [AP]M)?, \d+') $latest
        $days = @(Get-Names $app ([System.Windows.Automation.ControlType]::Header)) + @(Get-Names $app ([System.Windows.Automation.ControlType]::Text))
        Check 'and the days with what they hold' ([bool]($days -match '^Today, 3 clips') -and [bool]($days -match '^Yesterday, 4 clips')) ($days -join ' | ')
        Send-Key $app $VK_RIGHT
        $first = Wait-ForFocus $app '^Sunset 1,'
        Send-Key $app $VK_RIGHT
        $second = Wait-ForFocus $app '^Sunset 2,'
        Send-Key $app $VK_DOWN
        Check 'the arrows lead from clip to clip and from day to day' ($first -and $second -and (Wait-ForFocus $app '^Sunset 5,')) (Get-Focused $app)
        Save-Picture $app 'clips'

        Send-Key $app $VK_SPACE
        Check 'Space plays a clip where it stands' (Wait-ForVideo $app)
        Check 'the mouse goes through the video to the card' (Test-LetsTheMouseThrough $app)
        Save-Picture $app 'preview'
        Send-Key $app $VK_SPACE
        Check 'another Space stops it' (Wait-ForNoVideo $app)
        Check 'and nothing is left of the video' ([bool](Wait-For { @(Get-Videos $app).Count -eq 0 } 3))
        Send-Key $app $VK_SPACE
        $plays = Wait-ForVideo $app
        Send-Key $app $VK_RIGHT
        Check 'an arrow stops it too, and goes on' ($plays -and (Wait-ForNoVideo $app) -and (Wait-ForFocus $app '^Sunset 6,')) (Get-Focused $app)

        Send-Key $app $VK_SPACE
        $plays = Wait-ForVideo $app
        Send-Key $app $VK_DELETE
        $asks = [bool](Wait-For { Find-Control $app '^Delete this clip\?$' } 3)
        Check 'Delete asks, and stops the video it would lie under' ($plays -and $asks -and (Wait-ForNoVideo $app))
        Save-Picture $app 'question'
        Send-Key $app $VK_ESCAPE
        $kept = Wait-For { -not (Find-Control $app '^Delete this clip\?$') } 3
        Check 'Esc keeps the clip' ([bool]$kept -and (Get-Left 'Sunset 6') -eq 3 -and (Wait-ForFocus $app '^Sunset 6,')) (Get-Focused $app)
        # As fast as fingers are: the video has hardly stopped by then.
        Send-Key $app $VK_SPACE
        $null = Wait-ForVideo $app
        Send-Key $app $VK_DELETE
        Press $app '^Delete$'
        Check 'Delete removes it, even one that has just played' ((Wait-ForClips $app 11) -and (Get-Left 'Sunset 6') -eq 0) "$(@(Get-Clips $app).Count) clips, $(Get-Left 'Sunset 6') files"
        Check 'and the keys go on with its neighbour' (Wait-ForFocus $app '^Sunset 7,') (Get-Focused $app)

        Send-Key $app $VK_APPS
        $items = @(Wait-For { $all = @(Get-Names $app ([System.Windows.Automation.ControlType]::MenuItem)); if ($all.Count -gt 0) { $all } } 3)
        Check 'the menu key opens the menu' (($items -join ', ') -eq 'Share, Favourite, Rename, Show in folder, Delete') ($items -join ', ')
        Send-Key $app $VK_DOWN
        Send-Key $app $VK_RETURN
        Check 'a clip becomes a favourite' ((Wait-ForFocus $app '^Sunset 7,.+, favourite$') -and (Get-Saved 'Sunset 7').favorite) (Get-Focused $app)
        Send-Key $app $VK_APPS
        Press $app '^Rename$'
        $field = Wait-ForFocus $app '^Title$'
        # Letters of the Turkish alphabet, which this file cannot hold.
        $title = -join [char[]](0x015E, 0x0131, 0x006B, 0x0020, 0x0067, 0x006F, 0x006C)
        Send-Text $app $title
        Send-Key $app $VK_RETURN
        $renamed = Wait-ForFocus $app "^$title,"
        Check 'and gets another title' ($field -and $renamed -and (Get-Saved 'Sunset 7').title -eq $title) "$(Get-Focused $app), saved as $((Get-Saved 'Sunset 7').title)"

        Send-Key $app $VK_RETURN
        $page = Test-There $app '^Back to the clips$'
        Send-Key $app $VK_ESCAPE
        Check 'Enter opens it, and Esc leads back to it' ($page -and (Wait-ForFocus $app "^$title,")) (Get-Focused $app)

        Press $app '^Favourites$'
        $some = Wait-ForClips $app 3
        Save-Picture $app 'favourites'
        Press $app '^Favourites$'
        Check 'the filter shows the favourites and then all of them again' ($some -and (Wait-ForClips $app 11)) "$(@(Get-Clips $app).Count)"

        Press $app '^Select$'
        $none = [bool](Wait-For { Find-Control $app '^0 selected' } 3)
        # The keys are on the button that was pressed. An arrow takes them back.
        foreach ($i in 1..2) { Send-Key $app $VK_RIGHT; Send-Key $app $VK_SPACE }
        $two = [bool](Wait-For { Find-Control $app '^2 selected' } 3)
        Check 'in Select mode Space ticks' ($none -and $two)
        Save-Picture $app 'select'
        Press $app '^Delete selected \(2\)$'
        Press $app '^Delete all 2$'
        Check 'and several go at once' ((Wait-ForClips $app 9) -and (Get-Left 'Sunset 8') + (Get-Left 'Sunset 9') -eq 0) "$(@(Get-Clips $app).Count) clips"
        Check 'which ends Select mode' ([bool](Wait-For { -not (Find-Control $app '^Selected clips$') } 3))

        # Part of a clip saved as a new one: a new clip without the screen.
        $null = Wait-ForFocus $app '^Sunset 10,'
        $was = Get-Focused $app
        $conn = Connect-Recorder
        $cut = Send-Command $conn 'library.export' @{ clip_id = $ids['Sunset 1']; start_ms = 0; end_ms = 2000; mode = 'fast' }
        $there = Wait-For { @(Get-Clips $app)[0] -match '^Sunset 1 \(trimmed\), ' } 5
        Check 'a new clip shows up by itself' ($cut.ok -and [bool]$there) "$(@(Get-Clips $app)[0])"
        Check 'and the keys stay where they were' ($was -match '^Sunset 10,' -and (Get-Focused $app) -eq $was) "$was, then $(Get-Focused $app)"
        Save-Picture $app 'new'

        Send-Key $app $VK_SPACE
        $plays = Wait-ForVideo $app
        Check 'the window closes in order while a clip plays' ($plays -and (Close-App $app) -and $app.Process.ExitCode -eq 0)
        $null = Send-Command $conn 'shutdown'
        $null = Wait-For { @(Get-Recorders $null).Count -eq 0 } 10
    }

    Invoke-Scenario 'The page of a clip' {
        $clips = Use-Profile 'page'
        & (Join-Path $PSScriptRoot 'sample-library.ps1') -Folder $clips
        $ids = @{}
        foreach ($file in Get-ChildItem -LiteralPath $clips -Filter '*.json') {
            $ids[(Get-Content -Raw -LiteralPath $file.FullName | ConvertFrom-Json).title] = $file.BaseName
        }
        $app = Start-App
        $null = Wait-ForClips $app 12 10
        foreach ($i in 1..2) { Send-Key $app $VK_RIGHT }
        $null = Wait-ForFocus $app '^Sunset 2,'
        Send-Key $app $VK_RETURN
        $plays = Wait-ForVideo $app
        $moves = [bool](Wait-For { (Get-Value $app 'Playhead') -gt 0.2 } 3)
        Check 'Enter opens a clip, and it plays' ($plays -and $moves)
        Check 'the mouse goes through the video to the page' (Test-LetsTheMouseThrough $app)
        Send-Key $app $VK_SPACE
        $paused = Test-There $app '^Play$'
        Start-Sleep -Milliseconds 300
        $at = Get-Value $app 'Playhead'; Start-Sleep -Milliseconds 300
        Check 'Space pauses it' ($paused -and (Get-Value $app 'Playhead') -eq $at) "at $at, then $(Get-Value $app 'Playhead')"

        Set-Value $app 'Playhead' 1.4
        Send-Key $app $VK_I
        $from = Wait-ForValue $app 'Trim start' 1
        Set-Value $app 'Playhead' 3
        Send-Key $app $VK_O
        Check 'I and O set both ends, the first one where the recorder can cut' ($from -and (Wait-ForValue $app 'Trim end' 3)) `
            "$(Get-Value $app 'Trim start') to $(Get-Value $app 'Trim end')"
        Check 'a screen reader hears which clip it is, and what is selected' `
            ((Test-There $app '^Clip 2 of 12$') -and (Test-There $app '^In 0:01\.0 . Out 0:03\.0 . 0:02\.0 selected$') -and (Get-Silent $app) -eq 0) `
            "$(@(Get-Names $app ([System.Windows.Automation.ControlType]::Text)) -join ' | ')"
        Save-Picture $app 'page'
        Press $app '^Export trimmed$'
        $there = Test-There $app '^Clip 3 of 13$' 5
        $cut = Get-ChildItem -LiteralPath $clips -Filter '*.json' |
            ForEach-Object { Get-Content -Raw -LiteralPath $_.FullName | ConvertFrom-Json } |
            Where-Object { $_.title -eq 'Sunset 2 (trimmed)' }
        Check 'Export trimmed saves that part, with its sound' ($there -and $cut -and $cut.has_audio -and [math]::Abs($cut.duration_ms - 2000) -le 100) `
            "$($cut | ConvertTo-Json -Compress)"
        Check 'and the page stays with its clip' (Test-There $app '^Sunset 2$')

        Press $app '^Next clip$'
        $next = (Test-There $app '^Clip 4 of 13$') -and (Test-There $app '^Sunset 3$')
        $one = [bool](Wait-For { @(Get-Videos $app).Count -eq 1 } 3)
        Check 'the next clip plays in its place' ($next -and $one -and (Wait-ForVideo $app)) "$(@(Get-Videos $app).Count) videos"
        Send-Key $app $VK_DOWN
        $quieter = Wait-ForValue $app 'Volume' 95
        $kept = Wait-For { $file = Join-Path $env:APPDATA 'trix\window.json'; (Test-Path -LiteralPath $file) -and (Get-Content -Raw -LiteralPath $file | ConvertFrom-Json).volume -eq 95 } 3
        Check 'Down makes it quieter, and that is remembered' ($quieter -and [bool]$kept)
        Save-Picture $app 'page-volume'
        $at = Get-Value $app 'Playhead'
        Press $app '^Minimize$'
        $gone = [bool](Wait-For { @(Get-Videos $app).Count -eq 0 } 3)
        $null = [TrixGate.Window]::ShowWindow($app.Handle, 9)
        Check 'minimised it gives up the video, and then goes on where it was' `
            ($gone -and (Wait-ForVideo $app) -and (Get-Value $app 'Playhead') -ge $at) "gone: $gone, $at, then $(Get-Value $app 'Playhead')"

        $null = [TrixGate.Window]::SetThreadDpiAwarenessContext([IntPtr](-4))
        function Get-Size {
            $rect = New-Object TrixGate.Window+RECT
            $null = [TrixGate.Window]::GetWindowRect($app.Handle, [ref]$rect)
            "$($rect.Right - $rect.Left)x$($rect.Bottom - $rect.Top)"
        }
        $usual = Get-Size
        Press $app '^Fullscreen$'
        $fills = [bool](Wait-For { $real -contains (Get-Size) } 3)
        Check 'fullscreen is the video and nothing else' ($fills -and (Test-NotThere $app '^Shots$') -and (Wait-ForVideo $app)) (Get-Size)
        Save-Picture $app 'fullscreen'
        Check 'its controls go' (Test-NotThere $app '^Exit fullscreen$' 4) '(they stay while the pointer is on them)'
        Save-Picture $app 'fullscreen-alone'
        Send-Key $app $VK_UP
        Check 'a key brings them back' (Test-There $app '^Exit fullscreen$')
        Send-Key $app $VK_ESCAPE
        Check 'Esc leads back to the page' ((Test-There $app '^Back to the clips$') -and (Get-Size) -eq $usual) "$(Get-Size), was $usual"

        Send-Key $app $VK_DELETE
        $asks = Test-There $app '^Delete this clip\?$'
        Save-Picture $app 'page-question'
        Press $app '^Delete$'
        $on = (Test-There $app '^Clip 4 of 12$' 5) -and (Test-There $app '^Sunset 4$')
        Check 'a clip can be deleted from its page, although it is open' ($asks -and (Get-Left 'Sunset 3') -eq 0) "$(Get-Left 'Sunset 3') files"
        Check 'and the page goes on with the next one' ($on -and (Wait-ForVideo $app))

        # Not written into: the sample library has the same file.
        foreach ($title in 'Sunset 5', 'Sunset 6') { Remove-Item -LiteralPath (Join-Path $clips "$($ids[$title]).mp4") }
        [System.IO.File]::WriteAllText((Join-Path $clips "$($ids['Sunset 6']).mp4"), 'This is no video.')
        Press $app '^Next clip$'
        Check 'a clip without its file says so' ((Test-There $app '^The video is missing from the clips folder\.$' 5) -and (Wait-ForNoVideo $app))
        Press $app '^Next clip$'
        Check 'and so does a damaged one' ((Test-There $app "^This clip can't be played" 5) -and (Wait-ForNoVideo $app))
        Save-Picture $app 'page-broken'

        if ($Mouse) {
            $was = New-Object TrixGate.Window+POINT
            $null = [TrixGate.Window]::GetCursorPos([ref]$was)
            # Over all others, without taking the keyboard from them.
            $null = [TrixGate.Window]::SetWindowPos($app.Handle, [IntPtr](-1), 0, 0, 0, 0, 0x0013)
            try {
                Press $app '^Next clip$'
                $null = Wait-ForVideo $app
                Move-Mouse $app '^Sunset 7$' 0.2 0.2
                Send-Click
                $paused = Test-There $app '^Play$'
                Send-Click
                Check 'a click on the video pauses, another goes on' ($paused -and (Test-There $app '^Pause$'))
                Send-Click
                $null = Test-There $app '^Play$'
                # The slider is there while the pointer is on the button.
                Move-Mouse $app '^Mute$'
                $level = Get-Value $app 'Volume'
                Send-Wheel -1
                Check 'the wheel on the speaker makes it quieter' (Wait-ForValue $app 'Volume' ($level - 5)) "$level, then $(Get-Value $app 'Volume')"
                # The whole clip is selected, and it is four seconds long.
                $second = ((Get-Box $app '^Trim end$').Left - (Get-Box $app '^Trim start$').Right) / 4
                Send-Drag $app '^Trim start$' (2.3 * $second)
                Check 'an end of the trim can be dragged, and stands where the cut will be' (Wait-ForValue $app 'Trim start' 2) "$(Get-Value $app 'Trim start')"

                Press $app '^Fullscreen$'
                $null = Wait-For { $real -contains (Get-Size) } 3
                $null = Wait-ForVideo $app
                Move-Mouse $app '^Sunset 7$' 0.3 0.3
                $seen = Test-Pointer
                $gone = [bool](Wait-For { -not (Test-Pointer) } 4)
                Check 'in fullscreen the pointer goes with the controls' ($seen -and $gone -and (Test-NotThere $app '^Exit fullscreen$'))
                Move-Mouse $app '^Sunset 7$' 0.31 0.3
                Check 'and comes back when it is moved' ((Test-Pointer) -and (Test-There $app '^Exit fullscreen$'))
                Move-Mouse $app '^Exit fullscreen$'
                Start-Sleep -Seconds 4
                Check 'on the controls it stays' ((Test-Pointer) -and [bool](Find-Control $app '^Exit fullscreen$'))
                Send-Click
                Check 'and a click there leads back' ((Test-There $app '^Back to the clips$') -and (Get-Size) -eq $usual)

                Send-Key $app $VK_ESCAPE
                $null = Wait-ForFocus $app '^Sunset 7,'
                Send-Key $app $VK_SPACE
                $null = Wait-ForVideo $app
                Move-Mouse $app '^Sunset 7,' 0.5 0.3
                Send-Click; Send-Click
                Check 'two clicks on a clip that plays in the list open it' (Test-There $app '^Back to the clips$')
                Send-Key $app $VK_ESCAPE
                $null = Wait-ForFocus $app '^Sunset 7,'
                Send-Key $app $VK_SPACE
                $plays = Wait-ForVideo $app
                Move-Mouse $app '^Sunset 7,' 0.5 0.3
                Send-Wheel -1
                Check 'the wheel over it scrolls, and it stops' ($plays -and (Wait-ForNoVideo $app))
                Send-Key $app $VK_RETURN
            }
            finally {
                $null = [TrixGate.Window]::SetCursorPos($was.X, $was.Y)
                $null = [TrixGate.Window]::SetWindowPos($app.Handle, [IntPtr](-2), 0, 0, 0, 0, 0x0013)
            }
        }
        else { Press $app '^Next clip$' }
        $plays = Wait-ForVideo $app
        Check 'the window closes in order while a page plays' ($plays -and (Close-App $app) -and $app.Process.ExitCode -eq 0)
        $conn = Connect-Recorder
        $null = Send-Command $conn 'shutdown'
        $null = Wait-For { @(Get-Recorders $null).Count -eq 0 } 10
    }

    Invoke-Scenario 'The screenshots' {
        $clips = Use-Profile 'shots'
        & (Join-Path $PSScriptRoot 'sample-library.ps1') -Folder $clips -Count 1 -Shots 6
        $shots = Join-Path $clips 'Screenshots'
        $app = Start-App
        $null = Wait-ForClips $app 1 10
        Press $app '^Shots$'
        Check 'all screenshots are there' (Wait-ForClips $app 6) "$(@(Get-Clips $app).Count)"
        $names = @(Get-Clips $app)
        # The sign between width and height is not in this file's alphabet.
        Check 'a screen reader hears when each was taken, and how large it is' ($names[0] -match '^Today \d\d?:\d\d( [AP]M)?, 1920.1200, \d+') $names[0]
        Send-Key $app $VK_RIGHT
        $null = Wait-ForFocus $app "^$([regex]::Escape($names[0]))$"
        Save-Picture $app 'shots'
        Send-Key $app $VK_RETURN
        $large = Test-There $app '^Screenshot 1 of 6$'
        Save-Picture $app 'shot'
        Send-Key $app $VK_RIGHT
        Check 'Enter shows one large, and an arrow the next' ($large -and (Test-There $app '^Screenshot 2 of 6$'))
        $conn = Connect-Recorder
        Use-Clipboard {
            Press $app '^Copy$'
            $copied = Wait-For { [System.Windows.Forms.Clipboard]::GetImage() } 5
            Check 'Copy puts it on the clipboard' ($copied -and $copied.Width -eq 1920 -and $copied.Height -eq 1200) "$($copied.Width)x$($copied.Height)"
        }
        Send-Key $app $VK_ESCAPE
        Check 'Esc leads back to it' (Wait-ForFocus $app "^$([regex]::Escape($names[1]))$") (Get-Focused $app)
        Send-Key $app $VK_APPS
        $items = @(Wait-For { $all = @(Get-Names $app ([System.Windows.Automation.ControlType]::MenuItem)); if ($all.Count -gt 0) { $all } } 3)
        Check 'the menu key opens the menu' (($items -join ', ') -eq 'Copy, Show in folder, Delete') ($items -join ', ')
        Send-Key $app $VK_ESCAPE
        Send-Key $app $VK_DELETE
        $asks = Test-There $app '^Delete this screenshot\?$'
        Save-Picture $app 'shot-question'
        Press $app '^Delete$'
        $left = @(Get-ChildItem -LiteralPath $shots)
        Check 'Delete asks, and then removes both files' ($asks -and (Wait-ForClips $app 5) -and @(Get-ChildItem -LiteralPath $shots).Count -eq 10) "$(@(Get-Clips $app).Count) screenshots, $($left.Count) files"

        ''
        'The settings'
        Press $app '^Settings$'
        $shown = [bool](Wait-For { (Get-Value $app 'Replay buffer') -eq 5 } 3)
        Check 'they show what is set' ($shown -and (Get-Value $app 'PC sound') -eq 100)
        $silent = Get-Silent $app
        Check 'a screen reader hears all of it' ($silent -eq 0) "$silent texts say nothing"
        Save-Picture $app 'settings'
        Set-Value $app 'Replay buffer' 6
        Check 'and can set a number' (Wait-ForSetting $conn 'replay_seconds' 6) "$((Get-Settings $conn).replay_seconds)"
        $script:Events.Clear()
        # Enter does what a click does.
        (Find-Control $app '^Replay buffer$').SetFocus()
        $null = Wait-ForFocus $app '^Replay buffer$'
        Send-Key $app $VK_RETURN
        $null = Wait-ForField $app 'Replay buffer'
        Send-Text $app '7'
        Send-Key $app $VK_RETURN
        Check 'a number can be typed' (Wait-ForSetting $conn 'replay_seconds' 7) "$((Get-Settings $conn).replay_seconds)"
        # Here the key itself is what begins it. It must not count twice.
        Send-Key $app $VK_8
        $null = Wait-ForField $app 'Replay buffer'
        Send-Key $app $VK_RETURN
        Check 'also by just beginning to' (Wait-ForSetting $conn 'replay_seconds' 8) "$((Get-Settings $conn).replay_seconds)"
        Send-Key $app $VK_UP
        Check 'and an arrow makes it more' (Wait-ForSetting $conn 'replay_seconds' 9) "$((Get-Settings $conn).replay_seconds)"
        # What the recording itself says, and not the settings. It says so in the same
        # moment as it tells everybody, and either can arrive first.
        $taken = [bool](Wait-For { (Send-Command $conn 'status').data.ring_seconds_total -eq 9 -and $script:Events -contains 'restarted' } 5)
        Check 'the recording begins anew with it, and nobody is alarmed' `
            ($taken -and -not ($script:Events -match '->') -and (Get-PillName $app) -eq 'Ready') `
            "$($script:Events -join ', '); $(Get-PillName $app)"
        Set-Value $app 'PC sound' 80
        Check 'a slider can be set' (Wait-ForSetting $conn 'system_volume' 80)

        # Far down the page, where a screen reader gets without scrolling. gpui would
        # click where it is, which is beside the window or on something else.
        Press $app '^Screenshot sound$'
        $on = Wait-ForSetting $conn 'screenshot_sound' $true
        Press $app '^Capture method$'
        $list = @(Wait-For { $all = @(Get-Clips $app); if ($all.Count -gt 0) { $all } } 3)
        Check 'what has been scrolled away can be pressed all the same' ($on -and $list.Count -eq 3) "switched: $on, $($list -join ', ')"
        Save-Picture $app 'settings-list'
        $script:Events.Clear()
        Press $app '^Desktop Duplication$'
        $set = Wait-ForSetting $conn 'capture_method' 'dd'
        $anew = [bool](Wait-For { $null = Send-Command $conn 'status'; $script:Events -contains 'restarted' } 5)
        Check 'a list changes how the screen is recorded' ($set -and $anew -and (Wait-ForPill $app 'Ready' 5)) "$($script:Events -join ', '); $(Get-PillName $app)"

        $isOurs = [TrixGate.Window]::RegisterHotKey([IntPtr]::Zero, 1, 0, $VK_F23)
        Set-ClipHotkey $app $VK_F23
        $isTaken = (Wait-ForSetting $conn 'clip_hotkey' 'f23') -and (Test-There $app '^F23 is already taken')
        Save-Picture $app 'settings-hotkey'
        $null = [TrixGate.Window]::UnregisterHotKey([IntPtr]::Zero, 1)
        Set-ClipHotkey $app $VK_F24
        $isFree = (Wait-ForSetting $conn 'clip_hotkey' 'f24') -and (Test-NotThere $app '^F2\d is already taken')
        Check 'a hotkey is set by pressing it, and one that is taken is told' ($isOurs -and $isTaken -and $isFree) `
            "ours: $isOurs, taken: $isTaken, free: $isFree, $((Get-Settings $conn).clip_hotkey)"
        $device = Find-Control $app '^Input device$'
        $device.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
        $says = Wait-For { $it = Find-Control $app '^(Input detected|No signal|Too loud|Microphone unavailable)'; if ($it) { $it.Current.Name } } 5
        Check "it says how loud the microphone is  [$says]" ([bool]$says)
        Save-Picture $app 'settings-microphone'

        # Sharing: the part of Trix that sends clips begins, and refuses what cannot be the
        # address of a channel. It does not ask Discord about that.
        (Find-Control $app '^Webhook URL$').SetFocus()
        $null = Wait-ForFocus $app '^Webhook URL$'
        Send-Key $app $VK_RETURN
        # The field that comes now has the name of what was there before.
        Start-Sleep -Milliseconds 300
        Send-Text $app 'https://example.com/1'
        Send-Key $app $VK_RETURN
        Check 'what cannot be the address of a channel is refused' (Test-There $app '^That is no webhook URL\.')
        Save-Picture $app 'settings-sharing'
        Use-Clipboard {
            Press $app '^Copy diagnostic info$'
            $told = Wait-For { $text = [System.Windows.Forms.Clipboard]::GetText(); if ($text -match "Trix $([regex]::Escape($expected))") { $text } } 5
            Check 'the diagnostic info names no folder and nobody' ($told -and $told -notmatch [regex]::Escape($env:USERNAME) -and $told -notmatch ':\\') "$told"
        }
        $null = Send-Command $conn 'shutdown'
        $null = $app.Process.WaitForExit(5000)
        $null = Wait-For { @(Get-Recorders $null).Count -eq 0 } 10
    }

    $strangers = [ordered]@{ 'a recorder from another folder' = $AppPath }
    if ($OldRecorder) { $strangers["the recorder of $OldRecorder"] = $OldRecorder }
    foreach ($name in $strangers.Keys) {
        Invoke-Scenario "In the way: $name" {
            $null = Use-Profile "stranger-$($strangers.Keys.Count)"
            $elsewhere = Join-Path $scratch ('elsewhere-' + [guid]::NewGuid().ToString('N').Substring(0, 6))
            New-Item -ItemType Directory -Force $elsewhere | Out-Null
            Copy-Item -LiteralPath $strangers[$name] -Destination $elsewhere
            $exe = Join-Path $elsewhere (Split-Path -Leaf $strangers[$name])
            $options = @{ FilePath = $exe; PassThru = $true }
            if ($strangers[$name] -eq $AppPath) { $options.ArgumentList = '--background' }
            $script:Stranger = Start-Process @options
            $null = $script:Stranger.Handle
            $conn = Connect-Recorder
            $null = Send-Command $conn 'arm'
            $app = Start-App
            Check 'it is asked to go, and does' ($script:Stranger.WaitForExit(20000) -and $script:Stranger.ExitCode -eq 0)
            Check 'ours takes its place and records' ((Wait-ForPill $app 'Ready' 15) -and @(Get-Recorders $app).Count -eq 1) (Get-PillName $app)
            $conn = Connect-Recorder
            $null = Send-Command $conn 'shutdown'
            $null = $app.Process.WaitForExit(5000)
            $null = Wait-For { @(Get-Recorders $null).Count -eq 0 } 10
        }
    }

    # The game is Trix's own window. It is in front anyway, and it can be closed.
    Invoke-Scenario 'A game with settings of its own' {
        $null = Use-Profile 'game'
        $app = Start-App
        $null = Wait-ForPill $app 'Ready' 10
        Check 'its window is in front, or the rest says nothing' ([TrixGate.Window]::GetForegroundWindow() -eq $app.Handle)
        $conn = Connect-Recorder
        Press $app '^Settings$'
        Press $app '^Games$'
        Press $app '^Add a game$'
        Check 'a game can be picked from what is open, or by its file' (Test-There $app '^Choose its file')
        Send-Key $app $VK_ESCAPE
        Check 'Esc closes that list' (Test-NotThere $app '^Choose its file')
        $game = @{ exe = 'Trix.exe'; name = 'A game'; settings = @{ replay_seconds = 8 } }
        $null = Send-Command $conn 'games.set' @{ game = $game }
        Check 'one that somebody else has added is there as well' (Test-There $app '^A game$')
        $named = "Ready $([char]0xB7) A game"
        Check 'the pill says which game is in front' (Wait-ForPill $app $named 8) (Get-PillName $app)
        # A second later than the pill, so that a glance at a game costs nobody the buffer.
        $counts = Wait-For { $now = (Send-Command $conn 'status').data; $now.game -eq 'A game' -and $now.ring_seconds_total -eq 8 } 5
        Check 'and its settings count for the recording' ([bool]$counts) ((Send-Command $conn 'status').data | ConvertTo-Json -Compress)

        Press $app '^A game$'
        Check 'its page shows what it has of its own' (Wait-ForValue $app 'Replay buffer' 8)
        Save-Picture $app 'game'
        Set-Value $app 'Replay buffer' 3
        $counts = Wait-For { (Send-Command $conn 'status').data.ring_seconds_total -eq 3 } 8
        Check 'what is changed there counts for the recording' ([bool]$counts)
        Check 'and for nothing else' ((Get-Settings $conn).replay_seconds -eq 5) (Get-Settings $conn).replay_seconds
        $null = Wait-ForPill $app $named 8

        Check 'the game is closed' (Close-App $app)
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $held = (Send-Command $conn 'status').data.game
        $over = Wait-For { -not (Send-Command $conn 'status').data.game } 10
        Check ('it counts until the buffer has forgotten it  [{0:N1} s]' -f $clock.Elapsed.TotalSeconds) `
            ($held -eq 'A game' -and $over -and $clock.Elapsed.TotalSeconds -ge 2) "game '$held' at first"
        $usual = Wait-For { $now = (Send-Command $conn 'status').data; $now.state -eq 'ready' -and $now.ring_seconds_total -eq 5 } 8
        Check 'and then the usual settings are back' ([bool]$usual)
        $null = Send-Command $conn 'shutdown'
        $null = Wait-For { @(Get-Recorders $null).Count -eq 0 } 10
    }

    Invoke-Scenario 'A clips folder that cannot be used' {
        $clips = Use-Profile 'folder'
        [System.IO.File]::WriteAllText($clips, 'a file where the folder should be')
        $app = Start-App
        Check 'the pill says that nothing is recorded' (Wait-ForPill $app 'Not recording' 10) (Get-PillName $app)
        $bar = Find-Control $app 'clips folder can.t be used'
        Check 'a line says why' ([bool]$bar)
        Save-Picture $app 'problem'
        Press $app '^Choose folder$'
        $better = Join-Path $scratch 'better clips'
        Check 'Choose folder asks for one' (Select-Folder $app $better)
        Check 'with another folder it records at once' (Wait-ForPill $app 'Ready' 8) (Get-PillName $app)
        Check 'and the line is gone' (-not (Find-Control $app 'clips folder can.t be used'))
        $conn = Connect-Recorder
        $saved = (Send-Command $conn 'config.get').data.clip_dir
        Check 'the choice is in the settings' ($saved -eq $better) $saved
        $null = Send-Command $conn 'shutdown'
        $null = $app.Process.WaitForExit(5000)
    }
}
finally {
    Stop-Ours
    $env:APPDATA = $before
    if ($script:Failed -eq 0) { Remove-Item -Recurse -Force $scratch -ErrorAction SilentlyContinue }
    else { Write-Host "profiles kept in $scratch" }
}

''
if ($script:Failed -gt 0) {
    Write-Host "APP GATE FAILED  ($script:Passed passed, $script:Failed failed)" -ForegroundColor Red
    exit 1
}
Write-Host "APP GATE PASSED  ($script:Passed checks)" -ForegroundColor Green
