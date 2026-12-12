// Kontrast der Farbwerte aus ui/css/app.css prüfen (WCAG AA: Text 4.5:1, Bedienelemente/Symbole 3:1), hell und dunkel.
//   node tools/contrast-check.js
const fs = require('fs');
const css = fs.readFileSync(require('path').join(__dirname, '..', 'ui', 'css', 'app.css'), 'utf8');
function block(re) {
  const m = css.match(re);
  if (!m) throw new Error('Farbblock nicht gefunden: ' + re);
  const o = {};
  for (const x of m[1].matchAll(/--([\w-]+):\s*(#[0-9a-fA-F]{3,8})/g)) o[x[1]] = x[2];
  return o;
}
const dark = block(/:root \{ color-scheme:dark;([\s\S]*?)\}/);
const light = { ...dark, ...block(/:root\[data-theme="light"\] \{ color-scheme:light;([\s\S]*?)\}/) };
const rgb = h => { h = h.slice(1); if (h.length <= 4) h = [...h].map(c => c + c).join(''); return [0, 2, 4].map(i => parseInt(h.slice(i, i + 2), 16)); };
const lum = h => { const [r, g, b] = rgb(h).map(v => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
// [Vordergrund, Hintergrund, Mindestwert, wofür]
const PAIRS = [
  ['fg', 'bg', 4.5, 'Text auf Hintergrund'], ['fg', 'panel', 4.5, 'Text auf Fläche'], ['fg', 'btn', 4.5, 'Text auf Knopf'], ['fg', 'btnh', 4.5, 'Text auf Knopf (Maus darüber)'],
  ['fg', 'brand-soft', 4.5, 'Text auf gewählter Zeile'], ['fg', 'warn-soft', 4.5, 'Text auf Warnung'], ['fg', 'tabh', 4.5, 'Text auf Zeile (Maus darüber)'],
  ['muted', 'bg', 4.5, 'Nebentext auf Hintergrund'], ['muted', 'panel', 4.5, 'Nebentext auf Fläche'], ['muted', 'btn', 4.5, 'Nebentext auf Knopf/Marke'], ['muted', 'brand-soft', 4.5, 'Nebentext auf gewählter Zeile'],
  ['brand', 'bg', 4.5, 'Verweis auf Hintergrund'], ['brand', 'panel', 4.5, 'Verweis auf Fläche'], ['brand', 'brand-soft', 4.5, 'Gewähltes (Chip, Menü)'], ['brand', 'tabh', 4.5, 'Verweis (Maus darüber)'],
  ['brand-ink', 'brand', 4.5, 'Text auf Hauptknopf'], ['brand-ink', 'brand-h', 4.5, 'Text auf Hauptknopf (Maus darüber)'], ['danger-ink', 'danger-fill', 4.5, 'Text auf Löschen-Knopf'],
  ['acc', 'bg', 4.5, 'Fehler/Löschen auf Hintergrund'], ['acc', 'panel', 4.5, 'Fehler/Löschen auf Fläche'],
  ['ok', 'bg', 4.5, '„gesichert“ auf Hintergrund'], ['ok', 'panel', 4.5, '„gesichert“ auf Fläche'],
  ['warn-ink', 'bg', 4.5, 'Warnung auf Hintergrund'], ['warn-ink', 'panel', 4.5, 'Warnung auf Fläche'], ['warn-ink', 'warn-soft', 4.5, '„neu“-Marke'],
  ['bg', 'fg', 4.5, 'Meldung unten (umgekehrt)'],
  ['inputb', 'bg', 3, 'Rand Eingabefeld / Schalter aus'], ['inputb', 'panel', 3, 'Rand Eingabefeld auf Fläche'], ['brand', 'bg', 3, 'Fokusrahmen'],
];
let bad = 0;
for (const [name, t] of [['hell', light], ['dunkel', dark]]) {
  for (const [f, b, min, what] of PAIRS) {
    if (!t[f] || !t[b]) { console.log(`FEHLT ${name}: --${f} / --${b}`); bad++; continue; }
    const r = ratio(t[f], t[b]);
    if (r < min) { bad++; console.log(`ZU WENIG ${name}: ${what} (--${f} ${t[f]} auf --${b} ${t[b]}) = ${r.toFixed(2)} < ${min}`); }
  }
}
console.log(bad ? `${bad} Paare unter dem Mindestwert` : `Kontrast ok: ${PAIRS.length} Paare × 2 (hell, dunkel), WCAG AA`);
process.exit(bad ? 1 : 0);
