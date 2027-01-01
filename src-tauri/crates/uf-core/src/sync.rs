// Abgleich PC <-> Handy, Kern: Aenderungen eines anderen Geraets uebernehmen.
// Regeln (vom Benutzer festgelegt): Angaben in beide Richtungen, die neuere Aenderung gewinnt (gleich alt: die
// Geraetekennung entscheidet, damit beide Seiten gleich entscheiden). Fotos wandern nur vom Handy zum PC (eigener
// Schritt); was am Handy geloescht wird, bleibt am PC â€“ Loeschen steht deshalb nicht im Protokoll.
// Jede uebernommene Aenderung steht danach mit Zeit und Geraet des Absenders im eigenen Protokoll (change), so
// geht sie an weitere Geraete weiter und kommt nicht als â€žneuerâ€œ zurueck.
// Ziele, die es hier (noch) nicht gibt â€“ z. B. ein Foto, das erst spaeter vom Handy kommt â€“, bleiben im Protokoll
// und werden mit reapply() nachgeholt, sobald das Foto eingelesen ist.
use crate::changes::Change;
use crate::db;
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashSet;

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Merged {
    /// uebernommen und angewandt
    pub taken: usize,
    /// eigene Aenderung war neuer (oder gleich)
    pub kept: usize,
    /// gemerkt, Ziel fehlt hier noch (Foto, Gesicht, Album)
    pub pending: usize,
}

/// Von wem die Aenderungen kommen und wie viel vom eigenen Protokoll er schon hat. Im Protokoll stehen Personen mit
/// ihrem Namen: Hat hier inzwischen jemand umbenannt und der andere weiss es noch nicht, meint er mit dem alten Namen
/// dieselbe Person (Side::today), und benennt er um, gilt das auch fuer hier Vergebenes, das er noch nicht kennt (Side::carry).
pub struct Side {
    /// Stand (seq) des eigenen Protokolls, den der andere hat; i64::MAX = unbekannt, dann wird nichts umgeschrieben
    known: i64,
    /// Handy: eigene Kennung; PC/Server: Kennung des Handys
    device: String,
    /// PC/Server: verteilt auch, was andere Geraete geaendert haben
    hub: bool,
    /// Umbenennungen, die der andere noch nicht kennt, der Reihe nach (seq, alt, neu)
    renames: RefCell<Vec<(i64, String, String)>>,
    /// letzte Umbenennung des anderen, wenn sie umgeschrieben wurde: (Name hier, Name bei ihm)
    was: RefCell<Option<(String, String)>>,
    /// eben vom anderen uebernommene Zeilen (seq): kennt er, auch wenn sie die eigene Kennung tragen
    got: RefCell<HashSet<i64>>,
}

impl Side {
    pub fn none() -> Side {
        Side { known: i64::MAX, device: String::new(), hub: true, renames: Default::default(), was: Default::default(), got: Default::default() }
    }

    /// PC/Server: Aenderungen vom Handy device. Was es hat, sagt es bei jedem Abholen (peer.pushed_seq). 0 = hat hier
    /// noch nie abgeholt, seit das festgehalten wird
    pub fn phone(c: &Connection, device: &str, known: i64) -> Result<Side> {
        Side { known: if known > 0 { known } else { i64::MAX }, device: device.into(), ..Side::none() }.load(c)
    }

    /// Handy: Aenderungen vom PC/Server. known: bis dahin ist das eigene Protokoll dort. Gilt fuer das ganze Abholen,
    /// vor jedem weiteren Stueck refresh
    pub fn hub(c: &Connection, known: i64) -> Result<Side> {
        Side { known, device: crate::changes::device(c)?, hub: false, ..Side::none() }.load(c)
    }

    fn load(self, c: &Connection) -> Result<Side> {
        self.refresh(c)?;
        Ok(self)
    }

    /// inzwischen hier Umbenanntes dazunehmen
    pub fn refresh(&self, c: &Connection) -> Result<()> {
        let list = self.unknown(c, "person_rename")?.into_iter().filter_map(|x| Some((x.seq, x.key, x.value?.as_str()?.to_string()))).collect();
        self.renames.replace(list);
        Ok(())
    }

    /// So heisst heute, wer bei Stand seq n hiess
    fn now(&self, seq: i64, n: &str) -> String {
        self.renames.borrow().iter().filter(|r| r.0 > seq).fold(n, |n, (_, old, new)| if old == n { new } else { n }).to_string()
    }

    /// auf dieser Seite entstanden (nicht beim anderen)?
    fn here(&self, device: &str) -> bool {
        (device == self.device) != self.hub
    }

    /// eigene Zeilen dieser Art, die der andere noch nicht hat
    fn unknown(&self, c: &Connection, kind: &str) -> Result<Vec<Change>> {
        if self.known == i64::MAX {
            return Ok(vec![]);
        }
        let mut st = c.prepare_cached("SELECT seq, at, device, key, value FROM change WHERE seq>? AND kind=? ORDER BY seq")?;
        let mut rows = st.query(params![self.known, kind])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            let device: String = r.get(2)?;
            if self.here(&device) && !self.got.borrow().contains(&r.get(0)?) {
                let value = r.get::<_, Option<String>>(4)?.and_then(|v| serde_json::from_str(&v).ok());
                out.push(Change { seq: r.get(0)?, at: r.get(1)?, device, kind: kind.into(), key: r.get(3)?, value });
            }
        }
        Ok(out)
    }

    /// Aenderung des anderen mit den Namen, wie sie hier heute heissen. ok(Name): darf der andere diese Person kennen?
    /// Haben beide dieselbe Person umbenannt, wird so noch einmal umbenannt: danach heisst sie ueberall gleich.
    /// None = steht hier schon so
    pub(crate) fn today(&self, mut ch: Change, ok: impl Fn(&str) -> bool) -> Option<Change> {
        self.was.take();
        if self.renames.borrow().is_empty() || self.here(&ch.device) {
            return Some(ch);
        }
        let name = |n: &str| Some(self.now(0, n)).filter(|new| ok(new)).unwrap_or_else(|| n.to_string());
        match ch.kind.as_str() {
            "person" | "person_birth" => ch.key = name(&ch.key),
            "person_rename" => {
                let new = name(ch.value.as_ref()?.as_str()?);
                let old = name(&ch.key);
                if old == new {
                    return None;
                }
                if old != ch.key {
                    self.was.replace(Some((old.clone(), std::mem::replace(&mut ch.key, old))));
                }
                ch.value = Some(new.into());
            }
            "face" => {
                if let Some(v) = ch.value.as_mut() {
                    face_names(v, name);
                }
            }
            _ => {}
        }
        Some(ch)
    }

    /// Gesichter dieser Person, bevor der andere sie umbenennt. Nur noetig, wenn er hier eine Umbenennung noch nicht kennt
    fn faces(&self, c: &Connection, ch: &Change) -> Result<Vec<i64>> {
        if ch.kind != "person_rename" || self.here(&ch.device) || self.renames.borrow().is_empty() {
            return Ok(vec![]);
        }
        Ok(c.prepare("SELECT l.face_id FROM face_label l JOIN person p ON p.id=l.person_id WHERE p.name=?1 UNION SELECT r.face_id FROM face_reject r JOIN person p ON p.id=r.person_id WHERE p.name=?1")?
            .query_map([&ch.key], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// Nach dem Umbenennen durch den anderen: Was hier mit dem alten Namen steht und er noch nicht kennt, bekommt er mit
    /// dem neuen – sonst stuende bei ihm der alte. faces: Gesichter der Person davor; kommt ihr Name aus einer
    /// Umbenennung, die er noch nicht kennt, bekommt er auch die noch einmal. Zeit und Geraet bleiben (hoechstens 1 ms
    /// spaeter, damit er sie nimmt; was er selbst danach geaendert hat, gilt weiter).
    fn carry(&self, c: &Connection, ch: &Change, new: &str, faces: &[i64]) -> Result<()> {
        let old = ch.key.as_str();
        for mut x in self.unknown(c, "face")? {
            let Some(v) = x.value.as_mut() else { continue };
            let hit = std::cell::Cell::new(false);
            face_names(v, |n| {
                let n = self.now(x.seq, n);
                if n != old {
                    return n;
                }
                hit.set(true);
                new.to_string()
            });
            if hit.get() {
                store(c, &x)?;
            }
        }
        for &f in faces {
            let (key, value) = crate::changes::face_value(c, f)?;
            let row: Option<(i64, i64, String)> =
                c.query_row("SELECT seq, at, device FROM change WHERE kind='face' AND key=?", [&key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
            if let Some((seq, at, device)) = row {
                let has = seq <= self.known || !self.here(&device) || self.got.borrow().contains(&seq);
                store(c, &Change { seq: 0, at: at + i64::from(has), device, kind: "face".into(), key, value })?;
            }
        }
        // hier zuletzt so umbenannt (Zeit, Geraet)
        let last = self.unknown(c, "person_rename")?.into_iter().filter(|x| x.value.as_ref().and_then(Value::as_str) == Some(old)).map(|x| (x.at, x.device)).max();
        let mut back = None;
        // andere, die hier so umbenannt wurden, heissen fuer ihn gleich endgueltig
        for r in self.renames.borrow_mut().iter_mut().filter(|r| r.2 == old) {
            r.2 = new.to_string();
            c.execute("UPDATE change SET value=? WHERE kind='person_rename' AND key=? AND seq=?", params![Value::from(new).to_string(), r.1, r.0])?;
        }
        // beide haben sie umbenannt: beim anderen ist der Name von davor schon frei
        if let Some((_, was)) = self.was.take().filter(|w| w.0 == old) {
            self.renames.borrow_mut().retain(|r| r.1 != was);
            c.execute("UPDATE change SET at=?, device=? WHERE kind='person_rename' AND key=? AND seq>?", params![ch.at, ch.device, was, self.known])?;
            // die Umbenennung hier ist die neuere: Sie gilt, der andere bekommt sie mit dem Namen, den er vergeben hat
            back = last.filter(|(at, device)| (*at, device.as_str()) > (ch.at, ch.device.as_str()));
        }
        for kind in ["person", "person_birth"] {
            for x in self.unknown(c, kind)?.into_iter().filter(|x| x.key == old) {
                c.execute("DELETE FROM change WHERE kind=? AND key=?", [kind, old])?;
                let x = Change { key: new.into(), ..x };
                if newer(c, &x)? {
                    apply(c, &x)?;
                    store(c, &x)?;
                }
            }
        }
        if let Some((at, device)) = back {
            let x = Change { seq: 0, at, device, kind: "person_rename".into(), key: new.into(), value: Some(old.into()) };
            if newer(c, &x)? {
                apply(c, &x)?;
                store(c, &x)?;
                self.renames.borrow_mut().push((c.last_insert_rowid(), new.into(), old.into()));
            }
        }
        Ok(())
    }
}

/// Namen in einem Gesicht umschreiben (Person und „sicher nicht …“); true = etwas geaendert
fn face_names(v: &mut Value, name: impl Fn(&str) -> String) -> bool {
    let mut any = false;
    let mut set = |x: &mut Value| {
        if let Some(n) = x.as_str().map(&name).filter(|n| x.as_str() != Some(n)) {
            *x = n.into();
            any = true;
        }
    };
    if let Some(p) = v.get_mut("person") {
        set(p);
    }
    v.get_mut("not").and_then(Value::as_array_mut).into_iter().flatten().for_each(&mut set);
    any
}

/// Fremde Aenderungen uebernehmen (neuere gewinnt), ohne zu wissen, was der andere von hier schon hat
pub fn merge(c: &mut Connection, incoming: &[Change]) -> Result<Merged> {
    merge_from(c, incoming, &Side::none())
}

/// Aenderungen eines gekoppelten Geraets uebernehmen (neuere gewinnt)
pub fn merge_from(c: &mut Connection, incoming: &[Change], side: &Side) -> Result<Merged> {
    let mut m = Merged::default();
    let tx = c.transaction()?;
    for ch in incoming {
        match side.today(ch.clone(), |_| true) {
            Some(ch) => merge_one(&tx, &ch, side, &mut m)?,
            None => m.kept += 1,
        }
    }
    // Fotos fremder Geraete: sichtbar oder nur im Geraete-Album (adopt/peer_show koennen sich geaendert haben)
    crate::share::refresh_area(&tx)?;
    tx.commit()?;
    Ok(m)
}

/// Eine Aenderung uebernehmen, wenn sie neuer ist (in der Transaktion des Aufrufers; danach share::refresh_area)
pub(crate) fn merge_one(tx: &Connection, ch: &Change, side: &Side, m: &mut Merged) -> Result<()> {
    if !newer(tx, ch)? {
        m.kept += 1;
        return Ok(());
    }
    let faces = side.faces(tx, ch)?;
    let done = apply(tx, ch)?;
    store(tx, ch)?;
    side.got.borrow_mut().insert(tx.last_insert_rowid());
    if done { m.taken += 1 } else { m.pending += 1 }
    if ch.kind == "person_rename" && !side.here(&ch.device) {
        if let Some(new) = ch.value.as_ref().and_then(Value::as_str) {
            side.carry(tx, ch, new, &faces)?;
        }
    }
    Ok(())
}

/// Ist die Aenderung neuer als die im eigenen Protokoll?
fn newer(c: &Connection, ch: &Change) -> Result<bool> {
    let mine: Option<(i64, String)> =
        c.query_row("SELECT at, device FROM change WHERE kind=?1 AND key=?2", params![ch.kind, ch.key], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    Ok(mine.is_none_or(|(at, dev)| (at, dev.as_str()) < (ch.at, ch.device.as_str())))
}

/// Fremde Aenderungen erneut anwenden (nach dem Einlesen neuer Fotos); liefert, wie viele ein Ziel hatten.
/// Das Protokoll bleibt dabei unveraendert (sonst bekaeme jede Zeile einen neuen Stand und ginge erneut an alle Geraete).
/// Personen: Umbenennen und Geburtstag wirken immer schon beim Empfang. Noch einmal angewandt traefen sie, wer heute so
/// heisst. Nachgeholt werden nur Gesichter ohne Zuordnung, mit dem Namen nach allen spaeteren Umbenennungen, und „Fertig“.
pub fn reapply(c: &mut Connection) -> Result<usize> {
    reapply_in(c, None)
}

/// Wie reapply, nur fuer diese Fotos (Hash) und die Personen
pub fn reapply_photos(c: &mut Connection, hashes: &std::collections::HashSet<String>) -> Result<usize> {
    if hashes.is_empty() {
        return Ok(0);
    }
    reapply_in(c, Some(hashes))
}

/// Fotos, bei denen ein anderes Geraet ein Gesicht benannt hat, das hier noch keine Zuordnung hat (frisch erkannt)
pub fn unnamed(c: &Connection) -> Result<std::collections::HashSet<String>> {
    let me = crate::changes::device(c)?;
    let keys: Vec<String> = c
        .prepare("SELECT key FROM change WHERE kind='face' AND device<>? AND value IS NOT NULL")?
        .query_map([me], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut has = c.prepare("SELECT EXISTS(SELECT 1 FROM asset a JOIN face f ON f.asset_id=a.id WHERE a.hash=? AND f.idx=?)")?;
    let mut out = std::collections::HashSet::new();
    for key in keys {
        let Some((hash, idx)) = key.rsplit_once('#') else { continue };
        if !out.contains(hash) && has.query_row(params![hash, idx.parse::<i64>().unwrap_or(-1)], |r| r.get::<_, bool>(0))? && !labelled(c, &key)? {
            out.insert(hash.to_string());
        }
    }
    Ok(out)
}

/// Eben eingetragene Fotos: Angaben anderer Geraete dazu nachholen
pub fn catch_up(c: &mut Connection, ids: &[i64]) -> Result<usize> {
    let me = crate::changes::device(c)?;
    let mut hashes = std::collections::HashSet::new();
    {
        let mut hash = c.prepare("SELECT hash FROM asset WHERE id=?")?;
        // die meisten neuen Fotos kennt noch kein anderes Geraet: dann nicht das ganze Protokoll lesen
        let mut any = c.prepare("SELECT EXISTS(SELECT 1 FROM change WHERE instr(key, ?1)>0 AND device<>?2)")?;
        for id in ids {
            if let Some(h) = hash.query_row([id], |r| r.get::<_, String>(0)).optional()? {
                if ids.len() > 20 || any.query_row([&h, &me], |r| r.get::<_, bool>(0))? {
                    hashes.insert(h);
                }
            }
        }
    }
    reapply_photos(c, &hashes)
}

fn reapply_in(c: &mut Connection, only: Option<&std::collections::HashSet<String>>) -> Result<usize> {
    let me = crate::changes::device(c)?;
    let mut all: Vec<Change> = crate::changes::since(c, 0)?;
    // auch die eigenen Umbenennungen
    let renames: Vec<(i64, String, String)> = all
        .iter()
        .filter(|x| x.kind == "person_rename")
        .filter_map(|x| Some((x.seq, x.key.clone(), x.value.as_ref()?.as_str()?.to_string())))
        .collect();
    let today = |seq: i64, name: &str| {
        let mut name = name;
        for (_, old, new) in renames.iter().filter(|r| r.0 > seq) {
            if old == name {
                name = new;
            }
        }
        name.to_string()
    };
    all.retain(|x| x.device != me && only.is_none_or(|h| x.kind == "person" || crate::nas::change_hash(&x.kind, &x.key).is_some_and(|k| h.contains(&k))));
    let tx = c.transaction()?;
    let mut n = 0;
    for ch in &mut all {
        match ch.kind.as_str() {
            "person_rename" | "person_birth" => continue,
            "person" if renames.iter().any(|r| r.0 > ch.seq && (r.1 == ch.key || r.2 == ch.key)) => continue,
            "face" => {
                if labelled(&tx, &ch.key)? {
                    continue;
                }
                let seq = ch.seq;
                if let Some(v) = ch.value.as_mut() {
                    face_names(v, |n| today(seq, n));
                }
            }
            _ => {}
        }
        if apply(&tx, ch)? {
            n += 1;
        }
    }
    crate::share::refresh_area(&tx)?;
    tx.commit()?;
    Ok(n)
}

/// Hat das Gesicht (<Hash>#<Nummer>) hier schon eine Zuordnung?
fn labelled(c: &Connection, key: &str) -> Result<bool> {
    let Some((hash, idx)) = key.rsplit_once('#') else { return Ok(false) };
    Ok(c.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM asset a JOIN face f ON f.asset_id=a.id WHERE a.hash=? AND f.idx=?
           AND (EXISTS(SELECT 1 FROM face_label l WHERE l.face_id=f.id) OR EXISTS(SELECT 1 FROM face_reject r WHERE r.face_id=f.id)))",
    )?
    .query_row(params![hash, idx.parse::<i64>().unwrap_or(-1)], |r| r.get(0))?)
}

/// Zeile im eigenen Protokoll mit Zeit und Geraet des Absenders
fn store(c: &Connection, ch: &Change) -> Result<()> {
    c.execute("DELETE FROM change WHERE kind=?1 AND key=?2", params![ch.kind, ch.key])?;
    c.execute(
        "INSERT INTO change(at, device, kind, key, value) VALUES(?1, ?2, ?3, ?4, ?5)",
        params![ch.at, ch.device, ch.kind, ch.key, ch.value.as_ref().map(|v| v.to_string())],
    )?;
    Ok(())
}

fn assets(c: &Connection, hash: &str) -> Result<Vec<i64>> {
    Ok(c.prepare_cached("SELECT id FROM asset WHERE hash=?")?.query_map([hash], |r| r.get(0))?.collect::<Result<_, _>>()?)
}

/// Eine Aenderung anwenden; false = Ziel gibt es hier (noch) nicht
fn apply(c: &Connection, ch: &Change) -> Result<bool> {
    let v = ch.value.as_ref().filter(|v| !v.is_null());
    let now = db::now_ms();
    match ch.kind.as_str() {
        "fav" => {
            let ids = assets(c, &ch.key)?;
            for id in &ids {
                if v.is_some() {
                    c.execute("INSERT OR IGNORE INTO fav(asset_id, added) VALUES(?, ?)", params![id, now])?;
                } else {
                    c.execute("DELETE FROM fav WHERE asset_id=?", [id])?;
                }
            }
            Ok(!ids.is_empty())
        }
        "date" => {
            let ids = assets(c, &ch.key)?;
            let ms = v.and_then(Value::as_i64);
            for &id in &ids {
                c.execute("UPDATE asset SET date_fix=?2 WHERE id=?1", params![id, ms])?;
                crate::edit::apply_date(c, id)?;
            }
            Ok(!ids.is_empty())
        }
        "face" => {
            // Schluessel <Hash>#<Nummer des Gesichts im Foto>
            let Some((hash, idx)) = ch.key.rsplit_once('#') else { return Ok(false) };
            let idx: i64 = idx.parse().unwrap_or(-1);
            let faces: Vec<i64> = c
                .prepare_cached("SELECT f.id FROM face f JOIN asset a ON a.id=f.asset_id WHERE a.hash=? AND f.idx=?")?
                .query_map(params![hash, idx], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            let label = v.map(face_label).transpose()?.flatten();
            let mut faces = faces;
            // 0.3.0: hier keine eigene Gesichtserkennung (Handy) â€“ ein benanntes Gesicht vom PC mit seiner Lage anlegen
            // (ohne Merkmale; dient Anzeige und Suche). Gibt es Gesichter aus eigener Erkennung, gilt die Nummer wie bisher.
            if faces.is_empty() {
                if let (Some(crate::cluster::Label::Person(_)), Some(b)) = (&label, v.and_then(|x| x.get("box")).and_then(Value::as_array)) {
                    let b: Vec<f64> = b.iter().filter_map(Value::as_f64).collect();
                    let asset: Option<i64> = c.query_row("SELECT id FROM asset WHERE hash=? AND area='photos'", [hash], |r| r.get(0)).optional()?;
                    let has_own = asset.map(|a| c.query_row("SELECT COUNT(*) FROM face WHERE asset_id=? AND length(emb) >= 16", [a], |r| r.get::<_, i64>(0))).transpose()?.unwrap_or(0) > 0;
                    if let (Some(a), 4, false) = (asset, b.len(), has_own) {
                        c.execute(
                            "INSERT INTO face(asset_id, idx, x, y, w, h, score, q, emb, model_ver) VALUES(?1,?2,?3,?4,?5,?6,1,1,x'',0)",
                            params![a, idx, b[0], b[1], b[2], b[3]],
                        )?;
                        faces.push(c.last_insert_rowid());
                    }
                }
            }
            for &f in &faces {
                crate::people::put_label(c, f, label.as_ref())?;
            }
            // Name am PC wieder entfernt: ein nur dafuer angelegtes Gesicht (ohne Merkmale) verschwindet
            if !matches!(label, Some(crate::cluster::Label::Person(_))) {
                for &f in &faces {
                    // (A4.18: nicht, solange es automatisch zugeordnet ist)
                    c.execute("DELETE FROM face WHERE id=? AND model_ver=0 AND length(emb)=0 AND NOT EXISTS(SELECT 1 FROM face_auto u WHERE u.face_id=face.id)", [f])?;
                }
            }
            Ok(!faces.is_empty())
        }
        "person" => {
            let done = v.and_then(|x| x.get("done")).and_then(Value::as_bool);
            let n = c.execute("UPDATE person SET done=?2, updated=?3 WHERE name=?1", params![ch.key, done.unwrap_or(false), now])?;
            Ok(n > 0 || done.is_none())
        }
        "person_birth" => {
            let birth = v.and_then(|x| x.get("birth")).and_then(Value::as_str).filter(|b| crate::people::valid_birth(b));
            if birth.is_some() {
                c.execute("INSERT OR IGNORE INTO person(name, updated) VALUES(?, ?)", params![ch.key, now])?;
            }
            c.execute("UPDATE person SET birth=?2, updated=?3 WHERE name=?1", params![ch.key, birth, now])?;
            Ok(true)
        }
        "person_rename" => {
            let Some(new) = v.and_then(Value::as_str) else { return Ok(true) };
            if new == ch.key {
                return Ok(true);
            }
            let old: Option<i64> = c.query_row("SELECT id FROM person WHERE name=?", [&ch.key], |r| r.get(0)).optional()?;
            let Some(old) = old else { return Ok(true) };  // gibt es hier nicht (mehr): nichts zu tun
            crate::autosync::stale(c, old)?;
            let target: Option<i64> = c.query_row("SELECT id FROM person WHERE name=?", [new], |r| r.get(0)).optional()?;
            match target {
                // gleicher Name existiert schon: zusammenfuehren
                Some(t) => {
                    c.execute("UPDATE face_label SET person_id=?2 WHERE person_id=?1", params![old, t])?;
                    c.execute("UPDATE OR IGNORE face_reject SET person_id=?2 WHERE person_id=?1", params![old, t])?;
                    c.execute("UPDATE person_lib SET person_id=?2 WHERE person_id=?1", params![old, t])?;
                    c.execute("UPDATE face_auto SET person_id=?2 WHERE person_id=?1", params![old, t])?;
                    c.execute("UPDATE person SET birth=COALESCE(birth, (SELECT birth FROM person WHERE id=?1)) WHERE id=?2", params![old, t])?;
                    c.execute("DELETE FROM person WHERE id=?", [old])?;
                }
                None => {
                    c.execute("UPDATE person SET name=?2, updated=?3 WHERE id=?1", params![old, new, now])?;
                }
            }
            Ok(true)
        }
        "zone" => {
            match v {
                Some(z) => {
                    let z: crate::analyze::Zone = serde_json::from_value(z.clone())?;
                    c.execute("INSERT OR REPLACE INTO zone(id, type, name, lat, lon, r) VALUES(?,?,?,?,?,?)", params![z.id, z.typ, z.name, z.lat, z.lon, z.r])?;
                }
                None => {
                    c.execute("DELETE FROM zone WHERE id=?", [&ch.key])?;
                }
            }
            Ok(true)
        }
        "album" => apply_album(c, &ch.key, v, now),
        "album_asset" => {
            let Some((akey, hash)) = ch.key.rsplit_once('|') else { return Ok(false) };
            let Some(row) = album_row(c, akey)? else { return Ok(false) };
            let ids = assets(c, hash)?;
            for id in &ids {
                match v.and_then(|x| x.get("excluded")).and_then(Value::as_bool) {
                    Some(ex) => c.execute("INSERT OR REPLACE INTO album_asset(album_id, asset_id, excluded) VALUES(?,?,?)", params![row, id, ex])?,
                    None => c.execute("DELETE FROM album_asset WHERE album_id=? AND asset_id=?", params![row, id])?,
                };
            }
            Ok(!ids.is_empty())
        }
        "doc" => {
            let ids = assets(c, &ch.key)?;
            let user = v.map(|x| x.to_string()).unwrap_or_else(|| "{}".into());
            let mut n = 0;
            for id in &ids {
                n += c.execute("UPDATE doc SET user=?2, updated=?3 WHERE asset_id=?1", params![id, user, now])?;
            }
            Ok(n > 0)
        }
        "doc_due" => {
            let Some((hash, kind)) = ch.key.rsplit_once('|') else { return Ok(false) };
            let ids = assets(c, hash)?;
            let dev = ch.device.as_str();
            let mut n = 0;
            for id in &ids {
                if !c.query_row("SELECT EXISTS(SELECT 1 FROM doc WHERE asset_id=?)", [id], |r| r.get::<_, bool>(0))? {
                    continue;
                }
                n += 1;
                match v {
                    Some(x) => {
                        let at = x.get("at").and_then(Value::as_i64);
                        let src = x.get("src").and_then(Value::as_str).unwrap_or("user");
                        let done = x.get("done").and_then(Value::as_bool).unwrap_or(false);
                        c.execute(
                            "INSERT OR REPLACE INTO doc_due(asset_id, kind, at, src, done, device, updated) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                            params![id, kind, at, src, done, dev, now],
                        )?;
                    }
                    // zurueck auf erkannt: eigene Zeile weg, beim naechsten Lesen der Angaben kommt die erkannte
                    None => {
                        c.execute("DELETE FROM doc_due WHERE asset_id=? AND kind=? AND (src='user' OR done=1)", params![id, kind])?;
                    }
                }
            }
            Ok(n > 0)
        }
        "doc_pick" => {
            let ids = assets(c, &ch.key)?;
            let state = v.and_then(Value::as_i64).unwrap_or(0);
            for &id in &ids {
                c.execute(
                    "INSERT OR REPLACE INTO doc_pick(asset_id, state, device, updated) VALUES(?1,?2,?3,?4)",
                    params![id, state, ch.device, now],
                )?;
                if state == 1 {
                    c.execute("UPDATE asset SET area='documents' WHERE id=? AND area='photos'", [id])?;
                } else {
                    let n = c.execute("UPDATE asset SET area='photos' WHERE id=? AND area='documents' AND EXISTS(SELECT 1 FROM doc_pick WHERE asset_id=?1)", [id])?;
                    if n > 0 {
                        crate::edit::apply_date(c, id)?;
                    }
                }
            }
            Ok(!ids.is_empty())
        }
        // fremdes Foto â€žzu meinen Fotosâ€œ, Schalter â€žin meiner Zeitleisteâ€œ (nur zwischen â€žMeinsâ€œ-Geraeten, share.rs);
        // danach share::refresh_area (macht der Abgleich nach dem Uebernehmen)
        "adopt" | "peer_show" => crate::share::apply(c, &ch.kind, &ch.key, v.is_some()),
        // Freigabe eines Albums: nur fuer den Abgleich mit dem fremden Geraet von Bedeutung (filter_out)
        "share" => {
            if let Some((k, d)) = ch.key.rsplit_once('|') {
                if v.is_some() {
                    c.execute("INSERT OR IGNORE INTO album_share(album_key, device, added) VALUES(?,?,?)", params![k, d, now])?;
                } else {
                    c.execute("DELETE FROM album_share WHERE album_key=? AND device=?", params![k, d])?;
                }
            }
            Ok(true)
        }
        // unbekannte Art (neuere Version am anderen Geraet): merken, nicht anwenden
        // Sync-Explorer (0.2.0): Regeln und Auftraege stehen nur im Protokoll (rules.rs liest sie dort)
        "sync_rule" | "sync_job" => Ok(true),
        // 0.4: am PC erkannte Drehung eines Dokuments – gelesen direkt aus dem Protokoll (docs::display_rot)
        "doc_rot" => Ok(true),
        _ => Ok(false),
    }
}

/// Wert einer Gesichts-Aenderung -> Label (None = offen)
fn face_label(v: &Value) -> Result<Option<crate::cluster::Label>> {
    use crate::cluster::Label;
    let state = v.get("state").and_then(Value::as_str);
    let person = v.get("person").and_then(Value::as_str);
    let not: Vec<String> = v.get("not").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    Ok(match (state, person) {
        (Some("confirmed"), Some(p)) => Some(Label::Person(p.to_string())),
        (Some("none"), _) => Some(Label::None),
        (Some("ignore"), _) => Some(Label::Ignore),
        _ if !not.is_empty() => Some(Label::Not(not)),
        _ => None,
    })
}

/// Zeile eines Albums ueber den geraeteunabhaengigen Schluessel (auto:<Ereignis> / manual:<uid>)
fn album_row(c: &Connection, key: &str) -> Result<Option<i64>> {
    if let Some(a) = key.strip_prefix("auto:") {
        return Ok(c.query_row("SELECT id FROM album WHERE kind='auto' AND auto_key=?", [a], |r| r.get(0)).optional()?);
    }
    if let Some(u) = key.strip_prefix("manual:") {
        return Ok(c.query_row("SELECT id FROM album WHERE kind='manual' AND uid=?", [u], |r| r.get(0)).optional()?);
    }
    Ok(None)
}

fn apply_album(c: &Connection, key: &str, v: Option<&Value>, now: i64) -> Result<bool> {
    let row = album_row(c, key)?;
    let title = v.and_then(|x| x.get("title")).and_then(Value::as_str);
    if let Some(uid) = key.strip_prefix("manual:") {
        match (row, v) {
            (Some(r), None) => {
                c.execute("DELETE FROM album WHERE id=?", [r])?;
            }
            (Some(r), Some(_)) => {
                c.execute("UPDATE album SET title=?2, updated=?3 WHERE id=?1", params![r, title, now])?;
            }
            // eigenes Album vom anderen Geraet: hier anlegen (die Fotos kommen mit album_asset)
            (None, Some(_)) => {
                c.execute("INSERT INTO album(kind, title, uid, updated) VALUES('manual', ?, ?, ?)", params![title, uid, now])?;
            }
            (None, None) => {}
        }
        return Ok(true);
    }
    // automatisches Album: nur Aenderungen von Hand (Art, Name, geprueft); gibt es das Ereignis hier nicht: merken
    let Some(r) = row else { return Ok(false) };
    let ov = v.and_then(|x| x.get("override")).and_then(Value::as_str);
    let reviewed = v.and_then(|x| x.get("reviewed")).and_then(Value::as_bool).unwrap_or(false);
    c.execute("UPDATE album SET override_kind=?2, title=?3, reviewed=?4, updated=?5 WHERE id=?1", params![r, ov, title, reviewed, now])?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes;
    use crate::db::Db;
    use serde_json::json;

    // zwei Geraete mit eigener Datenbank; Fotos ueber den Inhalts-Hash gleich
    fn dev(name: &str) -> Db {
        let dir = std::env::temp_dir().join(format!("uf-sync-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Db::open(&dir.join("t.db")).unwrap()
    }
    fn photo(c: &Connection, hash: &str) -> i64 {
        c.execute(
            "INSERT INTO asset(hash, size, kind, taken_at, day, created, updated) VALUES(?1, 1, 'photo', 1700000000000, 20231114, 0, 0)",
            [hash],
        )
        .unwrap();
        let id = c.last_insert_rowid();
        c.execute("INSERT INTO face(asset_id, idx, emb, model_ver) VALUES(?, 0, x'00', 1)", [id]).unwrap();
        id
    }
    fn face_of(c: &Connection, asset: i64) -> i64 {
        c.query_row("SELECT id FROM face WHERE asset_id=? AND idx=0", [asset], |r| r.get(0)).unwrap()
    }
    fn label(c: &Connection, asset: i64) -> Option<String> {
        c.query_row(
            "SELECT p.name FROM face_label l JOIN person p ON p.id=l.person_id JOIN face f ON f.id=l.face_id WHERE f.asset_id=?",
            [asset],
            |r| r.get(0),
        )
        .optional()
        .unwrap()
    }
    fn is_fav(c: &Connection, asset: i64) -> bool {
        c.query_row("SELECT EXISTS(SELECT 1 FROM fav WHERE asset_id=?)", [asset], |r| r.get(0)).unwrap()
    }
    // alles vom einen zum anderen schicken (wie spaeter ueber das Netz)
    fn send(from: &Db, to: &Db) -> Merged {
        let ch = changes::since(&from.conn().unwrap(), 0).unwrap();
        merge(&mut to.conn().unwrap(), &ch).unwrap()
    }

    #[test]
    fn both_directions_newer_wins_and_pending() {
        let (pc, phone) = (dev("pc"), dev("phone"));
        let (cp, ch) = (pc.conn().unwrap(), phone.conn().unwrap());
        // gleiches Foto, verschiedene lokale Nummern
        cp.execute("INSERT INTO asset(hash, size, kind, taken_at, day, created, updated) VALUES('nur-pc', 1, 'photo', 0, 19700101, 0, 0)", []).unwrap();
        let a_pc = photo(&cp, "h1");
        let a_ph = photo(&ch, "h1");
        assert_ne!(a_pc, a_ph);

        // Handy: Favorit und Name; PC: Datum
        db::fav_set(&mut phone.conn().unwrap(), &[a_ph], true).unwrap();
        crate::people::write_label(&ch, face_of(&ch, a_ph), Some(&crate::cluster::Label::Person("Anna".into()))).unwrap();
        crate::edit::set_date(&mut pc.conn().unwrap(), &[a_pc], Some(946_684_800_000)).unwrap();

        let m = send(&phone, &pc);
        assert_eq!(m.taken, 2, "Favorit und Gesicht (die Person ergibt sich daraus) {m:?}");
        assert!(is_fav(&cp, a_pc));
        assert_eq!(label(&cp, a_pc).as_deref(), Some("Anna"));
        let m = send(&pc, &phone);
        let fix: Option<i64> = ch.query_row("SELECT date_fix FROM asset WHERE id=?", [a_ph], |r| r.get(0)).unwrap();
        assert_eq!(fix, Some(946_684_800_000), "{m:?}");

        // zurueckgeschickte eigene Aenderungen sind nicht â€žneuerâ€œ â€“ kein Hin und Her
        let again = send(&phone, &pc);
        assert_eq!(again.taken, 0, "{again:?}");
        let again = send(&pc, &phone);
        assert_eq!(again.taken, 0, "{again:?}");

        // beide aendern dasselbe: die spaetere Aenderung gewinnt auf beiden Seiten
        db::fav_set(&mut pc.conn().unwrap(), &[a_pc], false).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        db::fav_set(&mut phone.conn().unwrap(), &[a_ph], true).unwrap();
        send(&pc, &phone);
        send(&phone, &pc);
        assert!(is_fav(&cp, a_pc) && is_fav(&ch, a_ph), "die neuere (Handy: Favorit) gilt ueberall");

        // Aenderung zu einem Foto, das es am Handy (noch) nicht gibt: gemerkt, spaeter nachgeholt
        let only = cp.query_row("SELECT id FROM asset WHERE hash='nur-pc'", [], |r| r.get::<_, i64>(0)).unwrap();
        db::fav_set(&mut pc.conn().unwrap(), &[only], true).unwrap();
        let m = send(&pc, &phone);
        assert_eq!(m.pending, 1, "{m:?}");
        let later = {
            ch.execute("INSERT INTO asset(hash, size, kind, taken_at, day, created, updated) VALUES('nur-pc', 1, 'photo', 0, 19700101, 0, 0)", []).unwrap();
            ch.last_insert_rowid()
        };
        assert!(!is_fav(&ch, later));
        reapply(&mut phone.conn().unwrap()).unwrap();
        assert!(is_fav(&ch, later), "nach dem Einlesen nachgeholt");
    }

    /// Nach dem Einlesen neuer Fotos bleiben Namen, wie sie heute sind: Umbenennen wird nicht zurueckgedreht, weder hier
    /// noch ueber das Zurueckschicken am anderen Geraet; ein neues Foto bekommt den heutigen Namen
    #[test]
    fn reapply_keeps_renamed_people() {
        let (pc, phone) = (dev("pc-re"), dev("phone-re"));
        let (cp, ch) = (pc.conn().unwrap(), phone.conn().unwrap());
        let label = |c: &Connection, a: i64, n: &str| crate::people::write_label(c, face_of(c, a), Some(&crate::cluster::Label::Person(n.into()))).unwrap();
        let rename = |c: &Connection, a: &str, b: &str| {
            c.execute("UPDATE person SET name=?2 WHERE name=?1", [a, b]).unwrap();
            changes::person_rename(c, a, b).unwrap();
        };
        let name = |c: &Connection, h: &str| -> String {
            c.query_row("SELECT p.name FROM face_label l JOIN person p ON p.id=l.person_id JOIN face f ON f.id=l.face_id JOIN asset a ON a.id=f.asset_id WHERE a.hash=?", [h], |r| r.get(0)).unwrap()
        };
        let mut at_pc = vec![];
        for h in ["r1", "r2", "r3"] {
            at_pc.push(photo(&cp, h));
        }
        let (h1, _) = (photo(&ch, "r1"), photo(&ch, "r2"));
        // am Handy benannt, am PC umbenannt, der alte Name geht an jemand anderen
        label(&ch, h1, "Oma");
        send(&phone, &pc);
        label(&cp, at_pc[2], "Oma");
        rename(&cp, "Oma", "Uroma");
        label(&cp, at_pc[1], "Maria");
        rename(&cp, "Maria", "Oma");
        send(&pc, &phone);
        let log = |c: &Connection| changes::since(c, 0).unwrap();
        let (lp, lh) = (log(&cp), log(&ch));
        reapply(&mut pc.conn().unwrap()).unwrap();
        reapply(&mut phone.conn().unwrap()).unwrap();
        assert_eq!((log(&cp), log(&ch)), (lp, lh), "Protokoll unveraendert");
        // das dritte Foto kommt erst jetzt aufs Handy: unter dem Namen von heute
        photo(&ch, "r3");
        reapply(&mut phone.conn().unwrap()).unwrap();
        send(&phone, &pc);
        for c in [&cp, &ch] {
            assert_eq!(["r1", "r2", "r3"].map(|h| name(c, h)), ["Uroma", "Oma", "Uroma"]);
        }
    }

    /// A3.4: Benennt eine Seite um, waehrend die andere den alten Namen noch vergibt, heissen danach beide gleich;
    /// der Geburtstag geht mit. Abgleich wie im echten Ablauf: Handy schickt, holt dann bis nichts mehr kommt
    #[test]
    fn rename_reaches_names_given_meanwhile() {
        let give = |d: &Db, h: &str, n: &str| {
            let c = d.conn().unwrap();
            let f: i64 = c.query_row("SELECT f.id FROM face f JOIN asset a ON a.id=f.asset_id WHERE a.hash=?", [h], |r| r.get(0)).unwrap();
            crate::people::write_label(&c, f, Some(&crate::cluster::Label::Person(n.into()))).unwrap();
        };
        let rename = |d: &Db, a: &str, b: &str| {
            std::thread::sleep(std::time::Duration::from_millis(3));
            let c = d.conn().unwrap();
            assert_eq!(c.execute("UPDATE person SET name=?2 WHERE name=?1", [a, b]).unwrap(), 1);
            changes::person_rename(&c, a, b).unwrap();
        };
        let birth = |d: &Db, n: &str| {
            let c = d.conn().unwrap();
            c.execute("UPDATE person SET birth='1940-04-04' WHERE name=?", [n]).unwrap();
            changes::person_birth(&c, n).unwrap();
        };
        let state = |d: &Db| -> Vec<(String, String, Option<String>)> {
            let c = d.conn().unwrap();
            let mut s = c.prepare("SELECT a.hash, p.name, p.birth FROM face_label l JOIN person p ON p.id=l.person_id JOIN face f ON f.id=l.face_id JOIN asset a ON a.id=f.asset_id ORDER BY a.hash").unwrap();
            let v = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(|x| x.unwrap()).collect();
            v
        };
        type Step<'a> = &'a dyn Fn(&Db, &Db);
        let cases: [(&str, Step, Vec<(&str, &str, bool)>); 6] = [
            ("Handy benennt um", &|pc, ph| {
                give(pc, "r2", "Oma");
                birth(pc, "Oma");
                rename(ph, "Oma", "Uroma");
            }, vec![("r1", "Uroma", true), ("r2", "Uroma", true)]),
            ("PC benennt um", &|pc, ph| {
                give(ph, "r2", "Oma");
                birth(ph, "Oma");
                rename(pc, "Oma", "Uroma");
            }, vec![("r1", "Uroma", true), ("r2", "Uroma", true)]),
            ("beide benennen um, das Handy zuletzt", &|pc, ph| {
                rename(pc, "Oma", "Uroma");
                give(pc, "r2", "Uroma");
                rename(ph, "Oma", "Omi");
            }, vec![("r1", "Omi", false), ("r2", "Omi", false)]),
            ("beide benennen um, der PC zuletzt", &|pc, ph| {
                rename(ph, "Oma", "Omi");
                give(ph, "r2", "Omi");
                rename(pc, "Oma", "Uroma");
            }, vec![("r1", "Uroma", false), ("r2", "Uroma", false)]),
            ("beide benennen um, der PC zuletzt und in einen vorhandenen Namen", &|pc, ph| {
                give(ph, "r3", "Anna");
                rename(ph, "Oma", "Omi");
                std::thread::sleep(std::time::Duration::from_millis(3));
                give(pc, "r2", "Anna");
                let mut p = crate::people::People::default();
                p.rename(pc, "Oma", "Anna").unwrap();
            }, vec![("r1", "Anna", false), ("r2", "Anna", false), ("r3", "Anna", false)]),
            ("alter Name geht an jemand anderen", &|pc, ph| {
                rename(pc, "Oma", "Uroma");
                give(pc, "r2", "Oma");
                give(ph, "r3", "Oma");
            }, vec![("r1", "Uroma", false), ("r2", "Oma", false), ("r3", "Uroma", false)]),
        ];
        for (k, (part, (what, step, want))) in cases.iter().flat_map(|x| [1, 2, 1000].map(|part| (part, x))).enumerate() {
            let (pc, ph) = (dev(&format!("pc-mw{k}")), dev(&format!("ph-mw{k}")));
            let id = changes::device(&ph.conn().unwrap()).unwrap();
            for h in ["r1", "r2", "r3"] {
                photo(&pc.conn().unwrap(), h);
                photo(&ph.conn().unwrap(), h);
            }
            let (mut pushed, mut pulled, mut known) = (0, 0, 0);
            let mut exchange = || {
                std::thread::sleep(std::time::Duration::from_millis(3));
                let list = changes::since(&ph.conn().unwrap(), pushed).unwrap();
                pushed = list.last().map_or(pushed, |x| x.seq);
                let side = Side::phone(&pc.conn().unwrap(), &id, known).unwrap();
                let mut n = merge_from(&mut pc.conn().unwrap(), &list, &side).unwrap().taken;
                let side = Side::hub(&ph.conn().unwrap(), pushed).unwrap();
                loop {
                    known = pulled;
                    let mut list = changes::since(&pc.conn().unwrap(), pulled).unwrap();
                    list.truncate(part);
                    let Some(last) = list.last() else { break };
                    pulled = last.seq;
                    side.refresh(&ph.conn().unwrap()).unwrap();
                    n += merge_from(&mut ph.conn().unwrap(), &list, &side).unwrap().taken;
                }
                n
            };
            give(&pc, "r1", "Oma");
            exchange();
            exchange();
            assert_eq!(state(&pc), state(&ph));
            std::thread::sleep(std::time::Duration::from_millis(3));
            step(&pc, &ph);
            exchange();
            exchange();
            let want: Vec<_> = want.iter().map(|(h, n, d)| (h.to_string(), n.to_string(), d.then(|| "1940-04-04".to_string()))).collect();
            assert_eq!((state(&pc), state(&ph)), (want.clone(), want.clone()), "{what}");
            // Ruhe: nichts geht mehr hin und her, auch das Einlesen aendert nichts
            assert_eq!(exchange(), 0, "{what}");
            for d in [&pc, &ph] {
                reapply(&mut d.conn().unwrap()).unwrap();
                assert_eq!(state(d), want, "{what}");
            }
        }
    }

    /// Namen anderer Geraete, die vor der Gesichtserkennung da waren: danach nur bei diesen Fotos nachgeholt
    #[test]
    fn names_wait_for_detected_faces() {
        let (pc, phone) = (dev("pc-wait"), dev("phone-wait"));
        let (cp, ch) = (pc.conn().unwrap(), phone.conn().unwrap());
        let a = photo(&ch, "w1");
        crate::people::write_label(&ch, face_of(&ch, a), Some(&crate::cluster::Label::Person("Anna".into()))).unwrap();
        let b = photo(&cp, "w1");
        cp.execute("DELETE FROM face", []).unwrap();
        cp.execute("INSERT INTO root(id, path, area, added) VALUES(1, '/r', 'photos', 0)", []).unwrap();
        cp.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(?, 1, 'a.jpg', '', 1, 0)", [b]).unwrap();
        let mut list = changes::since(&ch, 0).unwrap();
        // ohne Lage kann der PC das Gesicht nicht selbst anlegen
        for x in list.iter_mut().filter(|x| x.kind == "face") {
            x.value.as_mut().unwrap().as_object_mut().unwrap().remove("box");
        }
        merge(&mut pc.conn().unwrap(), &list).unwrap();
        assert_eq!(label(&cp, b), None);
        assert!(unnamed(&cp).unwrap().is_empty(), "noch nicht erkannt");
        cp.execute("INSERT INTO face(asset_id, idx, emb, model_ver) VALUES(?, 0, x'00', 1)", [b]).unwrap();
        let open = unnamed(&cp).unwrap();
        assert_eq!(open.iter().collect::<Vec<_>>(), ["w1"]);
        reapply_photos(&mut pc.conn().unwrap(), &open).unwrap();
        assert_eq!(label(&cp, b).as_deref(), Some("Anna"));
        assert!(unnamed(&cp).unwrap().is_empty(), "nur einmal");
    }

    /// Regel: Einstellungen (auch Ansicht, Geraetename, Zielordner) werden nie abgeglichen
    #[test]
    fn settings_never_synced() {
        let pc = dev("pc-set");
        let c = pc.conn().unwrap();
        for (k, v) in [
            ("lang", json!("en")),
            ("theme", json!("dark")),
            ("deviceName", json!("BÃ¼ro")),
            ("syncTarget", json!("D:/Ziel")),
            ("faceThreshold", json!(0.55)),
            ("organize", json!({ "mode": "copy" })),
            ("memories", json!(false)),
        ] {
            db::setting_set(&c, k, &v).unwrap();
        }
        let all = changes::since(&c, 0).unwrap();
        assert!(all.iter().all(|x| x.kind != "setting" && x.kind != "settings"), "{all:?}");
        assert!(all.is_empty(), "keine Zeile im Protokoll: {all:?}");
        // und auch eine fremde â€žsettingâ€œ-Aenderung (neuere Version) wird nicht angewandt
        let foreign = Change { seq: 1, at: 1, device: "x".into(), kind: "setting".into(), key: "lang".into(), value: Some(json!("de")) };
        let m = merge(&mut pc.conn().unwrap(), &[foreign]).unwrap();
        assert_eq!(m.taken, 0);
        assert_eq!(db::setting_get(&c, "lang").unwrap(), Some(json!("en")));
    }

    #[test]
    fn albums_people_docs() {
        let (pc, phone) = (dev("pc2"), dev("phone2"));
        let (cp, ch) = (pc.conn().unwrap(), phone.conn().unwrap());
        let a_pc = photo(&cp, "h2");
        let a_ph = photo(&ch, "h2");
        // eigenes Album am Handy mit dem Foto -> am PC angelegt, mit Foto
        let id = crate::albums::create(&ch, "Urlaub", &[a_ph]).unwrap();
        send(&phone, &pc);
        let (title, n): (String, i64) = cp
            .query_row("SELECT al.title, (SELECT COUNT(*) FROM album_asset aa WHERE aa.album_id=al.id) FROM album al WHERE al.kind='manual'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((title.as_str(), n), ("Urlaub", 1));
        // umbenennen am PC -> Handy
        let pc_id: i64 = cp.query_row("SELECT id FROM album WHERE kind='manual'", [], |r| r.get(0)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        // wie albums::set fuer eigene Alben
        cp.execute("UPDATE album SET title='Urlaub 2024' WHERE id=?", [pc_id]).unwrap();
        changes::album(&cp, pc_id).unwrap();
        send(&pc, &phone);
        let t: String = ch.query_row("SELECT title FROM album WHERE id=?", [id.trim_start_matches("m:").parse::<i64>().unwrap()], |r| r.get(0)).unwrap();
        assert_eq!(t, "Urlaub 2024");

        // Person umbenennen am PC (Name kam vom Handy)
        crate::people::write_label(&ch, face_of(&ch, a_ph), Some(&crate::cluster::Label::Person("Bert".into()))).unwrap();
        send(&phone, &pc);
        cp.execute("UPDATE person SET name='Bertram' WHERE name='Bert'", []).unwrap();
        changes::person_rename(&cp, "Bert", "Bertram").unwrap();
        send(&pc, &phone);
        assert_eq!(label(&ch, a_ph).as_deref(), Some("Bertram"));

        // Geburtstag (freiwillig): eigene Art, kommt an; geloescht = auch drueben weg; ungueltig = nicht uebernommen
        let birth = |c: &Connection| -> Option<String> { c.query_row("SELECT birth FROM person WHERE name='Bertram'", [], |r| r.get(0)).unwrap() };
        cp.execute("UPDATE person SET birth='2019-04-02' WHERE name='Bertram'", []).unwrap();
        changes::person_birth(&cp, "Bertram").unwrap();
        send(&pc, &phone);
        assert_eq!(birth(&ch).as_deref(), Some("2019-04-02"));
        cp.execute("UPDATE person SET birth=NULL WHERE name='Bertram'", []).unwrap();
        changes::person_birth(&cp, "Bertram").unwrap();
        send(&pc, &phone);
        assert_eq!(birth(&ch), None);
        cp.execute("UPDATE person SET birth='kein Datum' WHERE name='Bertram'", []).unwrap();
        changes::person_birth(&cp, "Bertram").unwrap();
        send(&pc, &phone);
        assert_eq!(birth(&ch), None);

        // Dokument-Korrektur
        for c in [&cp, &ch] {
            let a: i64 = c.query_row("SELECT id FROM asset WHERE hash='h2'", [], |r| r.get(0)).unwrap();
            c.execute("INSERT INTO doc(asset_id, device, updated) VALUES(?, 'x', 0)", [a]).unwrap();
        }
        cp.execute("UPDATE doc SET user=? WHERE asset_id=?", rusqlite::params![json!({"sender": "Musterwerk"}).to_string(), a_pc]).unwrap();
        changes::doc(&cp, a_pc).unwrap();
        send(&pc, &phone);
        let u: String = ch.query_row("SELECT user FROM doc WHERE asset_id=?", [a_ph], |r| r.get(0)).unwrap();
        assert!(u.contains("Musterwerk"), "{u}");
    }

    // 0.3.0: Handy ohne eigene Gesichtserkennung – benannte Gesichter kommen mit Lage vom PC, Namen sichtbar und suchbar
    #[test]
    fn names_from_pc_without_face_detection() {
        let (pc, phone) = (dev("pc-names"), dev("phone-names"));
        let (cp, ch) = (pc.conn().unwrap(), phone.conn().unwrap());
        let a_pc = photo(&cp, "hn");
        cp.execute("UPDATE face SET x=0.2, y=0.3, w=0.1, h=0.15 WHERE asset_id=?", [a_pc]).unwrap();
        // Handy: dasselbe Foto, aber keine Gesichter
        ch.execute("INSERT INTO asset(hash, size, kind, taken_at, day, created, updated) VALUES('hn', 1, 'photo', 1700000000000, 20231114, 0, 0)", []).unwrap();
        let a_ph = ch.last_insert_rowid();
        ch.execute("INSERT INTO root(id, path, area, added) VALUES(1, '/storage/emulated/0/DCIM', 'photos', 0)", []).unwrap();
        ch.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(?, 1, 'a.jpg', '', 1, 0)", [a_ph]).unwrap();
        crate::people::write_label(&cp, face_of(&cp, a_pc), Some(&crate::cluster::Label::Person("Anna".into()))).unwrap();
        let m = send(&pc, &phone);
        assert!(m.taken >= 1, "{m:?}");
        let (x, n): (f64, i64) = ch.query_row("SELECT x, COUNT(*) FROM face WHERE asset_id=?", [a_ph], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((x, n), (0.2, 1), "Gesicht mit Lage vom PC angelegt");
        assert_eq!(label(&ch, a_ph).as_deref(), Some("Anna"));
        // Personen-Ansicht am Handy (Gesicht ohne Merkmale): Anna mit einem Foto, kein Absturz
        let mut ppl = crate::people::People::default();
        let v = ppl.view(&phone).unwrap();
        assert!(v.groups.iter().any(|g| g.name.as_deref() == Some("Anna") && g.faces.len() == 1), "{:?}", v.groups.iter().map(|g| &g.name).collect::<Vec<_>>());
        assert_eq!(ppl.by_item(&phone).unwrap().get(&a_ph).cloned(), Some(vec!["Anna".to_string()]), "suchbar");
        // Name am PC wieder weg: das angelegte Gesicht verschwindet am Handy
        std::thread::sleep(std::time::Duration::from_millis(5));
        crate::people::write_label(&cp, face_of(&cp, a_pc), None).unwrap();
        send(&pc, &phone);
        let n: i64 = ch.query_row("SELECT COUNT(*) FROM face WHERE asset_id=?", [a_ph], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        // einmaliger Nachtrag am PC: bestehende Namen bekommen die Lage
        crate::people::write_label(&cp, face_of(&cp, a_pc), Some(&crate::cluster::Label::Person("Ben".into()))).unwrap();
        cp.execute("UPDATE change SET value=json_remove(value, '$.box') WHERE kind='face'", []).unwrap();
        assert_eq!(changes::face_boxes_once(&mut pc.conn().unwrap()).unwrap(), 1);
        assert_eq!(changes::face_boxes_once(&mut pc.conn().unwrap()).unwrap(), 0, "nur einmal");
        let v: String = cp.query_row("SELECT value FROM change WHERE kind='face'", [], |r| r.get(0)).unwrap();
        assert!(v.contains("\"box\""), "{v}");
    }}
