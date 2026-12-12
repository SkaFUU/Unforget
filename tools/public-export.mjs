// A8: öffentlichen Stand aus diesem (internen) Repo erzeugen – ein Ordner, der als erster Commit ins öffentliche Repo
// SkaFUU/Unforget geht (neue Geschichte, nichts aus der internen Geschichte).
//   node tools/public-export.mjs <zielordner> [--names <datei>]
// - nimmt nur eingecheckte Dateien (git ls-files), ohne die Ausschlüsse unten (interne Notizen, Prüfberichte,
//   Bildschirmfotos, Store-/Tester-Unterlagen, Regeln für die Entwicklung)
// - prüft jede Textdatei auf Angaben, die nicht öffentlich gehören (Heimnetz, Benutzerpfade, private Adressen …).
//   --names: Datei AUSSERHALB des Repos mit weiteren Wörtern (eins pro Zeile, z. B. Namen), die nirgends vorkommen dürfen
// - Exit 1 bei Funden; der Zielordner bleibt zum Ansehen liegen.
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

const root = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/(\w:)/, '$1')), '..');
const args = process.argv.slice(2);
const dst = args[0] && !args[0].startsWith('--') ? path.resolve(args[0]) : null;
const namesFile = args.includes('--names') ? args[args.indexOf('--names') + 1] : null;
if (!dst) { console.error('node tools/public-export.mjs <zielordner> [--names <datei>]'); process.exit(2); }
if (dst.startsWith(root + path.sep) || dst === root) { console.error('Ziel darf nicht im Repo liegen'); process.exit(2); }
if (fs.existsSync(dst) && fs.readdirSync(dst).length) { console.error('Ziel ist nicht leer: ' + dst); process.exit(2); }

// nicht öffentlich
const EXCLUDE = [
  /^CLAUDE\.md$/,
  /^docs\/(?!server-installation\.md$)/,            // Konzepte, Prüfberichte, Team-Board, Bildschirmfotos
  /^store\/(?!web\/|web-src\/|recht\/|grafik\/|versionshinweise\/|quellen\.md$|releases-readme(\.de)?\.md$)/,
  /^tools\/play-(publish|pack)/,                     // Play-Veröffentlichung (Konto des Herausgebers)
];
const git = (...a) => execFileSync('git', ['-C', root, ...a], { encoding: 'utf8', maxBuffer: 1 << 28 });
const files = git('ls-files', '-z').split('\0').filter(Boolean).filter(f => !EXCLUDE.some(r => r.test(f)));

// nur eingecheckter Stand: geänderte Dateien abbrechen (sonst landet Ungeprüftes im öffentlichen Repo)
const dirty = git('status', '--porcelain', '-z').split('\0').filter(Boolean).map(l => l.slice(3)).filter(f => files.includes(f));
// --vorschau: nur prüfen, mit dem Arbeitsstand (nie veröffentlichen)
if (dirty.length && !args.includes('--vorschau')) { console.error('Nicht eingecheckt:\n  ' + dirty.join('\n  ')); process.exit(2); }

// Was nicht öffentlich sein darf. Erlaubt bleiben Beispiel-Adressen (192.168.1.x), Platzhalter und die Kontaktadresse.
const RULES = [
  ['Heimnetz-Adresse', /\b192\.168\.(?!1\.\d|0\.\d|255\.255|x\b)\d{1,3}\.\d{1,3}\b/],
  ['Windows-Benutzerpfad', /[A-Za-z]:[\\/]+Users[\\/]+(?!<|%|\$|Public\b|USER|Name\b|x\b|anna\b)[A-Za-z0-9._-]+/i],
  ['Container-Nummer', /\b(pct (exec|enter|push|pull|stop|start|destroy|status|snapshot)|CT) ?1\d\d\b/],
  ['private Mail', /[A-Za-z0-9._%+-]+@(gmail|gmx|yahoo|hotmail|outlook|icloud|web)\.[a-z]+/i, /^licenses\//],
  ['zweiter Vorname', /\bFranz(?![\wäöüß])/],
  ['Geräte-Seriennummer', /\bP1128\d{6}\b/],
];
// Der Rechteinhaber steht nur in festen Formen (Copyright, Autor, Impressum/Anbieter) – dort ist der Name erlaubt
const OWNER = /Michael Thallmayer \(MT-Automation\)|MT-Automation, (Inhaber|owner) Michael Thallmayer/;
const extra = namesFile ? fs.readFileSync(namesFile, 'utf8').replace(/^﻿/, '').split(/\r?\n/).map(s => s.trim()).filter(Boolean) : [];
// dieses Script selbst enthält die erlaubten Formen als Muster
for (const w of extra) RULES.push(['Name aus --names', new RegExp(`\\b${w.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\b`, 'i'), /^tools\/public-export\.mjs$/, OWNER]);

const TEXT = /\.(md|txt|rs|toml|json|js|mjs|cjs|ts|html|css|svg|sh|ps1|py|kt|kts|xml|pro|yml|yaml|gradle|properties|conf|sql|csv|lock)$|^[^.]*$|\.gitignore$|\.gitattributes$/i;
const hits = [];
let bytes = 0;
for (const f of files) {
  const src = path.join(root, f), out = path.join(dst, f);
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.copyFileSync(src, out);
  bytes += fs.statSync(src).size;
  if (!TEXT.test(f)) continue;
  const lines = fs.readFileSync(src, 'utf8').split(/\r?\n/);
  lines.forEach((l, i) => {
    for (const [what, re, skipFile, okLine] of RULES) {
      if (skipFile?.test(f) || okLine?.test(l)) continue;
      if (re.test(l)) hits.push(`${f}:${i + 1}  ${what}: ${l.trim().slice(0, 140)}`);
    }
  });
}
console.log(`${files.length} Dateien (${(bytes / 1048576).toFixed(1)} MB) -> ${dst}`);
if (hits.length) {
  console.log(`\n${hits.length} Funde – vor dem Veröffentlichen beheben:`);
  for (const h of hits) console.log('  ' + h);
  process.exit(1);
}
console.log('Keine Funde.');
