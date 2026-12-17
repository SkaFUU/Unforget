// Papierkorb, Bearbeiten, Favoriten, Kopieren
#![allow(unused_imports)]
use crate::*;

// ---------- Papierkorb (uf-core/trash.rs) ----------
pub(crate) async fn trash_job<T: Send + 'static>(app: &AppHandle, f: impl FnOnce(&db::Db, &uf_core::thumbs::Cache) -> anyhow::Result<T> + Send + 'static) -> R<T> {
    let (db, cache) = { let s = app.state::<AppState>(); (s.db.clone(), s.cache.clone()) };
    let r = crate::async_runtime::spawn_blocking(move || f(&db, &cache)).await.map_err(err)?.map_err(err)?;
    app.state::<AppState>().people.lock().dirty = true;
    let _ = app.emit("library-changed", ());
    Ok(r)
}

// ---------- Ordner waehlen am Handy (die Auswahl von Android liefert keine Pfade) ----------
#[derive(serde::Serialize)]
pub struct Dirs {
    path: String,
    parent: Option<String>,
    dirs: Vec<String>,
    /// Bilder/Videos/Dokumente direkt in diesem Ordner (grob, fuer die Anzeige)
    files: usize,
    /// 1.2.6 Server: volle Pfade zu dirs (Freigabeliste) und Anzeige „Freigabe › Unterordner“ statt Pfad
    #[serde(skip_serializing_if = "Option::is_none")]
    paths: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    show: Option<String>,
}

/// 1.2.6 Server: Anzeige eines Pfads in einer Freigabe als „Freigabe › Unterordner …“
pub(crate) fn share_show(share: &uf_core::fileman::Place, real: &std::path::Path) -> String {
    let base = share_base(share);
    let rest = real.strip_prefix(&base).map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect::<Vec<_>>()).unwrap_or_default();
    std::iter::once(share.name.clone()).chain(rest).collect::<Vec<_>>().join(" › ")
}

/// Freigabe-Ordner aufgelöst, ohne \\?\ (wie der Pfad aus dirs_list)
fn share_base(share: &uf_core::fileman::Place) -> std::path::PathBuf {
    std::fs::canonicalize(&share.path).map(|b| std::path::PathBuf::from(uf_core::fileman::plain(&b))).unwrap_or_else(|_| std::path::PathBuf::from(&share.path))
}

/// Unterordner (ohne versteckte); leerer Pfad = interner Speicher des Handys.
/// 1.2.6 Server (angemeldet): nur in beschreibbaren Freigaben, leerer Pfad = Liste dieser Freigaben
#[uf_cmd::command]
pub async fn dirs_list(state: State<'_, AppState>, path: String, device: Option<String>) -> R<Dirs> {
    if uf_core::nas::current().is_some() {
        // 1.2.6: Ziel eines Handys wählen – die beschreibbaren Freigaben des Eigentümers (Verwalter für ein Mitglied)
        let _g = match device.as_deref().filter(|d| !d.is_empty()) {
            Some(dev) => Some(uf_core::nas::enter(crate::syncfolders::phone_write_scope(&state.db.conn().map_err(err)?, dev)?)),
            None => None,
        };
        if path.trim().is_empty() {
            let sh = uf_core::fileman::write_shares();
            return Ok(Dirs { path: String::new(), parent: None, dirs: sh.iter().map(|s| s.name.clone()).collect(), files: 0, paths: Some(sh.into_iter().map(|s| s.path).collect()), show: Some(String::new()) });
        }
        let (real, share) = uf_core::fileman::allow_share_write(&path).map_err(err)?.ok_or("Kein Zugriff.")?;
        // ohne \\?\ – der gewählte Pfad wird als Ziel gespeichert und mit den Freigaben verglichen
        let real = std::path::PathBuf::from(uf_core::fileman::plain(&real));
        let mut d = list_dirs(&real, None)?;
        let base = share_base(&share);
        // „Zurück“ endet an der Freigabe – darüber kommt die Freigabeliste
        d.parent = Some(if real == base { String::new() } else { real.parent().map(|x| x.display().to_string()).unwrap_or_default() });
        d.show = Some(share_show(&share, &real));
        return Ok(d);
    }
    let root = if cfg!(mobile) { "/storage/emulated/0" } else { "/" };
    let p = if path.trim().is_empty() { std::path::PathBuf::from(root) } else { std::path::PathBuf::from(&path) };
    list_dirs(&p, Some(root))
}

fn list_dirs(p: &std::path::Path, root: Option<&str>) -> R<Dirs> {
    let p = p.to_path_buf();
    let mut dirs = vec![];
    let mut files = 0;
    for e in std::fs::read_dir(&p).map_err(err)?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        match e.file_type() {
            Ok(t) if t.is_dir() => dirs.push(name),
            Ok(t) if t.is_file() => files += 1,
            _ => {}
        }
    }
    dirs.sort_by_key(|d| d.to_lowercase());
    let parent = if root.is_some_and(|r| p == std::path::Path::new(r)) { None } else { p.parent().map(|x| x.display().to_string()) };
    Ok(Dirs { path: p.display().to_string(), parent, dirs, files, paths: None, show: None })
}

/// Android: hat Unforget „Zugriff auf alle Dateien“? (PC: immer ja)
#[uf_cmd::command]
pub async fn files_access(app: AppHandle) -> R<bool> {
    #[cfg(target_os = "android")]
    {
        #[derive(serde::Deserialize)]
        struct G {
            granted: bool,
        }
        // gerade erlaubt: neu einlesen (die Ordner zeigen jetzt auch PDF- und Office-Dateien)
        static BEFORE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(2);
        let h = crate::MEDIA.get().ok_or("Plugin fehlt")?;
        let ok = h.run_mobile_plugin::<G>("allFiles", ()).map(|g| g.granted).map_err(err)?;
        if BEFORE.swap(ok as u8, Ordering::Relaxed) == 0 && ok {
            restart_index(&app);
        }
        return Ok(ok);
    }
    #[allow(unreachable_code)]
    {
        let _ = app;
        Ok(true)
    }
}

/// M16 (1.0) Android: darf Unforget die Fotos lesen? (PC: immer ja). Gerade erteilt (Abfrage beim Start oder Knopf
/// „Zugriff erlauben“, auch von Hand in den App-Einstellungen): sofort neu einlesen – das erste Einlesen ohne Zugriff
/// hat nichts gesehen.
#[uf_cmd::command]
pub async fn media_access(app: AppHandle) -> R<bool> {
    #[cfg(target_os = "android")]
    {
        #[derive(serde::Deserialize)]
        struct G {
            granted: bool,
            #[serde(default)]
            fresh: bool,
        }
        static BEFORE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(2);
        let h = crate::MEDIA.get().ok_or("Plugin fehlt")?;
        let g = h.run_mobile_plugin::<G>("mediaAccess", ()).map_err(err)?;
        if g.granted && (g.fresh || BEFORE.swap(1, Ordering::Relaxed) == 0) {
            uf_core::uflog!("einlesen", "Zugriff auf Fotos erteilt – neu einlesen");
            restart_index(&app);
        }
        BEFORE.store(g.granted as u8, Ordering::Relaxed);
        return Ok(g.granted);
    }
    #[allow(unreachable_code)]
    {
        let _ = app;
        Ok(true)
    }
}

/// M16 Android: Abfrage „Fotos erlauben“ zeigen bzw. App-Einstellungen, wenn Android nicht mehr fragt
#[uf_cmd::command]
pub async fn media_access_request() -> R<()> {
    #[cfg(target_os = "android")]
    {
        let h = crate::MEDIA.get().ok_or("Plugin fehlt")?;
        return h.run_mobile_plugin::<serde_json::Value>("mediaRequest", ()).map(|_| ()).map_err(err);
    }
    #[allow(unreachable_code)]
    Ok(())
}

/// Android: Einstellungsseite „Zugriff auf alle Dateien“ oeffnen
#[uf_cmd::command]
pub async fn files_access_request() -> R<()> {
    #[cfg(target_os = "android")]
    {
        let h = crate::MEDIA.get().ok_or("Plugin fehlt")?;
        return h.run_mobile_plugin::<serde_json::Value>("allFilesRequest", ()).map(|_| ()).map_err(err);
    }
    #[allow(unreachable_code)]
    Ok(())
}

/// Android: Zurück-Taste ganz oben – App in den Hintergrund (MediaPlugin.leave)
#[uf_cmd::command]
pub async fn app_leave() -> R<()> {
    #[cfg(target_os = "android")]
    {
        let h = crate::MEDIA.get().ok_or("Plugin fehlt")?;
        return h.run_mobile_plugin::<serde_json::Value>("leave", ()).map(|_| ()).map_err(err);
    }
    #[allow(unreachable_code)]
    Ok(())
}

// Teilen an andere Apps (share_files) braucht das Fenster: in der Tauri-Huelle (src-tauri/src/lib.rs)

// ---------- Bearbeiten (uf-core/edit.rs) ----------
/// danach: Vorschau, Gesichter und Inhaltssuche fuer die geaenderten Fotos neu rechnen
pub(crate) async fn edit_job<T: Send + 'static>(app: &AppHandle, f: impl FnOnce(&db::Db, &uf_core::thumbs::Cache) -> anyhow::Result<T> + Send + 'static) -> R<T> {
    let r = trash_job(app, f).await?;
    start_index(app);
    Ok(r)
}

#[uf_cmd::command]
pub async fn edit_rotate(app: AppHandle, id: i64, cw: bool) -> R<()> {
    uf_core::uflog!("bearbeiten", "Foto {id}: drehen {}", if cw { "rechts" } else { "links" });
    edit_job(&app, move |db, cache| uf_core::edit::rotate(&mut db.conn()?, cache, id, cw)).await
}

/// rect: Ausschnitt (x, y, w, h; 0..1 im angezeigten Bild); replace: Original ersetzen (Sicherung im Papierkorb)
#[uf_cmd::command]
pub async fn edit_crop(app: AppHandle, id: i64, rect: [f64; 4], replace: bool) -> R<String> {
    edit_job(&app, move |db, cache| uf_core::edit::crop(&mut db.conn()?, cache, id, rect, replace, 94).map(|p| p.display().to_string())).await
}

/// Bearbeiten-Bildschirm: drehen, spiegeln, geraderichten, Ausschnitt in einem Schritt (uf_core::edit::Edit);
/// replace: Original ersetzen (Sicherung im Papierkorb), sonst neue Datei „<Name>_<suffix>“. motion_ok: bewegtes
/// Foto trotzdem ersetzen (die Bewegung geht verloren; die Oberflaeche hat gefragt). Antwort: Pfad
#[uf_cmd::command]
pub async fn edit_apply(app: AppHandle, id: i64, edit: uf_core::edit::Edit, replace: bool, suffix: String, motion_ok: Option<bool>) -> R<String> {
    uf_core::uflog!("bearbeiten", "Foto {id}: {:?}, {}", edit, if replace { "Original ersetzen" } else { "neue Datei" });
    let lose = motion_ok.unwrap_or(false);
    let r = edit_job(&app, move |db, cache| uf_core::edit::apply_edit_m(&mut db.conn()?, cache, id, edit, replace, &suffix, 94, lose).map(|p| p.display().to_string())).await;
    if let Err(e) = &r {
        uf_core::uflog!("bearbeiten", "Foto {id}: Fehler {e}");
    }
    r
}

/// Bewegtes Foto: „Als Video speichern …“ – das Video als eigene Datei in den Ordner (MP4; Live Photo: das MOV).
/// Original unveraendert. Antwort: Pfad
#[uf_cmd::command]
pub async fn motion_save(state: State<'_, AppState>, id: i64, dir: String) -> R<String> {
    let (db, cache, data) = (state.db.clone(), state.cache.clone(), state.data.clone());
    crate::async_runtime::spawn_blocking(move || -> anyhow::Result<String> {
        let dir = std::path::PathBuf::from(dir);
        anyhow::ensure!(dir.is_dir(), "Ordner nicht erreichbar");
        let fetch = || crate::space::fetch(&db, &data.join("cache"), id);
        let p = uf_core::motion::save_video(&db, &cache, id, &dir, &fetch)?;
        Ok(p.display().to_string())
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// Datum von Hand (nur in Unforget): ms = neues Datum (alle gleich), shift = alle um so viele ms verschieben,
/// beides leer = Korrektur entfernen
#[uf_cmd::command]
pub async fn date_fix(app: AppHandle, ids: Vec<i64>, ms: Option<i64>, shift: Option<i64>) -> R<()> {
    trash_job(&app, move |db, _| {
        let mut c = db.conn()?;
        match shift {
            Some(d) => uf_core::edit::shift_date(&mut c, &ids, d),
            None => uf_core::edit::set_date(&mut c, &ids, ms),
        }
    })
    .await
}

#[uf_cmd::command]
pub async fn trash_delete(app: AppHandle, ids: Vec<i64>) -> R<uf_core::trash::Outcome> {
    trash_job(&app, move |db, _| uf_core::trash::delete(&mut db.conn()?, &ids)).await
}

/// 0.4.5 Doppelte Dateien: Gruppen gleichen Inhalts mit Vorschlag, welche Datei bleibt (am Server nach den Rechten
/// des Kontos)
#[uf_cmd::command]
pub async fn dups_list(state: State<'_, AppState>) -> R<uf_core::dups::List> {
    let (db, scope) = (state.db.clone(), uf_core::nas::current());
    crate::async_runtime::spawn_blocking(move || uf_core::dups::list(&db.conn()?, scope.as_deref())).await.map_err(err)?.map_err(err)
}

/// Kopien (Datei-Nummern; loose = Pfade in „_Duplikate“) in den Papierkorb – nur echte Kopien, die letzte Datei
/// eines Fotos bleibt
#[uf_cmd::command]
pub async fn dups_trash(app: AppHandle, files: Vec<i64>, loose: Option<Vec<String>>) -> R<uf_core::dups::Outcome> {
    let scope = uf_core::nas::current();
    let loose = loose.unwrap_or_default();
    trash_job(&app, move |db, _| {
        let mut c = db.conn()?;
        let en = uf_core::db::lang_en(&c);
        uf_core::dups::trash(&mut c, &files, &loose, scope.as_deref(), en)
    })
    .await
}

/// Server mit Konten (0.4): Eintraege im Fotos-Papierkorb, die das Konto anfassen darf (Schreibrecht am alten Ort).
/// None = keine Einschraenkung (PC, Handy, Verwalter ohne Freigaben).
fn trash_allowed(state: &AppState) -> R<Option<Vec<uf_core::trash::Item>>> {
    let Some(s) = uf_core::nas::current() else { return Ok(None) };
    let all = uf_core::trash::list(&state.db.conn().map_err(err)?).map_err(err)?;
    Ok(Some(all.into_iter().filter(|e| s.writes(&e.path)).collect()))
}

/// ids/batch auf die erlaubten Eintraege beschraenken (dann immer als ausdrueckliche Liste)
fn trash_pick(state: &AppState, ids: Option<Vec<i64>>, batch: Option<i64>) -> R<(Option<Vec<i64>>, Option<i64>)> {
    let Some(ok) = trash_allowed(state)? else { return Ok((ids, batch)) };
    let pick: Vec<i64> = ok
        .iter()
        .filter(|e| ids.as_ref().map(|v| v.contains(&e.id)).unwrap_or(true) && batch.map(|b| e.batch == b).unwrap_or(true))
        .map(|e| e.id)
        .collect();
    Ok((Some(pick), None))
}

#[uf_cmd::command]
pub async fn trash_restore(app: AppHandle, state: State<'_, AppState>, ids: Option<Vec<i64>>, batch: Option<i64>) -> R<uf_core::trash::Outcome> {
    let (ids, batch) = trash_pick(&state, ids, batch)?;
    trash_job(&app, move |db, cache| uf_core::trash::restore(&mut db.conn()?, cache, ids.as_deref(), batch)).await
}

#[uf_cmd::command]
pub async fn trash_purge(app: AppHandle, state: State<'_, AppState>, ids: Option<Vec<i64>>) -> R<uf_core::trash::Outcome> {
    let (ids, _) = trash_pick(&state, ids, None)?;
    trash_job(&app, move |db, _| uf_core::trash::purge(&mut db.conn()?, ids.as_deref())).await
}

#[uf_cmd::command]
pub async fn trash_list(state: State<'_, AppState>) -> R<Vec<uf_core::trash::Item>> {
    if let Some(v) = trash_allowed(&state)? {
        return Ok(v);
    }
    uf_core::trash::list(&state.db.conn().map_err(err)?).map_err(err)
}

#[uf_cmd::command]
pub async fn fav_list(state: State<'_, AppState>) -> R<Vec<i64>> {
    db::fav_list(&state.db.conn().map_err(err)?).map_err(err)
}

#[uf_cmd::command]
pub async fn fav_set(state: State<'_, AppState>, ids: Vec<i64>, on: bool) -> R<()> {
    db::fav_set(&mut state.db.conn().map_err(err)?, &ids, on).map_err(err)
}

#[derive(serde::Serialize)]
pub struct CopyResult {
    copied: usize,
    /// lag schon (gleicher Inhalt) im Zielordner
    same: usize,
    /// Dateinamen bzw. Fehler, die nicht kopiert werden konnten
    failed: Vec<String>,
    /// Pfad der letzten Datei (fuer „Im Ordner zeigen“)
    last: Option<String>,
}

/// Fotos als Kopien in einen Ordner (Originale bleiben, wie sie sind). Gibt es den Namen schon,
/// wird _2, _3 … angehaengt; liegt dieselbe Datei schon dort, wird nichts kopiert.
/// Fortschritt als "copy-progress" (fertig, gesamt).
#[uf_cmd::command]
pub async fn copy_to(app: AppHandle, state: State<'_, AppState>, ids: Vec<i64>, dir: String) -> R<CopyResult> {
    let c = state.db.conn().map_err(err)?;
    let mut res = CopyResult { copied: 0, same: 0, failed: Vec::new(), last: None };
    let srcs: Vec<std::path::PathBuf> = ids
        .iter()
        .filter_map(|&id| library::asset_path(&c, id).map_err(|e| res.failed.push(format!("#{id}: {e}"))).ok())
        .collect();
    drop(c);
    crate::async_runtime::spawn_blocking(move || -> anyhow::Result<CopyResult> {
        let dir = std::path::PathBuf::from(dir);
        anyhow::ensure!(dir.is_dir(), "Ordner nicht erreichbar");
        let total = srcs.len();
        for (i, src) in srcs.iter().enumerate() {
            let name = src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Foto".into());
            let r = uf_core::fsops::free_name(src, &dir, &name, &|_| false).and_then(|(dst, same)| {
                if !same {
                    uf_core::fsops::copy_verified(src, &dst)?;
                }
                Ok((dst, same))
            });
            match r {
                Ok((dst, same)) => {
                    if same { res.same += 1 } else { res.copied += 1 }
                    res.last = Some(dst.display().to_string());
                }
                Err(e) => res.failed.push(format!("{name}: {e}")),
            }
            if total > 1 {
                let _ = app.emit("copy-progress", (i + 1, total));
            }
        }
        Ok(res)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// Dateien in die Zwischenablage (wie Strg+C im Explorer): danach mit Strg+V in einen Ordner,
/// eine Mail oder einen Messenger einfuegen
#[uf_cmd::command]
pub async fn copy_clipboard(state: State<'_, AppState>, ids: Vec<i64>) -> R<()> {
    let c = state.db.conn().map_err(err)?;
    let paths: Vec<String> = ids.iter().filter_map(|&id| library::asset_path(&c, id).ok()).map(|p| p.display().to_string()).collect();
    drop(c);
    if paths.is_empty() {
        return Err("Datei nicht gefunden".into());
    }
    crate::async_runtime::spawn_blocking(move || crate::platform::clipboard_files(&paths)).await.map_err(err)?
}
