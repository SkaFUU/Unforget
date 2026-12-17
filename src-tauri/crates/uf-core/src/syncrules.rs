// Sync-Explorer (0.2.0, Konzept docs/konzept-ordner-regeln.md): Handy-Ordner laufend auf den PC sichern (Regel) oder
// einmal kopieren (Auftrag, Handy -> PC oder PC -> Handy).
// Regeln und Auftraege stehen nur im Aenderungsprotokoll (changes.rs, Arten sync_rule und sync_job, Schluessel
// <Handy-Kennung>/<uid>) – so duerfen PC und Handy sie aendern, die neuere Aenderung gewinnt, und aeltere Versionen
// speichern sie nur. Lokal (DB v16): was angekommen ist (sync_file), Fortschritt (sync_progress), Ordnerliste des
// Handys (phone_tree, peer.tree_at/caps).
// Regeln: am PC Geloeschtes kommt wieder, solange es am Handy liegt (nicht: im Papierkorb von Unforget; Ziel nicht
// erreichbar -> nichts fehlt). Am Handy Geloeschtes bleibt am PC. Eine geaenderte Datei ersetzt die alte, die alte
// wandert in den Ordner .unforget-papierkorb daneben.
use crate::changes;
use crate::db;
use crate::library::norm_path;
use crate::syncwire::{reachable, safe_name};
use anyhow::{anyhow, bail, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Wurzel des Handy-Speichers
pub const PHONE_ROOT: &str = "/storage/emulated/0";
/// Ziel PC -> Handy ohne „Alle Dateien“
pub const PHONE_DOWNLOAD: &str = "/storage/emulated/0/Download/Unforget";
const INBOX: &str = ".unforget-eingang";
const TRASH_DIR: &str = ".unforget-papierkorb";

// ---------- Regeln und Auftraege ----------
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Rule {
    pub device: String,
    pub uid: String,
    /// Ordner am Handy (absolut, /storage/emulated/0/…)
    pub phone: String,
    /// Ziel am PC
    pub pc: String,
    /// Anzeigename (z. B. „Kamera“)
    pub name: String,
    pub on: bool,
    /// angelegt/geaendert (ms, aus dem Protokoll)
    pub at: i64,
    /// ueberlappt mit einer aelteren Regel (Name) – wird nicht angewandt
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflict: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Job {
    pub device: String,
    pub uid: String,
    /// up = Handy -> PC, down = PC -> Handy
    pub dir: String,
    pub src: String,
    pub dst: String,
    pub name: String,
    pub created: i64,
    pub cancelled: bool,
}

fn split_key(k: &str) -> Option<(&str, &str)> {
    k.split_once('/')
}

fn rows(c: &Connection, kind: &str) -> Result<Vec<(String, i64, Value)>> {
    let mut s = c.prepare("SELECT key, at, value FROM change WHERE kind=? AND value IS NOT NULL ORDER BY at, key")?;
    let v = s
        .query_map([kind], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)))?
        .filter_map(|r| r.ok())
        .filter_map(|(k, at, v)| serde_json::from_str::<Value>(&v).ok().filter(|v| !v.is_null()).map(|v| (k, at, v)))
        .collect();
    Ok(v)
}

/// Alle Regeln (eines Handys), aelteste zuerst; ueberlappende juengere sind markiert (conflict) und gelten nicht
pub fn list(c: &Connection, device: Option<&str>) -> Result<Vec<Rule>> {
    let mut out: Vec<Rule> = vec![];
    for (k, at, v) in rows(c, "sync_rule")? {
        let Some((dev, uid)) = split_key(&k) else { continue };
        if device.is_some_and(|d| d != dev) {
            continue;
        }
        let s = |n: &str| v.get(n).and_then(Value::as_str).unwrap_or_default().to_string();
        let mut r = Rule { device: dev.into(), uid: uid.into(), phone: s("phone"), pc: s("pc"), name: s("name"), on: v.get("on").and_then(Value::as_bool).unwrap_or(true), at, conflict: None };
        if r.phone.is_empty() || r.pc.is_empty() {
            continue;
        }
        if r.name.is_empty() {
            r.name = base_name(&r.phone);
        }
        // am Handy angelegt: „~/Name“ = im Zielordner des PCs unter dem Ordner dieses Handys (nur am PC aufloesbar)
        if let Some(rest) = r.pc.strip_prefix("~/") {
            if let Some(b) = crate::syncwire::phone_base(c, dev)? {
                r.pc = b.join(safe_name(rest)).to_string_lossy().to_string();
            }
        }
        // derselbe Ordner zweimal (z. B. „Neuer Ordner“ an Handy und PC zugleich beantwortet): die neuere Regel gilt
        out.retain(|o| !(o.device == r.device && path_parts(&o.phone) == path_parts(&r.phone)));
        if r.on {
            r.conflict = out.iter().find(|o| o.device == r.device && o.on && o.conflict.is_none() && overlaps(&o.phone, &r.phone)).map(|o| o.name.clone());
        }
        out.push(r);
    }
    Ok(out)
}

/// Regeln, die gerade gelten (an, ohne Ueberlappung)
pub fn active(c: &Connection, device: &str) -> Result<Vec<Rule>> {
    Ok(list(c, Some(device))?.into_iter().filter(|r| r.on && r.conflict.is_none()).collect())
}

pub fn rule(c: &Connection, device: &str, uid: &str) -> Result<Option<Rule>> {
    Ok(list(c, Some(device))?.into_iter().find(|r| r.uid == uid))
}

pub fn jobs(c: &Connection, device: Option<&str>) -> Result<Vec<Job>> {
    let mut out = vec![];
    for (k, at, v) in rows(c, "sync_job")? {
        let Some((dev, uid)) = split_key(&k) else { continue };
        if device.is_some_and(|d| d != dev) {
            continue;
        }
        let s = |n: &str| v.get(n).and_then(Value::as_str).unwrap_or_default().to_string();
        let dir = s("dir");
        if dir != "up" && dir != "down" {
            continue;
        }
        let created = v.get("created").and_then(Value::as_i64).unwrap_or(at);
        let mut name = s("name");
        if name.is_empty() {
            name = base_name(&s("src"));
        }
        // am Handy angelegt („Einmal übertragen“ im Reiter „Sichern“): „~/Name“ = im Sicherungsordner des PCs unter dem
        // Ordner dieses Handys (nur am PC auflösbar) – wie bei den Regeln
        let mut dst = s("dst");
        if dir == "up" {
            if let Some(rest) = dst.strip_prefix("~/") {
                if let Some(b) = crate::syncwire::phone_base(c, dev)? {
                    dst = b.join(safe_name(rest)).to_string_lossy().to_string();
                }
            }
        }
        out.push(Job { device: dev.into(), uid: uid.into(), dir, src: s("src"), dst, name, created, cancelled: v.get("cancelled").and_then(Value::as_bool).unwrap_or(false) });
    }
    Ok(out)
}

pub fn job(c: &Connection, device: &str, uid: &str) -> Result<Option<Job>> {
    Ok(jobs(c, Some(device))?.into_iter().find(|j| j.uid == uid))
}

fn new_uid() -> String {
    crate::syncwire::new_key()[..6].iter().map(|b| format!("{b:02x}")).collect()
}

/// letzter Teil eines Pfads (Anzeigename, wenn keiner angegeben ist)
pub fn base_name(p: &str) -> String {
    p.replace('\\', "/").trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_string()
}

fn path_parts(p: &str) -> Vec<String> {
    p.replace('\\', "/").split('/').filter(|x| !x.is_empty()).map(|x| x.to_lowercase()).collect()
}

/// Ueberlappen zwei Handy-Ordner? (gleich oder einer liegt im anderen; pfadweise, ohne Gross/klein)
pub fn overlaps(a: &str, b: &str) -> bool {
    let (x, y) = (path_parts(a), path_parts(b));
    let n = x.len().min(y.len());
    x[..n] == y[..n]
}

/// Ueberlappt ein (neuer) Handy-Ordner eine geltende Regel? Liefert den Hinweis
pub fn overlap_hint(c: &Connection, device: &str, phone: &str, except: Option<&str>) -> Result<Option<String>> {
    for r in active(c, device)? {
        if Some(r.uid.as_str()) == except || !overlaps(&r.phone, phone) {
            continue;
        }
        return Ok(Some(if path_parts(phone).len() >= path_parts(&r.phone).len() {
            format!("wird schon über „{}“ gesichert", r.name)
        } else {
            format!("enthält schon „{}“ – diese zuerst entfernen", r.name)
        }));
    }
    Ok(None)
}

/// Regel anlegen oder aendern (uid None = neu). Prueft Ueberlappung und Pfade.
pub fn save_rule(c: &Connection, device: &str, uid: Option<&str>, phone: &str, pc: &str, name: &str, on: bool) -> Result<String> {
    if !allowed_phone_dir(phone, true) {
        bail!("Dieser Ordner am Handy kann nicht gesichert werden");
    }
    if pc.trim().is_empty() {
        bail!("Kein Zielordner am PC");
    }
    if on {
        if let Some(h) = overlap_hint(c, device, phone, uid)? {
            bail!("{h}");
        }
    }
    let uid = uid.map(String::from).unwrap_or_else(new_uid);
    let name = if name.trim().is_empty() { base_name(phone) } else { name.trim().to_string() };
    changes::record(c, "sync_rule", &format!("{device}/{uid}"), Some(json!({ "phone": phone, "pc": pc.trim(), "name": name, "on": on, "layout": "mirror" })))?;
    Ok(uid)
}

/// Regel entfernen (die Dateien am PC bleiben); halbe Dateien weg
pub fn remove_rule(c: &Connection, device: &str, uid: &str) -> Result<()> {
    if let Some(r) = rule(c, device, uid)? {
        clean_owner_parts(Path::new(&r.pc), &format!("rule:{uid}"));
    }
    changes::record(c, "sync_rule", &format!("{device}/{uid}"), None)?;
    c.execute("DELETE FROM sync_file WHERE device=? AND owner=?", params![device, format!("rule:{uid}")])?;
    c.execute("DELETE FROM sync_progress WHERE device=? AND owner=?", params![device, format!("rule:{uid}")])?;
    Ok(())
}

/// Handy wird mit einem anderen PC verbunden: Die Regeln bleiben (an/aus, Handy-Ordner, Name), ihr Ziel wird „~/Name“
/// – das löst jeder PC in seinem eigenen Sicherungsordner auf (feste Pfade gehörten dem alten PC). Übertragungen
/// („einmal“) galten dem alten PC und werden aus der Liste genommen. Liefert die Zahl der umgestellten Regeln.
pub fn rehome(c: &Connection, device: &str) -> Result<usize> {
    let mut n = 0;
    for (k, _, v) in rows(c, "sync_rule")? {
        let Some((dev, uid)) = split_key(&k) else { continue };
        let pc = v.get("pc").and_then(Value::as_str).unwrap_or_default();
        if dev != device || pc.is_empty() || pc.starts_with("~/") {
            continue;
        }
        let s = |n: &str| v.get(n).and_then(Value::as_str).unwrap_or_default().to_string();
        let name = if s("name").is_empty() { base_name(&s("phone")) } else { s("name") };
        let mut v2 = v.clone();
        v2["pc"] = json!(format!("~/{}", safe_name(&name)));
        changes::record(c, "sync_rule", &k, Some(v2))?;
        // Stand der Regel gehört zum alten PC
        c.execute("DELETE FROM sync_file WHERE device=? AND owner=?", params![device, format!("rule:{uid}")])?;
        c.execute("DELETE FROM sync_progress WHERE device=? AND owner=?", params![device, format!("rule:{uid}")])?;
        n += 1;
    }
    for j in jobs(c, Some(device))? {
        changes::record(c, "sync_job", &format!("{device}/{}", j.uid), None)?;
        c.execute("DELETE FROM sync_progress WHERE device=? AND owner=?", params![device, format!("job:{}", j.uid)])?;
        c.execute("DELETE FROM sync_file WHERE device=? AND owner=?", params![device, format!("job:{}", j.uid)])?;
    }
    Ok(n)
}

/// 1.2.1: Sicherungsordner gewechselt (alter weg, z. B. NAS-Umzug): Regeln mit festem Ziel unter dem alten Ordner
/// zeigen danach auf dieselbe Stelle unter dem neuen („~/…“ folgt von selbst). Liefert die Zahl der Regeln.
pub fn move_rule_targets(c: &Connection, old: &Path, new: &Path) -> Result<usize> {
    move_rule_targets_dev(c, old, new, None)
}

/// 1.2.6: wie move_rule_targets, mit device nur die Regeln dieses Handys
pub fn move_rule_targets_dev(c: &Connection, old: &Path, new: &Path, device: Option<&str>) -> Result<usize> {
    let o = norm_path(&old.to_string_lossy());
    let mut n = 0;
    for (k, _, v) in rows(c, "sync_rule")? {
        if device.is_some_and(|d| split_key(&k).is_none_or(|(dev, _)| dev != d)) {
            continue;
        }
        let pc = v.get("pc").and_then(Value::as_str).unwrap_or_default().replace('\\', "/");
        if pc.starts_with("~/") || !norm_path(&pc).starts_with(&format!("{o}/")) {
            continue;
        }
        let rest = pc.split('/').skip(o.split('/').count()).collect::<Vec<_>>();
        let mut p = new.to_path_buf();
        p.extend(rest.iter().filter(|x| !x.is_empty()));
        let mut v2 = v.clone();
        v2["pc"] = json!(p.to_string_lossy());
        changes::record(c, "sync_rule", &k, Some(v2))?;
        n += 1;
    }
    Ok(n)
}

/// Einmal-Auftrag anlegen (up: Handy-Ordner -> PC-Ordner, down: PC-Ordner -> Handy-Ordner)
pub fn add_job(c: &Connection, device: &str, dir: &str, src: &str, dst: &str, name: &str) -> Result<String> {
    let phone = if dir == "up" { src } else if dir == "down" { dst } else { bail!("Richtung unbekannt") };
    if !allowed_phone_dir(phone, dir == "up") {
        bail!("Dieser Ordner am Handy ist nicht erlaubt");
    }
    let uid = new_uid();
    let name = if name.trim().is_empty() { base_name(src) } else { name.trim().to_string() };
    changes::record(c, "sync_job", &format!("{device}/{uid}"), Some(json!({ "dir": dir, "src": src, "dst": dst, "name": name, "created": db::now_ms() })))?;
    set_progress(c, device, &format!("job:{uid}"), &Progress { state: "queued".into(), ..Default::default() })?;
    Ok(uid)
}

/// Auftrag abbrechen (das Handy hoert nach dem laufenden Stueck auf); halbe Dateien weg
pub fn cancel_job(c: &Connection, device: &str, uid: &str) -> Result<()> {
    let Some(j) = job(c, device, uid)? else { return Ok(()) };
    let mut v = json!({ "dir": j.dir, "src": j.src, "dst": j.dst, "name": j.name, "created": j.created, "cancelled": true });
    if j.cancelled {
        v = Value::Null;
    }
    changes::record(c, "sync_job", &format!("{device}/{uid}"), (!v.is_null()).then_some(v))?;
    if j.dir == "up" {
        clean_owner_parts(Path::new(&j.dst), &format!("job:{uid}"));
    }
    let mut p = progress(c, device, &format!("job:{uid}"))?.unwrap_or_default();
    if p.state != "done" {
        p.state = "cancelled".into();
    }
    set_progress(c, device, &format!("job:{uid}"), &p)?;
    Ok(())
}

/// Erledigten/abgebrochenen Auftrag aus der Liste nehmen
pub fn forget_job(c: &Connection, device: &str, uid: &str) -> Result<()> {
    if let Some(j) = job(c, device, uid)? {
        if j.dir == "up" {
            clean_owner_parts(Path::new(&j.dst), &format!("job:{uid}"));
        }
    }
    changes::record(c, "sync_job", &format!("{device}/{uid}"), None)?;
    c.execute("DELETE FROM sync_progress WHERE device=? AND owner=?", params![device, format!("job:{uid}")])?;
    c.execute("DELETE FROM sync_file WHERE device=? AND owner=?", params![device, format!("job:{uid}")])?;
    Ok(())
}

// ---------- Fortschritt ----------
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Progress {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub files: Option<i64>,
    #[serde(default)]
    pub bytes: Option<i64>,
    #[serde(default)]
    pub done_files: i64,
    #[serde(default)]
    pub done_bytes: i64,
    /// Regel: Dateien, die beim letzten Abgleich fehlten („x neu“)
    #[serde(default)]
    pub pending: Option<i64>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub at: i64,
}

pub fn progress(c: &Connection, device: &str, owner: &str) -> Result<Option<Progress>> {
    Ok(c.query_row(
        "SELECT state, files, bytes, done_files, done_bytes, pending, error, at FROM sync_progress WHERE device=? AND owner=?",
        params![device, owner],
        |r| Ok(Progress { state: r.get(0)?, files: r.get(1)?, bytes: r.get(2)?, done_files: r.get(3)?, done_bytes: r.get(4)?, pending: r.get(5)?, error: r.get(6)?, at: r.get(7)? }),
    )
    .optional()?)
}

pub fn set_progress(c: &Connection, device: &str, owner: &str, p: &Progress) -> Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO sync_progress(device, owner, state, files, bytes, done_files, done_bytes, pending, error, at) VALUES(?,?,?,?,?,?,?,?,?,?)",
        params![device, owner, p.state, p.files, p.bytes, p.done_files, p.done_bytes, p.pending, p.error, db::now_ms()],
    )?;
    Ok(())
}

pub fn all_progress(c: &Connection, device: &str) -> Result<HashMap<String, Progress>> {
    let mut s = c.prepare("SELECT owner FROM sync_progress WHERE device=?")?;
    let owners: Vec<String> = s.query_map([device], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let mut m = HashMap::new();
    for o in owners {
        if let Some(p) = progress(c, device, &o)? {
            m.insert(o, p);
        }
    }
    Ok(m)
}

// ---------- Pfadsicherheit ----------
/// Relativer Pfad vom anderen Geraet -> sichere Teile (oder Fehler). Kein absoluter Pfad, kein Laufwerk/UNC, keine
/// Teile „..“/„.“, keine Punkt-Ordner, keine Steuerzeichen; unter Windows verbotene Zeichen ersetzt, reservierte
/// Namen (CON, NUL, COM1 …) mit „_“.
pub fn clean_rel(rel: &str) -> Result<Vec<String>> {
    if rel.is_empty() || rel.len() > 1024 {
        bail!("Pfad ungueltig");
    }
    if rel.starts_with('/') || rel.starts_with('\\') || rel.get(1..2) == Some(":") || rel.chars().any(|ch| ch.is_control()) {
        bail!("Pfad ungueltig");
    }
    let mut out = vec![];
    for part in rel.split(['/', '\\']) {
        if part.is_empty() {
            continue;
        }
        if part == "." || part == ".." || part.starts_with('.') || part.contains(':') {
            bail!("Pfad ungueltig");
        }
        let mut s = safe_name(part);
        if s.is_empty() {
            bail!("Pfad ungueltig");
        }
        let stem = s.split('.').next().unwrap_or_default().to_uppercase();
        let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit());
        if reserved {
            s.insert(0, '_');
        }
        out.push(s);
    }
    if out.is_empty() {
        bail!("Pfad ungueltig");
    }
    Ok(out)
}

/// base + rel, sicher: der fertige Pfad liegt unter base; ein vorhandener Elternordner (auch ein Link/Junction) muss
/// aufgeloest ebenfalls unter base liegen.
pub fn safe_join(base: &Path, rel: &str) -> Result<PathBuf> {
    let parts = clean_rel(rel)?;
    let mut p = base.to_path_buf();
    for s in &parts {
        p.push(s);
    }
    // vorhandenen Teil des Pfads aufloesen und pruefen (Links, die hinausfuehren)
    if let Ok(cb) = std::fs::canonicalize(base) {
        let mut cur = p.parent().map(Path::to_path_buf);
        while let Some(d) = cur {
            if d.exists() {
                let cd = std::fs::canonicalize(&d)?;
                if !cd.starts_with(&cb) {
                    bail!("Pfad fuehrt aus dem Zielordner");
                }
                break;
            }
            cur = d.parent().map(Path::to_path_buf);
        }
    }
    Ok(p)
}

/// Darf am Handy gelesen (up) bzw. geschrieben werden? Unter /storage/emulated/0, nicht Android/data|obb, kein
/// Punkt-Ordner, nicht der Speicher selbst.
pub fn allowed_phone_dir(p: &str, _read: bool) -> bool {
    let p = p.replace('\\', "/");
    let Some(rest) = p.strip_prefix(PHONE_ROOT) else { return false };
    let parts: Vec<&str> = rest.split('/').filter(|x| !x.is_empty()).collect();
    if parts.is_empty() || parts.iter().any(|x| x.starts_with('.') || *x == "..") {
        return false;
    }
    !(parts[0].eq_ignore_ascii_case("Android") && parts.get(1).is_some_and(|x| x.eq_ignore_ascii_case("data") || x.eq_ignore_ascii_case("obb")))
}

// ---------- Ordnerliste des Handys ----------
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct TreeDir {
    /// relativ zu /storage/emulated/0
    pub path: String,
    /// Dateien direkt darin
    pub files: i64,
    pub bytes: i64,
}

/// Handy: Ordner unter root (ohne Android/data|obb, ohne Punkt-Ordner), je Ordner Anzahl und Groesse der Dateien
/// direkt darin. Keine Dateinamen. Hoechstens max Ordner.
pub fn scan_tree(root: &Path, max: usize) -> Vec<TreeDir> {
    let mut out = vec![];
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, rel)) = stack.pop() {
        if out.len() >= max {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let (mut files, mut bytes) = (0i64, 0i64);
        let mut subs = vec![];
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
                if r.eq_ignore_ascii_case("Android/data") || r.eq_ignore_ascii_case("Android/obb") {
                    continue;
                }
                subs.push((e.path(), r));
            } else if ft.is_file() {
                files += 1;
                bytes += e.metadata().map(|m| m.len() as i64).unwrap_or(0);
            }
        }
        if !rel.is_empty() {
            out.push(TreeDir { path: rel, files, bytes });
        }
        subs.sort_by(|a, b| b.1.cmp(&a.1));
        stack.extend(subs);
    }
    out.sort_by(|a, b| a.path.to_lowercase().cmp(&b.path.to_lowercase()));
    out
}

/// PC: Ordnerliste und Faehigkeiten eines Handys speichern
pub fn store_tree(c: &mut Connection, device: &str, dirs: &[TreeDir], caps: &Value) -> Result<()> {
    let tx = c.transaction()?;
    tx.execute("DELETE FROM phone_tree WHERE device=?", [device])?;
    {
        let mut s = tx.prepare("INSERT OR REPLACE INTO phone_tree(device, path, files, bytes) VALUES(?,?,?,?)")?;
        for d in dirs.iter().take(20000) {
            if d.path.split('/').any(|x| x.starts_with('.') || x == "..") {
                continue;
            }
            s.execute(params![device, d.path, d.files, d.bytes])?;
        }
    }
    tx.execute("UPDATE peer SET tree_at=?, caps=? WHERE device=?", params![db::now_ms(), caps.to_string(), device])?;
    tx.commit()?;
    Ok(())
}

pub fn tree(c: &Connection, device: &str) -> Result<(Vec<TreeDir>, Option<i64>, Value)> {
    let mut s = c.prepare("SELECT path, files, bytes FROM phone_tree WHERE device=? ORDER BY path COLLATE NOCASE")?;
    let dirs = s.query_map([device], |r| Ok(TreeDir { path: r.get(0)?, files: r.get(1)?, bytes: r.get(2)? }))?.collect::<Result<_, _>>()?;
    let (at, caps): (Option<i64>, Option<String>) = c.query_row("SELECT tree_at, caps FROM peer WHERE device=?", [device], |r| Ok((r.get(0)?, r.get(1)?))).optional()?.unwrap_or((None, None));
    Ok((dirs, at, caps.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)))
}

// ---------- Dateien eines Handy-Ordners ----------
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct FileInfo {
    /// relativ zum Ordner der Regel/des Auftrags
    pub rel: String,
    pub size: u64,
    pub mtime: i64,
    /// Inhalts-Hash der Bibliothek (quick_hash), falls die Datei ein eingelesenes Foto ist: so kommt ein Foto, das der
    /// PC schon hat (z. B. aus der bisherigen Fotosicherung), nicht noch einmal
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qh: Option<String>,
}

/// Alle Dateien unter dir (ohne Punkt-Ordner/-Dateien), relativ
pub fn list_files(dir: &Path) -> Vec<FileInfo> {
    let mut out = vec![];
    let mut stack = vec![(dir.to_path_buf(), String::new())];
    while let Some((d, rel)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push((e.path(), r));
            } else if ft.is_file() {
                if let Ok(m) = e.metadata() {
                    out.push(FileInfo { rel: r, size: m.len(), mtime: mtime_ms(&m), qh: None });
                }
            }
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    out
}

fn mtime_ms(m: &std::fs::Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Handy: Inhalts-Hashes der eingelesenen Fotos unter dir (Pfad -> Hash)
pub fn library_hashes(c: &Connection, dir: &str) -> Result<HashMap<String, String>> {
    let mut s = c.prepare("SELECT r.path, f.rel_path, a.hash FROM file f JOIN root r ON r.id=f.root_id JOIN asset a ON a.id=f.asset_id")?;
    let d = norm_path(dir);
    let mut m = HashMap::new();
    for row in s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))? {
        let (root, rel, h) = row?;
        let full = norm_path(&crate::library::abs_path(&root, &rel).to_string_lossy());
        if let Some(rest) = full.strip_prefix(&d).and_then(|x| x.strip_prefix('/')) {
            m.insert(rest.to_string(), h);
        }
    }
    Ok(m)
}

// ---------- PC: was fehlt (need) ----------
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct NeedItem {
    pub rel: String,
    /// schon vorhandener Teil (halbe Datei, weiter ab hier)
    pub offset: u64,
}

/// Ziel einer Regel bzw. eines Auftrags Handy -> PC
fn up_target(c: &Connection, device: &str, owner: &str) -> Result<(PathBuf, bool)> {
    let (p, is_rule) = if let Some(uid) = owner.strip_prefix("rule:") {
        let r = active(c, device)?.into_iter().find(|r| r.uid == uid).ok_or_else(|| anyhow!("Regel unbekannt oder aus"))?;
        (PathBuf::from(r.pc), true)
    } else if let Some(uid) = owner.strip_prefix("job:") {
        let j = job(c, device, uid)?.filter(|j| j.dir == "up" && !j.cancelled).ok_or_else(|| anyhow!("Auftrag unbekannt oder abgebrochen"))?;
        (PathBuf::from(j.dst), false)
    } else {
        bail!("unbekannt")
    };
    // nur ein fester Ordner (nie relativ zum Arbeitsordner; „~/…“ ohne Zielordner der Fotosicherung)
    if !p.is_absolute() {
        bail!("Kein Zielordner am PC eingestellt");
    }
    // 1.2.5: nie in den Datenordner (Server: Systemplatte) – wartet wie ein fehlendes Ziel, bis eines gewählt ist
    if crate::synctarget::in_data_dir(c, &p) {
        bail!(crate::synctarget::IN_DATA);
    }
    // 0.4: Handy eines Kontos schreibt nur, wo der Besitzer schreiben darf (Regeln kommen auch per Abgleich)
    if let Some(s) = crate::nas::current() {
        if !s.writes(&p.to_string_lossy()) {
            bail!("Kein Schreibrecht im Zielordner");
        }
    }
    Ok((p, is_rule))
}

fn part_name(owner: &str, f_rel: &str, size: u64, mtime: i64) -> String {
    let h = blake3::hash(format!("{owner}|{f_rel}|{size}|{mtime}").as_bytes()).to_hex();
    format!("{}-{}.part", owner.replace(':', "-"), &h[..24])
}

/// Liegt diese Datei im Papierkorb von Unforget?
pub fn in_trash(c: &Connection, path: &Path) -> Result<bool> {
    let want = norm_path(&path.to_string_lossy());
    let mut s = c.prepare_cached("SELECT r.path, t.rel_path FROM trash t JOIN root r ON r.id=t.root_id")?;
    let hit = s
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .filter_map(|r| r.ok())
        .any(|(root, rel)| norm_path(&crate::library::abs_path(&root, &rel).to_string_lossy()) == want);
    Ok(hit)
}

/// 1.2.5: Ist die Datei am Ziel dieselbe wie die am Handy? Größe gleich und Inhalts-Hash (falls das Handy einen
/// meldet) bzw. Änderungszeit (±2 s, Dateisysteme runden) gleich
fn same_file(p: &Path, f: &FileInfo) -> bool {
    let Ok(m) = std::fs::metadata(p) else { return false };
    if !m.is_file() || m.len() != f.size {
        return false;
    }
    match f.qh.as_deref() {
        Some(q) => crate::hash::quick_hash(p).map(|(x, _)| x == q).unwrap_or(false),
        None => f.mtime > 0 && (mtime_ms(&m) - f.mtime).abs() <= 2000,
    }
}

/// Wo liegt ein Foto (Inhalts-Hash) am PC als Datei? (empfangen oder in der Bibliothek)
fn present_path(c: &Connection, qh: &str) -> Result<Option<PathBuf>> {
    if crate::syncwire::here(c, qh)? != crate::syncwire::Here::Present {
        return Ok(None);
    }
    let rec: Vec<String> = c.prepare_cached("SELECT path FROM received WHERE hash=?")?.query_map([qh], |r| r.get(0))?.collect::<Result<_, _>>()?;
    if let Some(p) = rec.into_iter().map(PathBuf::from).find(|p| p.is_file()) {
        return Ok(Some(p));
    }
    let files: Vec<(String, String)> = c
        .prepare_cached("SELECT r.path, f.rel_path FROM asset a JOIN file f ON f.asset_id=a.id JOIN root r ON r.id=f.root_id WHERE a.hash=?")?
        .query_map([qh], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(files.into_iter().map(|(r, f)| crate::library::abs_path(&r, &f)).find(|p| p.is_file()))
}

/// PC: welche Dateien soll das Handy schicken? Regel: neu, geaendert oder am PC geloescht (nicht im Papierkorb);
/// Auftrag: was noch nicht angekommen ist. Ziel nicht erreichbar -> nichts. first = erster Block (Zaehler neu).
pub fn need(c: &Connection, device: &str, owner: &str, files: &[FileInfo], first: bool) -> Result<Vec<NeedItem>> {
    let (base, is_rule) = up_target(c, device, owner)?;
    if !reachable(&base) {
        return Ok(vec![]);
    }
    // 1.2.1: Ziel der Regel verloren (Ordner weg, nur die Freigabe darüber da) -> nichts anfordern
    if let Some(uid) = owner.strip_prefix("rule:").filter(|_| is_rule) {
        if matches!(crate::synctarget::rule(c, device, uid, &base)?, crate::synctarget::State::Lost | crate::synctarget::State::Away) {
            return Ok(vec![]);
        }
    }
    let mut out = vec![];
    let mut s = c.prepare_cached("SELECT size, mtime, pc_path FROM sync_file WHERE device=? AND owner=? AND rel=?")?;
    for f in files {
        if clean_rel(&f.rel).is_err() {
            continue;
        }
        let known: Option<(i64, i64, String)> = s.query_row(params![device, owner, f.rel], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
        let want = match &known {
            None => {
                // 1.2.5: dieselbe Datei liegt schon am Ziel (z. B. aus einer früheren Sicherung in diesen Ordner, deren
                // Einträge ein anderer PC hat): übernehmen statt neu holen – gleiche Größe und gleicher Inhalts-Hash, ohne
                // Hash gleiche Änderungszeit (die Sicherung setzt sie auf die des Handys)
                let here = safe_join(&base, &f.rel).ok().filter(|p| same_file(p, f));
                if let Some(p) = here {
                    let hash = f.qh.as_deref().map(|q| format!("qh:{q}")).unwrap_or_default();
                    c.execute(
                        "INSERT OR REPLACE INTO sync_file(device, owner, rel, size, mtime, hash, pc_path, at) VALUES(?,?,?,?,?,?,?,?)",
                        params![device, owner, f.rel, f.size as i64, f.mtime, hash, p.to_string_lossy(), db::now_ms()],
                    )?;
                    false
                // Foto, das der PC schon hat (bisherige Fotosicherung): nicht doppelt, nur merken
                } else if let Some(p) = f.qh.as_deref().map(|h| present_path(c, h)).transpose()?.flatten() {
                    c.execute(
                        "INSERT OR REPLACE INTO sync_file(device, owner, rel, size, mtime, hash, pc_path, at) VALUES(?,?,?,?,?,?,?,?)",
                        params![device, owner, f.rel, f.size as i64, f.mtime, format!("qh:{}", f.qh.as_deref().unwrap_or_default()), p.to_string_lossy(), db::now_ms()],
                    )?;
                    false
                } else {
                    true
                }
            }
            Some((size, mtime, pc_path)) => {
                is_rule && (*size != f.size as i64 || *mtime != f.mtime || (!Path::new(pc_path).exists() && !in_trash(c, Path::new(pc_path))?))
            }
        };
        if want {
            let part = base.join(INBOX).join(part_name(owner, &f.rel, f.size, f.mtime));
            let offset = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0).min(f.size);
            out.push(NeedItem { rel: f.rel.clone(), offset });
        }
    }
    // Zaehler „x neu“ bzw. Groesse des Auftrags
    let mut p = progress(c, device, owner)?.unwrap_or_default();
    if first {
        p.pending = Some(0);
        if !is_rule {
            p.files = Some(0);
            p.bytes = Some(0);
        }
    }
    p.pending = Some(p.pending.unwrap_or(0) + out.len() as i64);
    if !is_rule {
        p.files = Some(p.files.unwrap_or(0) + files.len() as i64);
        p.bytes = Some(p.bytes.unwrap_or(0) + files.iter().map(|f| f.size as i64).sum::<i64>());
        if p.state.is_empty() || p.state == "queued" {
            p.state = "running".into();
        }
    }
    set_progress(c, device, owner, &p)?;
    Ok(out)
}

// ---------- PC: Stueck einer Datei annehmen (fput) ----------
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct FPut {
    pub owner: String,
    pub rel: String,
    pub size: u64,
    pub mtime: i64,
    pub offset: u64,
}

/// Ein Stueck speichern; beim letzten an den Platz legen. Antwort: fertiger Pfad
pub fn fput(c: &Connection, device: &str, h: &FPut, bytes: &[u8]) -> Result<Option<PathBuf>> {
    use std::io::{Seek, SeekFrom, Write};
    let (base, is_rule) = up_target(c, device, &h.owner)?;
    // 1.2.1: verlorenes Ziel nie still neu anlegen; ein neues bekommt beim ersten Stück seine Kennung
    if let Some(uid) = h.owner.strip_prefix("rule:").filter(|_| is_rule) {
        match crate::synctarget::rule(c, device, uid, &base)? {
            crate::synctarget::State::Lost | crate::synctarget::State::Away => bail!("Sicherungsziel nicht gefunden – Laufwerk verbunden?"),
            crate::synctarget::State::New => {
                std::fs::create_dir_all(&base)?;
                crate::synctarget::mark(c, &base);
            }
            crate::synctarget::State::Ok => {}
        }
    }
    let dst0 = safe_join(&base, &h.rel)?;
    let inbox = base.join(INBOX);
    std::fs::create_dir_all(&inbox)?;
    let part = inbox.join(part_name(&h.owner, &h.rel, h.size, h.mtime));
    let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if h.offset > have {
        bail!("Stueck passt nicht (Versatz)");
    }
    let mut f = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(&part)?;
    f.set_len(h.offset)?;
    f.seek(SeekFrom::Start(h.offset))?;
    f.write_all(bytes)?;
    drop(f);
    let now = h.offset + bytes.len() as u64;
    // Pruefsumme gleich beim Schreiben (0.3.0): kommen die Stuecke der Reihe nach, muss die fertige Datei nicht noch
    // einmal ganz gelesen werden (am NAS halbiert das den Verkehr). Sonst (Fortsetzung nach Abbruch) wie bisher lesen.
    let running = hash_step(&part, h.offset, bytes);
    if now < h.size {
        return Ok(None);
    }
    if now != h.size {
        let _ = std::fs::remove_file(&part);
        bail!("Groesse stimmt nicht – wird neu gesendet");
    }
    let hash = match running {
        Some(x) => x.finalize().to_hex().to_string(),
        None => hash_file(&part)?,
    };
    if let Some(p) = dst0.parent() {
        std::fs::create_dir_all(p)?;
        // Ordner jetzt da: noch einmal pruefen (Link im Ziel)
        safe_join(&base, &h.rel)?;
    }
    let mut dst = dst0.clone();
    if dst.exists() {
        if dst.is_file() && hash_file(&dst).ok().as_deref() == Some(hash.as_str()) {
            // inhaltsgleich schon da: uebernehmen
            let _ = std::fs::remove_file(&part);
            record_file(c, device, h, &hash, &dst)?;
            return Ok(Some(dst));
        }
        if is_rule && dst.is_file() {
            // geaenderte Datei am Handy: alte Version in den Papierkorb-Ordner daneben
            to_trash_dir(&dst)?;
        } else {
            dst = free_name(&dst0);
        }
    }
    crate::platform::rename_noreplace(&part, &dst).or_else(|e| if e.kind() == std::io::ErrorKind::AlreadyExists { crate::platform::rename_noreplace(&part, &free_name(&dst0)) } else { Err(e) })?;
    if h.mtime > 0 {
        let _ = std::fs::File::options().write(true).open(&dst).and_then(|f| f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(h.mtime as u64)));
    }
    let _ = std::fs::remove_dir(&inbox);
    record_file(c, device, h, &hash, &dst)?;
    Ok(Some(dst))
}

fn record_file(c: &Connection, device: &str, h: &FPut, hash: &str, dst: &Path) -> Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO sync_file(device, owner, rel, size, mtime, hash, pc_path, at) VALUES(?,?,?,?,?,?,?,?)",
        params![device, h.owner, h.rel, h.size as i64, h.mtime, hash, dst.to_string_lossy(), db::now_ms()],
    )?;
    let mut p = progress(c, device, &h.owner)?.unwrap_or_default();
    p.done_files += 1;
    p.done_bytes += h.size as i64;
    p.pending = p.pending.map(|x| (x - 1).max(0));
    set_progress(c, device, &h.owner, &p)?;
    Ok(())
}

/// Laufende Pruefsumme je Teil-Datei: (naechster erwarteter Versatz, Zustand). Liefert den Zustand, solange die Stuecke
/// lueckenlos der Reihe nach kamen (zum Abschliessen nach dem letzten Stueck), sonst None.
fn hash_step(part: &Path, offset: u64, bytes: &[u8]) -> Option<blake3::Hasher> {
    static RUN: parking_lot::Mutex<Option<HashMap<PathBuf, (u64, blake3::Hasher)>>> = parking_lot::const_mutex(None);
    let mut g = RUN.lock();
    let m = g.get_or_insert_with(HashMap::new);
    // abgebrochene Uebertragungen nicht ewig merken
    if m.len() > 64 {
        m.clear();
    }
    let mut st = match (offset, m.remove(part)) {
        (0, _) => blake3::Hasher::new(),
        (o, Some((next, st))) if next == o => st,
        _ => return None,
    };
    st.update(bytes);
    let next = offset + bytes.len() as u64;
    m.insert(part.to_path_buf(), (next, st.clone()));
    Some(st)
}

pub fn hash_file(p: &Path) -> Result<String> {
    let mut h = blake3::Hasher::new();
    h.update_reader(std::fs::File::open(p)?)?;
    Ok(h.finalize().to_hex().to_string())
}

/// „Name (2).ext“ … – der erste freie Name
pub fn free_name(p: &Path) -> PathBuf {
    let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
    let name = p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.clone(), String::new()),
    };
    (2..10000).map(|k| dir.join(format!("{stem} ({k}){ext}"))).find(|x| !x.exists()).unwrap_or_else(|| dir.join(format!("{stem} ({}){ext}", db::now_ms())))
}

/// Datei in den Ordner .unforget-papierkorb daneben (nur umbenennen, auch am NAS)
fn to_trash_dir(p: &Path) -> Result<PathBuf> {
    let dir = p.parent().ok_or_else(|| anyhow!("kein Ordner"))?.join(TRASH_DIR);
    std::fs::create_dir_all(&dir)?;
    let mut t = dir.join(p.file_name().unwrap_or_default());
    if t.exists() {
        t = free_name(&t);
    }
    std::fs::rename(p, &t)?;
    Ok(t)
}

// ---------- PC -> Handy ----------
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct DownFile {
    pub rel: String,
    pub size: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct DownJob {
    pub uid: String,
    pub name: String,
    /// Zielordner am Handy
    pub dst: String,
    pub files: Vec<DownFile>,
    pub bytes: u64,
}

/// PC: offene Auftraege PC -> Handy fuer dieses Handy, mit Dateiliste
pub fn down_jobs(c: &Connection, device: &str) -> Result<Vec<DownJob>> {
    let mut out = vec![];
    for j in jobs(c, Some(device))? {
        if j.dir != "down" || j.cancelled {
            continue;
        }
        let p = progress(c, device, &format!("job:{}", j.uid))?.unwrap_or_default();
        if matches!(p.state.as_str(), "done" | "cancelled" | "nospace") {
            continue;
        }
        let src = Path::new(&j.src);
        let files: Vec<DownFile> = if src.is_file() {
            std::fs::metadata(src).map(|m| vec![DownFile { rel: base_name(&j.src), size: m.len() }]).unwrap_or_default()
        } else {
            list_files(src).into_iter().map(|f| DownFile { rel: f.rel, size: f.size }).collect()
        };
        let bytes = files.iter().map(|f| f.size).sum();
        out.push(DownJob { uid: j.uid, name: j.name, dst: j.dst, files, bytes });
    }
    Ok(out)
}

/// PC: Stueck einer Datei fuer einen Auftrag PC -> Handy (Pfad sicher unter der Quelle)
pub fn fget(c: &Connection, device: &str, uid: &str, rel: &str, offset: u64) -> Result<(u64, Vec<u8>)> {
    use std::io::{Read, Seek, SeekFrom};
    let j = job(c, device, uid)?.filter(|j| j.dir == "down" && !j.cancelled).ok_or_else(|| anyhow!("Auftrag unbekannt oder abgebrochen"))?;
    // 0.4: nur, was der Besitzer des Handys sehen darf
    if let Some(s) = crate::nas::current() {
        if !s.sees(&j.src, false) {
            bail!("Kein Zugriff");
        }
    }
    let src = Path::new(&j.src);
    let p = if src.is_file() {
        if rel != base_name(&j.src) {
            bail!("Pfad ungueltig");
        }
        src.to_path_buf()
    } else {
        safe_join(src, rel)?
    };
    let mut f = std::fs::File::open(&p)?;
    let total = f.metadata()?.len();
    f.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; crate::syncwire::CHUNK];
    let mut n = 0;
    while n < buf.len() {
        let k = f.read(&mut buf[n..])?;
        if k == 0 {
            break;
        }
        n += k;
    }
    buf.truncate(n);
    Ok((total, buf))
}

/// Handy: Stueck einer Datei PC -> Handy schreiben; beim letzten ablegen (gleicher Name: inhaltsgleich -> fertig,
/// sonst „Name (2)“). Antwort: fertiger Pfad
pub fn receive_down(dst_dir: &Path, uid: &str, rel: &str, total: u64, offset: u64, bytes: &[u8]) -> Result<Option<PathBuf>> {
    use std::io::{Seek, SeekFrom, Write};
    let dst0 = safe_join(dst_dir, rel)?;
    let inbox = dst_dir.join(INBOX);
    std::fs::create_dir_all(&inbox)?;
    let part = inbox.join(part_name(&format!("job:{uid}"), rel, total, 0));
    let mut f = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(&part)?;
    f.set_len(offset)?;
    f.seek(SeekFrom::Start(offset))?;
    f.write_all(bytes)?;
    drop(f);
    if offset + (bytes.len() as u64) < total {
        return Ok(None);
    }
    if let Some(p) = dst0.parent() {
        std::fs::create_dir_all(p)?;
    }
    let mut dst = dst0.clone();
    if dst.exists() {
        if dst.is_file() && hash_file(&dst).ok() == hash_file(&part).ok() {
            let _ = std::fs::remove_file(&part);
            let _ = std::fs::remove_dir(&inbox);
            return Ok(Some(dst));
        }
        dst = free_name(&dst0);
    }
    std::fs::rename(&part, &dst)?;
    let _ = std::fs::remove_dir(&inbox);
    Ok(Some(dst))
}

/// Handy: halbe Datei eines Auftrags PC -> Handy (zum Fortsetzen)
pub fn down_offset(dst_dir: &Path, uid: &str, rel: &str, total: u64) -> u64 {
    std::fs::metadata(dst_dir.join(INBOX).join(part_name(&format!("job:{uid}"), rel, total, 0))).map(|m| m.len().min(total)).unwrap_or(0)
}

// ---------- halbe Dateien aufraeumen ----------
/// .part-Dateien einer Regel/eines Auftrags unter base loeschen (fertige Dateien bleiben)
pub fn clean_owner_parts(base: &Path, owner: &str) {
    let inbox = base.join(INBOX);
    let pre = format!("{}-", owner.replace(':', "-"));
    if let Ok(rd) = std::fs::read_dir(&inbox) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with(&pre) && n.ends_with(".part") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let _ = std::fs::remove_dir(&inbox);
}

/// Start: unter allen Zielen .part-Dateien loeschen, die zu keiner geltenden Regel / keinem offenen Auftrag gehoeren
/// oder aelter als 7 Tage sind; leere Eingangsordner weg. Liefert die Anzahl geloeschter Dateien.
pub fn clean_parts(c: &Connection) -> Result<usize> {
    let mut bases: HashSet<String> = HashSet::new();
    let mut live: HashSet<String> = HashSet::new();
    for r in list(c, None)? {
        bases.insert(r.pc.clone());
        if r.on && r.conflict.is_none() {
            live.insert(format!("rule-{}-", r.uid));
        }
    }
    for j in jobs(c, None)? {
        if j.dir == "up" {
            bases.insert(j.dst.clone());
        }
        let st = progress(c, &j.device, &format!("job:{}", j.uid))?.map(|p| p.state).unwrap_or_default();
        if !j.cancelled && !matches!(st.as_str(), "done" | "cancelled") {
            live.insert(format!("job-{}-", j.uid));
        }
    }
    if let Some(t) = crate::syncwire::sync_target(c)? {
        bases.insert(t.to_string_lossy().to_string());
    }
    let week = std::time::Duration::from_secs(7 * 24 * 3600);
    let mut n = 0;
    for b in bases {
        let inbox = Path::new(&b).join(INBOX);
        let Ok(rd) = std::fs::read_dir(&inbox) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            // 1.2: halbe Fotos heißen „<hash>.part.jpg“ (Endung für Android, syncwire::receive_into)
            if !name.ends_with(".part") && !name.contains(".part.") {
                continue;
            }
            let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|d| d > week).unwrap_or(false);
            let mine = name.starts_with("rule-") || name.starts_with("job-");
            let orphan = mine && !live.iter().any(|l| name.starts_with(l.as_str()));
            if old || orphan {
                if std::fs::remove_file(e.path()).is_ok() {
                    n += 1;
                }
            }
        }
        let _ = std::fs::remove_dir(&inbox);
    }
    Ok(n)
}

// ---------- Zieldateien der Regeln (fuer Bibliotheken, libraries.rs) ----------
/// Ziele der geltenden Regeln eines Handys
pub fn targets(c: &Connection, device: &str) -> Result<Vec<String>> {
    Ok(active(c, device)?.into_iter().map(|r| r.pc).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("uf-rules-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn overlap_and_rules() {
        assert!(overlaps("/storage/emulated/0/DCIM", "/storage/emulated/0/DCIM/Camera"));
        assert!(overlaps("/storage/emulated/0/dcim/camera", "/storage/emulated/0/DCIM/Camera/"));
        assert!(!overlaps("/storage/emulated/0/DCIM/Cam", "/storage/emulated/0/DCIM/Camera"));
        let d = tmp("ov");
        let db = Db::open(&d.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        let p = |x: &str| format!("{PHONE_ROOT}/{x}");
        let a = save_rule(&c, "ph1", None, &p("DCIM/Camera"), "D:/Ziel/Kamera", "Kamera", true).unwrap();
        let e = save_rule(&c, "ph1", None, &p("DCIM"), "D:/Ziel/DCIM", "", true).unwrap_err().to_string();
        assert!(e.contains("enthält schon „Kamera“"), "{e}");
        let e = save_rule(&c, "ph1", None, &p("DCIM/Camera/2024"), "D:/x", "", true).unwrap_err().to_string();
        assert!(e.contains("wird schon über „Kamera“"), "{e}");
        // anderes Handy darf denselben Ordner haben, ausgeschaltet geht auch
        save_rule(&c, "ph2", None, &p("DCIM/Camera"), "D:/y", "", true).unwrap();
        save_rule(&c, "ph1", None, &p("DCIM"), "D:/z", "", false).unwrap();
        assert!(save_rule(&c, "ph1", None, &p("Android/data/x"), "D:/a", "", true).is_err());
        assert!(save_rule(&c, "ph1", None, &p(".hidden"), "D:/a", "", true).is_err());
        assert_eq!(active(&c, "ph1").unwrap().len(), 1);
        // gleichzeitig angelegte ueberlappende Regel (vom anderen Geraet, juenger): wird markiert, gilt nicht
        let ch = crate::changes::Change { seq: 0, at: db::now_ms() + 5000, device: "ph1".into(), kind: "sync_rule".into(), key: "ph1/zzz".into(), value: Some(json!({ "phone": p("DCIM/Camera/x"), "pc": "D:/q", "on": true })) };
        crate::sync::merge(&mut db.conn().unwrap(), &[ch]).unwrap();
        // (Datei heisst syncrules.rs; rules.rs sind die Dokument-Regeln)
        let l = list(&c, Some("ph1")).unwrap();
        assert_eq!(l.iter().find(|r| r.uid == "zzz").unwrap().conflict.as_deref(), Some("Kamera"));
        assert_eq!(active(&c, "ph1").unwrap().len(), 1);
        remove_rule(&c, "ph1", &a).unwrap();
        assert_eq!(active(&c, "ph1").unwrap().len(), 1, "jetzt gilt die andere");
        drop(c);
        drop(db);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Mischbetrieb: ein aelteres Geraet speichert die neuen Arten nur (wendet nichts an), nach dem Update sind sie da;
    /// „Jemand anderes“ bekommt Regeln und Auftraege nie
    #[test]
    fn mixed_versions_and_other() {
        let d = tmp("mx");
        let db = Db::open(&d.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        let ch = crate::changes::Change { seq: 0, at: 5, device: "pc1".into(), kind: "sync_job".into(), key: "ph1/j1".into(), value: Some(json!({ "dir": "up", "src": format!("{PHONE_ROOT}/Download"), "dst": "D:/k", "created": 5 })) };
        // wie eine alte Version: unbekannte Art -> gespeichert, nicht angewandt (pending)
        c.execute("INSERT INTO change(at, device, kind, key, value) VALUES(5, 'pc1', 'sync_rule', 'ph1/r1', ?)", [json!({ "phone": format!("{PHONE_ROOT}/DCIM/Camera"), "pc": "D:/r", "on": true }).to_string()]).unwrap();
        let m = crate::sync::merge(&mut db.conn().unwrap(), std::slice::from_ref(&ch)).unwrap();
        assert_eq!(m.taken, 1);
        assert_eq!(jobs(&c, Some("ph1")).unwrap().len(), 1);
        assert_eq!(active(&c, "ph1").unwrap().len(), 1, "gespeicherte Regel gilt nach dem Update");
        crate::syncwire::add_peer(&c, "fremd", "Fremd", "phone", &[0u8; 32], None, "other").unwrap();
        let other = crate::syncwire::peer(&c, "fremd").unwrap().unwrap();
        let out = crate::share::filter_out(&c, &other, crate::changes::since(&c, 0).unwrap()).unwrap();
        assert!(out.iter().all(|x| x.kind != "sync_rule" && x.kind != "sync_job"), "{out:?}");
        drop(c);
        drop(db);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn running_hash() {
        // Stücke der Reihe nach: gleiche Prüfsumme wie über die ganze Datei, ohne sie noch einmal zu lesen
        let data: Vec<u8> = (0..10_000u32).flat_map(|x| x.to_le_bytes()).collect();
        let p = PathBuf::from("hs-test.part");
        assert!(hash_step(&p, 0, &data[..15_000]).is_some());
        let st = hash_step(&p, 15_000, &data[15_000..]).expect("lückenlos");
        assert_eq!(st.finalize(), blake3::hash(&data));
        // Lücke bzw. Fortsetzung ohne Anfang: kein Ergebnis (dann wird die Datei gelesen)
        let q = PathBuf::from("hs-test2.part");
        assert!(hash_step(&q, 0, &data[..100]).is_some());
        assert!(hash_step(&q, 200, &data[200..300]).is_none());
        assert!(hash_step(&PathBuf::from("hs-test3.part"), 500, &data[500..600]).is_none());
    }

    #[test]
    fn path_safety() {
        let d = tmp("ps");
        for bad in ["..", "a/../../x", "/etc/passwd", "\\x", "C:\\x", "C:x", "\\\\server\\x", ".hidden/x", "a/.git/x", "a\u{1}b", "a/./b", ""] {
            assert!(safe_join(&d, bad).is_err(), "{bad:?}");
        }
        assert!(safe_join(&d, &"a/".repeat(600)).is_err(), "sehr lang");
        assert_eq!(safe_join(&d, "Sub/CON.txt").unwrap(), d.join("Sub").join("_CON.txt"));
        assert_eq!(safe_join(&d, "a/b?c.jpg").unwrap(), d.join("a").join("b_c.jpg"));
        assert_eq!(safe_join(&d, "x/y/z.pdf").unwrap(), d.join("x").join("y").join("z.pdf"));
        // Link, der hinausfuehrt, wird nicht verfolgt
        #[cfg(windows)]
        {
            let out = tmp("ps-out");
            let link = d.join("link");
            if std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&out).output().map(|o| o.status.success()).unwrap_or(false) {
                assert!(safe_join(&d, "link/x.jpg").is_err(), "Junction hinaus");
            }
            let _ = std::fs::remove_dir_all(&out);
        }
        assert!(allowed_phone_dir("/storage/emulated/0/DCIM/Camera", true));
        assert!(allowed_phone_dir("/storage/emulated/0/Android/media/com.whatsapp", true));
        for bad in ["/storage/emulated/0", "/storage/emulated/0/Android/data/x", "/storage/emulated/0/Android/OBB", "/data/data/x", "/storage/emulated/0/.x", "/storage/emulated/0/a/../b"] {
            assert!(!allowed_phone_dir(bad, true), "{bad}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    fn put(c: &Connection, owner: &str, rel: &str, data: &[u8], mtime: i64) -> PathBuf {
        let h = FPut { owner: owner.into(), rel: rel.into(), size: data.len() as u64, mtime, offset: 0 };
        // in zwei Stuecken
        let k = data.len() / 2;
        assert!(fput(c, "ph1", &h, &data[..k]).unwrap().is_none() || k == 0);
        fput(c, "ph1", &FPut { offset: k as u64, ..h }, &data[k..]).unwrap().unwrap()
    }

    fn fi(rel: &str, data: &[u8], mtime: i64) -> FileInfo {
        FileInfo { rel: rel.into(), size: data.len() as u64, mtime, qh: None }
    }

    /// Gleich große, geänderte Datei (z. B. Foto neu gespeichert, gleiche Byte-Zahl): die Änderungszeit entscheidet,
    /// nicht nur die Größe – sie kommt neu, am PC liegt danach genau der neue Inhalt, die alte Fassung im Papierkorb
    #[test]
    fn same_size_changed_file_resent() {
        let d = tmp("ss");
        let db = Db::open(&d.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        let ziel = d.join("Ziel");
        let uid = save_rule(&c, "ph1", None, &format!("{PHONE_ROOT}/Pictures/UfLive"), &ziel.to_string_lossy(), "UfLive", true).unwrap();
        let owner = format!("rule:{uid}");
        let (alt, neu) = (b"foto-AAAA-inhalt".as_slice(), b"foto-BBBB-inhalt".as_slice());
        assert_eq!(alt.len(), neu.len(), "gleich groß");
        let p = put(&c, &owner, "LIVE_01.jpg", alt, 1000);
        assert!(need(&c, "ph1", &owner, &[fi("LIVE_01.jpg", alt, 1000)], true).unwrap().is_empty(), "unverändert: nichts");
        // gleich groß, neue Änderungszeit -> neu holen
        let n = need(&c, "ph1", &owner, &[fi("LIVE_01.jpg", neu, 2000)], true).unwrap();
        assert_eq!(n.iter().map(|x| x.rel.as_str()).collect::<Vec<_>>(), ["LIVE_01.jpg"], "gleich groß, aber geändert");
        put(&c, &owner, "LIVE_01.jpg", neu, 2000);
        assert_eq!(std::fs::read(&p).unwrap(), neu, "am PC der neue Inhalt");
        assert_eq!(crate::hash::quick_hash(&p).unwrap().0, crate::hash::quick_hash(&{ let q = d.join("neu.bin"); std::fs::write(&q, neu).unwrap(); q }).unwrap().0, "Prüfsumme wie am Handy");
        assert_eq!(std::fs::read(ziel.join(TRASH_DIR).join("LIVE_01.jpg")).unwrap(), alt, "alte Fassung im Papierkorb");
        assert!(need(&c, "ph1", &owner, &[fi("LIVE_01.jpg", neu, 2000)], true).unwrap().is_empty(), "danach nichts mehr");
    }

    #[test]
    fn rule_need_and_fput() {
        let d = tmp("nf");
        let db = Db::open(&d.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        let ziel = d.join("Ziel");
        let uid = save_rule(&c, "ph1", None, &format!("{PHONE_ROOT}/Documents"), &ziel.to_string_lossy(), "Dokumente", true).unwrap();
        let owner = format!("rule:{uid}");
        let files = [fi("a.pdf", b"aaaa", 1000), fi("Sub/b.txt", b"bbbbbb", 2000)];
        let n = need(&c, "ph1", &owner, &files, true).unwrap();
        assert_eq!(n.len(), 2);
        let pa = put(&c, &owner, "a.pdf", b"aaaa", 1000);
        let pb = put(&c, &owner, "Sub/b.txt", b"bbbbbb", 2000);
        assert_eq!(pb, ziel.join("Sub").join("b.txt"));
        assert!(need(&c, "ph1", &owner, &files, true).unwrap().is_empty(), "alles da");
        assert_eq!(progress(&c, "ph1", &owner).unwrap().unwrap().pending, Some(0));
        // am PC geloescht -> kommt wieder; geaendert am Handy -> neu, alte Version in den Papierkorb-Ordner
        std::fs::remove_file(&pa).unwrap();
        let files2 = [fi("a.pdf", b"aaaa", 1000), fi("Sub/b.txt", b"bbbbbbX", 3000)];
        let n = need(&c, "ph1", &owner, &files2, true).unwrap();
        assert_eq!(n.iter().map(|x| x.rel.as_str()).collect::<Vec<_>>(), ["a.pdf", "Sub/b.txt"]);
        put(&c, &owner, "a.pdf", b"aaaa", 1000);
        put(&c, &owner, "Sub/b.txt", b"bbbbbbX", 3000);
        assert_eq!(std::fs::read(&pb).unwrap(), b"bbbbbbX");
        assert_eq!(std::fs::read(ziel.join("Sub").join(TRASH_DIR).join("b.txt")).unwrap(), b"bbbbbb");
        // halbe Datei: need meldet den vorhandenen Teil
        let big = vec![7u8; 1000];
        let h = FPut { owner: owner.clone(), rel: "big.bin".into(), size: 1000, mtime: 5, offset: 0 };
        assert!(fput(&c, "ph1", &h, &big[..400]).unwrap().is_none());
        let n = need(&c, "ph1", &owner, &[fi("big.bin", &big, 5)], true).unwrap();
        assert_eq!(n[0].offset, 400);
        assert!(fput(&c, "ph1", &FPut { offset: 900, ..h.clone() }, &big[900..]).is_err(), "Luecke");
        fput(&c, "ph1", &FPut { offset: 400, ..h.clone() }, &big[400..]).unwrap().unwrap();
        // Ziel nicht erreichbar (Laufwerk weg) -> nichts fehlt (nur Windows: unter Linux gibt es „/“ immer)
        #[cfg(windows)]
        {
            let uid2 = save_rule(&c, "ph1", None, &format!("{PHONE_ROOT}/Music"), "Q:\\weg\\Musik", "", true).unwrap();
            assert!(need(&c, "ph1", &format!("rule:{uid2}"), &files, true).unwrap().is_empty());
        }
        // boese Pfade werden nie angenommen
        assert!(fput(&c, "ph1", &FPut { rel: "../x.txt".into(), ..h.clone() }, b"x").is_err());
        assert!(need(&c, "ph1", &owner, &[fi("../x", b"x", 1)], true).unwrap().is_empty());
        // Regel entfernt -> keine Annahme mehr, Dateien bleiben, halbe Datei weg
        assert!(fput(&c, "ph1", &FPut { rel: "c.bin".into(), size: 10, ..h.clone() }, &[1u8; 4]).unwrap().is_none());
        remove_rule(&c, "ph1", &uid).unwrap();
        assert!(need(&c, "ph1", &owner, &files, true).is_err());
        assert!(ziel.join("a.pdf").exists());
        assert!(!ziel.join(INBOX).exists(), "keine halbe Datei uebrig");
        drop(c);
        drop(db);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn deleted_in_unforget_trash_stays_away() {
        let d = tmp("tr");
        let db = Db::open(&d.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        let ziel = d.join("Ziel");
        std::fs::create_dir_all(&ziel).unwrap();
        let uid = save_rule(&c, "ph1", None, &format!("{PHONE_ROOT}/DCIM/Camera"), &ziel.to_string_lossy(), "", true).unwrap();
        let owner = format!("rule:{uid}");
        let p = put(&c, &owner, "x.jpg", b"jpegdata", 1);
        // wie Unforget-Papierkorb: Datei weg, Eintrag in trash fuer den alten Pfad
        let root = crate::library::add_root(&c, &ziel.to_string_lossy()).unwrap();
        c.execute("INSERT INTO asset(id, hash, size, kind, taken_at, day, created, updated) VALUES(1, 'h', 8, 'photo', 0, 1, 0, 0)", []).unwrap();
        c.execute("INSERT INTO trash(asset_id, root_id, rel_path, trash_rel, size, mtime, batch, deleted, kind) VALUES(1, ?, 'x.jpg', '.unforget-papierkorb/x.jpg', 8, 1, 1, 1, 'deleted')", [root]).unwrap();
        std::fs::remove_file(&p).unwrap();
        assert!(need(&c, "ph1", &owner, &[fi("x.jpg", b"jpegdata", 1)], true).unwrap().is_empty(), "im Papierkorb: nicht neu holen");
        c.execute("DELETE FROM trash", []).unwrap();
        assert_eq!(need(&c, "ph1", &owner, &[fi("x.jpg", b"jpegdata", 1)], true).unwrap().len(), 1, "Papierkorb geleert: kommt wieder");
        drop(c);
        drop(db);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn rehome_keeps_rules_drops_old_pc_paths() {
        let d = tmp("rh");
        let db = Db::open(&d.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        let a = save_rule(&c, "ph1", None, &format!("{PHONE_ROOT}/DCIM/Camera"), "C:\\Alt\\Handy\\Kamera", "Kamera", true).unwrap();
        save_rule(&c, "ph1", None, &format!("{PHONE_ROOT}/Download"), "~/Download", "Download", false).unwrap();
        save_rule(&c, "ph2", None, &format!("{PHONE_ROOT}/Music"), "C:\\Alt\\Zwei", "Musik", true).unwrap();
        add_job(&c, "ph1", "up", &format!("{PHONE_ROOT}/Movies"), "C:\\Alt\\Einmal", "").unwrap();
        assert_eq!(rehome(&c, "ph1").unwrap(), 1, "nur die Regel mit festem Pfad");
        let r = rule(&c, "ph1", &a).unwrap().unwrap();
        assert_eq!((r.pc.as_str(), r.on, r.name.as_str()), ("~/Kamera", true, "Kamera"));
        assert_eq!(list(&c, Some("ph1")).unwrap().len(), 2);
        assert!(jobs(&c, Some("ph1")).unwrap().is_empty(), "alte Uebertragungen entfallen");
        assert_eq!(list(&c, Some("ph2")).unwrap()[0].pc, "C:\\Alt\\Zwei", "anderes Handy unberuehrt");
        assert_eq!(rehome(&c, "ph1").unwrap(), 0);
    }

    #[test]
    fn jobs_up_down_and_parts() {
        let d = tmp("jb");
        let db = Db::open(&d.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        let dst = d.join("Kopie");
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(dst.join("a.txt"), b"anders").unwrap();
        std::fs::write(dst.join("same.txt"), b"gleich").unwrap();
        let uid = add_job(&c, "ph1", "up", &format!("{PHONE_ROOT}/Download"), &dst.to_string_lossy(), "").unwrap();
        let owner = format!("job:{uid}");
        let files = [fi("a.txt", b"neu", 1), fi("same.txt", b"gleich", 1)];
        assert_eq!(need(&c, "ph1", &owner, &files, true).unwrap().len(), 2);
        // gleicher Name, anderer Inhalt -> „a (2).txt“; inhaltsgleich -> uebernommen, nicht doppelt
        assert_eq!(put(&c, &owner, "a.txt", b"neu", 1), dst.join("a (2).txt"));
        assert_eq!(put(&c, &owner, "same.txt", b"gleich", 1), dst.join("same.txt"));
        assert!(!dst.join("same (2).txt").exists());
        assert!(need(&c, "ph1", &owner, &files, true).unwrap().is_empty());
        // am PC geloescht: Einmal-Auftrag holt es NICHT wieder
        std::fs::remove_file(dst.join("a (2).txt")).unwrap();
        assert!(need(&c, "ph1", &owner, &files, true).unwrap().is_empty());
        let p = progress(&c, "ph1", &owner).unwrap().unwrap();
        assert_eq!((p.files, p.done_files), (Some(2), 2));
        // abgebrochener Auftrag hinterlaesst keine halbe Datei
        let uid2 = add_job(&c, "ph1", "up", &format!("{PHONE_ROOT}/Music"), &dst.to_string_lossy(), "").unwrap();
        let o2 = format!("job:{uid2}");
        assert!(fput(&c, "ph1", &FPut { owner: o2.clone(), rel: "m.mp3".into(), size: 10, mtime: 1, offset: 0 }, &[1; 3]).unwrap().is_none());
        cancel_job(&c, "ph1", &uid2).unwrap();
        assert!(!dst.join(INBOX).exists());
        assert!(fput(&c, "ph1", &FPut { owner: o2.clone(), rel: "m.mp3".into(), size: 10, mtime: 1, offset: 0 }, &[1; 3]).is_err(), "abgebrochen");
        // Aufraeumen beim Start: verwaiste und alte .part weg, offene bleiben
        let uid3 = add_job(&c, "ph1", "up", &format!("{PHONE_ROOT}/Movies"), &dst.to_string_lossy(), "").unwrap();
        assert!(fput(&c, "ph1", &FPut { owner: format!("job:{uid3}"), rel: "v.mp4".into(), size: 10, mtime: 1, offset: 0 }, &[1; 3]).unwrap().is_none());
        std::fs::write(dst.join(INBOX).join("job-weg-0123.part"), b"x").unwrap();
        assert_eq!(clean_parts(&c).unwrap(), 1);
        assert_eq!(std::fs::read_dir(dst.join(INBOX)).unwrap().count(), 1, "offener Auftrag bleibt");
        // PC -> Handy: Dateiliste, Stuecke, sicher unter der Quelle
        let src = d.join("Quelle");
        std::fs::create_dir_all(src.join("Sub")).unwrap();
        std::fs::write(src.join("Sub").join("q.pdf"), vec![3u8; 70]).unwrap();
        std::fs::create_dir_all(src.join(".versteckt")).unwrap();
        std::fs::write(src.join(".versteckt").join("geheim.txt"), b"x").unwrap();
        let ud = add_job(&c, "ph1", "down", &src.to_string_lossy(), &format!("{PHONE_ROOT}/Download/Unforget"), "").unwrap();
        let dj = down_jobs(&c, "ph1").unwrap();
        assert_eq!(dj.len(), 1);
        assert_eq!(dj[0].files, vec![DownFile { rel: "Sub/q.pdf".into(), size: 70 }]);
        assert!(fget(&c, "ph1", &ud, "../t.db", 0).is_err());
        let (total, b) = fget(&c, "ph1", &ud, "Sub/q.pdf", 20).unwrap();
        assert_eq!((total, b.len()), (70, 50));
        let phone = d.join("handy");
        assert!(receive_down(&phone, &ud, "Sub/q.pdf", 70, 0, &[3u8; 20]).unwrap().is_none());
        assert_eq!(down_offset(&phone, &ud, "Sub/q.pdf", 70), 20);
        assert_eq!(receive_down(&phone, &ud, "Sub/q.pdf", 70, 20, &b).unwrap().unwrap(), phone.join("Sub").join("q.pdf"));
        assert!(!phone.join(INBOX).exists());
        assert!(add_job(&c, "ph1", "down", &src.to_string_lossy(), &format!("{PHONE_ROOT}/Android/data/x"), "").is_err());
        drop(c);
        drop(db);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn tree_scan_and_store() {
        let d = tmp("tree");
        for p in ["DCIM/Camera", "Android/data/app", "Android/media/com.whatsapp/WhatsApp/Media", ".thumbs", "Download"] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        std::fs::write(d.join("DCIM/Camera/a.jpg"), b"12345").unwrap();
        std::fs::write(d.join("DCIM/Camera/.pending"), b"x").unwrap();
        std::fs::write(d.join("Android/data/app/x"), b"x").unwrap();
        let t = scan_tree(&d, 1000);
        let paths: Vec<&str> = t.iter().map(|x| x.path.as_str()).collect();
        assert!(paths.contains(&"DCIM/Camera") && paths.contains(&"Android/media/com.whatsapp/WhatsApp/Media"), "{paths:?}");
        assert!(!paths.iter().any(|p| p.starts_with("Android/data") || p.starts_with('.')), "{paths:?}");
        assert_eq!(t.iter().find(|x| x.path == "DCIM/Camera").map(|x| (x.files, x.bytes)), Some((1, 5)));
        let db = Db::open(&d.join("t.db")).unwrap();
        let mut c = db.conn().unwrap();
        crate::syncwire::add_peer(&c, "ph1", "Pixel", "phone", &[0u8; 32], None, "mine").unwrap();
        store_tree(&mut c, "ph1", &t, &json!({ "allFiles": true })).unwrap();
        let (dirs, at, caps) = tree(&c, "ph1").unwrap();
        assert_eq!(dirs.len(), t.len());
        assert!(at.is_some() && caps["allFiles"] == json!(true));
        drop(c);
        drop(db);
        let _ = std::fs::remove_dir_all(&d);
    }
}
