// Testbilder mit bekanntem Text für „Text“ im Betrachter (0.4.2) – nur erzeugte Bilder, keine echten Fotos.
//   node tools/test-text/make.mjs <ausgabeordner>
// Rendert je Fall eine Seite in Edge ohne Fenster (CDP), speichert sie als JPEG (wie ein Handyfoto) und schreibt
// cases.json: [{ file, truth, rect (Textbereich, relativ zum angezeigten Bild), whole (auch ganzes Bild messen) }].
// Fall „exif6“: Pixel um 90° gegen den Uhrzeigersinn gedreht gespeichert + EXIF Orientation 6 → angezeigt aufrecht.
import fs from 'node:fs';
import path from 'node:path';
import { spawn } from 'node:child_process';

const out = path.resolve(process.argv[2] || 'test-text');
fs.mkdirSync(out, { recursive: true });
const sleep = ms => new Promise(r => setTimeout(r, ms));

const TEXT = {
  bon: ['BÄCKEREI SONNENSCHEIN', 'Roggenbrot 3,49', 'Kürbiskernweckerl 2x 0,89 1,78', 'Summe EUR 5,27', 'Bar 10,00', 'Rückgeld 4,73'],
  brief: ['Sehr geehrte Frau Müller,', 'die Größe der Fußbodenfläche beträgt 23,5 Quadratmeter.', 'Bitte überweisen Sie bis zum 15. Jänner.', 'Mit freundlichen Grüßen', 'Jörg Weiß'],
  kontakt: ['E-Mail: anna.beispiel@test-hof.at', 'Telefon: +43 664 123 45 67', 'IBAN: AT61 1904 3002 3457 3201', 'Rechnung Nr. 2026-0417 vom 12.03.2026'],
};
// Hintergrund wie ein Tisch (Holzmaserung aus Verläufen), Zettel mit leichtem Schatten
const BG = 'background:#8a6a4a repeating-linear-gradient(87deg,#7d5f41 0 7px,#94714f 7px 19px,#856546 19px 23px)';
const page = (lines, { font = 44, family = 'Consolas, monospace', paper = '#fbfaf5', ink = '#1d1d1f', transform = '', pad = 60, w = 2000, h = 1500, rot = 0, filter = '', shade = false } = {}) => `<!doctype html><meta charset="utf-8">
<style>html,body{margin:0;width:${w}px;height:${h}px;overflow:hidden;${BG}}
#wrap{position:absolute;inset:0;display:flex;align-items:center;justify-content:center;${rot ? `transform:rotate(${rot}deg);` : ''}${filter ? `filter:${filter};` : ''}}
#card{position:relative;background:${paper};color:${ink};padding:${pad}px;font:${font}px/1.45 ${family};box-shadow:0 18px 40px rgba(0,0,0,.45);transform:${transform};border-radius:4px}
${shade ? '#card::after{content:"";position:absolute;inset:0;background:linear-gradient(110deg,rgba(0,0,0,0) 30%,rgba(40,30,20,.55) 100%)}' : ''}
#card div{white-space:pre}</style><div id="wrap"><div id="card">${lines.map(l => `<div>${l.replace(/&/g, '&amp;').replace(/</g, '&lt;')}</div>`).join('')}</div></div>`;

const CASES = [
  { id: 'bon', lines: TEXT.bon, o: { font: 46 }, whole: true },
  { id: 'brief', lines: TEXT.brief, o: { font: 40, family: 'Georgia, serif' }, whole: true },
  { id: 'kontakt', lines: TEXT.kontakt, o: { font: 40, family: 'Arial, sans-serif' }, whole: false },
  { id: 'schraeg', lines: TEXT.brief, o: { font: 40, family: 'Georgia, serif', transform: 'perspective(1400px) rotateX(16deg) rotateY(-10deg) rotateZ(-7deg)' }, whole: true },
  { id: 'klein', lines: TEXT.kontakt, o: { font: 14, family: 'Arial, sans-serif', pad: 24, w: 3000, h: 2250 }, whole: false },
  { id: 'exif6', lines: TEXT.bon, o: { font: 46, w: 1500, h: 2000, rot: 0 }, whole: true, exif6: true },
  // schwerer: unscharf + starke Kompression, schlecht beleuchtet, winzige Schrift
  { id: 'unscharf', lines: TEXT.kontakt, o: { font: 30, family: 'Arial, sans-serif', filter: 'blur(1.6px)' }, whole: true, q: 45 },
  { id: 'dunkel', lines: TEXT.bon, o: { font: 38, paper: '#cfc6b4', ink: '#5d564c', shade: true, transform: 'rotateZ(3deg)' }, whole: true, q: 70 },
  { id: 'winzig', lines: TEXT.brief, o: { font: 10, family: 'Georgia, serif', pad: 16, w: 3000, h: 2250 }, whole: false },
  // absichtlich jenseits der Grenze: 7 px, unscharf, stark komprimiert
  { id: 'grenze', lines: TEXT.kontakt, o: { font: 7, family: 'Arial, sans-serif', pad: 12, w: 3000, h: 2250, filter: 'blur(0.7px)' }, whole: false, q: 40 },
];

// Edge ohne Fenster über CDP
const prof = path.join(out, '.edge');
const br = spawn('C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', ['--headless=new', '--remote-debugging-port=9279', `--user-data-dir=${prof}`, '--hide-scrollbars', 'about:blank'], { stdio: 'ignore' });
let t; for (let i = 0; i < 60 && !t; i++) { await sleep(500); try { t = (await (await fetch('http://127.0.0.1:9279/json')).json()).find(x => x.type === 'page'); } catch {} }
const ws = new WebSocket(t.webSocketDebuggerUrl); await new Promise(r => ws.onopen = r);
let id = 0; const call = (m, p = {}) => new Promise(res => { const my = ++id; const hh = e => { const d = JSON.parse(e.data); if (d.id === my) { ws.removeEventListener('message', hh); res(d.result ?? d); } }; ws.addEventListener('message', hh); ws.send(JSON.stringify({ id: my, method: m, params: p })); });

// EXIF (APP1) mit nur Orientation einfügen
function withOrientation(jpg, o) {
  const tiff = Buffer.from([0x4d, 0x4d, 0x00, 0x2a, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, o, 0, 0, 0, 0, 0, 0, 0, 0]);
  const body = Buffer.concat([Buffer.from('Exif\0\0', 'binary'), tiff]);
  const app1 = Buffer.concat([Buffer.from([0xff, 0xe1, (body.length + 2) >> 8, (body.length + 2) & 255]), body]);
  return Buffer.concat([jpg.subarray(0, 2), app1, jpg.subarray(2)]);
}

const cases = [];
for (const c of CASES) {
  // exif6: aufrecht rendern (Hochformat), Pixel danach gedreht speichern – dafür das Hochformat quer rendern:
  // Breite/Höhe tauschen und den Inhalt um -90° drehen; angezeigt (Orientation 6 = 90° im Uhrzeigersinn) ist es aufrecht
  const o = c.exif6 ? { ...c.o, w: c.o.h, h: c.o.w, rot: -90 } : c.o;
  const html = path.join(out, `${c.id}.html`);
  fs.writeFileSync(html, page(c.lines, o));
  await call('Emulation.setDeviceMetricsOverride', { width: o.w || 2000, height: o.h || 1500, deviceScaleFactor: 1, mobile: false });
  await call('Page.navigate', { url: 'file:///' + html.replaceAll('\\', '/') });
  await sleep(900);
  const r = (await call('Runtime.evaluate', { expression: `JSON.stringify((() => { const b = document.getElementById('card').getBoundingClientRect(); return [b.left, b.top, b.width, b.height]; })())`, returnByValue: true })).result.value;
  let [x, y, w, h] = JSON.parse(r);
  const W = o.w || 2000, H = o.h || 1500;
  const s = await call('Page.captureScreenshot', { format: 'jpeg', quality: c.q || 85 });
  let jpg = Buffer.from(s.data, 'base64');
  let rect = [x / W, y / H, w / W, h / H];
  if (c.exif6) {
    jpg = withOrientation(jpg, 6);
    // gespeichert quer (W×H), angezeigt um 90° im Uhrzeigersinn gedreht: (x, y) -> (H - y - h, x)
    rect = [(H - y - h) / H, x / W, h / H, w / W];
  }
  // etwas Rand um den Text (wie ein von Hand gezogener Rahmen)
  const m = 0.01;
  rect = [Math.max(0, rect[0] - m), Math.max(0, rect[1] - m), Math.min(1, rect[2] + 2 * m), Math.min(1, rect[3] + 2 * m)];
  const file = `${c.id}.jpg`;
  fs.writeFileSync(path.join(out, file), jpg);
  fs.rmSync(html);
  cases.push({ file, truth: c.lines.join('\n'), rect: rect.map(v => +v.toFixed(4)), whole: c.whole });
  console.log(file, (jpg.length / 1024).toFixed(0) + ' KB', rect.map(v => v.toFixed(3)).join(' '));
}
fs.writeFileSync(path.join(out, 'cases.json'), JSON.stringify(cases, null, 1));
ws.close(); br.kill();
await sleep(500);
fs.rmSync(prof, { recursive: true, force: true });
