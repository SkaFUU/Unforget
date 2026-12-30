// 1.4: Dokument-Betrachter (OpenDocument.core, ui/js/docview.js) in einer eigenen PC-App-Instanz prüfen – ersetzt
// office-view.mjs. Eigener Datenordner, eigenes WebView2-Profil; die installierte App des Nutzers bleibt unberührt.
// Testdateien: tools/test-formats/office (office.ps1) + muster.odg, gross.docx, kaputt.docx (makedocs.mjs).
//   node tools/ui-check/docview.mjs [--exe <unforget.exe>] [--out <ordner>] [--keep] [--load] [--modes pc,mob] [--port <n>] [--zoom]
// Geprüft in „Dateien“ und „Dokumente“, PC- und Handy-Ansicht (Touch):
//   jedes Format zeigt den erwarteten Text im Rahmen (docframe), Blatt-Reiter bei Tabellen (Wechsel), Passwort-Eingabe,
//   saubere Meldung bei kaputter Datei, große Datei (80 MB) ohne Hänger der Oberfläche, Scrollen im Rahmen, Wischen
//   im Rahmen blättert (Handy), keine JS-Fehler und keine Verstöße gegen die Sicherheitsrichtlinie (CSP).
//   Zwei Finger (Handy): Dokument, Bild, PDF und Text zoomen nur den Inhalt, die App selbst nie; nach dem Schließen normal.
//   --zoom: nur diese Zoom-Prüfung (Handy-Ansicht).
//   --load: CPU-Last im Hintergrund (je Kern eine Schleife in einem eigenen Prozess) während des ganzen Laufs.
// Exit 1 bei einem Fehlschlag. Bildschirmfotos in <out>/bilder.
import { spawn, fork, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import zlib from 'node:zlib';
import * as mk from '../test-formats/makedocs.mjs';

// Last in Stücken, damit der Prozess merkt, wenn der Test weg ist (auch bei Abbruch), und spätestens nach 30 min endet
if (process.argv[2] === '--burn') {
  const end = Date.now() + 30 * 60e3;
  process.on('disconnect', () => process.exit(0));
  const spin = () => { const t = Date.now() + 50; while (Date.now() < t) Math.sqrt(Math.random()); if (Date.now() > end || !process.connected) process.exit(0); setImmediate(spin); };
  spin();
  await new Promise(() => {}); // der Rest der Datei läuft im Lastprozess nicht
}
const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const argv = process.argv.slice(2);
const opt = (n, d) => { const i = argv.indexOf(n); return i >= 0 ? argv[i + 1] : d; };
const EXE = opt('--exe', path.join(ROOT, 'src-tauri', 'target', 'debug', 'unforget.exe'));
const OUT = opt('--out', path.join(os.tmpdir(), 'uf-docview'));
const ONLY = argv.includes('--zoom');
const PORT = +opt('--port', 9293); // mehrere Läufe zugleich (z. B. --modes pc und --modes mob): eigener --port und --out
const sleep = ms => new Promise(r => setTimeout(r, ms));

fs.rmSync(OUT, { recursive: true, force: true });
const docsDir = path.join(OUT, 'Dokumente'), data = path.join(OUT, 'daten'), shots = path.join(OUT, 'bilder');
for (const d of [docsDir, data, shots]) fs.mkdirSync(d, { recursive: true });
const FX = path.join(ROOT, 'tools', 'test-formats', 'office');
for (const n of fs.readdirSync(FX)) fs.copyFileSync(path.join(FX, n), path.join(docsDir, n));
fs.writeFileSync(path.join(docsDir, 'muster.odg'), mk.odg());
fs.writeFileSync(path.join(docsDir, 'datum14.xlsx'), mk.dateXlsx());
fs.writeFileSync(path.join(docsDir, 'gross.docx'), mk.bigDocx(5000, 80));
// für den Zoom: Bild, PDF (2 Seiten) und Text („a-“: die Liste baut nur auf, was im Bild ist)
{
  const W = 600, H = 400, raw = Buffer.alloc((W * 3 + 1) * H, 200);
  for (let y = 0; y < H; y++) raw[y * (W * 3 + 1)] = 0;
  const part = (t, d) => { const b = Buffer.concat([Buffer.from(t), d]), o = Buffer.alloc(8 + b.length); o.writeUInt32BE(d.length, 0); b.copy(o, 4); o.writeUInt32BE(zlib.crc32(b), 4 + b.length); return o; };
  const hd = Buffer.alloc(13); hd.writeUInt32BE(W, 0); hd.writeUInt32BE(H, 4); hd[8] = 8; hd[9] = 2;
  fs.writeFileSync(path.join(docsDir, 'a-zoom.png'), Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), part('IHDR', hd), part('IDAT', zlib.deflateSync(raw)), part('IEND', Buffer.alloc(0))]));
  const pg = n => `<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents ${n} 0 R/Resources<</Font<</F1 6 0 R>>>>>>`, tx = 'BT /F1 40 Tf 60 700 Td (Zoomtest) Tj ET';
  const obj = ['<</Type/Catalog/Pages 2 0 R>>', '<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2>>', pg(5), pg(5), `<</Length ${tx.length}>>stream\n${tx}\nendstream`, '<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>'];
  let pdf = '%PDF-1.4\n'; const off = [];
  obj.forEach((o, k) => { off.push(pdf.length); pdf += `${k + 1} 0 obj${o}endobj\n`; });
  const xr = pdf.length;
  pdf += `xref\n0 7\n0000000000 65535 f \n${off.map(o => String(o).padStart(10, '0') + ' 00000 n \n').join('')}trailer<</Size 7/Root 1 0 R>>\nstartxref\n${xr}\n%%EOF\n`;
  fs.writeFileSync(path.join(docsDir, 'a-zoom.pdf'), pdf);
  fs.writeFileSync(path.join(docsDir, 'a-zoom.txt'), Array.from({ length: 200 }, (_, k) => `Zeile ${k + 1} Zoomtest`).join('\n'));
}
const dx = fs.readFileSync(path.join(FX, 'muster.docx'));
fs.writeFileSync(path.join(docsDir, 'kaputt.docx'), dx.subarray(0, dx.length >> 1));

// --cdp <port>: an eine schon laufende Oberfläche hängen (Handy-App über adb forward, Browser mit Server-Oberfläche);
// --dir <ordner>: dort liegen die Testdateien für die App (Handy: --adb <gerät> kopiert sie vorher dorthin)
const CDP = opt('--cdp'), ADB = opt('--adb');
let DIR = opt('--dir', docsDir);
if (ADB) {
  const adb = path.join(process.env.LOCALAPPDATA || '', 'Android', 'Sdk', 'platform-tools', 'adb.exe');
  execFileSync(adb, ['-s', ADB, 'shell', 'mkdir', '-p', DIR]);
  for (const n of fs.readdirSync(docsDir)) execFileSync(adb, ['-s', ADB, 'push', path.join(docsDir, n), `${DIR}/${n}`], { stdio: 'ignore' });
  console.log(`Testdateien auf ${ADB}: ${DIR}`);
}
const burners = argv.includes('--load') ? os.cpus().map(() => fork(fileURLToPath(import.meta.url), ['--burn'], { stdio: 'ignore' })) : [];
let proc = null;
if (!CDP) {
  const env = { ...process.env, UNFORGET_DATA: data, UNFORGET_VIEW: 'files', UNFORGET_TEST_NOFOCUS: '1', UNFORGET_SYNC_BIND: `127.0.0.1:${PORT + 38700}`,
    WEBVIEW2_USER_DATA_FOLDER: path.join(data, 'wv2'),
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT} --disable-features=CalculateNativeWinOcclusion --disable-backgrounding-occluded-windows` };
  proc = spawn(EXE, [], { env, stdio: 'ignore' });
  console.log(`Instanz ${EXE} (PID ${proc.pid}), Daten ${data}${burners.length ? `, Last: ${burners.length} Prozesse` : ''}`);
} else console.log(`an laufender Oberfläche, CDP-Port ${CDP}${burners.length ? `, Last: ${burners.length} Prozesse` : ''}`);
const kill = () => {
  burners.forEach(b => { try { b.kill(); } catch { /* weg */ } });
  if (proc && !argv.includes('--keep')) try { process.kill(proc.pid); } catch { /* weg */ }
};
process.on('exit', kill);

// ---------- CDP: Hauptseite + Rahmen (auch als eigene Ziele, falls abgeschottet in eigenem Prozess) ----------
let ws, mid = 0;
let probes = 0; // Gegenproben im Rahmen: je eine erwartete CSP-Meldung „inline event handler“ (kommt unter Last spät)
const seenLog = new Set();
const jsErrors = [], cspErrors = [], waitRes = new Map(), ctx = new Map();
const call = (method, params = {}, sessionId) => new Promise(r => { const id = ++mid; waitRes.set(id, r); ws.send(JSON.stringify({ id, method, params, ...(sessionId ? { sessionId } : {}) })); });
async function connect() {
  const end = Date.now() + 120000;
  while (Date.now() < end) {
    try { const l = await (await fetch(`http://127.0.0.1:${CDP || PORT}/json`)).json(); const p = l.find(t => t.type === 'page' && !/devtools:/.test(t.url) && !/^about:blank/.test(t.url)); if (p) { ws = new WebSocket(p.webSocketDebuggerUrl); break; } } catch { /* noch nicht */ }
    await sleep(500);
  }
  if (!ws) throw new Error('keine Seite');
  await new Promise(r => ws.onopen = r);
  ws.onmessage = m => {
    const d = JSON.parse(m.data), sid = d.sessionId || '';
    if (d.id && waitRes.has(d.id)) { waitRes.get(d.id)(d); waitRes.delete(d.id); return; }
    const p = d.params || {};
    if (d.method === 'Runtime.exceptionThrown') jsErrors.push((p.exceptionDetails?.exception?.description?.split('\n')[0] || p.exceptionDetails?.text) + ` @${sid ? 'Rahmen-Ziel' : 'Seite'} ctx ${p.exceptionDetails?.executionContextId} ${p.exceptionDetails?.url || ''}`);
    if (d.method === 'Runtime.executionContextCreated') ctx.set(`${sid}:${p.context.id}`, { sid, id: p.context.id });
    if (d.method === 'Runtime.executionContextDestroyed') ctx.delete(`${sid}:${p.executionContextId}`);
    if (d.method === 'Runtime.executionContextsCleared') for (const k of ctx.keys()) if (k.startsWith(sid + ':')) ctx.delete(k);
    // Log.enable auf einem neu angehängten Rahmen-Ziel liefert alte Einträge noch einmal – nach Zeitstempel nur einmal zählen
    if (d.method === 'Log.entryAdded' && /Content Security Policy|Refused to/i.test(p.entry?.text || '') && !seenLog.has(p.entry.timestamp + p.entry.text) && seenLog.add(p.entry.timestamp + p.entry.text)) cspErrors.push(p.entry.text.slice(0, 200) + ' [' + SEC + ']');
    if (d.method === 'Runtime.consoleAPICalled' && p.type === 'error') {
      const t = (p.args || []).map(a => a.value ?? a.description ?? '').join(' ');
      if (/Content Security Policy|Refused to/i.test(t)) cspErrors.push(t.slice(0, 200) + ' [' + SEC + ']');
    }
    if (d.method === 'Target.detachedFromTarget') for (const k of ctx.keys()) if (k.startsWith(p.sessionId + ':')) ctx.delete(k);
    if (d.method === 'Target.attachedToTarget') {
      const s = p.sessionId;
      Promise.all([call('Runtime.enable', {}, s), call('Log.enable', {}, s)]).then(() => call('Runtime.runIfWaitingForDebugger', {}, s));
    }
  };
  await call('Runtime.enable');
  await call('Log.enable');
  await call('Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: false, flatten: true });
}
async function ev(code) {
  const r = await call('Runtime.evaluate', { expression: `(async () => { const sleep = ms => new Promise(r => setTimeout(r, ms)); const $ = s => document.querySelector(s); const $$ = s => [...document.querySelectorAll(s)]; ${code} })()`, awaitPromise: true, returnByValue: true });
  if (r.result?.exceptionDetails) throw new Error(r.result.exceptionDetails.exception?.description || r.result.exceptionDetails.text);
  return r.result?.result?.value;
}
// in allen Rahmen „docframe“ auswerten; es kann noch ein alter Rahmen leben, darum alle Ergebnisse (neueste zuletzt)
async function inFrames(code) {
  const out = [];
  for (const c of [...ctx.values()]) {
    const r = await call('Runtime.evaluate', { contextId: c.id, expression: `(async () => { if (!/docframe/.test(location.href) || !document.body) return null; ${code} })()`, returnByValue: true, awaitPromise: true }, c.sid || undefined);
    const v = r.result?.result?.value;
    if (v != null) out.push(v);
  }
  return out;
}
async function frameText(want, ms = 20000) {
  const end = Date.now() + ms;
  let all = [];
  while (Date.now() < end) {
    // Folien außerhalb des Bildschirms lässt innerText weg (content-visibility:auto) – dort textContent
    all = await inFrames(`return (${want === SLIDES} ? [...document.querySelectorAll('.odr-chunk')].map(e => e.textContent).join(' ') : document.body.innerText).replace(/\\s+/g, ' ')`);
    const t = all.find(t => want.every(w => t.includes(w)));
    if (t) return t;
    await sleep(250);
  }
  return all.at(-1) || null;
}
// Gilt das Fenster als verdeckt, zeichnet Chromium nicht: Bilder kommen nie, Rahmen haben Breite 0 – dann abbrechen
async function visible() {
  if (await ev('return document.visibilityState') !== 'visible') throw new Error('Fenster gilt als verdeckt (visibilityState hidden) – sichtbar machen bzw. Handy entsperren, dann neu starten');
}
async function shot(name) {
  await visible();
  const r = await Promise.race([call('Page.captureScreenshot', { format: 'png' }), sleep(20000)]);
  if (!r) { await visible(); throw new Error(`Bildschirmfoto ${name}: nach 20 s keine Antwort`); }
  if (r.result?.data) fs.writeFileSync(path.join(shots, name + '.png'), Buffer.from(r.result.data, 'base64'));
}
async function drag(x, y, dx, dy) {
  await call('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
  for (let k = 1; k <= 8; k++) { await call('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x: x + dx * k / 8, y: y + dy * k / 8 }] }); await sleep(16); }
  await call('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
}
// ohne eigenen Zoom (Liste) bestätigt Chromium die Berührung nicht immer – nicht ewig warten
const tapTouch = (m, p) => Promise.race([call(m, p), sleep(500)]);
// zwei Finger um (x, y) auseinander: Abstand from → to
async function pinch(x, y, from, to) {
  const pts = d => [{ x, y: y - d / 2, id: 0 }, { x, y: y + d / 2, id: 1 }];
  await tapTouch('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: pts(from) });
  for (let k = 1; k <= 8; k++) { await tapTouch('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: pts(from + (to - from) * k / 8) }); await sleep(16); }
  await tapTouch('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  await sleep(300);
}
const pageScale = () => ev('return visualViewport.scale');

const results = [];
let SEC = '';
function ok(name, cond, detail = '') { results.push({ sec: SEC, name, ok: !!cond, detail }); console.log(`  ${cond ? 'OK  ' : 'FEHL'} ${name}${detail ? ' – ' + detail : ''}`); }

const WORD = ['Mustervertrag Testdatei', 'Jänner'];
const SHEET = ['Miete Jänner'];
const SLIDES = ['Folie eins Testdatei', 'Folie zwei', 'Punkt zwei'];
const DATE = ['01.01.2024', '12:00']; // xls fehlt: odr-core 7.18.0 zeigt dort Rohzahlen (siehe test-formats/docview.mjs)
const FILES = [
  ['muster.docx', WORD], ['muster.odt', WORD], ['muster.doc', WORD], ['muster.rtf', WORD],
  ['muster.xlsx', [...SHEET, ...DATE], 3], ['muster.xls', SHEET, 3], ['datum14.xlsx', ['Standarddatum Testdatei']], ['muster.ods', [...SHEET, ...DATE], 3],
  ['muster.pptx', SLIDES], ['muster.ppt', SLIDES], ['muster.odp', SLIDES], ['muster.odg', ['Zeichnung Testdatei']],
];

// Ansicht prüfen; root = '#extView' (Dateien) oder '#docView' (Dokumente)
async function check(root, name, want, sheets, label) {
  await visible();
  const t = await frameText(want);
  ok(`${label}: Text im Rahmen`, t && want.every(w => t.includes(w)), t ? t.slice(0, 60) : String(await ev(`return $('${root} .dvw')?.innerText?.slice(0, 120) || 'kein .dvw'`)));
  // Der Text kann da und trotzdem ausgeblendet sein (content-visibility:hidden) – darum die Sichtbarkeit jedes Text- und Bildelements, jedes ins Bild gescrollt
  if (want === SLIDES) {
    const v = (await inFrames(`if (!document.body.textContent.includes('Folie zwei')) return null; const el = [...document.querySelectorAll('.odr-document *')].filter(e => e.tagName === 'IMG' || !e.children.length && e.textContent.trim()); let hidden = 0; for (const e of el) { e.scrollIntoView(); await new Promise(r => setTimeout(r, 120)); if (!e.checkVisibility({ contentVisibilityAuto: true })) hidden++; } const r = document.documentElement; return { n: el.length, img: document.images.length, hidden, sw: r.scrollWidth, w: r.clientWidth }`)).at(-1);
    ok(`${label}: alle Folien sichtbar`, v && v.n > 0 && !v.hidden, JSON.stringify(v));
    ok(`${label}: keine waagrechte Bildlaufleiste`, v && v.sw <= v.w + 1);
    await shot(`${root.slice(1)}-${label.replace('.', '_')}-letzte-folie`);
  }
  // Hinweis zum Datum (Fehler in odr-core 7.18.0): nur bei xls und bei xlsx mit Standarddatum
  const note = await ev(`const n = $('${root} .dvw-note'); return n && n.offsetHeight ? n.textContent : ''`), gap = /^(muster\.xls|datum14\.xlsx)$/.test(name);
  ok(`${label}: Datumshinweis ${gap ? 'da' : 'nicht da'}`, !!note === gap, note.slice(0, 40));
  if (sheets) {
    const tabs = await ev(`return $$('${root} .dvw-tabs button').map(b => b.textContent)`);
    ok(`${label}: ${sheets} Blatt-Reiter`, tabs.length === sheets, tabs.join(','));
    await ev(`$$('${root} .dvw-tabs button')[1]?.click(); return 1`);
    const t2 = await frameText(['Hallo vom zweiten Blatt'], 8000);
    const on = await ev(`return $('${root} .dvw-tabs button[aria-selected="true"]')?.textContent`);
    ok(`${label}: Blatt wechseln`, t2?.includes('Hallo vom zweiten Blatt') && /^Zweites/.test(on || ''), String(on));
  }
}

async function openFile(name) {
  await ev(`App.show('files'); await sleep(300); FileMan.go(${JSON.stringify(DIR)}); let el; for (let k = 0; k < 60 && !el; k++) { await sleep(250); el = $$('#fmBody .fm-item:not(.dir)').find(x => /[\\\\/]/.test(x.dataset.path?.slice(-${name.length + 1}, -${name.length}) || '') && x.dataset.path.endsWith(${JSON.stringify(name)})); if (!el && k > 2) $$('#fmBody .fm-item').at(-1)?.scrollIntoView(); } el?.click(); await sleep(300); if (!ExtView.isOpen()) el?.dispatchEvent(new MouseEvent('dblclick', { bubbles: true })); for (let k = 0; k < 20 && !ExtView.isOpen(); k++) await sleep(250); return 1`);
  return ev(`return ExtView.isOpen() || 'kein Eintrag/keine Ansicht'`).then(v => v === true);
}
const closeFile = () => ev(`ExtView.close(true); await sleep(300); return 1`);

try {
  await connect();
  for (let k = 0; k < 60; k++) { if (await ev(`return typeof App !== 'undefined' && !!App.show && typeof Api !== 'undefined' && typeof DocView !== 'undefined'`).catch(() => false)) break; await sleep(500); }
  await sleep(1500);
  console.log('Dokumente:', await ev(`try { await Api.invoke('library_add', { path: ${JSON.stringify(DIR)}, area: 'documents' }); await Api.invoke('index_start').catch(() => {}); return 'ok'; } catch (e) { return String(e); }`));
  for (let k = 0, calm = 0; k < 120 && calm < 3; k++) { const st = await ev(`return await Api.invoke('index_status')`).catch(() => null); calm = k > 4 && st && !st.running ? calm + 1 : 0; await sleep(1000); }

  for (const mode of opt('--modes', ONLY ? 'mob' : 'pc,mob').split(',')) {
    const touch = mode === 'mob';
    if (touch) {
      await call('Emulation.setDeviceMetricsOverride', { width: 360, height: 760, deviceScaleFactor: 1, mobile: true });
      await call('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 5 });
      await ev(`window.__ufMobile ??= App.mobile; App.mobile = true; document.documentElement.classList.add('mobile', 'phone-app'); $('#v-files')?.classList.add('fm-phone'); return 1`);
    } else await call('Emulation.setDeviceMetricsOverride', { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });

    if (!ONLY) {
    // ---- Dateien: alle Formate
    for (const [name, want, sheets] of FILES) {
      SEC = `Dateien ${mode} ${name}`; console.log(`\n== ${SEC}`);
      if (!await openFile(name)) { ok('Ansicht offen', false); continue; }
      await check('#extView', name, want, sheets, name);
      if (name === 'muster.docx') {
        // Sicherheit: im Rahmen läuft nichts aus dem Dokument – keine Skripte drin, ein Inline-Handler wird geblockt
        // (Android gibt auch einem Rahmen mit sandbox die Brücke zur App). Der erwartete CSP-Verstoß zählt nicht als Fehler.
        const secs = (await inFrames(`if (!document.body.innerText.includes('Mustervertrag')) return null; window.__ufPwn = 0; const i = document.createElement('img'); i.setAttribute('onerror', 'window.__ufPwn = 1'); i.src = 'data:image/png;base64,AA=='; document.body.append(i); await new Promise(r => setTimeout(r, 600)); i.remove(); return { scripts: document.scripts.length, pwn: window.__ufPwn }`));
        probes += secs.length; // läuft in jedem noch lebenden Rahmen mit dem Text, je eine Meldung
        ok('Rahmen: keine Skripte, Inline-Handler geblockt', secs.length && secs.every(s => s.scripts === 0 && s.pwn === 0), JSON.stringify(secs));
      }
      await shot(`dateien-${mode}-${name.replace('.', '_')}`);
      await closeFile();
    }
    // ---- Dateien: Passwort, kaputt
    SEC = `Dateien ${mode} passwort.docx`; console.log(`\n== ${SEC}`);
    if (await openFile('passwort.docx')) {
      const has = await ev(`for (let k = 0; k < 40 && !$('#extView .dvw-pw'); k++) await sleep(250); return !!$('#extView .dvw-pw')`);
      ok('Passwort-Feld', has);
      await ev(`const i = $('#extView .dvw-pw'); i.value = 'falsch'; $('#extView .dvw-pwrow button').click(); await sleep(1500); return 1`);
      ok('falsches Passwort: Meldung + Feld', await ev(`return !!$('#extView .dvw-pw') && /stimmt nicht|incorrect|wrong/i.test($('#extView .dvw-msg')?.textContent || '')`), await ev(`return $('#extView .dvw-msg')?.textContent?.slice(0, 80)`));
      await ev(`const i = $('#extView .dvw-pw'); i.value = 'test'; $('#extView .dvw-pwrow button').click(); return 1`);
      const t = await frameText(WORD);
      ok('richtiges Passwort: Text', t && WORD.every(w => t.includes(w)));
      await closeFile();
    } else ok('Ansicht offen', false);
    SEC = `Dateien ${mode} kaputt.docx`; console.log(`\n== ${SEC}`);
    if (await openFile('kaputt.docx')) {
      const m = await ev(`for (let k = 0; k < 40 && !$('#extView .dvw-msg'); k++) await sleep(250); return $('#extView .dvw-msg')?.textContent || ''`);
      ok('saubere Meldung', /beschädigt|damaged|corrupt/i.test(m), m.slice(0, 80));
      await shot(`dateien-${mode}-kaputt`);
      await closeFile();
    } else ok('Ansicht offen', false);
    // ---- große Datei: Oberfläche hängt nicht (größte Lücke im Takt der Seite), Scrollen im Rahmen
    SEC = `Dateien ${mode} gross.docx`; console.log(`\n== ${SEC}`);
    await ev(`window.__gap = 0; let last = performance.now(); clearInterval(window.__gapT); window.__gapT = setInterval(() => { const n = performance.now(); window.__gap = Math.max(window.__gap, n - last); last = n; }, 20); return 1`);
    const t0 = Date.now();
    if (await openFile('gross.docx')) {
      const t = await frameText(['Absatz 1 ', 'Absatz 5000 '], 60000);
      const ms = Date.now() - t0, gap = Math.round(await ev(`clearInterval(window.__gapT); return window.__gap`));
      ok('80 MB, 5000 Absätze angezeigt', t?.includes('Absatz 5000 '), `${ms} ms`);
      ok('Oberfläche ohne Hänger (größte Lücke < 500 ms)', gap < 500, `${gap} ms`);
      const sc = (await inFrames(`if (!document.body.innerText.includes('Absatz 5000 ')) return null; const s = document.scrollingElement; const h = s.scrollHeight; s.scrollTop = h / 2; return { h, top: s.scrollTop, ch: s.clientHeight }`))[0];
      ok('Scrollen im Rahmen', sc && sc.h > sc.ch * 10 && sc.top > 0, JSON.stringify(sc));
      await shot(`dateien-${mode}-gross`);
      await closeFile();
    } else ok('Ansicht offen', false);
    // ---- Handy: Wischen im Rahmen blättert zur nächsten Datei
    if (touch) {
      SEC = `Dateien ${mode} Wischen`; console.log(`\n== ${SEC}`);
      if (await openFile('muster.docx')) {
        await frameText(WORD);
        await sleep(500);
        const fit = (await inFrames(`if (!document.body.innerText.includes('Mustervertrag')) return null; return { sw: document.documentElement.scrollWidth, w: document.documentElement.clientWidth, zoom: document.body.style.zoom }`))[0];
        ok('Seite passt in die Breite', fit && fit.sw <= fit.w + 1, JSON.stringify(fit));
        const before = await ev(`return $('#extView .xv-title b')?.textContent || ''`);
        const r = await ev(`const r = $('#extView .dvw-frame').getBoundingClientRect(); return { x: r.left + r.width * 0.8, y: r.top + r.height / 2, w: r.width }`);
        await drag(r.x, r.y, -r.w * 0.6, 0); await sleep(1200);
        const after = await ev(`return $('#extView .xv-title b')?.textContent || ''`);
        ok('Wisch nach links blättert weiter', after && after !== before, `${before} → ${after}`);
        await closeFile();
      } else ok('Ansicht offen', false);
    }

    }
    // ---- Handy: zwei Finger zoomen nur den Inhalt
    if (touch) {
      SEC = `Dateien ${mode} Zoom`; console.log(`\n== ${SEC}`);
      const mitte = await ev(`return { x: innerWidth / 2, y: innerHeight / 2 }`);
      const eins = async was => { const s = await pageScale(); ok(`${was}: App zoomt nicht`, Math.abs(s - 1) < 0.01, String(s)); };
      for (const [name, want] of [['muster.docx', WORD], ['muster.pptx', SLIDES], ['muster.xlsx', SHEET], ['gross.docx', ['Absatz 5000 ']]]) {
        if (!await openFile(name)) { ok(`${name} offen`, false); continue; }
        await frameText(want, 60000); await sleep(500);
        // Element unter den Fingern merken: es muss nach dem Zoomen noch dort liegen
        const mark = `if (!document.body.textContent.includes(${JSON.stringify(want[0])})) return null; const b = document.body; `;
        const at = await ev(`const r = $('#extView .dvw-frame').getBoundingClientRect(); return { l: r.left, t: r.top }`), fx = mitte.x - at.l, fy = mitte.y - at.t;
        if (name === 'gross.docx') await inFrames(mark + 'document.scrollingElement.scrollTop = document.scrollingElement.scrollHeight / 2; await new Promise(r => setTimeout(r, 400)); return 1');
        const a = (await inFrames(mark + `window.__el = document.elementFromPoint(${fx}, ${fy}); return { zoom: +b.style.zoom || 1, w: document.documentElement.scrollWidth, tag: __el?.tagName }`)).at(-1);
        const t1 = Date.now();
        await pinch(mitte.x, mitte.y, 80, 200);
        const c = (await inFrames(mark + `const e = __el, r = e?.getBoundingClientRect(), y = ${fy}; return { zoom: +b.style.zoom || 1, w: document.documentElement.scrollWidth, tf: document.documentElement.style.transform, ende: document.scrollingElement.scrollTop + innerHeight >= document.scrollingElement.scrollHeight - 20, off: !r || e === b || e === document.documentElement ? 0 : Math.round(Math.max(0, r.top - y, y - r.bottom)) }`)).at(-1);
        ok(`${name}: Inhalt 2,5-fach, Stelle bleibt`, a && c && Math.abs(c.zoom / a.zoom - 2.5) < 0.3 && !c.tf && (c.off < 40 || c.ende), `${JSON.stringify(a)} → ${JSON.stringify(c)}, ${Date.now() - t1} ms`);
        await eins(name);
        await shot(`zoom-${name.replace('.', '_')}`);
        const vor = await ev(`return $('#extView .xv-title b')?.textContent`);
        await drag(mitte.x + 100, mitte.y, -200, 0); await sleep(500);
        ok(`${name}: gezoomt blättert Wischen nicht`, await ev(`return $('#extView .xv-title b')?.textContent`) === vor);
        await pinch(mitte.x, mitte.y, 300, 60);
        const d = (await inFrames(mark + 'return { zoom: +b.style.zoom || 1, w: document.documentElement.scrollWidth }')).at(-1);
        ok(`${name}: zurück auf Einpassen`, a && d && Math.abs(d.zoom - a.zoom) < 0.02 && Math.abs(d.w - a.w) <= 2, JSON.stringify(d));
        await closeFile();
      }
      for (const [name, size] of [
        ['a-zoom.png', `$('#extView .xv-img')?.getBoundingClientRect().width`],
        ['a-zoom.pdf', `$('#extView .xv-pages img')?.getBoundingClientRect().width`],
        ['a-zoom.txt', `parseFloat(getComputedStyle($('#extView .xv-pre')).fontSize)`]]) {
        if (!await openFile(name)) { ok(`${name} offen`, false); continue; }
        await sleep(1500);
        const a = await ev('return ' + size);
        await pinch(mitte.x, mitte.y, 80, 160); await sleep(300);
        const b = await ev('return ' + size);
        ok(`${name}: Inhalt 2-fach`, a > 0 && Math.abs(b / a - 2) < 0.25, `${a} → ${b}`);
        await eins(name);
        await shot(`zoom-${name.replace('.', '_')}`);
        await closeFile();
        await openFile(name); await sleep(1000);
        const c = await ev('return ' + size);
        ok(`${name}: neu geöffnet wieder normal`, Math.abs(c - a) < 1, String(c));
        await closeFile();
      }
      await pinch(mitte.x, mitte.y, 80, 200);
      await eins('Liste');
      // „Dokumente“: PDF, Finger neben der Mitte – die Stelle dazwischen muss dort bleiben, auch beim Doppeltippen
      const pdf = await ev(`return (await Api.invoke('docs_list', { text: '' })).find(d => d.name === 'a-zoom.pdf')?.id`);
      if (!pdf) ok('Dokumente: a-zoom.pdf eingelesen', false);
      else {
        await ev(`App.show('docs'); await sleep(400); await Docs.openId(${pdf}); await sleep(1500); return 1`);
        const px = Math.round(mitte.x * 1.4), py = Math.round(mitte.y * 1.2);
        const pos = () => ev(`const r = window.__pg.getBoundingClientRect(); return { x: (${px} - r.left) / r.width, y: (${py} - r.top) / r.height, w: r.width }`);
        await ev(`window.__pg = document.elementsFromPoint(${px}, ${py}).map(e => e.matches('img') ? e : e.closest('.dv-page')?.querySelector('img')).find(Boolean) || $('#docView .dv-pages img'); return 1`);
        const weg = (p, q) => Math.round(Math.hypot((p.x - q.x) * q.w, (p.y - q.y) * q.w * 1.41));
        const a = await pos();
        await pinch(px, py, 80, 160);
        const b = await pos();
        ok('Dokumente PDF: Inhalt 2-fach, Stelle bleibt', a.w > 0 && Math.abs(b.w / a.w - 2) < 0.25 && weg(a, b) < 25, `${JSON.stringify(a)} → ${JSON.stringify(b)}, ${weg(a, b)} px`);
        await eins('Dokumente PDF');
        await shot('zoom-dokumente-pdf');
        await pinch(px, py, 200, 60);
        const c = await pos();
        ok('Dokumente PDF: zurück auf Einpassen', Math.abs(c.w - a.w) < 2, String(c.w));
        await ev(`const s = $('#docView .dv-stage'); s.scrollTop = 0; await sleep(100); return 1`);
        const d = await pos();
        await ev(`document.elementFromPoint(${px}, ${py}).dispatchEvent(new MouseEvent('dblclick', { bubbles: true, clientX: ${px}, clientY: ${py} })); await sleep(300); return 1`);
        const e = await pos();
        // nach der PC-Ansicht im selben Fenster rund 30 px, allein um 6 px
        ok('Dokumente PDF: Doppeltippen 2,5-fach, Stelle bleibt', Math.abs(e.w / d.w - 2.5) < 0.1 && weg(d, e) < (opt('--modes', 'pc,mob').includes('pc') ? 35 : 25), `${JSON.stringify(e)}, ${weg(d, e)} px`);
        await ev(`try { Docs.closeViewer(); } catch {} await sleep(300); return 1`);
      }
    }
    if (ONLY) continue;

    // ---- Dokumente
    const list = await ev(`return (await Api.invoke('docs_list', { text: '' })).map(d => ({ id: d.id, ext: d.ext, name: d.name }))`).catch(e => String(e));
    if (!Array.isArray(list)) { ok('Dokumente-Liste', false, list); continue; }
    SEC = `Dokumente ${mode}`; console.log(`\n== ${SEC} (${list.length} eingelesen: ${[...new Set(list.map(d => d.ext))].join(',')})`);
    for (const [name, want, sheets] of FILES) {
      const d = list.find(x => x.name === name);
      if (!d) { console.log(`  ---- ${name} nicht in „Dokumente“ (wird dort nicht eingelesen)`); continue; }
      SEC = `Dokumente ${mode} ${name}`;
      await ev(`App.show('docs'); await sleep(400); await Docs.openId(${d.id}); if (!App.mobile) { for (let k = 0; k < 80 && $('#docPane')?.dataset.id !== '${d.id}'; k++) await sleep(250); $('#docPane .doc-acts button.primary')?.click(); await sleep(400); } return 1`);
      await check('#docView', name, want, sheets, name);
      await shot(`dokumente-${mode}-${name.replace('.', '_')}`);
      await ev(`try { Docs.closeViewer(); } catch {} await sleep(300); return 1`);
    }
    if (touch) {
      await ev(`App.mobile = window.__ufMobile; document.documentElement.classList.remove('mobile', 'phone-app'); $('#v-files')?.classList.remove('fm-phone'); return 1`);
      await call('Emulation.setTouchEmulationEnabled', { enabled: false });
    }
  }
  // ---- Speicher: große Datei mehrmals auf und zu (nur eigene PC-App-Instanz: Summe ihrer WebView2-Prozesse)
  if (proc && !ONLY) {
    SEC = 'Speicher'; console.log(`\n== ${SEC}`);
    const mem = () => +execFileSync('powershell', ['-NoProfile', '-Command', `[long]((Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" | Where-Object { $_.CommandLine -like '*${path.basename(OUT)}\\daten*' } | ForEach-Object { $_.PrivatePageCount } | Measure-Object -Sum).Sum / 1MB)`], { encoding: 'utf8' });
    const rest = async () => { await sleep(3000); await call('HeapProfiler.collectGarbage'); return mem(); };
    const base = await rest(), after = [];
    let peak = 0;
    for (let k = 0; k < 5; k++) {
      if (!await openFile('gross.docx')) break;
      await frameText(['Absatz 5000 '], 60000);
      if (!k) peak = mem();
      await closeFile();
      after.push(await rest());
    }
    const info = `vorher ${base} MB, offen ${peak} MB, nach dem Schließen ${after.join(', ')} MB`;
    ok('5× große Datei: Speicher wieder frei', base > 50 && after.length === 5 && after.every(m => m < base + 150), info);
    // einzelne Werte schwanken um gut 100 MB (20 Durchläufe: 313–429 MB, kein Anstieg): kleinster der letzten zwei zählt
    ok('5× große Datei: wächst nicht', after.length === 5 && Math.min(after[3], after[4]) < Math.max(after[0], after[1]) + 60, info);
  }
  SEC = 'Fehler';
  ok('keine JS-Fehler', !jsErrors.length, JSON.stringify(jsErrors.slice(0, 5)));
  await sleep(1500);
  const own = cspErrors.filter(t => /inline event handler/i.test(t)).length;
  ok('Rahmen: jede Gegenprobe meldet CSP-Verstoß', (ONLY || probes > 0) && own === probes, `${own}/${probes}`);
  for (let k = 0; k < probes; k++) { const i = cspErrors.findIndex(t => /inline event handler/i.test(t)); if (i >= 0) cspErrors.splice(i, 1); }
  ok('keine CSP-Verstöße', !cspErrors.length, JSON.stringify([...new Set(cspErrors)].slice(0, 5)));
} catch (e) { ok('Ablauf', false, String(e?.stack || e)); }
const bad = results.filter(r => !r.ok);
console.log(`\n== ${results.length - bad.length}/${results.length} OK · Bilder: ${shots}`);
fs.writeFileSync(path.join(OUT, 'ergebnis.json'), JSON.stringify(results, null, 2));
ws?.close();
kill();
process.exit(bad.length ? 1 : 0);
