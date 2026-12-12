// „Öffnen mit → Unforget“: fremde Fotos, Videos und PDFs (z. B. aus WhatsApp, Downloads, dem Explorer) nur ansehen.
// Sie kommen nie in die Bibliothek. PC: Pfad als Startargument bzw. ueber die zweite Instanz (single-instance);
// Android: MainActivity kopiert die Datei in den Cache, MediaPlugin.takeOpened liefert die Pfade.
// Ausgeliefert ueber das uf-Protokoll: ext/<n> (Datei), extview/<n> (Bild fuer die Ansicht), extpage/<n>/<seite>.
use crate::R;
use parking_lot::Mutex;
use std::path::{Path, PathBuf};

/// angesehene fremde Dateien (Index = Nummer in der Adresse) und noch nicht gezeigte
static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static PENDING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

#[derive(serde::Serialize)]
pub struct ExtFile {
    id: usize,
    name: String,
    /// image | video | pdf
    kind: &'static str,
    pages: usize,
    size: u64,
}

pub fn kind_of(p: &Path) -> Option<&'static str> {
    let ext = p.extension()?.to_string_lossy().to_lowercase();
    match ext.as_str() {
        "pdf" => Some("pdf"),
        e if uf_core::meta::is_video_ext(e) => Some("video"),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "heic" | "heif" | "avif" | "tif" | "tiff" | "dng" => Some("image"),
        _ => None,
    }
}

/// Dateien aus den Startargumenten (PC) bzw. einer zweiten Instanz vormerken
#[cfg_attr(mobile, allow(dead_code))]
pub fn queue<I: IntoIterator<Item = String>>(args: I) -> bool {
    let mut any = false;
    for a in args {
        let p = PathBuf::from(a.trim_matches('"'));
        if p.is_file() && kind_of(&p).is_some() {
            PENDING.lock().push(p);
            any = true;
        }
    }
    any
}

pub fn path_of(n: usize) -> Option<PathBuf> {
    OPENED.lock().get(n).cloned()
}

/// Vorgemerkte fremde Dateien abholen (die Oberflaeche fragt beim Start und wenn das Fenster wieder nach vorn kommt)
#[uf_cmd::command]
pub async fn ext_take(app: crate::AppHandle) -> R<Vec<ExtFile>> {
    let _ = &app;
    #[cfg(target_os = "android")]
    if let Some(h) = crate::MEDIA.get() {
        #[derive(serde::Deserialize)]
        struct Out {
            paths: Vec<String>,
        }
        if let Ok(o) = h.run_mobile_plugin::<Out>("takeOpened", ()) {
            PENDING.lock().extend(o.paths.into_iter().map(PathBuf::from));
        }
    }
    let list: Vec<PathBuf> = std::mem::take(&mut *PENDING.lock());
    let mut out = Vec::new();
    for p in list {
        let Some(kind) = kind_of(&p) else { continue };
        let pages = if kind == "pdf" { uf_core::docs::pdf_pages(&p).unwrap_or(0) } else { 0 };
        let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let mut o = OPENED.lock();
        o.push(p);
        out.push(ExtFile { id: o.len() - 1, name, kind, pages, size });
    }
    Ok(out)
}
