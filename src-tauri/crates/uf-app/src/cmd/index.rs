// Einlesen steuern: Karte „Erstes Einlesen“, Start/Stopp/Stand
#![allow(unused_imports)]
use crate::*;

// ---------- Einlesen steuern (Karte „Erstes Einlesen“) ----------
#[derive(serde::Serialize)]
pub struct IndexOverview {
    #[serde(flatten)]
    ov: library::Overview,
    faces_on: bool,
    clip_on: bool,
    /// Anteil der Arbeit, die erledigt ist (0..1)
    frac: f64,
    waiting: Option<String>,
    paused: bool,
    /// Geraet mit Akku (dann gibt es „nur beim Laden“)
    battery: bool,
    on_ac: bool,
}

#[uf_cmd::command]
pub async fn index_overview(app: AppHandle) -> R<IndexOverview> {
    let state = app.state::<AppState>();
    let (ov, faces_on, clip_on, frac) = overview(&app, &state);
    let pw = uf_core::schedule::power();
    let waiting = state.gate.lock().clone();
    Ok(IndexOverview {
        ov,
        faces_on,
        clip_on,
        frac,
        waiting,
        paused: state.paused.load(Ordering::Relaxed),
        battery: pw.map(|p| p.battery).unwrap_or(false),
        on_ac: pw.map(|p| p.ac).unwrap_or(true),
    })
}

/// Gesichter/Inhaltssuche anhalten bzw. fortsetzen (neue Fotos kommen trotzdem)
#[uf_cmd::command]
pub async fn index_pause(app: AppHandle, on: bool) {
    let state = app.state::<AppState>();
    state.paused.store(on, Ordering::Relaxed);
    if !on {
        state.force.store(false, Ordering::Relaxed);
    }
    restart_index(&app);
}

/// Trotz Ladekabel-/Uhrzeit-Regel jetzt weitermachen (bis die Bedingungen von selbst erfuellt sind)
#[uf_cmd::command]
pub async fn index_force(app: AppHandle) {
    let state = app.state::<AppState>();
    state.paused.store(false, Ordering::Relaxed);
    state.force.store(true, Ordering::Relaxed);
    restart_index(&app);
}

#[uf_cmd::command]
pub async fn index_start(app: AppHandle) {
    start_index(&app);
}

#[uf_cmd::command]
pub fn index_stop(state: State<AppState>) {
    crate::index_forget_again();
    if let Some(c) = state.indexer.lock().as_ref() {
        c.cancel.store(true, Ordering::Relaxed);
    }
}

#[uf_cmd::command]
pub fn index_status(state: State<AppState>) -> Progress {
    let p = state.progress.lock().clone();
    // M10: am Server nur, was das Konto sieht
    match uf_core::nas::current() {
        Some(s) => p.for_scope(&s),
        None => p,
    }
}
