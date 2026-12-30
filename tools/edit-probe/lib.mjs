// Prüfstand „Dokumente bearbeiten“ (nicht Teil der App): gemeinsame Teile. Lader und Richtlinie sind die echten aus
// src-tauri/crates/uf-app/src/editframe.rs (über tools/odr-editframe.mjs).
import http from 'node:http';
import path from 'node:path';
import crypto from 'node:crypto';
import { spawn } from 'node:child_process';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { loader, csp as realCsp } from '../odr-editframe.mjs';
import { fixZip as fix } from '../../ui/js/docedit.js';

export const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const { Odr } = await import(pathToFileURL(path.join(ROOT, 'ui', 'vendor', 'odr', 'index.js')).href);
export const odr = await Odr.load();
export const sleep = ms => new Promise(r => setTimeout(r, ms));
export const sha = t => `'sha256-${crypto.createHash('sha256').update(t, 'utf8').digest('base64')}'`;
export const cfg = (name, hostOrigin) => ({ editable: true, allowExternalContent: false, keyboardShortcuts: true, hostOrigin, name, spreadsheetLimit: { rows: 20000, columns: 500 }, spreadsheetCellLimit: 1000000 });
export const open = (bytes, name, hostOrigin, pw) => { const d = odr.open(new Uint8Array(bytes), cfg(name, hostOrigin)); if (d.isPasswordEncrypted()) d.decrypt(pw); return d; };
export const scriptsOf = html => [...html.matchAll(/<script[^>]*>([\s\S]*?)<\/script>/g)].map(m => m[1]).filter(x => !/window\.odr\.hostOrigin = "[^"]*";?\s*$/.test(x));

// raw = ohne Reinigung (prüft, ob allein die Richtlinie hält)
export const LOADER = loader(), RAW = LOADER.replace('    clean(d);\n', '');
if (RAW === LOADER) throw new Error('clean(d) im Lader nicht gefunden');

/** feste odr-Skripte aus einem leeren Dokument je Art – so käme die Liste auch in die App (Test bei jedem odr-Update) */
export function hashes(hostOrigin) {
  const T = odr.enums.FileType, set = new Set();
  for (const k of Object.keys(T)) {
    let d;
    try { d = odr.create(T[k], cfg('x', hostOrigin)); } catch { continue; }
    for (const v of d.listViews()) for (const s of scriptsOf(d.render(v.index).html)) set.add(s);
    d.close();
  }
  return set;
}
export const csp = (list, wasm, js = LOADER) => realCsp(list.map(x => sha(x).slice(1, -1)), js).replace(/; style-src/, m => (wasm ? " 'wasm-unsafe-eval'" : '') + m);
export const htmlOf = js => `<!doctype html><html><head><meta charset="utf-8"></head><body><script>${js}</script></body></html>`;
export const frameHtml = htmlOf(LOADER), rawHtml = htmlOf(RAW);

// Seite um den Rahmen (Gegenstück zu docview.js)
export const HOST_JS = `window.got=[];window.ans={};window.askN=0;
addEventListener('message',e=>{const f=document.querySelector('#ufEdit');if(!f||e.source!==f.contentWindow)return;
 if(e.data&&e.data.ufFrame==='ready'){f.contentWindow.postMessage({ufHtml:window.ufHtml},'*');return}
 let m;try{m=JSON.parse(e.data)}catch{return} if(m.type==='answer')window.ans[m.detail.id]=m.detail;else window.got.push(m)});
window.ufLoad=(html,raw)=>{window.got=[];window.ufHtml=html;document.querySelector('#ufEdit')?.remove();const f=document.createElement('iframe');f.id='ufEdit';f.setAttribute('sandbox','allow-scripts');f.style.cssText='position:fixed;inset:0;width:100%;height:100%;border:0;z-index:2147483647;background:#fff';f.src=window.UFRAME||(raw?'/editframe-raw':'/editframe');document.body.append(f)};
window.ufAsk=async(call,...args)=>{const id=++window.askN;document.querySelector('#ufEdit').contentWindow.postMessage({id,call,args},'*');for(let k=0;k<200;k++){if(window.ans[id]){const a=window.ans[id];return a.error?{error:a.error}:{value:a.value}}await new Promise(r=>setTimeout(r,25))}return{error:'keine Antwort'}};`;

export function serve(list, wasm, port = 0) {
  const s = http.createServer((q, r) => {
    if (q.url === '/editframe-raw') { r.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', 'Content-Security-Policy': csp(list, wasm, RAW) }); return r.end(rawHtml); }
    if (q.url.startsWith('/editframe')) { r.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', 'Content-Security-Policy': csp(list, wasm) }); return r.end(frameHtml); }
    if (q.url === '/host.js') { r.writeHead(200, { 'Content-Type': 'text/javascript' }); return r.end(HOST_JS); }
    if (q.url === '/') { r.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', 'Content-Security-Policy': "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; frame-src 'self'" }); return r.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><body><script src="/host.js"></script></body>'); }
    r.writeHead(404); r.end();
  });
  return new Promise(res => s.listen(port, '127.0.0.1', () => res({ s, port: s.address().port })));
}

/** kleiner CDP-Anschluss: Hauptseite und Rahmen (auch als eigenes Ziel) */
export async function cdp(port, pick = t => t.type === 'page' && !/devtools:/.test(t.url), host = true) {
  let t;
  for (let i = 0; i < 80 && !t; i++) { try { t = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find(pick); } catch { /* noch nicht */ } if (!t) await sleep(300); }
  if (!t) throw new Error('kein CDP-Ziel');
  const ws = new WebSocket(t.webSocketDebuggerUrl);
  await new Promise(r => { ws.onopen = r; });
  let id = 0;
  const wait = new Map(), ctx = new Map(), csps = [], errs = [], hooks = [];
  const call = (method, params = {}, sessionId) => new Promise(r => { const i = ++id; wait.set(i, r); ws.send(JSON.stringify({ id: i, method, params, ...(sessionId ? { sessionId } : {}) })); });
  ws.onmessage = m => {
    const d = JSON.parse(m.data), sid = d.sessionId || '', p = d.params || {};
    if (d.id) { wait.get(d.id)?.(d); wait.delete(d.id); return; }
    if (d.method === 'Runtime.executionContextCreated' && p.context.auxData?.isDefault !== false) ctx.set(`${sid}:${p.context.id}`, { sid, id: p.context.id });
    if (d.method === 'Runtime.executionContextDestroyed') ctx.delete(`${sid}:${p.executionContextId}`);
    if (d.method === 'Runtime.executionContextsCleared') for (const k of [...ctx.keys()]) if (k.startsWith(sid + ':')) ctx.delete(k);
    if (d.method === 'Target.detachedFromTarget') for (const k of [...ctx.keys()]) if (k.startsWith(p.sessionId + ':')) ctx.delete(k);
    if (d.method === 'Runtime.exceptionThrown') errs.push(p.exceptionDetails?.exception?.description?.split('\n')[0] || p.exceptionDetails?.text);
    if (d.method === 'Log.entryAdded' && /Content Security Policy|Refused to/i.test(p.entry.text)) csps.push(p.entry.text);
    if (d.method === 'Target.attachedToTarget') { const s = p.sessionId; Promise.all([call('Runtime.enable', {}, s), call('Log.enable', {}, s)]).then(() => call('Runtime.runIfWaitingForDebugger', {}, s)); }
    hooks.forEach(h => h(d));
  };
  await call('Runtime.enable'); await call('Log.enable'); await call('Page.enable');
  await call('Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: false, flatten: true });
  const api = {}; // strict: eval nur, wenn die Richtlinie es erlaubt
  const run = async (expression, c) => {
    const r = await call('Runtime.evaluate', { expression: `(async()=>{const sleep=ms=>new Promise(r=>setTimeout(r,ms));${expression}})()`, awaitPromise: true, returnByValue: true, ...(api.strict ? { allowUnsafeEvalBlockedByCSP: false } : {}), ...(c ? { contextId: c.id } : {}) }, c?.sid || undefined);
    if (r.error) throw new Error(r.error.message);
    if (r.result?.exceptionDetails) throw new Error(r.result.exceptionDetails.exception?.description || r.result.exceptionDetails.text);
    return r.result?.result?.value;
  };
  const page = code => run(code);
  // host: die Prüfseite von oben; ohne: die echte Oberfläche (docedit.mjs)
  for (let i = 0; host && i < 50 && !await page(`return document.readyState==='complete'&&location.href!=='about:blank'&&typeof window.ufLoad==='function'`); i++) await sleep(100);
  if (host && !await page(`return typeof window.ufLoad==='function'`)) await call('Runtime.evaluate', { expression: HOST_JS });
  const inFrame = async code => {
    for (const c of [...ctx.values()].reverse()) {
      let y;
      try { y = await run('return parent!==window&&!!document.body', c); } catch { continue; }
      if (y) return run(code, c);
    }
    throw new Error('kein Rahmen');
  };
  const key = async (k, code, vk, mod = 0, text) => {
    await call('Input.dispatchKeyEvent', { type: text ? 'keyDown' : 'rawKeyDown', key: k, code, windowsVirtualKeyCode: vk, modifiers: mod, ...(text ? { text } : {}) });
    await call('Input.dispatchKeyEvent', { type: 'keyUp', key: k, code, windowsVirtualKeyCode: vk, modifiers: mod });
  };
  const type = async s => { for (const ch of s) { await call('Input.dispatchKeyEvent', { type: 'keyDown', key: ch, text: ch }); await call('Input.dispatchKeyEvent', { type: 'keyUp', key: ch }); } };
  const click = async (x, y, n = 1) => { for (let i = 1; i <= n; i++) for (const t of ['mousePressed', 'mouseReleased']) await call('Input.dispatchMouseEvent', { type: t, x, y, button: 'left', clickCount: i }); };
  const load = async (html, raw) => {
    await page(`window.ufLoad(${JSON.stringify(html)},${!!raw});return 1`);
    for (let i = 0; i < 100; i++) { const r = await page(`return window.got.find(m=>m.type==='ready')?.detail||null`); if (r) return r; await sleep(100); }
    return null;
  };
  const ask = (c, ...a) => page(`return window.ufAsk(${[c, ...a].map(x => JSON.stringify(x)).join(',')})`);
  return Object.assign(api, { call, page, inFrame, key, type, click, load, ask, csps, errs, hooks, close: () => ws.close() });
}
export function browser(exe, port, dir, url) {
  const p = spawn(exe, ['--headless=new', `--remote-debugging-port=${port}`, `--user-data-dir=${dir}`, '--no-first-run', '--window-size=1100,900', url], { stdio: 'ignore' });
  process.on('exit', () => { try { p.kill(); } catch { /* weg */ } });
  return p;
}
/** Stelle eines Textes im Rahmen (Ende des Textes) */
export const at = t => `const w=document.createTreeWalker(document.body,4);let n;while(n=w.nextNode()){const i=n.data.indexOf(${JSON.stringify(t)});if(i<0||n.parentElement.closest('script,style'))continue;n.parentElement.scrollIntoView({block:'center'});await sleep(80);const r=document.createRange();r.setStart(n,i);r.setEnd(n,i+${t.length});const b=[...r.getClientRects()].at(-1);if(b&&b.width)return{x:b.right-1,y:b.top+b.height/2,l:b.left}}return null`;
export const fixZip = b => Buffer.from(fix(new Uint8Array(b)));
