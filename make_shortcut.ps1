$exe = "D:\MyApps\FeishuTauri\target\x86_64-pc-windows-gnu\release\feishu-tauri.exe"
$lnk = Join-Path $env:USERPROFILE "Desktop\FeishuTauri.lnk"
$ws = New-Object -ComObject WScript.Shell
$sc = $ws.CreateShortcut($lnk)
$sc.TargetPath = $exe
$sc.WorkingDirectory = "D:\MyApps\FeishuTauri"
$sc.IconLocation = "$exe,0"
$sc.Description = "Feishu read-only client (Rust + Tauri)"
$sc.Save()
Write-Output ("shortcut: " + $lnk + " exists=" + (Test-Path $lnk))
