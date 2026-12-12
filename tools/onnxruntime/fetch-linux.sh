#!/bin/sh
# ONNX Runtime fuer Linux (Server-Edition) holen: sh tools/onnxruntime/fetch-linux.sh [zielordner]
# Offizielle Ausgabe von Microsoft als NuGet-Paket Microsoft.ML.OnnxRuntime (nuget.org; laeuft ab glibc 2.28, also
# Debian 12). unforget-server laedt sie zur Laufzeit (ort load-dynamic, mindestens 1.22).
# Ergebnis: <ziel>/libonnxruntime.so. ORT_VER zum Wechseln, ORT_SHA = erwartete sha256 des Pakets,
# ORT_ARCH = x64 (Standard) oder arm64 (das Paket enthaelt beide).
set -eu
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
DST="${1:-$ROOT/src-tauri/onnxruntime}"
VER="${ORT_VER:-1.31.1}"
ARCH="${ORT_ARCH:-x64}"
case "$ARCH" in x64|arm64) ;; *) echo "ORT_ARCH muss x64 oder arm64 sein" >&2; exit 1 ;; esac
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
echo "Lade ONNX Runtime $VER (NuGet, linux-$ARCH)"
curl -sfL -o "$TMP/o.zip" "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/$VER/microsoft.ml.onnxruntime.$VER.nupkg"
GOT="$(sha256sum "$TMP/o.zip" | cut -d' ' -f1)"
# 1.1.0 (A9 K5): feste Pruefsumme je Version (ein Paket fuer x64 und arm64); gegengeprueft mit packageHash (SHA512)
# im nuget.org-Katalog. Andere Version: ORT_SHA mitgeben, sonst Abbruch.
if [ -z "${ORT_SHA:-}" ]; then
  case "$VER" in
    1.31.1) ORT_SHA=6871ccbc97f3d5bdb4095a1dcec33aa78d56f6ed8de5980ef5fa1d9f2e7c679a ;;
    *) echo "Keine Pruefsumme fuer ONNX Runtime $VER bekannt: ORT_SHA=$GOT pruefen und mitgeben" >&2; exit 1 ;;
  esac
fi
if [ "$GOT" != "$ORT_SHA" ]; then echo "Pruefsumme falsch: $GOT (erwartet $ORT_SHA)" >&2; exit 1; fi
echo "sha256 $GOT"
mkdir -p "$DST"
# nur die Linux-Bibliothek und die Lizenz aus dem Paket (zip; python3 ist in Debian immer da, unzip nicht)
python3 - "$TMP/o.zip" "$DST" "$ARCH" <<'EOF'
import sys, zipfile
z = zipfile.ZipFile(sys.argv[1])
open(sys.argv[2] + "/libonnxruntime.so", "wb").write(z.read("runtimes/linux-" + sys.argv[3] + "/native/libonnxruntime.so"))
for n in z.namelist():
    if n.upper().startswith("LICENSE"):
        open(sys.argv[2] + "/LICENSE-onnxruntime.txt", "wb").write(z.read(n))
        break
EOF
echo "$VER linux-$ARCH $GOT" > "$DST/VERSION.txt"
echo "ONNX Runtime bereit: $DST/libonnxruntime.so"
