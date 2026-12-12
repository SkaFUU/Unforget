// Zusatzpakete (Modelle) bauen und veroeffentlichen:  node tools/packs.mjs [--dry]
// Packt src-tauri/models in ZIP-Dateien (faces, ocr, clip), schreibt Groesse und SHA-256 nach
// src-tauri/crates/uf-core/src/packs.json (fest im Programm) und laedt die Dateien als Anhaenge des Releases
// „packs-<n>“ in SkaFUU/Unforget hoch (gh, angemeldet). Aendern sich Modelle: TAG erhoehen.
// --dry: nur bauen und packs.json schreiben.
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { execFileSync } from 'node:child_process';

const TAG = 'packs-1';
const REPO = 'SkaFUU/Unforget';
const root = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/(\w:)/, '$1')), '..');
const models = path.join(root, 'src-tauri', 'models');
const out = path.join(root, 'build', 'packs');
const dry = process.argv.includes('--dry');
const PACKS = [
  { id: 'faces', files: ['yunet.onnx', 'sface.onnx'] },
  { id: 'ocr', files: ['ocr/det.onnx', 'ocr/det.yml', 'ocr/rec.onnx', 'ocr/rec.yml'] },
  { id: 'clip', files: ['siglip2/clip.json', 'siglip2/text.onnx', 'siglip2/tokenizer.json', 'siglip2/vision.onnx'] },
];

// Veroeffentlichte Pakete sind unveraenderlich: die Apps pruefen gegen die Pruefsummen in packs.json.
// Neu packen ergibt andere Pruefsummen (Zeitstempel) – ein bestehendes Release darum nie ueberschreiben.
if (!dry) {
  let exists = true;
  try { execFileSync('gh', ['release', 'view', TAG, '-R', REPO], { stdio: 'ignore' }); } catch { exists = false; }
  if (exists) {
    console.error(`${TAG} ist schon veröffentlicht und bleibt unverändert. Neue Modelle: TAG in tools/packs.mjs erhöhen.`);
    process.exit(1);
  }
}
fs.mkdirSync(out, { recursive: true });
const list = [];
for (const p of PACKS) {
  const file = `unforget-${p.id}-${TAG.split('-')[1]}.zip`;
  const zip = path.join(out, file);
  fs.rmSync(zip, { force: true });
  for (const f of p.files) if (!fs.existsSync(path.join(models, f))) throw new Error('fehlt: ' + f);
  // tar.exe (Windows 10+) kann ZIP schreiben; Pfade relativ zu models/ mit „/“
  execFileSync('tar.exe', ['-a', '-c', '-f', zip, '-C', models, ...p.files], { stdio: 'inherit' });
  const buf = fs.readFileSync(zip);
  list.push({ id: p.id, file, size: buf.length, sha256: crypto.createHash('sha256').update(buf).digest('hex') });
  console.log(`${file}  ${(buf.length / 1e6).toFixed(1)} MB`);
}
const catalog = { base: `https://github.com/${REPO}/releases/download/${TAG}/`, packs: list };
// Probelauf: packs.json im Programm bleibt (sie gehoert zu den veroeffentlichten Dateien)
if (dry) {
  fs.writeFileSync(path.join(out, 'packs.dry.json'), JSON.stringify(catalog, null, 1) + '\n');
  console.log('Probelauf: build/packs/packs.dry.json');
  process.exit(0);
}
fs.writeFileSync(path.join(root, 'src-tauri', 'crates', 'uf-core', 'src', 'packs.json'), JSON.stringify(catalog, null, 1) + '\n');
console.log('packs.json geschrieben');

const gh = (...a) => execFileSync('gh', a, { stdio: ['ignore', 'pipe', 'pipe'] }).toString();
gh('release', 'create', TAG, '-R', REPO, '--title', 'Zusatzpakete ' + TAG, '--notes',
  'Modelle für Unforget am Handy (Gesichter, Texterkennung, Inhaltssuche). Werden von der App auf Wunsch geladen und mit fester Prüfsumme geprüft. Lizenzen: siehe licenses/ im Programm.', '--latest=false');
for (const p of list) gh('release', 'upload', TAG, path.join(out, p.file), '-R', REPO);
console.log('hochgeladen: ' + catalog.base);
