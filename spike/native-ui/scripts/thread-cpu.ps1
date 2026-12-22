# Which threads of a UI process burn CPU while it is visible, and while minimized?
param(
    [Parameter(Mandatory)] [string] $Exe,
    [int] $Sec = 10
)
$ErrorActionPreference = 'Stop'

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class ThreadInfo {
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern IntPtr OpenThread(uint access, bool inherit, uint id);
    [DllImport("kernel32.dll")]
    static extern bool CloseHandle(IntPtr h);
    [DllImport("kernel32.dll")]
    static extern int GetThreadDescription(IntPtr h, out IntPtr desc);
    [DllImport("kernel32.dll")]
    static extern IntPtr LocalFree(IntPtr p);
    public static string Name(uint id) {
        IntPtr h = OpenThread(0x0800, false, id); // THREAD_QUERY_LIMITED_INFORMATION
        if (h == IntPtr.Zero) return "";
        try {
            IntPtr p;
            if (GetThreadDescription(h, out p) < 0 || p == IntPtr.Zero) return "";
            string s = Marshal.PtrToStringUni(p);
            LocalFree(p);
            return s;
        } finally { CloseHandle(h); }
    }
    public delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr l);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
    public static IntPtr Window(uint pid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            uint p; GetWindowThreadProcessId(h, out p);
            if (p == pid && IsWindowVisible(h)) { found = h; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }
}
'@

function Snap($p) {
    $p.Refresh()
    $map = @{}
    foreach ($t in $p.Threads) {
        try { $map[[uint32]$t.Id] = $t.TotalProcessorTime.TotalMilliseconds } catch {}
    }
    return $map
}

function Sample($p, $label) {
    $a = Snap $p
    Start-Sleep -Seconds $Sec
    $b = Snap $p
    $rows = foreach ($id in $b.Keys) {
        $before = if ($a.ContainsKey($id)) { $a[$id] } else { 0 }
        [pscustomobject]@{ state = $label; thread = $id; name = [ThreadInfo]::Name($id); ms_per_s = [math]::Round(($b[$id] - $before) / $Sec, 2) }
    }
    $total = ($rows | Measure-Object ms_per_s -Sum).Sum
    "$label total: $([math]::Round($total, 2)) ms/s over $($rows.Count) threads"
    $rows | Where-Object ms_per_s -gt 0.05 | Sort-Object ms_per_s -Descending | Select-Object -First 8 | Format-Table -AutoSize | Out-String -Width 160
}

$p = Start-Process -FilePath $Exe -PassThru
try {
    $hwnd = [IntPtr]::Zero
    for ($i = 0; $i -lt 100 -and $hwnd -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 100; $hwnd = [ThreadInfo]::Window([uint32]$p.Id) }
    if ($hwnd -eq [IntPtr]::Zero) { throw "no window" }
    Start-Sleep -Seconds 6
    Sample $p 'visible'
    [void][ThreadInfo]::ShowWindow($hwnd, 6)  # SW_MINIMIZE
    Start-Sleep -Seconds 3
    Sample $p 'minimized'
} finally {
    if (-not $p.HasExited) { [void]$p.CloseMainWindow(); if (-not $p.WaitForExit(5000)) { Stop-Process -Id $p.Id -Force } }
    "closed; left: $(@(Get-Process -Id $p.Id -ErrorAction SilentlyContinue).Count)"
}
