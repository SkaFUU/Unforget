// 0.4 Abschnitt 6: Windows-App und Server (Konzept 0.4, Abschnitt 4).
// - Einstellungen → Server: Adresse prüfen, den Server in einem eigenen Fenster öffnen („Dieser PC · Server“; das
//   Fenster ist nur eine Oberfläche für den Server, ohne Zugriff auf diese App).
// - Einmal „Bibliothek auf den Server umziehen“ (E6): Dateien der gewählten Bibliotheksordner in die eigene Freigabe
//   hochladen (Prüfsumme am Server; schon Vorhandenes wird übersprungen – ein abgebrochener Umzug setzt so fort),
//   warten, bis der Server eingelesen hat, dann Namen/Personen, Alben, Favoriten, Dokument-Angaben und
//   Datumskorrekturen übernehmen (zugeordnet über die Prüfsumme). Am PC bleibt alles, nichts wird gelöscht.
//   Kein laufender Abgleich PC ⇄ Server.
use crate::*;
use serde::Serialize;
use std::path::{Path, PathBuf};

struct Sess {
    url: String,
    cookie: String,
    share: String,
}
static SESS: Mutex<Option<Sess>> = parking_lot::const_mutex(None);

fn agent() -> &'static ureq::Agent {
    static A: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    A.get_or_init(|| ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).timeout_global(Some(Duration::from_secs(600))).build().into())
}

/// Adresse vereinheitlichen: http(s)://host[:port], ohne / am Ende; ohne Schema http://
fn norm_url(u: &str) -> Result<String, String> {
    let u = u.trim().trim_end_matches('/');
    let u = if u.starts_with("http://") || u.starts_with("https://") { u.to_string() } else { format!("http://{u}") };
    let host = u.split("://").nth(1).unwrap_or_default();
    if host.is_empty() || host.contains(['/', ' ', '?', '#', '@']) {
        return Err("Adresse ungültig – z. B. 192.168.1.20:8080".into());
    }
    Ok(u)
}

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn api(s: &Sess, cmd: &str, body: &Value) -> Result<Value, String> {
    let mut r = agent().post(&format!("{}/api/{cmd}", s.url)).header("Cookie", &s.cookie).header("Content-Type", "application/json").send(body.to_string()).map_err(|e| format!("Server nicht erreichbar ({e})"))?;
    let status = r.status().as_u16();
    let t = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
    match status {
        200 => serde_json::from_str(&t).map_err(|e| e.to_string()),
        401 => Err("Bitte neu anmelden.".into()),
        _ => Err(t),
    }
}

/// Server unter dieser Adresse? (Anmeldeseite von Unforget)
#[uf_cmd::command]
pub async fn server_probe(url: String) -> R<Value> {
    let url = norm_url(&url)?;
    crate::async_runtime::spawn_blocking(move || -> R<Value> {
        let mut r = agent().get(&format!("{url}/login")).config().timeout_global(Some(Duration::from_secs(6))).build().call().map_err(|e| format!("Nicht erreichbar ({e})"))?;
        let t = r.body_mut().read_to_string().unwrap_or_default();
        if r.status().as_u16() != 200 || !t.contains("Unforget") {
            return Err("Unter dieser Adresse antwortet kein Unforget-Server.".into());
        }
        Ok(serde_json::json!({ "ok": true, "url": url }))
    })
    .await
    .map_err(err)?
}

/// Anmelden (für den Umzug): Konto und eigene Freigabe am Server. Das Passwort wird nicht gespeichert.
#[uf_cmd::command]
pub async fn server_login(state: State<'_, AppState>, url: String, user: String, pass: String) -> R<Value> {
    let url = norm_url(&url)?;
    let c = state.db.conn().map_err(err)?;
    let (info, share, shares) = crate::async_runtime::spawn_blocking({
        let url = url.clone();
        move || -> R<(Value, Option<Value>, Vec<Value>)> {
            let form = format!("user={}&pass={}", enc(&user), enc(&pass));
            let r = agent().post(&format!("{url}/login")).header("Content-Type", "application/x-www-form-urlencoded").send(form).map_err(|e| format!("Server nicht erreichbar ({e})"))?;
            let cookie = r.headers().get_all("set-cookie").iter().filter_map(|v| v.to_str().ok()).map(|v| v.split(';').next().unwrap_or_default().to_string()).find(|v| !v.is_empty());
            let Some(cookie) = cookie.filter(|_| r.status().as_u16() == 303) else { return Err("Name oder Passwort falsch.".into()) };
            let mut s = Sess { url: url.clone(), cookie, share: String::new() };
            let info = api(&s, "account", &serde_json::json!({ "op": "info" }))?;
            let me = info.get("id").and_then(Value::as_i64).unwrap_or(-1);
            let mine = api(&s, "nas", &serde_json::json!({ "op": "mine" }))?;
            let share = mine.get("shares").and_then(Value::as_array).into_iter().flatten().map(|x| &x["share"]).find(|sh| sh.get("personal").and_then(Value::as_i64) == Some(me)).cloned();
            s.share = share.as_ref().and_then(|x| x.get("path")).and_then(Value::as_str).unwrap_or_default().to_string();
            // 1.2.1 Netzlaufwerke (winmap.rs): alle Bereiche mit Recht (Name = SMB-Freigabe, level 1 lesen, 2 schreiben)
            let shares = mine.get("shares").and_then(Value::as_array).into_iter().flatten()
                .filter_map(|x| Some(serde_json::json!({ "name": x["share"].get("name")?.as_str()?, "level": x["level"] })))
                .collect();
            *SESS.lock() = Some(s);
            Ok((info, share, shares))
        }
    })
    .await
    .map_err(err)??;
    db::setting_set(&c, "serverUrl", &Value::from(url)).map_err(err)?;
    db::setting_set(&c, "serverUser", &info["user"]).map_err(err)?;
    Ok(serde_json::json!({ "user": info["user"], "role": info["role"], "share": share, "smb": info["smb"], "shares": shares }))
}

/// 1.2.2: Server im selben Fenster zeigen (`show`) oder ausblenden (Windows-App; Anmeldung dort wie im Browser).
/// `top` = Höhe der Leiste „Dieses Gerät | Mein Server“, darunter liegt der Server.
#[uf_cmd::command]
pub async fn server_view(app: AppHandle, state: State<'_, AppState>, show: bool, top: Option<f64>) -> R<()> {
    if !show {
        return app.host().server_view(None, 0.0);
    }
    let c = state.db.conn().map_err(err)?;
    let url = db::setting_get(&c, "serverUrl").map_err(err)?.and_then(|v| v.as_str().map(String::from)).ok_or("Noch kein Server eingetragen.")?;
    app.host().server_view(Some(&norm_url(&url)?), top.unwrap_or(0.0).max(0.0))
}

// ---------- Umzug ----------
#[derive(Serialize, Clone, Default)]
pub struct MoveState {
    pub running: bool,
    /// files | index | names | done
    pub phase: String,
    pub files: usize,
    pub done: usize,
    pub skipped: usize,
    pub bytes: u64,
    pub sent: u64,
    pub current: String,
    pub failed: Vec<String>,
    pub taken: usize,
    pub pending: usize,
    pub cancel: bool,
}
static MOVE: Mutex<Option<MoveState>> = parking_lot::const_mutex(None);

fn report(app: &AppHandle, f: impl FnOnce(&mut MoveState)) {
    let snap = {
        let mut g = MOVE.lock();
        let Some(x) = g.as_mut() else { return };
        f(x);
        x.clone()
    };
    static LAST: Mutex<Option<Instant>> = parking_lot::const_mutex(None);
    let mut l = LAST.lock();
    if !snap.running || l.map(|t| t.elapsed() > Duration::from_millis(400)).unwrap_or(true) {
        *l = Some(Instant::now());
        let _ = app.emit("move-progress", &snap);
    }
}
fn cancelled() -> bool {
    MOVE.lock().as_ref().is_some_and(|x| x.cancel)
}

/// Was umziehen kann: Bibliotheksordner mit Anzahl und Größe; dazu ein unterbrochener Umzug und der letzte
#[uf_cmd::command]
pub async fn move_plan(state: State<'_, AppState>) -> R<Value> {
    let c = state.db.conn().map_err(err)?;
    let mut roots = vec![];
    for r in library::roots(&c).map_err(err)? {
        let (n, b): (i64, i64) = c.query_row("SELECT COUNT(*), COALESCE(SUM(size), 0) FROM file WHERE root_id=?", [r.id], |x| Ok((x.get(0)?, x.get(1)?))).map_err(err)?;
        roots.push(serde_json::json!({ "id": r.id, "path": r.path, "area": r.area, "files": n, "bytes": b, "online": uf_core::syncwire::reachable(Path::new(&r.path)) }));
    }
    let share = SESS.lock().as_ref().map(|s| s.share.clone());
    Ok(serde_json::json!({
        "roots": roots, "share": share,
        "interrupted": db::setting_get(&c, "moveRun").map_err(err)?,
        "last": db::setting_get(&c, "moveLast").map_err(err)?,
        "state": MOVE.lock().clone(),
    }))
}

#[uf_cmd::command]
pub async fn move_status() -> R<Option<MoveState>> {
    Ok(MOVE.lock().clone())
}

#[uf_cmd::command]
pub async fn move_cancel() -> R<()> {
    if let Some(x) = MOVE.lock().as_mut() {
        x.cancel = true;
    }
    Ok(())
}

/// Umzug starten (nach server_login): roots = Nummern der Bibliotheksordner
#[uf_cmd::command]
pub async fn move_start(app: AppHandle, state: State<'_, AppState>, roots: Vec<i64>) -> R<()> {
    let (url, share) = {
        let s = SESS.lock();
        let s = s.as_ref().ok_or("Bitte zuerst am Server anmelden.")?;
        if s.share.is_empty() {
            return Err("Du hast am Server keine eigene Freigabe – bitte den Verwalter fragen.".into());
        }
        (s.url.clone(), s.share.clone())
    };
    if MOVE.lock().as_ref().is_some_and(|x| x.running) {
        return Err("Der Umzug läuft schon.".into());
    }
    let c = state.db.conn().map_err(err)?;
    // Dateien: was Unforget in diesen Ordnern kennt (Fotos, Videos, Dokumente)
    let all = library::roots(&c).map_err(err)?;
    let mut list: Vec<(PathBuf, String, u64)> = vec![];
    let mut used: Vec<String> = vec![];
    for r in all.iter().filter(|r| roots.contains(&r.id)) {
        // Ordner am Server: Name des Bibliotheksordners (doppelte Namen: „Name (2)“)
        let base = Path::new(&r.path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Bibliothek".into());
        let mut name = uf_core::syncwire::safe_name(&base);
        let mut k = 1;
        while used.iter().any(|u| u.eq_ignore_ascii_case(&name)) {
            k += 1;
            name = format!("{} ({k})", uf_core::syncwire::safe_name(&base));
        }
        used.push(name.clone());
        let mut st = c.prepare("SELECT rel_path, size FROM file WHERE root_id=? ORDER BY rel_path").map_err(err)?;
        let rows: Vec<(String, i64)> = st.query_map([r.id], |x| Ok((x.get(0)?, x.get(1)?))).map_err(err)?.collect::<Result<_, _>>().map_err(err)?;
        for (rel, size) in rows {
            let sub = match rel.rsplit_once('/') {
                Some((d, _)) => format!("{name}/{d}"),
                None => name.clone(),
            };
            list.push((Path::new(&r.path).join(&rel), sub, size as u64));
        }
    }
    db::setting_set(&c, "moveRun", &serde_json::json!({ "url": url, "roots": roots, "started": db::now_ms() })).map_err(err)?;
    let bytes = list.iter().map(|x| x.2).sum();
    *MOVE.lock() = Some(MoveState { running: true, phase: "files".into(), files: list.len(), bytes, ..Default::default() });
    let _ = app.emit("move-progress", MOVE.lock().clone());
    let app2 = app.clone();
    std::thread::Builder::new()
        .name("uf-move".into())
        .spawn(move || {
            let app = app2;
            let r = run_move(&app, &share, &list);
            if let Err(e) = &r {
                report(&app, |x| x.failed.push(e.clone()));
            }
            let fin = MOVE.lock().clone().unwrap_or_default();
            let complete = r.is_ok() && !fin.cancel && fin.failed.is_empty();
            if let Ok(c) = app.state::<AppState>().db.conn() {
                // fertig: Merker weg; abgebrochen/Fehler: bleibt („Weiter …“ setzt fort)
                if complete {
                    let _ = db::setting_set(&c, "moveRun", &Value::Null);
                }
                let _ = db::setting_set(&c, "moveLast", &serde_json::json!({ "at": db::now_ms(), "files": fin.files, "done": fin.done, "skipped": fin.skipped, "failed": fin.failed.len(), "taken": fin.taken, "pending": fin.pending, "complete": complete }));
            }
            uf_core::uflog!("umzug", "Ende: {} von {} Dateien ({} schon da), {} Fehler, Angaben {} uebernommen, {} warten", fin.done, fin.files, fin.skipped, fin.failed.len(), fin.taken, fin.pending);
            report(&app, |x| {
                x.running = false;
                x.phase = "done".into();
                x.current.clear();
            });
        })
        .map_err(err)?;
    Ok(())
}

fn sess() -> Result<Sess, String> {
    SESS.lock().as_ref().map(|s| Sess { url: s.url.clone(), cookie: s.cookie.clone(), share: s.share.clone() }).ok_or_else(|| "Abgemeldet".to_string())
}

fn run_move(app: &AppHandle, share: &str, list: &[(PathBuf, String, u64)]) -> Result<(), String> {
    let s = sess()?;
    // 1. Dateien (Prüfsumme am Server; schon gleich vorhanden = übersprungen)
    for (p, sub, size) in list {
        if cancelled() {
            return Ok(());
        }
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        report(app, |x| x.current = name.clone());
        let r = (|| -> Result<bool, String> {
            let hash = uf_core::syncrules::hash_file(p).map_err(|e| e.to_string())?;
            let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
            let url = format!("{}/api/fs_upload?dir={}&sub={}&name={}&hash={hash}&size={size}", s.url, enc(share), enc(sub), enc(&name));
            let mut r = agent().post(&url).header("Cookie", &s.cookie).header("Content-Type", "application/octet-stream").send(f).map_err(|e| format!("Server nicht erreichbar ({e})"))?;
            let status = r.status().as_u16();
            let t = r.body_mut().read_to_string().unwrap_or_default();
            if status != 200 {
                return Err(if status == 401 { "Bitte neu anmelden.".into() } else { t });
            }
            Ok(serde_json::from_str::<Value>(&t).ok().and_then(|v| v.get("skipped").and_then(Value::as_bool)).unwrap_or(false))
        })();
        match r {
            Ok(skipped) => report(app, |x| {
                x.done += 1;
                x.sent += size;
                if skipped {
                    x.skipped += 1;
                }
            }),
            Err(e) => {
                report(app, |x| x.failed.push(format!("{}: {e}", p.display())));
                // Verbindung weg oder abgemeldet: aufhören (später „Weiter …“)
                if e.starts_with("Server nicht erreichbar") || e.starts_with("Bitte neu anmelden") {
                    return Err(e);
                }
            }
        }
    }
    // 2. Server liest ein (Fotos, Gesichter, Dokumente) – erst dann lassen sich Namen, Favoriten … zuordnen
    report(app, |x| {
        x.phase = "index".into();
        x.current.clear();
    });
    let t0 = Instant::now();
    let mut quiet = 0;
    std::thread::sleep(Duration::from_secs(22));
    while t0.elapsed() < Duration::from_secs(3 * 3600) {
        if cancelled() {
            return Ok(());
        }
        let st = api(&s, "index_status", &serde_json::json!({}))?;
        let running = st.get("running").and_then(Value::as_bool).unwrap_or(false);
        report(app, |x| x.current = if running { format!("{} / {}", st["done"], st["total"]) } else { String::new() });
        quiet = if running { 0 } else { quiet + 1 };
        if quiet >= 3 {
            break;
        }
        std::thread::sleep(Duration::from_secs(3));
    }
    // 3. Angaben übernehmen (in Stücken)
    report(app, |x| {
        x.phase = "names".into();
        x.current.clear();
    });
    let changes: Vec<uf_core::syncwire::ChangeW> = {
        let c = app.state::<AppState>().db.conn().map_err(err)?;
        uf_core::changes::since(&c, 0).map_err(err)?.into_iter().map(Into::into).collect()
    };
    for part in changes.chunks(5000) {
        let v = api(&s, "migrate_changes", &serde_json::json!({ "changes": part }))?;
        report(app, |x| {
            x.taken += v.get("accepted").and_then(Value::as_u64).unwrap_or(0) as usize;
            x.pending += v.get("pending").and_then(Value::as_u64).unwrap_or(0) as usize;
        });
    }
    Ok(())
}
