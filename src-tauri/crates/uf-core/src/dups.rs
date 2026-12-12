// 0.4.5 Doppelte Dateien: Dateien mit gleichem Inhalt sind in Unforget schon ein Foto/Dokument (asset) mit mehreren
// Orten (file). Hier: diese Gruppen zeigen, je Gruppe eine Datei vorschlagen, die bleibt, und die übrigen auf Wunsch
// in den Papierkorb legen (Rückgängig über den Papierkorb, Vorgang = batch).
// Sicherheit: Der Hash der Bibliothek ist ein Schnell-Hash (Anfang + Ende). Darum zählen nur Dateien als Kopien,
// deren ganzer Inhalt gleich ist (Gruppen > 512 KB werden vor dem Zeigen ganz verglichen, Ergebnis im Speicher
// gemerkt), und vor dem Löschen wird noch einmal Byte für Byte mit einer bleibenden Datei verglichen. Es bleibt immer
// mindestens eine Datei. Am Server zählen die Rechte des Kontos: gezeigt wird eine Gruppe nur, wenn das Konto jede
// Kopie sieht; gelöscht nur, wo es schreiben darf.
// „_Duplikate“ (von „Ordnen“ beiseitegelegt) liest die Bibliothek nicht ein (Zeitleiste, Suche, Alben bleiben ohne
// sie). Nur diese Ansicht schaut hinein: <Bibliotheksordner>/_Duplikate bzw. _Duplicates. Eine Kopie dort erscheint
// nur, wenn dieselbe Datei außerhalb liegt, und ist nie die bleibende.
use crate::fsops;
use crate::library::abs_path;
use crate::nas::Scope;
use crate::trash::{self, FileRef};
use anyhow::Result;
use rayon::prelude::*;
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Ordner, in die „Ordnen“ Duplikate legt (organize::dup_dir)
const DUP_DIRS: &[&str] = &["_Duplikate", "_Duplicates"];
/// bis zu dieser Größe deckt der Schnell-Hash die ganze Datei ab (hash.rs: 2 × 256 KB)
const QUICK_FULL: i64 = 512 * 1024;

#[derive(Serialize, Clone, Debug)]
pub struct Copy {
    /// Nummer der Datei (nicht des Fotos); 0 = Kopie in „_Duplikate“ (nicht eingelesen, gelöscht über den Pfad)
    pub file: i64,
    /// voller Pfad
    pub path: String,
    /// Ordner (voller Pfad)
    pub folder: String,
    pub name: String,
    pub mtime: i64,
    /// Vorschlag: diese Datei bleibt
    pub keep: bool,
    /// das Konto darf sie nicht löschen (kein Schreibrecht) – bleibt in jedem Fall
    pub locked: bool,
    /// liegt in „_Duplikate“ (nicht in der Bibliothek eingelesen)
    pub loose: bool,
    /// Server: liegt in einer Freigabe, die auch andere Konten sehen (Name der Freigabe) – bleibt bevorzugt, wird nie
    /// vorausgewählt (M7)
    pub shared: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct Group {
    /// eindeutig in der Liste (ein Foto kann zwei Gruppen haben, wenn der Schnell-Hash gleich, der Inhalt aber
    /// verschieden ist)
    pub key: String,
    /// das Foto/Dokument (Vorschaubild)
    pub asset: i64,
    /// photo | video | doc
    pub kind: String,
    pub size: i64,
    pub copies: Vec<Copy>,
}

#[derive(Serialize, Debug, Default)]
pub struct List {
    pub groups: Vec<Group>,
    /// Kopien, die nach dem Vorschlag weg können
    pub files: usize,
    /// Platz, der dann frei wird (Bytes)
    pub bytes: i64,
}

/// Ordner, in denen eher Kopien liegen als das Original
const COPY_DIRS: &[&str] = &["download", "downloads", "_duplikate", "_duplicates", "telegram", "temp", "tmp"];

fn in_copy_dir(path: &str) -> bool {
    let lower = path.to_lowercase().replace('\\', "/");
    let segs: Vec<&str> = lower.split('/').collect();
    segs[..segs.len().saturating_sub(1)].iter().any(|s| COPY_DIRS.contains(s) || s.starts_with("whatsapp") || s.starts_with("telegram"))
}

/// Dateiname einer Kopie: „Bild (1).jpg“, „Bild - Kopie.jpg“, „Kopie von Bild.jpg“, „Bild_copy.jpg“ …
fn copy_name(name: &str) -> bool {
    let n = name.to_lowercase();
    let stem = n.rsplit_once('.').map(|(s, _)| s).unwrap_or(&n);
    if [" - kopie", " - copy", "_copy", "-copy", " kopie", " copy"].iter().any(|m| stem.ends_with(m) || stem.contains(&format!("{m} ("))) {
        return true;
    }
    if n.starts_with("kopie von ") || n.starts_with("copy of ") {
        return true;
    }
    // „Bild (2)“
    if let Some(open) = stem.rfind(" (") {
        let inner = &stem[open + 2..];
        if let Some(num) = inner.strip_suffix(')') {
            return !num.is_empty() && num.chars().all(|c| c.is_ascii_digit());
        }
    }
    false
}

/// Reihenfolge für „bleibt“: gesperrte zuerst (sie bleiben ohnehin), dann nicht in „_Duplikate“, dann in einer
/// Freigabe, die auch andere sehen (vor eigener/privater), dann nicht in einem Kopien-Ordner, dann ohne Kopie-Namen,
/// dann die älteste, dann der kürzeste Pfad
#[allow(clippy::type_complexity)]
fn keep_order(a: &Copy) -> (bool, bool, bool, bool, bool, i64, usize, String) {
    (!a.locked, a.loose, a.shared.is_none(), in_copy_dir(&a.path), copy_name(&a.name), a.mtime, a.path.len(), a.path.clone())
}

/// vorausgewählt (in den Papierkorb): nicht die bleibende, nicht gesperrt, nicht in einer Freigabe anderer
fn preselected(c: &Copy) -> bool {
    !c.keep && !c.locked && c.shared.is_none()
}

/// Server: Freigaben, die außer dem Konto noch jemand sieht (Freigabe-Nummer → Name)
fn shared_shares(c: &Connection, sc: &Scope) -> Result<HashMap<i64, String>> {
    let names: HashMap<i64, String> = crate::nas::shares(c)?.into_iter().map(|s| (s.id, s.name)).collect();
    let mut out = HashMap::new();
    for r in crate::nas::rights(c)? {
        if r.level > 0 && r.account != sc.account {
            if let Some(n) = names.get(&r.share_id) {
                out.insert(r.share_id, n.clone());
            }
        }
    }
    Ok(out)
}

/// Inhalts-Hashes im Speicher (Pfad → Größe, Änderungszeit, Hash): ganze Datei bzw. Schnell-Hash
type HashCache = Mutex<Option<HashMap<PathBuf, (u64, i64, String)>>>;
static FULL: HashCache = Mutex::new(None);
static QUICK: HashCache = Mutex::new(None);

fn cached(cache: &HashCache, p: &Path, f: impl Fn(&Path) -> Result<String>) -> Option<String> {
    let md = std::fs::metadata(p).ok()?;
    let (size, mtime) = (md.len(), fsops::mtime_ms(p).unwrap_or(0));
    if let Some((s, m, h)) = cache.lock().ok()?.as_ref().and_then(|c| c.get(p).cloned()) {
        if s == size && m == mtime {
            return Some(h);
        }
    }
    let h = f(p).ok()?;
    cache.lock().ok()?.get_or_insert_with(HashMap::new).insert(p.to_path_buf(), (size, mtime, h.clone()));
    Some(h)
}

fn full_hash(p: &Path) -> Option<String> {
    cached(&FULL, p, |p| fsops::content_hash(p))
}

fn quick_hash(p: &Path) -> Option<String> {
    cached(&QUICK, p, |p| Ok(crate::hash::quick_hash(p)?.0))
}

/// Liegt rel (relativ zum Bibliotheksordner, mit „/“) in „_Duplikate“ bzw. „_Duplicates“ ganz oben?
pub fn loose_rel(rel: &str) -> bool {
    let first = rel.split(['/', '\\']).next().unwrap_or("");
    DUP_DIRS.iter().any(|d| d.eq_ignore_ascii_case(first)) && rel.len() > first.len()
}

/// Datei in „_Duplikate“, deren Inhalt (Schnell-Hash) ein Foto/Dokument der Bibliothek ist
struct Loose {
    asset: i64,
    root: String,
    rel: String,
    mtime: i64,
}

fn roots(c: &Connection) -> Result<Vec<(i64, String)>> {
    let mut s = c.prepare("SELECT id, path FROM root ORDER BY id")?;
    let v = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    Ok(v)
}

fn asset_of(c: &Connection, hash: &str) -> Result<Option<i64>> {
    Ok(c.query_row("SELECT id FROM asset WHERE hash=?", [hash], |r| r.get(0)).optional()?)
}

/// alle Dateien in <Bibliotheksordner>/_Duplikate (samt Unterordnern), die zu einem Foto/Dokument gehören
fn scan_loose(c: &Connection) -> Result<Vec<Loose>> {
    let mut seen = HashSet::new();
    let mut found: Vec<(i64, String, String, PathBuf, i64, i64)> = vec![];
    for (root_id, root) in roots(c)? {
        for d in DUP_DIRS {
            let dir = abs_path(&root, d);
            if !dir.is_dir() {
                continue;
            }
            for e in walkdir::WalkDir::new(&dir).sort_by_file_name().into_iter().filter_entry(|e| e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.')) {
                let Ok(e) = e else { continue };
                if !e.file_type().is_file() || e.file_name().to_string_lossy().starts_with("~$") {
                    continue;
                }
                let Ok(relp) = e.path().strip_prefix(Path::new(&root)) else { continue };
                let rel = relp.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
                if !seen.insert(crate::library::norm_path(&e.path().to_string_lossy())) {
                    continue;
                }
                let Ok(md) = e.metadata() else { continue };
                found.push((root_id, root.clone(), rel, e.path().to_path_buf(), md.len() as i64, fsops::mtime_ms(e.path()).unwrap_or(0)));
            }
        }
    }
    let hashes: Vec<Option<String>> = found.par_iter().map(|f| quick_hash(&f.3)).collect();
    let mut out = vec![];
    for (f, h) in found.into_iter().zip(hashes) {
        let Some(h) = h else { continue };
        if let Some(asset) = asset_of(c, &h)? {
            out.push(Loose { asset, root: f.1, rel: f.2, mtime: f.5 });
        }
    }
    Ok(out)
}

fn mark_keep(copies: &mut [Copy]) {
    let best = (0..copies.len()).min_by(|&i, &j| keep_order(&copies[i]).cmp(&keep_order(&copies[j])));
    for (i, c) in copies.iter_mut().enumerate() {
        c.keep = Some(i) == best;
    }
}

struct Build<'a> {
    scope: Option<&'a Scope>,
    shared: HashMap<i64, String>,
    groups: BTreeMap<i64, Group>,
    order: Vec<i64>,
    hidden: HashSet<i64>,
}

impl Build<'_> {
    #[allow(clippy::too_many_arguments)]
    fn add(&mut self, asset: i64, kind: &str, size: i64, file: i64, p: PathBuf, rel: &str, mtime: i64, loose: bool) {
        let path = p.display().to_string();
        if let Some(sc) = self.scope {
            if !sc.sees(&path, true) {
                // Kopie in „_Duplikate“, die das Konto nicht sieht: einfach weglassen (gehört nicht zur Bibliothek);
                // eine unsichtbare eingelesene Kopie verbirgt dagegen die ganze Gruppe
                if !loose {
                    self.hidden.insert(asset);
                }
                return;
            }
        }
        let locked = self.scope.is_some_and(|sc| !sc.writes(&path));
        let shared = self.scope.and_then(|sc| sc.share_of(&path)).and_then(|id| self.shared.get(&id).cloned());
        let folder = p.parent().map(|d| d.display().to_string()).unwrap_or_default();
        let name = rel.rsplit('/').next().unwrap_or(rel).to_string();
        let order = &mut self.order;
        let g = self.groups.entry(asset).or_insert_with(|| {
            order.push(asset);
            Group { key: asset.to_string(), asset, kind: kind.to_string(), size, copies: vec![] }
        });
        g.copies.push(Copy { file, path, folder, name, mtime, keep: false, locked, loose, shared });
    }
}

/// Alle Gruppen mit mehr als einer Datei gleichen Inhalts (größte zuerst). scope = Rechte des Kontos am Server
/// (None = alles).
pub fn list(c: &Connection, scope: Option<&Scope>) -> Result<List> {
    let loose = scan_loose(c)?;
    let loose_assets: HashSet<i64> = loose.iter().map(|l| l.asset).collect();
    let mut s = c.prepare(
        "SELECT f.asset_id, a.kind, a.size, f.id, r.path, f.rel_path, f.mtime
         FROM file f JOIN asset a ON a.id=f.asset_id JOIN root r ON r.id=f.root_id
         WHERE f.asset_id IN (SELECT asset_id FROM file GROUP BY asset_id HAVING COUNT(*) > 1)
         ORDER BY a.size DESC, f.asset_id, f.id",
    )?;
    let mut one = c.prepare(
        "SELECT f.asset_id, a.kind, a.size, f.id, r.path, f.rel_path, f.mtime
         FROM file f JOIN asset a ON a.id=f.asset_id JOIN root r ON r.id=f.root_id WHERE f.asset_id=? ORDER BY f.id",
    )?;
    type Row = (i64, String, i64, i64, String, String, i64);
    let get = |r: &rusqlite::Row| -> rusqlite::Result<Row> { Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)) };
    let mut rows: Vec<Row> = s.query_map([], get)?.collect::<rusqlite::Result<_>>()?;
    // Fotos mit nur einer eingelesenen Datei, aber einer Kopie in „_Duplikate“
    let multi: HashSet<i64> = rows.iter().map(|r| r.0).collect();
    for a in loose_assets.iter().filter(|a| !multi.contains(a)) {
        rows.extend(one.query_map([a], get)?.collect::<rusqlite::Result<Vec<_>>>()?);
    }
    let shared = match scope {
        Some(sc) => shared_shares(c, sc)?,
        None => HashMap::new(),
    };
    let mut b = Build { scope, shared, groups: BTreeMap::new(), order: vec![], hidden: HashSet::new() };
    for (asset, kind, size, file, root, rel, mtime) in rows {
        b.add(asset, &kind, size, file, abs_path(&root, &rel), &rel, mtime, false);
    }
    let kinds: HashMap<i64, (String, i64)> = b.groups.values().map(|g| (g.asset, (g.kind.clone(), g.size))).collect();
    for l in &loose {
        // nur zu Fotos, die außerhalb von „_Duplikate“ eine Datei haben
        if let Some((kind, size)) = kinds.get(&l.asset) {
            b.add(l.asset, kind, *size, 0, abs_path(&l.root, &l.rel), &l.rel, l.mtime, true);
        }
    }
    let Build { mut groups, order, hidden, .. } = b;
    // nur Gruppen, deren Kopien das Konto alle sieht (sonst verriete die Liste fremde Orte bzw. dass es sie gibt)
    let cand: Vec<Group> = order.into_iter().filter(|a| !hidden.contains(a)).filter_map(|a| groups.remove(&a)).filter(|g| g.copies.len() > 1).collect();
    // größer als der Schnell-Hash: ganzen Inhalt vergleichen (parallel, gemerkt)
    let big: Vec<String> = cand.iter().filter(|g| g.size > QUICK_FULL).flat_map(|g| g.copies.iter().map(|c| c.path.clone())).collect();
    let fulls: HashMap<String, Option<String>> = big.into_par_iter().map(|p| { let h = full_hash(Path::new(&p)); (p, h) }).collect();
    let mut out = List::default();
    for g in cand {
        let parts: Vec<Vec<Copy>> = if g.size > QUICK_FULL {
            let mut by: BTreeMap<String, Vec<Copy>> = BTreeMap::new();
            for cp in g.copies {
                // nicht lesbar: zählt nicht (lieber eine Kopie zu wenig als eine falsche)
                if let Some(Some(h)) = fulls.get(cp.path.as_str()) {
                    by.entry(h.clone()).or_default().push(cp);
                }
            }
            let mut v: Vec<Vec<Copy>> = by.into_values().collect();
            // erst die Teilgruppe mit der ältesten Datei (stabile Reihenfolge)
            v.sort_by_key(|p| p.iter().map(|c| c.file).filter(|&f| f > 0).min().unwrap_or(i64::MAX));
            v
        } else {
            vec![g.copies]
        };
        for (n, mut copies) in parts.into_iter().enumerate() {
            // mindestens zwei, davon mindestens eine eingelesene (eine Kopie in „_Duplikate“ allein bleibt unbeachtet)
            if copies.len() < 2 || copies.iter().all(|c| c.loose) {
                continue;
            }
            mark_keep(&mut copies);
            let gone = copies.iter().filter(|c| preselected(c)).count();
            out.files += gone;
            out.bytes += gone as i64 * g.size;
            let key = if n == 0 { g.key.clone() } else { format!("{}:{n}", g.asset) };
            out.groups.push(Group { key, asset: g.asset, kind: g.kind.clone(), size: g.size, copies });
        }
    }
    Ok(out)
}

#[derive(Serialize, Default, Debug)]
pub struct Outcome {
    /// in den Papierkorb gelegt
    pub done: usize,
    /// frei gewordener Platz (Bytes)
    pub bytes: i64,
    /// übersprungen: „Pfad: Grund“
    pub skipped: Vec<String>,
    /// Fehler: „Pfad: Fehler“
    pub failed: Vec<String>,
    /// Vorgang für „Rückgängig“ (trash_restore batch)
    pub batch: i64,
}

fn load(c: &Connection, file: i64) -> Result<Option<FileRef>> {
    let mut s = c.prepare_cached("SELECT f.id, f.asset_id, f.root_id, r.path, f.rel_path, f.size, f.mtime FROM file f JOIN root r ON r.id=f.root_id WHERE f.id=?")?;
    let mut rows = s.query_map([file], |r| {
        Ok(FileRef { id: r.get(0)?, asset: r.get(1)?, root_id: r.get(2)?, root: r.get(3)?, rel: r.get(4)?, size: r.get(5)?, mtime: r.get(6)? })
    })?;
    Ok(rows.next().transpose()?)
}

fn others(c: &Connection, f: &FileRef) -> Result<Vec<FileRef>> {
    let ids: Vec<i64> = {
        let mut s = c.prepare_cached("SELECT id FROM file WHERE asset_id=? AND id<>? ORDER BY id")?;
        let v = s.query_map([f.asset, f.id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        v
    };
    let mut out = vec![];
    for id in ids {
        if let Some(x) = load(c, id)? {
            out.push(x);
        }
    }
    Ok(out)
}

/// Kopien in den Papierkorb. Je Datei: Schreibrecht, eine andere Datei desselben Fotos ist noch da, ist nicht
/// dieselbe Datei (zwei Wege zu einer Datei) und hat Byte für Byte denselben Inhalt – sonst übersprungen.
/// Die zuletzt übrige Datei eines Fotos bleibt immer.
/// loose = Pfade von Kopien in „_Duplikate“ (Copy.loose): nur Dateien wirklich in <Bibliotheksordner>/_Duplikate,
/// deren Inhalt einer eingelesenen Datei außerhalb gleich ist.
pub fn trash(c: &mut Connection, files: &[i64], loose: &[String], scope: Option<&Scope>, lang_en: bool) -> Result<Outcome> {
    let batch = crate::db::now_ms();
    let mut out = Outcome { batch, ..Default::default() };
    let wanted: HashSet<i64> = files.iter().copied().collect();
    let why = |de: &str, en: &str| if lang_en { en.to_string() } else { de.to_string() };
    // M6: Was das Konto nicht sehen darf, gibt es für es nicht – gleiche Meldung wie „gibt es nicht“ und ohne Pfad
    // aus der Bibliothek (nur die eigene Eingabe bzw. die Dateinummer)
    let not_found = why("nicht gefunden", "not found");
    for p in loose {
        let src = PathBuf::from(p);
        // Ort aus dem echten Pfad (kein Link hinaus, kein „..“): Datei in _Duplikate eines Bibliotheksordners
        let mut place = None;
        if let Ok(real) = std::fs::canonicalize(&src) {
            for (root_id, root) in roots(c)? {
                let Ok(croot) = std::fs::canonicalize(&root) else { continue };
                for d in DUP_DIRS {
                    if let Ok(dd) = std::fs::canonicalize(abs_path(&root, d)) {
                        if real.starts_with(&dd) && real != dd && real.is_file() {
                            if let Ok(rel) = real.strip_prefix(&croot) {
                                place = Some((root_id, root.clone(), rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")));
                            }
                        }
                    }
                }
            }
        }
        // geprüft wird der bereinigte Pfad (Bibliotheksordner + Ort), nicht die Eingabe
        let clean = place.as_ref().map(|(_, root, rel)| abs_path(root, rel));
        let visible = clean.as_ref().is_some_and(|q| scope.is_none_or(|sc| sc.sees(&q.display().to_string(), true)));
        let (Some((root_id, root, rel)), Some(src), true) = (place, clean, visible) else {
            out.skipped.push(format!("{p}: {not_found}"));
            continue;
        };
        let shown = src.display().to_string();
        if scope.is_some_and(|sc| !sc.writes(&shown)) {
            out.skipped.push(format!("{shown}: {}", why("kein Schreibrecht", "no write permission")));
            continue;
        }
        let Some(asset) = quick_hash(&src).map(|h| asset_of(c, &h)).transpose()?.flatten() else {
            out.skipped.push(format!("{shown}: {}", why("gehört zu keiner Datei der Bibliothek – bleibt", "matches no file in the library – kept")));
            continue;
        };
        let me = FileRef { id: 0, asset, root_id, root, rel, size: std::fs::metadata(&src).map(|m| m.len() as i64).unwrap_or(0), mtime: fsops::mtime_ms(&src).unwrap_or(0) };
        let outside = others(c, &me)?;
        if let Some(sc) = scope {
            if outside.iter().any(|o| !sc.sees(&abs_path(&o.root, &o.rel).display().to_string(), true)) {
                out.skipped.push(format!("{shown}: {}", why("kein Zugriff auf alle Kopien", "no access to all copies")));
                continue;
            }
        }
        // bleibende Datei: eine eingelesene außerhalb, Byte für Byte gleich
        let mut reason = why("keine gleiche Datei außerhalb – bleibt", "no identical file outside – kept");
        let mut ok = false;
        for o in &outside {
            let op = abs_path(&o.root, &o.rel);
            if !op.exists() || fsops::same_file(&src, &op) {
                continue;
            }
            match fsops::same_content(&src, &op) {
                Ok(true) => {
                    ok = true;
                    break;
                }
                Ok(false) => reason = why("Inhalt ist nicht gleich – bleibt", "content differs – kept"),
                Err(e) => reason = format!("{}: {e}", why("Vergleich nicht möglich", "comparison failed")),
            }
        }
        if !ok {
            out.skipped.push(format!("{shown}: {reason}"));
            continue;
        }
        match trash::trash_file(c, &me, batch) {
            Ok(()) => {
                out.done += 1;
                out.bytes += me.size;
            }
            Err(e) => out.failed.push(format!("{shown}: {e}")),
        }
    }
    for &fid in files {
        let f = load(c, fid)?.filter(|f| scope.is_none_or(|sc| sc.sees(&abs_path(&f.root, &f.rel).display().to_string(), true)));
        let Some(f) = f else {
            out.skipped.push(format!("#{fid}: {not_found}"));
            continue;
        };
        let src = abs_path(&f.root, &f.rel);
        let shown = src.display().to_string();
        if let Some(sc) = scope {
            if !sc.writes(&shown) {
                out.skipped.push(format!("{shown}: {}", why("kein Schreibrecht", "no write permission")));
                continue;
            }
            // auch die anderen Kopien muss das Konto sehen (sonst stünde die Gruppe nicht in seiner Liste)
            if others(c, &f)?.iter().any(|o| !sc.sees(&abs_path(&o.root, &o.rel).display().to_string(), true)) {
                out.skipped.push(format!("{shown}: {}", why("kein Zugriff auf alle Kopien", "no access to all copies")));
                continue;
            }
        }
        if !src.exists() {
            out.skipped.push(format!("{shown}: {}", why("Datei nicht gefunden", "file not found")));
            continue;
        }
        // bleibende Datei: zuerst eine, die nicht mitgelöscht werden soll
        let mut cands = others(c, &f)?;
        cands.sort_by_key(|o| wanted.contains(&o.id));
        let mut keeper = None;
        let mut reason = why("letzte Kopie – bleibt", "last copy – kept");
        for o in &cands {
            let op = abs_path(&o.root, &o.rel);
            if !op.exists() {
                continue;
            }
            if fsops::same_file(&src, &op) {
                reason = why("ist dieselbe Datei wie eine andere Kopie – bleibt", "is the same file as another copy – kept");
                continue;
            }
            match fsops::same_content(&src, &op) {
                Ok(true) => {
                    keeper = Some(op);
                    break;
                }
                Ok(false) => reason = why("Inhalt ist nicht gleich – bleibt", "content differs – kept"),
                Err(e) => reason = format!("{}: {e}", why("Vergleich nicht möglich", "comparison failed")),
            }
        }
        if keeper.is_none() {
            out.skipped.push(format!("{shown}: {reason}"));
            continue;
        }
        match trash::trash_file(c, &f, batch) {
            Ok(()) => {
                out.done += 1;
                out.bytes += f.size;
            }
            Err(e) => out.failed.push(format!("{shown}: {e}")),
        }
    }
    crate::uflog!("doppelt", "{} Kopien in den Papierkorb ({} Bytes), {} übersprungen, {} Fehler", out.done, out.bytes, out.skipped.len(), out.failed.len());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;
    use std::fs;

    #[test]
    fn copy_names() {
        for n in ["Bild (1).jpg", "Bild - Kopie.jpg", "Bild - Kopie (2).jpg", "Kopie von Bild.jpg", "Copy of x.png", "x_copy.jpg", "x - Copy.JPG"] {
            assert!(copy_name(n), "{n}");
        }
        for n in ["IMG_2024.jpg", "Urlaub (Italien).jpg", "Kopierer.jpg", "Bild (a1).jpg", "Bild ().jpg"] {
            assert!(!copy_name(n), "{n}");
        }
        assert!(in_copy_dir("C:/Users/x/Downloads/a.jpg"));
        assert!(in_copy_dir("/srv/nas/WhatsApp Images/a.jpg"));
        assert!(!in_copy_dir("/srv/nas/Fotos/download.jpg"), "nur Ordner, nicht der Dateiname");
    }

    fn cp(path: &str, mtime: i64, locked: bool) -> Copy {
        let name = path.rsplit('/').next().unwrap().to_string();
        Copy { file: 0, path: path.into(), folder: String::new(), name, mtime, keep: false, locked, loose: path.contains("/_Duplikate/"), shared: path.contains("/Familie/").then(|| "Familie".into()) }
    }

    #[test]
    fn keeps_the_original() {
        let keep = |v: Vec<Copy>| {
            let mut v = v;
            mark_keep(&mut v);
            assert_eq!(v.iter().filter(|c| c.keep).count(), 1);
            v.into_iter().find(|c| c.keep).unwrap().path
        };
        // Download verliert gegen den Bibliotheksordner, auch wenn die Datei dort jünger ist
        assert_eq!(keep(vec![cp("/l/Download/a.jpg", 1, false), cp("/l/Fotos/2024/a.jpg", 9, false)]), "/l/Fotos/2024/a.jpg");
        // Kopie-Name verliert
        assert_eq!(keep(vec![cp("/l/F/a (1).jpg", 1, false), cp("/l/F/a.jpg", 5, false)]), "/l/F/a.jpg");
        // sonst die älteste
        assert_eq!(keep(vec![cp("/l/B/a.jpg", 5, false), cp("/l/A/a.jpg", 7, false)]), "/l/B/a.jpg");
        // gesperrte Kopie (kein Schreibrecht) bleibt – dann können alle anderen weg
        assert_eq!(keep(vec![cp("/l/F/a.jpg", 1, false), cp("/l/Download/a (1).jpg", 9, true)]), "/l/Download/a (1).jpg");
        // M7: Kopie in einer Freigabe, die auch andere sehen, bleibt vor der eigenen – auch wenn sie jünger ist und in
        // „Download“ liegt; eine zweite geteilte Kopie wird nicht vorausgewählt
        let mut v = vec![cp("/l/Anna/a.jpg", 1, false), cp("/l/Familie/Download/a.jpg", 9, false)];
        mark_keep(&mut v);
        assert!(v[1].keep && !v[0].keep);
        let mut v = vec![cp("/l/Anna/a.jpg", 1, false), cp("/l/Familie/Download/a.jpg", 9, false), cp("/l/Familie/x/a.jpg", 9, false)];
        mark_keep(&mut v);
        assert!(v[2].keep);
        assert_eq!(v.iter().map(preselected).collect::<Vec<_>>(), vec![true, false, false]);
    }

    #[test]
    fn trash_only_true_copies_and_never_the_last() {
        let base = std::env::temp_dir().join(format!("uf-dups-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let lib = base.join("lib");
        for d in ["Fotos", "Download", "B"] {
            fs::create_dir_all(lib.join(d)).unwrap();
        }
        // gleiche Größe, gleicher Anfang und gleiches Ende, aber in der Mitte anders: der Schnell-Hash hält sie für
        // gleich – löschen darf Unforget sie trotzdem nicht
        let big: Vec<u8> = (0..700_000u32).map(|i| (i % 253) as u8).collect();
        let mut odd = big.clone();
        odd[350_000] ^= 0xff;
        fs::write(lib.join("Fotos/a.jpg"), &big).unwrap();
        fs::write(lib.join("Download/a.jpg"), &big).unwrap();
        fs::write(lib.join("B/a (1).jpg"), &odd).unwrap();
        fs::write(lib.join("Fotos/b.jpg"), b"nur einmal").unwrap();
        fs::write(lib.join("Download/b.jpg"), b"nur einmal").unwrap();
        let db = crate::db::Db::open(&base.join("t.db")).unwrap();
        let mut c = db.conn().unwrap();
        c.execute("INSERT INTO root(id, path, added) VALUES(1, ?, 0)", [lib.display().to_string()]).unwrap();
        for (id, size) in [(1, big.len() as i64), (2, 10)] {
            c.execute("INSERT INTO asset(id, hash, size, kind, ext, taken_at, day, created, updated) VALUES(?, ?, ?, 'photo', 'jpg', 0, 20240101, 0, 0)", params![id, format!("h{id}"), size]).unwrap();
        }
        let files = [(1, 1, "Fotos/a.jpg", 1), (2, 1, "Download/a.jpg", 2), (3, 1, "B/a (1).jpg", 3), (4, 2, "Fotos/b.jpg", 1), (5, 2, "Download/b.jpg", 2)];
        for (id, asset, rel, mtime) in files {
            let dir = rel.rsplit_once('/').unwrap().0;
            c.execute("INSERT INTO file(id, asset_id, root_id, rel_path, dir, size, mtime) VALUES(?,?,1,?,?,0,?)", params![id, asset, rel, dir, mtime]).unwrap();
        }
        let l = list(&c, None).unwrap();
        assert_eq!(l.groups.len(), 2);
        assert_eq!(l.groups[0].asset, 1, "größte zuerst");
        let kept: Vec<&str> = l.groups.iter().map(|g| g.copies.iter().find(|c| c.keep).unwrap().name.as_str()).collect();
        assert_eq!(kept, vec!["a.jpg", "b.jpg"]);
        assert!(l.groups[0].copies.iter().find(|c| c.keep).unwrap().path.contains("Fotos"));
        // die in der Mitte andere Datei ist keine Kopie: nicht in der Gruppe, zählt nicht (M2)
        assert_eq!(l.groups[0].copies.len(), 2, "{:?}", l.groups[0]);
        assert!(!l.groups[0].copies.iter().any(|c| c.name == "a (1).jpg"));
        assert_eq!((l.files, l.bytes), (2, big.len() as i64 + 10));

        // alle Dateien angehakt: je Foto bleibt eine; die in der Mitte andere Datei wird nicht gelöscht
        let o = trash(&mut c, &[1, 2, 3, 4, 5], &[], None, false).unwrap();
        assert_eq!(o.done, 2, "{o:?}");
        assert!(o.skipped.iter().any(|s| s.contains("a (1).jpg") && s.contains("nicht gleich")), "{o:?}");
        assert!(o.skipped.iter().any(|s| s.contains("letzte Kopie")), "{o:?}");
        let left = |c: &Connection, a: i64| -> i64 { c.query_row("SELECT COUNT(*) FROM file WHERE asset_id=?", [a], |r| r.get(0)).unwrap() };
        assert_eq!((left(&c, 1), left(&c, 2)), (2, 1));
        assert!(lib.join("B/a (1).jpg").exists());
        // Rückgängig über den Papierkorb
        let cache = crate::thumbs::Cache::new(&base.join("cache"));
        let r = trash::restore(&mut c, &cache, None, Some(o.batch)).unwrap();
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        assert_eq!((left(&c, 1), left(&c, 2)), (3, 2));
        assert!(lib.join("Fotos/a.jpg").exists() && lib.join("Download/a.jpg").exists());
        drop(c);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn same_file_twice_is_never_deleted() {
        let base = std::env::temp_dir().join(format!("uf-dups-same-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let lib = base.join("lib");
        fs::create_dir_all(lib.join("x")).unwrap();
        fs::write(lib.join("x/a.jpg"), b"ein Bild").unwrap();
        let db = crate::db::Db::open(&base.join("t.db")).unwrap();
        let mut c = db.conn().unwrap();
        // zwei Bibliotheksordner, die auf denselben Ordner zeigen (z. B. Laufwerksbuchstabe und Netzwerkpfad)
        c.execute("INSERT INTO root(id, path, added) VALUES(1, ?, 0)", [lib.display().to_string()]).unwrap();
        c.execute("INSERT INTO root(id, path, added) VALUES(2, ?, 0)", [lib.join("x").join("..").display().to_string()]).unwrap();
        c.execute("INSERT INTO asset(id, hash, size, kind, ext, taken_at, day, created, updated) VALUES(1, 'h', 8, 'photo', 'jpg', 0, 20240101, 0, 0)", []).unwrap();
        c.execute("INSERT INTO file(id, asset_id, root_id, rel_path, dir, size, mtime) VALUES(1, 1, 1, 'x/a.jpg', 'x', 8, 0)", []).unwrap();
        c.execute("INSERT INTO file(id, asset_id, root_id, rel_path, dir, size, mtime) VALUES(2, 1, 2, 'x/a.jpg', 'x', 8, 0)", []).unwrap();
        let o = trash(&mut c, &[2], &[], None, false).unwrap();
        assert_eq!(o.done, 0, "{o:?}");
        assert!(lib.join("x/a.jpg").exists());
        drop(c);
        let _ = fs::remove_dir_all(&base);
    }

    /// M1: Kopien in „_Duplikate“ (nicht eingelesen) erscheinen, sind nie die bleibende, kommen in den Papierkorb und
    /// bei „Rückgängig“ wieder nach „_Duplikate“ – ohne in die Bibliothek zu geraten
    #[test]
    fn copies_in_duplikate() {
        let base = std::env::temp_dir().join(format!("uf-dups-loose-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let lib = base.join("lib");
        for d in ["Fotos", "_Duplikate/Fotos", "_Duplikate/Allein"] {
            fs::create_dir_all(lib.join(d)).unwrap();
        }
        fs::write(lib.join("Fotos/c.jpg"), b"Bild c").unwrap();
        // älter und mit Original-Namen – bleibt trotzdem nicht
        fs::write(lib.join("_Duplikate/Fotos/c.jpg"), b"Bild c").unwrap();
        // gleicher Inhalt wie ein Foto, das nur in _Duplikate liegt: nichts zu tun
        fs::write(lib.join("_Duplikate/Allein/d.jpg"), b"Bild d").unwrap();
        fs::write(lib.join("_Duplikate/Allein/d2.jpg"), b"Bild d").unwrap();
        let db = crate::db::Db::open(&base.join("t.db")).unwrap();
        let mut c = db.conn().unwrap();
        c.execute("INSERT INTO root(id, path, added) VALUES(1, ?, 0)", [lib.display().to_string()]).unwrap();
        let qh = |p: &str| crate::hash::quick_hash(&lib.join(p)).unwrap().0;
        c.execute("INSERT INTO asset(id, hash, size, kind, ext, taken_at, day, created, updated) VALUES(1, ?, 6, 'photo', 'jpg', 0, 20240101, 0, 0)", [qh("Fotos/c.jpg")]).unwrap();
        c.execute("INSERT INTO asset(id, hash, size, kind, ext, taken_at, day, created, updated) VALUES(2, ?, 6, 'photo', 'jpg', 0, 20240101, 0, 0)", [qh("_Duplikate/Allein/d.jpg")]).unwrap();
        c.execute("INSERT INTO file(id, asset_id, root_id, rel_path, dir, size, mtime) VALUES(1, 1, 1, 'Fotos/c.jpg', 'Fotos', 6, 9)", []).unwrap();

        let l = list(&c, None).unwrap();
        assert_eq!(l.groups.len(), 1, "{l:?}");
        let g = &l.groups[0];
        assert_eq!(g.copies.len(), 2);
        let lo = g.copies.iter().find(|c| c.loose).unwrap();
        assert!(!lo.keep && lo.file == 0 && lo.path.contains("_Duplikate"));
        assert_eq!(l.files, 1);

        // Weg hinaus („..“) wird abgelehnt, das Original bleibt
        let sneaky = lib.join("_Duplikate").join("..").join("Fotos").join("c.jpg").display().to_string();
        let o = trash(&mut c, &[], &[sneaky], None, false).unwrap();
        assert_eq!(o.done, 0, "{o:?}");
        assert!(lib.join("Fotos/c.jpg").exists());
        // die Kopie in _Duplikate ohne eingelesene Datei außerhalb bleibt
        let o = trash(&mut c, &[], &[lib.join("_Duplikate/Allein/d2.jpg").display().to_string()], None, false).unwrap();
        assert_eq!(o.done, 0, "{o:?}");

        let o = trash(&mut c, &[], &[lo.path.clone()], None, false).unwrap();
        assert_eq!((o.done, o.bytes), (1, 6), "{o:?}");
        assert!(!lib.join("_Duplikate/Fotos/c.jpg").exists() && lib.join("Fotos/c.jpg").exists());
        assert!(list(&c, None).unwrap().groups.is_empty());
        let cache = crate::thumbs::Cache::new(&base.join("cache"));
        let r = trash::restore(&mut c, &cache, None, Some(o.batch)).unwrap();
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        assert!(lib.join("_Duplikate/Fotos/c.jpg").exists());
        let n: i64 = c.query_row("SELECT COUNT(*) FROM file", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "Rückgängig legt keine Bibliotheks-Datei für _Duplikate an");
        assert_eq!(list(&c, None).unwrap().groups.len(), 1);
        drop(c);
        let _ = fs::remove_dir_all(&base);
    }
}
