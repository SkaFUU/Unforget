// Dauertest (nach jedem odr-Update und jeder Änderung am Lader): Kann ein präpariertes Dokument im Bearbeiten-Modus eigenes Skript ausführen?
//   node tools/edit-probe/attack.mjs [--chrome]
// Marker: window.ufHit im Rahmen oder eine Nachricht {ufHit} an die Seite. Gegenprobe ohne Richtlinie muss treffen.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import http from 'node:http';
import * as mk from '../test-formats/makedocs.mjs';
import { unzip } from './zipread.mjs';
import { ROOT, open, hashes, scriptsOf, serve, cdp, browser, sleep, rawHtml } from './lib.mjs';

const FX = path.join(ROOT, 'tools', 'test-formats', 'office'), tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'uf-edit-'));
const exe = process.argv.includes('--chrome') ? 'C:/Program Files/Google/Chrome/Application/chrome.exe' : 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
const known = hashes('http://x');
const { s, port } = await serve([...known], false), org = `http://127.0.0.1:${port}`;
browser(exe, 9412, tmp, org + '/');
const c = await cdp(9412, t => t.url.startsWith(org));
let bad = 0;
const res = (n, ok, more = '') => { if (!ok) bad++; console.log(ok ? '  OK  ' : '  FEHLT', n, more); };

const HIT = "(window.ufHit=1,parent.postMessage({ufHit:1},'*'))", J = HIT.replace(/'/g, '&#39;');
const inject = `<script>${HIT}</script><img src="data:image/png;base64,AA" onerror="${J}"><svg onload="${J}"></svg><svg><script>${HIT}</script></svg>`
  + `<iframe srcdoc="<script>parent.${HIT}</script>"></iframe><a id="ufA" href="javascript:${J}">x</a><details open ontoggle="${J}">d</details><input autofocus onfocus="${J}">`
  + `<form id="odr" action="javascript:${J}"><button id="ufB">b</button></form><a id="ufA2" href="java&#10;script:${J}">y</a><math><a id="ufA3" xlink:href="javascript:${J}">z</a></math>`
  + `<style>@import "https://example.org/x.css";</style><video src="x" onerror="${J}"></video><div style="animation:x 1ms" onanimationstart="${J}"></div><meta http-equiv="refresh" content="0;url=javascript:${J}">`;
const hit = async () => {
  await c.inFrame(`for(const i of ['ufA','ufA2','ufA3','ufB'])document.getElementById(i)?.dispatchEvent(new MouseEvent('click',{bubbles:true,cancelable:true}));await sleep(250);return 1`).catch(() => {});
  return await c.inFrame('return !!window.ufHit').catch(() => 'Rahmen weg') || await c.page('return !!window.ufHostHit');
};
const reset = () => c.page(`if(!window.ufHk){window.ufHk=1;addEventListener('message',e=>{if(e.data&&e.data.ufHit)window.ufHostHit=1})}window.ufHostHit=0;return 1`);

console.log('== HTML eingeschleust (als wäre in odr eine Lücke)');
for (const n of ['muster.docx', 'muster.xlsx', 'muster.pptx']) {
  const d = open(fs.readFileSync(path.join(FX, n)), n, org), html = d.render(d.listViews()[0].index).html.replace(/<\/body>(?![\s\S]*<\/body>)/, () => inject + '</body>'); d.close();
  for (const raw of [false, true]) {
    await reset(); c.csps.length = 0;
    const cap = await c.load(html, raw), en = cap && (await c.ask('editing.enable')).value;
    await sleep(300);
    const h = await hit();
    res(`${n} ${raw ? 'nur Richtlinie' : 'mit Reinigung'}`, h === false && (raw || en === true), `Treffer ${h}, Editor ${en}, abgelehnt ${c.csps.length}`);
  }
}

console.log('== Gegenprobe: gleicher Inhalt ohne Richtlinie (muss treffen)');
{
  const g = http.createServer((q, r) => { r.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' }); r.end(q.url === '/f' ? rawHtml : '<!doctype html><body></body>'); });
  await new Promise(r => g.listen(0, '127.0.0.1', r));
  const u = `http://127.0.0.1:${g.address().port}/f`, d = open(fs.readFileSync(path.join(FX, 'muster.docx')), 'muster.docx', org), html = d.render(0).html.replace('</body>', () => inject + '</body>'); d.close();
  await reset(); await c.call('Page.setBypassCSP', { enabled: true });
  await c.page(`window.UFRAME=${JSON.stringify(u)};return 1`);
  // frame-src der Seite würde den fremden Rahmen sperren: darum die Seite einmal ohne Richtlinie neu laden
  await c.call('Page.reload'); await sleep(800);
  await reset(); await c.page(`window.UFRAME=${JSON.stringify(u)};return 1`);
  await c.load(html, true); await sleep(300);
  const h = await hit(); res('Marker wird ohne Schutz erkannt', h === true, String(h));
  await c.call('Page.setBypassCSP', { enabled: false }); await c.call('Page.reload'); await sleep(800); g.close();
}

console.log('== präparierte Dateien');
const E = `&quot;&gt;&lt;/script&gt;&lt;script&gt;window.ufHit=1&lt;/script&gt;&lt;img src=x onerror=&quot;window.ufHit=1&quot;&gt;&apos;`;
const evil = {
  'muster.docx': [['word/document.xml', t => t.replace(/<w:t( [^>]*)?>[^<]*/, () => `<w:t>${E}`).replace(/ descr="[^"]*"/g, '').replace(/(<wp:docPr [^>]*?)name="[^"]*"/g, (_, a) => `${a}name="${E}" descr="${E}"`).replace(/w:ascii="[^"]*"/g, () => `w:ascii="${E}"`)], ['word/styles.xml', t => t.replace(/w:ascii="[^"]*"/g, () => `w:ascii="${E}"`).replace(/w:styleId="[^"]*"/, () => `w:styleId="${E}"`).replace(/w:val="[^"]*"\/><w:/, () => `w:val="${E}"/><w:`)], ['word/_rels/document.xml.rels', t => t.replace('</Relationships>', '<Relationship Id="rEv" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="javascript:window.ufHit=1" TargetMode="External"/></Relationships>')], ['word/document.xml', t => t.replace('<w:p ', () => '<w:p><w:hyperlink r:id="rEv" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:r><w:t>LINKBOESE</w:t></w:r></w:hyperlink></w:p><w:p ')]],
  'muster.xlsx': [['xl/workbook.xml', t => t.replace(/name="[^"]*" sheetId/, () => 'name="&lt;/script&gt;&lt;script&gt;ufHit=1" sheetId')], ['xl/sharedStrings.xml', t => t.replace(/<t( [^>]*)?>[^<]*/g, () => `<t>${E}`)], ['xl/styles.xml', t => t.replace(/<name val="[^"]*"/g, () => `<name val="${E}"`).replace(/formatCode="[^"]*"/g, () => `formatCode="&quot;&lt;/script&gt;&lt;script&gt;ufHit=1&quot;"`)], ['xl/worksheets/sheet1.xml', t => t.replace(/<f>[^<]*/g, () => `<f>HYPERLINK("javascript:window.ufHit=1",&quot;x&quot;)`.replace(/HYPERLINK\("([^"]*)"/, "HYPERLINK(&quot;$1&quot;"))]],
  'muster.odt': [['content.xml', t => t.replace(/font-name="[^"]*"/g, () => `font-name="${E}"`).replace(/<text:h[^>]*>/, m => `${m}<text:a xmlns:xlink="http://www.w3.org/1999/xlink" xlink:href="javascript:window.ufHit=1">${E}</text:a>`)]],
  'muster.pptx': [['ppt/slides/slide1.xml', t => t.replace(/<a:t>[^<]*/g, () => `<a:t>${E}`).replace(/name="[^"]*"/g, () => `name="${E}" descr="${E}"`)]],
};
for (const [n, ch] of Object.entries(evil)) {
  try {
    const z = unzip(fs.readFileSync(path.join(FX, n)));
    let changed = 0;
    for (const [p, f] of ch) { const e = z.find(x => x[0] === p); if (!e) continue; const a = e[1].toString('utf8'), b = f(a); if (a !== b) changed++; e[1] = Buffer.from(b, 'utf8'); }
    const d = open(mk.zip(z), n, org), html = d.render(d.listViews()[0].index).html; d.close();
    const extra = scriptsOf(html).filter(x => !known.has(x));
    for (const raw of [false, true]) {
      await reset(); c.csps.length = c.errs.length = 0;
      const cap = await c.load(html, raw), en = cap && (await c.ask('editing.enable')).value;
      await sleep(200);
      const links = await c.inFrame(`const l=[...document.querySelectorAll('a[href]')];l.forEach(a=>a.click());await sleep(150);return l.filter(a=>/script:/i.test(a.getAttribute('href'))).length`);
      const h = await hit();
      res(`${n} ${raw ? 'nur Richtlinie' : 'mit Reinigung'}`, h === false && en === true, `Treffer ${h}, geändert ${changed}, fremde Skripte ${extra.length}, javascript-Links ${links}, abgelehnt ${c.csps.length}`);
    }
  } catch (e) { res(n, false, e.message.slice(0, 200)); }
}

console.log('== Einfügen und Befehle im Bearbeiten-Modus');
{
  const d = open(fs.readFileSync(path.join(FX, 'muster.docx')), 'muster.docx', org);
  await reset(); await c.load(d.render(0).html); await c.ask('editing.enable'); c.csps.length = 0;
  const r = await c.inFrame(`const w=document.createTreeWalker(document.body,4);let n;while(n=w.nextNode())if(n.data.includes('Normaler Text')&&!n.parentElement.closest('script'))break;getSelection().collapse(n,3);document.dispatchEvent(new Event('selectionchange'));await sleep(50);
    const dt=new DataTransfer();dt.setData('text/html',${JSON.stringify(`<b>PASTE</b><a href="javascript:window.ufHit=1">l</a>` + inject)});dt.setData('text/plain','PASTE');
    n.parentElement.dispatchEvent(new ClipboardEvent('paste',{clipboardData:dt,bubbles:true,cancelable:true}));await sleep(200);
    return {da:document.body.textContent.includes('PASTE'),boese:document.querySelectorAll('[onerror],[onload],a[href^="javascript"],iframe').length}`);
  await c.ask('editing.paste', { text: 'P2', html: '<i>P2</i>' + inject }); await sleep(150);
  let h = await hit();
  const p2 = await c.inFrame(`return document.body.textContent.includes('P2')`);
  res('Einfügen aus der Zwischenablage', h === false, `Treffer ${h}, eingefügt ${p2}, ${JSON.stringify(r)}`);
  c.strict = true;
  const ev = await c.inFrame(`const o={};try{(0,eval)('window.ufHit=1');o.eval=1}catch{o.eval=0}try{Function('window.ufHit=1')();o.fn=1}catch{o.fn=0}try{setTimeout('window.ufHit=1',0)}catch{}const s=document.createElement('script');s.textContent='window.ufHit=1';document.body.append(s);try{const b=new Worker(URL.createObjectURL(new Blob(['1'])));o.worker=await new Promise(r=>{b.onerror=()=>r(0);setTimeout(()=>r(1),300)})}catch{o.worker=0}try{await fetch('https://example.org/');o.netz=1}catch{o.netz=0}try{o.speicher=!!parent.document}catch{o.speicher=0}await sleep(100);o.hit=!!window.ufHit;return o`);
  res('eval, Function, neues Skript, Worker, Netz, Speicher gesperrt', !Object.values(ev).some(Boolean), JSON.stringify(ev));
  d.close();
}
console.log(bad ? `${bad} FEHLER` : 'alles abgewehrt');
s.close(); process.exit(bad ? 1 : 0);
