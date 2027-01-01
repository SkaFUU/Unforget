// Personen: Gesichter aus der Datenbank gruppieren (cluster.rs), Namen speichern, Rueckgaengig, Personen merken,
// Fragen zu unsicheren Gesichtern. Die Rechnung selbst ist dieselbe wie in Sort My Pictures; hier nur Laden/Speichern und
// kompakte Ansichten fuer die Oberflaeche.
//
// Namen in der Oberflaeche (wie frueher): "Name" | "#none" (nicht zugeordnet) | "#ignore" (fremd / kein Gesicht)
// | "!Name" (offen, aber sicher nicht diese Person) | null (Zuordnung entfernen).
use crate::changes::Change;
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
/// Fragen: hoechstens so viele unsichere Gesichter einer Person auf einmal
const ASK_FACES: usize = 12;
/// „Wer ist das?“ erst ab so vielen Fotos – einzelne Fremde im Hintergrund werden nie gefragt
const ASK_PHOTOS: usize = 3;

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

fn load_asked(c: &Connection) -> Result<HashSet<i64>> {
    Ok(c.prepare("SELECT face_id FROM face_asked")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)
}

/// Antwort: so viele waren noch nicht gemerkt
fn mark_asked(c: &Connection, ids: &[i64]) -> Result<usize> {
    let mut n = 0;
    let mut s = c.prepare_cached("INSERT OR IGNORE INTO face_asked(face_id, at) SELECT id, ?2 FROM face WHERE id=?1")?;
    for id in ids {
        n += s.execute((id, db::now_ms()))?;
    }
    Ok(n)
}

/// Merkmale zum Vergleichen auf Gleichheit
fn key(d: &[f32]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for x in d {
        x.to_bits().hash(&mut h);
    }
    h.finish()
}

/// Personen von selbst merken: je Person bis zu LIB_MAX moeglichst verschiedene bestaetigte Gesichter, damit sie auch
/// erkannt wird, wenn ihre Fotos nicht mehr da sind. Nur bestaetigte – automatisch zugeordnete lernen nie mit, sonst
/// wuerde aus einem Fehler Wissen. Gemerktes, dessen Gesicht noch da ist, aber nicht (mehr) dieser Person gehoert,
/// faellt weg (A4.3).
/// Rueckgabe: Gemerktes ohne vorhandenes Gesicht – nur das braucht die Gruppierung zusaetzlich, vorhandene
/// bestaetigte Gesichter kennt sie selbst (mit Datum).
fn learn(db: &Db, faces: &[CFace], labels: &HashMap<i64, Label>, lib: Vec<(String, Vec<Vec<f32>>)>) -> Vec<(String, Vec<Vec<f32>>)> {
    let here: HashSet<u64> = faces.iter().filter(|f| !f.d.is_empty()).map(|f| key(&f.d)).collect();
    let old: HashMap<String, HashSet<u64>> = lib.iter().map(|(n, v)| (n.clone(), v.iter().map(|d| key(d)).collect())).collect();
    let gone: Vec<(String, Vec<Vec<f32>>)> =
        lib.into_iter().map(|(n, v)| (n, v.into_iter().filter(|d| !here.contains(&key(d))).collect::<Vec<_>>())).filter(|(_, v)| !v.is_empty()).collect();
    let mut pool: HashMap<&str, std::collections::BTreeMap<u64, &Vec<f32>>> = old.keys().map(|n| (n.as_str(), Default::default())).collect();
    for f in faces.iter().filter(|f| !f.d.is_empty() && f.q.unwrap_or(1.0) >= 0.3) {
        if let Some(Label::Person(n)) = labels.get(&f.id) {
            pool.entry(n).or_default().insert(key(&f.d), &f.d);
        }
    }
    for (n, v) in &gone {
        let p = pool.entry(n).or_default();
        for d in v {
            p.insert(key(d), d);
        }
    }
    let mut todo: Vec<(&str, Vec<Vec<f32>>)> = Vec::new();
    for (n, p) in pool {
        let new = cluster::diverse(p.into_values().cloned().collect(), LIB_MAX);
        let keys: HashSet<u64> = new.iter().map(|d| key(d)).collect();
        if old.get(n).map_or(!keys.is_empty(), |o| *o != keys) {
            todo.push((n, new));
        }
    }
    if !todo.is_empty() {
        let save = || -> Result<()> {
            let mut c = db.conn()?;
            let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            for (n, v) in &todo {
                // inzwischen umbenannt oder geloescht: der naechste Lauf merkt sie unter dem richtigen Namen
                let Some(p): Option<i64> = tx.query_row("SELECT id FROM person WHERE name=?", [n], |r| r.get(0)).optional()? else { continue };
                tx.execute("DELETE FROM person_lib WHERE person_id=?", [p])?;
                for d in v {
                    tx.execute("INSERT INTO person_lib(person_id, emb) VALUES(?,?)", params![p, emb_to_blob(d)])?;
                }
            }
            cleanup(&tx)?;
            tx.commit()?;
            Ok(())
        };
        // die Einteilung haengt nicht daran, der naechste Lauf versucht es wieder
        if let Err(e) = save() {
            crate::uflog!("fehler", "Personen merken: {e}");
        }
    }
    gone
}

pub(crate) fn person_id(c: &Connection, name: &str) -> Result<i64> {
    if let Some(id) = c.query_row("SELECT id FROM person WHERE name=?", [name], |r| r.get(0)).optional()? {
        return Ok(id);
    }
    c.execute("INSERT INTO person(name, updated) VALUES(?, ?)", params![name, db::now_ms()])?;
    Ok(c.last_insert_rowid())
}

/// Zuordnung von Hand: speichern und als eigene Aenderung festhalten. false = danach ist nichts anders als vorher
pub(crate) fn write_label(c: &Connection, id: i64, l: Option<&Label>) -> Result<bool> {
    // der Abgleich kann ein Platzhalter-Gesicht inzwischen entfernt haben (Handy): Rueckgaengig laesst es aus
    if !c.prepare_cached("SELECT 1 FROM face WHERE id=?")?.exists([id])? {
        return Ok(false);
    }
    let was = label_of(c, id)?;
    put_label(c, id, l)?;
    crate::changes::face(c, id)?;
    Ok(was.as_ref() != l)
}

/// Nur speichern: Zuordnungen anderer Geraete stehen mit deren Zeit im Protokoll (sync.rs), nie als eigene Aenderung
pub(crate) fn put_label(c: &Connection, id: i64, l: Option<&Label>) -> Result<()> {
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
    Ok(())
}

/// Personen ohne Gesichter, Ausschluesse und gemerkte Merkmale entfernen
pub(crate) fn cleanup(c: &Connection) -> Result<()> {
    c.execute(
        "DELETE FROM person WHERE NOT EXISTS(SELECT 1 FROM face_label l WHERE l.person_id=person.id)
           AND NOT EXISTS(SELECT 1 FROM face_reject r WHERE r.person_id=person.id)
           AND NOT EXISTS(SELECT 1 FROM person_lib b WHERE b.person_id=person.id)
           AND NOT EXISTS(SELECT 1 FROM face_auto u WHERE u.person_id=person.id)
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
    /// automatisch zugeordnet, aber unsicher
    pub ask: bool,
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
    /// offene Fragen (quiz_next; None = dieses Konto wird nicht gefragt) und mit „Weiß nicht“ beantwortete Gesichter
    pub questions: Option<usize>,
    pub asked: usize,
    /// Fotos, deren Gesichter noch nicht erkannt sind
    pub pending: i64,
    pub can_undo: bool,
    pub ms: f64,
    /// 1.2.10: im Hintergrund wird sortiert (Hinweis); loading: noch gar keine Einteilung (Start)
    pub busy: bool,
    pub loading: bool,
}

#[derive(Serialize)]
pub struct Question {
    /// check = unsichere Gesichter einer Person, odd = bestaetigtes Gesicht passt nicht, sugg = unbenannte Gruppe mit
    /// gutem Vorschlag, group = Unbekannte auf mehreren Fotos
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
    /// odd: Person, zu der das Gesicht besser passt
    pub alt: Option<String>,
    /// odd: weitere Gesichter derselben Person auf demselben Foto
    pub twice: Vec<VFace>,
    /// offene Fragen, diese mitgezaehlt
    pub open: usize,
}

/// Eine Frage, noch ohne die Angaben fuer die Oberflaeche
struct Ask<'a> {
    kind: &'static str,
    g: &'a cluster::Group,
    /// Plaetze in Clustering::faces
    fis: Vec<usize>,
    odd: Option<&'a cluster::Anomaly>,
}

#[derive(Serialize)]
pub struct AFace {
    pub id: i64,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub name: Option<String>,
    /// automatisch zugeordnet, sonst bestaetigt
    pub auto: bool,
    /// automatisch zugeordnet, aber unsicher
    pub ask: bool,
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

/// Gruppe, automatisch, unsicher
type At = (usize, bool, bool);

#[derive(Default)]
pub struct People {
    pub cl: Option<Clustering>,
    sig: String,
    idx: HashMap<i64, usize>,
    /// Gesicht -> (Gruppe, automatisch, unsicher)
    at: HashMap<i64, At>,
    /// Auffaelligkeiten unter den bestaetigten Gesichtern, im Lauf gerechnet (gilt zu cl.faces)
    odd: Vec<cluster::Anomaly>,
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
/// A5.5: je Konto hoechstens so viel Wartendes (Tabelle member_wait, merge_member)
const WAITING: usize = 5000;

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
    // Auffaelligkeiten rechnet erst der Lauf, der gleich danach kommt
    Ok(Some(Done { cl, sig: s.sig, idx, at, odd: vec![], ms: t0.elapsed().as_secs_f64() * 1000.0, pending }))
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

/// Nachschlagetabellen: Gesicht → Platz in faces, Gesicht → (Gruppe, automatisch, unsicher)
fn lookup(cl: &Clustering) -> (HashMap<i64, usize>, HashMap<i64, At>) {
    (cl.faces.iter().enumerate().map(|(i, f)| (f.id, i)).collect(), at_of(cl))
}
fn at_of(cl: &Clustering) -> HashMap<i64, At> {
    let mut at = HashMap::new();
    for (gi, g) in cl.groups.iter().enumerate() {
        for x in &g.faces {
            at.insert(cl.faces[x.f].id, (gi, x.auto, x.ask));
        }
    }
    at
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
    at: HashMap<i64, At>,
    odd: Vec<cluster::Anomaly>,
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
    let mut labels = load_labels(&c)?;
    let auto = crate::autosync::load(&c)?;
    let lib = if cfg.use_lib { Some(load_lib(&c)?) } else { None };
    let sig = format!("{}|{}|{}", cfg.threshold, cfg.months, cfg.use_lib);
    let prev = if job.snap || (!job.fresh && sig == job.sig) { job.prev } else { None };
    let births = load_births(&c)?;
    let pending = count_pending(&c)?;
    drop(c);
    let lib = lib.map(|l| learn(db, &faces, &labels, l));
    // A4.18 (Handy): vom PC automatisch Zugeordnetes wie benannt gruppieren; die eigene Zuordnung geht vor (A4.3)
    let mut own = vec![];
    for (id, name) in auto {
        let free = match labels.get(&id) {
            None => true,
            Some(Label::Not(v)) => !v.contains(&name),
            _ => false,
        };
        if free {
            own.push((id, labels.insert(id, Label::Person(name))));
        }
    }
    let mut cl = cluster::cluster(faces, labels, &app_params(&cfg, lib.as_deref(), prev.as_deref(), &births));
    cl.mark_auto(own);
    stable_ids(&mut cl, &job.old_ids);
    let (idx, at) = lookup(&cl);
    let odd = cl.anomalies();
    Ok(Done { cl, sig, idx, at, odd, ms: t0.elapsed().as_secs_f64() * 1000.0, pending })
}

/// Ein Schritt fuer Rueckgaengig: alte Zuordnungen und (fuer die letzten Schritte) die Einteilung davor,
/// damit eine zurueckgeholte Gruppe wieder genau so und mit ihrer Kennung erscheint
struct Step {
    before: Vec<(i64, Option<Label>)>,
    snap: Option<(Vec<PrevGroup>, HashMap<i64, String>)>,
    /// 1.2.9: Umbenennen ist ein eigener Schritt
    ren: Option<Ren>,
    /// in diesem Schritt als gefragt gemerkte Gesichter („Weiß nicht“ oder einzeln bestaetigt)
    asked: Vec<i64>,
    /// „Alle Namen löschen“: dabei vergessene
    unasked: Vec<i64>,
    /// „Alle Namen löschen“: Angaben der Personen davor (Name, fertig, ausgeblendet, Titelbild)
    marks: Vec<(String, bool, bool, Option<i64>)>,
}

/// Aenderungen eines Mitglieds uebernehmen (Handy, Umzug; davor nas::changes_in, das Fotos und Gesichter prueft).
/// A5.5 gilt auch hier. seen: Personen, die es ueber automatische Zuordnungen sieht (People::member_groups). „Fertig“ und Geburtstag einer Person, die
/// es (noch) nicht sieht, warten: Im Protokoll stehen sie oft vor dem Gesicht, das die Person erst sichtbar macht, beim
/// Umzug auch in einem frueheren Stueck. Umbenennen wartet nicht – spaeter meinte der alte Name jemand anderen.
/// Ohne Sperre der Personen und in einer Transaktion, damit Suche und Ansichten der anderen nicht stehen. Wartendes
/// steht in member_wait und wird in derselben Transaktion gelesen und geschrieben: Neustart und zwei Abgleiche des
/// Kontos zugleich verlieren nichts.
/// side: was das Geraet vom Protokoll hier schon hat. Antwort: Ergebnis, uebernommene Liste
pub fn merge_member(db: &Db, s: &crate::nas::Scope, side: &crate::sync::Side, mut seen: HashSet<String>, list: Vec<Change>) -> Result<(crate::sync::Merged, Vec<Change>)> {
    /// Wartendes merken, die neuere Angabe gewinnt
    fn wait(waiting: &mut Vec<Change>, ch: Change) {
        if let Some(i) = waiting.iter().position(|w| (&w.kind, &w.key) == (&ch.kind, &ch.key)) {
            if (waiting[i].at, &waiting[i].device) > (ch.at, &ch.device) {
                return;
            }
            waiting.remove(i);
        }
        waiting.push(ch);
    }
    /// Wartendes uebernehmen, dessen Person jetzt sichtbar ist
    fn flush(tx: &Connection, side: &crate::sync::Side, seen: &HashSet<String>, waiting: &mut Vec<Change>, m: &mut crate::sync::Merged, out: &mut Vec<Change>) -> Result<()> {
        let (now, later): (Vec<Change>, Vec<Change>) = std::mem::take(waiting).into_iter().partition(|w| seen.contains(&w.key));
        *waiting = later;
        for ch in now {
            crate::sync::merge_one(tx, &ch, side, m)?;
            out.push(ch);
        }
        Ok(())
    }
    let mut c = db.conn()?;
    let vis = s.visible_ids(&c)?;
    let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let before: Vec<Change> = tx
        .prepare("SELECT at, device, kind, key, value FROM member_wait WHERE account=? ORDER BY id")?
        .query_map([s.account], |r| {
            Ok(Change { seq: 0, at: r.get(0)?, device: r.get(1)?, kind: r.get(2)?, key: r.get(3)?, value: r.get::<_, Option<String>>(4)?.and_then(|v| serde_json::from_str(&v).ok()) })
        })?
        .collect::<Result<_, _>>()?;
    let mut waiting = before.clone();
    // benannt auf einem sichtbaren Foto
    {
        let mut st = tx.prepare("SELECT f.asset_id, p.name FROM face_label l JOIN person p ON p.id=l.person_id JOIN face f ON f.id=l.face_id WHERE l.state='confirmed'")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            if vis.contains(&r.get::<_, i64>(0)?) {
                seen.insert(r.get(1)?);
            }
        }
    }
    let mut m = crate::sync::Merged::default();
    let mut out = Vec::with_capacity(list.len());
    // hier inzwischen umbenannt: nur bei Personen, die das Mitglied sieht – sonst meint es mit dem Namen jemand anderen
    let first = seen.clone();
    for ch in list {
        let Some(ch) = side.today(ch, |n| first.contains(n)) else {
            m.kept += 1;
            continue;
        };
        match ch.kind.as_str() {
            "person" | "person_birth" if !seen.contains(&ch.key) => {
                wait(&mut waiting, Change { seq: 0, ..ch });
                continue;
            }
            "person_rename" => {
                flush(&tx, side, &seen, &mut waiting, &mut m, &mut out)?;
                let Some(new) = ch.value.as_ref().and_then(Value::as_str).map(str::to_string) else { continue };
                if !seen.contains(&ch.key) {
                    // beim Mitglied heisst die Person jetzt so: was zu ihr wartet, auch
                    let (its, rest): (Vec<Change>, Vec<Change>) = std::mem::take(&mut waiting).into_iter().partition(|w| w.key == ch.key);
                    waiting = rest;
                    for w in its {
                        wait(&mut waiting, Change { key: new.clone(), ..w });
                    }
                    continue;
                }
                let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM person WHERE name=?)", [&new], |r| r.get(0))?;
                if exists && !seen.contains(&new) {
                    continue;
                }
                crate::sync::merge_one(&tx, &ch, side, &mut m)?;
                let left: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM person WHERE name=?)", [&ch.key], |r| r.get(0))?;
                if !left {
                    seen.remove(&ch.key);
                    seen.insert(new);
                }
            }
            "face" => {
                crate::sync::merge_one(&tx, &ch, side, &mut m)?;
                let name = ch.value.as_ref().and_then(|v| v.get("person")).and_then(Value::as_str);
                if let (Some(n), Some((hash, idx))) = (name.filter(|n| !seen.contains(*n)), ch.key.rsplit_once('#')) {
                    // wirklich so benannt (Gesicht gibt es hier, keine neuere eigene Zuordnung)?
                    let named: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM asset a JOIN face f ON f.asset_id=a.id JOIN face_label l ON l.face_id=f.id JOIN person p ON p.id=l.person_id
                         WHERE a.hash=? AND f.idx=? AND l.state='confirmed' AND p.name=?)",
                        params![hash, idx.parse::<i64>().unwrap_or(-1), n],
                        |r| r.get(0),
                    )?;
                    if named {
                        seen.insert(n.to_string());
                    }
                }
            }
            _ => crate::sync::merge_one(&tx, &ch, side, &mut m)?,
        }
        out.push(ch);
    }
    flush(&tx, side, &seen, &mut waiting, &mut m, &mut out)?;
    // hoechstens WAITING, die neuesten
    waiting.drain(..waiting.len().saturating_sub(WAITING));
    if waiting != before {
        tx.execute("DELETE FROM member_wait WHERE account=?", [s.account])?;
        let mut st = tx.prepare("INSERT INTO member_wait(account, at, device, kind, key, value) VALUES(?,?,?,?,?,?)")?;
        for w in &waiting {
            st.execute(params![s.account, w.at, w.device, w.kind, w.key, w.value.as_ref().map(|v| v.to_string())])?;
        }
    }
    crate::share::refresh_area(&tx)?;
    tx.commit()?;
    Ok((m, out))
}

/// Was „Alle Namen löschen“ entfernt hat: Zuordnungen, übersprungene Fragen, „Fertig“ (alles mit Rückgängig)
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Reset {
    pub n: usize,
    pub asked: usize,
    pub done: usize,
}

/// Umbenennen old → new, zum Zurücknehmen
struct Ren {
    old: String,
    new: String,
    /// new gab es schon: beide wurden zusammengeführt (zum Trennen nötig)
    merge: Option<Merge>,
    /// old hatte Gesichter (von Hand oder automatisch); sonst nur Gelerntes, Ausschluesse oder Geburtstag
    faces: bool,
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
    /// automatisch old zugeordnet (Handy, A4.18)
    auto: Vec<i64>,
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
    crate::autosync::stale(tx, oid)?;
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
            let auto: Vec<i64> = tx.prepare("SELECT face_id FROM face_auto WHERE person_id=?")?.query_map([oid], |r| r.get(0))?.collect::<Result<_, _>>()?;
            tx.execute("UPDATE face_auto SET person_id=? WHERE person_id=?", (nid, oid))?;
            let (old_done, old_hidden, old_cover, old_birth): (bool, bool, Option<i64>, Option<String>) =
                tx.query_row("SELECT done, hidden, cover, birth FROM person WHERE id=?", [oid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            let (new_done, new_birth): (bool, Option<String>) = tx.query_row("SELECT done, birth FROM person WHERE id=?", [nid], |r| Ok((r.get(0)?, r.get(1)?)))?;
            tx.execute("UPDATE face_label SET person_id=? WHERE person_id=?", (nid, oid))?;
            tx.execute("INSERT OR IGNORE INTO face_reject(face_id, person_id) SELECT face_id, ? FROM face_reject WHERE person_id=?", (nid, oid))?;
            tx.execute("UPDATE person_lib SET person_id=? WHERE person_id=?", (nid, oid))?;
            tx.execute("UPDATE person SET done=MAX(done, (SELECT done FROM person WHERE id=?)) WHERE id=?", (oid, nid))?;
            tx.execute("UPDATE person SET birth=COALESCE(birth, (SELECT birth FROM person WHERE id=?)) WHERE id=?", (oid, nid))?;
            tx.execute("DELETE FROM person WHERE id=?", [oid])?;
            Some(Merge { faces, lib, auto, old_done, old_hidden, old_cover, old_birth, new_done, new_birth })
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
    for id in &m.auto {
        tx.execute("UPDATE face_auto SET person_id=? WHERE face_id=?", (oid, id))?;
    }
    crate::autosync::stale(tx, oid)?;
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

/// Gesichter einer Person, von Hand benannt oder automatisch zugeordnet (Handy); None = Person gibt es nicht
fn faces_of(c: &Connection, name: &str) -> Result<Option<HashSet<i64>>> {
    let Some(id): Option<i64> = c.query_row("SELECT id FROM person WHERE name=?", [name], |r| r.get(0)).optional()? else {
        return Ok(None);
    };
    let faces = c
        .prepare("SELECT face_id FROM face_label WHERE person_id=?1 AND state='confirmed' UNION SELECT face_id FROM face_auto WHERE person_id=?1")?
        .query_map([id], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(Some(faces))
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
        self.odd = d.odd;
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
        self.at = self.cl.as_ref().map(at_of).unwrap_or_default();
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

    fn vface(cl: &Clustering, fi: usize, sim: f64) -> VFace {
        let f = &cl.faces[fi];
        VFace { id: f.id, a: f.item, t: f.t, auto: false, ask: false, sim: if sim.is_finite() { Some(sim) } else { None }, q: f.q }
    }

    pub fn view(&mut self, db: &Db) -> Result<View> {
        self.view_for(db, None)
    }

    /// keep: nur nach Gesichtern auf diesen Fotos wird gefragt (was das Konto bzw. die gewaehlten Bibliotheken zeigen)
    pub fn view_for(&mut self, db: &Db, keep: Option<&HashSet<i64>>) -> Result<View> {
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
        let asked = load_asked(&c)?;
        // davon mit „Weiß nicht“ beantwortet (nicht bestaetigt) – die lassen sich wieder fragen
        let skipped = c
            .prepare("SELECT f.asset_id FROM face_asked k JOIN face f ON f.id=k.face_id WHERE NOT EXISTS(SELECT 1 FROM face_label l WHERE l.face_id=k.face_id AND l.state='confirmed')")?
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|a| keep.is_none_or(|k| k.contains(a)))
            .count();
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
                    faces: g.faces.iter().map(|x| VFace { auto: x.auto, ask: x.ask, ..Self::vface(cl, x.f, sim(x)) }).collect(),
                    photos: g.photos,
                    suggest: g.suggest.clone(),
                    done: g.name.as_ref().map(|n| done.contains(n)).unwrap_or(false),
                    birth: g.name.as_ref().and_then(|n| births.get(n).cloned()),
                    blk,
                }
            })
            .collect();
        let mut unassigned: Vec<VFace> = cl.unassigned.iter().map(|&fi| Self::vface(cl, fi, f64::NAN)).collect();
        unassigned.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
        Ok(View {
            groups,
            unassigned,
            ignored_groups: cl.ignored_groups.iter().map(|g| g.iter().map(|&fi| Self::vface(cl, fi, f64::NAN)).collect()).collect(),
            face_count: cl.face_count,
            ignored: cl.ignored,
            min_sim: cl.min_sim,
            questions: Some(self.questions(&asked, keep).len()),
            asked: skipped,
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

    /// Antwort: so viele Gesichter haben jetzt eine andere Zuordnung
    fn write(&mut self, db: &Db, changes: &[(i64, Option<Label>)], record: bool) -> Result<usize> {
        let mut c = db.conn()?;
        let tx = c.transaction()?;
        let mut n = 0;
        let mut before = Vec::with_capacity(changes.len());
        for (id, l) in changes {
            if record {
                before.push((*id, label_of(&tx, *id)?));
            }
            n += write_label(&tx, *id, l.as_ref())? as usize;
        }
        // ausdruecklich fuer genau dieses Gesicht bestaetigt: nicht noch einmal „Ist das wirklich …?“ fragen
        // (Namen fuer ganze Gruppen koennen Fehler enthalten); zurueckgenommen (undo): wieder fragen – aber nur, was
        // dieser Schritt gemerkt hat, ein frueheres „Weiß nicht“ bleibt
        let mut asked: Vec<i64> = changes.iter().filter(|(id, l)| matches!(l, Some(Label::Person(n)) if changes.len() == 1 || self.is_auto(*id, n))).map(|x| x.0).collect();
        if record {
            let was = load_asked(&tx)?;
            asked.retain(|id| !was.contains(id));
            mark_asked(&tx, &asked)?;
        }
        cleanup(&tx)?;
        tx.commit()?;
        if record {
            self.push(Step { before, snap: None, ren: None, asked, unasked: vec![], marks: vec![] });
        }
        Ok(n)
    }

    /// Gesicht ist der Person automatisch zugeordnet (noch nicht bestaetigt)
    fn is_auto(&self, id: i64, name: &str) -> bool {
        matches!((self.at.get(&id), &self.cl), (Some(&(gi, true, _)), Some(cl)) if cl.groups[gi].name.as_deref() == Some(name))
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

    /// Rückgängig für die Oberfläche: None = kein Schritt da (etwa nach einem Neustart des Servers), sonst wie undo
    pub fn undo_step(&mut self, db: &Db) -> Result<Option<usize>> {
        if self.history.is_empty() {
            return Ok(None);
        }
        self.undo(db).map(Some)
    }

    /// letzten Schritt zuruecknehmen – mit der Einteilung von davor (Gruppe kommt so und mit ihrer Kennung zurueck).
    /// Antwort: wirklich zurueckgesetzte Gesichter; 0 auch, wenn der Abgleich den Schritt schon ueberholt hat
    pub fn undo(&mut self, db: &Db) -> Result<usize> {
        let Some(mut last) = self.history.pop() else { return Ok(0) };
        if let Some(ren) = last.ren.take() {
            return self.undo_rename(db, ren, last.snap);
        }
        let mut skipped = 0;
        if !last.asked.is_empty() || !last.unasked.is_empty() {
            let mut c = db.conn()?;
            let tx = c.transaction()?;
            for id in &last.asked {
                tx.execute("DELETE FROM face_asked WHERE face_id=?", [id])?;
            }
            skipped = mark_asked(&tx, &last.unasked)?;
            tx.commit()?;
        }
        let mut n = if last.before.is_empty() { 0 } else { self.write(db, &last.before, false)? };
        // Namen waren schon wieder da, aber „Fertig“ oder übersprungene Fragen kommen zurück: auch das zählt
        let names = n > 0;
        if !names {
            n = skipped;
        }
        if !last.marks.is_empty() {
            let c = db.conn()?;
            for (name, done, hidden, cover) in &last.marks {
                if *done && !names {
                    n += c.query_row("SELECT COUNT(*) FROM person WHERE name=? AND done=0", [name], |r| r.get::<_, usize>(0))?;
                }
                let n = c.execute("UPDATE person SET done=?, hidden=?, cover=?, updated=? WHERE name=?", params![done, hidden, cover, db::now_ms(), name])?;
                if n == 0 && *done {
                    // „Fertig“ vom Handy, dessen Person es hier noch nicht gibt
                    crate::changes::record(&c, "person", name, Some(serde_json::json!({ "done": true })))?;
                } else {
                    crate::changes::person(&c, name)?;
                }
            }
        }
        if last.before.is_empty() {
            // „Weiß nicht“ oder „Alle Namen löschen“ ohne vergebene Namen (A4.17): die Einteilung bleibt
            return Ok((last.asked.len() + last.unasked.len()).max(1));
        }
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
        Ok(n)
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
        let faces = faces_of(&tx, old)?.is_some_and(|f| !f.is_empty());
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
        self.push(Step { before: vec![], snap: None, asked: vec![], unasked: vec![], marks: vec![], ren: Some(Ren { old: old.to_string(), new: new.to_string(), merge, faces, labels, groups }) });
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
        let had = faces_of(&tx, &ren.old)?;
        match &ren.merge {
            None => {
                rename_db(&tx, &ren.new, &ren.old)?;
            }
            Some(m) => unmerge_db(&tx, &ren.old, &ren.new, m)?,
        }
        cleanup(&tx)?;
        // Zurueckgenommen ist nur, was die Person wieder bekommt: Der Abgleich kann ihre Gesichter schon zurueckbenannt
        // oder entfernt haben (mit Geburtstag bleibt die Person selbst). Ohne Gesichter zaehlt, dass es den Namen wieder gibt
        let found = match (faces_of(&tx, &ren.old)?, had) {
            (Some(now), had) if ren.faces => !now.is_subset(&had.unwrap_or_default()),
            (now, had) => !ren.faces && now.is_some() && had.is_none(),
        };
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
        Ok(if found { (faces as usize).max(1) } else { 0 })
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

    /// Alle Namen und Ausschluesse entfernen (kann rueckgaengig gemacht werden), dazu alles Gemerkte – sonst kaemen
    /// die Namen von selbst wieder
    pub fn reset(&mut self, db: &Db) -> Result<Reset> {
        let mut c = db.conn()?;
        let c = c.transaction()?;
        let ids: Vec<i64> = c
            .prepare("SELECT face_id FROM face_label UNION SELECT face_id FROM face_reject")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let mut marks: Vec<(String, bool, bool, Option<i64>)> = c
            .prepare("SELECT name, done, hidden, cover FROM person WHERE done<>0 OR hidden<>0 OR cover IS NOT NULL")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<_, _>>()?;
        let real = marks.len();
        let done = marks.iter().filter(|m| m.1).count();
        c.execute("UPDATE person SET done=0", [])?;
        // auch im Protokoll: sonst kaeme „Fertig“ mit dem Namen wieder (vom Handy, beim Einlesen neuer Fotos). Dort
        // stehen auch Personen, die es hier noch nicht gibt
        let waiting: Vec<String> = c
            .prepare("SELECT key FROM change WHERE kind='person' AND json_extract(value, '$.done')=1 AND key NOT IN (SELECT name FROM person) ORDER BY seq")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        marks.extend(waiting.into_iter().map(|name| (name, true, false, None)));
        for (name, ..) in marks.iter().filter(|m| m.1) {
            crate::changes::person(&c, name)?;
        }
        c.execute("DELETE FROM member_wait", [])?;
        let learned = c.execute("DELETE FROM person_lib", [])? + c.execute("DELETE FROM face_auto", [])?;
        let mut asked: Vec<i64> = load_asked(&c)?.into_iter().collect();
        asked.sort_unstable();
        c.execute("DELETE FROM face_asked", [])?;
        c.commit()?;
        let changes: Vec<(i64, Option<Label>)> = ids.into_iter().map(|id| (id, None)).collect();
        let skipped = asked.len();
        let n = self.set(db, &changes, true)?;
        if n == 0 {
            // A4.17: kein Name vergeben, aber Fragen uebersprungen oder Personen „Fertig“ – auch das ist ein Schritt
            if !asked.is_empty() || real > 0 {
                self.push(Step { before: vec![], snap: None, ren: None, asked: vec![], unasked: asked, marks });
                if let Some(s) = self.history.last_mut() {
                    s.snap = None; // an der Einteilung aendert sich nichts
                }
            }
            if learned > 0 {
                self.changed(db)?;
            }
        } else if let Some(s) = self.history.last_mut() {
            s.unasked = asked;
            s.marks = marks;
        }
        Ok(Reset { n, asked: skipped, done })
    }

    /// A5.5: Sieht das Konto ein Foto dieser Person (bestaetigt oder automatisch zugeordnet)?
    pub fn seen_by(&mut self, db: &Db, s: &crate::nas::Scope, name: &str) -> Result<bool> {
        let c = db.conn()?;
        let vis = s.visible_ids(&c)?;
        let named: Vec<i64> = c
            .prepare("SELECT f.asset_id FROM face_label l JOIN person p ON p.id=l.person_id JOIN face f ON f.id=l.face_id WHERE p.name=? AND l.state='confirmed'")?
            .query_map([name], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        drop(c);
        Ok(named.iter().any(|a| vis.contains(a)) || self.group_assets(db, &format!("n:{name}"))?.iter().any(|a| vis.contains(a)))
    }

    /// A5.5: Mitglieder aendern nur Personen, von denen sie selbst ein Foto sehen. new: neuer Name beim Umbenennen –
    /// gehoert er schon einer Person, muss das Mitglied auch diese sehen (sonst wuerden beide zusammengefuehrt).
    /// Antwort: None = erlaubt, sonst der Grund (fuer unsichtbare und unbekannte Personen derselbe).
    pub fn denied(&mut self, db: &Db, s: &crate::nas::Scope, name: &str, new: Option<&str>) -> Result<Option<&'static str>> {
        if s.admin {
            return Ok(None);
        }
        if !self.seen_by(db, s, name)? {
            return Ok(Some("Von dieser Person siehst du keine Fotos."));
        }
        if let Some(new) = new.map(str::trim).filter(|n| *n != name) {
            let exists: bool = db.conn()?.query_row("SELECT EXISTS(SELECT 1 FROM person WHERE name=?)", [new], |r| r.get(0))?;
            if exists && !self.seen_by(db, s, new)? {
                return Ok(Some("Den Namen gibt es schon."));
            }
        }
        Ok(None)
    }

    /// A4.18: automatisch zugeordnete Gesichter benannter Personen (fuer Handys, autosync.rs); None = noch keine Einteilung
    pub fn auto_faces(&self) -> Option<Vec<(i64, String)>> {
        if !self.ready() {
            return None;
        }
        let cl = self.cl.as_ref()?;
        Some(cl.groups.iter().filter_map(|g| Some((g, g.name.as_ref()?))).flat_map(|(g, n)| g.faces.iter().filter(|x| x.auto).map(move |x| (cl.faces[x.f].id, n.clone()))).collect())
    }

    /// Personen, die ein Mitglied ueber die Einteilung sieht, auch automatisch zugeordnet (fuer merge_member)
    pub fn member_groups(&mut self, db: &Db, s: &crate::nas::Scope) -> Result<HashSet<String>> {
        let vis = s.visible_ids(&db.conn()?)?;
        let cl = self.ensure(db)?;
        Ok(cl.groups.iter().filter(|g| g.faces.iter().any(|x| vis.contains(&cl.faces[x.f].item))).filter_map(|g| g.name.clone()).collect())
    }

    /// Gemerktes loeschen (Einstellung „Personen merken“ ausgeschaltet)
    pub fn forget(&mut self, db: &Db) -> Result<()> {
        let c = db.conn()?;
        c.execute("DELETE FROM person_lib", [])?;
        cleanup(&c)?;
        drop(c);
        self.changed(db)
    }

    /// Alle offenen Fragen, wichtigste zuerst: unsichere Gesichter bekannter Personen, bestaetigte, die nicht passen,
    /// Gruppen mit gutem Vorschlag, Unbekannte auf mehreren Fotos. Sicheres und einzelne Fremde fragt niemand.
    /// keep: nur Gesichter auf diesen Fotos
    fn questions(&self, asked: &HashSet<i64>, keep: Option<&HashSet<i64>>) -> Vec<Ask<'_>> {
        let Some(cl) = self.cl.as_ref() else { return vec![] };
        let id = |fi: usize| cl.faces[fi].id;
        let vis = |fi: usize| keep.is_none_or(|k| k.contains(&cl.faces[fi].item));
        let mut out = Vec::new();
        // 1. unsichere, je Person zusammen, unsicherste zuerst
        let mut check: Vec<(&cluster::Group, Vec<&cluster::GFace>)> = cl
            .groups
            .iter()
            .filter(|g| g.name.is_some())
            .map(|g| (g, g.faces.iter().filter(|x| x.auto && x.ask && vis(x.f) && !asked.contains(&id(x.f))).collect::<Vec<_>>()))
            .filter(|(_, v)| !v.is_empty())
            .collect();
        check.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.id.cmp(&b.0.id)));
        for (g, mut v) in check {
            let sure = |x: &cluster::GFace| (x.sim - cl.min_sim - cluster::ASK_SIM).min(x.sim - x.alt - cluster::ASK_GAP);
            v.sort_by(|a, b| sure(a).partial_cmp(&sure(b)).unwrap_or(std::cmp::Ordering::Equal));
            out.extend(v.chunks(ASK_FACES).map(|p| Ask { kind: "check", g, fis: p.iter().map(|x| x.f).collect(), odd: None }));
        }
        // 2. bestaetigte, die nicht passen (soweit seit dem Lauf nichts daran geaendert wurde)
        let still = |fi: usize, name: &str| match self.at.get(&id(fi)) {
            Some(&(gi, false, _)) if cl.groups[gi].name.as_deref() == Some(name) => Some(&cl.groups[gi]),
            _ => None,
        };
        let mut seen = HashSet::new();
        for a in &self.odd {
            let (f, name, ok) = match a {
                cluster::Anomaly::Twice { f, name, others } => (*f, name, others.iter().any(|&o| still(o, name).is_some())),
                cluster::Anomaly::Better { f, name, alt, .. } => (*f, name, cl.groups.iter().any(|g| g.name.as_ref() == Some(alt))),
            };
            if let (true, false, Some(g)) = (ok && vis(f), asked.contains(&id(f)), still(f, name)) {
                if seen.insert(f) {
                    out.push(Ask { kind: "odd", g, fis: vec![f], odd: Some(a) });
                }
            }
        }
        // 3. + 4. Gruppen ohne Namen: guter Vorschlag (auch einzelne Gesichter), sonst nur Unbekannte auf mehreren Fotos.
        // Schon gefragte kommen erst wieder, wenn die Mehrheit ihrer Gesichter neu ist.
        let mut open: Vec<Ask> = cl
            .groups
            .iter()
            .filter(|g| g.name.is_none())
            .map(|g| (g, g.faces.iter().map(|x| x.f).filter(|&fi| vis(fi)).collect::<Vec<_>>()))
            .filter(|(_, fis)| fis.iter().filter(|&&fi| asked.contains(&id(fi))).count() * 2 < fis.len())
            .filter_map(|(g, fis)| {
                let good = g.suggest.as_ref().is_some_and(|(n, s)| *s >= cl.min_sim && fis.iter().any(|&fi| !cl.taken(n, fi)));
                let photos = || fis.iter().map(|&fi| cl.faces[fi].item).collect::<HashSet<_>>().len();
                let kind = if good { "sugg" } else if photos() >= ASK_PHOTOS { "group" } else { return None };
                Some(Ask { kind, g, fis, odd: None })
            })
            .collect();
        open.sort_by(|a, b| (a.kind == "group").cmp(&(b.kind == "group")).then(b.fis.len().cmp(&a.fis.len())).then(a.g.id.cmp(&b.g.id)));
        out.extend(open);
        out
    }

    /// Naechste Frage an den Nutzer (None = alles beantwortet)
    pub fn quiz_next(&mut self, db: &Db) -> Result<Option<Question>> {
        self.quiz_next_for(db, None)
    }

    /// keep: wie view_for
    pub fn quiz_next_for(&mut self, db: &Db, keep: Option<&HashSet<i64>>) -> Result<Option<Question>> {
        self.ensure(db)?;
        let asked = load_asked(&db.conn()?)?;
        let all = self.questions(&asked, keep);
        let open = all.len();
        let Some(Ask { kind, g, mut fis, odd }) = all.into_iter().next() else { return Ok(None) };
        let cl = self.cl.as_ref().unwrap();
        let sims: HashMap<usize, f64> = g.faces.iter().map(|x| (x.f, x.sim)).collect();
        let total = fis.len();
        if g.name.is_none() {
            let s = |fi: &usize| sims.get(fi).copied().filter(|s| s.is_finite()).unwrap_or(1.0);
            fis.sort_by(|a, b| s(b).partial_cmp(&s(a)).unwrap_or(std::cmp::Ordering::Equal));
            fis.truncate(QUIZ_TILES);
        }
        let rep = if g.name.is_none() { cl.rep(g, &fis).unwrap_or(fis[0]) } else { fis[0] };
        let sugg = match kind {
            "check" => g.name.clone(),
            "sugg" => g.suggest.as_ref().map(|s| s.0.clone()),
            _ => None,
        };
        // andere Personen zur Wahl: im Schnitt aehnlichste zuerst, ohne Gesichter von Fotos, auf denen sie schon sind
        let mut avg: Vec<(String, f64)> = cl
            .known_names()
            .into_iter()
            .filter(|n| Some(n) != sugg.as_ref() && Some(n) != g.name.as_ref())
            .filter_map(|n| {
                let ok: Vec<usize> = fis.iter().copied().filter(|&fi| !cl.blocked(&n, fi)).collect();
                if ok.len() * 2 <= fis.len() {
                    return None;
                }
                let s = ok.iter().map(|&fi| cl.score(fi, &n)).sum::<f64>() / ok.len() as f64;
                Some((n, s))
            })
            .collect();
        avg.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        let mut others: Vec<String> = avg.into_iter().map(|x| x.0).collect();
        let (mut alt, mut twice) = (None, vec![]);
        match odd {
            Some(cluster::Anomaly::Better { alt: a, .. }) => {
                others.retain(|n| n != a);
                others.insert(0, a.clone());
                alt = Some(a.clone());
            }
            Some(cluster::Anomaly::Twice { others: o, .. }) => twice = o.iter().map(|&fi| Self::vface(cl, fi, f64::NAN)).collect(),
            None => {}
        }
        others.truncate(9);
        let blk = match (&sugg, kind) {
            (Some(n), "sugg") => fis.iter().copied().filter(|&fi| cl.taken(n, fi)).map(|fi| cl.faces[fi].id).collect(),
            _ => vec![],
        };
        Ok(Some(Question {
            kind,
            gid: g.id.clone(),
            name: g.name.clone(),
            faces: fis.iter().map(|fi| Self::vface(cl, *fi, sims.get(fi).copied().unwrap_or(f64::NAN))).collect(),
            rep: cl.faces[rep].id,
            more: total - fis.len(),
            sugg,
            others,
            blk,
            alt,
            twice,
            open,
        }))
    }

    /// „Weiß nicht“ bzw. „bleibt so“: diese Frage kommt nicht wieder (auch nach einem Neustart), die Zuordnung bleibt.
    /// gid: ganze Gruppe ohne Namen (die Frage zeigt hoechstens QUIZ_TILES Gesichter)
    pub fn quiz_skip(&mut self, db: &Db, ids: &[i64], gid: Option<&str>) -> Result<()> {
        self.quiz_skip_for(db, ids, gid, None)
    }

    /// keep: wie view_for – was der Nutzer nicht sieht, gilt nicht als gefragt
    pub fn quiz_skip_for(&mut self, db: &Db, ids: &[i64], gid: Option<&str>, keep: Option<&HashSet<i64>>) -> Result<()> {
        let cl = self.ensure(db)?;
        let seen = keep.map(|k| cl.faces.iter().filter(|f| k.contains(&f.item)).map(|f| f.id).collect::<HashSet<i64>>());
        let mut all: Vec<i64> = ids.iter().copied().filter(|id| seen.as_ref().is_none_or(|s| s.contains(id))).collect();
        if let Some(g) = gid.and_then(|id| cl.groups.iter().find(|g| g.id == id && g.name.is_none())) {
            all.extend(g.faces.iter().map(|x| &cl.faces[x.f]).filter(|f| keep.is_none_or(|k| k.contains(&f.item))).map(|f| f.id));
        }
        all.sort_unstable();
        all.dedup();
        let mut c = db.conn()?;
        let tx = c.transaction()?;
        let was = load_asked(&tx)?;
        all.retain(|id| !was.contains(id));
        mark_asked(&tx, &all)?;
        tx.commit()?;
        if !all.is_empty() {
            self.push(Step { before: vec![], snap: None, ren: None, asked: all, unasked: vec![], marks: vec![] });
            if let Some(s) = self.history.last_mut() {
                s.snap = None; // an der Einteilung aendert sich nichts
            }
        }
        Ok(())
    }

    /// Mit „Weiß nicht“ beantwortete Fragen wieder stellen. Bestaetigte Gesichter bleiben beantwortet.
    pub fn quiz_again(&mut self, db: &Db) -> Result<()> {
        let c = db.conn()?;
        c.execute("DELETE FROM face_asked WHERE NOT EXISTS(SELECT 1 FROM face_label l WHERE l.face_id=face_asked.face_id AND l.state='confirmed')", [])?;
        Ok(())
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
                let (name, auto, ask) = match self.at.get(&id) {
                    Some(&(gi, auto, ask)) => (cl.groups[gi].name.clone(), auto, ask),
                    None => (None, false, false),
                };
                Ok(AFace { id, x: r.get(1)?, y: r.get(2)?, w: r.get(3)?, h: r.get(4)?, name, auto, ask, state: r.get(5)? })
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
    }

    /// Datenbank mit Gesichtern: Merkmale je Foto
    fn db_with(name: &str, embs: &[Vec<f32>]) -> (Db, std::path::PathBuf, Vec<i64>) {
        let dir = std::env::temp_dir().join(format!("uf-people-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db = Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        c.execute("INSERT INTO root(id, path, area, added) VALUES(1, '/fotos', 'photos', 0)", []).unwrap();
        let mut ids = vec![];
        for (i, e) in embs.iter().enumerate() {
            c.execute(
                "INSERT INTO asset(hash, size, kind, taken_at, day, created, updated) VALUES(?1, 1, 'photo', ?2, 20231114, 0, 0)",
                rusqlite::params![format!("h{i}"), 1_700_000_000_000i64 + i as i64 * 3_600_000],
            )
            .unwrap();
            let a = c.last_insert_rowid();
            c.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(?, 1, ?, '', 1, 0)", rusqlite::params![a, format!("{i}.jpg")]).unwrap();
            c.execute("INSERT INTO face(asset_id, idx, x, y, w, h, score, q, emb, model_ver) VALUES(?, 0, 0.1, 0.1, 0.2, 0.2, 1, 1, ?, 1)", rusqlite::params![a, emb_to_blob(e)]).unwrap();
            ids.push(c.last_insert_rowid());
        }
        drop(c);
        (db, dir, ids)
    }
    /// Mischung aus Achsen (Personen) mit etwas Eigenem je Foto
    fn emb(k: usize, parts: &[(usize, f32)]) -> Vec<f32> {
        let mut d = vec![0f32; 128];
        for (i, w) in parts {
            d[*i] = *w;
        }
        d[60 + k] = 0.2;
        d
    }
    fn count(db: &Db, sql: &str) -> i64 {
        db.conn().unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    /// A4.10–A4.12: sichere Gesichter ohne Frage, unsichere gefragt, Unbekannte erst ab 3 Fotos, jede Frage einmal
    #[test]
    fn asks_only_when_unsure() {
        let mut e: Vec<Vec<f32>> = vec![];
        for k in 0..6 {
            e.push(emb(k, &[(0, 1.0)])); // A
        }
        for k in 6..10 {
            e.push(emb(k, &[(10, 1.0)])); // B
        }
        e.push(emb(10, &[(0, 0.75), (10, 0.68)])); // zwischen A und B
        for k in 11..15 {
            e.push(emb(k, &[(20, 1.0)])); // Unbekannt, 4 Fotos
        }
        for k in 15..17 {
            e.push(emb(k, &[(30, 1.0)])); // Unbekannt, 2 Fotos
        }
        e.push(emb(17, &[(40, 1.0)])); // Unbekannt, 1 Foto
        let (db, dir, f) = db_with("ask", &e);
        let mut p = People::default();
        // ohne Namen: nur Gruppen ab 3 Fotos, groesste zuerst (A samt dem dazwischen)
        let q = p.quiz_next(&db).unwrap().unwrap();
        assert_eq!((q.kind, q.faces.len(), q.open), ("group", 7, 3));
        // ein paar Beispiele genuegen, der Rest wird zugeordnet
        let name = |ids: &[i64], n: &str| ids.iter().map(|&i| (i, Some(Label::Person(n.into())))).collect::<Vec<_>>();
        p.set(&db, &name(&f[0..3], "A"), true).unwrap();
        p.set(&db, &name(&f[6..9], "B"), true).unwrap();
        let v = p.view(&db).unwrap();
        let a = v.groups.iter().find(|g| g.name.as_deref() == Some("A")).unwrap();
        let ask: Vec<i64> = a.faces.iter().filter(|x| x.ask).map(|x| x.id).collect();
        assert_eq!(a.faces.iter().filter(|x| x.auto).count(), 4);
        assert_eq!(ask, vec![f[10]]);
        assert_eq!((v.questions, v.asked), (Some(2), 0));
        let q = p.quiz_next(&db).unwrap().unwrap();
        assert_eq!((q.kind, q.sugg.as_deref(), q.faces[0].id, q.others[0].as_str()), ("check", Some("A"), f[10], "B"));
        // „Weiß nicht“: bleibt zugeordnet, wird nicht mehr gefragt, auch nicht nach Neustart oder Neuerkennen
        p.quiz_skip(&db, &[f[10]], None).unwrap();
        assert_eq!(p.quiz_next(&db).unwrap().unwrap().kind, "group");
        assert_eq!(p.undo(&db).unwrap(), 1);
        assert_eq!(p.quiz_next(&db).unwrap().unwrap().kind, "check");
        p.quiz_skip(&db, &[f[10]], None).unwrap();
        let q = p.quiz_next(&db).unwrap().unwrap();
        assert_eq!((q.kind, q.faces.len(), q.open), ("group", 4, 1));
        p.quiz_skip(&db, &[q.faces[0].id], Some(&q.gid)).unwrap();
        assert!(p.quiz_next(&db).unwrap().is_none());
        let mut n = People::default();
        assert!(n.quiz_next(&db).unwrap().is_none());
        let v = n.view(&db).unwrap();
        assert_eq!((v.questions, v.asked), (Some(0), 5));
        // wieder zeigen
        n.quiz_again(&db).unwrap();
        assert_eq!(n.view(&db).unwrap().questions, Some(2));
        // „Ja, das ist A“: bestaetigt, keine Frage mehr, und bleibt beim Wieder-Zeigen beantwortet
        n.set(&db, &name(&[f[10]], "A"), true).unwrap();
        n.quiz_again(&db).unwrap();
        assert_eq!(n.quiz_next(&db).unwrap().unwrap().kind, "group");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A4.12: Rueckgaengig nimmt nur den letzten Schritt zurueck – ein frueheres „Weiß nicht“ bleibt
    #[test]
    fn undo_keeps_earlier_skip() {
        let e: Vec<Vec<f32>> = (0..4).map(|k| emb(k, &[(20, 1.0)])).collect();
        let (db, dir, f) = db_with("undoskip", &e);
        let mut p = People::default();
        let q = p.quiz_next(&db).unwrap().unwrap();
        p.quiz_skip(&db, &[], Some(&q.gid)).unwrap();
        assert!(p.quiz_next(&db).unwrap().is_none());
        let name = |ids: &[i64]| ids.iter().map(|&i| (i, Some(Label::Person("C".into())))).collect::<Vec<_>>();
        for ids in [&f[..], &f[0..1]] {
            p.set(&db, &name(ids), true).unwrap();
            assert_eq!(p.undo(&db).unwrap(), ids.len());
            assert!(p.quiz_next(&db).unwrap().is_none(), "{} Gesichter", ids.len());
        }
        // „Alle Namen löschen“ und zurueck: auch das Uebersprungene ist wieder da
        p.set(&db, &name(&f[0..1]), true).unwrap();
        p.set_done(&db, "C", true).unwrap();
        assert_eq!(p.reset(&db).unwrap().n, 1);
        assert!(p.quiz_next(&db).unwrap().is_some());
        p.undo(&db).unwrap();
        // ... und „Fertig“
        assert!(p.view(&db).unwrap().groups.iter().any(|g| g.name.as_deref() == Some("C") && g.done));
        assert_eq!(count(&db, "SELECT COUNT(*) FROM face_asked"), 4);
        p.undo(&db).unwrap();
        assert!(p.quiz_next(&db).unwrap().is_none());
        // „Weiß nicht“ selbst
        assert_eq!(p.undo(&db).unwrap(), 4);
        assert_eq!(p.quiz_next(&db).unwrap().unwrap().kind, "group");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A5.5: 300 Personen auf einmal bleiben eine Transaktion (früher je Angabe eine, bei 20.000 Fotos über 10 s);
    /// Reihenfolge und Stücke sind egal, unsichtbare Personen bleiben unberührt
    #[test]
    fn member_merge_order_and_size() {
        let e: Vec<Vec<f32>> = (0..60).map(|k| emb(k, &[(k, 1.0)])).collect();
        let (db, dir, _) = db_with("member", &e);
        let c = db.conn().unwrap();
        c.execute("INSERT INTO person(name, updated) VALUES('Fremd', 0)", []).unwrap();
        c.execute_batch("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<20000) INSERT INTO asset(hash, size, kind, taken_at, day, created, updated) SELECT 'x'||i, 1, 'photo', 0, 1, 0, 0 FROM n").unwrap();
        let ch = |kind: &str, key: String, v: Value| Change { seq: 0, at: db::now_ms(), device: "pc".into(), kind: kind.into(), key, value: Some(v) };
        let birth = |n: &str| ch("person_birth", n.into(), serde_json::json!({ "birth": "1950-05-05" }));
        let done = |n: &str| ch("person", n.into(), serde_json::json!({ "done": true }));
        let face = |k: usize, n: &str| ch("face", format!("h{k}#0"), serde_json::json!({ "state": "confirmed", "person": n }));
        let ren = |a: &str, b: &str| ch("person_rename", a.into(), serde_json::json!(b));
        let row = |n: &str| c.query_row("SELECT done, birth FROM person WHERE name=?", [n], |r| Ok((r.get::<_, bool>(0)?, r.get::<_, Option<String>>(1)?))).optional().unwrap();
        let full = Some((true, Some("1950-05-05".to_string())));
        // Konto ohne Freigaben: sieht nur, was in seen steht oder in der Liste sichtbar wird
        let s = crate::nas::Scope::load(&c, 7, false).unwrap();
        let waits = || count(&db, "SELECT COUNT(*) FROM member_wait WHERE account=7") as usize;
        let run = |seen: HashSet<String>, l: Vec<Change>| {
            let (m, out) = merge_member(&db, &s, &crate::sync::Side::none(), seen, l).unwrap();
            (m, out, waits())
        };
        // Angaben vor dem Gesicht, in einer Liste
        let (_, out, w) = run(HashSet::new(), vec![birth("Opa"), done("Opa"), birth("Fremd"), face(0, "Opa")]);
        assert_eq!((out.len(), w, row("Opa")), (3, 1, full.clone()));
        // Gesicht erst im naechsten Stueck
        let (_, out, w) = run(HashSet::new(), vec![done("Oma"), birth("Oma")]);
        assert_eq!((out.len(), w, row("Oma")), (0, 3, None));
        let (_, out, w) = run(HashSet::new(), vec![face(1, "Oma")]);
        assert_eq!((out.len(), w, row("Oma")), (3, 1, full.clone()));
        // Umbenennen: davor gilt fuer den alten Namen, das Gesicht traegt schon den neuen; hin und her
        run(HashSet::new(), vec![birth("A"), ren("A", "B"), done("B"), face(2, "B")]);
        assert_eq!((row("A"), row("B")), (None, full.clone()));
        run(HashSet::new(), vec![face(3, "C"), birth("C"), ren("D", "C"), ren("C", "D"), done("D")]);
        assert_eq!((row("C"), row("D")), (None, full));
        // unsichtbar: nichts davon, auch kein Zusammenfuehren und kein Gesicht, das es nicht gibt
        let (_, out, w) = run(["D".to_string()].into(), vec![ren("Fremd", "X"), ren("D", "Fremd"), face(999, "Fremd"), done("Fremd")]);
        assert_eq!((out.len(), w, row("Fremd"), row("X")), (1, 2, Some((false, None)), None));
        assert!(row("D").is_some());
        // Wartendes: die neuere Angabe gewinnt, auch wenn sie frueher ankommt oder durch Umbenennen denselben Namen bekommt
        let at = |at: i64, x: Change| Change { at, ..x };
        let old = |n: &str| at(5, ch("person_birth", n.into(), serde_json::json!({ "birth": "1900-01-01" })));
        run(HashSet::new(), vec![at(9, birth("W")), old("W"), old("V"), ren("V", "W")]);
        run(HashSet::new(), vec![face(4, "W")]);
        assert_eq!(row("W"), Some((false, Some("1950-05-05".into()))));
        // zwei Abgleiche des Kontos zugleich: einer bringt die Angaben, der andere das Gesicht
        for k in 10..40 {
            let n = format!("G{k}");
            let (a, b) = (vec![done(&n), birth(&n)], vec![face(k, &n)]);
            let go = std::sync::Barrier::new(2);
            std::thread::scope(|t| {
                for l in [a, b] {
                    t.spawn(|| {
                        go.wait();
                        merge_member(&db, &s, &crate::sync::Side::none(), HashSet::new(), l).unwrap();
                    });
                }
            });
            // kam das Gesicht zuerst, sieht dieses Konto (ohne Freigaben) es erst mit dem naechsten Gesicht
            run(HashSet::new(), vec![at(db::now_ms() + 1000, face(k, &n))]);
            assert_eq!(row(&n), Some((true, Some("1950-05-05".into()))), "{n}");
        }
        // nach einem Neustart steht es noch da, „Alle Namen löschen“ vergisst es
        run(HashSet::new(), vec![done("Spaeter")]);
        let again = Db::open(db.path()).unwrap();
        merge_member(&again, &s, &crate::sync::Side::none(), HashSet::new(), vec![face(50, "Spaeter")]).unwrap();
        assert_eq!(row("Spaeter"), Some((true, None)));
        assert!(waits() > 0);
        // Groesse
        let names: Vec<String> = (0..300).map(|k| format!("P{k}")).collect();
        for n in &names {
            c.execute("INSERT INTO person(name, updated) VALUES(?, 0)", [n]).unwrap();
        }
        let t0 = Instant::now();
        let list: Vec<Change> = names.iter().flat_map(|n| [done(n), birth(n)]).collect();
        let (m, _, _) = run(names.into_iter().collect(), list);
        assert_eq!(m.taken, 600);
        let mut p = People::default();
        p.reset(&db).unwrap();
        assert_eq!(waits(), 0);
        assert!(t0.elapsed().as_millis() < 3000, "{:?}", t0.elapsed());
        eprintln!("300 Personen: {:?}", t0.elapsed());
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A4.17: „Alle Namen löschen“, ohne dass ein Name vergeben war: Rückgängig holt das Übersprungene zurück
    #[test]
    fn undo_reset_without_names() {
        for deferred in [false, true] {
            let e: Vec<Vec<f32>> = (0..4).map(|k| emb(k, &[(20, 1.0)])).collect();
            let (db, dir, _) = db_with(&format!("resetskip{deferred}"), &e);
            let mut p = People::default();
            let q = p.quiz_next(&db).unwrap().unwrap();
            p.deferred = deferred;
            assert_eq!((p.reset(&db).unwrap(), p.undo(&db).unwrap()), (Reset::default(), 0), "nichts da: kein Schritt");
            p.quiz_skip(&db, &[], Some(&q.gid)).unwrap();
            assert_eq!(p.reset(&db).unwrap(), Reset { n: 0, asked: 4, done: 0 });
            assert!(p.quiz_next(&db).unwrap().is_some(), "wieder gefragt");
            assert_eq!(p.undo(&db).unwrap(), 4);
            assert!(p.quiz_next(&db).unwrap().is_none(), "wieder übersprungen");
            assert_eq!(count(&db, "SELECT COUNT(*) FROM face_asked"), 4);
            // davor liegt nur noch das „Weiß nicht“ selbst
            assert_eq!(p.undo(&db).unwrap(), 4);
            assert!(p.quiz_next(&db).unwrap().is_some());
            // nur „Fertig“ bei einer Person ohne Gesichter
            db.conn().unwrap().execute("INSERT INTO person(name, done, updated) VALUES('Leer', 1, 0)", []).unwrap();
            assert_eq!(p.reset(&db).unwrap(), Reset { n: 0, asked: 0, done: 1 });
            assert_eq!(count(&db, "SELECT COUNT(*) FROM person WHERE done=1"), 0);
            assert_eq!(p.undo(&db).unwrap(), 1);
            assert_eq!(count(&db, "SELECT COUNT(*) FROM person WHERE done=1"), 1);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Person ohne Gesichter (nur Geburtstag) umbenannt oder zusammengelegt: zurück zählt, schon zurückbenannt nicht
    #[test]
    fn undo_rename_without_faces() {
        let (db, dir, f) = db_with("renleer", &[emb(0, &[(20, 1.0)])]);
        let mut p = People::default();
        p.set(&db, &[(f[0], Some(Label::Person("Oma".into())))], true).unwrap();
        db.conn().unwrap().execute("INSERT INTO person(name, birth, updated) VALUES('Leer', '1950-01-02', 0)", []).unwrap();
        let birth = || db.conn().unwrap().query_row("SELECT birth FROM person WHERE name='Leer'", [], |r| r.get::<_, Option<String>>(0)).optional().unwrap().flatten();
        for new in ["Neu", "Oma"] {
            p.rename(&db, "Leer", new).unwrap();
            assert_eq!(birth(), None);
            assert_eq!(p.undo_step(&db).unwrap(), Some(1), "{new}");
            assert_eq!(birth().as_deref(), Some("1950-01-02"), "{new}");
        }
        p.rename(&db, "Leer", "Neu").unwrap();
        People::default().rename(&db, "Neu", "Leer").unwrap();
        assert_eq!(p.undo_step(&db).unwrap(), Some(0), "schon zurückbenannt");
        assert_eq!(birth().as_deref(), Some("1950-01-02"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// „Alle Namen löschen“ zurück, der Name ist schon wieder da: „Fertig“ und Übersprungenes zählen, sonst 0
    #[test]
    fn undo_reset_names_already_back() {
        for (done, skip, want) in [(false, false, 0), (true, false, 1), (false, true, 1), (true, true, 2)] {
            let e: Vec<Vec<f32>> = (0..2).map(|k| emb(k, &[(20, 1.0)])).collect();
            let (db, dir, f) = db_with(&format!("resetback{done}{skip}"), &e);
            let mut p = People::default();
            let oma = [(f[0], Some(Label::Person("Oma".into())))];
            p.set(&db, &oma, true).unwrap();
            p.set_done(&db, "Oma", done).unwrap();
            db.conn().unwrap().execute("DELETE FROM face_asked", []).unwrap();
            if skip {
                mark_asked(&db.conn().unwrap(), &f[1..]).unwrap();
            }
            p.reset(&db).unwrap();
            write_label(&db.conn().unwrap(), f[0], oma[0].1.as_ref()).unwrap();
            assert_eq!(p.undo_step(&db).unwrap(), Some(want), "{done} {skip}");
            let is: bool = db.conn().unwrap().query_row("SELECT done FROM person WHERE name='Oma'", [], |r| r.get(0)).unwrap();
            assert_eq!((is, count(&db, "SELECT COUNT(*) FROM face_asked")), (done, skip as i64));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// „Alle Namen löschen“ löscht auch „Fertig“ von anderen Geräten endgültig: erneut benannt und neue Fotos
    /// eingelesen, kommt es nicht zurück, am anderen Gerät auch nicht. Rückgängig holt es zurück
    #[test]
    fn reset_forgets_done_of_others() {
        let e: Vec<Vec<f32>> = (0..4).map(|k| emb(k, &[(20, 1.0)])).collect();
        let (db, dir, f) = db_with("resetdone", &e);
        let mut p = People::default();
        let oma = |f: i64| [(f, Some(Label::Person("Oma".into())))];
        let done = |n: &str| db.conn().unwrap().query_row("SELECT done FROM person WHERE name=?", [n], |r| r.get::<_, bool>(0)).optional().unwrap();
        let last = || crate::changes::since(&db.conn().unwrap(), 0).unwrap().into_iter().rfind(|x| x.kind == "person" && x.key == "Oma").unwrap().value;
        // Handy: „Fertig“ bei Oma und bei jemandem, den es hier noch nicht gibt
        let from_phone = |n: &str| Change { seq: 0, at: db::now_ms(), device: "handy".into(), kind: "person".into(), key: n.into(), value: Some(serde_json::json!({ "done": true })) };
        p.set(&db, &oma(f[0]), true).unwrap();
        crate::sync::merge(&mut db.conn().unwrap(), &[from_phone("Oma"), from_phone("Spaeter")]).unwrap();
        p.dirty = true;
        assert_eq!(done("Oma"), Some(true));
        std::thread::sleep(std::time::Duration::from_millis(3));
        let r = p.reset(&db).unwrap();
        assert_eq!((r.n, r.done), (1, 1));
        assert_ne!(last(), Some(serde_json::json!({ "done": true })), "steht im Protokoll");
        // zurueck und noch einmal
        p.undo(&db).unwrap();
        assert_eq!((done("Oma"), last()), (Some(true), Some(serde_json::json!({ "done": true }))));
        p.reset(&db).unwrap();
        p.set(&db, &oma(f[1]), true).unwrap();
        p.set(&db, &[(f[2], Some(Label::Person("Spaeter".into())))], true).unwrap();
        crate::sync::reapply(&mut db.conn().unwrap()).unwrap();
        assert_eq!((done("Oma"), done("Spaeter")), (Some(false), Some(false)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A4.14: gefragt wird nur nach Gesichtern auf sichtbaren Fotos; Unbekannte zaehlen erst ab 3 sichtbaren
    #[test]
    fn asks_only_about_visible() {
        let mut e: Vec<Vec<f32>> = (0..5).map(|k| emb(k, &[(20, 1.0)])).collect();
        e.extend((5..9).map(|k| emb(k, &[(30, 1.0)])));
        let (db, dir, f) = db_with("vis", &e);
        let item = |id: i64| db.conn().unwrap().query_row("SELECT asset_id FROM face WHERE id=?", [id], |r| r.get::<_, i64>(0)).unwrap();
        let keep = |ids: &[i64]| ids.iter().map(|&i| item(i)).collect::<HashSet<_>>();
        let mut p = People::default();
        assert_eq!(p.view(&db).unwrap().questions, Some(2));
        let two = keep(&[f[0], f[1], f[5], f[6]]);
        assert_eq!(p.view_for(&db, Some(&two)).unwrap().questions, Some(0));
        assert!(p.quiz_next_for(&db, Some(&two)).unwrap().is_none());
        let three = keep(&[f[0], f[1], f[2], f[5]]);
        let q = p.quiz_next_for(&db, Some(&three)).unwrap().unwrap();
        let mut ids: Vec<i64> = q.faces.iter().map(|x| x.id).collect();
        ids.sort();
        assert_eq!((ids, q.open, q.more), (f[0..3].to_vec(), 1, 0));
        // „Weiß nicht“ merkt sich nur das Gezeigte, auch bei einzeln genannten Gesichtern
        p.quiz_skip_for(&db, &[f[3], f[6]], None, Some(&three)).unwrap();
        assert_eq!(count(&db, "SELECT COUNT(*) FROM face_asked"), 0);
        p.quiz_skip_for(&db, &[], Some(&q.gid), Some(&three)).unwrap();
        assert_eq!(count(&db, "SELECT COUNT(*) FROM face_asked"), 3);
        let v = p.view_for(&db, Some(&three)).unwrap();
        assert_eq!((v.questions, v.asked), (Some(0), 3));
        assert_eq!(p.view_for(&db, Some(&keep(&f[5..9]))).unwrap().asked, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A4.10: Fotos aus anderen Jahren, einzeln teils zu unaehnlich, als Gruppe eindeutig: zugeordnet statt gefragt;
    /// abgewaehlte bleiben draussen (A4.3), und beim naechsten Lauf bleibt es dabei
    #[test]
    fn assigns_clear_groups() {
        let mut e: Vec<Vec<f32>> = (0..3).map(|k| emb(k, &[(0, 1.0)])).collect();
        e.push(emb(3, &[(0, 0.62), (5, 0.78)]));
        e.extend((4..9).map(|k| emb(k, &[(0, 0.73), (5, 0.68)])));
        e.extend((9..13).map(|k| emb(k, &[(0, 0.45), (7, 0.89)]))); // jemand anderes, etwas aehnlich
        let (db, dir, f) = db_with("whole", &e);
        db.conn().unwrap().execute("UPDATE asset SET taken_at = taken_at + 157680000000 WHERE id IN (SELECT asset_id FROM face WHERE id >= ?)", [f[3]]).unwrap();
        let mut p = People::default();
        assert_eq!(p.view(&db).unwrap().groups.len(), 2);
        p.set(&db, &f[0..3].iter().map(|&i| (i, Some(Label::Person("A".into())))).collect::<Vec<_>>(), true).unwrap();
        let auto = |p: &mut People| {
            let v = p.view(&db).unwrap();
            let g = v.groups.iter().find(|g| g.name.as_deref() == Some("A")).unwrap();
            let mut a: Vec<i64> = g.faces.iter().filter(|x| x.auto).map(|x| x.id).collect();
            a.sort();
            (a, g.faces.iter().filter(|x| x.ask).count())
        };
        assert_eq!(auto(&mut p), (f[3..9].to_vec(), 0));
        let q = p.quiz_next(&db).unwrap().unwrap();
        assert_eq!((q.kind, q.faces.len(), q.open), ("group", 4, 1));
        p.set(&db, &[(f[8], Some(Label::Not(vec!["A".into()])))], true).unwrap();
        assert_eq!(auto(&mut p), (f[3..8].to_vec(), 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A4.11: ein bestaetigtes Gesicht, das klar zu jemand anderem passt, wird gefragt – einmal
    #[test]
    fn asks_about_wrong_confirmed() {
        let mut e: Vec<Vec<f32>> = (0..5).map(|k| emb(k, &[(0, 1.0)])).collect();
        e.extend((5..10).map(|k| emb(k, &[(10, 1.0)])));
        let (db, dir, f) = db_with("odd", &e);
        let mut p = People::default();
        let name = |ids: &[i64], n: &str| ids.iter().map(|&i| (i, Some(Label::Person(n.into())))).collect::<Vec<_>>();
        let mut a = f[0..5].to_vec();
        a.push(f[9]); // gehoert zu B
        p.set(&db, &name(&a, "A"), true).unwrap();
        p.set(&db, &name(&f[5..9], "B"), true).unwrap();
        let q = p.quiz_next(&db).unwrap().unwrap();
        assert_eq!((q.kind, q.name.as_deref(), q.alt.as_deref(), q.faces[0].id, q.open), ("odd", Some("A"), Some("B"), f[9], 1));
        // auf einem Foto, das der Nutzer nicht sieht: keine Frage
        let others: HashSet<i64> = f[0..9].iter().map(|&i| db.conn().unwrap().query_row("SELECT asset_id FROM face WHERE id=?", [i], |r| r.get(0)).unwrap()).collect();
        assert_eq!(p.view_for(&db, Some(&others)).unwrap().questions, Some(0));
        // „bleibt A“
        p.quiz_skip(&db, &[f[9]], None).unwrap();
        assert!(p.quiz_next(&db).unwrap().is_none());
        p.undo(&db).unwrap();
        // richtiggestellt
        p.set(&db, &name(&[f[9]], "B"), true).unwrap();
        assert!(p.quiz_next(&db).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A4.10, A4.14: ein unsicher zugeordnetes Gesicht wird gefragt – ausser auf einem Foto, das der Nutzer nicht sieht
    #[test]
    fn asks_unsure_only_if_visible() {
        let mut e: Vec<Vec<f32>> = (0..4).map(|k| emb(k, &[(0, 1.0)])).collect();
        e.extend((4..8).map(|k| emb(k, &[(10, 1.0)])));
        e.push(emb(8, &[(0, 0.73), (10, 0.68)])); // A, aber fast so aehnlich wie B
        let (db, dir, f) = db_with("unsure", &e);
        let mut p = People::default();
        for (ids, n) in [(&f[0..4], "A"), (&f[4..8], "B")] {
            p.set(&db, &ids.iter().map(|&i| (i, Some(Label::Person(n.into())))).collect::<Vec<_>>(), true).unwrap();
        }
        let q = p.quiz_next(&db).unwrap().unwrap();
        assert_eq!((q.kind, q.name.as_deref(), q.faces.len(), q.faces[0].id, q.open), ("check", Some("A"), 1, f[8], 1));
        let others: HashSet<i64> = f[0..8].iter().map(|&i| db.conn().unwrap().query_row("SELECT asset_id FROM face WHERE id=?", [i], |r| r.get(0)).unwrap()).collect();
        assert_eq!(p.view_for(&db, Some(&others)).unwrap().questions, Some(0));
        assert!(p.quiz_next_for(&db, Some(&others)).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A4.10: Grenzen fuer „unsicher“ – knapp aehnlich genug, oder eine zweite Person fast gleich aehnlich
    #[test]
    fn unsure_limits() {
        use cluster::unsure;
        assert!(unsure(0.54, 0.0, 0.5) && !unsure(0.56, 0.0, 0.5));
        assert!(unsure(0.8, 0.71, 0.5) && !unsure(0.8, 0.69, 0.5));
    }

    /// A4.13: gelernt wird von selbst und nur aus Bestaetigtem; Korrekturen wirken; geloeschte Fotos bleiben gelernt
    #[test]
    fn learns_by_itself() {
        let mut e: Vec<Vec<f32>> = (0..5).map(|k| emb(k, &[(0, 1.0)])).collect();
        e.push(emb(5, &[(10, 1.0)]));
        let (db, dir, f) = db_with("learn", &e);
        let mut p = People::default();
        let name = |ids: &[i64], n: &str| ids.iter().map(|&i| (i, Some(Label::Person(n.into())))).collect::<Vec<_>>();
        p.set(&db, &name(&[f[0], f[1], f[5]], "A"), true).unwrap();
        p.view(&db).unwrap();
        // drei bestaetigte, nicht die automatisch zugeordneten
        assert_eq!(count(&db, "SELECT COUNT(*) FROM person_lib"), 3);
        // f5 war falsch: auch aus dem Gelernten weg
        p.set(&db, &[(f[5], Some(Label::None))], true).unwrap();
        p.view(&db).unwrap();
        assert_eq!(count(&db, "SELECT COUNT(*) FROM person_lib"), 2);
        // Fotos der bestaetigten geloescht: die uebrigen werden weiter erkannt
        db.conn().unwrap().execute("DELETE FROM asset WHERE id IN (SELECT asset_id FROM face WHERE id IN (?,?))", (f[0], f[1])).unwrap();
        let mut n = People::default();
        let v = n.view(&db).unwrap();
        assert_eq!(v.groups.iter().find(|g| g.name.as_deref() == Some("A")).map(|g| g.faces.len()), Some(3));
        assert_eq!(count(&db, "SELECT COUNT(*) FROM person_lib"), 2);
        // alle Namen loeschen: auch Gelerntes, sonst kaeme A wieder
        n.reset(&db).unwrap();
        assert!(People::default().view(&db).unwrap().groups.iter().all(|g| g.name.is_none()));
        assert_eq!(count(&db, "SELECT COUNT(*) FROM person_lib"), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
