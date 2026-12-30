// Dauertest: Word-/odt-Dateien bearbeiten ohne Oberfläche (ui/js/docedit.js) – nach jedem odr-Update laufen lassen.
//   node tools/test-formats/edit.mjs
// Geprüft: Prüfsummen des Rahmens passen, Bearbeitung kommt an, übrige Teile bleiben, Passwort bleibt, ZIP-Kopf
// stimmt (sonst hält Office odt für beschädigt), Unterschrift und nachverfolgte Änderungen werden erkannt.
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { Odr } from '../../ui/vendor/odr/index.js';
import { build, entries, fixZip, openEdit, scan, special, EDIT_CFG } from '../../ui/js/docedit.js';
import { ROOT, scriptsOf, sha, loader } from '../odr-editframe.mjs';
import { unzip } from '../edit-probe/zipread.mjs';
import * as mk from './makedocs.mjs';

const odr = await Odr.load(), FX = path.join(ROOT, 'tools/test-formats/office');
const file = n => new Uint8Array(fs.readFileSync(path.join(FX, n)));
let bad = 0;
const res = (n, ok, more = '') => { if (!ok) bad++; console.log(ok ? '  OK  ' : '  FEHLT', n, more); };
const throws = async f => { try { await f(); return ''; } catch (e) { return e.uf || String(e.message); } };
const textOf = (b, n, pw) => { const d = odr.open(new Uint8Array(b), { ...EDIT_CFG, name: n }); try { if (d.isPasswordEncrypted()) d.decrypt(pw); return d.text(); } finally { d.close(); } };
// eine Textstelle ändern, so wie es die Seite im Rahmen meldet: Knoten-Nummer aus dem HTML von odr
function opFor(html, find, to) {
  const at = html.indexOf(find), id = [...html.slice(0, at).matchAll(/data-odr-id="(\d+)"/g)].at(-1)?.[1];
  if (at < 0 || !id) throw new Error('Stelle nicht gefunden');
  return JSON.stringify({ version: 3, from: 0, ops: [{ op: 'insertText', id: +id, offset: 0, text: to }] });
}

console.log('== Rahmen');
try { execFileSync(process.execPath, [path.join(ROOT, 'tools/odr-editframe.mjs')], { stdio: 'pipe' }); res('Prüfsummen in editframe.rs passen', true); } catch (e) { res('Prüfsummen in editframe.rs passen', false, String(e.stderr)); }
const rs = fs.readFileSync(path.join(ROOT, 'src-tauri/crates/uf-app/src/editframe.rs'), 'utf8');
res('Lader reinigt das HTML', loader().includes('    clean(d);\n'));

for (const [n, pw] of [['muster.docx'], ['muster.odt'], ['passwort.docx', 'test']]) {
  console.log('==', n);
  const src = file(n);
  if (pw) {
    res('ohne Passwort abgelehnt', await throws(() => openEdit(odr, src, n)) === 'password');
    res('falsches Passwort abgelehnt', await throws(() => openEdit(odr, src, n, 'falsch')) === 'wrongpw');
  }
  const r = await openEdit(odr, src, n, pw, 'http://127.0.0.1:1');
  res('keine Einschränkung', r.only === '', r.only);
  res('nur bekannte Skripte', scriptsOf(r.html).every(s => rs.includes(sha(s))));
  const same = await build(odr, src, n, pw, '{"version":3,"ops":[]}');
  res('ohne Änderung gleicher Text', textOf(same, n, pw) === textOf(src, n, pw));
  let out;
  try { out = await build(odr, src, n, pw, opFor(r.html, 'Normaler Text', 'Geändert äöü€ 😀')); } catch (e) { res('Änderung eingebaut', false, e.message); continue; }
  res('Änderung eingebaut', textOf(out, n, pw).includes('Geändert äöü€ 😀'));
  res('Ausgangsbytes unverändert', Buffer.compare(Buffer.from(src), Buffer.from(file(n))) === 0);
  if (pw) res('bleibt verschlüsselt', await throws(() => openEdit(odr, out, n)) === 'password' && !Buffer.from(out).includes('word/document.xml'));
  else {
    const b = Buffer.from(out), l = entries(out);
    res('ZIP-Kopf mit Version', l.every(x => b.readUInt16LE(x.at + 6) >= 10 && b.readUInt16LE(x.local + 4) >= 10));
    const old = new Map(unzip(Buffer.from(src)));
    const diff = unzip(b).filter(([p, d]) => old.has(p) && !p.endsWith('/') && Buffer.compare(d, old.get(p))).map(x => x[0]);
    res('andere Teile gleich', diff.every(p => /^(word\/document\.xml|content\.xml|styles\.xml|META-INF\/manifest\.xml)$/.test(p)), diff.join(', '));
    res('nochmal bauen gibt dasselbe Ergebnis', textOf(await build(odr, src, n, pw, opFor(r.html, 'Normaler Text', 'Geändert äöü€ 😀')), n) === textOf(out, n));
  }
}

console.log('== Sonderfälle');
const mod = (n, p, f, add) => { const z = unzip(Buffer.from(file(n))); for (const e of z) if (e[0] === p) { const a = e[1].toString('utf8'), b = f(a); if (a === b) throw new Error(p); e[1] = Buffer.from(b, 'utf8'); } if (add) z.push(add); return new Uint8Array(mk.zip(z)); };
const sp = async (name, b, want) => { const g = await special(b); res(name, g === want, g); };
await sp('normal docx', file('muster.docx'), '');
await sp('normal odt', file('muster.odt'), '');
await sp('docx mit Einfügung', mod('muster.docx', 'word/document.xml', t => t.replace(/<w:r[ >]/, m => '<w:ins w:id="9" w:author="x"/>' + m)), 'tracked');
await sp('docx, Nachverfolgung an', mod('muster.docx', 'word/settings.xml', t => t.replace('</w:settings>', '<w:trackRevisions/></w:settings>')), 'tracked');
await sp('docx, Nachverfolgung aus', mod('muster.docx', 'word/settings.xml', t => t.replace('</w:settings>', '<w:trackRevisions w:val="0"/></w:settings>')), '');
await sp('odt mit Änderungen', mod('muster.odt', 'content.xml', t => t.replace('<office:text', '<text:tracked-changes></text:tracked-changes><office:text')), 'tracked');
await sp('docx unterschrieben', mod('muster.docx', '', t => t, ['_xmlsignatures/origin.sigs', Buffer.alloc(1)]), 'signed');
await sp('odt unterschrieben', mod('muster.odt', '', t => t, ['META-INF/documentsignatures.xml', Buffer.from('<x/>')]), 'signed');
// echte Unterschriften mit einem Testzertifikat: LibreOffice (docx, odt) und Paket-Signatur von Windows
for (const n of ['unterschrift.docx', 'unterschrift.odt', 'unterschrift-paket.docx']) for (const pw of n.endsWith('.docx') ? ['', 'test'] : ['']) {
  let src = file(n);
  if (pw) { const d = odr.open(src, { ...EDIT_CFG, name: n }); src = new Uint8Array(d.save(pw)); d.close(); }
  const t = n + (pw ? ' mit Passwort' : ''), r = await openEdit(odr, src, n, pw);
  res(t + ': erkannt', r.only === 'signed', r.only);
  let out = await build(odr, src, n, pw, opFor(r.html, 'Normaler Text', 'Geändert '));
  if (pw) { res(t + ': bleibt verschlüsselt', await throws(() => openEdit(odr, out, n)) === 'password'); const d = odr.open(out, { ...EDIT_CFG, name: n }); d.decrypt(pw); d.removePassword(); out = new Uint8Array(d.save()); d.close(); }
  const z = unzip(Buffer.from(out)), head = z.filter(e => /^(_rels\/\.rels|\[Content_Types\]\.xml|META-INF\/manifest\.xml)$/.test(e[0])).map(e => e[1].toString('utf8')).join('');
  res(t + ': Kopie ohne Reste der Unterschrift', await special(out) === '' && !z.some(e => /signatures?|sigs|psds/i.test(e[0])) && !/digital-signature|signatures/.test(head));
  res(t + ': Kopie mit Änderung, sonst alles da', textOf(out, n).includes('Geändert ') && z.length >= unzip(Buffer.from(file(n))).filter(e => !/signatures?|sigs|psds/i.test(e[0])).length);
}
res('kaputte Datei abgelehnt', !!await throws(() => openEdit(odr, file('muster.docx').subarray(0, 5000), 'k.docx')));
res('keine ZIP-Datei bleibt, wie sie ist', fixZip(new Uint8Array([1, 2, 3, 4])).join() === '1,2,3,4');
{
  const big = new Uint8Array(mk.bigDocx(5000, 5)), t0 = Date.now(), r = await openEdit(odr, big, 'g.docx'), t1 = Date.now();
  await build(odr, big, 'g.docx', undefined, '{"version":3,"ops":[]}');
  res('5000 Absätze in erträglicher Zeit', Date.now() - t0 < 20000 && !!r.html, `öffnen ${t1 - t0} ms, speichern ${Date.now() - t1} ms`);
}

console.log('== Aufbau: was Word nicht annimmt');
{
  const P = t => `<w:p><w:r><w:t>${t}</w:t></w:r></w:p>`, S = (pr, c) => `<w:sdt><w:sdtPr><w:id w:val="7"/>${pr}</w:sdtPr><w:sdtContent>${c}</w:sdtContent></w:sdt>`, TXT = '<w:text/>';
  const TB = c => `<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid><w:tr>${c}</w:tr></w:tbl>`, TC = c => `<w:tc><w:tcPr/>${c}</w:tc>`;
  // mit Word geprüft (öffnen ohne Reparatur): true = „möglicherweise beschädigt“
  for (const [n, x, want] of [['ein Absatz', S(TXT, P('B')), 0], ['zwei Absätze', S(TXT, P('B') + P('C')), 1], ['Datum', S('<w:date/>', P('B') + P('C')), 1], ['Auswahl', S('<w:dropDownList/>', P('B') + P('C')), 1],
    ['Rich-Text zwei Absätze', S('', P('B') + P('C')), 0], ['leeres Feld', S(TXT, ''), 0], ['Gruppe', S('<w:group/>', P('B') + P('C')), 0], ['leere Zelle', TB(TC('')), 1], ['Zelle endet mit Tabelle', TB(TC(TB(TC(P('x'))))), 1],
    ['Zelle mit Textmarke am Ende', TB(TC(P('x') + '<w:bookmarkStart w:id="1" w:name="q"/><w:bookmarkEnd w:id="1"/>')), 0], ['Zelle mit Feld', TB(TC(S('', P('x')))), 0], ['Feld um Zelle', TB(S(TXT, TC(P('B')))), 0], ['Feld um Zelle, zwei Absätze', TB(S(TXT, TC(P('B') + P('C')))), 1]])
    res(n, scan(`<w:body>${P('A')}${x}${P('Z')}</w:body>`).bad === want);
  const body = `${P('AAAA')}${S(TXT, P('BBBB'))}${P('CCCC')}${P('DDDD')}<w:bookmarkStart w:id="1" w:name="q"/><w:bookmarkEnd w:id="1"/>${P('EEEE')}<w:proofErr w:type="spellStart"/>${P('FFFF')}<w:p><w:r><w:t>GG</w:t></w:r>${S(TXT, '<w:r><w:t>HHHH</w:t></w:r>')}</w:p>${TB(TC(P('IIII')))}${P('JJJJ')}`;
  const b = mod('muster.docx', 'word/document.xml', t => t.replace(/(<w:body>)[\s\S]*?(<w:sectPr|<\/w:body>)/, (m, a, c) => a + body + c));
  const r = await openEdit(odr, b, 'f.docx'), pid = t => [...r.html.slice(0, r.html.indexOf('>' + t + '<')).matchAll(/<x-p\b[^>]*data-odr-id="(\d+)"/g)].at(-1)?.[1], rid = t => [...r.html.slice(0, r.html.indexOf('>' + t + '<') + 1).matchAll(/data-odr-id="(\d+)"/g)].at(-1)?.[1];
  const all = ['AAAA', 'BBBB', 'CCCC', 'DDDD', 'EEEE', 'FFFF', 'HHHH', 'IIII', 'JJJJ'], got = l => all.filter(t => l.includes(pid(t))).join(' ');
  res('kein Enter in Formularfeldern', got(r.hold.line) === 'BBBB HHHH', got(r.hold.line));
  res('kein Verbinden über Grenzen', got(r.hold.cut) === 'AAAA BBBB CCCC EEEE IIII JJJJ', got(r.hold.cut));
  const ops = (...o) => JSON.stringify({ version: 3, from: 0, ops: o }), go = o => throws(() => build(odr, b, 'f.docx', undefined, o));
  res('neuer Absatz im Feld wird nicht gespeichert', await go(ops({ op: 'splitParagraph', paragraph: +pid('BBBB'), after: +rid('BBBB'), id: '1234567:1' })) === 'layout');
  res('neuer Absatz daneben geht', await go(ops({ op: 'splitParagraph', paragraph: +pid('CCCC'), after: +rid('CCCC'), id: '1234567:1' })) === '');
  res('geleerte Zelle wird nicht gespeichert', await go(ops({ op: 'removeElement', id: +pid('IIII') })) === 'layout');
  res('Verbinden über eine Textmarke wird gemeldet', await go(ops({ op: 'mergeParagraph', paragraph: +pid('DDDD'), next: +pid('EEEE') })) === 'layout');
  res('Verbinden sonst geht', await go(ops({ op: 'mergeParagraph', paragraph: +pid('CCCC'), next: +pid('DDDD') })) === '');
  const o = await openEdit(odr, mod('muster.odt', 'content.xml', t => t.replace(/(<office:text[^>]*>)[\s\S]*?(<\/office:text>)/, (m, a, c) => a + '<text:p>AAAA</text:p><text:soft-page-break/><text:p>BBBB</text:p><text:section text:name="s"><text:p>CCCC</text:p></text:section><text:p>DDDD</text:p><text:list><text:list-item><text:p>EEEE</text:p></text:list-item></text:list>' + c)), 'f.odt');
  res('odt: Grenzen eines Bereichs', o.hold.line.length === 0 && o.hold.cut.length === 3, JSON.stringify(o.hold));
}
console.log(bad ? `${bad} FEHLER` : 'alles in Ordnung');
process.exit(bad ? 1 : 0);
