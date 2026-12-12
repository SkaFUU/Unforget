// Gesichtserkennung nativ mit ONNX Runtime – genaue Uebertragung des Workers aus Sort My Pictures (faces.js):
//   YuNet (MIT)       findet Gesichter und 5 Merkpunkte (Augen, Nase, Mundwinkel)
//   SFace (Apache 2)  berechnet aus dem ausgerichteten Gesicht 128 Merkmale zum Wiedererkennen
// Gleiche Modelle, gleiche Bildgroessen (1024 / 448), gleiche Schwellen, gleiche Ausrichtung auf 112×112,
// gleiche Qualitaetsformel – damit Gruppierung und gemerkte Personen genauso funktionieren wie bisher.
// Gerechnet wird auf der CPU (ein Thread je Detector, mehrere Detector parallel) oder ueber DirectML auf einer Grafikkarte.
use anyhow::{anyhow, Result};
use image::{codecs::jpeg::JpegEncoder, imageops::FilterType, DynamicImage, RgbImage};
use ort::session::Session;
use ort::value::Tensor;
use serde::Serialize;
use std::path::Path;
use std::sync::OnceLock;

/// Version des Verfahrens (2 = YuNet + SFace wie in Sort My Pictures)
pub const MODEL_VER: i64 = 2;
const MAX_SIDE: f64 = 1024.0;
const SMALL_SIDE: f32 = 448.0; // zweiter Durchgang fuer sehr grosse Gesichter
const SCORE: f32 = 0.75;
const NMS_IOU: f32 = 0.3;
const CROP: u32 = 72;
// Zielpunkte der Ausrichtung auf 112×112 (ArcFace-Vorlage)
const TEMPLATE: [[f32; 2]; 5] = [[38.2946, 51.6963], [73.5318, 51.5014], [56.0252, 71.7366], [41.5493, 92.3655], [70.7299, 92.2041]];

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum Device {
    Cpu,
    /// DirectML mit DXGI-Adapternummer
    Gpu(i32),
}

#[derive(Debug, Clone, Serialize)]
pub struct Face {
    /// [x, y, w, h] relativ 0..1
    pub bbox: [f32; 4],
    pub score: f32,
    pub q: f32,
    pub emb: Vec<f32>,
    /// 72×72 JPEG
    #[serde(skip)]
    pub crop: Vec<u8>,
}

#[derive(Debug, Clone)]
struct Det {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    score: f32,
    pts: [[f32; 2]; 5],
}

pub(crate) fn env() -> Result<&'static ort::environment::Environment> {
    static ENV: OnceLock<ort::environment::Environment> = OnceLock::new();
    if let Some(e) = ENV.get() {
        return Ok(e);
    }
    let e = ort::init().with_name("unforget").build().map_err(|e| anyhow!("ONNX Runtime: {e}"))?;
    Ok(ENV.get_or_init(|| e))
}

fn session(model: &[u8], dev: Device) -> Result<Session> {
    session_threads(model, dev, 1)
}

/// ONNX-Sitzung; threads = Rechenkerne auf der CPU (Gesichter: 1 je Arbeiter, Texterkennung: mehr)
pub(crate) fn session_threads(model: &[u8], dev: Device, threads: usize) -> Result<Session> {
    let e = |x: ort::Error<ort::session::builder::SessionBuilder>| anyhow!("ONNX Runtime: {x}");
    let mut b = Session::builder(env()?).map_err(|x| anyhow!("ONNX Runtime: {x}"))?;
    b = match dev {
        Device::Cpu => b.with_intra_threads(threads.max(1)).map_err(e)?,
        Device::Gpu(id) => crate::platform::gpu_provider(b, id)?,
    };
    b.commit_from_memory(model).map_err(|x| anyhow!("ONNX Runtime: {x}"))
}

pub struct Detector {
    det: Session,
    rec: Session,
    pub device: Device,
}

// ---------- Verkleinern genau wie Chrome (die Merkmale reagieren empfindlich auf die Pixel) ----------
// createImageBitmap(resizeQuality 'medium') = Skia "bilinear + naechste Mipmap-Stufe":
//   Stufen durch 2×2-Mittelwerte, die Stufe mit dem naechstliegenden Massstab, daraus bilinear.
// drawImage auf die Canvas (imageSmoothingQuality 'low') = rein bilinear, ohne Mipmaps.

/// Rein bilinear auf w×h (Pixelmitten, Rand festgehalten)
fn bilinear(src: &RgbImage, w: u32, h: u32) -> RgbImage {
    let (sx, sy) = (src.width() as f32 / w as f32, src.height() as f32 / h as f32);
    RgbImage::from_fn(w, h, |x, y| {
        let p = sample(src, (x as f32 + 0.5) * sx, (y as f32 + 0.5) * sy);
        image::Rgb([p[0].round() as u8, p[1].round() as u8, p[2].round() as u8])
    })
}

/// Eine Mipmap-Stufe: halbe Groesse aus 2×2-Mittelwerten (ungerade Kanten: letzte Zeile/Spalte doppelt)
fn half(src: &RgbImage) -> RgbImage {
    let (w, h) = ((src.width() / 2).max(1), (src.height() / 2).max(1));
    let (mw, mh) = (src.width() - 1, src.height() - 1);
    RgbImage::from_fn(w, h, |x, y| {
        let (x0, y0) = ((2 * x).min(mw), (2 * y).min(mh));
        let (x1, y1) = ((2 * x + 1).min(mw), (2 * y + 1).min(mh));
        let (a, b, c, d) = (src.get_pixel(x0, y0).0, src.get_pixel(x1, y0).0, src.get_pixel(x0, y1).0, src.get_pixel(x1, y1).0);
        let m = |k: usize| ((a[k] as u32 + b[k] as u32 + c[k] as u32 + d[k] as u32 + 2) / 4) as u8;
        image::Rgb([m(0), m(1), m(2)])
    })
}

/// Bilinear mit naechster Mipmap-Stufe (wie Skia kMedium)
fn mip_bilinear(src: &RgbImage, w: u32, h: u32) -> RgbImage {
    let scale = (w as f32 / src.width() as f32).max(h as f32 / src.height() as f32);
    let level = if scale < 1.0 { (1.0 / scale).log2().round().max(0.0) as u32 } else { 0 };
    let mut cur = std::borrow::Cow::Borrowed(src);
    for _ in 0..level {
        if cur.width() < 2 && cur.height() < 2 {
            break;
        }
        cur = std::borrow::Cow::Owned(half(&cur));
    }
    bilinear(&cur, w, h)
}

/// Nur zur Diagnose: verschiedene Verkleinerungen gegen Chrome vergleichen
pub fn resize_variant(src: &RgbImage, w: u32, h: u32, v: u8) -> RgbImage {
    use image::imageops::{resize, FilterType as F};
    match v {
        0 => mip_bilinear(src, w, h),
        1 => {
            // trilinear: zwischen den beiden naechsten Stufen mischen
            let scale = (w as f32 / src.width() as f32).max(h as f32 / src.height() as f32);
            let lod = (1.0 / scale).log2().max(0.0);
            let (l0, t) = (lod.floor() as u32, lod.fract());
            let mut a = src.clone();
            for _ in 0..l0 { a = half(&a); }
            let b = half(&a);
            let (x, y) = (bilinear(&a, w, h), bilinear(&b, w, h));
            RgbImage::from_fn(w, h, |i, j| {
                let (p, q) = (x.get_pixel(i, j).0, y.get_pixel(i, j).0);
                image::Rgb([0, 1, 2].map(|k| (p[k] as f32 * (1.0 - t) + q[k] as f32 * t).round() as u8))
            })
        }
        2 => resize(src, w, h, F::Triangle),
        3 => resize(src, w, h, F::CatmullRom),
        4 => resize(src, w, h, F::Lanczos3),
        5 => resize(src, w, h, F::Gaussian),
        6 => {
            // Mitchell (B=C=1/3) wie Skia kHigh: ueber Triangle-Vorstufe angenaehert ist zu ungenau – direkt per CatmullRom auf Mipmap
            let scale = (w as f32 / src.width() as f32).max(h as f32 / src.height() as f32);
            let level = (1.0 / scale).log2().floor().max(0.0) as u32;
            let mut a = src.clone();
            for _ in 0..level { a = half(&a); }
            resize(&a, w, h, F::CatmullRom)
        }
        _ => bilinear(src, w, h),
    }
}

/// Bild verkleinern wie im Browser: createImageBitmap(resizeWidth: 1024), dann laengere Seite hoechstens 1024
pub fn prepare(img: &DynamicImage) -> RgbImage {
    let rgb = img.to_rgb8();
    let (ow, oh) = (rgb.width() as f64, rgb.height() as f64);
    // Chrome: Hoehe = ceil(resizeWidth / Breite * Hoehe) in float (4000×3000 -> 1024×769)
    let (w1, h1) = (MAX_SIDE as u32, (((MAX_SIDE as f32 / ow as f32) * oh as f32).ceil() as u32).max(1));
    // Pixelgenau laesst sich Chromes Verkleinern nicht nachbauen; der Flaechenfilter (Triangle) kommt am naechsten
    // (gemessen: mittlere Abweichung 1.8 von 255) und ist das sauberere Verfahren. Vergleich: tools/compare-faces
    let bmp = image::imageops::resize(&rgb, w1, h1, FilterType::Triangle);
    let s = (MAX_SIDE / (w1.max(h1) as f64)).min(1.0);
    if s >= 1.0 {
        return bmp;
    }
    let (w, h) = (((w1 as f64 * s).round() as u32).max(1), ((h1 as f64 * s).round() as u32).max(1));
    bilinear(&bmp, w, h)
}

/// Bild -> Tensor [1,3,H,W] mit Werten 0..255 (BGR fuer YuNet, RGB fuer SFace), rechts/unten mit 0 aufgefuellt
fn tensor(img: &RgbImage, pw: u32, ph: u32, bgr: bool) -> Vec<f32> {
    let n = (pw * ph) as usize;
    let mut f = vec![0f32; 3 * n];
    let (r, b) = if bgr { (2, 0) } else { (0, 2) };
    for (x, y, p) in img.enumerate_pixels() {
        if x >= pw || y >= ph {
            continue;
        }
        let i = (y * pw + x) as usize;
        f[r * n + i] = p[0] as f32;
        f[n + i] = p[1] as f32;
        f[b * n + i] = p[2] as f32;
    }
    f
}

fn iou(a: &Det, b: &Det) -> f32 {
    let x1 = a.x.max(b.x);
    let y1 = a.y.max(b.y);
    let x2 = (a.x + a.w).min(b.x + b.w);
    let y2 = (a.y + a.h).min(b.y + b.h);
    let i = (x2 - x1).max(0.0) * (y2 - y1).max(0.0);
    i / (a.w * a.h + b.w * b.h - i)
}

fn nms(mut list: Vec<Det>) -> Vec<Det> {
    list.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    let mut keep: Vec<Det> = Vec::new();
    for d in list {
        if keep.iter().all(|k| iou(k, &d) < NMS_IOU) {
            keep.push(d);
        }
    }
    keep
}

// Bilinear abtasten wie die Canvas (Pixelmitten bei +0.5, am Rand festgehalten)
#[inline]
fn sample(img: &RgbImage, x: f32, y: f32) -> [f32; 3] {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let x = x - 0.5;
    let y = y - 0.5;
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let px = |xx: i32, yy: i32| img.get_pixel(xx.clamp(0, w - 1) as u32, yy.clamp(0, h - 1) as u32).0;
    let (a, b, c, d) = (px(x0, y0), px(x0 + 1, y0), px(x0, y0 + 1), px(x0 + 1, y0 + 1));
    let mut o = [0f32; 3];
    for k in 0..3 {
        let top = a[k] as f32 * (1.0 - fx) + b[k] as f32 * fx;
        let bot = c[k] as f32 * (1.0 - fx) + d[k] as f32 * fx;
        o[k] = top * (1.0 - fy) + bot * fy;
    }
    o
}

/// Aehnlichkeitstransformation (Drehung, Skalierung, Verschiebung), die die Merkpunkte auf die Vorlage legt.
/// Ergebnis wie Canvas setTransform(a, b, c, d, e, f): x' = a·x + c·y + e, y' = b·x + d·y + f
fn similarity(pts: &[[f32; 2]; 5]) -> [f32; 6] {
    let n = 5.0;
    let (mut sx, mut sy, mut dx, mut dy) = (0.0, 0.0, 0.0, 0.0);
    for i in 0..5 {
        sx += pts[i][0];
        sy += pts[i][1];
        dx += TEMPLATE[i][0];
        dy += TEMPLATE[i][1];
    }
    sx /= n;
    sy /= n;
    dx /= n;
    dy /= n;
    let (mut n1, mut n2, mut den) = (0.0, 0.0, 0.0);
    for i in 0..5 {
        let (px, py) = (pts[i][0] - sx, pts[i][1] - sy);
        let (qx, qy) = (TEMPLATE[i][0] - dx, TEMPLATE[i][1] - dy);
        n1 += px * qx + py * qy;
        n2 += px * qy - py * qx;
        den += px * px + py * py;
    }
    let a = n1 / den;
    let b = n2 / den;
    [a, b, -b, a, dx - (a * sx - b * sy), dy - (b * sx + a * sy)]
}

/// Ausgerichtetes Gesicht 112×112 als RGB-Tensor (ausserhalb des Bildes schwarz)
fn align(img: &RgbImage, m: [f32; 6]) -> Vec<f32> {
    let [a, b, c, d, e, f] = m;
    let det = a * d - b * c;
    let (w, h) = (img.width() as f32, img.height() as f32);
    let n = 112 * 112;
    let mut t = vec![0f32; 3 * n];
    for v in 0..112 {
        for u in 0..112 {
            let (xu, yv) = (u as f32 + 0.5 - e, v as f32 + 0.5 - f);
            let x = (d * xu - c * yv) / det;
            let y = (-b * xu + a * yv) / det;
            if x < 0.0 || y < 0.0 || x >= w || y >= h {
                continue;
            }
            let p = sample(img, x, y);
            let i = v * 112 + u;
            t[i] = p[0];
            t[n + i] = p[1];
            t[2 * n + i] = p[2];
        }
    }
    t
}

/// Ausschnitt fuer ein Gesicht mit Box in Bildanteilen (x, y, w, h; 0..1) – wie bei der Erkennung
pub fn crop_norm(img: &RgbImage, b: [f64; 4]) -> Result<Vec<u8>> {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let d = Det { x: b[0] as f32 * w, y: b[1] as f32 * h, w: b[2] as f32 * w, h: b[3] as f32 * h, score: 0.0, pts: [[0.0; 2]; 5] };
    crop(img, &d)
}

/// Ausschnitt etwas groesser als die Box, quadratisch, 72×72, hellgrauer Rand ausserhalb
fn crop(img: &RgbImage, d: &Det) -> Result<Vec<u8>> {
    let side = d.w.max(d.h) * 1.3;
    let (x0, y0) = (d.x + d.w / 2.0 - side / 2.0, d.y + d.h / 2.0 - side / 2.0);
    let (w, h) = (img.width() as f32, img.height() as f32);
    let k = side / CROP as f32;
    let mut out = RgbImage::from_pixel(CROP, CROP, image::Rgb([221, 221, 221]));
    for v in 0..CROP {
        for u in 0..CROP {
            let x = x0 + (u as f32 + 0.5) * k;
            let y = y0 + (v as f32 + 0.5) * k;
            if x < 0.0 || y < 0.0 || x >= w || y >= h {
                continue;
            }
            let p = sample(img, x, y);
            out.put_pixel(u, v, image::Rgb([p[0].round() as u8, p[1].round() as u8, p[2].round() as u8]));
        }
    }
    let mut buf = Vec::new();
    JpegEncoder::new_with_quality(&mut buf, 75).encode_image(&out)?;
    Ok(buf)
}

impl Detector {
    pub fn new(models: &Path, device: Device) -> Result<Detector> {
        let yunet = std::fs::read(models.join("yunet.onnx"))?;
        let sface = std::fs::read(models.join("sface.onnx"))?;
        // SFace (int8, blockweise quantisiert) laeuft mit DirectML nicht – und soll es auch nicht: auf der CPU bleiben
        // die Merkmale genau dieselben wie in Sort My Pictures (gemerkte Personen passen weiter). Die teure Suche
        // auf dem ganzen Bild (YuNet) kommt auf die Grafikkarte, SFace rechnet nur das kleine 112×112-Gesicht.
        Ok(Detector { det: session(&yunet, device)?, rec: session(&sface, Device::Cpu)?, device })
    }

    /// YuNet auf dem Bild (Seiten auf Vielfache von 32 aufgefuellt); f rechnet in Koordinaten von img um
    fn run_detector(&mut self, img: &RgbImage, f: f32) -> Result<Vec<Det>> {
        let (w, h) = (img.width(), img.height());
        let (pw, ph) = (w.div_ceil(32) * 32, h.div_ceil(32) * 32);
        let input = Tensor::from_array(([1usize, 3, ph as usize, pw as usize], tensor(img, pw, ph, true)))?;
        let out = self.det.run(ort::inputs![input])?;
        let mut found = Vec::new();
        for s in [8u32, 16, 32] {
            let get = |name: String| -> Result<Vec<f32>> { Ok(out[name.as_str()].try_extract_tensor::<f32>()?.1.to_vec()) };
            let cls = get(format!("cls_{s}"))?;
            let obj = get(format!("obj_{s}"))?;
            let bx = get(format!("bbox_{s}"))?;
            let kps = get(format!("kps_{s}"))?;
            let cols = (pw / s) as usize;
            let sf = s as f32;
            for i in 0..cls.len() {
                let score = (cls[i].clamp(0.0, 1.0) * obj[i].clamp(0.0, 1.0)).sqrt();
                if score < SCORE {
                    continue;
                }
                let (r, c) = ((i / cols) as f32, (i % cols) as f32);
                let cx = (c + bx[i * 4]) * sf;
                let cy = (r + bx[i * 4 + 1]) * sf;
                let bw = bx[i * 4 + 2].exp() * sf;
                let bh = bx[i * 4 + 3].exp() * sf;
                let mut pts = [[0f32; 2]; 5];
                for (k, p) in pts.iter_mut().enumerate() {
                    *p = [(kps[i * 10 + 2 * k] + c) * sf * f, (kps[i * 10 + 2 * k + 1] + r) * sf * f];
                }
                found.push(Det { x: (cx - bw / 2.0) * f, y: (cy - bh / 2.0) * f, w: bw * f, h: bh * f, score, pts });
            }
        }
        Ok(found)
    }

    /// Gesichter in einem (schon gedrehten) Bild. min_size: Mindestgroesse bezogen auf 1280 px Bildbreite
    pub fn detect(&mut self, original: &DynamicImage, min_size: f32) -> Result<Vec<Face>> {
        self.detect_prepared(&prepare(original), min_size)
    }

    /// Wie detect, aber mit schon verkleinertem Bild (prepare)
    pub fn detect_prepared(&mut self, img: &RgbImage, min_size: f32) -> Result<Vec<Face>> {
        let img = img.clone();
        let (w, h) = (img.width() as f32, img.height() as f32);
        let mut found = self.run_detector(&img, 1.0)?;
        let k = SMALL_SIDE / w.max(h);
        if k < 0.8 {
            let small = bilinear(&img, (w * k).round() as u32, (h * k).round() as u32);
            found.extend(self.run_detector(&small, 1.0 / k)?);
        }
        let found = nms(found);
        let mut out = Vec::new();
        for d in found {
            if d.w.min(d.h) < min_size * w / 1280.0 {
                continue;
            }
            let t = align(&img, similarity(&d.pts));
            let input = Tensor::from_array(([1usize, 3, 112, 112], t))?;
            let r = self.rec.run(ort::inputs![input])?;
            let mut v = r[0].try_extract_tensor::<f32>()?.1.to_vec();
            let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
            v.iter_mut().for_each(|x| *x /= norm);
            // Qualitaet: Sicherheit, Groesse; seitliche Gesichter (Nase weit weg von der Augenmitte) zaehlen weniger
            let eye = ((d.pts[1][0] - d.pts[0][0]).powi(2) + (d.pts[1][1] - d.pts[0][1]).powi(2)).sqrt().max(1.0);
            let off = (d.pts[2][0] - (d.pts[0][0] + d.pts[1][0]) / 2.0).abs() / eye;
            let q = d.score * (d.w.min(d.h) / 64.0).min(1.0) * (1.0 - off).max(0.2);
            out.push(Face {
                bbox: [d.x / w, d.y / h, d.w / w, d.h / h],
                score: d.score,
                q: (q * 1000.0).round() / 1000.0,
                emb: v,
                crop: crop(&img, &d)?,
            });
        }
        Ok(out)
    }
}

/// Laesst sich das Modell auf dem Geraet laden? (Diagnose)
pub fn probe(model: &Path, dev: Device) -> Result<()> {
    session(&std::fs::read(model)?, dev).map(|_| ())
}

/// Grafikkarten fuer die Auswahl (DirectML-Adapternummer, Name)
pub fn gpus() -> Vec<(i32, String)> {
    crate::platform::gpus()
}
