// Personen: Gesichter aus der Datenbank gruppieren (cluster.rs), Namen speichern, Rueckgaengig, Personen merken,
// Schnell zuordnen. Die Rechnung selbst ist dieselbe wie in Sort My Pictures; hier nur Laden/Speichern und
// kompakte Ansichten fuer die Oberflaeche.
//
// Namen in der Oberflaeche (wie frueher): "Name" | "#none" (nicht zugeordnet) | "#ignore" (fremd / kein Gesicht)
// | "!Name" (offen, aber sicher nicht diese Person) | null (Zuordnung entfernen).
use crate::cluster::{self, CFace, Clustering, Label, Params, PrevGroup};
use crate::db::{self, Db};
use crate::index::{blob_to_emb, emb_to_blob};
use anyhow::Result;
use chrono::Datelike;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

/// gemerkte Vektoren je Person (wie LIB_MAX in Sort My Pictures)
pub const LIB_MAX: usize = 60;
const QUIZ_TILES: usize = 80;
const HISTORY: usize = 300;

#[derive(Clone, Debug)]
pub struct Cfg {
    pub threshold: f64,
    pub months: f64,
    pub use_lib: bool,
}

impl Cfg {
    pub fn from_settings(s: &serde_json::Map<String, Value>) -> Cfg {
        let f = |k: &str, d: f64| s.get(k).and_then(|v| v.as_f64()).unwrap_or(d);
        Cfg { threshold: f("faceThreshold", 0.5), months: f("faceWindow", 12.0), use_lib: s.get("faceUseLib").and_then(|v| v.as_bool()).unwrap_or(true) }
    }
}

/// Geburtstag „JJJJ-MM-TT“ (nicht in der Zukunft, nicht vor 1900)
pub fn valid_birth(s: &str) -> bool {
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").map(|d| d.year() >= 1900 && d <= chrono::Local::now().date_naive()).unwrap_or(false)
}

/// Einstellungen der Gruppierung in der App (gemessen mit tools/compare-faces/people-quality.js, siehe Commit
/// „Personen 7“): Geburtstag beachten (vorher nie diese Person, als Kind < 14 Jahre Zeitfenster streng), fuer alle
/// anderen das Zeitfenster weich (SOFT), unbenannte Gruppen nicht mehr an Zeitluecken teilen.
pub fn app_params<'a>(cfg: &Cfg, lib: Option<&'a [(String, Vec<Vec<f32>>)]>, prev: Option<&'a [PrevGroup]>, births: &'a HashMap<String, f64>) -> Params<'a> {
    Params { births: Some(births), soft: cluster::SOFT, split_months: 0.0, regroup: true, ..Params::classic(cfg.threshold, lib, cfg.months, prev) }
}

/// Geburtstage je Person als ms (Ortszeit, Tagesbeginn)
pub fn load_births(c: &Connection) -> Result<HashMap<String, f64>> {
    let mut s = c.prepare("SELECT name, birth FROM person WHERE birth IS NOT NULL")?;
    let v = s
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .filter_map(|r| r.ok())
        .filter_map(|(n, b)| {
            let d = chrono::NaiveDate::parse_from_str(&b, "%Y-%m-%d").ok()?;
            crate::dates::local_ms(d.year(), d.month(), d.day(), 0, 0, 0).map(|ms| (n, ms as f64))
        })
        .collect();
    Ok(v)
}

pub fn parse(s: Option<&str>) -> Option<Label> {
    let s = s?.trim();
    match s {
        "" => None,
        "#none" => Some(Label::None),
        "#ignore" => Some(Label::Ignore),
        _ => match s.strip_prefix('!') {
            Some(n) => Some(Label::Not(vec![n.trim().to_string()])),
            None => Some(Label::Person(s.to_string())),
        },
    }
}

// ---------- Laden ----------
fn load_faces(c: &Connection) -> Result<Vec<CFace>> {
    let mut s = c.prepare(
        "SELECT f.id, f.asset_id, a.taken_at, f.emb, f.q FROM face f JOIN asset a ON a.id=f.asset_id
         WHERE a.hidden=0 AND a.area='photos' AND EXISTS(SELECT 1 FROM file x WHERE x.asset_id=a.id)
         ORDER BY a.taken_at, a.id, f.idx",
    )?;
    let v = s
        .query_map([], |r| {
            let b: Vec<u8> = r.get(3)?;
            Ok(CFace { id: r.get(0)?, item: r.get(1)?, t: r.get::<_, i64>(2)? as f64, d: blob_to_emb(&b), q: r.get(4)? })
        })?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

fn load_labels(c: &Connection) -> Result<HashMap<i64, Label>> {
    let mut m = HashMap::new();
    let mut s = c.prepare("SELECT l.face_id, l.state, p.name FROM face_label l LEFT JOIN person p ON p.id=l.person_id")?;
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        let (id, state, name): (i64, String, Option<String>) = (r.get(0)?, r.get(1)?, r.get(2)?);
        let l = match (state.as_str(), name) {
            ("confirmed", Some(n)) => Label::Person(n),
            ("ignore", _) => Label::Ignore,
            _ => Label::None,
        };
        m.insert(id, l);
    }
    let mut s = c.prepare("SELECT r.face_id, p.name FROM face_reject r JOIN person p ON p.id=r.person_id ORDER BY p.name")?;
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        let (id, name): (i64, String) = (r.get(0)?, r.get(1)?);
        match m.entry(id).or_insert_with(|| Label::Not(vec![])) {
            Label::Not(v) => v.push(name),
            _ => {}
        }
    }
    Ok(m)
}

fn label_of(c: &Connection, id: i64) -> Result<Option<Label>> {
    let l: Option<(String, Option<String>)> = c
        .query_row("SELECT l.state, p.name FROM face_label l LEFT JOIN person p ON p.id=l.person_id WHERE l.face_id=?", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    if let Some((state, name)) = l {
        return Ok(Some(match (state.as_str(), name) {
            ("confirmed", Some(n)) => Label::Person(n),
            ("ignore", _) => Label::Ignore,
            _ => Label::None,
        }));
    }
    let mut s = c.prepare_cached("SELECT p.name FROM face_reject r JOIN person p ON p.id=r.person_id WHERE r.face_id=? ORDER BY p.name")?;
    let v = s.query_map([id], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
    Ok(if v.is_empty() { None } else { Some(Label::Not(v)) })
}

pub fn load_lib(c: &Connection) -> Result<Vec<(String, Vec<Vec<f32>>)>> {
    let mut out: Vec<(String, Vec<Vec<f32>>)> = Vec::new();
    let mut s = c.prepare("SELECT p.name, l.emb FROM person_lib l JOIN person p ON p.id=l.person_id ORDER BY p.name, l.id")?;
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        let (n, b): (String, Vec<u8>) = (r.get(0)?, r.get(1)?);
        match out.last_mut() {
            Some((ln, v)) if *ln == n => v.push(blob_to_emb(&b)),
            _ => out.push((n, vec![blob_to_emb(&b)])),
        }
    }
    Ok(out)
}

fn person_id(c: &Connection, name: &str) -> Result<i64> {
    if let Some(id) = c.query_row("SELECT id FROM person WHERE name=?", [name], |r| r.get(0)).optional()? {
        return Ok(id);
    }
    c.execute("INSERT INTO person(name, updated) VALUES(?, ?)", params![name, db::now_ms()])?;
    Ok(c.last_insert_rowid())
}

pub(crate) fn write_label(c: &Connection, id: i64, l: Option<&Label>) -> Result<()> {
    c.execute("DELETE FROM face_label WHERE face_id=?", [id])?;
    c.execute("DELETE FROM face_reject WHERE face_id=?", [id])?;
    let now = db::now_ms();
    match l {
        None => {}
        Some(Label::Person(n)) => {
            let p = person_id(c, n)?;
            c.execute("INSERT INTO face_label(face_id, person_id, state, updated) VALUES(?,?,'confirmed',?)", params![id, p, now])?;
        }
        Some(Label::None) => {
            c.execute("INSERT INTO face_label(face_id, person_id, state, updated) VALUES(?,NULL,'none',?)", params![id, now])?;
        }
        Some(Label::Ignore) => {
            c.execute("INSERT INTO face_label(face_id, person_id, state, updated) VALUES(?,NULL,'ignore',?)", params![id, now])?;
        }
        Some(Label::Not(v)) => {
            for n in v {
                let p = person_id(c, n)?;
                c.execute("INSERT OR IGNORE INTO face_reject(face_id, person_id) VALUES(?,?)", params![id, p])?;
            }
        }
    }
    crate::changes::face(c, id)
}

/// Personen ohne Gesichter, Ausschluesse und gemerkte Merkmale entfernen
fn cleanup(c: &Connection) -> Result<()> {
    c.execute(
        "DELETE FROM person WHERE NOT EXISTS(SELECT 1 FROM face_label l WHERE l.person_id=person.id)
           AND NOT EXISTS(SELECT 1 FROM face_reject r WHERE r.person_id=person.id)
           AND NOT EXISTS(SELECT 1 FROM person_lib b WHERE b.person_id=person.id)
           AND birth IS NULL",
        [],
    )?;
    Ok(())
}

// ---------- Ansichten fuer die Oberflaeche ----------
#[derive(Serialize, Clone)]
pub struct VFace {
    pub id: i64,
    /// Foto (Asset)
    pub a: i64,
    /// Aufnahmezeit (ms)
    pub t: f64,
    pub auto: bool,
    pub sim: Option<f64>,
    pub q: Option<f64>,
}

#[derive(Serialize)]
pub struct VGroup {
    pub id: String,
    pub name: Option<String>,
    pub faces: Vec<VFace>,
    pub photos: usize,
    pub suggest: Option<(String, f64)>,
    pub done: bool,
    /// Geburtstag „JJJJ-MM-TT“ (freiwillig, nur benannte Personen)
    pub birth: Option<String>,
    /// unbenannte Gruppe mit Vorschlag: Gesichter, auf deren Foto die vorgeschlagene Person schon ist (+ zweitbeste Person)
    pub blk: Vec<(i64, Option<String>)>,
}

#[derive(Serialize)]
pub struct View {
    pub groups: Vec<VGroup>,
    pub unassigned: Vec<VFace>,
    pub ignored_groups: Vec<Vec<VFace>>,
    pub face_count: usize,
    pub ignored: usize,
    pub min_sim: f64,
    pub lib: Vec<String>,
    /// Fotos, deren Gesichter noch nicht erkannt sind
    pub pending: i64,
    pub can_undo: bool,
    pub ms: f64,
    /// 1.2.10: im Hintergrund wird sortiert (Hinweis); loading: noch gar keine Einteilung (Start)
    pub busy: bool,
    pub loading: bool,
}

#[derive(Serialize)]
pub struct VAnomaly {
    pub kind: &'static str,
    pub f: VFace,
    pub name: String,
    pub others: Vec<VFace>,
    pub alt: Option<String>,
    pub own: f64,
    pub alt_sim: f64,
}

#[derive(Serialize)]
pub struct Question {
    /// group = unbenannte Gruppe, auto = automatisch zugeordnete einer Person
    pub kind: &'static str,
    pub gid: String,
    pub name: Option<String>,
    pub faces: Vec<VFace>,
    pub rep: i64,
    pub more: usize,
    pub sugg: Option<String>,
    pub others: Vec<String>,
    /// Gesichter, auf deren Foto der Vorschlag schon ist
    pub blk: Vec<i64>,
    pub open_faces: usize,
}

#[derive(Serialize)]
pub struct AFace {
    pub id: i64,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub name: Option<String>,
    /// automatisch zugeordnet (Vorschlag), sonst bestaetigt
    pub auto: bool,
    /// confirmed | none | ignore | null (offen)
    pub state: Option<String>,
}

/// Feste Kennung unbenannter Gruppen (statt ihres Platzes in der Groessen-Sortierung): eine Gruppe behaelt die
/// Kennung, die die Mehrheit ihrer Gesichter vorher hatte; sonst „u:<kleinstes Gesicht>“. So bleibt eine
/// aufgeklappte Gruppe offen und an ihrem Platz, wenn daneben zugeordnet wird.
pub fn stable_ids(cl: &mut Clustering, before: &HashMap<i64, String>) {
    let old: HashMap<i64, &str> = before.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let mut used: HashSet<String> = HashSet::new();
    // groessere Gruppen zuerst: sie behalten bei Teilungen die alte Kennung
    let mut order: Vec<usize> = (0..cl.groups.len()).filter(|&i| cl.groups[i].name.is_none()).collect();
    order.sort_by(|&a, &b| cl.groups[b].faces.len().cmp(&cl.groups[a].faces.len()));
    // 1. bisherige Kennungen (Mehrheit der Gesichter)
    let mut fresh = Vec::new();
    for gi in order {
        let g = &cl.groups[gi];
        let mut cnt: HashMap<&str, usize> = HashMap::new();
        for x in &g.faces {
            if let Some(&k) = old.get(&cl.faces[x.f].id) {
                if !used.contains(k) {
                    *cnt.entry(k).or_default() += 1;
                }
            }
        }
        match cnt.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(a.0))) {
            Some((k, n)) if n * 2 >= g.faces.len() => {
                used.insert(k.to_string());
                cl.groups[gi].id = k.to_string();
            }
            _ => fresh.push(gi),
        }
    }
    // 2. neue Gruppen
    for gi in fresh {
        let min = cl.groups[gi].faces.iter().map(|x| cl.faces[x.f].id).min().unwrap_or(0);
        let mut id = format!("u:{min}");
        let mut k = 1;
        while used.contains(&id) {
            k += 1;
            id = format!("u:{min}.{k}");
        }
        used.insert(id.clone());
        cl.groups[gi].id = id;
    }
}

#[derive(Default)]
pub struct People {
    pub cl: Option<Clustering>,
    sig: String,
    idx: HashMap<i64, usize>,
    /// Gesicht -> (Gruppe, automatisch)
    at: HashMap<i64, (usize, bool)>,
    history: Vec<Step>,
    pub ms: f64,
    /// Gesichter oder Einstellungen haben sich geaendert (Indexlauf): beim naechsten Zugriff neu rechnen
    pub dirty: bool,
    /// 1.2.8: neu gerechnet wird außerhalb der Sperre (uf-app PeopleCell: job → run → install). Zugriffe und
    /// Änderungen rechnen dann nicht selbst, sie zeigen die bisherige Einteilung und setzen nur dirty.
    pub deferred: bool,
    /// nächster Lauf: ohne die bisherige Einteilung („Erneut prüfen“)
    pub want_fresh: bool,
    /// nächster Lauf: von dieser Einteilung aus (Rückgängig)
    pending_snap: Option<(Vec<PrevGroup>, HashMap<i64, String>)>,
    /// 1.2.10: cl ist nur ein leerer Platzhalter (Start, die gespeicherte bzw. erste Einteilung kommt im Hintergrund)
    placeholder: bool,
    /// 1.2.10: ein Lauf rechnet gerade (für den Hinweis in der Oberfläche)
    pub running: bool,
    /// 1.2.10: Fotos ohne Gesichtserkennung, im Lauf gezählt (die Abfrage dauert am großen Server Sekunden)
    pending: Option<i64>,
}

/// 1.2.10: gespeicherte Einteilung (Datei neben der Datenbank), damit nach dem Start sofort die letzte gilt
#[derive(Serialize, serde::Deserialize)]
pub struct Saved {
    ver: u32,
    sig: String,
    snap: cluster::Snap,
}
const SAVED_VER: u32 = 1;

pub fn saved_path(db: &Db) -> std::path::PathBuf {
    db.path().with_file_name("people-saved.json")
}

impl Saved {
    /// schreiben (erst eine Zwischendatei, dann umbenennen – ein Absturz lässt nie eine halbe Datei zurück)
    pub fn write(&self, db: &Db) -> Result<()> {
        let p = saved_path(db);
        let tmp = p.with_extension("json.tmp");
        let _ = std::fs::remove_file(&tmp); // Rest eines Absturzes: neu anlegen, damit die Rechte gelten
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        // Namen der Personen: nur für den Dienst lesbar (600)
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        std::io::Write::write_all(&mut o.open(&tmp)?, &serde_json::to_vec(self)?)?;
        std::fs::rename(&tmp, &p)?;
        Ok(())
    }
}

/// gespeicherte Einteilung laden und mit den aktuellen Gesichtern aufbauen (ohne Rechnen); None = keine/alte Datei
pub fn load_saved(db: &Db) -> Result<Option<Done>> {
    let t0 = Instant::now();
    let Ok(b) = std::fs::read(saved_path(db)) else { return Ok(None) };
    let Ok(s) = serde_json::from_slice::<Saved>(&b) else { return Ok(None) };
    if s.ver != SAVED_VER {
        return Ok(None);
    }
    let c = db.conn()?;
    let faces = load_faces(&c)?;
    let labels = load_labels(&c)?;
    let births = load_births(&c)?;
    let pending = count_pending(&c)?;
    drop(c);
    let cl = cluster::Clustering::from_snap(s.snap, faces, labels, births);
    let (idx, at) = lookup(&cl);
    Ok(Some(Done { cl, sig: s.sig, idx, at, ms: t0.elapsed().as_secs_f64() * 1000.0, pending }))
}

/// Fotos, deren Gesichter noch nicht erkannt sind
fn count_pending(c: &Connection) -> Result<i64> {
    Ok(c.query_row(
        "SELECT COUNT(*) FROM asset a WHERE a.kind='photo' AND a.area='photos' AND a.hidden=0 AND EXISTS(SELECT 1 FROM file x WHERE x.asset_id=a.id)
           AND NOT EXISTS(SELECT 1 FROM job j WHERE j.asset_id=a.id AND j.step='faces' AND j.ver=? AND j.state<>0)",
        [crate::faces::MODEL_VER],
        |r| r.get(0),
    )?)
}

/// Nachschlagetabellen: Gesicht → Platz in faces, Gesicht → (Gruppe, automatisch)
fn lookup(cl: &Clustering) -> (HashMap<i64, usize>, HashMap<i64, (usize, bool)>) {
    let idx = cl.faces.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
    let mut at = HashMap::new();
    for (gi, g) in cl.groups.iter().enumerate() {
        for x in &g.faces {
            at.insert(cl.faces[x.f].id, (gi, x.auto));
        }
    }
    (idx, at)
}

/// Eingaben eines Laufs, unter der Sperre kurz abgegriffen
pub struct Job {
    fresh: bool,
    sig: String,
    prev: Option<Vec<PrevGroup>>,
    snap: bool,
    old_ids: HashMap<i64, String>,
}

/// Ergebnis eines Laufs, unter der Sperre nur noch eingesetzt
pub struct Done {
    cl: Clustering,
    sig: String,
    idx: HashMap<i64, usize>,
    at: HashMap<i64, (usize, bool)>,
    ms: f64,
    pending: i64,
}

impl Done {
    /// Dauer des Laufs bzw. des Ladens
    pub fn ms(&self) -> f64 {
        self.ms
    }
}

/// Gruppieren ohne People (lange Rechnung, ohne Sperre)
pub fn run(db: &Db, job: Job) -> Result<Done> {
    let t0 = Instant::now();
    // Test-Schalter (Abnahme, nur mit Feature test-delay gebaut): jeden Lauf künstlich verlängern, um den Last-Fall
    // großer Bibliotheken nachzustellen
    #[cfg(feature = "test-delay")]
    if let Some(ms) = std::env::var("UF_TEST_PEOPLE_DELAY_MS").ok().and_then(|v| v.parse::<u64>().ok()) {
        std::thread::sleep(std::time::Duration::from_millis(ms.min(600_000)));
    }
    let c = db.conn()?;
    let cfg = Cfg::from_settings(&db::settings_all(&c)?);
    let faces = load_faces(&c)?;
    let labels = load_labels(&c)?;
    let lib = if cfg.use_lib { Some(load_lib(&c)?) } else { None };
    let sig = format!("{}|{}|{}", cfg.threshold, cfg.months, lib.as_ref().map(|l| l.len() as i64).unwrap_or(-1));
    let prev = if job.snap || (!job.fresh && sig == job.sig) { job.prev } else { None };
    let births = load_births(&c)?;
    let pending = count_pending(&c)?;
    drop(c);
    let mut cl = cluster::cluster(faces, labels, &app_params(&cfg, lib.as_deref(), prev.as_deref(), &births));
    stable_ids(&mut cl, &job.old_ids);
    let (idx, at) = lookup(&cl);
    Ok(Done { cl, sig, idx, at, ms: t0.elapsed().as_secs_f64() * 1000.0, pending })
}

/// Ein Schritt fuer Rueckgaengig: alte Zuordnungen und (fuer die letzten Schritte) die Einteilung davor,
/// damit eine zurueckgeholte Gruppe wieder genau so und mit ihrer Kennung erscheint
struct Step {
    before: Vec<(i64, Option<Label>)>,
    snap: Option<(Vec<PrevGroup>, HashMap<i64, String>)>,
    /// 1.2.9: Umbenennen ist ein eigener Schritt
    ren: Option<Ren>,
}

/// Umbenennen old → new, zum Zurücknehmen
struct Ren {
    old: String,
    new: String,
    /// new gab es schon: beide wurden zusammengeführt (zum Trennen nötig)
    merge: Option<Merge>,
    /// in älteren Schritten mitgeänderte Namen: (Abstand zum Umbenennen-Schritt, Eintrag, None = Person / Some(k) =
    /// k-ter Name in „nicht“) bzw. (Abstand, Gruppe der Einteilung)
    labels: Vec<(usize, usize, Option<usize>)>,
    groups: Vec<(usize, usize)>,
}

struct Merge {
    /// Gesichter mit old (Name oder „nicht old“) und ihre Zuordnung davor
    faces: Vec<(i64, Option<Label>)>,
    /// gemerkte Merkmale von old
    lib: Vec<i64>,
    old_done: bool,
    old_hidden: bool,
    old_cover: Option<i64>,
    old_birth: Option<String>,
    new_done: bool,
    new_birth: Option<String>,
}

/// Person in der Datenbank umbenennen; gibt es new schon, beide zusammenführen (mit allem, was zum Trennen nötig ist)
fn rename_db(tx: &Connection, old: &str, new: &str) -> Result<Option<Option<Merge>>> {
    let Some(oid): Option<i64> = tx.query_row("SELECT id FROM person WHERE name=?", [old], |r| r.get(0)).optional()? else {
        return Ok(None);
    };
    let nid: Option<i64> = tx.query_row("SELECT id FROM person WHERE name=?", [new], |r| r.get(0)).optional()?;
    let merge = match nid {
        None => {
            tx.execute("UPDATE person SET name=?, updated=? WHERE id=?", params![new, db::now_ms(), oid])?;
            None
        }
        Some(nid) => {
            let ids: Vec<i64> = tx
                .prepare("SELECT face_id FROM face_label WHERE person_id=?1 UNION SELECT face_id FROM face_reject WHERE person_id=?1")?
                .query_map([oid], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            let mut faces = Vec::with_capacity(ids.len());
            for id in ids {
                faces.push((id, label_of(tx, id)?));
            }
            let lib: Vec<i64> = tx.prepare("SELECT id FROM person_lib WHERE person_id=?")?.query_map([oid], |r| r.get(0))?.collect::<Result<_, _>>()?;
            let (old_done, old_hidden, old_cover, old_birth): (bool, bool, Option<i64>, Option<String>) =
                tx.query_row("SELECT done, hidden, cover, birth FROM person WHERE id=?", [oid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            let (new_done, new_birth): (bool, Option<String>) = tx.query_row("SELECT done, birth FROM person WHERE id=?", [nid], |r| Ok((r.get(0)?, r.get(1)?)))?;
            tx.execute("UPDATE face_label SET person_id=? WHERE person_id=?", (nid, oid))?;
            tx.execute("INSERT OR IGNORE INTO face_reject(face_id, person_id) SELECT face_id, ? FROM face_reject WHERE person_id=?", (nid, oid))?;
            tx.execute("UPDATE person_lib SET person_id=? WHERE person_id=?", (nid, oid))?;
            tx.execute("UPDATE person SET done=MAX(done, (SELECT done FROM person WHERE id=?)) WHERE id=?", (oid, nid))?;
            tx.execute("UPDATE person SET birth=COALESCE(birth, (SELECT birth FROM person WHERE id=?)) WHERE id=?", (oid, nid))?;
            tx.execute("DELETE FROM person WHERE id=?", [oid])?;
            Some(Merge { faces, lib, old_done, old_hidden, old_cover, old_birth, new_done, new_birth })
        }
    };
    crate::changes::person_rename(tx, old, new)?;
    Ok(Some(merge))
}

/// Zusammenführen zurücknehmen: old wieder anlegen, seine Gesichter, Merkmale und Angaben zurück, new wie davor
fn unmerge_db(tx: &Connection, old: &str, new: &str, m: &Merge) -> Result<()> {
    let oid = person_id(tx, old)?;
    tx.execute(
        "UPDATE person SET done=?, hidden=?, cover=?, birth=?, updated=? WHERE id=?",
        params![m.old_done, m.old_hidden, m.old_cover, m.old_birth, db::now_ms(), oid],
    )?;
    for id in &m.lib {
        tx.execute("UPDATE person_lib SET person_id=? WHERE id=?", (oid, id))?;
    }
    for (id, l) in &m.faces {
        write_label(tx, *id, l.as_ref())?;
    }
    tx.execute("UPDATE person SET done=?, birth=?, updated=? WHERE name=?", params![m.new_done, m.new_birth, db::now_ms(), new])?;
    for n in [old, new] {
        crate::changes::person(tx, n)?;
        crate::changes::person_birth(tx, n)?;
    }
    Ok(())
}
const SNAPS: usize = 20;

/// Kennung der unbenannten Gruppe je Gesicht
fn ids_of(cl: &Clustering) -> HashMap<i64, String> {
    let mut m = HashMap::new();
    for g in cl.groups.iter().filter(|g| g.name.is_none()) {
        for x in &g.faces {
            m.insert(cl.faces[x.f].id, g.id.clone());
        }
    }
    m
}

impl People {
    /// Neu gruppieren. fresh: ohne die bisherige Einteilung (sonst bleiben offene Gesichter moeglichst in ihrer Gruppe)
    pub fn compute(&mut self, db: &Db, fresh: bool) -> Result<()> {
        self.compute_from(db, fresh, None)
    }

    /// snap: Einteilung und Kennungen, von denen ausgegangen wird (Rueckgaengig), sonst die aktuelle
    fn compute_from(&mut self, db: &Db, fresh: bool, snap: Option<(Vec<PrevGroup>, HashMap<i64, String>)>) -> Result<()> {
        if snap.is_some() {
            self.pending_snap = snap;
        }
        self.want_fresh |= fresh;
        let job = self.job();
        let done = run(db, job)?;
        self.install(done);
        Ok(())
    }

    /// Eingaben für den nächsten Lauf (kurz, unter der Sperre); setzt dirty zurück – ändert sich während des
    /// Laufs etwas, steht dirty danach wieder und der nächste Lauf folgt
    pub fn job(&mut self) -> Job {
        let fresh = std::mem::take(&mut self.want_fresh);
        self.dirty = false;
        match self.pending_snap.take() {
            Some((p, ids)) => Job { fresh, sig: self.sig.clone(), prev: Some(p), snap: true, old_ids: ids },
            None => Job {
                fresh,
                sig: self.sig.clone(),
                prev: if fresh { None } else { self.cl.as_ref().map(|cl| cl.prev()) },
                snap: false,
                old_ids: self.cl.as_ref().map(ids_of).unwrap_or_default(),
            },
        }
    }

    /// Ergebnis eines Laufs einsetzen (kurz, unter der Sperre)
    pub fn install(&mut self, d: Done) {
        self.idx = d.idx;
        self.at = d.at;
        self.cl = Some(d.cl);
        self.sig = d.sig;
        self.ms = d.ms;
        self.pending = Some(d.pending);
        self.placeholder = false;
    }

    /// 1.2.10: es gibt eine echte Einteilung (nicht nur den Platzhalter)
    pub fn ready(&self) -> bool {
        self.cl.is_some() && !self.placeholder
    }

    /// 1.2.10: Einteilung zum Speichern (None = noch keine echte)
    pub fn saved(&self) -> Option<Saved> {
        if !self.ready() {
            return None;
        }
        Some(Saved { ver: SAVED_VER, sig: self.sig.clone(), snap: self.cl.as_ref()?.to_snap() })
    }

    /// 1.2.10: Hintergrundarbeit steht an oder läuft (Hinweis „Gesichter werden sortiert …“)
    pub fn busy(&self) -> bool {
        self.running || self.placeholder || (self.dirty && self.deferred)
    }

    /// 1.2.8 (deferred): Zuordnungen sofort in der bisherigen Einteilung zeigen; der Lauf im Hintergrund rechnet sie
    /// danach sauber ein (er liest sie aus der Datenbank, nichts geht verloren)
    fn patch(&mut self, changes: &[(i64, Option<Label>)]) {
        if !self.deferred {
            return;
        }
        let fis: Vec<(usize, Option<Label>)> = changes.iter().filter_map(|(id, l)| self.idx.get(id).map(|&fi| (fi, l.clone()))).collect();
        if let Some(cl) = self.cl.as_mut() {
            cl.apply(&fis);
        }
        self.reindex();
    }

    fn reindex(&mut self) {
        self.at.clear();
        if let Some(cl) = self.cl.as_ref() {
            for (gi, g) in cl.groups.iter().enumerate() {
                for x in &g.faces {
                    self.at.insert(cl.faces[x.f].id, (gi, x.auto));
                }
            }
        }
    }

    /// nach einer Änderung: sofort rechnen oder (deferred) nur vormerken
    fn changed(&mut self, db: &Db) -> Result<()> {
        if self.deferred {
            self.dirty = true;
            Ok(())
        } else {
            self.compute(db, false)
        }
    }

    fn ensure(&mut self, db: &Db) -> Result<&Clustering> {
        // deferred: die bisherige Einteilung gilt, bis der Lauf außerhalb der Sperre fertig ist; 1.2.10: gibt es noch
        // keine, gilt bis dahin eine leere (nie warten)
        if self.cl.is_none() && self.deferred {
            self.cl = Some(Clustering::empty());
            self.placeholder = true;
        } else if self.cl.is_none() || (self.dirty && !self.deferred) {
            self.compute(db, false)?;
        }
        Ok(self.cl.as_ref().unwrap())
    }

    fn fis(&self, ids: &[i64]) -> Vec<usize> {
        ids.iter().filter_map(|id| self.idx.get(id).copied()).collect()
    }

    fn vface(cl: &Clustering, fi: usize, auto: bool, sim: f64) -> VFace {
        let f = &cl.faces[fi];
        VFace { id: f.id, a: f.item, t: f.t, auto, sim: if sim.is_finite() { Some(sim) } else { None }, q: f.q }
    }

    pub fn view(&mut self, db: &Db) -> Result<View> {
        self.ensure(db)?;
        let c = db.conn()?;
        let done: HashSet<String> = c.prepare("SELECT name FROM person WHERE done=1")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        let births: HashMap<String, String> =
            c.prepare("SELECT name, birth FROM person WHERE birth IS NOT NULL")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        // 1.2.10: im Lauf gezählt (die Abfrage dauerte am großen Server Sekunden); nur ohne Lauf (nicht deferred) hier
        let pending = match self.pending {
            Some(n) if self.deferred => n,
            _ => count_pending(&c)?,
        };
        // nur die Namen (nicht alle gemerkten Merkmale laden)
        let lib: Vec<String> =
            c.prepare("SELECT DISTINCT p.name FROM person_lib l JOIN person p ON p.id=l.person_id ORDER BY p.name")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        let cl = self.cl.as_ref().unwrap();
        let groups = cl
            .groups
            .iter()
            .map(|g| {
                let blk = match (&g.name, &g.suggest) {
                    (None, Some((sn, _))) => g
                        .faces
                        .iter()
                        .filter(|x| cl.taken(sn, x.f))
                        .map(|x| (cl.faces[x.f].id, cl.alt_for(sn, x.f)))
                        .collect(),
                    _ => vec![],
                };
                // unbenannte Gruppe mit Vorschlag: Sicherheit = Aehnlichkeit zur vorgeschlagenen Person (Buendel-Karte sortiert danach)
                let sim = |x: &cluster::GFace| match (&g.name, &g.suggest) {
                    (None, Some((sn, _))) => cl.score(x.f, sn),
                    _ => x.sim,
                };
                VGroup {
                    id: g.id.clone(),
                    name: g.name.clone(),
                    faces: g.faces.iter().map(|x| Self::vface(cl, x.f, x.auto, sim(x))).collect(),
                    photos: g.photos,
                    suggest: g.suggest.clone(),
                    done: g.name.as_ref().map(|n| done.contains(n)).unwrap_or(false),
                    birth: g.name.as_ref().and_then(|n| births.get(n).cloned()),
                    blk,
                }
            })
            .collect();
        let mut unassigned: Vec<VFace> = cl.unassigned.iter().map(|&fi| Self::vface(cl, fi, false, f64::NAN)).collect();
        unassigned.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
        Ok(View {
            groups,
            unassigned,
            ignored_groups: cl.ignored_groups.iter().map(|g| g.iter().map(|&fi| Self::vface(cl, fi, false, f64::NAN)).collect()).collect(),
            face_count: cl.face_count,
            ignored: cl.ignored,
            min_sim: cl.min_sim,
            lib,
            pending,
            can_undo: !self.history.is_empty(),
            ms: self.ms,
            busy: self.busy(),
            loading: self.placeholder,
        })
    }

    /// Zuordnungen speichern (und fuer Rueckgaengig merken), danach neu gruppieren
    pub fn set(&mut self, db: &Db, changes: &[(i64, Option<Label>)], record: bool) -> Result<usize> {
        if changes.is_empty() {
            return Ok(0);
        }
        self.write(db, changes, record)?;
        self.patch(changes);
        self.changed(db)?;
        Ok(changes.len())
    }

    fn write(&mut self, db: &Db, changes: &[(i64, Option<Label>)], record: bool) -> Result<()> {
        let mut c = db.conn()?;
        let tx = c.transaction()?;
        let mut before = Vec::with_capacity(changes.len());
        for (id, l) in changes {
            if record {
                before.push((*id, label_of(&tx, *id)?));
            }
            write_label(&tx, *id, l.as_ref())?;
        }
        cleanup(&tx)?;
        tx.commit()?;
        if record {
            self.push(Step { before, snap: None, ren: None });
        }
        Ok(())
    }

    /// Schritt für Rückgängig merken, mit der Einteilung von davor
    fn push(&mut self, mut step: Step) {
        step.snap = if self.placeholder { None } else { self.cl.as_ref().map(|cl| (cl.prev(), ids_of(cl))) };
        self.history.push(step);
        if self.history.len() > HISTORY {
            self.history.remove(0);
        }
        // aeltere Schritte ohne Einteilung (Speicher)
        let n = self.history.len();
        if n > SNAPS {
            self.history[n - SNAPS - 1].snap = None;
        }
    }

    /// letzten Schritt zuruecknehmen – mit der Einteilung von davor (Gruppe kommt so und mit ihrer Kennung zurueck)
    pub fn undo(&mut self, db: &Db) -> Result<usize> {
        let Some(mut last) = self.history.pop() else { return Ok(0) };
        if let Some(ren) = last.ren.take() {
            return self.undo_rename(db, ren, last.snap);
        }
        self.write(db, &last.before, false)?;
        if self.deferred {
            // 1.2.8: sofort die Einteilung von davor zeigen (sonst nur die Labels zurück – eine zurückgenommene
            // Benennung einer ganzen Gruppe bliebe bis zum Lauf sichtbar)
            match (&last.snap, self.cl.as_mut()) {
                (Some((prev, ids)), Some(cl)) => {
                    let fis: Vec<(usize, Option<Label>)> = last.before.iter().filter_map(|(id, l)| self.idx.get(id).map(|&fi| (fi, l.clone()))).collect();
                    cl.restore(prev, ids, &fis);
                    self.reindex();
                }
                _ => self.patch(&last.before),
            }
            if last.snap.is_some() {
                self.pending_snap = last.snap;
            }
            self.dirty = true;
        } else {
            self.compute_from(db, false, last.snap)?;
        }
        Ok(last.before.len())
    }

    /// Gesichter der Person name geben (mit den Regeln aus cluster.rs: Person schon auf dem Foto -> zweitbeste Person
    /// oder offen lassen). skip: abgewaehlte Gesichter = sicher nicht diese Person
    pub fn assign(&mut self, db: &Db, ids: &[i64], name: Option<&str>, skip: &[i64]) -> Result<usize> {
        let label = parse(name);
        let changes: Vec<(i64, Option<Label>)> = {
            self.ensure(db)?;
            let fis = self.fis(ids);
            let skip: HashSet<usize> = self.fis(skip).into_iter().collect();
            let cl = self.cl.as_ref().unwrap();
            match &label {
                Some(l) => cl.assign_to(&fis, l, &skip).into_iter().map(|(fi, l)| (cl.faces[fi].id, Some(l))).collect(),
                None => fis.iter().map(|&fi| (cl.faces[fi].id, None)).collect(),
            }
        };
        self.set(db, &changes, true)
    }

    /// Person umbenennen; gibt es den neuen Namen schon, werden beide zusammengefuehrt
    pub fn rename(&mut self, db: &Db, old: &str, new: &str) -> Result<()> {
        let new = new.trim();
        if new.is_empty() || new == old {
            return Ok(());
        }
        let mut c = db.conn()?;
        let tx = c.transaction()?;
        let Some(merge) = rename_db(&tx, old, new)? else {
            return Ok(());
        };
        tx.commit()?;
        // Rueckgaengig kennt danach den neuen Namen (gemerkt, wo – zum Zurücknehmen)
        let n = self.history.len();
        let (mut labels, mut groups) = (vec![], vec![]);
        for (j, step) in self.history.iter_mut().enumerate() {
            for (i, (_, l)) in step.before.iter_mut().enumerate() {
                match l {
                    Some(Label::Person(p)) if p == old => {
                        *p = new.to_string();
                        labels.push((n - j, i, None));
                    }
                    Some(Label::Not(v)) => {
                        for (k, p) in v.iter_mut().enumerate().filter(|(_, p)| p.as_str() == old) {
                            *p = new.to_string();
                            labels.push((n - j, i, Some(k)));
                        }
                    }
                    _ => {}
                }
            }
            for (gi, g) in step.snap.iter_mut().flat_map(|(p, _)| p.iter_mut()).enumerate() {
                if g.name.as_deref() == Some(old) {
                    g.name = Some(new.to_string());
                    groups.push((n - j, gi));
                }
            }
        }
        // eigener Schritt für Rückgängig (mit der Einteilung von davor)
        self.push(Step { before: vec![], snap: None, ren: Some(Ren { old: old.to_string(), new: new.to_string(), merge, labels, groups }) });
        // automatisch zugeordnete Gesichter bleiben bei der Person; neuer Name gab es schon → sofort zusammen zeigen
        if let Some(cl) = self.cl.as_mut() {
            cl.rename(old, new);
        }
        self.reindex();
        self.changed(db)
    }

    /// 1.2.9: Umbenennen zurücknehmen – sofort sichtbar wie die anderen Schritte
    fn undo_rename(&mut self, db: &Db, ren: Ren, snap: Option<(Vec<PrevGroup>, HashMap<i64, String>)>) -> Result<usize> {
        let mut c = db.conn()?;
        let tx = c.transaction()?;
        match &ren.merge {
            None => {
                rename_db(&tx, &ren.new, &ren.old)?;
            }
            Some(m) => unmerge_db(&tx, &ren.old, &ren.new, m)?,
        }
        cleanup(&tx)?;
        let faces: i64 = tx.query_row(
            "SELECT COUNT(*) FROM face_label l JOIN person p ON p.id=l.person_id WHERE p.name=? AND l.state='confirmed'",
            [&ren.old],
            |r| r.get(0),
        )?;
        tx.commit()?;
        // ältere Schritte wieder mit dem alten Namen
        let n = self.history.len();
        for &(d, i, k) in &ren.labels {
            let Some(step) = n.checked_sub(d).and_then(|j| self.history.get_mut(j)) else { continue };
            match (step.before.get_mut(i).and_then(|(_, l)| l.as_mut()), k) {
                (Some(Label::Person(p)), None) => *p = ren.old.clone(),
                (Some(Label::Not(v)), Some(k)) => {
                    if let Some(p) = v.get_mut(k) {
                        *p = ren.old.clone();
                    }
                }
                _ => {}
            }
        }
        for &(d, gi) in &ren.groups {
            if let Some(g) = n.checked_sub(d).and_then(|j| self.history.get_mut(j)).and_then(|s| s.snap.as_mut()).and_then(|(p, _)| p.get_mut(gi)) {
                g.name = Some(ren.old.clone());
            }
        }
        if self.deferred {
            let fis: Vec<(usize, Option<Label>)> =
                ren.merge.iter().flat_map(|m| m.faces.iter()).filter_map(|(id, l)| self.idx.get(id).map(|&fi| (fi, l.clone()))).collect();
            if let Some(cl) = self.cl.as_mut() {
                match (&ren.merge, &snap) {
                    (None, _) => cl.rename(&ren.new, &ren.old),
                    // zusammengeführt: die Einteilung von davor (beide Personen getrennt)
                    (Some(_), Some((prev, ids))) => cl.restore(prev, ids, &fis),
                    (Some(_), None) => cl.apply(&fis),
                }
            }
            self.reindex();
            if ren.merge.is_some() && snap.is_some() {
                self.pending_snap = snap;
            }
            self.dirty = true;
        } else {
            self.compute_from(db, false, if ren.merge.is_some() { snap } else { None })?;
        }
        Ok((faces as usize).max(1))
    }

    /// Geburtstag setzen oder entfernen (freiwillig). Danach neu gruppieren: vor der Geburt nie diese Person.
    pub fn set_birth(&mut self, db: &Db, name: &str, birth: Option<&str>) -> Result<()> {
        let b = birth.map(str::trim).filter(|s| !s.is_empty());
        if let Some(b) = b {
            if !valid_birth(b) {
                anyhow::bail!("Datum ungültig – bitte als TT.MM.JJJJ");
            }
        }
        let c = db.conn()?;
        c.execute("UPDATE person SET birth=?, updated=? WHERE name=?", params![b, db::now_ms(), name])?;
        crate::changes::person_birth(&c, name)?;
        drop(c);
        self.changed(db)
    }

    pub fn set_done(&mut self, db: &Db, name: &str, done: bool) -> Result<()> {
        let c = db.conn()?;
        c.execute("UPDATE person SET done=?, updated=? WHERE name=?", params![done as i64, db::now_ms(), name])?;
        crate::changes::person(&c, name)
    }

    /// Alle Namen und Ausschluesse entfernen (kann rueckgaengig gemacht werden)
    pub fn reset(&mut self, db: &Db) -> Result<usize> {
        let c = db.conn()?;
        let ids: Vec<i64> = c
            .prepare("SELECT face_id FROM face_label UNION SELECT face_id FROM face_reject")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        c.execute("UPDATE person SET done=0", [])?;
        drop(c);
        let changes: Vec<(i64, Option<Label>)> = ids.into_iter().map(|id| (id, None)).collect();
        self.set(db, &changes, true)
    }

    /// ganz neu rechnen und Auffaelligkeiten unter den bestaetigten Gesichtern liefern
    pub fn anomalies(&mut self, db: &Db) -> Result<Vec<VAnomaly>> {
        let cl = self.ensure(db)?;
        let vf = |fi: usize| Self::vface(cl, fi, false, f64::NAN);
        Ok(cl
            .anomalies()
            .into_iter()
            .map(|a| match a {
                cluster::Anomaly::Twice { f, name, others } => {
                    VAnomaly { kind: "twice", f: vf(f), name, others: others.into_iter().map(vf).collect(), alt: None, own: f64::NAN, alt_sim: f64::NAN }
                }
                cluster::Anomaly::Better { f, name, alt, own, alt_sim } => VAnomaly { kind: "better", f: vf(f), name, others: vec![], alt: Some(alt), own, alt_sim },
            })
            .collect())
    }

    /// Bestaetigte Gesichter merken (nur Merkmale), damit Personen auch spaeter und in neuen Ordnern erkannt werden
    pub fn learn(&mut self, db: &Db) -> Result<Vec<(String, usize)>> {
        self.ensure(db)?;
        let mut c = db.conn()?;
        let mut lib: HashMap<String, Vec<Vec<f32>>> = load_lib(&c)?.into_iter().collect();
        let out = self.cl.as_ref().unwrap().learn(&mut lib, LIB_MAX);
        let tx = c.transaction()?;
        for (n, _) in &out {
            let p = person_id(&tx, n)?;
            tx.execute("DELETE FROM person_lib WHERE person_id=?", [p])?;
            for v in &lib[n] {
                tx.execute("INSERT INTO person_lib(person_id, emb) VALUES(?,?)", params![p, emb_to_blob(v)])?;
            }
        }
        tx.commit()?;
        self.changed(db)?;
        Ok(out)
    }

    pub fn forget(&mut self, db: &Db) -> Result<()> {
        let c = db.conn()?;
        c.execute("DELETE FROM person_lib", [])?;
        cleanup(&c)?;
        drop(c);
        self.changed(db)
    }

    /// Naechste Frage fuer „Schnell zuordnen“: groesste offene Gruppe (unbenannt oder automatisch zugeordnete einer Person)
    pub fn quiz_next(&mut self, db: &Db, skipped: &HashSet<i64>) -> Result<Option<Question>> {
        let cl = self.ensure(db)?;
        let mut cands: Vec<(&'static str, &cluster::Group, Vec<&cluster::GFace>)> = Vec::new();
        for g in &cl.groups {
            if g.name.is_none() {
                cands.push(("group", g, g.faces.iter().collect()));
            } else {
                let auto: Vec<&cluster::GFace> = g.faces.iter().filter(|x| x.auto).collect();
                if !auto.is_empty() {
                    cands.push(("auto", g, auto));
                }
            }
        }
        let open_faces = cands.iter().map(|c| c.2.len()).sum();
        cands.retain(|c| c.2.iter().any(|x| !skipped.contains(&cl.faces[x.f].id)));
        cands.sort_by(|a, b| b.2.len().cmp(&a.2.len()));
        let Some((kind, g, all)) = cands.into_iter().next() else { return Ok(None) };
        let mut faces = all.clone();
        let s = |x: &cluster::GFace| if x.sim.is_finite() { x.sim } else { 1.0 };
        faces.sort_by(|a, b| s(b).partial_cmp(&s(a)).unwrap_or(std::cmp::Ordering::Equal));
        faces.truncate(QUIZ_TILES);
        let fis: Vec<usize> = faces.iter().map(|x| x.f).collect();
        let rep = if kind == "group" { cl.rep(g, &fis).unwrap_or(fis[0]) } else { fis[0] };
        let (mut sugg, mut others) = (None, vec![]);
        if kind == "auto" {
            sugg = g.name.clone();
        } else {
            // Vorschlag: im Schnitt aehnlichste bekannte Person, ohne Gesichter von Fotos, auf denen sie schon ist
            let mut avg: Vec<(String, f64)> = cl
                .known_names()
                .into_iter()
                .filter_map(|n| {
                    let ok: Vec<usize> = fis.iter().copied().filter(|&fi| !cl.taken(&n, fi)).collect();
                    if ok.len() * 2 <= fis.len() {
                        return None;
                    }
                    let s = ok.iter().map(|&fi| cl.score(fi, &n)).sum::<f64>() / ok.len() as f64;
                    Some((n, s))
                })
                .collect();
            avg.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            if let Some((n, s)) = avg.first() {
                if *s >= cl.min_sim - 0.12 {
                    sugg = Some(n.clone());
                }
            }
            others = avg.into_iter().map(|(n, _)| n).filter(|n| Some(n) != sugg.as_ref()).take(9).collect();
        }
        let blk = match (&sugg, kind) {
            (Some(n), "group") => fis.iter().copied().filter(|&fi| cl.taken(n, fi)).map(|fi| cl.faces[fi].id).collect(),
            _ => vec![],
        };
        Ok(Some(Question {
            kind,
            gid: g.id.clone(),
            name: g.name.clone(),
            faces: faces.iter().map(|x| Self::vface(cl, x.f, x.auto, x.sim)).collect(),
            rep: cl.faces[rep].id,
            more: all.len() - faces.len(),
            sugg,
            others,
            blk,
            open_faces,
        }))
    }

    /// Personen fuer ein einzelnes Gesicht, aehnlichste zuerst (ohne exclude und ohne Personen, die dort sicher nicht sind)
    pub fn candidates(&mut self, db: &Db, id: i64, exclude: Option<&str>) -> Result<Vec<String>> {
        self.ensure(db)?;
        let Some(&fi) = self.idx.get(&id) else { return Ok(vec![]) };
        let cl = self.cl.as_ref().unwrap();
        let mut v: Vec<(String, f64)> =
            cl.known_names().into_iter().filter(|n| Some(n.as_str()) != exclude && !cl.blocked(n, fi)).map(|n| { let s = cl.score(fi, &n); (n, s) }).collect();
        v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        Ok(v.into_iter().map(|x| x.0).collect())
    }

    /// Ist das Gesicht noch so zugeordnet (fuer „Auffaelligkeiten“, die sich inzwischen erledigt haben)?
    pub fn label_name(&mut self, db: &Db, id: i64) -> Result<Option<String>> {
        Ok(match label_of(&db.conn()?, id)? {
            Some(Label::Person(n)) => Some(n),
            _ => None,
        })
    }

    /// Fotos einer Gruppe (Person), Gesicht fuer Gesicht
    pub fn group_assets(&mut self, db: &Db, gid: &str) -> Result<Vec<i64>> {
        let cl = self.ensure(db)?;
        let mut seen = HashSet::new();
        Ok(cl.groups.iter().find(|g| g.id == gid).map(|g| g.faces.iter().map(|x| cl.faces[x.f].item).filter(|a| seen.insert(*a)).collect()).unwrap_or_default())
    }

    /// Namen der Personen mit Anzahl Fotos, meiste zuerst (fuer Filter)
    pub fn names(&mut self, db: &Db) -> Result<Vec<(String, usize)>> {
        let cl = self.ensure(db)?;
        let mut v: Vec<(String, usize)> = cl.groups.iter().filter_map(|g| g.name.clone().map(|n| (n, g.photos))).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        Ok(v)
    }

    /// Personen je Foto (benannte Gruppen, auch automatisch zugeordnet) – fuer Alben-Kategorien und Suche
    pub fn by_item(&mut self, db: &Db) -> Result<HashMap<i64, Vec<String>>> {
        Ok(self.ensure(db)?.by_item())
    }

    /// Gesichter eines Fotos mit Namen (fuer Rahmen in der Bildansicht)
    pub fn faces_of(&mut self, db: &Db, asset: i64) -> Result<Vec<AFace>> {
        self.ensure(db)?;
        let c = db.conn()?;
        let mut s = c.prepare("SELECT f.id, f.x, f.y, f.w, f.h, l.state FROM face f LEFT JOIN face_label l ON l.face_id=f.id WHERE f.asset_id=? ORDER BY f.idx")?;
        let cl = self.cl.as_ref().unwrap();
        let v = s
            .query_map([asset], |r| {
                let id: i64 = r.get(0)?;
                let (name, auto) = match self.at.get(&id) {
                    Some(&(gi, auto)) => (cl.groups[gi].name.clone(), auto),
                    None => (None, false),
                };
                Ok(AFace { id, x: r.get(1)?, y: r.get(2)?, w: r.get(3)?, h: r.get(4)?, name, auto, state: r.get(5)? })
            })?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Fotos, auf denen bestaetigte Gesichter einer Person dieselbe Person schon haben (Rueckfrage vor dem Zuordnen)
    pub fn clash(&mut self, db: &Db, ids: &[i64], name: &str) -> Result<Vec<i64>> {
        let c = db.conn()?;
        let own: HashSet<i64> = ids.iter().copied().collect();
        let mut has: HashSet<i64> = HashSet::new();
        let mut s = c.prepare("SELECT l.face_id, f.asset_id FROM face_label l JOIN person p ON p.id=l.person_id JOIN face f ON f.id=l.face_id WHERE p.name=? AND l.state='confirmed'")?;
        for r in s.query_map([name], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
            let (fid, a) = r?;
            if !own.contains(&fid) {
                has.insert(a);
            }
        }
        let mut out = Vec::new();
        let mut q = c.prepare_cached("SELECT asset_id FROM face WHERE id=?")?;
        for &id in ids {
            let Some(a): Option<i64> = q.query_row([id], |r| r.get(0)).optional()? else { continue };
            if !has.insert(a) {
                out.push(id);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// drei deutlich verschiedene Personen (je 4 Gesichter auf eigenen Fotos)
    fn faces() -> Vec<CFace> {
        let mut v = Vec::new();
        for p in 0..3usize {
            for k in 0..4usize {
                let mut d = vec![0f32; 128];
                d[p * 10] = 1.0;
                d[p * 10 + 1 + k] = 0.15;
                let id = (p * 10 + k) as i64 + 1;
                v.push(CFace { id, item: id, t: 1.7e12 + id as f64 * 864e5, d, q: Some(0.9) });
            }
        }
        v
    }
    fn run(labels: HashMap<i64, Label>, before: Option<&Clustering>) -> Clustering {
        let prev = before.map(|b| b.prev());
        let mut cl = cluster::cluster(faces(), labels, &Params { regroup: true, ..Params::classic(0.5, None, 12.0, prev.as_deref()) });
        stable_ids(&mut cl, &before.map(ids_of).unwrap_or_default());
        cl
    }
    /// Kind (Geburtstag bekannt) und Erwachsener: 4 bestaetigte Gesichter 2024, dazu offene Gesichter anderer Zeiten
    #[test]
    fn birthday_rules() {
        const Y: f64 = 365.25 * 864e5;
        let t2024 = 1.704e12; // Anfang 2024
        let mk = |id: i64, p: usize, k: usize, t: f64| {
            let mut d = vec![0f32; 128];
            d[p * 10] = 1.0;
            d[p * 10 + 1 + (k % 8)] = 0.2;
            CFace { id, item: id, t, d, q: Some(0.9) }
        };
        // ein offenes Gesicht (id, Person, Zeit) zu den bestaetigten dazu: (Name der Gruppe, Vorschlag)
        let births: HashMap<String, f64> = [("Kind".to_string(), t2024 - 864e5)].into();
        let run = |open: (i64, usize, f64)| {
            let mut faces = Vec::new();
            let mut labels = HashMap::new();
            for k in 0..4 {
                faces.push(mk(1 + k as i64, 0, k, t2024 + k as f64 * 864e5)); // Kind
                labels.insert(1 + k as i64, Label::Person("Kind".into()));
                faces.push(mk(11 + k as i64, 1, k, t2024 + k as f64 * 864e5)); // Erwachsener
                labels.insert(11 + k as i64, Label::Person("Erw".into()));
            }
            faces.push(mk(open.0, open.1, 5, open.2));
            faces.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap());
            let cfg = Cfg { threshold: 0.5, months: 12.0, use_lib: false };
            let cl = cluster::cluster(faces, labels, &app_params(&cfg, None, None, &births));
            let g = cl.groups.iter().find(|g| g.faces.iter().any(|x| cl.faces[x.f].id == open.0)).unwrap();
            (g.name.clone(), g.suggest.as_ref().map(|s| s.0.clone()))
        };
        // vor der Geburt: nie das Kind, auch kein Vorschlag
        assert_eq!(run((5, 0, t2024 - 0.5 * Y)), (None, None));
        // Kind 3 Jahre spaeter: Zeitfenster streng -> nicht automatisch, aber Vorschlag
        assert_eq!(run((6, 0, t2024 + 3.0 * Y)), (None, Some("Kind".into())));
        // Kind im selben Jahr: automatisch
        assert_eq!(run((7, 0, t2024 + 0.3 * Y)).0.as_deref(), Some("Kind"));
        // Erwachsener ohne Geburtstag: Zeitfenster weich -> sehr aehnlich = automatisch, auch 3 Jahre spaeter
        assert_eq!(run((15, 1, t2024 + 3.0 * Y)).0.as_deref(), Some("Erw"));
    }

    fn id_with(cl: &Clustering, face: i64) -> String {
        cl.groups.iter().find(|g| g.faces.iter().any(|x| cl.faces[x.f].id == face)).unwrap().id.clone()
    }

    #[test]
    fn group_ids_stay_after_assigning_another_group() {
        let a = run(HashMap::new(), None);
        assert_eq!(a.groups.iter().filter(|g| g.name.is_none()).count(), 3);
        let (g1, g3) = (id_with(&a, 1), id_with(&a, 21));
        assert!(g1.starts_with("u:") && g3.starts_with("u:"));
        // die mittlere Gruppe bekommt einen Namen: die anderen behalten ihre Kennung
        let names: HashMap<i64, Label> = (11..15).map(|id| (id, Label::Person("P2".into()))).collect();
        let b = run(names.clone(), Some(&a));
        assert_eq!((id_with(&b, 1), id_with(&b, 21)), (g1.clone(), g3.clone()));
        assert_eq!(id_with(&b, 11), "n:P2");
        // ein Gesicht mit ✕ entfernen (auch das kleinste): die Gruppe bleibt dieselbe
        let mut names2 = names;
        names2.insert(1, Label::None);
        let c = run(names2, Some(&b));
        assert_eq!(id_with(&c, 2), g1);
        // ganz neu gerechnet (ohne Vorlauf) und doch dieselben Gesichter: gleiche Kennung
        let d = run(HashMap::new(), None);
        assert_eq!(id_with(&d, 1), g1);
    }

    /// 1.2.8: Zuordnungen sofort in der bisherigen Einteilung (ohne neu zu rechnen)
    #[test]
    fn apply_shows_changes_at_once() {
        let mut a = run(HashMap::new(), None);
        let fi = |cl: &Clustering, id: i64| cl.faces.iter().position(|f| f.id == id).unwrap();
        let name_of = |cl: &Clustering, id: i64| cl.groups.iter().find(|g| g.faces.iter().any(|x| cl.faces[x.f].id == id)).and_then(|g| g.name.clone());
        // Gruppe benennen
        let ch: Vec<_> = (11..15).map(|id| (fi(&a, id), Some(Label::Person("P2".into())))).collect();
        a.apply(&ch);
        assert_eq!(name_of(&a, 12).as_deref(), Some("P2"));
        assert_eq!(id_with(&a, 11), "n:P2");
        // zwei Gruppen zusammenführen: eine andere Gruppe derselben Person geben
        let ch: Vec<_> = (1..5).map(|id| (fi(&a, id), Some(Label::Person("P2".into())))).collect();
        a.apply(&ch);
        let g = a.groups.iter().find(|g| g.name.as_deref() == Some("P2")).unwrap();
        assert_eq!((g.faces.len(), g.photos), (8, 8));
        assert_eq!(a.groups.iter().filter(|g| g.name.as_deref() == Some("P2")).count(), 1);
        // ignorieren, „keine Person“, rückgängig (Label weg)
        let (i0, f21, f22) = (a.ignored, fi(&a, 21), fi(&a, 22));
        a.apply(&[(f21, Some(Label::Ignore)), (f22, Some(Label::None))]);
        assert_eq!(a.ignored, i0 + 1);
        assert!(name_of(&a, 21).is_none() && !a.unassigned.contains(&f21));
        assert!(a.unassigned.contains(&f22));
        a.apply(&[(f21, None)]);
        assert_eq!(a.ignored, i0);
        assert!(a.unassigned.contains(&f21));
        // der nächste Lauf mit denselben Namen kommt zum selben Ergebnis für die Benannten
        let labels: HashMap<i64, Label> = (1..5).chain(11..15).map(|id| (id, Label::Person("P2".into()))).collect();
        let b = run(labels, Some(&a));
        assert_eq!(b.groups.iter().find(|g| g.name.as_deref() == Some("P2")).unwrap().faces.len(), 8);
    }

    /// 1.2.8: Rückgängig zeigt sofort die Einteilung von davor (Gruppe ohne Namen, mit ihrer alten Kennung)
    #[test]
    fn restore_undoes_naming_at_once() {
        let mut a = run(HashMap::new(), None);
        let (snap, ids) = (a.prev(), ids_of(&a));
        let g2 = id_with(&a, 11);
        let n = a.groups.len();
        let fi = |cl: &Clustering, id: i64| cl.faces.iter().position(|f| f.id == id).unwrap();
        let ch: Vec<_> = (11..15).map(|id| (fi(&a, id), Some(Label::Person("P2".into())))).collect();
        a.apply(&ch);
        assert_eq!(id_with(&a, 11), "n:P2");
        let back: Vec<_> = (11..15).map(|id| (fi(&a, id), None)).collect();
        a.restore(&snap, &ids, &back);
        assert_eq!(id_with(&a, 11), g2);
        assert!(a.groups.iter().all(|g| g.name.is_none()));
        assert_eq!(a.groups.len(), n);
        assert_eq!(a.groups.iter().map(|g| g.faces.len()).sum::<usize>(), 12);
    }

    /// 1.2.9: Umbenennen ist ein eigener Rückgängig-Schritt – auch Zusammenführen wird wieder getrennt, sofort
    /// sichtbar (deferred) und ebenso mit Neurechnen
    #[test]
    fn rename_is_own_undo_step() {
        for deferred in [false, true] {
            let dir = std::env::temp_dir().join(format!("uf-people-ren-{}-{deferred}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let db = Db::open(&dir.join("t.db")).unwrap();
            let c = db.conn().unwrap();
            let mut f = vec![];
            c.execute("INSERT INTO root(id, path, area, added) VALUES(1, '/fotos', 'photos', 0)", []).unwrap();
            for i in 0..4 {
                c.execute("INSERT INTO asset(hash, size, kind, taken_at, day, created, updated) VALUES(?1, 1, 'photo', 1700000000000, 20231114, 0, 0)", [format!("h{i}")]).unwrap();
                let a = c.last_insert_rowid();
                c.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(?, 1, ?, '', 1, 0)", rusqlite::params![a, format!("{i}.jpg")]).unwrap();
                c.execute("INSERT INTO face(asset_id, idx, emb, model_ver) VALUES(?, 0, x'00', 1)", [a]).unwrap();
                f.push(c.last_insert_rowid());
            }
            drop(c);
            let mut p = People { deferred, ..Default::default() };
            let names = |p: &mut People| {
                let mut v: Vec<(String, usize)> = p.view(&db).unwrap().groups.into_iter().filter_map(|g| g.name.map(|n| (n, g.faces.len()))).collect();
                v.sort();
                v
            };
            let person = |n: &str| db.conn().unwrap().query_row("SELECT COUNT(*) FROM person WHERE name=?", [n], |r| r.get::<_, i64>(0)).unwrap();
            let pa = Some(Label::Person("A".into()));
            let pb = Some(Label::Person("B".into()));
            // wie in der App: die Ansicht ist schon offen (Einteilung da), bevor benannt wird
            assert!(names(&mut p).is_empty());
            if deferred {
                // 1.2.10: der erste Lauf kommt aus dem Hintergrund (PeopleCell), bis dahin ein leerer Platzhalter
                assert!(p.busy() && !p.ready());
                let d = super::run(&db, p.job()).unwrap();
                p.install(d);
                assert!(p.ready());
            }
            p.set(&db, &[(f[0], pa.clone()), (f[1], pa.clone())], true).unwrap();
            p.set(&db, &[(f[2], pb.clone()), (f[3], pb.clone())], true).unwrap();
            assert_eq!(names(&mut p), vec![("A".into(), 2), ("B".into(), 2)]);
            // einfach umbenennen und zurück
            p.rename(&db, "A", "C").unwrap();
            assert_eq!(names(&mut p), vec![("B".into(), 2), ("C".into(), 2)]);
            assert_eq!(p.undo(&db).unwrap(), 2);
            assert_eq!(names(&mut p), vec![("A".into(), 2), ("B".into(), 2)], "deferred={deferred}");
            assert_eq!((person("A"), person("C")), (1, 0));
            // zusammenführen (B gibt es schon) und wieder trennen
            p.rename(&db, "A", "B").unwrap();
            assert_eq!(names(&mut p), vec![("B".into(), 4)]);
            assert_eq!(person("A"), 0);
            assert_eq!(p.undo(&db).unwrap(), 2);
            assert_eq!(names(&mut p), vec![("A".into(), 2), ("B".into(), 2)], "deferred={deferred}");
            assert_eq!(person("A"), 1);
            // die älteren Schritte gelten wieder für A: erst B, dann A zurück
            p.undo(&db).unwrap();
            assert_eq!(names(&mut p), vec![("A".into(), 2)]);
            p.undo(&db).unwrap();
            assert!(names(&mut p).is_empty());
            assert_eq!(p.undo(&db).unwrap(), 0);
            // Umbenennen nach dem Zusammenführen: Rückgängig nimmt nur das Umbenennen zurück
            p.set(&db, &[(f[0], pa.clone())], true).unwrap();
            p.set(&db, &[(f[2], pb.clone())], true).unwrap();
            p.rename(&db, "A", "B").unwrap();
            p.rename(&db, "B", "D").unwrap();
            assert_eq!(names(&mut p), vec![("D".into(), 2)]);
            p.undo(&db).unwrap();
            assert_eq!(names(&mut p), vec![("B".into(), 2)]);
            p.undo(&db).unwrap();
            assert_eq!(names(&mut p), vec![("A".into(), 1), ("B".into(), 1)]);
            // 1.2.10: gespeicherte Einteilung nach dem Neustart sofort da
            p.saved().unwrap().write(&db).unwrap();
            let mut q = People { deferred: true, ..Default::default() };
            q.install(load_saved(&db).unwrap().unwrap());
            assert!(q.ready());
            assert_eq!(names(&mut q), names(&mut p));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }}
