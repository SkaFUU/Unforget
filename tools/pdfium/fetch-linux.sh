#!/bin/sh
# PDFium fuer Linux (Server-Edition, Docker/LXC) holen: sh tools/pdfium/fetch-linux.sh [zielordner]
# Fertig gebaute Bibliothek von github.com/bblanchon/pdfium-binaries, gleiche Version wie fetch.ps1 (pdfium_8125).
# Ergebnis: <zielordner>/libpdfium.so (Standard src-tauri/pdfium)
set -eu
VER="chromium/8125"
ARCH="${PDFIUM_ARCH:-x64}"
# 1.1.0 (A9 K5): feste Pruefsummen (sha256) je Architektur, gegengeprueft mit dem „digest“ der GitHub-Release-Dateien.
# Andere Version/Architektur: PDFIUM_SHA mitgeben.
case "$ARCH" in
  x64) PIN=e1c3ce6e270cb5e0c20816b379ad9f2c1309972697c505f508de92bf5e7d6659 ;;
  arm64) PIN=8b8818f2ec57d1b213d952ca6d7f0ffeca9d0110487d0e20ad83ba918bc92efa ;;
  *) PIN= ;;
esac
SHA="${PDFIUM_SHA:-$PIN}"
if [ -z "$SHA" ]; then echo "Keine Pruefsumme fuer PDFium linux-$ARCH: PDFIUM_SHA mitgeben" >&2; exit 1; fi
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
DST="${1:-$ROOT/src-tauri/pdfium}"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
mkdir -p "$DST"
echo "Lade PDFium $VER (linux-$ARCH)"
curl -sfL -o "$TMP/p.tgz" "https://github.com/bblanchon/pdfium-binaries/releases/download/$VER/pdfium-linux-$ARCH.tgz"
GOT="$(sha256sum "$TMP/p.tgz" | cut -d' ' -f1)"
if [ "$GOT" != "$SHA" ]; then echo "Pruefsumme falsch: $GOT (erwartet $SHA)" >&2; exit 1; fi
echo "sha256 $GOT"
tar -xzf "$TMP/p.tgz" -C "$TMP"
cp "$TMP/lib/libpdfium.so" "$DST/libpdfium.so"
echo "$VER $GOT" > "$DST/VERSION.txt"
echo "PDFium bereit: $DST/libpdfium.so"
