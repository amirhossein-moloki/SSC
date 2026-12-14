param([int]$Seconds = 60, [int]$Width = 900, [int]$Height = 640, [string]$Mode = "default")
# Moving-content generator for FPS/latency benchmarks: a borderless window that
# repaints in a tight GDI loop (hundreds of paints per second; DWM composes
# at the display refresh), so DXGI Desktop Duplication sees continuous
# change. Not topmost and offset left, so a viewer window on the same
# desktop stays visible.
# Modes: default = six orbiting blocks; motion = fast full-width sweeps
# (high motion vectors, cheap to encode); detail = dense pre-rendered
# texture scrolling under a moving overlay (expensive to encode).
Add-Type -AssemblyName System.Windows.Forms, System.Drawing | Out-Null
Add-Type @"
using System.Runtime.InteropServices;
public class SscBenchTimer {
  [DllImport("winmm.dll")] public static extern uint timeBeginPeriod(uint ms);
  [DllImport("winmm.dll")] public static extern uint timeEndPeriod(uint ms);
}
public class SscBenchGdi {
  [DllImport("user32.dll")] public static extern System.IntPtr GetDC(System.IntPtr hwnd);
  [DllImport("user32.dll")] public static extern int ReleaseDC(System.IntPtr hwnd, System.IntPtr hdc);
  [DllImport("gdi32.dll")] public static extern bool BitBlt(System.IntPtr dst, int x, int y, int w, int h,
    System.IntPtr src, int sx, int sy, int rop);
}
"@

[SscBenchTimer]::timeBeginPeriod(1) | Out-Null

$form = New-Object System.Windows.Forms.Form
$form.Text = "ssc-bench-animate"
$form.FormBorderStyle = [System.Windows.Forms.FormBorderStyle]::None
$form.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
$form.Location = New-Object System.Drawing.Point(8, 8)
$form.Size = New-Object System.Drawing.Size($Width, $Height)
# Topmost: an occluded animation window stops changing visibly, so DWM stops
# presenting and DXGI duplication delivers only a few frames per second.
$form.TopMost = $true
$form.ShowInTaskbar = $false
$form.BackColor = [System.Drawing.Color]::Black

$colors = @(
  [System.Drawing.Color]::FromArgb(255, 255, 51, 68),
  [System.Drawing.Color]::FromArgb(255, 51, 255, 102),
  [System.Drawing.Color]::FromArgb(255, 51, 136, 255),
  [System.Drawing.Color]::FromArgb(255, 255, 204, 0),
  [System.Drawing.Color]::FromArgb(255, 255, 68, 255),
  [System.Drawing.Color]::FromArgb(255, 68, 255, 255)
)
$brushes = $colors | ForEach-Object { New-Object System.Drawing.SolidBrush $_ }
$textBrush = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::White)
$font = New-Object System.Drawing.Font("Segoe UI", 26, [System.Drawing.FontStyle]::Bold)
$state = @{ tick = 0 }

# Detail scene: one dense, high-entropy bitmap (deterministic LCG so two runs
# see the same content), scrolled under a moving overlay at every paint.
$detail = $null
$detailW = $Width * 2
if ($Mode -eq "detail") {
  $detail = New-Object System.Drawing.Bitmap($detailW, $Height, [System.Drawing.Imaging.PixelFormat]::Format32bppPArgb)
  $dg = [System.Drawing.Graphics]::FromImage($detail)
  $dg.Clear([System.Drawing.Color]::FromArgb(255, 24, 24, 28))
  $rnd = 123456789
  $dbrushes = @()
  for ($c = 0; $c -lt 12; $c++) {
    $rnd = (1103515245 * $rnd + 12345) % 2147483648
    $r = 30 + ($rnd % 200)
    $rnd = (1103515245 * $rnd + 12345) % 2147483648
    $gcol = 30 + ($rnd % 200)
    $rnd = (1103515245 * $rnd + 12345) % 2147483648
    $b = 30 + ($rnd % 200)
    $dbrushes += New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(255, $r, $gcol, $b))
  }
  # Fine 1-2 px structure keeps the DCT busy; random short strokes and dots.
  for ($i = 0; $i -lt 24000; $i++) {
    $rnd = (1103515245 * $rnd + 12345) % 2147483648; $x = $rnd % $detailW
    $rnd = (1103515245 * $rnd + 12345) % 2147483648; $y = $rnd % $Height
    $rnd = (1103515245 * $rnd + 12345) % 2147483648
    $bi = $rnd % $dbrushes.Count
    $len = 2 + (($rnd / 7) % 6)
    $dg.FillRectangle($dbrushes[$bi], [single]$x, [single]$y, [single]$len, 1)
  }
  $dg.Dispose()
  $penGrid = New-Object System.Drawing.Pen ([System.Drawing.Color]::FromArgb(90, 255, 255, 255)), 1
}

$form.Add_Paint({
  param($sender, $e)
  $g = $e.Graphics
  $t = $state.tick * 0.004
  switch ($Mode) {
    "motion" {
      # Five wide bars sweeping across the full width at different speeds,
      # plus a fast diagonal block: every pixel changes every paint.
      $g.Clear([System.Drawing.Color]::Black)
      for ($i = 0; $i -lt 5; $i++) {
        $speed = 900 + $i * 420
        $x = (($t * $speed + $i * 230) % ($Width + 420)) - 420
        $y = $i * ($Height / 5)
        $g.FillRectangle($brushes[$i], [single]$x, [single]$y, 420, [single]($Height / 5 - 2))
      }
      $dx = (($t * 1500) % ($Width + 200)) - 200
      $dy = (($t * 1100) % ($Height + 200)) - 200
      $g.FillRectangle($brushes[5], [single]$dx, [single]$dy, 200, 200)
    }
    "detail" {
      $off = [int](($state.tick * 9) % ($detailW - $Width))
      $src = New-Object System.Drawing.Rectangle $off, 0, $Width, $Height
      $dst = New-Object System.Drawing.Rectangle 0, 0, $Width, $Height
      $g.DrawImage($detail, $dst, $src, [System.Drawing.GraphicsUnit]::Pixel)
      # Thin overlaid grid: extra high-frequency edges on top of the texture.
      for ($yy = 0; $yy -lt $Height; $yy += 23) {
        $g.DrawLine($penGrid, 0, $yy, $Width, $yy)
      }
      $mx = ($Width / 2) + [math]::Cos($t * 5.0) * ($Width * 0.35) - 60
      $my = ($Height / 2) + [math]::Sin($t * 4.0) * ($Height * 0.30) - 60
      $g.FillRectangle($brushes[0], [single]$mx, [single]$my, 120, 120)
    }
    default {
      $g.Clear([System.Drawing.Color]::Black)
      for ($i = 0; $i -lt $brushes.Count; $i++) {
        $phase = $t * 1.7 + $i * 1.05
        $x = $Width / 2 + [math]::Cos($phase) * ($Width * 0.32) - 70
        $y = $Height / 2 + [math]::Sin($phase * 1.3) * ($Height * 0.30) - 45
        $g.FillRectangle($brushes[$i], [single]$x, [single]$y, 140, 90)
        $g.FillEllipse($brushes[($i + 3) % 6], [single]($x + 30), [single]($y + 90), 80, 40)
      }
      $g.DrawString("ssc-animate tick $($state.tick)", $font, $textBrush, 16, ($Height - 64))
    }
  }
})

$form.Show()
$watch = [System.Diagnostics.Stopwatch]::StartNew()
# Detail mode draws straight into the window DC with GDI BitBlt (GDI+ blits
# cap near 85 Hz); the scrolled texture then changes on every tick.
$detailGfx = $null
$detailDc = [System.IntPtr]::Zero
if ($Mode -eq "detail") {
  $detailGfx = [System.Drawing.Graphics]::FromImage($detail)
  $detailDc = $detailGfx.GetHdc()
}
$next = 0.0
while ($watch.Elapsed.TotalSeconds -lt $Seconds) {
  $state.tick += 1
  if ($Mode -eq "detail") {
    $hwndDc = [SscBenchGdi]::GetDC($form.Handle)
    $off = [int](($state.tick * 9) % ($detailW - $Width))
    [SscBenchGdi]::BitBlt($hwndDc, 0, 0, $Width, $Height, $detailDc, $off, 0, 0x00CC0020) | Out-Null
    [SscBenchGdi]::ReleaseDC($form.Handle, $hwndDc) | Out-Null
  } else {
    $form.Refresh()
  }
  [System.Windows.Forms.Application]::DoEvents()
  # Keep the paint rate near 2x the display refresh without busy-spinning.
  $target = $state.tick * 0.004
  $sleep = $target - $watch.Elapsed.TotalSeconds
  if ($sleep -gt 0.001) { [System.Threading.Thread]::Sleep([int]($sleep * 1000)) }
  # Heartbeat so a killed run still shows whether the desktop kept changing.
  if ($state.tick % 1250 -eq 0) {
    $now = [math]::Round($watch.Elapsed.TotalSeconds, 1)
    Write-Output ("animate[{0}] hb: {1} paints in {2}s = {3:N1} Hz" -f $Mode, $state.tick, $now, ($state.tick / $now))
  }
}
$elapsed = $watch.Elapsed.TotalSeconds
if ($detailGfx) {
  $detailGfx.ReleaseHdc($detailDc)
  $detailGfx.Dispose()
  $detail.Dispose()
}
$form.Close()
[SscBenchTimer]::timeEndPeriod(1) | Out-Null
Write-Output ("animate[{0}]: {1} paints in {2:N1}s = {3:N1} Hz" -f $Mode, $state.tick, $elapsed, ($state.tick / $elapsed))
