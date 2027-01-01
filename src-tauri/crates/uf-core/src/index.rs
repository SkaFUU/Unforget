// Indexieren: Bibliotheksordner durchsuchen, neue oder geaenderte Dateien hashen und auslesen, Vorschaubilder erzeugen.
// Inkrementell: unveraenderte Dateien (gleicher Pfad, Groesse, Aenderungszeit) werden nicht angefasst.
// Verschobene Dateien werden am Inhalts-Hash wiedererkannt und behalten ihr Asset (Namen, Gesichter, Alben).
use crate::dates::{self, DateCfg};
use crate::db::{self, Db};
use crate::library::{abs_path, Root};
use crate::faces::{self, Detector, Device, Face};
use crate::meta::{self, Meta, META_VER, PHOTO, VIDEO};
use crate::thumbs::{self, Cache, Engine};
use anyhow::{anyhow, Result};
use rayon::prelude::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Instant, UNIX_EPOCH};

/// Eigene Ordner (Uebersicht, Duplikate) und Systemordner nicht einlesen
const SKIP_DIRS: &[&str] = &["_fotos", "_photos", "_karte", "_map", "_Duplikate", "_Duplicates", "$RECYCLE.BIN", "System Volume Information"];

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Progress {
    pub running: bool,
    pub phase: String, // walk | meta | thumbs | done
    pub root: String,
    pub done: u64,
    pub total: u64,
    pub added: u64,
    /// Dateien mit neuer Groesse/Aenderungszeit (nicht: nur neu ausgewertet, siehe refreshed)
    pub changed: u64,
    pub removed: u64,
    /// Phase meta: so viele der zu lesenden Dateien sind unveraendert und werden nur neu ausgewertet (META_VER)
    pub refresh: u64,
    /// unveraenderte Dateien, deren Metadaten einmalig neu ausgewertet wurden
    pub refreshed: u64,
    pub errors: u64,
    /// 1.2.10: Dateiname (ohne Ordner) des letzten Fehlers – „1 Fehler (IMG_0001.jpg)“
    pub err_file: Option<String>,
    pub secs: f64,
    pub error: Option<String>,
    /// Gesichter/Inhaltssuche warten: "charger", "time:22:00", "paused" (neue Fotos kommen trotzdem)
    pub waiting: Option<String>,
}

impl Progress {
    /// M10 (Server mit Konten): Ordner und Fehlertext nur, wenn das Konto den Ordner sieht – sonst bleibt
    /// „wird eingelesen“ mit Zahlen, ohne Namen. Gilt für index_status und das Ereignis „index-progress“.
    pub fn for_scope(mut self, s: &crate::nas::Scope) -> Self {
        if !self.root.is_empty() && !s.sees(&self.root, true) {
            self.root.clear();
            self.error = None;
        } else if self.root.is_empty() && !s.admin {
            // Fehler ohne Ordner (z. B. Datenbank) nennt evtl. Pfade des Servers
            self.error = None;
        }
        // die Datei kann aus einem anderen Ordner sein als root, auch aus einer privaten Freigabe, die nicht einmal
        // der Verwalter sieht – am Server daher nie (der Name gilt nur am PC)
        self.err_file = None;
        self
    }
}

/// Dateiname (ohne Ordner) zu einem Foto/Dokument, für „n Fehler (Name)“
fn err_name(c: &Connection, asset: i64) -> Option<String> {
    let rel: String = c.query_row("SELECT rel_path FROM file WHERE asset_id=? LIMIT 1", [asset], |r| r.get(0)).ok()?;
    Some(base_name(&rel))
}

fn base_name(rel: &str) -> String {
    rel.rsplit(['/', '\\']).next().unwrap_or(rel).to_string()
}

#[derive(Default)]
pub struct Ctrl {
    pub cancel: AtomicBool,
    /// nur diese Bibliotheksordner durchsehen (Pfade; z. B. der Zielordner, in den gerade Dateien vom Handy kommen) –
    /// die anderen Ordner nicht jedes Mal ganz durchgehen. None = alle.
    pub only: Option<Vec<String>>,
}

impl Ctrl {
    fn stop(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    /// Schneller Weg fuer neue Fotos laeuft (quick): schwere Arbeit kurz anhalten, damit er den Prozessor hat
    fn yield_quick(&self) {
        while !self.stop() && HOLD_UNTIL.load(Ordering::Relaxed) > db::now_ms() {
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    }
}

/// bis wann (ms) die schwere Arbeit wartet (quick setzt das)
static HOLD_UNTIL: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// schwere Arbeit fuer ms anhalten (0 = sofort weiter)
pub fn hold(ms: i64) {
    HOLD_UNTIL.store(if ms > 0 { db::now_ms() + ms } else { 0 }, Ordering::Relaxed);
}

pub struct FaceOpts {
    pub models: PathBuf,
    pub device: Device,
    /// Mindestgroesse eines Gesichts in Pixeln (bezogen auf 1280 px Bildbreite)
    pub min_size: f32,
}

pub struct ClipOpts {
    /// Modellordner (clip.json, vision.onnx, …)
    pub model: PathBuf,
    pub device: Device,
}

pub struct OcrOpts {
    /// Modellordner (det.onnx, rec.onnx, rec.yml)
    pub model: PathBuf,
    pub device: Device,
}

pub struct Opts {
    pub threads: usize,
    pub engine: Engine,
    /// None = keine Gesichtserkennung
    pub faces: Option<FaceOpts>,
    /// None = keine Inhaltssuche (Modell fehlt oder ausgeschaltet)
    pub clip: Option<ClipOpts>,
    /// None = keine Texterkennung (Modell fehlt, ausgeschaltet oder wartet)
    pub ocr: Option<OcrOpts>,
}

/// report(Fortschritt, Bibliothek hat sich geaendert)
pub type Report<'a> = &'a (dyn Fn(&Progress, bool) + Sync);

struct Entry {
    rel: String,
    abs: PathBuf,
    name: String,
    ext: String,
    size: u64,
    mtime: i64,
}

struct Existing {
    id: i64,
    asset_id: i64,
    size: u64,
    mtime: i64,
}

pub fn skip_dir(name: &str) -> bool {
    name.starts_with('.') || SKIP_DIRS.iter().any(|d| d.eq_ignore_ascii_case(name))
}

/// Was in einem Ordner dieses Bereichs eingelesen wird
fn wanted(area: &str, ext: &str) -> bool {
    match area {
        "documents" => crate::docs::wanted(ext),
        // 0.4 Freigabe „In Fotos und Dokumenten zeigen“: Fotos/Videos in Fotos, PDF/Office in Dokumente
        "mixed" => PHOTO.contains(&ext) || VIDEO.contains(&ext) || crate::docs::is_doc_ext(ext),
        _ => PHOTO.contains(&ext) || VIDEO.contains(&ext),
    }
}

/// Bereich eines neuen Assets: im gemischten Ordner nach der Art der Datei
fn asset_area<'a>(area: &'a str, ext: &str) -> &'a str {
    match area {
        // PDF/Office im Foto-Ordner kommt nur ueber docs_in herein (Freigabe mit „zeigen“): Dokument
        "mixed" | "photos" if crate::docs::is_doc_ext(ext) => "documents",
        "mixed" => "photos",
        a => a,
    }
}

/// Art eines Assets nach der Endung: doc (PDF/Office), video, photo
fn kind_of(ext: &str) -> &'static str {
    if crate::docs::is_doc_ext(ext) {
        "doc"
    } else if meta::is_video_ext(ext) {
        "video"
    } else {
        "photo"
    }
}

/// Ordner ist erreichbar und wirklich ohne Fotos: er existiert und enthaelt noch einen Unterordner
fn really_empty(root: &Path) -> bool {
    std::fs::read_dir(root).map(|mut it| it.any(|e| e.map(|e| e.path().is_dir()).unwrap_or(false))).unwrap_or(false)
}

/// skip: Ordner des anderen Bereichs, die in diesem liegen (z. B. Dokumente in der Foto-Bibliothek)
/// docs_in: Unterordner eines Foto-Ordners, in denen zusaetzlich Dokumente (PDF/Office) aufgenommen werden (0.4: Freigabe
/// mit „In Fotos und Dokumenten zeigen“ in einem bestehenden Bibliotheksordner) – additiv, Fotos bleiben unberuehrt
fn walk(root: &Path, recursive: bool, area: &str, skip: &[PathBuf], docs_in: &[PathBuf], ctrl: &Ctrl, on_count: &dyn Fn(u64)) -> Result<Vec<Entry>> {
    if !root.is_dir() {
        return Err(anyhow!("Ordner nicht erreichbar"));
    }
    let mut out = Vec::new();
    // nach Namen sortiert: gleiche Reihenfolge auf jedem System (unter Linux liefert das Dateisystem sie ungeordnet)
    let it = walkdir::WalkDir::new(root).max_depth(if recursive { usize::MAX } else { 1 }).sort_by_file_name().into_iter().filter_entry(|e| {
        !(e.depth() > 0
            && e.file_type().is_dir()
            && (skip_dir(&e.file_name().to_string_lossy()) || skip.iter().any(|s| crate::library::path_inside(&e.path().to_string_lossy(), &s.to_string_lossy()))))
    });
    for e in it {
        if ctrl.stop() {
            break;
        }
        let Ok(e) = e else { continue };
        if !e.file_type().is_file() {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        let ext = name.rsplit_once('.').map(|(_, x)| x.to_lowercase()).unwrap_or_default();
        let extra_doc = area == "photos"
            && !docs_in.is_empty()
            && crate::docs::is_doc_ext(&ext)
            && docs_in.iter().any(|d| crate::library::path_inside(&e.path().to_string_lossy(), &d.to_string_lossy()));
        if !wanted(area, &ext) && !extra_doc {
            continue;
        }
        // Office-Sperrdateien (~$Rechnung.docx)
        if name.starts_with("~$") {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        let mtime = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let Ok(relp) = e.path().strip_prefix(root) else { continue };
        let rel = relp.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        out.push(Entry { rel, abs: e.path().to_path_buf(), name, ext, size: md.len(), mtime });
        if out.len() % 500 == 0 {
            on_count(out.len() as u64);
        }
    }
    Ok(out)
}

fn dir_of(rel: &str) -> &str {
    rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

#[allow(clippy::too_many_arguments)]
fn insert_asset(tx: &Connection, hash: &str, e: &Entry, m: &Meta, cfg: &DateCfg, area: &str) -> Result<i64> {
    let video = meta::is_video_ext(&e.ext);
    let r = dates::resolve(video, &e.name, m.meta_date, e.mtime, cfg);
    let now = db::now_ms();
    tx.execute(
        "INSERT INTO asset(hash,size,kind,ext,name,mtime,meta_date,taken_at,day,date_src,lat,lon,make,model,width,height,orient,duration_ms,meta_ver,created,updated,area)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?20,?21)",
        params![
            hash, e.size as i64, kind_of(&e.ext), e.ext, e.name, e.mtime, m.meta_date, r.ms, dates::day_of(r.ms), r.src,
            m.lat, m.lon, m.make, m.model, m.width, m.height, m.orient, m.duration_ms, META_VER, now, area
        ],
    )?;
    Ok(tx.last_insert_rowid())
}

fn update_asset(tx: &Connection, id: i64, hash: &str, e: &Entry, m: &Meta, cfg: &DateCfg) -> Result<()> {
    let video = meta::is_video_ext(&e.ext);
    let r = dates::resolve(video, &e.name, m.meta_date, e.mtime, cfg);
    tx.execute(
        "UPDATE asset SET hash=?2,size=?3,kind=?4,ext=?5,name=?6,mtime=?7,meta_date=?8,taken_at=?9,day=?10,date_src=?11,lat=?12,lon=?13,
         make=?14,model=?15,width=?16,height=?17,orient=?18,duration_ms=?19,meta_ver=?20,thumb=0,updated=?21 WHERE id=?1",
        params![
            id, hash, e.size as i64, kind_of(&e.ext), e.ext, e.name, e.mtime, m.meta_date, r.ms, dates::day_of(r.ms), r.src,
            m.lat, m.lon, m.make, m.model, m.width, m.height, m.orient, m.duration_ms, META_VER, db::now_ms()
        ],
    )?;
    // Datum von Hand bleibt (edit.rs)
    let fix: Option<i64> = tx.query_row("SELECT date_fix FROM asset WHERE id=?", [id], |r| r.get(0))?;
    if fix.is_some() {
        crate::edit::apply_date(tx, id)?;
    }
    // Inhalt geaendert: Gesichter usw. neu berechnen (Namen haengen am Asset und werden spaeter uebertragen)
    tx.execute("UPDATE job SET state=0 WHERE asset_id=?", [id])?;
    tx.execute("DELETE FROM clip WHERE asset_id=?", [id])?;
    Ok(())
}

/// Gleicher Inhalt, aeltere Auswertung (meta_ver < META_VER): nur die Metadaten neu, sonst nichts.
/// Datum ueber apply_date (Datum von Hand bleibt), Vorschaubild nur bei anderer Ausrichtung/Groesse.
/// Gesichter-Auftraege und Inhaltssuche bleiben – der Inhalt ist ja derselbe.
fn refresh_meta(tx: &Connection, id: i64, e: &Entry, m: &Meta) -> Result<()> {
    // PDF/Office: Metadaten kommen beim Textauslesen (make_docs), hier gibt es nichts nachzulesen
    if crate::docs::is_doc_ext(&e.ext) {
        tx.execute("UPDATE asset SET meta_ver=?2 WHERE id=?1", params![id, META_VER])?;
        return Ok(());
    }
    let old: (Option<i64>, Option<i64>, Option<i64>) =
        tx.query_row("SELECT orient, width, height FROM asset WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    let shape_changed = old != (m.orient, m.width, m.height);
    tx.execute(
        "UPDATE asset SET meta_date=?2,lat=?3,lon=?4,make=?5,model=?6,width=?7,height=?8,orient=?9,duration_ms=?10,meta_ver=?11 WHERE id=?1",
        params![id, m.meta_date, m.lat, m.lon, m.make, m.model, m.width, m.height, m.orient, m.duration_ms, META_VER],
    )?;
    if shape_changed {
        tx.execute("UPDATE asset SET thumb=0 WHERE id=?", [id])?;
    }
    // Aufnahmedatum aus den neuen Metadaten (mit Name/Aenderungszeit des Assets); Korrektur von Hand gewinnt
    crate::edit::apply_date(tx, id)
}

struct Stats {
    added: AtomicU64,
    changed: AtomicU64,
    refreshed: AtomicU64,
    errors: AtomicU64,
    err_file: parking_lot::Mutex<Option<String>>,
}

fn write_batch(c: &mut Connection, root: &Root, batch: Vec<(Entry, Result<(String, Meta)>)>, old: &HashMap<String, Existing>, cfg: &DateCfg, st: &Stats) -> Result<()> {
    let root_id = root.id;
    let (tx, t_tx) = crate::db::tx_begin(c, "Einlesen")?;
    for (e, r) in batch {
        let area = asset_area(root.area.as_str(), &e.ext);
        let (hash, m) = match r {
            Ok(x) => x,
            Err(_) => {
                st.errors.fetch_add(1, Ordering::Relaxed);
                *st.err_file.lock() = Some(base_name(&e.rel));
                continue;
            }
        };
        let known: Option<i64> = tx.query_row("SELECT id FROM asset WHERE hash=?", [&hash], |r| r.get(0)).optional()?;
        let prev = old.get(&e.rel);
        let asset_id = match (known, prev) {
            (Some(id), _) => {
                // Inhalt bekannt: nur nachlesen, wenn die Auswertung aelter ist (sonst kaeme sie jedes Mal wieder)
                let ver: i64 = tx.query_row("SELECT meta_ver FROM asset WHERE id=?", [id], |r| r.get(0))?;
                if ver < META_VER {
                    refresh_meta(&tx, id, &e, &m)?;
                }
                id
            }
            (None, Some(p)) => {
                // gleiche Datei (Pfad), neuer Inhalt (z. B. gedreht): das Asset behalten, wenn es keine andere Datei hat
                let others: i64 = tx.query_row("SELECT COUNT(*) FROM file WHERE asset_id=? AND id<>?", (p.asset_id, p.id), |r| r.get(0))?;
                if others == 0 {
                    update_asset(&tx, p.asset_id, &hash, &e, &m, cfg)?;
                    p.asset_id
                } else {
                    insert_asset(&tx, &hash, &e, &m, cfg, area)?
                }
            }
            (None, None) => insert_asset(&tx, &hash, &e, &m, cfg, area)?,
        };
        // liegt eine Datei in einem Dokument-Ordner, ist es ein Dokument (auch wenn dasselbe Foto in der Bibliothek ist)
        if area == "documents" {
            tx.execute("UPDATE asset SET area='documents' WHERE id=? AND area<>'documents'", [asset_id])?;
        }
        match prev {
            Some(p) => {
                tx.execute("UPDATE file SET asset_id=?2,size=?3,mtime=?4 WHERE id=?1", params![p.id, asset_id, e.size as i64, e.mtime])?;
                // „geaendert“ nur, wenn sich die Datei geaendert hat; sonst war es nur die neue Auswertung
                if p.size != e.size || p.mtime != e.mtime {
                    st.changed.fetch_add(1, Ordering::Relaxed);
                } else {
                    st.refreshed.fetch_add(1, Ordering::Relaxed);
                }
            }
            None => {
                // Der schnelle Weg (quick) kann dieselbe Datei inzwischen eingetragen haben: dann nur nachfuehren
                // (sonst scheitert das ganze Paket an UNIQUE(root_id, rel_path))
                let n = tx.execute(
                    "INSERT OR IGNORE INTO file(asset_id,root_id,rel_path,dir,size,mtime) VALUES(?1,?2,?3,?4,?5,?6)",
                    params![asset_id, root_id, e.rel, dir_of(&e.rel), e.size as i64, e.mtime],
                )?;
                if n > 0 {
                    st.added.fetch_add(1, Ordering::Relaxed);
                } else {
                    tx.execute("UPDATE file SET asset_id=?3,size=?4,mtime=?5 WHERE root_id=?1 AND rel_path=?2", params![root_id, e.rel, asset_id, e.size as i64, e.mtime])?;
                }
            }
        }
    }
    crate::db::tx_end(tx, "Einlesen", t_tx)
}

/// Messung je Einlese-Lauf (0.3.0, Handy schlank): Zeit je Schritt, ueber alle Threads summiert (CPU-Zeit-artig)
/// bzw. Wandzeit je Phase. Am Ende eine Zeile ins Protokoll – nur Zahlen, keine Namen.
mod prof {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Instant;
    pub static HASH: AtomicU64 = AtomicU64::new(0);
    pub static META: AtomicU64 = AtomicU64::new(0);
    pub static THUMB: AtomicU64 = AtomicU64::new(0);
    pub static FACES: AtomicU64 = AtomicU64::new(0);
    pub static WALL_WALK: AtomicU64 = AtomicU64::new(0);
    pub static WALL_META: AtomicU64 = AtomicU64::new(0);
    pub static WALL_MEDIA: AtomicU64 = AtomicU64::new(0);
    pub static FILES: AtomicU64 = AtomicU64::new(0);
    pub static THUMBS: AtomicU64 = AtomicU64::new(0);
    pub fn add(c: &AtomicU64, t: Instant) {
        c.fetch_add(t.elapsed().as_micros() as u64, Ordering::Relaxed);
    }
    pub fn reset() {
        for c in [&HASH, &META, &THUMB, &FACES, &WALL_WALK, &WALL_META, &WALL_MEDIA, &FILES, &THUMBS] {
            c.store(0, Ordering::Relaxed);
        }
    }
    pub fn line(threads: usize) -> Option<String> {
        let g = |c: &AtomicU64| c.load(Ordering::Relaxed);
        let s = |c: &AtomicU64| g(c) as f64 / 1e6;
        let (files, thumbs) = (g(&FILES), g(&THUMBS));
        if files == 0 && thumbs == 0 {
            return None;
        }
        let per = |c: &AtomicU64, n: u64| if n > 0 { s(c) * 1000.0 / n as f64 } else { 0.0 };
        Some(format!(
            "Messung: {files} Dateien gelesen, {thumbs} Vorschauen, {threads} Threads | Wandzeit: Ordner {:.1} s, Pruefsumme+Metadaten {:.1} s, Vorschau/Gesichter {:.1} s | je 1000 (Thread-Summe): Pruefsumme {:.1} s, Metadaten {:.1} s, Vorschau {:.1} s, Gesichter {:.1} s",
            s(&WALL_WALK), s(&WALL_META), s(&WALL_MEDIA), per(&HASH, files), per(&META, files), per(&THUMB, thumbs), per(&FACES, thumbs)
        ))
    }
}

fn pool(threads: usize) -> rayon::ThreadPool {
    // M23: Hintergrundarbeit mit niedriger Prioritaet (unter Linux erben die Threads sie ohnehin, unter Windows nicht)
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .thread_name(|i| format!("uf-index-{i}"))
        .start_handler(|_| crate::platform::background_thread())
        .build()
        .unwrap()
}

/// Eine Bibliothek einlesen (skip: Ordner des anderen Bereichs darin)
/// sub: nur diesen Unterordner (relativ, mit „/“) durchsehen – z. B. dorthin, wo gerade Dateien vom Handy ankommen;
/// ausgetragen wird dann auch nur, was in diesem Unterordner fehlt
#[allow(clippy::too_many_arguments)]
fn index_root(db: &Db, root: &Root, sub: Option<&str>, skip: &[PathBuf], docs_in: &[PathBuf], cfg: &DateCfg, opts: &Opts, ctrl: &Ctrl, p: &mut Progress, report: Report) -> Result<()> {
    let t0 = Instant::now();
    let t0_ms = db::now_ms();
    p.root = root.path.clone();
    p.phase = "walk".into();
    p.done = 0;
    p.total = 0;
    report(p, false);
    let sub = sub.map(|s| s.trim_matches('/').to_string()).filter(|s| !s.is_empty());
    let entries = {
        let pc = p.clone();
        let base = match &sub {
            Some(s) => Path::new(&root.path).join(s),
            None => PathBuf::from(&root.path),
        };
        // Unterordner gibt es (noch) nicht: nichts zu tun (kein Fehler am Bibliotheksordner)
        if sub.is_some() && !base.is_dir() {
            return Ok(());
        }
        let mut v = walk(&base, root.recursive || sub.is_some(), &root.area, skip, docs_in, ctrl, &|n| {
            let mut q = pc.clone();
            q.done = n;
            report(&q, false);
        })?;
        if let Some(s) = &sub {
            for e in &mut v {
                e.rel = format!("{s}/{}", e.rel);
            }
        }
        v
    };
    prof::add(&prof::WALL_WALK, t0);
    let t_meta = Instant::now();
    if ctrl.stop() {
        return Ok(());
    }
    let mut c = db.conn()?;
    let mut old: HashMap<String, Existing> = HashMap::new();
    {
        let mut s = c.prepare("SELECT id, rel_path, asset_id, size, mtime FROM file WHERE root_id=?")?;
        let rows = s.query_map([root.id], |r| {
            Ok((r.get::<_, String>(1)?, Existing { id: r.get(0)?, asset_id: r.get(2)?, size: r.get::<_, i64>(3)? as u64, mtime: r.get(4)? }))
        })?;
        let pre = sub.as_ref().map(|s| format!("{}/", s.to_lowercase()));
        for r in rows {
            let (k, v) = r?;
            // gezielter Lauf: nur Dateien in diesem Unterordner vergleichen (die anderen bleiben, wie sie sind)
            if pre.as_ref().is_some_and(|pre| !k.to_lowercase().starts_with(pre.as_str())) {
                continue;
            }
            old.insert(k, v);
        }
    }
    // Neue Auswertung (META_VER) -> auch unveraenderte Dateien neu lesen
    let stale: HashSet<i64> = {
        let mut s = c.prepare("SELECT a.id FROM asset a JOIN file f ON f.asset_id=a.id WHERE f.root_id=? AND a.meta_ver<?")?;
        let r = s.query_map((root.id, META_VER), |r| r.get(0))?.collect::<Result<_, _>>()?;
        r
    };
    let seen: HashSet<&str> = entries.iter().map(|e| e.rel.as_str()).collect();
    let todo: Vec<&Entry> = entries
        .iter()
        .filter(|e| match old.get(&e.rel) {
            None => true,
            Some(o) => o.size != e.size || o.mtime != e.mtime || stale.contains(&o.asset_id),
        })
        .collect();

    p.phase = "meta".into();
    p.total = todo.len() as u64;
    p.done = 0;
    p.refresh = todo.iter().filter(|e| old.get(&e.rel).map(|o| o.size == e.size && o.mtime == e.mtime).unwrap_or(false)).count() as u64;
    report(p, false);
    let st = Stats { added: AtomicU64::new(0), changed: AtomicU64::new(0), refreshed: AtomicU64::new(0), errors: AtomicU64::new(0), err_file: Default::default() };
    let pl = pool(opts.threads);
    let mut last_lib = Instant::now();
    for chunk in todo.chunks(128) {
        ctrl.yield_quick();
        if ctrl.stop() {
            break;
        }
        let res: Vec<(Entry, Result<(String, Meta)>)> = pl.install(|| {
            chunk
                .par_iter()
                .map(|e| {
                    // PDF/Office: Metadaten kommen beim Textauslesen (make_docs)
                    let read = |p: &Path| {
                        let t = Instant::now();
                        let m = if crate::docs::is_doc_ext(&e.ext) { Meta::default() } else { meta::read(p, meta::is_video_ext(&e.ext)) };
                        prof::add(&prof::META, t);
                        m
                    };
                    let t = Instant::now();
                    let h = crate::hash::quick_hash(&e.abs);
                    prof::add(&prof::HASH, t);
                    prof::FILES.fetch_add(1, Ordering::Relaxed);
                    let r = h.map_err(anyhow::Error::from).map(|(h, _)| (h, read(&e.abs)));
                    (Entry { rel: e.rel.clone(), abs: e.abs.clone(), name: e.name.clone(), ext: e.ext.clone(), size: e.size, mtime: e.mtime }, r)
                })
                .collect()
        });
        write_batch(&mut c, root, res, &old, cfg, &st)?;
        p.done += chunk.len() as u64;
        p.added += st.added.swap(0, Ordering::Relaxed);
        p.changed += st.changed.swap(0, Ordering::Relaxed);
        p.refreshed += st.refreshed.swap(0, Ordering::Relaxed);
        p.errors += st.errors.swap(0, Ordering::Relaxed);
        if let Some(f) = st.err_file.lock().take() {
            p.err_file = Some(f);
        }
        p.secs = t0.elapsed().as_secs_f64();
        // Zeitleiste waehrend des ersten Einlesens nachfuehren, aber nicht staendig
        let lib = last_lib.elapsed().as_secs() >= 3;
        if lib {
            last_lib = Instant::now();
        }
        report(p, lib);
    }
    prof::add(&prof::WALL_META, t_meta);
    if ctrl.stop() {
        return Ok(());
    }
    // Nicht mehr vorhandene Dateien austragen. Das Asset bleibt (mit Namen und Gesichtern), falls die Datei woanders auftaucht.
    // Sicherheit: findet der Durchlauf gar nichts mehr, ist eher das Laufwerk weg als alle Fotos geloescht.
    // Ausnahme: der Ordner ist da und hat noch Unterordner (z. B. DCIM mit leerem Camera, nachdem am Handy alle Fotos
    // geloescht wurden) – dann ist er wirklich leer. Ein nicht eingehaengtes Laufwerk fehlt ganz oder ist ein leerer Ordner.
    // 0.4: per „Platz schaffen“ vom Handy entfernt (nachweislich am PC/Server) – bleibt in der Galerie
    let offloaded: std::collections::HashSet<i64> = c
        .prepare("SELECT f.id FROM file f JOIN offload o ON o.asset_id=f.asset_id WHERE f.root_id=?")
        .and_then(|mut s| s.query_map([root.id], |r| r.get::<_, i64>(0))?.collect())
        .unwrap_or_default();
    // Datei waehrend des Durchgangs vom schnellen Weg eingetragen (nachdem walk den Ordner schon gesehen hatte): bleibt
    let fresh = quick_since(t0_ms);
    let gone: Vec<i64> = old
        .iter()
        .filter(|(k, _)| !seen.contains(k.as_str()))
        .map(|(_, v)| v.id)
        .filter(|id| !offloaded.contains(id) && !fresh.contains(id))
        .collect();
    if sub.is_some() {
        // gezielter Lauf: Fehlendes im Unterordner austragen (er ist da, sonst waeren wir oben schon zurueck);
        // „zuletzt eingelesen“ gilt weiter fuer den ganzen Ordner und bleibt
        if !(entries.is_empty() && !old.is_empty()) {
            let tx = c.transaction()?;
            for id in &gone {
                tx.execute("DELETE FROM file WHERE id=?", [id])?;
            }
            tx.commit()?;
            p.removed += gone.len() as u64;
        }
    } else if entries.is_empty() && !old.is_empty() && !really_empty(Path::new(&root.path)) {
        c.execute("UPDATE root SET last_err=? WHERE id=?", ("Ordner leer oder nicht erreichbar", root.id))?;
    } else {
        let tx = c.transaction()?;
        for id in &gone {
            tx.execute("DELETE FROM file WHERE id=?", [id])?;
        }
        tx.execute("UPDATE root SET last_scan=?, last_err=NULL WHERE id=?", (db::now_ms(), root.id))?;
        tx.commit()?;
        p.removed += gone.len() as u64;
    }
    report(p, true);
    Ok(())
}

struct MediaJob {
    id: i64,
    hash: String,
    video: bool,
    path: PathBuf,
    need_thumb: bool,
    need_faces: bool,
}

struct MediaResult {
    id: i64,
    thumb: Option<bool>,
    faces: Option<Result<Vec<Face>, String>>,
}

/// Ein Foto/Video bearbeiten. Fuer Gesichter wird das Bild einmal geladen und daraus auch das Vorschaubild gemacht
/// (uebers Netzlaufwerk nur einmal lesen).
fn media_one(j: &MediaJob, cache: &Cache, opts: &Opts, det: &mut Option<Result<Detector, String>>) -> MediaResult {
    let t = Instant::now();
    let r = media_one_(j, cache, opts, det);
    prof::add(if j.need_faces { &prof::FACES } else { &prof::THUMB }, t);
    prof::THUMBS.fetch_add(1, Ordering::Relaxed);
    r
}

fn media_one_(j: &MediaJob, cache: &Cache, opts: &Opts, det: &mut Option<Result<Detector, String>>) -> MediaResult {
    let mut r = MediaResult { id: j.id, thumb: None, faces: None };
    let dst = cache.thumb_path(&j.hash);
    if j.need_faces {
        let fo = opts.faces.as_ref().unwrap();
        let img = thumbs::decode_oriented(&j.path).or_else(|_| thumbs::decode_for_faces(&j.path));
        match img {
            Ok(img) => {
                if j.need_thumb {
                    r.thumb = Some(dst.exists() || thumbs::thumb_from_image(&img, &dst).is_ok());
                }
                if det.is_none() {
                    *det = Some(Detector::new(&fo.models, fo.device).map_err(|e| e.to_string()));
                }
                r.faces = Some(match det.as_mut().unwrap() {
                    Ok(d) => d.detect(&img, fo.min_size).map_err(|e| e.to_string()),
                    Err(e) => Err(e.clone()),
                });
            }
            Err(e) => {
                r.faces = Some(Err(e.to_string()));
                if j.need_thumb {
                    r.thumb = Some(dst.exists() || thumbs::make_thumb(&j.path, j.video, &dst, opts.engine).is_ok());
                }
            }
        }
    } else if j.need_thumb {
        r.thumb = Some(dst.exists() || thumbs::make_thumb(&j.path, j.video, &dst, opts.engine).is_ok());
    }
    // 1.2.6: Gesichtsausschnitte hier schreiben, nicht in der Transaktion (Datei-I/O hielt die Schreibsperre)
    if let Some(Ok(fs)) = &r.faces {
        for (i, f) in fs.iter().enumerate() {
            let p = cache.face_path(&j.hash, i);
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(&p, &f.crop);
        }
    }
    r
}

fn iou(a: &[f64; 4], b: &[f64; 4]) -> f64 {
    let x1 = a[0].max(b[0]);
    let y1 = a[1].max(b[1]);
    let x2 = (a[0] + a[2]).min(b[0] + b[2]);
    let y2 = (a[1] + a[3]).min(b[1] + b[3]);
    let i = (x2 - x1).max(0.0) * (y2 - y1).max(0.0);
    i / (a[2] * a[3] + b[2] * b[3] - i)
}

pub fn emb_to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

pub fn blob_to_emb(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

/// Gesichter eines Assets speichern. Namen von frueher erkannten Gesichtern an derselben Stelle bleiben erhalten.
/// (Die Ausschnitte schreibt schon media_one_ – hier nur Datenbank, die Schreibsperre bleibt kurz.)
fn store_faces(tx: &Connection, id: i64, faces: &[Face]) -> Result<()> {
    // bisherige Zuordnungen merken
    // (auch Gesichter, die nur „sicher nicht diese Person“ haben)
    let mut prev: Vec<([f64; 4], Option<i64>, Option<String>, Vec<i64>, Option<i64>)> = Vec::new();
    {
        let mut s = tx.prepare(
            "SELECT f.id, f.x, f.y, f.w, f.h, l.person_id, l.state, k.at FROM face f LEFT JOIN face_label l ON l.face_id=f.id
             LEFT JOIN face_asked k ON k.face_id=f.id WHERE f.asset_id=?",
        )?;
        let rows = s.query_map([id], |r| Ok((r.get::<_, i64>(0)?, [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?], r.get(5)?, r.get(6)?, r.get(7)?)))?;
        for row in rows {
            let (fid, b, person, state, asked): (i64, [f64; 4], Option<i64>, Option<String>, Option<i64>) = row?;
            let mut rs = tx.prepare_cached("SELECT person_id FROM face_reject WHERE face_id=?")?;
            let rej = rs.query_map([fid], |r| r.get(0))?.collect::<Result<Vec<i64>, _>>()?;
            if state.is_some() || !rej.is_empty() || asked.is_some() {
                prev.push((b, person, state, rej, asked));
            }
        }
    }
    tx.execute("DELETE FROM face WHERE asset_id=?", [id])?;
    let mut ids = Vec::new();
    for (i, f) in faces.iter().enumerate() {
        tx.execute(
            "INSERT INTO face(asset_id, idx, x, y, w, h, score, q, emb, model_ver) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![id, i as i64, f.bbox[0], f.bbox[1], f.bbox[2], f.bbox[3], f.score, f.q, emb_to_blob(&f.emb), faces::MODEL_VER],
        )?;
        ids.push(tx.last_insert_rowid());
    }
    // Zuordnungen auf das Gesicht an derselben Stelle uebertragen
    let now = db::now_ms();
    let mut used = HashSet::new();
    for (b, person, state, rej, asked) in prev {
        let mut best = None;
        let mut bi = 0.3;
        for (j, f) in faces.iter().enumerate() {
            let nb = [f.bbox[0] as f64, f.bbox[1] as f64, f.bbox[2] as f64, f.bbox[3] as f64];
            let v = iou(&b, &nb);
            if v > bi && !used.contains(&j) {
                bi = v;
                best = Some(j);
            }
        }
        if let Some(j) = best {
            used.insert(j);
            if let Some(state) = state {
                tx.execute("INSERT INTO face_label(face_id, person_id, state, updated) VALUES(?1,?2,?3,?4)", params![ids[j], person, state, now])?;
            }
            for pid in rej {
                tx.execute("INSERT OR IGNORE INTO face_reject(face_id, person_id) VALUES(?,?)", (ids[j], pid))?;
            }
            if let Some(at) = asked {
                tx.execute("INSERT OR IGNORE INTO face_asked(face_id, at) VALUES(?,?)", (ids[j], at))?;
            }
        }
    }
    Ok(())
}

/// Vorschaubilder und Gesichter fuer alles, was noch fehlt (neueste zuerst = oben in der Zeitleiste)
fn make_media(db: &Db, cache: &Cache, opts: &Opts, ctrl: &Ctrl, p: &mut Progress, report: Report) -> Result<()> {
    let mut c = db.conn()?;
    let fv = if opts.faces.is_some() { faces::MODEL_VER } else { -1 };
    let todo: Vec<MediaJob> = {
        let mut s = c.prepare(
            "SELECT a.id, a.hash, a.kind, r.path, f.rel_path, a.thumb,
                    (SELECT 1 FROM job j WHERE j.asset_id=a.id AND j.step='faces' AND j.ver=?1 AND j.state<>0) AS fdone,
                    a.area='photos'
             FROM asset a
             JOIN file f ON f.id = (SELECT id FROM file WHERE asset_id=a.id LIMIT 1)
             JOIN root r ON r.id = f.root_id
             WHERE a.kind<>'doc' AND (a.thumb=0 OR (?1 > 0 AND a.kind='photo' AND a.area='photos' AND fdone IS NULL))
             ORDER BY a.taken_at DESC",
        )?;
        let r = s
            .query_map([fv], |r| {
                let video = r.get::<_, String>(2)? == "video";
                Ok(MediaJob {
                    id: r.get(0)?,
                    hash: r.get(1)?,
                    path: abs_path(&r.get::<_, String>(3)?, &r.get::<_, String>(4)?),
                    need_thumb: r.get::<_, i64>(5)? == 0,
                    // Gesichter nur bei Fotos (nicht bei Scans in Dokument-Ordnern)
                    need_faces: fv > 0 && !video && r.get::<_, Option<i64>>(6)?.is_none() && r.get::<_, bool>(7)?,
                    video,
                })
            })?
            .collect::<Result<_, _>>()?;
        r
    };
    p.phase = if todo.iter().any(|j| j.need_faces) { "faces".into() } else { "thumbs".into() };
    p.root = String::new();
    p.total = todo.len() as u64;
    p.done = 0;
    report(p, false);
    if todo.is_empty() {
        return Ok(());
    }
    let t0 = Instant::now();
    let next = AtomicU64::new(0);
    let (tx_res, rx) = std::sync::mpsc::sync_channel::<MediaResult>(64);
    std::thread::scope(|s| -> Result<()> {
        for k in 0..opts.threads.max(1) {
            let (todo, next, tx_res) = (&todo, &next, tx_res.clone());
            std::thread::Builder::new().name(format!("uf-media-{k}")).spawn_scoped(s, move || {
                crate::platform::background_thread();
                let mut det = None;
                loop {
                    ctrl.yield_quick();
                    if ctrl.stop() {
                        break;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed) as usize;
                    if i >= todo.len() {
                        break;
                    }
                    if tx_res.send(media_one(&todo[i], cache, opts, &mut det)).is_err() {
                        break;
                    }
                }
            })?;
        }
        drop(tx_res);
        // Schreiben in Paketen (eine Transaktion je ~32 Ergebnisse)
        let mut batch = Vec::new();
        let mut flush = |batch: &mut Vec<MediaResult>, p: &mut Progress| -> Result<()> {
            let (tx, t_tx) = crate::db::tx_begin(&mut c, "Vorschau/Gesichter")?;
            for r in batch.drain(..) {
                if let Some(ok) = r.thumb {
                    tx.execute("UPDATE asset SET thumb=? WHERE id=?", (if ok { 1 } else { -1 }, r.id))?;
                    if !ok {
                        p.errors += 1;
                        p.err_file = err_name(&tx, r.id);
                    }
                }
                match &r.faces {
                    Some(Ok(fs)) => {
                        store_faces(&tx, r.id, fs)?;
                        tx.execute("INSERT OR REPLACE INTO job(asset_id, step, ver, state, err) VALUES(?, 'faces', ?, 1, NULL)", (r.id, faces::MODEL_VER))?;
                    }
                    Some(Err(e)) => {
                        tx.execute("INSERT OR REPLACE INTO job(asset_id, step, ver, state, err) VALUES(?, 'faces', ?, -1, ?)", (r.id, faces::MODEL_VER, e))?;
                        p.errors += 1;
                        p.err_file = err_name(&tx, r.id);
                    }
                    None => {}
                }
                p.done += 1;
            }
            crate::db::tx_end(tx, "Vorschau/Gesichter", t_tx)
        };
        for r in rx {
            batch.push(r);
            if batch.len() >= 32 {
                flush(&mut batch, p)?;
                p.secs = t0.elapsed().as_secs_f64();
                report(p, false);
            }
        }
        flush(&mut batch, p)?;
        Ok(())
    })?;
    p.secs = t0.elapsed().as_secs_f64();
    report(p, false);
    Ok(())
}

/// Inhaltssuche: Bildmerkmale aus den Vorschaubildern (lokal, schnell – das Original wird nicht noch einmal gelesen)
fn make_clip(db: &Db, cache: &Cache, opts: &Opts, ctrl: &Ctrl, p: &mut Progress, report: Report) -> Result<()> {
    let Some(co) = &opts.clip else { return Ok(()) };
    let spec = crate::clip::Spec::load(&co.model)?;
    let mut c = db.conn()?;
    let todo: Vec<(i64, String)> = {
        let mut s = c.prepare(
            "SELECT a.id, a.hash FROM asset a
             WHERE a.thumb=1 AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id)
               AND NOT EXISTS(SELECT 1 FROM clip x WHERE x.asset_id=a.id AND x.model=?1)
             ORDER BY a.taken_at DESC",
        )?;
        let r = s.query_map([&spec.id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        r
    };
    if todo.is_empty() {
        return Ok(());
    }
    p.phase = "clip".into();
    p.root = String::new();
    p.total = todo.len() as u64;
    p.done = 0;
    report(p, false);
    let t0 = Instant::now();
    let mut vis = crate::clip::Vision::new(&co.model, opts.threads, co.device)?;
    let pl = pool(opts.threads);
    for chunk in todo.chunks(32) {
        ctrl.yield_quick();
        if ctrl.stop() {
            break;
        }
        let prep: Vec<Option<Vec<f32>>> = pl.install(|| {
            chunk
                .par_iter()
                .map(|(_, hash)| image::open(cache.thumb_path(hash)).ok().map(|i| vis.prepare(&i.to_rgb8())))
                .collect()
        });
        let ok: Vec<Vec<f32>> = prep.iter().flatten().cloned().collect();
        let mut embs = if ok.is_empty() { Vec::new() } else { vis.embed(&ok)? }.into_iter();
        let (tx, t_tx) = crate::db::tx_begin(&mut c, "Inhaltssuche")?;
        for ((id, _), pr) in chunk.iter().zip(&prep) {
            let blob = if pr.is_some() { embs.next().map(|e| crate::clip::to_blob(&e)) } else { None };
            if blob.is_none() {
                p.errors += 1;
                p.err_file = err_name(&tx, *id);
            }
            tx.execute("INSERT OR REPLACE INTO clip(asset_id, model, emb) VALUES(?1, ?2, ?3)", params![id, spec.id, blob])?;
        }
        crate::db::tx_end(tx, "Inhaltssuche", t_tx)?;
        p.done += chunk.len() as u64;
        p.secs = t0.elapsed().as_secs_f64();
        report(p, false);
    }
    Ok(())
}

/// Kacheln der ersten Seite fuer die Suche nach Logos (rules.rs); schwere Arbeit wie die Inhaltssuche.
/// Neue Kacheln werden gleich gegen die Logo-Regeln geprueft.
fn make_tiles(db: &Db, cache: &Cache, opts: &Opts, cfg: &DateCfg, ctrl: &Ctrl, p: &mut Progress, report: Report) -> Result<()> {
    let Some(co) = &opts.clip else { return Ok(()) };
    let c = db.conn()?;
    let todo: Vec<i64> = {
        let mut s = c.prepare(
            "SELECT a.id FROM asset a
             WHERE a.area='documents' AND a.hidden=0 AND (a.ext='pdf' OR a.kind='photo') AND a.thumb>=0
               AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id)
               AND NOT EXISTS(SELECT 1 FROM job j WHERE j.asset_id=a.id AND j.step='tiles' AND j.ver=?1 AND j.state<>0)
             ORDER BY a.taken_at DESC",
        )?;
        let r = s.query_map([crate::rules::TILE_VER], |r| r.get(0))?.collect::<Result<_, _>>()?;
        r
    };
    if todo.is_empty() {
        return Ok(());
    }
    let spec = crate::clip::Spec::load(&co.model)?;
    p.phase = "tiles".into();
    p.root = String::new();
    p.total = todo.len() as u64;
    p.done = 0;
    report(p, false);
    let t0 = Instant::now();
    let mut vis = crate::clip::Vision::new(&co.model, opts.threads, co.device)?;
    let device = crate::docs::device_id(&c)?;
    for id in todo {
        if ctrl.stop() {
            break;
        }
        let r = (|| -> Result<Vec<Vec<f32>>> {
            let img = crate::rules::page_rgb(db, cache, id, 0)?;
            let prep: Vec<Vec<f32>> = crate::rules::tiles(&img).iter().map(|t| vis.prepare(t)).collect();
            vis.embed(&prep)
        })();
        match r {
            Ok(e) => {
                crate::rules::store_tiles(&c, id, &spec.id, &e)?;
                c.execute("INSERT OR REPLACE INTO job(asset_id, step, ver, state, err) VALUES(?, 'tiles', ?, 1, NULL)", (id, crate::rules::TILE_VER))?;
                if crate::rules::check_logo_rules(&c, id)? {
                    crate::docs::refresh_facts(&c, id, cfg, &device)?;
                }
            }
            Err(e) => {
                c.execute("INSERT OR REPLACE INTO job(asset_id, step, ver, state, err) VALUES(?, 'tiles', ?, -1, ?)", (id, crate::rules::TILE_VER, e.to_string()))?;
                p.errors += 1;
                p.err_file = err_name(&c, id);
            }
        }
        p.done += 1;
        p.secs = t0.elapsed().as_secs_f64();
        report(p, false);
    }
    report(p, true);
    Ok(())
}

struct DocJob {
    id: i64,
    hash: String,
    name: String,
    ext: String,
    path: PathBuf,
    need_thumb: bool,
}

/// Dokumente: Text, Seitenzahl und Datum aus PDF/Office lesen, PDF-Vorschau (erste Seite).
/// Bilder in Dokument-Ordnern bekommen einen leeren Eintrag (der Dateiname ist suchbar; Text spaeter per Texterkennung).
fn make_docs(db: &Db, cache: &Cache, opts: &Opts, cfg: &DateCfg, ctrl: &Ctrl, p: &mut Progress, report: Report) -> Result<()> {
    let mut c = db.conn()?;
    let todo: Vec<DocJob> = {
        let mut s = c.prepare(
            "SELECT a.id, COALESCE(a.name,''), COALESCE(a.ext,''), 0, r.path, f.rel_path, a.thumb, a.hash
             FROM asset a
             JOIN file f ON f.id = (SELECT id FROM file WHERE asset_id=a.id LIMIT 1)
             JOIN root r ON r.id = f.root_id
             WHERE a.area='documents'
               AND NOT EXISTS(SELECT 1 FROM job j WHERE j.asset_id=a.id AND j.step='text' AND j.ver=?1 AND j.state<>0)
             ORDER BY a.taken_at DESC",
        )?;
        let r = s
            .query_map([crate::docs::TEXT_VER], |r| {
                Ok(DocJob {
                    id: r.get(0)?,
                    hash: r.get(7)?,
                    name: r.get(1)?,
                    ext: r.get(2)?,
                    path: abs_path(&r.get::<_, String>(4)?, &r.get::<_, String>(5)?),
                    need_thumb: r.get::<_, i64>(6)? == 0,
                })
            })?
            .collect::<Result<_, _>>()?;
        r
    };
    if todo.is_empty() {
        return Ok(());
    }
    let device = crate::docs::device_id(&c)?;
    p.phase = "docs".into();
    p.root = String::new();
    p.total = todo.len() as u64;
    p.done = 0;
    report(p, false);
    let t0 = Instant::now();
    let pl = pool(opts.threads);
    for chunk in todo.chunks(16) {
        if ctrl.stop() {
            break;
        }
        let res: Vec<Result<crate::docs::Extract>> = pl.install(|| {
            chunk
                .par_iter()
                .map(|j| {
                    if crate::docs::is_doc_ext(&j.ext) {
                        crate::docs::extract(&j.path, &j.ext, j.need_thumb)
                    } else {
                        Ok(crate::docs::Extract { needs_ocr: true, src: "none", ..Default::default() })
                    }
                })
                .collect()
        });
        let (tx, t_tx) = crate::db::tx_begin(&mut c, "Dokumenttext")?;
        for (j, r) in chunk.iter().zip(res) {
            match r {
                Ok(ex) => {
                    if crate::docs::is_doc_ext(&j.ext) {
                        // Vorschau: PDF erste Seite, Word/Tabellen keine (Symbol)
                        if j.need_thumb {
                            let ok = ex.thumb.as_ref().map(|img| thumbs::thumb_from_image(img, &cache.thumb_path(&j.hash)).is_ok()).unwrap_or(false);
                            tx.execute("UPDATE asset SET thumb=? WHERE id=?", (if ok { 1 } else { -1 }, j.id))?;
                        }
                        tx.execute("UPDATE asset SET meta_date=?2 WHERE id=?1", params![j.id, ex.created])?;
                    }
                    crate::docs::store(&tx, j.id, &j.name, &ex, &device)?;
                    // Art, Datum, Betrag … (setzt auch das Datum des Dokuments)
                    crate::docs::refresh_facts(&tx, j.id, cfg, &device)?;
                    tx.execute("INSERT OR REPLACE INTO job(asset_id, step, ver, state, err) VALUES(?, 'text', ?, 1, NULL)", (j.id, crate::docs::TEXT_VER))?;
                    // Text neu gelesen: Texterkennung (falls noetig) wiederholen, ihr Ergebnis war im alten Text
                    tx.execute("DELETE FROM job WHERE asset_id=? AND step='ocr'", [j.id])?;
                }
                Err(e) => {
                    // nicht lesbar (Passwort, kaputt): trotzdem unter dem Namen findbar
                    let ex = crate::docs::Extract { src: "none", ..Default::default() };
                    crate::docs::store(&tx, j.id, &j.name, &ex, &device)?;
                    crate::docs::refresh_facts(&tx, j.id, cfg, &device)?;
                    if j.need_thumb {
                        tx.execute("UPDATE asset SET thumb=-1 WHERE id=?", [j.id])?;
                    }
                    tx.execute("INSERT OR REPLACE INTO job(asset_id, step, ver, state, err) VALUES(?, 'text', ?, -1, ?)", (j.id, crate::docs::TEXT_VER, e.to_string()))?;
                    p.errors += 1;
                    p.err_file = err_name(&tx, j.id);
                }
            }
        }
        crate::db::tx_end(tx, "Dokumenttext", t_tx)?;
        p.done += chunk.len() as u64;
        p.secs = t0.elapsed().as_secs_f64();
        report(p, false);
    }
    report(p, true);
    Ok(())
}

/// Laengere Seite, auf die grosse Fotos vor der Texterkennung verkleinert werden
const OCR_IMG_LONG: u32 = 2600;
/// Breite gescannter PDF-Seiten fuer die Texterkennung (A4 ≈ 170 dpi)
const OCR_PDF_W: i32 = 2000;

/// Texterkennung: gescannte PDF-Seiten und Bilder in Dokument-Ordnern (eins nach dem anderen, jedes mit allen Kernen)
/// Angaben neu auswerten, wo die Regeln neuer sind (FACTS_VER); schnell, nur aus dem gespeicherten Text
fn make_facts(db: &Db, cfg: &DateCfg, ctrl: &Ctrl, p: &mut Progress, report: Report) -> Result<()> {
    let mut c = db.conn()?;
    let todo: Vec<i64> = {
        let mut s = c.prepare(
            "SELECT a.id FROM asset a JOIN doc d ON d.asset_id=a.id
             WHERE a.area='documents'
               AND NOT EXISTS(SELECT 1 FROM job j WHERE j.asset_id=a.id AND j.step='facts' AND j.ver=?1 AND j.state<>0)",
        )?;
        let r = s.query_map([crate::facts::FACTS_VER], |r| r.get(0))?.collect::<Result<_, _>>()?;
        r
    };
    if todo.is_empty() {
        return Ok(());
    }
    let device = crate::docs::device_id(&c)?;
    p.phase = "facts".into();
    p.root = String::new();
    p.total = todo.len() as u64;
    p.done = 0;
    report(p, false);
    for chunk in todo.chunks(200) {
        if ctrl.stop() {
            break;
        }
        let tx = c.transaction()?;
        for &id in chunk {
            crate::docs::refresh_facts(&tx, id, cfg, &device)?;
        }
        tx.commit()?;
        p.done += chunk.len() as u64;
        report(p, false);
    }
    report(p, true);
    Ok(())
}

fn make_ocr(db: &Db, opts: &Opts, cfg: &DateCfg, ctrl: &Ctrl, p: &mut Progress, report: Report) -> Result<()> {
    let Some(oo) = &opts.ocr else { return Ok(()) };
    let c = db.conn()?;
    let todo: Vec<(i64, String, PathBuf)> = {
        let mut s = c.prepare(
            "SELECT a.id, COALESCE(a.ext,''), r.path, f.rel_path
             FROM asset a JOIN doc d ON d.asset_id=a.id
             JOIN file f ON f.id = (SELECT id FROM file WHERE asset_id=a.id LIMIT 1)
             JOIN root r ON r.id = f.root_id
             WHERE a.area='documents' AND d.needs_ocr=1
               AND NOT EXISTS(SELECT 1 FROM job j WHERE j.asset_id=a.id AND j.step='ocr' AND j.ver=?1 AND j.state<>0)
             ORDER BY a.taken_at DESC",
        )?;
        let r = s
            .query_map([crate::ocr::OCR_VER], |r| Ok((r.get(0)?, r.get(1)?, abs_path(&r.get::<_, String>(2)?, &r.get::<_, String>(3)?))))?
            .collect::<Result<_, _>>()?;
        r
    };
    if todo.is_empty() {
        return Ok(());
    }
    p.phase = "ocr".into();
    p.root = String::new();
    p.total = todo.len() as u64;
    p.done = 0;
    report(p, false);
    let t0 = Instant::now();
    let mut engine = crate::ocr::Ocr::new(&oo.model, oo.device, opts.threads)?;
    let device = crate::docs::device_id(&c)?;
    for (id, ext, path) in todo {
        ctrl.yield_quick();
        if ctrl.stop() {
            break;
        }
        let r = (|| -> Result<Vec<(usize, crate::ocr::Page)>> {
            if ext == "pdf" {
                let pages = crate::docs::pages_without_text(&c, id)?;
                let mut out = Vec::new();
                for (i, img) in crate::docs::render_pages(&path, &pages, OCR_PDF_W)? {
                    if ctrl.stop() {
                        return Err(anyhow!("abgebrochen"));
                    }
                    out.push((i, engine.read(&img?)?));
                }
                Ok(out)
            } else {
                let img = thumbs::decode_display(&path)?;
                let img = if img.width().max(img.height()) > OCR_IMG_LONG { img.resize(OCR_IMG_LONG, OCR_IMG_LONG, image::imageops::FilterType::Triangle) } else { img };
                Ok(vec![(0, engine.read(&img)?)])
            }
        })();
        if ctrl.stop() {
            break;
        }
        match r {
            Ok(pages) => {
                crate::docs::store_ocr(&c, id, &pages, &device)?;
                crate::docs::refresh_facts(&c, id, cfg, &device)?;
                c.execute("INSERT OR REPLACE INTO job(asset_id, step, ver, state, err) VALUES(?, 'ocr', ?, 1, NULL)", (id, crate::ocr::OCR_VER))?;
            }
            Err(e) => {
                c.execute("INSERT OR REPLACE INTO job(asset_id, step, ver, state, err) VALUES(?, 'ocr', ?, -1, ?)", (id, crate::ocr::OCR_VER, e.to_string()))?;
                p.errors += 1;
                p.err_file = err_name(&c, id);
            }
        }
        p.done += 1;
        p.secs = t0.elapsed().as_secs_f64();
        // Dokumente sofort durchsuchbar
        report(p, true);
    }
    Ok(())
}

/// Alle Bibliotheken einlesen, danach Dokumente und Vorschaubilder
pub fn run(db: &Db, cache: &Cache, opts: &Opts, ctrl: &Ctrl, report: Report) -> Result<Progress> {
    let mut p = Progress { running: true, ..Default::default() };
    prof::reset();
    let (roots, cfg, excl, show_shares) = {
        let c = db.conn()?;
        let show: Vec<String> = crate::nas::shares(&c)?.into_iter().filter(|s| s.show).map(|s| s.path).collect();
        (crate::library::roots(&c)?, DateCfg::from_settings(&db::settings_all(&c)?), crate::unpair::excluded(&c)?, show)
    };
    for r in &roots {
        if ctrl.stop() {
            break;
        }
        // Ordner eines aus Unforget entfernten Handys (unpair.rs) nicht wieder einlesen
        if excl.iter().any(|x| crate::library::path_inside(&r.path, x)) {
            continue;
        }
        // gezielter Lauf: nur gewuenschte Pfade – der ganze Bibliotheksordner, wenn er darin liegt, sonst nur der
        // Unterordner darin (z. B. „Handys/Michael“ in einem grossen Foto-Ordner am NAS)
        let subs: Vec<Option<String>> = match &ctrl.only {
            None => vec![None],
            Some(only) => {
                if only.iter().any(|o| crate::library::path_inside(&r.path, o)) {
                    vec![None]
                } else {
                    only.iter()
                        .filter(|o| crate::library::path_inside(o, &r.path))
                        .map(|o| Some(o[r.path.trim_end_matches(['/', '\\']).len()..].replace('\\', "/").trim_matches('/').to_string()))
                        .collect()
                }
            }
        };
        let skip: Vec<PathBuf> = roots
            .iter()
            .filter(|o| o.area != r.area && o.path.len() > r.path.len() && crate::library::path_inside(&o.path, &r.path))
            .map(|o| PathBuf::from(&o.path))
            .chain(excl.iter().filter(|x| crate::library::path_inside(x, &r.path)).map(PathBuf::from))
            .collect();
        // Freigaben mit „In Fotos und Dokumenten zeigen“ in diesem Foto-Ordner: dort auch Dokumente aufnehmen
        let docs_in: Vec<PathBuf> = if r.area == "photos" {
            show_shares.iter().filter(|s| crate::library::path_inside(s, &r.path)).map(PathBuf::from).collect()
        } else {
            vec![]
        };
        for sub in &subs {
        if let Err(e) = index_root(db, r, sub.as_deref(), &skip, &docs_in, &cfg, opts, ctrl, &mut p, report) {
            p.errors += 1;
            let msg = e.to_string();
            if let Ok(c) = db.conn() {
                let _ = c.execute("UPDATE root SET last_err=? WHERE id=?", (&msg, r.id));
            }
            p.error = Some(format!("{}: {}", r.path, msg));
        }
        }
    }
    // nach dem Einlesen: Fotos fremder Geraete nur ins Geraete-Album (bevor Gesichter/Inhalt berechnet werden),
    // und Aenderungen anderer Geraete nachholen, deren Foto erst jetzt da ist (z. B. Namen, geteilte Alben)
    if let Ok(mut c) = db.conn() {
        let _ = crate::share::refresh_area(&c);
        if p.added > 0 && crate::sync::reapply(&mut c).unwrap_or(0) > 0 {
            report(&p, true);
        }
    }
    // bewegte Fotos: neue/geaenderte Fotos pruefen (nur Dateikopf/-ende lesen), Live-Photo-Paare bestimmen
    if !ctrl.stop() {
        if let Err(e) = crate::motion::scan_library(db, &|| ctrl.stop()) {
            crate::uflog!("einlesen", "bewegte Fotos: {e}");
        }
    }
    if !ctrl.stop() {
        if let Err(e) = make_docs(db, cache, opts, &cfg, ctrl, &mut p, report) {
            p.error = Some(format!("Dokumente: {e}"));
        }
    }
    if !ctrl.stop() {
        if let Err(e) = make_facts(db, &cfg, ctrl, &mut p, report) {
            p.error = Some(format!("Dokumente: {e}"));
        }
    }
    if !ctrl.stop() {
        if let Err(e) = make_ocr(db, opts, &cfg, ctrl, &mut p, report) {
            p.error = Some(format!("Texterkennung: {e}"));
        }
    }
    if !ctrl.stop() {
        let t = Instant::now();
        make_media(db, cache, opts, ctrl, &mut p, report)?;
        prof::add(&prof::WALL_MEDIA, t);
        // Namen anderer Geraete zu Gesichtern, die erst jetzt erkannt sind
        if let Ok(mut c) = db.conn() {
            match crate::sync::unnamed(&c).and_then(|h| crate::sync::reapply_photos(&mut c, &h)) {
                Ok(n) if n > 0 => report(&p, true),
                Ok(_) => {}
                Err(e) => crate::uflog!("einlesen", "Namen nachholen: {e}"),
            }
        }
    }
    if let Some(l) = prof::line(opts.threads) {
        crate::uflog!("einlesen", "{l}");
    }
    if !ctrl.stop() {
        if let Err(e) = make_clip(db, cache, opts, ctrl, &mut p, report) {
            p.error = Some(format!("Inhaltssuche: {e}"));
        }
    }
    if !ctrl.stop() {
        if let Err(e) = make_tiles(db, cache, opts, &cfg, ctrl, &mut p, report) {
            p.error = Some(format!("Dokumente: {e}"));
        }
    }
    p.running = false;
    p.phase = "done".into();
    report(&p, true);
    Ok(p)
}

// ---------- Schneller Weg: einzelne Dateien sofort (neue Kamerafotos am Handy, Dateiueberwachung am PC/Server) ----------
// Vor dem ganzen Lauf: nur die gemeldeten Dateien eintragen bzw. austragen, nach denselben Regeln wie walk/write_batch.
// Vorschaubild entsteht beim ersten Anzeigen (ensure_thumb), Gesichter/Inhalt im naechsten Lauf.

/// vom schnellen Weg eingetragene Dateien (file.id, Zeitpunkt ms): ein gleichzeitiger ganzer Lauf, dessen walk den
/// Ordner schon vorher gesehen hat, traegt sie nicht wieder aus
static QUICK_FILES: std::sync::Mutex<Vec<(i64, i64)>> = std::sync::Mutex::new(Vec::new());

fn quick_since(t: i64) -> HashSet<i64> {
    let mut v = QUICK_FILES.lock().unwrap_or_else(|e| e.into_inner());
    let now = db::now_ms();
    v.retain(|(_, at)| now - *at < 6 * 3_600_000);
    v.iter().filter(|(_, at)| *at >= t).map(|(id, _)| *id).collect()
}

#[derive(Serialize, Default, Debug, Clone)]
pub struct Quick {
    pub added: u64,
    pub changed: u64,
    pub removed: u64,
    /// neue/geaenderte Assets
    pub ids: Vec<i64>,
    /// Ordner statt Dateien gemeldet (z. B. ganzer Ordner hineinkopiert): dafuer einen gezielten Lauf
    pub dirs: Vec<String>,
}

fn mtime_ms(md: &std::fs::Metadata) -> i64 {
    md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// relativer Pfad (mit „/“) einer Datei in einem Bibliotheksordner, wenn sie darin liegt
fn rel_in(root: &str, path: &str) -> Option<String> {
    if !crate::library::path_inside(path, root) {
        return None;
    }
    let base = root.trim_end_matches(['/', '\\']).len();
    let rel = path.get(base..)?.trim_start_matches(['/', '\\']).replace('\\', "/");
    (!rel.is_empty()).then_some(rel)
}

/// Bibliotheksordner, in denen walk diese Datei aufnehmen wuerde (mit relativem Pfad)
fn places<'a>(roots: &'a [Root], excl: &[String], shows: &[String], path: &str) -> Vec<(&'a Root, String)> {
    let mut out = Vec::new();
    if excl.iter().any(|x| crate::library::path_inside(path, x)) {
        return out;
    }
    for r in roots {
        let Some(rel) = rel_in(&r.path, path) else { continue };
        if excl.iter().any(|x| crate::library::path_inside(&r.path, x)) {
            continue;
        }
        // Ordner des anderen Bereichs in diesem (z. B. Dokumente in der Foto-Bibliothek)
        if roots.iter().any(|o| o.area != r.area && o.path.len() > r.path.len() && crate::library::path_inside(&o.path, &r.path) && crate::library::path_inside(path, &o.path)) {
            continue;
        }
        let parts: Vec<&str> = rel.split('/').collect();
        if (!r.recursive && parts.len() > 1) || parts[..parts.len() - 1].iter().any(|d| skip_dir(d)) {
            continue;
        }
        let name = parts[parts.len() - 1];
        let ext = name.rsplit_once('.').map(|(_, x)| x.to_lowercase()).unwrap_or_default();
        let extra_doc = r.area == "photos" && crate::docs::is_doc_ext(&ext) && shows.iter().any(|s| crate::library::path_inside(&r.path, s) && crate::library::path_inside(path, s));
        if name.starts_with("~$") || !(wanted(&r.area, &ext) || extra_doc) {
            continue;
        }
        out.push((r, rel));
    }
    out
}

/// Wie viele dieser Dateien gehören zur Bibliothek, sind aber noch nicht eingelesen?
pub fn not_yet(c: &Connection, files: &[PathBuf]) -> Result<usize> {
    if files.is_empty() {
        return Ok(0);
    }
    let roots = crate::library::roots(c)?;
    let mut q = c.prepare_cached("SELECT EXISTS(SELECT 1 FROM file WHERE root_id=? AND rel_path=?)")?;
    let mut n = 0;
    for f in files {
        let s = f.to_string_lossy();
        let at: Vec<(i64, String)> = roots.iter().filter_map(|r| Some((r.id, rel_in(&r.path, &s)?))).collect();
        let mut seen = at.is_empty();
        for (id, rel) in &at {
            seen = seen || q.query_row(params![id, rel], |r| r.get::<_, bool>(0))?;
        }
        n += usize::from(!seen);
    }
    Ok(n)
}

/// Neue/geaenderte Dateien (add) eintragen und verschwundene (del) austragen – sofort, auch waehrend ein ganzer Lauf
/// arbeitet (der haelt dafuer kurz an). Geloescht wird nur, was es wirklich nicht mehr gibt.
pub fn quick(db: &Db, add: &[PathBuf], del: &[PathBuf]) -> Result<Quick> {
    hold(3000);
    let r = quick_(db, add, del);
    hold(0);
    r
}

fn quick_(db: &Db, add: &[PathBuf], del: &[PathBuf]) -> Result<Quick> {
    let mut q = Quick::default();
    let mut c = db.conn()?;
    let roots = crate::library::roots(&c)?;
    let cfg = DateCfg::from_settings(&db::settings_all(&c)?);
    let excl = crate::unpair::excluded(&c)?;
    let shows: Vec<String> = crate::nas::shares(&c)?.into_iter().filter(|s| s.show).map(|s| s.path).collect();
    let st = Stats { added: AtomicU64::new(0), changed: AtomicU64::new(0), refreshed: AtomicU64::new(0), errors: AtomicU64::new(0), err_file: Default::default() };
    let mut gone: Vec<&PathBuf> = del.iter().collect();
    for p in add {
        let s = p.to_string_lossy().to_string();
        let md = match std::fs::metadata(p) {
            Ok(m) => m,
            Err(_) => {
                gone.push(p);
                continue;
            }
        };
        if md.is_dir() {
            // nur Ordner, die walk auch durchgehen wuerde (nicht .thumbnails, _fotos …)
            let inside = roots.iter().any(|r| rel_in(&r.path, &s).is_some_and(|rel| !rel.split('/').any(skip_dir)));
            if inside && !excl.iter().any(|x| crate::library::path_inside(&s, x)) {
                q.dirs.push(s);
            }
            continue;
        }
        for (root, rel) in places(&roots, &excl, &shows, &s) {
            let name = rel.rsplit('/').next().unwrap_or(&rel).to_string();
            let ext = name.rsplit_once('.').map(|(_, x)| x.to_lowercase()).unwrap_or_default();
            let e = Entry { rel: rel.clone(), abs: p.clone(), name, ext, size: md.len(), mtime: mtime_ms(&md) };
            let prev: Option<Existing> = c
                .query_row("SELECT id, asset_id, size, mtime FROM file WHERE root_id=? AND rel_path=?", params![root.id, rel], |r| {
                    Ok(Existing { id: r.get(0)?, asset_id: r.get(1)?, size: r.get::<_, i64>(2)? as u64, mtime: r.get(3)? })
                })
                .optional()?;
            // schon so eingetragen (z. B. der ganze Lauf war schneller): nichts zu tun
            if let Some(o) = &prev {
                let ver: i64 = c.query_row("SELECT meta_ver FROM asset WHERE id=?", [o.asset_id], |r| r.get(0)).unwrap_or(0);
                if o.size == e.size && o.mtime == e.mtime && ver >= META_VER {
                    continue;
                }
            }
            let read = crate::hash::quick_hash(&e.abs).map_err(anyhow::Error::from).map(|(h, _)| {
                let m = if crate::docs::is_doc_ext(&e.ext) { Meta::default() } else { meta::read(&e.abs, meta::is_video_ext(&e.ext)) };
                (h, m)
            });
            let mut old = HashMap::new();
            if let Some(o) = prev {
                old.insert(rel.clone(), o);
            }
            write_batch(&mut c, root, vec![(e, read)], &old, &cfg, &st)?;
            if let Some((fid, aid)) = c.query_row("SELECT id, asset_id FROM file WHERE root_id=? AND rel_path=?", params![root.id, rel], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))).optional()? {
                QUICK_FILES.lock().unwrap_or_else(|e| e.into_inner()).push((fid, db::now_ms()));
                if !q.ids.contains(&aid) {
                    q.ids.push(aid);
                }
            }
        }
    }
    // Austragen: Datei bzw. Ordner gibt es nicht mehr; „Platz schaffen“ (offload) bleibt in der Galerie
    for p in gone {
        if p.exists() {
            continue;
        }
        let s = p.to_string_lossy().to_string();
        for r in &roots {
            let Some(rel) = rel_in(&r.path, &s) else { continue };
            let rows: Vec<(i64, String)> = c
                .prepare(
                    "SELECT f.id, f.rel_path FROM file f WHERE f.root_id=?1 AND (f.rel_path=?2 OR f.rel_path LIKE ?3 ESCAPE '\\')
                       AND NOT EXISTS(SELECT 1 FROM offload o JOIN asset a ON a.id=o.asset_id WHERE o.asset_id=f.asset_id AND o.hash=a.hash)",
                )?
                .query_map(params![r.id, rel, format!("{}/%", rel.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))], |x| Ok((x.get(0)?, x.get(1)?)))?
                .collect::<Result<_, _>>()?;
            for (id, rp) in rows {
                if abs_path(&r.path, &rp).exists() {
                    continue;
                }
                c.execute("DELETE FROM file WHERE id=?", [id])?;
                q.removed += 1;
            }
        }
    }
    q.added = st.added.load(Ordering::Relaxed);
    q.changed = st.changed.load(Ordering::Relaxed) + st.refreshed.load(Ordering::Relaxed);
    if q.added > 0 {
        let _ = crate::share::refresh_area(&c);
    }
    // Namen, Favoriten, Alben … anderer Geraete, die vor dem Foto da waren
    if !q.ids.is_empty() {
        if let Err(e) = crate::sync::catch_up(&mut c, &q.ids) {
            crate::uflog!("einlesen", "Angaben nachholen (schnell): {e}");
        }
    }
    // bewegte Fotos gleich erkennen (abspielbar, sobald das Foto im Raster steht); Live-Photo-Paare neu
    if !q.ids.is_empty() || q.removed > 0 {
        if let Err(e) = crate::motion::scan_assets(&c, &q.ids) {
            crate::uflog!("einlesen", "bewegte Fotos (schnell): {e}");
        }
    }
    Ok(q)
}

/// Daten neu bestimmen (nach Aenderung der Datums-Einstellungen), ohne die Dateien neu zu lesen
pub fn recompute_dates(db: &Db) -> Result<usize> {
    let mut c = db.conn()?;
    let cfg = DateCfg::from_settings(&db::settings_all(&c)?);
    #[allow(clippy::type_complexity)]
    let rows: Vec<(i64, String, String, Option<i64>, i64, Option<i64>, bool, Option<i64>)> = {
        let mut s = c.prepare(
            "SELECT a.id, a.kind, a.name, a.meta_date, a.mtime, a.date_fix, a.area='documents', d.doc_date FROM asset a LEFT JOIN doc d ON d.asset_id=a.id",
        )?;
        let r = s
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    r.get(3)?,
                    r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            })?
            .collect::<Result<_, _>>()?;
        r
    };
    let tx = c.transaction()?;
    for (id, kind, name, md, mt, fix, docs, content) in &rows {
        let base = if *docs { crate::docs::resolve_doc_date(kind, name, *md, *content, *mt, &cfg) } else { dates::resolve(kind == "video", name, *md, *mt, &cfg) };
        let r = crate::edit::with_fix(base, *fix);
        tx.execute("UPDATE asset SET taken_at=?2, day=?3, date_src=?4 WHERE id=?1", params![id, r.ms, dates::day_of(r.ms), r.src])?;
    }
    tx.commit()?;
    Ok(rows.len())
}
