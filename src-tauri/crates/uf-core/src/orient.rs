// Ausrichtung und Metadaten direkt in den Dateiformaten aendern – ohne die Bilddaten neu zu kodieren:
//   JPEG/TIFF/DNG/WebP: EXIF-Ausrichtung (fehlt sie, wird sie ergaenzt), HEIC/AVIF: „irot“-Eigenschaft,
//   Videos: Drehmatrix im „tkhd“. PNG/BMP sind verlustfrei: dort werden die Bildpunkte gedreht, die
//   Metadaten-Bloecke (EXIF, Farbprofil, Texte) bleiben erhalten.
// Dazu ein kleiner EXIF-Schreiber fuer Ausschnitte aus Formaten, deren EXIF nicht einfach mitkopiert werden kann.
use crate::meta::Meta;
use anyhow::{anyhow, bail, Result};
use image::DynamicImage;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Aenderung an einer Datei: wenige Bytes an Ort und Stelle oder die ganze Datei neu
pub enum Change {
    Patch(Vec<(u64, Vec<u8>)>),
    Rewrite(Vec<u8>),
}

fn bad() -> anyhow::Error {
    anyhow!("Datei hat eine unerwartete Struktur")
}

// ---------- TIFF-Block (EXIF) ----------
pub(crate) fn rd16(b: &[u8], p: usize, le: bool) -> Option<u16> {
    let x: [u8; 2] = b.get(p..p + 2)?.try_into().ok()?;
    Some(if le { u16::from_le_bytes(x) } else { u16::from_be_bytes(x) })
}
pub(crate) fn rd32(b: &[u8], p: usize, le: bool) -> Option<u32> {
    let x: [u8; 4] = b.get(p..p + 4)?.try_into().ok()?;
    Some(if le { u32::from_le_bytes(x) } else { u32::from_be_bytes(x) })
}
fn b16(v: u16, le: bool) -> [u8; 2] {
    if le { v.to_le_bytes() } else { v.to_be_bytes() }
}
fn b32(v: u32, le: bool) -> [u8; 4] {
    if le { v.to_le_bytes() } else { v.to_be_bytes() }
}
pub(crate) fn tiff_le(t: &[u8]) -> Option<bool> {
    let le = match t.get(0..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    // 42 = TIFF, 0x55 = Panasonic RW2, 0x4f52 = Olympus ORF
    matches!(rd16(t, 2, le)?, 42 | 0x55 | 0x4f52).then_some(le)
}
/// Position des Ausrichtungs-Werts im IFD0, Wert, little endian
pub fn tiff_orient_pos(t: &[u8]) -> Option<(usize, u16, bool)> {
    let le = tiff_le(t)?;
    let ifd = rd32(t, 4, le)? as usize;
    let n = rd16(t, ifd, le)? as usize;
    (0..n).find_map(|i| {
        let e = ifd + 2 + i * 12;
        (rd16(t, e, le)? == 0x0112 && rd16(t, e + 2, le)? == 3).then(|| Some((e + 8, rd16(t, e + 8, le)?, le)))?
    })
}
pub fn tiff_orient(t: &[u8]) -> Option<u16> {
    tiff_orient_pos(t).map(|x| x.1)
}
/// Ausrichtung setzen: vorhandenen Eintrag ueberschreiben, sonst das IFD0 samt neuem Eintrag ans Ende kopieren
/// (alle anderen Daten bleiben, wo sie sind – Verweise darauf, auch in MakerNotes, stimmen weiter)
pub fn tiff_set_orient(t: &mut Vec<u8>, v: u16) -> Result<()> {
    if let Some((p, _, le)) = tiff_orient_pos(t) {
        t[p..p + 2].copy_from_slice(&b16(v, le));
        return Ok(());
    }
    let le = tiff_le(t).ok_or_else(bad)?;
    let ifd = rd32(t, 4, le).ok_or_else(bad)? as usize;
    let n = rd16(t, ifd, le).ok_or_else(bad)? as usize;
    let end = ifd + 2 + n * 12;
    let next: [u8; 4] = t.get(end..end + 4).ok_or_else(bad)?.try_into()?;
    let mut ents: Vec<[u8; 12]> = (0..n).map(|i| t[ifd + 2 + i * 12..ifd + 14 + i * 12].try_into().unwrap()).collect();
    let mut e = [0u8; 12];
    e[0..2].copy_from_slice(&b16(0x0112, le));
    e[2..4].copy_from_slice(&b16(3, le));
    e[4..8].copy_from_slice(&b32(1, le));
    e[8..10].copy_from_slice(&b16(v, le));
    ents.push(e);
    ents.sort_by_key(|x| rd16(x, 0, le).unwrap_or(0));
    if t.len() % 2 == 1 {
        t.push(0);
    }
    let pos = u32::try_from(t.len())?;
    t.extend_from_slice(&b16(ents.len() as u16, le));
    for e in &ents {
        t.extend_from_slice(e);
    }
    t.extend_from_slice(&next);
    t[4..8].copy_from_slice(&b32(pos, le));
    Ok(())
}
/// TIFF-Block nur mit der Ausrichtung
pub fn tiff_minimal(v: u16) -> Vec<u8> {
    let mut t = b"II*\0\x08\0\0\0\x01\0".to_vec();
    t.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0]);
    t.extend_from_slice(&v.to_le_bytes());
    t.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    t
}

// ---------- EXIF schreiben (fuer Ausschnitte aus HEIC, WebP, TIFF …) ----------
struct Ent {
    tag: u16,
    typ: u16,
    count: u32,
    data: Vec<u8>,
}
fn ascii(tag: u16, s: &str) -> Ent {
    let mut d = s.as_bytes().to_vec();
    d.push(0);
    Ent { tag, typ: 2, count: d.len() as u32, data: d }
}
fn rationals(tag: u16, v: &[(u32, u32)]) -> Ent {
    let data = v.iter().flat_map(|(a, b)| a.to_le_bytes().into_iter().chain(b.to_le_bytes())).collect();
    Ent { tag, typ: 5, count: v.len() as u32, data }
}
/// IFD an Position base schreiben (Werte > 4 Bytes direkt dahinter); liefert die Bytes
fn ifd_bytes(base: usize, ents: &mut [Ent], next: u32) -> Vec<u8> {
    ents.sort_by_key(|e| e.tag);
    let head = 2 + ents.len() * 12 + 4;
    let mut out = (ents.len() as u16).to_le_bytes().to_vec();
    let mut extra = Vec::new();
    for e in ents.iter() {
        out.extend_from_slice(&e.tag.to_le_bytes());
        out.extend_from_slice(&e.typ.to_le_bytes());
        out.extend_from_slice(&e.count.to_le_bytes());
        if e.data.len() <= 4 {
            let mut v = e.data.clone();
            v.resize(4, 0);
            out.extend_from_slice(&v);
        } else {
            let off = (base + head + extra.len()) as u32;
            out.extend_from_slice(&off.to_le_bytes());
            extra.extend_from_slice(&e.data);
            if extra.len() % 2 == 1 {
                extra.push(0);
            }
        }
    }
    out.extend_from_slice(&next.to_le_bytes());
    out.extend_from_slice(&extra);
    out
}
fn dms(v: f64) -> [(u32, u32); 3] {
    let v = v.abs();
    let d = v.floor();
    let m = ((v - d) * 60.0).floor();
    let s = ((v - d) * 60.0 - m) * 60.0;
    [(d as u32, 1), (m as u32, 1), ((s * 10000.0).round() as u32, 10000)]
}
/// EXIF (TIFF-Block) aus den gelesenen Metadaten: Datum, Kamera, Ort, Ausrichtung 1
pub fn exif_from_meta(m: &Meta) -> Vec<u8> {
    let date = m.meta_date.and_then(|ms| chrono::DateTime::from_timestamp_millis(ms)).map(|t| t.with_timezone(&chrono::Local).format("%Y:%m:%d %H:%M:%S").to_string());
    let mut ifd0 = vec![Ent { tag: 0x0112, typ: 3, count: 1, data: 1u16.to_le_bytes().to_vec() }];
    if let Some(s) = &m.make {
        ifd0.push(ascii(0x010F, s));
    }
    if let Some(s) = &m.model {
        ifd0.push(ascii(0x0110, s));
    }
    if let Some(d) = &date {
        ifd0.push(ascii(0x0132, d));
    }
    let mut exif = Vec::new();
    if let Some(d) = &date {
        exif.push(ascii(0x9003, d));
        exif.push(ascii(0x9004, d));
    }
    let mut gps = Vec::new();
    if let (Some(a), Some(o)) = (m.lat, m.lon) {
        gps.push(Ent { tag: 0, typ: 1, count: 4, data: vec![2, 3, 0, 0] });
        gps.push(ascii(1, if a < 0.0 { "S" } else { "N" }));
        gps.push(rationals(2, &dms(a)));
        gps.push(ascii(3, if o < 0.0 { "W" } else { "E" }));
        gps.push(rationals(4, &dms(o)));
    }
    // Groessen vorab bestimmen: IFD0 mit Zeigern, dann ExifIFD, dann GPS
    let n0 = ifd0.len() + usize::from(!exif.is_empty()) + usize::from(!gps.is_empty());
    let size = |ents: &[Ent], n: usize| 2 + n * 12 + 4 + ents.iter().filter(|e| e.data.len() > 4).map(|e| (e.data.len() + 1) & !1).sum::<usize>();
    let p0 = 8;
    let pe = p0 + size(&ifd0, n0);
    let pg = pe + if exif.is_empty() { 0 } else { size(&exif, exif.len()) };
    if !exif.is_empty() {
        ifd0.push(Ent { tag: 0x8769, typ: 4, count: 1, data: (pe as u32).to_le_bytes().to_vec() });
    }
    if !gps.is_empty() {
        ifd0.push(Ent { tag: 0x8825, typ: 4, count: 1, data: (pg as u32).to_le_bytes().to_vec() });
    }
    let mut t = b"II*\0\x08\0\0\0".to_vec();
    t.extend(ifd_bytes(p0, &mut ifd0, 0));
    if !exif.is_empty() {
        t.extend(ifd_bytes(pe, &mut exif, 0));
    }
    if !gps.is_empty() {
        t.extend(ifd_bytes(pg, &mut gps, 0));
    }
    t
}

// ---------- JPEG ----------
pub(crate) struct Seg {
    pub marker: u8,
    pub start: usize,
    pub data: usize,
    pub end: usize,
}
/// Segmente vor den Bilddaten (bis SOS)
pub(crate) fn jpeg_segments(buf: &[u8]) -> Vec<Seg> {
    let mut v = Vec::new();
    if buf.len() < 4 || buf[0] != 0xFF || buf[1] != 0xD8 {
        return v;
    }
    let mut p = 2;
    while p + 4 <= buf.len() && buf[p] == 0xFF {
        let m = buf[p + 1];
        if m == 0xFF {
            p += 1;
            continue;
        }
        if m == 0xD8 || (0xD0..=0xD7).contains(&m) || m == 0x01 {
            p += 2;
            continue;
        }
        let len = u16::from_be_bytes([buf[p + 2], buf[p + 3]]) as usize;
        if len < 2 || p + 2 + len > buf.len() {
            break;
        }
        v.push(Seg { marker: m, start: p, data: p + 4, end: p + 2 + len });
        if m == 0xDA {
            break;
        }
        p += 2 + len;
    }
    v
}
pub(crate) fn jpeg_exif(buf: &[u8]) -> Option<Seg> {
    jpeg_segments(buf).into_iter().find(|s| s.marker == 0xE1 && buf[s.data..s.end].starts_with(b"Exif\0\0"))
}
pub fn jpeg_orient(buf: &[u8]) -> Option<u16> {
    let s = jpeg_exif(buf)?;
    tiff_orient(&buf[s.data + 6..s.end])
}
fn app1(tiff: &[u8]) -> Result<Vec<u8>> {
    let len = tiff.len() + 8;
    if len > 0xFFFF {
        bail!("EXIF-Block zu gross");
    }
    let mut v = vec![0xFF, 0xE1];
    v.extend_from_slice(&(len as u16).to_be_bytes());
    v.extend_from_slice(b"Exif\0\0");
    v.extend_from_slice(tiff);
    Ok(v)
}
/// Ausrichtung setzen (vorhandene Angabe: 2 Bytes an Ort und Stelle)
pub fn jpeg_set_orient(buf: &[u8], v: u16) -> Result<Change> {
    match jpeg_exif(buf) {
        Some(s) => {
            let t = &buf[s.data + 6..s.end];
            if let Some((p, _, le)) = tiff_orient_pos(t) {
                return Ok(Change::Patch(vec![((s.data + 6 + p) as u64, b16(v, le).to_vec())]));
            }
            let mut t = t.to_vec();
            tiff_set_orient(&mut t, v)?;
            let mut out = buf[..s.start].to_vec();
            out.extend(app1(&t)?);
            out.extend_from_slice(&buf[s.end..]);
            Ok(Change::Rewrite(out))
        }
        None => {
            // ohne EXIF: neuen Block nach SOI (bzw. nach dem JFIF-Kopf) einfuegen
            let segs = jpeg_segments(buf);
            if segs.is_empty() {
                bail!("kein JPEG");
            }
            let at = segs.first().filter(|s| s.marker == 0xE0).map(|s| s.end).unwrap_or(2);
            let mut out = buf[..at].to_vec();
            out.extend(app1(&tiff_minimal(v))?);
            out.extend_from_slice(&buf[at..]);
            Ok(Change::Rewrite(out))
        }
    }
}
/// JPEG mit EXIF (als erstes Segment, JFIF-Kopf des Kodierers entfaellt)
pub fn jpeg_with_exif(enc: &[u8], tiff: &[u8], extra: &[u8]) -> Result<Vec<u8>> {
    let segs = jpeg_segments(enc);
    let skip = segs.first().filter(|s| s.marker == 0xE0).map(|s| s.end).unwrap_or(2);
    let mut out = enc[..2].to_vec();
    out.extend(app1(tiff)?);
    out.extend_from_slice(extra);
    out.extend_from_slice(&enc[skip..]);
    Ok(out)
}

// ---------- TIFF-Dateien (TIFF, DNG): die ganze Datei ist ein TIFF-Block ----------
pub fn tiff_file_set_orient(buf: &[u8], v: u16) -> Result<Change> {
    if let Some((p, _, le)) = tiff_orient_pos(buf) {
        return Ok(Change::Patch(vec![(p as u64, b16(v, le).to_vec())]));
    }
    let mut t = buf.to_vec();
    tiff_set_orient(&mut t, v)?;
    Ok(Change::Rewrite(t))
}

// ---------- PNG ----------
fn crc32(data: &[&[u8]]) -> u32 {
    static T: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let t = T.get_or_init(|| {
        let mut t = [0u32; 256];
        for (n, x) in t.iter_mut().enumerate() {
            let mut c = n as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB88320 ^ (c >> 1) } else { c >> 1 };
            }
            *x = c;
        }
        t
    });
    let mut c = 0xFFFF_FFFFu32;
    for d in data {
        for &b in *d {
            c = t[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
        }
    }
    c ^ 0xFFFF_FFFF
}
/// (Typ, Daten) aller Bloecke
fn png_chunks(b: &[u8]) -> Result<Vec<([u8; 4], Vec<u8>)>> {
    if !b.starts_with(b"\x89PNG\r\n\x1a\n") {
        bail!("kein PNG");
    }
    let mut v = Vec::new();
    let mut p = 8;
    while p + 12 <= b.len() {
        let len = u32::from_be_bytes(b[p..p + 4].try_into()?) as usize;
        let typ: [u8; 4] = b[p + 4..p + 8].try_into()?;
        let d = b.get(p + 8..p + 8 + len).ok_or_else(bad)?.to_vec();
        v.push((typ, d));
        p += 12 + len;
        if &typ == b"IEND" {
            break;
        }
    }
    Ok(v)
}
fn png_join(chunks: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (t, d) in chunks {
        out.extend_from_slice(&(d.len() as u32).to_be_bytes());
        out.extend_from_slice(t);
        out.extend_from_slice(d);
        out.extend_from_slice(&crc32(&[t, d]).to_be_bytes());
    }
    out
}
pub fn png_orient(b: &[u8]) -> Option<u16> {
    let c = png_chunks(b).ok()?;
    let d = &c.iter().find(|(t, _)| t == b"eXIf")?.1;
    tiff_orient(d.strip_prefix(b"Exif\0\0").unwrap_or(d))
}
/// Neues PNG aus einem Bild, mit den Metadaten-Bloecken des Originals (EXIF mit Ausrichtung 1).
/// swap: Breite und Hoehe getauscht (Pixeldichte pHYs mittauschen)
pub fn png_rebuild(orig: &[u8], img: &DynamicImage, swap: bool) -> Result<Vec<u8>> {
    let old = png_chunks(orig)?;
    if old.iter().any(|(t, _)| t == b"acTL") {
        bail!("Animierte PNG-Dateien lassen sich nicht bearbeiten");
    }
    let mut enc = Vec::new();
    img.write_with_encoder(image::codecs::png::PngEncoder::new_with_quality(&mut enc, image::codecs::png::CompressionType::Best, image::codecs::png::FilterType::Adaptive))?;
    let new = png_chunks(&enc)?;
    // Bloecke, die zu den alten Bilddaten gehoeren, fallen weg
    let drop: [&[u8; 4]; 9] = [b"IHDR", b"IDAT", b"IEND", b"PLTE", b"tRNS", b"sBIT", b"bKGD", b"hIST", b"sPLT"];
    let first_idat = old.iter().position(|(t, _)| t == b"IDAT").unwrap_or(old.len());
    let keep = |(t, d): &([u8; 4], Vec<u8>)| -> Option<([u8; 4], Vec<u8>)> {
        if drop.iter().any(|x| *x == t) {
            return None;
        }
        let mut d = d.clone();
        if t == b"eXIf" {
            let off = if d.starts_with(b"Exif\0\0") { 6 } else { 0 };
            let mut tf = d[off..].to_vec();
            if tiff_orient_pos(&tf).is_some() {
                tiff_set_orient(&mut tf, 1).ok()?;
            }
            d.truncate(off);
            d.extend(tf);
        }
        if t == b"pHYs" && swap && d.len() == 9 {
            let (x, y) = (d[0..4].to_vec(), d[4..8].to_vec());
            d[0..4].copy_from_slice(&y);
            d[4..8].copy_from_slice(&x);
        }
        Some((*t, d))
    };
    let before: Vec<_> = old[..first_idat].iter().filter_map(keep).collect();
    let after: Vec<_> = old.get(first_idat + 1..).unwrap_or(&[]).iter().filter_map(keep).collect();
    let mut out = vec![new.iter().find(|(t, _)| t == b"IHDR").cloned().ok_or_else(bad)?];
    out.extend(before);
    out.extend(new.iter().filter(|(t, _)| t == b"IDAT").cloned());
    out.extend(after);
    out.push((*b"IEND", Vec::new()));
    Ok(png_join(&out))
}

// ---------- WebP (RIFF) ----------
fn riff_chunks(b: &[u8]) -> Result<Vec<([u8; 4], Vec<u8>)>> {
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WEBP" {
        bail!("kein WebP");
    }
    let mut v = Vec::new();
    let mut p = 12;
    while p + 8 <= b.len() {
        let typ: [u8; 4] = b[p..p + 4].try_into()?;
        let len = u32::from_le_bytes(b[p + 4..p + 8].try_into()?) as usize;
        v.push((typ, b.get(p + 8..p + 8 + len).ok_or_else(bad)?.to_vec()));
        p += 8 + len + (len & 1);
    }
    Ok(v)
}
fn riff_join(chunks: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut body = b"WEBP".to_vec();
    for (t, d) in chunks {
        body.extend_from_slice(t);
        body.extend_from_slice(&(d.len() as u32).to_le_bytes());
        body.extend_from_slice(d);
        if d.len() % 2 == 1 {
            body.push(0);
        }
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}
fn webp_exif_tiff(d: &[u8]) -> &[u8] {
    d.strip_prefix(b"Exif\0\0").unwrap_or(d)
}
pub fn webp_orient(b: &[u8]) -> Option<u16> {
    let c = riff_chunks(b).ok()?;
    tiff_orient(webp_exif_tiff(&c.iter().find(|(t, _)| t == b"EXIF")?.1))
}
pub fn webp_set_orient(b: &[u8], v: u16) -> Result<Change> {
    let mut c = riff_chunks(b)?;
    if let Some(i) = c.iter().position(|(t, _)| t == b"EXIF") {
        let d = &c[i].1;
        let off = d.len() - webp_exif_tiff(d).len();
        let mut tf = d[off..].to_vec();
        tiff_set_orient(&mut tf, v)?;
        let mut nd = d[..off].to_vec();
        nd.extend(tf);
        c[i].1 = nd;
        return Ok(Change::Rewrite(riff_join(&c)));
    }
    // ohne EXIF: erweitertes Format (VP8X) noetig
    if !c.iter().any(|(t, _)| t == b"VP8X") {
        let (w, h, alpha) = if let Some((_, d)) = c.iter().find(|(t, _)| t == b"VP8 ") {
            if d.len() < 10 || d[3..6] != [0x9d, 0x01, 0x2a] {
                return Err(bad());
            }
            ((u16::from_le_bytes([d[6], d[7]]) & 0x3fff) as u32, (u16::from_le_bytes([d[8], d[9]]) & 0x3fff) as u32, false)
        } else if let Some((_, d)) = c.iter().find(|(t, _)| t == b"VP8L") {
            if d.len() < 5 || d[0] != 0x2f {
                return Err(bad());
            }
            let bits = u32::from_le_bytes(d[1..5].try_into()?);
            ((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1, (bits >> 28) & 1 == 1)
        } else {
            return Err(bad());
        };
        let mut x = vec![if alpha { 0x10 } else { 0 }, 0, 0, 0];
        x.extend_from_slice(&(w - 1).to_le_bytes()[..3]);
        x.extend_from_slice(&(h - 1).to_le_bytes()[..3]);
        c.insert(0, (*b"VP8X", x));
    }
    c[0].1[0] |= 0x08;
    let at = c.iter().position(|(t, _)| t == b"XMP ").unwrap_or(c.len());
    c.insert(at, (*b"EXIF", tiff_minimal(v)));
    Ok(Change::Rewrite(riff_join(&c)))
}

// ---------- HEIF (HEIC, AVIF): Eigenschaft „irot“ ----------
#[derive(Clone, Copy, Debug)]
struct Bx {
    typ: [u8; 4],
    start: usize,
    /// Kopflaenge (8 oder 16)
    hdr: usize,
    end: usize,
}
fn boxes(b: &[u8], from: usize, to: usize) -> Vec<Bx> {
    let mut v = Vec::new();
    let mut p = from;
    while p + 8 <= to {
        let sz = u32::from_be_bytes(b[p..p + 4].try_into().unwrap()) as usize;
        let typ: [u8; 4] = b[p + 4..p + 8].try_into().unwrap();
        let (len, hdr) = match sz {
            1 if p + 16 <= to => (u64::from_be_bytes(b[p + 8..p + 16].try_into().unwrap()) as usize, 16),
            0 => (to - p, 8),
            n => (n, 8),
        };
        if len < hdr || p + len > to {
            break;
        }
        v.push(Bx { typ, start: p, hdr, end: p + len });
        p += len;
    }
    v
}
fn child(b: &[u8], parent: &Bx, typ: &[u8; 4], full: bool) -> Option<Bx> {
    let from = parent.start + parent.hdr + if full { 4 } else { 0 };
    boxes(b, from, parent.end).into_iter().find(|x| &x.typ == typ)
}
fn be(b: &[u8], p: usize, n: usize) -> Option<u64> {
    let s = b.get(p..p + n)?;
    Some(s.iter().fold(0u64, |a, &x| (a << 8) | x as u64))
}
fn put_be(b: &mut [u8], p: usize, n: usize, v: u64) {
    for i in 0..n {
        b[p + i] = (v >> (8 * (n - 1 - i))) as u8;
    }
}
struct Heif {
    meta: Bx,
    iprp: Bx,
    ipco: Bx,
    ipma: Bx,
    props: Vec<Bx>,
    primary: u32,
}
fn heif_parse(b: &[u8]) -> Result<Heif> {
    let top = boxes(b, 0, b.len());
    let meta = *top.iter().find(|x| &x.typ == b"meta").ok_or_else(bad)?;
    let pitm = child(b, &meta, b"pitm", true).ok_or_else(bad)?;
    let pv = b[pitm.start + pitm.hdr];
    let primary = be(b, pitm.start + pitm.hdr + 4, if pv == 0 { 2 } else { 4 }).ok_or_else(bad)? as u32;
    let iprp = child(b, &meta, b"iprp", true).ok_or_else(bad)?;
    let ipco = child(b, &iprp, b"ipco", false).ok_or_else(bad)?;
    let ipma = child(b, &iprp, b"ipma", false).ok_or_else(bad)?;
    let props = boxes(b, ipco.start + ipco.hdr, ipco.end);
    Ok(Heif { meta, iprp, ipco, ipma, props, primary })
}
/// Eintrag des Hauptbilds im ipma: (Position der Anzahl, Anzahl, Position nach dem letzten Verweis, Verweise (Index, Position, Breite))
#[allow(clippy::type_complexity)]
fn ipma_primary(b: &[u8], h: &Heif) -> Option<(usize, u8, usize, Vec<(usize, usize, usize)>)> {
    let p0 = h.ipma.start + h.ipma.hdr;
    let ver = b[p0];
    let wide = b[p0 + 3] & 1 == 1;
    let n = be(b, p0 + 4, 4)?;
    let mut p = p0 + 8;
    for _ in 0..n {
        let id = be(b, p, if ver < 1 { 2 } else { 4 })? as u32;
        p += if ver < 1 { 2 } else { 4 };
        let cnt_pos = p;
        let cnt = b[p];
        p += 1;
        let mut refs = Vec::new();
        for _ in 0..cnt {
            let w = if wide { 2 } else { 1 };
            let v = be(b, p, w)? as usize;
            refs.push((v & if wide { 0x7fff } else { 0x7f }, p, w));
            p += w;
        }
        if id == h.primary {
            return Some((cnt_pos, cnt, p, refs));
        }
    }
    None
}
/// gespeicherte Groesse des Hauptbilds („ispe“, vor der Drehung)
pub fn heif_ispe(b: &[u8]) -> Option<(u32, u32)> {
    let h = heif_parse(b).ok()?;
    let (_, _, _, refs) = ipma_primary(b, &h)?;
    refs.iter().find_map(|(i, _, _)| {
        let x = h.props.get(i.checked_sub(1)?).filter(|x| &x.typ == b"ispe")?;
        let p = x.start + x.hdr + 4;
        Some((be(b, p, 4)? as u32, be(b, p + 4, 4)? as u32))
    })
}
pub fn heif_rotation(b: &[u8]) -> Option<u8> {
    let h = heif_parse(b).ok()?;
    let (_, _, _, refs) = ipma_primary(b, &h)?;
    refs.iter().find_map(|(i, _, _)| h.props.get(i.checked_sub(1)?).filter(|x| &x.typ == b"irot").map(|x| b[x.start + x.hdr] & 3))
}
/// Um 90° drehen: irot anpassen bzw. einfuegen (irot = Vielfache von 90° gegen den Uhrzeigersinn)
pub fn heif_rotate(b: &[u8], cw: bool) -> Result<Change> {
    let h = heif_parse(b)?;
    let turn = |a: u8| if cw { (a + 3) % 4 } else { (a + 1) % 4 };
    let prim = ipma_primary(b, &h);
    if let Some((_, _, _, refs)) = &prim {
        for (i, _, _) in refs {
            if let Some(x) = i.checked_sub(1).and_then(|i| h.props.get(i)).filter(|x| &x.typ == b"irot") {
                let p = x.start + x.hdr;
                return Ok(Change::Patch(vec![(p as u64, vec![(b[p] & !3) | turn(b[p] & 3)])]));
            }
        }
    }
    // einfuegen: irot-Box ans Ende von ipco, Verweis beim Hauptbild (als „wesentlich“ markiert)
    let p0 = h.ipma.start + h.ipma.hdr;
    let ver = b[p0];
    let wide = b[p0 + 3] & 1 == 1;
    let idx = h.props.len() + 1;
    if idx > if wide { 0x7fff } else { 0x7f } {
        bail!("zu viele Eigenschaften");
    }
    let irot = vec![0, 0, 0, 9, b'i', b'r', b'o', b't', turn(0)];
    let assoc: Vec<u8> = if wide { (0x8000u16 | idx as u16).to_be_bytes().to_vec() } else { vec![0x80 | idx as u8] };
    let (ins2, add2): (usize, Vec<u8>) = match &prim {
        Some((_, _, after, _)) => (*after, assoc.clone()),
        None => {
            let mut e = if ver < 1 { (h.primary as u16).to_be_bytes().to_vec() } else { h.primary.to_be_bytes().to_vec() };
            e.push(1);
            e.extend_from_slice(&assoc);
            (h.ipma.end, e)
        }
    };
    let d1 = irot.len();
    let d2 = add2.len();
    let delta = (d1 + d2) as u64;
    let mut v = b.to_vec();
    // Groessen der Boxen und Zaehler (an den alten Positionen)
    let grow = |v: &mut Vec<u8>, x: &Bx, by: u64| -> Result<()> {
        if x.hdr == 16 {
            let s = be(v, x.start + 8, 8).ok_or_else(bad)?;
            put_be(v, x.start + 8, 8, s + by);
        } else {
            let s = be(v, x.start, 4).ok_or_else(bad)?;
            if s == 0 {
                return Ok(());
            }
            put_be(v, x.start, 4, u32::try_from(s + by)? as u64);
        }
        Ok(())
    };
    grow(&mut v, &h.meta, delta)?;
    grow(&mut v, &h.iprp, delta)?;
    grow(&mut v, &h.ipco, d1 as u64)?;
    grow(&mut v, &h.ipma, d2 as u64)?;
    match &prim {
        Some((cnt_pos, cnt, _, _)) => v[*cnt_pos] = cnt.checked_add(1).ok_or_else(bad)?,
        None => {
            let n = be(&v, p0 + 4, 4).ok_or_else(bad)?;
            put_be(&mut v, p0 + 4, 4, n + 1);
        }
    }
    // Dateipositionen der Bilddaten (iloc, Bauart 0) hinter der Einfuegestelle verschieben
    let at = h.ipco.end;
    let iloc = child(b, &h.meta, b"iloc", true).ok_or_else(bad)?;
    iloc_shift(&mut v, &iloc, at as u64, delta)?;
    // einfuegen (hintere Stelle zuerst)
    v.splice(ins2..ins2, add2);
    v.splice(at..at, irot);
    Ok(Change::Rewrite(v))
}
fn iloc_shift(v: &mut [u8], iloc: &Bx, at: u64, delta: u64) -> Result<()> {
    let p0 = iloc.start + iloc.hdr;
    let ver = v[p0];
    let mut p = p0 + 4;
    let (os, ls) = ((v[p] >> 4) as usize, (v[p] & 15) as usize);
    let (bs, is) = ((v[p + 1] >> 4) as usize, if ver >= 1 { (v[p + 1] & 15) as usize } else { 0 });
    p += 2;
    let n = if ver < 2 { be(v, p, 2) } else { be(v, p, 4) }.ok_or_else(bad)?;
    p += if ver < 2 { 2 } else { 4 };
    for _ in 0..n {
        p += if ver < 2 { 2 } else { 4 };
        let method = if ver >= 1 {
            let m = be(v, p, 2).ok_or_else(bad)? & 15;
            p += 2;
            m
        } else {
            0
        };
        p += 2; // data_reference_index
        let base_pos = p;
        let base = if bs > 0 { be(v, p, bs).ok_or_else(bad)? } else { 0 };
        p += bs;
        let ext = be(v, p, 2).ok_or_else(bad)?;
        p += 2;
        let mut shift_base = false;
        for _ in 0..ext {
            p += is;
            let off = if os > 0 { be(v, p, os).ok_or_else(bad)? } else { 0 };
            if method == 0 && base + off >= at {
                if bs > 0 && base > 0 {
                    shift_base = true;
                } else if os > 0 {
                    put_be(v, p, os, off + delta);
                } else {
                    bail!("Bilddaten ohne Position");
                }
            }
            p += os + ls;
        }
        if shift_base {
            put_be(v, base_pos, bs, base + delta);
        }
    }
    Ok(())
}

// ---------- Videos (MP4, MOV): Drehmatrix der Bildspur ----------
/// Position der Matrix im tkhd der Bildspur (Dateiposition) und die Matrix (9 Werte)
fn video_matrix(f: &mut std::fs::File) -> Result<(u64, [i32; 9], u32, u32)> {
    let size = f.metadata()?.len();
    let (start, len) = crate::meta::find_moov(f, size).ok_or_else(|| anyhow!("kein moov im Video"))?;
    if len > 64_000_000 {
        bail!("Video-Kopf zu gross");
    }
    let mut m = vec![0u8; len as usize];
    f.seek(SeekFrom::Start(start))?;
    f.read_exact(&mut m)?;
    let (mp, mx, w, h) = moov_matrix(&m)?;
    Ok((start + mp as u64, mx, w, h))
}
/// Matrix der Bildspur in einem moov-Kasten (Bytes ab dessen Beginn): (Position, Matrix, Breite, Hoehe)
fn moov_matrix(m: &[u8]) -> Result<(usize, [i32; 9], u32, u32)> {
    let moov = Bx { typ: *b"moov", start: 0, hdr: 8, end: m.len() };
    for trak in boxes(&m, moov.hdr, moov.end).into_iter().filter(|x| &x.typ == b"trak") {
        let is_video = child(&m, &trak, b"mdia", false)
            .and_then(|md| child(&m, &md, b"hdlr", false))
            .map(|h| &m[h.start + h.hdr + 8..h.start + h.hdr + 12] == b"vide")
            .unwrap_or(false);
        if !is_video {
            continue;
        }
        let tk = child(&m, &trak, b"tkhd", false).ok_or_else(bad)?;
        let p = tk.start + tk.hdr;
        let ver = m[p];
        let mp = p + 4 + if ver == 1 { 32 } else { 20 } + 8 + 8;
        let mut mx = [0i32; 9];
        for (i, x) in mx.iter_mut().enumerate() {
            *x = i32::from_be_bytes(m[mp + i * 4..mp + i * 4 + 4].try_into()?);
        }
        let w = u32::from_be_bytes(m[mp + 36..mp + 40].try_into()?) >> 16;
        let hgt = u32::from_be_bytes(m[mp + 40..mp + 44].try_into()?) >> 16;
        return Ok((mp, mx, w, hgt));
    }
    bail!("keine Bildspur im Video")
}
/// neue Matrix nach einer Vierteldrehung (Drehung aus der alten Matrix)
fn turned_matrix(m: &[i32; 9], w: u32, h: u32, cw: bool) -> Vec<u8> {
    let deg = (m[1] as f64).atan2(m[0] as f64).to_degrees().round() as i32;
    let new = ((deg + if cw { 90 } else { 270 }) % 360 + 360) % 360;
    let one = 0x10000i32;
    let (a, b, c, d, tx, ty) = match new {
        90 => (0, one, -one, 0, (h as i32) << 16, 0),
        180 => (-one, 0, 0, -one, (w as i32) << 16, (h as i32) << 16),
        270 => (0, -one, one, 0, 0, (w as i32) << 16),
        _ => (one, 0, 0, one, 0, 0),
    };
    let mx = [a, b, 0, c, d, 0, tx, ty, 0x4000_0000];
    mx.iter().flat_map(|x| x.to_be_bytes()).collect()
}
/// Video als Bytes (z. B. das eingebettete Video eines bewegten Fotos): Aenderung der Drehmatrix an Ort und Stelle,
/// Positionen relativ zum Beginn der Bytes
pub fn video_rotate_bytes(b: &[u8], cw: bool) -> Result<Vec<(usize, Vec<u8>)>> {
    let moov = boxes(b, 0, b.len()).into_iter().find(|x| &x.typ == b"moov").ok_or_else(|| anyhow!("kein moov im Video"))?;
    let (mp, mx, w, h) = moov_matrix(&b[moov.start..moov.end])?;
    Ok(vec![(moov.start + mp, turned_matrix(&mx, w, h, cw))])
}
/// Drehung (Grad im Uhrzeigersinn) eines Videos als Bytes
pub fn video_rotation_bytes(b: &[u8]) -> Option<u32> {
    let moov = boxes(b, 0, b.len()).into_iter().find(|x| &x.typ == b"moov")?;
    let (_, m, _, _) = moov_matrix(&b[moov.start..moov.end]).ok()?;
    let deg = (m[1] as f64).atan2(m[0] as f64).to_degrees().round() as i32;
    Some(((deg % 360 + 360) % 360) as u32)
}
/// Drehung des Videos in Grad im Uhrzeigersinn (0, 90, 180, 270)
pub fn video_rotation(path: &Path) -> Option<u32> {
    let (_, m, _, _) = video_matrix(&mut std::fs::File::open(path).ok()?).ok()?;
    let deg = (m[1] as f64).atan2(m[0] as f64).to_degrees().round() as i32;
    Some(((deg % 360 + 360) % 360) as u32)
}
pub fn video_rotate(path: &Path, cw: bool) -> Result<Change> {
    let mut f = std::fs::File::open(path)?;
    let (pos, m, w, h) = video_matrix(&mut f)?;
    Ok(Change::Patch(vec![(pos, turned_matrix(&m, w, h, cw))]))
}

/// Wie es vorher war (zum Zuruecknehmen, falls danach etwas schiefgeht)
pub enum Undo {
    Patch(Vec<(u64, Vec<u8>)>),
    Whole(Vec<u8>),
}
/// Aenderung schreiben und merken, wie es vorher war
pub fn apply_undoable(path: &Path, ch: Change) -> Result<Undo> {
    let undo = match &ch {
        Change::Patch(list) => {
            let mut f = std::fs::File::open(path)?;
            let mut old = Vec::new();
            for (p, bytes) in list {
                let mut b = vec![0u8; bytes.len()];
                f.seek(SeekFrom::Start(*p))?;
                f.read_exact(&mut b)?;
                old.push((*p, b));
            }
            Undo::Patch(old)
        }
        Change::Rewrite(_) => Undo::Whole(std::fs::read(path)?),
    };
    apply(path, ch)?;
    Ok(undo)
}
pub fn revert(path: &Path, u: Undo) -> Result<()> {
    apply(path, match u {
        Undo::Patch(v) => Change::Patch(v),
        Undo::Whole(b) => Change::Rewrite(b),
    })
}

/// Aenderung schreiben: an Ort und Stelle oder ueber eine Zwischendatei
pub fn apply(path: &Path, ch: Change) -> Result<()> {
    use std::io::Write;
    match ch {
        Change::Patch(list) => {
            let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
            for (p, bytes) in list {
                f.seek(SeekFrom::Start(p))?;
                f.write_all(&bytes)?;
            }
            f.flush()?;
        }
        Change::Rewrite(bytes) => {
            let part = std::path::PathBuf::from(format!("{}.uf-part", path.display()));
            std::fs::write(&part, &bytes)?;
            // erst pruefen, dann austauschen (das Original liegt als Sicherung im Papierkorb)
            if std::fs::read(&part)?.len() != bytes.len() {
                let _ = std::fs::remove_file(&part);
                bail!("Schreiben fehlgeschlagen");
            }
            std::fs::remove_file(path)?;
            std::fs::rename(&part, path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiff_append_and_minimal() {
        let mut t = tiff_minimal(1);
        assert_eq!(tiff_orient(&t), Some(1));
        tiff_set_orient(&mut t, 6).unwrap();
        assert_eq!(tiff_orient(&t), Some(6));
        // ohne Ausrichtung: IFD wird ans Ende kopiert
        let m = Meta { meta_date: Some(1_272_888_233_000), make: Some("X".into()), model: Some("Y".into()), lat: Some(48.2), lon: Some(-16.3), ..Default::default() };
        let mut t = exif_from_meta(&m);
        assert_eq!(tiff_orient(&t), Some(1));
        tiff_set_orient(&mut t, 8).unwrap();
        assert_eq!(tiff_orient(&t), Some(8));
        // mit kamadak lesbar
        let e = exif::Reader::new().read_raw(t.clone()).unwrap();
        assert!(e.get_field(exif::Tag::DateTimeOriginal, exif::In::PRIMARY).is_some());
        assert!(e.get_field(exif::Tag::GPSLongitude, exif::In::PRIMARY).is_some());
        assert_eq!(e.get_field(exif::Tag::Orientation, exif::In::PRIMARY).and_then(|f| f.value.get_uint(0)), Some(8));
    }

    #[test]
    fn crc() {
        assert_eq!(crc32(&[b"IEND"]), 0xAE426082);
    }
}
