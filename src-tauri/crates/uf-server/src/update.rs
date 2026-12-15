// 0.4.3 Server-Update über die Oberfläche (wie die Windows-App: Hinweis, ein Knopf, fertig).
// Die Prüfung läuft hier im Dienst (höchstens einmal am Tag, nur wenn der Verwalter die Update-Suche erlaubt hat):
// latest.json des neuesten Releases lesen und mit der eigenen Version vergleichen. Den Hinweis sieht nur ein Verwalter.
// Installieren darf der abgeschottete Dienst nicht selbst: er bittet den root-Helfer (unforget-nas --update-socket
// hinter /run/unforget-update.sock) um die EINE feste Aktion „update“. Der Helfer nimmt keinen Befehl, keine URL und
// keinen Pfad an; Version und Prüfsumme holt unforget-update selbst aus latest.json (server/unforget-update.sh).
// unforget-update läuft als eigene systemd-Einheit (unforget-upgrade), bewahrt /opt/unforget als vorige Version auf,
// prüft nach dem Austausch, ob der Dienst antwortet, und tauscht sonst automatisch zurück. Seinen Stand schreibt es
// nach /var/lib/unforget-update/state.json – das liest die Oberfläche (auch nach dem Neustart).
// Andere Installationsarten: Docker (Image neu bauen) und ältere Installationen ohne den Helfer bekommen nur den
// Hinweis mit dem passenden Befehl.
// Prüfen mit anderer Quelle (nur root, Testinstallationen): /etc/unforget/update.conf, Zeilen SCHLÜSSEL=WERT:
//   UF_LATEST_URL=…        latest.json (https:// oder file:///opt/…)
//   UF_CHECK_EVERY=86400   Sekunden zwischen zwei Prüfungen
//   UF_AUTO_AT=03:30       Beginn des nächtlichen Fensters (2 Stunden) für „Automatisch aktualisieren“
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use uf_app::AppHandle;

pub const SOCKET: &str = "/run/unforget-update.sock";
const STATE: &str = "/var/lib/unforget-update/state.json";
const CONF: &str = "/etc/unforget/update.conf";
const FEED: &str = "https://github.com/SkaFUU/Unforget/releases/latest/download/latest.json";
/// Eintrag des Server-Pakets in latest.json (url, sha256). 1.2: zuerst „-2“ (Adresse im neuen Repo), sonst der
/// alte Schlüssel (alte Adresse, für installierte 1.0/1.1)
pub const PLATFORMS: [&str; 2] = ["linux-x86_64-server-2", "linux-x86_64-server"];
/// Länge des nächtlichen Fensters
const WINDOW_MIN: u32 = 120;

#[derive(Clone, Debug, PartialEq)]
pub struct Conf {
    pub feed: String,
    pub every_s: u64,
    pub auto_at: (u32, u32),
}

impl Default for Conf {
    fn default() -> Self {
        Conf { feed: FEED.into(), every_s: 86_400, auto_at: (3, 30) }
    }
}

/// Konfiguration aus Text (KEY=VALUE, # Kommentar); Unbekanntes und Ungültiges bleibt beim Standard
pub fn parse_conf(text: &str) -> Conf {
    let mut c = Conf::default();
    for line in text.lines() {
        let Some((k, v)) = line.trim().split_once('=') else { continue };
        let v = v.trim().trim_matches('"');
        match k.trim() {
            "UF_LATEST_URL" if v.starts_with("https://") || v.starts_with("file:///") => c.feed = v.into(),
            "UF_CHECK_EVERY" => {
                if let Ok(n) = v.parse::<u64>() {
                    c.every_s = n.max(30);
                }
            }
            "UF_AUTO_AT" => {
                if let Some((h, m)) = v.split_once(':').and_then(|(h, m)| Some((h.parse::<u32>().ok()?, m.parse::<u32>().ok()?))) {
                    if h < 24 && m < 60 {
                        c.auto_at = (h, m);
                    }
                }
            }
            _ => {}
        }
    }
    c
}

fn conf_path() -> PathBuf {
    std::env::var_os("UNFORGET_UPDATE_CONF").map(PathBuf::from).unwrap_or_else(|| CONF.into())
}

fn conf() -> Conf {
    std::fs::read_to_string(conf_path()).map(|t| parse_conf(&t)).unwrap_or_default()
}

/// Ist `a` neuer als `b`? Kern (Zahlen an „.“) numerisch, dann wie SemVer: Vorabstand < Freigabe
/// („0.4.3“ < „0.4.3.1“ < „1.0.0-rc.1“ < „1.0.0-rc.2“ < „1.0.0-rc.10“ < „1.0.0“); „+build“ zählt nicht.
/// Gleiche Regel wie ver_newer in unforget-update.sh.
pub fn newer(a: &str, b: &str) -> bool {
    use std::cmp::Ordering::*;
    let split = |s: &str| {
        let s = s.trim().trim_start_matches('v');
        let s = s.split('+').next().unwrap_or("");
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, Some(p.to_string())),
            None => (s, None),
        };
        (core.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>(), pre)
    };
    let ((ca, pa), (cb, pb)) = (split(a), split(b));
    for i in 0..ca.len().max(cb.len()) {
        let (x, y) = (ca.get(i).copied().unwrap_or(0), cb.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    match (pa, pb) {
        (None, None) => false,
        (None, Some(_)) => true,
        (Some(_), None) => false,
        (Some(x), Some(y)) => {
            // Kennungen an „.“: Zahl < Text, Zahlen numerisch, Text wie geschrieben; kürzer < länger
            let (xs, ys): (Vec<&str>, Vec<&str>) = (x.split('.').collect(), y.split('.').collect());
            for (p, q) in xs.iter().zip(&ys) {
                let o = match (p.parse::<u64>(), q.parse::<u64>()) {
                    (Ok(m), Ok(n)) => m.cmp(&n),
                    (Ok(_), Err(_)) => Less,
                    (Err(_), Ok(_)) => Greater,
                    _ => p.cmp(q),
                };
                if o != Equal {
                    return o == Greater;
                }
            }
            xs.len() > ys.len()
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Latest {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub date: String,
    /// enthält latest.json das Server-Paket (sonst holt unforget-update Adresse und Prüfsumme aus dem Release)
    #[serde(default)]
    pub server: bool,
}

/// latest.json lesen (Format der Windows-App, dazu platforms."linux-x86_64-server" mit url und sha256)
pub fn parse_latest(text: &str) -> Result<Latest, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("latest.json: {e}"))?;
    let version = v.get("version").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).ok_or("latest.json: version fehlt")?;
    let p = PLATFORMS.iter().find_map(|k| v.get("platforms").and_then(|p| p.get(*k)));
    let server = p.is_some_and(|p| p.get("url").and_then(Value::as_str).is_some() && p.get("sha256").and_then(Value::as_str).is_some_and(|s| s.len() == 64));
    Ok(Latest {
        version: version.trim().trim_start_matches('v').into(),
        notes: v.get("notes").and_then(Value::as_str).unwrap_or_default().chars().take(4000).collect(),
        date: v.get("pub_date").and_then(Value::as_str).unwrap_or_default().into(),
        server,
    })
}

fn fetch(feed: &str) -> Result<Latest, String> {
    let text = if let Some(p) = feed.strip_prefix("file://") {
        std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?
    } else {
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(30))).build().into();
        let mut r = agent.get(feed).call().map_err(|e| format!("Update-Prüfung fehlgeschlagen: {e}"))?;
        r.body_mut().with_config().limit(256 * 1024).read_to_string().map_err(|e| format!("Update-Prüfung fehlgeschlagen: {e}"))?
    };
    parse_latest(&text)
}

/// Einstellungen und letzter Stand (Datenordner/update.json; gehört dem Dienst)
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Update-Suche: None = noch nicht gefragt (dann wird nicht gesucht), Some(true) = einmal am Tag
    pub check: Option<bool>,
    /// nachts selbst aktualisieren (Standard aus)
    pub auto: bool,
    pub last_check: i64,
    pub latest: Option<Latest>,
    pub error: Option<String>,
    /// Zeitpunkt (at aus state.json) des zuletzt gezeigten Ergebnisses
    pub seen: String,
    /// Datum, an dem das nächtliche Update zuletzt angestoßen wurde (einmal je Nacht)
    pub auto_tried: String,
}

pub struct Updater {
    file: PathBuf,
    s: Mutex<Settings>,
}

/// Wie lässt sich dieser Server aktualisieren?
pub fn mode() -> &'static str {
    if Path::new(&socket()).exists() {
        "ui"
    } else if Path::new("/.dockerenv").exists() {
        "docker"
    } else if cfg!(target_os = "linux") {
        "manual"
    } else {
        "none"
    }
}

fn socket() -> String {
    let real = if cfg!(test) { "/nonexistent/unforget-update.sock" } else { SOCKET };
    std::env::var("UNFORGET_UPDATE_SOCKET").unwrap_or_else(|_| real.into())
}

/// Stand von unforget-update (state.json), wie er ist; fehlt er, null
fn run_state() -> Value {
    let p = std::env::var("UNFORGET_UPDATE_STATE").unwrap_or_else(|_| STATE.into());
    std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

impl Updater {
    pub fn load(data: &Path) -> Updater {
        let file = data.join("update.json");
        let s = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        Updater { file, s: Mutex::new(s) }
    }

    fn save(&self, s: &Settings) {
        let tmp = self.file.with_extension("json.neu");
        if std::fs::write(&tmp, serde_json::to_vec_pretty(s).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(&tmp, &self.file);
        }
    }

    /// Stand für die Oberfläche (nur Verwalter)
    pub fn state(&self) -> Value {
        let s = self.s.lock().clone();
        let current = env!("CARGO_PKG_VERSION");
        let newer_v = s.latest.as_ref().filter(|l| newer(&l.version, current));
        let m = mode();
        let cmd = match m {
            // 1.1.0: fertiges Image (ghcr.io/skafuu/unforget) – neue Version holen und Container neu starten
            "docker" => "docker compose pull && docker compose up -d",
            "manual" => "unforget-update",
            _ => "",
        };
        json!({
            "current": current,
            "latest": s.latest,
            "newer": newer_v.is_some(),
            "check": s.check,
            "auto": s.auto,
            "lastCheck": s.last_check,
            "error": s.error,
            "mode": m,
            "cmd": cmd,
            "run": run_state(),
            "seen": s.seen,
        })
    }

    pub fn check_now(&self) -> Result<(), String> {
        let feed = conf().feed;
        let r = fetch(&feed);
        let mut s = self.s.lock();
        s.last_check = uf_core::db::now_ms();
        match r {
            Ok(l) => {
                if newer(&l.version, env!("CARGO_PKG_VERSION")) && s.latest.as_ref().map(|x| &x.version) != Some(&l.version) {
                    uf_core::uflog!("update", "neue Version {} verfügbar", l.version);
                }
                s.latest = Some(l);
                s.error = None;
                let c = s.clone();
                drop(s);
                self.save(&c);
                Ok(())
            }
            Err(e) => {
                uf_core::uflog!("update", "Prüfung: {e}");
                s.error = Some(e.clone());
                let c = s.clone();
                drop(s);
                self.save(&c);
                Err(e)
            }
        }
    }

    /// Helfer bitten, zu aktualisieren (feste Aktion, nichts sonst)
    pub fn install(&self, why: &str) -> Result<String, String> {
        if mode() != "ui" {
            return Err("Dieser Server lässt sich nicht aus der Oberfläche aktualisieren.".into());
        }
        let r = call_helper();
        match &r {
            Ok(m) => uf_core::uflog!("update", "{why}: gestartet ({m})"),
            Err(e) => uf_core::uflog!("update", "{why}: abgelehnt: {e}"),
        }
        r
    }

    /// Verwalter: Oberfläche → Dienst
    pub fn op(&self, a: &Value) -> Result<Value, String> {
        match a.get("op").and_then(Value::as_str).unwrap_or_default() {
            "state" => {}
            "set" => {
                let mut s = self.s.lock();
                if let Some(v) = a.get("check") {
                    s.check = v.as_bool();
                    if s.check != Some(true) {
                        s.auto = false;
                    }
                }
                if let Some(v) = a.get("auto").and_then(Value::as_bool) {
                    s.auto = v;
                    if v {
                        s.check = Some(true);
                    }
                }
                let c = s.clone();
                drop(s);
                self.save(&c);
            }
            "check" => self.check_now()?,
            "install" => {
                self.install("Update über die Oberfläche")?;
            }
            // Ergebnis (aktualisiert / zurückgerollt / abgebrochen) gesehen
            "seen" => {
                let mut s = self.s.lock();
                s.seen = a.get("at").and_then(Value::as_str).unwrap_or_default().chars().take(64).collect();
                let c = s.clone();
                drop(s);
                self.save(&c);
            }
            _ => return Err("unbekannt".into()),
        }
        Ok(self.state())
    }

    /// Hintergrund: einmal am Tag prüfen (wenn erlaubt), nachts selbst aktualisieren (wenn eingeschaltet und frei)
    pub fn start(self: &Arc<Self>, app: AppHandle) {
        let me = self.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(if cfg!(test) { 1 } else { 60 }));
            let c = conf();
            let (check, last, auto) = {
                let s = me.s.lock();
                (s.check, s.last_check, s.auto)
            };
            if check == Some(true) && uf_core::db::now_ms() - last >= c.every_s as i64 * 1000 {
                let _ = me.check_now();
            }
            if auto && mode() == "ui" {
                me.auto_tick(&c, chrono::Local::now().naive_local(), || uf_app::busy(&app));
            }
        });
    }

    /// Nächtliches Update: im Fenster, neuere Version bekannt, nichts läuft, heute noch nicht versucht
    pub fn auto_tick(&self, c: &Conf, now: chrono::NaiveDateTime, busy: impl Fn() -> bool) -> bool {
        use chrono::Timelike;
        let day = now.date().to_string();
        let mins = now.hour() * 60 + now.minute();
        let start = c.auto_at.0 * 60 + c.auto_at.1;
        let in_window = (mins + 24 * 60 - start) % (24 * 60) < WINDOW_MIN;
        let mut s = self.s.lock();
        let due = s.latest.as_ref().is_some_and(|l| newer(&l.version, env!("CARGO_PKG_VERSION")));
        if !in_window || !due || s.auto_tried == day || busy() {
            return false;
        }
        s.auto_tried = day;
        let snap = s.clone();
        drop(s);
        self.save(&snap);
        self.install("Nächtliches Update").is_ok()
    }
}

#[cfg(unix)]
fn call_helper() -> Result<String, String> {
    use std::io::{BufRead, Write};
    let mut st = std::os::unix::net::UnixStream::connect(socket()).map_err(|e| format!("Update-Helfer: {e}"))?;
    st.set_read_timeout(Some(Duration::from_secs(30))).ok();
    writeln!(st, "{}", json!({ "cmd": "update" })).map_err(|e| e.to_string())?;
    let mut line = String::new();
    std::io::BufReader::new(&st).read_line(&mut line).map_err(|e| format!("Update-Helfer: {e}"))?;
    let v: Value = serde_json::from_str(&line).map_err(|_| format!("Update-Helfer: unerwartete Antwort {line:?}"))?;
    match (v.get("ok").and_then(Value::as_str), v.get("err").and_then(Value::as_str)) {
        (Some(o), _) => Ok(o.to_string()),
        (_, Some(e)) => Err(e.to_string()),
        _ => Err("Update-Helfer: leere Antwort".into()),
    }
}

#[cfg(not(unix))]
fn call_helper() -> Result<String, String> {
    Err("Nur auf dem Linux-Server.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("0.4.3", "0.4.2"));
        assert!(newer("0.10.0", "0.9.9"));
        assert!(newer("v0.4.3", "0.4.2"));
        assert!(newer("0.4.3.1", "0.4.3"));
        assert!(newer("0.4.4-test", "0.4.3"));
        assert!(!newer("0.4.2", "0.4.2"));
        assert!(!newer("0.4.2", "0.4.3"));
        assert!(!newer("", "0.4.3"));
        // A4: Vorabstände (Kandidat vor 1.0)
        assert!(newer("1.0.0-rc.1", "0.4.5"));
        assert!(newer("1.0.0", "1.0.0-rc.1"));
        assert!(!newer("1.0.0-rc.1", "1.0.0"));
        assert!(newer("1.0.0-rc.2", "1.0.0-rc.1"));
        assert!(newer("1.0.0-rc.10", "1.0.0-rc.9"));
        assert!(!newer("1.0.0-rc.1", "1.0.0-rc.1"));
        assert!(newer("1.0.1", "1.0.0-rc.5"));
        assert!(newer("0.4.4", "0.4.4-test"));
    }

    #[test]
    fn latest_json() {
        // Format von 0.4.2 (nur Windows): Version gilt, Server-Paket fehlt
        let old = r#"{"version":"0.4.2","notes":"Neu: Text","pub_date":"2026-12-02T11:44:38Z","platforms":{"windows-x86_64":{"signature":"x","url":"https://…/Unforget-Update-0.4.2.exe"}}}"#;
        let l = parse_latest(old).unwrap();
        assert_eq!((l.version.as_str(), l.server), ("0.4.2", false));
        let sha = "a".repeat(64);
        let new = format!(r#"{{"version":"v0.4.3","notes":"n","platforms":{{"linux-x86_64-server":{{"url":"https://github.com/x.tar.gz","sha256":"{sha}"}}}}}}"#);
        let l = parse_latest(&new).unwrap();
        assert_eq!((l.version.as_str(), l.server), ("0.4.3", true));
        // 1.2: nur der neue Schlüssel reicht auch
        let two = format!(r#"{{"version":"1.2.0","platforms":{{"linux-x86_64-server-2":{{"url":"https://github.com/y.tar.gz","sha256":"{sha}"}}}}}}"#);
        assert!(parse_latest(&two).unwrap().server);
        assert!(parse_latest("{}").is_err());
        assert!(parse_latest("kein json").is_err());
    }

    #[test]
    fn conf_lines() {
        let c = parse_conf("# Test\nUF_LATEST_URL=file:///opt/uf-feed/latest.json\nUF_CHECK_EVERY=60\nUF_AUTO_AT=14:05\nANDERES=1\n");
        assert_eq!(c, Conf { feed: "file:///opt/uf-feed/latest.json".into(), every_s: 60, auto_at: (14, 5) });
        // nur https oder file:///, Zeit gültig, Abstand mindestens 30 s
        let c = parse_conf("UF_LATEST_URL=http://x/latest.json\nUF_AUTO_AT=25:00\nUF_CHECK_EVERY=1");
        assert_eq!((c.feed.as_str(), c.auto_at, c.every_s), (FEED, (3, 30), 30));
    }

    #[test]
    fn nightly_only_in_window_when_idle_and_once() {
        let dir = std::env::temp_dir().join(format!("uf-upd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let u = Updater::load(&dir);
        u.s.lock().latest = Some(Latest { version: "99.0.0".into(), ..Default::default() });
        u.s.lock().auto = true;
        let c = Conf { auto_at: (3, 30), ..Default::default() };
        let at = |h, m| chrono::NaiveDate::from_ymd_opt(2026, 12, 3).unwrap().and_hms_opt(h, m, 0).unwrap();
        // außerhalb des Fensters: nichts
        assert!(!u.auto_tick(&c, at(2, 0), || false));
        assert_eq!(u.s.lock().auto_tried, "");
        // im Fenster, aber Abgleich läuft: warten
        assert!(!u.auto_tick(&c, at(3, 40), || true));
        assert_eq!(u.s.lock().auto_tried, "");
        // im Fenster und frei: versucht (Helfer fehlt im Test -> false), aber für heute vermerkt
        assert!(!u.auto_tick(&c, at(4, 0), || false));
        assert_eq!(u.s.lock().auto_tried, "2026-12-03");
        // Fenster über Mitternacht
        let c2 = Conf { auto_at: (23, 30), ..Default::default() };
        u.s.lock().auto_tried.clear();
        assert!(!u.auto_tick(&c2, at(0, 15), || false));
        assert_eq!(u.s.lock().auto_tried, "2026-12-03");
        // keine neuere Version: nichts
        u.s.lock().auto_tried.clear();
        u.s.lock().latest = Some(Latest { version: "0.0.1".into(), ..Default::default() });
        assert!(!u.auto_tick(&c, at(4, 0), || false));
        assert_eq!(u.s.lock().auto_tried, "");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_check_off_turns_auto_off() {
        let dir = std::env::temp_dir().join(format!("uf-upd2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let u = Updater::load(&dir);
        let st = u.op(&json!({ "op": "set", "auto": true })).unwrap();
        assert_eq!((st["auto"].as_bool(), st["check"].as_bool()), (Some(true), Some(true)), "auto braucht die Suche");
        let st = u.op(&json!({ "op": "set", "check": false })).unwrap();
        assert_eq!((st["auto"].as_bool(), st["check"].as_bool()), (Some(false), Some(false)));
        // gespeichert
        let u2 = Updater::load(&dir);
        assert_eq!(u2.s.lock().check, Some(false));
        assert!(u.op(&json!({ "op": "install" })).is_err(), "ohne Helfer kein Update");
        assert!(u.op(&json!({ "op": "rm -rf" })).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
