param(
    [string]$Action = "shot",
    [string]$TitleContains = "GPUI",
    [string]$Out = "D:\temp\gpui-slice\shot.png",
    [string]$Keys = "",
    [int]$X = 0,
    [int]$Y = 0,
    [int]$X2 = 0,
    [int]$Y2 = 0,
    [int]$WheelDelta = 120
)
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public class Win {
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc f, IntPtr lParam);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr hWnd, StringBuilder s, int n);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT r);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int X, int Y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint dwFlags, uint dx, uint dy, uint dwData, UIntPtr dwExtraInfo);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    public static IntPtr Find(string sub) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            var sb = new StringBuilder(512);
            GetWindowText(h, sb, 512);
            if (IsWindowVisible(h) && sb.ToString().Contains(sub)) { found = h; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }
    public static void Click(int x, int y) {
        SetCursorPos(x, y);
        System.Threading.Thread.Sleep(120);
        mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(80);
        mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero);
    }
    public static void Drag(int x1, int y1, int x2, int y2) {
        SetCursorPos(x1, y1);
        System.Threading.Thread.Sleep(160);
        mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(160);
        for (int i = 1; i <= 8; i++) {
            int x = x1 + (x2 - x1) * i / 8;
            int y = y1 + (y2 - y1) * i / 8;
            SetCursorPos(x, y);
            System.Threading.Thread.Sleep(40);
        }
        System.Threading.Thread.Sleep(120);
        mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero);
    }
    public static void Wheel(int x, int y, int delta) {
        SetCursorPos(x, y);
        System.Threading.Thread.Sleep(150);
        mouse_event(0x0800, 0, 0, unchecked((uint)delta), UIntPtr.Zero);
    }
}
"@
$h = [Win]::Find($TitleContains)
if ($h -eq [IntPtr]::Zero) { Write-Error "window not found"; exit 1 }
[Win]::SetForegroundWindow($h) | Out-Null
$procId = 0
[Win]::GetWindowThreadProcessId($h, [ref]$procId) | Out-Null
$wshell = New-Object -ComObject WScript.Shell
$wshell.AppActivate($procId) | Out-Null
Start-Sleep -Milliseconds 350
$r = New-Object Win+RECT
[Win]::GetWindowRect($h, [ref]$r) | Out-Null
$w = $r.Right - $r.Left
$hh = $r.Bottom - $r.Top
$title = New-Object System.Text.StringBuilder 512
[Win]::GetWindowText($h, $title, 512) | Out-Null
Write-Output "window '$($title.ToString())' rect=$($r.Left),$($r.Top) ${w}x${hh}"

switch ($Action) {
    "shot" {
        New-Item -ItemType Directory -Force -Path (Split-Path $Out) | Out-Null
        $bmp = New-Object System.Drawing.Bitmap $w, $hh
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.CopyFromScreen($r.Left, $r.Top, 0, 0, $bmp.Size)
        $bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
        $g.Dispose()
        $bmp.Dispose()
        Write-Output "saved $Out"
    }
    "click" {
        [Win]::Click($r.Left + $X, $r.Top + $Y)
        Write-Output "clicked $X,$Y"
    }
    "drag" {
        [Win]::Drag($r.Left + $X, $r.Top + $Y, $r.Left + $X2, $r.Top + $Y2)
        Write-Output "dragged $X,$Y -> $X2,$Y2"
    }
    "wheel" {
        [Win]::Wheel($r.Left + $X, $r.Top + $Y, $WheelDelta)
        Write-Output "wheeled $WheelDelta at $X,$Y"
    }
    "keys" {
        [System.Windows.Forms.SendKeys]::SendWait($Keys)
        Write-Output "sent keys $Keys"
    }
    "close" {
        [Win]::Click($r.Left + ($w - 20), $r.Top + 12)
        Write-Output "closed via client-area click (prototype has no titlebar)"
    }
    default { Write-Error "unknown action $Action"; exit 2 }
}
