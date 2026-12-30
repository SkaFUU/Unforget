// Live-Kanal PC/Server <-> Handy (0.3, Konzept Bedienung Abschnitt 13): Solange Unforget am Handy offen ist, hält
// das Handy eine Anfrage „wait“ offen (Long Polling, das Handy bleibt Client). Der PC antwortet, sobald er etwas will:
//   - den Inhalt eines Handy-Ordners (Ansicht „Handys → Erweitert“): das Handy schickt ihn mit „listing“
//   - „jetzt abgleichen“ (neue Regel, neue Übertragung): das Handy startet seinen Abgleich sofort
// So kommt die Dateiliste in Sekunden und nicht erst beim nächsten Abgleich. Alles freiwillige Zusätze in PROTO 1:
// ein älterer PC kennt „wait“ nicht (das Handy fragt dann nur selten nach), ein älteres Handy fragt nie (am PC steht
// dann der Hinweis, links erscheinen nur Ordner). Dateinamen stehen nie im Protokoll (Datenschutz-Versprechen).
use crate::*;
use std::collections::HashMap;
use std::path::Path;
use uf_core::syncrules as r;
use uf_core::syncwire as w;

// 0.4: dazu allgemeine Aufrufe PC -> Handy („calls“ in der Antwort auf „wait“, Antwort mit „result“): das Handy als
// Speicherort in „Dateien“ am PC/Server (Ordner, Vorschaubilder, Umbenennen, Papierkorb, Lesen/Schreiben in Stücken)
// und „Platz schaffen“ vom PC aus. Ein älteres Handy überliest „calls“ – der PC meldet dann „antwortet nicht“.
pub const OPS: [&str; 3] = ["wait", "listing", "result"];
/// so lange hält der PC eine „wait“-Anfrage offen
const HOLD: Duration = Duration::from_secs(25);
/// so lange gilt ein Handy nach seiner letzten „wait“-Anfrage als verbunden
const ONLINE: Duration = Duration::from_secs(40);

#[derive(Default)]
struct Dev {
    /// Ordner, deren Inhalt die Oberfläche sehen will
    want: Vec<String>,
    /// Handy soll gleich abgleichen
    nudge: bool,
    /// am PC „Am Handy öffnen“ gedrückt: das Handy fragt nach „Zugriff auf alle Dateien“ (nur auf Wunsch, 0.3.0)
    access: bool,
    /// gelieferte Inhalte je Pfad
    lists: HashMap<String, (Value, Instant)>,
    seen: Option<Instant>,
    /// 0.4: offene Aufrufe an das Handy und ihre Antworten
    calls: Vec<Value>,
    results: HashMap<u64, (Result<Value, String>, Instant)>,
}
fn live() -> &'static Mutex<HashMap<String, Dev>> {
    static L: std::sync::OnceLock<Mutex<HashMap<String, Dev>>> = std::sync::OnceLock::new();
    L.get_or_init(Default::default)
}

// ---------- PC/Server ----------
/// Anfragen des Handys (bereits entschlüsselt, Gerät geprüft). Hält keine Datenbankverbindung.
pub fn handle(app: &AppHandle, dev: &str, op: &str, plain: &[u8]) -> anyhow::Result<Vec<u8>> {
    match op {
        "wait" => {
            let t0 = Instant::now();
            loop {
                {
                    let mut m = live().lock();
                    let d = m.entry(dev.to_string()).or_default();
                    let first = d.seen.map(|s| s.elapsed() > ONLINE).unwrap_or(true);
                    d.seen = Some(Instant::now());
                    if first {
                        // Handy ist (wieder) da: Ansicht „Handys“ nachführen
                        let _ = app.emit("phone-list", serde_json::json!({ "device": dev, "online": true }));
                    }
                    if !d.want.is_empty() || d.nudge || d.access || !d.calls.is_empty() {
                        let list = std::mem::take(&mut d.want);
                        let sync = std::mem::take(&mut d.nudge);
                        // „access“ und „calls“ kennt ein älteres Handy nicht – es überliest die Felder
                        let access = std::mem::take(&mut d.access);
                        let calls = std::mem::take(&mut d.calls);
                        return Ok(serde_json::to_vec(&serde_json::json!({ "list": list, "sync": sync, "access": access, "calls": calls }))?);
                    }
                }
                if t0.elapsed() >= HOLD {
                    return Ok(serde_json::to_vec(&serde_json::json!({ "list": [], "sync": false }))?);
                }
                // kurz: Vorschaubilder in „Dateien“ (Handy als Speicherort) warten sonst je Bild bis zu dieser Zeit
                std::thread::sleep(Duration::from_millis(40));
            }
        }
        "listing" => {
            let v: Value = serde_json::from_slice(plain)?;
            let path = v.get("path").and_then(Value::as_str).unwrap_or_default().to_string();
            anyhow::ensure!(allowed(&path), "Ordner nicht erlaubt");
            {
                let mut m = live().lock();
                let d = m.entry(dev.to_string()).or_default();
                d.seen = Some(Instant::now());
                // nicht unbegrenzt merken
                if d.lists.len() > 200 {
                    d.lists.clear();
                }
                d.lists.insert(path.to_lowercase(), (v, Instant::now()));
            }
            let _ = app.emit("phone-list", serde_json::json!({ "device": dev, "path": path }));
            Ok(serde_json::to_vec(&serde_json::json!({ "done": true }))?)
        }
        // Antwort des Handys auf einen Aufruf
        "result" => {
            let v: Value = serde_json::from_slice(plain)?;
            let id = v.get("id").and_then(Value::as_u64).unwrap_or(0);
            let r = if v.get("ok").and_then(Value::as_bool) == Some(true) { Ok(v.get("data").cloned().unwrap_or(Value::Null)) } else { Err(v.get("err").and_then(Value::as_str).unwrap_or("Fehler am Handy").to_string()) };
            let mut m = live().lock();
            let d = m.entry(dev.to_string()).or_default();
            d.seen = Some(Instant::now());
            d.results.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(120));
            d.results.insert(id, (r, Instant::now()));
            Ok(serde_json::to_vec(&serde_json::json!({ "done": true }))?)
        }
        _ => anyhow::bail!("unbekannte Anfrage"),
    }
}

/// PC/Server: Aufruf an das Handy (blockiert bis zur Antwort, höchstens timeout). Nur solange Unforget am Handy offen ist.
pub fn rpc(dev: &str, op: &str, args: Value, timeout: Duration) -> Result<Value, String> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    {
        let mut m = live().lock();
        let d = m.entry(dev.to_string()).or_default();
        if !d.seen.map(|s| s.elapsed() < ONLINE).unwrap_or(false) {
            return Err("Handy nicht verbunden".into());
        }
        d.calls.push(serde_json::json!({ "id": id, "op": op, "args": args }));
    }
    let t0 = Instant::now();
    while t0.elapsed() < timeout {
        if let Some((r, _)) = live().lock().get_mut(dev).and_then(|d| d.results.remove(&id)) {
            return r;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    // nicht abgeholt: nicht später doch noch ausführen
    if let Some(d) = live().lock().get_mut(dev) {
        d.calls.retain(|c| c.get("id").and_then(Value::as_u64) != Some(id));
    }
    Err("Das Handy antwortet nicht – ist Unforget dort offen und aktuell?".into())
}

// ---------- Handy: Aufrufe des PCs ausführen ----------
pub(crate) fn b64(b: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(b)
}
pub(crate) fn unb64(s: &str) -> anyhow::Result<Vec<u8>> {
    use base64::Engine;
    Ok(base64::engine::general_purpose::STANDARD.decode(s)?)
}

/// Ein Aufruf des eigenen PCs/Servers am Handy: Dateien (wie „fm“ am PC, auf dem Speicher des Handys), Vorschaubild,
/// Speicher, „Platz schaffen“
fn run_call(app: &AppHandle, op: &str, args: &Value) -> anyhow::Result<Value> {
    match op {
        "fm" => {
            let cmd = args.get("cmd").and_then(Value::as_str).unwrap_or_default();
            anyhow::ensure!(matches!(cmd, "places" | "list" | "mkdir" | "rename" | "trash" | "trash_restore" | "trash_purge" | "transfer" | "hash" | "get" | "put" | "textget" | "textput" | "textnew" | "docstat" | "docput" | "docback"), "unbekannt");
            let bytes = match args.get("data").and_then(Value::as_str) {
                Some(s) => unb64(s)?,
                None => vec![],
            };
            let out = crate::filenet::handle(app, &crate::filenet::pack(args, &bytes)?)?;
            if cmd == "get" {
                let (head, data) = crate::filenet::unpack(&out)?;
                let h: Value = serde_json::from_slice(head)?;
                return Ok(serde_json::json!({ "total": h.get("total"), "data": b64(data) }));
            }
            Ok(serde_json::from_slice(&out)?)
        }
        "thumb" => {
            let st = app.state::<AppState>();
            let p = uf_core::fileman::file_thumb(&st.db.conn()?, &st.cache, args.get("path").and_then(Value::as_str).unwrap_or_default())?;
            Ok(serde_json::json!({ "data": b64(&std::fs::read(p)?) }))
        }
        "usage" => {
            let (u, busy) = uf_core::fileman::usage_cached(Path::new(r::PHONE_ROOT));
            Ok(serde_json::json!({ "usage": u, "busy": busy }))
        }
        "space_plan" => Ok(serde_json::to_value(crate::space::plan(app, &serde_json::from_value(args.clone())?)?)?),
        "space_free" => Ok(serde_json::to_value(crate::space::free(app, &serde_json::from_value(args.clone())?)?)?),
        _ => anyhow::bail!("unbekannter Aufruf"),
    }
}

fn allowed(path: &str) -> bool {
    path.trim_end_matches('/') == r::PHONE_ROOT || r::allowed_phone_dir(path, true)
}

/// Ist Unforget am Handy gerade offen und verbunden?
pub fn online(dev: &str) -> bool {
    live().lock().get(dev).and_then(|d| d.seen).map(|s| s.elapsed() < ONLINE).unwrap_or(false)
}

/// Handy soll gleich abgleichen (neue Regel, neue Übertragung, Einrichtung übernommen)
pub fn nudge(dev: &str) {
    if cfg!(desktop) {
        live().lock().entry(dev.to_string()).or_default().nudge = true;
    }
}

/// PC/Server: „Am Handy öffnen“ – das Handy zeigt (wenn Unforget dort offen ist) die Frage nach „Zugriff auf alle
/// Dateien“ mit dem Knopf zur Einstellung. Antwort: Handy gerade verbunden? (sonst kommt die Frage beim nächsten Öffnen)
#[uf_cmd::command]
pub async fn phone_ask_access(device: String) -> R<bool> {
    let mut m = live().lock();
    let d = m.entry(device).or_default();
    d.access = true;
    Ok(d.seen.map(|s| s.elapsed() < ONLINE).unwrap_or(false))
}

/// PC/Server: Inhalt eines Handy-Ordners (Dateien mit Größe und Änderungszeit). Kommt in Sekunden, solange Unforget
/// am Handy offen ist; sonst Fehler „Handy nicht verbunden“ (die Oberfläche zeigt dann den Hinweis).
#[uf_cmd::command]
pub async fn phone_list(device: String, path: String) -> R<Value> {
    if !allowed(&path) {
        return Err("Ordner nicht erlaubt".into());
    }
    let key = path.to_lowercase();
    let asked = Instant::now();
    {
        let mut m = live().lock();
        let d = m.entry(device.clone()).or_default();
        // gerade erst geliefert: gleich zurückgeben
        if let Some((v, at)) = d.lists.get(&key) {
            if at.elapsed() < Duration::from_secs(5) {
                return Ok(v.clone());
            }
        }
        if !d.seen.map(|s| s.elapsed() < ONLINE).unwrap_or(false) {
            return Err("Handy nicht verbunden".into());
        }
        if !d.want.contains(&path) {
            d.want.push(path.clone());
        }
    }
    crate::async_runtime::spawn_blocking(move || {
        while asked.elapsed() < Duration::from_secs(8) {
            if let Some((v, at)) = live().lock().get(&device).and_then(|d| d.lists.get(&key).cloned()) {
                if at >= asked {
                    return Ok(v);
                }
            }
            std::thread::sleep(Duration::from_millis(120));
        }
        Err("Handy nicht verbunden".to_string())
    })
    .await
    .map_err(err)?
}

/// Einzelne Dateien einmal übertragen (Erweitert, Mehrfachauswahl): je Datei eine Übertragung mit der Datei als Quelle.
/// dir up: Handy-Dateien nach dst (Ordner am PC); down: PC-Dateien nach dst (Ordner am Handy).
#[uf_cmd::command]
pub async fn job_add_files(app: AppHandle, state: State<'_, AppState>, device: String, dir: String, files: Vec<String>, dst: String) -> R<usize> {
    if files.len() > 500 {
        return Err("Zu viele einzelne Dateien – bitte den Ordner uebertragen".into());
    }
    let c = state.db.conn().map_err(err)?;
    // 1.2.6: am Server Ziel am PC nur mit Schreibrecht, Quellen am PC mit Leserecht
    if dir == "up" && std::path::Path::new(dst.trim()).is_absolute() {
        uf_core::fileman::allow_share_write(dst.trim()).map_err(err)?;
    }
    let mut n = 0;
    for f in &files {
        let name = f.replace('\\', "/").rsplit('/').next().unwrap_or_default().to_string();
        if name.is_empty() {
            continue;
        }
        if dir == "down" {
            uf_core::fileman::allow_share(f.trim(), false).map_err(err)?;
        }
        r::add_job(&c, &device, &dir, f, &dst, &name).map_err(err)?;
        n += 1;
    }
    let _ = app.emit("sync-folders", ());
    nudge(&device);
    Ok(n)
}

// ---------- Handy ----------
/// Inhalt eines Ordners am Handy (nur Namen, Größe, Änderungszeit; keine Punkt-Dateien)
fn list_dir(path: &str) -> Value {
    if !allowed(path) {
        return serde_json::json!({ "path": path, "error": "nicht erlaubt", "files": [], "dirs": [] });
    }
    let (mut files, mut dirs) = (vec![], vec![]);
    // gezählt wird alles; gelistet höchstens LIST_MAX (früher brach die Liste still bei 5 000 ab – „Kamera 5 000“)
    let (mut total, mut bytes) = (0u64, 0u64);
    let rd = match std::fs::read_dir(Path::new(path)) {
        Ok(rd) => rd,
        Err(e) => return serde_json::json!({ "path": path, "error": e.kind().to_string(), "files": [], "dirs": [] }),
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let Ok(m) = e.metadata() else { continue };
        if m.is_dir() {
            dirs.push(name);
        } else {
            total += 1;
            bytes += m.len();
            if files.len() < LIST_MAX {
                let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64);
                files.push(serde_json::json!({ "name": name, "size": m.len(), "mtime": mtime }));
            }
        }
    }
    files.sort_by(|a, b| a["name"].as_str().unwrap_or_default().to_lowercase().cmp(&b["name"].as_str().unwrap_or_default().to_lowercase()));
    dirs.sort_by_key(|a| a.to_lowercase());
    serde_json::json!({ "path": path, "files": files, "dirs": dirs, "total": total, "bytes": bytes })
}

/// so viele Dateien je Ordner höchstens in der Liste (Handy und PC); die Summen zählen alle
pub const LIST_MAX: usize = 20_000;

/// Handy: solange Unforget offen ist, beim eigenen PC/Server nachfragen. Läuft höchstens einmal.
pub fn phone_loop(app: &AppHandle) {
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    // zum Testen am PC (Handy-Rolle): UNFORGET_LIVE=1
    if !(cfg!(mobile) || std::env::var("UNFORGET_LIVE").is_ok()) || STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::Builder::new()
        .name("uf-live".into())
        .spawn(move || {
            std::thread::sleep(Duration::from_secs(5));
            loop {
                if !crate::transfer::FOREGROUND.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                }
                // eigener PC/Server (nicht der von jemand anderem)
                let peer = {
                    let st = app.state::<AppState>();
                    let Ok(c) = st.db.conn() else { break };
                    let me = uf_core::changes::device(&c).unwrap_or_default();
                    crate::syncnet::current_pc(&c).ok().flatten().filter(|p| p.owner != "other").and_then(|p| {
                        let key = w::peer_key(&c, &p.device).ok().flatten()?;
                        Some((me, p.addr?, key))
                    })
                };
                let Some((me, host, key)) = peer else {
                    std::thread::sleep(Duration::from_secs(10));
                    continue;
                };
                match crate::syncnet::post_w(&host, "wait", &me, &key, b"{}", 40) {
                    Ok(data) => {
                        let v: Value = serde_json::from_slice(&data).unwrap_or(Value::Null);
                        for p in v.get("list").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                            if let Ok(body) = serde_json::to_vec(&list_dir(p)) {
                                let _ = crate::syncnet::post(&host, "listing", &me, &key, &body, 30);
                            }
                        }
                        if v.get("sync").and_then(Value::as_bool) == Some(true) {
                            // am PC geändert: Änderungen sofort holen (auch mitten in einer Übertragung), dann abgleichen
                            crate::syncnet::exchange_soon(&app);
                            crate::syncnet::wake(&app);
                        }
                        if v.get("access").and_then(Value::as_bool) == Some(true) {
                            // am PC „Am Handy öffnen“: die Oberfläche fragt (mit Knopf zur Einstellung)
                            let _ = app.emit("access-ask", ());
                        }
                        // 0.4: Aufrufe des PCs (je einer im eigenen Faden – Vorschaubilder kommen gleichzeitig)
                        for call in v.get("calls").and_then(Value::as_array).cloned().unwrap_or_default() {
                            let (app, host, me, key) = (app.clone(), host.clone(), me.clone(), key.clone());
                            std::thread::spawn(move || {
                                let id = call.get("id").cloned().unwrap_or(Value::Null);
                                let op = call.get("op").and_then(Value::as_str).unwrap_or_default().to_string();
                                let args = call.get("args").cloned().unwrap_or(Value::Null);
                                let reply = match run_call(&app, &op, &args) {
                                    Ok(data) => serde_json::json!({ "id": id, "ok": true, "data": data }),
                                    Err(e) => serde_json::json!({ "id": id, "ok": false, "err": e.to_string() }),
                                };
                                if let Ok(body) = serde_json::to_vec(&reply) {
                                    let _ = crate::syncnet::post(&host, "result", &me, &key, &body, 60);
                                }
                            });
                        }
                    }
                    // älterer PC/Server ohne Live-Kanal: nur selten wieder fragen
                    Err(w::PostErr::Rejected(m)) if m.contains("unbekannte Anfrage") => std::thread::sleep(Duration::from_secs(600)),
                    Err(_) => std::thread::sleep(Duration::from_secs(15)),
                }
            }
            STARTED.store(false, Ordering::SeqCst);
        })
        .ok();
}
