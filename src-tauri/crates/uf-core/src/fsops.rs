// Sichere Datei-Operationen fuer Ordnen und Export.
// Regeln: nie eine vorhandene Datei ueberschreiben; jede Kopie wird nach dem Schreiben noch einmal gelesen und mit
// dem Original verglichen (BLAKE3 ueber den ganzen Inhalt); ein Original wird erst entfernt, wenn die Kopie geprueft
// ist – und dann in den Papierkorb, wo es einen gibt.
use anyhow::{anyhow, bail, Result};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

const BUF: usize = 1 << 20;

/// Aenderungszeit in ms (wie beim Indexieren)
pub fn mtime_ms(p: &Path) -> Option<i64> {
    fs::metadata(p).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_millis() as i64)
}

fn hash_file(p: &Path) -> Result<(blake3::Hash, u64)> {
    let mut f = File::open(p)?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; BUF];
    let mut n = 0u64;
    loop {
        let k = f.read(&mut buf)?;
        if k == 0 {
            break;
        }
        h.update(&buf[..k]);
        n += k as u64;
    }
    Ok((h.finalize(), n))
}

/// BLAKE3 über die ganze Datei (hex)
pub fn content_hash(p: &Path) -> Result<String> {
    Ok(hash_file(p)?.0.to_hex().to_string())
}

/// Zeigen beide Pfade auf dieselbe Datei?
pub fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y || x.to_string_lossy().to_lowercase() == y.to_string_lossy().to_lowercase() && cfg!(windows),
        _ => false,
    }
}

/// Gleicher Inhalt (ganze Datei verglichen)?
pub fn same_content(a: &Path, b: &Path) -> Result<bool> {
    let (ma, mb) = (fs::metadata(a)?, fs::metadata(b)?);
    if ma.len() != mb.len() {
        return Ok(false);
    }
    Ok(hash_file(a)?.0 == hash_file(b)?.0)
}

/// Umbenennen ohne Ueberschreiben (Fehler bei anderem Laufwerk)
pub fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    crate::platform::rename_noreplace(from, to)
}

/// Kopieren und pruefen. Geschrieben wird erst in „name.uf-part“, nach der Pruefung umbenannt – so liegt nie
/// eine halbe Datei unter dem richtigen Namen. Das Aenderungsdatum wird vom Original uebernommen.
pub fn copy_verified(src: &Path, dst: &Path) -> Result<u64> {
    if dst.exists() {
        bail!("Ziel existiert schon");
    }
    if let Some(d) = dst.parent() {
        fs::create_dir_all(d)?;
    }
    let part = PathBuf::from(format!("{}.uf-part", dst.display()));
    let res = (|| -> Result<u64> {
        let mut r = File::open(src)?;
        let mut w = File::create(&part)?;
        let mut h = blake3::Hasher::new();
        let mut buf = vec![0u8; BUF];
        let mut n = 0u64;
        loop {
            let k = r.read(&mut buf)?;
            if k == 0 {
                break;
            }
            h.update(&buf[..k]);
            w.write_all(&buf[..k])?;
            n += k as u64;
        }
        w.flush()?;
        w.sync_all()?;
        if let Ok(t) = fs::metadata(src).and_then(|m| m.modified()) {
            let _ = w.set_modified(t);
        }
        drop(w);
        let (back, m) = hash_file(&part)?;
        if back != h.finalize() || m != n {
            bail!("Kopie stimmt nicht mit dem Original überein");
        }
        rename_noreplace(&part, dst).map_err(|e| anyhow!("Umbenennen: {e}"))?;
        Ok(n)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&part);
    }
    res
}

/// Kann hier in den Papierkorb geloescht werden?
pub fn has_recycle_bin(p: &Path) -> bool {
    crate::platform::has_recycle_bin(p)
}

/// Wie ein Original entfernt wird, wenn das Laufwerk keinen Papierkorb hat
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum NoTrash {
    /// Original bleibt liegen (Datei ist dann an beiden Orten)
    Keep,
    /// endgueltig loeschen (nur nach gepruefter Kopie)
    Delete,
}

/// Ergebnis beim Entfernen eines Originals
#[derive(PartialEq, Debug)]
pub enum Removed {
    Trash,
    Deleted,
    Kept,
}

pub fn remove_original(p: &Path, no_trash: NoTrash) -> Result<Removed> {
    if has_recycle_bin(p) {
        crate::platform::recycle(p)?;
        return Ok(Removed::Trash);
    }
    match no_trash {
        NoTrash::Keep => Ok(Removed::Kept),
        NoTrash::Delete => {
            fs::remove_file(p)?;
            Ok(Removed::Deleted)
        }
    }
}

/// Eine Datei an einen neuen Platz: auf demselben Laufwerk umbenennen (nichts wird geloescht), sonst kopieren,
/// pruefen und erst dann das Original entfernen. Liegt am Ziel schon dieselbe Datei, wird nur das Original entfernt.
pub fn move_verified(src: &Path, dst: &Path, no_trash: NoTrash) -> Result<(u64, Option<Removed>)> {
    if dst.exists() {
        // dieselbe Datei (z. B. nur andere Gross-/Kleinschreibung): nie das „Original“ entfernen
        if same_file(src, dst) {
            bail!("Quelle und Ziel sind dieselbe Datei");
        }
        if same_content(src, dst)? {
            return Ok((0, Some(remove_original(src, no_trash)?)));
        }
        bail!("Ziel existiert schon");
    }
    if let Some(d) = dst.parent() {
        fs::create_dir_all(d)?;
    }
    let size = fs::metadata(src)?.len();
    match rename_noreplace(src, dst) {
        Ok(()) => Ok((size, None)),
        Err(_) if dst.exists() => {
            // doch angekommen? Nur wenn das Original weg ist, sonst nichts anfassen
            if !src.exists() {
                Ok((size, None))
            } else {
                bail!("Ziel existiert schon")
            }
        }
        Err(_) => {
            copy_verified(src, dst)?;
            Ok((size, Some(remove_original(src, no_trash)?)))
        }
    }
}

/// Freier Name im Ordner: name, name_2, name_3 … (oder der Name, unter dem dieselbe Datei schon liegt)
pub fn free_name(src: &Path, dir: &Path, name: &str, taken: &dyn Fn(&Path) -> bool) -> Result<(PathBuf, bool)> {
    let (base, ext) = match name.rsplit_once('.') {
        Some((b, e)) => (b.to_string(), format!(".{e}")),
        None => (name.to_string(), String::new()),
    };
    for n in 1..10000 {
        let cand = if n == 1 { dir.join(name) } else { dir.join(format!("{base}_{n}{ext}")) };
        if cand.exists() {
            if same_file(src, &cand) || same_content(src, &cand).unwrap_or(false) {
                return Ok((cand, true));
            }
            continue;
        }
        if !taken(&cand) {
            return Ok((cand, false));
        }
    }
    bail!("kein freier Dateiname")
}

/// Ordner, die durch das Verschieben leer geworden sind, entfernen (Thumbs.db/desktop.ini zaehlen als leer).
/// Nie die Bibliotheksordner selbst (stop) und nie darueber hinaus.
pub fn remove_empty_dirs(files: &[PathBuf], stop: &[PathBuf]) -> usize {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for f in files {
        let mut d = f.parent();
        while let Some(x) = d {
            if stop.iter().any(|s| s == x) || !stop.iter().any(|s| x.starts_with(s)) {
                break;
            }
            if !dirs.contains(&x.to_path_buf()) {
                dirs.push(x.to_path_buf());
            }
            d = x.parent();
        }
    }
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    let mut n = 0;
    for d in dirs {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        let mut junk = Vec::new();
        let mut other = false;
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if e.file_type().map(|t| t.is_file()).unwrap_or(false) && matches!(name.as_str(), "thumbs.db" | "desktop.ini" | ".ds_store") {
                junk.push(e.path());
            } else {
                other = true;
                break;
            }
        }
        if other {
            continue;
        }
        for j in junk {
            let _ = fs::remove_file(j);
        }
        if fs::remove_dir(&d).is_ok() {
            n += 1;
        }
    }
    n
}

pub fn sleep_ms(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("uf-fsops-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn copy_and_move() {
        let d = tmp("cm");
        let a = d.join("a.jpg");
        fs::write(&a, b"hello world").unwrap();
        let b = d.join("sub/b.jpg");
        assert_eq!(copy_verified(&a, &b).unwrap(), 11);
        assert!(same_content(&a, &b).unwrap());
        assert!(copy_verified(&a, &b).is_err(), "nie ueberschreiben");
        assert!(!PathBuf::from(format!("{}.uf-part", b.display())).exists());
        // Umbenennen ueberschreibt nicht
        let c = d.join("c.jpg");
        fs::write(&c, b"other").unwrap();
        assert!(rename_noreplace(&a, &c).is_err());
        assert_eq!(fs::read(&c).unwrap(), b"other");
        // Verschieben auf demselben Laufwerk
        let m = d.join("x/y/m.jpg");
        let (n, rem) = move_verified(&a, &m, NoTrash::Keep).unwrap();
        assert_eq!((n, rem), (11, None));
        assert!(!a.exists() && m.exists());
        // freier Name
        let (p, same) = free_name(&m, &d, "c.jpg", &|_| false).unwrap();
        assert_eq!((p.file_name().unwrap().to_str().unwrap(), same), ("c_2.jpg", false));
        let (p, same) = free_name(&m, &d.join("sub"), "b.jpg", &|_| false).unwrap();
        assert!(same && p.ends_with("b.jpg"));
        // leere Ordner aufraeumen, aber nicht den Stopp-Ordner
        fs::create_dir_all(d.join("e/f")).unwrap();
        fs::write(d.join("e/f/Thumbs.db"), b"").unwrap();
        assert_eq!(remove_empty_dirs(&[d.join("e/f/z.jpg")], &[d.clone()]), 2);
        assert!(d.exists() && !d.join("e").exists());
        let _ = fs::remove_dir_all(&d);
    }
}
