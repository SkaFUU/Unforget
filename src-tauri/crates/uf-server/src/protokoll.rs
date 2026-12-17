// 1.2.7 Protokoll (A10): wer hat in den Freigaben gelöscht, umbenannt, verschoben
//   - Weboberfläche: Handelnder je Anfrage (actor_for), aufgezeichnet in fileman
//   - Explorer (Samba full_audit → Journal): eigener Thread holt die Zeilen über den Helfer (audit-read)
//   - POST /api/audit: list, who, restore; days/set_days nur Verwalter
// IP und Rechnername sieht nur der Verwalter (schon in der Abfrage, uf_core::audit::list).
use super::{admin_only, arg_str, auth, samba, Srv};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uf_app::AppState;
use uf_core::audit::{self, Actor};

const SETTING_DAYS: &str = "auditDays";

/// Adresse des Rechners: hinter einem Proxy auf demselben Rechner der letzte X-Forwarded-For-Eintrag, sonst die Verbindung
pub fn client_ip(remote: Option<IpAddr>, forwarded: Option<&str>) -> String {
    let Some(ip) = remote else { return String::new() };
    if ip.is_loopback() {
        if let Some(f) = forwarded.and_then(|f| f.rsplit(',').next()).and_then(|f| f.trim().parse::<IpAddr>().ok()) {
            return f.to_string();
        }
    }
    ip.to_string()
}

/// Handelnder für Befehle aus der Weboberfläche
pub fn actor_for(me: &auth::Info, ip: &str) -> Actor {
    Actor { source: "ui", account: Some(me.id), smb_user: String::new(), ip: ip.to_string(), host: String::new() }
}

/// Konto zum Samba-Benutzer (ohne „DOMÄNE\“)
fn account_of(list: &[auth::Info], user: &str) -> Option<i64> {
    let u = user.rsplit('\\').next().unwrap_or(user);
    list.iter().find(|a| !a.smb.is_empty() && a.smb.eq_ignore_ascii_case(u)).map(|a| a.id)
}

/// Rechnernamen (NetBIOS) eine Stunde merken – auch „keiner“, damit kein Rechner wiederholt gefragt wird
fn resolver() -> Box<dyn Fn(&str) -> String + Send + Sync> {
    let cache: parking_lot::Mutex<HashMap<String, (String, Instant)>> = Default::default();
    Box::new(move |ip: &str| {
        if let Some((n, t)) = cache.lock().get(ip) {
            if t.elapsed() < Duration::from_secs(3600) {
                return n.clone();
            }
        }
        let n = match ip.parse::<IpAddr>() {
            Ok(IpAddr::V4(v4)) => uf_app::netdrive::nb_name(v4).unwrap_or_default(),
            _ => String::new(),
        };
        let mut c = cache.lock();
        if c.len() > 1000 {
            c.clear();
        }
        c.insert(ip.to_string(), (n.clone(), Instant::now()));
        n
    })
}

/// Start: Namensauflösung, Samba-Zeilen holen, alte Einträge entfernen
pub fn start(srv: &Arc<Srv>) {
    audit::set_resolver(resolver());
    let s = Arc::downgrade(srv);
    std::thread::spawn(move || {
        if let Some(srv) = s.upgrade() {
            conf_once(&srv);
        }
        let mut last_err = String::new();
        loop {
            let Some(srv) = s.upgrade() else { return };
            let wait = match poll(&srv) {
                Ok(Some(true)) => 0,
                Ok(Some(false)) => {
                    last_err.clear();
                    2
                }
                // kein Helfer (Docker, Testinstanz): seltener nachsehen. Nicht 10 min: install.sh startet den Dienst
                // vor install-nas.sh, bei der Erstinstallation kommt der Helfer also erst kurz danach (Prüfung = nur Datei da?)
                Ok(None) => 60,
                Err(e) => {
                    if e != last_err {
                        uf_core::uflog!("protokoll", "Samba-Protokoll: {e}");
                        last_err = e.clone();
                    }
                    if e.contains("unbekannter Befehl") { 600 } else { 30 }
                }
            };
            drop(srv);
            std::thread::sleep(Duration::from_secs(wait));
        }
    });
    let s = Arc::downgrade(srv);
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(300));
        let Some(srv) = s.upgrade() else { return };
        if let Ok(c) = srv.app.state::<AppState>().db.conn() {
            match audit::purge(&c, audit::now_ms(), days(&c)) {
                Ok(n) if n > 0 => uf_core::uflog!("protokoll", "{n} alte Einträge entfernt"),
                Err(e) => uf_core::uflog!("protokoll", "aufräumen: {e}"),
                _ => {}
            }
        }
        drop(srv);
        std::thread::sleep(Duration::from_secs(24 * 3600));
    });
}

/// Nach dem Update auf 1.2.7: Freigaben einmal neu anwenden, damit full_audit (und die journald-Grenze im Helfer)
/// auch ohne Änderung an Freigaben gilt. Gleiche Rechte → niemand wird getrennt. Nur wenn Unforget Freigaben hat
/// (sonst würde es Samba erst übernehmen).
fn conf_once(srv: &Srv) {
    const KEY: &str = "auditConf";
    let Ok(c) = srv.app.state::<AppState>().db.conn() else { return };
    if uf_core::db::setting_get(&c, KEY).ok().flatten().is_some() || uf_core::nas::shares(&c).map(|s| s.is_empty()).unwrap_or(true) {
        return;
    }
    match samba::apply(&c, &srv.auth) {
        Ok(Some(_)) => {
            let _ = uf_core::db::setting_set(&c, KEY, &json!(1));
            uf_core::uflog!("protokoll", "Samba-Protokoll eingerichtet");
        }
        Ok(None) => {}
        Err(e) => uf_core::uflog!("protokoll", "Samba-Protokoll einrichten: {e}"),
    }
}

fn days(c: &uf_core::rusqlite::Connection) -> i64 {
    uf_core::db::setting_get(c, SETTING_DAYS).ok().flatten().and_then(|v| v.as_i64()).filter(|d| (1..=3650).contains(d)).unwrap_or(audit::KEEP_DAYS)
}

/// Ein Stapel aus dem Journal. Some(true) = es liegt noch mehr bereit, None = kein Helfer
fn poll(srv: &Srv) -> Result<Option<bool>, String> {
    let c = srv.app.state::<AppState>().db.conn().map_err(|e| e.to_string())?;
    let cur = audit::cursor_get(&c).map_err(|e| e.to_string())?.unwrap_or_default();
    let (next, lines, more) = match samba::audit_read(&cur) {
        Ok(Some(b)) => b,
        Ok(None) => return Ok(None),
        Err(e) if e.contains("Zeiger ungültig") => {
            audit::cursor_set(&c, "").map_err(|e| e.to_string())?;
            return Err("Journal-Zeiger verloren, beginne neu".into());
        }
        Err(e) => return Err(e),
    };
    if !lines.is_empty() {
        let paths: Vec<String> = uf_core::nas::shares(&c).map_err(|e| e.to_string())?.into_iter().map(|s| s.path).collect();
        let accounts = srv.auth.list();
        for (us, msg) in &lines {
            let Some(l) = audit::parse_smb(msg, &paths) else { continue };
            let a = Actor { source: "smb", account: account_of(&accounts, &l.user), smb_user: l.user, ip: l.ip, host: l.host };
            if let Err(e) = audit::record_path(&c, &a, l.op, &l.path, l.path2.as_deref(), us / 1000) {
                uf_core::uflog!("protokoll", "nicht aufgezeichnet: {e}");
            }
        }
    }
    if next != cur {
        audit::cursor_set(&c, &next).map_err(|e| e.to_string())?;
    }
    Ok(Some(more))
}

/// POST /api/audit
pub fn op(srv: &Srv, me: &auth::Info, scope: Option<Arc<uf_core::nas::Scope>>, a: &Value) -> Result<Value, String> {
    let e = |x: anyhow::Error| x.to_string();
    let _g = uf_core::nas::enter(scope.clone());
    let c = srv.app.state::<AppState>().db.conn().map_err(|e| e.to_string())?;
    let sc = scope.as_deref();
    let admin = sc.map(|s| s.admin).unwrap_or(true);
    let names = || -> HashMap<String, String> { srv.auth.list().into_iter().map(|i| (i.id.to_string(), i.user)).collect() };
    match arg_str(a, "op").as_str() {
        "list" => {
            let f: audit::Filter = serde_json::from_value(a.get("filter").cloned().unwrap_or(json!({}))).map_err(|x| x.to_string())?;
            let mut rows = audit::list(&c, &f, sc).map_err(e)?;
            audit::mark_restorable(&c, &mut rows);
            // nur Freigaben mit Recht (Filter) und nur Namen der Konten, die in den Einträgen vorkommen
            let visible = |id: i64| admin || sc.is_some_and(|s| s.mine.iter().any(|(sh, l)| sh.id == id && *l >= 1));
            let shares: Vec<Value> = uf_core::nas::shares(&c).map_err(e)?.into_iter().filter(|s| visible(s.id)).map(|s| json!({ "id": s.id, "name": s.name, "path": s.path })).collect();
            let mut accounts = names();
            accounts.retain(|k, _| rows.iter().any(|r| r.account.is_some_and(|a| a.to_string() == *k)));
            // full: false = journald kann beim Massenlöschen Zeilen verwerfen (Hinweis mit Knopf, nur Verwalter)
            let full = if admin { samba::audit_full_state() } else { None };
            Ok(json!({ "rows": rows, "accounts": accounts, "shares": shares, "admin": admin, "full": full }))
        }
        "who" => {
            let all = names();
            let v: Vec<Value> = audit::who(&c, sc)
                .map_err(e)?
                .into_iter()
                .map(|(acc, smb)| json!({ "account": acc, "name": acc.and_then(|i| all.get(&i.to_string()).cloned()).unwrap_or(smb.clone()), "smb": smb }))
                .collect();
            Ok(json!(v))
        }
        "restore" => {
            let id = a.get("id").and_then(Value::as_i64).ok_or("id fehlt")?;
            let out = audit::restore(&c, id, sc).map_err(e)?;
            let _ = srv.app.emit("files-changed", ());
            Ok(serde_json::to_value(out).map_err(|x| x.to_string())?)
        }
        "days" => {
            admin_only(me)?;
            Ok(json!({ "days": days(&c) }))
        }
        "set_days" => {
            admin_only(me)?;
            let d = a.get("days").and_then(Value::as_i64).filter(|d| (1..=3650).contains(d)).ok_or("1 bis 3650 Tage")?;
            uf_core::db::setting_set(&c, SETTING_DAYS, &json!(d)).map_err(e)?;
            Ok(json!({ "days": d }))
        }
        // Verwalter bestätigt: eigener Container (vom Proxmox-Script, vor 1.2.7 ohne Marke) → journald-Grenze anheben
        "full_on" => {
            admin_only(me)?;
            let m = samba::audit_full()?;
            uf_core::uflog!("protokoll", "Vollständig protokollieren: {m}");
            Ok(json!({ "full": samba::audit_full_state() }))
        }
        _ => Err("unbekannt".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ip_and_account() {
        let lo: IpAddr = "127.0.0.1".parse().unwrap();
        let lan: IpAddr = "192.0.2.7".parse().unwrap();
        assert_eq!(client_ip(Some(lo), Some("203.0.113.1, 192.0.2.9")), "192.0.2.9");
        assert_eq!(client_ip(Some(lo), Some("kaputt")), "127.0.0.1");
        // nur ein Proxy auf diesem Rechner darf die Adresse angeben
        assert_eq!(client_ip(Some(lan), Some("192.0.2.9")), "192.0.2.7");
        assert_eq!(client_ip(None, None), "");
        let i = |id, smb: &str| auth::Info { id, user: format!("u{id}"), role: auth::Role::Member, smb: smb.into(), disabled: false };
        let l = vec![i(1, "anna"), i(2, "")];
        assert_eq!(account_of(&l, "ANNA"), Some(1));
        assert_eq!(account_of(&l, "HOF\\anna"), Some(1));
        assert_eq!(account_of(&l, ""), None);
        assert_eq!(account_of(&l, "svc"), None);
    }
}
