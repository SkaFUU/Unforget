# Beispieldateien für den Dokument-Betrachter (1.4: docview.js mit OpenDocument.core) mit Word, Excel und PowerPoint
# erzeugen (echte Office-Dateien, nur erfundener Inhalt)
#   powershell -NoProfile -File tools/test-formats/office.ps1
# Schreibt tools/test-formats/office/: muster.docx/.odt/.doc/.rtf, passwort.docx (Passwort „test“),
# muster.xlsx/.xls/.ods, muster.pptx/.ppt/.odp. muster.odg und die kaputten Dateien macht docview.mjs selbst.
# Läuft nur, wenn Word, Excel und PowerPoint nicht offen sind (sonst würde COM das offene Programm benutzen).
$ErrorActionPreference = 'Stop'
if (Get-Process WINWORD, EXCEL, POWERPNT -ErrorAction SilentlyContinue) { throw 'Word, Excel oder PowerPoint ist offen – bitte erst schließen.' }
$out = Join-Path $PSScriptRoot 'office'
New-Item -ItemType Directory -Force $out | Out-Null

# Bild: einfache Grafik (keine Fotos)
Add-Type -AssemblyName System.Drawing
$png = Join-Path $env:TEMP 'uf-office-bild.png'
$bmp = New-Object System.Drawing.Bitmap 240, 120
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.Clear([System.Drawing.Color]::FromArgb(230, 240, 255))
$g.FillEllipse([System.Drawing.Brushes]::SteelBlue, 20, 20, 80, 80)
$g.FillRectangle([System.Drawing.Brushes]::Orange, 130, 30, 90, 60)
$g.Dispose(); $bmp.Save($png, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()

# ---------- Word ----------
$w = New-Object -ComObject Word.Application
try {
  $w.Visible = $false
  $w.DisplayAlerts = 0
  $d = $w.Documents.Add()
  # erst der ganze Text, dann je Absatz formatieren
  $lines = @('Mustervertrag Testdatei', 'Einleitung', 'Normaler Text mit fett, kursiv, unterstrichen und durchgestrichen. Umlaute: äöüß €.',
    'Zentrierter Absatz', 'Punkt eins', 'Unterpunkt', 'Punkt zwei', 'Nach der Liste', 'Schritt A', 'Schritt B', 'Tabelle', '', 'Bild:', 'Ende der Testdatei.')
  $d.Content.Text = ($lines -join "`r")
  $P = { param($n) $d.Paragraphs.Item($n) }
  # Formatvorlagen über die festen Nummern (unabhängig von der Sprache): -2 = Überschrift 1, -3 = Überschrift 2, -1 = Standard
  for ($n = 1; $n -le $lines.Count; $n++) { (& $P $n).Style = $d.Styles.Item(-1) }
  (& $P 1).Style = $d.Styles.Item(-2)
  (& $P 2).Style = $d.Styles.Item(-3)
  (& $P 11).Style = $d.Styles.Item(-3)
  $r = (& $P 3).Range
  foreach ($x in @(@('fett', 'Bold'), @('kursiv', 'Italic'), @('unterstrichen', 'Underline'), @('durchgestrichen', 'StrikeThrough'))) {
    $f = $r.Duplicate; [void]$f.Find.Execute($x[0]); $f.Font.($x[1]) = 1
  }
  (& $P 4).Alignment = 1
  $lr = $d.Range((& $P 5).Range.Start, (& $P 7).Range.End); $lr.ListFormat.ApplyListTemplateWithLevel($w.ListGalleries.Item(1).ListTemplates.Item(1), $false, 0, 2)
  (& $P 6).Range.ListFormat.ListLevelNumber = 2
  $nr = $d.Range((& $P 9).Range.Start, (& $P 10).Range.End); $nr.ListFormat.ApplyListTemplateWithLevel($w.ListGalleries.Item(2).ListTemplates.Item(1), $false, 0, 2)
  $t = $d.Tables.Add((& $P 12).Range, 3, 3)
  $t.Borders.Enable = 1
  $t.Cell(1, 1).Range.Text = 'Kopf über zwei Spalten'
  $t.Cell(1, 3).Range.Text = 'Betrag'
  $t.Cell(2, 1).Range.Text = 'Miete'; $t.Cell(2, 2).Range.Text = 'Jänner'; $t.Cell(2, 3).Range.Text = '850,00'
  $t.Cell(3, 1).Range.Text = 'Strom'; $t.Cell(3, 2).Range.Text = 'Februar'; $t.Cell(3, 3).Range.Text = '64,20'
  $t.Cell(1, 1).Merge($t.Cell(1, 2))
  # Absatz „Bild:“ (nach der Tabelle): Bild ans Ende
  $bp = $d.Paragraphs | Where-Object { $_.Range.Text -like 'Bild:*' } | Select-Object -First 1
  $br = $bp.Range; $br.MoveEnd(1, -1) | Out-Null; $br.Collapse(0)
  $d.InlineShapes.AddPicture($png, $false, $true, $br) | Out-Null
  # Keine persönlichen Angaben (Autor, zuletzt geändert von) in die Dateien schreiben
  $d.RemovePersonalInformation = $true
  $d.SaveAs2([ref](Join-Path $out 'muster.docx'), [ref]16)
  $d.SaveAs2([ref](Join-Path $out 'muster.odt'), [ref]23)
  $d.SaveAs2([ref](Join-Path $out 'muster.doc'), [ref]0)
  $d.SaveAs2([ref](Join-Path $out 'muster.rtf'), [ref]6)
  # verschlüsselt (AES, Office-Standard) mit dem Passwort „test“
  $d.SaveAs2([ref](Join-Path $out 'passwort.docx'), [ref]16, [ref]$false, [ref]'test')
  $d.Close([ref]0)
} finally { $w.Quit([ref]0); [void][Runtime.InteropServices.Marshal]::ReleaseComObject($w); [GC]::Collect(); [GC]::WaitForPendingFinalizers() }

# ---------- Excel ----------
$x = New-Object -ComObject Excel.Application
try {
  $x.Visible = $false
  $x.DisplayAlerts = $false
  # Formatkürzel in der Sprache von Excel (19 = Jahr, 20 = Monat, 21 = Tag, 22 = Stunde, 23 = Minute): "yyyy" versteht ein deutsches Excel nicht
  $K = { param($n, $c) ([string]$x.International($n)) * $c }
  # Punkte in Anführungszeichen: sonst macht Excel daraus sein Standarddatum (Format 14), das je nach Sprache anders aussieht
  $fDate = (& $K 21 2) + '"."' + (& $K 20 2) + '"."' + (& $K 19 4); $fTime = (& $K 22 2) + ':' + (& $K 23 2)
  $b = $x.Workbooks.Add()
  while ($b.Worksheets.Count -lt 3) { $b.Worksheets.Add([Type]::Missing, $b.Worksheets.Item($b.Worksheets.Count)) | Out-Null }
  $a = $b.Worksheets.Item(1); $a.Name = 'Daten'
  $a.Range('B2').Value2 = 'Datum'; $a.Range('C2').Value2 = 'Text'; $a.Range('D2').Value2 = 'Betrag'; $a.Range('E2').Value2 = 'Erledigt'; $a.Range('F2').Value2 = 'Uhrzeit'
  $rows = @(@(45292, 'Miete Jänner', 850, $true, 0.5), @(45323, 'Strom & Gas <Test>', 64.2, $false, 0.75), @(45352, 'Versicherung', 123.456, $true, 0.25))
  for ($i = 0; $i -lt $rows.Count; $i++) {
    $r = 3 + $i
    $a.Cells.Item($r, 2).Value2 = [double]$rows[$i][0]; $a.Cells.Item($r, 2).NumberFormatLocal = $fDate
    $a.Cells.Item($r, 3).Value2 = [string]$rows[$i][1]
    $a.Cells.Item($r, 4).Value2 = [double]$rows[$i][2]
    $a.Cells.Item($r, 5).Value2 = [bool]$rows[$i][3]
    $a.Cells.Item($r, 6).Value2 = [double]$rows[$i][4]; $a.Cells.Item($r, 6).NumberFormatLocal = $fTime
  }
  $a.Range('C6').Value2 = 'Summe'; $a.Range('D6').Formula = '=SUM(D3:D5)'
  $a.Range('C7').Value2 = 'Fehler'; $a.Range('D7').Formula = '=1/0'
  $s2 = $b.Worksheets.Item(2); $s2.Name = 'Zweites Blatt'; $s2.Range('A1').Value2 = 'Hallo vom zweiten Blatt'
  $s3 = $b.Worksheets.Item(3); $s3.Name = 'Versteckt'; $s3.Range('A1').Value2 = 'geheim'; $s3.Visible = 0
  # Keine persönlichen Angaben (Autor, zuletzt geändert von) in die Dateien schreiben
  $b.RemovePersonalInformation = $true
  $b.SaveAs((Join-Path $out 'muster.xlsx'), 51)
  $b.SaveAs((Join-Path $out 'muster.xls'), 56)
  $b.SaveAs((Join-Path $out 'muster.ods'), 60)
  $b.Close($false)
} finally { $x.Quit(); [void][Runtime.InteropServices.Marshal]::ReleaseComObject($x); [GC]::Collect(); [GC]::WaitForPendingFinalizers() }

# ---------- PowerPoint ----------
$pp = New-Object -ComObject PowerPoint.Application
try {
  # ohne Fenster: Presentations.Add(WithWindow = msoFalse)
  $pr = $pp.Presentations.Add(0)
  $s1 = $pr.Slides.Add(1, 1)   # ppLayoutTitle
  $s1.Shapes.Item(1).TextFrame.TextRange.Text = 'Folie eins Testdatei'
  $s1.Shapes.Item(2).TextFrame.TextRange.Text = 'Untertitel mit Umlauten äöüß €'
  $s2 = $pr.Slides.Add(2, 2)   # ppLayoutText
  $s2.Shapes.Item(1).TextFrame.TextRange.Text = 'Folie zwei'
  $s2.Shapes.Item(2).TextFrame.TextRange.Text = "Punkt eins`rPunkt zwei"
  $s2.Shapes.AddPicture($png, 0, -1, 500, 300, 240, 120) | Out-Null
  $pr.RemovePersonalInformation = -1
  $pr.SaveAs((Join-Path $out 'muster.pptx'), 24)
  $pr.SaveAs((Join-Path $out 'muster.ppt'), 1)
  $pr.SaveAs((Join-Path $out 'muster.odp'), 35)
  $pr.Close()
} finally { $pp.Quit(); [void][Runtime.InteropServices.Marshal]::ReleaseComObject($pp); [GC]::Collect(); [GC]::WaitForPendingFinalizers() }
Remove-Item $png -ErrorAction SilentlyContinue
Get-ChildItem $out | Select-Object Name, Length
