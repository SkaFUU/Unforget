// Neue Übersetzungen in ui/js/i18n.js eintragen (am Ende der Liste EN). Vorhandene Schlüssel werden überschrieben gemeldet,
// nicht doppelt eingetragen.  Aufruf: node tools/i18n-add.js <datei.json>   ({ "Deutsch": "English", … })
const fs = require('fs');
const path = require('path');
const file = path.join(__dirname, '..', 'ui', 'js', 'i18n.js');
const add = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));
let src = fs.readFileSync(file, 'utf8');
const nl = src.includes('\r\n') ? '\r\n' : '\n';
const end = src.indexOf(nl + '  };' + nl + nl + "  const KEY = 'unforget.lang'");
if (end < 0) throw new Error('Ende der Liste EN nicht gefunden');
const q = s => "'" + s.replace(/\\/g, '\\\\').replace(/'/g, "\\'").replace(/\n/g, '\\n') + "'";
const lines = [];
let skipped = 0;
for (const [de, en] of Object.entries(add)) {
  if (src.includes(nl + '    ' + q(de) + ':') || src.includes(' ' + q(de) + ': ')) { skipped++; continue; }
  lines.push(`    ${q(de)}: ${q(en)},`);
}
if (lines.length) src = src.slice(0, end) + nl + lines.join(nl) + src.slice(end);
fs.writeFileSync(file, src);
console.log(`${lines.length} eingetragen, ${skipped} schon vorhanden`);
