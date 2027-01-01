# Unforget

**English** | [Deutsch](README.de.md)

[![Unforget on Google Play](https://img.shields.io/badge/Google%20Play-Unforget-3557d4)](https://play.google.com/store/apps/details?id=com.skafuu.unforget)

**Your photos, videos and documents in one place – on your phone, PC and your own server. No cloud.**

Unforget is a gallery, document filing and file manager in one app – for Android, Windows and Linux servers. It backs everything up automatically to your own PC or server at home.

Website: https://www.mt-automation.at/unforget/ · Downloads: [latest release](https://github.com/SkaFUU/Unforget/releases/latest) · [Guide](https://www.mt-automation.at/unforget/guide)

## Getting started

1. Install Unforget for Windows ([download](https://github.com/SkaFUU/Unforget/releases/latest)) – or the [Unforget Server](https://www.mt-automation.at/unforget/) (website → Server) on Linux.
2. Get Unforget on your phone from [Google Play](https://play.google.com/store/apps/details?id=com.skafuu.unforget).
3. On the phone, **Backup → Connect to PC** and scan the QR code on the PC. From then on the phone backs itself up.

## What it does

### 1. Gallery

- **Timeline** by day, month or year, smooth even with 50,000+ photos; full screen with zoom, videos, capture details and a mini map.
- **Motion photos** play (Pixel, older Pixel "MVIMG", Samsung, iPhone Live Photo).
- **Places:** map with zones (home, workplace, named places) and automatic albums for holidays, day trips and business trips.
- **Content:** find photos by what's in them (tractor, horse, sunset …), in many languages – SigLIP 2, built into PC and server, an add-on on the phone ([tools/clip-model](tools/clip-model/README.md)).
- **People:** faces are detected on the PC or server (YuNet + SFace) and grouped. Name someone once and Unforget assigns similar faces by itself, asking only when it is unsure. Names come to the phone with syncing.
- **Edit:** crop, rotate, flip, straighten – the original can be restored.
- **Search and filters:** people, period, camera, photo/video, album, location – combined with content search.

### 2. Documents

- **Text:** PDF (with [PDFium](https://pdfium.googlesource.com/pdfium/)), Word (docx, odt), spreadsheets (xlsx, xls, ods) and scanned or photographed receipts (text recognition [PP-OCRv5](https://github.com/PaddlePaddle/PaddleOCR), even sideways or skewed; an add-on on the phone). Full-text search, even inside compound words.
- **Viewing:** Word, Excel, PowerPoint, OpenDocument and RTF files (doc, docx, odt, rtf, xls, xlsx, ods, ppt, pptx, odp, odg) open for reading right in the app, on the PC and in the browser – with [OpenDocument.core](https://github.com/opendocument-app/OpenDocument.core), also in "Files".
- **Editing:** change and save the text in Word (docx) and OpenDocument (odt) files, in the app and in the browser. The original can be restored. Spreadsheets and presentations are view-only.
- **Deadlines:** Unforget detects the type (invoice, receipt, warranty, contract, authority …), date, amount and sender, and shows under "Due soon" what has to be paid or expires shortly. Everything can be corrected by hand; your correction always wins.

### 3. Files and storage

- **Files:** every file on the phone – create folders, rename, copy, move, trash; open with and share to other apps.
- **Storage overview** (what the space is used for) and **Free up space**: removes from the phone what is verifiably on your PC or server.
- **View and edit:** photos, videos, PDF and text right in Unforget, with thumbnails – also on the PC, the server and network drives; edit text files.
- **Network drives** (SMB 2/3, e.g. a NAS or Windows share), added by hand: browse, open, upload and download. The password is stored encrypted in the Android Keystore. Your paired PC or server shows up as a place of its own.

### 4. Back up to your own devices

- Connect the phone to your PC or your own server by QR code. Choose per folder: keep backed up, transfer once, or off.
- New photos show up in the gallery right away and are backed up in the background with a notification, Wi-Fi only by default – every file type, not just photos.
- On your own Wi-Fi, a new photo usually reaches your PC or server within seconds, even when Unforget is closed on the phone. The refresh button in "Photos" fetches new photos on demand.
- Send single files, or **Share → Unforget** from other apps.
- Directly on your own network, end-to-end encrypted, no cloud and no online storage.
- Names, albums, favourites and corrections sync both ways.

### 5. Private

No cloud, no account with us, no ads, no analytics. Everything works offline; what needs the internet is marked with 🌐 and off by default (see [Local and online](#local-and-online)).

### Unforget Server (NAS and Linux)

The server edition runs on Debian 12 (e.g. a Proxmox LXC or a NAS with Linux containers):
- one user per person, with their own phones and favourites;
- shares with rights, also in Windows Explorer (Samba);
- faces, content search and text recognition computed by the server;
- used in the browser or in the Windows app ("This PC · Server"), including moving a library from the PC.

**Docker** (from 1.1.0, linux/amd64 and linux/arm64): ready-made image `ghcr.io/skafuu/unforget` with everything built in. Get [`server/docker-compose.yml`](server/docker-compose.yml) and [`server/.env.example`](server/.env.example) (save as `.env`, set `FOTOS=` to your photo folder), then `docker compose up -d`; update with `docker compose pull && docker compose up -d`.

Other installs: the Proxmox script or the package (`sh install.sh`) – see [docs/server-installation.md](docs/server-installation.md) (German) and the server page on the [website](https://www.mt-automation.at/unforget/).

### For advanced users

- **Organize:** copy, move or re-sort photos into folders (month, event, person, special folders); rename and file documents by pattern (e.g. `2024/Invoices/2024-03-12 Invoice Company.pdf`). Always with preview and undo; nothing is overwritten, every copy is verified.
- **Export documents:** the documents of a period and chosen types as copies with readable names into a folder or a ZIP.
- **Find by region:** draw a frame around a name or logo in the page preview, find all documents with it, set their sender and type, and keep it as a rule for new documents too.
- **Rules per folder** for backing up from the phone, with a simple and an advanced view on the PC.

## Local and online

Everything runs offline. Features that need the internet are marked with 🌐 and **off** by default:

| Feature | Service | What is sent |
|---|---|---|
| Map background | tile.openstreetmap.org, optionally OpenTopoMap | which map area is shown |
| Place names for albums | nominatim.openstreetmap.org (at most one request per second, one per place, results cached; © OpenStreetMap contributors, ODbL) | one coordinate per place |
| Updates (Windows, asked once on first start) | github.com (SkaFUU/Unforget) | the usual request (IP address, app version) |
| Add-on packs (phone: content search, text recognition) | github.com (SkaFUU/Unforget) | the usual request when downloading |

## Where the data lives

| What | Where |
|---|---|
| Database (metadata, faces, people, albums, image features) – Windows | `%APPDATA%\com.skafuu.unforget\unforget.db` |
| Thumbnails – Windows | `%LOCALAPPDATA%\com.skafuu.unforget\cache\` |
| Server | `/var/lib/unforget` (database, thumbnails, users); shares under `/srv` |
| Phone | Unforget's app data; backed-up copies are on the PC/server in the chosen target folder |

Removing a folder from the library leaves the photos untouched. Unforget only reads photos; it changes only what you start (editing, organizing, deleting to the trash).

## Formats

Photos: JPG, HEIC/HEIF, AVIF, PNG, TIFF, DNG, WebP, GIF, BMP. Videos: MP4, MOV, M4V, 3GP. Documents: PDF, DOCX, ODT, XLSX, XLS, ODS and images.

On Windows, thumbnails come from the Windows shell. HEIC photos and HEVC videos need the **HEIF Image Extensions** and **HEVC Video Extensions** from the Microsoft Store. The server uses `ffmpeg` and `libheif-examples` for them.

## Development

```
ui/                    user interface (HTML/CSS/JS, no logic) – shared by Windows, Android and the server (browser)
  js/i18n.js           language: texts are German in the code (T('…')), English translations live here
src-tauri/             Tauri shell (Windows, Android), uf:// protocol for images and videos
  crates/uf-core/      core without UI: database, indexing, metadata, thumbnails, documents, sync
  crates/uf-app/       all commands, sync protocol, files, network drive (no Tauri)
  crates/uf-server/    server edition (unforget-server, unforget-nas)
server/                systemd services, install.sh (package), install-nas.sh, Docker, unforget-update.sh
proxmox/               Proxmox script (creates the LXC container, embeds the updater: node tools/sync-updater.mjs)
tools/                 builds (android.mjs, release.mjs, server-pack.sh), checks (i18n-check.js, ui-check/)
licenses/              licenses of embedded libraries and models
```

Requirements: [Rust](https://rustup.rs), Visual Studio Build Tools (C++), Node.js; for Android the Android SDK with NDK and Java 21.

```
npm install
powershell -File tools/clip-model/prepare.ps1   # once: content search model (needs uv)
powershell -File tools/pdfium/fetch.ps1         # once: PDFium for documents (fixed version + checksum)
powershell -File tools/ocr-model/fetch.ps1      # once: text recognition models (PP-OCRv5, about 13 MB)
npm run dev            # start
npm run build          # build the installer
npm run i18n           # check translations
node tools/android.mjs --abi arm64              # Android APK
cd src-tauri && cargo test --workspace
```

## License

Copyright © 2026 Michael Thallmayer (MT-Automation).

Unforget is free software under the **GNU Affero General Public License v3.0 only** – see [LICENSE](LICENSE) and [NOTICE](NOTICE). Libraries, recognition models and data by others keep their own licenses: [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) and `licenses/`.

Contributions are welcome; pull requests need the [CLA](CLA.md) (one tick box).

Legal: [privacy](https://www.mt-automation.at/unforget/privacy) · [terms](https://www.mt-automation.at/unforget/terms) · [imprint](https://www.mt-automation.at/impressum.html)
