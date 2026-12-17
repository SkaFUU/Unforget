// 0.4 Dateien (uf-core/fileman.rs): Speicherorte, Ordner, Kopieren/Verschieben, Papierkorb – fuer PC, Server und
// Handy gleich. Die Rechte prueft der Kern (Sichtbereich des Kontos bzw. Bibliotheksordner). Laengere Arbeit laeuft
// im Hintergrund-Thread, der Sichtbereich wird dorthin mitgenommen.
#![allow(unused_imports)]
use crate::*;
use uf_core::fileman;

/// im Hintergrund-Thread mit dem Sichtbereich der Anfrage
async fn job<T: Send + 'static>(app: &AppHandle, f: impl FnOnce(&uf_core::rusqlite::Connection) -> anyhow::Result<T> + Send + 'static) -> R<T> {
    let db = app.state::<AppState>().db.clone();
    let scope = uf_core::nas::current();
    // 1.2.7 Protokoll: wer handelt, gilt wie der Sichtbereich je Thread
    let actor = uf_core::audit::actor();
    crate::async_runtime::spawn_blocking(move || {
        let _g = uf_core::nas::enter(scope);
        let _a = uf_core::audit::act(actor);
        f(&db.conn()?)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// nach Aenderungen: neu einlesen (Fotos/Dokumente in Bibliotheksordnern) und die Oberflaeche benachrichtigen
fn changed(app: &AppHandle, o: &fileman::Outcome) {
    if o.done > 0 {
        let _ = app.emit("files-changed", ());
        start_index(app);
    }
}

#[uf_cmd::command]
pub async fn fm_places(state: State<'_, AppState>) -> R<Vec<fileman::Place>> {
    fileman::places(&state.db.conn().map_err(err)?).map_err(err)
}

#[uf_cmd::command]
pub async fn fm_list(app: AppHandle, path: String) -> R<Vec<fileman::Entry>> {
    job(&app, move |c| fileman::list(c, &path)).await
}

/// Ordnerinhalt seitenweise (grosse Ordner: erste Seite sofort, Rest nachladen)
#[uf_cmd::command]
pub async fn fm_page(app: AppHandle, path: String, offset: usize, limit: usize) -> R<Value> {
    let (items, total) = job(&app, move |c| fileman::page(c, &path, offset, limit)).await?;
    Ok(serde_json::json!({ "items": items, "total": total }))
}

/// Wofuer der Platz eines Speicherorts verwendet wird (Fotos, Videos, WhatsApp, Downloads, Dokumente, Sonstiges);
/// wird bei Bedarf im Hintergrund berechnet (busy) – die Oberflaeche fragt dann nach
#[uf_cmd::command]
pub async fn fm_usage(app: AppHandle, path: String) -> R<Value> {
    let (u, busy) = job(&app, move |c| fileman::usage(c, &path)).await?;
    Ok(serde_json::json!({ "usage": u, "busy": busy }))
}

#[uf_cmd::command]
pub async fn fm_mkdir(app: AppHandle, state: State<'_, AppState>, path: String, name: String) -> R<String> {
    let p = fileman::mkdir(&state.db.conn().map_err(err)?, &path, &name).map_err(err)?;
    let _ = app.emit("files-changed", ());
    Ok(p)
}

#[uf_cmd::command]
pub async fn fm_rename(app: AppHandle, state: State<'_, AppState>, path: String, name: String) -> R<String> {
    let p = fileman::rename(&state.db.conn().map_err(err)?, &path, &name).map_err(err)?;
    changed(&app, &fileman::Outcome { done: 1, ..Default::default() });
    Ok(p)
}

/// Datei mit dem passenden Programm des Systems oeffnen (Windows-App; am Server oeffnet der Browser /uf/fsget)
#[uf_cmd::command]
pub async fn fm_open(state: State<'_, AppState>, path: String) -> R<()> {
    let (p, _) = fileman::allow(&state.db.conn().map_err(err)?, &path, false).map_err(err)?;
    crate::platform::open(&p)
}

/// Handy: Dateien an andere Apps geben (Teilen-Menue von Android)
#[uf_cmd::command]
pub async fn fm_share(state: State<'_, AppState>, paths: Vec<String>, title: Option<String>) -> R<()> {
    let c = state.db.conn().map_err(err)?;
    let mut ok = vec![];
    for p in &paths {
        let (real, _) = fileman::allow(&c, p, false).map_err(err)?;
        if real.is_file() {
            ok.push(real.to_string_lossy().to_string());
        }
    }
    if ok.is_empty() {
        return Err("Keine Datei zum Teilen".into());
    }
    crate::platform::share(&ok, title.as_deref().unwrap_or(""))
}

/// Was dieses Geraet kann: open, reveal, clipboard, share (die Oberflaeche blendet den Rest aus)
#[uf_cmd::command]
pub async fn platform_caps() -> R<Value> {
    Ok(crate::platform::caps())
}

/// Kopieren (mv = false) oder verschieben in den Ordner dest
#[uf_cmd::command]
pub async fn fm_transfer(app: AppHandle, paths: Vec<String>, dest: String, mv: bool) -> R<fileman::Outcome> {
    let o = job(&app, move |c| fileman::transfer(c, &paths, &dest, mv)).await?;
    changed(&app, &o);
    Ok(o)
}

#[uf_cmd::command]
pub async fn fm_trash(app: AppHandle, paths: Vec<String>) -> R<fileman::Outcome> {
    let o = job(&app, move |c| fileman::trash(c, &paths)).await?;
    changed(&app, &o);
    Ok(o)
}

#[uf_cmd::command]
pub async fn fm_trash_list(app: AppHandle) -> R<Vec<fileman::TrashEntry>> {
    job(&app, fileman::trash_list).await
}

#[uf_cmd::command]
pub async fn fm_trash_restore(app: AppHandle, paths: Vec<String>) -> R<fileman::Outcome> {
    let o = job(&app, move |c| fileman::trash_restore(c, &paths)).await?;
    changed(&app, &o);
    Ok(o)
}

/// Endgueltig loeschen (paths None = alles, was man sieht)
#[uf_cmd::command]
pub async fn fm_trash_purge(app: AppHandle, paths: Option<Vec<String>>) -> R<fileman::Outcome> {
    let o = job(&app, move |c| fileman::trash_purge(c, paths.as_deref())).await?;
    let _ = app.emit("files-changed", ());
    Ok(o)
}
