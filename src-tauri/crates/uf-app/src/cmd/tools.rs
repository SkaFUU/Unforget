// Ordnen, Export, Verlauf (uf-core/organize.rs)
#![allow(unused_imports)]
use crate::*;

// ---------- Ordnen, Export, Verlauf ----------
pub(crate) fn organize_plan(state: &AppState, cfg: &uf_core::organize::Cfg, scope: &Option<Vec<i64>>) -> R<uf_core::organize::Plan> {
    if cfg.area == "documents" {
        // Dokumente brauchen weder Personen noch Alben
        let scope: Option<std::collections::HashSet<i64>> = scope.as_ref().map(|v| v.iter().copied().collect());
        return uf_core::organize::plan_docs(&state.db.conn().map_err(err)?, cfg, scope.as_ref()).map_err(err);
    }
    let persons = state.people.lock().by_item(&state.db).unwrap_or_default();
    let c = state.db.conn().map_err(err)?;
    let st = uf_core::albums::analyze(&c, &persons).map_err(err)?;
    let scope: Option<std::collections::HashSet<i64>> = scope.as_ref().map(|v| v.iter().copied().collect());
    uf_core::organize::plan(&c, cfg, &st, &persons, scope.as_ref()).map_err(err)
}

#[uf_cmd::command]
pub async fn organize_preview(state: State<'_, AppState>, cfg: uf_core::organize::Cfg, scope: Option<Vec<i64>>) -> R<uf_core::organize::Preview> {
    Ok(organize_plan(&state, &cfg, &scope)?.preview())
}

/// Lauf im Hintergrund: Indexieren anhalten, Aufgabe ausfuehren, danach neu einlesen (nur zur Sicherheit, die
/// Datenbank ist schon nachgefuehrt). Fortschritt als Ereignis "task-progress".
pub(crate) fn start_task<F>(app: &AppHandle, f: F) -> R<()>
where
    F: FnOnce(&AppState, &std::sync::atomic::AtomicBool, &(dyn Fn(&uf_core::organize::RunState) + Sync)) -> anyhow::Result<uf_core::organize::RunState> + Send + 'static,
{
    let state = app.state::<AppState>();
    {
        let mut t = state.task.lock();
        if t.is_some() {
            return Err("Es läuft schon eine Aufgabe".into());
        }
        *t = Some(Arc::new(Default::default()));
    }
    let cancel = state.task.lock().clone().unwrap();
    if let Some(c) = state.indexer.lock().as_ref() {
        c.cancel.store(true, Ordering::Relaxed);
    }
    let app = app.clone();
    std::thread::Builder::new()
        .name("uf-task".into())
        .spawn(move || {
            let state = app.state::<AppState>();
            for _ in 0..600 {
                if state.indexer.lock().is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let last = Mutex::new(Instant::now() - Duration::from_secs(1));
            let report = |p: &uf_core::organize::RunState| {
                *state.task_state.lock() = p.clone();
                let mut l = last.lock();
                if !p.running || l.elapsed() >= Duration::from_millis(200) {
                    *l = Instant::now();
                    let _ = app.emit("task-progress", p);
                }
            };
            let r = f(&state, &cancel, &report);
            let p = r.unwrap_or_else(|e| uf_core::organize::RunState { error: Some(e.to_string()), ..state.task_state.lock().clone() });
            let p = uf_core::organize::RunState { running: false, ..p };
            *state.task_state.lock() = p.clone();
            *state.task.lock() = None;
            let _ = app.emit("task-progress", &p);
            let _ = app.emit("library-changed", ());
            start_index(&app);
        })
        .map_err(err)?;
    Ok(())
}

#[uf_cmd::command]
pub async fn organize_run(app: AppHandle, cfg: uf_core::organize::Cfg, scope: Option<Vec<i64>>, delete_without_trash: bool) -> R<()> {
    let _ = app.state::<AppState>().db.conn().map(|c| db::setting_set(&c, "organize", &serde_json::to_value(&cfg).unwrap_or_default()));
    start_task(&app, move |state, cancel, report| {
        let plan = organize_plan(state, &cfg, &scope).map_err(anyhow::Error::msg)?;
        let nt = if delete_without_trash { uf_core::fsops::NoTrash::Delete } else { uf_core::fsops::NoTrash::Keep };
        uf_core::organize::run(&state.db, &plan, nt, cancel, report)
    })
}

#[uf_cmd::command]
pub async fn export_run(app: AppHandle, ids: Option<Vec<i64>>, opts: uf_core::organize::ExportOpts) -> R<()> {
    start_task(&app, move |state, cancel, report| uf_core::organize::export(&state.db, ids.as_deref(), &opts, cancel, report))
}

#[uf_cmd::command]
pub async fn journal_undo(app: AppHandle, id: i64, lang: String) -> R<()> {
    start_task(&app, move |state, cancel, report| uf_core::organize::undo(&state.db, id, &lang, cancel, report))
}

#[uf_cmd::command]
pub fn task_stop(state: State<AppState>) {
    if let Some(c) = state.task.lock().as_ref() {
        c.store(true, Ordering::Relaxed);
    }
}

#[uf_cmd::command]
pub fn task_status(state: State<AppState>) -> uf_core::organize::RunState {
    state.task_state.lock().clone()
}

#[uf_cmd::command]
pub async fn journal_list(state: State<'_, AppState>) -> R<Vec<uf_core::organize::JournalInfo>> {
    uf_core::organize::journals(&state.db.conn().map_err(err)?).map_err(err)
}

#[uf_cmd::command]
pub async fn journal_forget(state: State<'_, AppState>, id: i64) -> R<()> {
    uf_core::organize::journal_forget(&state.db.conn().map_err(err)?, id).map_err(err)
}

/// Datei oder Ordner im Explorer zeigen (Protokoll, Zielordner)
#[uf_cmd::command]
pub async fn reveal_path(path: String) -> R<()> {
    crate::platform::reveal(std::path::Path::new(&path))
}

/// Ergebnisdateien von Ordnen/Export (Protokoll „_Unforget_…csv“) und „Dokumente exportieren“ als ZIP („Dokumente …zip“/
/// „Documents …zip“): nur diese lassen sich hier lesen oder teilen
fn result_file(path: &str) -> R<std::path::PathBuf> {
    let p = std::path::PathBuf::from(path);
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let ok = name.starts_with("_Unforget_") || ((name.starts_with("Dokumente") || name.starts_with("Documents")) && name.ends_with(".zip"));
    if !ok || !p.is_file() {
        return Err("Datei nicht gefunden".into());
    }
    Ok(p)
}

/// Protokoll (CSV) als Text fuer die Anzeige in der App (Handy: dort gibt es keinen Explorer). Hoechstens 2 MB.
#[uf_cmd::command]
pub async fn log_read(path: String) -> R<String> {
    let p = result_file(&path)?;
    if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")) {
        return Err("Kein Protokoll".into());
    }
    let data = std::fs::read(&p).map_err(err)?;
    let data = if data.len() > 2_000_000 { &data[data.len() - 2_000_000..] } else { &data[..] };
    Ok(String::from_utf8_lossy(data).trim_start_matches('\u{feff}').to_string())
}

/// Ergebnisdatei ueber das Teilen-Menue (Handy) weitergeben
#[uf_cmd::command]
pub async fn file_share(path: String, title: String) -> R<()> {
    let p = result_file(&path)?;
    #[cfg(target_os = "android")]
    {
        let h = crate::MEDIA.get().ok_or("Plugin fehlt")?;
        return h.run_mobile_plugin::<serde_json::Value>("shareFiles", serde_json::json!({ "paths": [p.to_string_lossy()], "title": title })).map(|_| ()).map_err(err);
    }
    #[allow(unreachable_code)]
    {
        let _ = (p, title);
        Err("Teilen gibt es hier nicht".into())
    }
}
