// 1.3 Sichere Verbindung (HTTPS) ohne Internet und ohne eigene Domain: Der Server hat eine eigene kleine
// Zertifizierungsstelle (CA, 10 Jahre). Wer sie einmal auf seinem Gerät installiert („Zertifikat herunterladen“),
// sieht im Browser das Schloss; ohne sie geht alles wie bisher, nur mit Warnung des Browsers.
// Das Server-Zertifikat (2 Jahre) gilt für die Adressen im eigenen Netz und den Rechnernamen. Es wird neu
// ausgestellt, wenn eine Adresse dazukommt oder es bald abläuft – die CA bleibt, die Geräte merken nichts davon.
// Ablauf: HTTPS auf Port 8443 (UNFORGET_HTTPS_PORT) wird hier entschlüsselt und an die normale Oberfläche
// (--listen, sonst 127.0.0.1:8080) weitergereicht. Die echte Adresse des Browsers steht in `peers` (Netz-Prüfung,
// Protokoll, Secure-Cookie). Nach dem Update aus; der Verwalter schaltet es in den Einstellungen ein.
use chrono::{Datelike, Utc};
use parking_lot::{Mutex, RwLock};
use rcgen::{BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, KeyUsagePurpose, SanType};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub const DEFAULT_PORT: u16 = 8443;
const CA_DAYS: i64 = 3650;
/// Apple nimmt Server-Zertifikate nur bis 825 Tage
const LEAF_DAYS: i64 = 730;
/// so lange vor dem Ablauf wird das Server-Zertifikat neu ausgestellt
const RENEW_DAYS: i64 = 60;
const MAX_CONNS: usize = 512;
/// still liegende Verbindung (Gerät weg, ohne die Verbindung zu schließen) nach so langer Zeit schließen
const IDLE: Duration = Duration::from_secs(3600);
const TICK: Duration = Duration::from_secs(1);

#[derive(Serialize, Deserialize, Default, Clone)]
struct Settings {
    #[serde(default)]
    enabled: bool,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
struct Meta {
    /// Name der CA (mit Zufallsteil, damit zwei Server zwei verschiedene CAs haben)
    ca_name: String,
    ca_until: i64,
    /// Adressen/Namen im Server-Zertifikat
    hosts: Vec<String>,
    until: i64,
}

struct Runner {
    stop: Arc<AtomicBool>,
    port: u16,
}

pub struct Https {
    dir: PathBuf,
    upstream: SocketAddr,
    bind: IpAddr,
    port: u16,
    allow: Vec<String>,
    settings: Mutex<Settings>,
    meta: Mutex<Option<Meta>>,
    cfg: RwLock<Option<Arc<rustls::ServerConfig>>>,
    /// Adresse der Weiterleitung zur Oberfläche → echte Adresse des Browsers
    peers: Mutex<HashMap<SocketAddr, IpAddr>>,
    run: Mutex<Option<Runner>>,
    err: Mutex<Option<String>>,
    conns: AtomicUsize,
    /// offene Verbindungen zum Browser: Ausschalten trennt sie sofort (nicht erst nach der Leerlaufzeit)
    live: Mutex<HashMap<SocketAddr, TcpStream>>,
}

fn now() -> i64 {
    Utc::now().timestamp()
}

/// Datum in `days` Tagen (negativ: zurück) als (Jahr, Monat, Tag) für rcgen
fn day(days: i64) -> (i32, u8, u8, i64) {
    let t = Utc::now() + chrono::Duration::days(days);
    (t.year(), t.month() as u8, t.day() as u8, t.timestamp())
}

fn write_private(p: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = p.with_extension("tmp");
    {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, p)
}

fn ca_params(name: &str) -> CertificateParams {
    let mut p = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, name);
    dn.push(DnType::OrganizationName, "Unforget");
    p.distinguished_name = dn;
    p.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    p.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign, KeyUsagePurpose::DigitalSignature];
    p
}

/// Adressen und Namen dieses Rechners für das Server-Zertifikat: localhost, 127.0.0.1, Rechnername (+ .local),
/// alle privaten IPv4-Adressen der Netzwerkkarten (auch VPN wie Tailscale)
pub fn local_names(allow: &[String]) -> Vec<String> {
    let mut ips: BTreeSet<Ipv4Addr> = BTreeSet::new();
    ips.insert(Ipv4Addr::LOCALHOST);
    for ip in interface_ips() {
        if !ip.is_link_local() && !ip.is_unspecified() && crate::net::allowed(IpAddr::V4(ip), allow) {
            ips.insert(ip);
        }
    }
    let mut out: Vec<String> = vec!["localhost".into()];
    if let Some(h) = hostname() {
        out.push(h.clone());
        if !h.contains('.') {
            out.push(format!("{h}.local"));
        }
    }
    out.extend(ips.iter().map(|i| i.to_string()));
    out
}

fn hostname() -> Option<String> {
    let raw = std::env::var("UNFORGET_HOSTNAME").ok().or_else(|| std::fs::read_to_string("/etc/hostname").ok()).or_else(|| std::env::var("COMPUTERNAME").ok())?;
    let h = raw.trim().to_ascii_lowercase();
    let ok = !h.is_empty() && h.len() <= 63 && h.split('.').all(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    ok.then_some(h)
}

#[cfg(unix)]
fn interface_ips() -> Vec<Ipv4Addr> {
    let mut out = vec![];
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) != 0 {
            return primary_ip().into_iter().collect();
        }
        let mut p = list;
        while !p.is_null() {
            let a = (*p).ifa_addr;
            if !a.is_null() && (*a).sa_family as i32 == libc::AF_INET {
                let sin = &*(a as *const libc::sockaddr_in);
                out.push(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)));
            }
            p = (*p).ifa_next;
        }
        libc::freeifaddrs(list);
    }
    out.extend(primary_ip());
    out
}

#[cfg(not(unix))]
fn interface_ips() -> Vec<Ipv4Addr> {
    primary_ip().into_iter().collect()
}

/// Adresse in Richtung Standard-Route (UDP „verbinden“ schickt nichts)
fn primary_ip() -> Option<Ipv4Addr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(v) if !v.is_unspecified() => Some(v),
        _ => None,
    }
}

impl Https {
    /// `listen`: Adresse der normalen Oberfläche (--listen). Startet HTTPS, wenn es eingeschaltet ist.
    pub fn load(data: &Path, listen: &str, allow: &[String]) -> Arc<Self> {
        let port = std::env::var("UNFORGET_HTTPS_PORT").ok().and_then(|p| p.trim().parse().ok()).unwrap_or(DEFAULT_PORT);
        Self::with_port(data, listen, allow, port)
    }

    pub fn with_port(data: &Path, listen: &str, allow: &[String], port: u16) -> Arc<Self> {
        let dir = data.join("https");
        let upstream: SocketAddr = listen.parse().unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], 8080)));
        let bind = upstream.ip();
        let upstream = if upstream.ip().is_unspecified() { SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), upstream.port()) } else { upstream };
        let settings: Settings = std::fs::read(dir.join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let meta: Option<Meta> = std::fs::read(dir.join("meta.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
        let me = Arc::new(Https {
            dir,
            upstream,
            bind,
            port,
            allow: allow.to_vec(),
            settings: Mutex::new(settings),
            meta: Mutex::new(meta),
            cfg: RwLock::new(None),
            peers: Mutex::new(HashMap::new()),
            run: Mutex::new(None),
            err: Mutex::new(None),
            conns: AtomicUsize::new(0),
            live: Mutex::new(HashMap::new()),
        });
        if me.settings.lock().enabled {
            if let Err(e) = me.start() {
                uf_core::uflog!("server", "HTTPS startet nicht: {e}");
                *me.err.lock() = Some(e);
            }
        }
        // stündlich: neue Adresse im Netz oder Ablauf in Sicht → Server-Zertifikat neu (CA bleibt)
        let w = Arc::downgrade(&me);
        std::thread::Builder::new()
            .name("uf-https-renew".into())
            .spawn(move || loop {
                std::thread::sleep(Duration::from_secs(3600));
                let Some(me) = w.upgrade() else { return };
                if me.run.lock().is_some() {
                    if let Err(e) = me.ensure_certs() {
                        uf_core::uflog!("server", "HTTPS-Zertifikat erneuern: {e}");
                    }
                }
            })
            .ok();
        me
    }

    /// echte Adresse des Browsers und ob die Anfrage über HTTPS kam
    pub fn peer(&self, remote: Option<SocketAddr>) -> (Option<IpAddr>, bool) {
        match remote {
            Some(a) => match self.peers.lock().get(&a) {
                Some(ip) => (Some(*ip), true),
                None => (Some(a.ip()), false),
            },
            None => (None, false),
        }
    }

    /// Port, wenn HTTPS gerade läuft
    pub fn running_port(&self) -> Option<u16> {
        self.run.lock().as_ref().map(|r| r.port)
    }

    /// CA zum Installieren (DER, .crt) – gibt es erst, wenn HTTPS einmal eingeschaltet war
    pub fn ca_der(&self) -> Option<Vec<u8>> {
        std::fs::read(self.dir.join("ca.der")).ok()
    }

    pub fn op(self: &Arc<Self>, a: &Value, admin: bool) -> Result<Value, String> {
        match a.get("op").and_then(Value::as_str).unwrap_or("state") {
            "state" => Ok(self.state(admin)),
            "set" => {
                if !admin {
                    return Err("Das darf nur ein Verwalter.".into());
                }
                let on = a.get("enabled").and_then(Value::as_bool).ok_or("Ungültige Anfrage")?;
                self.set(on)?;
                Ok(self.state(admin))
            }
            _ => Err("Ungültige Anfrage".into()),
        }
    }

    fn state(&self, admin: bool) -> Value {
        let meta = self.meta.lock().clone();
        let fp = self.ca_der().map(|d| fingerprint(&d));
        let mut v = json!({
            "enabled": self.settings.lock().enabled,
            "running": self.running_port().is_some(),
            "port": self.running_port().unwrap_or(self.port),
            "ca": fp.is_some(),
            "caSha256": fp,
            "caUntil": meta.as_ref().map(|m| m.ca_until * 1000),
        });
        if admin {
            v["error"] = json!(*self.err.lock());
            v["hosts"] = json!(meta.as_ref().map(|m| m.hosts.clone()).unwrap_or_default());
            v["until"] = json!(meta.as_ref().map(|m| m.until * 1000));
        }
        v
    }

    fn set(self: &Arc<Self>, on: bool) -> Result<(), String> {
        let s = Settings { enabled: on };
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        write_private(&self.dir.join("settings.json"), &serde_json::to_vec(&s).unwrap()).map_err(|e| e.to_string())?;
        *self.settings.lock() = s;
        if on {
            if self.run.lock().is_none() {
                let r = self.start();
                *self.err.lock() = r.as_ref().err().cloned();
                r?;
            }
            uf_core::uflog!("server", "HTTPS eingeschaltet (Port {})", self.port);
        } else {
            self.stop();
            *self.err.lock() = None;
            uf_core::uflog!("server", "HTTPS ausgeschaltet");
        }
        Ok(())
    }

    fn start(self: &Arc<Self>) -> Result<(), String> {
        self.ensure_certs()?;
        let l = TcpListener::bind(SocketAddr::new(self.bind, self.port)).map_err(|e| {
            if e.kind() == io::ErrorKind::AddrInUse {
                format!("Port {} ist schon belegt (anderes Programm?).", self.port)
            } else {
                format!("Port {}: {e}", self.port)
            }
        })?;
        let port = l.local_addr().map(|a| a.port()).unwrap_or(self.port);
        let stop = Arc::new(AtomicBool::new(false));
        let me = self.clone();
        let st = stop.clone();
        std::thread::Builder::new().name("uf-https".into()).spawn(move || me.accept(l, st)).map_err(|e| e.to_string())?;
        *self.run.lock() = Some(Runner { stop, port });
        Ok(())
    }

    fn stop(&self) {
        if let Some(r) = self.run.lock().take() {
            r.stop.store(true, Ordering::Release);
            // accept() aufwecken
            let ip = if self.bind.is_unspecified() { IpAddr::V4(Ipv4Addr::LOCALHOST) } else { self.bind };
            let _ = TcpStream::connect_timeout(&SocketAddr::new(ip, r.port), Duration::from_secs(1));
        }
        for (_, s) in self.live.lock().drain() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }

    /// CA anlegen (einmal), Server-Zertifikat anlegen bzw. erneuern; danach gilt die neue Konfiguration für jede
    /// neue Verbindung
    fn ensure_certs(&self) -> Result<(), String> {
        let e = |x: &dyn std::fmt::Display| x.to_string();
        std::fs::create_dir_all(&self.dir).map_err(|x| e(&x))?;
        let mut meta = self.meta.lock().clone().unwrap_or_default();
        let ca_key_p = self.dir.join("ca.key");
        let have_ca = !meta.ca_name.is_empty() && ca_key_p.is_file() && self.dir.join("ca.der").is_file();
        let ca_key = if have_ca {
            KeyPair::from_pem(&std::fs::read_to_string(&ca_key_p).map_err(|x| e(&x))?).map_err(|x| e(&x))?
        } else {
            let key = KeyPair::generate().map_err(|x| e(&x))?;
            let mut rnd = [0u8; 3];
            getrandom::fill(&mut rnd).map_err(|x| e(&x))?;
            let name = format!("Unforget lokale CA {:02x}{:02x}{:02x}", rnd[0], rnd[1], rnd[2]);
            let mut p = ca_params(&name);
            let (y, m, d, _) = day(-1);
            p.not_before = rcgen::date_time_ymd(y, m, d);
            let (y, m, d, until) = day(CA_DAYS);
            p.not_after = rcgen::date_time_ymd(y, m, d);
            let cert = p.self_signed(&key).map_err(|x| e(&x))?;
            write_private(&ca_key_p, key.serialize_pem().as_bytes()).map_err(|x| e(&x))?;
            write_private(&self.dir.join("ca.der"), cert.der()).map_err(|x| e(&x))?;
            meta = Meta { ca_name: name, ca_until: until, hosts: vec![], until: 0 };
            uf_core::uflog!("server", "HTTPS: eigene Zertifizierungsstelle angelegt");
            key
        };
        let want = local_names(&self.allow);
        let leaf_ok = self.dir.join("leaf.key").is_file() && self.dir.join("leaf.der").is_file();
        let missing = want.iter().any(|h| !meta.hosts.contains(h));
        if !leaf_ok || missing || meta.until - now() < RENEW_DAYS * 86400 {
            let key = KeyPair::generate().map_err(|x| e(&x))?;
            let mut p = CertificateParams::default();
            let mut dn = DistinguishedName::new();
            dn.push(DnType::CommonName, "Unforget-Server");
            p.distinguished_name = dn;
            p.subject_alt_names = want
                .iter()
                .filter_map(|h| match h.parse::<IpAddr>() {
                    Ok(ip) => Some(SanType::IpAddress(ip)),
                    Err(_) => h.clone().try_into().ok().map(SanType::DnsName),
                })
                .collect();
            p.key_usages = vec![KeyUsagePurpose::DigitalSignature];
            p.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
            p.use_authority_key_identifier_extension = true;
            let (y, m, d, _) = day(-1);
            p.not_before = rcgen::date_time_ymd(y, m, d);
            let (y, m, d, until) = day(LEAF_DAYS);
            p.not_after = rcgen::date_time_ymd(y, m, d);
            let issuer = Issuer::new(ca_params(&meta.ca_name), &ca_key);
            let cert = p.signed_by(&key, &issuer).map_err(|x| e(&x))?;
            write_private(&self.dir.join("leaf.key"), key.serialize_pem().as_bytes()).map_err(|x| e(&x))?;
            write_private(&self.dir.join("leaf.der"), cert.der()).map_err(|x| e(&x))?;
            if leaf_ok {
                uf_core::uflog!("server", "HTTPS: Server-Zertifikat erneuert ({})", want.join(", "));
            }
            meta.hosts = want;
            meta.until = until;
            *self.cfg.write() = None;
        }
        write_private(&self.dir.join("meta.json"), &serde_json::to_vec_pretty(&meta).unwrap()).map_err(|x| e(&x))?;
        *self.meta.lock() = Some(meta);
        if self.cfg.read().is_none() {
            let leaf = CertificateDer::from(std::fs::read(self.dir.join("leaf.der")).map_err(|x| e(&x))?);
            let ca = CertificateDer::from(std::fs::read(self.dir.join("ca.der")).map_err(|x| e(&x))?);
            let key = KeyPair::from_pem(&std::fs::read_to_string(self.dir.join("leaf.key")).map_err(|x| e(&x))?).map_err(|x| e(&x))?;
            let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
            let cfg = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|x| e(&x))?
                .with_no_client_auth()
                .with_single_cert(vec![leaf, ca], key)
                .map_err(|x| e(&x))?;
            *self.cfg.write() = Some(Arc::new(cfg));
        }
        Ok(())
    }

    fn accept(self: Arc<Self>, l: TcpListener, stop: Arc<AtomicBool>) {
        for s in l.incoming() {
            if stop.load(Ordering::Acquire) {
                return;
            }
            let Ok(s) = s else {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            let Ok(peer) = s.peer_addr() else { continue };
            if !crate::net::allowed(peer.ip(), &self.allow) || self.conns.load(Ordering::Acquire) >= MAX_CONNS {
                continue;
            }
            let Some(cfg) = self.cfg.read().clone() else { continue };
            self.conns.fetch_add(1, Ordering::AcqRel);
            let me = self.clone();
            let r = std::thread::Builder::new().name("uf-tls".into()).stack_size(256 * 1024).spawn(move || {
                let _ = me.conn(s, peer, cfg);
                me.conns.fetch_sub(1, Ordering::AcqRel);
            });
            if r.is_err() {
                self.conns.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }

    /// eine Verbindung: TLS mit dem Browser, Klartext zur Oberfläche. Zwei Fäden (je Richtung); der TLS-Zustand ist
    /// gesperrt, aber nie während auf das Netz gewartet wird. `wlock` hält die Reihenfolge der TLS-Daten zum Browser.
    fn conn(&self, mut tcp: TcpStream, peer: SocketAddr, cfg: Arc<rustls::ServerConfig>) -> io::Result<()> {
        let bad = |e: rustls::Error| io::Error::new(io::ErrorKind::InvalidData, e);
        let mut tls = rustls::ServerConnection::new(cfg).map_err(bad)?;
        self.live.lock().insert(peer, tcp.try_clone()?);
        struct Closed<'a>(&'a Mutex<HashMap<SocketAddr, TcpStream>>, SocketAddr);
        impl Drop for Closed<'_> {
            fn drop(&mut self) {
                self.0.lock().remove(&self.1);
            }
        }
        let _closed = Closed(&self.live, peer);
        if self.run.lock().is_none() {
            return Ok(()); // gerade ausgeschaltet
        }
        tcp.set_nodelay(true)?;
        tcp.set_read_timeout(Some(Duration::from_secs(15)))?;
        tcp.set_write_timeout(Some(Duration::from_secs(60)))?;
        while tls.is_handshaking() {
            tls.complete_io(&mut tcp)?;
        }
        // kurz warten, dann nachsehen, ob ausgeschaltet wurde (Windows weckt ein wartendes recv bei shutdown nicht)
        tcp.set_read_timeout(Some(TICK))?;
        let up = TcpStream::connect_timeout(&self.upstream, Duration::from_secs(5))?;
        up.set_nodelay(true)?;
        let key = up.local_addr()?;
        self.peers.lock().insert(key, peer.ip());
        struct Gone<'a>(&'a Mutex<HashMap<SocketAddr, IpAddr>>, SocketAddr);
        impl Drop for Gone<'_> {
            fn drop(&mut self) {
                self.0.lock().remove(&self.1);
            }
        }
        let _gone = Gone(&self.peers, key);

        let tls = Arc::new(Mutex::new(tls));
        let wlock = Arc::new(Mutex::new(tcp.try_clone()?));
        // TLS-Daten zum Browser: unter der TLS-Sperre herausholen, unter wlock schreiben
        fn flush(tls: &Mutex<rustls::ServerConnection>, w: &Mutex<TcpStream>) -> io::Result<()> {
            let mut out = vec![];
            let mut c = tls.lock();
            while c.wants_write() {
                c.write_tls(&mut out)?;
            }
            let mut w = w.lock();
            drop(c);
            if !out.is_empty() {
                w.write_all(&out)?;
            }
            Ok(())
        }

        // Oberfläche → Browser
        let down = {
            let (tls, wlock) = (tls.clone(), wlock.clone());
            let mut up_r = up.try_clone()?;
            std::thread::Builder::new().name("uf-tls-down".into()).stack_size(256 * 1024).spawn(move || {
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    let n = match up_r.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    if tls.lock().writer().write_all(&buf[..n]).is_err() || flush(&tls, &wlock).is_err() {
                        break;
                    }
                }
                tls.lock().send_close_notify();
                let _ = flush(&tls, &wlock);
                let _ = wlock.lock().shutdown(Shutdown::Both);
                let _ = up_r.shutdown(Shutdown::Both);
            })?
        };

        // Browser → Oberfläche (dieser Faden)
        let mut up_w = up;
        let mut raw = vec![0u8; 32 * 1024];
        let mut plain = vec![0u8; 32 * 1024];
        let mut first = true;
        let mut quiet = Duration::ZERO;
        let r: io::Result<()> = (|| loop {
            // nach dem Handshake kann schon die erste Anfrage im Puffer liegen
            let n = if first {
                first = false;
                0
            } else {
                match tcp.read(&mut raw) {
                    Ok(0) => return Ok(()),
                    Ok(n) => {
                        quiet = Duration::ZERO;
                        n
                    }
                    Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                        quiet += TICK;
                        if self.run.lock().is_none() || !self.live.lock().contains_key(&peer) {
                            return Ok(()); // ausgeschaltet
                        }
                        if quiet >= IDLE {
                            return Err(e);
                        }
                        continue;
                    }
                    Err(e) => return Err(e),
                }
            };
            let mut data = vec![];
            let mut closed = false;
            {
                let mut c = tls.lock();
                let mut rd = &raw[..n];
                loop {
                    if !rd.is_empty() {
                        c.read_tls(&mut rd)?;
                    }
                    if let Err(e) = c.process_new_packets() {
                        drop(c);
                        let _ = flush(&tls, &wlock);
                        return Err(bad(e));
                    }
                    loop {
                        match c.reader().read(&mut plain) {
                            Ok(0) => {
                                closed = true;
                                break;
                            }
                            Ok(k) => data.extend_from_slice(&plain[..k]),
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                            Err(e) => return Err(e),
                        }
                    }
                    if rd.is_empty() || closed {
                        break;
                    }
                }
            }
            flush(&tls, &wlock)?;
            if !data.is_empty() {
                up_w.write_all(&data)?;
            }
            if closed {
                return Ok(());
            }
        })();
        // Browser fertig: der Oberfläche das Ende melden (sie schließt, dann endet `down`)
        let _ = up_w.shutdown(Shutdown::Write);
        if r.is_err() || self.run.lock().is_none() || !self.live.lock().contains_key(&peer) {
            let _ = up_w.shutdown(Shutdown::Both);
            let _ = tcp.shutdown(Shutdown::Both);
        }
        let _ = down.join();
        r
    }
}

/// SHA-256 der CA (zum Vergleichen beim Installieren, z. B. am iPhone)
pub fn fingerprint(der: &[u8]) -> String {
    let d = ring::digest::digest(&ring::digest::SHA256, der);
    d.as_ref().iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

#[cfg(test)]
mod tests;
