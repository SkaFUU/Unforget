# Baut das Modell fuer die Inhaltssuche (SigLIP 2, mehrsprachig) nach src-tauri/models/siglip2.
# Quelle: onnx-community/siglip2-base-patch16-224-ONNX (Apache 2.0, von google/siglip2-base-patch16-224).
#   Bildmodell:  vision_model_q4.onnx (4 Bit Gewichte, 60 MB)
#   Textmodell:  text_model_q4f16.onnx, Wortschatz-Tabelle mit shrink_text.py auf 8 Bit (422 -> 235 MB)
# Braucht nur curl und uv (https://docs.astral.sh/uv/, portable .exe genuegt); Python wird von uv geholt.
#   powershell -File tools/clip-model/prepare.ps1 [-Uv C:\pfad\uv.exe]
param([string]$Uv = 'uv')
$ErrorActionPreference = 'Stop'
$repo = Split-Path (Split-Path $PSScriptRoot)
$out = Join-Path $repo 'src-tauri\models\siglip2'
$tmp = Join-Path $env:TEMP 'uf-clip-prepare'
New-Item -ItemType Directory -Force $out, $tmp | Out-Null
$base = 'https://huggingface.co/onnx-community/siglip2-base-patch16-224-ONNX/resolve/main'
# feste Version, damit das Ergebnis immer gleich ist
$rev = 'ba1f3b0843f24bc5417d38e19c37b287d719b2f4'
function Get-File($rel, $dst) {
  if (-not (Test-Path $dst)) {
    Write-Host "Lade $rel"
    & curl.exe -fsSL -o "$dst.part" "$($base -replace 'main$', $rev)/$rel"
    if ($LASTEXITCODE) { throw "Download fehlgeschlagen: $rel" }
    Move-Item "$dst.part" $dst
  }
}
Get-File 'onnx/vision_model_q4.onnx' (Join-Path $tmp 'vision.onnx')
Get-File 'onnx/text_model_q4f16.onnx' (Join-Path $tmp 'text_q4f16.onnx')
Get-File 'tokenizer.json' (Join-Path $tmp 'tokenizer.json')
Copy-Item (Join-Path $tmp 'vision.onnx'), (Join-Path $tmp 'tokenizer.json') $out -Force
Write-Host 'Verkleinere den Wortschatz des Textmodells'
# Python und Pakete nur im Temp-Ordner, nichts im Benutzerprofil
$env:UV_CACHE_DIR = Join-Path $tmp 'uv-cache'
$env:UV_PYTHON_INSTALL_DIR = Join-Path $tmp 'uv-python'
$env:UV_NO_CONFIG = '1'
& $Uv run --no-project --python 3.12 --with onnx==1.19.1 --with numpy python (Join-Path $PSScriptRoot 'shrink_text.py') (Join-Path $tmp 'text_q4f16.onnx') (Join-Path $out 'text.onnx')
if ($LASTEXITCODE) { throw 'shrink_text.py fehlgeschlagen' }
Copy-Item (Join-Path $PSScriptRoot 'clip.json') $out -Force
Get-ChildItem $out | ForEach-Object { '{0,-16} {1,8:N1} MB' -f $_.Name, ($_.Length / 1MB) }
