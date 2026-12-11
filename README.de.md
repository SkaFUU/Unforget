<p align="center"><img src="icon.svg" width="72" alt=""></p>

<h1 align="center">Unforget</h1>

<p align="center"><b>Deine Fotos, Videos und Dokumente an einem Ort – auf Handy, PC und eigenem Server. Ohne Cloud.</b><br>
Galerie, Dokumente, Dateien und automatisches Sichern aufs eigene Gerät. Kostenlos, kein Konto bei uns, keine Werbung.</p>

<p align="center">
<a href="https://github.com/SkaFUU/Unforget-Releases/releases/latest"><img src="https://img.shields.io/github/v/release/SkaFUU/Unforget-Releases?label=Version" alt="Neueste Version"></a>
<a href="https://github.com/SkaFUU/Unforget-Releases/releases"><img src="https://img.shields.io/github/downloads/SkaFUU/Unforget-Releases/total?label=Downloads" alt="Downloads"></a>
<img src="https://img.shields.io/badge/Plattformen-Android%20%C2%B7%20Windows%20%C2%B7%20Linux-3557d4" alt="Plattformen: Android, Windows, Linux">
<!-- play-badge --><a href="https://play.google.com/store/apps/details?id=com.skafuu.unforget"><img src="https://img.shields.io/badge/Google%20Play-Unforget-3557d4" alt="Unforget bei Google Play"></a><!-- /play-badge -->
</p>

<p align="center"><a href="https://skafuu.github.io/Unforget-Releases/de.html">Website</a> ·
<a href="https://github.com/SkaFUU/Unforget-Releases/releases/latest">Herunterladen</a> ·
<a href="https://skafuu.github.io/Unforget-Releases/server-de.html">Server</a> ·
<a href="https://skafuu.github.io/Unforget-Releases/anleitung.html">Anleitung</a> ·
<a href="https://skafuu.github.io/Unforget-Releases/datenschutz.html">Datenschutz</a> ·
<a href="README.md">English</a></p>

<p align="center"><picture>
<source media="(prefers-color-scheme: dark)" srcset="img/de/hero-dunkel.webp">
<img src="img/de/hero-hell.webp" width="800" alt="Unforget am PC und am Handy: Fotos nach Monaten (Testbilder)">
</picture></p>

---

- **Galerie:** Fotos und Videos nach Tag, Monat oder Jahr, bewegte Fotos, Karte und automatische Alben. Suche nach dem, was auf dem Bild ist, nach Personen, Orten und Zeitraum.
- **Dokumente:** Rechnungen, Kassenbons, Verträge und Garantien – Unforget erkennt Art, Datum, Betrag und Absender und zeigt, was demnächst fällig ist. Volltextsuche, auch in Scans.
- **Dateien & Speicher:** alle Dateien des Handys; Fotos, Videos, PDF und Text ansehen, Textdateien bearbeiten. **Platz schaffen** entfernt vom Handy nur, was nachweislich auf deinem PC oder Server liegt.
- **Sichern aufs eigene Gerät:** einmal QR-Code scannen – neue Fotos und die Ordner, die du wählst, gehen von selbst auf deinen PC oder Server, im eigenen WLAN, Ende-zu-Ende verschlüsselt.
- **Unforget Server:** für Linux-Rechner, Proxmox oder ein NAS mit Linux-Containern – ein Benutzer je Person, Freigaben im Windows-Explorer, bedient im Browser.
- **Privat:** keine Cloud, kein Konto bei uns, keine Werbung, keine Analyse. Online-Funktionen (Kartenhintergrund, Ortsnamen, Zusatzpakete) sind gekennzeichnet und anfangs aus.

Gesichter erkennt nur der PC oder Server; am Handy sind Inhaltssuche und Texterkennung in Fotos Zusatzpakete zum Herunterladen.

## Schnellstart

**Windows** – [`Unforget-Setup-1.0.0.exe`](https://github.com/SkaFUU/Unforget-Releases/releases/download/v1.0.0/Unforget-Setup-1.0.0.exe) laden und starten. Spätere Updates kommen in der App.

<!-- play-android -->
**Android** – [Unforget im Google Play Store](https://play.google.com/store/apps/details?id=com.skafuu.unforget) installieren (Android 7 oder neuer, 64 Bit). Ohne Play Store: [`Unforget-1.0.0-arm64.apk`](https://github.com/SkaFUU/Unforget-Releases/releases/download/v1.0.0/Unforget-1.0.0-arm64.apk) am Handy laden, öffnen und die Installation aus dieser Quelle erlauben – dieselbe App mit demselben Signaturschlüssel.
<!-- /play-android -->

**Proxmox – eine Zeile** (empfohlen; in der Proxmox-Shell als root, Proxmox VE 8 oder 9):

```sh
bash -c "$(curl -fsSL https://raw.githubusercontent.com/SkaFUU/Unforget-Releases/main/proxmox/unforget.sh)"
```

- **Ablauf:** Das Script legt einen Debian-12-Container mit Datenlaufwerk unter `/srv/nas` an und installiert das neueste Release mit geprüfter SHA-256. Am Ende zeigt es Adresse und Einrichtungs-Code. Wähle „Standard“ zum Bestätigen oder „Erweitert“ zum Selbst-Einstellen.
- **Samba** ist zuerst aus; eingeschaltet wird es in Unforget unter Verwalten → Freigaben.
- **Erst ansehen:** `curl -fsSLO …/proxmox/unforget.sh && less unforget.sh && bash unforget.sh`
- **Update:** `unforget-update` im Container.
- **Vorsicht:** Wer den Container löscht, löscht auch das Datenlaufwerk, außer es wird vorher abgehängt.

**Linux-Server ohne Proxmox-Script** (Debian 12, x64, als root):

```sh
wget https://github.com/SkaFUU/Unforget-Releases/releases/download/v1.0.0/unforget-server-linux-x64.tar.gz
echo "7c6a750c0a322c5556e954f47096d5b605294b5368d43fb392b7927cecb037ea  unforget-server-linux-x64.tar.gz" | sha256sum -c
tar xzf unforget-server-linux-x64.tar.gz && cd unforget-server-*
sh install.sh          # nur Server – oder: sh install.sh --nas-off (Samba-Helfer, einschalten in Verwalten → Freigaben)
```

Dann `http://<Server-Adresse>:8080` öffnen – Anleitung auf der [Server-Seite](https://skafuu.github.io/Unforget-Releases/server-de.html#install).

**Koppeln:** am Handy „Sichern“ öffnen und den QR-Code am PC oder Server scannen. Ab dann sichert das Handy von selbst.

## Bilder

<table>
<tr>
<td width="50%"><picture><source media="(prefers-color-scheme: dark)" srcset="img/de/d-suche-dunkel.webp"><img src="img/de/d-suche-hell.webp" alt="Suche nach „Gletscher“ (Testbilder)"></picture><br><sub>Finden, was auf dem Bild ist</sub></td>
<td width="50%"><picture><source media="(prefers-color-scheme: dark)" srcset="img/de/d-dateien-dunkel.webp"><img src="img/de/d-dateien-hell.webp" alt="Dateien am PC (Testdaten)"></picture><br><sub>Dateien mit Vorschaubildern</sub></td>
</tr>
<tr>
<td align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="img/de/p-dokumente-dunkel.webp"><img src="img/de/p-dokumente-hell.webp" width="240" alt="Dokumente mit Art, Betrag und Frist (erfundene Beispiele)"></picture><br><sub>Dokumente mit Fristen</sub></td>
<td align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="img/de/s-benutzer-dunkel.webp"><img src="img/de/s-benutzer-hell.webp" alt="Benutzer am Unforget Server (Testbenutzer)"></picture><br><sub>Unforget Server: ein Benutzer je Person</sub></td>
</tr>
</table>

Alle Bilder zeigen nur Testdaten.

## Mehr

- Schritt für Schritt: [Anleitung](https://skafuu.github.io/Unforget-Releases/anleitung.html) – PC, Handy, Server, Netzlaufwerk, Updates, wenn etwas nicht geht
- Fragen: [häufige Fragen auf der Website](https://skafuu.github.io/Unforget-Releases/de.html#faq) · [Roadmap](https://skafuu.github.io/Unforget-Releases/de.html#roadmap)
- Probleme und Rückmeldungen: [support@mt-automation.at](mailto:support@mt-automation.at)
- [Datenschutz](https://skafuu.github.io/Unforget-Releases/datenschutz.html) · [Impressum](https://skafuu.github.io/Unforget-Releases/impressum.html) · [Nutzungsbedingungen](https://skafuu.github.io/Unforget-Releases/nutzungsbedingungen.html)

Dieses Repository enthält die Installationspakete und die Website. © MT-Automation.
