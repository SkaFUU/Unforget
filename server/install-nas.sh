#!/bin/sh
# Unforget 0.4: Samba-Freigaben einrichten (nur Proxmox-LXC / Debian, nicht Docker). Einmal als root ausfuehren,
# nachdem die Server-Edition installiert ist (docs/server-installation.md, Abschnitt A):
#   sh server/install-nas.sh [<ordner mit unforget-nas>] [--off]   (aus dem Paket: sh install.sh --nas | --nas-off)
# An oder aus (0.4.1): Beim ersten Einrichten ist Samba danach an, mit --off aus (dann in Unforget unter
# Verwalten → Freigaben „Im Windows-Netz anbieten“ einschalten). Erneut ausgeführt (Update) bleibt es, wie es ist.
# Sprache (0.4.2): UF_LANG=de|en, sonst Deutsch; apt/systemd laufen still (bei Fehlern kommt ihre Ausgabe).
# Was passiert:
#   - Samba und wsdd (Windows findet den Server unter „Netzwerk“) werden installiert
#   - /etc/samba/smb.conf bekommt die Zeile include = /etc/samba/unforget.conf; ab 1.0 fallen die Debian-Abschnitte
#     [homes], [printers], [print$] weg und [global] bekommt load printers = no / disable spoolss = yes
#     (Sicherung des Originals: smb.conf.vor-unforget)
#   - der Helfer unforget-nas kommt nach /opt/unforget, dazu Socket und Dienst (systemd)
#   - Freigaben liegen unter /srv (der Unforget-Dienst darf nur dort schreiben)
# Keine Festplatten, kein RAID/ZFS, keine System-Updates.
set -eu
L=${UF_LANG:-de}
say() { if [ "$L" = en ]; then printf '%s\n' "$2"; else printf '%s\n' "$1"; fi; }
SRC=src-tauri/target/release
OFF=0
for a in "$@"; do
  case "$a" in
    --off) OFF=1 ;;
    *) SRC="$a" ;;
  esac
done
# erstes Einrichten? (danach: An/Aus nicht mehr anfassen – das schaltet der Verwalter in der Oberfläche)
FIRST=1
[ -e /etc/systemd/system/unforget-nas.socket ] && FIRST=0
# Dienst-Dateien liegen neben diesem Skript (Repo: server/, Paket: server/)
H=$(cd "$(dirname "$0")" && pwd)
[ "$(id -u)" = 0 ] || { say "Bitte als root ausführen." "Please run as root."; exit 1; }
[ -x "$SRC/unforget-nas" ] || { say "unforget-nas nicht gefunden in $SRC (cargo build --release -p uf-server)" "unforget-nas not found in $SRC (cargo build --release -p uf-server)"; exit 1; }
id unforget >/dev/null 2>&1 || { say "Benutzer unforget fehlt – zuerst die Server-Edition installieren." "User unforget missing – install the server edition first."; exit 1; }

# fremde Ausgaben still; bei Fehler zeigen
LOG=$(mktemp)
quiet() { if ! "$@" >>"$LOG" 2>&1; then cat "$LOG" >&2; return 1; fi; }

export DEBIAN_FRONTEND=noninteractive
# aus: Debian startet Dienste beim Installieren sofort – das verhindert policy-rc.d (nur für diese Installation)
NOSTART=0
if [ "$FIRST" = 1 ] && [ "$OFF" = 1 ] && [ ! -e /usr/sbin/policy-rc.d ]; then
  printf '#!/bin/sh\nexit 101\n' > /usr/sbin/policy-rc.d && chmod 0755 /usr/sbin/policy-rc.d && NOSTART=1
fi
trap 'if [ "$NOSTART" = 1 ]; then rm -f /usr/sbin/policy-rc.d; fi; rm -f "$LOG"' EXIT
say "Samba und wsdd …" "Samba and wsdd …"
# 1.2.7: frischer Container ohne Paketlisten (404) – dann einmal apt-get update und nochmals
apt-get install -y -qq samba >>"$LOG" 2>&1 || { quiet apt-get update -qq && quiet apt-get install -y -qq samba; }
apt-get install -y -qq wsdd >>"$LOG" 2>&1 || apt-get install -y -qq wsdd2 >>"$LOG" 2>&1 || say "Hinweis: wsdd nicht verfügbar – der Server erscheint dann nicht von selbst unter „Netzwerk“ (Zugriff über \\\\<adresse> geht trotzdem)." "Note: wsdd not available – the server will not appear under “Network” by itself (\\\\<address> still works)."

# smb.conf: nur die include-Zeile (am Ende); unforget.conf anfangs leer
CONF=/etc/samba/smb.conf
grep -Eq '^[[:space:]]*include[[:space:]]*=[[:space:]]*/etc/samba/unforget.conf[[:space:]]*$' "$CONF" || {
  cp "$CONF" "$CONF.vor-unforget"
  printf '\n# Freigaben von Unforget (Oberflaeche: Verwalten -> Freigaben)\ninclude = /etc/samba/unforget.conf\n' >> "$CONF"
}
[ -f /etc/samba/unforget.conf ] || printf '# Von Unforget erzeugt\n' > /etc/samba/unforget.conf

# M12 (1.0): Debian-Abschnitte [homes], [printers], [print$] entfernen – im Explorer erschienen sonst „print$“ und eine
# kaputte Freigabe mit dem eigenen Namen. Keine Drucker: load printers = no, disable spoolss = yes in [global].
# Neu- und aktualisierte Installationen; Sicherung bleibt smb.conf.vor-unforget. Nur schreiben, wenn sich etwas ändert
# und testparm die neue Fassung annimmt.
[ -f "$CONF.vor-unforget" ] || cp "$CONF" "$CONF.vor-unforget"
NEW=$(mktemp)
awk '
  function sec(l) { l = tolower(l); gsub(/^[ \t]*\[|\][ \t]*$/, "", l); return l }
  /^[ \t]*\[[^]]*\][ \t]*$/ {
    s = sec($0); drop = (s == "homes" || s == "printers" || s == "print$")
    if (drop) next
    print
    if (s == "global" && !done) { print "   load printers = no"; print "   disable spoolss = yes"; done = 1 }
    next
  }
  # include-Zeilen (unsere steht am Dateiende, also meist hinter [print$]) und unser Kommentar bleiben immer
  drop && !/^[ \t]*include[ \t]*=/ && !/^#.*Unforget/ { next }
  /^[ \t]*(load[ \t]+printers|disable[ \t]+spoolss)[ \t]*=/ { next }
  { print }
' "$CONF" > "$NEW"
if ! cmp -s "$CONF" "$NEW"; then
  if testparm -s --suppress-prompt "$NEW" >/dev/null 2>&1; then
    cat "$NEW" > "$CONF"
    systemctl is-active --quiet smbd && { smbcontrol smbd reload-config >/dev/null 2>&1 || systemctl reload smbd >/dev/null 2>&1 || true; }
  else
    say "Hinweis: smb.conf nicht bereinigt (testparm lehnt die neue Fassung ab) – [homes]/[printers] bleiben." "Note: smb.conf not cleaned up (testparm rejects the new version) – [homes]/[printers] stay."
  fi
fi
rm -f "$NEW"

install -o root -g root -m 0755 "$SRC/unforget-nas" /opt/unforget/unforget-nas
install -o root -g root -m 0644 "$H/unforget-nas.socket" /etc/systemd/system/unforget-nas.socket
install -o root -g root -m 0644 "$H/unforget-nas@.service" /etc/systemd/system/unforget-nas@.service
install -d -o unforget -g unforget -m 2775 /srv

quiet systemctl daemon-reload
quiet systemctl enable --now unforget-nas.socket
if [ "$NOSTART" = 1 ]; then rm -f /usr/sbin/policy-rc.d; NOSTART=0; fi
# Samba-Dienste, die es hier gibt (wsdd heißt je nach Paket wsdd oder wsdd2)
UNITS=""
for u in smbd nmbd wsdd wsdd2; do
  systemctl cat "$u.service" >/dev/null 2>&1 && UNITS="$UNITS $u"
done
if [ "$FIRST" = 1 ]; then
  if [ "$OFF" = 1 ]; then
    systemctl disable --now $UNITS >/dev/null 2>&1 || true
    STATE=$(say "aus – einschalten in Unforget: Verwalten → Freigaben → Im Windows-Netz anbieten (Samba)" "off – switch on in Unforget: Manage → Shares → Offer in the Windows network (Samba)")
  else
    quiet systemctl enable --now $UNITS
    STATE=$(say "an" "on")
  fi
else
  if systemctl is-active --quiet smbd; then STATE=$(say "unverändert (an)" "unchanged (on)"); else STATE=$(say "unverändert (aus)" "unchanged (off)"); fi
fi
quiet testparm -s --suppress-prompt
say "Samba-Helfer eingerichtet. Samba: $STATE" "Samba helper set up. Samba: $STATE"
