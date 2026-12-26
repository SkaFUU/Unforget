# Unforget Server-Edition installieren

Die Server-Edition läuft ohne Bildschirm auf einem Linux-Rechner im Haus:
- Sie ist das Abgleich-Ziel für die Handys.
- Sie liest ein und erkennt Gesichter und Text.
- Bedient wird sie im Browser, mit Anmeldung.

Sie antwortet nur Adressen aus dem eigenen Netz bzw. aus dem VPN. Gib sie **nicht** per Portfreigabe ins Internet frei.
Für den Zugriff von unterwegs nimmst du dein VPN (WireGuard, Tailscale).

| Port | Wofür |
|---|---|
| 8080 | Browser-Oberfläche (`--listen`) |
| 47833 | Abgleich mit den Handys |
| 8443 | Sichere Verbindung (HTTPS, ab 1.3, nur wenn eingeschaltet; anderer Port: `UNFORGET_HTTPS_PORT`) |
| 47834 | Fernseher holt Fotos und Videos vom Server („Auf Fernseher zeigen“, ab 1.3; belegt → freier Port) |

## Proxmox: eine Zeile (empfohlen)

In der **Proxmox-Shell** (Knoten → Shell, als root), Proxmox VE 8 oder 9:

```
bash -c "$(curl -fsSL https://raw.githubusercontent.com/SkaFUU/Unforget-Releases/main/proxmox/unforget.sh)"
```

Lieber erst ansehen, dann ausführen:

```
curl -fsSLO https://raw.githubusercontent.com/SkaFUU/Unforget-Releases/main/proxmox/unforget.sh
less unforget.sh
bash unforget.sh
```

Das Script fragt in Dialogen:
- **Standard:** sinnvolle Vorgaben, nur bestätigen. Das sind 4 Kerne, 6 GB RAM, 16 GB System und 100 GB Datenlaufwerk auf dem Speicher mit dem meisten Platz, DHCP und Start mit Proxmox.
- **Erweitert:** CT-Nummer, Hostname, Speicher und Größe für System und Daten, Kerne, RAM, unprivilegiert, Netzwerk-Brücke, DHCP oder feste IP mit Gateway, Start mit Proxmox sowie das Datenlaufwerk (ja/nein, Größe, Speicher, Proxmox-Sicherung).

Danach legt es den Container an:
- Es nimmt Debian 12, unprivilegiert. Die Vorlage lädt es bei Bedarf.
- Es installiert Unforget aus dem neuesten Release und prüft dabei die SHA-256.
- Es richtet den Samba-Helfer ein. **Samba bleibt aus**; eingeschaltet wird es in Unforget unter Verwalten → Freigaben (siehe unten).
- Das Datenlaufwerk hängt es unter `/srv/nas` ein und übergibt es dem Dienst `unforget`, mit Schreibtest.

Am Ende stehen die Adresse `http://<IP>:8080`, der Einrichtungs-Code und die nächsten Schritte da.

- **Datenlaufwerk:** Es ist ein Proxmox-Einhängepunkt (`mp0`). Vergrößern geht im Proxmox-GUI: Container → Ressourcen → Einhängepunkt → Größe ändern. Unforget zeigt den neuen Platz sofort.
  - **Vorsicht:** Wer den Container löscht, löscht auch das Datenlaufwerk, außer es wird vorher abgehängt.
  - In der Proxmox-Sicherung (vzdump) ist es per Vorgabe **nicht** enthalten. Sichere die Fotos getrennt, z. B. mit ZFS-Snapshots oder einer zweiten Platte.
- **Was das Script nicht tut:** Es ändert keine bestehenden Container oder VMs, keine Speicher, kein Netz, keine Firewall und keine Sicherungs-Jobs. Ist die CT-Nummer belegt, bricht es ab, ohne etwas zu ändern. Bricht es mittendrin ab, entfernt es nur den Container, den es selbst eben angelegt hat.
- **Update:**
  - in der Proxmox-Shell: `bash unforget.sh update <CT-Nummer>`
  - im Container: `unforget-update`

  Beide holen die neueste Version und prüfen die SHA-256. Daten, Benutzer, Freigaben und Samba an/aus bleiben. Ist schon die neueste Version installiert, passiert nichts.
- **Nur anzeigen, was passieren würde:** `bash unforget.sh --dry-run`
- **Ohne Rückfragen** (z. B. für eigene Skripte): `UF_YES=1` plus Vorgaben wie `UF_CTID=120 UF_DATA_SIZE=1500 UF_RAM=8192`. Die Liste steht im Kopf des Scripts.

## Schnellweg: aus dem fertigen Paket (ohne Proxmox-Script)

Für Debian 12 auf x64, z. B. ein selbst angelegter Proxmox-LXC (Container anlegen wie unten in A.1, Foto-Ordner wie in A.2).

```
wget https://github.com/SkaFUU/Unforget-Releases/releases/latest/download/unforget-server-linux-x64.tar.gz
tar xzf unforget-server-linux-x64.tar.gz && cd unforget-server-*
sh install.sh            # nur Server
sh install.sh --nas-off  # oder: Server mit Samba-Helfer, Samba aus (einschalten in Verwalten → Freigaben)
sh install.sh --nas      # oder: dasselbe, Samba gleich an
```

Danach im Browser `http://<Server-Adresse>:8080` öffnen und weiter unter [Erste Schritte](#erste-schritte).
**Update:** neues Paket laden, entpacken, `sh install.sh` – Daten, Freigaben und Samba an/aus bleiben.

## A. Proxmox-LXC (Debian 12), aus dem Quellcode

1. **Container anlegen:** Debian-12-Vorlage, unprivilegiert, etwa 4 Kerne, 4–8 GB RAM, 20 GB oder mehr.
   Eine feste IP vergibst du per DHCP-Reservierung im Router.
2. **Foto-Ordner einhängen** (nur wenn gewünscht, auf dem Proxmox-Host):
   `pct set <ID> -mp0 /zpool/fotos,mp=/srv/fotos`
   Immer unter `/srv` einhängen. Bei unprivilegierten Containern muss der Benutzer `unforget` im Container die
   Dateien lesen und schreiben dürfen; wie das geht, steht unter
   [Freigaben nur unter /srv](#freigaben-nur-unter-srv).
3. **Bauen** (im Container): `apt install build-essential pkg-config curl git`, dann Rust über `rustup`. Danach:
   ```
   git clone <repo> /root/unforget && cd /root/unforget
   sh tools/pdfium/fetch-linux.sh
   sh tools/onnxruntime/fetch-linux.sh
   cd src-tauri && cargo build --release -p uf-server
   ```
   Zum Bauen braucht es außerdem `libssl-dev`.
   Für den Betrieb: `apt install ffmpeg libheif-examples` (Standbilder aus Videos, HEIC/AVIF von iPhones) und die
   richtige Zeitzone (`timedatectl set-timezone Europe/Vienna`). Sonst sind Aufnahmezeiten von Videos um die
   Zeitverschiebung versetzt.
4. **Installieren:**
   ```
   useradd --system --home-dir /var/lib/unforget unforget
   mkdir -p /opt/unforget/models /opt/unforget/pdfium /var/lib/unforget && chown unforget /var/lib/unforget
   cp src-tauri/target/release/unforget-server /opt/unforget/
   cp src-tauri/pdfium/libpdfium.so /opt/unforget/pdfium/
   cp -r src-tauri/onnxruntime /opt/unforget/
   cp -r ui licenses /opt/unforget/
   cp src-tauri/models/yunet.onnx src-tauri/models/sface.onnx /opt/unforget/models/
   cp server/unforget.service /etc/systemd/system/ && systemctl enable --now unforget
   ```
5. **Einrichtungs-Code:** `journalctl -u unforget | grep Einrichtungs-Code`

## B. Docker (ab 1.1.0: fertiges Image)

Fertiges Image `ghcr.io/skafuu/unforget` für **linux/amd64** und **linux/arm64** (z. B. Raspberry Pi 4/5 mit 64-Bit-System,
Synology/QNAP mit Docker). Alles ist drin: Gesichter, Texterkennung und Inhaltssuche, Videos (ffmpeg) und HEIC.
Voraussetzung: Docker mit Compose (`docker compose version`).

```
mkdir unforget && cd unforget
curl -fsSLO https://raw.githubusercontent.com/SkaFUU/Unforget/main/server/docker-compose.yml
curl -fsSL -o .env https://raw.githubusercontent.com/SkaFUU/Unforget/main/server/.env.example
nano .env                      # FOTOS=/pfad/zu/den/fotos eintragen, PUID/PGID prüfen
docker compose up -d
docker compose logs | grep Einrichtungs-Code
```

Danach im Browser `http://<Server-Adresse>:8080` öffnen und weiter unter [Erste Schritte](#erste-schritte). Den
Foto-Ordner fügst du dort als `/fotos` hinzu.

| In `.env` | Bedeutung |
|---|---|
| `FOTOS` | Ordner mit deinen Fotos am Rechner; im Container `/fotos` |
| `DATEN` | Datenordner (Datenbank, Vorschaubilder, Konto), Standard `./daten` – gehört in die Sicherung |
| `PUID`, `PGID` | Benutzer und Gruppe, unter denen Unforget läuft (Standard 1000) |
| `TZ` | Zeitzone, Standard `Europe/Vienna` (sonst sind Aufnahmezeiten von Videos versetzt) |
| `UNFORGET_VERSION` | feste Version statt der neuesten, z. B. `1.1.0` |

- **Rechte am Foto-Ordner:** Unforget läuft im Container als `PUID:PGID`. Dieser Benutzer muss die Fotos lesen
  können; zum Aufräumen, Umbenennen und Löschen auch schreiben. Am einfachsten setzt du `PUID`/`PGID` auf den Besitzer
  der Fotos (`id -u`, `id -g` bzw. `ls -n /pfad/zu/den/fotos`). Den Datenordner übergibt der Container beim Start
  selbst an diesen Benutzer.
- **`network_mode: host`** ist nötig, damit Handys den Server unter seiner echten Adresse finden und der Server
  Fernseher im Netz findet („Auf Fernseher zeigen“, ab 1.3). Ports: 8080 (Browser), 47833 (Handys) und – nur wenn
  eingeschaltet – 8443 (sichere Verbindung, siehe unten). Anderer HTTPS-Port: `UNFORGET_HTTPS_PORT` unter
  `environment:` setzen.
- **Healthcheck:** `docker compose ps` zeigt `healthy`, sobald der Server antwortet.
- **Update:** `docker compose pull && docker compose up -d` im Ordner mit `docker-compose.yml`. Der Datenordner
  bleibt. Der Knopf „Jetzt aktualisieren“ im Browser zeigt im Container nur diesen Befehl.
- **Von der Docker-Variante vor 1.1.0** (selbst gebaut mit `--build`, Daten in `server/data`): zuerst im alten
  Ordner `server/` den alten Container beenden: `docker compose down`. Dann neue `docker-compose.yml` und `.env` wie
  oben holen, in `.env` `DATEN=` auf den alten Ordner setzen (z. B. `DATEN=/pfad/zum/repo/server/data`), dann
  `docker compose up -d`. Konto, Bibliothek und Handys bleiben. Läuft der alte Container noch, wartet der neue und
  meldet in `docker compose logs`, dass Port 8080 belegt ist.
- **Foto-Ordner fehlt:** Gibt es den Ordner aus `FOTOS` nicht (oder steht noch der Platzhalter drin), startet der
  Container nicht und Docker meldet den fehlenden Pfad. `FOTOS` in `.env` richtig setzen und `docker compose up -d`.
- **Selbst bauen** (statt des fertigen Images), im Wurzelordner des Quellcodes:
  `docker build -f server/Dockerfile -t ghcr.io/skafuu/unforget:latest .` – danach wie oben `docker compose up -d`.
- Freigaben im Windows-Netz (Samba) gibt es im Container nicht; dafür das Proxmox-Script oder das Paket nehmen.

## Erste Schritte

1. **Anmelden:** Im Browser `http://<Server-Adresse>:8080` öffnen, den Einrichtungs-Code eingeben, einen Namen und ein
   Passwort wählen (mindestens 6 Zeichen; die Anzeige darunter empfiehlt, was ein starkes Passwort ausmacht). Dieser erste Benutzer ist Verwalter; weitere Benutzer legt er unter **Verwalten → Benutzer** an.
2. **Bibliothek:** Unter **Fotos → Alle Ordner → Ordner hinzufügen** die Foto-Ordner hinzufügen (z. B. `/srv/fotos`).
3. **Abgleich:** Unter **Einstellungen → Handy-Abgleich** das Zielordner-Feld setzen, dann **Handy verbinden …**. Am
   Handy „Mit PC verbinden“ und den Code scannen oder eingeben.
4. **Was übertragen wird:** In der Ansicht **Handys** wählst du in „Einfach“ oder „Erweitert“, was gesichert wird.
   Übertragen wird nur, was gewählt ist.
5. **Ohne Browser koppeln:** `unforget-server --pair` gibt den Einladungs-Code im Terminal aus. Mit Docker im Ordner
   mit `docker-compose.yml`:
   ```
   docker compose down
   docker compose run --rm unforget --pair    # Code am Handy eingeben, danach Strg+C
   docker compose up -d
   ```
   (Nicht `docker exec … --pair`: das startet einen zweiten Server neben dem laufenden.)

## Sichere Verbindung (HTTPS, ab 1.3)

Standardmäßig spricht der Browser mit dem Server über `http://` – im eigenen Netz in Ordnung, aber unverschlüsselt.
Unter **Einstellungen → Sichere Verbindung** schaltet der Verwalter HTTPS ein. Der Server legt dafür eine eigene,
lokale Zertifizierungsstelle an (10 Jahre gültig) und ein Server-Zertifikat für seine Namen und Adressen (2 Jahre,
erneuert sich selbst). Erreichbar ist er dann zusätzlich unter `https://<Server-Adresse>:8443`; `http://` bleibt.

- **Einmal je Gerät:** Auf jedem Gerät, das HTTPS nutzen soll, unter **Einstellungen → Sichere Verbindung** das
  Zertifikat herunterladen und installieren. Die Anleitung für Android, iPhone, Windows und Mac steht dort. Wer
  sichergehen will, vergleicht den angezeigten Fingerabdruck (SHA-256) mit dem auf einem schon eingerichteten Gerät.
- **Ausschalten** trennt offene HTTPS-Verbindungen sofort. Zertifikate bleiben im Datenordner (`https/`) und gelten
  beim Wiedereinschalten weiter.
- **Als App installieren:** Über HTTPS lässt sich die Oberfläche im Browser als App anlegen („Zum Startbildschirm“).
  Dabei wird nichts von deinen Fotos im Browser gespeichert.
- Nur im eigenen Netz bzw. über VPN – auch mit HTTPS keine Portfreigabe ins Internet.

## Auf Fernseher zeigen (Google Cast, ab 1.3)

Fotos und Videos lassen sich auf Fernseher mit Google Cast zeigen (Chromecast, Google TV, viele Smart-TVs): in der
großen Ansicht über **⋮ → Auf Fernseher zeigen …** oder für eine Auswahl über das Kontextmenü, auf Wunsch als
Diashow. Im Browser schickt der **Server** die Fotos an den Fernseher, in der App das Gerät selbst.

- Der Fernseher holt die Bilder über einen Link mit einem zufälligen Schlüssel, der nur 4 Stunden gilt und nur im
  eigenen Netz funktioniert. Bilder gehen höchstens in 3840 Pixeln (4K) hinüber. Dafür öffnet der Server Port
  47834 (der Fernseher verbindet sich dorthin); eine Firewall zwischen Fernseher und Server muss ihn durchlassen.
- **Videos** gehen unverändert hinüber, ohne Umwandeln. Was der Fernseher nicht abspielen kann (oft HEVC/H.265 bei
  älteren Chromecasts), meldet Unforget mit einem Hinweis und springt in der Diashow zum nächsten.
- Lautsprecher ohne Bildschirm (z. B. Nest Mini, AV-Receiver) erscheinen nicht in der Liste.
- Findet die Suche keinen Fernseher (Gäste-WLAN, getrennte Netze, Docker ohne `network_mode: host`), hilft
  **„TV-IP eingeben …“** mit der IP-Adresse aus den Netzwerk-Einstellungen des Fernsehers.

## Fernseher-App (Android TV / Google TV, ab 1.3)

Statt vom Handy aus zu „casten“ kann der Fernseher die Fotos auch selbst durchblättern – nur mit der Fernbedienung
(Steuerkreuz, OK, Zurück). Die App „Unforget TV“ zeigt Zuletzt, Ordner und Jahre, ein Raster je Ordner und eine
Vollbild-Ansicht mit Diashow (5, 10 oder 20 Sekunden; läuft im Kreis). OK zeigt Datum und Dateiname und hält an.

- **Server finden:** Beim ersten Start sucht die App im eigenen Netz (gleiches /24) nach Unforget-Servern auf
  Port 8080. Läuft der Server auf einem anderen Port oder in einem anderen Netz: **„Adresse eingeben“**.
- **Anmelden:** Der Fernseher zeigt einen 6-stelligen Code und einen QR-Code (10 Minuten gültig). Am Handy oder PC
  unter **Einstellungen → Konto → Fernseher anmelden** den Code eingeben oder den QR-Code scannen. Der Fernseher
  bekommt die Rechte des Kontos, das ihn angemeldet hat, und bleibt angemeldet. Dort steht auch die Liste der
  Fernseher, die sich einzeln abmelden lassen.
- **HTTPS:** Ist die sichere Verbindung eingeschaltet, zeigt die App beim Einrichten den Fingerabdruck der
  Zertifizierungsstelle. Stimmt er mit **Einstellungen → Sichere Verbindung** überein, merkt sich die App das
  Zertifikat und verbindet sich über Port 8443. Ein Zertifikat muss am Fernseher nicht installiert werden.
- **Server aus:** Die App meldet „Server nicht erreichbar“ mit **Erneut versuchen**; die Anmeldung bleibt erhalten.
- Ohne die App geht es auch im Browser des Fernsehers: `http://<Server-Adresse>:8080/tv`.
- Die Seite lädt Vorschaubilder sparsam (höchstens 3 gleichzeitig) und in der Diashow nur das nächste Bild vorab.

## Freigaben im Windows-Netz (NAS, ab 0.4, nur LXC/Debian)

Unforget kann Ordner unter `/srv` als Samba-Freigaben anbieten – mit Benutzern, Rechten, Papierkorb und Speicheranzeige.
Festplatten, RAID/ZFS und System-Updates bleiben bei Proxmox bzw. deinem NAS.

> **Freigaben nur unter `/srv`.** Der Unforget-Dienst ist abgeschottet und darf nur in `/var/lib/unforget` und
> `/srv` schreiben (`ReadWritePaths` in `server/unforget.service`). Eine Freigabe muss deshalb **unter** `/srv`
> liegen, z. B. `/srv/Familie` oder `/srv/nas/Anna` – nicht `/srv` selbst, nicht `/mnt/…`, `/media/…` oder
> `/home/…`, auch nicht über eine Verknüpfung dorthin. Andere Laufwerke oder Datasets hängst du **unter `/srv/…`
> ein**. Die Oberfläche weist andere Ordner ab, mit dem Hinweis auf diesen Abschnitt.

### Freigaben nur unter /srv

**Beispiel Proxmox:** unprivilegierter LXC 107, ZFS-Pool `zpool`, Freigaben sollen auf einem eigenen Dataset liegen.

1. **Dataset anlegen** (auf dem Proxmox-Host):
   ```
   zfs create zpool/nas
   ```
2. **UID von `unforget` im Container nachsehen:**
   ```
   pct exec <CT> -- id unforget        # z. B. uid=999(unforget) gid=996(unforget)
   ```
   UID und GID sind oft verschieden – im Folgenden beide aus dieser Ausgabe nehmen.
3. **Besitz auf dem Host setzen.** Ein unprivilegierter Container verschiebt alle IDs um 100000: UID 999 im Container
   ist am Host 100999, GID 996 ist 100996. Diesen beiden gehört das Dataset:
   ```
   chown 100999:100996 /zpool/nas
   chmod 2775 /zpool/nas
   ```
   Mehr ist nicht nötig. Alle Dateien gehören dem Dienst `unforget`, auch was im Explorer gespeichert wird (Samba:
   `force user`). Die Samba-Benutzer besitzen selbst keine Dateien; wer was darf, regelt Unforget.
4. **Einhängen** (Container dafür kurz stoppen, wenn er läuft):
   ```
   pct set 107 -mp1 /zpool/nas,mp=/srv/nas
   pct reboot 107
   ```
   Danach legst du in Unforget Freigaben wie `/srv/nas/Familie` oder `/srv/nas/Anna` an; fehlende Ordner legt Unforget
   selbst an.
5. **Prüfen** (darf keinen Fehler melden):
   ```
   pct exec <CT> -- runuser -u unforget -- sh -c 'touch /srv/nas/.probe && rm /srv/nas/.probe && echo ok'
   ```
   Kommt `Permission denied`, stimmt der Besitz am Host nicht (Schritt 3). Oft wurde 999 statt 100999 gesetzt oder die GID vergessen.

**Dieselbe UID am Host wie im Container** (nur nötig, wenn auch am Host andere Dienste mit derselben UID schreiben):
statt Schritt 3 UID 999 und GID 996 durchreichen. In `/etc/pve/lxc/107.conf`:
```
lxc.idmap: u 0 100000 999
lxc.idmap: u 999 999 1
lxc.idmap: u 1000 101000 64536
lxc.idmap: g 0 100000 996
lxc.idmap: g 996 996 1
lxc.idmap: g 997 100997 64539
```
Dazu `root:999:1` in `/etc/subuid` und `root:996:1` in `/etc/subgid`, dann `chown 999:996 /zpool/nas` und den
Container neu starten. Dateien, die der Container vorher angelegt hat, gehören danach noch 100999 – einmal umstellen
mit `chown -R 999:996 /zpool/nas`. Die Bereiche müssen lückenlos 0–65535 abdecken; bei anderen IDs die Zahlen
entsprechend anpassen.

**Sicherung:** Eingehängte Host-Ordner (`mp1: /zpool/nas,…`) sind **nicht** in der Proxmox-Sicherung des Containers
(vzdump). Sichere das Dataset selbst, z. B. mit ZFS-Snapshots und `zfs send`.

**Privilegierter Container oder eigener Linux-Rechner:** Die IDs sind nicht verschoben. `chown unforget:unforget` auf den
eingehängten Ordner genügt, die Regel „unter `/srv`“ gilt genauso.

### Einrichten

1. **Einmal einrichten** (als root im Container, im Repo-Ordner, nach `cargo build --release -p uf-server`):
   `sh server/install-nas.sh` – installiert Samba und wsdd, ergänzt `/etc/samba/smb.conf` um die Zeile
   `include = /etc/samba/unforget.conf`, entfernt ab 1.0 die Debian-Abschnitte `[homes]`, `[printers]`, `[print$]` (keine
   Drucker: `load printers = no`, `disable spoolss = yes`; das Original bleibt als `smb.conf.vor-unforget`) und richtet den kleinen Helfer `unforget-nas` ein (eigener Dienst hinter
   `/run/unforget-nas.sock`; nur er ändert Samba, der Unforget-Dienst selbst bleibt abgeschottet).
   Danach `cp server/unforget.service /etc/systemd/system/ && systemctl daemon-reload && systemctl restart unforget`
   (der Dienst darf jetzt unter `/srv` schreiben).
   Ab 0.4.1 geht auch `sh server/install-nas.sh --off`: dann ist Samba danach aus. Ein erneuter Aufruf (Update) ändert an/aus
   nicht mehr.
2. **Im Windows-Netz anbieten (ab 0.4.1):** Verwalten → Freigaben, Schalter „Im Windows-Netz anbieten (Samba)“, nur für Verwalter.
   - **Ein** startet Samba und wsdd und richtet beides für jeden Start ein.
   - **Aus** stoppt beides. `unforget.conf`, Samba-Benutzer, Freigaben und Rechte bleiben und sind weiter in Unforget verwaltbar; aus dem Windows-Explorer ist dann nichts erreichbar.

   Geschaltet wird nur über den Helfer `unforget-nas`, der Unforget-Dienst bleibt abgeschottet.
   - Installationen mit `--nas` aus 0.4.0 bleiben eingeschaltet.
   - Ohne Helfer (Docker, Handinstallation ohne `--nas`) zeigt die Oberfläche den Hinweis „Samba ist auf diesem Server nicht eingerichtet“.
   **Datenlaufwerk (ab 0.4.2):** Ist unter `/srv` ein eigenes Laufwerk eingehängt (z. B. `/srv/nas` vom Proxmox-Script),
   schlägt „Neue Freigabe“ `/srv/nas/<Name>` vor; der Ordner ist unter „Erweitert“ änderbar. Dialog und Liste zeigen,
   wo ein Ordner liegt und wie viel dort frei ist („Datenlaufwerk · 1,5 TB frei“ / „Systemplatte · 31 GB frei“). Läge
   eine Freigabe auf der Systemplatte, warnt Unforget gelb und fragt nach. Den Ordner einer Freigabe wechselt man
   unter „Ändern …“; ist der alte Ordner leer, verschwindet er, sonst bleiben die Dateien dort. Beim Entfernen fragt
   Unforget „Auch aus der Bibliothek entfernen?“; ein leerer Ordner wird mitgelöscht.
   **Benutzer umbenennen (ab 0.4.2):** Verwalten → Benutzer → ⋯ → „Umbenennen …“ (auch sich selbst). Anmelde- und
   Explorer-Name wechseln; Rechte, eigene Freigabe, Handys und Anmeldungen bleiben. Mit dem Passwort des Benutzers im
   Dialog gilt der neue Name sofort im Explorer, sonst nach der nächsten Anmeldung im Browser.
3. **Freigaben und Benutzer** legt der Verwalter in der Browser-Oberfläche an (**Verwalten → Freigaben / Benutzer**).
   Das Unforget-Passwort ist zugleich das Passwort im Windows-Explorer. Benutzer aus 0.3 bekommen es beim nächsten
   Anmelden.
4. **Sicher eingestellt:** mindestens SMB2, kein Gastzugang, nur Benutzer aus Unforget. Alle Dateien gehören dem
   Dienst `unforget`; wer was darf, regeln Unforget und Samba mit derselben Liste. Gelöschtes landet im Ordner
   `.unforget-papierkorb` der Freigabe und wird nach 30 Tagen geleert.
5. **Im Explorer:** `\\<Server-Adresse>\<Freigabe>` bzw. unter „Netzwerk“. Anmelden mit dem Unforget-Namen
   (klein geschrieben, ohne Leer- und Sonderzeichen – steht in Unforget unter Benutzer) und dem Passwort.
6. **Eingehängte Laufwerke/Datasets:** siehe [Freigaben nur unter /srv](#freigaben-nur-unter-srv) (Proxmox-Beispiel,
   UID-Zuordnung, Prüfen).
   **Vorgängerversionen (ab 1.2):** Liegt die Freigabe auf einem ZFS-Dataset mit Snapshots von sanoid
   (`autosnap_…`), zeigt der Explorer sie unter Rechtsklick → Eigenschaften → Vorgängerversionen. Einschalten je
   Freigabe unter „Vorgängerversionen“; Unforget zeigt dort, wie viele Snapshots es findet. Hinweis zur Uhrzeit:
   sanoid benennt Snapshots in Ortszeit, der Explorer zeigt sie dann um +1 h (Winter) bzw. +2 h (Sommer) verschoben.
   Wer genaue Zeiten will, lässt sanoid mit `TZ=UTC` laufen (am Host, nicht Teil von Unforget).
7. **Nur eine Instanz verwaltet Samba.** `/etc/samba/unforget.conf` gibt es nur einmal. Die erste Unforget-Instanz,
   die eine Freigabe oder einen Benutzer speichert, wird Besitzer (`/etc/samba/unforget.owner`, ihr Datenordner); jede
   weitere wird mit einer Meldung abgewiesen, statt die Freigaben der ersten zu löschen. Weitere Instanzen (z. B. zum
   Ausprobieren) startest du mit `--no-samba`. Zieht der Datenordner um: als root `/opt/unforget/unforget-nas release`,
   danach übernimmt die Instanz, die als Nächste speichert.

## Windows-App mit dem Server verbinden (ab 0.4)

- **Einstellungen → Server** in der Windows-App: Adresse eintragen (z. B. `192.168.1.20:8080`), **Prüfen**, dann
  **Im Fenster öffnen**. Der Server öffnet sich in einem eigenen Fenster (Anmeldung wie im Browser). Oben links
  wechselst du mit **Dieser PC · Server**. „Dieser PC“ bleibt unverändert; das Server-Fenster hat keinen Zugriff auf
  die App am PC.
- **Bibliothek auf den Server umziehen** (einmal): mit dem eigenen Konto anmelden, Bibliotheksordner wählen. Die
  Dateien kommen in die eigene Freigabe (je Ordner ein Unterordner), geprüft mit Prüfsumme. Wenn der Server sie
  eingelesen hat, kommen Namen und Personen, Alben, Favoriten (persönlich), Dokument-Angaben und Datumskorrekturen
  mit. Am PC bleibt alles, nichts wird gelöscht. Abgebrochen? **Weiter …** setzt fort; was schon da ist, wird
  übersprungen. Einen laufenden Abgleich PC ⇄ Server gibt es nicht.
- Voraussetzung: Der Benutzer hat eine **eigene Freigabe** (legt der Verwalter unter Benutzer an).

## Sicherung und Update

- **Sichern:** `/var/lib/unforget` (Datenbank, Vorschaubilder, Benutzer) gehört in die Sicherung. Die Fotos selbst
  sicherst du wie bisher.
- **Update:**
  - Mit dem Proxmox-Script angelegt: `unforget-update` im Container oder `bash unforget.sh update <CT-Nummer>` am Host.
  - Aus dem Paket: neues Paket, `sh install.sh`.
  - Docker: `docker compose pull && docker compose up -d`.
  - Aus dem Quellcode: neu bauen und den Dienst neu starten.

  Der Server sucht nicht selbst nach Updates.
- **Passwort vergessen:** `server-auth.json` im Datenordner löschen und den Dienst neu starten. Danach gilt ein neuer
  Einrichtungs-Code. Mit Docker im Ordner mit `docker-compose.yml` (Datenordner = `DATEN`, Standard `./daten`):
  ```
  sudo rm ./daten/server-auth.json
  docker compose restart
  docker compose logs --since 5m | grep Einrichtungs-Code
  ```
