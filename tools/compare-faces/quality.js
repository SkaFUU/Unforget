// Qualitaet der Gesichtserkennung gegen echte Namen messen (alt = Sort My Pictures, neu = Unforget).
// Aufruf: node tools/compare-faces/quality.js <Pfad zu sort-my-pictures> [old_list.json] [rust_cpu_list.json]
// Testmenge: labels.js. Bewertet werden nur benannte Gesichter, die beide Verfahren gefunden haben.
//   1. Naechster Nachbar: hat das aehnlichste andere Gesicht denselben Namen?
//   2. Gruppieren ohne Namen (cluster() aus Sort My Pictures, Schwelle 0.5): Reinheit und Vollstaendigkeit
//   3. Wie in der App: 30 % der Namen vorgeben, werden die anderen richtig zugeordnet?
const fs = require('fs');
const os = require('os');
const path = require('path');
const vm = require('vm');

const old = path.resolve(process.argv[2] || '');
const base = path.join(os.tmpdir(), 'uf-faces');
const L = JSON.parse(fs.readFileSync(path.join(base, 'labels.json'), 'utf8'));
const A = JSON.parse(fs.readFileSync(path.join(base, process.argv[3] || 'old_list.json'), 'utf8'));
const B = JSON.parse(fs.readFileSync(path.join(base, process.argv[4] || 'rust_cpu_list.json'), 'utf8'));
const ctx = { Util: { idb: {} }, T: s => s, console };
vm.createContext(ctx);
vm.runInContext(fs.readFileSync(path.join(old, 'src/js/faces.js'), 'utf8').replace(/^const Faces =/m, 'var Faces ='), ctx);

const iou = (a, b) => {
  const x1 = Math.max(a[0], b[0]), y1 = Math.max(a[1], b[1]);
  const x2 = Math.min(a[0] + a[2], b[0] + b[2]), y2 = Math.min(a[1] + a[3], b[1] + b[3]);
  const i = Math.max(0, x2 - x1) * Math.max(0, y2 - y1);
  return i / (a[2] * a[3] + b[2] * b[3] - i);
};
const dot = (a, b) => { let s = 0; for (let i = 0; i < a.length; i++) s += a[i] * b[i]; return s; };

// Namen gehoeren zum Index der alten Erkennung; neue Gesichter ueber die Lage zuordnen
const faces = [];  // { photo, ia, ib, label }
let labeled = 0, missingOld = 0, missingNew = 0, sameIndex = 0;
L.forEach((x, p) => {
  const fa = A.photos[p]?.faces || [], fb = B.photos[p]?.faces || [];
  const mapB = new Map(), used = new Set();
  fa.forEach((a, i) => {
    let best = -1, bi = 0.3;
    fb.forEach((b, j) => { if (!used.has(j)) { const v = iou(a.bbox, b.bbox); if (v > bi) { bi = v; best = j; } } });
    if (best >= 0) { used.add(best); mapB.set(i, best); }
  });
  for (const [idx, label] of Object.entries(x.labels)) {
    labeled++;
    const i = +idx;
    if (i >= fa.length) { missingOld++; continue; }
    if (!mapB.has(i)) { missingNew++; continue; }
    if (mapB.get(i) === i) sameIndex++;
    faces.push({ photo: p, ia: i, ib: mapB.get(i), label });
  }
});
console.log(`${labeled} benannte Gesichter · bewertet ${faces.length} · alte Erkennung findet ${missingOld} nicht mehr (Index fehlt) · neue findet ${missingNew} nicht`);
console.log(`Index gleich wie alt (fuer den Import ueber den Index): ${sameIndex} / ${faces.length} (${(100 * sameIndex / faces.length).toFixed(1)} %)`);

function evaluate(R, key, tag) {
  const emb = f => R.photos[f.photo].faces[f[key]].emb;
  // 1. naechster Nachbar
  let nn = 0;
  const E = faces.map(emb);
  for (let i = 0; i < faces.length; i++) {
    let bj = -1, bs = -2;
    for (let j = 0; j < faces.length; j++) { if (j === i) continue; const s = dot(E[i], E[j]); if (s > bs) { bs = s; bj = j; } }
    if (faces[bj].label === faces[i].label) nn++;
  }
  // Fotos fuer cluster(): alle Gesichter dieser Fotos (auch unbenannte), wie in der App
  const items = [], cache = {};
  R.photos.forEach((ph, p) => {
    const it = { path: String(p), size: 0, mtime: 0, isVideo: false, id: String(p), date: new Date(2024, 0, 1) };
    items.push(it);
    cache[`${it.path}|0|0`] = (ph.faces || []).map(f => ({ box: f.bbox, d: Float32Array.from(f.emb), q: f.q }));
  });
  const idOf = f => `${f.photo}#${f[key]}`;
  // 2. ohne Namen
  const r = ctx.Faces.cluster(items, cache, {}, 0.5, null, 0, null);
  const g = new Map();
  r.groups.forEach((gr, gi) => gr.faces.forEach(x => g.set(x.id, gi)));
  let tp = 0, fp = 0, fn = 0;
  for (let i = 0; i < faces.length; i++) for (let j = i + 1; j < faces.length; j++) {
    const same = faces[i].label === faces[j].label, tog = g.get(idOf(faces[i])) === g.get(idOf(faces[j]));
    if (tog && same) tp++; else if (tog) fp++; else if (same) fn++;
  }
  // 3. 30 % Namen vorgeben (fest gewaehlt), Rest automatisch
  let seed = 7;
  const rnd = () => { seed = (seed * 16807) % 2147483647; return seed / 2147483647; };
  const names = {}, test = [];
  for (const f of faces) { if (rnd() < 0.3) names[idOf(f)] = f.label; else test.push(f); }
  const r2 = ctx.Faces.cluster(items, cache, names, 0.5, null, 0, null);
  const nameOf = new Map();
  r2.groups.forEach(gr => gr.faces.forEach(x => nameOf.set(x.id, gr.name || null)));
  let ok = 0, wrong = 0, open = 0;
  for (const f of test) { const n = nameOf.get(idOf(f)); if (!n) open++; else if (n === f.label) ok++; else wrong++; }
  const pct = (a, b) => (100 * a / b).toFixed(1) + ' %';
  console.log(`${tag}:`);
  console.log(`  1. naechster Nachbar richtig: ${pct(nn, faces.length)}`);
  console.log(`  2. ohne Namen: ${r.groups.length} Gruppen · Reinheit (Paare zusammen = gleiche Person) ${pct(tp, tp + fp)} · Vollstaendigkeit (gleiche Person zusammen) ${pct(tp, tp + fn)}`);
  console.log(`  3. 30 % vorgegeben: ${test.length} zu raten · richtig ${pct(ok, test.length)} · falsch ${pct(wrong, test.length)} · offen ${pct(open, test.length)}`);
}
evaluate(A, 'ia', `Alt (Sort My Pictures, ${A.photos.reduce((s, p) => s + (p.faces?.length || 0), 0)} Gesichter)`);
evaluate(B, 'ib', `Neu (Unforget ${B.mode}, ${B.photos.reduce((s, p) => s + (p.faces?.length || 0), 0)} Gesichter)`);
