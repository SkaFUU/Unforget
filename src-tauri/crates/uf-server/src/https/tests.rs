// 1.3 HTTPS: CA einmal, Server-Zertifikat für die eigenen Adressen, Erneuern ohne neue CA, echte TLS-Verbindung
// durch den Terminator (Client vertraut nur der eigenen CA), echte Adresse und „https“ bei der Oberfläche.
use super::*;
use rustls::pki_types::ServerName;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("uf-https-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Oberfläche zum Testen: antwortet mit der Adresse, die sie sieht, und was Https::peer daraus macht
fn fake_ui(h: Arc<Mutex<Option<Arc<Https>>>>) -> SocketAddr {
    let srv = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
    let addr = srv.server_addr().to_ip().unwrap();
    std::thread::spawn(move || {
        for rq in srv.incoming_requests() {
            let (ip, tls) = h.lock().as_ref().unwrap().peer(rq.remote_addr().copied());
            let body = format!("{} {} {}", rq.url(), ip.map(|i| i.to_string()).unwrap_or_default(), tls);
            let _ = rq.respond(tiny_http::Response::from_string(body));
        }
    });
    addr
}

fn client(ca: &[u8], port: u16, path: &str) -> io::Result<String> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(ca.to_vec())).unwrap();
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = ServerName::try_from("127.0.0.1").unwrap();
    let mut c = rustls::ClientConnection::new(Arc::new(cfg), name).map_err(|e| io::Error::other(e.to_string()))?;
    let mut s = TcpStream::connect(("127.0.0.1", port))?;
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut t = rustls::Stream::new(&mut c, &mut s);
    write!(t, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")?;
    let mut out = vec![];
    match t.read_to_end(&mut out) {
        Ok(_) => {}
        // manche Gegenstellen schließen ohne close_notify – die Antwort ist dann trotzdem da
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof && !out.is_empty() => {}
        Err(e) => return Err(e),
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

#[test]
fn off_by_default() {
    let d = tmp("off");
    let h = Https::with_port(&d, "127.0.0.1:1", &[], 0);
    let st = h.op(&json!({ "op": "state" }), true).unwrap();
    assert_eq!(st["enabled"], false);
    assert_eq!(st["running"], false);
    assert_eq!(st["ca"], false);
    assert!(h.ca_der().is_none());
    assert!(h.op(&json!({ "op": "set", "enabled": true }), false).is_err(), "nur Verwalter");
    assert!(!d.join("https").exists(), "ohne Einschalten wird nichts angelegt");
}

#[test]
fn tls_through_terminator_and_renewal() {
    let d = tmp("tls");
    let slot = Arc::new(Mutex::new(None));
    let ui = fake_ui(slot.clone());
    let h = Https::with_port(&d, &ui.to_string(), &[], 0);
    *slot.lock() = Some(h.clone());
    let st = h.op(&json!({ "op": "set", "enabled": true }), true).unwrap();
    assert_eq!(st["running"], true, "{st}");
    let port = h.running_port().unwrap();
    let ca = h.ca_der().expect("CA da");
    let hosts: Vec<String> = serde_json::from_value(st["hosts"].clone()).unwrap();
    assert!(hosts.contains(&"127.0.0.1".to_string()) && hosts.contains(&"localhost".to_string()), "{hosts:?}");
    assert_eq!(st["caSha256"].as_str().unwrap().len(), 32 * 3 - 1);

    // Browser mit installierter CA: Verbindung gilt, die Oberfläche sieht die echte Adresse und https
    let r = client(&ca, port, "/hallo").unwrap();
    assert!(r.starts_with("HTTP/1.1 200"), "{r}");
    assert!(r.ends_with("/hallo 127.0.0.1 true"), "{r}");
    // direkt (ohne HTTPS) ist es keine sichere Anfrage
    assert_eq!(h.peer(Some("127.0.0.1:5555".parse().unwrap())), (Some("127.0.0.1".parse().unwrap()), false));
    // nach dem Ende der Verbindung ist die Zuordnung wieder weg
    std::thread::sleep(Duration::from_millis(300));
    assert!(h.peers.lock().is_empty());

    // ohne die CA: kein Vertrauen
    let other = KeyPair::generate().unwrap();
    let foreign = ca_params("fremd").self_signed(&other).unwrap();
    assert!(client(foreign.der(), port, "/").is_err());

    // neue Adresse im Netz → neues Server-Zertifikat, CA bleibt gleich; Verbindung geht weiter
    let leaf0 = std::fs::read(d.join("https/leaf.der")).unwrap();
    {
        let mut m = h.meta.lock();
        m.as_mut().unwrap().hosts.retain(|x| x != "127.0.0.1");
    }
    h.ensure_certs().unwrap();
    assert_ne!(std::fs::read(d.join("https/leaf.der")).unwrap(), leaf0);
    assert_eq!(h.ca_der().unwrap(), ca);
    assert!(client(&ca, port, "/neu").unwrap().ends_with("/neu 127.0.0.1 true"));
    // bald abgelaufen → ebenfalls neu
    let leaf1 = std::fs::read(d.join("https/leaf.der")).unwrap();
    h.meta.lock().as_mut().unwrap().until = now() + 10 * 86400;
    h.ensure_certs().unwrap();
    assert_ne!(std::fs::read(d.join("https/leaf.der")).unwrap(), leaf1);
    // nichts geändert → bleibt
    let leaf2 = std::fs::read(d.join("https/leaf.der")).unwrap();
    h.ensure_certs().unwrap();
    assert_eq!(std::fs::read(d.join("https/leaf.der")).unwrap(), leaf2);

    // Neustart des Servers: eingeschaltet bleibt eingeschaltet, dieselbe CA
    h.op(&json!({ "op": "set", "enabled": false }), true).unwrap();
    assert!(h.running_port().is_none());
    assert!(TcpStream::connect(("127.0.0.1", port)).and_then(|s| { s.set_read_timeout(Some(Duration::from_secs(2)))?; (&s).read(&mut [0u8; 1]) }).map(|n| n == 0).unwrap_or(true));
    h.op(&json!({ "op": "set", "enabled": true }), true).unwrap();
    let h2 = Https::with_port(&d, &ui.to_string(), &[], 0);
    assert_eq!(h2.ca_der().unwrap(), ca);
    assert!(h2.running_port().is_some(), "{:?}", h2.err.lock());
    h.op(&json!({ "op": "set", "enabled": false }), true).unwrap();
    h2.stop();
}

#[test]
fn big_response_and_garbage() {
    let d = tmp("big");
    // Oberfläche mit 5 MB Antwort (Download eines Fotos)
    let srv = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
    let ui = srv.server_addr().to_ip().unwrap();
    std::thread::spawn(move || {
        for rq in srv.incoming_requests() {
            let _ = rq.respond(tiny_http::Response::from_data(vec![b'x'; 5 * 1024 * 1024]));
        }
    });
    let h = Https::with_port(&d, &ui.to_string(), &[], 0);
    h.op(&json!({ "op": "set", "enabled": true }), true).unwrap();
    let port = h.running_port().unwrap();
    let r = client(&h.ca_der().unwrap(), port, "/foto").unwrap();
    assert!(r.starts_with("HTTP/1.1 200"));
    // (tiny_http schickt große Antworten „chunked“)
    assert_eq!(r.bytes().filter(|&b| b == b'x').count(), 5 * 1024 * 1024);
    // Klartext auf den HTTPS-Port: Verbindung zu, Server läuft weiter
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
    let _ = s.read(&mut [0u8; 64]);
    assert!(client(&h.ca_der().unwrap(), port, "/foto").unwrap().starts_with("HTTP/1.1 200"));
    h.stop();
}

#[test]
fn off_closes_open_connections() {
    let d = tmp("close");
    let slot = Arc::new(Mutex::new(None));
    let ui = fake_ui(slot.clone());
    let h = Https::with_port(&d, &ui.to_string(), &[], 0);
    *slot.lock() = Some(h.clone());
    h.op(&json!({ "op": "set", "enabled": true }), true).unwrap();
    let port = h.running_port().unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(h.ca_der().unwrap())).unwrap();
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let mut c = rustls::ClientConnection::new(Arc::new(cfg), ServerName::try_from("127.0.0.1").unwrap()).unwrap();
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut t = rustls::Stream::new(&mut c, &mut s);
    // Keep-alive: die Verbindung bleibt nach der Antwort offen
    write!(t, "GET /a HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
    let mut buf = [0u8; 4096];
    let n = t.read(&mut buf).unwrap();
    assert!(String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 200"));
    assert_eq!(h.live.lock().len(), 1);
    let t0 = std::time::Instant::now();
    h.op(&json!({ "op": "set", "enabled": false }), true).unwrap();
    // ausgeschaltet → offene Verbindung zu (kein Warten auf die Leerlaufzeit)
    let r = t.read(&mut buf);
    assert!(matches!(r, Ok(0) | Err(_)), "{r:?}");
    assert!(t0.elapsed() < Duration::from_secs(3));
    // der Faden endet spätestens nach einem Takt (TICK), die Zuordnung ist dann weg
    for _ in 0..30 {
        if h.peers.lock().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(h.live.lock().is_empty() && h.peers.lock().is_empty());
}

#[test]
fn names_are_valid() {
    let n = local_names(&[]);
    assert_eq!(n[0], "localhost");
    assert!(n.contains(&"127.0.0.1".to_string()));
    assert!(n.iter().all(|x| !x.contains(' ') && !x.is_empty()));
}
