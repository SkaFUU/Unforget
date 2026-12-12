// Geraete von jemand anderem und geteilte Alben (feste Regeln, keine Rechte-Stufen):
// - „Meins“: alles gleicht sich ab wie bisher (diese Datei aendert dann nichts).
// - „Jemand anderes“: es gehen nur Alben, die mit genau diesem Geraet geteilt sind, samt Fotozuordnungen – nie
//   Favoriten, Personen, Gesichter, Datumskorrekturen, Zonen, Dokumente. Vom fremden Geraet wird nur angenommen,
//   was es zu einem geteilten Album hinzufuegt; alles andere wird verworfen.
// - Geteilte Alben: alle Beteiligten duerfen Fotos hinzufuegen; Fotos entfernen, umbenennen und loeschen darf nur
//   der Ersteller. Wer ein geteiltes Album bekommt, kann es nur bei sich entfernen (album.gone).
// Die Regeln gelten auf beiden Seiten: der PC filtert auch dann, wenn das fremde Handy noch eine alte Version hat.
use crate::changes::Change;
use crate::syncwire::Peer;
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};

/// Eigenes Album (Schluessel manual:<uid>) mit diesem Geraet geteilt?
pub fn shared_with(c: &Connection, album_key: &str, device: &str) -> Result<bool> {
    Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM album_share WHERE album_key=?1 AND device=?2)", params![album_key, device], |r| r.get(0))?)
}

/// Geteiltes Album, das dieses Geraet mit uns geteilt hat
pub fn received_from(c: &Connection, album_key: &str, device: &str) -> Result<bool> {
    let Some(uid) = album_key.strip_prefix("manual:") else { return Ok(false) };
    Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM album WHERE kind='manual' AND uid=?1 AND shared_from=?2)", params![uid, device], |r| r.get(0))?)
}

/// Gibt es das Album hier schon (egal von wem)? Automatische Alben werden nie geteilt.
fn album_exists(c: &Connection, album_key: &str) -> Result<bool> {
    let Some(uid) = album_key.strip_prefix("manual:") else { return Ok(true) };
    Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM album WHERE kind='manual' AND uid=?)", [uid], |r| r.get(0))?)
}

/// Foto hinzugefuegt (nicht entfernt, nicht ausgeschlossen)?
fn is_addition(ch: &Change) -> bool {
    ch.value.as_ref().filter(|v| !v.is_null()).map(|v| !v.get("excluded").and_then(|x| x.as_bool()).unwrap_or(false)).unwrap_or(false)
}

fn is_other(peer: &Peer) -> bool {
    peer.owner == "other"
}

/// Was an dieses Geraet geht. „Meins“: alles. „Jemand anderes“: nur geteilte Alben (siehe oben).
/// Eine zurueckgenommene Freigabe geht als „Album weg“ an genau dieses Geraet.
pub fn filter_out(c: &Connection, peer: &Peer, list: Vec<Change>) -> Result<Vec<Change>> {
    if !is_other(peer) {
        return Ok(list);
    }
    let mut out = vec![];
    for ch in list {
        match ch.kind.as_str() {
            // Ersteller: Name/Loeschen des geteilten Albums; „shared“ zeigt dem Empfaenger, dass es geteilt ist
            "album" => {
                if shared_with(c, &ch.key, &peer.device)? {
                    let value = ch.value.clone().map(|mut v| {
                        if let Some(o) = v.as_object_mut() {
                            o.insert("shared".into(), serde_json::Value::Bool(true));
                        }
                        v
                    });
                    out.push(Change { value, ..ch });
                }
            }
            "album_asset" => {
                let Some((k, _)) = ch.key.rsplit_once('|') else { continue };
                if shared_with(c, k, &peer.device)? {
                    // Ersteller: alle Fotozuordnungen des geteilten Albums
                    out.push(ch);
                } else if received_from(c, k, &peer.device)? && is_addition(&ch) {
                    // Empfaenger: nur Hinzufuegungen zurueck zum Ersteller
                    out.push(ch);
                }
            }
            "share" => {
                // Schluessel <Album>|<Geraet>: Freigabe fuer genau dieses Geraet zurueckgenommen -> Album weg
                if let Some((k, d)) = ch.key.rsplit_once('|') {
                    if d == peer.device && ch.value.as_ref().map(|v| v.is_null()).unwrap_or(true) {
                        out.push(Change { kind: "album".into(), key: k.to_string(), value: None, ..ch });
                    }
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Was von diesem Geraet angenommen wird. „Meins“: alles. „Jemand anderes“: nur Alben, die es mit uns teilt
/// (als Ersteller), und Hinzufuegungen zu Alben, die wir mit ihm teilen.
pub fn filter_in(c: &Connection, peer: &Peer, list: Vec<Change>) -> Result<Vec<Change>> {
    if !is_other(peer) {
        return Ok(list);
    }
    // Alben, die das fremde Geraet in dieser Lieferung als geteilt anlegt (deren Fotos duerfen gleich mit)
    let mut new_shared = std::collections::HashSet::new();
    let mut out = vec![];
    for ch in list {
        match ch.kind.as_str() {
            "album" => {
                // eigenes Album darf das fremde Geraet nicht aendern
                if shared_with(c, &ch.key, &peer.device)? {
                    continue;
                }
                let from_it = received_from(c, &ch.key, &peer.device)?;
                let marked = ch.value.as_ref().and_then(|v| v.get("shared")).and_then(|v| v.as_bool()).unwrap_or(false);
                let ok = match &ch.value {
                    // geteiltes Album des fremden Erstellers: neu oder schon von ihm
                    Some(v) if !v.is_null() => marked && (from_it || !album_exists(c, &ch.key)?),
                    // geloescht oder Freigabe zurueckgenommen: nur vom Ersteller
                    _ => from_it,
                };
                if ok {
                    if marked {
                        new_shared.insert(ch.key.clone());
                    }
                    out.push(ch);
                }
            }
            "album_asset" => {
                let Some((k, _)) = ch.key.rsplit_once('|') else { continue };
                if shared_with(c, k, &peer.device)? {
                    if is_addition(&ch) {
                        out.push(ch);
                    }
                } else if received_from(c, k, &peer.device)? || new_shared.contains(k) {
                    // Album des fremden Erstellers: alle seine Fotozuordnungen
                    out.push(ch);
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Nach dem Uebernehmen: neu angelegte Alben eines fremden Geraets als „von <Name>“ markieren
pub fn claim(c: &Connection, peer: &Peer, taken: &[Change]) -> Result<()> {
    if !is_other(peer) {
        return Ok(());
    }
    for ch in taken.iter().filter(|x| x.kind == "album" && x.value.as_ref().map(|v| !v.is_null()).unwrap_or(false)) {
        let Some(uid) = ch.key.strip_prefix("manual:") else { continue };
        c.execute(
            "UPDATE album SET shared_from=?2, shared_name=?3 WHERE kind='manual' AND uid=?1 AND shared_from IS NULL
               AND NOT EXISTS(SELECT 1 FROM album_share WHERE album_key=?4)",
            params![uid, peer.device, peer.name, ch.key],
        )?;
    }
    // Name des Teilenden aktuell halten
    c.execute("UPDATE album SET shared_name=?2 WHERE shared_from=?1", params![peer.device, peer.name])?;
    Ok(())
}

// ---------- eigenes Album mit einem Geraet teilen ----------

/// Album mit einem gekoppelten Geraet teilen (on) oder die Freigabe zuruecknehmen. Nur eigene Alben.
/// Beim Teilen werden Album und Fotozuordnungen neu ins Protokoll geschrieben, damit sie (auch wenn sie aelter sind
/// als der Stand des Geraets) beim naechsten Abgleich hinuebergehen.
pub fn share_album(c: &Connection, row: i64, device: &str, on: bool) -> Result<()> {
    let own: bool = c.query_row("SELECT kind='manual' AND shared_from IS NULL FROM album WHERE id=?", [row], |r| r.get(0)).optional()?.unwrap_or(false);
    if !own {
        anyhow::bail!("Nur eigene Alben lassen sich teilen");
    }
    let key = crate::changes::album_key(c, row)?;
    if on {
        let name: Option<String> = c.query_row("SELECT COALESCE(NULLIF(alias,''), name) FROM peer WHERE device=?", [device], |r| r.get(0)).optional()?;
        c.execute("INSERT OR IGNORE INTO album_share(album_key, device, added) VALUES(?,?,?)", params![key, device, crate::db::now_ms()])?;
        crate::changes::record(c, "share", &format!("{key}|{device}"), Some(serde_json::json!({ "name": name })))?;
        crate::changes::album(c, row)?;
        let assets: Vec<i64> = c.prepare("SELECT asset_id FROM album_asset WHERE album_id=? AND excluded=0")?.query_map([row], |r| r.get(0))?.collect::<Result<_, _>>()?;
        for a in assets {
            crate::changes::album_asset(c, row, a)?;
        }
    } else {
        c.execute("DELETE FROM album_share WHERE album_key=? AND device=?", params![key, device])?;
        crate::changes::record(c, "share", &format!("{key}|{device}"), None)?;
    }
    Ok(())
}

/// Mit welchen Geraeten ein eigenes Album geteilt ist
pub fn shares_of(c: &Connection, row: i64) -> Result<Vec<String>> {
    let key = crate::changes::album_key(c, row)?;
    Ok(c.prepare("SELECT device FROM album_share WHERE album_key=? ORDER BY added")?.query_map([key], |r| r.get(0))?.collect::<Result<_, _>>()?)
}

/// Darf dieses Geraet das Foto holen? (liegt in einem Album, das mit ihm geteilt ist)
pub fn may_fetch(c: &Connection, device: &str, hash: &str) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM album_share s JOIN album al ON 'manual:' || al.uid = s.album_key
           JOIN album_asset aa ON aa.album_id=al.id AND aa.excluded=0 JOIN asset a ON a.id=aa.asset_id
           WHERE s.device=?1 AND a.hash=?2)",
        params![device, hash],
        |r| r.get(0),
    )?)
}

/// Datei eines Fotos (erste vorhandene) mit Name, Aufnahme- und Aenderungszeit, Groesse
pub fn file_of(c: &Connection, hash: &str) -> Result<Option<(std::path::PathBuf, String, i64, i64, u64)>> {
    let mut s = c.prepare(
        "SELECT r.path, f.rel_path, a.name, a.taken_at, COALESCE(a.mtime, 0), a.size FROM asset a JOIN file f ON f.asset_id=a.id JOIN root r ON r.id=f.root_id WHERE a.hash=?",
    )?;
    let rows: Vec<(String, String, Option<String>, i64, i64, i64)> = s.query_map([hash], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?.collect::<Result<_, _>>()?;
    for (root, rel, name, taken, mtime, size) in rows {
        let p = std::path::Path::new(&root).join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        if p.is_file() {
            let n = name.unwrap_or_else(|| p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default());
            return Ok(Some((p, n, taken, mtime, size as u64)));
        }
    }
    Ok(None)
}

/// Dateien zu Fotos (fuer „Teilen“ an andere Apps): je Foto die erste vorhandene Datei
pub fn paths_of(c: &Connection, ids: &[i64]) -> Result<Vec<std::path::PathBuf>> {
    let mut out = vec![];
    for &id in ids {
        if let Some((p, ..)) = file_of(c, &crate::changes::hash_of(c, id)?)? {
            out.push(p);
        }
    }
    Ok(out)
}

/// Empfaenger: Fotos geteilter Alben dieses Geraets, die hier noch fehlen (Hash, Albumtitel)
pub fn wanted(c: &Connection, from: &str) -> Result<Vec<(String, String)>> {
    let albums: Vec<(String, String)> = c
        .prepare("SELECT uid, COALESCE(title, '') FROM album WHERE kind='manual' AND shared_from=? AND gone=0 AND uid IS NOT NULL")?
        .query_map([from], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut out = vec![];
    let mut seen = std::collections::HashSet::new();
    for (uid, title) in albums {
        let prefix = format!("manual:{uid}|");
        let keys: Vec<(String, Option<String>)> = c
            .prepare("SELECT key, value FROM change WHERE kind='album_asset' AND substr(key, 1, ?2) = ?1")?
            .query_map(params![prefix, prefix.len() as i64], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for (k, v) in keys {
            let added = v.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()).map(|v| !v.is_null() && !v.get("excluded").and_then(|x| x.as_bool()).unwrap_or(false)).unwrap_or(false);
            let hash = &k[prefix.len()..];
            if !added || !seen.insert(hash.to_string()) {
                continue;
            }
            let have: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM asset WHERE hash=?)", [hash], |r| r.get(0))?;
            if !have {
                out.push((hash.to_string(), title.clone()));
            }
        }
    }
    Ok(out)
}

/// Empfaenger: Fotos, die in Alben dieses Geraets liegen (hier hinzugefuegt) – gehen zum Ersteller, auch wenn die
/// eigene Sicherung aus ist oder der Ordner nicht gewaehlt ist
pub fn to_creator(c: &Connection, creator: &str) -> Result<std::collections::HashSet<String>> {
    let v: Vec<String> = c
        .prepare(
            "SELECT DISTINCT a.hash FROM album al JOIN album_asset aa ON aa.album_id=al.id AND aa.excluded=0 JOIN asset a ON a.id=aa.asset_id
             WHERE al.kind='manual' AND al.shared_from=? AND al.gone=0",
        )?
        .query_map([creator], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(v.into_iter().collect())
}

/// Empfaenger: geteiltes Album nur hier entfernen (kommt nicht wieder; der Ersteller behaelt es)
pub fn remove_here(c: &Connection, row: i64) -> Result<()> {
    let n = c.execute("UPDATE album SET gone=1 WHERE id=? AND shared_from IS NOT NULL", [row])?;
    if n == 0 {
        anyhow::bail!("Kein geteiltes Album");
    }
    Ok(())
}

// ---------- Fotos fremder Geraete: Geraete-Album ----------
// Gesichert wird wie bisher in den Zielordner. Sichtbar sind die Fotos aber nur im Geraete-Album „📱 <Name>“
// (asset.area = 'device'); in Zeitleiste, Suche, Karte, Ordnern, Personen und automatischen Alben erscheinen sie erst
// mit „Zu meinen Fotos“ (einzeln, Tabelle adopt) oder dem Schalter „In meiner Zeitleiste zeigen“ (peer_show).
// Beides geht ueber changes.rs an alle „Meins“-Geraete, nie an das fremde Geraet (filter_out laesst es nicht durch).

/// Bereich der Fotos fremder Geraete neu setzen (nach dem Einlesen, nach Schalter/Uebernehmen/Besitzer-Aenderung)
pub fn refresh_area(c: &Connection) -> Result<usize> {
    let hidden = "SELECT r.hash FROM received r WHERE r.owner='other' AND r.device NOT IN (SELECT device FROM peer_show)
                  AND r.hash NOT IN (SELECT hash FROM adopt)";
    let n = c.execute(&format!("UPDATE asset SET area='device' WHERE area='photos' AND hash IN ({hidden})"), [])?;
    let m = c.execute(&format!("UPDATE asset SET area='photos' WHERE area='device' AND hash NOT IN ({hidden})"), [])?;
    Ok(n + m)
}

/// Fremde Fotos „zu meinen Fotos“ (on) oder wieder nur im Geraete-Album
pub fn adopt(c: &Connection, ids: &[i64], on: bool) -> Result<()> {
    for &id in ids {
        let hash = crate::changes::hash_of(c, id)?;
        if on {
            c.execute("INSERT OR IGNORE INTO adopt(hash, added) VALUES(?,?)", params![hash, crate::db::now_ms()])?;
        } else {
            c.execute("DELETE FROM adopt WHERE hash=?", [&hash])?;
        }
        crate::changes::record(c, "adopt", &hash, on.then(|| serde_json::json!(true)))?;
    }
    refresh_area(c)?;
    Ok(())
}

/// Schalter „Fotos dieses Geraets in meiner Zeitleiste zeigen“
pub fn set_show(c: &Connection, device: &str, on: bool) -> Result<()> {
    if on {
        c.execute("INSERT OR IGNORE INTO peer_show(device) VALUES(?)", [device])?;
    } else {
        c.execute("DELETE FROM peer_show WHERE device=?", [device])?;
    }
    crate::changes::record(c, "peer_show", device, on.then(|| serde_json::json!(true)))?;
    refresh_area(c)?;
    Ok(())
}

/// Aenderung von einem „Meins“-Geraet anwenden (sync.rs); false = keine dieser Arten
pub fn apply(c: &Connection, kind: &str, key: &str, on: bool) -> Result<bool> {
    match kind {
        "adopt" => {
            if on {
                c.execute("INSERT OR IGNORE INTO adopt(hash, added) VALUES(?,?)", params![key, crate::db::now_ms()])?;
            } else {
                c.execute("DELETE FROM adopt WHERE hash=?", [key])?;
            }
        }
        "peer_show" => {
            if on {
                c.execute("INSERT OR IGNORE INTO peer_show(device) VALUES(?)", [key])?;
            } else {
                c.execute("DELETE FROM peer_show WHERE device=?", [key])?;
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

#[derive(serde::Serialize, Debug, Clone)]
pub struct DeviceAlbum {
    pub device: String,
    pub name: String,
    pub count: usize,
    pub cover: Option<i64>,
    pub start: i64,
    pub end: i64,
    /// Schalter „In meiner Zeitleiste zeigen“
    pub shown: bool,
}

/// Je fremdem Geraet ein Album mit seinen gesicherten Fotos
pub fn device_albums(c: &Connection) -> Result<Vec<DeviceAlbum>> {
    let mut s = c.prepare(
        "SELECT r.device, COALESCE(NULLIF(p.alias,''), p.name, ''), COUNT(a.id), MIN(a.taken_at), MAX(a.taken_at),
                (SELECT a2.id FROM received r2 JOIN asset a2 ON a2.hash=r2.hash WHERE r2.device=r.device ORDER BY a2.taken_at DESC LIMIT 1),
                EXISTS(SELECT 1 FROM peer_show w WHERE w.device=r.device)
         FROM received r JOIN asset a ON a.hash=r.hash LEFT JOIN peer p ON p.device=r.device
         WHERE r.owner='other' AND a.area IN ('photos','device') AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id)
         GROUP BY r.device ORDER BY 2",
    )?;
    let v = s
        .query_map([], |r| {
            Ok(DeviceAlbum {
                device: r.get(0)?,
                name: r.get(1)?,
                count: r.get::<_, i64>(2)? as usize,
                start: r.get(3)?,
                end: r.get(4)?,
                cover: r.get(5)?,
                shown: r.get(6)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

/// Fotos eines fremden Geraets (neueste zuerst) und welche davon schon „zu meinen Fotos“ gehoeren
pub fn device_photos(c: &Connection, device: &str) -> Result<(Vec<i64>, Vec<i64>)> {
    let mut s = c.prepare(
        "SELECT a.id, EXISTS(SELECT 1 FROM adopt x WHERE x.hash=a.hash) FROM received r JOIN asset a ON a.hash=r.hash
         WHERE r.device=? AND r.owner='other' AND a.area IN ('photos','device') AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id)
         ORDER BY a.taken_at DESC, a.id DESC",
    )?;
    let mut all = vec![];
    let mut adopted = vec![];
    for r in s.query_map([device], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)))? {
        let (id, ad) = r?;
        all.push(id);
        if ad {
            adopted.push(id);
        }
    }
    Ok((all, adopted))
}

/// Ist das Foto von einem fremden Geraet (und wenn ja, schon „zu meinen Fotos“)?
pub fn foreign_state(c: &Connection, asset: i64) -> Result<Option<bool>> {
    Ok(c
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM adopt x WHERE x.hash=a.hash) FROM asset a JOIN received r ON r.hash=a.hash WHERE a.id=? AND r.owner='other'",
            [asset],
            |r| r.get(0),
        )
        .optional()?)
}

/// Wer hat dieses Album geteilt? (Kennung, Name) – None = eigenes Album
pub fn album_origin(c: &Connection, row: i64) -> Result<Option<(String, String)>> {
    Ok(c
        .query_row("SELECT shared_from, COALESCE(shared_name, '') FROM album WHERE id=? AND shared_from IS NOT NULL", [row], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes;
    use crate::db::{self, Db};

    fn dev(name: &str) -> Db {
        let dir = std::env::temp_dir().join(format!("uf-share-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Db::open(&dir.join("t.db")).unwrap()
    }
    fn photo(c: &Connection, hash: &str) -> i64 {
        c.execute("INSERT INTO asset(hash, size, kind, taken_at, day, created, updated) VALUES(?1, 1, 'photo', 1700000000000, 20231114, 0, 0)", [hash]).unwrap();
        let id = c.last_insert_rowid();
        c.execute("INSERT INTO face(asset_id, idx, emb, model_ver) VALUES(?, 0, x'00', 1)", [id]).unwrap();
        id
    }
    fn peer(device: &str, owner: &str) -> Peer {
        Peer {
            device: device.into(),
            name: "Anna".into(),
            own_name: "Anna".into(),
            alias: None,
            role: "phone".into(),
            owner: owner.into(),
            addr: None,
            added: 0,
            seen: None,
            pulled_seq: 0,
            pushed_seq: 0,
            paired: true,
        }
    }
    fn kinds(v: &[Change]) -> Vec<String> {
        v.iter().map(|x| x.kind.clone()).collect()
    }

    /// „Meins“: alles geht, wie bisher. „Jemand anderes“: nur das geteilte Album, ohne Namen und Favoriten.
    #[test]
    fn mine_everything_other_only_shared_albums() {
        let pc = dev("pc");
        let mut c = pc.conn().unwrap();
        let a = photo(&c, "h1");
        let b = photo(&c, "h2");
        db::fav_set(&mut c, &[a], true).unwrap();
        crate::people::write_label(&c, c.query_row("SELECT id FROM face WHERE asset_id=?", [a], |r| r.get(0)).unwrap(), Some(&crate::cluster::Label::Person("Bert".into()))).unwrap();
        crate::edit::set_date(&mut c, &[b], Some(946_684_800_000)).unwrap();
        changes::zone(&c, "z1", Some(serde_json::json!({"id":"z1"}))).unwrap();
        let shared = crate::albums::create(&c, "Urlaub", &[a, b]).unwrap();
        let _private = crate::albums::create(&c, "Privat", &[a]).unwrap();
        let skey = changes::album_key(&c, shared.trim_start_matches("m:").parse().unwrap()).unwrap();
        c.execute("INSERT INTO album_share(album_key, device, added) VALUES(?, 'anna', 0)", [&skey]).unwrap();

        let all = changes::since(&c, 0).unwrap();
        // meins: unveraendert
        assert_eq!(filter_out(&c, &peer("anna", "mine"), all.clone()).unwrap().len(), all.len());
        // jemand anderes: nur das geteilte Album mit seinen zwei Fotos
        let out = filter_out(&c, &peer("anna", "other"), all.clone()).unwrap();
        assert!(out.iter().all(|x| x.kind == "album" || x.kind == "album_asset"), "{:?}", kinds(&out));
        assert!(out.iter().all(|x| x.key.starts_with(&skey)), "nur das geteilte Album");
        assert_eq!(out.iter().filter(|x| x.kind == "album_asset").count(), 2);
        assert_eq!(out.iter().filter(|x| x.kind == "album").count(), 1);
        // ein anderes fremdes Geraet bekommt gar nichts
        assert!(filter_out(&c, &peer("fritz", "other"), all).unwrap().is_empty());

        // Freigabe zurueckgenommen: Album weg (nur fuer dieses Geraet)
        c.execute("DELETE FROM album_share WHERE album_key=?", [&skey]).unwrap();
        changes::record(&c, "share", &format!("{skey}|anna"), None).unwrap();
        let last = changes::since(&c, 0).unwrap();
        let out = filter_out(&c, &peer("anna", "other"), last).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].kind.as_str(), out[0].key.as_str(), out[0].value.is_none()), ("album", skey.as_str(), true));
    }

    /// Eingehend vom fremden Geraet: nur Hinzufuegungen zu geteilten Alben; Namen, Favoriten, Entfernen verworfen.
    /// Vom fremden Ersteller: dessen Album wird angelegt und als „von Anna“ markiert.
    #[test]
    fn incoming_from_other() {
        let (pc, anna) = (dev("pc2"), dev("anna2"));
        let (cp, ca) = (pc.conn().unwrap(), anna.conn().unwrap());
        let p_pc = photo(&cp, "h1");
        let p_anna = photo(&ca, "h1");
        let a2 = photo(&ca, "h9");
        let _ = p_pc;
        // PC teilt „Urlaub“ mit Anna
        let shared = crate::albums::create(&cp, "Urlaub", &[p_pc]).unwrap();
        let skey = changes::album_key(&cp, shared.trim_start_matches("m:").parse().unwrap()).unwrap();
        cp.execute("INSERT INTO album_share(album_key, device, added) VALUES(?, 'anna', 0)", [&skey]).unwrap();
        // Anna bekommt das Album (PC-Sicht: Anna ist jemand anderes; Anna-Sicht: der PC auch)
        let to_anna = filter_out(&cp, &peer("anna", "other"), changes::since(&cp, 0).unwrap()).unwrap();
        let pc_for_anna = peer(&changes::device(&cp).unwrap(), "other");
        let accepted = filter_in(&ca, &pc_for_anna, to_anna).unwrap();
        crate::sync::merge(&mut anna.conn().unwrap(), &accepted).unwrap();
        claim(&ca, &pc_for_anna, &accepted).unwrap();
        let (title, from): (String, String) = ca.query_row("SELECT title, shared_from FROM album WHERE kind='manual'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(title, "Urlaub");
        assert_eq!(from, changes::device(&cp).unwrap());
        let row: i64 = ca.query_row("SELECT id FROM album WHERE kind='manual'", [], |r| r.get(0)).unwrap();
        let n: i64 = ca.query_row("SELECT COUNT(*) FROM album_asset WHERE album_id=?", [row], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "Foto des geteilten Albums (bei Anna vorhanden)");
        let _ = p_anna;

        // Anna: Favorit, Name, eigenes Album, Foto hinzufuegen, Album umbenennen
        db::fav_set(&mut anna.conn().unwrap(), &[a2], true).unwrap();
        crate::people::write_label(&ca, ca.query_row("SELECT id FROM face WHERE asset_id=?", [a2], |r| r.get(0)).unwrap(), Some(&crate::cluster::Label::Person("Geheim".into()))).unwrap();
        crate::albums::create(&ca, "Annas Album", &[a2]).unwrap();
        crate::albums::add(&ca, &format!("m:{row}"), &[a2]).unwrap();
        ca.execute("UPDATE album SET title='Umbenannt' WHERE id=?", [row]).unwrap();
        changes::album(&ca, row).unwrap();
        // Annas hinzugefuegtes Foto geht zum Ersteller (auch ohne Sicherung); ihre anderen Fotos nicht
        let send: Vec<String> = to_creator(&ca, &changes::device(&cp).unwrap()).unwrap().into_iter().collect();
        assert!(send.contains(&"h9".to_string()) && send.len() == 2, "{send:?}");
        // was Anna schickt (ihre Seite filtert schon) ...
        let from_anna = filter_out(&ca, &pc_for_anna, changes::since(&ca, 0).unwrap()).unwrap();
        assert!(from_anna.iter().all(|x| x.kind == "album_asset"), "{:?}", kinds(&from_anna));
        // ... und was der PC annimmt, auch wenn Anna alles ungefiltert schickt (alte Version)
        let all_from_anna: Vec<Change> = changes::since(&ca, 0).unwrap().into_iter().filter(|x| x.device != changes::device(&cp).unwrap()).collect();
        let took = filter_in(&cp, &peer("anna", "other"), all_from_anna).unwrap();
        assert_eq!(kinds(&took), vec!["album_asset"], "nur die Hinzufuegung zum geteilten Album");
        assert!(took[0].key.starts_with(&skey) && took[0].key.ends_with("|h9"));
        crate::sync::merge(&mut pc.conn().unwrap(), &took).unwrap();
        let t: String = cp.query_row("SELECT title FROM album WHERE uid=?", [skey.trim_start_matches("manual:")], |r| r.get(0)).unwrap();
        assert_eq!(t, "Urlaub", "umbenennen darf nur der Ersteller");
        assert_eq!(cp.query_row("SELECT COUNT(*) FROM person", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "keine Personennamen");
        assert_eq!(cp.query_row("SELECT COUNT(*) FROM album WHERE kind='manual'", [], |r| r.get::<_, i64>(0)).unwrap(), 1, "Annas eigenes Album nicht");

        // Anna hat das Foto h1 schon; nach einem neuen Foto im Album fehlt es ihr -> wanted
        let p3 = photo(&cp, "h3");
        crate::albums::add(&cp, &shared, &[p3]).unwrap();
        let to_anna = filter_out(&cp, &peer("anna", "other"), changes::since(&cp, 0).unwrap()).unwrap();
        let acc = filter_in(&ca, &pc_for_anna, to_anna).unwrap();
        crate::sync::merge(&mut anna.conn().unwrap(), &acc).unwrap();
        let want: Vec<String> = wanted(&ca, &changes::device(&cp).unwrap()).unwrap().into_iter().map(|x| x.0).collect();
        assert_eq!(want, vec!["h3".to_string()]);
        assert!(may_fetch(&cp, "anna", "h3").unwrap(), "Foto des geteilten Albums");
        assert!(!may_fetch(&cp, "anna", "h2").unwrap() && !may_fetch(&cp, "fritz", "h3").unwrap(), "sonst nichts");

        // Entfernen eines Fotos durch Anna: bei ihr nicht erlaubt; schickt es eine alte Version trotzdem: verworfen
        assert!(crate::albums::exclude(&ca, &crate::albums::analyze(&ca, &Default::default()).unwrap(), &format!("m:{row}"), &[p_anna], false).is_err());
        assert!(crate::albums::set(&ca, &crate::albums::analyze(&ca, &Default::default()).unwrap(), &format!("m:{row}"), None, Some("Neu"), None).is_err());
        changes::record(&ca, "album_asset", &format!("{skey}|h1"), None).unwrap();
        let rm: Vec<Change> = changes::since(&ca, 0).unwrap().into_iter().filter(|x| x.kind == "album_asset" && x.value.is_none()).collect();
        assert!(!rm.is_empty());
        assert!(filter_in(&cp, &peer("anna", "other"), rm).unwrap().is_empty());

        // „bei mir entfernen“: weg bei Anna, nicht beim Ersteller
        remove_here(&ca, row).unwrap();
        assert!(wanted(&ca, &changes::device(&cp).unwrap()).unwrap().is_empty());
        assert!(remove_here(&cp, shared.trim_start_matches("m:").parse().unwrap()).is_err(), "eigenes Album: nicht so");
    }

    /// Geraete-Album: fremde Fotos nicht in der Zeitleiste; „Zu meinen Fotos“ und Schalter zeigen sie; Trennen zeigt nichts
    #[test]
    fn device_album() {
        let pc = dev("pc4");
        let c = pc.conn().unwrap();
        let mine = photo(&c, "m1");
        let f: Vec<i64> = ["f1", "f2", "f3"].iter().map(|h| photo(&c, h)).collect();
        // Datei je Foto (sichtbar sind nur Fotos mit Datei)
        c.execute("INSERT INTO root(id, path, added) VALUES(1, 'C:/Ziel', 1)", []).unwrap();
        for (i, id) in std::iter::once(mine).chain(f.iter().copied()).enumerate() {
            c.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(?, 1, ?, '', 1, 1)", rusqlite::params![id, format!("{i}.jpg")]).unwrap();
        }
        c.execute("INSERT INTO peer(device, name, role, key, added, owner) VALUES('anna', 'Anna', 'phone', x'00', 1, 'other')", []).unwrap();
        for h in ["f1", "f2", "f3"] {
            c.execute("INSERT INTO received(hash, device, path, at, owner) VALUES(?, 'anna', 'x', 1, 'other')", [h]).unwrap();
        }
        refresh_area(&c).unwrap();
        let tl = |c: &Connection| crate::library::timeline(c).unwrap().ids;
        assert_eq!(tl(&c), vec![mine], "meine Zeitleiste ohne fremde Fotos");
        let q = crate::search::Query { text: "jpg".into(), ..Default::default() };
        let found = crate::search::search(&c, &q, &Default::default(), &Default::default(), None).unwrap().ids;
        assert!(!found.contains(&f[0]), "Suche ohne fremde Fotos: {found:?}");
        assert!(crate::library::geo(&c).unwrap().ids.iter().all(|x| !f.contains(x)), "Karte ohne fremde Fotos");
        let da = device_albums(&c).unwrap();
        assert_eq!((da.len(), da[0].name.as_str(), da[0].count), (1, "Anna", 3));
        // zwei Fotos „zu meinen Fotos“: genau diese zwei kommen dazu
        adopt(&c, &[f[0], f[2]], true).unwrap();
        let mut v = tl(&c);
        v.sort();
        let mut want = vec![mine, f[0], f[2]];
        want.sort();
        assert_eq!(v, want);
        assert_eq!(device_photos(&c, "anna").unwrap().1.len(), 2, "im Geraete-Album als übernommen markiert");
        assert_eq!(foreign_state(&c, f[0]).unwrap(), Some(true));
        assert_eq!(foreign_state(&c, mine).unwrap(), None);
        // Schalter: alle Fotos des Geraets
        set_show(&c, "anna", true).unwrap();
        assert_eq!(tl(&c).len(), 4);
        set_show(&c, "anna", false).unwrap();
        assert_eq!(tl(&c).len(), 3);
        // „Zu meinen Fotos“ und Schalter stehen im Protokoll (fuer meine Geraete), gehen aber nie zum fremden Geraet
        let all = changes::since(&c, 0).unwrap();
        assert!(all.iter().any(|x| x.kind == "adopt") && all.iter().any(|x| x.kind == "peer_show"));
        assert!(filter_out(&c, &peer("anna", "other"), all).unwrap().is_empty());
        // Trennen: die gesicherten Fotos bleiben, und sie tauchen nicht ploetzlich in der Zeitleiste auf
        crate::syncwire::remove_peer(&c, "anna").unwrap();
        refresh_area(&c).unwrap();
        assert_eq!(tl(&c).len(), 3);
        assert_eq!(device_albums(&c).unwrap()[0].count, 3);
        // als „Meins“ eingestuft: alle sichtbar
        c.execute("INSERT INTO peer(device, name, role, key, added, owner) VALUES('anna', 'Anna', 'phone', x'00', 1, 'other')", []).unwrap();
        crate::syncwire::set_owner(&c, "anna", "mine").unwrap();
        refresh_area(&c).unwrap();
        assert_eq!(tl(&c).len(), 4);
    }

    /// Teilen ueber share_album: Freigabe im Protokoll, alte Fotozuordnungen gehen trotzdem hinueber
    #[test]
    fn share_and_unshare() {
        let pc = dev("pc3");
        let c = pc.conn().unwrap();
        let a = photo(&c, "h1");
        let id = crate::albums::create(&c, "Fest", &[a]).unwrap();
        let row: i64 = id.trim_start_matches("m:").parse().unwrap();
        let before: i64 = c.query_row("SELECT MAX(seq) FROM change", [], |r| r.get(0)).unwrap();
        share_album(&c, row, "anna", true).unwrap();
        assert_eq!(shares_of(&c, row).unwrap(), vec!["anna".to_string()]);
        // was Anna ab ihrem Stand (before) bekommt: Album und Foto
        let out = filter_out(&c, &peer("anna", "other"), changes::since(&c, before).unwrap()).unwrap();
        assert_eq!(kinds(&out).iter().filter(|k| *k == "album").count(), 1);
        assert_eq!(kinds(&out).iter().filter(|k| *k == "album_asset").count(), 1);
        assert_eq!(out.iter().find(|x| x.kind == "album").unwrap().value.as_ref().unwrap()["shared"], serde_json::json!(true));
        share_album(&c, row, "anna", false).unwrap();
        assert!(shares_of(&c, row).unwrap().is_empty());
    }
}
