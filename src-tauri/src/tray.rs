// Windows im Hintergrund (0.3, Ideenliste Punkt 36): Fenster schließen -> Unforget bleibt als Symbol in der
// Taskleiste, Abgleich und Einlesen laufen weiter. Menü am Symbol: Öffnen · Status · Beenden; der Text am Symbol ist
// die Statuszeile der Oberfläche. „Mit Windows starten“ trägt Unforget unter HKCU\…\Run ein (Start im Hintergrund).
// Beim ersten Schließen fragt die Oberfläche einmal (Ereignis „bg-ask“); danach gilt die Einstellung „bgRun“
// (Einstellungen → Allgemein). Nur eine Instanz: der zweite Start holt das Fenster nach vorn (lib.rs,
// tauri-plugin-single-instance). Testinstanzen (UNFORGET_DATA) tragen sich nie in den Autostart ein.
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Wry};

/// Startargument des Autostarts: ohne Fenster beginnen
pub const HIDDEN_ARG: &str = "--hintergrund";

pub struct Tray {
    status: MenuItem<Wry>,
    open: MenuItem<Wry>,
    quit: MenuItem<Wry>,
}

fn setting(app: &AppHandle, key: &str) -> Option<serde_json::Value> {
    let a = app.try_state::<uf_app::AppHandle>()?;
    let c = a.state::<uf_app::AppState>().db.conn().ok()?;
    uf_core::db::setting_get(&c, key).ok().flatten()
}

fn english(app: &AppHandle) -> bool {
    setting(app, "lang").and_then(|v| v.as_str().map(|s| s == "en")).unwrap_or(false)
}

/// Fenster zeigen (aus dem Symbol, beim zweiten Start).
/// 1.2.3: get_window statt get_webview_window – seit 1.2.2 hat das Fenster mit der Server-Ansicht zwei Webviews,
/// dann liefert get_webview_window None und das Fenster kam nie wieder.
pub fn show(app: &AppHandle) {
    match app.get_window("main") {
        Some(w) => {
            let vis = w.is_visible().unwrap_or(false);
            let r = w.unminimize().and_then(|_| w.show()).and_then(|_| w.set_focus());
            uf_core::uflog!("fenster", "zeigen (war sichtbar: {vis}){}", r.err().map(|e| format!(" Fehler: {e}")).unwrap_or_default());
        }
        None => uf_core::uflog!("fenster", "zeigen: kein Hauptfenster"),
    }
}

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let en = english(app);
    let open = MenuItem::with_id(app, "open", if en { "Open Unforget" } else { "Unforget öffnen" }, true, None::<&str>)?;
    let status = MenuItem::with_id(app, "status", "Unforget", false, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", if en { "Quit" } else { "Beenden" }, true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &status, &quit])?;
    let mut b = TrayIconBuilder::with_id("main")
        .tooltip("Unforget")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id().as_ref() {
            "open" => show(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                show(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        b = b.icon(icon.clone());
    }
    b.build(app)?;
    app.manage(Tray { status, open, quit });
    // vom Autostart: ohne Fenster beginnen
    let hidden = std::env::args().any(|a| a == HIDDEN_ARG);
    if hidden {
        if let Some(w) = app.get_window("main") {
            let _ = w.hide();
        }
    }
    uf_core::uflog!("fenster", "Start {}, Fenster {}", if hidden { "im Hintergrund (Autostart)" } else { "mit Fenster" }, if app.get_window("main").is_some() { "da" } else { "fehlt" });
    Ok(())
}

/// Statuszeile der Oberfläche als Text am Symbol und im Menü
pub fn status(app: &AppHandle, text: &str) {
    let text: String = text.chars().take(100).collect();
    if let Some(t) = app.try_state::<Tray>() {
        let en = english(app);
        let _ = t.status.set_text(if text.is_empty() { "Unforget".to_string() } else { text.clone() });
        let _ = t.open.set_text(if en { "Open Unforget" } else { "Unforget öffnen" });
        let _ = t.quit.set_text(if en { "Quit" } else { "Beenden" });
    }
    if let Some(tray) = app.tray_by_id("main") {
        let tip = if text.is_empty() { "Unforget".to_string() } else { format!("Unforget – {text}") };
        // Windows kürzt den Text am Symbol bei 127 Zeichen
        let _ = tray.set_tooltip(Some(tip.chars().take(120).collect::<String>()));
    }
}

/// Fenster wird geschlossen: im Hintergrund weiterlaufen (Einstellung), einmal fragen (noch nicht entschieden)
/// oder beenden. true = das Schließen wurde abgefangen.
pub fn on_close(window: &tauri::Window) -> bool {
    let app = window.app_handle();
    match setting(app, "bgRun").and_then(|v| v.as_bool()) {
        Some(true) => {
            let _ = window.hide();
            true
        }
        Some(false) => false,
        None => {
            // die Oberfläche fragt einmal und ruft dann bg_apply
            let _ = app.emit("bg-ask", ());
            true
        }
    }
}

// ---------- Mit Windows starten (HKCU\Software\Microsoft\Windows\CurrentVersion\Run) ----------
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "Unforget";

#[cfg(windows)]
fn reg(args: &[&str]) -> std::io::Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    // ohne Konsolenfenster
    std::process::Command::new("reg").args(args).creation_flags(0x0800_0000).output()
}

pub fn autostart_get() -> bool {
    #[cfg(windows)]
    {
        return reg(&["query", RUN_KEY, "/v", RUN_NAME]).map(|o| o.status.success()).unwrap_or(false);
    }
    #[allow(unreachable_code)]
    false
}

pub fn autostart_set(on: bool) -> Result<(), String> {
    // Testinstanzen (eigener Datenordner) tragen sich nie ein
    if std::env::var_os("UNFORGET_DATA").is_some() {
        return Err("Testinstanz: kein Autostart".into());
    }
    #[cfg(windows)]
    {
        let o = if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let cmd = format!("\"{}\" {HIDDEN_ARG}", exe.display());
            reg(&["add", RUN_KEY, "/v", RUN_NAME, "/t", "REG_SZ", "/d", &cmd, "/f"])
        } else if autostart_get() {
            reg(&["delete", RUN_KEY, "/v", RUN_NAME, "/f"])
        } else {
            return Ok(());
        }
        .map_err(|e| e.to_string())?;
        return if o.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) };
    }
    #[allow(unreachable_code)]
    {
        let _ = on;
        Err("Autostart gibt es nur unter Windows".into())
    }
}
