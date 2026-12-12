// 0.4 Abschnitt 7: Ordnerleiste in „Fotos“ am PC (PC-Testinstanz CDP 9224, nur Testdaten). Erwartet eine Bibliothek
// wie ein Sicherungsordner: <lib>/Pixel/Kamera, <lib>/Pixel/Screenshots, <lib>/Nokia/DCIM/Camera,
// <lib>/Pixel/WhatsApp/Media/WhatsApp Images, <lib>/Urlaub.
//   node tools/ui-check/folders-bar.mjs --lib <Ordner> [--shots <ordner>] [--theme light|dark]
import fs from 'node:fs';
import path from 'node:path';
const args = process.argv.slice(2);
const opt = (n, d) => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : d; };
const lib = opt('--lib'), shots = opt('--shots'), theme = opt('--theme', 'light');
let fails = 0;
const check = (ok, what, info = '') => { if (!ok) fails++; console.log(`${ok ? 'OK    ' : 'FEHLER'} ${what}${info ? ' – ' + info : ''}`); };
const list = await (await fetch('http://127.0.0.1:9224/json')).json();
const page = list.find(t => t.type === 'page' && !/devtools:|^https?:\/\/127\.0\.0\.1:8/.test(t.url));
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise(r => ws.onopen = r);
let id = 0; const waiting = new Map(); const errors = [];
ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && waiting.has(d.id)) { waiting.get(d.id)(d.result ?? d); waiting.delete(d.id); } if (d.method === 'Runtime.exceptionThrown') errors.push(d.params.exceptionDetails.exception?.description || d.params.exceptionDetails.text); };
const call = (method, params) => new Promise(res => { const my = ++id; waiting.set(my, res); ws.send(JSON.stringify({ id: my, method, params })); });
const ev = async e => { const r = await call('Runtime.evaluate', { expression: `(async () => { const sleep = ms => new Promise(r => setTimeout(r, ms)); const $$ = s => [...document.querySelectorAll(s)]; ${e} })()`, awaitPromise: true, returnByValue: true }); if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text); return r.result?.value; };
const sleep = ms => new Promise(r => setTimeout(r, ms));
const shot = async n => { if (!shots) return; fs.mkdirSync(shots, { recursive: true }); const s = await call('Page.captureScreenshot', { format: 'png' }); fs.writeFileSync(path.join(shots, `ordnerleiste-${theme}-${n}.png`), Buffer.from(s.data, 'base64')); };
await call('Runtime.enable');
await call('Emulation.setDeviceMetricsOverride', { width: 1300, height: 860, deviceScaleFactor: 1, mobile: false });
await ev(`await Api.invoke('library_add', { path: ${JSON.stringify(lib)} }).catch(() => 0); I18n.setLang('de'); Theme.set('${theme}'); return 1`);
for (let i = 0; i < 120; i++) { const st = await ev(`return await Api.invoke('index_status')`); const tl = await ev(`return (await Api.invoke('timeline', {})).ids.length`); if (!st.running && tl >= 8) break; await sleep(1000); }
await call('Page.reload', {});
await sleep(6000);
await ev(`App.show('photos'); await sleep(2500); return 1`);
const chips = () => ev(`return $$('#pfBar .chip').map(c => c.innerText.trim())`);
const count = () => ev(`await sleep(1500); return Timeline.current().data.ids.length`);
let c = await chips();
check(['Alle', 'Kamera', 'Screenshots', 'WhatsApp'].every(x => c.includes(x)) && !c.includes('Favoriten'), 'Leiste am PC mit Kamera/Screenshots/WhatsApp (Favoriten in der Filterleiste)', c.join(' · '));
const all = await count();
await ev(`$$('#pfBar .chip').find(c => c.innerText.trim() === 'Kamera').click(); return 1`);
const cam = await count();
check(cam === 3, 'Kamera = beide Handys zusammen', `${cam}`);
await shot('kamera');
await ev(`$$('#pfBar .chip').find(c => c.innerText.trim() === 'Screenshots').click(); return 1`);
const shot2 = await count();
check(shot2 === 2, 'Screenshots', `${shot2}`);
await ev(`$$('#pfBar .chip').find(c => c.innerText.trim() === 'Alle').click(); return 1`);
// Screenshots in „Alle“ ausblenden (über das Menü der Chip)
await ev(`const c = $$('#pfBar .chip').find(c => c.innerText.trim() === 'Screenshots'); c.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true })); await sleep(300);
  [...document.querySelectorAll('.menu button, [role=menu] button, .umenu button')].find(b => /ausblenden/.test(b.innerText))?.click(); return 1`);
const hid = await count();
check(hid === all - 2, '„In ‚Alle‘ ausblenden“: Screenshots fehlen in „Alle“', `${hid} von ${all}`);
c = await chips();
check(c.some(x => /ausgeblendet/.test(x)), 'Leiste zeigt „Alle (1 ausgeblendet)“', c[0]);
await ev(`$$('#pfBar .chip').find(c => c.innerText.trim() === 'Screenshots').click(); return 1`);
check((await count()) === 2, 'gewählt bleibt der ausgeblendete Ordner sichtbar');
await shot('ausgeblendet');
// Leiste anpassen
await ev(`$$('#pfBar .chip').find(c => c.innerText.trim() === '⋯').click(); await sleep(1500); return 1`);
const rows = await ev(`return $$('.pf-table tbody tr').map(r => r.innerText.split('\\n')[0])`);
check(rows.length >= 5, 'Leiste anpassen: Einträge', rows.join(' | '));
await shot('anpassen');
await ev(`document.querySelector('.ask-back button.primary, .ask-back button')?.click(); await sleep(300); return 1`);
// wieder zeigen, „Alle“
await ev(`const c = $$('#pfBar .chip').find(c => c.innerText.trim() === 'Screenshots'); c.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true })); await sleep(300);
  [...document.querySelectorAll('.menu button, [role=menu] button, .umenu button')].find(b => /wieder zeigen/.test(b.innerText))?.click(); await sleep(300);
  $$('#pfBar .chip')[0].click(); return 1`);
check((await count()) === all, 'wieder gezeigt: „Alle“ komplett', `${all}`);
// Hinweis per Tastatur (Tab auf ein Element mit title); das Testfenster hat keinen Fokus -> Fokus nachstellen
await call('Emulation.setFocusEmulationEnabled', { enabled: true });
const tip = await ev(`const b = document.querySelector('#nav [data-view="photos"]'); b.setAttribute('title', 'Prüfhinweis'); window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab' })); b.focus(); await sleep(200); const t = document.getElementById('uiTip')?.innerText || ''; b.blur(); b.removeAttribute('title'); return t`);
check(tip === 'Prüfhinweis', 'Hinweis erscheint per Tastatur (Fokus)', tip);
console.log(errors.length ? 'JS-Fehler: ' + errors.join(' | ') : 'keine JS-Fehler');
if (errors.length) fails++;
console.log(`== ${fails ? fails + ' FEHLER' : 'alles OK'}`);
ws.close();
process.exit(fails ? 1 : 0);
