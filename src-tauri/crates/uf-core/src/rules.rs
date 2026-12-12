// Nach einem Ausschnitt finden und ordnen: Text oder Logo aus einem Dokument markieren, alle Dokumente damit finden,
// als gespeicherte Suche merken und auf Wunsch als Regel (Absender/Art) auch fuer neue Dokumente anwenden.
// Text: Vergleich im gelesenen Text (ohne Gross/Klein, Umlaute, Zeilenumbrueche). Logo: Bildmerkmale (SigLIP) des
// Ausschnitts gegen Kacheln aus dem oberen Drittel der ersten Seite jedes Dokuments (doc_tile).
// Regeln wirken auf die erkannten Angaben; Korrekturen von Hand haben weiter Vorrang.
use crate::clip;
use crate::db::{self, Db};
use crate::facts::{fold, Facts, TYPES};
use crate::thumbs::Cache;
use anyhow::{anyhow, Result};
pub use image::RgbImage;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Version der Kacheln (hoeher = neu rechnen)
pub const TILE_VER: i64 = 1;
/// Grenzen fuer „gleiches Logo“ (Aehnlichkeit Ausschnitt zu bester Kachel), bestimmt mit examples/logo_test.rs:
/// beim Suchen darf etwas Falsches dabei sein (man sieht die Treffer), automatische Regeln muessen sicher sein
pub const LOGO_MIN: f32 = 0.85;
pub const LOGO_RULE_MIN: f32 = 0.88;

// ---------- Bilder ----------
/// Seite als Bild (PDF: gerechnet und im Cache, Bilder: Ansicht); Word/Tabellen haben keine
pub fn page_rgb(db: &Db, cache: &Cache, id: i64, page: usize) -> Result<RgbImage> {
    let p = crate::docs::page_image(db, cache, id, page)?;
    Ok(image::open(p)?.to_rgb8())
}

/// Seite wie in der Datei (ohne die Drehung der Anzeige)
pub fn page_rgb_raw(db: &Db, cache: &Cache, id: i64, page: usize) -> Result<RgbImage> {
    let p = crate::docs::page_raw_path(db, cache, id, page)?;
    Ok(image::open(p)?.to_rgb8())
}

/// Ausschnitt; rect = [x, y, Breite, Hoehe] relativ 0..1
pub fn crop(img: &RgbImage, rect: [f64; 4]) -> Result<RgbImage> {
    let (w, h) = (img.width() as f64, img.height() as f64);
    let x = (rect[0].clamp(0.0, 1.0) * w) as u32;
    let y = (rect[1].clamp(0.0, 1.0) * h) as u32;
    let cw = ((rect[2].clamp(0.0, 1.0) * w) as u32).min(img.width().saturating_sub(x));
    let ch = ((rect[3].clamp(0.0, 1.0) * h) as u32).min(img.height().saturating_sub(y));
    if cw < 8 || ch < 8 {
        return Err(anyhow!("Ausschnitt ist zu klein"));
    }
    Ok(image::imageops::crop_imm(img, x, y, cw, ch).to_image())
}

/// Auf ein weisses Quadrat legen (das Modell rechnet quadratisch; breite Logos sollen nicht abgeschnitten werden)
pub fn square(img: &RgbImage) -> RgbImage {
    let n = (img.width().max(img.height()) as f32 * 1.1) as u32;
    let mut bg = RgbImage::from_pixel(n, n, image::Rgb([255, 255, 255]));
    image::imageops::replace(&mut bg, img, ((n - img.width()) / 2) as i64, ((n - img.height()) / 2) as i64);
    bg
}

/// Quadratische Kacheln aus dem oberen Drittel (dort sitzen Logos): zwei Groessen, ueberlappend
pub fn tiles(img: &RgbImage) -> Vec<RgbImage> {
    let (w, h) = img.dimensions();
    let band = h / 3;
    let mut out = Vec::new();
    for (size, step) in [(0.33f32, 0.165f32), (0.2, 0.15)] {
        let s = (w as f32 * size) as u32;
        let st = ((w as f32 * step) as u32).max(1);
        if s < 16 || s > h {
            continue;
        }
        let mut y = 0;
        while y == 0 || y + s <= band.max(s) {
            let mut x = 0;
            while x + s <= w {
                out.push(image::imageops::crop_imm(img, x, y, s, s).to_image());
                x += st;
            }
            y += st;
        }
    }
    out
}

/// Text im Ausschnitt lesen: kleine Ausschnitte vergroessern, mit weissem Rand (die Zeilensuche braucht etwas Platz)
pub fn read_text(ocr: &mut crate::ocr::Ocr, img: &RgbImage) -> Result<String> {
    let k = if img.width() < 900 { 2 } else { 1 };
    let big = image::imageops::resize(img, img.width() * k, img.height() * k, image::imageops::FilterType::CatmullRom);
    let mut bg = RgbImage::from_pixel(big.width() + 64, big.height() + 64, image::Rgb([255, 255, 255]));
    image::imageops::replace(&mut bg, &big, 32, 32);
    let p = ocr.read(&image::DynamicImage::ImageRgb8(bg))?;
    Ok(p.text.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Kacheln eines Dokuments speichern
pub fn store_tiles(c: &Connection, asset: i64, model: &str, embs: &[Vec<f32>]) -> Result<()> {
    c.execute("DELETE FROM doc_tile WHERE asset_id=?", [asset])?;
    for (i, e) in embs.iter().enumerate() {
        c.execute("INSERT INTO doc_tile(asset_id, idx, model, emb) VALUES(?1,?2,?3,?4)", params![asset, i as i64, model, clip::to_blob(e)])?;
    }
    Ok(())
}

/// Dokumente mit aehnlichem Logo: (id, Aehnlichkeit der besten Kachel), beste zuerst
pub fn find_logo(c: &Connection, model: &str, q: &[f32], min: f32) -> Result<Vec<(i64, f32)>> {
    let mut best: HashMap<i64, f32> = HashMap::new();
    let mut s = c.prepare(
        "SELECT t.asset_id, t.emb FROM doc_tile t JOIN asset a ON a.id=t.asset_id
         WHERE t.model=? AND a.area='documents' AND a.hidden=0",
    )?;
    let mut rows = s.query([model])?;
    while let Some(r) = rows.next()? {
        let (id, b): (i64, Vec<u8>) = (r.get(0)?, r.get(1)?);
        let e = clip::from_blob(&b);
        if e.len() != q.len() {
            continue;
        }
        let d = clip::dot(&e, q);
        let x = best.entry(id).or_insert(f32::MIN);
        *x = x.max(d);
    }
    let mut v: Vec<(i64, f32)> = best.into_iter().filter(|(_, s)| *s >= min).collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1));
    Ok(v)
}

// ---------- Text ----------
/// fuer den Vergleich: gefaltet, Leerraum (auch Zeilenumbrueche) zu einem Leerzeichen
fn plain(s: &str) -> String {
    fold(s).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Dokumente, in deren Text (oder Dateiname) der Ausschnitt-Text vorkommt
pub fn find_text(c: &Connection, text: &str) -> Result<Vec<i64>> {
    let t = plain(text);
    if t.chars().count() < 3 {
        return Err(anyhow!("Text ist zu kurz"));
    }
    let mut s = c.prepare(
        "SELECT f.rowid, f.name, f.body FROM doc_fts f JOIN asset a ON a.id=f.rowid
         WHERE a.area='documents' AND a.hidden=0 ORDER BY a.taken_at DESC",
    )?;
    let mut v = Vec::new();
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        let (id, name, body): (i64, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
        if plain(&body).contains(&t) || plain(&name).contains(&t) {
            v.push(id);
        }
    }
    Ok(v)
}

// ---------- Gespeicherte Suchen und Regeln ----------
#[derive(Serialize, Debug, Clone)]
pub struct Rule {
    pub id: i64,
    pub name: String,
    /// text | logo
    pub kind: String,
    pub text: Option<String>,
    pub sender: Option<String>,
    pub dtype: Option<String>,
    /// auch auf neue Dokumente anwenden
    pub auto: bool,
    pub count: i64,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct NewRule {
    pub name: String,
    pub kind: String,
    pub text: Option<String>,
    pub sender: Option<String>,
    pub dtype: Option<String>,
    pub auto: bool,
}

/// Regel/Suche anlegen. emb: Bildmerkmale bei kind=logo. Gibt die Nummer zurueck; danach rule_changed aufrufen.
pub fn add(c: &Connection, r: &NewRule, emb: Option<(&str, &[f32])>) -> Result<i64> {
    let name = r.name.trim();
    if name.is_empty() {
        return Err(anyhow!("Bitte einen Namen eingeben"));
    }
    match r.kind.as_str() {
        "text" if r.text.as_deref().map(|t| plain(t).chars().count() >= 3).unwrap_or(false) => {}
        "logo" if emb.is_some() => {}
        _ => return Err(anyhow!("Ausschnitt fehlt")),
    }
    if let Some(t) = r.dtype.as_deref() {
        if !TYPES.contains(&t) {
            return Err(anyhow!("unbekannte Art {t}"));
        }
    }
    let dev = crate::changes::device(c)?;
    let now = db::now_ms();
    let clean = |s: &Option<String>| s.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    c.execute(
        "INSERT INTO doc_rule(name, kind, text, emb, model, sender, dtype, auto, device, created) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        params![name, r.kind, clean(&r.text), emb.map(|(_, e)| clip::to_blob(e)), emb.map(|(m, _)| m), clean(&r.sender), r.dtype, r.auto, dev, now],
    )?;
    let id = c.last_insert_rowid();
    record(c, id)?;
    Ok(id)
}

/// fuer den Abgleich zwischen Geraeten (Schluessel: Geraet + Nummer)
fn record(c: &Connection, id: i64) -> Result<()> {
    let row = c
        .query_row("SELECT device, name, kind, text, sender, dtype, auto FROM doc_rule WHERE id=?", [id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                serde_json::json!({ "name": r.get::<_, String>(1)?, "kind": r.get::<_, String>(2)?, "text": r.get::<_, Option<String>>(3)?,
                    "sender": r.get::<_, Option<String>>(4)?, "dtype": r.get::<_, Option<String>>(5)?, "auto": r.get::<_, bool>(6)? }),
            ))
        })
        .optional()?;
    if let Some((dev, v)) = row {
        crate::changes::record(c, "doc_rule", &format!("{dev}-{id}"), Some(v))?;
    }
    Ok(())
}

pub fn list(c: &Connection) -> Result<Vec<Rule>> {
    let rows: Vec<Rule> = {
        let mut s = c.prepare("SELECT id, name, kind, text, sender, dtype, auto FROM doc_rule ORDER BY name COLLATE NOCASE")?;
        let v = s
            .query_map([], |r| {
                Ok(Rule { id: r.get(0)?, name: r.get(1)?, kind: r.get(2)?, text: r.get(3)?, sender: r.get(4)?, dtype: r.get(5)?, auto: r.get(6)?, count: 0 })
            })?
            .collect::<Result<_, _>>()?;
        v
    };
    let mut out = rows;
    for r in &mut out {
        r.count = hits(c, r.id)?.len() as i64;
    }
    Ok(out)
}

/// Dokumente einer Regel/Suche
pub fn hits(c: &Connection, id: i64) -> Result<Vec<i64>> {
    let (kind, text): (String, Option<String>) =
        c.query_row("SELECT kind, text FROM doc_rule WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?.ok_or_else(|| anyhow!("unbekannte Regel {id}"))?;
    if kind == "text" {
        return find_text(c, text.as_deref().unwrap_or(""));
    }
    let mut s = c.prepare(
        "SELECT h.asset_id FROM doc_rule_hit h JOIN asset a ON a.id=h.asset_id
         WHERE h.rule_id=? AND a.area='documents' AND a.hidden=0 ORDER BY h.score DESC",
    )?;
    let v = s.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(v)
}

/// Logo-Regel gegen alle vorhandenen Kacheln pruefen
pub fn recompute_logo(c: &Connection, id: i64) -> Result<()> {
    let row: Option<(Vec<u8>, String)> = c
        .query_row("SELECT emb, model FROM doc_rule WHERE id=? AND kind='logo' AND emb IS NOT NULL", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((b, model)) = row else { return Ok(()) };
    c.execute("DELETE FROM doc_rule_hit WHERE rule_id=?", [id])?;
    for (asset, score) in find_logo(c, &model, &clip::from_blob(&b), LOGO_RULE_MIN)? {
        c.execute("INSERT OR REPLACE INTO doc_rule_hit(asset_id, rule_id, score) VALUES(?1,?2,?3)", params![asset, id, score as f64])?;
    }
    Ok(())
}

/// Neue Kacheln eines Dokuments gegen alle Logo-Regeln pruefen; true = etwas hat sich geaendert
pub fn check_logo_rules(c: &Connection, asset: i64) -> Result<bool> {
    let rules: Vec<(i64, Vec<u8>, String)> = {
        let mut s = c.prepare("SELECT id, emb, model FROM doc_rule WHERE kind='logo' AND emb IS NOT NULL")?;
        let v = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
        v
    };
    let mut changed = false;
    for (id, b, model) in rules {
        let q = clip::from_blob(&b);
        let mut best = f32::MIN;
        let mut s = c.prepare("SELECT emb FROM doc_tile WHERE asset_id=? AND model=?")?;
        let mut rows = s.query(params![asset, model])?;
        while let Some(r) = rows.next()? {
            let e = clip::from_blob(&r.get::<_, Vec<u8>>(0)?);
            if e.len() == q.len() {
                best = best.max(clip::dot(&e, &q));
            }
        }
        if best >= LOGO_RULE_MIN {
            c.execute("INSERT OR REPLACE INTO doc_rule_hit(asset_id, rule_id, score) VALUES(?1,?2,?3)", params![asset, id, best as f64])?;
            changed = true;
        }
    }
    Ok(changed)
}

/// Regeln auf die erkannten Angaben eines Dokuments anwenden (spaetere Regeln gewinnen)
pub fn apply(c: &Connection, asset: i64, body: &str, f: &mut Facts) -> Result<()> {
    let rules: Vec<(i64, String, Option<String>, Option<String>, Option<String>)> = {
        let mut s = c.prepare("SELECT id, kind, text, sender, dtype FROM doc_rule WHERE auto=1 AND (sender IS NOT NULL OR dtype IS NOT NULL) ORDER BY id")?;
        let v = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<Result<_, _>>()?;
        v
    };
    if rules.is_empty() {
        return Ok(());
    }
    let text = plain(body);
    for (id, kind, t, sender, dtype) in rules {
        let hit = if kind == "text" {
            t.as_deref().map(|t| text.contains(&plain(t))).unwrap_or(false)
        } else {
            c.query_row("SELECT 1 FROM doc_rule_hit WHERE asset_id=? AND rule_id=?", params![asset, id], |_| Ok(())).optional()?.is_some()
        };
        if !hit {
            continue;
        }
        if sender.is_some() {
            f.sender = sender;
        }
        if let Some(d) = dtype {
            if let Some(k) = TYPES.iter().find(|k| **k == d) {
                f.dtype = Some(k);
            }
        }
    }
    Ok(())
}

/// Regel loeschen
pub fn delete(c: &Connection, id: i64) -> Result<()> {
    let dev: Option<String> = c.query_row("SELECT device FROM doc_rule WHERE id=?", [id], |r| r.get(0)).optional()?;
    c.execute("DELETE FROM doc_rule WHERE id=?", [id])?;
    if let Some(d) = dev {
        crate::changes::record(c, "doc_rule", &format!("{d}-{id}"), None)?;
    }
    Ok(())
}
