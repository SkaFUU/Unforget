// Unforget: Tauri-Huelle (PC, Handy) um die App ohne Huelle (crates/uf-app). Hier nur, was es nur mit Tauri gibt:
// Fenster, Taskleiste, Meldungen, Updater, Dialoge, das uf-Protokoll der WebView und das Android-Plugin.
// Alle Befehle der Oberflaeche laufen ueber `uf` (Name + JSON) in uf_app::dispatch – genau wie im Server.
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{Emitter, Manager};
use uf_app::{err, AppState, R};

#[cfg(desktop)]
mod srvcopy;
#[cfg(desktop)]
mod tray;
// Android: Sichern im Hintergrund – Aufrufe aus Kotlin ueber JNI (auch ohne Fenster)
#[cfg(target_os = "android")]
mod android_bg;

/// Host fuer uf-app: Ereignisse, Pfade, Taskleiste, Meldungen ueber Tauri
struct TauriHost(tauri::AppHandle);

impl uf_app::Host for TauriHost {
    fn emit(&self, event: &str, payload: Value) {
        let _ = self.0.emit(event, payload);
    }
    fn app_data_dir(&self) -> std::io::Result<PathBuf> {
        self.0.path().app_data_dir().map_err(std::io::Error::other)
    }
    fn app_local_data_dir(&self) -> std::io::Result<PathBuf> {
        self.0.path().app_local_data_dir().map_err(std::io::Error::other)
    }
    fn app_cache_dir(&self) -> std::io::Result<PathBuf> {
        self.0.path().app_cache_dir().map_err(std::io::Error::other)
    }
    fn resource_dir(&self) -> std::io::Result<PathBuf> {
        self.0.path().resource_dir().map_err(std::io::Error::other)
    }
    fn version(&self) -> String {
        self.0.package_info().version.to_string()
    }
    fn restart(&self) -> ! {
        self.0.restart()
    }
    /// Fortschritt im Symbol in der Taskleiste (gruen; gelb = wartet; aus = fertig)
    fn taskbar(&self, frac: Option<f64>, waiting: bool) {
        #[cfg(mobile)]
        {
            let _ = (frac, waiting);
        }
        #[cfg(desktop)]
        {
            use tauri::window::{ProgressBarState, ProgressBarStatus};
            let Some(w) = self.0.get_window("main") else { return };
            let st = match frac {
                Some(f) if f < 0.999 => ProgressBarState {
                    status: Some(if waiting { ProgressBarStatus::Paused } else { ProgressBarStatus::Normal }),
                    progress: Some((f * 100.0) as u64),
                },
                _ => ProgressBarState { status: Some(ProgressBarStatus::None), progress: None },
            };
            let _ = w.set_progress_bar(st);
        }
    }
    fn notify(&self, title: &str, body: &str) {
        use tauri_plugin_notification::NotificationExt;
        let _ = self.0.notification().builder().title(title).body(body).show();
    }
    /// 1.2.2: Server im Hauptfenster – eigene Ansicht „srv“ unter der Leiste oben (bis 1.2.1: eigenes Fenster).
    /// Fremde Adresse und eigenes Label = kein Zugriff auf die App (capabilities/default.json gilt nur für die
    /// Ansicht „main“, und nur für die eigene Seite). Ausblenden behält die Seite samt Anmeldung.
    #[cfg(desktop)]
    fn server_view(&self, url: Option<&str>, top: f64) -> Result<(), String> {
        let e = |x: tauri::Error| x.to_string();
        let Some(url) = url else {
            if let Some(v) = self.0.get_webview(SRV) {
                v.hide().map_err(e)?;
            }
            if let Some(m) = self.0.get_webview("main") {
                let _ = m.set_focus();
            }
            return Ok(());
        };
        let u: tauri::Url = url.parse().map_err(|_| "Adresse ungültig".to_string())?;
        if !matches!(u.scheme(), "http" | "https") {
            return Err("Adresse ungültig".into());
        }
        let win = self.0.get_window("main").ok_or("Kein Fenster")?;
        *SRV_URL.lock() = Some(u.clone());
        SRV_TOP.store(top.to_bits(), std::sync::atomic::Ordering::Relaxed);
        let (pos, size) = srv_bounds(&win);
        let v = match self.0.get_webview(SRV) {
            Some(v) => {
                if v.url().map(|x| x.origin() != u.origin()).unwrap_or(true) {
                    v.navigate(u).map_err(e)?;
                }
                v.set_position(pos).map_err(e)?;
                v.set_size(size).map_err(e)?;
                v.show().map_err(e)?;
                v
            }
            None => {
                // 1.2.4: Die Seite erfährt nur „läuft in der Windows-App“ (zeigt dann „Netzlaufwerke einrichten …“),
                // bekommt aber keine Rechte. Ihr Knopf geht auf eine Scheinadresse; nur die fangen wir hier ab, brechen
                // ab und lassen die App-Ansicht ihren eigenen Dialog öffnen (Server-Adresse aus den App-Einstellungen).
                let app = self.0.clone();
                let b = tauri::webview::WebviewBuilder::new(SRV, tauri::WebviewUrl::External(u))
                    .initialization_script("window.__ufWinApp = 1;")
                    .on_navigation(move |to| {
                        if to.host_str() != Some(MAP_HOST) {
                            return true;
                        }
                        // 1.2.12 Kopieren (Strg+C): Einmal-Schlüssel vom Server, Seite nur vom selben Server
                        if to.path() == "/kopieren-stop" {
                            srvcopy::stop();
                            return false;
                        }
                        if to.path() == "/kopieren" {
                            let q: std::collections::HashMap<_, _> = to.query_pairs().into_owned().collect();
                            let srv = SRV_URL.lock().clone();
                            match (q.get("t"), q.get("b").zip(srv.as_ref()).and_then(|(b, s)| srvcopy::same_origin(b, s))) {
                                (Some(t), Some(base)) if !t.is_empty() && t.len() <= 128 => srvcopy::start(app.clone(), base, t.clone()),
                                _ => uf_core::uflog!("fenster", "Server-Ansicht: Kopieren abgelehnt (Adresse passt nicht)"),
                            }
                            return false;
                        }
                        static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
                        if now.saturating_sub(LAST.swap(now, std::sync::atomic::Ordering::Relaxed)) >= 2000 {
                            uf_core::uflog!("fenster", "Server-Ansicht: Netzlaufwerke einrichten");
                            let _ = app.emit_to("main", "srv-netdrives", ());
                        }
                        false
                    });
                win.add_child(b, pos, size).map_err(e)?
            }
        };
        // Testinstanz (UNFORGET_TEST_NOFOCUS): nichts nach vorn holen
        if std::env::var("UNFORGET_TEST_NOFOCUS").is_err() {
            let _ = v.set_focus();
        }
        Ok(())
    }
}

/// 1.2.2 Server im Hauptfenster: Label der Ansicht und Höhe der Leiste darüber (logische Pixel, als f64-Bits)
#[cfg(desktop)]
const SRV: &str = "srv";
/// 1.2.4 Scheinadresse des Knopfs „Netzlaufwerke einrichten …“ in der Server-Ansicht (.invalid löst nie auf)
#[cfg(desktop)]
const MAP_HOST: &str = "unforget-app.invalid";
/// 1.2.12 Adresse, die die Server-Ansicht geladen hat (Kopieren holt nur von dort)
#[cfg(desktop)]
static SRV_URL: parking_lot::Mutex<Option<tauri::Url>> = parking_lot::const_mutex(None);
#[cfg(desktop)]
static SRV_TOP:std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Lage der Server-Ansicht: ganze Breite, unter der Leiste bis unten
#[cfg(desktop)]
fn srv_bounds(win: &tauri::Window) -> (tauri::LogicalPosition<f64>, tauri::LogicalSize<f64>) {
    let top = f64::from_bits(SRV_TOP.load(std::sync::atomic::Ordering::Relaxed));
    let sf = win.scale_factor().unwrap_or(1.0);
    let s = win.inner_size().map(|s| s.to_logical::<f64>(sf)).unwrap_or(tauri::LogicalSize::new(1300.0, 860.0));
    (tauri::LogicalPosition::new(0.0, top), tauri::LogicalSize::new(s.width, (s.height - top).max(0.0)))
}

fn ufapp(app: &tauri::AppHandle) -> uf_app::AppHandle {
    app.state::<uf_app::AppHandle>().inner().clone()
}

/// fertig gestartet? Die Oberflaeche kann schon fragen, waehrend die App noch hochfaehrt (Handy)
fn started(app: &tauri::AppHandle) -> bool {
    app.try_state::<uf_app::AppHandle>().is_some_and(|a| a.ready())
}
fn wait_started(app: &tauri::AppHandle) -> bool {
    for _ in 0..600 {
        if started(app) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

// 1.2.6 PC-Schlussprüfung: ein Testbuild mit eigener Kennung (tauri build --no-bundle --config
// {"identifier":"com.skafuu.unforget.test"}) hat eigene Daten, eigenes WebView2-Profil und eigene Einzelinstanz.
// Was trotzdem systemweit ist, fasst er nie an: Autostart-Eintrag (HKCU\…\Run „Unforget“), Update-Installer,
// Netzlaufwerke (Laufwerke, Anmeldedaten, Beschriftung). „Öffnen mit“ und Verknüpfungen schreibt nur der Installer.
const REAL_ID: &str = "com.skafuu.unforget";
const TEST_BLOCKED: &[&str] = &["wmap_connect", "wmap_disconnect"];

fn is_test_id(id: &str) -> bool {
    id != REAL_ID
}

fn is_test_build(app: &tauri::AppHandle) -> bool {
    is_test_id(&app.config().identifier)
}

/// Für die Oberfläche (1.2.7 S-1): im Testbuild nicht nach Updates fragen
#[tauri::command]
fn test_build(app: tauri::AppHandle) -> bool {
    is_test_build(&app)
}

/// Alle Befehle der Oberflaeche (ausser den Tauri-eigenen unten)
#[tauri::command]
async fn uf(app: tauri::AppHandle, cmd: String, args: Option<Value>) -> R<Value> {
    if TEST_BLOCKED.contains(&cmd.as_str()) && is_test_build(&app) {
        return Err("Testbuild: keine Netzlaufwerke".into());
    }
    if !started(&app) {
        let w = app.clone();
        if !tauri::async_runtime::spawn_blocking(move || wait_started(&w)).await.map_err(err)? {
            return Err("Unforget ist noch nicht bereit".into());
        }
    }
    let a = ufapp(&app);
    match uf_app::dispatch(a, &cmd, args.unwrap_or(Value::Null)) {
        Some(f) => f.await,
        None => Err(format!("unbekannter Befehl {cmd}")),
    }
}

// ---------- Updates (🌐, nur nach Zustimmung bzw. auf Knopfdruck) ----------
// Neue Versionen liegen als GitHub-Release in SkaFUU/Unforget (latest.json + Update-Paket).
// Installiert wird nur, was mit dem geheimen Schluessel des Herausgebers signiert ist (pubkey in tauri.conf.json).
// UNFORGET_UPDATE_URL: andere Adresse fuer latest.json (zum Testen).
#[cfg(desktop)]
fn updater(app: &tauri::AppHandle) -> R<tauri_plugin_updater::Updater> {
    use tauri_plugin_updater::UpdaterExt;
    let mut b = app.updater_builder();
    if let Ok(u) = std::env::var("UNFORGET_UPDATE_URL") {
        b = b.endpoints(vec![u.parse().map_err(err)?]).map_err(err)?;
    }
    b.build().map_err(err)
}

#[derive(serde::Serialize)]
struct UpdateInfo {
    version: String,
    current: String,
    notes: Option<String>,
    date: Option<String>,
}

#[cfg(desktop)]
#[tauri::command]
async fn update_check(app: tauri::AppHandle) -> R<Option<UpdateInfo>> {
    if is_test_build(&app) {
        return Ok(None);
    }
    let u = updater(&app)?.check().await.map_err(|e| format!("Update-Prüfung fehlgeschlagen: {e}"))?;
    Ok(u.map(|u| UpdateInfo { version: u.version.clone(), current: u.current_version.clone(), notes: u.body.clone(), date: u.date.map(|d| d.to_string()) }))
}

/// Herunterladen (Fortschritt als "update-progress"), Signatur pruefen, Installer starten. Unforget wird dafuer beendet.
#[cfg(desktop)]
#[tauri::command]
async fn update_install(app: tauri::AppHandle) -> R<()> {
    if is_test_build(&app) {
        return Err("Testbuild: kein Update".into());
    }
    let Some(u) = updater(&app)?.check().await.map_err(err)? else { return Err("Kein Update gefunden.".into()) };
    let done = std::sync::atomic::AtomicU64::new(0);
    let a = app.clone();
    u.download_and_install(
        |n, total| {
            let d = done.fetch_add(n as u64, std::sync::atomic::Ordering::Relaxed) + n as u64;
            let _ = a.emit("update-progress", (d, total));
        },
        || {},
    )
    .await
    .map_err(|e| format!("Update fehlgeschlagen: {e}"))?;
    app.restart();
}

// Handy: neue Versionen kommen als APK (Download aus dem Release); hier keine Pruefung im Programm
#[cfg(mobile)]
#[tauri::command]
async fn update_check() -> R<Option<UpdateInfo>> {
    Ok(None)
}
#[cfg(mobile)]
#[tauri::command]
async fn update_install() -> R<()> {
    Err("Auf dem Handy wird Unforget über eine neue App-Version aktualisiert.".into())
}

// ---------- Teilen an andere Apps ----------
/// Fotos an andere Apps geben: Handy = Teilen-Menue von Android, PC = Teilen-Fenster von Windows
#[tauri::command]
async fn share_files(app: tauri::AppHandle, window: tauri::Window, ids: Vec<i64>, title: String) -> R<()> {
    let a = ufapp(&app);
    let paths = uf_core::share::paths_of(&a.state::<AppState>().db.conn().map_err(err)?, &ids).map_err(err)?;
    if paths.is_empty() {
        return Err("Keine Datei zum Teilen".into());
    }
    #[cfg(target_os = "android")]
    {
        let _ = (&app, &window);
        let h = uf_app::MEDIA.get().ok_or("Plugin fehlt")?;
        let list: Vec<String> = paths.iter().map(|p| p.to_string_lossy().to_string()).collect();
        return h.run_mobile_plugin::<serde_json::Value>("shareFiles", serde_json::json!({ "paths": list, "title": title })).map(|_| ()).map_err(err);
    }
    #[cfg(windows)]
    {
        // Dateien im Hintergrund vorbereiten, das Fenster im UI-Thread zeigen
        let files = tauri::async_runtime::spawn_blocking(move || uf_core::platform::windows::share_load(&paths)).await.map_err(err)?.map_err(err)?;
        let hwnd = window.hwnd().map_err(err)?.0 as isize;
        let (tx, rx) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || {
            let _ = tx.send(uf_core::platform::windows::share_show(hwnd, files, &title).map_err(|e| e.to_string()));
        })
        .map_err(err)?;
        return tauri::async_runtime::spawn_blocking(move || rx.recv_timeout(std::time::Duration::from_secs(10)).map_err(|_| "Teilen-Fenster antwortet nicht".to_string())?)
            .await
            .map_err(err)?;
    }
    #[allow(unreachable_code)]
    {
        let _ = (app, window, title);
        Err("Teilen gibt es hier nicht".into())
    }
}

// Anfragen an das uf-Protokoll laufen auf einem eigenen Pool, damit viele Kacheln gleichzeitig die
// Oberflaeche nicht blockieren und nicht hundert Threads auf einmal Vorschaubilder rechnen
fn proto_pool() -> &'static rayon::ThreadPool {
    static P: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
    P.get_or_init(|| rayon::ThreadPoolBuilder::new().num_threads(if cfg!(mobile) { 3 } else { 6 }).thread_name(|i| format!("uf-proto-{i}")).build().unwrap())
}

/// Dateien aus „Dateien“, die woanders liegen (warten meist aufs Netz, rechnen wenig)
fn fern_pool() -> &'static rayon::ThreadPool {
    static P: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
    P.get_or_init(|| rayon::ThreadPoolBuilder::new().num_threads(6).thread_name(|i| format!("uf-fern-{i}")).build().unwrap())
}

/// eine Anfrage an das uf-Protokoll beantworten
fn serve(app: uf_app::AppHandle, req: tauri::http::Request<Vec<u8>>, responder: tauri::UriSchemeResponder) {
    // Bilder ueber die Warteschlange (neueste zuerst, veraltete verwerfen), Dateien direkt
    if uf_app::protoqueue::queued(req.uri().path()) {
        uf_app::protoqueue::push(app, req, Box::new(move |r| responder.respond(r)));
        return;
    }
    // 0.4 Dateien ansehen: Dateien, die woanders liegen (Netzlaufwerk, PC/Server, Handy) – eigener Vorrat,
    // ein langsames Netz hält die Bilder der Bibliothek nicht auf
    let pool = if uf_app::protocol::remote_kind(req.uri().path()) { fern_pool() } else { proto_pool() };
    pool.spawn(move || {
        let state = app.state::<AppState>();
        responder.respond(uf_app::protocol::handle(&state, &req));
    });
}

/// Android: Dekodierer des Systems (MediaPlugin.kt) fuer Video-Standbilder und HEIC/AVIF in den Kern einhaengen
#[cfg(target_os = "android")]
fn media_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("ufmedia")
        .setup(|_app, api| {
            let h = api.register_android_plugin("com.skafuu.unforget", "MediaPlugin")?;
            // fuer uf-app (Dateizugriff, Ordnerliste, Teilen …): Aufruf mit Namen und JSON
            let h1 = h.clone();
            let _ = uf_app::MEDIA.set(uf_app::host::Media(Box::new(move |cmd, args| h1.run_mobile_plugin::<Value>(cmd, args).map_err(|e| e.to_string()))));
            uf_core::platform::set_system_decoder(Box::new(move |src, dst, size| {
                #[derive(serde::Serialize)]
                struct Args {
                    src: String,
                    dst: String,
                    size: u32,
                }
                let a = Args { src: src.to_string_lossy().into(), dst: dst.to_string_lossy().into(), size };
                // mit Zeitlimit: haengt der Dekodierer des Systems (z. B. bei einer kaputten Datei), wartet der
                // Bild-Faden nicht ewig – die Kachel bekommt einen Fehler und wird spaeter neu versucht
                let (tx, rx) = std::sync::mpsc::channel();
                let h2 = h.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(h2.run_mobile_plugin::<serde_json::Value>("decode", a).map(|_| ()).map_err(|e| e.to_string()));
                });
                match rx.recv_timeout(std::time::Duration::from_secs(12)) {
                    Ok(r) => r,
                    Err(_) => {
                        uf_core::uflog!("vorschau", "Dekodierer des Systems: Zeitlimit 12 s ueberschritten");
                        Err("Zeitlimit beim Dekodieren".into())
                    }
                }
            }));
            Ok(())
        })
        .build()
}

// ---------- Windows im Hintergrund (tray.rs) ----------
/// Statuszeile der Oberfläche -> Text am Symbol in der Taskleiste
#[tauri::command]
async fn tray_status(app: tauri::AppHandle, text: String) -> R<()> {
    #[cfg(desktop)]
    tray::status(&app, &text);
    let _ = (&app, &text);
    Ok(())
}

/// Nach der Frage beim ersten Schließen bzw. aus den Einstellungen: Fenster in den Hintergrund oder beenden
#[tauri::command]
async fn bg_apply(app: tauri::AppHandle, hide: bool) -> R<()> {
    if hide {
        if let Some(w) = app.get_window("main") {
            w.hide().map_err(err)?;
            uf_core::uflog!("fenster", "in den Hintergrund");
        }
    } else {
        app.exit(0);
    }
    Ok(())
}

/// Beenden (tray.rs ask_quit): Oberfläche hört zu
#[tauri::command]
async fn quit_ready() {
    #[cfg(desktop)]
    tray::quit_ready();
}
#[tauri::command]
async fn quit_ack(app: tauri::AppHandle, open: bool) {
    #[cfg(desktop)]
    tray::quit_ack(&app, open);
    let _ = (&app, open);
}
/// Änderungen in der Server-Ansicht? true = beenden ok
#[tauri::command]
async fn quit_srv(app: tauri::AppHandle) -> R<bool> {
    #[cfg(desktop)]
    return tauri::async_runtime::spawn_blocking(move || tray::quit_srv(&app, SRV)).await.map_err(err);
    #[allow(unreachable_code)]
    {
        let _ = app;
        Ok(true)
    }
}

#[tauri::command]
async fn autostart_get(app: tauri::AppHandle) -> R<bool> {
    // Testbuild: der Eintrag gehört der echten App
    if is_test_build(&app) {
        return Ok(false);
    }
    #[cfg(desktop)]
    return Ok(tray::autostart_get());
    #[allow(unreachable_code)]
    Ok(false)
}

#[tauri::command]
async fn autostart_set(app: tauri::AppHandle, on: bool) -> R<()> {
    if is_test_build(&app) {
        return Err("Testbuild: kein Autostart".into());
    }
    #[cfg(desktop)]
    return tray::autostart_set(on);
    #[allow(unreachable_code)]
    {
        let _ = on;
        Err("Nur am PC".into())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(target_os = "android")]
    let builder = builder.plugin(media_plugin());
    // Updates ueber den Updater nur am PC (am Handy: neue App-Version)
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    // „Öffnen mit“ am PC: laeuft Unforget schon, zeigt der zweite Start die Datei dort (im selben Fenster).
    // Nicht fuer Testinstanzen mit eigenem Datenordner (UNFORGET_DATA) – die sollen nie an die echte App weiterreichen.
    #[cfg(desktop)]
    // UNFORGET_TEST_SINGLE: Test der Weitergabe (1.2.13 Zeitmessung) – nur mit eigener Test-ID, die nie die echte App trifft
    let builder = if std::env::var_os("UNFORGET_DATA").is_none() || std::env::var_os("UNFORGET_TEST_SINGLE").is_some() {
        builder.plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            if uf_app::cmd::ext::queue(argv.into_iter().skip(1)) {
                let _ = app.emit("ext-open", ());
            }
            // nur eine Instanz: der zweite Start holt das (evtl. im Hintergrund laufende) Fenster nach vorn
            tray::show(app);
        }))
    } else {
        builder
    };
    // Datei als Startargument (PC: „Öffnen mit → Unforget“)
    #[cfg(desktop)]
    uf_app::cmd::ext::queue(std::env::args().skip(1));
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .register_asynchronous_uri_scheme_protocol("uf", |ctx, req, responder| {
            if !started(ctx.app_handle()) {
                let w = ctx.app_handle().clone();
                std::thread::spawn(move || {
                    if wait_started(&w) {
                        serve(ufapp(&w), req, responder);
                    } // sonst faellt der Responder weg, das Bild gilt als nicht geladen
                });
                return;
            }
            serve(ufapp(ctx.app_handle()), req, responder);
        })
        .setup(|app| {
            let host = Arc::new(TauriHost(app.handle().clone()));
            // Android: lief das Sichern im Hintergrund schon (ohne Fenster gestartet), dieselbe App übernehmen –
            // nur die Hülle wechselt (Ereignisse gehen jetzt an die Oberfläche)
            // faehrt sie gerade erst hoch, wartet start; war sie gescheitert, versucht es das Fenster neu
            let a = uf_app::AppHandle::global_or_new(host.clone());
            app.manage(a.clone());
            if !a.start(host.clone(), uf_app::init)? {
                a.set_host(host);
                uf_core::uflog!("start", "Oberflaeche uebernimmt die laufende Sicherung");
            }
            #[cfg(desktop)]
            tray::setup(app.handle())?;
            #[cfg(desktop)]
            srvcopy::cleanup(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| {
            // Fenster schließen: im Hintergrund weiterlaufen (Einstellung „bgRun“), einmal fragen oder beenden
            #[cfg(desktop)]
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" && tray::on_close(window) {
                    api.prevent_close();
                }
            }
            // 1.2.2: Server-Ansicht wächst mit dem Fenster
            #[cfg(desktop)]
            if matches!(event, tauri::WindowEvent::Resized(_) | tauri::WindowEvent::ScaleFactorChanged { .. }) && window.label() == "main" {
                if let Some(v) = window.app_handle().get_webview(SRV) {
                    let (pos, size) = srv_bounds(window);
                    let _ = v.set_position(pos);
                    let _ = v.set_size(size);
                }
            }
            let _ = (window, event);
        })
        .invoke_handler(tauri::generate_handler![uf, test_build, update_check, update_install, share_files, tray_status, bg_apply, quit_ready, quit_ack, quit_srv, autostart_get, autostart_set])
        .run(tauri::generate_context!())
        .expect("Unforget konnte nicht starten");
}
