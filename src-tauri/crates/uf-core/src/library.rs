// Bibliotheken (Ordner) verwalten und abfragen: Zeitleiste, Details eines Fotos, Vorschaubild bei Bedarf.
use crate::db::{self, Db};
use crate::thumbs::{self, Cache, Engine};
use anyhow::{anyhow, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Serialize, Clone, Debug)]
pub struct Root {
    pub id: i64,
    pub path: String,
    pub label: Option<String>,
    /// photos | documents
    pub area: String,
    pub recursive: bool,
    pub count: i64,
    pub last_scan: Option<i64>,
    pub last_err: Option<String>,
    pub reachable: bool,
    /// Dokument-Ordner mit eigenen Ausgangsrechnungen (bis 0.2; Feld bleibt fuer aeltere Versionen, wird nicht mehr gesetzt)
    pub docs_out: bool,
}

/// Pfad im Dateisystem aus Bibliothek + relativem Pfad ("/" getrennt)
pub fn abs_path(root: &str, rel: &str) -> PathBuf {
    let mut p = PathBuf::from(root);
    for s in rel.split('/') {
        p.push(s);
    }
    p
}

pub fn roots(c: &Connection) -> Result<Vec<Root>> {
    let mut s = c.prepare(
        "SELECT r.id, r.path, r.label, r.recursive, r.last_scan, r.last_err, (SELECT COUNT(*) FROM file f WHERE f.root_id=r.id), r.area, r.docs_out
         FROM root r ORDER BY r.path",
    )?;
    let v = s
        .query_map([], |r| {
            let path: String = r.get(1)?;
            Ok(Root {
                id: r.get(0)?,
                reachable: Path::new(&path).is_dir(),
                path,
                label: r.get(2)?,
                area: r.get(7)?,
                recursive: r.get::<_, i64>(3)? != 0,
                last_scan: r.get(4)?,
                last_err: r.get(5)?,
                count: r.get(6)?,
                docs_out: r.get(8)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

fn norm(p: &str) -> String {
    let t = p.trim().trim_end_matches(['\\', '/']);
    // "Z:" -> "Z:\" (Laufwerk als Ganzes)
    if t.len() == 2 && t.ends_with(':') {
        format!("{t}\\")
    } else {
        t.to_string()
    }
}

/// Neuen Foto-Ordner aufnehmen
pub fn add_root(c: &Connection, path: &str) -> Result<i64> {
    add_root_area(c, path, "photos")
}

/// liegt Pfad a in b (oder ist gleich)? (klein geschrieben vergleichen)
pub fn path_inside(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    a == b || a.starts_with(&format!("{}\\", b.trim_end_matches('\\'))) || a.starts_with(&format!("{}/", b.trim_end_matches('/')))
}

/// Neuen Ordner aufnehmen (area: photos | documents). Ueberschneidungen im selben Bereich (Ordner liegt in einer anderen
/// Bibliothek oder umgekehrt) werden abgelehnt, sonst kaemen Dateien doppelt vor. Ein Dokument-Ordner darf in einem
/// Foto-Ordner liegen (und umgekehrt): der jeweils andere Bereich laesst ihn beim Einlesen aus.
pub fn add_root_area(c: &Connection, path: &str, area: &str) -> Result<i64> {
    // mixed (0.4): Freigabe „In Fotos und Dokumenten zeigen“ – Fotos/Videos in Fotos, PDF/Office in Dokumente
    if !matches!(area, "photos" | "documents" | "mixed") {
        return Err(anyhow!("unbekannter Bereich {area}"));
    }
    let p = norm(path);
    if !Path::new(&p).is_dir() {
        return Err(anyhow!("Ordner nicht gefunden: {p}"));
    }
    for r in roots(c)? {
        if r.path.eq_ignore_ascii_case(&p) {
            return Err(anyhow!(if r.area == area { "ist schon in der Bibliothek" } else if area == "documents" { "ist schon ein Foto-Ordner" } else { "ist schon ein Dokument-Ordner" }));
        }
        if r.area != area {
            continue;
        }
        if path_inside(&p, &r.path) {
            return Err(anyhow!("liegt schon in der Bibliothek „{}“", r.path));
        }
        if path_inside(&r.path, &p) {
            return Err(anyhow!("enthält die Bibliothek „{}“ – diese zuerst entfernen", r.path));
        }
    }
    c.execute("INSERT INTO root(path, area, added) VALUES(?, ?, ?)", (&p, area, db::now_ms()))?;
    Ok(c.last_insert_rowid())
}

/// 1.2.12 „Ordner umhängen“: Pfad mit neuem Anfang (alter Bibliotheksordner -> neuer), None wenn er nicht darin liegt
fn rebase(p: &str, old: &str, new: &str) -> Option<String> {
    let (a, b) = (norm_path(p), norm_path(old));
    if !(a == b || a.starts_with(&format!("{b}/"))) {
        return None;
    }
    let rest = p.get(old.trim_end_matches(['\\', '/']).len()..)?;
    let rest = rest.trim_start_matches(['\\', '/']);
    if rest.is_empty() {
        return Some(new.to_string());
    }
    let sep = if new.contains('\\') { '\\' } else { '/' };
    let rest = if sep == '\\' { rest.replace('/', "\\") } else { rest.replace('\\', "/") };
    Some(format!("{}{sep}{rest}", new.trim_end_matches(['\\', '/'])))
}

#[derive(Serialize, Debug)]
pub struct RemapCheck {
    /// Dateien des Bibliotheksordners in der Datenbank
    pub total: i64,
    /// davon geprueft (Stichprobe, hoechstens 2000)
    pub sample: i64,
    /// davon unter dem neuen Pfad gefunden
    pub found: i64,
}

/// Pfad fuer „Umhängen“ pruefen (wie beim Aufnehmen, ohne den Ordner selbst); gibt den normierten Pfad zurueck
fn remap_target(c: &Connection, id: i64, path: &str) -> Result<(String, String)> {
    let old: String = c.query_row("SELECT path FROM root WHERE id=?", [id], |r| r.get(0)).optional()?.ok_or_else(|| anyhow!("Ordner nicht gefunden."))?;
    let p = norm(path);
    if !Path::new(&p).is_dir() {
        return Err(anyhow!("Ordner nicht gefunden: {p}"));
    }
    let area: String = c.query_row("SELECT area FROM root WHERE id=?", [id], |r| r.get(0))?;
    for r in roots(c)? {
        if r.id == id {
            continue;
        }
        if r.path.eq_ignore_ascii_case(&p) {
            return Err(anyhow!("ist schon in der Bibliothek"));
        }
        if r.area != area {
            continue;
        }
        if path_inside(&p, &r.path) {
            return Err(anyhow!("liegt schon in der Bibliothek „{}“", r.path));
        }
        if path_inside(&r.path, &p) {
            return Err(anyhow!("enthält die Bibliothek „{}“ – diese zuerst entfernen", r.path));
        }
    }
    Ok((old, p))
}

/// nur pruefen (vor der Sicherung), ohne etwas zu aendern
pub fn remap_target_ok(c: &Connection, id: i64, path: &str) -> Result<()> {
    remap_target(c, id, path).map(|_| ())
}

/// Vorab: wie viele der bekannten Dateien liegen unter dem neuen Pfad (gleicher relativer Pfad)?
pub fn remap_check(c: &Connection, id: i64, path: &str) -> Result<RemapCheck> {
    let (_, p) = remap_target(c, id, path)?;
    let total: i64 = c.query_row("SELECT COUNT(*) FROM file WHERE root_id=?", [id], |r| r.get(0))?;
    let mut s = c.prepare("SELECT rel_path FROM file WHERE root_id=? ORDER BY rowid LIMIT 2000")?;
    let rels: Vec<String> = s.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let found = rels.iter().filter(|r| abs_path(&p, r).is_file()).count() as i64;
    Ok(RemapCheck { total, sample: rels.len() as i64, found })
}

/// Bibliotheksordner auf einen neuen Pfad umhängen: die Einträge (relativ gespeichert) samt Alben, Favoriten,
/// Personen, Stichwörtern und Löschprotokoll bleiben; Pfade in Bibliotheken und Geteilt wandern mit.
/// Danach liest das Einlesen nur die Unterschiede neu (gleiche Größe/Zeit = unverändert, sonst über die Prüfsumme).
/// Gibt (alter, neuer Pfad) zurück.
pub fn remap_root(c: &mut Connection, id: i64, path: &str) -> Result<(String, String)> {
    let (old, p) = remap_target(c, id, path)?;
    let tx = c.transaction()?;
    tx.execute("UPDATE root SET path=?, last_err=NULL WHERE id=?", params![p, id])?;
    let moves = |sql_sel: &str| -> Result<Vec<(String, String)>> {
        let mut s = tx.prepare(sql_sel)?;
        let v: Vec<String> = s.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(v.into_iter().filter_map(|x| rebase(&x, &old, &p).map(|n| (x, n))).collect())
    };
    for (a, b) in moves("SELECT DISTINCT path FROM library_dir")? {
        tx.execute("UPDATE OR IGNORE library_dir SET path=? WHERE path=?", params![b, a])?;
        tx.execute("DELETE FROM library_dir WHERE path=?", [&a])?;
    }
    // sync_file bleibt: das Abgleich-Ziel hat eine eigene Einstellung samt Umzug (synctarget)
    for (a, b) in moves("SELECT path FROM shared_in")? {
        tx.execute("UPDATE OR IGNORE shared_in SET path=? WHERE path=?", params![b, a])?;
    }
    // 1.2.12: NAS-Freigaben im umgehängten Ordner ziehen mit (sonst sehen Mitglieder nichts mehr); Samba wendet der Server danach neu an
    for (a, b) in moves("SELECT path FROM nas_share")? {
        tx.execute("UPDATE nas_share SET path=? WHERE path=?", params![b, a])?;
    }
    tx.commit()?;
    Ok((old, p))
}

/// Ordner aus der Bibliothek nehmen. Die Fotos selbst bleiben unberuehrt; die Assets (mit Namen, Gesichtern)
/// bleiben in der Datenbank, falls dieselben Fotos ueber einen anderen Ordner wieder auftauchen.
pub fn remove_root(c: &Connection, id: i64) -> Result<()> {
    c.execute("DELETE FROM root WHERE id=?", [id])?;
    Ok(())
}

#[derive(Serialize, Default)]
pub struct Timeline {
    pub ids: Vec<i64>,
    pub t: Vec<i64>,
    pub day: Vec<i64>,
    /// 1 = Video
    pub video: Vec<u8>,
    /// Abschnitte statt Tagen (Suche „beste Treffer zuerst“): (Art, Anzahl) der Reihe nach
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sec: Vec<(String, usize)>,
    /// Fotos in gerade nicht erreichbaren Ordnern (NAS aus): grau zeigen, Oeffnen mit Hinweis
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub off: Vec<i64>,
    /// Suche: Treffer nach Bildinhalt fehlen noch (Textmodell laedt), sie kommen mit der zweiten Anfrage
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
}

/// Alle sichtbaren Fotos und Videos, neueste zuerst (kompakt, fuer das virtuelle Raster)
pub fn timeline(c: &Connection) -> Result<Timeline> {
    let mut s = c.prepare(
        "SELECT a.id, a.taken_at, a.day, a.kind = 'video' FROM asset a
         WHERE a.area='photos' AND a.hidden=0 AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id)
           AND NOT EXISTS(SELECT 1 FROM motion m WHERE m.partner=a.id AND m.kind='live')
         ORDER BY a.taken_at DESC, a.id DESC",
    )?;
    let mut tl = Timeline::default();
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        tl.ids.push(r.get(0)?);
        tl.t.push(r.get(1)?);
        tl.day.push(r.get(2)?);
        tl.video.push(r.get::<_, bool>(3)? as u8);
    }
    Ok(tl)
}

// ---------- Bereich der Ansicht (Ordner bzw. Bibliotheken) ----------
/// Pfad zum Vergleichen: „/“ statt „\“, ohne „/“ am Ende, Windows ohne Gross/klein
pub fn norm_path(p: &str) -> String {
    let s = p.replace('\\', "/").trim_end_matches('/').to_string();
    if cfg!(windows) { s.to_lowercase() } else { s }
}

/// Fotos/Dokumente mit (mindestens) einer Datei in einem der Ordner (samt Unterordnern). dirs leer = alles (None).
pub fn ids_in_dirs(c: &Connection, dirs: &[String]) -> Result<Option<std::collections::HashSet<i64>>> {
    if dirs.is_empty() {
        return Ok(None);
    }
    let want: Vec<String> = dirs.iter().map(|d| norm_path(d)).filter(|d| !d.is_empty()).collect();
    let mut s = c.prepare_cached("SELECT f.asset_id, r.path, f.rel_path FROM file f JOIN root r ON r.id=f.root_id")?;
    let mut set = std::collections::HashSet::new();
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        if set.contains(&id) {
            continue;
        }
        let full = norm_path(&format!("{}/{}", r.get::<_, String>(1)?.trim_end_matches(['/', '\\']), r.get::<_, String>(2)?));
        if want.iter().any(|w| full.len() > w.len() && full.starts_with(w.as_str()) && full.as_bytes()[w.len()] == b'/') {
            set.insert(id);
        }
    }
    Ok(Some(set))
}

/// Ansicht am PC/Handy vorbereiten: auf Bereich (Ordner) und gewaehlte Bibliotheken beschraenken, nicht erreichbare
/// Fotos markieren (off)
pub fn for_view(c: &Connection, tl: Timeline, dirs: &[String]) -> Result<Timeline> {
    let mut tl = tl;
    // „@fav“ = nur Favoriten (Handy: Eintrag „Favoriten“ in der Ordnerleiste); die übrigen Einträge sind Ordner
    let fav = dirs.iter().any(|d| d == "@fav");
    // 0.4: „-Pfad“ = Ordner ausblenden („In ‚Alle‘ ausblenden“, je Gerät)
    let hide: Vec<String> = dirs.iter().filter_map(|d| d.strip_prefix('-').map(String::from)).collect();
    let dirs: Vec<String> = dirs.iter().filter(|d| *d != "@fav" && !d.starts_with('-')).cloned().collect();
    if fav {
        let keep: std::collections::HashSet<i64> = crate::db::fav_list(c)?.into_iter().collect();
        tl = keep_ids(tl, &keep);
    }
    if let Some(keep) = ids_in_dirs(c, &dirs)? {
        tl = keep_ids(tl, &keep);
    }
    if let Some(drop) = ids_in_dirs(c, &hide)? {
        let keep: std::collections::HashSet<i64> = tl.ids.iter().copied().filter(|i| !drop.contains(i)).collect();
        tl = keep_ids(tl, &keep);
    }
    if let Some(keep) = crate::libraries::view_ids(c)? {
        tl = keep_ids(tl, &keep);
    }
    let off = crate::libraries::offline_ids(c)?;
    if !off.is_empty() {
        tl.off = tl.ids.iter().copied().filter(|i| off.contains(i)).collect();
    }
    Ok(tl)
}

/// Am Server mit Konten: nur, was das Konto sieht (sonst unveraendert – PC/Handy wie bisher)
pub fn scoped(c: &Connection, tl: Timeline) -> Result<Timeline> {
    match crate::nas::current() {
        Some(s) => Ok(keep_ids(tl, &*s.visible_ids(c)?)),
        None => Ok(tl),
    }
}

/// Zeitleiste/Suchergebnis auf einen Bereich beschraenken (Reihenfolge und Abschnitte bleiben)
pub fn keep_ids(tl: Timeline, keep: &std::collections::HashSet<i64>) -> Timeline {
    let mut out = Timeline::default();
    // Abschnitte (Suche „beste zuerst“): Anzahl je Abschnitt neu zaehlen
    let mut sec_iter = tl.sec.iter();
    let mut cur = sec_iter.next().cloned();
    let mut left = cur.as_ref().map(|s| s.1).unwrap_or(0);
    let mut kept_in_sec = 0usize;
    for i in 0..tl.ids.len() {
        while cur.is_some() && left == 0 {
            if let Some((k, _)) = cur.take() {
                if kept_in_sec > 0 {
                    out.sec.push((k, kept_in_sec));
                }
            }
            kept_in_sec = 0;
            cur = sec_iter.next().cloned();
            left = cur.as_ref().map(|s| s.1).unwrap_or(0);
        }
        if cur.is_some() {
            left -= 1;
        }
        if keep.contains(&tl.ids[i]) {
            out.ids.push(tl.ids[i]);
            out.t.push(tl.t[i]);
            out.day.push(tl.day[i]);
            out.video.push(tl.video[i]);
            kept_in_sec += 1;
        }
    }
    if let Some((k, _)) = cur {
        if kept_in_sec > 0 {
            out.sec.push((k, kept_in_sec));
        }
    }
    out
}

#[derive(Serialize, Default)]
pub struct Geo {
    pub ids: Vec<i64>,
    pub lat: Vec<f64>,
    pub lon: Vec<f64>,
    pub t: Vec<i64>,
    pub day: Vec<i64>,
    pub video: Vec<u8>,
}

/// Alle sichtbaren Fotos und Videos mit Standort, neueste zuerst (fuer die Karte)
pub fn geo(c: &Connection) -> Result<Geo> {
    let mut s = c.prepare(
        "SELECT a.id, a.lat, a.lon, a.taken_at, a.day, a.kind = 'video' FROM asset a
         WHERE a.area='photos' AND a.hidden=0 AND a.lat IS NOT NULL AND a.lon IS NOT NULL
           AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id)
           AND NOT EXISTS(SELECT 1 FROM motion m WHERE m.partner=a.id AND m.kind='live')
         ORDER BY a.taken_at DESC, a.id DESC",
    )?;
    let mut g = Geo::default();
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        g.ids.push(r.get(0)?);
        g.lat.push(r.get(1)?);
        g.lon.push(r.get(2)?);
        g.t.push(r.get(3)?);
        g.day.push(r.get(4)?);
        g.video.push(r.get::<_, bool>(5)? as u8);
    }
    Ok(g)
}

/// Bestimmte Fotos (z. B. einer Person) im Format der Zeitleiste, neueste zuerst
pub fn timeline_of(c: &Connection, ids: &[i64]) -> Result<Timeline> {
    let mut s = c.prepare_cached("SELECT taken_at, day, kind = 'video' FROM asset WHERE id=? AND hidden=0")?;
    let mut v: Vec<(i64, i64, i64, bool)> = Vec::with_capacity(ids.len());
    for &id in ids {
        if let Some((t, d, vid)) = s.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()? {
            v.push((id, t, d, vid));
        }
    }
    v.sort_by(|a, b| b.1.cmp(&a.1).then(b.0.cmp(&a.0)));
    let mut tl = Timeline::default();
    for (id, t, d, vid) in v {
        tl.ids.push(id);
        tl.t.push(t);
        tl.day.push(d);
        tl.video.push(vid as u8);
    }
    Ok(tl)
}

#[derive(Serialize)]
pub struct FileRef {
    pub root: String,
    pub rel: String,
    pub path: String,
    pub exists: bool,
}

#[derive(Serialize)]
pub struct Detail {
    pub id: i64,
    pub hash: String,
    pub kind: String,
    pub ext: Option<String>,
    pub name: Option<String>,
    pub size: i64,
    pub mtime: Option<i64>,
    pub taken_at: i64,
    pub date_src: Option<String>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub make: Option<String>,
    pub model: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration_ms: Option<i64>,
    pub web: bool,
    pub files: Vec<FileRef>,
    pub exif: Vec<(String, String)>,
    /// bewegtes Foto (motion.rs): Art (google, mvimg, samsung, heic, live)
    pub motion: Option<String>,
}

pub fn files_of(c: &Connection, id: i64) -> Result<Vec<FileRef>> {
    let mut s = c.prepare("SELECT r.path, f.rel_path FROM file f JOIN root r ON r.id=f.root_id WHERE f.asset_id=? ORDER BY f.id")?;
    let v = s
        .query_map([id], |r| {
            let (root, rel): (String, String) = (r.get(0)?, r.get(1)?);
            let p = abs_path(&root, &rel);
            Ok(FileRef { exists: p.is_file(), path: p.to_string_lossy().to_string(), root, rel })
        })?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

/// Erste vorhandene Datei eines Assets
pub fn asset_path(c: &Connection, id: i64) -> Result<PathBuf> {
    files_of(c, id)?.into_iter().find(|f| f.exists).map(|f| PathBuf::from(f.path)).ok_or_else(|| anyhow!("Datei nicht gefunden"))
}

pub fn detail(c: &Connection, id: i64, with_exif: bool) -> Result<Detail> {
    let mut d = c.query_row(
        "SELECT id,hash,kind,ext,name,size,mtime,taken_at,date_src,lat,lon,make,model,width,height,duration_ms FROM asset WHERE id=?",
        [id],
        |r| {
            let ext: Option<String> = r.get(3)?;
            Ok(Detail {
                id: r.get(0)?,
                hash: r.get(1)?,
                kind: r.get(2)?,
                web: ext.as_deref().map(thumbs::web_displayable).unwrap_or(false),
                ext,
                name: r.get(4)?,
                size: r.get(5)?,
                mtime: r.get(6)?,
                taken_at: r.get(7)?,
                date_src: r.get(8)?,
                lat: r.get(9)?,
                lon: r.get(10)?,
                make: r.get(11)?,
                model: r.get(12)?,
                width: r.get(13)?,
                height: r.get(14)?,
                duration_ms: r.get(15)?,
                files: vec![],
                exif: vec![],
                motion: None,
            })
        },
    )?;
    d.files = files_of(c, id)?;
    d.motion = crate::motion::info(c, id)?.map(|m| m.kind);
    // Abmessungen wie angezeigt (Ausrichtung 5–8 = um 90° gedreht)
    let orient: Option<i64> = c.query_row("SELECT orient FROM asset WHERE id=?", [id], |r| r.get(0))?;
    if matches!(orient, Some(5..=8)) {
        std::mem::swap(&mut d.width, &mut d.height);
    }
    if with_exif && d.kind == "photo" {
        if let Some(f) = d.files.iter().find(|f| f.exists) {
            d.exif = crate::meta::all_exif(Path::new(&f.path));
        }
    }
    Ok(d)
}

fn hash_kind(c: &Connection, id: i64) -> Result<(String, bool, Option<String>)> {
    c.query_row("SELECT hash, kind, ext FROM asset WHERE id=?", [id], |r| Ok((r.get(0)?, r.get::<_, String>(1)? == "video", r.get(2)?)))
        .optional()?
        .ok_or_else(|| anyhow!("unbekanntes Foto {id}"))
}

/// Vorschaubild holen, bei Bedarf sofort erzeugen (sichtbare Kacheln warten nicht auf den Hintergrund-Lauf)
pub fn ensure_thumb(db: &Db, cache: &Cache, id: i64) -> Result<PathBuf> {
    let c = db.conn()?;
    let kind: String = c.query_row("SELECT kind FROM asset WHERE id=?", [id], |r| r.get(0)).optional()?.unwrap_or_default();
    if kind == "doc" {
        return crate::docs::ensure_thumb(&c, cache, id);
    }
    let (hash, video, _) = hash_kind(&c, id)?;
    let dst = cache.thumb_path(&hash);
    if dst.exists() {
        return Ok(dst);
    }
    let src = asset_path(&c, id)?;
    let r = thumbs::make_thumb(&src, video, &dst, Engine::Auto);
    c.execute("UPDATE asset SET thumb=? WHERE id=?", params![if r.is_ok() { 1 } else { -1 }, id])?;
    r.map(|_| dst)
}

/// Ausschnitt eines Gesichts (Datei im Cache)
pub fn face_crop(db: &Db, cache: &Cache, face_id: i64) -> Result<PathBuf> {
    let c = db.conn()?;
    let (hash, idx): (String, i64) = c
        .query_row("SELECT a.hash, f.idx FROM face f JOIN asset a ON a.id=f.asset_id WHERE f.id=?", [face_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .ok_or_else(|| anyhow!("unbekanntes Gesicht {face_id}"))?;
    let p = cache.face_path(&hash, idx as usize);
    if p.exists() {
        return Ok(p);
    }
    // Gesicht vom PC (Handy ohne eigene Erkennung): Ausschnitt mit Umgebung aus dem Foto
    drop(c);
    face_context(db, cache, face_id)
}

/// Gesicht mit Umgebung (wird beim ersten Mal erzeugt)
pub fn face_context(db: &Db, cache: &Cache, face_id: i64) -> Result<PathBuf> {
    let c = db.conn()?;
    let (aid, hash, ext, idx, b): (i64, String, Option<String>, i64, [f64; 4]) = c
        .query_row("SELECT a.id, a.hash, a.ext, f.idx, f.x, f.y, f.w, f.h FROM face f JOIN asset a ON a.id=f.asset_id WHERE f.id=?", [face_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, [r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?]))
        })
        .optional()?
        .ok_or_else(|| anyhow!("unbekanntes Gesicht {face_id}"))?;
    let p = cache.face_ctx_path(&hash, idx as usize);
    if !p.exists() {
        let src = asset_path(&c, aid)?;
        thumbs::make_face_context(&src, ext.as_deref().unwrap_or(""), b, &p)?;
    }
    Ok(p)
}

/// Bild fuer die Bildansicht: Original, wenn die WebView es kann, sonst grosse Vorschau (HEIC, TIFF, DNG …)
pub fn ensure_view(db: &Db, cache: &Cache, id: i64) -> Result<PathBuf> {
    let c = db.conn()?;
    let (hash, video, ext) = hash_kind(&c, id)?;
    let src = asset_path(&c, id)?;
    // gedrehte PNG/WebP/TIFF: die WebView beachtet deren EXIF-Ausrichtung nicht – dann eigene Vorschau
    let jpeg = matches!(ext.as_deref(), Some("jpg" | "jpeg"));
    // JPEG mit Gain-Map (Ultra HDR): nur das SDR-Primaerbild, sonst zeichnet die WebView beim Zoomen feine Linien
    // an den Kachelgrenzen (gainmap.rs). Abgelegt wie andere Ansichtsbilder; das Original bleibt unberuehrt.
    if !video && jpeg && crate::gainmap::file_has_gain_map(&src) {
        let dst = cache.preview_path(&hash);
        if dst.exists() {
            return Ok(dst);
        }
        if let Some(sdr) = crate::gainmap::strip(&std::fs::read(&src)?) {
            if let Some(dir) = dst.parent() {
                std::fs::create_dir_all(dir)?;
            }
            // eigener Zwischenname je Anfrage (parallele Anfragen fuer dasselbe Foto)
            static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let tmp = dst.with_extension(format!("{}-{}.tmp", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
            std::fs::write(&tmp, &sdr)?;
            std::fs::rename(&tmp, &dst)?;
            return Ok(dst);
        }
        return Ok(src);
    }
    if !video && ext.as_deref().map(thumbs::web_displayable).unwrap_or(false) && !thumbs::own_orientation(&src) {
        return Ok(src);
    }
    let dst = cache.preview_path(&hash);
    if !dst.exists() {
        thumbs::make_preview(&src, video, &dst)?;
    }
    Ok(dst)
}

/// 1.3 Cast: Bild für den Fernseher – wie die Bildansicht, aber höchstens 3840 px und 20 MB; größere bekommen eine
/// eigene Vorschau (JPEG, lange Seite 2560, richtig gedreht). Videos: None (die gehen als Datei).
pub fn ensure_cast_view(db: &Db, cache: &Cache, id: i64) -> Result<Option<PathBuf>> {
    let c = db.conn()?;
    let (hash, video, _) = hash_kind(&c, id)?;
    if video {
        return Ok(None);
    }
    drop(c);
    let p = ensure_view(db, cache, id)?;
    let big = std::fs::metadata(&p).map(|m| m.len() > 20_000_000).unwrap_or(false) || image::image_dimensions(&p).map(|(w, h)| w.max(h) > 3840).unwrap_or(false);
    if !big {
        return Ok(Some(p));
    }
    let dst = cache.preview_path(&hash).with_extension("tv.jpg");
    if !dst.exists() {
        let src = asset_path(&db.conn()?, id)?;
        thumbs::make_preview(&src, false, &dst)?;
    }
    Ok(Some(dst))
}

/// Wie weit das Einlesen ist (fuer die Karte „Erstes Einlesen“ und die Taskleiste)
#[derive(Serialize, Default, Clone, Debug)]
pub struct Overview {
    /// sichtbare Fotos und Videos
    pub items: i64,
    /// davon mit Vorschaubild (oder nicht lesbar)
    pub thumbs: i64,
    /// Fotos, die auf Gesichter untersucht werden (bzw. schon wurden)
    pub photos: i64,
    pub faces_done: i64,
    /// davon mit Bildmerkmalen fuer die Inhaltssuche (nur, wenn ein Modell da ist) – oder nicht lesbar
    /// (thumb=-1: make_clip nimmt sie nie, sonst bliebe „Bildinhalte 96 von 97“ ewig stehen, 1.0 M19)
    pub clip_done: i64,
}

pub fn overview(c: &Connection, clip_model: Option<&str>) -> Result<Overview> {
    // 1.2.10: ein Durchgang über die Fotos statt fünf (am großen Server dauerte das 2–4 s, während des Einlesens)
    let (items, thumbs, photos, faces_done, clip_done) = c.query_row(
        "SELECT COUNT(*), COALESCE(SUM(a.thumb<>0),0), COALESCE(SUM(a.kind='photo'),0),
           COALESCE(SUM(a.kind='photo' AND EXISTS(SELECT 1 FROM job j WHERE j.asset_id=a.id AND j.step='faces' AND j.state<>0)),0),
           COALESCE(SUM(?1 IS NOT NULL AND a.kind='photo' AND (a.thumb<0 OR EXISTS(SELECT 1 FROM clip k WHERE k.asset_id=a.id AND k.model=?1))),0)
         FROM asset a WHERE a.hidden=0 AND a.area='photos' AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id)",
        [clip_model],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;
    Ok(Overview { items, thumbs, photos, faces_done, clip_done })
}

#[derive(Serialize)]
pub struct Stats {
    pub photos: i64,
    pub videos: i64,
    pub with_gps: i64,
    pub thumbs_missing: i64,
    pub db_path: String,
    pub cache_path: String,
}

pub fn stats(db: &Db, cache: &Cache) -> Result<Stats> {
    let c = db.conn()?;
    let q = |sql: &str| -> Result<i64> { Ok(c.query_row(sql, [], |r| r.get(0))?) };
    let vis = "a.area='photos' AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id)";
    Ok(Stats {
        photos: q(&format!("SELECT COUNT(*) FROM asset a WHERE kind='photo' AND {vis}"))?,
        videos: q(&format!("SELECT COUNT(*) FROM asset a WHERE kind='video' AND {vis}"))?,
        with_gps: q(&format!("SELECT COUNT(*) FROM asset a WHERE lat IS NOT NULL AND {vis}"))?,
        thumbs_missing: q(&format!("SELECT COUNT(*) FROM asset a WHERE thumb=0 AND {vis}"))?,
        db_path: db.path().to_string_lossy().to_string(),
        cache_path: cache.root.to_string_lossy().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bereich: Ordner samt Unterordnern, aehnliche Namen nicht; Abschnitte der Suche neu gezaehlt
    #[test]
    fn scope_dirs() {
        let dir = std::env::temp_dir().join(format!("uf-scope-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db = crate::db::Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        c.execute_batch(
            "INSERT INTO root(id, path, added) VALUES(1, '/storage/emulated/0/DCIM', 1), (2, '/storage/emulated/0/Pictures', 1);
             INSERT INTO asset(id, hash, size, kind, taken_at, day, created, updated) VALUES
               (1,'a',1,'photo',4,1,0,0),(2,'b',1,'photo',3,1,0,0),(3,'c',1,'photo',2,1,0,0),(4,'d',1,'photo',1,1,0,0);
             INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES
               (1,1,'Camera/1.jpg','Camera',1,0),(2,1,'Camera/Sub/2.jpg','Camera/Sub',1,0),(3,1,'Camera2/3.jpg','Camera2',1,0),(4,2,'Screenshots/4.png','Screenshots',1,0);",
        )
        .unwrap();
        let ids = |d: &[&str]| { let mut v: Vec<i64> = ids_in_dirs(&c, &d.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap().unwrap().into_iter().collect(); v.sort(); v };
        assert_eq!(ids(&["/storage/emulated/0/DCIM/Camera"]), vec![1, 2], "Unterordner ja, Camera2 nein");
        assert_eq!(ids(&["/storage/emulated/0/DCIM/Camera/", "/storage/emulated/0/Pictures/Screenshots"]), vec![1, 2, 4]);
        assert!(ids_in_dirs(&c, &[]).unwrap().is_none(), "leer = alles");
        let tl = Timeline { ids: vec![1, 2, 3, 4], t: vec![4, 3, 2, 1], day: vec![1; 4], video: vec![0; 4], sec: vec![("x".into(), 2), ("y".into(), 2)], ..Default::default() };
        let keep: std::collections::HashSet<i64> = [2, 3].into_iter().collect();
        let out = keep_ids(tl, &keep);
        assert_eq!(out.ids, vec![2, 3]);
        assert_eq!(out.sec, vec![("x".to_string(), 1), ("y".to_string(), 1)]);
        // „@fav“: nur Favoriten, auch zusammen mit einem Ordner
        c.execute("INSERT INTO fav(asset_id, added) VALUES(2, 1), (4, 1)", []).unwrap();
        let tl = || Timeline { ids: vec![1, 2, 3, 4], t: vec![4, 3, 2, 1], day: vec![1; 4], video: vec![0; 4], ..Default::default() };
        assert_eq!(for_view(&c, tl(), &["@fav".into()]).unwrap().ids, vec![2, 4]);
        assert_eq!(for_view(&c, tl(), &["@fav".into(), "/storage/emulated/0/DCIM".into()]).unwrap().ids, vec![2]);
        // 0.4 „In ‚Alle‘ ausblenden“: -Ordner fällt weg (mit Unterordnern), der Rest bleibt
        assert_eq!(for_view(&c, tl(), &["-/storage/emulated/0/Pictures/Screenshots".into()]).unwrap().ids, vec![1, 2, 3]);
        assert_eq!(for_view(&c, tl(), &["-/storage/emulated/0/DCIM/Camera".into(), "-/storage/emulated/0/Pictures".into()]).unwrap().ids, vec![3]);
    }

    /// 1.0 M19: ein nicht lesbares Foto (thumb=-1) bekommt nie Bildmerkmale – es zählt trotzdem als fertig,
    /// sonst zeigt das Banner ewig „Bildinhalte 2 von 3“, während die Seitenleiste „Alles eingelesen“ meldet
    #[test]
    fn overview_counts_unreadable_as_done() {
        let dir = std::env::temp_dir().join(format!("uf-ov-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db = crate::db::Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        c.execute_batch(
            "INSERT INTO root(id, path, added) VALUES(1, '/p', 1);
             INSERT INTO asset(id, hash, size, kind, taken_at, day, created, updated, thumb) VALUES
               (1,'a',1,'photo',3,1,0,0,1),(2,'b',1,'photo',2,1,0,0,1),(3,'c',1,'photo',1,1,0,0,-1);
             INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES (1,1,'1.jpg','',1,0),(2,1,'2.jpg','',1,0),(3,1,'3.jpg','',1,0);
             INSERT INTO clip(asset_id, model, emb) VALUES (1,'m',NULL);",
        )
        .unwrap();
        let ov = overview(&c, Some("m")).unwrap();
        assert_eq!((ov.items, ov.thumbs, ov.photos, ov.clip_done), (3, 3, 3, 2), "Foto 2 fehlt noch");
        c.execute("INSERT INTO clip(asset_id, model, emb) VALUES (2,'m',NULL)", []).unwrap();
        assert_eq!(overview(&c, Some("m")).unwrap().clip_done, 3, "alles fertig, obwohl Foto 3 nicht lesbar ist");
        drop(c);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 1.2.12 Umhängen: Pfade wandern mit, Prüfung wie beim Aufnehmen, Einträge bleiben
    #[test]
    fn remap() {
        assert_eq!(rebase("D:\\Fotos\\Urlaub", "D:\\Fotos", "E:\\Bilder").as_deref(), Some("E:\\Bilder\\Urlaub"));
        #[cfg(windows)]
        assert_eq!(rebase("d:/fotos", "D:\\Fotos", "E:\\Bilder").as_deref(), Some("E:\\Bilder"));
        assert_eq!(rebase("/srv/a/b/c.jpg", "/srv/a", "/mnt/x/").as_deref(), Some("/mnt/x/b/c.jpg"));
        assert_eq!(rebase("D:\\Fotos2\\x", "D:\\Fotos", "E:\\Bilder"), None, "ähnlicher Name nicht");
        let dir = std::env::temp_dir().join(format!("uf-remap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (old, new, other) = (dir.join("alt"), dir.join("neu"), dir.join("andere"));
        std::fs::create_dir_all(new.join("Sub")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(new.join("Sub").join("1.jpg"), b"x").unwrap();
        let db = crate::db::Db::open(&dir.join("t.db")).unwrap();
        let mut c = db.conn().unwrap();
        let (o, n, a) = (old.to_string_lossy().to_string(), new.to_string_lossy().to_string(), other.to_string_lossy().to_string());
        c.execute("INSERT INTO root(id, path, added, last_err) VALUES(1, ?, 1, 'weg'), (2, ?, 1, NULL)", params![o, a]).unwrap();
        c.execute_batch(
            "INSERT INTO asset(id, hash, size, kind, taken_at, day, created, updated) VALUES (1,'a',1,'photo',1,1,0,0),(2,'b',1,'photo',1,1,0,0);
             INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES (1,1,'Sub/1.jpg','Sub',1,0),(2,1,'2.jpg','',1,0);
             INSERT INTO fav(asset_id, added) VALUES(1, 1);
             INSERT INTO library(id, name, created) VALUES(7, 'L', 1);",
        )
        .unwrap();
        c.execute("INSERT INTO library_dir(library_id, path) VALUES(7, ?)", [format!("{o}{}Sub", std::path::MAIN_SEPARATOR)]).unwrap();
        c.execute(
            "INSERT INTO nas_share(id, name, path, created) VALUES(1, 'kunst', ?, 1), (2, 'fremd', ?, 1)",
            params![format!("{o}{}Sub", std::path::MAIN_SEPARATOR), a],
        )
        .unwrap();
        let chk = remap_check(&c, 1, &n).unwrap();
        assert_eq!((chk.total, chk.sample, chk.found), (2, 2, 1));
        assert!(remap_check(&c, 1, &a).is_err(), "anderer Bibliotheksordner");
        assert!(remap_check(&c, 1, &dir.join("fehlt").to_string_lossy()).is_err());
        remap_root(&mut c, 1, &n).unwrap();
        let (p, err): (String, Option<String>) = c.query_row("SELECT path, last_err FROM root WHERE id=1", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((p.as_str(), err), (n.as_str(), None));
        let ld: String = c.query_row("SELECT path FROM library_dir", [], |r| r.get(0)).unwrap();
        assert_eq!(ld, format!("{n}{}Sub", std::path::MAIN_SEPARATOR));
        let sh: Vec<String> = c.prepare("SELECT path FROM nas_share ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(sh, vec![format!("{n}{}Sub", std::path::MAIN_SEPARATOR), a.clone()], "Freigabe zieht mit, fremde bleibt");
        let (files, favs): (i64, i64) = c.query_row("SELECT (SELECT COUNT(*) FROM file WHERE root_id=1), (SELECT COUNT(*) FROM fav)", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((files, favs), (2, 1), "Einträge bleiben bis zum Einlesen");
        drop(c);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
