// Neue Version veröffentlichen:  node tools/release.mjs "Was ist neu (kurz, wird in der App angezeigt)" [--dry]
// 1. Version vorher erhöhen: src-tauri/tauri.conf.json, src-tauri/Cargo.toml, package.json (alle gleich)
// 2. baut zwei Installer:
//      Unforget-Setup-<v>.exe   vollständig, mit Modell der Inhaltssuche (~300 MB) – für Neuinstallationen
//      Unforget-Update-<v>.exe  ohne Modell (~20 MB) – für die Updates in der App; das Modell bleibt beim
//                               Aktualisieren liegen (der Installer deinstalliert im Update-Modus nicht)
// 3. signiert das Update-Paket (Schlüssel: %APPDATA%\Unforget-Signierung, `npx tauri signer generate`)
//    und schreibt latest.json für den Tauri-Updater
// 4. legt das GitHub-Release v<version> in SkaFUU/Unforget an (braucht "gh", angemeldet);
//    (A8: das öffentliche Repo, früher SkaFUU/Unforget-Releases; fehlt es, bricht das Script ab)
//    Passwort des Signier-Schlüssels: Umgebungsvariable UNFORGET_UPDATE_KEY_PASS (nie im Repo)
// --dry: nur bauen und signieren (build/release/<version>), nichts hochladen
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync, execSync } from 'node:child_process';

const REPO = 'SkaFUU/Unforget';
// 1.2: Download-Adressen mit dem neuen Namen. Nur der alte Schlüssel linux-x86_64-server behält den alten Anfang –
// installierte 1.0-/1.1-Server (unforget-update.sh) lassen nur Pakete unter diesem zu; GitHub leitet ihn weiter.
// Neue Scripts lesen zuerst linux-x86_64-server-2 (neuer Anfang) und fallen auf den alten Schlüssel zurück.
const DL_REPO = 'SkaFUU/Unforget';
const DL_REPO_OLD = 'SkaFUU/Unforget-Releases';
const root = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/(\w:)/, '$1')), '..');
const args = process.argv.slice(2), dry = args.includes('--dry');
const notes = args.filter(a => !a.startsWith('--')).join(' ').trim();
const fail = m => { console.error(m); process.exit(1); };
const step = m => console.log(`\n== ${m}`);
if (!notes) fail('Bitte kurz angeben, was neu ist:  node tools/release.mjs "Neu: …"');

// Version überall gleich?
const conf = JSON.parse(fs.readFileSync(path.join(root, 'src-tauri/tauri.conf.json'), 'utf8'));
const version = conf.version;
const cargo = fs.readFileSync(path.join(root, 'src-tauri/Cargo.toml'), 'utf8').match(/^version\s*=\s*"([^"]+)"/m)?.[1];
const pkg = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8')).version;
if (cargo !== version || pkg !== version) fail(`Versionen passen nicht zusammen: tauri.conf ${version}, Cargo.toml ${cargo}, package.json ${pkg}`);

const keyFile = path.join(process.env.APPDATA ?? os.homedir(), 'Unforget-Signierung', 'unforget-update.key');
if (!fs.existsSync(keyFile)) fail(`Signier-Schlüssel fehlt: ${keyFile}`);
// A8: Schlüssel ist mit Passwort verschlüsselt; Passwort nur in der Benutzer-Umgebungsvariable (nie im Repo/Log)
if (!process.env.UNFORGET_UPDATE_KEY_PASS) fail('Umgebungsvariable UNFORGET_UPDATE_KEY_PASS fehlt (Passwort des Signier-Schlüssels).');
const model = path.join(root, 'src-tauri/models/siglip2');
if (!fs.existsSync(path.join(model, 'clip.json'))) fail('Modell der Inhaltssuche fehlt – zuerst tools/clip-model/prepare.ps1 ausführen.');

const gh = (...a) => execFileSync('gh', a, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
if (!dry) {
  try { gh('auth', 'status'); } catch { fail('gh ist nicht angemeldet: gh auth login'); }
  let exists = false;
  try { gh('release', 'view', `v${version}`, '--repo', REPO); exists = true; } catch { }
  if (exists) fail(`v${version} gibt es schon – zuerst die Version erhöhen.`);
}

// Tests vor jedem Release – auch der Formattest (alle Foto-/Videoformate: einlesen, drehen, zuschneiden, loeschen)
step('Tests (mit allen Formaten)');
execFileSync('powershell', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', path.join(root, 'tools/test-formats/make.ps1')], { stdio: 'inherit' });
try {
  // Oberfläche ohne Syntaxfehler (node --check, tools/check-ui.mjs) – vor jedem Paketbau
execFileSync(process.execPath, [path.join(root, 'tools', 'check-ui.mjs')], { stdio: 'inherit' });
execSync('cargo test --release -p uf-core', { cwd: path.join(root, 'src-tauri'), stdio: 'inherit' });
} catch {
  fail('Tests fehlgeschlagen – kein Release.');
}

step('Lizenzliste der Rust-Bibliotheken');
execFileSync(process.execPath, [path.join(root, 'tools/third-party.mjs')], { stdio: 'inherit' });

const nsis = path.join(root, 'src-tauri/target/release/bundle/nsis');
const out = path.join(root, 'build/release', version);
// alte Windows-Pakete weg; das Server-Paket (tools/server-pack.sh, auf Debian gebaut) bleibt liegen
const keepSrv = `unforget-server-${version}-linux-x64.tar.gz`;
fs.mkdirSync(out, { recursive: true });
for (const f of fs.readdirSync(out)) if (f !== keepSrv) fs.rmSync(path.join(out, f), { recursive: true, force: true });
const env = { ...process.env, TAURI_SIGNING_PRIVATE_KEY: fs.readFileSync(keyFile, 'utf8').trim(), TAURI_SIGNING_PRIVATE_KEY_PASSWORD: process.env.UNFORGET_UPDATE_KEY_PASS ?? '' };

// Ein Installer bauen; extra = zusätzliche Konfiguration (JSON-Merge-Patch auf tauri.conf.json)
function build(name, extra) {
  const cfg = path.join(os.tmpdir(), `unforget-release-${name}.json`);
  fs.writeFileSync(cfg, JSON.stringify({ bundle: { createUpdaterArtifacts: true, ...extra } }));
  fs.rmSync(nsis, { recursive: true, force: true });
  execSync(`npx tauri build --bundles nsis --config "${cfg}"`, { cwd: root, env, stdio: 'inherit' });
  const exe = fs.readdirSync(nsis).find(f => f.endsWith('-setup.exe'));
  if (!exe) fail('Installer nicht gefunden in ' + nsis);
  const dst = path.join(out, `Unforget-${name}-${version}.exe`);
  fs.copyFileSync(path.join(nsis, exe), dst);
  const sig = fs.readFileSync(path.join(nsis, exe + '.sig'), 'utf8').trim();
  console.log(`  → ${path.relative(root, dst)}  (${(fs.statSync(dst).size / 1048576).toFixed(1)} MB)`);
  return { file: dst, sig };
}

step('Vollständiger Installer (mit Modell)');
const full = build('Setup', {});
step('Update-Paket (ohne Modell)');
const upd = build('Update', { resources: { 'models/siglip2/': null } });
if (fs.statSync(upd.file).size > 100 * 1048576) fail('Update-Paket ist zu groß – ist das Modell doch enthalten?');

step('latest.json');
const latest = {
  version,
  notes,
  pub_date: new Date().toISOString(),
  platforms: {
    'windows-x86_64': { signature: upd.sig, url: `https://github.com/${DL_REPO}/releases/download/v${version}/${path.basename(upd.file)}` },
  },
};
// Server-Edition (Linux): mit tools/server-pack.sh auf Debian gebaut und nach build/release/<version>/ gelegt;
// hochgeladen unter festem Namen, damit .../releases/latest/download/unforget-server-linux-x64.tar.gz immer stimmt
const srvPack = path.join(out, `unforget-server-${version}-linux-x64.tar.gz`);
const srvFixed = path.join(out, 'unforget-server-linux-x64.tar.gz');
if (fs.existsSync(srvPack)) {
  fs.copyFileSync(srvPack, srvFixed);
  // 0.4.3: Server-Update über die Oberfläche – unforget-update holt Adresse und SHA-256 aus diesem Eintrag
  const sha = (await import('node:crypto')).createHash('sha256').update(fs.readFileSync(srvPack)).digest('hex');
  // signature leer: der Tauri-Updater der Windows-App liest jeden Eintrag als { url, signature } (prüft nur seinen eigenen)
  const srvUrl = repo => `https://github.com/${repo}/releases/download/v${version}/unforget-server-linux-x64.tar.gz`;
  latest.platforms['linux-x86_64-server'] = { url: srvUrl(DL_REPO_OLD), signature: '', sha256: sha };
  latest.platforms['linux-x86_64-server-2'] = { url: srvUrl(DL_REPO), signature: '', sha256: sha };
  console.log(`  Server-Paket: ${path.basename(srvPack)} (sha256 ${sha.slice(0, 12)}…)`);
}
else console.log(`  Hinweis: kein Server-Paket (${path.relative(root, srvPack)}) – Release ohne Linux-Download`);
fs.writeFileSync(path.join(out, 'latest.json'), JSON.stringify(latest, null, 2) + '\n');
console.log(`  → ${path.relative(root, out)}`);
if (dry) process.exit(0);

step(`GitHub-Release v${version} in ${REPO}`);
// nie automatisch anlegen: der Name entsteht durch Umbenennen (A8)
try { gh('repo', 'view', REPO); } catch { fail(`Repo ${REPO} nicht gefunden – kein Release.`); }
const srvNote = fs.existsSync(srvFixed) ? `\n**Server-Edition (Linux, Debian 12 x64)**\n- \`unforget-server-linux-x64.tar.gz\` laden, entpacken, \`sh install.sh\` (mit Windows-Freigaben: \`sh install.sh --nas\`). Anleitung: LIESMICH.md im Paket.\n` : '';
const body = `${notes}\n\n**Installieren (Windows)**\n- Neu installieren: \`${path.basename(full.file)}\` herunterladen und starten (enthält das Modell der Inhaltssuche, ~300 MB).\n- Bestehende Installationen aktualisieren sich in der App (*Einstellungen → Jetzt nach Updates suchen*); dafür ist \`${path.basename(upd.file)}\` da.\n${srvNote}`;
execFileSync('gh', ['release', 'create', `v${version}`, '--repo', REPO, '--title', `Unforget ${version}`, '--notes', body,
  full.file, upd.file, path.join(out, 'latest.json'), ...(fs.existsSync(srvFixed) ? [srvFixed] : [])], { stdio: 'inherit' });
console.log('Fertig.');
