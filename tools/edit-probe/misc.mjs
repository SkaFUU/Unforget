// Prüfstand 6: Passwort bei allen Formaten, große Dateien, ZIP-Kopf der gespeicherten OpenDocument-Dateien
//   node tools/edit-probe/misc.mjs [Ordner für die Ausgaben]
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import * as mk from '../test-formats/makedocs.mjs';
import { unzip } from './zipread.mjs';
import { ROOT, open, hashes, serve, cdp, browser, at, sleep, fixZip } from './lib.mjs';

const FX = path.join(ROOT, 'tools', 'test-formats', 'office'), out = process.argv[2];
console.log('== Speichern mit Passwort, wieder öffnen');
for (const n of ['muster.docx', 'muster.xlsx', 'muster.pptx', 'muster.odt', 'muster.ods', 'muster.odp']) {
  try {
    const d = open(fs.readFileSync(path.join(FX, n)), n, 'http://x'), b = d.save('geheim'); d.close();
    let wrong = false; try { open(b, n, 'http://x', 'falsch').close(); } catch { wrong = true; }
    const e = open(b, n, 'http://x', 'geheim'), len = e.text().length, ed = e.isEditable(), again = e.save('geheim'); e.close();
    const f = open(again, n, 'http://x', 'geheim'); f.close();
    if (out) fs.writeFileSync(path.join(out, 'pw-' + n), /od.$/.test(n) ? fixZip(again) : again);
    console.log('  OK  ', n, `Text ${len}, bearbeitbar ${ed}, falsches Passwort abgelehnt ${wrong}`);
  } catch (e) { console.log('  FEHLT', n, e.message.slice(0, 200)); }
}

console.log('== große Dateien (Edge)');
const { s, port } = await serve([...hashes('http://x')], true), org = `http://127.0.0.1:${port}`;
browser('C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', 9415, fs.mkdtempSync(path.join(os.tmpdir(), 'uf-edit-')), org + '/');
const c = await cdp(9415, t => t.url.startsWith(org));
const S = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main';
const bigXlsx = rows => { const z = [...unzip(mk.dateXlsx())], f = z.find(x => x[0].endsWith('sheet1.xml')); let r = ''; for (let i = 1; i <= rows; i++) { r += `<row r="${i}">`; for (let k = 0; k < 10; k++) r += `<c r="${String.fromCharCode(65 + k)}${i}"><v>${i * k}</v></c>`; r += `<c r="K${i}"><f>SUM(A${i}:J${i})</f><v>0</v></c></row>`; } f[1] = `<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="${S}"><sheetData>${r}</sheetData></worksheet>`; return mk.zip(z); };
for (const [n, make, find] of [['gross-500.docx', () => mk.bigDocx(500, 1), 'Absatz 250 '], ['gross-5000.docx', () => mk.bigDocx(5000, 80), 'Absatz 2500 '], ['gross-1000.xlsx', () => bigXlsx(1000)], ['gross-5000.xlsx', () => bigXlsx(5000)]]) {
  try {
    const src = make(), t = [performance.now()], lap = () => { t.push(performance.now()); return Math.round(t.at(-1) - t.at(-2)); };
    const d = open(src, n, org), tOpen = lap(), html = d.render(d.listViews()[0].index).html, tRender = lap();
    const cap = await c.load(html), tLoad = lap(); await c.ask('editing.enable'); const tEnable = lap();
    if (!cap) throw new Error('Editor nicht bereit');
    if (find) { const p = await c.inFrame(at(find)); await c.click(p.x, p.y); await sleep(200); } else { await c.ask('editing.loadFormulas'); const p = await c.inFrame(`window.odr.goToCell(2,3);await sleep(200);const b=window.odr.sheet.cellAt(2,3).getBoundingClientRect();return{x:b.left+b.width/2,y:b.top+b.height/2}`); await c.click(p.x, p.y, 2); await sleep(200); }
    lap(); await c.type('1234567890'); const tType = lap(); await c.key('Enter', 'Enter', 13, 0, '\r'); await c.page('return 1'); const tEnter = lap();
    const ops = (await c.ask('editing.getOperations')).value, tOps = lap(); d.edit(ops); const tEdit = lap(), b = d.save(), tSave = lap(); d.close();
    console.log('  ', n, `${(src.length / 1e6).toFixed(1)} MB, HTML ${(html.length / 1e6).toFixed(1)} MB | öffnen ${tOpen}, aufbereiten ${tRender}, Editor bereit ${tLoad}, einschalten ${tEnable}, 10 Zeichen ${tType}, Enter ${tEnter}, abholen ${tOps}, anwenden ${tEdit}, speichern ${tSave} ms, ${JSON.parse(ops).ops.length} Änderungen, ${(b.length / 1e6).toFixed(1)} MB`);
  } catch (e) { console.log('  FEHLT', n, e.message.slice(0, 200)); }
}
s.close(); process.exit(0);
