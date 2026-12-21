// 0.4 Dateien (Dateimanager fuer PC, Server und – ueber die Unforget-Verbindung – das Handy): Speicherorte,
// auflisten, Ordner anlegen, umbenennen, kopieren, verschieben, Papierkorb. Eine Schnittstelle fuer Browser,
// Windows-App und Handy; jede Aktion wird gegen die Rechte geprueft:
//   - am Server mit Konten: der Sichtbereich des Kontos (nas.rs: lesen bzw. lesen+schreiben je Freigabe)
//   - sonst (PC, Handy, Server mit einem Konto und ohne Freigaben): nur innerhalb der Bibliotheksordner und des
//     Sicherungsordners – nie das ganze Dateisystem
// Pfade werden aufgeloest (keine „..“, Verknuepfungen zeigen nicht hinaus). Nichts wird ueberschrieben: belegte
// Namen bekommen _2, _3 … Kopien und Verschiebungen ueber Laufwerke werden geprueft (fsops::copy_verified).
//
// Papierkorb (E4): je Freigabe bzw. Bibliotheksordner ein Ordner .unforget-papierkorb (derselbe wie Sambas
// recycle und der Fotos-Papierkorb), Ordnerstruktur bleibt. Geloescht-Zeit = Zugriffszeit der Datei (Samba
// recycle:touch macht es genauso). Nach 30 Tagen leert purge_old ihn.
use crate::fsops;
use crate::library::norm_path;
use crate::nas;
use crate::trash::{DIR, DIR_EN};
use anyhow::{anyhow, bail, Result};
use rusqlite::Connection;
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const KEEP_DAYS: u64 = 30;

#[derive(Serialize, Debug, Clone)]
pub struct Place {
    /// share | root | target
    pub kind: String,
    pub name: String,
    pub path: String,
    /// 1 lesen, 2 lesen+schreiben
    pub level: u8,
    /// freier/gesamter Platz des Laufwerks (Bytes); None = unbekannt
    pub free: Option<u64>,
    pub total: Option<u64>,
}

#[derive(Serialize, Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub dir: bool,
    pub size: u64,
    /// Aenderungsdatum (ms)
    pub mtime: i64,
    /// Kategorie: doc | image | video | audio | archive | apk | other (Ordner: dir)
    pub cat: String,
    /// eingelesenes Foto/Dokument (Vorschaubild /uf/thumb/<asset>), nur wenn sichtbar
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset: Option<i64>,
}

#[derive(Serialize, Debug, Clone)]
pub struct TrashEntry {
    pub name: String,
    /// Pfad im Papierkorb
    pub path: String,
    /// alter Ort
    pub orig: String,
    pub dir: bool,
    pub size: u64,
    /// geloescht am (ms)
    pub deleted: i64,
    /// 1.2.7 geloescht von (Konto bzw. Samba-Benutzer, aus dem Protokoll)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

#[derive(Serialize, Debug, Default)]
pub struct Outcome {
    pub done: usize,
    pub failed: Vec<String>,
    /// neue Pfade (kopiert/verschoben/wiederhergestellt)
    pub paths: Vec<String>,
}

/// Kategorie nach Endung (wie Google Files)
pub fn category(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "xls" | "xlsx" | "ods" | "csv" | "ppt" | "pptx" | "odp" | "epub" => "doc",
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" | "avif" | "bmp" | "tif" | "tiff" | "dng" | "cr2" | "nef" | "arw" | "svg" => "image",
        "mp4" | "mov" | "m4v" | "mkv" | "avi" | "webm" | "3gp" | "mts" => "video",
        "mp3" | "m4a" | "aac" | "wav" | "flac" | "ogg" | "opus" | "wma" | "amr" => "audio",
        "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" => "archive",
        "apk" | "apks" | "xapk" => "apk",
        _ => "other",
    }
}

fn ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn is_trash_name(n: &str) -> bool {
    n == DIR || n == DIR_EN
}

/// versteckt in der Liste: Papierkorb, halbe Kopien, Unforget-Hilfsdateien
/// fuer Netzlaufwerke (uf-app netdrive.rs): dieselben Namen auslassen wie hier
pub fn hidden_name(n: &str) -> bool {
    hidden(n)
}

fn hidden(n: &str) -> bool {
    is_trash_name(n) || n.ends_with(".uf-part") || n.starts_with(".unforget")
}

/// Name fuer Anlegen/Umbenennen: keine Trenner, nicht leer, nicht . / .., keine Steuerzeichen, hoechstens 200
pub fn valid_name(name: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() || n == "." || n == ".." || n.chars().count() > 200 {
        bail!("Ungültiger Name.");
    }
    if n.chars().any(|c| c == '/' || c == '\\' || c.is_control() || (cfg!(windows) && matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|'))) {
        bail!("Dieses Zeichen ist in Namen nicht erlaubt.");
    }
    if hidden(n) {
        bail!("Dieser Name ist für Unforget reserviert.");
    }
    Ok(n.to_string())
}

/// Speicherorte, die das Konto bzw. dieses Geraet sieht
pub fn places(c: &Connection) -> Result<Vec<Place>> {
    places_inner(c, true)
}

/// space = Speicheranzeige (frei/gesamt) je Ort ermitteln – nur für die Anzeige nötig, nicht für Rechteprüfungen
fn places_inner(c: &Connection, space: bool) -> Result<Vec<Place>> {
    let mut out = vec![];
    let scope = nas::current();
    // Handy (0.4): der eigene Speicher – lesbar nur mit „Zugriff auf alle Dateien“ (sonst fehlt der Eintrag)
    if cfg!(target_os = "android") && scope.is_none() {
        let d = "/storage/emulated/0";
        if fs::read_dir(d).is_ok() {
            out.push(Place { kind: "device".into(), name: "Handy".into(), path: d.into(), level: nas::WRITE, free: None, total: None });
        }
    }
    if let Some(s) = &scope {
        for (sh, l) in &s.mine {
            out.push(Place { kind: "share".into(), name: sh.name.clone(), path: sh.path.clone(), level: *l, free: None, total: None });
        }
    }
    // Bibliotheksordner und Sicherungsordner: ohne Scope immer, mit Scope nur fuer Verwalter (ausserhalb der Freigaben)
    if scope.as_ref().map(|s| s.admin).unwrap_or(true) {
        let mut roots: Vec<(String, String)> = crate::library::roots(c)?.into_iter().map(|r| ("root".to_string(), r.path)).collect();
        if let Some(t) = crate::syncwire::sync_target(c)? {
            roots.push(("target".into(), t.to_string_lossy().to_string()));
        }
        for (kind, p) in roots {
            let np = norm_path(&p);
            // schon als Freigabe oder innerhalb eines anderen Ortes: nicht doppelt
            if out.iter().any(|o| {
                let q = norm_path(&o.path);
                np == q || (np.len() > q.len() && np.starts_with(&q) && np.as_bytes()[q.len()] == b'/')
            }) {
                continue;
            }
            // liegt in einer Freigabe ohne Recht (z. B. eigene Freigabe eines Mitglieds, E1): nicht anbieten
            if scope.as_ref().is_some_and(|s| !s.sees(&p, false)) {
                continue;
            }
            let name = Path::new(&p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.clone());
            out.push(Place { kind, name, path: p, level: nas::WRITE, free: None, total: None });
        }
    }
    for p in out.iter_mut().filter(|_| space) {
        if let Some((free, total)) = crate::platform::disk_space(Path::new(&p.path)) {
            p.free = Some(free);
            p.total = Some(total);
        }
    }
    Ok(out)
}

/// Pfad pruefen: absolut, ohne „..“, aufgeloest innerhalb eines erlaubten Ortes; write = Schreibrecht noetig.
/// Liefert den aufgeloesten Pfad und den Ort.
pub fn allow(c: &Connection, path: &str, write: bool) -> Result<(PathBuf, Place)> {
    allow_in(&Bases::load(c)?, path, write)
}

/// Orte mit schon aufgelöstem Pfad – für viele Dateien auf einmal einmal laden (1.0 M20: vorher je Datei places()
/// samt Speicheranzeige und canonicalize je Ort, am Handy über FUSE teuer)
pub struct Bases(Vec<(Place, String)>);
impl Bases {
    pub fn load(c: &Connection) -> Result<Self> {
        Ok(Bases(
            places_inner(c, false)?
                .into_iter()
                .map(|pl| {
                    let base = fs::canonicalize(&pl.path).map(|b| plain(&b)).unwrap_or_else(|_| pl.path.clone());
                    (pl, norm_path(&base))
                })
                .collect(),
        ))
    }
}

/// Pfad kanonisch: der laengste vorhandene Teil aufgeloest, die fehlenden Ebenen unveraendert angehaengt
fn canon_existing(p: &Path) -> Result<PathBuf> {
    let mut rest = Vec::new();
    let mut cur = p;
    loop {
        if let Ok(r) = fs::canonicalize(cur) {
            return Ok(rest.iter().rev().fold(r, |acc: PathBuf, n: &&std::ffi::OsStr| acc.join(n)));
        }
        rest.push(cur.file_name().ok_or_else(|| anyhow!("Ordner nicht gefunden."))?);
        cur = cur.parent().ok_or_else(|| anyhow!("Ordner nicht gefunden."))?;
    }
}

pub fn allow_in(bases: &Bases, path: &str, write: bool) -> Result<(PathBuf, Place)> {
    let p = Path::new(path.trim());
    if !p.is_absolute() || p.components().any(|x| matches!(x, Component::ParentDir)) {
        bail!("Ungültiger Pfad.");
    }
    // vorhandenes aufloesen (Verknuepfungen), sonst den naechsten vorhandenen Elternordner – der Rest wird angehaengt
    // (1.2.6 A4: ein Ziel wie …/Handys/<Handy>/Download, von dem noch mehrere Ebenen fehlen, galt sonst als verboten)
    let real = canon_existing(p)?;
    let real_s = plain(&real);
    let nr = norm_path(&real_s);
    for (pl, nb) in &bases.0 {
        let nb = nb.as_str();
        let inside = nr == nb || (nr.len() > nb.len() && nr.starts_with(nb) && nr.as_bytes()[nb.len()] == b'/');
        if !inside {
            continue;
        }
        // mit Scope: die speziellste Freigabe entscheidet (ein Unterordner kann eine eigene Freigabe ohne Recht sein)
        if let Some(s) = nas::current() {
            let ok = if write { s.writes(&real_s) } else { s.sees(&real_s, false) };
            if !ok {
                bail!("Kein Zugriff.");
            }
        } else if write && pl.level < nas::WRITE {
            bail!("Kein Schreibrecht.");
        }
        return Ok((real, pl.clone()));
    }
    bail!("Kein Zugriff.")
}

/// 1.2.6 Server: beschreibbare Freigaben des angemeldeten Kontos (auch Verwalter) – die einzigen Orte für
/// Ordnerwahl und Sicherungsziele am Server (nie „/“, Datenordner oder Bibliotheksordner außerhalb)
pub fn write_shares() -> Vec<Place> {
    server_shares(true)
}

/// 1.2.6 Server: Freigaben des Kontos (write = nur mit Schreibrecht)
pub fn server_shares(write: bool) -> Vec<Place> {
    let Some(s) = nas::current() else { return vec![] };
    s.mine
        .iter()
        .filter(|(_, l)| !write || *l >= nas::WRITE)
        .map(|(sh, l)| Place { kind: "share".into(), name: sh.name.clone(), path: sh.path.clone(), level: *l, free: None, total: None })
        .collect()
}

/// 1.2.6 Server: Pfad muss in einer beschreibbaren Freigabe liegen (siehe write_shares); ohne Anmeldung (PC/Handy) wie bisher frei
pub fn allow_share_write(path: &str) -> Result<Option<(PathBuf, Place)>> {
    allow_share(path, true)
}

/// 1.2.6 Server: Pfad muss in einer Freigabe des Kontos liegen (write = mit Schreibrecht); auch Verwalter
pub fn allow_share(path: &str, write: bool) -> Result<Option<(PathBuf, Place)>> {
    if nas::current().is_none() {
        return Ok(None);
    }
    let bases = Bases(
        server_shares(write)
            .into_iter()
            .map(|pl| {
                let base = fs::canonicalize(&pl.path).map(|b| plain(&b)).unwrap_or_else(|_| pl.path.clone());
                (pl, norm_path(&base))
            })
            .collect(),
    );
    allow_in(&bases, path, write).map(Some).map_err(|_| anyhow!(if write { "Nur Ordner in Freigaben mit Schreibrecht." } else { "Kein Zugriff." }))
}

/// Windows: canonicalize liefert \\?\C:\… – fuer Vergleiche und Anzeige ohne Praefix
pub fn plain(p: &Path) -> String {
    let s = p.to_string_lossy().to_string();
    s.strip_prefix(r"\\?\UNC\").map(|r| format!(r"\\{r}")).or_else(|| s.strip_prefix(r"\\?\").map(str::to_string)).unwrap_or(s)
}

/// Eintrag aus dem Verzeichnis-Lesen: die Angaben kommen (unter Windows) gleich aus der Ordnerliste – kein eigener
/// Dateizugriff je Datei, wichtig fuer grosse Ordner auf Netzlaufwerken. shown = Ordner in der angefragten
/// Schreibweise (nicht aufgeloest: Laufwerksbuchstaben und Verknuepfungen bleiben, sonst passen die Pfade nicht
/// mehr zum Speicherort)
fn entry(e: &fs::DirEntry, shown: &Path) -> Option<Entry> {
    let ft = e.file_type().ok()?;
    let md = if ft.is_symlink() { fs::metadata(e.path()).ok()? } else { e.metadata().ok()? };
    let name = e.file_name().to_string_lossy().to_string();
    let dir = md.is_dir();
    Some(Entry {
        cat: if dir { "dir".into() } else { category(&name).into() },
        path: plain(&shown.join(&name)),
        name,
        dir,
        size: if dir { 0 } else { md.len() },
        mtime: md.modified().map(ms).unwrap_or(0),
        asset: None,
    })
}

/// Eingelesene Fotos/Dokumente in diesem Ordner: Dateiname -> Nummer (fuer Vorschaubilder)
fn assets_in(c: &Connection, dir: &Path) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    let d = PathBuf::from(plain(dir));
    let Ok(roots) = crate::library::roots(c) else { return out };
    for r in roots {
        let rp = PathBuf::from(fs::canonicalize(&r.path).map(|x| plain(&x)).unwrap_or(r.path.clone()));
        // relativer Ordner in der Schreibweise der Datenbank (wie beim Einlesen, mit „/“)
        let Ok(rel) = d.strip_prefix(&rp) else { continue };
        let rel = rel.to_string_lossy().replace('\\', "/");
        let rows: Vec<(String, i64)> = c
            .prepare("SELECT rel_path, asset_id FROM file WHERE root_id=? AND dir=?")
            .and_then(|mut s| s.query_map(rusqlite::params![r.id, rel], |x| Ok((x.get(0)?, x.get(1)?)))?.collect())
            .unwrap_or_default();
        for (rp, a) in rows {
            let name = rp.rsplit('/').next().unwrap_or(&rp).to_string();
            out.insert(if cfg!(windows) { name.to_lowercase() } else { name }, a);
        }
    }
    out
}

/// Ordnerinhalt (Ordner zuerst, dann nach Name)
pub fn list(c: &Connection, path: &str) -> Result<Vec<Entry>> {
    let (dir, _) = allow(c, path, false)?;
    let shown = Path::new(path.trim());
    let scope = nas::current();
    let mut v: Vec<Entry> = fs::read_dir(&dir)
        .map_err(|e| anyhow!("Ordner nicht lesbar: {e}"))?
        .filter_map(|e| e.ok())
        .filter(|e| !hidden(&e.file_name().to_string_lossy()))
        .filter_map(|e| entry(&e, shown))
        // Unterordner, die eine eigene Freigabe ohne Recht sind, nicht zeigen
        .filter(|e| scope.as_ref().map(|s| s.sees(&e.path, false)).unwrap_or(true))
        .collect();
    // Vorschaubilder: eingelesene Fotos/Dokumente (am Server nur, wenn das Konto sie in Fotos sehen darf)
    let assets = assets_in(c, &dir);
    let vis = match &scope {
        Some(s) => Some(s.visible_ids(c)?),
        None => None,
    };
    for e in &mut v {
        if !e.dir {
            let key = if cfg!(windows) { e.name.to_lowercase() } else { e.name.clone() };
            e.asset = assets.get(&key).copied().filter(|a| vis.as_ref().map(|v| v.contains(a)).unwrap_or(true));
        }
    }
    v.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(v)
}

/// Zuletzt gelesene Ordner (je Konto) fuer das seitenweise Laden: die erste Seite liest den Ordner, die weiteren
/// kommen aus dem Speicher (10 s gueltig)
type PageKey = (Option<i64>, String);
static PAGES: std::sync::Mutex<Vec<(PageKey, std::time::Instant, std::sync::Arc<Vec<Entry>>)>> = std::sync::Mutex::new(Vec::new());

/// Ordnerinhalt seitenweise (grosse Ordner sofort zeigen, Rest nachladen): (Eintraege ab offset, Gesamtzahl).
/// offset 0 liest den Ordner immer neu.
pub fn page(c: &Connection, path: &str, offset: usize, limit: usize) -> Result<(Vec<Entry>, usize)> {
    let key: PageKey = (nas::current().map(|s| s.account), norm_path(path.trim()));
    let cached = if offset == 0 {
        None
    } else {
        // Rechte trotzdem pruefen (kein Umweg ueber den Speicher)
        allow(c, path, false)?;
        PAGES.lock().unwrap().iter().find(|(k, t, _)| k == &key && t.elapsed() < Duration::from_secs(10)).map(|x| x.2.clone())
    };
    let all = match cached {
        Some(a) => a,
        None => {
            let a = std::sync::Arc::new(list(c, path)?);
            let mut g = PAGES.lock().unwrap();
            g.retain(|(k, t, _)| k != &key && t.elapsed() < Duration::from_secs(10));
            g.push((key, std::time::Instant::now(), a.clone()));
            if g.len() > 8 {
                g.remove(0);
            }
            a
        }
    };
    let total = all.len();
    Ok((all.iter().skip(offset).take(limit.max(1)).cloned().collect(), total))
}

/// Vorschaubild fuer eine beliebige Bild- oder Videodatei in einem erlaubten Ort (auch nicht eingelesene, z. B.
/// Downloads am Handy). Im Cache unter Pfad + Groesse + Zeit, damit eine geaenderte Datei ein neues Bild bekommt.
pub fn file_thumb(c: &Connection, cache: &crate::thumbs::Cache, path: &str) -> Result<PathBuf> {
    let (real, _) = allow(c, path, false)?;
    let md = fs::metadata(&real)?;
    let fname = real.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let cat = category(&fname);
    if md.is_dir() || !(cat == "image" || cat == "video" || fname.ends_with(".pdf")) {
        bail!("Kein Vorschaubild.");
    }
    // eingelesenes Foto mit fertigem Vorschaubild der Bibliothek: das nehmen (nicht doppelt rechnen)
    if let (Some(dir), Some(n)) = (real.parent(), real.file_name()) {
        let key = n.to_string_lossy();
        let key = if cfg!(windows) { key.to_lowercase() } else { key.to_string() };
        if let Some(id) = assets_in(c, dir).get(&key) {
            if let Ok(h) = c.query_row("SELECT hash FROM asset WHERE id=?", [id], |r| r.get::<_, String>(0)) {
                let t = cache.thumb_path(&h);
                if t.is_file() {
                    return Ok(t);
                }
            }
        }
    }
    path_thumb(cache, &real, &md)
}

/// Vorschaubild einer Datei ohne Rechtepruefung (Aufrufer hat sie geprueft bzw. der Nutzer hat sie selbst geoeffnet)
pub fn path_thumb(cache: &crate::thumbs::Cache, real: &Path, md: &fs::Metadata) -> Result<PathBuf> {
    let fname = real.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let pdf = fname.ends_with(".pdf");
    use sha2::Digest;
    let key = format!("{}|{}|{}", plain(real), md.len(), md.modified().map(ms).unwrap_or(0));
    let h = sha2::Sha256::digest(key.as_bytes());
    let name: String = h.iter().take(16).map(|b| format!("{b:02x}")).collect();
    let dst = cache.thumb_path(&format!("f{name}"));
    if !dst.exists() {
        if pdf {
            pdf_thumb(real, &dst)?;
        } else {
            crate::thumbs::make_thumb(real, category(&fname) == "video", &dst, crate::thumbs::Engine::Auto)?;
        }
    }
    Ok(dst)
}

/// Foto der Bibliothek zu einem Pfad (z. B. „Öffnen mit“ auf ein eingelesenes Foto)
pub fn asset_at(c: &Connection, p: &Path) -> Option<i64> {
    let (dir, n) = (p.parent()?, p.file_name()?.to_string_lossy());
    let key = if cfg!(windows) { n.to_lowercase() } else { n.to_string() };
    assets_in(c, dir).get(&key).copied()
}

/// Vorschaubild einer PDF: die erste Seite
pub fn pdf_thumb(src: &Path, dst: &Path) -> Result<()> {
    let (_, img) = crate::docs::render_pages(src, &[0], 480)?.into_iter().next().ok_or_else(|| anyhow!("Seite fehlt"))?;
    crate::thumbs::thumb_from_image(&img?, dst)
}

// ---------- Speicher: wofuer der Platz verwendet wird ----------
#[derive(Serialize, serde::Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Usage {
    pub photos: u64,
    pub videos: u64,
    pub whatsapp: u64,
    pub downloads: u64,
    pub docs: u64,
    pub other: u64,
    pub files: u64,
    /// Laufwerk gesamt/frei (Rest = Apps, System, andere Ordner)
    pub total: Option<u64>,
    pub free: Option<u64>,
    /// berechnet am (ms)
    pub at: i64,
}

/// Ordner durchgehen und den Platz aufteilen: WhatsApp (Pfad) und Downloads (oberster Ordner Download/Downloads)
/// gehen vor der Dateiart; sonst Fotos, Videos, Dokumente, Sonstiges. Verknuepfungen werden nicht verfolgt.
pub fn usage_of(root: &Path, stop: &std::sync::atomic::AtomicBool) -> Usage {
    let mut u = Usage::default();
    let mut todo = vec![(root.to_path_buf(), 0u8)];
    // 0 = normal, 1 = in WhatsApp, 2 = in Downloads
    while let Some((d, mark)) = todo.pop() {
        if stop.load(std::sync::atomic::Ordering::Relaxed) || u.files > 2_000_000 {
            break;
        }
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().to_string();
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                let l = name.to_lowercase();
                let m = if mark != 0 {
                    mark
                } else if l == "whatsapp" || l == "com.whatsapp" || l.starts_with("whatsapp ") {
                    1
                } else if d == root && (l == "download" || l == "downloads") {
                    2
                } else {
                    0
                };
                todo.push((e.path(), m));
                continue;
            }
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            u.files += 1;
            let slot = match (mark, category(&name)) {
                (1, _) => &mut u.whatsapp,
                (2, _) => &mut u.downloads,
                (_, "image") => &mut u.photos,
                (_, "video") => &mut u.videos,
                (_, "doc") => &mut u.docs,
                _ => &mut u.other,
            };
            *slot += size;
        }
    }
    if let Some((free, total)) = crate::platform::disk_space(root) {
        u.free = Some(free);
        u.total = Some(total);
    }
    u.at = ms(SystemTime::now());
    u
}

struct UsageSlot {
    at: std::time::Instant,
    usage: Option<Usage>,
    busy: bool,
}
static USAGE: std::sync::Mutex<Option<HashMap<String, UsageSlot>>> = std::sync::Mutex::new(None);

/// Aufteilung eines Speicherorts aus dem Speicher (hoechstens 10 Minuten alt); fehlt sie oder ist sie alt, wird sie
/// im Hintergrund neu berechnet. Liefert (letzte Aufteilung, wird gerade berechnet).
pub fn usage_cached(path: &Path) -> (Option<Usage>, bool) {
    let key = norm_path(&plain(path));
    let mut g = USAGE.lock().unwrap();
    let map = g.get_or_insert_with(HashMap::new);
    let slot = map.entry(key.clone()).or_insert(UsageSlot { at: std::time::Instant::now(), usage: None, busy: false });
    let stale = slot.usage.is_none() || slot.at.elapsed() > Duration::from_secs(600);
    if stale && !slot.busy {
        slot.busy = true;
        let p = path.to_path_buf();
        std::thread::Builder::new()
            .name("uf-usage".into())
            .spawn(move || {
                let u = usage_of(&p, &std::sync::atomic::AtomicBool::new(false));
                let mut g = USAGE.lock().unwrap();
                if let Some(s) = g.get_or_insert_with(HashMap::new).get_mut(&key) {
                    s.usage = Some(u);
                    s.busy = false;
                    s.at = std::time::Instant::now();
                }
            })
            .ok();
    }
    (slot.usage.clone(), slot.busy)
}

/// nach grossen Aenderungen (Platz geschaffen): beim naechsten Mal neu berechnen
pub fn forget_usage(path: &Path) {
    if let Some(m) = USAGE.lock().unwrap().as_mut() {
        let key = norm_path(&plain(path));
        if m.get(&key).is_some_and(|s| !s.busy) {
            m.remove(&key);
        }
    }
}

/// Aufteilung fuer einen Speicherort (Rechte wie beim Lesen)
pub fn usage(c: &Connection, path: &str) -> Result<(Option<Usage>, bool)> {
    let (real, _) = allow(c, path, false)?;
    Ok(usage_cached(&real))
}

/// Neuer Ordner im Ordner `path`
pub fn mkdir(c: &Connection, path: &str, name: &str) -> Result<String> {
    let name = valid_name(name)?;
    let (dir, _) = allow(c, path, true)?;
    let target = dir.join(&name);
    allow(c, &target.to_string_lossy(), true)?;
    if target.exists() {
        bail!("Den Namen gibt es hier schon.");
    }
    fs::create_dir(&target)?;
    Ok(plain(&target))
}

/// Umbenennen (Datei oder Ordner, im selben Ordner)
pub fn rename(c: &Connection, path: &str, name: &str) -> Result<String> {
    let name = valid_name(name)?;
    let (src, pl) = allow(c, path, true)?;
    if norm_path(&plain(&src)) == norm_path(&fs::canonicalize(&pl.path).map(|b| plain(&b)).unwrap_or(pl.path.clone())) {
        bail!("Einen Speicherort selbst umbenennen geht hier nicht.");
    }
    let dst = src.parent().ok_or_else(|| anyhow!("Ungültiger Pfad."))?.join(&name);
    allow(c, &dst.to_string_lossy(), true)?;
    if dst.exists() && !fsops::same_file(&src, &dst) {
        bail!("Den Namen gibt es hier schon.");
    }
    // nur Gross-/Kleinschreibung (Windows): ueber einen Zwischennamen
    if dst.exists() {
        let tmp = src.with_file_name(format!(".uf-umbenennen-{}", std::process::id()));
        fs::rename(&src, &tmp)?;
        fs::rename(&tmp, &dst)?;
    } else {
        fsops::rename_noreplace(&src, &dst).or_else(|_| if src.is_dir() { fs::rename(&src, &dst) } else { Err(std::io::Error::other("Umbenennen")) })?;
    }
    crate::audit::note(c, "ren", &src, Some(&dst));
    Ok(plain(&dst))
}

/// freier Name im Zielordner: name, name_2 …
fn free_in(dir: &Path, name: &str) -> PathBuf {
    let (base, ext) = match name.rsplit_once('.') {
        Some((b, e)) if !b.is_empty() => (b.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    for n in 1..100000 {
        let cand = if n == 1 { dir.join(name) } else { dir.join(format!("{base}_{n}{ext}")) };
        if !cand.exists() {
            return cand;
        }
    }
    dir.join(format!("{base}_{}{ext}", ms(SystemTime::now())))
}

/// Hochladen: freier Zielpfad im Ordner dir (Schreibrecht geprueft). Geschrieben wird in „<ziel>.uf-part“, danach
/// mit finish_upload umbenannt.
pub fn upload_target(c: &Connection, dir: &str, name: &str) -> Result<PathBuf> {
    let name = valid_name(name)?;
    let (d, _) = allow(c, dir, true)?;
    if !d.is_dir() {
        bail!("Ziel ist kein Ordner.");
    }
    Ok(free_in(&d, &name))
}

/// Unterordner sub („a/b/c“) im Ordner dir anlegen (Schreibrecht in dir, jeder Teil ein gueltiger Name); Antwort: Pfad
pub fn ensure_sub(c: &Connection, dir: &str, sub: &str) -> Result<String> {
    let (mut d, _) = allow(c, dir, true)?;
    for part in sub.split(['/', '\\']).filter(|x| !x.is_empty()) {
        d = d.join(valid_name(part)?);
    }
    fs::create_dir_all(&d)?;
    Ok(plain(&d))
}

pub fn part_of(target: &Path) -> PathBuf {
    PathBuf::from(format!("{}.uf-part", target.display()))
}

/// fertig hochgeladen: „.uf-part“ unter den endgueltigen Namen (nie ueberschreiben – sonst den naechsten freien)
pub fn finish_upload(target: &Path) -> Result<String> {
    let part = part_of(target);
    let dst = if target.exists() { free_in(target.parent().unwrap(), &target.file_name().unwrap().to_string_lossy()) } else { target.to_path_buf() };
    fsops::rename_noreplace(&part, &dst)?;
    Ok(plain(&dst))
}

/// Hochladen in Stuecken (Handy -> PC/Server ueber die Abgleich-Verbindung, 0.4). offset 0 beginnt neu; ein Stueck,
/// das nicht ans Ende passt, wird abgelehnt (das Handy setzt am gemeldeten Stand fort). Beim letzten Stueck: Pruefsumme
/// (blake3, wenn angegeben) vergleichen, dann unter dem endgueltigen Namen ablegen. Antwort: (Stand, fertiger Pfad)
pub fn put_chunk(c: &Connection, dir: &str, name: &str, offset: u64, total: u64, hash: Option<&str>, bytes: &[u8]) -> Result<(u64, Option<String>)> {
    use std::io::{Seek, SeekFrom, Write};
    let target = upload_target(c, dir, name)?;
    let part = part_of(&target);
    let have = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if offset != 0 && offset != have {
        return Ok((have, None));
    }
    let mut f = fs::OpenOptions::new().create(true).write(true).truncate(offset == 0).open(&part)?;
    f.seek(SeekFrom::Start(offset))?;
    f.write_all(bytes)?;
    drop(f);
    let now = offset + bytes.len() as u64;
    if now < total {
        return Ok((now, None));
    }
    if now != total {
        let _ = fs::remove_file(&part);
        bail!("Größe stimmt nicht.");
    }
    if let Some(h) = hash.filter(|h| !h.is_empty()) {
        if crate::syncrules::hash_file(&part)? != h {
            let _ = fs::remove_file(&part);
            bail!("Prüfsumme stimmt nicht – bitte neu übertragen.");
        }
    }
    Ok((now, Some(finish_upload(&target)?)))
}

/// Stueck einer Datei lesen (PC/Server -> Handy). Antwort: (Groesse, Bytes)
pub fn read_chunk(c: &Connection, path: &str, offset: u64, max: usize) -> Result<(u64, Vec<u8>)> {
    use std::io::{Read, Seek, SeekFrom};
    let (p, _) = allow(c, path, false)?;
    if !p.is_file() {
        bail!("Keine Datei.");
    }
    let mut f = fs::File::open(&p)?;
    let total = f.metadata()?.len();
    f.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; max];
    let mut n = 0;
    while n < buf.len() {
        let k = f.read(&mut buf[n..])?;
        if k == 0 {
            break;
        }
        n += k;
    }
    buf.truncate(n);
    Ok((total, buf))
}

fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    if src.is_dir() {
        fs::create_dir_all(dst)?;
        for e in fs::read_dir(src)? {
            let e = e?;
            let n = e.file_name();
            if hidden(&n.to_string_lossy()) {
                continue;
            }
            copy_tree(&e.path(), &dst.join(&n))?;
        }
        Ok(())
    } else {
        fsops::copy_verified(src, dst).map(|_| ())
    }
}

/// Verschieben: auf demselben Laufwerk umbenennen, sonst kopieren, pruefen, dann das Original entfernen
fn move_tree(src: &Path, dst: &Path) -> Result<()> {
    if let Some(d) = dst.parent() {
        fs::create_dir_all(d)?;
    }
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    copy_tree(src, dst)?;
    if src.is_dir() {
        fs::remove_dir_all(src)?;
    } else {
        fs::remove_file(src)?;
    }
    Ok(())
}

/// Kopieren bzw. verschieben (mv) in den Ordner dest; nichts wird ueberschrieben
pub fn transfer(c: &Connection, paths: &[String], dest: &str, mv: bool) -> Result<Outcome> {
    let (dir, _) = allow(c, dest, true)?;
    if !dir.is_dir() {
        bail!("Ziel ist kein Ordner.");
    }
    let mut out = Outcome::default();
    for p in paths {
        let r = (|| -> Result<PathBuf> {
            let (src, pl) = allow(c, p, mv)?;
            if mv && norm_path(&plain(&src)) == norm_path(&fs::canonicalize(&pl.path).map(|b| plain(&b)).unwrap_or(pl.path.clone())) {
                bail!("Einen Speicherort selbst verschieben geht nicht.");
            }
            let name = src.file_name().ok_or_else(|| anyhow!("Ungültiger Pfad."))?.to_string_lossy().to_string();
            // nicht in sich selbst
            let (ns, nd) = (norm_path(&plain(&src)), norm_path(&plain(&dir)));
            if nd == ns || (nd.len() > ns.len() && nd.starts_with(&ns) && nd.as_bytes()[ns.len()] == b'/') {
                bail!("Ein Ordner lässt sich nicht in sich selbst kopieren.");
            }
            if mv && src.parent().map(|x| norm_path(&plain(x)) == nd).unwrap_or(false) {
                return Ok(src); // liegt schon dort
            }
            let dst = free_in(&dir, &name);
            if mv {
                move_tree(&src, &dst)?;
                crate::audit::note(c, "move", &src, Some(&dst));
            } else {
                copy_tree(&src, &dst)?
            }
            Ok(dst)
        })();
        match r {
            Ok(d) => {
                out.done += 1;
                out.paths.push(plain(&d));
            }
            Err(e) => out.failed.push(format!("{}: {e}", Path::new(p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())),
        }
    }
    Ok(out)
}

/// Papierkorb-Wurzel fuer einen Pfad: speziellste Freigabe, sonst der Ort (Bibliotheks-/Sicherungsordner)
fn trash_root(c: &Connection, real: &Path, pl: &Place) -> Result<PathBuf> {
    let base = match nas::share_containing(c, &plain(real))? {
        Some(sh) => PathBuf::from(sh.path),
        None => PathBuf::from(&pl.path),
    };
    let base = fs::canonicalize(&base).unwrap_or(base);
    let name = if base.join(DIR).exists() {
        DIR
    } else if base.join(DIR_EN).exists() || crate::db::lang_en(c) {
        DIR_EN
    } else {
        DIR
    };
    Ok(base.join(name))
}

/// Geloescht-Zeit setzen (Zugriffszeit = jetzt, wie Samba recycle:touch)
fn touch_deleted(p: &Path) {
    // Windows: Zeiten setzen braucht FILE_WRITE_ATTRIBUTES, Ordner oeffnen FILE_FLAG_BACKUP_SEMANTICS
    #[cfg(windows)]
    let f = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000).open(p)
    };
    #[cfg(not(windows))]
    let f = fs::File::open(p);
    match f.and_then(|f| f.set_times(fs::FileTimes::new().set_accessed(SystemTime::now()))) {
        Ok(()) => {}
        Err(e) => crate::uflog!("dateien", "Löschzeit nicht gesetzt: {e}"),
    }
}

/// In den Papierkorb (Ordnerstruktur bleibt, belegte Namen bekommen _2 …)
pub fn trash(c: &Connection, paths: &[String]) -> Result<Outcome> {
    trash_in(c, &Bases::load(c)?, paths)
}

/// wie trash, Orte schon geladen (viele Aufrufe hintereinander, z. B. „Platz schaffen“ je Datei)
pub fn trash_in(c: &Connection, bases: &Bases, paths: &[String]) -> Result<Outcome> {
    let mut out = Outcome::default();
    for p in paths {
        let r = (|| -> Result<PathBuf> {
            let (src, pl) = allow_in(bases, p, true)?;
            let root = trash_root(c, &src, &pl)?;
            let base = root.parent().ok_or_else(|| anyhow!("Ungültiger Pfad."))?;
            let rel = src.strip_prefix(base).map_err(|_| anyhow!("Ungültiger Pfad."))?;
            if rel.as_os_str().is_empty() {
                bail!("Einen Speicherort selbst löschen geht nicht.");
            }
            let dst_dir = root.join(rel).parent().map(Path::to_path_buf).unwrap_or(root.clone());
            fs::create_dir_all(&dst_dir)?;
            let dst = free_in(&dst_dir, &src.file_name().unwrap().to_string_lossy());
            move_tree(&src, &dst)?;
            touch_deleted(&dst);
            crate::audit::note(c, "del", &src, None);
            Ok(dst)
        })();
        match r {
            Ok(d) => {
                out.done += 1;
                out.paths.push(plain(&d));
            }
            Err(e) => out.failed.push(format!("{}: {e}", Path::new(p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())),
        }
    }
    Ok(out)
}

fn deleted_at(p: &Path) -> i64 {
    fs::metadata(p).and_then(|m| m.accessed().or_else(|_| m.modified())).map(ms).unwrap_or(0)
}

/// Inhalt der Papierkoerbe aller sichtbaren Orte (oberste Eintraege je geloeschtem Ordner bzw. Datei), ohne
/// „gelöscht von“ (1.2.7 H-b: Wiederherstellen/Leeren brauchen es nicht)
pub fn trash_list_plain(c: &Connection) -> Result<Vec<TrashEntry>> {
    let mut out = vec![];
    let mut seen = std::collections::HashSet::new();
    let mut roots: Vec<PathBuf> = vec![];
    for pl in places_inner(c, false)? {
        for name in [DIR, DIR_EN] {
            roots.push(Path::new(&pl.path).join(name));
        }
    }
    // Freigaben innerhalb eines Ortes haben eigene Papierkoerbe
    for sh in nas::shares(c)? {
        for name in [DIR, DIR_EN] {
            roots.push(Path::new(&sh.path).join(name));
        }
    }
    let scope = nas::current();
    for root in roots {
        let Ok(real_root) = fs::canonicalize(&root) else { continue };
        if !seen.insert(norm_path(&plain(&real_root))) {
            continue;
        }
        let base = real_root.parent().unwrap().to_path_buf();
        // Recht: am alten Ort schreiben duerfen
        if allow(c, &plain(&base.join("x")), true).is_err() {
            continue;
        }
        walk_trash(&real_root, &real_root, &base, &mut out, 0);
    }
    if let Some(s) = scope {
        out.retain(|e| s.writes(&e.orig));
    }
    // Was ueber Fotos geloescht wurde (Tabelle trash, gleicher Ordner), zeigt der Fotos-Papierkorb – hier nicht doppelt
    let in_db: std::collections::HashSet<String> = c
        .prepare("SELECT r.path, t.trash_rel FROM trash t JOIN root r ON r.id=t.root_id")
        .and_then(|mut s| s.query_map([], |r| Ok(norm_path(&format!("{}/{}", r.get::<_, String>(0)?.trim_end_matches(['/', '\\']), r.get::<_, String>(1)?))))?.collect())
        .unwrap_or_default();
    if !in_db.is_empty() {
        out.retain(|e| !in_db.contains(&norm_path(&e.path)));
    }
    out.sort_by(|a, b| b.deleted.cmp(&a.deleted));
    Ok(out)
}

/// Wie trash_list_plain, dazu „gelöscht von“ aus dem Protokoll (nur für die Anzeige des Papierkorbs)
pub fn trash_list(c: &Connection) -> Result<Vec<TrashEntry>> {
    let mut out = trash_list_plain(c)?;
    if crate::audit::any(c) {
        let by = crate::audit::deleted_by_all(c, &out);
        for (e, b) in out.iter_mut().zip(by) {
            e.by = b
                .map(|(acc, smb)| acc.and_then(|a| nas::account_names(a).into_iter().next()).filter(|n| !n.is_empty()).unwrap_or(smb))
                .filter(|n| !n.is_empty());
        }
    }
    Ok(out)
}

/// Eintraege sammeln: Dateien einzeln; ein Ordner, der als Ganzes geloescht wurde, erscheint als ein Eintrag
/// (erkennbar daran, dass am alten Ort kein Ordner gleichen Namens mehr existiert)
fn walk_trash(dir: &Path, root: &Path, base: &Path, out: &mut Vec<TrashEntry>, depth: usize) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.filter_map(|e| e.ok()) {
        let p = e.path();
        let rel = p.strip_prefix(root).unwrap_or(&p).to_path_buf();
        let orig = base.join(&rel);
        let is_dir = p.is_dir();
        if is_dir && depth < 32 && orig.is_dir() {
            walk_trash(&p, root, base, out, depth + 1);
            continue;
        }
        let size = if is_dir { dir_size(&p) } else { fs::metadata(&p).map(|m| m.len()).unwrap_or(0) };
        out.push(TrashEntry { name: e.file_name().to_string_lossy().to_string(), path: plain(&p), orig: plain(&orig), dir: is_dir, size, deleted: deleted_at(&p), by: None });
    }
}

fn dir_size(p: &Path) -> u64 {
    fs::read_dir(p).map(|rd| rd.filter_map(|e| e.ok()).map(|e| if e.path().is_dir() { dir_size(&e.path()) } else { e.metadata().map(|m| m.len()).unwrap_or(0) }).sum()).unwrap_or(0)
}

/// Einträge der sichtbaren Papierkörbe: Pfad im Papierkorb (normiert) -> (Pfad im Papierkorb, alter Ort).
/// Einmal je Aufruf laden (1.0 M20: vorher je Datei die ganze Liste – Zurückholen wuchs quadratisch, am Handy
/// ~25 Dateien/min bei 8 000 Einträgen)
fn trash_index(c: &Connection) -> Result<std::collections::HashMap<String, (PathBuf, PathBuf)>> {
    Ok(trash_list_plain(c)?.into_iter().map(|e| (norm_path(&e.path), (PathBuf::from(&e.path), PathBuf::from(&e.orig)))).collect())
}
fn trash_item(idx: &std::collections::HashMap<String, (PathBuf, PathBuf)>, path: &str) -> Result<(PathBuf, PathBuf)> {
    idx.get(&norm_path(path)).cloned().ok_or_else(|| anyhow!("Nicht im Papierkorb."))
}

/// Wiederherstellen an den alten Ort (belegt: _2 …)
pub fn trash_restore(c: &Connection, paths: &[String]) -> Result<Outcome> {
    let mut out = Outcome::default();
    let idx = trash_index(c)?;
    for p in paths {
        let r = (|| -> Result<PathBuf> {
            let (src, orig) = trash_item(&idx, p)?;
            let dir = orig.parent().ok_or_else(|| anyhow!("Ungültiger Pfad."))?;
            fs::create_dir_all(dir)?;
            let dst = free_in(dir, &orig.file_name().unwrap().to_string_lossy());
            move_tree(&src, &dst)?;
            Ok(dst)
        })();
        match r {
            Ok(d) => {
                out.done += 1;
                out.paths.push(plain(&d));
            }
            Err(e) => out.failed.push(format!("{}: {e}", Path::new(p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())),
        }
    }
    Ok(out)
}

/// Endgueltig loeschen (paths None = alles, was das Konto sieht)
pub fn trash_purge(c: &Connection, paths: Option<&[String]>) -> Result<Outcome> {
    let items: Vec<String> = match paths {
        Some(p) => p.to_vec(),
        None => trash_list_plain(c)?.into_iter().map(|e| e.path).collect(),
    };
    let mut out = Outcome::default();
    let idx = trash_index(c)?;
    for p in items {
        let r = (|| -> Result<()> {
            let (src, _) = trash_item(&idx, &p)?;
            if src.is_dir() { fs::remove_dir_all(&src)? } else { fs::remove_file(&src)? }
            forget_db(c, &src);
            Ok(())
        })();
        match r {
            Ok(()) => out.done += 1,
            Err(e) => out.failed.push(e.to_string()),
        }
    }
    Ok(out)
}

/// Fotos-Papierkorb (Tabelle trash) zeigt auf denselben Ordner: dort den Eintrag entfernen, wenn die Datei weg ist
fn forget_db(c: &Connection, gone: &Path) {
    let g = norm_path(&plain(gone));
    let rows: Vec<(i64, String, String)> = c
        .prepare("SELECT t.id, r.path, t.trash_rel FROM trash t JOIN root r ON r.id=t.root_id")
        .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
        .unwrap_or_default();
    for (id, root, trel) in rows {
        let full = norm_path(&format!("{}/{trel}", root.trim_end_matches(['/', '\\'])));
        if (full == g || full.starts_with(&format!("{g}/"))) && !Path::new(&full).exists() {
            let _ = c.execute("DELETE FROM trash WHERE id=?", [id]);
        }
    }
}

/// Aelter als KEEP_DAYS: endgueltig weg – nur in den Papierkoerben der Freigaben (E4, Server; der Papierkorb am PC
/// bleibt wie bisher, bis man ihn leert). Hintergrundaufgabe mit System-Sichtbereich.
pub fn purge_old(c: &Connection, now: SystemTime) -> Result<usize> {
    let limit = ms(now - Duration::from_secs(KEEP_DAYS * 24 * 3600));
    let _g = nas::enter(Some(std::sync::Arc::new(nas::Scope::system(c)?)));
    let mut n = 0;
    for e in trash_list_plain(c)? {
        if nas::share_containing(c, &e.path)?.is_none() {
            continue;
        }
        if e.deleted > 0 && e.deleted < limit {
            let p = Path::new(&e.path);
            let ok = if e.dir { fs::remove_dir_all(p).is_ok() } else { fs::remove_file(p).is_ok() };
            if ok {
                forget_db(c, p);
                n += 1;
            }
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn w(p: &Path, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    /// 1.2.6 A4: Ziel in einer Freigabe, von dem noch mehrere Ebenen fehlen (…/HandySync/<Handy>/Download), ist erlaubt;
    /// außerhalb bleibt verboten, auch über fehlende Ebenen mit „..“
    #[test]
    fn allow_in_missing_levels() {
        let dir = std::env::temp_dir().join(format!("uf-a4-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let share = dir.join("Anna");
        fs::create_dir_all(&share).unwrap();
        fs::create_dir_all(dir.join("Andere")).unwrap();
        let pl = Place { kind: "share".into(), name: "Anna".into(), path: plain(&share), level: nas::WRITE, free: None, total: None };
        let bases = Bases(vec![(pl, norm_path(&plain(&fs::canonicalize(&share).unwrap())))]);
        let deep = share.join("HandySync").join("Testhandy").join("Download");
        let (real, _) = allow_in(&bases, &plain(&deep), true).unwrap();
        assert!(norm_path(&plain(&real)).to_lowercase().ends_with("/anna/handysync/testhandy/download"), "{real:?}");
        assert!(allow_in(&bases, &plain(&share.join("HandySync")), true).is_ok());
        assert!(allow_in(&bases, &plain(&dir.join("Andere").join("x").join("y")), true).is_err());
        assert!(allow_in(&bases, &plain(&dir.join("Neu").join("x")), true).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    /// 1.0 M20: viele Dateien auf einmal in den Papierkorb und zurück – linear, nicht je Datei die ganze Liste
    /// (vorher: Zurückholen ~25 Dateien/min am Handy). UF_M20_N = Anzahl (Vorgabe 1 500).
    #[test]
    fn trash_restore_many() {
        let n: usize = std::env::var("UF_M20_N").ok().and_then(|v| v.parse().ok()).unwrap_or(1500);
        let dir = std::env::temp_dir().join(format!("uf-m20-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let d = crate::db::Db::open(&dir.join("t.db")).unwrap();
        let c = d.conn().unwrap();
        let lib = dir.join("Bilder");
        let mut paths = vec![];
        for i in 0..n {
            let p = lib.join(format!("klein/{:02}/f{i:05}.jpg", i % 20));
            w(&p, "x");
            paths.push(plain(&p));
        }
        crate::library::add_root(&c, &plain(&fs::canonicalize(&lib).unwrap())).unwrap();
        let paths: Vec<String> = paths.iter().map(|p| plain(&fs::canonicalize(p).unwrap())).collect();
        let t0 = std::time::Instant::now();
        let t = trash(&c, &paths).unwrap();
        let t_trash = t0.elapsed();
        assert_eq!(t.done, n, "{:?}", t.failed.first());
        let list = trash_list(&c).unwrap();
        assert_eq!(list.len(), n);
        let t1 = std::time::Instant::now();
        let r = trash_restore(&c, &list.iter().map(|e| e.path.clone()).collect::<Vec<_>>()).unwrap();
        let t_rest = t1.elapsed();
        assert_eq!(r.done, n, "{:?}", r.failed.first());
        assert!(paths.iter().all(|p| Path::new(p).is_file()), "alle wieder am alten Ort");
        assert!(trash_list(&c).unwrap().is_empty());
        eprintln!("M20: {n} Dateien – Papierkorb {t_trash:?}, zurückholen {t_rest:?}");
        // linear: am PC weit unter einer Sekunde je 100 Dateien (vorher wuchs Zurückholen quadratisch)
        assert!(t_rest.as_secs_f64() < n as f64 / 100.0, "zurückholen zu langsam: {t_rest:?}");
        assert!(t_trash.as_secs_f64() < n as f64 / 100.0, "Papierkorb zu langsam: {t_trash:?}");
        drop(c);
        drop(d);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Mit Konten (Server): Rechte je Freigabe; ohne Scope (PC): nur Bibliotheksordner
    #[test]
    fn files_rights_and_trash() {
        let dir = std::env::temp_dir().join(format!("uf-fm-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let d = crate::db::Db::open(&dir.join("t.db")).unwrap();
        let c = d.conn().unwrap();
        let nasd = fs::canonicalize({
            fs::create_dir_all(dir.join("nas")).unwrap();
            dir.join("nas")
        })
        .unwrap();
        let p = |s: &str| plain(&nasd.join(s));
        w(&nasd.join("Anna/brief.pdf"), "anna");
        w(&nasd.join("Anna/Urlaub/a.jpg"), "foto");
        w(&nasd.join("Familie/liste.txt"), "fam");
        w(&nasd.join("Ben/b.txt"), "ben");
        w(&dir.join("geheim/x.txt"), "nein");
        let (anna, ben) = (2, 3);
        let sa = nas::save_share(&c, None, "Anna", &p("Anna"), true, true, true, Some(anna)).unwrap();
        let sf = nas::save_share(&c, None, "Familie", &p("Familie"), true, true, true, None).unwrap();
        let sb = nas::save_share(&c, None, "Ben", &p("Ben"), true, true, true, Some(ben)).unwrap();
        nas::set_right(&c, sa, anna, nas::WRITE).unwrap();
        nas::set_right(&c, sf, anna, nas::WRITE).unwrap();
        nas::set_right(&c, sf, ben, nas::READ).unwrap();
        nas::set_right(&c, sb, ben, nas::WRITE).unwrap();
        let as_ = |acc: i64| Some(Arc::new(nas::Scope::load(&c, acc, false).unwrap()));

        // Verwalter ohne Recht an Annas eigener Freigabe: auch als Bibliotheksordner nicht angeboten (E1)
        let anna_root = crate::library::add_root(&c, &p("Anna")).unwrap();
        {
            let _g = nas::enter(Some(Arc::new(nas::Scope::load(&c, 1, true).unwrap())));
            let names: Vec<String> = places(&c).unwrap().into_iter().map(|x| x.name).collect();
            assert!(!names.contains(&"Anna".to_string()), "{names:?}");
            assert!(list(&c, &p("Anna")).is_err());
        }
        // wieder weg (unten wird der ganze NAS-Ordner Bibliotheksordner – zwei ueberlappende waeren nicht erlaubt)
        crate::library::remove_root(&c, anna_root).unwrap();

        {
            let _g = nas::enter(as_(anna));
            let pl = places(&c).unwrap();
            assert_eq!(pl.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), vec!["Anna", "Familie"]);
            assert!(pl.iter().all(|x| x.free.is_some()), "Speicheranzeige");
            let l = list(&c, &p("Anna")).unwrap();
            assert_eq!(l.iter().map(|e| (e.name.as_str(), e.cat.as_str())).collect::<Vec<_>>(), vec![("Urlaub", "dir"), ("brief.pdf", "doc")]);
            assert!(list(&c, &p("Ben")).is_err(), "fremde Freigabe");
            assert!(list(&c, &plain(&dir.join("geheim"))).is_err(), "ausserhalb");
            assert!(list(&c, &format!("{}/../geheim", p("Anna"))).is_err(), "..");
            // anlegen, umbenennen, Namen pruefen
            let neu = mkdir(&c, &p("Anna"), "Neu").unwrap();
            assert!(mkdir(&c, &p("Anna"), "Neu").is_err() && mkdir(&c, &p("Anna"), "a/b").is_err() && mkdir(&c, &p("Anna"), ".unforget-papierkorb").is_err());
            let r = rename(&c, &neu, "Steuer 2026").unwrap();
            assert!(r.ends_with("Steuer 2026"));
            assert!(rename(&c, &p("Anna"), "X").is_err(), "Speicherort selbst");
            // kopieren in Familie (Schreibrecht), Namen nicht ueberschreiben
            let o = transfer(&c, &[p("Anna/brief.pdf")], &p("Familie"), false).unwrap();
            let o2 = transfer(&c, &[p("Anna/brief.pdf")], &p("Familie"), false).unwrap();
            assert!(o.paths[0].ends_with("brief.pdf") && o2.paths[0].ends_with("brief_2.pdf"), "{o:?} {o2:?}");
            // Ordner verschieben, nicht in sich selbst
            let mv = transfer(&c, &[p("Anna/Urlaub")], &r, true).unwrap();
            assert_eq!(mv.done, 1, "{mv:?}");
            assert!(Path::new(&format!("{r}/Urlaub/a.jpg")).exists() && !nasd.join("Anna/Urlaub").exists());
            let selbst = transfer(&c, &[r.clone()], &format!("{r}/Urlaub"), true).unwrap();
            assert_eq!(selbst.done, 0);
            // nach Ben: kein Recht
            assert_eq!(transfer(&c, &[p("Anna/brief.pdf")], &p("Ben"), false).map(|o| o.done).unwrap_or(0), 0);
            // Papierkorb: in den der Freigabe, Struktur bleibt, wiederherstellen
            let t = trash(&c, &[format!("{r}/Urlaub/a.jpg"), p("Familie/brief_2.pdf")]).unwrap();
            assert_eq!(t.done, 2, "{t:?}");
            assert!(nasd.join("Anna/.unforget-papierkorb/Steuer 2026/Urlaub/a.jpg").exists());
            assert!(nasd.join("Familie/.unforget-papierkorb/brief_2.pdf").exists());
            assert!(list(&c, &p("Anna")).unwrap().iter().all(|e| !e.name.contains("papierkorb")), "Papierkorb versteckt");
            let tl = trash_list(&c).unwrap();
            assert_eq!(tl.len(), 2, "{tl:?}");
            assert!(tl.iter().all(|e| e.deleted > 0));
            let a = tl.iter().find(|e| e.name == "a.jpg").unwrap();
            assert!(a.orig.ends_with("Urlaub/a.jpg") || a.orig.ends_with(r"Urlaub\a.jpg"), "{a:?}");
            let back = trash_restore(&c, &[a.path.clone()]).unwrap();
            assert_eq!(back.done, 1);
            assert!(Path::new(&format!("{r}/Urlaub/a.jpg")).exists());
        }
        {
            // Ben: Familie nur lesen -> kein Loeschen, sieht Annas Papierkorb nicht
            let _g = nas::enter(as_(ben));
            assert!(list(&c, &p("Familie")).is_ok());
            assert_eq!(trash(&c, &[p("Familie/liste.txt")]).unwrap().done, 0);
            assert!(mkdir(&c, &p("Familie"), "x").is_err());
            assert!(trash_list(&c).unwrap().is_empty(), "Familie nur lesen: dortigen Papierkorb nicht");
            assert!(trash_purge(&c, None).unwrap().done == 0);
        }
        // 30 Tage: alt -> weg (Hintergrund, ohne Scope); frisch bleibt
        let old = nasd.join("Familie/.unforget-papierkorb/brief_2.pdf");
        let f = fs::OpenOptions::new().write(true).open(&old).unwrap();
        f.set_times(fs::FileTimes::new().set_accessed(SystemTime::now() - Duration::from_secs(31 * 24 * 3600))).unwrap();
        drop(f);
        // Freigaben ohne Bibliotheksordner zaehlen mit (System-Sichtbereich); der frische Eintrag bei Anna bleibt
        assert_eq!(purge_old(&c, SystemTime::now()).unwrap(), 1);
        assert!(!old.exists());
        assert!(nasd.join("Familie/liste.txt").exists());
        // ohne Scope (PC): nur Bibliotheksordner
        assert!(list(&c, &p("Ben")).is_err());
        let rid = crate::library::add_root(&c, &plain(&nasd)).unwrap();
        assert!(list(&c, &p("Ben")).is_ok());
        // eingelesene Datei: Nummer fuer das Vorschaubild
        c.execute("INSERT INTO asset(id, hash, size, kind, taken_at, day, created, updated) VALUES(7, 'h7', 1, 'photo', 0, 1, 0, 0)", []).unwrap();
        c.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(7, ?, 'Ben/b.txt', 'Ben', 1, 0)", [rid]).unwrap();
        let l = list(&c, &p("Ben")).unwrap();
        assert_eq!(l[0].asset, Some(7), "{l:?}");
        assert!(list(&c, &plain(&dir.join("geheim"))).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_and_categories() {
        assert!(valid_name("a/b").is_err() && valid_name("..").is_err() && valid_name("  ").is_err() && valid_name(".unforget-x").is_err());
        assert_eq!(valid_name(" Rechnung 1 ").unwrap(), "Rechnung 1");
        assert_eq!(category("A.PDF"), "doc");
        assert_eq!(category("x.HEIC"), "image");
        assert_eq!(category("song.flac"), "audio");
        assert_eq!(category("app.apk"), "apk");
        assert_eq!(category("noext"), "other");
    }
}
