// Alles, was in der App vom Betriebssystem abhaengt (Explorer, Standardprogramm, Zwischenablage, Teilen).
// Windows: Explorer bzw. PowerShell. Android (0.4): „Öffnen mit …“ und „Teilen“ ueber Intents (MediaPlugin.kt).
// Was ein Geraet nicht kann, bietet die Oberflaeche dort gar nicht erst an (caps); kommt es trotzdem an, ein klarer Fehler.
use std::path::Path;

/// Was dieses Geraet kann (die Oberflaeche blendet den Rest aus)
pub fn caps() -> serde_json::Value {
    serde_json::json!({
        "open": cfg!(windows) || cfg!(target_os = "android"),
        "reveal": cfg!(windows),
        "clipboard": cfg!(windows),
        "share": cfg!(target_os = "android"),
    })
}

/// Datei im Explorer markiert zeigen; Ordner oeffnen
pub fn reveal(p: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let r = if p.is_dir() {
            std::process::Command::new("explorer").arg(p).spawn()
        } else {
            std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", p.display())).spawn()
        };
        r.map(|_| ()).map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = p;
        Err("Auf diesem System nicht möglich".into())
    }
}

/// Datei im Standardprogramm oeffnen (Android: „Öffnen mit …“ mit Auswahl der App)
pub fn open(p: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        std::process::Command::new("explorer").arg(p).spawn().map(|_| ()).map_err(|e| e.to_string())
    }
    #[cfg(target_os = "android")]
    {
        let h = crate::MEDIA.get().ok_or("Plugin fehlt")?;
        h.run_mobile_plugin::<serde_json::Value>("openFile", serde_json::json!({ "path": p.to_string_lossy(), "title": "" })).map(|_| ())
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        let _ = p;
        Err("Auf diesem System nicht möglich".into())
    }
}

/// Dateien an andere Apps geben (Android: Teilen-Menue)
pub fn share(paths: &[String], title: &str) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let h = crate::MEDIA.get().ok_or("Plugin fehlt")?;
        h.run_mobile_plugin::<serde_json::Value>("shareFiles", serde_json::json!({ "paths": paths, "title": title })).map(|_| ())
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (paths, title);
        Err("Auf diesem System nicht möglich".into())
    }
}

/// Dateien in die Zwischenablage (wie Strg+C im Explorer). Blockiert kurz (eigener Prozess).
pub fn clipboard_files(paths: &[String]) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        // Liste ueber eine Datei (bei vielen Fotos waere die Befehlszeile bzw. Umgebungsvariable zu lang)
        let list = std::env::temp_dir().join(format!("unforget-clip-{}.txt", std::process::id()));
        std::fs::write(&list, paths.join("\n")).map_err(|e| e.to_string())?;
        let st = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Sta", "-Command", "Set-Clipboard -LiteralPath (Get-Content -LiteralPath $env:UF_LIST -Encoding UTF8)"])
            .env("UF_LIST", &list)
            .creation_flags(NO_WINDOW)
            .status();
        let _ = std::fs::remove_file(&list);
        match st {
            Ok(s) if s.success() => Ok(()),
            _ => Err("Kopieren in die Zwischenablage fehlgeschlagen".into()),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = paths;
        Err("Auf diesem System nicht möglich".into())
    }
}
