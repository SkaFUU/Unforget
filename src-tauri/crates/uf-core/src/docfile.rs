// Word- und OpenDocument-Texte (docx, odt) aus „Dateien“ bearbeiten: sicher zurückschreiben.
// Den neuen Inhalt baut die Oberfläche (ui/js/docworker.js) und öffnet ihn dort zur Probe. Hier: Konfliktprüfung wie bei
// Textdateien, vor dem Ersetzen den bisherigen Inhalt sichern, dann über eine Hilfsdatei ersetzen (textfile.rs).
// Sicherung: je Datei eine Fassung im Datenordner von Unforget – immer der Stand vor der ersten Bearbeitung, solange die
// Datei nur in Unforget geändert wird. Hat ein anderes Programm sie geändert, beginnt beim nächsten Speichern eine neue
// Sicherung. „Original wiederherstellen“ tauscht: danach liegt die bearbeitete Fassung in der Sicherung.
use crate::textfile::{self, Saved};
use anyhow::{anyhow, bail, ensure, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// größte Datei zum Bearbeiten (als base64 passt sie noch in eine Anfrage an den Server)
pub const MAX: u64 = 30 * 1024 * 1024;
const KEEP: Duration = Duration::from_secs(30 * 86400);
const CAP: u64 = 500 << 20;

pub type Stamp = (u64, i64);

/// Dateityp, der bearbeitet werden kann, und Inhalt, der dazu passt (ZIP; docx mit Passwort: OLE-Behälter)
pub fn check(name: &str, bytes: &[u8]) -> Result<()> {
    let ext = name.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default();
    ensure!(matches!(ext.as_str(), "docx" | "odt"), "Diese Datei kann hier nicht bearbeitet werden.");
    ensure!(bytes.len() as u64 <= MAX, "Zu groß zum Bearbeiten – bitte mit „Öffnen mit …“ öffnen.");
    ensure!(bytes.starts_with(b"PK\x03\x04") || (ext == "docx" && bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0])), "Der neue Inhalt ist kein gültiges Dokument – nichts gespeichert.");
    Ok(())
}

#[derive(Serialize, Deserialize, Default, Clone, Copy)]
struct Meta {
    /// Stand der Datei nach dem letzten Speichern in Unforget; None = noch nicht fertig gespeichert
    saved: Option<Stamp>,
    /// die Sicherung ist die bearbeitete Fassung (das Original liegt gerade in der Datei)
    edited: bool,
}

/// Sicherungen im Datenordner
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(data: &Path) -> Self {
        Store { dir: data.join("docsicherung") }
    }
    fn file(&self, key: &str, ext: &str) -> PathBuf {
        self.dir.join(format!("{}.{ext}", &blake3::hash(key.as_bytes()).to_hex()[..32]))
    }
    fn meta(&self, key: &str) -> Option<Meta> {
        serde_json::from_slice(&fs::read(self.file(key, "json")).ok()?).ok()
    }
    fn set_meta(&self, key: &str, m: Meta) -> Result<()> {
        textfile::write_replace(&self.file(key, "json"), &serde_json::to_vec(&m)?)
    }
    /// gültige Sicherung zum Stand der Datei: "orig", "edited" oder "" (keine)
    pub fn state(&self, key: &str, cur: Stamp) -> &'static str {
        match self.meta(key) {
            Some(m) if m.saved == Some(cur) && self.file(key, "bin").is_file() => if m.edited { "edited" } else { "orig" },
            _ => "",
        }
    }
    /// vor dem Ersetzen: bisherigen Inhalt sichern, außer das Original liegt schon da
    pub fn keep(&self, key: &str, cur: &[u8], stamp: Stamp) -> Result<()> {
        if self.state(key, stamp) == "orig" {
            return Ok(());
        }
        fs::create_dir_all(&self.dir).map_err(|e| no_backup(e.into()))?;
        textfile::write_replace(&self.file(key, "bin"), cur).map_err(no_backup)?;
        self.set_meta(key, Meta::default()).map_err(no_backup)
    }
    /// nach dem Ersetzen: neuen Stand merken
    pub fn done(&self, key: &str, stamp: Stamp) -> Result<()> {
        self.set_meta(key, Meta { saved: Some(stamp), edited: false })?;
        self.trim(key);
        Ok(())
    }
    /// Wiederherstellen, Schritt 1: Inhalt der Sicherung; der jetzige Inhalt liegt danach daneben bereit
    pub fn swap_out(&self, key: &str, cur: &[u8], stamp: Stamp) -> Result<Vec<u8>> {
        ensure!(!self.state(key, stamp).is_empty(), "Keine Sicherung zu dieser Fassung vorhanden.");
        let old = fs::read(self.file(key, "bin")).map_err(|e| anyhow::Error::from(e).context("Die Sicherung lässt sich nicht lesen. Nichts geändert."))?;
        textfile::write_replace(&self.file(key, "neu"), cur).map_err(no_backup)?;
        Ok(old)
    }
    /// Wiederherstellen, Schritt 2 (Datei ist ersetzt): Fassungen tauschen
    pub fn swap_done(&self, key: &str, stamp: Stamp) -> Result<()> {
        let edited = self.meta(key).map(|m| m.edited).unwrap_or(false);
        fs::rename(self.file(key, "neu"), self.file(key, "bin"))?;
        self.set_meta(key, Meta { saved: Some(stamp), edited: !edited })
    }
    /// alte Sicherungen weg: nach 30 Tagen, darüber hinaus die ältesten über 500 MB (nie die von key)
    fn trim(&self, key: &str) {
        let now = SystemTime::now();
        let own = self.file(key, "bin");
        let mut v: Vec<(SystemTime, u64, PathBuf)> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let (m, p) = (e.metadata().ok()?, e.path());
                (m.is_file() && p.extension().map(|x| x != "json").unwrap_or(false)).then_some((m.modified().ok()?, m.len(), p))
            })
            .collect();
        v.sort_by(|a, b| b.0.cmp(&a.0));
        let mut sum = 0;
        for (t, len, p) in v {
            let part = p.extension().map(|x| x == "part").unwrap_or(false);
            let limit = if part { Duration::from_secs(86400) } else { KEEP };
            sum += len;
            if p != own && (sum > CAP || now.duration_since(t).map(|d| d > limit).unwrap_or(false)) {
                let _ = fs::remove_file(&p);
                if !part {
                    let _ = fs::remove_file(p.with_extension("json"));
                }
            }
        }
    }
    /// Inhalt in Stücken annehmen (vom Handy bzw. PC). Antwort: der ganze Inhalt, sobald er vollständig ist und die
    /// Prüfsumme stimmt.
    pub fn stage(&self, hash: &str, offset: u64, total: u64, bytes: &[u8]) -> Result<Option<Vec<u8>>> {
        ensure!(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()), "Prüfsumme fehlt.");
        ensure!(total <= MAX, "Zu groß zum Bearbeiten – bitte mit „Öffnen mit …“ öffnen.");
        self.stage_part(hash, offset, total, bytes).map_err(busy_new)
    }
    fn stage_part(&self, hash: &str, offset: u64, total: u64, bytes: &[u8]) -> Result<Option<Vec<u8>>> {
        fs::create_dir_all(&self.dir)?;
        let part = self.dir.join(format!("{}.part", hash.to_lowercase()));
        let have = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if (offset != 0 && offset != have) || offset + bytes.len() as u64 > total {
            bail!("Übertragung unterbrochen – bitte erneut speichern.");
        }
        use std::io::Write;
        let mut f = if offset == 0 { fs::File::create(&part)? } else { fs::OpenOptions::new().append(true).open(&part)? };
        f.write_all(bytes)?;
        drop(f);
        if offset + (bytes.len() as u64) < total {
            return Ok(None);
        }
        let all = fs::read(&part);
        let _ = fs::remove_file(&part);
        let all = all?;
        ensure!(blake3::hash(&all).to_hex().as_str() == hash.to_lowercase(), "Prüfsumme stimmt nicht – bitte erneut speichern.");
        Ok(Some(all))
    }
}

/// Name und Schlüssel der Sicherung für eine Datei auf diesem Gerät
fn key(real: &Path) -> String {
    real.to_string_lossy().to_string()
}
fn name(real: &Path) -> String {
    real.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

/// Stand beim Öffnen: Größe, Zeit, Sicherung ("orig" | "edited" | "")
pub fn stat(st: &Store, real: &Path) -> Result<(Stamp, &'static str)> {
    let s = textfile::stamp(real)?;
    Ok((s, st.state(&key(real), s)))
}

/// Fehler vom System beim Speichern verständlich melden. denied: Satz für „Zugriff verweigert“/„wird verwendet“, other:
/// für alles Übrige. Eigene Meldungen bleiben. Die Meldung des Systems hängt als Ursache dran ({:#}).
fn plain(e: anyhow::Error, denied: &'static str, other: &'static str) -> anyhow::Error {
    use std::io::ErrorKind as K;
    let Some(x) = e.downcast_ref::<std::io::Error>() else { return e };
    let os = x.raw_os_error().filter(|_| cfg!(windows));
    let s = match x.kind() {
        K::StorageFull | K::QuotaExceeded => "Der Speicherplatz ist voll. Nichts gespeichert.",
        _ if matches!(os, Some(39 | 112 | 1295)) => "Der Speicherplatz ist voll. Nichts gespeichert.",
        K::ReadOnlyFilesystem => "Dieser Ordner ist schreibgeschützt. Nichts gespeichert.",
        K::PermissionDenied => denied,
        _ if matches!(os, Some(32 | 33)) => denied,
        _ => other,
    };
    e.context(s)
}
const FAILED: &str = "Speichern ist hier gerade nicht möglich. Nichts gespeichert.";
const NO_BACKUP: &str = "Die bisherige Fassung ließ sich nicht sichern. Nichts gespeichert.";
/// bestehende Datei (ist z. B. gerade in Word offen)
pub(crate) fn busy(e: anyhow::Error) -> anyhow::Error {
    plain(e, "Die Datei ist schreibgeschützt oder gerade in einem anderen Programm geöffnet. Nichts gespeichert.", FAILED)
}
/// neue Datei im Ordner
pub(crate) fn busy_new(e: anyhow::Error) -> anyhow::Error {
    plain(e, "Keine Schreibrechte in diesem Ordner. Nichts gespeichert.", FAILED)
}
/// Sicherung im Datenordner
fn no_backup(e: anyhow::Error) -> anyhow::Error {
    plain(e, NO_BACKUP, NO_BACKUP)
}

/// Dokument auf diesem Gerät speichern. mode: replace (mit Konfliktprüfung gegen expect), force (ohne), copy (daneben)
pub fn save(st: &Store, real: &Path, bytes: &[u8], expect: Stamp, mode: &str) -> Result<Saved> {
    let nm = name(real);
    check(&nm, bytes)?;
    if mode == "copy" {
        let dir = real.parent().ok_or_else(|| anyhow!("Ungültiger Pfad."))?;
        let dst = dir.join(textfile::copy_name(&nm, |c| dir.join(c).exists()));
        textfile::write_replace(&dst, bytes).map_err(busy_new)?;
        return saved(&dst);
    }
    if textfile::gone(real) {
        return Ok(Saved::gone(real.to_string_lossy()));
    }
    let k = key(real);
    let cur = textfile::stamp(real)?;
    if mode == "replace" && cur != expect {
        return Ok(Saved { conflict: true, path: k, size: cur.0, mtime: cur.1, gone: false });
    }
    st.keep(&k, &fs::read(real).map_err(|e| busy(e.into()))?, cur)?;
    textfile::write_replace(real, bytes).map_err(busy)?;
    let s = saved(real)?;
    // die Datei ist gespeichert: kein Fehler, auch wenn sich der neue Stand nicht merken lässt (Platte jetzt voll)
    let _ = st.done(&k, (s.size, s.mtime));
    Ok(s)
}

fn saved(p: &Path) -> Result<Saved> {
    let (size, mtime) = textfile::stamp(p)?;
    Ok(Saved { conflict: false, path: p.to_string_lossy().to_string(), size, mtime, gone: false })
}

/// gesicherte Fassung zurückholen (die jetzige kommt dafür in die Sicherung)
pub fn restore(st: &Store, real: &Path, expect: Stamp) -> Result<Saved> {
    if textfile::gone(real) {
        return Ok(Saved::gone(real.to_string_lossy()));
    }
    let k = key(real);
    let cur = textfile::stamp(real)?;
    if cur != expect {
        return Ok(Saved { conflict: true, path: k, size: cur.0, mtime: cur.1, gone: false });
    }
    let old = st.swap_out(&k, &fs::read(real).map_err(|e| busy(e.into()))?, cur)?;
    textfile::write_replace(real, &old).map_err(busy)?;
    let s = saved(real)?;
    let _ = st.swap_done(&k, (s.size, s.mtime));
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("uf-doc-{n}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn doc(s: &str) -> Vec<u8> {
        [b"PK\x03\x04", s.as_bytes()].concat()
    }
    /// grobe Zeitstempel (Linux ~4 ms): Änderungen im selben Takt wären sonst nicht zu unterscheiden
    fn tick() {
        std::thread::sleep(Duration::from_millis(30));
    }
    fn st(s: &Saved) -> Stamp {
        (s.size, s.mtime)
    }

    #[test]
    fn save_backup_conflict_copy_restore() {
        let d = dir("save");
        let store = Store::new(&d.join("data"));
        let p = d.join("Brief.docx");
        fs::write(&p, doc("original")).unwrap();
        let (s0, b) = stat(&store, &p).unwrap();
        assert_eq!(b, "");
        assert!(restore(&store, &p, s0).is_err(), "ohne Sicherung nichts zum Zurückholen");
        tick();
        // zweimal speichern: die Sicherung bleibt das Original
        let s1 = save(&store, &p, &doc("eins"), s0, "replace").unwrap();
        tick();
        let s2 = save(&store, &p, &doc("zwei!"), st(&s1), "replace").unwrap();
        assert!(!s1.conflict && !s2.conflict);
        assert_eq!(fs::read(&p).unwrap(), doc("zwei!"));
        assert_eq!(stat(&store, &p).unwrap(), (st(&s2), "orig"));
        // zurückholen und wieder vor
        tick();
        let s3 = restore(&store, &p, st(&s2)).unwrap();
        assert_eq!(fs::read(&p).unwrap(), doc("original"));
        assert_eq!(stat(&store, &p).unwrap().1, "edited");
        tick();
        let s4 = restore(&store, &p, st(&s3)).unwrap();
        assert_eq!(fs::read(&p).unwrap(), doc("zwei!"));
        assert_eq!(stat(&store, &p).unwrap().1, "orig");
        // anderes Programm ändert die Datei: Konflikt, nichts geschrieben, alte Sicherung wird nicht mehr angeboten
        tick();
        fs::write(&p, doc("von Word")).unwrap();
        let c = save(&store, &p, &doc("meins"), st(&s4), "replace").unwrap();
        assert!(c.conflict && restore(&store, &p, st(&s4)).unwrap().conflict);
        assert_eq!(fs::read(&p).unwrap(), doc("von Word"));
        assert_eq!(stat(&store, &p).unwrap().1, "");
        // als Kopie: beide bleiben
        let k = save(&store, &p, &doc("meins"), st(&s4), "copy").unwrap();
        assert!(k.path.ends_with("Brief (Kopie).docx"));
        assert_eq!((fs::read(&p).unwrap(), fs::read(&k.path).unwrap()), (doc("von Word"), doc("meins")));
        // trotzdem überschreiben: gesichert ist der Stand von Word
        let f = save(&store, &p, &doc("meins"), st(&s4), "force").unwrap();
        tick();
        restore(&store, &p, st(&f)).unwrap();
        assert_eq!(fs::read(&p).unwrap(), doc("von Word"));
        // keine Hilfsdateien übrig
        let left: Vec<_> = fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.starts_with('.')).collect();
        assert!(left.is_empty(), "{left:?}");
        let _ = fs::remove_dir_all(&d);
    }

    /// nach dem Zurückholen weiter bearbeiten: das Original bleibt die Sicherung
    #[test]
    fn edit_after_restore_keeps_original() {
        let d = dir("again");
        let store = Store::new(&d.join("data"));
        let p = d.join("a.odt");
        fs::write(&p, doc("original")).unwrap();
        let s = save(&store, &p, &doc("eins"), textfile::stamp(&p).unwrap(), "replace").unwrap();
        tick();
        let s = restore(&store, &p, st(&s)).unwrap();
        tick();
        let s = save(&store, &p, &doc("neu"), st(&s), "replace").unwrap();
        tick();
        restore(&store, &p, st(&s)).unwrap();
        assert_eq!(fs::read(&p).unwrap(), doc("original"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn only_documents() {
        assert!(check("a.docx", &doc("x")).is_ok() && check("a.ODT", &doc("x")).is_ok());
        assert!(check("a.docx", &[0xD0, 0xCF, 0x11, 0xE0, 1]).is_ok(), "mit Passwort");
        for (n, b) in [("a.xlsx", doc("x")), ("a.exe", doc("x")), ("docx", doc("x")), ("a.docx", b"MZ..".to_vec()), ("a.docx", vec![]), ("a.odt", vec![0xD0, 0xCF, 0x11, 0xE0])] {
            assert!(check(n, &b).is_err(), "{n}");
        }
    }

    /// Meldungen des Systems kommen nie roh in die Oberfläche
    #[test]
    fn clear_messages() {
        use std::io::{Error, ErrorKind as K};
        for (k, want) in [(K::StorageFull, "Speicherplatz ist voll"), (K::QuotaExceeded, "Speicherplatz ist voll"), (K::ReadOnlyFilesystem, "Ordner ist schreibgeschützt"), (K::Other, "nicht möglich")] {
            for f in [busy, busy_new] {
                let e = f(Error::new(k, "raw os error").into()).to_string();
                assert!(e.contains(want) && e.ends_with("Nichts gespeichert.") && !e.contains("os error"), "{e}");
            }
        }
        #[cfg(windows)]
        let codes = [(112, "Speicherplatz"), (39, "Speicherplatz"), (19, "Ordner ist"), (5, "anderen Programm"), (32, "anderen Programm")];
        #[cfg(target_os = "linux")]
        let codes = [(28, "Speicherplatz"), (122, "Speicherplatz"), (30, "Ordner ist"), (13, "anderen Programm"), (5, "nicht möglich")];
        #[cfg(any(windows, target_os = "linux"))]
        for (c, want) in codes {
            let e = busy(Error::from_raw_os_error(c).into()).to_string();
            assert!(e.contains(want), "{c}: {e}");
        }
        assert_eq!(busy(anyhow!("eigene Meldung")).to_string(), "eigene Meldung");
        assert!(no_backup(Error::from(K::PermissionDenied).into()).to_string().contains("nicht sichern"));
    }

    #[cfg(windows)]
    #[test]
    fn open_elsewhere_nothing_lost() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = dir("busy");
        let store = Store::new(&d.join("data"));
        let p = d.join("offen.docx");
        fs::write(&p, doc("original")).unwrap();
        let s = textfile::stamp(&p).unwrap();
        // wie Word: andere dürfen lesen, nicht ersetzen
        let h = fs::OpenOptions::new().read(true).share_mode(1).open(&p).unwrap();
        let e = save(&store, &p, &doc("neu"), s, "replace").unwrap_err().to_string();
        assert!(e.contains("anderen Programm"), "{e}");
        drop(h);
        assert_eq!(fs::read(&p).unwrap(), doc("original"));
        assert!(!d.join(textfile::tmp_name("offen.docx")).exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn staged_upload() {
        let d = dir("stage");
        let store = Store::new(&d);
        let b = doc("in Stücken");
        let h = blake3::hash(&b).to_hex().to_string();
        let n = b.len() as u64;
        assert!(store.stage(&h, 0, n, &b[..5]).unwrap().is_none());
        assert!(store.stage(&h, 3, n, &b[3..]).is_err(), "Lücke/Überlappung");
        assert_eq!(store.stage(&h, 5, n, &b[5..]).unwrap().unwrap(), b);
        assert!(store.stage(&h, 0, n, &vec![7; n as usize]).is_err(), "falsche Prüfsumme");
        assert!(store.stage("../../x", 0, 1, b"x").is_err());
        assert!(store.stage(&h, 0, MAX + 1, b"x").is_err());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn datei_weg() {
        let d = dir("weg");
        let st = Store::new(&d.join("sicherung"));
        let p = d.join("a.docx");
        for m in ["replace", "force"] {
            let s = save(&st, &p, &doc("neu"), (1, 1), m).unwrap();
            assert!(s.conflict && s.gone && !p.exists());
        }
        assert!(restore(&st, &p, (1, 1)).unwrap().gone);
        let s = save(&st, &p, &doc("neu"), (1, 1), "copy").unwrap();
        assert!(!s.conflict && fs::read(&s.path).unwrap() == doc("neu") && !p.exists());
        fs::remove_dir_all(&d).unwrap();
    }
}
