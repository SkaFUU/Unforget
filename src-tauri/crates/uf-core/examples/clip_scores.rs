// Inhaltssuche messen (M13): Ähnlichkeiten eines Suchtexts über die ganze Bibliothek, Schwelle alt (mean+3σ) und neu
// (Median+3·MAD), beste Treffer mit Dateinamen. Nur lesen.
//   cargo run --release -p uf-core --example clip_scores -- <unforget.db> "Astronaut" "Menschen" …
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let db = uf_core::db::Db::open(std::path::Path::new(&a[1]))?;
    let c = db.conn()?;
    let m = uf_core::clip::find_model(&[std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models")]).ok_or_else(|| anyhow::anyhow!("kein Modell"))?;
    let spec = uf_core::clip::Spec::load(&m)?;
    let ix = uf_core::clip::Index::load(&c, &spec.id)?;
    let mut t = uf_core::clip::Text::new(&m, 4)?;
    println!("{} Fotos mit Merkmalen", ix.ids.len());
    for q in &a[2..] {
        let v = t.embed_query(q)?;
        let sc = ix.scores(&v);
        let n = sc.len() as f32;
        let mean = sc.iter().sum::<f32>() / n;
        let sd = (sc.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / n).sqrt();
        let hits = ix.rank(&v);
        let mut s = sc.clone();
        s.sort_by(|x, y| y.total_cmp(x));
        println!("\n„{q}“: mean {mean:.4} sd {sd:.4} alt-Schwelle {:.4} | neu {} Treffer, Schwelle ≈ {:.4}", (mean + 3.0 * sd).clamp(0.075, 0.10), hits.len(), hits.last().map(|h| h.1).unwrap_or(f32::NAN));
        let mut order: Vec<usize> = (0..sc.len()).collect();
        order.sort_by(|&x, &y| sc[y].total_cmp(&sc[x]));
        for &i in order.iter().take(22) {
            let name: String = c.query_row("SELECT rel_path FROM file WHERE asset_id=? LIMIT 1", [ix.ids[i]], |r| r.get(0)).unwrap_or_default();
            println!("  {:.4} {}", sc[i], name);
        }
    }
    Ok(())
}
