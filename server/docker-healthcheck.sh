#!/bin/sh
# Healthcheck im Docker-Container (1.1.0, A9 K6): gesund nur, wenn DIESER Container antwortet. Im host-Netz kann auf dem
# Port auch ein anderer Server laufen (z. B. der alte Container, waehrend der neue wartet) – deshalb muss die
# Instanz-Kennung aus /healthz zu der passen, die der Entrypoint beim Start dieses Containers angelegt hat.
ID="$(cat /tmp/unforget.instanz 2>/dev/null)" || exit 1
[ -n "$ID" ] || exit 1
PORT="${UNFORGET_LISTEN:-0.0.0.0:8080}"
PORT="${PORT##*:}"
curl -fsS -o /dev/null -D - --max-time 4 "http://127.0.0.1:$PORT/healthz" | tr -d '\r' | grep -qix "x-unforget-instanz: $ID"
