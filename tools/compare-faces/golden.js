// Golden-Test: die Gruppierung in Rust (uf-core/cluster.rs) muss dasselbe liefern wie cluster() aus Sort My Pictures.
// Gilt nur fuer den gemeinsamen Kern (Params::classic: Zeitfenster streng, Teilen an Zeitluecken, kein „regroup“).
// Was die App darueber hinaus anders macht (Geburtstag, weiches Zeitfenster, nicht teilen, Vorschlagsgruppen
// aufteilen, feste Kennungen) ist nicht mehr golden-gleich und wird mit people-quality.js gemessen.
// Aufruf: node tools/compare-faces/golden.js <Pfad zu sort-my-pictures> [rust_cpu_list.json]
// Eingabe: echte Gesichter (aus dem Qualitaetstest) mit Namen, '#none', '#ignore', '!Name', gemerkten Personen,
// Zeitfenster und einem Vorlauf (prev). Beide Ergebnisse werden Gesicht fuer Gesicht verglichen.
const fs = require('fs');
const os = require('os');
const path = require('path');
const vm = require('vm');
const { execFileSync } = require('child_process');

const old = path.resolve(process.argv[2] || '');
const base = path.join(os.tmpdir(), 'uf-faces');
const L = JSON.parse(fs.readFileSync(path.join(base, 'labels.json'), 'utf8'));
const R = JSON.parse(fs.readFileSync(path.join(base, process.argv[3] || 'rust_cpu_list.json'), 'utf8'));
const A = JSON.parse(fs.readFileSync(path.join(base, 'old_list.json'), 'utf8'));
const ctx = { Util: { idb: {} }, T: s => s, console };
vm.createContext(ctx);
vm.runInContext(fs.readFileSync(path.join(old, 'src/js/faces.js'), 'utf8').replace(/^const Faces =/m, 'var Faces ='), ctx);
const exe = path.join(__dirname, '../../src-tauri/target/release/examples/cluster.exe');

const iou = (a, b) => {
  const x1 = Math.max(a[0], b[0]), y1 = Math.max(a[1], b[1]);
  const x2 = Math.min(a[0] + a[2], b[0] + b[2]), y2 = Math.min(a[1] + a[3], b[1] + b[3]);
  const i = Math.max(0, x2 - x1) * Math.max(0, y2 - y1);
  return i / (a[2] * a[3] + b[2] * b[3] - i);
};
let seed = 11;
const rnd = () => { seed = (seed * 16807) % 2147483647; return seed / 2147483647; };

// Eingabe bauen: Fotos ueber ~6 Jahre verteilt, damit Zeitfenster und Halbjahre greifen
const faces = [], truth = new Map();
R.photos.forEach((ph, p) => {
  const t = Date.UTC(2020, 0, 1) + p * 1.3 * 864e5;
  const fa = A.photos[p]?.faces || [];
  (ph.faces || []).forEach((f, i) => {
    const id = p * 100 + i;
    faces.push({ id, item: p, t, d: f.emb, q: f.q });
    // echter Name ueber die alte Erkennung (Index) und die Lage
    let best = -1, bi = 0.3;
    fa.forEach((a, j) => { const v = iou(a.bbox, f.bbox); if (v > bi) { bi = v; best = j; } });
    const lab = best >= 0 ? L[p].labels[best] : null;
    if (lab) truth.set(id, lab);
  });
});
function labels(frac) {
  const out = {};
  for (const f of faces) {
    const r = rnd(), t = truth.get(f.id);
    if (t && r < frac) out[f.id] = t;
    else if (r > 0.97) out[f.id] = '#ignore';
    else if (r > 0.95) out[f.id] = '#none';
    else if (t && r > 0.93) out[f.id] = '!' + (t === 'P1' ? 'P2' : 'P1');
  }
  return out;
}
const libOf = names => {
  // gemerkte Person: P2 mit 20 Gesichtern, dazu eine Person, die hier gar nicht vorkommt
  const p2 = faces.filter(f => names[f.id] === 'P2').slice(0, 20).map(f => f.d);
  return { P2: p2, Fremd: faces.slice(0, 3).map(f => f.d) };
};

function runJs(inp) {
  const items = new Map(), cache = {};
  for (const f of inp.faces) {
    if (!items.has(f.item)) items.set(f.item, { path: String(f.item), size: 0, mtime: 0, isVideo: false, id: f.item, date: new Date(f.t) });
    (cache[`${f.item}|0|0`] ||= [])[f.id % 100] = { box: [0, 0, 0, 0], d: Float32Array.from(f.d), q: f.q };
  }
  const jsId = id => `${Math.floor(id / 100)}#${id % 100}`, numId = s => { const [a, b] = s.split('#'); return +a * 100 + +b; };
  const names = Object.fromEntries(Object.entries(inp.labels).map(([k, v]) => [jsId(+k), v]));
  const lib = inp.lib ? Object.fromEntries(Object.entries(inp.lib).map(([k, v]) => [k, v.map(x => Float32Array.from(x))])) : null;
  const prev = inp.prev ? { groups: inp.prev.map(g => ({ name: g.name, faces: g.faces.map(([id, auto]) => ({ id: jsId(id), auto })) })) } : null;
  const t = Date.now();
  const r = ctx.Faces.cluster([...items.values()], cache, names, inp.threshold, lib, inp.months, prev);
  console.log(`  JS: ${r.groups.length} Gruppen in ${Date.now() - t} ms`);
  return {
    groups: r.groups.map(g => ({ id: g.id, name: g.name, photos: g.photos, faces: g.faces.map(f => [numId(f.id), f.auto, f.auto ? f.sim : null]), suggest: g.suggest ? [g.suggest.name, g.suggest.sim] : null })),
    unassigned: r.unassigned.map(f => numId(f.id)),
    ignoredGroups: r.ignoredGroups.map(g => g.faces.map(f => numId(f.id))),
    anomalies: ctx.Faces.anomalies(r).length,
  };
}
function runRust(inp) {
  const fi = path.join(base, 'golden-in.json'), fo = path.join(base, 'golden-out.json');
  fs.writeFileSync(fi, JSON.stringify(inp));
  execFileSync(exe, [fi, fo], { stdio: ['ignore', 'ignore', 'inherit'] });
  return JSON.parse(fs.readFileSync(fo, 'utf8'));
}
function compare(a, b) {
  const diffs = [];
  if (a.groups.length !== b.groups.length) diffs.push(`Gruppen: ${a.groups.length} gegen ${b.groups.length}`);
  let simMax = 0, faceDiff = 0;
  const n = Math.min(a.groups.length, b.groups.length);
  for (let i = 0; i < n; i++) {
    const x = a.groups[i], y = b.groups[i];
    if (x.id !== y.id || x.name !== y.name || x.photos !== y.photos) diffs.push(`Gruppe ${i}: ${x.id}/${x.name}/${x.photos} gegen ${y.id}/${y.name}/${y.photos}`);
    if (x.faces.length !== y.faces.length) { faceDiff++; continue; }
    x.faces.forEach((f, j) => {
      const g = y.faces[j];
      if (f[0] !== g[0] || f[1] !== g[1]) faceDiff++;
      else if (f[2] != null) simMax = Math.max(simMax, Math.abs(f[2] - g[2]));
    });
    const sx = JSON.stringify(x.suggest?.[0] ?? null), sy = JSON.stringify(y.suggest?.[0] ?? null);
    if (sx !== sy || (x.suggest && Math.abs(x.suggest[1] - y.suggest[1]) > 1e-9)) diffs.push(`Vorschlag Gruppe ${i}: ${JSON.stringify(x.suggest)} gegen ${JSON.stringify(y.suggest)}`);
  }
  if (faceDiff) diffs.push(`${faceDiff} Gruppen mit anderen Gesichtern/Reihenfolge`);
  if (JSON.stringify(a.unassigned) !== JSON.stringify(b.unassigned)) diffs.push('Nicht zugeordnet unterschiedlich');
  if (JSON.stringify(a.ignoredGroups) !== JSON.stringify(b.ignoredGroups)) diffs.push('Ignorierte Gruppen unterschiedlich');
  if (a.anomalies !== b.anomalies) diffs.push(`Auffaelligkeiten: ${a.anomalies} gegen ${b.anomalies}`);
  return { diffs, simMax };
}

let ok = true;
const cases = [
  { name: 'ohne Namen, Schwelle 0.5', frac: 0, threshold: 0.5, months: 0 },
  { name: '30 % Namen, Zeitfenster 12', frac: 0.3, threshold: 0.5, months: 12 },
  { name: '30 % Namen + gemerkte Personen + Vorlauf', frac: 0.3, threshold: 0.45, months: 12, lib: true, prev: true },
  { name: '60 % Namen, Schwelle 0.6, ohne Zeitfenster', frac: 0.6, threshold: 0.6, months: 0 },
];
for (const c of cases) {
  console.log(`Fall: ${c.name}`);
  const names = labels(c.frac);
  const inp = { faces, labels: names, threshold: c.threshold, months: c.months, lib: c.lib ? libOf(names) : null, prev: null };
  if (c.prev) {
    // Vorlauf: Ergebnis mit etwas weniger Namen als „letztes Ergebnis“
    const fewer = Object.fromEntries(Object.entries(names).filter((_, i) => i % 3));
    const p = runJs({ ...inp, labels: fewer });
    inp.prev = p.groups.map(g => ({ name: g.name, faces: g.faces.map(f => [f[0], f[1]]) }));
  }
  const a = runJs(inp), b = runRust(inp);
  const { diffs, simMax } = compare(a, b);
  console.log(diffs.length ? '  ABWEICHUNG:\n    ' + diffs.slice(0, 8).join('\n    ') : `  identisch (${a.groups.length} Gruppen, Sicherheit max. Abweichung ${simMax.toExponential(1)})`);
  if (diffs.length) ok = false;
}
process.exit(ok ? 0 : 1);
