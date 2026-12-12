// Dokumente exportieren (0.3.0, ersetzt die Steuermappe): Dokumente eines Zeitraums und gewaehlter Arten als Kopien in
// einen Ordner oder als ZIP – mit lesbaren Dateinamen „Datum Art Absender Betrag.ext“. Ohne Steuerrechnung.
// Die Originale werden nur gelesen (geprueft kopiert, fsops.rs).
use crate::db;
use crate::fsops;
use crate::library::abs_path;
use crate::organize::{sanitize, Report, RunState};
use anyhow::{bail, Result};
use chrono::{Local, TimeZone};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Opts {
    pub target: String,
    /// Zeitraum [from, to) in ms (Dokumentdatum); 0/0 = alle
    pub from: i64,
    pub to: i64,
    /// z. B. "2026-Q3", "2026-07", "2026" – im Namen des Ordners bzw. der ZIP
    pub label: String,
    /// welche Arten ("" = ohne Art); leer = alle
    pub kinds: Vec<String>,
    /// true = eine ZIP-Datei statt eines Ordners
    pub zip: bool,
    pub lang: String,
}

impl Default for Opts {
    fn default() -> Self {
        Opts { target: String::new(), from: 0, to: 0, label: String::new(), kinds: vec![], zip: false, lang: "de".into() }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub id: i64,
    pub date: i64,
    pub dtype: Option<String>,
    pub sender: Option<String>,
    pub name: String,
    pub amount: Option<f64>,
    pub currency: Option<String>,
    #[serde(skip)]
    pub src: PathBuf,
    #[serde(skip)]
    pub ext: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Preview {
    pub rows: Vec<Row>,
    pub bytes: u64,
}

/// Dokumente im Zeitraum und in den gewaehlten Arten (Angaben: Korrektur von Hand vor erkannt)
pub fn preview(c: &Connection, o: &Opts) -> Result<Preview> {
    let mut s = c.prepare(&format!(
        "SELECT a.id, a.taken_at, COALESCE(a.name,''), COALESCE(a.ext,''), a.size, {}, {}, {}, {}, r.path, f.rel_path
         FROM asset a LEFT JOIN doc d ON d.asset_id=a.id
         JOIN file f ON f.id = (SELECT id FROM file WHERE asset_id=a.id LIMIT 1) JOIN root r ON r.id=f.root_id
         WHERE a.area='documents' AND a.hidden=0 AND (?1 = 0 AND ?2 = 0 OR a.taken_at >= ?1 AND a.taken_at < ?2)
         ORDER BY a.taken_at, a.id",
        crate::docs::eff("dtype"),
        crate::docs::eff("sender"),
        crate::docs::eff("amount"),
        crate::docs::eff("currency"),
    ))?;
    let kinds: HashSet<&str> = o.kinds.iter().map(String::as_str).collect();
    let mut p = Preview::default();
    let mut rows = s.query(rusqlite::params![o.from, o.to])?;
    while let Some(r) = rows.next()? {
        let dtype: Option<String> = r.get(5)?;
        if !kinds.is_empty() && !kinds.contains(dtype.as_deref().unwrap_or("")) {
            continue;
        }
        p.bytes += r.get::<_, i64>(4)? as u64;
        p.rows.push(Row {
            id: r.get(0)?,
            date: r.get(1)?,
            dtype,
            sender: r.get(6)?,
            name: r.get(2)?,
            ext: r.get(3)?,
            amount: r.get(7)?,
            currency: r.get(8)?,
            src: abs_path(&r.get::<_, String>(9)?, &r.get::<_, String>(10)?),
        });
    }
    Ok(p)
}

fn day(ms: i64) -> String {
    Local.timestamp_millis_opt(ms).single().map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

/// Lesbarer Dateiname ohne Endung: „2024-03-12 Rechnung Musterwerk 123,45“
pub fn readable_stem(row: &Row, en: bool) -> String {
    let kind = row.dtype.as_deref().map(|k| crate::organize::doc_kind_words(Some(k), if en { "en" } else { "de" }).0).unwrap_or("");
    let amount = row.amount.map(|a| { let s = format!("{a:.2}"); if en { s } else { s.replace('.', ",") } }).unwrap_or_default();
    let who: String = row.sender.as_deref().unwrap_or("").chars().take(40).collect();
    let stem = sanitize(&format!("{} {} {} {}", day(row.date), kind, who.trim(), amount).split_whitespace().collect::<Vec<_>>().join(" "));
    if stem.trim().is_empty() { sanitize(&row.name) } else { stem }
}

/// Schreiben: <Ziel>/<Dokumente Zeitraum>/<Datum Art Absender Betrag>.<ext> bzw. <Ziel>/<Dokumente Zeitraum>.zip
pub fn export(db: &db::Db, o: &Opts, cancel: &AtomicBool, report: Report) -> Result<RunState> {
    let t0 = std::time::Instant::now();
    if o.target.trim().is_empty() {
        bail!("Kein Zielordner gewählt");
    }
    let c = db.conn()?;
    let p = preview(&c, o)?;
    drop(c);
    let en = o.lang == "en";
    let word = if en { "Documents" } else { "Dokumente" };
    let base_name = sanitize(&if o.label.trim().is_empty() { word.to_string() } else { format!("{word} {}", o.label.trim()) });
    let target = PathBuf::from(o.target.trim());
    // nie etwas ueberschreiben: „… (2)“
    let free = |ext: &str| {
        let mut n = 1;
        loop {
            let name = if n == 1 { format!("{base_name}{ext}") } else { format!("{base_name} ({n}){ext}") };
            let p = target.join(name);
            if !p.exists() && !p.with_extension("").exists() {
                return p;
            }
            n += 1;
        }
    };
    let zip_path = if o.zip { Some(free(".zip")) } else { None };
    // ZIP: erst in einen Ordner daneben (eigene, gerade erstellte Kopien), dann packen und diesen Ordner wieder entfernen
    let dir = match &zip_path {
        Some(z) => z.with_extension(""),
        None => free(""),
    };
    let mut st = RunState { running: true, task: "docexport".into(), total: p.rows.len(), ..Default::default() };
    report(&st);
    let mut taken: HashSet<String> = HashSet::new();
    for row in &p.rows {
        if cancel.load(Ordering::Relaxed) {
            st.cancelled = true;
            break;
        }
        let stem = readable_stem(row, en);
        let ext = if row.ext.is_empty() { String::new() } else { format!(".{}", row.ext.to_lowercase()) };
        let mut name = format!("{stem}{ext}");
        let mut k = 2;
        while !taken.insert(name.to_lowercase()) {
            name = format!("{stem} ({k}){ext}");
            k += 1;
        }
        match fsops::copy_verified(&row.src, &dir.join(&name)) {
            Ok(b) => {
                st.copied += 1;
                st.bytes += b;
            }
            Err(e) => {
                st.errors += 1;
                st.failed.push((row.src.display().to_string(), e.to_string()));
            }
        }
        st.done += 1;
        st.secs = t0.elapsed().as_secs_f64();
        report(&st);
    }
    if !st.cancelled && st.copied > 0 {
        match &zip_path {
            Some(z) => {
                zip_dir(&dir, z)?;
                remove_own_copies(&dir)?;
                st.log = Some(z.display().to_string());
            }
            None => st.log = Some(dir.display().to_string()),
        }
    } else if zip_path.is_some() && dir.exists() {
        let _ = remove_own_copies(&dir);
    }
    st.running = false;
    st.secs = t0.elapsed().as_secs_f64();
    report(&st);
    Ok(st)
}

/// Den Zwischenordner der ZIP entfernen: nur Dateien direkt darin (die eben erstellten Kopien), dann den leeren Ordner
fn remove_own_copies(dir: &Path) -> Result<()> {
    for e in std::fs::read_dir(dir)?.flatten() {
        if e.path().is_file() {
            std::fs::remove_file(e.path())?;
        }
    }
    std::fs::remove_dir(dir)?;
    Ok(())
}

/// Ordner als ZIP (Pfade relativ, mit „/“)
fn zip_dir(dir: &Path, dst: &Path) -> Result<()> {
    use std::io::Write;
    let f = std::fs::File::create(dst)?;
    let mut z = zip::ZipWriter::new(f);
    let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut ents: Vec<_> = std::fs::read_dir(dir)?.flatten().filter(|e| e.path().is_file()).collect();
    ents.sort_by_key(|e| e.file_name());
    for e in ents {
        z.start_file(e.file_name().to_string_lossy().to_string(), opt)?;
        z.write_all(&std::fs::read(e.path())?)?;
    }
    z.finish()?;
    Ok(())
}
