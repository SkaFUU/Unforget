// Speicherorte und Sicherung: Datenbank (nur lokale Laufwerke – SQLite verlaesst sich auf Dateisperren, die ueber
// das Netzwerk nicht zuverlaessig sind) und Vorschaubilder (ueberall, auch Netzlaufwerk; lassen sich neu berechnen).
// Wo sie liegen, steht in location.json im festen App-Ordner. Sicherungen: taeglich eine Kopie der Datenbank in einen
// Ordner nach Wahl (auch Netzlaufwerk), die letzten N bleiben. Wiederherstellen passiert beim naechsten Start, bevor
// die Datenbank geoeffnet wird.
use anyhow::{anyhow, bail, Result};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const DB_FILE: &str = "unforget.db";
const RESTORE_FILE: &str = "unforget.restore.db";
const PREFIX: &str = "unforget-sicherung-";
/// neue Sicherungen bei englischer Oberflaeche; gelesen werden beide
const PREFIX_EN: &str = "unforget-backup-";

/// location.json: eigene Orte statt der Standard-Ordner (None = Standard)
#[derive(Serialize, Deserialize, Default, Debug, Clone, PartialEq)]
pub struct Location {
    pub data: Option<PathBuf>,
    pub cache: Option<PathBuf>,
}

pub fn read_location(app_dir: &Path) -> Location {
    fs::read_to_string(app_dir.join("location.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn write_location(app_dir: &Path, l: &Location) -> Result<()> {
    fs::create_dir_all(app_dir)?;
    let tmp = app_dir.join("location.json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(l)?)?;
    fs::rename(tmp, app_dir.join("location.json"))?;
    Ok(())
}

/// Liegt der Ordner auf einem Netzlaufwerk (oder UNC-Pfad)?
pub fn is_remote(p: &Path) -> bool {
    let s = p.to_string_lossy();
    if s.starts_with("\\\\") || s.starts_with("//") {
        return true;
    }
    crate::platform::is_remote_drive(p)
}

/// Konsistente Kopie der Datenbank (auch waehrend sie benutzt wird)
pub fn snapshot(c: &Connection, dst: &Path) -> Result<()> {
    if dst.exists() {
        fs::remove_file(dst)?;
    }
    c.execute("VACUUM INTO ?1", [dst.to_string_lossy()])?;
    Ok(())
}

/// Datenbank in einen anderen Ordner (nur lokal). Antwort: neuer Ordner
pub fn move_db(c: &Connection, cur_dir: &Path, new_dir: &Path) -> Result<PathBuf> {
    if is_remote(new_dir) {
        bail!("Die Datenbank kann nicht auf ein Netzlaufwerk – dort ist sie nicht sicher. Für das Netzlaufwerk gibt es die Sicherung.");
    }
    fs::create_dir_all(new_dir)?;
    let dst = new_dir.join(DB_FILE);
    if dst.exists() {
        bail!("Im Zielordner liegt schon eine Unforget-Datenbank");
    }
    let tmp = new_dir.join("unforget.db.uf-part");
    snapshot(c, &tmp)?;
    fs::rename(&tmp, &dst)?;
    // Modelle aus dem Datenordner (falls dort welche liegen) mitnehmen
    let models = cur_dir.join("models");
    if models.is_dir() {
        copy_dir(&models, &new_dir.join("models"), &mut |_, _| true)?;
    }
    Ok(new_dir.to_path_buf())
}

/// Ordner rekursiv kopieren (vorhandene gleiche Dateien bleiben); progress(fertig, gesamt) -> false = abbrechen
pub fn copy_dir(src: &Path, dst: &Path, progress: &mut dyn FnMut(u64, u64) -> bool) -> Result<u64> {
    let files: Vec<PathBuf> = walkdir::WalkDir::new(src).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.into_path()).collect();
    let total = files.len() as u64;
    for (i, f) in files.iter().enumerate() {
        let rel = f.strip_prefix(src)?;
        let to = dst.join(rel);
        if let Some(d) = to.parent() {
            fs::create_dir_all(d)?;
        }
        let same = fs::metadata(&to).ok().zip(fs::metadata(f).ok()).map(|(a, b)| a.len() == b.len()).unwrap_or(false);
        if !same {
            fs::copy(f, &to)?;
        }
        if !progress(i as u64 + 1, total) {
            bail!("abgebrochen");
        }
    }
    Ok(total)
}

#[derive(Serialize, Debug, Clone)]
pub struct Backup {
    pub path: String,
    pub name: String,
    pub size: u64,
    /// ms
    pub time: i64,
}

/// Sicherung jetzt: Kopie lokal erstellen, dann in den Zielordner (auch Netzlaufwerk). Alte ueber keep entfernen.
pub fn backup(c: &Connection, tmp_dir: &Path, dir: &Path, keep: usize) -> Result<Backup> {
    fs::create_dir_all(dir).map_err(|e| anyhow!("Sicherungsordner nicht erreichbar: {e}"))?;
    let name = format!("{}{}.db", if crate::db::lang_en(c) { PREFIX_EN } else { PREFIX }, chrono::Local::now().format("%Y-%m-%d_%H-%M"));
    let local = tmp_dir.join("unforget-sicherung.tmp");
    snapshot(c, &local)?;
    let part = dir.join(format!("{name}.uf-part"));
    fs::copy(&local, &part)?;
    let _ = fs::remove_file(&local);
    let dst = dir.join(&name);
    if dst.exists() {
        fs::remove_file(&dst)?;
    }
    fs::rename(&part, &dst)?;
    let mut all = list_backups(dir);
    while all.len() > keep.max(1) {
        let old = all.pop().unwrap();
        let _ = fs::remove_file(&old.path);
    }
    list_backups(dir).into_iter().find(|b| b.name == name).ok_or_else(|| anyhow!("Sicherung nicht gefunden"))
}

/// Sicherungen im Ordner, neueste zuerst
pub fn list_backups(dir: &Path) -> Vec<Backup> {
    let mut v: Vec<Backup> = fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().to_string();
                    if !(name.starts_with(PREFIX) || name.starts_with(PREFIX_EN)) || !name.ends_with(".db") {
                        return None;
                    }
                    let m = e.metadata().ok()?;
                    let time = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
                    Some(Backup { path: e.path().display().to_string(), name, size: m.len(), time })
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| b.time.cmp(&a.time).then(b.name.cmp(&a.name)));
    v
}

/// Wiederherstellen vormerken: die Sicherung wird beim naechsten Start eingesetzt (vorher geprueft)
pub fn stage_restore(backup: &Path, data_dir: &Path) -> Result<()> {
    let c = Connection::open(backup)?;
    let ok: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if ok != "ok" {
        bail!("Die Sicherung ist beschädigt");
    }
    let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if v < 1 {
        bail!("Das ist keine Unforget-Datenbank");
    }
    drop(c);
    fs::copy(backup, data_dir.join(RESTORE_FILE))?;
    Ok(())
}

/// Beim Start (bevor die Datenbank offen ist): vorgemerkte Sicherung einsetzen. Die bisherige Datenbank bleibt
/// als unforget.vor-wiederherstellung.db liegen.
pub fn apply_restore(data_dir: &Path) -> Result<bool> {
    let r = data_dir.join(RESTORE_FILE);
    if !r.exists() {
        return Ok(false);
    }
    let db = data_dir.join(DB_FILE);
    crate::db::let_go(&db);
    if db.exists() {
        let keep = data_dir.join("unforget.vor-wiederherstellung.db");
        let _ = fs::remove_file(&keep);
        fs::rename(&db, &keep)?;
    }
    for ext in ["-wal", "-shm"] {
        let _ = fs::remove_file(data_dir.join(format!("{DB_FILE}{ext}")));
    }
    fs::rename(&r, &db)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_and_restore() {
        let base = std::env::temp_dir().join(format!("uf-storage-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let data = base.join("data");
        let db = crate::db::Db::open(&data.join(DB_FILE)).unwrap();
        let c = db.conn().unwrap();
        crate::db::setting_set(&c, "probe", &serde_json::json!("vorher")).unwrap();
        let dir = base.join("sicherung");
        for _ in 0..3 {
            backup(&c, &base, &dir, 2).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(1100));
        }
        let list = list_backups(&dir);
        assert!(list.len() <= 2, "nur die letzten 2: {list:?}");
        crate::db::setting_set(&c, "probe", &serde_json::json!("nachher")).unwrap();
        stage_restore(Path::new(&list[0].path), &data).unwrap();
        drop(c);
        assert!(apply_restore(&data).unwrap());
        let c = crate::db::Db::open(&data.join(DB_FILE)).unwrap().conn().unwrap();
        assert_eq!(crate::db::setting_get(&c, "probe").unwrap(), Some(serde_json::json!("vorher")));
        assert!(data.join("unforget.vor-wiederherstellung.db").exists());
        // verschieben
        let moved = move_db(&c, &data, &base.join("neu")).unwrap();
        assert!(moved.join(DB_FILE).exists());
        let l = Location { data: Some(moved), cache: None };
        write_location(&base, &l).unwrap();
        assert_eq!(read_location(&base), l);
        let _ = fs::remove_dir_all(&base);
    }
}
