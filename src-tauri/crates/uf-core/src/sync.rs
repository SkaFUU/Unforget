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

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Merged {
    /// uebernommen und angewandt
    pub taken: usize,
    /// eigene Aenderung war neuer (oder gleich)
    pub kept: usize,
    /// gemerkt, Ziel fehlt hier noch (Foto, Gesicht, Album)
    pub pending: usize,
}

/// Fremde Aenderungen uebernehmen (neuere gewinnt)
pub fn merge(c: &mut Connection, incoming: &[Change]) -> Result<Merged> {
    let mut m = Merged::default();
    let tx = c.transaction()?;
    for ch in incoming {
        let mine: Option<(i64, String)> =
            tx.query_row("SELECT at, device FROM change WHERE kind=?1 AND key=?2", params![ch.kind, ch.key], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        if let Some((at, dev)) = mine {
            if (at, dev.as_str()) >= (ch.at, ch.device.as_str()) {
                m.kept += 1;
                continue;
            }
        }
        let done = apply(&tx, ch)?;
        store(&tx, ch)?;
        if done { m.taken += 1 } else { m.pending += 1 }
    }
    // Fotos fremder Geraete: sichtbar oder nur im Geraete-Album (adopt/peer_show koennen sich geaendert haben)
    crate::share::refresh_area(&tx)?;
    tx.commit()?;
    Ok(m)
}

/// Fremde Aenderungen erneut anwenden (nach dem Einlesen neuer Fotos); liefert, wie viele ein Ziel hatten.
/// Das Protokoll bleibt dabei unveraendert (sonst bekaeme jede Zeile einen neuen Stand und ginge erneut an alle Geraete).
pub fn reapply(c: &mut Connection) -> Result<usize> {
    let me = crate::changes::device(c)?;
    let all: Vec<Change> = crate::changes::since(c, 0)?.into_iter().filter(|x| x.device != me).collect();
    let tx = c.transaction()?;
    let mut n = 0;
    for ch in &all {
        if apply(&tx, ch)? {
            n += 1;
        }
    }
    crate::share::refresh_area(&tx)?;
    tx.commit()?;
    Ok(n)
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
                crate::people::write_label(c, f, label.as_ref())?;
            }
            // Name am PC wieder entfernt: ein nur dafuer angelegtes Gesicht (ohne Merkmale) verschwindet
            if !matches!(label, Some(crate::cluster::Label::Person(_))) {
                for &f in &faces {
                    c.execute("DELETE FROM face WHERE id=? AND model_ver=0 AND length(emb)=0", [f])?;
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
            let target: Option<i64> = c.query_row("SELECT id FROM person WHERE name=?", [new], |r| r.get(0)).optional()?;
            match target {
                // gleicher Name existiert schon: zusammenfuehren
                Some(t) => {
                    c.execute("UPDATE face_label SET person_id=?2 WHERE person_id=?1", params![old, t])?;
                    c.execute("UPDATE OR IGNORE face_reject SET person_id=?2 WHERE person_id=?1", params![old, t])?;
                    c.execute("UPDATE person_lib SET person_id=?2 WHERE person_id=?1", params![old, t])?;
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
