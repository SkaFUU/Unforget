// PC/Server: Bibliotheksordner ueberwachen – eine neue Datei steht sofort in der Galerie (schneller Weg, quick.rs),
// statt erst beim naechsten regelmaessigen Lauf (Standard alle 10 Minuten). Geloeschte verschwinden ebenso.
// Gebuendelt: 250 ms Ruhe, spaetestens 1 s nach der ersten Meldung. Viele Dateien auf einmal (Ordner kopiert):
// gezielter Lauf fuer diese Ordner (mehrere Threads) statt einzeln. Der regelmaessige Lauf bleibt als Absicherung
// (z. B. Netzlaufwerke, deren Aenderungen von anderen Rechnern nicht immer gemeldet werden).
use crate::{AppHandle, AppState};
use notify::{EventKind, RecursiveMode, Watcher};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

/// mehr gemeldete Dateien als das: gezielter Lauf je Ordner statt einzeln
const MANY: usize = 200;

pub fn start(app: &AppHandle) {
    let app = app.clone();
    let _ = std::thread::Builder::new().name("uf-watch".into()).spawn(move || run(&app));
}

fn run(app: &AppHandle) {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut w = match notify::recommended_watcher(move |r| {
        let _ = tx.send(r);
    }) {
        Ok(w) => w,
        Err(e) => {
            uf_core::uflog!("einlesen", "Ordnerueberwachung nicht moeglich: {e}");
            return;
        }
    };
    let mut watched: HashSet<String> = HashSet::new();
    let mut failed: HashSet<String> = HashSet::new();
    let mut tried: std::collections::HashMap<String, Instant> = std::collections::HashMap::new();
    let mut synced = Instant::now() - Duration::from_secs(60);
    let mut pending: HashSet<PathBuf> = HashSet::new();
    let (mut first, mut last) = (None::<Instant>, Instant::now());
    loop {
        // Bibliotheksordner nachfuehren: neue beobachten, entfernte nicht mehr, nicht erreichbare spaeter noch einmal
        // (alle 3 s, nur die Pfade – ein neu hinzugefuegter Ordner ist damit gleich dabei)
        if synced.elapsed() >= Duration::from_secs(3) {
            synced = Instant::now();
            let state = app.state::<AppState>();
            let roots: HashSet<String> = state
                .db
                .conn()
                .ok()
                .and_then(|c| c.prepare("SELECT path FROM root").and_then(|mut s| s.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<HashSet<_>, _>>()).ok())
                .unwrap_or_default();
            for p in watched.iter().filter(|p| !roots.contains(*p)).cloned().collect::<Vec<_>>() {
                let _ = w.unwatch(std::path::Path::new(&p));
                watched.remove(&p);
            }
            for p in roots.iter().filter(|p| !watched.contains(*p)).cloned().collect::<Vec<_>>().iter() {
                // nicht erreichbar (NAS aus): hoechstens einmal je Minute neu versuchen (is_dir kann dort lange dauern)
                if tried.get(p).is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
                    continue;
                }
                tried.insert(p.clone(), Instant::now());
                if !std::path::Path::new(p).is_dir() {
                    continue;
                }
                match w.watch(std::path::Path::new(p), RecursiveMode::Recursive) {
                    Ok(()) => {
                        watched.insert(p.clone());
                        failed.remove(p);
                        tried.remove(p);
                    }
                    Err(e) => {
                        // nur einmal je Ordner ins Protokoll (ohne Pfad)
                        if failed.insert(p.clone()) {
                            uf_core::uflog!("einlesen", "Ordnerueberwachung fuer einen Bibliotheksordner nicht moeglich: {e}");
                        }
                    }
                }
            }
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(Ok(ev)) => {
                if !matches!(ev.kind, EventKind::Access(_)) && !ev.paths.is_empty() {
                    pending.extend(ev.paths);
                    first.get_or_insert_with(Instant::now);
                    last = Instant::now();
                }
            }
            Ok(Err(_)) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if let Some(f) = first {
            if last.elapsed() >= Duration::from_millis(250) || f.elapsed() >= Duration::from_secs(1) {
                first = None;
                flush(app, std::mem::take(&mut pending));
            }
        }
    }
}

fn flush(app: &AppHandle, paths: HashSet<PathBuf>) {
    if paths.len() > MANY {
        // viele auf einmal: die Ordner darueber gezielt einlesen (mehrere Threads, austragen inklusive)
        let mut dirs: Vec<String> = paths.iter().filter_map(|p| p.parent()).map(|d| d.to_string_lossy().to_string()).collect::<HashSet<_>>().into_iter().collect();
        dirs.sort();
        crate::index_dirs(app, dirs);
        return;
    }
    let (add, del): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| p.exists());
    crate::quick::apply(app, add, del);
}
