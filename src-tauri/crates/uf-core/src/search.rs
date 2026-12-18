// Suche und Filter ueber die ganze Bibliothek: freier Text (Dateiname, Ordner, Kamera, Personen, Albumname, Jahr)
// und Filter (Personen, Zeitraum, Kamera, Foto/Video, Album bzw. Art, mit/ohne Standort). Ergebnis im Format der
// Zeitleiste, neueste zuerst. Dazu die Ordneransicht (Ordner mit Anzahl, Fotos eines Ordners).
use crate::library::Timeline;
use anyhow::Result;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Query {
    pub text: String,
    /// alle muessen auf dem Foto sein
    pub persons: Vec<String>,
    /// Tag YYYYMMDD (einschliesslich)
    pub from: Option<i64>,
    pub to: Option<i64>,
    /// "Hersteller Modell"
    pub camera: Option<String>,
    /// photo | video
    pub media: Option<String>,
    /// Album-Id ("a:…", "m:…")
    pub album: Option<String>,
    /// Art der automatischen Alben (vac, trip, work, c:…)
    pub album_kind: Option<String>,
    pub gps: Option<bool>,
    /// Inhaltssuche: beste Treffer zuerst (sonst nach Datum)
    pub by_score: bool,
    /// nur Favoriten
    #[serde(default)]
    pub fav: bool,
}

impl Query {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
            && self.persons.is_empty()
            && self.from.is_none()
            && self.to.is_none()
            && self.camera.is_none()
            && self.media.is_none()
            && self.album.is_none()
            && self.album_kind.is_none()
            && self.gps.is_none()
            && !self.fav
    }
}

/// Was die Suche ueber Alben wissen muss: Foto -> (Album-Ids, Arten, Titel)
#[derive(Default)]
pub struct AlbumIndex {
    pub of: HashMap<i64, Vec<usize>>,
    /// (id, Art, Titel)
    pub albums: Vec<(String, String, String)>,
}

fn camera(make: &Option<String>, model: &Option<String>) -> String {
    let (a, b) = (make.clone().unwrap_or_default(), model.clone().unwrap_or_default());
    // viele Modelle enthalten den Hersteller schon („Google Pixel 7“)
    if b.to_lowercase().starts_with(&a.to_lowercase()) { b.trim().to_string() } else { format!("{} {}", a.trim(), b.trim()).trim().to_string() }
}

/// content: Treffer der Inhaltssuche (Asset -> Aehnlichkeit). Ein Foto passt zum Suchtext, wenn alle Woerter in
/// Name/Ordner/Kamera/Personen/Alben/Jahr vorkommen ODER der Bildinhalt passt. Die anderen Filter gelten immer.
pub fn search(c: &Connection, q: &Query, persons: &HashMap<i64, Vec<String>>, albums: &AlbumIndex, content: Option<&HashMap<i64, f32>>) -> Result<Timeline> {
    let mut s = c.prepare(
        "SELECT a.id, a.taken_at, a.day, a.kind, a.name, a.make, a.model, a.lat IS NOT NULL,
                (SELECT GROUP_CONCAT(r.path || '/' || f.rel_path, '|') FROM file f JOIN root r ON r.id=f.root_id WHERE f.asset_id=a.id)
         FROM asset a WHERE a.area='photos' AND a.hidden=0 AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id)
         ORDER BY a.taken_at DESC, a.id DESC",
    )?;
    // Favoriten wie in der Zeitleiste: Mitglied am Server = eigene (nas_fav), sonst die gemeinsame Tabelle (M11)
    let favs: HashSet<i64> = crate::db::fav_list(c)?.into_iter().collect();
    let words: Vec<String> = q.text.to_lowercase().split_whitespace().map(String::from).collect();
    let want_p: Vec<String> = q.persons.iter().map(|p| p.to_lowercase()).collect();
    let mut tl = Timeline::default();
    // (id, t, day, video, Aehnlichkeit wenn nur ueber den Bildinhalt gefunden)
    let mut hits: Vec<(i64, i64, i64, u8, Option<f32>)> = Vec::new();
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let (t, day): (i64, i64) = (r.get(1)?, r.get(2)?);
        let kind: String = r.get(3)?;
        if let Some(m) = &q.media {
            if *m != kind {
                continue;
            }
        }
        if q.from.map(|f| day < f).unwrap_or(false) || q.to.map(|x| day > x).unwrap_or(false) {
            continue;
        }
        let is_fav = favs.contains(&id);
        if q.fav && !is_fav {
            continue;
        }
        let has_gps: bool = r.get(7)?;
        if q.gps.map(|g| g != has_gps).unwrap_or(false) {
            continue;
        }
        let (make, model): (Option<String>, Option<String>) = (r.get(5)?, r.get(6)?);
        let cam = camera(&make, &model);
        if let Some(cq) = &q.camera {
            if *cq != cam {
                continue;
            }
        }
        let ps = persons.get(&id);
        if !want_p.is_empty() {
            let have: HashSet<String> = ps.map(|v| v.iter().map(|x| x.to_lowercase()).collect()).unwrap_or_default();
            if !want_p.iter().all(|p| have.contains(p)) {
                continue;
            }
        }
        let my_albums = albums.of.get(&id);
        if let Some(aid) = &q.album {
            if !my_albums.map(|v| v.iter().any(|&i| albums.albums[i].0 == *aid)).unwrap_or(false) {
                continue;
            }
        }
        if let Some(k) = &q.album_kind {
            if !my_albums.map(|v| v.iter().any(|&i| albums.albums[i].1 == *k)).unwrap_or(false) {
                continue;
            }
        }
        if !words.is_empty() {
            let name: Option<String> = r.get(4)?;
            let paths: Option<String> = r.get(8)?;
            let mut hay = format!("{} {} {} {}", name.unwrap_or_default(), paths.unwrap_or_default().replace('\\', "/"), cam, day / 10000).to_lowercase();
            if is_fav {
                hay.push_str(" favoriten favorites ♥");
            }
            if let Some(ps) = ps {
                hay.push(' ');
                hay.push_str(&ps.join(" ").to_lowercase());
            }
            if let Some(v) = my_albums {
                for &i in v {
                    hay.push(' ');
                    hay.push_str(&albums.albums[i].2.to_lowercase());
                }
            }
            if !words.iter().all(|w| hay.contains(w.as_str())) {
                match content.and_then(|m| m.get(&id)) {
                    Some(&s) => {
                        hits.push((id, t, day, (kind == "video") as u8, Some(s)));
                        continue;
                    }
                    None => continue,
                }
            }
        }
        hits.push((id, t, day, (kind == "video") as u8, None));
    }
    let by_content = hits.iter().filter(|h| h.4.is_some()).count();
    if q.by_score && by_content > 0 {
        // Abschnitte: erst Treffer ueber Name/Ordner/Person/Album (nach Datum), dann Bildinhalt (beste zuerst)
        let (mut text, mut pic): (Vec<_>, Vec<_>) = hits.into_iter().partition(|h| h.4.is_none());
        pic.sort_by(|a, b| b.4.unwrap_or(0.0).total_cmp(&a.4.unwrap_or(0.0)));
        if !text.is_empty() {
            tl.sec.push(("text".into(), text.len()));
        }
        tl.sec.push(("content".into(), pic.len()));
        text.append(&mut pic);
        hits = text;
    }
    for (id, t, day, v, _) in hits {
        tl.ids.push(id);
        tl.t.push(t);
        tl.day.push(day);
        tl.video.push(v);
    }
    Ok(tl)
}

#[derive(Serialize)]
pub struct Facets {
    /// (Kamera, Anzahl), haeufigste zuerst
    pub cameras: Vec<(String, i64)>,
    pub first_day: Option<i64>,
    pub last_day: Option<i64>,
}

/// Kameras und Zeitraum fuer die Suchfilter. Server mit Konten (A3): nur aus Fotos, die das Konto sieht – auch Verwalter
/// sehen so keine Kameras/Tage aus privaten Freigaben anderer.
pub fn facets(c: &Connection) -> Result<Facets> {
    let vis = match crate::nas::current() {
        Some(s) => Some(s.visible_ids(c)?),
        None => None,
    };
    facets_in(c, vis.as_deref())
}

fn facets_in(c: &Connection, vis: Option<&HashSet<i64>>) -> Result<Facets> {
    let mut m: HashMap<String, i64> = HashMap::new();
    let (mut first_day, mut last_day): (Option<i64>, Option<i64>) = (None, None);
    let mut s = c.prepare("SELECT id, make, model, day FROM asset WHERE area='photos' AND hidden=0")?;
    let rows = s.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<i64>>(3)?)))?;
    for r in rows {
        let (id, a, b, day) = r?;
        if vis.is_some_and(|v| !v.contains(&id)) {
            continue;
        }
        if let Some(d) = day {
            first_day = Some(first_day.map_or(d, |x| x.min(d)));
            last_day = Some(last_day.map_or(d, |x| x.max(d)));
        }
        if a.is_some() || b.is_some() {
            let k = camera(&a, &b);
            if !k.is_empty() {
                *m.entry(k).or_default() += 1;
            }
        }
    }
    let mut cameras: Vec<(String, i64)> = m.into_iter().collect();
    cameras.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Ok(Facets { cameras, first_day, last_day })
}

// ---------- Ordner ----------
#[derive(Serialize)]
pub struct Folder {
    pub root: i64,
    pub root_path: String,
    /// relativer Ordner ("" = oberste Ebene), mit "/" getrennt
    pub dir: String,
    /// Fotos direkt in diesem Ordner
    pub count: i64,
    /// neuestes Foto (Vorschau)
    pub cover: Option<i64>,
}

pub fn folders(c: &Connection) -> Result<Vec<Folder>> {
    // 1.2.10: ein Durchgang statt einer Unterabfrage je Ordner (Titelbild = neuestes Foto des Ordners)
    let mut s = c.prepare(
        "SELECT f.root_id, r.path, f.dir, f.asset_id, a.taken_at
         FROM file f JOIN root r ON r.id=f.root_id JOIN asset a ON a.id=f.asset_id
         WHERE a.hidden=0 AND a.area='photos' ORDER BY f.root_id, f.dir",
    )?;
    let mut v: Vec<Folder> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut best: Option<i64> = None;
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        let (root, dir, id, t): (i64, String, i64, Option<i64>) = (r.get(0)?, r.get(2)?, r.get(3)?, r.get(4)?);
        if v.last().is_none_or(|l| l.root != root || l.dir != dir) {
            seen.clear();
            best = None;
            v.push(Folder { root, root_path: r.get(1)?, dir, count: 0, cover: None });
        }
        let l = v.last_mut().unwrap();
        if seen.insert(id) {
            l.count += 1;
        }
        let t = t.unwrap_or(i64::MIN);
        if l.cover.is_none() || best.is_some_and(|b| t > b) {
            best = Some(t);
            l.cover = Some(id);
        }
    }
    v.sort_by(|a, b| a.root_path.cmp(&b.root_path).then_with(|| a.dir.cmp(&b.dir)));
    Ok(v)
}

/// Fotos eines Ordners (mit Unterordnern, wenn recursive), neueste zuerst
pub fn folder_photos(c: &Connection, root: i64, dir: &str, recursive: bool) -> Result<Timeline> {
    let like = if dir.is_empty() { "%".to_string() } else { format!("{}/%", dir.replace('%', "\\%").replace('_', "\\_")) };
    let mut s = c.prepare(
        "SELECT DISTINCT a.id, a.taken_at, a.day, a.kind='video' FROM file f JOIN asset a ON a.id=f.asset_id
         WHERE a.hidden=0 AND a.area='photos' AND f.root_id=?1 AND (f.dir=?2 OR (?3 AND f.dir LIKE ?4 ESCAPE '\\'))
         ORDER BY a.taken_at DESC, a.id DESC",
    )?;
    let mut tl = Timeline::default();
    let mut rows = s.query(rusqlite::params![root, dir, recursive, like])?;
    while let Some(r) = rows.next()? {
        tl.ids.push(r.get(0)?);
        tl.t.push(r.get(1)?);
        tl.day.push(r.get(2)?);
        tl.video.push(r.get::<_, bool>(3)? as u8);
    }
    Ok(tl)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A3: Suchfilter (Kameras, Zeitraum) nur aus sichtbaren Fotos
    #[test]
    fn facets_only_visible() {
        let dir = std::env::temp_dir().join(format!("uf-facets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db = crate::db::Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        for (id, make, model, day) in [(1, "Canon", "EOS 5", 20200101), (2, "Canon", "EOS 5", 20210601), (3, "Geheim", "X1", 20240101)] {
            c.execute("INSERT INTO asset(id, hash, size, kind, taken_at, day, make, model, created, updated) VALUES(?1, ?1, 1, 'photo', 0, ?4, ?2, ?3, 0, 0)",
                rusqlite::params![id, make, model, day]).unwrap();
        }
        let all = facets_in(&c, None).unwrap();
        assert_eq!(all.cameras.len(), 2);
        assert_eq!((all.first_day, all.last_day), (Some(20200101), Some(20240101)));
        let vis: HashSet<i64> = [1, 2].into_iter().collect();
        let f = facets_in(&c, Some(&vis)).unwrap();
        assert_eq!(f.cameras.len(), 1);
        assert_eq!(f.cameras[0].1, 2);
        assert!(!f.cameras.iter().any(|(k, _)| k.contains("Geheim")));
        assert_eq!((f.first_day, f.last_day), (Some(20200101), Some(20210601)));
        let none = facets_in(&c, Some(&HashSet::new())).unwrap();
        assert!(none.cameras.is_empty() && none.first_day.is_none());
        drop(c);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}