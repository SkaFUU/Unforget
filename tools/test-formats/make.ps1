# Testdateien fuer den Formattest erzeugen bzw. herunterladen:
#   powershell -File tools/test-formats/make.ps1 [-Uv C:\pfad\uv.exe]
# 1. laedt die grossen Quelldateien (DNG) nach tests/fixtures/download (nicht im Repo, Pruefsumme fest)
# 2. erzeugt aus dem NASA-Foto alle Format-Varianten nach tests/fixtures/gen (im Repo, klein)
# Die erzeugten Dateien liegen im Repo – Schritt 2 ist nur noetig, wenn sich make.py aendert.
# Python und Pakete holt uv in einen Temp-Ordner, nichts im Benutzerprofil.
param([string]$Uv = 'uv', [switch]$Gen, [switch]$Docs)
$ErrorActionPreference = 'Stop'
$repo = Split-Path (Split-Path $PSScriptRoot)
$fx = Join-Path $repo 'src-tauri\crates\uf-core\tests\fixtures'
$ua = 'UnforgetTestFixtures/1.0 (automated tests)'

# große Dateien (Quelle, Lizenz: siehe tests/fixtures/SOURCES.md)
$downloads = @(
  @{ name = 'pixel4xl.dng'; url = 'https://raw.pixls.us/data/Google/Pixel%204%20XL/IMG_20191023_125156.dng'; sha = '0c03a6c93b4b8593cd0e4426166e6389710007238b82eb23861ef191322f0c54' }
)
New-Item -ItemType Directory -Force (Join-Path $fx 'download') | Out-Null
foreach ($d in $downloads) {
  $dst = Join-Path $fx "download\$($d.name)"
  if ((Test-Path $dst) -and (Get-FileHash $dst -Algorithm SHA256).Hash.ToLower() -eq $d.sha) { continue }
  Write-Host "Lade $($d.name)"
  & curl.exe -sfL -A $ua -o "$dst.part" $d.url
  if ($LASTEXITCODE) { throw "Download fehlgeschlagen: $($d.url)" }
  if ((Get-FileHash "$dst.part" -Algorithm SHA256).Hash.ToLower() -ne $d.sha) { Remove-Item "$dst.part"; throw "Pruefsumme falsch: $($d.name)" }
  Move-Item -Force "$dst.part" $dst
}

if ($Gen -or -not (Test-Path (Join-Path $fx 'gen\generated.json'))) {
  $tmp = Join-Path $env:TEMP 'uf-test-formats'
  New-Item -ItemType Directory -Force $tmp | Out-Null
  $env:UV_CACHE_DIR = Join-Path $tmp 'uv-cache'
  $env:UV_PYTHON_INSTALL_DIR = Join-Path $tmp 'python'
  $env:UV_NO_CONFIG = '1'
  & $Uv run --no-project --python 3.12 --with 'pillow==11.3.0' --with 'pillow-heif==1.1.0' --with 'piexif==1.1.3' --with 'imageio-ffmpeg==0.6.0' `
    python (Join-Path $PSScriptRoot 'make.py') $fx
  if ($LASTEXITCODE) { throw 'make.py fehlgeschlagen' }
}
# Testdokumente (tests/fixtures/docs, im Repo; neu erzeugen mit -Docs)
if ($Docs -or -not (Test-Path (Join-Path $fx 'docs\generated.json'))) {
  $tmp = Join-Path $env:TEMP 'uf-test-formats'
  New-Item -ItemType Directory -Force $tmp | Out-Null
  $env:UV_CACHE_DIR = Join-Path $tmp 'uv-cache'
  $env:UV_PYTHON_INSTALL_DIR = Join-Path $tmp 'python'
  $env:UV_NO_CONFIG = '1'
  & $Uv run --no-project --python 3.12 --with 'pillow==11.3.0' --with 'reportlab==4.4.4' --with 'python-docx==1.2.0' --with 'openpyxl==3.1.5' --with 'pypdf==6.1.1' --with 'cryptography==46.0.3' `
    python (Join-Path $PSScriptRoot 'make_docs.py') $fx
  if ($LASTEXITCODE) { throw 'make_docs.py fehlgeschlagen' }
}
# PDFium fuer die Dokumente-Tests
& powershell -NoProfile -File (Join-Path (Split-Path $PSScriptRoot) 'pdfium\fetch.ps1')
if ($LASTEXITCODE) { throw 'PDFium fehlt' }
# Modelle der Texterkennung (Dokumente-Test und Installer)
& powershell -NoProfile -File (Join-Path (Split-Path $PSScriptRoot) 'ocr-model\fetch.ps1')
if ($LASTEXITCODE) { throw 'Modelle der Texterkennung fehlen' }
Write-Host 'Testdateien bereit.'
