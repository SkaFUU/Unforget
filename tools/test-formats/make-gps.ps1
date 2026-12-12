# Testbild mit GPS (Hochformat, ohne Personen) selbst erzeugen – ersetzt seit A8 ein fremdes Foto.
#   powershell -ExecutionPolicy Bypass -File tools\test-formats\make-gps.ps1
# -> src-tauri\crates\uf-core\tests\fixtures\src\gps-hoch.jpg
# Werte, die tests/formats.rs erwartet: Aufnahmedatum 2024-08-11 17:36:42, GPS, Kamera (Make/Model), kein Gesicht, hoch.
# Nur Windows PowerShell 5.1 (System.Drawing), keine weiteren Programme.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$root = Split-Path (Split-Path $PSScriptRoot)
$out = Join-Path $root 'src-tauri\crates\uf-core\tests\fixtures\src\gps-hoch.jpg'

$W = 1536; $H = 2040
$bmp = New-Object System.Drawing.Bitmap $W, $H
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.SmoothingMode = 'AntiAlias'
# Himmel, Sonne, zwei Bergketten, See – Fläche mit Struktur, damit die JPEG-Datei nicht trivial ist
$sky = New-Object System.Drawing.Drawing2D.LinearGradientBrush (New-Object System.Drawing.Rectangle 0, 0, $W, 1200), ([System.Drawing.Color]::FromArgb(40, 90, 170)), ([System.Drawing.Color]::FromArgb(250, 190, 120)), 90
$g.FillRectangle($sky, 0, 0, $W, 1200)
$g.FillEllipse((New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(255, 230, 150))), 1050, 380, 260, 260)
function Ridge($y0, $amp, $seed, $color) {
  $r = New-Object System.Random $seed
  $pts = New-Object System.Collections.Generic.List[System.Drawing.PointF]
  $pts.Add((New-Object System.Drawing.PointF 0, $H))
  for ($x = 0; $x -le $W; $x += 48) { $pts.Add((New-Object System.Drawing.PointF $x, ($y0 - $r.Next(0, $amp)))) }
  $pts.Add((New-Object System.Drawing.PointF $W, $H))
  $g.FillPolygon((New-Object System.Drawing.SolidBrush $color), $pts.ToArray())
}
Ridge 1050 320 7 ([System.Drawing.Color]::FromArgb(90, 110, 140))
Ridge 1250 220 11 ([System.Drawing.Color]::FromArgb(50, 90, 70))
$lake = New-Object System.Drawing.Drawing2D.LinearGradientBrush (New-Object System.Drawing.Rectangle 0, 1500, $W, 540), ([System.Drawing.Color]::FromArgb(60, 120, 160)), ([System.Drawing.Color]::FromArgb(20, 50, 80)), 90
$g.FillRectangle($lake, 0, 1500, $W, 540)
$rnd = New-Object System.Random 3
for ($i = 0; $i -lt 400; $i++) {
  $c = [System.Drawing.Color]::FromArgb(60, 255, 255, 255)
  $x = $rnd.Next(0, $W); $y = $rnd.Next(1510, $H)
  $g.DrawLine((New-Object System.Drawing.Pen $c, 2), $x, $y, $x + $rnd.Next(20, 90), $y)
}
$font = New-Object System.Drawing.Font 'Segoe UI', 48
$g.DrawString('Unforget – Testbild mit GPS', $font, [System.Drawing.Brushes]::White, 60, 1900)
$g.Dispose()

# EXIF über PropertyItems (System.Drawing legt Exif- und GPS-IFD selbst an)
function Prop($id, $type, [byte[]]$val) {
  $p = [System.Runtime.Serialization.FormatterServices]::GetUninitializedObject([System.Drawing.Imaging.PropertyItem])
  $p.Id = $id; $p.Type = $type; $p.Len = $val.Length; $p.Value = $val
  $bmp.SetPropertyItem($p)
}
function Ascii($s) { [System.Text.Encoding]::ASCII.GetBytes($s + [char]0) }
function Rat([int[]]$nd) { $b = New-Object System.Collections.Generic.List[byte]; foreach ($v in $nd) { $b.AddRange([BitConverter]::GetBytes([uint32]$v)) }; $b.ToArray() }
function Dms([double]$deg) { $d = [math]::Floor($deg); $m = [math]::Floor(($deg - $d) * 60); $s = [math]::Round((($deg - $d) * 60 - $m) * 60 * 100); Rat @($d, 1, $m, 1, $s, 100) }
$when = '2024:08:11 17:36:42'
Prop 0x010F 2 (Ascii 'Unforget')            # Make
Prop 0x0110 2 (Ascii 'Testbild GPS')        # Model
Prop 0x0112 3 ([BitConverter]::GetBytes([uint16]1))   # Orientation
Prop 0x0132 2 (Ascii $when)                 # DateTime
Prop 0x9003 2 (Ascii $when)                 # DateTimeOriginal
Prop 0x9004 2 (Ascii $when)                 # DateTimeDigitized
# GPS: Lissabon, Praça do Comércio (öffentlicher Platz)
Prop 0x0000 1 ([byte[]](2, 2, 0, 0))        # GPSVersionID
Prop 0x0001 2 (Ascii 'N')
Prop 0x0002 5 (Dms 38.7076)
Prop 0x0003 2 (Ascii 'W')
Prop 0x0004 5 (Dms 9.1365)

$enc = [System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object MimeType -eq 'image/jpeg'
$ep = New-Object System.Drawing.Imaging.EncoderParameters 1
$ep.Param[0] = New-Object System.Drawing.Imaging.EncoderParameter ([System.Drawing.Imaging.Encoder]::Quality), 88L
$bmp.Save($out, $enc, $ep)
$bmp.Dispose()
"-> $out ($([math]::Round((Get-Item $out).Length / 1KB)) KB)"
