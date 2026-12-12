// Prüf-Rundgang durch die ganze Oberfläche (0.4-Prüfung, wiederverwendbar für jede Version). Nur Testdaten.
//
// EIN BEFEHL (Server-Browser, PC-App, Handy-Ansicht; Testhandy, wenn per USB da und Unforget mit WebView-Devtools läuft):
//   node tools/ui-check/tour.mjs
// Ergebnis: <out>/bericht.md (Funde je Art, zusammengefasst über Größen/Themen), <out>/funde.json, <out>/gesehen.json
//   (welche Knöpfe/Dialoge wo erreicht wurden – für tools/ui-check/inventory.mjs --seen), Bildschirmfotos:
//   <out>/shots/<ziel>/<größe>-<thema>/<nr>-<zustand>.png (alle Zustände, zum Ansehen) und <out>/marks/<fund>.png
//   (Fund rosa umrandet). Exit 1, wenn es Blocker oder schwere Funde gibt.
//
// Ziele (--targets, Komma-Liste; Vorgabe server,servermob,pc,pcmob,phone):
//   server     eigener unforget-server (target/release, sonst debug) mit Testdaten, Edge headless 1920×1080, 1280×800, 800×900
//   servermob  derselbe Server, Edge als Handy (360/412 dp, Schrift 100/130 %)
//   pc         eigene Windows-App (target/release/unforget.exe) mit eigenem Datenordner, eigenem WebView2-Profil, CDP;
//              die installierte App des Nutzers wird nie angefasst (eigene Instanz nur über ihren Pfad/PID beendet)
//   pcmob      dieselbe PC-App in Handy-Größe (App.mobile nachgestellt)
//   phone      Testhandy (adb, --serial): Unforget muss laufen (Devtools-Build: node tools/android.mjs --release --abi arm64
//              --devtools); Größe = wie am Gerät eingestellt (wm density / font_scale vorher setzen)
//   url        fremder Server: --url http://host:port --user <konto> --pass <passwort> (z. B. ein Test-Server mit Prüfkonto);
//              frischer Server ohne Konto: zusätzlich --code <Einrichtungs-Code> (legt das Konto an)
// Optionen:
//   --out <ordner>        Vorgabe %TEMP%/uf-tour/<zeit>
//   --themes light,dark   --lang de|en       --sizes 1280x800,360@100 (Teilmenge der Größen)
//   --ui <ordner>         Oberfläche für den eigenen Server (z. B. alter Stand: git archive <commit> ui | tar -x)
//   --no-sweep            nur die festen Zustände, nicht jeden Knopf
//   --no-flows            ohne Abläufe (Dateien anlegen/umbenennen/löschen, Textdatei, Suche, Personen, Alben, bewegtes
//                         Foto, Bearbeiten, Papierkorb, Fehlerfälle, Server: Benutzer/Freigabe/Rechte; danach Server aus)
//   --no-states           nur Abläufe
//   --only <zustand,…>    nur diese Zustände     --serial <gerät>   --keep (Instanzen am Ende laufen lassen)
//   --pc-exe <exe>        andere unforget.exe    --server-exe <exe>
// Beispiele:
//   alter Stand vor 185d972 (Klick-Blocker):  git archive 185d972^ ui | tar -x -C %TEMP%\uf-alt  →  --ui %TEMP%\uf-alt\ui
//   Test-Server: node tools/ui-check/tour.mjs --targets url --url http://192.168.1.53:8080 --user Testpruefer --pass …
//
// Was geprüft wird (je Zustand, Größe, Thema): Klick-Blocker (elementFromPoint der Mitte jedes Bedienelements),
// ungefragt offene Ebene, Text über Text / über Bedienelement, abgeschnittene Texte, Text < 6 px am Rand eines Kastens,
// Rahmen im Rahmen, Kontrast < 4,5:1 (groß 3:1), Handy: Ziele < 40×40 px, waagrechtes Scrollen, JS-Fehler und
// Konsolen-Warnungen, Anfragen > 2 s oder ohne Antwort, leere Ansichten, Esc (Handy: Zurück) schließt die oberste Ebene.
// Rundgang (sweep): in jeder Ansicht jeden Knopf einmal drücken (gleiche Knöpfe nur einmal, gefährliche nie: Abmelden,
// Beenden, Update, Entkoppeln, Papierkorb leeren …), entstehende Dialoge/Menüe prüfen, Menüpunkte eine Ebene tiefer,
// Schalter an und wieder aus. Befehle mit Wirkung nach außen (Explorer, Zwischenablage, Autostart, Teilen, Update …)
// sind in der Testinstanz abgeklemmt.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { pageCheck, pageLayers, pageMark, pageUnmark, pageTriggers, pageFocusOne } from './tour-page.mjs';
import { runFlows } from './tour-flows.mjs';

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/(\w:)/, '$1')), '../..');
const argv = process.argv.slice(2);
const opt = (n, d) => { const i = argv.indexOf(n); return i >= 0 ? argv[i + 1] : d; };
const flag = n => argv.includes(n);
const stamp = new Date().toISOString().slice(0, 16).replace(/[:T]/g, '-');
const OUT = path.resolve(opt('--out', path.join(os.tmpdir(), 'uf-tour', stamp)));
const TARGETS = opt('--targets', 'server,servermob,pc,pcmob,phone').split(',');
const THEMES = opt('--themes', 'light,dark').split(',');
const LANG = opt('--lang', 'de');
const ONLY = opt('--only')?.split(',');
const SIZES_ONLY = opt('--sizes')?.split(',');
const SWEEP = !flag('--no-sweep');
// 0.4.2: Fokus-Zustände per Tab prüfen (--no-focus aus); je Zustand höchstens so viele Tab-Schritte
const FOCUS = !flag('--no-focus');
const FOCUS_MAX = +opt('--focus-max', '30');
const sleep = ms => new Promise(r => setTimeout(r, ms));
const OFF = +opt('--port-offset', '0');   // für mehrere Läufe gleichzeitig
const ADB = path.join(process.env.LOCALAPPDATA || '', 'Android', 'Sdk', 'platform-tools', 'adb.exe');
const EDGE = ['C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', 'C:/Program Files/Microsoft/Edge/Application/msedge.exe', 'C:/Program Files/Google/Chrome/Application/chrome.exe'].find(p => fs.existsSync(p));
fs.mkdirSync(OUT, { recursive: true });
const logf = path.join(OUT, 'log.txt');
const log = (...a) => { const s = a.join(' '); console.log(s); fs.appendFileSync(logf, s + '\n'); };

// gefährliche Knöpfe/Menüpunkte: nie drücken
const DENY = 'verbinden|connect|in den papierkorb|abmelden|log ?out|sign out|beenden|^quit|update|aktualisieren|neu starten|restart|entkoppeln|unpair|papierkorb leeren|empty (the )?trash|endgültig|permanently|alles zurücksetzen|reset all|konto löschen|delete account|im explorer|in explorer|im ordner zeigen|show in folder|öffnen mit|open with|teilen|share|zwischenablage|clipboard|problem senden|herunterladen|download|github|website|webseite|datenschutzerklärung|privacy policy|zugriff auf alle dateien|all files access|einstellungen öffnen|open settings|hochladen|upload|^schließen$|^close$|scan|qr';
// Befehle, die in der Testinstanz nichts nach außen tun dürfen (Tauri: PC/Handy)
const BLOCK = ['reveal_path', 'show_in_folder', 'open_external', 'open_system', 'fm_open', 'net_open', 'phone_open', 'remote_open', 'server_open',
  'update_install', 'share_files', 'file_share', 'fm_share', 'fv_share', 'report_share', 'copy_clipboard', 'autostart_set', 'bg_apply', 'app_leave',
  'files_access_request', 'media_access_request', 'phone_ask_access', 'packs_install', 'packs_remove', 'sync_unpair', 'report_save'];
const GUARD = `(() => {
  if (window.__tourGuard) return 'schon';
  window.__tourGuard = true;
  window.__tourBlocked = [];
  const inv = Api.invoke;
  const BLOCK = new Set(${JSON.stringify(BLOCK)});
  Api.invoke = (cmd, args) => {
    if (BLOCK.has(cmd)) { window.__tourBlocked.push(cmd); return Promise.reject('Prüf-Rundgang: ' + cmd + ' abgeklemmt'); }
    if (cmd === 'update_check' && window.__tourUpdate !== undefined) return Promise.resolve(window.__tourUpdate);
    return inv(cmd, args);
  };
  if (Api.desktop) Api.pickFolder = () => Promise.resolve(null);
  window.open = (u) => { window.__tourBlocked.push('window.open ' + u); return null; };
  return 'ok';
})()`;

// ---------------------------------------------------------------- CDP
class Page {
  constructor(wsUrl, name) { this.wsUrl = wsUrl; this.name = name; this.id = 0; this.wait = new Map(); this.errors = []; this.net = new Map(); this.slow = []; this.handlers = []; }
  async open() {
    this.ws = new WebSocket(this.wsUrl);
    await new Promise((r, j) => { this.ws.onopen = r; this.ws.onerror = j; });
    this.ws.onmessage = m => this.msg(JSON.parse(m.data));
    this.ws.onclose = () => { this.closed = true; for (const f of this.wait.values()) f({ error: 'geschlossen' }); };
    await this.call('Runtime.enable');
    await this.call('Network.enable');
    await this.call('Log.enable');
    await this.call('Page.enable');
    await this.call('Page.setInterceptFileChooserDialog', { enabled: true }).catch(() => {});
    // 0.4.2: Fenster gilt als fokussiert (ohne Fenster sonst nie :focus-visible) – für die Fokus-Prüfung
    await this.call('Emulation.setFocusEmulationEnabled', { enabled: true }).catch(() => {});
    await sleep(300);
    this.errors = [];   // Runtime.enable liefert alte Fehler nach
    return this;
  }
  msg(d) {
    if (d.id && this.wait.has(d.id)) { const f = this.wait.get(d.id); this.wait.delete(d.id); f(d.error ? { error: d.error } : d.result); return; }
    const p = d.params;
    if (d.method === 'Runtime.exceptionThrown') this.errors.push({ kind: 'JS-Fehler', text: (p.exceptionDetails.exception?.description || p.exceptionDetails.text || '').split('\n').slice(0, 2).join(' ') });
    else if (d.method === 'Runtime.consoleAPICalled' && (p.type === 'error' || p.type === 'warning' || p.type === 'assert')) this.errors.push({ kind: p.type === 'warning' ? 'Konsole-Warnung' : 'Konsole-Fehler', text: p.args.map(a => a.value ?? a.description ?? '').join(' ').slice(0, 300) });
    else if (d.method === 'Log.entryAdded' && (p.entry.level === 'error' || p.entry.level === 'warning') && !/favicon/.test(p.entry.url || '')) this.errors.push({ kind: p.entry.level === 'warning' ? 'Konsole-Warnung' : 'Konsole-Fehler', text: (p.entry.text + ' ' + (p.entry.url || '')).slice(0, 300) });
    else if (d.method === 'Network.requestWillBeSent') {
      const u = p.request.url;
      if (/api\/events|^data:|^blob:|^devtools|^chrome|tile\.openstreetmap|\/tiles?\//.test(u)) return;
      let cmd = '';
      if (/ipc\.localhost/.test(u)) { try { cmd = JSON.parse(p.request.postData || '{}').cmd || ''; } catch { /* egal */ } if (!cmd) cmd = u.split('/').pop(); }
      this.net.set(p.requestId, { url: u, cmd, t: p.timestamp });
    } else if (d.method === 'Network.loadingFinished' || d.method === 'Network.loadingFailed') {
      const r = this.net.get(p.requestId); if (!r) return;
      this.net.delete(p.requestId);
      const ms = Math.round((p.timestamp - r.t) * 1000);
      const what = r.cmd ? 'Befehl ' + r.cmd : r.url.replace(/^https?:\/\/[^/]+/, '').replace(/[?].*$/, '').replace(/\/[0-9a-f-]{6,}|\/\d+/g, '/…');
      if (d.method === 'Network.loadingFailed' && !p.canceled && !/ERR_ABORTED/.test(p.errorText)) this.slow.push({ kind: 'Anfrage ohne Antwort', text: what + ' (' + p.errorText + ')' });
      else if (ms > 2000) this.slow.push({ kind: 'Anfrage langsam', text: what + ' ' + ms + ' ms' });
    } else if (d.method === 'Network.responseReceived' && p.response.status >= 400 && !/favicon/.test(p.response.url)) {
      const r = this.net.get(p.requestId);
      this.slow.push({ kind: 'Anfrage Fehler', text: (r?.cmd ? 'Befehl ' + r.cmd : p.response.url.replace(/^https?:\/\/[^/]+/, '').replace(/[?].*$/, '')) + ' → HTTP ' + p.response.status });
    }
  }
  call(method, params = {}, timeout = 60000) {
    if (this.closed) return Promise.resolve({ error: 'geschlossen' });
    return new Promise(res => {
      const my = ++this.id;
      const t = setTimeout(() => { if (this.wait.has(my)) { this.wait.delete(my); res({ error: 'Zeitüberschreitung ' + method }); } }, timeout);
      this.wait.set(my, v => { clearTimeout(t); res(v); });
      this.ws.send(JSON.stringify({ id: my, method, params }));
    });
  }
  async ev(code, timeout = 60000) {
    const r = await this.call('Runtime.evaluate', { expression: `(async () => { const sleep = ms => new Promise(r => setTimeout(r, ms)); const $ = s => document.querySelector(s), $$ = s => [...document.querySelectorAll(s)]; ${code} })()`, awaitPromise: true, returnByValue: true }, timeout);
    if (r.error) throw new Error(r.error.message || String(r.error));
    if (r.exceptionDetails) throw new Error((r.exceptionDetails.exception?.description || r.exceptionDetails.text || '').split('\n')[0]);
    return r.result?.value;
  }
  async fn(f, arg) { return this.ev(`return (${f.toString()})(${JSON.stringify(arg ?? null)})`); }
  async shot(file) {
    const s = await this.call('Page.captureScreenshot', { format: 'png' }, 30000);
    if (s?.data) { fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, Buffer.from(s.data, 'base64')); return file; }
    return null;
  }
  async click(x, y) {
    for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) await this.call('Input.dispatchMouseEvent', { type, x, y, button: type === 'mouseMoved' ? 'none' : 'left', clickCount: 1 });
  }
  async key(key, code = key, vk = 0) {
    await this.call('Input.dispatchKeyEvent', { type: 'rawKeyDown', key, code, windowsVirtualKeyCode: vk, nativeVirtualKeyCode: vk });
    await this.call('Input.dispatchKeyEvent', { type: 'keyUp', key, code, windowsVirtualKeyCode: vk, nativeVirtualKeyCode: vk });
  }
  takeErrors() { const e = [...this.errors, ...this.slow]; this.errors = []; this.slow = []; return e; }
  close() { try { this.ws.close(); } catch { /* egal */ } }
}
async function cdpList(port) { return (await fetch(`http://127.0.0.1:${port}/json`)).json(); }
async function waitPage(port, filter, ms = 60000) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    try { const l = await cdpList(port); const p = l.find(t => t.type === 'page' && filter(t)); if (p) return p; } catch { /* noch nicht */ }
    await sleep(500);
  }
  throw new Error('keine Seite auf CDP-Port ' + port);
}

// ---------------------------------------------------------------- Testdaten
// Testdaten NICHT unter %TEMP%: die Windows-Speicheroptimierung löscht dort alte Dateien (01.12.2026: von 76 Bildern
// blieb eines, die Dokumente waren weg – die Läufe danach hatten unbemerkt fast keine Testdaten)
const TESTDATA = path.join(process.env.LOCALAPPDATA || os.homedir(), 'uf-testdaten');
const SRC_FOTOS = opt('--fotos', path.join(TESTDATA, 'fotos', 'Kamera'));   // künstliche Bilder (Ziffern auf Farbverlauf)
const SRC_DOCS = opt('--docs', path.join(TESTDATA, 'docs'));                 // erfundene Dokumente
// zu wenig Testdaten: abbrechen statt still mit fast leerer Bibliothek zu prüfen
{
  const n = d => { try { return fs.readdirSync(d).filter(x => !x.startsWith('.')).length; } catch { return 0; } };
  if (!opt('--fotos') && n(SRC_FOTOS) < 50) { console.error(`Testfotos fehlen oder unvollständig (${n(SRC_FOTOS)} in ${SRC_FOTOS}, erwartet 76) – siehe ${path.join(TESTDATA, 'LIESMICH.txt')}`); process.exit(2); }
  if (!opt('--docs') && n(SRC_DOCS) < 5) { console.error(`Testdokumente fehlen (${n(SRC_DOCS)} in ${SRC_DOCS})`); process.exit(2); }
}
const FIX = path.join(ROOT, 'src-tauri', 'crates', 'uf-core', 'tests', 'fixtures');
function copyDir(a, b, filter = () => true) {
  fs.mkdirSync(b, { recursive: true });
  for (const n of fs.readdirSync(a)) {
    const s = path.join(a, n), d = path.join(b, n);
    if (fs.statSync(s).isDirectory()) copyDir(s, d, filter); else if (filter(n)) fs.copyFileSync(s, d);
  }
}
function makeRoots(base) {
  fs.rmSync(base, { recursive: true, force: true });
  const fotos = path.join(base, 'Fotos'), docs = path.join(base, 'Dokumente'), files = path.join(base, 'Dateien');
  if (fs.existsSync(SRC_FOTOS)) copyDir(SRC_FOTOS, path.join(fotos, 'Kamera'), n => /\.jpe?g$/i.test(n));
  // 0.4.5 Doppelte Dateien: drei Kamera-Bilder noch einmal unter „Download“, eins als „… (1).jpg“ daneben
  {
    const kam = path.join(fotos, 'Kamera'), dl = path.join(fotos, 'Download');
    const jpgs = fs.existsSync(kam) ? fs.readdirSync(kam).filter(n => /\.jpe?g$/i.test(n)).sort().slice(0, 3) : [];
    if (jpgs.length) fs.mkdirSync(dl, { recursive: true });
    for (const n of jpgs) fs.copyFileSync(path.join(kam, n), path.join(dl, n));
    if (jpgs[0]) fs.copyFileSync(path.join(kam, jpgs[0]), path.join(kam, jpgs[0].replace(/(\.jpe?g)$/i, ' (1)$1')));
    // von „Ordnen“ beiseitegelegt (nicht eingelesen, erscheint nur in „Doppelte Dateien“)
    if (jpgs[1]) { const dd = path.join(fotos, '_Duplikate', 'Kamera'); fs.mkdirSync(dd, { recursive: true }); fs.copyFileSync(path.join(kam, jpgs[1]), path.join(dd, jpgs[1])); }
  }
  // Format-Fixtures: alle Bildarten, Videos, bewegte Fotos (öffentliche Quellen, siehe fixtures/SOURCES.md)
  for (const sub of ['gen', 'src']) if (fs.existsSync(path.join(FIX, sub))) copyDir(path.join(FIX, sub), path.join(fotos, 'Formate'), n => !/\.json$/.test(n));
  if (fs.existsSync(SRC_DOCS)) copyDir(SRC_DOCS, docs, n => !n.startsWith('~$') && !/\.json$/.test(n));
  else copyDir(path.join(FIX, 'docs'), docs);
  // Dateien: Texte, sehr lange Namen, leerer Ordner, sehr viele Einträge
  const t = path.join(files, 'Texte'); fs.mkdirSync(t, { recursive: true });
  fs.writeFileSync(path.join(t, 'notiz.txt'), 'Hallo Unforget!\n');                                  // 17 Byte
  fs.writeFileSync(path.join(t, 'umlaute-cp1252.txt'), Buffer.from('Grüße aus Österreich – Äpfel\r\n', 'latin1'));
  fs.writeFileSync(path.join(t, 'liste.md'), '# Einkauf\n\n' + Array.from({ length: 200 }, (_, i) => `- Punkt ${i + 1}`).join('\n') + '\n');
  fs.writeFileSync(path.join(t, 'daten.csv'), 'Datum;Betrag\n2026-11-01;12,50\n');
  const long = 'Ein sehr langer Dateiname für die Prüfung der Oberfläche mit Umlauten äöü und noch mehr Wörtern damit er sicher nicht passt';
  fs.writeFileSync(path.join(files, long + '.txt'), 'lang\n');
  fs.mkdirSync(path.join(files, 'Ordner mit einem ausgesprochen langen Namen, der in keine Spalte passt und umbrechen muss'), { recursive: true });
  fs.mkdirSync(path.join(files, 'Leer'), { recursive: true });
  const many = path.join(files, 'Viele'); fs.mkdirSync(many, { recursive: true });
  for (let i = 1; i <= 1500; i++) fs.writeFileSync(path.join(many, `eintrag-${String(i).padStart(4, '0')}.txt`), String(i));
  copyDir(path.join(fotos, 'Kamera'), path.join(files, 'Bilder'), n => /_1000[0-9]\.jpg$/.test(n));
  for (const n of ['video-rotated.mp4', 'motion-pixel.jpg']) if (fs.existsSync(path.join(fotos, 'Formate', n))) fs.copyFileSync(path.join(fotos, 'Formate', n), path.join(files, 'Bilder', n));
  const pdf = fs.readdirSync(docs).find(n => /\.pdf$/i.test(n)); if (pdf) fs.copyFileSync(path.join(docs, pdf), path.join(files, pdf));
  return { fotos, docs, files };
}

// ---------------------------------------------------------------- Größen
const DESK = [[1920, 1080], [1280, 800], [800, 900]].map(([w, h]) => ({ key: `${w}x${h}`, w, h, mobile: false, main: w === 1280 }));
// Schrift 130 % wie in mobile-layout.mjs: schmalere CSS-Breite bei gleichem Bild
const MOB = [[360, 100], [360, 130], [412, 100], [412, 130]].map(([d, f]) => ({ key: `${d}@${f}`, w: Math.round(d * 100 / f), h: Math.round(800 * 100 / f), dsf: 2.625 * f / 100, mobile: true, main: d === 360 && f === 100 }));
// 0.4.4 Querformat (nur mit --sizes 800x360q, z. B. für die Video-Leiste)
MOB.push({ key: '800x360q', w: 800, h: 360, dsf: 2.625, mobile: true, main: false, extra: true });
const pickSizes = l => SIZES_ONLY ? l.filter(s => SIZES_ONLY.includes(s.key)) : l.filter(s => !s.extra);

// ---------------------------------------------------------------- Zustände
// when(ctx): ctx = { mobile, server, tauri, phoneApp, desktop }; layer: Zustand öffnet absichtlich eine Ebene (dann Esc-Test)
const S = (id, prep, o = {}) => ({ id, prep, layer: false, sweep: false, when: () => true, ...o });
// (auch den Ordner-Chip in „Fotos“ zurück auf „Alle“ und Suche/Filter leeren: der Rundgang drückt „Kamera“ und
// „Favoriten“, die Wahl bleibt sonst gespeichert)
const CLOSE_ALL = `try { await PhotoFolders.select(null); } catch {} try { Search.reset(); } catch {} try { Files.closeMenu(); } catch {} try { Util.closeMenu(); } catch {} $$('.ask-back').forEach(x => x.remove()); try { if (ExtView.isOpen()) ExtView.close(); } catch {} try { if (Editor.active?.()) Editor.close(); } catch {} try { if (!$('#viewer').hidden) Viewer.close(); } catch {} try { if (Docs.viewerOpen()) Docs.closeViewer(); } catch {} $('#moreSheet').hidden = true; try { Timeline.clearSel(); } catch {} document.querySelector('.quiz .qz-head button:last-child')?.click();`;
const goFiles = sub => `App.show('files'); await sleep(300); FileMan.go(window.__tourRoots.files${sub ? ` + ${JSON.stringify(sub)}` : ''}); await sleep(1600);`;
const STATES = [
  S('fotos', `App.show('photos'); await sleep(1500);`, { sweep: true }),
  S('fotos-auswahl', `App.show('photos'); await sleep(600); for (const i of [0, 1, 2]) Timeline.toggle(i, false); await sleep(600);`, { sweep: true }),
  S('fotos-filter', `App.show('photos'); await sleep(500); $('#tlFilterBtn')?.click(); await sleep(900);`, { layer: null, sweep: true }),
  S('fotos-suche', `App.show('photos'); await sleep(300); const i = $('#tlSearch'); i.value = 'jpeg'; i.dispatchEvent(new Event('input', { bubbles: true })); await sleep(2500);`),
  S('fotos-suche-leer', `App.show('photos'); await sleep(300); const i = $('#tlSearch'); i.value = 'zzqxkeintreffer'; i.dispatchEvent(new Event('input', { bubbles: true })); await sleep(2500);`, { after: `const i = $('#tlSearch'); i.value = ''; i.dispatchEvent(new Event('input', { bubbles: true })); await sleep(800);` }),
  S('betrachter', `App.show('photos'); await sleep(500); Viewer.open(Timeline.current().data, 2); await sleep(1200); $('#viewer').dispatchEvent(new MouseEvent('mousemove', { bubbles: true, clientX: 300, clientY: 300 })); await sleep(600);`, { layer: true, sweep: true, scope: '#viewer' }),
  S('betrachter-info', `App.show('photos'); await sleep(300); Viewer.open(Timeline.current().data, 2); await sleep(1200); $('#viewer .v-info')?.click(); await sleep(1200);`, { layer: true }),
  S('betrachter-bewegt', `App.show('photos'); await sleep(300); const d = Timeline.current().data; let k = -1;
    for (let i = 0; i < d.ids.length && k < 0; i++) { const x = await Api.invoke('asset_detail', { id: d.ids[i], exif: false }).catch(() => null); if (x && /motion-pixel\\./.test(JSON.stringify(x))) k = i; }
    Viewer.open(d, Math.max(0, k)); await sleep(2500); window.__tourMotion = k;`, { layer: true }),
  // 0.4.4 Video im Betrachter (Prüfung „video-bedienung“ in tour-page.mjs): Leisten ein, dann ausgeblendet
  S('betrachter-video', `App.show('photos'); await sleep(300); const d = Timeline.current().data; const k = (d.video || []).findIndex(Boolean); window.__tourVideo = k;
    if (k >= 0) { Viewer.open(d, k); await sleep(3000); $('#viewer').classList.remove('chrome-off'); await sleep(400); }`, { layer: true }),
  S('betrachter-video-aus', `App.show('photos'); await sleep(300); const d = Timeline.current().data; const k = (d.video || []).findIndex(Boolean);
    if (k >= 0) { Viewer.open(d, k); await sleep(3000); if (App.mobile) $('#viewer .v-stage').click(); await sleep(500); }`, { layer: true, when: c => c.mobile }),
  S('bearbeiten', `App.show('photos'); await sleep(300); Viewer.open(Timeline.current().data, 2); await sleep(1200); $('#viewer .v-edit')?.click(); await sleep(1500);`, { layer: true, sweep: true, scope: '#editor' }),
  S('alben', `Albums.back?.(); App.show('albums'); await sleep(1500);`, { sweep: true }),
  S('album-offen', `App.show('albums'); await sleep(600); Albums.openFirst(); await sleep(2000);`, { sweep: true, after: `Albums.back?.();` }),
  S('karte', `App.show('map'); await sleep(2500);`, { sweep: true }),
  S('dokumente', `App.show('docs'); try { Docs.closeViewer(); } catch {} await sleep(1500);`, { sweep: true }),
  // öffnet die Dokumentansicht absichtlich (am Handy ganzseitig) – keine „ungefragte Ebene“
  S('dokument-offen', `App.show('docs'); await sleep(800); Docs.openFirst(); await sleep(2500);`, { layer: null, sweep: true, after: `try { Docs.closeViewer(); } catch {}` }),
  S('dokumente-leer', `App.show('docs'); await sleep(500); const i = $('#docSearch'); i.value = 'zzqxkeintreffer'; i.dispatchEvent(new Event('input', { bubbles: true })); await sleep(2500);`, { after: `const i = $('#docSearch'); i.value = ''; i.dispatchEvent(new Event('input', { bubbles: true })); await sleep(500);` }),
  S('personen', `App.show('people'); await sleep(2000);`, { sweep: true }),
  S('personen-quiz', `App.show('people'); await sleep(800); FaceQuiz.open(); await sleep(2000);`, { layer: null }),
  S('dateien-start', `App.show('files'); FileMan.go(null); await sleep(1800);`, { sweep: true }),
  S('dateien-ordner', goFiles(''), { sweep: true }),
  S('dateien-texte', goFiles('/Texte')),
  S('dateien-viele', goFiles('/Viele') + `await sleep(1500);`),
  S('dateien-leer', goFiles('/Leer')),
  S('dateien-auswahl', goFiles('/Texte') + `$$('#fmBody .fm-item:not(.dir)')[0]?.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true })); await sleep(600);`, { layer: null, sweep: true }),
  S('datei-foto', goFiles('/Bilder') + `{ const el = $$('#fmBody .fm-item:not(.dir)').find(x => /\\.jpe?g$/i.test(x.dataset.path)); el?.click(); await sleep(400); if (!ExtView.isOpen()) el?.dispatchEvent(new MouseEvent('dblclick', { bubbles: true })); } await sleep(2000);`, { layer: true, sweep: true, scope: '#extView, .xv' }),
  S('datei-video', goFiles('/Bilder') + `{ const el = $$('#fmBody .fm-item:not(.dir)').find(x => /\\.mp4$/i.test(x.dataset.path)); el?.click(); await sleep(400); if (!ExtView.isOpen()) el?.dispatchEvent(new MouseEvent('dblclick', { bubbles: true })); } await sleep(2500);`, { layer: true }),
  S('datei-pdf', goFiles('') + `{ const el = $$('#fmBody .fm-item:not(.dir)').find(x => /\\.pdf$/i.test(x.dataset.path)); el?.click(); await sleep(400); if (!ExtView.isOpen()) el?.dispatchEvent(new MouseEvent('dblclick', { bubbles: true })); } await sleep(2500);`, { layer: true }),
  S('datei-text', goFiles('/Texte') + `{ const el = $$('#fmBody .fm-item:not(.dir)').find(x => /notiz\\.txt$/i.test(x.dataset.path)); el?.click(); await sleep(400); if (!ExtView.isOpen()) el?.dispatchEvent(new MouseEvent('dblclick', { bubbles: true })); } await sleep(2000);`, { layer: true, sweep: true, scope: '#extView, .xv' }),
  S('datei-text-bearbeiten', goFiles('/Texte') + `{ const el = $$('#fmBody .fm-item:not(.dir)').find(x => /liste\\.md$/i.test(x.dataset.path)); el?.click(); await sleep(400); if (!ExtView.isOpen()) el?.dispatchEvent(new MouseEvent('dblclick', { bubbles: true })); } await sleep(1800); try { ExtView.edit?.(); } catch {} await sleep(1000);`, { layer: true }),
  S('foto-ordner', `App.show('folders'); await sleep(2000);`, { sweep: true }),
  S('werkzeuge-ordnen', `Tools.setTab('organize'); App.show('tools'); await sleep(1800);`, { sweep: true }),
  S('werkzeuge-export', `Tools.setTab('export'); App.show('tools'); await sleep(1500);`, { sweep: true }),
  S('werkzeuge-verlauf', `Tools.setTab('history'); App.show('tools'); await sleep(1500);`),
  // 0.4.5 Doppelte Dateien (Kopien legt makeRoots an)
  S('doppelte-dateien', `Tools.open('dups'); await sleep(2500);`, { sweep: true }),
  S('papierkorb', `App.show('trash'); await sleep(1500);`, { sweep: true }),
  S('einstellungen', `App.show('settings'); SettingsView.back(); await sleep(300); await SettingsView.render(); await sleep(900);`, { sweep: true }),
  ...['general', 'library', 'detect', 'privacy', 'about', 'server', 'account'].map(s => S('einst-' + s, `App.show('settings'); await SettingsView.open('${s}'); await sleep(1300);`, { sweep: true, after: `SettingsView.back();`,
    when: c => s === 'server' ? c.desktop : s === 'account' ? c.server : true })),
  S('lizenzen', `App.show('settings'); await sleep(300); SettingsView.showLicenses(); await sleep(1500);`, { layer: true }),
  S('handys', `App.show('phones'); await sleep(2000);`, { sweep: true, when: c => !c.phoneApp }),
  S('koppeln', `App.show('phones'); await sleep(800); Phones.connect(); await sleep(2500);`, { layer: true, when: c => !c.phoneApp && !c.mobile }),
  S('sichern', `App.show('backup'); await sleep(2000);`, { sweep: true, when: c => c.phoneApp }),
  S('freigaben', `App.show('shares'); await sleep(2500);`, { sweep: true, when: c => c.server }),
  S('benutzer', `App.show('users'); await sleep(2000);`, { sweep: true, when: c => c.server }),
  S('konto', `$('#acctBtn')?.click(); await sleep(1200);`, { layer: null, sweep: true, when: c => c.server }),
  S('mehr', `App.show('photos'); await sleep(400); $('#navMore').click(); await sleep(700);`, { layer: true, sweep: true, scope: '#moreSheet', when: c => c.mobile }),
  S('tastenkuerzel', `App.showKeys(); await sleep(800);`, { layer: true, when: c => !c.mobile }),
  S('problem-melden', `Report.open(); await sleep(1500);`, { layer: true }),
  S('platz-schaffen', `Space.open(); await sleep(2000);`, { layer: null, when: c => c.phoneApp }),
  S('update-frage', `App.settings.updateAsked = false; Update.start(); await sleep(1000);`, { layer: true, when: c => c.desktop }),
  S('update-da', `window.__tourUpdate = { version: '0.4.1', current: '0.4.0', notes: 'Prüf-Rundgang: erfundene Version' }; Update.check(true); await sleep(1200);`, { layer: true, when: c => c.desktop, after: `window.__tourUpdate = undefined;` }),
  S('update-aktuell', `window.__tourUpdate = null; Update.check(true); await sleep(1200);`, { layer: true, when: c => c.desktop, after: `window.__tourUpdate = undefined;` }),
  S('ordner-hinzufuegen', `SettingsView.addFolder(); await sleep(1800);`, { layer: null, when: c => !c.desktop }),
];

// ---------------------------------------------------------------- Funde
const findings = [];
const seen = {};          // Beschriftung -> Set(ziel/thema)
let shotNo = 0;
function record(ctx, state, f) {
  findings.push({ target: ctx.target, size: ctx.size.key, theme: ctx.theme, lang: ctx.lang, state, ...f });
}
function noteSeen(ctx, r) {
  for (const l of [...(r.controls || []), ...(r.texts || [])]) {
    if (!l) continue;
    (seen[l] ||= new Set()).add(`${ctx.target}/${ctx.theme}`);
  }
}

// Zustand prüfen, Foto ablegen, Funde mit Markierung
async function checkHere(pg, ctx, state, expectLayer) {
  let r;
  try { r = await pg.fn(pageCheck, { mobile: ctx.size.mobile, expectLayer }); }
  catch (e) { r = { findings: [{ check: 'pruefung', sev: 'mittel', sig: '', label: '', detail: 'Prüfung lief nicht: ' + e.message }], controls: [], texts: [] }; }
  noteSeen(ctx, r);
  const shot = path.join(OUT, 'shots', ctx.target, `${ctx.size.key}-${ctx.theme}${ctx.lang !== 'de' ? '-' + ctx.lang : ''}`, `${String(++shotNo).padStart(4, '0')}-${state.replace(/[<>:"/\\|?*~]+/g, '_').slice(0, 80)}.png`);
  await pg.shot(shot);
  // „Server aus“ prüft gerade den Fall ohne Server: Verbindungsfehler dort sind erwartet (die Seite zeigt das Band)
  const errs = pg.takeErrors().filter(e => !(state.startsWith('server-aus') && /ERR_CONNECTION_REFUSED|Failed to fetch|NetworkError/.test(e.text)));
  for (const e of errs) r.findings.push({ check: e.kind === 'JS-Fehler' ? 'js-fehler' : e.kind.startsWith('Konsole') ? 'konsole' : 'anfrage', sev: e.kind === 'JS-Fehler' || e.kind === 'Konsole-Fehler' || e.kind === 'Anfrage ohne Antwort' ? 'schwer' : 'mittel', sig: '', label: '', detail: e.kind + ': ' + e.text });
  // Markierungen: je Prüfart ein Bild mit allen Stellen
  const byCheck = new Map();
  for (const f of r.findings) { (byCheck.get(f.check) || byCheck.set(f.check, []).get(f.check)).push(f); }
  for (const [check, list] of byCheck) {
    const marks = list.filter(f => f.rect);
    let mfile = null;
    if (marks.length) {
      await pg.fn(pageMark, marks.slice(0, 40).map((f, i) => ({ rect: f.rect, n: i + 1 })));
      mfile = await pg.shot(path.join(OUT, 'marks', ctx.target, `${path.basename(shot, '.png')}-${ctx.size.key}-${ctx.theme}-${check}.png`));
      await pg.fn(pageUnmark);
    }
    list.forEach((f, i) => record(ctx, state, { ...f, shot: path.relative(OUT, shot), mark: mfile ? path.relative(OUT, mfile) + (f.rect ? ` #${i + 1}` : '') : null }));
  }
  return r;
}

// oberste Ebene mit Esc (Handy: Zurück) schließen; prüft, dass nur sie zu ist
async function escTest(pg, ctx, state, before) {
  const L1 = await pg.fn(pageLayers);
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  const LK = ['ask', 'menu', 'more', 'viewer', 'ext', 'ed', 'docv', 'other'];
  if (!LK.some(k => !same(L1[k], before[k]))) return;   // keine neue Ebene (nur Navigation/Auswahl)
  let how = 'Esc';
  if (ctx.backKey) { how = 'Zurück-Taste'; await ctx.backKey(); }
  else if (ctx.size.mobile && ctx.target === 'servermob') { how = 'Zurück (Verlauf)'; await pg.ev(`history.back(); return 1`); }
  else await pg.key('Escape', 'Escape', 27);
  await sleep(700);
  const L2 = await pg.fn(pageLayers);
  // 0.4.3: Hat der Zustand mehrere Ebenen geöffnet (Bildansicht + Editor), muss Esc nur die oberste schließen –
  // die darunter bleiben (sonst wäre es „schließt mehr als die oberste Ebene“). „other“ ist meist dieselbe Ebene
  // (z. B. div#extView) und zählt nur, wenn sonst nichts geöffnet ist.
  const TOP = ['ask', 'menu', 'ed', 'docv', 'ext', 'viewer', 'more', 'other'];
  const opened = TOP.filter(k => !same(L1[k], before[k]));
  const top = opened[0];
  const still = top && same(L2[top], L1[top]) ? [top] : [];
  const lower = opened.slice(1).filter(k => k !== 'other' && !same(L2[k], L1[k]));
  const closedTooMuch = [...LK.filter(k => !opened.includes(k) && !same(L2[k], before[k]) && before[k]), ...lower];
  if (still.length) record(ctx, state, { check: 'esc', sev: 'mittel', sig: '', label: '', detail: `${how} schließt die oberste Ebene nicht (${still.map(k => k + '=' + JSON.stringify(L1[k])).join(', ')})`, shot: null });
  else if (closedTooMuch.length) record(ctx, state, { check: 'esc', sev: 'mittel', sig: '', label: '', detail: `${how} schließt mehr als die oberste Ebene (${closedTooMuch.map(k => k + ': ' + JSON.stringify(before[k]) + '→' + JSON.stringify(L2[k])).join(', ')})`, shot: null });
  if (ctx.target === 'servermob' && L2.view === '' ) record(ctx, state, { check: 'esc', sev: 'schwer', sig: '', label: '', detail: 'Zurück verlässt die Seite', shot: null });
}

async function prep(pg, ctx, st) {
  // Thema/Sprache zurück (der Rundgang drückt auch „Dunkel“ und „English“)
  await pg.ev(CLOSE_ALL + ` if (Theme.key !== '${ctx.theme}') Theme.set('${ctx.theme}'); if (I18n.lang !== '${LANG}') { App.setLang('${LANG}'); await sleep(500); } return 1`).catch(() => {});
  try { await pg.ev(st.prep + ' return 1', 90000); }
  catch (e) { record(ctx, st.id, { check: 'vorbereitung', sev: 'mittel', sig: '', label: '', detail: 'Zustand ließ sich nicht herstellen: ' + e.message, shot: null }); return false; }
  return true;
}

// Rundgang: jeden Knopf des Zustands drücken
async function sweep(pg, ctx, st) {
  const scope = st.scope || null;
  const trig = await pg.fn(pageTriggers, { scope, deny: DENY, max: 45, chrome: !scope && st.id === 'fotos' }).catch(() => []);
  log(`    Rundgang ${st.id}: ${trig.length} Knöpfe`);
  let base = null;
  for (const t of trig) {
    if (!base) { if (!await prep(pg, ctx, st)) return; pg.takeErrors(); base = await pg.fn(pageLayers); }
    const pos = await pg.ev(`const e = document.querySelector(${JSON.stringify(t.path)}); if (!e) return null; const el = e.type === 'checkbox' && e.closest('label') ? e.closest('label') : e; el.scrollIntoView({ block: 'nearest' }); const r = el.getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]`).catch(() => null);
    if (!pos) { base = null; continue; }
    const name = `${st.id}~${t.label.replace(/[^\wäöüÄÖÜß]+/g, '_').slice(0, 30) || 'knopf'}`;
    await pg.click(pos[0], pos[1]);
    await sleep(900);
    if (t.kind === 'toggle') {
      // Schalter: an, prüfen, wieder aus
      const r = await checkHere(pg, ctx, name + '-an', null);
      const p2 = await pg.ev(`const e = document.querySelector(${JSON.stringify(t.path)}); if (!e) return null; const el = e.closest('label') || e; const r = el.getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]`).catch(() => null);
      if (p2 && !(await pg.fn(pageLayers)).ask) { await pg.click(p2[0], p2[1]); await sleep(700); }
      else { await pg.ev(CLOSE_ALL + ' return 1').catch(() => {}); }
      void r; base = null; continue;
    }
    const L1 = await pg.fn(pageLayers).catch(() => null);
    if (!L1) { base = null; continue; }
    const changed = JSON.stringify(L1) !== JSON.stringify(base);
    const what = !changed ? 'nichts Sichtbares' : L1.menu ? 'Menü' : L1.ask > base.ask ? 'Dialog' : L1.viewer !== base.viewer ? 'Bildansicht' : L1.ext !== base.ext ? 'Datei-Ansicht' : L1.ed !== base.ed ? 'Editor' : L1.view !== base.view ? 'Ansicht ' + L1.view : 'Zustand geändert';
    fs.appendFileSync(logf, `      · ${t.label || '(ohne Text)'} → ${what}\n`);
    if (!changed) { const e = pg.takeErrors(); if (e.length) await checkHere(pg, ctx, name, null); continue; }
    const newLayer = ['ask', 'menu', 'more', 'viewer', 'ext', 'ed', 'docv', 'other'].some(k => JSON.stringify(L1[k]) !== JSON.stringify(base[k]));
    await checkHere(pg, ctx, name, newLayer ? true : null);
    // Menü: jeden Punkt eine Ebene tiefer
    if (L1.menu) {
      const items = await pg.ev(`return $$('.ctxmenu .cm-item').map((b, i) => ({ i, l: b.textContent.trim(), d: b.disabled }))`).catch(() => []);
      for (const it of items) {
        if (it.d || new RegExp(DENY, 'i').test(it.l)) continue;
        if (!await prep(pg, ctx, st)) break;
        const p = await pg.ev(`const e = document.querySelector(${JSON.stringify(t.path)}); if (!e) return null; const r = e.getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]`).catch(() => null);
        if (!p) break;
        await pg.click(p[0], p[1]); await sleep(600);
        const b2 = await pg.fn(pageLayers);
        const ok = await pg.ev(`const b = $$('.ctxmenu .cm-item')[${it.i}]; if (!b || b.textContent.trim() !== ${JSON.stringify(it.l)}) return false; b.click(); return true`).catch(() => false);
        if (!ok) continue;
        await sleep(1100);
        const L3 = await pg.fn(pageLayers).catch(() => null);
        fs.appendFileSync(logf, `        › ${it.l} → ${!L3 ? '?' : L3.ask > b2.ask ? 'Dialog' : L3.view !== b2.view ? 'Ansicht ' + L3.view : JSON.stringify(L3) !== JSON.stringify({ ...b2, menu: false }) ? 'geändert' : 'nichts Sichtbares'}\n`);
        if (L3 && JSON.stringify(L3) !== JSON.stringify({ ...b2, menu: false })) {
          await checkHere(pg, ctx, `${name}>${it.l.replace(/[^\wäöüÄÖÜß]+/g, '_').slice(0, 30)}`, true);
          await escTest(pg, ctx, `${name}>${it.l}`, { ...b2, menu: false });
        } else { const e = pg.takeErrors(); if (e.length) await checkHere(pg, ctx, `${name}>${it.l.slice(0, 30)}`, null); }
      }
      base = null;
      continue;
    }
    await escTest(pg, ctx, name, base);
    const L2 = await pg.fn(pageLayers).catch(() => null);
    if (JSON.stringify(L2) !== JSON.stringify(base)) base = null;   // nicht zurück am Anfang -> neu herstellen
  }
}

async function runStates(pg, ctx) {
  for (const st of STATES) {
    if (ONLY && !ONLY.includes(st.id)) continue;
    if (!st.when(ctx.c)) continue;
    if (!await prep(pg, ctx, st)) continue;
    const before = st.layer ? null : undefined;
    const r = await checkHere(pg, ctx, st.id, st.layer === null ? null : st.layer);
    if (FOCUS) await focusCheck(pg, ctx, st.id);
    if (st.layer !== false) { const base = { ask: 0, menu: false, more: false, viewer: false, ext: false, ed: false, docv: false, view: '', sub: '', other: '', sel: 0 }; void before; await escTest(pg, ctx, st.id, { ...(await pg.fn(pageLayers)), ...pickClosed(await pg.fn(pageLayers), base) }); }
    void r;
    if (SWEEP && st.sweep && ctx.size.main) await sweep(pg, ctx, st);
    if (st.after) await pg.ev(st.after + ' return 1').catch(() => {});
  }
}
// 0.4.2 Fokus-Zustände: per echter Tab-Taste durch die Bedienelemente (bis zum Umlauf, höchstens FOCUS_MAX), je Element
// prüfen, ob der Fokusrahmen Nachbarn überlappt; Funde mit Markierung wie bei checkHere
async function focusCheck(pg, ctx, state) {
  const seenSig = new Set();
  const out = [];
  for (let k = 0; k < FOCUS_MAX; k++) {
    await pg.key('Tab', 'Tab', 9);
    await sleep(60);
    const r = await pg.fn(pageFocusOne).catch(() => null);
    if (!r || !r.sig) continue;
    if (seenSig.has(r.sig)) break;
    seenSig.add(r.sig);
    if (r.finding) out.push(r.finding);
  }
  if (!out.length) return;
  await pg.fn(pageMark, out.slice(0, 40).map((f, i) => ({ rect: f.rect, n: i + 1 })));
  const mfile = await pg.shot(path.join(OUT, 'marks', ctx.target, `${String(++shotNo).padStart(4, '0')}-${state.replace(/[<>:"/\\|?*~]+/g, '_').slice(0, 60)}-${ctx.size.key}-${ctx.theme}-fokus.png`));
  await pg.fn(pageUnmark);
  out.forEach((f, i) => record(ctx, state, { ...f, shot: null, mark: path.relative(OUT, mfile) + ` #${i + 1}` }));
}

// „vorher“-Stand für den Esc-Test fester Zustände: alles, was der Zustand geöffnet hat, gilt als zu
function pickClosed(L, base) { const o = {}; for (const k of ['ask', 'menu', 'more', 'viewer', 'ext', 'ed', 'docv', 'other']) if (JSON.stringify(L[k]) !== JSON.stringify(base[k])) o[k] = base[k]; return o; }

// hat ein Zurück-Test die Seite verlassen (Browser): zurück in die App, statt das ganze Ziel abzubrechen
async function ensureApp(pg) {
  const ok = await pg.ev(`return typeof Theme !== 'undefined' && typeof App !== 'undefined'`).catch(() => false);
  if (ok) return;
  const origin = await pg.ev(`return location.origin`).catch(() => null);
  if (origin && /^https?:/.test(origin)) { await pg.call('Page.navigate', { url: origin + '/' }); await sleep(4000); }
  console.log('  (Seite war verlassen – neu geladen)');
}

async function forAll(pg, ctx0, sizes, setSize) {
  if (flag('--no-states')) return;
  for (const theme of THEMES) {
    await ensureApp(pg);
    await pg.ev(`Theme.set('${theme}'); return 1`);
    for (const size of sizes) {
      await ensureApp(pg);
      const ctx = { ...ctx0, theme, size, lang: LANG };
      await setSize(size);
      await sleep(600);
      log(`  ${ctx.target} ${size.key} ${theme}${LANG !== 'de' ? ' ' + LANG : ''}`);
      await runStates(pg, ctx);
    }
  }
}

async function setLang(pg) { if (LANG !== 'de') { await pg.ev(`App.setLang('${LANG}'); await sleep(800); return 1`); } }
async function waitIndex(pg, label, ms = 600000) {
  // erst laufen sehen (oder 20 s nichts), dann 3× hintereinander ruhig
  const t0 = Date.now(), end = t0 + ms; let calm = 0, ran = false;
  while (Date.now() < end && calm < 3) {
    const st = await pg.ev(`return await Api.invoke('index_status')`).catch(() => null);
    if (st?.running) ran = true;
    calm = st && !st.running && (ran || Date.now() - t0 > 20000) ? calm + 1 : 0;
    await sleep(1500);
  }
  log(`  ${label}: Einlesen ${calm >= 3 ? 'fertig' : 'läuft noch (weiter mit Teilstand)'}`);
}
async function addLibraries(pg, roots) {
  await pg.ev(`window.__tourRoots = ${JSON.stringify(roots)}; return 1`);
  for (const [p, area] of [[roots.fotos, 'photos'], [roots.docs, 'documents'], [roots.files, 'photos']]) {
    const r = await pg.ev(`try { await Api.invoke('library_add', { path: ${JSON.stringify(p)}, area: '${area}' }); return 'ok'; } catch (e) { return String(e); }`);
    log(`  Bibliothek ${path.basename(p)} (${area}): ${r}`);
  }
  await pg.ev(`try { await Api.invoke('index_start'); } catch {} return 1`);
}
// Papierkorb füllen, damit „Papierkorb“ nicht leer ist
async function seedTrash(pg) { await pg.ev(`const ids = (await Api.invoke('timeline', {}).catch(() => null))?.ids || Timeline.current().data?.ids || []; if (ids.length > 10) await Api.invoke('trash_delete', { ids: ids.slice(-2) }).catch(() => {}); return 1`).catch(() => {}); }

// ---------------------------------------------------------------- Ziele
const children = [];
function spawnKeep(exe, args, o) { const p = spawn(exe, args, o); children.push(p); return p; }
async function startEdge(port, w, h) {
  const prof = path.join(OUT, 'edge-' + port);
  fs.rmSync(prof, { recursive: true, force: true });
  spawnKeep(EDGE, ['--headless=new', `--remote-debugging-port=${port}`, `--user-data-dir=${prof}`, `--window-size=${w},${h}`, '--hide-scrollbars', '--lang=de-DE', '--force-color-profile=srgb', 'about:blank'], { stdio: 'ignore' });
  return waitPage(port, () => true, 30000);
}

let server = null;
async function ensureServer(uiDir) {
  if (server) return server;
  const exe = opt('--server-exe') || ['release', 'debug'].map(d => path.join(ROOT, 'src-tauri', 'target', d, 'unforget-server.exe')).find(f => fs.existsSync(f));
  const data = path.join(OUT, 'srv-data'); fs.rmSync(data, { recursive: true, force: true }); fs.mkdirSync(data, { recursive: true });
  // 0.4.3: Update-Suche aus (sonst fragt der Server den Verwalter beim ersten Öffnen – und die Prüfinstanz soll nicht
  // bei GitHub nachfragen)
  fs.writeFileSync(path.join(data, 'update.json'), JSON.stringify({ check: false }));
  const roots = makeRoots(path.join(OUT, 'srv-roots'));
  const port = 8097 + OFF;
  const args = ['--data', data, '--listen', `127.0.0.1:${port}`, '--no-samba'];
  if (uiDir) args.push('--ui', uiDir);
  const p = spawnKeep(exe, args, { stdio: ['ignore', 'pipe', 'pipe'] });
  let out = ''; p.stdout.on('data', d => out += d); p.stderr.on('data', d => out += d);
  for (let i = 0; i < 80 && !/Einrichtungs-Code: [A-Z0-9]+/.test(out); i++) await sleep(250);
  const code = out.match(/Einrichtungs-Code: ([A-Z0-9]+)/)?.[1];
  if (!code) throw new Error('Server startet nicht: ' + out.slice(-400));
  server = { base: `http://127.0.0.1:${port}`, code, roots, user: 'Testverwalter', pass: 'tour-pruef-4711', fresh: true };
  log(`Server ${exe} auf ${server.base}${uiDir ? ' mit Oberfläche ' + uiDir : ''}`);
  return server;
}
async function loginPage(pg, base, user, pass, code) {
  // Anmeldeseite selbst prüfen (vor dem Anmelden)
  await pg.call('Page.navigate', { url: base + '/login' }); await sleep(1500);
  const body = code ? `code=${code}&user=${encodeURIComponent(user)}&pass=${encodeURIComponent(pass)}` : `user=${encodeURIComponent(user)}&pass=${encodeURIComponent(pass)}`;
  return pg.ev(`const r = await fetch('login', { method: 'POST', body: new URLSearchParams(${JSON.stringify(body)}), redirect: 'manual', credentials: 'same-origin' }); return r.status`);
}
async function loginShots(pg, ctx, base) {
  // Anmeldeseite (ohne Sitzung) und falsches Passwort – je Thema über prefers-color-scheme
  for (const theme of THEMES) {
    await pg.call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: theme }] });
    await pg.call('Network.clearBrowserCookies');
    await pg.call('Page.navigate', { url: base + '/login' }); await sleep(1500);
    await checkHere(pg, { ...ctx, theme }, 'anmeldung', false);
    // 0.4.2: Fokusrahmen der Felder (gemeldet: „Name“ dunkel)
    if (FOCUS) await focusCheck(pg, { ...ctx, theme }, 'anmeldung');
    await pg.ev(`const u = $('input[name=user]'), p = $('input[name=pass]'); if (u) u.value = 'Testpruefer'; if (p) p.value = 'falsch-1234'; ($('form button, button[type=submit], form input[type=submit]'))?.click(); return 1`).catch(() => {});
    await sleep(2000);
    pg.takeErrors();   // 401 der Anmeldung ist hier gewollt
    await checkHere(pg, { ...ctx, theme }, 'anmeldung-falsch', false);
  }
  await pg.call('Emulation.setEmulatedMedia', { features: [] });
}

async function runServer(mobile) {
  const target = mobile ? 'servermob' : 'server';
  const s = await ensureServer(opt('--ui'));
  const port = (mobile ? 9252 : 9251) + OFF;
  const t = await startEdge(port, 1280, 900);
  const pg = await new Page(t.webSocketDebuggerUrl, target).open();
  const sizes = pickSizes(mobile ? MOB : DESK);
  if (!sizes.length) { pg.close(); return; }
  const setSize = async sz => {
    await pg.call('Emulation.setDeviceMetricsOverride', { width: sz.w, height: sz.h, deviceScaleFactor: sz.dsf || 1, mobile: !!sz.mobile });
    if (sz.mobile) await pg.call('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 5 });
  };
  await setSize(sizes[0]);
  const ctx0 = { target, c: { mobile, server: true, tauri: false, phoneApp: false, desktop: false } };
  if (!mobile) await loginShots(pg, { ...ctx0, size: sizes[0], lang: LANG }, s.base);
  const st = await loginPage(pg, s.base, s.user, s.pass, s.fresh ? s.code : null);
  s.fresh = false;
  log(`  Anmeldung ${target}: HTTP ${st}`);
  await pg.call('Page.navigate', { url: s.base + '/' }); await sleep(3500);
  await pg.ev(GUARD.replace(/^\(/, 'return (')).catch(() => {});
  await setLang(pg);
  if (!s.libs) {
    // Einrichtung/leere Bibliothek zuerst ansehen
    for (const theme of THEMES) { await pg.ev(`Theme.set('${theme}'); App.show('photos'); await sleep(1500); return 1`); await checkHere(pg, { ...ctx0, theme, size: sizes[0], lang: LANG }, 'einrichtung', false); }
    await addLibraries(pg, s.roots); s.libs = true;
    await waitIndex(pg, target);
    await seedTrash(pg);
  } else await pg.ev(`window.__tourRoots = ${JSON.stringify(s.roots)}; return 1`);
  await pg.call('Page.reload'); await sleep(3500);
  await pg.ev(GUARD.replace(/^\(/, 'return (')).catch(() => {});
  await pg.ev(`window.__tourRoots = ${JSON.stringify(s.roots)}; return 1`);
  await setLang(pg);
  pg.takeErrors();
  await forAll(pg, ctx0, sizes, setSize);
  // Server-Update: liefert der Server nach einem Update die neue Oberfläche ohne Strg+F5? (Zwischenspeicher-Kopfzeilen)
  if (!mobile) await cacheCheck(pg, s.base);
  if (!mobile && !flag('--no-flows')) await flowsHere(pg, { ...ctx0, roots: s.roots }, setSize);
  // Server aus (zuletzt): was sieht man im offenen Browser?
  if (TARGETS.filter(t => t === 'server' || t === 'servermob').pop() === target) await serverDown(pg, { ...ctx0, theme: 'light', size: sizes[0], lang: LANG });
  pg.close();
}
async function flowsHere(pg, ctx0, setSize) {
  const size = DESK[1];
  await setSize(size);
  await pg.ev(`Theme.set('light'); return 1`);
  log(`  Abläufe ${ctx0.target}`);
  await runFlows(pg, { ...ctx0, theme: 'light', size, lang: LANG }, { OUT, record, log });
}
async function serverDown(pg, ctx) {
  const p = children.find(c => c.spawnargs?.some(a => /--no-samba/.test(a)));
  if (!p) return;
  try { execFileSync('taskkill', ['/T', '/F', '/PID', String(p.pid)], { stdio: 'ignore' }); } catch { /* schon weg */ }
  await sleep(1500);
  pg.takeErrors();
  await pg.ev(`App.show('albums'); await sleep(2500); App.show('photos'); await sleep(2500); return 1`).catch(() => {});
  const r = await checkHere(pg, ctx, 'server-aus', null);
  const txt = await pg.ev(`return { dlg: [...document.querySelectorAll('.ask-back')].map(a => a.innerText.slice(0, 160)), status: document.querySelector('#status')?.innerText, toast: document.querySelector('.toast')?.innerText }`).catch(e => String(e));
  log('  Server aus: ' + JSON.stringify(txt));
  findings.push({ target: ctx.target, size: ctx.size.key, theme: 'light', lang: LANG, state: 'server-aus', check: 'info-server-aus', sev: 'Optik', sig: '', label: '', detail: 'Anzeige bei abgeschaltetem Server: ' + JSON.stringify(txt).slice(0, 300), shot: null });
  void r;
}

// Zwischenspeicher: index.html, js, css – welche Cache-Control/ETag schickt der Server, lädt ein normales Neuladen neu?
async function cacheCheck(pg, base) {
  const r = await pg.ev(`const out = {}; for (const u of ['', 'js/main.js', 'css/app.css', 'js/i18n.js']) { const x = await fetch(u, { credentials: 'same-origin' }); out[u || 'index.html'] = { cc: x.headers.get('cache-control'), etag: x.headers.get('etag'), lm: x.headers.get('last-modified') }; } const s = [...document.scripts].map(s => s.getAttribute('src')).filter(Boolean).slice(0, 4); return { out, s }`).catch(e => ({ err: String(e) }));
  log('  Zwischenspeicher: ' + JSON.stringify(r));
  const loose = r.out ? Object.entries(r.out).filter(([, v]) => !v.cc || !/no-cache|no-store|max-age=0|must-revalidate/.test(v.cc)) : [];
  const versioned = (r.s || []).some(s => /[?&]v=|\.[0-9a-f]{8}\./.test(s));
  if (loose.length && !versioned) findings.push({ target: 'server', size: '-', theme: '-', lang: LANG, state: 'server-update', check: 'zwischenspeicher', sev: 'schwer', sig: '', label: '', detail: `Oberfläche ohne Versionsangabe in den Adressen und ohne passende Cache-Control (${loose.map(([k, v]) => k + ': ' + (v.cc || 'keine') + (v.etag ? ', ETag' : '') + (v.lm ? ', Last-Modified' : '')).join('; ')}) – nach einem Server-Update kann der Browser die alte Oberfläche weiter zeigen`, shot: null });
}

let pcProc = null, pcPort = 9261 + OFF;
async function ensurePc() {
  if (pcProc) return pcProc;
  const exe = opt('--pc-exe', path.join(ROOT, 'src-tauri', 'target', 'release', 'unforget.exe'));
  const data = path.join(OUT, 'pc-data'); fs.rmSync(data, { recursive: true, force: true }); fs.mkdirSync(data, { recursive: true });
  const roots = makeRoots(path.join(OUT, 'pc-roots'));
  const env = { ...process.env, UNFORGET_DATA: data, UNFORGET_VIEW: 'photos', UNFORGET_TEST_NOFOCUS: '1', UNFORGET_SYNC_BIND: '127.0.0.1:' + (47961 + OFF),
    WEBVIEW2_USER_DATA_FOLDER: path.join(data, 'wv2'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${pcPort} --disable-features=CalculateNativeWinOcclusion --disable-backgrounding-occluded-windows` };
  const p = spawnKeep(exe, [], { env, stdio: 'ignore' });
  pcProc = { p, exe, roots, data };
  log(`PC-App ${exe} (PID ${p.pid}), Daten ${data}`);
  return pcProc;
}
async function runPc(mobile) {
  const target = mobile ? 'pcmob' : 'pc';
  const pc = await ensurePc();
  const t = await waitPage(pcPort, x => !/devtools:/.test(x.url), 90000);
  const pg = await new Page(t.webSocketDebuggerUrl, target).open();
  for (let i = 0; i < 60; i++) { if (await pg.ev(`return typeof App !== 'undefined' && !!App.show && typeof Api !== 'undefined'`).catch(() => false)) break; await sleep(500); }
  await sleep(2500);
  await pg.ev(GUARD.replace(/^\(/, 'return ('));
  await setLang(pg);
  const ctx0 = { target, c: { mobile, server: false, tauri: true, phoneApp: mobile, desktop: !mobile } };
  const sizes = pickSizes(mobile ? MOB : DESK);
  if (!sizes.length) { pg.close(); return; }
  if (!pc.libs) {
    for (const theme of THEMES) { await pg.ev(`Theme.set('${theme}'); App.show('photos'); await sleep(1500); return 1`); await checkHere(pg, { ...ctx0, theme, size: DESK[1], lang: LANG }, 'einrichtung', false); }
    await addLibraries(pg, pc.roots); pc.libs = true;
    await waitIndex(pg, target);
    await seedTrash(pg);
  } else await pg.ev(`window.__tourRoots = ${JSON.stringify(pc.roots)}; return 1`);
  pg.takeErrors();
  const setSize = async sz => {
    await pg.call('Emulation.setDeviceMetricsOverride', { width: sz.w, height: sz.h, deviceScaleFactor: sz.dsf || 1, mobile: !!sz.mobile });
    if (mobile) await pg.ev(`window.__ufMobile ??= App.mobile; App.mobile = true; document.documentElement.classList.add('mobile', 'phone-app'); $('#v-files').classList.add('fm-phone'); return 1`);
  };
  await forAll(pg, ctx0, sizes, setSize);
  if (!mobile && !flag('--no-flows')) await flowsHere(pg, { ...ctx0, roots: pc.roots }, setSize);
  if (mobile) await pg.ev(`App.mobile = window.__ufMobile; document.documentElement.classList.remove('mobile', 'phone-app'); $('#v-files').classList.remove('fm-phone'); return 1`).catch(() => {});
  await pg.call('Emulation.clearDeviceMetricsOverride');
  pg.close();
}

function adb(serial, ...a) { return execFileSync(ADB, ['-s', serial, ...a], { encoding: 'utf8', timeout: 30000 }); }
async function runPhone() {
  const serial = opt('--serial', 'P11286000224');
  let devs = ''; try { devs = execFileSync(ADB, ['devices'], { encoding: 'utf8' }); } catch { /* kein adb */ }
  if (!devs.includes(serial + '\tdevice')) { log(`Testhandy ${serial} nicht verbunden – übersprungen`); return; }
  const front = () => /com\.skafuu\.unforget/.test(adb(serial, 'shell', 'dumpsys activity activities | grep -E "ResumedActivity|topResumedActivity"'));
  if (!front()) { log('Unforget ist am Testhandy nicht vorn – übersprungen (nur Unforget bedienen)'); return; }
  const pid = adb(serial, 'shell', 'pidof com.skafuu.unforget').trim().split(/\s+/)[0];
  const port = +opt('--phone-port', '9263');
  try { adb(serial, 'forward', `tcp:${port}`, `localabstract:webview_devtools_remote_${pid}`); } catch (e) { log('adb forward: ' + e.message); return; }
  let t; try { t = await waitPage(port, () => true, 8000); } catch { log('Testhandy: keine WebView-Devtools (Devtools-Build installiert?) – übersprungen'); return; }
  const pg = await new Page(t.webSocketDebuggerUrl, 'phone').open();
  await pg.ev(GUARD.replace(/^\(/, 'return ('));
  await setLang(pg);
  const info = await pg.ev(`return { w: innerWidth, h: innerHeight, dpr: devicePixelRatio, font: getComputedStyle(document.documentElement).fontSize }`);
  const size = { key: `handy-${info.w}dp`, w: info.w, h: info.h, mobile: true, main: true };
  log(`Testhandy: ${info.w}×${info.h} dp, dpr ${info.dpr}, Schrift ${info.font}`);
  // Testordner am Handy für „Dateien“ (vorher hinkopieren: adb push <out>/pc-roots/Dateien /sdcard/Documents/UF-Tour,
  // leere Ordner mit adb shell mkdir nachlegen)
  await pg.ev(`window.__tourRoots = { files: ${JSON.stringify(opt('--phone-files', '/storage/emulated/0/Documents/UF-Tour'))} }; return 1`);
  const ctx0 = { target: 'phone', c: { mobile: true, server: false, tauri: true, phoneApp: true, desktop: false },
    backKey: async () => { if (front()) adb(serial, 'shell', 'input', 'keyevent', '4'); } };
  await forAll(pg, ctx0, [size], async () => {});
  if (!flag('--no-flows')) {
    await pg.ev(`Theme.set('light'); return 1`);
    log('  Abläufe phone');
    await runFlows(pg, { ...ctx0, theme: 'light', size, lang: LANG, roots: { files: opt('--phone-files', '/storage/emulated/0/Documents/UF-Tour') } }, { OUT, record, log });
  }
  pg.close();
}

async function runUrl() {
  const base = opt('--url'), user = opt('--user'), pass = opt('--pass');
  if (!base || !user || !pass) { log('url: --url, --user, --pass fehlen'); return; }
  for (const mobile of [false, true]) {
    const target = mobile ? 'urlmob' : 'url';
    const t = await startEdge((mobile ? 9254 : 9253) + OFF, 1280, 900);
    const pg = await new Page(t.webSocketDebuggerUrl, target).open();
    const sizes = pickSizes(mobile ? MOB : DESK);
    if (!sizes.length) { pg.close(); continue; }
    const setSize = async sz => { await pg.call('Emulation.setDeviceMetricsOverride', { width: sz.w, height: sz.h, deviceScaleFactor: sz.dsf || 1, mobile: !!sz.mobile }); };
    await setSize(sizes[0]);
    const ctx0 = { target, c: { mobile, server: true, tauri: false, phoneApp: false, desktop: false } };
    if (!mobile) await loginShots(pg, { ...ctx0, size: sizes[0], lang: LANG }, base);
    log(`  Anmeldung ${target}: HTTP ${await loginPage(pg, base, user, pass, mobile ? null : opt('--code'))}`);
    await pg.call('Page.navigate', { url: base + '/' }); await sleep(4000);
    pg.takeErrors();
    // Freigaben zuerst: ungefragte Dialoge beim Öffnen sind hier gefallen
    await pg.ev(`window.__tourRoots = { files: '/srv' }; return 1`);
    await pg.ev(GUARD.replace(/^\(/, 'return (')).catch(() => {});
    await setLang(pg);
    await forAll(pg, ctx0, sizes, setSize);
    if (!mobile) await cacheCheck(pg, base);
    pg.close();
  }
}

// ---------------------------------------------------------------- Bericht
const SEV = ['Blocker', 'schwer', 'mittel', 'Optik'];
function writeReport() {
  fs.writeFileSync(path.join(OUT, 'funde.json'), JSON.stringify(findings, null, 1));
  fs.writeFileSync(path.join(OUT, 'gesehen.json'), JSON.stringify(Object.fromEntries(Object.entries(seen).map(([k, v]) => [k, [...v]])), null, 1));
  // gleiche Ursache zusammenfassen: Prüfart + Element (+ Text bei Fehlern)
  const groups = new Map();
  for (const f of findings) {
    const norm = s => (s || '').replace(/\d+(\.\d+)?/g, '#');
    const key = f.check + '|' + (f.sig || norm(f.detail).slice(0, 90)) + (f.check === 'klick-blocker' || f.check === 'ebene' ? '|' + f.state.split('~')[0] : '');
    const g = groups.get(key) || groups.set(key, { ...f, where: new Set(), states: new Set(), n: 0, marks: [] }).get(key);
    g.n++; g.where.add(`${f.target} ${f.size} ${f.theme}`); g.states.add(f.state);
    if (f.mark && g.marks.length < 3) g.marks.push(f.mark);
    if (SEV.indexOf(f.sev) < SEV.indexOf(g.sev)) g.sev = f.sev;
  }
  const list = [...groups.values()].sort((a, b) => SEV.indexOf(a.sev) - SEV.indexOf(b.sev) || b.n - a.n);
  const cnt = s => list.filter(g => g.sev === s).length;
  const md = [`# Prüf-Rundgang ${stamp}`, '', `Ziele: ${TARGETS.join(', ')} · Themen: ${THEMES.join(', ')} · Sprache: ${LANG} · Rundgang: ${SWEEP ? 'ja' : 'nein'}`, '',
    `Funde (zusammengefasst): ${SEV.map(s => `${s} ${cnt(s)}`).join(' · ')} · Einzelstellen: ${findings.length}`, '',
    '| # | Schwere | Prüfung | Element | Befund | Zustände | Wo | Bild |', '|---|---|---|---|---|---|---|---|'];
  list.forEach((g, i) => {
    const esc = s => String(s || '').replace(/\|/g, '\\|').replace(/\n/g, ' ');
    md.push(`| ${i + 1} | ${g.sev} | ${g.check} | ${esc(g.sig)}${g.label ? ' „' + esc(g.label.slice(0, 40)) + '“' : ''} | ${esc(g.detail)} | ${esc([...g.states].slice(0, 6).join(', '))}${g.states.size > 6 ? ` (+${g.states.size - 6})` : ''} | ${esc([...g.where].slice(0, 4).join('; '))}${g.where.size > 4 ? ` (+${g.where.size - 4})` : ''} | ${esc(g.marks[0] || g.shot || '')} |`);
  });
  fs.writeFileSync(path.join(OUT, 'bericht.md'), md.join('\n') + '\n');
  return list;
}

// ---------------------------------------------------------------- Ablauf
const cleanup = () => {
  if (flag('--keep')) return;
  for (const p of children) { try { if (process.platform === 'win32') execFileSync('taskkill', ['/T', '/F', '/PID', String(p.pid)], { stdio: 'ignore' }); else p.kill(); } catch { /* schon weg */ } }
};
process.on('SIGINT', () => { cleanup(); process.exit(2); });
try {
  log(`Prüf-Rundgang → ${OUT}`);
  for (const t of TARGETS) {
    const t0 = Date.now();
    log(`== ${t}`);
    try {
      if (t === 'server') await runServer(false);
      else if (t === 'servermob') await runServer(true);
      else if (t === 'pc') await runPc(false);
      else if (t === 'pcmob') await runPc(true);
      else if (t === 'phone') await runPhone();
      else if (t === 'url') await runUrl();
      else log('unbekanntes Ziel ' + t);
    } catch (e) { log(`!! ${t}: ${e.stack || e}`); findings.push({ target: t, size: '-', theme: '-', lang: LANG, state: '-', check: 'werkzeug', sev: 'mittel', sig: '', label: '', detail: 'Ziel abgebrochen: ' + e.message, shot: null }); }
    log(`   ${t}: ${Math.round((Date.now() - t0) / 1000)} s`);
    writeReport();
  }
} finally { cleanup(); }
const list = writeReport();
const bad = list.filter(g => g.sev === 'Blocker' || g.sev === 'schwer');
log(`== ${list.length} Funde (${SEV.map(s => s + ' ' + list.filter(g => g.sev === s).length).join(', ')}), Bericht ${path.join(OUT, 'bericht.md')}`);
for (const g of bad.slice(0, 15)) log(`   ${g.sev}: ${g.check} ${g.sig} ${g.detail} [${[...g.states].slice(0, 3).join(', ')}]`);
process.exit(bad.length ? 1 : 0);
