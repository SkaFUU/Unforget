// 1.3 Cast: Der Fernseher holt Bilder und Videos per einfachem HTTP – ohne Anmeldung, darum nur über eine
// Zugangsmarke je Foto: http://<eigene IP>:<Port>/cast/<Marke>/<Nummer>.<Endung>
// - Marke: 128 Bit Zufall, gilt für genau ein Foto/Video und eine Cast-Sitzung, höchstens 4 Stunden;
//   beim Beenden der Sitzung sofort ungültig (revoke_session).
// - nur Anfragen aus privaten Netzen (LAN, Loopback); alles andere bekommt 404.
// - eigener kleiner Webserver (Port 47834, belegt → freier Port), für PC, Handy und Server gleich.
use crate::AppState;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const TTL: Duration = Duration::from_secs(4 * 3600);
pub const PORT: u16 = 47834;
/// gleichzeitige Anfragen (Videos fragen Stück für Stück, ein Fernseher hält selten mehr als 2–3 offen)
const MAX_BUSY: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Grant {
    pub asset: i64,
    pub video: bool,
    pub session: u64,
    pub until: Instant,
}

fn table() -> &'static Mutex<HashMap<String, Grant>> {
    static T: OnceLock<Mutex<HashMap<String, Grant>>> = OnceLock::new();
    T.get_or_init(Default::default)
}

/// 128 Bit aus dem Zufall des Systems, als Hex
pub fn new_token() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("Zufall des Systems");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Marke für ein Foto/Video einer Sitzung
pub fn grant(asset: i64, video: bool, session: u64) -> String {
    grant_for(asset, video, session, TTL)
}

pub fn grant_for(asset: i64, video: bool, session: u64, ttl: Duration) -> String {
    let t = new_token();
    let mut m = table().lock();
    let now = Instant::now();
    m.retain(|_, g| g.until > now);
    m.insert(t.clone(), Grant { asset, video, session, until: now + ttl });
    t
}

/// alle Marken einer Sitzung ungültig machen
pub fn revoke_session(session: u64) {
    table().lock().retain(|_, g| g.session != session);
}

/// Marke prüfen: gültig, nicht abgelaufen, und für genau dieses Foto
pub fn lookup(token: &str, asset: i64) -> Option<Grant> {
    let mut m = table().lock();
    let g = m.get(token)?.clone();
    if g.until <= Instant::now() {
        m.remove(token);
        return None;
    }
    (g.asset == asset).then_some(g)
}

/// LAN, Loopback, Link-Local (auch IPv4 in IPv6)
pub fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_loopback() || v.is_link_local(),
        IpAddr::V6(v) => match v.to_ipv4_mapped() {
            Some(v4) => private(IpAddr::V4(v4)),
            None => v.is_loopback() || (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80,
        },
    }
}

/// eigene Adresse in Richtung Fernseher (über welche Schnittstelle der Weg dorthin geht; es wird nichts gesendet)
pub fn local_ip_towards(tv: IpAddr) -> Option<IpAddr> {
    let s = UdpSocket::bind(if tv.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).ok()?;
    s.connect((tv, 8009)).ok()?;
    s.local_addr().ok().map(|a| a.ip())
}

/// Port des Medien-Servers (beim ersten Aufruf gestartet)
pub fn port() -> Result<u16, String> {
    static P: OnceLock<Mutex<Option<u16>>> = OnceLock::new();
    let mut p = P.get_or_init(Default::default).lock();
    if let Some(n) = *p {
        return Ok(n);
    }
    let srv = tiny_http::Server::http(("0.0.0.0", PORT)).or_else(|_| tiny_http::Server::http("0.0.0.0:0")).map_err(|e| format!("Cast: Webserver startet nicht ({e})"))?;
    let n = srv.server_addr().to_ip().map(|a| a.port()).ok_or("Cast: Webserver ohne Port")?;
    std::thread::Builder::new().name("uf-cast-http".into()).spawn(move || serve(srv)).map_err(|e| e.to_string())?;
    *p = Some(n);
    Ok(n)
}

/// Basis-Adresse für den Fernseher (http://<eigene IP>:<Port>)
pub fn base_for(tv: IpAddr) -> Result<String, String> {
    let ip = local_ip_towards(tv).ok_or("Keine Netzwerkverbindung zum Fernseher.")?;
    let port = port()?;
    Ok(match ip {
        IpAddr::V6(v) => format!("http://[{v}]:{port}"),
        v => format!("http://{v}:{port}"),
    })
}

fn serve(srv: tiny_http::Server) {
    static BUSY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    use std::sync::atomic::Ordering;
    for req in srv.incoming_requests() {
        if BUSY.load(Ordering::Relaxed) >= MAX_BUSY {
            let _ = req.respond(tiny_http::Response::empty(503));
            continue;
        }
        BUSY.fetch_add(1, Ordering::Relaxed);
        let ok = std::thread::Builder::new().name("uf-cast-req".into()).spawn(move || {
            respond(req);
            BUSY.fetch_sub(1, Ordering::Relaxed);
        });
        if ok.is_err() {
            BUSY.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// /cast/<Marke>/<Nummer>.<Endung> → (Marke, Nummer)
pub fn parse_path(path: &str) -> Option<(String, i64)> {
    let rest = path.split('?').next()?.strip_prefix("/cast/")?;
    let (token, file) = rest.split_once('/')?;
    if token.len() != 32 || !token.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let id = file.split('.').next()?.parse().ok()?;
    Some((token.to_string(), id))
}

fn respond(req: tiny_http::Request) {
    let not_found = || tiny_http::Response::from_string("nicht gefunden").with_status_code(404);
    let peer_ok = req.remote_addr().map(|a: &SocketAddr| private(a.ip())).unwrap_or(false);
    let found = if peer_ok && matches!(req.method(), tiny_http::Method::Get | tiny_http::Method::Head) { parse_path(req.url()).and_then(|(t, id)| lookup(&t, id)) } else { None };
    let (Some(g), Some(app)) = (found, crate::AppHandle::global()) else {
        let _ = req.respond(not_found());
        return;
    };
    let state = app.state::<AppState>();
    let range = req.headers().iter().find(|h| h.field.equiv("Range")).map(|h| h.value.as_str().to_string());
    let out = answer(&state, &g, range.as_deref());
    let head = *req.method() == tiny_http::Method::Head;
    let mut resp = tiny_http::Response::from_data(if head { vec![] } else { out.body().clone() }).with_status_code(out.status().as_u16());
    for (k, v) in out.headers() {
        if let Ok(h) = tiny_http::Header::from_bytes(k.as_str().as_bytes(), v.as_bytes()) {
            resp = resp.with_header(h);
        }
    }
    let _ = req.respond(resp);
}

/// Antwort für eine gültige Marke: Bild (TV-tauglich) bzw. Video mit Range
pub fn answer(state: &AppState, g: &Grant, range: Option<&str>) -> http::Response<Vec<u8>> {
    if !g.video {
        if let Ok(Some(p)) = uf_core::library::ensure_cast_view(&state.db, &state.cache, g.asset) {
            if let Ok(b) = std::fs::read(&p) {
                return http::Response::builder()
                    .header(http::header::CONTENT_TYPE, crate::protocol::mime(&p))
                    .header(http::header::CACHE_CONTROL, "no-store")
                    .header(http::header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                    .body(b)
                    .unwrap();
            }
        }
    }
    // Video – oder Bild, das es hier nur entfernt gibt (Handy „Platz schaffen“): wie in der App
    let kind = if g.video { "file" } else { "view" };
    let mut b = http::Request::builder().method("GET").uri(format!("http://uf.localhost/{kind}/{}", g.asset));
    if let Some(r) = range {
        b = b.header(http::header::RANGE, r);
    }
    let req = b.body(vec![]).unwrap();
    let mut out = crate::protocol::handle(state, &req);
    // Videos: MOV ist meist H.264/HEVC in derselben Hülle wie MP4 – als MP4 melden, sonst lehnt der Fernseher ab
    if g.video {
        if let Some(v) = out.headers_mut().get_mut(http::header::CONTENT_TYPE) {
            if v == "video/quicktime" {
                *v = http::HeaderValue::from_static("video/mp4");
            }
        }
    }
    out
}

/// Inhaltstyp für LOAD (nach Endung des Originals; Bilder ohne Fernseh-Format werden JPEG)
pub fn content_type(ext: &str, video: bool) -> &'static str {
    match (video, ext) {
        (true, "webm") => "video/webm",
        (true, "mkv") => "video/x-matroska",
        (true, "3gp") => "video/3gpp",
        (true, _) => "video/mp4",
        (false, "png") => "image/png",
        (false, "webp") => "image/webp",
        (false, "gif") => "image/gif",
        (false, "bmp") => "image/bmp",
        _ => "image/jpeg",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_rules() {
        let t = grant(7, false, 100);
        assert_eq!(t.len(), 32);
        assert_ne!(t, grant(7, false, 100));
        assert!(lookup(&t, 7).is_some());
        // falsches Foto
        assert!(lookup(&t, 8).is_none());
        // abgelaufen
        let old = grant_for(9, true, 101, Duration::from_millis(0));
        assert!(lookup(&old, 9).is_none());
        // Sitzung beendet
        let other = grant(7, false, 102);
        revoke_session(100);
        assert!(lookup(&t, 7).is_none());
        assert!(lookup(&other, 7).is_some());
        revoke_session(102);
    }

    #[test]
    fn paths_and_networks() {
        let t = "0123456789abcdef0123456789abcdef";
        assert_eq!(parse_path(&format!("/cast/{t}/42.jpg")), Some((t.to_string(), 42)));
        assert_eq!(parse_path(&format!("/cast/{t}/42.mp4?x=1")), Some((t.to_string(), 42)));
        assert_eq!(parse_path("/cast/zz/42.jpg"), None);
        assert_eq!(parse_path(&format!("/uf/{t}/42.jpg")), None);
        assert!(private("192.168.1.5".parse().unwrap()));
        assert!(private("10.1.2.3".parse().unwrap()));
        assert!(private("127.0.0.1".parse().unwrap()));
        assert!(private("::ffff:192.168.1.5".parse().unwrap()));
        assert!(private("fd00::1".parse().unwrap()));
        assert!(!private("8.8.8.8".parse().unwrap()));
        assert!(!private("2001:4860::1".parse().unwrap()));
        assert_eq!(content_type("mov", true), "video/mp4");
        assert_eq!(content_type("heic", false), "image/jpeg");
    }
}
