// Inhaltssuche: Bilder und Suchtexte als Merkmale im selben Raum (CLIP / SigLIP), mehrsprachig.
// Ein Modell ist ein Ordner mit clip.json (Beschreibung), Bild- und Textmodell (ONNX) und tokenizer.json.
// Gesucht wird der Ordner zuerst im Datenordner, dann neben dem Programm – so kann das Modell
// fest im Installer liegen oder spaeter als Zusatzpaket nachgeladen werden, ohne dass sich der Code aendert.
use anyhow::{anyhow, bail, Context, Result};
use image::{imageops::FilterType, RgbImage};
use ort::session::Session;
use ort::value::{Tensor, TensorElementType, ValueType};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use crate::faces::Device;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Spec {
    /// Kennung (Version) – gespeicherte Merkmale gelten nur fuer genau dieses Modell
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default = "d_vision")]
    pub vision: String,
    #[serde(default = "d_text")]
    pub text: String,
    #[serde(default = "d_tok")]
    pub tokenizer: String,
    /// Kantenlaenge des Bildes fuer das Modell
    pub size: u32,
    /// "squash" = auf size×size ziehen, "crop" = kurze Seite auf size, Mitte ausschneiden
    pub resize: String,
    /// "bilinear" oder "bicubic"
    pub filter: String,
    pub mean: [f32; 3],
    pub std: [f32; 3],
    /// Laenge der Texteingabe; mit pad_fixed wird immer auf diese Laenge aufgefuellt
    pub text_len: usize,
    #[serde(default)]
    pub pad_fixed: bool,
    #[serde(default)]
    pub pad_id: i64,
    /// Suchtext klein schreiben (SigLIP wurde so trainiert)
    #[serde(default)]
    pub lower: bool,
    /// Ausgaenge (leer = erster Ausgang)
    #[serde(default)]
    pub vision_out: String,
    #[serde(default)]
    pub text_out: String,
    /// "mean" = Mittelwert ueber die Woerter (sentence-transformers), sonst fertiger Ausgang
    #[serde(default)]
    pub pool: String,
    /// Lineare Abbildung nach dem Mittelwert (safetensors, Gewicht [out, in], ohne Bias)
    #[serde(default)]
    pub dense: String,
    /// Vorsatz fuer Suchtexte, z. B. "ein Foto von " (leer = keiner)
    #[serde(default)]
    pub prompt: String,
}
fn d_vision() -> String { "vision.onnx".into() }
fn d_text() -> String { "text.onnx".into() }
fn d_tok() -> String { "tokenizer.json".into() }

impl Spec {
    pub fn load(dir: &Path) -> Result<Spec> {
        let s = std::fs::read_to_string(dir.join("clip.json")).with_context(|| format!("{}", dir.join("clip.json").display()))?;
        Ok(serde_json::from_str(&s)?)
    }
}

/// Name des eingebauten Modellordners
pub const MODEL: &str = "siglip2";

/// Modellordner suchen: in den angegebenen Orten der Reihe nach (Datenordner zuerst, dann Programm)
pub fn find_model(places: &[PathBuf]) -> Option<PathBuf> {
    places.iter().map(|d| d.join(MODEL)).find(|d| d.join("clip.json").is_file())
}

fn session(path: &Path, threads: usize, dev: Device) -> Result<Session> {
    let e = |x: ort::Error<ort::session::builder::SessionBuilder>| anyhow!("ONNX Runtime: {x}");
    let b = Session::builder(crate::faces::env()?).map_err(|x| anyhow!("ONNX Runtime: {x}"))?;
    let mut b = match dev {
        Device::Cpu => b.with_intra_threads(threads.max(1)).map_err(e)?,
        Device::Gpu(id) => crate::platform::gpu_provider(b, id)?,
    };
    b.commit_from_file(path).map_err(|x| anyhow!("ONNX Runtime {}: {x}", path.display()))
}

/// Merkmale kompakt speichern (fp16, 768 Werte = 1,5 KB je Foto)
pub fn to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| half::f16::from_f32(*x).to_le_bytes()).collect()
}

pub fn from_blob(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(2).map(|c| half::f16::from_le_bytes([c[0], c[1]]).to_f32()).collect()
}

fn int_type(s: &Session, name: &str) -> Option<TensorElementType> {
    s.inputs().iter().find(|o| o.name() == name).and_then(|o| match o.dtype() {
        ValueType::Tensor { ty, .. } => Some(*ty),
        _ => None,
    })
}

/// Bildteil: rechnet Merkmale fuer Bilder
pub struct Vision {
    s: Session,
    spec: Spec,
    input: String,
    single: bool,
}

impl Vision {
    pub fn new(dir: &Path, threads: usize, dev: Device) -> Result<Vision> {
        let spec = Spec::load(dir)?;
        let s = session(&dir.join(&spec.vision), threads, dev)?;
        let input = s.inputs().first().map(|o| o.name().to_string()).ok_or_else(|| anyhow!("Bildmodell ohne Eingang"))?;
        Ok(Vision { s, spec, input, single: false })
    }

    pub fn spec(&self) -> &Spec { &self.spec }

    /// Bild vorbereiten (CHW, normalisiert)
    pub fn prepare(&self, img: &RgbImage) -> Vec<f32> {
        let n = self.spec.size;
        let f = if self.spec.filter == "bicubic" { FilterType::CatmullRom } else { FilterType::Triangle };
        let r = if self.spec.resize == "crop" {
            let (w, h) = img.dimensions();
            let k = n as f32 / w.min(h) as f32;
            let (nw, nh) = (((w as f32 * k).round() as u32).max(n), ((h as f32 * k).round() as u32).max(n));
            let big = image::imageops::resize(img, nw, nh, f);
            image::imageops::crop_imm(&big, (nw - n) / 2, (nh - n) / 2, n, n).to_image()
        } else {
            image::imageops::resize(img, n, n, f)
        };
        let px = (n * n) as usize;
        let mut t = vec![0f32; 3 * px];
        for (i, p) in r.pixels().enumerate() {
            for c in 0..3 {
                t[c * px + i] = (p[c] as f32 / 255.0 - self.spec.mean[c]) / self.spec.std[c];
            }
        }
        t
    }

    /// Merkmale fuer mehrere vorbereitete Bilder (normiert auf Laenge 1)
    pub fn embed(&mut self, batch: &[Vec<f32>]) -> Result<Vec<Vec<f32>>> {
        if batch.len() > 1 && !self.single {
            match self.embed_n(batch) {
                Ok(v) => return Ok(v),
                Err(_) => self.single = true, // Modell mit fester Stapelgroesse 1
            }
        }
        if batch.len() > 1 {
            let mut v = Vec::with_capacity(batch.len());
            for b in batch {
                v.extend(self.embed_n(std::slice::from_ref(b))?);
            }
            return Ok(v);
        }
        self.embed_n(batch)
    }

    fn embed_n(&mut self, batch: &[Vec<f32>]) -> Result<Vec<Vec<f32>>> {
        let n = self.spec.size as usize;
        let mut data = Vec::with_capacity(batch.len() * 3 * n * n);
        for b in batch {
            data.extend_from_slice(b);
        }
        let t = Tensor::from_array(([batch.len(), 3, n, n], data))?;
        let out = self.s.run(ort::inputs![self.input.as_str() => t])?;
        let v = if self.spec.vision_out.is_empty() { None } else { out.get(self.spec.vision_out.as_str()) }.unwrap_or(&out[0]);
        let (shape, x) = v.try_extract_tensor::<f32>()?;
        let d = *shape.last().unwrap() as usize;
        Ok(x.chunks(d).take(batch.len()).map(|c| norm(c.to_vec())).collect())
    }
}

/// Textteil: rechnet Merkmale fuer Suchtexte
pub struct Text {
    s: Session,
    spec: Spec,
    tok: tokenizers::Tokenizer,
    dense: Option<(usize, usize, Vec<f32>)>,
}

impl Text {
    pub fn new(dir: &Path, threads: usize) -> Result<Text> {
        let spec = Spec::load(dir)?;
        let s = session(&dir.join(&spec.text), threads, Device::Cpu)?;
        if std::env::var("UF_CLIP_DEBUG").is_ok() {
            let io = |v: &[ort::value::Outlet]| v.iter().map(|o| format!("{} {:?}", o.name(), o.dtype())).collect::<Vec<_>>().join(", ");
            eprintln!("{}: Eingaenge {} | Ausgaenge {}", spec.name, io(s.inputs()), io(s.outputs()));
        }
        let tok = tokenizers::Tokenizer::from_file(dir.join(&spec.tokenizer)).map_err(|e| anyhow!("Tokenizer: {e}"))?;
        let dense = if spec.dense.is_empty() { None } else { Some(read_dense(&dir.join(&spec.dense))?) };
        Ok(Text { s, spec, tok, dense })
    }

    pub fn embed(&mut self, query: &str) -> Result<Vec<f32>> {
        let mut q = format!("{}{}", self.spec.prompt, query.trim());
        if self.spec.lower {
            q = q.to_lowercase();
        }
        let enc = self.tok.encode(q.as_str(), true).map_err(|e| anyhow!("Tokenizer: {e}"))?;
        let mut ids: Vec<i64> = enc.get_ids().iter().map(|&x| x as i64).collect();
        ids.truncate(self.spec.text_len);
        let real = ids.len();
        if self.spec.pad_fixed {
            ids.resize(self.spec.text_len, self.spec.pad_id);
        }
        let mask: Vec<i64> = (0..ids.len()).map(|i| (i < real) as i64).collect();
        let l = ids.len();
        let names: Vec<String> = self.s.inputs().iter().map(|o| o.name().to_string()).collect();
        let mut inputs: Vec<(String, ort::value::DynValue)> = Vec::new();
        for name in &names {
            let v = if name.contains("mask") { mask.clone() } else { ids.clone() };
            let dv: ort::value::DynValue = match int_type(&self.s, name) {
                Some(TensorElementType::Int32) => Tensor::from_array(([1usize, l], v.iter().map(|&x| x as i32).collect::<Vec<i32>>()))?.into_dyn(),
                _ => Tensor::from_array(([1usize, l], v))?.into_dyn(),
            };
            inputs.push((name.clone(), dv));
        }
        let out = self.s.run(inputs)?;
        let o = if self.spec.text_out.is_empty() { None } else { out.get(self.spec.text_out.as_str()) }.unwrap_or(&out[0]);
        let (shape, x) = o.try_extract_tensor::<f32>()?;
        let mut v: Vec<f32> = if self.spec.pool == "mean" {
            let h = *shape.last().unwrap() as usize;
            let mut m = vec![0f32; h];
            for t in 0..real {
                for (j, a) in m.iter_mut().enumerate() {
                    *a += x[t * h + j];
                }
            }
            m.iter_mut().for_each(|a| *a /= real.max(1) as f32);
            m
        } else {
            let d = *shape.last().unwrap() as usize;
            x[..d].to_vec()
        };
        if let Some((o, i, w)) = &self.dense {
            if v.len() != *i {
                bail!("Dense passt nicht ({} statt {i})", v.len());
            }
            v = (0..*o).map(|r| w[r * i..(r + 1) * i].iter().zip(&v).map(|(a, b)| a * b).sum()).collect();
        }
        Ok(norm(v))
    }

    /// Suchtext der Nutzer: deutsche Alltagsbegriffe zusaetzlich auf Englisch (clip_de.rs), englisch doppelt gewichtet –
    /// das Modell trifft englische Einzelwoerter deutlich besser. Ohne bekannte Woerter wie embed().
    pub fn embed_query(&mut self, query: &str) -> Result<Vec<f32>> {
        let a = self.embed(query)?;
        let Some(en) = crate::clip_de::translate(query) else { return Ok(a) };
        let b = self.embed(&en)?;
        Ok(norm(a.iter().zip(&b).map(|(x, y)| x + 2.0 * y).collect()))
    }
}

/// safetensors mit einem F32-Gewicht [out, in]
fn read_dense(p: &Path) -> Result<(usize, usize, Vec<f32>)> {
    let b = std::fs::read(p)?;
    let n = u64::from_le_bytes(b[..8].try_into()?) as usize;
    let h: serde_json::Value = serde_json::from_slice(&b[8..8 + n])?;
    let (_, t) = h.as_object().and_then(|o| o.iter().find(|(k, _)| *k != "__metadata__")).ok_or_else(|| anyhow!("Dense leer"))?;
    let shape: Vec<usize> = t["shape"].as_array().ok_or_else(|| anyhow!("Dense ohne Form"))?.iter().map(|x| x.as_u64().unwrap_or(0) as usize).collect();
    let off = &t["data_offsets"];
    let (s, e) = (off[0].as_u64().unwrap_or(0) as usize, off[1].as_u64().unwrap_or(0) as usize);
    let raw = &b[8 + n + s..8 + n + e];
    let w = raw.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    Ok((shape[0], shape[1], w))
}

pub fn norm(mut v: Vec<f32>) -> Vec<f32> {
    let l = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    v.iter_mut().for_each(|x| *x /= l);
    v
}

pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

// ---------- Suche ueber alle gespeicherten Merkmale ----------

/// Treffergrenze (an 5000 echten Fotos bestimmt, siehe tools/clip-model/README.md):
/// sicher ab HIGH, sonst wenn deutlich ueber dem Durchschnitt (K Standardabweichungen) und mindestens LOW
const HIGH: f32 = 0.10;
const LOW: f32 = 0.075;
const K: f32 = 3.0;
const MAX_HITS: usize = 3000;

/// Alle Merkmale im Speicher (fp16), damit die Suche beim Tippen schnell bleibt
#[derive(Default)]
pub struct Index {
    pub model: String,
    pub ids: Vec<i64>,
    pub dim: usize,
    data: Vec<half::f16>,
    /// Stand der Tabelle (Anzahl, groesste rowid) – zum Erkennen, ob neu geladen werden muss
    pub stamp: (i64, i64),
}

/// Treffergrenze aus der Verteilung der Ähnlichkeiten: Median + K · 1,4826 · MAD (robust; bei normal verteilten Werten
/// gleich Mittelwert + K·σ). Mittelwert und σ ließen sich von vielen Treffern verschieben: In einer kleinen Bibliothek, in
/// der 16 von 107 Fotos das Gesuchte zeigen, lagen die Treffer unter mean+3σ (M13). Median/MAD tragen bis zur Hälfte Treffer.
fn threshold(sc: &[f32]) -> f32 {
    if sc.is_empty() {
        return HIGH;
    }
    let med = |v: &mut Vec<f32>| -> f32 {
        v.sort_by(|a, b| a.total_cmp(b));
        let n = v.len();
        if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
    };
    let mut v = sc.to_vec();
    let m = med(&mut v);
    let mut dev: Vec<f32> = sc.iter().map(|x| (x - m).abs()).collect();
    let mad = med(&mut dev) * 1.4826;
    (m + K * mad).max(LOW).min(HIGH)
}

impl Index {
    pub fn stamp(c: &rusqlite::Connection, model: &str) -> Result<(i64, i64)> {
        Ok(c.query_row("SELECT COUNT(*), IFNULL(MAX(rowid),0) FROM clip WHERE model=? AND emb IS NOT NULL", [model], |r| Ok((r.get(0)?, r.get(1)?)))?)
    }

    pub fn load(c: &rusqlite::Connection, model: &str) -> Result<Index> {
        let mut ix = Index { model: model.to_string(), stamp: Index::stamp(c, model)?, ..Default::default() };
        let mut s = c.prepare("SELECT asset_id, emb FROM clip WHERE model=? AND emb IS NOT NULL")?;
        let mut rows = s.query([model])?;
        while let Some(r) = rows.next()? {
            let b: Vec<u8> = r.get(1)?;
            let d = b.len() / 2;
            if ix.dim == 0 {
                ix.dim = d;
            }
            if d != ix.dim {
                continue;
            }
            ix.ids.push(r.get(0)?);
            ix.data.extend(b.chunks_exact(2).map(|c| half::f16::from_le_bytes([c[0], c[1]])));
        }
        Ok(ix)
    }

    /// M23: auf den Stand der Tabelle bringen. Beim Einlesen kommen laufend Merkmale dazu – dann nur die neuen
    /// anhaengen statt alles neu zu laden (die rowid ist die Foto-Nummer, neue kommen also nicht nur am Ende).
    /// Ist ein bekanntes Foto weg oder ein anderes Modell gewaehlt: ganz neu laden. Ersetzte Merkmale desselben
    /// Fotos erkennt das (wie bisher die Kennzahl aus Anzahl und groesster Nummer) nicht.
    pub fn refresh(&mut self, c: &rusqlite::Connection, model: &str) -> Result<()> {
        use rusqlite::OptionalExtension;
        // Kennzahl wie stamp() plus Summe der Foto-Nummern (erkennt auch „eines weg, ein anderes dazu“), ein Durchlauf
        let (stamp, sum): ((i64, i64), i64) = c.query_row(
            "SELECT COUNT(*), IFNULL(MAX(rowid),0), IFNULL(SUM(asset_id),0) FROM clip WHERE model=? AND emb IS NOT NULL",
            [model],
            |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)),
        )?;
        if stamp == self.stamp && self.model == model && sum == self.ids.iter().sum::<i64>() {
            return Ok(());
        }
        if self.model != model || self.ids.is_empty() || stamp.0 < self.ids.len() as i64 {
            *self = Index::load(c, model)?;
            return Ok(());
        }
        let now: std::collections::HashSet<i64> =
            c.prepare("SELECT asset_id FROM clip WHERE model=? AND emb IS NOT NULL")?.query_map([model], |r| r.get(0))?.collect::<Result<_, _>>()?;
        if self.ids.iter().any(|i| !now.contains(i)) {
            *self = Index::load(c, model)?;
            return Ok(());
        }
        let known: std::collections::HashSet<i64> = self.ids.iter().copied().collect();
        let mut fresh: Vec<i64> = now.into_iter().filter(|i| !known.contains(i)).collect();
        fresh.sort_unstable();
        let mut s = c.prepare_cached("SELECT emb FROM clip WHERE asset_id=? AND model=? AND emb IS NOT NULL")?;
        for id in fresh {
            let Some(b): Option<Vec<u8>> = s.query_row(rusqlite::params![id, model], |r| r.get(0)).optional()? else { continue };
            if b.len() / 2 != self.dim {
                continue;
            }
            self.ids.push(id);
            self.data.extend(b.chunks_exact(2).map(|c| half::f16::from_le_bytes([c[0], c[1]])));
        }
        self.stamp = stamp;
        Ok(())
    }

    /// Aehnlichkeit jedes Fotos (in der Reihenfolge von ids) zu einem Suchtext-Merkmalsvektor
    pub fn scores(&self, q: &[f32]) -> Vec<f32> {
        use rayon::prelude::*;
        if q.len() != self.dim {
            return vec![f32::MIN; self.ids.len()];
        }
        self.data.par_chunks(self.dim).map(|e| e.iter().zip(q).map(|(a, b)| a.to_f32() * b).sum()).collect()
    }

    /// Treffer fuer einen Suchtext-Merkmalsvektor: (asset_id, Aehnlichkeit), beste zuerst
    pub fn rank(&self, q: &[f32]) -> Vec<(i64, f32)> {
        if self.ids.is_empty() || q.len() != self.dim {
            return Vec::new();
        }
        let sc = self.scores(q);
        let th = threshold(&sc);
        let mut v: Vec<(i64, f32)> = sc.iter().enumerate().filter(|(_, &s)| s >= th).map(|(i, &s)| (self.ids[i], s)).collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v.truncate(MAX_HITS);
        v
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// gleichmäßig verteilte Pseudo-Zufallszahlen (fest, damit der Test immer gleich läuft) -> Normalverteilung
    fn normal(seed: &mut u64, mean: f32, sd: f32) -> f32 {
        let mut u = || {
            *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((*seed >> 11) as f64 / (1u64 << 53) as f64).max(1e-12)
        };
        let (a, b) = (u(), u());
        mean + sd * ((-2.0 * a.ln()).sqrt() * (2.0 * std::f64::consts::PI * b).cos()) as f32
    }
    fn old(sc: &[f32]) -> f32 {
        let n = sc.len() as f32;
        let mean = sc.iter().sum::<f32>() / n;
        let sd = (sc.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / n).sqrt();
        (mean + K * sd).max(LOW).min(HIGH)
    }

    /// M13: Schwelle der Inhaltssuche – große Bibliothek wie bisher, kleine mit vielen Treffern findet sie jetzt
    #[test]
    fn threshold_robust() {
        let mut s = 7u64;
        // große Bibliothek: 5000 ohne Bezug, 30 Treffer
        let mut big: Vec<f32> = (0..5000).map(|_| normal(&mut s, 0.040, 0.012)).collect();
        let hits: Vec<f32> = (0..30).map(|_| normal(&mut s, 0.095, 0.006)).collect();
        big.extend(&hits);
        let th = threshold(&big);
        let found = hits.iter().filter(|&&x| x >= th).count();
        let fp = big[..5000].iter().filter(|&&x| x >= th).count();
        assert!(found >= 28, "große Bibliothek: {found} von 30 gefunden (Schwelle {th})");
        assert!(fp <= 10, "große Bibliothek: {fp} Fehltreffer");
        assert!((th - old(&big)).abs() < 0.01, "große Bibliothek etwa wie bisher: {th} / {}", old(&big));
        // kleine Testbibliothek wie im Prüfdurchgang gemessen („Menschen“: Rest um 0,04, die 16 Crew-Bilder um 0,09)
        let mut small: Vec<f32> = (0..91).map(|_| normal(&mut s, 0.040, 0.010)).collect();
        let hits: Vec<f32> = (0..16).map(|_| normal(&mut s, 0.090, 0.003)).collect();
        small.extend(&hits);
        let found = hits.iter().filter(|&&x| x >= threshold(&small)).count();
        let found_old = hits.iter().filter(|&&x| x >= old(&small)).count();
        assert!(found >= 12, "kleine Bibliothek: {found} von 16 (bisher {found_old})");
        assert!(found_old < found, "bisher weniger: {found_old}");
        // nichts Passendes: (fast) keine Treffer
        let none: Vec<f32> = (0..5000).map(|_| normal(&mut s, 0.040, 0.012)).collect();
        assert!(none.iter().filter(|&&x| x >= threshold(&none)).count() <= 10);
        assert_eq!(threshold(&[]), HIGH);
    }

    /// M23: Nachladen beim Einlesen ergibt immer denselben Index wie ganz neu laden (neue Fotos auch mit kleinerer
    /// Nummer, geloeschte, anderes Modell)
    #[test]
    fn refresh_equals_load() {
        let dir = std::env::temp_dir().join(format!("uf-cliprefresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db = crate::db::Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        for id in 1..=40i64 {
            c.execute("INSERT INTO asset(id, hash, size, kind, taken_at, day, created, updated) VALUES(?1, ?1, 1, 'photo', 0, 20240101, 0, 0)", [id]).unwrap();
        }
        let emb = |id: i64| -> Vec<u8> { (0..4).flat_map(|k| half::f16::from_f32((id * 10 + k) as f32 / 1000.0).to_le_bytes()).collect() };
        let put = |id: i64, model: &str| {
            c.execute("INSERT OR REPLACE INTO clip(asset_id, model, emb) VALUES(?1, ?2, ?3)", rusqlite::params![id, model, emb(id)]).unwrap();
        };
        let norm = |ix: &Index| {
            let mut v: Vec<(i64, Vec<u16>)> = ix.ids.iter().enumerate().map(|(i, &id)| (id, ix.data[i * ix.dim..(i + 1) * ix.dim].iter().map(|x| x.to_bits()).collect())).collect();
            v.sort();
            (ix.model.clone(), ix.dim, v)
        };
        for id in [10, 20, 30] {
            put(id, "m1");
        }
        let mut ix = Index::default();
        ix.refresh(&c, "m1").unwrap();
        assert_eq!(norm(&ix), norm(&Index::load(&c, "m1").unwrap()));
        // neue, auch mit kleinerer Nummer als die groesste bekannte
        for id in [5, 25, 35, 1] {
            put(id, "m1");
        }
        ix.refresh(&c, "m1").unwrap();
        assert_eq!(ix.ids.len(), 7);
        assert_eq!(norm(&ix), norm(&Index::load(&c, "m1").unwrap()));
        // gleich bleibt gleich
        ix.refresh(&c, "m1").unwrap();
        assert_eq!(ix.ids.len(), 7);
        // geloescht + neu (gleiche Anzahl)
        c.execute("DELETE FROM clip WHERE asset_id=20", []).unwrap();
        put(15, "m1");
        ix.refresh(&c, "m1").unwrap();
        assert_eq!(norm(&ix), norm(&Index::load(&c, "m1").unwrap()));
        assert!(!ix.ids.contains(&20) && ix.ids.contains(&15));
        // anderes Modell
        put(2, "m2");
        put(3, "m2");
        ix.refresh(&c, "m2").unwrap();
        assert_eq!(norm(&ix), norm(&Index::load(&c, "m2").unwrap()));
        assert_eq!(ix.ids.len(), 2);
        // nicht lesbare Fotos (emb NULL) zaehlen nicht mit, auch nicht ueber den Index
        c.execute("INSERT OR REPLACE INTO clip(asset_id, model, emb) VALUES(4, 'm2', NULL)", []).unwrap();
        ix.refresh(&c, "m2").unwrap();
        assert_eq!(ix.ids.len(), 2);
        assert_eq!(Index::stamp(&c, "m2").unwrap().0, 2);
        // M23 rc.6: die Pruefabfragen lesen nur den Index clip_ok, nicht die Tabelle mit den Merkmalen
        for q in [
            "SELECT COUNT(*), IFNULL(MAX(rowid),0), IFNULL(SUM(asset_id),0) FROM clip WHERE model=? AND emb IS NOT NULL",
            "SELECT asset_id FROM clip WHERE model=? AND emb IS NOT NULL",
        ] {
            let plan: String = c
                .prepare(&format!("EXPLAIN QUERY PLAN {q}"))
                .unwrap()
                .query_map(["m2"], |r| r.get::<_, String>(3))
                .unwrap()
                .map(|r| r.unwrap())
                .collect::<Vec<_>>()
                .join(" | ");
            assert!(plan.contains("INDEX clip_ok"), "{q}: {plan}");
        }
        drop(c);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}