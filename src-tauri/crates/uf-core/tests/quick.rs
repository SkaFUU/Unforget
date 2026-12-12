// Schneller Weg (index::quick): neue Kamerafotos bzw. Dateien aus der Ordnerueberwachung sofort eintragen, ohne den
// ganzen Lauf; geloeschte sofort austragen. Ein ganzer Lauf danach findet nichts doppelt.
// Laeuft mit `cargo test -p uf-core --test quick`.
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use uf_core::{db::Db, index, library, thumbs};

fn count(db: &Db) -> i64 {
    db.conn().unwrap().query_row("SELECT COUNT(*) FROM file", [], |r| r.get(0)).unwrap()
}

fn opts() -> index::Opts {
    index::Opts { threads: 2, engine: thumbs::Engine::Auto, faces: None, clip: None, ocr: None }
}

#[test]
fn quick_adds_and_removes_without_duplicates() {
    let base = std::env::temp_dir().join(format!("uf-quick-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let fix = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let dcim = base.join("DCIM");
    let cam = dcim.join("Camera");
    fs::create_dir_all(&cam).unwrap();
    fs::copy(fix.join("src/gps-hoch.jpg"), cam.join("alt.jpg")).unwrap();
    let db = Db::open(&base.join("t.db")).unwrap();
    let cache = thumbs::Cache::new(&base.join("cache"));
    library::add_root(&db.conn().unwrap(), &dcim.display().to_string()).unwrap();
    index::run(&db, &cache, &opts(), &index::Ctrl::default(), &|_, _| {}).unwrap();
    assert_eq!(count(&db), 1);

    // 1) neues Foto und ein bewegtes Foto: sofort eingetragen, bewegtes Foto erkannt, in der Zeitleiste
    let a = cam.join("PXL_neu.jpg");
    let m = cam.join("PXL_neu.MP.jpg");
    fs::copy(fix.join("gen/jpeg-exif.jpg"), &a).unwrap();
    fs::copy(fix.join("gen/motion-pixel.jpg"), &m).unwrap();
    // nicht aufnehmen: versteckter Ordner, eigener Ordner, falsche Endung, ausserhalb der Bibliothek
    for d in [".thumbnails", "_fotos"] {
        fs::create_dir_all(dcim.join(d)).unwrap();
        fs::copy(fix.join("src/gps-hoch.jpg"), dcim.join(d).join("x.jpg")).unwrap();
    }
    fs::write(cam.join("notiz.txt"), "x").unwrap();
    fs::create_dir_all(base.join("anders")).unwrap();
    fs::copy(fix.join("src/gps-hoch.jpg"), base.join("anders/y.jpg")).unwrap();
    let add: Vec<PathBuf> = vec![a.clone(), m.clone(), dcim.join(".thumbnails/x.jpg"), dcim.join("_fotos/x.jpg"), cam.join("notiz.txt"), base.join("anders/y.jpg")];
    let q = index::quick(&db, &add, &[]).unwrap();
    assert_eq!((q.added, q.removed, q.ids.len()), (2, 0, 2), "{q:?}");
    assert_eq!(count(&db), 3);
    let c = db.conn().unwrap();
    let mid: i64 = c.query_row("SELECT asset_id FROM file WHERE rel_path='Camera/PXL_neu.MP.jpg'", [], |r| r.get(0)).unwrap();
    assert_eq!(uf_core::motion::info(&c, mid).unwrap().map(|i| i.kind).as_deref(), Some("google"), "bewegtes Foto gleich erkannt");
    let tl = library::timeline(&c).unwrap();
    assert!(q.ids.iter().all(|id| tl.ids.contains(id)), "in der Zeitleiste");
    // Vorschaubild entsteht beim ersten Anzeigen
    assert!(library::ensure_thumb(&db, &cache, q.ids[0]).unwrap().exists());
    drop(c);
    // noch einmal gemeldet (Android meldet oft doppelt): nichts Neues
    let q = index::quick(&db, &[a.clone()], &[]).unwrap();
    assert_eq!((q.added, q.changed, q.ids.len()), (0, 0, 0));

    // 2) ganzer Lauf danach: nichts doppelt, nichts neu
    let p = index::run(&db, &cache, &opts(), &index::Ctrl::default(), &|_, _| {}).unwrap();
    assert_eq!((p.added, p.removed), (0, 0));
    assert_eq!(count(&db), 3);

    // 3) geloescht: sofort weg; gemeldet, aber noch da: bleibt
    fs::remove_file(&a).unwrap();
    let q = index::quick(&db, &[], &[a.clone(), m.clone()]).unwrap();
    assert_eq!(q.removed, 1);
    assert_eq!(count(&db), 2);
    // als neu gemeldet, aber schon wieder weg (kurzlebige Datei): wird ausgetragen bzw. gar nicht erst eingetragen
    let q = index::quick(&db, &[a.clone()], &[]).unwrap();
    assert_eq!((q.added, q.removed), (0, 0));
    let p = index::run(&db, &cache, &opts(), &index::Ctrl::default(), &|_, _| {}).unwrap();
    assert_eq!((p.added, p.removed), (0, 0));

    // 4) gleichzeitig mit einem ganzen Lauf: der schnelle Weg traegt eine Datei ein, die der Lauf gerade auch
    //    eintragen will -> kein Fehler (UNIQUE), kein doppelter Eintrag
    let b = cam.join("PXL_parallel.jpg");
    fs::copy(fix.join("src/gps-hoch.jpg"), &b).unwrap();
    fs::write(cam.join("PXL_parallel.jpg"), [fs::read(&b).unwrap(), b"x".to_vec()].concat()).unwrap();
    let once = AtomicBool::new(false);
    let p = index::run(&db, &cache, &opts(), &index::Ctrl::default(), &|p: &index::Progress, _| {
        if p.phase == "meta" && !once.swap(true, Ordering::SeqCst) {
            let q = index::quick(&db, &[b.clone()], &[]).unwrap();
            assert_eq!(q.added, 1);
        }
    })
    .unwrap();
    assert!(p.error.is_none(), "{:?}", p.error);
    assert_eq!(count(&db), 3);

    // 5) ganzer Ordner hineinkopiert: wird als Ordner zurueckgegeben (gezielter Lauf statt einzeln)
    fs::create_dir_all(cam.join("Urlaub")).unwrap();
    let q = index::quick(&db, &[cam.join("Urlaub")], &[]).unwrap();
    assert_eq!(q.dirs.len(), 1);
    // Ordner geloescht: alle Dateien darin weg
    fs::copy(fix.join("src/gps-hoch.jpg"), cam.join("Urlaub/u.jpg")).unwrap();
    index::quick(&db, &[cam.join("Urlaub/u.jpg")], &[]).unwrap();
    assert_eq!(count(&db), 4);
    fs::remove_dir_all(cam.join("Urlaub")).unwrap();
    let q = index::quick(&db, &[], &[cam.join("Urlaub")]).unwrap();
    assert_eq!(q.removed, 1);
    assert_eq!(count(&db), 3);
    drop(db);
    let _ = fs::remove_dir_all(&base);
}
