// 1.3 Test-Empfänger für „Auf Fernseher zeigen“ ohne echten Fernseher (Abnahme, Entwicklung).
// Spricht CASTV2 über TLS wie der Standard-Medienempfänger und holt jedes geladene Bild/Video selbst ab,
// damit Medien-Links (Marke, Ablauf, Netz, Größe) wie am echten Gerät geprüft werden.
//   cargo run -p uf-app --example fake_tv -- [--port 8009] [--fail-id <Asset-ID>] [--drop-after-load]
// In Unforget dann „TV-IP eingeben …“ mit der IP dieses Rechners. Mit Strg+C beenden.
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Instant;
use uf_app::cast::proto::{self, Msg};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let opt = |n: &str| args.iter().position(|a| a == n).and_then(|i| args.get(i + 1)).cloned();
    let port: u16 = opt("--port").and_then(|p| p.parse().ok()).unwrap_or(8009);
    let fail = opt("--fail-id");
    let drop_after = args.iter().any(|a| a == "--drop-after-load");
    let cert = rcgen::generate_simple_self_signed(vec!["fake-tv".into()]).unwrap();
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(cert.signing_key.serialize_der().into());
    let cfg = Arc::new(
        rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert.cert.der().clone()], key)
            .unwrap(),
    );
    let l = TcpListener::bind(("0.0.0.0", port)).unwrap_or_else(|e| panic!("Port {port}: {e}"));
    println!("Test-Fernseher „Fake-TV“ wartet auf Port {port} (Strg+C beendet)");
    for tcp in l.incoming().flatten() {
        let (cfg, fail) = (cfg.clone(), fail.clone());
        std::thread::spawn(move || {
            let peer = tcp.peer_addr().map(|a| a.to_string()).unwrap_or_default();
            println!("[{peer}] verbunden");
            serve(tcp, cfg, fail.as_deref(), drop_after);
            println!("[{peer}] getrennt");
        });
    }
}

fn serve(tcp: TcpStream, cfg: Arc<rustls::ServerConfig>, fail: Option<&str>, drop_after: bool) {
    let Ok(conn) = rustls::ServerConnection::new(cfg) else { return };
    let mut tls = rustls::StreamOwned::new(conn, tcp);
    let (mut buf, mut rb) = (vec![], [0u8; 8192]);
    let mut state = "IDLE";
    let send = |tls: &mut rustls::StreamOwned<rustls::ServerConnection, TcpStream>, src: &str, ns: &str, v: Value| {
        let m = Msg { source: src.into(), dest: "sender-0".into(), ns: ns.into(), payload: v.to_string() };
        let _ = tls.write_all(&proto::encode(&m));
        let _ = tls.flush();
    };
    let media = |state: &str, rid: &Value| json!({"type": "MEDIA_STATUS", "requestId": rid, "status": [{"mediaSessionId": 1, "playerState": state}]});
    loop {
        let n = match tls.read(&mut rb) {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        buf.extend_from_slice(&rb[..n]);
        let Ok(frames) = proto::take_frames(&mut buf) else {
            println!("  ungültiger Rahmen – Verbindung zu");
            return;
        };
        for m in frames {
            let v: Value = serde_json::from_str(&m.payload).unwrap_or(Value::Null);
            let ty = v["type"].as_str().unwrap_or_default().to_string();
            let rid = v["requestId"].clone();
            if ty != "PING" {
                println!("  ← {ty}");
            }
            match ty.as_str() {
                "PING" => send(&mut tls, &m.dest, proto::NS_HEARTBEAT, json!({"type": "PONG"})),
                "GET_STATUS" if m.ns == proto::NS_RECEIVER => send(&mut tls, "receiver-0", proto::NS_RECEIVER, json!({"type": "RECEIVER_STATUS", "requestId": rid, "status": {"applications": []}})),
                "LAUNCH" => send(&mut tls, "receiver-0", proto::NS_RECEIVER, json!({"type": "RECEIVER_STATUS", "requestId": rid, "status": {"applications": [{"appId": proto::DEFAULT_APP, "sessionId": "s1", "transportId": "t1"}]}})),
                "LOAD" => {
                    let url = v["media"]["contentId"].as_str().unwrap_or_default().to_string();
                    let ct = v["media"]["contentType"].as_str().unwrap_or_default();
                    println!("  LOAD {ct} {url}");
                    let ok = fetch(&url, ct.starts_with("video/"));
                    if !ok || fail.is_some_and(|f| url.contains(&format!("/{f}."))) {
                        send(&mut tls, "t1", proto::NS_MEDIA, json!({"type": "LOAD_FAILED", "requestId": rid}));
                    } else {
                        state = "PLAYING";
                        send(&mut tls, "t1", proto::NS_MEDIA, media(state, &rid));
                    }
                    if drop_after {
                        println!("  --drop-after-load: Fernseher „aus“");
                        let _ = tls.sock.shutdown(std::net::Shutdown::Both);
                        return;
                    }
                }
                "PAUSE" => { state = "PAUSED"; send(&mut tls, "t1", proto::NS_MEDIA, media(state, &rid)); }
                "PLAY" => { state = "PLAYING"; send(&mut tls, "t1", proto::NS_MEDIA, media(state, &rid)); }
                "GET_STATUS" => send(&mut tls, "t1", proto::NS_MEDIA, media(state, &rid)),
                "STOP" => send(&mut tls, "t1", proto::NS_MEDIA, json!({"type": "MEDIA_STATUS", "requestId": rid, "status": [{"mediaSessionId": 1, "playerState": "IDLE", "idleReason": "CANCELLED"}]})),
                _ => {}
            }
        }
    }
}

/// Medien-Link wie der Fernseher abholen: Status, Typ, Größe, bei Bildern die Pixel
fn fetch(url: &str, video: bool) -> bool {
    let t = Instant::now();
    let agent = ureq::Agent::config_builder().http_status_as_error(false).build().new_agent();
    let mut req = agent.get(url);
    if video {
        req = req.header("Range", "bytes=0-1048575");
    }
    match req.call() {
        Ok(mut r) => {
            let st = r.status().as_u16();
            let ty = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            let body = r.body_mut().with_config().limit(200_000_000).read_to_vec().unwrap_or_default();
            let dims = if video { String::new() } else { dims(&body).map(|(w, h)| format!(", {w}×{h} px")).unwrap_or_default() };
            println!("  → HTTP {st} {ty}, {} KB{dims}, {} ms", body.len() / 1024, t.elapsed().as_millis());
            (200..300).contains(&st)
        }
        Err(e) => {
            println!("  → Abruf fehlgeschlagen: {e}");
            false
        }
    }
}

/// Breite × Höhe aus JPEG (SOFn) oder PNG (IHDR)
fn dims(b: &[u8]) -> Option<(u32, u32)> {
    if b.starts_with(b"\x89PNG") && b.len() > 24 {
        return Some((u32::from_be_bytes(b[16..20].try_into().ok()?), u32::from_be_bytes(b[20..24].try_into().ok()?)));
    }
    if !b.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut i = 2;
    while i + 9 < b.len() {
        if b[i] != 0xFF {
            i += 1;
            continue;
        }
        let m = b[i + 1];
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        if (0xC0..=0xCF).contains(&m) && m != 0xC4 && m != 0xC8 && m != 0xCC {
            return Some((u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32, u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32));
        }
        i += 2 + len;
    }
    None
}
