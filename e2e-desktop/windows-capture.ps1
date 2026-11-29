param([int]$ProcessId, [string]$OutputPath)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class FixtureScreen {
 [StructLayout(LayoutKind.Sequential)]
 public struct RECT { public int L,T,R,B; }
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
}
'@
$proc = Get-Process -Id $ProcessId
$proc.Refresh()
$handle = $proc.MainWindowHandle
if ($handle -eq [IntPtr]::Zero) { throw "Fixture window handle is unavailable" }
[FixtureScreen]::SetForegroundWindow($handle) | Out-Null
$rect = New-Object FixtureScreen+RECT
if (-not [FixtureScreen]::GetWindowRect($handle, [ref]$rect)) { throw "Fixture window rect is unavailable" }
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
