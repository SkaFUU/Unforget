// A4 Schlusstest: Testdaten erzeugen – nur künstliche Bilder/Dokumente, keine echten Fotos, reproduzierbar per Seed.
//   cargo run --release -p uf-core --example testdaten -- [--seed 1] [--out <ordner>] [--only gross|handy] [--klein]
//        [--photos 50000] [--videos 2000] [--docs 5000] [--phone-photos 5000] [--phone-videos 200]
// Standard-Ziel: %LOCALAPPDATA%\uf-testdaten (nicht %TEMP% – Speicheroptimierung). Geschrieben wird nur in die eigenen
// Unterordner „gross“ (Bibliothek für PC/Server) und „handy“ (Satz für das Testhandy, tools/testdaten-handy.ps1);
// ein vorhandener Unterordner wird nur ersetzt, wenn er von diesem Werkzeug stammt (Datei .uf-testdaten).
// Gleicher Seed + gleiche Zahlen = byte-gleiche Dateien und gleiche Änderungszeiten (manifest.json mit Prüfsummen-Liste).
//
// Inhalt „gross“: Fotos (JPEG mit EXIF: Datum, Zeitzone, Kamera, bei ~60 % GPS in Orts-Clustern) in Kamera-, Urlaubs-,
// Handy-Sicherungs-, WhatsApp-, Familien- und Scan-Ordnern (2005–2026, Scans 1960–1999 ohne EXIF), große Bilder,
// Videos (aus den Format-Fixtures, je Datei eigene „free“-Box + Aufnahmezeit), PDFs (Rechnung, Vertrag, … mit Betrag,
// Datum, Frist), alle Format-Fixtures, Duplikate (Download, „(1)“, _Duplikate, Schnell-Hash-Falle: gleich groß, gleicher
// Anfang/Ende, andere Mitte), kaputte Dateien, Umlaute/Emoji/lange Namen, falsche Kamera-Uhr.
// Inhalt „handy“: DCIM/Camera (Fotos + Videos der letzten zwei Jahre), Pictures/Screenshots, WhatsApp-Bilder/-Videos,
// Download.
use rayon::prelude::*;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uf_core::image::{codecs::jpeg::JpegEncoder, codecs::png::PngEncoder, ExtendedColorType, ImageEncoder, Rgb, RgbImage};

const MARK: &str = ".uf-testdaten";
/// feste Zeitzone der Testdaten (Wien, Winterzeit) – EXIF-Zeit ist lokal, Änderungszeit UTC
const TZ: i64 = 3600;

// ---------------------------------------------------------------- Zufall (SplitMix64, unabhängig von Bibliotheken)
#[derive(Clone)]
struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn range(&mut self, a: i64, b: i64) -> i64 {
        a + self.below((b - a + 1) as u64) as i64
    }
    fn f(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn chance(&mut self, p: f64) -> bool {
        self.f() < p
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len() as u64) as usize]
    }
}

// ---------------------------------------------------------------- Datum
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}
fn civil(t: i64) -> (i64, i64, i64, i64, i64, i64) {
    let days = t.div_euclid(86400);
    let s = t.rem_euclid(86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m, d, s / 3600, s / 60 % 60, s % 60)
}
/// lokale Zeit (Sekunden seit 1970 „als wäre lokal UTC“) zufällig im Jahr, tagsüber
fn local_in_year(r: &mut Rng, y: i64) -> i64 {
    let d0 = days_from_civil(y, 1, 1);
    let d1 = days_from_civil(y + 1, 1, 1).min(days_from_civil(2026, 11, 30));
    (d0 + r.range(0, (d1 - d0 - 1).max(0))) * 86400 + r.range(7 * 3600, 21 * 3600)
}
fn ymd(t: i64) -> String {
    let (y, m, d, ..) = civil(t);
    format!("{y:04}{m:02}{d:02}")
}
fn hms(t: i64) -> String {
    let (.., h, mi, s) = civil(t);
    format!("{h:02}{mi:02}{s:02}")
}

// ---------------------------------------------------------------- EXIF (TIFF, little endian)
struct Exif {
    make: &'static str,
    model: &'static str,
    /// lokale Aufnahmezeit
    taken: i64,
    gps: Option<(f64, f64)>,
}
type Entry = (u16, u16, u32, Vec<u8>);
fn ascii(tag: u16, s: &str) -> Entry {
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    (tag, 2, b.len() as u32, b)
}
fn long(tag: u16, v: u32) -> Entry {
    (tag, 4, 1, v.to_le_bytes().to_vec())
}
fn short(tag: u16, v: u16) -> Entry {
    let mut b = v.to_le_bytes().to_vec();
    b.extend([0, 0]);
    (tag, 3, 1, b)
}
fn dms(tag: u16, v: f64) -> Entry {
    let v = v.abs();
    let d = v.floor();
    let m = ((v - d) * 60.0).floor();
    let s = ((v - d) * 3600.0 - m * 60.0) * 100.0;
    let mut b = vec![];
    for (n, den) in [(d as u32, 1u32), (m as u32, 1), (s.round() as u32, 100)] {
        b.extend(n.to_le_bytes());
        b.extend(den.to_le_bytes());
    }
    (tag, 5, 3, b)
}
/// IFD an Position `base` (vom TIFF-Anfang): Einträge, nächster IFD = 0, danach Daten > 4 Byte
fn ifd(entries: &[Entry], base: u32) -> Vec<u8> {
    let mut head = (entries.len() as u16).to_le_bytes().to_vec();
    let mut data = vec![];
    let data_at = base + 2 + 12 * entries.len() as u32 + 4;
    for (tag, typ, count, val) in entries {
        head.extend(tag.to_le_bytes());
        head.extend(typ.to_le_bytes());
        head.extend(count.to_le_bytes());
        if val.len() <= 4 {
            let mut v = val.clone();
            v.resize(4, 0);
            head.extend(v);
        } else {
            head.extend((data_at + data.len() as u32).to_le_bytes());
            data.extend(val);
            if data.len() % 2 == 1 {
                data.push(0);
            }
        }
    }
    head.extend(0u32.to_le_bytes());
    head.extend(data);
    head
}
fn exif_app1(e: &Exif) -> Vec<u8> {
    let (y, m, d, h, mi, s) = civil(e.taken);
    let ifd0 = |exif_at: u32, gps_at: u32| {
        let mut v = vec![ascii(0x010F, e.make), ascii(0x0110, e.model), short(0x0112, 1), long(0x8769, exif_at)];
        if e.gps.is_some() {
            v.push(long(0x8825, gps_at));
        }
        v
    };
    let len0 = ifd(&ifd0(0, 0), 8).len() as u32;
    let exif_at = 8 + len0;
    let exif_entries = vec![ascii(0x9003, &format!("{y:04}:{m:02}:{d:02} {h:02}:{mi:02}:{s:02}")), ascii(0x9011, "+01:00")];
    let exif_len = ifd(&exif_entries, exif_at).len() as u32;
    let gps_at = exif_at + exif_len;
    let mut tiff = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
    tiff.extend(ifd(&ifd0(exif_at, gps_at), 8));
    tiff.extend(ifd(&exif_entries, exif_at));
    if let Some((lat, lon)) = e.gps {
        let g = vec![
            (0x0000, 1, 4, vec![2, 2, 0, 0]),
            ascii(0x0001, if lat >= 0.0 { "N" } else { "S" }),
            dms(0x0002, lat),
            ascii(0x0003, if lon >= 0.0 { "E" } else { "W" }),
            dms(0x0004, lon),
        ];
        tiff.extend(ifd(&g, gps_at));
    }
    let mut app = vec![0xFF, 0xE1];
    app.extend(((2 + 6 + tiff.len()) as u16).to_be_bytes());
    app.extend(b"Exif\0\0");
    app.extend(tiff);
    app
}

// ---------------------------------------------------------------- Bilder
fn picture(seed: u64, w: u32, h: u32, noise: u8) -> RgbImage {
    let mut r = Rng::new(seed);
    let c0 = [r.below(256) as f32, r.below(256) as f32, r.below(256) as f32];
    let c1 = [r.below(256) as f32, r.below(256) as f32, r.below(256) as f32];
    let (dx, dy) = (r.f() as f32 - 0.5, r.f() as f32 - 0.5);
    let shapes: Vec<(f32, f32, f32, [u8; 3], bool)> = (0..r.range(3, 9))
        .map(|_| (r.f() as f32 * w as f32, r.f() as f32 * h as f32, (0.05 + r.f() as f32 * 0.25) * w.min(h) as f32,
            [r.below(256) as u8, r.below(256) as u8, r.below(256) as u8], r.chance(0.5)))
        .collect();
    let mut img = RgbImage::from_fn(w, h, |x, y| {
        let t = ((x as f32 / w as f32 - 0.5) * dx + (y as f32 / h as f32 - 0.5) * dy + 0.5).clamp(0.0, 1.0);
        Rgb([(c0[0] + (c1[0] - c0[0]) * t) as u8, (c0[1] + (c1[1] - c0[1]) * t) as u8, (c0[2] + (c1[2] - c0[2]) * t) as u8])
    });
    for (cx, cy, rad, col, round) in shapes {
        let (x0, x1) = ((cx - rad).max(0.0) as u32, ((cx + rad) as u32).min(w));
        let (y0, y1) = ((cy - rad).max(0.0) as u32, ((cy + rad) as u32).min(h));
        for y in y0..y1 {
            for x in x0..x1 {
                let (fx, fy) = (x as f32 - cx, y as f32 - cy);
                if !round || fx * fx + fy * fy <= rad * rad {
                    img.put_pixel(x, y, Rgb(col));
                }
            }
        }
    }
    if noise > 0 {
        let mut n = Rng::new(seed ^ 0xABCD);
        for p in img.pixels_mut() {
            let v = n.next();
            for (i, c) in p.0.iter_mut().enumerate() {
                let d = ((v >> (i * 8)) & 0xFF) as i32 % (noise as i32 * 2 + 1) - noise as i32;
                *c = (*c as i32 + d).clamp(0, 255) as u8;
            }
        }
    }
    img
}
fn jpeg(img: &RgbImage, q: u8, exif: Option<&Exif>) -> Vec<u8> {
    let mut buf = vec![];
    JpegEncoder::new_with_quality(&mut buf, q).write_image(img.as_raw(), img.width(), img.height(), ExtendedColorType::Rgb8).unwrap();
    match exif {
        Some(e) => {
            let mut out = buf[..2].to_vec();
            out.extend(exif_app1(e));
            out.extend(&buf[2..]);
            out
        }
        None => buf,
    }
}
fn png(img: &RgbImage) -> Vec<u8> {
    let mut buf = vec![];
    PngEncoder::new(&mut buf).write_image(img.as_raw(), img.width(), img.height(), ExtendedColorType::Rgb8).unwrap();
    buf
}

// ---------------------------------------------------------------- Videos (aus Fixtures)
/// Aufnahmezeit in mvhd setzen (Sekunden seit 1904, UTC) und eine eigene „free“-Box anhängen (eindeutiger Inhalt)
fn video(base: &[u8], seed: u64, local: i64) -> Vec<u8> {
    let mut v = base.to_vec();
    let mac = (local - TZ + 2_082_844_800) as u64;
    if let Some(i) = v.windows(4).position(|w| w == b"mvhd") {
        if v[i + 4] == 0 {
            v[i + 8..i + 12].copy_from_slice(&(mac as u32).to_be_bytes());
            v[i + 12..i + 16].copy_from_slice(&(mac as u32).to_be_bytes());
        } else {
            v[i + 8..i + 16].copy_from_slice(&mac.to_be_bytes());
            v[i + 16..i + 24].copy_from_slice(&mac.to_be_bytes());
        }
    }
    // Apple „creationdate“ (2023-06-21T14:32:08+0200) hat Vorrang vor mvhd – gleich lang überschreiben (lokale Zeit)
    let (y, mo, d, h, mi, s) = civil(local);
    let stamp = format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}");
    let is_stamp = |w: &[u8]| w.iter().enumerate().all(|(k, c)| match k { 4 | 7 => *c == b'-', 10 => *c == b'T', 13 | 16 => *c == b':', _ => c.is_ascii_digit() });
    let mut i = 0;
    while i + 19 <= v.len() {
        if is_stamp(&v[i..i + 19]) {
            v[i..i + 19].copy_from_slice(stamp.as_bytes());
            // Zeitzone wie bei den Fotos (+0100), nur wenn sie im selben Format folgt
            if v.get(i + 19..i + 24).is_some_and(|z| (z[0] == b'+' || z[0] == b'-') && z[1..].iter().all(u8::is_ascii_digit)) {
                v[i + 19..i + 24].copy_from_slice(b"+0100");
            }
            i += 19;
        } else {
            i += 1;
        }
    }
    v.extend(24u32.to_be_bytes());
    v.extend(b"free");
    v.extend(seed.to_be_bytes());
    v.extend((!seed).to_be_bytes());
    v
}

// ---------------------------------------------------------------- PDF (Text, Helvetica, WinAnsi)
fn winansi(s: &str) -> Vec<u8> {
    s.chars()
        .flat_map(|c| match c {
            '€' => vec![0x80],
            '–' => vec![0x96],
            '(' | ')' | '\\' => vec![b'\\', c as u8],
            c if (c as u32) < 256 => vec![c as u8],
            _ => vec![b'?'],
        })
        .collect()
}
fn pdf(lines: &[String]) -> Vec<u8> {
    let mut content = b"BT /F1 12 Tf 16 TL 56 780 Td\n".to_vec();
    for (i, l) in lines.iter().enumerate() {
        if i == 0 {
            content.extend(b"/F1 18 Tf (");
        } else if i == 1 {
            content.extend(b"/F1 12 Tf T* (");
        } else {
            content.extend(b"T* (");
        }
        content.extend(winansi(l));
        content.extend(b") Tj\n");
    }
    content.extend(b"ET\n");
    let objs: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        [format!("<< /Length {} >>\nstream\n", content.len()).into_bytes(), content, b"endstream".to_vec()].concat(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec(),
    ];
    let mut out = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offs = vec![];
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).into_bytes());
        out.extend(o);
        out.extend(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).into_bytes());
    for o in offs {
        out.extend(format!("{o:010} 00000 n \n").into_bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).into_bytes());
    out
}

// ---------------------------------------------------------------- Plan
#[derive(Clone)]
enum Kind {
    Jpg { w: u32, h: u32, q: u8, noise: u8, exif: bool, make: &'static str, model: &'static str, gps: Option<(f64, f64)> },
    Png { w: u32, h: u32 },
    Video { base: usize },
    Pdf { lines: Vec<String> },
    /// Kopie einer früheren Datei (gleicher Inhalt)
    Copy { of: usize },
    /// Kopie mit einem geänderten Byte in der Mitte (gleich groß, gleicher Anfang/Ende)
    Twin { of: usize },
    /// fertige Bytes (kaputte Dateien, Fixtures)
    Raw(Vec<u8>),
}
#[derive(Clone)]
struct Item {
    rel: String,
    kind: Kind,
    /// lokale Zeit (EXIF, Videos, Name); Änderungszeit = local - TZ
    local: i64,
    seed: u64,
}

const CAMS: &[(&str, &str)] = &[("Google", "Pixel 7"), ("samsung", "SM-G991B"), ("Apple", "iPhone 12"), ("Canon", "Canon EOS 80D"), ("SONY", "ILCE-7M3"), ("Xiaomi", "Redmi Note 10")];
/// (Name, Breite, Länge, Streuung in Grad)
const PLACES: &[(&str, f64, f64, f64)] = &[
    ("Wien", 48.2082, 16.3738, 0.08), ("Salzburg", 47.8095, 13.0550, 0.05), ("Ötztal", 47.0200, 10.9300, 0.08), ("Wörthersee", 46.6250, 14.1300, 0.06),
    ("Rom", 41.9028, 12.4964, 0.05), ("Paris", 48.8566, 2.3522, 0.05), ("Kroatien", 43.5081, 16.4402, 0.3), ("New York", 40.7128, -74.0060, 0.06),
    ("Lissabon", 38.7223, -9.1393, 0.05), ("Garda", 45.6000, 10.6500, 0.1), ("Kreta", 35.2401, 24.8093, 0.4), ("Kapstadt", -33.9249, 18.4241, 0.08),
];
const FIRMS: &[&str] = &["Musterwerk GmbH", "Stadtwerke Beispielstadt", "Elektro Huber KG", "Versicherung Alpenland AG", "Dr. med. Anna Beispiel", "Autohaus Gründl", "Möbel Ötzinger", "Bäckerei Süß & Söhne", "Finanzamt Musterbezirk", "Bank Beispiel AG", "Fitnessstudio Kraftwerk", "Internet Schnell GmbH"];
const DTYPES: &[&str] = &["Rechnung", "Vertrag", "Kontoauszug", "Garantie", "Versicherung", "Steuer", "Arztbrief", "Mahnung", "Angebot", "Lieferschein"];
const EVENTS: &[&str] = &["Hochzeit Lisa & Jürgen", "Taufe Sophie", "Weihnachten bei Oma", "Geburtstag Großvater 80", "Schulanfang", "Grillfest Nachbarn", "Silvester", "Ostern im Garten", "Umzug in die neue Wohnung", "Kindergarten Abschlussfest"];

struct Plan {
    items: Vec<Item>,
    used: HashSet<String>,
}
impl Plan {
    fn add(&mut self, mut rel: String, kind: Kind, local: i64, seed: u64) -> usize {
        // gleicher Name im selben Ordner (gleiche Sekunde): Zähler anhängen
        if self.used.contains(&rel.to_lowercase()) {
            let (stem, ext) = rel.rsplit_once('.').map(|(a, b)| (a.to_string(), format!(".{b}"))).unwrap_or((rel.clone(), String::new()));
            let mut n = 1;
            while self.used.contains(&format!("{stem}_{n}{ext}").to_lowercase()) {
                n += 1;
            }
            rel = format!("{stem}_{n}{ext}");
        }
        self.used.insert(rel.to_lowercase());
        self.items.push(Item { rel, kind, local, seed });
        self.items.len() - 1
    }
}

fn year_weighted(r: &mut Rng) -> i64 {
    // mehr Fotos in den letzten Jahren
    let x = r.f();
    2005 + ((x.sqrt()) * 21.999) as i64
}
fn away(r: &mut Rng) -> (f64, f64) {
    let pl = &PLACES[r.below(PLACES.len() as u64) as usize];
    near(r, pl)
}
fn near(r: &mut Rng, p: &(&str, f64, f64, f64)) -> (f64, f64) {
    (p.1 + (r.f() - 0.5) * 2.0 * p.3, p.2 + (r.f() - 0.5) * 2.0 * p.3)
}

struct Fix {
    videos: Vec<Vec<u8>>,
    formats: Vec<(String, Vec<u8>)>,
    docs: Vec<(String, Vec<u8>)>,
}
fn fixtures(repo: &Path) -> Fix {
    let fx = repo.join("src-tauri/crates/uf-core/tests/fixtures");
    let read = |p: PathBuf| std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let videos = ["gen/VID_20230621_143208.mp4", "gen/video-rotated.mp4", "gen/video-3gpp-loci.mp4", "gen/video-apple.mov"].iter().map(|n| read(fx.join(n))).collect::<Vec<_>>();
    let mut formats = vec![];
    for sub in ["gen", "src"] {
        let mut names: Vec<_> = std::fs::read_dir(fx.join(sub)).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| !n.ends_with(".json")).collect();
        names.sort();
        for n in names {
            formats.push((n.clone(), read(fx.join(sub).join(&n))));
        }
    }
    let mut docs = vec![];
    let mut names: Vec<_> = std::fs::read_dir(fx.join("docs")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| !n.ends_with(".json") && !n.starts_with("~$")).collect();
    names.sort();
    for n in names {
        docs.push((n.clone(), read(fx.join("docs").join(&n))));
    }
    Fix { videos, formats, docs }
}

struct Counts {
    photos: usize,
    videos: usize,
    docs: usize,
    phone_photos: usize,
    phone_videos: usize,
}

fn plan_gross(seed: u64, n: &Counts, fix: &Fix) -> Plan {
    let mut r = Rng::new(seed);
    let mut p = Plan { items: vec![], used: HashSet::new() };
    let home = PLACES[0];
    let mut photo_ids = vec![];
    // --- Fotos
    for i in 0..n.photos {
        let s = r.next();
        let (mk, md) = *r.pick(CAMS);
        let w = if r.chance(0.25) { (480, 640) } else { (640, 480) };
        let jpg = |gps: Option<(f64, f64)>, exif: bool| Kind::Jpg { w: w.0, h: w.1, q: 82, noise: 6, exif, make: mk, model: md, gps };
        let x = r.f();
        let id = if x < 0.52 {
            let y = year_weighted(&mut r);
            let t = local_in_year(&mut r, y);
            let (_, m, ..) = civil(t);
            let gps = r.chance(0.6).then(|| near(&mut r, &home));
            p.add(format!("Fotos/Kamera/{y}/{y}-{m:02}/IMG_{}_{}.jpg", ymd(t), hms(t)), jpg(gps, true), t, s)
        } else if x < 0.67 {
            let pl = &PLACES[1 + r.below(PLACES.len() as u64 - 1) as usize];
            let y = year_weighted(&mut r);
            // Urlaub: eine Woche im Sommer (Seed je Ort und Jahr)
            let mut ry = Rng::new(seed ^ y as u64 ^ (pl.1 * 1000.0) as u64);
            let start = days_from_civil(y, ry.range(6, 8), ry.range(1, 20)) * 86400;
            let t = start + r.range(0, 6) * 86400 + r.range(8 * 3600, 20 * 3600);
            p.add(format!("Fotos/Urlaub/{y} {}/DSC{:05}.jpg", pl.0, r.below(100000)), jpg(Some(near(&mut r, pl)), true), t, s)
        } else if x < 0.82 {
            let dev = *r.pick(&["Pixel 7", "Galaxy S21", "iPhone von Anna"]);
            let y = 2019 + r.below(8) as i64;
            let t = local_in_year(&mut r, y);
            let (_, m, ..) = civil(t);
            let gps = r.chance(0.7).then(|| if r.chance(0.7) { near(&mut r, &home) } else { away(&mut r) });
            p.add(format!("Fotos/Handy-Sicherung/{dev}/{y}/{m:02}/PXL_{}_{}{:03}.jpg", ymd(t), hms(t), r.below(1000)), jpg(gps, true), t, s)
        } else if x < 0.87 {
            // WhatsApp: ohne EXIF, Datum nur im Namen und in der Änderungszeit
            let y = 2016 + r.below(11) as i64;
            let t = local_in_year(&mut r, y);
            p.add(format!("Fotos/WhatsApp Images/IMG-{}-WA{:04}.jpg", ymd(t), r.below(10000)), jpg(None, false), t, s)
        } else if x < 0.95 {
            let ev = *r.pick(EVENTS);
            let mut re = Rng::new(seed ^ ev.len() as u64 ^ 77);
            let y = 2008 + re.below(18) as i64;
            let t = local_in_year(&mut re, y) + r.range(0, 8 * 3600);
            p.add(format!("Fotos/Familie/{y} {ev}/IMG_{}_{}.jpg", ymd(t), hms(t)), jpg(Some(near(&mut r, &home)), true), t, s)
        } else {
            // Scans alter Papierfotos: kein EXIF, Änderungszeit = Scan-Tag, langer Ordnername mit Umlauten
            let y = 1960 + r.below(40) as i64;
            let t = local_in_year(&mut r, y);
            p.add(format!("Fotos/Großeltern – Fotoalbum Ötztal & Wörthersee (eingescannt 1985–1999)/Scan {:05}.jpg", i), jpg(None, false), t, s)
        };
        photo_ids.push(id);
    }
    // falsche Kamera-Uhr (Werkseinstellung 2000-01-01) und Zukunft
    for k in 0..(n.photos / 500).max(2) {
        let t = days_from_civil(if k % 5 == 4 { 2037 } else { 2000 }, 1, 1) * 86400 + 3600 * (k as i64 % 20) + k as i64;
        let s = r.next();
        p.add(format!("Fotos/Falsche Uhr/IMG_{}_{}.jpg", ymd(t), hms(t)), Kind::Jpg { w: 640, h: 480, q: 82, noise: 6, exif: true, make: "Canon", model: "Canon EOS 80D", gps: None }, t, s);
    }
    // große Bilder (Leistung, Schnell-Hash > 512 KB)
    let mut big = vec![];
    for k in 0..(n.photos / 1000).max(5) {
        let t = local_in_year(&mut r, 2020 + (k as i64 % 6));
        let s = r.next();
        big.push(p.add(format!("Fotos/Kamera/Groß/IMG_{}_{}.jpg", ymd(t), hms(t)), Kind::Jpg { w: 4032, h: 3024, q: 90, noise: 24, exif: true, make: "SONY", model: "ILCE-7M3", gps: Some(near(&mut r, &home)) }, t, s));
    }
    // Umlaute, Emoji, sehr lange Namen
    let t = local_in_year(&mut r, 2024);
    for name in ["Strand 🏖 mit Ömer, Zoë & Jürgen.jpg", "Ein sehr langer Dateiname für die Prüfung der Oberfläche mit Umlauten äöü ÄÖÜ ß und noch mehr Wörtern damit er sicher nicht passt.jpg", "Café Ü-Bär (2) [Kopie] {final}.jpg"] {
        let s = r.next();
        p.add(format!("Fotos/Namen/{name}"), Kind::Jpg { w: 640, h: 480, q: 82, noise: 6, exif: true, make: "Apple", model: "iPhone 12", gps: None }, t, s);
    }
    // --- Videos (in Kamera- und Handy-Ordnern)
    for _ in 0..n.videos {
        let s = r.next();
        let y = year_weighted(&mut r).max(2012);
        let t = local_in_year(&mut r, y);
        let (_, m, ..) = civil(t);
        let base = r.below(fix.videos.len() as u64) as usize;
        let ext = if base == 3 { "mov" } else { "mp4" };
        let rel = if r.chance(0.5) { format!("Fotos/Kamera/{y}/{y}-{m:02}/VID_{}_{}.{ext}", ymd(t), hms(t)) } else { format!("Fotos/Handy-Sicherung/Pixel 7/{y}/{m:02}/PXL_{}_{}{:03}.TS.{ext}", ymd(t), hms(t), r.below(1000)) };
        p.add(rel, Kind::Video { base }, t, s);
    }
    // --- Dokumente
    for i in 0..n.docs {
        let s = r.next();
        let ty = *r.pick(DTYPES);
        let firm = *r.pick(FIRMS);
        let y = 2012 + r.below(15) as i64;
        let t = local_in_year(&mut r, y);
        let (yy, mm, dd, ..) = civil(t);
        let due = t + r.range(7, 45) * 86400;
        let (dy, dm, ddd, ..) = civil(due);
        let amount = format!("{},{:02} €", r.range(5, 4999), r.below(100));
        let lines = vec![
            format!("{ty} – {firm}"),
            format!("{ty}snummer: {}-{:05}", yy, r.below(100000)),
            format!("Datum: {dd:02}.{mm:02}.{yy}"),
            "Kundin: Erika Mustermann, Beispielgasse 12, 1010 Wien".into(),
            String::new(),
            match ty {
                "Rechnung" | "Mahnung" => format!("Gesamtbetrag: {amount}"),
                "Kontoauszug" => format!("Kontostand: {amount}"),
                "Vertrag" | "Versicherung" => format!("Monatlicher Beitrag: {amount}"),
                _ => format!("Betrag: {amount}"),
            },
            match ty {
                "Rechnung" | "Mahnung" => format!("Zahlbar bis: {ddd:02}.{dm:02}.{dy}"),
                "Vertrag" | "Versicherung" => format!("Kündbar bis: {ddd:02}.{dm:02}.{}", dy + 1),
                "Garantie" => format!("Garantie bis: {dd:02}.{mm:02}.{}", yy + 2),
                _ => format!("Bitte aufbewahren bis {}.", yy + 7),
            },
            String::new(),
            "Dieses Dokument ist frei erfunden (Unforget-Testdaten).".into(),
        ];
        let rel = if r.chance(0.1) {
            format!("Dokumente/Unsortiert/Scan_{:05}.pdf", i)
        } else {
            format!("Dokumente/{y}/{ty}/{yy}-{mm:02}-{dd:02} {ty} {}.pdf", firm.split(' ').next().unwrap())
        };
        p.add(rel, Kind::Pdf { lines }, t, s);
    }
    // --- Format-Fixtures (alle Arten) und Dokument-Fixtures
    let tf = days_from_civil(2023, 6, 21) * 86400 + 12 * 3600;
    for (name, b) in &fix.formats {
        p.add(format!("Fotos/Formate/{name}"), Kind::Raw(b.clone()), tf, 0);
    }
    for (name, b) in &fix.docs {
        p.add(format!("Dokumente/Formate/{name}"), Kind::Raw(b.clone()), tf, 0);
    }
    // --- Duplikate: Download (gleicher Name), „(1)“ daneben, _Duplikate (von „Ordnen“), Schnell-Hash-Falle
    let pick_photo = |r: &mut Rng| photo_ids[r.below(photo_ids.len() as u64) as usize];
    for _ in 0..(n.photos * 15 / 1000).max(3) {
        let of = pick_photo(&mut r);
        let name = p.items[of].rel.rsplit('/').next().unwrap().to_string();
        let t = p.items[of].local;
        p.add(format!("Fotos/Download/{name}"), Kind::Copy { of }, t, 0);
    }
    for _ in 0..(n.photos * 5 / 1000).max(2) {
        let of = pick_photo(&mut r);
        let rel = p.items[of].rel.replace(".jpg", " (1).jpg");
        let t = p.items[of].local;
        p.add(rel, Kind::Copy { of }, t, 0);
    }
    for _ in 0..(n.photos * 3 / 1000).max(2) {
        let of = pick_photo(&mut r);
        let rel = p.items[of].rel.replacen("Fotos/", "Fotos/_Duplikate/", 1);
        let t = p.items[of].local;
        p.add(rel, Kind::Copy { of }, t, 0);
    }
    for (k, &of) in big.iter().enumerate().take(5) {
        let t = p.items[of].local;
        p.add(format!("Fotos/Download/fast-gleich-{k}.jpg"), Kind::Twin { of }, t, 0);
    }
    // ein Video und ein PDF doppelt
    if let Some(of) = p.items.iter().position(|i| matches!(i.kind, Kind::Video { .. })) {
        let name = p.items[of].rel.rsplit('/').next().unwrap().to_string();
        let t = p.items[of].local;
        p.add(format!("Fotos/Download/{name}"), Kind::Copy { of }, t, 0);
    }
    if let Some(of) = p.items.iter().position(|i| matches!(i.kind, Kind::Pdf { .. })) {
        let t = p.items[of].local;
        p.add("Dokumente/Unsortiert/Kopie von Rechnung.pdf".into(), Kind::Copy { of }, t, 0);
    }
    // --- kaputte Dateien
    let ok_jpg = jpeg(&picture(seed ^ 1, 640, 480, 6), 82, None);
    let ok_pdf = pdf(&["Rechnung – abgeschnitten".into(), "Betrag: 12,00 €".into()]);
    let ok_vid = fix.videos[0].clone();
    let mut junk = Rng::new(seed ^ 99);
    let broken: Vec<(&str, Vec<u8>)> = vec![
        ("Fotos/Kaputt/leer.jpg", vec![]),
        ("Fotos/Kaputt/abgeschnitten.jpg", ok_jpg[..ok_jpg.len() * 2 / 5].to_vec()),
        ("Fotos/Kaputt/zufall.jpg", (0..20000).map(|_| junk.next() as u8).collect()),
        ("Fotos/Kaputt/falsche-endung.png", ok_jpg.clone()),
        ("Fotos/Kaputt/kein-bild.heic", b"Das ist kein Bild.\n".to_vec()),
        ("Fotos/Kaputt/leer.mp4", vec![]),
        ("Fotos/Kaputt/abgeschnitten.mp4", ok_vid[..ok_vid.len() * 3 / 10].to_vec()),
        ("Dokumente/Kaputt/leer.pdf", vec![]),
        ("Dokumente/Kaputt/abgeschnitten.pdf", ok_pdf[..ok_pdf.len() / 2].to_vec()),
        ("Dokumente/Kaputt/kein-pdf.pdf", b"<html>kein PDF</html>\n".to_vec()),
    ];
    for (rel, b) in broken {
        p.add(rel.into(), Kind::Raw(b), tf, 0);
    }
    p
}

fn plan_handy(seed: u64, n: &Counts, fix: &Fix) -> Plan {
    let mut r = Rng::new(seed ^ 0x4841_4E44_59);
    let mut p = Plan { items: vec![], used: HashSet::new() };
    let home = PLACES[0];
    let now = days_from_civil(2026, 11, 30) * 86400;
    let recent = |r: &mut Rng| now - r.range(0, 730) * 86400 + r.range(7 * 3600, 21 * 3600) - 86400;
    for _ in 0..n.phone_photos {
        let s = r.next();
        let t = recent(&mut r);
        let gps = r.chance(0.8).then(|| if r.chance(0.8) { near(&mut r, &home) } else { away(&mut r) });
        let (w, h) = if r.chance(0.6) { (480, 640) } else { (640, 480) };
        p.add(format!("DCIM/Camera/IMG_{}_{}.jpg", ymd(t), hms(t)), Kind::Jpg { w, h, q: 82, noise: 6, exif: true, make: "Google", model: "Pixel 7", gps }, t, s);
    }
    for _ in 0..n.phone_videos {
        let s = r.next();
        let t = recent(&mut r);
        p.add(format!("DCIM/Camera/VID_{}_{}.mp4", ymd(t), hms(t)), Kind::Video { base: r.below(3) as usize }, t, s);
    }
    for _ in 0..(n.phone_photos / 50).max(5) {
        let s = r.next();
        let t = recent(&mut r);
        p.add(format!("Pictures/Screenshots/Screenshot_{}-{}.png", ymd(t), hms(t)), Kind::Png { w: 360, h: 780 }, t, s);
    }
    for k in 0..(n.phone_photos / 10).max(5) {
        let s = r.next();
        let t = recent(&mut r);
        p.add(format!("Android/media/com.whatsapp/WhatsApp/Media/WhatsApp Images/IMG-{}-WA{:04}.jpg", ymd(t), k % 10000), Kind::Jpg { w: 640, h: 480, q: 70, noise: 6, exif: false, make: "", model: "", gps: None }, t, s);
    }
    for k in 0..(n.phone_videos / 10).max(2) {
        let s = r.next();
        let t = recent(&mut r);
        p.add(format!("Android/media/com.whatsapp/WhatsApp/Media/WhatsApp Video/VID-{}-WA{:04}.mp4", ymd(t), k), Kind::Video { base: 0 }, t, s);
    }
    for k in 0..(n.phone_photos / 100).max(3) {
        let s = r.next();
        let t = recent(&mut r);
        p.add(format!("Download/bild-{k:03}.jpg"), Kind::Jpg { w: 640, h: 480, q: 82, noise: 6, exif: false, make: "", model: "", gps: None }, t, s);
    }
    for k in 0..(n.phone_photos / 250).max(2) {
        let s = r.next();
        let t = recent(&mut r);
        p.add(format!("Download/Rechnung-{k:03}.pdf"), Kind::Pdf { lines: vec!["Rechnung – Internet Schnell GmbH".into(), format!("Betrag: {},00 €", 20 + k), "Frei erfunden (Unforget-Testdaten).".into()] }, t, s);
    }
    let _ = fix;
    p
}

// ---------------------------------------------------------------- Schreiben
fn bytes_of(it: &Item, fix: &Fix) -> Option<Vec<u8>> {
    Some(match &it.kind {
        Kind::Jpg { w, h, q, noise, exif, make, model, gps } => {
            let e = Exif { make: *make, model: *model, taken: it.local, gps: *gps };
            jpeg(&picture(it.seed, *w, *h, *noise), *q, exif.then_some(&e))
        }
        Kind::Png { w, h } => png(&picture(it.seed, *w, *h, 0)),
        Kind::Video { base } => video(&fix.videos[*base], it.seed, it.local),
        Kind::Pdf { lines } => pdf(lines),
        Kind::Raw(b) => b.clone(),
        Kind::Copy { .. } | Kind::Twin { .. } => return None,
    })
}
fn set_mtime(p: &Path, local: i64) {
    let t = UNIX_EPOCH + Duration::from_secs((local - TZ).max(0) as u64);
    if let Ok(f) = std::fs::File::options().write(true).open(p) {
        let _ = f.set_modified(t);
    }
}
fn write_plan(dir: &Path, p: &Plan, fix: &Fix) -> BTreeMap<String, (u64, String)> {
    let done = std::sync::atomic::AtomicUsize::new(0);
    let total = p.items.len();
    // 1. Originale parallel
    p.items.par_iter().for_each(|it| {
        if let Some(b) = bytes_of(it, fix) {
            let f = dir.join(&it.rel);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, &b).unwrap();
            set_mtime(&f, it.local);
        }
        let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if n % 5000 == 0 {
            eprintln!("  {n} / {total}");
        }
    });
    // 2. Kopien und Zwillinge
    for it in &p.items {
        let (Kind::Copy { of } | Kind::Twin { of }) = it.kind else { continue };
        let mut b = std::fs::read(dir.join(&p.items[of].rel)).unwrap();
        if matches!(it.kind, Kind::Twin { .. }) {
            let m = b.len() / 2;
            b[m] ^= 0x5A;
        }
        let f = dir.join(&it.rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, &b).unwrap();
        set_mtime(&f, it.local);
    }
    // 3. Liste mit Größe und Prüfsumme (BLAKE3 wie in Unforget) – für die Abnahme und den Seed-Vergleich
    p.items
        .par_iter()
        .map(|it| {
            let b = std::fs::read(dir.join(&it.rel)).unwrap();
            (it.rel.clone(), (b.len() as u64, blake3::hash(&b).to_hex().to_string()))
        })
        .collect()
}

fn summary(p: &Plan, files: &BTreeMap<String, (u64, String)>) -> serde_json::Value {
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for it in &p.items {
        let k = match it.kind {
            Kind::Jpg { .. } | Kind::Png { .. } => "bilder",
            Kind::Video { .. } => "videos",
            Kind::Pdf { .. } => "pdf",
            Kind::Copy { .. } => "kopien",
            Kind::Twin { .. } => "fast_gleich",
            Kind::Raw(_) => "fixtures_kaputt",
        };
        *kinds.entry(k).or_default() += 1;
    }
    // Duplikate nach Inhalt: Gruppen mit mehr als einer Datei (ohne leere Dateien)
    let mut by: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (rel, (size, h)) in files {
        if *size > 0 {
            by.entry(h.as_str()).or_default().push(rel.as_str());
        }
    }
    let groups: Vec<_> = by.values().filter(|v| v.len() > 1).collect();
    let extra: usize = groups.iter().map(|v| v.len() - 1).sum();
    let in_dupdir = groups.iter().flat_map(|v| v.iter()).filter(|r| r.starts_with("Fotos/_Duplikate/")).count();
    let bytes: u64 = files.values().map(|x| x.0).sum();
    serde_json::json!({
        "dateien": files.len(), "bytes": bytes, "arten": kinds,
        "doppelt": { "gruppen": groups.len(), "ueberzaehlige_dateien": extra, "davon_in__Duplikate": in_dupdir,
            "hinweis": "Zählung nach Inhalt (BLAKE3) über alle Dateien; „_Duplikate“ wird nicht eingelesen, erscheint aber in „Doppelte Dateien“ (wenn dieselbe Datei außerhalb liegt). „fast-gleich-*.jpg“ sind KEINE Kopien." },
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let num = |k: &str, d: usize| opt(k).map(|v| v.parse().expect(k)).unwrap_or(d);
    let small = args.iter().any(|a| a == "--klein");
    let div = if small { 100 } else { 1 };
    let seed: u64 = opt("--seed").map(|v| v.parse().unwrap()).unwrap_or(1);
    let n = Counts {
        photos: num("--photos", 50_000 / div),
        videos: num("--videos", 2_000 / div),
        docs: num("--docs", 5_000 / div),
        phone_photos: num("--phone-photos", 5_000 / div),
        phone_videos: num("--phone-videos", 200 / div),
    };
    let out = opt("--out").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var("LOCALAPPDATA").expect("LOCALAPPDATA")).join("uf-testdaten"));
    let only = opt("--only");
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let fix = fixtures(&repo);
    std::fs::create_dir_all(&out).unwrap();
    let old: serde_json::Value = std::fs::read(out.join("manifest.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut man = serde_json::json!({
        "werkzeug": "cargo run --release -p uf-core --example testdaten", "seed": seed, "klein": small,
        "zahlen": { "photos": n.photos, "videos": n.videos, "docs": n.docs, "phone_photos": n.phone_photos, "phone_videos": n.phone_videos },
        "zeitzone": "+01:00 (EXIF lokal, Änderungszeit UTC)", "erzeugt": SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs(),
    });
    for (name, make) in [("gross", plan_gross as fn(u64, &Counts, &Fix) -> Plan), ("handy", plan_handy)] {
        if only.as_deref().is_some_and(|o| o != name) {
            man[name] = old.get(name).cloned().unwrap_or_default();
            continue;
        }
        let dir = out.join(name);
        if dir.exists() {
            assert!(dir.join(MARK).exists(), "{} gibt es schon, stammt aber nicht von diesem Werkzeug – nichts geändert", dir.display());
            std::fs::remove_dir_all(&dir).unwrap();
        }
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(MARK), format!("seed {seed}\n")).unwrap();
        let t0 = std::time::Instant::now();
        let p = make(seed, &n, &fix);
        eprintln!("{name}: {} Dateien …", p.items.len());
        let files = write_plan(&dir, &p, &fix);
        let mut s = summary(&p, &files);
        s["sekunden"] = t0.elapsed().as_secs().into();
        eprintln!("{name}: fertig in {} s, {:.1} GB", t0.elapsed().as_secs(), s["bytes"].as_u64().unwrap() as f64 / 1e9);
        let list: String = files.iter().map(|(rel, (size, h))| format!("{h}  {size}  {rel}\n")).collect();
        std::fs::write(out.join(format!("{name}-dateien.txt")), list).unwrap();
        man[name] = s;
    }
    std::fs::write(out.join("manifest.json"), serde_json::to_string_pretty(&man).unwrap()).unwrap();
    println!("{}", serde_json::to_string_pretty(&man).unwrap());
}
