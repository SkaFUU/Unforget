// Funde mehrerer Rundgänge (tour.mjs) zusammenführen: gleiche Ursache (Prüfart + Element) über alle Ziele, Größen und
// Themen = ein Eintrag mit allen Stellen. Bilder werden nach <out>/bilder kopiert (eine Markierung je Eintrag).
//   node tools/ui-check/tour-merge.mjs <tour-ordner> [<tour-ordner> …] --out <ordner> [--min Optik|mittel|schwer]
import fs from 'node:fs';
import path from 'node:path';
const argv = process.argv.slice(2);
const opt = (n, d) => { const i = argv.indexOf(n); if (i < 0) return d; const v = argv[i + 1]; argv.splice(i, 2); return v; };
const OUT = path.resolve(opt('--out', 'tour-gesamt'));
const MIN = opt('--min', 'Optik');
const SEV = ['Blocker', 'schwer', 'mittel', 'Optik'];
const dirs = argv;
fs.mkdirSync(path.join(OUT, 'bilder'), { recursive: true });
const all = [];
for (const d of dirs) {
  const f = path.join(d, 'funde.json');
  if (!fs.existsSync(f)) { console.error('fehlt: ' + f); continue; }
  for (const x of JSON.parse(fs.readFileSync(f, 'utf8'))) all.push({ ...x, dir: d });
}
// Zustandsname ohne Rundgang-Zusatz („fotos~Art>Nur Fotos“ -> „fotos“) und ohne Ablauf-Präfix
const base = s => (s || '').split('~')[0].replace(/^ablauf:/, 'ablauf ');
const norm = s => (s || '').replace(/\d+(\.\d+)?/g, '#').replace(/„[^“]*“/g, '„…“');
const groups = new Map();
for (const f of all) {
  if (SEV.indexOf(f.sev) > SEV.indexOf(MIN)) continue;
  // Element-Signatur ohne Zähler; bei Meldungen ohne Element: Text der Meldung
  const key = [f.check, f.sig ? f.sig.replace(/:nth-child\(\d+\)/g, '') : norm(f.detail).slice(0, 100), f.check === 'ablauf' ? f.label : ''].join('|');
  let g = groups.get(key);
  if (!g) groups.set(key, g = { check: f.check, sev: f.sev, sig: f.sig, label: f.label, detail: f.detail, targets: new Set(), where: new Set(), states: new Set(), marks: [], n: 0 });
  g.n++;
  g.targets.add(f.target);
  g.where.add(`${f.target} ${f.size} ${f.theme}`);
  g.states.add(base(f.state));
  if (SEV.indexOf(f.sev) < SEV.indexOf(g.sev)) g.sev = f.sev;
  const img = f.mark ? f.mark.replace(/ #\d+$/, '') : f.shot;
  if (img && g.marks.length < 2) g.marks.push({ src: path.join(f.dir, img), n: f.mark?.match(/#(\d+)$/)?.[1] });
}
const list = [...groups.values()].sort((a, b) => SEV.indexOf(a.sev) - SEV.indexOf(b.sev) || b.targets.size - a.targets.size || b.n - a.n);
let i = 0;
for (const g of list) {
  g.id = 'T' + String(++i).padStart(3, '0');
  g.bilder = g.marks.filter(m => fs.existsSync(m.src)).map((m, k) => { const dst = `${g.id}-${k + 1}.png`; fs.copyFileSync(m.src, path.join(OUT, 'bilder', dst)); return dst + (m.n ? ` (Markierung ${m.n})` : ''); });
}
const esc = s => String(s || '').replace(/\|/g, '\\|').replace(/\n/g, ' ');
const md = [`# Automatische Funde (zusammengeführt)`, '', `Quellen: ${dirs.map(d => path.basename(d)).join(', ')} · ${all.length} Einzelstellen → ${list.length} Einträge (${SEV.map(s => `${s} ${list.filter(g => g.sev === s).length}`).join(', ')})`, '',
  '| ID | Schwere | Prüfung | Element | Befund | Zustände | Ziele · Stellen | Bild |', '|---|---|---|---|---|---|---|---|'];
for (const g of list) md.push(`| ${g.id} | ${g.sev} | ${g.check} | ${esc(g.sig)}${g.label ? ' „' + esc(g.label.slice(0, 40)) + '“' : ''} | ${esc(g.detail).slice(0, 220)} | ${esc([...g.states].slice(0, 5).join(', '))}${g.states.size > 5 ? ` (+${g.states.size - 5})` : ''} | ${[...g.targets].join(', ')} · ${g.n} | ${g.bilder.join(', ')} |`);
fs.writeFileSync(path.join(OUT, 'funde-gesamt.md'), md.join('\n') + '\n');
fs.writeFileSync(path.join(OUT, 'funde-gesamt.json'), JSON.stringify(list.map(g => ({ ...g, targets: [...g.targets], where: [...g.where], states: [...g.states], marks: undefined })), null, 1));
console.log(`${list.length} Einträge aus ${all.length} Stellen: ${SEV.map(s => `${s} ${list.filter(g => g.sev === s).length}`).join(', ')} → ${path.join(OUT, 'funde-gesamt.md')}`);
