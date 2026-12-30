// Prüfstand 5: Handytastatur mit echten Berührungen (nur Emulator). node ime.mjs load|state <gerät> <datei> [suchtext]
import fs from 'node:fs'; import path from 'node:path'; import { execFileSync } from 'node:child_process';
import { ROOT, open, hashes, HOST_JS, cdp, sleep, at, serve } from './lib.mjs';
const [, , mode, dev, n, find] = process.argv, D = 2.625, TOP = 128;
const adb = (...a) => execFileSync(path.join(process.env.LOCALAPPDATA, 'Android', 'Sdk', 'platform-tools', 'adb.exe'), ['-s', dev, ...a], { encoding: 'utf8', maxBuffer: 5e7 });
const c = await cdp(9333, t => t.type === 'page' && !/devtools:|^about:blank/.test(t.url));
const state = async () => ({ tastatur: /mInputShown=true/.test(adb('shell', 'dumpsys', 'input_method')), host: await c.page('return[innerHeight,Math.round(visualViewport.height)]'), rahmen: await c.inFrame(`const s=getSelection(),r=s.rangeCount?s.getRangeAt(0).getBoundingClientRect():{};return{h:innerHeight,y:Math.round(r.top),text:s.anchorNode?.data?.slice(0,120),off:s.anchorOffset,sel:String(s).slice(0,60),scale:visualViewport.scale,feld:document.activeElement?.tagName+' '+(document.activeElement?.value??'')}`), ops: ((await c.ask('editing.getOperations')).value || '').slice(0, 700), abgelehnt: await c.page(`return window.got.filter(m=>m.type==='editRefused').map(m=>m.detail.reason)`) });
if (mode === 'load') {
  const { port: p } = await serve([...hashes('http://x')], true); adb('reverse', `tcp:${p}`, `tcp:${p}`);
  await c.call('Page.setBypassCSP', { enabled: true }); await c.call('Page.reload'); await sleep(6000); await c.call('Page.setBypassCSP', { enabled: false });
  await c.call('Runtime.evaluate', { expression: HOST_JS }); await c.page(`window.UFRAME='http://127.0.0.1:${p}/editframe';return 1`);
  const d = open(fs.readFileSync(path.join(ROOT, 'tools/test-formats/office', n)), n, 'http://x'); console.log(!!await c.load(d.render(d.listViews()[0].index).html)); d.close();
  await c.ask('editing.enable'); await sleep(300);
  const q = find.includes(',') ? await c.inFrame(`await window.odr.loadFormulas?.();window.odr.goToCell(${find});await sleep(150);const b=window.odr.sheet.cellAt(${find}).getBoundingClientRect();return{x:b.left+b.width/2,y:b.top+b.height/2}`) : await c.inFrame(at(find));
  adb('reverse', '--remove', `tcp:${p}`);
  console.log(JSON.stringify(q)); adb('shell', 'input', 'tap', String(Math.round(q.x * D)), String(Math.round(q.y * D + TOP))); await sleep(2500);
}
console.log(JSON.stringify(await state(), null, 1)); c.close(); process.exit(0);