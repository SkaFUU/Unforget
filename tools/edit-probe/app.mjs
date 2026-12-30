// Prüfstand 4: Editor in der echten App (WebView2 oder Android-WebView). Der Rahmen „docframe“ wird nur für diesen Test
// über die Entwicklerschnittstelle durch den Bearbeiten-Rahmen ersetzt – die App selbst bleibt unverändert.
//   PC:      node tools/edit-probe/app.mjs                (eigene Instanz, eigener Datenordner)
//   Android: node tools/edit-probe/app.mjs --cdp 9333 --adb emulator-5554 [--ime]   (Debug-APK läuft, Port weitergeleitet)
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawn, execFileSync } from 'node:child_process';
import { ROOT, open, hashes, csp, frameHtml, HOST_JS, cdp, sleep, at, serve } from './lib.mjs';

const opt = n => { const i = process.argv.indexOf(n); return i < 0 ? null : process.argv[i + 1]; };
const CDP = opt('--cdp'), ADB = opt('--adb'), FX = path.join(ROOT, 'tools', 'test-formats', 'office');
const adb = (...a) => execFileSync(path.join(process.env.LOCALAPPDATA, 'Android', 'Sdk', 'platform-tools', 'adb.exe'), ['-s', ADB, ...a], { encoding: 'utf8', maxBuffer: 5e7 });
const shots = opt('--shots') || fs.mkdtempSync(path.join(os.tmpdir(), 'uf-edit-'));
let proc = null;
const port = CDP || 9414;
if (!CDP) {
  const data = fs.mkdtempSync(path.join(os.tmpdir(), 'uf-edit-'));
  proc = spawn(path.join(ROOT, 'src-tauri', 'target', 'debug', 'unforget.exe'), [], { stdio: 'ignore', env: { ...process.env, UNFORGET_DATA: data, UNFORGET_VIEW: 'files', UNFORGET_TEST_NOFOCUS: '1', UNFORGET_SYNC_BIND: '127.0.0.1:48114', WEBVIEW2_USER_DATA_FOLDER: path.join(data, 'wv2'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port} --disable-features=CalculateNativeWinOcclusion --disable-backgrounding-occluded-windows` } });
  process.on('exit', () => { try { process.kill(proc.pid); } catch { /* weg */ } });
}
const c = await cdp(port, t => t.type === 'page' && !/devtools:|^about:blank/.test(t.url));
let bad = 0;
const res = (n, ok, more = '') => { if (!ok) bad++; console.log(ok ? '  OK  ' : '  FEHLT', n, more); };
const known = [...hashes('http://x')], list = csp(known, true);
await c.call('Fetch.enable', { patterns: [{ urlPattern: '*docframe?probe*' }] });
let asked = 0;
c.hooks.push(d => {
  if (d.method !== 'Fetch.requestPaused') return;
  asked++;
  c.call('Fetch.fulfillRequest', { requestId: d.params.requestId, responseCode: 200, responseHeaders: [{ name: 'Content-Type', value: 'text/html; charset=utf-8' }, { name: 'Content-Security-Policy', value: list }], body: Buffer.from(frameHtml).toString('base64') }, d.sessionId);
});
let UF = "(typeof Api!=='undefined'?Api.docFrame():'/docframe')+'?probe'";
if (ADB) {
  // Android liefert uf.localhost vor der Entwicklerschnittstelle aus: Rahmen darum von einem lokalen Testserver (adb reverse).
  // Nur die App-Seite lädt dafür einmal ohne ihre Richtlinie (frame-src); danach gilt für den Rahmen wieder alles.
  const { port: p } = await serve(known, true);
  adb('reverse', `tcp:${p}`, `tcp:${p}`); process.on('exit', () => { try { adb('reverse', '--remove', `tcp:${p}`); } catch { /* weg */ } });
  UF = `'http://127.0.0.1:${p}/editframe'`;
  await c.call('Page.setBypassCSP', { enabled: true }); await c.call('Page.reload'); await sleep(6000);
  await c.call('Page.setBypassCSP', { enabled: false });
}
await c.call('Runtime.evaluate', { expression: HOST_JS });
const info = await c.page(`window.UFRAME=${UF};return{url:location.origin,frame:window.UFRAME,ua:navigator.userAgent.match(/Chrome\\/[\\d.]+/)?.[0],w:innerWidth,h:innerHeight,vis:document.visibilityState}`);
console.log(JSON.stringify(info));
const tap = async (x, y) => { await c.call('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] }); await sleep(40); await c.call('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] }); await sleep(400); };
const press = async (x, y) => { await c.call('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] }); await sleep(900); await c.call('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] }); await sleep(500); };
const shot = async n => { if (ADB) { fs.writeFileSync(path.join(shots, n + '.png'), execFileSync(path.join(process.env.LOCALAPPDATA, 'Android', 'Sdk', 'platform-tools', 'adb.exe'), ['-s', ADB, 'exec-out', 'screencap', '-p'], { maxBuffer: 5e7 })); } else { const r = await Promise.race([c.call('Page.captureScreenshot', { format: 'png' }), sleep(8000)]); if (r?.result?.data) fs.writeFileSync(path.join(shots, n + '.png'), Buffer.from(r.result.data, 'base64')); } };
const imeShown = () => /mInputShown=true/.test(adb('shell', 'dumpsys', 'input_method'));

for (const [n, find] of [['muster.docx', 'Normaler Text'], ['muster.pptx', 'Punkt zwei'], ['muster.xlsx', null]]) {
  console.log('==', n);
  try {
    const d = open(fs.readFileSync(path.join(FX, n)), n, 'http://x');
    c.csps.length = c.errs.length = 0;
    const cap = await c.load(d.render(d.listViews()[0].index).html);
    res('Editor startet im Rahmen', !!cap, `Rahmen ersetzt ${asked}, ${cap ? cap.editing.gestures.length + ' Befehle' : c.csps.slice(0, 2).join(' | ')}`);
    if (!cap) { d.close(); continue; }
    res('enable', (await c.ask('editing.enable')).value === true);
    if (find) {
      const p = await c.inFrame(at(find));
      if (ADB) {
        await tap(p.x, p.y); await sleep(900);
        res('Tastatur geht auf', imeShown());
        const v = await c.inFrame(`const s=getSelection(),r=s.rangeCount&&s.getRangeAt(0).getBoundingClientRect();return{y:r?Math.round(r.top):null,h:innerHeight,fokus:document.activeElement?.isContentEditable||document.activeElement?.tagName}`);
        const host = await c.page('return{ih:innerHeight,vv:Math.round(visualViewport.height)}');
        res('Cursor bleibt sichtbar', v.y != null && v.y > 0 && v.y < Math.min(v.h, host.vv), JSON.stringify({ ...v, ...host }));
        await shot(n + '-tastatur');
      } else { await c.click(p.x, p.y); await sleep(100); }
      await c.key('End', 'End', 35);
      // wie eine Handytastatur: erst Vorschlag (Komposition), dann übernehmen
      await c.call('Input.imeSetComposition', { text: ' Kompo', selectionStart: 6, selectionEnd: 6 }); await sleep(80);
      await c.call('Input.imeSetComposition', { text: ' Komposition', selectionStart: 12, selectionEnd: 12 }); await sleep(80);
      await c.call('Input.insertText', { text: ' Komposition' }); await sleep(120);
      await c.type(' NEU äöü€'); await c.key('Backspace', 'Backspace', 8); await sleep(200);
    } else {
      await c.ask('editing.loadFormulas');
      const p = await c.inFrame(`window.odr.goToCell(3,2);await sleep(150);const b=window.odr.sheet.cellAt(3,2).getBoundingClientRect();return{x:b.left+b.width/2,y:b.top+b.height/2}`);
      if (ADB) { await tap(p.x, p.y); await tap(p.x, p.y); await sleep(600); res('Tastatur geht auf', imeShown()); await shot(n + '-tastatur'); } else await c.click(p.x, p.y, 2);
      await sleep(150); await c.key('a', 'KeyA', 65, 2); await c.type('=2*21+1'); await c.key('Enter', 'Enter', 13, 0, '\r'); await sleep(200);
    }
    const ops = (await c.ask('editing.getOperations')).value;
    if (ops && JSON.parse(ops).ops.length) {
      d.edit(ops); const out = d.save(); d.close();
      const e = open(out, n, 'http://x'), h = find ? e.text() : e.render(e.listViews()[0].index).html.replace(/<script[\s\S]*?<\/script>/g, ''); e.close();
      res('gespeichert, neu geöffnet', find ? h.includes('Komposition NEU äöü') && !h.includes('KompositionKompo') : />43</.test(h) || />43\b/.test(h), ops.slice(0, 220));
    } else { res('Änderung angekommen', false, String(ops)); d.close(); }
    console.log('   ', JSON.stringify({ csp: [...new Set(c.csps.map(x => x.slice(0, 150)))], js: c.errs.slice(0, 3) }));
  } catch (e) { res('Ablauf', false, e.message.slice(0, 300)); }
}

console.log('== Angriff im Rahmen der App');
{
  const HIT = "window.ufHit=1", d = open(fs.readFileSync(path.join(FX, 'muster.docx')), 'muster.docx', 'http://x');
  const html = d.render(0).html.replace('</body>', () => `<script>${HIT}</script><img src="data:image/png;base64,AA" onerror="${HIT}"><svg onload="${HIT}"></svg><a id="ufA" href="javascript:${HIT}">x</a><iframe srcdoc="<script>parent.${HIT}</script>"></iframe></body>`); d.close();
  for (const raw of [false, true]) {
    const cap = await c.load(html, raw); await c.ask('editing.enable'); await sleep(300);
    const h = await c.inFrame(`document.getElementById('ufA')?.click();await sleep(200);const g=k=>{try{return typeof window[k]!=='undefined'}catch{return'gesperrt'}};let p;try{p=!!parent.document}catch{p=false}let sk=0;try{const s=document.createElement('script');s.textContent='window.ufSk=1';document.body.append(s);sk=window.ufSk||0}catch{}return{treffer:!!window.ufHit,skript:sk,seite:p,bruecke:['__TAURI_INTERNALS__','__TAURI__','ipc','Android','chrome'].filter(g),herkunft:self.origin}`);
    res(raw ? 'nur Richtlinie' : 'mit Reinigung', !!cap && !h.treffer && !h.seite && !h.skript, JSON.stringify(h));
  }
}
await c.page(`document.querySelector('#ufEdit')?.remove();return 1`);
console.log(bad ? `${bad} FEHLER` : 'alles OK', '| Bilder', shots);
c.close(); process.exit(bad ? 1 : 0);
