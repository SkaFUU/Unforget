// Testmenge aus einem Stand von Sort My Pictures: alle Fotos mit benannten Gesichtern.
// Namen werden durch P1, P2 … ersetzt; alles bleibt lokal in %TEMP%\uf-faces\labels.json.
// Aufruf: node tools/compare-faces/labels.js <Ordner mit _sortmypictures.json>
const fs = require('fs');
const os = require('os');
const path = require('path');

const dir = path.resolve(process.argv[2] || '');
const j = JSON.parse(fs.readFileSync(path.join(dir, '_sortmypictures.json'), 'utf8'));
const ids = new Map();
const files = new Map();  // relativer Pfad -> { index: Person }
for (const [k, v] of Object.entries(j.faceNames || {})) {
  if (!v || v[0] === '#' || v[0] === '!') continue;
  const i = k.lastIndexOf('#');
  const rel = k.slice(0, i), idx = +k.slice(i + 1);
  if (!ids.has(v)) ids.set(v, 'P' + (ids.size + 1));
  if (!files.has(rel)) files.set(rel, {});
  files.get(rel)[idx] = ids.get(v);
}
const list = [...files.keys()].sort().map(rel => ({ rel, path: path.join(dir, ...rel.split('/')), labels: files.get(rel) })).filter(x => fs.existsSync(x.path));
const out = path.join(os.tmpdir(), 'uf-faces');
fs.mkdirSync(out, { recursive: true });
fs.writeFileSync(path.join(out, 'labels.json'), JSON.stringify(list));
fs.writeFileSync(path.join(out, 'labels-list.txt'), list.map(x => x.path).join('\n'));
const per = {};
for (const x of list) for (const p of Object.values(x.labels)) per[p] = (per[p] || 0) + 1;
console.log(`${list.length} Fotos, ${Object.values(per).reduce((a, b) => a + b, 0)} benannte Gesichter, ${ids.size} Personen:`, Object.entries(per).sort((a, b) => b[1] - a[1]).map(([p, n]) => `${p}=${n}`).join(' '));
