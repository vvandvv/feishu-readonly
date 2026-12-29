$d = [Environment]::GetFolderPath('Desktop')
$p = Join-Path $d 'GX-Super-Feishu.lnk'
$w = New-Object -ComObject WScript.Shell
$s = $w.CreateShortcut($p)
$s.TargetPath = 'D:\MyApps\FeishuWeb\start.bat'
$s.WorkingDirectory = 'D:\MyApps\FeishuWeb'
$s.IconLocation = 'C:\Windows\System32\shell32.dll,13'
$s.Description = 'Feishu GX Super group viewer'
$s.Save()
Test-Path $p
$p
