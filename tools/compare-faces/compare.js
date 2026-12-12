// Gesichter von Sort My Pictures (old.json) mit Unforget (rust_<modus>.json) vergleichen.
// Aufruf: node tools/compare-faces/compare.js [rust_cpu.json]
// Zaehlt gefundene Gesichter, ordnet sie ueber die Lage (IoU) einander zu und vergleicht die 128 Merkmale (Kosinus).
// Zusaetzlich: Wuerde ein Gesicht mit den neuen Merkmalen derselben „Person“ (= aehnlichstes altes Gesicht) zugeordnet?
const fs = require('fs');
const os = require('os');
const path = require('path');

const base = path.join(os.tmpdir(), 'uf-faces');
const A = JSON.parse(fs.readFileSync(path.join(base, 'old.json'), 'utf8'));
const B = JSON.parse(fs.readFileSync(path.join(base, process.argv[2] || 'rust_cpu.json'), 'utf8'));
const byFile = new Map(B.photos.map(p => [p.file, p]));
const iou = (a, b) => {
  const x1 = Math.max(a[0], b[0]), y1 = Math.max(a[1], b[1]);
  const x2 = Math.min(a[0] + a[2], b[0] + b[2]), y2 = Math.min(a[1] + a[3], b[1] + b[3]);
  const i = Math.max(0, x2 - x1) * Math.max(0, y2 - y1);
  return i / (a[2] * a[3] + b[2] * b[3] - i);
};
const dot = (a, b) => { let s = 0; for (let i = 0; i < a.length; i++) s += a[i] * b[i]; return s; };

let nA = 0, nB = 0, matched = 0, sameOrder = 0;
const cos = [], ious = [], dq = [], onlyA = [], onlyB = [];
const pairs = [];
for (const pa of A.photos) {
  const pb = byFile.get(pa.file);
  const fa = pa.faces || [], fb = pb?.faces || [];
  nA += fa.length; nB += fb.length;
  const used = new Set();
  fa.forEach((a, i) => {
    let best = -1, bi = 0.3;
    fb.forEach((b, j) => { if (used.has(j)) return; const v = iou(a.bbox, b.bbox); if (v > bi) { bi = v; best = j; } });
    if (best < 0) { onlyA.push({ file: pa.file, q: a.q }); return; }
    used.add(best);
    matched++;
    if (best === i) sameOrder++;
    const b = fb[best];
    cos.push(dot(a.emb, b.emb)); ious.push(bi); dq.push(Math.abs(a.q - b.q));
    pairs.push([a, b]);
  });
  fb.forEach((b, j) => { if (!used.has(j)) onlyB.push({ file: pa.file, q: b.q }); });
}
const stat = v => { const s = [...v].sort((a, b) => a - b); return { min: s[0], p5: s[Math.floor(s.length * 0.05)], median: s[Math.floor(s.length / 2)], mean: s.reduce((a, x) => a + x, 0) / s.length }; };
const f = x => x.toFixed(4);
console.log(`Alt: ${nA} Gesichter (${(A.secs / A.photos.length).toFixed(3)} s/Foto) · Neu: ${nB} Gesichter (${(B.secs / B.photos.length).toFixed(3)} s/Foto, ${B.mode})`);
console.log(`Zugeordnet: ${matched}, gleiche Reihenfolge (Index) ${sameOrder}, nur alt ${onlyA.length}, nur neu ${onlyB.length}`);
const c = stat(cos), o = stat(ious), q = stat(dq);
console.log(`Kosinus der Merkmale: min ${f(c.min)} · 5% ${f(c.p5)} · Median ${f(c.median)} · Mittel ${f(c.mean)}`);
console.log(`Lage (IoU):           min ${f(o.min)} · Median ${f(o.median)} · Qualitaet |Δq| Median ${f(q.median)}, max ${f(Math.max(...dq))}`);
for (const x of onlyA) console.log(`  nur alt: ${x.file} q=${x.q}`);
for (const x of onlyB) console.log(`  nur neu: ${x.file} q=${x.q}`);
// Nachbarschaft: ist das aehnlichste andere Gesicht (alt) auch mit den neuen Merkmalen das aehnlichste?
let nn = 0, nnTotal = 0;
for (let i = 0; i < pairs.length; i++) {
  let bo = -1, bn = -1, so = -2, sn = -2;
  for (let j = 0; j < pairs.length; j++) {
    if (j === i) continue;
    const vo = dot(pairs[i][0].emb, pairs[j][0].emb), vn = dot(pairs[i][1].emb, pairs[j][1].emb);
    if (vo > so) { so = vo; bo = j; }
    if (vn > sn) { sn = vn; bn = j; }
  }
  nnTotal++; if (bo === bn) nn++;
}
console.log(`Aehnlichstes Nachbargesicht gleich: ${nn} / ${nnTotal} (${(100 * nn / nnTotal).toFixed(1)} %)`);
