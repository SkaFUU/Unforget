// Fotos und Videos bearbeiten: Drehen (verlustfrei, je Format passend – siehe orient.rs), Zuschneiden (Metadaten wie
// Aufnahmedatum und GPS werden uebernommen) und das Datum von Hand (nur in der Datenbank).
// Vor der ersten Aenderung einer Datei kommt eine Sicherung des Originals in den Papierkorb (trash.rs, Art "backup").
// Das Aenderungsdatum der Datei bleibt, wie es war. Gesichtsrahmen werden mitgedreht bzw. -verschoben; danach werden
// die Gesichter neu erkannt und die Namen ueber die Lage uebertragen (index::store_faces).
use crate::db::now_ms;
use crate::library::abs_path;
use crate::orient::{self, Change};
use crate::{dates, fsops, hash, meta, thumbs, trash};
use anyhow::{anyhow, bail, Result};
use image::DynamicImage;
use rusqlite::{params, Connection, OptionalExtension};
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

// ---------- EXIF-Ausrichtung ----------
/// Punkt (0..1) im gespeicherten Bild -> Punkt im angezeigten Bild bei EXIF-Ausrichtung o
pub fn disp(o: u16, x: f64, y: f64) -> (f64, f64) {
    match o {
        2 => (1.0 - x, y),
        3 => (1.0 - x, 1.0 - y),
        4 => (x, 1.0 - y),
        5 => (y, x),
        6 => (1.0 - y, x),
        7 => (1.0 - y, 1.0 - x),
        8 => (y, 1.0 - x),
        _ => (x, y),
    }
}
#[cfg(test)]
fn inv(o: u16) -> u16 {
    match o {
        6 => 8,
        8 => 6,
        x => x,
    }
}
/// Ausrichtung nach einer Drehung um 90° (im Uhrzeigersinn: cw)
pub fn rotated(o: u16, cw: bool) -> u16 {
    reoriented(o, &|x, y| if cw { (1.0 - y, x) } else { (y, 1.0 - x) })
}
/// Ausrichtung, die das angezeigte Bild zusaetzlich mit f abbildet (Drehung/Spiegelung um Vielfache von 90°)
pub fn reoriented(o: u16, f: &dyn Fn(f64, f64) -> (f64, f64)) -> u16 {
    let pts = [(0.1, 0.2), (0.7, 0.4), (0.3, 0.9)];
    (1..=8u16)
        .find(|&n| pts.iter().all(|&(x, y)| {
            let a = disp(n, x, y);
            let (bx, by) = disp(o.clamp(1, 8), x, y);
            let b = f(bx, by);
            (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
        }))
        .unwrap_or(1)
}
/// Lineare Abbildung der Bildkoordinaten (0..1): x' = a·x + b·y + c, y' = d·x + e·y + f.
/// Die Sicherung im Papierkorb merkt sich, wie das aktuelle Bild aus dem Original entstanden ist.
pub type Xf = [f64; 6];
pub const XF_ID: Xf = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
pub fn xf_rot(cw: bool) -> Xf {
    if cw { [0.0, -1.0, 1.0, 1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0, -1.0, 0.0, 1.0] }
}
pub fn xf_crop(r: [f64; 4]) -> Xf {
    [1.0 / r[2], 0.0, -r[0] / r[2], 0.0, 1.0 / r[3], -r[1] / r[3]]
}
pub fn xf_apply(t: &Xf, x: f64, y: f64) -> (f64, f64) {
    (t[0] * x + t[1] * y + t[2], t[3] * x + t[4] * y + t[5])
}
/// erst a, dann b
pub fn xf_then(a: &Xf, b: &Xf) -> Xf {
    [
        b[0] * a[0] + b[1] * a[3],
        b[0] * a[1] + b[1] * a[4],
        b[0] * a[2] + b[1] * a[5] + b[2],
        b[3] * a[0] + b[4] * a[3],
        b[3] * a[1] + b[4] * a[4],
        b[3] * a[2] + b[4] * a[5] + b[5],
    ]
}
pub fn xf_inv(t: &Xf) -> Xf {
    let det = t[0] * t[4] - t[1] * t[3];
    if det.abs() < 1e-12 {
        return XF_ID;
    }
    let (a, b, d, e) = (t[4] / det, -t[1] / det, -t[3] / det, t[0] / det);
    [a, b, -(a * t[2] + b * t[5]), d, e, -(d * t[2] + e * t[5])]
}

/// Rechteck (x, y, w, h; 0..1) mit einer Punkt-Abbildung umrechnen
fn map_box(b: [f64; 4], f: &dyn Fn(f64, f64) -> (f64, f64)) -> [f64; 4] {
    let (a, c) = (f(b[0], b[1]), f(b[0] + b[2], b[1] + b[3]));
    let (x0, x1) = (a.0.min(c.0), a.0.max(c.0));
    let (y0, y1) = (a.1.min(c.1), a.1.max(c.1));
    [x0, y0, x1 - x0, y1 - y0]
}

// ---------- gemeinsame Teile ----------
pub(crate) struct FileRow {
    pub root_id: i64,
    pub root: String,
    pub rel: String,
}
fn files_of(c: &Connection, asset: i64) -> Result<Vec<FileRow>> {
    let mut s = c.prepare("SELECT f.root_id, r.path, f.rel_path FROM file f JOIN root r ON r.id=f.root_id WHERE f.asset_id=? ORDER BY f.id")?;
    let v = s
        .query_map([asset], |r| Ok(FileRow { root_id: r.get(0)?, root: r.get(1)?, rel: r.get(2)? }))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(v.into_iter().filter(|f| abs_path(&f.root, &f.rel).exists()).collect())
}

fn mtime_of(p: &Path) -> Option<std::time::SystemTime> {
    fs::metadata(p).ok()?.modified().ok()
}
fn set_mtime(p: &Path, t: Option<std::time::SystemTime>) {
    if let (Some(t), Ok(f)) = (t, OpenOptions::new().write(true).open(p)) {
        let _ = f.set_modified(t);
    }
}

/// Datenbank nach einer Aenderung der Datei nachfuehren: neuer Hash, Ausrichtung, Groesse; Vorschau und Inhaltssuche
/// neu berechnen lassen. Gesichter: vorhandene bleiben samt Namen (Rahmen umgerechnet, Ausschnitte neu aus dem Bild,
/// ganz herausgeschnittene fallen weg) – neu erkannt wird nur, wenn das Foto noch keine Gesichter hatte (z. B. war es
/// quer abgelegt). So gehen Namen auch nicht verloren, wenn man versehentlich in die falsche Richtung dreht.
pub(crate) fn refresh(c: &Connection, cache: &thumbs::Cache, asset: i64, f: &FileRow, faces: Option<&dyn Fn(f64, f64) -> (f64, f64)>) -> Result<()> {
    let p = abs_path(&f.root, &f.rel);
    let (h, size) = hash::quick_hash(&p)?;
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let m = meta::read(&p, meta::is_video_ext(&ext));
    let mt = fsops::mtime_ms(&p).unwrap_or(0);
    let other: Option<i64> = c.query_row("SELECT id FROM asset WHERE hash=? AND id<>?", params![h, asset], |r| r.get(0)).optional()?;
    if other.is_some() {
        bail!("Danach wäre es genau dasselbe Foto wie ein anderes in der Bibliothek (Duplikat) – nichts geändert");
    }
    let mut kept: Vec<(i64, [f64; 4])> = Vec::new();
    if let Some(map) = faces {
        let rows: Vec<(i64, i64, [f64; 4])> = {
            let mut s = c.prepare("SELECT id, idx, x, y, w, h FROM face WHERE asset_id=?")?;
            let v = s.query_map([asset], |r| Ok((r.get(0)?, r.get(1)?, [r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?])))?.collect::<rusqlite::Result<_>>()?;
            v
        };
        for (id, idx, b) in rows {
            let n = map_box(b, map);
            let (cx, cy) = (n[0] + n[2] / 2.0, n[1] + n[3] / 2.0);
            if !(0.0..=1.0).contains(&cx) || !(0.0..=1.0).contains(&cy) {
                c.execute("DELETE FROM face WHERE id=?", [id])?;
                continue;
            }
            c.execute("UPDATE face SET x=?2, y=?3, w=?4, h=?5 WHERE id=?1", params![id, n[0], n[1], n[2], n[3]])?;
            kept.push((idx, n));
        }
    }
    c.execute(
        "UPDATE asset SET hash=?2, size=?3, orient=?4, width=COALESCE(?5,width), height=COALESCE(?6,height), thumb=0, updated=?7 WHERE id=?1",
        params![asset, h, size as i64, m.orient, m.width, m.height, now_ms()],
    )?;
    c.execute("UPDATE file SET size=?3, mtime=?4 WHERE root_id=?1 AND rel_path=?2", params![f.root_id, f.rel, size as i64, mt])?;
    // Gesichter mit Namen oder Entscheidung (ignoriert, „sicher nicht …“) behalten; sonst neu erkennen lassen
    let labeled = faces.is_some()
        && c.query_row(
            "SELECT EXISTS(SELECT 1 FROM face f WHERE f.asset_id=?1 AND (EXISTS(SELECT 1 FROM face_label l WHERE l.face_id=f.id)
                                                                   OR EXISTS(SELECT 1 FROM face_reject r WHERE r.face_id=f.id)))",
            [asset],
            |r| r.get::<_, bool>(0),
        )?;
    if labeled {
        // Ausschnitte fuer den neuen Inhalt (Cache nach Hash) aus dem bearbeiteten Bild
        if let Ok(img) = thumbs::decode_display(&p) {
            let rgb = img.to_rgb8();
            for (idx, b) in &kept {
                if let Ok(bytes) = crate::faces::crop_norm(&rgb, *b) {
                    let dst = cache.face_path(&h, *idx as usize);
                    if let Some(d) = dst.parent() {
                        let _ = fs::create_dir_all(d);
                    }
                    let _ = fs::write(dst, bytes);
                }
            }
        }
        c.execute("UPDATE job SET state=0 WHERE asset_id=? AND step<>'faces'", [asset])?;
        // eine noch offene Erkennung wuerde auf dem bearbeiteten Bild neu suchen und Namen verlieren koennen
        c.execute("UPDATE job SET state=1 WHERE asset_id=? AND step='faces' AND state=0", [asset])?;
    } else {
        c.execute("UPDATE job SET state=0 WHERE asset_id=?", [asset])?;
    }
    c.execute("DELETE FROM clip WHERE asset_id=?", [asset])?;
    Ok(())
}

/// JPEG ueber die EXIF-Ausrichtung drehen. Mit Gain-Map (Ultra HDR) faellt diese weg: sie passt nach dem
/// Aendern nicht sicher zum Bild (Programme drehen sie unterschiedlich mit) – das Foto wird ein normales JPEG.
/// Bewegtes Foto (motion.rs): Gain-Map bleibt, sonst ginge das angehaengte Video mit verloren.
fn jpeg_orient_change(b: &[u8], v: u16) -> Result<Change> {
    if crate::motion::detect_bytes(b).is_some() {
        return orient::jpeg_set_orient(b, v);
    }
    let Some(sdr) = crate::gainmap::strip(b) else { return orient::jpeg_set_orient(b, v) };
    Ok(match orient::jpeg_set_orient(&sdr, v)? {
        Change::Rewrite(x) => Change::Rewrite(x),
        Change::Patch(ps) => {
            let mut x = sdr;
            for (at, d) in ps {
                let at = at as usize;
                x.get_mut(at..at + d.len()).ok_or_else(|| anyhow!("Datei hat eine unerwartete Struktur"))?.copy_from_slice(&d);
            }
            Change::Rewrite(x)
        }
    })
}

/// Bewegtes Foto: das eingebettete Video dreht mit (Drehmatrix im Video, an Ort und Stelle – Laengen und Verweise
/// vom Dateiende bleiben gleich). quarters = Vierteldrehungen im Uhrzeigersinn.
fn with_motion(orig: &[u8], ch: Change, quarters: u8) -> Result<Change> {
    if quarters % 4 == 0 || crate::motion::detect_bytes(orig).is_none() {
        return Ok(ch);
    }
    let mut new = match ch {
        Change::Rewrite(x) => x,
        Change::Patch(ps) => {
            let mut x = orig.to_vec();
            for (at, d) in ps {
                let at = at as usize;
                x.get_mut(at..at + d.len()).ok_or_else(|| anyhow!("Datei hat eine unerwartete Struktur"))?.copy_from_slice(&d);
            }
            x
        }
    };
    let f = crate::motion::detect_bytes(&new).ok_or_else(|| anyhow!("Das Video im bewegten Foto wäre beim Drehen verloren gegangen"))?;
    let (a, b) = (f.off as usize, (f.off + f.len) as usize);
    for _ in 0..quarters % 4 {
        for (at, d) in orient::video_rotate_bytes(&new[a..b], true)? {
            new[a + at..a + at + d.len()].copy_from_slice(&d);
        }
    }
    Ok(Change::Rewrite(new))
}

// ---------- Drehen ----------
/// Aenderung fuer eine Datei (noch nichts geschrieben): je Format verlustfrei
pub fn rotate_change(p: &Path, ext: &str, cw: bool) -> Result<Change> {
    let read = || fs::read(p);
    let q = if cw { 1 } else { 3 };
    Ok(match ext {
        "jpg" | "jpeg" => {
            let b = read()?;
            with_motion(&b, jpeg_orient_change(&b, rotated(orient::jpeg_orient(&b).unwrap_or(1), cw))?, q)?
        }
        "tif" | "tiff" | "dng" => {
            let b = read()?;
            orient::tiff_file_set_orient(&b, rotated(orient::tiff_orient(&b).unwrap_or(1), cw))?
        }
        "webp" => {
            let b = read()?;
            orient::webp_set_orient(&b, rotated(orient::webp_orient(&b).unwrap_or(1), cw))?
        }
        "heic" | "heif" | "avif" => {
            let b = read()?;
            with_motion(&b, orient::heif_rotate(&b, cw)?, q)?
        }
        // verlustfreie Formate: Bildpunkte drehen
        "png" => {
            let b = read()?;
            let img = thumbs::decode_oriented(p)?;
            Change::Rewrite(orient::png_rebuild(&b, &turn(&img, cw), true)?)
        }
        "bmp" => Change::Rewrite(encode_bmp(&turn(&thumbs::decode_oriented(p)?, cw))?),
        "gif" => bail!("GIF-Dateien lassen sich nicht drehen"),
        v if meta::is_video_ext(v) => orient::video_rotate(p, cw)?,
        _ => bail!("Dieses Format lässt sich nicht drehen"),
    })
}
fn turn(img: &DynamicImage, cw: bool) -> DynamicImage {
    if cw { img.rotate90() } else { img.rotate270() }
}
fn encode_bmp(img: &DynamicImage) -> Result<Vec<u8>> {
    let mut v = std::io::Cursor::new(Vec::new());
    let img = if img.color().has_alpha() { DynamicImage::ImageRgba8(img.to_rgba8()) } else { DynamicImage::ImageRgb8(img.to_rgb8()) };
    img.write_to(&mut v, image::ImageFormat::Bmp)?;
    Ok(v.into_inner())
}

/// Um 90° drehen (alle Dateien des Fotos bzw. Videos), verlustfrei. Live Photo: das MOV dreht mit.
pub fn rotate(c: &mut Connection, cache: &thumbs::Cache, asset: i64, cw: bool) -> Result<()> {
    let partner = crate::motion::partner(c, asset)?;
    if let Some(p) = partner {
        rotate_one(c, cache, p, cw)?;
    }
    let r = rotate_one(c, cache, asset, cw);
    if let (Err(_), Some(p)) = (&r, partner) {
        let _ = rotate_one(c, cache, p, !cw);
    }
    r
}

fn rotate_one(c: &mut Connection, cache: &thumbs::Cache, asset: i64, cw: bool) -> Result<()> {
    let (ext, kind): (String, String) = c.query_row("SELECT COALESCE(ext,''), kind FROM asset WHERE id=?", [asset], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let files = files_of(c, asset)?;
    if files.is_empty() {
        bail!("Datei nicht gefunden");
    }
    // erst fuer alle Dateien rechnen (Fehler, bevor etwas geaendert ist)
    let mut plan = Vec::new();
    for f in &files {
        plan.push(rotate_change(&abs_path(&f.root, &f.rel), &ext, cw)?);
    }
    apply_files(c, cache, asset, &files, plan, xf_rot(cw), kind == "photo")?;
    // Dokument-Foto: Texterkennung und Logo-Kacheln passen nicht mehr zur Lage -> neu
    crate::docs::image_changed(c, asset)
}

type Undone = Vec<(PathBuf, orient::Undo, Option<std::time::SystemTime>)>;

/// Aenderungen schreiben (Sicherung zuerst, Aenderungsdatum bleibt) und die Datenbank nachfuehren. Geht danach etwas
/// schief (z. B. waere das Ergebnis ein Duplikat eines anderen Fotos), wird alles zurueckgenommen.
fn apply_files(c: &mut Connection, cache: &thumbs::Cache, asset: i64, files: &[FileRow], plan: Vec<Change>, t: Xf, photo: bool) -> Result<()> {
    let batch = now_ms();
    let mut undo: Undone = Vec::new();
    let res = try_apply(c, cache, asset, files, plan, t, photo, batch, &mut undo);
    if res.is_err() {
        for (p, u, tm) in undo.into_iter().rev() {
            let _ = orient::revert(&p, u);
            set_mtime(&p, tm);
        }
        let _ = trash::drop_backups(c, asset, batch);
    }
    res
}

#[allow(clippy::too_many_arguments)]
fn try_apply(c: &mut Connection, cache: &thumbs::Cache, asset: i64, files: &[FileRow], plan: Vec<Change>, t: Xf, photo: bool, batch: i64, undo: &mut Undone) -> Result<()> {
    for (f, ch) in files.iter().zip(plan) {
        let p = abs_path(&f.root, &f.rel);
        trash::backup(c, asset, f.root_id, &f.root, &f.rel, batch)?;
        let tm = mtime_of(&p);
        let u = orient::apply_undoable(&p, ch)?;
        set_mtime(&p, tm);
        undo.push((p, u, tm));
    }
    let map = move |x: f64, y: f64| xf_apply(&t, x, y);
    let tx = c.transaction()?;
    refresh(&tx, cache, asset, &files[0], if photo { Some(&map) } else { None })?;
    for f in &files[1..] {
        let p = abs_path(&f.root, &f.rel);
        let (size, mt) = (fs::metadata(&p).map(|m| m.len() as i64).unwrap_or(0), fsops::mtime_ms(&p).unwrap_or(0));
        tx.execute("UPDATE file SET size=?3, mtime=?4 WHERE root_id=?1 AND rel_path=?2", params![f.root_id, f.rel, size, mt])?;
    }
    trash::compose(&tx, asset, &t)?;
    tx.commit()?;
    Ok(())
}

// ---------- Zuschneiden ----------
/// Formate, die zugeschnitten in ihrem Format bleiben (und das Original ersetzen koennen)
pub fn crop_keeps_format(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "png" | "bmp")
}

/// Ausschnitt (x, y, w, h; 0..1 im angezeigten Bild). JPEG/PNG/BMP bleiben im Format; replace: Original ersetzen
/// (Sicherung im Papierkorb). Andere Formate (HEIC, AVIF, WebP, TIFF, DNG, GIF) werden zu einer neuen JPEG-Datei
/// mit Datum, Kamera und Ort. Antwort: Pfad der geschriebenen Datei.
pub fn crop(c: &mut Connection, cache: &thumbs::Cache, asset: i64, rect: [f64; 4], replace: bool, quality: u8) -> Result<PathBuf> {
    let (ext, kind): (String, String) = c.query_row("SELECT COALESCE(ext,''), kind FROM asset WHERE id=?", [asset], |r| Ok((r.get(0)?, r.get(1)?)))?;
    if kind != "photo" {
        bail!("Videos lassen sich nicht zuschneiden");
    }
    if replace && !crop_keeps_format(&ext) {
        bail!("Bei diesem Format geht nur „Als neue Datei“ (JPEG)");
    }
    if replace {
        motion_guard(c, asset)?;
    }
    let r = [rect[0].clamp(0.0, 1.0), rect[1].clamp(0.0, 1.0), rect[2].clamp(0.0, 1.0), rect[3].clamp(0.0, 1.0)];
    if r[2] < 0.01 || r[3] < 0.01 {
        bail!("Ausschnitt zu klein");
    }
    let files = files_of(c, asset)?;
    let f = files.first().ok_or_else(|| anyhow!("Datei nicht gefunden"))?;
    let src = abs_path(&f.root, &f.rel);
    let (out, out_ext) = crop_bytes(&src, &ext, r, quality)?;
    let t = mtime_of(&src);
    if !replace {
        let dir = src.parent().ok_or_else(|| anyhow!("kein Ordner"))?;
        let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Foto".into());
        let name = format!("{stem}_zugeschnitten.{out_ext}");
        let (dst, _) = fsops::free_name(&src, dir, &name, &|_| false)?;
        write_new(&dst, &out)?;
        set_mtime(&dst, t);
        return Ok(dst);
    }
    // Original ersetzen (Sicherung im Papierkorb, ueber eine Zwischendatei)
    let _ = t;
    let plan = files.iter().map(|_| Change::Rewrite(out.clone())).collect();
    apply_files(c, cache, asset, &files, plan, xf_crop(r), true)?;
    Ok(src)
}

fn write_new(dst: &Path, bytes: &[u8]) -> Result<()> {
    let part = PathBuf::from(format!("{}.uf-part", dst.display()));
    fs::write(&part, bytes)?;
    if let Err(e) = fsops::rename_noreplace(&part, dst) {
        let _ = fs::remove_file(&part);
        return Err(e.into());
    }
    Ok(())
}

// ---------- Bearbeiten-Bildschirm: alles in einem Schritt ----------
/// Bearbeitung aus dem Bearbeiten-Bildschirm, angewandt in dieser Reihenfolge: rot (Vierteldrehungen im Uhrzeigersinn),
/// flip (waagrecht spiegeln), angle (Geraderichten in Grad, positiv = im Uhrzeigersinn, ±45°; das Bild wird so weit
/// vergroessert, dass keine leeren Ecken entstehen), rect (Ausschnitt x, y, w, h; 0..1 im Ergebnis davor).
#[derive(Debug, Clone, Copy, serde::Deserialize)]
pub struct Edit {
    #[serde(default)]
    pub rot: u8,
    #[serde(default)]
    pub flip: bool,
    #[serde(default)]
    pub angle: f64,
    pub rect: [f64; 4],
}

impl Edit {
    pub fn crop(rect: [f64; 4]) -> Edit {
        Edit { rot: 0, flip: false, angle: 0.0, rect }
    }
    fn full_rect(&self) -> bool {
        let r = self.clamped();
        r[0] < 0.001 && r[1] < 0.001 && r[2] > 0.999 && r[3] > 0.999
    }
    fn straight(&self) -> bool {
        self.angle.abs() < 0.01
    }
    /// nur Drehen/Spiegeln um Vielfache von 90° (geht bei vielen Formaten ohne Qualitaetsverlust)
    pub fn only_turn(&self) -> bool {
        self.full_rect() && self.straight()
    }
    pub fn is_noop(&self) -> bool {
        self.only_turn() && self.rot % 4 == 0 && !self.flip
    }
    fn clamped(&self) -> [f64; 4] {
        let x = self.rect[0].clamp(0.0, 1.0);
        let y = self.rect[1].clamp(0.0, 1.0);
        [x, y, self.rect[2].clamp(0.0, 1.0 - x), self.rect[3].clamp(0.0, 1.0 - y)]
    }
    /// Abbildung angezeigtes Original (0..1) -> Ergebnis (0..1); w, h: angezeigte Groesse des Originals
    pub fn xf(&self, w: f64, h: f64) -> Xf {
        let (mut t, mut w, mut h) = (XF_ID, w.max(1.0), h.max(1.0));
        for _ in 0..self.rot % 4 {
            t = xf_then(&t, &xf_rot(true));
            std::mem::swap(&mut w, &mut h);
        }
        if self.flip {
            t = xf_then(&t, &[-1.0, 0.0, 1.0, 0.0, 1.0, 0.0]);
        }
        if !self.straight() {
            let (k, cs, sn) = straighten(self.angle, w, h);
            let (a, b, d, e) = (k * cs, -k * sn * h / w, k * sn * w / h, k * cs);
            t = xf_then(&t, &[a, b, 0.5 - 0.5 * (a + b), d, e, 0.5 - 0.5 * (d + e)]);
        }
        if !self.full_rect() {
            t = xf_then(&t, &xf_crop(self.clamped()));
        }
        t
    }
}

/// Geraderichten: (Vergroesserung ohne leere Ecken, cos, sin)
fn straighten(deg: f64, w: f64, h: f64) -> (f64, f64, f64) {
    let a = deg.clamp(-45.0, 45.0).to_radians();
    let (cs, sn) = (a.cos(), a.sin());
    let (c, s) = (cs.abs(), sn.abs());
    (f64::max(c + s * h / w, c + s * w / h), cs, sn)
}

/// Bildpunkte rechnen; Antwort: (Ergebnis, angezeigte Breite und Hoehe des Originals)
fn render(src: &Path, e: &Edit) -> Result<(DynamicImage, f64, f64)> {
    let mut img = thumbs::decode_display(src)?;
    let (ow, oh) = (img.width() as f64, img.height() as f64);
    for _ in 0..e.rot % 4 {
        img = img.rotate90();
    }
    if e.flip {
        img = img.fliph();
    }
    let r = e.clamped();
    let (iw, ih) = (img.width(), img.height());
    let (w, h) = (iw as f64, ih as f64);
    let (x0, y0) = (((r[0] * w).round() as u32).min(iw - 1), ((r[1] * h).round() as u32).min(ih - 1));
    let cw = ((r[2] * w).round() as u32).clamp(1, iw - x0);
    let ch = ((r[3] * h).round() as u32).clamp(1, ih - y0);
    if e.straight() {
        return Ok((img.crop_imm(x0, y0, cw, ch), ow, oh));
    }
    // gedreht und vergroessert: jeden Punkt des Ausschnitts im Bild davor nachschlagen (bilinear)
    let (k, cs, sn) = straighten(e.angle, w, h);
    let alpha = img.color().has_alpha();
    let (buf, n) = if alpha { (img.to_rgba8().into_raw(), 4usize) } else { (img.to_rgb8().into_raw(), 3usize) };
    drop(img);
    let at = |x: i64, y: i64, c: usize| -> f64 {
        let (x, y) = (x.clamp(0, iw as i64 - 1) as usize, y.clamp(0, ih as i64 - 1) as usize);
        buf[(y * iw as usize + x) * n + c] as f64
    };
    let mut out = vec![0u8; cw as usize * ch as usize * n];
    for v in 0..ch {
        for u in 0..cw {
            let qx = x0 as f64 + u as f64 + 0.5 - w / 2.0;
            let qy = y0 as f64 + v as f64 + 0.5 - h / 2.0;
            let px = w / 2.0 + (cs * qx + sn * qy) / k - 0.5;
            let py = h / 2.0 + (-sn * qx + cs * qy) / k - 0.5;
            let (fx, fy) = (px.floor(), py.floor());
            let (ax, ay) = (px - fx, py - fy);
            let (ix, iy) = (fx as i64, fy as i64);
            let o = (v as usize * cw as usize + u as usize) * n;
            for c in 0..n {
                let top = at(ix, iy, c) * (1.0 - ax) + at(ix + 1, iy, c) * ax;
                let bot = at(ix, iy + 1, c) * (1.0 - ax) + at(ix + 1, iy + 1, c) * ax;
                out[o + c] = (top * (1.0 - ay) + bot * ay).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    let img = if alpha {
        DynamicImage::ImageRgba8(image::RgbaImage::from_raw(cw, ch, out).ok_or_else(|| anyhow!("Bildgröße"))?)
    } else {
        DynamicImage::ImageRgb8(image::RgbImage::from_raw(cw, ch, out).ok_or_else(|| anyhow!("Bildgröße"))?)
    };
    Ok((img, ow, oh))
}

/// Nur Ausrichtung aendern (Drehen/Spiegeln), ohne Qualitaetsverlust – None: geht bei diesem Format nicht
fn turn_change(p: &Path, ext: &str, e: &Edit) -> Result<Option<Change>> {
    let f = |x: f64, y: f64| {
        let (mut x, mut y) = (x, y);
        for _ in 0..e.rot % 4 {
            (x, y) = (1.0 - y, x);
        }
        if e.flip { (1.0 - x, y) } else { (x, y) }
    };
    Ok(Some(match ext {
        "jpg" | "jpeg" => {
            let b = fs::read(p)?;
            // bewegtes Foto: das Video dreht mit (Spiegeln nur im Foto)
            with_motion(&b, jpeg_orient_change(&b, reoriented(orient::jpeg_orient(&b).unwrap_or(1), &f))?, e.rot % 4)?
        }
        "tif" | "tiff" | "dng" => {
            let b = fs::read(p)?;
            orient::tiff_file_set_orient(&b, reoriented(orient::tiff_orient(&b).unwrap_or(1), &f))?
        }
        "webp" => {
            let b = fs::read(p)?;
            orient::webp_set_orient(&b, reoriented(orient::webp_orient(&b).unwrap_or(1), &f))?
        }
        _ => return Ok(None),
    }))
}

/// Bearbeitung speichern. replace: Original ersetzen (alte Version als Sicherung in den Papierkorb), sonst neue Datei
/// „<Name>_<suffix>.<Endung>“ neben dem Original. Nur Drehen/Spiegeln geht wo moeglich ohne Qualitaetsverlust (dann
/// auch bei HEIC/AVIF), sonst bleiben JPEG/PNG/BMP im Format und alles andere wird JPEG. Antwort: Pfad der Datei.
pub fn apply_edit(c: &mut Connection, cache: &thumbs::Cache, asset: i64, e: Edit, replace: bool, suffix: &str, quality: u8) -> Result<PathBuf> {
    apply_edit_m(c, cache, asset, e, replace, suffix, quality, false)
}

/// Text, an dem die Oberflaeche die Sperre erkennt (fragt dann „als Kopie speichern?“)
pub const MOTION_LOSS: &str = "Die Bewegung des Fotos geht dabei verloren – bitte als neue Datei speichern.";

/// Original ersetzen mit neu gerechneten Bildpunkten: das eingebettete Video eines bewegten Fotos ginge verloren –
/// nie stillschweigend (die Oberflaeche fragt vorher und erlaubt es dann ausdruecklich)
fn motion_guard(c: &Connection, asset: i64) -> Result<()> {
    if crate::motion::embedded(c, asset)? {
        return Err(anyhow!(MOTION_LOSS));
    }
    Ok(())
}

/// wie apply_edit; lose_motion: Ersetzen auch bei einem bewegten Foto (die Bewegung geht verloren, Nutzer hat zugestimmt)
#[allow(clippy::too_many_arguments)]
pub fn apply_edit_m(c: &mut Connection, cache: &thumbs::Cache, asset: i64, e: Edit, replace: bool, suffix: &str, quality: u8, lose_motion: bool) -> Result<PathBuf> {
    let (ext, kind): (String, String) = c.query_row("SELECT COALESCE(ext,''), kind FROM asset WHERE id=?", [asset], |r| Ok((r.get(0)?, r.get(1)?)))?;
    if e.is_noop() {
        bail!("Nichts geändert");
    }
    let r = e.clamped();
    if r[2] < 0.01 || r[3] < 0.01 {
        bail!("Ausschnitt zu klein");
    }
    let files = files_of(c, asset)?;
    let f = files.first().ok_or_else(|| anyhow!("Datei nicht gefunden"))?;
    let src = abs_path(&f.root, &f.rel);
    // nur drehen, Original ersetzen: verlustfrei wie bisher (auch Videos, HEIC, AVIF)
    if replace && e.only_turn() && !e.flip {
        match e.rot % 4 {
            1 => rotate(c, cache, asset, true)?,
            2 => {
                rotate(c, cache, asset, true)?;
                rotate(c, cache, asset, true)?
            }
            _ => rotate(c, cache, asset, false)?,
        }
        return Ok(src);
    }
    if kind != "photo" {
        bail!("Videos lassen sich nur drehen");
    }
    if replace && e.only_turn() {
        let mut plan = Vec::new();
        for f in &files {
            match turn_change(&abs_path(&f.root, &f.rel), &ext, &e)? {
                Some(ch) => plan.push(ch),
                None => break,
            }
        }
        if plan.len() == files.len() {
            apply_files(c, cache, asset, &files, plan, e.xf(1.0, 1.0), true)?;
            crate::docs::image_changed(c, asset)?;
            return Ok(src);
        }
    }
    if replace && !crop_keeps_format(&ext) {
        bail!("Bei diesem Format geht nur „Als neue Datei“ (JPEG)");
    }
    if replace && !lose_motion {
        motion_guard(c, asset)?;
    }
    let (part, ow, oh) = render(&src, &e)?;
    let (out, out_ext) = encode_like(&src, &ext, &part, quality)?;
    drop(part);
    if !replace {
        let t = mtime_of(&src);
        let dir = src.parent().ok_or_else(|| anyhow!("kein Ordner"))?;
        let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Foto".into());
        let suffix: String = suffix.chars().filter(|ch| ch.is_alphanumeric() || *ch == '-' || *ch == '_').take(24).collect();
        let name = format!("{stem}_{}.{out_ext}", if suffix.is_empty() { "bearbeitet" } else { &suffix });
        let (dst, _) = fsops::free_name(&src, dir, &name, &|_| false)?;
        write_new(&dst, &out)?;
        set_mtime(&dst, t);
        return Ok(dst);
    }
    let plan = files.iter().map(|_| Change::Rewrite(out.clone())).collect();
    apply_files(c, cache, asset, &files, plan, e.xf(ow, oh), true)?;
    crate::docs::image_changed(c, asset)?;
    Ok(src)
}

/// Ausschnitt rechnen; Antwort: (Bytes, Dateiendung)
fn crop_bytes(src: &Path, ext: &str, r: [f64; 4], quality: u8) -> Result<(Vec<u8>, &'static str)> {
    let (part, _, _) = render(src, &Edit::crop(r))?;
    encode_like(src, ext, &part, quality)
}

/// Ergebnis im Format des Originals (JPEG mit EXIF und Farbprofil, PNG, BMP) bzw. als JPEG mit Datum, Kamera und Ort
fn encode_like(src: &Path, ext: &str, part: &DynamicImage, quality: u8) -> Result<(Vec<u8>, &'static str)> {
    let jpeg = |img: &DynamicImage| -> Result<Vec<u8>> {
        let mut enc = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut enc, quality.clamp(60, 100)).encode_image(&img.to_rgb8())?;
        Ok(enc)
    };
    match ext {
        "jpg" | "jpeg" => {
            // EXIF (Ausrichtung jetzt 1) und Farbprofil des Originals uebernehmen
            let orig = fs::read(src)?;
            let enc = jpeg(&part)?;
            let segs = orient::jpeg_segments(&orig);
            let icc: Vec<u8> = segs
                .iter()
                .filter(|s| s.marker == 0xE2 && orig[s.data..s.end].starts_with(b"ICC_PROFILE\0"))
                .flat_map(|s| orig[s.start..s.end].to_vec())
                .collect();
            let exif = segs.iter().find(|s| s.marker == 0xE1 && orig[s.data..s.end].starts_with(b"Exif\0\0"));
            let out = match exif {
                Some(s) => {
                    let mut t = orig[s.data + 6..s.end].to_vec();
                    if orient::tiff_orient(&t).is_some() {
                        orient::tiff_set_orient(&mut t, 1)?;
                    }
                    orient::jpeg_with_exif(&enc, &t, &icc)?
                }
                None if !icc.is_empty() => {
                    let mut o = enc[..2].to_vec();
                    o.extend_from_slice(&icc);
                    o.extend_from_slice(&enc[2..]);
                    o
                }
                None => enc,
            };
            Ok((out, if ext == "jpeg" { "jpeg" } else { "jpg" }))
        }
        "png" => Ok((orient::png_rebuild(&fs::read(src)?, &part, false)?, "png")),
        "bmp" => Ok((encode_bmp(&part)?, "bmp")),
        _ => {
            let m = meta::read(src, false);
            Ok((orient::jpeg_with_exif(&jpeg(&part)?, &orient::exif_from_meta(&m), &[])?, "jpg"))
        }
    }
}

// ---------- Datum von Hand (nur in der Datenbank) ----------
/// ms = None: Korrektur entfernen (wieder das Datum aus der Datei)
pub fn set_date(c: &mut Connection, ids: &[i64], ms: Option<i64>) -> Result<()> {
    let tx = c.transaction()?;
    for &id in ids {
        tx.execute("UPDATE asset SET date_fix=?2 WHERE id=?1", params![id, ms])?;
        apply_date(&tx, id)?;
        crate::changes::date_fix(&tx, id)?;
    }
    tx.commit()?;
    Ok(())
}
/// alle um gleich viel verschieben (z. B. falsch gestellte Kamera-Uhr); die Abstaende bleiben
pub fn shift_date(c: &mut Connection, ids: &[i64], delta_ms: i64) -> Result<()> {
    let tx = c.transaction()?;
    for &id in ids {
        tx.execute("UPDATE asset SET date_fix=taken_at+?2 WHERE id=?1", params![id, delta_ms])?;
        apply_date(&tx, id)?;
        crate::changes::date_fix(&tx, id)?;
    }
    tx.commit()?;
    Ok(())
}
/// taken_at/day/date_src aus der Korrektur bzw. (ohne Korrektur) wieder aus den Daten der Datei
pub fn apply_date(c: &Connection, id: i64) -> Result<()> {
    let (video, name, md, mt, fix, docs): (bool, String, Option<i64>, i64, Option<i64>, bool) = c.query_row(
        "SELECT kind='video', COALESCE(name,''), meta_date, COALESCE(mtime,0), date_fix, area='documents' FROM asset WHERE id=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
    )?;
    let cfg = dates::DateCfg::from_settings(&crate::db::settings_all(c)?);
    if docs {
        // Dokumente: Datum im Text, Eigenschaften der Datei (docs.rs)
        crate::docs::apply_doc_date(c, id, &cfg)?;
        c.execute("UPDATE asset SET updated=?2 WHERE id=?1", params![id, now_ms()])?;
        return Ok(());
    }
    let r = with_fix(dates::resolve(video, &name, md, mt, &cfg), fix);
    c.execute("UPDATE asset SET taken_at=?2, day=?3, date_src=?4, updated=?5 WHERE id=?1", params![id, r.ms, dates::day_of(r.ms), r.src, now_ms()])?;
    Ok(())
}
/// Ergebnis von dates::resolve mit der Korrektur von Hand
pub fn with_fix(r: dates::Resolved, fix: Option<i64>) -> dates::Resolved {
    match fix {
        Some(ms) => dates::Resolved { ms, src: dates::SRC_MANUAL },
        None => r,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// kleines JPEG mit EXIF (Ausrichtung, Datum)
    pub fn test_jpeg(orient: u16, w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, 90]));
        let mut enc = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut enc, 90).encode_image(&img).unwrap();
        let mut tiff = b"II*\0\x08\0\0\0".to_vec();
        tiff.extend_from_slice(&2u16.to_le_bytes());
        tiff.extend_from_slice(&[0x12, 0x01, 3, 0]);
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&orient.to_le_bytes());
        tiff.extend_from_slice(&[0, 0]);
        tiff.extend_from_slice(&[0x32, 0x01, 2, 0]);
        tiff.extend_from_slice(&20u32.to_le_bytes());
        tiff.extend_from_slice(&38u32.to_le_bytes());
        tiff.extend_from_slice(&0u32.to_le_bytes());
        tiff.extend_from_slice(b"2023:06:21 14:32:08\0");
        let mut app1 = vec![0xFF, 0xE1];
        app1.extend_from_slice(&((tiff.len() + 8) as u16).to_be_bytes());
        app1.extend_from_slice(b"Exif\0\0");
        app1.extend_from_slice(&tiff);
        let mut out = enc[..2].to_vec();
        out.extend_from_slice(&app1);
        out.extend_from_slice(&enc[2..]);
        out
    }

    #[test]
    fn orientation_math() {
        assert_eq!(rotated(1, true), 6);
        assert_eq!(rotated(6, true), 3);
        assert_eq!(rotated(3, true), 8);
        assert_eq!(rotated(8, true), 1);
        assert_eq!(rotated(1, false), 8);
        for o in 1..=8 {
            assert_eq!(rotated(rotated(o, true), false), o);
            let (x, y) = disp(o, 0.2, 0.7);
            let (a, b) = disp(inv(o), x, y);
            assert!((a - 0.2).abs() < 1e-9 && (b - 0.7).abs() < 1e-9);
        }
        // Gesicht oben links -> nach Drehung im Uhrzeigersinn oben rechts
        let b = map_box([0.1, 0.1, 0.2, 0.3], &|x, y| (1.0 - y, x));
        assert!((b[0] - 0.6).abs() < 1e-9 && (b[1] - 0.1).abs() < 1e-9 && (b[2] - 0.3).abs() < 1e-9 && (b[3] - 0.2).abs() < 1e-9);
    }

    #[test]
    fn exif_patch_and_crop() {
        let base = std::env::temp_dir().join(format!("uf-edit-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let p = base.join("a.jpg");
        fs::write(&p, test_jpeg(1, 64, 48)).unwrap();
        let buf = fs::read(&p).unwrap();
        assert_eq!(orient::jpeg_orient(&buf), Some(1));
        assert_eq!(meta::read(&p, false).orient, Some(1));
        let m0 = meta::read(&p, false).meta_date;
        assert!(m0.is_some());
        // Ausschnitt: rechte Haelfte, Datum bleibt, Ausrichtung 1
        let (out, _) = crop_bytes(&p, "jpg", [0.5, 0.0, 0.5, 1.0], 90).unwrap();
        let q = base.join("b.jpg");
        fs::write(&q, &out).unwrap();
        let img = image::open(&q).unwrap();
        assert_eq!((img.width(), img.height()), (32, 48));
        let m = meta::read(&q, false);
        assert_eq!((m.meta_date, m.orient), (m0, Some(1)));
        // gedrehtes Original (6) zuschneiden -> Ausschnitt aufrecht, Ausrichtung 1
        orient::apply(&p, orient::jpeg_set_orient(&buf, 6).unwrap()).unwrap();
        assert_eq!(meta::read(&p, false).orient, Some(6));
        let (out, _) = crop_bytes(&p, "jpg", [0.0, 0.0, 1.0, 0.5], 90).unwrap();
        fs::write(&q, &out).unwrap();
        let img = image::open(&q).unwrap();
        assert_eq!((img.width(), img.height()), (48, 32), "angezeigt 48×64, obere Haelfte");
        assert_eq!(meta::read(&q, false).orient, Some(1));
        let _ = fs::remove_dir_all(&base);
    }

    /// Drehen + Spiegeln + Geraderichten + Ausschnitt: Bildpunkte und Abbildung (fuer Gesichtsrahmen) passen zusammen
    #[test]
    fn edit_render_matches_xf() {
        let base = std::env::temp_dir().join(format!("uf-edit-xf-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let p = base.join("a.png");
        let img = image::RgbImage::from_fn(80, 60, |x, y| if (28..36).contains(&x) && (20..28).contains(&y) { image::Rgb([255, 0, 0]) } else { image::Rgb([255, 255, 255]) });
        img.save(&p).unwrap();
        for ed in [
            Edit { rot: 1, flip: true, angle: 10.0, rect: [0.05, 0.1, 0.8, 0.8] },
            Edit { rot: 3, flip: false, angle: -20.0, rect: [0.0, 0.0, 1.0, 1.0] },
            Edit { rot: 2, flip: true, angle: 0.0, rect: [0.0, 0.2, 0.9, 0.8] },
        ] {
            let (out, ow, oh) = render(&p, &ed).unwrap();
            assert_eq!((ow, oh), (80.0, 60.0));
            let (x, y) = xf_apply(&ed.xf(ow, oh), 32.0 / 80.0, 24.0 / 60.0);
            let (px, py) = ((x * out.width() as f64) as u32, (y * out.height() as f64) as u32);
            let c = out.to_rgb8().get_pixel(px.min(out.width() - 1), py.min(out.height() - 1)).0;
            assert!(c[0] > 200 && c[1] < 120, "{ed:?}: bei {px},{py} {c:?} statt rot");
            // keine leeren (schwarzen) Ecken beim Geraderichten
            let k = out.to_rgb8().get_pixel(0, 0).0;
            assert!(k[1] > 200, "{ed:?}: Ecke {k:?}");
        }
        assert!(Edit { rot: 4, flip: false, angle: 0.0, rect: [0.0, 0.0, 1.0, 1.0] }.is_noop());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn rotate_in_db() {
        let base = std::env::temp_dir().join(format!("uf-rot-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let lib = base.join("lib");
        fs::create_dir_all(&lib).unwrap();
        let p = lib.join("a.jpg");
        fs::write(&p, test_jpeg(1, 64, 48)).unwrap();
        let t0 = fs::metadata(&p).unwrap().modified().unwrap();
        let db = crate::db::Db::open(&base.join("t.db")).unwrap();
        let mut c = db.conn().unwrap();
        let cache = thumbs::Cache::new(&base.join("cache"));
        c.execute("INSERT INTO root(id, path, added) VALUES(1, ?, 0)", [lib.display().to_string()]).unwrap();
        let (h0, size) = hash::quick_hash(&p).unwrap();
        c.execute(
            "INSERT INTO asset(id, hash, size, kind, ext, taken_at, day, orient, created, updated) VALUES(1, ?, ?, 'photo', 'jpg', 0, 20230621, 1, 0, 0)",
            params![h0, size as i64],
        )
        .unwrap();
        c.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(1, 1, 'a.jpg', '', ?, 0)", [size as i64]).unwrap();
        c.execute("INSERT INTO face(asset_id, idx, x, y, w, h, score, q, emb, model_ver) VALUES(1, 0, 0.1, 0.1, 0.2, 0.3, 1, 1, x'00', 1)", []).unwrap();
        rotate(&mut c, &cache, 1, true).unwrap();
        assert_eq!(meta::read(&p, false).orient, Some(6));
        assert_eq!(fs::metadata(&p).unwrap().modified().unwrap(), t0, "Aenderungsdatum bleibt");
        let (h1, o): (String, i64) = c.query_row("SELECT hash, orient FROM asset WHERE id=1", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_ne!(h1, h0);
        assert_eq!(o, 6);
        let x: f64 = c.query_row("SELECT x FROM face", [], |r| r.get(0)).unwrap();
        assert!((x - 0.6).abs() < 1e-9, "Gesichtsrahmen mitgedreht");
        // Sicherung im Papierkorb (nur einmal, auch beim zweiten Drehen)
        rotate(&mut c, &cache, 1, false).unwrap();
        assert_eq!(meta::read(&p, false).orient, Some(1));
        let (h2,): (String,) = c.query_row("SELECT hash FROM asset WHERE id=1", [], |r| Ok((r.get(0)?,))).unwrap();
        assert_eq!(h2, h0, "zurueckgedreht = wieder dieselbe Datei");
        let n: i64 = c.query_row("SELECT COUNT(*) FROM trash WHERE kind='backup'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        // Sicherung wiederherstellen ersetzt die aktuelle Datei
        rotate(&mut c, &cache, 1, true).unwrap();
        trash::restore(&mut c, &cache, None, None).unwrap();
        assert_eq!(meta::read(&p, false).orient, Some(1));
        let o: i64 = c.query_row("SELECT orient FROM asset WHERE id=1", [], |r| r.get(0)).unwrap();
        assert_eq!(o, 1);
        let x: f64 = c.query_row("SELECT x FROM face", [], |r| r.get(0)).unwrap();
        assert!((x - 0.1).abs() < 1e-9, "Rahmen wieder wie im Original");
        assert!(!lib.join(trash::DIR).exists());
        // Datum von Hand
        set_date(&mut c, &[1], Some(5)).unwrap();
        let f: Option<i64> = c.query_row("SELECT date_fix FROM asset WHERE id=1", [], |r| r.get(0)).unwrap();
        assert_eq!(f, Some(5));
        let _ = fs::remove_dir_all(&base);
    }
}
