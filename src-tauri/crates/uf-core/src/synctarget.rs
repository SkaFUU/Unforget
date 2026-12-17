//! 1.2.1 „Sicherungsziel fehlt“: Ist der Sicherungsordner (oder das Ziel einer Regel) nicht mehr da, legt Unforget ihn
//! nicht still neu an und holt nicht alles noch einmal vom Handy. Bisher reichte ein vorhandener Ordner darüber
//! (Freigabe da, Unterordner nach einem Umzug weg) – dann kam alles doppelt.
//!
//! Zustand eines Ziels:
//! - neu:      Ordner fehlt, es kam noch nie etwas dorthin -> wird beim ersten Empfang angelegt (wie bisher)
//! - ok:       Ordner da und mit Kennung `.unforget-ziel` (oder ohne Kennung, aber mit wenigstens einer bekannten Datei –
//!             dann wird die Kennung einmal geschrieben)
//! - verloren: es kam schon etwas dorthin, aber der Ordner fehlt, ist nicht erreichbar oder enthält weder Kennung noch
//!             eine bekannte Datei -> nichts anfordern, nichts anlegen, Hinweis am PC (Einstellung syncTargetLost)
//! - weg:      nicht erreichbar und noch nie benutzt -> nichts (wie bisher)
use crate::db;
use anyhow::Result;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Kennung im Zielordner (versteckt, Inhalt: Kennung dieses PCs/Servers)
pub const MARK: &str = ".unforget-ziel";
const KEY: &str = "syncTargetLost";
/// so viele bekannte Dateien (die neuesten) werden höchstens angesehen, um einen Ordner ohne Kennung zu erkennen
const SAMPLE: usize = 300;

static CHANGED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    New,
    Ok,
    Lost,
    Away,
}

/// Ein Ziel, das fehlt (Liste in der Einstellung syncTargetLost, für die Karte am PC)
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Lost {
    pub path: String,
    /// photos | rule
    pub kind: String,
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub rule: String,
    #[serde(default)]
    pub name: String,
    /// so viele Dateien kamen schon dorthin – sie kämen bei „Ordner neu anlegen“ noch einmal
    #[serde(default)]
    pub files: usize,
}

fn norm(p: &Path) -> String {
    crate::library::norm_path(&p.to_string_lossy())
}

/// 1.2.5: Meldung, wenn ein Sicherungsziel im Datenordner von Unforget liegt (am Server meist die Systemplatte)
pub const IN_DATA: &str = "Sicherungsziel liegt im Datenordner von Unforget – bitte einen Ordner auf dem Datenlaufwerk wählen (z. B. die eigene Freigabe)";

static DATA_DIR: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Datenordner von Unforget (Ordner der Datenbank) – setzt die App beim Start; ohne (Tests, Werkzeuge) keine Prüfung
pub fn set_data_dir(dir: &Path) {
    let _ = DATA_DIR.set(norm(dir));
}

/// 1.2.5: Liegt der Pfad im Datenordner von Unforget? Dort nie Handyfotos ablegen: am Server ist das /var/lib/unforget
/// auf der Systemplatte, die vollläuft; Sicherungen gehören auf das Datenlaufwerk.
pub fn in_data_dir(_c: &Connection, p: &Path) -> bool {
    DATA_DIR.get().is_some_and(|d| inside(d, &norm(p)))
}

fn inside(d: &str, x: &str) -> bool {
    !d.is_empty() && (x == d || (x.len() > d.len() && x.starts_with(d) && x.as_bytes()[d.len()] == b'/'))
}

/// base + rel (mit „/“) als Pfad mit den Trennzeichen des Systems
fn join_rel(base: &Path, rel: &str) -> PathBuf {
    let mut p = base.to_path_buf();
    p.extend(rel.split(['/', '\\']).filter(|x| !x.is_empty()));
    p
}

fn under(base: &str, p: &str) -> Option<String> {
    let n = crate::library::norm_path(p);
    if n == base {
        return Some(String::new());
    }
    n.strip_prefix(base).and_then(|r| r.strip_prefix('/')).map(|_| {
        // Rest im Original (Groß/klein wie gespeichert): ohne so viele Pfadteile, wie base hat
        let orig = p.replace('\\', "/");
        orig.split('/').skip(base.split('/').count()).collect::<Vec<_>>().join("/")
    })
}

/// Zustand eines Ziels. known: Dateien, die schon dorthin kamen (neueste zuerst); wird nur gelesen, wenn die Kennung fehlt.
pub fn state(c: &Connection, target: &Path, known: impl FnOnce() -> Result<Vec<PathBuf>>) -> Result<(State, usize)> {
    if target.join(MARK).is_file() {
        return Ok((State::Ok, 0));
    }
    let known = known()?;
    if !target.is_dir() {
        let st = if !known.is_empty() {
            State::Lost
        } else if crate::syncwire::reachable(target) {
            State::New
        } else {
            State::Away
        };
        return Ok((st, known.len()));
    }
    if known.is_empty() || known.iter().take(SAMPLE).any(|p| p.is_file()) {
        mark(c, target);
        return Ok((State::Ok, known.len()));
    }
    Ok((State::Lost, known.len()))
}

/// Kennung schreiben (Fehler zählen nicht – dann wird beim nächsten Mal wieder an den Dateien erkannt)
pub fn mark(c: &Connection, target: &Path) {
    let p = target.join(MARK);
    if p.is_file() {
        return;
    }
    let id = crate::changes::device(c).unwrap_or_default();
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.attributes(0x2); // FILE_ATTRIBUTE_HIDDEN
    }
    if let Ok(mut f) = o.open(&p) {
        use std::io::Write;
        let _ = f.write_all(format!("Unforget\n{id}\n").as_bytes());
    }
}

/// Dateien, die als Handyfotos unter base ankamen (neueste zuerst)
pub fn photo_known(c: &Connection, base: &Path) -> Result<Vec<PathBuf>> {
    let b = norm(base);
    let mut s = c.prepare_cached("SELECT path FROM received ORDER BY at DESC")?;
    let v = s.query_map([], |r| r.get::<_, String>(0))?.filter_map(|r| r.ok()).filter(|p| under(&b, p).is_some()).map(PathBuf::from).collect();
    Ok(v)
}

/// Dateien, die über eine Regel unter base ankamen (neueste zuerst; Fotos, die schon anderswo lagen, zählen nicht)
pub fn rule_known(c: &Connection, device: &str, owner: &str, base: &Path) -> Result<Vec<PathBuf>> {
    let b = norm(base);
    let mut s = c.prepare_cached("SELECT pc_path FROM sync_file WHERE device=? AND owner=? ORDER BY at DESC")?;
    let v = s.query_map(params![device, owner], |r| r.get::<_, String>(0))?.filter_map(|r| r.ok()).filter(|p| under(&b, p).is_some()).map(PathBuf::from).collect();
    Ok(v)
}

/// Sicherungsordner der Fotos prüfen und den Hinweis führen
pub fn photos(c: &Connection, base: &Path) -> Result<State> {
    let (st, n) = state(c, base, || photo_known(c, base))?;
    note(c, st, Lost { path: base.to_string_lossy().into(), kind: "photos".into(), device: String::new(), rule: String::new(), name: String::new(), files: n })?;
    Ok(st)
}

/// Ziel einer Regel prüfen und den Hinweis führen
pub fn rule(c: &Connection, device: &str, uid: &str, base: &Path) -> Result<State> {
    let owner = format!("rule:{uid}");
    let (st, n) = state(c, base, || rule_known(c, device, &owner, base))?;
    let name = if st == State::Lost { crate::syncrules::rule(c, device, uid)?.map(|r| r.name).unwrap_or_default() } else { String::new() };
    note(c, st, Lost { path: base.to_string_lossy().into(), kind: "rule".into(), device: device.into(), rule: uid.into(), name, files: n })?;
    Ok(st)
}

fn note(c: &Connection, st: State, l: Lost) -> Result<()> {
    match st {
        State::Lost => put(c, l),
        State::Ok | State::New => clear(c, Path::new(&l.path)),
        State::Away => Ok(()),
    }
}

pub fn list(c: &Connection) -> Result<Vec<Lost>> {
    Ok(db::setting_get(c, KEY)?.and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default())
}

fn save(c: &Connection, v: &[Lost]) -> Result<()> {
    db::setting_set(c, KEY, &serde_json::to_value(v)?)?;
    CHANGED.store(true, Ordering::Relaxed);
    Ok(())
}

fn put(c: &Connection, l: Lost) -> Result<()> {
    let mut v = list(c)?;
    let same = |x: &Lost| x.kind == l.kind && x.device == l.device && x.rule == l.rule;
    if v.iter().any(|x| same(x) && *x == l) {
        return Ok(());
    }
    if v.iter().all(|x| !same(x)) {
        crate::uflog!("abgleich", "Sicherungsziel nicht gefunden ({}, {} Dateien bekannt) – es wird nichts angefordert", l.kind, l.files);
    }
    v.retain(|x| !same(x));
    v.push(l);
    save(c, &v)
}

/// Hinweis zu diesem Ordner entfernen
pub fn clear(c: &Connection, path: &Path) -> Result<()> {
    let mut v = list(c)?;
    let n = norm(path);
    let before = v.len();
    v.retain(|x| norm(Path::new(&x.path)) != n);
    if v.len() != before {
        save(c, &v)?;
    }
    Ok(())
}

/// Hat sich die Liste seit dem letzten Aufruf geändert? (Anzeige am PC nachführen)
pub fn take_changed() -> bool {
    CHANGED.swap(false, Ordering::Relaxed)
}

/// „Ordner neu anlegen“ (nach Rückfrage am PC): Ordner samt Kennung anlegen, Hinweis weg. Danach kommt alles, was
/// noch am Handy liegt, beim nächsten Abgleich neu.
pub fn recreate(c: &Connection, path: &Path) -> Result<()> {
    std::fs::create_dir_all(path)?;
    mark(c, path);
    clear(c, path)
}

/// „Erneut prüfen“: jeden Hinweis neu bewerten (Laufwerk wieder verbunden -> verschwindet)
pub fn recheck(c: &Connection) -> Result<Vec<Lost>> {
    for l in list(c)? {
        let p = PathBuf::from(&l.path);
        if l.kind == "rule" {
            // Regel entfernt oder Ziel geändert: alter Hinweis gilt nicht mehr
            match crate::syncrules::rule(c, &l.device, &l.rule)? {
                Some(r) if norm(Path::new(&r.pc)) == norm(&p) => {
                    rule(c, &l.device, &l.rule, &p)?;
                }
                _ => clear(c, &p)?,
            }
        } else if crate::syncwire::sync_target(c)?.is_some_and(|t| norm(&t) == norm(&p)) {
            photos(c, &p)?;
        } else {
            clear(c, &p)?;
        }
    }
    list(c)
}

/// Ergebnis des Abgleichs beim Wechsel des Ziels: total schon gesichert, davon here am neuen Ort (oder sonst in der
/// Bibliothek), fresh kämen neu (soweit noch am Handy); moved = Einträge, die auf den neuen Ort zeigen
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Remap {
    pub total: usize,
    pub here: usize,
    pub fresh: usize,
    pub moved: usize,
    /// 1.2.2: bisheriges Ziel (nur bei apply; die Oberfläche prüft danach mit old_copies, ob es nur Kopien enthält)
    #[serde(skip_serializing_if = "String::is_empty")]
    pub old: String,
}

/// Ziel wechselt von old nach new: was unter old ankam, im neuen Ordner suchen – erst an derselben Stelle (Ordner
/// verschoben/kopiert), sonst über die Prüfsumme (Fotos) irgendwo darin. apply = Einträge umschreiben; sonst nur zählen.
pub fn remap(c: &Connection, old: &Path, new: &Path, apply: bool) -> Result<Remap> {
    remap_dev(c, old, new, apply, None)
}

/// 1.2.6: wie remap, mit device nur die Einträge dieses Handys (eigenes Ziel eines Handys, move_phone)
pub fn remap_dev(c: &Connection, old: &Path, new: &Path, apply: bool, device: Option<&str>) -> Result<Remap> {
    let ob = norm(old);
    let mut out = Remap::default();
    if ob == norm(new) {
        return Ok(out);
    }
    // Fotos (received): Zeile, Hash, Rest unter old
    let rec: Vec<(i64, String, String)> = c
        .prepare("SELECT rowid, hash, path FROM received WHERE ?1 IS NULL OR device=?1")?
        .query_map([device], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
        .filter_map(|r| r.ok())
        .filter_map(|(id, h, p)| under(&ob, &p).map(|rest| (id, h, rest)))
        .collect();
    // Regeln (sync_file): Zeile, Größe, Prüfsumme, Rest unter old
    let rul: Vec<(i64, i64, String, String)> = c
        .prepare("SELECT rowid, size, hash, pc_path FROM sync_file WHERE owner LIKE 'rule:%' AND (?1 IS NULL OR device=?1)")?
        .query_map([device], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)))?
        .filter_map(|r| r.ok())
        .filter_map(|(id, s, h, p)| under(&ob, &p).map(|rest| (id, s, h, rest)))
        .collect();
    let same_hash = |p: &Path, h: &str| crate::hash::quick_hash(p).map(|(x, _)| x == h).unwrap_or(false);
    let mut rec_new: Vec<(i64, String, Option<PathBuf>)> = rec.iter().map(|(id, h, rest)| {
        let cand = join_rel(new, rest);
        (*id, h.clone(), (cand.is_file() && same_hash(&cand, h)).then_some(cand))
    }).collect();
    let mut rul_new: Vec<(i64, Option<PathBuf>)> = rul.iter().map(|(id, size, h, rest)| {
        let cand = join_rel(new, rest);
        let ok = std::fs::metadata(&cand).map(|m| m.is_file() && m.len() as i64 == *size).unwrap_or(false)
            && h.strip_prefix("qh:").map_or(true, |q| same_hash(&cand, q));
        (*id, ok.then_some(cand))
    }).collect();
    // nicht an derselben Stelle: Fotos über die Prüfsumme im ganzen neuen Ordner suchen (einmal einlesen)
    if rec_new.iter().any(|x| x.2.is_none()) && new.is_dir() {
        let mut by_hash: std::collections::HashMap<String, PathBuf> = Default::default();
        for f in crate::syncrules::list_files(new) {
            let p = join_rel(new, &f.rel);
            if let Ok((h, _)) = crate::hash::quick_hash(&p) {
                by_hash.entry(h).or_insert(p);
            }
        }
        for x in rec_new.iter_mut().filter(|x| x.2.is_none()) {
            x.2 = by_hash.get(&x.1).cloned();
        }
        for (i, x) in rul_new.iter_mut().enumerate().filter(|(_, x)| x.1.is_none()) {
            if let Some(q) = rul[i].2.strip_prefix("qh:") {
                x.1 = by_hash.get(q).cloned();
            }
        }
    }
    // zählen: je Foto (Hash) einmal; nicht am neuen Ort, aber sonst in der Bibliothek -> kommt auch nicht neu
    let mut seen = std::collections::HashSet::new();
    for (_, h, p) in &rec_new {
        if !seen.insert(h.clone()) {
            continue;
        }
        out.total += 1;
        if p.is_some() || lib_has(c, h)? {
            out.here += 1;
        }
    }
    out.total += rul_new.len();
    out.here += rul_new.iter().filter(|x| x.1.is_some()).count();
    out.fresh = out.total - out.here;
    if apply {
        let tx = c.unchecked_transaction()?;
        for (id, _, p) in &rec_new {
            if let Some(p) = p {
                out.moved += tx.execute("UPDATE received SET path=? WHERE rowid=?", params![p.to_string_lossy(), id])?;
            }
        }
        for (id, p) in &rul_new {
            if let Some(p) = p {
                out.moved += tx.execute("UPDATE sync_file SET pc_path=? WHERE rowid=?", params![p.to_string_lossy(), id])?;
            }
        }
        tx.commit()?;
        crate::uflog!("abgleich", "Ziel gewechselt: {} von {} schon da, {} kommen neu ({} Einträge umgestellt)", out.here, out.total, out.fresh, out.moved);
    }
    Ok(out)
}

/// liegt das Foto als Datei in der Bibliothek (nicht über received)?
fn lib_has(c: &Connection, hash: &str) -> Result<bool> {
    let files: Vec<(String, String)> = c
        .prepare_cached("SELECT r.path, f.rel_path FROM asset a JOIN file f ON f.asset_id=a.id JOIN root r ON r.id=f.root_id WHERE a.hash=?")?
        .query_map([hash], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(files.iter().any(|(r, f)| crate::library::abs_path(r, f).is_file()))
}

/// Neues Ziel übernehmen (nach remap mit apply): Ordner samt Kennung, Hinweise zu altem und neuem Ziel weg
pub fn adopt(c: &Connection, old: Option<&Path>, new: &Path) -> Result<()> {
    std::fs::create_dir_all(new)?;
    mark(c, new);
    if let Some(o) = old {
        clear(c, o)?;
    }
    clear(c, new)
}

/// Ziel wechseln – für den Sicherungsordner (rule None) und jede Regel (Some((Gerät, Regel))), ob verloren oder nicht:
/// zählen (apply false); mit apply Pfade umschreiben, Kennung setzen, Einstellung bzw. Regel umstellen
pub fn move_to(c: &Connection, rule: Option<(&str, &str)>, new: &Path, apply: bool) -> Result<Remap> {
    if in_data_dir(c, new) {
        anyhow::bail!(IN_DATA);
    }
    let rl = match rule {
        Some((dev, uid)) => Some(crate::syncrules::rule(c, dev, uid)?.ok_or_else(|| anyhow::anyhow!("Regel unbekannt"))?),
        None => None,
    };
    let old = match &rl {
        Some(r) => Some(PathBuf::from(&r.pc)),
        None => crate::syncwire::sync_target(c)?,
    };
    let path = new.to_string_lossy().to_string();
    let Some(old) = old.filter(|o| o.is_absolute() && norm(o) != norm(new)) else {
        // noch kein Ziel (oder „~/…“ ohne Handy-Ordner) oder dasselbe: nichts abzugleichen
        if apply {
            match &rl {
                Some(r) => {
                    crate::syncrules::save_rule(c, &r.device, Some(&r.uid), &r.phone, &path, &r.name, r.on)?;
                }
                None => db::setting_set(c, "syncTarget", &serde_json::json!(path))?,
            }
        }
        return Ok(Default::default());
    };
    // 1.2.5: Ziel lag im Datenordner (alter Standard am Server) -> Dateien ziehen mit um, doppelte werden übersprungen
    let from_data = in_data_dir(c, &old);
    if apply && from_data {
        migrate(&old, new)?;
    }
    let mut res = remap(c, &old, new, apply)?;
    if !apply && from_data {
        // was noch im alten Ordner liegt, wird mitgenommen – kommt also nicht neu
        res.here = res.total;
        res.fresh = 0;
    }
    if apply {
        res.old = old.to_string_lossy().into();
        adopt(c, Some(&old), new)?;
        match rl {
            Some(r) => {
                crate::syncrules::save_rule(c, &r.device, Some(&r.uid), &r.phone, &path, &r.name, r.on)?;
            }
            None => {
                crate::syncrules::move_rule_targets(c, &old, new)?;
                db::setting_set(c, "syncTarget", &serde_json::json!(path))?;
                // 1.2.6: festgehaltene Handy-Ziele (phoneBase:) am alten Ort ziehen mit
                let pins: Vec<String> = c
                    .prepare("SELECT key, value FROM setting WHERE key LIKE 'phoneBase:%'")?
                    .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                    .filter_map(|x| x.ok())
                    .filter(|(_, v)| serde_json::from_str::<String>(v).is_ok_and(|p| norm(Path::new(&p)) == norm(&old)))
                    .map(|(k, _)| k)
                    .collect();
                for k in pins {
                    db::setting_set(c, &k, &serde_json::json!(path))?;
                }
            }
        }
        recheck(c)?;
    }
    Ok(res)
}

/// 1.2.6: eigenes Ziel EINES Handys (phoneBase:<Gerät>) – Mitglied für sein Handy, Verwalter für das Handy eines
/// Kontos. Das globale syncTarget und andere Handys bleiben; umgestellt werden nur Einträge und Regeln dieses Handys.
pub fn move_phone(c: &Connection, device: &str, new: &Path, apply: bool) -> Result<Remap> {
    if in_data_dir(c, new) {
        anyhow::bail!(IN_DATA);
    }
    let key = format!("phoneBase:{device}");
    let path = new.to_string_lossy().to_string();
    let Some(old) = crate::syncwire::base_of(c, device)?.filter(|o| o.is_absolute() && norm(o) != norm(new)) else {
        if apply {
            db::setting_set(c, &key, &serde_json::json!(path))?;
        }
        return Ok(Default::default());
    };
    // Ziel lag im Datenordner: nur der Ordner dieses Handys zieht mit
    let from_data = in_data_dir(c, &old);
    if apply && from_data {
        let f = crate::syncwire::safe_name(&crate::syncwire::peer_folder(c, device).unwrap_or_default());
        if !f.is_empty() && old.join(&f).is_dir() {
            migrate(&old.join(&f), &new.join(&f))?;
        }
    }
    let mut res = remap_dev(c, &old, new, apply, Some(device))?;
    if !apply && from_data {
        res.here = res.total;
        res.fresh = 0;
    }
    if apply {
        res.old = old.to_string_lossy().into();
        std::fs::create_dir_all(new)?;
        mark(c, new);
        clear(c, new)?;
        crate::syncrules::move_rule_targets_dev(c, &old, new, Some(device))?;
        db::setting_set(c, &key, &serde_json::json!(path))?;
        recheck(c)?;
    }
    Ok(res)
}

/// 1.2.5: Dateien aus dem alten Ziel (im Datenordner) an dieselbe Stelle im neuen verschieben. Liegt dort schon
/// dieselbe Datei (ganzer Inhalt gleich), fällt die alte weg; liegt dort eine andere, bleibt die alte, wo sie ist.
/// Ordner mit Punkt (Eingang, Papierkorb, Kennung) bleiben zurück.
fn migrate(old: &Path, new: &Path) -> Result<()> {
    let (mut moved, mut dup, mut kept) = (0usize, 0usize, 0usize);
    for f in crate::syncrules::list_files(old) {
        let src = join_rel(old, &f.rel);
        let dst = join_rel(new, &f.rel);
        if dst.exists() {
            let same = matches!((full_hash(&src), full_hash(&dst)), (Ok(a), Ok(b)) if a == b);
            if same {
                std::fs::remove_file(&src)?;
                dup += 1;
            } else {
                crate::uflog!("abgleich", "Umzug: {} liegt am neuen Ziel schon mit anderem Inhalt – bleibt im alten Ordner", f.rel);
                kept += 1;
            }
            continue;
        }
        if let Some(p) = dst.parent() {
            std::fs::create_dir_all(p)?;
        }
        if std::fs::rename(&src, &dst).is_err() {
            // anderes Laufwerk: kopieren, Zeit übernehmen, dann löschen
            std::fs::copy(&src, &dst)?;
            if let Ok(t) = std::fs::metadata(&src).and_then(|m| m.modified()) {
                let _ = std::fs::File::options().write(true).open(&dst).and_then(|h| h.set_modified(t));
            }
            std::fs::remove_file(&src)?;
        }
        moved += 1;
    }
    crate::uflog!("abgleich", "Umzug aus dem Datenordner: {moved} verschoben, {dup} doppelt übersprungen, {kept} behalten");
    Ok(())
}

/// 1.2.2: Der alte Ordner nach „Ziel ändern“ enthält nur Kopien – so viele Dateien, so viele Bytes
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Copies {
    pub path: String,
    pub files: usize,
    pub bytes: u64,
}

/// BLAKE3 über die ganze Datei (für „nur Kopien“ reicht der schnelle Hash über Anfang und Ende nicht)
fn full_hash(p: &Path) -> std::io::Result<blake3::Hash> {
    use std::io::Read;
    let mut f = std::fs::File::open(p)?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(h.finalize());
        }
        h.update(&buf[..n]);
    }
}

/// 1.2.2: Liegt jede Datei des alten Ordners (außer der Kennung) im neuen Ziel – gleiche Größe, gleicher Inhalt
/// (ganze Datei verglichen), Ort darin egal? Dann Some (Anzahl, Größe) – die Oberfläche bietet den Papierkorb an,
/// gelöscht wird nie von selbst. None: alter Ordner fehlt, liegt im neuen (oder umgekehrt), enthält eine Verknüpfung,
/// ist nicht ganz lesbar oder eine Datei fehlt im neuen Ziel.
pub fn old_copies(old: &Path, new: &Path) -> Result<Option<Copies>> {
    let (o, n) = (norm(old), norm(new));
    if !old.is_dir() || !new.is_dir() || o == n || under(&o, &n).is_some() || under(&n, &o).is_some() {
        return Ok(None);
    }
    // alle Dateien im alten Ordner; eine Verknüpfung oder ein unlesbarer Eintrag -> nicht anbieten
    let mut files = vec![];
    for e in walkdir::WalkDir::new(old).follow_links(false).min_depth(1) {
        let Ok(e) = e else { return Ok(None) };
        let ft = e.file_type();
        if ft.is_symlink() {
            return Ok(None);
        }
        if ft.is_file() && !(e.depth() == 1 && e.file_name() == MARK) {
            let Ok(m) = e.metadata() else { return Ok(None) };
            files.push((e.into_path(), m.len()));
        }
    }
    // neues Ziel nach Größe
    let mut by_size: std::collections::HashMap<u64, Vec<PathBuf>> = Default::default();
    for e in walkdir::WalkDir::new(new).follow_links(false).into_iter().flatten() {
        if e.file_type().is_file() {
            if let Ok(m) = e.metadata() {
                by_size.entry(m.len()).or_default().push(e.into_path());
            }
        }
    }
    let mut quick: std::collections::HashMap<PathBuf, String> = Default::default();
    let mut qh = |p: &Path| -> Option<String> {
        if let Some(h) = quick.get(p) {
            return Some(h.clone());
        }
        let h = crate::hash::quick_hash(p).ok()?.0;
        quick.insert(p.to_path_buf(), h.clone());
        Some(h)
    };
    let mut bytes = 0u64;
    for (p, size) in &files {
        let Some(cands) = by_size.get(size) else { return Ok(None) };
        let Some(q) = qh(p) else { return Ok(None) };
        let mine = std::cell::OnceCell::new();
        let found = cands.iter().any(|x| {
            qh(x).as_deref() == Some(q.as_str())
                && match (mine.get_or_init(|| full_hash(p).ok()), full_hash(x).ok()) {
                    (Some(a), Some(b)) => *a == b,
                    _ => false,
                }
        });
        if !found {
            return Ok(None);
        }
        bytes += size;
    }
    Ok(Some(Copies { path: old.to_string_lossy().into(), files: files.len(), bytes }))
}

/// 1.2.2: alten Ordner (nur Kopien, eben neu geprüft) in den Papierkorb – erst der von Windows, sonst der von Unforget
/// (Freigabe bzw. Ort, mit Rechteprüfung). Nur nach Rückfrage in der Oberfläche.
pub fn trash_old(c: &Connection, old: &Path, new: &Path) -> Result<Copies> {
    let Some(cp) = old_copies(old, new)? else { anyhow::bail!("Der alte Ordner enthält nicht nur Kopien – er bleibt.") };
    if crate::fsops::has_recycle_bin(old) {
        crate::platform::recycle(old)?;
    } else {
        let out = crate::fileman::trash(c, &[old.to_string_lossy().into()])?;
        if out.done == 0 {
            crate::uflog!("abgleich", "Alter Sicherungsordner: Papierkorb ging nicht ({})", out.failed.join(", "));
            anyhow::bail!("Papierkorb ging nicht – der alte Ordner bleibt.");
        }
    }
    crate::uflog!("abgleich", "Alter Sicherungsordner in den Papierkorb ({} Dateien, nur Kopien)", cp.files);
    Ok(cp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syncwire::{add_peer, missing, receive, Up};

    fn photo(dir: &Path, i: u32) -> (String, Up, Vec<u8>) {
        let data: Vec<u8> = (0..(900 + i * 41)).map(|k| ((k * 11 + i) % 251) as u8).collect();
        let src = dir.join(format!("src{i}.jpg"));
        std::fs::write(&src, &data).unwrap();
        let (hash, size) = crate::hash::quick_hash(&src).unwrap();
        let up = Up { hash: hash.clone(), name: format!("IMG_{i}.jpg"), rel_dir: "DCIM/Camera".into(), taken: 1_700_000_000_000, mtime: 0, total: size, offset: 0, shared: false };
        (hash, up, data)
    }

    /// 1.2.2: alter Ordner nur Kopien? Ort im neuen Ziel egal, Kennung zählt nicht; eine fehlende oder nur in der
    /// Mitte andere Datei (schneller Hash gleich) -> nein; ineinander liegende Ordner -> nein
    #[test]
    fn old_folder_only_copies() {
        let dir = std::env::temp_dir().join(format!("uf-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (old, new) = (dir.join("alt"), dir.join("neu"));
        std::fs::create_dir_all(old.join("DCIM").join("Camera")).unwrap();
        std::fs::create_dir_all(new.join("woanders")).unwrap();
        let big: Vec<u8> = (0..900_000u32).map(|k| (k % 251) as u8).collect();
        std::fs::write(old.join("a.jpg"), b"foto a").unwrap();
        std::fs::write(old.join("DCIM").join("Camera").join("b.mp4"), &big).unwrap();
        std::fs::write(old.join(MARK), b"Unforget\nalt\n").unwrap();
        std::fs::write(new.join("woanders").join("a-kopie.jpg"), b"foto a").unwrap();
        std::fs::write(new.join("b.mp4"), &big).unwrap();
        let cp = old_copies(&old, &new).unwrap().expect("nur Kopien");
        assert_eq!((cp.files, cp.bytes), (2, 6 + big.len() as u64));
        // ineinander: nie anbieten
        assert!(old_copies(&old, &old.join("DCIM")).unwrap().is_none());
        assert!(old_copies(&new.join("woanders"), &new).unwrap().is_none());
        // in der Mitte anders (Anfang und Ende gleich -> schneller Hash gleich): keine Kopie
        let mut other = big.clone();
        other[450_000] ^= 1;
        std::fs::write(new.join("b.mp4"), &other).unwrap();
        assert_eq!(crate::hash::quick_hash(&new.join("b.mp4")).unwrap().0, crate::hash::quick_hash(&old.join("DCIM/Camera/b.mp4")).unwrap().0);
        assert!(old_copies(&old, &new).unwrap().is_none(), "Mitte anders");
        std::fs::write(new.join("b.mp4"), &big).unwrap();
        // eine Datei nur im alten Ordner: nein
        std::fs::write(old.join("c.txt"), b"nur hier").unwrap();
        assert!(old_copies(&old, &new).unwrap().is_none());
        std::fs::remove_file(old.join("c.txt")).unwrap();
        assert!(old_copies(&old, &new).unwrap().is_some());
        // alter Ordner weg: nichts
        assert!(old_copies(&dir.join("gibts-nicht"), &new).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 1.2.5: Datenordner selbst und darunter zählt, ein Nachbar mit gleichem Anfang nicht
    #[test]
    fn data_dir_inside() {
        let d = norm(Path::new("/var/lib/unforget"));
        assert!(inside(&d, &norm(Path::new("/var/lib/unforget"))));
        assert!(inside(&d, &norm(Path::new("/var/lib/unforget/Handys/A"))));
        assert!(inside(&d, &norm(Path::new("/var/lib/unforget/"))));
        assert!(!inside(&d, &norm(Path::new("/var/lib/unforget2/Handys"))));
        assert!(!inside(&d, &norm(Path::new("/srv/fotos"))));
        assert!(!inside("", "/x"));
    }

    /// neu / ok / verloren / alter Ordner ohne Kennung / missing bei „verloren“ / Wechsel mit Prüfsummen-Abgleich
    #[test]
    fn target_states_and_remap() {
        let dir = std::env::temp_dir().join(format!("uf-tgt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db = db::Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        let ziel = dir.join("nas").join("HandySync");
        std::fs::create_dir_all(dir.join("nas")).unwrap();
        db::setting_set(&c, "syncTarget", &serde_json::json!(ziel.to_string_lossy())).unwrap();
        add_peer(&c, "ph", "Handy", "phone", &[0u8; 32], None, "mine").unwrap();
        // neu: noch nie etwas angekommen, Ordner fehlt -> wird beim ersten Foto angelegt, mit Kennung
        assert_eq!(photos(&c, &ziel).unwrap(), State::New);
        let ps: Vec<_> = (0..4).map(|i| photo(&dir, i)).collect();
        let all: Vec<String> = ps.iter().map(|p| p.0.clone()).collect();
        assert_eq!(missing(&c, &all).unwrap().len(), 4);
        for (_, up, d) in &ps {
            receive(&c, "ph", "Handy", up, d).unwrap().unwrap();
        }
        assert!(ziel.join(MARK).is_file(), "Kennung beim Anlegen");
        assert_eq!(photos(&c, &ziel).unwrap(), State::Ok);
        assert!(missing(&c, &all).unwrap().is_empty());
        // einzelne Datei am PC gelöscht (Ordner mit Kennung da): kommt wieder wie bisher
        let p0: String = c.query_row("SELECT path FROM received WHERE hash=?", [&all[0]], |r| r.get(0)).unwrap();
        std::fs::remove_file(&p0).unwrap();
        assert_eq!(missing(&c, &all).unwrap(), vec![all[0].clone()]);
        receive(&c, "ph", "Handy", &ps[0].1, &ps[0].2).unwrap().unwrap();
        // alter Ordner ohne Kennung (vor 1.2.1), bekannte Dateien da -> ok, Kennung wird geschrieben
        std::fs::remove_file(ziel.join(MARK)).unwrap();
        assert_eq!(photos(&c, &ziel).unwrap(), State::Ok);
        assert!(ziel.join(MARK).is_file());
        // Umzug am NAS: Ordner weg, Freigabe darüber noch da -> verloren: nichts anfordern, nichts anlegen, Hinweis
        let umzug = dir.join("nas2").join("HandySync");
        std::fs::create_dir_all(umzug.parent().unwrap()).unwrap();
        std::fs::rename(&ziel, &umzug).unwrap();
        assert!(missing(&c, &all).unwrap().is_empty(), "verloren: nichts neu anfordern");
        assert!(receive(&c, "ph", "Handy", &ps[1].1, &ps[1].2).is_err(), "verloren: nichts annehmen");
        assert!(!ziel.exists(), "verloren: nichts anlegen");
        assert!(crate::syncwire::check_photos(&c).is_err());
        let l = list(&c).unwrap();
        assert_eq!((l.len(), l[0].kind.as_str(), l[0].files), (1, "photos", 4));
        // Ordner leer neu da (ohne Kennung, ohne bekannte Dateien): weiter verloren
        std::fs::create_dir_all(&ziel).unwrap();
        assert_eq!(photos(&c, &ziel).unwrap(), State::Lost);
        std::fs::remove_dir(&ziel).unwrap();
        // „Ziel ändern“ auf den verschobenen Ordner: erst zählen, dann umstellen – nichts kommt neu
        let r = remap(&c, &ziel, &umzug, false).unwrap();
        assert_eq!((r.total, r.here, r.fresh, r.moved), (4, 4, 0, 0));
        // ein Foto anders einsortiert: wird über die Prüfsumme gefunden
        let p2: String = c.query_row("SELECT path FROM received WHERE hash=?", [&all[2]], |r| r.get(0)).unwrap();
        let rest = Path::new(&p2).strip_prefix(&ziel).unwrap().to_path_buf();
        std::fs::rename(umzug.join(&rest), umzug.join("woanders.jpg")).unwrap();
        let r = remap(&c, &ziel, &umzug, true).unwrap();
        assert_eq!((r.total, r.here, r.fresh, r.moved), (4, 4, 0, 4));
        let sep = if cfg!(windows) { '/' } else { '\\' };
        let ps2: Vec<String> = c.prepare("SELECT path FROM received").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert!(ps2.iter().all(|p| !p.contains(sep)), "Trennzeichen des Systems: {ps2:?}");
        adopt(&c, Some(&ziel), &umzug).unwrap();
        db::setting_set(&c, "syncTarget", &serde_json::json!(umzug.to_string_lossy())).unwrap();
        assert!(list(&c).unwrap().is_empty(), "Hinweis weg");
        assert!(missing(&c, &all).unwrap().is_empty(), "nach dem Wechsel: 0 neu");
        // Wechsel auf einen leeren Ordner: alles käme neu (das sagt die Rückfrage vorher)
        let leer = dir.join("leer");
        std::fs::create_dir_all(&leer).unwrap();
        let r = remap(&c, &umzug, &leer, false).unwrap();
        assert_eq!((r.total, r.here, r.fresh), (4, 0, 4));
        // „Ordner neu anlegen“: danach kommt alles, was fehlt, neu
        std::fs::remove_dir_all(&umzug).unwrap();
        assert_eq!(photos(&c, &umzug).unwrap(), State::Lost);
        assert!(missing(&c, &all).unwrap().is_empty());
        recreate(&c, &umzug).unwrap();
        assert!(list(&c).unwrap().is_empty());
        assert_eq!(missing(&c, &all).unwrap().len(), 4);
        // nie benutzt und nicht erreichbar: weg (kein Hinweis)
        if cfg!(windows) {
            assert_eq!(photos(&c, Path::new("\\\\nicht-da-uf\\freigabe\\neu")).unwrap(), State::Away);
            assert!(list(&c).unwrap().is_empty());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Regel: Ziel verloren -> need fragt nichts an, fput nimmt nichts an und legt nichts an; fester Pfad unter dem
    /// alten Sicherungsordner zieht mit um, danach ist alles da (0 neu)
    #[test]
    fn rule_target_lost() {
        use crate::syncrules::{fput, move_rule_targets, need, save_rule, FPut, FileInfo};
        let dir = std::env::temp_dir().join(format!("uf-tgtr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db = db::Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        let alt = dir.join("nas").join("Sync");
        std::fs::create_dir_all(dir.join("nas")).unwrap();
        add_peer(&c, "ph", "Handy", "phone", &[0u8; 32], None, "mine").unwrap();
        let pc = alt.join("Handy").join("Dokumente");
        let uid = save_rule(&c, "ph", None, "/storage/emulated/0/Documents", &pc.to_string_lossy(), "Dokumente", true).unwrap();
        let owner = format!("rule:{uid}");
        let data = b"hallo welt".to_vec();
        let fi = FileInfo { rel: "a/brief.txt".into(), size: data.len() as u64, mtime: 5, qh: None };
        assert_eq!(need(&c, "ph", &owner, &[fi.clone()], true).unwrap().len(), 1, "neu: wird angefordert");
        let h = FPut { owner: owner.clone(), rel: fi.rel.clone(), size: fi.size, mtime: 5, offset: 0 };
        fput(&c, "ph", &h, &data).unwrap().unwrap();
        assert!(pc.join(MARK).is_file());
        assert!(need(&c, "ph", &owner, &[fi.clone()], true).unwrap().is_empty());
        // NAS-Umzug: Ordner weg
        let neu = dir.join("nas2").join("Sync");
        std::fs::create_dir_all(neu.parent().unwrap()).unwrap();
        std::fs::rename(&alt, &neu).unwrap();
        assert!(need(&c, "ph", &owner, &[fi.clone()], true).unwrap().is_empty(), "verloren: nichts anfordern");
        assert!(fput(&c, "ph", &h, &data).is_err());
        assert!(!pc.exists(), "verloren: nichts anlegen");
        assert_eq!(list(&c).unwrap()[0].kind, "rule");
        // Sicherungsordner wechselt: Einträge und fester Regelpfad ziehen um, danach 0 neu
        let r = remap(&c, &alt, &neu, true).unwrap();
        assert_eq!((r.total, r.here, r.fresh), (1, 1, 0));
        assert_eq!(move_rule_targets(&c, &alt, &neu).unwrap(), 1);
        let npc = crate::syncrules::rule(&c, "ph", &uid).unwrap().unwrap().pc;
        assert_eq!(PathBuf::from(&npc), neu.join("Handy").join("Dokumente"));
        assert!(recheck(&c).unwrap().is_empty(), "Hinweis zur alten Regel weg");
        assert!(need(&c, "ph", &owner, &[fi], true).unwrap().is_empty(), "nichts neu");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Regel-Ziel in der Regel-Liste ändern (Ziel nicht verloren): derselbe Weg wie auf der Karte – zählen,
    /// Einträge umschreiben, Kennung im neuen Ordner, Regel umgestellt, danach 0 neu; leerer Ordner: alles käme neu
    #[test]
    fn rule_target_change() {
        use crate::syncrules::{fput, need, save_rule, FPut, FileInfo};
        let dir = std::env::temp_dir().join(format!("uf-tgtc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db = db::Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        add_peer(&c, "ph", "Handy", "phone", &[0u8; 32], None, "mine").unwrap();
        let alt = dir.join("alt").join("Dokumente");
        std::fs::create_dir_all(alt.parent().unwrap()).unwrap();
        let uid = save_rule(&c, "ph", None, "/storage/emulated/0/Documents", &alt.to_string_lossy(), "Dokumente", true).unwrap();
        let owner = format!("rule:{uid}");
        let data = b"hallo welt".to_vec();
        let fi = FileInfo { rel: "a/brief.txt".into(), size: data.len() as u64, mtime: 5, qh: None };
        let h = FPut { owner: owner.clone(), rel: fi.rel.clone(), size: fi.size, mtime: 5, offset: 0 };
        fput(&c, "ph", &h, &data).unwrap().unwrap();
        // leerer neuer Ordner: Vorschau sagt „1 kommt neu“, ohne etwas zu ändern
        let leer = dir.join("leer");
        std::fs::create_dir_all(&leer).unwrap();
        let r = move_to(&c, Some(("ph", &uid)), &leer, false).unwrap();
        assert_eq!((r.total, r.here, r.fresh), (1, 0, 1));
        assert_eq!(PathBuf::from(crate::syncrules::rule(&c, "ph", &uid).unwrap().unwrap().pc), alt, "Vorschau ändert nichts");
        // Ordner kopiert (Kopie ohne Kennung): umstellen
        let neu = dir.join("neu").join("Doku");
        std::fs::create_dir_all(neu.join("a")).unwrap();
        std::fs::copy(alt.join("a").join("brief.txt"), neu.join("a").join("brief.txt")).unwrap();
        let r = move_to(&c, Some(("ph", &uid)), &neu, true).unwrap();
        assert_eq!((r.total, r.here, r.fresh), (1, 1, 0));
        assert_eq!(PathBuf::from(crate::syncrules::rule(&c, "ph", &uid).unwrap().unwrap().pc), neu);
        assert!(neu.join(MARK).is_file(), "Kennung im neuen Ordner");
        let pp: String = c.query_row("SELECT pc_path FROM sync_file", [], |r| r.get(0)).unwrap();
        assert_eq!(PathBuf::from(pp), neu.join("a").join("brief.txt"), "Eintrag umgeschrieben");
        assert!(need(&c, "ph", &owner, &[fi], true).unwrap().is_empty(), "nichts kommt doppelt");
        // dasselbe Ziel noch einmal: nichts zu tun
        assert_eq!(move_to(&c, Some(("ph", &uid)), &neu, false).unwrap().total, 0);
        assert!(move_to(&c, Some(("ph", "gibtsnicht")), &neu, false).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 1.2.5: Ziel lag im Datenordner, neues Ziel hat schon Dateien aus einer früheren PC-Sicherung: Dateien ziehen
    /// mit um (doppelte fallen weg), Regel landet wieder unter <Ziel>/<Handy>/Kamera, nichts kommt neu oder als „(2)“
    #[test]
    fn move_from_data_dir_with_existing() {
        use crate::syncrules::{fput, need, save_rule, FPut, FileInfo};
        let dir = std::env::temp_dir().join(format!("uf-tgtd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let data = dir.join("data");
        let db = db::Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        add_peer(&c, "ph", "Handy", "phone", &[0u8; 32], None, "mine").unwrap();
        let alt = data.join("Handys");
        db::setting_set(&c, "syncTarget", &serde_json::json!(alt.to_string_lossy())).unwrap();
        let uid = save_rule(&c, "ph", None, "/storage/emulated/0/DCIM/Camera", &alt.join("Handy").join("Kamera").to_string_lossy(), "Kamera", true).unwrap();
        let owner = format!("rule:{uid}");
        let put = |rel: &str, d: &[u8]| {
            let h = FPut { owner: owner.clone(), rel: rel.into(), size: d.len() as u64, mtime: 5, offset: 0 };
            fput(&c, "ph", &h, d).unwrap().unwrap();
        };
        put("a.jpg", b"foto a");
        put("b.jpg", b"foto b");
        // ab hier gilt der Datenordner (wie am Server nach dem Start)
        set_data_dir(&data);
        let neu = dir.join("share").join("HandySync");
        let kam = neu.join("Handy").join("Kamera");
        std::fs::create_dir_all(&kam).unwrap();
        std::fs::write(kam.join("a.jpg"), b"foto a").unwrap();
        std::fs::write(kam.join("c.jpg"), b"foto c").unwrap();
        assert!(move_to(&c, None, &data.join("x"), false).is_err(), "Datenordner als Ziel abgelehnt");
        let r = move_to(&c, None, &neu, false).unwrap();
        assert_eq!((r.total, r.fresh), (2, 0), "Vorschau: nichts kommt neu");
        move_to(&c, None, &neu, true).unwrap();
        assert_eq!(PathBuf::from(crate::syncrules::rule(&c, "ph", &uid).unwrap().unwrap().pc), kam, "Regel ohne Zusatzordner");
        assert!(kam.join("b.jpg").is_file(), "b.jpg mit umgezogen");
        assert!(!alt.join("Handy").join("Kamera").join("a.jpg").exists(), "doppelte a.jpg im alten Ordner weg");
        assert!(!alt.join("Handy").join("Kamera").join("b.jpg").exists());
        let fi = |rel: &str| {
            let p = kam.join(rel);
            FileInfo { rel: rel.into(), size: std::fs::metadata(&p).unwrap().len(), mtime: 5, qh: Some(crate::hash::quick_hash(&p).unwrap().0) }
        };
        let all = [fi("a.jpg"), fi("b.jpg"), fi("c.jpg")];
        assert!(need(&c, "ph", &owner, &all, true).unwrap().is_empty(), "nichts doppelt holen, auch c.jpg aus der alten Sicherung");
        let names: Vec<String> = std::fs::read_dir(&kam).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into()).collect();
        assert!(names.iter().all(|n| !n.contains(" (")), "keine (2)-Kopien: {names:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
