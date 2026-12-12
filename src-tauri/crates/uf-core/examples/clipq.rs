// Inhaltssuche ausprobieren: Treffer und beste Werte je Suchtext auf einer Test-Datenbank (nur Testdaten).
//   cargo run --release -p uf-core --example clipq -- <unforget.db> <modellordner> "vogel" "bird" …
use uf_core::{clip, db::Db};

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let db = Db::open(std::path::Path::new(&a[0]))?;
    let model = std::path::Path::new(&a[1]);
    let spec = clip::Spec::load(model)?;
    let c = db.conn()?;
    let idx = clip::Index::load(&c, &spec.id)?;
    let mut t = clip::Text::new(model, 4)?;
    for q in &a[2..] {
        let e = t.embed_query(q)?;
        let mut sc = idx.scores(&e);
        let hits = idx.rank(&e).len();
        sc.sort_by(|x, y| y.total_cmp(x));
        let top: Vec<String> = sc.iter().take(5).map(|x| format!("{x:.3}")).collect();
        println!("{q:<32} Treffer {hits:>3}   beste {}", top.join(" "));
    }
    Ok(())
}
