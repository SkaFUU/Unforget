// 0.4 Handy als Speicherort in „Dateien“ am PC/Server (wie ein Netzlaufwerk, über die Kopplung): durchsuchen mit
// Vorschaubildern, öffnen, umbenennen, verschieben, Papierkorb am Handy. Alles über den Live-Kanal (live.rs): geht nur,
// solange Unforget am Handy offen ist – sonst „Handy nicht verbunden“. Nur eigene, gekoppelte Handys; am Server nur
// die Handys des eigenen Kontos (Verwalter: alle eigenen des Servers).
use crate::*;
use uf_core::rusqlite::Connection;
use std::path::{Path, PathBuf};
use uf_core::syncwire as w;

/// darf dieses Konto/Gerät das Handy als Speicherort nutzen?
pub fn owner_ok(c: &Connection, device: &str) -> anyhow::Result<bool> {
    let Some(p) = w::peer(c, device)? else { return Ok(false) };
    if p.role != "phone" || p.owner == "other" || !p.paired {
        return Ok(false);
    }
    Ok(match uf_core::nas::current() {
        Some(s) if !s.admin => uf_core::nas::phone_owner(c, device)? == Some(s.account),
        _ => true,
    })
}

pub fn check_owner(state: &AppState, device: &str) -> R<()> {
    if owner_ok(&state.db.conn().map_err(err)?, device).map_err(err)? {
        Ok(())
    } else {
        Err("Kein eigenes Handy".into())
    }
}

/// eigene gekoppelte Handys mit Erreichbarkeit und Speicher (meldet das Handy beim Abgleich)
#[uf_cmd::command]
pub async fn phone_places(state: State<'_, AppState>) -> R<Vec<Value>> {
    let c = state.db.conn().map_err(err)?;
    let mut out = vec![];
    for p in w::peers(&c).map_err(err)? {
        if !owner_ok(&c, &p.device).map_err(err)? {
            continue;
        }
        let (_, _, caps) = uf_core::syncrules::tree(&c, &p.device).map_err(err)?;
        out.push(serde_json::json!({
            "device": p.device, "name": p.name, "online": crate::live::online(&p.device), "seen": p.seen,
            "storage": caps.get("storage").cloned(), "allFiles": caps.get("allFiles").cloned(),
            "ver": caps.get("ver").cloned(),
        }));
    }
    Ok(out)
}

/// Dateibefehl am Handy (places, list, mkdir, rename, trash, trash_restore, transfer, hash)
#[uf_cmd::command]
pub async fn phone_fm(state: State<'_, AppState>, device: String, cmd: String, args: Value) -> R<Value> {
    check_owner(&state, &device)?;
    if !matches!(cmd.as_str(), "places" | "list" | "mkdir" | "rename" | "trash" | "trash_restore" | "trash_purge" | "transfer" | "hash") {
        return Err("unbekannt".into());
    }
    let mut a = if args.is_object() { args } else { serde_json::json!({}) };
    a["cmd"] = Value::from(cmd.clone());
    let wait = if matches!(cmd.as_str(), "transfer" | "trash") { 300 } else { 30 };
    crate::async_runtime::spawn_blocking(move || crate::live::rpc(&device, "fm", a, Duration::from_secs(wait))).await.map_err(err)?
}

/// Datei vom Handy holen (in Stücken, über den Live-Kanal) nach dst
pub fn fetch_to(device: &str, path: &str, dst: &Path) -> Result<(), String> {
    let part = dst.with_extension("uf-part");
    let mut f = std::fs::File::create(&part).map_err(err)?;
    let mut off = 0u64;
    loop {
        let v = crate::live::rpc(device, "fm", serde_json::json!({ "cmd": "get", "path": path, "offset": off }), Duration::from_secs(60))?;
        use base64::Engine;
        let data = base64::engine::general_purpose::STANDARD.decode(v.get("data").and_then(Value::as_str).unwrap_or_default()).map_err(err)?;
        let total = v.get("total").and_then(Value::as_u64).unwrap_or(0);
        std::io::Write::write_all(&mut f, &data).map_err(err)?;
        off += data.len() as u64;
        if data.is_empty() || off >= total {
            break;
        }
    }
    drop(f);
    std::fs::rename(&part, dst).map_err(err)
}

/// Stück einer Datei am Handy (Ansicht in Unforget, Videos streamen; fview.rs): (Bytes, Gesamtgröße)
pub fn read_range(device: &str, path: &str, off: u64, len: u64) -> Result<(Vec<u8>, u64), String> {
    let v = crate::live::rpc(device, "fm", serde_json::json!({ "cmd": "get", "path": path, "offset": off, "len": len }), Duration::from_secs(60))?;
    use base64::Engine;
    let mut data = base64::engine::general_purpose::STANDARD.decode(v.get("data").and_then(Value::as_str).unwrap_or_default()).map_err(err)?;
    data.truncate(len as usize);
    Ok((data, v.get("total").and_then(Value::as_u64).unwrap_or(0)))
}

/// Vorschaubild einer Handy-Datei als Bytes (gerechnet am Handy)
pub fn thumb_bytes(device: &str, path: &str) -> Result<Vec<u8>, String> {
    let v = crate::live::rpc(device, "thumb", serde_json::json!({ "path": path }), Duration::from_secs(20))?;
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(v.get("data").and_then(Value::as_str).unwrap_or_default()).map_err(err)
}

/// Datei vom Handy öffnen (Windows-App: holen, dann mit dem passenden Programm öffnen)
#[uf_cmd::command]
pub async fn phone_open(app: AppHandle, state: State<'_, AppState>, device: String, path: String) -> R<String> {
    check_owner(&state, &device)?;
    let name = path.rsplit('/').next().unwrap_or("datei").to_string();
    let dir = app.path().app_cache_dir().unwrap_or_else(|_| std::env::temp_dir()).join("vom-handy").join(db::now_ms().to_string());
    std::fs::create_dir_all(&dir).map_err(err)?;
    let dst = dir.join(&name);
    let d2 = dst.clone();
    crate::async_runtime::spawn_blocking(move || fetch_to(&device, &path, &d2)).await.map_err(err)??;
    if cfg!(desktop) && !app.host().headless() {
        crate::platform::open(&dst)?;
    }
    Ok(dst.to_string_lossy().to_string())
}

/// Vorschaubild einer Handy-Datei (Protokoll pthumb): im Cache nach Gerät, Pfad, Stand; sonst vom Handy holen
pub fn thumb(state: &AppState, device: &str, path: &str, t: &str) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(owner_ok(&state.db.conn()?, device)?, "Kein eigenes Handy");
    let name = blake3::hash(format!("{device}|{path}|{t}").as_bytes()).to_hex()[..32].to_string();
    let dst = state.cache.thumb_path(&format!("p{name}"));
    if dst.is_file() {
        return Ok(dst);
    }
    let v = crate::live::rpc(device, "thumb", serde_json::json!({ "path": path }), Duration::from_secs(20)).map_err(|e| anyhow::anyhow!(e))?;
    use base64::Engine;
    let data = base64::engine::general_purpose::STANDARD.decode(v.get("data").and_then(Value::as_str).unwrap_or_default())?;
    if let Some(d) = dst.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&dst, data)?;
    Ok(dst)
}
