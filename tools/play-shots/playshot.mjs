// Store-Screenshots aus der eigenen PC-Testinstanz (CDP 9224) im Handy-Layout, 1080x2400 (432x960 @2.5), hell.
// Ab 0.4.0 nach den fünf Blöcken: Galerie (1–3), Dokumente (4), Dateien und Speicher (5–6), Sichern (7), Privat (8).
// Testbibliothek: Fotos (NASA, ohne Personen, eines als bewegtes Foto *.MP.jpg), Dokumente (Fixtures), Dateien mit
// Notizen/Packliste.txt bzw. „Packing list.txt“ (siehe README.md).
//   node playshot.mjs <ausordner> <lang de|en> [nur=name,name]
import fs from 'node:fs';
import path from 'node:path';
const [outDir, lang, only] = process.argv.slice(2);
fs.mkdirSync(outDir, { recursive: true });
const list = await (await fetch('http://127.0.0.1:9224/json')).json();
const page = list.find(t => t.type === 'page' && !/devtools:/.test(t.url)) || list[0];
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise(r => ws.onopen = r);
let id = 0;
const call = (method, params) => new Promise(res => {
  const my = ++id;
  const h = m => { const d = JSON.parse(m.data); if (d.id === my) { ws.removeEventListener('message', h); res(d.result); } };
  ws.addEventListener('message', h);
  ws.send(JSON.stringify({ id: my, method, params }));
});
const ev = async e => {
  const r = await call('Runtime.evaluate', { expression: `(async () => { const sleep = ms => new Promise(r => setTimeout(r, ms)); const LANG = '${lang}';
    const $ = s => document.querySelector(s), $$ = s => [...document.querySelectorAll(s)];
    const byText = (sel, re) => [...document.querySelectorAll(sel)].find(el => re.test(el.textContent) && el.offsetParent !== null);
    ${e} })()`, awaitPromise: true, returnByValue: true });
  return r.exceptionDetails?.exception?.description || r.result?.value;
};
await call('Emulation.setDeviceMetricsOverride', { width: 432, height: 960, deviceScaleFactor: 2.5, mobile: true });
// Sprache setzen und neu laden, damit auch schon gerechnete Texte (Zaehler) in der Sprache stehen
await ev(`I18n.setLang(LANG); Util.pref.set('tlMode', 'month'); setTimeout(() => location.reload(), 50); return 1`);
await new Promise(r => setTimeout(r, 7000));
const PHONE = `App.mobile = true; document.documentElement.classList.add('mobile', 'phone-app'); $('#v-files')?.classList.add('fm-phone');`;
console.log(await ev(`Theme.set('light'); ${PHONE} App.setLang(LANG); try { Editor.close(); Viewer.close(); } catch {} try { Docs.closeViewer(); } catch {} await sleep(500); return 'prep ' + LANG`));

const CLOSE = `try { Util.closeMenu(); } catch {} try { ExtView.close(true); } catch {} try { Editor.close(); Viewer.close(); } catch {} try { Docs.closeViewer(); } catch {} ${PHONE}`;
const search = q => `App.show('photos'); await sleep(600); const i = document.getElementById('tlSearch'); i.value = ${q}; i.dispatchEvent(new Event('input', { bubbles: true })); i.blur(); await sleep(2500);`;
const clearSearch = `const i0 = document.getElementById('tlSearch'); if (i0 && i0.value) { i0.value = ''; i0.dispatchEvent(new Event('input', { bubbles: true })); await sleep(800); }`;
const openAsset = re => `const tl = await Api.invoke('timeline'); let k = -1;
    for (let j = 0; j < tl.ids.length; j++) { const d = await Api.invoke('asset_detail', { id: tl.ids[j], exif: false }); if (${re}.test(d.name)) { k = j; break; } }
    if (k < 0) return 'Bild fehlt'; Viewer.open(tl, k);`;
const filesRoot = `const pl = (await Api.invoke('fm_places')).find(p => /Dateien$/.test(p.path));`;
// wie am Handy: Platzhalter ohne Tastenkuerzel; Koordinaten (erfunden) nicht im Bild
const tidy = `document.querySelectorAll('[placeholder]').forEach(el => el.placeholder = el.placeholder.replace(/\\s*\\((Strg|Ctrl)\\+\\w+\\)/, ''));
  for (const el of [...document.querySelectorAll('span, div')].filter(e => e.children.length === 0 && /📍/.test(e.textContent))) el.textContent = el.textContent.replace(/\\s*·?\\s*📍.*$/, '');
  const w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT); for (let n; (n = w.nextNode());) if (/📍/.test(n.nodeValue)) n.nodeValue = n.nodeValue.replace(/\\s*·?\\s*📍.*$/, '');
  for (const el of document.querySelectorAll('*')) if (el.children.length === 0 && /^\\s*📍?\\s*-?\\d+\\.\\d+,\\s*-?\\d+\\.\\d+\\s*$/.test(el.textContent)) { el.textContent = ''; const p = el.previousSibling; if (p && p.nodeType === 3) p.nodeValue = p.nodeValue.replace(/\\s*·\\s*$/, ''); }
  for (const n of [...document.querySelectorAll('*')].flatMap(e => [...e.childNodes]).filter(n => n.nodeType === 3 && /·\\s*$/.test(n.nodeValue) && !(n.nextSibling && n.nextSibling.textContent.trim()))) n.nodeValue = n.nodeValue.replace(/\\s*·\\s*$/, '');
  for (const el of document.querySelectorAll('*')) if (el.children.length === 0 && /^(Keine Gesichter erkannt|No faces (found|detected))$/.test(el.textContent.trim())) { el.style.visibility = 'hidden'; if (el.parentElement && el.parentElement.children.length === 1) el.parentElement.style.visibility = 'hidden'; }`;
const SHOTS = [
  ['1-fotos', `${CLOSE} App.show('photos'); await sleep(300); ${clearSearch} const ok = [...document.querySelectorAll('.ob-card.done button')].pop(); if (ok) { ok.click(); await sleep(600); } document.scrollingElement.scrollTop = 0; document.querySelectorAll('*').forEach(e => { if (e.scrollTop) e.scrollTop = 0; }); await sleep(1800); return 'ok';`],
  // bewegtes Foto: nach dem einmaligen Abspielen steht wieder das Foto da, Knopf „Bewegung“ ist an
  ['2-bewegt', `${CLOSE} ${clearSearch} App.show('photos'); await sleep(500); ${openAsset('/\\.MP\\.jpg$/')} await sleep(7000); return 'ok ' + k;`],
  ['3-suche', `${CLOSE} ${search("LANG === 'de' ? 'Gletscher' : 'glacier'")} return 'ok';`],
  ['4-dokumente', `${CLOSE} ${clearSearch} App.show('docs'); await sleep(1800); return 'ok';`],
  // Ordner mit Vorschaubildern (Startseite „Dateien“ zeigt am PC die Bibliotheksordner und die PC-Platte – nicht wie am Handy)
  ['5-dateien', `${CLOSE} App.show('files'); ${filesRoot} FileMan.go(pl.path + '\\\\Bilder'); await sleep(3000); return 'ok';`],
  ['6-ansehen', `${CLOSE} App.show('files'); ${filesRoot} FileMan.go(pl.path + '\\\\Notizen'); await sleep(1500);
    const it = $$('#fmBody .fm-item:not(.dir)').find(x => (LANG === 'de' ? /Packliste\\.txt$/ : /Packing list\\.txt$/).test(x.dataset.path)); if (!it) return 'keine Datei'; it.click(); await sleep(1800);
    $('#extView .xv-edit-btn')?.click(); await sleep(800); document.activeElement?.blur?.(); return 'ok';`],
  ['7-sichern', `${CLOSE} App.show('backup'); await sleep(2000); return 'ok';`],
  ['8-datenschutz', `${CLOSE} App.show('settings'); await sleep(800); SettingsView.open('privacy'); await sleep(1500); return 'ok';`],
];
for (const [name, js] of SHOTS) {
  if (only && !only.split(',').includes(name)) continue;
  console.log(name, await ev(js));
  await ev(tidy);
  await new Promise(r => setTimeout(r, 600));
  const s = await call('Page.captureScreenshot', { format: 'png' });
  fs.writeFileSync(path.join(outDir, `${name}-${lang}.png`), Buffer.from(s.data, 'base64'));
}
await ev(CLOSE + ' return 1');
ws.close();
