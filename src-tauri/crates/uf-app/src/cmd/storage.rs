// Speicherort und Sicherung (uf-core/storage.rs)
#![allow(unused_imports)]
use crate::*;

// ---------- Speicherort und Sicherung (uf-core/storage.rs) ----------
pub(crate) fn setting_str(state: &AppState, key: &str) -> Option<String> {
    state.db.conn().ok().and_then(|c| db::setting_get(&c, key).ok().flatten()).and_then(|v| v.as_str().map(String::from)).filter(|s| !s.is_empty())
}

pub(crate) fn do_backup(state: &AppState) -> anyhow::Result<uf_core::storage::Backup> {
    let dir = setting_str(state, "backupDir").ok_or_else(|| anyhow::anyhow!("Kein Ordner für die Sicherung gewählt"))?;
    let keep = state.db.conn().ok().and_then(|c| db::setting_get(&c, "backupKeep").ok().flatten()).and_then(|v| v.as_u64()).unwrap_or(7) as usize;
    let c = state.db.conn()?;
    let b = uf_core::storage::backup(&c, &std::env::temp_dir(), std::path::Path::new(&dir), keep)?;
    db::setting_set(&c, "backupLast", &serde_json::json!(db::now_ms()))?;
    db::setting_set(&c, "backupError", &serde_json::json!(""))?;
    Ok(b)
}

/// einmal am Tag (und nur, wenn ein Ordner gewaehlt ist)
pub(crate) fn backup_due(state: &AppState) -> anyhow::Result<()> {
    if setting_str(state, "backupDir").is_none() {
        return Ok(());
    }
    let last = state.db.conn()?.query_row("SELECT value FROM setting WHERE key='backupLast'", [], |r| r.get::<_, String>(0)).ok().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    if db::now_ms() - last < 24 * 3600 * 1000 {
        return Ok(());
    }
    if let Err(e) = do_backup(state) {
        // Netzlaufwerk nicht erreichbar: in einer Stunde wieder versuchen, Fehler in den Einstellungen zeigen
        let c = state.db.conn()?;
        db::setting_set(&c, "backupLast", &serde_json::json!(db::now_ms() - 23 * 3600 * 1000))?;
        db::setting_set(&c, "backupError", &serde_json::json!(e.to_string()))?;
    }
    Ok(())
}

#[derive(serde::Serialize)]
pub struct StorageInfo {
    data: String,
    cache: String,
    data_default: bool,
    cache_default: bool,
    cache_remote: bool,
    backup_dir: Option<String>,
    backups: Vec<uf_core::storage::Backup>,
    backup_error: Option<String>,
}

#[uf_cmd::command]
pub async fn storage_info(state: State<'_, AppState>) -> R<StorageInfo> {
    let loc = uf_core::storage::read_location(&state.app_dir);
    let dir = setting_str(&state, "backupDir");
    Ok(StorageInfo {
        data: state.data.display().to_string(),
        cache: state.cache.root.display().to_string(),
        data_default: loc.data.is_none(),
        cache_default: loc.cache.is_none(),
        cache_remote: uf_core::storage::is_remote(&state.cache.root),
        backups: dir.as_deref().map(|d| uf_core::storage::list_backups(std::path::Path::new(d))).unwrap_or_default(),
        backup_dir: dir,
        backup_error: setting_str(&state, "backupError"),
    })
}

/// Datenbank in einen anderen (lokalen) Ordner, danach Neustart
#[uf_cmd::command]
pub async fn storage_move_db(app: AppHandle, dir: String) -> R<()> {
    let state = app.state::<AppState>();
    let c = state.db.conn().map_err(err)?;
    let new = uf_core::storage::move_db(&c, &state.data, std::path::Path::new(&dir).join("Unforget").as_path()).map_err(err)?;
    let mut loc = uf_core::storage::read_location(&state.app_dir);
    loc.data = Some(new);
    uf_core::storage::write_location(&state.app_dir, &loc).map_err(err)?;
    app.restart();
}

/// Vorschaubilder in einen anderen Ordner (auch Netzlaufwerk): kopieren mit Fortschritt ("storage-progress"), dann Neustart
#[uf_cmd::command]
pub async fn storage_move_cache(app: AppHandle, dir: String) -> R<()> {
    let state = app.state::<AppState>();
    let src = state.cache.root.clone();
    let en = state.db.conn().map(|c| uf_core::db::lang_en(&c)).unwrap_or(false);
    let dst = std::path::Path::new(&dir).join(if en { "Unforget-Thumbnails" } else { "Unforget-Vorschaubilder" });
    let a = app.clone();
    crate::async_runtime::spawn_blocking(move || {
        let mut last = Instant::now();
        uf_core::storage::copy_dir(&src, &dst, &mut |d, t| {
            if last.elapsed() >= Duration::from_millis(300) || d == t {
                last = Instant::now();
                let _ = a.emit("storage-progress", (d, t));
            }
            true
        })?;
        let state = a.state::<AppState>();
        let mut loc = uf_core::storage::read_location(&state.app_dir);
        loc.cache = Some(dst);
        uf_core::storage::write_location(&state.app_dir, &loc)
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    app.restart();
}

/// zurueck an den Standard-Ort (Daten werden nicht geloescht)
#[uf_cmd::command]
pub async fn storage_reset(app: AppHandle, what: String) -> R<()> {
    let state = app.state::<AppState>();
    let mut loc = uf_core::storage::read_location(&state.app_dir);
    if what == "cache" {
        loc.cache = None;
    } else {
        // Datenbank an den Standard-Ort zuruecklegen
        let def = app.path().app_data_dir().map_err(err)?;
        if std::env::var_os("UNFORGET_DATA").is_none() && def != state.data {
            let dst = def.join(uf_core::storage::DB_FILE);
            if dst.exists() {
                let _ = std::fs::rename(&dst, def.join("unforget.alt.db"));
            }
            std::fs::create_dir_all(&def).map_err(err)?;
            uf_core::storage::snapshot(&state.db.conn().map_err(err)?, &dst).map_err(err)?;
        }
        loc.data = None;
    }
    uf_core::storage::write_location(&state.app_dir, &loc).map_err(err)?;
    app.restart();
}

#[uf_cmd::command]
pub async fn backup_now(state: State<'_, AppState>) -> R<uf_core::storage::Backup> {
    do_backup(&state).map_err(err)
}

/// Sicherung pruefen und beim Neustart einsetzen
#[uf_cmd::command]
pub async fn backup_restore(app: AppHandle, path: String) -> R<()> {
    let state = app.state::<AppState>();
    uf_core::storage::stage_restore(std::path::Path::new(&path), &state.data).map_err(err)?;
    app.restart();
}
