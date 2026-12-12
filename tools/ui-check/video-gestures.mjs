// 1.0 A6: Video-Steuerung wie YouTube prüfen – echte Touch-/Maus-/Tasten-Ereignisse über CDP an einer eigenen
// PC-App-Instanz (eigener Datenordner, eigenes WebView2-Profil; die installierte App des Nutzers wird nicht angefasst).
//   node tools/ui-check/video-gestures.mjs --video <testvideo.mp4 (≥ 40 s)> [--exe <unforget.exe>] [--out <ordner>] [--keep]
// Testvideo ohne echte Inhalte, z. B. mit ffmpeg:
//   ffmpeg -f lavfi -i testsrc2=size=640x360:rate=25:duration=60 -f lavfi -i sine=frequency=440:duration=60 \
//          -c:v libx264 -pix_fmt yuv420p -c:a aac -shortest -movflags +faststart testvideo-60s.mp4
// Geprüft je Ansicht (Betrachter, Dateien-Ansicht) und Art (pc = Maus, mob = Handy-Ansicht mit Touch):
//   1× tippen/klicken = Pause/Weiter · 2× rechts/links = ±10 s mit Anzeige, drittes Tippen addiert · lang drücken = 2×
//   und danach wieder 1× (spielt weiter) · kurzes Ziehen = nichts · Verlaufsbalken ziehen = springt, keine Pause ·
//   Tasten Leertaste/K, J/L, ←/→ · Wischen waagrecht = nächstes Element (nur Betrachter, nichts ausgelöst)
// Exit 1 bei einem Fehlschlag.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/(\w:)/, '$1')), '../..');
const argv = process.argv.slice(2);
const opt = (n, d) => { const i = argv.indexOf(n); return i >= 0 ? argv[i + 1] : d; };
const VIDEO = opt('--video');
if (!VIDEO || !fs.existsSync(VIDEO)) { console.error('--video <testvideo.mp4> fehlt'); process.exit(2); }
const EXE = opt('--exe', path.join(ROOT, 'src-tauri', 'target', 'release', 'unforget.exe'));
const OUT = opt('--out', path.join(os.tmpdir(), 'uf-video-gestures'));
const PORT = 9291;
// --shots: Bildschirmfotos der Anzeigen (Pause-Zeichen kurz nach dem Tippen, „2×“ beim Halten) nach <out>/bilder
const SHOTS = argv.includes('--shots');
const sleep = ms => new Promise(r => setTimeout(r, ms));

// ---------- Testdaten: Video zwischen zwei künstlichen Bildern ----------
fs.rmSync(OUT, { recursive: true, force: true });
const lib = path.join(OUT, 'Bibliothek'), data = path.join(OUT, 'daten');
fs.mkdirSync(lib, { recursive: true }); fs.mkdirSync(data, { recursive: true });
fs.copyFileSync(VIDEO, path.join(lib, 'testvideo.mp4'));
const kam = path.join(process.env.LOCALAPPDATA || os.homedir(), 'uf-testdaten', 'fotos', 'Kamera');
const fix = path.join(ROOT, 'src-tauri', 'crates', 'uf-core', 'tests', 'fixtures', 'gen');
const jpgs = (fs.existsSync(kam) ? fs.readdirSync(kam).filter(n => /\.jpe?g$/i.test(n)).map(n => path.join(kam, n)) : [])
  .concat(fs.readdirSync(fix).filter(n => /\.jpe?g$/i.test(n)).map(n => path.join(fix, n))).slice(0, 2);
jpgs.forEach((p, k) => fs.copyFileSync(p, path.join(lib, `bild-${k + 1}.jpg`)));

// ---------- eigene Instanz ----------
const env = { ...process.env, UNFORGET_DATA: data, UNFORGET_VIEW: 'photos', UNFORGET_TEST_NOFOCUS: '1', UNFORGET_SYNC_BIND: '127.0.0.1:47991',
  WEBVIEW2_USER_DATA_FOLDER: path.join(data, 'wv2'),
  WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT} --autoplay-policy=no-user-gesture-required --disable-features=CalculateNativeWinOcclusion --disable-backgrounding-occluded-windows` };
const proc = spawn(EXE, [], { env, stdio: 'ignore' });
console.log(`Instanz ${EXE} (PID ${proc.pid}), Daten ${data}`);
const kill = () => { if (!argv.includes('--keep')) try { process.kill(proc.pid); } catch { /* schon weg */ } };
process.on('exit', kill);

let ws, mid = 0;
const waitRes = new Map();
async function connect() {
  const end = Date.now() + 90000;
  while (Date.now() < end) {
    try { const l = await (await fetch(`http://127.0.0.1:${PORT}/json`)).json(); const p = l.find(t => t.type === 'page' && !/devtools:/.test(t.url)); if (p) { ws = new WebSocket(p.webSocketDebuggerUrl); break; } } catch { /* noch nicht */ }
    await sleep(500);
  }
  if (!ws) throw new Error('keine Seite');
  await new Promise(r => ws.onopen = r);
  ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && waitRes.has(d.id)) { waitRes.get(d.id)(d); waitRes.delete(d.id); } };
}
const call = (method, params = {}) => new Promise(r => { const id = ++mid; waitRes.set(id, r); ws.send(JSON.stringify({ id, method, params })); });
async function ev(code) {
  const r = await call('Runtime.evaluate', { expression: `(async () => { const sleep = ms => new Promise(r => setTimeout(r, ms)); const $ = s => document.querySelector(s); ${code} })()`, awaitPromise: true, returnByValue: true });
  if (r.result?.exceptionDetails) throw new Error(r.result.exceptionDetails.exception?.description || r.result.exceptionDetails.text);
  return r.result?.result?.value;
}

// ---------- Eingaben ----------
let touch = false;
async function tapAt(x, y) {
  if (touch) { await call('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] }); await call('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] }); }
  else for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) await call('Input.dispatchMouseEvent', { type, x, y, button: type === 'mouseMoved' ? 'none' : 'left', clickCount: 1 });
}
async function holdAt(x, y, ms, check) {
  if (touch) await call('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
  else { await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y }); await call('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', clickCount: 1 }); }
  await sleep(ms);
  const mid = check ? await check() : null;
  if (touch) await call('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  else await call('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', clickCount: 1 });
  return mid;
}
async function dragFrom(x, y, dx, dy, steps = 8) {
  if (touch) {
    await call('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
    for (let k = 1; k <= steps; k++) { await call('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x: x + dx * k / steps, y: y + dy * k / steps }] }); await sleep(16); }
    await call('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  } else {
    await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y });
    await call('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', clickCount: 1 });
    for (let k = 1; k <= steps; k++) { await call('Input.dispatchMouseEvent', { type: 'mouseMoved', x: x + dx * k / steps, y: y + dy * k / steps, button: 'left', buttons: 1 }); await sleep(16); }
    await call('Input.dispatchMouseEvent', { type: 'mouseReleased', x: x + dx, y: y + dy, button: 'left', clickCount: 1 });
  }
}
async function key(k, code, vk) {
  await call('Input.dispatchKeyEvent', { type: 'rawKeyDown', key: k, code, windowsVirtualKeyCode: vk });
  if (k.length === 1) await call('Input.dispatchKeyEvent', { type: 'char', text: k, key: k, code });
  await call('Input.dispatchKeyEvent', { type: 'keyUp', key: k, code, windowsVirtualKeyCode: vk });
}

async function shot(name) {
  const r = await call('Page.captureScreenshot', { format: 'png' });
  fs.mkdirSync(path.join(OUT, 'bilder'), { recursive: true });
  if (r.result?.data) fs.writeFileSync(path.join(OUT, 'bilder', name.replace(/[^\w-]+/g, '_') + '.png'), Buffer.from(r.result.data, 'base64'));
}

// ---------- Prüfen ----------
const results = [];
let SEC = '';
function ok(name, cond, detail = '') { results.push({ sec: SEC, name, ok: !!cond, detail }); console.log(`  ${cond ? 'OK  ' : 'FEHL'} ${name}${detail ? ' – ' + detail : ''}`); }
const vstate = sel => ev(`const v = $('${sel} video:not(.v-mvid)'); if (!v) return null; const f = [...document.querySelectorAll('.vc-flash:not([hidden])')].map(x => x.textContent); return { t: v.currentTime, p: v.paused, r: v.playbackRate, d: v.duration, fast: !!document.querySelector('.vc-fast:not([hidden])'), flash: f, ft: document.querySelector('.vc-fast:not([hidden])')?.getBoundingClientRect().top, pt: (() => { const r = v.getBoundingClientRect(); return v.videoWidth ? r.top + Math.max(0, (r.height - v.videoHeight * Math.min(r.width / v.videoWidth, r.height / v.videoHeight)) / 2) : r.top; })() };`);
const rect = sel => ev(`const r = $('${sel}').getBoundingClientRect(); return { x: r.left, y: r.top, w: r.width, h: r.height };`);
// Abstand der letzten zwei pointerdown im Fenster (zeigt, ob die Testeingabe schnell genug war: Doppeltippen < 300 ms)
const gap = () => ev(`const p = window.__pd || []; return p.length >= 2 ? Math.round(p[p.length - 1] - p[p.length - 2]) : -1`);
async function ensurePlaying(sel) {
  await ev(`if (!window.__pdOn) { window.__pdOn = 1; addEventListener('pointerdown', e => (window.__pd ||= []).push(e.timeStamp), true); } return 1`);
  await ev(`const v = $('${sel} video:not(.v-mvid)'); v.playbackRate = 1; if (v.paused) await v.play().catch(() => {}); v.currentTime = 20; await sleep(300); return 1`);
}

async function suite(label, sel, viewer) {
  console.log(`\n== ${label}`); SEC = label;
  const r = await rect(sel + ' video:not(.v-mvid)');
  const cx = r.x + r.w / 2, cy = r.y + r.h * 0.45, rx = r.x + r.w * 0.8, lx = r.x + r.w * 0.2;
  await ensurePlaying(sel);
  console.log('  (Diagnose)', await ev(`const e = document.elementFromPoint(${cx}, ${cy}); return JSON.stringify({ hit: e?.tagName + '.' + e?.className, videos: document.querySelectorAll('${sel} video').length, ctl: document.querySelectorAll('.vc-mid').length, boxes: document.querySelectorAll('#viewer .v-box').length })`));
  let s0 = await vstate(sel);
  ok('spielt beim Start', s0 && !s0.p, JSON.stringify(s0));
  // 1× tippen = Pause, nochmal = weiter
  if (SHOTS) { await tapAt(cx, cy); await sleep(touch ? 380 : 80); await shot(`${label}-pause`); await sleep(touch ? 70 : 370); }
  else { await tapAt(cx, cy); await sleep(450); }
  let s = await vstate(sel); ok('1× tippen hält an', s.p);
  await tapAt(cx, cy); await sleep(450);
  s = await vstate(sel); ok('1× tippen spielt weiter', !s.p);
  // 2× rechts = +10, drittes Tippen +10 dazu
  await sleep(500); s0 = await vstate(sel);
  await ev(`window.__pd = []; return 1`);
  await tapAt(rx, cy); await sleep(90); await tapAt(rx, cy); await sleep(150);
  s = await vstate(sel); ok('2× rechts = +10 s', s.t - s0.t > 9 && s.t - s0.t < 12, `${s0.t.toFixed(1)} → ${s.t.toFixed(1)}, Anzeige ${s.flash}, Abstand der Tipper ${await gap()} ms`);
  ok('Anzeige „+10 s“', s.flash.includes('+10 s'));
  await tapAt(rx, cy); await sleep(150);
  const s3 = await vstate(sel); ok('weiteres Tippen addiert (+20 s)', s3.t - s0.t > 19 && s3.t - s0.t < 22 && s3.flash.includes('+20 s'), `${s3.t.toFixed(1)}, ${s3.flash}`);
  ok('läuft nach Doppeltippen weiter', !s3.p);
  await sleep(1200);
  // 2× links = −10
  s0 = await vstate(sel);
  await ev(`window.__pd = []; return 1`);
  await tapAt(lx, cy); await sleep(90); await tapAt(lx, cy); await sleep(150);
  s = await vstate(sel); ok('2× links = −10 s', s0.t - s.t > 8 && s0.t - s.t < 11, `${s0.t.toFixed(1)} → ${s.t.toFixed(1)}, Anzeige ${s.flash}, Abstand der Tipper ${await gap()} ms`);
  ok('Anzeige „−10 s“', s.flash.includes('−10 s'));
  await sleep(1200);
  // lang drücken = 2×, danach 1× und spielt weiter
  await ev(`window.__pl = []; window.__plf = e => window.__pl.push(e.type + ':' + e.pointerType + ':' + (e.target?.tagName || '') + '.' + (e.target?.className || '').toString().slice(0, 20)); for (const t of ['pointerdown', 'pointermove', 'pointerup', 'pointercancel', 'lostpointercapture']) addEventListener(t, window.__plf, true); return 1`);
  const mid = await holdAt(cx, cy, 1100, async () => { const s = await vstate(sel); if (SHOTS) await shot(`${label}-2x`); return s; });
  const plog = await ev(`for (const t of ['pointerdown', 'pointermove', 'pointerup', 'pointercancel', 'lostpointercapture']) removeEventListener(t, window.__plf, true); return window.__pl.slice(0, 12).join(' | ')`);
  ok('lang drücken = 2×', mid.r === 2 && mid.fast, JSON.stringify({ r: mid.r, fast: mid.fast }) + (mid.r === 2 && mid.fast ? '' : ' Ereignisse: ' + plog));
  // 1.0 M21: „2×“ im Bild nahe der Oberkante (nicht im schwarzen Rand darüber; unter einer sichtbaren oberen Leiste)
  ok('„2×“ oben im Bild', mid.ft >= mid.pt - 1 && mid.ft < mid.pt + 90, `Anzeige ${Math.round(mid.ft)}, Bild ab ${Math.round(mid.pt)}`);
  await sleep(450);
  s = await vstate(sel); ok('loslassen = wieder 1×, spielt weiter', s.r === 1 && !s.p, JSON.stringify({ r: s.r, p: s.p }));
  // kurzes Ziehen (senkrecht 40 px) löst nichts aus
  s0 = await vstate(sel);
  await dragFrom(cx, cy, 0, 40, 6); await sleep(500);
  s = await vstate(sel); ok('Ziehen löst nichts aus', s.p === s0.p && Math.abs(s.t - s0.t) < 2, `p ${s0.p}→${s.p}, t ${s0.t.toFixed(1)}→${s.t.toFixed(1)}`);
  // Verlaufsbalken ziehen: springt, keine Pause
  const seekSel = await ev(`return $('${sel} .vc-seek') ? '${sel} .vc-seek' : ($('#viewer .vbv-seek') && !$('#viewer .vb-video').hidden ? '#viewer .vbv-seek' : '')`);
  if (seekSel) {
    await ev(`document.querySelector('${sel}')?.classList.remove('vc-off'); document.querySelector('#viewer')?.classList.remove('chrome-off'); return 1`);
    await sleep(300);
    const b = await rect(seekSel);
    s0 = await vstate(sel);
    await dragFrom(b.x + b.w * 0.2, b.y + b.h / 2, b.w * 0.5, 0, 6); await sleep(500);
    // gezogen bis 70 % des Balkens → etwa 70 % der Länge
    s = await vstate(sel); ok('Verlaufsbalken ziehen springt ohne Pause', !s.p && Math.abs(s.t - s.d * 0.7) < 4, `t ${s0.t.toFixed(1)}→${s.t.toFixed(1)} (Ziel ${(s.d * 0.7).toFixed(1)}), p ${s.p}`);
  } else ok('Verlaufsbalken vorhanden', false);
  // Tasten
  await ensurePlaying(sel);
  await key(' ', 'Space', 32); await sleep(200); s = await vstate(sel); ok('Leertaste hält an', s.p);
  await key('k', 'KeyK', 75); await sleep(200); s = await vstate(sel); ok('K spielt weiter', !s.p);
  s0 = await vstate(sel); await key('l', 'KeyL', 76); await sleep(200); s = await vstate(sel); ok('L = +10 s', s.t - s0.t > 9 && s.t - s0.t < 12);
  await sleep(900);
  s0 = await vstate(sel); await key('ArrowLeft', 'ArrowLeft', 37); await sleep(200); s = await vstate(sel); ok('← = −10 s', s0.t - s.t > 8 && s0.t - s.t < 11);
  await sleep(900);
  s0 = await vstate(sel); await key('j', 'KeyJ', 74); await sleep(200); s = await vstate(sel); ok('J = −10 s', s0.t - s.t > 8 && s0.t - s.t < 11);
  await sleep(900);
  s0 = await vstate(sel); await key('ArrowRight', 'ArrowRight', 39); await sleep(200); s = await vstate(sel); ok('→ = +10 s', s.t - s0.t > 9 && s.t - s0.t < 12);
  // Wischen waagrecht: nächstes Element, keine Video-Aktion
  if (viewer) {
    const before = await ev(`return document.querySelector('#viewer .v-count')?.textContent`);
    await dragFrom(cx + r.w * 0.25, cy, -r.w * 0.6, 0, 10); await sleep(900);
    const after = await ev(`return document.querySelector('#viewer .v-count')?.textContent`);
    ok('Wischen = nächstes Element', before !== after, `${before} → ${after}`);
  }
}

try {
  await connect();
  for (let k = 0; k < 60; k++) { if (await ev(`return typeof App !== 'undefined' && !!App.show && typeof Api !== 'undefined'`).catch(() => false)) break; await sleep(500); }
  await sleep(2000);
  console.log('Bibliothek:', await ev(`try { await Api.invoke('library_add', { path: ${JSON.stringify(lib)}, area: 'photos' }); await Api.invoke('index_start').catch(() => {}); return 'ok'; } catch (e) { return String(e); }`));
  // ruhig = 5 s hintereinander nicht am Einlesen (Vorschaubilder/Inhaltssuche bremsen sonst die Debug-Instanz)
  for (let k = 0, calm = 0; k < 180 && calm < 5; k++) { const st = await ev(`return await Api.invoke('index_status')`).catch(() => null); calm = k > 6 && st && !st.running ? calm + 1 : 0; await sleep(1000); }
  for (const mode of ['pc', 'mob']) {
    touch = mode === 'mob';
    if (touch) {
      await call('Emulation.setDeviceMetricsOverride', { width: 412, height: 860, deviceScaleFactor: 1, mobile: true });
      await call('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 5 });
      await ev(`window.__ufMobile ??= App.mobile; App.mobile = true; document.documentElement.classList.add('mobile', 'phone-app'); $('#v-files')?.classList.add('fm-phone'); return 1`);
    } else await call('Emulation.setDeviceMetricsOverride', { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
    // Betrachter: Video in der Mitte (zwei Bilder drumherum)
    const n = await ev(`App.show('photos'); await sleep(1500); const d = Timeline.current().data; const j = d.video.findIndex(Boolean); if (j < 0) return -1; Viewer.open(d, j); await sleep(2500); return j`);
    if (n < 0) { ok('Video in der Bibliothek', false); break; }
    await suite(`Betrachter ${mode}`, '#viewer .v-box[data-kind="video"]', true);
    await ev(`Viewer.close(); return 1`); await sleep(500);
    // Dateien-Ansicht
    await ev(`App.show('files'); await sleep(400); FileMan.go(${JSON.stringify(lib)}); await sleep(1800); const el = [...document.querySelectorAll('#fmBody .fm-item:not(.dir)')].find(x => /\\.mp4$/i.test(x.dataset.path)); el?.click(); await sleep(400); if (!ExtView.isOpen()) el?.dispatchEvent(new MouseEvent('dblclick', { bubbles: true })); await sleep(2500); return 1`);
    if (!await ev(`return !!document.querySelector('#extView video')`)) ok(`Dateien-Ansicht ${mode}: Video offen`, false);
    else await suite(`Dateien-Ansicht ${mode}`, '#extView .xv-vwrap', false);
    await key('Escape', 'Escape', 27); await sleep(400);
    if (touch) {
      await ev(`App.mobile = window.__ufMobile; document.documentElement.classList.remove('mobile', 'phone-app'); $('#v-files')?.classList.remove('fm-phone'); return 1`);
      await call('Emulation.setTouchEmulationEnabled', { enabled: false });
    }
  }
} catch (e) { ok('Ablauf', false, String(e)); }
const bad = results.filter(r => !r.ok);
console.log(`\n== ${results.length - bad.length}/${results.length} OK`);
fs.writeFileSync(path.join(OUT, 'ergebnis.json'), JSON.stringify(results, null, 2));
ws?.close();
kill();
process.exit(bad.length ? 1 : 0);
