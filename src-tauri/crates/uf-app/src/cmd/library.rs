// Bibliothek (Ordner, Zeitleiste, Karte, Details, Einstellungen)
#![allow(unused_imports)]
use crate::*;

// ---------- Befehle ----------
#[uf_cmd::command]
pub async fn library_list(state: State<'_, AppState>) -> R<Vec<library::Root>> {
    library::roots(&state.db.conn().map_err(err)?).map_err(err)
}

/// area: photos (Standard) | documents
#[uf_cmd::command]
pub async fn library_add(app: AppHandle, state: State<'_, AppState>, path: String, area: Option<String>) -> R<i64> {
    let id = library::add_root_area(&state.db.conn().map_err(err)?, &path, area.as_deref().unwrap_or("photos")).map_err(err)?;
    start_index(&app);
    Ok(id)
}

#[uf_cmd::command]
pub async fn library_remove(app: AppHandle, state: State<'_, AppState>, id: i64) -> R<()> {
    library::remove_root(&state.db.conn().map_err(err)?, id).map_err(err)?;
    let _ = app.emit("library-changed", ());
    Ok(())
}

/// 1.2.12 „Ordner umhängen“ vorab: wie viele bekannte Dateien liegen unter dem neuen Pfad?
#[uf_cmd::command]
pub async fn library_remap_check(state: State<'_, AppState>, id: i64, path: String) -> R<library::RemapCheck> {
    let db = state.db.clone();
    crate::async_runtime::spawn_blocking(move || library::remap_check(&db.conn()?, id, &path)).await.map_err(err)?.map_err(err)
}

/// 1.2.12 Bibliotheksordner auf neuen Pfad umhängen: Einlesen anhalten, Datenbank sichern, umhängen, Unterschiede einlesen
#[uf_cmd::command]
pub async fn library_remap(app: AppHandle, id: i64, path: String) -> R<Value> {
    let a = app.clone();
    let out = crate::async_runtime::spawn_blocking(move || -> anyhow::Result<Value> {
        let state = a.state::<AppState>();
        if state.task.lock().is_some() {
            anyhow::bail!("Gerade werden Dateien verschoben – bitte danach noch einmal");
        }
        // laufendes Einlesen anhalten (sonst schreibt es mit dem alten Pfad weiter)
        if let Some(c) = state.indexer.lock().as_ref() {
            c.cancel.store(true, Ordering::Relaxed);
        }
        for _ in 0..300 {
            if state.indexer.lock().is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if state.indexer.lock().is_some() {
            anyhow::bail!("Das Einlesen hält gerade nicht an – bitte gleich noch einmal");
        }
        let mut c = state.db.conn()?;
        library::remap_target_ok(&c, id, &path)?;
        let backup = backup_before(&state.data, &c)?;
        let (old, new) = library::remap_root(&mut c, id, &path)?;
        uf_core::uflog!("library", "Ordner umgehängt: {old} -> {new} (Sicherung {})", backup.display());
        Ok(serde_json::json!({ "old": old, "path": new, "backup": backup.to_string_lossy() }))
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    let _ = app.emit("library-changed", ());
    start_index(&app);
    Ok(out)
}

/// Sicherung der Datenbank vor dem Umhängen (backups/vor-umhaengen-<Zeit>.db, die letzten 3 bleiben)
fn backup_before(data: &std::path::Path, c: &uf_core::rusqlite::Connection) -> anyhow::Result<std::path::PathBuf> {
    let dir = data.join("backups");
    std::fs::create_dir_all(&dir)?;
    let dst = dir.join(format!("vor-umhaengen-{}.db", db::now_ms()));
    uf_core::storage::snapshot(c, &dst)?;
    let mut old: Vec<_> = std::fs::read_dir(&dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("vor-umhaengen-") && n.ends_with(".db")))
        .collect();
    old.sort();
    while old.len() > 3 {
        let _ = std::fs::remove_file(old.remove(0));
    }
    Ok(dst)
}

#[uf_cmd::command]
pub async fn timeline(state: State<'_, AppState>, scope: Option<Vec<String>>) -> R<library::Timeline> {
    let c = state.db.conn().map_err(err)?;
    let tl = library::timeline(&c).map_err(err)?;
    // Bereich (Handy: gewaehlter Ordner) und gewaehlte Bibliotheken (PC); nicht erreichbare markiert
    library::for_view(&c, tl, scope.as_deref().unwrap_or_default()).map_err(err)
}

#[uf_cmd::command]
pub async fn geo(state: State<'_, AppState>) -> R<library::Geo> {
    let c = state.db.conn().map_err(err)?;
    let g = library::geo(&c).map_err(err)?;
    // Karte: nur Fotos der gewaehlten Bibliotheken
    let Some(keep) = uf_core::libraries::view_ids(&c).map_err(err)? else { return Ok(g) };
    let mut out = library::Geo::default();
    for i in 0..g.ids.len() {
        if keep.contains(&g.ids[i]) {
            out.ids.push(g.ids[i]);
            out.lat.push(g.lat[i]);
            out.lon.push(g.lon[i]);
            out.t.push(g.t[i]);
            out.day.push(g.day[i]);
            out.video.push(g.video[i]);
        }
    }
    Ok(out)
}

/// Bibliotheken am PC (Dieser PC, je Handy, eigene) mit Anzahl, dazu die Auswahl
#[uf_cmd::command]
pub async fn libraries_list(state: State<'_, AppState>) -> R<Value> {
    let c = state.db.conn().map_err(err)?;
    let libs = uf_core::libraries::list_counted(&c).map_err(err)?;
    Ok(serde_json::json!({ "libs": libs, "selected": uf_core::libraries::selected(&c).map_err(err)? }))
}

/// Auswahl (leer = alle); lokal, nie abgeglichen
#[uf_cmd::command]
pub async fn libraries_select(app: AppHandle, state: State<'_, AppState>, keys: Vec<String>) -> R<()> {
    db::setting_set(&state.db.conn().map_err(err)?, &uf_core::libraries::sel_key(), &serde_json::json!(keys)).map_err(err)?;
    let _ = app.emit("libraries-changed", ());
    Ok(())
}

/// Eigene Bibliothek anlegen/aendern (Name, Ordner – auch Netzlaufwerk/UNC); neue Ordner werden eingelesen
#[uf_cmd::command]
pub async fn library_save(app: AppHandle, state: State<'_, AppState>, id: Option<i64>, name: String, dirs: Vec<String>) -> R<i64> {
    let id = uf_core::libraries::save(&state.db.conn().map_err(err)?, id, &name, &dirs).map_err(err)?;
    let _ = app.emit("libraries-changed", ());
    start_index(&app);
    Ok(id)
}

/// Eigene Bibliothek loeschen – nur aus Unforget, die Dateien bleiben
#[uf_cmd::command]
pub async fn library_delete(app: AppHandle, state: State<'_, AppState>, id: i64) -> R<()> {
    uf_core::libraries::delete(&state.db.conn().map_err(err)?, id).map_err(err)?;
    let _ = app.emit("libraries-changed", ());
    Ok(())
}

#[uf_cmd::command]
pub async fn asset_detail(state: State<'_, AppState>, id: i64, exif: bool) -> R<library::Detail> {
    library::detail(&state.db.conn().map_err(err)?, id, exif).map_err(err)
}

#[uf_cmd::command]
pub async fn stats(state: State<'_, AppState>) -> R<library::Stats> {
    library::stats(&state.db, &state.cache).map_err(err)
}

#[uf_cmd::command]
pub async fn settings_get(state: State<'_, AppState>) -> R<serde_json::Map<String, Value>> {
    let mut all = db::settings_all(&state.db.conn().map_err(err)?).map_err(err)?;
    // 1.2.6 A4: Mitglieder bekommen nur, was ihre Oberfläche liest – keine Pfade, Kennungen, Sitzungen, Namen
    if uf_core::nas::current().is_some_and(|s| !s.admin) {
        all.retain(|k, _| MEMBER_SETTINGS.contains(&k.as_str()));
    }
    Ok(all)
}

/// Einstellungen, die ein Mitglied am Server lesen darf (Anzeige: Ortsnamen, Kategorien, Dokumente, Karte, Personen)
pub const MEMBER_SETTINGS: &[&str] = &["lang", "geocode", "customCats", "docScan", "ocr", "clip", "faces", "tiles", "faceMinGroup", "syncLayout"];

/// Einstellung speichern; Datums-Einstellungen bestimmen das Aufnahmedatum neu
#[uf_cmd::command]
pub async fn settings_set(app: AppHandle, state: State<'_, AppState>, key: String, value: Value) -> R<()> {
    // 1.2.6: Sicherungsziel nie in den Datenordner von Unforget
    if key == "syncTarget" {
        if let Some(p) = value.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            if uf_core::synctarget::in_data_dir(&state.db.conn().map_err(err)?, std::path::Path::new(p)) {
                return Err(uf_core::synctarget::IN_DATA.into());
            }
            // 1.2.6 F: am Server nur Ordner in Freigaben mit Schreibrecht
            uf_core::fileman::allow_share_write(p).map_err(err)?;
        }
    }
    db::setting_set(&state.db.conn().map_err(err)?, &key, &value).map_err(err)?;
    // Sichern im Hintergrund (Handy): Planung bei Android anpassen
    crate::bg::setting_changed(&app, &key);
    if key == "utcPrefixes" || key == "videoDateFromName" {
        index::recompute_dates(&state.db).map_err(err)?;
        state.people.mark();
        let _ = app.emit("library-changed", ());
    }
    if key.starts_with("face") {
        state.people.mark();
    }
    // Inhaltssuche eingeschaltet: fehlende Bildmerkmale gleich einlesen
    if key == "clip" && value.as_bool() == Some(true) {
        start_index(&app);
    }
    // Texterkennung ein- bzw. umgeschaltet: laufenden Lauf mit den neuen Einstellungen neu starten
    if key == "ocr" || key == "ocrDevice" {
        restart_index(&app);
    }
    // nur das Dokument zeigen an/aus: Logo-Kacheln der Dokument-Fotos haengen am gezeigten Bild
    if key == "docScan" {
        uf_core::docs::scan_changed(&state.db.conn().map_err(err)?).map_err(err)?;
        restart_index(&app);
    }
    // eigene Betriebsnamen geaendert: Eingang/Ausgang aller Dokumente neu bestimmen (schnell, nur aus dem Text)
    if key == "ownNames" {
        uf_core::docs::facts_stale(&state.db.conn().map_err(err)?).map_err(err)?;
        restart_index(&app);
    }
    // Regel „wann einlesen“ geaendert: gleich anwenden
    if key.starts_with("idx") && gate(&state) != *state.gate.lock() {
        restart_index(&app);
    }
    Ok(())
}
