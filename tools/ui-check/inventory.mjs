// Bestandsaufnahme der Oberfläche aus dem Code und Abdeckungstabelle aus Prüf-Rundgängen (tour.mjs).
//   node tools/ui-check/inventory.mjs [--seen <tour-ordner>,<tour-ordner>,…] [--out <datei.md>] [--json <datei.json>]
// Bestand: Ansichten (main.js VIEWS), Leiste/Blätter (index.html), jeder Knopf (h('button' …), ibtn, <button>), jeder
// Menüpunkt (label: T(…), [T(…), fn]), jeder Dialog (Ask.alert/confirm/prompt/folder, Formulare, eigene .ask-back).
// Abdeckung: ein Element gilt auf einem Gerät/Thema als geprüft, wenn sein Text dort sichtbar war (gesehen.json der
// Rundgänge: Beschriftungen der Bedienelemente, Dialogtexte, Überschriften). Geräte: PC = pc, Handy = phone/pcmob/emu,
// Server = server/url, Server-Handy = servermob/urlmob. Bedingungen im Code (Api.server, App.mobile, Api.desktop …)
// bestimmen, wo ein Element überhaupt vorkommt; Lücken bekommen einen Grund, soweit er aus dem Code folgt.
import fs from 'node:fs';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/(\w:)/, '$1')), '../..');
const argv = process.argv.slice(2);
const opt = (n, d) => { const i = argv.indexOf(n); return i >= 0 ? argv[i + 1] : d; };
const UI = path.join(ROOT, 'ui');
const items = [];
const add = (kind, text, file, line, src) => {
  text = (text || '').replace(/\\n/g, ' ').replace(/\s+/g, ' ').trim();
  if (!text || text.length < 2) return;
  items.push({ kind, text, file, line, cond: cond(src || '') });
};
// Bedingung aus der Zeile/Umgebung (grob, aber aus dem Code)
function cond(s) {
  const c = [];
  if (/Api\.server\s*\?|Api\.server\s*&&|if \(Api\.server\)/.test(s) && !/!Api\.server/.test(s)) c.push('server');
  if (/!Api\.server/.test(s)) c.push('nicht-server');
  if (/App\.mobile\s*&&\s*!Api\.server|phoneApp|phone\(\)\s*&&|phone\(\)\s*\?/.test(s)) c.push('handy-app');
  else if (/App\.mobile\s*\?|App\.mobile\s*&&|if \(App\.mobile\)/.test(s) && !/!App\.mobile/.test(s)) c.push('handy');
  if (/!App\.mobile/.test(s)) c.push('nicht-handy');
  if (/Api\.desktop/.test(s)) c.push('pc');
  if (/Api\.can\.(reveal|clipboard)/.test(s)) c.push('pc');
  if (/Api\.can\.share/.test(s)) c.push('handy-app');
  if (/catch|fail\(|Fehler|error/i.test(s)) c.push('fehlerfall');
  return c;
}
const strAt = (s, i) => { // erster T('…') bzw. Text-Literal ab Position i, nur innerhalb derselben Anweisung
  let seg = s.slice(i, i + 400);
  const semi = seg.search(/;\s*(\n|$)|\)\s*\)\s*;|\bconst |\bfunction /);
  if (semi > 0) seg = seg.slice(0, semi + 1);
  const m = seg.match(/T\('((?:[^'\\]|\\.)*)'|T\("((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.){3,})'/);
  return m ? (m[1] ?? m[2] ?? m[3]).replace(/\\'/g, "'") : '';
};
const lineOf = (s, i) => s.slice(0, i).split('\n').length;

// Ansichten
const main = fs.readFileSync(path.join(UI, 'js', 'main.js'), 'utf8');
const views = JSON.parse(main.match(/const VIEWS = (\[[^\]]+\])/)[1].replace(/'/g, '"'));
// sichtbarer Name der Ansicht (so steht sie in der Leiste bzw. Überschrift)
const VIEW_DE = { photos: 'Fotos', albums: 'Alben', map: 'Karte', docs: 'Dokumente', people: 'Personen', files: 'Dateien', folders: 'Foto-Ordner', phones: 'Handys', backup: 'Sichern', shares: 'Freigaben', users: 'Benutzer', tools: 'Ordnen', trash: 'Papierkorb', settings: 'Einstellungen' };
for (const v of views) add('Ansicht', VIEW_DE[v] || v, 'ui/js/main.js', lineOf(main, main.indexOf('const VIEWS')), v === 'shares' || v === 'users' ? 'Api.server ?' : v === 'backup' ? 'App.mobile && !Api.server' : '');

// index.html: Knöpfe und Leiste
const html = fs.readFileSync(path.join(UI, 'index.html'), 'utf8');
for (const m of html.matchAll(/<button\b([^>]*)>([\s\S]*?)<\/button>/g)) {
  const attrs = m[1], inner = m[2].replace(/<svg[\s\S]*?<\/svg>/g, '').replace(/<[^>]+>/g, ' ');
  const aria = attrs.match(/aria-label="([^"]+)"/)?.[1] || attrs.match(/title="([^"]+)"/)?.[1];
  const id = attrs.match(/id="([^"]+)"/)?.[1];
  const nav = /data-view|data-go/.test(attrs);
  add(nav ? 'Leiste' : 'Knopf', inner.trim() || aria || id, 'ui/index.html', lineOf(html, m.index), attrs);
}
// js
for (const f of fs.readdirSync(path.join(UI, 'js')).filter(f => f.endsWith('.js') && f !== 'i18n.js')) {
  const s = fs.readFileSync(path.join(UI, 'js', f), 'utf8');
  const rel = 'ui/js/' + f;
  const lineSrc = i => { const a = s.lastIndexOf('\n', i) + 1, b = s.indexOf('\n', i); return s.slice(Math.max(0, a - 200), b < 0 ? undefined : b); };
  for (const m of s.matchAll(/Ask\.(alert|confirm|prompt|folder|choose)\(/g)) { const t = strAt(s, m.index); add('Dialog', t || `Fehlermeldung (Ask.${m[1]} mit Text aus dem Fehler)`, rel, lineOf(s, m.index), (t ? '' : 'fehlerfall ') + lineSrc(m.index)); }
  if (f === 'nas.js') for (const m of s.matchAll(/\bform\(T\('/g)) add('Dialog', strAt(s, m.index), rel, lineOf(s, m.index), 'Api.server ? ' + lineSrc(m.index));
  for (const m of s.matchAll(/class: 'ask-back'/g)) add('Dialog', strAt(s, m.index) || 'eigenes Fenster', rel, lineOf(s, m.index), lineSrc(m.index));
  for (const m of s.matchAll(/h\('button'/g)) { const t = strAt(s, m.index); if (t) add('Knopf', t, rel, lineOf(s, m.index), lineSrc(m.index)); }
  for (const m of s.matchAll(/\bibtn\('i-[\w-]+',\s*/g)) add('Knopf', strAt(s, m.index + m[0].length), rel, lineOf(s, m.index), lineSrc(m.index));
  for (const m of s.matchAll(/\blabel: T\('/g)) add('Menüpunkt', strAt(s, m.index), rel, lineOf(s, m.index), lineSrc(m.index));
  for (const m of s.matchAll(/^\s*(?:[\w.?!&| ()]+\?\s*)?\[T\('/gm)) add('Menüpunkt', strAt(s, m.index), rel, lineOf(s, m.index), lineSrc(m.index));
}
// doppelte (gleicher Text, gleiche Art, gleiche Datei) zusammen
const uniq = new Map();
for (const it of items) { const k = it.kind + '|' + it.text + '|' + it.file; if (!uniq.has(k)) uniq.set(k, { ...it, lines: [it.line] }); else uniq.get(k).lines.push(it.line); }
const inv = [...uniq.values()];

// Abdeckung
const DEV = { PC: ['pc'], Handy: ['phone', 'pcmob', 'emu'], Server: ['server', 'url'], 'Server-Handy': ['servermob', 'urlmob'] };
const seenDirs = (opt('--seen') || '').split(',').filter(Boolean);
const seen = new Map();   // normierter Text -> Set("Gerät/Thema")
const norm = s => s.toLowerCase().replace(/[„“"'…]/g, '').replace(/\s+/g, ' ').trim();
for (const d of seenDirs) {
  const j = JSON.parse(fs.readFileSync(path.join(d, 'gesehen.json'), 'utf8'));
  for (const [label, where] of Object.entries(j)) {
    const k = norm(label);
    for (const w of where) { const [t, theme] = w.split('/'); const dev = Object.keys(DEV).find(x => DEV[x].includes(t)); if (dev) (seen.get(k) || seen.set(k, new Set()).get(k)).add(dev + '/' + theme); }
  }
}
const seenKeys = [...seen.keys()];
function covered(text) {
  const t = norm(text).replace(/\{\d\}/g, '\u0000');
  const parts = t.split('\u0000').filter(p => p.length >= 2);
  const out = new Set();
  const probe = parts.length ? parts.sort((a, b) => b.length - a.length)[0].slice(0, 60) : t.slice(0, 60);
  for (const k of seenKeys) if (k === t || k.includes(probe) || (probe.length > 12 && probe.includes(k) && k.length > 12)) for (const x of seen.get(k)) out.add(x);
  return out;
}
const applies = (it, dev) => {
  const c = it.cond;
  if (c.includes('server') && !dev.startsWith('Server')) return false;
  if (c.includes('nicht-server') && dev.startsWith('Server')) return false;
  if (c.includes('handy-app') && dev !== 'Handy') return false;
  if (c.includes('handy') && !(dev === 'Handy' || dev === 'Server-Handy')) return false;
  if (c.includes('nicht-handy') && (dev === 'Handy' || dev === 'Server-Handy')) return false;
  if (c.includes('pc') && dev !== 'PC') return false;
  return true;
};
const cols = Object.keys(DEV).flatMap(d => ['light', 'dark'].map(t => [d, t]));
const rows = inv.map(it => {
  const cov = seenDirs.length ? covered(it.text) : new Set();
  const cells = cols.map(([d, t]) => !applies(it, d) ? 'n/a' : cov.has(d + '/' + t) ? '✓' : '–');
  const gap = cells.some(c => c === '–');
  const why = !gap ? '' : it.cond.includes('fehlerfall') ? 'nur im Fehlerfall' : it.kind === 'Dialog' && !cov.size ? 'Dialog nicht erreicht' : cov.size ? 'nur auf manchen Geräten erreicht' : 'nicht erreicht';
  return { ...it, cells, why };
});
const stats = {
  elemente: rows.length,
  zellen: rows.reduce((a, r) => a + r.cells.filter(c => c !== 'n/a').length, 0),
  geprueft: rows.reduce((a, r) => a + r.cells.filter(c => c === '✓').length, 0),
};
const kinds = [...new Set(rows.map(r => r.kind))];
const md = ['# Bestandsaufnahme und Abdeckung der Oberfläche', '',
  `Aus dem Code erzeugt (tools/ui-check/inventory.mjs). ${rows.length} Elemente: ${kinds.map(k => `${rows.filter(r => r.kind === k).length} ${k}`).join(', ')}.`, '',
  seenDirs.length ? `Abdeckung aus ${seenDirs.length} Rundgang/Rundgängen: ${stats.geprueft} von ${stats.zellen} anwendbaren Zellen geprüft (${Math.round(100 * stats.geprueft / Math.max(1, stats.zellen))} %). ✓ = Text auf diesem Gerät/Thema sichtbar gewesen, – = nicht erreicht, n/a = gibt es dort nicht (laut Code).` : 'Ohne Rundgang-Daten (--seen): nur Bestand.', '',
  `| Art | Text | Stelle | ${cols.map(([d, t]) => `${d} ${t === 'light' ? 'hell' : 'dunkel'}`).join(' | ')} | Lücke |`,
  `|---|---|---|${cols.map(() => '---').join('|')}|---|`];
for (const r of rows.sort((a, b) => a.file.localeCompare(b.file) || a.line - b.line)) md.push(`| ${r.kind} | ${r.text.replace(/\|/g, '\\|').slice(0, 70)} | ${r.file}:${r.lines.slice(0, 3).join(',')} | ${r.cells.join(' | ')} | ${r.why} |`);
const out = opt('--out');
if (out) { fs.mkdirSync(path.dirname(out), { recursive: true }); fs.writeFileSync(out, md.join('\n') + '\n'); }
if (opt('--json')) fs.writeFileSync(opt('--json'), JSON.stringify(rows, null, 1));
console.log(`${rows.length} Elemente (${kinds.map(k => `${k} ${rows.filter(r => r.kind === k).length}`).join(', ')})` + (seenDirs.length ? `; geprüft ${stats.geprueft}/${stats.zellen} Zellen` : ''));
if (!out) for (const r of rows.slice(0, 20)) console.log(`  ${r.kind}: ${r.text.slice(0, 60)} (${r.file}:${r.line}) [${r.cond.join(',')}]`);
