// Metadaten lesen: Fotos ueber EXIF (JPEG, HEIC, TIFF, PNG, WebP), Videos ueber die MP4/MOV-Atome.
// Die Video-Auswertung ist aus Sort My Pictures (metadata.js: findMoov, videoMeta) uebernommen.
use crate::dates;
use regex::bytes::Regex;
use serde::Serialize;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::LazyLock;

pub const PHOTO: &[&str] = &["jpg", "jpeg", "heic", "heif", "avif", "png", "tif", "tiff", "dng", "webp", "gif", "bmp"];
pub const VIDEO: &[&str] = &["mp4", "mov", "m4v", "3gp"];
/// Version der Auswertung: hoeher = beim naechsten Indexieren neu lesen
/// 2: EXIF mit kleinen Strukturfehlern teilweise lesen, Video-Ort aus Schluessel-Listen (Apple), AVIF/GIF/BMP
pub const META_VER: i64 = 2;

#[derive(Debug, Default, Clone, Serialize)]
pub struct Meta {
    pub meta_date: Option<i64>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub make: Option<String>,
    pub model: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub orient: Option<i64>,
    pub duration_ms: Option<i64>,
}

pub fn is_video_ext(ext: &str) -> bool {
    VIDEO.contains(&ext)
}

pub fn read(path: &Path, is_video: bool) -> Meta {
    let r = if is_video { video(path) } else { photo(path) };
    r.unwrap_or_default()
}

// ---------- Fotos ----------
fn ascii(f: &exif::Field) -> Option<String> {
    if let exif::Value::Ascii(v) = &f.value {
        let s = v.first().map(|b| String::from_utf8_lossy(b).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string())?;
        if !s.is_empty() {
            return Some(s);
        }
    }
    None
}

fn exif_date(f: &exif::Field) -> Option<i64> {
    if let exif::Value::Ascii(v) = &f.value {
        let d = exif::DateTime::from_ascii(v.first()?).ok()?;
        return dates::local_ms(d.year as i32, d.month as u32, d.day as u32, d.hour as u32, d.minute as u32, d.second as u32);
    }
    None
}

fn gps_coord(e: &exif::Exif, tag: exif::Tag, rtag: exif::Tag) -> Option<f64> {
    let f = e.get_field(tag, exif::In::PRIMARY)?;
    let v = match &f.value {
        exif::Value::Rational(r) if !r.is_empty() => {
            let g = |i: usize| r.get(i).map(|x| x.to_f64()).unwrap_or(0.0);
            g(0) + g(1) / 60.0 + g(2) / 3600.0
        }
        _ => return None,
    };
    if !v.is_finite() {
        return None;
    }
    let neg = e.get_field(rtag, exif::In::PRIMARY).and_then(ascii).map(|s| s.starts_with('S') || s.starts_with('W')).unwrap_or(false);
    Some(if neg { -v } else { v })
}

/// EXIF lesen; bei kleinen Fehlern in der Struktur (kommt bei Kameras und Programmen vor) alles Lesbare behalten
fn open_exif(path: &Path) -> Option<exif::Exif> {
    let f = File::open(path).ok()?;
    let mut r = exif::Reader::new();
    r.continue_on_error(true);
    match r.read_from_container(&mut BufReader::new(f)) {
        Ok(e) => Some(e),
        Err(exif::Error::PartialResult(p)) => Some(p.into_inner().0),
        Err(_) => None,
    }
}

fn photo(path: &Path) -> Option<Meta> {
    let e = open_exif(path)?;
    let get = |t| e.get_field(t, exif::In::PRIMARY);
    let mut m = Meta::default();
    use exif::Tag;
    m.meta_date = [Tag::DateTimeOriginal, Tag::DateTimeDigitized, Tag::DateTime].iter().find_map(|t| get(*t).and_then(exif_date));
    let lat = gps_coord(&e, Tag::GPSLatitude, Tag::GPSLatitudeRef);
    let lon = gps_coord(&e, Tag::GPSLongitude, Tag::GPSLongitudeRef);
    if let (Some(a), Some(o)) = (lat, lon) {
        if !(a == 0.0 && o == 0.0) && a.abs() <= 90.0 && o.abs() <= 180.0 {
            m.lat = Some(a);
            m.lon = Some(o);
        }
    }
    m.make = get(Tag::Make).and_then(ascii);
    m.model = get(Tag::Model).and_then(ascii);
    m.width = get(Tag::PixelXDimension).and_then(|f| f.value.get_uint(0)).map(|v| v as i64);
    m.height = get(Tag::PixelYDimension).and_then(|f| f.value.get_uint(0)).map(|v| v as i64);
    m.orient = get(Tag::Orientation).and_then(|f| f.value.get_uint(0)).map(|v| v as i64);
    // HEIF (HEIC, AVIF): die Drehung steht in „irot“ (vorrangig vor EXIF); irot zaehlt gegen den Uhrzeigersinn
    if let Some(a) = heif_head(path).and_then(|b| crate::orient::heif_rotation(&b)) {
        m.orient = Some([1, 8, 3, 6][a as usize & 3]);
    }
    Some(m)
}

fn heif_head(path: &Path) -> Option<Vec<u8>> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    if !matches!(ext.as_str(), "heic" | "heif" | "avif") {
        return None;
    }
    let mut b = Vec::new();
    File::open(path).ok()?.take(4 << 20).read_to_end(&mut b).ok()?;
    Some(b)
}

/// Alle EXIF-Felder fuer die Info-Anzeige
pub fn all_exif(path: &Path) -> Vec<(String, String)> {
    let Some(e) = open_exif(path) else { return vec![] };
    e.fields()
        .filter(|f| f.ifd_num == exif::In::PRIMARY && f.tag != exif::Tag::MakerNote)
        .map(|f| {
            let mut v = f.display_value().with_unit(&e).to_string();
            if v.len() > 200 {
                v.truncate(200);
                v.push('…');
            }
            (f.tag.to_string(), v)
        })
        .collect()
}

// ---------- Videos: Atome bis "moov" durchgehen und darin suchen ----------
pub(crate) fn find_moov(f: &mut File, size: u64) -> Option<(u64, u64)> {
    let mut pos = 0u64;
    let mut h = [0u8; 16];
    while pos + 8 <= size {
        f.seek(SeekFrom::Start(pos)).ok()?;
        let n = f.read(&mut h).ok()?;
        if n < 8 {
            return None;
        }
        let mut sz = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
        let typ = &h[4..8];
        let mut hdr = 8;
        if sz == 1 {
            if n < 16 {
                return None;
            }
            sz = u64::from_be_bytes(h[8..16].try_into().ok()?);
            hdr = 16;
        } else if sz == 0 {
            sz = size - pos;
        }
        if sz < hdr {
            return None;
        }
        if typ == b"moov" {
            return Some((pos, sz));
        }
        pos += sz;
    }
    None
}

static RE_XYZ: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s-u)\xA9xyz.{4}([+-]\d{1,2}\.\d+)([+-]\d{1,3}\.\d+)").unwrap());
static RE_ISO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s-u)ISO6709.{0,40}?([+-]\d{1,2}\.\d+)([+-]\d{1,3}\.\d+)").unwrap());
/// Apple/ffmpeg mit Schluessel-Liste (keys + ilst): der Wert steht weit weg vom Namen – Ort im strengen
/// ISO-6709-Format (±BB.bbbb±LLL.llll) irgendwo im moov
static RE_ISO_ANY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?-u)([+-]\d{2}\.\d{3,})([+-]\d{3}\.\d{3,})").unwrap());
static RE_CDATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?-u)(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})([+-]\d{2}):?(\d{2})").unwrap());

/// 3GPP-Ort ("loci"): Version/Flags, Sprache, Name (mit 0 beendet), Rolle, dann Laenge/Breite als 16.16-Festkomma
fn loci(b: &[u8]) -> Option<(f64, f64)> {
    let i = b.windows(4).position(|w| w == b"loci")?;
    let d = b.get(i + 4..)?;
    let mut p = 4 + 2;
    p += d.get(p..)?.iter().position(|&c| c == 0)? + 1;
    p += 1;
    let fix = |o: usize| d.get(o..o + 4).map(|x| i32::from_be_bytes(x.try_into().unwrap()) as f64 / 65536.0);
    let (lon, lat) = (fix(p)?, fix(p + 4)?);
    (lat.abs() <= 90.0 && lon.abs() <= 180.0 && !(lat == 0.0 && lon == 0.0)).then_some((lat, lon))
}

fn video(path: &Path) -> Option<Meta> {
    let mut f = File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    let (start, len) = find_moov(&mut f, size)?;
    let mut m = Meta::default();
    if len > 64_000_000 {
        return Some(m);
    }
    let mut bytes = vec![0u8; len as usize];
    f.seek(SeekFrom::Start(start)).ok()?;
    f.read_exact(&mut bytes).ok()?;

    // GPS: Android "©xyz" oder Apple "ISO6709"
    let txt = |b: &[u8]| String::from_utf8_lossy(b).parse::<f64>().ok();
    let keyed = || {
        let has_key = bytes.windows(7).any(|w| w == b"ISO6709") || bytes.windows(8).any(|w| w == b"location");
        if has_key { RE_ISO_ANY.captures(&bytes) } else { None }
    };
    if let Some(c) = RE_XYZ.captures(&bytes).or_else(|| RE_ISO.captures(&bytes)).or_else(keyed) {
        if let (Some(a), Some(o)) = (txt(&c[1]), txt(&c[2])) {
            m.lat = Some(a);
            m.lon = Some(o);
        }
    } else if let Some((a, o)) = loci(&bytes) {
        m.lat = Some(a);
        m.lon = Some(o);
    }
    // Datum: Apple creationdate (mit Zeitzone) oder mvhd (UTC, Sekunden seit 1904)
    if let Some(c) = RE_CDATE.captures(&bytes) {
        let s = format!("{}{}:{}", String::from_utf8_lossy(&c[1]), String::from_utf8_lossy(&c[2]), String::from_utf8_lossy(&c[3]));
        if let Ok(d) = chrono::DateTime::parse_from_rfc3339(&s) {
            m.meta_date = Some(d.timestamp_millis());
        }
    }
    if let Some(i) = bytes.windows(4).position(|w| w == b"mvhd") {
        let b = &bytes[i + 4..];
        let be32 = |o: usize| b.get(o..o + 4).map(|x| u32::from_be_bytes(x.try_into().unwrap()) as u64);
        let be64 = |o: usize| b.get(o..o + 8).map(|x| u64::from_be_bytes(x.try_into().unwrap()));
        let v1 = b.first() == Some(&1);
        let secs = if v1 { be64(4) } else { be32(4) };
        if m.meta_date.is_none() {
            if let Some(secs) = secs {
                let ms = (secs as i64 - 2_082_844_800) * 1000;
                if secs > 0 && ms > 946_684_800_000 {
                    m.meta_date = Some(ms);
                }
            }
        }
        let (scale, dur) = if v1 { (be32(20), be64(24)) } else { (be32(12), be32(16)) };
        if let (Some(s), Some(d)) = (scale, dur) {
            if s > 0 && d > 0 {
                m.duration_ms = Some((d as f64 / s as f64 * 1000.0) as i64);
            }
        }
    }
    Some(m)
}
