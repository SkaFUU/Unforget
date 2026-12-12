// Gesichtsmodelle genau so uebernehmen, wie sie in Sort My Pictures eingebettet sind (gzip+Base64 in face-models.js).
// So rechnet Unforget mit denselben Modellen und die Ergebnisse bleiben vergleichbar.
// Aufruf: node tools/extract-models.js <Pfad zu sort-my-pictures/src/vendor/face-models.js>
const fs = require('fs');
const path = require('path');
const vm = require('vm');
const zlib = require('zlib');

const src = process.argv[2];
if (!src) { console.error('Pfad zu face-models.js angeben'); process.exit(1); }
const ctx = {};
vm.createContext(ctx);
vm.runInContext(fs.readFileSync(src, 'utf8').replace(/^const FACE_MODELS =/m, 'var FACE_MODELS ='), ctx);
const out = path.join(__dirname, '..', 'src-tauri', 'models');
fs.mkdirSync(out, { recursive: true });
for (const [k, name] of [['yunet', 'yunet.onnx'], ['sface', 'sface.onnx']]) {
  const buf = zlib.gunzipSync(Buffer.from(ctx.FACE_MODELS[k], 'base64'));
  fs.writeFileSync(path.join(out, name), buf);
  console.log(name, buf.length, 'Bytes');
}
