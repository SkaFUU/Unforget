#!/bin/sh
# Start im Docker-Container: als root gestartet, wechselt auf PUID/PGID (Standard 1000:1000) – derselbe Benutzer muss
# die Foto-Ordner lesen (und zum Aufraeumen/Loeschen schreiben) koennen. Der Datenordner gehoert danach diesem Benutzer.
set -eu
D=/var/lib/unforget
LISTEN="${UNFORGET_LISTEN:-0.0.0.0:8080}"
BIN=/opt/unforget/unforget-server
PORT="${LISTEN##*:}"
# 1.1.0 (A9 M1): Port belegt (meist: alter Container mit demselben Datenordner laeuft noch) – nicht starten, sondern
# warten und das klar sagen, statt in einer schnellen Neustart-Schleife zu haengen. Nichts am Datenordner anfassen.
# 1.1.0 (A9 K6): Instanz-Kennung fuer den Healthcheck erst NACH dem Warten anlegen – solange gewartet wird (oder ein
# fremder Server auf dem Port antwortet), ist der Container nicht „healthy“. Alte Datei (Neustart) zuerst weg.
INST=/tmp/unforget.instanz
rm -f "$INST"
n=0
while curl -s -o /dev/null --max-time 2 "http://127.0.0.1:$PORT/"; do
  if [ $((n % 10)) = 0 ]; then
    echo "Port $PORT ist schon belegt – laeuft noch ein anderer Unforget-Server (z. B. der alte Container)? Diesen zuerst beenden (im alten Ordner: docker compose down). Neuer Versuch alle 30 s." >&2
  fi
  n=$((n + 1))
  sleep 30
done
# 1.1.0 (A9 K1): leerer Foto-Ordner – meist stimmt FOTOS in .env nicht
if [ -d /fotos ] && [ -z "$(ls -A /fotos 2>/dev/null)" ]; then
  echo "Hinweis: /fotos ist leer – stimmt FOTOS in .env (Ordner mit den Fotos auf diesem Rechner)?" >&2
fi
UNFORGET_INSTANZ="$(cat /proc/sys/kernel/random/uuid)"
export UNFORGET_INSTANZ
printf '%s\n' "$UNFORGET_INSTANZ" > "$INST"
chmod 644 "$INST"
if [ "$(id -u)" != 0 ]; then
  # mit --user gestartet: so lassen
  exec "$BIN" --data "$D" --listen "$LISTEN" "$@"
fi
U="${PUID:-1000}"
G="${PGID:-1000}"
case "$U$G" in *[!0-9]*) echo "PUID/PGID muessen Zahlen sein" >&2; exit 1 ;; esac
if [ "$U" = 0 ]; then echo "Hinweis: PUID=0 – Unforget laeuft als root (nicht empfohlen)" >&2; fi
mkdir -p "$D"
# nur wenn der Ordner jemand anderem gehoert (z. B. PUID geaendert): einmal alles uebergeben
if [ "$(stat -c %u:%g "$D")" != "$U:$G" ]; then
  echo "Datenordner gehoert jetzt $U:$G"
  chown -R "$U:$G" "$D"
fi
export HOME="$D"
exec setpriv --reuid="$U" --regid="$G" --clear-groups "$BIN" --data "$D" --listen "$LISTEN" "$@"
