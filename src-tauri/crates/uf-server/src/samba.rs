// 0.4 Samba aus dem Server: Plan aus Freigaben, Rechten und Konten bauen und ueber den root-Helfer anwenden.
// Der Helfer laeuft als eigener Dienst hinter /run/unforget-nas.sock (der Unforget-Dienst selbst bleibt
// abgeschottet: NoNewPrivileges, ProtectSystem=strict). Ohne Socket (Windows beim Entwickeln, Docker, nicht
// eingerichtet) passiert nichts – die Oberflaeche zeigt dann „Samba nicht eingerichtet“. Fehler beim Anwenden
// aendern nichts an Unforgets eigenen Daten; sie werden gemeldet und beim naechsten Speichern erneut versucht.
use crate::auth::Auth;
use crate::samba_conf::{Plan, Share, User};
use serde_json::Value;
use uf_core::rusqlite::Connection;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// --no-samba (Pruefinstanzen): Helfer nie aufrufen, Samba gilt als nicht eingerichtet
static OFF: AtomicBool = AtomicBool::new(false);
/// Kennung dieser Instanz fuer den Helfer (Besitzer von unforget.conf): ihr Datenordner, absolut
static ME: OnceLock<String> = OnceLock::new();

pub fn init(data: &std::path::Path, off: bool) {
    OFF.store(off, Ordering::Relaxed);
    let abs = std::fs::canonicalize(data).unwrap_or_else(|_| data.to_path_buf());
    let _ = ME.set(abs.to_string_lossy().replace('\\', "/"));
}

pub fn me() -> &'static str {
    ME.get().map(String::as_str).unwrap_or("")
}

/// Socket des Helfers ($UNFORGET_NAS_SOCKET zum Testen)
/// Tests nie gegen den echten Helfer (auf einem Server mit Samba schrieben sie sonst unforget.conf um)
fn socket() -> String {
    let real = if cfg!(test) { "/nonexistent/unforget-nas.sock" } else { "/run/unforget-nas.sock" };
    std::env::var("UNFORGET_NAS_SOCKET").unwrap_or_else(|_| real.into())
}

/// Helfer erreichbar (und nicht mit --no-samba ausgeschaltet)?
pub fn helper() -> Option<String> {
    let s = socket();
    (cfg!(unix) && !OFF.load(Ordering::Relaxed) && std::path::Path::new(&s).exists()).then_some(s)
}

fn call(args: &[&str], input: Option<&str>) -> Result<String, String> {
    call_t(args, input, 60)
}

#[cfg(unix)]
fn call_t(args: &[&str], input: Option<&str>, secs: u64) -> Result<String, String> {
    use std::io::{BufRead, Write};
    let s = helper().ok_or("Samba ist auf diesem Server nicht eingerichtet (Dienst unforget-nas fehlt).")?;
    let mut st = std::os::unix::net::UnixStream::connect(&s).map_err(|e| format!("Samba-Helfer: {e}"))?;
    st.set_read_timeout(Some(std::time::Duration::from_secs(secs))).ok();
    let (cmd, rest) = args.split_first().ok_or("kein Befehl")?;
    let req = serde_json::json!({ "cmd": cmd, "args": rest, "input": input.unwrap_or(""), "owner": me() });
    writeln!(st, "{req}").map_err(|e| e.to_string())?;
    let mut line = String::new();
    std::io::BufReader::new(&st).read_line(&mut line).map_err(|e| format!("Samba-Helfer: {e}"))?;
    let v: Value = serde_json::from_str(&line).map_err(|_| format!("Samba-Helfer: unerwartete Antwort {line:?}"))?;
    match (v.get("ok").and_then(Value::as_str), v.get("err").and_then(Value::as_str)) {
        (Some(o), _) => Ok(o.to_string()),
        (_, Some(e)) => Err(e.to_string()),
        _ => Err("Samba-Helfer: leere Antwort".into()),
    }
}

#[cfg(not(unix))]
fn call_t(_args: &[&str], _input: Option<&str>, _secs: u64) -> Result<String, String> {
    Err("Samba gibt es nur auf dem Linux-Server.".into())
}

/// Plan: jede Freigabe mit den aktiven Konten, die ein Recht haben
pub fn plan(c: &Connection, auth: &Auth) -> Result<Plan, String> {
    let e = |x: anyhow::Error| x.to_string();
    let shares = uf_core::nas::shares(c).map_err(e)?;
    let rights = uf_core::nas::rights(c).map_err(e)?;
    let accounts = auth.list();
    let mut out = Plan::default();
    for s in shares {
        let users: Vec<User> = rights
            .iter()
            .filter(|r| r.share_id == s.id && r.level > 0)
            .filter_map(|r| accounts.iter().find(|a| a.id == r.account && !a.disabled).map(|a| User { smb: a.smb.clone(), level: r.level }))
            .collect();
        let trash_dir = if std::path::Path::new(&s.path).join(uf_core::trash::DIR_EN).exists() && !std::path::Path::new(&s.path).join(uf_core::trash::DIR).exists() {
            uf_core::trash::DIR_EN
        } else {
            uf_core::trash::DIR
        };
        out.shares.push(Share { name: s.name, path: s.path, users, trash: s.trash, net: s.net, trash_dir: trash_dir.into(), snapshots: s.snapshots });
    }
    Ok(out)
}

/// Freigaben anwenden. Ok(None) = kein Samba hier; Err = Samba hat abgelehnt (alte Einstellung bleibt)
pub fn apply(c: &Connection, auth: &Auth) -> Result<Option<String>, String> {
    if helper().is_none() {
        return Ok(None);
    }
    let p = plan(c, auth)?;
    let r = call(&["apply"], Some(&serde_json::to_string(&p).map_err(|e| e.to_string())?));
    match &r {
        Ok(m) => uf_core::uflog!("samba", "angewendet: {m}"),
        Err(e) => uf_core::uflog!("samba", "abgelehnt: {e}"),
    }
    r.map(Some)
}

/// Samba-Passwort eines Kontos setzen (E2: gleiches Passwort wie in Unforget)
pub fn set_pass(smb: &str, pass: &str) -> Result<(), String> {
    if helper().is_none() {
        return Ok(());
    }
    call(&["user-set", smb], Some(&format!("{pass}\n"))).map(|_| ())
}

pub fn set_enabled(smb: &str, on: bool) -> Result<(), String> {
    if helper().is_none() {
        return Ok(());
    }
    call(&[if on { "user-enable" } else { "user-disable" }, smb], None).map(|_| ())
}

pub fn delete_user(smb: &str) -> Result<(), String> {
    if helper().is_none() {
        return Ok(());
    }
    call(&["user-delete", smb], None).map(|_| ())
}

/// 1.2: Linux-Systemnamen (Benutzer und Gruppen üblicher Debian/Ubuntu-Systeme und Dienste). Ein Konto mit so einem
/// Explorer-Namen legt Unforget nicht an – auch ohne Helfer (gleiches Verhalten überall). Mit Helfer zählt dazu,
/// was es auf dem Server wirklich gibt (getent).
const SYSTEM_NAMES: &[&str] = &[
    "root", "daemon", "bin", "sys", "sync", "games", "man", "lp", "mail", "news", "uucp", "proxy", "www-data", "backup", "list", "irc", "gnats", "nobody",
    "nogroup", "messagebus", "syslog", "_apt", "sshd", "tss", "uuidd", "tcpdump", "avahi", "postfix", "ntp", "chrony", "polkitd", "dnsmasq", "adm", "tty",
    "disk", "kmem", "dialout", "fax", "voice", "cdrom", "floppy", "tape", "sudo", "audio", "dip", "src", "shadow", "utmp", "video", "sasl", "plugdev",
    "staff", "users", "input", "sgx", "kvm", "render", "netdev", "ssh", "crontab", "lxd", "docker", "wheel", "operator", "ftp", "mysql", "postgres",
    "redis", "nginx", "apache", "http", "sambashare", "unforget", "admin", "guest", "debian", "ubuntu", "pi",
];

fn system_name(smb: &str) -> bool {
    SYSTEM_NAMES.contains(&smb) || smb.starts_with("systemd-")
}

/// 1.2: Ist der Explorer-Name auf diesem Server frei? Sonst Fehler mit Hinweis (kein halbes Konto mehr wie bei
/// „backup“: Unforget-Konto da, Samba-Benutzer abgelehnt). „unforget“ = Benutzer, den Unforget angelegt hat – gilt
/// als frei (Konto nach Neuinstallation wieder anlegen). Ein älterer Helfer ohne name-check: nur die feste Liste.
pub fn name_free(smb: &str) -> Result<(), String> {
    match name_taken(smb) {
        Ok(false) => Ok(()),
        Ok(true) => Err(format!("„{smb}“ ist auf diesem Server ein Systemname – bitte einen anderen Namen wählen.")),
        Err(e) => Err(e),
    }
}

/// Ok(true) = Systemname bzw. fremder Linux-Benutzer/-Gruppe; Err = Helfer nicht erreichbar
pub fn name_taken(smb: &str) -> Result<bool, String> {
    if system_name(smb) {
        return Ok(true);
    }
    // Tests: nie fragen (ein anderer Test spielt kurz einen Helfer und zählt dessen Anfragen)
    if helper().is_none() || cfg!(test) {
        return Ok(false);
    }
    match call(&["name-check", smb], None) {
        Ok(s) => Ok(s == "fremd"),
        Err(e) if e == "unbekannter Befehl" => Ok(false),
        Err(e) => Err(e),
    }
}

/// Freigabe-Ordner anlegen (gehoert dem Dienst); ohne Helfer selbst (Windows beim Entwickeln)
pub fn mkdir(path: &str) -> Result<(), String> {
    if helper().is_none() {
        return std::fs::create_dir_all(path).map_err(|e| e.to_string());
    }
    call(&["mkdir", path], None).map(|_| ())
}

/// 0.4.4 alten bzw. entfernten Freigabe-Ordner löschen, wenn er leer ist (emptydir.rs). Über den Helfer (root): der
/// abgeschottete Dienst darf in /srv selbst nichts löschen (gemessen auf einem Test-Container: /srv/server blieb liegen). Der Helfer
/// prüft selbst: nur unter /srv, kein Einhängepunkt. Ohne Helfer (Entwickeln, Tests) hier, auf Linux mit derselben
/// Prüfung. Ok(true) = gelöscht, Ok(false) = nicht leer oder fehlt (bleibt)
pub fn rmdir_empty(path: &str) -> Result<bool, String> {
    let path = path.trim();
    if helper().is_none() {
        if cfg!(target_os = "linux") && !cfg!(test) {
            crate::emptydir::removable(path, &std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default())?;
        }
        return crate::emptydir::remove_if_empty(std::path::Path::new(path)).map_err(|e| format!("{path}: {e}"));
    }
    call(&["rmdir", path], None).map(|s| s == "entfernt")
}

/// 1.2 verwaisten Ordner SAMT Inhalt löschen (nach Bestätigung). keep = benutzte Pfade (Freigaben, Bibliotheksordner).
/// Über den Helfer (root, prüft selbst noch einmal und kennt die Freigaben aus unforget.conf); ohne Helfer hier mit
/// derselben Prüfung (Docker). Großer Ordner: bis 30 min.
pub fn rmtree(path: &str, keep: &[String]) -> Result<(), String> {
    let path = path.trim().trim_end_matches('/');
    if helper().is_none() {
        let mi = if cfg!(test) { String::new() } else { std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default() };
        crate::emptydir::tree_removable(path, &mi, keep)?;
        if std::fs::canonicalize(path).map_err(|e| format!("{path}: {e}"))? != std::path::Path::new(path) {
            return Err(format!("{path}: Verknüpfung – bleibt"));
        }
        return std::fs::remove_dir_all(path).map_err(|e| format!("{path}: {e}"));
    }
    call_t(&["rmtree", path], Some(&serde_json::to_string(keep).map_err(|e| e.to_string())?), 1800).map(|_| ())
}

/// 1.2.7 Protokoll: neue full_audit-Zeilen ab dem Zeiger (leer = letzte 5 Minuten). Ok(None) = kein Helfer.
/// Antwort: (neuer Zeiger, [(Zeit µs, Zeile)], mehr vorhanden)
pub type AuditBatch = (String, Vec<(i64, String)>, bool);
pub fn audit_read(cursor: &str) -> Result<Option<AuditBatch>, String> {
    if helper().is_none() {
        return Ok(None);
    }
    let s = call_t(&["audit-read", cursor], None, 30)?;
    let v: Value = serde_json::from_str(&s).map_err(|e| format!("Samba-Helfer: {e}"))?;
    let lines = serde_json::from_value(v["lines"].clone()).map_err(|e| format!("Samba-Helfer: {e}"))?;
    Ok(Some((v["cursor"].as_str().unwrap_or(cursor).to_string(), lines, v["more"].as_bool().unwrap_or(false))))
}

/// 1.2.7 Protokoll vollständig (journald-Grenze, siehe unforget-nas audit_ratelimit): None = kein Helfer,
/// Some(true) = eingerichtet oder freigegeben (Marke da; die Datei folgt beim Einschalten von Samba)
pub fn audit_full_state() -> Option<bool> {
    helper()?;
    let p = |f: &str| std::path::Path::new(f).exists();
    Some(p("/etc/systemd/journald.conf.d/unforget-audit.conf") || p("/etc/unforget/own-ct"))
}

/// Marke setzen und die Grenze anheben (Helfer prüft: nur im LXC-Container)
pub fn audit_full() -> Result<String, String> {
    if helper().is_none() {
        return Err("Samba ist auf diesem Server nicht eingerichtet (Dienst unforget-nas fehlt).".into());
    }
    call(&["audit-full"], None)
}

/// 0.4.1 Samba-Schalter (Verwalten → Freigaben): ein = erst die aktuellen Freigaben schreiben, dann smbd/nmbd/wsdd
/// einschalten; aus = ausschalten. Alles ueber den Helfer; unforget.conf und Konten bleiben.
pub fn switch(c: &Connection, auth: &Auth, on: bool) -> Result<String, String> {
    if helper().is_none() {
        return Err("Samba ist auf diesem Server nicht eingerichtet (Dienst unforget-nas fehlt).".into());
    }
    if on {
        apply(c, auth)?;
    }
    let r = call(&[if on { "samba-on" } else { "samba-off" }], None);
    match &r {
        Ok(m) => uf_core::uflog!("samba", "Schalter {m}"),
        Err(e) => uf_core::uflog!("samba", "Schalter abgelehnt: {e}"),
    }
    r
}

/// Stand fuer die Oberflaeche. foreign = Samba gehoert einer anderen Instanz (deren Datenordner): Aenderungen
/// hier gehen nicht ins Windows-Netz
pub fn status() -> Value {
    if OFF.load(Ordering::Relaxed) {
        return serde_json::json!({ "helper": false, "off": true });
    }
    match helper() {
        None => serde_json::json!({ "helper": false }),
        Some(_) => match call(&["status"], None) {
            Ok(s) => with_owner(serde_json::from_str(&s).unwrap_or(Value::Null), me()),
            Err(e) => serde_json::json!({ "helper": true, "error": e }),
        },
    }
}

fn with_owner(mut v: Value, me: &str) -> Value {
    v["helper"] = Value::Bool(true);
    if let Some(o) = v.get("owner").and_then(Value::as_str).map(str::to_string) {
        if o != me {
            v["foreign"] = Value::String(o);
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_marks_foreign_owner() {
        let st = |o: Value| with_owner(serde_json::json!({ "samba": true, "running": true, "owner": o }), "/var/lib/unforget");
        assert!(st(Value::Null).get("foreign").is_none(), "frei");
        assert!(st("/var/lib/unforget".into()).get("foreign").is_none(), "gehoert mir");
        assert_eq!(st("/var/lib/uf-test".into())["foreign"], "/var/lib/uf-test");
        assert_eq!(st(Value::Null)["helper"], true);
    }

    /// --no-samba: nie den Helfer fragen, auch wenn der Socket da ist; Status sagt warum
    #[test]
    fn no_samba_never_calls_helper() {
        let dir = std::env::temp_dir().join(format!("uf-nosmb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("sock");
        std::fs::write(&sock, "").unwrap();
        std::env::set_var("UNFORGET_NAS_SOCKET", &sock);
        init(&dir, true);
        assert!(helper().is_none());
        assert_eq!(status(), serde_json::json!({ "helper": false, "off": true }));
        assert!(set_pass("anna", "x").is_ok() && delete_user("anna").is_ok(), "nichts zu tun, kein Fehler");
        let sub = dir.join("ordner");
        mkdir(&sub.to_string_lossy()).unwrap();
        assert!(sub.is_dir(), "Freigabe-Ordner legt die Instanz selbst an");
        assert!(me().ends_with(&format!("uf-nosmb-{}", std::process::id())), "{}", me());
        OFF.store(false, Ordering::Relaxed);

        // Linux: jede Anfrage an den Helfer traegt die Kennung dieser Instanz; Abweisung kommt als Fehler an
        #[cfg(unix)]
        {
            use std::io::{BufRead, Write};
            let _ = std::fs::remove_file(&sock);
            let l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
            let t = std::thread::spawn(move || {
                let mut seen = vec![];
                for _ in 0..2 {
                    let (s, _) = l.accept().unwrap();
                    let mut line = String::new();
                    std::io::BufReader::new(&s).read_line(&mut line).unwrap();
                    let v: Value = serde_json::from_str(&line).unwrap();
                    let reply = if v["cmd"] == "status" {
                        serde_json::json!({ "ok": "{\"samba\":true,\"running\":true,\"owner\":\"/var/lib/andere\"}" })
                    } else {
                        serde_json::json!({ "err": "Samba gehört einer anderen Unforget-Instanz (/var/lib/andere). Übergeben als root: unforget-nas release" })
                    };
                    writeln!(&s, "{reply}").unwrap();
                    seen.push(v);
                }
                seen
            });
            assert_eq!(status()["foreign"], "/var/lib/andere");
            let e = set_pass("anna", "x").unwrap_err();
            assert!(e.contains("anderen Unforget-Instanz"), "{e}");
            for v in t.join().unwrap() {
                assert_eq!(v["owner"], me(), "Kennung mitgeschickt: {v}");
            }
        }
        std::env::remove_var("UNFORGET_NAS_SOCKET");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Konten ohne gesetztes Samba-Passwort (aus 0.3 uebernommen): beim naechsten Anmelden nachholen
pub fn after_login(auth: &Auth, id: i64, pass: &str) {
    let Some(a) = auth.get(id) else { return };
    if auth.smb_ok(id) || helper().is_none() {
        return;
    }
    match set_pass(&a.smb, pass) {
        Ok(()) => auth.mark_smb(id),
        Err(e) => uf_core::uflog!("samba", "Passwort beim Anmelden nachziehen: {e}"),
    }
}
