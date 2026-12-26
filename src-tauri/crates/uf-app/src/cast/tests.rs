// 1.3 Cast: Fake-Fernseher (TLS mit selbst ausgestelltem Zertifikat wie echte Geräte, CASTV2 wie der
// Standard-Medienempfänger) – Laden, Pause, Weiter, Diashow, Stopp, Fernseher weg, App am Fernseher geschlossen.
use super::mdns::Device;
use super::proto::{self, Msg};
use super::session::{self, Cmd, Item, Status};
use super::{media, mdns};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Normal,
    /// nach dem ersten LOAD die Verbindung einfach kappen (Fernseher aus)
    DropAfterLoad,
    /// nach dem ersten LOAD die App schließen (Zurück-Taste am Fernseher)
    CloseAfterLoad,
    /// Bilder meldet der Fernseher als PAUSED (so macht es ein echter Streamer)
    ImagesPaused,
}

#[derive(Default)]
struct Seen {
    /// (Typ, Inhalt)
    msgs: Vec<(String, Value)>,
}

fn fake_tv(mode: Mode) -> (Device, Arc<Mutex<Seen>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let s2 = seen.clone();
    std::thread::spawn(move || {
        let (tcp, _) = l.accept().unwrap();
        let cert = rcgen::generate_simple_self_signed(vec!["fake-tv".into()]).unwrap();
        let key = rustls::pki_types::PrivateKeyDer::Pkcs8(cert.signing_key.serialize_der().into());
        let cfg = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert.cert.der().clone()], key)
            .unwrap();
        let conn = rustls::ServerConnection::new(Arc::new(cfg)).unwrap();
        let mut tls = rustls::StreamOwned::new(conn, tcp);
        let mut buf = vec![];
        let mut rb = [0u8; 8192];
        let send = |tls: &mut rustls::StreamOwned<rustls::ServerConnection, std::net::TcpStream>, src: &str, ns: &str, v: Value| {
            let m = Msg { source: src.into(), dest: "sender-0".into(), ns: ns.into(), payload: v.to_string() };
            let _ = tls.write_all(&proto::encode(&m));
            let _ = tls.flush();
        };
        loop {
            let n = match tls.read(&mut rb) {
                Ok(0) | Err(_) => return,
                Ok(n) => n,
            };
            buf.extend_from_slice(&rb[..n]);
            for m in proto::take_frames(&mut buf).unwrap() {
                let v: Value = serde_json::from_str(&m.payload).unwrap();
                let ty = v["type"].as_str().unwrap_or_default().to_string();
                s2.lock().msgs.push((ty.clone(), v.clone()));
                let rid = v["requestId"].clone();
                match ty.as_str() {
                    "PING" => send(&mut tls, &m.dest, proto::NS_HEARTBEAT, json!({"type": "PONG"})),
                    "LAUNCH" => send(
                        &mut tls,
                        "receiver-0",
                        proto::NS_RECEIVER,
                        json!({"type": "RECEIVER_STATUS", "requestId": rid, "status": {"applications": [{"appId": proto::DEFAULT_APP, "sessionId": "s1", "transportId": "t1"}]}}),
                    ),
                    "LOAD" => {
                        let url = v["media"]["contentId"].as_str().unwrap_or_default().to_string();
                        if url.contains("/666.") {
                            send(&mut tls, "t1", proto::NS_MEDIA, json!({"type": "LOAD_FAILED", "requestId": rid}));
                        } else {
                            let ps = if mode == Mode::ImagesPaused && url.ends_with(".jpg") { "PAUSED" } else { "PLAYING" };
                            send(&mut tls, "t1", proto::NS_MEDIA, json!({"type": "MEDIA_STATUS", "requestId": rid, "status": [{"mediaSessionId": 1, "playerState": ps}]}));
                        }
                        match mode {
                            Mode::DropAfterLoad => {
                                let _ = tls.sock.shutdown(std::net::Shutdown::Both);
                                return;
                            }
                            Mode::CloseAfterLoad => send(&mut tls, "t1", proto::NS_CONN, json!({"type": "CLOSE"})),
                            Mode::Normal | Mode::ImagesPaused => {}
                        }
                    }
                    "PAUSE" => send(&mut tls, "t1", proto::NS_MEDIA, json!({"type": "MEDIA_STATUS", "requestId": rid, "status": [{"mediaSessionId": 1, "playerState": "PAUSED"}]})),
                    "PLAY" => send(&mut tls, "t1", proto::NS_MEDIA, json!({"type": "MEDIA_STATUS", "requestId": rid, "status": [{"mediaSessionId": 1, "playerState": "PLAYING"}]})),
                    _ => {}
                }
            }
        }
    });
    let dev = Device { id: "fake".into(), name: "Fake-TV".into(), model: String::new(), ip: "127.0.0.1".into(), port, manual: true };
    (dev, seen)
}

fn items(ids: &[i64]) -> Vec<Item> {
    ids.iter().map(|&id| Item { id, video: id >= 500, ext: if id >= 500 { "mov".into() } else { "heic".into() }, title: format!("{id}") }).collect()
}

fn wait_for(what: &str, secs: u64, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(secs), "zu lange gewartet: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn loads(seen: &Mutex<Seen>) -> Vec<String> {
    seen.lock().msgs.iter().filter(|m| m.0 == "LOAD").map(|m| m.1["media"]["contentId"].as_str().unwrap().to_string()).collect()
}

fn check_revs(log: &Mutex<Vec<Status>>) {
    let l = log.lock();
    assert!(l.windows(2).all(|w| w[1].rev > w[0].rev), "rev steigt nicht: {:?}", l.iter().map(|s| s.rev).collect::<Vec<_>>());
}

fn start(dev: Device) -> (session::Handle, Arc<Mutex<Vec<Status>>>) {
    let log = Arc::new(Mutex::new(vec![]));
    let l2 = log.clone();
    let h = session::start(dev, Some(3), Some("http://127.0.0.1:9".into()), Arc::new(move |s: &Status| l2.lock().push(s.clone())));
    (h, log)
}

#[test]
fn load_pause_next_stop() {
    let (dev, seen) = fake_tv(Mode::Normal);
    let (h, log) = start(dev);
    h.tx.send(Cmd::Load { items: items(&[1, 500, 3]), idx: 0, slideshow: 0 }).unwrap();
    wait_for("erstes LOAD", 5, || loads(&seen).len() == 1);
    // jeder gemeldete Stand hat einen höheren rev als der vorige (Oberfläche verwirft ältere)
    check_revs(&log);
    let first = loads(&seen)[0].clone();
    // Bild als JPEG, Marke gilt genau für dieses Foto
    let token = first.split("/cast/").nth(1).unwrap().split('/').next().unwrap().to_string();
    assert!(first.ends_with("/1.jpg"), "{first}");
    assert!(media::lookup(&token, 1).is_some());
    assert!(media::lookup(&token, 3).is_none());
    let ct = seen.lock().msgs.iter().find(|m| m.0 == "LOAD").unwrap().1["media"]["contentType"].clone();
    assert_eq!(ct, "image/jpeg");
    wait_for("spielt", 5, || h.status.lock().state == "playing");
    // weiter → Video (MOV als MP4)
    h.tx.send(Cmd::Next).unwrap();
    wait_for("zweites LOAD", 5, || loads(&seen).len() == 2);
    assert!(loads(&seen)[1].ends_with("/500.mov"));
    let ct = seen.lock().msgs.iter().filter(|m| m.0 == "LOAD").nth(1).unwrap().1["media"]["contentType"].clone();
    assert_eq!(ct, "video/mp4");
    wait_for("spielt Video", 5, || h.status.lock().state == "playing" && h.status.lock().id == Some(500));
    h.tx.send(Cmd::Pause).unwrap();
    wait_for("Pause", 5, || h.status.lock().state == "paused");
    assert!(seen.lock().msgs.iter().any(|m| m.0 == "PAUSE" && m.1["mediaSessionId"] == 1));
    h.tx.send(Cmd::Play).unwrap();
    wait_for("weiter", 5, || h.status.lock().state == "playing");
    // ohne Diashow: am Ende bleibt es stehen, zurück geht
    h.tx.send(Cmd::Next).unwrap();
    h.tx.send(Cmd::Next).unwrap();
    wait_for("drittes LOAD", 5, || loads(&seen).len() == 3);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(loads(&seen).len(), 3);
    h.tx.send(Cmd::Stop).unwrap();
    wait_for("Ende", 5, || !h.alive.load(std::sync::atomic::Ordering::Relaxed));
    assert!(seen.lock().msgs.iter().any(|m| m.0 == "STOP" && m.1["sessionId"] == "s1"));
    let st = h.status.lock().clone();
    assert_eq!((st.state.as_str(), st.error.as_deref()), ("ended", None));
    check_revs(&log);
    assert_eq!(log.lock().last().unwrap().rev, st.rev);
    // Marken der Sitzung sind weg
    assert!(media::lookup(&token, 1).is_none());
}

#[test]
fn slideshow_wraps_and_skips_bad_video() {
    let (dev, seen) = fake_tv(Mode::Normal);
    let (h, log) = start(dev);
    // 666 lehnt der Fake ab → Hinweis, dann weiter
    h.tx.send(Cmd::Load { items: items(&[1, 2, 666]), idx: 1, slideshow: 1 }).unwrap();
    wait_for("Diashow", 12, || loads(&seen).len() >= 4);
    let l = loads(&seen);
    assert!(l[0].ends_with("/2.jpg") && l[1].ends_with("/666.mov") && l[2].ends_with("/1.jpg") && l[3].ends_with("/2.jpg"), "{l:?}");
    assert!(log.lock().iter().any(|s| s.error.as_deref() == Some(session::E_VIDEO) && s.id == Some(666)));
    // Diashow aus: nichts geht mehr weiter
    h.tx.send(Cmd::Slideshow(0)).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    let n = loads(&seen).len();
    std::thread::sleep(Duration::from_millis(1300));
    assert_eq!(loads(&seen).len(), n);
    h.tx.send(Cmd::Stop).unwrap();
    wait_for("Ende", 5, || !h.alive.load(std::sync::atomic::Ordering::Relaxed));
}

#[test]
fn image_slideshow_state_ignores_receiver_paused() {
    let (dev, seen) = fake_tv(Mode::ImagesPaused);
    let (h, _) = start(dev);
    h.tx.send(Cmd::Load { items: items(&[1, 2]), idx: 0, slideshow: 1 }).unwrap();
    wait_for("erstes LOAD", 5, || loads(&seen).len() == 1);
    // Fernseher meldet PAUSED, die Diashow läuft aber → „Läuft“ (Leiste zeigt Pause-Knopf)
    wait_for("läuft", 5, || h.status.lock().state == "playing");
    wait_for("Diashow weiter", 5, || loads(&seen).len() >= 2);
    assert_eq!(h.status.lock().state, "playing");
    // von Hand anhalten: bleibt stehen, auch wenn der Fernseher weiter PAUSED/PLAYING meldet
    h.tx.send(Cmd::Pause).unwrap();
    wait_for("Pause", 5, || h.status.lock().state == "paused");
    let n = loads(&seen).len();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(loads(&seen).len(), n);
    h.tx.send(Cmd::Play).unwrap();
    wait_for("weiter", 5, || h.status.lock().state == "playing" && loads(&seen).len() > n);
    h.tx.send(Cmd::Stop).unwrap();
    wait_for("Ende", 5, || !h.alive.load(std::sync::atomic::Ordering::Relaxed));
}

#[test]
fn tv_gone_ends_cleanly() {
    for (mode, why) in [(Mode::DropAfterLoad, session::E_LOST), (Mode::CloseAfterLoad, session::E_CLOSED)] {
        let (dev, seen) = fake_tv(mode);
        let (h, log) = start(dev);
        h.tx.send(Cmd::Load { items: items(&[1, 2]), idx: 0, slideshow: 1 }).unwrap();
        wait_for("Ende", 5, || !h.alive.load(std::sync::atomic::Ordering::Relaxed));
        assert_eq!(loads(&seen).len(), 1);
        let last = log.lock().last().cloned().unwrap();
        assert_eq!((last.state.as_str(), last.error.as_deref()), ("ended", Some(why)));
        // Befehle an eine beendete Sitzung gehen ins Leere, ohne Fehler
        let _ = h.tx.send(Cmd::Next);
    }
}

#[test]
fn no_tv_no_hang() {
    // Port ohne Fernseher: schnell „antwortet nicht“
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    let (h, _) = start(Device { id: "x".into(), name: "x".into(), model: String::new(), ip: "127.0.0.1".into(), port, manual: true });
    wait_for("Ende", 8, || !h.alive.load(std::sync::atomic::Ordering::Relaxed));
    assert_eq!(h.status.lock().error.as_deref(), Some(session::E_CONNECT));
}

#[test]
fn discover_fake_responder() {
    // Fake-Gerät antwortet auf die Anfrage direkt an den Absender (wie echte Cast-Geräte bei „legacy unicast“)
    let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let addr = s.local_addr().unwrap();
    std::thread::spawn(move || {
        let mut b = [0u8; 512];
        let (n, from) = s.recv_from(&mut b).unwrap();
        assert_eq!(&b[..n], &mdns::query_packet()[..]);
        let a = mdns::answer("TV-1", "tv1.local", std::net::Ipv4Addr::new(192, 0, 2, 7), 8009, &[("id", "tv1"), ("fn", "Küche")]);
        s.send_to(&a, from).unwrap();
    });
    let d = mdns::discover_at(addr, Duration::from_millis(800)).unwrap();
    assert_eq!(d.len(), 1);
    assert_eq!((d[0].name.as_str(), d[0].ip.as_str()), ("Küche", "192.0.2.7"));
}

#[test]
fn manual_ip_rules() {
    assert!(super::check_ip("192.168.1.50").is_ok());
    assert!(super::check_ip("10.0.0.2").is_ok());
    assert!(super::check_ip("8.8.8.8").is_err());
    assert!(super::check_ip("tv.local").is_err());
}
