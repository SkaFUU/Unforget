// Wie gut findet die Suche nach Logos gleiche Logos? Seiten + truth.json (Datei, Firma, Logo-Rahmen relativ) aus einem Ordner:
// je Seite Kacheln rechnen, dann mit dem Logo-Ausschnitt jeder Seite suchen und gleiche gegen fremde Firmen vergleichen.
//   cargo run --release -p uf-core --example logo_test -- <Ordner> <Modell siglip2>
use anyhow::Result;
use std::path::PathBuf;
use uf_core::{clip, faces::Device, rules};

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let (dir, model) = (PathBuf::from(&a[1]), PathBuf::from(&a[2]));
    let truth: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(dir.join("truth.json"))?)?;
    let mut vis = clip::Vision::new(&model, 8, Device::Cpu)?;
    let mut pages = Vec::new();
    for t in &truth {
        let img = image::open(dir.join(t["file"].as_str().unwrap()))?.to_rgb8();
        let prep: Vec<Vec<f32>> = rules::tiles(&img).iter().map(|x| vis.prepare(x)).collect();
        let n = prep.len();
        let tiles = vis.embed(&prep)?;
        let b: Vec<f64> = t["box"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
        let cr = rules::crop(&img, [b[0], b[1], b[2], b[3]])?;
        let q = vis.embed(&[vis.prepare(&rules::square(&cr))])?.remove(0);
        pages.push((t["company"].as_i64().unwrap(), tiles, q, n));
    }
    println!("{} Seiten, {} Kacheln je Seite", pages.len(), pages[0].3);
    let (mut same, mut other) = (Vec::new(), Vec::new());
    let mut top_ok = 0;
    let mut total = 0;
    for (i, (ci, _, q, _)) in pages.iter().enumerate() {
        let mut sc: Vec<(f32, bool)> = Vec::new();
        for (j, (cj, tiles, _, _)) in pages.iter().enumerate() {
            if i == j {
                continue;
            }
            let s = tiles.iter().map(|t| clip::dot(t, q)).fold(f32::MIN, f32::max);
            sc.push((s, ci == cj));
            if ci == cj { same.push(s) } else { other.push(s) }
        }
        sc.sort_by(|a, b| b.0.total_cmp(&a.0));
        let n_same = sc.iter().filter(|x| x.1).count();
        top_ok += sc.iter().take(n_same).filter(|x| x.1).count();
        total += n_same;
    }
    same.sort_by(f32::total_cmp);
    other.sort_by(f32::total_cmp);
    let q = |v: &Vec<f32>, p: f32| v[((v.len() - 1) as f32 * p) as usize];
    println!("gleiche Firma: min {:.3}  5% {:.3}  Median {:.3}  max {:.3}", q(&same, 0.0), q(&same, 0.05), q(&same, 0.5), q(&same, 1.0));
    println!("fremde Firma:  min {:.3}  Median {:.3}  95% {:.3}  max {:.3}", q(&other, 0.0), q(&other, 0.5), q(&other, 0.95), q(&other, 1.0));
    println!("Treffer unter den ersten n: {top_ok}/{total} = {:.1} %", 100.0 * top_ok as f32 / total as f32);
    for th in [0.6f32, 0.65, 0.7, 0.75, 0.8, 0.85, 0.9] {
        let tp = same.iter().filter(|s| **s >= th).count() as f32 / same.len() as f32;
        let fp = other.iter().filter(|s| **s >= th).count() as f32 / other.len() as f32;
        println!("Grenze {th:.2}: gefunden {:.1} %, falsch {:.1} %", tp * 100.0, fp * 100.0);
    }
    Ok(())
}
