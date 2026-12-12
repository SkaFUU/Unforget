# Testdokumente fuer den Dokumente-Test (tests/formats.rs, docs_*), alle Inhalte erfunden.
# Aufruf ueber make.ps1 -Docs (uv holt reportlab, python-docx, openpyxl, pypdf, pillow in einen Temp-Ordner).
import datetime, json, os, sys, zipfile

from PIL import Image, ImageDraw, ImageFont
from reportlab.lib.pagesizes import A4
from reportlab.pdfgen import canvas
import docx
import openpyxl
from pypdf import PdfReader, PdfWriter

out = os.path.join(sys.argv[1], 'docs')
os.makedirs(out, exist_ok=True)
made = {}

SENDER = 'Musterwerk Beispiel GmbH · Hauptstraße 1 · 12345 Musterstadt'
INVOICE = [
    'Rechnung Nr. 2024-0815',
    'Rechnungsdatum: 12.03.2024',
    'Kundennummer: 4711',
    '',
    'Pos.  Bezeichnung                Menge   Preis',
    '1     Ölfilter Premium           2       19,90 €',
    '2     Montage (Stunden)          1,5     55,77 €',
    '',
    'Nettobetrag: 103,74 €',
    'MwSt. 19 %: 19,71 €',
    'Gesamtbetrag: 123,45 €',
    'Zahlbar bis 26.03.2024 ohne Abzug.',
]


def pdf_text(path):
    # invariant=1: feste Zeit (2000-01-01) und gleiche Bytes bei jedem Lauf
    c = canvas.Canvas(path, pagesize=A4, invariant=1)
    c.setTitle('Rechnung 2024-0815')
    c.setFont('Helvetica', 9)
    c.drawString(60, 800, SENDER)
    c.setFont('Helvetica', 11)
    y = 740
    for line in INVOICE:
        c.drawString(60, y, line)
        y -= 18
    c.showPage()
    c.setFont('Helvetica', 11)
    c.drawString(60, 780, 'Allgemeine Geschäftsbedingungen')
    c.drawString(60, 760, 'Gewährleistung: 24 Monate ab Rechnungsdatum.')
    c.save()


def receipt_image(lines, size=(560, 900), scale=26):
    img = Image.new('RGB', size, (250, 249, 244))
    d = ImageDraw.Draw(img)
    # Bitstream Vera (freie Lizenz) liegt bei reportlab, kann Umlaute
    import reportlab
    f = ImageFont.truetype(os.path.join(os.path.dirname(reportlab.__file__), 'fonts', 'Vera.ttf'), scale)
    y = 40
    for line in lines:
        d.text((36, y), line, fill=(25, 25, 25), font=f)
        y += int(scale * 1.5)
    return img


name = '2024-03-12 Rechnung Musterwerk.pdf'
pdf_text(os.path.join(out, name))
made[name] = 'Text-PDF, 2 Seiten, Datum im Namen'

# Scan: nur ein Bild in der PDF (keine Textebene)
scan = receipt_image([SENDER[:30], *INVOICE], size=(1240, 1754), scale=34)
scan.save(os.path.join(out, 'scan-rechnung.pdf'), 'PDF', resolution=150.0)
made['scan-rechnung.pdf'] = 'gescannte PDF (Bild), braucht Texterkennung'

# Foto eines Kassenzettels
receipt_image(['Bäckerei Sonnenschein', 'Am Markt 7, 12345 Musterstadt', '', '2 x Brezel        1,80', '1 x Bauernbrot    4,20', '1 x Kaffee        1,80',
               '', 'SUMME EUR         7,80', 'Bar               10,00', 'Rückgeld           2,20', '', '15.04.2024  08:12']).save(
    os.path.join(out, 'kassenzettel.jpg'), quality=90)
made['kassenzettel.jpg'] = 'Foto eines Kassenzettels'

# derselbe Zettel quer abgelegt (ohne Drehangabe) und leicht schraeg auf dem Tisch fotografiert
kz = Image.open(os.path.join(out, 'kassenzettel.jpg'))
kz.transpose(Image.Transpose.ROTATE_90).save(os.path.join(out, 'kassenzettel-quer.jpg'), quality=90)
made['kassenzettel-quer.jpg'] = 'quer, Texterkennung muss drehen'
table = Image.new('RGB', (720, 1020), (92, 84, 76))
table.paste(kz.rotate(-7, expand=True, fillcolor=(92, 84, 76)), (20, 20))
table.save(os.path.join(out, 'kassenzettel-schraeg.jpg'), quality=88)
made['kassenzettel-schraeg.jpg'] = '7 Grad schraeg, Zeilen muessen zusammenbleiben'

# Word mit Kopfzeile (Absender), Tabelle, Umlauten und &
doc = docx.Document()
doc.sections[0].header.paragraphs[0].text = 'Elektro Blitz KG · Ringstraße 5 · 54321 Beispielhausen'
doc.add_heading('Garantiekarte', 1)
doc.add_paragraph('Gerät: Waschmaschine „Sauber & Schnell 3000“')
doc.add_paragraph('Kaufdatum: 01.02.2024')
doc.add_paragraph('Garantie: 2 Jahre ab Kaufdatum.')
t = doc.add_table(rows=2, cols=2)
t.cell(0, 0).text, t.cell(0, 1).text = 'Seriennummer', 'SN-998877'
t.cell(1, 0).text, t.cell(1, 1).text = 'Preis', '549,00 €'
doc.core_properties.created = datetime.datetime(2024, 2, 1, 9, 30, tzinfo=datetime.timezone.utc)
doc.core_properties.title = 'Garantiekarte Waschmaschine'
doc.save(os.path.join(out, 'garantie.docx'))
made['garantie.docx'] = 'Word mit Kopfzeile, Tabelle, Erstelldatum'

# Office-Sperrdatei (wird nicht eingelesen)
with open(os.path.join(out, '~$garantie.docx'), 'wb') as fh:
    fh.write(b'\x0bunforget-test')
made['~$garantie.docx'] = 'Sperrdatei, muss fehlen'

# Excel mit zwei Blaettern
wb = openpyxl.Workbook()
ws = wb.active
ws.title = 'Ausgaben'
ws.append(['Datum', 'Posten', 'Betrag'])
ws.append([datetime.date(2024, 1, 5), 'Heizöl', 1234.5])
ws.append([datetime.date(2024, 1, 9), 'Versicherung Kfz', 389])
ws2 = wb.create_sheet('Notizen')
ws2['A1'] = 'Steuerberater anrufen'
wb.properties.created = datetime.datetime(2024, 1, 2, 8, 0)
wb.save(os.path.join(out, 'haushaltsbuch.xlsx'))
made['haushaltsbuch.xlsx'] = 'Excel, zwei Blaetter'

# ODT von Hand (mimetype unkomprimiert zuerst)
content = '''<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" office:version="1.2">
<office:body><office:text>
<text:h text:outline-level="1">Mietvertrag</text:h>
<text:p>Vermieter: Hausverwaltung Beispiel &amp; Söhne</text:p>
<text:p>Miete:<text:tab/>850,00 € monatlich</text:p>
<text:p>Der Vertrag endet am<text:s text:c="2"/>31.12.2025.</text:p>
</office:text></office:body></office:document-content>'''
meta = '''<?xml version="1.0" encoding="UTF-8"?>
<office:document-meta xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0" xmlns:dc="http://purl.org/dc/elements/1.1/">
<office:meta><meta:creation-date>2023-11-20T14:00:00</meta:creation-date><dc:title>Mietvertrag Wohnung</dc:title></office:meta></office:document-meta>'''
manifest = '''<?xml version="1.0" encoding="UTF-8"?>
<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.2">
<manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.text"/>
<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>
<manifest:file-entry manifest:full-path="meta.xml" manifest:media-type="text/xml"/>
</manifest:manifest>'''
with zipfile.ZipFile(os.path.join(out, 'vertrag.odt'), 'w') as z:
    fixed = (2023, 11, 20, 14, 0, 0)
    z.writestr(zipfile.ZipInfo('mimetype', fixed), 'application/vnd.oasis.opendocument.text', compress_type=zipfile.ZIP_STORED)
    for n, s in (('content.xml', content), ('meta.xml', meta), ('META-INF/manifest.xml', manifest)):
        z.writestr(zipfile.ZipInfo(n, fixed), s.encode('utf-8'), compress_type=zipfile.ZIP_DEFLATED)
made['vertrag.odt'] = 'ODT von Hand'

# PDF mit Passwort (nicht lesbar, aber unter dem Namen findbar)
tmp = os.path.join(out, '_tmp.pdf')
pdf_text(tmp)
w = PdfWriter(clone_from=PdfReader(tmp))
w.encrypt('geheim', algorithm='AES-128')
with open(os.path.join(out, 'kontoauszug-geschuetzt.pdf'), 'wb') as fh:
    w.write(fh)
os.remove(tmp)
made['kontoauszug-geschuetzt.pdf'] = 'PDF mit Passwort'

with open(os.path.join(out, 'generated.json'), 'w', encoding='utf-8') as fh:
    json.dump(made, fh, ensure_ascii=False, indent=1)
print('docs:', len(made))
