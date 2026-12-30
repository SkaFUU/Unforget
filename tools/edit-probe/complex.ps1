# Stufe 0 „Dokumente bearbeiten“: komplexe Office-Dateien erzeugen (nur erfundener Inhalt) und bearbeitete wieder öffnen
#   powershell -NoProfile -File tools/edit-probe/complex.ps1 -Dir <Ordner>          erzeugt komplex.docx/.odt/.xlsx/.ods/.pptx/.odp
#   powershell -NoProfile -File tools/edit-probe/complex.ps1 -Dir <Ordner> -Check   öffnet alle *-neu.* und zählt, was noch da ist
param([Parameter(Mandatory)][string]$Dir, [switch]$Check)
$ErrorActionPreference = 'Stop'
[Threading.Thread]::CurrentThread.CurrentCulture = 'en-US'  # Excel nimmt Formate und Formeln sonst nur in der Landessprache
if (Get-Process WINWORD, EXCEL, POWERPNT -ErrorAction SilentlyContinue) { throw 'Word, Excel oder PowerPoint ist offen – bitte erst schließen.' }
$enc = New-Object System.Text.UTF8Encoding $false

if ($Check) {
  $res = [ordered]@{}
  $w = New-Object -ComObject Word.Application; $w.Visible = $false; $w.DisplayAlerts = 0; $w.AutomationSecurity = 3
  try {
    foreach ($f in Get-ChildItem $Dir | Where-Object { $_.Name -match '^komplex(-neu)?\.(docx|odt)$' }) {
      try {
        $d = $w.Documents.Open($f.FullName, $false, $true, $false)
        $res[$f.Name] = [ordered]@{ Absaetze = $d.Paragraphs.Count; Tabellen = $d.Tables.Count; Bilder = $d.InlineShapes.Count; Formen = $d.Shapes.Count; Kommentare = $d.Comments.Count; Aenderungen = $d.Revisions.Count; Fussnoten = $d.Footnotes.Count; Felder = $d.Fields.Count; Verzeichnis = $d.TablesOfContents.Count; Textmarken = $d.Bookmarks.Count; Steuerelemente = $d.ContentControls.Count; Kopfzeile = $d.Sections.Item(1).Headers.Item(1).Range.Text.Trim(); Links = $d.Hyperlinks.Count; NEU = $d.Content.Text.Contains('NEU') }
        $d.Close([ref]0)
      } catch { $res[$f.Name] = 'FEHLER ' + $_.Exception.Message }
    }
  } finally { $w.Quit([ref]0) }
  $x = New-Object -ComObject Excel.Application; $x.Visible = $false; $x.DisplayAlerts = $false; $x.AutomationSecurity = 3
  try {
    foreach ($f in Get-ChildItem $Dir | Where-Object { $_.Name -match '^komplex(-neu)?\.(xlsx|ods)$' }) {
      try {
        $b = $x.Workbooks.Open($f.FullName, 0, $true); $s = $b.Worksheets.Item(1)
        $res[$f.Name] = [ordered]@{ Blaetter = $b.Worksheets.Count; Diagramme = $s.ChartObjects().Count; Bedingt = $s.Cells.FormatConditions.Count; Listenobjekte = $s.ListObjects.Count; Pivot = $b.Worksheets.Item(2).PivotTables().Count; Kommentare = $s.Comments.Count; Namen = $b.Names.Count; Pruefung = $(try { $s.Range('F2').Validation.Type } catch { 'weg' }); Summe = $s.Range('C8').Text; Formel = $s.Range('C8').Formula; Sverweis = $s.Range('F4').Text; B2 = $s.Range('B2').Text; Datum = $s.Range('A2').Text; Fixiert = $(try { $x.ActiveWindow.SplitRow } catch { '?' }); Verbunden = $s.Range('H1').MergeCells }
        $b.Close($false)
      } catch { $res[$f.Name] = 'FEHLER ' + $_.Exception.Message }
    }
  } finally { $x.Quit() }
  $p = New-Object -ComObject PowerPoint.Application; $p.AutomationSecurity = 3
  try {
    foreach ($f in Get-ChildItem $Dir | Where-Object { $_.Name -match '^komplex(-neu)?\.(pptx|odp)$' }) {
      try {
        $d = $p.Presentations.Open($f.FullName, -1, 0, 0); $s = $d.Slides.Item(1)
        $res[$f.Name] = [ordered]@{ Folien = $d.Slides.Count; Formen = $s.Shapes.Count; Typen = (@($s.Shapes | ForEach-Object { $_.Type }) -join ','); Animationen = $s.TimeLine.MainSequence.Count; Notizen = $s.NotesPage.Shapes.Placeholders.Item(2).TextFrame.TextRange.Text; Uebergang = $s.SlideShowTransition.EntryEffect; Text = $s.Shapes.Item(1).TextFrame.TextRange.Text }
        $d.Close()
      } catch { $res[$f.Name] = 'FEHLER ' + $_.Exception.Message }
    }
  } finally { $p.Quit() }
  [IO.File]::WriteAllText((Join-Path $Dir 'office.json'), ($res | ConvertTo-Json -Depth 5), $enc)
  return
}

New-Item -ItemType Directory -Force $Dir | Out-Null
Add-Type -AssemblyName System.Drawing
$png = Join-Path $Dir 'bild.png'
$bmp = New-Object System.Drawing.Bitmap 120, 60; $g = [System.Drawing.Graphics]::FromImage($bmp); $g.Clear([System.Drawing.Color]::SteelBlue); $g.Dispose(); $bmp.Save($png, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()

$w = New-Object -ComObject Word.Application; $w.Visible = $false; $w.DisplayAlerts = 0
try {
  $d = $w.Documents.Add()
  $d.Content.Text = (@('Inhalt', 'Kapitel eins', 'Absatz zum Bearbeiten.', 'Absatz mit Fußnote und Kommentar.', 'Kapitel zwei', 'Absatz mit Änderung.', 'Feld:', 'Link hier', 'Tabelle', 'Ende.') -join "`r")
  $P = { param($n) $d.Paragraphs.Item($n) }
  (& $P 2).Style = $d.Styles.Item(-2); (& $P 5).Style = $d.Styles.Item(-2)
  $r = (& $P 4).Range; $r.MoveEnd(1, -1) | Out-Null
  [void]$d.Comments.Add($r, 'Kommentar Test'); $r.Collapse(0); $fn = $d.Footnotes.Add($r); $fn.Range.Text = 'Fußnote Test'
  [void]$d.Bookmarks.Add('Marke1', (& $P 3).Range)
  $r = (& $P 7).Range; $r.MoveEnd(1, -1) | Out-Null; $r.Collapse(0); [void]$d.Fields.Add($r, 31)
  $r = (& $P 8).Range; $r.MoveEnd(1, -1) | Out-Null; [void]$d.Hyperlinks.Add($r, 'https://example.org/')
  $t = $d.Tables.Add((& $P 9).Range, 3, 3); $t.Borders.Enable = 1; $t.Cell(1, 1).Range.Text = 'Zelle eins'; $t.Cell(1, 1).Merge($t.Cell(1, 2))
  $r = $d.Content; $r.Collapse(0); [void]$d.InlineShapes.AddPicture($png, $false, $true, $r)
  $s = $d.Shapes.AddTextbox(1, 300, 300, 120, 40); $s.TextFrame.TextRange.Text = 'Textfeld'
  $r = $d.Paragraphs.Item($d.Paragraphs.Count).Range; $r.InsertParagraphAfter(); $r = $d.Paragraphs.Item($d.Paragraphs.Count).Range
  $cc = $d.ContentControls.Add(1, $r); $cc.Title = 'Steuerelement'; $cc.Range.Text = 'Inhalt des Steuerelements'
  $d.Sections.Item(1).Headers.Item(1).Range.Text = 'Kopfzeile Test'
  $fr = $d.Sections.Item(1).Footers.Item(1).Range; [void]$d.Fields.Add($fr, 33)
  $d.Range(0, 0).InsertBefore("`r"); $r = $d.Range(0, 0); $r.Style = $d.Styles.Item(-1); [void]$d.TablesOfContents.Add($r, $true, 1, 3)
  $d.TrackRevisions = $true
  $f = $d.Content; if ($f.Find.Execute('mit Änderung')) { $f.Text = 'mit verfolgter Änderung' }
  $d.TrackRevisions = $false
  $d.RemovePersonalInformation = $true
  $d.SaveAs2([ref](Join-Path $Dir 'komplex.docx'), [ref]16)
  $d.SaveAs2([ref](Join-Path $Dir 'komplex.odt'), [ref]23)
  $d.Close([ref]0)
} finally { $w.Quit([ref]0) }

$x = New-Object -ComObject Excel.Application; $x.Visible = $false; $x.DisplayAlerts = $false
try {
  $b = $x.Workbooks.Add(); while ($b.Worksheets.Count -lt 2) { [void]$b.Worksheets.Add([Type]::Missing, $b.Worksheets.Item($b.Worksheets.Count)) }
  $s = $b.Worksheets.Item(1); $s.Name = 'Daten'
  $rows = @(@('Datum', 'Text', 'Betrag'), @(45292, 'Miete', 850.5), @(45323, 'Strom', 64.2), @(45352, 'Wasser', 30), @(45383, 'Miete', 850.5), @(45413, 'Strom', 70), @(45444, 'Wasser', 31))
  for ($i = 0; $i -lt 7; $i++) { for ($j = 0; $j -lt 3; $j++) { $s.Cells.Item($i + 1, $j + 1).Formula = [string]::Format([Globalization.CultureInfo]::InvariantCulture, "{0}", $rows[$i][$j]) } }
  $s.Range('A2:A7').NumberFormatLocal = 'TT.MM.JJJJ'; $s.Range('C2:C8').NumberFormatLocal = '#' + $x.ThousandsSeparator + '##0' + $x.DecimalSeparator + '00 "€"'
  $s.Range('B8').Formula = 'Summe'; $s.Range('C8').Formula = '=SUM(C2:C7)'
  $s.Range('F4').Formula = '=VLOOKUP("Strom",B2:C7,2,FALSE)'; $s.Range('F5').Formula = '=SUMIF(B2:B7,"Miete",C2:C7)'; $s.Range('F6').Formula = '=IF(C8>1000,"viel","wenig")'
  [void]$s.Range('F2').Validation.Add(3, 1, 1, 'Ja,Nein'); $s.Range('F2').Formula = 'Ja'
  $fc = $s.Range('C2:C7').FormatConditions.Add(1, 5, '=100'); $fc.Interior.Color = 0x99CCFF
  $s.Range('H1:I2').Merge(); $s.Range('H1').Formula = 'verbunden'; [void]$s.Range('B3').AddComment('Notiz Test')
  [void]$b.Names.Add('Betraege', '=Daten!$C$2:$C$7'); $s.Range('F7').Formula = '=AVERAGE(Betraege)'
  $lo = $s.ListObjects.Add(1, $s.Range('A1:C7'), $null, 1); $lo.Name = 'Tabelle1'
  $c = $s.ChartObjects().Add(300, 150, 300, 180); $c.Chart.SetSourceData($s.Range('B1:C7')); $c.Chart.ChartType = 51
  $pc = $b.PivotCaches().Create(1, 'Daten!R1C1:R7C3'); $pt = $pc.CreatePivotTable($b.Worksheets.Item(2).Range('A3'), 'Pivot1')
  $pt.PivotFields('Text').Orientation = 1; [void]$pt.AddDataField($pt.PivotFields('Betrag'))
  $s.Activate(); $x.ActiveWindow.SplitRow = 1; $x.ActiveWindow.FreezePanes = $true
  $b.RemovePersonalInformation = $true
  $b.SaveAs((Join-Path $Dir 'komplex.xlsx'), 51); $b.SaveAs((Join-Path $Dir 'komplex.ods'), 60); $b.Close($false)
} finally { $x.Quit() }

$p = New-Object -ComObject PowerPoint.Application
try {
  $d = $p.Presentations.Add(0); $s = $d.Slides.Add(1, 2)
  $s.Shapes.Item(1).TextFrame.TextRange.Text = 'Titel Test'; $s.Shapes.Item(2).TextFrame.TextRange.Text = "Punkt eins`rPunkt zwei"
  $t = $s.Shapes.AddTable(2, 2, 60, 300, 300, 60); $t.Table.Cell(1, 1).Shape.TextFrame.TextRange.Text = 'Zelle'
  [void]$s.Shapes.AddPicture($png, 0, -1, 500, 300); $a = $s.Shapes.AddShape(1, 500, 50, 60, 40); $o = $s.Shapes.AddShape(9, 580, 50, 60, 40); $a.Name = "g1"; $o.Name = "g2"; [void]$s.Shapes.Range(@("g1", "g2")).Group()
  [void]$s.TimeLine.MainSequence.AddEffect($s.Shapes.Item(2), 10); $s.SlideShowTransition.EntryEffect = 1793
  $s.NotesPage.Shapes.Placeholders.Item(2).TextFrame.TextRange.Text = 'Notiz Test'
  [void]$d.Slides.Add(2, 2)
  $d.RemovePersonalInformation = -1
  $d.SaveAs((Join-Path $Dir 'komplex.pptx'), 24); $d.SaveAs((Join-Path $Dir 'komplex.odp'), 35); $d.Close()
} finally { $p.Quit() }
Get-ChildItem $Dir | Select-Object Name, Length
