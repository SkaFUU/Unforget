// Ordnen: Fotos nach Mustern in eine Ordnerstruktur bringen – kopieren, verschieben oder in der Bibliothek
// umsortieren – und Export (Kopien, auf Wunsch verkleinert). Regeln wie in Sort My Pictures (plan.js, transfer.js):
// Monatsordner, Ereignisordner (Urlaub, Ausflug …), Sonderordner nach Dateinamen, Personenordner.
// Sicherheit: siehe fsops.rs. Verschieben/Umsortieren/Kopieren wird im Journal festgehalten und laesst sich zuruecknehmen.
use crate::albums;
use crate::analyze;
use crate::db;
use crate::fsops::{self, NoTrash, Removed};
use crate::library::abs_path;
use anyhow::{anyhow, bail, Result};
use chrono::{Datelike, Local, TimeZone, Timelike};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

// ---------- Einstellungen ----------
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Cfg {
    /// copy | move | inplace
    pub mode: String,
    pub target: String,
    pub month: bool,
    pub month_tpl: String,
    /// leer = Originalname behalten
    pub file_tpl: String,
    pub events: bool,
    pub event_tpl: String,
    pub persons: bool,
    pub person_tpl: String,
    /// „Muster => Ordner“ je Zeile
    pub rules: String,
    pub rules_tpl: String,
    pub rules_excl: bool,
    pub lower_ext: bool,
    pub photo_word: String,
    pub video_word: String,
    /// Monatsnamen: de-AT | de-DE | en
    pub months: String,
    pub vac_folder: String,
    pub trip_folder: String,
    pub work_folder: String,
    /// Sprache fuer Protokoll und Duplikate-Ordner: de | en
    pub lang: String,
    /// photos | documents
    pub area: String,
    /// Dokumente: Ordner (leer = beim Umsortieren im selben Ordner bleiben, sonst oberste Ebene) und Dateiname
    pub doc_dir_tpl: String,
    pub doc_file_tpl: String,
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg {
            mode: "copy".into(),
            target: String::new(),
            month: true,
            month_tpl: "{YYYY}/{MM}_{MMMM}".into(),
            file_tpl: "{DD}_{hh}-{mm}-{ss}".into(),
            events: true,
            event_tpl: "{YYYY}/{KAT}/{MM}_{MMMM}_{ORT}".into(),
            persons: false,
            person_tpl: "Personen/{PERSON}/{YYYY}/{MM}_{MMMM}".into(),
            rules: "Screenshot => Screenshots\n-WA0 => WhatsApp".into(),
            rules_tpl: "{YYYY}/{REGEL}".into(),
            rules_excl: true,
            lower_ext: true,
            photo_word: "Fotos".into(),
            video_word: "Videos".into(),
            months: "de-AT".into(),
            vac_folder: "Urlaube".into(),
            trip_folder: "Ausflüge".into(),
            work_folder: "Dienstreisen".into(),
            lang: "de".into(),
            area: "photos".into(),
            doc_dir_tpl: "{YYYY}/{ARTEN}".into(),
            doc_file_tpl: "{YYYY}-{MM}-{DD} {ART} {ABSENDER}".into(),
        }
    }
}

/// Name einer Dokument-Art fuer Ordner und Dateinamen (Einzahl, Mehrzahl); ohne Art: „Dokument“ / „Sonstiges“
pub fn doc_kind_words(kind: Option<&str>, lang: &str) -> (&'static str, &'static str) {
    let en = lang == "en";
    match (kind.unwrap_or(""), en) {
        ("invoice", false) => ("Rechnung", "Rechnungen"),
        ("invoice", true) => ("Invoice", "Invoices"),
        ("receipt", false) => ("Kassenbon", "Kassenbons"),
        ("receipt", true) => ("Receipt", "Receipts"),
        ("warranty", false) => ("Garantie", "Garantien"),
        ("warranty", true) => ("Warranty", "Warranties"),
        ("contract", false) => ("Vertrag", "Verträge"),
        ("contract", true) => ("Contract", "Contracts"),
        ("authority", false) => ("Behörde", "Behörden"),
        ("authority", true) => ("Authority", "Authorities"),
        ("bank", false) => ("Bank", "Bank"),
        ("bank", true) => ("Bank", "Bank"),
        ("insurance", false) => ("Versicherung", "Versicherungen"),
        ("insurance", true) => ("Insurance", "Insurance"),
        ("health", false) => ("Gesundheit", "Gesundheit"),
        ("health", true) => ("Health", "Health"),
        ("vehicle", false) => ("Fahrzeug", "Fahrzeug"),
        ("vehicle", true) => ("Vehicle", "Vehicle"),
        (_, false) => ("Dokument", "Sonstiges"),
        (_, true) => ("Document", "Other"),
    }
}

/// Leere Platzhalter hinterlassen Reste wie "2024-03-12  - " – aufraeumen
fn tidy_name(s: &str) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(\s*[-_,]\s*){2,}|\(\s*\)|\[\s*\]").unwrap());
    let s = re.replace_all(s, " - ");
    s.trim_matches(|c: char| c.is_whitespace() || c == '-' || c == '_' || c == ',').to_string()
}

// ---------- Platzhalter ----------
const MONTHS_AT: [&str; 12] = ["Jänner", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"];
const MONTHS_DE: [&str; 12] = ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"];
const MONTHS_EN: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const WD_DE: [&str; 7] = ["So", "Mo", "Di", "Mi", "Do", "Fr", "Sa"];
const WD_EN: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

type Tokens = HashMap<String, String>;

fn date_tokens(ms: i64, months: &str, prefix: &str, out: &mut Tokens) {
    let d = Local.timestamp_millis_opt(ms).single().unwrap_or_else(|| Local.timestamp_millis_opt(0).unwrap());
    let mn = match months {
        "en" => &MONTHS_EN,
        "de-DE" => &MONTHS_DE,
        _ => &MONTHS_AT,
    };
    let wd = if months == "en" { &WD_EN } else { &WD_DE };
    let w = wd[d.weekday().num_days_from_sunday() as usize].to_string();
    for (k, v) in [
        ("YYYY", format!("{:04}", d.year())),
        ("YY", format!("{:02}", d.year().rem_euclid(100))),
        ("MM", format!("{:02}", d.month())),
        ("MMMM", mn[d.month0() as usize].to_string()),
        ("DD", format!("{:02}", d.day())),
        ("WT", w.clone()),
        ("DOW", w),
        ("hh", format!("{:02}", d.hour())),
        ("mm", format!("{:02}", d.minute())),
        ("ss", format!("{:02}", d.second())),
    ] {
        out.insert(format!("{prefix}{k}"), v);
    }
}

fn fill(tpl: &str, t: &Tokens) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"\{([A-Za-z]+)\}").unwrap());
    re.replace_all(tpl, |c: &regex::Captures| t.get(&c[1]).cloned().unwrap_or_else(|| c[0].to_string())).into_owned()
}

/// Ein Ordner- oder Dateiname, der auf Windows, macOS und Linux gueltig ist
pub fn sanitize(s: &str) -> String {
    let s: String = s.chars().filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && (*c as u32) >= 0x20).collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let s = s.trim_end_matches(['.', ' ']).trim();
    if s.is_empty() { "_".into() } else { s.to_string() }
}

fn tpl_path(tpl: &str, t: &Tokens) -> Vec<String> {
    fill(tpl, t).split(['/', '\\']).map(str::trim).filter(|s| !s.is_empty()).map(sanitize).collect()
}

struct Rule {
    re: regex::Regex,
    folder: String,
}

fn parse_rules(text: &str) -> Vec<Rule> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let (pat, folder) = l.split_once("=>")?;
            let (pat, folder) = (pat.trim(), folder.trim());
            if pat.is_empty() || folder.is_empty() {
                return None;
            }
            let re = match pat.strip_prefix('/').and_then(|p| p.rsplit_once('/')) {
                Some((body, flags)) if flags.chars().all(|c| c.is_ascii_lowercase()) => {
                    regex::RegexBuilder::new(body).case_insensitive(flags.is_empty() || flags.contains('i')).build().ok()?
                }
                _ => regex::RegexBuilder::new(&regex::escape(pat)).case_insensitive(true).build().ok()?,
            };
            Some(Rule { re, folder: folder.to_string() })
        })
        .collect()
}

// ---------- Plan ----------
#[derive(Clone)]
struct SrcFile {
    root: String,
    rel: String,
}

struct Src {
    id: i64,
    video: bool,
    size: u64,
    t: i64,
    camera: String,
    files: Vec<SrcFile>,
}

fn load_sources(c: &Connection, scope: Option<&HashSet<i64>>) -> Result<Vec<Src>> {
    let mut s = c.prepare(
        "SELECT a.id, a.kind, a.size, a.taken_at, a.model, f.root_id, r.path, f.rel_path
         FROM asset a JOIN file f ON f.asset_id=a.id JOIN root r ON r.id=f.root_id
         WHERE a.area='photos' AND a.hidden=0 ORDER BY a.taken_at, a.id, r.id, f.rel_path",
    )?;
    let mut out: Vec<Src> = Vec::new();
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        if scope.map(|s| !s.contains(&id)).unwrap_or(false) {
            continue;
        }
        let f = SrcFile { root: r.get(6)?, rel: r.get(7)? };
        match out.last_mut() {
            Some(x) if x.id == id => x.files.push(f),
            _ => out.push(Src {
                id,
                video: r.get::<_, String>(1)? == "video",
                size: r.get::<_, i64>(2)? as u64,
                t: r.get(3)?,
                camera: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                files: vec![f],
            }),
        }
    }
    Ok(out)
}

#[derive(Clone, Debug)]
pub struct Op {
    pub asset: i64,
    /// month | event | rule | person | dup
    pub kind: &'static str,
    pub src: PathBuf,
    /// Zielordner (Basis), dazu dir und name
    pub root: PathBuf,
    pub dir: Vec<String>,
    pub name: String,
    /// liegt schon genau dort (Umsortieren)
    pub same: bool,
}

impl Op {
    pub fn dst(&self) -> PathBuf {
        let mut p = self.root.clone();
        for d in &self.dir {
            p.push(d);
        }
        p.push(&self.name);
        p
    }
    fn rel(&self) -> String {
        let mut v = self.dir.clone();
        v.push(self.name.clone());
        v.join("/")
    }
}

pub struct Plan {
    pub cfg: Cfg,
    /// je Foto: erste = Hauptplatz, danach zusaetzliche Kopien
    pub groups: Vec<Vec<Op>>,
    pub dups: Vec<Op>,
    pub no_target: usize,
    pub sizes: HashMap<i64, u64>,
    /// Bibliotheksordner (id, Pfad, mit Unterordnern)
    pub roots: Vec<(i64, PathBuf, bool)>,
    pub multi_root: bool,
}

fn dup_dir(lang: &str) -> &'static str {
    if lang == "en" { "_Duplicates" } else { "_Duplikate" }
}

/// Zielplan fuer Dokumente: ein Platz je Dokument nach Ordner- und Namensmuster mit Art, Absender, Betrag, Datum
/// (Datum = Dokumentdatum, also Datum im Text bzw. Korrektur von Hand). Duplikate wie bei Fotos.
pub fn plan_docs(c: &Connection, cfg: &Cfg, scope: Option<&HashSet<i64>>) -> Result<Plan> {
    let inplace = cfg.mode == "inplace";
    let target = PathBuf::from(cfg.target.trim());
    let roots: Vec<(i64, PathBuf, bool)> = c
        .prepare("SELECT id, path, recursive FROM root ORDER BY id")?
        .query_map([], |r| Ok((r.get(0)?, PathBuf::from(r.get::<_, String>(1)?), r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    struct D {
        id: i64,
        size: u64,
        t: i64,
        kind: Option<String>,
        sender: Option<String>,
        amount: Option<f64>,
        currency: Option<String>,
        title: Option<String>,
        files: Vec<SrcFile>,
    }
    let mut docs: Vec<D> = Vec::new();
    {
        let mut s = c.prepare(&format!(
            "SELECT a.id, a.size, a.taken_at, {}, {}, {}, {}, d.title, r.path, f.rel_path
             FROM asset a LEFT JOIN doc d ON d.asset_id=a.id JOIN file f ON f.asset_id=a.id JOIN root r ON r.id=f.root_id
             WHERE a.area='documents' AND a.hidden=0 ORDER BY a.taken_at, a.id, r.id, f.rel_path",
            crate::docs::eff("dtype"),
            crate::docs::eff("sender"),
            crate::docs::eff("amount"),
            crate::docs::eff("currency")
        ))?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            if scope.map(|s| !s.contains(&id)).unwrap_or(false) {
                continue;
            }
            let f = SrcFile { root: r.get(8)?, rel: r.get(9)? };
            match docs.last_mut() {
                Some(x) if x.id == id => x.files.push(f),
                _ => docs.push(D {
                    id,
                    size: r.get::<_, i64>(1)? as u64,
                    t: r.get(2)?,
                    kind: r.get(3)?,
                    sender: r.get(4)?,
                    amount: r.get(5)?,
                    currency: r.get(6)?,
                    title: r.get(7)?,
                    files: vec![f],
                }),
            }
        }
    }
    let mut taken: HashSet<String> = HashSet::new();
    let mut take = |root: &Path, dir: &[String], base: &str, ext: &str| -> String {
        let key = format!("{}|{}", root.display(), dir.join("/")).to_lowercase();
        let mut name = format!("{base}{ext}");
        let mut n = 2;
        while !taken.insert(format!("{key}/{}", name.to_lowercase())) {
            name = format!("{base}_{n}{ext}");
            n += 1;
        }
        name
    };
    let (mut groups, mut dups, mut sizes) = (Vec::new(), Vec::new(), HashMap::new());
    if cfg.mode != "copy" {
        for s in &docs {
            for f in s.files.iter().skip(1) {
                let root = if inplace { PathBuf::from(&f.root) } else { target.clone() };
                let mut dir = vec![dup_dir(&cfg.lang).to_string()];
                let (d, n) = f.rel.rsplit_once('/').unwrap_or(("", &f.rel));
                dir.extend(d.split('/').filter(|x| !x.is_empty()).map(sanitize));
                let (b, e) = n.rsplit_once('.').map(|(b, e)| (b.to_string(), format!(".{e}"))).unwrap_or((n.to_string(), String::new()));
                let name = take(&root, &dir, &b, &e);
                dups.push(Op { asset: s.id, kind: "dup", src: abs_path(&f.root, &f.rel), root, dir, name, same: false });
            }
        }
    }
    let en = cfg.lang == "en";
    for s in &docs {
        let main = &s.files[0];
        let src = abs_path(&main.root, &main.rel);
        let fname = main.rel.rsplit('/').next().unwrap_or(&main.rel);
        let (base0, ext0) = fname.rsplit_once('.').unwrap_or((fname, ""));
        let ext = if ext0.is_empty() { String::new() } else if cfg.lower_ext { format!(".{}", ext0.to_lowercase()) } else { format!(".{ext0}") };
        let mut t = Tokens::new();
        date_tokens(s.t, &cfg.months, "", &mut t);
        let (one, many) = doc_kind_words(s.kind.as_deref(), &cfg.lang);
        // Absender kurz halten (Dateinamen sollen lesbar bleiben)
        let sender: String = s.sender.as_deref().unwrap_or("").chars().take(40).collect::<String>().trim().to_string();
        let amount = s.amount.map(|a| { let x = format!("{a:.2}"); if en { x } else { x.replace('.', ",") } }).unwrap_or_default();
        let title = s.title.as_deref().unwrap_or("").to_string();
        for (k, v) in [
            ("NAME", base0.to_string()),
            ("ART", one.into()), ("TYPE", one.into()), ("ARTEN", many.into()), ("TYPES", many.into()),
            ("ABSENDER", sender.clone()), ("SENDER", sender),
            ("BETRAG", amount.clone()), ("AMOUNT", amount),
            ("WAEHRUNG", s.currency.clone().unwrap_or_default()), ("CURRENCY", s.currency.clone().unwrap_or_default()),
            ("TITEL", title.clone()), ("TITLE", title),
        ] {
            t.insert(k.into(), v);
        }
        let base = if cfg.doc_file_tpl.trim().is_empty() { sanitize(base0) } else { sanitize(&tidy_name(&fill(&cfg.doc_file_tpl, &t))) };
        let root = if inplace { PathBuf::from(&main.root) } else { target.clone() };
        let dir: Vec<String> = if cfg.doc_dir_tpl.trim().is_empty() {
            // nur umbenennen: im selben Ordner bleiben (beim Kopieren/Verschieben: oberste Ebene)
            if inplace { main.rel.rsplit_once('/').map(|(d, _)| d.split('/').map(String::from).collect()).unwrap_or_default() } else { Vec::new() }
        } else {
            fill(&cfg.doc_dir_tpl, &t).split(['/', '\\']).map(tidy_name).filter(|s| !s.is_empty()).map(|s| sanitize(&s)).collect()
        };
        let name = take(&root, &dir, &base, &ext);
        let same = inplace && {
            let mut v = dir.clone();
            v.push(name.clone());
            v.join("/").to_lowercase() == main.rel.to_lowercase()
        };
        sizes.insert(s.id, s.size);
        groups.push(vec![Op { asset: s.id, kind: "doc", src, root, dir, name, same }]);
    }
    let multi_root = inplace && groups.iter().map(|g: &Vec<Op>| &g[0].root).collect::<HashSet<_>>().len() > 1;
    Ok(Plan { cfg: cfg.clone(), groups, dups, no_target: 0, sizes, roots, multi_root })
}

/// Zielplan bauen. persons: Personen je Foto; scope: nur diese Fotos (None = alle)
pub fn plan(c: &Connection, cfg: &Cfg, st: &albums::State, persons: &HashMap<i64, Vec<String>>, scope: Option<&HashSet<i64>>) -> Result<Plan> {
    if cfg.area == "documents" {
        return plan_docs(c, cfg, scope);
    }
    let inplace = cfg.mode == "inplace";
    let target = PathBuf::from(cfg.target.trim());
    let srcs = load_sources(c, scope)?;
    let roots: Vec<(i64, PathBuf, bool)> = c
        .prepare("SELECT id, path, recursive FROM root ORDER BY id")?
        .query_map([], |r| Ok((r.get(0)?, PathBuf::from(r.get::<_, String>(1)?), r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let rules = parse_rules(&cfg.rules);

    // Ereignis je Foto und Ordner je Ereignis (eindeutig, in Reihenfolge des Datums)
    let a = &st.analysis;
    let mut ev_of: HashMap<i64, usize> = HashMap::new();
    for (i, it) in a.items.iter().enumerate() {
        if let Some(e) = a.event_of.get(i).copied().flatten() {
            ev_of.insert(it.id, e);
        }
    }
    let in_scope: HashSet<i64> = srcs.iter().map(|s| s.id).collect();
    let cats: HashMap<String, String> = analyze::active_cats(&st.cfg)
        .into_iter()
        .map(|(id, label, c)| (id, if c.folder.trim().is_empty() { label } else { c.folder.clone() }))
        .collect();
    let mut ev_dir: HashMap<usize, Vec<String>> = HashMap::new();
    if cfg.events {
        let mut used = HashSet::new();
        for (ei, e) in a.events.iter().enumerate() {
            if e.kind == "none" || !e.items.iter().any(|&i| in_scope.contains(&a.items[i].id)) {
                continue;
            }
            let kat = match e.kind.as_str() {
                "vac" => cfg.vac_folder.clone(),
                "trip" => cfg.trip_folder.clone(),
                "work" => cfg.work_folder.clone(),
                k => cats.get(k).cloned().unwrap_or_default(),
            };
            let mut t = Tokens::new();
            date_tokens(e.start, &cfg.months, "", &mut t);
            date_tokens(e.end, &cfg.months, "E", &mut t);
            let coord = analyze::fmt_coord(e.lat, e.lon);
            for (k, v) in [("KAT", &kat), ("CAT", &kat), ("ORT", &e.place), ("PLACE", &e.place), ("KOORD", &coord), ("COORD", &coord)] {
                t.insert(k.into(), v.clone());
            }
            for (k, v) in [("TAGE", e.days), ("DAYS", e.days), ("ANZ", e.items.len() as i64), ("COUNT", e.items.len() as i64)] {
                t.insert(k.into(), v.to_string());
            }
            let mut dir = tpl_path(&cfg.event_tpl, &t);
            if dir.is_empty() {
                continue;
            }
            let last = dir.last().cloned().unwrap();
            let mut n = 2;
            while !used.insert(dir.join("/").to_lowercase()) {
                *dir.last_mut().unwrap() = format!("{last}_{n}");
                n += 1;
            }
            ev_dir.insert(ei, dir);
        }
    }

    let mut taken: HashSet<String> = HashSet::new();
    let mut take = |root: &Path, dir: &[String], base: &str, ext: &str| -> String {
        let key = format!("{}|{}", root.display(), dir.join("/")).to_lowercase();
        let mut name = format!("{base}{ext}");
        let mut n = 2;
        while !taken.insert(format!("{key}/{}", name.to_lowercase())) {
            name = format!("{base}_{n}{ext}");
            n += 1;
        }
        name
    };

    let mut groups = Vec::new();
    let mut dups = Vec::new();
    let mut no_target = 0;
    let mut sizes = HashMap::new();
    // Duplikate zuerst einplanen, damit ihre Namen die normalen nicht verdraengen
    let dup_root = |f: &SrcFile| if inplace { PathBuf::from(&f.root) } else { target.clone() };
    if cfg.mode != "copy" {
        for s in &srcs {
            for f in s.files.iter().skip(1) {
                let root = dup_root(f);
                let mut dir = vec![dup_dir(&cfg.lang).to_string()];
                let (d, n) = f.rel.rsplit_once('/').unwrap_or(("", &f.rel));
                dir.extend(d.split('/').filter(|x| !x.is_empty()).map(sanitize));
                let (b, e) = n.rsplit_once('.').map(|(b, e)| (b.to_string(), format!(".{e}"))).unwrap_or((n.to_string(), String::new()));
                let name = take(&root, &dir, &b, &e);
                dups.push(Op { asset: s.id, kind: "dup", src: abs_path(&f.root, &f.rel), root, dir, name, same: false });
            }
        }
    }
    for s in &srcs {
        let main = &s.files[0];
        let src = abs_path(&main.root, &main.rel);
        let fname = main.rel.rsplit('/').next().unwrap_or(&main.rel);
        let (base0, ext0) = fname.rsplit_once('.').unwrap_or((fname, ""));
        let ext = if ext0.is_empty() { String::new() } else if cfg.lower_ext { format!(".{}", ext0.to_lowercase()) } else { format!(".{ext0}") };
        let mut t = Tokens::new();
        date_tokens(s.t, &cfg.months, "", &mut t);
        let typ = if s.video { &cfg.video_word } else { &cfg.photo_word };
        for (k, v) in [("NAME", base0), ("TYP", typ), ("TYPE", typ), ("KAMERA", &s.camera), ("CAMERA", &s.camera)] {
            t.insert(k.into(), v.to_string());
        }
        let base = if cfg.file_tpl.trim().is_empty() { sanitize(base0) } else { sanitize(&fill(&cfg.file_tpl, &t)) };
        let root = if inplace { PathBuf::from(&main.root) } else { target.clone() };
        let rule = rules.iter().find(|r| r.re.is_match(fname));
        let ev = ev_of.get(&s.id).and_then(|e| ev_dir.get(e));
        let mut places: Vec<(&'static str, Vec<String>)> = Vec::new();
        let rule_dir = |r: &Rule| {
            let mut t2 = t.clone();
            t2.insert("REGEL".into(), r.folder.clone());
            t2.insert("RULE".into(), r.folder.clone());
            tpl_path(&cfg.rules_tpl, &t2)
        };
        if inplace {
            // jedes Foto bekommt genau einen Platz: Ereignis, sonst Sonderordner, sonst Monat
            if let Some(d) = ev {
                places.push(("event", d.clone()));
            } else if let Some(r) = rule {
                places.push(("rule", rule_dir(r)));
            } else if cfg.month {
                places.push(("month", tpl_path(&cfg.month_tpl, &t)));
            }
        } else {
            if cfg.month && !(rule.is_some() && cfg.rules_excl) {
                places.push(("month", tpl_path(&cfg.month_tpl, &t)));
            }
            if let Some(r) = rule {
                places.push(("rule", rule_dir(r)));
            }
            if let Some(d) = ev {
                places.push(("event", d.clone()));
            }
        }
        if cfg.persons {
            if let Some(ps) = persons.get(&s.id) {
                let mut ps = ps.clone();
                ps.sort();
                ps.dedup();
                for p in ps {
                    let mut t2 = t.clone();
                    t2.insert("PERSON".into(), p);
                    places.push(("person", tpl_path(&cfg.person_tpl, &t2)));
                }
            }
        }
        // Umsortieren ohne Hauptplatz (nur Personenordner): das Original bleibt, wo es ist
        if inplace && places.first().map(|p| p.0 == "person").unwrap_or(false) {
            let d: Vec<String> = main.rel.rsplit_once('/').map(|(d, _)| d.split('/').map(String::from).collect()).unwrap_or_default();
            places.insert(0, ("keep", d));
        }
        if places.is_empty() {
            no_target += 1;
            continue;
        }
        let mut ops = Vec::new();
        for (kind, dir) in places {
            let (name, same) = if kind == "keep" {
                (fname.to_string(), true)
            } else {
                let name = take(&root, &dir, &base, &ext);
                let same = inplace && ops.is_empty() && {
                    let mut v = dir.clone();
                    v.push(name.clone());
                    v.join("/").to_lowercase() == main.rel.to_lowercase()
                };
                (name, same)
            };
            ops.push(Op { asset: s.id, kind, src: src.clone(), root: root.clone(), dir, name, same });
        }
        sizes.insert(s.id, s.size);
        groups.push(ops);
    }
    let multi_root = inplace && groups.iter().map(|g| &g[0].root).collect::<HashSet<_>>().len() > 1;
    Ok(Plan { cfg: cfg.clone(), groups, dups, no_target, sizes, roots, multi_root })
}

// ---------- Vorschau ----------
#[derive(Serialize)]
pub struct Preview {
    pub mode: String,
    /// Fotos mit Ziel
    pub files: usize,
    /// Dateien, die entstehen (mit zusaetzlichen Kopien)
    pub ops: usize,
    pub bytes: u64,
    /// liegen schon richtig
    pub same: usize,
    pub dups: usize,
    pub no_target: usize,
    /// (Ordner, Anzahl Dateien direkt darin)
    pub dirs: Vec<(String, usize)>,
    /// Beispiele (Quelle, Ziel)
    pub samples: Vec<(String, String)>,
    /// Verschieben: Originale liegen ohne Papierkorb (Netzlaufwerk/USB) und auf einem anderen Laufwerk als das Ziel
    pub no_trash: bool,
    /// Ziel liegt in einem Bibliotheksordner
    pub target_in_library: bool,
}

fn volume(p: &Path) -> Option<String> {
    match p.components().next() {
        Some(Component::Prefix(x)) => Some(x.as_os_str().to_string_lossy().to_lowercase()),
        _ => None,
    }
}

fn norm(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.trim_end_matches('/');
    if cfg!(windows) { s.to_lowercase() } else { s.to_string() }
}

/// Bibliotheksordner, in dem ein Pfad liegt, und der relative Pfad darin
fn locate(roots: &[(i64, PathBuf, bool)], p: &Path) -> Option<(i64, String, bool)> {
    let np = norm(p);
    roots
        .iter()
        .filter_map(|(id, r, rec)| {
            let nr = norm(r);
            let rest = np.strip_prefix(&nr)?.strip_prefix('/')?;
            // relativer Pfad in Originalschreibweise
            let orig = p.to_string_lossy().replace('\\', "/");
            Some((*id, orig[orig.len() - rest.len()..].to_string(), *rec, nr.len()))
        })
        .max_by_key(|x| x.3)
        .map(|(a, b, c, _)| (a, b, c))
}

impl Plan {
    pub fn preview(&self) -> Preview {
        let mut dirs: HashMap<String, usize> = HashMap::new();
        let mut ops = 0;
        let mut same = 0;
        let mut bytes = 0;
        let mut samples = Vec::new();
        let label = |op: &Op| {
            let d = op.dir.join("/");
            if self.multi_root { format!("{}/{}", op.root.display(), d).trim_end_matches('/').to_string() } else { d }
        };
        for g in &self.groups {
            for op in g {
                if op.kind == "keep" {
                    continue;
                }
                if op.same {
                    same += 1;
                    continue;
                }
                ops += 1;
                bytes += self.sizes.get(&op.asset).copied().unwrap_or(0);
                *dirs.entry(label(op)).or_default() += 1;
                if samples.len() < 40 && (samples.len() < 20 || op.kind != "month") {
                    samples.push((op.src.display().to_string(), op.rel()));
                }
            }
        }
        for op in &self.dups {
            *dirs.entry(label(op)).or_default() += 1;
        }
        let mut dirs: Vec<(String, usize)> = dirs.into_iter().collect();
        dirs.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        dirs.truncate(20000);
        let target = PathBuf::from(self.cfg.target.trim());
        let no_trash = self.cfg.mode == "move" && {
            let tv = volume(&target);
            self.groups.iter().chain(std::iter::once(&self.dups)).flatten().map(|o| o.src.parent().map(Path::to_path_buf)).collect::<HashSet<_>>().into_iter().flatten().any(|d| volume(&d) != tv && !fsops::has_recycle_bin(&d))
        };
        let target_in_library = self.cfg.mode != "inplace" && !self.cfg.target.trim().is_empty() && {
            let t = norm(&target);
            self.roots.iter().any(|(_, r, _)| {
                let r = norm(r);
                t == r || t.starts_with(&format!("{r}/"))
            })
        };
        Preview {
            mode: self.cfg.mode.clone(),
            files: self.groups.len(),
            ops,
            bytes,
            same,
            dups: self.dups.len(),
            no_target: self.no_target,
            dirs,
            samples,
            no_trash,
            target_in_library,
        }
    }
}

// ---------- Ausfuehren ----------
#[derive(Serialize, Clone, Default, Debug)]
pub struct RunState {
    pub running: bool,
    /// organize | export | undo
    pub task: String,
    pub done: usize,
    pub total: usize,
    pub bytes: u64,
    pub moved: usize,
    pub copied: usize,
    pub skipped: usize,
    pub errors: usize,
    pub dups: usize,
    /// Originale, die liegen geblieben sind (kein Papierkorb)
    pub kept: usize,
    pub trashed: usize,
    pub deleted: usize,
    pub emptied: usize,
    pub secs: f64,
    pub log: Option<String>,
    pub journal: Option<i64>,
    pub error: Option<String>,
    pub cancelled: bool,
    /// erste Fehler (Datei, Meldung)
    pub failed: Vec<(String, String)>,
}

pub type Report<'a> = &'a (dyn Fn(&RunState) + Sync);

#[derive(Serialize, Deserialize, Clone)]
struct JEntry {
    /// move | copy
    op: String,
    asset: i64,
    from: String,
    to: String,
}

#[derive(Serialize, Deserialize, Default)]
struct JData {
    target: String,
    entries: Vec<JEntry>,
    log: Option<String>,
}

/// Was sich in der Datenbank aendern muss (Pfade der Dateien), damit kein neues Einlesen noetig ist
#[derive(Default)]
struct DbSync {
    gone: Vec<PathBuf>,
    new: Vec<(i64, PathBuf)>,
}

struct Shared {
    st: RunState,
    log: Vec<(String, String, String)>,
    journal: Vec<JEntry>,
    sync: DbSync,
    moved_from: Vec<PathBuf>,
}

fn say(code: &str, lang: &str) -> String {
    let en = lang == "en";
    match code {
        "copied" => if en { "copied" } else { "kopiert" },
        "moved" => if en { "moved" } else { "verschoben" },
        "moved_trash" => if en { "moved (copy verified, original in recycle bin)" } else { "verschoben (Kopie geprüft, Original im Papierkorb)" },
        "moved_deleted" => if en { "moved (copy verified, original deleted)" } else { "verschoben (Kopie geprüft, Original gelöscht)" },
        "kept" => if en { "copied – original kept (no recycle bin)" } else { "kopiert – Original bleibt (kein Papierkorb)" },
        "exists" => if en { "already there – skipped" } else { "existiert – übersprungen" },
        "there_removed" => if en { "was already at target – original removed" } else { "war schon im Ziel – Original entfernt" },
        "in_place" => if en { "already in place" } else { "liegt schon richtig" },
        "kept_err" => if en { "copied – original kept because of an error" } else { "kopiert – Original bleibt wegen eines Fehlers" },
        "dup" => if en { "duplicate – put aside for review" } else { "Duplikat – zum Prüfen abgelegt" },
        "back" => if en { "moved back" } else { "zurück" },
        "copy_removed" => if en { "copy removed" } else { "Kopie entfernt" },
        "exported" => if en { "exported" } else { "exportiert" },
        _ => code,
    }
    .to_string()
}

fn stamp() -> String {
    Local::now().format("%Y-%m-%d_%H-%M-%S").to_string()
}

fn write_log(dir: &Path, prefix: &str, lang: &str, log: &[(String, String, String)]) -> Option<String> {
    let en = lang == "en";
    let mut s = String::from("\u{feff}");
    s.push_str(if en { "Source;Target;Status\n" } else { "Quelle;Ziel;Status\n" });
    for (a, b, c) in log {
        let q = |x: &str| format!("\"{}\"", x.replace('"', "\"\""));
        s.push_str(&format!("{};{};{}\n", q(a), q(b), q(c)));
    }
    let p = dir.join(format!("_Unforget_{}_{}_{}.csv", if en { "log" } else { "Protokoll" }, prefix, stamp()));
    std::fs::create_dir_all(dir).ok()?;
    std::fs::write(&p, s).ok()?;
    Some(p.display().to_string())
}

impl Shared {
    fn entry(&mut self, src: &Path, dst: &Path, status: String) {
        self.log.push((src.display().to_string(), dst.display().to_string(), status));
    }
    fn fail(&mut self, src: &Path, dst: &Path, e: &anyhow::Error, lang: &str) {
        self.st.errors += 1;
        let msg = e.to_string();
        if self.st.failed.len() < 50 {
            self.st.failed.push((src.display().to_string(), msg.clone()));
        }
        self.entry(src, dst, format!("{}: {msg}", if lang == "en" { "ERROR" } else { "FEHLER" }));
    }
    fn removed(&mut self, r: &Removed) {
        match r {
            Removed::Trash => self.st.trashed += 1,
            Removed::Deleted => self.st.deleted += 1,
            Removed::Kept => self.st.kept += 1,
        }
    }
}

/// Reservierte Namen (parallele Laeufe duerfen nicht denselben freien Namen nehmen)
struct Names(Mutex<HashSet<PathBuf>>);

impl Names {
    /// Freien Platz fuer src in dir/name finden und reservieren. true = dort liegt schon dieselbe Datei
    fn pick(&self, src: &Path, dst: &Path) -> Result<(PathBuf, bool)> {
        let dir = dst.parent().ok_or_else(|| anyhow!("Ziel"))?;
        let name = dst.file_name().ok_or_else(|| anyhow!("Ziel"))?.to_string_lossy().to_string();
        let mut g = self.0.lock();
        let (p, same) = fsops::free_name(src, dir, &name, &|p| g.contains(p))?;
        if !same {
            g.insert(p.clone());
        }
        Ok((p, same))
    }
}

/// Kopie an einen Platz (Ordnen „Kopieren“, zusaetzliche Kopien). Gibt den Pfad der neuen Datei zurueck.
fn place_copy(sh: &Mutex<Shared>, names: &Names, lang: &str, asset: i64, src: &Path, dst: &Path) -> Result<()> {
    let (p, same) = names.pick(src, dst)?;
    if same {
        let mut s = sh.lock();
        s.st.skipped += 1;
        s.entry(src, &p, say("exists", lang));
        return Ok(());
    }
    let n = fsops::copy_verified(src, &p)?;
    let mut s = sh.lock();
    s.st.copied += 1;
    s.st.bytes += n;
    s.entry(src, &p, say("copied", lang));
    s.journal.push(JEntry { op: "copy".into(), asset, from: src.display().to_string(), to: p.display().to_string() });
    s.sync.new.push((asset, p));
    Ok(())
}

/// Original an seinen Platz bringen (Verschieben/Umsortieren). Gibt den neuen Ort zurueck (oder den alten, wenn es bleibt).
fn place_move(sh: &Mutex<Shared>, names: &Names, lang: &str, asset: i64, src: &Path, dst: &Path, no_trash: NoTrash, dup: bool) -> Result<PathBuf> {
    let (p, same) = names.pick(src, dst)?;
    if fsops::same_file(src, &p) {
        // liegt schon dort (andere Schreibweise): nichts anfassen
        let mut s = sh.lock();
        s.st.skipped += 1;
        s.entry(src, &p, say("in_place", lang));
        return Ok(src.to_path_buf());
    }
    let (n, removed) = if same {
        (0, Some(fsops::remove_original(src, no_trash)?))
    } else {
        fsops::move_verified(src, &p, no_trash)?
    };
    let mut s = sh.lock();
    s.st.bytes += n;
    let kept = removed == Some(Removed::Kept);
    if let Some(r) = &removed {
        s.removed(r);
    }
    let status = match (&removed, same, dup) {
        (_, _, true) => say("dup", lang),
        (Some(Removed::Kept), _, _) => say("kept", lang),
        (_, true, _) => say("there_removed", lang),
        (Some(Removed::Trash), _, _) => say("moved_trash", lang),
        (Some(Removed::Deleted), _, _) => say("moved_deleted", lang),
        (None, _, _) => say("moved", lang),
    };
    if dup {
        s.st.dups += 1;
    } else if kept {
        s.st.copied += 1;
    } else {
        s.st.moved += 1;
    }
    s.entry(src, &p, status);
    if !same {
        s.journal.push(JEntry { op: if kept { "copy" } else { "move" }.into(), asset, from: src.display().to_string(), to: p.display().to_string() });
        s.sync.new.push((asset, p.clone()));
    }
    if !kept {
        s.sync.gone.push(src.to_path_buf());
        s.moved_from.push(src.to_path_buf());
    }
    Ok(if kept { src.to_path_buf() } else { p })
}

fn lower(p: &Path) -> PathBuf {
    PathBuf::from(norm(p))
}

/// Plan ausfuehren. no_trash: was mit Originalen passiert, wenn es keinen Papierkorb gibt (siehe Preview::no_trash)
pub fn run(db: &db::Db, plan: &Plan, no_trash: NoTrash, cancel: &AtomicBool, report: Report) -> Result<RunState> {
    let t0 = std::time::Instant::now();
    let cfg = &plan.cfg;
    let lang = cfg.lang.as_str();
    let inplace = cfg.mode == "inplace";
    let moving = cfg.mode != "copy";
    if !inplace && cfg.target.trim().is_empty() {
        bail!("Kein Zielordner gewählt");
    }
    let total = plan.groups.len() + plan.dups.len();
    let sh = Mutex::new(Shared {
        st: RunState { running: true, task: "organize".into(), total, ..Default::default() },
        log: Vec::new(),
        journal: Vec::new(),
        sync: DbSync::default(),
        moved_from: Vec::new(),
    });
    let names = Names(Mutex::new(HashSet::new()));
    let tick = |sh: &Mutex<Shared>| {
        let mut s = sh.lock();
        s.st.done += 1;
        s.st.secs = t0.elapsed().as_secs_f64();
        if s.st.done % 8 == 0 || s.st.done == s.st.total {
            report(&s.st);
        }
    };
    report(&sh.lock().st);

    // eine Datei mit allen Zielen; Some(()) = spaeter noch einmal (Umsortieren: Name noch belegt)
    let one = |g: &Vec<Op>, last: bool, pending: &Mutex<HashSet<PathBuf>>| -> Option<()> {
        let main = &g[0];
        let rest = &g[1..];
        let src = &main.src;
        if !moving {
            for op in g {
                if let Err(e) = place_copy(&sh, &names, lang, op.asset, src, &op.dst()) {
                    sh.lock().fail(src, &op.dst(), &e, lang);
                }
            }
            return None;
        }
        if inplace {
            let mut at = src.clone();
            if main.same {
                let mut s = sh.lock();
                s.st.skipped += 1;
                s.entry(src, src, say("in_place", lang));
            } else {
                let dst = main.dst();
                if dst.exists() && !last && pending.lock().contains(&lower(&dst)) {
                    return Some(());
                }
                match place_move(&sh, &names, lang, main.asset, src, &dst, no_trash, false) {
                    Ok(p) => at = p,
                    Err(e) => sh.lock().fail(src, &dst, &e, lang),
                }
            }
            pending.lock().remove(&lower(src));
            for op in rest {
                if let Err(e) = place_copy(&sh, &names, lang, op.asset, &at, &op.dst()) {
                    sh.lock().fail(&at, &op.dst(), &e, lang);
                }
            }
            return None;
        }
        // Verschieben: zuerst die zusaetzlichen Kopien aus dem Original, dann das Original an den Hauptplatz
        let mut ok = true;
        for op in rest {
            if let Err(e) = place_copy(&sh, &names, lang, op.asset, src, &op.dst()) {
                ok = false;
                sh.lock().fail(src, &op.dst(), &e, lang);
            }
        }
        let dst = main.dst();
        if !ok {
            // eine Zusatzkopie fehlt: Original behalten, Hauptplatz nur als Kopie
            match place_copy(&sh, &names, lang, main.asset, src, &dst) {
                Ok(()) => {
                    let mut s = sh.lock();
                    if let Some(l) = s.log.last_mut() {
                        l.2 = say("kept_err", lang);
                    }
                }
                Err(e) => sh.lock().fail(src, &dst, &e, lang),
            }
            return None;
        }
        if let Err(e) = place_move(&sh, &names, lang, main.asset, src, &dst, no_trash, false) {
            sh.lock().fail(src, &dst, &e, lang);
        }
        None
    };

    let dup_one = |op: &Op| {
        if let Err(e) = place_move(&sh, &names, lang, op.asset, &op.src, &op.dst(), no_trash, true) {
            sh.lock().fail(&op.src, &op.dst(), &e, lang);
        }
    };

    if inplace {
        // nacheinander (Umbenennen ist schnell); Duplikate zuerst aus dem Weg
        for op in &plan.dups {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            dup_one(op);
            tick(&sh);
        }
        let pending = Mutex::new(plan.groups.iter().map(|g| lower(&g[0].src)).collect::<HashSet<_>>());
        let mut todo: Vec<&Vec<Op>> = plan.groups.iter().collect();
        let mut last = false;
        while !todo.is_empty() && !cancel.load(Ordering::Relaxed) {
            let mut later = Vec::new();
            for g in &todo {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                if one(g, last, &pending).is_some() {
                    later.push(*g);
                } else {
                    tick(&sh);
                }
            }
            if last {
                break;
            }
            // nichts frei geworden: ein letzter Durchgang, dann gilt der Name als belegt
            if later.len() == todo.len() {
                last = true;
            }
            todo = later;
        }
    } else {
        // parallel (Netzlaufwerke sind mit mehreren gleichzeitigen Kopien deutlich schneller)
        let next = AtomicUsize::new(0);
        let pending = Mutex::new(HashSet::new());
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| loop {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= plan.groups.len() {
                        break;
                    }
                    one(&plan.groups[i], true, &pending);
                    tick(&sh);
                });
            }
        });
        for op in &plan.dups {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            dup_one(op);
            tick(&sh);
        }
    }

    let mut s = sh.into_inner();
    s.st.cancelled = cancel.load(Ordering::Relaxed);
    let stop: Vec<PathBuf> = plan.roots.iter().map(|r| r.1.clone()).collect();
    s.st.emptied = fsops::remove_empty_dirs(&s.moved_from, &stop);
    let c = db.conn()?;
    sync_db(&c, &plan.roots, &s.sync)?;
    let log_dir = if inplace { plan.groups.first().map(|g| g[0].root.clone()).or_else(|| stop.first().cloned()) } else { Some(PathBuf::from(cfg.target.trim())) };
    let prefix = match cfg.mode.as_str() {
        "move" => if lang == "en" { "moved" } else { "verschoben" },
        "inplace" => if lang == "en" { "reorganized" } else { "umsortiert" },
        _ => if lang == "en" { "copied" } else { "kopiert" },
    };
    s.st.log = log_dir.and_then(|d| if s.log.is_empty() { None } else { write_log(&d, prefix, lang, &s.log) });
    if !s.journal.is_empty() {
        let data = JData { target: cfg.target.clone(), entries: s.journal.clone(), log: s.st.log.clone() };
        c.execute("INSERT INTO journal(mode, root_id, created, data) VALUES(?1, NULL, ?2, ?3)", params![cfg.mode, db::now_ms(), serde_json::to_string(&data)?])?;
        s.st.journal = Some(c.last_insert_rowid());
    }
    s.st.running = false;
    s.st.secs = t0.elapsed().as_secs_f64();
    report(&s.st);
    Ok(s.st)
}

/// Dateipfade in der Datenbank nachfuehren: weg (verschoben/entfernt) und neu (wenn in einem Bibliotheksordner)
fn sync_db(c: &Connection, roots: &[(i64, PathBuf, bool)], sy: &DbSync) -> Result<()> {
    let tx = c.unchecked_transaction()?;
    for p in &sy.gone {
        if let Some((root, rel, _)) = locate(roots, p) {
            tx.execute("DELETE FROM file WHERE root_id=? AND rel_path=?", params![root, rel])?;
        }
    }
    for (asset, p) in &sy.new {
        let Some((root, rel, rec)) = locate(roots, p) else { continue };
        let dir = rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        if (!rec && !dir.is_empty()) || dir.split('/').any(crate::index::skip_dir) {
            continue;
        }
        let Ok(md) = std::fs::metadata(p) else { continue };
        let mtime = fsops::mtime_ms(p).unwrap_or(0);
        tx.execute(
            "INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(?1,?2,?3,?4,?5,?6)
             ON CONFLICT(root_id, rel_path) DO UPDATE SET asset_id=excluded.asset_id, size=excluded.size, mtime=excluded.mtime",
            params![asset, root, rel, dir, md.len() as i64, mtime],
        )?;
    }
    // Name des Assets (Dokumentliste, Suche, Detailansicht): passt er zu keiner Datei mehr (verschoben/umbenannt bzw.
    // zurueckgenommen), den Namen der neuen Datei nehmen. Bei einer Kopie bleibt das Original – der Name auch.
    let mut seen = HashSet::new();
    for (asset, p) in &sy.new {
        if !seen.insert(*asset) {
            continue;
        }
        let old: Option<String> = tx.query_row("SELECT name FROM asset WHERE id=?", [asset], |r| r.get(0)).optional()?.flatten();
        let files: Vec<String> = tx
            .prepare("SELECT rel_path FROM file WHERE asset_id=?")?
            .query_map([asset], |r| r.get::<_, String>(0))?
            .collect::<Result<_, _>>()?;
        let base = |s: &str| s.rsplit(['/', '\\']).next().unwrap_or(s).to_string();
        if old.as_deref().is_some_and(|o| files.iter().any(|f| base(f) == o)) {
            continue;
        }
        let Some(new) = p.file_name().map(|n| n.to_string_lossy().to_string()) else { continue };
        if files.iter().any(|f| base(f) == new) {
            crate::docs::rename_asset(&tx, *asset, &new)?;
        }
    }
    tx.commit()?;
    Ok(())
}

// ---------- Verlauf und Zuruecknehmen ----------
#[derive(Serialize)]
pub struct JournalInfo {
    pub id: i64,
    pub mode: String,
    pub created: i64,
    pub moves: usize,
    pub copies: usize,
    pub target: String,
    pub log: Option<String>,
}

pub fn journals(c: &Connection) -> Result<Vec<JournalInfo>> {
    let mut s = c.prepare("SELECT id, mode, created, data FROM journal ORDER BY id DESC LIMIT 50")?;
    let v = s
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?)))?
        .filter_map(|r| r.ok())
        .map(|(id, mode, created, data)| {
            let d: JData = serde_json::from_str(&data).unwrap_or_default();
            JournalInfo {
                id,
                mode,
                created,
                moves: d.entries.iter().filter(|e| e.op == "move").count(),
                copies: d.entries.iter().filter(|e| e.op == "copy").count(),
                target: d.target,
                log: d.log,
            }
        })
        .collect();
    Ok(v)
}

pub fn journal_forget(c: &Connection, id: i64) -> Result<()> {
    c.execute("DELETE FROM journal WHERE id=?", [id])?;
    Ok(())
}

/// Einen Lauf zuruecknehmen: angelegte Kopien entfernen (nur wenn sie noch genau dem Original gleichen),
/// verschobene Dateien zurueck an den alten Platz.
pub fn undo(db: &db::Db, id: i64, lang: &str, cancel: &AtomicBool, report: Report) -> Result<RunState> {
    let t0 = std::time::Instant::now();
    let c = db.conn()?;
    let data: String = c.query_row("SELECT data FROM journal WHERE id=?", [id], |r| r.get(0)).optional()?.ok_or_else(|| anyhow!("Eintrag nicht gefunden"))?;
    let j: JData = serde_json::from_str(&data)?;
    let roots: Vec<(i64, PathBuf, bool)> = c
        .prepare("SELECT id, path, recursive FROM root")?
        .query_map([], |r| Ok((r.get(0)?, PathBuf::from(r.get::<_, String>(1)?), r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let mut st = RunState { running: true, task: "undo".into(), total: j.entries.len(), ..Default::default() };
    let mut sy = DbSync::default();
    let mut log = Vec::new();
    let mut touched = Vec::new();
    let fail = |st: &mut RunState, log: &mut Vec<(String, String, String)>, a: &str, b: &str, e: &anyhow::Error| {
        st.errors += 1;
        if st.failed.len() < 50 {
            st.failed.push((b.to_string(), e.to_string()));
        }
        log.push((b.to_string(), a.to_string(), format!("{}: {e}", if lang == "en" { "ERROR" } else { "FEHLER" })));
    };
    report(&st);
    for e in j.entries.iter().rev() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let (from, to) = (PathBuf::from(&e.from), PathBuf::from(&e.to));
        let r: Result<()> = (|| {
            if e.op == "copy" {
                if !to.exists() {
                    return Ok(());
                }
                if !from.exists() || !fsops::same_content(&from, &to)? {
                    bail!("{}", if lang == "en" { "copy was changed or original is missing – kept" } else { "Kopie wurde verändert oder Original fehlt – bleibt" });
                }
                // die Kopie ist nachweislich gleich dem Original, das bleibt: direkt entfernen (nicht den Papierkorb fuellen)
                std::fs::remove_file(&to)?;
                st.copied += 1;
                log.push((e.to.clone(), String::new(), say("copy_removed", lang)));
                sy.gone.push(to.clone());
                touched.push(to.clone());
            } else {
                if from.exists() {
                    bail!("{}", if lang == "en" { "a file is already at the old place" } else { "am alten Platz liegt schon eine Datei" });
                }
                let (n, _) = fsops::move_verified(&to, &from, NoTrash::Delete)?;
                st.bytes += n;
                st.moved += 1;
                log.push((e.to.clone(), e.from.clone(), say("back", lang)));
                sy.gone.push(to.clone());
                sy.new.push((e.asset, from.clone()));
                touched.push(to.clone());
            }
            Ok(())
        })();
        if let Err(x) = r {
            fail(&mut st, &mut log, &e.from, &e.to, &x);
        }
        st.done += 1;
        st.secs = t0.elapsed().as_secs_f64();
        if st.done % 8 == 0 {
            report(&st);
        }
    }
    // leere Ordner im Ziel aufraeumen (Zielordner selbst bleibt)
    let mut stop: Vec<PathBuf> = roots.iter().map(|r| r.1.clone()).collect();
    if !j.target.trim().is_empty() {
        stop.push(PathBuf::from(j.target.trim()));
    }
    st.emptied = fsops::remove_empty_dirs(&touched, &stop);
    sync_db(&c, &roots, &sy)?;
    st.cancelled = cancel.load(Ordering::Relaxed);
    if let Some(d) = j.log.as_ref().and_then(|l| Path::new(l).parent().map(Path::to_path_buf)) {
        st.log = write_log(&d, if lang == "en" { "undo" } else { "zurück" }, lang, &log);
    }
    // nur entfernen, wenn alles zurueck ist – sonst kann man es noch einmal versuchen
    if st.errors == 0 && !st.cancelled {
        journal_forget(&c, id)?;
    }
    st.running = false;
    st.secs = t0.elapsed().as_secs_f64();
    report(&st);
    Ok(st)
}

// ---------- Export ----------
#[derive(Debug, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ExportOpts {
    pub target: String,
    /// 0 = Original (unveraendert kopieren)
    pub max_px: u32,
    pub quality: u8,
    /// leer = Originalname
    pub file_tpl: String,
    pub months: String,
    pub lang: String,
}

impl Default for ExportOpts {
    fn default() -> Self {
        ExportOpts { target: String::new(), max_px: 0, quality: 88, file_tpl: String::new(), months: "de-AT".into(), lang: "de".into() }
    }
}

/// Fotos als Kopien in einen Ordner (Original oder verkleinert als JPEG). Videos immer im Original.
/// ids: None = alle Fotos der Bibliothek
pub fn export(db: &db::Db, ids: Option<&[i64]>, o: &ExportOpts, cancel: &AtomicBool, report: Report) -> Result<RunState> {
    let t0 = std::time::Instant::now();
    if o.target.trim().is_empty() {
        bail!("Kein Zielordner gewählt");
    }
    let target = PathBuf::from(o.target.trim());
    let c = db.conn()?;
    let want: Option<HashSet<i64>> = ids.map(|v| v.iter().copied().collect());
    let srcs = load_sources(&c, want.as_ref())?;
    let sh = Mutex::new(Shared {
        st: RunState { running: true, task: "export".into(), total: srcs.len(), ..Default::default() },
        log: Vec::new(),
        journal: Vec::new(),
        sync: DbSync::default(),
        moved_from: Vec::new(),
    });
    let names = Names(Mutex::new(HashSet::new()));
    report(&sh.lock().st);
    let next = AtomicUsize::new(0);
    let lang = o.lang.as_str();
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= srcs.len() {
                    break;
                }
                let x = &srcs[i];
                let f = &x.files[0];
                let src = abs_path(&f.root, &f.rel);
                let fname = f.rel.rsplit('/').next().unwrap_or(&f.rel);
                let (b0, e0) = fname.rsplit_once('.').unwrap_or((fname, ""));
                let base = if o.file_tpl.trim().is_empty() {
                    sanitize(b0)
                } else {
                    let mut t = Tokens::new();
                    date_tokens(x.t, &o.months, "", &mut t);
                    t.insert("NAME".into(), b0.to_string());
                    t.insert("KAMERA".into(), x.camera.clone());
                    t.insert("CAMERA".into(), x.camera.clone());
                    sanitize(&fill(&o.file_tpl, &t))
                };
                let resize = o.max_px > 0 && !x.video;
                let ext = if resize { "jpg".to_string() } else { e0.to_lowercase() };
                let dst = target.join(if ext.is_empty() { base } else { format!("{base}.{ext}") });
                let r: Result<()> = (|| {
                    if !resize {
                        return place_copy(&sh, &names, lang, x.id, &src, &dst);
                    }
                    // verkleinert: Name reservieren, in .uf-part schreiben, dann ohne Ueberschreiben umbenennen
                    let p = {
                        let dir = dst.parent().unwrap();
                        let name = dst.file_name().unwrap().to_string_lossy().to_string();
                        let (bn, en) = name.rsplit_once('.').map(|(a, b)| (a.to_string(), format!(".{b}"))).unwrap_or((name.clone(), String::new()));
                        let mut g = names.0.lock();
                        let mut n = 1;
                        loop {
                            let cand = if n == 1 { dir.join(&name) } else { dir.join(format!("{bn}_{n}{en}")) };
                            if !cand.exists() && !g.contains(&cand) {
                                g.insert(cand.clone());
                                break cand;
                            }
                            n += 1;
                        }
                    };
                    let part = PathBuf::from(format!("{}.uf-part", p.display()));
                    let res = crate::thumbs::export_jpeg(&src, o.max_px, &part, o.quality.clamp(40, 100)).and_then(|_| {
                        if let (Ok(f), Some(t)) = (std::fs::File::options().write(true).open(&part), Local.timestamp_millis_opt(x.t).single()) {
                            let _ = f.set_modified(std::time::SystemTime::from(t));
                        }
                        fsops::rename_noreplace(&part, &p).map_err(anyhow::Error::from)
                    });
                    if res.is_err() {
                        let _ = std::fs::remove_file(&part);
                    }
                    res?;
                    let mut s = sh.lock();
                    s.st.copied += 1;
                    s.st.bytes += std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                    s.entry(&src, &p, say("exported", lang));
                    Ok(())
                })();
                let mut s = sh.lock();
                if let Err(e) = r {
                    s.fail(&src, &dst, &e, lang);
                }
                s.st.done += 1;
                s.st.secs = t0.elapsed().as_secs_f64();
                if s.st.done % 8 == 0 {
                    report(&s.st);
                }
            });
        }
    });
    let mut s = sh.into_inner();
    s.st.cancelled = cancel.load(Ordering::Relaxed);
    s.st.running = false;
    s.st.secs = t0.elapsed().as_secs_f64();
    report(&s.st);
    Ok(s.st)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_and_names() {
        assert_eq!(sanitize(" a:b*c?. "), "abc");
        assert_eq!(sanitize("..."), "_");
        let mut t = Tokens::new();
        // 2026-01-05 12:00 UTC
        date_tokens(1767614400000, "de-AT", "", &mut t);
        assert_eq!(t["MMMM"], "Jänner");
        assert_eq!(t["YYYY"], "2026");
        assert_eq!(t["MM"], "01");
        t.insert("ORT".into(), "Wien/Innere Stadt".into());
        assert_eq!(tpl_path("{YYYY}/{MM}_{MMMM}_{ORT}", &t), vec!["2026", "01_Jänner_Wien", "Innere Stadt"]);
        assert_eq!(fill("{X}_{YYYY}", &t), "{X}_2026");
        let r = parse_rules("Screenshot => Screenshots\n# x\n/^IMG-\\d+-WA/ => WhatsApp\nkaputt");
        assert_eq!(r.len(), 2);
        assert!(r[0].re.is_match("screenshot_2020.png"));
        assert!(r[1].re.is_match("img-20200101-wa0001.jpg"));
    }

    #[test]
    #[cfg(not(windows))]
    fn locate_paths_unix() {
        let roots = vec![(1, PathBuf::from("/srv/fotos"), true), (2, PathBuf::from("/srv/fotos/Sortiert"), true)];
        assert_eq!(locate(&roots, Path::new("/srv/fotos/2020/a.jpg")).map(|x| (x.0, x.1)), Some((1, "2020/a.jpg".into())));
        assert_eq!(locate(&roots, Path::new("/srv/fotos/Sortiert/b.jpg")).map(|x| (x.0, x.1)), Some((2, "b.jpg".into())));
        assert!(locate(&roots, Path::new("/srv/fotos2/x.jpg")).is_none());
    }

    #[test]
    #[cfg(windows)]
    fn locate_paths() {
        let roots = vec![(1, PathBuf::from(r"C:\Fotos"), true), (2, PathBuf::from(r"C:\Fotos\Sortiert"), true)];
        assert_eq!(locate(&roots, Path::new(r"C:\Fotos\2020\a.jpg")).map(|x| (x.0, x.1)), Some((1, "2020/a.jpg".into())));
        assert_eq!(locate(&roots, Path::new(r"c:\fotos\sortiert\b.jpg")).map(|x| (x.0, x.1)), Some((2, "b.jpg".into())));
        assert!(locate(&roots, Path::new(r"C:\Fotos2\x.jpg")).is_none());
    }
}
