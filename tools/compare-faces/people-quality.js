// Qualitaet der Gruppierung (uf-core/cluster.rs) wie in der App messen – mit echten Aufnahmedaten.
// Ersetzt fuer geaenderte Teile den Golden-Test (golden.js prueft nur noch den Stand, der dem alten JavaScript gleicht).
// Aufruf: node tools/compare-faces/people-quality.js [variante …]
//   Varianten (Komma-getrennt kombinierbar): months=12 | split=win|long|none|<Monate> | births=first:P9+P13
//   | soft=<Abzug ausserhalb des Zeitfensters fuer Nicht-Kinder> (fehlt = streng wie frueher, 0 = kein Zeitfenster)
//   „Standard“ (keine Angabe) = Stand bis 0.1.11
// Voraussetzung (alles lokal, nur anonymisiert in %TEMP%\uf-faces):
//   labels.js (Grundwahrheit P1..P13), rust_cpu_list.json (Gesichter), dates.json (face_dates-Beispiel)
//   cargo build --release -p uf-core --example cluster
// Gemessen fuer 10 % und 30 % vorgegebene Namen (fest gewaehlt), Rest automatisch:
//   falsch   = automatisch einer falschen Person zugeordnet / zu ratende Gesichter
//   auto     = automatisch einer Person zugeordnet / zu ratende Gesichter
//   Gruppen  = unbenannte Gruppen je echter Person (Mittel ueber Personen mit offenen Gesichtern)
//   Karten   = wie Gruppen, aber Gruppen mit demselben Namensvorschlag zaehlen als eine Karte
//   Vorschlag falsch = Gesichter in Gruppen mit Vorschlag, die nicht die vorgeschlagene Person sind
const fs = require('fs');
const os = require('os');
const path = require('path');
const { execFileSync } = require('child_process');

const base = path.join(os.tmpdir(), 'uf-faces');
const L = JSON.parse(fs.readFileSync(path.join(base, 'labels.json'), 'utf8'));
const R = JSON.parse(fs.readFileSync(path.join(base, 'rust_cpu_list.json'), 'utf8'));
const A = JSON.parse(fs.readFileSync(path.join(base, 'old_list.json'), 'utf8'));
const D = JSON.parse(fs.readFileSync(path.join(base, 'dates.json'), 'utf8'));
const exe = path.join(__dirname, '../../src-tauri/target/release/examples/cluster.exe');

const iou = (a, b) => {
  const x1 = Math.max(a[0], b[0]), y1 = Math.max(a[1], b[1]);
  const x2 = Math.min(a[0] + a[2], b[0] + b[2]), y2 = Math.min(a[1] + a[3], b[1] + b[3]);
  const i = Math.max(0, x2 - x1) * Math.max(0, y2 - y1);
  return i / (a[2] * a[3] + b[2] * b[3] - i);
};
const faces = [], truth = new Map(), first = {};
R.photos.forEach((ph, p) => {
  const fa = A.photos[p]?.faces || [];
  (ph.faces || []).forEach((f, i) => {
    const id = p * 100 + i;
    faces.push({ id, item: p, t: D[p], d: f.emb, q: f.q });
    let best = -1, bi = 0.3;
    fa.forEach((a, j) => { const v = iou(a.bbox, f.bbox); if (v > bi) { bi = v; best = j; } });
    const lab = best >= 0 ? L[p].labels[best] : null;
    if (lab) { truth.set(id, lab); first[lab] = Math.min(first[lab] ?? Infinity, D[p]); }
  });
});

function variant(spec) {
  const v = { months: 12, split: null, births: null, soft: null, name: spec || 'Standard' };
  // „App“ = people.rs app_params (ab Personen 7): Zeitfenster weich 0.15, nicht an Zeitluecken teilen
  if (spec === 'App' || spec?.startsWith('App,')) { v.soft = 0.15; v.split = 'none'; spec = spec.slice(4); }
  for (const part of (spec || '').split(',').filter(Boolean)) {
    const [k, val] = part.split('=');
    if (k === 'months') v.months = +val;
    if (k === 'soft') v.soft = +val;
    if (k === 'split') v.split = val;
    if (k === 'births') v.births = Object.fromEntries(val.replace(/^first:/, '').split('+').map(p => [p, first[p]]));
  }
  return v;
}

function run(frac, v) {
  let seed = 7;
  const rnd = () => { seed = (seed * 16807) % 2147483647; return seed / 2147483647; };
  const labels = {}, test = [];
  for (const f of faces) {
    const t = truth.get(f.id);
    if (!t) continue;
    if (rnd() < frac) labels[f.id] = t; else test.push(f.id);
  }
  const inp = { faces, labels, threshold: 0.5, months: v.months, lib: null, prev: null, births: v.births, split: v.split, soft: v.soft, regroup: true };
  const fi = path.join(base, 'pq-in.json'), fo = path.join(base, 'pq-out.json');
  fs.writeFileSync(fi, JSON.stringify(inp));
  execFileSync(exe, [fi, fo], { stdio: ['ignore', 'ignore', 'ignore'] });
  const r = JSON.parse(fs.readFileSync(fo, 'utf8'));
  const where = new Map();
  for (const g of r.groups) for (const [id] of g.faces) where.set(id, g);
  let ok = 0, wrong = 0, sugWrong = 0, sugAll = 0;
  const groupsOf = new Map(), cardsOf = new Map();
  for (const id of test) {
    const t = truth.get(id), g = where.get(id);
    if (!g) continue;
    if (g.name) { if (g.name === t) ok++; else wrong++; continue; }
    if (!groupsOf.has(t)) { groupsOf.set(t, new Set()); cardsOf.set(t, new Set()); }
    groupsOf.get(t).add(g.id);
    cardsOf.get(t).add(g.suggest ? 's:' + g.suggest[0] : g.id);
    if (g.suggest) { sugAll++; if (g.suggest[0] !== t) sugWrong++; }
  }
  // Buendel-Karte „Alle uebernehmen“: richtig/falsch je Mindest-Aehnlichkeit zur vorgeschlagenen Person
  const testSet = new Set(test), bund = [];
  for (const g of r.groups) {
    if (g.name || !g.suggest || !g.ss) continue;
    g.faces.forEach(([id], j) => { if (testSet.has(id)) bund.push({ ok: truth.get(id) === g.suggest[0], ss: g.ss[j] }); });
  }
  const cut = c => { const k = bund.filter(b => b.ss >= c); return { n: k.length, wrong: k.filter(b => !b.ok).length, keep: k.filter(b => b.ok).length / Math.max(1, bund.filter(b => b.ok).length) }; };
  const cuts = [-1, 0.3, 0.35, 0.4, 0.45, 0.5].map(c => [c, cut(c)]);
  const avg = m => [...m.values()].reduce((s, x) => s + x.size, 0) / Math.max(1, m.size);
  const unnamed = r.groups.filter(g => !g.name).length;
  return { cuts, n: test.length, nw: wrong, wrong: wrong / test.length, auto: (ok + wrong) / test.length, groups: avg(groupsOf), cards: avg(cardsOf), sugWrong: sugAll ? sugWrong / sugAll : 0, unnamed };
}

const pct = x => (100 * x).toFixed(1).padStart(5) + ' %';
const specs = process.argv.slice(2);
const out = [];
for (const spec of specs.length ? specs : ['']) {
  const v = variant(spec);
  for (const frac of [0.1, 0.3]) {
    const m = run(frac, v);
    out.push(m);
    console.log(`${v.name.padEnd(34)} ${String(frac * 100).padStart(2)} % Namen · falsch ${pct(m.wrong)} (${m.nw}/${m.n}) · auto ${pct(m.auto)} · Gruppen/Person ${m.groups.toFixed(1).padStart(5)} · Karten/Person ${m.cards.toFixed(1).padStart(5)} · Vorschlag falsch ${pct(m.sugWrong)} · unbenannte Gruppen ${m.unnamed}`);
    if (process.env.PQ_CUTS) console.log('    „Alle übernehmen“ ab Ähnlichkeit: ' + m.cuts.map(([c, x]) => `${c < 0 ? 'alle' : c}: ${x.n} Gesichter, falsch ${pct(x.wrong / Math.max(1, x.n))}, richtige behalten ${pct(x.keep)}`).join(' | '));
  }
}
