// Neue Ordner am Handy (0.3.0): nie still aufnehmen. Jeder neue Ordner mit Fotos/Videos wird einmal gefragt:
// „anzeigen?“ (Handy-Bibliothek) und „sichern?“ (Regel, Antwort auch am PC in der Ansicht „Handys“ moeglich).
// Was angezeigt wird und was uebertragen wird, ist getrennt: anzeigen = Bibliothek des Handys, sichern = Regel.
// Ordner werden zu Einheiten zusammengefasst, wie man sie kennt: DCIM/Camera, Pictures/Instagram, WhatsApp-Medien
// (…/WhatsApp/Media), Download, Movies/… Entschiedene Einheiten stehen in der Einstellung folderKnown (relativ zum
// Speicher). Fehlt sie (erster Start mit 0.3.0), gilt alles, was schon angezeigt wird, als entschieden.
use crate::db;
use crate::syncrules::{base_name, overlaps, PHONE_ROOT};
use anyhow::Result;
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const KNOWN: &str = "folderKnown";

/// Einheit eines Ordners (relativ zum Speicher); None = nie fragen (versteckt, Android/data …)
pub fn unit(rel: &str) -> Option<String> {
    let parts: Vec<&str> = rel.split('/').filter(|x| !x.is_empty()).collect();
    let first = *parts.first()?;
    let lower = first.to_lowercase();
    let cut = if lower == "android" {
        // Android/media/<App>/…: Medien einer App; mit …/Media darin (WhatsApp) bis dorthin
        if parts.len() < 3 || !parts[1].eq_ignore_ascii_case("media") {
            return None;
        }
        match parts.iter().skip(3).position(|p| p.eq_ignore_ascii_case("media")) {
            Some(i) => 3 + i + 1,
            None => 3,
        }
    } else if parts.len() >= 2 && parts[1].eq_ignore_ascii_case("media") {
        2 // WhatsApp/Media (alte Ablage), Telegram/Media …
    } else if matches!(lower.as_str(), "dcim" | "pictures" | "movies") && parts.len() >= 2 {
        2
    } else {
        1
    };
    let u = &parts[..cut];
    if u.iter().any(|p| p.starts_with('.')) {
        return None;
    }
    Some(u.join("/"))
}

/// Anzeigename: …/WhatsApp/Media -> WhatsApp, DCIM/Camera -> Kamera, sonst der letzte Teil
pub fn name(rel: &str) -> String {
    let parts: Vec<&str> = rel.split('/').filter(|x| !x.is_empty()).collect();
    if parts.len() >= 2 && parts.last().is_some_and(|p| p.eq_ignore_ascii_case("media")) {
        return parts[parts.len() - 2].to_string();
    }
    if rel.eq_ignore_ascii_case("DCIM/Camera") {
        return "Kamera".into();
    }
    base_name(rel)
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Unit {
    /// absolut (/storage/emulated/0/…)
    pub path: String,
    pub rel: String,
    pub name: String,
    pub files: i64,
    /// wird am Handy angezeigt (liegt in der Bibliothek, nicht ausgeschlossen)
    pub shown: bool,
    /// hat eine Regel (an oder aus) – „sichern?“ ist beantwortet
    pub ruled: bool,
}

/// Ordner mit Medien (relativ zum Speicher, Anzahl Dateien) -> Einheiten
pub fn units(dirs: &[(String, i64)]) -> Vec<(String, i64)> {
    let mut m: BTreeMap<String, (String, i64)> = BTreeMap::new();
    for (d, n) in dirs {
        if let Some(u) = unit(d) {
            let e = m.entry(u.to_lowercase()).or_insert((u, 0));
            e.1 += n;
        }
    }
    m.into_values().filter(|(_, n)| *n > 0).collect()
}

fn abs(rel: &str) -> String {
    format!("{PHONE_ROOT}/{rel}")
}

fn under(p: &str, base: &str) -> bool {
    overlaps(base, p) && p.trim_end_matches('/').len() >= base.trim_end_matches('/').len()
}

pub fn known(c: &Connection) -> Result<Option<Vec<String>>> {
    Ok(db::setting_get(c, KNOWN)?.and_then(|v| serde_json::from_value(v).ok()))
}

pub fn add_known(c: &Connection, rel: &str) -> Result<()> {
    let mut k = known(c)?.unwrap_or_default();
    if !k.iter().any(|x| x.eq_ignore_ascii_case(rel)) {
        k.push(rel.to_string());
        db::setting_set(c, KNOWN, &json!(k))?;
    }
    Ok(())
}

/// Einheiten mit Zustand. Beim ersten Aufruf: alles Angezeigte gilt als entschieden.
/// device = dieses Handy (Regeln)
pub fn list(c: &Connection, device: &str, dirs: &[(String, i64)]) -> Result<(Vec<Unit>, Vec<String>)> {
    let roots: Vec<String> = crate::library::roots(c)?.into_iter().filter(|r| r.area != "documents").map(|r| r.path).collect();
    let excl = crate::unpair::excluded(c)?;
    let rules = crate::syncrules::list(c, Some(device))?;
    let all: Vec<Unit> = units(dirs)
        .into_iter()
        .map(|(rel, files)| {
            let p = abs(&rel);
            let shown = roots.iter().any(|r| under(&p, r)) && !excl.iter().any(|x| under(&p, x));
            let ruled = rules.iter().any(|r| overlaps(&r.phone, &p));
            Unit { name: name(&rel), path: p, rel, files, shown, ruled }
        })
        .collect();
    let known = match known(c)? {
        Some(k) => k,
        None => {
            let k: Vec<String> = all.iter().filter(|u| u.shown).map(|u| u.rel.clone()).collect();
            db::setting_set(c, KNOWN, &json!(k))?;
            k
        }
    };
    Ok((all, known))
}

/// Noch nicht entschiedene Einheiten
pub fn pending(c: &Connection, device: &str, dirs: &[(String, i64)]) -> Result<Vec<Unit>> {
    let (all, known) = list(c, device, dirs)?;
    Ok(all.into_iter().filter(|u| !known.iter().any(|k| k.eq_ignore_ascii_case(&u.rel))).collect())
}

/// Gehoert ein Foto (absoluter Pfad) zu einer noch nicht entschiedenen Einheit? (geht dann nicht ueber
/// „Alle übrigen Foto-Ordner“, bis gefragt wurde). Ohne folderKnown: nein.
pub fn undecided(known: &Option<Vec<String>>, path: &str) -> bool {
    let Some(k) = known else { return false };
    let Some(rel) = path.strip_prefix(PHONE_ROOT) else { return false };
    let Some(u) = unit(rel.trim_start_matches('/')) else { return false };
    !k.iter().any(|x| x.eq_ignore_ascii_case(&u))
}

/// Fuer den PC (caps.newDirs): offene Einheiten ohne Regel
pub fn for_pc(units: &[Unit]) -> Value {
    json!(units.iter().filter(|u| !u.ruled).map(|u| json!({ "path": u.path, "name": u.name, "files": u.files })).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn einheiten() {
        assert_eq!(unit("DCIM/Camera").as_deref(), Some("DCIM/Camera"));
        assert_eq!(unit("DCIM/Camera/sub").as_deref(), Some("DCIM/Camera"));
        assert_eq!(unit("Pictures").as_deref(), Some("Pictures"));
        assert_eq!(unit("Pictures/Instagram").as_deref(), Some("Pictures/Instagram"));
        assert_eq!(unit("Android/media/com.whatsapp/WhatsApp/Media/WhatsApp Images/Sent").as_deref(), Some("Android/media/com.whatsapp/WhatsApp/Media"));
        assert_eq!(unit("Android/media/org.telegram/Bilder").as_deref(), Some("Android/media/org.telegram"));
        assert_eq!(unit("WhatsApp/Media/WhatsApp Images").as_deref(), Some("WhatsApp/Media"));
        assert_eq!(unit("Download/Unforget").as_deref(), Some("Download"));
        assert_eq!(unit("Android/data/x/y"), None);
        assert_eq!(unit("DCIM/.thumbnails"), None);
        assert_eq!(unit("WhatsApp/Media/.Statuses").as_deref(), Some("WhatsApp/Media"));
        assert_eq!(name("Android/media/com.whatsapp/WhatsApp/Media"), "WhatsApp");
        assert_eq!(name("DCIM/Camera"), "Kamera");
        assert_eq!(name("Documents/UF-Test"), "UF-Test");
        let u = units(&[("WhatsApp/Media/WhatsApp Images".into(), 3), ("WhatsApp/Media/WhatsApp Video".into(), 2), ("DCIM/.thumbnails".into(), 9)]);
        assert_eq!(u, vec![("WhatsApp/Media".to_string(), 5)]);
    }

    #[test]
    fn erst_fragen() {
        let dir = std::env::temp_dir().join(format!("uf-phonedirs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let d = crate::db::Db::open(&dir.join("t.db")).unwrap();
        let c = d.conn().unwrap();
        // Bibliothek des Handys (den Pfad gibt es am PC nicht, daher direkt)
        c.execute("INSERT INTO root(path, area, added) VALUES('/storage/emulated/0/DCIM', 'photos', 0)", []).unwrap();
        let dirs = vec![("DCIM/Camera".to_string(), 10), ("Android/media/com.whatsapp/WhatsApp/Media/WhatsApp Images".to_string(), 4)];
        // erster Start: Kamera wird schon angezeigt -> entschieden; WhatsApp -> fragen
        let p = pending(&c, "dev1", &dirs).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].name, "WhatsApp");
        assert!(!p[0].shown && !p[0].ruled);
        let k = known(&c).unwrap();
        assert!(undecided(&k, "/storage/emulated/0/Android/media/com.whatsapp/WhatsApp/Media/WhatsApp Images/a.jpg"));
        assert!(!undecided(&k, "/storage/emulated/0/DCIM/Camera/a.jpg"));
        // neuer Ordner unter einer Bibliothek: wird angezeigt, aber „sichern?“ ist offen
        let mut dirs2 = dirs.clone();
        dirs2.push(("DCIM/Insta".into(), 2));
        let p = pending(&c, "dev1", &dirs2).unwrap();
        assert_eq!(p.len(), 2);
        assert!(p.iter().any(|u| u.rel == "DCIM/Insta" && u.shown));
        // am PC beantwortet (Regel aus) -> ruled, fuer den PC nicht mehr offen
        crate::syncrules::save_rule(&c, "dev1", None, "/storage/emulated/0/DCIM/Insta", "C:/x/Insta", "Insta", false).unwrap();
        let p = pending(&c, "dev1", &dirs2).unwrap();
        assert!(p.iter().any(|u| u.rel == "DCIM/Insta" && u.ruled));
        assert_eq!(for_pc(&p).as_array().unwrap().len(), 1);
        // am Handy entschieden
        add_known(&c, "DCIM/Insta").unwrap();
        add_known(&c, "Android/media/com.whatsapp/WhatsApp/Media").unwrap();
        assert!(pending(&c, "dev1", &dirs2).unwrap().is_empty());
    }
}
