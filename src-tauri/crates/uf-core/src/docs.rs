// Dokumente: Text aus PDF (PDFium), Word/ODT (zip + XML) und Tabellen (xlsx/xls/ods) lesen, Volltextsuche (FTS5),
// Liste und Details fuer die Oberflaeche, Seiten als Bild.
// Die Dateien werden nur gelesen. Dokumente sind Assets mit area='documents' (Fotos in Dokument-Ordnern auch);
// kind='doc' fuer PDF/Office, Bilder bleiben kind='photo' (Text kommt bei ihnen spaeter aus der Texterkennung).
use crate::dates::{self, DateCfg};
use crate::db::{self, Db};
use crate::library::{self, FileRef};
use crate::thumbs::{self, Cache};
use anyhow::{anyhow, Context, Result};
use image::DynamicImage;
use pdfium_render::prelude::*;
use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, OnceLock};

/// Dateien mit eigenem Text (kind='doc')
pub const DOC: &[&str] = &["pdf", "docx", "docm", "odt", "xlsx", "xlsm", "xls", "ods"];
/// Bilder, die in Dokument-Ordnern mitgenommen werden (Scans, Fotos von Kassenzetteln)
pub const IMAGES: &[&str] = &["jpg", "jpeg", "png", "heic", "heif", "webp", "tif", "tiff", "bmp"];
/// Version des Textauslesens (hoeher = alles neu lesen)
pub const TEXT_VER: i64 = 2;
/// So viel Text je Dokument (Zeichen); riesige Tabellen sprengen sonst die Suche
const MAX_TEXT: usize = 1_000_000;
/// So viele Seiten werden gelesen
const MAX_PAGES: usize = 500;
/// Weniger Zeichen je Seite = vermutlich gescannt (braucht Texterkennung)
const SCAN_CHARS: usize = 25;
pub const SRC_DOC: &str = "Dokument-Eigenschaften";

pub fn is_doc_ext(ext: &str) -> bool {
    DOC.contains(&ext)
}

/// Wird in einem Dokument-Ordner eingelesen?
pub fn wanted(ext: &str) -> bool {
    DOC.contains(&ext) || IMAGES.contains(&ext)
}

// ---------- PDFium (eine Bibliothek je Prozess, intern abgesichert) ----------
static PDFIUM_DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();
static PDFIUM: OnceLock<Result<Pdfium, String>> = OnceLock::new();

/// Wo pdfium.dll liegt (die App setzt den Programmordner, bevor das erste PDF gelesen wird)
pub fn set_pdfium_dirs(dirs: Vec<PathBuf>) {
    let _ = PDFIUM_DIRS.set(dirs);
}

fn pdfium() -> Result<&'static Pdfium> {
    PDFIUM
        .get_or_init(|| {
            let mut dirs: Vec<PathBuf> = PDFIUM_DIRS.get().cloned().unwrap_or_default();
            if let Some(d) = std::env::var_os("UNFORGET_PDFIUM") {
                dirs.push(PathBuf::from(d));
            }
            if let Some(d) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
                dirs.push(d);
            }
            // beim Entwickeln und in den Tests: src-tauri/pdfium (tools/pdfium/fetch.ps1)
            dirs.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../pdfium"));
            for d in &dirs {
                let p = Pdfium::pdfium_platform_library_name_at_path(d);
                if p.is_file() {
                    return Pdfium::bind_to_library(&p).map(Pdfium::new).map_err(|e| format!("PDFium: {e}"));
                }
            }
            // Android: libpdfium.so liegt bei den Bibliotheken der App (in der APK) – der Linker findet sie am Namen
            #[cfg(target_os = "android")]
            return Pdfium::bind_to_library("libpdfium.so").map(Pdfium::new).map_err(|e| format!("PDFium: {e}"));
            #[cfg(not(target_os = "android"))]
            Err("PDFium fehlt (pdfium.dll)".into())
        })
        .as_ref()
        .map_err(|e| anyhow!("{e}"))
}

// ---------- Text auslesen ----------
#[derive(Default, Debug)]
pub struct Extract {
    pub text: String,
    pub pages: Option<i64>,
    /// Erstellt laut Datei (PDF-Info, docProps, meta.xml), ms
    pub created: Option<i64>,
    pub title: Option<String>,
    /// kaum Text gefunden (gescannt / Bild): spaeter Texterkennung
    pub needs_ocr: bool,
    /// pdf | office | none
    pub src: &'static str,
    /// erste Seite als Bild (nur PDF, wenn verlangt)
    pub thumb: Option<DynamicImage>,
}

pub fn extract(path: &Path, ext: &str, want_thumb: bool) -> Result<Extract> {
    let mut ex = match ext {
        "pdf" => pdf(path, want_thumb)?,
        "docx" | "docm" => docx(path)?,
        "odt" => odt(path)?,
        "xlsx" | "xlsm" | "xls" | "ods" => sheet(path, ext)?,
        _ => Extract { needs_ocr: true, src: "none", ..Default::default() },
    };
    ex.text = tidy(&ex.text);
    if ex.text.len() > MAX_TEXT {
        let mut n = MAX_TEXT;
        while !ex.text.is_char_boundary(n) {
            n -= 1;
        }
        ex.text.truncate(n);
    }
    Ok(ex)
}

/// Zeilenenden vereinheitlichen, Leerzeichen am Zeilenende und mehr als eine Leerzeile weg
pub(crate) fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut blank = 0;
    for line in s.replace("\r\n", "\n").replace(['\r', '\u{2028}', '\u{2029}'], "\n").split('\n') {
        let l = line.trim_end_matches([' ', '\t']).replace('\u{0}', "");
        if l.trim() == "" && l.contains('\u{c}') {
            // Seitengrenze bleibt (ohne Leerzeilen davor und danach)
            while out.ends_with("\n\n") {
                out.pop();
            }
            // auch nach einer leeren ersten Seite, damit die Seitennummern stimmen
            out.push_str("\u{c}\n");
            blank = 2;
            continue;
        }
        if l.trim().is_empty() {
            blank += 1;
            if blank > 1 || out.is_empty() {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(&l);
        out.push('\n');
    }
    out.trim_end_matches(['\n', '\u{c}', ' ']).to_string()
}

fn pdf(path: &Path, want_thumb: bool) -> Result<Extract> {
    let p = pdfium()?;
    let doc = p.load_pdf_from_file(path, None).map_err(|e| match e {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => anyhow!("PDF mit Passwort geschützt"),
        e => anyhow!("PDF nicht lesbar: {e}"),
    })?;
    let meta = doc.metadata();
    let created = meta.get(PdfDocumentMetadataTagType::CreationDate).and_then(|t| pdf_date(t.value()));
    let title = meta.get(PdfDocumentMetadataTagType::Title).map(|t| t.value().trim().to_string()).filter(|t| !t.is_empty());
    let pages = doc.pages();
    let n = pages.len() as usize;
    let mut text = String::new();
    let mut scanned = 0;
    for (i, page) in pages.iter().enumerate().take(MAX_PAGES) {
        let t = page.text().map(|t| t.all()).unwrap_or_default();
        if t.chars().filter(|c| c.is_alphanumeric()).count() < SCAN_CHARS {
            scanned += 1;
        }
        // Seitengrenze als Seitenvorschub (die Oberflaeche zeigt dort „Seite n“ und springt zur Seite mit dem Treffer)
        if i > 0 {
            text.push_str("\n\u{c}\n");
        }
        text.push_str(&t);
        if text.len() > MAX_TEXT {
            break;
        }
    }
    let thumb = if want_thumb && n > 0 { render(&doc, 0, 640).ok() } else { None };
    Ok(Extract { text, pages: Some(n as i64), created, title, needs_ocr: n > 0 && scanned * 2 >= n.min(MAX_PAGES), src: "pdf", thumb })
}

/// Seiten einer PDF als Bilder (fuer die Texterkennung); pages = welche (ab 0), width = Breite in Pixeln
pub fn render_pages(path: &Path, pages: &[usize], width: i32) -> Result<Vec<(usize, Result<DynamicImage>)>> {
    let p = pdfium()?;
    let doc = p.load_pdf_from_file(path, None).map_err(|e| anyhow!("PDF nicht lesbar: {e}"))?;
    Ok(pages.iter().map(|&i| (i, render(&doc, i, width))).collect())
}

/// PDF-Seite als JPEG (fuer „Öffnen mit“, ohne Bibliothek)
pub fn pdf_page_jpeg(path: &Path, page: usize) -> Result<Vec<u8>> {
    let (_, img) = render_pages(path, &[page], 1400)?.into_iter().next().ok_or_else(|| anyhow!("Seite fehlt"))?;
    let mut v = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut v, 88).encode_image(&img?.to_rgb8())?;
    Ok(v)
}

/// Bild einer fremden Datei fuer die Ansicht: was die WebView selbst zeigt, unveraendert; sonst (HEIC, TIFF, DNG …)
/// als JPEG gerechnet. Antwort: (Bytes, MIME-Typ)
pub fn view_bytes(p: &Path) -> Result<(Vec<u8>, &'static str)> {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        _ => None,
    };
    if let Some(m) = mime {
        return Ok((std::fs::read(p)?, m));
    }
    let img = crate::thumbs::decode_display(p)?;
    let img = if img.width().max(img.height()) > 3000 { img.resize(3000, 3000, image::imageops::FilterType::Triangle) } else { img };
    let mut v = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut v, 90).encode_image(&img.to_rgb8())?;
    Ok((v, "image/jpeg"))
}

/// Seitenzahl einer PDF (fuer „Öffnen mit“, ohne Bibliothek)
pub fn pdf_pages(path: &Path) -> Result<usize> {
    let p = pdfium()?;
    let doc = p.load_pdf_from_file(path, None).map_err(|e| anyhow!("PDF nicht lesbar: {e}"))?;
    Ok(doc.pages().len() as usize)
}

fn render(doc: &PdfDocument, page: usize, width: i32) -> Result<DynamicImage> {
    let pg = doc.pages().get(page as PdfPageIndex)?;
    let cfg = PdfRenderConfig::new().set_target_width(width).set_maximum_height(width * 3).render_form_data(true);
    let bmp = pg.render_with_config(&cfg)?;
    // Hintergrund ist weiss; transparente Seiten sonst schwarz im JPEG
    let img = bmp.as_image()?;
    let mut bg = image::RgbaImage::from_pixel(img.width(), img.height(), image::Rgba([255, 255, 255, 255]));
    image::imageops::overlay(&mut bg, &img.to_rgba8(), 0, 0);
    Ok(DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(bg).to_rgb8()))
}

/// "D:20240312101500+01'00'" -> ms
fn pdf_date(s: &str) -> Option<i64> {
    let s = s.trim().trim_start_matches("D:");
    let d: String = s.chars().take(14).collect();
    if d.len() < 8 || !d.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let num = |a: usize, b: usize, def: u32| d.get(a..b).and_then(|x| x.parse::<u32>().ok()).unwrap_or(def);
    let (y, mo, da, h, mi, se) = (num(0, 4, 0) as i32, num(4, 6, 1), num(6, 8, 1), num(8, 10, 0), num(10, 12, 0), num(12, 14, 0));
    let rest = s.get(d.len()..).unwrap_or("");
    let nd = chrono::NaiveDate::from_ymd_opt(y, mo, da)?.and_hms_opt(h, mi, se)?;
    if !(1990..=2100).contains(&y) {
        return None;
    }
    match rest.chars().next() {
        Some('Z') => Some(nd.and_utc().timestamp_millis()),
        Some(c @ ('+' | '-')) => {
            let digits: String = rest[1..].chars().filter(|c| c.is_ascii_digit()).collect();
            let oh: i64 = digits.get(0..2).and_then(|x| x.parse().ok()).unwrap_or(0);
            let om: i64 = digits.get(2..4).and_then(|x| x.parse().ok()).unwrap_or(0);
            let off = (oh * 60 + om) * 60_000 * if c == '-' { -1 } else { 1 };
            Some(nd.and_utc().timestamp_millis() - off)
        }
        _ => dates::local_ms(y, mo, da, h, mi, se),
    }
}

/// ISO-Datum aus docProps/meta.xml ("2024-03-12T10:15:00Z", ohne Zone = Ortszeit)
fn iso_date(s: &str) -> Option<i64> {
    let s = s.trim();
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(t.timestamp_millis());
    }
    let nd = chrono::NaiveDateTime::parse_from_str(s.get(..19)?, "%Y-%m-%dT%H:%M:%S").ok()?;
    use chrono::{Datelike, Timelike};
    if !(1990..=2100).contains(&nd.year()) {
        return None;
    }
    dates::local_ms(nd.year(), nd.month(), nd.day(), nd.hour(), nd.minute(), nd.second())
}

fn zip_open(path: &Path) -> Result<zip::ZipArchive<std::fs::File>> {
    Ok(zip::ZipArchive::new(std::fs::File::open(path)?).context("keine gültige Office-Datei")?)
}

fn zip_text(z: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<String> {
    let mut f = z.by_name(name).ok()?;
    let mut s = String::new();
    f.by_ref().take(64 << 20).read_to_string(&mut s).ok()?;
    Some(s)
}

/// &amp; &lt; &#228; … in Text umwandeln
fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&(#x[0-9a-fA-F]+|#[0-9]+|amp|lt|gt|quot|apos);").unwrap());
    RE.replace_all(s, |c: &regex::Captures| {
        let e = &c[1];
        match e {
            "amp" => "&".into(),
            "lt" => "<".into(),
            "gt" => ">".into(),
            "quot" => "\"".into(),
            "apos" => "'".into(),
            _ => {
                let n = if let Some(h) = e.strip_prefix("#x") { u32::from_str_radix(h, 16).ok() } else { e[1..].parse().ok() };
                n.and_then(char::from_u32).map(String::from).unwrap_or_default()
            }
        }
    })
    .into_owned()
}

/// Ein Wert aus docProps/core.xml oder meta.xml, z. B. tag("dcterms:created")
fn xml_value(xml: &str, tag: &str) -> Option<String> {
    let start = xml.find(&format!("<{tag}"))?;
    let open_end = xml[start..].find('>')? + start + 1;
    let close = xml[open_end..].find(&format!("</{tag}>"))? + open_end;
    Some(unescape(xml[open_end..close].trim())).filter(|s| !s.is_empty())
}

/// Word: Text aus <w:t>, Absaetze </w:p>, Tabs, Umbrueche
fn word_xml(xml: &str, out: &mut String) {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<(/?)w:(p|t|tab|br|cr)(?:\s[^>]*?)?(/?)>|<[^>]*>|([^<]+)").unwrap());
    let mut in_t = false;
    for c in RE.captures_iter(xml) {
        if let Some(txt) = c.get(4) {
            if in_t {
                out.push_str(&unescape(txt.as_str()));
            }
            continue;
        }
        let Some(tag) = c.get(2) else { continue };
        let (close, empty) = (!c[1].is_empty(), !c[3].is_empty());
        match tag.as_str() {
            "t" => in_t = !close && !empty,
            "p" if close || empty => out.push('\n'),
            "tab" => out.push('\t'),
            "br" | "cr" => out.push('\n'),
            _ => {}
        }
    }
}

fn office_props(z: &mut zip::ZipArchive<std::fs::File>) -> (Option<i64>, Option<String>) {
    let Some(core) = zip_text(z, "docProps/core.xml") else { return (None, None) };
    (xml_value(&core, "dcterms:created").and_then(|s| iso_date(&s)), xml_value(&core, "dc:title"))
}

fn docx(path: &Path) -> Result<Extract> {
    let mut z = zip_open(path)?;
    let names: Vec<String> = z.file_names().filter_map(|n| n.ok().map(|n| n.to_string())).collect();
    let part = |pre: &str| {
        let mut v: Vec<&String> = names.iter().filter(|n| n.starts_with(pre) && n.ends_with(".xml")).collect();
        v.sort();
        v.into_iter().cloned().collect::<Vec<_>>()
    };
    // Kopfzeilen zuerst (dort steht oft der Absender), dann Text, Fussnoten, Fusszeilen
    let mut order = part("word/header");
    order.push("word/document.xml".into());
    order.extend(part("word/footnotes"));
    order.extend(part("word/footer"));
    let mut text = String::new();
    let mut found = false;
    for n in order {
        if let Some(x) = zip_text(&mut z, &n) {
            found |= n == "word/document.xml";
            word_xml(&x, &mut text);
            text.push('\n');
        }
    }
    if !found {
        return Err(anyhow!("keine Word-Datei"));
    }
    let (created, title) = office_props(&mut z);
    Ok(Extract { text, created, title, src: "office", ..Default::default() })
}

fn odt(path: &Path) -> Result<Extract> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<(/?)text:(p|h|tab|line-break|s)(\s[^>]*?)?(/?)>|<[^>]*>|([^<]+)"#).unwrap());
    static RE_C: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"text:c="(\d+)""#).unwrap());
    let mut z = zip_open(path)?;
    let xml = zip_text(&mut z, "content.xml").ok_or_else(|| anyhow!("keine ODT-Datei"))?;
    let body = xml.find("<office:body").map(|i| &xml[i..]).unwrap_or(&xml);
    let mut text = String::new();
    let mut depth = 0i32;
    for c in RE.captures_iter(body) {
        if let Some(t) = c.get(5) {
            if depth > 0 {
                text.push_str(&unescape(t.as_str()));
            }
            continue;
        }
        let Some(tag) = c.get(2) else { continue };
        let (close, empty) = (!c[1].is_empty(), !c[4].is_empty());
        match tag.as_str() {
            "p" | "h" if close => {
                depth -= 1;
                text.push('\n');
            }
            "p" | "h" if empty => text.push('\n'),
            "p" | "h" => depth += 1,
            "tab" => text.push('\t'),
            "line-break" => text.push('\n'),
            "s" => {
                let n = c.get(3).and_then(|a| RE_C.captures(a.as_str())).and_then(|m| m[1].parse().ok()).unwrap_or(1usize);
                text.push_str(&" ".repeat(n.min(100)));
            }
            _ => {}
        }
    }
    let meta = zip_text(&mut z, "meta.xml").unwrap_or_default();
    let created = xml_value(&meta, "meta:creation-date").and_then(|s| iso_date(&s));
    let title = xml_value(&meta, "dc:title");
    Ok(Extract { text, created, title, src: "office", ..Default::default() })
}

fn sheet(path: &Path, ext: &str) -> Result<Extract> {
    use calamine::{open_workbook_auto, Data, Reader};
    let mut wb = open_workbook_auto(path).map_err(|e| anyhow!("Tabelle nicht lesbar: {e}"))?;
    let mut text = String::new();
    let names = wb.sheet_names().to_owned();
    for name in names {
        let Ok(r) = wb.worksheet_range(&name) else { continue };
        if r.is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&format!("[{name}]\n"));
        for row in r.rows() {
            let cells: Vec<String> = row
                .iter()
                .map(|c| match c {
                    Data::Empty => String::new(),
                    Data::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", *f as i64),
                    c => c.to_string(),
                })
                .collect();
            let n = cells.iter().rposition(|c| !c.trim().is_empty()).map(|i| i + 1).unwrap_or(0);
            if n > 0 {
                text.push_str(&cells[..n].join("\t"));
                text.push('\n');
            }
            if text.len() > MAX_TEXT {
                break;
            }
        }
    }
    let (created, title) = if ext == "ods" {
        let mut z = zip_open(path)?;
        let meta = zip_text(&mut z, "meta.xml").unwrap_or_default();
        (xml_value(&meta, "meta:creation-date").and_then(|s| iso_date(&s)), xml_value(&meta, "dc:title"))
    } else if ext == "xls" {
        (None, None)
    } else {
        office_props(&mut zip_open(path)?)
    };
    Ok(Extract { text, created, title, src: "office", ..Default::default() })
}

/// Datum eines Dokuments: Dateiname, sonst Erstelldatum laut Datei, sonst Aenderungsdatum
pub fn resolve_date(name: &str, created: Option<i64>, mtime: i64, cfg: &DateCfg) -> dates::Resolved {
    let r = dates::resolve(false, name, None, mtime, cfg);
    match created {
        Some(ms) if r.src == dates::SRC_MTIME => dates::Resolved { ms, src: SRC_DOC },
        _ => r,
    }
}

pub const SRC_TEXT: &str = "Datum im Text";

/// Datum im Dokumentbereich: das Datum aus dem Text (Rechnungsdatum, Kaufdatum …) zuerst, sonst wie oben bzw. wie bei Fotos (EXIF)
pub fn resolve_doc_date(kind: &str, name: &str, meta: Option<i64>, content: Option<i64>, mtime: i64, cfg: &DateCfg) -> dates::Resolved {
    if let Some(ms) = content {
        return dates::Resolved { ms, src: SRC_TEXT };
    }
    if kind == "doc" { resolve_date(name, meta, mtime, cfg) } else { dates::resolve(kind == "video", name, meta, mtime, cfg) }
}

/// taken_at/day/date_src eines Assets im Dokumentbereich neu setzen (Korrektur von Hand hat Vorrang)
pub fn apply_doc_date(c: &Connection, id: i64, cfg: &DateCfg) -> Result<()> {
    let (kind, name, meta, mtime, fix, content): (String, String, Option<i64>, i64, Option<i64>, Option<i64>) = c.query_row(
        "SELECT a.kind, COALESCE(a.name,''), a.meta_date, COALESCE(a.mtime,0), a.date_fix, d.doc_date FROM asset a LEFT JOIN doc d ON d.asset_id=a.id WHERE a.id=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
    )?;
    let r = crate::edit::with_fix(resolve_doc_date(&kind, &name, meta, content, mtime, cfg), fix);
    c.execute("UPDATE asset SET taken_at=?2, day=?3, date_src=?4 WHERE id=?1", params![id, r.ms, dates::day_of(r.ms), r.src])?;
    Ok(())
}

// ---------- Angaben (Art, Datum, Betrag, Absender, Fristen) ----------
/// Tag als ms (12 Uhr Ortszeit, damit der Kalendertag bei jeder Zeitumstellung stimmt)
pub fn day_ms(d: chrono::NaiveDate) -> Option<i64> {
    use chrono::Datelike;
    dates::local_ms(d.year(), d.month(), d.day(), 12, 0, 0)
}

fn today() -> chrono::NaiveDate {
    chrono::Local::now().date_naive()
}

/// Angaben aus dem gespeicherten Text neu bestimmen und speichern, danach das Datum setzen.
/// Korrekturen von Hand (doc.user, Fristen mit src='user') bleiben unberuehrt.
pub fn refresh_facts(c: &Connection, asset: i64, cfg: &DateCfg, device: &str) -> Result<()> {
    let (name, ext): (String, String) = c.query_row("SELECT COALESCE(name,''), COALESCE(ext,'') FROM asset WHERE id=?", [asset], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let body: String = c.query_row("SELECT body FROM doc_fts WHERE rowid=?", [asset], |r| r.get(0)).optional()?.unwrap_or_default();
    let sheet = matches!(ext.as_str(), "xlsx" | "xlsm" | "xls" | "ods");
    let mut f = crate::facts::analyze(&body, &name, sheet, today());
    // eigene Regeln (Text/Logo -> Absender, Art) vor den Korrekturen von Hand
    crate::rules::apply(c, asset, &body, &mut f)?;
    let now = db::now_ms();
    let vat = if f.vat.is_empty() { None } else { Some(serde_json::to_string(&f.vat)?) };
    let dir = direction(c, asset, f.sender.as_deref(), &body)?;
    c.execute(
        "UPDATE doc SET dtype=?2, doc_date=?3, amount=?4, currency=?5, sender=?6, vat=?9, direction=?10, updated=?7, device=?8 WHERE asset_id=?1",
        params![asset, f.dtype, f.date.and_then(day_ms), f.amount, f.currency, f.sender, now, device, vat, dir],
    )?;
    // Fristen aus dem Text: ersetzen die alten automatischen; „erledigt“ bleibt, solange das Datum gleich bleibt
    let old: Vec<(String, Option<i64>, String, bool)> = {
        let mut s = c.prepare("SELECT kind, at, src, done FROM doc_due WHERE asset_id=?")?;
        let v = s.query_map([asset], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
        v
    };
    for (kind, at, src, _) in &old {
        if src == "auto" && !f.dues.iter().any(|(k, d)| k == kind && day_ms(*d) == *at) {
            c.execute("DELETE FROM doc_due WHERE asset_id=? AND kind=?", params![asset, kind])?;
        }
    }
    for (kind, d) in &f.dues {
        let at = day_ms(*d);
        match old.iter().find(|o| o.0 == *kind) {
            Some((_, _, src, _)) if src == "user" => {}
            Some((_, oat, _, _)) if *oat == at => {}
            _ => {
                c.execute(
                    "INSERT OR REPLACE INTO doc_due(asset_id, kind, at, src, done, device, updated) VALUES(?1,?2,?3,'auto',0,?4,?5)",
                    params![asset, kind, at, device, now],
                )?;
            }
        }
    }
    c.execute("INSERT OR REPLACE INTO job(asset_id, step, ver, state, err) VALUES(?, 'facts', ?, 1, NULL)", (asset, crate::facts::FACTS_VER))?;
    apply_doc_date(c, asset, cfg)
}

/// Eigene Betriebsnamen (Einstellung ownNames, je Zeile einer), gefaltet; kurze (< 4 Zeichen) zaehlen nicht
pub fn own_names(c: &Connection) -> Result<Vec<String>> {
    let v = db::setting_get(c, "ownNames")?;
    let text = match v {
        Some(serde_json::Value::String(s)) => s,
        Some(serde_json::Value::Array(a)) => a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    };
    Ok(text.lines().map(|l| crate::facts::fold(l.trim())).filter(|l| l.chars().count() >= 4).collect())
}

/// Eingang (Rechnung an mich, Vorsteuer) oder Ausgang (meine Rechnung): Ordner fuer Ausgangsrechnungen, sonst
/// mein Betriebsname als Absender bzw. oben im Kopf (erste Zeilen) ohne anderen Absender
fn direction(c: &Connection, asset: i64, sender: Option<&str>, body: &str) -> Result<&'static str> {
    let out_root: bool = c.query_row(
        "SELECT COALESCE(MAX(r.docs_out), 0) FROM file f JOIN root r ON r.id=f.root_id WHERE f.asset_id=?",
        [asset],
        |r| r.get(0),
    )?;
    if out_root {
        return Ok("out");
    }
    let own = own_names(c)?;
    if !own.is_empty() {
        let s = crate::facts::fold(sender.unwrap_or(""));
        let head: String = body.lines().take(6).map(crate::facts::fold).collect::<Vec<_>>().join("\n");
        let mine = |t: &str| own.iter().any(|o| t.contains(o.as_str()));
        if (!s.is_empty() && (mine(&s) || own.iter().any(|o| s.len() >= 4 && o.contains(&s)))) || (s.is_empty() && mine(&head)) {
            return Ok("out");
        }
    }
    Ok("in")
}

/// Korrektur von Hand: key = dtype | amount | currency | sender | vat | direction; value None = wieder wie erkannt,
/// Some(Null) = bewusst leer
pub fn set_fact(c: &Connection, asset: i64, key: &str, value: Option<serde_json::Value>, device: &str) -> Result<()> {
    use serde_json::Value;
    let ok = match (key, &value) {
        (_, None) | (_, Some(Value::Null)) => matches!(key, "dtype" | "amount" | "currency" | "sender" | "vat" | "direction"),
        ("direction", Some(Value::String(s))) => matches!(s.as_str(), "in" | "out"),
        ("vat", Some(v @ Value::Array(a))) => {
            a.len() <= 8 && serde_json::from_value::<Vec<crate::facts::Vat>>(v.clone()).map(|x| x.iter().all(|y| (0.0..=100.0).contains(&y.rate) && y.net.is_finite() && y.vat.is_finite())).unwrap_or(false)
        }
        ("dtype", Some(Value::String(s))) => crate::facts::TYPES.contains(&s.as_str()),
        ("amount", Some(Value::Number(n))) => n.as_f64().map(|x| x.is_finite()).unwrap_or(false),
        ("currency", Some(Value::String(s))) => s.len() <= 8,
        ("sender", Some(Value::String(s))) => s.chars().count() <= 200,
        _ => false,
    };
    if !ok {
        return Err(anyhow!("ungültige Angabe {key}"));
    }
    let path = format!("$.{key}");
    let n = match value {
        None => c.execute("UPDATE doc SET user=json_remove(user, ?2), device=?3, updated=?4 WHERE asset_id=?1", params![asset, path, device, db::now_ms()])?,
        Some(v) => {
            // leerer Text = bewusst leer
            let v = match v {
                Value::String(s) if s.trim().is_empty() => Value::Null,
                Value::String(s) => Value::String(s.trim().to_string()),
                v => v,
            };
            c.execute(
                "UPDATE doc SET user=json_set(user, ?2, json(?3)), device=?4, updated=?5 WHERE asset_id=?1",
                params![asset, path, v.to_string(), device, db::now_ms()],
            )?
        }
    };
    if n == 0 {
        return Err(anyhow!("unbekanntes Dokument {asset}"));
    }
    crate::changes::doc(c, asset)
}

/// Frist von Hand setzen (at None = entfernt) oder (reset) wieder die erkannte nehmen
pub fn set_due(c: &Connection, asset: i64, kind: &str, at: Option<i64>, reset: bool, cfg: &DateCfg, device: &str) -> Result<()> {
    if !crate::facts::DUE_KINDS.contains(&kind) {
        return Err(anyhow!("unbekannte Frist {kind}"));
    }
    if reset {
        c.execute("DELETE FROM doc_due WHERE asset_id=? AND kind=?", params![asset, kind])?;
        refresh_facts(c, asset, cfg, device)?;
        return crate::changes::doc_due(c, asset, kind);
    }
    c.execute(
        "INSERT OR REPLACE INTO doc_due(asset_id, kind, at, src, done, device, updated) VALUES(?1,?2,?3,'user',0,?4,?5)",
        params![asset, kind, at, device, db::now_ms()],
    )?;
    crate::changes::doc_due(c, asset, kind)
}

pub fn due_done(c: &Connection, asset: i64, kind: &str, done: bool, device: &str) -> Result<()> {
    c.execute("UPDATE doc_due SET done=?3, device=?4, updated=?5 WHERE asset_id=?1 AND kind=?2", params![asset, kind, done, device, db::now_ms()])?;
    crate::changes::doc_due(c, asset, kind)
}

/// So viele Tage vorher erinnern / so lange nach dem Termin noch zeigen (je Art)
const DUE_WINDOW: &str = "CASE x.kind WHEN 'pay' THEN 14 WHEN 'end' THEN 30 ELSE 60 END";
const DUE_GRACE: &str = "CASE x.kind WHEN 'pay' THEN 30 ELSE 7 END";
const NOW_MS: &str = "(CAST(strftime('%s','now') AS INTEGER)*1000)";

#[derive(Serialize, Debug)]
pub struct DueItem {
    pub id: i64,
    pub kind: String,
    pub at: i64,
    pub name: String,
    pub title: Option<String>,
    pub sender: Option<String>,
    pub amount: Option<f64>,
    pub currency: Option<String>,
    pub dtype: Option<String>,
}

/// Offene Fristen, an die jetzt erinnert wird (bald oder gerade vorbei), die naechste zuerst
pub fn upcoming(c: &Connection) -> Result<Vec<DueItem>> {
    let mut s = c.prepare(&format!(
        "SELECT x.asset_id, x.kind, x.at, it.name, it.title, it.sender, it.amount, it.currency, it.dtype
         FROM doc_due x JOIN ({}) it ON it.id=x.asset_id
         WHERE x.done=0 AND x.at IS NOT NULL
           AND x.at <= {NOW_MS} + ({DUE_WINDOW})*86400000 AND x.at >= {NOW_MS} - ({DUE_GRACE})*86400000
         ORDER BY x.at",
        *ITEM_SQL
    ))?;
    let v = s
        .query_map([], |r| {
            Ok(DueItem {
                id: r.get(0)?,
                kind: r.get(1)?,
                at: r.get(2)?,
                name: r.get(3)?,
                title: r.get(4)?,
                sender: r.get(5)?,
                amount: r.get(6)?,
                currency: r.get(7)?,
                dtype: r.get(8)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

// ---------- Vorschlaege aus den Fotos ----------
/// Fotos, die wie ein Dokument aussehen (Inhaltssuche): (asset_id, Punkte), beste zuerst.
/// pos/neg: Merkmale von Suchtexten („ein Kassenzettel“ …, „ein Foto von Menschen“ …). Schon beantwortete fehlen.
/// Suchtexte fuer die Vorschlaege (englisch: damit arbeitet das Modell am genauesten)
pub const SUGGEST_POS: &[&str] = &["a photo of a receipt", "a photo of a printed document", "a photo of a letter on paper", "a scanned document", "a photo of an invoice", "a photo of a paper form"];
pub const SUGGEST_NEG: &[&str] = &["a photo of people", "a landscape photo", "a photo of an animal", "a photo of food", "a screenshot of a phone screen",
    "a photo of a computer monitor", "a photo of a sign on a wall", "a photo of a machine"];
/// Grenze (an ~4000 echten Fotos bestimmt, examples/doc_suggest.rs): darueber fast nur Papier, darunter Bildschirme und Schilder
pub const SUGGEST_MIN: f32 = 0.07;

/// Punkte je Foto: bester Treffer der Dokument-Texte, abzueglich der Haelfte des besten Gegen-Texts
pub fn suggest_scores(ix: &crate::clip::Index, pos: &[Vec<f32>], neg: &[Vec<f32>]) -> Vec<(i64, f32)> {
    let p: Vec<Vec<f32>> = pos.iter().map(|q| ix.scores(q)).collect();
    let n: Vec<Vec<f32>> = neg.iter().map(|q| ix.scores(q)).collect();
    ix.ids
        .iter()
        .enumerate()
        .map(|(i, &id)| {
            let sp = p.iter().map(|s| s[i]).fold(f32::MIN, f32::max);
            let sn = n.iter().map(|s| s[i]).fold(0.0f32, f32::max);
            (id, sp - sn * 0.5)
        })
        .collect()
}

pub fn suggest(c: &Connection, ix: &crate::clip::Index, pos: &[Vec<f32>], neg: &[Vec<f32>], min: f32, limit: usize) -> Result<Vec<(i64, f32)>> {
    let ok: std::collections::HashSet<i64> = {
        let mut s = c.prepare(
            "SELECT a.id FROM asset a WHERE a.area='photos' AND a.kind='photo' AND a.hidden=0
               AND NOT EXISTS(SELECT 1 FROM doc_pick p WHERE p.asset_id=a.id)
               AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id)",
        )?;
        let v = s.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        v
    };
    let mut v: Vec<(i64, f32)> = suggest_scores(ix, pos, neg).into_iter().filter(|(id, s)| *s >= min && ok.contains(id)).collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1));
    v.truncate(limit);
    Ok(v)
}

/// Vorschlag beantworten: accept = ist ein Dokument (zieht in die Dokumente um, Text per Texterkennung), sonst nicht mehr vorschlagen
pub fn pick(c: &mut Connection, ids: &[i64], accept: bool) -> Result<()> {
    let device = device_id(c)?;
    let tx = c.transaction()?;
    for &id in ids {
        tx.execute(
            "INSERT OR REPLACE INTO doc_pick(asset_id, state, device, updated) VALUES(?1,?2,?3,?4)",
            params![id, accept as i64, device, db::now_ms()],
        )?;
        if accept {
            tx.execute("UPDATE asset SET area='documents' WHERE id=? AND area='photos'", [id])?;
        }
        crate::changes::doc_pick(&tx, id, accept as i64)?;
    }
    tx.commit()?;
    Ok(())
}

/// Aus den Fotos uebernommenes Dokument zurueck zu den Fotos (wird nicht mehr vorgeschlagen)
pub fn unpick(c: &Connection, id: i64) -> Result<()> {
    let device = device_id(c)?;
    let n = c.execute("UPDATE doc_pick SET state=0, device=?2, updated=?3 WHERE asset_id=?1 AND state=1", params![id, device, db::now_ms()])?;
    if n == 0 {
        return Err(anyhow!("liegt in einem Dokument-Ordner"));
    }
    c.execute("UPDATE asset SET area='photos' WHERE id=?", [id])?;
    crate::changes::doc_pick(c, id, 0)?;
    // Datum wieder wie bei Fotos
    crate::edit::apply_date(c, id)
}

// ---------- Speichern ----------
/// Kennung dieses Geraets (fuer den spaeteren Abgleich PC <-> Handy)
pub fn device_id(c: &Connection) -> Result<String> {
    crate::changes::device(c)
}

/// Ausgelesenen Text eines Assets speichern (Volltext + Kennzahlen). Korrekturen von Hand (doc.user) bleiben.
pub fn store(c: &Connection, asset: i64, name: &str, ex: &Extract, device: &str) -> Result<()> {
    let chars = ex.text.chars().filter(|c| !c.is_whitespace()).count() as i64;
    c.execute(
        "INSERT INTO doc(asset_id, pages, chars, src, needs_ocr, title, device, updated) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT(asset_id) DO UPDATE SET pages=excluded.pages, chars=excluded.chars, src=excluded.src, needs_ocr=excluded.needs_ocr,
           title=excluded.title, device=excluded.device, updated=excluded.updated",
        params![asset, ex.pages, chars, ex.src, ex.needs_ocr, ex.title, device, db::now_ms()],
    )?;
    put_text(c, asset, name, &ex.text)
}

/// Dateiname eines Assets hat sich geaendert (Ordnen, Zuruecknehmen): Name in asset und in den Suchindizes
/// (Text bleibt). Ohne Eintrag in der Suche (Foto, noch nicht gelesen) nur asset.
pub fn rename_asset(c: &Connection, asset: i64, name: &str) -> Result<()> {
    c.execute("UPDATE asset SET name=?2, updated=?3 WHERE id=?1", params![asset, name, db::now_ms()])?;
    let body: Option<String> = c.query_row("SELECT body FROM doc_fts WHERE rowid=?", [asset], |r| r.get(0)).optional()?;
    if let Some(body) = body {
        put_text(c, asset, name, &body)?;
    }
    Ok(())
}

/// Einmalig (Einstellung ocrRot1): Seiten, die die Texterkennung ungedreht mit sehr wenigen Buchstaben gelesen hat
/// (oft kopfueber), noch einmal lesen – mit dem strengeren Massstab (ocr::GOOD_LETTERS) probiert sie dann die anderen
/// Lagen. Antwort: so viele Dokumente kommen neu dran.
pub fn recheck_weak_ocr(c: &Connection) -> Result<usize> {
    if db::setting_get(c, "ocrRot1")?.is_some() {
        return Ok(0);
    }
    let rows: Vec<(i64, String)> = c.prepare("SELECT asset_id, lines FROM doc_page WHERE rotated=0")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let mut ids: Vec<i64> = rows
        .into_iter()
        .filter(|(_, json)| {
            let v: Vec<serde_json::Value> = serde_json::from_str(json).unwrap_or_default();
            let n: usize = v.iter().filter_map(|l| l.get("text").and_then(|t| t.as_str())).map(|t| t.chars().filter(|ch| ch.is_alphabetic()).count()).sum();
            !v.is_empty() && n < crate::ocr::GOOD_LETTERS
        })
        .map(|(id, _)| id)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let tx = c.unchecked_transaction()?;
    for id in &ids {
        tx.execute("UPDATE doc SET needs_ocr=1 WHERE asset_id=?", [id])?;
        tx.execute("DELETE FROM job WHERE asset_id=? AND step='ocr'", [id])?;
    }
    db::setting_set(&tx, "ocrRot1", &serde_json::json!(true))?;
    tx.commit()?;
    Ok(ids.len())
}

/// Einmalig (Einstellung nameFix1): Assets, deren Name zu keiner ihrer Dateien mehr passt (nach „Ordnen“ mit 0.1.13),
/// bekommen den Namen ihrer ersten Datei. Assets ohne Datei (Papierkorb, fehlend) bleiben, wie sie sind.
pub fn fix_stale_names(c: &Connection) -> Result<usize> {
    if db::setting_get(c, "nameFix1")?.is_some() {
        return Ok(0);
    }
    let rows: Vec<(i64, Option<String>, String)> = c
        .prepare("SELECT a.id, a.name, MIN(f.rel_path) FROM asset a JOIN file f ON f.asset_id=a.id GROUP BY a.id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let base = |s: &str| s.rsplit(['/', '\\']).next().unwrap_or(s).to_string();
    let mut n = 0;
    let tx = c.unchecked_transaction()?;
    for (id, name, first) in rows {
        let Some(name) = name else { continue };
        let ok: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM file WHERE asset_id=?1 AND (rel_path=?2 OR rel_path LIKE '%/' || ?2))", params![id, name], |r| r.get(0))?;
        if !ok {
            rename_asset(&tx, id, &base(&first))?;
            n += 1;
        }
    }
    db::setting_set(&tx, "nameFix1", &serde_json::json!(true))?;
    tx.commit()?;
    Ok(n)
}

/// Text in beide Suchindizes (Wortanfang und mitten im Wort)
fn put_text(c: &Connection, asset: i64, name: &str, text: &str) -> Result<()> {
    for t in ["doc_fts", "doc_tri"] {
        c.execute(&format!("DELETE FROM {t} WHERE rowid=?"), [asset])?;
        c.execute(&format!("INSERT INTO {t}(rowid, name, body) VALUES(?1, ?2, ?3)"), params![asset, search_name(name), text])?;
    }
    Ok(())
}

/// Seiten ohne eigenen Text (gescannt): Seitennummern ab 0. Bilder: [0].
pub fn pages_without_text(c: &Connection, asset: i64) -> Result<Vec<usize>> {
    let (ext, pages): (String, Option<i64>) =
        c.query_row("SELECT COALESCE(a.ext,''), d.pages FROM asset a LEFT JOIN doc d ON d.asset_id=a.id WHERE a.id=?", [asset], |r| Ok((r.get(0)?, r.get(1)?)))?;
    if ext != "pdf" {
        return Ok(vec![0]);
    }
    let body: String = c.query_row("SELECT body FROM doc_fts WHERE rowid=?", [asset], |r| r.get(0)).optional()?.unwrap_or_default();
    let parts: Vec<&str> = body.split('\u{c}').collect();
    let n = (pages.unwrap_or(0) as usize).min(MAX_PAGES);
    Ok((0..n).filter(|&i| parts.get(i).map(|p| p.chars().filter(|c| c.is_alphanumeric()).count() < SCAN_CHARS).unwrap_or(true)).collect())
}

/// Ergebnis der Texterkennung speichern: Text der erkannten Seiten ersetzt deren (fehlenden) Text, Zeilen mit Lage je Seite
pub fn store_ocr(c: &Connection, asset: i64, pages: &[(usize, crate::ocr::Page)], device: &str) -> Result<()> {
    let (ext, npages): (String, Option<i64>) =
        c.query_row("SELECT COALESCE(a.ext,''), d.pages FROM asset a LEFT JOIN doc d ON d.asset_id=a.id WHERE a.id=?", [asset], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let body: String = c.query_row("SELECT body FROM doc_fts WHERE rowid=?", [asset], |r| r.get(0)).optional()?.unwrap_or_default();
    let name: String = c.query_row("SELECT COALESCE(name,'') FROM asset WHERE id=?", [asset], |r| r.get(0))?;
    let text = if ext == "pdf" {
        let n = (npages.unwrap_or(1) as usize).max(1);
        let mut parts: Vec<String> = body.split('\u{c}').map(|s| s.trim_matches('\n').to_string()).collect();
        parts.resize(n.max(parts.len()), String::new());
        for (i, p) in pages {
            if let Some(slot) = parts.get_mut(*i) {
                *slot = p.text.clone();
            }
        }
        tidy(&parts.join("\n\u{c}\n"))
    } else {
        tidy(&pages.first().map(|(_, p)| p.text.clone()).unwrap_or_default())
    };
    let chars = text.chars().filter(|c| !c.is_whitespace()).count() as i64;
    let src = if ext == "pdf" { "pdf+ocr" } else { "ocr" };
    c.execute(
        "UPDATE doc SET chars=?2, src=?3, needs_ocr=0, device=?4, updated=?5 WHERE asset_id=?1",
        params![asset, chars, src, device, db::now_ms()],
    )?;
    put_text(c, asset, &name, &text)?;
    c.execute("DELETE FROM doc_page WHERE asset_id=?", [asset])?;
    let mut rot = serde_json::Map::new();
    for (i, p) in pages {
        c.execute(
            "INSERT INTO doc_page(asset_id, page, width, height, rotated, lines) VALUES(?1,?2,?3,?4,?5,?6)",
            params![asset, *i as i64, p.width, p.height, p.rotated, serde_json::to_string(&p.lines)?],
        )?;
        if p.rotated != 0 {
            rot.insert(i.to_string(), serde_json::json!(p.rotated));
        }
    }
    // 0.4: erkannte Drehung per Abgleich weitergeben (Handy zeigt sie so, auch ohne eigene Texterkennung) – nur wenn
    // sich etwas geaendert hat (sonst ginge jede erneute Erkennung als Aenderung an alle Geraete)
    let hash: String = c.query_row("SELECT hash FROM asset WHERE id=?", [asset], |r| r.get(0))?;
    let before: Option<String> = c.query_row("SELECT value FROM change WHERE kind='doc_rot' AND key=?", [&hash], |r| r.get(0)).optional()?.flatten();
    let now = (!rot.is_empty()).then(|| serde_json::Value::Object(rot));
    if before.and_then(|b| serde_json::from_str::<serde_json::Value>(&b).ok()) != now {
        crate::changes::record(c, "doc_rot", &hash, now)?;
    }
    Ok(())
}

/// Dateiname fuer die Suche: Trennzeichen als Leerzeichen, damit "2024-03_Rechnung_Firma.pdf" auch "Rechnung" findet
fn search_name(name: &str) -> String {
    name.chars().map(|c| if c == '_' || c == '-' || c == '.' { ' ' } else { c }).collect()
}

// ---------- Abfragen ----------
#[derive(Serialize, Debug, Clone)]
pub struct Item {
    pub id: i64,
    pub name: String,
    pub ext: String,
    pub kind: String,
    pub date: i64,
    pub date_src: Option<String>,
    pub size: i64,
    /// 1 Vorschaubild vorhanden, 0 noch nicht, -1 keines (Symbol zeigen)
    pub thumb: i64,
    pub pages: Option<i64>,
    pub chars: Option<i64>,
    pub needs_ocr: bool,
    pub title: Option<String>,
    /// Art, Betrag, Waehrung, Absender: Korrektur von Hand, sonst erkannt
    pub dtype: Option<String>,
    pub amount: Option<f64>,
    pub currency: Option<String>,
    pub sender: Option<String>,
    /// naechste offene Frist (Art, ms), falls bald oder gerade vorbei
    pub due_kind: Option<String>,
    pub due_at: Option<i64>,
    /// aus den Fotos uebernommen (kann zurueck)
    pub picked: bool,
    /// Umsatzsteuer je Satz (Korrektur von Hand oder erkannt); leer = keine Angabe
    pub vat: Vec<crate::facts::Vat>,
    /// in = Eingangsrechnung, out = eigene Ausgangsrechnung
    pub direction: Option<String>,
    /// Textstelle mit dem Suchbegriff; Treffer zwischen \u{1} und \u{2}
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    /// Anzeige der ersten Seite gedreht (Grad im Uhrzeigersinn, display_rot) – Vorschaubilder in Liste und Kacheln
    pub rot: u32,
}

/// Suchtext -> (Abfrage mitten im Wort fuer doc_tri, Abfrage Wortanfang fuer doc_fts mit den kurzen Woertern).
/// Dreiergruppen brauchen mindestens 3 Zeichen; kuerzere Woerter (z. B. „1“, „Nr“) gehen ueber den Wortanfang.
pub fn search_queries(text: &str) -> (Option<String>, Option<String>) {
    let (mut long, mut short) = (Vec::new(), Vec::new());
    for t in fts_query(text).map(|q| split_query(&q)).unwrap_or_default() {
        let bare = t.trim_end_matches('*').trim_matches('"').to_string();
        if bare.chars().count() >= 3 {
            long.push(format!("\"{bare}\""));
        } else {
            short.push(t);
        }
    }
    let j = |v: Vec<String>| if v.is_empty() { None } else { Some(v.join(" ")) };
    (j(long), j(short))
}

/// "\"a\"* \"b c\"" -> ["\"a\"*", "\"b c\""]
fn split_query(q: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = q.trim();
    while let Some(r) = rest.strip_prefix('"') {
        let end = r.find('"').unwrap_or(r.len());
        let mut t = format!("\"{}\"", &r[..end]);
        let mut after = r.get(end + 1..).unwrap_or("");
        if let Some(a) = after.strip_prefix('*') {
            t.push('*');
            after = a;
        }
        out.push(t);
        rest = after.trim_start();
    }
    out
}

/// Suchtext -> FTS5-Abfrage: jedes Wort muss vorkommen (auch als Wortanfang), Anfuehrungszeichen = genaue Wortfolge
pub fn fts_query(text: &str) -> Option<String> {
    let mut parts = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('"') {
            let (phrase, after) = r.split_once('"').unwrap_or((r, ""));
            let p = phrase.trim();
            if !p.is_empty() {
                parts.push(format!("\"{}\"", p.replace('"', "")));
            }
            rest = after.trim_start();
            continue;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let w = rest[..end].replace('"', "");
        // nur Satzzeichen (z. B. „-“) ergibt in FTS nichts
        if w.chars().any(|c| c.is_alphanumeric()) {
            parts.push(format!("\"{w}\"*"));
        }
        rest = rest[end..].trim_start();
    }
    if parts.is_empty() { None } else { Some(parts.join(" ")) }
}

/// Wert mit Korrektur von Hand (Schluessel in doc.user vorhanden, auch null = bewusst leer), sonst der erkannte
pub(crate) fn eff(key: &str) -> String {
    format!("CASE WHEN json_type(d.user,'$.{key}') IS NOT NULL THEN json_extract(d.user,'$.{key}') ELSE d.{key} END")
}

/// Spalten 0..=17 (siehe item); gefiltert auf sichtbare Dokumente
static ITEM_SQL: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT a.id, COALESCE(a.name,'') AS name, COALESCE(a.ext,'') AS ext, a.kind, a.taken_at, a.date_src, a.size, a.thumb,
            d.pages, d.chars, COALESCE(d.needs_ocr, a.kind<>'doc'), d.title AS title, {} AS dtype, {} AS amount, {} AS currency, {} AS sender,
            (SELECT x.kind||'|'||x.at FROM doc_due x WHERE x.asset_id=a.id AND x.done=0 AND x.at IS NOT NULL
               AND x.at <= {NOW_MS} + ({DUE_WINDOW})*86400000 AND x.at >= {NOW_MS} - ({DUE_GRACE})*86400000 ORDER BY x.at LIMIT 1) AS due,
            EXISTS(SELECT 1 FROM doc_pick p WHERE p.asset_id=a.id AND p.state=1) AS picked,
            {} AS vat, {} AS direction,
            COALESCE(CASE WHEN json_valid(d.user) THEN CAST(json_extract(d.user, '$.rot.\"0\"') AS INTEGER) END,
                     (SELECT p.rotated FROM doc_page p WHERE p.asset_id=a.id AND p.page=0),
                     (SELECT CAST(json_extract(ch.value, '$.\"0\"') AS INTEGER) FROM change ch WHERE ch.kind='doc_rot' AND ch.key=a.hash AND json_valid(ch.value)), 0) AS rot
         FROM asset a LEFT JOIN doc d ON d.asset_id=a.id
         WHERE a.area='documents' AND a.hidden=0 AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id)",
        eff("dtype"),
        eff("amount"),
        eff("currency"),
        eff("sender"),
        eff("vat"),
        eff("direction")
    )
});

fn item(r: &rusqlite::Row) -> rusqlite::Result<Item> {
    let due: Option<String> = r.get(16)?;
    let (due_kind, due_at) = match due.as_deref().and_then(|s| s.split_once('|')) {
        Some((k, at)) => (Some(k.to_string()), at.parse().ok()),
        None => (None, None),
    };
    Ok(Item {
        id: r.get(0)?,
        name: r.get(1)?,
        ext: r.get(2)?,
        kind: r.get(3)?,
        date: r.get(4)?,
        date_src: r.get(5)?,
        size: r.get(6)?,
        thumb: r.get(7)?,
        pages: r.get(8)?,
        chars: r.get(9)?,
        needs_ocr: r.get(10)?,
        title: r.get(11)?,
        dtype: r.get(12)?,
        amount: r.get(13)?,
        currency: r.get(14)?,
        sender: r.get(15)?,
        due_kind,
        due_at,
        picked: r.get(17)?,
        vat: r.get::<_, Option<String>>(18)?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default(),
        direction: r.get(19)?,
        snippet: None,
        rot: norm_rot(r.get::<_, Option<i64>>(20)?.unwrap_or(0)),
    })
}

/// Alle Dokumente (neueste zuerst) oder die Treffer einer Suche (beste zuerst); dtype: nur diese Art ("" = ohne Art)
pub fn list(c: &Connection, text: &str, dtype: Option<&str>) -> Result<Vec<Item>> {
    let (long, short) = search_queries(text);
    let ty = "(?3 IS NULL OR COALESCE(x.dtype,'') = ?3)";
    if long.is_none() && short.is_none() {
        let mut s = c.prepare(&format!(
            "SELECT * FROM ({}) x WHERE ?1 IS NULL AND ?2 IS NULL AND {ty} ORDER BY x.taken_at DESC, x.id DESC",
            *ITEM_SQL
        ))?;
        let v = s.query_map(params![None::<String>, None::<String>, dtype], item)?.collect::<Result<_, _>>()?;
        return Ok(v);
    }
    // mitten im Wort suchen (doc_tri), kurze Woerter zusaetzlich als Wortanfang (doc_fts); nur kurze: nur doc_fts
    let (table, main, extra) = match (&long, &short) {
        (Some(l), s) => ("doc_tri", l.clone(), s.clone()),
        (None, Some(s)) => ("doc_fts", s.clone(), None),
        (None, None) => unreachable!(),
    };
    let mut s = c.prepare(&format!(
        "WITH hit AS (SELECT rowid AS id, bm25({table}, 4.0, 1.0) AS score, snippet({table}, 1, char(1), char(2), '…', 14) AS snip
                      FROM {table} WHERE {table} MATCH ?1)
         SELECT x.*, hit.snip FROM ({}) x JOIN hit ON hit.id=x.id
         WHERE (?2 IS NULL OR x.id IN (SELECT rowid FROM doc_fts WHERE doc_fts MATCH ?2)) AND {ty}
         ORDER BY hit.score, x.taken_at DESC",
        *ITEM_SQL
    ))?;
    let v = s
        .query_map(params![main, extra, dtype], |r| {
            let mut it = item(r)?;
            it.snippet = r.get::<_, Option<String>>(21)?.filter(|s| !s.trim().is_empty());
            Ok(it)
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| anyhow!("Suche: {e}"))?;
    Ok(v)
}

/// Dokumente in der angegebenen Reihenfolge (Treffer eines Ausschnitts, einer gespeicherten Suche)
pub fn list_ids(c: &Connection, ids: &[i64]) -> Result<Vec<Item>> {
    let mut s = c.prepare(&format!("SELECT * FROM ({}) x WHERE x.id=?1", *ITEM_SQL))?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(it) = s.query_row([id], item).optional()? {
            out.push(it);
        }
    }
    Ok(out)
}

#[derive(Serialize)]
pub struct Detail {
    #[serde(flatten)]
    pub item: Item,
    pub text: String,
    pub src: Option<String>,
    pub created: Option<i64>,
    pub mtime: Option<i64>,
    pub files: Vec<FileRef>,
    /// erkannt (ohne Korrekturen); date = Datum im Text (ms)
    pub auto: AutoFacts,
    /// Korrekturen von Hand ({"sender": "…", "amount": null …}); Datum von Hand: date_src = „von Hand“
    pub user: serde_json::Value,
    pub date_fixed: bool,
    pub dues: Vec<Due>,
    /// Drehung der Anzeige je Seite (display_rot); rot_user: von Hand gedreht (sonst automatisch)
    pub rots: Vec<u32>,
    pub rot_user: bool,
}

#[derive(Serialize, Default)]
pub struct AutoFacts {
    pub dtype: Option<String>,
    pub date: Option<i64>,
    pub amount: Option<f64>,
    pub currency: Option<String>,
    pub sender: Option<String>,
    pub vat: Vec<crate::facts::Vat>,
    pub direction: Option<String>,
}

#[derive(Serialize)]
pub struct Due {
    pub kind: String,
    /// None = von Hand entfernt
    pub at: Option<i64>,
    pub src: String,
    pub done: bool,
}

pub fn detail(c: &Connection, id: i64) -> Result<Detail> {
    let it = c
        .query_row(&format!("SELECT * FROM ({}) x WHERE x.id=?1", *ITEM_SQL), [id], item)
        .optional()?
        .ok_or_else(|| anyhow!("unbekanntes Dokument {id}"))?;
    let text: String = c.query_row("SELECT body FROM doc_fts WHERE rowid=?", [id], |r| r.get(0)).optional()?.unwrap_or_default();
    let (src, mtime, meta, fix, user): (Option<String>, Option<i64>, Option<i64>, Option<i64>, Option<String>) = c.query_row(
        "SELECT d.src, a.mtime, a.meta_date, a.date_fix, d.user FROM asset a LEFT JOIN doc d ON d.asset_id=a.id WHERE a.id=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;
    let auto = c
        .query_row("SELECT dtype, doc_date, amount, currency, sender, vat, direction FROM doc WHERE asset_id=?", [id], |r| {
            Ok(AutoFacts {
                dtype: r.get(0)?,
                date: r.get(1)?,
                amount: r.get(2)?,
                currency: r.get(3)?,
                sender: r.get(4)?,
                vat: r.get::<_, Option<String>>(5)?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default(),
                direction: r.get(6)?,
            })
        })
        .optional()?
        .unwrap_or_default();
    let dues = {
        let mut s = c.prepare("SELECT kind, at, src, done FROM doc_due WHERE asset_id=? ORDER BY at IS NULL, at")?;
        let v = s.query_map([id], |r| Ok(Due { kind: r.get(0)?, at: r.get(1)?, src: r.get(2)?, done: r.get(3)? }))?.collect::<Result<_, _>>()?;
        v
    };
    let user = user.and_then(|u| serde_json::from_str(&u).ok()).unwrap_or_else(|| serde_json::json!({}));
    // created: Erstelldatum laut Datei nur bei PDF/Office (bei Bildern steht dort EXIF)
    let created = if it.kind == "doc" { meta } else { None };
    let n = (it.pages.unwrap_or(1).max(1) as usize).min(MAX_PAGES);
    let rots = (0..n).map(|p| display_rot(c, id, p)).collect::<Result<Vec<_>>>()?;
    let rot_user = user.get("rot").and_then(|r| r.as_object()).is_some_and(|o| !o.is_empty());
    Ok(Detail { item: it, text, src, created, mtime, files: library::files_of(c, id)?, auto, user, date_fixed: fix.is_some(), dues, rots, rot_user })
}

#[derive(Serialize, Default)]
pub struct Counts {
    pub docs: i64,
    pub text: i64,
    pub needs_ocr: i64,
    pub roots: i64,
    /// je Art (Schluessel, "" = ohne Art)
    pub types: Vec<(String, i64)>,
    /// offene Fristen, an die gerade erinnert wird
    pub due: i64,
}

pub fn counts(c: &Connection) -> Result<Counts> {
    let vis = "a.area='documents' AND a.hidden=0 AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id)";
    let q = |sql: String| -> Result<i64> { Ok(c.query_row(&sql, [], |r| r.get(0))?) };
    let types = {
        let mut s = c.prepare(&format!("SELECT COALESCE(x.dtype,''), COUNT(*) FROM ({}) x GROUP BY 1 ORDER BY 2 DESC", *ITEM_SQL))?;
        let v = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        v
    };
    Ok(Counts {
        docs: q(format!("SELECT COUNT(*) FROM asset a WHERE {vis}"))?,
        text: q(format!("SELECT COUNT(*) FROM asset a JOIN doc d ON d.asset_id=a.id WHERE {vis} AND d.chars>0"))?,
        needs_ocr: q(format!("SELECT COUNT(*) FROM asset a LEFT JOIN doc d ON d.asset_id=a.id WHERE {vis} AND COALESCE(d.needs_ocr, 1)=1"))?,
        roots: q("SELECT COUNT(*) FROM root WHERE area IN ('documents','mixed')".into())?,
        types,
        due: q(format!("SELECT COUNT(*) FROM ({}) x WHERE x.due IS NOT NULL", *ITEM_SQL))?,
    })
}

// ---------- Bilder ----------
fn asset_info(c: &Connection, id: i64) -> Result<(String, String, String)> {
    c.query_row("SELECT hash, COALESCE(ext,''), kind FROM asset WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?
        .ok_or_else(|| anyhow!("unbekanntes Dokument {id}"))
}

/// Vorschaubild eines Dokuments (PDF: erste Seite). Word/Tabellen haben keines (Fehler -> Symbol in der Oberflaeche).
pub fn ensure_thumb(c: &Connection, cache: &Cache, id: i64) -> Result<PathBuf> {
    let (hash, ext, _) = asset_info(c, id)?;
    let dst = cache.thumb_path(&hash);
    if dst.exists() {
        return Ok(dst);
    }
    let r = if ext == "pdf" {
        library::asset_path(c, id).and_then(|src| {
            let p = pdfium()?;
            let doc = p.load_pdf_from_file(&src, None).map_err(|e| anyhow!("{e}"))?;
            thumbs::thumb_from_image(&render(&doc, 0, 640)?, &dst)
        })
    } else {
        Err(anyhow!("kein Vorschaubild für .{ext}"))
    };
    c.execute("UPDATE asset SET thumb=? WHERE id=?", params![if r.is_ok() { 1 } else { -1 }, id])?;
    r.map(|_| dst)
}

/// Eine Seite gross, so wie sie angezeigt wird: richtig herum gedreht (display_rot), die Datei bleibt unveraendert.
/// PDF: Seite n ab 0, gerechnet und im Cache abgelegt; Bilder: wie in der Bildansicht (bzw. nur das Dokument).
pub fn page_image(db: &Db, cache: &Cache, id: i64, page: usize) -> Result<PathBuf> {
    let (raw, tag) = page_raw(db, cache, id, page)?;
    let c = db.conn()?;
    let deg = display_rot(&c, id, page)?;
    if deg == 0 {
        return Ok(raw);
    }
    let (hash, _, _) = asset_info(&c, id)?;
    let dst = cache.root.join("pages").join(&hash[..2]).join(format!("{hash}_{tag}_r{deg}.jpg"));
    if !dst.exists() {
        let img = image::open(&raw)?;
        let img = match deg {
            90 => img.rotate90(),
            180 => img.rotate180(),
            _ => img.rotate270(),
        };
        // erst unter anderem Namen, dann umbenennen (zwei Anfragen zugleich lesen nie eine halbe Datei)
        let tmp = dst.with_extension(format!("{}.tmp", std::process::id()));
        thumbs::save_jpeg(&img, &tmp, 88)?;
        std::fs::rename(&tmp, &dst)?;
    }
    Ok(dst)
}

/// Seite ungedreht (wie in der Datei) und ein Kuerzel fuer den Cache-Namen der gedrehten Fassung
fn page_raw(db: &Db, cache: &Cache, id: i64, page: usize) -> Result<(PathBuf, String)> {
    let c = db.conn()?;
    let (hash, ext, _) = asset_info(&c, id)?;
    if ext != "pdf" {
        // Foto eines Dokuments: auf Wunsch nur das Dokument (gerade gezogen, ohne Hintergrund)
        if scan_on(&c) {
            if let Some(p) = scan_image(&c, cache, id)? {
                return Ok((p, "s".into()));
            }
        }
        return Ok((library::ensure_view(db, cache, id)?, "v".into()));
    }
    let dst = cache.root.join("pages").join(&hash[..2]).join(format!("{hash}_{page}.jpg"));
    if !dst.exists() {
        let src = library::asset_path(&c, id)?;
        let p = pdfium()?;
        let doc = p.load_pdf_from_file(&src, None).map_err(|e| anyhow!("{e}"))?;
        let img = render(&doc, page, 1400)?;
        thumbs::save_jpeg(&img, &dst, 85)?;
    }
    Ok((dst, format!("p{page}")))
}

/// Seite ungedreht (wie in der Datei)
pub fn page_raw_path(db: &Db, cache: &Cache, id: i64, page: usize) -> Result<PathBuf> {
    Ok(page_raw(db, cache, id, page)?.0)
}

/// Seitenverhaeltnis Breite/Hoehe der ungedrehten Seite (fuer die Textebene der gedrehten Anzeige)
pub fn page_aspect(db: &Db, cache: &Cache, id: i64, page: usize) -> Result<f32> {
    let (raw, _) = page_raw(db, cache, id, page)?;
    let (w, h) = image::image_dimensions(&raw)?;
    Ok(if h > 0 { w as f32 / h as f32 } else { 1.0 })
}

/// 0/90/180/270 (alles andere -> 0)
fn norm_rot(d: i64) -> u32 {
    let d = d.rem_euclid(360) as u32;
    if d % 90 == 0 { d } else { 0 }
}

/// Wie eine Seite angezeigt wird (Grad im Uhrzeigersinn): von Hand gedreht (doc.user.rot je Seite) geht vor, sonst
/// die Lage, in der die Texterkennung die Seite lesen konnte (doc_page.rotated), sonst die, die der PC erkannt hat
/// (0.4: Abgleich „doc_rot“, z. B. am Handy ohne eigene Texterkennung dieser Seite). Die Datei bleibt unveraendert.
pub fn display_rot(c: &Connection, id: i64, page: usize) -> Result<u32> {
    let key = format!("$.rot.\"{page}\"");
    let pkey = format!("$.\"{page}\"");
    let (user, auto, synced): (Option<i64>, Option<i64>, Option<i64>) = c.query_row(
        "SELECT (SELECT CAST(json_extract(user, ?2) AS INTEGER) FROM doc WHERE asset_id=?1 AND json_valid(user)),
                (SELECT rotated FROM doc_page WHERE asset_id=?1 AND page=?3),
                (SELECT CAST(json_extract(ch.value, ?4) AS INTEGER) FROM change ch JOIN asset a ON a.hash=ch.key
                   WHERE a.id=?1 AND ch.kind='doc_rot' AND json_valid(ch.value))",
        params![id, key, page as i64, pkey],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    Ok(norm_rot(user.or(auto).or(synced).unwrap_or(0)))
}

/// Seite von Hand drehen (nur die Anzeige): deg = neue Lage; None = wieder automatisch
pub fn set_rot(c: &Connection, asset: i64, page: usize, deg: Option<u32>, device: &str) -> Result<()> {
    let user: Option<String> = c.query_row("SELECT user FROM doc WHERE asset_id=?", [asset], |r| r.get(0)).optional()?.ok_or_else(|| anyhow!("unbekanntes Dokument {asset}"))?;
    let mut v: serde_json::Value = user.and_then(|u| serde_json::from_str(&u).ok()).filter(|v: &serde_json::Value| v.is_object()).unwrap_or_else(|| serde_json::json!({}));
    let key = page.to_string();
    match deg {
        Some(d) => {
            if d % 90 != 0 || d >= 360 {
                return Err(anyhow!("ungültige Drehung {d}"));
            }
            if !v["rot"].is_object() {
                v["rot"] = serde_json::json!({});
            }
            v["rot"][key] = serde_json::json!(d);
        }
        None => {
            if let Some(o) = v.get_mut("rot").and_then(|r| r.as_object_mut()) {
                o.remove(&key);
                if o.is_empty() {
                    v.as_object_mut().unwrap().remove("rot");
                }
            }
        }
    }
    c.execute("UPDATE doc SET user=?2, device=?3, updated=?4 WHERE asset_id=?1", params![asset, v.to_string(), device, db::now_ms()])?;
    crate::changes::doc(c, asset)
}

/// Textebene zur gedrehten Anzeige: Seite (aspect = Breite/Hoehe ungedreht) um deg Grad im Uhrzeigersinn gedreht
pub fn rotate_layer(lines: Vec<LayerLine>, deg: u32, aspect: f32) -> Vec<LayerLine> {
    if deg == 0 || !(aspect > 0.0) {
        return lines;
    }
    lines
        .into_iter()
        .map(|l| {
            // 90°: (x, y) im Bild W×H -> (H - y, x) im Bild H×W; Laengen relativ zur Breite: × W/H
            let (cx, cy, k) = match deg {
                90 => (1.0 - l.cy, l.cx, aspect),
                180 => (1.0 - l.cx, 1.0 - l.cy, 1.0),
                _ => (l.cy, 1.0 - l.cx, aspect),
            };
            let mut a = (l.angle + deg as f32) % 360.0;
            if a > 180.0 {
                a -= 360.0;
            } else if a <= -180.0 {
                a += 360.0;
            }
            LayerLine { text: l.text, cx, cy, lw: l.lw * k, lh: l.lh * k, angle: a }
        })
        .collect()
}

// ---------- Textebene (0.3.0): Text im Bild markieren und kopieren ----------
/// Eine Zeile der Textebene, Lage im angezeigten Bild: cx, cy relativ zu Breite/Hoehe (0..1); lw (Laenge entlang der
/// Zeile) und lh (Hoehe) relativ zur Breite; angle in Grad (im Uhrzeigersinn am Bildschirm)
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct LayerLine {
    pub text: String,
    pub cx: f32,
    pub cy: f32,
    pub lw: f32,
    pub lh: f32,
    pub angle: f32,
}

/// Zeilen der Texterkennung (gelesen im um `rotated` Grad im Uhrzeigersinn gedrehten Bild w×h) zurueck ins
/// angezeigte Bild. Zeile: (Text, cx, cy, w, h, Winkel) wie in ocr::Line (w relativ zur Breite, h zur Hoehe).
pub fn layer_from_ocr(lines: &[(String, f32, f32, f32, f32, f32)], rotated: u32, w: u32, h: u32) -> Vec<LayerLine> {
    let (rw, rh) = (w as f32, h as f32);
    let (ow, oh) = if rotated == 90 || rotated == 270 { (rh, rw) } else { (rw, rh) };
    if ow <= 0.0 || oh <= 0.0 {
        return vec![];
    }
    lines
        .iter()
        .filter(|l| !l.0.trim().is_empty())
        .map(|(text, cx, cy, lw, lh, a)| {
            let (x1, y1, len, hh) = (cx * rw, cy * rh, lw * rw, lh * rh);
            // image::imageops::rotate90: (x,y) -> (H-1-y, x); rotate270: (x,y) -> (y, W-1-x)
            let (x, y, ang) = match rotated {
                90 => (y1, rw - x1, a - 90.0),
                180 => (rw - x1, rh - y1, a + 180.0),
                270 => (rh - y1, x1, a + 90.0),
                _ => (x1, y1, *a),
            };
            let mut ang = ang % 360.0;
            if ang > 180.0 {
                ang -= 360.0;
            } else if ang <= -180.0 {
                ang += 360.0;
            }
            LayerLine { text: text.clone(), cx: x / ow, cy: y / oh, lw: len / ow, lh: hh / ow, angle: ang }
        })
        .collect()
}

/// Gespeicherte Zeilen der Texterkennung einer Seite (doc_page)
pub fn stored_layer(c: &Connection, id: i64, page: usize) -> Result<Option<Vec<LayerLine>>> {
    let row: Option<(u32, u32, u32, String)> = c
        .query_row("SELECT width, height, rotated, lines FROM doc_page WHERE asset_id=? AND page=?", params![id, page as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .optional()?;
    let Some((w, h, rot, json)) = row else { return Ok(None) };
    use serde_json::Value;
    let v: Vec<Value> = serde_json::from_str(&json).unwrap_or_default();
    let f = |x: &Value, k: &str| x.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let lines: Vec<_> = v.iter().map(|x| (x.get("text").and_then(Value::as_str).unwrap_or_default().to_string(), f(x, "cx"), f(x, "cy"), f(x, "w"), f(x, "h"), f(x, "angle"))).collect();
    Ok(Some(layer_from_ocr(&lines, rot, w, h)))
}

/// Textebene aus einer erkannten Seite (ocr::Page), z. B. fuer das gerade gezogene Dokument eines Fotos
pub fn layer_from_page(p: &crate::ocr::Page) -> Vec<LayerLine> {
    let lines: Vec<_> = p.lines.iter().map(|l| (l.text.clone(), l.cx, l.cy, l.w, l.h, l.angle)).collect();
    layer_from_ocr(&lines, p.rotated, p.width, p.height)
}

/// PDF mit echtem Text: Zeilen aus PDFium (Textstuecke mit Lage). None = Seite ohne Text oder gedreht
pub fn pdf_layer(path: &Path, page: usize) -> Result<Option<Vec<LayerLine>>> {
    let p = pdfium()?;
    let doc = p.load_pdf_from_file(path, None).map_err(|e| anyhow!("{e}"))?;
    let pg = doc.pages().get(page as PdfPageIndex)?;
    if !matches!(pg.rotation(), Ok(PdfPageRenderRotation::None)) {
        return Ok(None);
    }
    let (pw, ph) = (pg.width().value, pg.height().value);
    if pw <= 0.0 || ph <= 0.0 {
        return Ok(None);
    }
    let text = pg.text()?;
    let mut out = vec![];
    for seg in text.segments().iter() {
        let t = seg.text();
        let t = t.trim_end_matches(['\r', '\n']);
        if t.trim().is_empty() {
            continue;
        }
        let b = seg.bounds();
        let push = |out: &mut Vec<LayerLine>, t: &str, l: f32, r: f32, top: f32, bot: f32| {
            out.push(LayerLine { text: t.to_string(), cx: (l + r) / 2.0 / pw, cy: 1.0 - (top + bot) / 2.0 / ph, lw: (r - l).abs() / pw, lh: (top - bot).abs() / pw, angle: 0.0 });
        };
        // Tabellen: grosse Luecken (Spalten) trennen das Stueck, sonst wird der Text ueber die Luecke gestreckt
        let lh = (b.top().value - b.bottom().value).abs().max(1.0);
        let mut parts: Vec<(String, f32, f32, f32, f32)> = vec![];
        let mut space = false;
        if let Ok(chars) = seg.chars() {
            for ch in chars.iter() {
                let Some(s) = ch.unicode_string() else { continue };
                if s.trim().is_empty() {
                    space = true;
                    continue;
                }
                let Ok(cb) = ch.loose_bounds() else { continue };
                let (l, r, top, bot) = (cb.left().value, cb.right().value, cb.top().value, cb.bottom().value);
                match parts.last_mut() {
                    Some(p) if l - p.2 < lh * 1.2 => {
                        if space {
                            p.0.push(' ');
                        }
                        p.0.push_str(&s);
                        p.2 = p.2.max(r);
                        p.3 = p.3.max(top);
                        p.4 = p.4.min(bot);
                    }
                    _ => parts.push((s, l, r, top, bot)),
                }
                space = false;
            }
        }
        if parts.len() > 1 {
            for (t, l, r, top, bot) in parts {
                push(&mut out, &t, l, r, top, bot);
            }
        } else {
            push(&mut out, t, b.left().value, b.right().value, b.top().value, b.bottom().value);
        }
    }
    let chars: usize = out.iter().map(|l| l.text.chars().filter(|c| c.is_alphanumeric()).count()).sum();
    Ok((chars >= SCAN_CHARS).then_some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn textebene_drehung() {
        // waagrechte Zeile oben links im um 90° gedrehten Bild (Bild war hochkant 100×200 -> gelesen 200×100)
        let l = vec![("Hallo".to_string(), 0.25, 0.1, 0.2, 0.05, 0.0)];
        let x = layer_from_ocr(&l, 0, 200, 100);
        assert_eq!((x[0].cx, x[0].cy, x[0].angle), (0.25, 0.1, 0.0));
        assert!((x[0].lh - 0.025).abs() < 1e-6);
        let x = layer_from_ocr(&l, 90, 200, 100);
        // gelesen (50,10) -> angezeigt (10, 200-50) im Bild 100×200
        assert!((x[0].cx - 0.1).abs() < 1e-6 && (x[0].cy - 0.75).abs() < 1e-6);
        assert_eq!(x[0].angle, -90.0);
        assert!((x[0].lw - 0.4).abs() < 1e-6);
        let x = layer_from_ocr(&l, 180, 200, 100);
        assert!((x[0].cx - 0.75).abs() < 1e-6 && (x[0].cy - 0.9).abs() < 1e-6 && x[0].angle == 180.0);
        let x = layer_from_ocr(&l, 270, 200, 100);
        assert!((x[0].cx - 0.9).abs() < 1e-6 && (x[0].cy - 0.25).abs() < 1e-6 && x[0].angle == 90.0);
    }

    #[test]
    fn textebene_anzeige_drehen() {
        // Zeile oben links waagrecht in einer hochkanten Seite 100×200 (aspect 0,5)
        let l = vec![LayerLine { text: "A".into(), cx: 0.25, cy: 0.1, lw: 0.4, lh: 0.05, angle: 0.0 }];
        assert_eq!(rotate_layer(l.clone(), 0, 0.5), l);
        // 90° im Uhrzeigersinn: (25, 20) -> (200-20, 25) im Bild 200×100
        let x = rotate_layer(l.clone(), 90, 0.5);
        assert!((x[0].cx - 0.9).abs() < 1e-6 && (x[0].cy - 0.25).abs() < 1e-6 && x[0].angle == 90.0, "{x:?}");
        assert!((x[0].lw - 0.2).abs() < 1e-6 && (x[0].lh - 0.025).abs() < 1e-6, "Längen relativ zur neuen Breite");
        let x = rotate_layer(l.clone(), 180, 0.5);
        assert!((x[0].cx - 0.75).abs() < 1e-6 && (x[0].cy - 0.9).abs() < 1e-6 && x[0].angle == 180.0 && x[0].lw == 0.4);
        let x = rotate_layer(l.clone(), 270, 0.5);
        assert!((x[0].cx - 0.1).abs() < 1e-6 && (x[0].cy - 0.75).abs() < 1e-6 && x[0].angle == -90.0);
        // hin und zurueck (90 + 270) = wieder wie vorher
        let back = rotate_layer(rotate_layer(l.clone(), 90, 0.5), 270, 2.0);
        assert!((back[0].cx - 0.25).abs() < 1e-6 && (back[0].cy - 0.1).abs() < 1e-6 && (back[0].lw - 0.4).abs() < 1e-6 && back[0].angle == 0.0);
        assert_eq!((norm_rot(-90), norm_rot(450), norm_rot(45)), (270, 90, 0));
    }

    #[test]
    fn queries_and_dates() {
        assert_eq!(fts_query("rechnung  müller").as_deref(), Some("\"rechnung\"* \"müller\"*"));
        assert_eq!(fts_query("\"Firma XY\" 2024").as_deref(), Some("\"Firma XY\" \"2024\"*"));
        assert_eq!(fts_query(" - "), None);
        assert_eq!(search_queries("schnitzel nr \"Firma XY\" 7"), (Some("\"schnitzel\" \"Firma XY\"".into()), Some("\"nr\"* \"7\"*".into())));
        assert_eq!(search_queries("ab"), (None, Some("\"ab\"*".into())));
        assert_eq!(pdf_date("D:20240312101500Z"), Some(1710238500000));
        assert_eq!(pdf_date("D:20240312111500+01'00'"), Some(1710238500000));
        assert!(pdf_date("D:2024").is_none());
        assert_eq!(iso_date("2024-03-12T10:15:00Z"), Some(1710238500000));
        assert_eq!(unescape("A &amp; B &#228;&#xFC;"), "A & B äü");
        let mut s = String::new();
        word_xml(r#"<w:p><w:r><w:t xml:space="preserve">Hallo </w:t></w:r><w:r><w:t>Welt</w:t><w:tab/><w:t>1 &amp; 2</w:t></w:r></w:p><w:p/><w:p><w:r><w:instrText>X</w:instrText><w:t>Ende</w:t></w:r></w:p>"#, &mut s);
        assert_eq!(s, "Hallo Welt\t1 & 2\n\nEnde\n");
        assert_eq!(tidy("a  \r\n\r\n\r\nb\n"), "a\n\nb");
        assert_eq!(tidy("Seite 1\n\n\n\u{c}\n\nSeite 2\n\u{c}\n"), "Seite 1\n\u{c}\nSeite 2");
        assert_eq!(tidy("\n\u{c}\nSeite 2"), "\u{c}\nSeite 2");
    }
}


/// Alle Angaben neu auswerten (z. B. nach Aenderung der eigenen Betriebsnamen); Korrekturen bleiben
pub fn facts_stale(c: &Connection) -> Result<()> {
    c.execute("DELETE FROM job WHERE step='facts'", [])?;
    Ok(())
}

/// Bild eines Dokuments wurde gedreht/zugeschnitten: Texterkennung und Logo-Kacheln neu (beim naechsten Einlesen)
pub fn image_changed(c: &Connection, asset: i64) -> Result<()> {
    let docs: bool = c.query_row("SELECT area='documents' AND kind='photo' FROM asset WHERE id=?", [asset], |r| r.get(0)).optional()?.unwrap_or(false);
    if !docs {
        return Ok(());
    }
    c.execute("UPDATE doc SET needs_ocr=1 WHERE asset_id=?", [asset])?;
    c.execute("DELETE FROM job WHERE asset_id=? AND step IN ('ocr','tiles')", [asset])?;
    c.execute("DELETE FROM doc_page WHERE asset_id=?", [asset])?;
    c.execute("DELETE FROM doc_tile WHERE asset_id=?", [asset])?;
    Ok(())
}

// ---------- Fotos von Dokumenten: nur das Dokument zeigen (scan.rs) ----------
/// Einstellung docScan (Standard an)
pub fn scan_on(c: &Connection) -> bool {
    db::setting_get(c, "docScan").ok().flatten().and_then(|v| v.as_bool()).unwrap_or(true)
}

/// Gerade gezogenes Dokument aus einem Foto im Dokumentbereich (im Cache). None = kein Dokument erkannt
/// (oder es fuellt das Foto ohnehin). Das Original bleibt unveraendert.
pub fn scan_image(c: &Connection, cache: &Cache, id: i64) -> Result<Option<PathBuf>> {
    let (hash, _, kind) = asset_info(c, id)?;
    let area: String = c.query_row("SELECT area FROM asset WHERE id=?", [id], |r| r.get(0))?;
    if kind != "photo" || area != "documents" {
        return Ok(None);
    }
    let dir = cache.root.join("scan").join(&hash[..2]);
    let (dst, none) = (dir.join(format!("{hash}.jpg")), dir.join(format!("{hash}.none")));
    if dst.exists() {
        return Ok(Some(dst));
    }
    if none.exists() {
        return Ok(None);
    }
    let img = thumbs::decode_display(&library::asset_path(c, id)?)?.to_rgb8();
    std::fs::create_dir_all(&dir)?;
    match crate::scan::detect(&img) {
        Some(q) => {
            let mut out = crate::scan::warp(&img, &q, 2400);
            crate::scan::enhance(&mut out);
            thumbs::save_jpeg(&DynamicImage::ImageRgb8(out), &dst, 90)?;
            Ok(Some(dst))
        }
        None => {
            std::fs::write(&none, b"")?;
            Ok(None)
        }
    }
}

/// Das gerade gezogene Dokument als Kopie neben das Original legen („Name (Dokument).jpg“); gibt den Pfad zurueck
pub fn scan_copy(c: &Connection, cache: &Cache, id: i64) -> Result<PathBuf> {
    let Some(src) = scan_image(c, cache, id)? else { return Err(anyhow!("In diesem Foto wurde kein Dokument erkannt")) };
    let orig = library::asset_path(c, id)?;
    let dir = orig.parent().ok_or_else(|| anyhow!("kein Ordner"))?;
    let word = if crate::db::lang_en(c) { "Document" } else { "Dokument" };
    let stem = orig.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| word.into());
    let mut dst = dir.join(format!("{stem} ({word}).jpg"));
    let mut n = 2;
    while dst.exists() {
        dst = dir.join(format!("{stem} ({word} {n}).jpg"));
        n += 1;
    }
    crate::fsops::copy_verified(&src, &dst)?;
    Ok(dst)
}

/// Einstellung geaendert: Kacheln der Dokument-Fotos neu (sie haengen am gezeigten Bild)
pub fn scan_changed(c: &Connection) -> Result<()> {
    c.execute("DELETE FROM job WHERE step='tiles' AND asset_id IN (SELECT id FROM asset WHERE area='documents' AND kind='photo')", [])?;
    Ok(())
}
