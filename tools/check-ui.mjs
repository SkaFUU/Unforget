// Oberfläche vor jedem Paketbau prüfen: node --check für jede Datei in ui/js (Syntaxfehler legen sonst eine ganze
// Ansicht still lahm – 0.4: „await“ außerhalb einer async-Funktion in backup.js). Aufruf aus release.mjs, android.mjs,
// server-pack.sh; von Hand: node tools/check-ui.mjs   (Exit 1 bei Fehlern)
import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
const dir = path.join(path.dirname(new URL(import.meta.url).pathname.replace(/^\/(\w:)/, '$1')), '..', 'ui', 'js');
const bad = [];
// 1.4: auch die Fernseher-Seite (ui/tv)
const files = [...fs.readdirSync(dir).filter(f => f.endsWith('.js')), ...fs.readdirSync(path.join(dir, '..', 'tv')).filter(f => f.endsWith('.js')).map(f => path.join('..', 'tv', f))];
for (const f of files) {
  const r = spawnSync(process.execPath, ['--check', path.join(dir, f)], { encoding: 'utf8' });
  if (r.status !== 0) bad.push(`${f}: ${(r.stderr || '').split('\n').filter(l => /Error|^\s*\^|:\d+$/.test(l)).slice(0, 3).join(' | ')}`);
}
if (bad.length) {
  console.error(`Oberfläche: ${bad.length} von ${files.length} Dateien mit Syntaxfehler – kein Paket bauen:\n  ${bad.join('\n  ')}`);
  process.exit(1);
}
console.log(`Oberfläche: ${files.length} Dateien ohne Syntaxfehler (node --check)`);
