// Website-Bilder aus der eigenen PC-Testinstanz (CDP 9224, nur Testdaten – Bibliothek wie in README.md):
// PC-Ansicht 1280x800 und Handy-Ansicht 432x960 (@1.5), je Sprache und hell/dunkel, als WebP und JPEG.
//   node webshot.mjs <ausordner> [nur=name,name] [sprachen=de,en]
// Ausgabe: <aus>/<lang>/<name>-<hell|dunkel>.webp|.jpg  (name: d-… = PC, p-… = Handy)
import fs from 'node:fs';
import path from 'node:path';
const [outDir, only, langsArg] = process.argv.slice(2);
const langs = (langsArg || 'de,en').split(',');
const list = await (await fetch('http://127.0.0.1:9224/json')).json();
const page = list.find(t => t.type === 'page' && !/devtools:/.test(t.url));
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise(r => ws.onopen = r);
let id = 0;
const call = (method, params) => new Promise(res => { const my = ++id; const h = m => { const d = JSON.parse(m.data); if (d.id === my) { ws.removeEventListener('message', h); res(d.result); } }; ws.addEventListener('message', h); ws.send(JSON.stringify({ id: my, method, params })); });
const sleep = ms => new Promise(r => setTimeout(r, ms));
const ev = async (e, lang) => {
  const r = await call('Runtime.evaluate', { expression: `(async () => { const sleep = ms => new Promise(r => setTimeout(r, ms)); const LANG = '${lang}';
    const $ = s => document.querySelector(s), $$ = s => [...document.querySelectorAll(s)];
    ${e} })()`, awaitPromise: true, returnByValue: true });
  return r.exceptionDetails?.exception?.description || r.result?.value;
};
const PHONE = `App.mobile = true; document.documentElement.classList.add('mobile', 'phone-app'); $('#v-files')?.classList.add('fm-phone');`;
const DESK = `App.mobile = false; document.documentElement.classList.remove('mobile', 'phone-app'); $('#v-files')?.classList.remove('fm-phone');`;
// Dialoge mit Escape schließen (der Assistent „Handy verbinden“ merkt sich sonst, dass er offen ist)
const CLOSE = `try { Util.closeMenu(); } catch {} try { ExtView.close(true); } catch {} try { Editor.close(); Viewer.close(); } catch {} try { Docs.closeViewer(); } catch {}
  for (const b of $$('.ask-back')) b.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); await sleep(300); $$('.ask-back').forEach(x => x.remove());
  if (!$('#ufShotCss')) document.head.append(Object.assign(document.createElement('style'), { id: 'ufShotCss', textContent: '.wiz-target .path, .wiz-target .hint.path { display:none !important }' }));`;
const clearSearch = `const i0 = document.getElementById('tlSearch'); if (i0 && i0.value) { i0.value = ''; i0.dispatchEvent(new Event('input', { bubbles: true })); await sleep(800); }`;
const top0 = `document.querySelectorAll('*').forEach(e => { if (e.scrollTop) e.scrollTop = 0; });`;
const filesRoot = `const pl = (await Api.invoke('fm_places')).find(p => /Dateien$/.test(p.path));`;
// Benutzername des PCs (nie fest im Code): Pfade damit erkennen und ausblenden
const UN = (await import('node:os')).userInfo().username.replace(/[^\w.-]/g, '') || 'x';
// keine Pfade mit Benutzernamen im Bild; Koordinaten (erfunden) weg; Tastenkürzel nur am PC
const tidy = `for (const el of $$('.wiz-target .path, .hint.path')) el.style.display = 'none';
  const w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT); for (let n; (n = w.nextNode());) { if (/📍/.test(n.nodeValue)) n.nodeValue = n.nodeValue.replace(/\\s*·?\\s*📍.*$/, ''); if (/[A-Z]:\\\\Users\\\\/i.test(n.nodeValue)) n.nodeValue = n.nodeValue.replace(/[A-Z]:\\\\Users\\\\[^\\s]*/gi, m => m.split('\\\\').pop()); }
  for (const el of $$('*')) if (el.children.length === 0 && /^(Keine Gesichter erkannt|No faces (found|detected))$/.test(el.textContent.trim())) el.style.visibility = 'hidden';
  return document.body.innerText.match(/${UN}|AppData|scratchpad/i)?.[0] || 'sauber';`;
const SHOTS = {
  // PC
  'd-fotos': ['desk', `App.show('photos'); await sleep(300); ${clearSearch} ${top0} await sleep(1500);`],
  'd-alben': ['desk', `App.show('albums'); await sleep(600); Albums.back?.(); await sleep(1500);`],
  'd-suche': ['desk', `App.show('photos'); await sleep(500); const i = $('#tlSearch'); i.value = LANG === 'de' ? 'Gletscher' : 'glacier'; i.dispatchEvent(new Event('input', { bubbles: true })); i.blur(); await sleep(2500);`],
  'd-dokumente': ['desk', `${clearSearch} App.show('docs'); await sleep(1800);`],
  'd-dateien': ['desk', `App.show('files'); ${filesRoot} FileMan.go(pl.path + '\\\\Bilder'); await sleep(2500);`],
  'd-handys': ['desk', `App.show('phones'); await sleep(1200); const b = $$('#v-phones button').find(x => /Handy verbinden|Connect phone/.test(x.textContent)); b?.click(); await sleep(3500);`],
  // Handy
  'p-fotos': ['phone', `${clearSearch} App.show('photos'); await sleep(400); ${top0} await sleep(1500);`],
  'p-bewegt': ['phone', `App.show('photos'); await sleep(400); const tl = await Api.invoke('timeline'); let k = -1; for (let j = 0; j < tl.ids.length; j++) { const d = await Api.invoke('asset_detail', { id: tl.ids[j], exif: false }); if (/\\.MP\\.jpg$/.test(d.name)) { k = j; break; } } Viewer.open(tl, k); await sleep(7000);`],
  'p-dokumente': ['phone', `App.show('docs'); await sleep(1800);`],
  'p-dateien': ['phone', `App.show('files'); ${filesRoot} FileMan.go(pl.path + '\\\\Bilder'); await sleep(2500);`],
};
const SIZE = { desk: { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false }, phone: { width: 432, height: 960, deviceScaleFactor: 1.5, mobile: true } };
for (const lang of langs) {
  await ev(`I18n.setLang(LANG); Util.pref.set('tlMode', 'month'); setTimeout(() => location.reload(), 50); return 1`, lang);
  await sleep(7000);
  for (const theme of ['hell', 'dunkel']) {
    await ev(`Theme.set('${theme === 'hell' ? 'light' : 'dark'}'); App.setLang(LANG); return 1`, lang);
    for (const [name, [kind, js]] of Object.entries(SHOTS)) {
      if (only && only !== '-' && !only.split(',').includes(name)) continue;
      await call('Emulation.setDeviceMetricsOverride', SIZE[kind]);
      const r = await ev(`${CLOSE} ${kind === 'phone' ? PHONE : DESK} await sleep(500); ${js} return 'ok';`, lang);
      await ev(tidy, lang);
      await sleep(500);
      const t = await ev(`return [...document.querySelectorAll('body *')].filter(e => e.offsetParent !== null || e.getClientRects().length).map(e => e.childNodes).flatMap(n => [...n]).filter(n => n.nodeType === 3 && /${UN}|AppData|scratchpad/i.test(n.nodeValue) && n.parentElement.getClientRects().length && getComputedStyle(n.parentElement).display !== 'none').length ? 'PFAD SICHTBAR' : 'sauber'`, lang);
      if (t !== 'sauber') throw new Error(`${lang} ${theme} ${name}: ${t}`);
      fs.mkdirSync(path.join(outDir, lang), { recursive: true });
      for (const [fmt, q] of [['webp', 78], ['jpeg', 80]]) {
        const s = await call('Page.captureScreenshot', { format: fmt, quality: q });
        fs.writeFileSync(path.join(outDir, lang, `${name}-${theme}.${fmt === 'jpeg' ? 'jpg' : 'webp'}`), Buffer.from(s.data, 'base64'));
      }
      console.log(lang, theme, name, r, t);
    }
  }
}
await ev(`${CLOSE} ${DESK} Theme.set('light'); return 1`, 'de');
await call('Emulation.clearDeviceMetricsOverride');
ws.close();
