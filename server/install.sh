#!/bin/sh
# Unforget Server-Edition aus dem Paket installieren oder aktualisieren (Debian 12, z. B. Proxmox-LXC), als root:
#   tar xzf unforget-server-<version>-linux-x64.tar.gz && cd unforget-server-<version>
#   sh install.sh          Server (Browser-Oberfläche :8080, Abgleich mit den Handys)
#   sh install.sh --nas    dazu Samba-Freigaben für den Windows-Explorer (nur LXC/Debian, nicht Docker), gleich an
#   sh install.sh --nas-off  (ab 0.4.1) Samba einrichten, aber aus – einschalten in Verwalten → Freigaben
# Ein Update ist derselbe Aufruf mit dem neuen Paket (ohne Zusatz); Datenordner /var/lib/unforget und /srv bleiben
# unberührt, Samba bleibt so an oder aus, wie es in der Oberfläche geschaltet ist.
# Ab 0.4.3 einfacher: unforget-update (holt, prüft, installiert, bewahrt die vorige Version auf und tauscht zurück,
# falls die neue nicht startet) – oder in der Oberfläche: Einstellungen → Über → „Jetzt aktualisieren“.
# Sprache der Ausgabe (0.4.2): UF_LANG=de|en (das Proxmox-Script setzt es); sonst Deutsch. Ausgaben von apt/systemd
# laufen still mit und erscheinen nur bei einem Fehler. UF_QUIET=1: ohne die Abschluss-Zusammenfassung.
set -eu
D=$(cd "$(dirname "$0")" && pwd)
L=${UF_LANG:-de}
say() { if [ "$L" = en ]; then printf '%s\n' "$2"; else printf '%s\n' "$1"; fi; }
[ "$(id -u)" = 0 ] || { say "Bitte als root ausführen." "Please run as root."; exit 1; }
[ -x "$D/unforget-server" ] || { say "unforget-server fehlt in $D – Paket vollständig entpackt?" "unforget-server missing in $D – package fully unpacked?"; exit 1; }

export DEBIAN_FRONTEND=noninteractive
# Standbilder aus Videos und HEIC/AVIF (iPhone) – ohne sie läuft der Server, zeigt aber dort nur Platzhalter
say "Zusatzprogramme (ffmpeg, HEIC) …" "Helper programs (ffmpeg, HEIC) …"
# 1.2.7: frischer Container ohne Paketlisten (404) – dann einmal apt-get update und nochmals
{ apt-get install -y -qq ffmpeg libheif-examples || { apt-get update -qq && apt-get install -y -qq ffmpeg libheif-examples; }; } >/dev/null 2>&1 || say "Hinweis: ffmpeg/libheif-examples ließen sich nicht installieren (Videos/HEIC zeigen dann Platzhalter)." "Note: ffmpeg/libheif-examples could not be installed (videos/HEIC then show placeholders)."

say "Programm nach /opt/unforget …" "Program to /opt/unforget …"
id unforget >/dev/null 2>&1 || useradd --system --home-dir /var/lib/unforget --shell /usr/sbin/nologin unforget
systemctl stop unforget 2>/dev/null || true
mkdir -p /opt/unforget /var/lib/unforget /srv
for x in ui licenses onnxruntime pdfium models; do
  rm -rf "/opt/unforget/$x"
  cp -r "$D/$x" /opt/unforget/
done
install -m 0755 "$D/unforget-server" /opt/unforget/unforget-server
# installierte Version (unforget-update vergleicht damit)
[ -f "$D/VERSION" ] && install -m 0644 "$D/VERSION" /opt/unforget/VERSION
chown unforget /var/lib/unforget
# M14 (1.0): Datenordner nur für den Dienst (Dateien darin setzt der Dienst beim Start auf 0600)
chmod 0700 /var/lib/unforget
install -m 0644 "$D/server/unforget.service" /etc/systemd/system/unforget.service
# 0.4.3: Updater (auch über pct exec <CT> -- unforget-update erreichbar) und Update-Helfer für „Jetzt aktualisieren“
# in der Oberfläche: eigener Socket, nimmt nur die feste Aktion „update“ an (server/unforget-update.socket)
if [ -f "$D/server/unforget-update.sh" ]; then
  install -o root -g root -m 0755 "$D/server/unforget-update.sh" /usr/local/bin/unforget-update
  ln -sf /usr/local/bin/unforget-update /usr/sbin/unforget-update
fi
if [ -x "$D/unforget-nas" ] && [ -f "$D/server/unforget-update.socket" ]; then
  install -o root -g root -m 0755 "$D/unforget-nas" /opt/unforget/unforget-nas
  install -o root -g root -m 0644 "$D/server/unforget-update.socket" /etc/systemd/system/unforget-update.socket
  install -o root -g root -m 0644 "$D/server/unforget-update@.service" /etc/systemd/system/unforget-update@.service
fi
systemctl daemon-reload
systemctl enable --now unforget >/dev/null 2>&1
[ -f /etc/systemd/system/unforget-update.socket ] && systemctl enable --now unforget-update.socket >/dev/null 2>&1

# Samba: auf Wunsch oder wenn schon eingerichtet (dann aktualisieren, An/Aus bleibt)
case "${1:-}" in
  --nas) sh "$D/server/install-nas.sh" "$D" ;;
  --nas-off) sh "$D/server/install-nas.sh" "$D" --off ;;
  *) if [ -e /etc/systemd/system/unforget-nas.socket ]; then sh "$D/server/install-nas.sh" "$D"; fi ;;
esac

sleep 4
if systemctl is-active --quiet unforget; then
  say "Dienst unforget läuft." "Service unforget is running."
else
  say "Dienst unforget läuft NICHT – journalctl -u unforget" "Service unforget is NOT running – journalctl -u unforget"
  exit 1
fi
[ -n "${UF_QUIET:-}" ] && exit 0
TZ_NOW=$(timedatectl show -p Timezone --value 2>/dev/null || echo "?")
V=$(cat "$D/VERSION" 2>/dev/null || true)
# echte Adresse (0.4.3) statt Platzhalter
IP=$(hostname -I 2>/dev/null | awk '{print $1}')
PORT=$(sed -n 's/.*--listen [^ ]*:\([0-9][0-9]*\).*/\1/p' /etc/systemd/system/unforget.service | head -1)
echo
say "Fertig: Unforget $V läuft." "Done: Unforget $V is running."
say "  Browser:           http://${IP:-<adresse-dieses-rechners>}:${PORT:-8080}" "  Browser:           http://${IP:-<address-of-this-machine>}:${PORT:-8080}"
say "  Einrichtungs-Code: journalctl -u unforget | grep Einrichtungs-Code   (nur beim ersten Start)" "  Setup code:        journalctl -u unforget | grep Einrichtungs-Code   (first start only)"
say "  Zeitzone:          $TZ_NOW   (falsch? timedatectl set-timezone Europe/Vienna – sonst sind Video-Zeiten versetzt)" "  Time zone:         $TZ_NOW   (wrong? timedatectl set-timezone Europe/Vienna – otherwise video times are shifted)"
say "  Foto-Ordner und Freigaben nur unter /srv (siehe LIESMICH.md)." "  Photo folders and shares only under /srv (see LIESMICH.md)."
