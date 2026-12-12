// „Problem melden“ (Einstellungen → Über): was mitgeht (Version, System, Geraet, letzte Protokollzeilen) und die
// Meldung als Datei. Gesendet wird nichts von selbst – nur ueber die Mail-App bzw. das Teilen-Menue des Nutzers.
use crate::{err, AppHandle, R};

#[derive(serde::Serialize)]
pub struct ReportInfo {
    version: String,
    system: String,
    device: String,
    lines: Vec<String>,
}

#[uf_cmd::command]
pub async fn report_info(app: AppHandle) -> R<ReportInfo> {
    let version = app.package_info().version.to_string();
    let (system, device) = system_info(&app);
    Ok(ReportInfo { version, system, device, lines: uf_core::log::tail(40) })
}

/// Meldung als Textdatei: PC an den gewaehlten Ort (path), Handy in den Cache (zum Teilen). Antwort: Pfad
#[uf_cmd::command]
pub async fn report_save(app: AppHandle, text: String, path: Option<String>) -> R<String> {
    let p = match path {
        Some(p) => std::path::PathBuf::from(p),
        None => app.path().app_cache_dir().map_err(err)?.join("unforget-problem.txt"),
    };
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    std::fs::write(&p, text).map_err(err)?;
    uf_core::uflog!("melden", "Meldung als Datei gespeichert");
    Ok(p.display().to_string())
}

/// Handy: Meldung als Datei ueber das Teilen-Menue (z. B. an die Mail-App), wenn sie fuer eine Mail zu lang ist
#[uf_cmd::command]
pub async fn report_share(app: AppHandle, text: String, title: String) -> R<()> {
    let p = report_save(app.clone(), text, None).await?;
    #[cfg(target_os = "android")]
    {
        let h = crate::MEDIA.get().ok_or("Plugin fehlt")?;
        return h.run_mobile_plugin::<serde_json::Value>("shareFiles", serde_json::json!({ "paths": [p], "title": title })).map(|_| ()).map_err(err);
    }
    #[allow(unreachable_code)]
    {
        let _ = (p, title);
        Err("Teilen gibt es hier nicht".into())
    }
}

/// (System, Geraet) – ohne Geraetenamen des Nutzers, nur Hersteller/Modell
fn system_info(app: &AppHandle) -> (String, String) {
    let _ = app;
    #[cfg(target_os = "android")]
    {
        #[derive(serde::Deserialize)]
        struct D {
            release: String,
            sdk: i32,
            maker: String,
            model: String,
        }
        if let Some(h) = crate::MEDIA.get() {
            if let Ok(d) = h.run_mobile_plugin::<D>("deviceInfo", ()) {
                return (format!("Android {} (API {})", d.release, d.sdk), format!("{} {}", d.maker, d.model));
            }
        }
        return ("Android".into(), "?".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let ver = std::process::Command::new("cmd")
            .args(["/c", "ver"])
            .creation_flags(0x0800_0000)
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Windows".into());
        return (format!("{ver} ({})", std::env::consts::ARCH), "PC".into());
    }
    #[allow(unreachable_code)]
    (format!("{} {}", std::env::consts::OS, std::env::consts::ARCH), "?".into())
}
