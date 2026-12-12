param([string]$dir, [string]$out, [int]$cols = 8, [int]$size = 200)
# Kontaktbogen: alle JPGs eines Ordners als nummerierte Vorschau
Add-Type -AssemblyName System.Drawing
$files = Get-ChildItem $dir -Filter *.jpg | Sort-Object Name
$rows = [math]::Ceiling($files.Count / $cols)
$bmp = New-Object System.Drawing.Bitmap ($cols * $size), ($rows * $size)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.Clear([System.Drawing.Color]::Black)
$font = New-Object System.Drawing.Font 'Arial', 16, ([System.Drawing.FontStyle]::Bold)
$i = 0
$idx = @()
foreach ($f in $files) {
  $img = [System.Drawing.Image]::FromFile($f.FullName)
  $s = [math]::Min(($size - 4) / $img.Width, ($size - 4) / $img.Height)
  $w = [int]($img.Width * $s); $h = [int]($img.Height * $s)
  $x = ($i % $cols) * $size + [int](($size - $w) / 2); $y = [math]::Floor($i / $cols) * $size + [int](($size - $h) / 2)
  $g.DrawImage($img, $x, $y, $w, $h)
  $img.Dispose()
  $g.FillRectangle([System.Drawing.Brushes]::Black, ($i % $cols) * $size, [math]::Floor($i / $cols) * $size, 34, 24)
  $g.DrawString("$i", $font, [System.Drawing.Brushes]::Yellow, ($i % $cols) * $size, [math]::Floor($i / $cols) * $size)
  $idx += "$i $($f.Name)"
  $i++
}
$bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
$idx
