// Neue Fotos sofort in der Galerie, wie bei Google Fotos – vor dem ganzen Einlese-Lauf:
// - Handy: Android meldet neue/geaenderte/geloeschte Eintraege der Mediathek (MediaWatch.kt: Generation seit dem
//   letzten Stand, Beobachter solange Unforget offen ist); Kotlin ruft Native.mediaChanged, Rust fragt hier ab.
// - PC/Server: Ueberwachung der Bibliotheksordner (watch.rs).
// Eingetragen wird nur, was gemeldet wurde (uf_core::index::quick), die Oberflaeche bekommt sofort „library-new“.
// Vorschaubild entsteht beim ersten Anzeigen, Gesichter/Inhalt danach im gewohnten Lauf (follow_up).
use crate::{AppHandle, AppState};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Instant;
use uf_core::db;

/// Gemeldete Dateien eintragen. None = gerade nicht moeglich (Dateien werden verschoben) – spaeter noch einmal.
pub fn apply(app: &AppHandle, add: Vec<PathBuf>, del: Vec<PathBuf>) -> Option<uf_core::index::Quick> {
    if add.is_empty() && del.is_empty() {
        return Some(Default::default());
    }
    let state = app.state::<AppState>();
    // waehrend Ordnen/Verschieben nicht (sonst halbe Zustaende, wie start_index_only)
    if state.task.lock().is_some() {
        return None;
    }
    let t = Instant::now();
    match uf_core::index::quick(&state.db, &add, &del) {
        Ok(q) => {
            if q.added + q.changed + q.removed > 0 {
                // ohne Nummern: am Server geht das Ereignis an alle angemeldeten Browser
                let _ = app.emit("library-new", ());
                let _ = app.emit("library-changed", ());
                state.people.mark();
                // Handy: neue Fotos gleich zum PC (wie nach dem Einlesen)
                if cfg!(mobile) && q.added > 0 {
                    crate::syncnet::wake(app);
                }
            }
            let ms = t.elapsed().as_millis();
            if ms > 1000 {
                uf_core::uflog!("einlesen", "schnell: neu {}, geaendert {}, entfernt {} in {ms} ms (gemeldet {}/{})", q.added, q.changed, q.removed, add.len(), del.len());
            }
            if !q.dirs.is_empty() {
                crate::index_dirs(app, q.dirs.clone());
            } else if q.added + q.changed > 0 {
                crate::follow_up(app);
            }
            Some(q)
        }
        Err(e) => {
            uf_core::uflog!("fehler", "schnelles Einlesen: {e}");
            Some(Default::default())
        }
    }
}

// ---------- Handy: Mediathek von Android ----------

type Source = dyn Fn(Value) -> Result<Value, String> + Send + Sync;
static SOURCE: OnceLock<Box<Source>> = OnceLock::new();

/// Abfrage in Kotlin (Bridge.call „mediaChanges“), gesetzt von der Huelle (android_bg.rs)
pub fn set_media_source(f: Box<Source>) {
    let _ = SOURCE.set(f);
}

static RUN: AtomicBool = AtomicBool::new(false);
static AGAIN: AtomicBool = AtomicBool::new(false);

/// Android meldet eine Aenderung (oder Unforget kommt in den Vordergrund): neue Eintraege abfragen. Mehrere Meldungen
/// waehrend einer Abfrage ergeben genau eine weitere.
pub fn media_kick(app: &AppHandle) {
    AGAIN.store(true, Ordering::SeqCst);
    if RUN.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    let _ = std::thread::Builder::new().name("uf-quick".into()).spawn(move || loop {
        while AGAIN.swap(false, Ordering::SeqCst) {
            media_step(&app);
        }
        RUN.store(false, Ordering::SeqCst);
        if !AGAIN.load(Ordering::SeqCst) || RUN.swap(true, Ordering::SeqCst) {
            break;
        }
    });
}

/// Wird die Mediathek gerade abgefragt?
pub fn busy() -> bool {
    RUN.load(Ordering::SeqCst)
}

/// Vor einem Abgleich: Mediathek abfragen und kurz darauf warten – so ist auch das eben gemachte Foto dabei
pub fn settle(app: &AppHandle) {
    if SOURCE.get().is_none() {
        return;
    }
    media_kick(app);
    let t = Instant::now();
    while busy() && t.elapsed().as_secs() < 3 {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn media_step(app: &AppHandle) {
    let Some(src) = SOURCE.get() else { return };
    let state = app.state::<AppState>();
    let since = state.db.conn().ok().and_then(|c| db::setting_get(&c, "mediaSince").ok().flatten()).unwrap_or(Value::Null);
    let r = match src(json!({ "since": since })) {
        Ok(r) => r,
        Err(e) => {
            uf_core::uflog!("fehler", "Mediathek abfragen: {e}");
            return;
        }
    };
    let list = |k: &str| -> Vec<PathBuf> { r.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(PathBuf::from).collect()).unwrap_or_default() };
    let (add, del) = (list("add"), list("del"));
    if apply(app, add, del).is_none() {
        return; // nicht weitergezaehlt: beim naechsten Mal noch einmal
    }
    if let (Some(s), Ok(c)) = (r.get("since"), state.db.conn()) {
        if *s != since {
            let _ = db::setting_set(&c, "mediaSince", s);
        }
    }
}
