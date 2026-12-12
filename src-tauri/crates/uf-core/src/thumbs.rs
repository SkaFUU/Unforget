// Vorschaubilder (Raster) und grosse Vorschauen (Bildansicht fuer Formate, die die WebView nicht anzeigt, z. B. HEIC).
// Abgelegt nach Inhalts-Hash im Cache-Ordner, also unabhaengig vom Pfad.
// Windows: Vorschau ueber die Windows-Shell (dieselbe wie im Explorer: JPEG, HEIC mit Erweiterung, Videos).
// Sonst bzw. als Rueckfall: selbst dekodieren (JPEG, PNG, WebP, TIFF …) mit EXIF-Drehung.
use anyhow::{anyhow, Result};
use image::{codecs::jpeg::JpegEncoder, imageops::FilterType, DynamicImage, ImageDecoder, ImageReader};
use std::fs;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

/// Kuerzere Seite der Raster-Vorschau (Pixel)
pub const THUMB_SHORT: u32 = 320;
/// Laengere Seite der grossen Vorschau
pub const PREVIEW_LONG: u32 = 2560;

#[derive(Clone)]
pub struct Cache {
    pub root: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Engine {
    Auto,
    Shell,
    Decode,
}

impl Cache {
    pub fn new(root: &Path) -> Cache {
        Cache { root: root.to_path_buf() }
    }
    pub fn thumb_path(&self, hash: &str) -> PathBuf {
        self.root.join("thumbs").join(&hash[..2]).join(format!("{hash}.jpg"))
    }
    pub fn preview_path(&self, hash: &str) -> PathBuf {
        self.root.join("previews").join(&hash[..2]).join(format!("{hash}.jpg"))
    }
    /// Ausschnitt eines Gesichts (72×72)
    pub fn face_path(&self, hash: &str, idx: usize) -> PathBuf {
        self.root.join("faces").join(&hash[..2]).join(format!("{hash}_{idx}.jpg"))
    }
    /// Gesicht mit Umgebung (320×320, fuer „Schnell zuordnen“)
    pub fn face_ctx_path(&self, hash: &str, idx: usize) -> PathBuf {
        self.root.join("facectx").join(&hash[..2]).join(format!("{hash}_{idx}.jpg"))
    }
}

/// Gesicht mit etwas Umgebung (2,6-fach, quadratisch, 320 px) – hilft beim Erkennen, wer das ist
pub fn make_face_context(src: &Path, ext: &str, bbox: [f64; 4], dst: &Path) -> Result<()> {
    const OUT: u32 = 320;
    let img = if web_displayable(ext) { decode_oriented(src)? } else { load(src, false, PREVIEW_LONG, Engine::Auto)? };
    let (w, h) = (img.width() as f64, img.height() as f64);
    let s = (bbox[2] * w).max(bbox[3] * h) * 2.6;
    let (cx, cy) = ((bbox[0] + bbox[2] / 2.0) * w, (bbox[1] + bbox[3] / 2.0) * h);
    let (x0, y0) = (cx - s / 2.0, cy - s / 2.0);
    let (ix0, iy0) = (x0.max(0.0).floor(), y0.max(0.0).floor());
    let (ix1, iy1) = ((x0 + s).min(w).ceil(), (y0 + s).min(h).ceil());
    let mut out = image::RgbImage::from_pixel(OUT, OUT, image::Rgb([20, 22, 25]));
    if ix1 > ix0 && iy1 > iy0 && s > 0.0 {
        let k = OUT as f64 / s;
        let sub = img.crop_imm(ix0 as u32, iy0 as u32, (ix1 - ix0) as u32, (iy1 - iy0) as u32);
        let r = sub.resize_exact((((ix1 - ix0) * k).round() as u32).max(1), (((iy1 - iy0) * k).round() as u32).max(1), FilterType::Triangle).to_rgb8();
        image::imageops::overlay(&mut out, &r, ((ix0 - x0) * k).round() as i64, ((iy0 - y0) * k).round() as i64);
    }
    save_jpeg(&DynamicImage::ImageRgb8(out), dst, 85)
}

/// Formate, die die WebView direkt anzeigen kann (dann braucht es keine grosse Vorschau)
pub fn web_displayable(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "avif")
}

/// PNG, WebP, TIFF mit EXIF-Ausrichtung ≠ 1: die WebView bzw. die Windows-Vorschau drehen sie nicht zuverlaessig,
/// darum selbst dekodieren und drehen
pub fn own_orientation(src: &Path) -> bool {
    let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !matches!(ext.as_str(), "png" | "webp" | "tif" | "tiff") {
        return false;
    }
    let o = ImageReader::open(src).ok().and_then(|r| r.with_guessed_format().ok()).and_then(|r| r.into_decoder().ok()).and_then(|mut d| d.orientation().ok());
    !matches!(o, None | Some(image::metadata::Orientation::NoTransforms))
}

fn ext_of(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Bild in voller Groesse wie angezeigt (selbst dekodiert; DNG: eingebettete Vorschau; HEIC/AVIF ueber Windows)
pub fn decode_display(src: &Path) -> Result<DynamicImage> {
    if let Some(Ok(img)) = special(src) {
        return Ok(img);
    }
    decode_oriented(src).or_else(|_| load(src, false, PREVIEW_LONG, Engine::Shell))
}

/// Formate mit eigenem Weg: DNG (eingebettete Vorschau, ohne Raw-Erweiterung von Windows), HEIC/AVIF (WIC + irot)
fn special(src: &Path) -> Option<Result<DynamicImage>> {
    match ext_of(src).as_str() {
        "dng" => Some(dng_preview(src)),
        "heic" | "heif" | "avif" => crate::platform::heif_image(src).map(|r| r.and_then(|img| heif_rotate(src, img))),
        _ => None,
    }
}

/// HEIC/AVIF: die Drehung (irot) steht im Container und wird hier angewendet, falls der System-Codec es nicht tut
fn heif_rotate(src: &Path, img: DynamicImage) -> Result<DynamicImage> {
    use std::io::Read;
    let mut b = Vec::new();
    fs::File::open(src)?.take(4 << 20).read_to_end(&mut b)?;
    let a = crate::orient::heif_rotation(&b).unwrap_or(0);
    if a == 0 {
        return Ok(img);
    }
    // schon gedreht geliefert? (Breite und Hoehe gegenueber der gespeicherten Groesse vertauscht)
    if let Some((w, h)) = crate::orient::heif_ispe(&b) {
        if a % 2 == 1 && w != h && (img.width(), img.height()) == (h, w) {
            return Ok(img);
        }
    }
    Ok(match a {
        1 => img.rotate270(),
        2 => img.rotate180(),
        _ => img.rotate90(),
    })
}

/// Groesste eingebettete Vorschau einer DNG (JPEG oder unkomprimiert RGB), mit der Ausrichtung der DNG
pub fn dng_preview(src: &Path) -> Result<DynamicImage> {
    use crate::orient::{rd16, rd32, tiff_le, tiff_orient};
    let b = fs::read(src)?;
    let le = tiff_le(&b).ok_or_else(|| anyhow!("keine DNG"))?;
    // Werte eines Eintrags (SHORT/LONG, direkt oder ueber Verweis)
    let vals = |e: usize| -> Vec<u32> {
        let (typ, n) = (rd16(&b, e + 2, le).unwrap_or(0), rd32(&b, e + 4, le).unwrap_or(0) as usize);
        let size = match typ {
            3 => 2,
            4 | 13 => 4,
            _ => return vec![],
        };
        let at = if size * n <= 4 { e + 8 } else { rd32(&b, e + 8, le).unwrap_or(0) as usize };
        (0..n.min(4096)).filter_map(|i| if size == 2 { rd16(&b, at + i * 2, le).map(u32::from) } else { rd32(&b, at + i * 4, le) }).collect()
    };
    let tags = |ifd: usize| -> std::collections::HashMap<u16, Vec<u32>> {
        let n = rd16(&b, ifd, le).unwrap_or(0) as usize;
        (0..n.min(1000)).filter_map(|i| { let e = ifd + 2 + i * 12; Some((rd16(&b, e, le)?, vals(e))) }).collect()
    };
    // alle IFDs: Kette ab IFD0 und SubIFDs
    let mut todo = vec![rd32(&b, 4, le).unwrap_or(0) as usize];
    let mut seen = Vec::new();
    while let Some(o) = todo.pop() {
        if o == 0 || o >= b.len() || seen.contains(&o) || seen.len() > 64 {
            continue;
        }
        seen.push(o);
        let n = rd16(&b, o, le).unwrap_or(0) as usize;
        todo.push(rd32(&b, o + 2 + n * 12, le).unwrap_or(0) as usize);
        if let Some(s) = tags(o).get(&0x014A) {
            todo.extend(s.iter().map(|&x| x as usize));
        }
    }
    let first = |t: &std::collections::HashMap<u16, Vec<u32>>, k: u16| t.get(&k).and_then(|v| v.first().copied()).unwrap_or(0);
    let mut best: Option<DynamicImage> = None;
    for &o in &seen {
        let t = tags(o);
        let (comp, w, h) = (first(&t, 0x0103), first(&t, 0x0100), first(&t, 0x0101));
        let img = match comp {
            6 | 7 => {
                let (off, len) = if t.contains_key(&0x0201) {
                    (first(&t, 0x0201), first(&t, 0x0202))
                } else if t.get(&0x0111).map(|v| v.len()) == Some(1) {
                    (first(&t, 0x0111), first(&t, 0x0117))
                } else {
                    continue;
                };
                let Some(d) = b.get(off as usize..(off as usize).saturating_add(len as usize)) else { continue };
                image::load_from_memory_with_format(d, image::ImageFormat::Jpeg).ok()
            }
            1 if first(&t, 0x0106) == 2 && first(&t, 0x0115) == 3 && first(&t, 0x0102) == 8 => {
                let (offs, lens) = (t.get(&0x0111).cloned().unwrap_or_default(), t.get(&0x0117).cloned().unwrap_or_default());
                let mut px = Vec::new();
                for (o, l) in offs.iter().zip(&lens) {
                    px.extend_from_slice(b.get(*o as usize..(*o + *l) as usize).unwrap_or(&[]));
                }
                px.truncate((w * h * 3) as usize);
                image::RgbImage::from_raw(w, h, px).map(DynamicImage::ImageRgb8)
            }
            _ => None,
        };
        if let Some(img) = img {
            if best.as_ref().map(|x| x.width() * x.height() < img.width() * img.height()).unwrap_or(true) {
                best = Some(img);
            }
        }
    }
    let mut img = best.ok_or_else(|| anyhow!("keine Vorschau in der DNG"))?;
    if let Some(o) = tiff_orient(&b).and_then(|o| image::metadata::Orientation::from_exif(o as u8)) {
        img.apply_orientation(o);
    }
    Ok(img)
}

pub fn save_jpeg(img: &DynamicImage, dst: &Path, quality: u8) -> Result<()> {
    if let Some(d) = dst.parent() {
        fs::create_dir_all(d)?;
    }
    let tmp = dst.with_extension("tmp");
    {
        let f = BufWriter::new(fs::File::create(&tmp)?);
        let rgb = img.to_rgb8();
        JpegEncoder::new_with_quality(f, quality).encode_image(&rgb)?;
    }
    fs::rename(&tmp, dst)?;
    Ok(())
}

fn shrink_short(img: DynamicImage, short: u32) -> DynamicImage {
    let (w, h) = (img.width(), img.height());
    let s = w.min(h);
    if s <= short {
        return img;
    }
    let k = short as f64 / s as f64;
    img.resize_exact(((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1), FilterType::Triangle)
}

fn shrink_long(img: DynamicImage, long: u32) -> DynamicImage {
    if img.width().max(img.height()) <= long {
        return img;
    }
    img.resize(long, long, FilterType::Triangle)
}

/// Bild selbst dekodieren und nach EXIF drehen
pub fn decode_oriented(src: &Path) -> Result<DynamicImage> {
    // DNG: der TIFF-Dekodierer wuerde nur das winzige Vorschaubild aus IFD0 liefern
    if ext_of(src) == "dng" {
        return dng_preview(src);
    }
    let mut dec = ImageReader::open(src)?.with_guessed_format()?.into_decoder()?;
    let orient = dec.orientation().ok();
    let mut img = DynamicImage::from_decoder(dec)?;
    if let Some(o) = orient {
        img.apply_orientation(o);
    }
    Ok(img)
}

fn load(src: &Path, is_video: bool, box_px: u32, engine: Engine) -> Result<DynamicImage> {
    if engine == Engine::Auto && !is_video && own_orientation(src) {
        return decode_oriented(src);
    }
    if !is_video && engine != Engine::Decode {
        if let Some(Ok(img)) = special(src) {
            return Ok(img);
        }
    }
    if engine != Engine::Decode {
        match crate::platform::shell_image(src, box_px) {
            Ok(img) => return Ok(img),
            // „nur Shell“ gilt nur, wo es eine System-Vorschau gibt (Windows); sonst selbst dekodieren
            Err(e) if (engine == Engine::Shell && crate::platform::HAS_SHELL) || is_video => return Err(e),
            Err(_) => {}
        }
    }
    let _ = box_px;
    if is_video {
        return Err(anyhow!("keine Video-Vorschau auf dieser Plattform"));
    }
    decode_oriented(src)
}

/// So viele Bytes vom Dateianfang reichen fuer das EXIF-Vorschaubild (der EXIF-Block ist hoechstens 64 KB gross,
/// davor steht hoechstens ein kleiner JFIF-Block)
pub const EXIF_HEAD: usize = 128 * 1024;

/// Eingebettetes EXIF-Vorschaubild (IFD1, meist 160×120) aus dem Anfang einer JPEG-Datei, gedreht nach der
/// EXIF-Ausrichtung – fuer Vorschaubilder auf Netzlaufwerken, ohne die ganze Datei zu holen. None = keins da.
pub fn exif_thumb(head: &[u8]) -> Option<DynamicImage> {
    use crate::orient::{rd16, rd32, tiff_le};
    let s = crate::orient::jpeg_exif(head)?;
    let t = &head[s.data + 6..s.end];
    let le = tiff_le(t)?;
    let ifd0 = rd32(t, 4, le)? as usize;
    let n0 = rd16(t, ifd0, le)? as usize;
    let ifd1 = rd32(t, ifd0 + 2 + n0 * 12, le)? as usize;
    if ifd1 == 0 {
        return None;
    }
    let n1 = rd16(t, ifd1, le)? as usize;
    let (mut off, mut len) = (0usize, 0usize);
    for i in 0..n1.min(200) {
        let e = ifd1 + 2 + i * 12;
        let v = if rd16(t, e + 2, le)? == 3 { rd16(t, e + 8, le)? as usize } else { rd32(t, e + 8, le)? as usize };
        match rd16(t, e, le)? {
            0x0201 => off = v,
            0x0202 => len = v,
            _ => {}
        }
    }
    if off == 0 || len < 64 {
        return None;
    }
    let d = t.get(off..off.checked_add(len)?)?;
    let mut img = image::load_from_memory_with_format(d, image::ImageFormat::Jpeg).ok()?;
    if let Some(o) = crate::orient::tiff_orient(t).and_then(|o| image::metadata::Orientation::from_exif(o as u8)) {
        img.apply_orientation(o);
    }
    Some(img)
}

/// Raster-Vorschau aus einem schon geladenen Bild
pub fn thumb_from_image(img: &DynamicImage, dst: &Path) -> Result<()> {
    let k = THUMB_SHORT as f64 / img.width().min(img.height()).max(1) as f64;
    let small = if k < 1.0 {
        img.resize_exact(((img.width() as f64 * k).round() as u32).max(1), ((img.height() as f64 * k).round() as u32).max(1), FilterType::Triangle)
    } else {
        img.clone()
    };
    save_jpeg(&small, dst, 80)
}

/// Bild fuer die Gesichtserkennung, wenn selbst dekodieren nicht geht (HEIC usw.): ueber die Shell mit 2048 px
pub fn decode_for_faces(src: &Path) -> Result<DynamicImage> {
    Ok(shrink_long(load(src, false, 2048, Engine::Shell)?, 2048))
}

/// Raster-Vorschau erzeugen
/// JPEG klein dekodieren (DCT-Skalierung 1/2..1/8 beim Entpacken), kurze Seite mindestens `short`, mit EXIF-Drehung.
/// Messung 0.3.0 am Handy: das ganze 12-MP-Foto zu dekodieren war fast die ganze Einlesezeit.
pub fn jpeg_small(src: &Path, short: u32) -> Result<DynamicImage> {
    let bytes = std::fs::read(src)?;
    let mut d = jpeg_decoder::Decoder::new(std::io::Cursor::new(&bytes));
    d.read_info()?;
    let info = d.info().ok_or_else(|| anyhow!("kein JPEG"))?;
    let (w, h) = (info.width as u32, info.height as u32);
    let k = short as f64 / w.min(h).max(1) as f64;
    if k < 1.0 {
        d.scale(((w as f64 * k).ceil() as u16).max(1), ((h as f64 * k).ceil() as u16).max(1))?;
    }
    let px = d.decode()?;
    let info = d.info().ok_or_else(|| anyhow!("kein JPEG"))?;
    let (w, h) = (info.width as u32, info.height as u32);
    let mut img = match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => DynamicImage::ImageRgb8(image::RgbImage::from_raw(w, h, px).ok_or_else(|| anyhow!("JPEG unvollstaendig"))?),
        jpeg_decoder::PixelFormat::L8 => DynamicImage::ImageLuma8(image::GrayImage::from_raw(w, h, px).ok_or_else(|| anyhow!("JPEG unvollstaendig"))?),
        _ => return Err(anyhow!("JPEG-Farbformat nicht unterstuetzt")),
    };
    if let Some(o) = crate::orient::jpeg_orient(&bytes).and_then(|o| image::metadata::Orientation::from_exif(o as u8)) {
        img.apply_orientation(o);
    }
    Ok(img)
}

pub fn make_thumb(src: &Path, is_video: bool, dst: &Path, engine: Engine) -> Result<()> {
    // JPEG: verkleinert entpacken (parallel in den Einlese-Threads, viel schneller als das ganze Foto)
    if !is_video && engine != Engine::Shell && matches!(ext_of(src).as_str(), "jpg" | "jpeg") {
        if let Ok(img) = jpeg_small(src, THUMB_SHORT) {
            return save_jpeg(&shrink_short(img, THUMB_SHORT), dst, 80);
        }
    }
    // Handy: HEIC/AVIF ueber den System-Dekodierer, der schon beim Lesen verkleinert
    if !is_video && engine != Engine::Decode {
        if let Some(Ok(img)) = crate::platform::system_thumb(src, THUMB_SHORT * 2) {
            return save_jpeg(&shrink_short(img, THUMB_SHORT), dst, 80);
        }
    }
    // Shell liefert die laengere Seite = box; fuer 4:3 bzw. 16:9 reicht 2× die kurze Seite
    let img = load(src, is_video, THUMB_SHORT * 2, engine)?;
    save_jpeg(&shrink_short(img, THUMB_SHORT), dst, 80)
}

/// Verkleinertes JPEG fuer den Export (laengere Seite hoechstens max_px; kleinere Bilder bleiben so gross)
pub fn export_jpeg(src: &Path, max_px: u32, dst: &Path, quality: u8) -> Result<()> {
    let img = decode_oriented(src).or_else(|_| load(src, false, max_px, Engine::Shell))?;
    save_jpeg(&shrink_long(img, max_px), dst, quality)
}

/// Grosse Vorschau fuer die Bildansicht
pub fn make_preview(src: &Path, is_video: bool, dst: &Path) -> Result<()> {
    let img = load(src, is_video, PREVIEW_LONG, Engine::Auto)?;
    save_jpeg(&shrink_long(img, PREVIEW_LONG), dst, 88)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// JPEG mit EXIF: IFD0 (Ausrichtung 6 = 90° im Uhrzeigersinn), IFD1 mit eingebettetem Vorschaubild 16×8
    fn jpeg_with_thumb(with_thumb: bool) -> Vec<u8> {
        let mut small = Vec::new();
        JpegEncoder::new_with_quality(&mut small, 90).encode_image(&image::RgbImage::from_pixel(16, 8, image::Rgb([200, 30, 30]))).unwrap();
        let mut t: Vec<u8> = b"II*\0".to_vec();
        t.extend(8u32.to_le_bytes());
        // IFD0: 1 Eintrag, danach Verweis auf IFD1 (26) bzw. 0
        t.extend(1u16.to_le_bytes());
        t.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
        t.extend((if with_thumb { 26u32 } else { 0 }).to_le_bytes());
        if with_thumb {
            // IFD1 bei 26: Ort und Laenge des Vorschaubilds; Daten ab 56
            t.extend(2u16.to_le_bytes());
            t.extend([0x01, 0x02, 4, 0, 1, 0, 0, 0]);
            t.extend(56u32.to_le_bytes());
            t.extend([0x02, 0x02, 4, 0, 1, 0, 0, 0]);
            t.extend((small.len() as u32).to_le_bytes());
            t.extend(0u32.to_le_bytes());
            assert_eq!(t.len(), 56);
            t.extend(&small);
        }
        let mut v = vec![0xFF, 0xD8, 0xFF, 0xE1];
        v.extend(((t.len() + 8) as u16).to_be_bytes());
        v.extend(b"Exif\0\0");
        v.extend(&t);
        // Rest (eigentliche Bilddaten) spielt fuer den Kopf keine Rolle
        v.extend([0xFF, 0xDA, 0, 2, 0xFF, 0xD9]);
        v
    }

    #[test]
    fn exif_thumb_from_head() {
        let img = exif_thumb(&jpeg_with_thumb(true)).expect("Vorschaubild");
        assert_eq!((img.width(), img.height()), (8, 16), "nach EXIF gedreht");
        assert!(exif_thumb(&jpeg_with_thumb(false)).is_none());
        // abgeschnittener Kopf (EXIF-Block unvollstaendig): nichts, kein Absturz
        let b = jpeg_with_thumb(true);
        assert!(exif_thumb(&b[..40]).is_none());
        assert!(exif_thumb(b"kein jpeg").is_none());
    }
}
