// Word-/odt-Dateien bearbeiten: der Teil ohne Oberfläche (läuft in docworker.js und in den Tests unter Node).
//   openEdit(odr, bytes, name, pw, hostOrigin) → { html, only: '' | 'tracked' | 'signed', hold }
//   build(odr, bytes, name, pw, ops)           → neuer Inhalt, zur Probe geöffnet und mit der Bearbeitung verglichen
// Die Bearbeitung wird immer auf die unveränderten Ausgangsbytes angewendet – ein zweiter Versuch baut nichts doppelt ein.
export const EDIT_CFG = { editable: true, allowExternalContent: false, keyboardShortcuts: true, spreadsheetLimit: { rows: 20000, columns: 500 }, spreadsheetCellLimit: 1000000 };

const u16 = (b, p) => b[p] | b[p + 1] << 8;
const u32 = (b, p) => (u16(b, p) | u16(b, p + 2) << 16) >>> 0;
const put16 = (b, p, v) => { b[p] = v & 255; b[p + 1] = v >> 8; };
const isZip = b => b[0] === 0x50 && b[1] === 0x4b;

/** Einträge aus dem Verzeichnis am Ende einer ZIP-Datei: { name, at (Verzeichnis), local, method, size (gepackt) } */
export function entries(b) {
  let e = b.length - 22;
  while (e >= 0 && u32(b, e) !== 0x06054b50) e--;
  if (e < 0) throw new Error('zip');
  const out = [], n = u16(b, e + 10), dec = new TextDecoder();
  for (let k = 0, p = u32(b, e + 16); k < n; k++) {
    if (u32(b, p) !== 0x02014b50) throw new Error('zip');
    const ln = u16(b, p + 28);
    out.push({ name: dec.decode(b.subarray(p + 46, p + 46 + ln)), at: p, local: u32(b, p + 42), method: u16(b, p + 10), size: u32(b, p + 20) });
    p += 46 + ln + u16(b, p + 30) + u16(b, p + 32);
  }
  return out;
}

/** odr-core 7.18.0 schreibt im ZIP-Kopf „Version 0“ – Microsoft Office hält odt dann für beschädigt. Version 2.0
 *  eintragen (nach einem odr-Update prüfen, ob das noch nötig ist). */
export function fixZip(b) {
  if (!isZip(b)) return b; // mit Passwort: docx liegt in einem OLE-Behälter
  for (const x of entries(b)) {
    if (u16(b, x.at + 4) === 0) put16(b, x.at + 4, 20);
    if (u16(b, x.at + 6) === 0) put16(b, x.at + 6, 20);
    if (u16(b, x.local + 4) === 0) put16(b, x.local + 4, 20);
  }
  return b;
}

async function textOf(b, x) {
  const s = x.local + 30 + u16(b, x.local + 26) + u16(b, x.local + 28), raw = b.subarray(s, s + x.size);
  if (x.method === 0) return new TextDecoder().decode(raw);
  return new Response(new Blob([raw]).stream().pipeThrough(new DecompressionStream('deflate-raw'))).text();
}

/** Teile einer digitalen Unterschrift. Word und LibreOffice legen sie in docx unter _xmlsignatures/ ab, andere Programme
 *  (Paket-Signatur von Windows) woanders – dort zählt die Art aus [Content_Types].xml. */
const SIGTYPE = 'application/vnd.openxmlformats-package.digital-signature-';
async function sigParts(b, l = entries(b)) {
  const out = new Set(l.filter(x => /^_xmlsignatures\/|^META-INF\/[^/]*signatures[^/]*\.xml$/i.test(x.name)).map(x => x.name));
  const ct = l.find(x => x.name === '[Content_Types].xml');
  if (ct) {
    const part = new Set(), ext = new Set();
    for (const [t] of (await textOf(b, ct)).matchAll(/<(?:\w+:)?(?:Override|Default)\b[^>]*>/g)) {
      if (!t.includes(SIGTYPE)) continue;
      const p = /\bPartName\s*=\s*["']\/([^"']+)/.exec(t), e = /\bExtension\s*=\s*["']([^"']+)/.exec(t);
      if (p) part.add(p[1].toLowerCase()); else if (e) ext.add(e[1].toLowerCase());
    }
    for (const x of l) if (part.has(x.name.toLowerCase()) || ext.has(/\.([^./]+)$/.exec(x.name)?.[1].toLowerCase())) out.add(x.name);
    for (const n of [...out]) { const r = n.replace(/([^/]+)$/, '_rels/$1.rels'); if (l.some(x => x.name === r)) out.add(r); }
  }
  return out;
}

const crc32 = b => { let c = -1; for (const v of b) { c ^= v; for (let k = 0; k < 8; k++) c = c >>> 1 ^ (c & 1 ? 0xedb88320 : 0); } return ~c; };
const put32 = (b, p, v) => { put16(b, p, v); put16(b, p + 2, v >>> 16); };
/** Datei ohne die Unterschrift: sie gilt nach einer Änderung nicht mehr, Office meldete sonst eine ungültige Unterschrift */
async function unsign(b) {
  const all = entries(b), sig = await sigParts(b, all);
  if (!sig.size) return b;
  const files = [], dir = [];
  let at = 0;
  for (const x of all) {
    if (sig.has(x.name)) continue;
    const ln = u16(b, x.at + 28), name = b.subarray(x.at + 46, x.at + 46 + ln), s = x.local + 30 + u16(b, x.local + 26) + u16(b, x.local + 28);
    let raw = b.subarray(s, s + x.size), text;
    if (x.name === '_rels/.rels') text = (await textOf(b, x)).replace(/<(?:\w+:)?Relationship\b[^>]*\/digital-signature\/origin["'][^>]*>(?:\s*<\/(?:\w+:)?Relationship>)?/g, '');
    if (x.name === '[Content_Types].xml') text = (await textOf(b, x)).replace(/<(?:\w+:)?(?:Override|Default)\b[^>]*>(?:\s*<\/(?:\w+:)?(?:Override|Default)>)?/g, t => t.includes(SIGTYPE) ? '' : t);
    if (x.name === 'META-INF/manifest.xml') text = (await textOf(b, x)).replace(/<manifest:file-entry\b[^>]*full-path="META-INF\/[^"/]*signatures[^"/]*\.xml"[^>]*>(?:\s*<\/manifest:file-entry>)?/gi, '');
    // Kopf aus dem Verzeichnis neu schreiben: ohne Zusatzfelder und ohne nachgestellte Größen (Bit 3)
    const c = new Uint8Array(46 + ln); c.set(b.subarray(x.at, x.at + 46)); c.set(name, 46);
    put16(c, 8, u16(c, 8) & ~8); put16(c, 30, 0); put16(c, 32, 0); put32(c, 42, at);
    if (text !== undefined) { raw = new TextEncoder().encode(text); put16(c, 10, 0); put32(c, 16, crc32(raw)); put32(c, 20, raw.length); put32(c, 24, raw.length); }
    const h = new Uint8Array(30 + ln); put32(h, 0, 0x04034b50); h.set(c.subarray(6, 30), 4); put16(h, 28, 0); h.set(name, 30);
    files.push(h, raw); dir.push(c); at += h.length + raw.length;
  }
  const end = new Uint8Array(22), size = dir.reduce((n, c) => n + c.length, 0);
  put32(end, 0, 0x06054b50); put16(end, 8, dir.length); put16(end, 10, dir.length); put32(end, 12, size); put32(end, 16, at);
  const out = new Uint8Array(at + size + 22);
  let p = 0;
  for (const x of [...files, ...dir, end]) { out.set(x, p); p += x.length; }
  return out;
}

/** Was nur als Kopie gespeichert werden soll: Unterschrift (ginge verloren), nachverfolgte Änderungen (die Bearbeitung
 *  würde nicht mitgeschrieben) */
export async function special(b) {
  const l = entries(b);
  if ((await sigParts(b, l)).size) return 'signed';
  for (const x of l) {
    if (/^word\/[^/]+\.xml$/.test(x.name) && /<w:(ins|del|moveFrom|moveTo)[\s>]|<w:trackRevisions(?![^>]*w:val="(?:0|false|off)")[\s/>]/.test(await textOf(b, x))) return 'tracked';
    if (x.name === 'content.xml' && /<text:tracked-changes[\s>]/.test(await textOf(b, x))) return 'tracked';
  }
  return '';
}

// ---- Aufbau des Dokuments: was odr-core 7.18.0 nicht beachtet (nach einem Update prüfen)
//  - Formularfelder von Word (w:sdt) für einfachen Text, Datum, Auswahl … vertragen nur einen Absatz, sonst meldet Word die
//    Datei als beschädigt; ebenso eine Tabellenzelle ohne Absatz am Ende
//  - Absätze, zwischen denen etwas steht (Rand eines Formularfelds, Textmarke, Bereich), lassen sich nicht verbinden,
//    Absätze mit einem Formularfeld nicht teilen: dann schlüge erst das Speichern fehl
const TAG = /<!--[\s\S]*?-->|<(\/?)([\w:.-]+)((?:"[^"]*"|'[^']*'|[^>"'])*?)(\/?)>|\uE000(\d+)\uE001/g;
const isP = n => n === 'w:p' || n === 'text:p' || n === 'text:h';
const ONE_P = /^(w:(text|date|comboBox|dropDownList|picture)|w14:checkbox)$/;
const ENDS_P = /^w:(tc|txbxContent|footnote|endnote|comment|hdr|ftr)$/;
const LISTS = /^text:(list|list-item|list-header)$/;
/** Durchgang durch einen XML-Teil → { bad: Zahl der Stellen, die Word nicht annimmt, line, cut: Absätze (Nummern aus mark) } */
export function scan(xml, line = [], cut = []) {
  let bad = 0;
  const st = [{ n: '', last: '', end: '', ps: 0 }], near = f => { for (let i = st.length - 1; i > 0; i--) if (f(st[i])) return st[i]; };
  const ids = [];
  for (const m of xml.matchAll(TAG)) {
    if (m[5]) { const p = near(x => isP(x.n)); if (p) ids.push([m[5], p]); continue; }
    const n = m[2]; if (!n) continue;
    const up = st[st.length - 1];
    if (!m[1]) {
      const x = { n, last: '', end: '', ps: 0 };
      if (isP(n)) {
        // auch das Formularfeld um eine ganze Tabellenzelle
        const at = st.length - (up.n === 'w:tc' ? 2 : 1), sdt = st[at]?.n === 'w:sdtContent' && st[at - 1];
        x.line = !!(sdt && sdt.one);
        // davor etwas anderes als ein Absatz (oder der Anfang eines Behälters): nicht mit dem Absatz davor verbinden
        x.cut = up.last ? !isP(up.last) && !LISTS.test(up.last) : !LISTS.test(up.n);
        up.ps++;
        if (sdt && sdt.one && up.ps === 2) bad++;
      } else if (up.n === 'w:sdtPr') { if (ONE_P.test(n)) st[st.length - 2].one = true; }
      else if (n === 'w:sdt' || n === 'w:fldSimple' || n === 'w:customXml' || n === 'w:smartTag') {
        for (let i = st.length - 1; i > 0; i--) { if (isP(st[i].n)) { st[i].line = true; break; } if (st[i].n === 'w:txbxContent') break; }
      }
      // diese Marken überspringt odr beim Verbinden
      if (n !== 'w:proofErr' && n !== 'text:soft-page-break' && !/Pr$/.test(n)) up.last = n;
      if (!/Pr$|^w:(proofErr|bookmark|comment|perm)/.test(n)) up.end = n;
      if (!m[4]) { st.push(x); continue; }
      if (ENDS_P.test(n)) bad++;
    } else if (st.length > 1) { const x = st.pop(); if (ENDS_P.test(x.n) && !isP(x.end) && x.end !== 'w:sdt' && x.end !== 'w:customXml') bad++; }
  }
  for (const [id, p] of ids) { if (p.line) line.push(id); if (p.cut) cut.push(id); }
  return { bad, line, cut };
}
const parts = b => entries(b).filter(x => /^word\/[^/]+\.xml$/.test(x.name) || x.name === 'content.xml');
async function badCount(b) { let n = 0; for (const x of parts(b)) n += scan(await textOf(b, x)).bad; return n; }

/** Absätze, in denen Enter gesperrt ist (line) oder die nicht mit dem Absatz davor verbunden werden (cut).
 *  odr nennt diese Stellen nicht: in einer Wegwerf-Fassung bekommt jeder Absatz seine Nummer als Text, dann im XML nachsehen. */
function holds(d, html) {
  const ids = [...new Set([...html.matchAll(/<x-p\b[^>]*?\bdata-odr-id="(\d+)"/g)].map(m => m[1]))];
  if (!ids.length) return null;
  d.edit(JSON.stringify({ version: 3, from: 0, ops: ids.map((i, n) => ({ op: 'insertRun', parent: +i, text: '\uE000' + i + '\uE001', id: '1000001:' + (n + 1) })) }));
  return new Uint8Array(d.save());
}

const fail = (code, detail) => Object.assign(new Error(detail || code), { uf: code });

function open(o, bytes, name, pw, hostOrigin) {
  const d = o.open(new Uint8Array(bytes), { ...EDIT_CFG, name, ...(hostOrigin ? { hostOrigin } : {}) });
  try {
    if (d.isPasswordEncrypted()) {
      if (!pw) throw fail('password');
      try { d.decrypt(pw); } catch (e) { throw fail(e?.code === o.enums.ErrorCode.WrongPassword ? 'wrongpw' : 'broken', String(e?.message || e)); }
      d.ufPw = true;
    }
    return d;
  } catch (e) { d.close(); throw e; }
}

export async function openEdit(o, bytes, name, pw, hostOrigin) {
  const d = open(o, bytes, name, pw, hostOrigin);
  try {
    if (!d.isEditable() || !d.isSavable(!!d.ufPw)) throw fail('noedit');
    // mit Passwort: die entschlüsselte Fassung nur im Speicher durchsehen
    if (d.ufPw) d.removePassword();
    let only;
    try { only = await special(d.ufPw ? new Uint8Array(d.save()) : new Uint8Array(bytes)); } catch { only = 'unknown'; }
    const v = d.listViews().find(x => x.kind === o.enums.HtmlViewKind.Document) || d.listViews()[0];
    const html = d.render(v.index).html, hold = { line: [], cut: [] };
    try { const b = holds(d, html); if (b) for (const x of parts(b)) scan(await textOf(b, x), hold.line, hold.cut); } catch { /* dann prüft nur build */ }
    return { html, only, hold };
  } finally { d.close(); }
}

const flat = s => String(s).replace(/\s+/g, ' ').trim();

export async function build(o, bytes, name, pw, ops) {
  const d = open(o, bytes, name, pw);
  let out, plain, text, locked;
  try {
    try { d.edit(ops); } catch (e) { if (e instanceof RangeError || e instanceof WebAssembly.RuntimeError) throw e; throw fail('layout', 'einbauen: ' + (e?.message || e)); }
    locked = !!d.ufPw;
    text = flat(d.text());
    out = fixZip(new Uint8Array(locked ? d.save(pw) : d.save()));
    if (locked) { d.removePassword(); plain = new Uint8Array(d.save()); } else plain = out;
    const clean = isZip(plain) ? await unsign(plain) : plain;
    if (clean !== plain) {
      plain = clean;
      if (locked) { const q = o.open(new Uint8Array(clean), { ...EDIT_CFG, name }); try { out = fixZip(new Uint8Array(q.save(pw))); } finally { q.close(); } } else out = fixZip(clean);
    }
  } finally { d.close(); }
  // Probe: lässt sich öffnen, gleicher Text, weiter mit Passwort, kein Teil der alten Datei fehlt
  let p;
  try { p = open(o, out, name, pw); } catch (e) { throw fail('check', 'öffnen: ' + (e?.message || e)); }
  try {
    if (!!p.ufPw !== locked) throw fail('check', 'Passwort');
    if (flat(p.text()) !== text) throw fail('check', 'Text');
  } finally { p.close(); }
  const old = new Uint8Array(bytes);
  if (isZip(old) && isZip(out)) {
    const have = new Set(entries(out).map(x => x.name));
    const sig = await sigParts(old), miss = entries(old).find(x => !x.name.endsWith('/') && !have.has(x.name) && !sig.has(x.name));
    if (miss) throw fail('check', 'fehlt: ' + miss.name);
  }
  // Aufbau: nichts, was Word als beschädigt meldet (was schon vorher so war, zählt nicht)
  const bad = await badCount(plain);
  if (bad) {
    const q = open(o, bytes, name, pw);
    let was;
    try { if (locked) q.removePassword(); was = locked ? new Uint8Array(q.save()) : old; } finally { q.close(); }
    if (bad > await badCount(was)) throw fail('layout', 'Aufbau');
  }
  return out;
}
