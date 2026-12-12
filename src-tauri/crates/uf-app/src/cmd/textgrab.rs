// 0.4.2 „Text“ im Betrachter (wie Lens): Text aus einem Ausschnitt eines Fotos lesen und zum Kopieren/Teilen geben.
// Nur lesen: nichts wird gespeichert (keine Datenbank, kein Cache), nichts verlässt das Gerät. Das Bild wird in voller
// Auflösung und richtig gedreht gelesen (EXIF, HEIC, DNG-Vorschau – wie angezeigt), dann nur der Ausschnitt
// (uf_core::ocr::crop_rel, kleine Ausschnitte vergrößert: upscale_small).
// Ohne Modell (Handy ohne Zusatzpaket „Texterkennung“) kommt der Fehler OCR_MISSING; die Oberfläche bietet dann den
// Download an. Am Server-Browser rechnet der Server (derselbe Befehl über /api).
#![allow(unused_imports)]
use crate::*;

/// Fehlertext, an dem die Oberfläche „Paket fehlt“ erkennt
pub const OCR_MISSING: &str = "ocr-paket-fehlt";

#[derive(serde::Serialize)]
pub struct Grab {
    /// erkannter Text in Lesereihenfolge, Zeilen mit \n
    text: String,
    /// Anzahl erkannter Zeilenteile
    lines: usize,
    /// Dauer der Erkennung (ms, ohne Laden des Bilds)
    ms: u64,
    /// Dauer gesamt (ms)
    total_ms: u64,
    /// Größe des gelesenen Ausschnitts (Pixel, nach dem Vergrößern)
    w: u32,
    h: u32,
}

/// Text aus einer Bilddatei lesen (blockierend; aus spawn_blocking aufrufen)
pub fn read_file(app: &AppHandle, path: &std::path::Path, rect: Option<[f64; 4]>) -> R<Grab> {
    let state = app.state::<AppState>();
    let t0 = std::time::Instant::now();
    let model = uf_core::ocr::find_model(&[state.data.join("models"), models_dir(app)]).ok_or_else(|| OCR_MISSING.to_string())?;
    let img = uf_core::thumbs::decode_display(path).map_err(|e| format!("Das Bild lässt sich nicht lesen: {e}"))?;
    let part = uf_core::ocr::upscale_small(uf_core::ocr::crop_rel(&img, rect).map_err(err)?);
    drop(img);
    let (w, h) = (part.width(), part.height());
    let t1 = std::time::Instant::now();
    let page = {
        let mut slot = state.ocr.lock();
        if slot.is_none() {
            *slot = Some(uf_core::ocr::Ocr::new(&model, uf_core::faces::Device::Cpu, 4).map_err(err)?);
        }
        slot.as_mut().unwrap().read(&part).map_err(err)?
    };
    // große Lücken (Tab) wie Leerzeichen: Kassenzettel „Brot  2,99“ statt Tabulator
    let text = page.text.replace('\t', "  ");
    let g = Grab { lines: page.lines.len(), text, ms: t1.elapsed().as_millis() as u64, total_ms: t0.elapsed().as_millis() as u64, w, h };
    // nur Kennzahlen ins Protokoll, nie den Text
    uf_core::uflog!("text", "{} Zeilenteile, {} Zeichen, {}×{} px, {} ms (gesamt {} ms)", g.lines, g.text.chars().count(), w, h, g.ms, g.total_ms);
    Ok(g)
}

/// Foto der Bibliothek: rect relativ zum angezeigten Bild (None = ganzes Bild)
#[uf_cmd::command]
pub async fn photo_text(app: AppHandle, state: State<'_, AppState>, id: i64, rect: Option<[f64; 4]>) -> R<Grab> {
    let path = library::asset_path(&state.db.conn().map_err(err)?, id).map_err(err)?;
    crate::async_runtime::spawn_blocking(move || read_file(&app, &path, rect)).await.map_err(err)?
}

/// Erkannten Text teilen: Handy = Teilen-Menü von Android; sonst „nicht da“ (die Oberfläche kopiert dann)
#[uf_cmd::command]
pub async fn share_text(app: AppHandle, text: String) -> R<()> {
    let _ = &app;
    if text.trim().is_empty() || text.len() > 1 << 20 {
        return Err("Kein Text.".into());
    }
    #[cfg(target_os = "android")]
    {
        #[derive(serde::Serialize)]
        struct A {
            text: String,
            title: String,
        }
        let h = crate::MEDIA.get().ok_or("Plugin fehlt")?;
        return h.run_mobile_plugin::<serde_json::Value>("shareText", A { text, title: String::new() }).map(|_| ()).map_err(err);
    }
    #[allow(unreachable_code)]
    Err("teilen-fehlt".into())
}

/// Bild aus „Dateien“ (path, auch Netzlaufwerk/PC/Handy – zum Anzeigen schon geholt) oder „Öffnen mit“ (ext)
#[uf_cmd::command]
pub async fn fv_text(app: AppHandle, state: State<'_, AppState>, path: Option<String>, size: Option<u64>, mtime: Option<i64>, ext: Option<usize>, rect: Option<[f64; 4]>) -> R<Grab> {
    let local = match (path, ext) {
        (Some(p), _) => {
            let s = crate::fview::src(&state, &p).map_err(err)?;
            crate::fview::fetch(&state, &s, &p, size.unwrap_or(0), mtime.unwrap_or(0), "").map_err(err)?
        }
        (None, Some(n)) => crate::cmd::ext::path_of(n).ok_or("Datei nicht mehr da.")?,
        _ => return Err("Kein Bild.".into()),
    };
    crate::async_runtime::spawn_blocking(move || read_file(&app, &local, rect)).await.map_err(err)?
}
