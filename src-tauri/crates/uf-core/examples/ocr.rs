// Texterkennung ausprobieren: cargo run --release -p uf-core --example ocr -- <Bild oder PDF> [gpu:<Nr>]
// Zeigt den erkannten Text, die Sicherheit je Zeile und die Zeit.
use std::path::Path;
use std::time::Instant;
use uf_core::{docs, faces::Device, ocr, thumbs};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let src = Path::new(args.get(1).expect("Datei fehlt"));
    let device = match args.get(2).and_then(|a| a.strip_prefix("gpu:")).and_then(|n| n.parse().ok()) {
        Some(n) => Device::Gpu(n),
        None => Device::Cpu,
    };
    let model = ocr::find_model(&[Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models")]).expect("Modell fehlt: tools/ocr-model/fetch.ps1");
    let t0 = Instant::now();
    let mut o = ocr::Ocr::new(&model, device, 4)?;
    println!("Modell geladen in {:.2} s", t0.elapsed().as_secs_f64());
    let imgs = if src.extension().map(|e| e.eq_ignore_ascii_case("pdf")).unwrap_or(false) {
        docs::render_pages(src, &[0, 1, 2], 2000)?.into_iter().filter_map(|(_, r)| r.ok()).collect()
    } else {
        vec![thumbs::decode_display(src)?]
    };
    let mut all = String::new();
    for (i, img) in imgs.iter().enumerate() {
        let t = Instant::now();
        let p = o.read(img)?;
        println!("--- Seite {} ({}×{}, gedreht {}°, {} Zeilen, {:.2} s)", i + 1, img.width(), img.height(), p.rotated, p.lines.len(), t.elapsed().as_secs_f64());
        for l in &p.lines {
            println!("  {:.2} {:>5.1}° {}", l.conf, l.angle, l.text);
        }
        println!("{}", p.text);
        all.push_str(&p.text);
        all.push_str("\n\u{c}\n");
    }
    // Angaben wie beim Einlesen (facts.rs)
    let f = uf_core::facts::analyze(&all, &src.file_name().unwrap_or_default().to_string_lossy(), false, chrono::Local::now().date_naive());
    println!("--- Angaben\nArt {:?}, Datum {:?}, Betrag {:?} {:?}, Absender {:?}, Fristen {:?}, USt {:?}", f.dtype, f.date, f.amount, f.currency, f.sender, f.dues, f.vat);
    Ok(())
}
