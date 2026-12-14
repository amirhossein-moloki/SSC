param([int]$X = 980, [int]$Y = 60, [int]$Width = 920, [int]$Height = 980)
# Moves every visible ssc-app window (the bench viewer instance) to a fixed
# rectangle so it never covers the animated benchmark region.
# shortcut: no topmost pinning; SetWindowPos(HWND_TOPMOST) blocked the bench
# for 10 min in runs i/d1 (restore only if occlusion throttling is measured).
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class SscBenchWin {
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int hgt, bool repaint);
}
"@
$moved = 0
foreach ($p in (Get-Process ssc-app -ErrorAction SilentlyContinue)) {
  $h = $p.MainWindowHandle
  if ($h -eq 0) { continue }
  if ([SscBenchWin]::MoveWindow($h, $X, $Y, $Width, $Height, $true)) { $moved++ }
}
Write-Output "moved=$moved"
