# A small window at the top left that keeps changing, for the gates that record.
#
# Windows delivers pictures of the screen only when something on it changes. A still
# screen makes about three a second, which is too few to say anything about memory,
# lost frames or the length of a clip: a clip can only begin at every sixtieth picture.
#
# It is a program of its own, so that it goes on whatever the gate is doing, and Windows
# is asked not to slow it down like other things nobody works with. It ends with the
# gate, however that ends. It counts how often it has changed where that can be seen, so
# that a gate that gets too few pictures can say whose fault it is.

# Everything it needs goes into $Folder, which is the gate's to delete.
function Start-MovingWindow {
    param([Parameter(Mandatory)][string]$Folder)
    $program = Join-Path $Folder 'moving-window.ps1'
    $moves = Join-Path $Folder 'moves.txt'
    @'
param([int]$Gate, [string]$Moves)
Add-Type -ReferencedAssemblies System.Windows.Forms, System.Drawing -TypeDefinition @"
using System;
using System.Drawing;
using System.IO;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Windows.Forms;
// Above everything else from the start, and never with the focus. TopMost asks for both
// at once, and gets neither when somebody has just worked with another program: then the
// window stands behind that one, and what is recorded is a still screen.
public class MovingWindow : Form {
  [StructLayout(LayoutKind.Sequential)] struct THROTTLING { public uint Version, Control, State; }
  [DllImport("kernel32.dll")] static extern bool SetProcessInformation(IntPtr process, int what, ref THROTTLING info, int size);
  [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int width, int height, uint how);
  [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point at);
  [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr window, uint which);
  protected override bool ShowWithoutActivation { get { return true; } }
  protected override CreateParams CreateParams { get { var p = base.CreateParams; p.ExStyle |= 0x08000008; return p; } }

  readonly Label label = new Label { Dock = DockStyle.Fill, ForeColor = Color.Gainsboro, TextAlign = ContentAlignment.MiddleCenter, Font = new Font("Consolas", 11) };
  readonly Timer timer = new Timer { Interval = 10 };
  readonly Process gate;
  readonly string file;
  int tick, seen;

  public MovingWindow(int gate, string file) {
    this.gate = Process.GetProcessById(gate); this.file = file;
    var full = new THROTTLING { Version = 1, Control = 5, State = 0 };
    SetProcessInformation(Process.GetCurrentProcess().Handle, 4, ref full, 12);
    FormBorderStyle = FormBorderStyle.None; StartPosition = FormStartPosition.Manual; ShowInTaskbar = false;
    Size = new Size(420, 54); Location = new Point(60, 60); BackColor = Color.FromArgb(20, 22, 26);
    Controls.Add(label);
    timer.Tick += delegate { Move_(); };
    timer.Start();
  }

  void Move_() {
    if (tick++ % 64 == 0) {
      if (gate.HasExited) { Close(); return; }
      // Shown as well: this process is started hidden so that no console shows, and
      // Windows applies that to the first window it opens. In front again, if something
      // else that is always in front has come up meanwhile.
      SetWindowPos(Handle, (IntPtr)(-1), 0, 0, 0, 0, 0x53);
    }
    int at = tick % 24;
    label.Text = "measuring Trix  [" + new string(' ', at) + "<##>" + new string(' ', 24 - at) + "]";
    label.Refresh();
    if (GetAncestor(WindowFromPoint(PointToScreen(new Point(Width / 2, Height / 2))), 2) == Handle) seen++;
    if (tick % 16 == 0) File.WriteAllText(file, seen.ToString());
  }
}
"@
[System.Windows.Forms.Application]::Run((New-Object MovingWindow $Gate, $Moves))
'@ | Out-File -FilePath $program -Encoding utf8
    $process = Start-Process powershell -PassThru -WindowStyle Hidden -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass',
        '-File', "`"$program`"", '-Gate', $PID, '-Moves', "`"$moves`""
    [PSCustomObject]@{ Process = $process; Moves = $moves }
}

# How often it has changed so far where that can be seen.
function Get-Moves {
    param($Window)
    try { [int][System.IO.File]::ReadAllText($Window.Moves) } catch { 0 }
}

function Stop-MovingWindow {
    param($Window)
    if ($Window -and -not $Window.Process.HasExited) { $Window.Process.Kill(); $null = $Window.Process.WaitForExit(3000) }
}
