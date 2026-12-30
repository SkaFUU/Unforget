// 0.4 Dateien zwischen Handy und PC/Server über die Abgleich-Verbindung (Konzept 0.4, Abschnitt 5).
// PC/Server: Anfrage „fm“ – Speicherorte, Ordner, Umbenennen, Papierkorb, Lesen und Schreiben in Stücken. Die Rechte
// prüft der Kern (uf-core/fileman.rs) mit dem Sichtbereich des Handy-Besitzers (syncnet setzt ihn je Anfrage).
// Handy: dieselben Befehle für die Ansicht „Dateien“ (remote_fm) und Übertragungen im Hintergrund (remote_send,
// remote_fetch) mit Prüfsumme – „Verschieben“ löscht die Quelle erst, wenn die Prüfsummen am Ziel gleich sind.
use crate::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use uf_core::fileman;
use uf_core::syncwire as w;

#[derive(Serialize, Deserialize, Default)]
struct Req {
    #[serde(default)]
    cmd: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    dest: String,
    #[serde(default)]
    mv: bool,
    #[serde(default)]
    offset: u64,
    #[serde(default)]
    total: u64,
    #[serde(default)]
    hash: Option<String>,
    /// „get“: höchstens so viele Bytes (0 = ein ganzes Stück); ältere PCs/Handys überlesen es
    #[serde(default)]
    len: u64,
    /// Textdateien (0.4 Nachtrag C): neuer Inhalt, Art des Speicherns (replace/force/copy), Stand beim Öffnen
    /// (Größe in total, Zeit in mtime)
    #[serde(default)]
    text: String,
    #[serde(default)]
    mode: String,
    #[serde(default)]
    mtime: i64,
    /// Dokumente (docput/docback): Größe beim Öffnen (total ist dort die Größe des neuen Inhalts)
    #[serde(default)]
    size: u64,
}

#[derive(Serialize, Deserialize)]
struct GetHead {
    total: u64,
}

pub(crate) fn pack<T: Serialize>(h: &T, bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
    let head = serde_json::to_vec(h)?;
    let mut v = (head.len() as u32).to_le_bytes().to_vec();
    v.extend(head);
    v.extend_from_slice(bytes);
    Ok(v)
}
pub(crate) fn unpack(data: &[u8]) -> anyhow::Result<(&[u8], &[u8])> {
    anyhow::ensure!(data.len() >= 4, "leer");
    let n = u32::from_le_bytes(data[..4].try_into()?) as usize;
    anyhow::ensure!(data.len() >= 4 + n, "Kopf unvollstaendig");
    Ok((&data[4..4 + n], &data[4 + n..]))
}

/// Sicherungen bearbeiteter Dokumente auf diesem Gerät
pub(crate) fn docs(app: &AppHandle) -> uf_core::docfile::Store {
    uf_core::docfile::Store::new(&app.state::<AppState>().data)
}

// ---------- PC/Server: Anfragen des Handys ----------
pub fn handle(app: &AppHandle, plain: &[u8]) -> anyhow::Result<Vec<u8>> {
    let (head, bytes) = unpack(plain)?;
    let r: Req = serde_json::from_slice(head)?;
    let saves = matches!(r.cmd.as_str(), "textput" | "textnew" | "docput" | "docback");
    run(app, r, bytes).map_err(if saves { uf_core::db::unsaved } else { uf_core::db::plain })
}
fn run(app: &AppHandle, r: Req, bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
    let c = app.state::<AppState>().db.conn()?;
    let changed = |app: &AppHandle| {
        let _ = app.emit("files-changed", ());
        start_index(app);
    };
    let v: Value = match r.cmd.as_str() {
        "places" => serde_json::to_value(fileman::places(&c)?)?,
        "list" => serde_json::to_value(fileman::list(&c, &r.path)?)?,
        "mkdir" => {
            let p = fileman::mkdir(&c, &r.path, &r.name)?;
            let _ = app.emit("files-changed", ());
            Value::from(p)
        }
        "rename" => {
            let p = fileman::rename(&c, &r.path, &r.name)?;
            changed(app);
            Value::from(p)
        }
        "trash" => {
            let o = fileman::trash(&c, &r.paths)?;
            changed(app);
            serde_json::to_value(o)?
        }
        "trash_restore" => {
            let o = fileman::trash_restore(&c, &r.paths)?;
            changed(app);
            serde_json::to_value(o)?
        }
        "transfer" => {
            let o = fileman::transfer(&c, &r.paths, &r.dest, r.mv)?;
            changed(app);
            serde_json::to_value(o)?
        }
        // 0.4 „Platz schaffen“: genau diese Einträge im Papierkorb endgültig löschen (nur vom eigenen PC am Handy)
        "trash_purge" => {
            let o = fileman::trash_purge(&c, Some(&r.paths))?;
            let _ = app.emit("files-changed", ());
            serde_json::to_value(o)?
        }
        "hash" => {
            let (p, _) = fileman::allow(&c, &r.path, false)?;
            Value::from(uf_core::syncrules::hash_file(&p)?)
        }
        "get" => {
            let max = if r.len > 0 { (r.len as usize).min(w::CHUNK) } else { w::CHUNK };
            let (total, buf) = fileman::read_chunk(&c, &r.path, r.offset, max)?;
            return pack(&GetHead { total }, &buf);
        }
        // 0.4 Textdateien ansehen/bearbeiten (Kodierung, Zeilenenden, Konflikt: uf-core/textfile.rs)
        "textget" => {
            let (p, _) = fileman::allow(&c, &r.path, false)?;
            let (size, mtime) = uf_core::textfile::stamp(&p)?;
            anyhow::ensure!(size <= uf_core::textfile::MAX, "Zu groß zum Bearbeiten – bitte mit „Öffnen mit …“ öffnen.");
            let t = uf_core::textfile::decode(&std::fs::read(&p)?)?;
            serde_json::json!({ "text": t.text, "enc": t.enc, "eol": t.eol, "mixed": t.mixed, "size": size, "mtime": mtime })
        }
        "textput" => {
            let (p, _) = fileman::allow(&c, &r.path, true)?;
            let s = uf_core::textfile::save(&p, &r.text, (r.total, r.mtime), if r.mode.is_empty() { "replace" } else { &r.mode })?;
            if !s.conflict {
                let _ = app.emit("files-changed", ());
            }
            serde_json::to_value(s)?
        }
        "textnew" => {
            let (d, _) = fileman::allow(&c, &r.path, true)?;
            let name = if r.name.trim().is_empty() { String::new() } else { fileman::valid_name(&r.name)? };
            let p = uf_core::textfile::create(&d, &name)?;
            let _ = app.emit("files-changed", ());
            Value::from(fileman::plain(&p))
        }
        // Word-/odt-Dateien bearbeiten (uf-core/docfile.rs); der neue Inhalt kommt in Stücken
        "docstat" => {
            let (p, _) = fileman::allow(&c, &r.path, true)?;
            let ((size, mtime), backup) = uf_core::docfile::stat(&docs(app), &p)?;
            serde_json::json!({ "size": size, "mtime": mtime, "backup": backup })
        }
        "docput" => {
            let (p, _) = fileman::allow(&c, &r.path, true)?;
            anyhow::ensure!(matches!(r.mode.as_str(), "replace" | "force" | "copy"), "unbekannt");
            let st = docs(app);
            match st.stage(r.hash.as_deref().unwrap_or_default(), r.offset, r.total, bytes)? {
                None => serde_json::json!({ "have": r.offset + bytes.len() as u64 }),
                Some(all) => {
                    let s = uf_core::docfile::save(&st, &p, &all, (r.size, r.mtime), &r.mode)?;
                    if !s.conflict {
                        changed(app);
                    }
                    serde_json::to_value(s)?
                }
            }
        }
        "docback" => {
            let (p, _) = fileman::allow(&c, &r.path, true)?;
            let s = uf_core::docfile::restore(&docs(app), &p, (r.size, r.mtime))?;
            if !s.conflict {
                changed(app);
            }
            serde_json::to_value(s)?
        }
        // 0.4 Vorschaubild einer Datei für „Dateien“ am Handy (Foto, Video, PDF; gerechnet hier, wo die Datei liegt)
        "thumb" => {
            let p = fileman::file_thumb(&c, &app.state::<AppState>().cache, &r.path)?;
            let b = std::fs::read(p)?;
            return pack(&GetHead { total: b.len() as u64 }, &b);
        }
        // 0.4 „Platz schaffen“: Original eines vom Handy entfernten Fotos (nach Prüfsumme, nur nachweislich gleiche Datei)
        "hget" => {
            use std::io::{Read, Seek, SeekFrom};
            let h = r.hash.clone().unwrap_or_default();
            let p = w::present_path(&c, &h)?.ok_or_else(|| anyhow::anyhow!("Nicht mehr am PC/Server"))?;
            let mut f = std::fs::File::open(&p)?;
            let total = f.metadata()?.len();
            f.seek(SeekFrom::Start(r.offset.min(total)))?;
            let mut buf = vec![0u8; (total - r.offset.min(total)).min(w::CHUNK as u64) as usize];
            f.read_exact(&mut buf)?;
            return pack(&GetHead { total }, &buf);
        }
        "put" => {
            let (have, done) = fileman::put_chunk(&c, &r.path, &r.name, r.offset, r.total, r.hash.as_deref(), bytes)?;
            if let Some(p) = &done {
                // in einem Bibliotheksordner: bald einlesen (Fotos/Dokumente), Ansicht nachführen
                let _ = app.emit("files-changed", ());
                crate::syncnet::index_soon_in(app, Path::new(p).parent());
            }
            serde_json::json!({ "have": have, "path": done })
        }
        _ => anyhow::bail!("unbekannte Anfrage"),
    };
    Ok(serde_json::to_vec(&v)?)
}

// ---------- Handy: Verbindung zum eigenen PC/Server ----------
struct Pc {
    me: String,
    host: String,
    key: Vec<u8>,
    name: String,
}

fn pc(app: &AppHandle) -> anyhow::Result<Pc> {
    let c = app.state::<AppState>().db.conn()?;
    let me = uf_core::changes::device(&c)?;
    let p = crate::syncnet::current_pc(&c)?.filter(|p| p.owner != "other").ok_or_else(|| anyhow::anyhow!("Nicht mit einem PC oder Server verbunden"))?;
    let key = w::peer_key(&c, &p.device)?.ok_or_else(|| anyhow::anyhow!("Bitte neu verbinden"))?;
    let host = p.addr.clone().ok_or_else(|| anyhow::anyhow!("Adresse unbekannt – einmal abgleichen"))?;
    Ok(Pc { me, host, key, name: p.name })
}

fn call(pc: &Pc, r: &Req, bytes: &[u8], timeout: u64) -> anyhow::Result<Vec<u8>> {
    crate::syncnet::post(&pc.host, "fm", &pc.me, &pc.key, &pack(r, bytes)?, timeout).map_err(|e| {
        // PC/Server mit Unforget vor 0.4 kennt „fm“ nicht
        if e.to_string().contains("unbekannte Anfrage") {
            anyhow::anyhow!("Unforget auf „{}“ ist älter – dort auf 0.4 aktualisieren, dann geht „Dateien“.", pc.name)
        } else {
            e
        }
    })
}

fn call_json(pc: &Pc, r: &Req) -> anyhow::Result<Value> {
    Ok(serde_json::from_slice(&call(pc, r, &[], 60)?)?)
}

/// Befehl an den PC/Server (Ansicht „Dateien“ am Handy): places, list, mkdir, rename, trash, transfer
#[uf_cmd::command]
pub async fn remote_fm(app: AppHandle, cmd: String, args: Value) -> R<Value> {
    if !matches!(cmd.as_str(), "places" | "list" | "mkdir" | "rename" | "trash" | "trash_restore" | "transfer") {
        return Err("unbekannt".into());
    }
    crate::async_runtime::spawn_blocking(move || -> anyhow::Result<Value> {
        let p = pc(&app)?;
        let mut r: Req = serde_json::from_value(args)?;
        r.cmd = cmd.clone();
        let mut v = call_json(&p, &r)?;
        // Speicherorte: Name des Ziels dazu („Server ‚NAS‘“ statt „PC oder Server“)
        if cmd == "places" {
            v = serde_json::json!({ "target": p.name, "places": v });
        }
        Ok(v)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

// ---------- Handy: Übertragungen im Hintergrund ----------
#[derive(Serialize, Clone, Default)]
pub struct Xfer {
    pub running: bool,
    /// up = Handy -> PC/Server, down = PC/Server -> Handy
    pub dir: String,
    pub files: usize,
    pub done: usize,
    pub bytes: u64,
    pub sent: u64,
    pub current: String,
    pub failed: Vec<String>,
    pub target: String,
    pub cancel: bool,
}
static XFER: Mutex<Option<Xfer>> = parking_lot::const_mutex(None);

pub(crate) fn report(app: &AppHandle, f: impl FnOnce(&mut Xfer)) {
    let snap = {
        let mut g = XFER.lock();
        // nur während einer Übertragung (remote_open holt ohne Anzeige)
        let Some(x) = g.as_mut().filter(|x| x.running) else { return };
        f(x);
        x.clone()
    };
    static LAST: Mutex<Option<Instant>> = parking_lot::const_mutex(None);
    let mut l = LAST.lock();
    if !snap.running || l.map(|t| t.elapsed() > Duration::from_millis(400)).unwrap_or(true) {
        *l = Some(Instant::now());
        let _ = app.emit("remote-progress", &snap);
    }
}

pub(crate) fn cancelled() -> bool {
    XFER.lock().as_ref().is_some_and(|x| x.cancel)
}

/// Stand der Übertragung (Ansicht „Dateien“, Benachrichtigung)
#[uf_cmd::command]
pub async fn remote_status() -> R<Option<Xfer>> {
    Ok(XFER.lock().clone())
}

#[uf_cmd::command]
pub async fn remote_cancel() -> R<()> {
    cancel();
    Ok(())
}

pub fn cancel() {
    if let Some(x) = XFER.lock().as_mut() {
        x.cancel = true;
    }
}

pub(crate) fn start(app: &AppHandle, dir: &str, files: usize, bytes: u64, target: &str) -> R<()> {
    let mut g = XFER.lock();
    if g.as_ref().is_some_and(|x| x.running) {
        return Err("Es läuft schon eine Übertragung.".into());
    }
    *g = Some(Xfer { running: true, dir: dir.into(), files, bytes, target: target.into(), ..Default::default() });
    drop(g);
    let _ = app.emit("remote-progress", XFER.lock().clone());
    // Android: Dienst mit Benachrichtigung, damit die Übertragung auch weiterläuft, wenn Unforget nicht vorne ist
    crate::bg::transfer_started(app);
    Ok(())
}

/// für die Benachrichtigung (bg::status): läuft eine Datei-Übertragung? (gesendet, gesamt in Dateien)
pub fn running() -> Option<(usize, usize)> {
    XFER.lock().as_ref().filter(|x| x.running).map(|x| (x.done, x.files))
}

/// Dateien (und Ordner) zum PC/Server: in den Ordner dir dort. mv = danach am Handy löschen (erst nach gleicher
/// Prüfsumme am Ziel). temp = Kopien aus „Teilen“ (werden danach immer entfernt).
#[uf_cmd::command]
pub async fn remote_send(app: AppHandle, paths: Vec<String>, dir: String, mv: Option<bool>, temp: Option<bool>) -> R<()> {
    let mv = mv.unwrap_or(false);
    let temp = temp.unwrap_or(false);
    // Liste: Ordner aufklappen (relativer Unterordner bleibt erhalten)
    let mut list: Vec<(PathBuf, String)> = vec![];
    for p in &paths {
        let p = PathBuf::from(p);
        if p.is_dir() {
            let base = p.parent().map(Path::to_path_buf).unwrap_or_default();
            for f in files_in(&p) {
                let rel = f.strip_prefix(&base).map(|r| r.parent().map(|x| x.to_string_lossy().replace('\\', "/")).unwrap_or_default()).unwrap_or_default();
                list.push((f, rel));
            }
        } else if p.is_file() {
            list.push((p, String::new()));
        }
    }
    if list.is_empty() {
        return Err("Keine Dateien.".into());
    }
    let bytes = list.iter().map(|(p, _)| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)).sum();
    start(&app, "up", list.len(), bytes, &dir)?;
    let app2 = app.clone();
    std::thread::Builder::new()
        .name("uf-send".into())
        .spawn(move || {
            let app = app2;
            let r = (|| -> anyhow::Result<()> {
                let pc = pc(&app)?;
                for (p, rel) in &list {
                    if cancelled() {
                        break;
                    }
                    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    report(&app, |x| x.current = name.clone());
                    match send_one(&app, &pc, p, &dir, rel) {
                        Ok(()) => {
                            if mv || temp {
                                let _ = std::fs::remove_file(p);
                            }
                            report(&app, |x| x.done += 1);
                        }
                        Err(e) => report(&app, |x| x.failed.push(format!("{name}: {e}"))),
                    }
                }
                Ok(())
            })();
            if let Err(e) = r {
                report(&app, |x| x.failed.push(e.to_string()));
            }
            // Kopien aus „Teilen“ nie liegen lassen (auch bei Fehlern nicht – sie lassen sich erneut teilen)
            if temp {
                for (p, _) in &list {
                    let _ = std::fs::remove_file(p);
                }
            }
            report(&app, |x| {
                x.running = false;
                x.current.clear();
            });
        })
        .map_err(err)?;
    Ok(())
}

/// alle Dateien unter einem Ordner (ohne versteckte und halbe Dateien)
pub(crate) fn files_in(d: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut stack = vec![d.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with('.') || n.ends_with(".uf-part") {
                continue;
            }
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(e.path()),
                Ok(t) if t.is_file() => out.push(e.path()),
                _ => {}
            }
        }
    }
    out.sort();
    out
}

/// eine Datei in Stücken senden; der PC vergleicht am Ende die Prüfsumme
fn send_one(app: &AppHandle, pc: &Pc, p: &Path, dir: &str, rel: &str) -> anyhow::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    // Unterordner (aus einem gesendeten Ordner) am Ziel anlegen
    let mut dst = dir.to_string();
    for part in rel.split('/').filter(|x| !x.is_empty()) {
        let sub = format!("{}/{part}", dst.trim_end_matches(['/', '\\']));
        let mk = Req { cmd: "mkdir".into(), path: dst.clone(), name: part.into(), ..Default::default() };
        let _ = call_json(pc, &mk);
        dst = sub;
    }
    let hash = uf_core::syncrules::hash_file(p)?;
    let total = std::fs::metadata(p)?.len();
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut f = std::fs::File::open(p)?;
    let mut offset = 0u64;
    let mut buf = vec![0u8; w::CHUNK];
    loop {
        if cancelled() {
            anyhow::bail!("abgebrochen");
        }
        f.seek(SeekFrom::Start(offset))?;
        let mut n = 0;
        while n < buf.len() {
            let k = f.read(&mut buf[n..])?;
            if k == 0 {
                break;
            }
            n += k;
        }
        let r = Req { cmd: "put".into(), path: dst.clone(), name: name.clone(), offset, total, hash: Some(hash.clone()), ..Default::default() };
        let v: Value = serde_json::from_slice(&call(pc, &r, &buf[..n], 120)?)?;
        if v.get("path").and_then(Value::as_str).is_some() {
            report(app, |x| x.sent += (total - offset).min(n as u64));
            return Ok(());
        }
        let have = v.get("have").and_then(Value::as_u64).unwrap_or(0);
        report(app, |x| x.sent += have.saturating_sub(offset));
        // der PC meldet seinen Stand: dort weiter (Wiederaufnahme nach Abbruch)
        offset = have;
        if n == 0 && offset < total {
            anyhow::bail!("Datei kürzer als erwartet");
        }
    }
}

/// Dateien vom PC/Server ans Handy in den Ordner dst. mv = danach dort in den Papierkorb (nach gleicher Prüfsumme).
#[uf_cmd::command]
pub async fn remote_fetch(app: AppHandle, paths: Vec<String>, dst: String, mv: Option<bool>) -> R<()> {
    let mv = mv.unwrap_or(false);
    if !Path::new(&dst).is_dir() {
        return Err("Zielordner fehlt.".into());
    }
    start(&app, "down", paths.len(), 0, &dst)?;
    let app2 = app.clone();
    std::thread::Builder::new()
        .name("uf-fetch".into())
        .spawn(move || {
            let app = app2;
            let r = (|| -> anyhow::Result<()> {
                let pc = pc(&app)?;
                let mut moved = vec![];
                for src in &paths {
                    if cancelled() {
                        break;
                    }
                    let name = src.replace('\\', "/").rsplit('/').next().unwrap_or_default().to_string();
                    report(&app, |x| x.current = name.clone());
                    match fetch_one(&app, &pc, src, Path::new(&dst), &name) {
                        Ok(_) => {
                            moved.push(src.clone());
                            report(&app, |x| x.done += 1);
                        }
                        Err(e) => report(&app, |x| x.failed.push(format!("{name}: {e}"))),
                    }
                }
                if mv && !moved.is_empty() {
                    call_json(&pc, &Req { cmd: "trash".into(), paths: moved, ..Default::default() })?;
                }
                Ok(())
            })();
            if let Err(e) = r {
                report(&app, |x| x.failed.push(e.to_string()));
            }
            report(&app, |x| {
                x.running = false;
                x.current.clear();
            });
            let _ = app.emit("files-changed", ());
        })
        .map_err(err)?;
    Ok(())
}

/// eine Datei holen (halbe Datei „.uf-part“, am Ende Prüfsumme mit dem PC vergleichen, nie überschreiben)
fn fetch_one(app: &AppHandle, pc: &Pc, src: &str, dir: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let name = fileman::valid_name(name)?;
    let part = dir.join(format!("{name}.uf-part"));
    // bei jedem Fehler keine halbe Datei liegen lassen
    let r = fetch_into(app, pc, src, dir, &name, &part);
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    r
}

fn fetch_into(app: &AppHandle, pc: &Pc, src: &str, dir: &Path, name: &str, part: &Path) -> anyhow::Result<PathBuf> {
    use std::io::Write;
    let name = name.to_string();
    let mut f = std::fs::File::create(&part)?;
    let mut offset = 0u64;
    loop {
        if cancelled() {
            drop(f);
            let _ = std::fs::remove_file(&part);
            anyhow::bail!("abgebrochen");
        }
        let data = call(pc, &Req { cmd: "get".into(), path: src.into(), offset, ..Default::default() }, &[], 120)?;
        let (head, bytes) = unpack(&data)?;
        let h: GetHead = serde_json::from_slice(head)?;
        if offset == 0 {
            report(app, |x| x.bytes += h.total);
        }
        f.write_all(bytes)?;
        offset += bytes.len() as u64;
        report(app, |x| x.sent += bytes.len() as u64);
        if offset >= h.total || bytes.is_empty() {
            break;
        }
    }
    drop(f);
    let want = call_json(pc, &Req { cmd: "hash".into(), path: src.into(), ..Default::default() })?;
    if want.as_str() != Some(uf_core::syncrules::hash_file(&part)?.as_str()) {
        let _ = std::fs::remove_file(&part);
        anyhow::bail!("Prüfsumme stimmt nicht – bitte neu übertragen");
    }
    let mut dst = dir.join(&name);
    let mut k = 1;
    while dst.exists() {
        k += 1;
        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, e)) => (s.to_string(), format!(".{e}")),
            None => (name.clone(), String::new()),
        };
        dst = dir.join(format!("{stem} ({k}){ext}"));
    }
    std::fs::rename(&part, &dst)?;
    // Android: in der Galerie bzw. für andere Apps sichtbar machen
    crate::syncfolders::scan_files(vec![dst.to_string_lossy().to_string()]);
    Ok(dst)
}

#[derive(Serialize, Deserialize, Default)]
pub struct Shared {
    pub paths: Vec<String>,
    #[serde(default)]
    pub busy: bool,
    /// Name und Größe je Datei (Anzeige vor dem Übertragen)
    #[serde(default)]
    pub files: Vec<(String, u64)>,
    /// mit einem PC/Server verbunden? (sonst Hinweis „erst verbinden“)
    #[serde(default)]
    pub target: Option<String>,
}

/// „Teilen → Unforget“ (Android): vorgemerkte Kopien abholen (die Oberfläche fragt beim Start und wenn das Fenster
/// wieder nach vorn kommt; busy = es wird noch kopiert, gleich noch einmal fragen)
#[uf_cmd::command]
pub async fn shared_take(app: AppHandle) -> R<Shared> {
    #[allow(unused_mut)]
    let mut s = Shared::default();
    #[cfg(target_os = "android")]
    if let Some(h) = crate::MEDIA.get() {
        if let Ok(o) = h.run_mobile_plugin::<Shared>("takeShared", ()) {
            s = o;
        }
    }
    // zum Testen am PC (Handy-Rolle): UNFORGET_SHARED_TEST=<Pfad;Pfad> – einmal
    if let Ok(t) = std::env::var("UNFORGET_SHARED_TEST") {
        s.paths.extend(t.split(';').filter(|x| !x.is_empty()).map(String::from));
        std::env::remove_var("UNFORGET_SHARED_TEST");
    }
    s.files = s.paths.iter().map(|p| (Path::new(p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))).collect();
    s.target = pc(&app).ok().map(|p| p.name);
    Ok(s)
}

/// Stück einer Datei am PC/Server (Ansicht in Unforget, Videos streamen; fview.rs): (Bytes, Gesamtgröße)
pub(crate) fn pc_get(app: &AppHandle, path: &str, offset: u64, len: u64) -> anyhow::Result<(Vec<u8>, u64)> {
    let pc = pc(app)?;
    let data = call(&pc, &Req { cmd: "get".into(), path: path.into(), offset, len, ..Default::default() }, &[], 60)?;
    let (head, bytes) = unpack(&data)?;
    let h: GetHead = serde_json::from_slice(head)?;
    let mut b = bytes.to_vec();
    // älterer PC (kennt „len“ nicht): liefert ein ganzes Stück
    b.truncate(len as usize);
    Ok((b, h.total))
}

/// Dateibefehl am PC/Server mit freien Feldern (Textdateien: textget, textput, textnew; Dokumente: docstat, docput, docback)
pub(crate) fn pc_call(app: &AppHandle, args: Value, bytes: &[u8]) -> anyhow::Result<Value> {
    let pc = pc(app)?;
    let r: Req = serde_json::from_value(args)?;
    Ok(serde_json::from_slice(&call(&pc, &r, bytes, 60)?)?)
}

/// Vorschaubild einer Datei am PC/Server (dort gerechnet). Ein PC vor dieser Version kennt „thumb“ nicht – Fehler.
pub(crate) fn pc_thumb(app: &AppHandle, path: &str) -> anyhow::Result<Vec<u8>> {
    let pc = pc(app)?;
    let data = call(&pc, &Req { cmd: "thumb".into(), path: path.into(), ..Default::default() }, &[], 30)?;
    let (_, bytes) = unpack(&data)?;
    anyhow::ensure!(!bytes.is_empty(), "kein Vorschaubild");
    Ok(bytes.to_vec())
}

/// Datei vom PC/Server öffnen: in den App-Zwischenspeicher holen, dann mit dem passenden Programm öffnen
#[uf_cmd::command]
pub async fn remote_open(app: AppHandle, path: String) -> R<()> {
    crate::async_runtime::spawn_blocking(move || -> anyhow::Result<()> {
        let pc = pc(&app)?;
        // im Cache der App (Android: dort darf der FileProvider die Datei an die andere App geben)
        let dir = app.path().app_cache_dir().unwrap_or_else(|_| std::env::temp_dir()).join("uf-open");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let name = path.replace('\\', "/").rsplit('/').next().unwrap_or("datei").to_string();
        let p = fetch_one(&app, &pc, &path, &dir, &name)?;
        crate::platform::open(&p).map_err(|e| anyhow::anyhow!(e))
    })
    .await
    .map_err(err)?
    .map_err(err)
}
