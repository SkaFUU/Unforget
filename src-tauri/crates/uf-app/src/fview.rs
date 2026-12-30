// 0.4 Dateien: Fotos, Videos und PDF aus „Dateien“ gleich in Unforget ansehen – egal wo sie liegen (auf diesem Gerät,
// auf einem Netzlaufwerk, am eigenen PC/Server, auf einem Handy als Speicherort) – und Vorschaubilder für Ordner, die
// nicht hier liegen. Nichts davon kommt in die Bibliothek.
// Adressen im uf-Protokoll (am Server unter /uf/…); p = Pfad wie in „Dateien“, s = Größe, t = Änderungszeit:
//   fraw?p=            Datei in Stücken (Range) – Videos spielen los, ohne ganz geladen zu sein
//   fview?p=&s=&t=&k=  Bild für die Ansicht; liegt es woanders, wird es erst ganz geholt (Fortschritt: Ereignis
//                      „fv-progress“ mit der Kennung k – nie mit Pfad, am Server sehen Ereignisse alle Konten)
//   fpage?p=&s=&t=&n=  Seite n einer PDF als Bild
//   rthumb?p=&s=&t=    Vorschaubild einer Datei, die woanders liegt: Netzlaufwerk nur das EXIF-Vorschaubild vom
//                      Dateianfang (kleine Dateien ganz), PC/Server und Handy rechnen es selbst; sonst 404 = Symbol
// Zwischenspeicher je Pfad + Größe + Änderungszeit, das Älteste geht zuerst: Vorschaubilder höchstens 200 MB,
// geholte Dateien höchstens 300 MB.
use crate::*;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const THUMB_CAP: u64 = 200 << 20;
const VIEW_CAP: u64 = 300 << 20;
/// Vorschaubild ohne EXIF-Vorschau: Fotos bis zu dieser Größe ganz holen; größere zeigen ein Symbol
const THUMB_FULL_MAX: u64 = 2 << 20;
/// PDF: erste Seite als Vorschaubild bis zu dieser Größe
const PDF_THUMB_MAX: u64 = 4 << 20;
/// Stückgröße beim Streamen und Holen
const PIECE: u64 = 2 << 20;

/// Wo eine Datei aus „Dateien“ liegt
pub enum Src {
    /// auf diesem Gerät (Rechte geprüft, echter Pfad)
    Local(PathBuf),
    /// Netzlaufwerk (Handy): „smb:<id>:/…“
    Net(String),
    /// eigener PC/Server (Handy): Pfad dort
    Pc(String),
    /// Handy als Speicherort (PC/Server): Gerät, Pfad dort
    Phone(String, String),
}

/// Pfad aus der Oberfläche prüfen. Netzlaufwerk und PC/Server nur ohne Konto-Sichtbereich (nicht im Server-Browser).
pub fn src(state: &AppState, path: &str) -> anyhow::Result<Src> {
    let s = parse(state, path, false)?;
    if let Src::Local(real) = &s {
        anyhow::ensure!(real.is_file(), "Keine Datei.");
    }
    Ok(s)
}

/// wie src, ohne Prüfung auf Datei; write = Schreibrecht nötig (lokal)
fn parse(state: &AppState, path: &str, write: bool) -> anyhow::Result<Src> {
    let own = uf_core::nas::current().is_none();
    if let Some(rest) = path.strip_prefix("@ph:") {
        let (d, p) = rest.split_once(':').ok_or_else(|| anyhow::anyhow!("Ungültiger Pfad."))?;
        anyhow::ensure!(crate::phonefs::owner_ok(&state.db.conn()?, d)?, "Kein eigenes Handy");
        return Ok(Src::Phone(d.into(), p.into()));
    }
    if path.starts_with("smb:") {
        anyhow::ensure!(own, "Nicht erlaubt.");
        return Ok(Src::Net(path.into()));
    }
    if let Some(p) = path.strip_prefix("@pc:") {
        anyhow::ensure!(own, "Nicht erlaubt.");
        return Ok(Src::Pc(p.into()));
    }
    let (real, _) = uf_core::fileman::allow(&state.db.conn()?, path, write)?;
    Ok(Src::Local(real))
}

/// gekoppeltes Gerät hinter einem fremden Ort (PC/Server bzw. Handy), für den Versionsabgleich
pub fn peer_of(state: &AppState, s: &Src) -> Option<String> {
    match s {
        Src::Phone(d, _) => Some(d.clone()),
        Src::Pc(_) => db::setting_get(&state.db.conn().ok()?, "syncPcId").ok().flatten().and_then(|v| v.as_str().map(String::from)),
        _ => None,
    }
}

/// Textdateien auf einem fremden Ort brauchen dort 0.4.0 (fm textget/textput/textnew)
fn need_new_peer(state: &AppState, s: &Src) -> anyhow::Result<()> {
    need_peer(state, s, 1)
}
fn need_peer(state: &AppState, s: &Src, level: u32) -> anyhow::Result<()> {
    if let Some(dev) = peer_of(state, s) {
        anyhow::ensure!(
            crate::syncnet::peer_can(&state.db.conn()?, &dev, level),
            if matches!(s, Src::Phone(..)) { "Auf dem Handy läuft eine ältere Unforget-Version – bitte dort aktualisieren." } else { "Auf dem PC läuft eine ältere Unforget-Version – bitte dort aktualisieren." }
        );
    }
    Ok(())
}

fn app() -> anyhow::Result<AppHandle> {
    AppHandle::global().ok_or_else(|| anyhow::anyhow!("App nicht bereit"))
}

/// Stück einer Datei: (Bytes ab off, höchstens len; Gesamtgröße)
pub fn read(app: &AppHandle, s: &Src, off: u64, len: u64) -> anyhow::Result<(Vec<u8>, u64)> {
    match s {
        Src::Local(p) => {
            let mut f = std::fs::File::open(p)?;
            let total = f.metadata()?.len();
            if off >= total {
                return Ok((vec![], total));
            }
            f.seek(SeekFrom::Start(off))?;
            let mut b = vec![0u8; len.min(total - off) as usize];
            f.read_exact(&mut b)?;
            Ok((b, total))
        }
        Src::Net(p) => crate::netdrive::read_range(app, p, off, len).map_err(|e| anyhow::anyhow!(e)),
        Src::Pc(p) => crate::filenet::pc_get(app, p, off, len),
        Src::Phone(d, p) => crate::phonefs::read_range(d, p, off, len).map_err(|e| anyhow::anyhow!(e)),
    }
}

fn key(path: &str, size: u64, mtime: i64) -> String {
    blake3::hash(format!("{path}|{size}|{mtime}").as_bytes()).to_hex()[..32].to_string()
}

fn ext_of(path: &str) -> String {
    let name = path.rsplit(['/', '\\', ':']).next().unwrap_or_default();
    name.rsplit_once('.').map(|x| x.1.to_lowercase()).filter(|e| e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or_default()
}

fn view_dir(state: &AppState) -> PathBuf {
    state.cache.root.join("fview")
}
fn thumb_dir(state: &AppState) -> PathBuf {
    state.cache.root.join("fthumbs")
}

/// gleichzeitige Anfragen für dieselbe Datei (Vorabladen und Anzeigen) holen sie nur einmal
static INFLIGHT: Mutex<Vec<(String, Arc<Mutex<()>>)>> = parking_lot::const_mutex(Vec::new());

/// Datei als lokale Kopie (liegt sie hier, der echte Pfad). k = Kennung für die Fortschrittsanzeige (leer = keine).
pub fn fetch(state: &AppState, s: &Src, path: &str, size: u64, mtime: i64, k: &str) -> anyhow::Result<PathBuf> {
    if let Src::Local(p) = s {
        return Ok(p.clone());
    }
    let app = app()?;
    let key = key(path, size, mtime);
    let ext = ext_of(path);
    let dir = view_dir(state);
    let dst = dir.join(format!("{key}.{ext}"));
    let lock = {
        let mut g = INFLIGHT.lock();
        match g.iter().find(|x| x.0 == key) {
            Some(x) => x.1.clone(),
            None => {
                let l = Arc::new(Mutex::new(()));
                g.push((key.clone(), l.clone()));
                l
            }
        }
    };
    let r = (|| -> anyhow::Result<PathBuf> {
        let _g = lock.lock();
        if dst.is_file() {
            // zuletzt benutzt: bleibt beim Aufräumen länger
            let _ = std::fs::File::options().write(true).open(&dst).and_then(|f| f.set_modified(std::time::SystemTime::now()));
            return Ok(dst.clone());
        }
        std::fs::create_dir_all(&dir)?;
        let part = dir.join(format!("{key}.{ext}.part"));
        let got = (|| -> anyhow::Result<u64> {
            let mut f = std::fs::File::create(&part)?;
            let mut off = 0u64;
            let mut total;
            let mut last = Instant::now() - Duration::from_secs(1);
            loop {
                let (b, t) = read(&app, s, off, PIECE)?;
                total = t;
                if b.is_empty() {
                    break;
                }
                f.write_all(&b)?;
                off += b.len() as u64;
                if !k.is_empty() && last.elapsed() > Duration::from_millis(150) {
                    last = Instant::now();
                    let _ = app.emit("fv-progress", serde_json::json!({ "k": k, "got": off, "total": total }));
                }
                if off >= total {
                    break;
                }
            }
            anyhow::ensure!(off == total, "Datei unvollständig – bitte erneut öffnen.");
            f.sync_all()?;
            Ok(total)
        })();
        match got {
            Ok(total) => {
                std::fs::rename(&part, &dst)?;
                if !k.is_empty() {
                    let _ = app.emit("fv-progress", serde_json::json!({ "k": k, "got": total, "total": total }));
                }
                trim_soon(dir.clone(), VIEW_CAP);
                Ok(dst.clone())
            }
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                Err(e)
            }
        }
    })();
    INFLIGHT.lock().retain(|x| x.0 != key || Arc::strong_count(&x.1) > 2);
    r
}

/// gerade nicht lieferbare Vorschaubilder (PC/Handy nicht erreichbar, älter) nicht bei jedem Zeichnen neu anfragen
static MISS: Mutex<Vec<(String, Instant)>> = parking_lot::const_mutex(Vec::new());

/// Vorschaubild einer Datei aus „Dateien“ (Pfad); Fehler = keins (die Oberfläche zeigt das Symbol)
pub fn thumb(state: &AppState, path: &str, size: u64, mtime: i64) -> anyhow::Result<PathBuf> {
    let s = src(state, path)?;
    if let Src::Local(_) = s {
        return uf_core::fileman::file_thumb(&state.db.conn()?, &state.cache, path);
    }
    let key = key(path, size, mtime);
    let dir = thumb_dir(state).join(&key[..2]);
    let dst = dir.join(format!("{key}.jpg"));
    let none = dir.join(format!("{key}.none"));
    if dst.is_file() {
        return Ok(dst);
    }
    if none.is_file() {
        anyhow::bail!("Kein Vorschaubild.");
    }
    // Gegenseite mit älterer Unforget-Version (M08): kann keine Vorschaubilder liefern – Symbol, ohne sie zu fragen
    if let Some(dev) = peer_of(state, &s) {
        anyhow::ensure!(crate::syncnet::peer_can(&state.db.conn()?, &dev, 1), "Kein Vorschaubild (ältere Version).");
    }
    {
        let mut m = MISS.lock();
        m.retain(|x| x.1.elapsed() < Duration::from_secs(120));
        if m.iter().any(|x| x.0 == key) {
            anyhow::bail!("Kein Vorschaubild.");
        }
    }
    std::fs::create_dir_all(&dir)?;
    let app = app()?;
    let put = |b: &[u8]| -> anyhow::Result<()> {
        let tmp = dir.join(format!("{key}.tmp"));
        std::fs::write(&tmp, b)?;
        std::fs::rename(&tmp, &dst)?;
        Ok(())
    };
    let r: anyhow::Result<bool> = match &s {
        Src::Pc(p) => crate::filenet::pc_thumb(&app, p).and_then(|b| put(&b)).map(|_| true),
        Src::Phone(d, p) => crate::phonefs::thumb_bytes(d, p).map_err(|e| anyhow::anyhow!(e)).and_then(|b| put(&b)).map(|_| true),
        Src::Net(_) => net_thumb(state, &app, &s, path, size, mtime, &dst),
        Src::Local(_) => unreachable!(),
    };
    match r {
        Ok(true) => {
            trim_soon(thumb_dir(state), THUMB_CAP);
            Ok(dst)
        }
        Ok(false) => {
            // gibt es ohne die ganze Datei nicht: merken (Symbol), bis sich die Datei ändert
            let _ = std::fs::write(&none, b"");
            anyhow::bail!("Kein Vorschaubild.")
        }
        Err(e) => {
            MISS.lock().push((key, Instant::now()));
            Err(e)
        }
    }
}

/// Netzlaufwerk: JPEG nur den Dateianfang lesen (EXIF-Vorschaubild); kleine Bilder und PDF ganz holen; Videos nie
fn net_thumb(state: &AppState, app: &AppHandle, s: &Src, path: &str, size: u64, mtime: i64, dst: &Path) -> anyhow::Result<bool> {
    let ext = ext_of(path);
    let cat = uf_core::fileman::category(&format!("x.{ext}"));
    let mut size = size;
    if ext == "jpg" || ext == "jpeg" {
        let (head, total) = read(app, s, 0, uf_core::thumbs::EXIF_HEAD as u64)?;
        if let Some(img) = uf_core::thumbs::exif_thumb(&head) {
            uf_core::thumbs::thumb_from_image(&img, dst)?;
            return Ok(true);
        }
        size = total;
    }
    let pdf = ext == "pdf";
    if (cat == "image" && size <= THUMB_FULL_MAX) || (pdf && size <= PDF_THUMB_MAX) {
        let local = fetch(state, s, path, size, mtime, "")?;
        if pdf {
            uf_core::fileman::pdf_thumb(&local, dst)?;
        } else {
            uf_core::thumbs::make_thumb(&local, false, dst, uf_core::thumbs::Engine::Auto)?;
        }
        return Ok(true);
    }
    Ok(false)
}

/// Nach dem Anzeigen eines ganz geholten Bildes: Vorschaubild daraus (gab es vorher nur das Symbol)
pub fn thumb_from_copy(state: &AppState, path: &str, size: u64, mtime: i64, local: &Path) {
    let key = key(path, size, mtime);
    let dir = thumb_dir(state).join(&key[..2]);
    let dst = dir.join(format!("{key}.jpg"));
    if dst.is_file() {
        return;
    }
    let local = local.to_path_buf();
    std::thread::spawn(move || {
        let _ = std::fs::create_dir_all(&dir);
        if uf_core::thumbs::make_thumb(&local, false, &dst, uf_core::thumbs::Engine::Auto).is_ok() {
            let _ = std::fs::remove_file(dir.join(format!("{key}.none")));
        }
    });
}

// ---------- Aufräumen: höchstens cap Bytes, das Älteste zuerst ----------
static TRIMMED: Mutex<Vec<(PathBuf, Instant)>> = parking_lot::const_mutex(Vec::new());

fn trim_soon(dir: PathBuf, cap: u64) {
    {
        let mut g = TRIMMED.lock();
        if g.iter().any(|x| x.0 == dir && x.1.elapsed() < Duration::from_secs(60)) {
            return;
        }
        g.retain(|x| x.0 != dir);
        g.push((dir.clone(), Instant::now()));
    }
    std::thread::spawn(move || trim(&dir, cap));
}

/// Ordner (zwei Ebenen) auf höchstens cap Bytes bringen: älteste Dateien zuerst weg, bis 90 % erreicht sind.
/// Antwort: gelöschte Dateien
pub fn trim(dir: &Path, cap: u64) -> usize {
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = vec![];
    let mut todo = vec![(dir.to_path_buf(), 0)];
    while let Some((d, depth)) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() && depth < 1 {
                todo.push((e.path(), depth + 1));
            } else if m.is_file() && !e.file_name().to_string_lossy().ends_with(".part") {
                files.push((m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), e.path()));
            }
        }
    }
    let mut sum: u64 = files.iter().map(|f| f.1).sum();
    if sum <= cap {
        return 0;
    }
    files.sort();
    let mut n = 0;
    for (_, len, p) in files {
        if sum <= cap / 10 * 9 {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            sum = sum.saturating_sub(len);
            n += 1;
        }
    }
    n
}

// ---------- Befehle ----------
/// Arbeit mit dem Sichtbereich des Aufrufers (Server: je Konto) in einem eigenen Faden
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> R<T> {
    let scope = uf_core::nas::current();
    crate::async_runtime::spawn_blocking(move || {
        let _g = uf_core::nas::enter(scope);
        f()
    })
    .await
    .map_err(err)?
    .map_err(|e| err(uf_core::db::plain(e)))
}
/// wie blocking, für Befehle, die speichern
async fn saving<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> R<T> {
    blocking(move || f().map_err(uf_core::db::unsaved)).await
}

/// PDF aus „Dateien“ ansehen: holen (Fortschritt mit k), Seitenzahl
#[uf_cmd::command]
pub async fn fv_pdf(app: AppHandle, path: String, size: Option<u64>, mtime: Option<i64>, k: Option<String>) -> R<Value> {
    blocking(move || {
        let st = app.state::<AppState>();
        let s = src(&st, &path)?;
        let local = fetch(&st, &s, &path, size.unwrap_or(0), mtime.unwrap_or(0), k.as_deref().unwrap_or(""))?;
        Ok(serde_json::json!({ "pages": uf_core::docs::pdf_pages(&local)? }))
    })
    .await
}

/// lokale Kopie in einem Ordner, den andere Apps lesen dürfen (Android: FileProvider auf den Cache der App)
fn shareable(app: &AppHandle, state: &AppState, s: &Src, path: &str, size: u64, mtime: i64, k: &str) -> anyhow::Result<PathBuf> {
    let local = fetch(state, s, path, size, mtime, k)?;
    if let Src::Local(p) = s {
        return Ok(p.clone());
    }
    let name = uf_core::fileman::valid_name(path.rsplit(['/', '\\']).next().unwrap_or("datei"))?;
    let dir = app.path().app_cache_dir().unwrap_or_else(|_| std::env::temp_dir()).join("uf-teilen");
    // alte Kopien weg (die letzten bleiben, falls eine andere App noch liest)
    if let Ok(rd) = std::fs::read_dir(&dir) {
        let mut v: Vec<_> = rd.flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
        v.sort();
        for (_, x) in v.iter().rev().skip(4) {
            let _ = std::fs::remove_dir_all(x);
        }
    }
    let sub = dir.join(db::now_ms().to_string());
    std::fs::create_dir_all(&sub)?;
    let dst = sub.join(name);
    std::fs::copy(&local, &dst)?;
    Ok(dst)
}

/// Aus der Ansicht teilen (Android): Datei holen, dann das Teilen-Menü
#[uf_cmd::command]
pub async fn fv_share(app: AppHandle, path: String, size: Option<u64>, mtime: Option<i64>, k: Option<String>) -> R<()> {
    blocking(move || {
        let st = app.state::<AppState>();
        let s = src(&st, &path)?;
        let p = shareable(&app, &st, &s, &path, size.unwrap_or(0), mtime.unwrap_or(0), k.as_deref().unwrap_or(""))?;
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        crate::platform::share(&[p.to_string_lossy().to_string()], &name).map_err(|e| anyhow::anyhow!(e))
    })
    .await
}

/// „Aufs Handy kopieren“ (z. B. eine APK: installieren kann nur die Dateien-App): in den Download-Ordner, nie
/// überschreiben. Antwort: Pfad am Handy
#[uf_cmd::command]
pub async fn fv_save(app: AppHandle, path: String, size: Option<u64>, mtime: Option<i64>, k: Option<String>) -> R<String> {
    blocking(move || {
        anyhow::ensure!(cfg!(target_os = "android"), "Nur am Handy.");
        let st = app.state::<AppState>();
        let s = src(&st, &path)?;
        let local = fetch(&st, &s, &path, size.unwrap_or(0), mtime.unwrap_or(0), k.as_deref().unwrap_or(""))?;
        let dir = PathBuf::from("/storage/emulated/0/Download");
        std::fs::create_dir_all(&dir).map_err(|_| anyhow::anyhow!("Dafür braucht Unforget „Zugriff auf alle Dateien“."))?;
        let name = uf_core::fileman::valid_name(path.rsplit(['/', '\\']).next().unwrap_or("datei"))?;
        let mut dst = dir.join(&name);
        let mut n = 1;
        while dst.exists() {
            n += 1;
            let (stem, ext) = match name.rsplit_once('.') {
                Some((a, b)) if !a.is_empty() => (a.to_string(), format!(".{b}")),
                _ => (name.clone(), String::new()),
            };
            dst = dir.join(format!("{stem} ({n}){ext}"));
        }
        std::fs::copy(&local, &dst).map_err(|e| {
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                anyhow::anyhow!("Dafür braucht Unforget „Zugriff auf alle Dateien“.")
            } else {
                anyhow::anyhow!(e)
            }
        })?;
        crate::syncfolders::scan_files(vec![dst.to_string_lossy().to_string()]);
        Ok(dst.to_string_lossy().to_string())
    })
    .await
}

// ---------- Textdateien (Nachtrag C): ansehen, bearbeiten, neu ----------
/// Dateibefehl am PC/Server (vom Handy) bzw. am Handy (vom PC/Server): textget, textput, textnew
fn far_fm(app: &AppHandle, s: &Src, args: Value) -> anyhow::Result<Value> {
    far_fm_bytes(app, s, args, &[])
}
fn far_fm_bytes(app: &AppHandle, s: &Src, mut args: Value, bytes: &[u8]) -> anyhow::Result<Value> {
    match s {
        Src::Pc(p) => {
            args["path"] = Value::from(p.clone());
            crate::filenet::pc_call(app, args, bytes)
        }
        Src::Phone(d, p) => {
            args["path"] = Value::from(p.clone());
            if !bytes.is_empty() {
                args["data"] = Value::from(crate::live::b64(bytes));
            }
            crate::live::rpc(d, "fm", args, Duration::from_secs(60)).map_err(|e| anyhow::anyhow!(e))
        }
        _ => anyhow::bail!("nicht hier"),
    }
}

/// Vorsatz für Pfade, die ein PC/Handy zurückgibt
fn prefix(s: &Src) -> String {
    match s {
        Src::Pc(_) => "@pc:".into(),
        Src::Phone(d, _) => format!("@ph:{d}:"),
        _ => String::new(),
    }
}

/// Textdatei öffnen: Text (Zeilenenden „\n“), Kodierung, Zeilenende, Größe, Zeit (Stand für die Konfliktprüfung)
#[uf_cmd::command]
pub async fn ft_read(app: AppHandle, path: String) -> R<Value> {
    blocking(move || {
        let st = app.state::<AppState>();
        let s = src(&st, &path)?;
        need_new_peer(&st, &s)?;
        let (t, size, mtime) = match &s {
            Src::Local(p) => {
                let (size, mtime) = uf_core::textfile::stamp(p)?;
                anyhow::ensure!(size <= uf_core::textfile::MAX, "Zu groß zum Bearbeiten – bitte mit „Öffnen mit …“ öffnen.");
                (uf_core::textfile::decode(&std::fs::read(p)?)?, size, mtime)
            }
            Src::Net(p) => {
                let (a, p2) = (app.clone(), p.clone());
                let (b, size, mtime) = crate::netdrive::block(async move { crate::netdrive::text_read(&a, &p2).await }).map_err(|e| anyhow::anyhow!(e))?;
                (uf_core::textfile::decode(&b)?, size, mtime)
            }
            _ => return far_fm(&app, &s, serde_json::json!({ "cmd": "textget" })),
        };
        Ok(serde_json::json!({ "text": t.text, "enc": t.enc, "eol": t.eol, "mixed": t.mixed, "size": size, "mtime": mtime }))
    })
    .await
}

/// Text speichern. mode: replace (mit Konfliktprüfung gegen size/mtime vom Öffnen), force, copy.
/// Antwort: { conflict, path (Pfad wie in „Dateien“), size, mtime }
#[uf_cmd::command]
pub async fn ft_save(app: AppHandle, path: String, text: String, size: u64, mtime: i64, mode: Option<String>) -> R<Value> {
    saving(move || {
        let mode = mode.unwrap_or_else(|| "replace".into());
        anyhow::ensure!(matches!(mode.as_str(), "replace" | "force" | "copy"), "unbekannt");
        let st = app.state::<AppState>();
        let s = parse(&st, &path, true)?;
        need_new_peer(&st, &s)?;
        let mut v = match &s {
            Src::Local(p) => serde_json::to_value(uf_core::textfile::save(p, &text, (size, mtime), &mode)?)?,
            Src::Net(p) => {
                let (a, p2, t2, m2) = (app.clone(), p.clone(), text.clone(), mode.clone());
                serde_json::to_value(crate::netdrive::block(async move { crate::netdrive::text_save(&a, &p2, &t2, (size, mtime), &m2).await }).map_err(|e| anyhow::anyhow!(e))?)?
            }
            _ => far_fm(&app, &s, serde_json::json!({ "cmd": "textput", "text": text, "total": size, "mtime": mtime, "mode": mode }))?,
        };
        ui_path(&mut v, &path, mode == "copy");
        if !v.get("conflict").and_then(Value::as_bool).unwrap_or(false) {
            let _ = app.emit("files-changed", ());
        }
        Ok(v)
    })
    .await
}

/// Pfad in der Antwort so, wie ihn „Dateien“ kennt (Kopie: Ordner wie bisher + neuer Name)
fn ui_path(v: &mut Value, path: &str, copy: bool) {
    let saved = v.get("path").and_then(Value::as_str).unwrap_or_default().to_string();
    let name = saved.rsplit(['/', '\\']).next().unwrap_or_default();
    v["path"] = Value::from(match path.rfind(['/', '\\']) {
        _ if !copy => path.to_string(),
        Some(i) => format!("{}{name}", &path[..=i]),
        None => name.to_string(),
    });
}

// ---------- Word-/odt-Dateien bearbeiten (uf-core/docfile.rs) ----------
fn doc_saved(app: &AppHandle, s: &Src, v: &mut Value, path: &str, copy: bool) {
    ui_path(v, path, copy);
    if !v.get("conflict").and_then(Value::as_bool).unwrap_or(false) {
        let _ = app.emit("files-changed", ());
        if let Src::Local(_) = s {
            start_index(app); // liegt sie in einem Bibliotheksordner: Suche und Vorschau nachziehen
        }
    }
}

/// Dokument zum Bearbeiten öffnen: Stand für die Konfliktprüfung, vorhandene Sicherung ("orig" | "edited" | "").
/// Fehler, wenn hier nicht geschrieben werden darf.
#[uf_cmd::command]
pub async fn fd_stat(app: AppHandle, path: String) -> R<Value> {
    blocking(move || {
        let st = app.state::<AppState>();
        let s = parse(&st, &path, true)?;
        need_peer(&st, &s, 2)?;
        let ((size, mtime), backup) = match &s {
            Src::Local(p) => uf_core::docfile::stat(&crate::filenet::docs(&app), p)?,
            Src::Net(p) => {
                let (a, p2) = (app.clone(), p.clone());
                let x = crate::netdrive::block(async move { crate::netdrive::stamp(&a, &p2).await }).map_err(|e| anyhow::anyhow!(e))?;
                (x, crate::filenet::docs(&app).state(p, x))
            }
            _ => return far_fm(&app, &s, serde_json::json!({ "cmd": "docstat" })),
        };
        Ok(serde_json::json!({ "size": size, "mtime": mtime, "backup": backup }))
    })
    .await
}

/// Dokument speichern: data = ganzer neuer Inhalt (base64). mode: replace (mit Konfliktprüfung gegen size/mtime vom
/// Öffnen), force, copy. Antwort wie ft_save.
#[uf_cmd::command]
pub async fn fd_save(app: AppHandle, path: String, data: String, size: u64, mtime: i64, mode: Option<String>) -> R<Value> {
    saving(move || {
        let mode = mode.unwrap_or_else(|| "replace".into());
        anyhow::ensure!(matches!(mode.as_str(), "replace" | "force" | "copy"), "unbekannt");
        let st = app.state::<AppState>();
        let s = parse(&st, &path, true)?;
        need_peer(&st, &s, 2)?;
        let bytes = crate::live::unb64(&data)?;
        drop(data);
        let name = path.rsplit(['/', '\\', ':']).next().unwrap_or_default();
        uf_core::docfile::check(name, &bytes)?;
        let mut v = match &s {
            Src::Local(p) => serde_json::to_value(uf_core::docfile::save(&crate::filenet::docs(&app), p, &bytes, (size, mtime), &mode)?)?,
            Src::Net(p) => {
                let (a, p2, m2) = (app.clone(), p.clone(), mode.clone());
                serde_json::to_value(crate::netdrive::block(async move { crate::netdrive::doc_save(&a, &crate::filenet::docs(&a), &p2, bytes, (size, mtime), &m2).await }).map_err(|e| anyhow::anyhow!(e))?)?
            }
            _ => {
                let hash = blake3::hash(&bytes).to_hex().to_string();
                let (mut off, mut last) = (0u64, Value::Null);
                for b in bytes.chunks(PIECE as usize) {
                    last = far_fm_bytes(&app, &s, serde_json::json!({ "cmd": "docput", "offset": off, "total": bytes.len(), "hash": hash, "size": size, "mtime": mtime, "mode": mode }), b)?;
                    off += b.len() as u64;
                }
                anyhow::ensure!(last.get("path").is_some(), "Übertragung unterbrochen – bitte erneut speichern.");
                last
            }
        };
        doc_saved(&app, &s, &mut v, &path, mode == "copy");
        Ok(v)
    })
    .await
}

/// Sicherung zurückholen (tauscht mit der jetzigen Fassung). Antwort wie ft_save.
#[uf_cmd::command]
pub async fn fd_restore(app: AppHandle, path: String, size: u64, mtime: i64) -> R<Value> {
    saving(move || {
        let st = app.state::<AppState>();
        let s = parse(&st, &path, true)?;
        need_peer(&st, &s, 2)?;
        let mut v = match &s {
            Src::Local(p) => serde_json::to_value(uf_core::docfile::restore(&crate::filenet::docs(&app), p, (size, mtime))?)?,
            Src::Net(p) => {
                let (a, p2) = (app.clone(), p.clone());
                serde_json::to_value(crate::netdrive::block(async move { crate::netdrive::doc_restore(&a, &crate::filenet::docs(&a), &p2, (size, mtime)).await }).map_err(|e| anyhow::anyhow!(e))?)?
            }
            _ => far_fm(&app, &s, serde_json::json!({ "cmd": "docback", "size": size, "mtime": mtime }))?,
        };
        doc_saved(&app, &s, &mut v, &path, false);
        Ok(v)
    })
    .await
}

/// neue leere Textdatei im Ordner dir (nur mit Schreibrecht); Antwort: Pfad wie in „Dateien“
#[uf_cmd::command]
pub async fn ft_new(app: AppHandle, dir: String, name: Option<String>) -> R<String> {
    saving(move || {
        let st = app.state::<AppState>();
        let s = parse(&st, &dir, true)?;
        need_new_peer(&st, &s)?;
        let name = name.unwrap_or_default();
        let p = match &s {
            Src::Local(d) => {
                let n = if name.trim().is_empty() { String::new() } else { uf_core::fileman::valid_name(&name)? };
                uf_core::fileman::plain(&uf_core::textfile::create(d, &n)?)
            }
            Src::Net(d) => {
                let (a, d2, n2) = (app.clone(), d.clone(), name.clone());
                crate::netdrive::block(async move { crate::netdrive::text_new(&a, &d2, &n2).await }).map_err(|e| anyhow::anyhow!(e))?
            }
            _ => format!("{}{}", prefix(&s), far_fm(&app, &s, serde_json::json!({ "cmd": "textnew", "name": name }))?.as_str().unwrap_or_default()),
        };
        let _ = app.emit("files-changed", ());
        // Pfad wie in „Dateien“: Ordner, wie die Oberfläche ihn kennt, + neuer Name
        let name = p.rsplit(['/', '\\']).next().unwrap_or_default();
        let sep = if dir.contains('\\') && !dir.contains('/') { '\\' } else { '/' };
        Ok(format!("{}{sep}{name}", dir.trim_end_matches(['/', '\\'])))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_oldest_first() {
        let d = std::env::temp_dir().join(format!("uf-fview-trim-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("ab")).unwrap();
        let t0 = std::time::SystemTime::now() - Duration::from_secs(1000);
        for i in 0..10u64 {
            let p = d.join("ab").join(format!("{i:032}.jpg"));
            std::fs::write(&p, vec![0u8; 1000]).unwrap();
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(t0 + Duration::from_secs(i * 10)).unwrap();
        }
        // halbe Datei zählt nicht und bleibt
        std::fs::write(d.join("x.jpg.part"), vec![0u8; 5000]).unwrap();
        assert_eq!(trim(&d, 20_000), 0, "unter der Grenze: nichts");
        // Grenze 5000 -> bis 4500: die 6 ältesten weg
        assert_eq!(trim(&d, 5000), 6);
        for i in 0..10u64 {
            assert_eq!(d.join("ab").join(format!("{i:032}.jpg")).exists(), i >= 6, "Datei {i}");
        }
        assert!(d.join("x.jpg.part").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn ext_and_key() {
        assert_eq!(ext_of("smb:1:/Fotos/IMG_1.JPG"), "jpg");
        assert_eq!(ext_of("@pc:C:\\Bilder\\a.b\\film.mp4"), "mp4");
        assert_eq!(ext_of("/x/ohne"), "");
        assert_ne!(key("a", 1, 2), key("a", 1, 3), "geänderte Datei = neuer Eintrag");
    }
}
