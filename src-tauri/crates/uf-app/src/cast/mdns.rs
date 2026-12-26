// 1.3 Cast: Fernseher im Netz finden (mDNS, _googlecast._tcp.local). Ohne eigene Bibliothek: eine Anfrage an
// 224.0.0.251:5353 von einem freien Port aus – die Geräte antworten dann direkt an diesen Port (RFC 6762 6.7,
// „legacy unicast“). So braucht es weder Port 5353 noch (am Handy) eine Multicast-Sperre für Antworten.
// Findet das nichts (Gäste-WLAN, Docker ohne network_mode host …), bleibt „TV-IP eingeben“.
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

pub const SERVICE: &str = "_googlecast._tcp.local";

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    /// Kennung (TXT id, sonst IP)
    pub id: String,
    /// Name, den der Fernseher zeigt (TXT fn)
    pub name: String,
    /// Modell (TXT md)
    pub model: String,
    pub ip: String,
    pub port: u16,
    /// von Hand eingetragen („TV-IP eingeben“)
    #[serde(default)]
    pub manual: bool,
}

/// Anfrage nach PTR _googlecast._tcp.local (QU-Bit: Antwort bitte direkt)
pub fn query_packet() -> Vec<u8> {
    let mut p = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in SERVICE.split('.') {
        p.push(label.len() as u8);
        p.extend_from_slice(label.as_bytes());
    }
    p.push(0);
    p.extend_from_slice(&12u16.to_be_bytes());
    p.extend_from_slice(&0x8001u16.to_be_bytes());
    p
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]))
}

/// Name ab Stelle i (mit Verweisen); liefert Name und Stelle danach
fn name_at(b: &[u8], mut i: usize) -> Option<(String, usize)> {
    let mut parts: Vec<String> = vec![];
    let mut end = None;
    for _ in 0..64 {
        let len = *b.get(i)? as usize;
        if len == 0 {
            return Some((parts.join("."), end.unwrap_or(i + 1)));
        }
        if len & 0xc0 == 0xc0 {
            let ptr = (len & 0x3f) << 8 | *b.get(i + 1)? as usize;
            end.get_or_insert(i + 2);
            i = ptr;
            continue;
        }
        parts.push(String::from_utf8_lossy(b.get(i + 1..i + 1 + len)?).into_owned());
        i += 1 + len;
    }
    None
}

#[derive(Default, Debug)]
struct Inst {
    target: String,
    port: u16,
    txt: HashMap<String, String>,
}

/// Antwort lesen: Geräte (Instanz → Name/Port/TXT, IP aus A-Eintrag, sonst Absender)
pub fn parse(b: &[u8], from: Ipv4Addr) -> Vec<Device> {
    let (Some(qd), Some(an), Some(ns), Some(ar)) = (u16_at(b, 4), u16_at(b, 6), u16_at(b, 8), u16_at(b, 10)) else { return vec![] };
    let mut i = 12;
    for _ in 0..qd {
        let Some((_, j)) = name_at(b, i) else { return vec![] };
        i = j + 4;
    }
    let mut ptrs: Vec<String> = vec![];
    let mut inst: HashMap<String, Inst> = HashMap::new();
    let mut addr: HashMap<String, Ipv4Addr> = HashMap::new();
    for _ in 0..(an as usize + ns as usize + ar as usize) {
        let Some((name, j)) = name_at(b, i) else { break };
        let (Some(ty), Some(len)) = (u16_at(b, j), u16_at(b, j + 8)) else { break };
        let rd = j + 10;
        let Some(data) = b.get(rd..rd + len as usize) else { break };
        let lname = name.to_lowercase();
        match ty {
            12 if lname == SERVICE => {
                if let Some((t, _)) = name_at(b, rd) {
                    ptrs.push(t);
                }
            }
            33 if data.len() >= 6 => {
                let e = inst.entry(lname).or_default();
                e.port = u16::from_be_bytes([data[4], data[5]]);
                e.target = name_at(b, rd + 6).map(|x| x.0.to_lowercase()).unwrap_or_default();
            }
            16 => {
                let e = inst.entry(lname).or_default();
                let mut k = 0;
                while k < data.len() {
                    let n = data[k] as usize;
                    if let Some(s) = data.get(k + 1..k + 1 + n) {
                        let s = String::from_utf8_lossy(s);
                        if let Some((a, v)) = s.split_once('=') {
                            e.txt.insert(a.to_lowercase(), v.to_string());
                        }
                    }
                    k += 1 + n;
                }
            }
            1 if data.len() == 4 => {
                addr.insert(lname, Ipv4Addr::new(data[0], data[1], data[2], data[3]));
            }
            _ => {}
        }
        i = rd + len as usize;
    }
    // Instanzen aus PTR, sonst alle mit SRV/TXT (manche Geräte schicken PTR nicht mit)
    let mut names: Vec<String> = ptrs.iter().map(|p| p.to_lowercase()).collect();
    for k in inst.keys() {
        if k.ends_with(SERVICE) && !names.contains(k) {
            names.push(k.clone());
        }
    }
    names
        .into_iter()
        .map(|n| (inst.remove(&n).unwrap_or_default(), n))
        // reine Lautsprecher (Nest Mini, AV-Receiver, Gruppen): TXT ca ohne Bit 0 „Bild“ → nicht anbieten
        .filter(|(e, _)| e.txt.get("ca").and_then(|c| c.parse::<u64>().ok()).map_or(true, |c| c & 1 == 1))
        .map(|(e, n)| {
            let ip = addr.get(&e.target).copied().unwrap_or(from);
            let label = n.strip_suffix(&format!(".{SERVICE}")).unwrap_or(&n).to_string();
            Device {
                id: e.txt.get("id").cloned().unwrap_or_else(|| ip.to_string()),
                name: e.txt.get("fn").cloned().filter(|s| !s.is_empty()).unwrap_or(label),
                model: e.txt.get("md").cloned().unwrap_or_default(),
                ip: ip.to_string(),
                port: if e.port == 0 { 8009 } else { e.port },
                manual: false,
            }
        })
        .collect()
}

/// im Netz suchen (wait: wie lange auf Antworten warten). target: Ziel der Anfrage (Tests: eigener Port)
pub fn discover_at(target: SocketAddr, wait: Duration) -> std::io::Result<Vec<Device>> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    let _ = s.set_multicast_ttl_v4(255);
    let q = query_packet();
    s.send_to(&q, target)?;
    let start = Instant::now();
    let mut found: Vec<Device> = vec![];
    let mut buf = [0u8; 9000];
    let mut resent = false;
    while start.elapsed() < wait {
        // nach einem Drittel der Zeit noch einmal fragen (UDP kann verloren gehen)
        if !resent && start.elapsed() > wait / 3 {
            resent = true;
            let _ = s.send_to(&q, target);
        }
        s.set_read_timeout(Some((wait - start.elapsed()).max(Duration::from_millis(10))))?;
        match s.recv_from(&mut buf) {
            Ok((n, SocketAddr::V4(from))) => {
                for d in parse(&buf[..n], *from.ip()) {
                    if !found.iter().any(|f| f.id == d.id) {
                        found.push(d);
                    }
                }
            }
            Ok(_) => {}
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => break,
            // Windows: ICMP „Port nicht erreichbar“ einer früheren Sendung – weiter warten
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
            Err(e) => return Err(e),
        }
    }
    found.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(found)
}

pub fn discover(wait: Duration) -> std::io::Result<Vec<Device>> {
    discover_at(SocketAddr::from((Ipv4Addr::new(224, 0, 0, 251), 5353)), wait)
}

/// Antwort eines Geräts bauen (Tests: Fake-Empfänger)
pub fn answer(instance: &str, host: &str, ip: Ipv4Addr, port: u16, txt: &[(&str, &str)]) -> Vec<u8> {
    fn name(p: &mut Vec<u8>, n: &str) {
        for l in n.split('.') {
            p.push(l.len() as u8);
            p.extend_from_slice(l.as_bytes());
        }
        p.push(0);
    }
    fn rr(p: &mut Vec<u8>, n: &str, ty: u16, data: &[u8]) {
        name(p, n);
        p.extend_from_slice(&ty.to_be_bytes());
        p.extend_from_slice(&1u16.to_be_bytes());
        p.extend_from_slice(&120u32.to_be_bytes());
        p.extend_from_slice(&(data.len() as u16).to_be_bytes());
        p.extend_from_slice(data);
    }
    let full = format!("{instance}.{SERVICE}");
    let mut p = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 3];
    let mut d = vec![];
    name(&mut d, &full);
    rr(&mut p, SERVICE, 12, &d);
    let mut srv = vec![0, 0, 0, 0];
    srv.extend_from_slice(&port.to_be_bytes());
    name(&mut srv, host);
    rr(&mut p, &full, 33, &srv);
    let mut t = vec![];
    for (k, v) in txt {
        let s = format!("{k}={v}");
        t.push(s.len() as u8);
        t.extend_from_slice(s.as_bytes());
    }
    rr(&mut p, &full, 16, &t);
    rr(&mut p, host, 1, &ip.octets());
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_answer() {
        let a = answer("Chromecast-abc", "abc.local", Ipv4Addr::new(192, 168, 1, 50), 8009, &[("id", "abc"), ("fn", "Wohnzimmer"), ("md", "Chromecast")]);
        let d = parse(&a, Ipv4Addr::new(10, 0, 0, 1));
        assert_eq!(d, vec![Device { id: "abc".into(), name: "Wohnzimmer".into(), model: "Chromecast".into(), ip: "192.168.1.50".into(), port: 8009, manual: false }]);
    }

    #[test]
    fn speakers_are_skipped() {
        let tv = answer("tv", "tv.local", Ipv4Addr::new(192, 168, 1, 50), 8009, &[("id", "tv"), ("ca", "463365")]);
        let spk = answer("spk", "spk.local", Ipv4Addr::new(192, 168, 1, 51), 8009, &[("id", "spk"), ("ca", "2052")]);
        assert_eq!(parse(&tv, Ipv4Addr::LOCALHOST).len(), 1);
        assert!(parse(&spk, Ipv4Addr::LOCALHOST).is_empty());
    }

    #[test]
    fn compressed_names() {
        // Antwort mit Verweis: PTR-Ziel zeigt auf den Dienstnamen in der Frage
        let mut p = vec![0, 0, 0x84, 0, 0, 1, 0, 1, 0, 0, 0, 0];
        let q = query_packet();
        p.extend_from_slice(&q[12..]);
        // Antwort: Name = Verweis auf 12, PTR, Daten = "tv" + Verweis auf 12
        p.extend_from_slice(&[0xc0, 12, 0, 12, 0, 1, 0, 0, 0, 120, 0, 5, 2, b't', b'v', 0xc0, 12]);
        let d = parse(&p, Ipv4Addr::new(192, 168, 1, 9));
        assert_eq!(d.len(), 1);
        assert_eq!((d[0].name.as_str(), d[0].ip.as_str(), d[0].port), ("tv", "192.168.1.9", 8009));
    }

    #[test]
    fn garbage_is_empty() {
        assert!(parse(&[1, 2, 3], Ipv4Addr::LOCALHOST).is_empty());
        assert!(parse(&[0, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0, 0xc0, 12], Ipv4Addr::LOCALHOST).is_empty());
    }
}
