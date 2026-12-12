// Dokumente-Test: Testdokumente (tests/fixtures/docs, erfundene Inhalte) einlesen und pruefen, was Unforget daraus macht –
// Text, Seiten, Datum, Vorschaubild, Volltextsuche; Dokument-Ordner in einer Foto-Bibliothek; geschuetzte PDF.
// Testdokumente: `powershell -File tools/test-formats/make.ps1 -Docs`; braucht PDFium (tools/pdfium/fetch.ps1).
// Laeuft mit `cargo test -p uf-core --test documents -- --nocapture` und vor jedem Release.
use chrono::TimeZone;
use std::fs;
use std::path::{Path, PathBuf};
use uf_core::{db::Db, docs, index, library, thumbs};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn local(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> i64 {
    chrono::Local.with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap().timestamp_millis()
}

struct Lib {
    base: PathBuf,
    db: Db,
    cache: thumbs::Cache,
}

/// Foto-Bibliothek lib/ mit einem Foto und dem Dokument-Ordner lib/Dokumente darin
fn library() -> Lib {
    let base = std::env::temp_dir().join(format!("uf-docs-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let lib = base.join("lib");
    let dl = lib.join("Dokumente");
    fs::create_dir_all(dl.join("Unterordner")).unwrap();
    for e in fs::read_dir(fixtures().join("docs")).unwrap().flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if n.ends_with(".json") {
            continue;
        }
        // die ODT in einem Unterordner
        let dst = if n.ends_with(".odt") { dl.join("Unterordner").join(&n) } else { dl.join(&n) };
        fs::copy(e.path(), dst).unwrap();
    }
    fs::copy(fixtures().join("src/gps-hoch.jpg"), lib.join("foto.jpg")).unwrap();
    // festes Aenderungsdatum (lokal 2021-03-04 05:06), damit die Datumsquelle eindeutig ist
    let t = chrono::NaiveDate::from_ymd_opt(2021, 3, 4).unwrap().and_hms_opt(5, 6, 0).unwrap().and_local_timezone(chrono::Local).unwrap();
    for p in walk(&lib) {
        fs::File::options().write(true).open(&p).unwrap().set_modified(std::time::SystemTime::from(t)).unwrap();
    }
    let db = Db::open(&base.join("t.db")).unwrap();
    let cache = thumbs::Cache::new(&base.join("cache"));
    let c = db.conn().unwrap();
    library::add_root(&c, &lib.display().to_string()).unwrap();
    library::add_root_area(&c, &dl.display().to_string(), "documents").unwrap();
    // gleicher Ordner noch einmal bzw. in einem anderen Dokument-Ordner: abgelehnt
    assert!(library::add_root_area(&c, &dl.display().to_string(), "documents").is_err());
    assert!(library::add_root_area(&c, &dl.join("Unterordner").display().to_string(), "documents").is_err());
    let opts = index::Opts { threads: 4, engine: thumbs::Engine::Auto, faces: None, clip: None, ocr: ocr_opts() };
    index::run(&db, &cache, &opts, &index::Ctrl::default(), &|_, _| {}).unwrap();
    Lib { base, db, cache }
}

/// Texterkennung mit den Modellen aus src-tauri/models/ocr (tools/ocr-model/fetch.ps1)
fn ocr_opts() -> Option<index::OcrOpts> {
    let model = uf_core::ocr::find_model(&[Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models")])
        .expect("Modelle der Texterkennung fehlen – bitte `powershell -File tools/ocr-model/fetch.ps1` ausfuehren");
    Some(index::OcrOpts { model, device: uf_core::faces::Device::Cpu })
}

fn day(ms: i64) -> String {
    chrono::Local.timestamp_millis_opt(ms).unwrap().format("%Y-%m-%d").to_string()
}

fn walk(d: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    for e in fs::read_dir(d).unwrap().flatten() {
        if e.path().is_dir() {
            v.extend(walk(&e.path()));
        } else {
            v.push(e.path());
        }
    }
    v
}

#[test]
fn documents() {
    let l = library();
    let c = l.db.conn().unwrap();
    let all = docs::list(&c, "", None).unwrap();
    println!("\n{:<36} {:<5} {:<6} {:>5} {:>6} {:<4} {:<22} {:<22} {:<9} {:>9} {:<4} {:<30} {}", "Datei", "Art", "Seiten", "Zeich", "Vorsch", "OCR", "Datum", "Quelle", "Typ", "Betrag", "", "Absender", "Fristen");
    for d in &all {
        let dues: Vec<String> = docs::detail(&c, d.id).unwrap().dues.iter().map(|x| format!("{} {}", x.kind, day(x.at.unwrap_or(0)))).collect();
        println!(
            "{:<36} {:<5} {:<6} {:>5} {:>6} {:<4} {:<22} {:<22} {:<9} {:>9} {:<4} {:<30} {}",
            d.name,
            d.kind,
            d.pages.map(|p| p.to_string()).unwrap_or_default(),
            d.chars.unwrap_or(0),
            d.thumb,
            if d.needs_ocr { "ja" } else { "" },
            chrono::Local.timestamp_millis_opt(d.date).unwrap().format("%Y-%m-%d %H:%M"),
            d.date_src.clone().unwrap_or_default(),
            d.dtype.clone().unwrap_or_default(),
            d.amount.map(|a| format!("{a:.2}")).unwrap_or_default(),
            d.currency.clone().unwrap_or_default(),
            d.sender.clone().unwrap_or_default(),
            dues.join(", ")
        );
    }
    let by = |n: &str| all.iter().find(|d| d.name == n).unwrap_or_else(|| panic!("{n} fehlt"));
    let text = |n: &str| docs::detail(&c, by(n).id).unwrap().text;

    // Sperrdatei nicht, alles andere ja (auch im Unterordner)
    assert_eq!(all.len(), 9, "{:?}", all.iter().map(|d| &d.name).collect::<Vec<_>>());
    assert!(all.iter().all(|d| !d.name.starts_with("~$")));

    // Text-PDF: 2 Seiten, Absender, Betrag mit €, Datum aus dem Namen, Vorschau der ersten Seite
    let r = by("2024-03-12 Rechnung Musterwerk.pdf");
    let t = text(&r.name);
    assert_eq!((r.kind.as_str(), r.pages, r.needs_ocr, r.thumb), ("doc", Some(2), false, 1));
    for s in ["Musterwerk Beispiel GmbH", "Gesamtbetrag: 123,45 €", "Zahlbar bis 26.03.2024", "Gewährleistung: 24 Monate", "Ölfilter"] {
        assert!(t.contains(s), "Rechnung ohne „{s}“:\n{t}");
    }
    assert_eq!(r.title.as_deref(), Some("Rechnung 2024-0815"));
    // Seitengrenze als Seitenvorschub, „Gewährleistung“ steht auf Seite 2
    let pages: Vec<&str> = t.split('\u{c}').collect();
    assert_eq!(pages.len(), 2);
    assert!(pages[1].contains("Gewährleistung") && !pages[0].contains("Gewährleistung"));
    // Datum aus dem Text (Rechnungsdatum), Art, Betrag, Absender, Fristen (zahlbar bis, Gewaehrleistung 24 Monate)
    assert_eq!(r.date_src.as_deref(), Some(docs::SRC_TEXT));
    assert_eq!(day(r.date), "2024-03-12");
    let facts = |d: &docs::Item| (d.dtype.clone(), d.amount, d.currency.clone(), d.sender.clone());
    let dues = |id: i64| docs::detail(&c, id).unwrap().dues.iter().map(|x| format!("{} {}", x.kind, day(x.at.unwrap()))).collect::<Vec<_>>().join(", ");
    let inv = (Some("invoice".to_string()), Some(123.45), Some("EUR".to_string()), Some("Musterwerk Beispiel GmbH".to_string()));
    assert_eq!(facts(r), inv);
    assert_eq!(dues(r.id), "pay 2024-03-26, warranty 2026-03-12");
    let pg = docs::page_image(&l.db, &l.cache, r.id, 1).unwrap();
    let img = image::open(&pg).unwrap();
    assert!(img.width() == 1400 && img.height() > 1900, "Seite 2: {}×{}", img.width(), img.height());

    // gescannte PDF: ein Bild ohne Textebene -> Text per Texterkennung, Vorschau trotzdem
    let s = by("scan-rechnung.pdf");
    assert_eq!((s.pages, s.needs_ocr, s.thumb), (Some(1), false, 1));
    let sd = docs::detail(&c, s.id).unwrap();
    assert_eq!(sd.src.as_deref(), Some("pdf+ocr"));
    for x in ["Rechnung Nr. 2024-0815", "Rechnungsdatum: 12.03.2024", "Ölfilter Premium", "Gesamtbetrag: 123,45 €", "Zahlbar bis 26.03.2024"] {
        assert!(sd.text.contains(x), "Scan ohne „{x}“:\n{}", sd.text);
    }
    let lines: String = c.query_row("SELECT lines FROM doc_page WHERE asset_id=? AND page=0", [s.id], |r| r.get(0)).unwrap();
    assert!(serde_json::from_str::<Vec<serde_json::Value>>(&lines).unwrap().len() >= 10);
    // Angaben auch aus dem erkannten Text
    assert_eq!(facts(s), inv);
    assert_eq!((day(s.date), s.date_src.as_deref()), ("2024-03-12".to_string(), Some(docs::SRC_TEXT)));
    assert_eq!(dues(s.id), "pay 2024-03-26");

    // Fotos eines Kassenzettels im Dokument-Ordner: Dokument (nicht in der Zeitleiste), Vorschau, keine Gesichter,
    // Text per Texterkennung – auch quer abgelegt und schraeg fotografiert, mit den Preisen in derselben Zeile
    let k = by("kassenzettel.jpg");
    assert_eq!((k.kind.as_str(), k.needs_ocr, k.thumb), ("photo", false, 1));
    for n in ["kassenzettel.jpg", "kassenzettel-quer.jpg", "kassenzettel-schraeg.jpg"] {
        let t = text(n);
        for x in ["Bäckerei Sonnenschein", "12345 Musterstadt", "1 x Bauernbrot", "SUMME EUR\t7,80", "Rückgeld\t2,20", "15.04.2024"] {
            assert!(t.contains(x), "{n} ohne „{x}“:\n{t}");
        }
        let d = by(n);
        assert_eq!(facts(d), (Some("receipt".into()), Some(7.8), Some("EUR".into()), Some("Bäckerei Sonnenschein".into())), "{n}");
        assert_eq!((day(d.date), d.date_src.as_deref()), ("2024-04-15".to_string(), Some(docs::SRC_TEXT)), "{n}");
    }
    let tl = library::timeline(&c).unwrap();
    assert_eq!(tl.ids.len(), 1, "Zeitleiste soll nur foto.jpg haben");
    assert!(!tl.ids.contains(&k.id));
    let faces_jobs: i64 = c.query_row("SELECT COUNT(*) FROM job WHERE asset_id=? AND step='faces'", [k.id], |r| r.get(0)).unwrap();
    assert_eq!(faces_jobs, 0);

    // Word: Kopfzeile zuerst, Tabelle, &, Erstelldatum, kein Vorschaubild (Symbol)
    let g = by("garantie.docx");
    let t = text(&g.name);
    let (head, body) = (t.find("Elektro Blitz KG").expect(&t), t.find("Garantiekarte").expect(&t));
    assert!(head < body);
    for s in ["„Sauber & Schnell 3000“", "SN-998877", "549,00 €", "Garantie: 2 Jahre"] {
        assert!(t.contains(s), "Word ohne „{s}“:\n{t}");
    }
    assert_eq!((g.thumb, g.title.as_deref()), (-1, Some("Garantiekarte Waschmaschine")));
    // Kaufdatum aus dem Text (das Erstelldatum der Datei bleibt in created), Garantie 2 Jahre ab Kauf
    assert_eq!((day(g.date), g.date_src.as_deref()), ("2024-02-01".to_string(), Some(docs::SRC_TEXT)));
    assert_eq!(docs::detail(&c, g.id).unwrap().created, Some(chrono::Utc.with_ymd_and_hms(2024, 2, 1, 9, 30, 0).unwrap().timestamp_millis()));
    assert_eq!(facts(g), (Some("warranty".into()), Some(549.0), Some("EUR".into()), Some("Elektro Blitz KG".into())));
    assert_eq!(dues(g.id), "warranty 2026-02-01");

    // Excel: beide Blaetter, Zahlen ohne „.0“
    let t = text("haushaltsbuch.xlsx");
    for s in ["[Ausgaben]", "Heizöl\t1234.5", "Versicherung Kfz\t389", "[Notizen]", "Steuerberater anrufen"] {
        assert!(t.contains(s), "Excel ohne „{s}“:\n{t}");
    }

    // ODT (im Unterordner): Tab, Leerzeichen <text:s>, Erstelldatum ohne Zone = Ortszeit
    let o = by("vertrag.odt");
    let t = text(&o.name);
    for s in ["Mietvertrag", "Hausverwaltung Beispiel & Söhne", "Miete:\t850,00 €", "Der Vertrag endet am  31.12.2025."] {
        assert!(t.contains(s), "ODT ohne „{s}“:\n{t:?}");
    }
    // kein Datum im Text (nur das Vertragsende) -> Erstelldatum der Datei
    assert_eq!((o.date, o.date_src.as_deref()), (local(2023, 11, 20, 14, 0), Some(docs::SRC_DOC)));
    assert_eq!(facts(o), (Some("contract".into()), Some(850.0), Some("EUR".into()), Some("Hausverwaltung Beispiel & Söhne".into())));
    assert_eq!(dues(o.id), "end 2025-12-31");
    // Tabelle: keine Art; geschuetzte PDF: Art aus dem Namen
    assert_eq!(facts(by("haushaltsbuch.xlsx")), (None, None, None, None));

    // PDF mit Passwort: Fehler vermerkt, aber unter dem Namen findbar
    let p = by("kontoauszug-geschuetzt.pdf");
    let err: String = c.query_row("SELECT err FROM job WHERE asset_id=? AND step='text' AND state=-1", [p.id], |r| r.get(0)).unwrap();
    assert!(err.contains("Passwort"), "{err}");
    assert_eq!(docs::list(&c, "kontoauszug", None).unwrap().iter().map(|d| d.id).collect::<Vec<_>>(), vec![p.id]);
    assert_eq!(p.dtype.as_deref(), Some("bank"));

    // Suche: Wortanfang, ohne Umlaut, Wortfolge, Dateiname, mehrere Woerter
    let ids = |q: &str| docs::list(&c, q, None).unwrap().iter().map(|d| d.name.clone()).collect::<Vec<_>>();
    // Text-PDF und (per Texterkennung) der Scan
    let mut g2 = ids("gesamtbetr");
    g2.sort();
    assert_eq!(g2, vec![r.name.clone(), "scan-rechnung.pdf".to_string()]);
    assert_eq!(ids("heizol"), vec!["haushaltsbuch.xlsx".to_string()]);
    assert_eq!(ids("\"Sauber & Schnell\""), vec!["garantie.docx".to_string()]);
    let brezel = ids("brezel");
    assert_eq!(brezel.len(), 3, "{brezel:?}");
    // mitten im Wort (zusammengesetzte Woerter): „brot“ in „Bauernbrot“, „bedingung“ in „Geschäftsbedingungen“
    assert_eq!(ids("brot").len(), 3);
    assert_eq!(ids("bedingung"), vec![r.name.clone()]);
    assert_eq!(ids("sauber 3000"), vec!["garantie.docx".to_string()]);
    let rech = ids("rechnung");
    assert!(rech.contains(&r.name) && rech.contains(&"scan-rechnung.pdf".to_string()), "{rech:?}");
    assert_eq!(ids("rechnung 123,45").len(), 2);
    assert_eq!(ids("\"Bauernbrot 4,20\"").len(), 3);
    assert!(ids("gibtsnicht").is_empty());
    let hit = docs::list(&c, "gewährleistung", None).unwrap();
    let snip = hit[0].snippet.clone().unwrap();
    assert!(snip.contains('\u{1}') && snip.contains('\u{2}'), "{snip:?}");

    // Zaehler
    let n = docs::counts(&c).unwrap();
    assert_eq!((n.docs, n.roots), (9, 1));
    assert_eq!(n.needs_ocr, 0, "alles erkannt");
    assert!(n.types.contains(&("receipt".to_string(), 3)) && n.types.contains(&("invoice".to_string(), 2)), "{:?}", n.types);
    // nach Art filtern ("" = ohne Art), auch zusammen mit der Suche
    assert_eq!(docs::list(&c, "", Some("receipt")).unwrap().len(), 3);
    assert_eq!(docs::list(&c, "", Some("")).unwrap().iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), vec!["haushaltsbuch.xlsx"]);
    assert_eq!(docs::list(&c, "rechnung", Some("invoice")).unwrap().len(), 2);
    assert!(docs::list(&c, "brezel", Some("invoice")).unwrap().is_empty());

    // zweiter Lauf: nichts neu zu lesen
    let mut phases = std::collections::HashSet::new();
    let rec = std::sync::Mutex::new(&mut phases);
    let opts = index::Opts { threads: 2, engine: thumbs::Engine::Auto, faces: None, clip: None, ocr: ocr_opts() };
    let p2 = index::run(&l.db, &l.cache, &opts, &index::Ctrl::default(), &|p, _| {
        rec.lock().unwrap().insert(p.phase.clone());
    })
    .unwrap();
    assert_eq!((p2.added, p2.changed), (0, 0));
    assert!(!phases.contains("docs") && !phases.contains("ocr") && !phases.contains("facts"), "{phases:?}");

    // Korrekturen von Hand haben Vorrang und ueberstehen eine neue Auswertung; zuruecksetzen = wieder erkannt
    let cfg = uf_core::dates::DateCfg::from_settings(&uf_core::db::settings_all(&c).unwrap());
    let dev = docs::device_id(&c).unwrap();
    docs::set_fact(&c, k.id, "sender", Some(serde_json::json!("  Bäckerei am Markt ")), &dev).unwrap();
    docs::set_fact(&c, k.id, "amount", Some(serde_json::json!(8.1)), &dev).unwrap();
    docs::set_fact(&c, k.id, "dtype", Some(serde_json::json!("other")), &dev).unwrap();
    docs::set_fact(&c, k.id, "currency", Some(serde_json::Value::Null), &dev).unwrap();
    assert!(docs::set_fact(&c, k.id, "dtype", Some(serde_json::json!("unsinn")), &dev).is_err());
    assert!(docs::set_fact(&c, k.id, "name", Some(serde_json::json!("x")), &dev).is_err());
    docs::refresh_facts(&c, k.id, &cfg, &dev).unwrap();
    let kd = docs::detail(&c, k.id).unwrap();
    assert_eq!(facts(&kd.item), (Some("other".into()), Some(8.1), None, Some("Bäckerei am Markt".into())));
    assert_eq!(kd.auto.sender.as_deref(), Some("Bäckerei Sonnenschein"));
    docs::set_fact(&c, k.id, "sender", None, &dev).unwrap();
    docs::set_fact(&c, k.id, "currency", None, &dev).unwrap();
    let kd = docs::detail(&c, k.id).unwrap();
    assert_eq!((kd.item.sender.as_deref(), kd.item.currency.as_deref()), (Some("Bäckerei Sonnenschein"), Some("EUR")));
    assert_eq!(kd.user, serde_json::json!({"amount": 8.1, "dtype": "other"}));

    // Datum von Hand und zurueck (wieder das Datum im Text)
    let mut cm = l.db.conn().unwrap();
    uf_core::edit::set_date(&mut cm, &[r.id], Some(local(2024, 3, 13, 12, 0))).unwrap();
    let rd = docs::detail(&c, r.id).unwrap();
    assert_eq!((day(rd.item.date), rd.item.date_src.as_deref(), rd.date_fixed), ("2024-03-13".to_string(), Some(uf_core::dates::SRC_MANUAL), true));
    docs::refresh_facts(&c, r.id, &cfg, &dev).unwrap();
    assert_eq!(docs::detail(&c, r.id).unwrap().item.date_src.as_deref(), Some(uf_core::dates::SRC_MANUAL));
    uf_core::edit::set_date(&mut cm, &[r.id], None).unwrap();
    assert_eq!(docs::detail(&c, r.id).unwrap().item.date_src.as_deref(), Some(docs::SRC_TEXT));

    // Fristen: von Hand (bleibt bei neuer Auswertung), erkannte entfernen, erledigt, Erinnerung
    let soon = chrono::Local::now().timestamp_millis() + 5 * 86_400_000;
    docs::set_due(&c, r.id, "pay", Some(soon), false, &cfg, &dev).unwrap();
    docs::set_due(&c, r.id, "warranty", None, false, &cfg, &dev).unwrap();
    docs::refresh_facts(&c, r.id, &cfg, &dev).unwrap();
    let rd = docs::detail(&c, r.id).unwrap();
    assert_eq!(rd.dues.iter().map(|x| (x.kind.as_str(), x.at, x.src.as_str())).collect::<Vec<_>>(), vec![("pay", Some(soon), "user"), ("warranty", None, "user")]);
    let up = docs::upcoming(&c).unwrap();
    assert_eq!(up.iter().map(|u| (u.id, u.kind.as_str())).collect::<Vec<_>>(), vec![(r.id, "pay")]);
    assert_eq!((up[0].amount, up[0].sender.as_deref()), (Some(123.45), Some("Musterwerk Beispiel GmbH")));
    let it = docs::list(&c, "", None).unwrap().into_iter().find(|d| d.id == r.id).unwrap();
    assert_eq!((it.due_kind.as_deref(), it.due_at), (Some("pay"), Some(soon)));
    assert_eq!(docs::counts(&c).unwrap().due, 1);
    docs::due_done(&c, r.id, "pay", true, &dev).unwrap();
    assert!(docs::upcoming(&c).unwrap().is_empty());
    assert_eq!(docs::counts(&c).unwrap().due, 0);
    docs::set_due(&c, r.id, "pay", None, true, &cfg, &dev).unwrap();
    docs::set_due(&c, r.id, "warranty", None, true, &cfg, &dev).unwrap();
    assert_eq!(dues(r.id), "pay 2024-03-26, warranty 2026-03-12");

    // Vorschlag aus den Fotos angenommen: zieht in die Dokumente um, wird gelesen; zurueck zu den Fotos
    let foto: i64 = c.query_row("SELECT id FROM asset WHERE name='foto.jpg'", [], |r| r.get(0)).unwrap();
    docs::pick(&mut cm, &[foto], true).unwrap();
    assert!(library::timeline(&c).unwrap().ids.is_empty());
    index::run(&l.db, &l.cache, &opts, &index::Ctrl::default(), &|_, _| {}).unwrap();
    let fd = docs::detail(&c, foto).unwrap();
    assert!(fd.item.picked && fd.src.as_deref() == Some("ocr"), "{:?}", fd.src);
    assert!(docs::unpick(&c, k.id).is_err(), "Dokument-Ordner: nicht zurueck");
    docs::unpick(&c, foto).unwrap();
    assert_eq!(library::timeline(&c).unwrap().ids, vec![foto]);
    let (area, src): (String, String) = c.query_row("SELECT area, date_src FROM asset WHERE id=?", [foto], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((area.as_str(), src.as_str()), ("photos", uf_core::dates::SRC_EXIF));

    // Aenderungsprotokoll (fuer den Abgleich): Korrekturen, Fristen, Datum, Vorschlaege, Favoriten, eigene Alben –
    // je Schluessel nur der neueste Stand, Fotos ueber den Hash
    uf_core::db::fav_set(&mut cm, &[foto], true).unwrap();
    let alb = uf_core::albums::create(&c, "Belege", &[foto]).unwrap();
    let log = uf_core::changes::since(&c, 0).unwrap();
    let hash = |id: i64| uf_core::changes::hash_of(&c, id).unwrap();
    let get = |kind: &str, key: &str| log.iter().filter(|x| x.kind == kind && x.key == key).collect::<Vec<_>>();
    assert_eq!(get("doc", &hash(k.id)).len(), 1, "nur der neueste Stand");
    assert_eq!(get("doc", &hash(k.id))[0].value, Some(serde_json::json!({"amount": 8.1, "dtype": "other"})));
    assert_eq!(get("date", &hash(r.id))[0].value, None, "Korrektur wieder entfernt");
    assert_eq!(get("doc_due", &format!("{}|pay", hash(r.id)))[0].value, None, "zurueck auf erkannt");
    assert_eq!(get("doc_pick", &hash(foto))[0].value, Some(serde_json::json!(0)));
    assert_eq!(get("fav", &hash(foto))[0].value, Some(serde_json::json!(true)));
    let ak = log.iter().find(|x| x.kind == "album").unwrap();
    assert!(ak.key.starts_with("manual:") && ak.value.as_ref().unwrap()["title"] == "Belege", "{ak:?}");
    assert!(log.iter().any(|x| x.kind == "album_asset" && x.key == format!("{}|{}", ak.key, hash(foto))));
    let last = log.last().unwrap().seq;
    uf_core::albums::delete(&c, &alb).unwrap();
    let newer = uf_core::changes::since(&c, last).unwrap();
    assert_eq!((newer.len(), newer[0].kind.as_str(), newer[0].value.clone()), (1, "album", None), "nur das Neue seit dem letzten Abruf");
    assert!(log.iter().all(|x| x.device == dev));

    // Ordnen (D4): Vorschau mit Art/Absender/Datum, im Dokument-Ordner umsortieren, Datenbank nachgefuehrt, zuruecknehmen
    use uf_core::organize;
    let cfg = organize::Cfg { area: "documents".into(), mode: "inplace".into(), ..Default::default() };
    let plan = organize::plan_docs(&c, &cfg, None).unwrap();
    let dst = |id: i64| plan.groups.iter().find(|g| g[0].asset == id).map(|g| g[0].dir.iter().chain([&g[0].name]).cloned().collect::<Vec<_>>().join("/")).unwrap();
    assert_eq!(dst(r.id), "2024/Rechnungen/2024-03-12 Rechnung Musterwerk Beispiel GmbH.pdf");
    assert_eq!(dst(g.id), "2024/Garantien/2024-02-01 Garantie Elektro Blitz KG.docx");
    assert_eq!(dst(by("haushaltsbuch.xlsx").id), "2024/Sonstiges/2024-01-02 Dokument.xlsx");
    let scan = dst(s.id);
    assert!(scan.starts_with("2024/Rechnungen/2024-03-12 Rechnung Musterwerk Beispiel GmbH"), "{scan}");
    assert_ne!(scan, dst(r.id), "gleiche Namen bekommen _2");
    let pv = plan.preview();
    assert_eq!((pv.files, pv.ops, pv.same, pv.no_target), (9, 9, 0, 0));
    // nur umbenennen (Ordner leer): bleibt im selben Ordner, englische Woerter
    let en = organize::Cfg { area: "documents".into(), mode: "inplace".into(), lang: "en".into(), doc_dir_tpl: String::new(), doc_file_tpl: "{TYPE} {AMOUNT} {CURRENCY} {SENDER}".into(), ..Default::default() };
    let p2 = organize::plan_docs(&c, &en, None).unwrap();
    let o = p2.groups.iter().find(|g| g[0].asset == by("vertrag.odt").id).unwrap();
    assert_eq!((o[0].dir.join("/"), o[0].name.as_str()), ("Unterordner".to_string(), "Contract 850.00 EUR Hausverwaltung Beispiel & Söhne.odt"));
    let none = organize::plan_docs(&c, &en, None).unwrap();
    assert!(none.groups.iter().any(|g| g[0].name == "Bank.pdf"), "leere Platzhalter ohne Reste");

    let before = docs::detail(&c, r.id).unwrap().files[0].path.clone();
    let st = organize::run(&l.db, &plan, uf_core::fsops::NoTrash::Keep, &std::sync::atomic::AtomicBool::new(false), &|_| {}).unwrap();
    assert_eq!((st.moved, st.errors), (9, 0), "{:?}", st.failed);
    let after = docs::detail(&c, r.id).unwrap().files[0].path.clone();
    assert!(after.replace('\\', "/").ends_with("Dokumente/2024/Rechnungen/2024-03-12 Rechnung Musterwerk Beispiel GmbH.pdf"), "{after}");
    assert!(Path::new(&after).is_file() && !Path::new(&before).exists());
    // Angaben und Korrekturen haengen am Inhalt, nicht am Pfad
    assert_eq!(facts(&docs::detail(&c, r.id).unwrap().item), inv);
    assert_eq!(docs::list(&c, "", None).unwrap().len(), 9);
    // neue Namen in Liste, Detailansicht und Suche (Fehler 0.1.13: Liste zeigte die alten Namen)
    let old_name = r.name.clone();
    let new_name = "2024-03-12 Rechnung Musterwerk Beispiel GmbH.pdf";
    let in_list = |n: &str| docs::list(&c, "", None).unwrap().iter().any(|d| d.name == n);
    assert!(in_list(new_name) && !in_list(&old_name), "Liste: neuer Name");
    assert_eq!(docs::detail(&c, r.id).unwrap().item.name, new_name);
    let xl = by("haushaltsbuch.xlsx").id;
    assert_eq!(docs::detail(&c, xl).unwrap().item.name, "2024-01-02 Dokument.xlsx");
    let fts_name = |id: i64| c.query_row("SELECT name FROM doc_fts WHERE rowid=?", [id], |r| r.get::<_, String>(0)).unwrap();
    let tri_name = |id: i64| c.query_row("SELECT name FROM doc_tri WHERE rowid=?", [id], |r| r.get::<_, String>(0)).unwrap();
    assert!(fts_name(xl).contains("Dokument") && !fts_name(xl).to_lowercase().contains("haushaltsbuch"), "{}", fts_name(xl));
    assert_eq!(fts_name(xl), tri_name(xl));
    assert!(docs::list(&c, "Dokument", None).unwrap().iter().any(|d| d.id == xl), "Suche findet den neuen Namen");
    let st = organize::undo(&l.db, st.journal.unwrap(), "de", &std::sync::atomic::AtomicBool::new(false), &|_| {}).unwrap();
    assert_eq!(st.errors, 0, "{:?}", st.failed);
    assert_eq!(docs::detail(&c, r.id).unwrap().files[0].path, before);
    assert!(Path::new(&before).is_file());
    // Zuruecknehmen: wieder die alten Namen, auch in der Suche
    assert!(in_list(&old_name) && !in_list(new_name), "Liste: alter Name zurueck");
    assert_eq!(docs::detail(&c, xl).unwrap().item.name, "haushaltsbuch.xlsx");
    assert!(fts_name(xl).to_lowercase().contains("haushaltsbuch"), "{}", fts_name(xl));
    assert!(docs::list(&c, "haushaltsbuch", None).unwrap().iter().any(|d| d.id == xl), "Suche findet den alten Namen wieder");
    // Datenbank aus 0.1.13 (Name passt zu keiner Datei mehr): beim Start einmal nachgefuehrt
    c.execute("UPDATE asset SET name='veralteter Name.xlsx' WHERE id=?", [xl]).unwrap();
    assert_eq!(docs::fix_stale_names(&c).unwrap(), 1);
    assert_eq!(docs::detail(&c, xl).unwrap().item.name, "haushaltsbuch.xlsx");
    assert!(fts_name(xl).to_lowercase().contains("haushaltsbuch"));
    c.execute("UPDATE asset SET name='veralteter Name.xlsx' WHERE id=?", [xl]).unwrap();
    assert_eq!(docs::fix_stale_names(&c).unwrap(), 0, "nur einmal");
    docs::rename_asset(&c, xl, "haushaltsbuch.xlsx").unwrap();

    // Nach Ausschnitt finden und ordnen: Text findet ohne Gross/Klein und ueber Zeilenumbrueche
    use uf_core::rules;
    let dcfg = uf_core::dates::DateCfg::from_settings(&uf_core::db::settings_all(&c).unwrap());
    let rn = |ids: Vec<i64>| { let mut v: Vec<String> = docs::list_ids(&c, &ids).unwrap().into_iter().map(|d| d.name).collect(); v.sort(); v };
    assert_eq!(rn(rules::find_text(&c, "MUSTERWERK  beispiel").unwrap()), vec![r.name.clone(), "scan-rechnung.pdf".to_string()]);
    assert_eq!(rn(rules::find_text(&c, "Rechnungsdatum: 12.03.2024\nKundennummer: 4711").unwrap()).len(), 2);
    assert!(rules::find_text(&c, "ab").is_err());
    // gespeicherte Suche ohne Regel: findet, aendert nichts
    let sid = rules::add(&c, &rules::NewRule { name: "Bäcker".into(), kind: "text".into(), text: Some("Bäckerei Sonnenschein".into()), ..Default::default() }, None).unwrap();
    assert_eq!(rules::hits(&c, sid).unwrap().len(), 3);
    // Regel: Absender und Art auch fuer neue Auswertungen; von Hand korrigierte Angaben bleiben
    let g0 = by("kassenzettel-schraeg.jpg").id;
    let rid = rules::add(&c, &rules::NewRule { name: "Sonnenschein".into(), kind: "text".into(), text: Some("Am Markt 7".into()), sender: Some("Bäckerei S.".into()), dtype: Some("other".into()), auto: true }, None).unwrap();
    docs::set_fact(&c, by("kassenzettel-quer.jpg").id, "sender", Some(serde_json::json!("Von Hand")), &dev).unwrap();
    for d in ["kassenzettel-schraeg.jpg", "kassenzettel-quer.jpg"] { docs::refresh_facts(&c, by(d).id, &dcfg, &dev).unwrap(); }
    let it = docs::detail(&c, g0).unwrap().item;
    assert_eq!((it.sender.as_deref(), it.dtype.as_deref()), (Some("Bäckerei S."), Some("other")));
    assert_eq!(docs::detail(&c, by("kassenzettel-quer.jpg").id).unwrap().item.sender.as_deref(), Some("Von Hand"));
    assert!(rules::list(&c).unwrap().iter().any(|x| x.id == rid && x.auto && x.count == 3));
    assert!(rules::add(&c, &rules::NewRule { name: " ".into(), kind: "text".into(), text: Some("abc".into()), ..Default::default() }, None).is_err());
    // Regel loeschen: wieder wie erkannt
    rules::delete(&c, rid).unwrap();
    rules::delete(&c, sid).unwrap();
    docs::refresh_facts(&c, g0, &dcfg, &dev).unwrap();
    docs::set_fact(&c, by("kassenzettel-quer.jpg").id, "sender", None, &dev).unwrap();
    docs::refresh_facts(&c, by("kassenzettel-quer.jpg").id, &dcfg, &dev).unwrap();
    assert_eq!(docs::detail(&c, g0).unwrap().item.sender.as_deref(), Some("Bäckerei Sonnenschein"));
    // Logo: Kacheln mit gedachten Merkmalen, Treffer nach Aehnlichkeit; Regel nur oberhalb der strengeren Grenze
    let e = |x: f32| { let y = (1.0 - x * x).sqrt(); vec![x, y, 0.0] };
    rules::store_tiles(&c, r.id, "m", &[vec![0.0, 0.0, 1.0], e(0.95)]).unwrap();
    rules::store_tiles(&c, s.id, "m", &[e(0.86)]).unwrap();
    rules::store_tiles(&c, g.id, "m", &[e(0.5)]).unwrap();
    let q = [1.0f32, 0.0, 0.0];
    assert_eq!(rules::find_logo(&c, "m", &q, rules::LOGO_MIN).unwrap().iter().map(|x| x.0).collect::<Vec<_>>(), vec![r.id, s.id]);
    let lid = rules::add(&c, &rules::NewRule { name: "Logo".into(), kind: "logo".into(), sender: Some("Logo GmbH".into()), auto: true, ..Default::default() }, Some(("m", &q))).unwrap();
    rules::recompute_logo(&c, lid).unwrap();
    assert_eq!(rules::hits(&c, lid).unwrap(), vec![r.id], "0,86 reicht fuer die Suche, nicht fuer eine Regel");
    docs::refresh_facts(&c, r.id, &dcfg, &dev).unwrap();
    assert_eq!(docs::detail(&c, r.id).unwrap().item.sender.as_deref(), Some("Logo GmbH"));
    rules::delete(&c, lid).unwrap();
    docs::refresh_facts(&c, r.id, &dcfg, &dev).unwrap();
    assert_eq!(docs::detail(&c, r.id).unwrap().item.sender.as_deref(), Some("Musterwerk Beispiel GmbH"));
    // Ausschnitt und Kacheln
    let pg = rules::page_rgb(&l.db, &l.cache, r.id, 0).unwrap();
    let cr = rules::crop(&pg, [0.1, 0.05, 0.5, 0.1]).unwrap();
    assert_eq!((cr.width(), rules::square(&cr).width() == rules::square(&cr).height()), (700, true));
    assert!(rules::crop(&pg, [0.1, 0.05, 0.001, 0.001]).is_err());
    assert_eq!(rules::tiles(&pg).len(), 17);

    // Dokumente exportieren (0.3.0, ersetzt die Steuermappe): 2024, Rechnungen und Kassenbons
    use uf_core::docexport;
    let o = docexport::Opts { from: local(2024, 1, 1, 0, 0), to: local(2025, 1, 1, 0, 0), label: "2024".into(), kinds: vec!["invoice".into(), "receipt".into()], ..Default::default() };
    let p = docexport::preview(&c, &o).unwrap();
    let names: Vec<&str> = p.rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names.len(), 4, "2 Rechnungen + 2 Kassenbons (einer ist von Hand „Sonstiges“): {names:?}");
    assert!(p.bytes > 0);
    // alle Arten, ganzer Zeitraum
    let all_n = docexport::preview(&c, &docexport::Opts::default()).unwrap().rows.len();
    assert_eq!(all_n, all.len(), "ohne Zeitraum und Art: alle Dokumente");
    // als ZIP: eine Datei, lesbare Namen (Datum Art Absender Betrag), kein Zwischenordner bleibt
    let out = l.base.join("export");
    let st = docexport::export(&l.db, &docexport::Opts { target: out.display().to_string(), zip: true, ..o.clone() }, &std::sync::atomic::AtomicBool::new(false), &|_| {}).unwrap();
    assert_eq!((st.copied, st.errors), (4, 0), "{:?}", st.failed);
    let zp = out.join("Dokumente 2024.zip");
    assert_eq!(st.log.as_deref(), Some(zp.to_string_lossy().as_ref()));
    assert!(!out.join("Dokumente 2024").exists(), "Zwischenordner der ZIP entfernt");
    let z = zip::ZipArchive::new(fs::File::open(&zp).unwrap()).unwrap();
    let zn: Vec<String> = z.file_names().filter_map(|n| n.ok().map(|n| n.to_string())).collect();
    assert_eq!(z.len(), 4, "{zn:?}");
    assert!(zn.iter().any(|n| n == "2024-03-12 Rechnung Musterwerk Beispiel GmbH 123,45.pdf"), "{zn:?}");
    assert!(zn.iter().any(|n| n == "2024-03-12 Rechnung Musterwerk Beispiel GmbH 123,45 (2).pdf"), "gleicher Name: „(2)“ – {zn:?}");
    // als Ordner; noch einmal: eigener Ordner „(2)“, nichts ueberschrieben
    docexport::export(&l.db, &docexport::Opts { target: out.display().to_string(), ..o.clone() }, &std::sync::atomic::AtomicBool::new(false), &|_| {}).unwrap();
    assert_eq!(fs::read_dir(out.join("Dokumente 2024")).unwrap().count(), 4);
    docexport::export(&l.db, &docexport::Opts { target: out.display().to_string(), ..o.clone() }, &std::sync::atomic::AtomicBool::new(false), &|_| {}).unwrap();
    assert_eq!(fs::read_dir(out.join("Dokumente 2024 (2)")).unwrap().count(), 4);
    assert!(zp.is_file(), "ZIP von vorhin bleibt");

    // Foto eines Dokuments: nur das Dokument zeigen (schraeg auf dem Tisch -> gerade, ohne Tisch); fuellt es das Foto: nichts
    let sk = by("kassenzettel-schraeg.jpg").id;
    let sp = docs::scan_image(&c, &l.cache, sk).unwrap().expect("Kassenzettel im Foto erkannt");
    let si = image::open(&sp).unwrap();
    let orig = image::open(docs::detail(&c, sk).unwrap().files[0].path.clone()).unwrap();
    assert!(si.width() < orig.width() && si.height() < orig.height(), "{}x{}", si.width(), si.height());
    assert!(docs::scan_image(&c, &l.cache, by("kassenzettel.jpg").id).unwrap().is_none());
    assert_eq!(docs::page_image(&l.db, &l.cache, sk, 0).unwrap(), sp, "Vorschau zeigt das Dokument");
    uf_core::db::setting_set(&c, "docScan", &serde_json::json!(false)).unwrap();
    assert_ne!(docs::page_image(&l.db, &l.cache, sk, 0).unwrap(), sp, "ausgeschaltet: ganzes Foto");
    uf_core::db::setting_set(&c, "docScan", &serde_json::json!(true)).unwrap();
    // als Kopie neben das Original; das Original bleibt
    let before = fs::read(docs::detail(&c, sk).unwrap().files[0].path.clone()).unwrap();
    let cp = docs::scan_copy(&c, &l.cache, sk).unwrap();
    assert!(cp.file_name().unwrap().to_string_lossy().ends_with("kassenzettel-schraeg (Dokument).jpg") && cp.is_file());
    assert_eq!(fs::read(docs::detail(&c, sk).unwrap().files[0].path.clone()).unwrap(), before);
    assert!(docs::scan_copy(&c, &l.cache, sk).unwrap().ends_with("kassenzettel-schraeg (Dokument 2).jpg"), "nichts ueberschrieben");

    drop(cm);
    drop(c);
    let _ = fs::remove_dir_all(&l.base);
}

// 0.3.0: Textebene eines PDFs mit echtem Text (PDFium) – Zeilen mit Lage, Tabellenspalten getrennt
// 0.4 Freigabe „In Fotos und Dokumenten zeigen“ (Bereich mixed): Fotos in Fotos, PDF in Dokumente, nichts doppelt
#[test]
fn gemischter_ordner() {
    let base = std::env::temp_dir().join(format!("uf-mixed-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let sh = base.join("Familie");
    fs::create_dir_all(&sh).unwrap();
    fs::copy(fixtures().join("src/gps-hoch.jpg"), sh.join("foto.jpg")).unwrap();
    fs::copy(fixtures().join("docs/2024-03-12 Rechnung Musterwerk.pdf"), sh.join("rechnung.pdf")).unwrap();
    fs::write(sh.join("notiz.txt"), "keine Bibliothek").unwrap();
    let db = Db::open(&base.join("t.db")).unwrap();
    let cache = thumbs::Cache::new(&base.join("cache"));
    let c = db.conn().unwrap();
    library::add_root_area(&c, &sh.display().to_string(), "mixed").unwrap();
    let opts = index::Opts { threads: 2, engine: thumbs::Engine::Auto, faces: None, clip: None, ocr: None };
    index::run(&db, &cache, &opts, &index::Ctrl::default(), &|_, _| {}).unwrap();
    let mut rows: Vec<(String, String)> = c.prepare("SELECT ext, area FROM asset ORDER BY ext").unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    rows.sort();
    assert_eq!(rows, vec![("jpg".into(), "photos".into()), ("pdf".into(), "documents".into())]);
    assert_eq!(library::timeline(&c).unwrap().ids.len(), 1, "Fotos: nur das Foto");
    let _ = fs::remove_dir_all(&base);
}

// 0.4: Freigabe mit „zeigen“ in einem bestehenden Foto-Bibliotheksordner – additiv: nur die Dokumente kommen dazu,
// die Fotos bleiben dieselben Eintraege (Favoriten, Alben bleiben); „zeigen“ aus nimmt nur die Dokumente wieder weg
#[test]
fn freigabe_im_fotoordner_additiv() {
    let base = std::env::temp_dir().join(format!("uf-addoc-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let lib = base.join("Fotos");
    let fam = lib.join("Familie");
    fs::create_dir_all(&fam).unwrap();
    fs::copy(fixtures().join("src/gps-hoch.jpg"), lib.join("oben.jpg")).unwrap();
    fs::copy(fixtures().join("gen/jpeg-exif.jpg"), fam.join("foto.jpg")).unwrap();
    fs::copy(fixtures().join("docs/2024-03-12 Rechnung Musterwerk.pdf"), fam.join("rechnung.pdf")).unwrap();
    fs::copy(fixtures().join("docs/2024-03-12 Rechnung Musterwerk.pdf"), lib.join("nicht-in-freigabe.pdf")).unwrap();
    let db = Db::open(&base.join("t.db")).unwrap();
    let cache = thumbs::Cache::new(&base.join("cache"));
    let mut c = db.conn().unwrap();
    library::add_root(&c, &lib.display().to_string()).unwrap();
    let opts = index::Opts { threads: 2, engine: thumbs::Engine::Auto, faces: None, clip: None, ocr: None };
    let run = || index::run(&db, &cache, &opts, &index::Ctrl::default(), &|_, _| {}).unwrap();
    run();
    let photos = |c: &rusqlite::Connection| -> Vec<(i64, String)> {
        c.prepare("SELECT id, hash FROM asset WHERE area='photos' ORDER BY id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
    };
    let docs = |c: &rusqlite::Connection| -> Vec<String> {
        // wie die Ansichten: nur mit Datei (ein ausgetragenes Asset bleibt fuer den Fall, dass die Datei wiederkommt)
        c.prepare("SELECT name FROM asset a WHERE area='documents' AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id) ORDER BY name").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    };
    let before = photos(&c);
    assert_eq!(before.len(), 2);
    assert!(docs(&c).is_empty(), "Foto-Ordner liest keine PDFs");
    let ids: Vec<i64> = before.iter().map(|x| x.0).collect();
    uf_core::db::fav_set(&mut c, &ids, true).unwrap();
    let album = uf_core::albums::create(&c, "Urlaub", &ids).unwrap();

    // Unterordner wird Freigabe mit „In Fotos und Dokumenten zeigen“
    let sid = uf_core::nas::save_share(&c, None, "Familie", &fam.display().to_string(), true, true, true, None).unwrap();
    let p = run();
    assert_eq!(docs(&c), vec!["rechnung.pdf".to_string()], "nur das PDF in der Freigabe kommt dazu");
    assert_eq!(photos(&c), before, "Fotos unveraendert (gleiche Eintraege)");
    assert_eq!((p.added, p.removed), (1, 0), "{p:?}");
    let favs: i64 = c.query_row("SELECT COUNT(*) FROM fav", [], |r| r.get(0)).unwrap();
    assert_eq!(favs, 2, "Favoriten bleiben");
    let mid: i64 = album.trim_start_matches("m:").parse().unwrap();
    let in_album: i64 = c.query_row("SELECT COUNT(*) FROM album_asset WHERE album_id=? AND excluded=0", [mid], |r| r.get(0)).unwrap();
    assert_eq!(in_album, 2, "Album bleibt");

    // „zeigen“ aus: das Dokument faellt weg, die Fotos bleiben
    uf_core::nas::save_share(&c, Some(sid), "Familie", &fam.display().to_string(), false, true, true, None).unwrap();
    run();
    assert!(docs(&c).is_empty());
    assert_eq!(photos(&c), before);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn pdf_textebene() {
    let p = fixtures().join("docs/2024-03-12 Rechnung Musterwerk.pdf");
    let l = docs::pdf_layer(&p, 0).unwrap().expect("Seite hat Text");
    let nr = l.iter().find(|x| x.text.starts_with("Rechnung Nr.")).expect("Zeile Rechnung Nr.");
    assert!(nr.cx > 0.0 && nr.cx < 0.5 && nr.cy > 0.0 && nr.cy < 0.3, "{nr:?}");
    assert!(nr.lw > 0.05 && nr.lh > 0.0 && nr.lh < 0.05, "{nr:?}");
    // Spalten „Menge“ und „Preis“ stehen nicht im selben gestreckten Stueck wie „Bezeichnung“
    assert!(!l.iter().any(|x| x.text.contains("Bezeichnung") && x.text.contains("Preis")), "{l:?}");
    // passwortgeschuetzt: Fehler, kein Absturz
    assert!(docs::pdf_layer(&fixtures().join("docs/kontoauszug-geschuetzt.pdf"), 0).is_err());
}

// 0.3.0 (Gerätetest, Fund 3): quer bzw. kopfueber abgelegte Dokumente erscheinen richtig herum – nur in der Anzeige,
// die Datei bleibt; Textebene passt zur gedrehten Seite; von Hand gedreht geht vor; schwach gelesene Seiten neu
#[test]
fn drehung() {
    let base = std::env::temp_dir().join(format!("uf-docs-rot-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let dl = base.join("Dokumente");
    fs::create_dir_all(&dl).unwrap();
    let fx = fixtures().join("docs");
    fs::copy(fx.join("kassenzettel.jpg"), dl.join("gerade.jpg")).unwrap();
    fs::copy(fx.join("kassenzettel-quer.jpg"), dl.join("quer.jpg")).unwrap();
    image::open(fx.join("kassenzettel.jpg")).unwrap().rotate180().save(dl.join("kopf.jpg")).unwrap();
    let sum = |n: &str| blake3::hash(&fs::read(dl.join(n)).unwrap()).to_hex().to_string();
    let before: Vec<String> = ["gerade.jpg", "quer.jpg", "kopf.jpg"].iter().map(|n| sum(n)).collect();
    let db = Db::open(&base.join("t.db")).unwrap();
    let cache = thumbs::Cache::new(&base.join("cache"));
    let c = db.conn().unwrap();
    library::add_root_area(&c, &dl.display().to_string(), "documents").unwrap();
    let opts = index::Opts { threads: 4, engine: thumbs::Engine::Auto, faces: None, clip: None, ocr: ocr_opts() };
    index::run(&db, &cache, &opts, &index::Ctrl::default(), &|_, _| {}).unwrap();
    let all = docs::list(&c, "", None).unwrap();
    let by = |n: &str| all.iter().find(|d| d.name == n).unwrap_or_else(|| panic!("{n} fehlt"));
    // Lage aus der Texterkennung: quer 90°, kopfueber 180° (frueher als „gut gelesen“ mit 4 Ziffernzeilen durchgegangen)
    assert_eq!((by("gerade.jpg").rot, by("quer.jpg").rot, by("kopf.jpg").rot), (0, 90, 180));
    for n in ["quer.jpg", "kopf.jpg"] {
        let t = docs::detail(&c, by(n).id).unwrap().text;
        assert!(t.contains("Bäckerei Sonnenschein") && t.contains("SUMME EUR"), "{n}: {t}");
    }
    // angezeigte Seite: hochkant wie das gerade Original
    let dims = |id: i64| image::image_dimensions(docs::page_image(&db, &cache, id, 0).unwrap()).unwrap();
    let (gw, gh) = dims(by("gerade.jpg").id);
    let (qw, qh) = dims(by("quer.jpg").id);
    let (kw, kh) = dims(by("kopf.jpg").id);
    assert!(gh > gw && qh > qw && kh > kw, "gerade {gw}x{gh}, quer {qw}x{qh}, kopf {kw}x{kh}");
    // Textebene der gedrehten Anzeige: erste Zeile oben links, waagrecht (wie beim geraden Kassenzettel)
    let q = by("quer.jpg").id;
    let raw = docs::stored_layer(&c, q, 0).unwrap().unwrap();
    let shown = docs::rotate_layer(raw, docs::display_rot(&c, q, 0).unwrap(), docs::page_aspect(&db, &cache, q, 0).unwrap());
    let first = shown.iter().find(|l| l.text.contains("Bäckerei")).expect("Zeile Bäckerei");
    assert!(first.angle.abs() < 5.0 && first.cy < 0.2 && first.cx < 0.6, "{first:?}");
    let g = docs::stored_layer(&c, by("gerade.jpg").id, 0).unwrap().unwrap();
    let gfirst = g.iter().find(|l| l.text.contains("Bäckerei")).unwrap();
    assert!((first.cy - gfirst.cy).abs() < 0.05 && (first.cx - gfirst.cx).abs() < 0.05, "quer {first:?} gerade {gfirst:?}");
    // von Hand: geht vor, gilt fuer die Liste; None = wieder automatisch
    let dev = docs::device_id(&c).unwrap();
    docs::set_rot(&c, q, 0, Some(0), &dev).unwrap();
    assert_eq!(docs::display_rot(&c, q, 0).unwrap(), 0);
    assert!(docs::detail(&c, q).unwrap().rot_user);
    docs::set_rot(&c, q, 0, None, &dev).unwrap();
    assert_eq!((docs::display_rot(&c, q, 0).unwrap(), docs::detail(&c, q).unwrap().rot_user), (90, false));
    assert!(docs::set_rot(&c, q, 0, Some(45), &dev).is_err());
    // 0.4: erkannte Drehung geht per Abgleich weiter (Protokoll „doc_rot“); ohne eigene Texterkennung (Handy) gilt sie
    let hq: String = c.query_row("SELECT hash FROM asset WHERE id=?", [q], |r| r.get(0)).unwrap();
    let v: String = c.query_row("SELECT value FROM change WHERE kind='doc_rot' AND key=?", [&hq], |r| r.get(0)).unwrap();
    assert_eq!(serde_json::from_str::<serde_json::Value>(&v).unwrap(), serde_json::json!({ "0": 90 }));
    let gerade: i64 = c.query_row("SELECT COUNT(*) FROM change WHERE kind='doc_rot' AND key=(SELECT hash FROM asset WHERE id=?)", [by("gerade.jpg").id], |r| r.get(0)).unwrap();
    assert_eq!(gerade, 0, "gerade: nichts zu melden");
    let lines: String = c.query_row("SELECT lines FROM doc_page WHERE asset_id=? AND page=0", [q], |r| r.get(0)).unwrap();
    c.execute("DELETE FROM doc_page WHERE asset_id=?", [q]).unwrap();
    assert_eq!(docs::display_rot(&c, q, 0).unwrap(), 90, "wie am Handy: aus dem Abgleich");
    assert_eq!(docs::list(&c, "", None).unwrap().iter().find(|d| d.id == q).unwrap().rot, 90, "auch in der Liste");
    c.execute("INSERT INTO doc_page(asset_id, page, width, height, rotated, lines) VALUES(?, 0, 1, 1, 90, ?)", uf_core::rusqlite::params![q, lines]).unwrap();
    // die Dateien sind unveraendert (sonst neuer Hash -> wuerde neu uebertragen)
    let after: Vec<String> = ["gerade.jpg", "quer.jpg", "kopf.jpg"].iter().map(|n| sum(n)).collect();
    assert_eq!(before, after);
    // Datenbank von vor dieser Version (kopfueber als 0° gespeichert): einmal neu lesen
    c.execute("UPDATE doc_page SET rotated=0, lines='[{\"text\":\"0000\"},{\"text\":\"08''L\"}]' WHERE asset_id=?", [by("kopf.jpg").id]).unwrap();
    assert_eq!(docs::recheck_weak_ocr(&c).unwrap(), 1);
    assert_eq!(docs::recheck_weak_ocr(&c).unwrap(), 0, "nur einmal");
    index::run(&db, &cache, &opts, &index::Ctrl::default(), &|_, _| {}).unwrap();
    assert_eq!(docs::display_rot(&c, by("kopf.jpg").id, 0).unwrap(), 180);
    drop(c);
    let _ = fs::remove_dir_all(&base);
}
