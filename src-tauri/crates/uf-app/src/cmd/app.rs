// Updates, Version, Lizenzen, Grafikkarten, Dateien oeffnen
#![allow(unused_imports)]
use crate::*;

// Updates (update_check, update_install) brauchen den Updater von Tauri: in der Tauri-Huelle (src-tauri/src/lib.rs)

#[uf_cmd::command]
pub fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

/// Build-Kennung fuer „Über“: Commit und Baudatum (M08)
#[uf_cmd::command]
pub fn app_build() -> String {
    crate::syncnet::BUILD.to_string()
}

/// Versionen der gekoppelten Geraete im Vergleich zu dieser App (M08): older | newer | same | unknown
#[uf_cmd::command]
pub fn peer_versions(app: AppHandle) -> R<Vec<Value>> {
    let c = app.state::<AppState>().db.conn().map_err(err)?;
    crate::syncnet::peer_versions(&app, &c).map_err(err)
}

/// Lizenzen fuer „Ueber Unforget“: (Dateiname, Text); im Programm aus resources/licenses, beim Entwickeln aus dem Repo
#[uf_cmd::command]
pub async fn licenses(app: AppHandle) -> Vec<(String, String)> {
    let repo = std::path::Path::new(crate::SRC_TAURI).join("..");
    // eingebettete Lizenzen: build.rs von uf-app
    let dir = app.path().resource_dir().map(|d| d.join("licenses")).ok().filter(|d| d.is_dir()).unwrap_or_else(|| repo.join("licenses"));
    let read = |p: &std::path::Path| std::fs::read_to_string(p).ok().map(|s| s.trim_start_matches('\u{feff}').to_string());
    let mut v: Vec<(String, String)> = std::fs::read_dir(&dir)
        .map(|rd| rd.flatten().filter_map(|e| Some((e.file_name().to_string_lossy().to_string(), read(&e.path())?))).collect())
        .unwrap_or_default();
    mod embedded {
        include!(concat!(env!("OUT_DIR"), "/licenses.rs"));
    }
    let embedded = || embedded::LICENSES.iter().map(|(n, t)| (n.to_string(), t.trim_start_matches('\u{feff}').to_string()));
    // Handy (oder Ordner fehlt): die beim Bauen eingebetteten Lizenzen (build.rs)
    if v.is_empty() {
        v = embedded().collect();
    }
    // A8: die eigene Lizenz (AGPL-3.0) muss immer dabei sein – auch im installierten Programm ohne Repo
    if !v.iter().any(|(n, _)| n == "LICENSE-unforget.txt") {
        if let Some(e) = embedded().find(|(n, _)| n == "LICENSE-unforget.txt") {
            v.push(e);
        } else if let Some(t) = read(&repo.join("LICENSE")) {
            v.push(("LICENSE-unforget.txt".into(), t));
        }
    }
    // Unforget zuerst, dann Modelle/Bibliotheken, die lange Liste zuletzt
    let rank = |n: &str| if n == "LICENSE-unforget.txt" { 0 } else if n.starts_with("THIRD") { 2 } else { 1 };
    v.sort_by(|a, b| rank(&a.0).cmp(&rank(&b.0)).then(a.0.cmp(&b.0)));
    v
}

/// Grafikkarten fuer die Auswahl der Gesichtserkennung
#[uf_cmd::command]
pub async fn gpus() -> Vec<(i32, String)> {
    uf_core::faces::gpus()
}

/// Zum Entwickeln/Testen: Startbereich aus UNFORGET_VIEW (z. B. "people" oder "people:quiz")
#[uf_cmd::command]
pub fn dev_view(state: State<AppState>) -> Option<String> {
    // Handy/Emulator: keine Umgebungsvariablen – stattdessen <Datenordner>/dev-view.txt (nur zum Testen)
    std::env::var("UNFORGET_VIEW").ok().or_else(|| std::fs::read_to_string(state.data.join("dev-view.txt")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()))
}

/// Meldungen und Fehler der Oberflaeche ins Protokoll (uf_core::log, bereinigt)
#[uf_cmd::command]
pub fn ui_log(msg: String) {
    uf_core::uflog!("ui", "{msg}");
}

/// Datei im Explorer zeigen (markiert)
#[uf_cmd::command]
pub async fn show_in_folder(state: State<'_, AppState>, id: i64) -> R<()> {
    let p = library::asset_path(&state.db.conn().map_err(err)?, id).map_err(err)?;
    crate::platform::reveal(&p)
}

/// System oeffnen: "defaultapps" = Standard-Apps des Systems (Hinweis „Fotos immer mit Unforget öffnen?“),
/// 0.4.4 Vollbild für Videos am Handy (Systemleisten aus, Querformat-Video quer); sonst nichts zu tun
#[uf_cmd::command]
pub async fn video_fullscreen(app: AppHandle, on: bool, landscape: bool) -> R<()> {
    let _ = (&app, on, landscape);
    #[cfg(target_os = "android")]
    {
        let h = crate::MEDIA.get().ok_or("Plugin fehlt")?;
        return h.run_mobile_plugin::<serde_json::Value>("fullscreen", serde_json::json!({ "on": on, "landscape": landscape })).map(|_| ()).map_err(err);
    }
    #[allow(unreachable_code)]
    Ok(())
}

/// 1.2 P13 Fotos drucken am Handy: Android-Druckdienst (MediaPlugin.printPhotos, ein Auftrag, ein Foto je Seite).
/// ids = Fotos der Bibliothek (Original; nach „Platz schaffen“ vom PC/Server geholt), ext = Nummern aus „Öffnen mit“,
/// paths = Dateien dieses Handys (Dateien). PC und Browser drucken über die WebView (ui/js/print.js).
#[uf_cmd::command]
pub async fn print_photos(app: AppHandle, state: State<'_, AppState>, ids: Vec<i64>, ext: Vec<usize>, paths: Vec<String>, title: String) -> R<()> {
    let _ = (&app, &state, &ids, &ext, &paths, &title);
    #[cfg(target_os = "android")]
    {
        let mut files: Vec<String> = Vec::new();
        {
            let c = state.db.conn().map_err(err)?;
            for &id in &ids {
                let p = match library::asset_path(&c, id) {
                    Ok(p) if p.is_file() => p,
                    _ => match crate::space::fetch(&state.db, &state.data.join("cache"), id) {
                        Ok(Some(p)) => p,
                        _ => continue,
                    },
                };
                files.push(p.to_string_lossy().into_owned());
            }
        }
        files.extend(ext.iter().filter_map(|&n| crate::cmd::ext::path_of(n)).map(|p| p.to_string_lossy().into_owned()));
        files.extend(paths.into_iter().filter(|p| std::path::Path::new(p).is_file()));
        if files.is_empty() {
            return Err("Kein Foto zum Drucken gefunden".into());
        }
        let h = crate::MEDIA.get().ok_or("Plugin fehlt")?;
        return h.run_mobile_plugin::<serde_json::Value>("printPhotos", serde_json::json!({ "paths": files, "title": title })).map(|_| ()).map_err(err);
    }
    #[allow(unreachable_code)]
    Err("Drucken geht hier über die Ansicht".into())
}

/// 1.2 P13: von den gewählten nur die Fotos (Videos und Dokumente druckt Unforget nicht), Reihenfolge bleibt
#[uf_cmd::command]
pub async fn print_ids(state: State<'_, AppState>, ids: Vec<i64>) -> R<Vec<i64>> {
    let c = state.db.conn().map_err(err)?;
    let mut q = c.prepare_cached("SELECT kind FROM asset WHERE id=?").map_err(err)?;
    Ok(ids
        .into_iter()
        .filter(|&id| q.query_row([id], |r| r.get::<_, String>(0)).map(|k| k != "video" && k != "doc").unwrap_or(false))
        .collect())
}

/// Webadressen, die „open_system“ öffnen darf (nur https, keine Pfad-Tricks)
fn allowed_web(u: &str) -> bool {
    const PREFIX: [&str; 4] = [
        "https://www.mt-automation.at/unforget/",
        "https://skafuu.github.io/Unforget/",
        "https://github.com/SkaFUU/Unforget/",
        "https://skafuu.github.io/Unforget-Releases/",
    ];
    const EXACT: [&str; 4] = [
        "https://www.mt-automation.at/unforget",
        "https://www.mt-automation.at/impressum.html",
        "https://github.com/SkaFUU/Unforget",
        "https://www.openstreetmap.org/copyright",
    ];
    !u.contains("..") && (EXACT.contains(&u) || PREFIX.iter().any(|p| u.starts_with(p)))
}

#[cfg(test)]
mod web_tests {
    #[test]
    fn only_own_pages() {
        assert!(super::allowed_web("https://www.mt-automation.at/unforget/anleitung"));
        assert!(super::allowed_web("https://github.com/SkaFUU/Unforget"));
        assert!(super::allowed_web("https://www.openstreetmap.org/copyright"));
        assert!(!super::allowed_web("https://github.com/SkaFUU/Unforget-Intern"));
        assert!(!super::allowed_web("https://www.mt-automation.at/unforget/../x"));
        assert!(!super::allowed_web("https://example.com/"));
    }
}

/// "mailto:…" = Mail-App mit vorbereiteter Nachricht („Problem melden“ – gesendet wird nur vom Nutzer selbst)
#[uf_cmd::command]
pub async fn open_system(app: AppHandle, what: String) -> R<()> {
    let _ = &app;
    // erlaubt: Standard-Apps, Mail, eigene Webseite (A8: feste Adressen unter mt-automation.at/unforget/ – leiten auf die
    // jeweils aktuelle Seite weiter), Quellcode (AGPL §13) und die Namensnennung der Ortsnamen (OpenStreetMap, ODbL)
    if what != "defaultapps" && !what.starts_with("mailto:") && !allowed_web(&what) {
        return Err("nicht erlaubt".into());
    }
    #[cfg(target_os = "android")]
    {
        let h = crate::MEDIA.get().ok_or("Plugin fehlt")?;
        #[derive(serde::Serialize)]
        struct A {
            uri: String,
        }
        return if what == "defaultapps" {
            h.run_mobile_plugin::<serde_json::Value>("openDefaultApps", ()).map(|_| ()).map_err(err)
        } else {
            h.run_mobile_plugin::<serde_json::Value>("openUri", A { uri: what }).map(|_| ()).map_err(err)
        };
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let uri = if what == "defaultapps" { "ms-settings:defaultapps".to_string() } else { what };
        // rundll32 url.dll oeffnet die URI mit dem zustaendigen Programm (ohne Konsolenfenster, ohne Laengengrenze von cmd)
        return std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler"])
            .raw_arg(&uri)
            .creation_flags(0x0800_0000)
            .spawn()
            .map(|_| ())
            .map_err(err);
    }
    #[allow(unreachable_code)]
    Err("Auf diesem System nicht möglich".into())
}

/// Datei im Standardprogramm oeffnen (z. B. Video mit einem Codec, den die WebView nicht hat)
#[uf_cmd::command]
pub async fn open_external(state: State<'_, AppState>, id: i64) -> R<()> {
    let p = library::asset_path(&state.db.conn().map_err(err)?, id).map_err(err)?;
    crate::platform::open(&p)
}
