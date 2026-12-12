// Vorschlaege „Ist das ein Dokument?“ abstimmen: Punkte aller Fotos einer Datenbank (nur lesen) und Kontaktbogen
// (oben die besten, darunter die Fotos rund um die Grenze), damit man sieht, wo die Grenze liegen muss.
//   cargo run --release -p uf-core --example doc_suggest -- <Datenbank> <Cache-Ordner> <Modell siglip2> <Ausgabe.jpg> [Grenze]
use anyhow::Result;
use image::{imageops::FilterType, RgbImage};
use std::path::PathBuf;
use uf_core::{clip, docs, thumbs};

fn tile(p: &std::path::Path, s: u32) -> RgbImage {
    let img = image::open(p).map(|i| i.to_rgb8()).unwrap_or_else(|_| RgbImage::new(s, s));
    let (w, h) = img.dimensions();
    let m = w.min(h).max(1);
    let c = image::imageops::crop_imm(&img, (w - m) / 2, (h - m) / 2, m, m).to_image();
    image::imageops::resize(&c, s, s, FilterType::Triangle)
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let (dbp, cache, model, out) = (PathBuf::from(&a[1]), thumbs::Cache::new(&PathBuf::from(&a[2])), PathBuf::from(&a[3]), PathBuf::from(&a[4]));
    let th: f32 = a.get(5).and_then(|x| x.parse().ok()).unwrap_or(docs::SUGGEST_MIN);
    let c = rusqlite::Connection::open_with_flags(&dbp, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let spec = clip::Spec::load(&model)?;
    let ix = clip::Index::load(&c, &spec.id)?;
    let mut t = clip::Text::new(&model, 4)?;
    let pos: Vec<Vec<f32>> = docs::SUGGEST_POS.iter().map(|q| t.embed(q)).collect::<Result<_>>()?;
    let neg: Vec<Vec<f32>> = docs::SUGGEST_NEG.iter().map(|q| t.embed(q)).collect::<Result<_>>()?;
    let mut sc = docs::suggest_scores(&ix, &pos, &neg);
    sc.sort_by(|a, b| b.1.total_cmp(&a.1));
    let n = sc.iter().take_while(|x| x.1 >= th).count();
    println!("{} Fotos, {} ueber {th}", sc.len(), n);
    for (i, (id, s)) in sc.iter().enumerate().take(n + 10) {
        let name: String = c.query_row("SELECT COALESCE(name,'') FROM asset WHERE id=?", [id], |r| r.get(0))?;
        println!("{i:>4} {s:.4} {id:>6} {name}");
    }
    // Zeile 1-3: die besten 24, Zeile 4-6: 12 knapp ueber | 12 knapp unter der Grenze
    let s = 120u32;
    let mut sheet = RgbImage::from_pixel(8 * s, 6 * s + 12, image::Rgb([40, 40, 40]));
    let pick: Vec<usize> = (0..24).chain((0..12).map(|j| n.saturating_sub(12) + j)).chain((0..12).map(|j| n + j)).collect();
    for (k, &r) in pick.iter().enumerate() {
        let Some(&(id, _)) = sc.get(r) else { continue };
        let hash: String = c.query_row("SELECT hash FROM asset WHERE id=?", [id], |r| r.get(0))?;
        let tl = tile(&cache.thumb_path(&hash), s);
        let (col, row) = if k < 24 { (k % 8, k / 8) } else if k < 36 { ((k - 24) % 4, 3 + (k - 24) / 4) } else { (4 + (k - 36) % 4, 3 + (k - 36) / 4) };
        image::imageops::replace(&mut sheet, &tl, (col as u32 * s) as i64, (row as u32 * s + if row >= 3 { 12 } else { 0 }) as i64);
    }
    sheet.save(&out)?;
    Ok(())
}
