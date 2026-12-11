<p align="center"><img src="icon.svg" width="72" alt=""></p>

<h1 align="center">Unforget</h1>

<p align="center"><b>Your photos, videos and documents in one place – on your phone, PC and your own server. No cloud.</b><br>
Gallery, documents, files and automatic backup to your own devices. Free, no account with us, no ads.</p>

<p align="center">
<a href="https://github.com/SkaFUU/Unforget-Releases/releases/latest"><img src="https://img.shields.io/github/v/release/SkaFUU/Unforget-Releases?label=version" alt="Latest version"></a>
<a href="https://github.com/SkaFUU/Unforget-Releases/releases"><img src="https://img.shields.io/github/downloads/SkaFUU/Unforget-Releases/total?label=downloads" alt="Downloads"></a>
<img src="https://img.shields.io/badge/platforms-Android%20%C2%B7%20Windows%20%C2%B7%20Linux-3557d4" alt="Platforms: Android, Windows, Linux">
<!-- play-badge --><a href="https://play.google.com/store/apps/details?id=com.skafuu.unforget"><img src="https://img.shields.io/badge/Google%20Play-Unforget-3557d4" alt="Unforget on Google Play"></a><!-- /play-badge -->
</p>

<p align="center"><a href="https://skafuu.github.io/Unforget-Releases/">Website</a> ·
<a href="https://github.com/SkaFUU/Unforget-Releases/releases/latest">Download</a> ·
<a href="https://skafuu.github.io/Unforget-Releases/server.html">Server</a> ·
<a href="https://skafuu.github.io/Unforget-Releases/guide.html">Guide</a> ·
<a href="https://skafuu.github.io/Unforget-Releases/privacy.html">Privacy</a> ·
<a href="README.de.md">Deutsch</a></p>

<p align="center"><picture>
<source media="(prefers-color-scheme: dark)" srcset="img/en/hero-dunkel.webp">
<img src="img/en/hero-hell.webp" width="800" alt="Unforget on the PC and the phone: photos by month (test pictures)">
</picture></p>

---

- **Gallery:** photos and videos by day, month or year, motion photos, map and automatic albums. Search by what's in the picture, by people, places and period.
- **Documents:** invoices, receipts, contracts and warranties – Unforget detects type, date, amount and sender and shows what's due soon. Full-text search, even in scans.
- **Files & storage:** every file on your phone; view photos, videos, PDF and text, edit text files. **Free up space** removes from the phone only what is verifiably on your PC or server.
- **Backup to your own devices:** scan a QR code once – new photos and the folders you choose go to your PC or server by themselves, on your own Wi‑Fi, end-to-end encrypted.
- **Unforget Server:** for a Linux machine, Proxmox or a NAS with Linux containers – one user per person, shares in Windows Explorer, used in the browser.
- **Private:** no cloud, no account with us, no ads, no analytics. Online features (map background, place names, add-ons) are marked and off at first.

Faces are recognized on the PC or server only; on the phone, content search and text recognition in photos are add-ons to download.

## Quick start

**Windows** – download [`Unforget-Setup-1.0.0.exe`](https://github.com/SkaFUU/Unforget-Releases/releases/download/v1.0.0/Unforget-Setup-1.0.0.exe) and run it. Later updates come from within the app.

<!-- play-android -->
**Android** – install [Unforget from Google Play](https://play.google.com/store/apps/details?id=com.skafuu.unforget) (Android 7 or newer, 64-bit). Without the Play Store: download [`Unforget-1.0.0-arm64.apk`](https://github.com/SkaFUU/Unforget-Releases/releases/download/v1.0.0/Unforget-1.0.0-arm64.apk) on the phone, open it and allow installing from this source – the same app with the same signing key.
<!-- /play-android -->

**Proxmox – one line** (recommended; in the Proxmox shell as root, Proxmox VE 8 or 9):

```sh
bash -c "$(curl -fsSL https://raw.githubusercontent.com/SkaFUU/Unforget-Releases/main/proxmox/unforget.sh)"
```

- **What it does:** the script creates a Debian 12 container with a data drive at `/srv/nas` and installs the latest release with a verified SHA-256. At the end it shows the address and the setup code. Choose “Standard” to just confirm or “Advanced” to set things yourself.
- **Samba** starts switched off; you switch it on in Unforget under Manage → Shares.
- **Look first:** `curl -fsSLO …/proxmox/unforget.sh && less unforget.sh && bash unforget.sh`
- **Update:** `unforget-update` in the container.
- **Careful:** deleting the container also deletes the data drive, unless it is detached first.

**Linux server without the Proxmox script** (Debian 12, x64, as root):

```sh
wget https://github.com/SkaFUU/Unforget-Releases/releases/download/v1.0.0/unforget-server-linux-x64.tar.gz
echo "7c6a750c0a322c5556e954f47096d5b605294b5368d43fb392b7927cecb037ea  unforget-server-linux-x64.tar.gz" | sha256sum -c
tar xzf unforget-server-linux-x64.tar.gz && cd unforget-server-*
sh install.sh          # server only – or: sh install.sh --nas-off (Samba helper, switch on in Manage → Shares)
```

Then open `http://<server-address>:8080` – guide on the [server page](https://skafuu.github.io/Unforget-Releases/server.html#install).

**Pair:** on the phone open “Backup” and scan the QR code on the PC or server. From then on the phone backs itself up.

## Screenshots

<table>
<tr>
<td width="50%"><picture><source media="(prefers-color-scheme: dark)" srcset="img/en/d-suche-dunkel.webp"><img src="img/en/d-suche-hell.webp" alt="Search for “glacier” (test pictures)"></picture><br><sub>Find what's in the picture</sub></td>
<td width="50%"><picture><source media="(prefers-color-scheme: dark)" srcset="img/en/d-dateien-dunkel.webp"><img src="img/en/d-dateien-hell.webp" alt="Files on the PC (test data)"></picture><br><sub>Files with thumbnails</sub></td>
</tr>
<tr>
<td align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="img/en/p-dokumente-dunkel.webp"><img src="img/en/p-dokumente-hell.webp" width="240" alt="Documents with type, amount and due date (made-up examples)"></picture><br><sub>Documents with due dates</sub></td>
<td align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="img/en/s-benutzer-dunkel.webp"><img src="img/en/s-benutzer-hell.webp" alt="Users on the Unforget Server (test users)"></picture><br><sub>Unforget Server: one user per person</sub></td>
</tr>
</table>

All screenshots show test data only.

## More

- Step by step: [guide](https://skafuu.github.io/Unforget-Releases/guide.html) – PC, phone, server, network drive, updates, when something doesn’t work
- Questions: [FAQ on the website](https://skafuu.github.io/Unforget-Releases/#faq) · [roadmap](https://skafuu.github.io/Unforget-Releases/#roadmap)
- Problems and feedback: [support@mt-automation.at](mailto:support@mt-automation.at)
- [Privacy policy](https://skafuu.github.io/Unforget-Releases/privacy.html) · [Imprint](https://skafuu.github.io/Unforget-Releases/imprint.html) · [Terms of use](https://skafuu.github.io/Unforget-Releases/terms.html)

This repository holds the installers and the website. © MT-Automation.
