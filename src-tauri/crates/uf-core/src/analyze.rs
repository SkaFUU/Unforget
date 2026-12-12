// Ereignisse erkennen: Wohnort, Alltagsorte, Urlaube, Ausfluege, Dienstreisen und eigene Kategorien.
// Uebertragung von Analyze.run() aus Sort My Pictures (analyze.js), gleiche Regeln und Reihenfolgen.
// tools/compare-albums/golden.js prueft, dass das Ergebnis mit dem alten JavaScript uebereinstimmt.
//
// Daraus werden die automatischen Alben. Gespeichert wird nur, was der Nutzer aendert (Art, Name, geprueft,
// ausgeschlossene Fotos) – die Erkennung selbst laeuft jedes Mal neu und ist schnell.
use chrono::{Datelike, NaiveDate, Weekday};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub fn dist_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let r = std::f64::consts::PI / 180.0;
    let (dlat, dlon) = ((lat2 - lat1) * r, (lon2 - lon1) * r);
    let h = (dlat / 2.0).sin().powi(2) + (lat1 * r).cos() * (lat2 * r).cos() * (dlon / 2.0).sin().powi(2);
    6371.0 * 2.0 * h.sqrt().asin()
}

fn date_of(day: i64) -> NaiveDate {
    NaiveDate::from_ymd_opt((day / 10000) as i32, ((day / 100) % 100) as u32, (day % 100) as u32).unwrap_or_default()
}
fn day_num(d: NaiveDate) -> i64 {
    d.year() as i64 * 10000 + d.month() as i64 * 100 + d.day() as i64
}
fn days_between(a: i64, b: i64) -> i64 {
    (date_of(b) - date_of(a)).num_days()
}
/// Tage zwischen zwei lokalen Tagen (YYYYMMDD)
pub fn days_between_pub(a: i64, b: i64) -> i64 {
    days_between(a, b)
}
fn add_days(day: i64, n: i64) -> i64 {
    day_num(date_of(day) + chrono::Duration::days(n))
}
fn is_weekend(day: i64) -> bool {
    matches!(date_of(day).weekday(), Weekday::Sat | Weekday::Sun)
}

// ---------- Einstellungen ----------
/// Eigene Kategorie (wie customCats in Sort My Pictures; Zahlen duerfen leer sein)
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Cat {
    pub id: Value,
    pub name: String,
    pub folder: String,
    pub color: String,
    pub on: Option<bool>,
    pub from: Option<String>,
    pub km_min: Value,
    pub km_max: Value,
    pub days_min: Value,
    pub days_max: Value,
    pub pics_min: Value,
    pub week: Option<String>,
    pub months: Option<String>,
    pub zone: Option<String>,
    pub place: Option<String>,
    pub persons: Option<String>,
}

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) if !s.trim().is_empty() => s.trim().parse().ok().filter(|x: &f64| x.is_finite()),
        _ => None,
    }
}
fn id_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        x => x.to_string(),
    }
}

#[derive(Debug, Clone)]
pub struct Cfg {
    pub home_auto: bool,
    pub near_km: f64,
    pub auto_daily: bool,
    pub daily_min_days: usize,
    pub daily_radius_km: f64,
    pub vac_enabled: bool,
    pub vac_km: f64,
    pub vac_min_days: i64,
    pub vac_max_gap: i64,
    pub trip_enabled: bool,
    pub trip_min_pics: usize,
    pub include_no_gps: bool,
    pub work_enabled: bool,
    pub work_rule_enabled: bool,
    pub work_no_weekend: bool,
    pub work_max_per_day: f64,
    pub work_same_place: bool,
    pub cats: Vec<Cat>,
}

impl Cfg {
    pub fn from_settings(s: &serde_json::Map<String, Value>) -> Cfg {
        let b = |k: &str, d: bool| s.get(k).and_then(|v| v.as_bool()).unwrap_or(d);
        let f = |k: &str, d: f64| s.get(k).and_then(num).unwrap_or(d);
        Cfg {
            home_auto: b("homeAuto", true),
            near_km: f("nearKm", 5.0),
            auto_daily: b("autoDaily", true),
            daily_min_days: f("dailyMinDays", 20.0) as usize,
            daily_radius_km: f("dailyRadiusKm", 1.5),
            vac_enabled: b("vacEnabled", true),
            vac_km: f("vacKm", 50.0),
            vac_min_days: f("vacMinDays", 2.0) as i64,
            vac_max_gap: f("vacMaxGap", 3.0) as i64,
            trip_enabled: b("tripEnabled", true),
            trip_min_pics: f("tripMinPics", 3.0) as usize,
            include_no_gps: b("includeNoGps", true),
            work_enabled: b("workEnabled", true),
            work_rule_enabled: b("workRuleEnabled", true),
            work_no_weekend: b("workNoWeekend", true),
            work_max_per_day: f("workMaxPerDay", 5.0),
            work_same_place: b("workSamePlace", true),
            cats: s.get("customCats").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Zone {
    pub id: String,
    #[serde(rename = "type")]
    pub typ: String,
    pub name: Option<String>,
    pub lat: f64,
    pub lon: f64,
    pub r: f64,
}

fn zone_hit<'a>(zones: &[&'a Zone], lat: f64, lon: f64) -> Option<&'a Zone> {
    zones.iter().copied().find(|z| dist_km(z.lat, z.lon, lat, lon) <= z.r)
}

// ---------- Eingabe / Ausgabe ----------
#[derive(Debug, Clone)]
pub struct Item {
    pub id: i64,
    /// Aufnahmezeit (ms)
    pub t: i64,
    /// lokaler Tag YYYYMMDD
    pub day: i64,
    pub gps: Option<(f64, f64)>,
}

/// Nutzer-Aenderungen an einem erkannten Ereignis
#[derive(Debug, Clone, Default)]
pub struct Override {
    pub kind: Option<String>,
    pub name: Option<String>,
    pub ok: bool,
}

/// Begruendung als uebersetzbarer Text: t mit {0}, {1} …; Teile (parts) werden mit „, “ angehaengt
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Reason {
    pub t: String,
    pub a: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Reason>,
}
fn reason(t: &str, a: Vec<String>) -> Reason {
    Reason { t: t.into(), a, parts: vec![] }
}

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    /// Kennung: erstes Foto ausserhalb (bleibt bei Aenderungen gleich)
    pub key: i64,
    pub kind: String,
    pub auto_kind: String,
    /// Indizes in Analysis::items (nach Zeit sortiert)
    pub items: Vec<usize>,
    pub far: Vec<usize>,
    pub excluded: Vec<usize>,
    pub start: i64,
    pub end: i64,
    pub lat: f64,
    pub lon: f64,
    pub max_km: f64,
    pub days: i64,
    pub weekend_days: i64,
    pub per_day: f64,
    pub reason: Reason,
    pub place: String,
    /// zone | geo | coord | manual
    pub place_src: String,
    pub by_zone: bool,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Home {
    pub lat: f64,
    pub lon: f64,
    pub r: f64,
    pub auto: bool,
    pub days: usize,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Analysis {
    #[serde(skip)]
    pub items: Vec<Item>,
    /// je Item: Index des Ereignisses (ohne „kein Ordner“)
    #[serde(skip)]
    pub event_of: Vec<Option<usize>>,
    #[serde(skip)]
    pub near: Vec<bool>,
    pub homes: Vec<Home>,
    pub auto_daily: Vec<Home>,
    pub events: Vec<Event>,
    pub with_gps: usize,
}

pub struct Input<'a> {
    pub items: Vec<Item>,
    pub zones: &'a [Zone],
    pub overrides: &'a HashMap<i64, Override>,
    /// ausgeschlossene Fotos (gehoeren zu keinem Ereignis)
    pub excluded: &'a HashSet<i64>,
    /// Personen je Foto (fuer eigene Kategorien „mit …“)
    pub persons: &'a HashMap<i64, Vec<String>>,
    /// Ortsname aus dem Cache (Online-Ortsnamen), sonst None
    pub geo: &'a dyn Fn(f64, f64) -> Option<String>,
}

struct Cell {
    lat: f64,
    lon: f64,
    days: usize,
}

/// Haeufigste 0.01-Grad-Zellen nach Anzahl verschiedener Tage
fn cells(items: &[Item], gps: &[usize]) -> Vec<Cell> {
    let mut keys: Vec<String> = Vec::new();
    let mut map: HashMap<String, (Vec<usize>, HashSet<i64>)> = HashMap::new();
    for &i in gps {
        let (lat, lon) = items[i].gps.unwrap();
        let k = format!("{},{}", to_fixed(lat, 2), to_fixed(lon, 2));
        let e = map.entry(k.clone()).or_insert_with(|| {
            keys.push(k);
            (vec![], HashSet::new())
        });
        e.0.push(i);
        e.1.insert(items[i].day);
    }
    let mut v: Vec<Cell> = keys
        .iter()
        .map(|k| {
            let (pts, days) = &map[k];
            let n = pts.len() as f64;
            Cell {
                lat: pts.iter().map(|&i| items[i].gps.unwrap().0).fold(0.0, |a, x| a + x) / n,
                lon: pts.iter().map(|&i| items[i].gps.unwrap().1).fold(0.0, |a, x| a + x) / n,
                days: days.len(),
            }
        })
        .collect();
    v.sort_by(|a, b| b.days.cmp(&a.days));
    v
}

/// wie Number.prototype.toFixed: rundet den exakten Wert der Zahl, bei genau .5 nach oben (Rust: zur geraden Ziffer);
/// negative Zahlen behalten das Minus ("-0.00")
pub fn to_fixed(x: f64, d: usize) -> String {
    if !x.is_finite() {
        return format!("{x}");
    }
    let s = format!("{:.60}", x.abs());
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
    let fb = frac.as_bytes();
    let mut v: u128 = format!("{int}{}", &frac[..d]).parse().unwrap_or(0);
    if fb.get(d).map(|&c| c >= b'5').unwrap_or(false) {
        v += 1;
    }
    let digits = format!("{:0>w$}", v, w = d + 1);
    let (i, f) = digits.split_at(digits.len() - d);
    let sign = if x < 0.0 { "-" } else { "" };
    if d == 0 { format!("{sign}{i}") } else { format!("{sign}{i}.{f}") }
}

/// Punkt mit den meisten Nachbarn im Umkreis von 10 km
fn representative(items: &[Item], pts: &[usize]) -> (f64, f64) {
    let sample: Vec<usize> = if pts.len() > 150 {
        let step = pts.len().div_ceil(150);
        pts.iter().copied().enumerate().filter(|(i, _)| i % step == 0).map(|(_, p)| p).collect()
    } else {
        pts.to_vec()
    };
    let (mut best, mut best_n) = (sample[0], -1i64);
    for &a in &sample {
        let (la, oa) = items[a].gps.unwrap();
        let mut n = 0;
        for &b in &sample {
            let (lb, ob) = items[b].gps.unwrap();
            if dist_km(la, oa, lb, ob) < 10.0 {
                n += 1;
            }
        }
        if n > best_n {
            best_n = n;
            best = a;
        }
    }
    items[best].gps.unwrap()
}

pub const BUILTIN: [&str; 3] = ["vac", "trip", "work"];

/// Passt ein Ereignis zu einer eigenen Kategorie?
fn matches(c: &Cat, ev: &Event, a: &Analysis, zones: &[Zone], persons: &HashMap<i64, Vec<String>>) -> bool {
    if let Some(f) = c.from.as_deref() {
        if !f.is_empty() && f != "any" && ev.kind != f {
            return false;
        }
    }
    let n = ev.items.len() as f64;
    if num(&c.km_min).map(|v| ev.max_km < v).unwrap_or(false) {
        return false;
    }
    if num(&c.km_max).map(|v| ev.max_km > v).unwrap_or(false) {
        return false;
    }
    if num(&c.days_min).map(|v| (ev.days as f64) < v).unwrap_or(false) {
        return false;
    }
    if num(&c.days_max).map(|v| (ev.days as f64) > v).unwrap_or(false) {
        return false;
    }
    if num(&c.pics_min).map(|v| n < v).unwrap_or(false) {
        return false;
    }
    match c.week.as_deref() {
        Some("weekend") if ev.weekend_days == 0 => return false,
        Some("onlyweekend") if ev.weekend_days < ev.days => return false,
        Some("workdays") if ev.weekend_days > 0 => return false,
        _ => {}
    }
    if let Some(m) = c.months.as_deref() {
        if m.contains('0') {
            // irgendein Tag des Ereignisses liegt in einem gewaehlten Monat
            let start = crate::dates::day_of(ev.start);
            let mb = m.as_bytes();
            let hit = (0..ev.days).any(|i| mb.get(date_of(add_days(start, i)).month0() as usize) == Some(&b'1'));
            if !hit {
                return false;
            }
        }
    }
    if let Some(zid) = c.zone.as_deref().filter(|z| !z.is_empty()) {
        let Some(z) = zones.iter().find(|z| z.id == zid) else { return false };
        let inside = ev.far.iter().filter(|&&i| { let (la, lo) = a.items[i].gps.unwrap(); dist_km(z.lat, z.lon, la, lo) <= z.r }).count();
        if inside as f64 <= ev.far.len() as f64 / 2.0 {
            return false;
        }
    }
    if let Some(p) = c.place.as_deref().filter(|p| !p.is_empty()) {
        if !ev.place.to_lowercase().contains(&p.trim().to_lowercase()) {
            return false;
        }
    }
    let want: Vec<String> = c.persons.as_deref().unwrap_or("").split(',').map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).collect();
    if !want.is_empty() && !ev.items.iter().any(|&i| persons.get(&a.items[i].id).map(|ps| ps.iter().any(|p| want.contains(&p.to_lowercase()))).unwrap_or(false)) {
        return false;
    }
    true
}

/// Kurzbeschreibung der Bedingungen fuer die Begruendung
fn describe(c: &Cat) -> Vec<Reason> {
    let mut p = Vec::new();
    let s = |v: &Value| match v {
        Value::String(x) => x.clone(),
        x => x.to_string(),
    };
    let set = |v: &Value| !matches!(v, Value::Null) && !matches!(v, Value::String(x) if x.is_empty());
    if let Some(f) = c.from.as_deref().filter(|f| !f.is_empty() && *f != "any") {
        let pl = match f { "vac" => "Urlaube", "trip" => "Ausflüge", "work" => "Dienstreisen", x => x };
        p.push(reason("aus {0}", vec![pl.into()]));
    }
    if set(&c.km_min) { p.push(reason("ab {0} km", vec![s(&c.km_min)])); }
    if set(&c.km_max) { p.push(reason("bis {0} km", vec![s(&c.km_max)])); }
    if set(&c.days_min) { p.push(reason("ab {0} Tage", vec![s(&c.days_min)])); }
    if set(&c.days_max) { p.push(reason("bis {0} Tage", vec![s(&c.days_max)])); }
    match c.week.as_deref() {
        Some("weekend") => p.push(reason("mit Wochenende", vec![])),
        Some("onlyweekend") => p.push(reason("nur Wochenende", vec![])),
        Some("workdays") => p.push(reason("nur Werktage", vec![])),
        _ => {}
    }
    if let Some(m) = c.months.as_deref().filter(|m| m.contains('0')) {
        let l: Vec<String> = m.chars().enumerate().filter(|(_, v)| *v == '1').map(|(i, _)| (i + 1).to_string()).collect();
        p.push(reason("Monate {0}", vec![l.join(",")]));
    }
    if c.zone.as_deref().map(|z| !z.is_empty()).unwrap_or(false) { p.push(reason("in Zone", vec![])); }
    if let Some(x) = c.place.as_deref().filter(|x| !x.is_empty()) { p.push(reason("Ort enthält „{0}“", vec![x.into()])); }
    if let Some(x) = c.persons.as_deref().filter(|x| !x.is_empty()) { p.push(reason("mit {0}", vec![x.into()])); }
    p
}

/// Name einer eigenen Kategorie (wie kinds(): leer = „Kategorie n“)
pub fn cat_label(c: &Cat, i: usize) -> String {
    if c.name.is_empty() { format!("Kategorie {}", i + 1) } else { c.name.clone() }
}
pub fn active_cats(cfg: &Cfg) -> Vec<(String, String, &Cat)> {
    cfg.cats.iter().filter(|c| c.on != Some(false)).enumerate().map(|(i, c)| (format!("c:{}", id_str(&c.id)), cat_label(c, i), c)).collect()
}

/// Ort ohne Namen wie in Sort My Pictures („48.21N_16.37E“, auf 0.01° – „selber Ort“ bei Dienstreisen haengt davon ab)
pub fn fmt_coord(lat: f64, lon: f64) -> String {
    format!("{}{}_{}{}", to_fixed(lat.abs(), 2), if lat >= 0.0 { 'N' } else { 'S' }, to_fixed(lon.abs(), 2), if lon >= 0.0 { 'E' } else { 'W' })
}

pub fn run(inp: Input, s: &Cfg) -> Analysis {
    let mut items = inp.items;
    items.sort_by_key(|it| it.t); // stabil wie Array.sort
    let n = items.len();
    let zones = inp.zones;
    let gps: Vec<usize> = (0..n).filter(|&i| items[i].gps.is_some()).collect();

    // --- Wohnort(e) ---
    let home_zones: Vec<&Zone> = zones.iter().filter(|z| z.typ == "home").collect();
    let cell_list = cells(&items, &gps);
    let homes: Vec<Home> = if !home_zones.is_empty() {
        home_zones.iter().map(|z| Home { lat: z.lat, lon: z.lon, r: z.r, auto: false, days: 0, name: z.name.clone() }).collect()
    } else if s.home_auto && !cell_list.is_empty() {
        vec![Home { lat: cell_list[0].lat, lon: cell_list[0].lon, r: s.near_km, auto: true, days: cell_list[0].days, name: None }]
    } else {
        vec![]
    };
    let d_home = |lat: f64, lon: f64| homes.iter().map(|h| dist_km(h.lat, h.lon, lat, lon)).fold(f64::INFINITY, f64::min);

    // --- Alltagsorte (automatisch) ---
    let auto_daily: Vec<Home> = if !s.auto_daily || homes.is_empty() {
        vec![]
    } else {
        cell_list
            .iter()
            .filter(|c| c.days >= s.daily_min_days)
            .filter(|c| { let d = d_home(c.lat, c.lon); d > s.near_km && d < s.vac_km })
            .map(|c| Home { lat: c.lat, lon: c.lon, r: s.daily_radius_km, auto: true, days: c.days, name: None })
            .collect()
    };
    let daily_zones: Vec<Zone> = auto_daily.iter().map(|h| Zone { id: String::new(), typ: "ignore".into(), name: None, lat: h.lat, lon: h.lon, r: h.r }).collect();
    let ignore_zones: Vec<&Zone> = zones.iter().filter(|z| z.typ == "ignore").chain(daily_zones.iter()).collect();
    let mut dh = vec![f64::NAN; n];
    let mut near = vec![false; n];
    for &i in &gps {
        let (lat, lon) = items[i].gps.unwrap();
        dh[i] = d_home(lat, lon);
        near[i] = dh[i] < s.near_km || zone_hit(&home_zones, lat, lon).is_some() || zone_hit(&ignore_zones, lat, lon).is_some();
    }
    let far_ok = |i: usize| items[i].gps.is_some() && !near[i];

    let mut by_day: Vec<(i64, Vec<usize>)> = Vec::new();
    for i in 0..n {
        match by_day.last_mut() {
            Some((d, v)) if *d == items[i].day => v.push(i),
            _ => match by_day.iter_mut().find(|(d, _)| *d == items[i].day) {
                Some((_, v)) => v.push(i),
                None => by_day.push((items[i].day, vec![i])),
            },
        }
    }
    let day_idx: HashMap<i64, usize> = by_day.iter().enumerate().map(|(k, (d, _))| (*d, k)).collect();

    let mut events: Vec<Event> = Vec::new();
    let mut event_of: Vec<Option<usize>> = vec![None; n];
    let excluded = inp.excluded;
    let add_event = |kind: &str, all: Vec<usize>, events: &mut Vec<Event>, event_of: &mut Vec<Option<usize>>| {
        // Kennung vor dem Ausschliessen bilden, damit manuelle Aenderungen erhalten bleiben
        let Some(first_far) = all.iter().copied().find(|&m| far_ok(m)) else { return };
        let members: Vec<usize> = all.iter().copied().filter(|&m| !excluded.contains(&items[m].id)).collect();
        let far: Vec<usize> = members.iter().copied().filter(|&m| far_ok(m)).collect();
        if far.is_empty() {
            return;
        }
        let (lat, lon) = representative(&items, &far);
        let start = items[members[0]].t;
        let end = items[*members.last().unwrap()].t;
        let (sd, ed) = (items[members[0]].day, items[*members.last().unwrap()].day);
        let days = days_between(sd, ed) + 1;
        let weekend_days = (0..days).filter(|&i| is_weekend(add_days(sd, i))).count() as i64;
        let max_km = far.iter().map(|&p| dh[p]).fold(f64::NEG_INFINITY, f64::max);
        let per_day = members.len() as f64 / days as f64;
        let r = if kind == "vac" {
            reason("{0} Tage, bis {1} km von zu Hause", vec![days.to_string(), js_round(max_km).to_string()])
        } else {
            reason("{0} Bilder außerhalb, bis {1} km von zu Hause", vec![far.len().to_string(), js_round(max_km).to_string()])
        };
        let ei = events.len();
        for &m in &members {
            event_of[m] = Some(ei);
        }
        events.push(Event {
            key: items[first_far].id,
            kind: kind.into(),
            auto_kind: kind.into(),
            excluded: all.iter().copied().filter(|&m| excluded.contains(&items[m].id)).collect(),
            items: members,
            far,
            start,
            end,
            lat,
            lon,
            max_km,
            days,
            weekend_days,
            per_day,
            reason: r,
            place: String::new(),
            place_src: String::new(),
            by_zone: false,
            ok: false,
        });
    };
    let in_window = |list: &[usize], far: &[usize]| -> Vec<usize> {
        let (t0, t1) = (items[far[0]].t, items[*far.last().unwrap()].t);
        list.iter().copied().filter(|&m| items[m].t >= t0 && items[m].t <= t1 && if items[m].gps.is_some() { !near[m] } else { s.include_no_gps }).collect()
    };

    // --- Urlaube: zusammenhaengende Tage mit Bildern weiter weg als vacKm ---
    if s.vac_enabled {
        let mut far_days: Vec<i64> = gps.iter().filter(|&&i| !near[i] && dh[i] > s.vac_km).map(|&i| items[i].day).collect::<HashSet<_>>().into_iter().collect();
        far_days.sort();
        let mut runs: Vec<(i64, i64)> = Vec::new();
        let mut cur: Option<(i64, i64)> = None;
        for d in far_days {
            if let Some((first, last)) = cur {
                let gap = days_between(last, d);
                let mut ok = gap <= s.vac_max_gap + 1;
                // Luecken-Tage duerfen keine Bilder in der Naehe von zu Hause haben
                let mut i = 1;
                while ok && i < gap {
                    if let Some(&k) = day_idx.get(&add_days(last, i)) {
                        if by_day[k].1.iter().any(|&p| items[p].gps.is_some() && dh[p] <= s.vac_km) {
                            ok = false;
                        }
                    }
                    i += 1;
                }
                if ok {
                    cur = Some((first, d));
                    continue;
                }
                runs.push((first, last));
            }
            cur = Some((d, d));
        }
        if let Some(c) = cur {
            runs.push(c);
        }
        for (first, last) in runs {
            if days_between(first, last) + 1 < s.vac_min_days {
                continue;
            }
            let in_run: Vec<usize> = (0..n).filter(|&m| items[m].day >= first && items[m].day <= last).collect();
            let far: Vec<usize> = in_run.iter().copied().filter(|&m| far_ok(m)).collect();
            if !far.is_empty() {
                let w = in_window(&in_run, &far);
                add_event("vac", w, &mut events, &mut event_of);
            }
        }
    }

    // --- Ausfluege: einzelne Tage mit mehreren Bildern ausserhalb ---
    if s.trip_enabled {
        for (_, list) in &by_day {
            let free: Vec<usize> = list.iter().copied().filter(|&m| event_of[m].is_none()).collect();
            let far: Vec<usize> = free.iter().copied().filter(|&m| far_ok(m)).collect();
            if far.len() >= s.trip_min_pics && !far.is_empty() {
                let w = in_window(&free, &far);
                add_event("trip", w, &mut events, &mut event_of);
            }
        }
    }
    // nach Beginn sortieren (stabil), Zuordnung der Fotos mitnehmen
    let mut order: Vec<usize> = (0..events.len()).collect();
    order.sort_by_key(|&i| events[i].start);
    let mut pos = vec![0; events.len()];
    for (newi, &old) in order.iter().enumerate() {
        pos[old] = newi;
    }
    let mut ev_sorted: Vec<Option<Event>> = events.into_iter().map(Some).collect();
    let mut events: Vec<Event> = order.iter().map(|&i| ev_sorted[i].take().unwrap()).collect();
    for e in event_of.iter_mut() {
        if let Some(x) = e {
            *x = pos[*x];
        }
    }

    // --- Ortsnamen (Zone > OSM-Cache > Koordinaten) ---
    let named_zones: Vec<&Zone> = zones.iter().filter(|z| z.typ == "named" || z.typ == "work").collect();
    for ev in events.iter_mut() {
        let named = zone_hit(&named_zones, ev.lat, ev.lon);
        if let Some(name) = named.and_then(|z| z.name.clone()).filter(|n| !n.is_empty()) {
            ev.place = name;
            ev.place_src = "zone".into();
        } else if let Some(g) = (inp.geo)(ev.lat, ev.lon) {
            ev.place = g;
            ev.place_src = "geo".into();
        } else {
            ev.place = fmt_coord(ev.lat, ev.lon);
            ev.place_src = "coord".into();
        }
    }

    // --- Dienstreisen ---
    if s.work_enabled {
        let work_zones: Vec<&Zone> = zones.iter().filter(|z| z.typ == "work").collect();
        for ev in events.iter_mut() {
            let in_work = ev.far.iter().filter(|&&p| { let (la, lo) = items[p].gps.unwrap(); zone_hit(&work_zones, la, lo).is_some() }).count() as f64 > ev.far.len() as f64 / 2.0;
            let by_rule = ev.kind == "vac" && s.work_rule_enabled && (!s.work_no_weekend || ev.weekend_days == 0) && ev.per_day < s.work_max_per_day;
            if in_work {
                ev.kind = "work".into();
                ev.auto_kind = "work".into();
                ev.reason = reason("liegt in einer Zone „Dienstort“", vec![]);
                ev.by_zone = true;
            } else if by_rule {
                ev.kind = "work".into();
                ev.auto_kind = "work".into();
                ev.reason = reason(
                    "Regel: {0}{1} Bilder/Tag (Grenze {2})",
                    vec![if s.work_no_weekend { "nur Werktage, ".into() } else { String::new() }, to_fixed(ev.per_day, 1), js_num(s.work_max_per_day)],
                );
            }
        }
        if s.work_same_place {
            let places: HashSet<String> = events.iter().filter(|e| e.kind == "work").map(|e| e.place.clone()).collect();
            for ev in events.iter_mut() {
                if ev.kind == "trip" && places.contains(&ev.place) && !is_weekend(crate::dates::day_of(ev.start)) {
                    ev.kind = "work".into();
                    ev.auto_kind = "work".into();
                    ev.reason = reason("Werktag am selben Ort wie andere Dienstreisen", vec![]);
                }
            }
        }
    }

    let mut a = Analysis { items, event_of, near, homes, auto_daily, events: vec![], with_gps: gps.len() };

    // --- Eigene Kategorien: die erste passende in der Reihenfolge der Liste gewinnt ---
    let cats = active_cats(s);
    for i in 0..events.len() {
        let Some((id, label, c)) = cats.iter().find(|(_, _, c)| matches(c, &events[i], &a, zones, inp.persons)) else { continue };
        let ev = &mut events[i];
        ev.kind = id.clone();
        ev.auto_kind = id.clone();
        ev.reason = Reason { t: "Eigene Kategorie „{0}“".into(), a: vec![label.clone()], parts: describe(c) };
    }

    // --- Manuelle Aenderungen ---
    let valid: HashSet<String> = BUILTIN.iter().map(|s| s.to_string()).chain(cats.iter().map(|c| c.0.clone())).chain(std::iter::once("none".to_string())).collect();
    for ev in events.iter_mut() {
        let Some(o) = inp.overrides.get(&ev.key) else { continue };
        if let Some(k) = o.kind.as_ref().filter(|k| valid.contains(*k)) {
            ev.kind = k.clone();
        }
        if let Some(nm) = o.name.as_ref().filter(|x| !x.is_empty()) {
            ev.place = nm.clone();
            ev.place_src = "manual".into();
        }
        ev.ok = o.ok;
    }
    for (ei, ev) in events.iter().enumerate() {
        if ev.kind == "none" {
            for &m in &ev.items {
                if a.event_of[m] == Some(ei) {
                    a.event_of[m] = None;
                }
            }
        }
    }
    a.events = events;
    a
}

/// Math.round wie in JavaScript (.5 nach oben)
fn js_round(x: f64) -> i64 {
    (x + 0.5).floor() as i64
}
/// Zahl wie JavaScript sie ausgibt (5 statt 5.0)
fn js_num(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 { format!("{}", x as i64) } else { format!("{x}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn days() {
        assert_eq!(days_between(20240227, 20240301), 3);
        assert_eq!(add_days(20241231, 1), 20250101);
        assert!(is_weekend(20240302));
        assert!(!is_weekend(20240304));
        assert_eq!(js_round(2.5), 3);
        assert_eq!(to_fixed(-0.001, 2), "-0.00");
        assert_eq!(to_fixed(48.123456789, 5), "48.12346");
        assert_eq!(to_fixed(2.25, 1), "2.3");
        assert_eq!(to_fixed(0.15, 1), "0.1");
        assert_eq!(to_fixed(9.96, 1), "10.0");
        assert_eq!(to_fixed(0.004, 2), "0.00");
    }
}
