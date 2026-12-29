// Fremdbausteine der Oberfläche aus node_modules nach ui/vendor kopieren (npm run vendor, nach npm install).
// - Leaflet (BSD-2-Clause): Karte
// - zxing-wasm (MIT, darin ZXing-C++ Apache-2.0): QR-Scanner am Handy (ui/js/qrscan.js); IIFE-Ausgabe, damit sie ohne
//   Bundler als <script> läuft. Die WASM-Datei wird gegen die im Leser hinterlegte SHA-256 geprüft.
// - OpenDocument.core (MPL-2.0): Dokumente ansehen (ui/js/docview.js, Worker ui/js/docworker.js) – unverändert
//   nach ui/vendor/odr/
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const root = path.join(__dirname, '..');
const nm = p => path.join(root, 'node_modules', p);
const out = p => path.join(root, 'ui', 'vendor', p);

const copies = [
  ['leaflet/dist/leaflet.js', 'leaflet.js'],
  ['leaflet/dist/leaflet.css', 'leaflet.css'],
  ['zxing-wasm/dist/iife/reader/index.js', 'zxing-reader.js'],
  ['zxing-wasm/dist/reader/zxing_reader.wasm', 'zxing_reader.wasm'],
  ['@opendocument/odr-core/index.js', 'odr/index.js'],
  ['@opendocument/odr-core/odr-core.mjs', 'odr/odr-core.mjs'],
  ['@opendocument/odr-core/odr-core.wasm', 'odr/odr-core.wasm'],
];
fs.mkdirSync(out('odr'), { recursive: true });
for (const [from, to] of copies) {
  fs.copyFileSync(nm(from), out(to));
  console.log(`${from} -> ui/vendor/${to}`);
}
const want = /ZXING_WASM_SHA256=`([0-9a-f]{64})`/.exec(fs.readFileSync(out('zxing-reader.js'), 'utf8'))?.[1];
const have = crypto.createHash('sha256').update(fs.readFileSync(out('zxing_reader.wasm'))).digest('hex');
if (!want || want !== have) { console.error(`zxing_reader.wasm passt nicht zum Leser (${have} statt ${want})`); process.exit(1); }
console.log('zxing_reader.wasm: Prüfsumme passt');
