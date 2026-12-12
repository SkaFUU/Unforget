// Kompletten Indexlauf messen, mit eigener Datenbank im Temp-Ordner (die der App bleibt unberuehrt).
// Aufruf: cargo run --release -p uf-core --example index -- <Ordner> [Threads]
// Ein zweiter Aufruf zeigt den inkrementellen Lauf (nur Neues).
use std::time::Instant;
use uf_core::{db::Db, index, library, thumbs};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let dir = args.get(1).expect("Ordner angeben");
    let threads: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(11);
    // wie der Indexer der App (M23): Hintergrundarbeit mit niedriger Prioritaet; UF_PRIO_NORMAL=1 zum Vergleich
    if std::env::var_os("UF_PRIO_NORMAL").is_none() {
        uf_core::platform::background_thread();
    }
    let base = std::env::temp_dir().join("uf-index-test");
    let db = Db::open(&base.join("test.db"))?;
    let cache = thumbs::Cache::new(&base.join("cache"));
    {
        let c = db.conn()?;
        if !library::roots(&c)?.iter().any(|r| r.path.eq_ignore_ascii_case(dir)) {
            library::add_root(&c, dir)?;
        }
    }
    let t0 = Instant::now();
    let last = std::sync::Mutex::new(Instant::now());
    let report = |p: &index::Progress, _lib: bool| {
        let mut l = last.lock().unwrap();
        if l.elapsed().as_secs() >= 5 || !p.running {
            *l = Instant::now();
            eprintln!("[{:>6.1}s] {:<7} {}/{}  +{} ~{} -{} Fehler {}", t0.elapsed().as_secs_f64(), p.phase, p.done, p.total, p.added, p.changed, p.removed, p.errors);
        }
    };
    let ctrl = index::Ctrl::default();
    // mit Gesichtserkennung (CPU); UF_NOFACES=1 schaltet sie ab
    let faces = std::env::var_os("UF_NOFACES").is_none().then(|| index::FaceOpts {
        models: std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models"),
        device: uf_core::faces::Device::Cpu,
        min_size: 40.0,
    });
    // Inhaltssuche, wenn das Modell da ist (tools/clip-model/prepare.ps1); UF_NOCLIP=1 schaltet sie ab
    let models = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models");
    let clip = uf_core::clip::find_model(&[models])
        .filter(|_| std::env::var_os("UF_NOCLIP").is_none())
        .map(|model| index::ClipOpts { model, device: uf_core::faces::Device::Cpu });
    let p = index::run(&db, &cache, &index::Opts { threads, engine: thumbs::Engine::Auto, faces, clip, ocr: None }, &ctrl, &report)?;
    {
        let c = db.conn()?;
        let n: (i64, i64) = c.query_row("SELECT (SELECT COUNT(*) FROM face), (SELECT COUNT(*) FROM job WHERE step='faces' AND state=-1)", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        println!("Gesichter in der Datenbank: {}, Fotos mit Fehler: {}", n.0, n.1);
    }
    let c = db.conn()?;
    let t = Instant::now();
    let tl = library::timeline(&c)?;
    println!("Fertig in {:.1}s: {} neu, {} geändert, {} entfernt, {} Fehler", t0.elapsed().as_secs_f64(), p.added, p.changed, p.removed, p.errors);
    println!("Zeitleiste: {} Einträge in {:.0} ms", tl.ids.len(), t.elapsed().as_secs_f64() * 1000.0);
    println!("{}", serde_json::to_string(&library::stats(&db, &cache)?)?);
    Ok(())
}
