// 0.4 Abschnitt 5, Ende-zu-Ende: ein „Handy“ (PC-Testinstanz in der Handy-Rolle, CDP 9224) koppelt sich als Mitglied
// mit der Prüf-Instanz des Servers und überträgt Dateien über die Abgleich-Verbindung – nur Testdaten!
//   node tools/ui-check/phone-files.mjs --base http://127.0.0.1:8091 --user Anna --pass anna-pass-1 --root <Testordner>
// Prüft: Kopplung durch das Mitglied (Besitzer = Konto), Speicherorte nach Rechten, Senden (Datei + Ordner, Prüfsumme),
// Holen, Verschieben (Quelle erst danach weg), kein Schreiben ohne Recht, Abbrechen.
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';

const args = process.argv.slice(2);
const opt = (n, d) => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : d; };
const base = opt('--base', 'http://127.0.0.1:8091');
const user = opt('--user', 'Anna'), pass = opt('--pass', 'anna-pass-1');
const root = opt('--root');
const port = opt('--port', '9224');

let fails = 0;
const check = (ok, what, info = '') => { if (!ok) fails++; console.log(`${ok ? 'OK    ' : 'FEHLER'} ${what}${info ? ' – ' + info : ''}`); };
const sleep = ms => new Promise(r => setTimeout(r, ms));
const sha = p => crypto.createHash('sha256').update(fs.readFileSync(p)).digest('hex');

// Server: als Mitglied anmelden und eine Einladung erzeugen
const lr = await fetch(base + '/login', { method: 'POST', body: new URLSearchParams({ user, pass }), redirect: 'manual' });
const ck = (lr.headers.get('set-cookie') || '').split(';')[0];
const api = async (cmd, body = {}) => { const r = await fetch(`${base}/api/${cmd}`, { method: 'POST', headers: { cookie: ck, 'content-type': 'application/json' }, body: JSON.stringify(body) }); const t = await r.text(); if (!r.ok) throw new Error(`${cmd}: ${t}`); return t ? JSON.parse(t) : null; };
await api('sync_invite', {});
const st = await api('sync_state');
check(!!st.invite?.text, 'Mitglied erzeugt eine Einladung');

// „Handy“: koppeln
const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = list.find(t => t.type === 'page' && !/devtools:/.test(t.url));
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise(r => ws.onopen = r);
let id = 0; const waiting = new Map();
ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && waiting.has(d.id)) { waiting.get(d.id)(d.result ?? d); waiting.delete(d.id); } };
const call = (method, params) => new Promise(res => { const my = ++id; waiting.set(my, res); ws.send(JSON.stringify({ id: my, method, params })); });
const inv = async (cmd, a = {}) => {
  const r = await call('Runtime.evaluate', { expression: `Api.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(a)}).then(v => JSON.stringify(v ?? null))`, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(cmd + ': ' + (r.exceptionDetails.exception?.description || r.exceptionDetails.exception?.value || r.exceptionDetails.text));
  return JSON.parse(r.result.value);
};
const name = await inv('sync_join', { code: st.invite.text });
check(!!name, 'Handy gekoppelt', name);
const st2 = await api('sync_state');
check(st2.peers.some(p => p.role === 'phone'), 'Mitglied sieht sein Handy am Server');

// Speicherorte nach Annas Rechten
const pl = await inv('remote_fm', { cmd: 'places', args: {} });
const names = pl.places.map(p => p.name).sort();
check(JSON.stringify(names) === JSON.stringify(['Ablage', 'Anna', 'Familie']), 'Speicherorte am Handy = Rechte von Anna', names.join(', '));
const P = n => pl.places.find(p => p.name === n).path;

// Senden: eine Datei (3 MB, mehrere Stücke) und ein Ordner mit Unterordner
const src = path.join(root, 'send');
fs.rmSync(src, { recursive: true, force: true });
fs.mkdirSync(path.join(src, 'Ordner', 'Unter'), { recursive: true });
fs.writeFileSync(path.join(src, 'gross.bin'), crypto.randomBytes(3 * 1024 * 1024 + 123));
fs.writeFileSync(path.join(src, 'Ordner', 'a.txt'), 'a');
fs.writeFileSync(path.join(src, 'Ordner', 'Unter', 'b.txt'), 'b');
const waitDone = async () => { for (let i = 0; i < 120; i++) { const x = await inv('remote_status'); if (x && !x.running) return x; await sleep(500); } return null; };
await inv('remote_send', { paths: [path.join(src, 'gross.bin'), path.join(src, 'Ordner')], dir: P('Anna') });
let x = await waitDone();
check(x && x.done === 3 && !x.failed.length, 'Datei + Ordner gesendet', JSON.stringify(x));
const annaDir = P('Anna');
check(fs.existsSync(path.join(annaDir, 'gross.bin')) && sha(path.join(annaDir, 'gross.bin')) === sha(path.join(src, 'gross.bin')), 'große Datei angekommen und gleich');
check(fs.existsSync(path.join(annaDir, 'Ordner', 'Unter', 'b.txt')), 'Ordnerstruktur bleibt');
check(fs.existsSync(path.join(src, 'gross.bin')), 'Kopieren: Quelle bleibt');

// kein Recht: nur lesen (Ablage)
await inv('remote_send', { paths: [path.join(src, 'Ordner', 'a.txt')], dir: P('Ablage') });
x = await waitDone();
check(x && x.done === 0 && x.failed.length === 1, 'Ablage (nur lesen): abgelehnt', JSON.stringify(x?.failed));

// Verschieben: Quelle erst nach Prüfung weg
fs.writeFileSync(path.join(src, 'weg.txt'), 'verschieben');
await inv('remote_send', { paths: [path.join(src, 'weg.txt')], dir: P('Familie'), mv: true });
x = await waitDone();
check(x?.done === 1 && !fs.existsSync(path.join(src, 'weg.txt')) && fs.readFileSync(path.join(P('Familie'), 'weg.txt'), 'utf8') === 'verschieben', 'Verschieben: angekommen, am Handy entfernt');

// Holen
const got = path.join(root, 'geholt');
fs.rmSync(got, { recursive: true, force: true });
fs.mkdirSync(got, { recursive: true });
await inv('remote_fetch', { paths: [path.join(annaDir, 'gross.bin')], dst: got });
x = await waitDone();
check(x?.done === 1 && sha(path.join(got, 'gross.bin')) === sha(path.join(src, 'gross.bin')), 'Holen: Datei am Handy und gleich');
await inv('remote_fetch', { paths: [path.join(annaDir, 'gross.bin')], dst: got });
x = await waitDone();
check(fs.existsSync(path.join(got, 'gross (2).bin')), 'Holen überschreibt nie (zweiter Name)');

// Liste, Ordner anlegen, Papierkorb am Server über das Handy
const l = await inv('remote_fm', { cmd: 'list', args: { path: annaDir } });
check(l.some(i => i.name === 'gross.bin'), 'Liste am Server');
const nd = await inv('remote_fm', { cmd: 'mkdir', args: { path: annaDir, name: 'Vom Handy' } });
check(fs.existsSync(nd), 'Ordner am Server angelegt');
const t = await inv('remote_fm', { cmd: 'trash', args: { paths: [nd] } });
check(t.done === 1 && !fs.existsSync(nd), 'in den Papierkorb der Freigabe');
let denied = '';
try { await inv('remote_fm', { cmd: 'list', args: { path: path.join(path.dirname(annaDir), '..', 'data') } }); } catch (e) { denied = String(e); }
check(!!denied, 'außerhalb der Rechte: abgelehnt', denied.slice(0, 80));

// Abbrechen einer laufenden Übertragung
fs.writeFileSync(path.join(src, 'riesig.bin'), crypto.randomBytes(40 * 1024 * 1024));
await inv('remote_send', { paths: [path.join(src, 'riesig.bin')], dir: P('Anna') });
await sleep(300);
await inv('remote_cancel');
x = await waitDone();
check(x && x.done === 0, 'Abbrechen hält an', JSON.stringify({ done: x?.done, failed: x?.failed }));

console.log(`== ${fails ? fails + ' FEHLER' : 'alles OK'}`);
ws.close();
process.exit(fails ? 1 : 0);
