// Erzeugt die Start- und Server-Seite der Website (DE/EN) nach store/web/: de.html, index.html, server-de.html, server.html.
//   node store/web-src/build.mjs
// Bilder: img/<lang>/<name>-<hell|dunkel>.<webp|jpg> (tools/play-shots/webshot.mjs, hero.mjs, servershot – nur Testdaten).
// Texte nur mit dem Code abgeglichene Aussagen; keine fremden Markennamen.
import fs from 'node:fs';
import path from 'node:path';

const root = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/(\w:)/, '$1')), '..', 'web');
const V = '1.2.10';
const APK_V = '1.2.7'; // APK/Play nicht in jedem Release neu: eigene Version fuer den APK-Link
const SHA = 'bf29353887f0519f37bb7c43fb2a8d7971c6acbd8800c1ed4f26da5679ffff5c';
const REL = `https://github.com/SkaFUU/Unforget/releases/download/v${V}`;
const SITE = 'https://skafuu.github.io/Unforget/';
const DL = { win: `${REL}/Unforget-Setup-${V}.exe`, apk: `https://github.com/SkaFUU/Unforget/releases/download/v${APK_V}/Unforget-${APK_V}-arm64.apk`, srv: `${REL}/unforget-server-linux-x64.tar.gz` };
const SIZE = { d: [1280, 800], s: [1280, 800], p: [648, 1440], hero: [1600, 1000] };
// Proxmox-Script (proxmox/unforget.sh im öffentlichen Repo; die alte Adresse unter Unforget-Releases leitet GitHub weiter)
const PX_URL = 'https://raw.githubusercontent.com/SkaFUU/Unforget/main/proxmox/unforget.sh';
const PX_CMD = `bash -c "$(curl -fsSL ${PX_URL})"`;
const PX_LOOK = `curl -fsSLO ${PX_URL}\nless unforget.sh\nbash unforget.sh`;
// Docker (A9, ab 1.1.0): fertiges Image ghcr.io/skafuu/unforget, Compose-Datei und .env-Vorlage aus dem öffentlichen Repo
const DK_RAW = 'https://raw.githubusercontent.com/SkaFUU/Unforget/main/server';
const DK_CMD = `mkdir unforget && cd unforget\ncurl -fsSLO ${DK_RAW}/docker-compose.yml\ncurl -fsSL -o .env ${DK_RAW}/.env.example\nnano .env          # FOTOS=/pfad/zu/den/fotos, PUID/PGID\ndocker compose up -d\ndocker compose logs | grep Einrichtungs-Code`;

// ======== PLAY-LINK-SCHALTER ========
// Leer = „APK · Play Store folgt“. Erst wenn Unforget in Google Play LIVE ist, hier den Store-Link eintragen
// (https://play.google.com/store/apps/details?id=com.skafuu.unforget) und neu erzeugen. Dann zeigen Website (Start- und
// Server-Seite, DE/EN) und README (store/releases-readme*.md) den Play-Knopf; die APK bleibt als Nebenlink.
// Ausprobieren ohne Umschalten: node store/web-src/build.mjs --play-url <url> --out <ordner>  (schreibt nur in <ordner>)
const PLAY_URL_SETTING = 'https://play.google.com/store/apps/details?id=com.skafuu.unforget';
const argv = process.argv.slice(2), arg = k => { const i = argv.indexOf(k); return i >= 0 ? argv[i + 1] : undefined; };
const PLAY_URL = arg('--play-url') ?? PLAY_URL_SETTING;
const OUT = arg('--out') ? path.resolve(arg('--out')) : root;

const ICON = {
  win: '<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M3 5.5 10.5 4.4v7.1H3zM11.5 4.3 21 3v8.5h-9.5zM3 12.5h7.5v7.1L3 18.5zM11.5 12.5H21V21l-9.5-1.3z"/></svg>',
  android: '<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M6 9h12v8a1 1 0 0 1-1 1h-1v3h-2v-3h-4v3H8v-3H7a1 1 0 0 1-1-1zM4 9h1v7H4a1 1 0 0 1-1-1v-5a1 1 0 0 1 1-1zm15 0h1a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-1zM7.3 3.6l.9-.5 1.2 2A6 6 0 0 1 12 4.5a6 6 0 0 1 2.6.6l1.2-2 .9.5-1.2 2A5 5 0 0 1 18 8H6a5 5 0 0 1 2.5-2.4zM9.5 6.5a.6.6 0 1 0 0 1.2.6.6 0 0 0 0-1.2zm5 0a.6.6 0 1 0 0 1.2.6.6 0 0 0 0-1.2z"/></svg>',
  linux: '<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M4 4h16a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1zm0 9h16a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-5a1 1 0 0 1 1-1zm2-6v2h2V7zm0 9v2h2v-2z"/></svg>',
};

// Bild hell/dunkel, WebP mit JPEG-Ersatz
function pic(lang, name, alt, { eager = false } = {}) {
  const [w, h] = SIZE[name.startsWith('hero') ? 'hero' : name[0]];
  const b = `img/${lang}/${name}`;
  return `<picture><source media="(prefers-color-scheme: dark)" type="image/webp" srcset="${b}-dunkel.webp?v=${V}"><source media="(prefers-color-scheme: dark)" srcset="${b}-dunkel.jpg?v=${V}">` +
    `<source type="image/webp" srcset="${b}-hell.webp?v=${V}"><img src="${b}-hell.jpg?v=${V}" alt="${alt}" width="${w}" height="${h}" ${eager ? 'fetchpriority="high"' : 'loading="lazy"'} decoding="async"></picture>`;
}
const btn = (os, href, label, small, main = false) => `<a class="btn${main ? ' main' : ''}" data-os="${os}" href="${href}">${ICON[os === 'linux' && href.endsWith('.gz') ? 'linux' : os]}<span>${label}<small>${small}</small></span></a>`;
const esc = s => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');

// ---------------------------------------------------------------- Texte
const T = {
  de: {
    file: 'de.html', srvFile: 'server-de.html', guideFile: 'anleitung.html', other: 'index.html?en', otherSrv: 'server.html', otherGuide: 'guide.html', otherLabel: 'EN', guideNav: 'Anleitung',
    title: 'Unforget – Fotos, Videos und Dokumente an einem Ort, ohne Cloud',
    desc: 'Deine Fotos, Videos und Dokumente an einem Ort – auf Handy, PC und eigenem Server. Ohne Cloud. Galerie, Dokumente, Dateien und automatisches Sichern aufs eigene Gerät, kostenlos.',
    skip: 'Zum Inhalt springen', nav: { tour: 'Rundgang', security: 'Sicherheit', roadmap: 'Roadmap', server: 'Unforget Server' },
    kicker: 'Kostenlos · ohne Cloud · Android, Windows, Linux',
    h1: 'Deine Fotos und Dateien.<br><span>Ordnen. Sichern. Finden.</span>',
    lead: 'Deine Fotos, Videos und Dokumente an einem Ort – auf Handy, PC und eigenem Server. Ohne Cloud.',
    b: { win: ['Windows', `Version ${V} · Windows 10/11`], apk: ['Android', `APK ${APK_V} · Play Store folgt`], srv: ['Linux-Server / NAS', `Version ${V} · Debian 12`] },
    hint: 'Passend zu deinem Gerät vorne – alle anderen gleich daneben.',
    heroAlt: 'Unforget am PC und am Handy: Fotos nach Monaten (Testbilder)',
    chips: ['Fotos', 'Videos', 'Bewegte Fotos', 'Dokumente', 'PDF', 'Text', 'Netzlaufwerk', 'NAS'],
    tourH: 'Einmal durch. <b>Alles bei dir.</b>', tourI: 'Galerie, Dokumente, Dateien und Sichern in einer App – am Handy, am PC und auf deinem Server.',
    tour: [
      ['d-alben', 'Galerie', 'Zeitleiste, Karte, Alben. <b>Von selbst geordnet.</b>', 'Fotos und Videos nach Tag, Monat oder Jahr – flüssig auch bei zehntausenden Bildern. Alben für Urlaube und Ausflüge entstehen aus Datum und Ort.',
        ['<b>Bearbeiten ohne Risiko.</b> Zuschneiden, drehen, geraderichten – das Original ist zurückholbar.', '<b>Personen.</b> Gesichter erkennt dein PC oder Server; die Namen kommen mit dem Abgleich aufs Handy.'], 'Automatische Alben für Urlaub und Ausflug (Testbilder)'],
      ['p-bewegt', 'Bewegte Fotos', 'Bewegte Fotos. <b>Spielen ab.</b>', 'Bewegte Fotos spielen beim Ansehen kurz ab – am Handy, am PC und im Browser des Servers.',
        ['<b>Gängige Formate.</b> Pixel (auch ältere), Samsung und iPhone-Live-Photos.', '<b>Original bleibt.</b> Unforget liest das Video nur aus der Datei, geändert wird nichts.'], 'Bewegtes Foto im Vollbild am Handy (Testbild)'],
      ['d-suche', 'Suche', 'Finden, was auf dem Bild ist. <b>In vielen Sprachen.</b>', 'Suche nach „Gletscher“, „Hund“ oder „Geburtstagstorte“ – dazu nach Namen, Orten, Zeitraum, Kamera und Album.',
        ['<b>Gerechnet bei dir.</b> Kein Bild verlässt dafür dein Gerät.', '<b>Am PC und Server eingebaut.</b> Am Handy gibt es die Inhaltssuche als Zusatzpaket zum Herunterladen.'], 'Suche nach „Gletscher“ findet passende Bilder (Testbilder)'],
      ['p-dokumente', 'Dokumente', 'Rechnungen und Belege. <b>Fristen im Blick.</b>', 'Unforget erkennt Art, Datum, Betrag und Absender und zeigt, was demnächst fällig ist – Zahlungen und ablaufende Garantien.',
        ['<b>Volltextsuche.</b> In PDF, Word und Excel – in Scans und Fotos von Belegen per Texterkennung (am Handy als Zusatzpaket).', '<b>Deine Korrektur gilt.</b> Alles lässt sich von Hand richtigstellen.'], 'Dokumentliste mit Rechnungen, Kassenbons und Garantien (erfundene Beispiele)'],
      ['d-dateien', 'Dateien & Speicher', 'Alle Dateien. <b>Und Platz am Handy.</b>', 'Ordner anlegen, kopieren, verschieben, Papierkorb – Fotos, Videos, PDF und Text direkt ansehen, mit Vorschaubildern; Textdateien bearbeiten.',
        ['<b>Platz schaffen.</b> Entfernt vom Handy nur, was nachweislich auf deinem PC oder Server liegt – 30 Tage im Papierkorb zurückholbar.', '<b>Netzlaufwerk und PC als Ort.</b> NAS oder Windows-Freigabe einbinden; dein PC oder Server erscheint als eigener Ort.'], 'Dateien am PC: Ordner mit Fotos und Video (Testdaten)'],
      ['d-handys', 'Sichern', 'Aufs eigene Gerät. <b>Von selbst.</b>', 'QR-Code scannen, fertig: Neue Fotos und die Ordner, die du wählst, gehen im Hintergrund auf deinen PC oder Server – standardmäßig nur im WLAN.',
        ['<b>Direkt und verschlüsselt.</b> Von Gerät zu Gerät im eigenen Netz, ohne Server von uns.', '<b>Alle Dateiarten.</b> Nicht nur Fotos; Namen, Alben und Favoriten gleichen sich in beide Richtungen ab.'], 'Handy verbinden: QR-Code am PC'],
      ['s-fotos', 'Unforget Server', 'Für NAS und Linux. <b>Für die ganze Familie.</b>', 'Ein Benutzer je Person, Freigaben im Windows-Explorer – Gesichter, Inhalte und Texte rechnet der Server. Bedient im Browser oder mit der Windows-App.',
        ['<b>Läuft ohne PC.</b> Die Handys sichern direkt auf den Server.', '<b>Nur im eigenen Netz.</b> Von unterwegs über dein eigenes VPN.'], 'Unforget Server im Browser: Fotos nach Monaten (Testbilder)', 'Zum Unforget Server →'],
    ],
    howH: 'So funktioniert’s', how: [
      ['Handy-App installieren.', 'Unforget für Android – Galerie, Dokumente und Dateien gehen sofort, auch ganz ohne PC.'],
      ['PC oder Server dazu.', 'Unforget für Windows installieren – oder den Unforget Server auf deinem Linux-Rechner bzw. NAS.'],
      ['Koppeln.', 'Am Handy „Sichern“ öffnen und den QR-Code am PC oder Server scannen. Ab jetzt sichert dein Handy von selbst.']],
    secH: 'Deine Daten. <b>Dein Zuhause.</b>', secI: 'Was wo liegt, was nie das Haus verlässt – und wo die Grenzen sind.',
    sec: [
      ['Was wo liegt', 'Fotos bleiben am Handy, wo sie sind. Gesicherte Kopien liegen auf deinem PC oder Server im Ordner, den du wählst. Datenbank und Vorschaubilder liegen auf dem jeweiligen Gerät.'],
      ['Was nie das Haus verlässt', 'Fotos, Dokumente, Gesichtsmerkmale und Namen gehen nur zwischen deinen gekoppelten Geräten – Ende-zu-Ende verschlüsselt (ChaCha20-Poly1305). Kein Konto bei uns, keine Werbung, keine Analyse.'],
      ['Internet nur auf Wunsch', 'Kartenhintergrund, Ortsnamen und Zusatzpakete brauchen Internet – gekennzeichnet und anfangs aus. Am PC fragt Unforget einmal, ob es nach Updates suchen darf.'],
      ['Server mit Grenzen', 'Der Unforget Server antwortet nur Adressen aus dem eigenen Netz oder VPN. Passwörter speichert er nur als Prüfwert (argon2); Freigaben haben Rechte je Benutzer.']],
    limH: 'Ehrlich gesagt', lim: [
      '<b>Ohne Kopplung keine Sicherung.</b> Solange das Handy nicht mit PC oder Server verbunden ist, liegt alles nur am Handy.',
      '<b>Gesichter nur auf PC oder Server.</b> Das Handy erkennt keine Gesichter; es bekommt die Namen über den Abgleich.',
      '<b>Gesichert wird im eigenen Netz.</b> Standardmäßig nur im WLAN – was unterwegs entsteht, kommt, sobald du daheim bist.',
      '<b>Keine zweite Kopie von selbst.</b> Unforget sichert das Handy; PC oder Server sicherst du zusätzlich selbst (z. B. externe Platte, Snapshots).',
      '<b>Kein Zugriff von unterwegs eingebaut.</b> Nur über dein eigenes VPN.'],
    roadH: 'Jetzt da. <b>Als Nächstes.</b>', roadI: 'Was es heute gibt und was geplant ist. „Später“ sind Ideen ohne Termin – keine Zusage.',
    road: [
      ['Jetzt da', `Version ${V}`, ['Galerie mit bewegten Fotos, Karte und Alben', 'Dokumente mit Art, Betrag und Fristen', 'Dateien mit Betrachter, Textbearbeitung und „Platz schaffen“', 'Doppelte Dateien finden und aufräumen (PC und Server)','Sichern auf PC oder Server, im eigenen WLAN', 'Unforget Server mit Benutzern und Freigaben', 'Videos wie gewohnt: Doppeltippen springt, lang drücken spult', 'Anleitung Schritt für Schritt']],
      ['Als Nächstes', 'geplant', ['Unforget im Google Play Store', 'Word- und Excel-Dateien direkt ansehen', 'Feinschliff an Bedienung und Darstellung']],
      ['Später', 'Ideen, ohne Termin', ['Zugriff von unterwegs ohne eigenes VPN', 'Offline-Ordner am Handy', 'Aufräumen: überflüssige Dateien', 'Abgleich zwischen PC und Server']]],
    cmpH: 'Unforget im Vergleich', cmpHead: ['Unforget', 'Cloud-Fotodienst', 'NAS-Foto-App', 'Dateimanager-App'],
    cmp: [['Cloud nötig', 'Nein', 'Ja', 'Nein', 'Nein'], ['Dokumente erkennen (Art, Betrag, Fristen)', 'Ja', 'Selten', 'Selten', 'Nein'], ['Speicher am Handy freiräumen', 'Ja – nur was gesichert ist', 'Ja', 'Teils', 'Von Hand'],
      ['Eigener Server', 'Ja – PC, Linux-Server oder NAS mit Linux', 'Nein', 'Ja – NAS des Herstellers', 'Nein'], ['Kosten', 'Kostenlos, ohne Abo', 'Meist Abo ab einer Speichergröße', 'Kauf des NAS', 'Meist kostenlos']],
    cmpNote: 'Typische Angaben für solche Dienste und Apps – im Einzelfall verschieden.',
    faqH: 'Häufige Fragen', faq: [
      ['Brauche ich einen PC?', 'Nein. Galerie, Dokumente und Dateien funktionieren am Handy allein. Zum Sichern und für „Platz schaffen“ brauchst du einen PC mit Windows oder einen Linux-Server bzw. ein NAS mit Linux-Containern, auf dem Unforget läuft.'],
      ['Wo liegen meine Fotos?', 'Am Handy bleiben sie, wo sie sind – Unforget verschiebt nichts ungefragt. Gesicherte Kopien liegen auf deinem PC oder Server im Ordner, den du dort als Ziel wählst. Nichts liegt bei uns oder in einer Cloud.'],
      ['Was passiert beim Handywechsel?', 'Unforget aufs neue Handy, mit demselben PC oder Server koppeln. Namen, Alben und Favoriten kommen mit dem Abgleich; deine gesicherten Fotos und Dateien holst du in „Dateien“ vom PC oder Server zurück aufs Handy, wenn du sie dort haben willst.'],
      ['Was kostet Unforget?', 'Nichts. Unforget ist kostenlos – Handy-App, Windows-App und Server – ohne Abo, ohne Werbung, ohne In-App-Käufe. Speicherplatz brauchst du nur auf deinen eigenen Geräten.'],
      ['Was kann das Handy allein?', 'Galerie mit bewegten Fotos, Karte, Alben und Bearbeiten; Dokumente mit Art, Betrag und Fristen und Volltextsuche; alle Dateien ansehen, ordnen und Text bearbeiten; Netzlaufwerke einbinden. Inhaltssuche und Texterkennung in Fotos gibt es am Handy als Zusatzpaket zum Herunterladen. Gesichter erkennt nur der PC oder Server.']],
    dlH: 'Herunterladen',
    dlWin: `<li><a href="${DL.win}"><b>Unforget-Setup-${V}.exe</b></a> laden (rund 315 MB) und starten. Alle Versionen: <a href="https://github.com/SkaFUU/Unforget/releases/latest">Releases</a> – dort „Setup“ nehmen, nicht „Update“.</li><li>Beim ersten Start zeigt Windows evtl. „Der Computer wurde durch Windows geschützt“ (die App ist neu): <b>Weitere Informationen → Trotzdem ausführen</b>.</li>`,
    dlApk: `<a href="${DL.apk}"><b>Unforget-${APK_V}-arm64.apk</b></a> (rund 66 MB, Android 7 oder neuer, 64 Bit) am Handy laden, öffnen und die Installation aus dieser Quelle erlauben. Die APK ist mit demselben Schlüssel signiert wie die kommende Play-Version – du kannst später einfach wechseln.`,
    dlSrv: `<a href="${DL.srv}"><b>unforget-server-linux-x64.tar.gz</b></a> (Version ${V}, Debian 12, x64) – Installation: <a href="server-de.html#install">Unforget Server</a>.`,
    advanced: 'Für Fortgeschrittene: Fotos und Dokumente nach Muster umbenennen und einsortieren, Dokumente eines Zeitraums als Ordner oder ZIP exportieren, Regeln je Ordner – alles mit Vorschau und Rückgängig.',
    foot: `<a href="anleitung.html">Anleitung</a><a href="https://www.mt-automation.at/unforget/datenschutz/">Datenschutz</a><a href="https://www.mt-automation.at/unforget/nutzungsbedingungen/">Nutzungsbedingungen</a><a href="https://www.mt-automation.at/impressum.html">Impressum</a><a href="mailto:support@mt-automation.at">support@mt-automation.at</a><br><a href="https://www.mt-automation.at/">MT-Automation</a>, Rauchenwarth, Österreich`,
    copy: 'Kopieren', copied: 'Kopiert ✓',
    // Server-Seite
    s: {
      title: 'Unforget Server – für NAS und Linux, ohne Cloud',
      desc: 'Der Unforget Server für deinen Linux-Rechner, Proxmox oder ein NAS mit Linux-Containern: Fotos, Videos und Dokumente der ganzen Familie an einem Ort, ein Benutzer je Person, Freigaben im Windows-Explorer – ohne Cloud.',
      nav: { tour: 'Rundgang', install: 'Installieren', security: 'Sicherheit', home: 'Startseite' },
      kicker: 'Kostenlos · ohne Cloud · Debian 12 · Proxmox · Docker · NAS mit Linux',
      h1: 'Unforget Server.<br><span>Für NAS und Linux.</span>',
      lead: 'Deine Fotos, Videos und Dokumente an einem Ort – auf Handy, PC und eigenem Server. Ohne Cloud. Für die ganze Familie, mit eigenen Benutzern und Freigaben.',
      b: { srv: ['Linux-Server', `Version ${V} · Debian 12 · x64`], apk: ['Android', `APK ${APK_V} · Play Store folgt`], win: ['Windows', `Version ${V} · Windows 10/11`] },
      heroAlt: 'Unforget Server im Browser: Fotos nach Monaten (Testbilder)',
      chips: ['Benutzer', 'Freigaben', 'Windows-Explorer', 'Browser', 'Gesichter', 'Inhaltssuche', 'Texterkennung', 'Proxmox'],
      tourH: 'Ein Server. <b>Die ganze Familie.</b>', tourI: 'Der Unforget Server übernimmt, was sonst der PC macht – und bringt Benutzer und Freigaben mit.',
      tour: [
        ['s-benutzer', 'Benutzer & Freigaben', 'Ein Benutzer je Person. <b>Freigaben mit Rechten.</b>', 'Jede Person sichert ihr Handy auf den Server und sieht ihre eigenen Fotos. Gemeinsames teilt ihr über Freigaben – auch als Netzlaufwerk im Windows-Explorer, mit demselben Passwort.',
          ['<b>Lesen oder schreiben.</b> Rechte je Freigabe und Benutzer, mit Papierkorb.', '<b>Im Windows-Netz nur, wenn du willst.</b> Samba schaltest du in Unforget unter Verwalten → Freigaben ein und aus – Benutzer und Rechte bleiben.'], 'Benutzer am Server: zwei Testbenutzer'],
        ['d-suche', 'Der Server rechnet', 'Gesichter, Inhalte, Texte. <b>Auch nachts.</b>', 'Gesichtserkennung, Inhaltssuche und Texterkennung laufen auf dem Server – ohne dass ein PC laufen muss.',
          ['<b>Im Browser oder mit der App.</b> Anmeldung im Browser oder Unforget für Windows mit dem Umschalter „Dieser PC · Server“.', '<b>Umzug vom PC.</b> Eine bestehende Bibliothek ziehst du mit Namen und Alben auf den Server um.'], 'Suche nach „Gletscher“ (Testbilder)'],
        ['d-dateien', 'Dateien', 'Dateien des Servers. <b>Direkt ansehen.</b>', 'Fotos, Videos, PDF und Text in den Ordnern des Servers ansehen, mit Vorschaubildern – im Browser, in der Windows-App und am Handy. Textdateien lassen sich bearbeiten.',
          ['<b>Rechte gelten überall.</b> Jede Person sieht nur, was ihre Freigaben erlauben.'], 'Dateien: Ordner mit Fotos und Video (Testdaten)'],
        ['p-fotos', 'Handys', 'Handys sichern. <b>Direkt auf den Server.</b>', 'Jede Person meldet sich an, öffnet „Handy verbinden …“ und scannt den Code am Handy. Neue Fotos und gewählte Ordner kommen dann von selbst – im eigenen WLAN, verschlüsselt.',
          ['<b>Platz schaffen.</b> Was nachweislich am Server liegt, kann vom Handy weg – 30 Tage im Papierkorb zurückholbar.'], 'Unforget am Handy: Fotos nach Monaten (Testbilder)']],
      howH: 'So funktioniert’s', how: [
        ['Server installieren.', 'Auf Proxmox eine Zeile in der Shell – sie legt den Container an. Mit Docker das fertige Image, sonst das Linux-Paket. Alles steht unten zum Kopieren.'],
        ['Benutzer anlegen.', 'Im Browser einrichten: Foto-Ordner hinzufügen, ein Benutzer je Person.'],
        ['Handys koppeln.', 'Jede Person installiert Unforget am Handy, meldet sich am Server an und scannt den Code unter „Sichern“.']],
      pxH: 'Proxmox: eine Zeile (empfohlen)',
      pxP: 'In der Proxmox-Shell (Knoten → Shell, als root), Proxmox VE 8 oder 9:',
      pxCmd: PX_CMD,
      pxLookH: 'Lieber erst ansehen, dann ausführen:',
      pxLook: PX_LOOK,
      pxList: [
        '<b>Standard oder Erweitert.</b> Standard heißt nur bestätigen: 4 Kerne, 6 GB RAM, 100 GB Datenlaufwerk, DHCP. Erweitert lässt dich CT-Nummer, Speicher, Größen, Kerne, RAM, Netz und Datenlaufwerk selbst festlegen.',
        '<b>Was passiert:</b> Ein Debian-12-Container entsteht, unprivilegiert. Unforget kommt aus dem neuesten Release, mit geprüfter Prüfsumme. Das Datenlaufwerk hängt unter <code>/srv/nas</code> und lässt sich im Proxmox-GUI vergrößern. Am Ende stehen Adresse und Einrichtungs-Code da.',
        '<b>Samba ist zuerst aus.</b> Für den Windows-Explorer schaltest du es in Unforget unter Verwalten → Freigaben ein.',
        '<b>Nichts anderes wird geändert:</b> keine bestehenden Container, Speicher, kein Netz, keine Firewall, keine Sicherungs-Jobs. Ist die CT-Nummer belegt, bricht das Script ab.',
        '<b>Update:</b> <code>unforget-update</code> im Container oder <code>bash unforget.sh update &lt;CT-Nummer&gt;</code> am Host. Daten, Benutzer und Freigaben bleiben.'],
      pxWarn: 'Wer den Container löscht, löscht auch das Datenlaufwerk – außer es wird vorher abgehängt. In der Proxmox-Sicherung ist es per Vorgabe nicht enthalten: Sichere deine Fotos getrennt, z. B. mit ZFS-Snapshots.',
      needH: 'Linux-Paket (ohne Proxmox-Script und Docker): was du brauchst', need: [
        'Debian 12 auf x64, z. B. ein unprivilegierter Proxmox-LXC mit 4 Kernen, 4–8 GB RAM und 20 GB Platz.',
        'Foto-Ordner und Freigaben liegen unter <code>/srv</code>; Laufwerke oder ZFS-Datasets hängst du dort ein.',
        'Fertige NAS-Geräte ohne Linux-Container laufen nicht als Unforget Server – am Handy kannst du sie aber als Netzlaufwerk einbinden.'],
      needNote: 'Der Server antwortet nur Adressen aus dem eigenen Netz oder VPN. Gib ihn nicht per Portfreigabe ins Internet frei – für unterwegs nimmst du dein VPN (z. B. WireGuard).',
      dkH: 'Docker: fertiges Image (x64 und ARM64)',
      dkP: 'Für Rechner und NAS mit Docker Compose, auch Raspberry Pi 4/5 mit 64-Bit-System. Gesichter, Texterkennung und Inhaltssuche sind eingebaut.',
      dkCmd: DK_CMD,
      dkList: ['<b>Rechte:</b> Unforget läuft im Container als <code>PUID</code>/<code>PGID</code> aus <code>.env</code> – dieser Benutzer muss die Fotos lesen (zum Aufräumen auch schreiben) können, z. B. der Besitzer der Fotos (<code>id -u</code>, <code>id -g</code>). Im Browser fügst du den Ordner als <code>/fotos</code> hinzu.',
        '<b>Update:</b> <code>docker compose pull &amp;&amp; docker compose up -d</code> – der Datenordner bleibt. Freigaben im Windows-Netz (Samba) gibt es nur mit Proxmox-Script oder Paket.'],
      instH: 'Installieren', inst1: '1. Paket laden, prüfen und installieren (als root im Container)',
      cmd: `wget ${DL.srv}\necho "${SHA}  unforget-server-linux-x64.tar.gz" | sha256sum -c\ntar xzf unforget-server-linux-x64.tar.gz && cd unforget-server-*\nsh install.sh          # nur Server – oder: sh install.sh --nas-off (mit Samba-Helfer, einschalten in Verwalten → Freigaben)`,
      tz: 'Zeitzone prüfen: <code>timedatectl set-timezone Europe/Vienna</code> – sonst sind Aufnahmezeiten von Videos versetzt.',
      inst2: '2. Ordner einhängen (Proxmox-Host, Beispiel Container 107)',
      mount: 'pct set 107 -mp0 /zpool/fotos,mp=/srv/fotos',
      mountP: 'Bei unprivilegierten Containern muss der Dienst <code>unforget</code> die Dateien lesen und schreiben dürfen: <code>pct exec &lt;CT&gt; -- id unforget</code> zeigt z. B. uid 999 / gid 996, am Host sind das 100999 / 100996 – <code>chown 100999:100996 /zpool/fotos</code>. Die ausführliche Anleitung liegt als <code>LIESMICH.md</code> im Paket.',
      inst3: '3. Einrichten im Browser',
      setup: ['<code>http://&lt;Server-Adresse&gt;:8080</code> öffnen. Den Einrichtungs-Code zeigt <code>journalctl -u unforget | grep Einrichtungs-Code</code>. Der erste Benutzer ist Verwalter.',
        '<b>Fotos → Alle Ordner → Ordner hinzufügen:</b> Foto-Ordner hinzufügen, z. B. <code>/srv/fotos</code>.',
        '<b>Verwalten → Benutzer / Freigaben:</b> ein Benutzer je Person, jede bekommt ihre eigene Freigabe; gemeinsame Freigaben mit Rechten.',
        '<b>Handys verbinden:</b> Jede Person meldet sich an, öffnet „Handy verbinden …“ und scannt den Code mit Unforget am Handy.'],
      updH: 'Update und Sicherung', upd: [
        '<b>Update:</b> mit dem Proxmox-Script angelegt: <code>unforget-update</code> im Container. Sonst neues Paket laden, entpacken, <code>sh install.sh</code>. Daten, Benutzer, Freigaben und Samba an/aus bleiben.',
        '<b>Sichern:</b> <code>/var/lib/unforget</code> (Datenbank, Vorschaubilder, Benutzer) und deine Ordner unter <code>/srv</code>. Eingehängte Datasets sind nicht in der Proxmox-Sicherung des Containers – sichere sie selbst, z. B. mit ZFS-Snapshots.'],
      secH: 'Im eigenen Netz. <b>Unter deiner Kontrolle.</b>', secI: 'Was der Server tut, was er nicht tut – und was du selbst übernimmst.',
      sec: [
        ['Nur im eigenen Netz', 'Der Server antwortet nur Adressen aus privaten Netzen (LAN, VPN). Weitere Netze gibst du ausdrücklich frei.'],
        ['Passwörter nur als Prüfwert', 'Passwörter speichert der Server nur als Prüfwert (argon2). Jede Person sieht nur ihre Fotos und die Freigaben, für die sie Rechte hat.'],
        ['Kein Konto bei uns', 'Server, Benutzer und Daten liegen bei dir. Wir haben keinen Zugriff und bekommen nichts.'],
        ['Verschlüsselt vom Handy', 'Die Handys sichern Ende-zu-Ende verschlüsselt (ChaCha20-Poly1305) direkt auf den Server.']],
      lim: [
        '<b>Deine Sicherung.</b> Der Server sichert die Handys – den Server selbst (<code>/var/lib/unforget</code>, <code>/srv</code>) sicherst du zusätzlich.',
        '<b>Kein Zugriff von unterwegs eingebaut.</b> Nur über dein eigenes VPN.',
        '<b>Linux-Container nötig.</b> Fertige NAS-Geräte ohne Container können den Server nicht ausführen.'],
      faq: [
        ['Brauche ich einen PC?', 'Nein. Der Server übernimmt die Rolle des PCs: Die Handys sichern auf ihn, er erkennt Gesichter und Inhalte, bedient wird er im Browser. Die Windows-App kannst du zusätzlich nutzen, musst aber nicht.'],
        ['Wo liegen meine Fotos?', 'Am Handy bleiben sie, wo sie sind. Gesicherte Kopien liegen auf deinem Server in den Ordnern unter <code>/srv</code>, Datenbank und Vorschaubilder in <code>/var/lib/unforget</code>. Nichts liegt bei uns oder in einer Cloud.'],
        ['Was passiert beim Handywechsel?', 'Unforget aufs neue Handy, am Server anmelden und neu koppeln. Namen, Alben und Favoriten kommen mit dem Abgleich; gesicherte Fotos und Dateien holst du in „Dateien“ vom Server zurück aufs Handy, wenn du sie dort haben willst.'],
        ['Was kostet Unforget?', 'Nichts. Server, Handy-App und Windows-App sind kostenlos – ohne Abo, ohne Werbung, ohne In-App-Käufe. Du brauchst nur deinen eigenen Rechner oder dein NAS.'],
        ['Was kann das Handy allein?', 'Galerie mit bewegten Fotos, Karte, Alben und Bearbeiten; Dokumente mit Art, Betrag und Fristen und Volltextsuche; alle Dateien ansehen, ordnen und Text bearbeiten; Netzlaufwerke einbinden. Inhaltssuche und Texterkennung in Fotos gibt es am Handy als Zusatzpaket. Gesichter erkennt nur der Server oder PC.'],
        ['Läuft das auf meinem NAS?', 'Wenn es Linux-Container (z. B. Debian 12 auf x64) ausführen kann, ja. Fertige NAS-Geräte ohne Container laufen nicht als Unforget Server – am Handy kannst du sie aber als Netzlaufwerk einbinden.']],
      shaNote: `SHA-256 von Version ${V}: <code>${SHA}</code>`,
    },
  },
  en: {
    file: 'index.html', srvFile: 'server.html', guideFile: 'guide.html', other: 'de.html', otherSrv: 'server-de.html', otherGuide: 'anleitung.html', otherLabel: 'DE', guideNav: 'Guide',
    title: 'Unforget – photos, videos and documents in one place, no cloud',
    desc: 'Your photos, videos and documents in one place – on your phone, PC and your own server. No cloud. Gallery, documents, files and automatic backup to your own devices, free of charge.',
    skip: 'Skip to the content', nav: { tour: 'Tour', security: 'Security', roadmap: 'Roadmap', server: 'Unforget Server' },
    kicker: 'Free · no cloud · Android, Windows, Linux',
    h1: 'Your photos and files.<br><span>Organize. Back up. Find.</span>',
    lead: 'Your photos, videos and documents in one place – on your phone, PC and your own server. No cloud.',
    b: { win: ['Windows', `version ${V} · Windows 10/11`], apk: ['Android', `APK ${APK_V} · Play Store to follow`], srv: ['Linux server / NAS', `version ${V} · Debian 12`] },
    hint: 'The one for your device comes first – the others are right next to it.',
    heroAlt: 'Unforget on the PC and the phone: photos by month (test pictures)',
    chips: ['Photos', 'Videos', 'Motion photos', 'Documents', 'PDF', 'Text', 'Network drive', 'NAS'],
    tourH: 'One tour. <b>All at home.</b>', tourI: 'Gallery, documents, files and backup in one app – on your phone, your PC and your own server.',
    tour: [
      ['d-alben', 'Gallery', 'Timeline, map, albums. <b>Organized by itself.</b>', 'Photos and videos by day, month or year – smooth even with tens of thousands of pictures. Albums for holidays and day trips come from date and place.',
        ['<b>Edit without risk.</b> Crop, rotate, straighten – the original can be restored.', '<b>People.</b> Your PC or server detects faces; names come to the phone with syncing.'], 'Automatic albums for holidays and trips (test pictures)'],
      ['p-bewegt', 'Motion photos', 'Motion photos. <b>They play.</b>', 'Motion photos play briefly when you view them – on the phone, on the PC and in the server’s browser view.',
        ['<b>Common formats.</b> Pixel (older ones too), Samsung and iPhone Live Photos.', '<b>The original stays.</b> Unforget only reads the video from the file; nothing is changed.'], 'Motion photo in full screen on the phone (test picture)'],
      ['d-suche', 'Search', 'Find what’s in the picture. <b>In many languages.</b>', 'Search for “glacier”, “dog” or “birthday cake” – plus names, places, period, camera and album.',
        ['<b>Computed at home.</b> No picture leaves your device for it.', '<b>Built into PC and server.</b> On the phone, content search is an add-on to download.'], 'Search for “glacier” finds matching pictures (test pictures)'],
      ['p-dokumente', 'Documents', 'Invoices and receipts. <b>Due dates in view.</b>', 'Unforget detects type, date, amount and sender and shows what’s due soon – payments and expiring warranties.',
        ['<b>Full-text search.</b> In PDF, Word and Excel – and in scans and photos of receipts via text recognition (an add-on on the phone).', '<b>Your correction wins.</b> Everything can be corrected by hand.'], 'Document list with invoices, receipts and warranties (made-up examples)'],
      ['d-dateien', 'Files & storage', 'Every file. <b>And space on your phone.</b>', 'Create folders, copy, move, trash – view photos, videos, PDF and text right away, with thumbnails; edit text files.',
        ['<b>Free up space.</b> Removes from the phone only what is verifiably on your PC or server – restorable from the trash for 30 days.', '<b>Network drive and PC as places.</b> Add a NAS or Windows share; your PC or server shows up as a place of its own.'], 'Files on the PC: folder with photos and a video (test data)'],
      ['d-handys', 'Backup', 'To your own devices. <b>By itself.</b>', 'Scan the QR code, done: new photos and the folders you choose go to your PC or server in the background – Wi‑Fi only by default.',
        ['<b>Direct and encrypted.</b> Device to device on your own network, no server of ours.', '<b>Every file type.</b> Not just photos; names, albums and favourites sync both ways.'], 'Connect a phone: QR code on the PC'],
      ['s-fotos', 'Unforget Server', 'For NAS and Linux. <b>For the whole family.</b>', 'One user per person, shares in Windows Explorer – the server computes faces, content and text. Use it in the browser or with the Windows app.',
        ['<b>Runs without a PC.</b> Phones back up straight to the server.', '<b>Own network only.</b> From outside via your own VPN.'], 'Unforget Server in the browser: photos by month (test pictures)', 'To the Unforget Server →'],
    ],
    howH: 'How it works', how: [
      ['Install the phone app.', 'Unforget for Android – gallery, documents and files work right away, even without a PC.'],
      ['Add a PC or server.', 'Install Unforget for Windows – or the Unforget Server on your Linux machine or NAS.'],
      ['Pair.', 'Open “Backup” on the phone and scan the QR code on the PC or server. From now on your phone backs itself up.']],
    secH: 'Your data. <b>Your home.</b>', secI: 'What lives where, what never leaves the house – and where the limits are.',
    sec: [
      ['What lives where', 'Photos stay on the phone where they are. Backed-up copies are on your PC or server in the folder you choose. Database and thumbnails live on each device.'],
      ['What never leaves the house', 'Photos, documents, face features and names only travel between your paired devices – end-to-end encrypted (ChaCha20-Poly1305). No account with us, no ads, no analytics.'],
      ['Internet only if you want', 'Map background, place names and add-ons need the internet – marked and off at first. On the PC, Unforget asks once whether it may check for updates.'],
      ['A server with limits', 'The Unforget Server only answers addresses from your own network or VPN. It stores passwords only as a hash (argon2); shares have rights per user.']],
    limH: 'To be honest', lim: [
      '<b>No pairing, no backup.</b> Until the phone is connected to a PC or server, everything is only on the phone.',
      '<b>Faces only on PC or server.</b> The phone doesn’t detect faces; it gets the names through syncing.',
      '<b>Backups run on your own network.</b> Wi‑Fi only by default – what you take while away comes once you’re home.',
      '<b>No second copy by itself.</b> Unforget backs up the phone; back up your PC or server yourself as well (e.g. external drive, snapshots).',
      '<b>No remote access built in.</b> Only through your own VPN.'],
    roadH: 'Here now. <b>Coming next.</b>', roadI: 'What exists today and what is planned. “Later” are ideas without a date – not promises.',
    road: [
      ['Here now', `version ${V}`, ['Gallery with motion photos, map and albums', 'Documents with type, amount and due dates', 'Files with viewer, text editing and “Free up space”', 'Find and clean up duplicate files (PC and server)','Backup to PC or server, on your own Wi‑Fi', 'Unforget Server with users and shares', 'Videos as you know them: double-tap to jump, hold to speed up', 'Step-by-step guide']],
      ['Next', 'planned', ['Unforget on Google Play', 'View Word and Excel files directly', 'Polish of handling and display']],
      ['Later', 'ideas, no date', ['Access while away without your own VPN', 'Offline folders on the phone', 'Clean-up: unneeded files', 'Sync between PC and server']]],
    cmpH: 'Unforget compared', cmpHead: ['Unforget', 'Cloud photo service', 'NAS photo app', 'File manager app'],
    cmp: [['Cloud required', 'No', 'Yes', 'No', 'No'], ['Recognizes documents (type, amount, due dates)', 'Yes', 'Rarely', 'Rarely', 'No'], ['Free up phone storage', 'Yes – only what is backed up', 'Yes', 'Partly', 'By hand'],
      ['Own server', 'Yes – PC, Linux server or NAS running Linux', 'No', 'Yes – the maker’s NAS', 'No'], ['Cost', 'Free, no subscription', 'Usually a subscription above a storage size', 'Buying the NAS', 'Usually free']],
    cmpNote: 'Typical for such services and apps – individual products differ.',
    faqH: 'Frequently asked questions', faq: [
      ['Do I need a PC?', 'No. Gallery, documents and files work on the phone alone. For backups and “Free up space” you need a Windows PC, or a Linux server or NAS with Linux containers running Unforget.'],
      ['Where are my photos?', 'On the phone they stay where they are – Unforget doesn’t move anything without asking. Backed-up copies are on your PC or server in the folder you choose there as the target. Nothing is stored with us or in a cloud.'],
      ['What happens when I get a new phone?', 'Install Unforget on the new phone and pair it with the same PC or server. Names, albums and favourites come with syncing; you can bring your backed-up photos and files back to the phone under “Files” whenever you want them there.'],
      ['What does Unforget cost?', 'Nothing. Unforget is free – phone app, Windows app and server – with no subscription, no ads and no in-app purchases. You only need storage on your own devices.'],
      ['What can the phone do on its own?', 'Gallery with motion photos, map, albums and editing; documents with type, amount and due dates and full-text search; view, organize and edit files; add network drives. Content search and text recognition in photos are add-ons to download on the phone. Only the PC or server detects faces.']],
    dlH: 'Download',
    dlWin: `<li>Download <a href="${DL.win}"><b>Unforget-Setup-${V}.exe</b></a> (about 315 MB) and run it. All versions: <a href="https://github.com/SkaFUU/Unforget/releases/latest">releases</a> – take “Setup”, not “Update”.</li><li>On first start Windows may say “Windows protected your PC” (the app is new): <b>More info → Run anyway</b>.</li>`,
    dlApk: `Download <a href="${DL.apk}"><b>Unforget-${APK_V}-arm64.apk</b></a> (about 66 MB, Android 7 or newer, 64-bit) on the phone, open it and allow installing from this source. The APK is signed with the same key as the upcoming Play version – you can simply switch later.`,
    dlSrv: `<a href="${DL.srv}"><b>unforget-server-linux-x64.tar.gz</b></a> (version ${V}, Debian 12, x64) – install: <a href="server.html#install">Unforget Server</a>.`,
    advanced: 'For advanced users: rename and file photos and documents by pattern, export the documents of a period as a folder or ZIP, rules per folder – all with preview and undo.',
    foot: `<a href="guide.html">Guide</a><a href="https://www.mt-automation.at/unforget/privacy/">Privacy policy</a><a href="https://www.mt-automation.at/unforget/terms/">Terms of use</a><a href="https://www.mt-automation.at/impressum.html">Imprint</a><a href="mailto:support@mt-automation.at">support@mt-automation.at</a><br><a href="https://www.mt-automation.at/">MT-Automation</a>, Rauchenwarth, Austria`,
    copy: 'Copy', copied: 'Copied ✓',
    s: {
      title: 'Unforget Server – for NAS and Linux, no cloud',
      desc: 'The Unforget Server for your Linux machine, Proxmox or a NAS running Linux containers: the whole family’s photos, videos and documents in one place, one user per person, shares in Windows Explorer – no cloud.',
      nav: { tour: 'Tour', install: 'Install', security: 'Security', home: 'Home' },
      kicker: 'Free · no cloud · Debian 12 · Proxmox · Docker · NAS with Linux',
      h1: 'Unforget Server.<br><span>For NAS and Linux.</span>',
      lead: 'Your photos, videos and documents in one place – on your phone, PC and your own server. No cloud. For the whole family, with users and shares.',
      b: { srv: ['Linux server', `version ${V} · Debian 12 · x64`], apk: ['Android', `APK ${APK_V} · Play Store to follow`], win: ['Windows', `version ${V} · Windows 10/11`] },
      heroAlt: 'Unforget Server in the browser: photos by month (test pictures)',
      chips: ['Users', 'Shares', 'Windows Explorer', 'Browser', 'Faces', 'Content search', 'Text recognition', 'Proxmox'],
      tourH: 'One server. <b>The whole family.</b>', tourI: 'The Unforget Server does what the PC would otherwise do – and adds users and shares.',
      tour: [
        ['s-benutzer', 'Users & shares', 'One user per person. <b>Shares with rights.</b>', 'Everyone backs up their phone to the server and sees their own photos. What you have in common, you share – also as a network drive in Windows Explorer, with the same password.',
          ['<b>Read or write.</b> Rights per share and user, with a trash.', '<b>In the Windows network only if you want.</b> You switch Samba on and off in Unforget under Manage → Shares – users and rights stay.'], 'Users on the server: two test users'],
        ['d-suche', 'The server computes', 'Faces, content, text. <b>Even at night.</b>', 'Face recognition, content search and text recognition run on the server – no PC has to be on.',
          ['<b>In the browser or the app.</b> Sign in in the browser, or use Unforget for Windows with the “This PC · Server” switch.', '<b>Move from the PC.</b> Move an existing library to the server, names and albums included.'], 'Search for “glacier” (test pictures)'],
        ['d-dateien', 'Files', 'The server’s files. <b>View them right away.</b>', 'View photos, videos, PDF and text in the server’s folders, with thumbnails – in the browser, the Windows app and on the phone. Text files can be edited.',
          ['<b>Rights apply everywhere.</b> Everyone only sees what their shares allow.'], 'Files: folder with photos and a video (test data)'],
        ['p-fotos', 'Phones', 'Back up phones. <b>Straight to the server.</b>', 'Each person signs in, opens “Connect phone …” and scans the code on the phone. New photos and the chosen folders then arrive by themselves – on your own Wi‑Fi, encrypted.',
          ['<b>Free up space.</b> What is verifiably on the server can leave the phone – restorable from the trash for 30 days.'], 'Unforget on the phone: photos by month (test pictures)']],
      howH: 'How it works', how: [
        ['Install the server.', 'On Proxmox, one line in the shell creates the container. With Docker, the ready-made image; otherwise the Linux package. All of it is below, ready to copy.'],
        ['Add users.', 'Set up in the browser: add photo folders, one user per person.'],
        ['Pair the phones.', 'Each person installs Unforget on the phone, signs in on the server and scans the code under “Backup”.']],
      pxH: 'Proxmox: one line (recommended)',
      pxP: 'In the Proxmox shell (node → Shell, as root), Proxmox VE 8 or 9:',
      pxCmd: PX_CMD,
      pxLookH: 'Prefer to look first, then run:',
      pxLook: PX_LOOK,
      pxList: [
        '<b>Standard or Advanced.</b> Standard means just confirm: 4 cores, 6 GB RAM, a 100 GB data drive, DHCP. Advanced lets you set the CT number, storage, sizes, cores, RAM, network and data drive yourself.',
        '<b>What happens:</b> a Debian 12 container is created, unprivileged. Unforget comes from the latest release, with a verified checksum. The data drive is mounted at <code>/srv/nas</code> and can be enlarged in the Proxmox GUI. At the end you get the address and the setup code.',
        '<b>Samba starts switched off.</b> For Windows Explorer you switch it on in Unforget under Manage → Shares.',
        '<b>Nothing else is changed:</b> no existing containers, storage, network, firewall or backup jobs. If the CT number is taken, the script stops.',
        '<b>Update:</b> <code>unforget-update</code> in the container or <code>bash unforget.sh update &lt;CT number&gt;</code> on the host. Data, users and shares stay.'],
      pxWarn: 'Deleting the container also deletes the data drive – unless it is detached first. By default it is not part of Proxmox backups: back up your photos separately, e.g. with ZFS snapshots.',
      needH: 'Linux package (without the Proxmox script or Docker): what you need', need: [
        'Debian 12 on x64, e.g. an unprivileged Proxmox LXC with 4 cores, 4–8 GB RAM and 20 GB of space.',
        'Photo folders and shares live under <code>/srv</code>; mount drives or ZFS datasets there.',
        'Off-the-shelf NAS devices without Linux containers can’t run the Unforget Server – but you can add them on the phone as a network drive.'],
      needNote: 'The server only answers addresses from your own network or VPN. Don’t expose it to the internet with port forwarding – use your VPN (e.g. WireGuard) when you’re away.',
      dkH: 'Docker: ready-made image (x64 and ARM64)',
      dkP: 'For machines and NAS devices with Docker Compose, including a Raspberry Pi 4/5 with a 64-bit system. Faces, text recognition and content search are built in.',
      dkCmd: DK_CMD.replace('/pfad/zu/den/fotos', '/path/to/your/photos'),
      dkList: ['<b>Permissions:</b> in the container Unforget runs as <code>PUID</code>/<code>PGID</code> from <code>.env</code> – this user must be able to read the photos (and write, to tidy up), e.g. the owner of the photos (<code>id -u</code>, <code>id -g</code>). In the browser you add the folder as <code>/fotos</code>.',
        '<b>Update:</b> <code>docker compose pull &amp;&amp; docker compose up -d</code> – the data folder stays. Shares in the Windows network (Samba) need the Proxmox script or the package.'],
      instH: 'Install', inst1: '1. Download, verify and install the package (as root in the container)',
      cmd: `wget ${DL.srv}\necho "${SHA}  unforget-server-linux-x64.tar.gz" | sha256sum -c\ntar xzf unforget-server-linux-x64.tar.gz && cd unforget-server-*\nsh install.sh          # server only – or: sh install.sh --nas-off (with the Samba helper, switch on in Manage → Shares)`,
      tz: 'Check the time zone: <code>timedatectl set-timezone Europe/Vienna</code> – otherwise video capture times are shifted.',
      inst2: '2. Mount your folders (Proxmox host, example container 107)',
      mount: 'pct set 107 -mp0 /zpool/fotos,mp=/srv/fotos',
      mountP: 'In unprivileged containers the <code>unforget</code> service must be able to read and write the files: <code>pct exec &lt;CT&gt; -- id unforget</code> shows e.g. uid 999 / gid 996, which are 100999 / 100996 on the host – <code>chown 100999:100996 /zpool/fotos</code>. The detailed guide is in the package as <code>LIESMICH.md</code> (German).',
      inst3: '3. Set up in the browser',
      setup: ['Open <code>http://&lt;server-address&gt;:8080</code>. <code>journalctl -u unforget | grep Einrichtungs-Code</code> shows the setup code. The first user is the administrator.',
        '<b>Photos → All folders → Add folder:</b> add photo folders, e.g. <code>/srv/fotos</code>.',
        '<b>Manage → Users / Shares:</b> one user per person, each gets their own share; shared folders with rights.',
        '<b>Connect phones:</b> each person signs in, opens “Connect phone …” and scans the code with Unforget on the phone.'],
      updH: 'Updates and backup', upd: [
        '<b>Update:</b> created with the Proxmox script: <code>unforget-update</code> in the container. Otherwise download the new package, unpack it, <code>sh install.sh</code>. Data, users, shares and Samba on/off stay.',
        '<b>Backup:</b> <code>/var/lib/unforget</code> (database, thumbnails, users) and your folders under <code>/srv</code>. Mounted datasets are not part of the container’s Proxmox backup – back them up yourself, e.g. with ZFS snapshots.'],
      secH: 'On your own network. <b>Under your control.</b>', secI: 'What the server does, what it doesn’t – and what is up to you.',
      sec: [
        ['Own network only', 'The server only answers addresses from private networks (LAN, VPN). You allow further networks explicitly.'],
        ['Passwords only as a hash', 'The server stores passwords only as a hash (argon2). Everyone sees only their own photos and the shares they have rights to.'],
        ['No account with us', 'Server, users and data stay with you. We have no access and receive nothing.'],
        ['Encrypted from the phone', 'Phones back up end-to-end encrypted (ChaCha20-Poly1305) straight to the server.']],
      lim: [
        '<b>Your backup.</b> The server backs up the phones – back up the server itself (<code>/var/lib/unforget</code>, <code>/srv</code>) as well.',
        '<b>No remote access built in.</b> Only through your own VPN.',
        '<b>Linux containers required.</b> Off-the-shelf NAS devices without containers can’t run the server.'],
      faq: [
        ['Do I need a PC?', 'No. The server takes the PC’s place: phones back up to it, it detects faces and content, and you use it in the browser. You can use the Windows app as well, but you don’t have to.'],
        ['Where are my photos?', 'On the phone they stay where they are. Backed-up copies are on your server in the folders under <code>/srv</code>; database and thumbnails are in <code>/var/lib/unforget</code>. Nothing is stored with us or in a cloud.'],
        ['What happens when I get a new phone?', 'Install Unforget on the new phone, sign in on the server and pair again. Names, albums and favourites come with syncing; you can bring backed-up photos and files back to the phone under “Files” whenever you want them there.'],
        ['What does Unforget cost?', 'Nothing. Server, phone app and Windows app are free – no subscription, no ads, no in-app purchases. You only need your own machine or NAS.'],
        ['What can the phone do on its own?', 'Gallery with motion photos, map, albums and editing; documents with type, amount and due dates and full-text search; view, organize and edit files; add network drives. Content search and text recognition in photos are add-ons on the phone. Only the server or PC detects faces.'],
        ['Does it run on my NAS?', 'If it can run Linux containers (e.g. Debian 12 on x64), yes. Off-the-shelf NAS devices without containers can’t run the Unforget Server – but you can add them on the phone as a network drive.']],
      shaNote: `SHA-256 of version ${V}: <code>${SHA}</code>`,
    },
  },
};

// ---------------------------------------------------------------- Bausteine
const head = (L, lang, title, desc, en, de) => `<!doctype html>
<html lang="${lang}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${title}</title>
<meta name="description" content="${desc}">
<meta name="theme-color" content="#16213d">
<meta name="color-scheme" content="light dark">
<link rel="icon" href="icon.svg" type="image/svg+xml">
<link rel="alternate" hreflang="en" href="${SITE}${en}">
<link rel="alternate" hreflang="de" href="${SITE}${de}">
<link rel="stylesheet" href="site.css?v=${V}c">
${lang === 'en' && en === 'index.html' ? `<script>
  // German browsers get the German page (no cookies, nothing stored); index.html?en stays English
  if (!/[?&]en\\b/.test(location.search) && /^de\\b/i.test((navigator.languages && navigator.languages[0]) || navigator.language || '')) location.replace('de.html');
</script>
` : ''}</head>
<body>
<a class="skip" href="#main">${L.skip}</a>`;
const header = (home, links, other, otherLabel, lang) => `<header><div class="wrap">
  <a class="name" href="${home}"><img src="icon.svg" alt="" width="34" height="34">Unforget</a>
  <nav>${links.map(([h, t]) => `<a class="pg" href="${h}">${t}</a>`).join('')}<span class="lang"><a href="${other}" hreflang="${otherLabel.toLowerCase()}" lang="${otherLabel.toLowerCase()}">${otherLabel}</a> · <b>${lang.toUpperCase()}</b></span></nav>
</div></header>`;
const rows = (lang, list) => list.map(([img, eyebrow, h, p, lis, alt, more], i) => {
  const phone = img.startsWith('p-');
  return `    <div class="row${i % 2 ? ' flip' : ''}${phone ? ' phone-pic' : ''}">
      <div class="txt"><p class="eyebrow">${eyebrow}</p><h3>${h}</h3><p>${p}</p><ul>${lis.map(x => `<li>${x}</li>`).join('')}</ul>${more ? `<a class="more" href="${lang === 'de' ? 'server-de.html' : 'server.html'}">${more}</a>` : ''}</div>
      <figure class="pic${phone ? ' phone' : ''}">${pic(lang, img, alt)}</figure>
    </div>`;
}).join('\n');
const steps = list => `<ol class="steps">${list.map(([b, t]) => `\n    <li><b>${b}</b><br>${t}</li>`).join('')}\n  </ol>`;
const cards = list => `<div class="cards">${list.map(([h, p]) => `\n    <div><h3>${h}</h3><p>${p}</p></div>`).join('')}\n  </div>`;
const limits = (h, list) => `<div class="limits"><h3>${h}</h3><ul>${list.map(x => `<li>${x}</li>`).join('')}</ul></div>`;
const cmp = L => `<div class="cmp-wrap"><table class="cmp">
    <thead><tr><th></th>${L.cmpHead.map((x, i) => `<th${i ? '' : ' class="us"'}>${x}</th>`).join('')}</tr></thead>
    <tbody>${L.cmp.map(([k, ...v]) => `\n      <tr><th>${k}</th>${v.map((x, i) => `<td${i ? '' : ' class="us"'}>${x}</td>`).join('')}</tr>`).join('')}
    </tbody>
  </table></div>
  <p class="note-s">${L.cmpNote}</p>`;
const faq = list => `<div class="faq">${list.map(([q, a]) => `\n    <details><summary>${q}</summary><p>${a}</p></details>`).join('')}\n  </div>`;
const codebox = (L, code) => `<div class="codebox"><pre><code>${esc(code)}</code></pre><button class="copy" type="button" data-done="${L.copied}" hidden>${L.copy}</button></div>`;
const footer = L => `<footer><div class="wrap">
  ${L.foot}
</div></footer>
<script src="site.js?v=${V}" defer></script>
</body>
</html>
`;

// ---------------------------------------------------------------- Startseite
function home(lang) {
  const L = T[lang];
  return `${head(L, lang, L.title, L.desc, 'index.html', 'de.html')}
${header(L.file === 'index.html' ? 'index.html?en' : 'de.html', [['#tour', L.nav.tour], ['#security', L.nav.security], ['#roadmap', L.nav.roadmap], [L.srvFile, L.nav.server], [L.guideFile, L.guideNav]], L.other, L.otherLabel, lang)}

<section class="hero"><div class="wrap">
  <p class="kicker">${L.kicker}</p>
  <h1>${L.h1}</h1>
  <p class="lead">${L.lead}</p>
  <div class="btns" id="dl">
    ${btn('win', DL.win, ...L.b.win, true)}
    ${btn('android', APK_HREF, ...L.b.apk)}
    ${btn('linux', L.srvFile, ...L.b.srv)}
  </div>
  ${PLAY_URL ? `<p class="apk-alt">${L.apkAlt}</p>\n  ` : ''}<p class="dl-hint" id="dlHint" hidden>${L.hint}</p>
  <div class="hero-shot">${pic(lang, 'hero', L.heroAlt, { eager: true })}</div>
</div></section>

<main class="wrap" id="main">
  <ul class="chips">${L.chips.map(c => `<li>${c}</li>`).join('')}</ul>

  <section class="part" id="tour">
    <h2>${L.tourH}</h2>
    <p class="intro">${L.tourI}</p>
    <div class="tour">
${rows(lang, L.tour)}
    </div>
  </section>

  <section class="part" id="how">
    <h2>${L.howH}</h2>
  ${steps(L.how)}
  </section>

  <section class="part" id="security">
    <h2>${L.secH}</h2>
    <p class="intro">${L.secI}</p>
  ${cards(L.sec)}
  ${limits(L.limH, L.lim)}
  </section>

  <section class="part" id="roadmap">
    <h2>${L.roadH}</h2>
    <p class="intro">${L.roadI}</p>
    <div class="road">${L.road.map(([h, sub, items], i) => `\n      <div${i ? '' : ' class="now"'}><h3>${h}</h3><p class="sub">${sub}</p><ul>${items.map(x => `<li>${x}</li>`).join('')}</ul></div>`).join('')}
    </div>
  </section>

  <section class="part" id="compare">
    <h2>${L.cmpH}</h2>
  ${cmp(L)}
  </section>

  <section class="part" id="faq">
    <h2>${L.faqH}</h2>
  ${faq(L.faq)}
  </section>

  <section class="part" id="download">
    <h2>${L.dlH}</h2>
    <div class="dl"><h3>Windows</h3><ol>${L.dlWin}</ol></div>
    <div class="dl"><h3>Android</h3><p>${L.dlApk}</p></div>
    <div class="dl"><h3>${lang === 'de' ? 'Linux-Server' : 'Linux server'}</h3><p>${L.dlSrv}</p></div>
    <p class="more">${L.advanced}</p>
  </section>
</main>

${footer(L)}`;
}

// ---------------------------------------------------------------- Server-Seite
function server(lang) {
  const L = T[lang], S = L.s;
  return `${head(L, lang, S.title, S.desc, 'server.html', 'server-de.html')}
${header(L.file === 'index.html' ? 'index.html?en' : 'de.html', [['#tour', S.nav.tour], ['#install', S.nav.install], ['#security', S.nav.security], [L.guideFile, L.guideNav], [L.file === 'index.html' ? 'index.html?en' : 'de.html', S.nav.home]], L.otherSrv, L.otherLabel, lang)}

<section class="hero"><div class="wrap">
  <p class="kicker">${S.kicker}</p>
  <h1>${S.h1}</h1>
  <p class="lead">${S.lead}</p>
  <div class="btns" id="dl" data-page="server">
    ${btn('linux', DL.srv, ...S.b.srv, true).replace(ICON.linux, '<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M12 3v11.2l4.1-4.1 1.4 1.4L12 17l-5.5-5.5 1.4-1.4 4.1 4.1V3zM4 19h16v2H4z"/></svg>')}
    ${btn('android', APK_HREF, ...S.b.apk)}
    ${btn('win', DL.win, ...S.b.win)}
  </div>
  ${PLAY_URL ? `<p class="apk-alt">${L.apkAlt}</p>\n  ` : ''}<p class="dl-hint" id="dlHint" hidden>${L.hint}</p>
  <div class="hero-shot"><figure class="pic">${pic(lang, 's-fotos', S.heroAlt, { eager: true })}</figure></div>
</div></section>

<main class="wrap" id="main">
  <ul class="chips">${S.chips.map(c => `<li>${c}</li>`).join('')}</ul>

  <section class="part" id="tour">
    <h2>${S.tourH}</h2>
    <p class="intro">${S.tourI}</p>
    <div class="tour">
${rows(lang, S.tour)}
    </div>
  </section>

  <section class="part" id="how">
    <h2>${S.howH}</h2>
  ${steps(S.how)}
  </section>

  <section class="part" id="install">
    <h2>${S.instH}</h2>
    <div class="dl px" id="proxmox">
      <h3>${S.pxH}</h3>
      <p>${S.pxP}</p>
      ${codebox(L, S.pxCmd)}
      <p>${S.pxLookH}</p>
      ${codebox(L, S.pxLook)}
      <ul>${S.pxList.map(x => `<li>${x}</li>`).join('')}</ul>
      <p class="note">${S.pxWarn}</p>
    </div>
    <div class="dl" id="docker">
      <h3>${S.dkH}</h3>
      <p>${S.dkP}</p>
      ${codebox(L, S.dkCmd)}
      <ul>${S.dkList.map(x => `<li>${x}</li>`).join('')}</ul>
    </div>
    <div class="dl">
      <h3>${S.needH}</h3>
      <ul>${S.need.map(x => `<li>${x}</li>`).join('')}</ul>
      <p class="note">${S.needNote}</p>
    </div>
    <div class="dl">
      <h3>${S.inst1}</h3>
      ${codebox(L, S.cmd)}
      <p class="note">${S.shaNote}</p>
      <p>${S.tz}</p>
    </div>
    <div class="dl">
      <h3>${S.inst2}</h3>
      ${codebox(L, S.mount)}
      <p>${S.mountP}</p>
    </div>
    <div class="dl">
      <h3>${S.inst3}</h3>
      <ol>${S.setup.map(x => `<li>${x}</li>`).join('')}</ol>
    </div>
    <div class="dl">
      <h3>${S.updH}</h3>
      <ul>${S.upd.map(x => `<li>${x}</li>`).join('')}</ul>
    </div>
  </section>

  <section class="part" id="security">
    <h2>${S.secH}</h2>
    <p class="intro">${S.secI}</p>
  ${cards(S.sec)}
  ${limits(L.limH, S.lim)}
  </section>

  <section class="part" id="compare">
    <h2>${L.cmpH}</h2>
  ${cmp(L)}
  </section>

  <section class="part" id="faq">
    <h2>${L.faqH}</h2>
  ${faq(S.faq)}
  </section>
</main>

${footer(L)}`;
}

// ---------------------------------------------------------------- Anleitung (anleitung.html / guide.html)
// Bilder: img/<lang>/g-<name>-hell.webp|.jpg aus tools/play-shots/guideshot.mjs (Testdaten, nur hell); „Handy verbinden“
// nimmt das Rundgang-Bild d-handys. Begriffe wie in der App (i18n.js); Benutzer = von Verwalter angelegte Person,
// Konto nur für die eigene Anmeldung (store/begriffe.md).
const G = {
  de: {
    title: 'Unforget – Anleitung: PC, Handy und Server einrichten',
    desc: 'Schritt für Schritt: Unforget am PC einrichten, Handy verbinden, Unforget Server mit Benutzern und Freigaben, Netzlaufwerk, Updates, Aufräumen – und was tun, wenn etwas nicht geht.',
    h1: 'Anleitung.<br><span>Schritt für Schritt.</span>',
    lead: 'Vom ersten Start bis zum Netzlaufwerk – kurz erklärt, mit den Wörtern aus der App. Die Bilder zeigen Testdaten.',
    tocH: 'Inhalt', top: 'Nach oben', home: 'Startseite',
    sec: [
      { id: 'pc', h: 'Erste Schritte am PC', intro: 'Unforget für Windows zeigt deine Fotos und Dokumente und ist das Ziel für die Sicherung deines Handys.',
        steps: [
          '<b>Installieren.</b> <a href="de.html#download">Unforget-Setup</a> laden und starten. Zeigt Windows „Der Computer wurde durch Windows geschützt“: <b>Weitere Informationen → Trotzdem ausführen</b>.',
          '<b>Ordner wählen.</b> Beim ersten Start steht „Willkommen bei Unforget“. Bei „Fotos von hier ansehen“ auf <b>Ordner hinzufügen …</b> klicken und deinen Foto-Ordner wählen. Weitere Ordner später unter <b>Fotos → Alle Ordner → Ordner hinzufügen</b>.',
          '<b>Einlesen lassen.</b> Neue Fotos erscheinen sofort. Vorschaubilder, Gesichter, Bildinhalte und Texte rechnet Unforget im Hintergrund – bei vielen tausend Fotos dauert das erste Mal einige Stunden. Suchen geht schon vorher. Den Stand zeigt die Zeile links unten, am Ende „Alles eingelesen“.',
          '<b>Nichts wird hochgeladen.</b> Unforget liest deine Ordner nur. Ins Internet geht es nur, wenn du es erlaubst (Karte, Ortsnamen, Updates).',
          '<b>Im Hintergrund laufen lassen.</b> Damit dein Handy auch sichert, wenn das Fenster zu ist: <b>Einstellungen → Allgemein → Mit Windows starten</b>.'],
        img: ['g-start', 'Unforget am PC beim ersten Start: „Willkommen bei Unforget“'] },
      { id: 'phone', h: 'Handy verbinden', intro: 'Das Handy sichert neue Fotos und die Ordner, die du wählst, von selbst auf deinen PC oder Server – im eigenen WLAN, verschlüsselt.',
        steps: [
          '<b>App installieren.</b> Unforget für Android aufs Handy laden (<a href="de.html#download">Herunterladen</a>).',
          '<b>Code zeigen.</b> Am PC <b>Handy verbinden …</b> – bei „Willkommen“ oder links unter <b>Handys</b>. Am Server meldet sich jede Person selbst im Browser an und öffnet <b>Handys → Handy verbinden …</b>. Der Code gilt 15 Minuten. Fragt Windows nach dem Netzwerk: <b>Zulassen</b>.',
          '<b>Scannen.</b> Am Handy <b>Sichern → Mit PC verbinden</b> antippen und den Code scannen. Geht Scannen nicht: am PC „Code kopieren“, am Handy <b>Code einfügen …</b>.',
          '<b>Auswählen.</b> Unter „Was wird gesichert“ je Ordner <b>Laufend sichern</b>, <b>Einmal übertragen</b> oder <b>Aus</b>. Mehr Ordner mit <b>Weiteren Ordner sichern …</b>.',
          '<b>Wann.</b> Vorgabe: <b>Im Hintergrund sichern</b> und <b>Nur im WLAN</b>; auf Wunsch <b>Nur beim Laden</b>. Wohin die Fotos am PC kommen, steht unter „Die Fotos kommen nach“ – mit <b>Ändern …</b> wählst du einen anderen Ordner.'],
        img: ['d-handys', 'Handy verbinden: QR-Code am PC'] },
      { id: 'server', h: 'Server einrichten', intro: 'Der Unforget Server läuft auf Proxmox oder einem Linux-Rechner (Debian 12, x64). Er übernimmt, was sonst der PC macht – für die ganze Familie.',
        steps: [
          `<b>Container anlegen.</b> In der Proxmox-Shell (Knoten → Shell, als root) diese Zeile ausführen und <b>Standard</b> bestätigen: ${'{PX}'} Ohne Proxmox: <a href="server-de.html#install">Linux-Paket installieren</a>.`,
          '<b>Adresse und Code notieren.</b> Am Ende zeigt das Script die Adresse <code>http://&lt;Server-Adresse&gt;:8080</code> und den <b>Einrichtungs-Code</b>. Später zeigt ihn <code>journalctl -u unforget | grep Einrichtungs-Code</code> im Container.',
          '<b>Erster Start im Browser.</b> Die Adresse öffnen, Einrichtungs-Code, deinen Namen und ein Passwort eingeben, <b>Konto anlegen</b>. Das erste Konto ist Verwalter.',
          '<b>Vorhandene Fotos.</b> Liegen schon Fotos auf dem Server, fügst du den Ordner unter <b>Fotos → Alle Ordner → Ordner hinzufügen</b> hinzu. Freigaben (nächster Abschnitt) liest Unforget von selbst ein.',
          '<b>Selbst sichern.</b> Das Datenlaufwerk ist per Vorgabe nicht in der Proxmox-Sicherung. Sichere deine Fotos zusätzlich, z. B. mit ZFS-Snapshots.'],
        img: ['g-server', 'Erste Einrichtung im Browser: Einrichtungs-Code, Name, Passwort (Beispielwerte)'] },
      { id: 'users', h: 'Freigaben und Benutzer', intro: 'Ein Benutzer je Person. Er gilt im Browser, in der Windows-App, am Handy und im Windows-Explorer – immer mit demselben Passwort. Gemeinsames liegt in Freigaben.',
        steps: [
          '<b>Benutzer anlegen.</b> <b>Verwalten → Benutzer → Neuer Benutzer …</b>: Name und Passwort (mindestens 6 Zeichen). <b>Verwalter</b> nur für Personen, die Benutzer und Freigaben ändern sollen.',
          '<b>Eigene Freigabe.</b> „Eigene Freigabe anlegen“ ist vorgewählt: Dorthin sichern die Handys dieser Person, und nur sie hat Zugriff.',
          '<b>Gemeinsame Freigabe.</b> <b>Verwalten → Freigaben → Neue Freigabe …</b>, z. B. „public“ für alle oder „Familie“. Den Ordner legt Unforget auf dem Datenlaufwerk an.',
          '<b>Rechte vergeben.</b> Je Freigabe und Benutzer: <b>kein Zugriff</b>, <b>lesen</b> oder <b>lesen und schreiben</b>. Am Anfang darfst nur du. Änderungen gelten sofort.',
          '<b>Für den Windows-Explorer.</b> Unter <b>Freigaben</b> den Schalter <b>Im Windows-Netz anbieten (Samba)</b> einschalten – nach der Installation ist er aus.'],
        img: ['g-freigaben', 'Freigabe „Familie“ mit Rechten je Benutzer (Testbenutzer)'] },
      { id: 'drives', h: 'Netzlaufwerk in Windows und am Handy', intro: 'Die Freigaben des Servers erreichst du auch im Windows-Explorer und am Handy unter „Dateien“.',
        steps: [
          '<b>Windows: öffnen.</b> Im Explorer unter <b>Netzwerk</b> erscheint der Server. Fehlt er, in die Adresszeile <code>\\\\&lt;Server-Adresse&gt;\\&lt;Freigabe&gt;</code> eingeben.',
          '<b>Windows: anmelden.</b> Mit dem Namen, der unter <b>Verwalten → Benutzer</b> bei „Anmeldename im Explorer“ steht, und deinem Unforget-Passwort. „Anmeldedaten speichern“ anhaken.',
          '<b>Windows: als Laufwerk.</b> Rechtsklick auf die Freigabe → <b>Netzlaufwerk verbinden …</b> (unter Windows 11 erst „Weitere Optionen anzeigen“), Buchstaben wählen, z. B. Z:.',
          '<b>Handy.</b> <b>Dateien → Netzlaufwerk hinzufügen …</b>: Server (Name oder IP-Adresse), Freigabe, Benutzername, Passwort – oder <b>Im Netz suchen</b>. Dann <b>Verbinden</b>. Es geht SMB 2 und 3.',
          '<b>Dein Unforget-PC oder -Server</b> braucht am Handy kein Netzlaufwerk: Nach dem Verbinden steht er unter <b>Dateien</b> als eigener Ort.'],
        img: ['g-netz', 'Netzlaufwerk am Handy hinzufügen (Beispielwerte)', true] },
      { id: 'update', h: 'Aktualisieren', intro: 'Bei jedem Update bleiben Fotos, Benutzer, Freigaben und Einstellungen erhalten.',
        steps: [
          '<b>Windows.</b> <b>Einstellungen → Über → Jetzt nach Updates suchen</b>, dann <b>Jetzt installieren</b>. Unforget startet danach neu. Beim ersten Start fragt Unforget, ob es selbst nachsehen darf.',
          '<b>Handy.</b> Die neue APK von der <a href="de.html#download">Website</a> laden und installieren – über die alte drüber, alles bleibt.',
          '<b>Server.</b> Als Verwalter <b>Einstellungen → Über</b>: Gibt es eine neue Version, steht dort ein Hinweis mit <b>Jetzt aktualisieren</b>. Mit <b>Einmal am Tag nach Updates suchen</b> und <b>Automatisch aktualisieren</b> geht es von selbst – nachts, wenn gerade nichts eingelesen wird.',
          '<b>Sicher.</b> Der Server bewahrt die vorige Version auf. Startet die neue nicht, geht er von selbst zurück.',
          '<b>Ohne Browser.</b> <code>unforget-update</code> im Container oder <code>bash unforget.sh update &lt;CT-Nummer&gt;</code> am Proxmox-Host.'],
        img: ['g-update', 'Einstellungen → Über am Server: Updates und „Problem melden“'] },
      { id: 'space', h: 'Doppelte Dateien, Platz schaffen, Papierkorb', intro: 'Aufgeräumt wird immer über den Papierkorb – so lässt sich alles zurückholen.',
        steps: [
          '<b>Doppelte Dateien finden.</b> Am PC oder Server: <b>Fotos → Alle Ordner → Doppelte Dateien …</b> (oder <b>Einstellungen → Bibliothek</b>, dort steht die Zahl). Unforget vergleicht den Inhalt, nicht nur den Namen, und schlägt vor, welche Kopie bleibt.',
          '<b>Kopien wegräumen.</b> Auswahl prüfen, dann <b>… Kopien in den Papierkorb</b>.',
          '<b>Platz am Handy schaffen.</b> Am Handy <b>Dateien → Platz schaffen …</b> (beim Speicher des Handys) oder am PC unter <b>Handys</b>. Wählen: älter als, welche Arten, <b>Favoriten behalten</b>. Entfernt wird nur, was nachweislich auf deinem PC oder Server liegt; die Galerie zeigt es weiter.',
          '<b>Papierkorb.</b> Links <b>Papierkorb</b>: <b>Wiederherstellen</b> oder <b>Endgültig löschen</b>. Platz wird erst frei, wenn er geleert ist – mit <b>Papierkorb leeren</b>, in Freigaben und am Handy auch von selbst nach 30 Tagen.'],
        img: ['g-doppelt', 'Doppelte Dateien: je Bild bleibt eine Kopie, die anderen gehen in den Papierkorb (Testbilder)'] },
      { id: 'help', h: 'Wenn etwas nicht geht', intro: 'Die häufigsten Fälle – und was hilft.',
        help: [
          ['Das Handy findet den PC oder Server nicht', 'Sind beide im selben WLAN? Gäste-WLANs und manche Router trennen Geräte voneinander – dann ins normale WLAN wechseln. Ist der PC an und Unforget offen (oder „Mit Windows starten“ an)? Hast du bei der Frage von Windows nicht <b>Zulassen</b> gewählt, erlaube Unforget in der Windows-Firewall. Der Code gilt 15 Minuten – sonst einfach neu <b>Handy verbinden …</b>. Das Handy versucht es jede Minute neu.'],
          ['Das Netzlaufwerk fragt nach dem Passwort, oder die Rechte stimmen nicht', 'Anmelden mit dem „Anmeldename im Explorer“ (<b>Verwalten → Benutzer</b>) und dem Unforget-Passwort, nicht mit der Windows-Anmeldung. Windows meldet sich pro Server nur mit <b>einem</b> Benutzer an – wer zuerst verbunden war, gilt für alle Freigaben dieses Servers. Zum Wechseln die Laufwerke dieses Servers trennen und Windows ab- und wieder anmelden. Zum Ausprobieren mit einem anderen Benutzer das Handy oder einen zweiten PC nehmen. Geänderte Rechte gelten sofort.'],
          ['Die Platte ist voll', 'Unter <b>Verwalten → Freigaben</b> steht je Freigabe, wie viel belegt und frei ist. Doppelte Dateien wegräumen und den Papierkorb leeren – erst dann wird Platz frei. Mit dem Proxmox-Script angelegt: das Datenlaufwerk im Proxmox-GUI vergrößern (Container → Ressourcen → Laufwerk → Größe ändern). Am PC: unter <b>Handys</b> mit <b>Ändern …</b> einen Ordner auf einer anderen Platte wählen.'],
          ['Das Update hat nicht geklappt', 'Server: Startet die neue Version nicht, läuft Unforget von selbst wieder mit der vorigen – es ist nichts verloren. Bricht das Update vorher ab (Prüfsumme, Download, zu wenig Platz), wurde nichts verändert. Den Grund zeigt <code>journalctl -t unforget-update</code> im Container. Windows: das aktuelle <a href="https://github.com/SkaFUU/Unforget/releases/latest">Setup</a> laden und drüber installieren („Setup“, nicht „Update“). Handy: die APK noch einmal installieren.']],
        after: 'Hilft das nicht: <b>Einstellungen → Über → Problem melden …</b> – du siehst vorher genau, was mitgeht (ohne Dateinamen, Pfade, Namen und Orte). Oder schreib an <a href="mailto:support@mt-automation.at">support@mt-automation.at</a>.',
        img: ['g-hilfe', 'Problem melden: was mitgeschickt wird, steht im Fenster'] }],
  },
  en: {
    title: 'Unforget – guide: set up PC, phone and server',
    desc: 'Step by step: set up Unforget on the PC, connect your phone, Unforget Server with users and shares, network drives, updates, clean-up – and what to do when something doesn’t work.',
    h1: 'Guide.<br><span>Step by step.</span>',
    lead: 'From the first start to the network drive – explained briefly, in the words the app uses. The pictures show test data.',
    tocH: 'Contents', top: 'Back to top', home: 'Home',
    sec: [
      { id: 'pc', h: 'First steps on the PC', intro: 'Unforget for Windows shows your photos and documents and is where your phone backs up to.',
        steps: [
          '<b>Install.</b> Download <a href="index.html?en#download">Unforget Setup</a> and run it. If Windows says “Windows protected your PC”: <b>More info → Run anyway</b>.',
          '<b>Choose a folder.</b> On first start you see “Welcome to Unforget”. Under “View photos from here”, click <b>Add folder …</b> and pick your photo folder. Add more folders later under <b>Photos → All folders → Add folder</b>.',
          '<b>Let it read.</b> New photos show up right away. Unforget computes thumbnails, faces, picture content and text in the background – with many thousands of photos the first run takes a few hours. You can search before it’s done. The line at the bottom left shows the progress, and “Everything read in” at the end.',
          '<b>Nothing is uploaded.</b> Unforget only reads your folders. It goes online only if you allow it (map, place names, updates).',
          '<b>Keep it running.</b> So your phone can back up while the window is closed: <b>Settings → General → Start with Windows</b>.'],
        img: ['g-start', 'Unforget on the PC at first start: “Welcome to Unforget”'] },
      { id: 'phone', h: 'Connect your phone', intro: 'The phone backs up new photos and the folders you choose to your PC or server by itself – on your own Wi‑Fi, encrypted.',
        steps: [
          '<b>Install the app.</b> Get Unforget for Android on the phone (<a href="index.html?en#download">download</a>).',
          '<b>Show the code.</b> On the PC, <b>Connect phone …</b> – on the welcome screen or under <b>Phones</b> on the left. On the server, each person signs in in the browser and opens <b>Phones → Connect phone …</b>. The code is valid for 15 minutes. If Windows asks about the network: <b>Allow</b>.',
          '<b>Scan.</b> On the phone, tap <b>Backup → Connect to PC</b> and scan the code. Can’t scan? “Copy the code” on the PC, then <b>Paste code …</b> on the phone.',
          '<b>Choose.</b> Under “What is backed up”, set each folder to <b>Keep backed up</b>, <b>Transfer once</b> or <b>Off</b>. Add folders with <b>Back up another folder …</b>.',
          '<b>When.</b> By default: <b>Back up in the background</b> and <b>Wi-Fi only</b>; optionally <b>Only while charging</b>. Where the photos go on the PC is shown under “The photos go to” – <b>Change …</b> picks another folder.'],
        img: ['d-handys', 'Connect a phone: QR code on the PC'] },
      { id: 'server', h: 'Set up the server', intro: 'The Unforget Server runs on Proxmox or a Linux machine (Debian 12, x64). It does what the PC would otherwise do – for the whole family.',
        steps: [
          `<b>Create the container.</b> In the Proxmox shell (node → Shell, as root) run this line and confirm <b>Standard</b>: ${'{PX}'} Without Proxmox: <a href="server.html#install">install the Linux package</a>.`,
          '<b>Note address and code.</b> At the end the script shows the address <code>http://&lt;server-address&gt;:8080</code> and the <b>setup code</b>. Later, <code>journalctl -u unforget | grep Einrichtungs-Code</code> in the container shows it.',
          '<b>First start in the browser.</b> Open the address, enter the setup code, your name and a password, then <b>Create account</b>. The first account is the administrator.',
          '<b>Existing photos.</b> If there are photos on the server already, add the folder under <b>Photos → All folders → Add folder</b>. Unforget reads shares (next section) by itself.',
          '<b>Back up yourself.</b> By default the data drive is not part of Proxmox backups. Back up your photos separately, e.g. with ZFS snapshots.'],
        img: ['g-server', 'First setup in the browser: setup code, name, password (example values)'] },
      { id: 'users', h: 'Shares and users', intro: 'One user per person. It works in the browser, the Windows app, on the phone and in Windows Explorer – always with the same password. What you have in common goes into shares.',
        steps: [
          '<b>Add users.</b> <b>Manage → Users → New user …</b>: name and password (at least 6 characters). Tick <b>Administrator</b> only for people who should change users and shares.',
          '<b>Own share.</b> “Create own share” is preselected: that person’s phones back up there, and only they have access.',
          '<b>Shared folder.</b> <b>Manage → Shares → New share …</b>, e.g. “public” for everyone or “Family”. Unforget creates the folder on the data drive.',
          '<b>Set rights.</b> Per share and user: <b>no access</b>, <b>read</b> or <b>read and write</b>. At first only you have access. Changes apply right away.',
          '<b>For Windows Explorer.</b> Under <b>Shares</b>, switch on <b>Offer in the Windows network (Samba)</b> – it is off after installation.'],
        img: ['g-freigaben', 'Share “Familie” with rights per user (test users)'] },
      { id: 'drives', h: 'Network drive in Windows and on the phone', intro: 'You can also reach the server’s shares in Windows Explorer and on the phone under “Files”.',
        steps: [
          '<b>Windows: open.</b> The server appears in Explorer under <b>Network</b>. If it doesn’t, type <code>\\\\&lt;server-address&gt;\\&lt;share&gt;</code> into the address bar.',
          '<b>Windows: sign in.</b> With the name shown under <b>Manage → Users</b> as “Sign-in name in Explorer”, and your Unforget password. Tick “Remember my credentials”.',
          '<b>Windows: as a drive.</b> Right-click the share → <b>Map network drive …</b> (on Windows 11 first “Show more options”) and pick a letter, e.g. Z:.',
          '<b>Phone.</b> <b>Files → Add network drive …</b>: server (name or IP address), share, user name, password – or <b>Search the network</b>. Then <b>Connect</b>. SMB 2 and 3 are supported.',
          '<b>Your own Unforget PC or server</b> needs no network drive on the phone: once connected, it shows up under <b>Files</b> as a place of its own.'],
        img: ['g-netz', 'Adding a network drive on the phone (example values)', true] },
      { id: 'update', h: 'Updating', intro: 'Every update keeps your photos, users, shares and settings.',
        steps: [
          '<b>Windows.</b> <b>Settings → About → Check for updates now</b>, then <b>Install now</b>. Unforget restarts afterwards. On first start Unforget asks whether it may check by itself.',
          '<b>Phone.</b> Download the new APK from the <a href="index.html?en#download">website</a> and install it over the old one – everything stays.',
          '<b>Server.</b> As administrator, <b>Settings → About</b>: when there is a new version, a notice with <b>Update now</b> appears. With <b>Check for updates once a day</b> and <b>Update automatically</b> it happens by itself – at night, when nothing is being read in.',
          '<b>Safe.</b> The server keeps the previous version. If the new one doesn’t start, it goes back by itself.',
          '<b>Without the browser.</b> <code>unforget-update</code> in the container or <code>bash unforget.sh update &lt;CT number&gt;</code> on the Proxmox host.'],
        img: ['g-update', 'Settings → About on the server: updates and “Report a problem”'] },
      { id: 'space', h: 'Duplicate files, free up space, trash', intro: 'Clean-up always goes through the trash – so everything can be brought back.',
        steps: [
          '<b>Find duplicate files.</b> On the PC or server: <b>Photos → All folders → Duplicate files …</b> (or <b>Settings → Library</b>, which shows the count). Unforget compares the content, not just the name, and suggests which copy stays.',
          '<b>Clear the copies.</b> Check the selection, then <b>… copies to the trash</b>.',
          '<b>Free up space on the phone.</b> On the phone, <b>Files → Free up space …</b> (at the phone’s storage) or on the PC under <b>Phones</b>. Choose: older than, which kinds, <b>Keep favourites</b>. Only what is verifiably on your PC or server is removed; the gallery keeps showing it.',
          '<b>Trash.</b> <b>Trash</b> on the left: <b>Restore</b> or <b>Delete permanently</b>. Space is freed only once it is emptied – with <b>Empty trash</b>, and in shares and on the phone also by itself after 30 days.'],
        img: ['g-doppelt', 'Duplicate files: one copy of each picture stays, the others go to the trash (test pictures)'] },
      { id: 'help', h: 'When something doesn’t work', intro: 'The most common cases – and what helps.',
        help: [
          ['The phone can’t find the PC or server', 'Are both on the same Wi‑Fi? Guest networks and some routers keep devices apart – switch to your normal Wi‑Fi. Is the PC on and Unforget open (or “Start with Windows” on)? If you didn’t choose <b>Allow</b> when Windows asked, allow Unforget in the Windows firewall. The code is valid for 15 minutes – otherwise just <b>Connect phone …</b> again. The phone tries again every minute.'],
          ['The network drive keeps asking for the password, or rights don’t apply', 'Sign in with the “Sign-in name in Explorer” (<b>Manage → Users</b>) and the Unforget password, not with your Windows sign-in. Windows signs in to a server with only <b>one</b> user – whoever connected first applies to all shares of that server. To switch, disconnect that server’s drives and sign out of Windows and back in. To try another user, use the phone or a second PC. Changed rights apply right away.'],
          ['The disk is full', 'Under <b>Manage → Shares</b> you see per share how much is used and free. Clear duplicate files and empty the trash – only then is space freed. Created with the Proxmox script: enlarge the data drive in the Proxmox GUI (container → Resources → drive → Resize). On the PC: under <b>Phones</b>, use <b>Change …</b> to pick a folder on another disk.'],
          ['The update didn’t work', 'Server: if the new version doesn’t start, Unforget goes back to the previous one by itself – nothing is lost. If the update stops earlier (checksum, download, not enough space), nothing was changed. <code>journalctl -t unforget-update</code> in the container shows why. Windows: download the current <a href="https://github.com/SkaFUU/Unforget/releases/latest">Setup</a> and install it over the old one (“Setup”, not “Update”). Phone: install the APK again.']],
        after: 'Still stuck? <b>Settings → About → Report a problem …</b> – you see exactly what is included before sending (no file names, paths, names or places). Or write to <a href="mailto:support@mt-automation.at">support@mt-automation.at</a>.',
        img: ['g-hilfe', 'Report a problem: the window shows what will be sent'] }],
  },
};
function gpic(lang, [name, alt, phone]) {
  const [w, h] = phone ? SIZE.p : SIZE.d;
  const b = `img/${lang}/${name}-hell`;
  return `<figure class="pic${phone ? ' phone' : ''}"><picture><source type="image/webp" srcset="${b}.webp?v=${V}"><img src="${b}.jpg?v=${V}" alt="${alt}" width="${w}" height="${h}" loading="lazy" decoding="async"></picture></figure>`;
}
function guide(lang) {
  const L = T[lang], g = G[lang];
  const homeHref = L.file === 'index.html' ? 'index.html?en' : 'de.html';
  const px = `</p>${codebox(L, PX_CMD)}<p>`;
  const sec = (s, i) => `  <section class="part g-sec" id="${s.id}">
    <h2><span class="g-num">${i + 1}</span>${s.h}</h2>
    <p class="intro">${s.intro}</p>
    <div class="g-row${s.img[2] ? ' phone-pic' : ''}">
      <div class="g-txt">${s.steps ? `<ol class="g-steps">${s.steps.map(x => `\n        <li><p>${x.replace('{PX}', px)}</p></li>`).join('')}\n      </ol>` : ''}${s.help ? `<div class="g-help">${s.help.map(([q, a]) => `\n        <div><h3>${q}</h3><p>${a}</p></div>`).join('')}\n      </div>` : ''}${s.after ? `\n      <p class="note">${s.after}</p>` : ''}</div>
      ${gpic(lang, s.img)}
    </div>
    <p class="g-top"><a href="#main">↑ ${g.top}</a></p>
  </section>`;
  return `${head(L, lang, g.title, g.desc, 'guide.html', 'anleitung.html')}
${header(homeHref, [[homeHref, g.home], [L.srvFile, L.nav.server]], L.otherGuide, L.otherLabel, lang)}

<section class="hero g-hero"><div class="wrap">
  <h1>${g.h1}</h1>
  <p class="lead">${g.lead}</p>
</div></section>

<main class="wrap" id="main">
  <nav class="toc" aria-label="${g.tocH}"><h2>${g.tocH}</h2><ol>${g.sec.map(s => `\n    <li><a href="#${s.id}">${s.h}</a></li>`).join('')}
  </ol></nav>

${g.sec.map(sec).join('\n\n')}
</main>

${footer(L)}`;
}

// ---------------------------------------------------------------- Play-Link (Schalter oben)
if (PLAY_URL) {
  const P = {
    de: { b: ['Google Play', 'Android 7+ · kostenlos'], alt: `Ohne Play Store: <a href="${DL.apk}">APK ${APK_V} direkt laden</a>`, now: 'Im Google Play Store',
      dl: `Im <a href="${PLAY_URL}"><b>Google Play Store</b></a> installieren (Android 7 oder neuer, 64 Bit). Ohne Play Store: <a href="${DL.apk}"><b>Unforget-${APK_V}-arm64.apk</b></a> (rund 66 MB) am Handy laden, öffnen und die Installation aus dieser Quelle erlauben – dieselbe App mit demselben Signaturschlüssel.` },
    en: { b: ['Google Play', 'Android 7+ · free'], alt: `Without the Play Store: <a href="${DL.apk}">download APK ${APK_V} directly</a>`, now: 'On Google Play',
      dl: `Install it from <a href="${PLAY_URL}"><b>Google Play</b></a> (Android 7 or newer, 64-bit). Without the Play Store: download <a href="${DL.apk}"><b>Unforget-${APK_V}-arm64.apk</b></a> (about 66 MB) on the phone, open it and allow installing from this source – the same app with the same signing key.` },
  };
  for (const lang of ['de', 'en']) {
    const L = T[lang], p = P[lang];
    L.b.apk = L.s.b.apk = p.b;
    L.apkAlt = p.alt;
    L.dlApk = p.dl;
    L.road[1][2] = L.road[1][2].filter(x => !/Google Play/.test(x));
    L.road[0][2] = [...L.road[0][2], p.now];
  }
}
const APK_HREF = PLAY_URL || DL.apk;

// README (store/releases-readme*.md): Bloecke zwischen <!-- play-x --> und <!-- /play-x --> je nach Schalter
const README = {
  de: { badge: ['', `<a href="${PLAY_URL}"><img src="https://img.shields.io/badge/Google%20Play-Unforget-3557d4" alt="Unforget bei Google Play"></a>`],
    android: [`**Android** – [\`Unforget-${APK_V}-arm64.apk\`](${DL.apk}) am Handy laden (Android 7 oder neuer, 64 Bit), öffnen und die Installation aus dieser Quelle erlauben. Google Play folgt, mit demselben Signaturschlüssel.`,
      `**Android** – [Unforget im Google Play Store](${PLAY_URL}) installieren (Android 7 oder neuer, 64 Bit). Ohne Play Store: [\`Unforget-${APK_V}-arm64.apk\`](${DL.apk}) am Handy laden, öffnen und die Installation aus dieser Quelle erlauben – dieselbe App mit demselben Signaturschlüssel.`] },
  en: { badge: ['', `<a href="${PLAY_URL}"><img src="https://img.shields.io/badge/Google%20Play-Unforget-3557d4" alt="Unforget on Google Play"></a>`],
    android: [`**Android** – download [\`Unforget-${APK_V}-arm64.apk\`](${DL.apk}) on the phone (Android 7 or newer, 64-bit), open it and allow installing from this source. Google Play is to follow; it uses the same signing key.`,
      `**Android** – install [Unforget from Google Play](${PLAY_URL}) (Android 7 or newer, 64-bit). Without the Play Store: download [\`Unforget-${APK_V}-arm64.apk\`](${DL.apk}) on the phone, open it and allow installing from this source – the same app with the same signing key.`] },
};
function readme(lang) {
  const src = path.resolve(root, '..', lang === 'de' ? 'releases-readme.de.md' : 'releases-readme.md');
  let md = fs.readFileSync(src, 'utf8');
  for (const [k, v] of Object.entries(README[lang])) {
    const re = new RegExp(`(<!-- play-${k} -->)[\\s\\S]*?(<!-- /play-${k} -->)`);
    if (!re.test(md)) throw new Error(`${path.basename(src)}: Block play-${k} fehlt`);
    // Markdown-Absatz braucht eigene Zeilen (Zeile mit <!-- am Anfang waere sonst ein HTML-Block); Badge steht im <p>
    const val = v[PLAY_URL ? 1 : 0];
    md = md.replace(re, (_, a, b) => a + (k === 'android' ? `\n${val}\n` : val) + b);
  }
  // Windows-Link und Server-Paket (wget + sha256sum) stehen fest im Text – auf V/SHA ziehen, fehlt etwas: abbrechen
  const fix = [
    [/releases\/download\/v\d+\.\d+\.\d+\/(?!Unforget-\d+\.\d+\.\d+-arm64\.apk)/g, `releases/download/v${V}/`],
    [/Unforget-Setup-\d+\.\d+\.\d+\.exe/g, `Unforget-Setup-${V}.exe`],
    [/echo "[0-9a-f]{64}  unforget-server-linux-x64\.tar\.gz"/g, `echo "${SHA}  unforget-server-linux-x64.tar.gz"`],
  ];
  for (const [re, val] of fix) {
    if (!re.test(md)) throw new Error(`${path.basename(src)}: ${re} fehlt`);
    md = md.replace(re, val);
  }
  fs.writeFileSync(OUT === root ? src : path.join(OUT, lang === 'de' ? 'README.de.md' : 'README.md'), md);
}

fs.mkdirSync(OUT, { recursive: true });
for (const lang of ['de', 'en']) {
  fs.writeFileSync(path.join(OUT, T[lang].file), home(lang));
  fs.writeFileSync(path.join(OUT, T[lang].srvFile), server(lang));
  fs.writeFileSync(path.join(OUT, T[lang].guideFile), guide(lang));
  readme(lang);
  console.log(lang, T[lang].file, T[lang].srvFile, T[lang].guideFile, PLAY_URL ? '(Play-Link AN)' : '(Play-Link aus)', OUT === root ? '' : '→ ' + OUT);
}
