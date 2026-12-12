# Store-Screenshots im Werbe-Stil erzeugen (1080x1920, PNG 24 bit ohne Transparenz) + Übersicht je Sprache
# + verkleinerte Bilder für die Webseite.
# Nutzt nur, was auf Windows schon da ist: Microsoft Edge (headless) und System.Drawing.
#
#   powershell -ExecutionPolicy Bypass -File store\grafik\screenshots.ps1 [-Version 0.1.13]
#
# Eingang:  build\play\<Version>\screenshots\de|en\1-fotos.png … 8-datenschutz.png (roh, 1080x2400, nur Testdaten;
#           Namen siehe $names, aufgenommen mit tools\play-shots\playshot.mjs)
# Ausgang:  build\play\<Version>\screenshots-store\de|en\1-fotos.png … + uebersicht.png
#           build\web\img\de|en\*.jpg (Webseite, 432x960)
param([string]$Version = '0.1.13')
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$root = (Resolve-Path "$PSScriptRoot\..\..").Path
$raw = "$root\build\play\$Version\screenshots"
$out = "$root\build\play\$Version\screenshots-store"
$web = "$root\build\web\img"
$edge = @("${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe", "$env:ProgramFiles\Microsoft\Edge\Application\msedge.exe") |
  Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $edge) { throw 'Microsoft Edge nicht gefunden' }
$prof = Join-Path $env:TEMP 'unforget-shot-edge'   # eigenes Profil, das normale Edge-Profil bleibt unberührt
$tpl = ([Uri]"$PSScriptRoot\screenshot.html").AbsoluteUri
$names = '1-fotos', '2-bewegt', '3-suche', '4-dokumente', '5-dateien', '6-ansehen', '7-sichern', '8-datenschutz'
$webPick = '1-fotos', '2-bewegt', '4-dokumente', '5-dateien', '6-ansehen', '7-sichern'

function Save24([Drawing.Image]$src, [int]$w, [int]$h, [string]$path, [string]$fmt = 'png') {
  $bmp = New-Object Drawing.Bitmap $w, $h, ([Drawing.Imaging.PixelFormat]::Format24bppRgb)
  $g = [Drawing.Graphics]::FromImage($bmp)
  $g.InterpolationMode = 'HighQualityBicubic'; $g.SmoothingMode = 'HighQuality'; $g.PixelOffsetMode = 'HighQuality'
  $g.Clear([Drawing.Color]::White); $g.DrawImage($src, 0, 0, $w, $h); $g.Dispose()
  if ($fmt -eq 'jpg') {
    $enc = [Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object { $_.MimeType -eq 'image/jpeg' }
    $ep = New-Object Drawing.Imaging.EncoderParameters 1
    $ep.Param[0] = New-Object Drawing.Imaging.EncoderParameter ([Drawing.Imaging.Encoder]::Quality), ([long]84)
    $bmp.Save($path, $enc, $ep)
  } else { $bmp.Save($path, [Drawing.Imaging.ImageFormat]::Png) }
  $bmp.Dispose()
}

foreach ($lang in 'de', 'en') {
  New-Item -ItemType Directory -Force "$out\$lang", "$web\$lang" | Out-Null
  $tmp = Join-Path $env:TEMP "unforget-shot-$lang.png"
  for ($i = 0; $i -lt 8; $i++) {
    $src = "$raw\$lang\$($names[$i]).png"
    if (-not (Test-Path $src)) { throw "fehlt: $src" }
    $url = "$tpl`?lang=$lang&n=$($i + 1)&shot=" + [Uri]::EscapeDataString(([Uri]$src).AbsoluteUri)
    Remove-Item $tmp -ErrorAction SilentlyContinue
    $p = Start-Process -FilePath $edge -Wait -PassThru -WindowStyle Hidden -ArgumentList @(
      '--headless=new', '--disable-gpu', '--hide-scrollbars', '--force-device-scale-factor=1', '--no-first-run',
      "--user-data-dir=`"$prof`"", '--window-size=1080,1920', '--virtual-time-budget=3000', '--allow-file-access-from-files',
      "--screenshot=`"$tmp`"", "`"$url`"")
    if (-not (Test-Path $tmp)) { throw "Edge hat kein Bild erzeugt ($lang $($names[$i]))" }
    $im = [Drawing.Image]::FromFile($tmp)
    if ($im.Width -ne 1080 -or $im.Height -ne 1920) { $im.Dispose(); throw "falsche Größe $($im.Width)x$($im.Height)" }
    Save24 $im 1080 1920 "$out\$lang\$($names[$i]).png"; $im.Dispose()
    if ($webPick -contains $names[$i]) {
      $r = [Drawing.Image]::FromFile($src); Save24 $r 432 960 "$web\$lang\$($names[$i]).jpg" 'jpg'; $r.Dispose()
    }
    "$lang $($names[$i])"
  }
  # Übersicht: alle 8 nebeneinander
  $W = 360; $H = 640; $gap = 24
  $ov = New-Object Drawing.Bitmap (8 * $W + 9 * $gap), ($H + 2 * $gap), ([Drawing.Imaging.PixelFormat]::Format24bppRgb)
  $g = [Drawing.Graphics]::FromImage($ov); $g.InterpolationMode = 'HighQualityBicubic'
  $g.Clear([Drawing.Color]::FromArgb(0xEE, 0xF1, 0xF5))
  for ($i = 0; $i -lt 8; $i++) {
    $im = [Drawing.Image]::FromFile("$out\$lang\$($names[$i]).png")
    $g.DrawImage($im, $gap + $i * ($W + $gap), $gap, $W, $H); $im.Dispose()
  }
  $g.Dispose(); $ov.Save("$out\$lang\uebersicht.png", [Drawing.Imaging.ImageFormat]::Png); $ov.Dispose()
  Remove-Item $tmp -ErrorAction SilentlyContinue
}
"fertig: $out"
