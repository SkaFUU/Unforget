// 0.4 Lecktest: echte App (uf_app::init) mit echten Bildern in drei Freigaben und drei Konten. Jeder Befehl der
// Mitglieder-Liste (guard.rs) laeuft als jedes Konto; in keiner Antwort darf ein Foto auftauchen, das das Konto nicht
// sehen darf (Nummern unter ids/id/cover/a/asset, Dateinamen). Dazu /uf/-Adressen und Schreibrechte.
use super::*;
use std::collections::HashSet;

fn jpg(path: &Path, seed: u8) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let img = uf_core::image::RgbImage::from_fn(64, 48, |x, y| uf_core::image::Rgb([seed, (x * 4) as u8 ^ seed, (y * 5) as u8]));
    img.save(path).unwrap();
}

/// alle Zahlen unter Schluesseln, die Fotos meinen, und alle Texte
fn walk(v: &Value, key: &str, nums: &mut Vec<i64>, texts: &mut Vec<String>) {
    let photo_key = matches!(key, "ids" | "id" | "cover" | "a" | "asset" | "assetId" | "asset_id" | "off" | "adopted");
    match v {
        Value::Number(n) if photo_key => nums.extend(n.as_i64()),
        Value::String(s) => texts.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| walk(x, key, nums, texts)),
        Value::Object(o) => o.iter().for_each(|(k, x)| walk(x, k, nums, texts)),
        _ => {}
    }
}

#[test]
fn no_leaks_between_accounts() {
    let dir = std::env::temp_dir().join(format!("uf-leak-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let data = dir.join("data");
    let nas = dir.join("nas");
    std::fs::create_dir_all(&data).unwrap();
    // Dateinamen verraten den Besitzer
    let files = [("Anna", "anna-geheim"), ("Ben", "ben-geheim"), ("Familie", "familie-urlaub"), ("Server", "server-alt")];
    for (i, (d, n)) in files.iter().enumerate() {
        for k in 0..3u8 {
            jpg(&nas.join(d).join(format!("{n}-{k}.jpg")), (i as u8) * 40 + k * 7 + 1);
        }
    }
    std::env::set_var("UNFORGET_DATA", &data);
    let host = Arc::new(ServerHost { data: data.clone(), res: dir.clone(), subs: Mutex::new(vec![]) });
    let app = AppHandle::new(host.clone());
    // Handy: zwei Auftraege im Hintergrund und das Fenster starten gleichzeitig – nach einem Fehlstart genau ein Start,
    // und wer zurueckkommt, findet eine fertige App vor
    assert!(app.start(host.clone(), |_| Err(std::io::Error::from(std::io::ErrorKind::WouldBlock).into())).is_err());
    let runs = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                let r = app.start(host.clone(), |a| {
                    runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(100));
                    uf_app::init(a)
                });
                assert!(r.is_ok() && app.ready());
            });
        }
    });
    assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 1);
    let srv = Srv { app: app.clone(), host, auth: auth::Auth::load(&data), ui: dir.clone(), allow: vec![], upd: Arc::new(crate::update::Updater::load(&data)), https: crate::https::Https::with_port(&data, "127.0.0.1:1", &[], 0), tv: crate::tv::Tv::load(&data) };
    // Konten
    let code = srv.auth.setup_code.lock().clone().unwrap();
    let s_admin = srv.auth.setup("1.1.1.1", &code, "Michael", "verwalter-1").unwrap();
    let admin = srv.auth.session(Some(&s_admin)).unwrap();
    let anna_id = srv.auth.create("Anna", "anna-pass", auth::Role::Member).unwrap();
    let ben_id = srv.auth.create("Ben", "ben-pass", auth::Role::Member).unwrap();
    let anna = srv.auth.get(anna_id).unwrap();
    let ben = srv.auth.get(ben_id).unwrap();
    // Bibliothek einlesen (ganzer NAS-Ordner, wie ein Verwalter in 0.3)
    run_cmd(&srv, None, "library_add", serde_json::json!({ "path": nas.to_string_lossy() })).unwrap();
    let c = || srv.app.state::<AppState>().db.conn().unwrap();
    let t0 = std::time::Instant::now();
    loop {
        let n: i64 = c().query_row("SELECT COUNT(*) FROM asset", [], |r| r.get(0)).unwrap();
        if n == 12 {
            break;
        }
        assert!(t0.elapsed().as_secs() < 120, "Einlesen: {n} von 12");
        std::thread::sleep(Duration::from_millis(300));
    }
    // Freigaben: Anna (eigene), Ben (eigene), Familie (Anna schreibt, Ben liest); „Server“ liegt ausserhalb
    let p = |d: &str| nas.join(d).to_string_lossy().to_string();
    let share = |a: &auth::Info, name: &str, personal: Option<i64>| nas_op(&srv, a, &serde_json::json!({ "op": "save", "name": name, "path": p(name), "show": true, "personal": personal })).unwrap();
    share(&admin, "Anna", Some(anna_id));
    share(&admin, "Ben", Some(ben_id));
    let r = share(&admin, "Familie", None);
    let fam = r["shares"].as_array().unwrap().iter().find(|s| s["name"] == "Familie").unwrap()["id"].as_i64().unwrap();
    nas_op(&srv, &admin, &serde_json::json!({ "op": "right", "id": fam, "account": anna_id, "level": 2 })).unwrap();
    nas_op(&srv, &admin, &serde_json::json!({ "op": "right", "id": fam, "account": ben_id, "level": 1 })).unwrap();
    // Mitglieder duerfen keine Freigaben/Konten verwalten
    assert!(nas_op(&srv, &anna, &serde_json::json!({ "op": "save", "name": "X", "path": p("X") })).is_err());
    assert!(nas_op(&srv, &anna, &serde_json::json!({ "op": "right", "id": fam, "account": anna_id, "level": 2 })).is_err());
    assert!(account_op(&srv, "1.1.1.9", &anna, "", &serde_json::json!({ "op": "list" })).is_err());
    // A3: Konto-Info nennt Mitgliedern ihre Befehle (Oberfläche ruft andere nicht auf), Verwaltern nicht
    let ia_info = account_op(&srv, "1.1.1.9", &anna, "", &serde_json::json!({ "op": "info" })).unwrap();
    let cmds: Vec<&str> = ia_info["cmds"].as_array().expect("cmds für Mitglied").iter().filter_map(Value::as_str).collect();
    assert_eq!(cmds, guard::member_commands());
    assert!(cmds.contains(&"search_facets") && !cmds.contains(&"library_list"));
    assert!(account_op(&srv, "1.1.1.1", &admin, "", &serde_json::json!({ "op": "info" })).unwrap().get("cmds").is_none());

    // welche Fotos gehoeren wem
    let ids_of = |prefix: &str| -> HashSet<i64> {
        let cc = c();
        let mut s = cc.prepare("SELECT asset_id FROM file WHERE rel_path LIKE ?").unwrap();
        let v: HashSet<i64> = s.query_map([format!("%{prefix}%")], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
        v
    };
    let (ia, ib, iff, isrv) = (ids_of("anna-geheim"), ids_of("ben-geheim"), ids_of("familie-urlaub"), ids_of("server-alt"));
    assert_eq!((ia.len(), ib.len(), iff.len(), isrv.len()), (3, 3, 3, 3));
    let all: HashSet<i64> = ia.iter().chain(&ib).chain(&iff).chain(&isrv).copied().collect();
    let allowed = |who: &str| -> HashSet<i64> {
        match who {
            "anna" => ia.union(&iff).copied().collect(),
            "ben" => ib.union(&iff).copied().collect(),
            // Verwalter: ausserhalb der Freigaben + Familie (Recht als Anleger), nicht Anna/Ben (E1)
            _ => isrv.union(&iff).copied().collect(),
        }
    };
    let names = |set: &HashSet<i64>| -> Vec<String> {
        set.iter().map(|i| c().query_row("SELECT rel_path FROM file WHERE asset_id=?", [i], |r| r.get::<_, String>(0)).unwrap()).map(|p| p.rsplit('/').next().unwrap().trim_end_matches(".jpg").to_string()).collect()
    };
    let root: i64 = c().query_row("SELECT id FROM root", [], |r| r.get(0)).unwrap();
    // A3: Kamera je Besitzer (Suchfilter dürfen fremde Kameras nicht zeigen)
    for (set, cam) in [(&ia, "AnnaCam"), (&ib, "BenCam"), (&iff, "FamCam"), (&isrv, "SrvCam")] {
        for id in set.iter() {
            c().execute("UPDATE asset SET make=?, model='X' WHERE id=?", uf_core::rusqlite::params![cam, id]).unwrap();
        }
    }
    let cam_of = |who: &str| -> HashSet<&str> {
        match who {
            "anna" => ["AnnaCam", "FamCam"].into(),
            "ben" => ["BenCam", "FamCam"].into(),
            _ => ["SrvCam", "FamCam"].into(),
        }
    };
    // M11: gemeinsame Favoriten (Verwalter) auf allen Fotos – Mitglieder dürfen davon nichts merken
    c().execute("INSERT OR IGNORE INTO fav(asset_id, added) SELECT id, 1 FROM asset", []).unwrap();

    for (who, acc) in [("anna", &anna), ("ben", &ben), ("admin", &admin)] {
        let scope = scope_of(&srv, acc).unwrap();
        assert!(scope.is_some(), "mit Freigaben hat jedes Konto einen Sichtbereich");
        let ok = allowed(who);
        let bad: HashSet<i64> = all.difference(&ok).copied().collect();
        let bad_names = names(&bad);
        // M10: Pfade fremder privater Freigaben (Mitglieder) – weder in Antworten noch in Fehlermeldungen
        let hidden: Vec<String> = match who {
            "anna" => vec![p("Ben")],
            "ben" => vec![p("Anna")],
            _ => vec![],
        }
        .into_iter()
        .flat_map(|x| [x.clone(), x.replace('\\', "/")])
        .collect();
        let no_secret = |cmd: &str, t: &str| {
            assert!(!bad_names.iter().any(|b| t.contains(b.as_str())), "{who}: {cmd} zeigt fremden Namen in {t:?}");
            assert!(!hidden.iter().any(|h| t.contains(h.as_str())), "{who}: {cmd} zeigt fremden Pfad in {t:?}");
        };
        let all_ids: Vec<i64> = all.iter().copied().collect();
        let one_bad = *bad.iter().next().unwrap();
        let one_ok = *ok.iter().next().unwrap();
        let probe = |cmd: &str, args: Value| -> Option<Value> {
            match run_cmd(&srv, scope.clone(), cmd, args) {
                Ok(v) => {
                    let (mut nums, mut texts) = (vec![], vec![]);
                    walk(&v, "", &mut nums, &mut texts);
                    let leaked: Vec<i64> = nums.into_iter().filter(|n| bad.contains(n)).collect();
                    assert!(leaked.is_empty(), "{who}: {cmd} zeigt fremde Fotos {leaked:?}: {v}");
                    for t in texts {
                        no_secret(cmd, &t);
                    }
                    Some(v)
                }
                // M10: auch Fehlermeldungen verraten nichts
                Err(e) => {
                    no_secret(cmd, &e);
                    None
                }
            }
        };
        // M10: Einlese-Stand mit Ordner einer fremden privaten Freigabe (Mitglieder: ohne Namen; Verwalter: E1)
        // 1.2.6 A4-2: erst wenn kein Einlese-Lauf mehr läuft – sonst überschreibt er (Vorschauen, Erkennung) den
        // gesetzten Stand zwischen Setzen und Lesen (Test wackelte, kein Leck: index_status filtert jeden Stand)
        {
            let t0 = std::time::Instant::now();
            let mut quiet = 0;
            while quiet < 3 {
                quiet = if srv.app.state::<AppState>().indexer.lock().is_none() { quiet + 1 } else { 0 };
                assert!(t0.elapsed().as_secs() < 120, "Einlesen endet nicht");
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        // A4.14 (erst nach dem Einlesen, das sonst Gesichter neu erkennt): Gesichter – je eine unbekannte Person auf den privaten Fotos von Anna, auf denen am Server und auf denen von
        // Ben (diese auch auf einem Foto der Familie: der Verwalter sieht nur eines davon). Eigene Nummern, damit keine einem Foto gleicht
        if who == "anna" {
            let one_fam: HashSet<i64> = iff.iter().take(1).copied().collect();
            for (k, (axis, id)) in [(1, &ia), (20, &isrv), (30, &ib), (30, &one_fam)].into_iter().flat_map(|(x, set)| set.iter().map(move |id| (x, *id))).enumerate() {
                let mut e = [0f32; 128];
                e[axis] = 1.0;
                e[60 + k] = 0.2;
                let blob: Vec<u8> = e.iter().flat_map(|x| x.to_le_bytes()).collect();
                c().execute("INSERT INTO face(id, asset_id, idx, x, y, w, h, score, q, emb, model_ver) VALUES(?, ?, 0, 0.1, 0.1, 0.2, 0.2, 1, 1, ?, 1)", uf_core::rusqlite::params![1000 + k as i64, id, blob]).unwrap();
            }
        }
        {
            let st = srv.app.state::<AppState>();
            *st.progress.lock() = uf_core::index::Progress { running: true, phase: "meta".into(), root: p("Anna"), done: 1, total: 9, error: Some(format!("{}: kaputt", p("Anna"))), err_file: Some("anna-geheim-0.jpg".into()), ..Default::default() };
        }
        let is = probe("index_status", serde_json::json!({})).expect("index_status");
        assert_eq!(is["total"], 9, "{who}: Zahlen bleiben");
        assert_eq!(is["root"].as_str().unwrap().is_empty(), who != "anna", "{who}: index_status root {is}");
        let ev = guard::event_for(scope.as_ref().unwrap(), "index-progress", &serde_json::to_value(srv.app.state::<AppState>().progress.lock().clone()).unwrap());
        assert_eq!(ev["root"].as_str().unwrap().is_empty(), who != "anna", "{who}: Ereignis index-progress {ev}");
        assert_eq!(ev["error"].is_null(), who != "anna");
        // 1.2.10: Dateiname des Fehlers am Server für niemanden (auch nicht den Verwalter: fremde private Freigabe)
        assert!(ev["err_file"].is_null(), "{who}: err_file {ev}");
        assert!(is["err_file"].is_null(), "{who}: index_status err_file {is}");
        *srv.app.state::<AppState>().progress.lock() = uf_core::index::Progress::default();
        // Übertragungs-Ereignis: Mitglieder ohne Datei-/Ordnernamen
        let x = serde_json::json!({ "running": true, "dir": "up", "files": 3, "done": 1, "current": p("Anna") + "/anna-geheim-0.jpg", "failed": ["anna-geheim-1.jpg"], "target": p("Anna") });
        let xe = guard::event_for(scope.as_ref().unwrap(), "remote-progress", &x);
        if who == "admin" {
            assert_eq!(xe, x);
        } else {
            assert_eq!((xe["dir"].as_str(), xe["files"].as_i64(), xe["current"].as_str(), xe["failed"].as_array().map(Vec::len)), (Some("up"), Some(3), Some(""), Some(0)), "{who}: {xe}");
            no_secret("remote-progress", &xe.to_string());
        }
        // Listen
        let tl = probe("timeline", serde_json::json!({})).expect("timeline");
        let got: HashSet<i64> = tl["ids"].as_array().unwrap().iter().filter_map(Value::as_i64).collect();
        assert_eq!(got, ok, "{who}: Zeitleiste zeigt genau das Erlaubte");
        let s = probe("search", serde_json::json!({ "q": { "text": "" } })).expect("search");
        assert!(s["ids"].as_array().unwrap().len() <= ok.len());
        probe("search", serde_json::json!({ "q": { "text": "geheim" } })).expect("search Text");
        probe("geo", serde_json::json!({})).expect("geo");
        // A3: Suchfilter für jedes Konto, nur Kameras aus sichtbaren Fotos
        let fc = probe("search_facets", serde_json::json!({})).expect("search_facets");
        let cams: HashSet<String> = fc["cameras"].as_array().unwrap().iter().map(|x| x[0].as_str().unwrap().to_string()).collect();
        let want = cam_of(who);
        assert!(cams.iter().all(|k| want.iter().any(|w| k.contains(w))), "{who}: search_facets zeigt fremde Kamera {cams:?}");
        assert_eq!(cams.len(), 2, "{who}: search_facets {cams:?}");
        let ph = probe("photos_of", serde_json::json!({ "ids": all_ids })).expect("photos_of");
        assert_eq!(ph["ids"].as_array().unwrap().len(), ok.len(), "{who}: photos_of");
        probe("folder_photos", serde_json::json!({ "root": root, "dir": "", "recursive": true })).expect("folder_photos");
        probe("albums_list", serde_json::json!({})).expect("albums_list");
        let libs = probe("libraries_list", serde_json::json!({})).expect("libraries_list");
        for l in libs["libs"].as_array().unwrap() {
            for d in l["dirs"].as_array().unwrap() {
                let d = d.as_str().unwrap();
                if who != "admin" {
                    assert!(!d.ends_with("Server") && !d.ends_with("nas"), "{who}: Bibliothek {d}");
                }
            }
        }
        let pv = probe("people_view", serde_json::json!({})).expect("people_view");
        // A4.14: Fragen zu Personen beantwortet nur der Admin
        if who != "admin" {
            assert!(pv["questions"].is_null(), "{who}: Fragen");
            for c in ["quiz_next", "quiz_skip", "quiz_again"] {
                assert!(run_cmd(&srv, scope.clone(), c, serde_json::json!({ "ids": [one_ok] })).is_err(), "{who}: {c}");
            }
        } else {
            // auch mit Freigaben – aber nie nach Gesichtern auf fremden privaten Fotos (people.rs: asks_only_about_visible)
            assert_eq!(pv["questions"].as_i64(), Some(1), "Verwalter mit Freigaben wird gefragt: {pv}");
            let q = probe("quiz_next", serde_json::json!({})).expect("quiz_next");
            assert_eq!((q["faces"].as_array().unwrap().len(), q["open"].as_i64()), (3, Some(1)), "{q}");
            assert!(q["faces"].as_array().unwrap().iter().all(|f| ok.contains(&f["a"].as_i64().unwrap())), "{q}");
            probe("quiz_skip", serde_json::json!({ "ids": [], "gid": q["gid"] })).expect("quiz_skip");
            assert!(run_cmd(&srv, scope.clone(), "quiz_next", serde_json::json!({})).unwrap().is_null());
            assert_eq!(probe("people_view", serde_json::json!({})).unwrap()["asked"], 3);
        }
        assert!(who != "anna" || (pv["questions"].is_null() && pv["can_undo"] == false), "Mitglied: kein Rückgängig: {pv}");
        probe("people_names", serde_json::json!({})).expect("people_names");
        // A5.5: Mitglieder aendern Name, „Fertig“ und Geburtstag nur bei Personen, von denen sie ein Foto sehen –
        // ueber die Befehle und ueber Handy/Umzug. PAnna: nur Annas Fotos, PFam: automatisch auf dem Foto der Familie
        // (benannt auf einem von Ben), PSrv: nur am Server
        if who == "anna" {
            let face = |set: &HashSet<i64>| -> i64 { c().query_row("SELECT id FROM face WHERE asset_id=? AND id>=1000", [set.iter().next().unwrap()], |r| r.get(0)).unwrap() };
            for (id, n) in [(face(&ia), "PAnna"), (face(&isrv), "PSrv")] {
                run_cmd(&srv, None, "people_set", serde_json::json!({ "ids": [id], "name": n })).unwrap();
            }
            let bens: Vec<i64> = c().prepare("SELECT f.id FROM face f JOIN file x ON x.asset_id=f.asset_id WHERE f.id>=1000 AND x.rel_path LIKE '%ben-geheim%'").unwrap().query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
            run_cmd(&srv, None, "people_set", serde_json::json!({ "ids": bens, "name": "PFam" })).unwrap();
            let t0 = std::time::Instant::now();
            while !run_cmd(&srv, scope.clone(), "people_names", serde_json::json!({})).unwrap().to_string().contains("PFam") {
                assert!(t0.elapsed().as_secs() < 60, "PFam nicht automatisch auf dem Foto der Familie");
                std::thread::sleep(Duration::from_millis(100));
            }
            let row = |n: &str| -> Option<(bool, Option<String>)> { use uf_core::rusqlite::OptionalExtension; c().query_row("SELECT done, birth FROM person WHERE name=?", [n], |r| Ok((r.get(0)?, r.get(1)?))).optional().unwrap() };
            let own = |cmd: &str, a: Value| run_cmd(&srv, scope.clone(), cmd, a).map_err(|e| e.to_string());
            let no = "Von dieser Person siehst du keine Fotos.";
            for n in ["PSrv", "GibtEsNicht"] {
                assert_eq!(own("people_rename", serde_json::json!({ "old": n, "new": "Neu" })).unwrap_err(), no, "{n}");
                assert_eq!(own("people_done", serde_json::json!({ "name": n, "done": true })).unwrap_err(), no, "{n}");
                assert_eq!(own("people_birth", serde_json::json!({ "name": n, "birth": "2000-01-01" })).unwrap_err(), no, "{n}");
            }
            // nicht mit einer unsichtbaren Person zusammenfuehren
            for n in ["PSrv", " PSrv "] {
                assert_eq!(own("people_rename", serde_json::json!({ "old": "PAnna", "new": n })).unwrap_err(), "Den Namen gibt es schon.");
            }
            assert_eq!((row("PSrv"), row("PAnna")), (Some((false, None)), Some((false, None))));
            for n in ["PAnna", "PFam"] {
                own("people_done", serde_json::json!({ "name": n, "done": true })).unwrap();
                own("people_birth", serde_json::json!({ "name": n, "birth": "1990-02-03" })).unwrap();
                assert_eq!(row(n), Some((true, Some("1990-02-03".into()))), "{n}");
                let tmp = format!("{n}2");
                own("people_rename", serde_json::json!({ "old": n, "new": tmp })).unwrap();
                own("people_rename", serde_json::json!({ "old": tmp, "new": n })).unwrap();
            }
            // Umzug und Handy (beide ueber people::merge_member)
            let at = uf_core::db::now_ms() + 1000;
            let hash: String = c().query_row("SELECT hash FROM asset WHERE id=(SELECT asset_id FROM face WHERE id=?)", [face(&ia)], |r| r.get(0)).unwrap();
            let ch = |k: i64, kind: &str, key: &str, v: Value| serde_json::json!({ "seq": k + 1, "at": at + k, "device": "pc-anna", "kind": kind, "key": key, "value": v });
            let send = |list: Vec<Value>| migrate_changes(&srv, scope.clone(), &serde_json::json!({ "changes": list })).unwrap();
            let r = send(vec![
                ch(0, "person", "PSrv", serde_json::json!({ "done": true })),
                ch(1, "person_birth", "PSrv", serde_json::json!({ "birth": "2000-01-01" })),
                ch(2, "person_birth", "GibtEsNicht", serde_json::json!({ "birth": "2000-01-01" })),
                ch(3, "person_rename", "PSrv", serde_json::json!("Neu")),
                ch(4, "person_rename", "PAnna", serde_json::json!("PSrv")),
            ]);
            assert_eq!((r["sent"].as_i64(), r["accepted"].as_i64(), r["taken"].as_i64()), (Some(5), Some(0), Some(0)), "{r}");
            assert_eq!((row("PSrv"), row("GibtEsNicht"), row("Neu")), (Some((false, None)), None, None));
            assert!(row("PAnna").is_some());
            // in einer Liste: Gesicht benennen, umbenennen, Angaben zum neuen Namen (Geburtstag davor in einem eigenen Stueck)
            assert_eq!(send(vec![ch(8, "person_birth", "PNeu2", serde_json::json!({ "birth": "2001-01-01" }))])["accepted"], 0);
            let r = send(vec![
                ch(5, "face", &format!("{hash}#0"), serde_json::json!({ "state": "confirmed", "person": "PNeu" })),
                ch(6, "person_rename", "PNeu", serde_json::json!("PNeu2")),
                ch(7, "person", "PNeu2", serde_json::json!({ "done": true })),
            ]);
            assert_eq!(r["accepted"], 4, "{r}");
            assert_eq!(row("PNeu2"), Some((true, Some("2001-01-01".into()))));
            // Verwalter: ohne Einschraenkung, auch bei Personen auf fremden privaten Fotos
            let boss = scope_of(&srv, &admin).unwrap();
            run_cmd(&srv, boss.clone(), "people_done", serde_json::json!({ "name": "PNeu2", "done": false })).unwrap();
            run_cmd(&srv, boss, "people_rename", serde_json::json!({ "old": "PNeu2", "new": "PAnna" })).unwrap();
            // zurueck auf Anfang: die uebrigen Pruefungen erwarten unbenannte Gesichter
            run_cmd(&srv, None, "people_reset", serde_json::json!({})).unwrap();
            c().execute("DELETE FROM person", []).unwrap();
        }
        probe("docs_list", serde_json::json!({ "text": "" })).expect("docs_list");
        probe("docs_counts", serde_json::json!({})).expect("docs_counts");
        probe("docs_upcoming", serde_json::json!({})).expect("docs_upcoming");
        probe("docs_find_text", serde_json::json!({ "text": "geheim" })).expect("docs_find_text");
        // Einzelne Fotos: eigene ja, fremde nein
        assert!(probe("asset_detail", serde_json::json!({ "id": one_ok, "exif": false })).is_some(), "{who}: eigenes Foto");
        assert!(run_cmd(&srv, scope.clone(), "asset_detail", serde_json::json!({ "id": one_bad, "exif": false })).is_err(), "{who}: fremdes Foto");
        assert!(run_cmd(&srv, scope.clone(), "asset_faces", serde_json::json!({ "id": one_bad })).is_err());
        assert!(run_cmd(&srv, scope.clone(), "fav_set", serde_json::json!({ "ids": [one_bad], "on": true })).is_err());
        // Favoriten: eigene je Konto
        run_cmd(&srv, scope.clone(), "fav_set", serde_json::json!({ "ids": [one_ok], "on": true })).unwrap();
        let favs = probe("fav_list", serde_json::json!({})).unwrap();
        assert!(favs.as_array().unwrap().iter().any(|v| v.as_i64() == Some(one_ok)));
        let favtl = probe("timeline", serde_json::json!({ "scope": ["@fav"] })).unwrap();
        let ids = |v: &Value| -> HashSet<i64> { v["ids"].as_array().unwrap().iter().filter_map(Value::as_i64).collect() };
        // Verwalter: gemeinsame Favoriten, soweit sichtbar; Mitglied: nur der eigene
        let want_fav: HashSet<i64> = if who == "admin" {
            favs.as_array().unwrap().iter().filter_map(Value::as_i64).filter(|i| ok.contains(i)).collect()
        } else {
            [one_ok].into()
        };
        assert_eq!(ids(&favtl), want_fav, "{who}: Favoriten-Ansicht");
        // M11: Suche (Filter „Favoriten“ und Text „favoriten“) = dieselben Favoriten wie die Zeitleiste
        let sf = probe("search", serde_json::json!({ "q": { "text": "", "fav": true } })).expect("search fav");
        assert_eq!(ids(&sf), want_fav, "{who}: Suchfilter Favoriten");
        let st = probe("search", serde_json::json!({ "q": { "text": "favoriten" } })).expect("search favoriten");
        assert_eq!(ids(&st), want_fav, "{who}: Textsuche favoriten");
        // Bilder ueber /uf/
        let cc = c();
        let s = scope.clone().unwrap();
        for id in &all {
            assert_eq!(guard::check_uf(&cc, &s, &format!("/thumb/{id}")), ok.contains(id), "{who}: /uf/thumb/{id}");
            assert_eq!(guard::check_uf(&cc, &s, &format!("/file/{id}")), ok.contains(id));
        }
        assert!(!guard::check_uf(&cc, &s, "/ext/0"), "fremde Dateien am Server nie");
        // 1.2.6 A4: Einstellungen – Mitglieder nur die Positivliste (kein Sicherungsziel, keine Kennungen)
        {
            let cc = c();
            uf_core::db::setting_set(&cc, "syncTarget", &serde_json::json!(p("Anna"))).unwrap();
            uf_core::db::setting_set(&cc, "geocode", &serde_json::json!(true)).unwrap();
            let st = run_cmd(&srv, scope.clone(), "settings_get", serde_json::json!({})).expect("settings_get");
            let keys: Vec<&String> = st.as_object().unwrap().keys().collect();
            assert!(keys.iter().any(|k| *k == "geocode"), "{who}: geocode fehlt {st}");
            if who == "admin" {
                assert!(keys.iter().any(|k| *k == "syncTarget"));
            } else {
                assert!(keys.iter().all(|k| uf_app::cmd::library::MEMBER_SETTINGS.contains(&k.as_str())), "{who}: settings_get {st}");
            }
        }
        // Verwalter-Befehle: Mitglieder nein
        if who != "admin" {
            for cmd in ["library_add", "settings_set", "sync_owner", "sync_check", "copy_to", "export_run", "organize_run", "map_zones", "log_read", "library_list", "index_overview", "sync_transfer", "folders_new", "ext_take"] {
                assert!(run_cmd(&srv, scope.clone(), cmd, serde_json::json!({})).is_err_and(|e| e.contains("Verwalter")), "{who}: {cmd}");
            }
            // Schreiben: Familie nur Anna
            let fam_one = *iff.iter().next().unwrap();
            let w = run_cmd(&srv, scope.clone(), "date_fix", serde_json::json!({ "ids": [fam_one], "shift": 0 }));
            assert_eq!(w.is_ok(), who == "anna", "{who}: date_fix in Familie: {w:?}");
        }
        // jeder Befehl der Mitglieder-Liste: ohne passende Argumente darf er scheitern, aber nichts Fremdes zeigen
        for cmd in guard::member_commands() {
            // sync_invite oeffnet den Abgleich-Port (eigener Test unten)
            if cmd == "ui_log" || cmd == "sync_invite" {
                continue;
            }
            for args in [serde_json::json!({}), serde_json::json!({ "id": one_bad, "ids": [one_bad] })] {
                let _ = probe(cmd, args);
            }
        }
    }
    // Fotos-Papierkorb fuer Mitglieder (0.4): eigenes loeschen ja, fremdes nein; landet im Papierkorb der Freigabe;
    // Liste und Wiederherstellen nur eigene
    let sa = scope_of(&srv, &anna).unwrap();
    let sb = scope_of(&srv, &ben).unwrap();
    let sadm = scope_of(&srv, &admin).unwrap();
    // 1.2.12 Kopieren in der PC-App: Einmal-Schlüssel nur für sichtbare Fotos (fremde fallen still weg)
    {
        let cc = c();
        let every: Vec<i64> = all.iter().copied().collect();
        for (who, s) in [("anna", &sa), ("ben", &sb), ("admin", &sadm)] {
            let r = copyticket::issue(&cc, s.as_deref(), &serde_json::json!({ "ids": every })).unwrap();
            let got: HashSet<i64> = copyticket::ids(r["t"].as_str().unwrap()).unwrap().into_iter().collect();
            assert_eq!(got, allowed(who), "Kopier-Schlüssel {who}");
        }
        let foreign: Vec<i64> = ib.iter().copied().collect();
        assert!(copyticket::issue(&cc, sa.as_deref(), &serde_json::json!({ "ids": foreign })).is_err(), "nur fremde Fotos");
        assert!(copyticket::ids("0000").is_none());
    }
    let a1 = *ia.iter().next().unwrap();
    let b1 = *ib.iter().next().unwrap();
    assert!(run_cmd(&srv, sa.clone(), "trash_delete", serde_json::json!({ "ids": [b1] })).is_err(), "fremdes Foto loeschen");
    let fam1 = *iff.iter().next().unwrap();
    assert!(run_cmd(&srv, sb.clone(), "trash_delete", serde_json::json!({ "ids": [fam1] })).is_err(), "Familie nur lesen");
    let del = run_cmd(&srv, sa.clone(), "trash_delete", serde_json::json!({ "ids": [a1] })).unwrap();
    assert_eq!(del["done"], 1, "{del}");
    let in_trash: Vec<_> = std::fs::read_dir(nas.join("Anna/.unforget-papierkorb")).unwrap().collect();
    assert_eq!(in_trash.len(), 1, "Papierkorb der Freigabe Anna (E4)");
    let ta = run_cmd(&srv, sa.clone(), "trash_list", serde_json::json!({})).unwrap();
    assert_eq!(ta.as_array().unwrap().len(), 1);
    for s in [sb.clone(), sadm.clone()] {
        let t = run_cmd(&srv, s, "trash_list", serde_json::json!({})).unwrap();
        assert!(t.as_array().unwrap().is_empty(), "fremder Papierkorb: {t}");
    }
    // Vorschaubild im Papierkorb: Anna ja, Ben und Verwalter nicht; das Foto selbst niemand
    {
        let cc = c();
        assert!(guard::check_uf(&cc, sa.as_ref().unwrap(), &format!("/thumb/{a1}")), "eigenes Vorschaubild im Papierkorb");
        assert!(!guard::check_uf(&cc, sa.as_ref().unwrap(), &format!("/file/{a1}")));
        for s in [&sb, &sadm] {
            assert!(!guard::check_uf(&cc, s.as_ref().unwrap(), &format!("/thumb/{a1}")), "fremdes Vorschaubild im Papierkorb");
        }
    }
    // Ben kann Annas Eintrag weder wiederherstellen noch endgueltig loeschen
    let tid = ta[0]["id"].as_i64().unwrap();
    let r = run_cmd(&srv, sb.clone(), "trash_purge", serde_json::json!({ "ids": [tid] })).unwrap();
    assert_eq!(r["done"], 0);
    let r = run_cmd(&srv, sb.clone(), "trash_restore", serde_json::json!({ "batch": del["batch"] })).unwrap();
    assert_eq!(r["done"], 0);
    let r = run_cmd(&srv, sa.clone(), "trash_restore", serde_json::json!({ "batch": del["batch"] })).unwrap();
    assert_eq!(r["done"], 1, "{r}");
    assert!(nas.join("Anna").join(c().query_row("SELECT rel_path FROM file WHERE asset_id=?", [a1], |r| r.get::<_, String>(0)).unwrap().trim_start_matches("Anna/")).exists());
    // Dateien: Speicherorte je Konto, fremde Freigabe gesperrt, Herunterladen nur Eigenes
    let pl = run_cmd(&srv, sa.clone(), "fm_places", serde_json::json!({})).unwrap();
    let names: Vec<&str> = pl.as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["Anna", "Familie"]);
    assert!(run_cmd(&srv, sa.clone(), "fm_list", serde_json::json!({ "path": p("Ben") })).is_err());
    assert!(run_cmd(&srv, sa.clone(), "fm_list", serde_json::json!({ "path": p("Server") })).is_err(), "ausserhalb der Freigaben");
    let l = run_cmd(&srv, sa.clone(), "fm_list", serde_json::json!({ "path": p("Anna") })).unwrap();
    assert_eq!(l.as_array().unwrap().len(), 3, "{l}");
    let adm_pl = run_cmd(&srv, sadm.clone(), "fm_places", serde_json::json!({})).unwrap();
    assert!(!adm_pl.to_string().contains("\"Anna\""), "Verwalter sieht Annas Freigabe nicht als Ort (E1): {adm_pl}");
    {
        let _g = uf_core::nas::enter(sb.clone());
        assert!(uf_core::fileman::allow(&c(), &p("Anna/anna-geheim-0.jpg"), false).is_err());
        assert!(uf_core::fileman::upload_target(&c(), &p("Familie"), "x.txt").is_err(), "Familie nur lesen");
        assert!(uf_core::fileman::upload_target(&c(), &p("Ben"), "x.txt").is_ok());
    }
    // 1.2.7 Protokoll: Mitglieder sehen nur Freigaben mit Recht, nie IP oder Rechner; Wiederherstellen nur Eigenes
    {
        {
            let _act = uf_core::audit::act(Some(crate::protokoll::actor_for(&anna, "192.0.2.10")));
            let r = run_cmd(&srv, sa.clone(), "fm_trash", serde_json::json!({ "paths": [p("Anna/anna-geheim-1.jpg")] })).unwrap();
            assert_eq!(r["done"], 1, "{r}");
        }
        let smb = uf_core::audit::Actor { source: "smb", account: Some(ben_id), smb_user: "ben".into(), ip: "192.0.2.11".into(), host: "BENPC".into() };
        assert!(uf_core::audit::record_path(&c(), &smb, "del", &p("Ben/ben-geheim-2.jpg"), None, uf_core::audit::now_ms()).unwrap());
        let list = |me: &auth::Info, s: &Option<Arc<uf_core::nas::Scope>>| crate::protokoll::op(&srv, me, s.clone(), &serde_json::json!({ "op": "list" })).unwrap();
        let la = list(&anna, &sa);
        let rows = la["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "Anna: nur ihr Eintrag {la}");
        assert_eq!((rows[0]["op"].as_str(), rows[0]["restorable"].as_bool(), rows[0]["account"].as_i64()), (Some("del"), Some(true), Some(anna_id)), "{la}");
        let ta = la.to_string();
        assert!(!ta.contains("192.0.2.") && !ta.contains("BENPC") && !ta.contains("ben-geheim"), "Anna sieht IP/Rechner/Fremdes: {ta}");
        assert!(!ta.contains("\"Ben\""), "Anna sieht Bens Namen/Freigabe: {ta}");
        let lb = list(&ben, &sb);
        assert!(!lb.to_string().contains("192.0.2.") && !lb.to_string().contains("anna-geheim") && !lb.to_string().contains("\"Anna\""), "Ben: {lb}");
        assert_eq!(lb["rows"].as_array().unwrap().len(), 1);
        let who_b = crate::protokoll::op(&srv, &ben, sb.clone(), &serde_json::json!({ "op": "who" })).unwrap();
        assert!(!who_b.to_string().contains("Anna"), "Ben: who {who_b}");
        assert!(crate::protokoll::op(&srv, &anna, sa.clone(), &serde_json::json!({ "op": "set_days", "days": 5 })).is_err());
        // Verwalter (E1: ohne Recht auf Annas/Bens Freigabe) sieht deren Einträge nicht – Familie wäre sichtbar
        let ladm = list(&admin, &sadm);
        assert_eq!(ladm["admin"], true);
        // Papierkorb: „gelöscht von“ (Namen wie in main)
        uf_core::nas::set_account_names(Box::new(move |id| if id == anna_id { vec!["Anna".into(), "anna".into()] } else { vec![] }));
        let tl = run_cmd(&srv, sa.clone(), "fm_trash_list", serde_json::json!({})).unwrap();
        assert!(tl.as_array().unwrap().iter().any(|e| e["by"] == "Anna"), "{tl}");
        // Ben kann Annas Eintrag nicht wiederherstellen, Anna schon
        let id = rows[0]["id"].as_i64().unwrap();
        assert!(crate::protokoll::op(&srv, &ben, sb.clone(), &serde_json::json!({ "op": "restore", "id": id })).is_err());
        let r = crate::protokoll::op(&srv, &anna, sa.clone(), &serde_json::json!({ "op": "restore", "id": id })).unwrap();
        assert_eq!(r["done"], 1, "{r}");
        assert!(nas.join("Anna/anna-geheim-1.jpg").is_file());
    }
    // Handys (0.4 Abschnitt 5): Anna sieht/richtet nur ihr eigenes Handy ein; Ziele nur, wo sie schreiben darf
    uf_core::syncwire::add_peer(&c(), "ph-anna", "Annas Handy", "phone", &[1u8; 32], None, "mine").unwrap();
    uf_core::syncwire::add_peer(&c(), "ph-ben", "Bens Handy", "phone", &[2u8; 32], None, "mine").unwrap();
    uf_core::nas::set_phone_owner(&c(), "ph-anna", anna_id).unwrap();
    uf_core::nas::set_phone_owner(&c(), "ph-ben", ben_id).unwrap();
    let st = run_cmd(&srv, sa.clone(), "sync_state", serde_json::json!({})).unwrap();
    let devs: Vec<&str> = st["peers"].as_array().unwrap().iter().map(|p| p["device"].as_str().unwrap()).collect();
    assert_eq!(devs, vec!["ph-anna"], "nur eigene Handys");
    // „Neue Fotos holen“: nur die eigenen Handys
    for a in [serde_json::json!({}), serde_json::json!({ "at": 1 })] {
        let f = run_cmd(&srv, sa.clone(), "sync_fetch", a).unwrap();
        let devs: Vec<&str> = f["phones"].as_array().unwrap().iter().map(|p| p["device"].as_str().unwrap()).collect();
        assert_eq!(devs, vec!["ph-anna"], "{f}");
        assert_eq!(f["phones"][0]["state"], "offline", "{f}");
    }
    assert!(run_cmd(&srv, sa.clone(), "folders_view", serde_json::json!({ "device": "ph-anna" })).is_ok());
    assert!(run_cmd(&srv, sa.clone(), "folders_view", serde_json::json!({ "device": "ph-ben" })).is_err_and(|e| e.contains("nicht dein Handy")));
    assert!(run_cmd(&srv, sa.clone(), "folders_view", serde_json::json!({})).is_err(), "ohne Geraet = der Server selbst");
    assert!(run_cmd(&srv, sa.clone(), "rule_save", serde_json::json!({ "device": "ph-ben", "phone": "/storage/emulated/0/DCIM", "name": "x", "on": true })).is_err());
    let dt = run_cmd(&srv, sa.clone(), "sync_default_target", serde_json::json!({})).unwrap();
    assert_eq!(dt["current"].as_str().unwrap(), p("Anna"), "Ziel = eigene Freigabe");
    let pd = run_cmd(&srv, sa.clone(), "pc_dirs", serde_json::json!({})).unwrap();
    assert!(!pd.to_string().contains("Ben") && !pd.to_string().contains("Server"), "{pd}");
    assert!(run_cmd(&srv, sa.clone(), "pc_dirs", serde_json::json!({ "path": p("Ben") })).is_err());
    // 1.2.6 F: Ordnerwahl am Server (auch Verwalter) nur in Freigaben mit Schreibrecht – nie Systemordner oder Datenordner
    {
        let root = run_cmd(&srv, sadm.clone(), "dirs_list", serde_json::json!({ "path": "" })).unwrap();
        let paths: Vec<&str> = root["paths"].as_array().expect("Freigabenliste").iter().map(|v| v.as_str().unwrap()).collect();
        assert!(!paths.is_empty() && paths.iter().all(|x| [p("Familie")].contains(&x.to_string())), "nur beschreibbare Freigaben: {root}");
        for bad in ["/".to_string(), data.to_string_lossy().to_string(), p("Server"), nas.to_string_lossy().to_string()] {
            assert!(run_cmd(&srv, sadm.clone(), "dirs_list", serde_json::json!({ "path": bad })).is_err(), "dirs_list {bad}");
            assert!(run_cmd(&srv, sadm.clone(), "pc_dirs", serde_json::json!({ "path": bad })).is_err(), "pc_dirs {bad}");
            assert!(run_cmd(&srv, sadm.clone(), "settings_set", serde_json::json!({ "key": "syncTarget", "value": bad })).is_err(), "syncTarget {bad}");
            assert!(run_cmd(&srv, sadm.clone(), "target_move", serde_json::json!({ "kind": "photos", "path": bad, "apply": false })).is_err(), "target_move {bad}");
        }
        let fam_l = run_cmd(&srv, sadm.clone(), "dirs_list", serde_json::json!({ "path": p("Familie") })).unwrap();
        assert_eq!((fam_l["show"].as_str(), fam_l["parent"].as_str()), (Some("Familie"), Some("")), "{fam_l}");
        // Unterordner: Pfad ohne \\?\ (wird als Ziel gespeichert und mit den Freigaben verglichen)
        std::fs::create_dir_all(p("Familie/Unter")).unwrap();
        let sub_l = run_cmd(&srv, sadm.clone(), "dirs_list", serde_json::json!({ "path": p("Familie/Unter") })).unwrap();
        assert!(!sub_l.to_string().contains(r"\\\\?\\") && sub_l["show"] == "Familie › Unter", "{sub_l}");
        let pd = run_cmd(&srv, sadm.clone(), "pc_dirs", serde_json::json!({})).unwrap();
        assert!(!pd.to_string().contains("Server") && !pd.to_string().contains("\"Anna\""), "{pd}");
        let dt = run_cmd(&srv, sadm.clone(), "sync_default_target", serde_json::json!({})).unwrap();
        assert_eq!(dt["suggest"].as_str().map(PathBuf::from), Some(nas.join("Familie").join("Handys")), "eine Freigabe: Vorschlag {dt}");
    }
    {
        // Abgleich mit Annas Rechten: Ziel ihres Handys, Schreiben nur dort
        uf_core::nas::set_accounts(Box::new(move |id| (id == anna_id).then_some(false)));
        let sc = uf_core::nas::phone_scope(&c(), "ph-anna").unwrap().expect("Annas Handy hat ihren Sichtbereich");
        assert!(!sc.admin && sc.account == anna_id);
        assert!(uf_core::nas::phone_scope(&c(), "ph-ben").is_err(), "Konto nicht aktiv: Handy darf nichts");
        assert!(uf_core::nas::phone_scope(&c(), "ph-unbekannt").unwrap().is_none(), "ohne Besitzer wie bisher");
        assert_eq!(uf_core::syncwire::phone_base(&c(), "ph-anna").unwrap().unwrap(), nas.join("Anna").join("Annas Handy"));
        let _g = uf_core::nas::enter(Some(sc));
        let up = uf_core::syncwire::Up { hash: "x".into(), name: "a.jpg".into(), rel_dir: String::new(), taken: 0, mtime: 0, total: 1, offset: 0, shared: false };
        assert!(uf_core::syncwire::target_dir(&c(), "ph-anna", &up, "Annas Handy").unwrap().starts_with(nas.join("Anna")));
    }
    // Datei-Kanal des Handys (filenet „fm“): mit Annas Rechten schreiben in Stuecken, Pruefsumme, fremde Freigabe nein
    {
        let pk = |head: Value, bytes: &[u8]| {
            let h = serde_json::to_vec(&head).unwrap();
            let mut v = (h.len() as u32).to_le_bytes().to_vec();
            v.extend(h);
            v.extend_from_slice(bytes);
            v
        };
        let fm = |s: &Option<Arc<uf_core::nas::Scope>>, head: Value, bytes: &[u8]| -> anyhow::Result<Vec<u8>> {
            let _g = uf_core::nas::enter(s.clone());
            uf_app::filenet::handle(&srv.app, &pk(head, bytes))
        };
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let tmp = dir.join("vergleich.bin");
        std::fs::write(&tmp, &data).unwrap();
        let hash = uf_core::syncrules::hash_file(&tmp).unwrap();
        let put = |s: &Option<Arc<uf_core::nas::Scope>>, d: &str, off: usize, end: usize, h: &str| -> anyhow::Result<Value> {
            let r = fm(s, serde_json::json!({ "cmd": "put", "path": d, "name": "vom-handy.bin", "offset": off, "total": data.len(), "hash": h }), &data[off..end])?;
            Ok(serde_json::from_slice(&r)?)
        };
        assert!(put(&sb, &p("Anna"), 0, data.len(), &hash).is_err(), "Ben nicht in Annas Freigabe");
        let r1 = put(&sa, &p("Anna"), 0, 100_000, &hash).unwrap();
        assert_eq!(r1["have"], 100_000);
        // Stueck an falscher Stelle: Stand wird gemeldet, nichts geschrieben
        let r2 = put(&sa, &p("Anna"), 200_000, 300_000, &hash).unwrap();
        assert_eq!((r2["have"].as_u64(), r2["path"].is_null()), (Some(100_000), true));
        let r3 = put(&sa, &p("Anna"), 100_000, 300_000, &hash).unwrap();
        let got = r3["path"].as_str().unwrap().to_string();
        assert_eq!(std::fs::read(&got).unwrap(), data, "angekommen und gleich");
        // falsche Pruefsumme: verworfen, keine halbe Datei bleibt
        assert!(put(&sa, &p("Anna"), 0, data.len(), "falsch").is_err());
        assert!(!std::fs::read_dir(nas.join("Anna")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".uf-part")));
        // M13: /api/fs_upload – abgeschnittener Inhalt wird nie eine fertige Datei, kein Platz = sofort Fehler
        let anna = p("Anna");
        let up = |name: &'static str, len: Option<u64>| crate::Upload { dir: &anna, sub: "", name, hash: "", size: None, len };
        let r = crate::upload(&srv, sa.clone(), &up("kurz.bin", Some(1000)), &mut &data[..400]);
        assert!(r.as_ref().is_err_and(|e| e.contains("unvollständig")), "abgeschnitten: {r:?}");
        let r = crate::upload(&srv, sa.clone(), &up("riesig.bin", Some(u64::MAX / 4)), &mut &data[..10]);
        assert!(r.as_ref().is_err_and(|e| e.starts_with("Kein Platz mehr auf dem Server")), "kein Platz: {r:?}");
        let (ok_path, _) = crate::upload(&srv, sa.clone(), &up("ganz.bin", Some(1000)), &mut &data[..1000]).unwrap();
        assert_eq!(std::fs::read(&ok_path).unwrap(), &data[..1000]);
        let names: Vec<String> = std::fs::read_dir(nas.join("Anna")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        assert!(!names.iter().any(|n| n.ends_with(".uf-part") || n.starts_with("kurz") || n.starts_with("riesig")), "{names:?}");
        // lesen: eigene ja, fremde nein; Liste und Speicherorte nach Rechten
        let g = fm(&sa, serde_json::json!({ "cmd": "get", "path": got, "offset": 0 }), &[]).unwrap();
        let n = u32::from_le_bytes(g[..4].try_into().unwrap()) as usize;
        assert_eq!(&g[4 + n..], &data[..], "eine Datei unter einem Stueck: ganz");
        assert!(fm(&sb, serde_json::json!({ "cmd": "get", "path": got, "offset": 0 }), &[]).is_err());
        let pl: Value = serde_json::from_slice(&fm(&sa, serde_json::json!({ "cmd": "places" }), &[]).unwrap()).unwrap();
        assert_eq!(pl.as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect::<Vec<_>>(), vec!["Anna", "Familie"]);
        assert!(fm(&sa, serde_json::json!({ "cmd": "list", "path": p("Ben") }), &[]).is_err());
        let h: Value = serde_json::from_slice(&fm(&sa, serde_json::json!({ "cmd": "hash", "path": got }), &[]).unwrap()).unwrap();
        assert_eq!(h.as_str().unwrap(), hash);
        let _ = std::fs::remove_file(&got);
    }
    // Recht entziehen wirkt sofort
    nas_op(&srv, &admin, &serde_json::json!({ "op": "right", "id": fam, "account": ben_id, "level": 0 })).unwrap();
    let tl = run_cmd(&srv, scope_of(&srv, &ben).unwrap(), "timeline", serde_json::json!({})).unwrap();
    assert_eq!(tl["ids"].as_array().unwrap().len(), 3, "Ben nur noch eigene");

    // 0.4.5 Doppelte Dateien: Annas Foto als Kopie in „Familie“ (Ben hat dort jetzt kein Recht mehr), Bens Foto doppelt
    // in seiner eigenen Freigabe. Jeder sieht nur Gruppen, deren Kopien er alle sieht; löschen nur mit Schreibrecht.
    std::fs::copy(nas.join("Anna/anna-geheim-1.jpg"), nas.join("Familie/kopie-anna.jpg")).unwrap();
    std::fs::create_dir_all(nas.join("Ben/unter")).unwrap();
    std::fs::copy(nas.join("Ben/ben-geheim-1.jpg"), nas.join("Ben/unter/ben-geheim-1.jpg")).unwrap();
    run_cmd(&srv, None, "index_start", serde_json::json!({})).unwrap();
    let t0 = std::time::Instant::now();
    loop {
        let n: i64 = c().query_row("SELECT COUNT(*) FROM file", [], |r| r.get(0)).unwrap();
        if n == 14 {
            break;
        }
        assert!(t0.elapsed().as_secs() < 120, "Einlesen der Kopien: {n} von 14 Dateien");
        std::thread::sleep(Duration::from_millis(300));
    }
    let (sa, sb) = (scope_of(&srv, &anna).unwrap(), scope_of(&srv, &ben).unwrap());
    let groups = |s: &Option<Arc<uf_core::nas::Scope>>| run_cmd(&srv, s.clone(), "dups_list", serde_json::json!({})).unwrap()["groups"].as_array().unwrap().clone();
    let ga = groups(&sa);
    assert_eq!(ga.len(), 1, "Anna: eine Gruppe {ga:?}");
    let ga0 = &ga[0]["copies"];
    assert_eq!(ga0.as_array().unwrap().len(), 2);
    assert!(ga0.to_string().contains("kopie-anna.jpg") && !ga0.to_string().contains("ben-geheim"));
    let gb = groups(&sb);
    assert_eq!(gb.len(), 1, "Ben: nur seine eigene Gruppe {gb:?}");
    assert!(!serde_json::Value::Array(gb.clone()).to_string().contains("anna"), "Ben sieht nichts von Anna");
    assert!(groups(&sadm).is_empty(), "Verwalter sieht weder Annas noch Bens eigene Freigabe");
    let fid = |g: &Value, name: &str| g["copies"].as_array().unwrap().iter().find(|x| x["name"] == name).unwrap()["file"].as_i64().unwrap();
    let anna_copy = fid(&ga[0], "kopie-anna.jpg");
    let anna_orig = fid(&ga[0], "anna-geheim-1.jpg");
    // Ben darf Annas Kopie nicht löschen
    // M6: und erfährt dabei nichts – weder Pfad noch Name, gleiche Meldung wie für eine Nummer, die es nicht gibt
    let r = run_cmd(&srv, sb.clone(), "dups_trash", serde_json::json!({ "files": [anna_copy, anna_orig, 999_999] })).unwrap();
    assert_eq!(r["done"], 0, "{r}");
    let txt = r.to_string();
    for secret in ["kopie-anna", "anna-geheim", "Familie", "Anna"] {
        assert!(!txt.contains(secret), "Ben liest „{secret}“ aus dups_trash: {txt}");
    }
    let msgs: Vec<String> = r["skipped"].as_array().unwrap().iter().map(|m| m.as_str().unwrap().split_once(": ").unwrap().1.to_string()).collect();
    assert!(msgs.len() == 3 && msgs.iter().all(|m| *m == msgs[0]), "fremd = nicht vorhanden: {msgs:?}");
    assert!(nas.join("Familie/kopie-anna.jpg").exists());
    // Anna hakt beide an: eine bleibt, die andere landet im Papierkorb ihrer Freigabe; Rückgängig legt sie zurück
    let r = run_cmd(&srv, sa.clone(), "dups_trash", serde_json::json!({ "files": [anna_copy, anna_orig] })).unwrap();
    assert_eq!(r["done"], 1, "{r}");
    assert_eq!(r["skipped"].as_array().unwrap().len(), 1, "letzte Kopie bleibt: {r}");
    assert_eq!(nas.join("Familie/kopie-anna.jpg").exists() as u8 + nas.join("Anna/anna-geheim-1.jpg").exists() as u8, 1);
    assert!(groups(&sa).is_empty());
    let back = run_cmd(&srv, sa.clone(), "trash_restore", serde_json::json!({ "batch": r["batch"] })).unwrap();
    assert_eq!(back["done"], 1, "{back}");
    assert!(nas.join("Familie/kopie-anna.jpg").exists() && nas.join("Anna/anna-geheim-1.jpg").exists());
    assert_eq!(groups(&sa).len(), 1);

    // Kopie in „_Duplikate“ ganz oben im Bibliotheksordner (keine Freigabe): Anna und Ben sehen sie nicht, Annas
    // Gruppe bleibt wie sie ist; über den Pfad löschen geht für keinen der beiden
    let loose = nas.join("_Duplikate/Anna/anna-geheim-1.jpg");
    std::fs::create_dir_all(loose.parent().unwrap()).unwrap();
    std::fs::copy(nas.join("Anna/anna-geheim-1.jpg"), &loose).unwrap();
    let ga = groups(&sa);
    assert_eq!((ga.len(), ga[0]["copies"].as_array().unwrap().len()), (1, 2), "{ga:?}");
    assert!(!Value::Array(ga).to_string().contains("_Duplikate"));
    assert!(!Value::Array(groups(&sb)).to_string().contains("_Duplikate"));
    // M6: unsichtbar, nicht vorhanden und außerhalb von _Duplikate antworten gleich
    let nope = nas.join("_Duplikate/Anna/gibt-es-nicht.jpg");
    let outside = nas.join("Anna/anna-geheim-1.jpg");
    for s in [&sa, &sb] {
        let r = run_cmd(&srv, s.clone(), "dups_trash", serde_json::json!({ "files": [], "loose": [loose.to_string_lossy(), nope.to_string_lossy(), outside.to_string_lossy()] })).unwrap();
        assert_eq!(r["done"], 0, "{r}");
        let msgs: Vec<String> = r["skipped"].as_array().unwrap().iter().map(|m| m.as_str().unwrap().rsplit_once(": ").unwrap().1.to_string()).collect();
        assert!(msgs.len() == 3 && msgs.iter().all(|m| *m == msgs[0]), "gleiche Meldung: {msgs:?}");
    }
    assert!(loose.exists());

    // M7: Ben darf „Familie“ wieder lesen – Annas Kopie dort ist jetzt auch für andere sichtbar: sie bleibt (statt der
    // in Annas eigener Freigabe), ist nicht vorausgewählt und trägt den Namen der Freigabe
    nas_op(&srv, &admin, &serde_json::json!({ "op": "right", "id": fam, "account": ben_id, "level": 1 })).unwrap();
    let sa = scope_of(&srv, &anna).unwrap();
    let ga = groups(&sa);
    let fam_copy = ga[0]["copies"].as_array().unwrap().iter().find(|x| x["name"] == "kopie-anna.jpg").unwrap().clone();
    assert_eq!((fam_copy["keep"].as_bool(), fam_copy["shared"].as_str()), (Some(true), Some("Familie")), "{ga:?}");
    let own = ga[0]["copies"].as_array().unwrap().iter().find(|x| x["name"] == "anna-geheim-1.jpg").unwrap().clone();
    assert_eq!((own["keep"].as_bool(), own["shared"].is_null()), (Some(false), true), "{ga:?}");

    // 1.2.6 E: Freigabe nachträglich als eigene markieren – nur Verwalter, je Konto höchstens eine; fremde eigene
    // Freigabe ist nie Ziel-Vorschlag, das Konto darf darin schreiben
    std::fs::create_dir_all(nas.join("Carl")).unwrap();
    let carl_id = srv.auth.create("Carl", "carl-pass", auth::Role::Member).unwrap();
    let r = share(&admin, "Carl", None);
    let sc_id = r["shares"].as_array().unwrap().iter().find(|s| s["name"] == "Carl").unwrap()["id"].as_i64().unwrap();
    let mark = |who: &auth::Info, acc: i64| nas_op(&srv, who, &serde_json::json!({ "op": "save", "id": sc_id, "name": "Carl", "path": p("Carl"), "show": true, "personal": acc }));
    assert!(mark(&anna, anna_id).is_err(), "Mitglied darf nicht markieren");
    assert!(mark(&admin, anna_id).is_err_and(|e| e.contains("schon eine eigene")), "Anna hat schon eine");
    mark(&admin, carl_id).unwrap();
    for (who, s) in [("Verwalter", scope_of(&srv, &admin).unwrap()), ("Anna", scope_of(&srv, &anna).unwrap()), ("Ben", scope_of(&srv, &ben).unwrap())] {
        let dt = run_cmd(&srv, s, "sync_default_target", serde_json::json!({})).unwrap();
        assert!(!dt.to_string().contains("Carl"), "{who}: {dt}");
    }
    let carl = srv.auth.get(carl_id).unwrap();
    let dt = run_cmd(&srv, scope_of(&srv, &carl).unwrap(), "sync_default_target", serde_json::json!({})).unwrap();
    assert_eq!(dt["current"].as_str().unwrap(), p("Carl"), "Carl: eigene Freigabe");
    assert!(uf_core::nas::Scope::load(&c(), carl_id, false).unwrap().writes(&p("Carl/x.jpg")));

    // 1.2.6 F+G Runde 1: Mitglied wählt unter seinen beschreibbaren Freigaben – nur für das eigene Handy (phoneBase:),
    // das globale Ziel bleibt beim Verwalter; Regeln/Übertragungen nur mit Schreib- bzw. Leserecht
    {
        let sa = scope_of(&srv, &anna).unwrap();
        let root = run_cmd(&srv, sa.clone(), "dirs_list", serde_json::json!({ "path": "" })).unwrap();
        let paths: Vec<String> = root["paths"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        assert!(paths.contains(&p("Anna")) && !paths.contains(&p("Ben")) && !paths.contains(&p("Server")), "Anna: nur beschreibbare: {root}");
        assert!(run_cmd(&srv, sa.clone(), "dirs_list", serde_json::json!({ "path": p("Ben") })).is_err());
        let global = uf_core::syncwire::sync_target(&c()).unwrap();
        let fam_h = p("Familie/Handys-Anna");
        let mv = |kind: &str, dev: &str, path: &str, apply: bool| run_cmd(&srv, sa.clone(), "target_move", serde_json::json!({ "kind": kind, "device": dev, "path": path, "apply": apply }));
        assert!(mv("photos", "ph-anna", &fam_h, false).is_err_and(|e| e.contains("Verwalter")), "globales Ziel nein");
        assert!(mv("rule", "ph-anna", &fam_h, false).is_err_and(|e| e.contains("Verwalter")));
        assert!(mv("phone", "ph-ben", &fam_h, false).is_err_and(|e| e.contains("nicht dein Handy")));
        assert!(mv("phone", "ph-anna", &p("Ben"), false).is_err(), "fremde Freigabe");
        assert!(mv("phone", "ph-anna", &p("Server"), false).is_err(), "außerhalb der Freigaben");
        mv("phone", "ph-anna", &fam_h, true).unwrap();
        assert_eq!(uf_core::syncwire::base_of(&c(), "ph-anna").unwrap(), Some(PathBuf::from(&fam_h)), "Pin für Annas Handy");
        assert_eq!(uf_core::syncwire::sync_target(&c()).unwrap(), global, "globales Ziel unverändert");
        assert!(uf_core::syncwire::base_of(&c(), "ph-ben").unwrap() != Some(PathBuf::from(&fam_h)), "Bens Handy unverändert");
        let fv = run_cmd(&srv, sa.clone(), "folders_view", serde_json::json!({ "device": "ph-anna" })).unwrap();
        assert_eq!((fv["baseKind"].as_str(), fv["baseShow"].as_str()), (Some("phone"), Some("Familie › Handys-Anna")), "{}", fv["baseShow"]);
        // Regel/Übertragung: Ziel nur mit Schreibrecht
        assert!(run_cmd(&srv, sa.clone(), "rule_save", serde_json::json!({ "device": "ph-anna", "phone": "/storage/emulated/0/DCIM", "pc": p("Ben/x"), "name": "x", "on": true })).is_err_and(|e| e.contains("Schreibrecht")));
        assert!(run_cmd(&srv, sa.clone(), "job_add", serde_json::json!({ "device": "ph-anna", "dir": "up", "src": "/storage/emulated/0/DCIM", "dst": p("Ben/x") })).is_err_and(|e| e.contains("Schreibrecht")));
        assert!(run_cmd(&srv, sa.clone(), "job_add", serde_json::json!({ "device": "ph-anna", "dir": "down", "src": p("Ben/x"), "dst": "/storage/emulated/0/Download" })).is_err());
        // Ben liest Familie (oben gesetzt): pc_dirs zeigt sie mit write:false, als Ziel nein
        let sb = scope_of(&srv, &ben).unwrap();
        let pd = run_cmd(&srv, sb.clone(), "pc_dirs", serde_json::json!({})).unwrap();
        let famd = pd["dirs"].as_array().unwrap().iter().find(|d| d["name"] == "Familie").cloned().expect("Familie lesbar");
        assert_eq!(famd["write"].as_bool(), Some(false), "{pd}");
        let r = run_cmd(&srv, sb.clone(), "target_move", serde_json::json!({ "kind": "phone", "device": "ph-ben", "path": p("Familie/H"), "apply": false }));
        assert!(r.as_ref().is_err_and(|e| e.contains("Schreibrecht")), "{r:?}");
        assert!(run_cmd(&srv, sb.clone(), "rule_save", serde_json::json!({ "device": "ph-ben", "phone": "/storage/emulated/0/DCIM", "pc": p("Familie/H"), "name": "x", "on": true })).is_err_and(|e| e.contains("Schreibrecht")));

        // Runde 2: Verwalter pinnt das Handy eines Mitglieds – nur in Freigaben, in die der EIGENTÜMER schreiben darf
        let sv = scope_of(&srv, &admin).unwrap();
        let vmv = |dev: &str, path: &str, apply: bool| run_cmd(&srv, sv.clone(), "target_move", serde_json::json!({ "kind": "phone", "device": dev, "path": path, "apply": apply }));
        let dl = |s: &Option<std::sync::Arc<uf_core::nas::Scope>>, dev: &str, path: &str| run_cmd(&srv, s.clone(), "dirs_list", serde_json::json!({ "path": path, "device": dev }));
        let ar = dl(&sv, "ph-anna", "").unwrap();
        let ap: Vec<String> = ar["paths"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        assert!(ap.contains(&p("Anna")) && !ap.contains(&p("Ben")), "Wähler zeigt Annas beschreibbare Freigaben: {ar}");
        vmv("ph-anna", &p("Anna/Handy-V"), true).unwrap();
        assert_eq!(uf_core::syncwire::base_of(&c(), "ph-anna").unwrap(), Some(PathBuf::from(p("Anna/Handy-V"))), "Pin durch Verwalter");
        // Anna liest Carls Freigabe nur (Ben ist hier als Konto nicht aktiv, siehe set_accounts oben)
        nas_op(&srv, &admin, &serde_json::json!({ "op": "right", "id": sc_id, "account": anna_id, "level": 1 })).unwrap();
        let r = vmv("ph-anna", &p("Carl/H"), false);
        assert!(r.as_ref().is_err_and(|e| e.contains("Schreibrecht")), "Anna liest Carl nur: {r:?}");
        assert!(vmv("ph-ben", &p("Familie/H"), false).is_err(), "Konto nicht aktiv");
        // Mitglied: fremdes Handy im Wähler nein, globales Ziel mit „Verwalter“-Meldung
        assert!(dl(&sa, "ph-ben", "").is_err_and(|e| e.contains("nicht dein Handy")));
        assert!(run_cmd(&srv, sa.clone(), "target_move", serde_json::json!({ "kind": "photos", "path": fam_h, "apply": false })).is_err_and(|e| e.contains("Verwalter")));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
