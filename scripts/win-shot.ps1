# Screenshot the running image-viewer window on Windows.
#
# Driven by scripts/win.sh; not called directly from WSL. Writes a PNG under
# D:\temp\image-viewer\shots (WSL can read it back through /mnt/d) and prints
# "<windows path>|<width>x<height>".

param(
    [string]$Name = "win"
)

$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public struct WinRect {
    public int Left;
    public int Top;
    public int Right;
    public int Bottom;
}

public static class WinCapture {
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out WinRect rect);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr hWnd, int attribute, out WinRect rect, int size);
}
"@

# Physical pixels: without this the capture is scaled on a non-100% display.
[WinCapture]::SetProcessDPIAware() | Out-Null

$process = Get-Process -Name image-viewer -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $process) {
    [Console]::Error.WriteLine("image-viewer is not running; start it with scripts/win.sh run")
    exit 1
}
if ($process.MainWindowHandle -eq [IntPtr]::Zero) {
    [Console]::Error.WriteLine("image-viewer has no main window yet")
    exit 1
}

[WinCapture]::SetForegroundWindow($process.MainWindowHandle) | Out-Null
Start-Sleep -Milliseconds 400

# DWMWA_EXTENDED_FRAME_BOUNDS (9) drops the invisible resize border that
# GetWindowRect includes, so the capture does not pick up the desktop edges.
$rect = New-Object WinRect
$dwm = [WinCapture]::DwmGetWindowAttribute($process.MainWindowHandle, 9, [ref]$rect, 16)
if ($dwm -ne 0) {
    if (-not [WinCapture]::GetWindowRect($process.MainWindowHandle, [ref]$rect)) {
        [Console]::Error.WriteLine("GetWindowRect failed")
        exit 1
    }
}
$width = $rect.Right - $rect.Left
$height = $rect.Bottom - $rect.Top
if ($width -le 0 -or $height -le 0) {
    [Console]::Error.WriteLine("window has no area ($width x $height)")
    exit 1
}

$bitmap = New-Object System.Drawing.Bitmap($width, $height)
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
try {
    $graphics.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bitmap.Size)
    $dir = "D:\temp\image-viewer\shots"
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $path = Join-Path $dir ("{0}.png" -f $Name)
    $bitmap.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    "{0}|{1}x{2}" -f $path, $width, $height
}
finally {
    $graphics.Dispose()
    $bitmap.Dispose()
}
