// 1.4 Formattest Dokument-Betrachter: fährt den echten Worker (ui/js/docworker.js mit OpenDocument.core aus ui/vendor/odr)
// in Node und prüft je Format, dass das Dokument aufgeht und der erwartete Text im HTML steht; dazu Passwort, kaputte,
// leere und falsche Dateien (saubere Fehlerart, kein Absturz) und die Zeit je Datei.
//   npm run vendor   (einmal, kopiert odr nach ui/vendor/odr)
//   node tools/test-formats/docview.mjs
// Testdateien: tools/test-formats/office/ (office.ps1); muster.odg und die kaputten Dateien entstehen hier.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import * as mk from './makedocs.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const dir = path.join(here, 'office');

// ---------- Worker in Node: self.onmessage / self.postMessage nachbilden ----------
const waiting = new Map();
let seq = 0;
globalThis.self = { postMessage: r => { const p = waiting.get(r.id); waiting.delete(r.id); p?.(r); } };
await import(pathToFileURL(path.join(here, '..', '..', 'ui', 'js', 'docworker.js')).href);
const call = (op, x = {}) => new Promise(res => { const id = ++seq; waiting.set(id, res); self.onmessage({ data: { id, op, ...x } }); });

// ODG (Zeichnung) entsteht von Hand (makedocs.mjs)
const odg = mk.odg();

// ---------- Fälle ----------
const file = n => fs.readFileSync(path.join(dir, n));
const docx = file('muster.docx');
const ok = (name, want, opt = {}) => ({ name, bytes: opt.bytes || file(name), want, ...opt });
const err = (name, bytes, error, opt = {}) => ({ name, bytes, error, ...opt });
const WORD = ['Mustervertrag Testdatei', 'Jänner', '850,00'];
const SHEET = ['Miete Jänner', 'Versicherung'];
const DATE = ['01.01.2024', '12:00'];
// BEKANNTER FEHLER in odr-core 7.18.0 (gap = Text, der richtig wäre): xls zeigt Datum und Uhrzeit als Rohzahl, xlsx das
// Standarddatum (Format 14) amerikanisch. Zählt nicht als Fehlschlag, solange die Ansicht darauf hinweist (dateGap).
// Behebt ein odr-Update den Fehler, schlägt der Fall an: dann dateGap (docworker.js), DATE_GAP (docview.js) und gap hier entfernen.
const gaps = [];
const SLIDES = ['Folie eins Testdatei', 'Folie zwei', 'Punkt zwei'];
const cases = [
  ok('muster.docx', WORD), ok('muster.odt', WORD), ok('muster.doc', WORD), ok('muster.rtf', WORD),
  ok('muster.xlsx', [...SHEET, ...DATE], { sheets: 3 }), ok('muster.xls', SHEET, { sheets: 3, gap: DATE }), ok('datum14.xlsx', ['Standarddatum Testdatei'], { bytes: mk.dateXlsx(), gap: ['31.01.2024'] }), ok('muster.ods', [...SHEET, ...DATE], { sheets: 3 }),
  ok('muster.pptx', SLIDES), ok('muster.ppt', SLIDES), ok('muster.odp', SLIDES),
  ok('muster.odg', ['Zeichnung Testdatei'], { bytes: odg }),
  ok('gross.docx', ['Absatz 1 ', 'Absatz 5000 '], { bytes: mk.bigDocx(5000, 80), label: 'gross.docx (5000 Absätze, 80 MB)' }),
  ok('passwort.docx', WORD, { pw: 'test' }),
  err('passwort.docx', file('passwort.docx'), 'password', { label: 'passwort.docx ohne Passwort' }),
  err('passwort.docx', file('passwort.docx'), 'wrongpw', { pw: 'falsch', label: 'passwort.docx falsches Passwort' }),
  err('kaputt.docx', docx.subarray(0, docx.length >> 1), 'broken'),
  err('leer.docx', Buffer.alloc(0), null),
  err('muell.xlsx', Buffer.from('das ist keine Tabelle, nur Text '.repeat(50)), null),
  err('bild.pptx', Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0]), null),
];

// Text im HTML: Tags weg, Entities auflösen, Leerraum zusammen
const plain = html => html.replace(/<script[\s\S]*?<\/script>|<style[\s\S]*?<\/style>/gi, ' ').replace(/<[^>]+>/g, '')
  .replace(/&#x([0-9a-f]+);/gi, (_, x) => String.fromCodePoint(parseInt(x, 16))).replace(/&#(\d+);/g, (_, x) => String.fromCodePoint(+x))
  .replace(/&nbsp;/g, ' ').replace(/&amp;/g, '&').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"').replace(/\s+/g, ' ');

let fail = 0;
for (const c of cases) {
  const label = c.label || c.name;
  const t0 = performance.now();
  const r = await call('open', { bytes: c.bytes.buffer.slice(c.bytes.byteOffset, c.bytes.byteOffset + c.bytes.length), name: c.name, pw: c.pw });
  let msg = '', good;
  if (c.want) {
    if (r.error) { good = false; msg = `Fehler ${r.error}: ${r.detail || ''}`; }
    else {
      const sheets = r.views.filter(v => v.kind === 'sheet');
      const shown = sheets.length ? sheets : [r.views.find(v => v.kind === 'document') || r.views[0]];
      let text = '', hint = false;
      for (const v of shown) { const h = await call('render', { doc: r.doc, index: v.index }); if (h.error) { text = null; msg = `render ${h.error}`; break; } text += plain(h.html); hint ||= h.dateGap; }
      const miss = text == null ? c.want : c.want.filter(w => !text.includes(w));
      const gap = (c.gap || []).filter(w => !text?.includes(w));
      if (gap.length) gaps.push(`${label}: ${gap.join(', ')}`);
      const fixed = !!c.gap && !gap.length, noHint = !!hint !== !!c.gap;
      good = !miss.length && !fixed && !noHint && (!c.sheets || sheets.length === c.sheets);
      msg = `${r.views.length} Ansicht(en) [${[...new Set(r.views.map(v => v.kind))].join(', ')}]` + (sheets.length ? `, ${sheets.length} Blätter` : '')
        + (miss.length ? `; fehlt: ${miss.join(' | ')}` : '') + (c.sheets && sheets.length !== c.sheets ? `; erwartet ${c.sheets} Blätter` : '')
        + (fixed ? '; odr zeigt das Datum jetzt richtig: Hinweis entfernen' : noHint ? `; Datumshinweis ${hint ? 'unnötig' : 'fehlt'}` : '');
    }
  } else if (c.error) {
    good = r.error === c.error;
    msg = `Fehler ${r.error || 'keiner'}` + (good ? '' : ` (erwartet ${c.error})`);
  } else {
    // falscher Inhalt: darf aufgehen (odr zeigt dann z. B. Text) oder einen sauberen Fehler melden – nur kein Absturz
    good = !r.fatal;
    msg = r.error ? `Fehler ${r.error}` : `geht auf: ${r.views.map(v => v.kind).join(', ')}`;
  }
  if (!good) fail++;
  console.log(`${good ? 'OK  ' : 'FEHL'} ${label.padEnd(34)} ${String(Math.round(performance.now() - t0)).padStart(5)} ms  ${msg}`);
}
await call('close');
if (gaps.length) console.log(`\nBEKANNTER FEHLER in odr-core 7.18.0: fehlt in ${gaps.join('; ')}`);
console.log(fail ? `\n${fail} Fehler` : `\nalle ${cases.length} Fälle OK`);
process.exit(fail ? 1 : 0);
