param([int]$X = 495, [int]$Y = 73, [string]$Text = "AVM")
Add-Type -AssemblyName System.Windows.Forms
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class Kb {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
}
"@
[void][Kb]::SetProcessDPIAware()
$p = Get-Process feishu-tauri -ErrorAction Stop | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1
[void][Kb]::SetForegroundWindow($p.MainWindowHandle)
Start-Sleep -Milliseconds 300
$r = New-Object Kb+RECT
[void][Kb]::GetWindowRect($p.MainWindowHandle, [ref]$r)
$sx = $r.Left + $X
$sy = $r.Top + $Y
[void][Kb]::SetCursorPos($sx, $sy)
Start-Sleep -Milliseconds 200
[void][Kb]::mouse_event(0x02, 0, 0, 0, [IntPtr]::Zero)
Start-Sleep -Milliseconds 80
[void][Kb]::mouse_event(0x04, 0, 0, 0, [IntPtr]::Zero)
Start-Sleep -Milliseconds 300
[System.Windows.Forms.SendKeys]::SendWait($Text)
Write-Output "window=$($r.Left),$($r.Top) clicked=$sx,$sy typed=$Text"
