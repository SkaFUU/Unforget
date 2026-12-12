#!/bin/sh
# Synthetisches Testvideo fuer die bewegten Fotos (motion.mjs): bewegtes ffmpeg-Testbild mit Ton, 2 s, 640x426.
# Laeuft auf Linux mit ffmpeg; Ergebnis liegt im Repo (tools/test-formats/motion-clip.mp4 und .mov):
#   sh tools/test-formats/motion-clip.sh <Zielordner>
set -eu
out="${1:-.}"
src="-f lavfi -i testsrc2=size=640x426:rate=30:duration=2 -f lavfi -i sine=frequency=440:sample_rate=44100:duration=2"
enc="-c:v libx264 -preset veryslow -crf 34 -pix_fmt yuv420p -profile:v baseline -c:a aac -b:a 32k -shortest"
# MP4 wie im bewegten Foto (Android)
ffmpeg -y -hide_banner -loglevel error $src $enc -movflags +faststart -metadata creation_time=2010-05-03T12:03:53Z "$out/motion-clip.mp4"
# MOV wie beim Live Photo (Apple: Datum mit Zeitzone und Ort in der Schluessel-Liste)
ffmpeg -y -hide_banner -loglevel error $src $enc -movflags +faststart+use_metadata_tags \
  -metadata "com.apple.quicktime.creationdate=2010-05-03T14:03:53+0200" \
  -metadata "com.apple.quicktime.location.ISO6709=+48.2085+016.3731+171.000/" \
  -metadata "com.apple.quicktime.content.identifier=UNFORGET-TEST-LIVE-0001" \
  -f mov "$out/motion-clip.mov"
ls -l "$out"/motion-clip.*
