// Bewegte Fotos (0.4): Foto mit kurzem Video, abgespielt wie in Google Fotos. Erkannt beim Einlesen, ohne die
// Datei zu veraendern:
//   google  – Pixel/Android „Motion Photo“: XMP GCamera:MotionPhoto, Container:Directory mit Item „MotionPhoto“
//             (Laenge des Videos am Dateiende), z. B. PXL_….MP.jpg
//   mvimg   – aeltere Pixel (MVIMG_….jpg): XMP GCamera:MicroVideoOffset = Abstand des Videos vom Dateiende
//   samsung – Samsung „Bewegungsfoto“: SEF-Anhang am Dateiende (SEFH … SEFT) mit dem Block „MotionPhoto_Data“
//   heic    – HEIC mit Kasten „mpvd“ (Video darin)
//   live    – iPhone Live Photo am PC/Server: HEIC/JPG und kurzes MOV mit gleichem Namen im selben Ordner; das MOV
//             gehoert dann zum Foto und steht nicht mehr eigens im Raster
// Gespeichert in der Tabelle motion (Stand je Inhalt: hash). Das Video wird beim ersten Abspielen in den Cache
// kopiert (cache/motion/<hash>.mp4) – das Original bleibt unberuehrt.
use crate::db::Db;
use crate::thumbs::Cache;
use anyhow::{anyhow, bail, Result};
use regex::bytes::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const XMP_NS: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
/// Live Photo: das MOV dauert nur wenige Sekunden (laengere Videos mit gleichem Namen sind eigene Videos)
pub const LIVE_MAX_MS: i64 = 6000;
/// Endungen, die ein bewegtes Foto sein koennen
pub const EXTS: &[&str] = &["jpg", "jpeg", "heic", "heif"];

/// Gefundenes eingebettetes Video: Art, Beginn und Laenge in der Datei
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Found {
    pub kind: &'static str,
    pub off: u64,
    pub len: u64,
}

fn read_full<R: Read>(r: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

fn read_at<R: Read + Seek>(r: &mut R, at: u64, n: usize) -> Option<Vec<u8>> {
    r.seek(SeekFrom::Start(at)).ok()?;
    let mut b = vec![0u8; n];
    let k = read_full(r, &mut b).ok()?;
    b.truncate(k);
    Some(b)
}

/// Laenge eines MP4/MOV, das bei start beginnt (Kaesten bis limit; zuerst „ftyp“, ein „moov“ muss dabei sein)
fn mp4_len<R: Read + Seek>(r: &mut R, start: u64, limit: u64) -> Option<u64> {
    let (mut pos, mut first, mut moov) = (start, true, false);
    while pos + 8 <= limit {
        let h = read_at(r, pos, 16)?;
        if h.len() < 8 {
            break;
        }
        let typ = &h[4..8];
        if first && typ != b"ftyp" {
            return None;
        }
        if !typ.iter().all(|&c| c.is_ascii_alphanumeric() || c == b' ' || c == 0xA9) {
            break;
        }
        let mut sz = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
        if sz == 1 {
            if h.len() < 16 {
                break;
            }
            sz = u64::from_be_bytes(h[8..16].try_into().ok()?);
        } else if sz == 0 {
            sz = limit - pos;
        }
        if sz < 8 || pos + sz > limit {
            break;
        }
        moov |= typ == b"moov";
        first = false;
        pos += sz;
    }
    (moov && pos > start).then_some(pos - start)
}

fn at<R: Read + Seek>(r: &mut R, kind: &'static str, start: u64, limit: u64) -> Option<Found> {
    mp4_len(r, start, limit).map(|len| Found { kind, off: start, len })
}

/// XMP-Bloecke eines JPEG (nur die Segmente vor den Bilddaten, ohne die ganze Datei zu lesen)
fn jpeg_xmp<R: Read + Seek>(r: &mut R) -> Vec<u8> {
    let mut out = Vec::new();
    let mut p = 2u64;
    for _ in 0..300 {
        let Some(h) = read_at(r, p, 4) else { break };
        if h.len() < 4 || h[0] != 0xFF {
            break;
        }
        if h[1] == 0xFF {
            p += 1;
            continue;
        }
        if h[1] == 0xDA || h[1] == 0xD9 {
            break;
        }
        let len = u16::from_be_bytes([h[2], h[3]]) as u64;
        if len < 2 {
            break;
        }
        if h[1] == 0xE1 && len as usize > XMP_NS.len() + 2 {
            if let Some(d) = read_at(r, p + 4, len as usize - 2) {
                if let Some(x) = d.strip_prefix(XMP_NS) {
                    out.extend_from_slice(x);
                }
            }
        }
        p += 2 + len;
    }
    out
}

static RE_ITEM_A: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"Semantic="MotionPhoto"[^<>]*?Length="(\d+)""#).unwrap());
static RE_ITEM_B: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"Length="(\d+)"[^<>]*?Semantic="MotionPhoto""#).unwrap());
static RE_ITEM_C: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?s)Semantic>\s*MotionPhoto\s*<.{0,300}?Length>\s*(\d+)\s*<"#).unwrap());
static RE_MICRO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"MicroVideoOffset(?:="|>)\s*(\d+)"#).unwrap());

fn num(re: &Regex, x: &[u8]) -> Option<u64> {
    re.captures(x).and_then(|c| std::str::from_utf8(&c[1]).ok()?.parse().ok()).filter(|n| *n > 0)
}

/// Samsung: SEF-Anhang (… SEFH, Verzeichnis, Groesse, „SEFT“); Bloecke liegen vor SEFH (Abstand rueckwaerts)
fn samsung<R: Read + Seek>(r: &mut R, len: u64) -> Option<Found> {
    if len < 24 {
        return None;
    }
    let t = read_at(r, len - 8, 8)?;
    if &t[4..8] != b"SEFT" {
        return None;
    }
    let size = u32::from_le_bytes(t[0..4].try_into().ok()?) as u64;
    let sefh = len.checked_sub(8 + size)?;
    let hd = read_at(r, sefh, 12)?;
    if hd.len() < 12 || &hd[0..4] != b"SEFH" {
        return None;
    }
    let count = u32::from_le_bytes(hd[8..12].try_into().ok()?).min(64) as usize;
    let dir = read_at(r, sefh + 12, count * 12)?;
    for e in dir.chunks_exact(12) {
        let off = u32::from_le_bytes(e[4..8].try_into().ok()?) as u64;
        let sz = u32::from_le_bytes(e[8..12].try_into().ok()?) as u64;
        let Some(data) = sefh.checked_sub(off) else { continue };
        let Some(bh) = read_at(r, data, 8) else { continue };
        if bh.len() < 8 {
            continue;
        }
        let nlen = u32::from_le_bytes(bh[4..8].try_into().ok()?) as u64;
        if nlen > 64 {
            continue;
        }
        if read_at(r, data + 8, nlen as usize).as_deref() != Some(b"MotionPhoto_Data".as_slice()) {
            continue;
        }
        let start = data + 8 + nlen;
        return at(r, "samsung", start, (data + sz).min(sefh));
    }
    None
}

/// HEIF: Video im Kasten „mpvd“ auf oberster Ebene
fn heif_mpvd<R: Read + Seek>(r: &mut R, len: u64) -> Option<Found> {
    let mut pos = 0u64;
    for _ in 0..64 {
        let h = read_at(r, pos, 16)?;
        if h.len() < 8 {
            return None;
        }
        let mut sz = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
        let mut hdr = 8;
        if sz == 1 && h.len() >= 16 {
            sz = u64::from_be_bytes(h[8..16].try_into().ok()?);
            hdr = 16;
        } else if sz == 0 {
            sz = len - pos;
        }
        if sz < hdr || pos + sz > len {
            return None;
        }
        if &h[4..8] == b"mpvd" {
            return at(r, "heic", pos + hdr, pos + sz);
        }
        pos += sz;
    }
    None
}

/// Notloesung, wenn die Metadaten ein Video ankuendigen, die Angaben aber nicht passen: erstes vollstaendiges MP4
/// hinter dem Bildanfang suchen (nur die letzten 64 MB)
fn scan<R: Read + Seek>(r: &mut R, len: u64) -> Option<Found> {
    let from = len.saturating_sub(64 << 20);
    let b = read_at(r, from, (len - from) as usize)?;
    let mut i = 4;
    while i + 4 <= b.len() {
        if &b[i..i + 4] == b"ftyp" && from + i as u64 >= 20 {
            let start = from + i as u64 - 4;
            if let Some(f) = at(r, "google", start, len) {
                return Some(f);
            }
        }
        i += 1;
    }
    None
}

fn detect_in<R: Read + Seek>(r: &mut R, len: u64) -> Option<Found> {
    let head = read_at(r, 0, 12)?;
    if head.len() < 12 {
        return None;
    }
    let mut hint = false;
    if head[0] == 0xFF && head[1] == 0xD8 {
        let x = jpeg_xmp(r);
        if !x.is_empty() {
            if let Some(n) = num(&RE_ITEM_A, &x).or_else(|| num(&RE_ITEM_B, &x)).or_else(|| num(&RE_ITEM_C, &x)) {
                if let Some(f) = len.checked_sub(n).and_then(|s| at(r, "google", s, len)) {
                    return Some(f);
                }
            }
            if let Some(n) = num(&RE_MICRO, &x) {
                if let Some(f) = len.checked_sub(n).and_then(|s| at(r, "mvimg", s, len)) {
                    return Some(f);
                }
            }
            hint = x.windows(11).any(|w| w == b"MotionPhoto") || x.windows(10).any(|w| w == b"MicroVideo");
        }
    } else if &head[4..8] == b"ftyp" {
        if let Some(f) = heif_mpvd(r, len) {
            return Some(f);
        }
    }
    if let Some(f) = samsung(r, len) {
        return Some(f);
    }
    if hint {
        return scan(r, len);
    }
    None
}

/// Eingebettetes Video in einer Datei (nur lesen)
pub fn detect(path: &Path) -> Option<Found> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    detect_in(&mut f, len)
}

/// Eingebettetes Video in Bytes (Bearbeiten: vor und nach einer Aenderung)
pub fn detect_bytes(b: &[u8]) -> Option<Found> {
    detect_in(&mut Cursor::new(b), b.len() as u64)
}

// ---------- Datenbank ----------
/// Stand eines Fotos fuer die Oberflaeche: Art (Info „Bewegtes Foto“) und ob abspielbar
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Info {
    pub kind: String,
    /// Live Photo: Nummer des MOV
    pub partner: Option<i64>,
}

pub fn info(c: &Connection, asset: i64) -> Result<Option<Info>> {
    Ok(c.query_row("SELECT kind, partner FROM motion WHERE asset_id=? AND kind IS NOT NULL", [asset], |r| Ok(Info { kind: r.get(0)?, partner: r.get(1)? }))
        .optional()?
        .filter(|i| i.kind != "live" || i.partner.is_some()))
}

/// Live Photo: das MOV zum Foto
pub fn partner(c: &Connection, asset: i64) -> Result<Option<i64>> {
    Ok(info(c, asset)?.filter(|i| i.kind == "live").and_then(|i| i.partner))
}

/// Hat eingebettete Bewegung (geht beim Neukodieren verloren)
pub fn embedded(c: &Connection, asset: i64) -> Result<bool> {
    Ok(info(c, asset)?.map(|i| i.kind != "live").unwrap_or(false))
}

fn set(c: &Connection, asset: i64, hash: &str, kind: Option<&str>, off: Option<u64>, len: Option<u64>, partner: Option<i64>) -> Result<()> {
    c.execute(
        "INSERT INTO motion(asset_id, hash, kind, off, len, partner) VALUES(?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(asset_id) DO UPDATE SET hash=excluded.hash, kind=excluded.kind, off=excluded.off, len=excluded.len, partner=excluded.partner",
        params![asset, hash, kind, off.map(|x| x as i64), len.map(|x| x as i64), partner],
    )?;
    Ok(())
}

/// Beim Einlesen: neue/geaenderte Fotos pruefen (eingebettet), danach Live-Photo-Paare neu bestimmen.
/// Antwort: Zahl der gepruefen Dateien.
pub fn scan_library(db: &Db, stop: &dyn Fn() -> bool) -> Result<usize> {
    let c = db.conn()?;
    let todo: Vec<(i64, String)> = {
        let mut s = c.prepare(
            "SELECT a.id, a.hash FROM asset a
             WHERE a.kind='photo' AND lower(COALESCE(a.ext,'')) IN ('jpg','jpeg','heic','heif')
               AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id)
               AND NOT EXISTS(SELECT 1 FROM motion m WHERE m.asset_id=a.id AND m.hash=a.hash)",
        )?;
        let v = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        v
    };
    let mut n = 0;
    for (id, hash) in todo {
        if stop() {
            break;
        }
        let Ok(p) = crate::library::asset_path(&c, id) else { continue };
        let f = detect(&p);
        set(&c, id, &hash, f.map(|f| f.kind), f.map(|f| f.off), f.map(|f| f.len), None)?;
        n += 1;
    }
    pair_live(&c)?;
    Ok(n)
}

/// Schneller Weg (index::quick): nur diese Assets pruefen, danach Live-Photo-Paare neu
pub fn scan_assets(c: &Connection, ids: &[i64]) -> Result<()> {
    for &id in ids {
        let row: Option<(String, String, String, bool)> = c
            .query_row(
                "SELECT a.kind, lower(COALESCE(a.ext,'')), a.hash, EXISTS(SELECT 1 FROM motion m WHERE m.asset_id=a.id AND m.hash=a.hash) FROM asset a WHERE a.id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((kind, ext, hash, done)) = row else { continue };
        if done || kind != "photo" || !matches!(ext.as_str(), "jpg" | "jpeg" | "heic" | "heif") {
            continue;
        }
        let Ok(p) = crate::library::asset_path(c, id) else { continue };
        let f = detect(&p);
        set(c, id, &hash, f.map(|f| f.kind), f.map(|f| f.off), f.map(|f| f.len), None)?;
    }
    pair_live(c)?;
    Ok(())
}

/// Live Photos: kurzes MOV mit gleichem Namen neben einem HEIC/JPG (ohne eigenes eingebettetes Video)
pub fn pair_live(c: &Connection) -> Result<usize> {
    let movs: Vec<(i64, i64, String)> = c
        .prepare(
            "SELECT f.asset_id, f.root_id, f.rel_path FROM file f JOIN asset a ON a.id=f.asset_id
             WHERE a.kind='video' AND lower(COALESCE(a.ext,''))='mov' AND COALESCE(a.duration_ms, 0) <= ?",
        )?
        .query_map([LIVE_MAX_MS], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let mut pairs: Vec<(i64, i64)> = Vec::new();
    let mut find = c.prepare_cached(
        "SELECT f.asset_id FROM file f JOIN asset a ON a.id=f.asset_id WHERE f.root_id=? AND f.rel_path=? AND a.kind='photo' LIMIT 1",
    )?;
    for (mov, root, rel) in movs {
        let Some(stem) = rel.rfind('.').map(|i| &rel[..i]) else { continue };
        for ext in ["HEIC", "heic", "JPG", "jpg", "JPEG", "jpeg", "HEIF", "heif"] {
            if let Some(photo) = find.query_row(params![root, format!("{stem}.{ext}")], |r| r.get::<_, i64>(0)).optional()? {
                pairs.push((photo, mov));
                break;
            }
        }
    }
    drop(find);
    let tx = c.unchecked_transaction()?;
    tx.execute("UPDATE motion SET kind=NULL, partner=NULL WHERE kind='live'", [])?;
    let mut n = 0;
    for (photo, mov) in pairs {
        let (hash, kind): (String, Option<String>) = tx.query_row(
            "SELECT a.hash, m.kind FROM asset a LEFT JOIN motion m ON m.asset_id=a.id AND m.hash=a.hash WHERE a.id=?",
            [photo],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if kind.is_some() {
            continue; // eingebettetes Video hat Vorrang
        }
        set(&tx, photo, &hash, Some("live"), None, None, Some(mov))?;
        n += 1;
    }
    tx.commit()?;
    Ok(n)
}

/// Video zum Abspielen: Live Photo = das MOV, sonst die Kopie im Cache (wird beim ersten Mal aus der Datei
/// gelesen). fetch: Original holen, wenn es hier nicht liegt (Handy: „Platz schaffen“, Original am PC/Server).
pub fn ensure(db: &Db, cache: &Cache, asset: i64, fetch: &dyn Fn() -> Result<Option<PathBuf>>) -> Result<PathBuf> {
    let c = db.conn()?;
    let row: Option<(String, Option<String>, Option<i64>, Option<i64>, Option<i64>)> = c
        .query_row("SELECT a.hash, m.kind, m.off, m.len, m.partner FROM asset a JOIN motion m ON m.asset_id=a.id WHERE a.id=?", [asset], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .optional()?;
    let Some((hash, Some(kind), off, len, partner)) = row else { bail!("kein bewegtes Foto") };
    if kind == "live" {
        let mov = partner.ok_or_else(|| anyhow!("Video zum Live Photo fehlt"))?;
        return crate::library::asset_path(&c, mov);
    }
    let dst = video_path(cache, &hash);
    if dst.is_file() {
        return Ok(dst);
    }
    let src = match crate::library::asset_path(&c, asset) {
        Ok(p) => p,
        Err(e) => fetch()?.ok_or(e)?,
    };
    // Stand pruefen: passt die Angabe nicht mehr (Datei inzwischen anders), neu suchen
    let mut f = File::open(&src)?;
    let flen = f.metadata()?.len();
    let found = match (off, len) {
        (Some(o), Some(l)) if mp4_len(&mut f, o as u64, flen) == Some(l as u64) => Found { kind: "", off: o as u64, len: l as u64 },
        _ => detect_in(&mut f, flen).ok_or_else(|| anyhow!("Video im Foto nicht gefunden"))?,
    };
    extract(&src, found.off, found.len, &dst)?;
    Ok(dst)
}

pub fn video_path(cache: &Cache, hash: &str) -> PathBuf {
    cache.root.join("motion").join(&hash[..2]).join(format!("{hash}.mp4"))
}

/// Stueck der Datei als eigene Datei (ueber eine Zwischendatei)
pub fn extract(src: &Path, off: u64, len: u64, dst: &Path) -> Result<()> {
    if let Some(d) = dst.parent() {
        std::fs::create_dir_all(d)?;
    }
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp = dst.with_extension(format!("{}-{}.tmp", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    {
        let mut f = File::open(src)?;
        f.seek(SeekFrom::Start(off))?;
        let mut out = File::create(&tmp)?;
        let n = std::io::copy(&mut f.take(len), &mut out)?;
        if n != len {
            drop(out);
            let _ = std::fs::remove_file(&tmp);
            bail!("Video unvollständig ({n} von {len} Bytes)");
        }
    }
    std::fs::rename(&tmp, dst)?;
    Ok(())
}

/// „Als Video speichern …“: Video als eigene Datei in den Ordner (MP4; Live Photo: das MOV). Antwort: Pfad
pub fn save_video(db: &Db, cache: &Cache, asset: i64, dir: &Path, fetch: &dyn Fn() -> Result<Option<PathBuf>>) -> Result<PathBuf> {
    let src = ensure(db, cache, asset, fetch)?;
    let c = db.conn()?;
    let name: String = c.query_row("SELECT COALESCE(name,'Foto') FROM asset WHERE id=?", [asset], |r| r.get(0))?;
    let stem = name.split('.').next().filter(|s| !s.is_empty()).unwrap_or("Foto").to_string();
    let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "mp4".into());
    let (dst, _) = crate::fsops::free_name(&src, dir, &format!("{stem}.{ext}"), &|_| false)?;
    let part = PathBuf::from(format!("{}.uf-part", dst.display()));
    std::fs::copy(&src, &part)?;
    if let Err(e) = crate::fsops::rename_noreplace(&part, &dst) {
        let _ = std::fs::remove_file(&part);
        return Err(e.into());
    }
    Ok(dst)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mp4(extra: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        for (t, body) in [(b"ftyp", b"isom\0\0\0\0isom".to_vec()), (b"moov", vec![0u8; 20]), (b"mdat", extra.to_vec())] {
            v.extend(((body.len() + 8) as u32).to_be_bytes());
            v.extend_from_slice(t);
            v.extend(body);
        }
        v
    }
    fn jpeg(xmp: Option<&str>) -> Vec<u8> {
        let mut v = vec![0xFF, 0xD8];
        if let Some(x) = xmp {
            let d = [XMP_NS, x.as_bytes()].concat();
            v.extend([0xFF, 0xE1]);
            v.extend(((d.len() + 2) as u16).to_be_bytes());
            v.extend(d);
        }
        v.extend([0xFF, 0xDA, 0, 2, 1, 2, 3, 0xFF, 0xD9]);
        v
    }

    #[test]
    fn google_mvimg_samsung_and_plain() {
        let vid = mp4(b"bewegung");
        let g = format!(r#"<rdf:Description GCamera:MotionPhoto="1"><Container:Item Item:Mime="video/mp4" Item:Semantic="MotionPhoto" Item:Length="{}" Item:Padding="0"/>"#, vid.len());
        let mut b = jpeg(Some(&g));
        let off = b.len() as u64;
        b.extend(&vid);
        assert_eq!(detect_bytes(&b), Some(Found { kind: "google", off, len: vid.len() as u64 }));
        // Reihenfolge der Angaben andersherum
        let g2 = format!(r#"<Container:Item Item:Length="{}" Item:Semantic="MotionPhoto"/>"#, vid.len());
        let mut b2 = jpeg(Some(&g2));
        b2.extend(&vid);
        assert_eq!(detect_bytes(&b2).map(|f| f.kind), Some("google"));
        // MVIMG
        let mut m = jpeg(Some(&format!(r#"GCamera:MicroVideo="1" GCamera:MicroVideoOffset="{}""#, vid.len())));
        let moff = m.len() as u64;
        m.extend(&vid);
        assert_eq!(detect_bytes(&m), Some(Found { kind: "mvimg", off: moff, len: vid.len() as u64 }));
        // Samsung: Block (Kopf, Name, Video), SEFH mit Verzeichnis, Groesse, SEFT
        let mut s = jpeg(None);
        let data = s.len() as u64;
        s.extend([0, 0, 0x30, 0x0A]);
        s.extend(16u32.to_le_bytes());
        s.extend(b"MotionPhoto_Data");
        let voff = s.len() as u64;
        s.extend(&vid);
        let sefh = s.len() as u64;
        s.extend(b"SEFH");
        s.extend(106u32.to_le_bytes());
        s.extend(1u32.to_le_bytes());
        s.extend([0, 0, 0x30, 0x0A]);
        s.extend(((sefh - data) as u32).to_le_bytes());
        s.extend(((8 + 16 + vid.len()) as u32).to_le_bytes());
        let size = (s.len() as u64 - sefh) as u32;
        s.extend(size.to_le_bytes());
        s.extend(b"SEFT");
        assert_eq!(detect_bytes(&s), Some(Found { kind: "samsung", off: voff, len: vid.len() as u64 }));
        // gewoehnliches JPEG, auch mit angehaengtem Muell ohne Hinweis
        let mut p = jpeg(Some("<x>hdrgm</x>"));
        assert_eq!(detect_bytes(&p), None);
        p.extend(b"\0\0\0\x10ftypXXXXjunkjunk");
        assert_eq!(detect_bytes(&p), None);
        // Angabe falsch, aber Video angekuendigt: Suche findet es
        let mut w = jpeg(Some(r#"GCamera:MotionPhoto="1" Item:Semantic="MotionPhoto" Item:Length="5""#));
        let woff = w.len() as u64;
        w.extend(&vid);
        assert_eq!(detect_bytes(&w).map(|f| (f.off, f.len)), Some((woff, vid.len() as u64)));
    }

    #[test]
    fn heic_mpvd() {
        let vid = mp4(b"x");
        let mut b = Vec::new();
        b.extend(20u32.to_be_bytes());
        b.extend(b"ftypheic\0\0\0\0heic");
        b.extend(12u32.to_be_bytes());
        b.extend(b"meta\0\0\0\0");
        let off = b.len() as u64 + 8;
        b.extend(((vid.len() + 8) as u32).to_be_bytes());
        b.extend(b"mpvd");
        b.extend(&vid);
        assert_eq!(detect_bytes(&b), Some(Found { kind: "heic", off, len: vid.len() as u64 }));
    }
}
