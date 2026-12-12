# Testdateien in vielen Formaten fuer den Formattest (src-tauri/crates/uf-core/tests/formats.rs).
# Quelle: ein echtes Kamerafoto (NASA, gemeinfrei) mit Gesichtern. Jede Datei bekommt dieselben Metadaten
# (Aufnahmedatum, Kamera, GPS), damit der Test pruefen kann, ob Unforget sie in jedem Format richtig liest.
# Aufruf ueber make.ps1 (uv holt Python und Pakete in einen Temp-Ordner).
import io
import json
import os
import subprocess
import sys

import piexif
from PIL import Image
from pillow_heif import register_heif_opener

register_heif_opener()
import imageio_ffmpeg

FX = sys.argv[1]
SRC = os.path.join(FX, "src", "nasa-sts132-crew.jpg")
OUT = os.path.join(FX, "gen")
os.makedirs(OUT, exist_ok=True)

# Metadaten: Datum/Kamera aus dem Original, GPS = Stephansplatz Wien (oeffentlicher Ort)
LAT, LON = 48.208490, 16.372080
DATE = "2010:05:03 14:03:53"


def deg(v):
    d = int(v)
    m = int((v - d) * 60)
    s = round(((v - d) * 60 - m) * 60 * 10000)
    return ((d, 1), (m, 1), (s, 10000))


def exif_bytes(orient=1, with_orient=True, gps=True, quirk=False):
    ifd0 = {piexif.ImageIFD.Make: b"NIKON CORPORATION", piexif.ImageIFD.Model: b"NIKON D3", piexif.ImageIFD.DateTime: DATE.encode()}
    if with_orient:
        ifd0[piexif.ImageIFD.Orientation] = orient
    ex = {piexif.ExifIFD.DateTimeOriginal: DATE.encode(), piexif.ExifIFD.DateTimeDigitized: DATE.encode()}
    g = {}
    if gps:
        g = {
            piexif.GPSIFD.GPSLatitudeRef: b"N",
            piexif.GPSIFD.GPSLatitude: deg(LAT),
            piexif.GPSIFD.GPSLongitudeRef: b"E",
            piexif.GPSIFD.GPSLongitude: deg(LON),
        }
    b = piexif.dump({"0th": ifd0, "Exif": ex, "GPS": g, "thumbnail": None})
    if quirk:
        # Zeiger auf ein zweites IFD, das hinter dem Ende liegt – solche Fehler schreiben manche Programme;
        # ein strenger Leser verwirft dann alles, Unforget muss den Rest trotzdem lesen
        t = bytearray(b[6:])
        le = t[:2] == b"II"
        o = int.from_bytes(t[4:8], "little" if le else "big")
        n = int.from_bytes(t[o:o + 2], "little" if le else "big")
        p = o + 2 + n * 12
        t[p:p + 4] = (len(t) + 4000).to_bytes(4, "little" if le else "big")
        b = b[:6] + bytes(t)
    return b


base = Image.open(SRC)
base = base.convert("RGB")
base.thumbnail((1200, 1200), Image.LANCZOS)
W, H = base.size
files = {}


def save(name, img, **kw):
    p = os.path.join(OUT, name)
    img.save(p, **kw)
    files[name] = os.path.getsize(p)


# --- JPEG ---
save("jpeg-exif.jpg", base, quality=88, exif=exif_bytes())
# gespeichert um 90° gegen den Uhrzeigersinn gedreht, Ausrichtung 6 = so anzeigen, dass es wieder aufrecht ist
save("jpeg-orient6.jpg", base.transpose(Image.Transpose.ROTATE_90), quality=88, exif=exif_bytes(orient=6))
save("jpeg-noorient.jpg", base, quality=88, exif=exif_bytes(with_orient=False))
# quer abgelegt, ohne Drehangabe (Personen liegen) – nach dem Drehen muessen die Gesichter gefunden werden
# (andere Qualitaet als jpeg-orient6.jpg – sonst waere es nach dem Drehen genau dieselbe Datei)
save("jpeg-sideways.jpg", base.transpose(Image.Transpose.ROTATE_90), quality=86, exif=exif_bytes())
save("jpeg-exif-quirk.jpg", base, quality=88, exif=exif_bytes(quirk=True))
save("IMG_20230621_143208.jpg", base, quality=88)  # ohne EXIF: Datum aus dem Namen
save("IMG-20230621-WA0003.jpg", base, quality=80)  # WhatsApp: nur der Tag im Namen
# --- andere Bildformate (verlustfreie kleiner, sonst werden die Dateien gross) ---
small = base.copy()
small.thumbnail((480, 480), Image.LANCZOS)
save("png-exif.png", small, exif=exif_bytes())
save("png-plain.png", small)
save("webp-exif.webp", base, quality=82, exif=exif_bytes())
# TIFF: libtiff (Kompression) kann EXIF nicht schreiben, darum unkomprimiert
save("tiff-exif.tif", small, exif=exif_bytes())
save("heic-exif.heic", base, format="HEIF", quality=80, exif=exif_bytes())
save("avif-exif.avif", base, format="AVIF", quality=70, exif=exif_bytes())
save("gif-plain.gif", small.convert("P", palette=Image.Palette.ADAPTIVE))
save("bmp-plain.bmp", small)

# --- Videos (2 s aus dem Foto) ---
ff = imageio_ffmpeg.get_ffmpeg_exe()
frame = os.path.join(OUT, "_frame.png")
base.resize((640, 640 * H // W // 2 * 2)).save(frame)


def video(name, extra, pre=()):
    p = os.path.join(OUT, name)
    cmd = [ff, "-y", "-loglevel", "error", *pre, "-loop", "1", "-i", frame, "-t", "2", "-r", "15",
           "-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast", "-crf", "30", *extra, p]
    subprocess.run(cmd, check=True)
    files[name] = os.path.getsize(p)


loc = f"+{LAT:.4f}+{LON:08.4f}/"
# Android-Art: Zeit als UTC (mvhd), Ort als ©xyz in udta (so schreibt es ffmpeg im mov-Modus)
video("VID_20230621_143208.mp4", ["-metadata", "creation_time=2023-06-21T12:32:08Z", "-metadata", f"location={loc}", "-f", "mov"])
# 3GPP-Art: Ort als „loci“ (Festkomma), Datum nur in mvhd (UTC)
video("video-3gpp-loci.mp4", ["-metadata", "creation_time=2023-06-21T12:32:08Z", "-metadata", f"location={loc}"])
# Apple-Art: creationdate mit Zeitzone und ISO6709
video("video-apple.mov", ["-metadata", "creation_time=2023-06-21T12:32:08Z",
                          "-metadata", "com.apple.quicktime.creationdate=2023-06-21T14:32:08+0200",
                          "-metadata", f"com.apple.quicktime.location.ISO6709={loc}",
                          "-movflags", "+use_metadata_tags", "-f", "mov"])
# hochkant gefilmt: Bild quer gespeichert, Drehung 90° in der Matrix
video("video-rotated.mp4", ["-metadata", "creation_time=2023-06-21T12:32:08Z"], pre=["-display_rotation", "90"])
os.remove(frame)

json.dump({"source": os.path.basename(SRC), "width": W, "height": H, "files": files}, open(os.path.join(OUT, "generated.json"), "w"), indent=1)
print(json.dumps(files, indent=1))
