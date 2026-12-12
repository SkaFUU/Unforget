// Alben: automatische (aus der Ereignis-Erkennung, analyze.rs) und eigene.
// Automatische Alben werden jedes Mal neu erkannt; gespeichert werden nur Aenderungen des Nutzers in album
// (kind='auto', auto_key = Hash des ersten Fotos ausserhalb): andere Art, Name, geprueft, entfernte Fotos.
// So bleiben Aenderungen auch beim Verschieben der Dateien erhalten (Hash statt Pfad).
use crate::analyze::{self, Analysis, Cfg, Input, Item, Override, Reason, Zone};
use crate::db;
use anyhow::{anyhow, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// Arten (eingebaut + eigene Kategorien + „kein Album“) fuer die Oberflaeche
#[derive(Serialize, Clone)]
pub struct Kind {
    pub id: String,
    /// eingebaute: deutscher Text (wird uebersetzt), eigene: Name
    pub label: String,
    pub plural: String,
    pub color: String,
    pub custom: bool,
}

pub fn kinds(cfg: &Cfg) -> Vec<Kind> {
    let mut v = vec![
        Kind { id: "vac".into(), label: "Urlaub".into(), plural: "Urlaube".into(), color: "#e8590c".into(), custom: false },
        Kind { id: "trip".into(), label: "Ausflug".into(), plural: "Ausflüge".into(), color: "#2f9e44".into(), custom: false },
        Kind { id: "work".into(), label: "Dienstreise".into(), plural: "Dienstreisen".into(), color: "#1971c2".into(), custom: false },
    ];
    for (id, label, c) in analyze::active_cats(cfg) {
        v.push(Kind { id, plural: label.clone(), label, color: if c.color.is_empty() { "#f08c00".into() } else { c.color.clone() }, custom: true });
    }
    v.push(Kind { id: "none".into(), label: "Kein Album".into(), plural: "Ohne Album".into(), color: "#868e96".into(), custom: false });
    v
}

#[derive(Serialize)]
pub struct AlbumCard {
    /// "a:<key>" automatisch, "m:<id>" eigenes Album
    pub id: String,
    pub kind: String,
    pub auto_kind: Option<String>,
    pub title: String,
    /// zone | geo | coord | manual
    pub place_src: String,
    pub start: i64,
    pub end: i64,
    pub days: i64,
    pub count: usize,
    pub cover: Option<i64>,
    pub reason: Option<Reason>,
    pub ok: bool,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub max_km: Option<f64>,
    pub excluded: usize,
    /// geteiltes Album: Name des Geraets, das es geteilt hat (nur hinzufuegen erlaubt)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// eigenes Album: mit so vielen Geraeten geteilt
    #[serde(skip_serializing_if = "is_zero")]
    pub shared: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[derive(Serialize)]
pub struct Albums {
    pub kinds: Vec<Kind>,
    pub albums: Vec<AlbumCard>,
    pub with_gps: usize,
    pub homes: Vec<analyze::Home>,
    pub ms: f64,
}

// ---------- Laden ----------
pub fn load_zones(c: &Connection) -> Result<Vec<Zone>> {
    let mut s = c.prepare("SELECT id, type, name, lat, lon, r FROM zone ORDER BY rowid")?;
    let v = s.query_map([], |r| Ok(Zone { id: r.get(0)?, typ: r.get(1)?, name: r.get(2)?, lat: r.get(3)?, lon: r.get(4)?, r: r.get(5)? }))?.collect::<Result<_, _>>()?;
    Ok(v)
}

fn load_items(c: &Connection) -> Result<(Vec<Item>, HashMap<i64, String>)> {
    let mut s = c.prepare(
        "SELECT a.id, a.taken_at, a.day, a.lat, a.lon, a.hash FROM asset a WHERE a.area='photos' AND a.hidden=0
         AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id) ORDER BY a.taken_at, a.id",
    )?;
    let mut items = Vec::new();
    let mut hash = HashMap::new();
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        let (lat, lon): (Option<f64>, Option<f64>) = (r.get(3)?, r.get(4)?);
        let id: i64 = r.get(0)?;
        items.push(Item { id, t: r.get(1)?, day: r.get(2)?, gps: lat.zip(lon) });
        hash.insert(id, r.get(5)?);
    }
    Ok((items, hash))
}

/// Ortsnamen aus dem Cache der Online-Ortsnamen (geocache: "lat,lon" auf 3 Stellen -> {country,state,town})
pub struct GeoNames {
    exact: HashMap<String, String>,
    all: Vec<(f64, f64, String)>,
}
/// ohne genauen Treffer gilt der naechste Eintrag bis zu dieser Entfernung: die Mitte eines Albums liegt auf jedem
/// Geraet etwas anders (je nach Fotos), die Namen sind Orte (Stadt/Gemeinde)
pub const GEO_NEAR_KM: f64 = 2.0;
impl GeoNames {
    pub fn get(&self, lat: f64, lon: f64) -> Option<String> {
        if let Some(n) = self.exact.get(&geo_key(lat, lon)) {
            return Some(n.clone());
        }
        let k = lat.to_radians().cos();
        self.all
            .iter()
            .map(|(la, lo, n)| (((la - lat) * 111.32).powi(2) + ((lo - lon) * 111.32 * k).powi(2), n))
            .filter(|(d, _)| *d <= GEO_NEAR_KM * GEO_NEAR_KM)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, n)| n.clone())
    }
}
pub fn geo_names(c: &Connection) -> Result<GeoNames> {
    let mut s = c.prepare("SELECT key, value FROM geocache")?;
    let mut g = GeoNames { exact: HashMap::new(), all: vec![] };
    for r in s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (k, v) = r?;
        let j: serde_json::Value = serde_json::from_str(&v).unwrap_or_default();
        let town = j["town"].as_str().unwrap_or("");
        let country = j["country"].as_str().unwrap_or("");
        let name = [town, country].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join(", ");
        if !name.is_empty() {
            if let Some((la, lo)) = geo_parse(&k) {
                g.all.push((la, lo, name.clone()));
            }
            g.exact.insert(k, name);
        }
    }
    Ok(g)
}

pub struct State {
    pub analysis: Analysis,
    pub cfg: Cfg,
    /// Asset -> Hash (Kennung der automatischen Alben)
    pub hash: HashMap<i64, String>,
    /// auto_key (Hash) -> album.id
    pub rows: HashMap<String, i64>,
}

/// Alles, was die Ereignis-Erkennung liest (Grundlage fuer State und fuer den Zwischenspeicher)
struct Loaded {
    cfg: Cfg,
    zones: Vec<Zone>,
    items: Vec<Item>,
    hash: HashMap<i64, String>,
    overrides: HashMap<i64, Override>,
    rows: HashMap<String, i64>,
    excluded: HashSet<i64>,
    geo: GeoNames,
}

fn load(c: &Connection) -> Result<Loaded> {
    let cfg = Cfg::from_settings(&db::settings_all(c)?);
    let zones = load_zones(c)?;
    let (items, hash) = load_items(c)?;
    let by_hash: HashMap<&str, i64> = hash.iter().map(|(id, h)| (h.as_str(), *id)).collect();
    let mut overrides = HashMap::new();
    let mut rows = HashMap::new();
    {
        let mut s = c.prepare("SELECT id, auto_key, override_kind, title, reviewed FROM album WHERE kind='auto'")?;
        for r in s.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, bool>(4)?)))? {
            let (id, key, kind, title, ok) = r?;
            if let Some(&aid) = by_hash.get(key.as_str()) {
                overrides.insert(aid, Override { kind, name: title, ok });
            }
            rows.insert(key, id);
        }
    }
    let excluded: HashSet<i64> = c
        .prepare("SELECT DISTINCT aa.asset_id FROM album_asset aa JOIN album a ON a.id=aa.album_id WHERE a.kind='auto' AND aa.excluded=1")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let geo = geo_names(c)?;
    Ok(Loaded { cfg, zones, items, hash, overrides, rows, excluded, geo })
}

/// Pruefsumme ueber alle Eingaben (M23). Gleiche Pruefsumme = gleiche Eingaben = gleiches Ergebnis; jede Aenderung
/// (Foto, Datum, Ort, Album-Aenderung, Zone, Ortsname, Einstellung, Person) ergibt eine andere. Ungeordnete Mengen
/// werden sortiert, sonst gaebe jeder Aufruf eine andere Summe (dann wuerde nur unnoetig neu gerechnet).
fn fingerprint(l: &Loaded, persons: &HashMap<i64, Vec<String>>) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    let mut s = |b: &[u8]| {
        h.update(&(b.len() as u64).to_le_bytes());
        h.update(b);
    };
    s(format!("{:?}", l.cfg).as_bytes());
    s(format!("{:?}", l.zones).as_bytes());
    for it in &l.items {
        s(&it.id.to_le_bytes());
        s(&it.t.to_le_bytes());
        s(&it.day.to_le_bytes());
        match it.gps {
            Some((a, b)) => {
                s(&a.to_bits().to_le_bytes());
                s(&b.to_bits().to_le_bytes());
            }
            None => s(b"-"),
        }
        s(l.hash.get(&it.id).map(|x| x.as_bytes()).unwrap_or(b"-"));
    }
    let mut ov: Vec<_> = l.overrides.iter().collect();
    ov.sort_by_key(|(k, _)| **k);
    s(format!("{ov:?}").as_bytes());
    let mut rows: Vec<_> = l.rows.iter().collect();
    rows.sort();
    s(format!("{rows:?}").as_bytes());
    let mut ex: Vec<_> = l.excluded.iter().collect();
    ex.sort();
    s(format!("{ex:?}").as_bytes());
    let mut ge: Vec<_> = l.geo.exact.iter().collect();
    ge.sort();
    s(format!("{ge:?}").as_bytes());
    for (a, b, n) in &l.geo.all {
        s(&a.to_bits().to_le_bytes());
        s(&b.to_bits().to_le_bytes());
        s(n.as_bytes());
    }
    let mut ps: Vec<_> = persons.iter().collect();
    ps.sort_by_key(|(k, _)| **k);
    s(format!("{ps:?}").as_bytes());
    *h.finalize().as_bytes()
}

fn compute(l: Loaded, persons: &HashMap<i64, Vec<String>>) -> State {
    let Loaded { cfg, zones, items, hash, overrides, rows, excluded, geo } = l;
    let lookup = |lat: f64, lon: f64| geo.get(lat, lon);
    let analysis = analyze::run(Input { items, zones: &zones, overrides: &overrides, excluded: &excluded, persons, geo: &lookup }, &cfg);
    State { analysis, cfg, hash, rows }
}

/// Ereignisse erkennen. persons: Personen je Foto (aus der Gesichtserkennung) fuer Kategorien „mit …“
pub fn analyze(c: &Connection, persons: &HashMap<i64, Vec<String>>) -> Result<State> {
    Ok(compute(load(c)?, persons))
}

/// M23: Ergebnis der Ereignis-Erkennung, solange sich keine Eingabe aendert. Suche und Alben-Ansicht brauchen es bei
/// jedem Aufruf; das Erkennen kostet bei grossen Bibliotheken ein Vielfaches des Ladens.
#[derive(Default)]
pub struct Cache(parking_lot::Mutex<Option<([u8; 32], std::sync::Arc<State>)>>);

pub fn analyze_cached(c: &Connection, persons: &HashMap<i64, Vec<String>>, cache: &Cache) -> Result<std::sync::Arc<State>> {
    let l = load(c)?;
    let fp = fingerprint(&l, persons);
    if let Some((k, st)) = cache.0.lock().as_ref() {
        if *k == fp {
            return Ok(st.clone());
        }
    }
    let st = std::sync::Arc::new(compute(l, persons));
    *cache.0.lock() = Some((fp, st.clone()));
    Ok(st)
}

impl State {
    pub fn list(&self, c: &Connection, ms: f64) -> Result<Albums> {
        let a = &self.analysis;
        let mut albums: Vec<AlbumCard> = a
            .events
            .iter()
            .map(|e| AlbumCard {
                id: format!("a:{}", e.key),
                kind: e.kind.clone(),
                auto_kind: Some(e.auto_kind.clone()),
                title: e.place.clone(),
                place_src: e.place_src.clone(),
                start: e.start,
                end: e.end,
                days: e.days,
                count: e.items.len(),
                cover: e.far.get(e.far.len() / 2).map(|&i| a.items[i].id),
                reason: Some(e.reason.clone()),
                ok: e.ok,
                lat: Some(e.lat),
                lon: Some(e.lon),
                max_km: Some(e.max_km),
                excluded: e.excluded.len(),
                from: None,
                shared: 0,
            })
            .collect();
        // eigene Alben
        let mut s = c.prepare(
            "SELECT al.id, al.title, CASE WHEN EXISTS(SELECT 1 FROM file f WHERE f.asset_id=al.cover) THEN al.cover END,
                    MIN(a.taken_at), MAX(a.taken_at), COUNT(a.id), MIN(a.day), MAX(a.day),
                    (SELECT x.asset_id FROM album_asset x JOIN asset y ON y.id=x.asset_id WHERE x.album_id=al.id AND x.excluded=0
                       AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=y.id) ORDER BY y.taken_at DESC LIMIT 1),
                    CASE WHEN al.shared_from IS NOT NULL THEN COALESCE(al.shared_name, '?') END,
                    (SELECT COUNT(*) FROM album_share s WHERE s.album_key = 'manual:' || al.uid)
             FROM album al LEFT JOIN album_asset aa ON aa.album_id=al.id AND aa.excluded=0
               LEFT JOIN asset a ON a.id=aa.asset_id AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id)
             WHERE al.kind='manual' AND al.gone=0 GROUP BY al.id ORDER BY al.updated DESC",
        )?;
        let rows = s.query_map([], |r| {
            let (d0, d1): (Option<i64>, Option<i64>) = (r.get(6)?, r.get(7)?);
            let cover: Option<i64> = r.get(2)?;
            Ok(AlbumCard {
                id: format!("m:{}", r.get::<_, i64>(0)?),
                kind: "manual".into(),
                auto_kind: None,
                title: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                place_src: "manual".into(),
                start: r.get::<_, Option<i64>>(3)?.unwrap_or(0),
                end: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                days: match (d0, d1) {
                    (Some(a), Some(b)) => crate::analyze::days_between_pub(a, b) + 1,
                    _ => 0,
                },
                count: r.get::<_, i64>(5)? as usize,
                cover: cover.or(r.get(8)?),
                reason: None,
                ok: true,
                lat: None,
                lon: None,
                max_km: None,
                excluded: 0,
                from: r.get(9)?,
                shared: r.get::<_, i64>(10)? as usize,
            })
        })?;
        for r in rows {
            albums.push(r?);
        }
        Ok(Albums { kinds: kinds(&self.cfg), albums, with_gps: a.with_gps, homes: a.homes.clone(), ms })
    }

    /// Fuer die Suche: welche Alben (Art, Titel) jedes Foto hat
    pub fn index(&self, c: &Connection) -> Result<crate::search::AlbumIndex> {
        let mut ix = crate::search::AlbumIndex::default();
        let a = &self.analysis;
        for e in a.events.iter().filter(|e| e.kind != "none") {
            let i = ix.albums.len();
            ix.albums.push((format!("a:{}", e.key), e.kind.clone(), e.place.clone()));
            for &m in &e.items {
                ix.of.entry(a.items[m].id).or_default().push(i);
            }
        }
        let mut s = c.prepare("SELECT al.id, al.title, aa.asset_id FROM album al JOIN album_asset aa ON aa.album_id=al.id WHERE al.kind='manual' AND al.gone=0 AND aa.excluded=0 ORDER BY al.id")?;
        let mut last = None;
        for r in s.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, i64>(2)?)))? {
            let (id, title, asset) = r?;
            if last != Some(id) {
                ix.albums.push((format!("m:{id}"), "manual".into(), title.unwrap_or_default()));
                last = Some(id);
            }
            let i = ix.albums.len() - 1;
            ix.of.entry(asset).or_default().push(i);
        }
        Ok(ix)
    }

    fn event(&self, key: i64) -> Option<&analyze::Event> {
        self.analysis.events.iter().find(|e| e.key == key)
    }

    /// Fotos eines Albums (Asset-Ids), bei automatischen auch die entfernten (zum Zurueckholen)
    pub fn photos(&self, c: &Connection, id: &str) -> Result<(Vec<i64>, Vec<i64>)> {
        if let Some(k) = id.strip_prefix("a:") {
            let e = self.event(k.parse()?).ok_or_else(|| anyhow!("Album nicht gefunden"))?;
            let a = &self.analysis;
            return Ok((e.items.iter().map(|&i| a.items[i].id).collect(), e.excluded.iter().map(|&i| a.items[i].id).collect()));
        }
        let mid: i64 = id.strip_prefix("m:").ok_or_else(|| anyhow!("Album nicht gefunden"))?.parse()?;
        let v = c.prepare("SELECT asset_id FROM album_asset WHERE album_id=? AND excluded=0")?.query_map([mid], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok((v, vec![]))
    }

    /// Zeile fuer Aenderungen an einem automatischen Album (wird bei Bedarf angelegt)
    fn row(&self, c: &Connection, key: i64) -> Result<i64> {
        let h = self.hash.get(&key).ok_or_else(|| anyhow!("Album nicht gefunden"))?;
        if let Some(id) = c.query_row("SELECT id FROM album WHERE kind='auto' AND auto_key=?", [h], |r| r.get(0)).optional()? {
            return Ok(id);
        }
        let e = self.event(key);
        c.execute(
            "INSERT INTO album(kind, auto_key, start, end, lat, lon, updated) VALUES('auto', ?, ?, ?, ?, ?, ?)",
            params![h, e.map(|e| e.start), e.map(|e| e.end), e.map(|e| e.lat), e.map(|e| e.lon), db::now_ms()],
        )?;
        Ok(c.last_insert_rowid())
    }
}

fn manual_id(id: &str) -> Result<i64> {
    Ok(id.strip_prefix("m:").ok_or_else(|| anyhow!("kein eigenes Album"))?.parse()?)
}

/// Geteiltes Album von jemand anderem: nur hinzufuegen erlaubt, alles andere darf nur der Ersteller
fn only_creator(c: &Connection, mid: i64) -> Result<()> {
    if crate::share::album_origin(c, mid)?.is_some() {
        return Err(anyhow!("Das kann nur, wer das Album geteilt hat. Du kannst Fotos hinzufügen oder das Album bei dir entfernen."));
    }
    Ok(())
}

/// Art, Name oder „geprueft“ eines Albums aendern. kind: Art-Id; name: leer = automatischer Name
pub fn set(c: &Connection, st: &State, id: &str, kind: Option<&str>, name: Option<&str>, ok: Option<bool>) -> Result<()> {
    let now = db::now_ms();
    if let Some(k) = id.strip_prefix("a:") {
        let row = st.row(c, k.parse()?)?;
        let auto = st.event(k.parse()?).map(|e| e.auto_kind.clone());
        if let Some(kind) = kind {
            // zurueck auf den Vorschlag = keine Aenderung speichern
            let v = if Some(kind.to_string()) == auto { None } else { Some(kind) };
            c.execute("UPDATE album SET override_kind=?, updated=? WHERE id=?", params![v, now, row])?;
        }
        if let Some(n) = name {
            let n = n.trim();
            c.execute("UPDATE album SET title=?, updated=? WHERE id=?", params![if n.is_empty() { None } else { Some(n) }, now, row])?;
        }
        if let Some(ok) = ok {
            c.execute("UPDATE album SET reviewed=?, updated=? WHERE id=?", params![ok, now, row])?;
        }
        return crate::changes::album(c, row);
    }
    let mid = manual_id(id)?;
    only_creator(c, mid)?;
    if let Some(n) = name {
        c.execute("UPDATE album SET title=?, updated=? WHERE id=?", params![n.trim(), now, mid])?;
    }
    crate::changes::album(c, mid)
}

/// Fotos aus einem Album nehmen (automatisch: als ausgeschlossen merken; eigenes: entfernen) oder zurueckholen
pub fn exclude(c: &Connection, st: &State, id: &str, ids: &[i64], back: bool) -> Result<()> {
    if let Some(k) = id.strip_prefix("a:") {
        let row = st.row(c, k.parse()?)?;
        for a in ids {
            if back {
                c.execute("DELETE FROM album_asset WHERE album_id=? AND asset_id=?", (row, a))?;
            } else {
                c.execute("INSERT OR REPLACE INTO album_asset(album_id, asset_id, excluded) VALUES(?,?,1)", (row, a))?;
            }
            crate::changes::album_asset(c, row, *a)?;
        }
        return Ok(());
    }
    let mid = manual_id(id)?;
    only_creator(c, mid)?;
    for a in ids {
        c.execute("DELETE FROM album_asset WHERE album_id=? AND asset_id=?", (mid, a))?;
        crate::changes::album_asset(c, mid, *a)?;
    }
    c.execute("UPDATE album SET updated=? WHERE id=?", (db::now_ms(), mid))?;
    Ok(())
}

pub fn create(c: &Connection, title: &str, ids: &[i64]) -> Result<String> {
    c.execute("INSERT INTO album(kind, title, updated) VALUES('manual', ?, ?)", params![title.trim(), db::now_ms()])?;
    let id = c.last_insert_rowid();
    crate::changes::album(c, id)?;
    add(c, &format!("m:{id}"), ids)?;
    Ok(format!("m:{id}"))
}

pub fn add(c: &Connection, id: &str, ids: &[i64]) -> Result<()> {
    let mid = manual_id(id)?;
    for a in ids {
        c.execute("INSERT OR REPLACE INTO album_asset(album_id, asset_id, excluded) VALUES(?,?,0)", (mid, a))?;
        crate::changes::album_asset(c, mid, *a)?;
    }
    c.execute("UPDATE album SET updated=? WHERE id=?", (db::now_ms(), mid))?;
    Ok(())
}

/// Eigenes Album loeschen (ueberall); ein geteiltes Album von jemand anderem nur hier entfernen
pub fn delete(c: &Connection, id: &str) -> Result<()> {
    let mid = manual_id(id)?;
    if crate::share::album_origin(c, mid)?.is_some() {
        return crate::share::remove_here(c, mid);
    }
    let key = crate::changes::album_key(c, mid)?;
    c.execute("DELETE FROM album WHERE id=? AND kind='manual'", [mid])?;
    c.execute("DELETE FROM album_share WHERE album_key=?", [&key])?;
    crate::changes::album_gone(c, &key)
}

/// eigene Alben, in denen ein Foto liegt
pub fn albums_of(c: &Connection, asset: i64) -> Result<Vec<String>> {
    let v = c
        .prepare("SELECT 'm:' || al.id FROM album al JOIN album_asset aa ON aa.album_id=al.id WHERE al.kind='manual' AND aa.asset_id=? AND aa.excluded=0")?
        .query_map([asset], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

// ---------- Online-Ortsnamen (Cache) ----------
pub fn geo_key(lat: f64, lon: f64) -> String {
    format!("{},{}", analyze::to_fixed(lat, 3), analyze::to_fixed(lon, 3))
}
/// Orte der automatischen Alben, fuer die noch kein Name im Cache ist
pub fn geo_missing(c: &Connection, st: &State) -> Result<Vec<(f64, f64)>> {
    let have: HashSet<String> = c.prepare("SELECT key FROM geocache")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let mut seen = HashSet::new();
    let pts: Vec<(f64, f64)> = st
        .analysis
        .events
        .iter()
        .filter(|e| e.place_src == "coord")
        .map(|e| (e.lat, e.lon))
        .filter(|&(la, lo)| { let k = geo_key(la, lo); !have.contains(&k) && seen.insert(k) })
        .collect();
    Ok(spread(pts))
}
/// A8 (Nominatim: kein Massenabruf): je GEO_NEAR_KM nur einen Punkt fragen – die Nachbarn bekommen ihren Namen danach
/// über den nächsten bekannten Ort (GeoNames::get); bleibt einer ohne, kommt er beim nächsten Durchlauf dran.
fn spread(pts: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (la, lo) in pts {
        let k = la.to_radians().cos();
        let near = out.iter().any(|&(a, b)| ((a - la) * 111.32).powi(2) + ((b - lo) * 111.32 * k).powi(2) <= GEO_NEAR_KM * GEO_NEAR_KM);
        if !near {
            out.push((la, lo));
        }
    }
    out
}

#[cfg(test)]
mod geo_tests {
    #[test]
    fn spread_asks_once_per_place() {
        // drei Punkte in derselben Stadt (< 2 km), einer 30 km weiter
        let v = super::spread(vec![(48.2082, 16.3738), (48.2100, 16.3800), (48.2000, 16.3650), (48.4000, 16.6000)]);
        assert_eq!(v, vec![(48.2082, 16.3738), (48.4000, 16.6000)]);
    }
}
pub fn geo_set(c: &Connection, lat: f64, lon: f64, value: &serde_json::Value) -> Result<()> {
    c.execute("INSERT OR REPLACE INTO geocache(key, value) VALUES(?,?)", params![geo_key(lat, lon), value.to_string()])?;
    Ok(())
}
pub fn geo_clear(c: &Connection) -> Result<usize> {
    Ok(c.execute("DELETE FROM geocache", [])?)
}
/// "lat,lon" -> Zahlen (nur gueltige Koordinaten)
fn geo_parse(k: &str) -> Option<(f64, f64)> {
    let (a, b) = k.split_once(',')?;
    let (la, lo) = (a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?);
    (la.is_finite() && lo.is_finite() && la.abs() <= 90.0 && lo.abs() <= 180.0).then_some((la, lo))
}

// ---------- Ortsnamen beim Abgleich (nur „Meins“-Geraete, syncnet „geo“) ----------
// Berechnetes Ergebnis, keine Benutzer-Aenderung: geht nicht ueber changes.rs, sondern als ganzer Cache.
/// alle Eintraege des Caches (Schluessel, JSON)
pub fn geo_all(c: &Connection) -> Result<Vec<(String, String)>> {
    let mut s = c.prepare("SELECT key, value FROM geocache ORDER BY key")?;
    let v = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    Ok(v)
}
/// Eintraege eines anderen Geraets uebernehmen: nur fehlende (eigene bleiben), nur gueltige; Rueckgabe = neu
pub fn geo_merge(c: &Connection, entries: &[(String, String)]) -> Result<usize> {
    let mut ins = c.prepare_cached("INSERT OR IGNORE INTO geocache(key, value) VALUES(?,?)")?;
    let mut n = 0;
    for (k, v) in entries.iter().take(200_000) {
        let Some((la, lo)) = geo_parse(k) else { continue };
        let Ok(j) = serde_json::from_str::<serde_json::Value>(v) else { continue };
        let f = |x: &str| j[x].as_str().unwrap_or("").trim().chars().take(200).collect::<String>();
        let (country, state, town) = (f("country"), f("state"), f("town"));
        if country.is_empty() && town.is_empty() {
            continue;
        }
        let val = serde_json::json!({ "country": country, "state": state, "town": town });
        n += ins.execute(params![geo_key(la, lo), val.to_string()])?;
    }
    Ok(n)
}

// ---------- Zonen ----------
pub fn zone_set(c: &Connection, z: &Zone) -> Result<()> {
    c.execute("INSERT OR REPLACE INTO zone(id, type, name, lat, lon, r) VALUES(?,?,?,?,?,?)", params![z.id, z.typ, z.name, z.lat, z.lon, z.r])?;
    crate::changes::zone(c, &z.id, Some(serde_json::to_value(z)?))
}
pub fn zone_delete(c: &Connection, id: &str) -> Result<()> {
    c.execute("DELETE FROM zone WHERE id=?", [id])?;
    crate::changes::zone(c, id, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// M23: Zwischenspeicher der Ereignis-Erkennung – gleich bleibt gleich, jede Aenderung (Album umbenennen,
    /// Foto entfernen, Ort, Zone, Person, Einstellung, neues Foto) ist sofort sichtbar
    #[test]
    fn cache_follows_every_change() {
        let dir = std::env::temp_dir().join(format!("uf-albcache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db = crate::db::Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        c.execute("INSERT INTO root(id, path, added) VALUES(1, 'C:/Fotos', 1)", []).unwrap();
        // Zuhause (Wien) ueber viele Tage, dazu eine Woche Urlaub (Rom)
        let mut id = 0i64;
        let mut add = |c: &Connection, day: i64, t: i64, lat: f64, lon: f64| {
            id += 1;
            c.execute(
                "INSERT INTO asset(id, hash, size, kind, taken_at, day, lat, lon, created, updated) VALUES(?1, ?2, 1, 'photo', ?3, ?4, ?5, ?6, 0, 0)",
                params![id, format!("h{id}"), t, day, lat, lon],
            )
            .unwrap();
            c.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(?1, 1, ?2, '', 1, 0)", params![id, format!("{id}.jpg")]).unwrap();
            id
        };
        let day_ms = 86_400_000i64;
        let t0 = 1_700_000_000_000i64;
        for d in 0..60 {
            for k in 0..3 {
                add(&c, 20231101 + d, t0 + d * day_ms + k * 3_600_000, 48.2082, 16.3738);
            }
        }
        let mut rome = vec![];
        for d in 0..7 {
            for k in 0..6 {
                rome.push(add(&c, 20240301 + d, t0 + (120 + d) * day_ms + k * 3_600_000, 41.9028, 12.4964));
            }
        }
        let cache = Cache::default();
        let none = HashMap::new();
        let a = analyze_cached(&c, &none, &cache).unwrap();
        let b = analyze_cached(&c, &none, &cache).unwrap();
        assert!(Arc::ptr_eq(&a, &b), "unveraendert: kein neues Erkennen");
        let plain = analyze(&c, &none).unwrap();
        let keys = |s: &State| s.analysis.events.iter().map(|e| (e.key, e.kind.clone(), e.place.clone(), e.items.len())).collect::<Vec<_>>();
        assert_eq!(keys(&a), keys(&plain), "gleiches Ergebnis wie ohne Zwischenspeicher");
        let trip = a.analysis.events.iter().find(|e| e.items.iter().any(|&i| rome.contains(&a.analysis.items[i].id)) && e.kind != "none").expect("Urlaub erkannt");
        let tid = format!("a:{}", trip.key);
        let n_trip = trip.items.len();

        // Album umbenennen -> sofort neuer Titel
        set(&c, &a, &tid, None, Some("Rom 2024"), None).unwrap();
        let s = analyze_cached(&c, &none, &cache).unwrap();
        assert!(!Arc::ptr_eq(&a, &s));
        assert!(s.list(&c, 0.0).unwrap().albums.iter().any(|x| x.title == "Rom 2024"), "neuer Name sofort sichtbar");
        assert_eq!(keys(&s), keys(&analyze(&c, &none).unwrap()));
        // Foto aus dem Album nehmen
        exclude(&c, &s, &tid, &[rome[0]], false).unwrap();
        let s2 = analyze_cached(&c, &none, &cache).unwrap();
        assert!(!Arc::ptr_eq(&s, &s2));
        assert_eq!(s2.photos(&c, &tid).unwrap().0.len(), n_trip - 1, "entferntes Foto sofort weg");
        // Ort eines Fotos aendern
        let s3 = analyze_cached(&c, &none, &cache).unwrap();
        assert!(Arc::ptr_eq(&s2, &s3));
        c.execute("UPDATE asset SET lat=lat+0.0001 WHERE id=?", [rome[1]]).unwrap();
        let s4 = analyze_cached(&c, &none, &cache).unwrap();
        assert!(!Arc::ptr_eq(&s3, &s4), "Ort geaendert");
        // Zone, Ortsname, Einstellung, Person, neues Foto, Foto ausgeblendet
        zone_set(&c, &Zone { id: "z1".into(), typ: "home".into(), name: Some("Daheim".into()), lat: 48.2082, lon: 16.3738, r: 5.0 }).unwrap();
        let s5 = analyze_cached(&c, &none, &cache).unwrap();
        assert!(!Arc::ptr_eq(&s4, &s5), "Zone");
        geo_set(&c, 41.9028, 12.4964, &serde_json::json!({"town": "Roma", "country": "Italia"})).unwrap();
        let s6 = analyze_cached(&c, &none, &cache).unwrap();
        assert!(!Arc::ptr_eq(&s5, &s6), "Ortsname");
        crate::db::setting_set(&c, "vacKm", &serde_json::json!(150)).unwrap();
        let s7 = analyze_cached(&c, &none, &cache).unwrap();
        assert!(!Arc::ptr_eq(&s6, &s7), "Einstellung");
        let persons: HashMap<i64, Vec<String>> = [(rome[2], vec!["Anna".to_string()])].into_iter().collect();
        let s8 = analyze_cached(&c, &persons, &cache).unwrap();
        assert!(!Arc::ptr_eq(&s7, &s8), "Person");
        add(&c, 20240305, t0 + 124 * day_ms + 99, 41.9028, 12.4964);
        let s9 = analyze_cached(&c, &persons, &cache).unwrap();
        assert!(!Arc::ptr_eq(&s8, &s9), "neues Foto");
        c.execute("UPDATE asset SET hidden=1 WHERE id=?", [rome[3]]).unwrap();
        let s10 = analyze_cached(&c, &persons, &cache).unwrap();
        assert!(!Arc::ptr_eq(&s9, &s10), "ausgeblendet");
        assert_eq!(keys(&s10), keys(&analyze(&c, &persons).unwrap()), "am Ende gleich wie ohne Zwischenspeicher");
        drop(c);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
