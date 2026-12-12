# syntax=docker/dockerfile:1
# Unforget Server-Edition als Docker-Image (linux/amd64 und linux/arm64). Fertig gebaut: ghcr.io/skafuu/unforget
# (GitHub Actions beim Release, .github/workflows/docker.yml). Selbst bauen im Wurzelordner des Repos:
#   docker build -f server/Dockerfile -t ghcr.io/skafuu/unforget:latest .
# Start siehe server/docker-compose.yml und docs/server-installation.md.

# Programm
FROM rust:1-bookworm AS build
ARG TARGETARCH
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/src-tauri/target,id=uf-target-${TARGETARCH},sharing=locked \
    case "${TARGETARCH:-amd64}" in amd64) A=x64 ;; arm64) A=arm64 ;; *) echo "nicht unterstuetzt: $TARGETARCH" >&2; exit 1 ;; esac \
 && PDFIUM_ARCH=$A sh tools/pdfium/fetch-linux.sh /out/pdfium \
 && ORT_ARCH=$A sh tools/onnxruntime/fetch-linux.sh /out/onnxruntime \
 && cd src-tauri && cargo build --release --locked -p uf-server \
 && cp target/release/unforget-server /out/

# Modelle: Texterkennung (ocr) und Inhaltssuche (clip) aus den Zusatzpaketen, geprueft per SHA-256 (packs.json).
# Eigene Stufe, damit sich die ~300 MB nur aendern, wenn sich die Pakete aendern (Updates laden sie nicht neu).
FROM rust:1-bookworm AS models
ARG PACKS_BASE=
WORKDIR /src
COPY tools/packs-fetch.sh tools/
COPY src-tauri/crates/uf-core/src/packs.json src-tauri/crates/uf-core/src/
COPY src-tauri/models/yunet.onnx src-tauri/models/sface.onnx /out/models/
RUN PACKS_BASE="$PACKS_BASE" sh tools/packs-fetch.sh /out/models ocr clip

FROM debian:bookworm-slim
# ffmpeg: Standbilder aus Videos; libheif-examples: HEIC/AVIF; tzdata: Ortszeit (Aufnahmezeit von Videos);
# curl: Healthcheck; tini: init als PID 1 (gibt SIGTERM/Strg+C an den Server weiter, raeumt Kindprozesse ab)
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl ffmpeg libheif-examples tini tzdata \
 && rm -rf /var/lib/apt/lists/* \
 && mkdir -p /var/lib/unforget /fotos
COPY --from=models /out/models/ /opt/unforget/models/
COPY --from=build /out/pdfium/libpdfium.so /opt/unforget/pdfium/libpdfium.so
COPY --from=build /out/onnxruntime/ /opt/unforget/onnxruntime/
COPY licenses /opt/unforget/licenses
COPY LICENSE NOTICE /opt/unforget/
COPY ui /opt/unforget/ui
COPY --from=build /out/unforget-server /opt/unforget/unforget-server
COPY --chmod=755 server/docker-entrypoint.sh server/docker-healthcheck.sh /opt/unforget/
# Daten (Datenbank, Vorschaubilder, Konto); Fotos werden unter /fotos eingehaengt
VOLUME ["/var/lib/unforget"]
# Browser-Oberflaeche und Abgleich mit den Handys
EXPOSE 8080 47833
ENV TZ=Europe/Vienna PUID=1000 PGID=1000 UNFORGET_LISTEN=0.0.0.0:8080
# /healthz antwortet nur von diesem Rechner selbst (Loopback); gesund nur, wenn die Antwort von DIESEM Container kommt
HEALTHCHECK --interval=1m --timeout=5s --start-period=1m --retries=3 CMD ["/opt/unforget/docker-healthcheck.sh"]
# tini als PID 1 – auch ohne compose (docker run): stop/restart/Strg+C beenden den Server sofort und sauber
ENTRYPOINT ["/usr/bin/tini", "--", "/opt/unforget/docker-entrypoint.sh"]
