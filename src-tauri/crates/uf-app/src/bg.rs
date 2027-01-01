// Sichern im Hintergrund am Handy (0.3.0, wie bei Google Fotos, abschaltbar).
// Kotlin (Backup.kt) zeigt waehrend einer Uebertragung eine dauerhafte Benachrichtigung „Unforget sichert … x von y“
// (Foreground-Service Typ dataSync, Wach- und WLAN-Sperre nur solange uebertragen wird) und plant ueber WorkManager
// das Weitermachen: nach dem Neustart des Handys, wenn das WLAN wiederkommt, nach dem Zeitlimit von Android 15.
// Hier: was Kotlin abfragt (status), anstoesst (kick), anhaelt (pause), und die Regeln „Im Hintergrund sichern“,
// „Nur im WLAN“. Ohne Fenster startet die App ueber JNI (src-tauri/src/android_bg.rs) – dieselbe App, siehe host.rs.
use crate::*;
use std::sync::atomic::{AtomicBool, Ordering};
use uf_core::rusqlite::Connection;

/// laufenden Abgleich anhalten (nach der Datei, die gerade gesendet wird)
pub static STOP: AtomicBool = AtomicBool::new(false);
static STOP_WHY: Mutex<Option<&'static str>> = parking_lot::const_mutex(None);
/// pausiert bis (ms) wegen des Zeitlimits von Android (dataSync hoechstens 6 h am Tag)
static UNTIL: Mutex<Option<i64>> = parking_lot::const_mutex(None);
/// WorkManager hat den vollen Abgleich bestellt (nicht nur ein neues Foto): auch die Ordner durchsehen
static KICKED: AtomicBool = AtomicBool::new(false);

/// Darf jetzt in allen Ordnern nach Neuem gesucht werden? Am Handy ohne Fenster nur, wenn der volle Abgleich dran war
/// (einmal je Bestellung) – ein neues Foto allein traegt quick.rs ein, das spart Akku.
pub(crate) fn may_scan() -> bool {
    scan_ok(cfg!(mobile), crate::transfer::FOREGROUND.load(Ordering::SeqCst), &KICKED)
}
fn scan_ok(mobile: bool, window: bool, kicked: &AtomicBool) -> bool {
    kicked.swap(false, Ordering::SeqCst) || window || !mobile
}

fn setting_bool(c: &Connection, key: &str, default: bool) -> bool {
    db::setting_get(c, key).ok().flatten().and_then(|v| v.as_bool()).unwrap_or(default)
}
/// „Im Hintergrund sichern“ (Standard an)
pub fn bg_on(c: &Connection) -> bool {
    setting_bool(c, "bgSync", true)
}
/// „Nur im WLAN“ (Standard an)
pub fn wifi_only(c: &Connection) -> bool {
    setting_bool(c, "syncWifiOnly", true)
}

/// Darf jetzt uebertragen werden? Mit „Nur im WLAN“ nie ueber mobile Daten (Android: Netz ohne Volumenbegrenzung).
/// Ausserhalb von Android immer.
pub fn network_ok(c: &Connection) -> bool {
    #[cfg(target_os = "android")]
    {
        if !wifi_only(c) {
            return true;
        }
        #[derive(serde::Deserialize)]
        struct N {
            #[serde(default)]
            unmetered: bool,
            #[serde(default)]
            connected: bool,
        }
        if let Some(h) = crate::MEDIA.get() {
            if let Ok(n) = h.run_mobile_plugin::<N>("net", ()) {
                // ohne Verbindung entscheidet der Versuch (PC nicht erreichbar -> spaeter weiter)
                return n.unmetered || !n.connected;
            }
        }
        true
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = c;
        true
    }
}

/// Anhalten aus der Benachrichtigung bzw. Zeitlimit: Grund fuer den Stand („waiting“), laufenden Abgleich beenden
pub fn stop(why: &'static str) {
    *STOP_WHY.lock() = Some(why);
    STOP.store(true, Ordering::SeqCst);
}
/// Zu Beginn eines Abgleichs: altes Anhalten vergessen
pub(crate) fn clear_stop() {
    STOP.store(false, Ordering::SeqCst);
    *STOP_WHY.lock() = None;
}
/// Wurde der laufende Abgleich angehalten? Grund (einmal)
pub(crate) fn take_stop() -> Option<&'static str> {
    if STOP.swap(false, Ordering::SeqCst) {
        STOP_WHY.lock().take().or(Some("paused"))
    } else {
        None
    }
}
pub(crate) fn stopped() -> bool {
    STOP.load(Ordering::Relaxed)
}

/// Eine Uebertragung beginnt (transfer::plan): Kotlin startet den Dienst mit Benachrichtigung – nur mit der Einstellung
fn ask_service(app: &AppHandle) {
    #[cfg(target_os = "android")]
    {
        let on = app.state::<AppState>().db.conn().map(|c| bg_on(&c)).unwrap_or(false);
        if !on {
            return;
        }
        if let Some(h) = crate::MEDIA.get() {
            if let Err(e) = h.run_mobile_plugin::<Value>("bgStart", ()) {
                uf_core::uflog!("hintergrund", "Dienst nicht gestartet: {e}");
            }
        }
    }
    #[cfg(not(target_os = "android"))]
    let _ = app;
}
pub(crate) fn transfer_started(app: &AppHandle) {
    ask_service(app);
}

/// Stand fuer die Benachrichtigung (Kotlin fragt alle 2 s): laeuft? x von y, Restzeit, Grund einer Pause
pub fn status() -> Value {
    // 0.4: Dateien übertragen („Dateien“, „Teilen → Unforget“) zeigt dieselbe Benachrichtigung (x von y Dateien)
    if let Some((done, files)) = crate::filenet::running() {
        return serde_json::json!({ "running": true, "state": "files", "sent": done, "total": files, "open": files - done, "eta": null, "until": *UNTIL.lock() });
    }
    let tx = crate::transfer::last();
    let running = crate::transfer::running();
    // gleich geht es los (App faehrt hoch, Mediathek wird abgefragt, Abgleich beginnt): der Worker wartet noch
    let pending = !AppHandle::global().is_some_and(|a| a.ready()) || crate::quick::busy() || crate::syncnet::pending();
    serde_json::json!({
        "running": running,
        "pending": pending,
        "state": tx.as_ref().map(|t| t.state.clone()),
        "reason": tx.as_ref().and_then(|t| t.reason.clone()),
        "sent": tx.as_ref().map(|t| t.sent).unwrap_or(0),
        "total": tx.as_ref().map(|t| t.total).unwrap_or(0),
        "open": tx.as_ref().map(|t| t.open).unwrap_or(0),
        "eta": tx.as_ref().and_then(|t| t.eta),
        "until": *UNTIL.lock(),
    })
}

/// WorkManager (bzw. der Dienst): jetzt abgleichen – geht nur, wenn die Einstellung an ist und das Netz passt
pub fn kick(app: &AppHandle) {
    let ok = app.state::<AppState>().db.conn().map(|c| bg_on(&c) && network_ok(&c)).unwrap_or(false);
    if ok {
        *UNTIL.lock() = None;
        KICKED.store(true, Ordering::SeqCst);
        crate::syncnet::wake(app);
    }
}

/// „Anhalten“ in der Benachrichtigung: Sichern pausieren (wie in „Sichern“; dort wieder einschalten)
pub fn pause(app: &AppHandle) {
    // 0.4: läuft eine Datei-Übertragung, bricht „Abbrechen“ nur sie ab (das Sichern bleibt, wie es ist)
    if crate::filenet::running().is_some() {
        crate::filenet::cancel();
        return;
    }
    if let Ok(c) = app.state::<AppState>().db.conn() {
        let _ = db::setting_set(&c, "syncPaused", &serde_json::json!(true));
    }
    stop("paused");
    uf_core::uflog!("hintergrund", "Sichern angehalten (Benachrichtigung)");
    // nichts mehr einplanen, auch kein Wecken bei neuen Fotos
    schedule(app);
    let _ = app.emit("sync-changed", ());
}

/// Zeitlimit von Android erreicht (dataSync): anhalten, Zeitpunkt merken, an dem es weitergehen soll (WorkManager)
pub fn timeout(app: &AppHandle, until_ms: i64) {
    *UNTIL.lock() = Some(until_ms);
    stop("bglimit");
    uf_core::uflog!("hintergrund", "Zeitlimit von Android erreicht – pausiert");
    let _ = app.emit("sync-transfer", ());
}

/// fuer die Oberflaeche: pausiert bis (ms), falls das Zeitlimit von Android griff
pub fn paused_until() -> Option<i64> {
    *UNTIL.lock()
}

/// Planung bei Android (WorkManager) nach den Einstellungen: an/aus, nur WLAN, nur beim Laden. Beim Start und bei
/// jeder Aenderung dieser Einstellungen.
pub fn schedule(app: &AppHandle) {
    #[cfg(target_os = "android")]
    {
        let Ok(c) = app.state::<AppState>().db.conn() else { return };
        let s = db::settings_all(&c).unwrap_or_default();
        let paired = uf_core::syncwire::peers(&c).map(|p| p.iter().any(|x| x.role == "pc")).unwrap_or(false);
        let on = paired && bg_on(&c) && s.get("syncPaused").and_then(|v| v.as_bool()) != Some(true);
        let args = serde_json::json!({ "on": on, "wifi": wifi_only(&c), "charging": crate::syncnet::charging_only(&s) });
        if let Some(h) = crate::MEDIA.get() {
            if let Err(e) = h.run_mobile_plugin::<Value>("bgSchedule", args) {
                uf_core::uflog!("hintergrund", "Planung: {e}");
            }
        }
    }
    #[cfg(not(target_os = "android"))]
    let _ = app;
}

/// Einstellung geaendert (settings_set): betrifft sie das Sichern, neu planen
pub fn setting_changed(app: &AppHandle, key: &str) {
    if matches!(key, "bgSync" | "syncWifiOnly" | "syncPhotosAlways" | "syncPaused") {
        schedule(app);
        if key == "syncPaused" {
            crate::syncnet::wake(app);
        }
    }
}

/// Handy, „Sichern“: Stand fuer die Hinweise (Benachrichtigungen erlaubt? Akku-Optimierung? pausiert bis?)
#[uf_cmd::command]
pub async fn bg_state() -> R<Value> {
    #[cfg(target_os = "android")]
    {
        let mut v = match crate::MEDIA.get() {
            Some(h) => h.run_mobile_plugin::<Value>("bgState", ()).unwrap_or(Value::Null),
            None => Value::Null,
        };
        if let Some(o) = v.as_object_mut() {
            o.insert("until".into(), serde_json::json!(paused_until()));
        }
        return Ok(v);
    }
    #[allow(unreachable_code)]
    Ok(serde_json::json!({ "android": false }))
}

/// Handy: Tippen auf die Benachrichtigung – welche Ansicht zeigen („backup“, einmal; sonst leer)
#[uf_cmd::command]
pub async fn bg_view() -> R<String> {
    #[cfg(target_os = "android")]
    {
        #[derive(serde::Deserialize)]
        struct V {
            view: String,
        }
        if let Some(h) = crate::MEDIA.get() {
            return Ok(h.run_mobile_plugin::<V>("takeView", ()).map(|v| v.view).unwrap_or_default());
        }
    }
    Ok(String::new())
}

/// Handy, „Sichern“: notify = Erlaubnis fuer Benachrichtigungen erfragen (bzw. deren Einstellung oeffnen),
/// battery = Einstellung „Akku-Optimierung“ oeffnen. Nur auf Knopfdruck, nie von selbst.
#[uf_cmd::command]
pub async fn bg_action(what: String) -> R<Value> {
    #[cfg(target_os = "android")]
    {
        let h = crate::MEDIA.get().ok_or("Plugin fehlt")?;
        return h.run_mobile_plugin::<Value>("bgAction", serde_json::json!({ "what": what }));
    }
    #[allow(unreachable_code)]
    {
        let _ = what;
        Err("Nur am Handy".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ein neues Foto ohne Fenster loest nie das Einlesen aller Ordner aus, egal wie lange Unforget schon laeuft
    #[test]
    fn scan_only_with_window_or_full_sync() {
        let k = AtomicBool::new(false);
        assert!(!scan_ok(true, false, &k));
        assert!(scan_ok(true, true, &k) && scan_ok(false, false, &k));
        k.store(true, Ordering::SeqCst);
        assert!(scan_ok(true, false, &k));
        assert!(!scan_ok(true, false, &k));
    }
}
