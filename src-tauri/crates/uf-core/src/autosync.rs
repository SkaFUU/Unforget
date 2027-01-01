// A4.18: Automatisch zugeordnete Personen fuer das Handy. Es erkennt Gesichter nicht selbst, und im Protokoll (change)
// stehen nur Namen von Hand. Das Handy holt deshalb nach jedem Austausch den Stand des PCs/Servers.
//
// Fotos sind nach den ersten zwei Zeichen ihrer Pruefsumme in Faecher geteilt, jedes mit einer Kennung ueber seinen
// Inhalt. Das Handy fragt erst mit den Kennungen, die es kennt, dann nur nach den geaenderten Faechern und darin nur
// nach seinen eigenen Fotos. Weil immer der ganze Stand eines Faches gilt, folgen Entfernen, Umbenennen und geaenderte
// Rechte von selbst.
//
// Am Handy steht die Zuordnung in face_auto, nie in face_label: Sie geht nie als Bestaetigung zurueck.
use crate::changes;
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

/// so viele Fotos je Anfrage
const CHUNK: usize = 5000;
/// so viele Zeichen der Pruefsumme nennt das Handy je Foto
const SHORT: usize = 12;

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct Ask {
    /// Fach -> bekannte Kennung („“ = neu holen)
    #[serde(default)]
    pub sums: BTreeMap<String, String>,
    /// Fach -> Fotos am Handy (Anfang der Pruefsumme)
    #[serde(default)]
    pub get: BTreeMap<String, Vec<String>>,
}

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct Reply {
    /// Antwort auf sums: diese Faecher haben sich geaendert
    #[serde(default)]
    pub changed: Vec<String>,
    /// Antwort auf get
    #[serde(default)]
    pub buckets: BTreeMap<String, Bucket>,
}

#[derive(Serialize, Deserialize, Debug, Default, Clone)]
pub struct Bucket {
    pub sum: String,
    pub faces: Vec<AutoFace>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct AutoFace {
    pub hash: String,
    pub idx: i64,
    pub person: String,
    /// Lage im Foto: x, y, Breite, Hoehe
    #[serde(rename = "box")]
    pub rect: [f64; 4],
}

fn short(h: &str) -> &str {
    h.get(..SHORT).unwrap_or(h)
}
fn bucket_of(h: &str) -> &str {
    h.get(..2).unwrap_or(h)
}
fn digest(h: &blake3::Hasher) -> String {
    h.finalize().to_hex()[..16].to_string()
}

// ---------- PC / Server ----------

/// faces: automatisch zugeordnete Gesichter der Einteilung (None = noch keine). busy: Es wird noch sortiert – Faecher, in
/// denen die Einteilung der Datenbank hinterherhinkt (gerade umbenannt, entfernt, geloescht), bleiben in der Antwort
/// weg, das Handy behaelt dort seinen Stand und fragt nach dem Sortieren wieder.
pub fn answer(c: &Connection, scope: Option<&crate::nas::Scope>, faces: Option<Vec<(i64, String)>>, busy: bool, ask: &Ask) -> Result<Reply> {
    let mut out = Reply::default();
    let Some(faces) = faces else { return Ok(out) };
    let vis = match scope.filter(|s| !s.admin) {
        Some(s) => Some(s.visible_ids(c)?),
        None => None,
    };
    let of: HashMap<i64, String> = faces.into_iter().collect();
    let labeled: HashSet<i64> = c.prepare("SELECT face_id FROM face_label")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let rejected: HashSet<(i64, String)> =
        c.prepare("SELECT r.face_id, p.name FROM face_reject r JOIN person p ON p.id=r.person_id")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    // wer hier von Hand benannt ist; sonst kennt ihn nur das Gelernte – waehrend des Sortierens koennte er geloescht sein
    let named: HashSet<String> =
        c.prepare("SELECT DISTINCT p.name FROM face_label l JOIN person p ON p.id=l.person_id WHERE l.state='confirmed'")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let known: HashSet<String> = c.prepare("SELECT name FROM person")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let wanted = |b: &str| ask.sums.contains_key(b) || ask.get.contains_key(b);
    let mut all: BTreeMap<String, Vec<AutoFace>> = BTreeMap::new();
    let mut hold: HashSet<String> = HashSet::new();
    let mut st = c.prepare("SELECT f.id, f.asset_id, a.hash, f.idx, f.x, f.y, f.w, f.h FROM face f JOIN asset a ON a.id=f.asset_id WHERE a.area='photos' AND a.hidden=0")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let Some(person) = of.get(&id) else { continue };
        let hash: String = r.get(2)?;
        let b = bucket_of(&hash);
        if !wanted(b) || vis.as_ref().is_some_and(|v| !v.contains(&r.get::<_, i64>(1).unwrap_or(0))) {
            continue;
        }
        let gone = labeled.contains(&id) || !known.contains(person) || rejected.contains(&(id, person.clone()));
        if gone || busy && !named.contains(person) {
            if busy {
                hold.insert(b.to_string());
            }
            continue;
        }
        let n = |i: usize| -> f64 { r.get::<_, Option<f64>>(i).ok().flatten().unwrap_or(0.0) };
        let rect = [n(4), n(5), n(6), n(7)];
        all.entry(b.to_string()).or_default().push(AutoFace { idx: r.get(3)?, person: person.clone(), rect, hash });
    }
    for v in all.values_mut() {
        v.sort_by(|a, b| (&a.hash, a.idx).cmp(&(&b.hash, b.idx)));
    }
    let sum = |b: &str| {
        let mut h = blake3::Hasher::new();
        for f in all.get(b).into_iter().flatten() {
            h.update(format!("{}#{}\t{}\t{:?}\n", f.hash, f.idx, f.person, f.rect).as_bytes());
        }
        digest(&h)
    };
    out.changed = ask.sums.iter().filter(|(b, s)| !hold.contains(*b) && sum(b) != **s).map(|(b, _)| b.clone()).collect();
    for (b, photos) in ask.get.iter().filter(|(b, _)| !hold.contains(*b)) {
        let photos: HashSet<&str> = photos.iter().map(|s| s.as_str()).collect();
        let faces = all.get(b).into_iter().flatten().filter(|f| photos.contains(short(&f.hash))).cloned().collect();
        out.buckets.insert(b.clone(), Bucket { sum: sum(b), faces });
    }
    Ok(out)
}

// ---------- Handy ----------

/// Fach am Handy: seine Fotos und deren Kennung
struct Own {
    photos: Vec<String>,
    digest: String,
}

fn own(c: &Connection) -> Result<BTreeMap<String, Own>> {
    let mut m: BTreeMap<String, (Vec<String>, blake3::Hasher)> = BTreeMap::new();
    let mut st = c.prepare("SELECT hash, id FROM asset WHERE area='photos' ORDER BY hash, id")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let (hash, id): (String, i64) = (r.get(0)?, r.get(1)?);
        let e = m.entry(bucket_of(&hash).to_string()).or_default();
        // auch die Nummer: ein neu eingelesenes Foto hat seine Gesichter verloren
        e.1.update(format!("{hash}:{id}\n").as_bytes());
        e.0.push(short(&hash).to_string());
    }
    Ok(m.into_iter().map(|(b, (photos, h))| (b, Own { photos, digest: digest(&h) })).collect())
}

/// Zuordnungen je Fach – fehlt eine, wird das Fach neu geholt
fn counts(c: &Connection) -> Result<HashMap<String, i64>> {
    Ok(c.prepare("SELECT substr(a.hash, 1, 2), COUNT(*) FROM face_auto u JOIN face f ON f.id=u.face_id JOIN asset a ON a.id=f.asset_id GROUP BY 1")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?)
}

/// Stand vom PC/Server holen und uebernehmen; ask = eine Anfrage dorthin. pushed: so weit hat er das Protokoll des
/// Handys. any: Es hat sich etwas geaendert – gilt auch, wenn die Verbindung nach einem Teil abreisst (Err).
pub fn fetch(c: &mut Connection, pushed: i64, any: &mut bool, ask: impl Fn(&Ask) -> Result<Reply>) -> Result<()> {
    let own = own(c)?;
    let have = counts(c)?;
    let mut sums: BTreeMap<String, String> = own.keys().map(|b| (b.clone(), String::new())).collect();
    {
        let mut st = c.prepare("SELECT bucket, sum, own FROM auto_sum")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let (b, sum, was): (String, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
            if let Some(o) = own.get(&b) {
                if was == format!("{}:{}", o.digest, have.get(&b).copied().unwrap_or(0)) {
                    sums.insert(b, sum);
                }
            }
        }
    }
    if sums.is_empty() {
        return Ok(());
    }
    let changed = ask(&Ask { sums, ..Default::default() })?.changed;
    let mut todo = changed.iter().filter(|b| own.contains_key(*b)).peekable();
    while todo.peek().is_some() {
        let mut get = BTreeMap::new();
        let mut n = 0;
        while let Some(b) = todo.next_if(|b| n == 0 || n + own[*b].photos.len() <= CHUNK) {
            n += own[b].photos.len();
            get.insert(b.clone(), own[b].photos.clone());
        }
        let r = ask(&Ask { get, ..Default::default() })?;
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // inzwischen hier umbenannt: Der Stand kennt den neuen Namen noch nicht, der naechste Austausch holt ihn
        if tx.query_row("SELECT EXISTS(SELECT 1 FROM change WHERE kind='person_rename' AND seq>? AND device=?)", params![pushed, changes::device(&tx)?], |r| r.get(0))? {
            return Ok(());
        }
        for (b, v) in &r.buckets {
            if let Some(o) = own.get(b) {
                *any |= apply(&tx, b, &o.digest, v)?;
            }
        }
        crate::people::cleanup(&tx)?;
        tx.commit()?;
    }
    Ok(())
}

/// Ein Fach uebernehmen: genau diese Zuordnungen gelten. Gesichter, die es hier nicht gibt, kommen ohne Merkmale dazu
/// (wie benannte, sync.rs).
fn apply(c: &Connection, b: &str, digest: &str, v: &Bucket) -> Result<bool> {
    let mut old: HashMap<i64, i64> = c
        .prepare_cached("SELECT u.face_id, u.person_id FROM face_auto u JOIN face f ON f.id=u.face_id JOIN asset a ON a.id=f.asset_id WHERE substr(a.hash, 1, 2)=?")?
        .query_map([b], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let (mut any, mut n) = (false, 0);
    for f in v.faces.iter().filter(|f| bucket_of(&f.hash) == b && !f.person.trim().is_empty()) {
        let Some(asset): Option<i64> = c.prepare_cached("SELECT id FROM asset WHERE hash=? AND area='photos'")?.query_row([&f.hash], |r| r.get(0)).optional()? else { continue };
        // eigene Gesichtserkennung geht vor
        if c.prepare_cached("SELECT 1 FROM face WHERE asset_id=? AND length(emb)>=16")?.exists([asset])? {
            continue;
        }
        let face: Option<i64> = c.prepare_cached("SELECT id FROM face WHERE asset_id=? AND idx=?")?.query_row([asset, f.idx], |r| r.get(0)).optional()?;
        let [x, y, w, h] = f.rect;
        let face = match face {
            Some(id) => {
                c.prepare_cached("UPDATE face SET x=?2, y=?3, w=?4, h=?5 WHERE id=?1 AND model_ver=0")?.execute(params![id, x, y, w, h])?;
                id
            }
            None => {
                c.prepare_cached("INSERT INTO face(asset_id, idx, x, y, w, h, score, q, emb, model_ver) VALUES(?1,?2,?3,?4,?5,?6,1,1,x'',0)")?
                    .execute(params![asset, f.idx, x, y, w, h])?;
                c.last_insert_rowid()
            }
        };
        let person = person(c, &f.person)?;
        any |= old.remove(&face) != Some(person);
        c.prepare_cached("INSERT OR REPLACE INTO face_auto(face_id, person_id) VALUES(?,?)")?.execute([face, person])?;
        n += 1;
    }
    for id in old.keys() {
        any = true;
        c.execute("DELETE FROM face_auto WHERE face_id=?", [id])?;
        c.execute(
            "DELETE FROM face WHERE id=?1 AND model_ver=0 AND length(emb)=0
               AND NOT EXISTS(SELECT 1 FROM face_label WHERE face_id=?1) AND NOT EXISTS(SELECT 1 FROM face_reject WHERE face_id=?1)",
            [id],
        )?;
    }
    c.execute("INSERT OR REPLACE INTO auto_sum(bucket, sum, own) VALUES(?,?,?)", params![b, v.sum, format!("{digest}:{n}")])?;
    Ok(any)
}

/// Person, neu angelegt mit „Fertig“ aus dem Protokoll (der Eintrag kann vor ihr angekommen sein)
fn person(c: &Connection, name: &str) -> Result<i64> {
    if let Some(id) = c.prepare_cached("SELECT id FROM person WHERE name=?")?.query_row([name], |r| r.get(0)).optional()? {
        return Ok(id);
    }
    let id = crate::people::person_id(c, name)?;
    c.execute("UPDATE person SET done=1 WHERE id=? AND EXISTS(SELECT 1 FROM change WHERE kind='person' AND key=? AND json_extract(value, '$.done')=1)", params![id, name])?;
    Ok(id)
}

/// Zuordnungen fuer den Lauf (people::run)
pub(crate) fn load(c: &Connection) -> Result<Vec<(i64, String)>> {
    Ok(c.prepare("SELECT u.face_id, p.name FROM face_auto u JOIN person p ON p.id=u.person_id")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?)
}

/// Person hier umbenannt: ihre Faecher beim naechsten Austausch neu holen (gilt am Ende doch der alte Name, haette der PC
/// dieselbe Kennung wie vorher)
pub(crate) fn stale(c: &Connection, person: i64) -> Result<()> {
    c.execute(
        "UPDATE auto_sum SET sum='' WHERE bucket IN (SELECT substr(a.hash, 1, 2) FROM face_auto u JOIN face f ON f.id=u.face_id JOIN asset a ON a.id=f.asset_id WHERE u.person_id=?)",
        [person],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cluster::Label;
    use crate::db::Db;
    use crate::people::People;

    fn open(name: &str) -> (Db, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("uf-auto-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("u.db")).unwrap();
        db.conn().unwrap().execute("INSERT INTO root(id, path, added) VALUES(1, '/fotos', 1)", []).unwrap();
        (db, dir)
    }
    fn photo(c: &Connection, hash: &str) -> i64 {
        c.execute(
            "INSERT INTO asset(hash, size, kind, ext, name, mtime, taken_at, day, created, updated) VALUES(?, 1, 'photo', 'jpg', 'x.jpg', 1, 1700000000000, 20231114, 1, 1)",
            [hash],
        )
        .unwrap();
        let a = c.last_insert_rowid();
        c.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(?1, 1, ?2, '', 1, 1)", params![a, format!("{hash}.jpg")]).unwrap();
        a
    }
    fn face(c: &Connection, asset: i64, idx: i64) -> i64 {
        let emb = vec![1f32; 128];
        c.execute("INSERT INTO face(asset_id, idx, x, y, w, h, score, q, emb, model_ver) VALUES(?, ?, 0.1, 0.2, 0.3, 0.4, 1, 1, ?, 1)", params![asset, idx, crate::index::emb_to_blob(&emb)]).unwrap();
        c.last_insert_rowid()
    }
    fn name(c: &Connection, face: i64, n: Option<&str>) {
        crate::people::write_label(c, face, n.map(|n| Label::Person(n.into())).as_ref()).unwrap();
    }
    fn names(db: &Db) -> Vec<(String, usize)> {
        let mut v = People::default().names(db).unwrap();
        v.sort();
        v
    }
    fn n(c: &Connection, sql: &str) -> i64 {
        c.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    /// PC mit vier Fotos von Oma (das erste benannt, die anderen automatisch), Handy mit drei davon
    struct Set {
        pc: Db,
        ph: Db,
        auto: Vec<(i64, String)>,
        dirs: [std::path::PathBuf; 2],
    }
    impl Set {
        fn new(t: &str) -> Set {
            let ((pc, a), (ph, b)) = (open(&format!("{t}-pc")), open(&format!("{t}-ph")));
            let mut auto = vec![];
            {
                let (c, p) = (pc.conn().unwrap(), ph.conn().unwrap());
                for (i, h) in ["aa1", "aa2", "bb3", "cc4"].into_iter().enumerate() {
                    let f = { let x = photo(&c, h); face(&c, x, 0) };
                    if i == 0 {
                        name(&c, f, Some("Oma"));
                    } else {
                        auto.push((f, "Oma".to_string()));
                    }
                    if i < 3 {
                        photo(&p, h);
                    }
                }
            }
            Set { pc, ph, auto, dirs: [a, b] }
        }
        fn get(&self, busy: bool, scope: Option<&crate::nas::Scope>) -> (bool, usize) {
            let asked = std::cell::Cell::new(0);
            let c = self.pc.conn().unwrap();
            let mut any = false;
            fetch(&mut self.ph.conn().unwrap(), i64::MAX, &mut any, |a| {
                asked.set(asked.get() + a.get.len());
                answer(&c, scope, Some(self.auto.clone()), busy, a)
            })
            .unwrap();
            (any, asked.get())
        }
        /// Protokoll von – nach
        fn log(&self, from: &Db, to: &Db) {
            let l = changes::since(&from.conn().unwrap(), 0).unwrap();
            crate::sync::merge(&mut to.conn().unwrap(), &l).unwrap();
        }
    }
    impl Drop for Set {
        fn drop(&mut self) {
            for d in &self.dirs {
                let _ = std::fs::remove_dir_all(d);
            }
        }
    }

    #[test]
    fn phone_shows_auto_and_follows() {
        let mut s = Set::new("follow");
        s.log(&s.pc, &s.ph);
        assert_eq!(names(&s.ph), [("Oma".into(), 1)], "nur der Name von Hand");
        assert_eq!(s.get(false, None), (true, 2));
        assert_eq!(names(&s.ph), [("Oma".into(), 3)]);
        // nichts geaendert: keine zweite Anfrage
        assert_eq!(s.get(false, None), (false, 0));
        let c = s.ph.conn().unwrap();
        // automatisch bleibt automatisch: keine Zuordnung von Hand, nichts im Protokoll
        assert_eq!((n(&c, "SELECT COUNT(*) FROM face_label"), n(&c, "SELECT COUNT(*) FROM change WHERE kind='face'")), (1, 1));
        let v = People::default().view(&s.ph).unwrap();
        assert_eq!(v.groups[0].faces.iter().filter(|f| f.auto).count(), 2);
        // Foto kommt spaeter aufs Handy
        photo(&c, "cc4");
        assert_eq!(s.get(false, None), (true, 1));
        assert_eq!(names(&s.ph), [("Oma".into(), 4)]);
        // am PC faellt eines weg, eines gehoert jetzt jemand anderem
        s.auto.remove(0);
        s.auto[0].1 = "Opa".into();
        crate::people::person_id(&s.pc.conn().unwrap(), "Opa").unwrap();
        assert_eq!(s.get(false, None), (true, 2));
        assert_eq!(names(&s.ph), [("Oma".into(), 2), ("Opa".into(), 1)]);
        assert_eq!(n(&c, "SELECT COUNT(*) FROM face"), 3, "Platzhalter weg");
        // alles weg: Personen ohne Foto verschwinden
        s.auto.clear();
        s.get(false, None);
        assert_eq!(names(&s.ph), [("Oma".into(), 1)]);
    }

    #[test]
    fn own_label_wins_and_undo() {
        let s = Set::new("own");
        s.log(&s.pc, &s.ph);
        s.get(false, None);
        let c = s.ph.conn().unwrap();
        let f: i64 = c.query_row("SELECT f.id FROM face f JOIN asset a ON a.id=f.asset_id WHERE a.hash='aa2'", [], |r| r.get(0)).unwrap();
        let mut p = People::default();
        p.view(&s.ph).unwrap();
        p.set(&s.ph, &[(f, Some(Label::Not(vec!["Oma".into()])))], true).unwrap();
        assert_eq!(p.names(&s.ph).unwrap(), [("Oma".to_string(), 2)]);
        p.undo(&s.ph).unwrap();
        assert_eq!(p.names(&s.ph).unwrap(), [("Oma".to_string(), 3)]);
        p.set(&s.ph, &[(f, Some(Label::Person("Tante".into())))], true).unwrap();
        let mut v = p.names(&s.ph).unwrap();
        v.sort();
        assert_eq!(v, [("Oma".to_string(), 2), ("Tante".to_string(), 1)]);
        // der Name von Hand geht zum PC; dort ist das Gesicht nicht mehr automatisch
        s.log(&s.ph, &s.pc);
        assert!(s.get(false, None).0);
        assert_eq!(names(&s.ph).len(), 2);
        // Gesicht inzwischen entfernt (Abgleich): Rueckgaengig scheitert nicht
        c.execute("DELETE FROM face WHERE id=?", [f]).unwrap();
        assert_eq!(p.undo(&s.ph).unwrap(), 0, "nichts zurueckgenommen");
    }

    /// Am PC inzwischen alle Namen geloescht: „Rueckgaengig“ am Handy meldet keinen Erfolg
    #[test]
    fn undo_after_reset_elsewhere() {
        let mut s = Set::new("undo0");
        s.log(&s.pc, &s.ph);
        s.get(false, None);
        let c = s.ph.conn().unwrap();
        let f: i64 = c.query_row("SELECT f.id FROM face f JOIN asset a ON a.id=f.asset_id WHERE a.hash='aa2'", [], |r| r.get(0)).unwrap();
        let (mut named, mut renamed, mut merged) = (People::default(), People::default(), People::default());
        named.view(&s.ph).unwrap();
        named.set(&s.ph, &[(f, Some(Label::Person("Tante".into())))], true).unwrap();
        renamed.rename(&s.ph, "Oma", "Uroma").unwrap();
        merged.rename(&s.ph, "Uroma", "Tante").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        s.log(&s.ph, &s.pc);
        std::thread::sleep(std::time::Duration::from_millis(5));
        People::default().reset(&s.pc).unwrap();
        s.auto.clear();
        s.log(&s.pc, &s.ph);
        s.get(false, None);
        assert!(names(&s.ph).is_empty());
        assert_eq!((merged.undo(&s.ph).unwrap(), renamed.undo(&s.ph).unwrap(), named.undo(&s.ph).unwrap()), (0, 0, 0));
        assert!(names(&s.ph).is_empty());
        // Gesicht noch da, der Name aber am PC schon entfernt
        let s = Set::new("undo0b");
        s.log(&s.pc, &s.ph);
        s.get(false, None);
        let f: i64 = s.ph.conn().unwrap().query_row("SELECT f.id FROM face f JOIN asset a ON a.id=f.asset_id WHERE a.hash='aa2'", [], |r| r.get(0)).unwrap();
        let mut p = People::default();
        p.set(&s.ph, &[(f, Some(Label::Person("Tante".into())))], true).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        s.log(&s.ph, &s.pc);
        std::thread::sleep(std::time::Duration::from_millis(5));
        name(&s.pc.conn().unwrap(), s.auto[0].0, None);
        s.log(&s.pc, &s.ph);
        assert_eq!(names(&s.ph), [("Oma".into(), 3)]);
        assert_eq!(p.undo(&s.ph).unwrap(), 0);
        assert_eq!(names(&s.ph), [("Oma".into(), 3)]);
    }

    /// Umbenennen und Zusammenlegen, vom PC schon ueberholt: kein Erfolg, auch nicht mit Geburtstag
    #[test]
    fn undo_rename_overtaken() {
        let wait = || std::thread::sleep(std::time::Duration::from_millis(5));
        // PC danach: 0 alle Namen löschen, 1 dazu neu benennen, 2 Gesicht zurückbenennen, 3 Person zurückbenennen
        for i in 0..16 {
            let (merge, birth, pc) = (i & 1 > 0, i & 2 > 0, i >> 2);
            let mut s = Set::new(&format!("undoren{i}"));
            let (c, p) = (s.pc.conn().unwrap(), s.ph.conn().unwrap());
            let opa = { let a = photo(&c, "dd5"); face(&c, a, 0) };
            photo(&p, "dd5");
            name(&c, opa, Some("Opa"));
            if birth {
                People::default().set_birth(&s.pc, "Opa", Some("1950-01-02")).unwrap();
            }
            s.log(&s.pc, &s.ph);
            s.get(false, None);
            let new = if merge { "Oma" } else { "Uropa" };
            let mut ph = People::default();
            ph.rename(&s.ph, "Opa", new).unwrap();
            wait();
            s.log(&s.ph, &s.pc);
            wait();
            if pc < 2 {
                People::default().reset(&s.pc).unwrap();
                s.auto.clear();
                wait();
            }
            match pc {
                1 | 2 => name(&c, opa, Some("Opa")),
                3 => People::default().rename(&s.pc, new, "Opa").unwrap(),
                _ => {}
            }
            s.log(&s.pc, &s.ph);
            s.get(false, None);
            let before = names(&s.ph);
            assert_eq!(ph.undo_step(&s.ph).unwrap(), Some(0), "Fall {i}");
            assert_eq!(ph.undo_step(&s.ph).unwrap(), None, "kein Schritt mehr");
            assert_eq!(names(&s.ph), before, "Fall {i}");
        }
        // nicht ueberholt: zaehlt weiter
        for merge in [false, true] {
            let s = Set::new(&format!("undorenok{merge}"));
            let p = s.ph.conn().unwrap();
            let f = { let a = photo(&p, "dd5"); face(&p, a, 0) };
            name(&p, f, Some("Opa"));
            s.log(&s.pc, &s.ph);
            s.get(false, None);
            let mut ph = People::default();
            ph.rename(&s.ph, "Opa", if merge { "Oma" } else { "Uropa" }).unwrap();
            assert_eq!(ph.undo(&s.ph).unwrap(), 1);
            assert_eq!(names(&s.ph), [("Oma".into(), 3), ("Opa".into(), 1)]);
        }
    }

    /// Verbindung reisst nach dem ersten Teil ab: das Uebernommene wird gemeldet, der Rest kommt beim naechsten Mal
    #[test]
    fn partial_fetch_reports_change() {
        let s = Set::new("partial");
        s.log(&s.pc, &s.ph);
        {
            // Fach bb so gross, dass es einen eigenen Teil braucht
            let c = s.ph.conn().unwrap();
            let tx = c.unchecked_transaction().unwrap();
            for i in 0..CHUNK {
                tx.execute("INSERT INTO asset(hash, size, kind, ext, name, mtime, taken_at, day, created, updated) VALUES(?, 1, 'photo', 'jpg', 'x.jpg', 1, 1, 19700101, 1, 1)", [format!("bbx{i}")]).unwrap();
            }
            tx.commit().unwrap();
        }
        let c = s.pc.conn().unwrap();
        let (mut any, parts) = (false, std::cell::Cell::new(0));
        let r = fetch(&mut s.ph.conn().unwrap(), i64::MAX, &mut any, |a| {
            if !a.get.is_empty() {
                parts.set(parts.get() + 1);
                anyhow::ensure!(parts.get() < 2, "Verbindung weg");
            }
            answer(&c, None, Some(s.auto.clone()), false, a)
        });
        assert!(r.is_err() && any);
        assert_eq!(names(&s.ph), [("Oma".into(), 2)], "erster Teil da");
        assert_eq!(s.get(false, None), (true, 1));
        assert_eq!(names(&s.ph), [("Oma".into(), 3)]);
    }

    /// Umbenannt, waehrend die Antwort unterwegs ist: der alte Name kommt nicht zurueck
    #[test]
    fn renamed_while_fetching() {
        let s = Set::new("race");
        s.log(&s.pc, &s.ph);
        s.get(false, None);
        // am PC faellt ein Foto weg, damit etwas zu holen ist
        let auto = vec![s.auto[1].clone()];
        let pushed = n(&s.ph.conn().unwrap(), "SELECT COALESCE(MAX(seq), 0) FROM change");
        let (c, mut any) = (s.pc.conn().unwrap(), false);
        fetch(&mut s.ph.conn().unwrap(), pushed, &mut any, |a| {
            let r = answer(&c, None, Some(auto.clone()), false, a);
            if !a.get.is_empty() {
                People::default().rename(&s.ph, "Oma", "Uroma").unwrap();
            }
            r
        })
        .unwrap();
        assert!(!any);
        assert_eq!(names(&s.ph), [("Uroma".into(), 3)]);
    }

    /// Umbenannt, aber am PC gilt weiter der alte Name (dieselbe Kennung wie vorher): das Handy holt ihn trotzdem wieder
    #[test]
    fn stale_after_rename() {
        // am Handy
        let s = Set::new("stale1");
        s.log(&s.pc, &s.ph);
        s.get(false, None);
        let mut p = People::default();
        p.rename(&s.ph, "Oma", "Uroma").unwrap();
        s.get(false, None);
        assert_eq!(names(&s.ph), [("Oma".into(), 2), ("Uroma".into(), 1)]);
        // ueber das Protokoll, am PC gleich wieder zurueck
        let s = Set::new("stale2");
        s.log(&s.pc, &s.ph);
        s.get(false, None);
        std::thread::sleep(std::time::Duration::from_millis(5));
        People::default().rename(&s.pc, "Oma", "Uroma").unwrap();
        s.log(&s.pc, &s.ph);
        assert_eq!(names(&s.ph), [("Uroma".into(), 3)]);
        People::default().rename(&s.pc, "Uroma", "Oma").unwrap();
        s.get(false, None);
        assert_eq!(names(&s.ph), [("Oma".into(), 2), ("Uroma".into(), 1)]);
        // Zusammenlegen am Handy zurueckgenommen, am PC gilt es schon
        let mut s = Set::new("stale3");
        s.log(&s.pc, &s.ph);
        s.get(false, None);
        for c in [s.pc.conn().unwrap(), s.ph.conn().unwrap()] {
            let t = { let a = photo(&c, "dd5"); face(&c, a, 0) };
            name(&c, t, Some("Tante"));
        }
        let mut p = People::default();
        p.rename(&s.ph, "Oma", "Tante").unwrap();
        for a in &mut s.auto {
            a.1 = "Tante".into();
        }
        s.get(false, None);
        assert_eq!(names(&s.ph), [("Tante".into(), 4)]);
        p.undo(&s.ph).unwrap();
        assert_eq!(names(&s.ph), [("Oma".into(), 3), ("Tante".into(), 1)]);
        s.get(false, None);
        assert_eq!(names(&s.ph), [("Oma".into(), 1), ("Tante".into(), 3)]);
    }

    #[test]
    fn rename_on_phone_and_while_sorting() {
        let mut s = Set::new("rename");
        s.log(&s.pc, &s.ph);
        s.get(false, None);
        People::default().rename(&s.ph, "Oma", "Uroma").unwrap();
        assert_eq!(names(&s.ph), [("Uroma".into(), 3)]);
        std::thread::sleep(std::time::Duration::from_millis(5));
        s.log(&s.ph, &s.pc);
        // der PC sortiert noch und kennt in der Einteilung nur „Oma“: das Handy behaelt seinen Stand
        s.get(true, None);
        assert_eq!(names(&s.ph), [("Uroma".into(), 3)]);
        for a in &mut s.auto {
            a.1 = "Uroma".into();
        }
        s.get(false, None);
        assert_eq!(names(&s.ph), [("Uroma".into(), 3)]);
        // am PC zusammengelegt: kommt ueber das Protokoll, auch fuer die automatischen
        let mut p = People::default();
        p.rename(&s.pc, "Uroma", "Oma").unwrap();
        s.log(&s.pc, &s.ph);
        assert_eq!(names(&s.ph), [("Oma".into(), 3)]);
        // zusammenlegen und zuruecknehmen am Handy
        let c = s.ph.conn().unwrap();
        let t = { let a = photo(&c, "dd5"); face(&c, a, 0) };
        name(&c, t, Some("Tante"));
        let mut p = People::default();
        p.rename(&s.ph, "Oma", "Tante").unwrap();
        assert_eq!(names(&s.ph), [("Tante".into(), 4)]);
        p.undo(&s.ph).unwrap();
        assert_eq!(names(&s.ph), [("Oma".into(), 3), ("Tante".into(), 1)]);
    }

    #[test]
    fn deleted_names_do_not_come_back_while_sorting() {
        let s = Set::new("reset");
        s.log(&s.pc, &s.ph);
        s.get(false, None);
        let mut p = People::default();
        p.reset(&s.ph).unwrap();
        assert!(names(&s.ph).is_empty());
        std::thread::sleep(std::time::Duration::from_millis(5));
        s.log(&s.ph, &s.pc);
        s.get(true, None);
        assert!(names(&s.ph).is_empty());
    }

    /// am PC benannt und wieder zurueckgenommen, waehrend das Handy weg war: die Kennung ist dieselbe wie vorher
    #[test]
    fn named_and_undone_keeps_auto() {
        let s = Set::new("undone");
        s.log(&s.pc, &s.ph);
        s.get(false, None);
        let c = s.pc.conn().unwrap();
        name(&c, s.auto[0].0, Some("Oma"));
        std::thread::sleep(std::time::Duration::from_millis(5));
        name(&c, s.auto[0].0, None);
        s.log(&s.pc, &s.ph);
        assert_eq!(names(&s.ph), [("Oma".into(), 3)], "schon vor dem Holen: das Gesicht bleibt");
        s.get(false, None);
        assert_eq!(names(&s.ph), [("Oma".into(), 3)]);
    }

    /// Ein nur automatisch bekannter Mensch laesst sich am Handy umbenennen; „Fertig“ kommt mit
    #[test]
    fn auto_only_person() {
        let s = Set::new("only");
        let c = s.ph.conn().unwrap();
        c.execute("UPDATE asset SET hash='zz9' WHERE hash='aa1'", []).unwrap();
        People::default().set_done(&s.pc, "Oma", true).unwrap();
        s.log(&s.pc, &s.ph);
        assert!(names(&s.ph).is_empty());
        s.get(false, None);
        assert_eq!(names(&s.ph), [("Oma".into(), 2)]);
        assert_eq!(n(&c, "SELECT done FROM person WHERE name='Oma'"), 1);
        std::thread::sleep(std::time::Duration::from_millis(5));
        People::default().rename(&s.ph, "Oma", "Uroma").unwrap();
        s.log(&s.ph, &s.pc);
        assert_eq!(names(&s.pc)[0].0, "Uroma");
    }

    #[test]
    fn member_gets_only_visible() {
        let s = Set::new("member");
        {
            let c = s.pc.conn().unwrap();
            c.execute("INSERT INTO root(id, path, added) VALUES(2, '/geheim', 1)", []).unwrap();
            c.execute("UPDATE file SET root_id=2 WHERE rel_path='bb3.jpg'", []).unwrap();
        }
        let scope = {
            let c = s.pc.conn().unwrap();
            let root = std::env::temp_dir().join("uf-auto-fotos").to_string_lossy().into_owned();
            c.execute("UPDATE root SET path=? WHERE id=1", [&root]).unwrap();
            let id = crate::nas::save_share(&c, None, "Fotos", &root, true, true, true, None).unwrap();
            crate::nas::set_right(&c, id, 2, 1).unwrap();
            crate::nas::Scope::load(&c, 2, false).unwrap()
        };
        s.get(false, Some(&scope));
        assert_eq!(names(&s.ph), [("Oma".into(), 1)], "nur aa2, bb3 ist nicht sichtbar");
        // wieder alles: kommt dazu, und mit Entzug wieder weg
        s.get(false, None);
        assert_eq!(names(&s.ph), [("Oma".into(), 2)]);
        s.get(false, Some(&scope));
        assert_eq!(names(&s.ph), [("Oma".into(), 1)]);
    }
}
