// 0.4 NAS (nur Server): Freigaben, Rechte je Konto, Handy gehoert einem Konto, persoenliche Favoriten – und der
// Sichtbereich je Anfrage (Scope). Konten (Name, Passwort, Rolle) verwaltet die Server-Huelle (server-auth.json);
// hier nur ihre Nummern.
//
// Regeln (docs/konzept-0.4.md, E1/E7):
//   - Eine Datei gehoert zur speziellsten Freigabe, in der sie liegt.
//   - In einer Freigabe sieht man sie mit Recht „lesen“ (1) oder „lesen+schreiben“ (2); in Fotos/Dokumenten/Karte/
//     Personen/Alben nur, wenn die Freigabe „In Fotos und Dokumenten zeigen“ (show) an hat.
//   - Ausserhalb jeder Freigabe (Bibliotheksordner des Servers wie in 0.3) sehen nur Verwalter.
//   - Ohne Scope (PC, Handy, Hintergrund-Aufgaben, Server mit nur einem Konto) gilt alles wie bisher.
// Der Scope gilt fuer den Thread, der den Befehl ausfuehrt (die Server-Huelle setzt ihn je Anfrage, uf-app fuehrt
// Befehle im aufrufenden Thread aus).
use crate::db;
use crate::library::norm_path;
use anyhow::{bail, Result};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const READ: u8 = 1;
pub const WRITE: u8 = 2;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Share {
    pub id: i64,
    pub name: String,
    pub path: String,
    /// In Fotos und Dokumenten zeigen (sonst reine Dateiablage)
    pub show: bool,
    /// Papierkorb (Samba recycle + Unforget)
    pub trash: bool,
    /// im Windows-Netz sichtbar (browseable)
    pub net: bool,
    /// eigene Freigabe dieses Kontos (Ziel seiner Handys)
    pub personal: Option<i64>,
    /// 1.2: Vorgängerversionen (Samba shadow_copy2 auf ZFS-Snapshots), nur Server
    #[serde(default)]
    pub snapshots: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Right {
    pub share_id: i64,
    pub account: i64,
    pub level: u8,
}

// ---------- Generation: jede Aenderung an Freigaben/Rechten macht die Zwischenspeicher ungueltig ----------
static GEN: AtomicU64 = AtomicU64::new(1);
fn bump() {
    GEN.fetch_add(1, Ordering::Relaxed);
}

/// Erlaubter Freigabe-Name (auch fuer Samba): Buchstaben, Ziffern, Leerzeichen, - _ . ; 1–40 Zeichen; keine
/// reservierten Namen
pub fn valid_name(name: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 40 {
        bail!("Name angeben (höchstens 40 Zeichen).");
    }
    if !n.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.')) || n.starts_with('.') {
        bail!("Im Namen nur Buchstaben, Ziffern, Leerzeichen und - _ . verwenden.");
    }
    let low = n.to_lowercase();
    if ["global", "homes", "printers", "print$", "ipc$"].contains(&low.as_str()) {
        bail!("Dieser Name ist reserviert.");
    }
    Ok(n.to_string())
}

fn row_share(r: &rusqlite::Row) -> rusqlite::Result<Share> {
    Ok(Share {
        id: r.get(0)?,
        name: r.get(1)?,
        path: r.get(2)?,
        show: r.get::<_, i64>(3)? != 0,
        trash: r.get::<_, i64>(4)? != 0,
        net: r.get::<_, i64>(5)? != 0,
        personal: r.get(6)?,
        snapshots: r.get::<_, i64>(7)? != 0,
    })
}

pub fn shares(c: &Connection) -> Result<Vec<Share>> {
    let mut s = c.prepare("SELECT id, name, path, show, trash, net, personal, snapshots FROM nas_share ORDER BY name COLLATE NOCASE")?;
    let v = s.query_map([], row_share)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(v)
}

pub fn share(c: &Connection, id: i64) -> Result<Option<Share>> {
    Ok(c.query_row("SELECT id, name, path, show, trash, net, personal, snapshots FROM nas_share WHERE id=?", [id], row_share).optional()?)
}

pub fn rights(c: &Connection) -> Result<Vec<Right>> {
    let mut s = c.prepare("SELECT share_id, account, level FROM nas_right ORDER BY share_id, account")?;
    let v = s.query_map([], |r| Ok(Right { share_id: r.get(0)?, account: r.get(1)?, level: r.get::<_, i64>(2)? as u8 }))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(v)
}

/// Freigabe anlegen (id None) oder aendern. Pfad: absolut, ohne „..“; zwei Freigaben duerfen nicht denselben Ordner
/// haben (verschachtelt ist erlaubt – die speziellste gewinnt).
pub fn save_share(c: &Connection, id: Option<i64>, name: &str, path: &str, show: bool, trash: bool, net: bool, personal: Option<i64>) -> Result<i64> {
    let name = valid_name(name)?;
    let p = path.trim().trim_end_matches(['/', '\\']).to_string();
    let pp = std::path::Path::new(&p);
    if p.is_empty() || !pp.is_absolute() || pp.components().any(|x| matches!(x, std::path::Component::ParentDir)) {
        bail!("Ordner als vollständigen Pfad angeben.");
    }
    let same: Option<i64> = c
        .prepare("SELECT id, path FROM nas_share")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .filter_map(|x| x.ok())
        .find(|(i, q)| Some(*i) != id && norm_path(q) == norm_path(&p))
        .map(|x| x.0);
    if same.is_some() {
        bail!("Für diesen Ordner gibt es schon eine Freigabe.");
    }
    // 1.2.6: höchstens eine eigene Freigabe je Konto
    if let Some(a) = personal {
        if let Some(o) = personal_share(c, a)?.filter(|o| Some(o.id) != id) {
            bail!("Dieses Konto hat schon eine eigene Freigabe: {}", o.name);
        }
    }
    let id = match id {
        Some(id) => {
            let n = c.execute(
                "UPDATE nas_share SET name=?2, path=?3, show=?4, trash=?5, net=?6, personal=?7 WHERE id=?1",
                params![id, name, p, show as i64, trash as i64, net as i64, personal],
            )?;
            if n == 0 {
                bail!("Freigabe nicht gefunden.");
            }
            id
        }
        None => {
            c.execute(
                "INSERT INTO nas_share(name, path, show, trash, net, personal, created) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![name, p, show as i64, trash as i64, net as i64, personal, db::now_ms()],
            )
            .map_err(|e| if e.to_string().contains("UNIQUE") { anyhow::anyhow!("Den Namen gibt es schon.") } else { e.into() })?;
            c.last_insert_rowid()
        }
    };
    bump();
    Ok(id)
}

/// 1.2: Vorgängerversionen an/aus (eigene Funktion: save_share bleibt wie bisher)
pub fn set_snapshots(c: &Connection, id: i64, on: bool) -> Result<()> {
    c.execute("UPDATE nas_share SET snapshots=?2 WHERE id=?1", params![id, on as i64])?;
    bump();
    Ok(())
}

/// Freigabe entfernen – nur aus Unforget und Samba; der Ordner und seine Dateien bleiben
pub fn delete_share(c: &Connection, id: i64) -> Result<()> {
    c.execute("DELETE FROM nas_share WHERE id=?", [id])?;
    bump();
    Ok(())
}

/// Recht setzen (level 0 = kein Zugriff)
pub fn set_right(c: &Connection, share_id: i64, account: i64, level: u8) -> Result<()> {
    if level == 0 {
        c.execute("DELETE FROM nas_right WHERE share_id=? AND account=?", params![share_id, account])?;
    } else {
        c.execute(
            "INSERT INTO nas_right(share_id, account, level) VALUES(?1, ?2, ?3) ON CONFLICT(share_id, account) DO UPDATE SET level=excluded.level",
            params![share_id, account, level.min(WRITE) as i64],
        )?;
    }
    bump();
    Ok(())
}

/// Konto geloescht: Rechte weg, eigene Freigaben und Handys gehen an `heir` (Verwalter); Dateien bleiben
pub fn account_removed(c: &Connection, account: i64, heir: i64) -> Result<()> {
    let tx = c.unchecked_transaction()?;
    tx.execute("DELETE FROM nas_right WHERE account=?", [account])?;
    tx.execute("UPDATE nas_share SET personal=NULL WHERE personal=?", [account])?;
    tx.execute("UPDATE nas_phone SET account=? WHERE account=?", params![heir, account])?;
    tx.execute("DELETE FROM nas_fav WHERE account=?", [account])?;
    tx.execute("DELETE FROM member_wait WHERE account=?", [account])?;
    tx.commit()?;
    bump();
    Ok(())
}

/// Speziellste Freigabe, in der der Pfad liegt (unabhaengig vom Konto)
pub fn share_containing(c: &Connection, full: &str) -> Result<Option<Share>> {
    let f = norm_path(full);
    let mut best: Option<Share> = None;
    for s in shares(c)? {
        let d = norm_path(&s.path);
        let inside = f == d || (f.len() > d.len() && f.starts_with(d.as_str()) && f.as_bytes()[d.len()] == b'/');
        if inside && best.as_ref().map(|b| norm_path(&b.path).len() < d.len()).unwrap_or(true) {
            best = Some(s);
        }
    }
    Ok(best)
}

// ---------- Handys gehoeren einem Konto ----------
pub fn phone_owner(c: &Connection, device: &str) -> Result<Option<i64>> {
    Ok(c.query_row("SELECT account FROM nas_phone WHERE device=?", [device], |r| r.get(0)).optional()?)
}

pub fn set_phone_owner(c: &Connection, device: &str, account: i64) -> Result<()> {
    c.execute("INSERT INTO nas_phone(device, account) VALUES(?1, ?2) ON CONFLICT(device) DO UPDATE SET account=excluded.account", params![device, account])?;
    bump();
    Ok(())
}

pub fn phones_of(c: &Connection, account: i64) -> Result<Vec<String>> {
    let mut s = c.prepare("SELECT device FROM nas_phone WHERE account=? ORDER BY device")?;
    let v = s.query_map([account], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(v)
}

/// 1.2.6: Die eigene Freigabe eines Kontos wird markiert oder aufgehoben. Handys des Kontos mit bestätigtem Ziel
/// (Einrichtung abgeschlossen, Ziel nicht im Datenordner) behalten es: phoneBase:<Gerät>. Neue Handys und der
/// Vorschlag nehmen danach die eigene Freigabe. `new_base` = Ziel nach der Änderung (gleich -> nichts festhalten).
pub fn pin_phone_bases(c: &Connection, account: i64, new_base: Option<&std::path::Path>) -> Result<usize> {
    let mut n = 0;
    for d in phones_of(c, account)? {
        let get = |k: String| db::setting_get(c, &k).ok().flatten();
        if get(format!("setupPending:{d}")).and_then(|v| v.as_bool()) == Some(true) || get(format!("phoneBase:{d}")).is_some() {
            continue;
        }
        let Some(b) = crate::syncwire::base_of(c, &d)? else { continue };
        if crate::synctarget::in_data_dir(c, &b) || new_base.is_some_and(|nb| norm_path(&nb.to_string_lossy()) == norm_path(&b.to_string_lossy())) {
            continue;
        }
        db::setting_set(c, &format!("phoneBase:{d}"), &serde_json::json!(b.to_string_lossy()))?;
        n += 1;
    }
    Ok(n)
}

/// Eigene Freigabe des Kontos (Ziel seiner Handys)
pub fn personal_share(c: &Connection, account: i64) -> Result<Option<Share>> {
    Ok(c.query_row("SELECT id, name, path, show, trash, net, personal, snapshots FROM nas_share WHERE personal=? ORDER BY id LIMIT 1", [account], row_share).optional()?)
}

// ---------- persoenliche Favoriten (Mitglieder; Verwalter nutzen die gemeinsame Tabelle fav wie bisher) ----------
pub fn fav_list(c: &Connection, account: i64) -> Result<Vec<i64>> {
    let mut s = c.prepare("SELECT asset_id FROM nas_fav WHERE account=?")?;
    let v = s.query_map([account], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
    Ok(v)
}

pub fn fav_set(c: &Connection, account: i64, ids: &[i64], on: bool) -> Result<()> {
    let tx = c.unchecked_transaction()?;
    for &id in ids {
        if on {
            tx.execute("INSERT OR IGNORE INTO nas_fav(account, asset_id, added) SELECT ?1, id, ?3 FROM asset WHERE id=?2", params![account, id, db::now_ms()])?;
        } else {
            tx.execute("DELETE FROM nas_fav WHERE account=? AND asset_id=?", params![account, id])?;
        }
    }
    tx.commit()?;
    Ok(())
}

// ---------- Sichtbereich ----------
#[derive(Debug, Clone)]
pub struct Scope {
    pub account: i64,
    pub admin: bool,
    /// Freigaben mit Recht (> 0) dieses Kontos
    pub mine: Vec<(Share, u8)>,
    /// alle Freigaben (normierte Pfade, laengster zuerst) – fuer „gehoert zu welcher Freigabe“
    all: Vec<(String, i64)>,
    gen: u64,
}

impl Scope {
    pub fn load(c: &Connection, account: i64, admin: bool) -> Result<Scope> {
        let all_shares = shares(c)?;
        let rights = rights(c)?;
        let mine = all_shares
            .iter()
            .filter_map(|s| rights.iter().find(|r| r.share_id == s.id && r.account == account && r.level > 0).map(|r| (s.clone(), r.level)))
            .collect();
        let mut all: Vec<(String, i64)> = all_shares.iter().map(|s| (norm_path(&s.path), s.id)).collect();
        all.sort_by_key(|(p, _)| std::cmp::Reverse(p.len()));
        Ok(Scope { account, admin, mine, all, gen: GEN.load(Ordering::Relaxed) })
    }

    /// Hintergrundaufgaben (Papierkorb leeren): alle Freigaben mit Schreibrecht, dazu alles ausserhalb
    pub fn system(c: &Connection) -> Result<Scope> {
        let all_shares = shares(c)?;
        let mut all: Vec<(String, i64)> = all_shares.iter().map(|s| (norm_path(&s.path), s.id)).collect();
        all.sort_by_key(|(p, _)| std::cmp::Reverse(p.len()));
        Ok(Scope { account: 0, admin: true, mine: all_shares.into_iter().map(|s| (s, WRITE)).collect(), all, gen: GEN.load(Ordering::Relaxed) })
    }

    /// Freigabe (speziellste), in der der Pfad liegt
    pub fn share_of(&self, full: &str) -> Option<i64> {
        let f = norm_path(full);
        self.all.iter().find(|(d, _)| f == *d || (f.len() > d.len() && f.starts_with(d.as_str()) && f.as_bytes()[d.len()] == b'/')).map(|x| x.1)
    }

    fn level_of_share(&self, id: i64) -> Option<(&Share, u8)> {
        self.mine.iter().find(|(s, _)| s.id == id).map(|(s, l)| (s, *l))
    }

    /// darf den Pfad sehen (Dateien); library = auch in Fotos/Dokumenten (Freigabe mit show)
    pub fn sees(&self, full: &str, library: bool) -> bool {
        match self.share_of(full) {
            Some(id) => self.level_of_share(id).is_some_and(|(s, l)| l >= READ && (!library || s.show)),
            None => self.admin,
        }
    }

    /// darf im Pfad schreiben (anlegen, aendern, loeschen)
    pub fn writes(&self, full: &str) -> bool {
        match self.share_of(full) {
            Some(id) => self.level_of_share(id).is_some_and(|(_, l)| l >= WRITE),
            None => self.admin,
        }
    }

    /// Fotos/Dokumente, die das Konto in den Ansichten sieht (zwischengespeichert, bis sich Dateien oder Rechte aendern)
    pub fn visible_ids(&self, c: &Connection) -> Result<Arc<HashSet<i64>>> {
        // Kennzeichen des Datenstands: Anzahl und groesste Nummer der Dateien
        let stamp: (i64, i64) = c.query_row("SELECT COUNT(*), COALESCE(MAX(rowid), 0) FROM file", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        type Cache = HashMap<(i64, bool), (u64, (i64, i64), Instant, Arc<HashSet<i64>>)>;
        static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
        let key = (self.account, self.admin);
        if let Some((g, st, t, set)) = CACHE.lock().get_or_insert_with(HashMap::new).get(&key) {
            if *g == self.gen && *st == stamp && t.elapsed() < Duration::from_secs(60) {
                return Ok(set.clone());
            }
        }
        let mut seen: HashSet<i64> = HashSet::new();
        let mut s = c.prepare("SELECT f.asset_id, r.path, f.rel_path FROM file f JOIN root r ON r.id=f.root_id")?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            if seen.contains(&id) {
                continue;
            }
            let full = format!("{}/{}", r.get::<_, String>(1)?.trim_end_matches(['/', '\\']), r.get::<_, String>(2)?);
            if self.sees(&full, true) {
                seen.insert(id);
            }
        }
        let set = Arc::new(seen);
        CACHE.lock().get_or_insert_with(HashMap::new).insert(key, (self.gen, stamp, Instant::now(), set.clone()));
        Ok(set)
    }

    /// Foto/Dokument sichtbar?
    pub fn sees_asset(&self, c: &Connection, id: i64) -> Result<bool> {
        Ok(self.visible_ids(c)?.contains(&id))
    }

    /// Foto/Dokument aenderbar (mindestens eine Datei in einer Freigabe mit Schreibrecht bzw. ausserhalb als Verwalter)
    pub fn writes_asset(&self, c: &Connection, id: i64) -> Result<bool> {
        let mut s = c.prepare("SELECT r.path, f.rel_path FROM file f JOIN root r ON r.id=f.root_id WHERE f.asset_id=?")?;
        let paths = s.query_map([id], |r| Ok(format!("{}/{}", r.get::<_, String>(0)?.trim_end_matches(['/', '\\']), r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(!paths.is_empty() && paths.iter().all(|p| self.writes(p)))
    }
}

/// Sichtbereich eines Kontos: Verwalter ohne jede Freigabe sieht alles wie in 0.3 (None)
pub fn scope_for(c: &Connection, account: i64, admin: bool) -> Result<Option<Arc<Scope>>> {
    let any_share: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM nas_share)", [], |r| r.get(0))?;
    if admin && !any_share {
        return Ok(None);
    }
    Ok(Some(Arc::new(Scope::load(c, account, admin)?)))
}

/// Foto-Kennung (Hash) einer Aenderung, wenn sie eines betrifft (fav, date, doc… = Hash; face = Hash#n;
/// album_asset/doc_due = …|Hash bzw. Hash|…)
pub(crate) fn change_hash(kind: &str, key: &str) -> Option<String> {
    match kind {
        "fav" | "date" | "doc" | "doc_pick" | "doc_rot" | "rot" => Some(key.to_string()),
        "face" => key.rsplit_once('#').map(|x| x.0.to_string()),
        "album_asset" => key.rsplit_once('|').map(|x| x.1.to_string()),
        "doc_due" => key.rsplit_once('|').map(|x| x.0.to_string()),
        _ => None,
    }
}

fn visible_hashes(c: &Connection, s: &Scope) -> Result<HashSet<String>> {
    let ids = s.visible_ids(c)?;
    let mut out = HashSet::new();
    let mut st = c.prepare("SELECT id, hash FROM asset")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        if ids.contains(&r.get::<_, i64>(0)?) {
            out.insert(r.get(1)?);
        }
    }
    Ok(out)
}

/// Aenderungen an das Handy eines Mitglieds: nur zu Fotos, die es sehen darf; keine gemeinsamen Favoriten (die des
/// Mitglieds liegen in nas_fav); Regeln/Auftraege nur des eigenen Handys; Personen nur, die es sieht (people_out)
pub fn changes_out(c: &Connection, s: &Scope, device: &str, list: Vec<crate::changes::Change>) -> Result<Vec<crate::changes::Change>> {
    if s.admin || list.is_empty() {
        return Ok(list);
    }
    let vis = visible_hashes(c, s)?;
    let own = format!("{device}/");
    let list = list
        .into_iter()
        .filter(|ch| match ch.kind.as_str() {
            "fav" => false,
            "sync_rule" | "sync_job" => ch.key.starts_with(&own),
            k => change_hash(k, &ch.key).is_none_or(|h| vis.contains(&h)),
        })
        .collect();
    people_out(c, &vis, list)
}

/// Kennung fuer den heutigen Stand einer Person (people_out), der so nicht im Protokoll steht: keine Aenderung eines Geraets
fn stand_of(me: &str) -> String {
    format!("{me}~")
}

/// A5.6: Name, „Fertig“ und Geburtstag nur von Personen, die auf einem sichtbaren Foto (vis) benannt sind. list: ein
/// Stueck des Protokolls, Gesichter darin nur von sichtbaren Fotos.
/// - Umbenennen geht mit, wenn das Handy die Person da schon unter dem alten Namen kennen kann und sie heute sichtbar ist.
/// - „Fertig“ und Geburtstag kommen am Ende des Stuecks, mit dem heutigen Stand: Standen sie im Protokoll vor dem
///   Gesicht, war die Person damals noch unsichtbar, und das Handy fragt nie wieder danach. Weicht der Stand vom
///   Protokoll ab (Geburtstag nach dem Umbenennen), geht er mit der Kennung stand_of hinaus.
fn people_out(c: &Connection, vis: &HashSet<String>, list: Vec<crate::changes::Change>) -> Result<Vec<crate::changes::Change>> {
    use crate::changes::Change;
    use serde_json::{json, Value};
    if !list.iter().any(|x| x.kind == "face" || x.kind.starts_with("person")) {
        return Ok(list);
    }
    let person_of = |v: &Option<Value>| v.as_ref().and_then(|v| v.get("person")).and_then(Value::as_str).map(String::from);
    let text = |v: &Option<Value>| v.as_ref().and_then(Value::as_str).map(String::from);
    // heute auf einem sichtbaren Foto benannt
    let mut now: HashSet<String> = HashSet::new();
    {
        let mut st = c.prepare("SELECT a.hash, p.name FROM face_label l JOIN person p ON p.id=l.person_id JOIN face f ON f.id=l.face_id JOIN asset a ON a.id=f.asset_id WHERE l.state='confirmed'")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            if vis.contains(r.get_ref(0)?.as_str()?) {
                now.insert(r.get(1)?);
            }
        }
    }
    // Protokoll: Namen sichtbarer Gesichter und Umbenennungen, der Reihe nach
    let mut faces: Vec<(i64, String, String)> = vec![];
    let mut renames: Vec<(i64, String, String)> = vec![];
    {
        let mut st = c.prepare("SELECT seq, kind, key, value FROM change WHERE kind IN ('face', 'person_rename') AND value IS NOT NULL ORDER BY seq")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let (seq, key): (i64, String) = (r.get(0)?, r.get(2)?);
            let face = r.get_ref(1)?.as_str()? == "face";
            if face && !key.rsplit_once('#').is_some_and(|(h, _)| vis.contains(h)) {
                continue;
            }
            let v: Option<Value> = serde_json::from_str(r.get_ref(3)?.as_str()?).ok();
            if face {
                if let Some(p) = person_of(&v) {
                    faces.push((seq, key, p));
                }
            } else if let Some(new) = text(&v) {
                renames.push((seq, key, new));
            }
        }
    }
    // Umbenennungen, bei denen das Handy den alten Namen kennen kann: von einem sichtbaren Gesicht davor. Derselbe Name
    // vorher oder nachher kann jemand anderer sein, den es nicht sieht
    let mut told: HashSet<i64> = HashSet::new();
    {
        // auch das Stueck selbst: Zeilen darin koennen inzwischen ersetzt sein
        let mut steps: Vec<(i64, Option<&str>, String)> = faces.iter().map(|(seq, _, name)| (*seq, None, name.clone())).collect();
        steps.extend(renames.iter().map(|(seq, old, new)| (*seq, Some(old.as_str()), new.clone())));
        steps.extend(list.iter().filter(|x| x.kind == "face").filter_map(|x| Some((x.seq, None, person_of(&x.value)?))));
        steps.extend(list.iter().filter(|x| x.kind == "person_rename").filter_map(|x| Some((x.seq, Some(x.key.as_str()), text(&x.value)?))));
        steps.sort();
        steps.dedup();
        let mut known: HashSet<String> = HashSet::new();
        for (seq, old, name) in steps {
            if let Some(old) = old {
                if !known.remove(old) {
                    continue;
                }
                told.insert(seq);
            }
            known.insert(name);
        }
    }
    /// Wie heisst heute, wer bei Stand seq so hiess? Nur mit fallendem seq fragen
    struct Later<'a> {
        renames: &'a [(i64, String, String)],
        to: HashMap<&'a str, &'a str>,
    }
    impl Later<'_> {
        fn name(&mut self, seq: i64, name: &str) -> String {
            while let Some(((_, old, new), rest)) = self.renames.split_last().filter(|(l, _)| l.0 > seq) {
                let end = self.to.get(new.as_str()).copied().unwrap_or(new);
                self.to.insert(old, end);
                self.renames = rest;
            }
            self.to.get(name).copied().unwrap_or(name).to_string()
        }
    }
    // benannt auf einem sichtbaren Foto, dessen Gesichter hier noch nicht erkannt sind
    let mut later = Later { renames: &renames, to: HashMap::new() };
    let mut has = c.prepare("SELECT EXISTS(SELECT 1 FROM face f JOIN asset a ON a.id=f.asset_id WHERE a.hash=? AND f.idx=?)")?;
    let mut logged: HashSet<String> = HashSet::new();
    // (Name, wie die Person heute heisst): unter diesen Namen kann das Handy sie kennen
    let mut known: HashSet<(String, String)> = HashSet::new();
    for (seq, key, name) in faces.iter().rev() {
        let n = later.name(*seq, name);
        logged.insert(n.clone());
        known.insert((name.clone(), n.clone()));
        if !now.contains(&n) {
            let (hash, idx) = key.rsplit_once('#').unwrap_or((key, ""));
            if !has.query_row(params![hash, idx.parse::<i64>().unwrap_or(-1)], |r| r.get::<_, bool>(0))? {
                now.insert(n);
            }
        }
    }
    let mut later = Later { renames: &renames, to: HashMap::new() };
    for (seq, _, new) in renames.iter().rev().filter(|r| told.contains(&r.0)) {
        let n = later.name(*seq, new);
        known.insert((new.clone(), n));
    }
    // wen das Handy am Ende des Stuecks durch ein Gesicht kennt, mit dem Namen von dann
    let upto = list.last().map(|x| x.seq).unwrap_or(0);
    let mut later = Later { renames: &renames[..renames.partition_point(|r| r.0 <= upto)], to: HashMap::new() };
    let there: HashSet<String> = faces.iter().rev().filter(|f| f.0 <= upto).map(|(seq, _, name)| later.name(*seq, name)).collect();
    let mut later = Later { renames: &renames, to: HashMap::new() };
    let mut back: Vec<(bool, Change)> = Vec::with_capacity(list.len());
    for mut ch in list.into_iter().rev() {
        let mut send = true;
        match ch.kind.as_str() {
            "face" => {
                // „sicher nicht …“: auch da keine Namen von Unsichtbaren
                if let Some(not) = ch.value.as_mut().and_then(|v| v.get_mut("not")).and_then(Value::as_array_mut) {
                    not.retain(|n| {
                        n.as_str().is_some_and(|n| {
                            let today = later.name(ch.seq, n);
                            now.contains(&today) && known.contains(&(n.to_string(), today))
                        })
                    });
                }
            }
            "person_rename" => send = told.contains(&ch.seq) && text(&ch.value).is_some_and(|n| now.contains(&later.name(ch.seq, &n))),
            "person" | "person_birth" => send = false,
            _ => {}
        }
        back.push((send, ch));
    }
    // Personen dieses Stuecks, unter ihrem Namen am Ende des Stuecks
    let mut who: Vec<String> = vec![];
    let mut have: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(back.len());
    for (send, ch) in back.into_iter().rev() {
        let name = match ch.kind.as_str() {
            "face" => person_of(&ch.value),
            "person" | "person_birth" => Some(ch.key.clone()),
            "person_rename" => {
                have.remove(&ch.key);
                text(&ch.value).filter(|_| send)
            }
            _ => None,
        };
        if let Some(n) = name {
            if have.insert(n.clone()) {
                who.push(n);
            }
        }
        if send {
            out.push(ch);
        }
    }
    let stand = stand_of(&crate::changes::device(c)?);
    let mut row = c.prepare("SELECT done, birth, updated FROM person WHERE name=?")?;
    let mut log = c.prepare("SELECT at, device, value FROM change WHERE kind=? AND key=?")?;
    for n in who {
        // spaeter umbenannt: der Name meint heute jemand anderen, die Angaben kommen mit dem Umbenennen
        if !have.remove(&n) || !now.contains(&n) || renames.iter().any(|r| r.0 > upto && r.1 == n) {
            continue;
        }
        // das Gesicht kommt erst in einem spaeteren Stueck: „Fertig“ davor bliebe am Handy ohne Wirkung
        if !there.contains(&n) && logged.contains(&n) {
            continue;
        }
        let p: Option<(bool, Option<String>, i64)> = row.query_row([&n], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
        // Der Name gehoerte frueher jemand anderem: was das Handy dazu gespeichert hat, kann die andere Person meinen
        let moved = renames.iter().any(|r| r.1 == n || r.2 == n);
        // seit wann der heutige Stand gilt (Umbenennen haelt „person“ fest)
        let mut at = p.as_ref().map_or(1, |p| p.2.max(1));
        for kind in ["person", "person_birth"] {
            let l: Option<(i64, String, Option<String>)> = log.query_row([kind, n.as_str()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
            let l = l.map(|(at, device, v)| Change { seq: upto, at, device, kind: kind.into(), key: n.clone(), value: v.and_then(|v| serde_json::from_str(&v).ok()) });
            // so steht es heute; im Protokoll fehlt es z. B. beim Geburtstag nach dem Umbenennen
            let (same, value) = match (&p, kind) {
                (None, _) => (true, None),
                (Some((done, ..)), "person") => {
                    let d = l.as_ref().and_then(|x| x.value.as_ref()).and_then(|v| v.get("done")).and_then(Value::as_bool).unwrap_or(false);
                    (d == *done, done.then(|| json!({ "done": true })))
                }
                (Some((_, birth, _)), _) => {
                    let b = l.as_ref().and_then(|x| x.value.as_ref()).and_then(|v| v.get("birth")).and_then(Value::as_str);
                    (b == birth.as_deref(), birth.as_ref().map(|b| json!({ "birth": b })))
                }
            };
            at = at.max(l.as_ref().map_or(1, |l| l.at + 1));
            match l {
                Some(l) if same && !(moved && kind == "person_birth" && p.is_some()) => out.push(l),
                None if value.is_none() => {}
                _ => out.push(Change { seq: upto, at, device: stand.clone(), kind: kind.into(), key: n.clone(), value }),
            }
        }
    }
    Ok(out)
}

/// Aenderungen vom Handy eines Mitglieds: Favoriten in seine eigenen (nas_fav), Foto-Aenderungen nur an Fotos, die es
/// sieht, Regeln/Auftraege nur fuer das eigene Handy; der Rest geht wie bisher ins gemeinsame Protokoll. Angaben zu
/// Personen prueft danach people::merge_member (A5.5) – die Liste deshalb immer damit uebernehmen, nie mit sync::merge
pub fn changes_in(c: &Connection, s: &Scope, device: &str, mut list: Vec<crate::changes::Change>) -> Result<Vec<crate::changes::Change>> {
    // Handys schicken auch Empfangenes zurueck. Der Stand aus people_out ist keine Aenderung und kann inzwischen
    // jemand anderen meinen
    let stand = stand_of(&crate::changes::device(c)?);
    list.retain(|ch| ch.device != stand);
    if s.admin {
        return Ok(list);
    }
    let vis = visible_hashes(c, s)?;
    let own = format!("{device}/");
    let mut keep = vec![];
    for ch in list {
        match ch.kind.as_str() {
            "fav" => {
                if vis.contains(&ch.key) {
                    let ids: Vec<i64> = c.prepare("SELECT id FROM asset WHERE hash=?")?.query_map([&ch.key], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
                    fav_set(c, s.account, &ids, ch.value.as_ref().is_some_and(|v| !v.is_null()))?;
                }
            }
            "sync_rule" | "sync_job" => {
                if ch.key.starts_with(&own) {
                    keep.push(ch);
                }
            }
            k => {
                if change_hash(k, &ch.key).is_none_or(|h| vis.contains(&h)) {
                    keep.push(ch);
                }
            }
        }
    }
    Ok(keep)
}

/// Konten kennt nur der Server (uf-server auth.rs): er meldet hier, wie er die Rolle eines Kontos nachschlaegt.
/// Antwort: Some(admin) fuer ein aktives Konto, None = geloescht oder gesperrt.
type AccountFn = dyn Fn(i64) -> Option<bool> + Send + Sync;
static ACCOUNTS: std::sync::OnceLock<Box<AccountFn>> = std::sync::OnceLock::new();

pub fn set_accounts(f: Box<AccountFn>) {
    let _ = ACCOUNTS.set(f);
}

/// 1.2.6: Namen eines Kontos (Anmeldename, Explorer-Name) – für „Freigabe heißt wie das Konto“ beim Zielvorschlag
type NamesFn = dyn Fn(i64) -> Vec<String> + Send + Sync;
static NAMES: std::sync::OnceLock<Box<NamesFn>> = std::sync::OnceLock::new();

pub fn set_account_names(f: Box<NamesFn>) {
    let _ = NAMES.set(f);
}

pub fn account_names(account: i64) -> Vec<String> {
    NAMES.get().map(|f| f(account)).unwrap_or_default()
}

/// Sichtbereich fuer Anfragen eines Handys: das Handy gehoert einem Konto (0.4, Server) -> dessen Rechte; ohne Besitzer
/// bzw. am PC (keine Konten) -> None wie bisher. Gesperrtes oder geloeschtes Konto: Fehler (das Handy darf nichts).
pub fn phone_scope(c: &Connection, device: &str) -> Result<Option<Arc<Scope>>> {
    let (Some(acc), Some(f)) = (phone_owner(c, device)?, ACCOUNTS.get()) else { return Ok(None) };
    match f(acc) {
        Some(admin) => scope_for(c, acc, admin),
        None => bail!("Das Konto dieses Handys ist gesperrt oder geloescht"),
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Arc<Scope>>> = const { RefCell::new(None) };
}

/// Sichtbereich fuer diesen Thread setzen; endet mit dem Guard
pub struct Guard(Option<Arc<Scope>>);
impl Drop for Guard {
    fn drop(&mut self) {
        let prev = self.0.take();
        CURRENT.with(|c| *c.borrow_mut() = prev);
    }
}

pub fn enter(scope: Option<Arc<Scope>>) -> Guard {
    let prev = CURRENT.with(|c| std::mem::replace(&mut *c.borrow_mut(), scope));
    Guard(prev)
}

pub fn current() -> Option<Arc<Scope>> {
    CURRENT.with(|c| c.borrow().clone())
}

/// Ids auf den Sichtbereich beschraenken (ohne Scope: unveraendert)
pub fn retain_visible(c: &Connection, ids: &mut Vec<i64>) -> Result<()> {
    if let Some(s) = current() {
        let vis = s.visible_ids(c)?;
        ids.retain(|i| vis.contains(i));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    /// Zwei Konten, eigene Freigaben, eine gemeinsame, eine reine Dateiablage, Bibliotheksordner ausserhalb:
    /// jeder sieht genau das Seine (E1/E7), Schreibrecht getrennt, Konto loeschen
    #[test]
    fn scope_rights() {
        let dir = std::env::temp_dir().join(format!("uf-nas-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let d = db::Db::open(&dir.join("t.db")).unwrap();
        let c = d.conn().unwrap();
        let base = dir.join("nas");
        let p = |s: &str| base.join(s).to_string_lossy().to_string();
        c.execute("INSERT INTO root(id, path, added) VALUES(1, ?, 1), (2, ?, 1)", params![base.to_string_lossy(), dir.join("alt").to_string_lossy()]).unwrap();
        for (id, root, rel) in [(1, 1, "Anna/a.jpg"), (2, 1, "Ben/b.jpg"), (3, 1, "Familie/f.jpg"), (4, 1, "Ablage/x.pdf"), (5, 2, "alt.jpg"), (6, 1, "Familie/Anna-privat/p.jpg")] {
            c.execute("INSERT INTO asset(id, hash, size, kind, taken_at, day, created, updated) VALUES(?1, ?1, 1, 'photo', 0, 1, 0, 0)", [id]).unwrap();
            c.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(?, ?, ?, '', 1, 0)", params![id, root, rel]).unwrap();
        }
        let (anna, ben, admin) = (2, 3, 1);
        let sa = save_share(&c, None, "Anna", &p("Anna"), true, true, true, Some(anna)).unwrap();
        let sb = save_share(&c, None, "Ben", &p("Ben"), true, true, true, Some(ben)).unwrap();
        let sf = save_share(&c, None, "Familie", &p("Familie"), true, true, true, None).unwrap();
        let sx = save_share(&c, None, "Ablage", &p("Ablage"), false, true, true, None).unwrap();
        let sp = save_share(&c, None, "Anna privat", &p("Familie/Anna-privat"), true, true, true, None).unwrap();
        // 1.2: Vorgängerversionen anfangs aus, eigene Einstellung, Speichern der Freigabe ändert sie nicht
        assert!(!share(&c, sf).unwrap().unwrap().snapshots);
        set_snapshots(&c, sf, true).unwrap();
        save_share(&c, Some(sf), "Familie", &p("Familie"), true, true, true, None).unwrap();
        assert!(share(&c, sf).unwrap().unwrap().snapshots);
        set_snapshots(&c, sf, false).unwrap();
        assert!(save_share(&c, None, "Doppelt", &p("Anna"), true, true, true, None).is_err(), "gleicher Ordner");
        assert!(save_share(&c, None, "anna", &p("x"), true, true, true, None).is_err(), "gleicher Name");
        assert!(save_share(&c, None, "../x", &p("y"), true, true, true, None).is_err());
        assert!(save_share(&c, None, "global", &p("y"), true, true, true, None).is_err());
        assert!(save_share(&c, None, "Rel", "relativ/pfad", true, true, true, None).is_err());
        set_right(&c, sa, anna, WRITE).unwrap();
        set_right(&c, sp, anna, WRITE).unwrap();
        set_right(&c, sb, ben, WRITE).unwrap();
        set_right(&c, sf, anna, WRITE).unwrap();
        set_right(&c, sf, ben, READ).unwrap();
        set_right(&c, sx, ben, WRITE).unwrap();
        set_right(&c, sf, admin, WRITE).unwrap();
        let ids = |acc: i64, adm: bool| {
            let s = Scope::load(&c, acc, adm).unwrap();
            let mut v: Vec<i64> = s.visible_ids(&c).unwrap().iter().copied().collect();
            v.sort();
            v
        };
        assert_eq!(ids(anna, false), vec![1, 3, 6], "Anna: eigene, Familie, privat in Familie");
        assert_eq!(ids(ben, false), vec![2, 3], "Ben: nicht Annas privaten Unterordner, Ablage nicht in Fotos");
        assert_eq!(ids(admin, true), vec![3, 5], "Verwalter: Familie + Bibliothek ausserhalb, nicht Anna/Ben (E1)");
        let bs = Scope::load(&c, ben, false).unwrap();
        assert!(bs.sees(&p("Ablage/x.pdf"), false) && !bs.sees(&p("Ablage/x.pdf"), true), "Ablage nur als Datei");
        assert!(!bs.writes(&p("Familie/f.jpg")) && bs.writes(&p("Ben/neu.jpg")));
        assert!(!bs.sees(&p("Anna/a.jpg"), false) && !bs.writes(&p("Anna/a.jpg")));
        assert!(!bs.sees(&dir.join("alt/alt.jpg").to_string_lossy(), false), "ausserhalb: nur Verwalter");
        assert!(!bs.writes_asset(&c, 3).unwrap() && bs.writes_asset(&c, 2).unwrap());
        // Scope je Thread: retain_visible
        {
            let _g = enter(Some(Arc::new(bs.clone())));
            let mut v = vec![1, 2, 3, 4, 5, 6];
            retain_visible(&c, &mut v).unwrap();
            assert_eq!(v, vec![2, 3]);
            std::thread::spawn(|| assert!(current().is_none(), "anderer Thread ohne Scope")).join().unwrap();
        }
        assert!(current().is_none(), "Guard beendet den Scope");
        // Recht entziehen: sofort wirksam (Zwischenspeicher ungueltig)
        set_right(&c, sf, ben, 0).unwrap();
        assert_eq!(ids(ben, false), vec![2]);
        // persoenliche Favoriten, eigene Freigabe, Handy
        fav_set(&c, ben, &[2, 99], true).unwrap();
        assert_eq!(fav_list(&c, ben).unwrap(), vec![2]);
        assert!(fav_list(&c, anna).unwrap().is_empty());
        assert_eq!(personal_share(&c, anna).unwrap().unwrap().id, sa);
        set_phone_owner(&c, "ph-ben", ben).unwrap();
        assert_eq!(phone_owner(&c, "ph-ben").unwrap(), Some(ben));
        // Handy eines Mitglieds (0.4 Abschnitt 5): Ziel = eigene Freigabe; Aenderungen nur zu sichtbaren Fotos,
        // Favoriten in nas_fav, Regeln nur des eigenen Handys
        set_phone_owner(&c, "ph-anna", anna).unwrap();
        crate::syncwire::add_peer(&c, "ph-anna", "Annas Handy", "phone", &[1u8; 32], None, "mine").unwrap();
        assert_eq!(crate::syncwire::phone_base(&c, "ph-anna").unwrap().unwrap(), base.join("Anna").join("Annas Handy"));
        let ch = |kind: &str, key: &str, v: Option<Value>| crate::changes::Change { seq: 0, at: 1, device: "ph-anna".into(), kind: kind.into(), key: key.into(), value: v };
        let s_anna = Scope::load(&c, anna, false).unwrap();
        let incoming = vec![
            ch("fav", "1", Some(json!(true))),        // eigenes Foto: in Annas Favoriten
            ch("fav", "2", Some(json!(true))),        // Bens Foto: verworfen
            ch("date", "2", Some(json!(5))),          // Bens Foto: verworfen
            ch("date", "1", Some(json!(5))),          // eigenes: bleibt
            ch("sync_rule", "ph-anna/r1", Some(json!({}))),
            ch("sync_rule", "ph-ben/r1", Some(json!({}))),
            ch("person", "Oma", Some(json!({}))),     // prueft people::merge_member
        ];
        let kept: Vec<String> = changes_in(&c, &s_anna, "ph-anna", incoming).unwrap().into_iter().map(|x| format!("{}:{}", x.kind, x.key)).collect();
        assert_eq!(kept, vec!["date:1", "sync_rule:ph-anna/r1", "person:Oma"]);
        assert_eq!(fav_list(&c, anna).unwrap(), vec![1], "Favorit des Handys bei Anna, nicht gemeinsam");
        let fav_shared: i64 = c.query_row("SELECT COUNT(*) FROM fav", [], |r| r.get(0)).unwrap();
        assert_eq!(fav_shared, 0);
        let out = vec![ch("fav", "3", Some(json!(true))), ch("face", "2#0", Some(json!("Ben"))), ch("face", "3#0", Some(json!("Oma"))), ch("sync_job", "ph-ben/j", None), ch("album", "m:1", None)];
        let sent: Vec<String> = changes_out(&c, &s_anna, "ph-anna", out).unwrap().into_iter().map(|x| format!("{}:{}", x.kind, x.key)).collect();
        assert_eq!(sent, vec!["face:3#0", "album:m:1"], "keine gemeinsamen Favoriten, nichts zu Bens Fotos, keine fremden Regeln");
        // Ben geloescht: Rechte weg, Handy an den Verwalter, Freigabe bleibt (ohne Besitzer), Dateien bleiben
        account_removed(&c, ben, admin).unwrap();
        assert_eq!(phone_owner(&c, "ph-ben").unwrap(), Some(admin));
        assert!(share(&c, sb).unwrap().unwrap().personal.is_none());
        assert!(ids(ben, false).is_empty());
        assert!(fav_list(&c, ben).unwrap().is_empty());
        delete_share(&c, sx).unwrap();
        assert!(share(&c, sx).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A5.6: Das Handy eines Mitglieds bekommt Angaben nur zu Personen auf sichtbaren Fotos – die aber vollstaendig,
    /// egal in welcher Reihenfolge und in welchen Stuecken
    #[test]
    fn phone_gets_only_visible_people() {
        let dir = std::env::temp_dir().join(format!("uf-nas-ppl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::db::Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        // Fotos h0–h4 sichtbar, x0–x4 nicht; h9 sichtbar, Gesichter noch nicht erkannt
        for h in (0..5).flat_map(|k| [format!("h{k}"), format!("x{k}")]) {
            c.execute("INSERT INTO asset(hash, size, kind, taken_at, day, created, updated) VALUES(?, 1, 'photo', 0, 1, 0, 0)", [&h]).unwrap();
            c.execute("INSERT INTO face(asset_id, idx, x, y, w, h, score, q, emb, model_ver) VALUES(?, 0, 0, 0, 1, 1, 1, 1, x'', 1)", [c.last_insert_rowid()]).unwrap();
        }
        let vis: HashSet<String> = [0, 1, 2, 3, 4, 9].iter().map(|k| format!("h{k}")).collect();
        let fid = |h: &str| c.query_row("SELECT f.id FROM face f JOIN asset a ON a.id=f.asset_id WHERE a.hash=?", [h], |r| r.get::<_, i64>(0)).unwrap();
        let name = |h: &str, n: &str| {
            crate::people::write_label(&c, fid(h), Some(&crate::cluster::Label::Person(n.into()))).unwrap();
            crate::changes::face(&c, fid(h)).unwrap();
        };
        let birth = |n: &str, b: &str| {
            c.execute("INSERT OR IGNORE INTO person(name, updated) VALUES(?, 0)", [n]).unwrap();
            c.execute("UPDATE person SET birth=?2 WHERE name=?1", [n, b]).unwrap();
            crate::changes::person_birth(&c, n).unwrap();
        };
        let done = |n: &str| {
            c.execute("UPDATE person SET done=1 WHERE name=?", [n]).unwrap();
            crate::changes::person(&c, n).unwrap();
        };
        let rename = |a: &str, b: &str| {
            assert_eq!(c.execute("UPDATE person SET name=?2 WHERE name=?1", [a, b]).unwrap(), 1);
            crate::changes::person_rename(&c, a, b).unwrap();
        };
        // Handy: Stuecke zu n Aenderungen, Angaben je Person danach
        let count = std::cell::Cell::new(0);
        let phone = |n: usize| {
            count.set(count.get() + 1);
            let p = crate::db::Db::open(&dir.join(format!("p{}.db", count.get()))).unwrap();
            let mut pc = p.conn().unwrap();
            for h in vis.iter().filter(|h| *h != "h9") {
                pc.execute("INSERT INTO asset(hash, size, kind, taken_at, day, created, updated) VALUES(?, 1, 'photo', 0, 1, 0, 0)", [h]).unwrap();
            }
            let mut sent = String::new();
            for part in crate::changes::since(&c, 0).unwrap().chunks(n) {
                let out = people_out(&c, &vis, part.iter().filter(|x| x.kind != "face" || x.key.starts_with('h')).cloned().collect()).unwrap();
                sent += &serde_json::to_string(&out).unwrap();
                crate::sync::merge(&mut pc, &out).unwrap();
            }
            let mut st = pc.prepare("SELECT p.name, p.done, p.birth FROM person p WHERE EXISTS(SELECT 1 FROM face_label l WHERE l.person_id=p.id) ORDER BY p.name").unwrap();
            let v: Vec<(String, bool, Option<String>)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(|x| x.unwrap()).collect();
            (sent, v)
        };
        let all = |want: &[(&str, bool, Option<&str>)], hidden: &[&str]| {
            for n in [1, 2, 3, 1000] {
                let (sent, got) = phone(n);
                let want: Vec<_> = want.iter().map(|(a, d, b)| (a.to_string(), *d, b.map(String::from))).collect();
                assert_eq!(got, want, "Stuecke zu {n}");
                for h in hidden {
                    assert!(!sent.contains(h), "{h} in {sent}");
                }
            }
        };
        // Angaben vor dem sichtbaren Gesicht; Unsichtbare gar nicht
        birth("Opa", "1950-05-05");
        name("x0", "Opa");
        done("Opa");
        name("x1", "Geheim");
        birth("Geheim", "1960-06-06");
        done("Geheim");
        name("h0", "Opa");
        all(&[("Opa", true, Some("1950-05-05"))], &["Geheim", "1960"]);
        // „sicher nicht …“ bei einem sichtbaren Gesicht
        crate::people::write_label(&c, fid("h1"), Some(&crate::cluster::Label::Not(vec!["Geheim".into(), "Opa".into()]))).unwrap();
        crate::changes::face(&c, fid("h1")).unwrap();
        all(&[("Opa", true, Some("1950-05-05"))], &["Geheim"]);
        assert!(phone(1000).0.contains("\"not\":[\"Opa\"]"));
        // umbenennen; unter dem alten Namen gibt es danach jemand Unsichtbaren
        rename("Opa", "Karl");
        rename("Geheim", "Versteckt");
        birth("Opa", "1970-07-07");
        name("x2", "Opa");
        done("Opa");
        all(&[("Karl", true, Some("1950-05-05"))], &["Geheim", "Versteckt", "1960", "1970"]);
        // ... und wieder umbenannt: die erste Umbenennung steht dann nicht mehr im Protokoll
        rename("Opa", "Tresor");
        for n in [1, 1000] {
            let (sent, _) = phone(n);
            assert!(!["Tresor", "1970", "Versteckt"].iter().any(|h| sent.contains(h)), "{sent}");
        }
        // Kette und Name an jemand Sichtbaren weitergegeben
        name("h2", "A");
        birth("A", "1980-08-08");
        rename("A", "B");
        rename("B", "C");
        name("h3", "A");
        done("A");
        let (_, got) = phone(1000);
        assert!(got.contains(&("A".into(), true, None)) && got.contains(&("C".into(), false, Some("1980-08-08".into()))), "{got:?}");
        assert_eq!(got, phone(1).1);
        // sichtbares Foto, dessen Gesichter hier noch nicht erkannt sind
        crate::changes::record(&c, "face", "h9#0", Some(json!({ "state": "confirmed", "person": "Neu" }))).unwrap();
        crate::changes::record(&c, "person_birth", "Neu", Some(json!({ "birth": "1999-09-09" }))).unwrap();
        assert!(phone(1).0.contains("1999-09-09"));
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A5.6: Geht der alte Name einer Unsichtbaren an jemand Sichtbaren und wird sie danach mit jemand Sichtbarem
    /// zusammengefuehrt, erfaehrt das Handy ihren Namen von davor nicht
    #[test]
    fn phone_never_gets_former_name_of_hidden() {
        let dir = std::env::temp_dir().join(format!("uf-nas-former-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::db::Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        for h in ["h0", "h1", "x0"] {
            c.execute("INSERT INTO asset(hash, size, kind, taken_at, day, created, updated) VALUES(?, 1, 'photo', 0, 1, 0, 0)", [h]).unwrap();
            let mut e = vec![0u8; 512];
            e[c.last_insert_rowid() as usize * 4 + 3] = 0x3f;
            c.execute("INSERT INTO face(asset_id, idx, x, y, w, h, score, q, emb, model_ver) VALUES(?, 0, 0, 0, 1, 1, 1, 1, ?, 1)", params![c.last_insert_rowid(), e]).unwrap();
        }
        let vis: HashSet<String> = ["h0", "h1"].map(String::from).into();
        let mut p = crate::people::People::default();
        let mut name = |p: &mut crate::people::People, h: &str, n: &str| {
            let f = c.query_row("SELECT f.id FROM face f JOIN asset a ON a.id=f.asset_id WHERE a.hash=?", [h], |r| r.get::<_, i64>(0)).unwrap();
            p.set(&db, &[(f, Some(crate::cluster::Label::Person(n.into())))], true).unwrap();
        };
        name(&mut p, "h1", "Dora");
        name(&mut p, "x0", "Maria");
        p.rename(&db, "Maria", "Eva").unwrap();
        name(&mut p, "h0", "Maria");
        p.rename(&db, "Eva", "Dora").unwrap();
        for n in [1, 2, 1000] {
            let mut sent = String::new();
            for part in crate::changes::since(&c, 0).unwrap().chunks(n) {
                let out = people_out(&c, &vis, part.iter().filter(|x| x.kind != "face" || x.key.starts_with('h')).cloned().collect()).unwrap();
                sent += &serde_json::to_string(&out).unwrap();
            }
            assert!(sent.contains("Maria") && sent.contains("Dora") && !sent.contains("Eva"), "Stuecke zu {n}: {sent}");
        }
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A5.6: Ein Handy, das schon abgeglichen hat, bekommt nach dem Umbenennen den Geburtstag der neuen Person mit dem
    /// alten Namen; Zurueckgeschicktes aendert am Server nichts, eine spaetere eigene Aenderung am Handy gilt
    #[test]
    fn phone_gets_birth_of_reused_name() {
        let dir = std::env::temp_dir().join(format!("uf-nas-reuse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::db::Db::open(&dir.join("t.db")).unwrap();
        let phone = crate::db::Db::open(&dir.join("p.db")).unwrap();
        let (c, mut pc) = (db.conn().unwrap(), phone.conn().unwrap());
        let vis: HashSet<String> = (0..4).map(|k| format!("h{k}")).collect();
        for h in &vis {
            for d in [&c, &pc] {
                d.execute("INSERT INTO asset(hash, size, kind, taken_at, day, created, updated) VALUES(?, 1, 'photo', 0, 1, 0, 0)", [h]).unwrap();
            }
            c.execute("INSERT INTO face(asset_id, idx, x, y, w, h, score, q, emb, model_ver) VALUES(?, 0, 0, 0, 1, 1, 1, 1, x'', 1)", [c.last_insert_rowid()]).unwrap();
        }
        let name = |h: &str, n: &str| {
            let f = c.query_row("SELECT f.id FROM face f JOIN asset a ON a.id=f.asset_id WHERE a.hash=?", [h], |r| r.get::<_, i64>(0)).unwrap();
            crate::people::write_label(&c, f, Some(&crate::cluster::Label::Person(n.into()))).unwrap();
            crate::changes::face(&c, f).unwrap();
        };
        let birth = |d: &Connection, n: &str, b: Option<&str>| {
            assert_eq!(d.execute("UPDATE person SET birth=?2 WHERE name=?1", params![n, b]).unwrap(), 1);
            crate::changes::person_birth(d, n).unwrap();
        };
        let rename = |a: &str, b: &str| {
            assert_eq!(c.execute("UPDATE person SET name=?2 WHERE name=?1", [a, b]).unwrap(), 1);
            crate::changes::person_rename(&c, a, b).unwrap();
        };
        let of = |d: &Connection, n: &str| d.query_row("SELECT birth FROM person WHERE name=?", [n], |r| r.get::<_, Option<String>>(0)).unwrap();
        let last = std::cell::Cell::new(0);
        let pull = |pc: &mut Connection| {
            let list = crate::changes::since(&c, last.get()).unwrap();
            last.set(list.last().map_or(last.get(), |x| x.seq));
            crate::sync::merge(pc, &people_out(&c, &vis, list).unwrap()).unwrap();
        };
        name("h0", "Oma");
        birth(&c, "Oma", Some("1930-01-01"));
        name("h1", "Hans");
        birth(&c, "Hans", Some("1940-01-01"));
        birth(&c, "Hans", None);
        pull(&mut pc);
        assert_eq!(of(&pc, "Oma").as_deref(), Some("1930-01-01"));
        // Name weitergegeben: an jemand mit Geburtstag, einmal nach entferntem Geburtstag
        rename("Oma", "Uroma");
        name("h2", "Maria");
        birth(&c, "Maria", Some("1955-02-02"));
        rename("Maria", "Oma");
        rename("Hans", "Hansi");
        name("h3", "Johann");
        birth(&c, "Johann", Some("1966-03-03"));
        rename("Johann", "Hans");
        pull(&mut pc);
        for (n, b) in [("Uroma", Some("1930-01-01")), ("Oma", Some("1955-02-02")), ("Hansi", None), ("Hans", Some("1966-03-03"))] {
            assert_eq!(of(&pc, n).as_deref(), b, "{n}");
        }
        // auch nach dem erneuten Anwenden (Einlesen neuer Fotos)
        crate::sync::reapply(&mut pc).unwrap();
        assert_eq!(of(&pc, "Oma").as_deref(), Some("1955-02-02"));
        // noch einmal weitergegeben, diesmal an jemand ohne Geburtstag; das Handy schickt vorher alles zurueck
        rename("Oma", "Tante");
        c.execute("UPDATE person SET birth=NULL WHERE name='Hansi'", []).unwrap();
        rename("Hansi", "Oma");
        let s = Scope::load(&c, 1, true).unwrap();
        let back = changes_in(&c, &s, "ph", crate::changes::since(&pc, 0).unwrap()).unwrap();
        let mut c2 = db.conn().unwrap();
        crate::sync::merge(&mut c2, &back).unwrap();
        assert_eq!(of(&c, "Oma"), None, "Zurueckgeschicktes aendert nichts");
        pull(&mut pc);
        crate::sync::reapply(&mut pc).unwrap();
        assert_eq!((of(&pc, "Oma"), of(&pc, "Tante").as_deref()), (None, Some("1955-02-02")));
        // eigene spaetere Aenderung am Handy gilt, am Server und nach dem naechsten Abgleich
        std::thread::sleep(std::time::Duration::from_millis(5));
        birth(&pc, "Tante", Some("1956-04-04"));
        let back = changes_in(&c, &s, "ph", crate::changes::since(&pc, 0).unwrap()).unwrap();
        crate::sync::merge(&mut c2, &back).unwrap();
        pull(&mut pc);
        assert_eq!((of(&c, "Tante"), of(&pc, "Tante")), (Some("1956-04-04".into()), Some("1956-04-04".into())));
        drop((c, c2, pc));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 1.2.6 E: Freigabe nachträglich als eigene markieren – bestätigtes Ziel bleibt, neue Handys nehmen die Freigabe;
    /// höchstens eine eigene Freigabe je Konto; Umzug des Sicherungsordners nimmt festgehaltene Ziele mit
    #[test]
    fn personal_later_keeps_confirmed_target() {
        let dir = std::env::temp_dir().join(format!("uf-nas-pin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::db::Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        let p = |x: &str| dir.join(x);
        let s = |x: &str| p(x).to_string_lossy().to_string();
        db::setting_set(&c, "syncTarget", &json!(s("HandySync"))).unwrap();
        let sm = save_share(&c, None, "Michael", &s("Michael"), true, true, true, None).unwrap();
        let so = save_share(&c, None, "Andere", &s("Andere"), true, true, true, None).unwrap();
        set_phone_owner(&c, "ph-alt", 1).unwrap();
        set_phone_owner(&c, "ph-neu", 1).unwrap();
        db::setting_set(&c, "setupPending:ph-neu", &json!(true)).unwrap();
        let base = |d: &str| crate::syncwire::base_of(&c, d).unwrap().unwrap();
        assert_eq!(base("ph-alt"), p("HandySync"));
        // markieren (wie der Server: erst festhalten, dann speichern)
        assert_eq!(pin_phone_bases(&c, 1, Some(&p("Michael"))).unwrap(), 1, "nur das bestätigte Handy");
        save_share(&c, Some(sm), "Michael", &s("Michael"), true, true, true, Some(1)).unwrap();
        assert_eq!(base("ph-alt"), p("HandySync"), "bestätigtes Ziel wechselt nicht still");
        assert_eq!(base("ph-neu"), p("Michael"), "neues Handy: eigene Freigabe");
        let e = save_share(&c, Some(so), "Andere", &s("Andere"), true, true, true, Some(1)).unwrap_err().to_string();
        assert!(e.contains("schon eine eigene Freigabe"), "{e}");
        // Sicherungsordner zieht um: festgehaltenes Ziel zieht mit
        crate::synctarget::move_to(&c, None, &p("HandySync2"), true).unwrap();
        assert_eq!(base("ph-alt"), p("HandySync2"));
        // nochmal festhalten ändert nichts (schon festgehalten)
        assert_eq!(pin_phone_bases(&c, 1, None).unwrap(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
