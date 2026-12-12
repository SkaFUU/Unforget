// JPEG mit Gain-Map (Ultra HDR: Pixel, Android; ISO 21496-1: neuere iPhones, Adobe): hinter dem normalen
// SDR-Bild haengt ein zweites JPEG (MPF), XMP bzw. ein APP2-Block verweist darauf.
// Chromium/WebView rechnet die Gain-Map beim Zoomen kachelweise dazu – an den Kachelgrenzen entstehen feine
// Linien. Fuer die Bildansicht darum nur das SDR-Primaerbild: Bytes bis zu dessen Ende, ohne MPF-/Gain-Map-Hinweise,
// sonst unveraendert (kein Neukodieren, EXIF/Drehung/Farbprofil bleiben).
// Beim Bearbeiten faellt die Gain-Map ebenfalls weg (sie passt nach Drehen/Zuschneiden nicht mehr).
use crate::orient::jpeg_segments;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const XMP_NS: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const ISO_GM: &[u8] = b"urn:iso:std:iso:ts:21496:-1";

fn contains(h: &[u8], n: &[u8]) -> bool {
    h.windows(n.len()).any(|w| w == n)
}
/// APP-Block, der auf eine Gain-Map hinweist (MPF, ISO 21496-1, XMP mit hdrgm)
fn hint(marker: u8, d: &[u8]) -> bool {
    match marker {
        0xE2 => d.starts_with(b"MPF\0") || d.starts_with(ISO_GM),
        0xE1 => d.starts_with(XMP_NS) && contains(d, b"hdrgm"),
        _ => false,
    }
}

/// Schnelle Pruefung nur des Dateikopfs (bis zum Bildbeginn), ohne die ganze Datei zu lesen
pub fn file_has_gain_map(p: &Path) -> bool {
    fn run(p: &Path) -> std::io::Result<bool> {
        let mut r = BufReader::new(File::open(p)?);
        let mut b = [0u8; 2];
        r.read_exact(&mut b)?;
        if b != [0xFF, 0xD8] {
            return Ok(false);
        }
        for _ in 0..200 {
            r.read_exact(&mut b)?;
            if b[0] != 0xFF {
                return Ok(false);
            }
            let mut m = b[1];
            while m == 0xFF {
                let mut one = [0u8; 1];
                r.read_exact(&mut one)?;
                m = one[0];
            }
            if m == 0xDA || m == 0xD9 {
                return Ok(false);
            }
            r.read_exact(&mut b)?;
            let len = u16::from_be_bytes(b) as usize;
            if len < 2 {
                return Ok(false);
            }
            if m == 0xE1 || m == 0xE2 {
                let mut d = vec![0u8; len - 2];
                r.read_exact(&mut d)?;
                if hint(m, &d) {
                    return Ok(true);
                }
            } else {
                r.seek(SeekFrom::Current(len as i64 - 2))?;
            }
        }
        Ok(false)
    }
    run(p).unwrap_or(false)
}

/// Ende des ersten Bilds (Index nach FFD9): Segmente ueberspringen, in den Bilddaten nur echte Marker beachten
/// (FF00 = Fuellbyte, FFD0–FFD7 = Neustart); progressive JPEGs haben mehrere Scans
fn primary_end(buf: &[u8], mut p: usize) -> Option<usize> {
    while p + 1 < buf.len() {
        if buf[p] != 0xFF {
            p += 1;
            continue;
        }
        let m = buf[p + 1];
        match m {
            0x00 | 0xD0..=0xD7 | 0xFF => p += if m == 0xFF { 1 } else { 2 },
            0xD9 => return Some(p + 2),
            _ => {
                let len = u16::from_be_bytes([*buf.get(p + 2)?, *buf.get(p + 3)?]) as usize;
                p += 2 + len;
            }
        }
    }
    None
}

/// XMP ohne hdrgm-Angaben und ohne Container-Verzeichnis (Primary/GainMap)
fn clean_xmp(d: &[u8]) -> Vec<u8> {
    use regex::bytes::Regex;
    use std::sync::OnceLock;
    static RE: OnceLock<Vec<Regex>> = OnceLock::new();
    let res = RE.get_or_init(|| {
        [
            r#"\s*xmlns:hdrgm="[^"]*""#,
            r#"\s*hdrgm:\w+="[^"]*""#,
            r"(?s)\s*<hdrgm:(\w+)>.*?</hdrgm:\w+>",
            r"(?s)\s*<Container:Directory>.*?</Container:Directory>",
            r"(?s)\s*<GContainer:Directory>.*?</GContainer:Directory>",
        ]
        .iter()
        .map(|p| Regex::new(p).expect("Regex"))
        .collect()
    });
    let mut x = d[XMP_NS.len()..].to_vec();
    for re in res {
        x = re.replace_all(&x, &b""[..]).into_owned();
    }
    let mut out = XMP_NS.to_vec();
    out.extend_from_slice(&x);
    out
}

/// Nur das SDR-Primaerbild; None = keine Gain-Map (Datei unveraendert verwenden)
pub fn strip(buf: &[u8]) -> Option<Vec<u8>> {
    let segs = jpeg_segments(buf);
    let sos = segs.last().filter(|s| s.marker == 0xDA)?;
    if !segs.iter().any(|s| hint(s.marker, &buf[s.data..s.end])) {
        return None;
    }
    let end = primary_end(buf, sos.end)?;
    let mut out = Vec::with_capacity(end);
    out.extend_from_slice(&buf[..2]);
    let mut p = 2;
    for s in &segs {
        out.extend_from_slice(&buf[p..s.start]);
        let d = &buf[s.data..s.end];
        if s.marker == 0xE2 && hint(0xE2, d) {
            // MPF / ISO-21496-Hinweis weglassen
        } else if s.marker == 0xE1 && hint(0xE1, d) {
            let x = clean_xmp(d);
            out.extend_from_slice(&[0xFF, 0xE1]);
            out.extend_from_slice(&((x.len() + 2) as u16).to_be_bytes());
            out.extend_from_slice(&x);
        } else {
            out.extend_from_slice(&buf[s.start..s.end]);
        }
        p = s.end;
    }
    out.extend_from_slice(&buf[p..end]);
    Some(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// kuenstliches Ultra-HDR-JPEG: Primaerbild (mit EXIF-Drehung) + XMP hdrgm + MPF + angehaengte Gain-Map
    pub fn ultra_hdr(orient: u16) -> Vec<u8> {
        let prim = crate::edit::tests::test_jpeg(orient, 64, 48);
        let gm = {
            let img = image::GrayImage::from_fn(16, 12, |x, _| image::Luma([(x * 16) as u8]));
            let mut v = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut v, 80).encode_image(&img).unwrap();
            v
        };
        let xmp = format!(
            "{}<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" xmlns:hdrgm=\"http://ns.adobe.com/hdr-gain-map/1.0/\" xmlns:Container=\"http://ns.google.com/photos/1.0/container/\" xmlns:Item=\"http://ns.google.com/photos/1.0/container/item/\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" hdrgm:Version=\"1.0\" xmp:Rating=\"3\"><Container:Directory><rdf:Seq><rdf:li rdf:parseType=\"Resource\"><Container:Item Item:Semantic=\"Primary\" Item:Mime=\"image/jpeg\"/></rdf:li><rdf:li rdf:parseType=\"Resource\"><Container:Item Item:Semantic=\"GainMap\" Item:Mime=\"image/jpeg\" Item:Length=\"{}\"/></rdf:li></rdf:Seq></Container:Directory></rdf:Description></rdf:RDF></x:xmpmeta>",
            String::from_utf8_lossy(XMP_NS),
            gm.len()
        );
        let mut app1 = vec![0xFF, 0xE1];
        app1.extend_from_slice(&((xmp.len() + 2) as u16).to_be_bytes());
        app1.extend_from_slice(xmp.as_bytes());
        // MPF-Block (Inhalt fuer den Test egal, nur die Kennung zaehlt)
        let mpf = b"MPF\0MM\0\x2a\0\0\0\x08\0\0";
        let mut app2 = vec![0xFF, 0xE2];
        app2.extend_from_slice(&((mpf.len() + 2) as u16).to_be_bytes());
        app2.extend_from_slice(mpf);
        // nach dem EXIF-Block (erstes Segment) einfuegen
        let segs = jpeg_segments(&prim);
        let at = segs[0].end;
        let mut out = prim[..at].to_vec();
        out.extend_from_slice(&app1);
        out.extend_from_slice(&app2);
        out.extend_from_slice(&prim[at..]);
        out.extend_from_slice(&gm);
        out
    }

    #[test]
    fn strip_gain_map() {
        let f = ultra_hdr(6);
        let s = strip(&f).expect("Gain-Map erkannt");
        // endet mit dem Primaerbild, keine Hinweise mehr, Drehung und uebrige XMP-Angaben bleiben
        assert_eq!(&s[s.len() - 2..], &[0xFF, 0xD9]);
        assert!(!contains(&s, b"hdrgm") && !contains(&s, b"MPF\0") && !contains(&s, b"GainMap"));
        assert!(contains(&s, b"xmp:Rating=\"3\""));
        assert_eq!(crate::orient::jpeg_orient(&s), Some(6));
        let img = image::load_from_memory(&s).unwrap();
        assert_eq!((img.width(), img.height()), (64, 48));
        assert!(strip(&s).is_none(), "zweimal: nichts mehr zu tun");
        // gewoehnliches JPEG bleibt unberuehrt
        assert!(strip(&crate::edit::tests::test_jpeg(1, 32, 32)).is_none());
        // Kopfpruefung ueber die Datei
        let dir = std::env::temp_dir().join(format!("uf-gainmap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.jpg"), &f).unwrap();
        std::fs::write(dir.join("b.jpg"), &s).unwrap();
        assert!(file_has_gain_map(&dir.join("a.jpg")));
        assert!(!file_has_gain_map(&dir.join("b.jpg")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
