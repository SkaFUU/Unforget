// 0.4 Schlusstest „Dateien“: PC wie der Explorer, Handy wie Google Files (PC-Testinstanz CDP 9224, Handy wird
// nachgestellt, oder Testhandy 9223 mit --phone). Nur Testdaten: --lib <Ordner> mit Viele/ (5000 Dateien),
// Ebene1/…/Ebene4, Fotos/, Download/ (scratch mkfm.js).
//   node tools/ui-check/files-ui.mjs --lib <Ordner> [--port 9224] [--phone] [--shots <Ordner>] [--theme light|dark]
import fs from 'node:fs';
import path from 'node:path';
const args = process.argv.slice(2);
const opt = (n, d) => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : d; };
const lib = opt('--lib'), port = opt('--port', '9224'), shots = opt('--shots'), theme = opt('--theme', 'light');
const onPhone = args.includes('--phone');
const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = list.find(t => t.type === 'page' && !/devtools:|^https?:\/\/127\.0\.0\.1:8/.test(t.url));
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise(r => ws.onopen = r);
let id = 0; const w = new Map(); const errors = [];
ws.onmessage = m => {
  const d = JSON.parse(m.data);
  if (d.id && w.has(d.id)) { w.get(d.id)(d.result ?? d); w.delete(d.id); return; }
  if (d.method === 'Runtime.exceptionThrown') errors.push(d.params.exceptionDetails.exception?.description || d.params.exceptionDetails.text);
  if (d.method === 'Runtime.consoleAPICalled' && d.params.type === 'error') errors.push(d.params.args.map(a => a.value ?? a.description).join(' '));
};
const call = (method, params) => new Promise(res => { const my = ++id; w.set(my, res); ws.send(JSON.stringify({ id: my, method, params })); });
const ev = async e => {
  const r = await call('Runtime.evaluate', { expression: `(async () => { const sleep = ms => new Promise(r => setTimeout(r, ms)); const $ = s => document.querySelector(s), $$ = s => [...document.querySelectorAll(s)]; ${e} })()`, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
  return r.result?.value;
};
await call('Runtime.enable');
let fails = 0;
const check = (ok, what, info = '') => { if (!ok) fails++; console.log(`${ok ? 'OK    ' : 'FEHLER'} ${what}${info ? ' – ' + info : ''}`); };
const sleep = ms => new Promise(r => setTimeout(r, ms));
const shot = async name => {
  if (!shots) return;
  fs.mkdirSync(shots, { recursive: true });
  const s = await call('Page.captureScreenshot', { format: 'png' });
  fs.writeFileSync(path.join(shots, `files-${phoneMode ? 'handy' : 'pc'}-${theme}-${name}.png`), Buffer.from(s.data, 'base64'));
};
const J = JSON.stringify;
await ev(`Theme.set('${theme}'); return 1`);
let phoneMode = false;

// Bibliothek: der Testordner (nur in einer Testinstanz – am Handy liegt er schon im Speicher)
if (!onPhone) await ev(`const l = await Api.invoke('library_list'); if (!JSON.stringify(l).includes(${J(path.basename(lib))})) await Api.invoke('library_add', { path: ${J(lib)} }); return 1`);
const sep = lib.includes('\\') ? '\\' : '/';
const P = (...a) => [lib, ...a].join(sep);

async function waitLoaded(ms = 15000) {
  const t0 = Date.now();
  while (Date.now() - t0 < ms) { const c = await ev(`return FileMan.count()`); if (!c.loading) return c; await sleep(50); }
  return ev(`return FileMan.count()`);
}

async function pcTests() {
  // feste Fenstergröße wie ein PC-Bildschirm (die Testinstanz läuft verdeckt und klein)
  await call('Emulation.setDeviceMetricsOverride', { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
  await ev(`App.show('files'); await sleep(1200); FileMan.go(null); await sleep(800); return 1`);
  // Speicherorte mit Balken (Aufteilung wird im Hintergrund berechnet)
  let bars = 0;
  for (let i = 0; i < 30 && !bars; i++) { await sleep(500); bars = await ev(`return $$('#fmBody .ubar-leg span').length`); }
  check(bars > 0, 'Speicherort mit Speicherbalken und Legende', `${bars} Anteile`);
  check(await ev(`return !!$('#fmTree .tr-row') && getComputedStyle($('#fmTree')).display !== 'none'`), 'Ordnerbaum links');
  await shot('1-speicherorte');
  // tief hinein: Ebene1 → … → Ebene4 (Fund: „verschwindet nach zwei Ebenen“)
  await ev(`FileMan.go(${J(lib)}); return 1`); await waitLoaded();
  for (const e of ['Ebene1', 'Ebene2', 'Ebene3', 'Ebene4']) {
    await ev(`const it = $$('#fmBody .fm-item').find(x => x.dataset.path.endsWith(${J(e)})); it.dispatchEvent(new MouseEvent('dblclick', { bubbles: true })); return 1`);
    await waitLoaded(); await sleep(300);
  }
  const deep = await ev(`return { cur: FileMan.current(), crumbs: $$('#fmPath .crumb').map(c => c.textContent), tree: $('#fmTree .tr-row.on')?.textContent, items: $$('#fmBody .fm-item').length }`);
  check(deep.cur === P('Ebene1', 'Ebene2', 'Ebene3', 'Ebene4') && deep.crumbs.length >= 6 && deep.items === 1, 'vier Ebenen tief: Ansicht bleibt, Pfadleiste vollständig', deep.crumbs.join(' › '));
  check(deep.tree?.includes('Ebene4'), 'Baum zeigt den aktuellen Ordner', deep.tree);
  await shot('2-tief-baum');
  // Zurück / Vor / Hoch: Knöpfe, Alt+Pfeile, Maustasten
  await ev(`$('#fmBack').click(); return 1`); await waitLoaded();
  check(await ev(`return FileMan.current()`) === P('Ebene1', 'Ebene2', 'Ebene3'), 'Zurück-Knopf');
  await ev(`document.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', altKey: true, bubbles: true })); return 1`); await waitLoaded();
  check(await ev(`return FileMan.current()`) === P('Ebene1', 'Ebene2', 'Ebene3', 'Ebene4'), 'Alt+→ vor');
  await ev(`$('#v-files').dispatchEvent(new MouseEvent('mouseup', { button: 3, bubbles: true })); return 1`); await waitLoaded();
  check(await ev(`return FileMan.current()`) === P('Ebene1', 'Ebene2', 'Ebene3'), 'Maustaste Zurück');
  await ev(`$('#v-files').dispatchEvent(new MouseEvent('mouseup', { button: 4, bubbles: true })); return 1`); await waitLoaded();
  check(await ev(`return FileMan.current()`) === P('Ebene1', 'Ebene2', 'Ebene3', 'Ebene4'), 'Maustaste Vor');
  await ev(`document.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', altKey: true, bubbles: true })); return 1`); await waitLoaded();
  check(await ev(`return FileMan.current()`) === P('Ebene1', 'Ebene2', 'Ebene3'), 'Alt+↑ hoch');
  // großer Ordner: sofort offen, füllt sich, nur Sichtbares im DOM; schnelles Weiterklicken bricht ab
  const t = await ev(`const t0 = performance.now(); FileMan.go(${J(P('Viele'))});
    let first = 0; for (let i = 0; i < 400; i++) { if ($$('#fmBody .fm-item').length) { first = performance.now() - t0; break; } await sleep(10); }
    let all = 0; for (let i = 0; i < 1500; i++) { if (!FileMan.count().loading) { all = performance.now() - t0; break; } await sleep(10); }
    return { first: Math.round(first), all: Math.round(all), dom: $$('#fmBody .fm-item').length, n: FileMan.count().items, load: $('#fmLoad').hidden }`);
  check(t.first > 0 && t.first < 800, '5000 Dateien: erste Einträge sofort', `${t.first} ms`);
  check(t.n === 5000 && t.all < 5000, 'alle 5000 geladen', `${t.all} ms`);
  check(t.dom < 200, 'nur Sichtbares gezeichnet (virtualisiert)', `${t.dom} Zeilen im DOM`);
  await shot('3-viele-liste');
  await ev(`$('#fmBody').scrollTop = 80000; await sleep(300); return 1`);
  const far = await ev(`return $$('#fmBody .fm-item .fm-name').map(x => x.textContent).filter(n => n.startsWith('datei-')).slice(0, 1)[0]`);
  check(far && far > 'datei-2000', 'weit gescrollt: Zeilen weiter unten sichtbar', far);
  // Sortieren nach Größe (Spaltenkopf)
  await ev(`$$('#fmCols .fm-col')[3].click(); await sleep(300); return 1`);
  const sizes = await ev(`$('#fmBody').scrollTop = 0; await sleep(200); return $$('#fmBody .fm-item .fm-size').slice(0, 5).map(x => x.textContent)`);
  check(await ev(`return Util.pref.get('fmSort').key`) === 'size', 'Spalte Größe sortiert', sizes.join(', '));
  await ev(`$$('#fmCols .fm-col')[0].click(); await sleep(100); if (Util.pref.get('fmSort').dir < 0) { $$('#fmCols .fm-col')[0].click(); } return 1`);
  // schnell weiterklicken während des Ladens: kein Durcheinander
  await ev(`FileMan.go(${J(P('Viele'))}); await sleep(5); FileMan.go(${J(P('Fotos'))}); return 1`); await waitLoaded();
  const ft = await ev(`await sleep(800); return { cur: FileMan.current(), n: FileMan.count().items, imgs: $$('#fmBody img.fm-th').filter(i => i.complete && i.naturalWidth > 0).length }`);
  check(ft.cur === P('Fotos') && ft.n === 24, 'schnelles Weiterklicken: richtiger Ordner, richtiger Inhalt', `${ft.n} Einträge`);
  check(ft.imgs > 0, 'Vorschaubilder auch ohne Einlesen', `${ft.imgs} Bilder`);
  await ev(`Util.pref.set('fmMode', 'grid'); FileMan.go(${J(P('Viele'))}); await sleep(50); FileMan.go(${J(P('Fotos'))}); return 1`); await waitLoaded(); await sleep(1200);
  check(await ev(`return $('#fmBody .fm-vbox')?.classList.contains('m-grid') && $$('#fmBody img.fm-th').length > 4`), 'Kachelansicht mit Vorschaubildern');
  await shot('4-kacheln');
  await ev(`Util.pref.set('fmMode', 'list'); FileMan.go(${J(lib)}); return 1`); await waitLoaded();
  await shot('5-liste-spalten');
  await call('Emulation.clearDeviceMetricsOverride');
}

async function phoneTests() {
  phoneMode = true;
  const emulate = !onPhone && !(await ev(`return App.mobile`));
  if (emulate) {
    await call('Emulation.setDeviceMetricsOverride', { width: 412, height: 915, deviceScaleFactor: 2.625, mobile: true });
    await ev(`App.mobile = true; document.documentElement.classList.add('mobile', 'phone-app'); $('#v-files').classList.add('fm-phone'); return 1`);
  }
  await ev(`App.show('files'); FileMan.go(null); await sleep(1500); return 1`);
  const home = await ev(`return { tree: getComputedStyle($('#fmTree')).display, rows: $$('#fmBody .fm-place').length, bars: $$('#fmBody .ubar').length, cats: $$('#fmBody .fm-cat').length }`);
  check(home.tree === 'none' && home.rows > 0, 'Handy: Speicherorte als Liste, kein Baum', J(home));
  await shot('1-speicherorte');
  const start = onPhone ? '/storage/emulated/0' : lib;
  await ev(`FileMan.go(${J(start)}); return 1`); await waitLoaded();
  const head = await ev(`const b = $('#v-files .fm-head').getBoundingClientRect(); const over = $$('#v-files .fm-head > *').filter(x => x.offsetParent && x.getBoundingClientRect().right > b.right + 1).length;
    return { h: Math.round(b.height), over, fab: !$('#fmFab').hidden, newBtn: !$('#fmNew').hidden || false, rowH: Math.round($('#fmBody .fm-item')?.getBoundingClientRect().height || 0) }`);
  check(head.h <= 72 && head.over === 0, 'Kopfzeile schlank, nichts ragt hinaus', J(head));
  check(head.fab, 'runder Knopf „Neuer Ordner“ unten rechts');
  check(head.rowH >= 56, 'Listenzeile mit Name und darunter Größe/Datum', head.rowH + ' px');
  // Zurück-Geste: Ordner für Ordner, erst ganz oben raus
  const deep = onPhone ? null : P('Ebene1', 'Ebene2', 'Ebene3');
  if (deep) {
    // wie ein Nutzer Ordner für Ordner hinein (seit 09daaf9 geht Zurück dorthin, woher man kam)
    for (const p of [null, lib, P('Ebene1'), P('Ebene1', 'Ebene2'), deep]) { await ev(`FileMan.go(${J(p)}); return 1`); await waitLoaded(); }
    const steps = [];
    for (let i = 0; i < 6; i++) { const r = await ev(`return FileMan.backStep()`); await waitLoaded(); steps.push(r ? (await ev(`return FileMan.current()`) || 'Speicherorte') : 'raus'); if (!r) break; }
    check(steps.join('|') === [P('Ebene1', 'Ebene2'), P('Ebene1'), lib, 'Speicherorte', 'raus'].join('|'), 'Zurück-Geste geht Ordner für Ordner, ganz oben raus', steps.map(s => s.split(/[\\/]/).pop()).join(' → '));
  }
  // Fotos-Ordner als Liste und Raster
  const fotos = onPhone ? '/storage/emulated/0/Pictures/UfTest' : P('Fotos');
  await ev(`Util.pref.set('fmMode', 'list'); FileMan.go(${J(fotos)}); return 1`); await waitLoaded(); await sleep(1500);
  check(await ev(`return $$('#fmBody img.fm-th').filter(i => i.complete && i.naturalWidth > 0).length`) > 3, 'Handy: Liste mit Vorschaubildern');
  await shot('2-liste');
  await ev(`Util.pref.set('fmMode', 'grid'); FileMan.go(null); await sleep(100); FileMan.go(${J(fotos)}); return 1`); await waitLoaded(); await sleep(1500);
  await shot('3-raster');
  // Auswahl: langes Drücken → Auswahlleiste statt Kopfzeile
  await ev(`$$('#fmBody .fm-item')[1].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true })); await sleep(300); return 1`);
  const selb = await ev(`return { bar: !$('#fmSelBar').hidden, text: $('#fmSelBar').textContent, fab: $('#fmFab').hidden }`);
  check(selb.bar && /1/.test(selb.text) && selb.fab, 'langes Drücken: Auswahlleiste (✕, Anzahl, Aktionen)', selb.text);
  await shot('4-auswahl');
  check(await ev(`return FileMan.backStep()`) && await ev(`return $('#fmSelBar').hidden`), 'Zurück hebt zuerst die Auswahl auf');
  await ev(`Util.pref.set('fmMode', 'list'); return 1`);
  if (emulate) {
    await ev(`App.mobile = false; document.documentElement.classList.remove('mobile', 'phone-app'); $('#v-files').classList.remove('fm-phone'); return 1`);
    await call('Emulation.clearDeviceMetricsOverride');
  }
}

if (!onPhone) await pcTests();
if (!args.includes('--pc-only')) await phoneTests();
check(!errors.length, 'keine JS-Fehler', errors.slice(0, 3).join(' / '));
console.log(`== ${fails ? fails + ' FEHLER' : 'alles OK'}`);
ws.close();
process.exit(fails ? 1 : 0);
