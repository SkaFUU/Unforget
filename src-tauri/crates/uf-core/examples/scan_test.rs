// Dokument im Foto finden und gerade ziehen ausprobieren: je Bild ein Bogen (links das Foto mit den Ecken, rechts das Ergebnis).
//   cargo run --release -p uf-core --example scan_test -- <Ausgabe-Ordner> <Bild> [<Bild> …]
use anyhow::Result;
use image::{Rgb, RgbImage};
use std::path::PathBuf;
use uf_core::{scan, thumbs};

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let out = PathBuf::from(&a[1]);
    std::fs::create_dir_all(&out)?;
    for (i, p) in a[2..].iter().enumerate() {
        let img = thumbs::decode_display(std::path::Path::new(p))?.to_rgb8();
        let t = std::time::Instant::now();
        let w = scan::why(&img);
        let q = w.clone().ok();
        let ms = t.elapsed().as_millis();
        let h = 700u32;
        let left = image::imageops::resize(&img, img.width() * h / img.height(), h, image::imageops::FilterType::Triangle);
        let mut left = left;
        if let Some(q) = q {
            for k in 0..4 {
                let (a, b) = (q[k], q[(k + 1) % 4]);
                for s in 0..400 {
                    let f = s as f32 / 400.0;
                    let x = ((a.0 + (b.0 - a.0) * f) * left.width() as f32) as i32;
                    let y = ((a.1 + (b.1 - a.1) * f) * left.height() as f32) as i32;
                    for dx in -2..=2 {
                        for dy in -2..=2 {
                            let (xx, yy) = (x + dx, y + dy);
                            if xx >= 0 && yy >= 0 && (xx as u32) < left.width() && (yy as u32) < left.height() {
                                left.put_pixel(xx as u32, yy as u32, Rgb([255, 40, 40]));
                            }
                        }
                    }
                }
            }
        }
        let right = q.map(|q| {
            let mut w = scan::warp(&img, &q, 2400);
            scan::enhance(&mut w);
            image::imageops::resize(&w, w.width() * h / w.height(), h, image::imageops::FilterType::Triangle)
        });
        let rw = right.as_ref().map(|r| r.width()).unwrap_or(0);
        let mut sheet = RgbImage::from_pixel(left.width() + rw + 10, h, Rgb([40, 40, 40]));
        image::imageops::replace(&mut sheet, &left, 0, 0);
        if let Some(r) = &right {
            image::imageops::replace(&mut sheet, r, (left.width() + 10) as i64, 0);
        }
        sheet.save(out.join(format!("{i:02}.jpg")))?;
        println!("{i:02} {:<55} {} ms {}", w.err().unwrap_or_else(|| "Dokument".into()), ms, p.rsplit(['/', '\\']).next().unwrap_or(p));
    }
    Ok(())
}
