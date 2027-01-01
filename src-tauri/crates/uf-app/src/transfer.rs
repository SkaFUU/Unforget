// Fortschritt der Fotoübertragung Handy -> PC, durchgehend über alle Läufe (0.2.0).
// Das Handy führt eine Sitzung (Einstellung syncSession: bisher gesendet, aktive Sekunden), die erst endet, wenn
// nichts mehr offen ist. Den Stand (gesendet, offen, Restzeit, Grund einer Unterbrechung, ob das Handy noch einliest)
// zeigt es selbst an (Ereignis sync-transfer) und meldet ihn dem PC (Anfrage „prog“, höchstens alle 3 s; ein PC vor
// 0.2.0 kennt sie nicht – dann nur hier). Der PC zeigt ihn in der Seitenleiste und am Handy-Chip.
use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use uf_core::rusqlite::Connection;

/// Stand einer Übertragung (Handy und PC gleich)
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct Tx {
    /// running | interrupted | waiting | done
    pub state: String,
    /// Grund bei interrupted/waiting: screen | charging | wifi
    #[serde(default)]
    pub reason: Option<String>,
    pub sent: u64,
    pub total: u64,
    pub open: u64,
    /// geschätzte Restzeit (s)
    #[serde(default)]
    pub eta: Option<u64>,
    /// Handy liest noch ein: [fertig, gesamt]
    #[serde(default)]
    pub indexing: Option<(u64, u64)>,
    pub at: i64,
    /// 0.3: sent/open zählen alles vom Handy zum PC – Fotosicherung, Ordner „laufend sichern“ und Übertragungen
    /// „einmal“. Der PC rechnet dann nichts mehr dazu (ältere Handys schicken das Feld nicht).
    #[serde(default)]
    pub all: bool,
    /// 0.3.0: pausiert wegen des Zeitlimits von Android bis (ms) – „geht um … weiter“
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    /// 1.6: bis zu welcher Bitte des PCs („neue Fotos holen“, Kennung aus „wait“) dieser Stand gilt; 0 = noch keine.
    /// Fehlt bei älteren Handys.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<i64>,
}

/// Handy: letzte Bitte des PCs. Ein Abgleich beantwortet nur, was vor seinem Beginn gebeten wurde.
static ASK: AtomicI64 = AtomicI64::new(0);
pub(crate) fn asked(id: i64) {
    ASK.fetch_max(id, Ordering::SeqCst);
}
pub(crate) fn ask_now() -> i64 {
    ASK.load(Ordering::SeqCst)
}

#[derive(Serialize, Deserialize, Default, Clone)]
struct Session {
    sent: u64,
    secs: f64,
}

/// Unforget vorne (Handy): Unterbrechung durch Bildschirm aus/Hintergrund von WLAN-Fehlern unterscheiden
pub static FOREGROUND: AtomicBool = AtomicBool::new(true);

/// Ein Abgleich (Handy): erst Ordner (Regeln, Übertragungen), dann Fotos – ein gemeinsamer Stand für beide
struct Run {
    base: Session,
    started: Instant,
    /// was in diesem Lauf zu senden ist (wächst, sobald ein Schritt weiß, wie viel er hat)
    planned: u64,
    /// davon erledigt (gesendet oder ausgelassen)
    done: u64,
    /// erledigt zu Beginn des laufenden Schritts (die Fotos zählen ab hier)
    phase0: u64,
    last_post: Option<Instant>,
    /// Bitte des PCs, die dieser Lauf beantwortet
    ask: i64,
}
static RUN: Mutex<Option<Run>> = parking_lot::const_mutex(None);
static LAST: Mutex<Option<Tx>> = parking_lot::const_mutex(None);

// ---------- Messung (0.3.0): wo hängt die Zeit? ----------
/// Handy: je Lauf Dateien, Bytes, Zeit fürs Lesen am Handy und für Netz+PC (Anfrage bis Antwort). Ins Protokoll am Ende.
#[derive(Default)]
struct Meter {
    files: u64,
    bytes: u64,
    read: f64,
    net: f64,
}
static METER: Mutex<Option<Meter>> = parking_lot::const_mutex(None);
pub fn meter_read(d: Duration) {
    if let Some(m) = METER.lock().as_mut() {
        m.read += d.as_secs_f64();
    }
}
pub fn meter_net(d: Duration, bytes: u64) {
    if let Some(m) = METER.lock().as_mut() {
        m.net += d.as_secs_f64();
        m.bytes += bytes;
    }
}
pub fn meter_file() {
    if let Some(m) = METER.lock().as_mut() {
        m.files += 1;
    }
}

/// Gleitender Durchsatz der letzten Minute (erledigte Dateien je Sekunde) für die Restzeit – springt nicht wie der
/// Schnitt über die ganze Sitzung (Pausen, Bildschirm aus) und reagiert doch auf ein langsameres WLAN
static RATE: Mutex<Option<std::collections::VecDeque<(Instant, u64)>>> = parking_lot::const_mutex(None);
const RATE_WINDOW: Duration = Duration::from_secs(60);
fn rate_sample(done: u64) {
    let mut r = RATE.lock();
    let q = r.get_or_insert_with(Default::default);
    let now = Instant::now();
    q.push_back((now, done));
    while q.len() > 2 && q.front().is_some_and(|(t, _)| now.duration_since(*t) > RATE_WINDOW) {
        q.pop_front();
    }
}
/// Restzeit (s) aus dem gleitenden Durchsatz; geglättet, damit die Anzeige nicht springt
fn rolling_eta(open: u64) -> Option<u64> {
    static SMOOTH: Mutex<Option<f64>> = parking_lot::const_mutex(None);
    let r = RATE.lock();
    let q = r.as_ref()?;
    let (&(t0, d0), &(t1, d1)) = (q.front()?, q.back()?);
    let secs = t1.duration_since(t0).as_secs_f64();
    if secs < 5.0 || d1 <= d0 || open == 0 {
        return None;
    }
    let raw = open as f64 / ((d1 - d0) as f64 / secs);
    let mut s = SMOOTH.lock();
    let v = match *s {
        // ein Drittel neu, zwei Drittel alt – aber nie weit über der neuen Schätzung hängen bleiben
        Some(old) => (old * 2.0 + raw) / 3.0,
        None => raw,
    };
    *s = Some(v);
    Some(v.round() as u64)
}

fn session(c: &Connection) -> Session {
    db::setting_get(c, "syncSession").ok().flatten().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

fn indexing(app: &AppHandle) -> Option<(u64, u64)> {
    // nur solange neue Dateien gefunden werden (Ordner durchsehen, Angaben lesen) – nicht Vorschaubilder/Gesichter
    let st = app.state::<AppState>();
    let p = st.progress.lock();
    (p.running && matches!(p.phase.as_str(), "walk" | "meta")).then(|| (p.done, p.total.max(p.done)))
}

fn eta(sent: u64, secs: f64, open: u64) -> Option<u64> {
    (sent >= 5 && secs > 3.0 && open > 0).then(|| (open as f64 / (sent as f64 / secs)).round() as u64)
}

/// letzter Stand (Handy: eigener; für die Oberfläche)
pub fn last() -> Option<Tx> {
    LAST.lock().clone()
}

fn publish(app: &AppHandle, tx: Tx, post: Option<(&str, &str, &[u8])>, force: bool) {
    *LAST.lock() = Some(tx.clone());
    let _ = app.emit("sync-transfer", &tx);
    let Some((host, me, key)) = post else { return };
    {
        let mut r = RUN.lock();
        if let Some(run) = r.as_mut() {
            if !force && run.last_post.map(|t| t.elapsed() < Duration::from_secs(3)).unwrap_or(false) {
                return;
            }
            run.last_post = Some(Instant::now());
        }
    }
    // Ein PC vor 0.2.0 kennt „prog“ nicht: eine Stunde lang nicht mehr fragen (sonst füllt jede Meldung sein Protokoll)
    static NO_PROG: Mutex<Option<Instant>> = parking_lot::const_mutex(None);
    if NO_PROG.lock().is_some_and(|t| t.elapsed() < Duration::from_secs(3600)) {
        return;
    }
    // kurz, Fehler egal; die Antwort sagt, ob der PC gerade einliest (ab 0.3)
    match crate::syncnet::post(host, "prog", me, key, &serde_json::to_vec(&tx).unwrap_or_default(), 5) {
        Ok(r) => {
            let idx = serde_json::from_slice::<Value>(&r).ok().and_then(|v| v.get("index").cloned()).filter(|v| !v.is_null());
            *PC_INDEX.lock() = idx.map(|v| (v, Instant::now()));
        }
        Err(e) if e.to_string().contains("unbekannte Anfrage") => *NO_PROG.lock() = Some(Instant::now()),
        Err(_) => {}
    }
}

/// Handy: Einlese-Stand des PCs aus seiner letzten Antwort (höchstens 2 Minuten alt)
static PC_INDEX: Mutex<Option<(Value, Instant)>> = parking_lot::const_mutex(None);
fn pc_index_seen() -> Option<Value> {
    PC_INDEX.lock().as_ref().filter(|(_, at)| at.elapsed() < Duration::from_secs(120)).map(|(v, _)| v.clone())
}

/// PC: liest er gerade ein? { running, done, total }
pub fn pc_index(app: &AppHandle) -> Value {
    let st = app.state::<AppState>();
    let p = st.progress.lock().clone();
    let busy = p.running || st.indexer.lock().is_some();
    serde_json::json!({ "running": busy, "done": p.done, "total": p.total })
}

/// Handy: nach dem letzten Foto weiter beim PC nachfragen, bis er fertig eingelesen hat (höchstens 30 Minuten) –
/// damit „Fertig“ erst erscheint, wenn wirklich nichts mehr offen ist.
fn follow_pc(app: &AppHandle, host: &str, me: &str, key: &[u8]) {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let (app, host, me, key) = (app.clone(), host.to_string(), me.to_string(), key.to_vec());
    std::thread::spawn(move || {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(30 * 60) {
            std::thread::sleep(Duration::from_secs(4));
            // läuft wieder eine Übertragung, meldet die den Stand selbst
            if RUN.lock().is_some() {
                break;
            }
            // nur „fertig“ wiederholen (ein inzwischen überholtes „angehalten“ käme beim PC als neuer Stand an)
            let Some(tx) = last().filter(|t| t.state == "done") else { break };
            let Ok(r) = crate::syncnet::post(&host, "prog", &me, &key, &serde_json::to_vec(&tx).unwrap_or_default(), 5) else { break };
            let idx = serde_json::from_slice::<Value>(&r).ok().and_then(|v| v.get("index").cloned()).filter(|v| !v.is_null());
            let running = idx.as_ref().and_then(|v| v.get("running")).and_then(Value::as_bool).unwrap_or(false);
            *PC_INDEX.lock() = idx.map(|v| (v, Instant::now()));
            let _ = app.emit("sync-transfer", ());
            if !running {
                break;
            }
        }
        RUNNING.store(false, Ordering::SeqCst);
    });
}

/// Abgleich beginnt (Handy). Noch keine Meldung – erst, wenn ein Schritt etwas zu senden hat oder der Lauf endet
/// (sonst stünde bei jedem Abgleich kurz „Übertragung läuft“).
pub fn start(c: &Connection, ask: i64) {
    *RUN.lock() = Some(Run { base: session(c), started: Instant::now(), planned: 0, done: 0, phase0: 0, last_post: None, ask });
    *METER.lock() = Some(Meter::default());
    *RATE.lock() = None;
}

/// Stand des laufenden Abgleichs
fn current(app: &AppHandle) -> Option<Tx> {
    let r = RUN.lock();
    let run = r.as_ref()?;
    let sent = run.base.sent + run.done;
    let secs = run.base.secs + run.started.elapsed().as_secs_f64();
    let open = run.planned.saturating_sub(run.done);
    let (done, ask) = (run.done, Some(run.ask));
    drop(r);
    rate_sample(done);
    // Restzeit aus der letzten Minute; am Anfang (noch keine Minute) der Schnitt der Sitzung
    let eta = rolling_eta(open).or_else(|| eta(sent, secs, open));
    Some(Tx { state: "running".into(), reason: None, sent, total: sent + open, open, eta, indexing: indexing(app), at: db::now_ms(), all: true, until: None, ask })
}

/// Ein Schritt weiß jetzt, wie viel er senden wird (Ordner-Dateien bzw. Fotos)
pub fn plan(app: &AppHandle, c: &Connection, n: u64, post: (&str, &str, &[u8])) {
    {
        let mut r = RUN.lock();
        if r.is_none() {
            *r = Some(Run { base: session(c), started: Instant::now(), planned: 0, done: 0, phase0: 0, last_post: None, ask: 0 });
        }
        let run = r.as_mut().unwrap();
        run.planned += n;
        run.phase0 = run.done;
    }
    if n > 0 {
        // Handy: Dienst mit Benachrichtigung (läuft weiter mit Bildschirm aus und im Hintergrund)
        crate::bg::transfer_started(app);
        if let Some(tx) = current(app) {
            publish(app, tx, Some(post), true);
        }
    }
}

/// i Einträge des laufenden Schritts sind erledigt (Fotos)
pub fn tick(app: &AppHandle, i: u64, post: (&str, &str, &[u8])) {
    {
        let mut r = RUN.lock();
        let Some(run) = r.as_mut() else { return };
        run.done = run.done.max(run.phase0 + i);
    }
    if let Some(tx) = current(app) {
        publish(app, tx, Some(post), false);
    }
}

/// eine Datei mehr erledigt (Ordner, Übertragungen)
pub fn step(app: &AppHandle, post: (&str, &str, &[u8])) {
    {
        let mut r = RUN.lock();
        let Some(run) = r.as_mut() else { return };
        run.done += 1;
    }
    if let Some(tx) = current(app) {
        publish(app, tx, Some(post), false);
    }
}

/// Lebenszeichen während einer großen Datei (sonst hielte der PC die Übertragung nach 90 s für unterbrochen)
pub fn alive(app: &AppHandle, post: (&str, &str, &[u8])) {
    let due = RUN.lock().as_ref().map(|r| r.last_post.map(|t| t.elapsed() > Duration::from_secs(20)).unwrap_or(true)).unwrap_or(false);
    if due {
        if let Some(tx) = current(app) {
            publish(app, tx, Some(post), true);
        }
    }
}

/// läuft gerade ein Abgleich mit Dateien? (Benachrichtigung im Hintergrund)
pub fn running() -> bool {
    RUN.lock().is_some()
}

/// noch offen im laufenden Abgleich (für das Ende nach einem Fehler)
pub fn open_now() -> u64 {
    RUN.lock().as_ref().map(|r| r.planned.saturating_sub(r.done)).unwrap_or(0)
}

/// Abgleich zu Ende: open noch offen; reason = Grund, warum aufgehört wurde (None = alles gesendet, was es gab)
pub fn end(app: &AppHandle, c: &Connection, open: u64, reason: Option<&str>, post: (&str, &str, &[u8])) {
    let (base, secs, done, ask) = {
        let r = RUN.lock().take();
        match r {
            Some(run) => (run.base, run.started.elapsed().as_secs_f64(), run.done, run.ask),
            None => (session(c), 0.0, 0, 0),
        }
    };
    let mut s = Session { sent: base.sent + done, secs: base.secs + secs };
    if let Some(m) = METER.lock().take() {
        if m.files > 0 {
            let mb = m.bytes as f64 / 1e6;
            uf_core::uflog!(
                "abgleich",
                "Messung: {} Dateien, {:.0} MB in {:.0} s = {:.1} Dateien/s, {:.1} MB/s; summiert ueber die Sendefaeden: lesen {:.0} s, Netz+PC {:.0} s; {}",
                m.files,
                mb,
                secs,
                m.files as f64 / secs.max(0.1),
                mb / secs.max(0.1),
                m.read,
                m.net,
                if FOREGROUND.load(Ordering::Relaxed) { "Vordergrund" } else { "Hintergrund" }
            );
        }
    }
    let idx = indexing(app);
    let state = match reason {
        // wartet auf etwas Bekanntes: Ladekabel, „Anhalten“, Zeitlimit von Android, WLAN, Sicherungsziel (1.2.2)
        Some("charging" | "paused" | "bglimit" | "nowifi" | "target") => "waiting",
        Some(_) => "interrupted",
        // nichts mehr offen – solange das Handy noch einliest, kommen gleich weitere
        None if idx.is_some() => "running",
        None => "done",
    };
    let until = if reason == Some("bglimit") { crate::bg::paused_until() } else { None };
    let tx = Tx { state: state.into(), reason: reason.map(String::from), sent: s.sent, total: s.sent + open, open, eta: eta(s.sent, s.secs, open), indexing: idx, at: db::now_ms(), all: true, until, ask: Some(ask) };
    if state == "done" {
        s = Session::default();
    }
    let _ = db::setting_set(c, "syncSession", &serde_json::to_value(&s).unwrap_or_default());
    publish(app, tx, Some(post), true);
    if state == "done" {
        follow_pc(app, post.0, post.1, post.2);
    }
}

/// Handy pausiert („Anhalten“) und der PC fragt nach neuen Fotos: sagen, warum nichts kommt
pub fn report_paused(app: &AppHandle, post: (&str, &str, &[u8])) {
    let l = last().unwrap_or_default();
    let tx = Tx { state: "waiting".into(), reason: Some("paused".into()), eta: None, at: db::now_ms(), all: true, until: None, ask: Some(ask_now()), ..l };
    publish(app, tx, Some(post), true);
}

/// Grund einer Unterbrechung durch Verbindungsfehler: Bildschirm aus/Hintergrund oder WLAN/PC
pub fn conn_reason() -> &'static str {
    if FOREGROUND.load(Ordering::Relaxed) {
        "wifi"
    } else {
        "screen"
    }
}

// ---------- PC ----------
static PC: Mutex<Option<HashMap<String, Tx>>> = parking_lot::const_mutex(None);

/// PC: Stand eines Handys angekommen
pub fn received(app: &AppHandle, c: &Connection, dev: &str, mut tx: Tx) {
    // Zeitpunkt nach der Uhr des PCs (die Uhr des Handys kann abweichen – sonst gälte ein laufender Stand als veraltet)
    tx.at = db::now_ms();
    let _ = db::setting_set(c, &format!("syncTx:{dev}"), &serde_json::to_value(&tx).unwrap_or_default());
    PC.lock().get_or_insert_with(HashMap::new).insert(dev.to_string(), tx);
    let _ = app.emit("sync-transfer", ());
}

/// PC: das Handy ist mitten in einer Übertragung verschwunden (Zeichen „Neue Fotos holen“): nicht weiter „läuft“ zeigen
pub(crate) fn lost(app: &AppHandle, dev: &str, before: i64) {
    let hit = PC.lock().as_mut().and_then(|m| m.get_mut(dev)).filter(|t| t.state == "running").map(|t| {
        (t.state, t.reason) = ("interrupted".into(), Some("wifi".into()));
        // keine Antwort auf die Bitte
        t.at = t.at.min(before - 1);
    });
    if hit.is_some() {
        let _ = app.emit("sync-transfer", ());
    }
}

/// PC: letzter Stand eines Handys (seit dem Start)
pub fn of(dev: &str) -> Option<Tx> {
    PC.lock().as_ref().and_then(|m| m.get(dev).cloned())
}

/// Stand je Handy (PC) bzw. eigener (Handy) und ob der PC einliest
#[uf_cmd::command]
pub async fn sync_transfer(state: State<'_, AppState>) -> R<Value> {
    let c = state.db.conn().map_err(err)?;
    let mut devs = serde_json::Map::new();
    if cfg!(desktop) {
        for p in uf_core::syncwire::peers(&c).map_err(err)?.into_iter().filter(|p| p.role == "phone") {
            let mem = PC.lock().as_ref().and_then(|m| m.get(&p.device).cloned());
            let tx = mem.or_else(|| db::setting_get(&c, &format!("syncTx:{}", p.device)).ok().flatten().and_then(|v| serde_json::from_value(v).ok()));
            // was aus Regeln („laufend sichern“) und Übertragungen („einmal“) noch offen ist – gehört zum ehrlichen
            // „Fertig“ dazu
            let prog = uf_core::syncrules::all_progress(&c, &p.device).unwrap_or_default();
            let rules_open: i64 = uf_core::syncrules::list(&c, Some(&p.device)).unwrap_or_default().iter().filter(|r| r.on).filter_map(|r| prog.get(&format!("rule:{}", r.uid)).and_then(|x| x.pending)).sum();
            let open_jobs: Vec<_> = uf_core::syncrules::jobs(&c, Some(&p.device)).unwrap_or_default().into_iter().filter(|j| !j.cancelled && !prog.get(&format!("job:{}", j.uid)).map(|x| matches!(x.state.as_str(), "done" | "cancelled" | "error" | "nospace")).unwrap_or(false)).collect();
            let jobs_open = open_jobs.len();
            // PC -> Handy zählt das Handy nicht mit (es empfängt sie)
            let down_open = open_jobs.iter().filter(|j| j.dir == "down").count();
            if tx.is_some() || rules_open > 0 || jobs_open > 0 {
                devs.insert(p.device.clone(), serde_json::json!({ "name": p.name, "tx": tx, "rulesOpen": rules_open, "jobsOpen": jobs_open, "downOpen": down_open, "live": crate::live::online(&p.device) }));
            }
        }
    }
    let p = state.progress.lock().clone();
    let busy = p.running || state.indexer.lock().is_some();
    Ok(serde_json::json!({ "devices": devs, "me": last(), "pc": pc_index_seen(), "index": { "running": busy, "phase": p.phase, "done": p.done, "total": p.total }, "now": db::now_ms() }))
}

/// Handy: Unforget vorne/hinten (aus der Oberfläche); zurück vorne -> Abgleich gleich weiter
#[uf_cmd::command]
pub async fn sync_visible(app: AppHandle, on: bool) -> R<()> {
    FOREGROUND.store(on, Ordering::Relaxed);
    if on {
        // App wieder vorne: was sich am PC geändert hat, gleich holen – auch wenn ein Abgleich gerade Dateien überträgt
        crate::syncnet::exchange_soon(&app);
        crate::syncnet::wake(&app);
    }
    Ok(())
}
