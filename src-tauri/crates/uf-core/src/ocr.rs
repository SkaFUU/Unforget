// Texterkennung fuer Dokumente (gescannte PDFs, Fotos von Kassenzetteln): PP-OCRv5 von PaddlePaddle als ONNX.
//   1. Textzeilen finden (det.onnx, DB-Verfahren): Wahrscheinlichkeitskarte -> zusammenhaengende Flaechen ->
//      gedrehtes Rechteck je Flaeche (Hauptachse), etwas vergroessert ("unclip")
//   2. Jede Zeile ausschneiden, auf 48 px Hoehe bringen und lesen (rec.onnx, CTC); Zeichen aus rec.yml
//   3. Teile zu Zeilen ordnen (oben nach unten, links nach rechts); grosse Luecken als Tab
// Liegt das Bild quer oder auf dem Kopf, wird auch gedreht gelesen und das Bessere genommen.
// Laeuft lokal mit ONNX Runtime (CPU oder Grafikkarte), auch auf Android.
use crate::faces::Device;
use anyhow::{anyhow, Result};
use image::{DynamicImage, RgbImage};
use ort::session::Session;
use ort::value::Tensor;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Version der Texterkennung (hoeher = alles neu erkennen)
pub const OCR_VER: i64 = 1;
/// Laengere Seite fuer das Finden der Zeilen (A4-Scan: kleine Schrift bleibt gut erkennbar)
const DET_LONG: u32 = 1600;
const DET_THRESH: f32 = 0.3;
const BOX_THRESH: f32 = 0.6;
const UNCLIP: f32 = 1.5;
const REC_H: u32 = 48;
const REC_MAX_W: u32 = 3200;
/// Zeilen mit weniger Sicherheit werden verworfen
const MIN_CONF: f32 = 0.5;

/// Modellordner mit det.onnx, rec.onnx und rec.yml (erst Datenordner, dann Programm)
pub fn find_model(dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join("ocr")).find(|d| d.join("det.onnx").is_file() && d.join("rec.onnx").is_file() && d.join("rec.yml").is_file())
}

/// Zeichenverzeichnis aus rec.yml (PostProcess.character_dict, eine Zeile je Zeichen)
pub fn read_dict(yml: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut on = false;
    for line in yml.lines() {
        if !on {
            on = line.trim() == "character_dict:";
            continue;
        }
        let Some(v) = line.strip_prefix("  - ") else { break };
        let s = if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
            v[1..v.len() - 1].replace("''", "'")
        } else if v.starts_with('"') {
            serde_json::from_str::<String>(v).map_err(|e| anyhow!("rec.yml: {e}"))?
        } else {
            v.to_string()
        };
        out.push(s);
    }
    if out.len() < 50 {
        return Err(anyhow!("rec.yml: kein Zeichenverzeichnis"));
    }
    Ok(out)
}

/// Eine erkannte Zeile; Lage relativ zum Bild (0..1), Winkel in Grad
#[derive(Serialize, Clone, Debug)]
pub struct Line {
    pub text: String,
    pub conf: f32,
    /// Mittelpunkt x, y; Breite, Hoehe (entlang der Zeile bzw. quer dazu)
    pub cx: f32,
    pub cy: f32,
    pub w: f32,
    pub h: f32,
    pub angle: f32,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Page {
    pub lines: Vec<Line>,
    pub text: String,
    /// um so viel Grad im Uhrzeigersinn gedreht gelesen (0, 90, 180, 270)
    pub rotated: u32,
    pub width: u32,
    pub height: u32,
}

/// gedrehtes Rechteck in Bildkoordinaten
#[derive(Clone, Copy, Debug)]
struct RBox {
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    /// Richtung entlang der Zeile (Einheitsvektor)
    ux: f32,
    uy: f32,
}

pub struct Ocr {
    det: Session,
    rec: Session,
    dict: Vec<String>,
}

impl Ocr {
    pub fn new(dir: &Path, device: Device, threads: usize) -> Result<Ocr> {
        let dict = read_dict(&std::fs::read_to_string(dir.join("rec.yml"))?)?;
        let det = crate::faces::session_threads(&std::fs::read(dir.join("det.onnx"))?, device, threads)?;
        let rec = crate::faces::session_threads(&std::fs::read(dir.join("rec.onnx"))?, device, threads)?;
        Ok(Ocr { det, rec, dict })
    }

    /// Text einer Seite bzw. eines Fotos. Probiert gedrehte Lagen, wenn das Ergebnis schwach ist.
    pub fn read(&mut self, img: &DynamicImage) -> Result<Page> {
        let rgb = img.to_rgb8();
        let first = self.read_rgb(&rgb, 0)?;
        // stehen die Zeilen hochkant, liegt das Bild quer
        let tall = first.1;
        // gut = genug sichere Zeilen UND echte Buchstaben: kopfueber liefert oft wenige „sichere“ Zeilen aus Ziffern
        // und Strichen („0000“, „08'L“) – dann die anderen Lagen versuchen (die beste gewinnt wie bisher)
        let good = |p: &Page| p.lines.len() >= 3 && mean_conf(p) >= 0.85 && letters(p) >= GOOD_LETTERS;
        if good(&first.0) && !tall {
            return Ok(first.0);
        }
        let mut best = first.0;
        let tries: &[u32] = if tall { &[90, 270, 180] } else { &[180, 90, 270] };
        for &deg in tries {
            let r = match deg {
                90 => image::imageops::rotate90(&rgb),
                180 => image::imageops::rotate180(&rgb),
                _ => image::imageops::rotate270(&rgb),
            };
            let (p, _) = self.read_rgb(&r, deg)?;
            if score(&p) > score(&best) * 1.15 {
                best = p;
            }
            if good(&best) && best.rotated != 0 {
                break;
            }
        }
        Ok(best)
    }

    /// (Seite, viele Zeilen hochkant?)
    fn read_rgb(&mut self, rgb: &RgbImage, rotated: u32) -> Result<(Page, bool)> {
        let boxes = self.detect(rgb)?;
        // laengliche Zeilen, die eher senkrecht laufen: das Bild liegt quer
        let long: Vec<&RBox> = boxes.iter().filter(|b| b.w > b.h * 2.0).collect();
        let tall = long.len() >= 3 && long.iter().filter(|b| b.uy.abs() > b.ux.abs()).count() * 2 > long.len();
        let (iw, ih) = (rgb.width() as f32, rgb.height() as f32);
        let mut found = Vec::new();
        for b in boxes {
            let crop = crop_line(rgb, &b);
            let Some((text, conf)) = self.recognize(&crop)? else { continue };
            if conf < MIN_CONF || text.trim().is_empty() {
                continue;
            }
            let line = Line {
                text: fix_numbers(text.trim()),
                conf,
                cx: b.cx / iw,
                cy: b.cy / ih,
                w: b.w / iw,
                h: b.h / ih,
                angle: b.uy.atan2(b.ux).to_degrees(),
            };
            found.push((line, b));
        }
        let (text, lines) = assemble(found);
        Ok((Page { lines, text, rotated, width: rgb.width(), height: rgb.height() }, tall))
    }

    /// Textzeilen finden
    fn detect(&mut self, rgb: &RgbImage) -> Result<Vec<RBox>> {
        let (w0, h0) = (rgb.width(), rgb.height());
        let k = (DET_LONG as f32 / w0.max(h0) as f32).min(1.0);
        // Vielfache von 32, mindestens 32
        let w = (((w0 as f32 * k) / 32.0).round() as u32).max(1) * 32;
        let h = (((h0 as f32 * k) / 32.0).round() as u32).max(1) * 32;
        let small = image::imageops::resize(rgb, w, h, image::imageops::FilterType::Triangle);
        // BGR, (x/255 - mean) / std
        const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
        const STD: [f32; 3] = [0.229, 0.224, 0.225];
        let plane = (w * h) as usize;
        let mut data = vec![0f32; 3 * plane];
        for (i, p) in small.pixels().enumerate() {
            let bgr = [p[2], p[1], p[0]];
            for c in 0..3 {
                data[c * plane + i] = (bgr[c] as f32 / 255.0 - MEAN[c]) / STD[c];
            }
        }
        let input = Tensor::from_array(([1usize, 3, h as usize, w as usize], data))?;
        let out = self.det.run(ort::inputs![input])?;
        let (shape, prob) = out[0].try_extract_tensor::<f32>()?;
        let (ph, pw) = (shape[shape.len() - 2] as usize, shape[shape.len() - 1] as usize);
        let prob = prob.to_vec();
        let (sx, sy) = (w0 as f32 / pw as f32, h0 as f32 / ph as f32);
        // sx und sy unterscheiden sich nur durch das Runden auf Vielfache von 32
        let s = (sx + sy) / 2.0;
        Ok(components(&prob, pw, ph).into_iter().map(|b| RBox { cx: (b.cx + 0.5) * sx, cy: (b.cy + 0.5) * sy, w: b.w * s, h: b.h * s, ..b }).collect())
    }

    /// Eine Zeile lesen: (Text, Sicherheit 0..1)
    fn recognize(&mut self, crop: &RgbImage) -> Result<Option<(String, f32)>> {
        let (w, h) = (crop.width(), crop.height());
        if w < 4 || h < 4 {
            return Ok(None);
        }
        let plane = (w * h) as usize;
        let mut data = vec![0f32; 3 * plane];
        for (i, p) in crop.pixels().enumerate() {
            let bgr = [p[2], p[1], p[0]];
            for c in 0..3 {
                data[c * plane + i] = (bgr[c] as f32 / 255.0 - 0.5) / 0.5;
            }
        }
        let input = Tensor::from_array(([1usize, 3, h as usize, w as usize], data))?;
        let out = self.rec.run(ort::inputs![input])?;
        let (shape, v) = out[0].try_extract_tensor::<f32>()?;
        let (t, c) = (shape[1] as usize, shape[2] as usize);
        // Klassen: 0 = leer (CTC), dann das Verzeichnis, zuletzt evtl. das Leerzeichen
        let space = c == self.dict.len() + 2;
        let mut text = String::new();
        let (mut sum, mut n, mut prev) = (0f32, 0usize, 0usize);
        for s in 0..t {
            let row = &v[s * c..(s + 1) * c];
            let (mut bi, mut bv) = (0usize, f32::MIN);
            for (i, &x) in row.iter().enumerate() {
                if x > bv {
                    bv = x;
                    bi = i;
                }
            }
            if bi != 0 && bi != prev {
                if bi <= self.dict.len() {
                    text.push_str(&self.dict[bi - 1]);
                } else if space {
                    text.push(' ');
                }
                sum += bv;
                n += 1;
            }
            prev = bi;
        }
        if n == 0 {
            return Ok(None);
        }
        Ok(Some((text, sum / n as f32)))
    }
}

// ---------- 0.4.2 „Text“ im Betrachter: Ausschnitt eines Fotos lesen ----------
/// Kleine Ausschnitte vergroessern: so lang soll die laengere Seite mindestens sein (kleine Schrift wird lesbar)
const GRAB_MIN_LONG: u32 = 1000;
/// hoechstens so stark vergroessern
const GRAB_MAX_UP: f32 = 3.0;

/// Ausschnitt rect = [x, y, Breite, Hoehe] relativ zum (gedrehten) Bild; None = ganzes Bild
pub fn crop_rel(img: &DynamicImage, rect: Option<[f64; 4]>) -> Result<DynamicImage> {
    let (iw, ih) = (img.width() as f64, img.height() as f64);
    let Some(r) = rect else { return Ok(img.clone()) };
    if !r.iter().all(|v| v.is_finite()) {
        return Err(anyhow!("Ungültiger Ausschnitt."));
    }
    let x0 = (r[0].clamp(0.0, 1.0) * iw).floor();
    let y0 = (r[1].clamp(0.0, 1.0) * ih).floor();
    let x1 = ((r[0] + r[2]).clamp(0.0, 1.0) * iw).ceil();
    let y1 = ((r[1] + r[3]).clamp(0.0, 1.0) * ih).ceil();
    let (w, h) = ((x1 - x0).max(0.0) as u32, (y1 - y0).max(0.0) as u32);
    if w < 8 || h < 8 {
        return Err(anyhow!("Der Rahmen ist zu klein."));
    }
    Ok(img.crop_imm(x0 as u32, y0 as u32, w, h))
}

/// kleine Ausschnitte vergroessern (bis GRAB_MIN_LONG, hoechstens GRAB_MAX_UP-fach)
pub fn upscale_small(img: DynamicImage) -> DynamicImage {
    let long = img.width().max(img.height());
    if long >= GRAB_MIN_LONG {
        return img;
    }
    let k = (GRAB_MIN_LONG as f32 / long as f32).min(GRAB_MAX_UP);
    let (w, h) = (((img.width() as f32) * k).round() as u32, ((img.height() as f32) * k).round() as u32);
    img.resize_exact(w.max(1), h.max(1), image::imageops::FilterType::CatmullRom)
}

/// Typischer Lesefehler bei Betraegen: „9, 99“ -> „9,99“ (nur Ziffer, Komma/Punkt, Leerzeichen, genau zwei Ziffern)
fn fix_numbers(s: &str) -> String {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(\d)([,.]) (\d{2})\b").unwrap());
    RE.replace_all(s, "$1$2$3").into_owned()
}

fn mean_conf(p: &Page) -> f32 {
    if p.lines.is_empty() {
        return 0.0;
    }
    p.lines.iter().map(|l| l.conf).sum::<f32>() / p.lines.len() as f32
}

/// So viele Buchstaben braucht eine Lesung, um ohne Probieren der anderen Lagen zu gelten (ocr::read)
pub const GOOD_LETTERS: usize = 12;
fn letters(p: &Page) -> usize {
    p.text.chars().filter(|c| c.is_alphabetic()).count()
}

/// Guete einer Lesung: sichere Zeichen zaehlen
fn score(p: &Page) -> f32 {
    p.lines.iter().map(|l| l.conf * l.conf * l.text.chars().filter(|c| c.is_alphanumeric()).count() as f32).sum()
}

/// Zusammenhaengende Flaechen ueber der Schwelle -> gedrehte Rechtecke (in Koordinaten der Karte)
fn components(prob: &[f32], w: usize, h: usize) -> Vec<RBox> {
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    let mut pts: Vec<(u32, u32)> = Vec::new();
    for start in 0..w * h {
        if seen[start] || prob[start] < DET_THRESH {
            continue;
        }
        pts.clear();
        stack.push(start);
        seen[start] = true;
        let mut psum = 0f32;
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            pts.push((x as u32, y as u32));
            psum += prob[i];
            let mut push = |j: usize| {
                if !seen[j] && prob[j] >= DET_THRESH {
                    seen[j] = true;
                    stack.push(j);
                }
            };
            if x > 0 {
                push(i - 1);
            }
            if x + 1 < w {
                push(i + 1);
            }
            if y > 0 {
                push(i - w);
            }
            if y + 1 < h {
                push(i + w);
            }
        }
        if pts.len() < 10 || psum / (pts.len() as f32) < BOX_THRESH {
            continue;
        }
        if let Some(b) = rbox(&pts) {
            out.push(b);
        }
        if out.len() >= 1000 {
            break;
        }
    }
    out
}

/// Gedrehtes Rechteck um Punkte (Hauptachse), vergroessert wie bei PaddleOCR (Abstand = Flaeche·1,5 / Umfang)
fn rbox(pts: &[(u32, u32)]) -> Option<RBox> {
    let n = pts.len() as f32;
    let (mx, my) = pts.iter().fold((0f32, 0f32), |a, p| (a.0 + p.0 as f32, a.1 + p.1 as f32));
    let (mx, my) = (mx / n, my / n);
    let (mut cxx, mut cyy, mut cxy) = (0f32, 0f32, 0f32);
    for p in pts {
        let (dx, dy) = (p.0 as f32 - mx, p.1 as f32 - my);
        cxx += dx * dx;
        cyy += dy * dy;
        cxy += dx * dy;
    }
    let mut a = 0.5 * (2.0 * cxy).atan2(cxx - cyy);
    // Hauptachse nur bei laenglichen Flaechen (eine einzelne Ziffer „1“ hat keine Leserichtung);
    // fast waagrecht: genau waagrecht (sauberer Ausschnitt)
    let mid = (cxx + cyy) / 2.0;
    let r = (((cxx - cyy) / 2.0).powi(2) + cxy * cxy).sqrt();
    let elongated = (mid + r) > 3.0 * (mid - r).max(1e-6);
    if !elongated || a.abs() < 1.5f32.to_radians() {
        a = 0.0;
    }
    let (mut ux, mut uy) = (a.cos(), a.sin());
    if ux < 0.0 {
        ux = -ux;
        uy = -uy;
    }
    let (vx, vy) = (-uy, ux);
    let (mut u0, mut u1, mut v0, mut v1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for p in pts {
        let (dx, dy) = (p.0 as f32 - mx, p.1 as f32 - my);
        let (u, v) = (dx * ux + dy * uy, dx * vx + dy * vy);
        u0 = u0.min(u);
        u1 = u1.max(u);
        v0 = v0.min(v);
        v1 = v1.max(v);
    }
    // Pixel haben Ausdehnung 1
    let (w, h) = (u1 - u0 + 1.0, v1 - v0 + 1.0);
    if w.min(h) < 2.0 {
        return None;
    }
    let d = w * h * UNCLIP / (2.0 * (w + h));
    let (uc, vc) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
    Some(RBox { cx: mx + ux * uc + vx * vc, cy: my + uy * uc + vy * vc, w: w + 2.0 * d, h: h + 2.0 * d, ux, uy })
}

/// Zeile als gerades Bild mit 48 px Hoehe ausschneiden (bilinear); hochkante Zeilen werden gedreht
fn crop_line(img: &RgbImage, b: &RBox) -> RgbImage {
    let (mut ux, mut uy, mut bw, mut bh) = (b.ux, b.uy, b.w, b.h);
    if bh > bw * 2.5 {
        // senkrechte Schrift: Leserichtung von unten nach oben (wie PaddleOCR rot90)
        (ux, uy) = (uy, -ux);
        std::mem::swap(&mut bw, &mut bh);
        if ux < 0.0 {
            ux = -ux;
            uy = -uy;
        }
    }
    let (vx, vy) = (-uy, ux);
    let ow = ((REC_H as f32 * bw / bh.max(1.0)).round() as u32).clamp(8, REC_MAX_W);
    let oh = REC_H;
    let mut out = RgbImage::new(ow, oh);
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    for j in 0..oh {
        let fv = ((j as f32 + 0.5) / oh as f32 - 0.5) * bh;
        for i in 0..ow {
            let fu = ((i as f32 + 0.5) / ow as f32 - 0.5) * bw;
            let x = (b.cx + ux * fu + vx * fv - 0.5).clamp(0.0, iw - 1.0);
            let y = (b.cy + uy * fu + vy * fv - 0.5).clamp(0.0, ih - 1.0);
            out.put_pixel(i, j, image::Rgb(bilinear(img, x, y)));
        }
    }
    out
}

fn bilinear(img: &RgbImage, x: f32, y: f32) -> [u8; 3] {
    let (x0, y0) = (x.floor() as u32, y.floor() as u32);
    let (x1, y1) = ((x0 + 1).min(img.width() - 1), (y0 + 1).min(img.height() - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let (a, b, c, d) = (img.get_pixel(x0, y0), img.get_pixel(x1, y0), img.get_pixel(x0, y1), img.get_pixel(x1, y1));
    let mut o = [0u8; 3];
    for k in 0..3 {
        let top = a[k] as f32 * (1.0 - fx) + b[k] as f32 * fx;
        let bot = c[k] as f32 * (1.0 - fx) + d[k] as f32 * fx;
        o[k] = (top * (1.0 - fy) + bot * fy).round() as u8;
    }
    o
}

/// Teile (mit Rechteck in Pixeln) zu Zeilen ordnen -> (Text, Teile in Lesereihenfolge); grosse Luecken als Tab
fn assemble(found: Vec<(Line, RBox)>) -> (String, Vec<Line>) {
    // Schraeglage des Blatts: mittlerer Winkel der laenglichen, fast waagrechten Zeilen; Mittelpunkte
    // um diesen Winkel zurueckdrehen, dann liegen Teile derselben Zeile auf gleicher Hoehe
    let mut angles: Vec<f32> = found.iter().filter(|(l, b)| b.w > 3.0 * b.h && l.angle.abs() < 30.0).map(|(l, _)| l.angle).collect();
    angles.sort_by(f32::total_cmp);
    let skew = angles.get(angles.len() / 2).copied().unwrap_or(0.0).to_radians();
    let (s, c) = (skew.sin(), skew.cos());
    // (x, y, Breite, Hoehe) in Pixeln, entzerrt
    let geo: Vec<(f32, f32, f32, f32)> = found.iter().map(|(_, b)| (b.cx * c + b.cy * s, -b.cx * s + b.cy * c, b.w, b.h)).collect();
    let lines: Vec<&Line> = found.iter().map(|(l, _)| l).collect();
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by(|a, b| geo[*a].1.total_cmp(&geo[*b].1));
    // Zeilen bilden: ueberlappen sich zwei Teile senkrecht um mehr als die Haelfte, gehoeren sie zusammen
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for &i in &order {
        let g = geo[i];
        let hit = rows.iter_mut().rev().take(3).find(|r| {
            let o = geo[r[0]];
            let (a0, a1) = (g.1 - g.3 / 2.0, g.1 + g.3 / 2.0);
            let (b0, b1) = (o.1 - o.3 / 2.0, o.1 + o.3 / 2.0);
            (a1.min(b1) - a0.max(b0)) > 0.5 * g.3.min(o.3)
        });
        match hit {
            Some(r) => r.push(i),
            None => rows.push(vec![i]),
        }
    }
    let mut out = String::new();
    for r in &mut rows {
        r.sort_by(|a, b| geo[*a].0.total_cmp(&geo[*b].0));
        let mut prev_end: Option<f32> = None;
        for &i in r.iter() {
            let (l, g) = (&lines[i], geo[i]);
            let (start, end) = (g.0 - g.2 / 2.0, g.0 + g.2 / 2.0);
            if let Some(pe) = prev_end {
                out.push(if start - pe > 1.5 * g.3 { '\t' } else { ' ' });
            }
            out.push_str(&l.text);
            prev_end = Some(end);
        }
        out.push('\n');
    }
    let ordered = rows.iter().flatten().map(|&i| lines[i].clone()).collect();
    (out.trim_end().to_string(), ordered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grab_crop_and_upscale() {
        let img = DynamicImage::ImageRgb8(RgbImage::new(400, 200));
        let c = crop_rel(&img, Some([0.25, 0.5, 0.5, 0.5])).unwrap();
        assert_eq!((c.width(), c.height()), (200, 100));
        // ueber den Rand hinaus: abgeschnitten, kein Fehler
        let c = crop_rel(&img, Some([0.9, 0.9, 0.5, 0.5])).unwrap();
        assert_eq!((c.width(), c.height()), (40, 20));
        assert!(crop_rel(&img, Some([0.5, 0.5, 0.001, 0.5])).is_err(), "zu schmal");
        assert!(crop_rel(&img, Some([1.5, 0.0, 0.5, 1.0])).is_err(), "ganz ausserhalb");
        assert!(crop_rel(&img, Some([f64::NAN, 0.0, 1.0, 1.0])).is_err());
        assert_eq!(crop_rel(&img, None).unwrap().width(), 400);
        // klein -> vergroessert, hoechstens 3-fach
        let u = upscale_small(DynamicImage::ImageRgb8(RgbImage::new(200, 100)));
        assert_eq!((u.width(), u.height()), (600, 300));
        assert_eq!(upscale_small(DynamicImage::ImageRgb8(RgbImage::new(500, 100))).width(), 1000);
        assert_eq!(upscale_small(DynamicImage::ImageRgb8(RgbImage::new(1200, 100))).width(), 1200);
    }

    #[test]
    fn dict_and_boxes() {
        let d = read_dict("PostProcess:\n  name: CTCLabelDecode\n  character_dict:\n  - '0'\n  - ''''\n  - '\"'\n  - ä\n  - €\n").err();
        assert!(d.is_some(), "zu kurz");
        let mut yml = String::from("PostProcess:\n  character_dict:\n  - ''''\n  - '\"'\n  - ä\n");
        for i in 0..60 {
            yml.push_str(&format!("  - {}\n", char::from(b'A' + (i % 26) as u8)));
        }
        yml.push_str("Other: 1\n");
        let d = read_dict(&yml).unwrap();
        assert_eq!((&d[0][..], &d[1][..], &d[2][..], d.len()), ("'", "\"", "ä", 63));
        assert_eq!(fix_numbers("Summe EUR 34, 09 und 2, 53% · Köln, 12 Uhr · 1, 234"), "Summe EUR 34,09 und 2,53% · Köln, 12 Uhr · 1, 234");
        // schraeger Balken: Winkel und Laenge
        let pts: Vec<(u32, u32)> = (0..100u32).flat_map(|i| (0..6u32).map(move |k| (10 + i, 20 + i / 5 + k))).collect();
        let b = rbox(&pts).unwrap();
        assert!((b.uy.atan2(b.ux).to_degrees() - 11.3).abs() < 1.5, "{b:?}");
        assert!(b.w > 100.0 && b.h > 6.0 && b.h < 20.0, "{b:?}");
    }
}
