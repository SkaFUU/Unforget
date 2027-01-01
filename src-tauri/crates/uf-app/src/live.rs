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
/// … und so lange, während jemand auf „neue Fotos holen“ wartet: das Handy fragt dann ständig neu, sein Ausbleiben fällt auf
const HOLD_WATCHED: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Dev {
    /// Ordner, deren Inhalt die Oberfläche sehen will
    want: Vec<String>,
    /// Handy soll gleich abgleichen
    nudge: bool,
    /// wann die Bitte abgeholt wurde; meldet sich das Handy danach nicht mehr, ging sie an eine tote Verbindung
    taken: Option<Instant>,
    /// am PC „Am Handy öffnen“ gedrückt: das Handy fragt nach „Zugriff auf alle Dateien“ (nur auf Wunsch, 0.3.0)
    access: bool,
    /// gelieferte Inhalte je Pfad
    lists: HashMap<String, (Value, Instant)>,
    seen: Option<Instant>,
    /// Uhrzeit (ms) des letzten Lebenszeichens: eine Anfrage, ein Stück davon oder das Ende ihrer Bearbeitung
    heard: i64,
    /// Anfragen des Handys, an denen der PC gerade arbeitet (z. B. ein großes Video prüfen): solange wartet das Handy
    work: u32,
    /// zuletzt nach dem Stand von „neue Fotos holen“ gefragt
    watched: Option<Instant>,
    /// 0.4: offene Aufrufe an das Handy und ihre Antworten
    calls: Vec<Value>,
    results: HashMap<u64, (Result<Value, String>, Instant)>,
    /// letzte Bitte „neue Fotos holen“ (Kennung = Uhrzeit in ms); das Handy nennt sie in seinem Stand
    ask: i64,
    /// kurz vor dieser Bitte gekommen, da aber noch nicht in „Fotos“: zählt als neu mit
    early: usize,
    /// Uhrzeit (ms) und Ort der zuletzt empfangenen Fotos und Videos (für „3 neue Fotos“)
    got: std::collections::VecDeque<(i64, std::path::PathBuf)>,
}
fn live() -> &'static Mutex<HashMap<String, Dev>> {
    static L: std::sync::OnceLock<Mutex<HashMap<String, Dev>>> = std::sync::OnceLock::new();
    L.get_or_init(Default::default)
}

// ---------- PC/Server ----------
/// Lebenszeichen eines bekannten Handys
pub fn heard(dev: &str) {
    if let Some(d) = live().lock().get_mut(dev) {
        d.heard = db::now_ms();
    }
}

/// Der PC bearbeitet eine (geprüfte) Anfrage des Handys, bis der Wert fällt
pub struct Work(String);
pub fn work(dev: &str) -> Work {
    let mut m = live().lock();
    let d = m.entry(dev.to_string()).or_default();
    d.heard = db::now_ms();
    d.work += 1;
    Work(dev.to_string())
}
impl Drop for Work {
    fn drop(&mut self) {
        if let Some(d) = live().lock().get_mut(&self.0) {
            d.heard = db::now_ms();
            d.work = d.work.saturating_sub(1);
        }
    }
}

/// Anfragen des Handys (bereits entschlüsselt, Gerät geprüft). Hält keine Datenbankverbindung.
pub fn handle(app: &AppHandle, dev: &str, op: &str, plain: &[u8]) -> anyhow::Result<Vec<u8>> {
    live().lock().entry(dev.to_string()).or_default().heard = db::now_ms();
    match op {
        "wait" => {
            let t0 = Instant::now();
            loop {
                let watched;
                {
                    let mut m = live().lock();
                    let d = m.entry(dev.to_string()).or_default();
                    let first = d.seen.map(|s| s.elapsed() > ONLINE).unwrap_or(true);
                    d.seen = Some(Instant::now());
                    watched = d.watched.is_some_and(|t| t.elapsed() < Duration::from_secs(3));
                    if first {
                        // Handy ist (wieder) da: Ansicht „Handys“ nachführen
                        let _ = app.emit("phone-list", serde_json::json!({ "device": dev, "online": true }));
                    }
                    if !d.want.is_empty() || d.nudge || d.access || !d.calls.is_empty() {
                        let list = std::mem::take(&mut d.want);
                        let sync = std::mem::take(&mut d.nudge);
                        if sync {
                            d.taken = Some(Instant::now());
                        }
                        // „access“, „calls“ und „ask“ kennt ein älteres Handy nicht – es überliest die Felder
                        let access = std::mem::take(&mut d.access);
                        let calls = std::mem::take(&mut d.calls);
                        return Ok(serde_json::to_vec(&serde_json::json!({ "list": list, "sync": sync, "ask": d.ask, "access": access, "calls": calls }))?);
                    }
                }
                if t0.elapsed() >= if watched { HOLD_WATCHED } else { HOLD } {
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

/// PC/Server: ein Foto oder Video vom Handy ist vollständig da (andere Dateien zählen nicht)
pub fn got_photo(dev: &str, p: &Path) {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !uf_core::meta::PHOTO.contains(&ext.as_str()) && !uf_core::meta::is_video_ext(&ext) {
        return;
    }
    let mut m = live().lock();
    let d = m.entry(dev.to_string()).or_default();
    if d.got.len() >= 10_000 {
        d.got.pop_front();
    }
    d.got.push_back((db::now_ms(), p.to_path_buf()));
}

/// in dieser Zeit (ms) gekommene Fotos, die noch nicht eingelesen sind
fn unseen(c: &uf_core::rusqlite::Connection, dev: &str, from: i64, to: i64) -> usize {
    let l: Vec<_> = live().lock().get(dev).map(|d| d.got.iter().rev().take_while(|g| g.0 >= from).filter(|g| g.0 < to).map(|g| g.1.clone()).collect()).unwrap_or_default();
    uf_core::index::not_yet(c, &l).unwrap_or(0)
}

/// so lange darf das Handy brauchen, die Bitte abzuholen und wieder nachzufragen – sonst ist Unforget dort zu oder das Handy nicht da
const FETCH_TAKE: i64 = 8_000;
/// … und bis es danach seinen Stand meldet, solange es verbunden ist
const FETCH_REPLY: i64 = 60_000;
/// so lange darf das Handy still sein; danach ist es weg (A3.11: spätestens nach 10 s gesagt)
const FETCH_QUIET: i64 = 8_000;

/// Stand der Bitte „neue Fotos holen“ (Kennung ask) für ein Handy. on = Handy fragt nach Bitten (Unforget dort offen),
/// taken = Bitte angekommen, heard = letztes Lebenszeichen, tx = letzter Stand des Handys.
/// Fertig ist erst ein Abgleich, der nach der Bitte begonnen hat: einer davor kennt das eben gemachte Foto nicht.
fn fetch_state(ask: i64, now: i64, on: bool, taken: bool, heard: i64, tx: Option<&crate::transfer::Tx>) -> (&'static str, Option<String>) {
    let missed = !on || !taken && now - ask > FETCH_TAKE;
    let alive = now - heard < FETCH_QUIET;
    let fresh = tx.filter(|t| t.at > ask);
    if let Some(t) = tx {
        // eine Übertragung, die schon vor der Bitte lief, zählt auch – selbst wenn Unforget am Handy im Hintergrund ist.
        // „läuft“ gilt aber nur, solange das Handy sich rührt (sonst bliebe das Zeichen nach einem Abbruch in Bewegung)
        if t.state == "running" && alive {
            return ("running", None);
        }
    }
    if let Some(t) = fresh.filter(|t| t.state != "running") {
        // konnte die Bitte nicht ankommen, gilt das Ende dessen, was gerade lief; ältere Handys nennen keine Bitte
        let answer = missed || t.ask.is_none_or(|a| a >= ask);
        match t.state.as_str() {
            "waiting" => return ("waiting", t.reason.clone()),
            "done" if answer => return ("done", None),
            _ if answer => return ("waiting", t.reason.clone()),
            _ => {}
        }
    }
    if !alive && (!on || now - ask >= FETCH_QUIET) {
        ("offline", None)
    } else if now - fresh.map_or(ask, |t| t.at) > FETCH_REPLY {
        // verbunden, aber keine Antwort
        ("waiting", None)
    } else {
        ("asking", None)
    }
}

/// PC/Server, Zeichen „Neue Fotos holen“ in „Fotos“: ohne at die eigenen Handys bitten, gleich abzugleichen (Antwort mit
/// at); mit at den Stand dazu. Handys sind immer Client: erreichbar sind sie nur, solange Unforget dort offen ist.
/// Mitglieder am Server: nur ihre eigenen Handys.
#[uf_cmd::command]
pub async fn sync_fetch(app: AppHandle, state: State<'_, AppState>, at: Option<i64>) -> R<Value> {
    let c = state.db.conn().map_err(err)?;
    let mut phones: Vec<w::Peer> = w::peers(&c).map_err(err)?.into_iter().filter(|p| p.role == "phone" && p.owner != "other").collect();
    if let Some(s) = uf_core::nas::current().filter(|s| !s.admin) {
        let mine = uf_core::nas::phones_of(&c, s.account).map_err(err)?;
        phones.retain(|p| mine.contains(&p.device));
    }
    // Handys, von denen nichts gesichert wird (Auswahl offen oder alles abgewählt): nicht „Alles aktuell“ behaupten
    let none: Vec<String> = phones
        .iter()
        .filter(|p| crate::syncfolders::photos_blocked(&c, &p.device) && !uf_core::syncrules::list(&c, Some(&p.device)).is_ok_and(|l| l.iter().any(|r| r.on)))
        .map(|p| p.device.clone())
        .collect();
    // … ebenso nicht, wenn es für die Fotos keinen Zielordner gibt oder welche ausgelassen wurden (letzter Bericht)
    let homeless: Vec<String> = phones
        .iter()
        .filter(|p| !crate::syncfolders::photos_blocked(&c, &p.device) && w::base_of(&c, &p.device).is_ok_and(|b| b.is_none()))
        .map(|p| p.device.clone())
        .collect();
    // erst der Stand, dann Bericht und Anzahl: das Handy meldet „fertig“ immer zuletzt
    let txs: HashMap<String, crate::transfer::Tx> = phones.iter().filter_map(|p| Some((p.device.clone(), crate::transfer::of(&p.device)?))).collect();
    let left = |c: &uf_core::rusqlite::Connection, dev: &str| {
        // Fotos abgewählt: der letzte Bericht darüber gilt nicht mehr
        let v = if crate::syncfolders::photos_blocked(c, dev) { None } else { db::setting_get(c, &format!("syncReport:{dev}")).ok().flatten() };
        v.and_then(|v| v["report"]["skipped"].as_array().map(Vec::len)).unwrap_or(0)
    };
    let skipped: HashMap<String, usize> = phones.iter().map(|p| (p.device.clone(), left(&c, &p.device))).collect();
    let start = at.unwrap_or_else(db::now_ms);
    let early: HashMap<String, usize> = if at.is_none() { phones.iter().map(|p| (p.device.clone(), unseen(&c, &p.device, start - 120_000, start))).collect() } else { HashMap::new() };
    drop(c);
    let (mut out, mut wait, mut news) = (vec![], false, vec![]);
    for p in phones {
        let now = db::now_ms();
        let mut m = live().lock();
        let d = m.entry(p.device.clone()).or_default();
        let on = d.seen.map(|s| s.elapsed() < ONLINE).unwrap_or(false);
        d.watched = Some(Instant::now());
        if at.is_none() {
            d.ask = start;
            d.early = early.get(&p.device).copied().unwrap_or(0);
            d.nudge |= on && cfg!(desktop);
        }
        let taken = !d.nudge && d.taken.zip(d.seen).is_none_or(|(t, s)| s > t);
        let (st, reason) = fetch_state(start, now, on, taken, if d.work > 0 { now } else { d.heard }, txs.get(&p.device));
        if on && !taken && now - start > FETCH_TAKE {
            // nicht abgeholt: Unforget ist dort zu oder im Hintergrund, die Bitte nicht irgendwann später noch ausführen
            d.nudge = false;
            d.seen = None;
        }
        let (st, reason) = match st {
            "done" if none.contains(&p.device) => ("waiting", Some("nothing".into())),
            "done" if homeless.contains(&p.device) => ("waiting", Some("notarget".into())),
            _ => (st, reason),
        };
        let got = d.got.iter().rev().take_while(|g| g.0 >= start).count() + if d.ask == start { d.early } else { 0 };
        if st == "offline" {
            crate::transfer::lost(&app, &p.device, start);
        }
        wait |= matches!(st, "asking" | "running");
        if got > 0 {
            news.push(p.device.clone());
        }
        out.push(serde_json::json!({ "device": p.device, "name": p.name, "state": st, "reason": reason, "got": got, "skipped": skipped.get(&p.device) }));
    }
    // am Ende: wie viele der neuen noch nicht in „Fotos“ stehen (auch die kurz vor der Bitte gekommenen)
    let unread: usize = if wait || news.is_empty() {
        0
    } else {
        let c = state.db.conn().map_err(err)?;
        news.iter().map(|d| unseen(&c, d, start - 120_000, i64::MAX)).sum()
    };
    Ok(serde_json::json!({ "at": start, "phones": out, "unread": unread }))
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
                            crate::transfer::asked(v.get("ask").and_then(Value::as_i64).unwrap_or(0));
                            // angehalten: dem PC sagen, warum keine Fotos kommen
                            let paused = app.state::<AppState>().db.conn().ok().and_then(|c| db::setting_get(&c, "syncPaused").ok().flatten()).and_then(|v| v.as_bool()).unwrap_or(false);
                            if paused {
                                crate::transfer::report_paused(&app, (&host, &me, &key));
                            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fetch_states() {
        const A: i64 = 1_000_000;
        let tx = |s: &str, r: Option<&str>, at: i64, ask: Option<i64>| crate::transfer::Tx { state: s.into(), reason: r.map(String::from), at: A + at, ask, ..Default::default() };
        // quiet = wie lange das Handy schon still ist
        let sq = |waited: i64, on: bool, taken: bool, quiet: i64, t: Option<crate::transfer::Tx>| fetch_state(A, A + waited, on, taken, A + waited - quiet, t.as_ref());
        let st = |waited: i64, on: bool, taken: bool, t: Option<crate::transfer::Tx>| sq(waited, on, taken, 500, t);
        // Handy offen, Bitte unterwegs bzw. abgeholt
        assert_eq!(st(500, true, false, None).0, "asking");
        assert_eq!(st(20_000, true, true, None).0, "asking");
        // zu, nicht abgeholt, meldet sich nicht mehr
        assert_eq!(sq(0, false, true, 60_000, None).0, "offline");
        assert_eq!(sq(0, true, true, 24_000, None).0, "asking");
        assert_eq!(sq(FETCH_QUIET, true, false, 30_000, None).0, "offline");
        assert_eq!(sq(FETCH_QUIET + 150, true, true, FETCH_QUIET, None).0, "offline");
        // verbunden, meldet aber keinen Stand: nicht „nicht verbunden“
        assert_eq!(st(FETCH_REPLY + 1, true, true, None).0, "waiting");
        // Antwort auf diese Bitte
        assert_eq!(st(900, true, true, Some(tx("done", None, 800, Some(A)))), ("done", None));
        assert_eq!(st(900, true, true, Some(tx("waiting", Some("paused"), 800, Some(A)))), ("waiting", Some("paused".into())));
        assert_eq!(st(900, true, true, Some(tx("interrupted", Some("wifi"), 800, Some(A)))), ("waiting", Some("wifi".into())));
        // ein Abgleich, der vor der Bitte begann, ist keine Antwort – auch wenn sein Ende danach gemeldet wird
        assert_eq!(st(900, true, true, Some(tx("done", None, 800, Some(A - 1)))).0, "asking");
        assert_eq!(st(900, true, true, Some(tx("interrupted", Some("wifi"), 800, Some(0)))).0, "asking");
        assert_eq!(st(900, true, true, Some(tx("done", None, -10, Some(A)))).0, "asking");
        // nach einer langen Übertragung zählt die Wartezeit ab deren Ende
        assert_eq!(st(FETCH_REPLY + 900, true, true, Some(tx("done", None, FETCH_REPLY, Some(0)))).0, "asking");
        // älteres Handy nennt keine Bitte
        assert_eq!(st(900, true, true, Some(tx("done", None, 800, None))).0, "done");
        // Übertragung lief schon vor der Bitte, Unforget am Handy im Hintergrund: drehen, danach das Ergebnis
        assert_eq!(st(0, false, true, Some(tx("running", None, -2000, Some(0)))).0, "running");
        assert_eq!(st(FETCH_TAKE + 1, true, false, Some(tx("running", None, 5000, Some(0)))).0, "running");
        assert_eq!(st(9000, false, true, Some(tx("done", None, 8900, Some(0)))).0, "done");
        assert_eq!(st(FETCH_TAKE + 1, true, false, Some(tx("done", None, 5000, Some(0)))).0, "done");
        // … bricht sie ab, dreht es nicht endlos
        for on in [true, false] {
            assert_eq!(sq(FETCH_QUIET, on, true, FETCH_QUIET + 10, Some(tx("running", None, -10, Some(0)))).0, "offline");
            assert_eq!(sq(FETCH_QUIET + 700, on, true, FETCH_QUIET, Some(tx("running", None, 600, Some(0)))).0, "offline");
        }
        // … ein großes Video im langsamen WLAN: lange kein neuer Stand, aber es kommt etwas
        assert_eq!(st(50_000, false, true, Some(tx("running", None, 0, Some(0)))).0, "running");
        assert_eq!(st(500_000, true, true, Some(tx("running", None, 5000, Some(A)))).0, "running");
    }

    #[test]
    fn only_photos_and_videos_count() {
        for n in ["a.JPG", "b.heic", "c.mp4", "d.pdf", "e"] {
            got_photo("t-count", Path::new(n));
        }
        assert_eq!(live().lock()["t-count"].got.len(), 3);
    }
}
