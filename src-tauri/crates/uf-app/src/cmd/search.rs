// Suche, Ordner, Zonen, Orte
#![allow(unused_imports)]
use crate::*;

// ---------- Suche, Ordner, Zonen ----------
#[uf_cmd::command]
pub async fn search(app: AppHandle, state: State<'_, AppState>, q: uf_core::search::Query, scope: Option<Vec<String>>, quick: Option<bool>) -> R<library::Timeline> {
    let (tl, pending) = search_all(&app, &state, &q, quick.unwrap_or(false))?;
    let c = state.db.conn().map_err(err)?;
    let mut tl = library::for_view(&c, tl, scope.as_deref().unwrap_or_default()).map_err(err)?;
    tl.pending = pending;
    Ok(tl)
}

/// Suchfeld angetippt: Inhaltssuche schon laden, solange getippt wird
#[uf_cmd::command]
pub async fn search_warm(app: AppHandle) -> R<()> {
    clip_warm(&app);
    Ok(())
}

/// Treffer und ob die Bildinhalte noch fehlen (nur bei quick)
fn search_all(app: &AppHandle, state: &State<'_, AppState>, q: &uf_core::search::Query, quick: bool) -> R<(library::Timeline, bool)> {
    let (app, state, q) = (app.clone(), state, q.clone());
    let c = state.db.conn().map_err(err)?;
    let persons = state.people.lock().by_item(&state.db).unwrap_or_default();
    let ix = if q.album.is_some() || q.album_kind.is_some() || !q.text.trim().is_empty() {
        let (st, _) = albums_state(&state)?;
        st.index(&c).map_err(err)?
    } else {
        Default::default()
    };
    // Bildinhalt nicht durchsuchen, wenn der Text genau ein Personenname ist (sonst kaemen zufaellige Treffer dazu)
    let t = q.text.trim().to_lowercase();
    let is_person = !t.is_empty() && persons.values().flatten().any(|n| n.to_lowercase() == t);
    let (content, pending) = match if is_person { ClipHits::Off } else { clip_hits(&app, &state, &q.text, quick)? } {
        ClipHits::Off => (None, false),
        ClipHits::Hits(m) => (Some(m), false),
        ClipHits::Pending => (None, true),
    };
    Ok((uf_core::search::search(&c, &q, &persons, &ix, content.as_ref()).map_err(err)?, pending))
}

#[derive(serde::Serialize)]
pub struct ClipStatus {
    /// Modell vorhanden
    available: bool,
    name: Option<String>,
    /// Fotos mit Bildmerkmalen / Fotos mit Vorschaubild
    done: i64,
    total: i64,
}

#[uf_cmd::command]
pub async fn clip_status(app: AppHandle, state: State<'_, AppState>) -> R<ClipStatus> {
    let model = clip_model(&app, &state);
    let spec = model.as_ref().and_then(|m| uf_core::clip::Spec::load(m).ok());
    let c = state.db.conn().map_err(err)?;
    let total: i64 = c
        .query_row("SELECT COUNT(*) FROM asset a WHERE a.thumb=1 AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id)", [], |r| r.get(0))
        .map_err(err)?;
    let done = match &spec {
        Some(s) => uf_core::clip::Index::stamp(&c, &s.id).map_err(err)?.0,
        None => 0,
    };
    // der Index zählt gelöschte/ersetzte Fotos mit, bis aufgeräumt ist – nie „109 von 107“ zeigen (M14)
    let done = done.min(total);
    Ok(ClipStatus { available: spec.is_some(), name: spec.map(|s| s.name), done, total })
}

#[uf_cmd::command]
pub async fn people_names(state: State<'_, AppState>) -> R<Vec<(String, usize)>> {
    // 0.4 Konten: nur Personen auf Fotos, die dieses Konto sieht (Anzahl ebenso)
    if uf_core::nas::current().is_some() {
        let v = crate::cmd::people::people_view(state).await?;
        let mut out: Vec<(String, usize)> = v.groups.into_iter().filter_map(|g| g.name.map(|n| (n, g.photos))).collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        return Ok(out);
    }
    state.people.lock().names(&state.db).map_err(err)
}

#[uf_cmd::command]
pub async fn search_facets(state: State<'_, AppState>) -> R<uf_core::search::Facets> {
    uf_core::search::facets(&state.db.conn().map_err(err)?).map_err(err)
}

#[uf_cmd::command]
pub async fn folders(state: State<'_, AppState>) -> R<Vec<uf_core::search::Folder>> {
    let mut v = uf_core::search::folders(&state.db.conn().map_err(err)?).map_err(err)?;
    // 0.4 Server mit Konten: nur Ordner, die das Konto in Fotos sieht (Ordnerleiste in „Fotos“) – auch der Verwalter
    // sieht private Freigaben anderer nicht (E1)
    if let Some(s) = uf_core::nas::current() {
        v.retain(|f| s.sees(&format!("{}/{}", f.root_path.trim_end_matches(['/', '\\']), f.dir), true));
    }
    Ok(v)
}

#[uf_cmd::command]
pub async fn folder_photos(state: State<'_, AppState>, root: i64, dir: String, recursive: bool) -> R<library::Timeline> {
    let c = state.db.conn().map_err(err)?;
    library::scoped(&c, uf_core::search::folder_photos(&c, root, &dir, recursive).map_err(err)?).map_err(err)
}

#[derive(serde::Serialize)]
pub struct MapZones {
    zones: Vec<uf_core::analyze::Zone>,
    homes: Vec<uf_core::analyze::Home>,
    auto_daily: Vec<uf_core::analyze::Home>,
}

/// Zonen und automatisch erkannte Orte (Wohnort, Alltagsorte) fuer die Karte
#[uf_cmd::command]
pub async fn map_zones(state: State<'_, AppState>) -> R<MapZones> {
    let (st, _) = albums_state(&state)?;
    let zones = uf_core::albums::load_zones(&state.db.conn().map_err(err)?).map_err(err)?;
    Ok(MapZones { zones, homes: st.analysis.homes.clone(), auto_daily: st.analysis.auto_daily.clone() })
}

#[uf_cmd::command]
pub async fn zone_set(state: State<'_, AppState>, zone: uf_core::analyze::Zone) -> R<()> {
    uf_core::albums::zone_set(&state.db.conn().map_err(err)?, &zone).map_err(err)
}

#[uf_cmd::command]
pub async fn zone_delete(state: State<'_, AppState>, id: String) -> R<()> {
    uf_core::albums::zone_delete(&state.db.conn().map_err(err)?, &id).map_err(err)
}

/// Orte ohne Namen (fuer Online-Ortsnamen, nur wenn eingeschaltet)
#[uf_cmd::command]
pub async fn geo_missing(state: State<'_, AppState>) -> R<Vec<(f64, f64)>> {
    let (st, _) = albums_state(&state)?;
    uf_core::albums::geo_missing(&state.db.conn().map_err(err)?, &st).map_err(err)
}

#[uf_cmd::command]
pub async fn geo_set(state: State<'_, AppState>, lat: f64, lon: f64, value: Value) -> R<()> {
    uf_core::albums::geo_set(&state.db.conn().map_err(err)?, lat, lon, &value).map_err(err)
}

/// Ortsname fuer einen Punkt (Bildansicht → Info): wie bei den Alben aus dem gespeicherten Ortsnamen-Cache
/// (genau oder naechster bekannter Ort in der Naehe); None = kein Name bekannt
#[uf_cmd::command]
pub async fn geo_place(state: State<'_, AppState>, lat: f64, lon: f64) -> R<Option<String>> {
    let g = uf_core::albums::geo_names(&state.db.conn().map_err(err)?).map_err(err)?;
    Ok(g.get(lat, lon))
}

#[uf_cmd::command]
pub async fn geo_clear(state: State<'_, AppState>) -> R<usize> {
    uf_core::albums::geo_clear(&state.db.conn().map_err(err)?).map_err(err)
}

#[uf_cmd::command]
pub async fn asset_albums(state: State<'_, AppState>, id: i64) -> R<Vec<String>> {
    uf_core::albums::albums_of(&state.db.conn().map_err(err)?, id).map_err(err)
}

#[uf_cmd::command]
pub async fn asset_faces(state: State<'_, AppState>, id: i64) -> R<Vec<people::AFace>> {
    state.people.lock().faces_of(&state.db, id).map_err(err)
}
