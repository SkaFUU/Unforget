// Sync-Explorer (0.2.0), App-Seite. Kern: uf-core/syncrules.rs, Konzept: docs/konzept-ordner-regeln.md.
// PC (Server): Anfragen tree | need | fput | jobs | fget. Handy (Client, beim Abgleich): Ordnerliste melden, Regeln
// „laufend sichern“ (nur beim Laden, ausser „auch ohne Ladekabel“), Einmal-Auftraege Handy -> PC und PC -> Handy.
// Protokoll ohne Datei- und Ordnernamen.
use crate::*;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use uf_core::rusqlite::Connection;
use uf_core::syncrules::{self as r, DownJob, FPut, FileInfo, NeedItem, Progress, TreeDir};
use uf_core::syncwire as w;

pub const OPS: [&str; 5] = ["tree", "need", "fput", "jobs", "fget"];

// ---------- Kopf (JSON) + Bytes ----------
fn pack<T: Serialize>(h: &T, bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
    let head = serde_json::to_vec(h)?;
    let mut v = (head.len() as u32).to_le_bytes().to_vec();
    v.extend(head);
    v.extend_from_slice(bytes);
    Ok(v)
}
fn unpack<T: DeserializeOwned>(data: &[u8]) -> anyhow::Result<(T, &[u8])> {
    anyhow::ensure!(data.len() >= 4, "leer");
    let n = u32::from_le_bytes(data[..4].try_into()?) as usize;
    anyhow::ensure!(data.len() >= 4 + n, "Kopf unvollstaendig");
    Ok((serde_json::from_slice(&data[4..4 + n])?, &data[4 + n..]))
}

#[derive(Serialize, Deserialize)]
struct TreeMsg {
    dirs: Vec<TreeDir>,
    caps: Value,
}
#[derive(Serialize, Deserialize)]
struct NeedMsg {
    owner: String,
    files: Vec<FileInfo>,
    first: bool,
}
#[derive(Serialize, Deserialize)]
struct NeedReply {
    need: Vec<NeedItem>,
}
#[derive(Serialize, Deserialize)]
struct JobsMsg {
    progress: Vec<(String, Progress)>,
}
#[derive(Serialize, Deserialize)]
struct JobsReply {
    down: Vec<DownJob>,
}
#[derive(Serialize, Deserialize)]
struct FGet {
    uid: String,
    rel: String,
    offset: u64,
}
#[derive(Serialize, Deserialize)]
struct FGetHead {
    total: u64,
}

/// Ziel kurz fürs Handy: in einer Freigabe „Name › Unterordner …“, sonst die letzten zwei Ordner (kein voller Pfad)
fn target_show(c: &Connection, p: &Path) -> String {
    let full = p.to_string_lossy().replace('\\', "/");
    let parts = |s: &str| s.split('/').filter(|x| !x.is_empty()).map(str::to_string).collect::<Vec<_>>();
    if let Ok(Some(s)) = uf_core::nas::share_containing(c, &full) {
        let root = parts(&s.path.replace('\\', "/")).len();
        let mut v = vec![s.name];
        v.extend(parts(&full).into_iter().skip(root));
        return v.join(" › ");
    }
    let v = parts(&full);
    v[v.len().saturating_sub(2)..].join(" › ")
}

// ---------- PC: Anfragen annehmen ----------
pub fn handle(app: &AppHandle, dev: &str, op: &str, plain: &[u8]) -> anyhow::Result<Vec<u8>> {
    let state = app.state::<AppState>();
    let c = state.db.conn()?;
    let reply = match op {
        "tree" => {
            let t: TreeMsg = serde_json::from_slice(plain)?;
            r::store_tree(&mut state.db.conn()?, dev, &t.dirs, &t.caps)?;
            // 0.3: „Was soll gesichert werden?“ wurde am Handy beantwortet – wer zuerst antwortet, gilt
            if t.caps.get("setupDone").and_then(Value::as_bool) == Some(true) {
                db::setting_set(&c, &format!("setupPending:{dev}"), &serde_json::json!(false))?;
            }
            changed(app, true);
            // Einrichtung am PC noch offen: das Handy fragt bald wieder (statt erst nach der Pause)
            let pending = db::setting_get(&c, &format!("setupPending:{dev}"))?.and_then(|v| v.as_bool()) == Some(true);
            // dazu, ob die frühere Fotosicherung („Alle übrigen Foto-Ordner“) für dieses Handy an ist – das Handy zeigt
            // damit im Reiter „Sichern“ denselben Stand wie der PC (freiwilliges Feld)
            let photos_on = db::setting_get(&c, &format!("photosOn:{dev}"))?.and_then(|v| v.as_bool()) != Some(false);
            // 1.2.5: Ziel am PC/Server bestätigt (gesetzt, nicht im Datenordner)? Das Handy kann sonst „Ziel am Server noch
            // nicht bestätigt“ zeigen (freiwilliges Feld)
            let base = w::phone_base(&c, dev)?.filter(|p| !uf_core::synctarget::in_data_dir(&c, p));
            // 1.2.6: wohin, kurz und ohne vollen Pfad („Freigabe › Handys › Gerät“) – das Handy zeigt es im Reiter „Sichern“
            let show = base.as_deref().map(|p| target_show(&c, p));
            serde_json::json!({ "done": true, "pending": pending, "photosOn": photos_on, "target": base.is_some(), "targetShow": show })
        }
        "need" => {
            let m: NeedMsg = serde_json::from_slice(plain)?;
            let need = r::need(&c, dev, &m.owner, &m.files, m.first)?;
            changed(app, false);
            serde_json::to_value(NeedReply { need })?
        }
        "fput" => {
            let (h, bytes): (FPut, &[u8]) = unpack(plain)?;
            let t = Instant::now();
            // 1.2.7 H-1: Schreibfehler bei einer Regel auch am PC an der Regel zeigen (die Regel meldet das Handy nicht)
            let rule = h.owner.starts_with("rule:");
            let done = match r::fput(&c, dev, &h, bytes) {
                Ok(x) => x,
                Err(e) => {
                    if rule {
                        let mut p = r::progress(&c, dev, &h.owner)?.unwrap_or_default();
                        p.error = Some(e.to_string());
                        r::set_progress(&c, dev, &h.owner, &p)?;
                        changed(app, false);
                    }
                    return Err(e);
                }
            };
            if rule && done.is_some() {
                if let Some(mut p) = r::progress(&c, dev, &h.owner)?.filter(|p| p.error.is_some()) {
                    p.error = None;
                    r::set_progress(&c, dev, &h.owner, &p)?;
                }
            }
            pc_meter(dev, t.elapsed(), bytes.len() as u64, done.is_some());
            if let Some(p) = &done {
                arrived(app, &c, dev, p);
                changed(app, false);
            }
            serde_json::json!({ "done": done.is_some() })
        }
        "jobs" => {
            let m: JobsMsg = serde_json::from_slice(plain)?;
            for (uid, p) in &m.progress {
                if r::job(&c, dev, uid)?.is_some() {
                    r::set_progress(&c, dev, &format!("job:{uid}"), p)?;
                }
            }
            changed(app, true);
            serde_json::to_value(JobsReply { down: r::down_jobs(&c, dev)? })?
        }
        "fget" => {
            let g: FGet = serde_json::from_slice(plain)?;
            let (total, bytes) = r::fget(&c, dev, &g.uid, &g.rel, g.offset)?;
            return pack(&FGetHead { total }, &bytes);
        }
        _ => anyhow::bail!("unbekannte Anfrage"),
    };
    Ok(serde_json::to_vec(&reply)?)
}

/// PC: Messung des Empfangs (Schreiben, Prüfen, Ablegen) – je 30 s eine Zeile ins Protokoll, solange etwas ankommt
pub(crate) fn pc_meter(dev: &str, work: Duration, bytes: u64, file_done: bool) {
    struct M {
        since: Instant,
        files: u64,
        bytes: u64,
        work: f64,
    }
    static PCM: Mutex<Option<M>> = parking_lot::const_mutex(None);
    let mut g = PCM.lock();
    let m = g.get_or_insert_with(|| M { since: Instant::now(), files: 0, bytes: 0, work: 0.0 });
    m.bytes += bytes;
    m.work += work.as_secs_f64();
    if file_done {
        m.files += 1;
    }
    let secs = m.since.elapsed().as_secs_f64();
    if secs >= 30.0 {
        uf_core::uflog!(
            "abgleich",
            "Empfang {}: {} Dateien, {:.0} MB in {:.0} s = {:.1} MB/s; Arbeit am PC (schreiben, pruefen, ablegen) {:.1} s",
            &dev[..dev.len().min(6)],
            m.files,
            m.bytes as f64 / 1e6,
            secs,
            m.bytes as f64 / 1e6 / secs,
            m.work
        );
        *g = None;
    }
}

/// Oberflaeche nachfuehren (Fortschritt hoechstens alle 2 s)
fn changed(app: &AppHandle, now: bool) {
    static LAST: Mutex<Option<Instant>> = parking_lot::const_mutex(None);
    let mut l = LAST.lock();
    if now || l.map(|x| x.elapsed() > Duration::from_secs(2)).unwrap_or(true) {
        *l = Some(Instant::now());
        let _ = app.emit("sync-folders", ());
    }
}

/// Neue Datei am PC: ihr Zielordner gehoert zur Bibliothek (Entscheidung 2: liegt er schon darin, kommt nichts dazu)
fn arrived(app: &AppHandle, c: &Connection, dev: &str, p: &Path) {
    let ps = p.to_string_lossy().to_lowercase().replace('\\', "/");
    let inside = library::roots(c).map(|rs| rs.iter().any(|x| ps.starts_with(&format!("{}/", x.path.to_lowercase().replace('\\', "/").trim_end_matches('/'))))).unwrap_or(true);
    if !inside {
        // Ziel der Regel/des Auftrags aufnehmen (der oberste Ordner, nicht der Unterordner der Datei)
        let base = r::list(c, None)
            .unwrap_or_default()
            .into_iter()
            .map(|x| x.pc)
            .chain(r::jobs(c, None).unwrap_or_default().into_iter().filter(|j| j.dir == "up").map(|j| j.dst))
            .find(|b| ps.starts_with(&format!("{}/", b.to_lowercase().replace('\\', "/").trim_end_matches('/'))));
        if let Some(b) = base {
            let _ = library::add_root(c, &b);
        }
    }
    crate::live::got_photo(dev, p);
    // nur den Ordner der Datei einlesen
    crate::syncnet::index_soon_in(app, p.parent());
}

// ---------- Handy: beim Abgleich ----------
fn all_files() -> bool {
    #[cfg(target_os = "android")]
    {
        #[derive(serde::Deserialize)]
        struct G {
            granted: bool,
        }
        if let Some(h) = crate::MEDIA.get() {
            return h.run_mobile_plugin::<G>("allFiles", ()).map(|g| g.granted).unwrap_or(false);
        }
    }
    false
}

fn free_space() -> Option<u64> {
    #[cfg(target_os = "android")]
    {
        #[derive(serde::Deserialize)]
        struct F {
            free: u64,
        }
        if let Some(h) = crate::MEDIA.get() {
            return h.run_mobile_plugin::<F>("freeSpace", ()).map(|f| f.free).ok();
        }
    }
    None
}

pub(crate) fn scan_files(paths: Vec<String>) {
    #[cfg(target_os = "android")]
    {
        if let Some(h) = crate::MEDIA.get() {
            let _ = h.run_mobile_plugin::<Value>("scanFile", serde_json::json!({ "paths": paths }));
        }
    }
    let _ = paths;
}

/// Ordner mit Fotos/Videos am Handy (MediaStore, relativ zum Speicher) – unabhaengig von der Bibliothek
pub fn media_dirs_all() -> Vec<(String, i64)> {
    media_store().into_iter().map(|(d, n, _)| (d, n)).collect()
}

/// (Ordner relativ zum Speicher, Dateien, Bytes) aus dem MediaStore
fn media_store() -> Vec<(String, i64, i64)> {
    #[cfg(target_os = "android")]
    {
        #[derive(serde::Deserialize)]
        struct D {
            dir: String,
            n: i64,
            #[serde(default)]
            b: i64,
        }
        #[derive(serde::Deserialize)]
        struct L {
            dirs: Vec<D>,
        }
        if let Some(h) = crate::MEDIA.get() {
            match h.run_mobile_plugin::<L>("mediaDirs", ()) {
                Ok(l) => return l.dirs.into_iter().filter(|d| !d.dir.is_empty()).map(|d| (d.dir, d.n, d.b)).collect(),
                Err(e) => uf_core::uflog!("ordner", "Medienordner lesen: {e}"),
            }
        }
    }
    // zum Testen am PC (Handy-Ansicht): UNFORGET_PHONE_DIRS = „Pfad=Anzahl;…“
    std::env::var("UNFORGET_PHONE_DIRS")
        .map(|v| v.split(';').filter_map(|x| x.rsplit_once('=').map(|(p, n)| (p.to_string(), n.parse().unwrap_or(1), 0))).collect())
        .unwrap_or_default()
}

fn paired_pc(c: &Connection) -> bool {
    w::peers(c).map(|v| v.iter().any(|p| p.role == "pc" && p.owner == "mine")).unwrap_or(false)
}

/// Handy: neue, noch nicht entschiedene Ordner („Neuer Ordner – anzeigen? sichern?“)
#[uf_cmd::command]
pub async fn folders_new(state: State<'_, AppState>) -> R<Value> {
    let c = state.db.conn().map_err(err)?;
    let me = uf_core::changes::device(&c).map_err(err)?;
    let dirs = crate::async_runtime::spawn_blocking(media_dirs_all).await.map_err(err)?;
    let items = uf_core::phonedirs::pending(&c, &me, &dirs).map_err(err)?;
    Ok(serde_json::json!({ "items": items, "paired": paired_pc(&c) }))
}

/// Handy: Antwort auf „Neuer Ordner“. show: in der Bibliothek anzeigen; sync: laufend sichern (Regel an) bzw.
/// nicht (Regel aus = Ausnahme); None = nicht gefragt (nicht gekoppelt oder schon am PC beantwortet)
#[uf_cmd::command]
pub async fn folders_decide(app: AppHandle, state: State<'_, AppState>, path: String, show: bool, sync: Option<bool>) -> R<()> {
    let c = state.db.conn().map_err(err)?;
    let me = uf_core::changes::device(&c).map_err(err)?;
    let rel = path.strip_prefix(r::PHONE_ROOT).map(|x| x.trim_matches('/').to_string()).filter(|x| !x.is_empty()).ok_or_else(|| err("Ordner nicht erlaubt"))?;
    let roots: Vec<String> = library::roots(&c).map_err(err)?.into_iter().filter(|x| x.area != "documents").map(|x| x.path).collect();
    let inside = roots.iter().any(|x| r::overlaps(x, &path) && path.len() >= x.trim_end_matches('/').len());
    let mut changed_lib = false;
    if show {
        uf_core::unpair::include_dir(&c, &path).map_err(err)?;
        if !inside {
            library::add_root(&c, &path).map_err(err)?;
        }
        changed_lib = true;
    } else if inside {
        // liegt in einem angezeigten Ordner: dort ausnehmen
        uf_core::unpair::exclude_dir(&c, &me, &path).map_err(err)?;
        changed_lib = true;
    }
    if let Some(on) = sync {
        if paired_pc(&c) && !r::list(&c, Some(&me)).map_err(err)?.iter().any(|x| r::overlaps(&x.phone, &path)) {
            let name = uf_core::phonedirs::name(&rel);
            r::save_rule(&c, &me, None, &path, &format!("~/{}", w::safe_name(&name)), &name, on).map_err(err)?;
            let _ = app.emit("sync-folders", ());
            crate::syncnet::wake(&app);
        }
    }
    uf_core::phonedirs::add_known(&c, &rel).map_err(err)?;
    if changed_lib {
        let _ = app.emit("library-changed", ());
        crate::syncnet::index_soon(&app);
    }
    Ok(())
}

/// Alle Ordner des Handys mit allen Dateien (wie beim Abgleich), höchstens 60 s alt
fn full_tree() -> Vec<TreeDir> {
    static CACHE: Mutex<Option<(Instant, Vec<TreeDir>)>> = parking_lot::const_mutex(None);
    if let Some((t, v)) = CACHE.lock().as_ref() {
        if t.elapsed() < Duration::from_secs(60) {
            return v.clone();
        }
    }
    let v = r::scan_tree(Path::new(r::PHONE_ROOT), 20000);
    *CACHE.lock() = Some((Instant::now(), v.clone()));
    v
}

/// Ohne „Alle Dateien“: nur die Medienordner der Bibliothek (relativ zum Speicher)
fn media_dirs(c: &Connection) -> anyhow::Result<Vec<TreeDir>> {
    let mut s = c.prepare("SELECT r.path, f.dir, COUNT(*), SUM(f.size) FROM file f JOIN root r ON r.id=f.root_id GROUP BY r.path, f.dir")?;
    let mut out: Vec<TreeDir> = vec![];
    for row in s.query_map([], |x| Ok((x.get::<_, String>(0)?, x.get::<_, String>(1)?, x.get::<_, i64>(2)?, x.get::<_, Option<i64>>(3)?)))? {
        let (root, dir, n, b) = row?;
        let full = if dir.is_empty() { root.trim_end_matches('/').to_string() } else { format!("{}/{dir}", root.trim_end_matches('/')) };
        if let Some(rel) = full.strip_prefix(r::PHONE_ROOT).map(|x| x.trim_start_matches('/').to_string()).filter(|x| !x.is_empty()) {
            out.push(TreeDir { path: rel, files: n, bytes: b.unwrap_or(0) });
        }
    }
    out.sort_by(|a, b| a.path.to_lowercase().cmp(&b.path.to_lowercase()));
    Ok(out)
}

/// Handy: Ordner-Schritt des Abgleichs. Liefert (angekommene/gesendete Dateien, Hinweis)
pub fn phone_step(app: &AppHandle, c: &Connection, me: &str, key: &[u8], host: &str) -> anyhow::Result<(usize, Option<String>, u64)> {
    let s = db::settings_all(c).unwrap_or_default();
    let all = all_files();
    // 1. Ordnerliste und Faehigkeiten
    // ohne „Alle Dateien“: Ordner mit Fotos/Videos laut Android (nicht nur die, die Unforget am Handy anzeigt)
    let ms = if all { vec![] } else { media_store() };
    let dirs = if all {
        r::scan_tree(Path::new(r::PHONE_ROOT), 20000)
    } else if !ms.is_empty() {
        let mut v: Vec<TreeDir> = ms.iter().map(|(p, n, b)| TreeDir { path: p.clone(), files: *n, bytes: *b }).collect();
        v.sort_by(|a, b| a.path.to_lowercase().cmp(&b.path.to_lowercase()));
        v
    } else {
        media_dirs(c)?
    };
    // neue Ordner, die am Handy noch nicht entschieden sind (am PC: „sichern?“)
    let new_dirs = uf_core::phonedirs::pending(c, me, &media_dirs_all()).map(|u| uf_core::phonedirs::for_pc(&u)).unwrap_or(Value::Null);
    let caps = serde_json::json!({
        "newDirs": new_dirs,
        // Version der App (von der Huelle; env!(CARGO_PKG_VERSION) waere hier die von uf-app)
        "ver": app.package_info().version, "allFiles": all, "free": free_space(),
        "rate": s.get("syncRate").cloned().unwrap_or(Value::Null), "syncFolders": s.get("syncFolders").cloned().unwrap_or(Value::Null),
        // 0.3: Live-Kanal (Dateilisten in Sekunden, einzelne Dateien übertragen)
        "list": true,
        // 0.3: am Handy wurde „Was soll gesichert werden?“ beantwortet
        "setupDone": s.get("syncSetupDone").cloned().unwrap_or(Value::Null),
        // in der Fotos-Leiste angeheftete Ordner (Vorschläge im Sync-Explorer am PC)
        "pinned": s.get("photoFolders").and_then(|v| v.get("pinned")).cloned().unwrap_or(Value::Null),
        // 0.4: wofuer der Speicher verwendet wird (Speicherbalken in „Handys“ am PC); nur mit „Alle Dateien“,
        // im Hintergrund berechnet und hoechstens 10 Minuten alt (beim ersten Mal noch leer)
        "storage": if all { uf_core::fileman::usage_cached(Path::new(r::PHONE_ROOT)).0.map(|u| serde_json::to_value(u).unwrap_or(Value::Null)).unwrap_or(Value::Null) } else { Value::Null },
    });
    let setup;
    match crate::syncnet::post(host, "tree", me, key, &serde_json::to_vec(&TreeMsg { dirs, caps })?, 60) {
        Ok(r) => {
            db::setting_set(c, "syncRulesPc", &serde_json::json!("ok"))?;
            let v = serde_json::from_slice::<Value>(&r).ok();
            setup = v.as_ref().and_then(|v| v.get("pending").and_then(Value::as_bool)) == Some(true);
            if let Some(on) = v.as_ref().and_then(|v| v.get("photosOn").and_then(Value::as_bool)) {
                db::setting_set(c, "syncPhotosPc", &serde_json::json!(on))?;
            }
            // 1.2.6: Ziel am PC/Server (ab 1.2.5 „target“, ab 1.2.6 „targetShow“); älterer PC sagt nichts → nichts zeigen
            let ok = v.as_ref().and_then(|v| v.get("target").and_then(Value::as_bool));
            let show = v.as_ref().and_then(|v| v.get("targetShow").and_then(Value::as_str)).map(str::to_string);
            db::setting_set(c, "syncTargetPc", &serde_json::json!(ok.map(|ok| serde_json::json!({ "ok": ok, "show": show }))))?;
        }
        Err(e) if e.to_string().contains("unbekannte Anfrage") => {
            uf_core::uflog!("abgleich", "Ordner: PC kennt keine Ordner-Regeln (aeltere Version)");
            db::setting_set(c, "syncRulesPc", &serde_json::json!("old"))?;
            return Ok((0, Some("pc-old".into()), 0));
        }
        Err(e) => return Err(e),
    }
    let always = !crate::syncnet::charging_only(&s);
    let plugged = always || crate::syncnet::charging();
    let mut sent = 0;
    let mut note = None;
    let t0 = Instant::now();
    let mut bytes_sent = 0u64;
    crate::syncnet::keep_screen(true);
    let tx_post = (host, me, key);
    let conn_lost = |e: &anyhow::Error| e.to_string().starts_with("PC nicht erreichbar");
    let res = (|| -> anyhow::Result<u64> {
        // 2./3. Erst zählen, was Regeln („laufend sichern“) und Übertragungen („einmal“) zu senden haben – damit der
        // gemeinsame Stand von Anfang an „x von y“ zeigt –, dann senden. Regeln senden nur beim Laden (außer „auch
        // ohne Ladekabel“); ohne Kabel wird nur gezählt (höchstens alle 10 Minuten neu), Übertragungen gehen immer.
        let rules = r::active(c, me)?;
        if !rules.is_empty() && !plugged {
            note = Some("charging".into());
        }
        let mut plans: Vec<DirPlan> = vec![];
        for rule in &rules {
            let owner = format!("rule:{}", rule.uid);
            let res = need_dir(c, me, key, host, &owner, &rule.phone, true, !plugged);
            // 1.2.6: PC/Server nimmt die Regel wieder an – alten Ablehnungsgrund an der Regel löschen
            if res.is_ok() {
                clear_error(c, me, &owner)?;
            }
            // 1.2.7 H-1: offene Dateien der Regel auch am Handy merken (sonst zeigt es „gesichert“, obwohl etwas fehlt)
            if let Ok(x) = &res {
                set_pending(c, me, &owner, x.as_ref().map(|p| p.count).unwrap_or(0))?;
            }
            match res {
                Ok(Some(p)) => plans.push(p),
                Ok(None) => {}
                Err(e) if conn_lost(&e) => return Err(e),
                // vom PC abgelehnt (z. B. kein Sicherungsordner): Grund an der Regel zeigen, die anderen laufen weiter
                Err(e) => {
                    uf_core::uflog!("abgleich", "Regel abgelehnt: {e}");
                    let mut p = r::progress(c, me, &owner)?.unwrap_or_default();
                    p.error = Some(e.to_string());
                    r::set_progress(c, me, &owner, &p)?;
                }
            }
        }
        for j in r::jobs(c, Some(me))?.into_iter().filter(|j| j.dir == "up" && !j.cancelled) {
            let owner = format!("job:{}", j.uid);
            let mut p = r::progress(c, me, &owner)?.unwrap_or_default();
            if matches!(p.state.as_str(), "done" | "cancelled" | "error") {
                continue;
            }
            p.state = "running".into();
            r::set_progress(c, me, &owner, &p)?;
            match need_dir(c, me, key, host, &owner, &j.src, false, false) {
                Ok(Some(pl)) => plans.push(pl),
                Ok(None) => job_done(c, me, &owner)?,
                Err(e) => {
                    job_failed(c, me, &owner, &e, conn_lost(&e))?;
                    if conn_lost(&e) {
                        return Err(e);
                    }
                }
            }
        }
        let now: u64 = plans.iter().filter(|p| plugged || !p.is_rule).map(|p| p.count as u64).sum();
        let left: u64 = plans.iter().filter(|p| !plugged && p.is_rule).map(|p| p.count as u64).sum();
        crate::transfer::plan(app, c, now, tx_post);
        for p in plans.iter().filter(|p| plugged || !p.is_rule) {
            match send_need(app, c, me, key, host, p, tx_post) {
                Ok((n, b, failed)) => {
                    sent += n;
                    bytes_sent += b;
                    if p.is_rule {
                        set_pending(c, me, &p.owner, p.count.saturating_sub(n))?;
                    }
                    match (failed, p.is_rule) {
                        (None, false) => job_done(c, me, &p.owner)?,
                        (None, true) => {}
                        // 1.2.7 H-1: Schreibfehler am PC (z. B. kein Schreibrecht) als Fehler melden, nicht als „fertig“
                        (Some(m), false) => job_failed(c, me, &p.owner, &anyhow::anyhow!(m), false)?,
                        (Some(m), true) => {
                            let mut pr = r::progress(c, me, &p.owner)?.unwrap_or_default();
                            pr.error = Some(m);
                            r::set_progress(c, me, &p.owner, &pr)?;
                        }
                    }
                }
                Err(e) if p.is_rule && !conn_lost(&e) => {
                    uf_core::uflog!("abgleich", "Regel abgelehnt: {e}");
                    let mut pr = r::progress(c, me, &p.owner)?.unwrap_or_default();
                    pr.error = Some(e.to_string());
                    r::set_progress(c, me, &p.owner, &pr)?;
                }
                Err(e) => {
                    if !p.is_rule {
                        job_failed(c, me, &p.owner, &e, conn_lost(&e))?;
                    }
                    if conn_lost(&e) {
                        return Err(e);
                    }
                }
            }
        }
        // 4. Fortschritt melden, Auftraege PC -> Handy holen
        let (n, b) = jobs_down(app, c, me, key, host, all)?;
        sent += n;
        bytes_sent += b;
        Ok(left)
    })();
    crate::syncnet::keep_screen(false);
    let _ = app.emit("sync-files", Value::Null);
    // Durchsatz merken (Schaetzung „Einmal kopieren“ am PC)
    let secs = t0.elapsed().as_secs_f64();
    if bytes_sent > 5_000_000 && secs > 1.0 {
        let _ = db::setting_set(c, "syncRate", &serde_json::json!((bytes_sent as f64 / secs) as u64));
    }
    uf_core::uflog!("abgleich", "Ordner: Dateien {sent}{}", note.as_deref().map(|n| format!(", {n}")).unwrap_or_default());
    let left = res?;
    // Einrichtung am PC offen: Hinweis am Handy, bald wieder fragen
    if setup {
        note = Some("setup".into());
    }
    Ok((sent, note, left))
}

/// 1.2.6: Ablehnungsgrund an einer Regel löschen (nur schreiben, wenn einer da ist)
fn clear_error(c: &Connection, me: &str, owner: &str) -> anyhow::Result<()> {
    if let Some(mut p) = r::progress(c, me, owner)?.filter(|p| p.error.is_some()) {
        p.error = None;
        r::set_progress(c, me, owner, &p)?;
    }
    Ok(())
}

/// 1.2.7 H-1: offene Dateien einer Regel am Handy (nur schreiben, wenn sich die Zahl ändert)
fn set_pending(c: &Connection, me: &str, owner: &str, n: usize) -> anyhow::Result<()> {
    let mut p = r::progress(c, me, owner)?.unwrap_or_default();
    if p.pending != Some(n as i64) {
        p.pending = Some(n as i64);
        r::set_progress(c, me, owner, &p)?;
    }
    Ok(())
}

fn job_done(c: &Connection, me: &str, owner: &str) -> anyhow::Result<()> {
    let mut p = r::progress(c, me, owner)?.unwrap_or_default();
    p.state = "done".into();
    r::set_progress(c, me, owner, &p)?;
    Ok(())
}

/// Übertragung gescheitert. Verbindung weg: später weiter. Vom PC abgelehnt (z. B. älterer PC kennt das Ziel nicht):
/// diese Übertragung ist gescheitert – nicht jede Minute neu versuchen und den Rest nicht aufhalten.
fn job_failed(c: &Connection, me: &str, owner: &str, e: &anyhow::Error, gone: bool) -> anyhow::Result<()> {
    let mut p = r::progress(c, me, owner)?.unwrap_or_default();
    p.error = Some(e.to_string());
    if !gone {
        p.state = "error".into();
        uf_core::uflog!("abgleich", "Uebertragung abgelehnt: {e}");
    }
    r::set_progress(c, me, owner, &p)?;
    Ok(())
}

/// Was eine Regel/Übertragung zu senden hat (vom PC erfragt)
struct DirPlan {
    owner: String,
    is_rule: bool,
    base: PathBuf,
    single: bool,
    files: Vec<FileInfo>,
    need: Vec<NeedItem>,
    /// so viele Dateien fehlen am PC (bei „nur zählen“ ohne die Liste selbst)
    count: usize,
}

/// Handy-Ordner einer Regel/Übertragung: PC fragen, was fehlt. count_only = ohne Ladekabel nur zählen (zwischengespeichert)
#[allow(clippy::too_many_arguments)]
fn need_dir(c: &Connection, me: &str, key: &[u8], host: &str, owner: &str, dir: &str, is_rule: bool, count_only: bool) -> anyhow::Result<Option<DirPlan>> {
    static COUNTS: Mutex<Option<std::collections::HashMap<String, (usize, Instant)>>> = parking_lot::const_mutex(None);
    if !r::allowed_phone_dir(dir, true) {
        anyhow::bail!("Ordner nicht erlaubt");
    }
    if count_only {
        if let Some((n, at)) = COUNTS.lock().as_ref().and_then(|m| m.get(owner).cloned()) {
            if at.elapsed() < Duration::from_secs(600) {
                return Ok(Some(DirPlan { owner: owner.into(), is_rule, base: PathBuf::from(dir), single: false, files: vec![], need: vec![], count: n }));
            }
        }
    }
    let base = Path::new(dir);
    // einzelne Datei als Quelle (Erweitert: einzelne Dateien übertragen) oder ein Ordner
    let single = base.is_file();
    if !single && !base.is_dir() {
        return Ok(None);
    }
    let mut files = if single {
        let name = base.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        std::fs::metadata(base)
            .map(|m| {
                let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0);
                vec![FileInfo { rel: name, size: m.len(), mtime, qh: None }]
            })
            .unwrap_or_default()
    } else {
        r::list_files(base)
    };
    if is_rule {
        // 1.2.7: so viele Dateien sieht die Regel wirklich (ohne „Alle Dateien“ kann das weniger sein, als der MediaStore
        // zählt) – die Zeile am Handy vergleicht damit, statt „gesichert“ zu behaupten
        let mut p = r::progress(c, me, owner)?.unwrap_or_default();
        if p.files != Some(files.len() as i64) {
            p.files = Some(files.len() as i64);
            r::set_progress(c, me, owner, &p)?;
        }
        // eingelesene Fotos: Inhalts-Hash mitschicken (was der PC schon hat, kommt nicht doppelt)
        let qh = r::library_hashes(c, dir)?;
        for f in &mut files {
            f.qh = qh.get(&f.rel).cloned();
        }
    }
    let mut need = vec![];
    for (i, part) in files.chunks(2000).enumerate() {
        let m = NeedMsg { owner: owner.into(), files: part.to_vec(), first: i == 0 };
        let rep: NeedReply = serde_json::from_slice(&crate::syncnet::post(host, "need", me, key, &serde_json::to_vec(&m)?, 120)?)?;
        need.extend(rep.need);
    }
    if !is_rule {
        let mut p = r::progress(c, me, owner)?.unwrap_or_default();
        p.files = Some(files.len() as i64);
        p.bytes = Some(files.iter().map(|f| f.size as i64).sum());
        p.done_files = (files.len() - need.len()) as i64;
        r::set_progress(c, me, owner, &p)?;
    }
    COUNTS.lock().get_or_insert_with(Default::default).insert(owner.into(), (need.len(), Instant::now()));
    let count = need.len();
    Ok(Some(DirPlan { owner: owner.into(), is_rule, base: base.to_path_buf(), single, files, need, count }))
}

/// so viele Dateien gleichzeitig (0.3.0): eine nach der anderen ließ die Leitung zwischen den Dateien leer laufen
/// (Lesen am Handy, Antwort des PCs abwarten); drei Fäden halten sie voll, ohne Handy oder PC zu überlasten
const PARALLEL: usize = 3;

/// Die fehlenden Dateien einer Regel/Übertragung senden; jede Datei zählt im gemeinsamen Stand
fn send_need(app: &AppHandle, _c: &Connection, me: &str, key: &[u8], host: &str, p: &DirPlan, tx_post: (&str, &str, &[u8])) -> anyhow::Result<(usize, u64, Option<String>)> {
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    let by: std::collections::HashMap<&str, &FileInfo> = p.files.iter().map(|f| (f.rel.as_str(), f)).collect();
    let total = p.need.len();
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let (n, bytes) = (AtomicUsize::new(0), AtomicU64::new(0));
    // Verbindung weg: alle Fäden hören auf, der Abgleich endet mit diesem Grund (später weiter)
    let lost: Mutex<Option<String>> = parking_lot::const_mutex(None);
    let db_err: Mutex<Option<anyhow::Error>> = parking_lot::const_mutex(None);
    // vom PC abgelehnte bzw. nicht lesbare Dateien: Anzahl und erster Grund
    let rejected: Mutex<(usize, Option<String>)> = parking_lot::const_mutex((0, None));
    // Fortschritt einer Übertragung („einmal“): lesen-ändern-schreiben nicht gleichzeitig
    let prog = parking_lot::const_mutex(());
    let workers = if total >= 4 { PARALLEL } else { 1 };
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                let work = || -> anyhow::Result<()> {
                    let c = app.state::<AppState>().db.conn()?;
                    loop {
                        // auch angehalten aus der Benachrichtigung bzw. Zeitlimit von Android (bg.rs)
                        if stop.load(Ordering::Relaxed) || crate::bg::stopped() {
                            return Ok(());
                        }
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= total {
                            return Ok(());
                        }
                        let it = &p.need[i];
                        let _ = app.emit("sync-files", (i, total));
                        // Auftrag inzwischen abgebrochen bzw. Regel ausgeschaltet (am Handy oder am PC)? dann aufhören
                        if let Some(uid) = p.owner.strip_prefix("job:") {
                            if r::job(&c, me, uid)?.map(|j| j.cancelled).unwrap_or(true) {
                                stop.store(true, Ordering::Relaxed);
                                return Ok(());
                            }
                        }
                        if i % 20 == 0 {
                            if let Some(uid) = p.owner.strip_prefix("rule:") {
                                if !r::active(&c, me)?.iter().any(|x| x.uid == uid) {
                                    stop.store(true, Ordering::Relaxed);
                                    return Ok(());
                                }
                            }
                        }
                        let Some(f) = by.get(it.rel.as_str()) else {
                            crate::transfer::step(app, tx_post);
                            continue;
                        };
                        let path = if p.single { p.base.clone() } else { p.base.join(&f.rel) };
                        let res = send_file(host, me, key, &p.owner, &path, f, it.offset, &mut || crate::transfer::alive(app, tx_post));
                        crate::transfer::step(app, tx_post);
                        match res {
                            Ok(()) => {
                                n.fetch_add(1, Ordering::Relaxed);
                                bytes.fetch_add(f.size - it.offset, Ordering::Relaxed);
                                if !p.is_rule {
                                    let _g = prog.lock();
                                    let mut pr = r::progress(&c, me, &p.owner)?.unwrap_or_default();
                                    pr.done_files += 1;
                                    pr.done_bytes += f.size as i64;
                                    r::set_progress(&c, me, &p.owner, &pr)?;
                                }
                            }
                            Err(w::PostErr::Connection(m)) => {
                                lost.lock().get_or_insert(m);
                                stop.store(true, Ordering::Relaxed);
                                return Ok(());
                            }
                            // abgelehnt oder nicht lesbar: auslassen (ohne Namen ins Protokoll)
                            // 1.2.7 H-1: merken – sonst endet der Auftrag als „fertig“ und das Handy meldet „alles gesichert“
                            Err(w::PostErr::Rejected(m)) => {
                                uf_core::uflog!("abgleich", "Datei ausgelassen: {m}");
                                let mut rj = rejected.lock();
                                rj.0 += 1;
                                rj.1.get_or_insert(m);
                            }
                        }
                    }
                };
                if let Err(e) = work() {
                    stop.store(true, Ordering::Relaxed);
                    db_err.lock().get_or_insert(e);
                }
            });
        }
    });
    if let Some(m) = lost.lock().take() {
        anyhow::bail!("{m}");
    }
    if let Some(e) = db_err.lock().take() {
        return Err(e);
    }
    let _ = app.emit("sync-files", (total, total));
    let (k, m) = rejected.into_inner();
    // die Oberfläche setzt „Nicht übertragen:“ bzw. „Fehler:“ davor
    let failed = m.map(|m| if k > 1 { format!("{m} ({k} Dateien)") } else { m });
    Ok((n.into_inner(), bytes.into_inner(), failed))
}

#[allow(clippy::too_many_arguments)]
fn send_file(host: &str, me: &str, key: &[u8], owner: &str, path: &Path, f: &FileInfo, offset: u64, alive: &mut dyn FnMut()) -> Result<(), w::PostErr> {
    use std::io::{Read, Seek, SeekFrom};
    let rej = |e: std::io::Error| w::PostErr::Rejected(format!("nicht lesbar ({})", e.kind()));
    let mut file = std::fs::File::open(path).map_err(rej)?;
    let mut off = offset;
    file.seek(SeekFrom::Start(off)).map_err(rej)?;
    let mut buf = vec![0u8; w::CHUNK];
    loop {
        let t = Instant::now();
        let mut n = 0;
        while n < buf.len() {
            let k = file.read(&mut buf[n..]).map_err(rej)?;
            if k == 0 {
                break;
            }
            n += k;
        }
        crate::transfer::meter_read(t.elapsed());
        let h = FPut { owner: owner.into(), rel: f.rel.clone(), size: f.size, mtime: f.mtime, offset: off };
        let body = pack(&h, &buf[..n]).map_err(|e| w::PostErr::Rejected(e.to_string()))?;
        let t = Instant::now();
        crate::syncnet::post_w(host, "fput", me, key, &body, 120)?;
        crate::transfer::meter_net(t.elapsed(), n as u64);
        alive();
        off += n as u64;
        if off >= f.size || n == 0 {
            crate::transfer::meter_file();
            return Ok(());
        }
    }
}

/// Fortschritt der Auftraege melden; Auftraege PC -> Handy ausfuehren
fn jobs_down(app: &AppHandle, c: &Connection, me: &str, key: &[u8], host: &str, all: bool) -> anyhow::Result<(usize, u64)> {
    let report = |c: &Connection| -> anyhow::Result<JobsReply> {
        let progress: Vec<(String, Progress)> = r::jobs(c, Some(me))?.into_iter().filter_map(|j| r::progress(c, me, &format!("job:{}", j.uid)).ok().flatten().map(|p| (j.uid, p))).collect();
        Ok(serde_json::from_slice(&crate::syncnet::post(host, "jobs", me, key, &serde_json::to_vec(&JobsMsg { progress })?, 120)?)?)
    };
    let rep = report(c)?;
    let (mut n, mut bytes) = (0, 0u64);
    let mut scanned = vec![];
    for dj in rep.down {
        let owner = format!("job:{}", dj.uid);
        let Some(j) = r::job(c, me, &dj.uid)? else { continue };
        if j.cancelled {
            continue;
        }
        let mut p = r::progress(c, me, &owner)?.unwrap_or_default();
        if matches!(p.state.as_str(), "done" | "cancelled" | "nospace" | "error") {
            continue;
        }
        p.files = Some(dj.files.len() as i64);
        p.bytes = Some(dj.bytes as i64);
        // Ziel pruefen: unter dem Speicher, nicht Android/data|obb; ohne „Alle Dateien“ nur Download/Unforget
        let ok = r::allowed_phone_dir(&dj.dst, false) && (all || uf_core::syncrules::overlaps(r::PHONE_DOWNLOAD, &dj.dst) && dj.dst.len() >= r::PHONE_DOWNLOAD.len());
        if !ok {
            p.state = "error".into();
            p.error = Some("Ziel am Handy nicht erlaubt".into());
            r::set_progress(c, me, &owner, &p)?;
            continue;
        }
        if let Some(free) = free_space() {
            if (free as f64) < dj.bytes as f64 * 1.05 {
                p.state = "nospace".into();
                r::set_progress(c, me, &owner, &p)?;
                continue;
            }
        }
        p.state = "running".into();
        r::set_progress(c, me, &owner, &p)?;
        let dst = PathBuf::from(&dj.dst);
        let total = dj.files.len();
        for (i, f) in dj.files.iter().enumerate() {
            let _ = app.emit("sync-files", (i, total));
            let mut off = r::down_offset(&dst, &dj.uid, &f.rel, f.size);
            let done = loop {
                let g = FGet { uid: dj.uid.clone(), rel: f.rel.clone(), offset: off };
                let data = crate::syncnet::post(host, "fget", me, key, &serde_json::to_vec(&g)?, 120)?;
                let (h, b): (FGetHead, &[u8]) = unpack(&data)?;
                if let Some(path) = r::receive_down(&dst, &dj.uid, &f.rel, h.total, off, b)? {
                    break path;
                }
                anyhow::ensure!(!b.is_empty(), "Datei unvollstaendig");
                off += b.len() as u64;
            };
            scanned.push(done.to_string_lossy().to_string());
            n += 1;
            bytes += f.size;
            p.done_files += 1;
            p.done_bytes += f.size as i64;
            r::set_progress(c, me, &owner, &p)?;
        }
        p.state = "done".into();
        r::set_progress(c, me, &owner, &p)?;
    }
    if !scanned.is_empty() {
        scan_files(scanned);
        crate::syncnet::index_soon(app);
    }
    // Endstand melden
    if n > 0 {
        let _ = report(c);
    }
    Ok((n, bytes))
}

// ---------- Befehle (PC und Handy) ----------
fn me_or(c: &Connection, device: Option<String>) -> R<String> {
    match device {
        Some(d) if !d.is_empty() => Ok(d),
        _ => uf_core::changes::device(c).map_err(err),
    }
}

/// Vorschlaege der Einfach-Ansicht (Anzeigename, Handy-Ordner relativ zum Speicher – der erste vorhandene)
/// Nur die wichtigsten Ordner (Konzept Bedienung): Kamera, WhatsApp, Screenshots, Download, Dokumente – dazu, was am
/// Handy angeheftet ist. Alles andere (auch der Sammelordner „Pictures“) steht unter „Erweitert“.
const SUGGEST: [(&str, &[&str]); 5] = [
    ("Kamera", &["DCIM/Camera"]),
    ("WhatsApp", &[WA_NEW, WA_OLD]),
    ("Screenshots", &["Pictures/Screenshots", "DCIM/Screenshots"]),
    ("Download", &["Download"]),
    ("Dokumente", &["Documents"]),
];
/// WhatsApp: neue und alte Ablage – in Einfach eine Zeile (beide, wenn es beide gibt)
const WA_NEW: &str = "Android/media/com.whatsapp/WhatsApp/Media";
const WA_OLD: &str = "WhatsApp/Media";

/// Name einer Regel: die Namen der Vorschlaege („Dokumente“) nur fuer genau ihren Ordner – fuer Unterordner
/// (Documents/UF-Test) der Name des Unterordners
fn rule_name(phone: &str, name: &str) -> String {
    let rel = phone.strip_prefix(r::PHONE_ROOT).unwrap_or(phone).trim_matches('/');
    let own = SUGGEST.iter().any(|(n, ps)| (*n == name || format!("{n} (alt)") == name) && ps.iter().any(|p| p.eq_ignore_ascii_case(rel)));
    let generic = SUGGEST.iter().any(|(n, _)| *n == name || format!("{n} (alt)") == name);
    if name.trim().is_empty() || generic && !own {
        uf_core::phonedirs::name(rel)
    } else {
        name.to_string()
    }
}

/// Handy-Fotos: gesperrt, solange die Einrichtung am PC offen ist oder „Alle übrigen Foto-Ordner“ abgewählt ist
pub fn photos_blocked(c: &Connection, dev: &str) -> bool {
    let flag = |k: String| db::setting_get(c, &k).ok().flatten().and_then(|v| v.as_bool());
    flag(format!("setupPending:{dev}")) == Some(true) || flag(format!("photosOn:{dev}")) == Some(false)
}

/// Alles fuer die Ansicht „Ordner“ eines Handys (PC) bzw. die eigene Liste (Handy, device leer)
#[uf_cmd::command]
pub async fn folders_view(state: State<'_, AppState>, device: Option<String>) -> R<Value> {
    let c = state.db.conn().map_err(err)?;
    let dev = me_or(&c, device)?;
    let prog = r::all_progress(&c, &dev).map_err(err)?;
    let rules: Vec<Value> = r::list(&c, Some(&dev))
        .map_err(err)?
        .into_iter()
        .map(|x| {
            let p = prog.get(&format!("rule:{}", x.uid)).cloned();
            let mut v = serde_json::to_value(&x).unwrap_or_default();
            v["name"] = Value::from(rule_name(&x.phone, &x.name));
            v["progress"] = serde_json::to_value(p).unwrap_or_default();
            v
        })
        .collect();
    let jobs: Vec<Value> = r::jobs(&c, Some(&dev))
        .map_err(err)?
        .into_iter()
        .map(|x| {
            let p = prog.get(&format!("job:{}", x.uid)).cloned();
            let mut v = serde_json::to_value(&x).unwrap_or_default();
            v["progress"] = serde_json::to_value(p).unwrap_or_default();
            v
        })
        .collect();
    let (mut tree, mut tree_at, mut caps) = r::tree(&c, &dev).map_err(err)?;
    let me = uf_core::changes::device(&c).map_err(err)?;
    let own = dev == me;
    if own && (cfg!(mobile) || std::env::var("UNFORGET_PHONE_DIRS").is_ok()) {
        // am Handy selbst: Ordner mit Fotos/Videos laut Android bzw. der eigenen Bibliothek, Fähigkeiten aus den Einstellungen
        // mit „Zugriff auf alle Dateien“ zählt alles, was gesichert wird – alle Dateiarten (Fund 7/G: „Download 6“,
        // obwohl dort Dutzende PDFs liegen); sonst nur Fotos/Videos laut Android. Liste höchstens 60 s alt.
        let full = if all_files() { crate::async_runtime::spawn_blocking(full_tree).await.map_err(err)? } else { vec![] };
        let ms = if full.is_empty() { crate::async_runtime::spawn_blocking(media_store).await.map_err(err)? } else { vec![] };
        tree = if !full.is_empty() { full } else if ms.is_empty() { media_dirs(&c).map_err(err)? } else { ms.into_iter().map(|(p, n, b)| TreeDir { path: p, files: n, bytes: b }).collect() };
        tree.sort_by(|a, b| a.path.to_lowercase().cmp(&b.path.to_lowercase()));
        tree_at = Some(db::now_ms());
        let s = db::settings_all(&c).unwrap_or_default();
        caps = serde_json::json!({
            "allFiles": all_files(), "list": true,
            "syncFolders": s.get("syncFolders").cloned().unwrap_or(Value::Null),
            "pinned": s.get("photoFolders").and_then(|v| v.get("pinned")).cloned().unwrap_or(Value::Null),
            "newDirs": uf_core::phonedirs::pending(&c, &me, &media_dirs_all()).map(|u| uf_core::phonedirs::for_pc(&u)).unwrap_or(Value::Null),
        });
    }
    // 1.2.6: Mitglied – ein Ziel ohne sein Schreibrecht (z. B. das globale Ziel des Verwalters) gilt als keins: dort
    // würde nichts übertragen; „Wohin sichern?“ bietet seine beschreibbaren Freigaben an
    let member = uf_core::nas::current().filter(|s| !s.admin);
    let writable = |p: &PathBuf| member.as_ref().is_none_or(|s| s.writes(&p.to_string_lossy()));
    let base = w::phone_base(&c, &dev).map_err(err)?.filter(writable);
    // 1.2.5: Ziel im Datenordner – dort wird nicht gesichert, die Oberfläche fordert ein anderes an
    let target_in_data = base.as_deref().is_some_and(|p| uf_core::synctarget::in_data_dir(&c, p));
    // 1.2.6 G: Anzeige „Freigabe › Unterordner“ (auch für Handys anderer Konten, deren Freigabe der Verwalter nicht listet)
    let target_show_txt = base.as_deref().map(|p| target_show(&c, p));
    let target = base.map(|t| t.to_string_lossy().to_string());
    // 1.2.6: Grundziel dieses Handys (ohne Handy-Ordner) und ob „Ändern“ nur dieses Handy betrifft (kind „phone“):
    // festgehalten, eigene Freigabe des Besitzers, Mitglied, oder (Verwalter) Handy eines anderen Kontos
    let own_base = w::base_of(&c, &dev).map_err(err)?.filter(writable);
    let base_show = own_base.as_deref().map(|p| target_show(&c, p));
    let owner = uf_core::nas::phone_owner(&c, &dev).map_err(err)?;
    let per_phone = db::setting_get(&c, &format!("phoneBase:{dev}")).map_err(err)?.is_some()
        || owner.map(|a| uf_core::nas::personal_share(&c, a)).transpose().map_err(err)?.flatten().is_some()
        || uf_core::nas::current().is_some_and(|s| !s.admin || owner.is_some_and(|a| a != s.account));
    // vorhanden = der Ordner selbst oder ein Unterordner steht in der Liste (ohne „Alle Dateien“ meldet das Handy nur
    // Ordner mit Fotos, z. B. …/WhatsApp/Media/WhatsApp Images, nicht …/Media selbst)
    let has = |p: &str| {
        let pl = p.to_lowercase();
        tree.iter().any(|d| {
            let dl = d.path.to_lowercase();
            dl == pl || dl.starts_with(&format!("{pl}/"))
        })
    };
    // je Zeile: Anzeigename und ein oder mehrere Handy-Ordner (WhatsApp: neue und alte Ablage in einer Zeile)
    let mut picks: Vec<(String, Vec<String>)> = SUGGEST
        .iter()
        .filter_map(|(name, paths)| {
            let found: Vec<String> = if *name == "WhatsApp" { paths.iter().filter(|p| has(p)).map(|p| p.to_string()).collect() } else { paths.iter().find(|p| has(p)).map(|p| vec![p.to_string()]).unwrap_or_default() };
            (!found.is_empty()).then(|| (name.to_string(), found))
        })
        .collect();
    // dazu, was am Handy in der Fotos-Leiste angeheftet ist (Handy meldet es in caps.pinned)
    for p in caps.get("pinned").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        let Some(rel) = p.strip_prefix(r::PHONE_ROOT).map(|x| x.trim_matches('/').to_string()) else { continue };
        if !rel.is_empty() && has(&rel) && !picks.iter().any(|(_, x)| x.iter().any(|x| x.eq_ignore_ascii_case(&rel))) {
            picks.push((uf_core::phonedirs::name(&rel), vec![rel]));
        }
    }
    let suggestions: Vec<Value> = picks
        .into_iter()
        .map(|(name, ps)| {
            let n = ps.len();
            let phones: Vec<Value> = ps
                .iter()
                .map(|p| {
                    let phone = format!("{}/{p}", r::PHONE_ROOT);
                    // Name der Regel: bei zwei WhatsApp-Ablagen die alte mit „(alt)“ (eigenes Ziel)
                    let rn = if n > 1 && p == WA_OLD { format!("{name} (alt)") } else { name.clone() };
                    serde_json::json!({ "phone": phone, "name": rn, "hint": r::overlap_hint(&c, &dev, &phone, None).ok().flatten() })
                })
                .collect();
            serde_json::json!({ "name": name, "phone": phones[0]["phone"], "hint": phones[0]["hint"], "phones": phones })
        })
        .collect();
    // neue Ordner am Handy, die dort noch nicht entschieden sind und hier noch keine Regel haben („sichern?“)
    let all_rules = r::list(&c, Some(&dev)).map_err(err)?;
    let new_dirs: Vec<Value> = caps
        .get("newDirs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|x| x.get("path").and_then(Value::as_str).is_some_and(|p| !all_rules.iter().any(|ru| r::overlaps(&ru.phone, p))))
        .cloned()
        .collect();
    let flag = |k: String| db::setting_get(&c, &k).ok().flatten().and_then(|v| v.as_bool());
    Ok(serde_json::json!({
        "device": dev, "rules": rules, "jobs": jobs, "tree": tree, "treeAt": tree_at, "caps": caps, "target": target, "targetShow": target_show_txt, "targetInData": target_in_data,
        "base": own_base.map(|b| b.to_string_lossy().to_string()), "baseShow": base_show, "baseKind": if per_phone { "phone" } else { "photos" },
        "suggestions": suggestions, "newDirs": new_dirs, "pcState": db::setting_get(&c, "syncRulesPc").ok().flatten(),
        "pending": flag(format!("setupPending:{dev}")) == Some(true),
        // 1.2.6: am Handy: wohin der PC/Server sichert ({ok, show}, null = unbekannt)
        "pcTarget": if own && cfg!(mobile) { db::setting_get(&c, "syncTargetPc").ok().flatten() } else { None },
        // am Handy selbst: frühere Fotosicherung an, wenn hier „Fotos senden“ an ist und der PC sie für dieses Handy nicht
        // abgewählt hat (der PC sagt es beim Abgleich; ein älterer PC ohne Ordner-Regeln sichert alles)
        "photosOn": if own && cfg!(mobile) {
            // (was ein früherer PC dazu gesagt hat, gilt bei einem älteren PC nicht – der nimmt alle Fotos)
            let old_pc = db::setting_get(&c, "syncRulesPc").ok().flatten().and_then(|v| v.as_str().map(|s| s == "old")).unwrap_or(false);
            flag("syncPhotos".into()) != Some(false) && (old_pc || flag("syncPhotosPc".into()).unwrap_or(false))
        } else {
            flag(format!("photosOn:{dev}")) != Some(false)
        },
        "own": own,
        "layout": db::setting_get(&c, "syncLayout").ok().flatten(),
        // Unforget am Handy gerade offen und verbunden (Live-Kanal)?
        "live": crate::live::online(&dev),
    }))
}

/// PC: Einrichtung eines neu gekoppelten Handys abgeschlossen („Übernehmen“) – ab jetzt wird gesendet
#[uf_cmd::command]
pub async fn folders_setup_done(app: AppHandle, state: State<'_, AppState>, device: String) -> R<()> {
    let c = state.db.conn().map_err(err)?;
    db::setting_set(&c, &format!("setupPending:{device}"), &serde_json::json!(false)).map_err(err)?;
    crate::live::nudge(&device);
    let _ = app.emit("sync-folders", ());
    Ok(())
}

/// PC: „Alle übrigen Foto-Ordner“ dieses Handys sichern (bisherige Fotosicherung) an/aus
#[uf_cmd::command]
pub async fn photos_set(app: AppHandle, state: State<'_, AppState>, device: String, on: bool) -> R<()> {
    let c = state.db.conn().map_err(err)?;
    db::setting_set(&c, &format!("photosOn:{device}"), &serde_json::json!(on)).map_err(err)?;
    crate::live::nudge(&device);
    let _ = app.emit("sync-folders", ());
    Ok(())
}

/// PC: Handys mit offener Einrichtung (nach dem Koppeln öffnet sich der Sync-Explorer)
#[uf_cmd::command]
pub async fn folders_pending(state: State<'_, AppState>) -> R<Vec<String>> {
    let c = state.db.conn().map_err(err)?;
    // 0.4 Server, Mitglied: nur eigene Handys
    let mine = match uf_core::nas::current().filter(|s| !s.admin) {
        Some(s) => Some(uf_core::nas::phones_of(&c, s.account).map_err(err)?),
        None => None,
    };
    Ok(w::peers(&c)
        .map_err(err)?
        .into_iter()
        .filter(|p| mine.as_ref().is_none_or(|m| m.contains(&p.device)))
        .filter(|p| p.role == "phone" && db::setting_get(&c, &format!("setupPending:{}", p.device)).ok().flatten().and_then(|v| v.as_bool()) == Some(true))
        .map(|p| p.device)
        .collect())
}

/// Ziel-Vorschlag fuer eine neue Regel: <Zielordner>/<Handy>/<Name>, gibt es den schon: „<Name> (2)“
fn default_target(c: &Connection, dev: &str, name: &str) -> R<String> {
    let Some(base) = w::phone_base(c, dev).map_err(err)? else {
        return Ok(format!("~/{}", w::safe_name(name)));
    };
    let used: Vec<String> = r::list(c, Some(dev)).map_err(err)?.into_iter().map(|x| library::norm_path(&x.pc)).collect();
    let mut p = base.join(w::safe_name(name));
    let mut k = 1;
    while used.contains(&library::norm_path(&p.to_string_lossy())) {
        k += 1;
        p = base.join(format!("{} ({k})", w::safe_name(name)));
    }
    Ok(p.to_string_lossy().to_string())
}

/// Regel anlegen/aendern. pc leer = Vorschlag (am Handy: im Zielordner des PCs)
#[uf_cmd::command]
pub async fn rule_save(app: AppHandle, state: State<'_, AppState>, device: Option<String>, uid: Option<String>, phone: String, pc: Option<String>, name: String, on: bool) -> R<String> {
    let c = state.db.conn().map_err(err)?;
    let dev = me_or(&c, device)?;
    let name = rule_name(&phone, &name);
    let pc = match pc.filter(|p| !p.trim().is_empty()) {
        Some(p) => {
            // 1.2.6: am Server ein neues/geändertes Ziel nur in Freigaben mit Schreibrecht (Ein/Aus einer alten Regel bleibt)
            let old = uid.as_deref().and_then(|u| r::rule(&c, &dev, u).ok().flatten()).map(|x| library::norm_path(&x.pc));
            if Path::new(p.trim()).is_absolute() && old.as_deref() != Some(library::norm_path(p.trim()).as_str()) {
                uf_core::fileman::allow_share_write(p.trim()).map_err(err)?;
            }
            p
        }
        None => default_target(&c, &dev, &name)?,
    };
    let id = r::save_rule(&c, &dev, uid.as_deref(), &phone, &pc, &name, on).map_err(err)?;
    tell(&app, &dev);
    let _ = app.emit("sync-folders", ());
    let _ = app.emit("library-changed", ());
    Ok(id)
}

#[uf_cmd::command]
pub async fn rule_remove(app: AppHandle, state: State<'_, AppState>, device: Option<String>, uid: String) -> R<()> {
    let c = state.db.conn().map_err(err)?;
    let dev = me_or(&c, device)?;
    r::remove_rule(&c, &dev, &uid).map_err(err)?;
    tell(&app, &dev);
    let _ = app.emit("sync-folders", ());
    Ok(())
}

/// Regel/Übertragung geändert: am PC das Handy anstoßen (Live-Kanal, in Sekunden, solange Unforget dort offen ist);
/// am Handy die Änderung gleich zum PC schicken – auch während ein Abgleich gerade Dateien überträgt
fn tell(app: &AppHandle, dev: &str) {
    crate::live::nudge(dev);
    crate::syncnet::exchange_soon(app);
}

/// Hinweis bei Ueberlappung (Einfach-Haken, Ziehen) – ohne etwas anzulegen
#[uf_cmd::command]
pub async fn rule_hint(state: State<'_, AppState>, device: Option<String>, phone: String) -> R<Option<String>> {
    let c = state.db.conn().map_err(err)?;
    let dev = me_or(&c, device)?;
    r::overlap_hint(&c, &dev, &phone, None).map_err(err)
}

#[uf_cmd::command]
pub async fn job_add(app: AppHandle, state: State<'_, AppState>, device: Option<String>, dir: String, src: String, dst: String, name: Option<String>) -> R<String> {
    let c = state.db.conn().map_err(err)?;
    let dev = me_or(&c, device)?;
    // 1.2.6: am Server Ziel am PC nur mit Schreibrecht, Quelle am PC mit Leserecht (Freigaben des Kontos)
    match dir.as_str() {
        "up" if Path::new(dst.trim()).is_absolute() => {
            uf_core::fileman::allow_share_write(dst.trim()).map_err(err)?;
        }
        "down" => {
            uf_core::fileman::allow_share(src.trim(), false).map_err(err)?;
        }
        _ => {}
    }
    let id = r::add_job(&c, &dev, &dir, &src, &dst, name.as_deref().unwrap_or_default()).map_err(err)?;
    tell(&app, &dev);
    let _ = app.emit("sync-folders", ());
    Ok(id)
}

#[uf_cmd::command]
pub async fn job_cancel(app: AppHandle, state: State<'_, AppState>, device: Option<String>, uid: String, forget: Option<bool>) -> R<()> {
    let c = state.db.conn().map_err(err)?;
    let dev = me_or(&c, device)?;
    if forget.unwrap_or(false) {
        r::forget_job(&c, &dev, &uid).map_err(err)?;
    } else {
        r::cancel_job(&c, &dev, &uid).map_err(err)?;
    }
    tell(&app, &dev);
    let _ = app.emit("sync-folders", ());
    Ok(())
}

/// Groesse, geschaetzte Dauer und freier Platz am Ziel fuer „Einmal kopieren“ (Rueckfrage ab 2 GB)
#[uf_cmd::command]
pub async fn job_estimate(state: State<'_, AppState>, device: Option<String>, dir: String, src: String, dst: String) -> R<Value> {
    let c = state.db.conn().map_err(err)?;
    let dev = me_or(&c, device)?;
    let (tree, _, caps) = r::tree(&c, &dev).map_err(err)?;
    let (files, bytes, free) = if dir == "up" {
        let rel = src.strip_prefix(r::PHONE_ROOT).unwrap_or(&src).trim_matches('/').to_lowercase();
        let sub: Vec<&TreeDir> = tree.iter().filter(|d| { let p = d.path.to_lowercase(); p == rel || p.starts_with(&format!("{rel}/")) }).collect();
        (sub.iter().map(|d| d.files).sum::<i64>(), sub.iter().map(|d| d.bytes).sum::<i64>(), uf_core::platform::free_space(Path::new(&dst)).map(|x| x as i64))
    } else {
        let src2 = src.clone();
        let l = crate::async_runtime::spawn_blocking(move || r::list_files(Path::new(&src2))).await.map_err(err)?;
        (l.len() as i64, l.iter().map(|f| f.size as i64).sum(), caps.get("free").and_then(Value::as_i64))
    };
    let rate = caps.get("rate").and_then(Value::as_f64).filter(|x| *x > 0.0).unwrap_or(5_000_000.0);
    Ok(serde_json::json!({ "files": files, "bytes": bytes, "secs": (bytes as f64 / rate).round(), "free": free }))
}

/// PC: Unterordner eines Ordners (Erweitert, rechte Spalte); ohne Pfad: Startpunkte (Zielordner, Bibliothek, Laufwerke)
#[uf_cmd::command]
pub async fn pc_dirs(state: State<'_, AppState>, path: Option<String>) -> R<Value> {
    let c = state.db.conn().map_err(err)?;
    // 0.4 Server, Mitglied: nur die eigenen Freigaben (Startpunkte) und Ordner darin.
    // 1.2.6: auch Verwalter – am Server nie „/“, Datenordner oder Bibliotheksordner außerhalb der Freigaben
    if uf_core::nas::current().is_some() {
        match path.as_deref().filter(|p| !p.trim().is_empty()) {
            None => {
                let starts: Vec<Value> = uf_core::fileman::server_shares(false).into_iter().map(|p| serde_json::json!({ "name": p.name, "path": p.path, "kind": "share", "write": p.level >= uf_core::nas::WRITE })).collect();
                return Ok(serde_json::json!({ "path": null, "dirs": starts }));
            }
            Some(p) => {
                uf_core::fileman::allow_share(p, false).map_err(err)?;
            }
        }
    }
    let Some(p) = path.filter(|p| !p.trim().is_empty()) else {
        let mut starts: Vec<Value> = vec![];
        if let Some(t) = w::sync_target(&c).map_err(err)? {
            starts.push(serde_json::json!({ "name": t.to_string_lossy(), "path": t.to_string_lossy(), "kind": "target" }));
        }
        for root in library::roots(&c).map_err(err)? {
            starts.push(serde_json::json!({ "name": root.path, "path": root.path, "kind": "library", "online": w::reachable(Path::new(&root.path)) }));
        }
        #[cfg(windows)]
        for l in b'C'..=b'Z' {
            let d = format!("{}:\\", l as char);
            if Path::new(&d).exists() {
                starts.push(serde_json::json!({ "name": d, "path": d, "kind": "drive" }));
            }
        }
        return Ok(serde_json::json!({ "path": null, "dirs": starts }));
    };
    let p2 = p.clone();
    // Ordner und Dateien (Erweitert wie ein Zwei-Fenster-Dateimanager): Name, Größe, Änderungszeit
    let (dirs, files, total, bytes) = crate::async_runtime::spawn_blocking(move || {
        let mtime = |m: &std::fs::Metadata| m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64);
        let mut dirs: Vec<(String, String, Option<i64>)> = vec![];
        let mut files: Vec<(String, String, u64, Option<i64>)> = vec![];
        let (mut total, mut bytes) = (0u64, 0u64);
        if let Ok(rd) = std::fs::read_dir(&p2) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.starts_with('.') || n.starts_with('$') {
                    continue;
                }
                let Ok(m) = e.metadata() else { continue };
                let p = e.path().to_string_lossy().to_string();
                if m.is_dir() {
                    dirs.push((n, p, mtime(&m)));
                } else {
                    total += 1;
                    bytes += m.len();
                    if files.len() < crate::live::LIST_MAX {
                        files.push((n, p, m.len(), mtime(&m)));
                    }
                }
            }
        }
        dirs.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        files.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        (dirs, files, total, bytes)
    })
    .await
    .map_err(err)?;
    let parent = Path::new(&p).parent().map(|x| x.to_string_lossy().to_string());
    Ok(serde_json::json!({
        "path": p, "parent": parent, "online": w::reachable(Path::new(&p)), "free": uf_core::platform::free_space(Path::new(&p)), "total": total, "bytes": bytes,
        "dirs": dirs.into_iter().map(|(n, p, t)| serde_json::json!({ "name": n, "path": p, "mtime": t })).collect::<Vec<_>>(),
        "files": files.into_iter().map(|(n, p, s, t)| serde_json::json!({ "name": n, "path": p, "size": s, "mtime": t })).collect::<Vec<_>>(),
    }))
}

/// PC/Server: Vorschlag für den Sicherungsordner, solange noch keiner gewählt ist (Assistent „Handy verbinden“).
/// PC: Bilder\Unforget\Handys, Server: <Datenordner>/Handys. Angelegt wird er erst beim Übernehmen.
#[uf_cmd::command]
pub async fn sync_default_target(app: AppHandle, state: State<'_, AppState>) -> R<Value> {
    let c = state.db.conn().map_err(err)?;
    // 0.4 Server, Konto: Handys sichern in die eigene Freigabe (Mitglieder waehlen keinen anderen Ordner)
    if let Some(s) = uf_core::nas::current() {
        if let Some(sh) = uf_core::nas::personal_share(&c, s.account).map_err(err)? {
            return Ok(serde_json::json!({ "current": sh.path, "suggest": sh.path, "suggestShow": sh.name, "own": true }));
        }
    }
    // 1.2.6: Mitglied ohne eigene Freigabe wählt unter seinen beschreibbaren Freigaben (Ziel nur für das eigene Handy);
    // das globale Ziel bekommt es nicht zu sehen
    let member = uf_core::nas::current().is_some_and(|s| !s.admin);
    let cur = if member { None } else { w::sync_target(&c).map_err(err)? };
    // 1.2.5: Ziel im Datenordner (früherer Vorschlag am Server) melden – dort wird nicht mehr gesichert
    let in_data = cur.as_deref().is_some_and(|p| uf_core::synctarget::in_data_dir(&c, p));
    let current = cur.map(|t| t.to_string_lossy().to_string());
    let suggest = if app.host().headless() {
        // 1.2.5: nie der Datenordner (Systemplatte) – eine beschreibbare Freigabe, die keinem anderen Konto gehört
        let Some(s) = uf_core::nas::current() else {
            return Ok(serde_json::json!({ "current": current, "suggest": null, "inData": in_data, "noShare": true }));
        };
        // 1.2.6 F: beschreibbare Freigaben, die keinem anderen Konto gehören und nicht im Datenordner liegen.
        // Reihenfolge: Freigabe heißt wie das Konto → genau eine → mehrere: zur Wahl (choices), kein Vorschlag
        let ok: Vec<&uf_core::nas::Share> = s
            .mine
            .iter()
            .filter(|(sh, l)| *l >= uf_core::nas::WRITE && sh.personal.is_none_or(|a| a == s.account))
            .map(|(sh, _)| sh)
            .filter(|sh| Path::new(&sh.path).is_absolute() && !uf_core::synctarget::in_data_dir(&c, Path::new(&sh.path)))
            .collect();
        let names = uf_core::nas::account_names(s.account);
        let named = ok.iter().find(|sh| names.iter().any(|n| !n.is_empty() && n.eq_ignore_ascii_case(&sh.name)));
        match (named, ok.len()) {
            (Some(sh), _) => PathBuf::from(&sh.path).join("Handys"),
            (None, 1) => PathBuf::from(&ok[0].path).join("Handys"),
            (None, 0) => return Ok(serde_json::json!({ "current": current, "suggest": null, "inData": in_data, "noShare": true })),
            (None, _) => {
                let choices: Vec<Value> = ok
                    .iter()
                    .map(|sh| serde_json::json!({ "name": sh.name, "path": PathBuf::from(&sh.path).join("Handys").to_string_lossy() }))
                    .collect();
                return Ok(serde_json::json!({ "current": current, "suggest": null, "inData": in_data, "choices": choices }));
            }
        }
    } else {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_default();
        let pics = if home.join("Pictures").is_dir() { home.join("Pictures") } else { home };
        pics.join("Unforget").join("Handys")
    };
    let show = if app.host().headless() { Some(target_show(&c, &suggest)) } else { None };
    Ok(serde_json::json!({ "current": current, "suggest": suggest.to_string_lossy(), "suggestShow": show, "inData": in_data }))
}

/// 1.2.1 „Sicherungsziel fehlt“: Ziele, die fehlen (Karte am PC). recheck = jedes neu prüfen („Erneut prüfen“)
#[uf_cmd::command]
pub async fn target_lost(app: AppHandle, recheck: Option<bool>) -> R<Value> {
    let v = crate::async_runtime::spawn_blocking(move || -> anyhow::Result<Vec<uf_core::synctarget::Lost>> {
        let c = app.state::<AppState>().db.conn()?;
        Ok(if recheck == Some(true) { uf_core::synctarget::recheck(&c)? } else { uf_core::synctarget::list(&c)? })
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    Ok(serde_json::to_value(v).map_err(err)?)
}

/// „Ordner neu anlegen“ (die Oberfläche fragt vorher mit der Zahl der Dateien, die dann neu kommen)
#[uf_cmd::command]
pub async fn target_recreate(app: AppHandle, state: State<'_, AppState>, path: String) -> R<()> {
    let c = state.db.conn().map_err(err)?;
    if !uf_core::synctarget::list(&c).map_err(err)?.iter().any(|l| l.path == path) {
        return Err("Unbekanntes Ziel".into());
    }
    uf_core::synctarget::recreate(&c, Path::new(&path)).map_err(err)?;
    uf_core::uflog!("abgleich", "Sicherungsziel neu angelegt (vom Nutzer bestätigt)");
    let _ = app.emit("sync-changed", ());
    Ok(())
}

/// 1.2.6 Server: mit wessen Rechten das Ziel eines Handys geprüft wird – mit denen des Eigentümers (sonst sähe ein
/// Mitglied seine eigenen Fotos nicht). Der Verwalter darf das für jedes Handy, ein Mitglied nur für das eigene.
/// Ohne Anmeldung (PC/Handy) und für Handys ohne Eigentümer: der jetzige Sichtbereich.
pub(crate) fn phone_write_scope(c: &Connection, device: &str) -> R<Option<std::sync::Arc<uf_core::nas::Scope>>> {
    let Some(me) = uf_core::nas::current() else { return Ok(None) };
    // erst nur den Eigentümer vergleichen (eigenes Handy braucht kein Nachladen des Kontos)
    match uf_core::nas::phone_owner(c, device).map_err(err)? {
        Some(acc) if acc != me.account => {
            if !me.admin {
                return Err("Das ist nicht dein Handy.".into());
            }
            Ok(Some(uf_core::nas::phone_scope(c, device).map_err(err)?.unwrap_or(me)))
        }
        _ => Ok(Some(me)),
    }
}

/// Ziel wechseln (Sicherungsordner: kind „photos“; Regel: kind „rule“ mit device und rule). Erst mit apply=false
/// zählen („X von Y schon da, Z kommen neu“), dann mit apply=true umstellen: Einträge auf den neuen Ort, Kennung, Ziel.
#[uf_cmd::command]
pub async fn target_move(app: AppHandle, kind: String, device: Option<String>, rule: Option<String>, path: String, apply: bool) -> R<Value> {
    // ohne \\?\ speichern, sonst passt das Ziel zu keiner Freigabe mehr
    let path = uf_core::fileman::plain(Path::new(path.trim()));
    if !Path::new(&path).is_absolute() {
        return Err("Bitte einen ganzen Pfad angeben".into());
    }
    // 1.2.6 F: am Server nur Ordner in Freigaben mit Schreibrecht – beim Ziel eines Handys die des Eigentümers
    if kind == "phone" {
        let c = app.state::<AppState>().db.conn().map_err(err)?;
        let sc = phone_write_scope(&c, device.as_deref().unwrap_or_default())?;
        let _g = uf_core::nas::enter(sc);
        uf_core::fileman::allow_share_write(&path).map_err(err)?;
    } else {
        uf_core::fileman::allow_share_write(&path).map_err(err)?;
    }
    // 1.2.6: Mitglieder nur das eigene Ziel ihres Handys (kind „phone“; dass es ihr Handy ist, prüft guard.rs)
    if uf_core::nas::current().is_some_and(|s| !s.admin) && kind != "phone" {
        return Err("Das darf nur ein Verwalter.".into());
    }
    if kind == "phone" && device.as_deref().is_none_or(|d| d.trim().is_empty()) {
        return Err("Handy fehlt".into());
    }
    let app2 = app.clone();
    let res =crate::async_runtime::spawn_blocking(move || -> anyhow::Result<uf_core::synctarget::Remap> {
        let c = app2.state::<AppState>().db.conn()?;
        let (dev, uid) = (device.unwrap_or_default(), rule.unwrap_or_default());
        if kind == "phone" {
            return uf_core::synctarget::move_phone(&c, &dev, Path::new(&path), apply);
        }
        let rl = (kind == "rule").then_some((dev.as_str(), uid.as_str()));
        uf_core::synctarget::move_to(&c, rl, Path::new(&path), apply)
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    if apply {
        let _ = app.emit("sync-changed", ());
    }
    Ok(serde_json::to_value(res).map_err(err)?)
}

/// 1.2.2 nach „Ziel ändern“: enthält der alte Ordner nur Kopien (Größe + ganze Datei verglichen) von Dateien im jetzigen
/// Ziel? trash=false: nur prüfen (null = nein); trash=true: nach Rückfrage in den Papierkorb (vorher neu geprüft).
#[uf_cmd::command]
pub async fn target_old(app: AppHandle, kind: String, device: Option<String>, rule: Option<String>, old: String, trash: bool) -> R<Value> {
    let res = crate::async_runtime::spawn_blocking(move || -> anyhow::Result<Option<uf_core::synctarget::Copies>> {
        let c = app.state::<AppState>().db.conn()?;
        let new = if kind == "rule" {
            let (dev, uid) = (device.unwrap_or_default(), rule.unwrap_or_default());
            uf_core::syncrules::rule(&c, &dev, &uid)?.map(|r| std::path::PathBuf::from(r.pc))
        } else if kind == "phone" {
            uf_core::syncwire::base_of(&c, &device.unwrap_or_default())?
        } else {
            uf_core::syncwire::sync_target(&c)?
        };
        let Some(new) = new else { return Ok(None) };
        let old = Path::new(old.trim());
        if !old.is_absolute() {
            return Ok(None);
        }
        Ok(if trash { Some(uf_core::synctarget::trash_old(&c, old, &new)?) } else { uf_core::synctarget::old_copies(old, &new)? })
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    Ok(serde_json::to_value(res).map_err(err)?)
}

/// PC-Start: verwaiste halbe Dateien aufraeumen (im Hintergrund)
pub fn startup(app: &AppHandle) {
    if !cfg!(desktop) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(30));
        if let Ok(c) = app.state::<AppState>().db.conn() {
            match r::clean_parts(&c) {
                Ok(n) if n > 0 => uf_core::uflog!("abgleich", "Halbe Dateien aufgeraeumt: {n}"),
                Err(e) => uf_core::uflog!("abgleich", "Aufraeumen: {e}"),
                _ => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_error_after_success() {
        let d = std::env::temp_dir().join(format!("uf-sf-ce-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let db = uf_core::db::Db::open(&d.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        // ohne Eintrag: nichts schreiben
        clear_error(&c, "me", "rule1").unwrap();
        assert!(r::progress(&c, "me", "rule1").unwrap().is_none());
        let mut p = Progress::default();
        p.error = Some("Nicht übertragen: x".into());
        r::set_progress(&c, "me", "rule1", &p).unwrap();
        clear_error(&c, "me", "rule1").unwrap();
        assert!(r::progress(&c, "me", "rule1").unwrap().unwrap().error.is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn target_show_short() {
        let d = std::env::temp_dir().join(format!("uf-sf-ts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let db = uf_core::db::Db::open(&d.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        let share = d.join("tank").join("Anna");
        // ohne Freigabe: letzte zwei Ordner
        assert_eq!(target_show(&c, &share.join("Handys").join("Pixel")), "Handys › Pixel");
        uf_core::nas::save_share(&c, None, "Anna", &share.to_string_lossy(), true, false, true, None).unwrap();
        assert_eq!(target_show(&c, &share.join("Handys").join("Pixel")), "Anna › Handys › Pixel");
        assert_eq!(target_show(&c, &share), "Anna");
        let _ = std::fs::remove_dir_all(&d);
    }
}