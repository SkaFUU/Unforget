// Unforget: die App ohne Huelle (0.3.0) – Befehle fuer die Oberflaeche, Hintergrund-Lauf, Abgleich und das
// uf-Protokoll. Huellen: Tauri (src-tauri/src, PC und Handy) und unforget-server (crates/uf-server, Linux + Browser).
// Beide rufen die Befehle ueber `dispatch` (Name + JSON) auf; die Huelle ist nur ein `Host` (host.rs).
pub mod bg;
pub mod cast;
pub mod cmd;
pub mod editframe;
pub mod filenet;
pub mod fview;
pub mod servermove;
pub mod netdrive;
pub mod winmap;
pub mod phonefs;
pub mod space;
pub mod host;
pub mod live;
pub mod platform;
pub mod protocol;
pub mod protoqueue;
pub mod peoplecell;
pub mod quick;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub mod watch;
pub mod syncfolders;
pub mod syncnet;
pub mod transfer;
pub use host::{async_runtime, AppHandle, Host, State, MEDIA};
pub use syncnet::index_folder_soon;
// Hilfen, die mehrere Bereiche brauchen
use cmd::{albums::albums_state, storage::backup_due};

/// src-tauri (beim Entwickeln: Modelle, PDFium, Lizenzen liegen dort)
pub const SRC_TAURI: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

use parking_lot::Mutex;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uf_core::db::{self, Db};
use uf_core::index::{self, Ctrl, Opts, Progress};
use uf_core::library;
use uf_core::people;
use uf_core::thumbs::{Cache, Engine};

pub struct AppState {
    pub db: Db,
    pub cache: Cache,
    pub indexer: Mutex<Option<Arc<Ctrl>>>,
    pub progress: Arc<Mutex<Progress>>,
    /// 1.2.8: gruppiert außerhalb der Sperre (peoplecell.rs)
    pub people: peoplecell::PeopleCell,
    /// laufendes Ordnen/Export/Zuruecknehmen (Abbrechen-Schalter) und sein Fortschritt
    pub task: Mutex<Option<Arc<std::sync::atomic::AtomicBool>>>,
    pub task_state: Mutex<uf_core::organize::RunState>,
    /// Datenordner (Datenbank; models/ darin hat Vorrang vor den Modellen im Programm)
    pub data: std::path::PathBuf,
    /// Inhaltssuche: Textmodell (`clip_warm` oder erste Suche) und Bildmerkmale im Speicher
    clip: Mutex<ClipState>,
    /// M23: automatische Alben, solange sich ihre Eingaben nicht aendern (Suche, Alben)
    albums: uf_core::albums::Cache,
    /// Texterkennung fuer Ausschnitte (erst beim ersten Ausschnitt geladen)
    ocr: Mutex<Option<uf_core::ocr::Ocr>>,
    /// Einlesen: von Hand pausiert / „jetzt trotzdem weiter“ / worauf der laufende Lauf wartet
    paused: std::sync::atomic::AtomicBool,
    force: std::sync::atomic::AtomicBool,
    gate: Mutex<Option<String>>,
    /// fester App-Ordner mit location.json (wo Datenbank und Vorschaubilder liegen)
    pub app_dir: std::path::PathBuf,
}

#[derive(Default)]
struct ClipState {
    text: Option<(std::path::PathBuf, uf_core::clip::Text)>,
    index: uf_core::clip::Index,
    /// letzter Suchtext und seine Merkmale (zweite Anfrage derselben Suche rechnet nicht noch einmal)
    last: Option<(String, Vec<f32>)>,
    /// Merkmale der Suchtexte fuer die Dokument-Vorschlaege (einmal gerechnet)
    doc_q: Option<(Vec<Vec<f32>>, Vec<Vec<f32>>)>,
    /// Bildteil fuer Ausschnitte (erst beim ersten Ausschnitt geladen)
    vision: Option<(std::path::PathBuf, uf_core::clip::Vision)>,
}

impl ClipState {
    /// Textmodell und Bildmerkmale dieses Modells sind im Speicher (neue Merkmale zieht `refresh` schnell nach)
    fn ready(&self, model: &std::path::Path, id: &str) -> bool {
        self.index.model == id && self.text.as_ref().is_some_and(|(p, _)| p == model)
    }

    fn load_text(&mut self, model: &std::path::Path) -> R<()> {
        if self.text.as_ref().is_none_or(|(p, _)| p != model) {
            self.text = Some((model.to_path_buf(), uf_core::clip::Text::new(model, 4).map_err(err)?));
            self.doc_q = None;
            self.last = None;
        }
        Ok(())
    }
}

pub type R<T> = Result<T, String>;
pub fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

fn threads(state: &AppState) -> usize {
    let n = state.db.conn().ok().and_then(|c| db::setting_get(&c, "threads").ok().flatten()).and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    if n > 0 {
        n
    } else if cfg!(mobile) {
        // Handy: das Einlesen darf die Oberflaeche nicht ausbremsen (und den Akku nicht leeren); am Ladekabel 4
        // (Messung 0.3.0: die Vorschaubilder sind fast die ganze Einlesezeit)
        if crate::syncnet::charging() {
            4
        } else {
            2
        }
    } else {
        // 1.2.10: höchstens etwa 80 % der Kerne, mindestens einer bleibt für die Oberfläche frei (bei 2 Kernen also 1)
        let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
        (n * 4 / 5).min(n.saturating_sub(1)).clamp(1, 12)
    }
}

/// Ordner mit yunet.onnx / sface.onnx: im Programm (Ressource), beim Entwickeln direkt aus src-tauri/models
fn models_dir(app: &AppHandle) -> std::path::PathBuf {
    let res = app.path().resource_dir().map(|d| d.join("models")).ok();
    match res {
        Some(d) if d.join("yunet.onnx").exists() => d,
        _ => std::path::Path::new(crate::SRC_TAURI).join("models"),
    }
}

/// Gesichtserkennung nach den Einstellungen (faces: an/aus, faceDevice: "cpu" | "gpu:<Nr>", faceMinSize)
fn face_opts(app: &AppHandle, state: &AppState) -> Option<index::FaceOpts> {
    // 0.3.0: Gesichter rechnet nur PC/Server; das Handy zeigt die Namen, die per Abgleich kommen
    if cfg!(mobile) {
        return None;
    }
    let s = state.db.conn().ok().and_then(|c| db::settings_all(&c).ok()).unwrap_or_default();
    if !s.get("faces").and_then(|v| v.as_bool()).unwrap_or(true) {
        return None;
    }
    let device = match s.get("faceDevice").and_then(|v| v.as_str()).and_then(|d| d.strip_prefix("gpu:")).and_then(|n| n.parse().ok()) {
        Some(n) => uf_core::faces::Device::Gpu(n),
        None => uf_core::faces::Device::Cpu,
    };
    let min_size = s.get("faceMinSize").and_then(|v| v.as_f64()).unwrap_or(40.0) as f32;
    // Zusatzpaket im Datenordner zuerst, dann im Programm; fehlt beides (Handy ohne Paket): keine Gesichtserkennung
    let models = [state.data.join("models"), models_dir(app)].into_iter().find(|d| d.join("yunet.onnx").is_file() && d.join("sface.onnx").is_file())?;
    Some(index::FaceOpts { models, device, min_size })
}

/// Modell der Inhaltssuche: erst im Datenordner (models/siglip2), dann im Programm. None = nicht vorhanden.
fn clip_model(app: &AppHandle, state: &AppState) -> Option<std::path::PathBuf> {
    uf_core::clip::find_model(&[state.data.join("models"), models_dir(app)])
}

fn clip_enabled(state: &AppState) -> bool {
    state.db.conn().ok().and_then(|c| db::setting_get(&c, "clip").ok().flatten()).and_then(|v| v.as_bool()).unwrap_or(true)
}

/// Inhaltssuche beim Indexieren (clip: an/aus, clipDevice: "cpu" | "gpu:<Nr>")
fn clip_opts(app: &AppHandle, state: &AppState) -> Option<index::ClipOpts> {
    if !clip_enabled(state) {
        return None;
    }
    let model = clip_model(app, state)?;
    let dev = state.db.conn().ok().and_then(|c| db::setting_get(&c, "clipDevice").ok().flatten());
    let device = match dev.as_ref().and_then(|v| v.as_str()).and_then(|d| d.strip_prefix("gpu:")).and_then(|n| n.parse().ok()) {
        Some(n) => uf_core::faces::Device::Gpu(n),
        None => uf_core::faces::Device::Cpu,
    };
    Some(index::ClipOpts { model, device })
}

/// Texterkennung fuer Dokumente (ocr: an/aus, ocrDevice: "cpu" | "gpu:<Nr>"); Modell im Datenordner oder im Programm
fn ocr_opts(app: &AppHandle, state: &AppState) -> Option<index::OcrOpts> {
    let s = state.db.conn().ok().and_then(|c| db::settings_all(&c).ok()).unwrap_or_default();
    if !s.get("ocr").and_then(|v| v.as_bool()).unwrap_or(true) {
        return None;
    }
    let model = uf_core::ocr::find_model(&[state.data.join("models"), models_dir(app)])?;
    let device = match s.get("ocrDevice").and_then(|v| v.as_str()).and_then(|d| d.strip_prefix("gpu:")).and_then(|n| n.parse().ok()) {
        Some(n) => uf_core::faces::Device::Gpu(n),
        None => uf_core::faces::Device::Cpu,
    };
    Some(index::OcrOpts { model, device })
}

/// Ergebnis der Inhaltssuche
enum ClipHits {
    /// aus, kein Modell oder noch nichts eingelesen
    Off,
    Hits(std::collections::HashMap<i64, f32>),
    /// nur bei `quick`: Textmodell oder Bildmerkmale sind noch nicht geladen, die Treffer kommen mit der zweiten Anfrage
    Pending,
}

/// Treffer der Inhaltssuche fuer einen Suchtext. quick = hoechstens 0,3 s warten (1.5.0, A6.1): das Laden des
/// Textmodells dauert beim ersten Mal Sekunden, und unter Last rechnet auch das geladene Modell bis ueber 1 s
fn clip_hits(app: &AppHandle, state: &AppState, text: &str, quick: bool) -> R<ClipHits> {
    if text.trim().is_empty() || !clip_enabled(state) {
        return Ok(ClipHits::Off);
    }
    let Some(model) = clip_model(app, state) else { return Ok(ClipHits::Off) };
    let spec = uf_core::clip::Spec::load(&model).map_err(err)?;
    let c = state.db.conn().map_err(err)?;
    if quick {
        {
            // Sperre belegt = es wird gerade geladen (oder eine andere Suche rechnet)
            let Some(cs) = state.clip.try_lock_for(Duration::from_millis(30)) else { return Ok(ClipHits::Pending) };
            if !cs.ready(&model, &spec.id) {
                let none = uf_core::clip::Index::stamp(&c, &spec.id).map_err(err)?.0 == 0;
                return Ok(if none { ClipHits::Off } else { ClipHits::Pending });
            }
        }
        // rechnet nach der Frist weiter; die zweite Anfrage bekommt das Ergebnis dann aus `ClipState::last`
        let (tx, rx) = std::sync::mpsc::channel();
        let (h, text) = (app.clone(), text.to_string());
        std::thread::Builder::new()
            .name("clip-search".into())
            .spawn(move || {
                let _ = tx.send(clip_hits(&h, &h.state::<AppState>(), &text, false));
            })
            .map_err(err)?;
        return rx.recv_timeout(Duration::from_millis(300)).unwrap_or(Ok(ClipHits::Pending));
    }
    let mut cs = state.clip.lock();
    // M23: beim Einlesen nur die neuen Merkmale nachladen (sonst jede Suche alles neu); ein Durchlauf statt zwei
    cs.index.refresh(&c, &spec.id).map_err(err)?;
    if cs.index.ids.is_empty() {
        return Ok(ClipHits::Off);
    }
    cs.load_text(&model)?;
    let q = match &cs.last {
        Some((t, v)) if t == text => v.clone(),
        _ => {
            let v = cs.text.as_mut().unwrap().1.embed_query(text).map_err(err)?;
            cs.last = Some((text.to_string(), v.clone()));
            v
        }
    };
    Ok(ClipHits::Hits(cs.index.rank(&q).into_iter().collect()))
}

/// Inhaltssuche vorab laden, damit die erste Suche nicht darauf wartet: PC/Server kurz nach dem Start, am Handy erst
/// beim Antippen des Suchfelds (Arbeitsspeicher). Ohne eingelesene Bildinhalte wird nichts geladen.
fn clip_warm(app: &AppHandle) {
    let h = app.clone();
    let _ = std::thread::Builder::new().name("clip-warm".into()).spawn(move || {
        let state = h.state::<AppState>();
        if !clip_enabled(&state) {
            return;
        }
        let Some(model) = clip_model(&h, &state) else { return };
        let r = (|| -> R<()> {
            let spec = uf_core::clip::Spec::load(&model).map_err(err)?;
            let c = state.db.conn().map_err(err)?;
            // belegt = laedt schon jemand
            let Some(mut cs) = state.clip.try_lock() else { return Ok(()) };
            if cs.ready(&model, &spec.id) || uf_core::clip::Index::stamp(&c, &spec.id).map_err(err)?.0 == 0 {
                return Ok(());
            }
            cs.index.refresh(&c, &spec.id).map_err(err)?;
            cs.load_text(&model)
        })();
        if let Err(e) = r {
            uf_core::uflog!("fehler", "Inhaltssuche vorab laden: {e}");
        }
    });
}

/// Darf die schwere Arbeit (Gesichter, Inhaltssuche) jetzt laufen? None = ja, sonst worauf gewartet wird
fn gate(state: &AppState) -> Option<String> {
    if state.paused.load(Ordering::Relaxed) {
        return Some("paused".into());
    }
    let s = state.db.conn().ok().and_then(|c| db::settings_all(&c).ok()).unwrap_or_default();
    let natural = uf_core::schedule::Sched::from_settings(&s).wait(uf_core::schedule::now_min(), uf_core::schedule::power());
    if natural.is_none() {
        // Bedingungen erfuellt: „jetzt trotzdem“ ist erledigt, beim naechsten Ende des Fensters gilt wieder die Regel
        state.force.store(false, Ordering::Relaxed);
    }
    if state.force.load(Ordering::Relaxed) {
        return None;
    }
    natural
}

/// 1.2.10: Zählung für Karte, Taskleiste und Einstellungen (am großen Server 2–6 s, während des Einlesens).
/// Niemand wartet darauf: es gilt der letzte Stand, ist er älter als 5 s, zählt ein Hintergrund-Thread neu (einer
/// zur Zeit). Nur ganz ohne Stand (Start, Vorab-Zählung noch nicht fertig) wird gewartet – auf genau eine Zählung.
fn overview_counts(db: &uf_core::db::Db, clip_id: Option<String>) -> library::Overview {
    type Last = Option<(Instant, Option<String>, library::Overview)>;
    static LAST: parking_lot::Mutex<Last> = parking_lot::const_mutex(None);
    static ONE: parking_lot::Mutex<()> = parking_lot::const_mutex(());
    static BG: AtomicBool = AtomicBool::new(false);
    fn count(db: &uf_core::db::Db, clip_id: Option<String>) -> library::Overview {
        let ov = db.conn().ok().and_then(|c| library::overview(&c, clip_id.as_deref()).ok()).unwrap_or_default();
        *LAST.lock() = Some((Instant::now(), clip_id, ov.clone()));
        ov
    }
    let hit = LAST.lock().as_ref().filter(|(_, id, _)| *id == clip_id).map(|(t, _, o)| (t.elapsed() < Duration::from_secs(5), o.clone()));
    match hit {
        Some((true, ov)) => ov,
        Some((false, ov)) => {
            if !BG.swap(true, Ordering::AcqRel) {
                let db = db.clone();
                let spawned = std::thread::Builder::new().name("overview".into()).spawn(move || {
                    uf_core::platform::background_thread();
                    let _one = ONE.lock();
                    count(&db, clip_id);
                    BG.store(false, Ordering::Release);
                });
                if spawned.is_err() {
                    BG.store(false, Ordering::Release);
                }
            }
            ov
        }
        None => {
            let _one = ONE.lock();
            // währenddessen fertig geworden?
            if let Some((_, _, ov)) = LAST.lock().as_ref().filter(|(_, id, _)| *id == clip_id) {
                return ov.clone();
            }
            count(db, clip_id)
        }
    }
}

/// Stand fuer Karte und Taskleiste; Anteil 0..1 der schweren Arbeit
fn overview(app: &AppHandle, state: &AppState) -> (library::Overview, bool, bool, f64) {
    let clip_id = if clip_enabled(state) { clip_model(app, state).and_then(|m| uf_core::clip::Spec::load(&m).ok()).map(|s| s.id) } else { None };
    let faces_on = face_opts(app, state).is_some();
    let ov = overview_counts(&state.db, clip_id.clone());
    let units = ov.items + if faces_on { ov.photos } else { 0 } + if clip_id.is_some() { ov.photos } else { 0 };
    let done = ov.thumbs + if faces_on { ov.faces_done } else { 0 } + ov.clip_done;
    let frac = if units > 0 { (done as f64 / units as f64).min(1.0) } else { 1.0 };
    (ov, faces_on, clip_id.is_some(), frac)
}

/// Fortschritt im Symbol in der Taskleiste (gruen; gelb = wartet; aus = fertig)
fn taskbar(app: &AppHandle, frac: Option<f64>, waiting: bool) {
    app.host().taskbar(frac, waiting);
}

/// Laufenden Lauf beenden und neu starten (z. B. Ladekabel angesteckt, Pause aufgehoben)
fn restart_index(app: &AppHandle) {
    if let Some(c) = app.state::<AppState>().indexer.lock().as_ref() {
        c.cancel.store(true, Ordering::Relaxed);
    }
    let app = app.clone();
    std::thread::spawn(move || {
        for _ in 0..600 {
            if app.state::<AppState>().indexer.lock().is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        start_index(&app);
    });
}

/// Hintergrund-Lauf starten. Laeuft schon einer, wird ein ganzer Lauf vorgemerkt und gleich danach nachgeholt
/// (sonst blieb z. B. ein zweiter, kurz nach dem ersten hinzugefuegter Ordner bis zum naechsten Lauf liegen).
fn start_index(app: &AppHandle) {
    start_index_only(app, None);
}

/// 0.4.3 (Server, nächtliches Update): läuft gerade etwas, das ein Neustart unterbrechen würde? Einlesen, Aufräumen,
/// Übertragung oder ein Abgleich in den letzten 3 Minuten
pub fn busy(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    let indexing = state.indexer.lock().is_some();
    let task = state.task.lock().is_some();
    indexing || task || transfer::running() || syncnet::active_within(180_000)
}

/// vorgemerkter ganzer Lauf (gesetzt und gelesen nur unter dem indexer-Lock)
static INDEX_AGAIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Vormerkung verwerfen (Nutzer hat das Einlesen angehalten)
pub(crate) fn index_forget_again() {
    INDEX_AGAIN.store(false, Ordering::Relaxed);
    FOLLOW_UP.store(false, Ordering::Relaxed);
}

/// nach dem schnellen Weg (quick.rs) vorgemerkt: Vorschaubilder/Gesichter/Inhalt fuer die neuen Fotos
static FOLLOW_UP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Nacharbeit fuer schnell eingetragene Fotos: ein Lauf ohne Ordner-Durchsicht (nur Vorschau, Gesichter, Inhalt …);
/// laeuft schon einer, gleich danach
pub(crate) fn follow_up(app: &AppHandle) {
    let state = app.state::<AppState>();
    let busy = state.indexer.lock().is_some();
    if busy {
        FOLLOW_UP.store(true, Ordering::Relaxed);
    } else {
        start_index_only(app, Some(vec![]));
    }
}

/// Diese Ordner einlesen (z. B. ganzer Ordner hineinkopiert); laeuft schon ein Lauf, danach einen ganzen
pub(crate) fn index_dirs(app: &AppHandle, dirs: Vec<String>) {
    let state = app.state::<AppState>();
    let busy = state.indexer.lock().is_some();
    if busy {
        INDEX_AGAIN.store(true, Ordering::Relaxed);
    } else {
        start_index_only(app, Some(dirs));
    }
}

/// Hintergrund-Lauf nur fuer diese Ordner (Dateien vom Handy angekommen); None = alle
pub(crate) fn start_index_only(app: &AppHandle, only: Option<Vec<String>>) {
    let state = app.state::<AppState>();
    // waehrend Dateien verschoben werden nicht einlesen (sonst sieht der Lauf halbe Zustaende)
    if state.task.lock().is_some() {
        return;
    }
    let mut slot = state.indexer.lock();
    if slot.is_some() {
        if only.is_none() {
            INDEX_AGAIN.store(true, Ordering::Relaxed);
        }
        return;
    }
    if only.is_none() {
        // dieser Lauf erfasst alles; eine aeltere Vormerkung ist damit erledigt
        INDEX_AGAIN.store(false, Ordering::Relaxed);
    }
    let ctrl = Arc::new(Ctrl { only, ..Default::default() });
    *slot = Some(ctrl.clone());
    let app = app.clone();
    // Wartet die schwere Arbeit (Ladekabel, Uhrzeit, Pause)? Dann nur neue Fotos und Vorschaubilder
    let wait = gate(&state);
    *state.gate.lock() = wait.clone();
    let heavy = wait.is_none();
    let opts = Opts {
        threads: threads(&state),
        engine: Engine::Auto,
        faces: if heavy { face_opts(&app, &state) } else { None },
        clip: if heavy { clip_opts(&app, &state) } else { None },
        ocr: if heavy { ocr_opts(&app, &state) } else { None },
    };
    std::thread::Builder::new()
        .name("uf-indexer".into())
        .spawn(move || {
            // M23: Einlesen, Vorschauen, Gesichter, Bildinhalt, Kacheln im Hintergrund – Anfragen gehen vor
            uf_core::platform::background_thread();
            let state = app.state::<AppState>();
            let last = Mutex::new(Instant::now() - Duration::from_secs(1));
            let last_bar = Mutex::new(Instant::now() - Duration::from_secs(10));
            // wie viel schwere Arbeit dieser Lauf hatte (fuer die Meldung am Ende)
            let work = Mutex::new(std::collections::HashMap::<String, u64>::new());
            let report = |p: &Progress, lib: bool| {
                let mut q = p.clone();
                q.waiting = wait.clone();
                if matches!(q.phase.as_str(), "thumbs" | "faces" | "clip" | "ocr") {
                    let mut w = work.lock();
                    let e = w.entry(q.phase.clone()).or_insert(0);
                    *e = (*e).max(q.total);
                }
                *state.progress.lock() = q.clone();
                let mut l = last.lock();
                if lib || !q.running || l.elapsed() >= Duration::from_millis(250) {
                    *l = Instant::now();
                    let _ = app.emit("index-progress", &q);
                }
                let mut lb = last_bar.lock();
                // Taskleiste gibt es nur am PC (overview fragt die Datenbank ab)
                if cfg!(desktop) && lb.elapsed() >= Duration::from_secs(2) && matches!(q.phase.as_str(), "thumbs" | "faces" | "clip" | "ocr") {
                    *lb = Instant::now();
                    taskbar(&app, Some(overview(&app, &state).3), wait.is_some());
                }
                if lib {
                    let _ = app.emit("library-changed", ());
                }
            };
            let t0 = Instant::now();
            let r = index::run(&state.db, &state.cache, &opts, &ctrl, &report);
            let mut p = r.unwrap_or_else(|e| Progress { error: Some(e.to_string()), phase: "done".into(), ..Default::default() });
            // Protokoll: nur Zahlen; kleine Laeufe ohne Neues nicht (sonst alle 10 Minuten eine Zeile)
            if p.added + p.changed + p.removed > 0 || p.error.is_some() || t0.elapsed() > Duration::from_secs(60) {
                uf_core::uflog!("einlesen", "neu {}, geaendert {}, entfernt {} in {:.0} s{}{}", p.added, p.changed, p.removed, t0.elapsed().as_secs_f64(),
                    p.error.as_ref().map(|e| format!(", Fehler: {e}")).unwrap_or_default(), wait.as_ref().map(|w| format!(", wartet ({w})")).unwrap_or_default());
            }
            p.running = false;
            p.waiting = wait.clone();
            let cancelled = ctrl.cancel.load(Ordering::Relaxed);
            if cancelled {
                p.phase = "stopped".into();
            }
            // Verwaiste Bilder im App-Speicher (Foto verschwunden): nach einem Lauf, der Dateien ausgetragen hat, und
            // einmal je Start (alte Reste)
            static GC_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if p.error.is_none() && !ctrl.cancel.load(Ordering::Relaxed) && (p.removed > 0 || !GC_DONE.swap(true, Ordering::SeqCst)) {
                match state.db.conn().map_err(anyhow::Error::from).and_then(|c| uf_core::cachegc::run(&c, &state.cache)) {
                    Ok(g) if g.files + g.assets > 0 => uf_core::uflog!("einlesen", "Verwaiste Bilder entfernt: {} ({} MB), Eintraege {}", g.files, g.bytes / 1_048_576, g.assets),
                    Err(e) => uf_core::uflog!("einlesen", "Aufraeumen der Bilder: {e}"),
                    _ => {}
                }
            }
            *state.progress.lock() = p.clone();
            let again = {
                let mut slot = state.indexer.lock();
                *slot = None;
                INDEX_AGAIN.swap(false, Ordering::Relaxed)
            };
            if again {
                uf_core::uflog!("einlesen", "vorgemerkter Lauf (neuer Ordner waehrend des Einlesens)");
                start_index(&app);
            } else if FOLLOW_UP.swap(false, Ordering::Relaxed) {
                start_index_only(&app, Some(vec![]));
            }
            // Handy: neue Fotos eingelesen -> gleich zum PC (nicht erst nach der Pause des Abgleichs)
            if cfg!(mobile) && p.added > 0 {
                syncnet::wake(&app);
            }
            // 1.2.7: ein Lauf ohne Änderungen macht die Personen nur neu, wenn die Gesichtserkennung neue Gesichter
            // gebracht hat – sonst rechnete jeder Lauf (am Server alle paar Minuten) die ganze Einteilung neu und
            // people_names/albums_list warteten minutenlang auf die Sperre
            static FACE_STAMP: parking_lot::Mutex<Option<(i64, i64)>> = parking_lot::const_mutex(None);
            let faces_changed = || {
                let now = state.db.conn().ok().and_then(|c| c.query_row("SELECT COUNT(*), COALESCE(MAX(id), 0) FROM face", [], |r| Ok((r.get(0)?, r.get(1)?))).ok());
                let mut last = FACE_STAMP.lock();
                let changed = now.is_none() || *last != now;
                *last = now;
                changed
            };
            if p.added + p.changed + p.removed > 0 {
                let _ = faces_changed();
                state.people.mark();
            } else if p.phase == "done" && faces_changed() {
                state.people.mark();
            }
            let (ov, _, _, frac) = overview(&app, &state);
            taskbar(&app, Some(frac), wait.is_some());
            // grosser Lauf fertig: Meldung von Windows (auch wenn Unforget im Hintergrund ist)
            let heavy_work: u64 = work.lock().iter().filter(|(k, _)| k.as_str() != "thumbs").map(|(_, v)| *v).sum();
            if heavy && !cancelled && heavy_work >= 100 && frac >= 0.999 {
                notify_done(&app, &state, ov.items);
            }
            let _ = app.emit("index-progress", &p);
            let _ = app.emit("library-changed", ());
        })
        .expect("Thread");
}

/// Meldung „fertig eingelesen“ in der Sprache der Oberflaeche
fn notify_done(app: &AppHandle, state: &AppState, items: i64) {
    let en = state.db.conn().ok().and_then(|c| db::setting_get(&c, "lang").ok().flatten()).and_then(|v| v.as_str().map(|s| s == "en")).unwrap_or(false);
    let (title, body) = if en {
        ("Unforget is ready".to_string(), format!("{items} photos and videos read in – faces and content search are ready. Everything stays on this device."))
    } else {
        ("Unforget ist bereit".to_string(), format!("{items} Fotos und Videos eingelesen – Gesichter und Inhaltssuche sind fertig. Alles bleibt auf diesem Gerät."))
    };
    app.host().notify(&title, &body);
}

/// Start der App (bisher in Tauri `setup`): Datenordner, Datenbank, Zustand, Abgleich, Einlesen im Hintergrund.
/// Die Huelle ruft das einmal auf, bevor die Oberflaeche Befehle schickt.
pub fn init(app: &AppHandle) -> anyhow::Result<()> {
        // eine App je Prozess (Android: auch wenn das Sichern im Hintergrund sie ohne Fenster gestartet hat)
        app.set_global();
        // UNFORGET_DATA: anderer Datenordner (zum Entwickeln/Testen, die normale Bibliothek bleibt unberuehrt –
        // auch location.json liegt dann dort, nie im echten App-Ordner)
        let (app_dir, data0, cache0) = match std::env::var_os("UNFORGET_DATA") {
            Some(d) => (std::path::PathBuf::from(&d), std::path::PathBuf::from(&d), std::path::PathBuf::from(&d).join("cache")),
            None => (app.path().app_data_dir()?, app.path().app_data_dir()?, app.path().app_local_data_dir()?.join("cache")),
        };
        // eigene Speicherorte (Einstellungen → Speicherort)
        // Protokoll (unforget.log im festen App-Ordner): Version, Ablaeufe, Fehler, Abstuerze – ohne Pfade und Namen
        uf_core::log::init(&app_dir, &app.package_info().version.to_string());
        let loc = uf_core::storage::read_location(&app_dir);
        let data = loc.data.clone().filter(|d| d.join(uf_core::storage::DB_FILE).exists()).unwrap_or(data0);
        let cache = loc.cache.clone().unwrap_or(cache0);
        // vorgemerkte Wiederherstellung einsetzen, bevor die Datenbank offen ist
        if let Err(e) = uf_core::storage::apply_restore(&data) {
            uf_core::uflog!("fehler", "Wiederherstellen fehlgeschlagen: {e}");
        }
        let db = Db::open(&data.join("unforget.db"))?;
        // 1.2.5: Handyfotos nie in den Datenordner (Server: Systemplatte)
        uf_core::synctarget::set_data_dir(&data);
        // Handy: beim ersten Start die Kamera- und Bilderordner als Bibliothek
        #[cfg(mobile)]
        {
            let c = db.conn()?;
            if library::roots(&c)?.is_empty() {
                for p in ["/storage/emulated/0/DCIM", "/storage/emulated/0/Pictures"] {
                    let _ = library::add_root(&c, p);
                }
            }
            // Neue Ordner (WhatsApp, andere Apps) kommen nicht mehr still dazu: die App fragt einmal
            // „anzeigen? sichern?“ (phonedirs.rs, folders_new)
        }
        // PDFium (Dokumente): im Programm unter pdfium/, beim Entwickeln src-tauri/pdfium
        let mut pdfium = vec![std::path::Path::new(crate::SRC_TAURI).join("pdfium")];
        if let Ok(d) = app.path().resource_dir() {
            pdfium.insert(0, d.join("pdfium"));
        }
        uf_core::docs::set_pdfium_dirs(pdfium);
        app.manage(AppState {
            db: db.clone(),
            cache: Cache::new(&cache),
            indexer: Mutex::new(None),
            progress: Arc::new(Mutex::new(Progress::default())),
            people: peoplecell::PeopleCell::new(db.clone()),
            task: Mutex::new(None),
            task_state: Mutex::new(Default::default()),
            data: data.clone(),
            clip: Mutex::new(ClipState::default()),
            albums: Default::default(),
            ocr: Mutex::new(None),
            paused: Default::default(),
            force: Default::default(),
            gate: Mutex::new(None),
            app_dir,
        });
        // einmalig: Namen nach „Ordnen“ in 0.1.13 nachziehen (Liste zeigte alte Dateinamen)
        if let Ok(c) = app.state::<AppState>().db.conn() {
            match uf_core::docs::fix_stale_names(&c) {
                Ok(n) if n > 0 => uf_core::uflog!("start", "Dateinamen nachgefuehrt: {n}"),
                Err(e) => uf_core::uflog!("start", "Dateinamen nachfuehren: {e}"),
                _ => {}
            }
            // einmalig (0.3.0): fast buchstabenlos gelesene Seiten (oft kopfueber) neu lesen – dann richtig gedreht
            match uf_core::docs::recheck_weak_ocr(&c) {
                Ok(n) if n > 0 => uf_core::uflog!("start", "Texterkennung prueft {n} Dokumente neu (Lage)"),
                Err(e) => uf_core::uflog!("start", "Texterkennung neu pruefen: {e}"),
                _ => {}
            }
        }
        // einmalig (0.3.0, PC): benannte Gesichter mit Lage ins Protokoll – das Handy legt sie damit ohne eigene
        // Gesichtserkennung an
        if cfg!(desktop) {
            if let Ok(mut c) = app.state::<AppState>().db.conn() {
                match uf_core::changes::face_boxes_once(&mut c) {
                    Ok(n) if n > 0 => uf_core::uflog!("start", "Benannte Gesichter fuer das Handy: {n}"),
                    Err(e) => uf_core::uflog!("start", "Gesichter fuer das Handy: {e}"),
                    _ => {}
                }
            }
        }
        // 1.2.10 PC/Server: gespeicherte Personen-Einteilung gleich im Hintergrund laden (nicht erst beim ersten Zugriff)
        if cfg!(desktop) {
            app.state::<AppState>().people.kick();
        }
        // 1.2.10: Zählung für Karte/Einstellungen vorab, damit die erste Anfrage nicht darauf wartet
        {
            let h = app.handle().clone();
            let _ = std::thread::Builder::new().name("overview".into()).spawn(move || {
                uf_core::platform::background_thread();
                let _ = overview(&h, &h.state::<AppState>());
            });
        }
        // 1.5.0 PC/Server: Inhaltssuche vorab laden, sonst wartet die erste Suche Sekunden darauf
        if cfg!(desktop) {
            let h = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(2));
                clip_warm(&h);
            });
        }
        // Abgleich PC <-> Handy (nur wenn gekoppelt)
        syncnet::startup(app.handle());
        syncfolders::startup(app.handle());
        // Handy: Sichern im Hintergrund bei Android einplanen (Neustart, WLAN zurück, Zeitlimit)
        bg::schedule(app.handle());
        // PC/Server: neue Dateien in den Bibliotheksordnern sofort (am Handy meldet Android, quick.rs)
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        watch::start(app.handle());
        // Beim Start im Hintergrund nach Neuem suchen
        let h = app.handle().clone();
        // und danach regelmaessig nachsehen (Einstellung rescanMinutes, Standard 10, 0 = aus).
        // Ein Lauf ohne Neues liest nur die Ordnerlisten, das geht auch uebers Netzlaufwerk schnell.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            // Handy ohne Fenster: die Ordner bleiben liegen, bis das Fenster kommt oder der volle Abgleich dran ist
            while !bg::may_scan() {
                std::thread::sleep(Duration::from_secs(1));
            }
            start_index(&h);
            let mut last = Instant::now();
            loop {
                std::thread::sleep(Duration::from_secs(30));
                let state = h.state::<AppState>();
                // taegliche Sicherung der Datenbank (wenn ein Ordner gewaehlt ist)
                if let Err(e) = backup_due(&state) {
                    uf_core::uflog!("fehler", "Sicherung: {e}");
                }
                // Ladekabel/Uhrzeit geaendert: schwere Arbeit fortsetzen bzw. anhalten
                // (Handy ohne Fenster: nur einen laufenden Lauf)
                let ok = bg::may_scan();
                let g = gate(&state);
                if (ok || state.indexer.lock().is_some()) && g != *state.gate.lock() {
                    restart_index(&h);
                    continue;
                }
                let min = state.db.conn().ok().and_then(|c| db::setting_get(&c, "rescanMinutes").ok().flatten()).and_then(|v| v.as_u64()).unwrap_or(10);
                if ok && min > 0 && last.elapsed() >= Duration::from_secs(min * 60) {
                    last = Instant::now();
                    start_index(&h);
                }
            }
        });
    Ok(())
}

/// Befehl ausfuehren: Name wie in der Oberflaeche (`invoke`), Argumente als JSON-Objekt mit camelCase-Namen.
/// None = unbekannter Befehl (die Huelle hat vielleicht einen eigenen, z. B. Updater).
pub fn dispatch(app: AppHandle, cmd: &str, args: Value) -> Option<host::CmdFuture> {
    Some(match cmd {
        "library_list" => cmd::library::library_list::call(app, args),
        "dirs_list" => cmd::files::dirs_list::call(app, args),
        "files_access" => cmd::files::files_access::call(app, args),
        "sync_state" => syncnet::sync_state::call(app, args),
        "sync_invite" => syncnet::sync_invite::call(app, args),
        "sync_invite_stop" => syncnet::sync_invite_stop::call(app, args),
        "sync_join" => syncnet::sync_join::call(app, args),
        "sync_now" => syncnet::sync_now::call(app, args),
        "sync_remove" => syncnet::sync_remove::call(app, args),
        "sync_check" => syncnet::sync_check::call(app, args),
        "sync_rename" => syncnet::sync_rename::call(app, args),
        "sync_owner" => syncnet::sync_owner::call(app, args),
        "sync_shared_info" => syncnet::sync_shared_info::call(app, args),
        "sync_unpair_plan" => syncnet::sync_unpair_plan::call(app, args),
        "sync_unpair" => syncnet::sync_unpair::call(app, args),
        "sync_transfer" => transfer::sync_transfer::call(app, args),
        "sync_visible" => transfer::sync_visible::call(app, args),
        "folders_view" => syncfolders::folders_view::call(app, args),
        "rule_save" => syncfolders::rule_save::call(app, args),
        "rule_remove" => syncfolders::rule_remove::call(app, args),
        "rule_hint" => syncfolders::rule_hint::call(app, args),
        "job_add" => syncfolders::job_add::call(app, args),
        "job_cancel" => syncfolders::job_cancel::call(app, args),
        "job_estimate" => syncfolders::job_estimate::call(app, args),
        "pc_dirs" => syncfolders::pc_dirs::call(app, args),
        "sync_default_target" => syncfolders::sync_default_target::call(app, args),
        "target_lost" => syncfolders::target_lost::call(app, args),
        "target_recreate" => syncfolders::target_recreate::call(app, args),
        "target_move" => syncfolders::target_move::call(app, args),
        "target_old" => syncfolders::target_old::call(app, args),
        "phone_list" => live::phone_list::call(app, args),
        "phone_ask_access" => live::phone_ask_access::call(app, args),
        "sync_fetch" => live::sync_fetch::call(app, args),
        "bg_state" => bg::bg_state::call(app, args),
        "bg_action" => bg::bg_action::call(app, args),
        "bg_view" => bg::bg_view::call(app, args),
        "job_add_files" => live::job_add_files::call(app, args),
        "folders_setup_done" => syncfolders::folders_setup_done::call(app, args),
        "folders_new" => syncfolders::folders_new::call(app, args),
        "folders_decide" => syncfolders::folders_decide::call(app, args),
        "photos_set" => syncfolders::photos_set::call(app, args),
        "folders_pending" => syncfolders::folders_pending::call(app, args),
        "ext_take" => cmd::ext::ext_take::call(app, args),
        "ext_dir" => cmd::ext::ext_dir::call(app, args),
        "ext_info" => cmd::ext::ext_info::call(app, args),
        "ext_rotate" => cmd::ext::ext_rotate::call(app, args),
        "ext_trash" => cmd::ext::ext_trash::call(app, args),
        "ext_bin" => cmd::ext::ext_bin::call(app, args),
        "ext_copy" => cmd::ext::ext_copy::call(app, args),
        "ext_reveal" => cmd::ext::ext_reveal::call(app, args),
        "open_system" => cmd::app::open_system::call(app, args),
        "video_fullscreen" => cmd::app::video_fullscreen::call(app, args),
        "print_photos" => cmd::app::print_photos::call(app, args),
        "print_ids" => cmd::app::print_ids::call(app, args),
        "report_info" => cmd::report::report_info::call(app, args),
        "report_save" => cmd::report::report_save::call(app, args),
        "report_share" => cmd::report::report_share::call(app, args),
        "files_access_request" => cmd::files::files_access_request::call(app, args),
        "media_access" => cmd::files::media_access::call(app, args),
        "media_access_request" => cmd::files::media_access_request::call(app, args),
        "app_leave" => cmd::files::app_leave::call(app, args),
        "motion_save" => cmd::files::motion_save::call(app, args),
        "library_add" => cmd::library::library_add::call(app, args),
        "library_remove" => cmd::library::library_remove::call(app, args),
        "library_remap_check" => cmd::library::library_remap_check::call(app, args),
        "library_remap" => cmd::library::library_remap::call(app, args),
        "docs_list" => cmd::docs::docs_list::call(app, args),
        "docs_detail" => cmd::docs::docs_detail::call(app, args),
        "docs_counts" => cmd::docs::docs_counts::call(app, args),
        "docs_set" => cmd::docs::docs_set::call(app, args),
        "docs_due_set" => cmd::docs::docs_due_set::call(app, args),
        "docs_due_done" => cmd::docs::docs_due_done::call(app, args),
        "docs_upcoming" => cmd::docs::docs_upcoming::call(app, args),
        "docs_suggest" => cmd::docs::docs_suggest::call(app, args),
        "docs_pick" => cmd::docs::docs_pick::call(app, args),
        "docs_unpick" => cmd::docs::docs_unpick::call(app, args),
        "docs_export_preview" => cmd::docs::docs_export_preview::call(app, args),
        "docs_export_run" => cmd::docs::docs_export_run::call(app, args),
        "docs_region" => cmd::docs::docs_region::call(app, args),
        // 0.4.2 „Text“ im Betrachter
        "photo_text" => cmd::textgrab::photo_text::call(app, args),
        "fv_text" => cmd::textgrab::fv_text::call(app, args),
        "share_text" => cmd::textgrab::share_text::call(app, args),
        "docs_layer" => cmd::docs::docs_layer::call(app, args),
        "docs_rotate" => cmd::docs::docs_rotate::call(app, args),
        "docs_rotate_save" => cmd::docs::docs_rotate_save::call(app, args),
        "docs_find_text" => cmd::docs::docs_find_text::call(app, args),
        "docs_find_logo" => cmd::docs::docs_find_logo::call(app, args),
        "docs_apply" => cmd::docs::docs_apply::call(app, args),
        "docs_rules" => cmd::docs::docs_rules::call(app, args),
        "docs_rule_hits" => cmd::docs::docs_rule_hits::call(app, args),
        "docs_rule_add" => cmd::docs::docs_rule_add::call(app, args),
        "docs_rule_delete" => cmd::docs::docs_rule_delete::call(app, args),
        "docs_scan" => cmd::docs::docs_scan::call(app, args),
        "docs_scan_copy" => cmd::docs::docs_scan_copy::call(app, args),
        "packs_list" => cmd::packs::packs_list::call(app, args),
        "packs_install" => cmd::packs::packs_install::call(app, args),
        "packs_remove" => cmd::packs::packs_remove::call(app, args),
        "index_start" => cmd::index::index_start::call(app, args),
        "index_stop" => cmd::index::index_stop::call(app, args),
        "index_status" => cmd::index::index_status::call(app, args),
        "index_overview" => cmd::index::index_overview::call(app, args),
        "index_pause" => cmd::index::index_pause::call(app, args),
        "index_force" => cmd::index::index_force::call(app, args),
        "storage_info" => cmd::storage::storage_info::call(app, args),
        "storage_move_db" => cmd::storage::storage_move_db::call(app, args),
        "storage_move_cache" => cmd::storage::storage_move_cache::call(app, args),
        "storage_reset" => cmd::storage::storage_reset::call(app, args),
        "backup_now" => cmd::storage::backup_now::call(app, args),
        "backup_restore" => cmd::storage::backup_restore::call(app, args),
        "timeline" => cmd::library::timeline::call(app, args),
        "geo" => cmd::library::geo::call(app, args),
        "libraries_list" => cmd::library::libraries_list::call(app, args),
        "libraries_select" => cmd::library::libraries_select::call(app, args),
        "library_save" => cmd::library::library_save::call(app, args),
        "library_delete" => cmd::library::library_delete::call(app, args),
        "asset_detail" => cmd::library::asset_detail::call(app, args),
        "stats" => cmd::library::stats::call(app, args),
        "settings_get" => cmd::library::settings_get::call(app, args),
        "settings_set" => cmd::library::settings_set::call(app, args),
        "show_in_folder" => cmd::app::show_in_folder::call(app, args),
        "copy_to" => cmd::files::copy_to::call(app, args),
        "copy_clipboard" => cmd::files::copy_clipboard::call(app, args),
        "fav_list" => cmd::files::fav_list::call(app, args),
        "fav_set" => cmd::files::fav_set::call(app, args),
        "trash_delete" => cmd::files::trash_delete::call(app, args),
        "edit_rotate" => cmd::files::edit_rotate::call(app, args),
        "edit_apply" => cmd::files::edit_apply::call(app, args),
        "edit_crop" => cmd::files::edit_crop::call(app, args),
        "date_fix" => cmd::files::date_fix::call(app, args),
        "trash_restore" => cmd::files::trash_restore::call(app, args),
        "dups_list" => cmd::files::dups_list::call(app, args),
        "dups_trash" => cmd::files::dups_trash::call(app, args),
        "trash_purge" => cmd::files::trash_purge::call(app, args),
        "trash_list" => cmd::files::trash_list::call(app, args),
        "open_external" => cmd::app::open_external::call(app, args),
        "ui_log" => cmd::app::ui_log::call(app, args),
        "dev_view" => cmd::app::dev_view::call(app, args),
        "gpus" => cmd::app::gpus::call(app, args),
        "people_view" => cmd::people::people_view::call(app, args),
        "people_busy" => cmd::people::people_busy::call(app, args),
        "people_set" => cmd::people::people_set::call(app, args),
        "people_assign" => cmd::people::people_assign::call(app, args),
        "people_undo" => cmd::people::people_undo::call(app, args),
        "people_rename" => cmd::people::people_rename::call(app, args),
        "people_done" => cmd::people::people_done::call(app, args),
        "people_birth" => cmd::people::people_birth::call(app, args),
        "people_reset" => cmd::people::people_reset::call(app, args),
        "people_forget" => cmd::people::people_forget::call(app, args),
        "people_clash" => cmd::people::people_clash::call(app, args),
        "quiz_next" => cmd::people::quiz_next::call(app, args),
        "quiz_skip" => cmd::people::quiz_skip::call(app, args),
        "quiz_again" => cmd::people::quiz_again::call(app, args),
        "face_candidates" => cmd::people::face_candidates::call(app, args),
        "face_name" => cmd::people::face_name::call(app, args),
        "group_photos" => cmd::people::group_photos::call(app, args),
        "photos_of" => cmd::people::photos_of::call(app, args),
        "asset_faces" => cmd::search::asset_faces::call(app, args),
        "albums_list" => cmd::albums::albums_list::call(app, args),
        "album_photos" => cmd::albums::album_photos::call(app, args),
        "album_set" => cmd::albums::album_set::call(app, args),
        "album_exclude" => cmd::albums::album_exclude::call(app, args),
        "album_create" => cmd::albums::album_create::call(app, args),
        "album_add" => cmd::albums::album_add::call(app, args),
        "album_delete" => cmd::albums::album_delete::call(app, args),
        "album_shares" => cmd::albums::album_shares::call(app, args),
        "album_share" => cmd::albums::album_share::call(app, args),
        "device_show" => cmd::albums::device_show::call(app, args),
        "device_adopt" => cmd::albums::device_adopt::call(app, args),
        "asset_foreign" => cmd::albums::asset_foreign::call(app, args),
        "asset_albums" => cmd::search::asset_albums::call(app, args),
        "geo_missing" => cmd::search::geo_missing::call(app, args),
        "geo_set" => cmd::search::geo_set::call(app, args),
        "geo_place" => cmd::search::geo_place::call(app, args),
        "geo_clear" => cmd::search::geo_clear::call(app, args),
        "search" => cmd::search::search::call(app, args),
        "clip_status" => cmd::search::clip_status::call(app, args),
        "search_warm" => cmd::search::search_warm::call(app, args),
        "search_facets" => cmd::search::search_facets::call(app, args),
        "people_names" => cmd::search::people_names::call(app, args),
        "folders" => cmd::search::folders::call(app, args),
        "folder_photos" => cmd::search::folder_photos::call(app, args),
        "map_zones" => cmd::search::map_zones::call(app, args),
        "zone_set" => cmd::search::zone_set::call(app, args),
        "zone_delete" => cmd::search::zone_delete::call(app, args),
        "organize_preview" => cmd::tools::organize_preview::call(app, args),
        "organize_run" => cmd::tools::organize_run::call(app, args),
        "export_run" => cmd::tools::export_run::call(app, args),
        "journal_undo" => cmd::tools::journal_undo::call(app, args),
        "journal_list" => cmd::tools::journal_list::call(app, args),
        "journal_forget" => cmd::tools::journal_forget::call(app, args),
        "task_stop" => cmd::tools::task_stop::call(app, args),
        "task_status" => cmd::tools::task_status::call(app, args),
        "reveal_path" => cmd::tools::reveal_path::call(app, args),
        "log_read" => cmd::tools::log_read::call(app, args),
        "file_share" => cmd::tools::file_share::call(app, args),
        "app_version" => cmd::app::app_version::call(app, args),
        "app_build" => cmd::app::app_build::call(app, args),
        "peer_versions" => cmd::app::peer_versions::call(app, args),
        "licenses" => cmd::app::licenses::call(app, args),
        "fm_places" => cmd::fileman::fm_places::call(app, args),
        "fm_list" => cmd::fileman::fm_list::call(app, args),
        "fm_page" => cmd::fileman::fm_page::call(app, args),
        "fm_usage" => cmd::fileman::fm_usage::call(app, args),
        "fm_mkdir" => cmd::fileman::fm_mkdir::call(app, args),
        "fm_rename" => cmd::fileman::fm_rename::call(app, args),
        "fm_transfer" => cmd::fileman::fm_transfer::call(app, args),
        "fm_trash" => cmd::fileman::fm_trash::call(app, args),
        "fm_trash_list" => cmd::fileman::fm_trash_list::call(app, args),
        "fm_trash_restore" => cmd::fileman::fm_trash_restore::call(app, args),
        "fm_trash_purge" => cmd::fileman::fm_trash_purge::call(app, args),
        "fm_open" => cmd::fileman::fm_open::call(app, args),
        "fm_share" => cmd::fileman::fm_share::call(app, args),
        "platform_caps" => cmd::fileman::platform_caps::call(app, args),
        "remote_fm" => filenet::remote_fm::call(app, args),
        "remote_status" => filenet::remote_status::call(app, args),
        "remote_cancel" => filenet::remote_cancel::call(app, args),
        "remote_send" => filenet::remote_send::call(app, args),
        "remote_fetch" => filenet::remote_fetch::call(app, args),
        "remote_open" => filenet::remote_open::call(app, args),
        "shared_take" => filenet::shared_take::call(app, args),
        "net_list" => netdrive::net_list::call(app, args),
        "net_discover" => netdrive::net_discover::call(app, args),
        "space_plan" => space::space_plan::call(app, args),
        "space_free" => space::space_free::call(app, args),
        "phone_space" => space::phone_space::call(app, args),
        "phone_places" => phonefs::phone_places::call(app, args),
        "phone_fm" => phonefs::phone_fm::call(app, args),
        "phone_open" => phonefs::phone_open::call(app, args),
        "net_add" => netdrive::net_add::call(app, args),
        "net_remove" => netdrive::net_remove::call(app, args),
        "net_list_dir" => netdrive::net_list_dir::call(app, args),
        "net_mkdir" => netdrive::net_mkdir::call(app, args),
        "net_rename" => netdrive::net_rename::call(app, args),
        "net_delete" => netdrive::net_delete::call(app, args),
        "net_transfer" => netdrive::net_transfer::call(app, args),
        "net_open" => netdrive::net_open::call(app, args),
        "fv_pdf" => fview::fv_pdf::call(app, args),
        "fv_share" => fview::fv_share::call(app, args),
        "fv_save" => fview::fv_save::call(app, args),
        "ft_read" => fview::ft_read::call(app, args),
        "ft_save" => fview::ft_save::call(app, args),
        "fd_stat" => fview::fd_stat::call(app, args),
        "fd_save" => fview::fd_save::call(app, args),
        "fd_restore" => fview::fd_restore::call(app, args),
        "ft_new" => fview::ft_new::call(app, args),
        "server_probe" => servermove::server_probe::call(app, args),
        "server_login" => servermove::server_login::call(app, args),
        "server_view" => servermove::server_view::call(app, args),
        "wmap_state" => winmap::wmap_state::call(app, args),
        "wmap_connect" => winmap::wmap_connect::call(app, args),
        "wmap_disconnect" => winmap::wmap_disconnect::call(app, args),
        "move_plan" => servermove::move_plan::call(app, args),
        "move_start" => servermove::move_start::call(app, args),
        "move_status" => servermove::move_status::call(app, args),
        "move_cancel" => servermove::move_cancel::call(app, args),
        // 1.3 Auf Fernseher abspielen
        "cast_devices" => cast::cast_devices::call(app, args),
        "cast_add_ip" => cast::cast_add_ip::call(app, args),
        "cast_remove_ip" => cast::cast_remove_ip::call(app, args),
        "cast_start" => cast::cast_start::call(app, args),
        "cast_ctl" => cast::cast_ctl::call(app, args),
        "cast_status" => cast::cast_status::call(app, args),
        _ => return None,
    })
}

/// Namen aller Befehle (Tests, Server: Liste fuer die Browser-Oberflaeche)
pub const COMMANDS: &[&str] = &[
    "library_list",
    "dirs_list",
    "files_access",
    "sync_state",
    "sync_invite",
    "sync_invite_stop",
    "sync_join",
    "sync_now",
    "sync_remove",
    "sync_check",
    "sync_rename",
    "sync_owner",
    "sync_shared_info",
    "sync_unpair_plan",
    "sync_unpair",
    "sync_transfer",
    "sync_visible",
    "folders_view",
    "rule_save",
    "rule_remove",
    "rule_hint",
    "job_add",
    "job_cancel",
    "job_estimate",
    "pc_dirs",
    "sync_default_target",
    "target_lost",
    "target_recreate",
    "target_move",
    "target_old",
    "phone_list",
    "phone_ask_access",
    "sync_fetch",
    "bg_state",
    "bg_action",
    "bg_view",
    "job_add_files",
    "folders_setup_done",
    "folders_new",
    "folders_decide",
    "photos_set",
    "folders_pending",
    "ext_take",
    "ext_dir",
    "ext_info",
    "ext_rotate",
    "ext_trash",
    "ext_bin",
    "ext_copy",
    "ext_reveal",
    "open_system",
    "print_photos",
    "print_ids",
    "report_info",
    "report_save",
    "report_share",
    "files_access_request",
    "media_access",
    "media_access_request",
    "app_leave",
    "motion_save",
    "library_add",
    "library_remove",
    "library_remap_check",
    "library_remap",
    "docs_list",
    "docs_detail",
    "docs_counts",
    "docs_set",
    "docs_due_set",
    "docs_due_done",
    "docs_upcoming",
    "docs_suggest",
    "docs_pick",
    "docs_unpick",
    "docs_export_preview",
    "docs_export_run",
    "docs_region",
    "docs_layer",
    "docs_rotate",
    "docs_rotate_save",
    "docs_find_text",
    "docs_find_logo",
    "docs_apply",
    "docs_rules",
    "docs_rule_hits",
    "docs_rule_add",
    "docs_rule_delete",
    "docs_scan",
    "docs_scan_copy",
    "packs_list",
    "packs_install",
    "packs_remove",
    "index_start",
    "index_stop",
    "index_status",
    "index_overview",
    "index_pause",
    "index_force",
    "storage_info",
    "storage_move_db",
    "storage_move_cache",
    "storage_reset",
    "backup_now",
    "backup_restore",
    "timeline",
    "geo",
    "libraries_list",
    "libraries_select",
    "library_save",
    "library_delete",
    "asset_detail",
    "stats",
    "settings_get",
    "settings_set",
    "show_in_folder",
    "copy_to",
    "copy_clipboard",
    "fav_list",
    "fav_set",
    "trash_delete",
    "edit_rotate",
    "edit_apply",
    "edit_crop",
    "date_fix",
    "trash_restore",
    "dups_list",
    "dups_trash",
    "trash_purge",
    "trash_list",
    "open_external",
    "ui_log",
    "dev_view",
    "gpus",
    "people_view",
    "people_busy",
    "people_set",
    "people_assign",
    "people_undo",
    "people_rename",
    "people_done",
    "people_birth",
    "people_reset",
    "people_forget",
    "people_clash",
    "quiz_next",
    "quiz_skip",
    "quiz_again",
    "face_candidates",
    "face_name",
    "group_photos",
    "photos_of",
    "asset_faces",
    "albums_list",
    "album_photos",
    "album_set",
    "album_exclude",
    "album_create",
    "album_add",
    "album_delete",
    "album_shares",
    "album_share",
    "device_show",
    "device_adopt",
    "asset_foreign",
    "asset_albums",
    "geo_missing",
    "geo_set",
    "geo_place",
    "geo_clear",
    "search",
    "clip_status",
    "search_warm",
    "search_facets",
    "people_names",
    "folders",
    "folder_photos",
    "map_zones",
    "zone_set",
    "zone_delete",
    "organize_preview",
    "organize_run",
    "export_run",
    "journal_undo",
    "journal_list",
    "journal_forget",
    "task_stop",
    "task_status",
    "reveal_path",
    "log_read",
    "file_share",
    "app_version",
    "app_build",
    "peer_versions",
    "licenses",
    "remote_fm",
    "remote_status",
    "remote_cancel",
    "remote_send",
    "remote_fetch",
    "remote_open",
    "shared_take",
    "fm_share",
    "platform_caps",
    "net_list",
    "net_discover",
    "space_plan",
    "space_free",
    "phone_space",
    "phone_places",
    "phone_fm",
    "phone_open",
    "net_add",
    "net_remove",
    "net_list_dir",
    "net_mkdir",
    "net_rename",
    "net_delete",
    "net_transfer",
    "net_open",
    "fv_pdf",
    "fv_share",
    "fv_save",
    "ft_read",
    "ft_save",
    "fd_stat",
    "fd_save",
    "fd_restore",
    "ft_new",
    "server_probe",
    "server_login",
    "server_view",
    "wmap_state",
    "wmap_connect",
    "wmap_disconnect",
    "move_plan",
    "move_start",
    "move_status",
    "move_cancel",
    "fm_places",
    "fm_list",
    "fm_page",
    "fm_usage",
    "fm_mkdir",
    "fm_rename",
    "fm_transfer",
    "fm_trash",
    "fm_trash_list",
    "fm_trash_restore",
    "fm_trash_purge",
    "fm_open",
    "cast_devices",
    "cast_add_ip",
    "cast_remove_ip",
    "cast_start",
    "cast_ctl",
    "cast_status",
];
