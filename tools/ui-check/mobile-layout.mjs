// 0.4 Feinschliff Handy: jede Seite der Handy-Oberfläche in 360 und 412 dp, Schrift 100 % und 130 % (nachgestellt
// über die schmalere Breite: 360/1,3 und 412/1,3), hell und dunkel. Prüft je Seite:
//   - Wortsäulen (Text mit 3+ Wörtern in einer Spalte unter 70 px Breite)
//   - nichts läuft rechts aus dem Bild (ausser in waagrecht scrollbaren Leisten wie Chips und Pfadleiste)
//   - Knöpfe in Kopfzeilen überlappen nicht
//   - gezeichnete Elemente und JS-Fehler
// PC-Testinstanz (CDP 9224) mit Testdaten (Store-Fotos, Testdokumente). Nur Testdaten.
//   node tools/ui-check/mobile-layout.mjs [--shots <Ordner>] [--only <seite,…>] [--widths 360,412]
import fs from 'node:fs';
import path from 'node:path';
const args = process.argv.slice(2);
const opt = (n, d) => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : d; };
const shots = opt('--shots'), only = opt('--only')?.split(','), port = opt('--port', '9224');
const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = list.find(t => t.type === 'page' && !/devtools:|^https?:\/\/127\.0\.0\.1:8/.test(t.url));
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise(r => ws.onopen = r);
let id = 0; const w = new Map(); let errors = [];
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
const sleep = ms => new Promise(r => setTimeout(r, ms));

// Prüfungen im Browser
const CHECK = `
  const vw = innerWidth, out = { cols: [], over: [], overlap: [], n: 0 };
  const visible = el => { const r = el.getBoundingClientRect(); if (!r.width || !r.height) return false; const s = getComputedStyle(el); return s.visibility !== 'hidden' && s.display !== 'none' && +s.opacity !== 0; };
  const inScroller = el => { for (let p = el.parentElement; p; p = p.parentElement) { const s = getComputedStyle(p); if (/(auto|scroll)/.test(s.overflowX) && p.scrollWidth > p.clientWidth + 1) return true; if (s.overflowX === 'hidden' && p !== document.body && p !== document.documentElement && p.clientWidth < vw) return true; } return false; };
  const label = el => (el.id ? '#' + el.id : '') + '.' + [...el.classList].slice(0, 2).join('.') + ' „' + (el.textContent || '').trim().slice(0, 40) + '“';
  const root = document.querySelector('.view:not([hidden])');
  const scope = [root, ...$$('.ask-back, .ctxmenu, #moreSheet:not([hidden]), #nav')].filter(Boolean);
  for (const s of scope) for (const el of [s, ...s.querySelectorAll('*')]) {
    if (!visible(el)) continue;
    out.n++;
    const r = el.getBoundingClientRect();
    // Wortsäule: eigener Text mit 3+ Wörtern, schmal und mehrzeilig
    const own = [...el.childNodes].filter(n => n.nodeType === 3).map(n => n.textContent).join(' ').trim();
    if (own.split(/\\s+/).length >= 3 && r.width < 70) {
      const lh = parseFloat(getComputedStyle(el).lineHeight) || 18;
      if (r.height > 2.5 * lh) out.cols.push(label(el) + ' ' + Math.round(r.width) + 'px');
    }
    // rechts raus
    if (r.right > vw + 1 && r.left < vw && !inScroller(el) && !el.closest('.leaflet-container')) out.over.push(label(el) + ' bis ' + Math.round(r.right));
  }
  if (document.documentElement.scrollWidth > vw + 1) out.over.push('Seite ' + document.documentElement.scrollWidth + 'px breit');
  // Kopfzeilen: Knöpfe/Felder überlappen nicht
  for (const hd of $$('.view:not([hidden]) .vbar, .view:not([hidden]) .phead, .ask-back .ask-btns')) {
    const kids = [...hd.querySelectorAll(':scope > *')].filter(visible).map(k => [k, k.getBoundingClientRect()]);
    for (let i = 0; i < kids.length; i++) for (let j = i + 1; j < kids.length; j++) {
      const [a, ra] = kids[i], [b, rb] = kids[j];
      if (a.contains(b) || b.contains(a)) continue;
      const ox = Math.min(ra.right, rb.right) - Math.max(ra.left, rb.left), oy = Math.min(ra.bottom, rb.bottom) - Math.max(ra.top, rb.top);
      if (ox > 2 && oy > 2) out.overlap.push(label(a) + ' ↔ ' + label(b));
    }
  }
  return out;`;

// Seiten: Name -> Vorbereitung im Browser
const PAGES = {
  fotos: `App.show('photos'); await sleep(1500);`,
  alben: `Albums.back?.(); App.show('albums'); await sleep(1500);`,
  album: `App.show('albums'); await sleep(800); $$('#albBox .alb-card')[0]?.click(); await sleep(2000);`,
  'album-auswahl': `App.show('albums'); await sleep(500); if (!$('#v-albums').classList.contains('alb-open')) { $$('#albBox .alb-card')[0]?.click(); await sleep(1500); } const t = $$('#albBox .tile')[0]; t?.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true })); await sleep(600);`,
  'dateien-start': `Albums.back?.(); Albums.back?.(); App.show('files'); FileMan.go(null); await sleep(1800);`,
  'dateien-start-unten': `App.show('files'); FileMan.go(null); await sleep(1200); $('#fmBody').scrollTop = 99999; await sleep(500);`,
  'dateien-ordner': `App.show('files'); const pl = (await Api.invoke('fm_places'))[0]; FileMan.go(pl.path); await sleep(1800);`,
  'dateien-auswahl-menue': `App.show('files'); const pl = (await Api.invoke('fm_places'))[0]; FileMan.go(pl.path); await sleep(1500); $$('#fmBody .fm-item').filter(x => !x.classList.contains('dir'))[0]?.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true })); await sleep(400); $('#fmSelBar button:last-child')?.click(); await sleep(500);`,
  // 0.4: Foto aus „Dateien“ im Betrachter (erstes Foto des ersten Orts, sonst eine Ebene tiefer), dazu sein ⋯
  'dateien-betrachter': `Util.closeMenu(); FileMan.backStep(); App.show('files'); const pl = (await Api.invoke('fm_places'))[0]; FileMan.go(pl.path); await sleep(1500);
    const foto = () => $$('#fmBody .fm-item:not(.dir)').find(x => /\\.(jpe?g|png|webp)$/i.test(x.dataset.path));
    if (!foto()) { const ds = $$('#fmBody .fm-item.dir'); const d = ds.find(x => /foto|bild|photo|pictures/i.test(x.dataset.path)) || ds[0]; if (d) { FileMan.go(d.dataset.path); await sleep(1500); } }
    foto()?.click(); await sleep(1500);`,
  'dateien-betrachter-menue': `$('#extView .xv-more')?.click(); await sleep(500);`,
  'dateien-menue': `Util.closeMenu(); ExtView.close(); FileMan.backStep(); App.show('files'); FileMan.go(null); await sleep(1000); $('#fmMore').click(); await sleep(500);`,
  sichern: `Util.closeMenu(); App.show('backup'); await sleep(2000);`,
  mehr: `App.show('photos'); await sleep(400); $('#navMore').click(); await sleep(500);`,
  karte: `$('#moreSheet').hidden = true; App.show('map'); await sleep(2000);`,
  personen: `App.show('people'); await sleep(2000);`,
  'foto-ordner': `App.show('folders'); await sleep(2000);`,
  einstellungen: `App.show('settings'); SettingsView.back(); await sleep(400); await SettingsView.render(); await sleep(800);`,
};
for (const s of ['general', 'library', 'detect', 'privacy', 'about'])
  PAGES['einst-' + s] = `App.show('settings'); await SettingsView.open('${s}'); await sleep(1200);`;

const SIZES = (opt('--widths') ? opt('--widths').split(',').map(Number) : [360, 412]).flatMap(w => [[w, 100], [w, 130]]);
let fails = 0;
const report = [];
await ev(`window.__ufMobile = App.mobile; return 1`);
for (const theme of ['light', 'dark']) {
  await ev(`Theme.set('${theme}'); return 1`);
  for (const [wd, font] of SIZES) {
    const cssW = Math.round(wd * 100 / font);
    await call('Emulation.setDeviceMetricsOverride', { width: cssW, height: Math.round(800 * 100 / font), deviceScaleFactor: 2.625 * font / 100, mobile: true });
    await ev(`App.mobile = true; document.documentElement.classList.add('mobile', 'phone-app'); $('#v-files').classList.add('fm-phone'); return 1`);
    for (const [name, prep] of Object.entries(PAGES)) {
      if (only && !only.includes(name)) continue;
      errors = [];
      try { await ev(prep + ' return 1'); } catch (e) { errors.push('Vorbereitung: ' + e.message); }
      let r;
      try { r = await ev(CHECK); } catch (e) { r = { cols: [], over: [], overlap: [], n: 0 }; errors.push('Prüfung: ' + e.message.split('\n')[0]); }
      const tag = `${name} · ${wd}dp ${font}% ${theme}`;
      const bad = [...r.cols.map(x => 'Wortsäule ' + x), ...r.over.map(x => 'rechts raus ' + x), ...r.overlap.map(x => 'Überlappung ' + x), ...errors.map(x => 'JS ' + x)];
      if (bad.length) { fails++; console.log(`FEHLER ${tag} (${r.n} Elemente)\n  - ${bad.slice(0, 6).join('\n  - ')}`); }
      report.push({ tag, n: r.n, bad });
      if (shots) {
        fs.mkdirSync(shots, { recursive: true });
        const s = await call('Page.captureScreenshot', { format: 'png' });
        fs.writeFileSync(path.join(shots, `${name}-${wd}-${font}-${theme}.png`), Buffer.from(s.data, 'base64'));
      }
    }
  }
}
await ev(`Util.closeMenu(); ExtView.close(); $$('.ask-back').forEach(x => x.remove()); $('#moreSheet').hidden = true; App.mobile = window.__ufMobile; if (!App.mobile) { document.documentElement.classList.remove('mobile', 'phone-app'); $('#v-files').classList.remove('fm-phone'); } return 1`);
await call('Emulation.clearDeviceMetricsOverride');
console.log(`== ${report.length} Seiten-Ansichten, ${fails ? fails + ' mit Fehlern' : 'alle sauber'}; Elemente je Seite ${Math.min(...report.map(r => r.n))}–${Math.max(...report.map(r => r.n))}`);
ws.close();
process.exit(fails ? 1 : 0);
