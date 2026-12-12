# Testdateien für den Formattest

Der Test `tests/formats.rs` liest alle Dateien hier ein und prüft je Format:
- Datum, Ort, Kamera und angezeigte Ausrichtung
- Vorschaubild, große Ansicht und Gesichter
- Drehen (verlustfrei, hin und zurück), Zuschneiden, Löschen und Wiederherstellen

Er läuft mit `cargo test -p uf-core` (in `src-tauri`) und vor jedem Release (`tools/release.mjs`).

## Quellen (`src/`, `download/`)

| Datei | Quelle | Lizenz |
|---|---|---|
| `src/nasa-sts132-crew.jpg` | NASA, Crew von STS-132 ([Wikimedia Commons](https://commons.wikimedia.org/wiki/File:STS132_crew_portrait_1.jpg)), NIKON D3, mit EXIF | gemeinfrei (Werk der US-Regierung) |
| `src/gps-hoch.jpg` | selbst erzeugt mit `tools/test-formats/make-gps.ps1` (Landschaft gezeichnet, Hochformat, EXIF mit Datum, Kamera und GPS; keine Personen) | gehört zu Unforget (AGPL-3.0) |
| `download/pixel4xl.dng` | [raw.pixls.us](https://raw.pixls.us/data/Google/Pixel%204%20XL/), Google Pixel 4 XL (nicht im Repo, wird von `tools/test-formats/make.ps1` mit Prüfsumme geladen) | CC0 1.0 |

## Erzeugt (`gen/`)

`tools/test-formats/make.py` erzeugt alle Dateien in `gen/` aus dem NASA-Foto. Jede bekommt dieselben Metadaten:
- Aufnahmedatum und Kamera wie im Original
- GPS: ein öffentlicher Ort (Stephansplatz, Wien)

Neu erzeugen: `powershell -File tools/test-formats/make.ps1 -Gen [-Uv <uv.exe>]`

| Datei | Prüft |
|---|---|
| `jpeg-exif.jpg` | JPEG mit EXIF |
| `jpeg-orient6.jpg` | gedreht gespeichert, Ausrichtung 6 |
| `jpeg-noorient.jpg` | EXIF ohne Ausrichtung (Drehen muss sie ergänzen) |
| `jpeg-exif-quirk.jpg` | EXIF mit kaputtem Verweis (der Rest muss trotzdem lesbar sein) |
| `jpeg-ultrahdr.jpg` | Ultra HDR wie vom Pixel: `jpeg-orient6.jpg` + XMP hdrgm + MPF + Gain-Map; Ansicht ohne Gain-Map, Drehen/Bearbeiten speichern ein normales JPEG (erzeugt mit `tools/test-formats/ultrahdr.ps1`) |
| `jpeg-sideways.jpg` | quer abgelegt ohne Drehangabe (nach dem Drehen werden die Gesichter gefunden) |
| `IMG_20230621_143208.jpg`, `IMG-20230621-WA0003.jpg` | ohne EXIF, Datum aus dem Namen (WhatsApp nur der Tag) |
| `png-exif.png`, `png-plain.png` | PNG mit und ohne EXIF |
| `webp-exif.webp`, `tiff-exif.tif`, `heic-exif.heic`, `avif-exif.avif` | mit EXIF |
| `gif-plain.gif`, `bmp-plain.bmp` | ohne Metadaten |
| `VID_20230621_143208.mp4` | Android-Art: Ort als ©xyz |
| `video-apple.mov` | Apple-Art: Datum mit Zeitzone, Ort in der Schlüssel-Liste |
| `video-3gpp-loci.mp4` | Ort als 3GPP-„loci“ |
| `video-rotated.mp4` | hochkant (Drehmatrix) |

### Bewegte Fotos (synthetisch, keine echten Fotos)

`tools/test-formats/motion.mjs` baut sie aus `jpeg-exif.jpg`, `jpeg-ultrahdr.jpg`, `heic-exif.heic` und dem Testvideo `tools/test-formats/motion-clip.mp4`/`.mov`. Das Testvideo ist ein bewegtes ffmpeg-Testbild mit Ton, erzeugt mit `motion-clip.sh`. Geprüft im Test `motion_photos`: erkennen, Video herauslösen, Prüfsumme des Originals, Drehen (das Video dreht mit) und Ersetzen nur mit Zustimmung.

| Datei | Prüft |
|---|---|
| `motion-pixel.jpg` | Pixel „Motion Photo“: XMP `GCamera:MotionPhoto` + `Container:Directory`, MP4 am Ende |
| `motion-pixel-hdr.jpg` | dasselbe mit Ultra HDR (Gain-Map) – Drehen darf das Video nicht mit der Gain-Map verlieren |
| `motion-mvimg.jpg` | altes Pixel-Format: `GCamera:MicroVideoOffset` |
| `motion-samsung.jpg` | Samsung: SEF-Anhang mit `MotionPhoto_Data` |
| `live-photo.heic`, `live-photo.mov` | iPhone Live Photo: Foto und kurzes MOV mit gleichem Namen (Datum/Ort Apple-Art) |

## Dokumente (`docs/`, Test `tests/documents.rs`)

Erzeugt mit `tools/test-formats/make_docs.py` (`make.ps1 -Docs`). Alle Firmen, Adressen und Beträge sind erfunden.
Schrift im Kassenzettel und im Scan: Bitstream Vera (liegt bei reportlab, freie Lizenz).

| Datei | Prüft |
|---|---|
| `2024-03-12 Rechnung Musterwerk.pdf` | Text-PDF mit 2 Seiten, €-Beträge, Umlaute, Datum aus dem Namen, Titel |
| `scan-rechnung.pdf` | nur ein Bild (gescannt) – Text per Texterkennung |
| `kassenzettel.jpg` | Foto eines Kassenzettels im Dokument-Ordner (nicht in der Zeitleiste, keine Gesichter), Texterkennung |
| `kassenzettel-quer.jpg` | derselbe Zettel quer ohne Drehangabe – die Texterkennung muss drehen |
| `kassenzettel-schraeg.jpg` | 7° schräg fotografiert – Posten und Preise bleiben in einer Zeile |
| `garantie.docx` | Word mit Kopfzeile (Absender), Tabelle, „&“, Erstelldatum, Titel |
| `haushaltsbuch.xlsx` | Excel mit zwei Blättern, Zahlen |
| `vertrag.odt` | ODT (von Hand gebaut): Tab, Leerzeichen, Erstelldatum ohne Zeitzone |
| `kontoauszug-geschuetzt.pdf` | PDF mit Passwort: Fehler vermerkt, unter dem Namen findbar |
| `~$garantie.docx` | Office-Sperrdatei, darf nicht eingelesen werden |
