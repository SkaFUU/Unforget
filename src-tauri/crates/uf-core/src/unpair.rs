// Handy am PC trennen (0.2.0), drei Stufen:
//   Keep   „Nur trennen“: alles bleibt (Fotos, Regeln, Auftraege, Ordner), nur der Schluessel ist weg – Regeln ruhen.
//          Wird dasselbe Handy wieder gekoppelt, geht es nahtlos weiter (gleiche Kennung, gleicher Ordner).
//   Forget „… und aus Unforget entfernen“: seine Ordner (Handy-Bibliothek: Fotosicherung, Regel-Ziele) kommen aus dem
//          Index und werden nicht wieder eingelesen (excludeDirs); Regeln, Auftraege, Empfangenes, Ordnerliste weg.
//          Die Dateien auf der Platte bleiben. Die Eintraege der Fotos bleiben (ohne Datei unsichtbar) – so bleiben
//          Alben, Favoriten und Namen der gemeinsamen Bibliothek; Alben ohne Fotos stehen leer da.
//          keep_people = false: Personen, die danach kein Foto mit Datei mehr haben, samt Training entfernen.
//   Purge  „… und Sicherungsordner loeschen“: zusaetzlich die Dateien, die Unforget von diesem Handy empfangen hat
//          (Fotosicherung, Regeln, Einmal-Auftraege), in den Papierkorb: Windows-Papierkorb, wo es einen gibt, sonst
//          (NAS) in den Ordner .unforget-papierkorb daneben. Nie fremde Dateien, nie endgueltig. Ist ein Ziel nicht
//          erreichbar, ist diese Stufe gesperrt (plan.reachable).
use crate::db;
use crate::library::path_inside;
use anyhow::{bail, Result};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Keep,
    Forget,
    Purge,
}

/// Was beim Trennen betroffen waere (fuer die Abfrage)
#[derive(Debug, Clone, Serialize, Default)]
pub struct Plan {
    /// Ordner der Handy-Bibliothek
    pub dirs: Vec<String>,
    /// Dateien, die Unforget von diesem Handy empfangen hat (und es noch gibt)
    pub files: usize,
    pub bytes: u64,
    /// alle Ordner erreichbar (sonst kein Loeschen)
    pub reachable: bool,
    /// Fotos/Dokumente im Index unter diesen Ordnern
    pub indexed: usize,
    /// ein Ordner ohne Windows-Papierkorb (NAS, USB): Geloeschtes kommt dort in .unforget-papierkorb daneben
    pub remote: bool,
}

/// Ausgeschlossene Ordner (Einstellung excludeDirs: [{ device, path }])
pub fn excluded(c: &Connection) -> Result<Vec<String>> {
    Ok(excl_rows(c)?.into_iter().map(|(_, p)| p).collect())
}
fn excl_rows(c: &Connection) -> Result<Vec<(String, String)>> {
    let v = db::setting_get(c, "excludeDirs")?.unwrap_or(Value::Null);
    Ok(v.as_array()
        .map(|a| a.iter().filter_map(|x| Some((x.get("device")?.as_str()?.to_string(), x.get("path")?.as_str()?.to_string()))).collect())
        .unwrap_or_default())
}
fn set_excl(c: &Connection, rows: &[(String, String)]) -> Result<()> {
    db::setting_set(c, "excludeDirs", &json!(rows.iter().map(|(d, p)| json!({ "device": d, "path": p })).collect::<Vec<_>>()))
}

/// Ordner nicht (mehr) einlesen (Handy: neuer Ordner „nicht anzeigen“)
pub fn exclude_dir(c: &Connection, device: &str, path: &str) -> Result<()> {
    let mut rows = excl_rows(c)?;
    if !rows.iter().any(|(_, p)| p.eq_ignore_ascii_case(path)) {
        rows.push((device.into(), path.into()));
        set_excl(c, &rows)?;
    }
    Ok(())
}

/// Ausnahme wieder aufheben
pub fn include_dir(c: &Connection, path: &str) -> Result<()> {
    let rows = excl_rows(c)?;
    let keep: Vec<_> = rows.iter().filter(|(_, p)| !p.eq_ignore_ascii_case(path)).cloned().collect();
    if keep.len() != rows.len() {
        set_excl(c, &keep)?;
    }
    Ok(())
}

/// Dateien, die von diesem Handy kamen (empfangene Fotos, Regeln/Auftraege) und noch da sind
fn received_files(c: &Connection, device: &str) -> Result<Vec<PathBuf>> {
    let mut set = BTreeSet::new();
    let mut s = c.prepare("SELECT path FROM received WHERE device=?")?;
    for p in s.query_map([device], |r| r.get::<_, String>(0))? {
        set.insert(p?);
    }
    let mut s = c.prepare("SELECT pc_path FROM sync_file WHERE device=? AND hash NOT LIKE 'qh:%'")?;
    for p in s.query_map([device], |r| r.get::<_, String>(0))? {
        set.insert(p?);
    }
    Ok(set.into_iter().map(PathBuf::from).filter(|p| p.is_file()).collect())
}

pub fn plan(c: &Connection, device: &str) -> Result<Plan> {
    let dirs = crate::libraries::list(c)?.into_iter().find(|l| l.key == format!("phone:{device}")).map(|l| l.dirs).unwrap_or_default();
    let files = received_files(c, device)?;
    let bytes = files.iter().map(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)).sum();
    let reachable = dirs.iter().all(|d| crate::syncwire::reachable(Path::new(d)));
    let indexed = crate::library::ids_in_dirs(c, &dirs)?.map(|s| s.len()).unwrap_or(0);
    let remote = dirs.iter().any(|d| !crate::platform::has_recycle_bin(Path::new(d)));
    Ok(Plan { dirs, files: files.len(), bytes, reachable, indexed, remote })
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Done {
    /// Dateizeilen aus dem Index genommen
    pub unindexed: usize,
    /// entfernte Personen (keep_people = false)
    pub people: usize,
    /// in den Papierkorb gelegte Dateien
    pub trashed: usize,
    pub bytes: u64,
}

/// Trennen in der gewaehlten Stufe
pub fn unpair(c: &mut Connection, device: &str, level: Level, keep_people: bool) -> Result<Done> {
    unpair_with(c, device, level, keep_people, true)
}

/// system_bin = false: nie den Windows-Papierkorb (Tests), immer .unforget-papierkorb daneben
fn unpair_with(c: &mut Connection, device: &str, level: Level, keep_people: bool, system_bin: bool) -> Result<Done> {
    let mut done = Done::default();
    if level == Level::Keep {
        // Schluessel weg (keine Anfragen mehr), alles andere bleibt
        c.execute("UPDATE peer SET key=x'' WHERE device=?", [device])?;
        return Ok(done);
    }
    let pl = plan(c, device)?;
    if level == Level::Purge && !pl.reachable {
        bail!("Ein Sicherungsordner ist gerade nicht erreichbar – Löschen geht erst, wenn er wieder da ist");
    }
    // 3. Stufe zuerst: empfangene Dateien in den Papierkorb (solange wir die Liste noch haben)
    if level == Level::Purge {
        for p in received_files(c, device)? {
            let n = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            if to_bin(&p, system_bin).is_ok() {
                done.trashed += 1;
                done.bytes += n;
            }
        }
        // leere Ordner der Sicherung entfernen (nur leere)
        for d in &pl.dirs {
            remove_empty_dirs(Path::new(d));
        }
    }
    let tx = c.transaction()?;
    // aus dem Index: Dateizeilen unter den Ordnern (Eintraege bleiben fuer Alben/Favoriten/Namen)
    if !pl.dirs.is_empty() {
        let mut s = tx.prepare("SELECT f.id, r.path, f.rel_path FROM file f JOIN root r ON r.id=f.root_id")?;
        let ids: Vec<i64> = s
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
            .filter_map(|r| r.ok())
            .filter(|(_, root, rel)| {
                let p = crate::library::abs_path(root, rel).to_string_lossy().to_string();
                pl.dirs.iter().any(|d| path_inside(&p, d))
            })
            .map(|(id, _, _)| id)
            .collect();
        drop(s);
        for id in &ids {
            tx.execute("DELETE FROM file WHERE id=?", [id])?;
        }
        done.unindexed = ids.len();
        // nicht wieder einlesen (beim erneuten Koppeln wieder frei, on_pair)
        let mut ex = excl_rows(&tx)?;
        for d in &pl.dirs {
            if !ex.iter().any(|(_, p)| crate::library::norm_path(p) == crate::library::norm_path(d)) {
                ex.push((device.to_string(), d.clone()));
            }
        }
        set_excl(&tx, &ex)?;
    }
    // Regeln, Auftraege, Empfangenes, Ordnerliste, Bericht – und die Kopplung selbst
    for r in crate::syncrules::list(&tx, Some(device))? {
        crate::syncrules::remove_rule(&tx, device, &r.uid)?;
    }
    for j in crate::syncrules::jobs(&tx, Some(device))? {
        crate::syncrules::forget_job(&tx, device, &j.uid)?;
    }
    for sql in ["DELETE FROM received WHERE device=?", "DELETE FROM phone_tree WHERE device=?", "DELETE FROM sync_file WHERE device=?", "DELETE FROM sync_progress WHERE device=?", "DELETE FROM peer WHERE device=?"] {
        tx.execute(sql, [device])?;
    }
    tx.execute("DELETE FROM setting WHERE key=?", [format!("syncReport:{device}")])?;
    // 1.2.6: festgehaltenes Ziel (eigene Freigabe später markiert) fällt mit der Kopplung weg
    tx.execute("DELETE FROM setting WHERE key=?", [format!("phoneBase:{device}")])?;
    if !keep_people {
        // Personen ohne ein einziges Foto mit Datei (samt Training) – Namen sonst bleiben (gemeinsame Bibliothek)
        let gone: Vec<i64> = tx
            .prepare(
                "SELECT p.id FROM person p WHERE NOT EXISTS(SELECT 1 FROM face_label l JOIN face f ON f.id=l.face_id
                   WHERE l.person_id=p.id AND l.state<>'rejected' AND EXISTS(SELECT 1 FROM file x WHERE x.asset_id=f.asset_id))",
            )?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for id in &gone {
            tx.execute("DELETE FROM face_label WHERE person_id=?", [id])?;
            tx.execute("DELETE FROM face_reject WHERE person_id=?", [id])?;
            tx.execute("DELETE FROM person_lib WHERE person_id=?", [id])?;
            tx.execute("DELETE FROM person WHERE id=?", [id])?;
        }
        done.people = gone.len();
    }
    tx.commit()?;
    Ok(done)
}

/// Erneut gekoppelt: ausgeschlossene Ordner dieses Handys wieder einlesen
pub fn on_pair(c: &Connection, device: &str) -> Result<()> {
    let ex = excl_rows(c)?;
    if ex.iter().any(|(d, _)| d == device) {
        set_excl(c, &ex.into_iter().filter(|(d, _)| d != device).collect::<Vec<_>>())?;
    }
    Ok(())
}

/// Datei in den Papierkorb: Windows-Papierkorb, sonst (NAS, Handy) in .unforget-papierkorb daneben
fn to_bin(p: &Path, system_bin: bool) -> Result<()> {
    if system_bin && crate::platform::has_recycle_bin(p) {
        return crate::platform::recycle(p);
    }
    let dir = p.parent().ok_or_else(|| anyhow::anyhow!("kein Ordner"))?.join(".unforget-papierkorb");
    std::fs::create_dir_all(&dir)?;
    let mut t = dir.join(p.file_name().unwrap_or_default());
    if t.exists() {
        t = crate::syncrules::free_name(&t);
    }
    std::fs::rename(p, t)?;
    Ok(())
}

fn remove_empty_dirs(d: &Path) {
    if let Ok(rd) = std::fs::read_dir(d) {
        for e in rd.flatten() {
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                remove_empty_dirs(&e.path());
            }
        }
    }
    let _ = std::fs::remove_dir(d);
}

/// Handy (1.2): ein geteiltes Foto ist angekommen – merken, von welchem Gerät (Kennung, nicht Name: zwei PCs koennen
/// gleich heissen, ein PC kann umbenannt werden)
pub fn shared_note(c: &Connection, device: &str, hash: &str, path: &Path) -> Result<()> {
    c.execute(
        "INSERT INTO shared_in(path, hash, device, at) VALUES(?1, ?2, ?3, ?4)
         ON CONFLICT(path) DO UPDATE SET hash = excluded.hash, device = excluded.device, at = excluded.at",
        (crate::library::norm_path(&path.to_string_lossy()), hash, device, db::now_ms()),
    )?;
    Ok(())
}

/// Geteilte Fotos im Ordner, aufgeteilt: von diesem Gerät (paths) / ohne Zuordnung (vor 1.2 empfangen: bleiben beim
/// Trennen liegen) / von anderen Geräten (zaehlen hier nicht)
#[derive(Debug, Default, Serialize)]
pub struct SharedSplit {
    pub files: usize,
    pub bytes: u64,
    pub legacy: usize,
    pub legacy_bytes: u64,
    #[serde(skip)]
    pub paths: Vec<String>,
}

pub fn shared_split(c: &Connection, dir: &Path, device: &str) -> Result<SharedSplit> {
    let mut st = c.prepare("SELECT path, device FROM shared_in")?;
    let known: std::collections::HashMap<String, String> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    let mut out = SharedSplit::default();
    for f in crate::syncrules::list_files(dir) {
        let full = dir.join(&f.rel).to_string_lossy().to_string();
        match known.get(&crate::library::norm_path(&full)) {
            Some(d) if d == device => {
                out.files += 1;
                out.bytes += f.size;
                out.paths.push(full);
            }
            Some(_) => {}
            None => {
                out.legacy += 1;
                out.legacy_bytes += f.size;
            }
        }
    }
    Ok(out)
}

/// Eintraege der Bibliothek zu genau diesen Dateien (nicht ganze Ordner)
pub fn ids_of_files(c: &Connection, paths: &[String]) -> Result<Vec<i64>> {
    let want: BTreeSet<String> = paths.iter().map(|p| crate::library::norm_path(p)).collect();
    let mut s = c.prepare("SELECT f.asset_id, r.path, f.rel_path FROM file f JOIN root r ON r.id=f.root_id")?;
    let mut ids = BTreeSet::new();
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        let full = format!("{}/{}", r.get::<_, String>(1)?.trim_end_matches(['/', '\\']), r.get::<_, String>(2)?);
        if want.contains(&crate::library::norm_path(&full)) {
            ids.insert(r.get::<_, i64>(0)?);
        }
    }
    Ok(ids.into_iter().collect())
}

/// Nach dem Trennen: Zuordnungen dieses Geräts vergessen
pub fn shared_forget(c: &Connection, device: &str) -> Result<()> {
    c.execute("DELETE FROM shared_in WHERE device = ?1", [device])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use rusqlite::params;

    struct T {
        dir: PathBuf,
        db: Db,
        ziel: PathBuf,
    }

    /// PC mit Zielordner (Bibliothek), Handy ph1 mit 2 empfangenen Fotos und einer Regel-Datei, eine fremde Datei im
    /// Handy-Ordner, ein Foto woanders; Album, Favorit, Personen
    fn setup(n: &str) -> T {
        let dir = std::env::temp_dir().join(format!("uf-unpair-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ziel = dir.join("Ziel");
        let handy = ziel.join("Pixel");
        std::fs::create_dir_all(handy.join("2024")).unwrap();
        std::fs::create_dir_all(handy.join("Doku")).unwrap();
        std::fs::create_dir_all(dir.join("Anderes")).unwrap();
        for (p, b) in [(handy.join("2024/a.jpg"), "aaa"), (handy.join("2024/b.jpg"), "bbbb"), (handy.join("Doku/x.pdf"), "pdf"), (handy.join("fremd.txt"), "f"), (dir.join("Anderes/c.jpg"), "cc")] {
            std::fs::write(p, b).unwrap();
        }
        let db = Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        db::setting_set(&c, "syncTarget", &json!(ziel.to_string_lossy())).unwrap();
        crate::syncwire::add_peer(&c, "ph1", "Pixel", "phone", &[1u8; 32], None, "mine").unwrap();
        c.execute("UPDATE peer SET folder='Pixel'", []).unwrap();
        c.execute("INSERT INTO root(id, path, added) VALUES(1, ?, 1), (2, ?, 1)", params![ziel.to_string_lossy(), dir.join("Anderes").to_string_lossy()]).unwrap();
        for (id, root, rel) in [(1, 1, "Pixel/2024/a.jpg"), (2, 1, "Pixel/2024/b.jpg"), (3, 2, "c.jpg")] {
            c.execute("INSERT INTO asset(id, hash, size, kind, taken_at, day, created, updated) VALUES(?1, ?1, 1, 'photo', 0, 1, 0, 0)", [id]).unwrap();
            c.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(?, ?, ?, '', 1, 0)", params![id, root, rel]).unwrap();
        }
        for (h, p) in [("1", handy.join("2024/a.jpg")), ("2", handy.join("2024/b.jpg"))] {
            c.execute("INSERT INTO received(hash, device, path, at, owner) VALUES(?, 'ph1', ?, 1, 'mine')", params![h, p.to_string_lossy()]).unwrap();
        }
        let uid = crate::syncrules::save_rule(&c, "ph1", None, "/storage/emulated/0/Documents", &handy.join("Doku").to_string_lossy(), "Doku", true).unwrap();
        c.execute("INSERT INTO sync_file(device, owner, rel, size, mtime, hash, pc_path, at) VALUES('ph1', ?, 'x.pdf', 3, 1, 'h', ?, 1)", params![format!("rule:{uid}"), handy.join("Doku/x.pdf").to_string_lossy()]).unwrap();
        // Album mit Foto 1, Favorit Foto 2; Person „Anna“ nur auf Foto 1, „Ben“ auch auf Foto 3 (bleibt)
        c.execute("INSERT INTO album(id, kind, title, updated) VALUES(1, 'manual', 'Urlaub', 1)", []).unwrap();
        c.execute("INSERT INTO album_asset(album_id, asset_id) VALUES(1, 1)", []).unwrap();
        c.execute("INSERT INTO fav(asset_id, added) VALUES(2, 1)", []).unwrap();
        c.execute("INSERT INTO person(id, name, updated) VALUES(1, 'Anna', 1), (2, 'Ben', 1)", []).unwrap();
        for (fid, asset, person) in [(1, 1, 1), (2, 1, 2), (3, 3, 2)] {
            c.execute("INSERT INTO face(id, asset_id, idx, emb, model_ver) VALUES(?, ?, ?, x'00', 1)", params![fid, asset, fid]).unwrap();
            c.execute("INSERT INTO face_label(face_id, person_id, state, updated) VALUES(?, ?, 'confirmed', 1)", params![fid, person]).unwrap();
        }
        drop(c);
        T { dir, db, ziel }
    }
    fn n(c: &Connection, sql: &str) -> i64 {
        c.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn level_keep_resumes_on_pair() {
        let t = setup("keep");
        let mut c = t.db.conn().unwrap();
        let pl = plan(&c, "ph1").unwrap();
        assert_eq!((pl.files, pl.bytes, pl.indexed, pl.reachable), (3, 10, 2, true), "{pl:?}");
        unpair(&mut c, "ph1", Level::Keep, true).unwrap();
        assert!(crate::syncwire::peer_key(&c, "ph1").unwrap().is_none(), "Schluessel weg: keine Anfragen mehr");
        assert!(!crate::syncwire::peer(&c, "ph1").unwrap().unwrap().paired);
        assert_eq!((n(&c, "SELECT COUNT(*) FROM file"), n(&c, "SELECT COUNT(*) FROM received")), (3, 2), "alles bleibt");
        assert_eq!(crate::syncrules::list(&c, Some("ph1")).unwrap().len(), 1, "Regel bleibt");
        // erneut gekoppelt (gleiche Kennung): Ordner und Regel wie vorher
        crate::syncwire::add_peer(&c, "ph1", "Pixel", "phone", &[2u8; 32], None, "mine").unwrap();
        on_pair(&c, "ph1").unwrap();
        assert_eq!(crate::syncwire::peer_folder(&c, "ph1").unwrap(), "Pixel");
        assert_eq!(crate::syncrules::active(&c, "ph1").unwrap().len(), 1);
        drop(c);
        let _ = std::fs::remove_dir_all(&t.dir);
    }

    #[test]
    fn level_forget_keeps_files_albums_names() {
        for keep_people in [true, false] {
            let t = setup(if keep_people { "fg1" } else { "fg0" });
            let mut c = t.db.conn().unwrap();
            let d = unpair(&mut c, "ph1", Level::Forget, keep_people).unwrap();
            assert_eq!(d.unindexed, 2);
            assert_eq!(n(&c, "SELECT COUNT(*) FROM file"), 1, "nur das Foto woanders bleibt im Index");
            assert_eq!(n(&c, "SELECT COUNT(*) FROM asset"), 3, "Eintraege bleiben");
            assert_eq!((n(&c, "SELECT COUNT(*) FROM album"), n(&c, "SELECT COUNT(*) FROM album_asset"), n(&c, "SELECT COUNT(*) FROM fav")), (1, 1, 1), "Alben/Favoriten bleiben");
            assert_eq!(n(&c, "SELECT COUNT(*) FROM peer") + n(&c, "SELECT COUNT(*) FROM received") + n(&c, "SELECT COUNT(*) FROM sync_file"), 0);
            assert!(crate::syncrules::list(&c, Some("ph1")).unwrap().is_empty(), "Regeln weg");
            assert!(t.ziel.join("Pixel/2024/a.jpg").exists() && t.ziel.join("Pixel/Doku/x.pdf").exists(), "Dateien bleiben");
            assert!(excluded(&c).unwrap().iter().any(|x| x.ends_with("Pixel")), "nicht wieder einlesen");
            // Anna hat kein Foto mit Datei mehr; Ben schon
            let people: Vec<String> = c.prepare("SELECT name FROM person ORDER BY name").unwrap().query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
            assert_eq!(people, if keep_people { vec!["Anna", "Ben"] } else { vec!["Ben"] }, "keep_people={keep_people}");
            assert_eq!(d.people, if keep_people { 0 } else { 1 });
            // erneut gekoppelt: Ordner werden wieder eingelesen
            on_pair(&c, "ph1").unwrap();
            assert!(excluded(&c).unwrap().is_empty());
            drop(c);
            let _ = std::fs::remove_dir_all(&t.dir);
        }
    }

    #[test]
    fn level_purge_only_received_into_bin() {
        let t = setup("pg");
        let mut c = t.db.conn().unwrap();
        let d = unpair_with(&mut c, "ph1", Level::Purge, true, false).unwrap();
        assert_eq!((d.trashed, d.bytes), (3, 10), "{d:?}");
        assert!(!t.ziel.join("Pixel/2024/a.jpg").exists() && !t.ziel.join("Pixel/Doku/x.pdf").exists());
        assert!(t.ziel.join("Pixel/fremd.txt").exists(), "fremde Datei bleibt");
        assert!(t.dir.join("Anderes/c.jpg").exists());
        // nicht endgueltig: hier (ohne Windows-Papierkorb) in .unforget-papierkorb daneben
        assert_eq!(std::fs::read(t.ziel.join("Pixel/2024/.unforget-papierkorb/a.jpg")).unwrap(), b"aaa");
        assert!(t.ziel.join("Pixel/Doku/.unforget-papierkorb/x.pdf").exists());
        drop(c);
        let _ = std::fs::remove_dir_all(&t.dir);
    }

    #[test]
    fn purge_locked_when_unreachable() {
        let t = setup("off");
        let mut c = t.db.conn().unwrap();
        db::setting_set(&c, "syncTarget", &json!("Q:\\weg\\Ziel")).unwrap();
        assert!(!plan(&c, "ph1").unwrap().reachable);
        assert!(unpair(&mut c, "ph1", Level::Purge, true).is_err());
        assert_eq!(n(&c, "SELECT COUNT(*) FROM peer"), 1, "nichts passiert");
        drop(c);
        let _ = std::fs::remove_dir_all(&t.dir);
    }

    /// 1.2: zwei PCs mit gleichem Namen teilen in denselben Ordner – Trennen betrifft nur die Fotos des einen (nach
    /// Kennung); vor 1.2 empfangene (ohne Zuordnung) werden getrennt gezaehlt und nie mitgenommen
    #[test]
    fn shared_by_device_id() {
        let dir = std::env::temp_dir().join(format!("uf-shared-split-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let base = dir.join("Geteilt");
        std::fs::create_dir_all(base.join("Urlaub")).unwrap();
        for (p, b) in [("Urlaub/a.jpg", "aa"), ("Urlaub/b.jpg", "bbb"), ("Urlaub/alt.jpg", "alt1")] {
            std::fs::write(base.join(p), b).unwrap();
        }
        let db = Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        shared_note(&c, "pcA", "ha", &base.join("Urlaub/a.jpg")).unwrap();
        shared_note(&c, "pcB", "hb", &base.join("Urlaub/b.jpg")).unwrap();
        let a = shared_split(&c, &base, "pcA").unwrap();
        assert_eq!((a.files, a.bytes, a.legacy, a.legacy_bytes), (1, 2, 1, 4));
        assert!(a.paths[0].ends_with("a.jpg"));
        let b = shared_split(&c, &base, "pcB").unwrap();
        assert_eq!((b.files, b.bytes), (1, 3));
        // nur genau diese Datei, nicht der ganze Ordner
        c.execute("INSERT INTO root(id, path, added) VALUES(1, ?, 1)", [base.to_string_lossy()]).unwrap();
        for (id, rel) in [(1, "Urlaub/a.jpg"), (2, "Urlaub/b.jpg"), (3, "Urlaub/alt.jpg")] {
            c.execute("INSERT INTO asset(id, hash, size, kind, taken_at, day, created, updated) VALUES(?1, ?1, 1, 'photo', 0, 1, 0, 0)", [id]).unwrap();
            c.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(?, 1, ?, '', 1, 0)", params![id, rel]).unwrap();
        }
        assert_eq!(ids_of_files(&c, &a.paths).unwrap(), vec![1]);
        // erneut empfangen (gleicher Pfad, anderes Gerät): Zuordnung wechselt
        shared_note(&c, "pcB", "ha", &base.join("Urlaub/a.jpg")).unwrap();
        assert_eq!(shared_split(&c, &base, "pcA").unwrap().files, 0);
        shared_forget(&c, "pcB").unwrap();
        assert_eq!(n(&c, "SELECT COUNT(*) FROM shared_in"), 0);
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
