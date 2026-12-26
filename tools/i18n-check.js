// Prueft, ob es fuer alle deutschen Texte eine englische Uebersetzung gibt (aus Sort My Pictures uebernommen).
// Aufruf: node tools/i18n-check.js [--list] [--unused]
//   --list    fehlende Texte als JSON ausgeben
//   --unused  auch ungenutzte Uebersetzungen auflisten (viele stammen aus Sort My Pictures und kommen in M2/M3 wieder)
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const ui = path.join(__dirname, '..', 'ui');
const core = path.join(__dirname, '..', 'src-tauri');
const keys = new Set();
const add = s => { if (s && /[A-Za-zÄÖÜäöüß]/.test(s)) keys.add(s.trim()); };
const unq = s => s.replace(/\\n/g, '\n').replace(/\\'/g, "'").replace(/\\"/g, '"');

// 1. T('…') in den Skripten (auch T(a ? '…' : '…'))
// 1.4: auch die Fernseher-Seite (ui/tv)
for (const f of [...fs.readdirSync(path.join(ui, 'js')).map(n => path.join('js', n)), ...fs.readdirSync(path.join(ui, 'tv')).filter(n => n.endsWith('.js')).map(n => path.join('tv', n))]) {
  if (f.endsWith('i18n.js')) continue;
  const code = fs.readFileSync(path.join(ui, f), 'utf8');
  for (const m of code.matchAll(/\bT\(\s*((?:'(?:[^'\\]|\\.)*'\s*(?:[,)?:]|$)|[^)'"]*\?\s*'(?:[^'\\]|\\.)*'\s*:\s*'(?:[^'\\]|\\.)*'))/g)) {
    for (const s of m[1].matchAll(/'((?:[^'\\]|\\.)*)'/g)) add(unq(s[1]));
  }
}

// 2. Texte, die aus Rust kommen und in der Oberflaeche mit T(variable) uebersetzt werden:
//    Herkunft des Datums (dates.rs: SRC_*) und Fehlermeldungen an Bibliotheken (last_err)
const walk = d => fs.readdirSync(d, { withFileTypes: true }).flatMap(e => e.isDirectory() ? (e.name === 'target' || e.name === 'vendor' ? [] : walk(path.join(d, e.name))) : [path.join(d, e.name)]);
for (const f of walk(core).filter(f => f.endsWith('.rs'))) {
  const code = fs.readFileSync(f, 'utf8');
  for (const m of code.matchAll(/pub const SRC_\w+: &str = "([^"]+)"/g)) add(m[1]);
  for (const m of code.matchAll(/last_err=\?", \("([^"]+)"/g)) add(m[1]);
  for (const m of code.matchAll(/anyhow!\("([^"{]+)"\)/g)) if (f.includes('index.rs')) add(m[1]);
}

// 2b. Alle Meldungen aus Rust und Kotlin, die als Fehler bis zur Oberflaeche kommen koennen (bail!, anyhow!, Err("…"),
//     Err(format!(…)), .context, ok_or, invoke.reject, Exception("…")). Platzhalter {…} werden zu {}; uebersetzt werden
//     sie in i18n.js im Abschnitt RUST (I18n.msg setzt die Werte wieder ein). Ohne Tests, Beispiele und interne Texte.
const rustKeys = new Set();
const SKIP_RS = /[\\/](tests|examples)[\\/]|[\\/](protocol|scan|log)\.rs$/;
const norm = s => s.replace(/\{[^{}]*\}/g, '{}');
const addRust = s => { s = unq(s); if (/[A-Za-zÄÖÜäöü]{3,}/.test(s.replace(/\{\}/g, ''))) rustKeys.add(norm(s).trim()); };
for (const f of walk(core).filter(f => /\.(rs|kt)$/.test(f) && !SKIP_RS.test(f) && !f.includes('generated'))) {
  let code = fs.readFileSync(f, 'utf8');
  const t = code.search(/#\[cfg\(test\)\]\s*mod tests/);
  if (t >= 0) code = code.slice(0, t);
  const lit = '"((?:[^"\\\\]|\\\\.)*)"';
  for (const re of [
    new RegExp(`\\b(?:bail|anyhow)!\\(\\s*${lit}`, 'g'),
    new RegExp(`\\bErr\\(\\s*(?:format!\\(\\s*)?${lit}`, 'g'),
    new RegExp(`\\.(?:context|ok_or|expect_msg)\\(\\s*${lit}`, 'g'),
    new RegExp(`ok_or_else\\(\\|\\|\\s*(?:anyhow!\\(\\s*|format!\\(\\s*)?${lit}`, 'g'),
    new RegExp(`invoke\\.reject\\(\\s*${lit}`, 'g'),
    new RegExp(`Exception\\(\\s*${lit}`, 'g'),
  ]) for (const m of code.matchAll(re)) addRust(m[1]);
}

// Namen der Darstellungen (theme.js)
for (const m of fs.readFileSync(path.join(ui, 'js', 'theme.js'), 'utf8').matchAll(/\w+: \['([^']+)'/g)) add(m[1]);

// 3. Statisches HTML: Textknoten, title/placeholder/aria-label (Namen für Bildschirmleser)
let html = fs.readFileSync(path.join(ui, 'index.html'), 'utf8');
html = html.replace(/<script[\s\S]*?<\/script>|<style[\s\S]*?<\/style>|<svg[\s\S]*?<\/svg>/g, '');
for (const m of html.matchAll(/\s(?:title|placeholder|aria-label)="([^"]*)"/g)) add(m[1].replace(/&amp;/g, '&'));
for (const m of html.replace(/<[^>]+>/g, '\n').split('\n')) add(m.replace(/&amp;/g, '&').replace(/&nbsp;/g, ' '));

// Kennungen und Woerter, die in beiden Sprachen gleich sind
const SAME = ['EXIF', 'PXL_', 'DE', 'EN', 'English', 'Deutsch', 'Enter', 'Unforget', 'Sort My Pictures', 'OK', 'Name'];
for (const k of [...keys]) if (SAME.includes(k) || /^(#|i-)/.test(k)) keys.delete(k);

const ctx = { localStorage: { getItem: () => null, setItem() {} }, navigator: { language: 'de' } };
vm.createContext(ctx);
vm.runInContext(fs.readFileSync(path.join(ui, 'js', 'i18n.js'), 'utf8').replace(/^const I18n =/m, 'var I18n =').replace(/^const T =.*$/m, ''), ctx);
const EN = ctx.I18n.EN;
const RUST = ctx.I18n.RUST || {};
const rustMissing = [...rustKeys].filter(k => !(k in RUST) && !(k in EN)).sort();
const missing = [...keys].filter(k => !(k in EN)).sort().concat(rustMissing.map(k => k + '   [Rust/Kotlin]'));
if (process.argv.includes('--rust')) { console.log(JSON.stringify(rustMissing, null, 1)); process.exit(0); }
const unused = Object.keys(EN).filter(k => !keys.has(k));
if (process.argv.includes('--list')) { console.log(JSON.stringify(missing, null, 1)); process.exit(0); }
console.log(`${keys.size} Texte, ${missing.length} ohne Übersetzung, ${unused.length} Übersetzungen (noch) ungenutzt`);
for (const m of missing) console.log('  fehlt:', JSON.stringify(m));
if (process.argv.includes('--unused')) for (const u of unused) console.log('  ungenutzt:', JSON.stringify(u));
process.exit(missing.length ? 1 : 0);
