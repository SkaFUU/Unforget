// Prüfstand 3: Geht beim Bearbeiten etwas verloren? Kleine Änderung im echten Editor, speichern, Teile der Datei vergleichen.
//   node tools/edit-probe/fidelity.mjs <Ordner mit komplex.*>   (danach complex.ps1 -Check öffnet die *-neu.* in Office)
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import * as mk from '../test-formats/makedocs.mjs';
import { unzip } from './zipread.mjs';
import { open, hashes, serve, cdp, browser, sleep, at, fixZip } from './lib.mjs';

const dir = process.argv[2], tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'uf-edit-'));
const { s, port } = await serve([...hashes('http://x')], true), org = `http://127.0.0.1:${port}`;
browser('C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', 9413, tmp, org + '/');
const c = await cdp(9413, t => t.url.startsWith(org));
const count = x => { const m = new Map(); for (const t of x.toString('utf8').matchAll(/<([A-Za-z][\w:.-]*)/g)) m.set(t[1], (m.get(t[1]) || 0) + 1); return m; };
const isXml = n => /\.(xml|rels|vml)$/i.test(n);

// Makro-Dateien: gleicher Inhalt mit einem Platzhalter als VBA-Teil (nur ob der Teil erhalten bleibt)
for (const [a, b, p, ct] of [['komplex.docx', 'makro.docm', 'word/vbaProject.bin', 'application/vnd.ms-word.document.macroEnabled.main+xml'], ['komplex.xlsx', 'makro.xlsm', 'xl/vbaProject.bin', 'application/vnd.ms-excel.sheet.macroEnabled.main+xml']]) {
  const z = unzip(fs.readFileSync(path.join(dir, a)));
  z.push([p, Buffer.from('Platzhalter VBA')]);
  const t = z.find(x => x[0] === '[Content_Types].xml');
  t[1] = Buffer.from(t[1].toString('utf8').replace(/application\/vnd\.openxmlformats-officedocument\.(wordprocessingml\.document|spreadsheetml\.sheet)\.main\+xml/, ct).replace('</Types>', `<Override PartName="/${p}" ContentType="application/vnd.ms-office.vbaProject"/></Types>`));
  fs.writeFileSync(path.join(dir, b), mk.zip(z));
}

for (const n of ['komplex.docx', 'komplex.odt', 'komplex.xlsx', 'komplex.ods', 'komplex.pptx', 'komplex.odp', 'makro.docm', 'makro.xlsm']) {
  console.log('==', n);
  try {
    const src = fs.readFileSync(path.join(dir, n)), d = open(src, n, org);
    if (!d.isEditable()) { console.log('   nicht bearbeitbar'); d.close(); continue; }
    if (!await c.load(d.render(d.listViews()[0].index).html)) throw new Error('Editor startet nicht');
    await c.ask('editing.enable');
    const sheet = /\.(xlsx|xlsm|ods)$/.test(n);
    if (sheet) {
      await c.ask('editing.loadFormulas');
      const p = await c.inFrame(`window.odr.goToCell(2,1);await sleep(100);const b=window.odr.sheet.cellAt(2,1).getBoundingClientRect();return{x:b.left+b.width/2,y:b.top+b.height/2}`);
      await c.click(p.x, p.y, 2); await sleep(120); await c.key('a', 'KeyA', 65, 2); await c.type('900.5'); await c.key('Enter', 'Enter', 13, 0, '\r');
    } else {
      const p = await c.inFrame(at(/pptx|odp/.test(n) ? 'Punkt zwei' : 'zum Bearbeiten'));
      if (!p) throw new Error('Text nicht gefunden');
      await c.click(p.x, p.y); await sleep(100); await c.key('End', 'End', 35); await c.type(' NEU');
    }
    await sleep(200);
    const ops = (await c.ask('editing.getOperations')).value;
    if (!JSON.parse(ops).ops.length) throw new Error('keine Änderung');
    d.edit(ops);
    const out = /od.$/.test(n) ? fixZip(d.save()) : Buffer.from(d.save()); d.close();
    fs.writeFileSync(path.join(dir, n.replace('.', '-neu.')), out);
    const A = new Map(unzip(src)), B = new Map(unzip(out));
    const gone = [...A.keys()].filter(k => !B.has(k)), add = [...B.keys()].filter(k => !A.has(k)), same = [...A.keys()].filter(k => B.has(k) && A.get(k).equals(B.get(k))).length;
    console.log(`   ${ops.slice(0, 200)}`);
    console.log(`   Teile ${A.size}, gleich ${same}, weg ${JSON.stringify(gone)}, neu ${JSON.stringify(add)}, Größe ${src.length} -> ${out.length}`);
    for (const k of A.keys()) {
      if (!B.has(k) || A.get(k).equals(B.get(k))) continue;
      const diff = [];
      if (isXml(k)) { const a = count(A.get(k)), b = count(B.get(k)); for (const t of new Set([...a.keys(), ...b.keys()])) if ((a.get(t) || 0) !== (b.get(t) || 0)) diff.push(`${t} ${a.get(t) || 0}->${b.get(t) || 0}`); }
      console.log(`   anders ${k}: ${A.get(k).length} -> ${B.get(k).length} ${isXml(k) ? (diff.join(', ') || 'gleiche Elemente') : 'BINÄR'}`);
    }
  } catch (e) { console.log('   FEHLT', e.message.slice(0, 300)); }
}
s.close(); process.exit(0);
