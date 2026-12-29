// „Öffnen mit → Unforget“: fremde Fotos, Videos und PDFs (z. B. aus WhatsApp, Downloads, dem Explorer) nur ansehen.
// Sie kommen nie in die Bibliothek. PC: Pfad als Startargument bzw. ueber die zweite Instanz (single-instance);
// Android: MainActivity kopiert die Datei in den Cache, MediaPlugin.takeOpened liefert die Pfade.
// Ausgeliefert ueber das uf-Protokoll: ext/<n> (Datei), extview/<n> (Bild fuer die Ansicht), extpage/<n>/<seite>,
// extthumb/<n> (Vorschaubild fuer die Bildleiste).
// 1.2.13: wie die Fotoanzeige von Windows im Ordner weiterblaettern (ext_dir meldet die Fotos und Videos daneben an),
// Drehen, Papierkorb, Kopieren, Im Explorer zeigen und Info – alles ueber die Nummer, nie ueber einen Pfad der Oberflaeche.
use crate::*;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// angesehene fremde Dateien (Index = Nummer in der Adresse) und noch nicht gezeigte
#[derive(Default)]
struct Reg {
    list: Vec<PathBuf>,
    idx: HashMap<PathBuf, usize>,
}
static OPENED: LazyLock<Mutex<Reg>> = LazyLock::new(Default::default);
static PENDING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Nummer einer Datei (dieselbe Datei behaelt ihre Nummer)
fn register(p: PathBuf) -> usize {
    let mut r = OPENED.lock();
    if let Some(&n) = r.idx.get(&p) {
        return n;
    }
    r.list.push(p.clone());
    let n = r.list.len() - 1;
    r.idx.insert(p, n);
    n
}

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
        // 1.4: Dokumente zeigt die Oberfläche mit OpenDocument.core (ui/js/docview.js, gleiche Liste)
        "doc" | "docx" | "docm" | "odt" | "rtf" | "xls" | "xlsx" | "xlsm" | "ods" | "ppt" | "pptx" | "pptm" | "odp" | "odg" => Some("office"),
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
    OPENED.lock().list.get(n).cloned()
}

fn opened(id: usize) -> R<PathBuf> {
    path_of(id).ok_or_else(|| "Datei nicht gefunden".to_string())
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
        out.push(ExtFile { id: register(p), name, kind, pages, size });
    }
    Ok(out)
}

#[derive(serde::Serialize)]
pub struct DirFile {
    id: usize,
    name: String,
    kind: &'static str,
    size: u64,
    mtime: i64,
}

/// Fotos und Videos im Ordner der geoeffneten Datei (zum Weiterblaettern; sortiert die Oberflaeche wie der Explorer).
/// bin: das Laufwerk hat einen Papierkorb (sonst loescht Entf endgueltig – die Oberflaeche sagt es vorher).
#[uf_cmd::command]
pub async fn ext_dir(id: usize) -> R<Value> {
    let p = opened(id)?;
    crate::async_runtime::spawn_blocking(move || -> R<Value> {
        let dir = p.parent().ok_or("Ordner nicht gefunden.")?.to_path_buf();
        let rd = std::fs::read_dir(&dir).map_err(err)?;
        let mut items = Vec::new();
        for e in rd.flatten() {
            let path = e.path();
            // PDFs nicht: blaettern nur durch Bilder und Videos wie die Fotoanzeige
            let Some(kind) = kind_of(&path).filter(|k| *k != "pdf" && *k != "office") else { continue };
            // Windows: die Angaben kommen schon mit der Liste (kein eigener Zugriff je Datei, wichtig am Netzlaufwerk)
            let Ok(md) = e.metadata() else { continue };
            if !md.is_file() {
                continue;
            }
            let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0);
            let name = e.file_name().to_string_lossy().to_string();
            items.push(DirFile { id: register(path), name, kind, size: md.len(), mtime });
        }
        Ok(serde_json::json!({ "items": items, "bin": uf_core::fsops::has_recycle_bin(&dir) }))
    })
    .await
    .map_err(err)?
}

/// Angaben fuer „Info“ (EXIF direkt aus der Datei, ohne Bibliothek)
#[uf_cmd::command]
pub async fn ext_info(app: AppHandle, id: usize) -> R<Value> {
    let p = opened(id)?;
    let db = app.state::<AppState>().db.clone();
    crate::async_runtime::spawn_blocking(move || -> R<Value> {
        let md = std::fs::metadata(&p).map_err(err)?;
        let video = kind_of(&p) == Some("video");
        let m = uf_core::meta::read(&p, video);
        let (mut w, mut h) = (m.width, m.height);
        if !video && (w.is_none() || h.is_none()) {
            if let Ok((a, b)) = uf_core::image::ImageReader::open(&p).and_then(|r| r.with_guessed_format()).map_err(anyhow::Error::from).and_then(|r| Ok(r.into_dimensions()?)) {
                (w, h) = (Some(a as i64), Some(b as i64));
            }
        }
        // hochkant gedreht (EXIF 5–8): Breite und Hoehe wie angezeigt
        if matches!(m.orient, Some(5..=8)) {
            (w, h) = (h, w);
        }
        let place = match (m.lat, m.lon) {
            (Some(la), Some(lo)) => db.conn().ok().and_then(|c| uf_core::albums::geo_names(&c).ok()).and_then(|g| g.get(la, lo)),
            _ => None,
        };
        let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64);
        // Hersteller steht oft schon im Modell („Canon EOS 5D“): dann nur das Modell
        let camera = match (m.make.as_deref(), m.model.as_deref()) {
            (Some(a), Some(b)) if b.to_lowercase().starts_with(&a.to_lowercase()) => b.to_string(),
            (a, b) => [a, b].into_iter().flatten().collect::<Vec<_>>().join(" "),
        };
        Ok(serde_json::json!({
            "name": p.file_name().map(|n| n.to_string_lossy().to_string()),
            "folder": p.parent().map(|d| d.to_string_lossy().to_string()),
            "size": md.len(), "mtime": mtime, "taken": m.meta_date,
            "camera": camera,
            "w": w, "h": h, "duration_ms": m.duration_ms, "lat": m.lat, "lon": m.lon, "place": place,
        }))
    })
    .await
    .map_err(err)?
}

/// 90° drehen, verlustfrei wie in der Bibliothek. Gehoert die Datei zur Bibliothek, dreht die Bibliothek sie (Sicherung,
/// Vorschaubilder); sonst direkt in der Datei (Aenderungsdatum wird neu – wie bei der Fotoanzeige).
#[uf_cmd::command]
pub async fn ext_rotate(app: AppHandle, id: usize, cw: bool) -> R<Option<i64>> {
    let p = opened(id)?;
    let asset = { let db = app.state::<AppState>().db.clone(); let q = p.clone(); crate::async_runtime::spawn_blocking(move || db.conn().ok().and_then(|c| uf_core::fileman::asset_at(&c, &q))).await.map_err(err)? };
    if let Some(a) = asset {
        uf_core::uflog!("bearbeiten", "Öffnen mit: Foto {a} drehen {}", if cw { "rechts" } else { "links" });
        // Nummer zurueck: die Oberflaeche laedt die Kachel neu (sonst bleibt das alte Vorschaubild im Zwischenspeicher)
        crate::cmd::files::edit_job(&app, move |db, cache| uf_core::edit::rotate(&mut db.conn()?, cache, a, cw)).await?;
        return Ok(Some(a));
    }
    uf_core::uflog!("bearbeiten", "Öffnen mit: drehen {}", if cw { "rechts" } else { "links" });
    crate::async_runtime::spawn_blocking(move || -> anyhow::Result<()> {
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let ch = uf_core::edit::rotate_change(&p, &ext, cw)?;
        uf_core::orient::apply(&p, ch)
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    Ok(None)
}

/// Hat das Laufwerk dieser Datei einen Papierkorb? (für die Frage vor dem Löschen – je Datei, nicht je Ordner)
#[uf_cmd::command]
pub async fn ext_bin(id: usize) -> R<bool> {
    let p = opened(id)?;
    crate::async_runtime::spawn_blocking(move || uf_core::fsops::has_recycle_bin(&p)).await.map_err(err)
}

/// In den Papierkorb des Systems (Laufwerk ohne Papierkorb, z. B. Netzlaufwerk: endgueltig – die Oberflaeche fragt
/// vorher entsprechend)
#[uf_cmd::command]
pub async fn ext_trash(id: usize) -> R<bool> {
    let p = opened(id)?;
    // true = im Papierkorb, false = endgültig gelöscht (Laufwerk ohne Papierkorb) – der Hinweis richtet sich danach
    crate::async_runtime::spawn_blocking(move || -> anyhow::Result<bool> {
        uf_core::uflog!("dateien", "Öffnen mit: löschen");
        let r = uf_core::fsops::remove_original(&p, uf_core::fsops::NoTrash::Delete)?;
        Ok(r == uf_core::fsops::Removed::Trash)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// Datei in die Zwischenablage (Einfuegen im Explorer). Test: UNFORGET_TEST_COPYDIR bekommt die Liste statt der Ablage.
#[uf_cmd::command]
pub async fn ext_copy(id: usize) -> R<()> {
    let p = opened(id)?.to_string_lossy().to_string();
    if let Some(d) = std::env::var_os("UNFORGET_TEST_COPYDIR") {
        return std::fs::write(Path::new(&d).join("ext-clipboard.txt"), p).map_err(err);
    }
    crate::async_runtime::spawn_blocking(move || crate::platform::clipboard_files(&[p])).await.map_err(err)?
}

#[uf_cmd::command]
pub async fn ext_reveal(id: usize) -> R<()> {
    crate::platform::reveal(&opened(id)?)
}

/// Vorschaubild fuer die Bildleiste (Cache wie in „Dateien“)
pub fn thumb(cache: &uf_core::thumbs::Cache, id: usize) -> anyhow::Result<PathBuf> {
    let p = path_of(id).ok_or_else(|| anyhow::anyhow!("Datei nicht gefunden"))?;
    let md = std::fs::metadata(&p)?;
    uf_core::fileman::path_thumb(cache, &p, &md)
}
