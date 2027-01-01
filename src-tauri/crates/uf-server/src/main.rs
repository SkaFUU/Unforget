// unforget-server (0.3.0, Server-Edition): Unforget ohne Bildschirm (Linux, Proxmox-LXC oder Docker).
// Dieselbe App wie am PC (crates/uf-app), die Oberflaeche aus ui/ im Browser – mit Anmeldung, nur aus LAN/VPN.
//   POST /api/<befehl>   Befehle wie in der App (JSON, Argumente camelCase)
//   GET  /api/events     Ereignisse (Server-Sent Events)
//   GET  /uf/…           Bilder, Videos, Seiten (wie uf.localhost in der App)
//   GET  /login, /logout Anmeldung (Konten; das erste mit Einrichtungs-Code)
//   POST /api/account    eigenes Konto; Verwalter: Konten verwalten
//   POST /api/nas        Freigaben und Rechte (0.4)
//   sonst                Dateien aus ui/
// Handys verbinden sich wie mit dem PC (Abgleich auf Port 47833).
// 0.4: Jede Anfrage laeuft mit dem Sichtbereich ihres Kontos (uf_core::nas::Scope, guard.rs).
mod auth;
mod copyticket;
mod drives;
mod emptydir;
mod guard;
mod https;
#[cfg(test)]
mod leaktest;
mod net;
mod protokoll;
mod samba;
#[allow(dead_code)]
mod samba_conf;
mod tv;
mod update;

use parking_lot::Mutex;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;
use tiny_http::{Header, Method, Request, Response};
use uf_app::{AppHandle, AppState, Host};

const USAGE: &str = "unforget-server [--data <ordner>] [--listen <adresse:port>] [--ui <ordner>] [--allow <netz,…>] [--pair] [--no-samba]
  --data    Datenordner (Datenbank, Vorschaubilder, Konto); Standard $UNFORGET_DATA oder /var/lib/unforget
  --listen  Adresse der Browser-Oberflaeche; Standard 0.0.0.0:8080 (geantwortet wird nur privaten Netzen)
  --ui      Ordner der Oberflaeche (index.html); Standard <Programmordner>/ui
  --allow   weitere Netze zulassen, z. B. 10.8.0.0/24 (VPN mit oeffentlichen Adressen)
  --pair    Einladung zum Koppeln eines Handys ausgeben (Code fuer „Mit PC verbinden“)
  --no-samba  Samba nicht anfassen (Pruef- und Zweitinstanzen): Freigaben gibt es nur in Unforget, nicht im
            Windows-Netz. Ohne diese Option verwaltet nur die erste Instanz Samba, jede weitere wird abgewiesen.
  HTTPS (1.3): in der Oberflaeche einschalten (Einstellungen → Sichere Verbindung); Port 8443, anderer mit
            UNFORGET_HTTPS_PORT. Zertifikate liegen im Datenordner unter https/.";

struct ServerHost {
    data: PathBuf,
    res: PathBuf,
    /// je Ereignis-Verbindung der Sichtbereich des Kontos (None = Verwalter ohne Freigaben, sieht alles)
    subs: Mutex<Vec<(mpsc::SyncSender<String>, Option<Arc<uf_core::nas::Scope>>)>>,
}

impl Host for ServerHost {
    fn emit(&self, event: &str, payload: Value) {
        let all = json!({ "event": event, "payload": payload }).to_string();
        // M10: je Konto gefiltert (guard::event_for); volle oder geschlossene Verbindungen fallen weg (der Browser verbindet sich neu)
        self.subs.lock().retain(|(s, scope)| {
            let msg = match scope {
                Some(sc) => json!({ "event": event, "payload": guard::event_for(sc, event, &payload) }).to_string(),
                None => all.clone(),
            };
            // 1.2.6 A2: auch bei voller Warteschlange weg – sonst gingen Ereignisse still verloren; so endet der Strom,
            // der Browser verbindet neu und gleicht ab
            s.try_send(msg).is_ok()
        });
    }
    fn app_data_dir(&self) -> std::io::Result<PathBuf> {
        Ok(self.data.clone())
    }
    fn app_local_data_dir(&self) -> std::io::Result<PathBuf> {
        Ok(self.data.clone())
    }
    fn app_cache_dir(&self) -> std::io::Result<PathBuf> {
        Ok(self.data.join("cache"))
    }
    fn resource_dir(&self) -> std::io::Result<PathBuf> {
        Ok(self.res.clone())
    }
    fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").into()
    }
    /// systemd bzw. Docker starten neu
    fn restart(&self) -> ! {
        std::process::exit(0)
    }
    fn headless(&self) -> bool {
        true
    }
}

struct Srv {
    app: AppHandle,
    host: Arc<ServerHost>,
    auth: auth::Auth,
    ui: PathBuf,
    allow: Vec<String>,
    /// 0.4.3 Update über die Oberfläche (update.rs)
    upd: Arc<update::Updater>,
    /// 1.3 HTTPS mit eigener CA (https.rs)
    https: Arc<https::Https>,
    /// 1.4 Fernseher koppeln (tv.rs)
    tv: tv::Tv,
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

/// M14: Datenordner nur für den Dienst (0700), Dateien darin 0600 (Konto-Hashes, Sitzungen, Datenbank). Bei jedem Start
/// nachgezogen – auch für ältere Installationen und Docker. Unterordner werden nicht einzeln angefasst: der Ordner selbst
/// sperrt schon alles darunter. Fehler (fremder Besitzer o. Ä.) nur ins Protokoll.
#[cfg(unix)]
fn private_data(data: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let set = |p: &Path, mode: u32| {
        if let Err(e) = std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)) {
            eprintln!("Rechte {mode:o} für {} nicht gesetzt: {e}", p.display());
        }
    };
    set(data, 0o700);
    for e in std::fs::read_dir(data).into_iter().flatten().flatten() {
        if e.file_type().map(|t| t.is_file()).unwrap_or(false) {
            set(&e.path(), 0o600);
        }
    }
}
#[cfg(not(unix))]
fn private_data(_: &Path) {}

#[cfg(all(test, unix))]
mod private_data_test {
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn data_dir_0700_files_0600() {
        let d = std::env::temp_dir().join(format!("uf-m14-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("thumbs")).unwrap();
        for f in ["server-auth.json", "unforget.db", "server-sessions.json"] {
            std::fs::write(d.join(f), "x").unwrap();
            std::fs::set_permissions(d.join(f), std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        super::private_data(&d);
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&d), 0o700);
        for f in ["server-auth.json", "unforget.db", "server-sessions.json"] {
            assert_eq!(mode(&d.join(f)), 0o600, "{f}");
        }
        assert!(d.join("thumbs").is_dir());
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// 1.1.0 (A9 M2): SIGTERM/SIGINT vor allen anderen Threads sperren (die Sperre erben alle Threads) und in einem eigenen
/// Thread mit sigwait abholen – so kommt das Signal sicher dort an und nicht mitten in einem Arbeits-Thread.
/// Kindprozesse (ffmpeg usw.) starten mit leerer Sperre (setzt std::process::Command im Kind zurück).
#[cfg(unix)]
fn block_stop_signals() -> libc::sigset_t {
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        set
    }
}

/// wartet auf SIGTERM/SIGINT, schreibt das WAL der Datenbank zurück und beendet das Programm (Exit-Code 0)
#[cfg(unix)]
fn stop_on_signal(set: libc::sigset_t, app: AppHandle) {
    std::thread::spawn(move || {
        let mut sig: libc::c_int = 0;
        if unsafe { libc::sigwait(&set, &mut sig) } != 0 {
            return;
        }
        let name = if sig == libc::SIGINT { "SIGINT" } else { "SIGTERM" };
        println!("Unforget-Server: {name} – wird beendet");
        if let Ok(c) = app.state::<AppState>().db.conn() {
            if let Err(e) = c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);") {
                uf_core::uflog!("server", "Datenbank beim Beenden: {e}");
            }
        }
        uf_core::uflog!("server", "beendet ({name})");
        std::process::exit(0);
    });
}

/// 1.2.11: Grenze für offene Dateien (weich) auf die harte heben, höchstens 65536. Am Server war sie 1024: schnelles
/// Scrollen durch die Fotos brachte Hunderte Kachel-Anfragen zugleich (je Socket + Datenbank + Bild), bei 1024 kam
/// EMFILE und die Oberfläche war tot. Gibt die weiche Grenze danach zurück.
#[cfg(unix)]
fn raise_nofile() -> u64 {
    unsafe {
        let mut l: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut l) != 0 {
            return 1024;
        }
        let want = l.rlim_max.min(65536);
        if l.rlim_cur < want {
            let old = l.rlim_cur;
            l.rlim_cur = want;
            if libc::setrlimit(libc::RLIMIT_NOFILE, &l) != 0 {
                return old as u64;
            }
        }
        l.rlim_cur as u64
    }
}

/// offene Dateien dieses Prozesses (nur Linux; sonst None) – für die Meldung bei Annahme-Fehlern
fn open_fds() -> Option<usize> {
    std::fs::read_dir("/proc/self/fd").ok().map(|d| d.count())
}

/// 1.2.11: so viele Anfragen höchstens zugleich in Arbeit; darüber gleich 503 (kostet keinen Faden und keine
/// Datenbank). Aus der fd-Grenze: je Anfrage rechnen wir großzügig 8 fds.
fn max_inflight(nofile: u64) -> usize {
    ((nofile / 8) as usize).clamp(64, 1024)
}

/// zählt die Anfragen in Arbeit (Guard: beim Ende wieder weniger)
struct Inflight(&'static AtomicUsize);
impl Drop for Inflight {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
static INFLIGHT: AtomicUsize = AtomicUsize::new(0);

/// gedrosselt protokollieren (höchstens einmal je Minute je Anlass), mit Zähler der unterdrückten
fn log_throttled(slot: &'static Mutex<(Option<std::time::Instant>, u64)>, msg: impl FnOnce(u64) -> String) {
    let mut s = slot.lock();
    let now = std::time::Instant::now();
    if s.0.is_some_and(|t| now.duration_since(t) < Duration::from_secs(60)) {
        s.1 += 1;
        return;
    }
    let skipped = std::mem::take(&mut s.1);
    s.0 = Some(now);
    drop(s);
    uf_core::uflog!("server", "{}", msg(skipped));
}

fn main() -> anyhow::Result<()> {
    #[cfg(unix)]
    let stop_set = block_stop_signals();
    #[cfg(unix)]
    let nofile = raise_nofile();
    #[cfg(not(unix))]
    let nofile: u64 = 8192;
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let data = arg(&args, "--data").or_else(|| std::env::var("UNFORGET_DATA").ok()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/var/lib/unforget"));
    std::fs::create_dir_all(&data)?;
    private_data(&data);
    samba::init(&data, args.iter().any(|a| a == "--no-samba"));
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    let ui = arg(&args, "--ui").map(PathBuf::from).unwrap_or_else(|| {
        let p = exe_dir.join("ui");
        if p.join("index.html").is_file() { p } else { Path::new(uf_app::SRC_TAURI).join("../ui") }
    });
    let listen = arg(&args, "--listen").unwrap_or_else(|| "0.0.0.0:8080".into());
    // 1.1.0 (A9 M1): Port zuerst belegen – läuft schon ein Server (z. B. der alte Docker-Container mit demselben
    // Datenordner), hier mit klarer Meldung aufhören, bevor Datenbank und Hintergrundarbeit starten
    let http = tiny_http::Server::http(&listen).map_err(|e| {
        let busy = e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::AddrInUse);
        if busy {
            anyhow::anyhow!(
                "{listen}: Port schon belegt. Laeuft noch ein anderer Unforget-Server (oder ein anderes Programm) auf diesem Rechner? {}",
                if update::mode() == "docker" { "Alten Container zuerst beenden: im alten Ordner „docker compose down“." } else { "Den anderen Dienst beenden oder --listen mit anderem Port." }
            )
        } else {
            anyhow::anyhow!("{listen}: {e}")
        }
    })?;
    let allow: Vec<String> = arg(&args, "--allow").or_else(|| std::env::var("UNFORGET_ALLOW").ok()).map(|s| s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
    // uf-app liest den Datenordner aus UNFORGET_DATA (wie die Testinstanzen am PC)
    std::env::set_var("UNFORGET_DATA", &data);
    // Linux: ONNX Runtime (Gesichter, Texterkennung) wird zur Laufzeit geladen – liegt sie neben dem Programm, die nehmen
    if std::env::var_os("ORT_DYLIB_PATH").is_none() {
        if let Some(p) = [exe_dir.join("onnxruntime/libonnxruntime.so"), exe_dir.join("libonnxruntime.so")].into_iter().find(|p| p.is_file()) {
            std::env::set_var("ORT_DYLIB_PATH", p);
        }
    }
    let host = Arc::new(ServerHost { data: data.clone(), res: exe_dir.clone(), subs: Mutex::new(vec![]) });
    let app = AppHandle::new(host.clone());
    uf_app::init(&app)?;
    #[cfg(unix)]
    stop_on_signal(stop_set, app.clone());
    let upd = Arc::new(update::Updater::load(&data));
    upd.start(app.clone());
    let https = https::Https::load(&data, &listen, &allow);
    let srv = Arc::new(Srv { app, host, auth: auth::Auth::load(&data), ui, allow, upd, https, tv: tv::Tv::load(&data) });
    // Handys eines Kontos (0.4): der Kern fragt hier nach der Rolle (gesperrt/geloescht = None)
    {
        let s = Arc::downgrade(&srv);
        uf_core::nas::set_accounts(Box::new(move |id| {
            let srv = s.upgrade()?;
            srv.auth.get(id).filter(|a| !a.disabled).map(|a| a.role == auth::Role::Admin)
        }));
        let s = Arc::downgrade(&srv);
        uf_core::nas::set_account_names(Box::new(move |id| {
            let Some(srv) = s.upgrade() else { return vec![] };
            srv.auth.get(id).map(|a| vec![a.user, a.smb]).unwrap_or_default()
        }));
    }
    // 1.2: halbe Konten aus 1.1 (Systemname wie „backup“) bekommen einen freien Explorer-Namen; nichts wird gelöscht
    for (old, new) in srv.auth.repair_smb(|s| samba::name_taken(s).unwrap_or(false)) {
        uf_core::uflog!("samba", "Konto ohne Samba-Benutzer: Explorer-Name {old} ist ein Systemname, jetzt {new} (Passwort bei der nächsten Anmeldung)");
    }
    if let Some(code) = srv.auth.setup_code.lock().clone() {
        println!("Unforget-Server: noch kein Konto. Im Browser http://<diese Adresse>:{} oeffnen, Einrichtungs-Code: {code}", listen.rsplit(':').next().unwrap_or("8080"));
        uf_core::uflog!("server", "Einrichtung offen (Code steht {})", if update::mode() == "docker" { "im Container-Protokoll: docker compose logs" } else { "im Terminal bzw. Journal" });
    }
    if args.iter().any(|a| a == "--pair") {
        pair(&srv.app);
    }
    // Papierkoerbe der Freigaben: nach 30 Tagen leeren (E4) – kurz nach dem Start, dann alle 6 Stunden
    {
        let app = srv.app.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(120));
            if let Ok(c) = app.state::<AppState>().db.conn() {
                match uf_core::fileman::purge_old(&c, std::time::SystemTime::now()) {
                    Ok(n) if n > 0 => uf_core::uflog!("dateien", "Papierkorb: {n} Einträge nach 30 Tagen entfernt"),
                    Err(e) => uf_core::uflog!("dateien", "Papierkorb leeren: {e}"),
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_secs(6 * 3600));
        });
    }
    // 1.2.7 Protokoll: Samba-Zeilen holen, alte Einträge entfernen
    protokoll::start(&srv);
    println!("Unforget-Server {} laeuft: http://{listen} (Daten {})", env!("CARGO_PKG_VERSION"), data.display());
    uf_core::uflog!("server", "gestartet, Oberflaeche auf Port {} (offene Dateien bis {nofile}, Anfragen zugleich bis {})", listen.rsplit(':').next().unwrap_or("?"), max_inflight(nofile));
    serve(&http, max_inflight(nofile), move |req| handle(&srv, req));
    Ok(())
}

/// 1.2.11: Anfragen annehmen, je eine in eigenem Faden – aber höchstens `max` zugleich. Darüber gleich 503 mit
/// Retry-After (die Kachel lädt der Browser beim nächsten Anlauf). Annahme-Fehler (EMFILE) protokolliert, der Server
/// läuft weiter (vendor/tiny_http nimmt danach weiter an).
fn serve(http: &tiny_http::Server, max: usize, handle: impl Fn(Request) + Send + Sync + Clone + 'static) {
    static ACCEPT: Mutex<(Option<std::time::Instant>, u64)> = Mutex::new((None, 0));
    static FULL: Mutex<(Option<std::time::Instant>, u64)> = Mutex::new((None, 0));
    tiny_http::on_accept_error(|e| {
        log_throttled(&ACCEPT, |n| {
            let fds = open_fds().map(|n| n.to_string()).unwrap_or_else(|| "?".into());
            format!("Verbindung nicht angenommen: {e} (offene Dateien {fds}, Anfragen in Arbeit {}, {n} weitere seit der letzten Meldung)", INFLIGHT.load(Ordering::Acquire))
        })
    });
    for req in http.incoming_requests() {
        if INFLIGHT.fetch_add(1, Ordering::AcqRel) >= max {
            INFLIGHT.fetch_sub(1, Ordering::AcqRel);
            log_throttled(&FULL, |n| format!("zu viele Anfragen zugleich (über {max}): 503 ({n} weitere seit der letzten Meldung)"));
            let _ = req.respond(text(503, "Server ausgelastet, bitte gleich nochmal.").with_header(header("Retry-After", "1")));
            continue;
        }
        let guard = Inflight(&INFLIGHT);
        let handle = handle.clone();
        let spawned = std::thread::Builder::new().spawn(move || {
            let _guard = guard;
            handle(req)
        });
        if let Err(e) = spawned {
            // kein Faden mehr (Speicher/Grenze): die Anfrage samt Guard ist mit dem Fehler schon weg (Verbindung zu)
            log_throttled(&FULL, |_| format!("Faden für Anfrage nicht gestartet: {e}"));
        }
    }
}

/// 1.2.11: Plätze für Kachel-/Bild-Arbeit (/uf/…). Beim schnellen Scrollen bricht die Oberfläche weggescrollte
/// Kacheln ab (thumbs.js: src weg) – der Browser schließt dafür die Verbindung und öffnet für die nächste eine neue.
/// Früher rechnete der Server jede abgebrochene Anfrage trotzdem zu Ende, je mit Socket, Datenbank und Bild offen:
/// Hunderte zugleich, bis EMFILE. Jetzt höchstens HEAVY zugleich; wer wartet, sieht alle 50 ms nach, ob der Client noch
/// da ist, und geht sonst ohne Arbeit.
static HEAVY: (Mutex<usize>, parking_lot::Condvar) = (Mutex::new(0), parking_lot::Condvar::new());

fn heavy_max() -> usize {
    (std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) * 2).clamp(4, 32)
}

struct HeavySlot;
impl Drop for HeavySlot {
    fn drop(&mut self) {
        *HEAVY.0.lock() -= 1;
        HEAVY.1.notify_one();
    }
}

fn heavy_slot(req: &Request) -> Option<HeavySlot> {
    let max = heavy_max();
    let mut n = HEAVY.0.lock();
    // freier Platz → sofort arbeiten; nur wer warten muss, wird auf „Client weg“ geprüft
    // (ein Client, der nach dem Senden nur seine Schreibseite schließt, wartet sonst vergeblich)
    loop {
        if *n < max {
            *n += 1;
            return Some(HeavySlot);
        }
        if req.client_gone() {
            return None;
        }
        HEAVY.1.wait_for(&mut n, Duration::from_millis(50));
    }
}

/// Einladung zum Koppeln: Code und Adressen ins Terminal
fn pair(app: &AppHandle) {
    let r = uf_app::async_runtime::block_on(async {
        uf_app::dispatch(app.clone(), "sync_invite", json!({}))?.await.ok()?;
        uf_app::dispatch(app.clone(), "sync_state", json!({}))?.await.ok()
    });
    match r.and_then(|s| s.get("invite").cloned()).filter(|v| !v.is_null()) {
        Some(inv) => println!(
            "Handy koppeln: in Unforget am Handy „Mit PC verbinden“ → Code eingeben ({} min gueltig):\n{}",
            inv.get("minutes").and_then(Value::as_u64).unwrap_or(0),
            inv.get("text").and_then(Value::as_str).unwrap_or("")
        ),
        None => println!("Einladung nicht moeglich (kein Netzwerk?)"),
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).unwrap()
}

/// gemeinsame Kopfzeilen (kein Einbetten in fremde Seiten, keine Typ-Raterei). Nach aussen geht als Referer nur die
/// Herkunft (http://adresse:port), kein Pfad – OpenStreetMap verlangt einen Referer und liefert sonst ein Sperrbild.
fn secure<R: Read>(r: Response<R>) -> Response<R> {
    r.with_header(header("X-Content-Type-Options", "nosniff")).with_header(header("X-Frame-Options", "DENY")).with_header(header("Referrer-Policy", "strict-origin-when-cross-origin"))
}

fn text(code: u16, msg: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    secure(Response::from_string(msg).with_status_code(code).with_header(header("Content-Type", "text/plain; charset=utf-8")))
}

fn redirect(to: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    secure(Response::from_string("").with_status_code(303).with_header(header("Location", to)))
}

fn cookie(req: &Request, name: &str) -> Option<String> {
    req.headers().iter().filter(|h| h.field.equiv("Cookie")).flat_map(|h| h.value.as_str().split(';')).find_map(|kv| {
        let (k, v) = kv.trim().split_once('=')?;
        (k == name).then(|| v.to_string())
    })
}

fn form(body: &str) -> std::collections::HashMap<String, String> {
    body.split('&')
        .filter_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            let dec = |s: &str| percent_decode(&s.replace('+', " "));
            Some((dec(k), dec(v)))
        })
        .collect()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Meldungen der Anmeldung auf Englisch (die Seite schaltet selbst um)
fn err_en(e: &str) -> &'static str {
    match e {
        "Zu viele Versuche – bitte eine Minute warten." => "Too many attempts – please wait a minute.",
        "Es gibt schon ein Konto." => "There is already an account.",
        "Einrichtungs-Code falsch." => "Wrong setup code.",
        "Name angeben und ein Passwort mit mindestens 6 Zeichen wählen." => "Enter a name and choose a password with at least 6 characters.",
        "Noch kein Konto – zuerst einrichten." => "No account yet – set one up first.",
        "Name oder Passwort falsch." => "Wrong name or password.",
        _ => "",
    }
}

/// 1.3: HTTPS-Adresse zur selben Seite (Host ohne Port + HTTPS-Port), wenn HTTPS läuft und die Anfrage ohne kam
fn https_url(srv: &Srv, req: &Request, tls: bool) -> Option<String> {
    let port = srv.https.running_port()?;
    if tls {
        return None;
    }
    let host = req.headers().iter().find(|h| h.field.equiv("Host"))?.value.as_str().trim().to_string();
    let name = if host.starts_with('[') { host.split_once(']').map(|(a, _)| format!("{a}]"))? } else { host.split(':').next()?.to_string() };
    let ok = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c));
    ok.then(|| format!("https://{name}:{port}/"))
}

fn login_page(srv: &Srv, err: &str, secure_conn: bool, alt: Option<&str>) -> Response<std::io::Cursor<Vec<u8>>> {
    // 1.3: läuft HTTPS, unter dem Hinweis die sichere Adresse und das Zertifikat zum Installieren
    let https_hint = match alt {
        Some(u) => format!(
            r#"<p class="hint"><span data-en="Connection without HTTPS.">Verbindung ohne HTTPS.</span> <a href="{u}" data-en="Switch to secure connection">Zur sicheren Verbindung</a> · <a href="unforget-ca.crt" data-en="Certificate">Zertifikat</a></p>"#
        ),
        None if secure_conn => String::new(),
        None => r#"<p class="hint" data-en="Connection without HTTPS – use only on your own network or via VPN.">Verbindung ohne HTTPS – nur im eigenen Netz bzw. über VPN verwenden.</p>"#.into(),
    };
    let setup = !srv.auth.has_account();
    // 1.1.0: im Docker-Container steht der Code im Container-Protokoll, nicht im Journal
    let docker = update::mode() == "docker";
    let page = include_str!("login.html")
        .replace(
            "{{HINT}}",
            match (setup, docker) {
                (true, true) => "Erste Einrichtung: Den Einrichtungs-Code zeigt der Server beim Start im Container-Protokoll (docker compose logs).",
                (true, false) => "Erste Einrichtung: Den Einrichtungs-Code zeigt der Server beim Start im Terminal bzw. im Journal (journalctl -u unforget).",
                _ => "Bitte anmelden.",
            },
        )
        .replace(
            "{{HINT_EN}}",
            match (setup, docker) {
                (true, true) => "First setup: the server shows the setup code in the container log when it starts (docker compose logs).",
                (true, false) => "First setup: the server shows the setup code in the terminal or journal when it starts (journalctl -u unforget).",
                _ => "Please sign in.",
            },
        )
        .replace("{{SETUP}}", if setup { r#"<label><span data-en="Setup code">Einrichtungs-Code</span><input name="code" autocomplete="off" required></label>"# } else { "" })
        .replace("{{AUTO}}", if setup { "new-password" } else { "current-password" })
        .replace("{{MIN}}", &if setup { auth::MIN_PASS.to_string() } else { "1".into() })
        .replace("{{METER}}", if setup { include_str!("strength.html") } else { "" })
        .replace("{{BUTTON}}", if setup { "Konto anlegen" } else { "Anmelden" })
        .replace("{{BUTTON_EN}}", if setup { "Create account" } else { "Sign in" })
        .replace("{{HTTPS}}", &https_hint)
        .replace("{{ERR_EN}}", err_en(err))
        .replace("{{ERR}}", &err.replace('<', "&lt;"));
    secure(Response::from_string(page).with_header(header("Content-Type", "text/html; charset=utf-8")).with_header(header("Cache-Control", "no-store")))
}

fn handle(srv: &Srv, mut req: Request) {
    // 1.3: über HTTPS (https.rs) kommt die Anfrage von 127.0.0.1 – die echte Adresse kennt der Terminator
    let (ip, tls) = srv.https.peer(req.remote_addr().copied());
    if !ip.map(|ip| net::allowed(ip, &srv.allow)).unwrap_or(false) {
        let _ = req.respond(text(403, "Nur aus dem eigenen Netz bzw. über VPN erreichbar."));
        return;
    }
    let ipk = ip.map(|i| i.to_string()).unwrap_or_default();
    // 1.2.7 Protokoll: Adresse des Rechners (hinter einem Proxy auf diesem Rechner aus X-Forwarded-For)
    let client = protokoll::client_ip(ip, req.headers().iter().find(|h| h.field.equiv("X-Forwarded-For")).map(|h| h.value.as_str()));
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').map(|(p, q)| (p.to_string(), Some(q.to_string()))).unwrap_or((url.clone(), None));
    // 0.4.3: unforget-update prüft nach dem Austausch, ob der Dienst antwortet – nur von diesem Rechner selbst
    if path == "/healthz" {
        let local = ip.is_some_and(|i| i.is_loopback());
        // 1.1.0 (A9 K6): Instanz-Kennung aus dem Container-Start mitsenden – der Healthcheck prüft damit, dass die
        // Antwort von diesem Container kommt und nicht von einem anderen Server auf demselben Port (host-Netz)
        let r = text(200, env!("CARGO_PKG_VERSION"));
        let r = match std::env::var("UNFORGET_INSTANZ") {
            Ok(id) if !id.is_empty() => r.with_header(header("X-Unforget-Instanz", &id)),
            _ => r,
        };
        let _ = req.respond(if local { r } else { text(404, "nicht gefunden") });
        return;
    }
    let https = tls || req.headers().iter().any(|h| h.field.equiv("X-Forwarded-Proto") && h.value.as_str() == "https");
    let alt = https_url(srv, &req, https);
    // 1.3: CA zum Installieren – ohne Anmeldung (Handy lädt sie vor dem ersten Anmelden); enthält nichts Geheimes
    if path == "/unforget-ca.crt" {
        let r = match srv.https.running_port().and_then(|_| srv.https.ca_der()) {
            Some(d) => secure(Response::from_data(d))
                .with_header(header("Content-Type", "application/x-x509-ca-cert"))
                .with_header(header("Content-Disposition", "attachment; filename=\"unforget-ca.crt\""))
                .with_header(header("Cache-Control", "no-store")),
            None => text(404, "HTTPS ist nicht eingeschaltet"),
        };
        let _ = req.respond(r);
        return;
    }
    let ck = |sid: &str| format!("uf_session={sid}; HttpOnly; SameSite=Strict; Path=/; Max-Age=2592000{}", if https { "; Secure" } else { "" });

    // Anmeldung
    if path == "/login" {
        if *req.method() == Method::Post {
            let mut body = String::new();
            let _ = req.as_reader().take(16 * 1024).read_to_string(&mut body);
            let f = form(&body);
            let g = |k: &str| f.get(k).cloned().unwrap_or_default();
            let r = if srv.auth.has_account() { srv.auth.login(&ipk, &g("user"), &g("pass")) } else { srv.auth.setup(&ipk, &g("code"), &g("user"), &g("pass")) };
            let resp = match r {
                Ok(sid) => {
                    uf_core::uflog!("server", "angemeldet");
                    // Samba-Passwort (E2): bei Konten aus 0.3 bzw. nach einem Fehler beim Setzen jetzt nachziehen
                    if let Some(me) = srv.auth.session(Some(&sid)) {
                        samba::after_login(&srv.auth, me.id, &g("pass"));
                    }
                    redirect("./").with_header(header("Set-Cookie", &ck(&sid)))
                }
                Err(e) => {
                    uf_core::uflog!("server", "Anmeldung abgelehnt");
                    login_page(srv, &e, https, alt.as_deref()).with_status_code(401)
                }
            };
            let _ = req.respond(resp);
        } else {
            let _ = req.respond(login_page(srv, "", https, alt.as_deref()));
        }
        return;
    }
    // 1.2: Symbole und Manifest auch ohne Anmeldung (Browser holt sie schon für die Anmeldeseite)
    if public_icon(&path) {
        let _ = req.respond(static_file(srv, &path));
        return;
    }
    // 1.4: leerer Rahmen für Dokumente (docview.js) – nichts Geheimes darin; einbetten nur in eigene Seiten
    if path == "/uf/docframe" || path == "/uf/editframe" {
        let (html, csp) = if path == "/uf/docframe" {
            (uf_app::protocol::DOCFRAME_HTML, uf_app::protocol::DOCFRAME_CSP.to_string())
        } else {
            (uf_app::editframe::EDITFRAME_HTML, uf_app::editframe::csp())
        };
        let csp = format!("{csp}; frame-ancestors 'self'");
        let r = Response::from_string(html)
            .with_header(header("Content-Type", "text/html; charset=utf-8"))
            .with_header(header("Content-Security-Policy", &csp))
            .with_header(header("Cache-Control", "no-cache"))
            .with_header(header("X-Content-Type-Options", "nosniff"))
            .with_header(header("X-Frame-Options", "SAMEORIGIN"))
            .with_header(header("Referrer-Policy", "no-referrer"));
        let _ = req.respond(r);
        return;
    }
    // 1.2.12 Kopieren aus der Server-Ansicht der PC-App: nur mit Einmal-Schlüssel (copyticket), ohne Anmeldung.
    // Ohne i: Namen und Größen; mit i: das Original Nummer i (Rechte wurden beim Ausstellen geprüft)
    if path == "/uf/ticket" {
        let q = form(query.as_deref().unwrap_or(""));
        let resp = match q.get("t").and_then(|t| copyticket::ids(t)) {
            None => text(404, "Schlüssel unbekannt oder abgelaufen"),
            Some(ids) => {
                let state = srv.app.state::<AppState>();
                match q.get("i").map(|x| x.parse::<usize>().ok().and_then(|i| ids.get(i).copied())) {
                    None => match state.db.conn() {
                        Ok(c) => json_resp(&copyticket::list(&c, &ids)),
                        Err(e) => text(500, &e.to_string()),
                    },
                    Some(None) => text(404, "nicht gefunden"),
                    Some(Some(id)) => {
                        let p = state.db.conn().ok().and_then(|c| uf_core::library::asset_path(&c, id).ok());
                        let p = match p {
                            Some(p) => Some(p),
                            None => uf_app::space::fetch(&state.db, &state.data.join("cache"), id).ok().flatten(),
                        };
                        match p.map(std::fs::File::open) {
                            Some(Ok(f)) => {
                                let _ = req.respond(secure(Response::from_file(f).with_header(header("Content-Type", "application/octet-stream")).with_header(header("Cache-Control", "no-store"))));
                                return;
                            }
                            _ => text(404, "Datei nicht gefunden"),
                        }
                    }
                }
            }
        };
        let _ = req.respond(resp);
        return;
    }
    let sid = cookie(&req, "uf_session");
    // 1.4 Fernseher: Oberfläche und Kopplung ohne Anmeldung (die Seite enthält nichts Geheimes; Inhalte erst mit Sitzung)
    if path == "/tv" {
        // die Seite lädt relativ (info, pair, ../api) – deshalb immer mit Schrägstrich
        let _ = req.respond(redirect("tv/"));
        return;
    }
    if public_tv(&path) {
        let _ = req.respond(static_file(srv, if path == "/tv/" { "/tv/index.html" } else { &path }));
        return;
    }
    if path == "/tv/info" {
        // Suche im Netz (TV-App) und Startseite: ist das Unforget, angemeldet, sichere Verbindung?
        let paired = srv.auth.session(sid.as_deref()).is_some();
        let _ = req.respond(json_resp(&json!({ "app": "unforget", "version": env!("CARGO_PKG_VERSION"), "paired": paired, "https": srv.https.running_port(), "secure": https })));
        return;
    }
    if path == "/tv/pair" {
        let a = (req.method() == &Method::Post).then(|| json_body(&mut req, 4 * 1024)).flatten().unwrap_or_default();
        let resp = match arg_str(&a, "op").as_str() {
            "start" => match srv.tv.start(&ipk, &arg_str(&a, "name")) {
                Ok((code, secret)) => {
                    uf_core::uflog!("server", "Fernseher: Code angefragt");
                    json_resp(&json!({ "code": code, "secret": secret, "qr": tv::qr(&arg_str(&a, "base"), &code), "minutes": 10 }))
                }
                Err(e) => text(429, &e),
            },
            "poll" => match srv.tv.poll(&srv.auth, &arg_str(&a, "secret")) {
                tv::Poll::Wait => json_resp(&json!({ "state": "wait" })),
                tv::Poll::Gone => json_resp(&json!({ "state": "gone" })),
                tv::Poll::Done(sid) => {
                    uf_core::uflog!("server", "Fernseher angemeldet");
                    // Fernseher bleiben angemeldet, solange sie benutzt werden (Sitzung verlängert sich serverseitig)
                    let c = format!("uf_session={sid}; HttpOnly; SameSite=Strict; Path=/; Max-Age=315360000{}", if https { "; Secure" } else { "" });
                    json_resp(&json!({ "state": "ok" })).with_header(header("Set-Cookie", &c))
                }
            },
            _ => text(400, "op: start | poll"),
        };
        let _ = req.respond(resp);
        return;
    }
    if path == "/logout" {
        if let Some(s) = &sid {
            srv.auth.logout(s);
        }
        let _ = req.respond(redirect("login").with_header(header("Set-Cookie", "uf_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0")));
        return;
    }
    let Some(me) = srv.auth.session(sid.as_deref()) else {
        let _ = req.respond(if path.starts_with("/api/") || path.starts_with("/uf/") { text(401, "Bitte anmelden") } else { redirect("login") });
        return;
    };
    // 1.4: ein Fernseher bleibt angemeldet, solange er benutzt wird
    if let Some(s) = sid.as_deref().filter(|s| srv.tv.is_tv(s)) {
        srv.auth.renew(s);
    }
    // 1.4 Fernseher anmelden (Code vom Fernseher), Liste und Abmelden – je Konto
    if path == "/api/tv" {
        let r = match json_body(&mut req, 4 * 1024) {
            Some(a) => match arg_str(&a, "op").as_str() {
                "confirm" => srv.tv.confirm(&srv.auth, &ipk, me.id, &arg_str(&a, "code")).map(|name| json!({ "name": name })),
                "list" => Ok(json!(srv.tv.list(&srv.auth, me.id))),
                "remove" => srv.tv.remove(&srv.auth, me.id, &arg_str(&a, "id")).map(|_| json!(null)),
                op => Err(format!("op {op}?")),
            },
            None => Err("application/json".to_string()),
        };
        if let Err(e) = &r {
            uf_core::uflog!("server", "Fernseher: {e}");
        }
        let _ = req.respond(match r {
            Ok(v) => json_resp(&v),
            Err(e) => text(400, &e),
        });
        return;
    }
    // Sichtbereich des Kontos (None: Verwalter und noch keine Freigaben = alles wie in 0.3)
    let scope = match scope_of(srv, &me) {
        Ok(s) => s,
        Err(e) => {
            let _ = req.respond(text(500, &db_text(path.strip_prefix("/api/").unwrap_or_default(), e)));
            return;
        }
    };

    // Ereignisse
    if path == "/api/events" {
        return events(srv, req, scope);
    }
    // Konto und Freigaben – gehoeren zur Huelle, nicht zu den Befehlen
    if path == "/api/account" || path == "/api/nas" {
        let Some(a) = json_body(&mut req, 16 * 1024) else {
            let _ = req.respond(text(415, "application/json"));
            return;
        };
        let me_sid = sid.clone().unwrap_or_default();
        let op = a.get("op").and_then(Value::as_str).unwrap_or_default().to_string();
        let r = if path == "/api/account" { account_op(srv, &ipk, &me, &me_sid, &a) } else { nas_op(srv, &me, &a) };
        if op != "info" && op != "list" && op != "mine" {
            uf_core::uflog!("server", "{}: {op} {}", path.trim_start_matches("/api/"), if r.is_ok() { "ok" } else { "abgelehnt" });
        }
        let _ = req.respond(match r {
            Ok(v) => json_resp(&v),
            Err(e) => text(400, &e),
        });
        return;
    }
    // 1.2.7 Protokoll der Freigaben (Mitglieder: nur Freigaben mit Recht, ohne IP und Rechner)
    if path == "/api/audit" {
        let t0 = std::time::Instant::now();
        let r = match json_body(&mut req, 16 * 1024) {
            Some(a) => {
                let op = arg_str(&a, "op");
                let r = protokoll::op(srv, &me, scope, &a);
                // 1.2.10: auch das Protokoll ins „langsam“-Log (wartet es auf Last oder Datenbank?)
                let ms = t0.elapsed().as_millis();
                if ms >= 2000 {
                    uf_core::uflog!("server", "langsam: audit/{op} {ms} ms");
                }
                r
            }
            None => Err("application/json".to_string()),
        };
        let _ = req.respond(match r {
            Ok(v) => json_resp(&v),
            Err(e) => text(400, &e),
        });
        return;
    }
    // 1.2.12 Einmal-Schlüssel fürs Kopieren in der PC-App (Rechte wie beim Herunterladen)
    if path == "/api/copy_ticket" {
        let r = match (req.method() == &Method::Post).then(|| json_body(&mut req, 1024 * 1024)).flatten() {
            Some(a) => srv.app.state::<AppState>().db.conn().map_err(|e| e.to_string()).and_then(|c| copyticket::issue(&c, scope.as_deref(), &a)),
            None => Err("POST application/json".to_string()),
        };
        if let Ok(v) = &r {
            uf_core::uflog!("server", "Kopieren in der PC-App: {} Dateien", v["n"]);
        }
        let _ = req.respond(match r {
            Ok(v) => json_resp(&v),
            Err(e) => text(400, &e),
        });
        return;
    }
    // 1.3 Sichere Verbindung: Stand und Zertifikat für alle, Ein/Aus nur Verwalter
    if path == "/api/https" {
        let r = match json_body(&mut req, 16 * 1024) {
            Some(a) => srv.https.op(&a, me.role == auth::Role::Admin),
            None => Err("application/json".to_string()),
        };
        let _ = req.respond(match r {
            Ok(mut v) => {
                v["secure"] = https.into();
                v["url"] = json!(alt);
                json_resp(&v)
            }
            Err(e) => text(if me.role == auth::Role::Admin { 400 } else { 403 }, &e),
        });
        return;
    }
    // 0.4.3 Update: nur Verwalter (Hinweis, Einstellungen, „Jetzt aktualisieren“); andere sehen nichts
    if path == "/api/update" {
        let Some(a) = json_body(&mut req, 16 * 1024) else {
            let _ = req.respond(text(415, "application/json"));
            return;
        };
        let op = arg_str(&a, "op");
        let r = if me.role != auth::Role::Admin {
            if op == "state" { Ok(json!({})) } else { Err("Das darf nur ein Verwalter.".to_string()) }
        } else {
            srv.upd.op(&a)
        };
        if op != "state" {
            uf_core::uflog!("server", "update: {op} {}", if r.is_ok() { "ok" } else { "abgelehnt" });
        }
        let _ = req.respond(match r {
            Ok(v) => json_resp(&v),
            Err(e) => text(400, &e),
        });
        return;
    }
    // Dateien hochladen (0.4): POST /api/fs_upload?dir=…&name=… mit dem Inhalt als application/octet-stream
    if path == "/api/fs_upload" {
        let q = form(query.as_deref().unwrap_or(""));
        let ok_ct = req.headers().iter().any(|h| h.field.equiv("Content-Type") && h.value.as_str().starts_with("application/octet-stream"));
        let r = if *req.method() != Method::Post || !ok_ct {
            Err("POST application/octet-stream".to_string())
        } else {
            let g = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
            // 0.4 Umzug (E6): sub = Unterordner (wird angelegt), hash = Pruefsumme (blake3), size = Groesse
            let up = Upload { dir: g("dir"), sub: g("sub"), name: g("name"), hash: g("hash"), size: g("size").parse().ok(), len: req.body_length().map(|n| n as u64) };
            upload(srv, scope, &up, req.as_reader())
        };
        let _ = req.respond(match r {
            Ok((p, skipped)) => json_resp(&serde_json::json!({ "path": p, "skipped": skipped })),
            Err(e) => text(400, &e),
        });
        return;
    }
    // 0.4 Umzug (E6): Namen/Personen, Alben, Favoriten, Dokument-Angaben des PCs uebernehmen (zugeordnet ueber die
    // Pruefsumme der Datei; was noch nicht eingelesen ist, wird nachgeholt). Mitglieder: nur zu eigenen Fotos,
    // Favoriten in die eigenen.
    if path == "/api/migrate_changes" {
        let r = match (req.method() == &Method::Post).then(|| json_body(&mut req, 256 * 1024 * 1024)).flatten() {
            Some(a) => migrate_changes(srv, scope, &a),
            None => Err("POST application/json".to_string()),
        };
        let _ = req.respond(match r {
            Ok(v) => json_resp(&v),
            Err(e) => text(400, &e),
        });
        return;
    }
    // Befehle
    if let Some(cmd) = path.strip_prefix("/api/") {
        if *req.method() != Method::Post {
            let _ = req.respond(text(405, "POST"));
            return;
        }
        // nur JSON (ein fremdes Formular kann das nicht ohne Rueckfrage des Browsers schicken)
        let Some(args) = json_body(&mut req, 64 * 1024 * 1024) else {
            let _ = req.respond(text(415, "application/json"));
            return;
        };
        let cmd = cmd.to_string();
        let t0 = std::time::Instant::now();
        // 1.2.7 Protokoll: wer löscht/umbenennt/verschiebt (fileman zeichnet auf)
        let _act = uf_core::audit::act(Some(protokoll::actor_for(&me, &client)));
        let r = run_cmd(srv, scope, &cmd, args);
        // 1.2.5: langsame Befehle ins Protokoll (nur Name und Dauer) – zeigt, ob die Oberfläche auf die Datenbank
        // oder die Rechenlast wartet; events/Hochladen laufen oben getrennt
        let ms = t0.elapsed().as_millis();
        if ms >= 2000 {
            uf_core::uflog!("server", "langsam: {cmd} {ms} ms");
        }
        let resp = match r {
            Ok(v) => json_resp(&v),
            Err(e) => text(400, &e),
        };
        let _ = req.respond(resp);
        return;
    }
    // Datei herunterladen bzw. ansehen (0.4): /uf/fsget?p=<Pfad>[&dl=1] – Rechte wie in „Dateien“, gestreamt
    if path == "/uf/fsget" {
        let q = form(query.as_deref().unwrap_or(""));
        let _g = uf_core::nas::enter(scope);
        let file = srv.app.state::<AppState>().db.conn().map_err(|e| e.to_string()).and_then(|c| uf_core::fileman::allow(&c, q.get("p").map(String::as_str).unwrap_or(""), false).map_err(|e| e.to_string()));
        let resp = match file {
            Ok((p, _)) if p.is_file() => match std::fs::File::open(&p) {
                Ok(f) => {
                    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let enc: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
                    let disp = if q.contains_key("dl") { "attachment" } else { "inline" };
                    let ct = uf_app::protocol::mime(&p);
                    let _ = req.respond(secure(Response::from_file(f).with_header(header("Content-Type", ct)).with_header(header("Content-Disposition", &format!("{disp}; filename*=UTF-8''{enc}"))).with_header(header("Cache-Control", "no-store"))));
                    return;
                }
                Err(e) => text(404, &e.to_string()),
            },
            Ok(_) => text(400, "kein Datei"),
            Err(e) => text(403, &e),
        };
        let _ = req.respond(resp);
        return;
    }
    // Bilder, Videos, Seiten
    // Datei vom Handy (Handy als Speicherort, 0.4): über den Live-Kanal holen und herunterladen; nur eigene Handys
    if path == "/uf/pget" {
        let q = form(query.as_deref().unwrap_or(""));
        let _g = uf_core::nas::enter(scope);
        let (dev, p) = (q.get("d").cloned().unwrap_or_default(), q.get("p").cloned().unwrap_or_default());
        let state = srv.app.state::<AppState>();
        let ok = state.db.conn().ok().and_then(|c| uf_app::phonefs::owner_ok(&c, &dev).ok()).unwrap_or(false);
        let name = p.rsplit('/').next().unwrap_or("datei").to_string();
        let dst = std::env::temp_dir().join(format!("uf-pget-{}", uf_core::db::now_ms()));
        let resp = if !ok {
            text(404, "nicht gefunden")
        } else {
            match uf_app::phonefs::fetch_to(&dev, &p, &dst).and_then(|_| std::fs::read(&dst).map_err(|e| e.to_string())) {
                Ok(b) => {
                    let _ = std::fs::remove_file(&dst);
                    let enc: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
                    let disp = if q.contains_key("dl") { "attachment" } else { "inline" };
                    Response::from_data(b).with_header(header("Content-Type", uf_app::protocol::mime(Path::new(&name)))).with_header(header("Content-Disposition", &format!("{disp}; filename*=UTF-8''{enc}"))).with_header(header("Cache-Control", "no-store"))
                }
                Err(e) => text(404, &e),
            }
        };
        let _ = req.respond(secure(resp));
        return;
    }
    // Vorschaubild einer Datei in „Dateien“ (0.4): Rechte prueft der Kern mit dem Sichtbereich (wie fsget); pthumb =
    // Datei am Handy (Besitz prueft phonefs::thumb mit dem Sichtbereich)
    // 0.4 Ansehen aus „Dateien“ (fview.rs): fraw (Range, Videos streamen), fview, fpage, rthumb – ebenso mit Sichtbereich
    // 1.2.11: Kacheln & Bilder nur mit freiem Platz; abgebrochene (weggescrollt) fallen ohne Arbeit weg
    // (nur fürs Rechnen; vor dem Senden wieder frei, ein langsamer Client hält keinen Platz)
    let slot = if path.starts_with("/uf/") {
        match heavy_slot(&req) {
            Some(s) => Some(s),
            None => return,
        }
    } else {
        None
    };
    if path == "/uf/fthumb" || path == "/uf/pthumb" || path.strip_prefix("/uf/").is_some_and(uf_app::protocol::remote_kind) {
        let _g = uf_core::nas::enter(scope);
        let mut b = http::Request::builder().method("GET").uri(format!("http://uf.localhost{}?{}", &path[3..], query.as_deref().unwrap_or("")));
        for h in req.headers() {
            if h.field.equiv("Range") {
                b = b.header("Range", h.value.as_str());
            }
        }
        let hr = b.body(Vec::new()).unwrap();
        let out = uf_app::protocol::handle(&srv.app.state::<AppState>(), &hr);
        let mut resp = Response::from_data(out.body().clone()).with_status_code(out.status().as_u16());
        for (k, v) in out.headers() {
            if k != http::header::ACCESS_CONTROL_ALLOW_ORIGIN {
                if let Ok(v) = v.to_str() {
                    resp = resp.with_header(header(k.as_str(), v));
                }
            }
        }
        drop(slot);
        let _ = req.respond(secure(resp));
        return;
    }
    if let Some(rest) = path.strip_prefix("/uf") {
        if let Some(s) = &scope {
            let ok = srv.app.state::<AppState>().db.conn().map(|c| guard::check_uf(&c, s, rest)).unwrap_or(false);
            if !ok {
                let _ = req.respond(text(404, "nicht gefunden"));
                return;
            }
        }
        let mut b = http::Request::builder().method("GET").uri(format!("http://uf.localhost{rest}{}", query.map(|q| format!("?{q}")).unwrap_or_default()));
        for h in req.headers() {
            if h.field.equiv("Range") || h.field.equiv("If-None-Match") {
                b = b.header(h.field.as_str().as_str(), h.value.as_str());
            }
        }
        let hr = b.body(Vec::new()).unwrap();
        let state = srv.app.state::<AppState>();
        let out = uf_app::protocol::handle(&state, &hr);
        let mut resp = Response::from_data(out.body().clone()).with_status_code(out.status().as_u16());
        for (k, v) in out.headers() {
            if k != http::header::ACCESS_CONTROL_ALLOW_ORIGIN {
                if let Ok(v) = v.to_str() {
                    resp = resp.with_header(header(k.as_str(), v));
                }
            }
        }
        drop(slot);
        let _ = req.respond(secure(resp));
        return;
    }
    drop(slot);
    // Oberflaeche
    let inm = req.headers().iter().find(|h| h.field.equiv("If-None-Match")).map(|h| h.value.as_str().to_string());
    let _ = req.respond(static_file_inm(srv, &path, inm.as_deref()));
}

fn json_body(req: &mut Request, max: u64) -> Option<Value> {
    if *req.method() != Method::Post || !req.headers().iter().any(|h| h.field.equiv("Content-Type") && h.value.as_str().starts_with("application/json")) {
        return None;
    }
    let mut body = Vec::new();
    let _ = req.as_reader().take(max).read_to_end(&mut body);
    Some(serde_json::from_slice(&body).unwrap_or(Value::Null))
}

/// Stand dieses Servers (Version + Build): die offene Seite merkt daran ein Update und bietet „neu laden“ an (M05)
fn build_tag() -> String {
    format!("{} {}", env!("CARGO_PKG_VERSION"), uf_app::syncnet::BUILD)
}

fn json_resp(v: &Value) -> Response<std::io::Cursor<Vec<u8>>> {
    secure(Response::from_string(v.to_string()).with_header(header("Content-Type", "application/json")).with_header(header("Cache-Control", "no-store")).with_header(header("X-Uf-Build", &build_tag())))
}

/// Sichtbereich eines Kontos. None nur fuer Verwalter, solange es keine Freigaben gibt (alles wie in 0.3).
fn scope_of(srv: &Srv, me: &auth::Info) -> anyhow::Result<Option<Arc<uf_core::nas::Scope>>> {
    let c = srv.app.state::<AppState>().db.conn()?;
    uf_core::nas::scope_for(&c, me.id, me.role == auth::Role::Admin)
}
/// Datenbankfehler vor einem Befehl; bei Befehlen, die speichern, mit „Nichts gespeichert.“
fn db_text(cmd: &str, e: anyhow::Error) -> String {
    let saves = matches!(cmd, "ft_save" | "ft_new" | "fd_save" | "fd_restore");
    if saves { uf_core::db::unsaved(e) } else { uf_core::db::plain(e) }.to_string()
}

/// Befehl mit dem Sichtbereich des Kontos ausfuehren (Pruefung, dann im selben Thread – der Scope gilt je Thread)
fn run_cmd(srv: &Srv, scope: Option<Arc<uf_core::nas::Scope>>, cmd: &str, args: Value) -> Result<Value, String> {
    if let Some(s) = &scope {
        let c = srv.app.state::<AppState>().db.conn().map_err(|e| db_text(cmd, e))?;
        guard::check(&c, s, cmd, &args)?;
    }
    let _g = uf_core::nas::enter(scope);
    let mut r = match uf_app::dispatch(srv.app.clone(), cmd, args) {
        Some(f) => uf_app::async_runtime::block_on(f),
        None => Err(format!("unbekannter Befehl {cmd}")),
    };
    // 1.2.12: Umhängen zieht Freigaben mit – Samba muss die neuen Pfade kennen
    if cmd == "library_remap" {
        if let Ok(v) = r.as_mut() {
            let c = srv.app.state::<AppState>().db.conn().map_err(|e| e.to_string())?;
            if let Err(w) = samba::apply(&c, &srv.auth) {
                v["samba"] = w.into();
            }
        }
    }
    r
}

/// Hochladen in einen Ordner (Schreibrecht), erst als .uf-part, dann umbenannt; nichts wird ueberschrieben
struct Upload<'a> {
    dir: &'a str,
    sub: &'a str,
    name: &'a str,
    hash: &'a str,
    size: Option<u64>,
    /// Content-Length der Anfrage (M13: so viele Bytes muessen ankommen, sonst keine fertige Datei)
    len: Option<u64>,
}

fn mb(n: u64) -> String {
    format!("{:.1} MB", n as f64 / 1_000_000.0)
}

/// Hochladen. Mit sub: Unterordner anlegen. Mit hash: pruefen; liegt dort schon dieselbe Datei (Name, Groesse,
/// Pruefsumme), nichts schreiben (Umzug setzt nach Abbruch fort). Antwort: (Pfad, uebersprungen)
fn upload(srv: &Srv, scope: Option<Arc<uf_core::nas::Scope>>, up: &Upload, body: &mut dyn Read) -> Result<(String, bool), String> {
    let _g = uf_core::nas::enter(scope);
    let e = |x: anyhow::Error| x.to_string();
    let c = srv.app.state::<AppState>().db.conn().map_err(|e| e.to_string())?;
    let dir = if up.sub.trim_matches('/').is_empty() { up.dir.to_string() } else { uf_core::fileman::ensure_sub(&c, up.dir, up.sub).map_err(e)? };
    // schon da? (gleicher Name, Groesse, Pruefsumme)
    if let (false, Some(size)) = (up.hash.is_empty(), up.size) {
        let (d, _) = uf_core::fileman::allow(&c, &dir, true).map_err(e)?;
        let have = d.join(up.name);
        if std::fs::metadata(&have).map(|m| m.is_file() && m.len() == size).unwrap_or(false) && uf_core::syncrules::hash_file(&have).map(|h| h == up.hash).unwrap_or(false) {
            return Ok((have.to_string_lossy().to_string(), true));
        }
    }
    let target = uf_core::fileman::upload_target(&c, &dir, up.name).map_err(e)?;
    let part = uf_core::fileman::part_of(&target);
    // M13: erwartete Laenge (Content-Length, sonst die angegebene Groesse). Passt sie nicht mehr aufs Laufwerk: sofort
    // melden statt zu schreiben, bis die Platte voll ist (ein volles Thin-Volume haelt Schreiben sonst einfach an).
    let want = up.len.or(up.size);
    if let (Some(n), Some((free, _))) = (want, target.parent().and_then(uf_core::platform::disk_space)) {
        const RESERVE: u64 = 1 << 20;
        if n.saturating_add(RESERVE) > free {
            return Err(format!("Kein Platz mehr auf dem Server: {} frei, {} nötig.", mb(free), mb(n)));
        }
    }
    let res = (|| -> std::io::Result<u64> {
        let mut f = std::fs::File::create(&part)?;
        let n = std::io::copy(body, &mut f)?;
        f.sync_all()?;
        Ok(n)
    })();
    let got = match res {
        Ok(n) => n,
        Err(err) => {
            let _ = std::fs::remove_file(&part);
            return Err(format!("Hochladen abgebrochen: {err}"));
        }
    };
    // nie eine abgeschnittene Datei fertigstellen (Verbindung vorzeitig zu, Schreiben haengen geblieben …)
    if let Some(n) = want.filter(|&n| n != got) {
        let _ = std::fs::remove_file(&part);
        return Err(format!("Hochladen unvollständig ({got} von {n} Bytes) – bitte erneut hochladen."));
    }
    if !up.hash.is_empty() && uf_core::syncrules::hash_file(&part).map(|h| h != up.hash).unwrap_or(true) {
        let _ = std::fs::remove_file(&part);
        return Err("Prüfsumme stimmt nicht – bitte neu übertragen.".into());
    }
    let p = uf_core::fileman::finish_upload(&target).map_err(e)?;
    let _ = srv.app.emit("files-changed", ());
    // in einem Bibliotheksordner: bald einlesen
    uf_app::index_folder_soon(&srv.app, std::path::Path::new(&p).parent());
    Ok((p, false))
}

/// Umzug (E6): Aenderungen des PCs (fav, date, face, person…, album…, doc…, zone, doc_rule) uebernehmen
fn migrate_changes(srv: &Srv, scope: Option<Arc<uf_core::nas::Scope>>, a: &Value) -> Result<Value, String> {
    const KINDS: [&str; 14] = ["fav", "date", "face", "person", "person_birth", "person_rename", "album", "album_asset", "doc", "doc_due", "doc_pick", "doc_rot", "doc_rule", "zone"];
    let e = |x: anyhow::Error| x.to_string();
    let list: Vec<uf_core::syncwire::ChangeW> = serde_json::from_value(a.get("changes").cloned().unwrap_or(Value::Null)).map_err(|x| x.to_string())?;
    let mut list: Vec<uf_core::changes::Change> = list.into_iter().map(Into::into).filter(|c: &uf_core::changes::Change| KINDS.contains(&c.kind.as_str())).collect();
    let n = list.len();
    let _g = uf_core::nas::enter(scope.clone());
    let state = srv.app.state::<AppState>();
    let c = state.db.conn().map_err(|x| x.to_string())?;
    if let Some(s) = &scope {
        list = uf_core::nas::changes_in(&c, s, "", list).map_err(e)?;
    }
    let (m, list) = state.people.merge(scope.as_deref(), &uf_core::sync::Side::none(), list).map_err(e)?;
    state.people.mark();
    let _ = srv.app.emit("library-changed", ());
    // accepted = uebernommen (neu angewendet oder schon gleich), pending = wartet auf das Einlesen
    Ok(serde_json::json!({ "sent": n, "accepted": list.len(), "taken": m.taken, "kept": m.kept, "pending": m.pending }))
}

fn arg_str(a: &Value, k: &str) -> String {
    a.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn admin_only(me: &auth::Info) -> Result<(), String> {
    if me.role == auth::Role::Admin { Ok(()) } else { Err("Das darf nur ein Verwalter.".into()) }
}

/// Eigenes Konto (alle) und Konten verwalten (Verwalter)
fn account_op(srv: &Srv, ip: &str, me: &auth::Info, sid: &str, a: &Value) -> Result<Value, String> {
    let g = |k: &str| arg_str(a, k);
    let id = a.get("id").and_then(Value::as_i64).unwrap_or(0);
    let role = |k: &str| match a.get(k).and_then(Value::as_str) {
        Some("admin") => Some(auth::Role::Admin),
        Some("member") => Some(auth::Role::Member),
        _ => None,
    };
    // Samba-Warnungen sammeln (Unforgets eigene Aenderung gilt trotzdem; beim naechsten Mal wird erneut versucht)
    let mut warn: Vec<String> = vec![];
    let pass_to_samba = |id: i64, pass: &str, warn: &mut Vec<String>| {
        if let Some(a) = srv.auth.get(id) {
            match samba::set_pass(&a.smb, pass) {
                Ok(()) => srv.auth.mark_smb(id),
                Err(e) => warn.push(e),
            }
        }
    };
    let mut created = None;
    let mut renamed: Option<(String, String)> = None;
    let mut note: Option<&str> = None;
    match g("op").as_str() {
        "info" => {}
        "name" => srv.auth.change_name(ip, me.id, &g("pass"), &g("user"))?,
        "pass" => {
            srv.auth.change_pass(ip, me.id, &g("old"), &g("new"), sid)?;
            pass_to_samba(me.id, &g("new"), &mut warn);
        }
        "logout_others" => srv.auth.logout_others(sid),
        "list" => {
            admin_only(me)?;
            return Ok(serde_json::json!({ "accounts": srv.auth.list() }));
        }
        "create" => {
            admin_only(me)?;
            // Ordner der eigenen Freigabe vorher pruefen: sonst gaebe es das Konto ohne die Freigabe.
            // 0.4.4: ohne Ordner, aber mit own: dieselbe Regel wie „Freigabe anlegen“ (Datenlaufwerk, sonst /srv)
            let mut path = g("sharePath");
            if path.trim().is_empty() && a.get("own").and_then(Value::as_bool) == Some(true) {
                path = drives::share_path(&uf_core::nas::valid_name(&g("user")).map_err(|e| e.to_string())?);
            }
            if !path.trim().is_empty() {
                share_path_ok(&path)?;
            }
            let id = srv.auth.create(&g("user"), &g("pass"), role("role").unwrap_or(auth::Role::Member))?;
            // 1.2: lehnt Samba den Benutzer ab, entsteht kein halbes Konto – Unforget-Konto wieder weg, Fehler zeigen.
            // Ausnahme: Samba gehört einer anderen Instanz (Prüfinstanz) – dann wie bisher nur ein Hinweis
            let smb = srv.auth.get(id).map(|a| a.smb).unwrap_or_default();
            match samba::set_pass(&smb, &g("pass")) {
                Ok(()) => srv.auth.mark_smb(id),
                Err(e) if e.contains("anderen Unforget-Instanz") => warn.push(e),
                Err(e) => {
                    uf_core::uflog!("samba", "Konto {smb} nicht angelegt: {e}");
                    srv.auth.delete(me.id, id)?;
                    return Err(e);
                }
            }
            // eigene Freigabe gleich mit anlegen (Ziel seiner Handys; E1: nur er hat Rechte)
            if !path.trim().is_empty() {
                let acc = srv.auth.get(id).unwrap();
                let name = uf_core::nas::valid_name(&acc.user).unwrap_or_else(|_| acc.smb.clone());
                let r = nas_op(srv, me, &serde_json::json!({ "op": "save", "name": name, "path": path, "show": true, "personal": id }))?;
                if let Some(w) = r.get("samba").and_then(Value::as_str) {
                    warn.push(w.to_string());
                }
            }
            created = Some(id);
        }
        "update" => {
            admin_only(me)?;
            let user = a.get("user").and_then(Value::as_str);
            let disabled = a.get("disabled").and_then(Value::as_bool);
            srv.auth.update(id, user, role("role"), disabled)?;
            if let (Some(d), Some(acc)) = (disabled, srv.auth.get(id)) {
                if let Err(e) = samba::set_enabled(&acc.smb, !d) {
                    warn.push(e);
                }
            }
        }
        "reset" => {
            admin_only(me)?;
            srv.auth.reset_pass(id, &g("pass"))?;
            pass_to_samba(id, &g("pass"), &mut warn);
        }
        // 0.4.2 Konto umbenennen (Verwalter, auch das eigene). pass = Passwort DIESES Kontos (freiwillig): damit gilt
        // der neue Name sofort im Explorer; ohne gilt er dort, sobald sich die Person einmal im Browser anmeldet.
        "rename" => {
            admin_only(me)?;
            let pass = g("pass");
            if !pass.is_empty() {
                srv.auth.check_pass(ip, id, &pass)?;
            }
            let (old_user, old_smb, new_smb) = srv.auth.rename(id, &g("user"))?;
            if old_smb != new_smb && samba::helper().is_some() {
                // Samba kann nicht umbenennen: altes Konto weg, neues mit dem Passwort
                if let Err(e) = samba::delete_user(&old_smb) {
                    warn.push(e);
                }
                if !pass.is_empty() {
                    pass_to_samba(id, &pass, &mut warn);
                    if srv.auth.get(id).is_some_and(|x| x.disabled) {
                        let _ = samba::set_enabled(&new_smb, false);
                    }
                } else {
                    note = Some("smb-spaeter");
                }
            }
            // eigene Freigabe mit dem alten Namen: Name mitziehen (Ordner bleibt)
            let c = srv.app.state::<AppState>().db.conn().map_err(|e| e.to_string())?;
            let new_user = srv.auth.get(id).map(|x| x.user).unwrap_or_default();
            if let (Ok(on), Ok(nn)) = (uf_core::nas::valid_name(&old_user), uf_core::nas::valid_name(&new_user)) {
                for s in uf_core::nas::shares(&c).map_err(|e| e.to_string())? {
                    if s.personal == Some(id) && s.name == on && on != nn {
                        if let Err(e) = uf_core::nas::save_share(&c, Some(s.id), &nn, &s.path, s.show, s.trash, s.net, s.personal) {
                            warn.push(format!("Freigabe „{}“: {e}", s.name));
                        }
                    }
                }
            }
            renamed = Some((new_user, new_smb));
        }
        "delete" => {
            admin_only(me)?;
            let gone = srv.auth.delete(me.id, id)?;
            // Rechte weg, Handys und eigene Freigabe an den loeschenden Verwalter; Dateien bleiben
            let c = srv.app.state::<AppState>().db.conn().map_err(|e| e.to_string())?;
            uf_core::nas::account_removed(&c, id, me.id).map_err(|e| e.to_string())?;
            if let Err(e) = samba::delete_user(&gone.smb) {
                warn.push(e);
            }
        }
        _ => return Err("unbekannt".into()),
    }
    // Konten wirken auf die Freigaben (valid users): Samba neu anwenden
    if matches!(g("op").as_str(), "create" | "update" | "delete" | "rename") {
        let c = srv.app.state::<AppState>().db.conn().map_err(|e| e.to_string())?;
        if let Err(e) = samba::apply(&c, &srv.auth) {
            warn.push(e);
        }
    }
    let now = srv.auth.get(me.id).unwrap_or_else(|| me.clone());
    let mut out = serde_json::json!({ "id": now.id, "user": now.user, "role": now.role, "smb": now.smb, "multi": srv.auth.multi() });
    // A3: Mitglieder bekommen die Liste ihrer Befehle – die Oberfläche ruft andere gar nicht erst auf (kein HTTP 400)
    if now.role != auth::Role::Admin {
        out["cmds"] = guard::member_commands().into();
    }
    if let Some(id) = created {
        out["created"] = id.into();
    }
    if let Some((u, s)) = renamed {
        out["renamed"] = serde_json::json!({ "user": u, "smb": s });
    }
    if let Some(n) = note {
        out["note"] = n.into();
    }
    if !warn.is_empty() {
        out["samba"] = warn.join(" · ").into();
    }
    Ok(out)
}

/// Linux: der abgeschottete Dienst darf nur unter /srv schreiben (server/unforget.service, ReadWritePaths).
/// In Tests aus, damit der Lecktest mit Temp-Ordnern laeuft.
const SRV_ONLY: bool = cfg!(target_os = "linux") && !cfg!(test);
const SRV_MSG: &str = "Freigaben müssen unter /srv liegen, z. B. /srv/Familie – nur dort darf Unforget schreiben. Ein Laufwerk oder ZFS-Dataset hängst du zuerst unter /srv/… ein (Server-Anleitung, „Freigaben nur unter /srv“).";

fn share_path_ok(path: &str) -> Result<(), String> {
    if SRV_ONLY {
        srv_path_ok(path)?;
    }
    Ok(())
}

/// Pfad unter /srv (nicht /srv selbst, kein „..“); gibt es den Ordner schon, muss auch sein echtes Ziel dort liegen
/// (Verknuepfung nach /etc o. ae.)
fn srv_path_ok(path: &str) -> Result<(), String> {
    let p = std::path::Path::new(path.trim());
    let under = |p: &std::path::Path| p.is_absolute() && p.starts_with("/srv") && p != std::path::Path::new("/srv");
    // am Text pruefen: components() laesst „.“ still weg
    let dots = path.trim().split(['/', '\\']).any(|x| x == ".." || x == ".");
    let real_ok = std::fs::canonicalize(p).map(|r| under(&r)).unwrap_or(true);
    if !under(p) || dots || !real_ok {
        return Err(SRV_MSG.into());
    }
    Ok(())
}

/// Freigaben und Rechte (Verwalter); „mine“ fuer alle: eigene Freigaben mit Recht
fn nas_op(srv: &Srv, me: &auth::Info, a: &Value) -> Result<Value, String> {
    let c = srv.app.state::<AppState>().db.conn().map_err(|e| e.to_string())?;
    let e = |x: anyhow::Error| x.to_string();
    let b = |k: &str, d: bool| a.get(k).and_then(Value::as_bool).unwrap_or(d);
    let id = a.get("id").and_then(Value::as_i64);
    // 0.4.4 alter Ordner nach Pfadwechsel/Entfernen: { path, removed } für die Meldung
    let mut old_dir: Option<Value> = None;
    match arg_str(a, "op").as_str() {
        "mine" => {
            let s = uf_core::nas::Scope::load(&c, me.id, me.role == auth::Role::Admin).map_err(e)?;
            let v: Vec<Value> = s.mine.iter().map(|(sh, l)| serde_json::json!({ "share": sh, "level": l })).collect();
            return Ok(serde_json::json!({ "shares": v }));
        }
        "list" => {
            admin_only(me)?;
        }
        "samba" => {
            admin_only(me)?;
            return Ok(samba::status());
        }
        // 0.4.1: „Im Windows-Netz anbieten (Samba)“ ein/aus – Antwort ist der neue Stand
        "samba-set" => {
            admin_only(me)?;
            let on = a.get("on").and_then(Value::as_bool).ok_or("on fehlt")?;
            samba::switch(&c, &srv.auth, on)?;
            return Ok(samba::status());
        }
        // 0.4.2: Laufwerk eines Pfads (Datenlaufwerk/Systemplatte, frei), ob der Ordner leer ist
        "where" => {
            admin_only(me)?;
            let path = arg_str(a, "path");
            let p = std::path::Path::new(path.trim());
            // 1.2: sanoid-Snapshots am Laufwerk des Ordners (0 = Option „Vorgängerversionen“ nicht anbieten)
            let snaps = if SRV_ONLY { drives::snapshots(path.trim()).1 } else { 0 };
            return Ok(serde_json::json!({ "drive": drives::drive_of(&path), "exists": p.is_dir(), "empty": drives::dir_empty(p), "suggest": drives::suggest(), "snapshots": snaps }));
        }
        // 0.4.2: Ordner aus der Bibliothek nehmen (Karte „Bibliotheksordner als Freigabe anbieten“ ⋯)
        "unroot" => {
            admin_only(me)?;
            unroot(srv, &c, &arg_str(a, "path"))?;
        }
        "save" => {
            admin_only(me)?;
            let personal = a.get("personal").and_then(Value::as_i64);
            let path = arg_str(a, "path");
            let show = b("show", false);
            share_path_ok(&path)?;
            // Pfad einer bestehenden Freigabe gewechselt: der alte Ordner (für unten)
            let old = id.and_then(|i| uf_core::nas::share(&c, i).ok().flatten()).map(|s| s.path).filter(|o| uf_core::library::norm_path(o) != uf_core::library::norm_path(path.trim()));
            // Ordner anlegen, wenn es ihn noch nicht gibt (gehoert dem Dienst)
            if !path.trim().is_empty() && !std::path::Path::new(path.trim()).is_dir() {
                uf_core::nas::valid_name(&arg_str(a, "name")).map_err(e)?;
                samba::mkdir(path.trim())?;
            }
            // 1.2.6: eigene Freigabe markiert/aufgehoben – bestätigte Handy-Ziele der betroffenen Konten bleiben, wo sie sind
            let was = id.and_then(|i| uf_core::nas::share(&c, i).ok().flatten()).and_then(|s| s.personal);
            let tx = c.unchecked_transaction().map_err(|x| x.to_string())?;
            if was != personal {
                if let Some(o) = was {
                    let st = uf_core::syncwire::sync_target(&tx).map_err(e)?;
                    uf_core::nas::pin_phone_bases(&tx, o, st.as_deref()).map_err(e)?;
                }
                if let Some(n) = personal {
                    uf_core::nas::pin_phone_bases(&tx, n, Some(std::path::Path::new(path.trim()))).map_err(e)?;
                }
            }
            let new = uf_core::nas::save_share(&tx, id, &arg_str(a, "name"), &path, show, b("trash", true), b("net", true), personal).map_err(e)?;
            // eigene Freigabe: das Konto darf darin schreiben
            if let Some(n) = personal.filter(|_| was != personal) {
                uf_core::nas::set_right(&tx, new, n, uf_core::nas::WRITE).map_err(e)?;
            }
            tx.commit().map_err(|x| x.to_string())?;
            // 1.2: Vorgängerversionen (fehlt der Wert – ältere Oberfläche –, bleibt die Einstellung)
            if let Some(on) = a.get("snapshots").and_then(Value::as_bool) {
                uf_core::nas::set_snapshots(&c, new, on).map_err(e)?;
            }
            // neue Freigabe: der Anlegende darf lesen und schreiben (sonst saehe er sie selbst nicht, E1)
            if id.is_none() {
                uf_core::nas::set_right(&c, new, personal.unwrap_or(me.id), uf_core::nas::WRITE).map_err(e)?;
            }
            // „In Fotos und Dokumenten zeigen“: einlesen, wenn der Ordner noch nicht in einem Bibliotheksordner liegt
            if show {
                let p = uf_core::library::norm_path(path.trim());
                let inside = uf_core::library::roots(&c).map_err(e)?.iter().map(|r| uf_core::library::norm_path(&r.path)).any(|r| p == r || p.starts_with(&format!("{r}/")));
                if !inside {
                    run_cmd(srv, None, "library_add", serde_json::json!({ "path": path.trim(), "area": "mixed" }))?;
                }
            }
            // 0.4.2 Pfad gewechselt: war der alte Ordner leer, ist er weg (samt Bibliotheksordner, wenn er genau das war);
            // mit Inhalt bleibt er, wie er ist (die Oberfläche hat gesagt, dass die Dateien nicht mitwandern).
            // 0.4.4: über den Helfer (vorher blieb er liegen, der Dienst darf in /srv nichts löschen)
            if let Some(o) = old {
                old_dir = Some(remove_old_dir(srv, &c, &o));
            }
            // liegt die Freigabe in einem Bibliotheksordner: neu einlesen, damit ihre Dokumente dazukommen bzw. (zeigen
            // aus) wieder wegfallen – additiv, die Fotos dort bleiben, wie sie sind
            let _ = run_cmd(srv, None, "index_start", serde_json::json!({}));
        }
        "delete" => {
            admin_only(me)?;
            let gone = uf_core::nas::share(&c, id.unwrap_or(0)).map_err(e)?;
            uf_core::nas::delete_share(&c, id.unwrap_or(0)).map_err(e)?;
            // 0.4.2: auf Wunsch auch aus der Bibliothek; ein leerer Ordner wird mitgelöscht (sonst bliebe eine Leiche)
            if let Some(s) = gone {
                if b("lib", false) {
                    unroot(srv, &c, &s.path)?;
                }
                old_dir = Some(remove_old_dir(srv, &c, &s.path));
            }
            let _ = run_cmd(srv, None, "index_start", serde_json::json!({}));
        }
        // 1.2 verwaisten Ordner samt Inhalt löschen – nur einen, den die Liste gerade als verwaist zeigt (die
        // Oberfläche hat mit Name und Größe nachgefragt); Helfer und emptydir prüfen noch einmal
        "rmtree" => {
            admin_only(me)?;
            let path = arg_str(a, "path").trim().trim_end_matches('/').to_string();
            let keep = keep_paths(&c)?;
            if !orphan_list(&keep).contains(&path) {
                return Err("Dieser Ordner ist nicht (mehr) verwaist – bleibt.".into());
            }
            samba::rmtree(&path, &keep)?;
            uf_core::uflog!("samba", "verwaister Ordner {path} gelöscht");
        }
        "right" => {
            admin_only(me)?;
            let acc = a.get("account").and_then(Value::as_i64).unwrap_or(0);
            if srv.auth.get(acc).is_none() {
                return Err("Benutzer nicht gefunden.".into());
            }
            let level = a.get("level").and_then(Value::as_u64).unwrap_or(0).min(2) as u8;
            uf_core::nas::set_right(&c, id.unwrap_or(0), acc, level).map_err(e)?;
        }
        _ => return Err("unbekannt".into()),
    }
    // Speicheranzeige: frei/gesamt des Laufwerks und Groesse je Freigabe (im Hintergrund berechnet, zwischengespeichert)
    let shares = uf_core::nas::shares(&c).map_err(e)?;
    let space: Vec<Value> = shares
        .iter()
        .map(|s| {
            let (free, total) = uf_core::platform::disk_space(std::path::Path::new(&s.path)).map(|(f, t)| (Some(f), Some(t))).unwrap_or((None, None));
            // 0.4.2: auf welchem Laufwerk (Datenlaufwerk/Systemplatte)
            serde_json::json!({ "id": s.id, "free": free, "total": total, "size": share_size(&s.path), "exists": std::path::Path::new(&s.path).is_dir(), "drive": drives::drive_of(&s.path) })
        })
        .collect();
    let mut out = serde_json::json!({
        "shares": shares,
        "rights": uf_core::nas::rights(&c).map_err(e)?,
        "accounts": srv.auth.list(),
        "space": space,
        "roots": uf_core::library::roots(&c).map_err(e)?.into_iter().map(|r| r.path).collect::<Vec<_>>(),
        "srvOnly": SRV_ONLY,
        // 0.4.2: Vorschlag für neue Freigaben (Datenlaufwerk mit dem meisten Platz; null = keins)
        "suggest": drives::suggest(),
        // 0.4.4: Ort neuer Freigaben, auch der eigenen beim Benutzer (drives::share_base – eine Regel)
        "base": drives::share_base(),
        // 1.2: verwaiste Ordner (keine Freigabe, kein Bibliotheksordner) mit Größe – Löschen oder wieder freigeben
        "orphans": orphan_list(&keep_paths(&c)?).iter().map(|p| serde_json::json!({ "path": p, "size": orphan_size(p), "drive": drives::drive_of(p) })).collect::<Vec<_>>(),
    });
    if let Some(o) = old_dir {
        out["oldDir"] = o;
    }
    // Aenderung: Samba anwenden (Fehler: Unforget hat gespeichert, Samba behaelt die alte Einstellung)
    if arg_str(a, "op") != "list" {
        if let Err(w) = samba::apply(&c, &srv.auth) {
            out["samba"] = w.into();
        }
    }
    Ok(out)
}

/// 1.2 benutzte Pfade: Freigaben und Bibliotheksordner (verwaist ist nur, was keins davon ist, enthält oder darin liegt)
fn keep_paths(c: &uf_core::rusqlite::Connection) -> Result<Vec<String>, String> {
    let e = |x: anyhow::Error| x.to_string();
    let mut v: Vec<String> = uf_core::nas::shares(c).map_err(e)?.into_iter().map(|s| uf_core::library::norm_path(&s.path)).collect();
    v.extend(uf_core::library::roots(c).map_err(e)?.into_iter().map(|r| uf_core::library::norm_path(&r.path)));
    // Datenordner dieser Instanz (falls jemand ihn unter /srv gelegt hat)
    if !samba::me().is_empty() {
        v.push(samba::me().to_string());
    }
    Ok(v)
}

/// 1.2 verwaiste Ordner (nur auf dem Linux-Server; am PC beim Entwickeln gibt es kein /srv)
fn orphan_list(keep: &[String]) -> Vec<String> {
    if !SRV_ONLY {
        return vec![];
    }
    let (roots, mounts) = drives::orphan_roots();
    drives::orphan_dirs(&roots, &mounts, keep)
}

/// 0.4.4 alter Freigabe-Ordner (Pfad gewechselt oder Freigabe entfernt): leer -> weg (über den Helfer), sonst bleibt
/// er. Nie, solange eine andere Freigabe dort oder darunter liegt. Nur leere Ordner; Dateien fasst das nie an.
fn remove_old_dir(srv: &Srv, c: &uf_core::rusqlite::Connection, path: &str) -> Value {
    let o = uf_core::library::norm_path(path.trim());
    let used = uf_core::nas::shares(c).map(|v| v.iter().map(|s| uf_core::library::norm_path(&s.path)).any(|p| p == o || p.starts_with(&format!("{o}/")))).unwrap_or(true);
    let removed = if used {
        false
    } else {
        match samba::rmdir_empty(path) {
            Ok(r) => r,
            Err(e) => {
                uf_core::uflog!("samba", "alter Ordner {path}: {e}");
                false
            }
        }
    };
    if removed {
        uf_core::uflog!("samba", "alter Ordner {path} war leer – entfernt");
        let _ = unroot(srv, c, path);
    }
    serde_json::json!({ "path": path.trim(), "removed": removed, "exists": std::path::Path::new(path.trim()).is_dir() })
}

/// 0.4.2 Ordner aus der Bibliothek nehmen (genau dieser Bibliotheksordner; gibt es ihn nicht, nichts tun)
fn unroot(srv: &Srv, c: &uf_core::rusqlite::Connection, path: &str) -> Result<(), String> {
    let p = uf_core::library::norm_path(path.trim());
    let roots = uf_core::library::roots(c).map_err(|x| x.to_string())?;
    if let Some(r) = roots.iter().find(|r| uf_core::library::norm_path(&r.path) == p) {
        run_cmd(srv, None, "library_remove", serde_json::json!({ "id": r.id }))?;
    }
    Ok(())
}

/// Groesse einer Freigabe (Bytes): aus dem Zwischenspeicher (hoechstens 30 min alt), sonst im Hintergrund berechnen
/// und None (die Oberflaeche zeigt „wird berechnet …“)
fn share_size(path: &str) -> Option<u64> {
    dir_size(path, 1800, true)
}

/// 1.2 verwaiste Ordner: Größe für die Löschfrage – höchstens 60 s alt, nie ein alter Wert (Abnahme P2: 0 B aus
/// der Zeit als leere Freigabe, obwohl inzwischen Dateien drin waren); None = „Größe wird berechnet“
fn orphan_size(path: &str) -> Option<u64> {
    dir_size(path, 60, false)
}

/// Ordnergröße im Hintergrund, zwischengespeichert für ttl Sekunden; stale = bis zur neuen Zahl die alte liefern
fn dir_size(path: &str, ttl: u64, stale: bool) -> Option<u64> {
    use std::collections::HashMap;
    use std::time::Instant;
    static CACHE: Mutex<Option<HashMap<String, (Option<u64>, Instant)>>> = Mutex::new(None);
    let mut g = CACHE.lock();
    let m = g.get_or_insert_with(HashMap::new);
    if let Some((v, t)) = m.get(path) {
        if t.elapsed() < Duration::from_secs(ttl) {
            return *v;
        }
    }
    let old = if stale { m.get(path).and_then(|x| x.0) } else { None };
    m.insert(path.to_string(), (old, Instant::now()));
    let p = path.to_string();
    std::thread::spawn(move || {
        fn walk(d: &Path) -> u64 {
            std::fs::read_dir(d).map(|rd| rd.filter_map(|e| e.ok()).map(|e| match e.file_type() {
                Ok(t) if t.is_dir() => walk(&e.path()),
                Ok(t) if t.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
                _ => 0,
            }).sum()).unwrap_or(0)
        }
        let n = walk(Path::new(&p));
        CACHE.lock().get_or_insert_with(HashMap::new).insert(p, (Some(n), Instant::now()));
    });
    old
}

/// 1.2: ohne Anmeldung erlaubt – nur die festen Dateien in ui/icons (und /favicon.ico, das Browser von selbst holen)
const PUBLIC_ICONS: &[&str] = &["favicon.ico", "icon-192.png", "icon-512.png", "apple-touch-icon.png", "manifest.webmanifest"];
fn public_icon(path: &str) -> bool {
    // 1.3: sw.js (Service Worker, speichert nichts) – der Browser holt ihn auch ohne Sitzung neu
    path == "/favicon.ico" || path == "/sw.js" ||path.strip_prefix("/icons/").is_some_and(|f| PUBLIC_ICONS.contains(&f))
}

/// 1.4: Fernseher-Oberfläche ohne Anmeldung (feste Dateien; die Texte aus i18n.js enthalten nichts Geheimes)
fn public_tv(path: &str) -> bool {
    matches!(path, "/tv" | "/tv/" | "/tv/index.html" | "/tv/tv.js" | "/tv/tv.css" | "/js/i18n.js")
}

fn static_file(srv: &Srv, path: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    static_file_inm(srv, path, None)
}

/// inm = If-None-Match des Browsers: passt das Kennzeichen (Größe + Änderungszeit), nur 304 – die 8 MB des
/// Dokument-Betrachters (vendor/odr) kommen so nur einmal über die Leitung (1.4)
fn static_file_inm(srv: &Srv, path: &str, inm: Option<&str>) -> Response<std::io::Cursor<Vec<u8>>> {
    let path = if path == "/favicon.ico" { "/icons/favicon.ico" } else { path };
    let rel = if path == "/" || path.is_empty() { "index.html" } else { path.trim_start_matches('/') };
    let rel = percent_decode(rel);
    let p = Path::new(&rel);
    if p.components().any(|c| !matches!(c, Component::Normal(_))) {
        return text(400, "Pfad nicht erlaubt");
    }
    let file = srv.ui.join(p);
    let tag = std::fs::metadata(&file).ok().map(|m| {
        let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
        format!("\"{:x}-{:x}\"", m.len(), t)
    });
    if let (Some(tag), Some(inm)) = (&tag, inm) {
        if inm.split(',').any(|x| x.trim() == tag) {
            return secure(Response::from_data(Vec::new()).with_status_code(304).with_header(header("ETag", tag)).with_header(header("Cache-Control", "no-cache")));
        }
    }
    let Ok(data) = std::fs::read(&file) else { return text(404, "nicht gefunden") };
    let ct = match file.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "ico" => "image/x-icon",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        "onnx" | "bin" => "application/octet-stream",
        _ => "application/octet-stream",
    };
    let r = secure(Response::from_data(data).with_header(header("Content-Type", ct)).with_header(header("Cache-Control", "no-cache")));
    match tag {
        Some(t) => r.with_header(header("ETag", &t)),
        None => r,
    }
}

/// Server-Sent Events: Kopf selbst schreiben und jedes Ereignis sofort schicken (alle 20 s ein Lebenszeichen)
fn events(srv: &Srv, req: Request, scope: Option<Arc<uf_core::nas::Scope>>) {
    let (tx, rx) = mpsc::sync_channel::<String>(256);
    srv.host.subs.lock().push((tx, scope));
    let mut w = req.into_writer();
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: keep-alive\r\nX-Content-Type-Options: nosniff\r\n\r\n";
    if w.write_all(head.as_bytes()).and_then(|_| w.write_all(b": hallo\n\n")).and_then(|_| w.flush()).is_err() {
        return;
    }
    loop {
        let chunk = match rx.recv_timeout(Duration::from_secs(20)) {
            Ok(m) => format!("data: {m}\n\n"),
            // 1.2.6 A2: Lebenszeichen als echtes Ereignis – der Wachhund im Browser sieht nur Daten, keine Kommentare
            Err(mpsc::RecvTimeoutError::Timeout) => "data: {\"event\":\"_ping\"}\n\n".into(),
            Err(_) => return,
        };
        if w.write_all(chunk.as_bytes()).and_then(|_| w.flush()).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod burst_tests {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::Duration;

    /// 1.2.10 F1: Browser öffnen viele Verbindungen auf einmal (Preconnect, Keep-Alive). Jede muss bedient werden,
    /// auch wenn andere offen und still bleiben – sonst hängt die Seite, bis eine andere Verbindung zugeht
    #[test]
    fn burst_of_connections_all_served() {
        let http = std::sync::Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
        let port = http.server_addr().to_ip().unwrap().port();
        let h = http.clone();
        std::thread::spawn(move || {
            for rq in h.incoming_requests() {
                rq.respond(tiny_http::Response::from_string("ok")).ok();
            }
        });
        // CPU-Last wie im Abnahme-Test: alle Kerne doppelt belegt, damit geweckte Pool-Threads spät drankommen
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let n = std::thread::available_parallelism().map_or(2, |n| n.get()) * 2;
        let load: Vec<_> = (0..n).map(|_| { let s = stop.clone(); std::thread::spawn(move || while !s.load(std::sync::atomic::Ordering::Relaxed) { std::hint::spin_loop() }) }).collect();
        let _end = Stop(stop, load);
        struct Stop(std::sync::Arc<std::sync::atomic::AtomicBool>, Vec<std::thread::JoinHandle<()>>);
        impl Drop for Stop {
            fn drop(&mut self) {
                self.0.store(true, std::sync::atomic::Ordering::Relaxed);
                for h in self.1.drain(..) { h.join().ok(); }
            }
        }
        for round in 0..5 {
            let mut socks: Vec<TcpStream> = (0..24).map(|_| TcpStream::connect(("127.0.0.1", port)).unwrap()).collect();
            std::thread::sleep(Duration::from_millis(200));
            for (i, s) in socks.iter_mut().enumerate().rev() {
                s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                s.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
                let mut buf = [0u8; 64];
                let n = s.read(&mut buf).unwrap_or_else(|e| panic!("Runde {round}, Verbindung {i}: keine Antwort ({e})"));
                assert!(buf[..n].starts_with(b"HTTP/1.1 200"), "Runde {round}, Verbindung {i}");
            }
        }
    }

    /// 1.2.11 (EMFILE am Server): schnelles Scrollen – die Oberfläche bricht weggescrollte Kacheln ab, der Browser schließt
    /// dafür die Verbindung. Der Server darf die abgebrochenen nicht alle zu Ende rechnen (früher Hunderte zugleich, je
    /// mit Socket + Datenbank + Bild offen), und eine neue Anfrage muss gleich drankommen.
    #[cfg(target_os = "linux")]
    #[test]
    fn cancelled_tiles_are_dropped() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let http = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
        let port = http.server_addr().to_ip().unwrap().port();
        let worked = Arc::new(AtomicUsize::new(0));
        let (h, w) = (http.clone(), worked.clone());
        std::thread::spawn(move || {
            super::serve(&h, 4096, move |rq| {
                let Some(slot) = super::heavy_slot(&rq) else { return };
                w.fetch_add(1, Ordering::SeqCst);
                // langsame Kachel (Bild am NAS, Datenbank beschäftigt)
                std::thread::sleep(Duration::from_millis(300));
                drop(slot);
                rq.respond(tiny_http::Response::from_string("ok")).ok();
            })
        });
        // 300 Kacheln angefordert und gleich wieder abgebrochen (Verbindung zu)
        for _ in 0..300 {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(b"GET /uf/thumb/1 HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        }
        // die sichtbare Kachel danach: kommt dran, ohne auf die abgebrochenen zu warten
        let t0 = std::time::Instant::now();
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s.write_all(b"GET /uf/thumb/2 HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut buf = [0u8; 64];
        let n = s.read(&mut buf).expect("keine Antwort");
        assert!(buf[..n].starts_with(b"HTTP/1.1 200"));
        let ms = t0.elapsed().as_millis();
        let done = worked.load(Ordering::SeqCst);
        // ohne Abbruch: 300 × 300 ms / Plätze (≤ 32) ≥ 2,8 s und ~300 gerechnet
        assert!(ms < 2000, "neue Kachel erst nach {ms} ms ({done} abgebrochene gerechnet)");
        assert!(done < 100, "{done} abgebrochene Kacheln trotzdem gerechnet");

        // Abnahme 1.2.11: „Connection: close“ / HTTP/1.0 (Reverse-Proxy) – tiny_http schließt dabei die Leseseite
        // selbst; das ist kein gegangener Client. Auch wenn alle Plätze belegt sind (Anfrage wartet und wird geprüft).
        let busy: Vec<TcpStream> = (0..super::heavy_max() + 4)
            .map(|_| {
                let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
                s.write_all(b"GET /uf/thumb/3 HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
                s
            })
            .collect();
        std::thread::sleep(Duration::from_millis(50));
        for (name, req) in [
            ("close", &b"GET /uf/thumb/4 HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"[..]),
            ("HTTP/1.0", &b"GET /uf/thumb/5 HTTP/1.0\r\nHost: x\r\n\r\n"[..]),
        ] {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            s.write_all(req).unwrap();
            let mut buf = [0u8; 64];
            let n = s.read(&mut buf).unwrap_or_else(|e| panic!("{name}: keine Antwort ({e})"));
            assert!(n >= 12 && &buf[9..12] == b"200", "{name}: {}", String::from_utf8_lossy(&buf[..n]));
        }
        drop(busy);
    }
}

#[cfg(all(test, unix))]
mod srv_tests {
    /// 1.2: ohne Anmeldung nur die festen Symbol-Dateien
    #[test]
    fn public_icons_only() {
        use super::public_icon as p;
        assert!(p("/favicon.ico") && p("/icons/favicon.ico") && p("/icons/manifest.webmanifest") && p("/icons/apple-touch-icon.png") && p("/sw.js"));
        assert!(!p("/js/sw.js") && !p("/sw.js/x") && !p("/")&& !p("/index.html") && !p("/icons/") && !p("/icons/../index.html") && !p("/icons/x.png") && !p("/js/app.js") && !p("/icons/icon-192.png/x"));
    }

    #[test]
    fn srv_paths() {
        assert!(super::srv_path_ok("/srv/Familie").is_ok());
        assert!(super::srv_path_ok(" /srv/nas/Anna Test ").is_ok());
        for bad in ["/srv", "/srv/", "/srvx/a", "/etc/samba", "srv/a", "/srv/../etc", "/srv/./a", "/mnt/fotos"] {
            assert!(super::srv_path_ok(bad).is_err(), "{bad}");
        }
    }
}