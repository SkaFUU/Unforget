// Prüfsummen für den Rahmen zum Bearbeiten (src-tauri/crates/uf-app/src/editframe.rs): sein Lader und die festen
// Skripte von odr-core aus ui/vendor/odr. Nach jedem odr-Update und jeder Änderung am Lader:
//   node tools/odr-editframe.mjs --write     schreibt sie neu
//   node tools/odr-editframe.mjs             prüft nur (Fehler, wenn etwas nicht passt)
// Dazu: node tools/test-formats/edit.mjs (Bearbeiten, Sicherheit) laufen lassen.
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

export const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const RS = path.join(ROOT, 'src-tauri/crates/uf-app/src/editframe.rs');
const lf = s => s.replace(/\r\n/g, '\n');
export const sha = t => `sha256-${crypto.createHash('sha256').update(t, 'utf8').digest('base64')}`;
export const loader = () => /macro_rules! editframe_js \{ \(\) => \{ r#"([\s\S]*?)"# \}; \}/.exec(lf(fs.readFileSync(RS, 'utf8')))[1];
const HOST = /^\s*window\.odr = window\.odr \|\| \{\};\s*window\.odr\.hostOrigin = "[^"]*";?\s*$/;
export const scriptsOf = html => [...html.matchAll(/<script[^>]*>([\s\S]*?)<\/script>/g)].map(m => m[1]).filter(s => !HOST.test(s));

/** feste Skripte aus einem leeren Dokument je Art, das odr anlegen kann */
export async function odrHashes() {
  const { Odr } = await import(pathToFileURL(path.join(ROOT, 'ui/vendor/odr/index.js')).href);
  const { EDIT_CFG } = await import(pathToFileURL(path.join(ROOT, 'ui/js/docedit.js')).href);
  const odr = await Odr.load(), T = odr.enums.FileType, set = new Set();
  for (const k of Object.keys(T)) {
    let d;
    try { d = odr.create(T[k], { ...EDIT_CFG, hostOrigin: 'http://x', name: 'x' }); } catch { continue; } // nicht anlegbar
    for (const v of d.listViews()) for (const s of scriptsOf(d.render(v.index).html)) set.add(sha(s));
    d.close();
  }
  return [...set].sort();
}
export const csp = (list, js = loader()) => `default-src 'none'; script-src '${sha(js)}' ${list.map(s => `'${s}'`).join(' ')}; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; media-src data: blob:; base-uri 'none'; form-action 'none'`;

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const list = await odrHashes(), raw = fs.readFileSync(RS, 'utf8'), src = lf(raw);
  const neu = src.replace(/(\/\/ odr-hashes:start\n)[\s\S]*?(\/\/ odr-hashes:end)/, (_, a, b) =>
    `${a}pub const ODR_HASHES: &str = "${list.map(s => `'${s}'`).join(' ')}";\npub const LOADER_HASH: &str = "${sha(loader())}";\n${b}`);
  if (neu === src) console.log(`ok: ${list.length} Skripte von odr und der Lader passen`);
  else if (process.argv.includes('--write')) { fs.writeFileSync(RS, raw.includes('\r\n') ? neu.replace(/\n/g, '\r\n') : neu); console.log(`geschrieben: ${list.length} Skripte`); }
  else { console.error('FEHLER: Prüfsummen passen nicht – node tools/odr-editframe.mjs --write'); process.exit(1); }
}
