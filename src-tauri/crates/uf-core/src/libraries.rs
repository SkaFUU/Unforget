// Bibliotheken am PC: welche Fotos/Dokumente die Ansichten zeigen (Fotos, Karte, Dokumente, Personen, Alben).
// Eine Bibliothek ist eine benannte Gruppe von Ordnern:
//   „Dieser PC“ (pc)        – alle Bibliotheksordner (root), soweit sie nicht zu einer spezielleren gehoeren
//   je Handy (phone:<id>)   – dessen Ordner im Sync-Zielordner (syncTarget/<Geraeteordner>), von selbst
//   eigene (lib:<id>)       – Tabellen library/library_dir (z. B. „NAS“, auch UNC-Pfade), lokal, nie abgeglichen
// Jede Datei gehoert zu genau einer Bibliothek: der mit dem laengsten passenden Ordner (die speziellste gewinnt) –
// so zeigt ein NAS-Ordner, der die Handy-Sicherung enthaelt, deren Fotos nicht doppelt. Ein Foto mit Dateien in
// mehreren gewaehlten Bibliotheken erscheint einmal. Gewaehlt wird lokal (Einstellung libSel, leer = alle).
use crate::db;
use crate::library::norm_path;
use anyhow::{bail, Result};
use rusqlite::{params, Connection};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;

#[derive(Serialize, Debug, Clone)]
pub struct Lib {
    /// pc | phone:<Geraet> | lib:<id>
    pub key: String,
    pub name: String,
    /// pc | phone | custom
    pub kind: String,
    pub dirs: Vec<String>,
    /// mindestens ein Ordner erreichbar (sonst: NAS aus, Fotos grau)
    pub online: bool,
    /// Fotos/Dokumente darin
    pub count: usize,
}

fn online(dirs: &[String]) -> bool {
    dirs.is_empty() || dirs.iter().any(|d| Path::new(d).exists())
}

/// Alle Bibliotheken (ohne Zaehlung)
pub fn list(c: &Connection) -> Result<Vec<Lib>> {
    let roots: Vec<String> = c.prepare("SELECT path FROM root ORDER BY path")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let mut out = vec![Lib { key: "pc".into(), name: String::new(), kind: "pc".into(), online: true, dirs: roots, count: 0 }];
    // je eigenem Handy: sein Ordner im Zielordner der Fotosicherung und die Ziele seiner Ordner-Regeln (syncrules.rs)
    let target = crate::syncwire::sync_target(c)?;
    for p in crate::syncwire::peers(c)?.into_iter().filter(|p| p.role == "phone") {
        let mut dirs = vec![];
        if let Some(t) = &target {
            let folder: Option<String> = c.query_row("SELECT folder FROM peer WHERE device=?", [&p.device], |r| r.get(0))?;
            let folder = crate::syncwire::safe_name(folder.as_deref().filter(|f| !f.trim().is_empty()).unwrap_or(&p.name));
            dirs.push(t.join(folder).to_string_lossy().to_string());
        }
        for d in crate::syncrules::targets(c, &p.device)? {
            if !dirs.iter().any(|x| norm_path(x) == norm_path(&d)) {
                dirs.push(d);
            }
        }
        if !dirs.is_empty() {
            out.push(Lib { key: format!("phone:{}", p.device), name: p.name.clone(), kind: "phone".into(), online: online(&dirs), dirs, count: 0 });
        }
    }
    let custom: Vec<(i64, String)> = c.prepare("SELECT id, name FROM library ORDER BY name COLLATE NOCASE")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    for (id, name) in custom {
        let dirs: Vec<String> = c.prepare("SELECT path FROM library_dir WHERE library_id=? ORDER BY path")?.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
        out.push(Lib { key: format!("lib:{id}"), name, kind: "custom".into(), online: online(&dirs), dirs, count: 0 });
    }
    // Server mit Konten (0.4): jede Freigabe, die das Konto in Fotos/Dokumenten sieht, ist eine Bibliothek; Mitglieder
    // sehen nur diese, Verwalter zusaetzlich die bisherigen (Bibliotheksordner ausserhalb der Freigaben)
    if let Some(s) = crate::nas::current() {
        if !s.admin {
            out.clear();
        }
        for (sh, _) in s.mine.iter().filter(|(sh, _)| sh.show) {
            let dirs = vec![sh.path.clone()];
            out.push(Lib { key: format!("share:{}", sh.id), name: sh.name.clone(), kind: "share".into(), online: online(&dirs), dirs, count: 0 });
        }
    }
    Ok(out)
}

/// Zu welcher Bibliothek gehoert jede Datei? -> je Bibliothek die Fotos/Dokumente (Asset-Ids)
pub fn assets_by_lib(c: &Connection, libs: &[Lib]) -> Result<HashMap<String, HashSet<i64>>> {
    // (Ordner, Bibliothek), laengster zuerst
    let mut pre: Vec<(String, &str)> = libs.iter().flat_map(|l| l.dirs.iter().map(move |d| (norm_path(d), l.key.as_str()))).filter(|(d, _)| !d.is_empty()).collect();
    // laengster Ordner zuerst; bei gleichem Ordner gehen Handy und eigene Bibliothek vor „Dieser PC“
    pre.sort_by_key(|(d, k)| (std::cmp::Reverse(d.len()), *k == "pc"));
    let mut out: HashMap<String, HashSet<i64>> = libs.iter().map(|l| (l.key.clone(), HashSet::new())).collect();
    let mut s = c.prepare("SELECT f.asset_id, r.path, f.rel_path FROM file f JOIN root r ON r.id=f.root_id")?;
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let full = norm_path(&format!("{}/{}", r.get::<_, String>(1)?.trim_end_matches(['/', '\\']), r.get::<_, String>(2)?));
        let lib = pre.iter().find(|(d, _)| full.len() > d.len() && full.starts_with(d.as_str()) && full.as_bytes()[d.len()] == b'/').map(|x| x.1).unwrap_or("pc");
        if let Some(set) = out.get_mut(lib) {
            set.insert(id);
        }
    }
    Ok(out)
}

/// Schluessel der Auswahl: am Server mit mehreren Konten je Konto (libSel:<Konto>), sonst libSel
pub fn sel_key() -> String {
    match crate::nas::current() {
        Some(s) => format!("libSel:{}", s.account),
        None => "libSel".into(),
    }
}

/// Gewaehlte Bibliotheken (Einstellung libSel; leer = alle)
pub fn selected(c: &Connection) -> Result<Vec<String>> {
    Ok(db::setting_get(c, &sel_key())?.and_then(|v| serde_json::from_value::<Vec<String>>(v).ok()).unwrap_or_default())
}

/// Fotos/Dokumente der gewaehlten Bibliotheken; None = keine Auswahl (alles zeigen). Am Server mit Konten zusaetzlich
/// nur, was das Konto sehen darf (nas.rs).
pub fn view_ids(c: &Connection) -> Result<Option<HashSet<i64>>> {
    let sel = sel_ids(c)?;
    match crate::nas::current() {
        None => Ok(sel),
        Some(s) => {
            let vis = s.visible_ids(c)?;
            Ok(Some(match sel {
                None => (*vis).clone(),
                Some(x) => x.intersection(&vis).copied().collect(),
            }))
        }
    }
}

fn sel_ids(c: &Connection) -> Result<Option<HashSet<i64>>> {
    let sel = selected(c)?;
    if sel.is_empty() {
        return Ok(None);
    }
    let libs = list(c)?;
    // gewaehlte, die es nicht mehr gibt (Handy getrennt, Bibliothek geloescht): ignorieren; bleibt nichts -> alles
    let sel: Vec<&String> = sel.iter().filter(|k| libs.iter().any(|l| &l.key == *k)).collect();
    if sel.is_empty() {
        return Ok(None);
    }
    let by = assets_by_lib(c, &libs)?;
    let mut set = HashSet::new();
    for k in sel {
        if let Some(s) = by.get(k.as_str()) {
            set.extend(s.iter().copied());
        }
    }
    Ok(Some(set))
}

/// Fotos/Dokumente, deren Dateien alle in gerade nicht erreichbaren Ordnern liegen (NAS aus): grau, Oeffnen mit Hinweis
pub fn offline_ids(c: &Connection) -> Result<HashSet<i64>> {
    let roots: Vec<(i64, String)> = c.prepare("SELECT id, path FROM root")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let down: HashSet<i64> = roots.iter().filter(|(_, p)| !Path::new(p).exists()).map(|x| x.0).collect();
    if down.is_empty() {
        return Ok(HashSet::new());
    }
    let mut on: HashSet<i64> = HashSet::new();
    let mut off: HashSet<i64> = HashSet::new();
    let mut s = c.prepare("SELECT asset_id, root_id FROM file")?;
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        let (a, root): (i64, i64) = (r.get(0)?, r.get(1)?);
        if down.contains(&root) { off.insert(a); } else { on.insert(a); }
    }
    Ok(off.difference(&on).copied().collect())
}

/// Mit Zaehlung (fuer die Auswahl oben)
pub fn list_counted(c: &Connection) -> Result<Vec<Lib>> {
    let mut libs = list(c)?;
    let by = assets_by_lib(c, &libs)?;
    // am Server mit Konten nur zaehlen, was das Konto sieht
    let vis = match crate::nas::current() {
        Some(s) => Some(s.visible_ids(c)?),
        None => None,
    };
    for l in &mut libs {
        l.count = by.get(&l.key).map(|s| vis.as_ref().map(|v| s.iter().filter(|i| v.contains(i)).count()).unwrap_or(s.len())).unwrap_or(0);
    }
    Ok(libs)
}

/// Eigene Bibliothek anlegen (id None) oder aendern: Name und Ordner. Ordner, die noch nicht eingelesen werden,
/// kommen als Bibliotheksordner dazu (voll einlesen). Rueckgabe: id
pub fn save(c: &Connection, id: Option<i64>, name: &str, dirs: &[String]) -> Result<i64> {
    let name = name.trim();
    if name.is_empty() {
        bail!("Name fehlt");
    }
    let dirs: Vec<String> = dirs.iter().map(|d| d.trim().trim_end_matches(['/', '\\']).to_string()).filter(|d| !d.is_empty()).collect();
    let tx = c.unchecked_transaction()?;
    let id = match id {
        Some(id) => {
            tx.execute("UPDATE library SET name=?2 WHERE id=?1", params![id, name])?;
            tx.execute("DELETE FROM library_dir WHERE library_id=?", [id])?;
            id
        }
        None => {
            tx.execute("INSERT INTO library(name, created) VALUES(?, ?)", params![name, db::now_ms()])?;
            tx.last_insert_rowid()
        }
    };
    for d in &dirs {
        tx.execute("INSERT OR IGNORE INTO library_dir(library_id, path) VALUES(?, ?)", params![id, d])?;
    }
    tx.commit()?;
    // noch nicht eingelesen (weder selbst noch innerhalb eines Bibliotheksordners): aufnehmen
    let roots: Vec<String> = c.prepare("SELECT path FROM root")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for d in &dirs {
        let nd = norm_path(d);
        let inside = roots.iter().map(|r| norm_path(r)).any(|r| nd == r || nd.starts_with(&format!("{r}/")));
        if !inside {
            crate::library::add_root(c, d)?;
        }
    }
    Ok(id)
}

/// Eigene Bibliothek loeschen – nur aus Unforget (die Ordner bleiben eingelesen, „Dieser PC“ zeigt sie dann)
pub fn delete(c: &Connection, id: i64) -> Result<()> {
    c.execute("DELETE FROM library WHERE id=?", [id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// „Dieser PC“, Handy (Sync-Ordner) und „NAS“ (enthaelt den Sync-Ordner): speziellste gewinnt, nichts doppelt;
    /// Auswahl einzeln und mehrfach; nicht erreichbarer Ordner -> offline
    #[test]
    fn libraries_assign() {
        let dir = std::env::temp_dir().join(format!("uf-libs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db = db::Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        let nas = dir.join("nas");
        let ziel = nas.join("Handy-Sicherung");
        std::fs::create_dir_all(ziel.join("Pixel")).unwrap();
        let pc = dir.join("fotos");
        std::fs::create_dir_all(&pc).unwrap();
        db::setting_set(&c, "syncTarget", &serde_json::json!(ziel.to_string_lossy())).unwrap();
        crate::syncwire::add_peer(&c, "ph1", "Pixel", "phone", &[0u8; 32], None, "mine").unwrap();
        c.execute("UPDATE peer SET folder='Pixel'", []).unwrap();
        c.execute("INSERT INTO root(id, path, added) VALUES(1, ?, 1), (2, ?, 1), (3, 'Q:/weg', 1)", params![pc.to_string_lossy(), nas.to_string_lossy()]).unwrap();
        for (id, root, rel) in [(1, 1, "a.jpg"), (2, 2, "urlaub/b.jpg"), (3, 2, "Handy-Sicherung/Pixel/2024/05/c.jpg"), (4, 1, "d.jpg"), (5, 3, "x.jpg")] {
            c.execute("INSERT INTO asset(id, hash, size, kind, taken_at, day, created, updated) VALUES(?1, ?1, 1, 'photo', 0, 1, 0, 0)", [id]).unwrap();
            c.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(?, ?, ?, '', 1, 0)", params![id, root, rel]).unwrap();
        }
        // Foto 4 liegt zusaetzlich am NAS
        c.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(4, 2, 'urlaub/d.jpg', '', 1, 0)", []).unwrap();
        let nid = save(&c, None, "NAS", &[nas.to_string_lossy().to_string()]).unwrap();
        let libs = list_counted(&c).unwrap();
        let cnt = |k: &str| libs.iter().find(|l| l.key == k).unwrap().count;
        let nkey = format!("lib:{nid}");
        assert_eq!((cnt("pc"), cnt("phone:ph1"), cnt(&nkey)), (3, 1, 2), "{libs:?}");
        let ids = |sel: &[&str]| {
            db::setting_set(&c, "libSel", &serde_json::json!(sel)).unwrap();
            let mut v: Vec<i64> = view_ids(&c).unwrap().map(|s| s.into_iter().collect()).unwrap_or_default();
            v.sort();
            v
        };
        assert_eq!(ids(&["phone:ph1"]), vec![3], "Handy-Sicherung nur beim Handy");
        assert_eq!(ids(&[nkey.as_str()]), vec![2, 4], "NAS ohne die Handy-Sicherung");
        assert_eq!(ids(&["pc", nkey.as_str()]), vec![1, 2, 4, 5], "Foto 4 einmal");
        db::setting_set(&c, "libSel", &serde_json::json!([])).unwrap();
        assert!(view_ids(&c).unwrap().is_none(), "keine Auswahl = alles");
        // Ordner-Regel des Handys mit Ziel am NAS (urlaub): gehoert dann zur Handy-Bibliothek (genauerer Ordner)
        let regel = nas.join("urlaub").to_string_lossy().to_string();
        crate::syncrules::save_rule(&c, "ph1", None, "/storage/emulated/0/DCIM/Urlaub", &regel, "Urlaub", true).unwrap();
        let ph = list(&c).unwrap().into_iter().find(|l| l.key == "phone:ph1").unwrap();
        assert!(ph.dirs.contains(&regel), "{ph:?}");
        assert_eq!(ids(&["phone:ph1"]), vec![2, 3, 4], "Regel-Ziel beim Handy");
        db::setting_set(&c, "libSel", &serde_json::json!([])).unwrap();
        c.execute("DELETE FROM change WHERE kind='sync_rule'", []).unwrap();
        // nicht erreichbar: Foto 5 offline
        assert_eq!(offline_ids(&c).unwrap().into_iter().collect::<Vec<_>>(), vec![5]);
        // loeschen: nur aus Unforget, Ordner bleiben eingelesen -> wieder bei „Dieser PC“
        delete(&c, nid).unwrap();
        assert!(c.query_row("SELECT COUNT(*) FROM root WHERE id=2", [], |r| r.get::<_, i64>(0)).unwrap() == 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
