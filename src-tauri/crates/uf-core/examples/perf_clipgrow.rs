// M23 rc.6: Textsuche waehrend die Inhaltssuche einliest (Merkmale kommen laufend dazu) – nur auf einer DB-KOPIE!
// Nimmt die letzten N Merkmale heraus und schreibt sie in einem Hintergrund-Thread wieder hinein (wie das Einlesen),
// waehrend vorne gesucht wird (Alben, Inhaltssuche mit Nachladen, Suche, Sichtbereich – wie am Server).
// --ohne-index entfernt den Index clip_ok (Stand rc.5) zum Vergleich.
// cargo run --release -p uf-core --example perf_clipgrow -- <kopie.db> [--n 3000] [--ohne-index] Suchtext...
use std::collections::HashMap;
use std::time::{Duration, Instant};
use uf_core::db::Db;
use uf_core::people::People;
use uf_core::search::{self, Query};

fn main() -> anyhow::Result<()> {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let path = std::path::PathBuf::from(a.remove(0));
    let db = Db::open(&path)?;
    let (mut n, mut no_index, mut words, mut threads) = (3000usize, false, vec![], 4usize);
    let mut it = a.into_iter();
    while let Some(x) = it.next() {
        match x.as_str() {
            "--n" => n = it.next().unwrap().parse()?,
            "--ohne-index" => no_index = true,
            "--text-threads" => threads = it.next().unwrap().parse()?,
            _ => words.push(x),
        }
    }
    let c = db.conn()?;
    if no_index {
        c.execute("DROP INDEX IF EXISTS clip_ok", [])?;
    }
    let model = uf_core::clip::find_model(&[std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models")]).expect("Modell");
    let spec = uf_core::clip::Spec::load(&model)?;
    let mut text = uf_core::clip::Text::new(&model, threads)?;
    // die letzten n Merkmale herausnehmen
    let rows: Vec<(i64, Vec<u8>)> = c
        .prepare("SELECT asset_id, emb FROM clip WHERE model=? AND emb IS NOT NULL ORDER BY asset_id DESC LIMIT ?")?
        .query_map(rusqlite::params![spec.id, n as i64], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (id, _) in &rows {
        c.execute("DELETE FROM clip WHERE asset_id=?", [id])?;
    }
    let total: i64 = c.query_row("SELECT COUNT(*) FROM clip WHERE emb IS NOT NULL", [], |r| r.get(0))?;
    println!("Merkmale am Start {total}, {} kommen beim Suchen dazu, Index clip_ok: {}", rows.len(), !no_index);
    let scope = std::sync::Arc::new(uf_core::nas::Scope::load(&c, 1, true)?);
    let _g = uf_core::nas::enter(Some(scope.clone()));
    let persons = People::default().by_item(&db)?;
    let cache = uf_core::albums::Cache::default();
    let mut ci = uf_core::clip::Index::default();
    ci.refresh(&c, &spec.id)?;
    // Einlesen nachspielen: 16 Merkmale je Transaktion, alle 300 ms, niedrige Prioritaet wie am Server
    let (db2, id2) = (db.clone(), spec.id.clone());
    let writer = std::thread::spawn(move || {
        uf_core::platform::background_thread();
        let c = db2.conn().unwrap();
        for chunk in rows.chunks(16) {
            let tx = c.unchecked_transaction().unwrap();
            for (id, emb) in chunk {
                tx.execute("INSERT OR REPLACE INTO clip(asset_id, model, emb) VALUES(?1, ?2, ?3)", rusqlite::params![id, id2, emb]).unwrap();
            }
            tx.commit().unwrap();
            std::thread::sleep(Duration::from_millis(300));
        }
    });
    let mut times = vec![];
    let t0 = Instant::now();
    while !writer.is_finished() && t0.elapsed() < Duration::from_secs(120) {
        for w in &words {
            let q = Query { text: w.clone(), ..Default::default() };
            let t = Instant::now();
            let mut lap = Instant::now();
            let mut step = || {
                let x = lap.elapsed().as_secs_f64() * 1000.0;
                lap = Instant::now();
                x
            };
            let st = uf_core::albums::analyze_cached(&c, &persons, &cache)?;
            let ix = st.index(&c)?;
            let t_alb = step();
            ci.refresh(&c, &spec.id)?;
            let t_ref = step();
            let v = text.embed_query(w)?;
            let t_emb = step();
            let content: HashMap<i64, f32> = ci.rank(&v).into_iter().collect();
            let t_rank = step();
            let s = search::search(&c, &q, &persons, &ix, Some(&content))?;
            let t_s = step();
            let r = uf_core::library::for_view(&c, s, &[])?;
            let t_v = step();
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            times.push(ms);
            println!(
                "{w:<10} {ms:>5.0} ms | Alben {t_alb:>4.0} Nachladen {t_ref:>4.0} Text {t_emb:>4.0} Bewerten {t_rank:>4.0} Suche {t_s:>4.0} Ansicht {t_v:>4.0} | Merkmale {:>6}, Treffer {}",
                ci.ids.len(),
                r.ids.len()
            );
        }
    }
    writer.join().ok();
    times.sort_by(|a, b| a.total_cmp(b));
    if !times.is_empty() {
        println!("Suchen {}, Median {:.0} ms, 90 % {:.0} ms, max {:.0} ms", times.len(), times[times.len() / 2], times[times.len() * 9 / 10], times[times.len() - 1]);
    }
    Ok(())
}
