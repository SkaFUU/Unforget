// Personen (uf-core/people.rs)
#![allow(unused_imports)]
use crate::*;

// ---------- Personen ----------
// async: laufen nicht im Hauptthread, Gruppieren dauert bei vielen Gesichtern einen Moment
#[uf_cmd::command]
pub async fn people_view(state: State<'_, AppState>) -> R<people::View> {
    let mut v = state.people.lock().view(&state.db).map_err(err)?;
    // eine Personenliste fuer alle Bibliotheken (Namen und Training gelten ueberall), gezeigt nur mit Gesichtern
    // aus den gewaehlten Bibliotheken
    if let Some(keep) = uf_core::libraries::view_ids(&state.db.conn().map_err(err)?).map_err(err)? {
        for g in &mut v.groups {
            g.faces.retain(|f| keep.contains(&f.a));
            g.photos = g.faces.iter().map(|f| f.a).collect::<std::collections::HashSet<_>>().len();
        }
        v.groups.retain(|g| !g.faces.is_empty());
        v.unassigned.retain(|f| keep.contains(&f.a));
        for g in &mut v.ignored_groups {
            g.retain(|f| keep.contains(&f.a));
        }
        v.ignored_groups.retain(|g| !g.is_empty());
        // 0.4 Konten: Zahlen und Namen nur aus dem, was dieses Konto sieht (sonst verrieten sie fremde Fotos)
        if uf_core::nas::current().is_some() {
            let ign: usize = v.ignored_groups.iter().map(|g| g.len()).sum();
            v.face_count = v.groups.iter().map(|g| g.faces.len()).sum::<usize>() + v.unassigned.len() + ign;
            v.ignored = ign;
            let seen: std::collections::HashSet<&str> = v.groups.iter().filter_map(|g| g.name.as_deref()).collect();
            v.lib.retain(|n| seen.contains(n.as_str()));
        }
    }
    Ok(v)
}

/// Namen direkt setzen (name: "Name" | "#none" | "#ignore" | "!Name" | null)
#[uf_cmd::command]
pub async fn people_set(state: State<'_, AppState>, ids: Vec<i64>, name: Option<String>) -> R<usize> {
    let l = people::parse(name.as_deref());
    let ch: Vec<_> = ids.into_iter().map(|id| (id, l.clone())).collect();
    let n = state.people.lock().set(&state.db, &ch, true).map_err(err)?;
    Ok(n)
}

/// Gesichter einer Person geben, mit den Regeln „Person schon auf dem Foto“ (skip = sicher nicht diese Person)
#[uf_cmd::command]
pub async fn people_assign(state: State<'_, AppState>, ids: Vec<i64>, name: Option<String>, skip: Vec<i64>) -> R<usize> {
    let n = state.people.lock().assign(&state.db, &ids, name.as_deref(), &skip).map_err(err)?;
    Ok(n)
}

#[uf_cmd::command]
pub async fn people_undo(state: State<'_, AppState>) -> R<usize> {
    let n = state.people.lock().undo(&state.db).map_err(err)?;
    Ok(n)
}

#[uf_cmd::command]
pub async fn people_rename(state: State<'_, AppState>, old: String, new: String) -> R<()> {
    state.people.lock().rename(&state.db, &old, &new).map_err(err)
}

#[uf_cmd::command]
pub async fn people_done(state: State<'_, AppState>, name: String, done: bool) -> R<()> {
    state.people.lock().set_done(&state.db, &name, done).map_err(err)
}

/// Geburtstag (freiwillig, „JJJJ-MM-TT“, leer = keiner)
#[uf_cmd::command]
pub async fn people_birth(state: State<'_, AppState>, name: String, birth: Option<String>) -> R<()> {
    state.people.lock().set_birth(&state.db, &name, birth.as_deref()).map_err(err)
}

#[uf_cmd::command]
pub async fn people_reset(state: State<'_, AppState>) -> R<usize> {
    let n = state.people.lock().reset(&state.db).map_err(err)?;
    Ok(n)
}

/// Auffaelligkeiten; fresh: ganz neu gruppieren anstoßen („Erneut pruefen“) – 1.2.10: wartet nicht auf den Lauf
/// (am Server Minuten), gibt leer zurück; die Oberfläche fragt nach „people-changed“ ohne fresh nach
#[uf_cmd::command]
pub async fn people_anomalies(state: State<'_, AppState>, fresh: bool) -> R<Vec<people::VAnomaly>> {
    if fresh {
        let mut p = state.people.lock();
        p.want_fresh = true;
        p.dirty = true;
        // beim Loslassen stößt die Sperre den Lauf im Hintergrund an
        return Ok(vec![]);
    }
    state.people.lock().anomalies(&state.db).map_err(err)
}

/// 1.2.10: Personen werden im Hintergrund sortiert (Hinweis beim Laden der Oberfläche; danach Ereignis „people-busy“)
#[uf_cmd::command]
pub async fn people_busy(state: State<'_, AppState>) -> R<bool> {
    Ok(state.people.busy())
}

#[uf_cmd::command]
pub async fn people_learn(state: State<'_, AppState>) -> R<Vec<(String, usize)>> {
    let out = state.people.lock().learn(&state.db).map_err(err)?;
    Ok(out)
}

#[uf_cmd::command]
pub async fn people_forget(state: State<'_, AppState>) -> R<()> {
    state.people.lock().forget(&state.db).map_err(err)
}

#[uf_cmd::command]
pub async fn people_clash(state: State<'_, AppState>, ids: Vec<i64>, name: String) -> R<Vec<i64>> {
    state.people.lock().clash(&state.db, &ids, &name).map_err(err)
}

#[uf_cmd::command]
pub async fn quiz_next(state: State<'_, AppState>, skipped: Vec<i64>) -> R<Option<people::Question>> {
    let s = skipped.into_iter().collect();
    state.people.lock().quiz_next(&state.db, &s).map_err(err)
}

#[uf_cmd::command]
pub async fn face_candidates(state: State<'_, AppState>, id: i64, exclude: Option<String>) -> R<Vec<String>> {
    state.people.lock().candidates(&state.db, id, exclude.as_deref()).map_err(err)
}

#[uf_cmd::command]
pub async fn face_name(state: State<'_, AppState>, id: i64) -> R<Option<String>> {
    state.people.lock().label_name(&state.db, id).map_err(err)
}

/// Fotos einer Gruppe (Person) im Format der Zeitleiste
#[uf_cmd::command]
pub async fn group_photos(state: State<'_, AppState>, gid: String) -> R<library::Timeline> {
    let ids = state.people.lock().group_assets(&state.db, &gid).map_err(err)?;
    let c = state.db.conn().map_err(err)?;
    library::scoped(&c, library::timeline_of(&c, &ids).map_err(err)?).map_err(err)
}

/// Fotos per Id im Format der Zeitleiste
#[uf_cmd::command]
pub async fn photos_of(state: State<'_, AppState>, ids: Vec<i64>) -> R<library::Timeline> {
    let c = state.db.conn().map_err(err)?;
    library::for_view(&c, library::timeline_of(&c, &ids).map_err(err)?, &[]).map_err(err)
}
