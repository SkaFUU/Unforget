// Dokumente (uf-core/docs.rs)
#![allow(unused_imports)]
use crate::*;

// ---------- Dokumente (uf-core/docs.rs) ----------
/// dtype: nur diese Art ("" = ohne Art)
#[uf_cmd::command]
pub async fn docs_list(state: State<'_, AppState>, text: String, dtype: Option<String>) -> R<Vec<uf_core::docs::Item>> {
    let c = state.db.conn().map_err(err)?;
    let mut v = uf_core::docs::list(&c, &text, dtype.as_deref()).map_err(err)?;
    // nur Dokumente der gewaehlten Bibliotheken (PC)
    if let Some(keep) = uf_core::libraries::view_ids(&c).map_err(err)? {
        v.retain(|d| keep.contains(&d.id));
    }
    Ok(v)
}

/// Angabe von Hand: key = dtype | amount | currency | sender; reset = wieder wie erkannt (value egal), value null = bewusst leer
#[uf_cmd::command]
pub async fn docs_set(state: State<'_, AppState>, id: i64, key: String, value: Value, reset: bool) -> R<()> {
    let c = state.db.conn().map_err(err)?;
    let dev = uf_core::docs::device_id(&c).map_err(err)?;
    uf_core::docs::set_fact(&c, id, &key, if reset { None } else { Some(value) }, &dev).map_err(err)
}

/// Frist von Hand (at None = entfernen) oder reset = wieder die erkannte
#[uf_cmd::command]
pub async fn docs_due_set(state: State<'_, AppState>, id: i64, kind: String, at: Option<i64>, reset: bool) -> R<()> {
    let c = state.db.conn().map_err(err)?;
    let dev = uf_core::docs::device_id(&c).map_err(err)?;
    let cfg = uf_core::dates::DateCfg::from_settings(&db::settings_all(&c).map_err(err)?);
    uf_core::docs::set_due(&c, id, &kind, at, reset, &cfg, &dev).map_err(err)
}

#[uf_cmd::command]
pub async fn docs_due_done(state: State<'_, AppState>, id: i64, kind: String, done: bool) -> R<()> {
    let c = state.db.conn().map_err(err)?;
    let dev = uf_core::docs::device_id(&c).map_err(err)?;
    uf_core::docs::due_done(&c, id, &kind, done, &dev).map_err(err)
}

#[uf_cmd::command]
pub async fn docs_upcoming(state: State<'_, AppState>) -> R<Vec<uf_core::docs::DueItem>> {
    let c = state.db.conn().map_err(err)?;
    let mut v = uf_core::docs::upcoming(&c).map_err(err)?;
    if let Some(keep) = uf_core::libraries::view_ids(&c).map_err(err)? {
        v.retain(|d| keep.contains(&d.id));
    }
    Ok(v)
}

/// Fotos, die wie Dokumente aussehen (braucht die Inhaltssuche): (id, Punkte), beste zuerst. None = Inhaltssuche aus/fehlt.
#[uf_cmd::command]
pub async fn docs_suggest(app: AppHandle, state: State<'_, AppState>) -> R<Option<Vec<(i64, f32)>>> {
    if !clip_enabled(&state) {
        return Ok(None);
    }
    let Some(model) = clip_model(&app, &state) else { return Ok(None) };
    let spec = uf_core::clip::Spec::load(&model).map_err(err)?;
    let c = state.db.conn().map_err(err)?;
    let mut cs = state.clip.lock();
    let stamp = uf_core::clip::Index::stamp(&c, &spec.id).map_err(err)?;
    if stamp.0 == 0 {
        return Ok(Some(Vec::new()));
    }
    if cs.index.model != spec.id || cs.index.stamp != stamp {
        cs.index = uf_core::clip::Index::load(&c, &spec.id).map_err(err)?;
    }
    if cs.text.as_ref().map(|(p, _)| p != &model).unwrap_or(true) {
        cs.text = Some((model.clone(), uf_core::clip::Text::new(&model, 4).map_err(err)?));
        cs.doc_q = None;
    }
    if cs.doc_q.is_none() {
        let t = &mut cs.text.as_mut().unwrap().1;
        let pos = uf_core::docs::SUGGEST_POS.iter().map(|q| t.embed(q)).collect::<anyhow::Result<Vec<_>>>().map_err(err)?;
        let neg = uf_core::docs::SUGGEST_NEG.iter().map(|q| t.embed(q)).collect::<anyhow::Result<Vec<_>>>().map_err(err)?;
        cs.doc_q = Some((pos, neg));
    }
    let (pos, neg) = cs.doc_q.as_ref().unwrap();
    uf_core::docs::suggest(&c, &cs.index, pos, neg, uf_core::docs::SUGGEST_MIN, 500).map(Some).map_err(err)
}

/// Vorschlaege beantworten: accept = in die Dokumente (wird dann gelesen), sonst nicht mehr vorschlagen
#[uf_cmd::command]
pub async fn docs_pick(app: AppHandle, state: State<'_, AppState>, ids: Vec<i64>, accept: bool) -> R<()> {
    uf_core::docs::pick(&mut state.db.conn().map_err(err)?, &ids, accept).map_err(err)?;
    if accept {
        let _ = app.emit("library-changed", ());
        start_index(&app);
    }
    Ok(())
}

/// Aus den Fotos uebernommenes Dokument zurueck zu den Fotos
#[uf_cmd::command]
pub async fn docs_unpick(app: AppHandle, state: State<'_, AppState>, id: i64) -> R<()> {
    uf_core::docs::unpick(&state.db.conn().map_err(err)?, id).map_err(err)?;
    let _ = app.emit("library-changed", ());
    Ok(())
}

#[uf_cmd::command]
pub async fn docs_detail(state: State<'_, AppState>, id: i64) -> R<uf_core::docs::Detail> {
    uf_core::docs::detail(&state.db.conn().map_err(err)?, id).map_err(err)
}

#[uf_cmd::command]
pub async fn docs_counts(state: State<'_, AppState>) -> R<uf_core::docs::Counts> {
    let c = state.db.conn().map_err(err)?;
    let mut n = uf_core::docs::counts(&c).map_err(err)?;
    // Zaehler der gewaehlten Bibliotheken: Anzahl und je Art neu aus der Liste
    if let Some(keep) = uf_core::libraries::view_ids(&c).map_err(err)? {
        let items: Vec<_> = uf_core::docs::list(&c, "", None).map_err(err)?.into_iter().filter(|d| keep.contains(&d.id)).collect();
        let mut types: std::collections::BTreeMap<String, i64> = Default::default();
        for d in &items {
            *types.entry(d.dtype.clone().unwrap_or_default()).or_default() += 1;
        }
        let mut t: Vec<(String, i64)> = types.into_iter().collect();
        t.sort_by(|a, b| b.1.cmp(&a.1));
        n.docs = items.len() as i64;
        n.types = t;
        n.due = uf_core::docs::upcoming(&c).map_err(err)?.iter().filter(|d| keep.contains(&d.id)).count() as i64;
    }
    Ok(n)
}

/// Dokumente exportieren: welche Dokumente (Zeitraum, Arten) und wie groß
#[uf_cmd::command]
pub async fn docs_export_preview(state: State<'_, AppState>, opts: uf_core::docexport::Opts) -> R<uf_core::docexport::Preview> {
    uf_core::docexport::preview(&state.db.conn().map_err(err)?, &opts).map_err(err)
}

/// Dokumente exportieren (im Hintergrund, Fortschritt wie beim Ordnen)
#[uf_cmd::command]
pub async fn docs_export_run(app: AppHandle, opts: uf_core::docexport::Opts) -> R<()> {
    crate::cmd::tools::start_task(&app, move |state, cancel, report| uf_core::docexport::export(&state.db, &opts, cancel, report))
}

// ---------- Nach Ausschnitt finden und ordnen (uf-core/rules.rs) ----------
#[derive(serde::Serialize)]
pub struct Region {
    /// Text im Ausschnitt (leer = keiner erkannt)
    text: String,
    /// Suche nach Logos moeglich (Inhaltssuche an und Modell vorhanden)
    logo: bool,
}

/// Bildmerkmale eines Ausschnitts: (Modell, Merkmale); None = Inhaltssuche aus oder Modell fehlt
fn region_embedding(app: &AppHandle, state: &AppState, img: &uf_core::rules::RgbImage) -> R<Option<(String, Vec<f32>)>> {
    if !clip_enabled(state) {
        return Ok(None);
    }
    let Some(model) = clip_model(app, state) else { return Ok(None) };
    let mut cs = state.clip.lock();
    if cs.vision.as_ref().map(|(p, _)| p != &model).unwrap_or(true) {
        cs.vision = Some((model.clone(), uf_core::clip::Vision::new(&model, 4, uf_core::faces::Device::Cpu).map_err(err)?));
    }
    let v = &mut cs.vision.as_mut().unwrap().1;
    let id = v.spec().id.clone();
    let p = v.prepare(&uf_core::rules::square(img));
    let e = v.embed(&[p]).map_err(err)?.remove(0);
    Ok(Some((id, e)))
}

/// Was steht im Ausschnitt? rect = [x, y, Breite, Hoehe] relativ zur Seite
#[uf_cmd::command]
pub async fn docs_region(app: AppHandle, state: State<'_, AppState>, id: i64, page: usize, rect: [f64; 4]) -> R<Region> {
    let img = uf_core::rules::crop(&uf_core::rules::page_rgb(&state.db, &state.cache, id, page).map_err(err)?, rect).map_err(err)?;
    let logo = clip_enabled(&state) && clip_model(&app, &state).is_some();
    let Some(model) = uf_core::ocr::find_model(&[state.data.join("models"), models_dir(&app)]) else { return Ok(Region { text: String::new(), logo }) };
    let mut slot = state.ocr.lock();
    if slot.is_none() {
        *slot = Some(uf_core::ocr::Ocr::new(&model, uf_core::faces::Device::Cpu, 4).map_err(err)?);
    }
    let text = uf_core::rules::read_text(slot.as_mut().unwrap(), &img).map_err(err)?;
    Ok(Region { text, logo })
}

/// Textebene einer Seite (Text im Bild markieren und kopieren): PDF mit Text -> PDFium; Foto, das als gerade gezogenes
/// Dokument gezeigt wird -> Texterkennung dieses Bilds (einmal, im Cache); sonst die gespeicherte Texterkennung
/// Liegt die Seite gedreht in der Anzeige (display_rot), wird die Ebene mitgedreht – sie passt immer zu Api.page.
#[uf_cmd::command]
pub async fn docs_layer(app: AppHandle, state: State<'_, AppState>, id: i64, page: usize) -> R<Value> {
    let v = layer_raw(&app, &state, id, page).await?;
    let deg = uf_core::docs::display_rot(&state.db.conn().map_err(err)?, id, page).map_err(err)?;
    if deg == 0 {
        return Ok(v);
    }
    let lines: Vec<uf_core::docs::LayerLine> = v.get("lines").and_then(|l| l.as_array()).map(|a| a.iter().filter_map(layer_line).collect()).unwrap_or_default();
    if lines.is_empty() {
        return Ok(v);
    }
    let aspect = uf_core::docs::page_aspect(&state.db, &state.cache, id, page).map_err(err)?;
    Ok(serde_json::json!({ "src": v.get("src").cloned().unwrap_or(Value::Null), "lines": uf_core::docs::rotate_layer(lines, deg, aspect) }))
}

fn layer_line(x: &Value) -> Option<uf_core::docs::LayerLine> {
    let f = |k: &str| x.get(k).and_then(Value::as_f64).map(|v| v as f32);
    Some(uf_core::docs::LayerLine { text: x.get("text")?.as_str()?.to_string(), cx: f("cx")?, cy: f("cy")?, lw: f("lw")?, lh: f("lh")?, angle: f("angle").unwrap_or(0.0) })
}

/// 1.1 A5: Word/Excel-Dokument der Bibliothek ansehen – Word als HTML, Tabelle je Blatt (sheet, sonst das erste).
/// Sichtbarkeit am Server: guard A::See("id")
#[uf_cmd::command]
pub async fn docs_office(state: State<'_, AppState>, id: i64, sheet: Option<usize>) -> R<Value> {
    let db = state.db.clone();
    crate::async_runtime::spawn_blocking(move || -> anyhow::Result<Value> {
        let p = uf_core::library::asset_path(&db.conn()?, id)?;
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if uf_core::officeview::SHEET.contains(&ext.as_str()) {
            Ok(serde_json::json!({ "sheet": uf_core::officeview::sheet(&p, sheet.unwrap_or(0))? }))
        } else if uf_core::officeview::WORD.contains(&ext.as_str()) {
            Ok(serde_json::json!({ "doc": uf_core::officeview::word(&p, &ext)? }))
        } else {
            anyhow::bail!("Dieses Format kann Unforget nicht anzeigen.")
        }
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// Anzeige drehen (nur in Unforget, die Datei bleibt): deg = neue Lage der Seite; None = wieder automatisch
#[uf_cmd::command]
pub async fn docs_rotate(state: State<'_, AppState>, id: i64, page: usize, deg: Option<u32>) -> R<()> {
    let c = state.db.conn().map_err(err)?;
    let dev = uf_core::docs::device_id(&c).map_err(err)?;
    uf_core::docs::set_rot(&c, id, page, deg, &dev).map_err(err)
}

/// Auf ausdrücklichen Wunsch: die angezeigte Drehung eines Dokument-Fotos in die Datei schreiben (verlustfrei wie
/// „Drehen“ in der Bildansicht, Sicherung im Papierkorb). Danach zeigt die Datei selbst richtig herum.
#[uf_cmd::command]
pub async fn docs_rotate_save(app: AppHandle, state: State<'_, AppState>, id: i64) -> R<()> {
    let deg = uf_core::docs::display_rot(&state.db.conn().map_err(err)?, id, 0).map_err(err)?;
    if deg == 0 {
        return Ok(());
    }
    uf_core::uflog!("bearbeiten", "Dokument {id}: Drehung {deg}° in die Datei");
    // 90 = einmal rechts, 180 = zweimal, 270 = einmal links
    let steps: Vec<bool> = match deg { 90 => vec![true], 180 => vec![true, true], _ => vec![false] };
    for cw in steps {
        crate::cmd::files::edit_rotate(app.clone(), id, cw).await?;
    }
    // die Datei steht jetzt richtig: keine Drehung mehr in der Anzeige (die Texterkennung liest neu)
    let c = state.db.conn().map_err(err)?;
    let dev = uf_core::docs::device_id(&c).map_err(err)?;
    uf_core::docs::set_rot(&c, id, 0, None, &dev).map_err(err)
}

async fn layer_raw(app: &AppHandle, state: &AppState, id: i64, page: usize) -> R<Value> {
    let c = state.db.conn().map_err(err)?;
    let (hash, ext): (String, String) = c.query_row("SELECT hash, COALESCE(ext,'') FROM asset WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(err)?;
    let out = |src: &str, lines: Vec<uf_core::docs::LayerLine>| serde_json::json!({ "src": src, "lines": lines });
    if ext == "pdf" {
        let path = library::asset_path(&c, id).map_err(err)?;
        // Passwort, beschaedigt: keine Textebene aus PDFium (evtl. aus der Texterkennung)
        if let Ok(Some(l)) = crate::async_runtime::spawn_blocking(move || uf_core::docs::pdf_layer(&path, page)).await.map_err(err)? {
            return Ok(out("pdf", l));
        }
    } else if uf_core::docs::scan_on(&c) && uf_core::docs::scan_image(&c, &state.cache, id).map_err(err)?.is_some() {
        // angezeigt wird das gerade gezogene Blatt: dessen Text lesen (Lage passt nur so)
        // wie die anderen Bilder im Cache: layer/<2 Zeichen>/<Hash>… (cachegc raeumt Verwaistes weg)
        let file = state.cache.root.join("layer").join(hash.get(..2).unwrap_or("00")).join(format!("{hash}_scan.json"));
        if let Some(v) = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
            return Ok(v);
        }
        let Some(model) = uf_core::ocr::find_model(&[state.data.join("models"), models_dir(app)]) else { return Ok(out("", vec![])) };
        // ungedreht lesen: die Ebene wird danach wie die Anzeige gedreht
        let img = uf_core::rules::page_rgb_raw(&state.db, &state.cache, id, 0).map_err(err)?;
        let page = {
            let mut slot = state.ocr.lock();
            if slot.is_none() {
                *slot = Some(uf_core::ocr::Ocr::new(&model, uf_core::faces::Device::Cpu, 4).map_err(err)?);
            }
            slot.as_mut().unwrap().read(&uf_core::image::DynamicImage::ImageRgb8(img)).map_err(err)?
        };
        let v = out("ocr", uf_core::docs::layer_from_page(&page));
        let _ = std::fs::create_dir_all(file.parent().unwrap());
        let _ = std::fs::write(&file, serde_json::to_vec(&v).unwrap_or_default());
        return Ok(v);
    }
    match uf_core::docs::stored_layer(&c, id, page).map_err(err)? {
        Some(l) => Ok(out("ocr", l)),
        None => Ok(out("", vec![])),
    }
}

#[uf_cmd::command]
pub async fn docs_find_text(state: State<'_, AppState>, text: String) -> R<Vec<uf_core::docs::Item>> {
    let c = state.db.conn().map_err(err)?;
    let mut ids = uf_core::rules::find_text(&c, &text).map_err(err)?;
    uf_core::nas::retain_visible(&c, &mut ids).map_err(err)?;
    uf_core::docs::list_ids(&c, &ids).map_err(err)
}

#[derive(serde::Serialize)]
pub struct LogoHits {
    items: Vec<uf_core::docs::Item>,
    /// Dokumente, die noch nicht fuer die Logo-Suche vorbereitet sind
    pending: i64,
}

#[uf_cmd::command]
pub async fn docs_find_logo(app: AppHandle, state: State<'_, AppState>, id: i64, page: usize, rect: [f64; 4]) -> R<LogoHits> {
    let img = uf_core::rules::crop(&uf_core::rules::page_rgb(&state.db, &state.cache, id, page).map_err(err)?, rect).map_err(err)?;
    let Some((model, q)) = region_embedding(&app, &state, &img)? else { return Err("Die Inhaltssuche ist ausgeschaltet".into()) };
    let c = state.db.conn().map_err(err)?;
    let ids: Vec<i64> = uf_core::rules::find_logo(&c, &model, &q, uf_core::rules::LOGO_MIN).map_err(err)?.into_iter().map(|x| x.0).collect();
    let pending: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM asset a WHERE a.area='documents' AND a.hidden=0 AND (a.ext='pdf' OR a.kind='photo') AND a.thumb>=0
               AND NOT EXISTS(SELECT 1 FROM job j WHERE j.asset_id=a.id AND j.step='tiles' AND j.state<>0)",
            [],
            |r| r.get(0),
        )
        .map_err(err)?;
    Ok(LogoHits { items: uf_core::docs::list_ids(&c, &ids).map_err(err)?, pending })
}

/// Mehreren Dokumenten auf einmal Absender und/oder Art geben (wie Korrekturen von Hand)
#[uf_cmd::command]
pub async fn docs_apply(state: State<'_, AppState>, ids: Vec<i64>, sender: Option<String>, dtype: Option<String>) -> R<()> {
    let c = state.db.conn().map_err(err)?;
    let dev = uf_core::docs::device_id(&c).map_err(err)?;
    for id in ids {
        if let Some(s) = &sender {
            uf_core::docs::set_fact(&c, id, "sender", Some(Value::String(s.clone())), &dev).map_err(err)?;
        }
        if let Some(t) = &dtype {
            uf_core::docs::set_fact(&c, id, "dtype", Some(Value::String(t.clone())), &dev).map_err(err)?;
        }
    }
    Ok(())
}

#[uf_cmd::command]
pub async fn docs_rules(state: State<'_, AppState>) -> R<Vec<uf_core::rules::Rule>> {
    uf_core::rules::list(&state.db.conn().map_err(err)?).map_err(err)
}

#[uf_cmd::command]
pub async fn docs_rule_hits(state: State<'_, AppState>, id: i64) -> R<Vec<uf_core::docs::Item>> {
    let c = state.db.conn().map_err(err)?;
    let ids = uf_core::rules::hits(&c, id).map_err(err)?;
    uf_core::docs::list_ids(&c, &ids).map_err(err)
}

/// Suche/Regel speichern; bei Logos wird der Ausschnitt (doc, page, rect) gerechnet. Regeln: alle Dokumente neu auswerten.
#[uf_cmd::command]
pub async fn docs_rule_add(app: AppHandle, state: State<'_, AppState>, rule: uf_core::rules::NewRule, doc: Option<i64>, page: Option<usize>, rect: Option<[f64; 4]>) -> R<i64> {
    let emb = if rule.kind == "logo" {
        let (Some(d), Some(r)) = (doc, rect) else { return Err("Ausschnitt fehlt".into()) };
        let img = uf_core::rules::crop(&uf_core::rules::page_rgb(&state.db, &state.cache, d, page.unwrap_or(0)).map_err(err)?, r).map_err(err)?;
        region_embedding(&app, &state, &img)?
    } else {
        None
    };
    let c = state.db.conn().map_err(err)?;
    let id = uf_core::rules::add(&c, &rule, emb.as_ref().map(|(m, e)| (m.as_str(), e.as_slice()))).map_err(err)?;
    uf_core::rules::recompute_logo(&c, id).map_err(err)?;
    if rule.auto {
        uf_core::docs::facts_stale(&c).map_err(err)?;
        restart_index(&app);
    }
    Ok(id)
}

#[uf_cmd::command]
pub async fn docs_rule_delete(app: AppHandle, state: State<'_, AppState>, id: i64) -> R<()> {
    let c = state.db.conn().map_err(err)?;
    uf_core::rules::delete(&c, id).map_err(err)?;
    uf_core::docs::facts_stale(&c).map_err(err)?;
    restart_index(&app);
    Ok(())
}

/// Foto eines Dokuments: wurde das Dokument darin erkannt (gerade gezogen, ohne Hintergrund)?
#[uf_cmd::command]
pub async fn docs_scan(state: State<'_, AppState>, id: i64) -> R<bool> {
    Ok(uf_core::docs::scan_image(&state.db.conn().map_err(err)?, &state.cache, id).map_err(err)?.is_some())
}

/// Nur das Dokument als Kopie neben das Original legen (das Original bleibt)
#[uf_cmd::command]
pub async fn docs_scan_copy(app: AppHandle, state: State<'_, AppState>, id: i64) -> R<String> {
    let p = uf_core::docs::scan_copy(&state.db.conn().map_err(err)?, &state.cache, id).map_err(err)?;
    start_index(&app);
    Ok(p.display().to_string())
}
