// Aenderungsprotokoll fuer den spaeteren Abgleich PC <-> Handy: jede Aenderung von Hand (Namen von Gesichtern, Personen,
// Alben, Favoriten, Datum, Zonen, Angaben bei Dokumenten …) als neuester Stand je Schluessel, mit Geraet und Zeit.
// Schluessel sind geraeteunabhaengig: Fotos ueber den Inhalts-Hash (nicht die lokale Nummer), Gesichter als
// <Hash>#<Nummer>, Personen ueber den Namen, eigene Alben ueber eine eigene Kennung (album.uid).
// Je (kind, key) bleibt nur die letzte Zeile; seq waechst immer – ein Geraet holt spaeter alles mit seq > zuletzt gesehen.
// Was sich aus den Dateien neu berechnen laesst (Gesichter, Merkmale, erkannte Angaben), steht nicht darin.
use crate::db;
use anyhow::{anyhow, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};

/// Kennung dieses Geraets (zufaellig, einmal erzeugt)
pub fn device(c: &Connection) -> Result<String> {
    if let Some(v) = db::setting_get(c, "deviceId")?.and_then(|v| v.as_str().map(String::from)) {
        return Ok(v);
    }
    let seed = format!("{:?}{}{:?}", std::time::SystemTime::now(), std::process::id(), std::thread::current().id());
    let id = blake3::hash(seed.as_bytes()).to_hex()[..16].to_string();
    db::setting_set(c, "deviceId", &json!(id))?;
    Ok(id)
}

/// Neuesten Stand festhalten (value None = entfernt / zurueck auf automatisch)
pub fn record(c: &Connection, kind: &str, key: &str, value: Option<Value>) -> Result<()> {
    let dev = device(c)?;
    c.execute("DELETE FROM change WHERE kind=?1 AND key=?2", params![kind, key])?;
    c.execute(
        "INSERT INTO change(at, device, kind, key, value) VALUES(?1, ?2, ?3, ?4, ?5)",
        params![db::now_ms(), dev, kind, key, value.map(|v| v.to_string())],
    )?;
    Ok(())
}

pub fn hash_of(c: &Connection, asset: i64) -> Result<String> {
    c.query_row("SELECT hash FROM asset WHERE id=?", [asset], |r| r.get(0)).optional()?.ok_or_else(|| anyhow!("unbekanntes Foto {asset}"))
}

// ---------- je Bereich: aktuellen Stand lesen und festhalten ----------
pub fn fav(c: &Connection, asset: i64, on: bool) -> Result<()> {
    record(c, "fav", &hash_of(c, asset)?, on.then(|| json!(true)))
}

pub fn date_fix(c: &Connection, asset: i64) -> Result<()> {
    let fix: Option<i64> = c.query_row("SELECT date_fix FROM asset WHERE id=?", [asset], |r| r.get(0))?;
    record(c, "date", &hash_of(c, asset)?, fix.map(|v| json!(v)))
}

/// Gesicht: bestaetigt (Person), kein Gesicht, ignorieren, sicher nicht … (None = offen)
pub fn face(c: &Connection, face_id: i64) -> Result<()> {
    let (key, v) = face_value(c, face_id)?;
    record(c, "face", &key, v)
}

/// Schluessel und heutiger Stand eines Gesichts
pub(crate) fn face_value(c: &Connection, face_id: i64) -> Result<(String, Option<Value>)> {
    let (hash, idx): (String, i64) = c.query_row("SELECT a.hash, f.idx FROM face f JOIN asset a ON a.id=f.asset_id WHERE f.id=?", [face_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let label: Option<(String, Option<String>)> = c
        .query_row("SELECT l.state, p.name FROM face_label l LEFT JOIN person p ON p.id=l.person_id WHERE l.face_id=?", [face_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let not: Vec<String> = c
        .prepare("SELECT p.name FROM face_reject r JOIN person p ON p.id=r.person_id WHERE r.face_id=? ORDER BY p.name")?
        .query_map([face_id], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    // Lage im Foto (0.3.0): das Handy erkennt keine Gesichter mehr selbst und legt benannte Gesichter damit an
    let bx: Option<[f64; 4]> = c
        .query_row("SELECT x, y, w, h FROM face WHERE id=?", [face_id], |r| {
            Ok([r.get::<_, Option<f64>>(0)?, r.get(1)?, r.get(2)?, r.get(3)?])
        })
        .optional()?
        .and_then(|b| Some([b[0]?, b[1]?, b[2]?, b[3]?]));
    let v = match (label, not.is_empty()) {
        (None, true) => None,
        (l, _) => Some(json!({ "state": l.as_ref().map(|x| x.0.clone()), "person": l.and_then(|x| x.1), "not": not, "box": bx })),
    };
    Ok((format!("{hash}#{idx}"), v))
}

/// Einmalig (0.3.0, PC): benannte Gesichter noch einmal festhalten – jetzt mit Lage im Foto, damit das Handy sie ohne
/// eigene Gesichtserkennung anlegen kann. Liefert die Anzahl (0 = schon erledigt).
pub fn face_boxes_once(c: &mut Connection) -> Result<usize> {
    if db::setting_get(c, "faceBox1")?.and_then(|v| v.as_bool()) == Some(true) {
        return Ok(0);
    }
    let tx = c.transaction()?;
    let ids: Vec<i64> = tx
        .prepare("SELECT l.face_id FROM face_label l JOIN face f ON f.id=l.face_id WHERE l.state='confirmed' AND l.person_id IS NOT NULL")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for &id in &ids {
        face(&tx, id)?;
    }
    db::setting_set(&tx, "faceBox1", &json!(true))?;
    tx.commit()?;
    Ok(ids.len())
}

pub fn person(c: &Connection, name: &str) -> Result<()> {
    let done: Option<bool> = c.query_row("SELECT done FROM person WHERE name=?", [name], |r| r.get(0)).optional()?;
    record(c, "person", name, done.map(|d| json!({ "done": d })))
}

/// Geburtstag einer Person (eigene Art: aeltere Versionen kennen sie nicht und lassen sie aus)
pub fn person_birth(c: &Connection, name: &str) -> Result<()> {
    let birth: Option<String> = c.query_row("SELECT birth FROM person WHERE name=?", [name], |r| r.get(0)).optional()?.flatten();
    record(c, "person_birth", name, birth.map(|b| json!({ "birth": b })))
}

pub fn person_rename(c: &Connection, old: &str, new: &str) -> Result<()> {
    record(c, "person_rename", old, Some(json!(new)))?;
    person(c, new)
}

/// Kennung eines Albums: automatisch ueber den Schluessel des Ereignisses, eigenes ueber album.uid (wird bei Bedarf vergeben)
pub fn album_key(c: &Connection, row: i64) -> Result<String> {
    let (kind, auto, uid): (String, Option<String>, Option<String>) =
        c.query_row("SELECT kind, auto_key, uid FROM album WHERE id=?", [row], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    if kind == "auto" {
        return Ok(format!("auto:{}", auto.unwrap_or_default()));
    }
    let uid = match uid {
        Some(u) => u,
        None => {
            let u = format!("{}-{row}", device(c)?);
            c.execute("UPDATE album SET uid=? WHERE id=?", params![u, row])?;
            u
        }
    };
    Ok(format!("manual:{uid}"))
}

pub fn album(c: &Connection, row: i64) -> Result<()> {
    let key = album_key(c, row)?;
    let v: Option<Value> = c
        .query_row("SELECT kind, title, override_kind, reviewed FROM album WHERE id=?", [row], |r| {
            Ok(json!({ "kind": r.get::<_, String>(0)?, "title": r.get::<_, Option<String>>(1)?, "override": r.get::<_, Option<String>>(2)?, "reviewed": r.get::<_, bool>(3)? }))
        })
        .optional()?;
    record(c, "album", &key, v)
}

/// Album geloescht (vorher die Kennung holen)
pub fn album_gone(c: &Connection, key: &str) -> Result<()> {
    record(c, "album", key, None)
}

/// Foto in einem Album: drin (eigenes), ausgeschlossen (automatisches) oder None = wie automatisch / nicht drin
pub fn album_asset(c: &Connection, row: i64, asset: i64) -> Result<()> {
    let key = format!("{}|{}", album_key(c, row)?, hash_of(c, asset)?);
    let ex: Option<bool> = c.query_row("SELECT excluded FROM album_asset WHERE album_id=? AND asset_id=?", (row, asset), |r| r.get(0)).optional()?;
    record(c, "album_asset", &key, ex.map(|e| json!({ "excluded": e })))
}

pub fn zone(c: &Connection, id: &str, z: Option<Value>) -> Result<()> {
    record(c, "zone", id, z)
}

/// Dokument: alle Korrekturen von Hand (doc.user) als ein Stand
pub fn doc(c: &Connection, asset: i64) -> Result<()> {
    let user: Option<String> = c.query_row("SELECT user FROM doc WHERE asset_id=?", [asset], |r| r.get(0)).optional()?;
    let v = user.and_then(|u| serde_json::from_str::<Value>(&u).ok()).filter(|v| v.as_object().map(|o| !o.is_empty()).unwrap_or(false));
    record(c, "doc", &hash_of(c, asset)?, v)
}

/// Frist: nur was von Hand kommt (eigene Frist, entfernt, erledigt); erkannte ohne Haken = nichts zu merken
pub fn doc_due(c: &Connection, asset: i64, kind: &str) -> Result<()> {
    let row: Option<(Option<i64>, String, bool)> =
        c.query_row("SELECT at, src, done FROM doc_due WHERE asset_id=? AND kind=?", params![asset, kind], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
    let v = match row {
        Some((at, src, done)) if src == "user" || done => Some(json!({ "at": at, "src": src, "done": done })),
        _ => None,
    };
    record(c, "doc_due", &format!("{}|{kind}", hash_of(c, asset)?), v)
}

pub fn doc_pick(c: &Connection, asset: i64, state: i64) -> Result<()> {
    record(c, "doc_pick", &hash_of(c, asset)?, Some(json!(state)))
}

// ---------- Lesen (fuer den Abgleich) ----------
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Change {
    pub seq: i64,
    pub at: i64,
    pub device: String,
    pub kind: String,
    pub key: String,
    pub value: Option<Value>,
}

/// Alles nach seq (0 = alles), aelteste zuerst
pub fn since(c: &Connection, seq: i64) -> Result<Vec<Change>> {
    let mut s = c.prepare("SELECT seq, at, device, kind, key, value FROM change WHERE seq > ? ORDER BY seq")?;
    let v = s
        .query_map([seq], |r| {
            Ok(Change {
                seq: r.get(0)?,
                at: r.get(1)?,
                device: r.get(2)?,
                kind: r.get(3)?,
                key: r.get(4)?,
                value: r.get::<_, Option<String>>(5)?.and_then(|s| serde_json::from_str(&s).ok()),
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(v)
}
