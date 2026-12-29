Add-Type -AssemblyName System.Drawing
$dir = "D:\MyApps\FeishuTauri\icons"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$txt = [string][char]0x98DE
foreach ($sz in 32,128) {
  $bmp = New-Object System.Drawing.Bitmap($sz, $sz)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.SmoothingMode = 'AntiAlias'
  $g.TextRenderingHint = 'AntiAliasGridFit'
  $g.Clear([System.Drawing.Color]::FromArgb(30,30,46))
  $brush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(137,180,250))
  $fs = [Math]::Max(10, [int]($sz * 0.55))
  $font = New-Object System.Drawing.Font('Microsoft YaHei', $fs, [System.Drawing.FontStyle]::Bold, [System.Drawing.GraphicsUnit]::Pixel)
  $sf = New-Object System.Drawing.StringFormat
  $sf.Alignment = 'Center'
  $sf.LineAlignment = 'Center'
  $rect = New-Object System.Drawing.RectangleF(0, 0, $sz, $sz)
  $g.DrawString($txt, $font, $brush, $rect, $sf)
  $name = "$sz`x$sz.png"
  $bmp.Save((Join-Path $dir $name), [System.Drawing.Imaging.ImageFormat]::Png)
  $g.Dispose()
  $bmp.Dispose()
}
Write-Output "icons-ok"
