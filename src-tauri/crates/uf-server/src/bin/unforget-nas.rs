// unforget-nas (0.4): kleiner root-Helfer fuer Samba. Er laeuft NICHT im abgeschotteten Unforget-Dienst, sondern
// als eigener Dienst hinter einem Unix-Socket (systemd: server/unforget-nas.socket + unforget-nas@.service,
// /run/unforget-nas.sock, nur root und Gruppe unforget duerfen ihn oeffnen). Je Verbindung eine Zeile JSON
//   {"cmd": "...", "args": [...], "input": "..."}  ->  {"ok": "..."} bzw. {"err": "..."}
// Befehle (nur diese, jede Eingabe wird hier noch einmal geprueft, keine Shell):
//   status                      Samba/wsdd installiert und aktiv? include-Zeile da? (JSON)
//   apply                       Plan (JSON in input) -> /etc/samba/unforget.conf; vorher mit testparm geprueft,
//                               bei Fehlern bleibt die alte Datei; danach smbcontrol reload-config
//                               1.2.7: /etc/systemd/journald.conf.d/unforget-audit.conf, nur im eigenen Container
//                               (/etc/unforget/own-ct); samba-off entfernt sie (siehe audit_ratelimit)
//   user-set <name>             Samba-Passwort setzen (input); legt den Linux-Benutzer ohne Anmeldung an
//   user-enable|user-disable <name>
//   user-delete <name>          Samba-Benutzer weg; den Linux-Benutzer nur, wenn Unforget ihn angelegt hat
//   name-check <name>           1.2: frei | unforget | fremd (getent passwd/group; nur lesen)
//   rmtree <pfad>               1.2: verwaisten Ordner SAMT Inhalt löschen (input: JSON-Liste benutzter Pfade);
//                               nur erste Ebene unter /srv bzw. einem Datenlaufwerk, nie Einhängepunkt/Freigabe
//   mkdir <pfad>                Freigabe-Ordner anlegen (gehoert unforget, 2775)
//   samba-on | samba-off        0.4.1: smbd/nmbd/wsdd einschalten (enable --now) bzw. ausschalten (disable --now);
//                               unforget.conf, Konten und Freigaben bleiben
//   release                     nur von Hand: Besitz freigeben (siehe unten)
// Besitzer: Ueber den Socket schickt jede Instanz ihren Datenordner mit ("owner"). Die erste, die etwas aendert
// (apply, user-*), steht in /etc/samba/unforget.owner; jede andere wird abgewiesen – zwei Instanzen teilen sich nie
// unforget.conf (sonst loescht die eine die Freigaben der anderen). Von Hand als root gilt das nicht.
// Aufruf von Hand (als root, zum Pruefen): unforget-nas status | unforget-nas apply < plan.json …
// Nur Linux.
//   audit-read [zeiger]         1.2.7: neue full_audit-Zeilen aus dem Journal (nur lesen, JSON)
//   audit-full                  1.2.7: Marke /etc/unforget/own-ct setzen (nur LXC) und journald-Grenze anheben
//   rmdir <pfad>                0.4.4: leeren Freigabe-Ordner löschen (alter Ort nach Pfadwechsel, entfernte Freigabe).
//                               Nur unter /srv, nie /srv selbst, nie ein Einhängepunkt, keine Verknüpfung; „leer“ wie in
//                               emptydir.rs (nur Unforgets versteckte Einträge). Antwort: entfernt | bleibt
#[path = "../samba_conf.rs"]
#[allow(dead_code)]
mod samba_conf;
#[path = "../emptydir.rs"]
mod emptydir;

use std::io::{BufRead, Read, Write};
use std::process::{Command, Stdio};

const SMB_CONF: &str = "/etc/samba/smb.conf";
const GECOS: &str = "Unforget-Konto";
/// Ordner, in denen nie eine Freigabe angelegt wird
const FORBIDDEN: &[&str] = &["/etc", "/proc", "/sys", "/dev", "/boot", "/bin", "/sbin", "/usr", "/lib", "/lib64", "/run", "/var/lib/samba", "/root", "/opt/unforget"];

fn run(cmd: &str, args: &[&str], stdin: Option<&str>) -> Result<String, String> {
    let mut c = Command::new(cmd);
    c.args(args).stdout(Stdio::piped()).stderr(Stdio::piped()).env_clear().env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin").env("LANG", "C");
    c.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() });
    let mut ch = c.spawn().map_err(|e| format!("{cmd}: {e}"))?;
    if let Some(s) = stdin {
        ch.stdin.take().unwrap().write_all(s.as_bytes()).map_err(|e| e.to_string())?;
    }
    let out = ch.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        Err(format!("{cmd}: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

fn which(cmd: &str) -> bool {
    ["/usr/sbin", "/usr/bin", "/sbin", "/bin"].iter().any(|d| std::path::Path::new(d).join(cmd).exists())
}

fn active(unit: &str) -> bool {
    run("systemctl", &["is-active", "--quiet", unit], None).is_ok()
}

fn enabled(unit: &str) -> bool {
    run("systemctl", &["is-enabled", "--quiet", unit], None).is_ok()
}

/// Dienst ist installiert (Unit-Datei vorhanden)
fn unit_exists(unit: &str) -> bool {
    ["/lib/systemd/system", "/usr/lib/systemd/system", "/etc/systemd/system"].iter().any(|d| std::path::Path::new(d).join(format!("{unit}.service")).exists())
}

/// 0.4.1 Samba-Schalter: smbd, nmbd und wsdd gemeinsam ein (enable --now) bzw. aus (disable --now).
/// unforget.conf, Samba-Konten und Freigaben bleiben unveraendert.
fn samba_switch(on: bool) -> Result<String, String> {
    if !which("smbd") {
        return Err("Samba ist nicht installiert".into());
    }
    let units: Vec<&str> = samba_conf::SAMBA_UNITS.iter().copied().filter(|u| unit_exists(u)).collect();
    let mut args = vec![if on { "enable" } else { "disable" }, "--now"];
    args.extend(units.iter().copied());
    run("systemctl", &args, None)?;
    if on && !active("smbd") {
        return Err("smbd ist nicht gestartet (journalctl -u smbd)".into());
    }
    audit_ratelimit(on);
    Ok(format!("{} {}", if on { "an:" } else { "aus:" }, units.join(" ")))
}

fn include_line(l: &str) -> bool {
    l.trim().replace([' ', '\t'], "") == format!("include={}", samba_conf::CONF)
}

fn has_include() -> bool {
    std::fs::read_to_string(SMB_CONF).map(|s| s.lines().any(include_line)).unwrap_or(false)
}

fn user_arg(a: Option<&String>) -> Result<String, String> {
    let n = a.cloned().unwrap_or_default();
    if !samba_conf::valid_user(&n) {
        return Err("Benutzername nicht erlaubt".into());
    }
    Ok(n)
}

/// Linux-Benutzer: (vorhanden, von Unforget angelegt)
fn linux_user(name: &str) -> (bool, bool) {
    match run("getent", &["passwd", name], None) {
        Ok(line) => (true, line.split(':').nth(4).map(|g| g == GECOS).unwrap_or(false)),
        Err(_) => (false, false),
    }
}

fn owner() -> Option<String> {
    std::fs::read_to_string(samba_conf::OWNER).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Nur eine Instanz verwaltet Samba (samba_conf::owner_check). Die erste, die etwas aendert, wird Besitzer;
/// create_new, damit zwei gleichzeitige Anfragen nicht beide gewinnen.
fn claim(me: &str) -> Result<(), String> {
    if samba_conf::owner_check(owner().as_deref(), me)? {
        let mut f = match std::fs::OpenOptions::new().write(true).create_new(true).open(samba_conf::OWNER) {
            Ok(f) => f,
            // leere Datei (von Hand geleert) oder eben von einer anderen Anfrage angelegt: noch einmal pruefen
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if samba_conf::owner_check(owner().as_deref(), me)? {
                    std::fs::OpenOptions::new().write(true).truncate(true).open(samba_conf::OWNER).map_err(|e| e.to_string())?
                } else {
                    return Ok(());
                }
            }
            Err(e) => return Err(format!("{}: {e}", samba_conf::OWNER)),
        };
        writeln!(f, "{}", me.trim()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 0.4.4: Verbindungen mit geaendertem Zugriff schliessen. Gezielt je Prozess und Freigabe (smbcontrol <pid>
/// close-share); andere Freigaben derselben Person bleiben offen. Kennt smbstatus kein --json (Samba < 4.16), wird
/// die ganze Freigabe fuer alle geschlossen (Windows verbindet trotzdem von selbst neu). Fehler hier aendern nichts
/// an der angewendeten Einstellung. Rueckgabe: Zahl der geschlossenen Verbindungen.
fn disconnect(close: &[(String, Option<String>)]) -> usize {
    if close.is_empty() {
        return 0;
    }
    let n = match run("smbstatus", &["--json"], None).ok().and_then(|s| samba_conf::tcons(&s)) {
        Some(open) => {
            let t = samba_conf::targets(close, &open);
            t.iter().filter(|(pid, share)| run("smbcontrol", &[pid, "close-share", share], None).is_ok()).count()
        }
        None => {
            let mut shares: Vec<&str> = close.iter().map(|(s, _)| s.as_str()).collect();
            shares.dedup();
            shares.iter().filter(|s| run("smbcontrol", &["all", "close-share", s], None).is_ok()).count()
        }
    };
    // Eine Freigabe, die beim Neuladen noch benutzt wurde, behaelt der Prozess geladen (entfernt/umbenannt/Pfad):
    // nach dem Schliessen noch einmal neu laden, sonst verbindet Windows sofort wieder mit der alten Freigabe
    if n > 0 {
        let _ = run("smbcontrol", &["all", "reload-config"], None);
    }
    n
}

/// 1.2.7 Protokoll: journald verwirft sonst beim Massenlöschen Zeilen (Standard 10000 je 30 s und Dienst, auf CT
/// gemessen: 20000 Löschungen in 7 s, zweiter Lauf verlor 7500 Zeilen). LogRateLimit* je Dienst wirkt im LXC-Container
/// nicht (journald liest es über cgroup-xattr), daher eine journald-weite Grenze, 20× höher statt ganz aus.
/// Nur in Containern, die das Proxmox-Script selbst angelegt hat (Marke OWN_CT), sonst nur ein Hinweis im Journal.
/// Die Plattengröße des Journals bleibt bei journalds Grenze (SystemMaxUse, Standard 10 % / höchstens 4 GB).
/// journald nur neu starten, wenn sich die Datei ändert (verliert nichts, Dienste bleiben verbunden).
/// Samba aus (samba-off) entfernt die Datei wieder.
const AUDIT_DROPIN: &str = "/etc/systemd/journald.conf.d/unforget-audit.conf";
const AUDIT_DROPIN_TEXT: &str = "# Unforget: Protokoll (Samba full_audit) beim Massenlöschen nicht verwerfen.\n# Entfernt beim Ausschalten von Samba in Unforget.\n[Journal]\nRateLimitIntervalSec=30s\nRateLimitBurst=200000\n";
const OWN_CT: &str = "/etc/unforget/own-ct";

fn audit_ratelimit(on: bool) {
    let has = std::fs::read_to_string(AUDIT_DROPIN).ok();
    let changed = if on {
        if has.as_deref() == Some(AUDIT_DROPIN_TEXT) {
            return;
        }
        if !std::path::Path::new(OWN_CT).exists() {
            eprintln!("Hinweis: journald kann bei vielen Löschungen auf einmal Protokollzeilen verwerfen (RateLimitBurst, Standard 10000 je 30 s). Bei Bedarf von Hand {AUDIT_DROPIN} mit [Journal] RateLimitBurst=200000 anlegen.");
            return;
        }
        let dir = std::path::Path::new(AUDIT_DROPIN).parent().unwrap();
        std::fs::create_dir_all(dir).is_ok() && std::fs::write(AUDIT_DROPIN, AUDIT_DROPIN_TEXT).is_ok()
    } else {
        has.is_some() && std::fs::remove_file(AUDIT_DROPIN).is_ok()
    };
    if changed && unit_exists("systemd-journald") {
        let _ = run("systemctl", &["restart", "systemd-journald"], None);
    }
}

/// 0.4.4: Konto geloescht/umbenannt – ganze Verbindungen dieses Benutzers beenden (Windows muss sich neu anmelden;
/// mit dem alten Namen geht das nicht mehr). Aufruf NACH smbpasswd -x (keine neue Anmeldung moeglich) und VOR userdel
/// (smbstatus loest den Namen nur so lange auf; die uid kann danach an ein neues Konto gehen).
fn end_sessions(name: &str) -> usize {
    let Ok(j) = run("smbstatus", &["--json"], None) else { return 0 };
    samba_conf::session_pids(&j, name).iter().filter(|pid| run("smbcontrol", &[pid, "shutdown"], None).is_ok()).count()
}

fn plural(n: usize) -> String {
    if n == 1 { "1 Verbindung neu".into() } else { format!("{n} Verbindungen neu") }
}

fn handle(cmd: &str, args: &[String], input: &str) -> Result<String, String> {
    match cmd {
        "status" => Ok(format!(
            "{{\"samba\":{},\"running\":{},\"enabled\":{},\"switch\":true,\"wsdd\":{},\"wsddRunning\":{},\"include\":{},\"owner\":{}}}",
            which("smbd"),
            active("smbd"),
            enabled("smbd"),
            which("wsdd2") || which("wsdd"),
            active("wsdd2") || active("wsdd"),
            has_include(),
            serde_json::to_string(&owner()).unwrap_or_else(|_| "null".into())
        )),
        // nur von Hand als root (der Socket lehnt es ab): Samba wieder freigeben, z. B. nach einem Umzug des Datenordners
        "release" => {
            let was = owner();
            let _ = std::fs::remove_file(samba_conf::OWNER);
            Ok(match was {
                Some(o) => format!("freigegeben (bisher {o}); die naechste Instanz, die speichert, uebernimmt"),
                None => "war frei".into(),
            })
        }
        "apply" => {
            if !which("smbd") {
                return Err("Samba ist nicht installiert".into());
            }
            if !has_include() {
                return Err(format!("In {SMB_CONF} fehlt die Zeile: include = {}", samba_conf::CONF));
            }
            let plan: samba_conf::Plan = serde_json::from_str(input).map_err(|e| format!("Plan: {e}"))?;
            let conf = samba_conf::render(&plan)?;
            // Probe: eine Kopie der smb.conf, die die neue Datei einbindet, mit testparm pruefen
            let new = format!("{}.neu", samba_conf::CONF);
            std::fs::write(&new, &conf).map_err(|e| e.to_string())?;
            let main = std::fs::read_to_string(SMB_CONF).map_err(|e| e.to_string())?;
            let probe_main = "/etc/samba/.unforget-probe.conf";
            let probe: String = main.lines().map(|l| if include_line(l) { format!("include = {new}") } else { l.to_string() }).collect::<Vec<_>>().join("\n");
            std::fs::write(probe_main, probe).map_err(|e| e.to_string())?;
            let t = run("testparm", &["-s", "--suppress-prompt", probe_main], None);
            let _ = std::fs::remove_file(probe_main);
            if let Err(e) = t {
                let _ = std::fs::remove_file(&new);
                return Err(format!("Samba-Prüfung fehlgeschlagen, alte Einstellung bleibt: {e}"));
            }
            let before = std::fs::read_to_string(samba_conf::CONF).unwrap_or_default();
            if std::path::Path::new(samba_conf::CONF).exists() {
                let _ = std::fs::copy(samba_conf::CONF, format!("{}.vorher", samba_conf::CONF));
            }
            std::fs::rename(&new, samba_conf::CONF).map_err(|e| e.to_string())?;
            if !active("smbd") {
                return Ok(format!("{} Freigaben", plan.shares.len()));
            }
            audit_ratelimit(true);
            run("smbcontrol", &["all", "reload-config"], None)?;
            // 0.4.4 Rechte gelten sofort: geaenderte Zugriffe trennen (Windows verbindet neu, mit den neuen Rechten)
            let close = samba_conf::to_close(&samba_conf::parse_access(&before), &samba_conf::access(&plan));
            let n = disconnect(&close);
            Ok(format!("{} Freigaben{}", plan.shares.len(), if n > 0 { format!(", {}", plural(n)) } else { String::new() }))
        }
        "samba-on" => samba_switch(true),
        "samba-off" => samba_switch(false),
        "user-set" => {
            let name = user_arg(args.first())?;
            let pass = input.trim_end_matches(['\n', '\r']);
            if pass.is_empty() || pass.contains('\n') || pass.len() > 512 {
                return Err("Passwort fehlt".into());
            }
            let (exists, ours) = linux_user(&name);
            if exists && !ours {
                return Err(format!("Den Linux-Benutzer {name} gibt es schon (nicht von Unforget)"));
            }
            if !exists {
                run("useradd", &["--system", "--no-create-home", "--shell", "/usr/sbin/nologin", "--comment", GECOS, "--gid", samba_conf::SERVICE_USER, &name], None)?;
            }
            run("smbpasswd", &["-s", "-a", &name], Some(&format!("{pass}\n{pass}\n")))?;
            run("smbpasswd", &["-e", &name], None)?;
            Ok("ok".into())
        }
        // 1.2: Name frei? (nur lesen, kein Besitz nötig) frei | unforget (Benutzer von Unforget) | fremd (System-
        // oder anderer Benutzer bzw. Gruppe dieses Namens – dann legt Unforget kein Konto damit an)
        "name-check" => {
            let name = user_arg(args.first())?;
            let (exists, ours) = linux_user(&name);
            let group = run("getent", &["group", &name], None).is_ok();
            Ok(match (exists, ours, group) {
                (true, false, _) => "fremd",
                (true, true, _) => "unforget",
                (false, _, true) => "fremd",
                _ => "frei",
            }
            .into())
        }
        "user-enable" | "user-disable" => {
            let name = user_arg(args.first())?;
            run("smbpasswd", &[if cmd == "user-enable" { "-e" } else { "-d" }, &name], None).map(|_| "ok".into())
        }
        "user-delete" => {
            let name = user_arg(args.first())?;
            let _ = run("smbpasswd", &["-x", &name], None);
            let n = if active("smbd") { end_sessions(&name) } else { 0 };
            let (exists, ours) = linux_user(&name);
            if exists && ours {
                run("userdel", &[&name], None)?;
            }
            Ok(if n > 0 { format!("ok, {}", plural(n)) } else { "ok".into() })
        }
        "mkdir" => {
            let p = args.first().cloned().unwrap_or_default();
            if !samba_conf::valid_path(&p) || FORBIDDEN.iter().any(|f| p == *f || p.starts_with(&format!("{f}/"))) || p.matches('/').count() < 2 {
                return Err("Ordner nicht erlaubt".into());
            }
            std::fs::create_dir_all(&p).map_err(|e| e.to_string())?;
            run("chown", &[&format!("{0}:{0}", samba_conf::SERVICE_USER), &p], None)?;
            run("chmod", &["2775", &p], None)?;
            Ok("ok".into())
        }
        "rmdir" => {
            let p = args.first().cloned().unwrap_or_default();
            let p = p.trim_end_matches('/');
            emptydir::removable(p, &std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default())?;
            // keine Verknüpfung auf dem Weg (sonst läge das echte Ziel woanders)
            match std::fs::canonicalize(p) {
                Ok(r) if r == std::path::Path::new(p) => {}
                Ok(_) => return Err(format!("{p}: Verknüpfung – bleibt")),
                Err(_) => return Ok("bleibt".into()),
            }
            let gone = emptydir::remove_if_empty(std::path::Path::new(p)).map_err(|e| format!("{p}: {e}"))?;
            Ok(if gone { "entfernt" } else { "bleibt" }.into())
        }
        // 1.2 verwaister Ordner samt Inhalt (nach Bestätigung in Verwalten → Freigaben). Prüfung wie emptydir::
        // tree_removable; als „benutzt“ zählen die Pfade, die der Server schickt (input: JSON-Liste, Freigaben und
        // Bibliotheksordner) UND die Freigaben in unforget.conf – der Server kann die Liste nur strenger machen.
        "rmtree" => {
            let p = args.first().cloned().unwrap_or_default();
            let p = p.trim_end_matches('/');
            let mut keep: Vec<String> = if input.trim().is_empty() { vec![] } else { serde_json::from_str(input).map_err(|e| format!("Liste: {e}"))? };
            keep.extend(conf_paths(&std::fs::read_to_string(samba_conf::CONF).unwrap_or_default()));
            emptydir::tree_removable(p, &std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default(), &keep)?;
            match std::fs::canonicalize(p) {
                Ok(r) if r == std::path::Path::new(p) => {}
                Ok(_) => return Err(format!("{p}: Verknüpfung – bleibt")),
                Err(_) => return Ok("fehlt".into()),
            }
            std::fs::remove_dir_all(p).map_err(|e| format!("{p}: {e}"))?;
            Ok("entfernt".into())
        }
        // 1.2.7 Protokoll: neue Zeilen von Sambas full_audit aus dem Journal (nur lesen)
        "audit-read" => audit_read(args.first().map(String::as_str).unwrap_or("")),
        // 1.2.7: Verwalter bestätigt „eigener Container“ (vor 1.2.7 angelegt, ohne Marke) – nur in einem LXC-Container
        "audit-full" => {
            let virt = run("systemd-detect-virt", &["--container"], None).unwrap_or_default();
            if virt.trim() != "lxc" {
                return Err("Nur in einem eigenen LXC-Container (Proxmox-Script) möglich".into());
            }
            std::fs::create_dir_all("/etc/unforget").map_err(|e| e.to_string())?;
            std::fs::write(OWN_CT, "freigegeben in Unforget (Verwalten → Protokoll)\n").map_err(|e| e.to_string())?;
            if active("smbd") {
                audit_ratelimit(true);
            }
            Ok(if std::path::Path::new(AUDIT_DROPIN).exists() { "an" } else { "vorgemerkt (gilt, sobald Samba an ist)" }.into())
        }
        _ => Err("unbekannter Befehl".into()),
    }
}

/// Höchstens so viele Zeilen je Aufruf (der Server fragt sofort wieder, wenn es voll war)
const AUDIT_MAX: usize = 2000;

/// Lesezeiger von journald: nur Buchstaben, Ziffern, = und ; (wird als Argument übergeben, keine Shell)
fn cursor_ok(c: &str) -> bool {
    c.len() <= 512 && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'=' || b == b';')
}

/// Journal ab dem Zeiger (leer: die letzten 5 Minuten). Antwort JSON {"cursor": "...", "lines": [[µs, "zeile"], …], "more": bool}
fn audit_read(cursor: &str) -> Result<String, String> {
    if !cursor_ok(cursor) {
        return Err("ungültiger Zeiger".into());
    }
    let after = format!("--after-cursor={cursor}");
    let mut args = vec!["-o", "json", "--no-pager", "-q", "SYSLOG_IDENTIFIER=smbd_audit"];
    args.push(if cursor.is_empty() { "--since=-5min" } else { after.as_str() });
    let mut ch = Command::new("journalctl")
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LANG", "C")
        .spawn()
        .map_err(|e| format!("journalctl: {e}"))?;
    let out = ch.stdout.take().ok_or("journalctl")?;
    let (lines, cur, more) = audit_lines(std::io::BufReader::new(out), AUDIT_MAX);
    if more {
        let _ = ch.kill();
    }
    let ok = ch.wait().map(|s| s.success()).unwrap_or(false);
    // Zeiger nicht mehr im Journal (rotiert, gelöscht): der Server fängt dann neu an
    if !more && !ok && lines.is_empty() && !cursor.is_empty() {
        return Err("Zeiger ungültig".into());
    }
    Ok(serde_json::json!({ "cursor": cur.unwrap_or_else(|| cursor.to_string()), "lines": lines, "more": more }).to_string())
}

/// Zeilen von journalctl -o json lesen: (Zeit µs, MESSAGE), letzter Zeiger, mehr vorhanden
fn audit_lines(r: impl BufRead, max: usize) -> (Vec<(i64, String)>, Option<String>, bool) {
    let (mut out, mut cur) = (vec![], None);
    for l in r.lines() {
        let Ok(l) = l else { break };
        if out.len() >= max {
            return (out, cur, true);
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&l) else { continue };
        let msg = match v.get("MESSAGE") {
            Some(serde_json::Value::String(s)) => s.clone(),
            // nicht UTF-8: journald liefert die Bytes als Zahlenliste
            Some(serde_json::Value::Array(a)) => String::from_utf8_lossy(&a.iter().filter_map(|x| x.as_u64().map(|b| b as u8)).collect::<Vec<_>>()).to_string(),
            _ => String::new(),
        };
        let t = v.get("__REALTIME_TIMESTAMP").and_then(|x| x.as_str()).and_then(|x| x.parse().ok()).unwrap_or(0);
        if let Some(c) = v.get("__CURSOR").and_then(|x| x.as_str()) {
            cur = Some(c.to_string());
        }
        if !msg.is_empty() {
            out.push((t, msg));
        }
    }
    (out, cur, false)
}

/// Pfade der Freigaben in unforget.conf („path = …“)
fn conf_paths(conf: &str) -> Vec<String> {
    conf.lines().filter_map(|l| l.trim().strip_prefix("path")).filter_map(|r| r.trim_start().strip_prefix('=')).map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).collect()
}

// ---------------------------------------------------------------- 0.4.3 Update (eigener Socket)
// /run/unforget-update.sock (server/unforget-update.socket, nur root und Gruppe unforget) -> unforget-nas
// --update-socket. Angenommen wird GENAU eine Zeile {"cmd":"update"} – kein weiteres Feld, keine Argumente, keine
// Eingabe, keine URL, kein Pfad. Dann startet der Helfer /usr/local/bin/unforget-update --ui als eigene systemd-Einheit
// (unforget-upgrade): sie läuft weiter, wenn der Dienst unforget neu startet, und nie zweimal gleichzeitig.
// Version, Adresse und Prüfsumme holt unforget-update selbst aus latest.json.
const UPDATER: &str = "/usr/local/bin/unforget-update";
const UPGRADE_UNIT: &str = "unforget-upgrade";

/// Anfrage prüfen: nur {"cmd":"update"}
fn update_request(line: &str) -> Result<(), String> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).map_err(|_| "keine gültige Anfrage".to_string())?;
    let o = v.as_object().ok_or("keine gültige Anfrage")?;
    if o.len() != 1 || o.get("cmd").and_then(|c| c.as_str()) != Some("update") {
        return Err("nur die Aktion update ist erlaubt".into());
    }
    Ok(())
}

fn update_start() -> Result<String, String> {
    if !std::path::Path::new(UPDATER).is_file() {
        return Err("unforget-update fehlt – bitte einmal von Hand aktualisieren.".into());
    }
    if active(&format!("{UPGRADE_UNIT}.service")) {
        return Err("Ein Update läuft schon.".into());
    }
    // alte, beendete Einheit gleichen Namens wegräumen (sonst lehnt systemd-run den Namen ab)
    let _ = run("systemctl", &["reset-failed", &format!("{UPGRADE_UNIT}.service")], None);
    run("systemd-run", &["--unit", UPGRADE_UNIT, "--collect", "--quiet", "--no-block", "--description", "Unforget: Update", UPDATER, "--ui"], None)?;
    Ok("gestartet".into())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--update-socket") {
        let mut line = String::new();
        let _ = std::io::stdin().lock().take(4096).read_line(&mut line);
        let out = match update_request(&line).and_then(|_| update_start()) {
            Ok(s) => serde_json::json!({ "ok": s }),
            Err(e) => {
                eprintln!("unforget-update-socket: abgelehnt: {e}");
                serde_json::json!({ "err": e })
            }
        };
        println!("{out}");
        return;
    }
    // Socket-Betrieb (systemd Accept=yes: stdin/stdout = Verbindung): eine Zeile JSON hinein, eine heraus
    if args.first().map(String::as_str) == Some("--socket") {
        let mut line = String::new();
        let _ = std::io::stdin().lock().take(4 * 1024 * 1024).read_line(&mut line);
        let r = serde_json::from_str::<serde_json::Value>(&line).map_err(|e| e.to_string()).and_then(|v| {
            let cmd = v.get("cmd").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let a: Vec<String> = v.get("args").and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
            let input = v.get("input").and_then(|x| x.as_str()).unwrap_or("").to_string();
            if cmd == "release" {
                return Err("release nur von Hand als root".into());
            }
            if samba_conf::CHANGING.contains(&cmd.as_str()) {
                claim(v.get("owner").and_then(|x| x.as_str()).unwrap_or(""))?;
            }
            handle(&cmd, &a, &input)
        });
        let out = match r {
            Ok(s) => serde_json::json!({ "ok": s.trim() }),
            Err(e) => serde_json::json!({ "err": e }),
        };
        println!("{out}");
        return;
    }
    // von Hand (als root)
    let cmd = args.first().cloned().unwrap_or_default();
    let mut input = String::new();
    if cmd == "apply" || cmd == "user-set" || cmd == "rmtree" {
        let _ = std::io::stdin().take(4 * 1024 * 1024).read_to_string(&mut input);
    }
    // Update gehört nur zum eigenen Socket (und von Hand gibt es dafür unforget-update)
    if cmd == "update" {
        eprintln!("unforget-nas: Update von Hand: unforget-update");
        std::process::exit(1)
    }
    match handle(&cmd, &args[1.min(args.len())..], &input) {
        Ok(s) => println!("{}", s.trim()),
        Err(e) => {
            eprintln!("{e}\nunforget-nas: status | samba-on | samba-off | release | apply < plan.json | user-set <name> < passwort | user-enable <name> | user-disable <name> | user-delete <name> | name-check <name> | mkdir <pfad> | rmdir <pfad> | rmtree <pfad> < liste.json | audit-read [zeiger]");
            std::process::exit(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0.4.3: Der Update-Socket nimmt nur {"cmd":"update"} an – nichts anderes, nichts dazu
    #[test]
    fn update_socket_only_fixed_action() {
        assert!(update_request(r#"{"cmd":"update"}"#).is_ok());
        assert!(update_request("{\"cmd\":\"update\"}\n").is_ok());
        for bad in [
            "",
            "update",
            "null",
            "[]",
            r#"{"cmd":"Update"}"#,
            r#"{"cmd":"status"}"#,
            r#"{"cmd":"apply"}"#,
            r#"{"cmd":"samba-on"}"#,
            r#"{"cmd":"update","args":["--file","/tmp/x.tar.gz"]}"#,
            r#"{"cmd":"update","input":"x"}"#,
            r#"{"cmd":"update","url":"https://example.com/x.tar.gz"}"#,
            r#"{"cmd":"update","sha256":"00"}"#,
            r#"{"cmd":"update","owner":"/var/lib/unforget"}"#,
            r#"{"cmd":["update"]}"#,
            r#"{"cmd":"update; rm -rf /"}"#,
            r#"{"cmd":"update --force"}"#,
        ] {
            assert!(update_request(bad).is_err(), "muss abgelehnt werden: {bad}");
        }
    }

    /// 1.2 rmtree: Freigaben aus unforget.conf zählen immer als benutzt
    #[test]
    fn rmtree_reads_conf_paths() {
        let conf = "[global]\n[Anna]\n   path = /srv/nas/Anna\n   valid users = anna\n[Familie Fotos]\n   path = /srv/nas/Familie Fotos\n   pathx = nein\n";
        assert_eq!(conf_paths(conf), vec!["/srv/nas/Anna", "/srv/nas/Familie Fotos"]);
        assert!(handle("rmtree", &["/srv".into()], "[]").is_err());
        assert!(handle("rmtree", &["/srv/nas/x".into()], "kein json").is_err());
    }

    /// 1.2.7 audit-read: Zeiger nur aus erlaubten Zeichen, Zeilen aus journalctl -o json
    #[test]
    fn audit_read_input() {
        assert!(cursor_ok("s=7a1b;i=2f;b=9c;m=1a;t=63;x=4d"));
        assert!(cursor_ok(""));
        for bad in ["a b", "x;rm -rf /", "--since=1", "a\nb", "s=1|2"] {
            assert!(!cursor_ok(bad), "{bad}");
            assert!(handle("audit-read", &[bad.into()], "").is_err());
        }
        let j = "{\"__CURSOR\":\"s=1;i=1\",\"__REALTIME_TIMESTAMP\":\"1700000000000000\",\"MESSAGE\":\"u|1.2.3.4|pc|t|unlinkat|ok|/srv/a\"}\nkaputt\n{\"__CURSOR\":\"s=1;i=2\",\"__REALTIME_TIMESTAMP\":\"1700000000000001\",\"MESSAGE\":[117,124,255]}\n{\"__CURSOR\":\"s=1;i=3\",\"MESSAGE\":\"x\"}\n";
        let (l, c, more) = audit_lines(std::io::Cursor::new(j), 2);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0], (1_700_000_000_000_000, "u|1.2.3.4|pc|t|unlinkat|ok|/srv/a".to_string()));
        assert!(l[1].1.starts_with("u|"));
        assert_eq!((c.as_deref(), more), (Some("s=1;i=2"), true));
    }

    /// Der Samba-Socket kennt kein update
    #[test]
    fn samba_helper_has_no_update() {
        assert_eq!(handle("update", &[], "").unwrap_err(), "unbekannter Befehl");
    }
}