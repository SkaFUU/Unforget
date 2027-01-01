# Unforget

[English](README.md) | **Deutsch**

[![Unforget bei Google Play](https://img.shields.io/badge/Google%20Play-Unforget-3557d4)](https://play.google.com/store/apps/details?id=com.skafuu.unforget)

**Deine Fotos, Videos und Dokumente an einem Ort – auf Handy, PC und eigenem Server. Ohne Cloud.**

Unforget ist Galerie, Dokumentenablage und Dateimanager in einer App – für Android, Windows und Linux-Server. Es sichert alles automatisch auf deinen eigenen PC oder Server zu Hause.

Website: https://www.mt-automation.at/unforget/ · Herunterladen: [neueste Version](https://github.com/SkaFUU/Unforget/releases/latest) · [Anleitung](https://www.mt-automation.at/unforget/anleitung)

## So fängst du an

1. Unforget für Windows installieren ([Download](https://github.com/SkaFUU/Unforget/releases/latest)) – oder den [Unforget Server](https://www.mt-automation.at/unforget/) (Website → Server) unter Linux.
2. Unforget aus [Google Play](https://play.google.com/store/apps/details?id=com.skafuu.unforget) aufs Handy holen.
3. Am Handy **Sichern → Mit PC verbinden** und den QR-Code am PC scannen. Ab dann sichert das Handy von selbst.

## Was es kann

### 1. Galerie

- **Zeitleiste** nach Tag, Monat oder Jahr, flüssig auch bei 50.000+ Fotos; Vollbild mit Zoom, Videos, Aufnahmedaten und Mini-Karte.
- **Bewegte Fotos** spielen ab (Pixel, ältere Pixel „MVIMG“, Samsung, iPhone Live Photo).
- **Orte:** Karte mit Zonen (Zuhause, Dienstort, benannte Orte) und automatische Alben für Urlaube, Ausflüge und Dienstreisen.
- **Inhalt:** Fotos nach dem finden, was darauf zu sehen ist (Traktor, Pferd, Sonnenuntergang …), in vielen Sprachen – mit SigLIP 2, auf PC und Server eingebaut, am Handy als Zusatzpaket ([tools/clip-model](tools/clip-model/README.md)).
- **Personen:** Gesichter werden auf PC oder Server erkannt (YuNet + SFace) und gruppiert. Einmal benannt, ordnet Unforget ähnliche Gesichter von selbst zu und fragt nur, wenn es unsicher ist. Die Namen kommen mit dem Abgleich aufs Handy.
- **Bearbeiten:** zuschneiden, drehen, spiegeln, geraderichten – das Original ist zurückholbar.
- **Suche und Filter:** Personen, Zeitraum, Kamera, Foto/Video, Album, Standort – zusammen mit der Inhaltssuche.

### 2. Dokumente

- **Text:** PDF (mit [PDFium](https://pdfium.googlesource.com/pdfium/)), Word (docx, odt), Tabellen (xlsx, xls, ods) und gescannte oder fotografierte Belege (Texterkennung [PP-OCRv5](https://github.com/PaddlePaddle/PaddleOCR), auch quer oder schräg; am Handy als Zusatzpaket). Volltextsuche, auch mitten in zusammengesetzten Wörtern.
- **Ansehen:** Word-, Excel-, PowerPoint-, OpenDocument- und RTF-Dateien (doc, docx, odt, rtf, xls, xlsx, ods, ppt, pptx, odp, odg) öffnen sich zum Lesen direkt in der App, am PC und im Browser – mit [OpenDocument.core](https://github.com/opendocument-app/OpenDocument.core), auch unter „Dateien“.
- **Bearbeiten:** den Text in Word- (docx) und OpenDocument-Dateien (odt) ändern und speichern, in der App und im Browser. Das Original lässt sich wiederherstellen. Tabellen und Präsentationen lassen sich nur ansehen.
- **Fristen:** Unforget erkennt Art (Rechnung, Kassenbon, Garantie, Vertrag, Behörde …), Datum, Betrag und Absender und zeigt unter „Demnächst fällig“, was bald zu zahlen ist oder abläuft. Alles lässt sich von Hand korrigieren; deine Korrektur gilt immer.

### 3. Dateien und Speicher

- **Dateien:** alle Dateien des Handys – Ordner anlegen, umbenennen, kopieren, verschieben, Papierkorb; öffnen mit und teilen mit anderen Apps.
- **Speicherübersicht** (wofür der Platz verwendet wird) und **Platz schaffen**: entfernt vom Handy, was nachweislich auf deinem PC oder Server liegt.
- **Ansehen und bearbeiten:** Fotos, Videos, PDF und Text direkt in Unforget, mit Vorschaubildern – auch auf PC, Server und Netzlaufwerk; Textdateien bearbeiten.
- **Netzlaufwerke** (SMB 2/3, z. B. NAS oder Windows-Freigabe) von Hand einbinden: durchsuchen, öffnen, hoch- und herunterladen. Das Passwort liegt verschlüsselt im Android-Keystore. Dein verbundener PC oder Server erscheint als eigener Ort.

### 4. Sichern aufs eigene Gerät

- Handy mit dem PC oder eigenen Server per QR-Code verbinden. Je Ordner wählen: laufend sichern, einmal übertragen oder aus.
- Neue Fotos sind sofort in der Galerie und werden im Hintergrund gesichert, mit Benachrichtigung, standardmäßig nur im WLAN – alle Dateiarten, nicht nur Fotos.
- Im eigenen WLAN ist ein neues Foto meist nach wenigen Sekunden am PC oder Server, auch wenn Unforget am Handy zu ist. Das Aktualisieren-Zeichen in „Fotos“ holt neue Fotos auf Knopfdruck.
- Einzelne Dateien übertragen oder aus anderen Apps **Teilen → Unforget**.
- Direkt im eigenen Netz, Ende-zu-Ende verschlüsselt, ohne Cloud und ohne Online-Speicher.
- Namen, Alben, Favoriten und Korrekturen gleichen sich in beide Richtungen ab.

### 5. Privat

Keine Cloud, kein Konto bei uns, keine Werbung, keine Analyse. Alles funktioniert offline; was das Internet braucht, ist mit 🌐 markiert und standardmäßig aus (siehe [Lokal und online](#lokal-und-online)).

### Unforget Server (NAS und Linux)

Die Server-Edition läuft auf Debian 12 (z. B. Proxmox-LXC oder ein NAS mit Linux-Containern):
- ein Benutzer je Person, eigene Handys und Favoriten;
- Freigaben mit Rechten, auch im Windows-Explorer (Samba);
- Gesichter, Inhaltssuche und Texterkennung rechnet der Server;
- Bedienung im Browser oder in der Windows-App („Dieser PC · Server“), mit Umzug der Bibliothek vom PC.

**Docker** (ab 1.1.0, linux/amd64 und linux/arm64): fertiges Image `ghcr.io/skafuu/unforget`, alles eingebaut. [`server/docker-compose.yml`](server/docker-compose.yml) und [`server/.env.example`](server/.env.example) holen (als `.env` speichern, `FOTOS=` auf den Foto-Ordner setzen), dann `docker compose up -d`; Update mit `docker compose pull && docker compose up -d`.

Sonst: Proxmox-Script oder Paket (`sh install.sh`) – siehe [docs/server-installation.md](docs/server-installation.md) und die Server-Seite auf der [Website](https://www.mt-automation.at/unforget/).

### Für Fortgeschrittene

- **Ordnen:** Fotos in Ordner kopieren, verschieben oder umsortieren (Monat, Ereignis, Person, Sonderordner); Dokumente nach Mustern umbenennen und einsortieren (z. B. `2024/Rechnungen/2024-03-12 Rechnung Firma.pdf`). Alles mit Vorschau und Zurücknehmen; nichts wird überschrieben, jede Kopie wird geprüft.
- **Dokumente exportieren:** die Dokumente eines Zeitraums und gewählter Arten als Kopien mit lesbaren Namen in einen Ordner oder als ZIP.
- **Nach Ausschnitt finden:** in der Seitenvorschau einen Rahmen um einen Namen oder ein Logo ziehen, alle Dokumente damit finden, ihnen Absender und Art geben, als Regel auch für neue Dokumente.
- **Regeln je Ordner** für das Sichern vom Handy, mit einfacher und erweiterter Ansicht am PC.

## Lokal und online

Alles läuft offline. Funktionen, die das Internet brauchen, sind mit 🌐 markiert und standardmäßig **aus**:

| Funktion | Dienst | Was gesendet wird |
|---|---|---|
| Kartenhintergrund | tile.openstreetmap.org, wahlweise OpenTopoMap | welcher Kartenausschnitt angezeigt wird |
| Ortsnamen für Alben | nominatim.openstreetmap.org (höchstens eine Anfrage pro Sekunde, eine je Ort, Ergebnisse gespeichert; © OpenStreetMap-Mitwirkende, ODbL) | ein Koordinatenpunkt je Ort |
| Updates (Windows, wird beim ersten Start einmal gefragt) | github.com (SkaFUU/Unforget) | die übliche Anfrage (IP-Adresse, Programmversion) |
| Zusatzpakete (Handy: Inhaltssuche, Texterkennung) | github.com (SkaFUU/Unforget) | die übliche Anfrage beim Herunterladen |

## Wo die Daten liegen

| Was | Wo |
|---|---|
| Datenbank (Metadaten, Gesichter, Personen, Alben, Bildmerkmale) – Windows | `%APPDATA%\com.skafuu.unforget\unforget.db` |
| Vorschaubilder – Windows | `%LOCALAPPDATA%\com.skafuu.unforget\cache\` |
| Server | `/var/lib/unforget` (Datenbank, Vorschaubilder, Benutzer); Freigaben unter `/srv` |
| Handy | App-Daten von Unforget; gesicherte Kopien liegen am PC/Server im gewählten Zielordner |

Wird ein Ordner aus der Bibliothek entfernt, bleiben die Fotos selbst unberührt. Unforget liest Fotos nur; geändert wird nur, was du auslöst (Bearbeiten, Ordnen, Löschen in den Papierkorb).

## Formate

Fotos: JPG, HEIC/HEIF, AVIF, PNG, TIFF, DNG, WebP, GIF, BMP. Videos: MP4, MOV, M4V, 3GP. Dokumente: PDF, DOCX, ODT, XLSX, XLS, ODS und Bilder.

Unter Windows kommen Vorschaubilder von der Windows-Shell. Für HEIC-Fotos und HEVC-Videos braucht Windows die **HEIF-Bilderweiterungen** und die **HEVC-Videoerweiterungen** aus dem Microsoft Store. Der Server nutzt dafür `ffmpeg` und `libheif-examples`.

## Entwicklung

```
ui/                    Oberfläche (HTML/CSS/JS, ohne Logik) – gleich für Windows, Android und Server (Browser)
  js/i18n.js           Sprache: Texte stehen deutsch im Code (T('…')), englische Übersetzungen hier
src-tauri/             Tauri-Hülle (Windows, Android), Protokoll uf:// für Bilder und Videos
  crates/uf-core/      Kern ohne Oberfläche: Datenbank, Einlesen, Metadaten, Vorschaubilder, Dokumente, Abgleich
  crates/uf-app/       alle Befehle, Abgleich-Protokoll, Dateien, Netzlaufwerk (ohne Tauri)
  crates/uf-server/    Server-Edition (unforget-server, unforget-nas)
server/                systemd-Dienste, install.sh (Paket), install-nas.sh, Docker, unforget-update.sh
proxmox/               Proxmox-Script (legt den LXC-Container an, bringt den Updater mit: node tools/sync-updater.mjs)
tools/                 Bauen (android.mjs, release.mjs, server-pack.sh), Prüfungen (i18n-check.js, ui-check/)
licenses/              Lizenzen der eingebetteten Bibliotheken und Modelle
```

Voraussetzungen: [Rust](https://rustup.rs), Visual Studio Build Tools (C++), Node.js; für Android das Android-SDK mit NDK und Java 21.

```
npm install
powershell -File tools/clip-model/prepare.ps1   # einmalig: Modell für die Inhaltssuche (braucht uv)
powershell -File tools/pdfium/fetch.ps1         # einmalig: PDFium für die Dokumente (feste Version + Prüfsumme)
powershell -File tools/ocr-model/fetch.ps1      # einmalig: Modelle der Texterkennung (PP-OCRv5, ca. 13 MB)
npm run dev            # starten
npm run build          # Installer erzeugen
npm run i18n           # Übersetzungen prüfen
node tools/android.mjs --abi arm64              # Android-APK
cd src-tauri && cargo test --workspace
```

## Lizenz

Copyright © 2026 Michael Thallmayer (MT-Automation).

Unforget ist freie Software unter der **GNU Affero General Public License v3.0 (nur Version 3)** – siehe [LICENSE](LICENSE) und [NOTICE](NOTICE). Bibliotheken, Erkennungsmodelle und Daten anderer behalten ihre eigenen Lizenzen: [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) und `licenses/`.

Beiträge sind willkommen; Pull Requests brauchen die [CLA](CLA.md) (ein Häkchen).

Rechtliches: [Datenschutz](https://www.mt-automation.at/unforget/datenschutz) · [Nutzungsbedingungen](https://www.mt-automation.at/unforget/nutzungsbedingungen) · [Impressum](https://www.mt-automation.at/impressum.html)
