param([int]$ProcessId, [string]$OutputPath, [switch]$DiagnosticsOnly)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class FixtureScreen {
 [StructLayout(LayoutKind.Sequential)]
 public struct RECT { public int L,T,R,B; }
 [StructLayout(LayoutKind.Sequential)]
 public struct MONITORINFO { public int cbSize; public RECT monitor, work; public int flags; }
 [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
 [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
 [DllImport("user32.dll")] public static extern IntPtr MonitorFromWindow(IntPtr hwnd, uint flags);
 [DllImport("user32.dll", EntryPoint="GetMonitorInfoW")] public static extern bool GetMonitorInfo(IntPtr monitor, ref MONITORINFO info);
 public static MONITORINFO WorkArea(IntPtr hwnd) {
   var info = new MONITORINFO();
   info.cbSize = Marshal.SizeOf(typeof(MONITORINFO));
   if (!GetMonitorInfo(MonitorFromWindow(hwnd, 2), ref info))
     throw new InvalidOperationException("Monitor work area is unavailable");
   return info;
 }
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
}
'@
if ([FixtureScreen]::SetThreadDpiAwarenessContext([IntPtr]::new(-4)) -eq [IntPtr]::Zero) {
  throw "Could not enable per-monitor DPI awareness"
}
$waitSeconds = if ($DiagnosticsOnly) { 60 } else { 10 }
$deadline = [DateTime]::UtcNow.AddSeconds($waitSeconds)
do {
  $proc = Get-Process -Id $ProcessId
  $proc.Refresh()
  $handle = $proc.MainWindowHandle
  if ($handle -ne [IntPtr]::Zero) {
    if ($DiagnosticsOnly) { break }
    [FixtureScreen]::SetForegroundWindow($handle) | Out-Null
    if ([FixtureScreen]::GetForegroundWindow() -eq $handle) { break }
  }
  Start-Sleep -Milliseconds 100
} while ([DateTime]::UtcNow -lt $deadline)
if ($handle -eq [IntPtr]::Zero -or (-not $DiagnosticsOnly -and [FixtureScreen]::GetForegroundWindow() -ne $handle)) {
  throw 'Could not foreground the fixture window on the interactive desktop'
}
$rect = New-Object FixtureScreen+RECT
if (-not [FixtureScreen]::GetWindowRect($handle, [ref]$rect)) { throw "Fixture window rect is unavailable" }
if ($DiagnosticsOnly) {
  $work = [FixtureScreen]::WorkArea($handle).work
  $diagnostics = [ordered]@{
    windowRect = [ordered]@{ left = $rect.L; top = $rect.T; right = $rect.R; bottom = $rect.B }
    monitorWorkArea = [ordered]@{ left = $work.L; top = $work.T; right = $work.R; bottom = $work.B }
    dpiScale = [FixtureScreen]::GetDpiForWindow($handle) / 96.0
    fullyInside = ($rect.L -ge $work.L -and $rect.T -ge $work.T -and $rect.R -le $work.R -and $rect.B -le $work.B)
  }
  [IO.File]::WriteAllText($OutputPath, ($diagnostics | ConvertTo-Json -Depth 3))
  exit
}
$width = $rect.R - $rect.L
$height = $rect.B - $rect.T
$image = New-Object System.Drawing.Bitmap($width, $height)
try {
  $graphics = [System.Drawing.Graphics]::FromImage($image)
  try { $graphics.CopyFromScreen($rect.L, $rect.T, 0, 0, $image.Size) }
  finally { $graphics.Dispose() }
  if ($image.GetPixel([int]($width/2), [int]($height/2)).ToArgb() -eq -16777216 -and $image.GetPixel(15,15).ToArgb() -eq -16777216) {
    throw "The interactive desktop returned a black frame"
  }
  $image.Save($OutputPath, [System.Drawing.Imaging.ImageFormat]::Png)
} finally { $image.Dispose() }
