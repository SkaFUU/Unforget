// Vergleich mehrsprachiger Inhaltssuch-Modelle an echten Vorschaubildern.
//   cargo run --release -p uf-core --example clip_compare -- <Modelle> <Vorschaubilder> <Ausgabe> [Modell,Modell..]
// Rechnet je Modell die Bildmerkmale (zwischengespeichert in <Ausgabe>/<Modell>.emb), dann je Suchbegriff die
// besten 12 Treffer jedes Modells und legt eine Kontaktbogen-Datei an: Modelle nebeneinander (Reihenfolge wie angegeben).
use anyhow::Result;
use image::{imageops::FilterType, RgbImage};
use rayon::prelude::*;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;
use uf_core::clip;

const QUERIES: &[&str] = &[
    "Traktor", "tractor", "Mähdrescher", "Pferd", "cheval", "Kuh", "Hund", "Katze", "Auto", "rotes Auto", "Fahrrad",
    "Baum", "Blumen", "Schnee", "Kinder spielen im Schnee", "Strand", "Berge", "Sonnenuntergang", "Hochzeit",
    "Geburtstagskuchen", "Weihnachtsbaum", "Feuerwerk", "Essen auf dem Teller", "Dokument", "Bildschirmfoto",
    "Baustelle", "Bagger", "Kirche", "Wald", "See", "trattore", "drvo", "Heuballen", "Motorrad", "Vogel",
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

fn load_emb(p: &Path, n: usize) -> Option<Vec<Vec<f32>>> {
    let b = std::fs::read(p).ok()?;
    let d = u32::from_le_bytes(b[..4].try_into().ok()?) as usize;
    let v: Vec<f32> = b[4..].chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    if v.len() != n * d {
        return None;
    }
    Some(v.chunks(d).map(|c| c.to_vec()).collect())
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
    let (models, thumbs, out) = (PathBuf::from(&a[1]), PathBuf::from(&a[2]), PathBuf::from(&a[3]));
    let names: Vec<String> = a.get(4).map(|s| s.split(',').map(String::from).collect()).unwrap_or_else(|| vec!["siglip2".into(), "mclip".into(), "xlmr".into()]);
    std::fs::create_dir_all(out.join("sheets"))?;
    let mut files = Vec::new();
    walk(&thumbs, &mut files);
    files.sort();
    let n = files.len();
    println!("{n} Vorschaubilder");
    let threads = std::thread::available_parallelism().map(|x| x.get()).unwrap_or(4);

    let mut embs = Vec::new();
    let mut texts = Vec::new();
    for m in &names {
        let dir = models.join(m);
        let ep = out.join(format!("{m}.emb"));
        let e = match load_emb(&ep, n) {
            Some(e) => e,
            None => {
                let mut v = clip::Vision::new(&dir, threads, uf_core::faces::Device::Cpu)?;
                let t0 = Instant::now();
                let mut all = Vec::with_capacity(n);
                for (bi, chunk) in files.chunks(16).enumerate() {
                    let prep: Vec<Vec<f32>> = chunk.par_iter().map(|p| {
                        let img = image::open(p).map(|i| i.to_rgb8()).unwrap_or_else(|_| RgbImage::new(64, 64));
                        v.prepare(&img)
                    }).collect();
                    all.extend(v.embed(&prep)?);
                    if bi % 25 == 0 {
                        print!("\r{m}: {}/{n}  {:.1}/s   ", all.len(), all.len() as f64 / t0.elapsed().as_secs_f64());
                        std::io::stdout().flush().ok();
                    }
                }
                let secs = t0.elapsed().as_secs_f64();
                println!("\r{m}: {n} Bilder in {secs:.0} s = {:.1} Bilder/s, {} Merkmale", n as f64 / secs, all[0].len());
                let mut b = (all[0].len() as u32).to_le_bytes().to_vec();
                for x in &all {
                    for f in x {
                        b.extend_from_slice(&f.to_le_bytes());
                    }
                }
                std::fs::write(&ep, b)?;
                all
            }
        };
        embs.push(e);
        let t0 = Instant::now();
        let t = clip::Text::new(&dir, threads)?;
        println!("{m}: Textmodell geladen in {:.1} s", t0.elapsed().as_secs_f64());
        texts.push(t);
    }

    // Kontaktboegen
    let (s, cols, rows, gap) = (112u32, 4u32, 3u32, 16u32);
    let bw = cols * s;
    let mut report = String::new();
    let mut tops = String::new();
    for (qi, q) in QUERIES.iter().enumerate() {
        let mut sheet = RgbImage::from_pixel(names.len() as u32 * (bw + gap) - gap, rows * s, image::Rgb([40, 40, 40]));
        let mut line = format!("{qi:02} {q}:");
        for (mi, m) in names.iter().enumerate() {
            let t0 = Instant::now();
            let qe = texts[mi].embed(q)?;
            let ms = t0.elapsed().as_millis();
            let mut sc: Vec<(f32, usize)> = embs[mi].iter().enumerate().map(|(i, e)| (clip::dot(&qe, e), i)).collect();
            sc.sort_by(|a, b| b.0.total_cmp(&a.0));
            tops += &format!("{m}\t{qi}\t{}\n", sc.iter().take(50).map(|x| x.1.to_string()).collect::<Vec<_>>().join(","));
            let top: Vec<(f32, usize)> = sc.into_iter().take((cols * rows) as usize).collect();
            line += &format!("  {m} {:.3}..{:.3} ({ms} ms)", top[0].0, top.last().unwrap().0);
            let tiles: Vec<RgbImage> = top.par_iter().map(|(_, i)| tile(&files[*i], s)).collect();
            for (k, t) in tiles.iter().enumerate() {
                let (x, y) = (mi as u32 * (bw + gap) + (k as u32 % cols) * s, (k as u32 / cols) * s);
                image::imageops::replace(&mut sheet, t, x as i64, y as i64);
            }
        }
        println!("{line}");
        report += &line;
        report += "\n";
        sheet.save(out.join("sheets").join(format!("{qi:02}.jpg")))?;
    }
    std::fs::write(out.join("report.txt"), report)?;
    std::fs::write(out.join("top.tsv"), tops)?;
    Ok(())
}
