// Suche wie am Server Schritt fuer Schritt stoppen (nur lesen) und M23 pruefen: Personen, Alben, Inhaltssuche,
// Suche, Sichtbereich – einmal wie bis rc.4 (alles jedes Mal neu), einmal mit Zwischenspeicher (M23). Die Treffer
// beider Wege muessen gleich sein.
// cargo run --release -p uf-core --example perf_search -- <unforget.db> [--account N] Suchtext...
use std::collections::HashMap;
use std::time::Instant;
use uf_core::db::Db;
use uf_core::people::People;
use uf_core::search::{self, Query};

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn main() -> anyhow::Result<()> {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let db = Db::open(std::path::Path::new(&a.remove(0)))?;
    let mut account: i64 = 1;
    let mut words = vec![];
    let mut it = a.into_iter();
    while let Some(x) = it.next() {
        match x.as_str() {
            "--account" => account = it.next().unwrap().parse()?,
            _ => words.push(x),
        }
    }
    let c = db.conn()?;
    let n: i64 = c.query_row("SELECT COUNT(*) FROM asset WHERE area='photos'", [], |r| r.get(0))?;
    let nd: i64 = c.query_row("SELECT COUNT(*) FROM asset WHERE area<>'photos'", [], |r| r.get(0))?;
    println!("Fotos {n}, andere {nd}");
    let model = uf_core::clip::find_model(&[std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models")]);
    let spec = model.as_ref().map(|m| uf_core::clip::Spec::load(m)).transpose()?;
    let mut text = match &model {
        Some(m) => Some(uf_core::clip::Text::new(m, 4)?),
        None => None,
    };
    let scope = std::sync::Arc::new(uf_core::nas::Scope::load(&c, account, true)?);
    let _g = uf_core::nas::enter(Some(scope.clone()));
    let mut people = People::default();
    let persons = people.by_item(&db)?;
    let cache = uf_core::albums::Cache::default();
    let mut ci = uf_core::clip::Index::default();
    // Stichproben ausser Text: Album, Albumart, Person, Favoriten, Standort
    let st0 = uf_core::albums::analyze(&c, &persons)?;
    let some_album = st0.analysis.events.iter().find(|e| e.kind != "none").map(|e| format!("a:{}", e.key));
    let some_person = persons.values().flatten().next().cloned();
    let mut qs: Vec<(String, Query)> = words.iter().map(|w| (w.clone(), Query { text: w.clone(), ..Default::default() })).collect();
    qs.push(("[Albumart vac]".into(), Query { album_kind: Some("vac".into()), ..Default::default() }));
    if let Some(al) = &some_album {
        qs.push((format!("[Album {al}]"), Query { album: Some(al.clone()), ..Default::default() }));
    }
    if let Some(p) = &some_person {
        qs.push(("[Person]".into(), Query { persons: vec![p.clone()], ..Default::default() }));
    }
    qs.push(("[Favoriten]".into(), Query { fav: true, ..Default::default() }));
    qs.push(("[mit Standort]".into(), Query { gps: Some(true), ..Default::default() }));
    println!("{:<18} {:>8} {:>8} {:>7}  gleich", "Suche", "rc.4 ms", "M23 ms", "Treffer");
    let mut all_same = true;
    for round in 0..2 {
        for (label, q) in &qs {
            let has_text = !q.text.trim().is_empty();
            let mut embed = |t: &str| -> anyhow::Result<Option<Vec<f32>>> {
                match (&mut text, has_text) {
                    (Some(tx), true) => Ok(Some(tx.embed_query(t)?)),
                    _ => Ok(None),
                }
            };
            // wie bis rc.4: Alben jedes Mal erkennen, Inhaltsindex bei jeder Aenderung ganz laden (hier: jedes Mal)
            let t = Instant::now();
            let st = uf_core::albums::analyze(&c, &persons)?;
            let ix = if q.album.is_some() || q.album_kind.is_some() || has_text { st.index(&c)? } else { Default::default() };
            let content: Option<HashMap<i64, f32>> = match (embed(&q.text)?, &spec) {
                (Some(v), Some(sp)) => Some(uf_core::clip::Index::load(&c, &sp.id)?.rank(&v).into_iter().collect()),
                _ => None,
            };
            let old = uf_core::library::for_view(&c, search::search(&c, q, &persons, &ix, content.as_ref())?, &[])?;
            let t_old = ms(t);
            // M23
            let t = Instant::now();
            let st = uf_core::albums::analyze_cached(&c, &persons, &cache)?;
            let ix = if q.album.is_some() || q.album_kind.is_some() || has_text { st.index(&c)? } else { Default::default() };
            let content: Option<HashMap<i64, f32>> = match (embed(&q.text)?, &spec) {
                (Some(v), Some(sp)) => {
                    ci.refresh(&c, &sp.id)?;
                    Some(ci.rank(&v).into_iter().collect())
                }
                _ => None,
            };
            let new = uf_core::library::for_view(&c, search::search(&c, q, &persons, &ix, content.as_ref())?, &[])?;
            let t_new = ms(t);
            let same = old.ids == new.ids && old.t == new.t && old.sec == new.sec;
            all_same &= same;
            println!("{label:<18} {t_old:>8.0} {t_new:>8.0} {:>7}  {}{}", new.ids.len(), if same { "ja" } else { "NEIN" }, if round == 1 { "  (2. Runde)" } else { "" });
        }
    }
    println!("{}", if all_same { "ALLE GLEICH" } else { "UNTERSCHIEDE!" });
    if !all_same {
        std::process::exit(1);
    }
    Ok(())
}
