// Gesichtserkennung messen und Ergebnisse fuer den Vergleich mit Sort My Pictures speichern.
//   cargo run --release -p uf-core --example faces -- sample <Ordner> [Anzahl]   Stichprobe nach %TEMP%\uf-faces\sample kopieren
//   cargo run --release -p uf-core --example faces -- run cpu [Threads]           bzw. run gpu:<Nr> [Detektoren]
//   cargo run --release -p uf-core --example faces -- gpus                        Grafikkarten auflisten
// Ergebnisse: %TEMP%\uf-faces\rust_<modus>.json (Merkmale je Gesicht), Vergleich: node tools/compare-faces.js
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;
use uf_core::faces::{self, Detector, Device};
use uf_core::{meta, thumbs};

fn base() -> PathBuf {
    std::env::temp_dir().join("uf-faces")
}

fn models() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models")
}

fn sample(dir: &str, max: usize) -> anyhow::Result<()> {
    let mut files: Vec<PathBuf> = walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .filter(|p| meta::PHOTO.contains(&p.extension().and_then(|x| x.to_str()).unwrap_or("").to_lowercase().as_str()))
        .collect();
    files.sort();
    if files.len() > max {
        let step = files.len() as f64 / max as f64;
        files = (0..max).map(|i| files[(i as f64 * step) as usize].clone()).collect();
    }
    let out = base().join("sample");
    std::fs::create_dir_all(&out)?;
    for (i, f) in files.iter().enumerate() {
        let ext = f.extension().unwrap().to_string_lossy().to_lowercase();
        std::fs::copy(f, out.join(format!("{i:04}.{ext}")))?;
    }
    println!("{} Fotos nach {}", files.len(), out.display());
    Ok(())
}

fn run(mode: &str, lanes: usize, list_file: Option<&str>) -> anyhow::Result<()> {
    let dev = match mode.strip_prefix("gpu:") {
        Some(n) => Device::Gpu(n.parse()?),
        None => Device::Cpu,
    };
    // Stichprobe oder Liste mit vollen Pfaden (eine Datei je Zeile); Namen wie in run-old.js (laufende Nummer)
    let (list, names): (Vec<PathBuf>, Vec<String>) = match list_file {
        Some(f) => {
            let l: Vec<PathBuf> = std::fs::read_to_string(f)?.lines().filter(|s| !s.is_empty()).map(PathBuf::from).collect();
            let n = l.iter().enumerate().map(|(i, p)| format!("{i:05}.{}", p.extension().unwrap().to_string_lossy().to_lowercase())).collect();
            (l, n)
        }
        None => {
            let mut l: Vec<PathBuf> = std::fs::read_dir(base().join("sample"))?.filter_map(|e| e.ok()).map(|e| e.path()).collect();
            l.sort();
            let n = l.iter().map(|p| p.file_name().unwrap().to_string_lossy().to_string()).collect();
            (l, n)
        }
    };
    let t_load = Instant::now();
    let mut dets: Vec<Detector> = (0..lanes).map(|_| Detector::new(&models(), dev)).collect::<anyhow::Result<_>>()?;
    println!("Modelle geladen ({:?}, {} parallel) in {:.1}s", dev, lanes, t_load.elapsed().as_secs_f64());
    // Aufwaermen (DirectML uebersetzt beim ersten Lauf)
    if let Some(f) = list.first() {
        let img = thumbs::decode_oriented(f)?;
        for d in dets.iter_mut() {
            d.detect(&img, 40.0)?;
        }
    }
    let next = AtomicUsize::new(0);
    let results = Mutex::new(vec![serde_json::Value::Null; list.len()]);
    let (dec_ms, det_ms, prep_ms) = (Mutex::new(0f64), Mutex::new(0f64), Mutex::new(0f64));
    let t0 = Instant::now();
    std::thread::scope(|s| {
        for d in dets.iter_mut() {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= list.len() {
                    break;
                }
                let t = Instant::now();
                let img = thumbs::decode_oriented(&list[i]);
                *dec_ms.lock().unwrap() += t.elapsed().as_secs_f64() * 1000.0;
                let t = Instant::now();
                let small = img.map(|i| faces::prepare(&i));
                *prep_ms.lock().unwrap() += t.elapsed().as_secs_f64() * 1000.0;
                let t = Instant::now();
                let faces = small.map_err(anyhow::Error::from).and_then(|img| d.detect_prepared(&img, 40.0));
                *det_ms.lock().unwrap() += t.elapsed().as_secs_f64() * 1000.0;
                let v = match faces {
                    Ok(fs) => json!({ "file": names[i], "faces": fs }),
                    Err(e) => json!({ "file": names[i], "error": e.to_string() }),
                };
                results.lock().unwrap()[i] = v;
            });
        }
    });
    let secs = t0.elapsed().as_secs_f64();
    let n = list.len() as f64;
    let res = results.into_inner().unwrap();
    let nf: usize = res.iter().map(|r| r["faces"].as_array().map(|a| a.len()).unwrap_or(0)).sum();
    println!(
        "{} Fotos, {} Gesichter: {:.3} s/Foto gesamt ({:.1} Fotos/s), je Foto Dekodieren {:.0} ms + Verkleinern {:.0} ms + Erkennen {:.0} ms",
        list.len(), nf, secs / n, n / secs, dec_ms.into_inner().unwrap() / n, prep_ms.into_inner().unwrap() / n, det_ms.into_inner().unwrap() / n
    );
    let name = mode.replace(':', "") + if list_file.is_some() { "_list" } else { "" };
    std::fs::write(base().join(format!("rust_{name}.json")), serde_json::to_string(&json!({ "mode": mode, "lanes": lanes, "secs": secs, "photos": res }))?)?;
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(|s| s.as_str()) {
        Some("sample") => sample(&a[2], a.get(3).and_then(|s| s.parse().ok()).unwrap_or(300)),
        Some("run") => run(&a[2], a.get(3).and_then(|s| s.parse().ok()).unwrap_or(6), a.get(4).map(|s| s.as_str())),
        Some("probe") => {
            // welches Modell laesst sich auf welchem Geraet laden?
            let dev = match a[2].strip_prefix("gpu:") { Some(n) => Device::Gpu(n.parse()?), None => Device::Cpu };
            for m in ["yunet.onnx", "sface.onnx", "sface_fp32.onnx"] {
                let p = models().join(m);
                if !p.exists() { continue; }
                match faces::probe(&p, dev) { Ok(()) => println!("{m}: ok"), Err(e) => println!("{m}: FEHLER {}", e.to_string().lines().next().unwrap_or("")) }
            }
            Ok(())
        }
        Some("diag") => {
            // Pixel vergleichen: Chrome (diag-old.js) gegen eigenes Dekodieren / Verkleinern
            let dir = base().join("diag");
            let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)?.filter_map(|e| e.ok()).map(|e| e.path()).collect();
            files.sort();
            for f in files {
                let name = f.file_name().unwrap().to_string_lossy().to_string();
                let parts: Vec<&str> = name.split('.').collect(); // 0000 jpg full 4000x3000 rgba
                let (w, h) = parts[3].split_once('x').map(|(a, b)| (a.parse::<u32>().unwrap(), b.parse::<u32>().unwrap())).unwrap();
                let chrome = std::fs::read(&f)?;
                let img = thumbs::decode_oriented(&base().join("sample").join(format!("{}.{}", parts[0], parts[1])))?;
                if parts[2] == "small" && w > h {
                    // Querformat: nur ein Schritt -> Verfahren einzeln vergleichen
                    let rgb = img.to_rgb8();
                    for v in 0..=7u8 {
                        let m = faces::resize_variant(&rgb, w, h, v);
                        let sum: u64 = m.pixels().enumerate().map(|(i, p)| (0..3).map(|k| (p[k] as i16 - chrome[i * 4 + k] as i16).unsigned_abs() as u64).sum::<u64>()).sum();
                        println!("  Verfahren {v}: mittlere Abweichung {:.3}", sum as f64 / (w * h * 3) as f64);
                    }
                }
                let mine = if parts[2] == "full" { img.to_rgb8() } else { faces::prepare(&img) };
                if mine.width() != w || mine.height() != h {
                    println!("{name}: Groesse anders: {}x{}", mine.width(), mine.height());
                    continue;
                }
                let (mut sum, mut max, mut big) = (0u64, 0u8, 0u64);
                for (i, p) in mine.pixels().enumerate() {
                    for k in 0..3 {
                        let d = (p[k] as i16 - chrome[i * 4 + k] as i16).unsigned_abs() as u8;
                        sum += d as u64;
                        max = max.max(d);
                        if d > 8 { big += 1; }
                    }
                }
                let n = (w * h * 3) as f64;
                println!("{name}: mittlere Abweichung {:.3}, max {max}, >8: {:.3} %", sum as f64 / n, 100.0 * big as f64 / n);
            }
            Ok(())
        }
        Some("gpus") => {
            for (i, n) in faces::gpus() {
                println!("gpu:{i}  {n}");
            }
            Ok(())
        }
        _ => {
            eprintln!("sample <Ordner> [n] | run cpu|gpu:<Nr> [parallel] | gpus");
            Ok(())
        }
    }
}
