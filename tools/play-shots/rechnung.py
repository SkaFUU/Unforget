# Erfundene Testrechnung fuer Store-Screenshot 7 ("Fristen, die du nicht vergisst"): Zahlungsfrist in der Zukunft,
# damit die App "in … Tagen" zeigt statt rot "seit … Tagen". Gleicher Aufbau wie die Fixture in make_docs.py.
#   uv run --no-project --python 3.12 --with reportlab==4.4.4 python rechnung.py <ordner> [rechnungsdatum JJJJ-MM-TT] [tage bis faellig]
import datetime, os, sys

from reportlab.lib.pagesizes import A4
from reportlab.pdfgen import canvas

out = sys.argv[1]
d = datetime.date.fromisoformat(sys.argv[2]) if len(sys.argv) > 2 else datetime.date.today() - datetime.timedelta(days=5)
due = d + datetime.timedelta(days=int(sys.argv[3]) if len(sys.argv) > 3 else 35)
de = lambda x: x.strftime('%d.%m.%Y')
nr = f'{d.year}-{d.month:02d}{d.day:02d}'

SENDER = 'Musterwerk Beispiel GmbH · Hauptstraße 1 · 12345 Musterstadt'
LINES = [
    f'Rechnung Nr. {nr}',
    f'Rechnungsdatum: {de(d)}',
    'Kundennummer: 4711',
    '',
    'Pos.  Bezeichnung                Menge   Preis',
    '1     Ölfilter Premium           2       19,90 €',
    '2     Montage (Stunden)          1,5     55,77 €',
    '',
    'Nettobetrag: 103,74 €',
    'MwSt. 19 %: 19,71 €',
    'Gesamtbetrag: 123,45 €',
    f'Zahlbar bis {de(due)} ohne Abzug.',
]
os.makedirs(out, exist_ok=True)
path = os.path.join(out, f'{d.isoformat()} Rechnung Musterwerk.pdf')
c = canvas.Canvas(path, pagesize=A4, invariant=1)
c.setTitle(f'Rechnung {nr}')
c.setFont('Helvetica', 9)
c.drawString(60, 800, SENDER)
c.setFont('Helvetica', 11)
y = 740
for line in LINES:
    c.drawString(60, y, line)
    y -= 18
c.showPage()
c.setFont('Helvetica', 11)
c.drawString(60, 780, 'Allgemeine Geschäftsbedingungen')
c.drawString(60, 760, 'Gewährleistung: 24 Monate ab Rechnungsdatum.')
c.save()
print(path, 'faellig', due.isoformat())
