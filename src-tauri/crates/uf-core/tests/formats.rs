// Formattest: alle Testdateien (tests/fixtures) einlesen und je Format pruefen, was Unforget daraus macht –
// Datum, Ort, Kamera, Ausrichtung, Vorschaubild, grosse Ansicht, Gesichter und die Bearbeitungen.
// Testdateien: tests/fixtures/SOURCES.md; die DNG laedt `powershell -File tools/test-formats/make.ps1`.
// Laeuft mit `cargo test -p uf-core --test formats -- --nocapture` (zeigt eine Tabelle) und vor jedem Release.
use std::fs;
use std::path::{Path, PathBuf};
use uf_core::{db::Db, index, library, thumbs};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

pub struct Lib {
    pub base: PathBuf,
    pub lib: PathBuf,
    pub db: Db,
    pub cache: thumbs::Cache,
}

/// Bibliothek im Temp-Ordner mit allen Testdateien, eingelesen mit Gesichtserkennung
pub fn library(tag: &str) -> Lib {
    let base = std::env::temp_dir().join(format!("uf-formats-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let lib = base.join("lib");
    fs::create_dir_all(&lib).unwrap();
    let fx = fixtures();
    let dng = fx.join("download/pixel4xl.dng");
    assert!(dng.exists(), "Testdatei fehlt: {} – bitte `powershell -File tools/test-formats/make.ps1` ausfuehren", dng.display());
    for dir in ["gen", "src", "download"] {
        for e in fs::read_dir(fx.join(dir)).unwrap().flatten() {
            let p = e.path();
            if p.extension().map(|x| x == "json" || x == "part").unwrap_or(false) {
                continue;
            }
            fs::copy(&p, lib.join(e.file_name())).unwrap();
        }
    }
    // Dateien ohne Datum in den Metadaten: festes Aenderungsdatum (lokal 2021-03-04 05:06:07)
    let t = chrono::NaiveDate::from_ymd_opt(2021, 3, 4).unwrap().and_hms_opt(5, 6, 7).unwrap().and_local_timezone(chrono::Local).unwrap();
    for e in fs::read_dir(&lib).unwrap().flatten() {
        let f = fs::File::options().write(true).open(e.path()).unwrap();
        f.set_modified(std::time::SystemTime::from(t)).unwrap();
    }
    let db = Db::open(&base.join("t.db")).unwrap();
    let cache = thumbs::Cache::new(&base.join("cache"));
    library::add_root(&db.conn().unwrap(), &lib.display().to_string()).unwrap();
    index::run(&db, &cache, &opts(), &index::Ctrl::default(), &|_, _| {}).unwrap();
    Lib { base, lib, db, cache }
}

/// Einlesen wie in der App: mit Gesichtserkennung (CPU), ohne Inhaltssuche/Texterkennung
pub fn opts() -> index::Opts {
    let faces = Some(index::FaceOpts {
        models: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models"),
        device: uf_core::faces::Device::Cpu,
        min_size: 20.0,
    });
    index::Opts { threads: 4, engine: thumbs::Engine::Auto, faces, clip: None, ocr: None }
}

#[derive(Debug)]
pub struct Row {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub date: String,
    pub src: String,
    pub gps: bool,
    pub camera: String,
    /// angezeigte Groesse (nach EXIF-Ausrichtung) aus der grossen Ansicht bzw. dem Vorschaubild
    pub shown: Option<(u32, u32)>,
    pub thumb: Result<(u32, u32), String>,
    pub view: Result<(u32, u32), String>,
    pub faces: i64,
}

/// angezeigte Groesse: selbst dekodiert, sonst ueber Windows (AVIF zeigt in der App die WebView direkt an)
fn dims(p: &Path) -> Result<(u32, u32), String> {
    let img = thumbs::decode_display(p).map_err(|e| e.to_string())?;
    Ok((img.width(), img.height()))
}

pub fn rows(l: &Lib) -> Vec<Row> {
    let c = l.db.conn().unwrap();
    let mut s = c
        .prepare(
            "SELECT a.id, a.name, a.kind, a.taken_at, a.date_src, a.lat IS NOT NULL, TRIM(COALESCE(a.make,'')||' '||COALESCE(a.model,'')),
                    (SELECT COUNT(*) FROM face f WHERE f.asset_id=a.id)
             FROM asset a ORDER BY a.name",
        )
        .unwrap();
    let v: Vec<(i64, String, String, i64, String, bool, String, i64)> = s
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    v.into_iter()
        .map(|(id, name, kind, t, src, gps, camera, faces)| {
            let date = chrono::DateTime::from_timestamp_millis(t).unwrap().with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string();
            let thumb = library::ensure_thumb(&l.db, &l.cache, id).map_err(|e| e.to_string()).and_then(|p| dims(&p));
            let view = if kind == "video" {
                Ok((0, 0))
            } else {
                library::ensure_view(&l.db, &l.cache, id).map_err(|e| e.to_string()).and_then(|p| dims(&p))
            };
            let shown = view.clone().ok().filter(|v| v.0 > 0).or_else(|| thumb.clone().ok());
            Row { id, name, kind, date, src, gps, camera, shown, thumb, view, faces }
        })
        .collect()
}

pub fn print(rows: &[Row]) {
    println!("\n{:<44} {:<5} {:<19} {:<22} {:<3} {:<26} {:<11} {:<5} faces", "Datei", "Art", "Datum", "Quelle", "GPS", "Kamera", "angezeigt", "Vorschau/Ansicht");
    for r in rows {
        let ok = |x: &Result<(u32, u32), String>| match x {
            Ok(_) => "ok".to_string(),
            Err(e) => format!("FEHLER {e}"),
        };
        println!(
            "{:<44} {:<5} {:<19} {:<22} {:<3} {:<26} {:<11} {} / {}  {}",
            r.name,
            r.kind,
            r.date,
            r.src,
            if r.gps { "ja" } else { "-" },
            r.camera,
            r.shown.map(|(w, h)| format!("{w}x{h}")).unwrap_or("-".into()),
            ok(&r.thumb),
            ok(&r.view),
            r.faces
        );
    }
}

/// Was je Testdatei herauskommen muss
struct Exp {
    name: &'static str,
    video: bool,
    /// Ortszeit
    date: &'static str,
    src: &'static str,
    gps: bool,
    camera: bool,
    /// mindestens so viele Gesichter
    faces: i64,
    /// angezeigt quer (breiter als hoch)
    landscape: bool,
    rotate: bool,
}
const EXIF: &str = "EXIF";
const MTIME: &str = "Änderungsdatum";
const NASA: &str = "2010-05-03 14:03:53";
const NOFILE: &str = "2021-03-04 05:06:07";
#[rustfmt::skip]
const EXPECT: &[Exp] = &[
    Exp { name: "IMG-20230621-WA0003.jpg", video: false, date: "2023-06-21 12:00:00", src: "Dateiname (nur Datum)", gps: false, camera: false, faces: 4, landscape: true, rotate: true },
    Exp { name: "IMG_20230621_143208.jpg", video: false, date: "2023-06-21 14:32:08", src: "Dateiname", gps: false, camera: false, faces: 4, landscape: true, rotate: true },
    Exp { name: "VID_20230621_143208.mp4", video: true, date: "2023-06-21 14:32:08", src: "Dateiname", gps: true, camera: false, faces: 0, landscape: true, rotate: true },
    Exp { name: "avif-exif.avif", video: false, date: NASA, src: EXIF, gps: true, camera: true, faces: 4, landscape: true, rotate: true },
    Exp { name: "bmp-plain.bmp", video: false, date: NOFILE, src: MTIME, gps: false, camera: false, faces: 4, landscape: true, rotate: true },
    Exp { name: "gif-plain.gif", video: false, date: NOFILE, src: MTIME, gps: false, camera: false, faces: 4, landscape: true, rotate: false },
    Exp { name: "heic-exif.heic", video: false, date: NASA, src: EXIF, gps: true, camera: true, faces: 4, landscape: true, rotate: true },
    Exp { name: "jpeg-exif-quirk.jpg", video: false, date: NASA, src: EXIF, gps: true, camera: true, faces: 4, landscape: true, rotate: true },
    Exp { name: "jpeg-exif.jpg", video: false, date: NASA, src: EXIF, gps: true, camera: true, faces: 4, landscape: true, rotate: true },
    Exp { name: "jpeg-noorient.jpg", video: false, date: NASA, src: EXIF, gps: true, camera: true, faces: 4, landscape: true, rotate: true },
    Exp { name: "jpeg-sideways.jpg", video: false, date: NASA, src: EXIF, gps: true, camera: true, faces: 0, landscape: false, rotate: true },
    Exp { name: "jpeg-orient6.jpg", video: false, date: NASA, src: EXIF, gps: true, camera: true, faces: 4, landscape: true, rotate: true },
    Exp { name: "jpeg-ultrahdr.jpg", video: false, date: NASA, src: EXIF, gps: true, camera: true, faces: 4, landscape: true, rotate: true },
    Exp { name: "nasa-sts132-crew.jpg", video: false, date: NASA, src: EXIF, gps: false, camera: true, faces: 4, landscape: true, rotate: true },
    Exp { name: "pixel4xl.dng", video: false, date: "2019-10-23 12:51:56", src: EXIF, gps: true, camera: true, faces: 0, landscape: true, rotate: true },
    Exp { name: "gps-hoch.jpg", video: false, date: "2024-08-11 17:36:42", src: EXIF, gps: true, camera: true, faces: 0, landscape: false, rotate: true },
    Exp { name: "png-exif.png", video: false, date: NASA, src: EXIF, gps: true, camera: true, faces: 4, landscape: true, rotate: true },
    Exp { name: "png-plain.png", video: false, date: NOFILE, src: MTIME, gps: false, camera: false, faces: 4, landscape: true, rotate: true },
    Exp { name: "tiff-exif.tif", video: false, date: NASA, src: EXIF, gps: true, camera: true, faces: 4, landscape: true, rotate: true },
    Exp { name: "video-3gpp-loci.mp4", video: true, date: "2023-06-21 14:32:08", src: "Video-Metadaten", gps: true, camera: false, faces: 0, landscape: true, rotate: true },
    Exp { name: "video-apple.mov", video: true, date: "2023-06-21 14:32:08", src: "Video-Metadaten", gps: true, camera: false, faces: 0, landscape: true, rotate: true },
    Exp { name: "video-rotated.mp4", video: true, date: "2023-06-21 14:32:08", src: "Video-Metadaten", gps: false, camera: false, faces: 0, landscape: false, rotate: true },
    Exp { name: "webp-exif.webp", video: false, date: NASA, src: EXIF, gps: true, camera: true, faces: 4, landscape: true, rotate: true },
    // bewegte Fotos (synthetisch, tools/test-formats/motion.mjs) – als Foto wie ihr Ausgangsbild
    Exp { name: "motion-pixel.jpg", video: false, date: NASA, src: EXIF, gps: true, camera: true, faces: 4, landscape: true, rotate: true },
    Exp { name: "motion-pixel-hdr.jpg", video: false, date: NASA, src: EXIF, gps: true, camera: true, faces: 4, landscape: true, rotate: true },
    Exp { name: "motion-mvimg.jpg", video: false, date: NASA, src: EXIF, gps: true, camera: true, faces: 4, landscape: true, rotate: true },
    Exp { name: "motion-samsung.jpg", video: false, date: NASA, src: EXIF, gps: true, camera: true, faces: 4, landscape: true, rotate: true },
    Exp { name: "live-photo.heic", video: false, date: NASA, src: EXIF, gps: true, camera: true, faces: 4, landscape: true, rotate: true },
    Exp { name: "live-photo.mov", video: true, date: NASA, src: "Video-Metadaten", gps: true, camera: false, faces: 0, landscape: true, rotate: true },
];

fn landscape(r: &Row) -> Option<bool> {
    r.shown.map(|(w, h)| w > h)
}

/// Einlesen: Datum, Ort, Kamera, Ausrichtung, Vorschau, Ansicht, Gesichter
#[test]
fn read_all_formats() {
    let l = library("read");
    let rows = rows(&l);
    print(&rows);
    let mut errs = Vec::new();
    for e in EXPECT {
        let Some(r) = rows.iter().find(|r| r.name == e.name) else {
            errs.push(format!("{}: nicht eingelesen", e.name));
            continue;
        };
        let mut chk = |ok: bool, what: String| {
            if !ok {
                errs.push(format!("{}: {what}", e.name));
            }
        };
        chk(r.kind == if e.video { "video" } else { "photo" }, format!("Art {}", r.kind));
        chk(r.date == e.date, format!("Datum {} statt {}", r.date, e.date));
        chk(r.src == e.src, format!("Datum aus {} statt {}", r.src, e.src));
        chk(r.gps == e.gps, format!("GPS {} statt {}", r.gps, e.gps));
        chk(!r.camera.is_empty() == e.camera, format!("Kamera „{}“", r.camera));
        chk(r.faces >= e.faces, format!("{} Gesichter statt mindestens {}", r.faces, e.faces));
        chk(r.thumb.is_ok(), format!("Vorschaubild: {:?}", r.thumb));
        chk(r.view.is_ok(), format!("Ansicht: {:?}", r.view));
        chk(landscape(r) == Some(e.landscape), format!("angezeigt {:?}, erwartet {}", r.shown, if e.landscape { "quer" } else { "hochkant" }));
    }
    for r in &rows {
        if !EXPECT.iter().any(|e| e.name == r.name) {
            errs.push(format!("{}: keine Erwartung im Test eingetragen", r.name));
        }
    }
    let _ = fs::remove_dir_all(&l.base);
    assert!(errs.is_empty(), "\n{}\n", errs.join("\n"));
}

fn sha(p: &Path) -> String {
    blake3::hash(&fs::read(p).unwrap()).to_hex().to_string()
}
fn pixels(p: &Path) -> Vec<u8> {
    thumbs::decode_oriented(p).unwrap().to_rgba8().into_raw()
}
fn mtime(p: &Path) -> std::time::SystemTime {
    fs::metadata(p).unwrap().modified().unwrap()
}

/// Bearbeiten in jedem Format: drehen (verlustfrei, hin und zurueck), zuschneiden, loeschen und wiederherstellen
#[test]
fn edit_all_formats() {
    let l = library("edit");
    let before = rows(&l);
    let mut errs = Vec::new();
    let mut rotated_ids = Vec::new();
    for e in EXPECT {
        let Some(r0) = before.iter().find(|r| r.name == e.name) else { continue };
        let p = l.lib.join(e.name);
        let (h0, t0) = (sha(&p), mtime(&p));
        let px0 = (!e.video && matches!(&e.name[e.name.len() - 3..], "png" | "bmp")).then(|| pixels(&p));
        let mut c = l.db.conn().unwrap();
        // drehen
        let res = uf_core::edit::rotate(&mut c, &l.cache, r0.id, true);
        if res.is_ok() != e.rotate {
            errs.push(format!("{}: drehen {:?} (erwartet {})", e.name, res.as_ref().err(), if e.rotate { "ok" } else { "Fehler" }));
            continue;
        }
        if res.is_ok() {
            rotated_ids.push(r0.id);
            if mtime(&p) != t0 {
                errs.push(format!("{}: Aenderungsdatum hat sich beim Drehen geaendert", e.name));
            }
            let r1 = rows(&l).into_iter().find(|r| r.id == r0.id).unwrap();
            if landscape(&r1) != landscape(r0).map(|x| !x) {
                errs.push(format!("{}: nach dem Drehen angezeigt {:?} (vorher {:?})", e.name, r1.shown, r0.shown));
            }
            if r1.thumb.as_ref().map(|t| t.0 > t.1).ok() != landscape(r0).map(|x| !x) {
                errs.push(format!("{}: Vorschaubild nach dem Drehen {:?}", e.name, r1.thumb));
            }
            // zurueck: dieselbe Datei bzw. dieselben Bildpunkte
            uf_core::edit::rotate(&mut c, &l.cache, r0.id, false).unwrap();
            match &px0 {
                Some(px) => {
                    if pixels(&p) != *px {
                        errs.push(format!("{}: Bildpunkte nach Drehen hin und zurueck nicht gleich (nicht verlustfrei)", e.name));
                    }
                }
                None => {
                    let r2 = rows(&l).into_iter().find(|r| r.id == r0.id).unwrap();
                    if landscape(&r2) != landscape(r0) {
                        errs.push(format!("{}: nach dem Zurueckdrehen angezeigt {:?}", e.name, r2.shown));
                    }
                }
            }
            let backups: i64 = c.query_row("SELECT COUNT(*) FROM trash WHERE kind='backup' AND asset_id=?", [r0.id], |x| x.get(0)).unwrap();
            if backups != 1 {
                errs.push(format!("{}: {backups} Sicherungen im Papierkorb statt 1", e.name));
            }
            // Sicherung zurueckholen = wieder genau das Original
            let ids: Vec<i64> = c
                .prepare("SELECT id FROM trash WHERE kind='backup' AND asset_id=?")
                .unwrap()
                .query_map([r0.id], |x| x.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            uf_core::trash::restore(&mut c, &l.cache, Some(&ids), None).unwrap();
            if sha(&p) != h0 {
                errs.push(format!("{}: nach dem Wiederherstellen der Sicherung nicht das Original", e.name));
            }
        }
        // zuschneiden: linke Haelfte als neue Datei
        let res = uf_core::edit::crop(&mut c, &l.cache, r0.id, [0.0, 0.0, 0.5, 1.0], false, 90);
        match (e.video, res) {
            (true, Ok(_)) => errs.push(format!("{}: Video zugeschnitten?", e.name)),
            (true, Err(_)) => {}
            (false, Err(x)) => errs.push(format!("{}: zuschneiden: {x}", e.name)),
            (false, Ok(q)) => {
                match thumbs::decode_display(&q) {
                    Ok(img) => {
                        let (w0, _) = r0.shown.unwrap();
                        if (img.width() as i64 - (w0 as i64 + 1) / 2).abs() > 2 && r0.view.is_ok() {
                            errs.push(format!("{}: Ausschnitt {}x{} (angezeigt {:?})", e.name, img.width(), img.height(), r0.shown));
                        }
                    }
                    Err(x) => errs.push(format!("{}: Ausschnitt nicht lesbar: {x}", e.name)),
                }
                let m0 = uf_core::meta::read(&p, false);
                let m1 = uf_core::meta::read(&q, false);
                if m0.meta_date.is_some() && m1.meta_date != m0.meta_date {
                    errs.push(format!("{}: Ausschnitt hat Datum {:?} statt {:?}", e.name, m1.meta_date, m0.meta_date));
                }
                if m0.lat.is_some() && m1.lat.is_none() {
                    errs.push(format!("{}: Ausschnitt ohne GPS", e.name));
                }
                if m0.meta_date.is_none() && mtime(&q) != mtime(&p) {
                    errs.push(format!("{}: Ausschnitt hat ein anderes Aenderungsdatum", e.name));
                }
                let _ = fs::remove_file(&q);
            }
        }
        // Bearbeiten-Bildschirm: drehen + spiegeln + geraderichten + Ausschnitt als neue Datei
        if !e.video {
            let ed = uf_core::edit::Edit { rot: 1, flip: true, angle: 8.0, rect: [0.1, 0.1, 0.6, 0.7] };
            match uf_core::edit::apply_edit(&mut c, &l.cache, r0.id, ed, false, "edited", 90) {
                Err(x) => errs.push(format!("{}: bearbeiten: {x}", e.name)),
                Ok(q) => {
                    if !q.file_name().unwrap().to_string_lossy().contains("_edited.") {
                        errs.push(format!("{}: neue Datei heisst {}", e.name, q.display()));
                    }
                    match thumbs::decode_display(&q) {
                        Ok(img) => {
                            if let (Some((w0, h0)), true) = (r0.shown, r0.view.is_ok()) {
                                let (ew, eh) = ((h0 as f64 * 0.6).round() as i64, (w0 as f64 * 0.7).round() as i64);
                                if (img.width() as i64 - ew).abs() > 2 || (img.height() as i64 - eh).abs() > 2 {
                                    errs.push(format!("{}: bearbeitet {}x{} statt {ew}x{eh}", e.name, img.width(), img.height()));
                                }
                            }
                        }
                        Err(x) => errs.push(format!("{}: bearbeitet nicht lesbar: {x}", e.name)),
                    }
                    let (m0, m1) = (uf_core::meta::read(&p, false), uf_core::meta::read(&q, false));
                    if m0.meta_date.is_some() && m1.meta_date != m0.meta_date {
                        errs.push(format!("{}: bearbeitet mit Datum {:?} statt {:?}", e.name, m1.meta_date, m0.meta_date));
                    }
                    let _ = fs::remove_file(&q);
                }
            }
            // nur spiegeln, Original ersetzen (JPEG/TIFF/WebP verlustfrei ueber die Ausrichtung) und Sicherung zurueckholen
            let ext = e.name.rsplit('.').next().unwrap_or("").to_lowercase();
            let ed = uf_core::edit::Edit { rot: 0, flip: true, angle: 0.0, rect: [0.0, 0.0, 1.0, 1.0] };
            let res = uf_core::edit::apply_edit(&mut c, &l.cache, r0.id, ed, true, "x", 90);
            let can = matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "bmp" | "tif" | "tiff" | "dng" | "webp");
            if res.is_ok() != can {
                errs.push(format!("{}: spiegeln (ersetzen) {:?}", e.name, res.as_ref().err()));
            }
            if res.is_ok() {
                if sha(&p) == h0 {
                    errs.push(format!("{}: gespiegelt, aber Datei unveraendert", e.name));
                }
                let ids: Vec<i64> = c
                    .prepare("SELECT id FROM trash WHERE kind='backup' AND asset_id=?")
                    .unwrap()
                    .query_map([r0.id], |x| x.get(0))
                    .unwrap()
                    .collect::<Result<_, _>>()
                    .unwrap();
                uf_core::trash::restore(&mut c, &l.cache, Some(&ids), None).unwrap();
                if sha(&p) != h0 {
                    errs.push(format!("{}: nach Spiegeln + Wiederherstellen nicht das Original", e.name));
                }
            }
        }
        // loeschen und wiederherstellen
        let d = uf_core::trash::delete(&mut c, &[r0.id]).unwrap();
        if p.exists() || d.done != 1 {
            errs.push(format!("{}: nicht geloescht", e.name));
        }
        uf_core::trash::restore(&mut c, &l.cache, None, Some(d.batch)).unwrap();
        if !p.exists() || sha(&p) != h0 {
            errs.push(format!("{}: nach dem Wiederherstellen nicht gleich", e.name));
        }
    }
    errs.extend(faces_survive(&l, &before));
    let _ = fs::remove_dir_all(&l.base);
    let _ = rotated_ids;
    assert!(errs.is_empty(), "\n{}\n", errs.join("\n"));
}

/// Ultra-HDR (JPEG mit Gain-Map): Ansicht nur das SDR-Primaerbild (gleiche Bildpunkte, Drehung bleibt, Original
/// unberuehrt); Drehen und Bearbeiten speichern ein normales JPEG ohne Gain-Map
#[test]
fn ultrahdr_gain_map() {
    use uf_core::gainmap;
    let l = library("hdr");
    let p = l.lib.join("jpeg-ultrahdr.jpg");
    let h0 = sha(&p);
    assert!(gainmap::file_has_gain_map(&p), "Testdatei ohne Gain-Map?");
    let c = l.db.conn().unwrap();
    let id: i64 = c.query_row("SELECT asset_id FROM file WHERE rel_path='jpeg-ultrahdr.jpg'", [], |r| r.get(0)).unwrap();
    let mut errs = Vec::new();
    // Ansicht
    let v = library::ensure_view(&l.db, &l.cache, id).unwrap();
    let vb = fs::read(&v).unwrap();
    if v == p || gainmap::file_has_gain_map(&v) || gainmap::strip(&vb).is_some() {
        errs.push(format!("Ansicht enthaelt noch die Gain-Map ({})", v.display()));
    }
    if uf_core::orient::jpeg_orient(&vb) != Some(6) {
        errs.push("Ansicht: EXIF-Ausrichtung verloren".into());
    }
    if pixels(&v) != pixels(&p) {
        errs.push("Ansicht: Bildpunkte anders als im Primaerbild (neu kodiert?)".into());
    }
    if library::ensure_view(&l.db, &l.cache, id).unwrap() != v {
        errs.push("Ansicht wird nicht zwischengespeichert".into());
    }
    if sha(&p) != h0 {
        errs.push("Original durch die Ansicht veraendert".into());
    }
    let r0 = rows(&l).into_iter().find(|r| r.id == id).unwrap();
    if r0.thumb.is_err() || landscape(&r0) != Some(true) {
        errs.push(format!("Vorschau {:?}, angezeigt {:?}", r0.thumb, r0.shown));
    }
    // Drehen (verlustfrei ueber EXIF): Gain-Map faellt weg, Sicherung zurueck = Original
    let mut c = l.db.conn().unwrap();
    uf_core::edit::rotate(&mut c, &l.cache, id, true).unwrap();
    if gainmap::file_has_gain_map(&p) || gainmap::strip(&fs::read(&p).unwrap()).is_some() {
        errs.push("nach dem Drehen noch Gain-Map in der Datei".into());
    }
    let r1 = rows(&l).into_iter().find(|r| r.id == id).unwrap();
    if landscape(&r1) != Some(false) {
        errs.push(format!("nach dem Drehen angezeigt {:?}", r1.shown));
    }
    let backups = |c: &rusqlite::Connection| -> Vec<i64> {
        c.prepare("SELECT id FROM trash WHERE kind='backup' AND asset_id=?").unwrap().query_map([id], |x| x.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
    };
    let ids = backups(&c);
    uf_core::trash::restore(&mut c, &l.cache, Some(&ids), None).unwrap();
    if sha(&p) != h0 {
        errs.push("nach Wiederherstellen der Sicherung nicht das Original".into());
    }
    // Bearbeiten-Bildschirm: drehen + zuschneiden als neue Datei, nur spiegeln (Original ersetzen)
    let ed = uf_core::edit::Edit { rot: 1, flip: false, angle: 0.0, rect: [0.1, 0.1, 0.6, 0.7] };
    let q = uf_core::edit::apply_edit(&mut c, &l.cache, id, ed, false, "edited", 90).unwrap();
    if gainmap::file_has_gain_map(&q) || gainmap::strip(&fs::read(&q).unwrap()).is_some() {
        errs.push("bearbeitete neue Datei hat eine Gain-Map".into());
    }
    if thumbs::decode_display(&q).is_err() {
        errs.push("bearbeitete Datei nicht lesbar".into());
    }
    if sha(&p) != h0 {
        errs.push("Original durch „Als neue Datei“ veraendert".into());
    }
    let _ = fs::remove_file(&q);
    let ed = uf_core::edit::Edit { rot: 0, flip: true, angle: 0.0, rect: [0.0, 0.0, 1.0, 1.0] };
    uf_core::edit::apply_edit(&mut c, &l.cache, id, ed, true, "x", 90).unwrap();
    if gainmap::file_has_gain_map(&p) {
        errs.push("nach dem Spiegeln noch Gain-Map".into());
    }
    if pixels(&p).len() != pixels(&v).len() {
        errs.push("nach dem Spiegeln andere Groesse".into());
    }
    let _ = fs::remove_dir_all(&l.base);
    assert!(errs.is_empty(), "\n{}\n", errs.join("\n"));
}

/// Bewegte Fotos (Pixel, Pixel mit Ultra HDR, altes MVIMG, Samsung, Live Photo): erkennen, Video herausloesen und
/// als Datei speichern, Originale unveraendert; Drehen erhaelt die Bewegung (Video dreht mit, hin und zurueck =
/// dieselbe Datei); Ersetzen mit neu gerechneten Bildpunkten nur nach ausdruecklicher Zustimmung
#[test]
fn motion_photos() {
    use uf_core::motion;
    let l = library("motion");
    let c = l.db.conn().unwrap();
    let id = |n: &str| -> i64 { c.query_row("SELECT asset_id FROM file WHERE rel_path=?", [n], |r| r.get(0)).unwrap() };
    let kind = |n: &str| motion::info(&c, id(n)).unwrap().map(|i| i.kind);
    let vid = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tools/test-formats/motion-clip.mp4")).unwrap();
    let rot0 = uf_core::orient::video_rotation_bytes(&vid).unwrap();
    let none = || -> anyhow::Result<Option<PathBuf>> { Ok(None) };
    let rescan = || {
        motion::scan_library(&l.db, &|| false).unwrap();
    };
    let mut errs = Vec::new();
    let embedded = [("motion-pixel.jpg", "google"), ("motion-pixel-hdr.jpg", "google"), ("motion-mvimg.jpg", "mvimg"), ("motion-samsung.jpg", "samsung")];
    let all: Vec<&str> = embedded.iter().map(|e| e.0).chain(["live-photo.heic", "live-photo.mov"]).collect();
    let sums: Vec<String> = all.iter().map(|n| sha(&l.lib.join(n))).collect();
    // erkennen
    for (n, k) in embedded.iter().chain([("live-photo.heic", "live")].iter()) {
        if kind(n).as_deref() != Some(*k) {
            errs.push(format!("{n}: erkannt als {:?} statt {k}", kind(n)));
        }
    }
    for n in ["jpeg-exif.jpg", "jpeg-ultrahdr.jpg", "heic-exif.heic", "gps-hoch.jpg", "live-photo.mov"] {
        if kind(n).is_some() {
            errs.push(format!("{n}: faelschlich bewegt ({:?})", kind(n)));
        }
    }
    // Raster: das MOV gehoert zum Live Photo, das Foto bleibt
    let tl = uf_core::library::timeline(&c).unwrap();
    if tl.ids.contains(&id("live-photo.mov")) || !tl.ids.contains(&id("live-photo.heic")) {
        errs.push("Raster: Live-Photo-MOV sichtbar oder Foto fehlt".into());
    }
    if uf_core::library::detail(&c, id("motion-pixel.jpg"), false).unwrap().motion.as_deref() != Some("google") {
        errs.push("Info: „Bewegtes Foto“ fehlt".into());
    }
    // Video herausloesen (Cache) und als Datei speichern
    let out = l.base.join("export");
    fs::create_dir_all(&out).unwrap();
    for (n, _) in embedded {
        match motion::ensure(&l.db, &l.cache, id(n), &none) {
            Ok(p) if fs::read(&p).unwrap() == vid => {}
            Ok(p) => errs.push(format!("{n}: Video im Cache ({}) ist nicht das eingebettete", p.display())),
            Err(e) => errs.push(format!("{n}: Video nicht herausgeloest: {e}")),
        }
        match motion::save_video(&l.db, &l.cache, id(n), &out, &none) {
            Ok(p) if fs::read(&p).unwrap() == vid && p.extension().map(|e| e == "mp4").unwrap_or(false) => {}
            r => errs.push(format!("{n}: Als Video speichern: {r:?}")),
        }
    }
    match motion::ensure(&l.db, &l.cache, id("live-photo.heic"), &none) {
        Ok(p) if p == l.lib.join("live-photo.mov") => {}
        r => errs.push(format!("Live Photo: Video {r:?}")),
    }
    // Originale beim Einlesen, Herausloesen und Speichern unveraendert
    for (n, s) in all.iter().zip(&sums) {
        if sha(&l.lib.join(n)) != *s {
            errs.push(format!("{n}: Original veraendert"));
        }
    }
    // Drehen: Bewegung bleibt, Video dreht mit; zurueck = wieder genau die Datei
    for (n, k) in embedded {
        let p = l.lib.join(n);
        let s0 = sha(&p);
        let hdr = uf_core::gainmap::file_has_gain_map(&p);
        let mut cm = l.db.conn().unwrap();
        if let Err(e) = uf_core::edit::rotate(&mut cm, &l.cache, id(n), true) {
            errs.push(format!("{n}: drehen: {e}"));
            continue;
        }
        rescan();
        if kind(n).as_deref() != Some(k) {
            errs.push(format!("{n}: nach dem Drehen {:?} statt {k}", kind(n)));
        }
        if hdr && !uf_core::gainmap::file_has_gain_map(&p) {
            errs.push(format!("{n}: Gain-Map beim Drehen verloren"));
        }
        match motion::ensure(&l.db, &l.cache, id(n), &none).map(|v| uf_core::orient::video_rotation(&v)) {
            Ok(Some(r)) if r == (rot0 + 90) % 360 => {}
            r => errs.push(format!("{n}: Video nach dem Drehen {r:?}, erwartet {}°", (rot0 + 90) % 360)),
        }
        uf_core::edit::rotate(&mut cm, &l.cache, id(n), false).unwrap();
        rescan();
        if sha(&p) != s0 {
            errs.push(format!("{n}: nach Drehen hin und zurueck nicht dieselbe Datei"));
        }
    }
    // Live Photo: das MOV dreht mit
    {
        let mut cm = l.db.conn().unwrap();
        let mov = l.lib.join("live-photo.mov");
        let r0 = uf_core::orient::video_rotation(&mov).unwrap();
        uf_core::edit::rotate(&mut cm, &l.cache, id("live-photo.heic"), true).unwrap();
        if uf_core::orient::video_rotation(&mov) != Some((r0 + 90) % 360) {
            errs.push(format!("Live Photo: MOV nach dem Drehen {:?}", uf_core::orient::video_rotation(&mov)));
        }
        uf_core::edit::rotate(&mut cm, &l.cache, id("live-photo.heic"), false).unwrap();
        rescan();
        if kind("live-photo.heic").as_deref() != Some("live") {
            errs.push("Live Photo: nach dem Drehen kein Paar mehr".into());
        }
    }
    // Zuschneiden und Original ersetzen: ohne Zustimmung abgelehnt, Datei unveraendert
    {
        let n = "motion-pixel.jpg";
        let p = l.lib.join(n);
        let s0 = sha(&p);
        let mut cm = l.db.conn().unwrap();
        let ed = uf_core::edit::Edit { rot: 0, flip: false, angle: 0.0, rect: [0.1, 0.1, 0.6, 0.7] };
        match uf_core::edit::apply_edit(&mut cm, &l.cache, id(n), ed, true, "x", 90) {
            Err(e) if e.to_string() == uf_core::edit::MOTION_LOSS => {}
            r => errs.push(format!("{n}: Ersetzen ohne Zustimmung {r:?}")),
        }
        if uf_core::edit::crop(&mut cm, &l.cache, id(n), [0.1, 0.1, 0.5, 0.5], true, 90).is_ok() {
            errs.push(format!("{n}: Zuschneiden (ersetzen) ohne Zustimmung"));
        }
        if sha(&p) != s0 {
            errs.push(format!("{n}: Datei trotz Ablehnung veraendert"));
        }
        // als neue Datei: Original samt Bewegung bleibt
        let q = uf_core::edit::apply_edit(&mut cm, &l.cache, id(n), ed, false, "kopie", 90).unwrap();
        if sha(&p) != s0 || q == p {
            errs.push(format!("{n}: „Als neue Datei“ hat das Original veraendert"));
        }
        let _ = fs::remove_file(&q);
        // mit Zustimmung: ersetzt, Bewegung weg; Sicherung zurueck = Original mit Bewegung
        uf_core::edit::apply_edit_m(&mut cm, &l.cache, id(n), ed, true, "x", 90, true).unwrap();
        rescan();
        if kind(n).is_some() || sha(&p) == s0 {
            errs.push(format!("{n}: Ersetzen mit Zustimmung {:?}", kind(n)));
        }
        let ids: Vec<i64> = cm
            .prepare("SELECT id FROM trash WHERE kind='backup' AND asset_id=?")
            .unwrap()
            .query_map([id(n)], |x| x.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        uf_core::trash::restore(&mut cm, &l.cache, Some(&ids), None).unwrap();
        rescan();
        if sha(&p) != s0 || kind(n).as_deref() != Some("google") {
            errs.push(format!("{n}: nach dem Wiederherstellen {:?}", kind(n)));
        }
    }
    // Live Photo loeschen: das MOV geht mit (als 1 Foto gezaehlt) und kommt mit zurueck
    {
        let mut cm = l.db.conn().unwrap();
        let (h, m) = (l.lib.join("live-photo.heic"), l.lib.join("live-photo.mov"));
        let d = uf_core::trash::delete(&mut cm, &[id("live-photo.heic")]).unwrap();
        if d.done != 1 || h.exists() || m.exists() {
            errs.push(format!("Live Photo loeschen: {} gezaehlt, Foto da {}, MOV da {}", d.done, h.exists(), m.exists()));
        }
        uf_core::trash::restore(&mut cm, &l.cache, None, Some(d.batch)).unwrap();
        rescan();
        if !h.exists() || !m.exists() || kind("live-photo.heic").as_deref() != Some("live") {
            errs.push("Live Photo: nach dem Wiederherstellen nicht beide da bzw. kein Paar".into());
        }
    }
    drop(c);
    let _ = fs::remove_dir_all(&l.base);
    assert!(errs.is_empty(), "\n{}\n", errs.join("\n"));
}

/// Drehen, das ein Duplikat eines anderen Fotos ergaebe: abgelehnt, Datei und Datenbank unveraendert
#[test]
fn rotate_into_duplicate_is_undone() {
    let l = library("dup");
    let a = l.lib.join("jpeg-exif.jpg");
    let b = fs::read(&a).unwrap();
    fs::write(l.lib.join("dup-orient6.jpg"), &b).unwrap();
    uf_core::orient::apply(&l.lib.join("dup-orient6.jpg"), uf_core::orient::jpeg_set_orient(&b, 6).unwrap()).unwrap();
    reindex(&l);
    let c0 = l.db.conn().unwrap();
    let id: i64 = c0.query_row("SELECT asset_id FROM file WHERE rel_path='jpeg-exif.jpg'", [], |r| r.get(0)).unwrap();
    let h0: String = c0.query_row("SELECT hash FROM asset WHERE id=?", [id], |r| r.get(0)).unwrap();
    let (s0, t0) = (sha(&a), mtime(&a));
    let res = uf_core::edit::rotate(&mut l.db.conn().unwrap(), &l.cache, id, true);
    assert!(res.as_ref().err().map(|e| e.to_string().contains("Duplikat")).unwrap_or(false), "erwartet Duplikat-Fehler, bekam {res:?}");
    assert_eq!(sha(&a), s0, "Datei muss unveraendert sein");
    assert_eq!(mtime(&a), t0);
    let h1: String = c0.query_row("SELECT hash FROM asset WHERE id=?", [id], |r| r.get(0)).unwrap();
    assert_eq!(h1, h0);
    let n: i64 = c0.query_row("SELECT COUNT(*) FROM trash", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0, "keine Sicherung uebrig");
    assert!(!l.lib.join(".unforget-papierkorb").exists());
    let _ = fs::remove_dir_all(&l.base);
}

fn reindex(l: &Lib) {
    let faces = Some(index::FaceOpts {
        models: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models"),
        device: uf_core::faces::Device::Cpu,
        min_size: 20.0,
    });
    index::run(&l.db, &l.cache, &index::Opts { threads: 4, engine: thumbs::Engine::Auto, faces, clip: None, ocr: None }, &index::Ctrl::default(), &|_, _| {}).unwrap();
}

/// Gesichter beim Drehen: benannte bleiben samt Namen (auch in die „falsche“ Richtung und zurueck), Ausschnitte
/// sind da; ein quer abgelegtes Foto ohne Namen wird nach dem Drehen neu erkannt
fn faces_survive(l: &Lib, before: &[Row]) -> Vec<String> {
    let mut errs = Vec::new();
    let c0 = l.db.conn().unwrap();
    c0.execute("INSERT INTO person(name, updated) VALUES('Testperson', 0)", []).unwrap();
    let pid = c0.last_insert_rowid();
    let named: Vec<&Exp> = EXPECT.iter().filter(|e| e.rotate && !e.video && e.faces > 0).collect();
    let count = |id: i64| -> (i64, i64) {
        c0.query_row(
            "SELECT COUNT(*), (SELECT COUNT(*) FROM face_label l JOIN face f ON f.id=l.face_id WHERE f.asset_id=?1) FROM face WHERE asset_id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    };
    let mut start = Vec::new();
    for e in &named {
        let r = before.iter().find(|r| r.name == e.name).unwrap();
        c0.execute("INSERT INTO face_label(face_id, person_id, state, updated) SELECT id, ?2, 'confirmed', 0 FROM face WHERE asset_id=?1", (r.id, pid)).unwrap();
        start.push((e.name, r.id, count(r.id)));
    }
    let side = before.iter().find(|r| r.name == "jpeg-sideways.jpg").unwrap().id;
    for cw in [true, false] {
        {
            let mut c = l.db.conn().unwrap();
            for (name, id, _) in &start {
                if let Err(x) = uf_core::edit::rotate(&mut c, &l.cache, *id, cw) {
                    errs.push(format!("{name}: drehen ({}): {x}", if cw { "rechts" } else { "zurück" }));
                }
            }
            if cw {
                uf_core::edit::rotate(&mut c, &l.cache, side, true).unwrap();
            }
        }
        reindex(l);
        for (name, id, n0) in &start {
            let n = count(*id);
            if n != *n0 {
                errs.push(format!("{name}: nach dem Drehen {} Gesichter/{} Namen statt {}/{}", n.0, n.1, n0.0, n0.1));
            }
            let fid: Option<i64> = c0.query_row("SELECT id FROM face WHERE asset_id=? ORDER BY idx LIMIT 1", [*id], |r| r.get(0)).ok();
            if fid.map(|f| library::face_crop(&l.db, &l.cache, f).is_err()).unwrap_or(false) {
                errs.push(format!("{name}: Gesichtsausschnitt fehlt nach dem Drehen"));
            }
        }
    }
    let n = count(side).0;
    if n < 4 {
        errs.push(format!("jpeg-sideways.jpg: nach dem Aufrichten nur {n} Gesichter"));
    }
    errs
}

/// Alle Dateien im Cache (Vorschaubilder, Gesichtsausschnitte) mit Aenderungszeit
fn cache_files(dir: &Path, out: &mut std::collections::BTreeMap<PathBuf, std::time::SystemTime>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            cache_files(&p, out);
        } else {
            out.insert(p.clone(), mtime(&p));
        }
    }
}

/// Neue Metadaten-Auswertung (meta_ver < META_VER): genau einmal nachlesen, dann Ruhe.
/// Unveraenderte Dateien zaehlen nicht als „geaendert“; Gesichter, Namen, Inhaltssuche, Vorschaubilder
/// und das Datum von Hand bleiben.
#[test]
fn stale_meta_read_once() {
    use std::sync::Mutex;
    let l = library("metaver");
    let snap = |l: &Lib| {
        let c = l.db.conn().unwrap();
        let q = |sql: &str| -> String {
            let mut s = c.prepare(sql).unwrap();
            let n = s.column_count();
            let rows: Vec<String> = s
                .query_map([], |r| Ok((0..n).map(|i| format!("{:?}", r.get_ref(i).unwrap())).collect::<Vec<_>>().join("|")))
                .unwrap()
                .map(|x| x.unwrap())
                .collect();
            rows.join("\n")
        };
        let mut files = std::collections::BTreeMap::new();
        cache_files(&l.base.join("cache"), &mut files);
        (
            q("SELECT id, asset_id, idx, x, y, w, h FROM face ORDER BY id"),
            q("SELECT face_id, person_id, state FROM face_label ORDER BY face_id"),
            q("SELECT asset_id, model, emb FROM clip ORDER BY asset_id"),
            q("SELECT asset_id, step, ver, state FROM job ORDER BY asset_id, step"),
            q("SELECT id, hash, thumb, taken_at, day, date_src, date_fix, orient, width, height FROM asset ORDER BY id"),
            files,
        )
    };
    // vorher: ein Name, Inhaltssuche (Platzhalter), ein Datum von Hand
    {
        let mut c = l.db.conn().unwrap();
        let face: i64 = c.query_row("SELECT id FROM face ORDER BY id LIMIT 1", [], |r| r.get(0)).unwrap();
        c.execute("INSERT INTO person(name, updated) VALUES('Testname', 1)", []).unwrap();
        c.execute("INSERT INTO face_label(face_id, person_id, state, updated) VALUES(?, (SELECT id FROM person WHERE name='Testname'), 'confirmed', 1)", [face])
            .unwrap();
        c.execute("INSERT OR REPLACE INTO clip(asset_id, model, emb) SELECT id, 'test', x'0102' FROM asset", []).unwrap();
        let first: i64 = c.query_row("SELECT MIN(id) FROM asset", [], |r| r.get(0)).unwrap();
        uf_core::edit::set_date(&mut c, &[first], Some(1_000_000_000_000)).unwrap();
    }
    let before = snap(&l);
    let n: i64 = l.db.conn().unwrap().query_row("SELECT COUNT(*) FROM asset", [], |r| r.get(0)).unwrap();
    // aeltere Auswertung vortaeuschen
    l.db.conn().unwrap().execute("UPDATE asset SET meta_ver=1", []).unwrap();

    let run = || {
        let meta_total = Mutex::new(0u64);
        let p = index::run(&l.db, &l.cache, &opts(), &index::Ctrl::default(), &|p: &index::Progress, _| {
            if p.phase == "meta" {
                let mut m = meta_total.lock().unwrap();
                *m = (*m).max(p.total);
            }
        })
        .unwrap();
        let m = *meta_total.lock().unwrap();
        (p, m)
    };
    let (p1, read1) = run();
    let stale: i64 = l.db.conn().unwrap().query_row("SELECT COUNT(*) FROM asset WHERE meta_ver<?", [uf_core::meta::META_VER], |r| r.get(0)).unwrap();
    let (p2, read2) = run();
    let after = snap(&l);
    let _ = fs::remove_dir_all(&l.base);

    let mut errs = Vec::new();
    if read1 as i64 != n {
        errs.push(format!("1. Lauf: {read1} statt {n} Dateien nachgelesen"));
    }
    if stale != 0 {
        errs.push(format!("nach dem 1. Lauf noch {stale} von {n} mit alter Auswertung"));
    }
    if p1.added != 0 || p1.changed != 0 {
        errs.push(format!("1. Lauf meldet {} neu, {} geaendert (Dateien sind unveraendert)", p1.added, p1.changed));
    }
    if p1.refreshed as i64 != n {
        errs.push(format!("1. Lauf meldet {} statt {n} einmalig neu ausgewertet", p1.refreshed));
    }
    if read2 != 0 || p2.added != 0 || p2.changed != 0 || p2.refreshed != 0 {
        errs.push(format!("2. Lauf: {read2} nachgelesen, {} neu, {} geaendert – erwartet 0", p2.added, p2.changed));
    }
    for (what, a, b) in [
        ("Gesichter", &before.0, &after.0),
        ("Namen", &before.1, &after.1),
        ("Inhaltssuche", &before.2, &after.2),
        ("Auftraege (Gesichter usw.)", &before.3, &after.3),
        ("Assets (Vorschau-Status, Datum, Datum von Hand, Ausrichtung)", &before.4, &after.4),
    ] {
        if a != b {
            errs.push(format!("{what} veraendert"));
        }
    }
    if before.5 != after.5 {
        let changed = before.5.iter().filter(|(k, v)| after.5.get(*k) != Some(*v)).count();
        errs.push(format!("{changed} Vorschaubilder/Gesichtsausschnitte neu geschrieben oder weg"));
    }
    assert!(errs.is_empty(), "\n{}\n", errs.join("\n"));
}
