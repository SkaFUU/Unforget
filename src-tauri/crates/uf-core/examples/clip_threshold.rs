// Grenze fuer Treffer der Inhaltssuche bestimmen: Verteilung der Aehnlichkeiten je Suchbegriff und
// Kontaktboegen rund um die Grenze (12 knapp darueber | 12 knapp darunter).
//   cargo run --release -p uf-core --example clip_threshold -- <Modell> <Vorschaubilder> <Merkmale .emb> <Ausgabe> [k]
use anyhow::Result;
use image::{imageops::FilterType, RgbImage};
use std::path::{Path, PathBuf};
use uf_core::clip;

const QUERIES: &[&str] = &[
    "Traktor", "Pferd", "Auto", "Fahrrad", "Hund", "Katze", "Schnee", "Strand", "Berge", "Sonnenuntergang", "Hochzeit",
    "Geburtstagskuchen", "Weihnachtsbaum", "Dokument", "Bagger", "Kirche", "Heuballen", "Motorrad", "Vogel", "Kuh", "Baby", "Flugzeug",
    "Giraffe", "Eiffelturm",
];

fn walk(d: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(d) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().map(|x| x.eq_ignore_ascii_case("jpg")).unwrap_or(false) {
                out.push(p);
            }
        }
    }
}

fn tile(p: &Path, s: u32) -> RgbImage {
    let img = image::open(p).map(|i| i.to_rgb8()).unwrap_or_else(|_| RgbImage::new(s, s));
    let (w, h) = img.dimensions();
    let m = w.min(h);
    let c = image::imageops::crop_imm(&img, (w - m) / 2, (h - m) / 2, m, m).to_image();
    image::imageops::resize(&c, s, s, FilterType::Triangle)
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let (model, thumbs, embf, out) = (PathBuf::from(&a[1]), PathBuf::from(&a[2]), PathBuf::from(&a[3]), PathBuf::from(&a[4]));
    let k: f32 = a.get(5).and_then(|x| x.parse().ok()).unwrap_or(4.0);
    std::fs::create_dir_all(&out)?;
    let mut files = Vec::new();
    walk(&thumbs, &mut files);
    files.sort();
    let b = std::fs::read(&embf)?;
    let d = u32::from_le_bytes(b[..4].try_into()?) as usize;
    let v: Vec<f32> = b[4..].chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    let embs: Vec<&[f32]> = v.chunks(d).collect();
    let mut t = clip::Text::new(&model, 4)?;
    println!("{:<20} {:>6} {:>6} {:>6} | Anzahl ueber mean+kσ: k=3 k=4 k=5 k=6 | absolut >0.08 >0.10", "Begriff", "top1", "mean", "std");
    for (qi, q) in QUERIES.iter().enumerate() {
        let qe = t.embed(q)?;
        let mut sc: Vec<(f32, usize)> = embs.iter().enumerate().map(|(i, e)| (clip::dot(&qe, e), i)).collect();
        let n = sc.len() as f32;
        let mean = sc.iter().map(|x| x.0).sum::<f32>() / n;
        let std = (sc.iter().map(|x| (x.0 - mean).powi(2)).sum::<f32>() / n).sqrt();
        sc.sort_by(|a, b| b.0.total_cmp(&a.0));
        let cnt = |th: f32| sc.iter().take_while(|x| x.0 >= th).count();
        println!(
            "{:<20} {:>6.3} {:>6.3} {:>6.3} | {:>5} {:>4} {:>4} {:>4} | {:>5} {:>5}",
            q, sc[0].0, mean, std, cnt(mean + 3.0 * std), cnt(mean + 4.0 * std), cnt(mean + 5.0 * std), cnt(mean + 6.0 * std), cnt(0.08), cnt(0.10)
        );
        // Grenze: 12 knapp darueber, 12 knapp darunter
        let c = cnt(mean + k * std);
        let s = 96u32;
        let mut sheet = RgbImage::from_pixel(8 * s + 16, 3 * s, image::Rgb([40, 40, 40]));
        for j in 0..24usize {
            let r = if j < 12 { c.saturating_sub(12) + j } else { c + (j - 12) };
            if r >= sc.len() {
                continue;
            }
            let tl = tile(&files[sc[r].1], s);
            let (col, row) = if j < 12 { (j % 4, j / 4) } else { (4 + (j - 12) % 4, (j - 12) / 4) };
            let x = col as u32 * s + if col >= 4 { 16 } else { 0 };
            image::imageops::replace(&mut sheet, &tl, x as i64, (row as u32 * s) as i64);
        }
        sheet.save(out.join(format!("{qi:02}.jpg")))?;
    }
    Ok(())
}
