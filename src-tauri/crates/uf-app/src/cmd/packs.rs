// Zusatzpakete (uf-core/packs.rs): Liste, Herunterladen (🌐, nur auf Knopfdruck), Entfernen
#![allow(unused_imports)]
use crate::*;

#[uf_cmd::command]
pub async fn packs_list(app: AppHandle, state: State<'_, AppState>) -> R<Vec<uf_core::packs::Info>> {
    let mut v = uf_core::packs::list(&state.data.join("models"), &models_dir(&app));
    // 0.3.0: am Handy keine Gesichtserkennung mehr (Namen kommen vom PC); ein schon geladenes Paket bleibt sichtbar,
    // damit man es entfernen und den Platz freigeben kann
    if cfg!(mobile) {
        v.retain(|p| p.id != "faces" || p.installed);
    }
    Ok(v)
}

/// Paket laden (Fortschritt als "pack-progress" [id, geladen, gesamt]), pruefen, entpacken; danach neu einlesen
#[uf_cmd::command]
pub async fn packs_install(app: AppHandle, state: State<'_, AppState>, id: String) -> R<()> {
    let pack = uf_core::packs::find(&id).map_err(err)?;
    // zum Testen: <Datenordner>/packs-base.txt ersetzt die Adresse (z. B. ein lokaler Server fuer den Emulator); im
    // Mess-Build fuer das Testhandy (ohne Internet, Datenordner nicht erreichbar) die Bau-Variable UF_PACKS_BASE –
    // ausgelieferte Pakete werden ohne sie gebaut. Die Pruefsumme aus packs.json gilt in jedem Fall.
    let base = std::fs::read_to_string(state.data.join("packs-base.txt"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| option_env!("UF_PACKS_BASE").map(String::from))
        .unwrap_or_else(|| uf_core::packs::catalog().base);
    let url = format!("{base}{}", pack.file);
    uf_core::uflog!("paket", "Zusatzpaket {id} wird geladen");
    let dest = state.data.join("models");
    let dl = dest.join(".download");
    let a = app.clone();
    crate::async_runtime::spawn_blocking(move || -> anyhow::Result<()> {
        use std::io::{Read, Write};
        std::fs::create_dir_all(&dl)?;
        let part = dl.join(format!("{}.part", pack.file));
        let resp = ureq::get(&url).call().map_err(|e| anyhow::anyhow!("Herunterladen fehlgeschlagen: {e}"))?;
        let mut r = resp.into_body().into_reader();
        let mut w = std::fs::File::create(&part)?;
        let mut buf = vec![0u8; 256 * 1024];
        let (mut done, mut last) = (0u64, Instant::now());
        loop {
            let n = r.read(&mut buf)?;
            if n == 0 {
                break;
            }
            w.write_all(&buf[..n])?;
            done += n as u64;
            if last.elapsed() > Duration::from_millis(250) {
                last = Instant::now();
                let _ = a.emit("pack-progress", (&pack.id, done, pack.size));
            }
        }
        drop(w);
        let _ = a.emit("pack-progress", (&pack.id, done, pack.size));
        let res = uf_core::packs::install_zip(&part, &pack, &dest);
        let _ = std::fs::remove_file(&part);
        res
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    // Inhaltssuche: Modell neu laden lassen; Einlesen startet die neuen Schritte (Gesichter, Texterkennung …)
    *state.clip.lock() = Default::default();
    restart_index(&app);
    Ok(())
}

#[uf_cmd::command]
pub async fn packs_remove(app: AppHandle, state: State<'_, AppState>, id: String) -> R<()> {
    *state.clip.lock() = Default::default();
    *state.ocr.lock() = None;
    uf_core::packs::remove(&id, &state.data.join("models")).map_err(err)?;
    restart_index(&app);
    Ok(())
}
