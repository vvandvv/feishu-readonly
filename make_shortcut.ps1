$d = [Environment]::GetFolderPath('Desktop')
$p = Join-Path $d '飞书看板.lnk'
$w = New-Object -ComObject WScript.Shell
$s = $w.CreateShortcut($p)
$s.TargetPath = 'D:\MyApps\FeishuWeb\start.bat'
$s.WorkingDirectory = 'D:\MyApps\FeishuWeb'
$s.IconLocation = 'C:\Windows\System32\shell32.dll,13'
$s.Description = '飞书群消息看板（Python 版）'
$s.Save()
Test-Path $p
$p
