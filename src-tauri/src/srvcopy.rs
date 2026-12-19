//! 1.2.12 Kopieren (Strg+C) in der Server-Ansicht: Die Seite hat keine App-Rechte. Sie holt sich am Server einen
//! Einmal-Schlüssel für die markierten Fotos (Rechte wie beim Herunterladen) und ruft die Scheinadresse
//! https://unforget-app.invalid/kopieren?t=<schlüssel>&b=<ihre Adresse> auf. Die App fängt das ab, lädt die
//! Originale vom selben Server in einen eigenen Temp-Ordner und legt sie als Dateien in die Zwischenablage.
//! Fortschritt und Ergebnis gehen per window.__ufCopy({...}) zurück an die Seite; …/kopieren-stop bricht ab.
//! Temp-Ordner älter als ein Tag räumt der Start weg.

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tauri::Manager;

/// Nummer des laufenden Auftrags; ein neuer oder „Abbrechen“ zählt hoch, der alte hört dann auf
static JOB: AtomicU64 = AtomicU64::new(0);

pub fn root(app: &tauri::AppHandle) -> PathBuf {
    // Testinstanz: eigener Ordner, Zwischenablage bleibt unberührt (UNFORGET_TEST_COPYDIR)
    if let Some(d) = std::env::var_os("UNFORGET_TEST_COPYDIR") {
        return PathBuf::from(d);
    }
    std::env::temp_dir().join(format!("{}-kopien", app.config().identifier))
}

/// Beim Start: Kopien älter als ein Tag löschen (die Zwischenablage zeigt nach so langer Zeit kaum noch darauf)
pub fn cleanup(app: &tauri::AppHandle) {
    let dir = root(app);
    std::thread::spawn(move || {
        let Ok(rd) = std::fs::read_dir(&dir) else { return };
        for e in rd.flatten() {
            let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > Duration::from_secs(24 * 3600));
            if old {
                let _ = if e.path().is_dir() { std::fs::remove_dir_all(e.path()) } else { std::fs::remove_file(e.path()) };
            }
        }
    });
}

pub fn stop() {
    JOB.fetch_add(1, Ordering::SeqCst);
}

/// Antwort an die Seite (nur Zahlen und eigene Texte; die Seite übersetzt)
fn tell(app: &tauri::AppHandle, v: &Value) {
    if let Some(w) = app.get_webview(super::SRV) {
        let _ = w.eval(format!("window.__ufCopy && window.__ufCopy({v})"));
    }
}

/// Dateiname aus dem Server zulässig für Windows machen
fn safe_name(n: &str) -> String {
    let s: String = n.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let s = s.trim().trim_end_matches(['.', ' ']).to_string();
    let stem = s.split('.').next().unwrap_or_default().to_ascii_uppercase();
    const RES: &[&str] = &["CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9"];
    if s.is_empty() || RES.contains(&stem.as_str()) {
        format!("datei_{s}")
    } else {
        s
    }
}

/// Gleiche Namen (ohne Groß/klein) bekommen „ (2)“, „ (3)“ … vor der Endung
fn unique(name: &str, used: &mut std::collections::HashSet<String>) -> String {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let mut cand = name.to_string();
    let mut k = 2;
    while !used.insert(cand.to_lowercase()) {
        cand = format!("{stem} ({k}){ext}");
        k += 1;
    }
    cand
}

pub fn start(app: tauri::AppHandle, base: tauri::Url, ticket: String) {
    let me = JOB.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        let live = || JOB.load(Ordering::SeqCst) == me;
        match run(&app, &base, &ticket, &live) {
            Ok(Some((n, failed))) => tell(&app, &json!({ "state": "ok", "n": n, "failed": failed })),
            Ok(None) => tell(&app, &json!({ "state": "cancel" })),
            Err(e) => {
                uf_core::uflog!("fenster", "Server-Ansicht: Kopieren fehlgeschlagen: {e}");
                tell(&app, &json!({ "state": "err", "msg": e }));
            }
        }
    });
}

/// Some((kopiert, fehlgeschlagen)) oder None = abgebrochen
fn run(app: &tauri::AppHandle, base: &tauri::Url, ticket: &str, live: &dyn Fn() -> bool) -> Result<Option<(usize, usize)>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).timeout_connect(Some(Duration::from_secs(10))).timeout_recv_response(Some(Duration::from_secs(120))).build().into();
    let url = |i: Option<usize>| {
        let mut u = base.join("uf/ticket").map_err(|e| e.to_string())?;
        u.query_pairs_mut().append_pair("t", ticket);
        if let Some(i) = i {
            u.query_pairs_mut().append_pair("i", &i.to_string());
        }
        Ok::<_, String>(u.to_string())
    };
    let mut r = agent.get(&url(None)?).call().map_err(|e| format!("Server nicht erreichbar ({e})"))?;
    if r.status().as_u16() != 200 {
        return Err(r.body_mut().read_to_string().unwrap_or_default());
    }
    let list: Value = serde_json::from_str(&r.body_mut().read_to_string().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let files: Vec<(usize, String, u64)> = list["files"].as_array().map(|a| a.iter().map(|f| (f["i"].as_u64().unwrap_or(0) as usize, f["name"].as_str().unwrap_or("datei").to_string(), f["size"].as_u64().unwrap_or(0))).collect()).unwrap_or_default();
    let total = files.len();
    let total_bytes: u64 = files.iter().map(|f| f.2).sum();
    let dir = root(app).join(uf_core::db::now_ms().to_string());
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut used = std::collections::HashSet::new();
    let (mut paths, mut failed, mut bytes) = (Vec::new(), 0usize, 0u64);
    let mut last = Instant::now() - Duration::from_secs(1);
    let mut buf = vec![0u8; 256 * 1024];
    for (k, (i, name, _)) in files.iter().enumerate() {
        let dst = dir.join(unique(&safe_name(name), &mut used));
        let got = (|| -> Result<bool, String> {
            let r = agent.get(&url(Some(*i))?).config().timeout_recv_body(None).build().call().map_err(|e| e.to_string())?;
            if r.status().as_u16() != 200 {
                return Err(format!("HTTP {}", r.status().as_u16()));
            }
            let mut rd = r.into_body().into_reader();
            let mut f = std::fs::File::create(&dst).map_err(|e| e.to_string())?;
            loop {
                if !live() {
                    return Ok(false);
                }
                let n = rd.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                bytes += n as u64;
                if last.elapsed() >= Duration::from_millis(250) {
                    last = Instant::now();
                    tell(app, &json!({ "state": "run", "done": k, "total": total, "bytes": bytes, "totalBytes": total_bytes }));
                }
            }
            Ok(true)
        })();
        match got {
            Ok(true) => paths.push(dst.to_string_lossy().to_string()),
            Ok(false) => {
                let _ = std::fs::remove_dir_all(&dir);
                return Ok(None);
            }
            Err(e) => {
                uf_core::uflog!("fenster", "Server-Ansicht: Datei {} von {total} nicht geholt: {e}", k + 1);
                let _ = std::fs::remove_file(&dst);
                failed += 1;
            }
        }
    }
    if !live() {
        let _ = std::fs::remove_dir_all(&dir);
        return Ok(None);
    }
    if paths.is_empty() {
        let _ = std::fs::remove_dir_all(&dir);
        return Err("Keine Datei geholt".into());
    }
    if std::env::var_os("UNFORGET_TEST_COPYDIR").is_none() {
        uf_app::platform::clipboard_files(&paths)?;
    }
    uf_core::uflog!("fenster", "Server-Ansicht: {} Dateien in die Zwischenablage ({failed} fehlgeschlagen)", paths.len());
    Ok(Some((paths.len(), failed)))
}

/// Gehört die Adresse aus der Seite zum Server der Ansicht? (sonst holt die App nichts)
pub fn same_origin(page: &str, server: &tauri::Url) -> Option<tauri::Url> {
    let u: tauri::Url = page.parse().ok()?;
    (u.origin() == server.origin() && matches!(u.scheme(), "http" | "https")).then_some(u)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(safe_name("a/b:c?.jpg"), "a_b_c_.jpg");
        assert_eq!(safe_name("con.txt"), "datei_con.txt");
        assert_eq!(safe_name(" bild.jpg. "), "bild.jpg");
        let mut u = std::collections::HashSet::new();
        assert_eq!(unique("IMG.jpg", &mut u), "IMG.jpg");
        assert_eq!(unique("img.JPG", &mut u), "img (2).JPG");
        assert_eq!(unique("img.JPG", &mut u), "img (3).JPG");
        assert_eq!(unique("README", &mut u), "README");
        assert_eq!(unique("readme", &mut u), "readme (2)");
    }

    #[test]
    fn origin() {
        let s: tauri::Url = "http://192.0.2.5:8080/".parse().unwrap();
        assert!(same_origin("http://192.0.2.5:8080/sub/", &s).is_some());
        assert!(same_origin("http://192.0.2.6:8080/", &s).is_none());
        assert!(same_origin("https://192.0.2.5:8080/", &s).is_none());
    }
}
