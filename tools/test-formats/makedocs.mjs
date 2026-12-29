// 1.4: Testdateien, die nicht aus Office kommen (für docview.mjs und tools/ui-check/docview.mjs):
//   odg()         – Zeichnung (OpenDocument Graphics) mit „Zeichnung Testdatei äöü“
//   dateXlsx()    – Tabelle mit den eingebauten Excel-Formaten 14 (Datum) und 22 (Datum mit Uhrzeit)
//   bigDocx(n, mb) – Word-Datei mit n Absätzen („Absatz 1“ …) und mb MB ungepacktem Ballast (große Datei, Range-Weg)
import zlib from 'node:zlib';

// ZIP ohne Packen; Einträge [Name, Text oder Buffer], der erste zuerst (bei OpenDocument „mimetype“)
export function zip(files) {
  const parts = [], central = [];
  let off = 0;
  for (const [name, body] of files) {
    const data = Buffer.isBuffer(body) ? body : Buffer.from(body, 'utf8'), n = Buffer.from(name, 'utf8'), crc = zlib.crc32(data);
    const loc = Buffer.alloc(30);
    loc.writeUInt32LE(0x04034b50, 0); loc.writeUInt16LE(20, 4); loc.writeUInt32LE(crc, 14);
    loc.writeUInt32LE(data.length, 18); loc.writeUInt32LE(data.length, 22); loc.writeUInt16LE(n.length, 26);
    const cen = Buffer.alloc(46);
    cen.writeUInt32LE(0x02014b50, 0); cen.writeUInt16LE(20, 4); cen.writeUInt16LE(20, 6); cen.writeUInt32LE(crc, 16);
    cen.writeUInt32LE(data.length, 20); cen.writeUInt32LE(data.length, 24); cen.writeUInt16LE(n.length, 28); cen.writeUInt32LE(off, 42);
    parts.push(loc, n, data); central.push(cen, n);
    off += 30 + n.length + data.length;
  }
  const cd = Buffer.concat(central), end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0); end.writeUInt16LE(files.length, 8); end.writeUInt16LE(files.length, 10);
  end.writeUInt32LE(cd.length, 12); end.writeUInt32LE(off, 16);
  return Buffer.concat([...parts, cd, end]);
}

const ODG = 'application/vnd.oasis.opendocument.graphics';
export const odg = () => zip([
  ['mimetype', ODG],
  ['META-INF/manifest.xml', `<?xml version="1.0" encoding="UTF-8"?><manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.2"><manifest:file-entry manifest:full-path="/" manifest:media-type="${ODG}"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/></manifest:manifest>`],
  ['content.xml', `<?xml version="1.0" encoding="UTF-8"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" office:version="1.2"><office:body><office:drawing><draw:page draw:name="Seite1"><draw:rect svg:x="2cm" svg:y="2cm" svg:width="8cm" svg:height="3cm"><text:p>Zeichnung Testdatei äöü</text:p></draw:rect></draw:page></office:drawing></office:body></office:document-content>`],
]);

const SS = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main', OR = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships', PK = 'http://schemas.openxmlformats.org/package/2006', X = '<?xml version="1.0" encoding="UTF-8"?>', CT = 'application/vnd.openxmlformats-officedocument.spreadsheetml';
export const dateXlsx = () => zip([
  ['[Content_Types].xml', `${X}<Types xmlns="${PK}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
  ['_rels/.rels', `${X}<Relationships xmlns="${PK}/relationships"><Relationship Id="rId1" Type="${OR}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
  ['xl/workbook.xml', `${X}<workbook xmlns="${SS}" xmlns:r="${OR}"><sheets><sheet name="Daten" sheetId="1" r:id="rId1"/></sheets></workbook>`],
  ['xl/_rels/workbook.xml.rels', `${X}<Relationships xmlns="${PK}/relationships"><Relationship Id="rId1" Type="${OR}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${OR}/styles" Target="styles.xml"/></Relationships>`],
  ['xl/styles.xml', `${X}<styleSheet xmlns="${SS}"><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="1"><fill><patternFill patternType="none"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="3"><xf/><xf numFmtId="14" applyNumberFormat="1"/><xf numFmtId="22" applyNumberFormat="1"/></cellXfs></styleSheet>`],
  ['xl/worksheets/sheet1.xml', `${X}<worksheet xmlns="${SS}"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Standarddatum Testdatei</t></is></c><c r="B1" s="1"><v>45322</v></c><c r="C1" s="2"><v>45322.5</v></c></row></sheetData></worksheet>`],
]);

export function bigDocx(n = 5000, mb = 80) {
  const W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main';
  let body = '';
  for (let i = 1; i <= n; i++) body += `<w:p><w:r><w:t>Absatz ${i} – große Testdatei mit etwas Text, damit die Seite lang wird.</w:t></w:r></w:p>`;
  return zip([
    ['[Content_Types].xml', '<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="bin" ContentType="application/octet-stream"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>'],
    ['_rels/.rels', '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>'],
    ['word/document.xml', `<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="${W}"><w:body>${body}</w:body></w:document>`],
    ['word/media/ballast.bin', Buffer.alloc(mb * 1024 * 1024, 0x5a)],
  ]);
}
