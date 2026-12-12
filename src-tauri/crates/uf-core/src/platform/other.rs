// Ersatzwege ausserhalb von Windows (Android, Linux, macOS): vorsichtig, ohne Systemdienste.
use anyhow::{anyhow, Result};
use image::DynamicImage;
use std::path::Path;

pub fn gpus() -> Vec<(i32, String)> {
    vec![]
}

pub fn gpu_provider(_b: ort::session::builder::SessionBuilder, _id: i32) -> Result<ort::session::builder::SessionBuilder> {
    Err(anyhow!("Grafikkarte wird auf diesem System nicht unterstützt"))
}

/// Ohne bekannten Papierkorb: nein (dann fragt die Oberflaeche, ob behalten oder loeschen)
pub fn has_recycle_bin(_p: &Path) -> bool {
    false
}

pub fn recycle(_p: &Path) -> Result<()> {
    Err(anyhow!("kein Papierkorb"))
}

/// hard_link schlaegt fehl, wenn das Ziel existiert -> danach das alte entfernen.
/// Android (geteilter Speicher, FUSE) kennt keine harten Links: dann pruefen und normal umbenennen.
pub fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::hard_link(from, to) {
        Ok(()) => std::fs::remove_file(from),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e),
        Err(_) => {
            if to.symlink_metadata().is_ok() {
                return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "Ziel existiert schon"));
            }
            std::fs::rename(from, to)
        }
    }
}

/// Dekodierer des Systems (Android: Standbild aus Videos, HEIC/AVIF), von der App gesetzt:
/// (Quelle, Ziel-JPEG, groesste Seite) -> Ergebnis
pub type SystemDecoder = Box<dyn Fn(&Path, &Path, u32) -> std::result::Result<(), String> + Send + Sync>;
static DECODER: std::sync::OnceLock<SystemDecoder> = std::sync::OnceLock::new();

pub fn set_system_decoder(f: SystemDecoder) {
    let _ = DECODER.set(f);
}

fn system_decode(path: &Path, box_px: u32) -> Option<Result<DynamicImage>> {
    let dst = std::env::temp_dir().join(format!("uf-sys-{}-{:?}.jpg", std::process::id(), std::thread::current().id()).replace(['(', ')', ' '], ""));
    let r = match DECODER.get() {
        Some(f) => f(path, &dst, box_px).map_err(|e| anyhow!("{e}")),
        // Linux (Server-Edition): Programme des Systems, wenn installiert (ffmpeg, libheif)
        None if cfg!(target_os = "linux") => linux_decode(path, &dst, box_px)?,
        None => return None,
    };
    let r = r.and_then(|_| Ok(image::open(&dst)?));
    let _ = std::fs::remove_file(&dst);
    Some(r)
}

/// Linux: Standbild aus Videos mit ffmpeg (dreht nach den Metadaten), HEIC/AVIF mit heif-convert (libheif).
/// None = kein passendes Programm installiert.
fn linux_decode(path: &Path, dst: &Path, box_px: u32) -> Option<Result<()>> {
    use std::process::{Command, Stdio};
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let ok = |r: std::io::Result<std::process::ExitStatus>| -> Result<()> {
        match r {
            Ok(s) if s.success() && dst.is_file() => Ok(()),
            Ok(_) => Err(anyhow!("Datei nicht lesbar")),
            Err(e) => Err(anyhow!("{e}")),
        }
    };
    let run = |prog: &str, args: &[&std::ffi::OsStr]| Command::new(prog).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    if crate::meta::is_video_ext(&ext) {
        if run("ffmpeg", &["-version".as_ref()]).is_err() {
            return None;
        }
        let scale = format!("scale='min({box_px},iw)':'min({box_px},ih)':force_original_aspect_ratio=decrease");
        let _ = std::fs::remove_file(dst);
        // ein Bild nach etwa einer Sekunde (der Anfang ist oft schwarz), bei kurzen Videos das erste
        for ss in ["1", "0"] {
            let r = run("ffmpeg", &["-v".as_ref(), "error".as_ref(), "-y".as_ref(), "-ss".as_ref(), ss.as_ref(), "-i".as_ref(), path.as_os_str(), "-frames:v".as_ref(), "1".as_ref(), "-vf".as_ref(), scale.as_ref(), "-q:v".as_ref(), "3".as_ref(), dst.as_os_str()]);
            if ok(r).is_ok() {
                return Some(Ok(()));
            }
        }
        return Some(Err(anyhow!("kein Bild im Video")));
    }
    if matches!(ext.as_str(), "heic" | "heif" | "avif") {
        if run("heif-convert", &["--version".as_ref()]).is_err() {
            return None;
        }
        let _ = std::fs::remove_file(dst);
        return Some(ok(run("heif-convert", &["-q".as_ref(), "90".as_ref(), path.as_os_str(), dst.as_os_str()])));
    }
    None
}

/// Vorschau ueber das System: Videos (Standbild), sonst nichts (Bilder dekodiert Unforget selbst)
pub fn shell_image(path: &Path, box_px: u32) -> Result<DynamicImage> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if crate::meta::is_video_ext(&ext) {
        if let Some(r) = system_decode(path, box_px.max(640)) {
            return r;
        }
    }
    Err(anyhow!("keine System-Vorschau auf dieser Plattform"))
}

/// Raster-Vorschau grosser Kamerabilder (JPEG/HEIC/AVIF) ueber den Dekodierer des Systems (verkleinert beim Lesen)
pub fn system_thumb(path: &Path, box_px: u32) -> Option<Result<DynamicImage>> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    // JPEG dekodiert der Kern selbst verkleinert (thumbs::jpeg_small) – das ist parallel schneller als ueber JNI
    if !matches!(ext.as_str(), "heic" | "heif" | "avif") {
        return None;
    }
    system_decode(path, box_px)
}

/// HEIC/AVIF ueber den Dekodierer des Systems (Android 9+), sonst nicht vorhanden
pub fn heif_image(path: &Path) -> Option<Result<DynamicImage>> {
    system_decode(path, 4096)
}

pub fn power() -> Option<crate::schedule::Power> {
    None
}

pub fn is_remote_drive(_p: &Path) -> bool {
    false
}
