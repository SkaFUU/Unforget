// Gruppierung (Rust) auf einer Eingabe im Format von tools/compare-faces/golden.js laufen lassen.
// Aufruf: cargo run --release -p uf-core --example cluster -- <eingabe.json> <ausgabe.json>
use serde_json::{json, Value};
use std::collections::HashMap;
use uf_core::cluster::{self, CFace, Label, Params, PrevGroup};

fn label(s: &str) -> Label {
    match s {
        "#none" => Label::None,
        "#ignore" => Label::Ignore,
        _ if s.starts_with('!') => Label::Not(vec![s[1..].to_string()]),
        _ => Label::Person(s.to_string()),
    }
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let inp: Value = serde_json::from_str(&std::fs::read_to_string(&a[1])?)?;
    let faces: Vec<CFace> = serde_json::from_value(inp["faces"].clone())?;
    let mut labels = HashMap::new();
    for (k, v) in inp["labels"].as_object().unwrap() {
        labels.insert(k.parse::<i64>()?, label(v.as_str().unwrap()));
    }
    let lib: Vec<(String, Vec<Vec<f32>>)> = inp["lib"].as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), serde_json::from_value(v.clone()).unwrap())).collect()).unwrap_or_default();
    let prev: Option<Vec<PrevGroup>> = if inp["prev"].is_null() { None } else { Some(serde_json::from_value(inp["prev"].clone())?) };
    // Geburtstage { Name: ms }; soft / split (Monate) – ohne Angabe wie frueher (golden.js)
    let births: HashMap<String, f64> = inp["births"].as_object().map(|m| m.iter().filter_map(|(k, v)| v.as_f64().map(|x| (k.clone(), x))).collect()).unwrap_or_default();
    let months = inp["months"].as_f64().unwrap();
    let mut prm = Params::classic(inp["threshold"].as_f64().unwrap(), if lib.is_empty() { None } else { Some(&lib) }, months, prev.as_deref());
    if !births.is_empty() {
        prm.births = Some(&births);
    }
    prm.regroup = inp["regroup"].as_bool().unwrap_or(false);
    if let Some(s) = inp["soft"].as_f64() {
        prm.soft = s;
    }
    match inp["split"].as_str() {
        Some("none") => prm.split_months = 0.0,
        Some("long") => prm.split_months = months * 3.0,
        Some(m) => prm.split_months = m.parse().unwrap_or(months),
        None => {}
    }
    let t = std::time::Instant::now();
    let r = cluster::cluster(faces, labels, &prm);
    eprintln!("Rust: {} Gruppen in {:.0} ms", r.groups.len(), t.elapsed().as_secs_f64() * 1000.0);
    let fid = |i: usize| r.faces[i].id;
    let out = json!({
        "groups": r.groups.iter().map(|g| json!({
            "id": g.id, "name": g.name, "photos": g.photos,
            "faces": g.faces.iter().map(|x| json!([fid(x.f), x.auto, if x.sim.is_nan() { Value::Null } else { json!(x.sim) }])).collect::<Vec<_>>(),
            // zweitbeste Person je Gesicht und ob gefragt wird (messen: tools/compare-faces/ask-quality.js)
            "alts": g.faces.iter().map(|x| json!([x.alt, x.ask])).collect::<Vec<_>>(),
            "suggest": g.suggest.as_ref().map(|s| json!([s.0, s.1])),
            // Aehnlichkeit jedes Gesichts zur vorgeschlagenen Person (wie people.rs fuer die Buendel-Karte)
            "ss": g.suggest.as_ref().map(|s| g.faces.iter().map(|x| r.score(x.f, &s.0)).collect::<Vec<_>>()),
        })).collect::<Vec<_>>(),
        "unassigned": r.unassigned.iter().map(|&i| fid(i)).collect::<Vec<_>>(),
        "ignoredGroups": r.ignored_groups.iter().map(|g| g.iter().map(|&i| fid(i)).collect::<Vec<_>>()).collect::<Vec<_>>(),
        "anomalies": r.anomalies().len(),
    });
    std::fs::write(&a[2], serde_json::to_string(&out)?)?;
    Ok(())
}
