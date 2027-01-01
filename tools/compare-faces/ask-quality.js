// Misst A4.15: Wie oft ordnet Unforget ohne Nachfrage richtig zu, und wie oft fragt es?
//
// Aufruf: node tools/compare-faces/ask-quality.js <liste.txt> <merkmale.json> <cluster.exe> [Ordner auslassen]
//   liste.txt      ein Bild je Zeile; Ordnername = Person (Forschungsdaten wie LFW, nie ins Repository)
//   merkmale.json  { photos: [{ faces: [{ bbox, emb, q }] }] } in derselben Reihenfolge
//   cluster.exe    cargo build --release -p uf-core --example cluster
//
// Je Durchgang: 25 Personen, je 2/5/10 Fotos benannt, dazu fremde Personen. Vier Ziehungen je Stufe. Wie in der App:
// erst ohne Namen gruppieren, dann benennen und mit den bisherigen Gruppen weiterrechnen.
// „noch offen“ = Gesichter benannter Personen, die (noch) in unbenannten Gruppen stecken.
'use strict';
const fs = require('fs'), os = require('os'), path = require('path');
const { execFileSync } = require('child_process');
const [listFile, featFile, exe, skip] = process.argv.slice(2);
if (!exe) { console.error('Aufruf: node ask-quality.js <liste.txt> <merkmale.json> <cluster.exe>'); process.exit(2); }

let seed = 1;
const rnd = () => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed / 2147483648; };
const shuffle = a => a.map(x => [rnd(), x]).sort((x, y) => x[0] - y[0]).map(x => x[1]);
const pc = (a, b) => b ? (100 * a / b).toFixed(1) + ' %' : '–';

// groesstes Gesicht je Bild = die Person des Ordners
const list = fs.readFileSync(listFile, 'utf8').split(/\r?\n/).filter(Boolean);
const by = new Map();
JSON.parse(fs.readFileSync(featFile, 'utf8')).photos.forEach((p, i) => {
  const f = (p.faces || []).reduce((a, b) => !a || b.bbox[2] * b.bbox[3] > a.bbox[2] * a.bbox[3] ? b : a, null);
  if (!f) return;
  const who = path.basename(path.dirname(list[i]));
  if (who === skip) return; // Sammelordner mit vielen Personen
  if (!by.has(who)) by.set(who, []);
  by.get(who).push({ id: i + 1, who, d: f.emb, q: f.q });
});
const big = [...by.keys()].filter(w => by.get(w).length >= 12), small = [...by.keys()].filter(w => by.get(w).length < 12);
if (big.length < 25) { console.error(`zu wenige Personen mit 12 Bildern: ${big.length}`); process.exit(2); }

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'uf-ask-'));
let bad = false;
for (const k of [2, 5, 10]) {
  const sum = { auto: 0, ask: 0, sure: 0, wrong: 0, open: 0, all: 0, sugg: 0 };
  for (let r = 0; r < 4; r++) {
    const b = shuffle(big), named = b.slice(0, 25), labels = {}, faces = [], who = {};
    for (const n of named) for (const f of shuffle(by.get(n)).slice(0, k)) labels[f.id] = n;
    for (const w of [...named, ...b.slice(25, 65), ...shuffle(small).slice(0, 900)]) for (const f of by.get(w)) {
      faces.push({ id: f.id, item: f.id, t: Date.UTC(2020, 0, 1) + rnd() * 2 * 365 * 864e5, d: f.d, q: f.q });
      who[f.id] = w;
    }
    faces.sort((x, y) => x.t - y.t);
    const inp = path.join(dir, 'in.json'), out = path.join(dir, 'out.json');
    const cluster = (labels, prev) => {
      fs.writeFileSync(inp, JSON.stringify({ faces, labels, lib: null, prev, births: {}, threshold: 0.5, months: 12, soft: 0.15, split: 'none', regroup: true }));
      execFileSync(exe, [inp, out], { stdio: 'pipe' });
      return JSON.parse(fs.readFileSync(out, 'utf8')).groups;
    };
    const prev = cluster({}, null).map(g => ({ name: null, faces: g.faces.filter(x => !labels[x[0]]).map(x => [x[0], true]) }));
    const isNamed = new Set(named);
    sum.all += faces.filter(f => isNamed.has(who[f.id]) && !labels[f.id]).length;
    for (const g of cluster(labels, prev)) if (!g.name) {
      if (g.suggest && g.suggest[1] >= 0.5) sum.sugg++;
      sum.open += g.faces.filter(x => isNamed.has(who[x[0]])).length;
    } else g.faces.forEach((x, i) => {
      if (!x[1]) return;
      sum.auto++;
      if (g.alts[i][1]) sum.ask++;
      else { sum.sure++; if (who[x[0]] !== g.name) sum.wrong++; }
    });
  }
  const ok = sum.auto > 0 && sum.wrong / sum.sure <= 0.01 && sum.ask / sum.auto <= 0.05;
  bad = bad || !ok;
  console.log(`${k} benannt: ${sum.auto} zugeordnet, ohne Frage richtig ${pc(sum.sure - sum.wrong, sum.sure)}, gefragt ${pc(sum.ask, sum.auto)}, noch offen ${pc(sum.open, sum.all)}, Vorschläge je Ziehung ${sum.sugg / 4} ${ok ? 'OK' : 'NICHT ERFÜLLT'}`);
}
fs.rmSync(dir, { recursive: true, force: true });
process.exit(bad ? 1 : 0);
