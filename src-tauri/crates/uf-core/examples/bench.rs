// Messen: Hash, Metadaten und Vorschaubilder (Windows-Shell gegen selbst dekodieren) fuer einen Ordner.
// Aufruf: cargo run --release -p uf-core --example bench -- <Ordner> [Anzahl]
// Schreibt die Vorschaubilder in einen temporaeren Ordner, die Fotos selbst werden nur gelesen.
use std::path::PathBuf;
use std::time::Instant;
use uf_core::{hash, meta, thumbs};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = PathBuf::from(args.get(1).expect("Ordner angeben"));
    let max: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(300);
    let mut files: Vec<PathBuf> = walkdir::WalkDir::new(&dir)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .filter(|p| {
            let x = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_lowercase();
            meta::PHOTO.contains(&x.as_str()) || meta::VIDEO.contains(&x.as_str())
        })
        .collect();
    files.sort();
    // gleichmaessig verteilt, damit alle Jahre/Kameras vorkommen
    if files.len() > max {
        let step = files.len() as f64 / max as f64;
        files = (0..max).map(|i| files[(i as f64 * step) as usize].clone()).collect();
    }
    let out = std::env::temp_dir().join("uf-bench");
    let _ = std::fs::remove_dir_all(&out);
    let mut by_ext: std::collections::BTreeMap<String, (usize, f64, f64, usize, usize, usize)> = Default::default();
    let (mut th, mut tm) = (0.0, 0.0);
    let mut gps = 0;
    let mut dates = 0;
    for (i, f) in files.iter().enumerate() {
        let ext = f.extension().unwrap().to_string_lossy().to_lowercase();
        let video = meta::is_video_ext(&ext);
        let t = Instant::now();
        let _ = hash::quick_hash(f);
        th += t.elapsed().as_secs_f64();
        let t = Instant::now();
        let m = meta::read(f, video);
        tm += t.elapsed().as_secs_f64();
        gps += m.lat.is_some() as usize;
        dates += m.meta_date.is_some() as usize;
        let e = by_ext.entry(ext).or_default();
        e.0 += 1;
        let t = Instant::now();
        let ok_s = thumbs::make_thumb(f, video, &out.join(format!("s{i}.jpg")), thumbs::Engine::Shell).is_ok();
        e.1 += t.elapsed().as_secs_f64();
        let t = Instant::now();
        let ok_d = !video && thumbs::make_thumb(f, video, &out.join(format!("d{i}.jpg")), thumbs::Engine::Decode).is_ok();
        e.2 += t.elapsed().as_secs_f64();
        e.3 += ok_s as usize;
        e.4 += ok_d as usize;
        e.5 += 0;
    }
    let n = files.len().max(1) as f64;
    println!("{} Dateien aus {}", files.len(), dir.display());
    println!("Hash:       {:.1} ms/Datei", th / n * 1000.0);
    println!("Metadaten:  {:.1} ms/Datei  (Datum {} / GPS {})", tm / n * 1000.0, dates, gps);
    println!("{:<6} {:>5} {:>12} {:>8} {:>12} {:>8}", "Typ", "n", "Shell ms", "ok", "Dekod. ms", "ok");
    for (x, (c, s, d, os, od, _)) in by_ext {
        println!("{:<6} {:>5} {:>12.1} {:>8} {:>12.1} {:>8}", x, c, s / c as f64 * 1000.0, os, d / c as f64 * 1000.0, od);
    }
    println!("Vorschaubilder zum Ansehen: {}", out.display());
}
