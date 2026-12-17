#!/usr/bin/env bash
# Unforget Server als Proxmox-Container (LXC) anlegen – in der Proxmox-Shell als root:
#   bash -c "$(curl -fsSL https://raw.githubusercontent.com/SkaFUU/Unforget/main/proxmox/unforget.sh)"
# Erst ansehen, dann ausfuehren:
#   curl -fsSLO https://raw.githubusercontent.com/SkaFUU/Unforget/main/proxmox/unforget.sh
#   less unforget.sh && bash unforget.sh
# Weitere Aufrufe:
#   bash unforget.sh update <CT-Nummer>   neueste Version in einen bestehenden Unforget-Container (Daten bleiben);
#                                         im Container geht dasselbe mit: unforget-update
#   bash unforget.sh --dry-run            nur zeigen, was angelegt wuerde
#   --lang de | --lang en                 Sprache der Ausgabe (sonst nach der Locale des Hosts: de* = Deutsch,
#                                         sonst Englisch; auch UF_LANG=de|en)
# Ohne Rueckfragen (Vorgaben per Umgebung): UF_YES=1 und UF_CTID, UF_HOSTNAME, UF_ROOT_STORAGE, UF_DISK, UF_CORES,
#   UF_RAM, UF_UNPRIV, UF_BRIDGE, UF_IP (dhcp oder 192.168.1.20/24), UF_GW, UF_ONBOOT, UF_DATA (1/0), UF_DATA_SIZE,
#   UF_DATA_STORAGE, UF_DATA_BACKUP (1/0). Paket aus Datei statt GitHub: UF_PKG=<pfad> UF_PKG_SHA256=<summe>.
#
# Was das Script tut: Debian-12-Container anlegen (unprivilegiert), Unforget aus dem neuesten Release installieren
# (SHA-256 geprueft), Samba-Helfer einrichten (Samba bleibt AUS – einschalten in Unforget: Verwalten -> Freigaben),
# optional ein Datenlaufwerk unter /srv/nas einhaengen und dem Dienst unforget uebergeben.
# Was es NICHT tut: bestehende Container/VMs, Speicher, Netz, Firewall oder Sicherungs-Jobs aendern.
# ACHTUNG: Wer den Container loescht, loescht auch das Datenlaufwerk – außer es wird vorher abgehaengt
# (Container -> Ressourcen -> Einhaengepunkt -> Abhaengen).
set -Eeuo pipefail

REPO="SkaFUU/Unforget"
APP="Unforget"

# ---------------------------------------------------------------- Ausgabe, Sprache
# Durchgehend EINE Sprache (0.4.2): --lang de|en bzw. UF_LANG=de|en, sonst Deutsch bei deutscher Locale des Hosts,
# sonst Englisch. Die Installation im Container bekommt dieselbe Sprache (UF_LANG) und redet nicht dazwischen.
ARGS=()
while (($#)); do
  case "$1" in
    --lang) UF_LANG="${2:-}"; shift 2 || shift ;;
    --lang=*) UF_LANG="${1#*=}"; shift ;;
    *) ARGS+=("$1"); shift ;;
  esac
done
set -- "${ARGS[@]+"${ARGS[@]}"}"
case "${UF_LANG:-}" in
  de) DE=1 ;;
  en) DE=0 ;;
  *) if [[ "${LC_ALL:-}${LANG:-}" == de* ]]; then DE=1; else DE=0; fi ;;
esac
UFL=$([[ $DE == 1 ]] && echo de || echo en)
# Sprache ist gemerkt; fuer alle Befehle eine Locale, die es immer gibt (sonst Perl-Warnungen von pct/pveam)
export LC_ALL=C.UTF-8 LANG=C.UTF-8
t() { if [[ $DE == 1 ]]; then printf '%s' "$1"; else printf '%s' "$2"; fi; }
if [[ -t 1 ]]; then B=$'\e[1m'; G=$'\e[32m'; Y=$'\e[33m'; R=$'\e[31m'; N=$'\e[0m'; else B=""; G=""; Y=""; R=""; N=""; fi
info() { printf ' %s…%s %s\n' "$Y" "$N" "$*"; }
ok() { printf ' %s✓%s %s\n' "$G" "$N" "$*"; }
warn() { printf ' %s!%s %s\n' "$Y" "$N" "$*"; }
die() { printf '\n %s✗ %s%s\n\n' "$R" "$*" "$N" >&2; exit 1; }

# ---------------------------------------------------------------- Aufraeumen bei Abbruch (nur selbst Angelegtes)
CREATED=""
TMPD=$(mktemp -d)
cleanup() {
  local rc=$?
  rm -rf "$TMPD"
  if [[ $rc != 0 && -n "$CREATED" ]]; then
    warn "$(t "Abbruch – entferne den eben angelegten Container $CREATED …" "Aborted – removing the container $CREATED that was just created …")"
    pct stop "$CREATED" >/dev/null 2>&1 || true
    pct destroy "$CREATED" >/dev/null 2>&1 && ok "$(t "Container $CREATED entfernt." "Container $CREATED removed.")" || warn "$(t "Bitte von Hand prüfen: pct destroy $CREATED" "Please check by hand: pct destroy $CREATED")"
  fi
}
trap cleanup EXIT
trap 'die "$(t "Fehler in Zeile $LINENO (Befehl: $BASH_COMMAND)" "Error in line $LINENO (command: $BASH_COMMAND)")"' ERR

# ---------------------------------------------------------------- Updater fuer den Container (wird hineinkopiert)
write_updater() {
  cat >"$1" <<'UPD'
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
UPD
}

# ---------------------------------------------------------------- Pruefungen
check_host() {
  [[ $EUID -eq 0 ]] || die "$(t "Bitte als root in der Proxmox-Shell ausführen." "Please run as root in the Proxmox shell.")"
  command -v pveversion >/dev/null 2>&1 || die "$(t "Kein Proxmox VE gefunden (pveversion fehlt)." "No Proxmox VE found (pveversion missing).")"
  local v; v=$(pveversion | sed -n 's#^pve-manager/\([0-9]*\)\..*#\1#p')
  [[ "$v" == 8 || "$v" == 9 ]] || die "$(t "Proxmox VE 8 oder 9 nötig (gefunden: $(pveversion))." "Proxmox VE 8 or 9 required (found: $(pveversion)).")"
  [[ "$(dpkg --print-architecture)" == amd64 ]] || die "$(t "Nur für x64 (amd64)." "x64 (amd64) only.")"
  command -v whiptail >/dev/null 2>&1 || [[ "${UF_YES:-}" == 1 ]] || die "$(t "whiptail fehlt (apt install whiptail)." "whiptail missing (apt install whiptail).")"
}

id_free() { pvesh get /cluster/nextid --vmid "$1" >/dev/null 2>&1; }
valid_cidr() { [[ "$1" =~ ^([0-9]{1,3})\.([0-9]{1,3})\.([0-9]{1,3})\.([0-9]{1,3})/([0-9]{1,2})$ ]] && (( BASH_REMATCH[1] <= 255 && BASH_REMATCH[2] <= 255 && BASH_REMATCH[3] <= 255 && BASH_REMATCH[4] <= 255 && BASH_REMATCH[5] >= 8 && BASH_REMATCH[5] <= 30 )); }
valid_ip() { valid_cidr "$1/24"; }
num() { [[ "$1" =~ ^[0-9]+$ ]] && (( $1 >= $2 && $1 <= $3 )); }
valid_host() { [[ "$1" =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]]; }

# Speicher mit Container-Inhalt: "name frei_GB"
storages() { pvesm status -content rootdir 2>/dev/null | awk 'NR>1 && $3=="active" {printf "%s %d\n", $1, $6/1048576}'; }
storage_ok() { storages | awk '{print $1}' | grep -qx "$1"; }
default_root_storage() {
  local s
  for s in local-zfs local-lvm; do storage_ok "$s" && { echo "$s"; return; }; done
  storages | head -1 | awk '{print $1}'
}
default_data_storage() { storages | sort -k2 -n -r | head -1 | awk '{print $1}'; }

# ---------------------------------------------------------------- Dialoge
WT_T="$APP – Proxmox"
ask_input() { whiptail --title "$WT_T" --inputbox "$1" 12 72 "$2" 3>&1 1>&2 2>&3 || die "$(t "Abgebrochen." "Cancelled.")"; }
ask_yesno() { # $1 Text, $2 Vorgabe yes|no
  local d=(); [[ "$2" == no ]] && d=(--defaultno)
  whiptail --title "$WT_T" "${d[@]}" --yesno "$1" 14 72 3>&1 1>&2 2>&3
}
ask_storage() { # $1 Text, $2 Vorgabe
  local items=() n f
  while read -r n f; do items+=("$n" "$(t "frei" "free") ${f} GB" "$([[ $n == "$2" ]] && echo ON || echo OFF)"); done < <(storages)
  whiptail --title "$WT_T" --radiolist "$1" 16 72 6 "${items[@]}" 3>&1 1>&2 2>&3 || die "$(t "Abgebrochen." "Cancelled.")"
}

defaults() {
  CTID="${UF_CTID:-$(pvesh get /cluster/nextid)}"
  HN="${UF_HOSTNAME:-unforget}"
  ROOT_ST="${UF_ROOT_STORAGE:-$(default_root_storage)}"
  DISK="${UF_DISK:-16}"
  CORES="${UF_CORES:-4}"
  RAM="${UF_RAM:-6144}"
  UNPRIV="${UF_UNPRIV:-1}"
  BRIDGE="${UF_BRIDGE:-vmbr0}"
  IP="${UF_IP:-dhcp}"
  GW="${UF_GW:-}"
  ONBOOT="${UF_ONBOOT:-1}"
  DATA="${UF_DATA:-1}"
  DATA_SIZE="${UF_DATA_SIZE:-100}"
  DATA_ST="${UF_DATA_STORAGE:-$(default_data_storage)}"
  DATA_BACKUP="${UF_DATA_BACKUP:-0}"
}

advanced() {
  local x
  while :; do
    x=$(ask_input "$(t "Container-Nummer (CT-ID):" "Container number (CT ID):")" "$CTID")
    if ! num "$x" 100 999999999; then whiptail --msgbox "$(t "Bitte eine Zahl ab 100." "Please enter a number from 100.")" 8 60; continue; fi
    if ! id_free "$x"; then whiptail --msgbox "$(t "Nummer $x ist schon belegt." "Number $x is already in use.")" 8 60; continue; fi
    CTID=$x; break
  done
  while :; do
    x=$(ask_input "$(t "Hostname (Name im Netz):" "Hostname (name on the network):")" "$HN")
    valid_host "$x" && { HN=$x; break; }
    whiptail --msgbox "$(t "Nur Kleinbuchstaben, Ziffern und -." "Lowercase letters, digits and - only.")" 8 60
  done
  ROOT_ST=$(ask_storage "$(t "Speicher für das System des Containers:" "Storage for the container's system:")" "$ROOT_ST")
  while :; do x=$(ask_input "$(t "Systemgröße in GB (Programm, Datenbank, Vorschaubilder – etwa 2 GB je 100.000 Fotos):" "System size in GB (program, database, thumbnails – about 2 GB per 100,000 photos):")" "$DISK"); num "$x" 8 4096 && { DISK=$x; break; }; done
  while :; do x=$(ask_input "$(t "CPU-Kerne (Gesichts- und Texterkennung profitieren von 4 oder mehr):" "CPU cores (face and text recognition benefit from 4 or more):")" "$CORES"); num "$x" 1 128 && { CORES=$x; break; }; done
  while :; do x=$(ask_input "$(t "Arbeitsspeicher in MB (mindestens 4096, empfohlen 6144–8192):" "Memory in MB (at least 4096, recommended 6144–8192):")" "$RAM"); num "$x" 2048 1048576 && { RAM=$x; break; }; done
  if ask_yesno "$(t "Unprivilegierter Container? (empfohlen: Ja)" "Unprivileged container? (recommended: Yes)")" yes; then UNPRIV=1; else UNPRIV=0; fi
  x=$(ask_input "$(t "Netzwerk-Brücke:" "Network bridge:")" "$BRIDGE"); BRIDGE=$x
  if whiptail --title "$WT_T" --yes-button "DHCP" --no-button "$(t "Feste IP" "Static IP")" --yesno "$(t "IP-Adresse per DHCP (fest machen am besten per Reservierung im Router) oder fest eintragen?" "IP address via DHCP (best made permanent by a reservation in your router) or static?")" 10 72; then
    IP=dhcp; GW=""
  else
    while :; do
      x=$(ask_input "$(t "Feste IP mit Netzmaske, z. B. 192.168.1.20/24:" "Static IP with netmask, e.g. 192.168.1.20/24:")" "$([[ $IP == dhcp ]] && echo "" || echo "$IP")")
      valid_cidr "$x" || { whiptail --msgbox "$(t "Ungültig. Beispiel: 192.168.1.20/24" "Invalid. Example: 192.168.1.20/24")" 8 60; continue; }
      IP=$x; break
    done
    while :; do
      x=$(ask_input "$(t "Gateway (Router), z. B. 192.168.1.1:" "Gateway (router), e.g. 192.168.1.1:")" "$GW")
      valid_ip "$x" && { GW=$x; break; }
      whiptail --msgbox "$(t "Ungültig. Beispiel: 192.168.1.1" "Invalid. Example: 192.168.1.1")" 8 60
    done
  fi
  if ask_yesno "$(t "Beim Start von Proxmox mitstarten?" "Start together with Proxmox?")" yes; then ONBOOT=1; else ONBOOT=0; fi
  if ask_yesno "$(t "Datenlaufwerk für Fotos und Freigaben anlegen? Es wird unter /srv/nas eingehängt und lässt sich später im Proxmox-GUI vergrößern.\n\nACHTUNG: Wer den Container löscht, löscht auch dieses Laufwerk – außer es wird vorher abgehängt." "Create a data drive for photos and shares? It is mounted at /srv/nas and can be enlarged later in the Proxmox GUI.\n\nNOTE: deleting the container also deletes this drive – unless it is detached first.")" yes; then
    DATA=1
    DATA_ST=$(ask_storage "$(t "Speicher für das Datenlaufwerk:" "Storage for the data drive:")" "$DATA_ST")
    while :; do x=$(ask_input "$(t "Größe des Datenlaufwerks in GB:" "Size of the data drive in GB:")" "$DATA_SIZE"); num "$x" 1 1000000 && { DATA_SIZE=$x; break; }; done
    if ask_yesno "$(t "Datenlaufwerk in die Proxmox-Sicherung (vzdump) aufnehmen?\n\nVorgabe Nein: Fotosammlungen sind groß; sichere sie lieber getrennt (z. B. ZFS-Snapshots, zweite Platte). Mit Ja wird das Laufwerk bei jeder Container-Sicherung ganz mitgesichert." "Include the data drive in Proxmox backups (vzdump)?\n\nDefault No: photo collections are large; better back them up separately (e.g. ZFS snapshots, a second disk). With Yes the whole drive is backed up with every container backup.")" no; then DATA_BACKUP=1; else DATA_BACKUP=0; fi
  else
    DATA=0
  fi
}

summary() {
  local ipt="$IP"; [[ $IP != dhcp ]] && ipt="$IP, Gateway $GW"
  local dt; if [[ $DATA == 1 ]]; then dt="${DATA_SIZE} GB $(t "auf" "on") $DATA_ST → /srv/nas ($(t "Sicherung" "backup"): $([[ $DATA_BACKUP == 1 ]] && t "ja" "yes" || t "nein" "no"))"; else dt="$(t "keins" "none")"; fi
  # Beschriftung links bündig auf eine Breite (beide Sprachen)
  local row; row() { printf '%-15s %s\n' "$1:" "$2"; }
  row "CT-ID" "$CTID"
  row "Hostname" "$HN"
  row "$(t "System" "System")" "${DISK} GB $(t "auf" "on") $ROOT_ST, Debian 12, $([[ $UNPRIV == 1 ]] && t "unprivilegiert" "unprivileged" || t "privilegiert" "privileged")"
  row "$(t "Kerne/RAM" "Cores/RAM")" "$CORES / $RAM MB"
  row "$(t "Netz" "Network")" "$BRIDGE, $ipt"
  row "$(t "Autostart" "Autostart")" "$([[ $ONBOOT == 1 ]] && t "ja" "yes" || t "nein" "no")"
  row "$(t "Datenlaufwerk" "Data drive")" "$dt"
  row "Samba" "$(t "aus (einschalten in Unforget: Verwalten → Freigaben)" "off (switch on in Unforget: Manage → Shares)")"
}

validate() {
  id_free "$CTID" || die "$(t "CT-Nummer $CTID ist schon belegt – Abbruch, nichts geändert." "CT number $CTID is already in use – aborted, nothing changed.")"
  valid_host "$HN" || die "$(t "Hostname ungültig: $HN" "Invalid hostname: $HN")"
  storage_ok "$ROOT_ST" || die "$(t "Speicher $ROOT_ST gibt es nicht oder er nimmt keine Container." "Storage $ROOT_ST does not exist or does not hold containers.")"
  num "$DISK" 8 4096 && num "$CORES" 1 128 && num "$RAM" 2048 1048576 || die "$(t "Größe, Kerne oder RAM ungültig." "Invalid size, cores or memory.")"
  ip link show "$BRIDGE" >/dev/null 2>&1 || die "$(t "Netzwerk-Brücke $BRIDGE gibt es nicht." "Network bridge $BRIDGE does not exist.")"
  if [[ $IP != dhcp ]]; then
    valid_cidr "$IP" || die "$(t "IP ungültig: $IP (Beispiel 192.168.1.20/24)" "Invalid IP: $IP (example 192.168.1.20/24)")"
    [[ -n "$GW" ]] || die "$(t "Bei fester IP fehlt das Gateway (UF_GW bzw. Dialog „Gateway“)." "With a static IP the gateway is missing (UF_GW or the “Gateway” dialog).")"
    valid_ip "$GW" || die "$(t "Gateway ungültig: $GW" "Invalid gateway: $GW")"
    if ping -c1 -W1 "${IP%/*}" >/dev/null 2>&1; then die "$(t "Die Adresse ${IP%/*} antwortet schon – sie ist belegt." "The address ${IP%/*} already responds – it is in use.")"; fi
  fi
  if [[ $DATA == 1 ]]; then
    storage_ok "$DATA_ST" || die "$(t "Speicher $DATA_ST gibt es nicht oder er nimmt keine Container." "Storage $DATA_ST does not exist or does not hold containers.")"
    num "$DATA_SIZE" 1 1000000 || die "$(t "Größe des Datenlaufwerks ungültig." "Invalid data drive size.")"
    local free; free=$(storages | awk -v s="$DATA_ST" '$1==s {print $2}')
    (( DATA_SIZE <= free )) || warn "$(t "Datenlaufwerk ($DATA_SIZE GB) ist größer als der freie Platz auf $DATA_ST ($free GB) – geht bei ZFS (dünn belegt), aber behalte den Platz im Blick." "Data drive ($DATA_SIZE GB) is larger than the free space on $DATA_ST ($free GB) – works on ZFS (thin), but keep an eye on space.")"
  fi
}

# ---------------------------------------------------------------- Vorlage
template() {
  TST=$(pvesm status -content vztmpl 2>/dev/null | awk 'NR>1 && $3=="active" {print $1; exit}')
  [[ -n "$TST" ]] || die "$(t "Kein Speicher für Vorlagen (Inhalt vztmpl) gefunden." "No storage for templates (content vztmpl) found.")"
  local have; have=$(pveam list "$TST" 2>/dev/null | awk '{print $1}' | sed -n 's#.*/\(debian-12-standard_[^ ]*_amd64\.tar\.zst\)$#\1#p' | sort -V | tail -1)
  local avail=""
  if pveam update >/dev/null 2>&1; then
    avail=$(pveam available -section system 2>/dev/null | awk '{print $2}' | grep -E '^debian-12-standard_.*_amd64\.tar\.zst$' | sort -V | tail -1)
  fi
  TMPL="${avail:-$have}"
  [[ -n "$TMPL" ]] || die "$(t "Keine Debian-12-Vorlage gefunden (pveam update fehlgeschlagen?)." "No Debian 12 template found (pveam update failed?).")"
  if [[ "$TMPL" != "$have" ]] && ! pveam list "$TST" | grep -q "$TMPL"; then
    info "$(t "Lade Vorlage $TMPL …" "Downloading template $TMPL …")"
    pveam download "$TST" "$TMPL" >/dev/null
  fi
  ok "$(t "Vorlage" "Template"): $TMPL"
}

# ---------------------------------------------------------------- Im Container
cexec() { pct exec "$CTID" -- env LANG=C.UTF-8 LC_ALL=C.UTF-8 UF_LANG="$UFL" UF_QUIET=1 "$@"; }

wait_net() {
  local ip=""
  for _ in $(seq 1 60); do
    ip=$(pct exec "$CTID" -- sh -c "ip -4 -o addr show dev eth0 2>/dev/null | awk '{print \$4}' | cut -d/ -f1" 2>/dev/null || true)
    if [[ -n "$ip" ]] && pct exec "$CTID" -- sh -c 'getent hosts api.github.com >/dev/null' 2>/dev/null; then
      CTIP=$ip; return 0
    fi
    sleep 2
  done
  die "$(t "Der Container bekommt kein Netz (DHCP? Brücke $BRIDGE?)." "The container gets no network (DHCP? bridge $BRIDGE?).")"
}

install_unforget() { # $1 = --first oder leer
  write_updater "$TMPD/unforget-update"
  pct push "$CTID" "$TMPD/unforget-update" /usr/local/bin/unforget-update --perms 0755
  if [[ -n "${UF_PKG:-}" ]]; then
    [[ -f "$UF_PKG" && -n "${UF_PKG_SHA256:-}" ]] || die "UF_PKG $(t "braucht eine Datei und UF_PKG_SHA256" "needs a file and UF_PKG_SHA256")"
    info "$(t "Paket aus Datei" "Package from file"): $UF_PKG"
    pct push "$CTID" "$UF_PKG" /var/tmp/unforget-paket.tar.gz
    cexec /usr/local/bin/unforget-update $1 --file /var/tmp/unforget-paket.tar.gz --sha256 "$UF_PKG_SHA256"
    cexec rm -f /var/tmp/unforget-paket.tar.gz
  else
    cexec /usr/local/bin/unforget-update $1
  fi
}

# ---------------------------------------------------------------- Anlegen
create() {
  local dry="${1:-}"
  check_host
  defaults
  if [[ "${UF_YES:-}" != 1 ]]; then
    local mode
    mode=$(whiptail --title "$WT_T" --menu "$(t "Unforget Server als Container anlegen.\n\nStandard: sinnvolle Vorgaben, nur bestätigen.\nErweitert: alles selbst festlegen." "Create Unforget Server as a container.\n\nStandard: sensible defaults, just confirm.\nAdvanced: choose everything yourself.")" 16 72 2 \
      1 "$(t "Standard" "Standard")" 2 "$(t "Erweitert" "Advanced")" 3>&1 1>&2 2>&3) || die "$(t "Abgebrochen." "Cancelled.")"
    [[ "$mode" == 2 ]] && advanced
    whiptail --title "$WT_T" --yesno "$(summary)\n\n$(t "So anlegen?" "Create like this?")" 20 78 || die "$(t "Abgebrochen – nichts angelegt." "Cancelled – nothing created.")"
  fi
  validate
  echo; summary | sed 's/^/   /'; echo
  local net="name=eth0,bridge=$BRIDGE,ip=$IP"; [[ $IP != dhcp ]] && net="$net,gw=$GW"
  local args=(--hostname "$HN" --cores "$CORES" --memory "$RAM" --swap 512 --rootfs "$ROOT_ST:$DISK"
    --net0 "$net" --unprivileged "$UNPRIV" --features nesting=1 --onboot "$ONBOOT" --timezone host --ostype debian
    --tags unforget --description "Unforget Server – https://github.com/$REPO")
  [[ $DATA == 1 ]] && args+=(--mp0 "$DATA_ST:$DATA_SIZE,mp=/srv/nas,backup=$DATA_BACKUP")
  if [[ "$dry" == dry ]]; then
    ok "$(t "Trockenlauf – angelegt würde:" "Dry run – would create:")"
    echo "   pct create $CTID $(t "<debian-12-vorlage>" "<debian-12-template>") ${args[*]}"
    exit 0
  fi
  template
  info "$(t "Lege Container $CTID an …" "Creating container $CTID …")"
  pct create "$CTID" "$TST:vztmpl/$TMPL" "${args[@]}" >/dev/null
  CREATED=$CTID
  ok "$(t "Container $CTID angelegt." "Container $CTID created.")"
  pct start "$CTID"
  info "$(t "Warte auf Netz …" "Waiting for network …")"
  wait_net
  ok "$(t "Netz" "Network"): $CTIP"
  info "$(t "Grundpakete …" "Base packages …")"
  cexec sh -c 'apt-get update -qq >/dev/null 2>&1 && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq curl ca-certificates jq >/dev/null 2>&1' \
    || die "$(t "Grundpakete ließen sich nicht installieren (Internet im Container?)." "Base packages could not be installed (internet in the container?).")"
  # 1.2.7: Marke „Container gehört Unforget“ – nur dann passt der Samba-Helfer systemweite Einstellungen an (journald)
  cexec sh -c 'mkdir -p /etc/unforget && echo "angelegt vom Proxmox-Script" > /etc/unforget/own-ct'
  info "$(t "Installiere Unforget (neuestes Release) …" "Installing Unforget (latest release) …")"
  install_unforget --first
  if [[ $DATA == 1 ]]; then
    cexec sh -c 'chown unforget:unforget /srv/nas && chmod 2775 /srv/nas'
    cexec runuser -u unforget -- sh -c 'touch /srv/nas/.probe && rm /srv/nas/.probe' || die "$(t "Schreibtest auf /srv/nas fehlgeschlagen." "Write test on /srv/nas failed.")"
    ok "$(t "Datenlaufwerk /srv/nas gehört dem Dienst unforget (Schreibtest ok)." "Data drive /srv/nas belongs to the service unforget (write test ok).")"
  fi
  cexec systemctl is-active --quiet unforget || die "$(t "Der Dienst unforget läuft nicht (pct exec $CTID -- journalctl -u unforget)." "The unforget service is not running (pct exec $CTID -- journalctl -u unforget).")"
  CREATED=""   # fertig: bei spaeteren Fehlern nichts mehr loeschen
  # nur der Code selbst (die Zeile im Journal ist deutsch); Beschriftung in der gewählten Sprache
  local code; code=$(cexec sh -c "journalctl -u unforget --no-pager 2>/dev/null | sed -n 's/.*Einrichtungs-Code: *\([A-Za-z0-9-]*\).*/\1/p' | tail -1" || true)
  local ver; ver=$(cexec cat /opt/unforget/VERSION 2>/dev/null || true)
  local smb; smb=$(cexec systemctl is-active smbd 2>/dev/null || true)
  echo
  ok "${B}$(t "Fertig" "Done"): Unforget ${ver} $(t "läuft in Container" "runs in container") $CTID.${N}"
  echo
  echo "   $(t "Im Browser öffnen" "Open in the browser"):   ${B}http://$CTIP:8080${N}"
  [[ -n "$code" ]] && echo "   $(t "Einrichtungs-Code" "Setup code"):   ${B}$code${N}"
  echo
  echo "   $(t "Nächste Schritte" "Next steps"):"
  echo "   1. $(t "Einrichtungs-Code eingeben, Name und Passwort wählen – das erste Konto ist Verwalter." "Enter the setup code, choose a name and password – the first account is the administrator.")"
  echo "   2. $(t "Verwalten → Benutzer: ein Benutzer je Person." "Manage → Users: one user per person.")"
  if [[ $DATA == 1 ]]; then
    echo "   3. $(t "Verwalten → Freigaben: z. B. /srv/nas/public, Rechte je Benutzer." "Manage → Shares: e.g. /srv/nas/public, rights per user.")"
  else
    echo "   3. $(t "Verwalten → Freigaben: Ordner unter /srv (eigene Laufwerke vorher unter /srv einhängen)." "Manage → Shares: folders under /srv (mount your own drives under /srv first).")"
  fi
  if [[ "$smb" == active ]]; then
    echo "   4. $(t "Samba ist an (Unforget $ver kennt den Schalter noch nicht) – im Explorer: \\\\$CTIP\\<Freigabe>." "Samba is on (Unforget $ver has no switch yet) – in Explorer: \\\\$CTIP\\<share>.")"
  else
    echo "   4. $(t "Für den Windows-Explorer: Verwalten → Freigaben → „Im Windows-Netz anbieten (Samba)“ einschalten." "For Windows Explorer: Manage → Shares → switch on “Offer in the Windows network (Samba)”.")"
  fi
  echo "   $(t "Update später" "Update later"):  $(t "in Unforget: Einstellungen → Über" "in Unforget: Settings → About")   $(t "oder" "or")  pct exec $CTID -- unforget-update"
  echo
  [[ $DATA == 1 ]] && warn "$(t "Wer den Container löscht, löscht auch das Datenlaufwerk – außer es wird vorher abgehängt." "Deleting the container also deletes the data drive – unless it is detached first.")"
  [[ $DATA == 1 && $DATA_BACKUP == 0 ]] && warn "$(t "Das Datenlaufwerk ist nicht in der Proxmox-Sicherung – sichere es getrennt (z. B. ZFS-Snapshots)." "The data drive is not in Proxmox backups – back it up separately (e.g. ZFS snapshots).")"
  return 0
}

# ---------------------------------------------------------------- Update
update() {
  check_host
  CTID="${1:-}"
  num "$CTID" 100 999999999 || die "$(t "Aufruf: unforget.sh update <CT-Nummer>" "Usage: unforget.sh update <CT number>")"
  pct config "$CTID" >/dev/null 2>&1 || die "$(t "Container $CTID gibt es nicht." "Container $CTID does not exist.")"
  [[ "$(pct status "$CTID" | awk '{print $2}')" == running ]] || die "$(t "Container $CTID läuft nicht – zuerst starten (pct start $CTID)." "Container $CTID is not running – start it first (pct start $CTID).")"
  pct exec "$CTID" -- test -x /opt/unforget/unforget-server || die "$(t "In Container $CTID ist kein Unforget Server installiert." "No Unforget Server is installed in container $CTID.")"
  local before; before=$(cexec cat /opt/unforget/VERSION 2>/dev/null || echo "?")
  info "$(t "Update in Container $CTID (installiert: $before) …" "Updating container $CTID (installed: $before) …")"
  # derselbe Weg wie im Container und in der Oberfläche: unforget-update (vorige Version aufbewahren, Prüfung,
  # bei Fehlstart automatisch zurück)
  if ! install_unforget ""; then
    local now; now=$(cexec cat /opt/unforget/VERSION 2>/dev/null || echo "?")
    die "$(t "Update nicht eingespielt – Container $CTID läuft mit Unforget $now (Grund: pct exec $CTID -- journalctl -t unforget-update)." "Update not applied – container $CTID runs Unforget $now (reason: pct exec $CTID -- journalctl -t unforget-update).")"
  fi
  local after; after=$(cexec cat /opt/unforget/VERSION 2>/dev/null || echo "?")
  cexec systemctl is-active --quiet unforget || die "$(t "Der Dienst unforget läuft nach dem Update nicht (journalctl -u unforget)." "The unforget service is not running after the update (journalctl -u unforget).")"
  ok "$(t "Unforget $after läuft in Container $CTID (vorher $before). Daten und Freigaben sind geblieben." "Unforget $after runs in container $CTID (before: $before). Data and shares were kept.")"
}

case "${1:-}" in
  update) shift; update "$@" ;;
  --dry-run) create dry ;;
  "") create ;;
  -h|--help) sed -n '2,24p' "$0" 2>/dev/null || echo "https://github.com/$REPO"; exit 0 ;;
  *) die "$(t "Unbekannt: $1 (update <CT> | --dry-run)" "Unknown: $1 (update <CT> | --dry-run)")" ;;
esac
