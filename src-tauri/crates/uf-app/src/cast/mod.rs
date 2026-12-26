// 1.3 „Auf Fernseher abspielen“ (Google Cast). Wer sendet: „Mein Server“ → der Server selbst (Browser und PC-App
// sind nur Fernbedienung), „Dieses Gerät“ → die App am PC/Handy. Der Fernseher holt die Dateien über media.rs.
// Befehle: cast_devices (suchen), cast_add_ip / cast_remove_ip („TV-IP eingeben“), cast_start, cast_ctl, cast_status.
// Am Server sieht und steuert ein Mitglied nur eigene Sitzungen; Fotos prüft guard.rs (cast_start: sehen).
pub mod mdns;
pub mod media;
pub mod proto;
pub mod session;

use crate::*;
use serde_json::json;
use mdns::Device;
use session::{Cmd, Item, Status};
use std::collections::HashMap;
use std::sync::OnceLock;

/// Fernseher, die man von Hand eingetragen hat (IP-Liste in den Einstellungen)
const MANUAL_KEY: &str = "castManual";

struct Reg {
    /// zuletzt gefundene Geräte
    found: Vec<Device>,
    /// laufende Sitzungen je Gerät
    sessions: HashMap<String, session::Handle>,
}

fn reg() -> &'static Mutex<Reg> {
    static R: OnceLock<Mutex<Reg>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(Reg { found: vec![], sessions: HashMap::new() }))
}

/// Konto des Aufrufers (Server); None = App selbst bzw. Verwalter sieht alles
fn caller() -> (Option<i64>, bool) {
    match uf_core::nas::current() {
        Some(s) => (Some(s.account), s.admin),
        None => (None, true),
    }
}

fn may_see(owner: Option<i64>) -> bool {
    let (me, admin) = caller();
    admin || owner == me
}

fn manual(c: &uf_core::rusqlite::Connection) -> Vec<String> {
    db::setting_get(c, MANUAL_KEY).ok().flatten().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

fn manual_device(ip: &str) -> Device {
    Device { id: format!("ip:{ip}"), name: ip.to_string(), model: String::new(), ip: ip.to_string(), port: 8009, manual: true }
}

/// nur IPv4 im eigenen Netz (der Server verbindet sich sonst nirgendwohin)
pub fn check_ip(ip: &str) -> R<std::net::Ipv4Addr> {
    let v: std::net::Ipv4Addr = ip.trim().parse().map_err(|_| "Bitte eine IP-Adresse wie 192.168.1.50 eingeben.".to_string())?;
    if !(v.is_private() || v.is_link_local()) {
        return Err("Nur Fernseher im eigenen Netz (z. B. 192.168.…).".into());
    }
    Ok(v)
}

fn all_devices(c: &uf_core::rusqlite::Connection) -> Vec<Device> {
    let r = reg().lock();
    let mut out = r.found.clone();
    for ip in manual(c) {
        if !out.iter().any(|d| d.ip == ip) {
            out.push(manual_device(&ip));
        }
    }
    out
}

fn emit_status(s: &Status) {
    if let Some(app) = AppHandle::global() {
        let _ = app.emit("cast-status", s);
    }
}

fn visible_sessions() -> Vec<Status> {
    let mut r = reg().lock();
    r.sessions.retain(|_, h| h.alive.load(std::sync::atomic::Ordering::Relaxed));
    let mut v: Vec<Status> = r.sessions.values().filter(|h| may_see(h.owner)).map(|h| h.status.lock().clone()).collect();
    v.sort_by_key(|s| s.session);
    v
}

/// Fernseher: gefundene + von Hand eingetragene; refresh = neu suchen (dauert ca. 2,5 s)
#[uf_cmd::command]
pub async fn cast_devices(state: State<'_, AppState>, refresh: Option<bool>) -> R<Value> {
    if refresh.unwrap_or(false) || reg().lock().found.is_empty() {
        let found = crate::async_runtime::spawn_blocking(|| mdns::discover(std::time::Duration::from_millis(2500))).await.map_err(err)?;
        // Suche geht nicht (kein Netz, Multicast gesperrt): leere Liste, „TV-IP eingeben“ bleibt
        reg().lock().found = found.unwrap_or_default();
    }
    let c = state.db.conn().map_err(err)?;
    Ok(json!({ "devices": all_devices(&c), "sessions": visible_sessions() }))
}

/// „TV-IP eingeben“: prüft, ob dort ein Cast-Gerät antwortet, und merkt es sich
#[uf_cmd::command]
pub async fn cast_add_ip(state: State<'_, AppState>, ip: String) -> R<Device> {
    let v = check_ip(&ip)?;
    let dev = manual_device(&v.to_string());
    let d2 = dev.clone();
    crate::async_runtime::spawn_blocking(move || session::connect(&d2).map(|_| ())).await.map_err(err)??;
    let c = state.db.conn().map_err(err)?;
    let mut list = manual(&c);
    if !list.contains(&dev.ip) {
        list.push(dev.ip.clone());
        db::setting_set(&c, MANUAL_KEY, &json!(list)).map_err(err)?;
    }
    Ok(dev)
}

#[uf_cmd::command]
pub async fn cast_remove_ip(state: State<'_, AppState>, ip: String) -> R<()> {
    let c = state.db.conn().map_err(err)?;
    let list: Vec<String> = manual(&c).into_iter().filter(|x| x != ip.trim()).collect();
    db::setting_set(&c, MANUAL_KEY, &json!(list)).map_err(err)
}

/// Fotos/Videos für den Fernseher (sichtbar für das Konto; Reihenfolge wie übergeben)
fn items_of(c: &uf_core::rusqlite::Connection, ids: &[i64]) -> R<Vec<Item>> {
    let mut ok = ids.to_vec();
    uf_core::nas::retain_visible(c, &mut ok).map_err(err)?;
    let mut out = vec![];
    for id in ok {
        let row: Option<(String, Option<String>)> = c.query_row("SELECT kind, ext FROM asset WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?))).ok();
        let Some((kind, ext)) = row else { continue };
        let title = uf_core::library::asset_path(c, id).ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_default();
        out.push(Item { id, video: kind == "video", ext: ext.unwrap_or_default().to_lowercase(), title });
    }
    Ok(out)
}

/// Wiedergabe starten: ids in Reihenfolge, idx = erstes, slideshow = Sekunden je Bild (0 = keine Diashow).
/// Läuft am Gerät schon eine eigene Sitzung, übernimmt sie die neue Liste.
#[uf_cmd::command]
pub async fn cast_start(state: State<'_, AppState>, device: String, ids: Vec<i64>, idx: Option<usize>, slideshow: Option<u32>) -> R<Status> {
    let c = state.db.conn().map_err(err)?;
    let items = items_of(&c, &ids)?;
    if items.is_empty() {
        return Err("Nichts zum Abspielen.".into());
    }
    let idx = idx.unwrap_or(0).min(items.len() - 1);
    let dev = all_devices(&c).into_iter().find(|d| d.id == device).ok_or("Fernseher nicht gefunden – bitte neu suchen.")?;
    drop(c);
    let (me, _) = caller();
    let mut r = reg().lock();
    r.sessions.retain(|_, h| h.alive.load(std::sync::atomic::Ordering::Relaxed));
    if let Some(h) = r.sessions.get(&dev.id) {
        if !may_see(h.owner) {
            return Err("Der Fernseher wird gerade von jemand anderem benutzt.".into());
        }
    }
    let cmd = Cmd::Load { items, idx, slideshow: slideshow.unwrap_or(0).min(3600) };
    if let Some(h) = r.sessions.get(&dev.id) {
        if h.tx.send(cmd.clone()).is_ok() {
            return Ok(h.status.lock().clone());
        }
    }
    let h = session::start(dev.clone(), me, None, std::sync::Arc::new(emit_status));
    let _ = h.tx.send(cmd);
    let st = h.status.lock().clone();
    r.sessions.insert(dev.id, h);
    Ok(st)
}

/// Fernbedienung: play | pause | next | prev | stop | slideshow (secs)
#[uf_cmd::command]
pub async fn cast_ctl(device: String, action: String, secs: Option<u32>) -> R<Option<Status>> {
    let r = reg().lock();
    let Some(h) = r.sessions.get(&device).filter(|h| h.alive.load(std::sync::atomic::Ordering::Relaxed) && may_see(h.owner)) else { return Ok(None) };
    let cmd = match action.as_str() {
        "play" => Cmd::Play,
        "pause" => Cmd::Pause,
        "next" => Cmd::Next,
        "prev" => Cmd::Prev,
        "stop" => Cmd::Stop,
        "slideshow" => Cmd::Slideshow(secs.unwrap_or(0).min(3600)),
        _ => return Err(format!("Unbekannte Fernseher-Aktion: {action}")),
    };
    let _ = h.tx.send(cmd);
    let st = h.status.lock().clone();
    Ok(Some(st))
}

#[uf_cmd::command]
pub async fn cast_status() -> R<Vec<Status>> {
    Ok(visible_sessions())
}

#[cfg(test)]
mod tests;
