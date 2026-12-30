// 1.4: Dokumente ansehen mit OpenDocument.core (ui/vendor/odr, MPL-2.0) – im Worker, weil das Rechnen synchron
// läuft und große Dateien sonst die Oberfläche anhalten. Immer nur ein Dokument offen; ein neues schließt das alte.
//   {id, op:'open', bytes, name, pw?} → {doc, views:[{name,index,kind,cut}]} | {error, fatal?, detail}
//   {id, op:'render', doc, index}     → {html, dateGap?}
//   {id, op:'close'}
//   {id, op:'edit', bytes, name, pw?, origin}  → {html, only, hold}   zum Bearbeiten (docedit.js), nichts bleibt offen
//   {id, op:'build', bytes, name, pw?, ops}    → {bytes}        Bearbeitung einbauen und prüfen
import { Odr } from '../vendor/odr/index.js';
import { openEdit, build } from './docedit.js';

let odr = null, doc = null, docId = 0, docName = '';
const load = () => odr ? Promise.resolve(odr) : Odr.load().then(o => (odr = o));
const shut = () => { try { doc?.close(); } catch { /* schon zu */ } doc = null; };
// nur lesen: keine Bearbeitung, kein Nachladen von außen; Tabellen gekappt, damit riesige Blätter nicht hängen
const CFG = { editable: false, allowExternalContent: false, keyboardShortcuts: false, spreadsheetLimit: { rows: 20000, columns: 500 }, spreadsheetCellLimit: 1000000 };

// Fehler in odr-core 7.18.0 (nach einem Update prüfen, dann mit DATE_GAP in docview.js entfernen; der Formattest meldet es):
// xls zeigt Datum und Uhrzeit als Rohzahl (nicht erkennbar, darum immer), xlsx das Standarddatum amerikanisch (1/31/2024)
const dateGap = html => /\.xls$/i.test(docName) || (/\.xls[xm]$/i.test(docName) && /odr-value-type-date[^>]*>(?:<[^>]*>)*\d{1,2}\/\d{1,2}\/\d/.test(html));

self.onmessage = async ({ data: m }) => {
  const reply = r => self.postMessage({ id: m.id, ...r });
  try {
    const o = await load();
    if (m.op === 'open') {
      shut();
      doc = o.open(new Uint8Array(m.bytes), { ...CFG, name: m.name });
      if (doc.isPasswordEncrypted()) {
        if (!m.pw) return reply({ error: 'password' });
        try { doc.decrypt(m.pw); } catch (e) { return reply({ error: e?.code === o.enums.ErrorCode.WrongPassword ? 'wrongpw' : 'broken', detail: String(e?.message || e) }); }
      }
      const K = o.enums.HtmlViewKind || {};
      const kinds = Object.fromEntries(Object.entries(K).map(([k, v]) => [v, k]));
      docId = m.id; docName = m.name || '';
      return reply({ doc: docId, views: doc.listViews().map(v => ({ name: v.name, index: v.index, kind: kinds[v.kind] || String(v.kind), cut: !!v.sheetCut })) });
    }
    if (m.op === 'render') {
      // nur das Dokument, das die Ansicht geöffnet hat (inzwischen ein anderes offen: nichts tun)
      if (!doc || m.doc !== docId) return reply({ error: 'closed' });
      const html = doc.render(m.index).html;
      return reply({ html, dateGap: dateGap(html) });
    }
    if (m.op === 'edit') return reply(await openEdit(o, m.bytes, m.name, m.pw, m.origin));
    if (m.op === 'build') { const bytes = await build(o, m.bytes, m.name, m.pw, m.ops); return self.postMessage({ id: m.id, bytes }, [bytes.buffer]); }
    if (m.op === 'close') { shut(); return reply({ ok: true }); }
  } catch (e) {
    if (e?.uf) return reply({ error: e.uf, detail: String(e.message) });
    // Bearbeiten öffnet und schließt selbst; die Ansicht darunter bleibt offen
    if (m.op !== 'edit' && m.op !== 'build') shut();
    const E = odr?.enums.ErrorCode || {};
    const c = e?.code;
    const error = !odr ? 'load' : c == null ? 'broken'
      : [E.UnknownFileType, E.UnsupportedFileType, E.UnknownDocumentType].includes(c) ? 'type'
      : [E.UnsupportedCryptoAlgorithm, E.MsUnsupportedCryptoAlgorithm, E.FileEncrypted, E.DocumentCopyProtected, E.DecryptionFailed].includes(c) ? 'crypto'
      : 'broken';
    // kein Fehler der Bibliothek (Speicher voll, Absturz im Modul): fatal – die Seite beendet den Worker und nimmt
    // beim nächsten Mal einen frischen
    reply({ error, fatal: c == null, detail: String(e?.message || e) });
  }
};
