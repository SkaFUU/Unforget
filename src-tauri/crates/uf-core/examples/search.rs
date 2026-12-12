// Suche und Ordner auf einer Datenbank testen (nur lesen).
// cargo run --release -p uf-core --example search -- <unforget.db> [Suchtext]
use std::collections::HashMap;
use uf_core::db::Db;
use uf_core::people::People;
use uf_core::search::{self, Query};

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let db = Db::open(std::path::Path::new(&a[1]))?;
    let c = db.conn()?;
    let mut p = People::default();
    let persons = p.by_item(&db)?;
    let st = uf_core::albums::analyze(&c, &persons)?;
    let ix = st.index(&c)?;
    // Inhaltssuche, wenn Modell und Merkmale da sind
    let model = uf_core::clip::find_model(&[std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models")]);
    let mut clip = match &model {
        Some(m) => {
            let spec = uf_core::clip::Spec::load(m)?;
            let t0 = std::time::Instant::now();
            let ci = uf_core::clip::Index::load(&c, &spec.id)?;
            println!("Inhaltssuche: {} Fotos mit Merkmalen, geladen in {:.0} ms", ci.ids.len(), t0.elapsed().as_secs_f64() * 1000.0);
            Some((uf_core::clip::Text::new(m, 4)?, ci))
        }
        None => None,
    };
    let mut run = |label: &str, q: Query| -> anyhow::Result<()> {
        let t0 = std::time::Instant::now();
        let content: Option<HashMap<i64, f32>> = match (&mut clip, q.text.trim().is_empty()) {
            (Some((t, ci)), false) => Some(ci.rank(&t.embed(&q.text)?).into_iter().collect()),
            _ => None,
        };
        let r = search::search(&c, &q, &persons, &ix, content.as_ref())?;
        println!("{label:<28} {:>5} Treffer ({:.0} ms) {:?}", r.ids.len(), t0.elapsed().as_secs_f64() * 1000.0, r.sec);
        Ok(())
    };
    run("alles", Query::default())?;
    run("Videos", Query { media: Some("video".into()), ..Default::default() })?;
    run("mit Standort", Query { gps: Some(true), ..Default::default() })?;
    run("P1", Query { persons: vec!["P1".into()], ..Default::default() })?;
    run("P1 + P2", Query { persons: vec!["P1".into(), "p2".into()], ..Default::default() })?;
    run("Urlaube", Query { album_kind: Some("vac".into()), ..Default::default() })?;
    run("2025", Query { text: "2025".into(), ..Default::default() })?;
    run("Zeitraum 2024", Query { from: Some(20240101), to: Some(20241231), ..Default::default() })?;
    for t in a.iter().skip(2) {
        run(t, Query { text: t.clone(), ..Default::default() })?;
        run(&format!("{t} (beste zuerst)"), Query { text: t.clone(), by_score: true, ..Default::default() })?;
    }
    let f = search::facets(&c)?;
    println!("Kameras: {:?}", f.cameras.iter().take(5).collect::<Vec<_>>());
    let fs = search::folders(&c)?;
    println!("{} Ordner, erster: {:?} {} Fotos", fs.len(), fs.first().map(|x| &x.dir), fs.first().map(|x| x.count).unwrap_or(0));
    if let Some(x) = fs.first() {
        println!("Ordner mit Unterordnern: {} Fotos", search::folder_photos(&c, x.root, "", true)?.ids.len());
    }
    let _ = HashMap::<i64, i64>::new();
    Ok(())
}
