# Testdatei fuer den Formattest: kuenstliches Ultra-HDR-JPEG (wie vom Pixel) aus gen/jpeg-orient6.jpg
#   powershell -File tools/test-formats/ultrahdr.ps1   ->  tests/fixtures/gen/jpeg-ultrahdr.jpg
# Primaerbild = jpeg-orient6.jpg unveraendert (EXIF mit Ausrichtung 6, oeffentlicher Ort), dazu
# XMP mit hdrgm + Container-Verzeichnis, MPF-Block (APP2) mit richtigen Versaetzen und eine kleine Gain-Map
# (Graustufen-JPEG) hinter dem Primaerbild. Keine echten Fotos, keine privaten Orte.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$repo = Split-Path (Split-Path $PSScriptRoot)
$gen = Join-Path $repo 'src-tauri\crates\uf-core\tests\fixtures\gen'
$prim = [IO.File]::ReadAllBytes((Join-Path $gen 'jpeg-orient6.jpg'))

# Gain-Map: 80x60 Graustufen-Verlauf als JPEG
$bmp = New-Object System.Drawing.Bitmap 80, 60
for ($y = 0; $y -lt 60; $y++) { for ($x = 0; $x -lt 80; $x++) { $v = [int](40 + 2 * $x); $bmp.SetPixel($x, $y, [System.Drawing.Color]::FromArgb($v, $v, $v)) } }
$ms = New-Object IO.MemoryStream
$bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Jpeg); $bmp.Dispose()
$gm = $ms.ToArray()

function Seg([byte]$marker, [byte[]]$data) {
  $l = $data.Length + 2
  [byte[]](@(0xFF, $marker, [byte]($l -shr 8), [byte]($l -band 255)) + $data)
}
function Be32([uint32]$v) { [byte[]]@([byte]($v -shr 24), [byte](($v -shr 16) -band 255), [byte](($v -shr 8) -band 255), [byte]($v -band 255)) }

$xmpText = 'http://ns.adobe.com/xap/1.0/' + [char]0 + '<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:hdrgm="http://ns.adobe.com/hdr-gain-map/1.0/" xmlns:Container="http://ns.google.com/photos/1.0/container/" xmlns:Item="http://ns.google.com/photos/1.0/container/item/" hdrgm:Version="1.0"><Container:Directory><rdf:Seq><rdf:li rdf:parseType="Resource"><Container:Item Item:Semantic="Primary" Item:Mime="image/jpeg"/></rdf:li><rdf:li rdf:parseType="Resource"><Container:Item Item:Semantic="GainMap" Item:Mime="image/jpeg" Item:Length="' + $gm.Length + '"/></rdf:li></rdf:Seq></Container:Directory></rdf:Description></rdf:RDF></x:xmpmeta>'
$xmp = Seg 0xE1 ([Text.Encoding]::ASCII.GetBytes($xmpText))

# MPF: "MPF\0" + TIFF-Kopf (MM) + IFD mit Version, Anzahl, Eintraegen (2 x 16 Bytes); Versatz relativ zum TIFF-Kopf
function Mpf([uint32]$primLen, [uint32]$gmLen, [uint32]$gmOff) {
  $ifd = [byte[]](@(0, 3) +
    @(0xB0, 0x00, 0, 7) + (Be32 4) + [Text.Encoding]::ASCII.GetBytes('0100') +
    @(0xB0, 0x01, 0, 4) + (Be32 1) + (Be32 2) +
    @(0xB0, 0x02, 0, 7) + (Be32 32) + (Be32 50) +
    (Be32 0))
  $entries = [byte[]]((Be32 0x00030000) + (Be32 $primLen) + (Be32 0) + @(0, 0, 0, 0) + (Be32 0) + (Be32 $gmLen) + (Be32 $gmOff) + @(0, 0, 0, 0))
  [byte[]]([Text.Encoding]::ASCII.GetBytes("MPF`0") + @(0x4D, 0x4D, 0, 0x2A) + (Be32 8) + $ifd + $entries)
}

# Einfuegen nach dem EXIF-Block (erstes Segment)
$exifEnd = 2 + 2 + ($prim[4] * 256 + $prim[5])
$mpfLen = (Seg 0xE2 (Mpf 0 0 0)).Length
$primLen = $prim.Length + $xmp.Length + $mpfLen
$tiffAt = $exifEnd + $xmp.Length + 4 + 4            # Position von "MM" in der Ausgabe
$mpf = Seg 0xE2 (Mpf $primLen $gm.Length ($primLen - $tiffAt))
$out = [byte[]]($prim[0..($exifEnd - 1)] + $xmp + $mpf + $prim[$exifEnd..($prim.Length - 1)] + $gm)
$dst = Join-Path $gen 'jpeg-ultrahdr.jpg'
[IO.File]::WriteAllBytes($dst, $out)
"$dst ($($out.Length) Bytes, Gain-Map $($gm.Length) Bytes)"
