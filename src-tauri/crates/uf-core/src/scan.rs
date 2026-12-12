// Dokument im Foto finden und gerade ziehen („nur das Dokument, ohne Hintergrund“):
// helles, wenig farbiges Papier vom Hintergrund trennen (Otsu), Luecken der Schrift schliessen, groesste Flaeche,
// vier Ecken (Extrempunkte), pruefen, ob es wirklich ein Viereck ist, dann perspektivisch entzerren und aufhellen.
// Ohne zusaetzliche Bibliothek. Das Original bleibt immer unveraendert.
use image::{GrayImage, Luma, RgbImage};

/// Ecken relativ 0..1: oben links, oben rechts, unten rechts, unten links
pub type Quad = [(f32, f32); 4];

const SMALL: u32 = 480;

/// Dokument im Bild suchen. None = keines gefunden (oder es fuellt das Bild ohnehin fast ganz)
pub fn detect(img: &RgbImage) -> Option<Quad> {
    why(img).ok()
}

/// wie detect, mit dem Grund fuer „keines“ (zum Abstimmen, examples/scan_test.rs)
pub fn why(img: &RgbImage) -> Result<Quad, String> {
    let (w, h) = img.dimensions();
    let k = (SMALL as f32 / w.max(h) as f32).min(1.0);
    let (sw, sh) = (((w as f32 * k) as u32).max(8), ((h as f32 * k) as u32).max(8));
    let small = image::imageops::resize(img, sw, sh, image::imageops::FilterType::Triangle);
    // Papier: hell und wenig Farbe
    let mut g = GrayImage::new(sw, sh);
    for (x, y, p) in small.enumerate_pixels() {
        let (r, gg, b) = (p[0] as f32, p[1] as f32, p[2] as f32);
        let mx = r.max(gg).max(b);
        let mn = r.min(gg).min(b);
        let v = mx - 0.8 * (mx - mn);
        g.put_pixel(x, y, Luma([v.clamp(0.0, 255.0) as u8]));
    }
    let g = image::imageops::blur(&g, 1.5);
    let t = otsu(&g);
    let mut m: Vec<bool> = g.pixels().map(|p| p[0] > t).collect();
    // Schrift und Linien im Papier schliessen, kleine helle Flecken im Hintergrund oeffnen
    let r = (sw.max(sh) / 80).max(2) as i32;
    m = dilate(&m, sw, sh, r);
    m = erode(&m, sw, sh, r * 2);
    m = dilate(&m, sw, sh, r);
    let (comp, area) = largest(&m, sw, sh).ok_or("keine helle Flaeche")?;
    let total = (sw * sh) as f32;
    let frac = area as f32 / total;
    if !(0.12..=0.93).contains(&frac) {
        return Err(format!("Flaeche {frac:.2}"));
    }
    // Papier am Bildrand: an einer Seite oder zwei benachbarten ist das in Ordnung (dort wird am Rand geschnitten);
    // an gegenueberliegenden oder drei Seiten fuellt es das Bild (oder mehrere Blaetter liegen aneinander) – dann nichts
    let cnt = |n: u32, f: &dyn Fn(u32) -> usize| (0..n).filter(|&i| comp[f(i)]).count() as f32 / n as f32 > 0.10;
    let top = cnt(sw, &|x| x as usize);
    let bottom = cnt(sw, &|x| ((sh - 1) * sw + x) as usize);
    let left = cnt(sh, &|y| (y * sw) as usize);
    let right = cnt(sh, &|y| (y * sw + sw - 1) as usize);
    if (top && bottom) || (left && right) || [top, bottom, left, right].iter().filter(|b| **b).count() >= 3 {
        return Err(format!("Rand oben {top} unten {bottom} links {left} rechts {right}"));
    }
    // Ecken: Extrempunkte von x+y und x-y
    let (mut tl, mut br, mut tr, mut bl) = ((0f32, 0f32, f32::MAX), (0f32, 0f32, f32::MIN), (0f32, 0f32, f32::MIN), (0f32, 0f32, f32::MAX));
    for (i, &on) in comp.iter().enumerate() {
        if !on {
            continue;
        }
        let (x, y) = ((i as u32 % sw) as f32, (i as u32 / sw) as f32);
        let (s, d) = (x + y, x - y);
        if s < tl.2 { tl = (x, y, s) }
        if s > br.2 { br = (x, y, s) }
        if d > tr.2 { tr = (x, y, d) }
        if d < bl.2 { bl = (x, y, d) }
    }
    let q = [(tl.0, tl.1), (tr.0, tr.1), (br.0, br.1), (bl.0, bl.1)];
    // wirklich ein Viereck? Flaeche des Vierecks ~ Flaeche des Papiers, Seiten nicht zu kurz, konvex
    let qa = poly_area(&q);
    if qa <= 0.0 || !(0.88..=1.12).contains(&(area as f32 / qa)) || !convex(&q) {
        return Err(format!("kein Viereck: Flaeche/Viereck {:.2}, konvex {}", area as f32 / qa.max(1.0), convex(&q)));
    }
    let side = |a: (f32, f32), b: (f32, f32)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
    if (0..4).any(|i| side(q[i], q[(i + 1) % 4]) < sw.min(sh) as f32 * 0.2) {
        return Err("Seite zu kurz".into());
    }
    // jede Kante muss eine echte Kante sein: knapp innen Papier, knapp aussen Hintergrund
    let (cx, cy) = (q.iter().map(|p| p.0).sum::<f32>() / 4.0, q.iter().map(|p| p.1).sum::<f32>() / 4.0);
    let off = (sw.min(sh) as f32 * 0.025).max(2.0);
    let at = |x: f32, y: f32| -> Option<bool> {
        if x < 0.0 || y < 0.0 || x >= sw as f32 || y >= sh as f32 {
            None
        } else {
            Some(comp[(y as u32 * sw + x as u32) as usize])
        }
    };
    for i in 0..4 {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        let (mut inside, mut outside, mut n_in, mut n_out) = (0, 0, 0, 0);
        for s in 1..20 {
            let f = s as f32 / 20.0;
            let (x, y) = (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
            // Richtung zur Mitte
            let (dx, dy) = (cx - x, cy - y);
            let l = (dx * dx + dy * dy).sqrt().max(1e-3);
            let (ux, uy) = (dx / l * off, dy / l * off);
            if let Some(v) = at(x + ux, y + uy) {
                n_in += 1;
                inside += v as i32;
            }
            if let Some(v) = at(x - ux, y - uy) {
                n_out += 1;
                outside += v as i32;
            }
        }
        if n_in == 0 || (inside as f32) < 0.85 * n_in as f32 || (n_out > 0 && (outside as f32) > 0.3 * n_out as f32) {
            return Err(format!("Kante {i}: innen {inside}/{n_in}, aussen {outside}/{n_out}"));
        }
    }
    Ok(q.map(|(x, y)| ((x + 0.5) / sw as f32, (y + 0.5) / sh as f32)))
}

/// Entzerren: Viereck -> Rechteck (Seitenverhaeltnis aus den Kantenlaengen), laengere Seite hoechstens max_side
pub fn warp(img: &RgbImage, q: &Quad, max_side: u32) -> RgbImage {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let p: Vec<(f32, f32)> = q.iter().map(|&(x, y)| (x * w, y * h)).collect();
    let d = |a: (f32, f32), b: (f32, f32)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
    let mut ow = d(p[0], p[1]).max(d(p[3], p[2]));
    let mut oh = d(p[0], p[3]).max(d(p[1], p[2]));
    let s = (max_side as f32 / ow.max(oh)).min(1.0);
    ow *= s;
    oh *= s;
    let (ow, oh) = ((ow as u32).max(1), (oh as u32).max(1));
    // Abbildung Ziel-Rechteck -> Quell-Viereck
    let hm = homography(&[(0.0, 0.0), (ow as f32, 0.0), (ow as f32, oh as f32), (0.0, oh as f32)], &[p[0], p[1], p[2], p[3]]);
    let mut out = RgbImage::new(ow, oh);
    for y in 0..oh {
        for x in 0..ow {
            let (fx, fy) = (x as f64 + 0.5, y as f64 + 0.5);
            let z = hm[6] * fx + hm[7] * fy + 1.0;
            let sx = ((hm[0] * fx + hm[1] * fy + hm[2]) / z) as f32;
            let sy = ((hm[3] * fx + hm[4] * fy + hm[5]) / z) as f32;
            out.put_pixel(x, y, bilinear(img, sx, sy));
        }
    }
    out
}

/// Aufhellen: je Kanal so strecken, dass das Papier (helle 5 %) weiss wird
pub fn enhance(img: &mut RgbImage) {
    for c in 0..3 {
        let mut hist = [0u32; 256];
        for p in img.pixels() {
            hist[p[c] as usize] += 1;
        }
        let n = img.width() * img.height();
        let (mut acc, mut hi) = (0u32, 255usize);
        for v in (0..256).rev() {
            acc += hist[v];
            if acc >= n / 20 {
                hi = v;
                break;
            }
        }
        if hi < 60 {
            continue;
        }
        let f = 255.0 / hi as f32;
        for p in img.pixels_mut() {
            p[c] = (p[c] as f32 * f).min(255.0) as u8;
        }
    }
}

fn bilinear(img: &RgbImage, x: f32, y: f32) -> image::Rgb<u8> {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let (x, y) = (x - 0.5, y - 0.5);
    let (x0, y0) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let px = |xx: i32, yy: i32| *img.get_pixel(xx.clamp(0, w - 1) as u32, yy.clamp(0, h - 1) as u32);
    let (a, b, c, d) = (px(x0, y0), px(x0 + 1, y0), px(x0, y0 + 1), px(x0 + 1, y0 + 1));
    let mut o = [0u8; 3];
    for i in 0..3 {
        let top = a[i] as f32 * (1.0 - fx) + b[i] as f32 * fx;
        let bot = c[i] as f32 * (1.0 - fx) + d[i] as f32 * fx;
        o[i] = (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 255.0) as u8;
    }
    image::Rgb(o)
}

/// 3x3-Abbildung (h22 = 1) aus vier Punktpaaren src -> dst
fn homography(src: &[(f32, f32); 4], dst: &[(f32, f32); 4]) -> [f64; 8] {
    let mut a = [[0f64; 9]; 8];
    for i in 0..4 {
        let (x, y) = (src[i].0 as f64, src[i].1 as f64);
        let (u, v) = (dst[i].0 as f64, dst[i].1 as f64);
        a[2 * i] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        a[2 * i + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    // Gauss mit Pivotsuche
    for col in 0..8 {
        let piv = (col..8).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs())).unwrap();
        a.swap(col, piv);
        let p = a[col][col];
        if p.abs() < 1e-12 {
            continue;
        }
        for k in col..9 {
            a[col][k] /= p;
        }
        for r in 0..8 {
            if r != col {
                let f = a[r][col];
                for k in col..9 {
                    a[r][k] -= f * a[col][k];
                }
            }
        }
    }
    let mut hm = [0f64; 8];
    for i in 0..8 {
        hm[i] = a[i][8];
    }
    hm
}

fn otsu(g: &GrayImage) -> u8 {
    let mut hist = [0f64; 256];
    for p in g.pixels() {
        hist[p[0] as usize] += 1.0;
    }
    let n: f64 = hist.iter().sum();
    let sum: f64 = hist.iter().enumerate().map(|(i, h)| i as f64 * h).sum();
    let (mut wb, mut sb, mut best, mut t) = (0f64, 0f64, -1f64, 128u8);
    for i in 0..256 {
        wb += hist[i];
        if wb == 0.0 {
            continue;
        }
        let wf = n - wb;
        if wf == 0.0 {
            break;
        }
        sb += i as f64 * hist[i];
        let (mb, mf) = (sb / wb, (sum - sb) / wf);
        let v = wb * wf * (mb - mf).powi(2);
        if v > best {
            best = v;
            t = i as u8;
        }
    }
    t
}

fn morph(m: &[bool], w: u32, h: u32, r: i32, on: bool) -> Vec<bool> {
    // getrennt waagrecht und senkrecht (Quadrat), schnell genug fuer kleine Bilder
    let (w, h) = (w as i32, h as i32);
    let pass = |src: &[bool], horiz: bool| -> Vec<bool> {
        let mut out = vec![!on; src.len()];
        for y in 0..h {
            for x in 0..w {
                let mut hit = false;
                for d in -r..=r {
                    let (xx, yy) = if horiz { (x + d, y) } else { (x, y + d) };
                    if xx < 0 || yy < 0 || xx >= w || yy >= h {
                        continue;
                    }
                    if src[(yy * w + xx) as usize] == on {
                        hit = true;
                        break;
                    }
                }
                out[(y * w + x) as usize] = if hit { on } else { !on };
            }
        }
        out
    };
    pass(&pass(m, true), false)
}
fn dilate(m: &[bool], w: u32, h: u32, r: i32) -> Vec<bool> {
    morph(m, w, h, r, true)
}
fn erode(m: &[bool], w: u32, h: u32, r: i32) -> Vec<bool> {
    morph(m, w, h, r, false)
}

/// groesste zusammenhaengende Flaeche (Maske, Pixelzahl)
fn largest(m: &[bool], w: u32, h: u32) -> Option<(Vec<bool>, usize)> {
    let (w, h) = (w as usize, h as usize);
    let mut lab = vec![0u32; m.len()];
    let (mut best, mut best_n, mut next) = (0u32, 0usize, 1u32);
    let mut stack = Vec::new();
    for s in 0..m.len() {
        if !m[s] || lab[s] != 0 {
            continue;
        }
        let mut n = 0;
        lab[s] = next;
        stack.push(s);
        while let Some(i) = stack.pop() {
            n += 1;
            let (x, y) = (i % w, i / w);
            let mut go = |j: usize| {
                if m[j] && lab[j] == 0 {
                    lab[j] = next;
                    stack.push(j);
                }
            };
            if x > 0 { go(i - 1) }
            if x + 1 < w { go(i + 1) }
            if y > 0 { go(i - w) }
            if y + 1 < h { go(i + w) }
        }
        if n > best_n {
            best_n = n;
            best = next;
        }
        next += 1;
    }
    if best_n == 0 {
        return None;
    }
    Some((lab.iter().map(|&l| l == best).collect(), best_n))
}

fn poly_area(q: &[(f32, f32); 4]) -> f32 {
    let mut a = 0.0;
    for i in 0..4 {
        let (p, n) = (q[i], q[(i + 1) % 4]);
        a += p.0 * n.1 - n.0 * p.1;
    }
    a / 2.0
}

fn convex(q: &[(f32, f32); 4]) -> bool {
    let mut sign = 0.0f32;
    for i in 0..4 {
        let (a, b, c) = (q[i], q[(i + 1) % 4], q[(i + 2) % 4]);
        let z = (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0);
        if z.abs() < 1e-6 {
            return false;
        }
        if sign == 0.0 {
            sign = z.signum();
        } else if z.signum() != sign {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Papier mit Schriftzeilen, gedreht und perspektivisch verzerrt auf einem Holztisch
    fn photo(corners: [(f32, f32); 4]) -> RgbImage {
        let (w, h) = (900u32, 1200u32);
        let mut img = RgbImage::from_fn(w, h, |x, y| image::Rgb([(110 + (x / 7 % 9) * 3) as u8, (80 + (y / 11 % 5) * 4) as u8, 55]));
        // Papier 600x850 mit Text -> auf das Viereck abbilden (Rueckabbildung je Pixel)
        let (pw, ph) = (600.0f32, 850.0f32);
        let dst: [(f32, f32); 4] = corners.map(|(x, y)| (x * w as f32, y * h as f32));
        let hm = homography(&dst, &[(0.0, 0.0), (pw, 0.0), (pw, ph), (0.0, ph)]);
        for y in 0..h {
            for x in 0..w {
                let (fx, fy) = (x as f64, y as f64);
                let z = hm[6] * fx + hm[7] * fy + 1.0;
                let u = (hm[0] * fx + hm[1] * fy + hm[2]) / z;
                let v = (hm[3] * fx + hm[4] * fy + hm[5]) / z;
                if (0.0..pw as f64).contains(&u) && (0.0..ph as f64).contains(&v) {
                    let text = (v as i32 % 40) < 8 && (60.0..540.0).contains(&u) && v > 80.0;
                    img.put_pixel(x, y, if text { image::Rgb([30, 30, 30]) } else { image::Rgb([236, 234, 226]) });
                }
            }
        }
        img
    }

    #[test]
    fn finds_paper() {
        let c = [(0.18, 0.12), (0.83, 0.17), (0.78, 0.86), (0.12, 0.80)];
        let img = photo(c);
        let q = detect(&img).expect("Papier gefunden");
        for i in 0..4 {
            assert!((q[i].0 - c[i].0).abs() < 0.03 && (q[i].1 - c[i].1).abs() < 0.03, "Ecke {i}: {:?} statt {:?}", q[i], c[i]);
        }
        let out = warp(&img, &q, 1600);
        // Seitenverhaeltnis etwa wie das Papier (600 x 850)
        let r = out.height() as f32 / out.width() as f32;
        assert!((r - 850.0 / 600.0).abs() < 0.12, "{}x{}", out.width(), out.height());
        // Rand des Ergebnisses ist Papier, nicht Tisch
        let p = out.get_pixel(out.width() / 2, 6);
        assert!(p[0] > 200 && p[2] > 190, "{p:?}");
        // kein Papier: Tisch allein; Papier fuellt das Bild: nichts zu tun
        assert!(detect(&RgbImage::from_pixel(600, 800, image::Rgb([120, 90, 60]))).is_none());
        assert!(detect(&photo([(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)])).is_none());
    }
}
