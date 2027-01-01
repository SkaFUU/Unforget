// Gesichter gruppieren – Uebertragung von cluster(), protos(), anomalies(), learn() aus Sort My Pictures (faces.js).
// Rechnet genauso: Vektoren als f32 gespeichert, Skalarprodukte in f64 (wie JavaScript mit Float32Array),
// gleiche Reihenfolgen und Gleichstands-Regeln. tests/ bzw. tools/compare-faces/golden.js prueft, dass das Ergebnis
// mit dem alten JavaScript identisch ist.
//
// Regeln (wie bisher):
// 1. Benannte Gesichter bilden feste Gruppen mit mehreren Vertretern je Halbjahr (+ gemerkte Personen).
// 2. Die uebrigen werden nach Qualitaet sortiert (gute, frontale zuerst) der aehnlichsten Gruppe zugeordnet oder bilden eine neue.
// 3. Zwei Runden Nachsortieren: jedes automatische Gesicht wandert zur jetzt aehnlichsten Gruppe.
// 4. Unbenannte Gruppen mit grosser Zeitluecke werden geteilt.
// 5. Unbenannte Gruppen, die einer bekannten Person aehneln, bekommen einen Namensvorschlag.
// Eine Person kommt auf einem Foto nur einmal vor.
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const MONTH: f64 = 30.44 * 864e5;
const SLICE: f64 = 6.0 * MONTH;
const STICK: f64 = 0.04;
const D: usize = 128;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CFace {
    pub id: i64,
    /// Foto (Asset)
    pub item: i64,
    /// Aufnahmezeit (ms)
    pub t: f64,
    pub d: Vec<f32>,
    pub q: Option<f64>,
}

/// Zuordnung eines Gesichts (frueher names[id]: 'Name' | '#none' | '#ignore' | '!Name')
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub enum Label {
    Person(String),
    None,
    Ignore,
    /// offen, aber sicher nicht diese Person(en)
    Not(Vec<String>),
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PrevGroup {
    pub name: Option<String>,
    /// (Gesicht, automatisch zugeordnet)
    pub faces: Vec<(i64, bool)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GFace {
    /// Index in Clustering::faces
    pub f: usize,
    pub auto: bool,
    pub sim: f64,
    /// Aehnlichkeit zur besten anderen bekannten Person, die es auf dem Foto sein koennte (−1 = keine)
    pub alt: f64,
    /// automatisch zugeordnet, aber nicht sicher: soll gefragt werden
    pub ask: bool,
}

impl GFace {
    /// Zuordnung ohne gerechnete Sicherheit (bestaetigt oder bis zum naechsten Lauf)
    pub fn plain(f: usize, auto: bool) -> GFace {
        GFace { f, auto, sim: f64::NAN, alt: -1.0, ask: false }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Group {
    pub id: String,
    pub name: Option<String>,
    pub faces: Vec<GFace>,
    pub photos: usize,
    pub suggest: Option<(String, f64)>,
    #[serde(skip)]
    p: Vec<Vec<f32>>,
    #[serde(skip)]
    c: Option<Vec<f32>>,
    #[serde(skip)]
    fixed: Vec<usize>,
}

/// 1.2.10: gespeicherte Einteilung (people.snap), Gesichter per Kennung
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Snap {
    pub groups: Vec<SGroup>,
    pub ignored_groups: Vec<Vec<i64>>,
    pub min_sim: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SGroup {
    id: String,
    name: Option<String>,
    /// (Gesicht, automatisch, Sicherheit)
    faces: Vec<(i64, bool, Option<f64>)>,
    suggest: Option<(String, f64)>,
    p: Vec<Vec<f32>>,
    c: Option<Vec<f32>>,
    fixed: Vec<i64>,
    /// unsichere automatische Zuordnungen (fehlt in Dateien aelterer Versionen: bis zum naechsten Lauf keine)
    #[serde(default)]
    ask: Vec<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Clustering {
    pub groups: Vec<Group>,
    pub unassigned: Vec<usize>,
    pub ignored_groups: Vec<Vec<usize>>,
    pub face_count: usize,
    pub ignored: usize,
    pub min_sim: f64,
    #[serde(skip)]
    pub faces: Vec<CFace>,
    #[serde(skip)]
    labels: HashMap<i64, Label>,
    #[serde(skip)]
    confirmed: HashMap<String, HashSet<i64>>,
    #[serde(skip)]
    present: HashMap<String, HashMap<i64, i64>>,
    #[serde(skip)]
    births: HashMap<String, f64>,
}

#[inline]
pub fn dot(a: &[f32], b: &[f32]) -> f64 {
    let mut s = 0f64;
    for i in 0..a.len().min(b.len()) {
        s += a[i] as f64 * b[i] as f64;
    }
    s
}

/// Einheitsvektor (wie unit() mit Float32Array: Division in f64, gespeichert als f32)
fn unit(v: &[f32]) -> Vec<f32> {
    let n = dot(v, v).sqrt();
    let n = if n == 0.0 { 1.0 } else { n };
    v.iter().map(|&x| (x as f64 / n) as f32).collect()
}

fn max_dot(d: &[f32], ps: &[Vec<f32>]) -> f64 {
    let mut m = -1f64;
    for c in ps {
        let v = dot(d, c);
        if v > m {
            m = v;
        }
    }
    m
}

/// Vertreter einer Person: bis zu K Teil-Mittelpunkte (k-means mit Kosinus). So bleiben verschiedene Ansichten
/// (Brille, Profil, Kind und spaeter erwachsen) erhalten, statt zu einem einzigen Mittelwert zu verschwimmen.
pub fn protos(vecs: &[&[f32]], kmax: usize) -> Vec<Vec<f32>> {
    let n = vecs.len();
    if n == 0 {
        return vec![];
    }
    let k = kmax.min(n.div_ceil(4));
    let mut cs: Vec<&[f32]> = vec![vecs[0]];
    let mut near: Vec<f64> = vecs.iter().map(|v| dot(v, cs[0])).collect();
    while cs.len() < k {
        // Start: moeglichst verschiedene Gesichter
        let mut mi = 0;
        for i in 1..n {
            if near[i] < near[mi] {
                mi = i;
            }
        }
        cs.push(vecs[mi]);
        for i in 0..n {
            near[i] = near[i].max(dot(vecs[i], vecs[mi]));
        }
    }
    let mut cents: Vec<Vec<f32>> = cs.iter().map(|c| c.to_vec()).collect();
    for _ in 0..4 {
        let mut sums = vec![vec![0f32; D]; cents.len()];
        let mut cnt = vec![0usize; cents.len()];
        for v in vecs {
            let (mut b, mut bs) = (0usize, -2f64);
            for (j, c) in cents.iter().enumerate() {
                let s = dot(v, c);
                if s > bs {
                    bs = s;
                    b = j;
                }
            }
            cnt[b] += 1;
            for i in 0..D {
                sums[b][i] = (sums[b][i] as f64 + v[i] as f64) as f32;
            }
        }
        // Einzelgaenger (verwackelt, halb verdeckt) nicht als eigenen Vertreter behalten
        let min = if n >= 8 { 2 } else { 1 };
        cents = sums.iter().zip(&cnt).filter(|(_, &c)| c >= min).map(|(s, _)| unit(s)).collect();
    }
    cents
}

/// Bis zu max moeglichst verschiedene Vektoren (fuer „Personen merken“)
pub fn diverse(vecs: Vec<Vec<f32>>, max: usize) -> Vec<Vec<f32>> {
    if vecs.len() <= max {
        return vecs;
    }
    let mut out = vec![vecs[0].clone()];
    let mut near: Vec<f64> = vecs.iter().map(|v| dot(v, &vecs[0])).collect();
    while out.len() < max {
        let mut mi = 0;
        for i in 1..vecs.len() {
            if near[i] < near[mi] {
                mi = i;
            }
        }
        out.push(vecs[mi].clone());
        for i in 0..vecs.len() {
            near[i] = near[i].max(dot(&vecs[i], &vecs[mi]));
        }
    }
    out
}

struct Slice {
    mid: f64,
    p: Vec<Vec<f32>>,
}

struct G {
    name: Option<String>,
    fixed: Vec<usize>,
    members: Vec<usize>,
    lib: Vec<Vec<f32>>,
    c: Option<Vec<f32>>,
    p: Vec<Vec<f32>>,
    has_p: bool,
    slices: Vec<Slice>,
    items: HashSet<i64>,
    alive: bool,
}

impl G {
    fn new(name: Option<String>) -> G {
        G { name, fixed: vec![], members: vec![], lib: vec![], c: None, p: vec![], has_p: false, slices: vec![], items: HashSet::new(), alive: true }
    }
}

pub struct Params<'a> {
    /// Abstand 1 − Kosinus (klein = streng), Standard 0.5
    pub threshold: f64,
    /// gemerkte Personen { Name: [Merkmale] }
    pub lib: Option<&'a [(String, Vec<Vec<f32>>)]>,
    /// Zeitfenster in Monaten (0 = aus)
    pub months: f64,
    /// letztes Ergebnis: offene Gesichter starten in ihrer bisherigen Gruppe
    pub prev: Option<&'a [PrevGroup]>,
    /// Geburtstage (ms) je Person (freiwillig): vorher nie diese Person; als Kind (< 14 Jahre) gilt das Zeitfenster streng
    pub births: Option<&'a HashMap<String, f64>>,
    /// Zeitfenster fuer Personen, die auf dem Foto kein Kind sind: ausserhalb des Fensters wird so viel von der
    /// Aehnlichkeit abgezogen (unendlich = wie frueher streng, 0 = gar kein Zeitfenster)
    pub soft: f64,
    /// unbenannte Gruppen an Zeitluecken teilen, die laenger sind als so viele Monate (0 = nie)
    pub split_months: f64,
    /// Gesichter einer Gruppe mit Vorschlag, deren Foto die Person schon hat, als eigene Gruppe zeigen (nur Rust)
    pub regroup: bool,
}

/// Kind auf dem Foto: juenger als 14 Jahre
pub const CHILD_MS: f64 = 14.0 * 365.25 * 864e5;
/// Abzug ausserhalb des Zeitfensters fuer Nicht-Kinder (gemessen mit tools/compare-faces/people-quality.js:
/// so viele automatische Zuordnungen mehr ohne einen Fehler mehr)
pub const SOFT: f64 = 0.15;

impl<'a> Params<'a> {
    /// wie das alte JavaScript (Sort My Pictures): Zeitfenster fuer alle streng, Teilen an Luecken > Zeitfenster,
    /// keine eigene Gruppe fuer blockierte Vorschlaege – nur fuer golden.js
    pub fn classic(threshold: f64, lib: Option<&'a [(String, Vec<Vec<f32>>)]>, months: f64, prev: Option<&'a [PrevGroup]>) -> Params<'a> {
        Params { threshold, lib, months, prev, births: None, soft: f64::INFINITY, split_months: months, regroup: false }
    }
}

/// Automatische Zuordnung so unsicher, dass gefragt wird: der Person selbst nicht aehnlich genug oder eine andere
/// bekannte Person passt fast gleich gut
pub fn unsure(sim: f64, alt: f64, min_sim: f64) -> bool {
    sim < min_sim + ASK_SIM || sim - alt < ASK_GAP
}
pub const ASK_SIM: f64 = 0.05;
pub const ASK_GAP: f64 = 0.1;
/// Unbenannte Gruppe ab so vielen Gesichtern, die im Schnitt so viel ueber der Schwelle zu einer Person passt: ohne
/// Rueckfrage zuordnen (gemessen 2026-12: Erwachsene 1322 von 1322 richtig, Kinder und grosse Altersspannen 497 von 498)
pub const WHOLE_FACES: usize = 3;
pub const WHOLE_SIM: f64 = 0.15;

fn q(f: &CFace) -> f64 {
    f.q.unwrap_or(1.0)
}

pub fn cluster(faces: Vec<CFace>, labels: HashMap<i64, Label>, prm: &Params) -> Clustering {
    // Gesichter ohne Merkmale (0.3.0: am Handy vom PC uebernommene benannte Gesichter) als Nullvektor – sie gehoeren
    // nur ueber ihren Namen zu einer Person und ziehen nichts an
    let all: Vec<CFace> = faces
        .into_iter()
        .map(|mut f| {
            if f.d.len() < D {
                f.d.resize(D, 0.0);
            }
            f
        })
        .collect();
    let min_sim = 1.0 - prm.threshold;
    let win = if prm.months > 0.0 { prm.months * MONTH } else { 0.0 };
    let mut groups: Vec<G> = Vec::new();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    let births: HashMap<String, f64> = prm.births.cloned().unwrap_or_default();
    let unborn = |f: &CFace, name: &str| births.get(name).map(|&b| f.t < b).unwrap_or(false);
    let forbidden = |f: &CFace, name: &str| matches!(labels.get(&f.id), Some(Label::Not(v)) if v.iter().any(|x| x == name)) || unborn(f, name);

    let centre = |g: &mut G, all: &[CFace]| {
        let mut sum = vec![0f32; D];
        for &fi in g.fixed.iter().chain(g.members.iter()) {
            let f = &all[fi];
            let w = q(f);
            for i in 0..D {
                sum[i] = (sum[i] as f64 + f.d[i] as f64 * w) as f32;
            }
        }
        for v in &g.lib {
            for i in 0..D {
                sum[i] = (sum[i] as f64 + v[i] as f64) as f32;
            }
        }
        g.c = Some(unit(&sum));
    };
    // Aehnlichkeit ohne Zeit (fuer Vorschlaege und Auffaelligkeiten)
    fn score(d: &[f32], g: &G) -> f64 {
        if g.has_p && !g.p.is_empty() {
            max_dot(d, &g.p)
        } else if let Some(c) = &g.c {
            dot(d, c)
        } else {
            -1.0
        }
    }
    // Aehnlichkeit fuer die automatische Zuordnung: benannte Personen nur ueber Vertreter aus derselben Zeit
    let fit = |f: &CFace, g: &G, check_item: bool| -> f64 {
        if check_item && g.items.contains(&f.item) {
            return -1.0;
        }
        let Some(name) = &g.name else {
            return g.c.as_ref().map(|c| dot(&f.d, c)).unwrap_or(-1.0);
        };
        if forbidden(f, name) {
            return -1.0;
        }
        if win == 0.0 || g.slices.is_empty() {
            return score(&f.d, g);
        }
        let mut m = -1f64;
        for s in &g.slices {
            if (s.mid - f.t).abs() <= win + SLICE / 2.0 {
                m = m.max(max_dot(&f.d, &s.p));
            }
        }
        // Kind auf dem Foto (Geburtstag bekannt): streng nur Vertreter aus derselben Zeit; sonst weich
        let child = births.get(name).map(|&b| f.t - b < CHILD_MS).unwrap_or(false);
        if child || prm.soft.is_infinite() {
            return m;
        }
        m.max(score(&f.d, g) - prm.soft)
    };
    let best = |f: &CFace, groups: &[G]| -> (Option<usize>, f64) {
        let (mut b, mut bs) = (None, min_sim);
        for (gi, g) in groups.iter().enumerate() {
            if !g.alive {
                continue;
            }
            let v = fit(f, g, true);
            if v > bs {
                bs = v;
                b = Some(gi);
            }
        }
        (b, bs)
    };
    let put = |g: &mut G, fi: usize, all: &[CFace]| {
        g.members.push(fi);
        g.items.insert(all[fi].item);
    };

    for (fi, f) in all.iter().enumerate() {
        if let Some(Label::Person(n)) = labels.get(&f.id) {
            let gi = *by_name.entry(n.clone()).or_insert_with(|| {
                groups.push(G::new(Some(n.clone())));
                groups.len() - 1
            });
            groups[gi].fixed.push(fi);
        }
    }
    for (n, vecs) in prm.lib.unwrap_or(&[]) {
        if vecs.is_empty() {
            continue;
        }
        let gi = *by_name.entry(n.clone()).or_insert_with(|| {
            groups.push(G::new(Some(n.clone())));
            groups.len() - 1
        });
        groups[gi].lib = vecs.clone();
    }
    for g in groups.iter_mut() {
        let good: Vec<usize> = g.fixed.iter().copied().filter(|&fi| q(&all[fi]) >= 0.3).collect();
        let use_: Vec<usize> = if good.len() >= 3 { good } else { g.fixed.clone() };
        let mut vs: Vec<&[f32]> = use_.iter().map(|&fi| all[fi].d.as_slice()).collect();
        vs.extend(g.lib.iter().map(|v| v.as_slice()));
        g.p = protos(&vs, 8);
        g.has_p = true;
        // Vertreter je Halbjahr; die Bibliothek (ohne Datum) zaehlt nur, wenn es hier noch nichts Bestaetigtes gibt
        let mut keys: Vec<i64> = Vec::new();
        let mut by_slice: HashMap<i64, Vec<&[f32]>> = HashMap::new();
        for &fi in &use_ {
            let k = (all[fi].t / SLICE).floor() as i64;
            if !by_slice.contains_key(&k) {
                keys.push(k);
            }
            by_slice.entry(k).or_default().push(all[fi].d.as_slice());
        }
        g.slices = keys.iter().map(|k| Slice { mid: (*k as f64 + 0.5) * SLICE, p: protos(&by_slice[k], 4) }).collect();
    }
    let reset_items = |groups: &mut [G], all: &[CFace]| {
        for g in groups.iter_mut() {
            g.items = g.fixed.iter().map(|&fi| all[fi].item).collect();
        }
    };
    reset_items(&mut groups, &all);
    for g in groups.iter_mut() {
        centre(g, &all);
    }
    let is_free = |f: &CFace| matches!(labels.get(&f.id), None | Some(Label::Not(_)));
    let mut free: Vec<usize> = (0..all.len()).filter(|&fi| is_free(&all[fi])).collect();
    free.sort_by(|&a, &b| q(&all[b]).partial_cmp(&q(&all[a])).unwrap_or(std::cmp::Ordering::Equal));

    // bisherige Gruppe jedes offenen Gesichts (benannte Person oder unbenannte Gruppe) als Startpunkt
    let mut home: HashMap<i64, usize> = HashMap::new();
    if let Some(prev) = prm.prev {
        let mut seeds: Vec<usize> = Vec::new();
        let index: HashMap<i64, usize> = if prm.regroup { all.iter().enumerate().map(|(i, f)| (f.id, i)).collect() } else { HashMap::new() };
        let named = groups.len();
        for pg in prev {
            // Passt eine unbenannte Gruppe inzwischen zu einer benannten Person, haelt sie ihre Gesichter nicht fest:
            // jedes wird neu verglichen (sonst bliebe nach ein paar benannten Beispielen der Rest unbenannt, A4.10).
            // Nur die offenen zaehlen: die eben benannten sind auf ihren Fotos schon vergeben
            if prm.regroup && pg.name.is_none() {
                let ms: Vec<usize> = pg.faces.iter().filter(|x| x.1).filter_map(|x| index.get(&x.0).copied()).filter(|&fi| is_free(&all[fi])).collect();
                let near = groups[..named].iter().any(|g| ms.iter().map(|&fi| fit(&all[fi], g, true)).sum::<f64>() > min_sim * ms.len() as f64);
                if near {
                    continue;
                }
            }
            let mut seed: Option<usize> = None;
            for &(fid, auto) in &pg.faces {
                if !auto {
                    continue;
                }
                if let Some(n) = &pg.name {
                    if let Some(&gi) = by_name.get(n) {
                        home.insert(fid, gi);
                    }
                    continue;
                }
                let gi = *seed.get_or_insert_with(|| {
                    groups.push(G::new(None));
                    seeds.push(groups.len() - 1);
                    groups.len() - 1
                });
                home.insert(fid, gi);
            }
        }
        for &fi in &free {
            if let Some(&gi) = home.get(&all[fi].id) {
                if groups[gi].name.is_none() && !groups[gi].items.contains(&all[fi].item) {
                    put(&mut groups[gi], fi, &all);
                }
            }
        }
        for gi in seeds {
            if !groups[gi].members.is_empty() {
                centre(&mut groups[gi], &all);
            }
        }
    }
    // Wechsel nur, wenn eine andere Gruppe deutlich besser passt
    let pick = |fi: usize, groups: &[G]| -> Option<usize> {
        let f = &all[fi];
        let (g, s) = best(f, groups);
        if let Some(&h) = home.get(&f.id) {
            if Some(h) != g && groups[h].alive {
                let hs = fit(f, &groups[h], true);
                if hs > min_sim && hs >= s - STICK {
                    return Some(h);
                }
            }
        }
        g
    };
    let drop_empty_unnamed = |groups: &mut [G]| {
        for g in groups.iter_mut() {
            if g.alive && g.name.is_none() && g.members.is_empty() {
                g.alive = false;
            }
        }
    };
    for &fi in &free {
        if let Some(&h) = home.get(&all[fi].id) {
            if groups[h].members.contains(&fi) {
                continue;
            }
        }
        let g = pick(fi, &groups);
        let t = match g {
            Some(gi) => gi,
            None => {
                groups.push(G::new(None));
                groups.len() - 1
            }
        };
        put(&mut groups[t], fi, &all);
        // Mittelpunkt anfangs laufend nachfuehren
        if g.is_none() || groups[t].members.len() + groups[t].fixed.len() <= 20 {
            centre(&mut groups[t], &all);
        }
    }
    drop_empty_unnamed(&mut groups);
    for _ in 0..2 {
        for g in groups.iter_mut().filter(|g| g.alive) {
            centre(g, &all);
        }
        for g in groups.iter_mut() {
            g.members.clear();
        }
        reset_items(&mut groups, &all);
        for &fi in &free {
            let g = pick(fi, &groups);
            let t = match g {
                Some(gi) => gi,
                None => {
                    groups.push(G::new(None));
                    groups.len() - 1
                }
            };
            put(&mut groups[t], fi, &all);
        }
        drop_empty_unnamed(&mut groups);
    }
    // gemerkte Personen, die hier nicht vorkommen, nicht anzeigen
    for g in groups.iter_mut() {
        if g.alive && g.fixed.is_empty() && g.members.is_empty() {
            g.alive = false;
        }
    }
    // unbenannte Gruppen an grossen Zeitluecken teilen (z. B. zwei Babys, Jahre auseinander)
    let gap = if prm.split_months > 0.0 { prm.split_months * MONTH } else { 0.0 };
    if gap > 0.0 {
        let split: Vec<usize> = (0..groups.len()).filter(|&gi| groups[gi].alive && groups[gi].name.is_none() && groups[gi].members.len() > 1).collect();
        for gi in split {
            let mut ms = groups[gi].members.clone();
            ms.sort_by(|&a, &b| all[a].t.partial_cmp(&all[b].t).unwrap_or(std::cmp::Ordering::Equal));
            let mut parts: Vec<Vec<usize>> = vec![vec![ms[0]]];
            for i in 1..ms.len() {
                if all[ms[i]].t - all[ms[i - 1]].t > gap {
                    parts.push(vec![]);
                }
                parts.last_mut().unwrap().push(ms[i]);
            }
            if parts.len() < 2 {
                continue;
            }
            let mut it = parts.into_iter();
            groups[gi].members = it.next().unwrap();
            for p in it {
                let mut n = G::new(None);
                n.members = p;
                groups.push(n);
            }
        }
    }
    for g in groups.iter_mut().filter(|g| g.alive) {
        centre(g, &all);
    }
    // zweitbeste Person je automatisch benanntem Gesicht (gleiche Zeitregel, ohne auf dem Foto bestaetigte Personen):
    // knapper Abstand = unsicher
    let mut alts: HashMap<usize, f64> = HashMap::new();
    let on_photo: Vec<HashSet<i64>> = groups.iter().map(|g| if g.name.is_some() { g.fixed.iter().map(|&fi| all[fi].item).collect() } else { HashSet::new() }).collect();
    for (gi, g) in groups.iter().enumerate().filter(|(_, g)| g.alive && g.name.is_some()) {
        for &fi in &g.members {
            let mut a = -1f64;
            for (oi, o) in groups.iter().enumerate() {
                if oi != gi && o.name.is_some() && !on_photo[oi].contains(&all[fi].item) {
                    a = a.max(fit(&all[fi], o, false));
                }
            }
            alts.insert(fi, a);
        }
    }
    // Sicherheit je Gesicht, sicherste zuerst
    let mut sims: HashMap<usize, f64> = HashMap::new();
    for g in groups.iter_mut().filter(|g| g.alive) {
        for &fi in &g.members {
            let s = if g.name.is_some() { fit(&all[fi], g, false).max(-1.0) } else { dot(&all[fi].d, g.c.as_ref().unwrap()) };
            sims.insert(fi, s);
        }
        g.members.sort_by(|a, b| sims[b].partial_cmp(&sims[a]).unwrap_or(std::cmp::Ordering::Equal));
    }

    let mut out: Vec<Group> = groups
        .iter()
        .filter(|g| g.alive)
        .map(|g| Group {
            id: String::new(),
            name: g.name.clone(),
            faces: g
                .fixed
                .iter()
                .map(|&fi| GFace::plain(fi, false))
                .chain(g.members.iter().map(|&fi| {
                    let (sim, alt) = (sims[&fi], alts.get(&fi).copied().unwrap_or(-1.0));
                    GFace { f: fi, auto: true, sim, alt, ask: g.name.is_some() && unsure(sim, alt, min_sim) }
                }))
                .collect(),
            photos: 0,
            suggest: None,
            p: if g.has_p { g.p.clone() } else { vec![] },
            c: g.c.clone(),
            fixed: g.fixed.clone(),
        })
        .collect();

    let mut res = Clustering {
        groups: vec![],
        unassigned: vec![],
        ignored_groups: vec![],
        face_count: all.len(),
        ignored: 0,
        min_sim,
        faces: vec![],
        labels: HashMap::new(),
        confirmed: HashMap::new(),
        present: HashMap::new(),
        births: births.clone(),
    };
    // Fotos, auf denen eine Person bestaetigt ist / ueberhaupt vorkommt
    for g in &out {
        if let Some(n) = &g.name {
            res.confirmed.insert(n.clone(), g.fixed.iter().map(|&fi| all[fi].item).collect());
            res.present.insert(n.clone(), g.faces.iter().map(|x| (all[x.f].item, all[x.f].id)).collect());
        }
    }
    res.faces = all;
    res.labels = labels;
    // Namensvorschlag: im Schnitt aehnlichste bekannte Person (ohne Zeitfenster), etwas lockerer als die Zuordnung
    let known: Vec<usize> = (0..out.len()).filter(|&i| out[i].name.is_some() && !out[i].p.is_empty()).collect();
    let mut sugg: Vec<(usize, (String, f64))> = Vec::new();
    for (gi, g) in out.iter().enumerate() {
        if g.name.is_some() || known.is_empty() {
            continue;
        }
        let members: Vec<usize> = g.faces.iter().filter(|x| x.auto).map(|x| x.f).collect();
        let (mut bn, mut bs) = (None, min_sim - 0.1);
        for &k in &known {
            let kn = out[k].name.as_ref().unwrap();
            let ok: Vec<usize> = members.iter().copied().filter(|&fi| !res.taken(kn, fi)).collect();
            if ok.len() * 2 <= members.len() {
                continue;
            }
            let mut s = 0f64;
            for &fi in &ok {
                s += res.score_group(&res.faces[fi].d, &out[k]);
            }
            s /= ok.len() as f64;
            if s > bs {
                bs = s;
                bn = Some(kn.clone());
            }
        }
        if let Some(n) = bn {
            sugg.push((gi, (n, bs)));
        }
    }
    for (gi, (n, s)) in sugg {
        // Passt die ganze Gruppe deutlich, gehoert sie zur Person, auch wenn ihre Fotos Jahre von den benannten entfernt
        // sind. Kinder mit Geburtstag nicht (strenges Zeitfenster), Gesichter auf Fotos mit der Person auch nicht.
        if prm.regroup && s >= min_sim + WHOLE_SIM && out[gi].faces.len() >= WHOLE_FACES {
            let child = |f: &CFace| births.get(&n).is_some_and(|&b| f.t - b < CHILD_MS);
            let (go, stay): (Vec<GFace>, Vec<GFace>) = std::mem::take(&mut out[gi].faces).into_iter().partition(|x| x.auto && !res.taken(&n, x.f) && !child(&res.faces[x.f]));
            out[gi].faces = stay;
            let ti = known.iter().copied().find(|&k| out[k].name.as_deref() == Some(n.as_str())).unwrap();
            for x in go {
                let d = &res.faces[x.f].d;
                let sim = res.score_group(d, &out[ti]);
                let alt = known.iter().filter(|&&k| k != ti && !res.taken(out[k].name.as_ref().unwrap(), x.f)).map(|&k| res.score_group(d, &out[k])).fold(-1.0, f64::max);
                res.present.entry(n.clone()).or_default().insert(res.faces[x.f].item, res.faces[x.f].id);
                // Gefragt wird nur, wenn dieses eine Gesicht einer anderen Person aehnlicher ist
                out[ti].faces.push(GFace { sim, alt, ask: alt > sim, ..x });
            }
        }
        if !out[gi].faces.is_empty() {
            out[gi].suggest = Some((n, s));
        }
    }
    // Gesichter einer Gruppe mit Vorschlag, auf deren Foto die vorgeschlagene Person schon ist: eigene Gruppe mit der
    // zweitbesten (dort noch freien) Person als Vorschlag – statt „Nico?“ fuer eine Gruppe, in der Paul steckt.
    // Nur die Aufteilung der Ansicht aendert sich, nicht die Erkennung.
    let mut extra: Vec<Group> = Vec::new();
    for gi in (0..out.len()).filter(|_| prm.regroup) {
        let Some((sn, _)) = out[gi].suggest.clone() else { continue };
        if out[gi].name.is_some() {
            continue;
        }
        let mut keep = Vec::new();
        let mut by: Vec<(String, Vec<GFace>, f64)> = Vec::new();
        for x in out[gi].faces.clone() {
            if !res.taken(&sn, x.f) {
                keep.push(x);
                continue;
            }
            let (mut b, mut bs) = (None, min_sim - 0.12);
            for &k in &known {
                let kn = out[k].name.as_ref().unwrap();
                if *kn == sn || res.taken(kn, x.f) {
                    continue;
                }
                let s = res.score_group(&res.faces[x.f].d, &out[k]);
                if s > bs {
                    bs = s;
                    b = Some(kn.clone());
                }
            }
            match b {
                Some(n) => match by.iter_mut().find(|e| e.0 == n) {
                    Some(e) => {
                        e.1.push(x);
                        e.2 += bs;
                    }
                    None => by.push((n, vec![x], bs)),
                },
                // keine andere Person passt: eigene Gruppe ohne Vorschlag (vermutlich jemand noch Unbenanntes)
                None => match by.iter_mut().find(|e| e.0.is_empty()) {
                    Some(e) => e.1.push(x),
                    None => by.push((String::new(), vec![x], 0.0)),
                },
            }
        }
        if by.is_empty() {
            continue;
        }
        out[gi].faces = keep;
        for (n, faces, sum) in by {
            let mut c = vec![0f32; D];
            for x in &faces {
                for (i, v) in res.faces[x.f].d.iter().enumerate() {
                    c[i] += *v;
                }
            }
            let suggest = if n.is_empty() { None } else { Some((n, sum / faces.len() as f64)) };
            extra.push(Group { id: String::new(), name: None, faces, photos: 0, suggest, p: vec![], c: Some(unit(&c)), fixed: vec![] });
        }
    }
    out.extend(extra);
    out.retain(|g| g.name.is_some() || !g.faces.is_empty());
    // benannte zuerst, dann nach Groesse (stabil)
    out.sort_by(|a, b| (b.name.is_some() as i32).cmp(&(a.name.is_some() as i32)).then(b.faces.len().cmp(&a.faces.len())));
    for (i, g) in out.iter_mut().enumerate() {
        g.id = match &g.name {
            Some(n) => format!("n:{n}"),
            None => format!("c{i}"),
        };
        g.photos = g.faces.iter().map(|x| res.faces[x.f].item).collect::<HashSet<_>>().len();
    }
    res.groups = out;
    res.unassigned = (0..res.faces.len()).filter(|&fi| res.labels.get(&res.faces[fi].id) == Some(&Label::None)).collect();
    // Ignorierte (fremd / kein Gesicht) nach Aehnlichkeit grob gruppiert, damit sich daraus spaeter Personen machen lassen
    let mut ig: Vec<usize> = (0..res.faces.len()).filter(|&fi| res.labels.get(&res.faces[fi].id) == Some(&Label::Ignore)).collect();
    res.ignored = ig.len();
    ig.sort_by(|&a, &b| q(&res.faces[b]).partial_cmp(&q(&res.faces[a])).unwrap_or(std::cmp::Ordering::Equal));
    let mut igs: Vec<(Vec<usize>, Vec<f32>, Vec<f32>)> = Vec::new();
    for fi in ig {
        let d = &res.faces[fi].d;
        let (mut bg, mut bs) = (None, min_sim);
        for (gi, g) in igs.iter().enumerate() {
            let v = dot(d, &g.2);
            if v > bs {
                bs = v;
                bg = Some(gi);
            }
        }
        let gi = bg.unwrap_or_else(|| {
            igs.push((vec![], vec![0f32; D], vec![]));
            igs.len() - 1
        });
        let g = &mut igs[gi];
        g.0.push(fi);
        for i in 0..D {
            g.1[i] = (g.1[i] as f64 + d[i] as f64) as f32;
        }
        g.2 = unit(&g.1);
    }
    igs.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
    res.ignored_groups = igs.into_iter().map(|g| g.0).collect();
    res
}

/// Auffaelligkeit unter den bestaetigten Gesichtern (fuer „Erneut pruefen“)
#[derive(Debug, Clone, Serialize)]
pub enum Anomaly {
    /// dieselbe Person zweimal auf einem Foto
    Twice { f: usize, name: String, others: Vec<usize> },
    /// passt deutlich besser zu einer anderen Person
    Better { f: usize, name: String, alt: String, own: f64, alt_sim: f64 },
}

impl Clustering {
    fn score_group(&self, d: &[f32], g: &Group) -> f64 {
        if !g.p.is_empty() {
            max_dot(d, &g.p)
        } else if let Some(c) = &g.c {
            dot(d, c)
        } else {
            -1.0
        }
    }
    /// sicher nicht diese Person (abgewaehlt) oder vor ihrer Geburt aufgenommen
    fn forbidden(&self, fi: usize, name: &str) -> bool {
        matches!(self.labels.get(&self.faces[fi].id), Some(Label::Not(v)) if v.iter().any(|x| x == name))
            || self.births.get(name).map(|&b| self.faces[fi].t < b).unwrap_or(false)
    }
    /// Person ist auf dem Foto des Gesichts bestaetigt oder sicher nicht diese Person
    pub fn blocked(&self, name: &str, fi: usize) -> bool {
        self.confirmed.get(name).map(|s| s.contains(&self.faces[fi].item)).unwrap_or(false) || self.forbidden(fi, name)
    }
    /// Person ist auf dem Foto schon vorhanden (bestaetigt oder automatisch an einem anderen Gesicht)
    pub fn taken(&self, name: &str, fi: usize) -> bool {
        let f = &self.faces[fi];
        self.blocked(name, fi) || self.present.get(name).and_then(|m| m.get(&f.item)).map(|&id| id != f.id).unwrap_or(false)
    }
    fn known(&self) -> impl Iterator<Item = &Group> {
        self.groups.iter().filter(|g| g.name.is_some() && !g.p.is_empty())
    }
    /// bekannte Personen (benannt, mit Vertretern)
    pub fn known_names(&self) -> Vec<String> {
        self.known().map(|g| g.name.clone().unwrap()).collect()
    }
    pub fn label(&self, fi: usize) -> Option<&Label> {
        self.labels.get(&self.faces[fi].id)
    }
    /// Gesicht, das die Gruppe am besten zeigt: am naechsten am Mittelpunkt, bevorzugt gute (q ≥ 0.5)
    pub fn rep(&self, g: &Group, fis: &[usize]) -> Option<usize> {
        let c = g.c.as_ref()?;
        let good: Vec<usize> = fis.iter().copied().filter(|&fi| q(&self.faces[fi]) >= 0.5).collect();
        let from = if good.is_empty() { fis } else { &good };
        let mut b = *from.first()?;
        for &fi in from {
            if dot(&self.faces[fi].d, c) > dot(&self.faces[b].d, c) {
                b = fi;
            }
        }
        Some(b)
    }
    /// 1.2.8: Zuordnungen sofort in dieser Einteilung zeigen, bis der nächste Lauf (im Hintergrund) sie sauber
    /// einrechnet. Nur Verschieben, kein Rechnen: Person → in ihre Gruppe, Ignorieren → raus, „nicht X“ → offen.
    pub fn apply(&mut self, changes: &[(usize, Option<Label>)]) {
        for (fi, l) in changes {
            let fi = *fi;
            let id = self.faces[fi].id;
            match l {
                Some(l) => self.labels.insert(id, l.clone()),
                None => self.labels.remove(&id),
            };
            let cur = self.groups.iter().position(|g| g.faces.iter().any(|x| x.f == fi));
            let cur_name = cur.and_then(|gi| self.groups[gi].name.clone());
            let in_un = self.unassigned.contains(&fi);
            let take = |s: &mut Self| {
                if let Some(gi) = cur {
                    s.groups[gi].faces.retain(|x| x.f != fi);
                }
                s.unassigned.retain(|&x| x != fi);
                for ig in s.ignored_groups.iter_mut() {
                    ig.retain(|&x| x != fi);
                }
            };
            match l {
                Some(Label::Person(n)) => {
                    if cur_name.as_deref() == Some(n.as_str()) {
                        if let Some(x) = self.groups[cur.unwrap()].faces.iter_mut().find(|x| x.f == fi) {
                            x.auto = false;
                            x.ask = false;
                        }
                        continue;
                    }
                    if cur.is_none() && !in_un {
                        self.ignored = self.ignored.saturating_sub(1);
                    }
                    take(self);
                    let gi = match self.groups.iter().position(|g| g.name.as_deref() == Some(n.as_str())) {
                        Some(gi) => gi,
                        None => {
                            self.groups.push(Group { id: format!("n:{n}"), name: Some(n.clone()), faces: vec![], photos: 0, suggest: None, p: vec![], c: None, fixed: vec![] });
                            self.groups.len() - 1
                        }
                    };
                    self.groups[gi].faces.push(GFace::plain(fi, false));
                }
                Some(Label::Ignore) => {
                    if cur.is_some() || in_un {
                        take(self);
                        self.ignored += 1;
                    }
                }
                Some(Label::Not(v)) => {
                    if cur_name.as_ref().map(|n| v.contains(n)).unwrap_or(false) {
                        take(self);
                        self.unassigned.push(fi);
                    }
                }
                None => match cur {
                    // Name zurückgenommen: bis zum Lauf als offen zeigen
                    Some(_) if cur_name.is_some() => {
                        take(self);
                        self.unassigned.push(fi);
                    }
                    Some(gi) => {
                        if let Some(x) = self.groups[gi].faces.iter_mut().find(|x| x.f == fi) {
                            x.auto = true;
                        }
                    }
                    None if !in_un => {
                        // war ignoriert
                        take(self);
                        self.ignored = self.ignored.saturating_sub(1);
                        self.unassigned.push(fi);
                    }
                    None => {}
                },
                Some(Label::None) => {
                    if !in_un {
                        if cur.is_none() {
                            self.ignored = self.ignored.saturating_sub(1);
                        }
                        take(self);
                        self.unassigned.push(fi);
                    }
                }
            }
        }
        self.tidy();
    }

    /// 1.2.8 Rückgängig: die gemerkte Einteilung von davor sofort zeigen (Gruppen, Namen, Kennungen); Gesichter, die
    /// dort fehlen, nach ihrem Label offen bzw. ignoriert. labels: die zurückgeschriebenen Zuordnungen
    pub fn restore(&mut self, prev: &[PrevGroup], ids: &HashMap<i64, String>, labels: &[(usize, Option<Label>)]) {
        for (fi, l) in labels {
            let id = self.faces[*fi].id;
            match l {
                Some(l) => self.labels.insert(id, l.clone()),
                None => self.labels.remove(&id),
            };
        }
        let idx: HashMap<i64, usize> = self.faces.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
        let mut old: HashMap<String, Group> = self.groups.drain(..).map(|g| (g.id.clone(), g)).collect();
        let mut placed = HashSet::new();
        for pg in prev {
            let faces: Vec<GFace> = pg.faces.iter().filter_map(|(id, auto)| idx.get(id).map(|&f| GFace::plain(f, *auto))).collect();
            if faces.is_empty() && pg.name.is_none() {
                continue;
            }
            let id = match &pg.name {
                Some(n) => format!("n:{n}"),
                None => pg.faces.iter().find_map(|(f, _)| ids.get(f).cloned()).unwrap_or_else(|| format!("u:{}", pg.faces.iter().map(|x| x.0).min().unwrap_or(0))),
            };
            placed.extend(faces.iter().map(|x| x.f));
            // Vertreter/Vorschlag der bisherigen Gruppe mitnehmen (gleiche Kennung), sonst leer bis zum Lauf
            let g = match old.remove(&id) {
                Some(mut g) => {
                    g.name = pg.name.clone();
                    g.faces = faces;
                    g
                }
                None => Group { id, name: pg.name.clone(), faces, photos: 0, suggest: None, p: vec![], c: None, fixed: vec![] },
            };
            self.groups.push(g);
        }
        let ig = |s: &Self, fi: usize| s.labels.get(&s.faces[fi].id) == Some(&Label::Ignore);
        self.unassigned = (0..self.faces.len()).filter(|&fi| !placed.contains(&fi) && !ig(self, fi)).collect();
        self.ignored = (0..self.faces.len()).filter(|&fi| ig(self, fi)).count();
        let keep: Vec<Vec<usize>> = self.ignored_groups.iter().map(|g| g.iter().copied().filter(|&fi| ig(self, fi)).collect()).collect();
        self.ignored_groups = keep.into_iter().filter(|g: &Vec<usize>| !g.is_empty()).collect();
        self.tidy();
    }

    /// 1.2.9: Person sofort umbenennen (Gruppen, Zuordnungen, Nachschlagetabellen); gibt es new schon, sofort
    /// zusammen zeigen. Der nächste Lauf rechnet es sauber ein.
    pub fn rename(&mut self, old: &str, new: &str) {
        for g in self.groups.iter_mut() {
            if g.name.as_deref() == Some(old) {
                g.name = Some(new.to_string());
                g.id = format!("n:{new}");
            }
        }
        for l in self.labels.values_mut() {
            match l {
                Label::Person(n) if n == old => *n = new.to_string(),
                Label::Not(v) => {
                    for n in v.iter_mut().filter(|n| n.as_str() == old) {
                        *n = new.to_string();
                    }
                    v.sort();
                    v.dedup();
                }
                _ => {}
            }
        }
        if let Some(s) = self.confirmed.remove(old) {
            self.confirmed.entry(new.to_string()).or_default().extend(s);
        }
        if let Some(s) = self.present.remove(old) {
            self.present.entry(new.to_string()).or_default().extend(s);
        }
        if let Some(b) = self.births.remove(old) {
            self.births.entry(new.to_string()).or_insert(b);
        }
        self.tidy();
    }

    /// 1.2.8: nach sofortigen Änderungen – gleichnamige Gruppen zusammen, leere weg, Fotos neu zählen
    pub fn tidy(&mut self) {
        let mut i = 0;
        while i < self.groups.len() {
            if let Some(n) = self.groups[i].name.clone() {
                if let Some(j) = self.groups[..i].iter().position(|g| g.name.as_deref() == Some(n.as_str())) {
                    let g = self.groups.remove(i);
                    self.groups[j].faces.extend(g.faces);
                    continue;
                }
            }
            i += 1;
        }
        // wie cluster(): benannte Personen bleiben auch ohne Gesichter
        self.groups.retain(|g| g.name.is_some() || !g.faces.is_empty());
        for g in self.groups.iter_mut() {
            g.photos = g.faces.iter().map(|x| self.faces[x.f].item).collect::<HashSet<_>>().len();
        }
    }

    /// 1.2.10: leere Einteilung (Platzhalter, bis die gespeicherte geladen oder die erste gerechnet ist)
    pub fn empty() -> Clustering {
        Clustering {
            groups: vec![],
            unassigned: vec![],
            ignored_groups: vec![],
            face_count: 0,
            ignored: 0,
            min_sim: 0.5,
            faces: vec![],
            labels: HashMap::new(),
            confirmed: HashMap::new(),
            present: HashMap::new(),
            births: HashMap::new(),
        }
    }

    /// 1.2.10: Einteilung zum Speichern (Gesichter per Kennung, ohne Merkmale – die stehen in der Datenbank)
    pub fn to_snap(&self) -> Snap {
        let id = |fi: usize| self.faces[fi].id;
        Snap {
            groups: self
                .groups
                .iter()
                .map(|g| SGroup {
                    id: g.id.clone(),
                    name: g.name.clone(),
                    faces: g.faces.iter().map(|x| (id(x.f), x.auto, if x.sim.is_finite() { Some(x.sim) } else { None })).collect(),
                    suggest: g.suggest.clone(),
                    p: g.p.clone(),
                    c: g.c.clone(),
                    fixed: g.fixed.iter().map(|&fi| id(fi)).collect(),
                    ask: g.faces.iter().filter(|x| x.ask).map(|x| id(x.f)).collect(),
                })
                .collect(),
            ignored_groups: self.ignored_groups.iter().map(|g| g.iter().map(|&fi| id(fi)).collect()).collect(),
            min_sim: self.min_sim,
        }
    }

    /// 1.2.10: gespeicherte Einteilung mit den aktuellen Gesichtern und Zuordnungen wieder aufbauen (ohne Rechnen).
    /// Gesichter, die es nicht mehr gibt, fallen weg; neue bleiben bis zum nächsten Lauf außen vor.
    pub fn from_snap(s: Snap, faces: Vec<CFace>, labels: HashMap<i64, Label>, births: HashMap<String, f64>) -> Clustering {
        let all: Vec<CFace> = faces
            .into_iter()
            .map(|mut f| {
                if f.d.len() < D {
                    f.d.resize(D, 0.0);
                }
                f
            })
            .collect();
        let idx: HashMap<i64, usize> = all.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
        let mut res = Clustering::empty();
        res.min_sim = s.min_sim;
        res.groups = s
            .groups
            .into_iter()
            .map(|g| {
                let ask: HashSet<i64> = g.ask.iter().copied().collect();
                Group {
                    id: g.id,
                    name: g.name,
                    faces: g
                        .faces
                        .iter()
                        .filter_map(|&(id, auto, sim)| idx.get(&id).map(|&f| GFace { sim: sim.unwrap_or(f64::NAN), ask: ask.contains(&id), ..GFace::plain(f, auto) }))
                        .collect(),
                    photos: 0,
                    suggest: g.suggest,
                    p: g.p,
                    c: g.c,
                    fixed: g.fixed.iter().filter_map(|id| idx.get(id).copied()).collect(),
                }
            })
            .filter(|g| g.name.is_some() || !g.faces.is_empty())
            .collect();
        for g in &res.groups {
            if let Some(n) = &g.name {
                res.confirmed.insert(n.clone(), g.fixed.iter().map(|&fi| all[fi].item).collect());
                res.present.insert(n.clone(), g.faces.iter().map(|x| (all[x.f].item, all[x.f].id)).collect());
            }
        }
        let ig = |fi: usize| labels.get(&all[fi].id) == Some(&Label::Ignore);
        res.unassigned = (0..all.len()).filter(|&fi| labels.get(&all[fi].id) == Some(&Label::None)).collect();
        res.ignored = (0..all.len()).filter(|&fi| ig(fi)).count();
        res.ignored_groups = s
            .ignored_groups
            .iter()
            .map(|g| g.iter().filter_map(|id| idx.get(id).copied()).filter(|&fi| ig(fi)).collect::<Vec<usize>>())
            .filter(|g| !g.is_empty())
            .collect();
        res.face_count = all.len();
        res.faces = all;
        res.labels = labels;
        res.births = births;
        res.tidy();
        res
    }

    /// A4.18 (Handy): Gesichter, die der PC automatisch zugeordnet hat, gingen als benannt in den Lauf – hier wieder als
    /// automatisch kennzeichnen, mit ihrer eigenen Zuordnung (None = keine)
    pub fn mark_auto(&mut self, own: Vec<(i64, Option<Label>)>) {
        let ids: HashSet<i64> = own.iter().map(|x| x.0).collect();
        for g in self.groups.iter_mut() {
            for x in g.faces.iter_mut().filter(|x| ids.contains(&self.faces[x.f].id)) {
                x.auto = true;
            }
        }
        for (id, l) in own {
            match l {
                Some(l) => self.labels.insert(id, l),
                None => self.labels.remove(&id),
            };
        }
    }

    /// Letztes Ergebnis als Startpunkt fuer die naechste Rechnung (offene Gesichter bleiben in ihrer Gruppe)
    pub fn prev(&self) -> Vec<PrevGroup> {
        self.groups.iter().map(|g| PrevGroup { name: g.name.clone(), faces: g.faces.iter().map(|x| (self.faces[x.f].id, x.auto)).collect() }).collect()
    }
    /// Aehnlichkeit eines Gesichts zu einer Person (ohne Zeitfenster)
    pub fn score(&self, fi: usize, name: &str) -> f64 {
        self.groups.iter().find(|g| g.name.as_deref() == Some(name)).map(|g| self.score_group(&self.faces[fi].d, g)).unwrap_or(-1.0)
    }
    /// zweitbeste Person fuer ein Gesicht, wenn name auf dem Foto schon vorkommt (nur wenn sie dort noch frei ist)
    pub fn alt_for(&self, name: &str, fi: usize) -> Option<String> {
        let (mut b, mut bs) = (None, self.min_sim - 0.12);
        for k in self.known() {
            let kn = k.name.as_deref().unwrap();
            if kn == name || self.taken(kn, fi) {
                continue;
            }
            let s = self.score_group(&self.faces[fi].d, k);
            if s > bs {
                bs = s;
                b = Some(kn.to_string());
            }
        }
        b
    }
    /// Aenderungen, wenn Gesichter der Person name gegeben werden. Ist sie auf dem Foto schon, bekommt das Gesicht
    /// die zweitbeste Person; gibt es keine: bestaetigt = sicher nicht sie, sonst offen lassen.
    /// skip: abgewaehlte Gesichter (sicher nicht diese Person)
    pub fn assign_to(&self, fis: &[usize], name: &Label, skip: &HashSet<usize>) -> Vec<(usize, Label)> {
        let mut ch = Vec::new();
        let real = match name {
            Label::Person(n) => Some(n.as_str()),
            _ => None,
        };
        for &fi in fis {
            if skip.contains(&fi) {
                if let Some(n) = real {
                    ch.push((fi, Label::Not(vec![n.to_string()])));
                }
                continue;
            }
            let Some(n) = real else {
                ch.push((fi, name.clone()));
                continue;
            };
            if !self.taken(n, fi) {
                ch.push((fi, name.clone()));
                continue;
            }
            if let Some(a) = self.alt_for(n, fi) {
                ch.push((fi, Label::Person(a)));
            } else if self.blocked(n, fi) {
                ch.push((fi, Label::Not(vec![n.to_string()])));
            }
        }
        ch
    }

    /// Personen je Foto (nur benannte Gruppen)
    pub fn by_item(&self) -> HashMap<i64, Vec<String>> {
        let mut m: HashMap<i64, Vec<String>> = HashMap::new();
        for g in &self.groups {
            if let Some(n) = &g.name {
                for x in &g.faces {
                    let v = m.entry(self.faces[x.f].item).or_default();
                    if !v.contains(n) {
                        v.push(n.clone());
                    }
                }
            }
        }
        m
    }

    /// Auffaelligkeiten unter den bestaetigten Gesichtern
    pub fn anomalies(&self) -> Vec<Anomaly> {
        let mut out = Vec::new();
        let named: Vec<&Group> = self.known().collect();
        for g in &named {
            let name = g.name.clone().unwrap();
            let fixed: Vec<usize> = g.faces.iter().filter(|x| !x.auto).map(|x| x.f).collect();
            let mut by_item: Vec<(i64, Vec<usize>)> = Vec::new();
            for &fi in &fixed {
                let it = self.faces[fi].item;
                match by_item.iter_mut().find(|(i, _)| *i == it) {
                    Some((_, v)) => v.push(fi),
                    None => by_item.push((it, vec![fi])),
                }
            }
            for (_, fs) in &by_item {
                if fs.len() > 1 {
                    for &fi in fs {
                        out.push(Anomaly::Twice { f: fi, name: name.clone(), others: fs.iter().copied().filter(|&x| x != fi).collect() });
                    }
                }
            }
            if fixed.len() < 3 {
                continue;
            }
            let sample: Vec<usize> = if fixed.len() > 300 {
                let step = fixed.len().div_ceil(300);
                fixed.iter().copied().enumerate().filter(|(i, _)| i % step == 0).map(|(_, f)| f).collect()
            } else {
                fixed.clone()
            };
            for &fi in &fixed {
                // naechstes anderes bestaetigtes Gesicht derselben Person
                let mut own = -1f64;
                for &x in &sample {
                    if x != fi {
                        own = own.max(dot(&self.faces[fi].d, &self.faces[x].d));
                    }
                }
                let (mut alt, mut as_) = (None, self.min_sim.max(own + 0.06));
                for o in &named {
                    let on = o.name.as_deref().unwrap();
                    if on == name || self.blocked(on, fi) {
                        continue;
                    }
                    let s = self.score_group(&self.faces[fi].d, o);
                    if s > as_ {
                        as_ = s;
                        alt = Some(on.to_string());
                    }
                }
                if let Some(a) = alt {
                    out.push(Anomaly::Better { f: fi, name: name.clone(), alt: a, own, alt_sim: as_ });
                }
            }
        }
        out
    }

    /// Bestaetigte Gesichter (Qualitaet ≥ 0.3) der benannten Personen fuer „Personen merken“, je Person bis zu max verschiedene
    pub fn learn(&self, lib: &mut HashMap<String, Vec<Vec<f32>>>, max: usize) -> Vec<(String, usize)> {
        let mut out = Vec::new();
        for g in &self.groups {
            let Some(n) = &g.name else { continue };
            let mine: Vec<Vec<f32>> = g.faces.iter().filter(|x| !x.auto && q(&self.faces[x.f]) >= 0.3).map(|x| self.faces[x.f].d.clone()).collect();
            if mine.is_empty() {
                continue;
            }
            let mut all = mine;
            all.extend(lib.remove(n).unwrap_or_default());
            let d = diverse(all, max);
            out.push((n.clone(), d.len()));
            lib.insert(n.clone(), d);
        }
        out
    }
}
