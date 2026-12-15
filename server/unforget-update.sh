#!/bin/sh
# Unforget Server auf die neueste Version bringen (als root): unforget-update
# Liegt unter /usr/local/bin/unforget-update, dazu /usr/sbin/unforget-update (pct exec <CT> -- unforget-update).
# Holt latest.json des neuesten Releases (SkaFUU/Unforget), daraus Version, Adresse und SHA-256 des
# Server-Pakets, prüft die Summe und installiert. Daten (/var/lib/unforget), Freigaben (/srv) und Samba an/aus bleiben.
#   unforget-update [--force]                        neueste Version (--force: auch wenn schon installiert)
#   unforget-update --file <paket> --sha256 <summe>  aus einer Datei
#   --ui      vom Update-Helfer gestartet („Jetzt aktualisieren“ bzw. nächtliches Update in der Oberfläche)
#   --first   Erstinstallation (Proxmox-Script): Samba-Helfer einrichten, Samba aus
# Sicher zurück (0.4.3): vor dem Austausch wird /opt/unforget nach /opt/unforget.prev kopiert (nur eine vorige
# Version), die Datenbank gesichert. Antwortet der Dienst danach nicht innerhalb der Frist, wird automatisch
# zurückgetauscht; der Grund steht im Journal (journalctl -t unforget-update) und die Oberfläche meldet es.
# Stand für die Oberfläche: /var/lib/unforget-update/state.json.
# Andere Quelle (nur zum Prüfen): /etc/unforget/update.conf (root, nicht für andere beschreibbar), Zeilen
#   UF_LATEST_URL=https://… oder file:///…   UF_PKG_BASE=<erlaubter Anfang der Paket-Adresse>   UF_HEALTH_WAIT=<s>
# Sprache: UF_LANG=de|en, sonst nach der Locale (de* = Deutsch, sonst Englisch).
set -eu
REPO=SkaFUU/Unforget
ASSET=unforget-server-linux-x64.tar.gz
# 1.2: zuerst der Eintrag mit der Adresse im neuen Repo, sonst der alte (Releases bis 1.1)
PLATFORM=linux-x86_64-server
PLATFORM2=linux-x86_64-server-2
CONF=/etc/unforget/update.conf
SD=/var/lib/unforget-update
STATE=$SD/state.json
PREV=/opt/unforget.prev
UNIT=/etc/systemd/system/unforget.service
L=${UF_LANG:-}
if [ -z "$L" ]; then case "${LC_ALL:-}${LANG:-}" in de*) L=de ;; *) L=en ;; esac; fi
export UF_LANG=$L
say() { if [ "$L" = en ]; then printf '%s\n' "$2"; else printf '%s\n' "$1"; fi; }
log() { logger -t unforget-update -- "$*" 2>/dev/null || true; }

FIRST=0; FORCE=0; UI=0; FILE=""; SHA=""
while [ $# -gt 0 ]; do
  case "$1" in
    --first) FIRST=1 ;;
    --force) FORCE=1 ;;
    --ui) UI=1 ;;
    --file) FILE="${2:-}"; shift ;;
    --sha256) SHA="${2:-}"; shift ;;
    -h|--help) sed -n '2,19p' "$0"; exit 0 ;;
    *) say "unforget-update: unbekannt: $1" "unforget-update: unknown: $1" >&2; exit 2 ;;
  esac
  shift
done
[ "$(id -u)" = 0 ] || { say "Bitte als root ausführen." "Please run as root." >&2; exit 1; }

# install.sh ersetzt diese Datei – darum aus einer Kopie laufen
if [ -z "${UF_UPD_COPY:-}" ]; then
  C=$(mktemp /var/tmp/unforget-update-run.XXXXXX)
  cp "$0" "$C"
  ARGS=""
  [ "$FIRST" = 1 ] && ARGS="$ARGS --first"
  [ "$FORCE" = 1 ] && ARGS="$ARGS --force"
  [ "$UI" = 1 ] && ARGS="$ARGS --ui"
  if [ -n "$FILE" ]; then UF_UPD_COPY=$C exec sh "$C" $ARGS --file "$FILE" --sha256 "$SHA"; fi
  UF_UPD_COPY=$C exec sh "$C" $ARGS
fi

# ---------------------------------------------------------------- Einstellungen
# Nur aus einer Datei, die root gehört und die sonst niemand ändern darf
conf() {
  [ -f "$CONF" ] || return 0
  [ "$(stat -c %u "$CONF")" = 0 ] || return 0
  [ -z "$(find "$CONF" -perm /022 2>/dev/null)" ] || return 0
  sed -n "s/^[[:space:]]*$1=//p" "$CONF" | tail -1 | tr -d '"\r'
}
FEED=$(conf UF_LATEST_URL)
case "$FEED" in https://*|file:///*) ;; *) FEED="https://github.com/$REPO/releases/latest/download/latest.json" ;; esac
PKG_BASE=$(conf UF_PKG_BASE)
# A8: Das Repo hieß bis 1.0 „SkaFUU/Unforget-Releases“; GitHub leitet die alte Adresse weiter. Ohne eigene Einstellung
# gelten deshalb beide Anfänge (latest.json nennt die alte Adresse, solange es 1.0-Server gibt, die nur sie kennen).
PKG_OLD=""
case "$PKG_BASE" in https://*|file:///*) ;; *) PKG_BASE="https://github.com/$REPO/releases/download/"; PKG_OLD="https://github.com/SkaFUU/Unforget-Releases/releases/download/" ;; esac
WAIT=$(conf UF_HEALTH_WAIT)
case "$WAIT" in ''|*[!0-9]*) WAIT=90 ;; esac
PORT=$(sed -n 's/.*--listen [^ ]*:\([0-9][0-9]*\).*/\1/p' "$UNIT" 2>/dev/null | head -1)
[ -n "$PORT" ] || PORT=8080
DATA=$(sed -n 's/.*--data \([^ ]*\).*/\1/p' "$UNIT" 2>/dev/null | head -1)
[ -n "$DATA" ] || DATA=/var/lib/unforget

# ---------------------------------------------------------------- Stand für die Oberfläche
mkdir -p "$SD"
chmod 0755 "$SD"
AT=$(date -u +%Y-%m-%dT%H:%M:%SZ)
NOW=$(cat /opt/unforget/VERSION 2>/dev/null || true)
NEW=""
# Von Hand (ohne --ui): den Stand erst schreiben, wenn wirklich installiert wird – „nichts zu tun“ oder ein Abbruch
# vor dem Herunterladen überschreibt sonst die Meldung des letzten Updates, die die Oberfläche noch zeigen soll
QUIET_STATE=1
[ "$UI" = 1 ] && QUIET_STATE=0
# state <running|ok|rolledback|failed|current> <Schritt bzw. Grund>
state() {
  [ "$QUIET_STATE" = 1 ] && return 0
  printf '{"state":"%s","step":"%s","from":"%s","to":"%s","at":"%s","ui":%s}\n' "$1" "$2" "$NOW" "$NEW" "$AT" "$([ "$UI" = 1 ] && echo true || echo false)" > "$STATE.neu"
  chmod 0644 "$STATE.neu"
  mv -f "$STATE.neu" "$STATE"
}
# Abbruch vor dem Austausch: nichts verändert
fail() { # fail <code> <Text de> <Text en>
  state failed "$1"
  log "abgebrochen ($1): $2"
  say "$2" "$3" >&2
  exit 1
}

W=$(mktemp -d /var/tmp/unforget-update.XXXXXX)
trap 'rm -rf "$W" "${UF_UPD_COPY:-}"' EXIT

# nie zwei Updates gleichzeitig
exec 9>/run/unforget-update.lock
flock -n 9 || { say "Ein Update läuft schon." "An update is already running." >&2; exit 1; }

state running fetch
command -v jq >/dev/null 2>&1 || { apt-get update -qq >/dev/null 2>&1 && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq jq curl ca-certificates >/dev/null 2>&1; } || fail download "jq/curl ließen sich nicht installieren." "jq/curl could not be installed."

# ---------------------------------------------------------------- Paket holen
if [ -z "$FILE" ]; then
  J=$(curl -fsSL --max-time 60 "$FEED") || fail download "latest.json nicht erreichbar ($FEED)." "latest.json not reachable ($FEED)."
  NEW=$(printf '%s' "$J" | jq -r '.version // empty' | sed 's/^v//')
  URL=$(printf '%s' "$J" | jq -r --arg p "$PLATFORM" --arg q "$PLATFORM2" '(.platforms[$q] // .platforms[$p]).url // empty')
  SHA=$(printf '%s' "$J" | jq -r --arg p "$PLATFORM" --arg q "$PLATFORM2" '(.platforms[$q] // .platforms[$p]).sha256 // empty')
  [ -n "$NEW" ] || fail download "latest.json ohne Version." "latest.json without a version."
  if [ -z "$URL" ] && [ "$FEED" = "https://github.com/$REPO/releases/latest/download/latest.json" ]; then
    # Releases bis 0.4.2: Server-Paket nicht in latest.json – Adresse und Prüfsumme aus dem Release
    A=$(curl -fsSL --max-time 60 -H 'Accept: application/vnd.github+json' "https://api.github.com/repos/$REPO/releases/tags/v$NEW") || fail download "GitHub nicht erreichbar." "GitHub not reachable."
    URL=$(printf '%s' "$A" | jq -r --arg n "$ASSET" '.assets[] | select(.name == $n) | .browser_download_url')
    SHA=$(printf '%s' "$A" | jq -r --arg n "$ASSET" '.assets[] | select(.name == $n) | .digest // empty' | sed 's/^sha256://')
  fi
  [ -n "$URL" ] || fail download "Im Release $NEW fehlt das Server-Paket." "Release $NEW lacks the server package."
  case "$SHA" in ????????????????????????????????????????????????????????????????) ;; *) fail checksum "Im Release $NEW fehlt die Prüfsumme – Abbruch, nichts installiert." "Release $NEW lacks the checksum – aborted, nothing installed." ;; esac
  URL_OK=0
  case "$URL" in "$PKG_BASE"*) URL_OK=1 ;; esac
  if [ -n "$PKG_OLD" ]; then case "$URL" in "$PKG_OLD"*) URL_OK=1 ;; esac; fi
  [ "$URL_OK" = 1 ] || fail url "Paket-Adresse nicht erlaubt: $URL" "Package address not allowed: $URL"
  # ist $1 neuer als $2? wie sort -V, aber Vorabstand < Freigabe (1.0.0-rc.1 < 1.0.0; sort -V sortiert das umgekehrt)
  ver_newer() {
    local a=${1%%-*} b=${2%%-*}
    if [ "$a" != "$b" ]; then [ "$(printf '%s\n%s\n' "$a" "$b" | sort -V | tail -1)" = "$a" ]; return; fi
    [ "$1" = "$2" ] && return 1
    case "$1" in *-*) ;; *) return 0 ;; esac
    case "$2" in *-*) ;; *) return 1 ;; esac
    [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | tail -1)" = "$1" ]
  }
  # nur nach oben: gleich oder neuer installiert -> nichts tun (--force installiert trotzdem)
  if [ "$FIRST" = 0 ] && [ "$FORCE" = 0 ] && [ -n "$NOW" ] && ! ver_newer "$NEW" "$NOW"; then
    state current none
    say "Unforget $NOW ist installiert, neuestes Release ist $NEW – nichts zu tun (erzwingen: unforget-update --force)." "Unforget $NOW is installed, latest release is $NEW – nothing to do (force: unforget-update --force)."
    exit 0
  fi
  say "Lade Unforget $NEW …" "Downloading Unforget $NEW …"
  QUIET_STATE=0
  state running download
  if [ -t 2 ] && [ "$UI" = 0 ]; then P=--progress-bar; else P=-sS; fi
  curl -fL --retry 3 $P -o "$W/$ASSET" "$URL" || fail download "Herunterladen fehlgeschlagen." "Download failed."
  FILE="$W/$ASSET"
fi
[ -n "$SHA" ] || fail checksum "--sha256 fehlt" "--sha256 missing"
QUIET_STATE=0
state running verify
echo "$SHA  $FILE" | sha256sum -c --quiet - >/dev/null 2>&1 || fail checksum "Prüfsumme stimmt nicht – Abbruch, nichts installiert." "Checksum does not match – aborted, nothing installed."
say "Prüfsumme ok." "Checksum ok."
mkdir -p "$W/x"
tar xzf "$FILE" -C "$W/x" || fail package "Paket lässt sich nicht entpacken – nichts installiert." "Package cannot be unpacked – nothing installed."
PK=$(find "$W/x" -mindepth 1 -maxdepth 1 -type d -name 'unforget-server-*' | head -1)
[ -n "$PK" ] && [ -f "$PK/install.sh" ] && [ -f "$PK/unforget-server" ] || fail package "Paket unvollständig – nichts installiert." "Package incomplete – nothing installed."
[ -n "$NEW" ] || NEW=$(cat "$PK/VERSION" 2>/dev/null || true)

# ---------------------------------------------------------------- Antwortet der Dienst?
# healthz (ab 0.4.3) meldet die Version; ältere Versionen: Anmeldeseite erreichbar. Zweimal im Abstand von 5 s,
# damit ein Dienst, der gleich wieder abstürzt, nicht als gesund gilt.
alive() { # alive <erwartete Version oder leer>
  systemctl is-active --quiet unforget || return 1
  v=$(curl -fsS --max-time 5 "http://127.0.0.1:$PORT/healthz" 2>/dev/null || true)
  if [ -n "$1" ]; then [ "$v" = "$1" ]; return; fi
  [ -n "$v" ] || curl -fsS --max-time 5 -o /dev/null "http://127.0.0.1:$PORT/login" 2>/dev/null
}
healthy() { # healthy <Version oder leer> <Sekunden>
  t=0
  while [ "$t" -lt "$2" ]; do
    if alive "$1"; then
      sleep 5
      alive "$1" && return 0
    fi
    sleep 3; t=$((t + 3))
  done
  return 1
}

# ---------------------------------------------------------------- Vorige Version aufbewahren
UPDATE=0
[ "$FIRST" = 0 ] && [ -x /opt/unforget/unforget-server ] && UPDATE=1
if [ "$UPDATE" = 1 ]; then
  # Platz: vorige Version + Datenbank + entpacktes Paket
  NEED=$(du -sk /opt/unforget "$DATA"/unforget.db* 2>/dev/null | awk '{s+=$1} END {print s+0}')
  FREE=$(df -Pk /opt | awk 'NR==2 {print $4}')
  [ "$FREE" -gt $((NEED + 200000)) ] || fail space "Zu wenig Platz für die Sicherung der vorigen Version (frei: $((FREE / 1024)) MB)." "Not enough space to keep the previous version (free: $((FREE / 1024)) MB)."
  state running backup
  say "Vorige Version $NOW aufbewahren …" "Keeping the previous version $NOW …"
  systemctl stop unforget
  rm -rf "$PREV" "$SD/prev"
  cp -a /opt/unforget "$PREV"
  mkdir -p "$SD/prev/units" "$SD/prev/db"
  chmod 0700 "$SD/prev"
  for f in /etc/systemd/system/unforget*; do [ -f "$f" ] && cp -a "$f" "$SD/prev/units/"; done
  [ -f /usr/local/bin/unforget-update ] && cp -a /usr/local/bin/unforget-update "$SD/prev/unforget-update"
  # Datenbank (Dienst steht): falls die vorige Version mit der neuen nicht startet
  for f in "$DATA"/unforget.db "$DATA"/unforget.db-wal "$DATA"/unforget.db-shm; do [ -f "$f" ] && cp -a "$f" "$SD/prev/db/"; done
fi

# Zurücktauschen: Programm, Dienst-Dateien und Updater wie vorher; startet die vorige Version mit der Datenbank
# nicht, auch die Datenbank von vorher
rollback() { # rollback <Grund>
  state running rollback
  log "Update auf $NEW fehlgeschlagen ($1) – zurück auf $NOW"
  journalctl -u unforget --since "@$T0" --no-pager -n 40 2>/dev/null | logger -t unforget-update 2>/dev/null || true
  say "Unforget $NEW läuft nicht ($1) – zurück auf $NOW …" "Unforget $NEW is not running ($1) – going back to $NOW …"
  systemctl stop unforget 2>/dev/null || true
  rm -rf /opt/unforget
  cp -a "$PREV" /opt/unforget
  for f in /etc/systemd/system/unforget*; do
    [ -f "$f" ] || continue
    b=$(basename "$f")
    if [ ! -f "$SD/prev/units/$b" ]; then
      systemctl disable --now "$b" >/dev/null 2>&1 || true
      rm -f "$f"
    fi
  done
  cp -a "$SD/prev/units/." /etc/systemd/system/
  if [ -f "$SD/prev/unforget-update" ]; then cp -a "$SD/prev/unforget-update" /usr/local/bin/unforget-update; fi
  systemctl daemon-reload
  systemctl start unforget || true
  if ! healthy "" 60; then
    log "vorige Version startet mit der Datenbank nicht – Datenbank von vor dem Update zurück"
    systemctl stop unforget 2>/dev/null || true
    rm -f "$DATA"/unforget.db-wal "$DATA"/unforget.db-shm
    cp -a "$SD/prev/db/." "$DATA/"
    systemctl start unforget || true
    healthy "" 60 || { state failed rollback; say "Zurücktauschen fehlgeschlagen – journalctl -t unforget-update" "Rollback failed – journalctl -t unforget-update" >&2; exit 1; }
  fi
  state rolledback "$1"
  say "Zurück auf Unforget $NOW – es läuft wie vorher. Grund: journalctl -t unforget-update" "Back on Unforget $NOW – it runs as before. Reason: journalctl -t unforget-update" >&2
  exit 1
}

# ---------------------------------------------------------------- Austauschen
T0=$(date +%s)
state running install
log "Update $NOW -> $NEW"
cd "$PK"
export UF_QUIET=1
if [ "$FIRST" = 1 ]; then
  # ab 0.4.1: Samba-Helfer einrichten, Samba aus (Schalter in der Oberflaeche); 0.4.0 kennt nur --nas (Samba an)
  if grep -q -- '--nas-off' install.sh; then sh install.sh --nas-off; else sh install.sh --nas; fi
elif [ "$UPDATE" = 1 ]; then
  sh install.sh || rollback install
else
  sh install.sh
fi
cp VERSION /opt/unforget/VERSION 2>/dev/null || true
cd /
if [ "$UPDATE" = 1 ]; then
  state running check
  healthy "$NEW" "$WAIT" || rollback health
  rm -rf "$SD/prev/db"
fi
state ok done
log "Unforget $NEW läuft"
IP=$(hostname -I 2>/dev/null | awk '{print $1}')
echo
say "Fertig: Unforget $NEW läuft." "Done: Unforget $NEW is running."
say "  Browser:   http://${IP:-<adresse>}:$PORT" "  Browser:   http://${IP:-<address>}:$PORT"
[ "$UPDATE" = 1 ] && say "  Vorige Version $NOW liegt in $PREV." "  Previous version $NOW is kept in $PREV."
exit 0
