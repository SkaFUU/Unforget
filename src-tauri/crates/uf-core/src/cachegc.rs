// Verwaiste Bilder im App-Speicher aufraeumen (0.2.0): Vorschaubilder, grosse Vorschauen, Gesichtsbilder,
// Seitenbilder und Scan-Ansichten von Fotos/Dokumenten, die keine Datei mehr in der Bibliothek haben (am PC/Handy
// geloescht, Ordner entfernt) und nicht im Papierkorb von Unforget liegen. Der Eintrag selbst bleibt (Namen,
// Gesichter-Zuordnung) – taucht die Datei wieder auf, entstehen die Bilder neu (thumb=0, Gesichter/Text neu; die
// Namen gehen dabei ueber die Position auf die neu erkannten Gesichter ueber, index::store_faces).
// Ein gerade nicht erreichbarer Ordner (NAS aus) behaelt seine Dateizeilen – dessen Bilder bleiben also.
use crate::thumbs::Cache;
use anyhow::Result;
use rusqlite::Connection;
use std::collections::HashSet;

/// Unterordner im Speicher, deren Dateien mit dem Inhalts-Hash beginnen
pub const DIRS: [&str; 8] = ["thumbs", "previews", "faces", "facectx", "pages", "scan", "layer", "motion"];

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Gc {
    /// geloeschte Dateien und ihre Groesse
    pub files: usize,
    pub bytes: u64,
    /// Eintraege, deren Bilder beim Wiederauftauchen neu entstehen
    pub assets: usize,
}

/// Hashes, deren Bilder bleiben: mit Datei in der Bibliothek oder im Papierkorb
fn live(c: &Connection) -> Result<HashSet<String>> {
    let mut s = c.prepare(
        "SELECT a.hash FROM asset a WHERE EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id) OR EXISTS(SELECT 1 FROM trash t WHERE t.asset_id=a.id)",
    )?;
    let v = s.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<_, _>>()?;
    Ok(v)
}

/// Aufraeumen. Ohne Treffer passiert nichts.
pub fn run(c: &Connection, cache: &Cache) -> Result<Gc> {
    let keep = live(c)?;
    let mut g = Gc::default();
    // Eintraege ohne Datei: beim Wiederauftauchen Bilder neu machen
    {
        let mut s = c.prepare(
            "SELECT a.id, a.hash FROM asset a WHERE NOT EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id)
               AND NOT EXISTS(SELECT 1 FROM trash t WHERE t.asset_id=a.id)
               AND (a.thumb<>0 OR EXISTS(SELECT 1 FROM job j WHERE j.asset_id=a.id AND j.step IN ('faces','text')))",
        )?;
        let dead: Vec<(i64, String)> = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        for (id, hash) in dead {
            if keep.contains(&hash) {
                continue; // gleicher Inhalt hat noch eine Datei (anderer Eintrag)
            }
            c.execute("UPDATE asset SET thumb=0 WHERE id=?", [id])?;
            c.execute("DELETE FROM job WHERE asset_id=? AND step IN ('faces','text')", [id])?;
            g.assets += 1;
        }
    }
    for d in DIRS {
        let dir = cache.root.join(d);
        let Ok(subs) = std::fs::read_dir(&dir) else { continue };
        for sub in subs.flatten() {
            let Ok(files) = std::fs::read_dir(sub.path()) else { continue };
            for f in files.flatten() {
                let name = f.file_name().to_string_lossy().to_string();
                let hash = name.get(..32).filter(|h| h.chars().all(|ch| ch.is_ascii_hexdigit()));
                let Some(hash) = hash else { continue };
                if keep.contains(hash) {
                    continue;
                }
                let n = f.metadata().map(|m| m.len()).unwrap_or(0);
                if std::fs::remove_file(f.path()).is_ok() {
                    g.files += 1;
                    g.bytes += n;
                }
            }
            let _ = std::fs::remove_dir(sub.path()); // nur wenn leer
        }
    }
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    #[test]
    fn orphans_removed_live_and_trash_kept() {
        let d = std::env::temp_dir().join(format!("uf-cachegc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let db = Db::open(&d.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        let cache = Cache::new(&d.join("cache"));
        let h = |i: u8| format!("{:032x}", i as u128 * 0x1111);
        c.execute("INSERT INTO root(id, path, added) VALUES(1, 'C:/Fotos', 1)", []).unwrap();
        // 1 = mit Datei, 2 = Datei weg (verwaist), 3 = im Papierkorb
        for (id, hh) in [(1, h(1)), (2, h(2)), (3, h(3))] {
            c.execute("INSERT INTO asset(id, hash, size, kind, taken_at, day, created, updated, thumb) VALUES(?, ?, 1, 'photo', 0, 1, 0, 0, 1)", rusqlite::params![id, hh]).unwrap();
        }
        c.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(1, 1, 'a.jpg', '', 1, 0)", []).unwrap();
        c.execute("INSERT INTO trash(asset_id, root_id, rel_path, trash_rel, size, mtime, batch, deleted, kind) VALUES(3, 1, 'c.jpg', '.unforget-papierkorb/c.jpg', 1, 0, 1, 1, 'deleted')", []).unwrap();
        c.execute("INSERT INTO job(asset_id, step, ver, state) VALUES(2, 'faces', 1, 1)", []).unwrap();
        let put = |p: std::path::PathBuf| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"jpg").unwrap();
            p
        };
        let mut kept = vec![];
        let mut gone = vec![];
        for i in [1u8, 3] {
            kept.push(put(cache.thumb_path(&h(i))));
            kept.push(put(cache.face_path(&h(i), 0)));
        }
        gone.push(put(cache.thumb_path(&h(2))));
        gone.push(put(cache.preview_path(&h(2))));
        gone.push(put(cache.face_path(&h(2), 0)));
        gone.push(put(cache.face_ctx_path(&h(2), 1)));
        gone.push(put(cache.root.join("pages").join(&h(2)[..2]).join(format!("{}_1.jpg", h(2)))));
        gone.push(put(cache.root.join("scan").join(&h(2)[..2]).join(format!("{}.none", h(2)))));
        // Reste eines ganz entfernten Eintrags (gibt es gar nicht mehr)
        gone.push(put(cache.thumb_path(&h(9))));
        // fremde Datei ohne Hash-Namen bleibt
        let other = put(cache.root.join("thumbs").join("xx").join("liesmich.txt"));
        let g = run(&c, &cache).unwrap();
        assert_eq!((g.files, g.assets), (gone.len(), 1), "{g:?}");
        assert!(gone.iter().all(|p| !p.exists()));
        assert!(kept.iter().all(|p| p.exists()));
        assert!(other.exists());
        let (thumb, jobs): (i64, i64) = c.query_row("SELECT thumb, (SELECT COUNT(*) FROM job WHERE asset_id=2) FROM asset WHERE id=2", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((thumb, jobs), (0, 0), "taucht die Datei wieder auf, entstehen die Bilder neu");
        // zweiter Lauf: nichts mehr zu tun
        assert_eq!(run(&c, &cache).unwrap(), Gc::default());
        drop(c);
        drop(db);
        let _ = std::fs::remove_dir_all(&d);
    }
}
