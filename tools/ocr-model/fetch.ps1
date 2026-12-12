# Modelle der Texterkennung (Dokumente) holen:
#   powershell -File tools/ocr-model/fetch.ps1
# PP-OCRv5 von PaddlePaddle (Apache-2.0), offizielle ONNX-Fassungen auf Hugging Face, feste Version + Pruefsumme:
#   Textzeilen finden:  PaddlePaddle/PP-OCRv5_mobile_det_onnx
#   Text lesen (lateinische Schrift, auch Deutsch mit Umlauten): PaddlePaddle/latin_PP-OCRv5_mobile_rec_onnx
# -> src-tauri/models/ocr/ (nicht im Repo; im Installer eingebaut). rec.yml enthaelt das Zeichenverzeichnis.
$ErrorActionPreference = 'Stop'
$repo = Split-Path (Split-Path $PSScriptRoot)
$dst = Join-Path $repo 'src-tauri\models\ocr'
$files = @(
  @{ name = 'det.onnx'; url = 'https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx/resolve/e6f4fa85f00e168c862bc462aebca69eef9b3d3d/inference.onnx'; sha = 'a431985659dc921974177a95adcfbb90fd9e51989a5e04d70d0b75f597b6e61d' },
  @{ name = 'det.yml'; url = 'https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx/resolve/e6f4fa85f00e168c862bc462aebca69eef9b3d3d/inference.yml'; sha = '98069072e1b6b37d727fd9d9f11725faa46d6ea0de012f2ed26caea011c37699' },
  @{ name = 'rec.onnx'; url = 'https://huggingface.co/PaddlePaddle/latin_PP-OCRv5_mobile_rec_onnx/resolve/89d3a50e2c27e2e7cceeab0e944c25c807d5db4f/inference.onnx'; sha = '7888113072263cb471b93f66dd5e2ad70548dc526fa1ace760d0d973dd121498' },
  @{ name = 'rec.yml'; url = 'https://huggingface.co/PaddlePaddle/latin_PP-OCRv5_mobile_rec_onnx/resolve/89d3a50e2c27e2e7cceeab0e944c25c807d5db4f/inference.yml'; sha = '0bbe984570f597af3638e50bdf2e8276f3ab26a61966096538b3b0d1849f5c84' }
)
New-Item -ItemType Directory -Force $dst | Out-Null
foreach ($f in $files) {
  $p = Join-Path $dst $f.name
  $ok = (Test-Path $p) -and ((-not $f.sha) -or (Get-FileHash $p -Algorithm SHA256).Hash.ToLower() -eq $f.sha)
  if ($ok) { continue }
  Write-Host "Lade $($f.name)"
  & curl.exe -sfL -o "$p.part" $f.url
  if ($LASTEXITCODE) { throw "Download fehlgeschlagen: $($f.url)" }
  if ($f.sha -and (Get-FileHash "$p.part" -Algorithm SHA256).Hash.ToLower() -ne $f.sha) { Remove-Item "$p.part"; throw "Pruefsumme falsch: $($f.name)" }
  Move-Item -Force "$p.part" $p
}
Write-Host 'Texterkennung bereit.'
