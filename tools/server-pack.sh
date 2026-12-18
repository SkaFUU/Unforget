#!/bin/sh
# Linux-Paket der Server-Edition bauen (auf Debian 12 x64, im Repo-Ordner, nach tools/pdfium/fetch-linux.sh und
# tools/onnxruntime/fetch-linux.sh; Modelle in src-tauri/models: yunet/sface, ocr/, siglip2/):
#   sh tools/server-pack.sh [<cargo-target-dir>]   ->  unforget-server-<version>-linux-x64.tar.gz (im aktuellen Ordner)
# Inhalt: unforget-server, unforget-nas, ui, licenses, onnxruntime, pdfium, models, install.sh, server/*, LIESMICH.md
set -eu
# Oberfläche ohne Syntaxfehler (node --check) – vor jedem Paketbau. Ohne node (z. B. Bau-Container): am PC mit
# node tools/check-ui.mjs geprüft und mit UF_UI_CHECKED=1 bestätigt, sonst Abbruch
if command -v node >/dev/null 2>&1; then node tools/check-ui.mjs
elif [ "${UF_UI_CHECKED:-}" != 1 ]; then echo "Oberfläche nicht geprüft: node tools/check-ui.mjs am PC, dann UF_UI_CHECKED=1" >&2; exit 1; fi
# 0.4.3: Updater im Proxmox-Script = server/unforget-update.sh (node tools/sync-updater.mjs)
sed -n "/^  cat >\"\$1\" <<'UPD'\$/,/^UPD\$/p" proxmox/unforget.sh | sed '1d;$d' | cmp -s - server/unforget-update.sh \
  || { echo "Proxmox-Script: eingebetteter Updater veraltet – node tools/sync-updater.mjs" >&2; exit 1; }
mkdir -p "${1:-src-tauri/target}"
T=$(cd "${1:-src-tauri/target}" && pwd)
# 1.2.7 H-d: Quellen mit CRLF (Windows-Checkout) – sonst endet der Ordnername auf \r
V=$(tr -d '\r' < src-tauri/Cargo.toml | sed -n 's/^version = "\(.*\)"/\1/p' | head -1)
N="unforget-server-$V"
W=$(mktemp -d)
P="$W/$N"
export ORT_DYLIB_PATH="$(pwd)/src-tauri/onnxruntime/libonnxruntime.so"
# 1.2.8: nur für Abnahme-Testpakete z. B. UF_FEATURES=uf-core/test-delay (Release: leer)
(cd src-tauri && CARGO_TARGET_DIR="$T" cargo build --release -p uf-server ${UF_FEATURES:+--features "$UF_FEATURES"})
mkdir -p "$P/server" "$P/models" "$P/pdfium"
cp "$T/release/unforget-server" "$T/release/unforget-nas" "$P/"
cp src-tauri/pdfium/libpdfium.so "$P/pdfium/"
cp -r src-tauri/onnxruntime ui licenses "$P/"
# A8: eigene Lizenz (AGPL-3.0-only) und Hinweise gehören in jedes Paket
cp LICENSE NOTICE THIRD-PARTY-NOTICES.md "$P/"
cp src-tauri/models/yunet.onnx src-tauri/models/sface.onnx "$P/models/"
for m in ocr siglip2; do
  [ -d "src-tauri/models/$m" ] || { echo "Modell fehlt: src-tauri/models/$m"; exit 1; }
  cp -r "src-tauri/models/$m" "$P/models/"
done
cp server/install.sh "$P/"
cp server/install-nas.sh server/unforget.service server/unforget-nas.socket server/unforget-nas@.service "$P/server/"
# 0.4.3: Updater und Update-Helfer (Socket) – die Oberfläche bietet damit „Jetzt aktualisieren“ an
cp server/unforget-update.sh server/unforget-update.socket server/unforget-update@.service "$P/server/"
cp docs/server-installation.md "$P/LIESMICH.md"
echo "$V" > "$P/VERSION"
tar czf "$N-linux-x64.tar.gz" -C "$W" "$N"
rm -rf "$W"
ls -la "$N-linux-x64.tar.gz"
sha256sum "$N-linux-x64.tar.gz"
