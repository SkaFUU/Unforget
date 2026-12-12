// 0.4.3: Das Proxmox-Script (proxmox/unforget.sh) bringt den Updater als eingebettete Kopie mit (es wird per
// curl | bash geladen und hat sonst keine Dateien). Quelle ist server/unforget-update.sh – dieses Werkzeug schreibt sie
// in den Block zwischen  cat >"$1" <<'UPD'  und  UPD.
//   node tools/sync-updater.mjs          einsetzen
//   node tools/sync-updater.mjs --check  nur prüfen (Exit 1, wenn verschieden) – auch tools/server-pack.sh prüft das
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const src = path.join(root, 'server/unforget-update.sh');
const dst = path.join(root, 'proxmox/unforget.sh');
const lf = s => s.replace(/\r\n/g, '\n');
const upd = lf(fs.readFileSync(src, 'utf8'));
const pve = lf(fs.readFileSync(dst, 'utf8'));
if (/^UPD$/m.test(upd)) throw new Error('unforget-update.sh darf keine Zeile „UPD“ enthalten');
const start = "cat >\"$1\" <<'UPD'\n";
const a = pve.indexOf(start);
const b = pve.indexOf('\nUPD\n', a);
if (a < 0 || b < 0) throw new Error('Block <<\'UPD\' … UPD in unforget.sh nicht gefunden');
const next = pve.slice(0, a + start.length) + upd.replace(/\n$/, '') + pve.slice(b);
if (process.argv.includes('--check')) {
  if (next !== pve) { console.error('proxmox/unforget.sh: eingebetteter Updater veraltet – node tools/sync-updater.mjs'); process.exit(1); }
  console.log('Updater im Proxmox-Script aktuell');
} else {
  fs.writeFileSync(dst, next);
  console.log(next === pve ? 'unverändert' : 'Updater ins Proxmox-Script übernommen');
}
