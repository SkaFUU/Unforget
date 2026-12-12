// Papierkorb von Unforget: Geloeschte Fotos wandern in den Ordner „.unforget-papierkorb“ im selben Bibliotheksordner
// (gleiches Laufwerk, also nur umbenannt – geht auch auf Netzlaufwerken ohne Windows-Papierkorb). Der Scanner
// ueberspringt Ordner mit Punkt. Das Asset bleibt in der Datenbank (Gesichter, Alben, Favoriten), nur die Datei-
// Eintraege wandern in die Tabelle trash. Wiederherstellen legt die Dateien an ihren alten Platz zurueck.
// Endgueltig loeschen geht auf lokalen Laufwerken in den Windows-Papierkorb, sonst wirklich weg.
use crate::db::now_ms;
use crate::fsops;
use crate::library::abs_path;
use anyhow::{bail, Result};
use rusqlite::{params, Connection};
use serde::Serialize;
use std::path::{Path, PathBuf};

pub const DIR: &str = ".unforget-papierkorb";
/// derselbe Ordner, neu angelegt bei englischer Oberflaeche
pub const DIR_EN: &str = ".unforget-trash";

/// Papierkorb im Bibliotheksordner: ein vorhandener bleibt (nie umbenennen), ein neuer heisst wie die Sprache der App
pub fn dir_for(c: &Connection, root: &str) -> &'static str {
    if abs_path(root, DIR).exists() {
        DIR
    } else if abs_path(root, DIR_EN).exists() || crate::db::lang_en(c) {
        DIR_EN
    } else {
        DIR
    }
}

/// Ort im Papierkorb (relativ zum Bibliotheksordner): am Server mit Freigaben (0.4, E4) der Papierkorb der
/// speziellsten Freigabe, in der die Datei liegt (derselbe Ordner wie Sambas recycle) – sonst der des
/// Bibliotheksordners wie bisher
pub fn trash_rel(c: &Connection, root: &str, rel: &str) -> Result<String> {
    let full = format!("{}/{rel}", root.trim_end_matches(['/', '\\']));
    if let Some(sh) = crate::nas::share_containing(c, &full)? {
        let r = crate::library::norm_path(root);
        let s = crate::library::norm_path(&sh.path);
        // Freigabe innerhalb des Bibliotheksordners (sonst bleibt es beim Bibliotheksordner)
        if s.len() > r.len() && s.starts_with(&r) && s.as_bytes()[r.len()] == b'/' {
            let share_rel = sh.path.replace('\\', "/").trim_end_matches('/')[root.trim_end_matches(['/', '\\']).len() + 1..].to_string();
            let inner = rel.get(share_rel.len() + 1..).unwrap_or(rel);
            return Ok(format!("{share_rel}/{}/{inner}", dir_for(c, &sh.path)));
        }
    }
    Ok(format!("{}/{rel}", dir_for(c, root)))
}

#[derive(Serialize, Default)]
pub struct Outcome {
    /// betroffene Fotos
    pub done: usize,
    /// Datei: Fehler
    pub failed: Vec<String>,
    /// Kennung des Loeschvorgangs (fuer Rueckgaengig)
    pub batch: i64,
}

#[derive(Serialize)]
pub struct Item {
    /// Eintrag im Papierkorb
    pub id: i64,
    pub asset_id: i64,
    pub name: String,
    /// alter Ort (voller Pfad)
    pub path: String,
    pub size: i64,
    pub deleted: i64,
    pub batch: i64,
    /// deleted = geloescht, backup = Sicherung des Originals vor dem Bearbeiten
    pub kind: String,
}

fn parent_rel(rel: &str) -> String {
    rel.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default()
}

/// freier Pfad: rel, sonst name_2.ext, name_3.ext … (relativ, mit „/“)
fn free_rel(root: &str, rel: &str) -> Result<String> {
    if !abs_path(root, rel).exists() {
        return Ok(rel.to_string());
    }
    let (dir, file) = rel.rsplit_once('/').map(|(d, f)| (format!("{d}/"), f)).unwrap_or((String::new(), rel));
    let (base, ext) = file.rsplit_once('.').map(|(b, e)| (b, format!(".{e}"))).unwrap_or((file, String::new()));
    for n in 2..10000 {
        let cand = format!("{dir}{base}_{n}{ext}");
        if !abs_path(root, &cand).exists() {
            return Ok(cand);
        }
    }
    bail!("kein freier Dateiname")
}

fn mv(from: &Path, to: &Path) -> Result<()> {
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d)?;
    }
    fsops::rename_noreplace(from, to)?;
    Ok(())
}

/// Fotos (alle ihre Dateien) in den Papierkorb
pub fn delete(c: &mut Connection, ids: &[i64]) -> Result<Outcome> {
    let batch = now_ms();
    let mut out = Outcome { batch, ..Default::default() };
    // Live Photo: das MOV gehoert zum Foto – mit in den Papierkorb (gleicher Vorgang, kommt mit zurueck)
    let mut all = ids.to_vec();
    for &id in ids {
        if let Some(p) = crate::motion::partner(c, id)? {
            if !all.contains(&p) {
                all.push(p);
            }
        }
    }
    for &id in &all {
        let files: Vec<(i64, i64, String, String, i64, i64)> = {
            let mut s = c.prepare_cached(
                "SELECT f.id, f.root_id, r.path, f.rel_path, f.size, f.mtime FROM file f JOIN root r ON r.id=f.root_id WHERE f.asset_id=?",
            )?;
            let v = s.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?.collect::<rusqlite::Result<_>>()?;
            v
        };
        let mut any = false;
        for (fid, root_id, root, rel, size, mtime) in files {
            match trash_file(c, &FileRef { id: fid, asset: id, root_id, root: root.clone(), rel: rel.clone(), size, mtime }, batch) {
                Ok(()) => any = true,
                Err(e) => out.failed.push(format!("{}: {e}", abs_path(&root, &rel).display())),
            }
        }
        if any && ids.contains(&id) {
            out.done += 1;
        }
    }
    Ok(out)
}

/// eine Datei-Zeile (Tabelle file) mit ihrem Bibliotheksordner
pub struct FileRef {
    pub id: i64,
    pub asset: i64,
    pub root_id: i64,
    pub root: String,
    pub rel: String,
    pub size: i64,
    pub mtime: i64,
}

/// Eine einzelne Datei eines Fotos in den Papierkorb (das Foto selbst bleibt, wenn es weitere Dateien hat).
/// Fehlt die Datei schon, verschwindet nur der Eintrag.
pub fn trash_file(c: &mut Connection, f: &FileRef, batch: i64) -> Result<()> {
    let src = abs_path(&f.root, &f.rel);
    let trel = free_rel(&f.root, &trash_rel(c, &f.root, &f.rel)?)?;
    if src.exists() {
        mv(&src, &abs_path(&f.root, &trel))?;
    }
    let tx = c.transaction()?;
    tx.execute(
        "INSERT INTO trash(asset_id, root_id, rel_path, trash_rel, size, mtime, batch, deleted) VALUES(?,?,?,?,?,?,?,?)",
        params![f.asset, f.root_id, f.rel, trel, f.size, f.mtime, batch, now_ms()],
    )?;
    tx.execute("DELETE FROM file WHERE id=?", [f.id])?;
    tx.commit()?;
    Ok(())
}

/// Eintraege des Papierkorbs, neueste zuerst
pub fn list(c: &Connection) -> Result<Vec<Item>> {
    let mut s = c.prepare(
        "SELECT t.id, t.asset_id, t.rel_path, r.path, t.size, t.deleted, t.batch, t.kind FROM trash t JOIN root r ON r.id=t.root_id
         ORDER BY t.deleted DESC, t.id DESC",
    )?;
    let v = s
        .query_map([], |r| {
            let rel: String = r.get(2)?;
            let root: String = r.get(3)?;
            Ok(Item {
                id: r.get(0)?,
                asset_id: r.get(1)?,
                name: rel.rsplit('/').next().unwrap_or(&rel).to_string(),
                path: abs_path(&root, &rel).display().to_string(),
                size: r.get(4)?,
                deleted: r.get(5)?,
                batch: r.get(6)?,
                kind: r.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(v)
}

struct Row {
    id: i64,
    asset: i64,
    root_id: i64,
    root: String,
    rel: String,
    trel: String,
    size: i64,
    mtime: i64,
    kind: String,
    xform: Option<String>,
}

/// welche Eintraege: einzelne (ids), ein Loeschvorgang (batch) oder alle
fn select(c: &Connection, ids: Option<&[i64]>, batch: Option<i64>) -> Result<Vec<Row>> {
    let mut s = c.prepare(
        "SELECT t.id, t.asset_id, t.root_id, r.path, t.rel_path, t.trash_rel, t.size, t.mtime, t.batch, t.kind, t.xform
         FROM trash t JOIN root r ON r.id=t.root_id ORDER BY t.id",
    )?;
    let rows = s.query_map([], |r| {
        Ok((
            Row {
                id: r.get(0)?,
                asset: r.get(1)?,
                root_id: r.get(2)?,
                root: r.get(3)?,
                rel: r.get(4)?,
                trel: r.get(5)?,
                size: r.get(6)?,
                mtime: r.get(7)?,
                kind: r.get(9)?,
                xform: r.get(10)?,
            },
            r.get::<_, i64>(8)?,
        ))
    })?;
    let mut v = Vec::new();
    for x in rows {
        let (row, b) = x?;
        let keep = match (ids, batch) {
            (Some(ids), _) => ids.contains(&row.id),
            (None, Some(bt)) => b == bt,
            (None, None) => true,
        };
        if keep {
            v.push(row);
        }
    }
    Ok(v)
}

/// Zuruecklegen an den alten Platz (ist er belegt: name_2 …). Eine Sicherung (kind='backup') ersetzt die
/// bearbeitete Datei wieder durch das Original.
pub fn restore(c: &mut Connection, cache: &crate::thumbs::Cache, ids: Option<&[i64]>, batch: Option<i64>) -> Result<Outcome> {
    let rows = select(c, ids, batch)?;
    let mut out = Outcome::default();
    let mut assets = std::collections::HashSet::new();
    for t in rows {
        let src = abs_path(&t.root, &t.trel);
        let backup = t.kind == "backup";
        let res = (|| -> Result<String> {
            if !src.exists() {
                bail!("nicht mehr im Papierkorb");
            }
            if backup {
                let cur = abs_path(&t.root, &t.rel);
                if cur.exists() {
                    std::fs::remove_file(&cur)?;
                }
                mv(&src, &cur)?;
                return Ok(t.rel.clone());
            }
            let dst = free_rel(&t.root, &t.rel)?;
            mv(&src, &abs_path(&t.root, &dst))?;
            Ok(dst)
        })();
        match res {
            Ok(dst) => {
                let tx = c.transaction()?;
                // Kopie aus „_Duplikate“ (0.4.5 Doppelte Dateien): wieder dorthin, aber nicht in die Bibliothek –
                // die liest „_Duplikate“ nicht ein
                if !crate::dups::loose_rel(&dst) {
                    tx.execute(
                        "INSERT OR IGNORE INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(?,?,?,?,?,?)",
                        params![t.asset, t.root_id, dst, parent_rel(&dst), t.size, t.mtime],
                    )?;
                }
                if backup {
                    // Bildkoordinaten (Gesichter) zurueckrechnen, nur einmal je Foto
                    let xf: crate::edit::Xf = t.xform.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(crate::edit::XF_ID);
                    let back = crate::edit::xf_inv(&xf);
                    let map = move |x: f64, y: f64| crate::edit::xf_apply(&back, x, y);
                    let first = !assets.contains(&t.asset);
                    let f = crate::edit::FileRow { root_id: t.root_id, root: t.root.clone(), rel: t.rel.clone() };
                    crate::edit::refresh(&tx, cache, t.asset, &f, if first { Some(&map) } else { None })?;
                }
                tx.execute("DELETE FROM trash WHERE id=?", [t.id])?;
                tx.commit()?;
                assets.insert(t.asset);
                remove_empty(&t.root, &t.trel);
            }
            Err(e) => out.failed.push(format!("{}: {e}", abs_path(&t.root, &t.rel).display())),
        }
    }
    out.done = assets.len();
    Ok(out)
}

/// Sicherung des Originals vor der ersten Aenderung (gibt es schon eine, bleibt sie – sie ist das Original)
pub fn backup(c: &Connection, asset: i64, root_id: i64, root: &str, rel: &str, batch: i64) -> Result<()> {
    let have: i64 = c.query_row(
        "SELECT COUNT(*) FROM trash WHERE kind='backup' AND asset_id=? AND root_id=? AND rel_path=?",
        params![asset, root_id, rel],
        |r| r.get(0),
    )?;
    if have > 0 {
        return Ok(());
    }
    let src = abs_path(root, rel);
    let trel = free_rel(root, &trash_rel(c, root, rel)?)?;
    fsops::copy_verified(&src, &abs_path(root, &trel))?;
    let md = std::fs::metadata(&src)?;
    c.execute(
        "INSERT INTO trash(asset_id, root_id, rel_path, trash_rel, size, mtime, batch, deleted, kind, xform) VALUES(?,?,?,?,?,?,?,?,'backup',?)",
        params![asset, root_id, rel, trel, md.len() as i64, fsops::mtime_ms(&src).unwrap_or(0), batch, now_ms(), serde_json::to_string(&crate::edit::XF_ID)?],
    )?;
    Ok(())
}

/// Sicherungen eines Vorgangs wieder entfernen (Bearbeitung zurueckgenommen)
pub fn drop_backups(c: &Connection, asset: i64, batch: i64) -> Result<()> {
    let rows: Vec<(i64, String, String)> = {
        let mut s = c.prepare("SELECT t.id, r.path, t.trash_rel FROM trash t JOIN root r ON r.id=t.root_id WHERE t.kind='backup' AND t.asset_id=? AND t.batch=?")?;
        let v = s.query_map(params![asset, batch], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
        v
    };
    for (id, root, trel) in rows {
        let _ = std::fs::remove_file(abs_path(&root, &trel));
        remove_empty(&root, &trel);
        c.execute("DELETE FROM trash WHERE id=?", [id])?;
    }
    Ok(())
}

/// Weitere Aenderung an einem Foto mit Sicherung: Umrechnung seit dem Original fortschreiben
pub fn compose(c: &Connection, asset: i64, t: &crate::edit::Xf) -> Result<()> {
    let rows: Vec<(i64, Option<String>)> = {
        let mut s = c.prepare("SELECT id, xform FROM trash WHERE kind='backup' AND asset_id=?")?;
        let v = s.query_map([asset], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        v
    };
    for (id, x) in rows {
        let old: crate::edit::Xf = x.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(crate::edit::XF_ID);
        let n = crate::edit::xf_then(&old, t);
        c.execute("UPDATE trash SET xform=? WHERE id=?", params![serde_json::to_string(&n)?, id])?;
    }
    Ok(())
}

/// Endgueltig loeschen (lokal: Windows-Papierkorb)
pub fn purge(c: &mut Connection, ids: Option<&[i64]>) -> Result<Outcome> {
    purge_with(c, ids, true)
}

fn purge_with(c: &mut Connection, ids: Option<&[i64]>, recycle: bool) -> Result<Outcome> {
    let rows = select(c, ids, None)?;
    let mut out = Outcome::default();
    for t in rows {
        let (tid, root, rel, trel) = (t.id, t.root, t.rel, t.trel);
        let p = abs_path(&root, &trel);
        let res = if !p.exists() {
            Ok(())
        } else if recycle {
            fsops::remove_original(&p, fsops::NoTrash::Delete).map(|_| ())
        } else {
            std::fs::remove_file(&p).map_err(Into::into)
        };
        match res {
            Ok(()) => {
                c.execute("DELETE FROM trash WHERE id=?", [tid])?;
                out.done += 1;
                remove_empty(&root, &trel);
            }
            Err(e) => out.failed.push(format!("{}: {e}", abs_path(&root, &rel).display())),
        }
    }
    Ok(out)
}

/// leer gewordene Ordner im Papierkorb entfernen (bis einschliesslich .unforget-papierkorb)
fn remove_empty(root: &str, trel: &str) {
    let stop = abs_path(root, trel.split('/').next().unwrap_or(DIR));
    let mut d: Option<PathBuf> = abs_path(root, trel).parent().map(Path::to_path_buf);
    while let Some(p) = d {
        if !p.starts_with(&stop) || std::fs::remove_dir(&p).is_err() {
            break;
        }
        if p == stop {
            break;
        }
        d = p.parent().map(Path::to_path_buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_restore_purge() {
        let base = std::env::temp_dir().join(format!("uf-trash-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let lib = base.join("lib");
        std::fs::create_dir_all(lib.join("2024")).unwrap();
        std::fs::write(lib.join("2024/a.jpg"), b"aaa").unwrap();
        std::fs::write(lib.join("b.jpg"), b"bbb").unwrap();
        let db = crate::db::Db::open(&base.join("t.db")).unwrap();
        let mut c = db.conn().unwrap();
        let root = lib.display().to_string();
        c.execute("INSERT INTO root(id, path, added) VALUES(1, ?, 0)", [&root]).unwrap();
        for (id, rel, dir) in [(1, "2024/a.jpg", "2024"), (2, "b.jpg", "")] {
            c.execute(
                "INSERT INTO asset(id, hash, size, kind, taken_at, day, created, updated) VALUES(?, ?, 3, 'photo', 0, 20240101, 0, 0)",
                params![id, format!("h{id}")],
            )
            .unwrap();
            c.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(?, 1, ?, ?, 3, 0)", params![id, rel, dir]).unwrap();
        }
        let o = delete(&mut c, &[1, 2]).unwrap();
        assert_eq!((o.done, o.failed.len()), (2, 0));
        assert!(!lib.join("2024/a.jpg").exists() && lib.join(".unforget-papierkorb/2024/a.jpg").exists());
        assert_eq!(list(&c).unwrap().len(), 2);
        let n: i64 = c.query_row("SELECT COUNT(*) FROM file", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        // alter Platz belegt -> a_2.jpg
        std::fs::write(lib.join("2024/a.jpg"), b"new").unwrap();
        let o = restore(&mut c, &crate::thumbs::Cache::new(&base.join("cache")), None, Some(o.batch)).unwrap();
        assert_eq!(o.done, 2);
        assert!(lib.join("2024/a_2.jpg").exists() && lib.join("b.jpg").exists());
        assert!(!lib.join(".unforget-papierkorb").exists(), "leerer Papierkorb-Ordner wird entfernt");
        let rel: String = c.query_row("SELECT rel_path FROM file WHERE asset_id=1", [], |r| r.get(0)).unwrap();
        assert_eq!(rel, "2024/a_2.jpg");
        // endgueltig
        delete(&mut c, &[2]).unwrap();
        // im Test ohne Windows-Papierkorb (sonst landet die Testdatei dort)
        let o = purge_with(&mut c, None, false).unwrap();
        assert_eq!(o.done, 1);
        assert!(!lib.join(".unforget-papierkorb/b.jpg").exists() && list(&c).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }
}
