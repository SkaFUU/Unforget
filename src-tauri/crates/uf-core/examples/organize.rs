// Ordnen durchspielen mit einer kleinen Test-Bibliothek im Temp-Ordner (die Quelle wird nur gelesen):
// Kopieren, noch einmal Kopieren (alles schon da), Zuruecknehmen; Verschieben und zurueck; Umsortieren und zurueck.
// Nach jedem Schritt: Inhalte gepruefft und ein Indexlauf darf nichts Neues/Entferntes finden (Datenbank stimmt).
// Aufruf: cargo run --release -p uf-core --example organize -- <Fotoordner> [Anzahl]
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use uf_core::{albums, db::Db, fsops::NoTrash, index, library, organize, thumbs};

fn files(dir: &Path) -> Vec<PathBuf> {
    walkdir::WalkDir::new(dir).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.into_path()).collect()
}

fn hashes(dir: &Path) -> HashMap<String, usize> {
    let mut m = HashMap::new();
    for f in files(dir) {
        let n = f.file_name().unwrap().to_string_lossy().to_lowercase();
        if n.ends_with(".csv") {
            continue;
        }
        let h = blake3::hash(&std::fs::read(&f).unwrap()).to_hex().to_string();
        *m.entry(h).or_insert(0) += 1;
    }
    m
}

fn reindex(db: &Db, cache: &thumbs::Cache) -> index::Progress {
    let ctrl = index::Ctrl::default();
    index::run(db, cache, &index::Opts { threads: 8, engine: thumbs::Engine::Auto, faces: None, clip: None, ocr: None }, &ctrl, &|_, _| {}).unwrap()
}

fn check(name: &str, ok: bool) {
    println!("{} {name}", if ok { "OK  " } else { "FEHLER" });
    if !ok {
        std::process::exit(1);
    }
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let src = PathBuf::from(args.get(1).expect("Fotoordner angeben"));
    let n: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(80);
    let base = std::env::temp_dir().join("uf-org-test");
    let _ = std::fs::remove_dir_all(&base);
    let lib = base.join("lib");
    std::fs::create_dir_all(lib.join("Unterordner"))?;
    // gleichmaessig ueber die Zeit verteilt auswaehlen
    let mut all: Vec<PathBuf> = std::fs::read_dir(&src)?.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    all.sort();
    let step = (all.len() / n).max(1);
    for (i, p) in all.iter().step_by(step).take(n).enumerate() {
        let to = if i % 5 == 0 { lib.join("Unterordner") } else { lib.clone() };
        std::fs::copy(p, to.join(p.file_name().unwrap()))?;
    }
    // ein Duplikat (gleicher Inhalt, anderer Ort)
    let first = files(&lib).into_iter().next().unwrap();
    std::fs::create_dir_all(lib.join("Kopie"))?;
    std::fs::copy(&first, lib.join("Kopie").join(first.file_name().unwrap()))?;
    let orig = hashes(&lib);
    let unique: HashSet<&String> = orig.keys().collect();
    println!("Test-Bibliothek: {} Dateien, {} verschiedene", files(&lib).len(), unique.len());

    let db = Db::open(&base.join("t.db"))?;
    let cache = thumbs::Cache::new(&base.join("cache"));
    library::add_root(&db.conn()?, &lib.display().to_string())?;
    reindex(&db, &cache);
    let count = |db: &Db| library::timeline(&db.conn().unwrap()).unwrap().ids.len();
    let n0 = count(&db);
    println!("Zeitleiste: {n0}");

    let persons = HashMap::new();
    let cancel = AtomicBool::new(false);
    let quiet = |_: &organize::RunState| {};
    let run = |cfg: &organize::Cfg| -> organize::RunState {
        let c = db.conn().unwrap();
        let st = albums::analyze(&c, &persons).unwrap();
        let plan = organize::plan(&c, cfg, &st, &persons, None).unwrap();
        let pv = plan.preview();
        println!("  Plan {}: {} Fotos, {} Dateien, {} schon richtig, {} Duplikate, {} Ordner", cfg.mode, pv.files, pv.ops, pv.same, pv.dups, pv.dirs.len());
        let r = organize::run(&db, &plan, NoTrash::Keep, &cancel, &quiet).unwrap();
        println!("  -> kopiert {} verschoben {} übersprungen {} Duplikate {} Fehler {} leere Ordner {} ({:.2}s)", r.copied, r.moved, r.skipped, r.dups, r.errors, r.emptied, r.secs);
        for f in &r.failed {
            println!("     {} {}", f.0, f.1);
        }
        r
    };
    let undo = |id: i64| {
        let r = organize::undo(&db, id, "de", &cancel, &quiet).unwrap();
        println!("  zurück: {} verschoben, {} Kopien entfernt, Fehler {}", r.moved, r.copied, r.errors);
        r
    };
    let stable = |what: &str| {
        let p = reindex(&db, &cache);
        check(&format!("{what}: Datenbank stimmt (Indexlauf: {} neu, {} geändert, {} entfernt)", p.added, p.changed, p.removed), p.added + p.changed + p.removed == 0);
    };

    // 1) Kopieren
    println!("\n1) Kopieren");
    let out = base.join("Sortiert");
    let cfg = organize::Cfg { mode: "copy".into(), target: out.display().to_string(), persons: false, ..Default::default() };
    let r = run(&cfg);
    check("keine Fehler", r.errors == 0);
    let h = hashes(&out);
    check("jedes Foto genau einmal im Ziel (Monatsordner)", h.keys().collect::<HashSet<_>>().len() == unique.len());
    check("Quelle unverändert", hashes(&lib) == orig);
    let r2 = run(&cfg);
    check("zweiter Lauf: nichts Neues", r2.copied == 0 && r2.skipped == r.copied);
    // zweiter Lauf ohne Kopien legt kein Journal an
    let j = r.journal.unwrap();
    let u = undo(j);
    check("Kopien entfernt", u.errors == 0 && hashes(&out).is_empty());
    stable("Kopieren");

    // 2) Verschieben (gleiches Laufwerk: Umbenennen)
    println!("\n2) Verschieben");
    let out2 = base.join("Verschoben");
    let cfg = organize::Cfg { mode: "move".into(), target: out2.display().to_string(), ..Default::default() };
    let r = run(&cfg);
    check("keine Fehler", r.errors == 0);
    check("Duplikat beiseitegelegt", r.dups == 1 && out2.join("_Duplikate").exists());
    check("alles angekommen", hashes(&out2).keys().collect::<HashSet<_>>() == unique);
    check("Quelle leer", files(&lib).is_empty());
    check("Zeitleiste leer (Ziel ist nicht in der Bibliothek)", count(&db) == 0);
    let u = undo(r.journal.unwrap());
    check("zurück ohne Fehler", u.errors == 0);
    check("Quelle wieder vollständig", hashes(&lib) == orig);
    check("Zeitleiste wieder vollständig", count(&db) == n0);
    stable("Verschieben zurück");

    // 3) Umsortieren in der Bibliothek
    println!("\n3) Umsortieren");
    let cfg = organize::Cfg { mode: "inplace".into(), ..Default::default() };
    let before: HashSet<PathBuf> = files(&lib).into_iter().collect();
    let r = run(&cfg);
    check("keine Fehler", r.errors == 0);
    check("Inhalt gleich", hashes(&lib).len() == orig.len());
    let after: HashSet<PathBuf> = files(&lib).into_iter().filter(|p| p.extension().map(|e| e != "csv").unwrap_or(true)).collect();
    check("Dateien liegen jetzt anders", after != before);
    check("Zeitleiste vollständig", count(&db) == n0);
    stable("Umsortieren");
    let r2 = run(&cfg);
    check("zweiter Lauf: alles liegt schon richtig", r2.moved == 0 && r2.errors == 0);
    let u = undo(r.journal.unwrap());
    check("zurück ohne Fehler", u.errors == 0);
    let back: HashSet<PathBuf> = files(&lib).into_iter().filter(|p| p.extension().map(|e| e != "csv").unwrap_or(true)).collect();
    check("alte Ordnerstruktur wieder da", back == before);
    stable("Umsortieren zurück");

    // 4) Export verkleinert
    println!("\n4) Export");
    let ex = base.join("Export");
    let ids = library::timeline(&db.conn()?)?.ids;
    let o = organize::ExportOpts { target: ex.display().to_string(), max_px: 1024, ..Default::default() };
    let r = organize::export(&db, Some(&ids[..10.min(ids.len())]), &o, &cancel, &quiet)?;
    println!("  {} exportiert, Fehler {} ({:.2}s)", r.copied, r.errors, r.secs);
    check("Export", r.errors == 0 && files(&ex).len() == 10.min(ids.len()));
    println!("\nAlles in Ordnung.");
    Ok(())
}
