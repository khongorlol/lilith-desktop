# Scripted drag lag test, same for 1.0.x (Electron) and 2.x (Rust): grabs her torso, moves the mouse along a circle
# with real input events at ~1000 Hz for a few seconds, and samples where her window is at every step.
# Lag = distance between where the grab point should be (cursor) and where the window put it.
#   powershell -ExecutionPolicy Bypass -File scripts\drag-test.ps1 -Process Lilith   (or -Process lilith-rs)
# Moves your mouse for ~4 s. Refuses to press unless the point under the cursor is her window and not click-through.
param([string]$Process = 'Lilith', [double]$Seconds = 3, [int]$Radius = 150, [double]$Turns = 3)
$ErrorActionPreference = 'Stop'
Add-Type @"
using System; using System.Runtime.InteropServices; using System.Diagnostics;
public static class DT {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
  [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint f);
  [DllImport("user32.dll")] public static extern long GetWindowLongPtrW(IntPtr h, int i);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr c);
  [DllImport("winmm.dll")] public static extern uint timeBeginPeriod(uint p);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  public static IntPtr Find(uint pid) {
    IntPtr best = IntPtr.Zero; int area = 0;
    EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); RECT r;
      if (p == pid && IsWindowVisible(h) && GetWindowRect(h, out r) && (r.R-r.L)*(r.B-r.T) > area) { area = (r.R-r.L)*(r.B-r.T); best = h; } return true; }, IntPtr.Zero);
    return best;
  }
  // Moves along a circle and samples window position after each move. Returns errors (px) per sample.
  public static double[] Drag(IntPtr h, int cx, int cy, int radius, double seconds, double turns, int gx, int gy) {
    var sw = Stopwatch.StartNew(); var errs = new System.Collections.Generic.List<double>();
    while (sw.Elapsed.TotalSeconds < seconds) {
      double a = 2 * Math.PI * turns * sw.Elapsed.TotalSeconds / seconds;
      int x = cx + (int)(radius * Math.Sin(a)), y = cy - radius + (int)(radius * Math.Cos(a));
      SetCursorPos(x, y); mouse_event(0x0001, 0, 0, 0, UIntPtr.Zero);   // MOUSEEVENTF_MOVE (0,0): a real input event at the new position
      System.Threading.Thread.Sleep(1);
      RECT r; GetWindowRect(h, out r); POINT c; GetCursorPos(out c);
      errs.Add(Math.Sqrt(Math.Pow((c.X - r.L) - gx, 2) + Math.Pow((c.Y - r.T) - gy, 2)));
    }
    return errs.ToArray();
  }
}
"@
[DT]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null   # per-monitor v2: physical pixels, same as both apps
[DT]::timeBeginPeriod(1) | Out-Null
$proc = Get-Process $Process | Sort-Object WorkingSet64 -Descending
$h = [IntPtr]::Zero; foreach ($p in $proc) { $h = [DT]::Find([uint32]$p.Id); if ($h -ne [IntPtr]::Zero) { break } }
if ($h -eq [IntPtr]::Zero) { throw "no visible $Process window" }
$r = New-Object DT+RECT; [DT]::GetWindowRect($h, [ref]$r) | Out-Null
$w = $r.R - $r.L; $hh = $r.B - $r.T
$saved = New-Object DT+POINT; [DT]::GetCursorPos([ref]$saved) | Out-Null
# Try a few torso points until one is on her opaque pixels (her pose changes what is under a fixed point).
$ok = $false
foreach ($f in @(@(0.5, 0.62), @(0.5, 0.55), @(0.5, 0.7), @(0.5, 0.48), @(0.47, 0.6), @(0.53, 0.6), @(0.5, 0.8))) {
  $gx = [int]($w * $f[0]); $gy = [int]($hh * $f[1]); $px = $r.L + $gx; $py = $r.T + $gy
  # approach with real relative input events so either app's hover test turns click-through off (Electron forwards mouse moves)
  [DT]::SetCursorPos($px - 24, $py) | Out-Null
  for ($i = 0; $i -lt 8; $i++) { [DT]::mouse_event(1, 3, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40 }
  [DT]::SetCursorPos($px, $py) | Out-Null; [DT]::mouse_event(1, 0, 0, 0, [UIntPtr]::Zero)
  Start-Sleep -Milliseconds 300
  $pt = New-Object DT+POINT; $pt.X = $px; $pt.Y = $py
  $under = [DT]::GetAncestor([DT]::WindowFromPoint($pt), 2)
  $ex = [DT]::GetWindowLongPtrW($h, -20)
  if ($under -eq $h -and -not ($ex -band 0x20)) { $ok = $true; break }
}
if (-not $ok) { [DT]::SetCursorPos($saved.X, $saved.Y) | Out-Null; throw "no grab point on her (under=$under her=$h exstyle=0x$('{0:X}' -f $ex)); not pressing" }
[DT]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 150   # left down
$errs = [DT]::Drag($h, $px, $py + $Radius, $Radius, $Seconds, $Turns, $gx, $gy)
[DT]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)   # left up: she falls
Start-Sleep -Milliseconds 100
[DT]::SetCursorPos($saved.X, $saved.Y) | Out-Null
$s = $errs | Sort-Object
$n = $s.Count
"{0}: {1} samples in {2} s, lag px mean {3:N1} | p50 {4:N1} | p95 {5:N1} | max {6:N1} | samples within 2 px {7:P0}" -f $Process, $n, $Seconds,
  ($s | Measure-Object -Average).Average, $s[[int]($n*0.5)], $s[[int]($n*0.95)], $s[$n-1], (($s | Where-Object { $_ -le 2 }).Count / $n)
