// Produktbild aus den webshot-Bildern zusammensetzen: <dir>/<lang>/hero-<hell|dunkel>.webp (transparent) und .jpg (Hintergrund).
//   node hero.mjs <dir>       (Bilder d-fotos / p-fotos aus webshot.mjs, Edge headless)
import fs from 'node:fs'; import os from 'node:os'; import path from 'node:path'; import { spawn } from 'node:child_process';
const dir = path.resolve(process.argv[2]);
const here = path.dirname(new URL(import.meta.url).pathname.replace(/^\/(\w:)/, '$1'));
const url = p => 'file:///' + p.replaceAll('\\', '/');
const sleep = ms => new Promise(r => setTimeout(r, ms));
const prof = fs.mkdtempSync(path.join(os.tmpdir(), 'uf-hero-'));
const br = spawn('C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', ['--headless=new', '--remote-debugging-port=9274', `--user-data-dir=${prof}`, '--hide-scrollbars', '--allow-file-access-from-files', 'about:blank'], { stdio: 'ignore' });
let t; for (let i = 0; i < 60 && !t; i++) { await sleep(500); try { t = (await (await fetch('http://127.0.0.1:9274/json')).json()).find(x => x.type === 'page'); } catch {} }
const ws = new WebSocket(t.webSocketDebuggerUrl); await new Promise(r => ws.onopen = r);
let id = 0; const call = (m, p) => new Promise(res => { const my = ++id; const h = e => { const d = JSON.parse(e.data); if (d.id === my) { ws.removeEventListener('message', h); res(d.result); } }; ws.addEventListener('message', h); ws.send(JSON.stringify({ id: my, method: m, params: p })); });
await call('Emulation.setDeviceMetricsOverride', { width: 1600, height: 1000, deviceScaleFactor: 1, mobile: false });
for (const lang of ['de', 'en']) for (const th of ['hell', 'dunkel']) {
  const pc = path.join(dir, lang, `d-fotos-${th}.webp`), ph = path.join(dir, lang, `p-fotos-${th}.webp`);
  for (const [bg, fmt, ext, q] of [[0, 'webp', 'webp', 80], [1, 'jpeg', 'jpg', 82]]) {
    await call('Emulation.setDefaultBackgroundColorOverride', bg ? {} : { color: { r: 0, g: 0, b: 0, a: 0 } });
    await call('Page.navigate', { url: url(path.join(here, 'hero.html')) + `?pc=${encodeURIComponent(url(pc))}&phone=${encodeURIComponent(url(ph))}&bg=${bg}&dark=${th === 'dunkel' ? 1 : 0}` });
    await sleep(1500);
    const s = await call('Page.captureScreenshot', { format: fmt, quality: q });
    fs.writeFileSync(path.join(dir, lang, `hero-${th}.${ext}`), Buffer.from(s.data, 'base64'));
    console.log(lang, th, ext, Math.round(Buffer.from(s.data, 'base64').length / 1024) + ' KB');
  }
}
ws.close(); br.kill();
