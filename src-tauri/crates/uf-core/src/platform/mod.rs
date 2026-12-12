//! Alles, was vom Betriebssystem abhaengt, an einer Stelle. Der restliche Kern ruft nur diese Funktionen auf
//! (ohne eigene `cfg`-Weichen). Windows: windows.rs; sonst (Android, Linux, macOS): other.rs mit einfachen
//! Ersatzwegen. Fuer Android kommt hier spaeter z. B. NNAPI statt DirectML und der Papierkorb von MediaStore hinzu.
use anyhow::Result;
use image::DynamicImage;
use std::path::Path;

#[cfg(windows)]
pub mod windows;
#[cfg(windows)]
use windows as os;

#[cfg(not(windows))]
mod other;
#[cfg(not(windows))]
use other as os;
/// Handy: Dekodierer des Systems einhaengen (Videos, HEIC) – die App setzt ihn beim Start
#[cfg(not(windows))]
pub use other::{set_system_decoder, SystemDecoder};

/// Gibt es eine System-Vorschau (shell_image)? Sonst dekodiert Unforget selbst.
pub const HAS_SHELL: bool = cfg!(windows);

/// Grafikkarten fuer die Auswahl (Nummer fuer gpu_provider, Name); leer = keine nutzbar
pub fn gpus() -> Vec<(i32, String)> {
    os::gpus()
}

/// ONNX-Sitzung auf Grafikkarte id umstellen (Windows: DirectML). Fehler = auf diesem System nicht moeglich.
pub fn gpu_provider(b: ort::session::builder::SessionBuilder, id: i32) -> Result<ort::session::builder::SessionBuilder> {
    os::gpu_provider(b, id)
}

/// M23: den aufrufenden Thread zur Hintergrundarbeit machen (Einlesen, Vorschauen, Gesichter, Bildinhalt, Kacheln),
/// damit Anfragen (Suche, Zeitleiste) auch bei voll ausgelasteten Kernen sofort Rechenzeit bekommen.
/// Linux/Android: nice 10 und niedrigste Ein-/Ausgabe-Stufe; beides erben dort alle Threads, die dieser Thread
/// danach startet (Thread-Pool, ONNX). Windows: „unter normal“ (gilt je Thread, Pool-Threads setzen es selbst).
pub fn background_thread() {
    #[cfg(unix)]
    unsafe {
        // unter Linux gilt die Prioritaet je Thread (who = Thread-Id)
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
            libc::setpriority(libc::PRIO_PROCESS, tid, 10);
            // ioprio_set(IOPRIO_WHO_PROCESS, tid, Klasse „best effort“ Stufe 7); Fehler (z. B. ohne Unterstuetzung) egal
            libc::syscall(libc::SYS_ioprio_set, 1, tid as libc::c_long, ((2 << 13) | 7) as libc::c_long);
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        {
            libc::setpriority(libc::PRIO_PROCESS, 0, 10);
        }
    }
    #[cfg(windows)]
    os::background_thread();
}

/// Gibt es an diesem Ort einen Papierkorb? (sonst wird nie unbemerkt endgueltig geloescht)
pub fn has_recycle_bin(p: &Path) -> bool {
    os::has_recycle_bin(p)
}

/// In den Papierkorb (nur aufrufen, wenn has_recycle_bin)
pub fn recycle(p: &Path) -> Result<()> {
    os::recycle(p)
}

/// Freier Platz im Ordner (Windows; sonst unbekannt)
pub fn free_space(dir: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        os::free_space(dir)
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        None
    }
}

/// Frei und gesamt (Bytes) des Laufwerks, auf dem der Ordner liegt (Speicheranzeige); None = unbekannt
pub fn disk_space(dir: &Path) -> Option<(u64, u64)> {
    #[cfg(windows)]
    {
        os::disk_space(dir)
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let p = dir.ancestors().find(|a| a.exists())?;
        let cs = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(cs.as_ptr(), &mut st) } != 0 {
            return None;
        }
        let f = st.f_frsize as u64;
        Some((st.f_bavail as u64 * f, st.f_blocks as u64 * f))
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = dir;
        None
    }
}

/// Umbenennen ohne Ueberschreiben (Fehler bei anderem Laufwerk, dann wird kopiert)
pub fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    os::rename_noreplace(from, to)
}

/// Vorschaubild ueber das System (Windows-Shell: wie im Explorer, auch Videos). Fehler = selbst dekodieren.
pub fn shell_image(path: &Path, box_px: u32) -> Result<DynamicImage> {
    os::shell_image(path, box_px)
}

/// Kleines Bild (Raster-Vorschau) ueber den Dekodierer des Systems, der schon beim Lesen verkleinert (Android:
/// ImageDecoder, mit EXIF-Drehung) – viel schneller als das ganze Foto zu dekodieren. None = nicht vorhanden.
pub fn system_thumb(path: &Path, box_px: u32) -> Option<Result<DynamicImage>> {
    #[cfg(windows)]
    {
        let _ = (path, box_px);
        None
    }
    #[cfg(not(windows))]
    {
        os::system_thumb(path, box_px)
    }
}

/// HEIC/AVIF ueber die Codecs des Systems (ohne Drehung aus dem Container). None = nicht vorhanden.
pub fn heif_image(path: &Path) -> Option<Result<DynamicImage>> {
    os::heif_image(path)
}

/// Akku/Netzteil (None = unbekannt)
pub fn power() -> Option<crate::schedule::Power> {
    os::power()
}

/// Netzlaufwerk (auch verbundenes Laufwerk wie Z:)?
pub fn is_remote_drive(p: &Path) -> bool {
    os::is_remote_drive(p)
}
