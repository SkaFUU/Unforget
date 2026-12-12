// Gruppierung vergleichen: die unveraenderte Funktion cluster() aus Sort My Pictures laeuft einmal mit den alten
// und einmal mit den neuen Merkmalen. Gezaehlt wird, wie oft zwei Gesichter in beiden Faellen gleich behandelt
// werden (gleiche Gruppe / verschiedene Gruppen).
// Aufruf: node tools/compare-faces/cluster.js <Pfad zu sort-my-pictures> [rust_cpu.json] [Schwelle 0.5]
const fs = require('fs');
const os = require('os');
const path = require('path');
const vm = require('vm');

const old = path.resolve(process.argv[2] || '');
const base = path.join(os.tmpdir(), 'uf-faces');
const A = JSON.parse(fs.readFileSync(path.join(base, 'old.json'), 'utf8'));
const B = JSON.parse(fs.readFileSync(path.join(base, process.argv[3] || 'rust_cpu.json'), 'utf8'));
const thr = +(process.argv[4] || 0.5);
const ctx = { Util: { idb: {} }, T: s => s, console };
vm.createContext(ctx);
vm.runInContext(fs.readFileSync(path.join(old, 'src/js/faces.js'), 'utf8').replace(/^const Faces =/m, 'var Faces ='), ctx);

const iou = (a, b) => {
  const x1 = Math.max(a[0], b[0]), y1 = Math.max(a[1], b[1]);
  const x2 = Math.min(a[0] + a[2], b[0] + b[2]), y2 = Math.min(a[1] + a[3], b[1] + b[3]);
  const i = Math.max(0, x2 - x1) * Math.max(0, y2 - y1);
  return i / (a[2] * a[3] + b[2] * b[3] - i);
};
// gemeinsame Gesichter (ueber die Lage zugeordnet), damit beide Laeufe dieselbe Menge gruppieren
const byFile = new Map(B.photos.map(p => [p.file, p]));
const pairs = [];
for (const pa of A.photos) {
  const fb = byFile.get(pa.file)?.faces || [];
  const used = new Set();
  for (const a of pa.faces || []) {
    let best = -1, bi = 0.3;
    fb.forEach((b, j) => { if (!used.has(j)) { const v = iou(a.bbox, b.bbox); if (v > bi) { bi = v; best = j; } } });
    if (best >= 0) { used.add(best); pairs.push({ file: pa.file, a, b: fb[best] }); }
  }
}
function groupsOf(pick) {
  const items = new Map(), cache = {};
  for (const p of pairs) {
    if (!items.has(p.file)) items.set(p.file, { path: p.file, size: 0, mtime: 0, isVideo: false, id: p.file, date: new Date(2024, 0, 1) });
    const it = items.get(p.file);
    const k = `${it.path}|0|0`;
    (cache[k] ||= []).push({ box: p[pick].bbox, d: Float32Array.from(p[pick].emb), q: p[pick].q });
  }
  const r = ctx.Faces.cluster([...items.values()], cache, {}, thr, null, 0, null);
  const g = new Map();
  r.groups.forEach((gr, gi) => gr.faces.forEach(f => g.set(f.id, gi)));
  return { g, n: r.groups.length, sizes: r.groups.map(x => x.faces.length).sort((a, b) => b - a) };
}
// Gesichts-IDs: Datei#Index in der Reihenfolge, in der sie oben eingetragen wurden
const ids = []; const cnt = new Map();
for (const p of pairs) { const i = cnt.get(p.file) || 0; cnt.set(p.file, i + 1); ids.push(`${p.file}#${i}`); }
function agreement(ga, gb) {
  let agree = 0, total = 0, togetherA = 0, togetherBoth = 0;
  for (let i = 0; i < ids.length; i++) for (let j = i + 1; j < ids.length; j++) {
    const sa = ga.g.get(ids[i]) === ga.g.get(ids[j]), sb = gb.g.get(ids[i]) === gb.g.get(ids[j]);
    total++; if (sa === sb) agree++;
    if (sa) { togetherA++; if (sb) togetherBoth++; }
  }
  return `Paare gleich behandelt ${(100 * agree / total).toFixed(2)} % · alt zusammen -> auch zusammen ${(100 * togetherBoth / togetherA).toFixed(1)} %`;
}
const ga = groupsOf('a'), gb = groupsOf('b');
console.log(`${ids.length} Gesichter, Schwelle ${thr}: alt ${ga.n} Gruppen, neu ${gb.n} Gruppen`);
console.log(`  Groesste Gruppen alt: ${ga.sizes.slice(0, 8).join(', ')} · neu: ${gb.sizes.slice(0, 8).join(', ')}`);
console.log(`  alt gegen neu:            ${agreement(ga, gb)}`);
// Rauschgrenze: alte Merkmale mit kleinem Rauschen (Kosinus ~0.995 wie zwischen alt und neu) gegen alt
let seed = 1;
const rnd = () => { seed = (seed * 16807) % 2147483647; return seed / 2147483647; };
const gauss = () => Math.sqrt(-2 * Math.log(rnd() + 1e-12)) * Math.cos(2 * Math.PI * rnd());
for (const sigma of [0.006, 0.009]) {
  const keep = pairs.map(p => p.b);
  pairs.forEach(p => {
    const v = p.a.emb.map(x => x + sigma * gauss());
    const n = Math.hypot(...v);
    p.b = { ...p.a, emb: v.map(x => x / n) };
  });
  const cs = pairs.map(p => p.a.emb.reduce((s, x, i) => s + x * p.b.emb[i], 0)).sort((x, y) => x - y);
  const gn = groupsOf('b');
  console.log(`  alt gegen alt+Rauschen (Kosinus Median ${cs[cs.length >> 1].toFixed(4)}): ${agreement(ga, gn)}`);
  pairs.forEach((p, i) => { p.b = keep[i]; });
}
