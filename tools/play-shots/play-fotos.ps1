param([string]$src, [string]$out, [string]$index)
# Store-Screenshots: ausgewaehlte NASA-Bilder (gemeinfrei, ohne Personen) mit erfundenem Aufnahmedatum und GPS neu speichern.
# (nur ASCII: PowerShell 5.1)
Add-Type -AssemblyName System.Drawing
New-Item -ItemType Directory -Force $out | Out-Null
function Prop([int]$id, [int16]$type, [byte[]]$val) {
  $p = [System.Runtime.Serialization.FormatterServices]::GetUninitializedObject([System.Drawing.Imaging.PropertyItem])
  $p.Id = $id; $p.Type = $type; $p.Len = $val.Length; $p.Value = $val; $p
}
function Ascii([string]$s) { [System.Text.Encoding]::ASCII.GetBytes($s + [char]0) }
function Rat3([double]$v) {
  $v = [math]::Abs($v); $d = [math]::Floor($v); $m = [math]::Floor(($v - $d) * 60); $s = [math]::Round((($v - $d) * 60 - $m) * 60 * 1000)
  $b = New-Object System.Collections.Generic.List[byte]
  foreach ($pair in @(@($d, 1), @($m, 1), @($s, 1000))) { $b.AddRange([BitConverter]::GetBytes([uint32]$pair[0])); $b.AddRange([BitConverter]::GetBytes([uint32]$pair[1])) }
  $b.ToArray()
}
$jpeg = [System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object MimeType -eq 'image/jpeg'
$ep = New-Object System.Drawing.Imaging.EncoderParameters 1
$ep.Param[0] = New-Object System.Drawing.Imaging.EncoderParameter ([System.Drawing.Imaging.Encoder]::Quality), ([long]88)
$files = @{}
foreach ($l in Get-Content $index) { if ($l -match '^(\d+) (.+)$') { $files[[int]$matches[1]] = $matches[2] } }
$rnd = New-Object System.Random 11
function J([double]$x) { [double]($x + ($rnd.NextDouble() - 0.5) * 0.01) }
function Foto([int]$i, [datetime]$t, [double]$lat, [double]$lon) {
  $img = [System.Drawing.Image]::FromFile((Join-Path $src $files[$i]))
  $s = [math]::Min(1.0, 2400 / [math]::Max($img.Width, $img.Height))
  $bmp = New-Object System.Drawing.Bitmap ([int]($img.Width * $s)), ([int]($img.Height * $s))
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
  $g.DrawImage($img, 0, 0, $bmp.Width, $bmp.Height); $g.Dispose(); $img.Dispose()
  $bmp.SetPropertyItem((Prop 0x9003 2 (Ascii $t.ToString('yyyy:MM:dd HH:mm:ss'))))
  $bmp.SetPropertyItem((Prop 0x0132 2 (Ascii $t.ToString('yyyy:MM:dd HH:mm:ss'))))
  $bmp.SetPropertyItem((Prop 0x0001 2 (Ascii $(if ($lat -ge 0) { 'N' } else { 'S' }))))
  $bmp.SetPropertyItem((Prop 0x0002 5 (Rat3 $lat)))
  $bmp.SetPropertyItem((Prop 0x0003 2 (Ascii $(if ($lon -ge 0) { 'E' } else { 'W' }))))
  $bmp.SetPropertyItem((Prop 0x0004 5 (Rat3 $lon)))
  $bmp.Save((Join-Path $out ('IMG_' + $t.ToString('yyyyMMdd_HHmmss') + '.jpg')), $jpeg, $ep)
  $bmp.Dispose()
}
# erfundene Orte: Zuhause, Ausflug (~35 km), Urlaub (weit weg), Kuestenausflug 2025
$daheim = @(50.95, 11.60); $trip = @(51.20, 11.95); $vac = @(46.55, 8.05); $sea = @(54.30, 13.10)
$d = 0
foreach ($i in 14, 15, 16, 17, 22, 8, 51, 10, 70, 72, 11) { Foto $i ((Get-Date '2026-09-02 17:00').AddDays($d * 6).AddMinutes($d * 37)) (J $daheim[0]) (J $daheim[1]); $d++ }
Foto 2 (Get-Date '2025-11-13 15:20') (J $daheim[0]) (J $daheim[1])
$k = 0; foreach ($i in 13, 20, 21, 30, 31, 32, 33) { Foto $i ((Get-Date '2026-10-17 09:10').AddMinutes($k * 47)) (J $trip[0]) (J $trip[1]); $k++ }
$k = 0; foreach ($i in 3, 4, 5, 6, 47, 60, 65, 69, 18, 19) { Foto $i ((Get-Date '2026-08-08 10:00').AddDays([math]::Floor($k / 2)).AddHours(($k % 2) * 5)) (J $vac[0]) (J $vac[1]); $k++ }
$k = 0; foreach ($i in 48, 58, 68, 0, 73) { Foto $i ((Get-Date '2025-06-14 11:00').AddMinutes($k * 55)) (J $sea[0]) (J $sea[1]); $k++ }
"$((Get-ChildItem $out -Filter *.jpg).Count) Fotos in $out"

