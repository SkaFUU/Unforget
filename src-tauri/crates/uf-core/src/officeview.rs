// 1.1 A5 „Office anzeigen“: Word (docx/docm, odt) als HTML, Tabellen (xlsx/xlsm, xls, ods) als Zellen – nur ansehen.
// Das HTML entsteht hier aus einer festen Liste von Tags (h1–h6, p, b, i, u, s, br, ul/ol/li, table/tr/td, img mit
// data:-Bild); jeder Text wird maskiert, Links werden nur Text. Die Oberfläche setzt es so ein, wie es kommt.
use anyhow::{anyhow, bail, Result};
use base64::Engine;
use regex::Regex;
use serde::Serialize;
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

/// Word-Dateien, die angezeigt werden
pub const WORD: &[&str] = &["docx", "docm", "odt"];
/// Tabellen, die angezeigt werden
pub const SHEET: &[&str] = &["xlsx", "xlsm", "xls", "ods"];
/// größere Dateien: Hinweis statt Anzeige
pub const MAX_FILE: u64 = 60 << 20;
/// so viel HTML (ohne Bilder), danach abgeschnitten
const MAX_HTML: usize = 8 << 20;
/// Bilder: je Bild und zusammen
const MAX_IMG: u64 = 8 << 20;
const MAX_IMG_ALL: u64 = 40 << 20;
/// Tabellen: so viele Zeilen/Spalten/Zellen je Blatt
pub const MAX_ROWS: usize = 20_000;
pub const MAX_COLS: usize = 300;
pub const MAX_CELLS: usize = 400_000;

pub fn is_office(ext: &str) -> bool {
    WORD.contains(&ext) || SHEET.contains(&ext)
}

#[derive(Serialize, Debug, Default)]
pub struct Doc {
    pub html: String,
    /// HTML gekürzt (sehr lange Datei)
    pub cut: bool,
    /// Bilder weggelassen (zu groß / Format geht nicht)
    pub skipped_img: usize,
}

#[derive(Serialize, Debug, Default)]
pub struct Sheet {
    /// alle sichtbaren Blätter
    pub names: Vec<String>,
    /// angezeigtes Blatt
    pub index: usize,
    /// erste Zeile/Spalte des Bereichs (0-basiert, für Zeilennummern und Spaltenbuchstaben)
    pub row0: u32,
    pub col0: u32,
    /// Zellen: ["s", Text] | ["n", Zahl] | ["d", ISO-Datum] | ["b", true] | ["e", Fehler] | null (leer)
    pub rows: Vec<Vec<serde_json::Value>>,
    /// so viele Zeilen/Spalten hat das Blatt wirklich
    pub total_rows: usize,
    pub total_cols: usize,
    pub cut: bool,
}

/// Beschädigte oder fremde Datei: eine verständliche Meldung statt der Rohmeldung der Bibliothek (1.1 A5-K1).
/// „Öffnen mit …“ ergänzt die Oberfläche selbst (nur wo es das gibt).
pub const BROKEN: &str = "Die Datei lässt sich hier nicht anzeigen – sie ist beschädigt oder hat ein anderes Format.";

fn broken<E: std::fmt::Display>(e: E) -> anyhow::Error {
    crate::log::line("officeview", &e.to_string());
    anyhow!(BROKEN)
}

fn too_big(path: &Path) -> Result<()> {
    let len = std::fs::metadata(path)?.len();
    if len > MAX_FILE {
        // „Öffnen mit …“ steht in der Zeile darunter (Oberfläche), hier nicht noch einmal (1.1 A5-K2)
        bail!("Die Datei ist zu groß zum Anzeigen ({} MB).", len >> 20);
    }
    Ok(())
}

// ---------- kleine XML-Hilfen (wie docs.rs: Regex-Tokenizer, reicht für Office-XML) ----------
enum Tok<'a> {
    Open { name: &'a str, attrs: &'a str, empty: bool },
    Close(&'a str),
    Text(&'a str),
}

fn tokens(xml: &str) -> impl Iterator<Item = Tok<'_>> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?s)<!\[CDATA\[(.*?)\]\]>|<!--.*?-->|<[?!][^>]*>|<(/?)([\w:.-]+)((?:[^>"']|"[^"]*"|'[^']*')*?)(/?)>|([^<]+)"#).unwrap());
    RE.captures_iter(xml).filter_map(|c| {
        if let Some(t) = c.get(1) {
            return Some(Tok::Text(t.as_str()));
        }
        if let Some(t) = c.get(6) {
            return Some(Tok::Text(t.as_str()));
        }
        let name = c.get(3)?.as_str();
        if !c[2].is_empty() {
            return Some(Tok::Close(name));
        }
        Some(Tok::Open { name, attrs: c.get(4).map(|a| a.as_str()).unwrap_or(""), empty: !c[5].is_empty() })
    })
}

fn attr<'a>(attrs: &'a str, key: &str) -> Option<String> {
    let i = attrs.find(&format!("{key}="))?;
    // davor muss ein Leerzeichen stehen (sonst passt w:val auch auf w:valx)
    if i > 0 && !attrs.as_bytes()[i - 1].is_ascii_whitespace() {
        return attrs[i + 1..].find(&format!(" {key}=")).and_then(|j| attr(&attrs[i + 1 + j..], key));
    }
    let rest = &attrs[i + key.len() + 1..];
    let q = rest.chars().next()?;
    if q != '"' && q != '\'' {
        return None;
    }
    let end = rest[1..].find(q)?;
    Some(unescape(&rest[1..1 + end]))
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&(#x[0-9a-fA-F]+|#[0-9]+|amp|lt|gt|quot|apos);").unwrap());
    RE.replace_all(s, |c: &regex::Captures| match &c[1] {
        "amp" => "&".into(),
        "lt" => "<".into(),
        "gt" => ">".into(),
        "quot" => "\"".into(),
        "apos" => "'".into(),
        e => {
            let n = if let Some(h) = e.strip_prefix("#x") { u32::from_str_radix(h, 16).ok() } else { e[1..].parse().ok() };
            n.and_then(char::from_u32).map(String::from).unwrap_or_default()
        }
    })
    .into_owned()
}

/// Text für HTML maskieren
fn esc(s: &str, out: &mut String) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' => {}
            c => out.push(c),
        }
    }
}

/// „an“ für w:b, w:i …: fehlt w:val oder ist es nicht 0/false/none
fn on(attrs: &str) -> bool {
    !matches!(attr(attrs, "w:val").as_deref(), Some("0" | "false" | "off" | "none"))
}

fn zip_open(path: &Path) -> Result<zip::ZipArchive<std::fs::File>> {
    zip::ZipArchive::new(std::fs::File::open(path)?).map_err(broken)
}

fn zip_text(z: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<String> {
    let mut f = z.by_name(name).ok()?;
    let mut s = String::new();
    f.by_ref().take(64 << 20).read_to_string(&mut s).ok()?;
    Some(s)
}

/// Bilder als data:-Adresse (nur Formate, die jeder Browser zeigt)
struct Images<'z> {
    z: &'z mut zip::ZipArchive<std::fs::File>,
    used: u64,
    skipped: usize,
    /// so viele Zeichen der Ausgabe sind Bilder (zählen nicht in die Text-Grenze MAX_HTML, 1.1 A5-K3)
    emitted: usize,
}

impl Images<'_> {
    fn data_url(&mut self, name: &str) -> Option<String> {
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        let mime = match ext.as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "bmp" => "image/bmp",
            "webp" => "image/webp",
            "svg" => "image/svg+xml",
            _ => {
                self.skipped += 1;
                return None;
            }
        };
        let Ok(mut f) = self.z.by_name(name) else {
            self.skipped += 1;
            return None;
        };
        let n = f.size();
        if n > MAX_IMG || self.used + n > MAX_IMG_ALL {
            self.skipped += 1;
            return None;
        }
        let mut b = Vec::with_capacity(n as usize);
        if f.by_ref().take(MAX_IMG).read_to_end(&mut b).is_err() {
            self.skipped += 1;
            return None;
        }
        self.used += b.len() as u64;
        let url = format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(&b));
        self.emitted += url.len();
        Some(url)
    }
}

fn img_tag(src: &str, w: Option<f64>, out: &mut String) {
    out.push_str("<img src=\"");
    out.push_str(src); // data:…;base64 – nur [A-Za-z0-9+/=;:,-]
    out.push('"');
    if let Some(w) = w.filter(|w| *w > 2.0 && *w < 5000.0) {
        out.push_str(&format!(" width=\"{}\"", w.round() as i64));
    }
    out.push_str(" alt=\"\">");
}

/// Textauszeichnung eines Laufs
#[derive(Clone, Copy, Default, PartialEq)]
struct Fmt {
    b: bool,
    i: bool,
    u: bool,
    s: bool,
}

fn open_fmt(f: Fmt, out: &mut String) {
    if f.b {
        out.push_str("<b>");
    }
    if f.i {
        out.push_str("<i>");
    }
    if f.u {
        out.push_str("<u>");
    }
    if f.s {
        out.push_str("<s>");
    }
}
fn close_fmt(f: Fmt, out: &mut String) {
    if f.s {
        out.push_str("</s>");
    }
    if f.u {
        out.push_str("</u>");
    }
    if f.i {
        out.push_str("</i>");
    }
    if f.b {
        out.push_str("</b>");
    }
}

/// Listen: offene Ebenen (true = nummeriert)
#[derive(Default)]
struct Lists(Vec<bool>);
impl Lists {
    fn to(&mut self, depth: usize, ordered: bool, out: &mut String) {
        while self.0.len() > depth {
            let o = self.0.pop().unwrap();
            out.push_str(if o { "</li></ol>" } else { "</li></ul>" });
        }
        if self.0.len() == depth && depth > 0 && self.0[depth - 1] != ordered {
            let o = self.0.pop().unwrap();
            out.push_str(if o { "</li></ol>" } else { "</li></ul>" });
        }
        if self.0.len() == depth && depth > 0 {
            out.push_str("</li>");
        }
        while self.0.len() < depth {
            self.0.push(ordered);
            out.push_str(if ordered { "<ol>" } else { "<ul>" });
        }
        if depth > 0 {
            out.push_str("<li>");
        }
    }
    fn close(&mut self, out: &mut String) {
        self.to(0, false, out);
    }
}

// ---------- Word (docx) ----------
pub fn word(path: &Path, ext: &str) -> Result<Doc> {
    too_big(path)?;
    match ext {
        "odt" => odt(path),
        _ => docx(path),
    }
}

/// Länge aus EMU (Word-Bilder) in CSS-Pixel
fn emu_px(s: &str) -> Option<f64> {
    s.parse::<f64>().ok().map(|v| v / 9525.0)
}

fn docx(path: &Path) -> Result<Doc> {
    let mut z = zip_open(path)?;
    let xml = zip_text(&mut z, "word/document.xml").ok_or_else(|| broken("keine Word-Datei"))?;
    // Verweise auf Bilder
    let mut rels: HashMap<String, String> = HashMap::new();
    if let Some(r) = zip_text(&mut z, "word/_rels/document.xml.rels") {
        for t in tokens(&r) {
            if let Tok::Open { name: "Relationship", attrs, .. } = t {
                if attr(attrs, "TargetMode").as_deref() == Some("External") {
                    continue;
                }
                if let (Some(id), Some(tg)) = (attr(attrs, "Id"), attr(attrs, "Target")) {
                    let tg = tg.trim_start_matches('/');
                    let full = if tg.starts_with("word/") { tg.to_string() } else { format!("word/{tg}") };
                    rels.insert(id, full);
                }
            }
        }
    }
    // Formatvorlagen: Überschrift-Ebene und Auszeichnung je Vorlage
    let mut heading: HashMap<String, usize> = HashMap::new();
    let mut sfmt: HashMap<String, Fmt> = HashMap::new();
    if let Some(s) = zip_text(&mut z, "word/styles.xml") {
        let (mut id, mut lvl, mut f, mut in_rpr) = (String::new(), None::<usize>, Fmt::default(), false);
        for t in tokens(&s) {
            match t {
                Tok::Open { name: "w:style", attrs, .. } => {
                    id = attr(attrs, "w:styleId").unwrap_or_default();
                    lvl = None;
                    f = Fmt::default();
                }
                Tok::Open { name: "w:name", attrs, .. } => {
                    let n = attr(attrs, "w:val").unwrap_or_default().to_lowercase();
                    if n == "title" {
                        lvl = Some(1);
                    } else if let Some(d) = n.strip_prefix("heading ").and_then(|d| d.trim().parse::<usize>().ok()) {
                        lvl = Some(d.clamp(1, 6));
                    }
                }
                Tok::Open { name: "w:outlineLvl", attrs, .. } => {
                    if let Some(d) = attr(attrs, "w:val").and_then(|v| v.parse::<usize>().ok()).filter(|d| *d < 9) {
                        lvl.get_or_insert((d + 1).min(6));
                    }
                }
                Tok::Open { name: "w:rPr", empty: false, .. } => in_rpr = true,
                Tok::Close("w:rPr") => in_rpr = false,
                Tok::Open { name: "w:b", attrs, .. } if in_rpr => f.b = on(attrs),
                Tok::Open { name: "w:i", attrs, .. } if in_rpr => f.i = on(attrs),
                Tok::Close("w:style") => {
                    if let Some(l) = lvl {
                        heading.insert(id.clone(), l);
                    }
                    if f != Fmt::default() {
                        sfmt.insert(id.clone(), f);
                    }
                }
                _ => {}
            }
        }
    }
    // Nummerierung: (numId, Ebene) -> nummeriert?
    let mut ordered: HashMap<(String, usize), bool> = HashMap::new();
    if let Some(n) = zip_text(&mut z, "word/numbering.xml") {
        let mut abs: HashMap<String, HashMap<usize, bool>> = HashMap::new();
        let (mut cur, mut lvl) = (String::new(), 0usize);
        let mut num_id = String::new();
        let mut num_map: HashMap<String, String> = HashMap::new();
        for t in tokens(&n) {
            match t {
                Tok::Open { name: "w:abstractNum", attrs, .. } => cur = attr(attrs, "w:abstractNumId").unwrap_or_default(),
                Tok::Open { name: "w:lvl", attrs, .. } => lvl = attr(attrs, "w:ilvl").and_then(|v| v.parse().ok()).unwrap_or(0),
                Tok::Open { name: "w:numFmt", attrs, .. } => {
                    let f = attr(attrs, "w:val").unwrap_or_default();
                    abs.entry(cur.clone()).or_default().insert(lvl, !(f == "bullet" || f == "none"));
                }
                Tok::Open { name: "w:num", attrs, .. } => num_id = attr(attrs, "w:numId").unwrap_or_default(),
                Tok::Open { name: "w:abstractNumId", attrs, .. } => {
                    num_map.insert(num_id.clone(), attr(attrs, "w:val").unwrap_or_default());
                }
                _ => {}
            }
        }
        for (nid, aid) in num_map {
            if let Some(m) = abs.get(&aid) {
                for (l, o) in m {
                    ordered.insert((nid.clone(), *l), *o);
                }
            }
        }
    }

    let mut imgs = Images { z: &mut z, used: 0, skipped: 0, emitted: 0 };
    let mut out = String::with_capacity(xml.len() / 3);
    let mut lists = Lists::default();
    let mut paras: Vec<Para> = vec![];
    let mut pending = String::new();
    let (mut in_rpr, mut in_ppr, mut in_t, mut in_numpr) = (false, false, false, false);
    let (mut rfmt, mut rstyle) = (Fmt::default(), String::new());
    let mut open = Fmt::default();
    let mut skip = 0usize; // mc:Fallback, w:del …: Inhalt überspringen
    let mut img_w: Option<f64> = None;
    let mut table_depth = 0usize;
    let mut cut = false;
    let mut num_tmp: (Option<String>, usize) = (None, 0);
    for t in tokens(&xml) {
        if out.len().saturating_sub(imgs.emitted) > MAX_HTML {
            cut = true;
            break;
        }
        // Überspringen: Ersatzinhalt (zweimal dasselbe Bild), Gelöschtes, Feldbefehle
        match &t {
            Tok::Open { name: "mc:Fallback" | "w:del" | "w:instrText" | "w:delText", empty: false, .. } => {
                skip += 1;
                continue;
            }
            Tok::Close("mc:Fallback" | "w:del" | "w:instrText" | "w:delText") => {
                skip = skip.saturating_sub(1);
                continue;
            }
            _ if skip > 0 => continue,
            _ => {}
        }
        match t {
            Tok::Open { name: "w:p", empty, .. } => {
                paras.push(Para { style: String::new(), num: None, align: None, outline: None, body: String::new() });
                open = Fmt::default();
                if empty {
                    let p = paras.pop().unwrap();
                    emit_para(p, !paras.is_empty(), &mut out, &mut pending, &mut lists, &heading, &ordered);
                }
            }
            Tok::Close("w:p") => {
                if let Some(p) = paras.pop() {
                    let mut p = p;
                    close_fmt(open, &mut p.body);
                    open = Fmt::default();
                    emit_para(p, !paras.is_empty(), &mut out, &mut pending, &mut lists, &heading, &ordered);
                }
            }
            Tok::Open { name: "w:pPr", empty: false, .. } => in_ppr = true,
            Tok::Close("w:pPr") => in_ppr = false,
            Tok::Open { name: "w:pStyle", attrs, .. } if in_ppr => {
                if let Some(p) = paras.last_mut() {
                    p.style = attr(attrs, "w:val").unwrap_or_default();
                }
            }
            Tok::Open { name: "w:numPr", empty: false, .. } if in_ppr => {
                in_numpr = true;
                num_tmp = (None, 0);
            }
            Tok::Open { name: "w:ilvl", attrs, .. } if in_numpr => num_tmp.1 = attr(attrs, "w:val").and_then(|v| v.parse().ok()).unwrap_or(0),
            Tok::Open { name: "w:numId", attrs, .. } if in_numpr => num_tmp.0 = attr(attrs, "w:val"),
            Tok::Close("w:numPr") if in_numpr => {
                in_numpr = false;
                if let (Some(p), Some(id)) = (paras.last_mut(), num_tmp.0.take()) {
                    // numId 0 = Nummerierung aus
                    if id != "0" {
                        p.num = Some((id, num_tmp.1.min(8)));
                    }
                }
            }
            Tok::Open { name: "w:jc", attrs, .. } if in_ppr => {
                if let Some(p) = paras.last_mut() {
                    p.align = match attr(attrs, "w:val").as_deref() {
                        Some("center") => Some("center".into()),
                        Some("right" | "end") => Some("right".into()),
                        Some("both" | "distribute") => Some("justify".into()),
                        _ => None,
                    };
                }
            }
            Tok::Open { name: "w:outlineLvl", attrs, .. } if in_ppr => {
                if let Some(p) = paras.last_mut() {
                    p.outline = attr(attrs, "w:val").and_then(|v| v.parse::<usize>().ok()).filter(|d| *d < 9).map(|d| (d + 1).min(6));
                }
            }
            Tok::Open { name: "w:r", empty: false, .. } => {
                rfmt = Fmt::default();
                rstyle.clear();
            }
            Tok::Open { name: "w:rPr", empty: false, .. } if !in_ppr => in_rpr = true,
            Tok::Close("w:rPr") if in_rpr => {
                in_rpr = false;
                if let Some(f) = sfmt.get(&rstyle) {
                    rfmt.b |= f.b;
                    rfmt.i |= f.i;
                }
            }
            Tok::Open { name: "w:rStyle", attrs, .. } if in_rpr => rstyle = attr(attrs, "w:val").unwrap_or_default(),
            Tok::Open { name: "w:b", attrs, .. } if in_rpr => rfmt.b = on(attrs),
            Tok::Open { name: "w:i", attrs, .. } if in_rpr => rfmt.i = on(attrs),
            Tok::Open { name: "w:u", attrs, .. } if in_rpr => rfmt.u = on(attrs),
            Tok::Open { name: "w:strike" | "w:dstrike", attrs, .. } if in_rpr => rfmt.s = on(attrs),
            Tok::Open { name: "w:t", empty: false, .. } => in_t = true,
            Tok::Close("w:t") => in_t = false,
            Tok::Text(s) if in_t => {
                let dst = dst(&mut paras, &mut out);
                if rfmt != open {
                    close_fmt(open, dst);
                    open_fmt(rfmt, dst);
                    open = rfmt;
                }
                esc(&unescape(s), dst);
            }
            Tok::Open { name: "w:tab", .. } if !in_ppr => {
                let dst = dst(&mut paras, &mut out);
                dst.push_str("<span class=\"tab\"></span>");
            }
            Tok::Open { name: "w:br" | "w:cr", .. } => {
                let dst = dst(&mut paras, &mut out);
                dst.push_str("<br>");
            }
            Tok::Open { name: "wp:extent", attrs, .. } => img_w = attr(attrs, "cx").and_then(|v| emu_px(&v)),
            Tok::Open { name: "a:blip", attrs, .. } => {
                if let Some(src) = attr(attrs, "r:embed").and_then(|id| rels.get(&id).cloned()).and_then(|n| imgs.data_url(&n)) {
                    let dst = dst(&mut paras, &mut out);
                    img_tag(&src, img_w.take(), dst);
                }
            }
            Tok::Open { name: "v:imagedata", attrs, .. } => {
                if let Some(src) = attr(attrs, "r:id").and_then(|id| rels.get(&id).cloned()).and_then(|n| imgs.data_url(&n)) {
                    let dst = dst(&mut paras, &mut out);
                    img_tag(&src, None, dst);
                }
            }
            Tok::Open { name: "w:tbl", empty: false, .. } => {
                let top = paras.is_empty();
                let dst = dst(&mut paras, &mut out);
                if top {
                    lists.close(dst);
                }
                table_depth += 1;
                dst.push_str("<table>");
            }
            Tok::Close("w:tbl") => {
                let dst = dst(&mut paras, &mut out);
                table_depth = table_depth.saturating_sub(1);
                dst.push_str("</table>");
            }
            Tok::Open { name: "w:tr", empty: false, .. } => dst(&mut paras, &mut out).push_str("<tr>"),
            Tok::Close("w:tr") => dst(&mut paras, &mut out).push_str("</tr>"),
            Tok::Open { name: "w:tc", empty: false, .. } => dst(&mut paras, &mut out).push_str("<td>"),
            Tok::Open { name: "w:gridSpan", attrs, .. } => {
                // gehört zur gerade geöffneten Zelle: <td> -> <td colspan>
                let dst = dst(&mut paras, &mut out);
                if let Some(n) = attr(attrs, "w:val").and_then(|v| v.parse::<u32>().ok()).filter(|n| *n > 1 && *n < 1000) {
                    if dst.ends_with("<td>") {
                        dst.truncate(dst.len() - 4);
                        dst.push_str(&format!("<td colspan=\"{n}\">"));
                    }
                }
            }
            Tok::Close("w:tc") => {
                let dst = dst(&mut paras, &mut out);
                lists.close(dst);
                dst.push_str("</td>");
            }
            _ => {}
        }
    }
    // offene Absätze (abgeschnitten) und Listen schließen
    while let Some(mut p) = paras.pop() {
        close_fmt(open, &mut p.body);
        open = Fmt::default();
        emit_para(p, !paras.is_empty(), &mut out, &mut pending, &mut lists, &heading, &ordered);
    }
    out.push_str(&pending);
    lists.close(&mut out);
    for _ in 0..table_depth {
        out.push_str("</table>");
    }
    let skipped_img = imgs.skipped;
    Ok(Doc { html: out, cut, skipped_img })
}

/// ein Word-Absatz, während er gelesen wird
struct Para {
    style: String,
    num: Option<(String, usize)>,
    align: Option<String>,
    outline: Option<usize>,
    body: String,
}

/// Ziel für Text: der offene Absatz, sonst das Ergebnis
fn dst<'a>(paras: &'a mut [Para], out: &'a mut String) -> &'a mut String {
    match paras.last_mut() {
        Some(p) => &mut p.body,
        None => out,
    }
}

/// Absatz ausgeben. nested = Absatz in einem Textfeld (in einem anderen Absatz): kommt hinter den äußeren, kein <p> in <p>
fn emit_para(p: Para, nested: bool, out: &mut String, pending: &mut String, lists: &mut Lists, heading: &HashMap<String, usize>, ordered: &HashMap<(String, usize), bool>) {
    let mut html = String::new();
    let lvl = heading.get(&p.style).copied().or(p.outline);
    let al = p.align.map(|a| format!(" style=\"text-align:{a}\"")).unwrap_or_default();
    let in_list = !nested && lvl.is_none() && p.num.is_some();
    if !nested {
        match &p.num {
            Some((id, l)) if in_list => {
                let o = ordered.get(&(id.clone(), *l)).copied().unwrap_or(false);
                lists.to(l + 1, o, out);
            }
            _ => lists.close(out),
        }
    }
    match lvl {
        Some(l) if !p.body.is_empty() => html.push_str(&format!("<h{l}{al}>{}</h{l}>", p.body)),
        _ if in_list => html.push_str(&p.body),
        _ if p.body.is_empty() => html.push_str("<p class=\"e\"></p>"),
        _ => html.push_str(&format!("<p{al}>{}</p>", p.body)),
    }
    if nested {
        pending.push_str(&html);
    } else {
        out.push_str(&html);
        out.push_str(&std::mem::take(pending));
    }
}

// ---------- Word (odt) ----------
/// Länge wie „6.5cm“, „2in“, „120pt“ in CSS-Pixel
fn len_px(s: &str) -> Option<f64> {
    let s = s.trim();
    let (n, u) = s.split_at(s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len()));
    let v: f64 = n.parse().ok()?;
    Some(match u {
        "cm" => v * 37.795,
        "mm" => v * 3.7795,
        "in" => v * 96.0,
        "pt" => v * 96.0 / 72.0,
        "pc" => v * 16.0,
        "px" | "" => v,
        _ => return None,
    })
}

fn odt(path: &Path) -> Result<Doc> {
    let mut z = zip_open(path)?;
    let xml = zip_text(&mut z, "content.xml").ok_or_else(|| broken("keine ODT-Datei"))?;
    let styles = zip_text(&mut z, "styles.xml").unwrap_or_default();
    // Stile: Auszeichnung, Ausrichtung, Überschrift-Ebene, nummerierte Listen
    let mut tf: HashMap<String, Fmt> = HashMap::new();
    let mut pal: HashMap<String, String> = HashMap::new();
    let mut parent: HashMap<String, String> = HashMap::new();
    let mut plvl: HashMap<String, usize> = HashMap::new();
    let mut list_ord: HashMap<String, Vec<bool>> = HashMap::new();
    for src in [&styles, &xml] {
        let (mut name, mut lname) = (String::new(), String::new());
        for t in tokens(src) {
            match t {
                Tok::Open { name: "style:style", attrs, .. } => {
                    name = attr(attrs, "style:name").unwrap_or_default();
                    if let Some(p) = attr(attrs, "style:parent-style-name") {
                        parent.insert(name.clone(), p);
                    }
                    if let Some(l) = attr(attrs, "style:default-outline-level").and_then(|v| v.parse::<usize>().ok()) {
                        plvl.insert(name.clone(), l.clamp(1, 6));
                    }
                }
                Tok::Open { name: "style:text-properties", attrs, .. } if !name.is_empty() => {
                    let f = tf.entry(name.clone()).or_default();
                    if attr(attrs, "fo:font-weight").is_some_and(|w| w == "bold" || w.parse::<u32>().is_ok_and(|n| n >= 600)) {
                        f.b = true;
                    }
                    if attr(attrs, "fo:font-style").is_some_and(|s| s == "italic" || s == "oblique") {
                        f.i = true;
                    }
                    if attr(attrs, "style:text-underline-style").is_some_and(|s| s != "none") {
                        f.u = true;
                    }
                    if attr(attrs, "style:text-line-through-style").is_some_and(|s| s != "none") {
                        f.s = true;
                    }
                }
                Tok::Open { name: "style:paragraph-properties", attrs, .. } if !name.is_empty() => {
                    if let Some(a) = attr(attrs, "fo:text-align") {
                        let a = match a.as_str() {
                            "center" => "center",
                            "end" | "right" => "right",
                            "justify" => "justify",
                            _ => "",
                        };
                        if !a.is_empty() {
                            pal.insert(name.clone(), a.into());
                        }
                    }
                }
                Tok::Close("style:style") => name.clear(),
                Tok::Open { name: "text:list-style", attrs, .. } => lname = attr(attrs, "style:name").unwrap_or_default(),
                Tok::Open { name: n @ ("text:list-level-style-number" | "text:list-level-style-bullet" | "text:list-level-style-image"), attrs, .. } => {
                    let l = attr(attrs, "text:level").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).clamp(1, 10);
                    let v = list_ord.entry(lname.clone()).or_default();
                    if v.len() < l {
                        v.resize(l, false);
                    }
                    v[l - 1] = n == "text:list-level-style-number";
                }
                _ => {}
            }
        }
    }
    // Stil samt Eltern auflösen
    let fmt_of = |n: &str| {
        let mut f = Fmt::default();
        let mut cur = Some(n.to_string());
        for _ in 0..8 {
            let Some(c) = cur else { break };
            if let Some(x) = tf.get(&c) {
                f.b |= x.b;
                f.i |= x.i;
                f.u |= x.u;
                f.s |= x.s;
            }
            cur = parent.get(&c).cloned();
        }
        f
    };
    let up = |n: &str, m: &HashMap<String, String>| {
        let mut cur = Some(n.to_string());
        for _ in 0..8 {
            let Some(c) = cur else { break };
            if let Some(x) = m.get(&c) {
                return Some(x.clone());
            }
            cur = parent.get(&c).cloned();
        }
        None
    };

    let lvl_of = |n: &str| {
        let mut cur = Some(n.to_string());
        for _ in 0..8 {
            let Some(c) = cur else { break };
            if let Some(l) = plvl.get(&c) {
                return Some(*l);
            }
            cur = parent.get(&c).cloned();
        }
        None
    };
    let body = xml.find("<office:body").map(|i| &xml[i..]).unwrap_or(&xml);
    let mut imgs = Images { z: &mut z, used: 0, skipped: 0, emitted: 0 };
    let mut out = String::with_capacity(body.len() / 3);
    let mut skip = 0usize;
    let mut fstack: Vec<Fmt> = vec![];
    let mut block: Vec<&'static str> = vec![]; // offene p/h (für Textfelder: kein <p> im <p>)
    let mut lstack: Vec<(String, bool)> = vec![]; // Listenstil, nummeriert
    let mut frame_w: Option<f64> = None;
    let mut spans: Vec<Fmt> = vec![]; // was je text:span geöffnet wurde
    let mut cut = false;
    for t in tokens(body) {
        if out.len().saturating_sub(imgs.emitted) > MAX_HTML {
            cut = true;
            break;
        }
        match &t {
            Tok::Open { name: "office:annotation" | "text:note" | "text:tracked-changes" | "office:forms" | "text:sequence-decls", empty: false, .. } => {
                skip += 1;
                continue;
            }
            Tok::Close("office:annotation" | "text:note" | "text:tracked-changes" | "office:forms" | "text:sequence-decls") => {
                skip = skip.saturating_sub(1);
                continue;
            }
            _ if skip > 0 => continue,
            _ => {}
        }
        match t {
            Tok::Open { name: n @ ("text:p" | "text:h"), attrs, empty } => {
                let st = attr(attrs, "text:style-name").unwrap_or_default();
                let lvl = if n == "text:h" {
                    Some(attr(attrs, "text:outline-level").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).clamp(1, 6))
                } else {
                    lvl_of(&st)
                };
                let al = up(&st, &pal).map(|a| format!(" style=\"text-align:{a}\"")).unwrap_or_default();
                let f = fmt_of(&st);
                if !block.is_empty() {
                    // Absatz im Textfeld
                    out.push_str("<br>");
                    if !empty {
                        block.push("");
                        fstack.push(f);
                        open_fmt(f, &mut out);
                    }
                    continue;
                }
                let tag: &'static str = match lvl {
                    Some(1) => "h1",
                    Some(2) => "h2",
                    Some(3) => "h3",
                    Some(4) => "h4",
                    Some(5) => "h5",
                    Some(_) => "h6",
                    None => "p",
                };
                if empty {
                    out.push_str("<p class=\"e\"></p>");
                    continue;
                }
                out.push_str(&format!("<{tag}{al}>"));
                block.push(tag);
                fstack.push(f);
                open_fmt(f, &mut out);
            }
            Tok::Close("text:p" | "text:h") => {
                if let Some(tag) = block.pop() {
                    if let Some(f) = fstack.pop() {
                        close_fmt(f, &mut out);
                    }
                    if !tag.is_empty() {
                        out.push_str(&format!("</{tag}>"));
                    }
                }
            }
            Tok::Open { name: "text:span", attrs, empty: false } => {
                let f = fmt_of(&attr(attrs, "text:style-name").unwrap_or_default());
                let base = fstack.last().copied().unwrap_or_default();
                let add = Fmt { b: f.b && !base.b, i: f.i && !base.i, u: f.u && !base.u, s: f.s && !base.s };
                open_fmt(add, &mut out);
                fstack.push(Fmt { b: base.b || f.b, i: base.i || f.i, u: base.u || f.u, s: base.s || f.s });
                block.push("span");
                spans.push(add);
            }
            Tok::Close("text:span") => {
                if block.last() == Some(&"span") {
                    block.pop();
                    fstack.pop();
                    if let Some(add) = spans.pop() {
                        close_fmt(add, &mut out);
                    }
                }
            }
            Tok::Text(s) if !block.is_empty() => esc(&unescape(s), &mut out),
            Tok::Open { name: "text:s", attrs, .. } => {
                // ein Leerzeichen bleibt ein normales (Zeilenumbruch möglich), weitere fest
                let n = attr(attrs, "text:c").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).clamp(1, 100);
                out.push(' ');
                out.push_str(&"\u{a0}".repeat(n - 1));
            }
            Tok::Open { name: "text:tab", .. } => out.push_str("<span class=\"tab\"></span>"),
            Tok::Open { name: "text:line-break", .. } => out.push_str("<br>"),
            Tok::Open { name: "text:list", attrs, empty: false } => {
                let st = attr(attrs, "text:style-name").or_else(|| lstack.last().map(|l| l.0.clone())).unwrap_or_default();
                let depth = lstack.len();
                let o = list_ord.get(&st).and_then(|v| v.get(depth).copied()).unwrap_or(false);
                // Liste in einem offenen Absatz (kommt vor): Absatz erst schließen geht nicht – einfach einfügen
                out.push_str(if o { "<ol>" } else { "<ul>" });
                lstack.push((st, o));
            }
            Tok::Close("text:list") => {
                if let Some((_, o)) = lstack.pop() {
                    out.push_str(if o { "</ol>" } else { "</ul>" });
                }
            }
            Tok::Open { name: "text:list-item" | "text:list-header", empty: false, .. } => out.push_str("<li>"),
            Tok::Close("text:list-item" | "text:list-header") => out.push_str("</li>"),
            Tok::Open { name: "table:table", empty: false, .. } => out.push_str("<table>"),
            Tok::Close("table:table") => out.push_str("</table>"),
            Tok::Open { name: "table:table-row", empty: false, .. } => out.push_str("<tr>"),
            Tok::Close("table:table-row") => out.push_str("</tr>"),
            Tok::Open { name: "table:table-cell", attrs, empty } => {
                let span = attr(attrs, "table:number-columns-spanned").and_then(|v| v.parse::<u32>().ok()).filter(|n| *n > 1 && *n < 1000);
                match span {
                    Some(n) => out.push_str(&format!("<td colspan=\"{n}\">")),
                    None => out.push_str("<td>"),
                }
                if empty {
                    out.push_str("</td>");
                }
            }
            Tok::Close("table:table-cell") => out.push_str("</td>"),
            Tok::Open { name: "draw:frame", attrs, .. } => frame_w = attr(attrs, "svg:width").and_then(|w| len_px(&w)),
            Tok::Open { name: "draw:image", attrs, .. } => {
                let href = attr(attrs, "xlink:href").unwrap_or_default();
                // nur Bilder in der Datei (keine Links nach außen)
                if !href.contains(':') && !href.starts_with('/') {
                    if let Some(src) = imgs.data_url(href.trim_start_matches("./")) {
                        img_tag(&src, frame_w.take(), &mut out);
                    }
                }
            }
            _ => {}
        }
    }
    // abgeschnitten: offene Tags bleiben – der Browser schließt sie
    let skipped_img = imgs.skipped;
    Ok(Doc { html: out, cut, skipped_img })
}


// ---------- Tabellen ----------
pub fn sheet(path: &Path, want: usize) -> Result<Sheet> {
    use calamine::{open_workbook_auto, Data, Reader, SheetType, SheetVisible};
    use serde_json::{json, Value};
    too_big(path)?;
    let mut wb = open_workbook_auto(path).map_err(broken)?;
    let names: Vec<String> = wb
        .sheets_metadata()
        .iter()
        .filter(|s| s.visible == SheetVisible::Visible && s.typ == SheetType::WorkSheet)
        .map(|s| s.name.clone())
        .collect();
    if names.is_empty() {
        bail!("Die Tabelle hat keine Blätter.");
    }
    let index = want.min(names.len() - 1);
    let r = wb.worksheet_range(&names[index]).map_err(broken)?;
    let (row0, col0) = r.start().unwrap_or((0, 0));
    let cell = |c: &Data| -> Value {
        match c {
            Data::Empty => Value::Null,
            Data::String(s) => {
                if s.is_empty() {
                    Value::Null
                } else {
                    json!(["s", s])
                }
            }
            Data::Float(f) => {
                if f.is_finite() {
                    json!(["n", f])
                } else {
                    json!(["s", f.to_string()])
                }
            }
            Data::Int(i) => json!(["n", i]),
            Data::Bool(b) => json!(["b", b]),
            Data::DateTime(d) if d.is_duration() => json!(["n", d.as_f64()]),
            Data::DateTime(d) => {
                let (y, mo, da, h, mi, s, _) = d.to_ymd_hms_milli();
                if d.as_f64() < 1.0 {
                    // nur Uhrzeit (Datum 1899-12-30/31)
                    json!(["t", format!("{h:02}:{mi:02}:{s:02}")])
                } else {
                    json!(["d", format!("{y:04}-{mo:02}-{da:02}T{h:02}:{mi:02}:{s:02}")])
                }
            }
            Data::DateTimeIso(s) => json!(["d", s]),
            // ods: Uhrzeit als Dauer „PT12H30M0S“
            Data::DurationIso(s) => iso_time(s).map(|t| json!(["t", t])).unwrap_or_else(|| json!(["s", s])),
            Data::Error(e) => json!(["e", format!("{e}")]),
        }
    };
    // leere Zeilen/Spalten am Ende weg
    let mut total_rows = 0usize;
    let mut total_cols = 0usize;
    for (i, row) in r.rows().enumerate() {
        if let Some(c) = row.iter().rposition(|c| !matches!(c, Data::Empty) && !matches!(c, Data::String(s) if s.is_empty())) {
            total_rows = i + 1;
            total_cols = total_cols.max(c + 1);
        }
    }
    let cols = total_cols.min(MAX_COLS);
    let max_rows = MAX_ROWS.min(MAX_CELLS / cols.max(1));
    let mut rows = Vec::with_capacity(total_rows.min(max_rows));
    for row in r.rows().take(total_rows.min(max_rows)) {
        let mut v: Vec<Value> = row.iter().take(cols).map(cell).collect();
        while v.last().is_some_and(Value::is_null) {
            v.pop();
        }
        rows.push(v);
    }
    let cut = total_rows > rows.len() || total_cols > cols;
    Ok(Sheet { names, index, row0, col0, rows, total_rows, total_cols, cut })
}

/// „PT12H30M5S“ (auch mit Bruchteil) -> „12:30:05“
fn iso_time(s: &str) -> Option<String> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^PT(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)(?:[.,]\d+)?S)?$").unwrap());
    let c = RE.captures(s)?;
    let n = |i| c.get(i).and_then(|m| m.as_str().parse::<u64>().ok()).unwrap_or(0);
    Some(format!("{:02}:{:02}:{:02}", n(1), n(2), n(3)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx(n: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/docs").join(n)
    }

    #[test]
    fn attr_reads_exact_key() {
        assert_eq!(attr(r#" w:valx="1" w:val="2""#, "w:val").as_deref(), Some("2"));
        assert_eq!(attr(r#" w:val="a&amp;b""#, "w:val").as_deref(), Some("a&b"));
        assert_eq!(attr(r#" x="1""#, "w:val"), None);
    }

    #[test]
    fn lists_nest_and_close() {
        let mut l = Lists::default();
        let mut s = String::new();
        l.to(1, false, &mut s);
        s.push('a');
        l.to(2, true, &mut s);
        s.push('b');
        l.to(1, false, &mut s);
        s.push('c');
        l.close(&mut s);
        assert_eq!(s, "<ul><li>a<ol><li>b</li></ol></li><li>c</li></ul>");
    }

    #[test]
    fn docx_fixture_renders() {
        let d = word(&fx("garantie.docx"), "docx").unwrap();
        assert!(!d.html.is_empty());
        assert!(!d.html.contains("<script"));
        assert!(d.html.contains("<p") || d.html.contains("<h"), "{}", &d.html[..d.html.len().min(400)]);
    }

    #[test]
    fn odt_fixture_renders() {
        let d = word(&fx("vertrag.odt"), "odt").unwrap();
        assert!(d.html.contains("<p") || d.html.contains("<h"), "{}", d.html);
    }

    #[test]
    fn xlsx_fixture_renders() {
        let s = sheet(&fx("haushaltsbuch.xlsx"), 0).unwrap();
        assert!(!s.names.is_empty());
        assert!(!s.rows.is_empty());
    }
}
