// 1.3 Cast: eine Sitzung mit einem Fernseher (CASTV2 über TLS, Port 8009). Ein eigener Faden je Fernseher:
// liest mit kurzer Wartezeit, nimmt dazwischen Befehle aus dem Kanal, schickt alle 5 s PING. Kommt 15 s nichts
// mehr (Fernseher aus, WLAN weg) oder schließt der Fernseher die App, endet die Sitzung sauber: Marken ungültig,
// Zustand „beendet“, Faden weg – es bleibt nichts hängen.
// Ablauf: CONNECT an receiver-0 → LAUNCH Standard-Medienempfänger → RECEIVER_STATUS (transportId) → CONNECT an
// die App → LOAD je Foto/Video. Diashow: Bilder nach n Sekunden, Videos nach dem Ende (idleReason FINISHED).
use super::proto::{self, Msg};
use super::{media, mdns::Device};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const PING_EVERY: Duration = Duration::from_secs(5);
pub const DEAD_AFTER: Duration = Duration::from_secs(15);
const LAUNCH_WAIT: Duration = Duration::from_secs(25);
/// Videos, die der Fernseher nicht kann: so lange steht der Hinweis, dann geht die Diashow weiter
const SKIP_AFTER: Duration = Duration::from_secs(4);

// Texte (Oberfläche übersetzt sie über T(), i18n.js)
pub const E_CONNECT: &str = "Der Fernseher antwortet nicht.";
pub const E_LOST: &str = "Verbindung zum Fernseher verloren.";
pub const E_CLOSED: &str = "Der Fernseher hat die Wiedergabe beendet.";
pub const E_LAUNCH: &str = "Der Fernseher kann die Wiedergabe nicht starten.";
pub const E_VIDEO: &str = "Dieses Video kann der Fernseher nicht abspielen (Format, z. B. HEVC).";
pub const E_IMAGE: &str = "Dieses Bild konnte der Fernseher nicht laden.";

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: i64,
    pub video: bool,
    /// Endung des Originals (für den Inhaltstyp)
    pub ext: String,
    pub title: String,
}

#[derive(Debug, Clone)]
pub enum Cmd {
    Load { items: Vec<Item>, idx: usize, slideshow: u32 },
    Play,
    Pause,
    Next,
    Prev,
    /// Diashow: Sekunden je Bild (0 = aus)
    Slideshow(u32),
    Stop,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub device: String,
    pub device_name: String,
    /// connecting | loading | playing | paused | buffering | ended
    pub state: String,
    pub idx: usize,
    pub total: usize,
    pub id: Option<i64>,
    pub video: bool,
    pub title: String,
    pub slideshow: u32,
    /// Hinweis zum aktuellen Foto/Video oder Grund des Endes (Text aus E_…)
    pub error: Option<String>,
    /// Konto, das die Sitzung gestartet hat (Server; None = App selbst)
    pub owner: Option<i64>,
    /// Sitzungsnummer
    pub session: u64,
    /// Stand (steigt bei jeder Änderung, über alle Sitzungen): die Oberfläche verwirft ältere Stände
    pub rev: u64,
}

static LAST_REV: AtomicU64 = AtomicU64::new(0);

/// steigend, beginnt bei der Uhrzeit (µs): nach einem Neustart des Servers nicht kleiner als vorher in der Oberfläche
fn next_rev() -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros() as u64).unwrap_or(0);
    let prev = LAST_REV.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |l| Some(l.max(now) + 1)).unwrap_or(0);
    prev.max(now) + 1
}

pub type OnChange = Arc<dyn Fn(&Status) + Send + Sync>;

pub struct Handle {
    pub session: u64,
    pub owner: Option<i64>,
    pub tx: Sender<Cmd>,
    pub status: Arc<Mutex<Status>>,
    pub alive: Arc<AtomicBool>,
}

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

/// Sitzung starten. media_base: http://<eigene IP>:<Port> (None = aus der Verbindung zum Fernseher bestimmen)
pub fn start(dev: Device, owner: Option<i64>, media_base: Option<String>, on_change: OnChange) -> Handle {
    let session = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = std::sync::mpsc::channel();
    let status = Arc::new(Mutex::new(Status { device: dev.id.clone(), device_name: dev.name.clone(), state: "connecting".into(), owner, session, rev: next_rev(), ..Default::default() }));
    let alive = Arc::new(AtomicBool::new(true));
    let (st, al) = (status.clone(), alive.clone());
    let _ = std::thread::Builder::new().name("uf-cast".into()).spawn(move || {
        let mut s = Sess { dev, rx, status: st.clone(), on_change: on_change.clone(), session, media_base, ..Sess::default_parts() };
        let why = s.run().err();
        media::revoke_session(session);
        let mut x = st.lock();
        x.state = "ended".into();
        if why.is_some() {
            x.error = why;
        }
        x.rev = next_rev();
        let snap = x.clone();
        drop(x);
        al.store(false, Ordering::Relaxed);
        on_change(&snap);
    });
    Handle { session, owner, tx, status, alive }
}

type Tls = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

/// Cast-Geräte haben selbst ausgestellte Zertifikate: jedes annehmen, die Handshake-Signatur aber prüfen
#[derive(Debug)]
struct AnyCert(Arc<rustls::crypto::CryptoProvider>);
impl rustls::client::danger::ServerCertVerifier for AnyCert {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &rustls::pki_types::CertificateDer<'_>, d: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &rustls::pki_types::CertificateDer<'_>, d: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// TLS-Verbindung zum Fernseher
pub fn connect(dev: &Device) -> Result<Tls, String> {
    let addr: SocketAddr = (dev.ip.as_str(), dev.port).to_socket_addrs().ok().and_then(|mut a| a.next()).ok_or(E_CONNECT)?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|_| E_CONNECT.to_string())?;
    let _ = tcp.set_nodelay(true);
    tcp.set_read_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
    tcp.set_write_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
    let prov = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(prov.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyCert(prov)))
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::IpAddress(addr.ip().into());
    let conn = rustls::ClientConnection::new(Arc::new(cfg), name).map_err(|e| e.to_string())?;
    let mut tls = rustls::StreamOwned::new(conn, tcp);
    while tls.conn.is_handshaking() {
        tls.conn.complete_io(&mut tls.sock).map_err(|_| E_CONNECT.to_string())?;
    }
    tls.sock.set_read_timeout(Some(Duration::from_millis(200))).map_err(|e| e.to_string())?;
    Ok(tls)
}

struct Sess {
    dev: Device,
    rx: Receiver<Cmd>,
    status: Arc<Mutex<Status>>,
    on_change: OnChange,
    session: u64,
    media_base: Option<String>,
    req: u64,
    /// App am Fernseher: transportId, sessionId
    app: Option<(String, String)>,
    media_session: Option<i64>,
    items: Vec<Item>,
    idx: usize,
    slideshow: u32,
    /// Diashow von Hand angehalten (Bilder)
    held: bool,
    /// nächster Schritt der Diashow (Bild) bzw. nach einem Fehler
    next_at: Option<Instant>,
    /// Laden angefordert (requestId), Antwort steht aus
    loading: Option<u64>,
}

impl Sess {
    fn default_parts() -> Sess {
        let (_, rx) = std::sync::mpsc::channel();
        Sess {
            dev: Device { id: String::new(), name: String::new(), model: String::new(), ip: String::new(), port: 8009, manual: false },
            rx,
            status: Default::default(),
            on_change: Arc::new(|_| {}),
            session: 0,
            media_base: None,
            req: 0,
            app: None,
            media_session: None,
            items: vec![],
            idx: 0,
            slideshow: 0,
            held: false,
            next_at: None,
            loading: None,
        }
    }

    fn set(&self, f: impl FnOnce(&mut Status)) {
        let mut s = self.status.lock();
        let before = s.clone();
        f(&mut s);
        if *s != before {
            s.rev = next_rev();
            let snap = s.clone();
            drop(s);
            (self.on_change)(&snap);
        }
    }

    fn send(&mut self, tls: &mut Tls, dest: &str, ns: &str, mut payload: Value) -> Result<u64, String> {
        self.req += 1;
        if payload.get("requestId").is_some() {
            payload["requestId"] = self.req.into();
        }
        let m = Msg { source: "sender-0".into(), dest: dest.into(), ns: ns.into(), payload: payload.to_string() };
        tls.write_all(&proto::encode(&m)).and_then(|_| tls.flush()).map_err(|_| E_LOST.to_string())?;
        Ok(self.req)
    }

    fn run(&mut self) -> Result<(), String> {
        let mut tls = connect(&self.dev)?;
        let base = match self.media_base.clone() {
            Some(b) => b,
            None => media::base_for(tls.sock.peer_addr().map_err(|e| e.to_string())?.ip())?,
        };
        self.send(&mut tls, "receiver-0", proto::NS_CONN, json!({"type": "CONNECT"}))?;
        self.send(&mut tls, "receiver-0", proto::NS_RECEIVER, json!({"type": "LAUNCH", "appId": proto::DEFAULT_APP, "requestId": 0}))?;
        let started = Instant::now();
        let (mut last_rx, mut last_ping) = (Instant::now(), Instant::now());
        let mut buf: Vec<u8> = vec![];
        let mut rb = [0u8; 16 * 1024];
        loop {
            // Befehle der Oberfläche
            loop {
                match self.rx.try_recv() {
                    Ok(Cmd::Stop) => {
                        if let Some((_, sid)) = self.app.clone() {
                            let _ = self.send(&mut tls, "receiver-0", proto::NS_RECEIVER, json!({"type": "STOP", "sessionId": sid, "requestId": 0}));
                        }
                        let _ = self.send(&mut tls, "receiver-0", proto::NS_CONN, json!({"type": "CLOSE"}));
                        let _ = tls.conn.send_close_notify();
                        let _ = tls.conn.complete_io(&mut tls.sock);
                        return Ok(());
                    }
                    Ok(c) => self.command(&mut tls, &base, c)?,
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    // niemand fragt mehr (App beendet): Fernseher in Ruhe lassen, Verbindung zu
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return Ok(()),
                }
            }
            // lesen (kurz warten)
            match tls.read(&mut rb) {
                Ok(0) => return Err(E_LOST.into()),
                Ok(n) => {
                    buf.extend_from_slice(&rb[..n]);
                    last_rx = Instant::now();
                    for m in proto::take_frames(&mut buf)? {
                        self.message(&mut tls, &base, m)?;
                    }
                }
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => return Err(E_LOST.into()),
            }
            if last_ping.elapsed() >= PING_EVERY {
                last_ping = Instant::now();
                self.send(&mut tls, "receiver-0", proto::NS_HEARTBEAT, json!({"type": "PING"}))?;
            }
            if last_rx.elapsed() >= DEAD_AFTER {
                return Err(E_LOST.into());
            }
            if self.app.is_none() && started.elapsed() >= LAUNCH_WAIT {
                return Err(E_LAUNCH.into());
            }
            if let Some(t) = self.next_at {
                if Instant::now() >= t && !self.held {
                    self.next_at = None;
                    self.step(&mut tls, &base, 1, true)?;
                }
            }
        }
    }

    /// weiter/zurück; wrap: am Ende von vorn (Diashow)
    fn step(&mut self, tls: &mut Tls, base: &str, dir: i64, wrap: bool) -> Result<(), String> {
        let n = self.items.len() as i64;
        if n == 0 {
            return Ok(());
        }
        let mut i = self.idx as i64 + dir;
        if i < 0 || i >= n {
            if !wrap {
                return Ok(());
            }
            i = i.rem_euclid(n);
        }
        self.idx = i as usize;
        self.load(tls, base)
    }

    fn load(&mut self, tls: &mut Tls, base: &str) -> Result<(), String> {
        let Some((tid, sid)) = self.app.clone() else { return Ok(()) };
        let Some(it) = self.items.get(self.idx).cloned() else { return Ok(()) };
        let token = media::grant(it.id, it.video, self.session);
        let ext = if it.video { if it.ext.is_empty() { "mp4".to_string() } else { it.ext.clone() } } else { "jpg".to_string() };
        let url = format!("{base}/cast/{token}/{}.{ext}", it.id);
        let meta = if it.video { json!({"metadataType": 0, "title": it.title}) } else { json!({"metadataType": 4, "title": it.title}) };
        let r = self.send(
            tls,
            &tid,
            proto::NS_MEDIA,
            json!({"type": "LOAD", "requestId": 0, "sessionId": sid, "autoplay": true, "currentTime": 0,
                   "media": {"contentId": url, "contentUrl": url, "streamType": "BUFFERED", "contentType": media::content_type(&it.ext, it.video), "metadata": meta}}),
        )?;
        self.loading = Some(r);
        self.media_session = None;
        // Bilder: Diashow-Zeit ab jetzt (Laden zählt mit, so bleibt der Takt gleichmäßig)
        self.next_at = (!it.video && self.slideshow > 0 && self.items.len() > 1).then(|| Instant::now() + Duration::from_secs(self.slideshow as u64));
        let (idx, total, slide) = (self.idx, self.items.len(), self.slideshow);
        self.set(|s| {
            s.state = "loading".into();
            s.idx = idx;
            s.total = total;
            s.id = Some(it.id);
            s.video = it.video;
            s.title = it.title.clone();
            s.slideshow = slide;
            s.error = None;
        });
        Ok(())
    }

    fn media_cmd(&mut self, tls: &mut Tls, ty: &str) -> Result<(), String> {
        if let (Some((tid, _)), Some(ms)) = (self.app.clone(), self.media_session) {
            self.send(tls, &tid, proto::NS_MEDIA, json!({"type": ty, "mediaSessionId": ms, "requestId": 0}))?;
        }
        Ok(())
    }

    fn command(&mut self, tls: &mut Tls, base: &str, c: Cmd) -> Result<(), String> {
        let video = self.items.get(self.idx).map(|i| i.video).unwrap_or(false);
        match c {
            Cmd::Load { items, idx, slideshow } => {
                self.idx = idx.min(items.len().saturating_sub(1));
                self.items = items;
                self.slideshow = slideshow;
                self.held = false;
                self.load(tls, base)?;
            }
            Cmd::Next => self.step(tls, base, 1, self.slideshow > 0)?,
            Cmd::Prev => self.step(tls, base, -1, self.slideshow > 0)?,
            Cmd::Pause => {
                self.held = true;
                if video {
                    self.media_cmd(tls, "PAUSE")?;
                } else {
                    self.set(|s| s.state = "paused".into());
                }
            }
            Cmd::Play => {
                self.held = false;
                if video {
                    self.media_cmd(tls, "PLAY")?;
                } else {
                    if self.slideshow > 0 && self.next_at.is_none() {
                        self.next_at = Some(Instant::now() + Duration::from_secs(self.slideshow as u64));
                    }
                    self.set(|s| s.state = "playing".into());
                }
            }
            Cmd::Slideshow(secs) => {
                self.slideshow = secs;
                self.held = false;
                self.next_at = (secs > 0 && !video && self.items.len() > 1).then(|| Instant::now() + Duration::from_secs(secs as u64));
                self.set(|s| s.slideshow = secs);
            }
            Cmd::Stop => {}
        }
        Ok(())
    }

    fn message(&mut self, tls: &mut Tls, base: &str, m: Msg) -> Result<(), String> {
        let v: Value = serde_json::from_str(&m.payload).unwrap_or(Value::Null);
        let ty = v.get("type").and_then(Value::as_str).unwrap_or_default();
        match (m.ns.as_str(), ty) {
            (proto::NS_HEARTBEAT, "PING") => {
                self.send(tls, &m.source, proto::NS_HEARTBEAT, json!({"type": "PONG"}))?;
            }
            (proto::NS_CONN, "CLOSE") => {
                // App am Fernseher geschlossen (Zurück-Taste, anderer Sender) bzw. das Gerät trennt
                if m.source == "receiver-0" || self.app.as_ref().map(|a| a.0 == m.source).unwrap_or(false) {
                    return Err(E_CLOSED.into());
                }
            }
            (proto::NS_RECEIVER, "RECEIVER_STATUS") => {
                let apps = v.pointer("/status/applications").and_then(Value::as_array).cloned().unwrap_or_default();
                let ours = apps.iter().find(|a| a.get("appId").and_then(Value::as_str) == Some(proto::DEFAULT_APP));
                match (ours, self.app.clone()) {
                    (Some(a), None) => {
                        let tid = a.get("transportId").and_then(Value::as_str).unwrap_or_default().to_string();
                        let sid = a.get("sessionId").and_then(Value::as_str).unwrap_or_default().to_string();
                        if tid.is_empty() {
                            return Ok(());
                        }
                        self.app = Some((tid.clone(), sid));
                        self.send(tls, &tid, proto::NS_CONN, json!({"type": "CONNECT"}))?;
                        self.load(tls, base)?;
                    }
                    (Some(a), Some((_, sid))) => {
                        // gleiche App, aber neue Sitzung (jemand anderes hat sie neu gestartet): wir sind raus
                        if a.get("sessionId").and_then(Value::as_str) != Some(sid.as_str()) {
                            return Err(E_CLOSED.into());
                        }
                    }
                    // unsere App läuft nicht mehr (anderes Programm am Fernseher)
                    (None, Some(_)) => return Err(E_CLOSED.into()),
                    (None, None) => {}
                }
            }
            (proto::NS_RECEIVER, "LAUNCH_ERROR") => return Err(E_LAUNCH.into()),
            (proto::NS_MEDIA, "MEDIA_STATUS") => {
                let Some(st) = v.get("status").and_then(Value::as_array).and_then(|a| a.first()).cloned() else { return Ok(()) };
                if let Some(ms) = st.get("mediaSessionId").and_then(Value::as_i64) {
                    self.media_session = Some(ms);
                }
                if v.get("requestId").and_then(Value::as_u64).is_some_and(|r| Some(r) == self.loading) {
                    self.loading = None;
                }
                let ps = st.get("playerState").and_then(Value::as_str).unwrap_or_default();
                let video = self.items.get(self.idx).map(|i| i.video).unwrap_or(false);
                // Bilder: der Receiver meldet je nach Gerät PLAYING oder PAUSED – maßgeblich ist nur, ob von Hand angehalten
                let img = if self.held { "paused" } else { "playing" };
                match ps {
                    "PLAYING" | "PAUSED" if !video => self.set(|s| s.state = img.into()),
                    "PLAYING" => self.set(|s| s.state = "playing".into()),
                    "PAUSED" => self.set(|s| s.state = "paused".into()),
                    "BUFFERING" => self.set(|s| s.state = "buffering".into()),
                    "IDLE" => match st.get("idleReason").and_then(Value::as_str) {
                        Some("FINISHED") if video && self.slideshow > 0 && !self.held => self.step(tls, base, 1, true)?,
                        Some("FINISHED") => self.set(|s| s.state = "paused".into()),
                        Some("ERROR") => self.failed(video),
                        _ => {}
                    },
                    _ => {}
                }
            }
            (proto::NS_MEDIA, "LOAD_FAILED" | "LOAD_CANCELLED" | "INVALID_REQUEST") => {
                if ty != "LOAD_CANCELLED" {
                    let video = self.items.get(self.idx).map(|i| i.video).unwrap_or(false);
                    self.failed(video);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Foto/Video geht nicht: Hinweis zeigen, in der Diashow nach kurzer Zeit weiter
    fn failed(&mut self, video: bool) {
        self.loading = None;
        if self.slideshow > 0 && self.items.len() > 1 {
            self.next_at = Some(Instant::now() + SKIP_AFTER);
        }
        self.set(|s| {
            s.state = "paused".into();
            s.error = Some(if video { E_VIDEO } else { E_IMAGE }.into());
        });
    }
}
