// 1.4 Fernseher koppeln. Der Fernseher (TV-App bzw. /tv/ im Browser) holt sich einen 6-stelligen Code und ein
// geheimes Abholzeichen. Ein angemeldetes Konto gibt den Code am Handy/PC ein („Fernseher anmelden“); danach holt der
// Fernseher mit dem Abholzeichen seine eigene Sitzung für dieses Konto ab. Code 10 Minuten gültig, nur einmal,
// Fehlversuche je Adresse gesperrt wie beim Anmelden. Die Sitzungen der Fernseher stehen in server-tv.json (nur Hashes)
// und lassen sich einzeln abmelden.
use crate::auth::{random_hex, skey, Auth};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const FILE: &str = "server-tv.json";
const VALID: Duration = Duration::from_secs(10 * 60);
/// offene Codes insgesamt bzw. je Adresse (niemand soll den Server mit Codes füllen)
const MAX_OPEN: usize = 50;
const MAX_PER_IP: usize = 5;

struct Pending {
    code: String,
    /// blake3 des Abholzeichens
    secret: String,
    ip: String,
    name: String,
    at: Instant,
    account: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Dev {
    /// blake3 der Sitzungskennung (wie in server-sessions.json)
    key: String,
    account: i64,
    name: String,
    created: u64,
}

#[derive(Debug, PartialEq)]
pub enum Poll {
    Wait,
    Done(String),
    Gone,
}

pub struct Tv {
    file: PathBuf,
    open: Mutex<Vec<Pending>>,
    devs: Mutex<Vec<Dev>>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn clean_name(n: &str) -> String {
    let n: String = n.chars().filter(|c| !c.is_control()).take(40).collect();
    let n = n.trim();
    if n.is_empty() { "Fernseher".into() } else { n.to_string() }
}

/// QR-Code für das Handy: Adresse der Oberfläche mit dem Code (#tv=123456 öffnet dort „Fernseher anmelden“).
/// base kommt vom Fernseher (seine Adresse des Servers) – nur einfache http(s)-Adressen
pub fn qr(base: &str, code: &str) -> Option<String> {
    let rest = base.strip_prefix("http://").or_else(|| base.strip_prefix("https://"))?;
    let ok = !rest.is_empty() && rest.len() < 200 && rest.chars().all(|c| c.is_ascii_alphanumeric() || ".-:[]/".contains(c));
    if !ok {
        return None;
    }
    let text = format!("{}/#tv={code}", base.trim_end_matches('/'));
    qrcode::QrCode::new(text.as_bytes()).ok().map(|q| q.render::<qrcode::render::svg::Color>().min_dimensions(260, 260).quiet_zone(true).build())
}

impl Tv {
    pub fn load(data: &Path) -> Tv {
        let file = data.join(FILE);
        let devs = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Tv { file, open: Mutex::new(Vec::new()), devs: Mutex::new(devs) }
    }

    fn save(&self) {
        let body = serde_json::to_vec_pretty(&*self.devs.lock()).unwrap_or_default();
        let tmp = self.file.with_extension("json.neu");
        if std::fs::write(&tmp, body).and_then(|_| std::fs::rename(&tmp, &self.file)).is_err() {
            uf_core::uflog!("server", "Fernseher nicht gespeichert");
        }
    }

    /// Fernseher fragt einen Code an: (Code, Abholzeichen)
    pub fn start(&self, ip: &str, name: &str) -> Result<(String, String), String> {
        let mut open = self.open.lock();
        open.retain(|p| p.at.elapsed() < VALID);
        if open.len() >= MAX_OPEN || open.iter().filter(|p| p.ip == ip).count() >= MAX_PER_IP {
            return Err("Zu viele offene Codes – bitte etwas warten.".into());
        }
        let code = loop {
            let k = uf_core::syncwire::new_key();
            let n = u32::from_le_bytes([k[0], k[1], k[2], k[3]]) % 1_000_000;
            let c = format!("{n:06}");
            if !open.iter().any(|p| p.code == c) {
                break c;
            }
        };
        let secret = random_hex(24);
        open.push(Pending { code: code.clone(), secret: skey(&secret), ip: ip.to_string(), name: clean_name(name), at: Instant::now(), account: None });
        Ok((code, secret))
    }

    /// Konto bestätigt den Code (am Handy/PC eingegeben). Liefert den Namen des Fernsehers.
    pub fn confirm(&self, auth: &Auth, ip: &str, account: i64, code: &str) -> Result<String, String> {
        if auth.locked(ip) {
            return Err("Zu viele Versuche – bitte eine Minute warten.".into());
        }
        let code: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
        let mut open = self.open.lock();
        open.retain(|p| p.at.elapsed() < VALID);
        match open.iter_mut().find(|p| p.code == code && p.account.is_none()) {
            Some(p) if code.len() == 6 => {
                p.account = Some(account);
                Ok(p.name.clone())
            }
            _ => {
                drop(open);
                auth.fail(ip);
                Err("Code falsch oder abgelaufen.".into())
            }
        }
    }

    /// Fernseher fragt nach: noch warten, fertig (neue Sitzung) oder abgelaufen/unbekannt
    pub fn poll(&self, auth: &Auth, secret: &str) -> Poll {
        let key = skey(secret);
        let mut open = self.open.lock();
        open.retain(|p| p.at.elapsed() < VALID);
        let Some(i) = open.iter().position(|p| p.secret == key) else { return Poll::Gone };
        let Some(account) = open[i].account else { return Poll::Wait };
        // nur einmal: der Eintrag verschwindet mit dem Abholen
        let p = open.remove(i);
        drop(open);
        let sid = auth.new_session(account);
        self.devs.lock().push(Dev { key: skey(&sid), account, name: p.name, created: now_ms() });
        self.save();
        Poll::Done(sid)
    }

    /// Ist diese Sitzung ein Fernseher? (dann verlängert sich die Sitzung bei Benutzung)
    pub fn is_tv(&self, sid: &str) -> bool {
        let k = skey(sid);
        self.devs.lock().iter().any(|d| d.key == k)
    }

    /// Fernseher dieses Kontos (abgelaufene/abgemeldete fallen weg). id = Anfang des Hashes
    pub fn list(&self, auth: &Auth, account: i64) -> Vec<serde_json::Value> {
        let mut devs = self.devs.lock();
        let before = devs.len();
        devs.retain(|d| auth.has_key(&d.key));
        let changed = devs.len() != before;
        let v = devs.iter().filter(|d| d.account == account).map(|d| serde_json::json!({ "id": &d.key[..16], "name": d.name, "created": d.created })).collect();
        drop(devs);
        if changed {
            self.save();
        }
        v
    }

    /// Fernseher abmelden (nur eigene)
    pub fn remove(&self, auth: &Auth, account: i64, id: &str) -> Result<(), String> {
        let mut devs = self.devs.lock();
        let Some(i) = devs.iter().position(|d| d.account == account && id.len() == 16 && d.key.starts_with(id)) else {
            return Err("Fernseher nicht gefunden.".into());
        };
        let d = devs.remove(i);
        drop(devs);
        auth.end_key(&d.key);
        self.save();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Role;

    fn setup(name: &str) -> (PathBuf, Auth, Tv, i64, i64) {
        let dir = std::env::temp_dir().join(format!("uf-tv-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = Auth::load(&dir);
        let code = a.setup_code.lock().clone().unwrap();
        let sid = a.setup("1.1.1.1", &code, "Verwalter", "verwalter-pw-1").unwrap();
        let admin = a.session(Some(&sid)).unwrap().id;
        let anna = a.create("Anna", "anna-pw-12", Role::Member).unwrap();
        let tv = Tv::load(&dir);
        (dir, a, tv, admin, anna)
    }

    /// Code einmal gültig, Sitzung gehört dem bestätigenden Konto, Abholen nur einmal
    #[test]
    fn pair_once_for_account() {
        let (dir, a, tv, _admin, anna) = setup("once");
        let (code, secret) = tv.start("2.2.2.2", "Wohnzimmer").unwrap();
        assert_eq!(code.len(), 6);
        assert_eq!(tv.poll(&a, &secret), Poll::Wait);
        assert_eq!(tv.confirm(&a, "3.3.3.3", anna, &code).unwrap(), "Wohnzimmer");
        assert!(tv.confirm(&a, "3.3.3.3", anna, &code).is_err(), "Code nur einmal");
        let Poll::Done(sid) = tv.poll(&a, &secret) else { panic!("nicht fertig") };
        assert_eq!(a.session(Some(&sid)).unwrap().id, anna, "Sitzung des bestätigenden Kontos");
        assert_eq!(tv.poll(&a, &secret), Poll::Gone, "Abholen nur einmal");
        assert_eq!(tv.poll(&a, "falsch"), Poll::Gone);
        assert!(tv.is_tv(&sid));
        // Liste je Konto; nach Neustart noch da; abmelden beendet die Sitzung
        assert_eq!(tv.list(&a, anna).len(), 1);
        assert!(tv.list(&a, _admin).is_empty(), "Konten getrennt");
        let tv2 = Tv::load(&dir);
        let id = tv2.list(&a, anna)[0]["id"].as_str().unwrap().to_string();
        assert!(tv2.remove(&a, _admin, &id).is_err(), "fremden Fernseher nicht abmelden");
        tv2.remove(&a, anna, &id).unwrap();
        assert!(a.session(Some(&sid)).is_none(), "abgemeldet");
        assert!(tv2.list(&a, anna).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Fehlversuche sperren die Adresse; zu viele offene Codes je Adresse werden abgelehnt
    #[test]
    fn throttle() {
        let (dir, a, tv, admin, _) = setup("thr");
        let (code, _) = tv.start("2.2.2.2", "").unwrap();
        for _ in 0..5 {
            assert!(tv.confirm(&a, "4.4.4.4", admin, "12345").is_err());
        }
        let e = tv.confirm(&a, "4.4.4.4", admin, &code).unwrap_err();
        assert!(e.contains("Zu viele"), "{e}");
        assert!(tv.confirm(&a, "5.5.5.5", admin, &code).is_ok(), "andere Adresse geht");
        for _ in 0..4 {
            tv.start("2.2.2.2", "x").unwrap();
        }
        assert!(tv.start("2.2.2.2", "x").is_err(), "höchstens 5 offen je Adresse");
        assert!(tv.start("6.6.6.6", "x").is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Nach 10 Minuten ist der Code abgelaufen
    #[test]
    fn expires() {
        let (dir, a, tv, admin, _) = setup("exp");
        let (code, secret) = tv.start("2.2.2.2", "TV").unwrap();
        tv.open.lock()[0].at = Instant::now() - VALID - Duration::from_secs(1);
        assert!(tv.confirm(&a, "3.3.3.3", admin, &code).is_err());
        assert_eq!(tv.poll(&a, &secret), Poll::Gone);
        assert!(tv.open.lock().is_empty(), "aufgeräumt");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
