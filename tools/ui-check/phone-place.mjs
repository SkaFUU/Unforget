// 0.4: Handy als Speicherort am PC und „Platz schaffen“ – PC-Testinstanz (CDP 9224) gekoppelt mit dem Testhandy
// (CDP 9223, Unforget offen). Nur Testdaten (Pictures/UfTest am Testhandy).
//   node tools/ui-check/phone-place.mjs [--shots <Ordner>] [--free]   (--free: wirklich Platz schaffen, danach zurückholen)
import fs from 'node:fs';
import path from 'node:path';
const args = process.argv.slice(2);
const opt = (n, d) => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : d; };
const shots = opt('--shots');
let fails = 0;
const check = (ok, what, info = '') => { if (!ok) fails++; console.log(`${ok ? 'OK    ' : 'FEHLER'} ${what}${info ? ' – ' + info : ''}`); };
const sleep = ms => new Promise(r => setTimeout(r, ms));
async function conn(port) {
  const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
  const page = list.find(t => t.type === 'page' && !/devtools:|^https?:\/\/127\.0\.0\.1:8/.test(t.url));
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise(r => ws.onopen = r);
  let id = 0; const w = new Map(); const errors = [];
  ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && w.has(d.id)) { w.get(d.id)(d.result ?? d); w.delete(d.id); } if (d.method === 'Runtime.exceptionThrown') errors.push(d.params.exceptionDetails.exception?.description || d.params.exceptionDetails.text); };
  const call = (method, params) => new Promise(res => { const my = ++id; w.set(my, res); ws.send(JSON.stringify({ id: my, method, params })); });
  await call('Runtime.enable');
  const ev = async e => {
    const r = await call('Runtime.evaluate', { expression: `(async () => { const sleep = ms => new Promise(r => setTimeout(r, ms)); const $ = s => document.querySelector(s), $$ = s => [...document.querySelectorAll(s)]; ${e} })()`, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
    return r.result?.value;
  };
  const inv = (cmd, a = {}) => ev(`return await Api.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(a)})`);
  return { ev, inv, call, errors, close: () => ws.close() };
}
const shot = async (c, name) => {
  if (!shots) return;
  fs.mkdirSync(shots, { recursive: true });
  const s = await c.call('Page.captureScreenshot', { format: 'png' });
  fs.writeFileSync(path.join(shots, `${name}.png`), Buffer.from(s.data, 'base64'));
};
const J = JSON.stringify;
const pc = await conn(9224), ph = await conn(9223);
const ROOT = '/storage/emulated/0';

// Handy verbunden (Live-Kanal)?
let phones = [];
for (let i = 0; i < 30; i++) { phones = await pc.inv('phone_places'); if (phones.some(p => p.online)) break; await sleep(1000); }
const p0 = phones.find(p => p.online);
check(!!p0, 'Handy als Speicherort: verbunden', J(phones.map(p => `${p.name}:${p.online}`)));
if (!p0) process.exit(1);
const dev = p0.device;
const P = p => `@ph:${dev}:${p}`;

// Dateibefehle über die Kopplung
const t0 = Date.now();
const pics = await pc.inv('phone_fm', { device: dev, cmd: 'list', args: { path: ROOT + '/Pictures' } });
check(pics.some(e => e.name === 'UfTest' && e.dir), 'Ordner des Handys am PC lesen', `${pics.length} Einträge, ${Date.now() - t0} ms`);
// Oberfläche: Speicherort, Sicherungs-Symbol, Vorschaubilder
await pc.call('Emulation.setDeviceMetricsOverride', { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
await pc.ev(`App.show('files'); await FileMan.show(); FileMan.go(null); await sleep(1500); return 1`);
check(await pc.ev(`return $$('#fmBody .fm-place').some(b => b.textContent.includes(${J(p0.name)}))`), 'Handy in den Speicherorten');
await shot(pc, 'pc-1-speicherorte');
await pc.ev(`FileMan.go(${J(P(ROOT + '/Pictures'))}); for (let i = 0; i < 100 && FileMan.count().loading; i++) await sleep(100); await sleep(1500); return 1`);
const bk = await pc.ev(`return $$('#fmBody .fm-item').filter(x => x.querySelector('.fm-bk')).map(x => x.textContent.trim().slice(0, 30))`);
check(bk.some(t => t.includes('UfTest')), 'Sicherungs-Symbol am gesicherten Ordner (✓ laufend)', bk.join(', '));
await shot(pc, 'pc-2-handy-ordner');
await pc.ev(`FileMan.go(${J(P(ROOT + '/Pictures/UfTest'))}); for (let i = 0; i < 100 && FileMan.count().loading; i++) await sleep(100); await sleep(5000); return 1`);
const th = await pc.ev(`return $$('#fmBody img.fm-th').filter(i => i.complete && i.naturalWidth > 0).length`);
check(th > 3, 'Vorschaubilder vom Handy', `${th} Bilder`);
await pc.ev(`Util.pref.set('fmMode', 'grid'); FileMan.go(null); await sleep(50); FileMan.go(${J(P(ROOT + '/Pictures/UfTest'))}); await sleep(5000); return 1`);
await shot(pc, 'pc-3-handy-kacheln');
await pc.ev(`Util.pref.set('fmMode', 'list'); return 1`);
// anlegen, umbenennen, Papierkorb, zurückholen (am Handy)
const nd = await pc.inv('phone_fm', { device: dev, cmd: 'mkdir', args: { path: ROOT + '/Pictures', name: 'UfPruef' } });
const rn = await pc.inv('phone_fm', { device: dev, cmd: 'rename', args: { path: nd, name: 'UfPruef2' } });
const tr = await pc.inv('phone_fm', { device: dev, cmd: 'trash', args: { paths: [rn] } });
const after = await pc.inv('phone_fm', { device: dev, cmd: 'list', args: { path: ROOT + '/Pictures' } });
check(rn.endsWith('UfPruef2') && tr.done === 1 && !after.some(e => e.name === 'UfPruef2'), 'am Handy: anlegen, umbenennen, in den Papierkorb');
const rs = await pc.inv('phone_fm', { device: dev, cmd: 'trash_restore', args: { paths: tr.paths } });
const back = await pc.inv('phone_fm', { device: dev, cmd: 'list', args: { path: ROOT + '/Pictures' } });
check(rs.done === 1 && back.some(e => e.name === 'UfPruef2'), 'zurückgeholt');
const tr2 = await pc.inv('phone_fm', { device: dev, cmd: 'trash', args: { paths: [rn] } });
await pc.inv('phone_fm', { device: dev, cmd: 'trash_purge', args: { paths: tr2.paths } });

// Platz schaffen: Plan vom PC und am Handy gleich
const opts = { before: Date.now() + 86400000, kinds: ['photos', 'videos', 'whatsapp', 'screenshots'], keepFav: true };
const planPc = await pc.inv('phone_space', { device: dev, free: false, opts });
const planPh = await ph.inv('space_plan', { opts });
check(planPc.files > 0 && planPc.files === planPh.files && planPc.bytes === planPh.bytes, 'Platz schaffen: Vorschau am PC und am Handy gleich', `${planPc.files} Dateien, ${(planPc.bytes / 1e6).toFixed(1)} MB frei; ${planPc.kept_files} bleiben`);
check(planPc.kept_files > 0, 'nicht am PC Gesichertes bleibt am Handy', `${planPc.kept_files}`);
const old = await ph.inv('space_plan', { opts: { ...opts, before: Date.UTC(2000, 0, 1) } });
check(old.files === 0, '„älter als“ wirkt (vor 2000: nichts)');
// Dialog am Handy (Bild)
await ph.ev(`App.show('files'); await FileMan.show(); FileMan.go(null); await sleep(1200); Space.open({}); await sleep(4000); return 1`);
check(await ph.ev(`return /${'Wird frei|Will be freed'}/.test($('.sp-preview')?.textContent || '')`), 'Dialog am Handy mit Live-Vorschau');
await shot(ph, 'handy-1-platz-schaffen');
await ph.ev(`$$('.ask-back').forEach(b => b.remove()); return 1`);
await shot(ph, 'handy-2-speicherorte');

if (args.includes('--free')) {
  const before = (await ph.inv('timeline', {})).ids.length;
  const fr = await pc.inv('phone_space', { device: dev, free: true, opts: { ...opts, kinds: ['photos'] } });
  check(fr.files > 0 && !fr.failed.length, 'Platz geschaffen (in den Papierkorb am Handy)', `${fr.files} Dateien, ${(fr.bytes / 1e6).toFixed(1)} MB`);
  const listed = await pc.inv('phone_fm', { device: dev, cmd: 'list', args: { path: ROOT + '/Pictures/UfTest' } });
  await ph.inv('index_start').catch(() => {});
  await sleep(8000);
  const now = (await ph.inv('timeline', {})).ids.length;
  check(now === before, 'Galerie am Handy zeigt Entferntes weiter', `${before} → ${now}, Ordner hat noch ${listed.filter(e => !e.dir).length} Dateien`);
  // Original eines entfernten Fotos: kommt vom PC
  const hit = await ph.inv('search', { q: { text: 'UfTest', persons: [], fav: false, byScore: false }, scope: null });
  const ok = await ph.ev(`const i = new Image(); i.src = Api.view(${hit.ids?.[0] ?? 0}); try { await i.decode(); return i.naturalWidth; } catch (e) { return 0; }`);
  check(ok > 0, 'Bildansicht eines entfernten Fotos (Original vom PC)', `${ok} px breit`);
  // aufräumen: zurückholen
  const rs2 = await ph.inv('fm_trash_restore', { paths: fr.trash });
  check(rs2.done === fr.files, 'aus dem Papierkorb zurückgeholt (Testdaten bleiben)', `${rs2.done}`);
}
const errs = [...pc.errors, ...ph.errors];
check(!errs.length, 'keine JS-Fehler', errs.slice(0, 3).join(' / '));
await pc.call('Emulation.clearDeviceMetricsOverride');
console.log(`== ${fails ? fails + ' FEHLER' : 'alles OK'}`);
pc.close(); ph.close();
process.exit(fails ? 1 : 0);
