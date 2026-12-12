// 0.4 Abschnitt 6, Umzug PC → Server (E6) Ende zu Ende – nur Testdaten!
// PC = eigene PC-Testinstanz (CDP 9224, frischer Datenordner, Bibliothek mit Testbildern + PDF), Server = Prüf-Instanz.
// Am Server bekommt ein neues Mitglied „Bea“ seine eigene Freigabe INNERHALB eines bestehenden Foto-Bibliotheksordners
// (Dokumente kommen dort additiv dazu). Geprüft: Dateien gleich (Prüfsumme), Name einer Person, Album, Favorit (bei Bea
// persönlich), Dokument-Korrektur, Datumskorrektur, PDF in Dokumente, Fortsetzen (alles übersprungen), PC unverändert.
//   node tools/ui-check/move.mjs --base http://127.0.0.1:8091 --admin Verwalter:verwalter-1 --root <Server-Testordner> --lib <PC-Bibliothek>
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';

const args = process.argv.slice(2);
const opt = (n, d) => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : d; };
const base = opt('--base', 'http://127.0.0.1:8091');
const [au, ap] = opt('--admin', 'Verwalter:verwalter-1').split(':');
const root = opt('--root'), lib = opt('--lib');
let fails = 0;
const check = (ok, what, info = '') => { if (!ok) fails++; console.log(`${ok ? 'OK    ' : 'FEHLER'} ${what}${info ? ' – ' + info : ''}`); };
const sleep = ms => new Promise(r => setTimeout(r, ms));
const sha = p => crypto.createHash('sha256').update(fs.readFileSync(p)).digest('hex');

// ---------- Server ----------
async function session(user, pass) {
  const r = await fetch(base + '/login', { method: 'POST', body: new URLSearchParams({ user, pass }), redirect: 'manual' });
  const ck = (r.headers.get('set-cookie') || '').split(';')[0];
  return async (cmd, body = {}) => { const x = await fetch(`${base}/api/${cmd}`, { method: 'POST', headers: { cookie: ck, 'content-type': 'application/json' }, body: JSON.stringify(body) }); const t = await x.text(); if (!x.ok) throw new Error(`${cmd}: ${t}`); return t ? JSON.parse(t) : null; };
}
const admin = await session(au, ap);
const fotos = path.join(root, 'fotos');
fs.mkdirSync(fotos, { recursive: true });
await admin('library_add', { path: fotos }).catch(() => 0);
const acc = await admin('account', { op: 'create', user: 'Bea', pass: 'bea-pass-12', role: 'member', sharePath: path.join(fotos, 'Bea') });
check(!!acc.created, 'Server: Mitglied Bea mit Freigabe im Foto-Bibliotheksordner');
const roots = await admin('library_list');
check(!roots.some(r => r.path.toLowerCase().endsWith('\\bea') || r.path.toLowerCase().endsWith('/bea')), 'Freigabe ist kein eigener Bibliotheksordner (liegt im Foto-Ordner)');

// ---------- PC (CDP) ----------
const list = await (await fetch('http://127.0.0.1:9224/json')).json();
const page = list.find(t => t.type === 'page' && !/devtools:/.test(t.url));
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise(r => ws.onopen = r);
let id = 0; const waiting = new Map();
ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && waiting.has(d.id)) { waiting.get(d.id)(d.result ?? d); waiting.delete(d.id); } };
const call = (method, params) => new Promise(res => { const my = ++id; waiting.set(my, res); ws.send(JSON.stringify({ id: my, method, params })); });
const pc = async (cmd, a = {}) => {
  const r = await call('Runtime.evaluate', { expression: `Api.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(a)}).then(v => JSON.stringify(v ?? null))`, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(cmd + ': ' + (r.exceptionDetails.exception?.description || r.exceptionDetails.exception?.value || r.exceptionDetails.text));
  return JSON.parse(r.result.value);
};
await pc('library_add', { path: lib }).catch(() => 0);
// Dokumente am PC: eigener Dokument-Ordner (wie üblich)
const docDir = opt('--docs');
if (docDir) await pc('library_add', { path: docDir, area: 'documents' }).catch(() => 0);
// einlesen inkl. Gesichter
let tl, faces = [], faceAsset = null;
for (let i = 0; i < 180; i++) {
  const st = await pc('index_status');
  tl = await pc('timeline', {});
  if (!st.running && tl.ids.length) {
    for (const a of tl.ids) { const f = await pc('asset_faces', { id: a }); if (f.length) { faces = f; faceAsset = a; break; } }
    if (faces.length) break;
  }
  await sleep(1000);
}
check(tl.ids.length >= 3 && faces.length > 0, 'PC: eingelesen mit Gesichtern', `${tl.ids.length} Fotos`);
// Angaben am PC
const [p1, p2] = tl.ids;
await pc('fav_set', { ids: [p1], on: true });
await pc('album_create', { title: 'Umzugstest', ids: [p1, p2] });
await pc('people_set', { ids: [faces[0].id], name: 'Testperson Umzug' });
await pc('date_fix', { ids: [p2], shift: 86400000 });
const d2 = await pc('asset_detail', { id: p2, exif: false });
const docs = await pc('docs_list', { text: '' });
const pdf = docs.find(d => /\.pdf$/i.test(d.name));
if (pdf) await pc('docs_set', { id: pdf.id, key: 'sender', value: 'Umzug GmbH', reset: false });
check(!!pdf, 'PC: PDF in Dokumente, Absender korrigiert');
// Stand der Dateien am PC vor dem Umzug (nach den Angaben – die ändern die Dateien nicht, aber sicher ist sicher)
const snap = () => Object.fromEntries([lib, docDir].filter(Boolean).flatMap(d => fs.readdirSync(d).map(n => [path.basename(d) + '/' + n, sha(path.join(d, n))])));
const before = snap();

// ---------- Umzug ----------
await pc('server_probe', { url: base });
const who = await pc('server_login', { url: base, user: 'Bea', pass: 'bea-pass-12' });
check(who.share?.name === 'Bea', 'Anmeldung als Bea, Ziel = eigene Freigabe', JSON.stringify(who.share?.path));
const plan = await pc('move_plan');
const ids = plan.roots.map(r => r.id);
const files = plan.roots.reduce((a, r) => a + r.files, 0);
await pc('move_start', { roots: ids });
let x;
for (let i = 0; i < 600; i++) { x = await pc('move_status'); if (x && !x.running) break; await sleep(1000); }
check(x && !x.failed.length && x.done === files, 'Umzug fertig ohne Fehler', JSON.stringify({ done: x?.done, files, failed: x?.failed?.slice(0, 3), taken: x?.taken, pending: x?.pending }));

// ---------- am Server als Bea prüfen ----------
const bea = await session('Bea', 'bea-pass-12');
const dst = path.join(fotos, 'Bea');
const same = Object.entries(before).every(([n, h]) => fs.existsSync(path.join(dst, n)) && sha(path.join(dst, n)) === h);
check(same, 'Dateien am Server gleich (Prüfsumme)', dst);
await sleep(3000);
const btl = await bea('timeline', {});
check(btl.ids.length === tl.ids.length, 'Bea sieht alle Fotos', `${btl.ids.length} von ${tl.ids.length}`);
const favs = await bea('fav_list');
check(favs.length === 1, 'Favorit bei Bea (persönlich)', JSON.stringify(favs));
const albs = await bea('albums_list');
const al = JSON.stringify(albs);
check(/Umzugstest/.test(al), 'Album übernommen');
const names = await bea('people_names');
check(names.some(n => n[0] === 'Testperson Umzug'), 'Name der Person übernommen', JSON.stringify(names.slice(0, 5)));
const bdocs = await bea('docs_list', { text: '' });
const bpdf = bdocs.find(d => /\.pdf$/i.test(d.name));
check(!!bpdf, 'PDF in Dokumente (Freigabe im Foto-Ordner: additiv)');
check(bpdf && (await bea('docs_detail', { id: bpdf.id })).sender === 'Umzug GmbH', 'Dokument-Korrektur übernommen');
const bp2 = btl.ids.length ? await (async () => { for (const a of btl.ids) { const d = await bea('asset_detail', { id: a, exif: false }); if (d.name === d2.name) return d; } })() : null;
check(bp2 && bp2.taken_at === d2.taken_at, 'Datumskorrektur übernommen', `${bp2?.taken_at} / ${d2.taken_at}`);
const adminFav = await admin('fav_list');
check(!adminFav.length, 'gemeinsame Favoriten unberührt');

// ---------- Fortsetzen: noch einmal = alles übersprungen ----------
await pc('move_start', { roots: ids });
for (let i = 0; i < 600; i++) { x = await pc('move_status'); if (x && !x.running) break; await sleep(1000); }
check(x.skipped === files && !x.failed.length, 'zweiter Lauf: alles schon da, nichts doppelt', `${x.skipped} von ${files}`);
const onServer = [lib, docDir].filter(Boolean).reduce((a, d) => a + fs.readdirSync(path.join(dst, path.basename(d))).filter(n => !n.startsWith('.')).length, 0);
check(onServer === Object.keys(before).length, 'keine Doppel am Server', `${onServer} / ${Object.keys(before).length}`);
// ---------- PC unverändert ----------
const after = snap();
check(JSON.stringify(after) === JSON.stringify(before), 'PC: alle Dateien unverändert, nichts gelöscht');
console.log(`== ${fails ? fails + ' FEHLER' : 'alles OK'}`);
ws.close();
process.exit(fails ? 1 : 0);
