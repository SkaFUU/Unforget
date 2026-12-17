// 1.2.7 Protokoll: wer hat in einer Freigabe gelöscht, umbenannt oder verschoben (Server).
// Quellen: Explorer/Finder über Samba (full_audit, liest der Server aus dem Journal), die Weboberfläche und das
// Handy (Dateien-Befehle). Nur Pfade in Freigaben – am PC gibt es keine, dort wird nichts aufgezeichnet.
// Hilfsdateien (Office-Sperrdateien, Thumbs.db, Teilstücke, Papierkorb …) bleiben draußen. Gleiche Aktionen im
// selben Ordner innerhalb von 5 s fasst ein Eintrag zusammen (n). IP und Rechnername sieht nur der Verwalter
// (in der Abfrage selbst entfernt), Mitglieder nur Freigaben, an denen sie ein Recht haben.
use crate::fileman::{self, plain, Outcome};
use crate::library::norm_path;
use crate::nas;
use anyhow::{bail, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Vorgabe: Einträge 90 Tage behalten (Einstellung auditDays)
pub const KEEP_DAYS: i64 = 90;
/// höchstens so viele Einträge (älteste fallen weg)
pub const MAX_ROWS: i64 = 500_000;
/// gleiche Aktionen im selben Ordner innerhalb dieser Zeit = ein Eintrag
pub const MERGE_MS: i64 = 5_000;

/// Wer handelt (je Anfrage gesetzt): ui = Weboberfläche, app = Handy, smb = Explorer über Samba
#[derive(Clone, Debug, Default)]
pub struct Actor {
    pub source: &'static str,
    pub account: Option<i64>,
    pub smb_user: String,
    pub ip: String,
    /// Rechnername (ui, smb) bzw. Gerätename (app)
    pub host: String,
}

thread_local! {
    static ACTOR: RefCell<Option<Actor>> = const { RefCell::new(None) };
}

/// Handelnden für diesen Thread setzen; endet mit dem Guard
pub struct ActorGuard(Option<Actor>);
impl Drop for ActorGuard {
    fn drop(&mut self) {
        let prev = self.0.take();
        ACTOR.with(|a| *a.borrow_mut() = prev);
    }
}

pub fn act(a: Option<Actor>) -> ActorGuard {
    ActorGuard(ACTOR.with(|x| std::mem::replace(&mut *x.borrow_mut(), a)))
}

pub fn actor() -> Option<Actor> {
    ACTOR.with(|a| a.borrow().clone())
}

/// Rechnername zu einer IP (Server: NetBIOS, zwischengespeichert); erst beim Aufzeichnen gefragt
type ResolveFn = dyn Fn(&str) -> String + Send + Sync;
static RESOLVE: std::sync::OnceLock<Box<ResolveFn>> = std::sync::OnceLock::new();

pub fn set_resolver(f: Box<ResolveFn>) {
    let _ = RESOLVE.set(f);
}

fn host_of(a: &Actor) -> String {
    // Samba liefert %m – mit SMB2 oft nur die IP: dann wie bei der Weboberfläche nachschlagen
    let is_ip = a.host.parse::<std::net::IpAddr>().is_ok();
    if a.source != "app" && (a.host.is_empty() || is_ip) && !a.ip.is_empty() {
        if let Some(n) = RESOLVE.get().map(|f| f(&a.ip)).filter(|n| !n.is_empty()) {
            return n;
        }
    }
    if is_ip { String::new() } else { a.host.clone() }
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Hilfsdateien, die niemand als „gelöscht“ sehen will
pub fn ignored(name: &str) -> bool {
    let l = name.to_lowercase();
    l.starts_with("~$")
        || l.ends_with(".tmp")
        || (l.starts_with(".~lock.") && l.ends_with('#'))
        || matches!(l.as_str(), "thumbs.db" | "desktop.ini" | ".ds_store")
        || l.starts_with("._")
        || l.ends_with(".uf-part")
        || l.starts_with(".unforget-")
        || l.starts_with(".uf-")
}

/// Pfad ignorieren: Hilfsdatei oder innerhalb eines Unforget-Ordners (Papierkorb …)
fn ignored_path(p: &str) -> bool {
    let mut segs = p.split(['/', '\\']).filter(|s| !s.is_empty()).peekable();
    while let Some(s) = segs.next() {
        if s.starts_with(".unforget-") || (segs.peek().is_none() && ignored(s)) {
            return true;
        }
    }
    false
}

fn parent_of(p: &str) -> String {
    let n = norm_path(p);
    match n.rfind('/') {
        Some(0) => "/".into(),
        Some(i) => n[..i].to_string(),
        None => String::new(),
    }
}

/// Aufzeichnen, wenn ein Handelnder gesetzt ist und der Pfad in einer Freigabe liegt (fileman)
pub fn note(c: &Connection, op: &str, path: &Path, path2: Option<&Path>) {
    let Some(a) = actor() else { return };
    let p2 = path2.map(plain);
    if let Err(e) = record_path(c, &a, op, &plain(path), p2.as_deref(), now_ms()) {
        crate::uflog!("protokoll", "nicht aufgezeichnet: {e}");
    }
}

/// Ein Ereignis (Filter, Freigabe suchen, zusammenfassen). Ok(false) = nicht aufgezeichnet (Hilfsdatei, keine Freigabe)
pub fn record_path(c: &Connection, a: &Actor, op: &str, path: &str, path2: Option<&str>, at: i64) -> Result<bool> {
    if ignored_path(path) || path2.is_some_and(ignored_path) {
        return Ok(false);
    }
    let Some(sh) = nas::share_containing(c, path)? else { return Ok(false) };
    let dir = parent_of(path);
    let dir2 = path2.map(parent_of).unwrap_or_default();
    let hit: Option<i64> = c
        .query_row(
            "SELECT id FROM audit WHERE source=?1 AND account IS ?2 AND smb_user=?3 AND ip=?4 AND op=?5 AND share_id=?6
               AND dir=?7 AND dir2=?8 AND last>=?9 AND last<=?10 ORDER BY id DESC LIMIT 1",
            params![a.source, a.account, a.smb_user, a.ip, op, sh.id, dir, dir2, at - MERGE_MS, at + MERGE_MS],
            |r| r.get(0),
        )
        .optional()?;
    match hit {
        Some(id) => {
            c.execute("UPDATE audit SET n=n+1, last=max(last, ?2) WHERE id=?1", params![id, at])?;
        }
        None => {
            c.execute(
                "INSERT INTO audit(at, last, source, account, smb_user, ip, host, op, share_id, dir, dir2, path, path2, n)
                 VALUES(?1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 1)",
                params![at, a.source, a.account, a.smb_user, a.ip, host_of(a), op, sh.id, dir, dir2, path, path2],
            )?;
        }
    }
    Ok(true)
}

// ---------- Samba (full_audit) ----------
/// Eine Zeile aus dem Journal: user|ip|rechner|freigabe|op|ok|/pfad[|/pfad2]
#[derive(Debug, PartialEq)]
pub struct SmbLine {
    pub user: String,
    pub ip: String,
    pub host: String,
    /// del | ren | move
    pub op: &'static str,
    pub path: String,
    pub path2: Option<String>,
}

/// Zeile zerlegen; share_paths hilft, zwei Pfade mit „|“ im Namen zu trennen
pub fn parse_smb(msg: &str, share_paths: &[String]) -> Option<SmbLine> {
    let f: Vec<&str> = msg.splitn(7, '|').collect();
    if f.len() < 7 || f[5] != "ok" {
        return None;
    }
    let rest = f[6];
    let (op, path, path2) = match f[4] {
        "unlinkat" => ("del", rest.to_string(), None),
        "renameat" => {
            let cut = share_paths
                .iter()
                .filter(|s| !s.is_empty())
                .filter_map(|s| rest.find(&format!("|{}/", s.trim_end_matches('/'))))
                .min()
                .or_else(|| rest.find("|/"))?;
            let (a, b) = (&rest[..cut], &rest[cut + 1..]);
            let op = if parent_of(a) == parent_of(b) { "ren" } else { "move" };
            (op, a.to_string(), Some(b.to_string()))
        }
        _ => return None,
    };
    if !path.starts_with('/') {
        return None;
    }
    Some(SmbLine { user: f[0].into(), ip: f[1].into(), host: f[2].into(), op, path, path2 })
}

// ---------- Lesezeiger im Journal ----------
pub fn cursor_get(c: &Connection) -> Result<Option<String>> {
    Ok(c.query_row("SELECT cursor FROM audit_cursor WHERE id=1", [], |r| r.get(0)).optional()?)
}

pub fn cursor_set(c: &Connection, cur: &str) -> Result<()> {
    c.execute("INSERT INTO audit_cursor(id, cursor) VALUES(1, ?1) ON CONFLICT(id) DO UPDATE SET cursor=excluded.cursor", [cur])?;
    Ok(())
}

// ---------- Abfrage ----------
#[derive(Deserialize, Default, Debug)]
pub struct Filter {
    pub share: Option<i64>,
    pub account: Option<i64>,
    /// Samba-Benutzer ohne Konto
    pub smb_user: Option<String>,
    pub from: Option<i64>,
    pub to: Option<i64>,
    /// del | ren | move
    pub op: Option<String>,
    /// Seiten: nur Einträge mit kleinerer Nummer
    pub before: Option<i64>,
    pub limit: Option<usize>,
}

#[derive(Serialize, Debug, Clone)]
pub struct Row {
    pub id: i64,
    pub at: i64,
    pub last: i64,
    pub source: String,
    pub account: Option<i64>,
    pub smb_user: String,
    /// nur für den Verwalter
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub op: String,
    pub share_id: i64,
    pub dir: String,
    pub path: String,
    pub path2: Option<String>,
    pub n: i64,
    /// liegt (noch) im Papierkorb der Freigabe
    pub restorable: bool,
}

/// Einschränkung auf Freigaben mit Recht: None = Verwalter (alles), Some("") = keine, sonst „ AND share_id IN (…)“
fn share_clause(scope: Option<&nas::Scope>) -> Option<String> {
    let s = scope.filter(|s| !s.admin)?;
    let ids: Vec<String> = s.mine.iter().filter(|(_, l)| *l >= 1).map(|(s, _)| s.id.to_string()).collect();
    Some(if ids.is_empty() { String::new() } else { format!(" AND share_id IN ({})", ids.join(",")) })
}

/// Wer kommt im sichtbaren Protokoll vor (Filter „Benutzer“): (Konto, Samba-Benutzer)
pub fn who(c: &Connection, scope: Option<&nas::Scope>) -> Result<Vec<(Option<i64>, String)>> {
    let w = match share_clause(scope) {
        Some(w) if w.is_empty() => return Ok(vec![]),
        Some(w) => w,
        None => String::new(),
    };
    let mut s = c.prepare(&format!("SELECT DISTINCT account, CASE WHEN account IS NULL THEN smb_user ELSE '' END FROM audit WHERE 1=1{w}"))?;
    let r = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(r)
}

/// Einträge, die das Konto sehen darf (scope None = Verwalter ohne Freigaben-Einschränkung)
pub fn list(c: &Connection, f: &Filter, scope: Option<&nas::Scope>) -> Result<Vec<Row>> {
    let admin = scope.map(|s| s.admin).unwrap_or(true);
    // IP und Rechner nur für den Verwalter – schon in der Abfrage, nicht erst in der Oberfläche
    let cols = if admin { "ip, host" } else { "NULL, NULL" };
    let mut sql = format!("SELECT id, at, last, source, account, smb_user, {cols}, op, share_id, dir, path, path2, n FROM audit WHERE 1=1");
    match share_clause(scope) {
        Some(w) if w.is_empty() => return Ok(vec![]),
        Some(w) => sql += &w,
        None => {}
    }
    let mut args: Vec<rusqlite::types::Value> = vec![];
    let mut add = |cond: &str, v: rusqlite::types::Value| {
        args.push(v);
        format!(" AND {cond}?{}", args.len())
    };
    if let Some(v) = f.share {
        sql += &add("share_id=", v.into());
    }
    if let Some(v) = f.account {
        sql += &add("account=", v.into());
    }
    if let Some(v) = &f.smb_user {
        sql += &add("account IS NULL AND smb_user=", v.clone().into());
    }
    if let Some(v) = f.from {
        sql += &add("last>=", v.into());
    }
    if let Some(v) = f.to {
        sql += &add("at<=", v.into());
    }
    if let Some(v) = &f.op {
        if !matches!(v.as_str(), "del" | "ren" | "move") {
            bail!("Unbekannte Aktion");
        }
        sql += &add("op=", v.clone().into());
    }
    if let Some(v) = f.before {
        sql += &add("id<", v.into());
    }
    sql += &format!(" ORDER BY id DESC LIMIT {}", f.limit.unwrap_or(200).clamp(1, 1000));
    let mut s = c.prepare(&sql)?;
    let rows = s
        .query_map(rusqlite::params_from_iter(args.iter()), |r| {
            Ok(Row {
                id: r.get(0)?,
                at: r.get(1)?,
                last: r.get(2)?,
                source: r.get(3)?,
                account: r.get(4)?,
                smb_user: r.get(5)?,
                ip: r.get(6)?,
                host: r.get(7)?,
                op: r.get(8)?,
                share_id: r.get(9)?,
                dir: r.get(10)?,
                path: r.get(11)?,
                path2: r.get(12)?,
                n: r.get(13)?,
                restorable: false,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

const SLACK: i64 = 60_000;

/// Lösch-Einträge (aller Benutzer und Quellen) in einem Ordner – für die Zuordnung Papierkorb → Zeile
struct DelRow {
    id: i64,
    at: i64,
    last: i64,
    path: String,
    n: i64,
}

fn del_rows(c: &Connection, dir: &str) -> Vec<DelRow> {
    let Ok(mut s) = c.prepare_cached("SELECT id, at, last, path, n FROM audit WHERE op='del' AND dir=?1") else { return vec![] };
    s.query_map([dir], |r| Ok(DelRow { id: r.get(0)?, at: r.get(1)?, last: r.get(2)?, path: r.get(3)?, n: r.get(4)? }))
        .map(|it| it.filter_map(|x| x.ok()).collect())
        .unwrap_or_default()
}

/// Zu welcher Zeile gehört ein Papierkorb-Eintrag: die Zeile, deren Zeitraum [at, last] der Löschzeit am nächsten
/// liegt; bei Gleichstand die mit derselben Datei. 1.2.7 F-1: vorher nahm eine Sammelzeile alles aus
/// dem Ordner im Fenster ±60 s – auch, was ein anderer Benutzer (z. B. im Explorer) gleich daneben gelöscht hatte.
fn owner(cands: &[DelRow], orig_norm: &str, deleted: i64) -> Option<i64> {
    cands
        .iter()
        .filter_map(|r| {
            let exact = norm_path(&r.path) == orig_norm;
            let dist = if deleted < r.at { r.at - deleted } else if deleted > r.last { deleted - r.last } else { 0 };
            ((exact || r.n > 1) && dist <= SLACK).then_some((dist, (!exact) as u8, (deleted - r.at).abs(), r.id))
        })
        .min()
        .map(|k| k.3)
}

/// Papierkorb-Einträge, die zu einem Lösch-Eintrag gehören (nur die, die ihm auch zugeordnet sind, siehe owner)
fn trash_for(row: &Row, by_dir: &std::collections::HashMap<String, Vec<&fileman::TrashEntry>>, cands: &[DelRow]) -> Vec<String> {
    if row.op != "del" {
        return vec![];
    }
    let Some(es) = by_dir.get(&row.dir) else { return vec![] };
    let want = norm_path(&row.path);
    let mine = es.iter().filter(|e| {
        let o = norm_path(&e.orig);
        (row.n > 1 || o == want) && owner(cands, &o, e.deleted) == Some(row.id)
    });
    if row.n <= 1 {
        // einzeln: nur der zeitlich nächste (dieselbe Datei kann mehrmals gelöscht worden sein)
        mine.min_by_key(|e| (e.deleted - row.at).abs()).map(|e| vec![e.path.clone()]).unwrap_or_default()
    } else {
        mine.map(|e| e.path.clone()).collect()
    }
}

/// Papierkorb nach altem Ordner (normiert)
fn by_dir(trash: &[fileman::TrashEntry]) -> std::collections::HashMap<String, Vec<&fileman::TrashEntry>> {
    let mut m: std::collections::HashMap<String, Vec<&fileman::TrashEntry>> = std::collections::HashMap::new();
    for e in trash {
        m.entry(parent_of(&e.orig)).or_default().push(e);
    }
    m
}

/// „Wiederherstellen“ anbieten, wenn die Datei noch im Papierkorb liegt (sichtbar für das Konto)
pub fn mark_restorable(c: &Connection, rows: &mut [Row]) {
    if !rows.iter().any(|r| r.op == "del") {
        return;
    }
    // ohne „gelöscht von“ (H-b: das war je Eintrag eine Abfrage – bei 80 000 Dateien im Papierkorb Sekunden)
    let Ok(trash) = fileman::trash_list_plain(c) else { return };
    let idx = by_dir(&trash);
    let mut cands: std::collections::HashMap<String, Vec<DelRow>> = std::collections::HashMap::new();
    for r in rows.iter_mut().filter(|r| r.op == "del") {
        if !idx.contains_key(&r.dir) {
            continue;
        }
        let cs = cands.entry(r.dir.clone()).or_insert_with(|| del_rows(c, &r.dir));
        r.restorable = !trash_for(r, &idx, cs).is_empty();
    }
}

/// Aus dem Papierkorb zurückholen (nie überschreiben: belegte Namen bekommen _2 …)
pub fn restore(c: &Connection, id: i64, scope: Option<&nas::Scope>) -> Result<Outcome> {
    let rows = list(c, &Filter { before: Some(id + 1), limit: Some(1), ..Default::default() }, scope)?;
    let Some(row) = rows.into_iter().find(|r| r.id == id) else { bail!("Eintrag nicht gefunden.") };
    let trash = fileman::trash_list_plain(c)?;
    let paths = trash_for(&row, &by_dir(&trash), &del_rows(c, &row.dir));
    if paths.is_empty() {
        bail!("Nicht mehr im Papierkorb.");
    }
    fileman::trash_restore(c, &paths)
}

/// Wer hat gelöscht (für den Papierkorb): Konto, sonst Samba-Benutzer
pub fn deleted_by(c: &Connection, orig: &str, deleted: i64) -> Option<(Option<i64>, String)> {
    // dieselbe Zuordnung wie beim Wiederherstellen (owner), damit „gelöscht von“ und die Zeile zusammenpassen
    let id = owner(&del_rows(c, &parent_of(orig)), &norm_path(orig), deleted)?;
    c.query_row(
        "SELECT account, smb_user FROM audit WHERE id=?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .ok()
}

/// deleted_by für die ganze Papierkorb-Liste: Lösch-Zeilen je Ordner nur einmal laden (H-b)
pub fn deleted_by_all(c: &Connection, trash: &[fileman::TrashEntry]) -> Vec<Option<(Option<i64>, String)>> {
    let mut cands: std::collections::HashMap<String, Vec<DelRow>> = std::collections::HashMap::new();
    let mut who: std::collections::HashMap<i64, Option<(Option<i64>, String)>> = std::collections::HashMap::new();
    trash
        .iter()
        .map(|e| {
            let dir = parent_of(&e.orig);
            let cs = cands.entry(dir.clone()).or_insert_with(|| del_rows(c, &dir));
            let id = owner(cs, &norm_path(&e.orig), e.deleted)?;
            who.entry(id)
                .or_insert_with(|| c.query_row("SELECT account, smb_user FROM audit WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).ok())
                .clone()
        })
        .collect()
}

/// Gibt es überhaupt Einträge (Papierkorb fragt sonst nicht je Datei)
pub fn any(c: &Connection) -> bool {
    c.query_row("SELECT EXISTS(SELECT 1 FROM audit)", [], |r| r.get(0)).unwrap_or(false)
}

/// Alte Einträge entfernen (Tage), höchstens MAX_ROWS behalten
pub fn purge(c: &Connection, now: i64, days: i64) -> Result<usize> {
    let mut n = c.execute("DELETE FROM audit WHERE last < ?1", [now - days.max(1) * 86_400_000])?;
    n += c.execute("DELETE FROM audit WHERE id <= (SELECT id FROM audit ORDER BY id DESC LIMIT 1 OFFSET ?1)", [MAX_ROWS])?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Datenbank in einem eigenen Ordner; Pfade mit / (wie am Server), unter Windows mit Laufwerk
    fn db(tag: &str) -> (Connection, String) {
        let dir = std::env::temp_dir().join(format!("uf-audit-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let d = crate::db::Db::open(&dir.join("t.db")).unwrap();
        (d.conn().unwrap(), dir.join("nas").to_string_lossy().replace('\\', "/"))
    }

    fn actor(src: &'static str, acc: Option<i64>, user: &str) -> Actor {
        Actor { source: src, account: acc, smb_user: user.into(), ip: "10.0.0.5".into(), host: "PC1".into() }
    }

    fn share(c: &Connection, name: &str, path: &str) -> i64 {
        nas::save_share(c, None, name, path, true, true, true, None).unwrap()
    }

    #[test]
    fn filter() {
        for n in ["~$Brief.docx", "~WRL0001.tmp", "a.TMP", ".~lock.x.odt#", "Thumbs.db", "desktop.ini", ".DS_Store", "._x.jpg", "x.uf-part", ".unforget-papierkorb"] {
            assert!(ignored(n), "{n}");
        }
        for n in ["Brief.docx", "tmp.txt", "Fotos"] {
            assert!(!ignored(n), "{n}");
        }
        assert!(ignored_path("/srv/a/.unforget-papierkorb/x.txt"));
        assert!(!ignored_path("/srv/a/b/x.txt"));
    }

    #[test]
    fn parse() {
        let sp = vec!["/srv/share".to_string()];
        let l = parse_smb("tuser|10.0.0.5|pc1|t|unlinkat|ok|/srv/share/a b.txt", &sp).unwrap();
        assert_eq!((l.op, l.path.as_str(), l.host.as_str()), ("del", "/srv/share/a b.txt", "pc1"));
        let l = parse_smb("tuser|10.0.0.5|pc1|t|renameat|ok|/srv/share/sub/a.txt|/srv/share/sub/b.txt", &sp).unwrap();
        assert_eq!((l.op, l.path2.as_deref()), ("ren", Some("/srv/share/sub/b.txt")));
        let l = parse_smb("tuser|10.0.0.5|pc1|t|renameat|ok|/srv/share/x|y.txt|/srv/share/z/x|y.txt", &sp).unwrap();
        assert_eq!((l.op, l.path.as_str(), l.path2.as_deref()), ("move", "/srv/share/x|y.txt", Some("/srv/share/z/x|y.txt")));
        assert!(parse_smb("tuser|10.0.0.5|pc1|t|unlinkat|fail|/srv/share/a", &sp).is_none());
        assert!(parse_smb("tuser|10.0.0.5|pc1|t|mkdirat|ok|/srv/share/a", &sp).is_none());
        assert!(parse_smb("kaputt", &sp).is_none());
    }

    #[test]
    fn record_merge_scope() {
        let (c, r) = db("rec");
        let a = share(&c, "A", &format!("{r}/a"));
        let b = share(&c, "B", &format!("{r}/b"));
        let p = |s: &str| format!("{r}/{s}");
        let max = actor("smb", Some(7), "max");
        let t = 1_000_000;
        // zusammengefasst: gleicher Ordner, innerhalb 5 s
        assert!(record_path(&c, &max, "del", &p("a/x/1.txt"), None, t).unwrap());
        assert!(record_path(&c, &max, "del", &p("a/x/2.txt"), None, t + 3000).unwrap());
        assert!(record_path(&c, &max, "del", &p("a/x/3.txt"), None, t + 7000).unwrap());
        // anderer Ordner, zu spät, Hilfsdatei, außerhalb
        assert!(record_path(&c, &max, "del", &p("a/y/1.txt"), None, t).unwrap());
        assert!(record_path(&c, &max, "del", &p("a/x/4.txt"), None, t + 20_000).unwrap());
        assert!(!record_path(&c, &max, "del", &p("a/x/~$4.docx"), None, t).unwrap());
        assert!(!record_path(&c, &max, "ren", &p("a/x/a.docx"), Some(&p("a/x/~WRL1.tmp")), t).unwrap());
        assert!(!record_path(&c, &max, "del", &p("c/x.txt"), None, t).unwrap());
        assert!(record_path(&c, &actor("ui", Some(8), ""), "ren", &p("b/q.txt"), Some(&p("b/r.txt")), t).unwrap());
        let all = list(&c, &Filter::default(), None).unwrap();
        assert_eq!(all.len(), 4);
        let first = all.iter().find(|x| x.path == p("a/x/1.txt")).unwrap();
        assert_eq!((first.n, first.last), (3, t + 7000));
        assert_eq!(first.ip.as_deref(), Some("10.0.0.5"));
        // Mitglied mit Recht nur an B: sieht nur B, ohne IP/Rechner
        nas::set_right(&c, b, 8, 1).unwrap();
        let s = nas::Scope::load(&c, 8, false).unwrap();
        let mine = list(&c, &Filter::default(), Some(&s)).unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!((mine[0].share_id, mine[0].ip.as_ref(), mine[0].host.as_ref()), (b, None, None));
        // ohne Recht: nichts, auch mit Filter auf A
        let s9 = nas::Scope::load(&c, 9, false).unwrap();
        assert!(list(&c, &Filter { share: Some(a), ..Default::default() }, Some(&s9)).unwrap().is_empty());
        assert!(who(&c, Some(&s9)).unwrap().is_empty());
        assert_eq!(who(&c, Some(&s)).unwrap(), vec![(Some(8), String::new())]);
        assert_eq!(who(&c, None).unwrap().len(), 2);
        // Filter
        assert_eq!(list(&c, &Filter { op: Some("ren".into()), ..Default::default() }, None).unwrap().len(), 1);
        assert_eq!(list(&c, &Filter { account: Some(7), ..Default::default() }, None).unwrap().len(), 3);
        assert!(list(&c, &Filter { op: Some("x".into()), ..Default::default() }, None).is_err());
        // Wer hat gelöscht
        assert_eq!(deleted_by(&c, &p("a/x/2.txt"), t + 3000), Some((Some(7), "max".into())));
        assert_eq!(deleted_by(&c, &p("a/y/1.txt"), t), Some((Some(7), "max".into())));
        assert_eq!(deleted_by(&c, &p("a/z/1.txt"), t), None);
        // Aufräumen
        assert_eq!(purge(&c, t + 86_400_000 * 2, 1).unwrap(), 4);
    }

    /// 1.2.7 F-1: eine Sammelzeile holt nur ihre eigenen Dateien zurück, nicht, was ein anderer daneben gelöscht hat
    #[test]
    fn restore_only_own() {
        let (c, r) = db("own");
        share(&c, "A", &format!("{r}/a"));
        let p = |s: &str| format!("{r}/a/x/{s}");
        let t = 1_000_000;
        let max = actor("smb", Some(7), "max");
        let ui = actor("ui", Some(8), "");
        for (i, at) in [(1, t), (2, t + 2000), (3, t + 4000)] {
            record_path(&c, &max, "del", &p(&format!("{i}.txt")), None, at).unwrap();
        }
        record_path(&c, &ui, "del", &p("9.txt"), None, t + 30_000).unwrap();
        record_path(&c, &ui, "del", &p("10.txt"), None, t + 32_000).unwrap();
        record_path(&c, &ui, "del", &p("1.txt"), None, t + 34_000).unwrap(); // dieselbe Datei nochmals (neu angelegt)
        let rows = list(&c, &Filter::default(), None).unwrap();
        let row_of = |a: i64| rows.iter().find(|x| x.account == Some(a)).unwrap();
        let te = |n: &str, at: i64| fileman::TrashEntry {
            name: n.into(),
            path: format!("{r}/a/.unforget-papierkorb/x/{n}.{at}"),
            orig: p(n),
            dir: false,
            size: 1,
            deleted: at,
            by: None,
        };
        let trash = vec![te("1.txt", t), te("2.txt", t + 2000), te("3.txt", t + 4000), te("9.txt", t + 30_000), te("10.txt", t + 32_000), te("1.txt", t + 34_000)];
        let idx = by_dir(&trash);
        let cands = del_rows(&c, &row_of(7).dir);
        let mut a = trash_for(row_of(7), &idx, &cands);
        let mut b = trash_for(row_of(8), &idx, &cands);
        a.sort();
        b.sort();
        let want = |ix: &[usize]| {
            let mut v: Vec<String> = ix.iter().map(|&i| trash[i].path.clone()).collect();
            v.sort();
            v
        };
        assert_eq!(a, want(&[0, 1, 2]));
        assert_eq!(b, want(&[3, 4, 5]));
        let by = deleted_by_all(&c, &trash);
        assert_eq!(by.iter().map(|x| x.as_ref().and_then(|y| y.0)).collect::<Vec<_>>(), vec![Some(7), Some(7), Some(7), Some(8), Some(8), Some(8)]);
    }

    #[test]
    fn note_only_with_actor() {
        let (c, r) = db("note");
        share(&c, "A", &format!("{r}/a"));
        let f = format!("{r}/a/1.txt");
        note(&c, "del", Path::new(&f), None);
        assert!(!any(&c));
        {
            let _g = act(Some(actor("app", Some(1), "")));
            note(&c, "del", Path::new(&f), None);
        }
        assert!(any(&c));
        assert!(super::actor().is_none());
    }

    #[test]
    fn cursor() {
        let (c, _) = db("cur");
        assert_eq!(cursor_get(&c).unwrap(), None);
        cursor_set(&c, "s=abc;i=1").unwrap();
        cursor_set(&c, "s=abc;i=2").unwrap();
        assert_eq!(cursor_get(&c).unwrap().as_deref(), Some("s=abc;i=2"));
    }
}
