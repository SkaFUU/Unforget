// Dokumente wirklich gezeichnet? Steuert eine laufende Testinstanz über CDP (nur Testdaten!) und prüft:
// Kacheln und Liste (Anzahl Elemente = Liste aus dem Kern, sichtbar, Vorschaubilder geladen), jede Art (Chip-Zahl =
// gezeichnete Elemente), Suche, Vorschau rechts bzw. Handy-Ansicht, große Ansicht – und dass dabei kein JS-Fehler fällt.
//   node tools/ui-check/docs.mjs [--port 9224] [--mobile] [--search <Wort>] [--shots <ordner> --tag <name>]
// Ports: PC-Testinstanz 9224 (WEBVIEW2 --remote-debugging-port), Handy 9223 (adb forward … webview_devtools_remote_<pid>),
// Browser am Server: Edge/Chrome mit --remote-debugging-port.
// Alte Datenbanken: Datenordner mit einer älteren Version anlegen (Dokumente einlesen lassen), dann die neue darauf starten.
import fs from 'node:fs';
import path from 'node:path';

const args = process.argv.slice(2);
const opt = (n, d) => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : d; };
const port = opt('--port', '9224');
const mobile = args.includes('--mobile');
const word = opt('--search', 'Musterwerk');
const shots = opt('--shots');
const tag = opt('--tag', mobile ? 'mobil' : 'pc');

const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = list.find(t => t.type === 'page' && !/devtools:/.test(t.url)) || list[0];
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise(r => ws.onopen = r);
let id = 0;
const errors = [];
const waiting = new Map();
ws.onmessage = m => {
  const d = JSON.parse(m.data);
  if (d.id && waiting.has(d.id)) { waiting.get(d.id)(d.result ?? d); waiting.delete(d.id); return; }
  if (d.method === 'Runtime.exceptionThrown') {
    const x = d.params.exceptionDetails, e = x.exception;
    errors.push([x.text, e?.description ?? (e?.value !== undefined ? JSON.stringify(e.value) : e?.preview?.description), x.url ? `${x.url}:${x.lineNumber + 1}` : ''].filter(Boolean).join(' '));
  }
  if (d.method === 'Runtime.consoleAPICalled' && d.params.type === 'error') errors.push('console.error ' + d.params.args.map(a => a.value ?? a.description).join(' '));
};
const call = (method, params) => new Promise(res => { const my = ++id; waiting.set(my, res); ws.send(JSON.stringify({ id: my, method, params })); });
const ev = async e => {
  const r = await call('Runtime.evaluate', { expression: `(async () => { const sleep = ms => new Promise(r => setTimeout(r, ms)); const $$ = s => [...document.querySelectorAll(s)]; ${e} })()`, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
  return r.result?.value;
};
await call('Runtime.enable');

let fails = 0;
const check = (ok, what, info = '') => { if (!ok) fails++; console.log(`${ok ? 'OK    ' : 'FEHLER'} ${what}${info ? ' – ' + info : ''}`); };
const shot = async name => {
  if (!shots) return;
  fs.mkdirSync(shots, { recursive: true });
  const s = await call('Page.captureScreenshot', { format: 'png' });
  fs.writeFileSync(path.join(shots, `docs-${tag}-${name}.png`), Buffer.from(s.data, 'base64'));
};

// Ausgangslage: Dokumente, keine Suche, kein Filter
const theme = opt('--theme');
if (theme) await ev(`Theme.set('${theme}'); return 1`);
// --mobile am PC: Handy-Darstellung nachstellen (Größe wie ein Handy); am echten Handy ist App.mobile schon gesetzt
const emulate = mobile && !(await ev(`return App.mobile`));
if (emulate) {
  await call('Emulation.setDeviceMetricsOverride', { width: 412, height: 915, deviceScaleFactor: 2.625, mobile: true });
  await ev(`App.mobile = true; document.documentElement.classList.add('mobile'); return 1`);
}
await ev(`try { Docs.closeViewer(); } catch {} App.show('docs'); await sleep(400);
  const i = document.getElementById('docSearch'); if (i.value) { i.value = ''; i.dispatchEvent(new Event('input')); }
  const all = $$('#docTypes .chip')[0]; if (all && !all.classList.contains('on')) all.click();
  await sleep(1500); return 1`);
const core = await ev(`const l = await Api.invoke('docs_list', { text: '', dtype: null }); const c = await Api.invoke('docs_counts'); return { n: l.length, docs: c?.docs ?? 0, types: c?.types ?? [] }`);
check(core.n > 0, 'Testdaten haben Dokumente', `${core.n} in der Liste, ${core.docs} gezählt`);

// gezeichnete Elemente zählen (sichtbar, mit Höhe) und Vorschaubilder nach dem Nachladen
const drawn = mode => ev(`
  const sel = '${mode}' === 'grid' ? '#docList .doc-tile' : '#docList .doc-row';
  const el = $$(sel);
  const vis = el.filter(e => { const r = e.getBoundingClientRect(); return r.width > 20 && r.height > 20; }).length;
  await sleep(1200);
  const imgs = $$(sel + ' img'); const loaded = imgs.filter(i => i.complete && i.naturalWidth > 0).length;
  return { n: el.length, vis, imgs: imgs.length, loaded, count: document.getElementById('docCount').textContent, cls: document.getElementById('docList').className }`);

for (const mode of ['grid', 'list']) {
  await ev(`const b = document.querySelector('#docMode button[data-m="${mode}"]'); if (b) b.click(); else Util.pref.set('docMode', '${mode}'); await sleep(800); return 1`);
  const d = await drawn(mode);
  const want = Math.min(core.n, 300);
  check(d.n === want && d.vis > 0, `${mode === 'grid' ? 'Kacheln' : 'Liste'} gezeichnet`, `${d.n} von ${want} Elementen, ${d.vis} sichtbar, Kopf „${d.count}“`);
  check(d.imgs === 0 || d.loaded > 0, `${mode === 'grid' ? 'Kacheln' : 'Liste'}: Vorschaubilder geladen`, `${d.loaded}/${d.imgs}`);
  await shot(mode);

  // jede Art: Chip-Zahl = gezeichnete Elemente
  const chips = await ev(`return $$('#docTypes .chip').map((c, i) => ({ i, label: c.firstChild?.textContent?.trim(), n: +(c.querySelector('.n')?.textContent || '0').replace(/\\D/g, ''), rule: c.classList.contains('rule') }))`);
  for (const c of chips.slice(1).filter(c => !c.rule)) {
    const r = await ev(`$$('#docTypes .chip')[${c.i}].click(); await sleep(900);
      return $$('${mode === 'grid' ? '#docList .doc-tile' : '#docList .doc-row'}').length`);
    check(r === Math.min(c.n, 300), `${mode}: Art „${c.label}“`, `${r} gezeichnet, Chip sagt ${c.n}`);
  }
  await ev(`$$('#docTypes .chip')[0]?.click(); await sleep(900); return 1`);
}

// Suche
const s = await ev(`const i = document.getElementById('docSearch'); i.value = ${JSON.stringify(word)}; i.dispatchEvent(new Event('input')); await sleep(1500);
  return { n: $$('#docList .doc-row, #docList .doc-tile').length, count: document.getElementById('docCount').textContent }`);
check(s.n > 0, `Suche „${word}“`, `${s.n} gezeichnet, Kopf „${s.count}“`);
await shot('suche');

// Vorschau (PC rechts, Handy eigene Ansicht) und große Ansicht
const v = await ev(`const r = $$('#docList .doc-row, #docList .doc-tile')[0]; if (!r) return { none: true };
  r.click(); await sleep(2000);
  const pane = document.getElementById('docPane');
  const paneOk = !pane.hidden && pane.querySelector('img, .doc-text, .doc-preview') != null;
  const dv = document.getElementById('docView');
  const mobOk = Docs.viewerOpen() && dv.getBoundingClientRect().height > 50 && dv.querySelector('.dv-page, .dv-nopreview, .dv-office iframe') != null;
  return { paneOk, mobOk, mobile: App.mobile }`);
check(!v.none && (v.mobile ? v.mobOk : v.paneOk), mobile ? 'Dokument öffnen (Handy)' : 'Vorschau rechts', JSON.stringify(v));
await shot('vorschau');
const big = await ev(`const r = $$('#docList .doc-row, #docList .doc-tile')[0];
  if (!Docs.viewerOpen()) r?.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
  // Office-Dokumente (ab 1.4) stehen im Rahmen .dv-office statt in Seitenbildern
  const office = () => $$('#docView .dv-office iframe').filter(f => f.getBoundingClientRect().height > 50).length;
  await sleep(2000); for (let k = 0; k < 40 && !office() && !$$('#docView .dv-page').length; k++) await sleep(250);
  const open = Docs.viewerOpen();
  const pages = $$('#docView .dv-page').length, img = $$('#docView .dv-page img').filter(i => i.complete && i.naturalWidth > 0).length;
  return { open, pages, img, office: office() }`);
check(big.open && (big.pages > 0 || big.office > 0), 'Große Ansicht', `${big.pages} Seiten, ${big.img} Bilder geladen, ${big.office} Office-Rahmen`);
await shot('gross');
await ev(`Docs.closeViewer(); const i = document.getElementById('docSearch'); i.value = ''; i.dispatchEvent(new Event('input')); await sleep(800); return 1`);

check(errors.length === 0, 'keine JS-Fehler', errors.slice(0, 5).join(' | '));
if (emulate) {
  await ev(`App.mobile = false; document.documentElement.classList.remove('mobile'); return 1`);
  await call('Emulation.clearDeviceMetricsOverride');
}
ws.close();
process.exit(fails ? 1 : 0);
