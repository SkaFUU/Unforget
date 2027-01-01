// Aktualisieren-Zeichen in „Fotos“ prüfen (A3.10, A3.11, A6.4): zwei eigene Server auf 127.0.0.1 mit eigenen
// Datenordnern, einer als PC, einer in der Handy-Rolle (UNFORGET_LIVE), Browser ohne Fenster, erzeugte Prüfbilder.
//   node tools/ui-check/fetch.mjs [--exe <unforget-server>] [--out <ordner>] [--port <n>]
// Das Wecken durch Android selbst (A3.8, A3.9) lässt sich nur am Gerät prüfen.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { ROOT, cdp, sleep, browser } from '../edit-probe/lib.mjs';

const argv = process.argv.slice(2), opt = (n, d) => { const i = argv.indexOf(n); return i >= 0 ? argv[i + 1] : d; };
const PORT = +opt('--port', 9471), OUT = opt('--out', path.join(os.tmpdir(), 'uf-fetch'));
const EXE = opt('--exe', path.join(ROOT, 'src-tauri/target/debug/unforget-server.exe'));
for (const d of ['pc', 'handy', 'fotos', 'ziel']) fs.rmSync(path.join(OUT, d), { recursive: true, force: true, maxRetries: 20, retryDelay: 250 });
for (const d of ['pc', 'handy', 'fotos', 'ziel']) fs.mkdirSync(path.join(OUT, d), { recursive: true });
let fails = 0;
const check = (ok, what, info = '') => { if (!ok) fails++; console.log(`${ok ? 'OK    ' : 'FEHLER'} ${what}${info ? ' – ' + info : ''}`); };

const procs = [];
process.on('exit', () => procs.forEach(p => { try { p.kill(); } catch { /* weg */ } }));
async function start(name, n, env = {}, first = true) {
  const port = PORT + 100 + n;
  const p = spawn(EXE, ['--data', path.join(OUT, name), '--listen', `127.0.0.1:${port}`, '--ui', path.join(ROOT, 'ui'), '--no-samba'],
    { stdio: ['ignore', 'pipe', 'ignore'], env: { ...process.env, UNFORGET_SYNC_BIND: `127.0.0.1:${PORT + 38700 + n}`, UNFORGET_SYNC_HOSTS: '127.0.0.1', ...env } });
  procs.push(p);
  let out = '';
  p.stdout.on('data', d => { out += d; });
  for (let i = 0; i < 1200; i++) {
    const code = /\b[A-HJ-NP-Z2-9]{8}\b/.exec(out)?.[0];
    if (first ? code : await fetch(`http://127.0.0.1:${port}/login`).then(r => r.ok, () => false)) return { p, code, url: `http://127.0.0.1:${port}/` };
    await sleep(50);
  }
  throw new Error('Server startet nicht');
}
async function ui(name, n, s) {
  browser('C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', PORT + n, path.join(OUT, 'edge-' + name + process.pid), s.url + 'login');
  const c = await cdp(PORT + n, undefined, false);
  await sleep(800);
  await c.page(`await fetch('/login',{method:'POST',body:new URLSearchParams({code:'${s.code}',user:'pruefer',pass:'pruef-${process.pid}-lokal'})});return 1`);
  c.go = async () => {
    await c.call('Page.navigate', { url: s.url });
    for (let i = 0; i < 300; i++) { await sleep(100); if (await c.page(`return typeof Fetch!=='undefined'&&!!document.querySelector('#tlSync')?.onclick`).catch(() => false)) return; }
    throw new Error('Oberfläche lädt nicht');
  };
  await c.go();
  c.inv = (cmd, args = {}) => c.page(`return Api.invoke(${JSON.stringify(cmd)},${JSON.stringify(args)})`);
  c.shot = async (file, w, h, dark = false, mobile = false) => {
    // Frage nach Updates (nur am Server) nicht im Bild
    await c.page(`[...document.querySelectorAll('button')].find(b=>b.textContent==='Nein'||b.textContent==='No')?.click();return 1`);
    await c.call('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 1, mobile });
    await c.page(`document.documentElement.dataset.theme=${JSON.stringify(dark ? 'dark' : 'light')};return 1`);
    await sleep(250);
    const r = await c.call('Page.captureScreenshot', { format: 'png' });
    fs.writeFileSync(path.join(OUT, file + '.png'), Buffer.from(r.result.data, 'base64'));
  };
  return c;
}
// WLAN zwischen Handy und PC: rate = Bytes/s je Verbindung (0 = ungebremst), tot = es kommt nichts mehr an, ohne Abmeldung
const wlan = { rate: 0, tot: false, all: new Set() };
net.createServer(a => {
  const b = net.connect(PORT + 38700, '127.0.0.1');
  for (const [x, y, up] of [[a, b, true], [b, a, false]]) {
    wlan.all.add(x);
    x.setMaxListeners(0);
    x.on('error', () => {});
    x.on('close', () => { wlan.all.delete(x); y.destroy(); });
    (async () => {
      try {
        for await (const d of x) for (let i = 0; i < d.length;) {
          while (wlan.tot) await sleep(100);
          const n = up && wlan.rate ? Math.ceil(wlan.rate / 4) : d.length;
          if (!y.write(d.subarray(i, i + n))) await new Promise(r => { y.once('drain', r); y.once('close', r); });
          i += n;
          if (up && wlan.rate) await sleep(250);
        }
      } catch { /* zu */ }
    })();
  }
}).listen(PORT + 38800, '127.0.0.1').unref();
const until = async (f, ms, what) => { const t = Date.now(); while (Date.now() - t < ms) { const r = await f(); if (r) return r; await sleep(200); } throw new Error('Zeit um: ' + what); };

let [sPc, sPh] = await Promise.all([start('pc', 0), start('handy', 1, { UNFORGET_LIVE: '1' })]);
const [pc, ph] = await Promise.all([ui('pc', 0, sPc), ui('handy', 1, sPh)]);
const visible = c => c.page(`const b=document.querySelector('#tlSync');return !b.hidden&&b.getBoundingClientRect().width>0`);
check(!await visible(pc), 'ohne verbundenes Handy kein Zeichen');

// Prüfbilder im Browser erzeugen
let nr = 0;
const photo = async (mb = 0) => {
  const b64 = await pc.page(`const c=document.createElement('canvas');c.width=640;c.height=480;const x=c.getContext('2d');for(let i=0;i<60;i++){x.fillStyle='hsl('+Math.random()*360+' 70% 55%)';x.fillRect(Math.random()*640,Math.random()*480,160,120)}return c.toDataURL('image/jpeg',.9).split(',')[1]`);
  fs.writeFileSync(path.join(OUT, 'fotos', `IMG_20260${1 + nr % 8}1${nr % 9}_12000${nr % 10}_${nr}.jpg`), Buffer.concat([Buffer.from(b64, 'base64'), Buffer.alloc(mb << 20, nr)]));
  nr++;
};
const phoneIndex = async () => {
  await ph.inv('index_start');
  await until(async () => (await ph.page(`return (await Api.invoke('timeline',{filter:{}}).catch(()=>null))?.ids?.length??Timeline.current().data?.ids?.length??0`)) >= nr, 30000, 'Handy liest ein');
};
// neues Foto, das erst mit dem Druck auf das Zeichen gehen kann (bis dahin angehalten, sonst kommt es von selbst)
const held = async () => {
  await ph.inv('settings_set', { key: 'syncPaused', value: true });
  await photo(); await phoneIndex();
  await sleep(1500);
  await ph.inv('settings_set', { key: 'syncPaused', value: false });
};
// Zeichen drücken; Zeiten bis zum Drehen und bis zur Meldung
const press = c => c.page(`document.querySelector('.toast')?.remove();const t0=performance.now();document.querySelector('#tlSync').click();const spin=document.querySelector('#tlSync').classList.contains('busy');
  while(performance.now()-t0<60000){const m=document.querySelector('.toast .fetch-msg');if(m)return{spin,ms:Math.round(performance.now()-t0),text:m.textContent,busy:document.querySelector('#tlSync').classList.contains('busy'),n:Timeline.current().data?.ids?.length||0};await sleep(20)}return{spin,ms:-1,text:''}`);
// „Alles aktuell“ ist nur richtig, wenn das Foto da schon in der Zeitleiste steht (es geht nach dem Fortsetzen auch von
// selbst los und kann schneller sein als der Druck). Dann noch einmal, sonst gilt die Meldung.
const fresh = async (c, tries = 5) => {
  let r;
  for (let i = 0; i < tries; i++) {
    await held();
    r = await press(c);
    const n = await pc.page(`return (await Api.invoke('timeline',{filter:{}}).catch(()=>null))?.ids?.length??Timeline.current().data?.ids?.length??0`);
    if (!/Alles aktuell/.test(r.text) || n < nr) break;
  }
  return r;
};
const show = r => `„${r.text}“ nach ${r.ms} ms`;

await photo(); await photo();
await ph.inv('library_add', { path: path.join(OUT, 'fotos') });
await phoneIndex();
await pc.inv('sync_invite', {});
const code = (await pc.inv('sync_state')).invite.text;
{
  const inv = JSON.parse(Buffer.from(code.split('d=')[1], 'base64'));
  inv.port = PORT + 38800;
  await ph.inv('sync_join', { code: 'unforget://pair?d=' + Buffer.from(JSON.stringify(inv)).toString('base64') });
}
const dev = await until(async () => (await pc.inv('sync_state')).peers.find(p => p.role === 'phone')?.device, 10000, 'gekoppelt');
// die App springt beim Koppeln auf „Handys“
await sleep(1000);
await pc.page(`App.show('photos');return 1`);
await until(() => visible(pc), 5000, 'Zeichen erscheint');
check(true, 'nach dem Koppeln ist das Zeichen da');
await until(async () => (await pc.inv('sync_transfer')).devices?.[dev]?.live, 60000, 'Handy offen');

let r = await press(pc);
check(r.spin && /Vom Handy ist noch nichts/.test(r.text), 'nichts ausgewählt', show(r));
await pc.inv('settings_set', { key: 'syncTarget', value: path.join(OUT, 'ziel') });
await pc.inv('photos_set', { device: dev, on: true });
await pc.inv('folders_setup_done', { device: dev });
r = await press(pc);
check(r.spin && /2 neue Fotos/.test(r.text) && r.n >= 2, 'erste Fotos holen', `${show(r)}, ${r.n} in der Zeitleiste`);
r = await press(pc);
check(/Alles aktuell/.test(r.text) && r.ms < 10000, 'nichts Neues', show(r));
r = await fresh(pc);
check(/^1 neues Foto$/.test(r.text.trim()) && r.n >= 3, 'ein neues Foto', `${show(r)}, ${r.n} in der Zeitleiste`);
await pc.shot('pc-hell', 1280, 800);
await pc.shot('pc-dunkel', 1280, 800, true);

await ph.inv('settings_set', { key: 'syncPaused', value: true });
r = await press(pc);
check(/angehalten/.test(r.text), 'am Handy angehalten', show(r));
await ph.inv('settings_set', { key: 'syncPaused', value: false });

// ohne Zeichen: neues Foto kommt von selbst, solange Unforget am Handy offen ist
await photo(); await phoneIndex();
const t1 = Date.now();
const auto = await until(() => pc.page(`return (Timeline.current().data?.ids?.length||0)>=${nr}`), 60000, 'von selbst').catch(() => false);
check(auto, 'neues Foto kommt von selbst', `nach ${Date.now() - t1} ms in der Zeitleiste`);

// Handy-App: gleiche Oberfläche, Api.server aus = Weg über sync_now
await ph.call('Emulation.setDeviceMetricsOverride', { width: 360, height: 760, deviceScaleFactor: 1, mobile: true });
await ph.page(`Api.server=false;App.mobile=true;document.documentElement.classList.add('mobile','phone-app');Fetch.init();return 1`);
await until(() => visible(ph), 5000, 'Zeichen am Handy');
r = await fresh(ph);
check(/1 neues Foto gesendet/.test(r.text), 'Handy sendet', show(r));
await ph.shot('handy-360-hell', 360, 760, false, true);
await ph.shot('handy-360-130-dunkel', 277, 585, true, true);
r = await press(ph);
check(/Alles aktuell/.test(r.text), 'Handy: nichts Neues', show(r));

// zwei Sprachen
await pc.page(`App.setLang('en');return 1`);
r = await press(pc);
check(/^(1 new photo|Everything is up to date)/.test(r.text), 'Englisch', show(r));
await pc.page(`App.setLang('de');return 1`);

// abgelehnt, weil der Zielordner fehlt: nicht „Alles aktuell“
await pc.inv('settings_set', { key: 'syncTarget', value: '' });
await photo(); await phoneIndex();
r = await press(pc);
check(/Noch kein Ordner/.test(r.text), 'kein Zielordner', show(r));
r = await press(ph);
check(/^1 Foto ausgelassen/.test(r.text), 'Handy: ausgelassen', show(r));
await pc.inv('settings_set', { key: 'syncTarget', value: path.join(OUT, 'ziel') });
r = await press(pc);
check(/^1 Foto ausgelassen/.test(r.text), 'PC: ausgelassen', show(r));

// … am Handy gelöscht: nichts mehr zu melden
fs.rmSync(path.join(OUT, 'fotos', fs.readdirSync(path.join(OUT, 'fotos')).find(f => f.endsWith(`_${nr - 1}.jpg`))));
nr--;
await ph.inv('index_start');
await until(async () => (await ph.page(`return Timeline.current().data?.ids?.length??0`)) <= nr, 30000, 'gelöscht');
r = await press(pc);
check(/^Alles aktuell/.test(r.text), 'ausgelassenes Foto gelöscht', show(r));

// unter Last: nie „Alles aktuell“, solange ein Foto fehlt
{
  const load = os.cpus().map(() => { const p = spawn(process.execPath, ['-e', 'for(;;);'], { stdio: 'ignore' }); os.setPriority(p.pid, 10); return p; });
  procs.push(...load);
  await sleep(1000);
  for (let i = 0; i < 6; i++) {
    r = await fresh(pc, 1);
    check(r.n >= nr && /^(1 neues Foto|Alles aktuell)/.test(r.text), `unter Last, Foto ${i + 1}`, `${show(r)}, ${r.n} von ${nr} in der Zeitleiste`);
  }
  load.forEach(p => p.kill());
}

// Übertragung läuft schon und Unforget ist am Handy im Hintergrund: drehen, dann das Ergebnis
await ph.inv('settings_set', { key: 'syncPaused', value: true });
for (let i = 0; i < 12; i++) await photo(40);
await phoneIndex();
await ph.inv('sync_visible', { on: false });
await until(async () => !(await pc.inv('sync_transfer')).devices?.[dev]?.live, 90000, 'Handy im Hintergrund');
await ph.inv('settings_set', { key: 'syncPaused', value: false });
await until(async () => { const t = (await pc.inv('sync_transfer')).devices?.[dev]?.tx; return t?.state === 'running' && t.open; }, 20000, 'Übertragung läuft');
r = await press(pc);
check(/^\d+ neue Fotos$/.test(r.text.trim()) && r.n >= nr, 'Handy sendet im Hintergrund', `${show(r)}, ${r.n} von ${nr} in der Zeitleiste`);
await ph.inv('sync_visible', { on: true });
await until(async () => (await pc.inv('sync_transfer')).devices?.[dev]?.live, 30000, 'Handy wieder offen');

// Handy bricht weg (Prozess beendet): während einer Übertragung vor bzw. nach dem Druck und gleich nach dem Druck
const again = async () => {
  sPh = await start('handy', 1, { UNFORGET_LIVE: '1' }, false);
  await ph.go();
  await until(async () => (await pc.inv('sync_transfer')).devices?.[dev]?.live, 60000, 'Handy wieder da');
  await sleep(6000);
};
const sending = async () => {
  await ph.inv('settings_set', { key: 'syncPaused', value: true });
  for (let i = 0; i < 12; i++) await photo(40);
  await phoneIndex();
  await ph.inv('settings_set', { key: 'syncPaused', value: false });
  await until(async () => { const t = (await pc.inv('sync_transfer')).devices?.[dev]?.tx; return t?.state === 'running' && t.open; }, 20000, 'Übertragung läuft');
};
const gone = (r, what) => check(/nicht verbunden.*Unforget am Handy öffnen/.test(r.text) && r.ms > 0 && r.ms < 10000, what, show(r));
await sending();
sPh.p.kill();
gone(await press(pc), 'Abbruch in der Übertragung, dann gedrückt');
await again();
await sending();
{ const p = press(pc); await sleep(400); sPh.p.kill(); gone(await p, 'gedrückt, dann Abbruch in der Übertragung'); }
await pc.shot('pc-abbruch', 1280, 800);
{ // die Seitenleiste lädt höchstens alle 0,7 s neu
  const t0 = Date.now(); let on;
  do { await sleep(100); on = /Übertragung läuft/.test(await pc.page(`return document.body.innerText`)); } while (on && Date.now() - t0 < 2000);
  check(!on, 'danach steht nirgends mehr „Übertragung läuft“', `${Date.now() - t0} ms`);
  await pc.shot('pc-abbruch-danach', 1280, 800);
}
await again();
r = await press(pc);
check(/^\d+ neue Fotos$/.test(r.text.trim()) && r.n >= nr, 'nach dem Abbruch geht es weiter', `${show(r)}, ${r.n} von ${nr} in der Zeitleiste`);
{ const p = press(pc); await sleep(150); sPh.p.kill(); gone(await p, 'gedrückt, Handy gleich darauf weg'); }
await again();

// sehr langsames WLAN (ein Stück dauert viel länger als 10 s): kein „nicht verbunden“
await photo(6); await ph.inv('settings_set', { key: 'syncPaused', value: true }); await phoneIndex();
wlan.rate = 200 * 1024;
await ph.inv('settings_set', { key: 'syncPaused', value: false });
r = await press(pc);
check(/^1 neues Foto$/.test(r.text.trim()) && r.ms > 15000 && r.n >= nr, 'sehr langsames WLAN', show(r));
wlan.rate = 0;
// WLAN bricht mitten in der Übertragung weg, beide Seiten merken nichts davon
await sending();
{ const p = press(pc); await sleep(300); wlan.tot = true; gone(await p, 'WLAN bricht in der Übertragung weg'); }
sPh.p.kill();
wlan.all.forEach(s => s.destroy());
wlan.tot = false;
await again();
r = await press(pc);
check(/^\d+ neue Fotos$/.test(r.text.trim()) && r.n >= nr, 'danach geht es weiter', `${show(r)}, ${r.n} von ${nr} in der Zeitleiste`);

// Handy weg: auch gleich nach dem Schließen spätestens nach 10 s gesagt
sPh.p.kill();
r = await press(pc);
check(/nicht verbunden.*Unforget am Handy öffnen/.test(r.text) && r.ms < 10000, 'Handy eben geschlossen', show(r));
r = await press(pc);
check(/nicht verbunden/.test(r.text) && r.ms < 1000, 'Handy zu', show(r));
await pc.shot('pc-getrennt', 1280, 800);
await pc.page(`document.documentElement.classList.add('mobile');App.mobile=true;return 1`);
r = await press(pc);
await pc.shot('server-360', 360, 760, true, true);
// unter Last (ein Rechen-Prozess je Kern)
const load = os.cpus().map(() => spawn(process.execPath, ['-e', 'for(;;);'], { stdio: 'ignore' }));
procs.push(...load);
await sleep(1000);
r = await press(pc);
check(r.spin && r.ms < 3000, 'unter Last', show(r));
load.forEach(p => p.kill());
sPc.p.kill();
await sleep(300);
const res = l => pc.page(`return Fetch.result(${JSON.stringify(l)})`);
{
  const one = await res([{ name: 'A', state: 'offline', got: 1 }]), two = await res([{ name: 'A', state: 'offline', got: 0 }, { name: 'B', state: 'done', got: 2 }]);
  check(one[0] === '1 neues Foto · Handy nicht verbunden. Bitte Unforget am Handy öffnen.' && one[1] === 'warn', 'ein Teil kam noch an', one[0]);
  check(two[0] === '2 neue Fotos · Nicht verbunden: A. Bitte Unforget am Handy öffnen.', 'eines von zwei Handys weg', two[0]);
}
check(![...pc.errs, ...ph.errs].length, 'keine JS-Fehler', [...pc.errs, ...ph.errs].slice(0, 3).join(' | '));
console.log(fails ? `${fails} Fehler` : 'alles in Ordnung', '– Bilder in', OUT);
process.exit(fails ? 1 : 0);
