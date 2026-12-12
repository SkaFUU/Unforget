// Liste der eingebauten Rust-Bibliotheken mit Lizenz:  node tools/third-party.mjs
// -> licenses/THIRD-PARTY-rust.txt (wird mit dem Programm ausgeliefert und unter „Über Unforget“ angezeigt).
// Vor jedem Release ausführen (tools/release.mjs macht das selbst).
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

const root = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/(\w:)/, '$1')), '..');
const meta = JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--offline', '--filter-platform', 'x86_64-pc-windows-msvc',
  '--manifest-path', path.join(root, 'src-tauri/Cargo.toml')], { encoding: 'utf8', maxBuffer: 256 * 1024 * 1024 }));
const used = new Set(meta.resolve.nodes.map(n => n.id));
const own = new Set(meta.workspace_members);
const pkgs = meta.packages.filter(p => used.has(p.id) && !own.has(p.id)).sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version));
const lines = pkgs.map(p => `${p.name} ${p.version}  —  ${p.license || (p.license_file ? 'siehe ' + p.license_file : '?')}${p.repository ? '  —  ' + p.repository : ''}`);
const counts = {};
for (const p of pkgs) counts[p.license || '?'] = (counts[p.license || '?'] || 0) + 1;
const out = `Unforget – eingebaute Rust-Bibliotheken / bundled Rust libraries (${pkgs.length})
Erzeugt mit tools/third-party.mjs aus Cargo.lock. Die Lizenztexte stehen bei den Projekten (Repository);
die häufigsten (MIT, Apache 2.0) sind in licenses/LICENSE-MIT.txt und licenses/LICENSE-Apache-2.0.txt.

Lizenzen / licenses:
${Object.entries(counts).sort((a, b) => b[1] - a[1]).map(([l, n]) => `  ${n.toString().padStart(4)}  ${l}`).join('\n')}

${lines.join('\n')}
`;
fs.writeFileSync(path.join(root, 'licenses/THIRD-PARTY-rust.txt'), out);
console.log(`${pkgs.length} Bibliotheken -> licenses/THIRD-PARTY-rust.txt`);
const odd = Object.keys(counts).filter(l => !/MIT|Apache-2\.0|BSD|ISC|Zlib|Unicode|MPL-2\.0|BSL-1\.0|CC0|Unlicense|0BSD|CDLA-Permissive/.test(l));
if (odd.length) console.log('Bitte prüfen:', odd.join(', '));
