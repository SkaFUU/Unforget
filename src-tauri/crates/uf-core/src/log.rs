// Protokoll im Datenordner (unforget.log, dazu unforget.log.1): Version, Ablaeufe, Fehler, Abstuerze – fuer
// „Problem melden“. Hoechstens 2 × 512 KB. Bleibt auf dem Geraet; gesendet wird nur, was der Nutzer selbst verschickt.
// Keine Dateinamen, Pfade, Namen von Personen/Alben/Geraeten oder Koordinaten: clean() ersetzt sie durch Platzhalter,
// Aufrufer schreiben Nummern (Foto 123) statt Namen.
use parking_lot::Mutex;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const FILE: &str = "unforget.log";
pub const MAX: u64 = 512 * 1024;

struct Log {
    path: PathBuf,
    file: Option<File>,
    size: u64,
}
static LOG: Mutex<Option<Log>> = Mutex::new(None);

/// Protokoll im Ordner dir beginnen (einmal beim Start); Kopfzeile mit Version und System
pub fn init(dir: &Path, version: &str) {
    let path = dir.join(FILE);
    let _ = fs::create_dir_all(dir);
    let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let file = OpenOptions::new().create(true).append(true).open(&path).ok();
    *LOG.lock() = Some(Log { path, file, size });
    line("start", &format!("Unforget {version} · {} {} · {}", std::env::consts::OS, std::env::consts::ARCH, if cfg!(debug_assertions) { "debug" } else { "release" }));
    panic_hook();
}

/// eine Zeile: „2026-11-13 16:05:12 [art] text“ (Text wird bereinigt)
pub fn line(kind: &str, text: &str) {
    let mut g = LOG.lock();
    let Some(l) = g.as_mut() else { return };
    let row = format!("{} [{kind}] {}\n", stamp(), clean(text));
    if l.size + row.len() as u64 > MAX {
        // voll: alte Haelfte nach .1, neu beginnen (zusammen hoechstens 2 × MAX)
        l.file = None;
        let old = l.path.with_extension("log.1");
        let _ = fs::remove_file(&old);
        let _ = fs::rename(&l.path, &old);
        l.file = OpenOptions::new().create(true).append(true).open(&l.path).ok();
        l.size = 0;
    }
    if let Some(f) = l.file.as_mut() {
        if f.write_all(row.as_bytes()).is_ok() {
            l.size += row.len() as u64;
        }
    }
}

/// die letzten n Zeilen (fuer „Problem melden“), aeltere Datei eingeschlossen
pub fn tail(n: usize) -> Vec<String> {
    let Some(path) = LOG.lock().as_ref().map(|l| l.path.clone()) else { return Vec::new() };
    let mut all = String::new();
    if let Ok(s) = fs::read_to_string(path.with_extension("log.1")) {
        all.push_str(&s);
    }
    if let Ok(s) = fs::read_to_string(&path) {
        all.push_str(&s);
    }
    let v: Vec<String> = all.lines().map(str::to_string).collect();
    v[v.len().saturating_sub(n)..].to_vec()
}

/// Abstuerze (panic) mit Ort im Quelltext ins Protokoll, danach wie gewohnt
fn panic_hook() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let msg = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
            let at = info.location().map(|l| format!("{}:{}", l.file().replace('\\', "/").rsplit("/src/").next().unwrap_or(""), l.line())).unwrap_or_default();
            let thread = std::thread::current().name().unwrap_or("?").to_string();
            // try_lock: kein Haenger, falls der Absturz beim Schreiben selbst passiert
            if LOG.try_lock().is_some() {
                line("absturz", &format!("{msg} (bei {at}, Faden {thread})"));
            }
            prev(info);
        }));
    });
}

fn stamp() -> String {
    // Ortszeit waere nett, braucht aber eine Zeitzonen-Bibliothek; UTC genuegt und ist eindeutig
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let (d, t) = (s.div_euclid(86400), s.rem_euclid(86400));
    let (y, m, dd) = civil(d);
    format!("{y:04}-{m:02}-{dd:02} {:02}:{:02}:{:02}Z", t / 3600, t % 3600 / 60, t % 60)
}
/// Tage seit 1970 -> Datum (Howard Hinnant)
fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

/// Pfade, Dateinamen, Namen in Anfuehrungszeichen, Mailadressen, Adressen im Netz und Koordinaten entfernen
pub fn clean(s: &str) -> String {
    static RE: OnceLock<Vec<(regex::Regex, &'static str)>> = OnceLock::new();
    let re = RE.get_or_init(|| {
        [
            // Namen in Anfuehrungszeichen („Anna“, "Urlaub", 'Handy')
            (r#"„[^“”"]*[“”"]|“[^”"]*”|"[^"\n]*"|'[^'\n]{2,}'|»[^«]*«"#, "<Name>"),
            // Windows-Pfade (C:\…, \\Server\…) und Unix-Pfade mit mindestens zwei Teilen
            (r#"(?i)\b[a-z]:[\\/][^\s,;:()\[\]"']*"#, "<Pfad>"),
            (r#"\\\\[^\s,;:()\[\]"']+"#, "<Pfad>"),
            (r#"(?:^|[\s(=])(/[^\s/,;:()\[\]"']+){2,}/?"#, " <Pfad>"),
            // Adressen im Netz und Mail
            (r#"(?i)\b(?:https?|ftp|content|file)://\S+"#, "<Adresse>"),
            (r#"(?i)[\w.+-]+@[\w-]+\.[\w.-]+"#, "<Mail>"),
            // IP-Adressen (Abgleich im WLAN)
            (r#"\b\d{1,3}(?:\.\d{1,3}){3}(?::\d+)?\b"#, "<IP>"),
            // Koordinaten (48.20123, 16.37…)
            (r#"-?\d{1,3}\.\d{3,}\s*[,;/ ]\s*-?\d{1,3}\.\d{3,}"#, "<Ort>"),
            // Dateinamen mit Endung
            (r#"(?i)\b[^\s\\/:*?"<>|]+\.(?:jpe?g|png|gif|webp|bmp|heic|heif|avif|tiff?|dng|cr2|nef|arw|mp4|mov|m4v|3gp|mkv|webm|avi|pdf|docx?|xlsx?|odt|ods|txt|csv|zip|db)\b"#, "<Datei>"),
        ]
        .into_iter()
        .map(|(p, r)| (regex::Regex::new(p).unwrap(), r))
        .collect()
    });
    let mut out = s.replace(['\r', '\n'], " ");
    for (r, rep) in re {
        out = r.replace_all(&out, *rep).into_owned();
    }
    if out.chars().count() > 400 {
        out = out.chars().take(400).collect::<String>() + " …";
    }
    out
}

/// ins Protokoll (und zum Entwickeln auch in die Konsole)
#[macro_export]
macro_rules! uflog {
    ($kind:expr, $($t:tt)*) => {{
        let s = format!($($t)*);
        if cfg!(debug_assertions) {
            eprintln!("[{}] {}", $kind, s);
        }
        $crate::log::line($kind, &s);
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_paths_names_or_places() {
        let samples = [
            r"Datei nicht gefunden: C:\Users\anna\Bilder\Urlaub Rom\IMG_1234.JPG",
            r"Fehler bei \\nas\fotos\2024\P1010203.heic",
            "kann /storage/emulated/0/DCIM/Camera/PXL_20240101_123456.jpg nicht lesen",
            "Person „Anna Muster“ umbenannt in „Oma“",
            "Album \"Sommer in Kärnten\" geteilt mit Gerät 'Annas Handy'",
            "Standort 47.26912, 11.39301 nicht gefunden",
            "Mail an max.muster@mail.test, Server http://192.168.1.20:47833/sync",
            "Rechnung Musterwerk.pdf gelesen",
            "content://com.whatsapp.provider/media/123",
        ];
        for s in samples {
            let c = clean(s);
            for bad in ["anna", "Anna", "Urlaub", "IMG_1234", "nas", "DCIM", "PXL_", "Oma", "Kärnten", "Annas", "47.26", "max.muster", "192.168", "Musterwerk", "whatsapp", "Users", "fotos"] {
                assert!(!c.contains(bad), "{bad:?} steht noch in {c:?} (aus {s:?})");
            }
        }
        assert_eq!(clean("Foto 123 gedreht in 0,4 s"), "Foto 123 gedreht in 0,4 s");
    }

    #[test]
    fn rotates_at_max() {
        let dir = std::env::temp_dir().join(format!("uf-log-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        init(&dir, "test");
        for i in 0..20000 {
            line("test", &format!("Zeile {i} mit etwas Text, damit es schneller voll wird – Foto {i}"));
        }
        let a = fs::metadata(dir.join(FILE)).unwrap().len();
        let b = fs::metadata(dir.join("unforget.log.1")).unwrap().len();
        assert!(a <= MAX && b <= MAX, "{a} / {b}");
        // gleichzeitig laufende Tests schreiben ins selbe Protokoll: deren Zeilen nicht mitzählen
        assert!(tail(50).iter().filter(|l| l.contains("[test]")).last().unwrap().contains("Zeile 19999"));
        line("test", r"C:\Users\x\geheim\IMG_1.jpg");
        let all = fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(!all.contains("geheim") && !all.contains("IMG_1"));
        *LOG.lock() = None;
        let _ = fs::remove_dir_all(&dir);
    }
}
