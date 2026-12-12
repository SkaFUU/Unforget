// 1.1 A5 Formattest „Office anzeigen“: echte Word-/Excel-Dateien (tools/test-formats/office.ps1) in HTML bzw. Zellen.
// Zeigt die Ausgabe mit `cargo test -p uf-core --test officeview -- --nocapture`.
use std::path::{Path, PathBuf};
use uf_core::officeview::{self, sheet, word};

fn fx(n: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/office").join(n)
}

fn short(html: &str) -> String {
    // Bilder kürzen, damit die Ausgabe lesbar bleibt
    let re = regex::Regex::new(r#"data:[^"]{40}[^"]*"#).unwrap();
    re.replace_all(html, "data:…").into_owned()
}

fn check_word(name: &str, ext: &str) {
    let d = word(&fx(name), ext).unwrap();
    let h = &d.html;
    println!("== {name}\n{}\n", short(h));
    assert!(h.contains("<h1>Mustervertrag Testdatei</h1>"), "Überschrift 1");
    assert!(h.contains("<h2>Einleitung</h2>"), "Überschrift 2");
    assert!(h.contains("<b>fett</b>"), "fett");
    assert!(h.contains("<i>kursiv</i>"), "kursiv");
    assert!(h.contains("<u>unterstrichen</u>"), "unterstrichen");
    assert!(h.contains("<s>durchgestrichen</s>"), "durchgestrichen");
    assert!(h.contains("äöüß €"), "Umlaute");
    assert!(h.contains("text-align:center\">Zentrierter Absatz"), "zentriert");
    // Liste mit Unterpunkt, danach nummerierte Liste
    let ul = h.find("<ul>").expect("Aufzählung");
    let ol = h.find("<ol>").expect("Nummerierung");
    assert!(ul < ol);
    assert!(h[ul..ol].contains("Punkt eins") && h[ul..ol].contains("Unterpunkt") && h[ul..ol].contains("Punkt zwei"));
    // Unterpunkt in einer eigenen Liste im ersten Punkt
    let eins = h.find("Punkt eins").unwrap();
    let unter = h.find("Unterpunkt").unwrap();
    assert!(h[eins..unter].contains("<ul>") || h[eins..unter].contains("<ol>"), "Unterpunkt eingerückt");
    assert!(h.contains("mit <b>fett</b>"), "Leerzeichen vor fett");
    assert!(h[ol..].contains("Schritt A") && h[ol..].contains("Schritt B"));
    // Tabelle mit verbundener Zelle
    assert!(h.contains("<table>") && h.contains("colspan=\"2\""), "Tabelle mit colspan");
    assert!(h.contains("Kopf über zwei Spalten") && h.contains("850,00"));
    // Bild als data:
    assert!(h.contains("<img src=\"data:image/png;base64,"), "Bild");
    assert_eq!(d.skipped_img, 0);
    assert!(!d.cut);
}

#[test]
fn word_docx() {
    check_word("muster.docx", "docx");
}

#[test]
fn word_odt() {
    check_word("muster.odt", "odt");
}

fn check_sheet(name: &str) {
    let s = sheet(&fx(name), 0).unwrap();
    println!("== {name}: {:?} start {}/{} {}×{}\n{}\n", s.names, s.row0, s.col0, s.total_rows, s.total_cols, serde_json::to_string(&s.rows).unwrap());
    // Excel schreibt in ods „Zweites_Blatt“; das versteckte Blatt fehlt
    assert_eq!(s.names.len(), 2, "verstecktes Blatt fehlt: {:?}", s.names);
    assert_eq!(s.names[0], "Daten");
    assert!(s.names[1].starts_with("Zweites"));
    let flat = serde_json::to_string(&s.rows).unwrap();
    assert!(flat.contains("\"Miete Jänner\""));
    assert!(flat.contains("Strom & Gas <Test>"));
    assert!(flat.contains("[\"d\",\"2024-01-01T00:00:00\"]"), "Datum");
    assert!(flat.contains("[\"n\",123.456]"), "Zahl");
    assert!(flat.contains("[\"b\",true]") || flat.contains("[\"s\",\"WAHR\"]") || flat.contains("[\"s\",\"TRUE\"]"), "Wahrheitswert");
    assert!(flat.contains("[\"n\",1037.656]") || flat.contains("1037.656"), "Formel-Ergebnis");
    assert!(flat.contains("[\"t\",\"12:00:00\"]"), "Uhrzeit");
    // Excel speichert den Fehler in ods als 0
    if !name.ends_with(".ods") {
        assert!(flat.contains("[\"e\",\"#DIV/0!\"]"), "Fehler #DIV/0!");
    }
    let s2 = sheet(&fx(name), 1).unwrap();
    assert_eq!(s2.index, 1);
    assert!(serde_json::to_string(&s2.rows).unwrap().contains("Hallo vom zweiten Blatt"));
}

#[test]
fn sheet_xlsx() {
    check_sheet("muster.xlsx");
}

#[test]
fn sheet_xls() {
    check_sheet("muster.xls");
}

#[test]
fn sheet_ods() {
    check_sheet("muster.ods");
}

/// kleine Office-Datei aus Teilen zusammenbauen
fn build_zip(path: &Path, parts: &[(&str, &str)]) {
    use std::io::Write;
    let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (n, c) in parts {
        z.start_file(*n, o).unwrap();
        z.write_all(c.as_bytes()).unwrap();
    }
    z.finish().unwrap();
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("uf-officeview-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

#[test]
fn hostile_word_stays_text() {
    let p = tmp("boese.docx");
    let doc = r#"<?xml version="1.0"?><w:document xmlns:w="w" xmlns:r="r" xmlns:a="a"><w:body>
<w:p><w:r><w:t>&lt;script&gt;alert(1)&lt;/script&gt; &lt;img src=x onerror=alert(2)&gt; "quote"</w:t></w:r></w:p>
<w:p><w:hyperlink r:id="rLink"><w:r><w:t>Link</w:t></w:r></w:hyperlink></w:p>
<w:p><w:r><w:drawing><a:blip r:embed="rExt"/></w:drawing></w:r></w:p>
<w:p><w:pPr><w:jc w:val="center&quot; onclick=&quot;x"/></w:pPr><w:r><w:t>jc</w:t></w:r></w:p>
</w:body></w:document>"#;
    let rels = r#"<Relationships><Relationship Id="rLink" Target="javascript:alert(3)" TargetMode="External"/><Relationship Id="rExt" Target="http://example.com/x.png" TargetMode="External"/></Relationships>"#;
    build_zip(&p, &[("word/document.xml", doc), ("word/_rels/document.xml.rels", rels)]);
    let d = word(&p, "docx").unwrap();
    println!("{}", d.html);
    assert!(!d.html.contains("<script"));
    assert!(!d.html.contains("<img src=x"));
    assert!(!d.html.contains("javascript:"));
    assert!(!d.html.contains("example.com"));
    assert!(!d.html.contains("onclick"));
    assert!(d.html.contains("&lt;script&gt;") && d.html.contains("&quot;quote&quot;") && d.html.contains("Link"));
}

#[test]
fn big_sheet_is_cut_and_fast() {
    // 30 000 Zeilen × 8 Spalten als minimale xlsx
    let p = tmp("gross.xlsx");
    let mut rows = String::with_capacity(8 << 20);
    for r in 1..=30_000 {
        rows.push_str(&format!("<row r=\"{r}\">"));
        for c in 0..8u8 {
            let col = (b'A' + c) as char;
            if c == 0 {
                rows.push_str(&format!("<c r=\"{col}{r}\" t=\"inlineStr\"><is><t>Zeile {r}</t></is></c>"));
            } else {
                rows.push_str(&format!("<c r=\"{col}{r}\"><v>{}</v></c>", r as f64 * 0.5 + c as f64));
            }
        }
        rows.push_str("</row>");
    }
    let sheet_xml = format!(r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{rows}</sheetData></worksheet>"#);
    build_zip(
        &p,
        &[
            ("[Content_Types].xml", r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#),
            ("_rels/.rels", r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
            ("xl/workbook.xml", r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Gross" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
            ("xl/worksheets/sheet1.xml", &sheet_xml),
        ],
    );
    let t = std::time::Instant::now();
    let s = sheet(&p, 0).unwrap();
    let ms = t.elapsed().as_millis();
    println!("30 000 × 8: {} Zeilen geliefert, gekürzt {}, {ms} ms", s.rows.len(), s.cut);
    assert_eq!(s.total_rows, 30_000);
    assert_eq!(s.rows.len(), officeview::MAX_ROWS);
    assert!(s.cut);
    assert!(ms < 10_000, "zu langsam: {ms} ms");
}

/// 1.1 A5-K1: kaputte Dateien (abgeschnitten) melden einen verständlichen Satz, nicht die Rohmeldung der Bibliothek
#[test]
fn broken_files_give_plain_message() {
    for (n, ext) in [("muster.docx", "docx"), ("muster.odt", "odt"), ("muster.xlsx", "xlsx"), ("muster.xls", "xls"), ("muster.ods", "ods")] {
        let b = std::fs::read(fx(n)).unwrap();
        let p = tmp(&format!("kaputt.{ext}"));
        std::fs::write(&p, &b[..b.len() / 2]).unwrap();
        let e = if officeview::SHEET.contains(&ext) { sheet(&p, 0).err() } else { word(&p, ext).err() };
        let e = e.unwrap_or_else(|| panic!("{n}: halbe Datei ohne Fehler")).to_string();
        println!("{n}: {e}");
        assert_eq!(e, officeview::BROKEN, "{n}");
    }
}

/// 1.1 A5-K3: Bilder zählen nicht in die Text-Grenze – 7 Bilder zu je 7 MB: 5 gezeigt (40-MB-Grenze), 2 gemeldet,
/// der Text danach bleibt da und nichts gilt als „sehr langes Dokument“
#[test]
fn many_big_images_do_not_cut_text() {
    use std::io::Write;
    let p = tmp("bilder.docx");
    let mut body = String::new();
    let mut rels = String::from("<Relationships>");
    for i in 0..7 {
        body.push_str(&format!(r#"<w:p><w:r><w:drawing><a:blip r:embed="rI{i}"/></w:drawing></w:r></w:p>"#));
        rels.push_str(&format!(r#"<Relationship Id="rI{i}" Target="media/b{i}.png"/>"#));
    }
    rels.push_str("</Relationships>");
    let doc = format!(r#"<?xml version="1.0"?><w:document xmlns:w="w" xmlns:r="r" xmlns:a="a"><w:body><w:p><w:r><w:t>Anfang</w:t></w:r></w:p>{body}<w:p><w:r><w:t>Ende nach den Bildern</w:t></w:r></w:p></w:body></w:document>"#);
    let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
    let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    z.start_file("word/document.xml", o).unwrap();
    z.write_all(doc.as_bytes()).unwrap();
    z.start_file("word/_rels/document.xml.rels", o).unwrap();
    z.write_all(rels.as_bytes()).unwrap();
    let mut x: u32 = 1;
    for i in 0..7 {
        let img: Vec<u8> = (0..7 << 20).map(|_| { x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (x >> 24) as u8 }).collect();
        z.start_file(format!("word/media/b{i}.png"), o).unwrap();
        z.write_all(&img).unwrap();
    }
    z.finish().unwrap();
    let d = word(&p, "docx").unwrap();
    let shown = d.html.matches("<img ").count();
    println!("Bilder gezeigt {shown}, weggelassen {}, gekürzt {}", d.skipped_img, d.cut);
    assert!(!d.cut, "Bilder dürfen den Text nicht abschneiden");
    assert_eq!((shown, d.skipped_img), (5, 2));
    assert!(d.html.contains("Ende nach den Bildern"));
}

#[test]
fn not_office_is_an_error() {
    assert!(word(&fx("muster.xlsx"), "docx").is_err());
    assert!(officeview::is_office("ods") && !officeview::is_office("doc"));
}
