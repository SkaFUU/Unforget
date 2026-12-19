//! 1.2.12 Kopieren (Strg+C) in der Server-Ansicht der PC-App: Die Seite bittet um einen Einmal-Schlüssel für die
//! markierten Fotos (Rechte wie beim Herunterladen, geprüft beim Ausstellen), gibt ihn über die Scheinadresse an die
//! App, und die App holt damit die Originale – ohne Anmeldung, ohne Zugriff auf anderes. Der Schlüssel gilt
//! 15 Minuten und nur für genau diese Dateien.

use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant};

const TTL: Duration = Duration::from_secs(15 * 60);
const MAX_TICKETS: usize = 64;
const MAX_IDS: usize = 20_000;

struct Ticket {
    made: Instant,
    ids: Vec<i64>,
}

static TICKETS: Mutex<Option<HashMap<String, Ticket>>> = Mutex::new(None);

fn token() -> String {
    uf_core::syncwire::new_key()[..24].iter().map(|b| format!("{b:02x}")).collect()
}

/// Schlüssel ausstellen; nur Fotos, die das Konto sieht (None = Verwalter ohne Freigaben: alles)
pub fn issue(c: &uf_core::rusqlite::Connection, scope: Option<&uf_core::nas::Scope>, a: &Value) -> Result<Value, String> {
    let ids: Vec<i64> = a.get("ids").and_then(Value::as_array).map(|v| v.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
    if ids.is_empty() {
        return Err("Keine Dateien".into());
    }
    if ids.len() > MAX_IDS {
        return Err(format!("Höchstens {MAX_IDS} Dateien auf einmal"));
    }
    let ok: Vec<i64> = match scope {
        None => ids,
        Some(s) => {
            let vis = s.visible_ids(c).map_err(|e| e.to_string())?;
            ids.into_iter().filter(|i| vis.contains(i)).collect()
        }
    };
    if ok.is_empty() {
        return Err("Keine Berechtigung".into());
    }
    let t = token();
    let n = ok.len();
    let mut g = TICKETS.lock();
    let m = g.get_or_insert_with(HashMap::new);
    m.retain(|_, x| x.made.elapsed() < TTL);
    while m.len() >= MAX_TICKETS {
        let Some(old) = m.iter().min_by_key(|(_, x)| x.made).map(|(k, _)| k.clone()) else { break };
        m.remove(&old);
    }
    m.insert(t.clone(), Ticket { made: Instant::now(), ids: ok });
    Ok(json!({ "t": t, "n": n }))
}

/// Fotos des Schlüssels (None: unbekannt oder abgelaufen)
pub fn ids(t: &str) -> Option<Vec<i64>> {
    let mut g = TICKETS.lock();
    let m = g.as_mut()?;
    m.retain(|_, x| x.made.elapsed() < TTL);
    // gilt ab der letzten Benutzung (viele große Dateien dauern länger als 15 Minuten)
    m.get_mut(t).map(|x| {
        x.made = Instant::now();
        x.ids.clone()
    })
}

/// Name und Größe je Foto (für Fortschritt und Dateinamen in der App)
pub fn list(c: &uf_core::rusqlite::Connection, ids: &[i64]) -> Value {
    let mut st = c.prepare_cached("SELECT name, size FROM asset WHERE id=?").ok();
    let v: Vec<Value> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let (name, size) = st.as_mut().and_then(|s| s.query_row([id], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<i64>>(1)?))).ok()).unwrap_or((None, None));
            json!({ "i": i, "name": name.unwrap_or_else(|| format!("datei-{id}")), "size": size.unwrap_or(0) })
        })
        .collect();
    json!({ "files": v })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticket_roundtrip_and_unknown() {
        let mut g = TICKETS.lock();
        let m = g.get_or_insert_with(HashMap::new);
        m.insert("abc".into(), Ticket { made: Instant::now(), ids: vec![3, 5] });
        m.insert("alt".into(), Ticket { made: Instant::now() - TTL - Duration::from_secs(1), ids: vec![1] });
        drop(g);
        assert_eq!(ids("abc"), Some(vec![3, 5]));
        assert_eq!(ids("alt"), None);
        assert_eq!(ids("nix"), None);
        assert_eq!(token().len(), 48);
    }
}
