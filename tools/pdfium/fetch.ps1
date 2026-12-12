# PDFium (PDF lesen und Seiten als Bild rechnen) holen:
#   powershell -File tools/pdfium/fetch.ps1
# Fertig gebaute Bibliothek von github.com/bblanchon/pdfium-binaries (feste Version + Pruefsumme)
# -> src-tauri/pdfium/pdfium.dll (nicht im Repo) und die Lizenzen nach licenses/LICENSE-pdfium.txt.
# Die Version muss zur Funktion pdfium_8125 von pdfium-render passen (uf-core/Cargo.toml).
$ErrorActionPreference = 'Stop'
$repo = Split-Path (Split-Path $PSScriptRoot)
$ver = 'chromium/8125'
$sha = '9a964261760cff52570aabf038ab346d3a5034dd8b30d0d5fe8861235d356b8b'
$dst = Join-Path $repo 'src-tauri\pdfium'
$dll = Join-Path $dst 'pdfium.dll'
$stamp = Join-Path $dst 'VERSION.txt'
if ((Test-Path $dll) -and (Test-Path $stamp) -and ((Get-Content $stamp -Raw).Trim() -eq "$ver $sha")) { Write-Host 'PDFium bereit.'; exit 0 }

$tmp = Join-Path $env:TEMP 'uf-pdfium'
Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $tmp, $dst | Out-Null
$tgz = Join-Path $tmp 'pdfium-win-x64.tgz'
Write-Host "Lade PDFium $ver"
& curl.exe -sfL -o $tgz "https://github.com/bblanchon/pdfium-binaries/releases/download/$ver/pdfium-win-x64.tgz"
if ($LASTEXITCODE) { throw 'Download fehlgeschlagen' }
if ((Get-FileHash $tgz -Algorithm SHA256).Hash.ToLower() -ne $sha) { throw 'Pruefsumme falsch' }
& tar.exe -xzf $tgz -C $tmp
if ($LASTEXITCODE) { throw 'Entpacken fehlgeschlagen' }
Copy-Item -Force (Join-Path $tmp 'bin\pdfium.dll') $dll

# alle Lizenzen in eine Datei (PDFium selbst BSD-3, dazu die eingebauten Bibliotheken)
$out = New-Object System.Text.StringBuilder
[void]$out.AppendLine("PDFium ($ver), built by bblanchon/pdfium-binaries")
[void]$out.AppendLine('https://pdfium.googlesource.com/pdfium/ - https://github.com/bblanchon/pdfium-binaries')
[void]$out.AppendLine()
[void]$out.AppendLine('===== pdfium-binaries (build scripts) =====')
[void]$out.AppendLine((Get-Content (Join-Path $tmp 'LICENSE') -Raw -Encoding UTF8))
foreach ($f in Get-ChildItem (Join-Path $tmp 'licenses') | Sort-Object { if ($_.BaseName -eq 'pdfium') { 0 } else { 1 } }, Name) {
  [void]$out.AppendLine("===== $($f.Name) =====")
  [void]$out.AppendLine((Get-Content $f.FullName -Raw -Encoding UTF8))
}
[System.IO.File]::WriteAllText((Join-Path $repo 'licenses\LICENSE-pdfium.txt'), $out.ToString().Replace("`r`n", "`n"), (New-Object System.Text.UTF8Encoding $false))
Set-Content -Path $stamp -Value "$ver $sha" -Encoding ascii
Remove-Item -Recurse -Force $tmp
Write-Host 'PDFium bereit.'
