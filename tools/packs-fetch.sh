#!/bin/sh
# Zusatzpakete (Modelle) fuer das Docker-Image holen: sh tools/packs-fetch.sh <zielordner> [paket …]
# Liest Adresse, Groesse und SHA-256 aus src-tauri/crates/uf-core/src/packs.json (dieselbe Liste wie in der App) und
# entpackt nach <zielordner> (ergibt <ziel>/ocr/…, <ziel>/siglip2/…). Ohne Paketnamen: ocr und clip.
# PACKS_BASE ersetzt die Adresse aus packs.json (z. B. zum Testen vor einer Umbenennung des Repos).
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DST="${1:?Zielordner fehlt}"
shift
[ "$#" -gt 0 ] || set -- ocr clip
mkdir -p "$DST"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
for ID in "$@"; do
  # file size sha256 base (eine Zeile)
  LINE="$(python3 - "$ROOT/src-tauri/crates/uf-core/src/packs.json" "$ID" <<'EOF'
import json, sys
c = json.load(open(sys.argv[1], encoding="utf-8"))
p = next((p for p in c["packs"] if p["id"] == sys.argv[2]), None)
if not p:
    sys.exit("unbekanntes Paket " + sys.argv[2])
print(p["file"], p["size"], p["sha256"], c["base"])
EOF
)"
  set -- $LINE "$@"
  FILE="$1"; SIZE="$2"; SHA="$3"; BASE="${PACKS_BASE:-$4}"
  shift 4
  echo "Lade $FILE ($SIZE Bytes)"
  curl -sfL --retry 3 -o "$TMP/$FILE" "$BASE$FILE"
  GOT_SIZE="$(stat -c %s "$TMP/$FILE")"
  GOT="$(sha256sum "$TMP/$FILE" | cut -d' ' -f1)"
  if [ "$GOT_SIZE" != "$SIZE" ] || [ "$GOT" != "$SHA" ]; then echo "Paket $FILE stimmt nicht (Groesse $GOT_SIZE, sha256 $GOT)" >&2; exit 1; fi
  python3 - "$TMP/$FILE" "$DST" <<'EOF'
import sys, zipfile, os
z = zipfile.ZipFile(sys.argv[1])
for n in z.namelist():
    if n.startswith("/") or ".." in n.split("/"):
        sys.exit("ungueltiger Pfad im Paket: " + n)
z.extractall(sys.argv[2])
EOF
  rm -f "$TMP/$FILE"
  echo "Paket $ID bereit"
done
