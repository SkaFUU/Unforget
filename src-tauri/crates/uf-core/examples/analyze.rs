// Ereignis-Erkennung (analyze.rs) auf einer Datenbank laufen lassen und kompakt als JSON ausgeben.
// cargo run --release -p uf-core --example analyze -- <unforget.db> <fall.json> <ausgabe.json>
// fall.json: { "settings": {...}, "zones": [...], "overrides": { "<key>": {kind,name,ok} }, "excluded": [ids] }
// Vergleich mit dem alten JavaScript: tools/compare-albums/golden.js
use std::collections::{HashMap, HashSet};
use uf_core::analyze::{self, Cfg, Input, Item, Override, Reason, Zone};
use uf_core::db::Db;

fn text(r: &Reason) -> String {
    let mut s = r.t.clone();
    for (i, a) in r.a.iter().enumerate() {
        s = s.replace(&format!("{{{i}}}"), a);
    }
    if !r.parts.is_empty() {
        s += &format!(" ({})", r.parts.iter().map(text).collect::<Vec<_>>().join(", "));
    }
    s
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let db = Db::open(std::path::Path::new(&a[1]))?;
    let case: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&a[2])?)?;
    let settings = case["settings"].as_object().cloned().unwrap_or_default();
    let zones: Vec<Zone> = serde_json::from_value(case["zones"].clone()).unwrap_or_default();
    let mut overrides = HashMap::new();
    if let Some(o) = case["overrides"].as_object() {
        for (k, v) in o {
            overrides.insert(k.parse::<i64>()?, Override { kind: v["kind"].as_str().map(String::from), name: v["name"].as_str().map(String::from), ok: v["ok"].as_bool().unwrap_or(false) });
        }
    }
    let excluded: HashSet<i64> = case["excluded"].as_array().map(|v| v.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default();
    let mut persons: HashMap<i64, Vec<String>> = HashMap::new();
    if let Some(o) = case["persons"].as_object() {
        for (k, v) in o {
            persons.insert(k.parse()?, v.as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect());
        }
    }
    let c = db.conn()?;
    let mut s = c.prepare(
        "SELECT a.id, a.taken_at, a.day, a.lat, a.lon FROM asset a WHERE a.area='photos' AND a.hidden=0
         AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id) ORDER BY a.taken_at, a.id",
    )?;
    let items: Vec<Item> = s
        .query_map([], |r| {
            let (lat, lon): (Option<f64>, Option<f64>) = (r.get(3)?, r.get(4)?);
            Ok(Item { id: r.get(0)?, t: r.get(1)?, day: r.get(2)?, gps: lat.zip(lon) })
        })?
        .collect::<Result<_, _>>()?;
    let cfg = Cfg::from_settings(&settings);
    let t0 = std::time::Instant::now();
    let no_geo = |_: f64, _: f64| None;
    let r = analyze::run(Input { items, zones: &zones, overrides: &overrides, excluded: &excluded, persons: &persons, geo: &no_geo }, &cfg);
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    let ev: Vec<serde_json::Value> = r
        .events
        .iter()
        .map(|e| {
            serde_json::json!({
                "key": e.key, "kind": e.kind, "autoKind": e.auto_kind,
                "items": e.items.iter().map(|&i| r.items[i].id).collect::<Vec<_>>(),
                "far": e.far.len(), "excluded": e.excluded.iter().map(|&i| r.items[i].id).collect::<Vec<_>>(),
                "start": e.start, "end": e.end, "lat": e.lat, "lon": e.lon, "maxKm": e.max_km,
                "days": e.days, "weekendDays": e.weekend_days, "perDay": e.per_day,
                "reason": text(&e.reason), "place": e.place, "ok": e.ok,
            })
        })
        .collect();
    let out = serde_json::json!({ "homes": r.homes, "autoDaily": r.auto_daily.len(), "withGps": r.with_gps, "events": ev });
    std::fs::write(&a[3], serde_json::to_string(&out)?)?;
    eprintln!("{} Ereignisse in {:.1} ms", r.events.len(), ms);
    Ok(())
}
