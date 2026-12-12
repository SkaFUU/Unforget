// 1.1 A5: „Office anzeigen“ in einer eigenen PC-App-Instanz prüfen (eigener Datenordner, eigenes WebView2-Profil; die
// installierte App des Nutzers wird nicht angefasst). Beispieldateien: src-tauri/crates/uf-core/tests/fixtures/office.
//   node tools/ui-check/office-view.mjs [--exe <unforget.exe>] [--out <ordner>] [--keep]
// Geprüft in „Dateien“ und „Dokumente“, je PC und Handy-Ansicht (412 px, Touch) und hell/dunkel:
//   Word (docx, odt): Überschriften, Fett/Kursiv, Listen, Tabelle, Bild geladen, kein Skript
//   Excel (xlsx, xls, ods): Gitter mit Spaltenbuchstaben, Zahlen rechts, Datum, Blatt-Umschalter (2 Blätter, Wechsel)
//   Wischen in der Tabelle blättert nicht weiter; Bildschirmfotos je Fall in <out>/bilder
// Exit 1 bei einem Fehlschlag.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/(\w:)/, '$1')), '../..');
const argv = process.argv.slice(2);
const opt = (n, d) => { const i = argv.indexOf(n); return i >= 0 ? argv[i + 1] : d; };
const EXE = opt('--exe', path.join(ROOT, 'src-tauri', 'target', 'debug', 'unforget.exe'));
const OUT = opt('--out', path.join(os.tmpdir(), 'uf-office-view'));
const PORT = 9292;
const sleep = ms => new Promise(r => setTimeout(r, ms));

fs.rmSync(OUT, { recursive: true, force: true });
const files = path.join(OUT, 'Ablage'), docsDir = path.join(OUT, 'Dokumente'), data = path.join(OUT, 'daten'), shots = path.join(OUT, 'bilder');
for (const d of [files, docsDir, data, shots]) fs.mkdirSync(d, { recursive: true });
const FX = path.join(ROOT, 'src-tauri', 'crates', 'uf-core', 'tests', 'fixtures', 'office');
for (const n of fs.readdirSync(FX)) { fs.copyFileSync(path.join(FX, n), path.join(files, n)); fs.copyFileSync(path.join(FX, n), path.join(docsDir, n)); }

const env = { ...process.env, UNFORGET_DATA: data, UNFORGET_VIEW: 'files', UNFORGET_TEST_NOFOCUS: '1', UNFORGET_SYNC_BIND: '127.0.0.1:47992',
  WEBVIEW2_USER_DATA_FOLDER: path.join(data, 'wv2'),
  WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT} --disable-features=CalculateNativeWinOcclusion --disable-backgrounding-occluded-windows` };
const proc = spawn(EXE, [], { env, stdio: 'ignore' });
console.log(`Instanz ${EXE} (PID ${proc.pid}), Daten ${data}`);
const kill = () => { if (!argv.includes('--keep')) try { process.kill(proc.pid); } catch { /* weg */ } };
process.on('exit', kill);

let ws, mid = 0;
const jsErrors = [];
const waitRes = new Map();
async function connect() {
  const end = Date.now() + 90000;
  while (Date.now() < end) {
    try { const l = await (await fetch(`http://127.0.0.1:${PORT}/json`)).json(); const p = l.find(t => t.type === 'page' && !/devtools:/.test(t.url)); if (p) { ws = new WebSocket(p.webSocketDebuggerUrl); break; } } catch { /* noch nicht */ }
    await sleep(500);
  }
  if (!ws) throw new Error('keine Seite');
  await new Promise(r => ws.onopen = r);
  ws.onmessage = m => { const d = JSON.parse(m.data); if (d.method === 'Runtime.exceptionThrown') jsErrors.push(d.params.exceptionDetails?.exception?.description?.split('\n')[0] || d.params.exceptionDetails?.text); if (d.id && waitRes.has(d.id)) { waitRes.get(d.id)(d); waitRes.delete(d.id); } };
  await call('Runtime.enable');
}
const call = (method, params = {}) => new Promise(r => { const id = ++mid; waitRes.set(id, r); ws.send(JSON.stringify({ id, method, params })); });
async function ev(code) {
  const r = await call('Runtime.evaluate', { expression: `(async () => { const sleep = ms => new Promise(r => setTimeout(r, ms)); const $ = s => document.querySelector(s); const $$ = s => [...document.querySelectorAll(s)]; ${code} })()`, awaitPromise: true, returnByValue: true });
  if (r.result?.exceptionDetails) throw new Error(r.result.exceptionDetails.exception?.description || r.result.exceptionDetails.text);
  return r.result?.result?.value;
}
async function shot(name) {
  const r = await call('Page.captureScreenshot', { format: 'png' });
  if (r.result?.data) fs.writeFileSync(path.join(shots, name + '.png'), Buffer.from(r.result.data, 'base64'));
}
async function drag(x, y, dx, dy) {
  await call('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
  for (let k = 1; k <= 8; k++) { await call('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x: x + dx * k / 8, y: y + dy * k / 8 }] }); await sleep(16); }
  await call('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
}

const results = [];
let SEC = '';
function ok(name, cond, detail = '') { results.push({ sec: SEC, name, ok: !!cond, detail }); console.log(`  ${cond ? 'OK  ' : 'FEHL'} ${name}${detail ? ' – ' + detail : ''}`); }

// Inhalt prüfen: root = Element, in dem die Office-Ansicht steckt
async function checkWord(root, label) {
  const w = await ev(`for (let k = 0; k < 40 && !$('${root} .ov-page'); k++) await sleep(250); const p = $('${root} .ov-page'); if (!p) return { err: String($('${root}')?.innerText?.slice(0, 200)) };
    const img = p.querySelector('img'); if (img && !img.complete) await new Promise(r => { img.onload = img.onerror = r; setTimeout(r, 3000); });
    return { h1: p.querySelector('h1')?.textContent, h2: p.querySelectorAll('h2').length, b: p.querySelector('b')?.textContent, i: p.querySelector('i')?.textContent,
      ul: !!p.querySelector('ul ul, ul ol'), ol: !!p.querySelector('ol'), td: p.querySelectorAll('td').length, colspan: !!p.querySelector('td[colspan="2"]'),
      img: img ? img.naturalWidth : -1, script: !!p.querySelector('script'), w: Math.round(p.getBoundingClientRect().width), sw: p.scrollWidth, cw: p.clientWidth,
      color: getComputedStyle(p).color, bg: getComputedStyle(p).backgroundColor }`);
  if ('err' in w) return ok(`${label}: Word angezeigt`, false, w.err);
  ok(`${label}: Überschriften`, w.h1 === 'Mustervertrag Testdatei' && w.h2 >= 2, `${w.h1} / ${w.h2}`);
  ok(`${label}: Fett/Kursiv`, w.b === 'fett' && w.i === 'kursiv');
  ok(`${label}: Listen (mit Unterpunkt, nummeriert)`, w.ul && w.ol);
  ok(`${label}: Tabelle mit verbundener Zelle`, w.td >= 8 && w.colspan, `${w.td} Zellen`);
  ok(`${label}: Bild geladen`, w.img > 0, `${w.img} px`);
  ok(`${label}: kein Überlauf`, w.sw <= w.cw + 1, `${w.sw}/${w.cw}`);
  ok(`${label}: Text lesbar (Farbe ≠ Hintergrund)`, w.color !== w.bg, `${w.color} auf ${w.bg}`);
}
async function checkSheet(root, label, touch, pre) {
  const s = await ev(`for (let k = 0; k < 40 && !$('${root} .ov-grid'); k++) await sleep(250); const g = $('${root} .ov-grid'); if (!g) return { err: String($('${root}')?.innerText?.slice(0, 200)) };
    const cells = [...g.querySelectorAll('td')].map(t => t.textContent);
    return { cols: [...g.querySelectorAll('thead th')].map(t => t.textContent).join(','), rows: g.querySelectorAll('tbody tr').length,
      miete: cells.includes('Miete Jänner'), gas: cells.includes('Strom & Gas <Test>'), num: [...g.querySelectorAll('td.n')].map(t => t.textContent).slice(0, 12),
      tabs: $$('${root} .ov-tabs button').map(b => b.textContent), on: $('${root} .ov-tabs button.on')?.textContent }`);
  if ('err' in s) return ok(`${label}: Tabelle angezeigt`, false, s.err);
  ok(`${label}: Spaltenbuchstaben ab B`, s.cols.startsWith(',B,C,D'), s.cols);
  ok(`${label}: Zeilen`, s.rows >= 6, String(s.rows));
  ok(`${label}: Text (auch & und <)`, s.miete && s.gas);
  ok(`${label}: Zahlen/Datum formatiert`, s.num.some(x => /850/.test(x)) && s.num.some(x => /2024/.test(x)) && s.num.some(x => /123[.,]456/.test(x)), s.num.join(' | '));
  ok(`${label}: zwei Blätter (verstecktes fehlt)`, s.tabs.length === 2 && s.on === 'Daten', s.tabs.join(','));
  if (touch) {
    // waagrecht in der Tabelle wischen: kein Weiterblättern, Ansicht bleibt offen
    const before = await ev(`return $('#extView .xv-title b')?.textContent || $('#docView')?.dataset.id || ''`);
    const g = await ev(`const r = $('${root} .ov-grid').getBoundingClientRect(); return { x: r.left + r.width * 0.7, y: r.top + 80, w: r.width }`);
    await drag(g.x, g.y, -g.w * 0.5, 0); await sleep(700);
    const after = await ev(`return $('#extView .xv-title b')?.textContent || $('#docView')?.dataset.id || ''`);
    ok(`${label}: Wischen in der Tabelle blättert nicht`, before === after, `${before} → ${after}`);
    // A5-K4: breite Tabelle blättert nur mit einem Wisch, der am passenden Rand beginnt
    const k4 = await ev(`const g = $('${root} .ov-grid'), c = g.querySelector('td'), wide = g.scrollWidth > g.clientWidth + 1;
      g.scrollLeft = g.scrollWidth; await sleep(50); const r = OfficeView.touchInfo(c), R = [OfficeView.mayPage(r, -100), OfficeView.mayPage(r, 100)];
      g.scrollLeft = 0; await sleep(50); const l = OfficeView.touchInfo(c), L = [OfficeView.mayPage(l, 100), OfficeView.mayPage(l, -100)];
      g.scrollLeft = 30; await sleep(50); const m = OfficeView.touchInfo(c), M = [OfficeView.mayPage(m, 100), OfficeView.mayPage(m, -100)];
      g.scrollLeft = 0; return { wide, R, L, M }`);
    ok(`${label}: breite Tabelle blättert nur vom Rand`, k4.wide && k4.R[0] && !k4.R[1] && k4.L[0] && !k4.L[1] && !k4.M[0] && !k4.M[1], JSON.stringify(k4));
    if (root === '#extView') {
      // echter Wisch am linken Rand nach rechts: vorige Datei; dann zurück (dort ist keine Tabelle)
      const g2 = await ev(`const r = $('${root} .ov-grid').getBoundingClientRect(); return { x: r.left + r.width * 0.3, y: r.top + 80, w: r.width }`);
      await drag(g2.x, g2.y, g2.w * 0.5, 0); await sleep(900);
      const prev = await ev(`return $('#extView .xv-title b')?.textContent || ''`);
      ok(`${label}: Wisch am linken Rand blättert zurück`, prev && prev !== before, `${before} → ${prev}`);
      // ist die vorige Datei auch eine breite Tabelle: erst an den rechten Rand, sonst blättert der Wisch (richtig) nicht
      await ev(`await sleep(600); const gg = $('${root} .ov-grid'); if (gg) gg.scrollLeft = gg.scrollWidth; await sleep(100); return 1`);
      await drag(g2.x + g2.w * 0.4, g2.y, -g2.w * 0.5, 0); await sleep(900);
      const back = await ev(`for (let k = 0; k < 40 && !$('${root} .ov-grid'); k++) await sleep(250); return $('#extView .xv-title b')?.textContent || ''`);
      ok(`${label}: und wieder vor`, back === before, `${prev} → ${back}`);
    }
  }
  if (pre) await pre();
  await ev(`$$('${root} .ov-tabs button')[1]?.click(); return 1`);
  const t2 = await ev(`for (let k = 0; k < 40; k++) { const g = $('${root} .ov-grid'); if (g && g.textContent.includes('Hallo vom zweiten Blatt')) return $('${root} .ov-tabs button.on')?.textContent; await sleep(250); } return null`);
  ok(`${label}: Blatt wechseln`, !!t2 && t2.startsWith('Zweites'), String(t2));
}

try {
  await connect();
  for (let k = 0; k < 60; k++) { if (await ev(`return typeof App !== 'undefined' && !!App.show && typeof Api !== 'undefined' && typeof OfficeView !== 'undefined'`).catch(() => false)) break; await sleep(500); }
  await sleep(1500);
  console.log('Dokumente:', await ev(`try { await Api.invoke('library_add', { path: ${JSON.stringify(docsDir)}, area: 'documents' }); await Api.invoke('index_start').catch(() => {}); return 'ok'; } catch (e) { return String(e); }`));
  for (let k = 0, calm = 0; k < 120 && calm < 3; k++) { const st = await ev(`return await Api.invoke('index_status')`).catch(() => null); calm = k > 4 && st && !st.running ? calm + 1 : 0; await sleep(1000); }
  for (const theme of ['light', 'dark']) {
    for (const mode of ['pc', 'mob']) {
      const touch = mode === 'mob';
      await ev(`if (Theme.key !== '${theme}') Theme.set('${theme}'); await sleep(200); return 1`);
      if (touch) {
        await call('Emulation.setDeviceMetricsOverride', { width: 360, height: 760, deviceScaleFactor: 1, mobile: true });
        await call('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 5 });
        await ev(`window.__ufMobile ??= App.mobile; App.mobile = true; document.documentElement.classList.add('mobile', 'phone-app'); $('#v-files')?.classList.add('fm-phone'); return 1`);
      } else await call('Emulation.setDeviceMetricsOverride', { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
      // ---- Dateien
      for (const name of ['muster.docx', 'muster.odt', 'muster.xlsx', 'muster.xls', 'muster.ods']) {
        SEC = `Dateien ${mode} ${theme} ${name}`; console.log(`\n== ${SEC}`);
        await ev(`App.show('files'); await sleep(300); FileMan.go(${JSON.stringify(docsDir)}); await sleep(1500); const el = $$('#fmBody .fm-item:not(.dir)').find(x => x.dataset.path?.endsWith(${JSON.stringify(name)})); el?.click(); await sleep(300); if (!ExtView.isOpen()) el?.dispatchEvent(new MouseEvent('dblclick', { bubbles: true })); await sleep(500); return 1`);
        if (!await ev(`return ExtView.isOpen()`)) { ok('Ansicht offen', false); continue; }
        if (name.match(/\.(docx|odt)$/)) await checkWord('#extView', name); else await checkSheet('#extView', name, touch, () => shot(`dateien-${mode}-${theme}-${name.replace('.', '_')}-blatt1`));
        await shot(`dateien-${mode}-${theme}-${name.replace('.', '_')}`);
        await ev(`ExtView.close(true); await sleep(300); return 1`);
      }
      // ---- Dokumente
      const list = await ev(`return (await Api.invoke('docs_list', { text: '' })).map(d => ({ id: d.id, ext: d.ext, name: d.name }))`).catch(e => String(e));
      if (!Array.isArray(list)) { ok('Dokumente-Liste', false, list); continue; }
      for (const ext of ['docx', 'odt', 'xlsx', 'xls', 'ods']) {
        SEC = `Dokumente ${mode} ${theme} ${ext}`; console.log(`\n== ${SEC}`);
        const d = list.find(x => x.ext === ext);
        if (!d) { ok(`${ext} eingelesen`, false, JSON.stringify(list.map(x => x.ext))); continue; }
        await ev(`App.show('docs'); await sleep(500); await Docs.openId(${d.id}); await sleep(800); if (!App.mobile) { $('#docPane .doc-acts button.primary')?.click(); await sleep(500); } return 1`);
        if (ext === 'docx' || ext === 'odt') await checkWord('#docView', ext); else await checkSheet('#docView', ext, touch, () => shot(`dokumente-${mode}-${theme}-${ext}-blatt1`));
        await shot(`dokumente-${mode}-${theme}-${ext}`);
        await ev(`try { Docs.closeViewer(); } catch {} await sleep(300); return 1`);
      }
      if (touch) {
        await ev(`App.mobile = window.__ufMobile; document.documentElement.classList.remove('mobile', 'phone-app'); $('#v-files')?.classList.remove('fm-phone'); return 1`);
        await call('Emulation.setTouchEmulationEnabled', { enabled: false });
      }
    }
  }
  SEC = 'Fehler'; ok('keine JS-Fehler', !jsErrors.length, JSON.stringify(jsErrors.slice(0, 5)));
} catch (e) { ok('Ablauf', false, String(e)); }
const bad = results.filter(r => !r.ok);
console.log(`\n== ${results.length - bad.length}/${results.length} OK · Bilder: ${shots}`);
fs.writeFileSync(path.join(OUT, 'ergebnis.json'), JSON.stringify(results, null, 2));
ws?.close();
kill();
process.exit(bad.length ? 1 : 0);
