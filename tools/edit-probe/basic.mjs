// Prüfstand 1: Editor im gesicherten Rahmen. node tools/edit-probe/basic.mjs [--chrome]
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import * as mk from '../test-formats/makedocs.mjs';
import { ROOT, odr, open, hashes, scriptsOf, serve, cdp, browser, sleep, at } from './lib.mjs';

const FX = path.join(ROOT, 'tools', 'test-formats', 'office'), tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'uf-edit-'));
const exe = process.argv.includes('--chrome') ? 'C:/Program Files/Google/Chrome/Application/chrome.exe' : 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
const known = hashes('http://x');
const { s, port } = await serve([...known], !process.argv.includes('--no-wasm'));
const org = `http://127.0.0.1:${port}`;
console.log('odr', odr.version(), '| feste Skripte', known.size, '| hängen an hostOrigin:', [...hashes(org)].some(x => !known.has(x)));
browser(exe, 9411, tmp, org + '/');
const c = await cdp(9411, t => t.url.startsWith(org));
const file = n => n === 'muster.odg' ? mk.odg() : fs.readFileSync(path.join(FX, n));
const res = (n, ok, more = '') => console.log(ok ? '  OK  ' : '  FEHLT', n, more);
const log = async () => console.log('   ', JSON.stringify({ abgelehnt: await c.page(`return window.got.filter(m=>m.type==='editRefused').map(m=>m.detail.reason+': '+m.detail.message)`), csp: [...new Set(c.csps.map(x => x.slice(0, 160)))], js: c.errs.slice(0, 3) }));

async function start(n, d) {
  const html = d.render(d.listViews()[0].index).html;
  const extra = scriptsOf(html).filter(x => !known.has(x));
  res('nur bekannte Skripte', !extra.length, extra.map(x => x.length + ':' + x.slice(0, 80)).join(' | '));
  c.csps.length = c.errs.length = 0;
  const cap = await c.load(html);
  res('Editor startet im Rahmen', !!cap, cap ? `Umfang ${cap.editing?.scope}, ${cap.editing?.gestures.length} Befehle` : [...c.csps, ...c.errs].slice(0, 3).join(' | ').slice(0, 300));
  res('enable', (await c.ask('editing.enable')).value === true);
}

for (const [n, find, pw] of [['muster.docx', 'Normaler Text'], ['muster.odt', 'Normaler Text'], ['passwort.docx', 'Normaler Text', 'test'], ['muster.pptx', 'Punkt zwei'], ['muster.odp', 'Punkt zwei'], ['muster.odg', 'Zeichnung Testdatei']]) {
  console.log('==', n);
  try {
    const d = open(file(n), n, org, pw);
    await start(n, d);
    const p = await c.inFrame(at(find));
    if (!p) { res('Text gefunden', false); continue; }
    await c.click(p.x, p.y); await sleep(100);
    await c.key('End', 'End', 35); await c.type(' NEU äöü€'); await sleep(100);
    await c.key('Enter', 'Enter', 13, 0, '\r'); await c.type('Zweiter Absatz neu'); await sleep(150);
    const ops = (await c.ask('editing.getOperations')).value, t0 = Date.now();
    d.edit(ops);
    const out = pw ? d.save(pw) : d.save(), ms = Date.now() - t0; d.close();
    const e = open(out, n, org, pw), txt = e.text(); e.close();
    res('gespeichert, neu geöffnet, Text da', txt.includes('NEU äöü€') && txt.includes('Zweiter Absatz neu'), `${ms} ms, ${ops.slice(0, 160)}`);
    if (pw) {
      let wrong = false;
      try { open(out, n, org, 'falsch').close(); } catch { wrong = true; }
      res('bleibt verschlüsselt', wrong && !Buffer.from(out).includes('word/document.xml'));
    }
    await log();
  } catch (e) { res('Ablauf', false, e.stack.split('\n').slice(0, 2).join(' ')); await log(); }
}
for (const n of ['muster.xlsx', 'muster.ods']) {
  console.log('==', n);
  try {
    const d = open(file(n), n, org);
    await start(n, d);
    res('Formelmodul lädt', (await c.ask('editing.loadFormulas')).value === true);
    console.log('   ', (await c.inFrame(`return [...document.querySelectorAll('td')].filter(t=>t.textContent.trim()&&t.offsetWidth).slice(0,40).map(t=>{const p=window.odr.sheet?.positionOf(t);return (p?p.column+','+p.row:'?')+'='+t.textContent.trim().slice(0,18)})`)).join(' | '));
    const cell = async (col, row, text) => {
      await c.inFrame(`window.odr.goToCell(${col},${row});await sleep(80);return 1`);
      const p = await c.inFrame(`const t=window.odr.sheet.cellAt(${col},${row});if(!t)return null;const b=t.getBoundingClientRect();return{x:b.left+b.width/2,y:b.top+b.height/2}`);
      if (!p) return false;
      await c.click(p.x, p.y, 2); await sleep(120);
      await c.key('a', 'KeyA', 65, 2); await c.type(text); await c.key('Enter', 'Enter', 13, 0, '\r'); await sleep(150);
      return true;
    };
    const g = await c.inFrame(`for(const t of document.querySelectorAll('td')){if(t.textContent.trim()==='Betrag')return window.odr.sheet.positionOf(t)}return null`);
    const show = async w => console.log('    ' + w, JSON.stringify(await c.inFrame(`return [0,1,2,3,4].map(i=>window.odr.sheet.cellAt(${g.column},${g.row}+i)?.textContent)`)));
    await show('vorher');
    await cell(g.column, g.row + 1, '1000,5'); await show('1000,5');
    await cell(g.column, g.row + 1, '1000.5'); await show('1000.5');
    await cell(g.column, g.row + 2, '=2*21+1'); await cell(0, 1, 'Text neu äöü'); await show('Formel');
    const ops = (await c.ask('editing.getOperations')).value;
    console.log('    ops', ops.slice(0, 700));
    d.edit(ops);
    const out = d.save(); d.close();
    const e = open(out, n, org), h = e.render(e.listViews()[0].index).html.replace(/<script[\s\S]*?<\/script>/g, ''); e.close();
    res('gespeichert, neu geöffnet', h.includes('Text neu äöü') && />43/.test(h), 'Summe ' + (h.match(/1166[.,]956|11\d\d[.,]\d+/g) || []).join());
    await log();
  } catch (e) { res('Ablauf', false, e.stack.split('\n').slice(0, 2).join(' ')); await log(); }
}
s.close();
process.exit(0);
