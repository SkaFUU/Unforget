// Huelle der App (0.3.0, Server-Edition): Die Befehle in uf-app kennen nur dieses kleine Gegenueber, nicht Tauri.
// Tauri (PC, Handy) und unforget-server (Linux, Browser) setzen je einen `Host` ein. Die Namen bilden das bisher
// benutzte Stueck von Tauri nach (`AppHandle`, `State`, `emit`, `state`, `path`, `package_info`, `restart`), damit
// der Code der Befehle gleich bleiben kann.
use serde::Serialize;
use serde_json::Value;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};

pub type CmdFuture = Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;

/// Was die Huelle bereitstellt
pub trait Host: Send + Sync + 'static {
    /// Ereignis an die Oberflaeche (Tauri: event; Server: Server-Sent Events)
    fn emit(&self, event: &str, payload: Value);
    fn app_data_dir(&self) -> std::io::Result<PathBuf>;
    fn app_local_data_dir(&self) -> std::io::Result<PathBuf>;
    fn app_cache_dir(&self) -> std::io::Result<PathBuf>;
    /// Ordner mit den Ressourcen des Programms (Modelle, PDFium, Lizenzen); None = beim Entwickeln
    fn resource_dir(&self) -> std::io::Result<PathBuf>;
    fn version(&self) -> String;
    /// Programm neu starten (nach dem Verlegen der Datenbank u. a.)
    fn restart(&self) -> ! {
        std::process::exit(0)
    }
    /// Fortschritt in der Taskleiste (PC); sonst nichts
    fn taskbar(&self, _frac: Option<f64>, _waiting: bool) {}
    /// Meldung des Systems (PC); sonst nichts
    fn notify(&self, _title: &str, _body: &str) {}
    /// 1.2.2: der Server im Hauptfenster (Windows-App) – eigene Ansicht unter der Leiste oben (`top` = deren Höhe),
    /// ohne Zugriff auf die App. None = ausblenden („Dieses Gerät“).
    fn server_view(&self, _url: Option<&str>, _top: f64) -> Result<(), String> {
        Err("Nur in der Windows-App".into())
    }
    /// Server-Edition: Funktionen, die es nur mit eigenem Bildschirm gibt (Explorer, Standardprogramm …), sind aus
    fn headless(&self) -> bool {
        false
    }
}

/// Die App: Huelle + Zustand (billig zu klonen). Die Huelle laesst sich tauschen (Android 0.3.0: das Sichern im
/// Hintergrund startet die App ohne Fenster; oeffnet man Unforget dann, uebernimmt die Tauri-Huelle dieselbe App –
/// es laeuft nie zweimal dieselbe Datenbank mit zwei Abgleichen im selben Prozess).
#[derive(Clone)]
pub struct AppHandle {
    host: Arc<parking_lot::RwLock<Arc<dyn Host>>>,
    state: Arc<OnceLock<crate::AppState>>,
    starting: Arc<parking_lot::Mutex<()>>,
}

/// die App dieses Prozesses (gesetzt von init)
static GLOBAL: OnceLock<AppHandle> = OnceLock::new();

impl AppHandle {
    pub fn new(host: Arc<dyn Host>) -> AppHandle {
        AppHandle { host: Arc::new(parking_lot::RwLock::new(host)), state: Arc::new(OnceLock::new()), starting: Default::default() }
    }
    pub fn host(&self) -> Arc<dyn Host> {
        self.host.read().clone()
    }
    /// andere Huelle (gilt fuer alle Kopien dieses AppHandle)
    pub fn set_host(&self, host: Arc<dyn Host>) {
        *self.host.write() = host;
    }
    /// die schon laufende App dieses Prozesses (z. B. ohne Fenster gestartet), falls es sie gibt
    pub fn global() -> Option<AppHandle> {
        GLOBAL.get().cloned()
    }
    /// die App dieses Prozesses, notfalls neu angelegt (noch nicht gestartet, siehe start)
    pub fn global_or_new(host: Arc<dyn Host>) -> AppHandle {
        GLOBAL.get_or_init(|| AppHandle::new(host)).clone()
    }
    /// Einmal starten, auch wenn mehrere gleichzeitig kommen (zwei Auftraege von WorkManager, das Fenster): alle warten,
    /// bis der Start fertig ist. War er schon erledigt: Ok(false), die Huelle bleibt. Scheitert er, versucht es der
    /// Naechste wieder.
    pub fn start(&self, host: Arc<dyn Host>, init: impl FnOnce(&AppHandle) -> anyhow::Result<()>) -> anyhow::Result<bool> {
        let _one = self.starting.lock();
        if self.ready() {
            return Ok(false);
        }
        self.set_host(host);
        init(self)?;
        Ok(true)
    }
    pub(crate) fn set_global(&self) {
        let _ = GLOBAL.set(self.clone());
    }
    /// wie Tauri: Ereignis senden (Fehler gibt es hier nicht)
    pub fn emit<S: Serialize>(&self, event: &str, payload: S) -> Result<(), String> {
        self.host().emit(event, serde_json::to_value(payload).unwrap_or(Value::Null));
        Ok(())
    }
    pub fn manage(&self, s: crate::AppState) {
        let _ = self.state.set(s);
    }
    /// fertig gestartet (AppState gesetzt)? Vorher darf niemand state() aufrufen – sonst Abbruch
    pub fn ready(&self) -> bool {
        self.state.get().is_some()
    }
    /// wie Tauri: Zustand der App (nur AppState)
    pub fn state<T: Managed>(&self) -> State<'_, T> {
        State(T::get(self))
    }
    pub fn path(&self) -> Paths {
        Paths(self.host())
    }
    pub fn package_info(&self) -> PackageInfo {
        PackageInfo { version: self.host().version() }
    }
    pub fn restart(&self) -> ! {
        self.host().restart()
    }
    /// wie Tauri: die App selbst (fuer Stellen, die `app.handle()` erwarten)
    pub fn handle(&self) -> &AppHandle {
        self
    }
}

/// Zustand, den `state()` liefern kann
pub trait Managed: Sized + 'static {
    fn get(app: &AppHandle) -> &Self;
}
impl Managed for crate::AppState {
    fn get(app: &AppHandle) -> &Self {
        app.state.get().expect("AppState noch nicht gesetzt")
    }
}

/// wie tauri::State
pub struct State<'a, T>(pub &'a T);
impl<T> std::ops::Deref for State<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0
    }
}
impl<'a, T> State<'a, T> {
    pub fn inner(&self) -> &'a T {
        self.0
    }
}
impl<T> Clone for State<'_, T> {
    fn clone(&self) -> Self {
        State(self.0)
    }
}

pub struct Paths(Arc<dyn Host>);
impl Paths {
    pub fn app_data_dir(&self) -> std::io::Result<PathBuf> {
        self.0.app_data_dir()
    }
    pub fn app_local_data_dir(&self) -> std::io::Result<PathBuf> {
        self.0.app_local_data_dir()
    }
    pub fn app_cache_dir(&self) -> std::io::Result<PathBuf> {
        self.0.app_cache_dir()
    }
    pub fn resource_dir(&self) -> std::io::Result<PathBuf> {
        self.0.resource_dir()
    }
}

pub struct PackageInfo {
    pub version: String,
}

/// wie tauri::async_runtime (eigene tokio-Laufzeit, auch ausserhalb von Tauri)
pub mod async_runtime {
    use std::sync::OnceLock;
    fn rt() -> &'static tokio::runtime::Runtime {
        static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
        RT.get_or_init(|| tokio::runtime::Builder::new_multi_thread().enable_all().thread_name("uf-rt").build().expect("tokio"))
    }
    pub fn spawn_blocking<F, R>(f: F) -> tokio::task::JoinHandle<R>
    where
        F: FnOnce() -> R + Send + 'static,
        R: Send + 'static,
    {
        rt().spawn_blocking(f)
    }
    pub fn spawn<F>(f: F) -> tokio::task::JoinHandle<F::Output>
    where
        F: std::future::Future + Send + 'static,
        F::Output: Send + 'static,
    {
        rt().spawn(f)
    }
    pub fn block_on<F: std::future::Future>(f: F) -> F::Output {
        rt().block_on(f)
    }
}

/// Android: Plugin MediaPlugin.kt (die Tauri-Huelle setzt es; Aufruf mit Namen und JSON). Ohne Fenster (Sichern im
/// Hintergrund) setzt es die Bruecke Bridge.kt ueber JNI; kommt das Fenster dazu, ersetzt das Plugin sie.
pub type MobileCall = dyn Fn(&str, Value) -> Result<Value, String> + Send + Sync;
pub struct Media(pub Box<MobileCall>);
impl Media {
    pub fn run_mobile_plugin<T: serde::de::DeserializeOwned>(&self, cmd: &str, args: impl Serialize) -> Result<T, String> {
        let v = (self.0)(cmd, serde_json::to_value(args).map_err(|e| e.to_string())?)?;
        serde_json::from_value(v).map_err(|e| e.to_string())
    }
}
pub struct MediaSlot(parking_lot::RwLock<Option<Arc<Media>>>);
impl MediaSlot {
    pub fn get(&self) -> Option<Arc<Media>> {
        self.0.read().clone()
    }
    /// setzt bzw. ersetzt (Ergebnis wie bei OnceLock, damit `let _ = MEDIA.set(…)` bleibt)
    pub fn set(&self, m: Media) -> Result<(), Media> {
        *self.0.write() = Some(Arc::new(m));
        Ok(())
    }
}
pub static MEDIA: MediaSlot = MediaSlot(parking_lot::const_rwlock(None));
