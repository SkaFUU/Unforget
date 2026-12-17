// 0.4 Samba: Plan (Freigaben, Benutzer, Rechte) -> Inhalt von /etc/samba/unforget.conf. Gemeinsam fuer den Server
// (baut den Plan) und den root-Helfer unforget-nas (prueft ihn noch einmal und schreibt die Datei).
// Sicher eingestellt: mindestens SMB2, kein Gast, nur Benutzer aus Unforget; alle Dateien gehoeren dem Dienst
// (force user = unforget, E3); Papierkorb der Freigabe ueber vfs recycle in .unforget-papierkorb (E4).
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const CONF: &str = "/etc/samba/unforget.conf";
pub const SERVICE_USER: &str = "unforget";
/// Welche Unforget-Instanz (ihr Datenordner) Samba verwaltet. unforget.conf gibt es nur einmal: schreibt eine zweite
/// Instanz (z. B. eine Pruefinstanz) hinein, verschwinden die Freigaben der ersten (Test-Container, 2026-11-30).
pub const OWNER: &str = "/etc/samba/unforget.owner";
/// Befehle, die Samba aendern (nur der Besitzer); status und mkdir darf jede Instanz
pub const CHANGING: &[&str] = &["apply", "user-set", "user-enable", "user-disable", "user-delete", "samba-on", "samba-off", "audit-full"];
/// 0.4.1 Samba-Schalter: diese Dienste schaltet der Helfer gemeinsam ein bzw. aus (nur die vorhandenen)
pub const SAMBA_UNITS: &[&str] = &["smbd", "nmbd", "wsdd", "wsdd2"];

/// Besitzer-Pruefung im Helfer. stored = Inhalt von OWNER (None/leer = noch frei), me = Datenordner der fragenden
/// Instanz. Ok(true) = frei, die Instanz uebernimmt; Ok(false) = gehoert ihr schon; Err = gehoert einer anderen.
pub fn owner_check(stored: Option<&str>, me: &str) -> Result<bool, String> {
    let me = me.trim();
    if me.is_empty() || !me.starts_with('/') || me.chars().any(char::is_control) {
        return Err("Samba-Helfer: Anfrage ohne Instanz-Kennung (Unforget-Server zu alt?)".into());
    }
    match stored.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(true),
        Some(s) if s == me => Ok(false),
        Some(s) => Err(format!("Samba gehört einer anderen Unforget-Instanz ({s}). Übergeben als root: unforget-nas release")),
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct User {
    /// Samba-/Linux-Name
    pub smb: String,
    /// 1 lesen, 2 lesen+schreiben
    pub level: u8,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Share {
    pub name: String,
    pub path: String,
    pub users: Vec<User>,
    pub trash: bool,
    /// im Netzwerk sichtbar (browseable)
    pub net: bool,
    /// Name des Papierkorb-Ordners (.unforget-papierkorb bzw. .unforget-trash)
    pub trash_dir: String,
    /// 1.2: Vorgängerversionen (shadow_copy2 auf ZFS-Snapshots von sanoid); fehlt bei Plänen älterer Versionen
    #[serde(default)]
    pub snapshots: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub shares: Vec<Share>,
}

/// Samba-/Linux-Benutzername: klein, a–z 0–9 . _ -, beginnt mit Buchstaben, hoechstens 32
pub fn valid_user(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.starts_with(|c: char| c.is_ascii_lowercase()) && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

/// Freigabe-Name: Buchstaben, Ziffern, Leerzeichen - _ . (wie nas::valid_name), keine Zeichen mit Bedeutung in smb.conf
pub fn valid_share(s: &str) -> bool {
    let n = s.trim();
    !n.is_empty() && n == s && n.chars().count() <= 40 && !n.starts_with('.') && n.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.')) && !["global", "homes", "printers", "print$", "ipc$"].contains(&n.to_lowercase().as_str())
}

/// Pfad: absolut, ohne .., ohne Zeichen mit Bedeutung in smb.conf (Zeilenumbruch, ; # = % [ ] " \)
pub fn valid_path(p: &str) -> bool {
    p.starts_with('/') && p.len() <= 4000 && !p.split('/').any(|x| x == ".." || x == ".") && !p.chars().any(|c| c.is_control() || matches!(c, ';' | '#' | '=' | '%' | '[' | ']' | '"' | '\\')) && p != "/"
}

pub fn check(plan: &Plan) -> Result<(), String> {
    let mut names = std::collections::HashSet::new();
    for s in &plan.shares {
        if !valid_share(&s.name) {
            return Err(format!("Freigabe-Name nicht erlaubt: {:?}", s.name));
        }
        if !names.insert(s.name.to_lowercase()) {
            return Err(format!("Freigabe doppelt: {}", s.name));
        }
        if !valid_path(&s.path) {
            return Err(format!("Pfad nicht erlaubt: {:?}", s.path));
        }
        if s.trash_dir != ".unforget-papierkorb" && s.trash_dir != ".unforget-trash" {
            return Err("Papierkorb-Ordner nicht erlaubt".into());
        }
        for u in &s.users {
            if !valid_user(&u.smb) || !(1..=2).contains(&u.level) {
                return Err(format!("Benutzer nicht erlaubt: {:?}", u.smb));
            }
        }
    }
    Ok(())
}

/// Inhalt von unforget.conf
pub fn render(plan: &Plan) -> Result<String, String> {
    check(plan)?;
    let mut o = String::from(
        "# Von Unforget erzeugt – nicht von Hand ändern (Änderungen gehen beim nächsten Speichern verloren).\n\
         # Eingebunden in /etc/samba/smb.conf mit: include = /etc/samba/unforget.conf\n\
         [global]\n   server min protocol = SMB2_10\n   map to guest = never\n   restrict anonymous = 2\n   usershare allow guests = no\n   load printers = no\n   disable spoolss = yes\n\n",
    );
    for s in &plan.shares {
        let read: Vec<&str> = s.users.iter().map(|u| u.smb.as_str()).collect();
        let write: Vec<&str> = s.users.iter().filter(|u| u.level >= 2).map(|u| u.smb.as_str()).collect();
        o.push_str(&format!("[{}]\n   path = {}\n", s.name, s.path));
        if read.is_empty() {
            // ohne Rechte: niemand (Freigabe bleibt in Unforget, im Netz nicht erreichbar)
            o.push_str("   available = no\n");
        } else {
            o.push_str(&format!("   valid users = {}\n", read.join(" ")));
        }
        o.push_str("   read only = yes\n");
        if !write.is_empty() {
            o.push_str(&format!("   write list = {}\n", write.join(" ")));
        }
        o.push_str(&format!(
            "   guest ok = no\n   browseable = {}\n   access based share enum = yes\n   force user = {SERVICE_USER}\n   force group = {SERVICE_USER}\n   create mask = 0664\n   directory mask = 2775\n",
            if s.net { "yes" } else { "no" }
        ));
        // halbe Uploads und Hilfsdateien von Unforget nicht zeigen
        o.push_str("   hide files = /*.uf-part/.unforget-*/\n");
        // 1.2: Vorgängerversionen – Windows „Vorgängerversionen“ zeigt die ZFS-Snapshots von sanoid
        // (autosnap_2026-12-15_10:00:01_hourly). snapdir relativ: Samba sucht ihn am Einhängepunkt des Datasets, die
        // Freigabe darf ein Unterordner sein. localtime = no, obwohl sanoid Ortszeit in den Namen schreibt: mit yes listet
        // Samba 4.17 die Snapshots, findet beim Öffnen aber den Namen zur @GMT-Zeit nicht (shadow_copy2_update_snaplist
        // failed, Abnahme P9, im Testcontainer nachgestellt). Folge: Windows zeigt die Zeit um den Zeitzonen-Abstand verschoben.
        // 1.2.7 Protokoll: full_audit zuerst (vor recycle: das Verschieben in den Papierkorb erscheint dann nicht, nur
        // das Löschen der Person). %U = angemeldeter Benutzer – %u wäre wegen force user immer der Dienst-Benutzer
        // (im Test-Container gemessen). Nur Löschen und Umbenennen/Verschieben; der Server liest das Journal (smbd_audit).
        let vfs: Vec<&str> = [(true, "full_audit"), (s.snapshots, "shadow_copy2"), (s.trash, "recycle")].iter().filter(|x| x.0).map(|x| x.1).collect();
        o.push_str(&format!("   vfs objects = {}\n", vfs.join(" ")));
        o.push_str("   full_audit:prefix = %U|%I|%m|%S\n   full_audit:success = unlinkat renameat\n   full_audit:failure = none\n   full_audit:facility = LOCAL5\n   full_audit:priority = NOTICE\n");
        if s.snapshots {
            o.push_str("   shadow:snapdir = .zfs/snapshot\n   shadow:snapprefix = ^autosnap\n   shadow:delimiter = _\n   shadow:format = _%Y-%m-%d_%H:%M:%S\n   shadow:localtime = no\n   shadow:sort = desc\n");
        }
        if s.trash {
            o.push_str(&format!(
                "   recycle:repository = {}\n   recycle:keeptree = yes\n   recycle:versions = yes\n   recycle:touch = yes\n   recycle:exclude_dir = {}\n   recycle:directory_mode = 2775\n",
                s.trash_dir, s.trash_dir
            ));
        }
        o.push('\n');
    }
    Ok(o)
}

// ---------------------------------------------------------------- 0.4.4 Rechte gelten sofort
// Samba prueft Rechte nur beim Verbinden mit einer Freigabe. Nach apply vergleicht der Helfer die alte unforget.conf
// mit dem neuen Plan und schliesst genau die Verbindungen, deren Zugriff sich geaendert hat (smbcontrol <pid>
// close-share <name>). Windows verbindet sich beim naechsten Zugriff von selbst neu – mit den neuen Rechten.
// Andere Freigaben derselben Person bleiben verbunden.

/// Zugriff je Freigabe: Name klein -> (Name, Pfad, Benutzer -> 1 lesen / 2 lesen+schreiben)
pub type Access = BTreeMap<String, (String, String, BTreeMap<String, u8>)>;

pub fn access(plan: &Plan) -> Access {
    plan.shares.iter().map(|s| (s.name.to_lowercase(), (s.name.clone(), s.path.clone(), s.users.iter().map(|u| (u.smb.clone(), u.level)).collect()))).collect()
}

/// Zugriff aus einer (von render erzeugten) unforget.conf lesen – fuer den Stand vor dem Anwenden
pub fn parse_access(conf: &str) -> Access {
    let mut out = Access::new();
    let mut cur: Option<(String, String, BTreeMap<String, u8>)> = None;
    let push = |c: Option<(String, String, BTreeMap<String, u8>)>, out: &mut Access| {
        if let Some(c) = c {
            if !c.0.eq_ignore_ascii_case("global") {
                out.insert(c.0.to_lowercase(), c);
            }
        }
    };
    for l in conf.lines() {
        let t = l.trim();
        if let Some(n) = t.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
            push(cur.take(), &mut out);
            cur = Some((n.to_string(), String::new(), BTreeMap::new()));
            continue;
        }
        let Some(c) = cur.as_mut() else { continue };
        let Some((k, v)) = t.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "path" => c.1 = v.to_string(),
            "valid users" => {
                for u in v.split_whitespace() {
                    c.2.entry(u.to_string()).or_insert(1);
                }
            }
            "write list" => {
                for u in v.split_whitespace() {
                    c.2.insert(u.to_string(), 2);
                }
            }
            _ => {}
        }
    }
    push(cur.take(), &mut out);
    out
}

/// Was getrennt werden muss: (Freigabe, None = alle Verbindungen | Some(benutzer) = nur dessen)
/// - Freigabe entfernt oder umbenannt, Pfad geaendert: alle
/// - Recht eines Benutzers geaendert (entzogen, lesen <-> schreiben, Konto gesperrt/geloescht/umbenannt): nur dessen
pub fn to_close(old: &Access, new: &Access) -> Vec<(String, Option<String>)> {
    let mut out = vec![];
    for (k, (name, path, users)) in old {
        match new.get(k) {
            Some((n2, p2, u2)) if n2 == name && p2 == path => {
                for (u, l) in users {
                    if u2.get(u) != Some(l) {
                        out.push((name.clone(), Some(u.clone())));
                    }
                }
            }
            _ => out.push((name.clone(), None)),
        }
    }
    out
}

/// Eine offene Verbindung zu einer Freigabe (aus smbstatus --json)
#[derive(Debug, Clone, PartialEq)]
pub struct Tcon {
    pub share: String,
    pub pid: String,
    pub user: String,
}

/// smbstatus --json (Samba ab 4.16): tcons mit Dienst und Prozess, Benutzer ueber die Sitzung
pub fn tcons(json: &str) -> Option<Vec<Tcon>> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let sessions = v.get("sessions").and_then(|s| s.as_object());
    let user_of = |sid: Option<&str>, pid: &str| -> String {
        let Some(ss) = sessions else { return String::new() };
        let by_sid = sid.and_then(|sid| ss.values().find(|s| s.get("session_id").and_then(|x| x.as_str()) == Some(sid)));
        let s = by_sid.or_else(|| ss.values().find(|s| s.pointer("/server_id/pid").and_then(|x| x.as_str()) == Some(pid)));
        s.and_then(|s| s.get("username")).and_then(|x| x.as_str()).map(|u| u.rsplit(['\\', '/']).next().unwrap_or(u).to_lowercase()).unwrap_or_default()
    };
    let mut out = vec![];
    for t in v.get("tcons")?.as_object()?.values() {
        let share = t.get("service").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let pid = t.pointer("/server_id/pid").and_then(|x| x.as_str().map(str::to_string).or_else(|| x.as_u64().map(|n| n.to_string()))).unwrap_or_default();
        if share.is_empty() || pid.is_empty() || !pid.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let user = user_of(t.get("session_id").and_then(|x| x.as_str()), &pid);
        out.push(Tcon { share, pid, user });
    }
    Some(out)
}

/// Benutzer einer Sitzung, den smbstatus nicht mehr aufloesen kann (leer oder nur die uid): im Zweifel betroffen
fn unknown_user(u: &str) -> bool {
    u.is_empty() || u.chars().all(|c| c.is_ascii_digit())
}

/// Welche Prozesse welche Freigabe schliessen: (pid, Freigabe), je Paar einmal
pub fn targets(close: &[(String, Option<String>)], open: &[Tcon]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for (share, user) in close {
        for t in open {
            if t.share.eq_ignore_ascii_case(share) && user.as_ref().is_none_or(|u| u.eq_ignore_ascii_case(&t.user) || unknown_user(&t.user)) {
                let p = (t.pid.clone(), t.share.clone());
                if !out.contains(&p) {
                    out.push(p);
                }
            }
        }
    }
    out
}

/// Prozesse mit einer Sitzung dieses Benutzers (Konto geloescht/umbenannt: ganze Verbindung beenden, damit Windows
/// sich neu anmelden muss). Nur aufrufen, solange der Name noch aufgeloest wird – die uid kann spaeter neu vergeben werden.
pub fn session_pids(json: &str, user: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return vec![] };
    let mut out: Vec<String> = vec![];
    for s in v.get("sessions").and_then(|s| s.as_object()).map(|o| o.values().collect::<Vec<_>>()).unwrap_or_default() {
        let name = s.get("username").and_then(|x| x.as_str()).unwrap_or("");
        let name = name.rsplit(['\\', '/']).next().unwrap_or(name);
        let pid = s.pointer("/server_id/pid").and_then(|x| x.as_str().map(str::to_string).or_else(|| x.as_u64().map(|n| n.to_string()))).unwrap_or_default();
        if name.eq_ignore_ascii_case(user) && !pid.is_empty() && pid.chars().all(|c| c.is_ascii_digit()) && !out.contains(&pid) {
            out.push(pid);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0.4.4: alte unforget.conf gegen neuen Plan – nur die geaenderten Zugriffe werden getrennt
    #[test]
    fn close_only_changed_access() {
        let old = parse_access(&render(&plan()).unwrap());
        assert_eq!(old, access(&plan()), "render und parse_access passen zusammen");
        assert!(to_close(&old, &access(&plan())).is_empty(), "nichts geaendert: niemand wird getrennt");
        // Recht entzogen
        let mut p = plan();
        p.shares[1].users.retain(|u| u.smb != "ben");
        assert_eq!(to_close(&old, &access(&p)), vec![("Familie Fotos".to_string(), Some("ben".to_string()))]);
        // lesen -> schreiben
        let mut p = plan();
        p.shares[1].users[1].level = 2;
        assert_eq!(to_close(&old, &access(&p)), vec![("Familie Fotos".to_string(), Some("ben".to_string()))]);
        // Konto weg (geloescht, gesperrt, umbenannt): ueberall, wo es Rechte hatte
        let mut p = plan();
        for s in &mut p.shares {
            s.users.retain(|u| u.smb != "anna");
        }
        assert_eq!(to_close(&old, &access(&p)), vec![("Anna".to_string(), Some("anna".to_string())), ("Familie Fotos".to_string(), Some("anna".to_string()))]);
        // Freigabe entfernt / umbenannt / Pfad geaendert: alle
        let mut p = plan();
        p.shares.remove(0);
        assert_eq!(to_close(&old, &access(&p)), vec![("Anna".to_string(), None)]);
        let mut p = plan();
        p.shares[0].name = "Anna neu".into();
        assert_eq!(to_close(&old, &access(&p)), vec![("Anna".to_string(), None)]);
        let mut p = plan();
        p.shares[0].path = "/srv/nas/woanders".into();
        assert_eq!(to_close(&old, &access(&p)), vec![("Anna".to_string(), None)]);
        // neues Recht, sichtbar/Papierkorb geaendert: niemand muss neu verbinden
        let mut p = plan();
        p.shares[2].users.push(User { smb: "ben".into(), level: 1 });
        p.shares[0].net = false;
        p.shares[0].trash = false;
        assert!(to_close(&old, &access(&p)).is_empty());
        // erste Anwendung (keine alte Datei)
        assert!(to_close(&parse_access(""), &access(&plan())).is_empty());
    }

    /// smbstatus --json (Samba 4.17, Debian 12): Verbindungen mit Benutzer; Ziele je Prozess und Freigabe
    #[test]
    fn smbstatus_targets() {
        let j = r#"{"version":"4.17.12-Debian","sessions":{"2105649927":{"session_id":"2105649927","server_id":{"pid":"11903"},"username":"michael"},
            "77":{"session_id":"77","server_id":{"pid":"12000"},"username":"anna"}},
            "tcons":{"1":{"service":"IPC$","server_id":{"pid":"11903"},"session_id":"2105649927"},
            "2":{"service":"test","server_id":{"pid":"11903"},"session_id":"2105649927"},
            "3":{"service":"zwei","server_id":{"pid":"11903"},"session_id":"2105649927"},
            "4":{"service":"Test","server_id":{"pid":"12000"},"session_id":"77"},
            "5":{"service":"x","server_id":{"pid":"1; reboot"},"session_id":"77"}}}"#;
        let t = tcons(j).unwrap();
        assert_eq!(t.len(), 4, "pid nur aus Ziffern: {t:?}");
        assert!(t.contains(&Tcon { share: "test".into(), pid: "11903".into(), user: "michael".into() }));
        // michael verliert test: nur sein Prozess, nur test – zwei bleibt
        assert_eq!(targets(&[("test".into(), Some("michael".into()))], &t), vec![("11903".to_string(), "test".to_string())]);
        // Freigabe entfernt: alle, die verbunden sind
        assert_eq!(targets(&[("test".into(), None)], &t), vec![("11903".to_string(), "test".to_string()), ("12000".to_string(), "Test".to_string())]);
        assert!(targets(&[("test".into(), Some("ben".into()))], &t).is_empty(), "nicht verbunden: nichts zu tun");
        assert!(tcons("kein json").is_none() && tcons("{}").is_none());
        // Benutzer nicht mehr aufloesbar (nur uid): im Zweifel trennen
        let u = vec![Tcon { share: "zwei".into(), pid: "5".into(), user: "995".into() }];
        assert_eq!(targets(&[("zwei".into(), Some("mitglied".into()))], &u), vec![("5".to_string(), "zwei".to_string())]);
        // Konto weg: Prozesse seiner Sitzungen
        assert_eq!(session_pids(j, "michael"), vec!["11903".to_string()]);
        assert_eq!(session_pids(j, "ANNA"), vec!["12000".to_string()]);
        assert!(session_pids(j, "ben").is_empty() && session_pids("x", "anna").is_empty());
    }

    fn plan() -> Plan {
        Plan {
            shares: vec![
                Share { name: "Anna".into(), path: "/srv/nas/Anna".into(), users: vec![User { smb: "anna".into(), level: 2 }], trash: true, net: true, trash_dir: ".unforget-papierkorb".into(), snapshots: true },
                Share {
                    name: "Familie Fotos".into(),
                    path: "/srv/nas/Familie".into(),
                    users: vec![User { smb: "anna".into(), level: 2 }, User { smb: "ben".into(), level: 1 }],
                    trash: false,
                    net: false,
                    trash_dir: ".unforget-papierkorb".into(),
                    snapshots: false,
                },
                Share { name: "Leer".into(), path: "/srv/nas/Leer".into(), users: vec![], trash: true, net: true, trash_dir: ".unforget-trash".into(), snapshots: false },
            ],
        }
    }

    #[test]
    fn render_secure() {
        let s = render(&plan()).unwrap();
        assert!(s.contains("server min protocol = SMB2_10") && s.contains("map to guest = never"), "kein SMB1, kein Gast");
        assert!(!s.contains("guest ok = yes"));
        assert!(s.contains("[Anna]\n   path = /srv/nas/Anna\n   valid users = anna\n   read only = yes\n   write list = anna\n"));
        assert!(s.contains("[Familie Fotos]\n   path = /srv/nas/Familie\n   valid users = anna ben\n   read only = yes\n   write list = anna\n"));
        assert!(s.contains("browseable = no"));
        assert!(s.contains("[Leer]\n   path = /srv/nas/Leer\n   available = no\n"));
        assert!(s.contains("recycle:repository = .unforget-trash"));
        // Anna: Protokoll + Vorgängerversionen + Papierkorb in einer Zeile; Leer Protokoll + Papierkorb; Familie nur Protokoll
        assert_eq!(s.matches("vfs objects = full_audit shadow_copy2 recycle\n").count(), 1);
        assert_eq!(s.matches("vfs objects = full_audit recycle\n").count(), 1);
        assert_eq!(s.matches("vfs objects = full_audit\n").count(), 1, "Familie ohne Papierkorb");
        assert_eq!(s.matches("vfs objects").count(), 3);
        // 1.2.7: angemeldeter Benutzer (%U, nicht der force user), nur Löschen/Umbenennen
        assert_eq!(s.matches("full_audit:prefix = %U|%I|%m|%S\n   full_audit:success = unlinkat renameat\n   full_audit:failure = none\n").count(), 3);
        assert_eq!(s.matches("shadow:snapdir = .zfs/snapshot\n").count(), 1);
        assert!(s.contains("shadow:snapprefix = ^autosnap\n   shadow:delimiter = _\n   shadow:format = _%Y-%m-%d_%H:%M:%S\n   shadow:localtime = no\n   shadow:sort = desc\n"));
        let anna = &s[s.find("[Anna]").unwrap()..s.find("[Familie Fotos]").unwrap()];
        assert!(anna.contains("shadow:sort") && anna.contains("recycle:repository"));
        // Plan einer älteren Version (ohne snapshots): aus
        let old: Share = serde_json::from_str(r#"{"name":"A","path":"/srv/a","users":[],"trash":true,"net":true,"trash_dir":".unforget-trash"}"#).unwrap();
        assert!(!old.snapshots);
        assert_eq!(s.matches("force user = unforget").count(), 3);
        // 1.2: unter \\server sieht jeder nur die Freigaben, auf die er Rechte hat
        assert_eq!(s.matches("access based share enum = yes").count(), 3);
    }

    #[test]
    fn reject_injection() {
        let bad = |f: &dyn Fn(&mut Plan)| {
            let mut p = plan();
            f(&mut p);
            render(&p).is_err()
        };
        assert!(bad(&|p| p.shares[0].name = "x]\n[global".into()));
        assert!(bad(&|p| p.shares[0].name = "global".into()));
        assert!(bad(&|p| p.shares[0].path = "/srv/x\n   guest ok = yes".into()));
        assert!(bad(&|p| p.shares[0].path = "/srv/../etc".into()));
        assert!(bad(&|p| p.shares[0].path = "relativ".into()));
        assert!(bad(&|p| p.shares[0].path = "/".into()));
        assert!(bad(&|p| p.shares[0].path = "/srv/a;b".into()));
        assert!(bad(&|p| p.shares[0].users[0].smb = "anna ben".into()));
        assert!(bad(&|p| p.shares[0].users[0].smb = "Root".into()));
        assert!(bad(&|p| p.shares[0].users[0].smb = "@users".into()));
        assert!(bad(&|p| p.shares[0].users[0].level = 3));
        assert!(bad(&|p| p.shares[1].name = "anna".into()), "doppelt (gross/klein)");
        assert!(bad(&|p| p.shares[0].trash_dir = "../x".into()));
        assert!(valid_user("anna-mueller") && valid_user("u1.-kind") && !valid_user("1abc"));
    }

    /// Zwei Instanzen teilen sich nie unforget.conf: die erste uebernimmt, jede andere wird abgewiesen
    #[test]
    fn owner_one_instance() {
        assert_eq!(owner_check(None, "/var/lib/unforget"), Ok(true), "frei: uebernehmen");
        assert_eq!(owner_check(Some("  \n"), "/var/lib/unforget"), Ok(true), "leere Datei = frei");
        assert_eq!(owner_check(Some("/var/lib/unforget\n"), "/var/lib/unforget"), Ok(false), "gehoert ihr schon");
        let e = owner_check(Some("/var/lib/unforget"), "/var/lib/uf-smbcheck").unwrap_err();
        assert!(e.contains("anderen Unforget-Instanz (/var/lib/unforget)") && e.contains("unforget-nas release"), "{e}");
        assert!(owner_check(None, "").is_err(), "ohne Kennung (alter Server) nie uebernehmen");
        assert!(owner_check(None, "relativ").is_err());
        assert!(owner_check(None, "/x\n/y").is_err());
        for c in ["apply", "user-set", "user-enable", "user-disable", "user-delete", "samba-on", "samba-off"] {
            assert!(CHANGING.contains(&c));
        }
        assert!(!CHANGING.contains(&"status") && !CHANGING.contains(&"mkdir"));
    }
}
