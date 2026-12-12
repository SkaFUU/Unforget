# A4: Handy-Satz der Testdaten (%LOCALAPPDATA%\uf-testdaten\handy, erzeugt mit
#   cargo run --release -p uf-core --example testdaten) auf das TESTHANDY schieben bzw. genau diese Dateien wieder entfernen.
#   powershell -File tools/testdaten-handy.ps1 -Serial <Seriennummer> [-Remove] [-Dir <ordner>]
# Nur Testdaten, nur das angegebene Gerät. Entfernen löscht ausschließlich die Dateien aus handy-dateien.txt (nichts anderes).
param([Parameter(Mandatory)][string]$Serial, [switch]$Remove, [string]$Dir = "$env:LOCALAPPDATA\uf-testdaten")
$ErrorActionPreference = 'Stop'
$adb = "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe"
$src = Join-Path $Dir 'handy'
$list = Join-Path $Dir 'handy-dateien.txt'
if (-not (Test-Path (Join-Path $src '.uf-testdaten')) -or -not (Test-Path $list)) { throw "Kein Handy-Satz in $src – erst das Werkzeug laufen lassen." }
# Zeilen: <blake3>  <groesse>  <relativer Pfad>
$rels = Get-Content -Encoding UTF8 $list | ForEach-Object { ($_ -split '  ', 3)[2] } | Where-Object { $_ }
$state = (& $adb -s $Serial get-state 2>$null)
if ($state -ne 'device') { throw "Gerät $Serial nicht verbunden." }
Write-Host "$($rels.Count) Testdateien, Gerät $Serial"
if ($Remove) {
  # in Paketen löschen (Kommandozeile begrenzt); Pfade in einfachen Anführungszeichen
  $q = $rels | ForEach-Object { "'/sdcard/" + ($_ -replace "'", "'\''") + "'" }
  for ($i = 0; $i -lt $q.Count; $i += 200) {
    & $adb -s $Serial shell ("rm -f " + (($q[$i..([Math]::Min($i + 199, $q.Count - 1))]) -join ' '))
  }
  Write-Host 'entfernt'
} else {
  # je oberstem Unterordner einmal schieben (adb push übernimmt die Änderungszeiten)
  $tops = $rels | ForEach-Object { $p = $_ -split '/'; ($p[0..($p.Count - 2)]) -join '/' } | Sort-Object -Unique
  foreach ($t in $tops) {
    # PowerShell: [0..-1] wäre nicht leer – Ordner ohne „/“ liegt direkt unter /sdcard
    $parent = if ($t.Contains('/')) { $t.Substring(0, $t.LastIndexOf('/')) } else { '' }
    & $adb -s $Serial shell "mkdir -p '/sdcard/$t'"
    & $adb -s $Serial push (Join-Path $src ($t -replace '/', '\')) "/sdcard/$parent/" | Select-Object -Last 1
  }
  Write-Host 'geschoben'
}
# Medien neu einlesen lassen (Android 10+)
& $adb -s $Serial shell content call --method scan_volume --uri content://media --arg external_primary | Out-Null
