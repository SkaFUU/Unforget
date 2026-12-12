// Alle Fotos eines Ordners geloescht (z. B. am Handy DCIM/Camera leer): beim naechsten Einlesen verschwinden sie aus
// Unforget. Ist der Ordner dagegen ganz weg oder ein leerer Ordner (nicht eingehaengtes Laufwerk), bleibt alles stehen.
// Laeuft mit `cargo test -p uf-core --test emptied`.
use std::fs;
use std::path::Path;
use uf_core::{db::Db, index, library, thumbs};

fn count(db: &Db) -> i64 {
    db.conn().unwrap().query_row("SELECT COUNT(*) FROM file", [], |r| r.get(0)).unwrap()
}

#[test]
fn emptied_folder_is_removed_missing_drive_kept() {
    let base = std::env::temp_dir().join(format!("uf-emptied-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let fix = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/src/gps-hoch.jpg");
    let opts = index::Opts { threads: 2, engine: thumbs::Engine::Auto, faces: None, clip: None, ocr: None };
    let db = Db::open(&base.join("t.db")).unwrap();
    let cache = thumbs::Cache::new(&base.join("cache"));
    let run = || index::run(&db, &cache, &opts, &index::Ctrl::default(), &|_, _| {}).unwrap();

    // 1) wie DCIM: Ordner mit Unterordner Camera, alle Fotos geloescht -> weg
    let dcim = base.join("DCIM");
    fs::create_dir_all(dcim.join("Camera")).unwrap();
    fs::copy(&fix, dcim.join("Camera/a.jpg")).unwrap();
    library::add_root(&db.conn().unwrap(), &dcim.display().to_string()).unwrap();
    run();
    assert_eq!(count(&db), 1);
    let hash: String = db.conn().unwrap().query_row("SELECT hash FROM asset", [], |r| r.get(0)).unwrap();
    assert!(cache.thumb_path(&hash).exists(), "Vorschaubild entstanden");
    fs::remove_file(dcim.join("Camera/a.jpg")).unwrap();
    run();
    assert_eq!(count(&db), 0, "geleerter Ordner: Eintraege muessen weg sein");
    // verwaistes Vorschaubild weg; kommt die Datei wieder, entsteht es neu
    let g = uf_core::cachegc::run(&db.conn().unwrap(), &cache).unwrap();
    assert!(g.files >= 1 && g.assets == 1, "{g:?}");
    assert!(!cache.thumb_path(&hash).exists());
    fs::copy(&fix, dcim.join("Camera/a.jpg")).unwrap();
    run();
    assert!(cache.thumb_path(&hash).exists(), "Vorschaubild wieder da");
    fs::remove_file(dcim.join("Camera/a.jpg")).unwrap();
    run();

    // 2) Laufwerk weg (Ordner fehlt) bzw. leerer Einhaengepunkt -> nichts austragen
    fs::copy(&fix, dcim.join("Camera/a.jpg")).unwrap();
    run();
    assert_eq!(count(&db), 1);
    fs::remove_dir_all(&dcim).unwrap();
    run();
    assert_eq!(count(&db), 1, "Ordner fehlt: nichts austragen");
    fs::create_dir_all(&dcim).unwrap();
    run();
    assert_eq!(count(&db), 1, "leerer Ordner ohne Unterordner (Einhaengepunkt): nichts austragen");
    drop(db);
    let _ = fs::remove_dir_all(&base);
}

// 0.3.0: Dateien vom Handy kommen in einen Unterordner eines grossen Bibliotheksordners – eingelesen wird nur dieser
// Unterordner (Ctrl.only); andere Ordner werden dabei weder durchgesehen noch ausgetragen
#[test]
fn targeted_run_only_touches_that_folder() {
    let base = std::env::temp_dir().join(format!("uf-only-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let fix = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/src");
    let lib = base.join("lib");
    for d in ["Handy/2024/11", "Urlaub"] {
        fs::create_dir_all(lib.join(d)).unwrap();
    }
    fs::copy(fix.join("gps-hoch.jpg"), lib.join("Urlaub/u.jpg")).unwrap();
    let opts = index::Opts { threads: 2, engine: thumbs::Engine::Auto, faces: None, clip: None, ocr: None };
    let db = Db::open(&base.join("t.db")).unwrap();
    let cache = thumbs::Cache::new(&base.join("cache"));
    library::add_root(&db.conn().unwrap(), &lib.display().to_string()).unwrap();
    index::run(&db, &cache, &opts, &index::Ctrl::default(), &|_, _| {}).unwrap();
    assert_eq!(count(&db), 1);
    // neues Foto im Handy-Ordner, gleichzeitig verschwindet eins im Urlaub-Ordner
    let other = fs::read_dir(&fix).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("jpg")) && !p.ends_with("gps-hoch.jpg")).expect("zweites JPEG");
    fs::copy(&other, lib.join("Handy/2024/11/neu.jpg")).unwrap();
    fs::remove_file(lib.join("Urlaub/u.jpg")).unwrap();
    let only = index::Ctrl { only: Some(vec![lib.join("Handy/2024/11").display().to_string()]), ..Default::default() };
    let p = index::run(&db, &cache, &opts, &only, &|_, _| {}).unwrap();
    assert_eq!((p.added, p.removed), (1, 0), "nur der Handy-Ordner: neu da, Urlaub nicht ausgetragen");
    assert_eq!(count(&db), 2);
    let rel: Vec<String> = db.conn().unwrap().prepare("SELECT rel_path FROM file ORDER BY rel_path").unwrap().query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
    assert_eq!(rel, vec!["Handy/2024/11/neu.jpg".to_string(), "Urlaub/u.jpg".to_string()]);
    // gezielt auf einen Ordner, den es nicht gibt: nichts passiert, kein Fehler
    let gone = index::Ctrl { only: Some(vec![lib.join("Handy/1999").display().to_string()]), ..Default::default() };
    let p = index::run(&db, &cache, &opts, &gone, &|_, _| {}).unwrap();
    assert!(p.error.is_none() && p.removed == 0);
    // voller Lauf: jetzt wird der fehlende Urlaub ausgetragen
    let p = index::run(&db, &cache, &opts, &index::Ctrl::default(), &|_, _| {}).unwrap();
    assert_eq!(p.removed, 1);
    assert_eq!(count(&db), 1);
    drop(db);
    let _ = fs::remove_dir_all(&base);
}
