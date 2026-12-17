// Alben (uf-core/albums.rs)
#![allow(unused_imports)]
use crate::*;

// ---------- Alben ----------
/// Ereignisse neu erkennen (schnell, ein paar Millisekunden) – mit den Personen je Foto fuer Kategorien „mit …“
pub(crate) fn albums_state(state: &AppState) -> R<(std::sync::Arc<uf_core::albums::State>, f64)> {
    let t0 = Instant::now();
    let persons = state.people.lock().by_item(&state.db).unwrap_or_default();
    let c = state.db.conn().map_err(err)?;
    // M23: nur neu erkennen, wenn sich Fotos, Album-Aenderungen, Zonen, Ortsnamen, Einstellungen oder Personen geaendert haben
    let st = uf_core::albums::analyze_cached(&c, &persons, &state.albums).map_err(err)?;
    Ok((st, t0.elapsed().as_secs_f64() * 1000.0))
}

#[uf_cmd::command]
pub async fn albums_list(state: State<'_, AppState>) -> R<uf_core::albums::Albums> {
    let (st, ms) = albums_state(&state)?;
    let c = state.db.conn().map_err(err)?;
    let mut l = st.list(&c, ms).map_err(err)?;
    // Server mit Konten (0.4): Alben nur mit den Fotos, die das Konto sieht (Anzahl, Titelbild); leere fallen weg.
    // Geraete-Alben (fremde Handys) gibt es dort nicht.
    if let Some(scope) = uf_core::nas::current() {
        let vis = scope.visible_ids(&c).map_err(err)?;
        let mut keep = vec![];
        for mut a in std::mem::take(&mut l.albums) {
            let (ids, _) = st.photos(&c, &a.id).map_err(err)?;
            // 1.2.6 A4: ein eigenes Album ganz ohne Fotos (eben angelegt) bleibt – sonst ließe es sich nie öffnen
            let fresh = a.kind == "manual" && ids.is_empty();
            let mine: Vec<i64> = ids.into_iter().filter(|i| vis.contains(i)).collect();
            if mine.is_empty() && !fresh {
                continue;
            }
            if !a.cover.is_some_and(|c| vis.contains(&c)) {
                a.cover = mine.first().copied();
            }
            a.count = mine.len();
            keep.push(a);
        }
        l.albums = keep;
        // Wohnorte kommen aus allen Fotos des Servers: nur fuer Verwalter
        if !scope.admin {
            l.homes.clear();
        }
        return Ok(l);
    }
    // je fremdem Geraet ein Album „📱 <Name>“ mit seinen gesicherten Fotos (share.rs)
    for d in uf_core::share::device_albums(&c).map_err(err)? {
        l.albums.push(uf_core::albums::AlbumCard {
            id: format!("d:{}", d.device),
            kind: "device".into(),
            auto_kind: None,
            title: d.name,
            place_src: "device".into(),
            start: d.start,
            end: d.end,
            days: 0,
            count: d.count,
            cover: d.cover,
            reason: None,
            ok: d.shown,
            lat: None,
            lon: None,
            max_km: None,
            excluded: 0,
            from: None,
            shared: 0,
        });
    }
    Ok(l)
}

#[derive(serde::Serialize)]
pub struct AlbumPhotos {
    tl: library::Timeline,
    excluded: library::Timeline,
    /// Geraete-Album: schon „zu meinen Fotos“ uebernommen
    #[serde(skip_serializing_if = "Vec::is_empty")]
    adopted: Vec<i64>,
}

#[uf_cmd::command]
pub async fn album_photos(state: State<'_, AppState>, id: String) -> R<AlbumPhotos> {
    let c = state.db.conn().map_err(err)?;
    if let Some(dev) = id.strip_prefix("d:") {
        let (all, adopted) = uf_core::share::device_photos(&c, dev).map_err(err)?;
        return Ok(AlbumPhotos { tl: library::timeline_of(&c, &all).map_err(err)?, excluded: Default::default(), adopted });
    }
    let (st, _) = albums_state(&state)?;
    let (a, b) = st.photos(&c, &id).map_err(err)?;
    // Inhalt nur aus den gewaehlten Bibliotheken (PC)
    let tl = library::for_view(&c, library::timeline_of(&c, &a).map_err(err)?, &[]).map_err(err)?;
    Ok(AlbumPhotos { tl, excluded: library::timeline_of(&c, &b).map_err(err)?, adopted: vec![] })
}

/// Geraete-Album: Schalter „In meiner Zeitleiste zeigen“
#[uf_cmd::command]
pub async fn device_show(app: AppHandle, state: State<'_, AppState>, device: String, on: bool) -> R<()> {
    uf_core::share::set_show(&state.db.conn().map_err(err)?, &device, on).map_err(err)?;
    state.people.lock().dirty = true;
    let _ = app.emit("library-changed", ());
    start_index(&app); // Gesichter/Inhalt fuer die jetzt sichtbaren Fotos
    Ok(())
}

/// Fremde Fotos „Zu meinen Fotos“ (on) oder wieder nur im Geraete-Album
#[uf_cmd::command]
pub async fn device_adopt(app: AppHandle, state: State<'_, AppState>, ids: Vec<i64>, on: bool) -> R<()> {
    uf_core::share::adopt(&state.db.conn().map_err(err)?, &ids, on).map_err(err)?;
    state.people.lock().dirty = true;
    let _ = app.emit("library-changed", ());
    start_index(&app);
    Ok(())
}

/// Ist das Foto von einem fremden Geraet? null = nein, false = nur im Geraete-Album, true = uebernommen
#[uf_cmd::command]
pub async fn asset_foreign(state: State<'_, AppState>, id: i64) -> R<Option<bool>> {
    uf_core::share::foreign_state(&state.db.conn().map_err(err)?, id).map_err(err)
}

#[uf_cmd::command]
pub async fn album_set(state: State<'_, AppState>, id: String, kind: Option<String>, name: Option<String>, ok: Option<bool>) -> R<()> {
    let (st, _) = albums_state(&state)?;
    uf_core::albums::set(&state.db.conn().map_err(err)?, &st, &id, kind.as_deref(), name.as_deref(), ok).map_err(err)
}

#[uf_cmd::command]
pub async fn album_exclude(state: State<'_, AppState>, id: String, ids: Vec<i64>, back: bool) -> R<()> {
    let (st, _) = albums_state(&state)?;
    uf_core::albums::exclude(&state.db.conn().map_err(err)?, &st, &id, &ids, back).map_err(err)
}

#[uf_cmd::command]
pub async fn album_create(state: State<'_, AppState>, title: String, ids: Vec<i64>) -> R<String> {
    uf_core::albums::create(&state.db.conn().map_err(err)?, &title, &ids).map_err(err)
}

#[uf_cmd::command]
pub async fn album_add(state: State<'_, AppState>, id: String, ids: Vec<i64>) -> R<()> {
    uf_core::albums::add(&state.db.conn().map_err(err)?, &id, &ids).map_err(err)
}

#[uf_cmd::command]
pub async fn album_delete(state: State<'_, AppState>, id: String) -> R<()> {
    uf_core::albums::delete(&state.db.conn().map_err(err)?, &id).map_err(err)
}

/// Mit wem ein eigenes Album geteilt ist: alle gekoppelten Geraete von jemand anderem, je mit an/aus
#[uf_cmd::command]
pub async fn album_shares(state: State<'_, AppState>, id: String) -> R<Value> {
    let c = state.db.conn().map_err(err)?;
    let row: i64 = id.strip_prefix("m:").and_then(|x| x.parse().ok()).ok_or("Nur eigene Alben lassen sich teilen")?;
    let on = uf_core::share::shares_of(&c, row).map_err(err)?;
    let from = uf_core::share::album_origin(&c, row).map_err(err)?;
    let peers: Vec<Value> = uf_core::syncwire::peers(&c)
        .map_err(err)?
        .into_iter()
        .filter(|p| p.owner == "other")
        .map(|p| serde_json::json!({ "device": p.device, "name": p.name, "on": on.contains(&p.device) }))
        .collect();
    Ok(serde_json::json!({ "devices": peers, "from": from.map(|f| f.1) }))
}

#[uf_cmd::command]
pub async fn album_share(app: AppHandle, state: State<'_, AppState>, id: String, device: String, on: bool) -> R<()> {
    let row: i64 = id.strip_prefix("m:").and_then(|x| x.parse().ok()).ok_or("Nur eigene Alben lassen sich teilen")?;
    uf_core::share::share_album(&state.db.conn().map_err(err)?, row, &device, on).map_err(err)?;
    let _ = app.emit("library-changed", ());
    Ok(())
}
