// Messung „Text“ im Betrachter (0.4.2): Zeichengenauigkeit und Dauer auf erzeugten Testbildern
//   cargo run --release -p uf-core --example textgrab_bench -- <ordner mit cases.json> [modellordner]
// Testbilder: node tools/test-text/make.mjs <ordner>. Gleicher Weg wie die App (cmd/textgrab.rs):
// decode_display (EXIF) -> crop_rel -> upscale_small -> Ocr::read. Genauigkeit = 1 - Levenshtein / Zeichen der Vorlage
// (Leerzeichen zusammengefasst, Zeilen mit \n).
use std::path::{Path, PathBuf};
use uf_core::ocr;

fn norm(s: &str) -> Vec<char> {
    s.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n").chars().collect()
}

fn lev(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1]));
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = PathBuf::from(args.first().expect("Ordner mit cases.json"));
    let model = match args.get(1) {
        Some(m) => PathBuf::from(m),
        None => ocr::find_model(&[Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models")]).expect("Modell fehlt: tools/ocr-model/fetch.ps1"),
    };
    let cases: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("cases.json"))?)?;
    let threads = std::thread::available_parallelism().map(|n| n.get().min(4)).unwrap_or(4);
    let mut o = ocr::Ocr::new(&model, uf_core::faces::Device::Cpu, threads)?;
    // aufwärmen (Modell laden zählt in der App nur beim ersten Mal)
    let warm = uf_core::thumbs::decode_display(&dir.join(cases[0]["file"].as_str().unwrap()))?;
    let _ = o.read(&ocr::upscale_small(ocr::crop_rel(&warm, Some([0.3, 0.3, 0.3, 0.3]))?))?;
    println!("| Bild | Art | Zeichen | Fehler | Genauigkeit | Erkennung ms | gesamt ms |");
    println!("|---|---|---:|---:|---:|---:|---:|");
    let (mut sum_e, mut sum_n) = (0usize, 0usize);
    for c in cases.as_array().unwrap() {
        let file = dir.join(c["file"].as_str().unwrap());
        let truth = norm(c["truth"].as_str().unwrap());
        let rect: Vec<f64> = c["rect"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        let mut modes = vec![("Rahmen", Some([rect[0], rect[1], rect[2], rect[3]]))];
        if c["whole"].as_bool().unwrap_or(false) {
            modes.push(("Ganzes Bild", None));
        }
        for (name, r) in modes {
            let t0 = std::time::Instant::now();
            let img = uf_core::thumbs::decode_display(&file)?;
            // NO_UPSCALE=1: zum Vergleich ohne Vergrößern kleiner Ausschnitte
            let cut = ocr::crop_rel(&img, r)?;
            let part = if std::env::var("NO_UPSCALE").is_ok() { cut } else { ocr::upscale_small(cut) };
            let t1 = std::time::Instant::now();
            let p = o.read(&part)?;
            let ms = t1.elapsed().as_millis();
            let total = t0.elapsed().as_millis();
            let got = norm(&p.text.replace('\t', "  "));
            let e = lev(&got, &truth);
            sum_e += e;
            sum_n += truth.len();
            let acc = 100.0 * (1.0 - e as f64 / truth.len() as f64);
            println!("| {} | {name} | {} | {e} | {acc:.1} % | {ms} | {total} |", c["file"].as_str().unwrap(), truth.len());
            if e > 0 {
                eprintln!("--- {} / {name}: erkannt\n{}\n", c["file"].as_str().unwrap(), got.iter().collect::<String>());
            }
        }
    }
    println!("\nGesamt: {} Fehler auf {} Zeichen = {:.2} % Zeichengenauigkeit", sum_e, sum_n, 100.0 * (1.0 - sum_e as f64 / sum_n as f64));
    Ok(())
}
