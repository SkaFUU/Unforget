// Bilder für die Website-Seite „Anleitung“ (store/web-src/build.mjs → anleitung.html / guide.html). Nur Testdaten
// (%LOCALAPPDATA%\uf-testdaten\fotos: künstliche Bilder mit Ziffern), erfundene Benutzer, nur hell.
//   node tools/play-shots/guideshot.mjs <ausordner> [nur=name,name] [sprachen=de,en]
// Startet eigene Instanzen (Server-exe + Edge headless, PC-App mit eigenem Datenordner) und beendet nur diese.
// Ausgabe: <aus>/<lang>/g-<name>-hell.webp|.jpg – PC/Server 1280×800, Handy 648×1440 (432×960 @1,5).
// Pfade mit Benutzernamen werden ausgeblendet; ist danach noch einer sichtbar, bricht das Script ab.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/(\w:)/, '$1')), '../..');
const [outArg, onlyArg, langsArg] = process.argv.slice(2);
if (!outArg) { console.error('node guideshot.mjs <ausordner> [nur] [sprachen]'); process.exit(2); }
const OUT = path.resolve(outArg);
const ONLY = onlyArg && onlyArg !== '-' ? onlyArg.split(',') : null;
const LANGS = (langsArg || 'de,en').split(',');
const want = n => !ONLY || ONLY.includes(n);
const sleep = ms => new Promise(r => setTimeout(r, ms));
const W = path.join(process.env.LOCALAPPDATA, 'uf-anleitung');
const SRC = path.join(process.env.LOCALAPPDATA, 'uf-testdaten', 'fotos', 'Kamera');
const EDGE = ['C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', 'C:/Program Files/Microsoft/Edge/Application/msedge.exe'].find(p => fs.existsSync(p));
const SRV_EXE = path.join(ROOT, 'src-tauri', 'target', 'release', 'unforget-server.exe');
const PC_EXE = path.join(ROOT, 'src-tauri', 'target', 'release', 'unforget.exe');
const P = { srv: 8197, edge: 9271, pc: 9281, sync: 47981 };
const kids = [];
const stopAll = () => { for (const k of kids) { try { execFileSync('taskkill', ['/T', '/F', '/PID', String(k.pid)], { stdio: 'ignore' }); } catch { /* weg */ } } };
process.on('exit', stopAll);
process.on('SIGINT', () => process.exit(1));

// ---------------------------------------------------------------- Testdaten
fs.rmSync(W, { recursive: true, force: true });
const fotos = path.join(W, 'Fotos');
{
  const kam = path.join(fotos, 'Kamera'), dl = path.join(fotos, 'Download');
  fs.mkdirSync(kam, { recursive: true }); fs.mkdirSync(dl, { recursive: true });
  const jpgs = fs.readdirSync(SRC).filter(n => /\.jpe?g$/i.test(n)).sort();
  if (jpgs.length < 20) throw new Error('Testdaten fehlen: ' + SRC);
  for (const n of jpgs.slice(0, 40)) fs.copyFileSync(path.join(SRC, n), path.join(kam, n));
  for (const n of jpgs.slice(0, 4)) fs.copyFileSync(path.join(SRC, n), path.join(dl, n));   // Doppelte Dateien
}
fs.mkdirSync(path.join(W, 'Familie'), { recursive: true });

// ---------------------------------------------------------------- CDP
async function list(port) { return (await fetch(`http://127.0.0.1:${port}/json`)).json(); }
async function waitPage(port, ms = 90000) {
  const end = Date.now() + ms;
  while (Date.now() < end) { try { const p = (await list(port)).find(t => t.type === 'page' && !/devtools:/.test(t.url)); if (p) return p; } catch { /* noch nicht */ } await sleep(500); }
  throw new Error('keine Seite auf ' + port);
}
async function open(port) {
  const t = await waitPage(port);
  const ws = new WebSocket(t.webSocketDebuggerUrl);
  await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
  let id = 0; const wait = new Map();
  ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && wait.has(d.id)) { wait.get(d.id)(d); wait.delete(d.id); } };
  const call = (method, params = {}) => new Promise(res => { const my = ++id; wait.set(my, d => res(d.result ?? { error: d.error })); ws.send(JSON.stringify({ id: my, method, params })); });
  const ev = async js => {
    const r = await call('Runtime.evaluate', { expression: `(async () => { const sleep = ms => new Promise(r => setTimeout(r, ms)); const $ = s => document.querySelector(s), $$ = s => [...document.querySelectorAll(s)]; ${js} })()`, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
    return r.result?.value;
  };
  return { call, ev, close: () => ws.close() };
}

// Benutzername des PCs (nie fest im Code): Pfade damit erkennen und ausblenden
const UN = (await import('node:os')).userInfo().username.replace(/[^\w.-]/g, '') || 'x';
// Pfade mit Benutzernamen ausblenden (Blatt-Elemente), danach prüfen
const TIDY = `for (const el of $$('body *')) { if (el.children.length === 0 && /[A-Z]:\\\\|AppData|${UN}|uf-anleitung/i.test(el.textContent)) el.style.visibility = 'hidden'; }
  const bad = [...document.querySelectorAll('body *')].filter(e => e.getClientRects().length && getComputedStyle(e).visibility !== 'hidden' && [...e.childNodes].some(n => n.nodeType === 3 && /[A-Z]:\\\\|AppData|${UN}|uf-anleitung/i.test(n.nodeValue)));
  return bad.length ? 'PFAD SICHTBAR: ' + bad[0].textContent.slice(0, 80) : 'sauber';`;
async function shot(pg, lang, name) {
  const t = await pg.ev(TIDY);
  if (t !== 'sauber') throw new Error(`${lang} ${name}: ${t}`);
  await sleep(300);
  fs.mkdirSync(path.join(OUT, lang), { recursive: true });
  for (const [fmt, q] of [['webp', 80], ['jpeg', 82]]) {
    const s = await pg.call('Page.captureScreenshot', { format: fmt, quality: q });
    fs.writeFileSync(path.join(OUT, lang, `g-${name}-hell.${fmt === 'jpeg' ? 'jpg' : 'webp'}`), Buffer.from(s.data, 'base64'));
  }
  console.log(lang, name, t);
}
const DESK = { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false };
const PHONE = { width: 432, height: 960, deviceScaleFactor: 1.5, mobile: true };

// ---------------------------------------------------------------- Server
async function server() {
  const data = path.join(W, 'srv-data'); fs.mkdirSync(data, { recursive: true });
  fs.writeFileSync(path.join(data, 'update.json'), JSON.stringify({ check: false }));
  const p = spawn(SRV_EXE, ['--data', data, '--listen', `127.0.0.1:${P.srv}`], { stdio: ['ignore', 'pipe', 'pipe'] }); kids.push(p);
  let out = ''; p.stdout.on('data', d => out += d); p.stderr.on('data', d => out += d);
  for (let i = 0; i < 80 && !/Einrichtungs-Code: [A-Z0-9]+/.test(out); i++) await sleep(250);
  const code = out.match(/Einrichtungs-Code: ([A-Z0-9]+)/)?.[1];
  if (!code) throw new Error('Server startet nicht: ' + out.slice(-400));
  const e = spawn(EDGE, ['--headless=new', `--remote-debugging-port=${P.edge}`, `--user-data-dir=${path.join(W, 'edge')}`, '--window-size=1280,800', '--hide-scrollbars', '--lang=de-DE', '--force-color-profile=srgb', 'about:blank'], { stdio: 'ignore' }); kids.push(e);
  const pg = await open(P.edge);
  const base = `http://127.0.0.1:${P.srv}`;
  await pg.call('Emulation.setDeviceMetricsOverride', DESK);
  await pg.call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'light' }] });
  // 1) Erste Einrichtung (Anmeldeseite mit Einrichtungs-Code), Felder beispielhaft ausgefüllt (Code erfunden)
  for (const lang of LANGS) {
    if (!want('server')) break;
    await pg.call('Page.navigate', { url: base + '/login' }); await sleep(1500);
    await pg.ev(`$('.lang button[data-l=${lang}]')?.click(); await sleep(300); const c = $('input[name=code]'), u = $('input[name=user]'); if (c) c.value = 'K7M2Q9'; if (u) u.value = 'Anna'; document.activeElement?.blur(); return 1`);
    await shot(pg, lang, 'server');
  }
  // anmelden (legt den Verwalter an), Bibliothek, Benutzer, Freigabe mit Rechten
  await pg.call('Page.navigate', { url: base + '/login' }); await sleep(1200);
  const st = await pg.ev(`const r = await fetch('login', { method: 'POST', body: new URLSearchParams({ code: '${code}', user: 'Anna', pass: 'anleitung-4711' }), redirect: 'manual', credentials: 'same-origin' }); return r.status`);
  console.log('Anmeldung', st);
  await pg.call('Page.navigate', { url: base + '/' }); await sleep(3500);
  const api = (url, body) => pg.ev(`const r = await fetch('${url}', { method: 'POST', credentials: 'same-origin', headers: { 'content-type': 'application/json' }, body: JSON.stringify(${JSON.stringify(body)}) }); return r.ok ? await r.json() : 'Fehler ' + r.status + ' ' + await r.text()`);
  console.log('Bibliothek', await pg.ev(`try { await Api.invoke('library_add', { path: ${JSON.stringify(fotos)}, area: 'photos' }); await Api.invoke('index_start'); return 'ok'; } catch (e) { return String(e); }`));
  for (const u of ['Ben', 'Oma']) console.log('Benutzer', u, typeof (await api('api/account', { op: 'create', user: u, pass: 'anleitung-4711', role: 'member', sharePath: '', own: false })) === 'string' ? 'Fehler' : 'ok');
  const fam = path.join(W, 'Familie');
  let d = await api('api/nas', { op: 'save', id: null, personal: null, name: 'Familie', path: fam, show: true, trash: true, net: true });
  if (typeof d === 'string') throw new Error(d);
  d = await api('api/nas', { op: 'list' });
  const sh = d.shares.find(s => s.name === 'Familie');
  for (const a of d.accounts) await api('api/nas', { op: 'right', id: sh.id, account: a.id, level: a.user === 'Oma' ? 1 : 2 });
  // einlesen lassen
  for (let i = 0, calm = 0; i < 120 && calm < 3; i++) { const s = await pg.ev(`return await Api.invoke('index_status')`).catch(() => null); calm = s && !s.running ? calm + 1 : 0; await sleep(1000); }
  for (const lang of LANGS) {
    await pg.ev(`App.setLang('${lang}'); await sleep(800); Theme.set('light'); return 1`);
    await pg.call('Page.reload'); await sleep(3500);
    await pg.ev(`Theme.set('light'); return 1`);
    if (want('freigaben')) {
      // Samba-Karte und „Bibliotheksordner anbieten“ zeigen Windows-Eigenheiten der Test-exe → aus dem Bild
      await pg.ev(`App.show('shares'); await sleep(2500); for (const c of $$('#shBody > .card')) if (!c.classList.contains('nas-share')) c.style.display = 'none'; for (const x of $$('.nas-share .hint')) if (/frei|free|belegt|used/.test(x.textContent)) x.style.display = 'none'; return 1`);
      await shot(pg, lang, 'freigaben');
    }
    if (want('benutzer')) { await pg.ev(`App.show('users'); await sleep(2000); return 1`); await shot(pg, lang, 'benutzer'); }
    if (want('doppelt')) { await pg.ev(`Tools.open('dups'); await sleep(3000); return 1`); await shot(pg, lang, 'doppelt'); }
    if (want('update')) { await pg.ev(`App.show('settings'); await SettingsView.open('about'); await sleep(1800); return 1`); await shot(pg, lang, 'update'); await pg.ev(`SettingsView.back(); return 1`); }
    if (want('hilfe')) { await pg.ev(`Report.open(); await sleep(1500); for (const p of $$('.ask-back pre, .ask-back textarea[readonly]')) { const k = 'value' in p && p.tagName === 'TEXTAREA' ? 'value' : 'textContent'; p[k] = p[k].replace(/^System: .*\\n/m, ''); } return 1`); /* Windows-Build des Test-PCs nicht im Bild */ await shot(pg, lang, 'hilfe'); await pg.ev(`for (const b of $$('.ask-back')) b.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); await sleep(300); $$('.ask-back').forEach(x => x.remove()); return 1`); }
  }
  pg.close();
}

// ---------------------------------------------------------------- PC-App
async function pc() {
  const data = path.join(W, 'pc-data'); fs.mkdirSync(data, { recursive: true });
  const env = { ...process.env, UNFORGET_DATA: data, UNFORGET_VIEW: 'photos', UNFORGET_TEST_NOFOCUS: '1', UNFORGET_SYNC_BIND: '127.0.0.1:' + P.sync,
    WEBVIEW2_USER_DATA_FOLDER: path.join(data, 'wv2'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${P.pc} --disable-features=CalculateNativeWinOcclusion --disable-backgrounding-occluded-windows` };
  const p = spawn(PC_EXE, [], { env, stdio: 'ignore' }); kids.push(p);
  const pg = await open(P.pc);
  for (let i = 0; i < 60; i++) { if (await pg.ev(`return typeof App !== 'undefined' && !!App.show && typeof Api !== 'undefined'`).catch(() => false)) break; await sleep(500); }
  await sleep(2500);
  // Update-Frage beim ersten Start nicht im Bild; nichts nach außen
  await pg.ev(`App.settings.updateAsked = true; for (const b of $$('.ask-back')) b.remove(); return 1`);
  for (const lang of LANGS) {
    await pg.ev(`App.setLang('${lang}'); await sleep(800); Theme.set('light'); return 1`);
    if (want('start')) {
      await pg.call('Emulation.setDeviceMetricsOverride', DESK);
      await pg.ev(`$$('.ask-back').forEach(x => x.remove()); App.show('photos'); await sleep(1500); return 1`);
      await shot(pg, lang, 'start');
    }
    if (want('netz')) {
      // Handy-Ansicht (wie webshot.mjs): Dateien → „Netzlaufwerk hinzufügen …“, Beispielwerte erfunden
      await pg.call('Emulation.setDeviceMetricsOverride', PHONE);
      await pg.ev(`App.mobile = true; document.documentElement.classList.add('mobile', 'phone-app'); $('#v-files')?.classList.add('fm-phone'); App.show('files'); await sleep(2500);
        try { FileMan.home?.(); } catch {} await sleep(800); $('#fmNetAdd')?.click(); await sleep(800);
        const f = $('.nd-form'); if (!f) return 'kein Dialog';
        const ins = [...f.querySelectorAll('input')]; const v = ['192.168.1.10', 'Familie', 'anna', '', 'NAS Familie']; ins.forEach((x, i) => { if (v[i] != null && x.type !== 'password') x.value = v[i]; }); document.activeElement?.blur(); return 'ok'`).then(r => console.log('Netzlaufwerk-Dialog', r));
      await shot(pg, lang, 'netz');
      await pg.ev(`$$('.ask-back').forEach(x => x.remove()); App.mobile = false; document.documentElement.classList.remove('mobile', 'phone-app'); $('#v-files')?.classList.remove('fm-phone'); return 1`);
    }
  }
  await pg.call('Emulation.clearDeviceMetricsOverride');
  pg.close();
}

try {
  if (['server', 'freigaben', 'benutzer', 'doppelt', 'update', 'hilfe'].some(want)) await server();
  if (['start', 'netz'].some(want)) await pc();
} finally { stopAll(); await sleep(1500); try { fs.rmSync(W, { recursive: true, force: true }); } catch (e) { console.log('Aufräumen später: ' + W); } }
