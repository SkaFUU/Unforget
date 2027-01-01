// Abgleich PC <-> Handy im eigenen WLAN (Regeln: uf-core/sync.rs, Protokoll: uf-core/syncwire.rs).
// PC: nimmt verschluesselte Anfragen an (Port 47833), zeigt zum Koppeln einen QR-Code.
// Handy: koppelt mit dem Code, schickt eigene Aenderungen, holt die des PCs, sendet neue Fotos (nur beim Laden,
// ausser „immer“ ist eingestellt). Geloescht wird nichts – was am Handy fehlt, bleibt am PC.
use crate::*;
use uf_core::rusqlite::Connection;
use uf_core::syncwire::{self as w, Invite};

/// Laufender Zustand (nur im Speicher)
#[derive(Default)]
struct Net {
    /// PC: offene Einladung (Schluessel, gueltig bis)
    invite: Option<(Invite, Vec<u8>, Instant)>,
    /// PC: wessen Geraet sich mit der offenen Einladung verbindet (mine | other)
    invite_owner: String,
    /// Server (0.4): Konto, das die Einladung erzeugt hat – wird Besitzer des Handys
    invite_account: Option<i64>,
    /// PC: Anfragen werden angenommen
    listening: bool,
    /// letzter Abgleich (Text fuer die Oberflaeche)
    last: Option<Value>,
    /// Handy: laeuft gerade
    busy: bool,
}
static NET: std::sync::OnceLock<Mutex<Net>> = std::sync::OnceLock::new();
fn net() -> &'static Mutex<Net> {
    NET.get_or_init(Default::default)
}

const INVITE_MINUTES: u64 = 15;

/// Build-Kennung (Commit, Baudatum) aus build.rs
pub const BUILD: &str = env!("UF_BUILD");

/// diese App fuer den Versionsabgleich (M08)
pub fn app_info(app: &AppHandle) -> w::AppInfo {
    w::AppInfo { version: app.package_info().version.to_string(), features: w::FEATURES, build: BUILD.into() }
}

/// Gegenseiten im Vergleich: je gekoppeltem Geraet older | newer | same | unknown (noch kein Austausch seit dem Update)
pub fn peer_versions(app: &AppHandle, c: &Connection) -> anyhow::Result<Vec<Value>> {
    let me = app_info(app);
    let mut out = vec![];
    let cur = db::setting_get(c, "syncPcId")?.and_then(|v| v.as_str().map(String::from));
    for p in w::peers(c)?.into_iter().filter(|p| p.paired) {
        let seen = w::peer_app(c, &p.device)?;
        // 1.2.5: Ein Handy ist nur „älter“, wenn ihm Funktionen fehlen (Funktionsstufe) – die Handy-App erscheint
        // nicht mit jeder PC-/Server-Version, eine kleinere Nummer heißt nicht, dass es ein Update gibt. Umgekehrt
        // sagt die Handy-App „neuer“ nur bei höherer Funktionsstufe; PC und Server kennen zu jeder Version ein Update.
        let feat = |a: &Option<w::AppInfo>| a.as_ref().map_or(0, |x| x.features);
        let state = match &seen {
            None => "unknown",
            Some(a) => match w::compare(&me, a.as_ref()) {
                std::cmp::Ordering::Less if p.role == "phone" && a.is_some() && feat(a) >= me.features => "same",
                std::cmp::Ordering::Less => "older",
                std::cmp::Ordering::Greater if cfg!(any(target_os = "android", target_os = "ios")) && feat(a) <= me.features => "same",
                std::cmp::Ordering::Greater => "newer",
                std::cmp::Ordering::Equal => "same",
            },
        };
        let a = seen.flatten();
        out.push(serde_json::json!({ "device": p.device, "name": p.alias.clone().unwrap_or(p.name.clone()), "role": p.role,
            // Handy: der PC/Server, mit dem es gerade abgleicht
            "current": cur.as_deref() == Some(p.device.as_str()),
            "state": state, "version": a.as_ref().map(|x| x.version.clone()), "build": a.as_ref().map(|x| x.build.clone()) }));
    }
    Ok(out)
}

/// Gegenseite kann Funktionsstufe f? (unbekannt = ja: kein Austausch seit dem Update heisst nicht alt)
pub fn peer_can(c: &Connection, device: &str, f: u32) -> bool {
    match w::peer_app(c, device) {
        Ok(Some(Some(a))) => a.features >= f,
        Ok(Some(None)) => f == 0,
        _ => true,
    }
}

// ---------- PC: Anfragen annehmen ----------
/// Adressen dieses Rechners im WLAN/LAN (IPv4); die erste ist die, ueber die er ins Netz geht
fn local_ips() -> Vec<String> {
    let mut v = vec![];
    // Trick ohne Pakete: UDP "verbinden" zeigt die Adresse der Standard-Schnittstelle
    if let Ok(s) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if s.connect("192.168.255.255:9").is_ok() || s.connect("10.255.255.255:9").is_ok() {
            if let Ok(a) = s.local_addr() {
                if !a.ip().is_loopback() && !a.ip().is_unspecified() {
                    v.push(a.ip().to_string());
                }
            }
        }
    }
    v
}

/// Port und Adresse zum Annehmen (UNFORGET_SYNC_BIND zum Testen, z. B. 127.0.0.1:47833 ueber adb reverse)
fn bind_addr() -> String {
    std::env::var("UNFORGET_SYNC_BIND").unwrap_or_else(|_| format!("0.0.0.0:{}", w::PORT))
}

/// 0.4.3: Zeitpunkt (ms) der letzten Anfrage eines Handys/PCs – das nächtliche Update wartet, solange abgeglichen wird
static LAST_REQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Kam in den letzten ms Millisekunden eine Abgleich-Anfrage?
pub fn active_within(ms: u64) -> bool {
    let last = LAST_REQ.load(std::sync::atomic::Ordering::Relaxed);
    last > 0 && (uf_core::db::now_ms().max(0) as u64).saturating_sub(last) < ms
}

pub fn start_server(app: &AppHandle) {
    if !cfg!(desktop) {
        return;
    }
    {
        let mut n = net().lock();
        if n.listening {
            return;
        }
        n.listening = true;
    }
    let app = app.clone();
    std::thread::Builder::new()
        .name("uf-sync".into())
        .spawn(move || {
            let server = match tiny_http::Server::http(bind_addr()) {
                Ok(s) => s,
                Err(e) => {
                    uf_core::uflog!("abgleich", "Port nicht frei: {e}");
                    net().lock().listening = false;
                    return;
                }
            };
            for mut req in server.incoming_requests() {
                let app = app.clone();
                // jede Anfrage in eigenem Thread (Fotos koennen dauern)
                std::thread::spawn(move || {
                    LAST_REQ.store(uf_core::db::now_ms().max(0) as u64, std::sync::atomic::Ordering::Relaxed);
                    let mut body = vec![];
                    let dev = header(&req, "x-uf-dev").unwrap_or_default();
                    // in Stücken: im langsamen WLAN ist schon jedes davon ein Lebenszeichen des Handys
                    let mut buf = vec![0u8; 64 * 1024];
                    loop {
                        match std::io::Read::read(req.as_reader(), &mut buf) {
                            Ok(n) if n > 0 => {
                                body.extend_from_slice(&buf[..n]);
                                crate::live::heard(&dev);
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                            _ => break,
                        }
                    }
                    let (code, out) = match handle(&app, &req, &body) {
                        Ok(b) => (200, b),
                        Err(e) => {
                            uf_core::uflog!("abgleich", "Anfrage abgelehnt: {e}");
                            (400, e.to_string().into_bytes())
                        }
                    };
                    let _ = req.respond(tiny_http::Response::from_data(out).with_status_code(code));
                });
            }
        })
        .ok();
}

fn header(req: &tiny_http::Request, name: &'static str) -> Option<String> {
    req.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str().to_string())
}

fn handle(app: &AppHandle, req: &tiny_http::Request, body: &[u8]) -> anyhow::Result<Vec<u8>> {
    let op = req.url().trim_start_matches("/v1/").to_string();
    let dev = header(req, "x-uf-dev").ok_or_else(|| anyhow::anyhow!("Geraet fehlt"))?;
    let state = app.state::<AppState>();
    let c = state.db.conn()?;
    let aad = format!("{op}:{dev}");
    let raddr = req.remote_addr().map(|a| a.ip().to_string());
    // Koppeln: mit dem Schluessel der offenen Einladung
    if op == "pair" {
        let key = {
            let n = net().lock();
            match &n.invite {
                Some((_, k, until)) if Instant::now() < *until => k.clone(),
                _ => anyhow::bail!("Keine offene Einladung – am PC „Gerät verbinden“ waehlen"),
            }
        };
        let hello: w::Hello = serde_json::from_slice(&w::open(&key, &aad, body)?)?;
        let owner = net().lock().invite_owner.clone();
        // neues eigenes Handy: erst am PC wählen, was gesichert wird (Sync-Explorer öffnet sich), dann senden
        let known = w::peer(&c, &hello.device)?.is_some();
        w::add_peer(&c, &hello.device, &hello.name, "phone", &key, raddr.as_deref(), &owner)?;
        w::set_peer_app(&c, &hello.device, hello.app.as_ref())?;
        // 0.4 Server: das Handy gehoert dem Konto, das die Einladung erzeugt hat (sichert in dessen Freigabe)
        if let Some(acc) = net().lock().invite_account {
            uf_core::nas::set_phone_owner(&c, &hello.device, acc)?;
        }
        if !known && owner == "mine" {
            db::setting_set(&c, &format!("setupPending:{}", hello.device), &serde_json::json!(true))?;
            // 0.3.0: übertragen wird nur, was gewählt ist – „Alle übrigen Foto-Ordner“ ist bei neuen Kopplungen aus
            db::setting_set(&c, &format!("photosOn:{}", hello.device), &serde_json::json!(false))?;
        }
        // dasselbe Handy wieder gekoppelt: seine Ordner wieder einlesen (falls es aus Unforget entfernt war)
        uf_core::unpair::on_pair(&c, &hello.device)?;
        // Einladung ist verbraucht (der Schluessel gehoert jetzt diesem Handy)
        net().lock().invite = None;
        let _ = app.emit("sync-changed", ());
        let me = w::Hello { v: w::PROTO, device: uf_core::changes::device(&c)?, name: w::my_name(&c)?, owner: Some(owner), app: Some(app_info(app)) };
        return w::seal(&key, &format!("{op}-r:{dev}"), &serde_json::to_vec(&me)?);
    }
    let key = w::peer_key(&c, &dev)?.ok_or_else(|| anyhow::anyhow!("Unbekanntes Geraet – bitte neu verbinden"))?;
    let plain = w::open(&key, &aad, body)?;
    // 0.4 Server: das Handy gehoert einem Konto -> alle Anfragen mit dessen Rechten (gesperrt: abgelehnt)
    let _scope = uf_core::nas::enter(uf_core::nas::phone_scope(&c, &dev)?);
    w::set_seen(&c, &dev, None)?;
    // Live-Kanal (0.3): hält die Anfrage offen – ohne Datenbankverbindung; nur eigene Geräte
    if crate::live::OPS.contains(&op.as_str()) {
        let peer = w::peer(&c, &dev)?.ok_or_else(|| anyhow::anyhow!("Unbekanntes Geraet"))?;
        if peer.owner == "other" {
            anyhow::bail!("Nur fuer eigene Geraete");
        }
        drop(c);
        let reply = crate::live::handle(app, &dev, &op, &plain)?;
        return w::seal(&key, &format!("{op}-r:{dev}"), &reply);
    }
    let _work = crate::live::work(&dev);
    let reply: Vec<u8> = match op.as_str() {
        "pull" => {
            let p: w::Pull = serde_json::from_slice(&plain)?;
            // Name des Handys aktuell halten (eigener Name dafuer bleibt)
            if w::set_own_name(&c, &dev, p.name.as_deref()).is_ok() && p.name.is_some() {
                let _ = app.emit("sync-changed", ());
            }
            // wie das Handy Fotos sendet (fuer den Hinweis bei „Fehlende neu übertragen“)
            let _ = w::set_photos_when(&c, &dev, p.photos_when.as_deref());
            // Version des Handys merken (M08); hat sie sich geaendert: Oberflaeche aktualisiert den Hinweis
            if w::peer_app(&c, &dev).ok().flatten() != Some(p.app.clone()) {
                w::set_peer_app(&c, &dev, p.app.as_ref())?;
                let _ = app.emit("sync-changed", ());
            }
            // so viel vom eigenen Protokoll hat das Handy (sync::Side)
            w::set_seqs(&c, &dev, None, Some(p.since))?;
            let mut out = w::outgoing(&c, p.since, 2000)?;
            out.name = Some(w::my_name(&c)?);
            out.app = Some(app_info(app));
            // 0.4: das Handy nennt das Ziel richtig („Am Server ‚NAS‘“ statt „PC oder Server“)
            out.kind = Some(if app.host().headless() { "server" } else { "pc" }.into());
            // „Jemand anderes“: nur geteilte Alben (share.rs); upto bleibt, damit der Stand weiterlaeuft
            let peer = w::peer(&c, &dev)?.ok_or_else(|| anyhow::anyhow!("Unbekanntes Geraet"))?;
            let list: Vec<uf_core::changes::Change> = out.changes.into_iter().map(Into::into).collect();
            let mut list = uf_core::share::filter_out(&c, &peer, list)?;
            // 0.4: Handy eines Mitglieds – nur, was das Konto sehen darf
            if let Some(s) = uf_core::nas::current() {
                list = uf_core::nas::changes_out(&c, &s, &dev, list)?;
            }
            out.changes = list.into_iter().map(Into::into).collect();
            serde_json::to_vec(&out)?
        }
        "push" => {
            let ch: w::Changes = serde_json::from_slice(&plain)?;
            let list: Vec<uf_core::changes::Change> = ch.changes.into_iter().map(Into::into).collect();
            let peer = w::peer(&c, &dev)?.ok_or_else(|| anyhow::anyhow!("Unbekanntes Geraet"))?;
            let mut list = uf_core::share::filter_in(&c, &peer, list)?;
            // 0.4: Handy eines Mitglieds – Favoriten in seine eigenen, Aenderungen nur an sichtbaren Fotos
            if let Some(s) = uf_core::nas::current() {
                list = uf_core::nas::changes_in(&c, &s, &dev, list)?;
            }
            let folders = list.iter().any(|x| x.kind == "sync_rule" || x.kind == "sync_job");
            let (m, list) = state.people.merge(uf_core::nas::current().as_deref(), &uf_core::sync::Side::phone(&c, &dev, peer.pushed_seq)?, list)?;
            uf_core::share::claim(&c, &peer, &list)?;
            w::set_seqs(&c, &dev, Some(ch.upto), None)?;
            if m.taken > 0 {
                state.people.mark();
                let _ = app.emit("library-changed", ());
                // am Handy gewählt: Ansicht „Handys“ gleich nachführen
                if folders {
                    let _ = app.emit("sync-folders", ());
                }
            }
            serde_json::to_vec(&m)?
        }
        // Foto eines geteilten Albums an den Empfaenger (nur Fotos aus Alben, die mit ihm geteilt sind)
        "get" => {
            let g: w::Get = serde_json::from_slice(&plain)?;
            if !uf_core::share::may_fetch(&c, &dev, &g.hash)? {
                anyhow::bail!("Foto nicht freigegeben");
            }
            let (path, name, taken, mtime, size) = uf_core::share::file_of(&c, &g.hash)?.ok_or_else(|| anyhow::anyhow!("Datei nicht erreichbar"))?;
            let mut f = std::fs::File::open(&path)?;
            std::io::Seek::seek(&mut f, std::io::SeekFrom::Start(g.offset))?;
            let mut buf = vec![0u8; w::CHUNK];
            let mut n = 0;
            while n < buf.len() {
                let k = std::io::Read::read(&mut f, &mut buf[n..])?;
                if k == 0 {
                    break;
                }
                n += k;
            }
            let up = w::Up { hash: g.hash.clone(), name, rel_dir: String::new(), taken, mtime, total: size, offset: g.offset, shared: true };
            w::pack_up(&up, &buf[..n])?
        }
        // Online-Ortsnamen tauschen: nur mit eigenen Geraeten („Meins“), sonst leere Antwort und nichts uebernehmen
        "geo" => {
            let peer = w::peer(&c, &dev)?.ok_or_else(|| anyhow::anyhow!("Unbekanntes Geraet"))?;
            if peer.owner == "other" {
                serde_json::to_vec(&w::Geo::default())?
            } else {
                let g: w::Geo = serde_json::from_slice(&plain)?;
                if uf_core::albums::geo_merge(&c, &g.entries)? > 0 {
                    let _ = app.emit("library-changed", ());
                }
                serde_json::to_vec(&w::Geo { entries: uf_core::albums::geo_all(&c)? })?
            }
        }
        // A4.18: automatisch zugeordnete Personen fuer ein eigenes Handy (autosync.rs), mit den Rechten seines Kontos
        "auto" => {
            let peer = w::peer(&c, &dev)?.ok_or_else(|| anyhow::anyhow!("Unbekanntes Geraet"))?;
            anyhow::ensure!(peer.owner != "other", "Nur fuer eigene Geraete");
            let a: uf_core::autosync::Ask = serde_json::from_slice(&plain)?;
            // zuerst vormerken, dann nachsehen: endet der Lauf dazwischen, fehlt der Anstoß nicht
            PEOPLE_WAIT.lock().insert(dev.clone());
            let (faces, busy) = {
                let p = state.people.lock();
                (p.auto_faces(), p.busy() || !p.ready())
            };
            if !busy {
                PEOPLE_WAIT.lock().remove(&dev);
            }
            serde_json::to_vec(&uf_core::autosync::answer(&c, uf_core::nas::current().as_deref(), faces, busy, &a)?)?
        }
        // Ergebnis des Fotosendens vom Handy (ab 0.1.14.1): gesendet, ausgelassen (mit Namen fuer die Anzeige), warten
        "report" => {
            let r: w::UploadReport = serde_json::from_slice(&plain)?;
            db::setting_set(&c, &format!("syncReport:{dev}"), &serde_json::json!({ "at": db::now_ms(), "report": r }))?;
            let _ = app.emit("sync-changed", ());
            serde_json::to_vec(&json_done(true))?
        }
        // Stand der Fotoübertragung (ab 0.2.0, transfer.rs)
        "prog" => {
            let tx: crate::transfer::Tx = serde_json::from_slice(&plain)?;
            crate::transfer::received(app, &c, &dev, tx);
            // 0.3: der PC sagt dazu, ob er gerade einliest – das Handy zeigt „PC liest ein: x von y“ und meldet „Fertig“
            // erst danach (freiwilliges Feld, ein älteres Handy übergeht es)
            serde_json::to_vec(&serde_json::json!({ "done": true, "index": crate::transfer::pc_index(app) }))?
        }
        "have" => {
            let h: w::Have = serde_json::from_slice(&plain)?;
            // Einrichtung am PC noch offen bzw. „Alle übrigen Foto-Ordner“ abgewählt: keine Fotos (Fotos geteilter
            // Alben fragt „Jemand anderes“ hier nicht an, die laufen nicht über diese Sperre)
            let blocked = crate::syncfolders::photos_blocked(&c, &dev);
            let missing = if blocked { vec![] } else { w::missing(&c, &h.hashes)? };
            // 1.2.2: Ziel verloren -> das Handy pausiert und sagt es (statt bei jedem Abgleich Fehler zu sammeln)
            serde_json::to_vec(&w::Missing { missing, lost: w::target_lost(&c, &dev) })?
        }
        // 0.4 „Platz schaffen“ am Handy: welche dieser Fotos liegen hier nachweislich (Prüfsumme an der Datei) – nur
        // die darf das Handy entfernen. Nur eigene Geräte. Ein älterer PC kennt die Anfrage nicht (das Handy sagt es).
        "present" => {
            let peer = w::peer(&c, &dev)?.ok_or_else(|| anyhow::anyhow!("Unbekanntes Geraet"))?;
            anyhow::ensure!(peer.owner != "other", "Nur fuer eigene Geraete");
            let h: w::Have = serde_json::from_slice(&plain)?;
            let mut out = vec![];
            let mut why: std::collections::BTreeMap<String, usize> = Default::default();
            for x in h.hashes.iter().take(2000) {
                if w::present_path(&c, x)?.is_some() {
                    out.push(x.clone());
                } else {
                    let k = match w::here(&c, x)? {
                        w::Here::Present => "da-aber-nicht-sichtbar-oder-anders",
                        w::Here::Trash => "papierkorb",
                        w::Here::Missing => "fehlt",
                        w::Here::Unknown => "unbekannt",
                    };
                    *why.entry(k.to_string()).or_default() += 1;
                }
            }
            let why = why.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", ");
            uf_core::uflog!("platz", "present: {} gefragt, {} da, sonst {why}", h.hashes.len(), out.len());
            serde_json::to_vec(&serde_json::json!({ "present": out }))?
        }
        "up" => {
            let (up, bytes) = w::unpack_up(&plain)?;
            let folder = w::peer_folder(&c, &dev)?;
            let t = Instant::now();
            let done = w::receive(&c, &dev, &folder, &up, bytes)?;
            crate::syncfolders::pc_meter(&dev, t.elapsed(), bytes.len() as u64, done.is_some());
            if let Some(p) = &done {
                received_photo(app, &dev, p);
            }
            serde_json::to_vec(&json_done(done.is_some()))?
        }
        // Dateien (0.4): Ansicht „Dateien“ am Handy – nur eigene Geraete, Rechte des Handy-Besitzers (Scope oben)
        "fm" => {
            let peer = w::peer(&c, &dev)?.ok_or_else(|| anyhow::anyhow!("Unbekanntes Geraet"))?;
            if peer.owner == "other" {
                anyhow::bail!("Nur fuer eigene Geraete");
            }
            // 1.2.7 Protokoll: Handy als Handelnder (Konto des Besitzers, Gerätename); nur in Freigaben aufgezeichnet
            let actor = uf_core::audit::Actor {
                source: "app",
                account: uf_core::nas::phone_owner(&c, &dev)?,
                smb_user: String::new(),
                ip: raddr.clone().unwrap_or_default(),
                host: peer.name.clone(),
            };
            drop(c);
            let _a = uf_core::audit::act(Some(actor));
            crate::filenet::handle(app, &plain)?
        }
        // Sync-Explorer (0.2.0): Ordnerliste, Regeln, Auftraege – nur eigene Geraete
        op if crate::syncfolders::OPS.contains(&op) => {
            let peer = w::peer(&c, &dev)?.ok_or_else(|| anyhow::anyhow!("Unbekanntes Geraet"))?;
            if peer.owner == "other" {
                anyhow::bail!("Nur fuer eigene Geraete");
            }
            crate::syncfolders::handle(app, &dev, op, &plain)?
        }
        _ => anyhow::bail!("unbekannte Anfrage"),
    };
    // 1.2.1: Sicherungsziel verloren/wieder da -> Karte am PC nachführen
    if uf_core::synctarget::take_changed() {
        let _ = app.emit("sync-changed", ());
    }
    w::seal(&key, &format!("{op}-r:{dev}"), &reply)
}

fn json_done(done: bool) -> Value {
    serde_json::json!({ "done": done })
}

/// Neues Foto vom Handy: Zielordner gehoert zur Bibliothek (sonst aufnehmen), bald einlesen
fn received_photo(app: &AppHandle, dev: &str, p: &std::path::Path) {
    let state = app.state::<AppState>();
    if let Ok(c) = state.db.conn() {
        // Zielordner (eigene Freigabe des Besitzers bzw. Sicherungsordner, oder Ersatzordner fuer geteilte Alben)
        // gehoert zur Bibliothek
        let set = w::base_of(&c, dev).ok().flatten().map(|b| b.to_string_lossy().to_string());
        let t = set.unwrap_or_else(|| w::default_target().to_string_lossy().to_string());
        let ps = p.to_string_lossy().to_lowercase();
        let inside = library::roots(&c).map(|r| r.iter().any(|x| ps.starts_with(&x.path.to_lowercase()))).unwrap_or(true);
        if !inside {
            let _ = library::add_root(&c, &t);
        }
    }
    crate::live::got_photo(dev, p);
    // nur den Ordner des Fotos einlesen (Jahr/Monat bzw. wie am Handy)
    index_soon_in(app, p.parent());
}

/// Ordner, in die seit dem letzten Einlesen Dateien vom Handy gekommen sind (gezielt einlesen, 0.3.0)
static ARRIVED: Mutex<Option<std::collections::BTreeSet<String>>> = parking_lot::const_mutex(None);

/// gesammelt einlesen: das erste nach einer Pause schon nach 2 s (ein eben gemachtes Foto soll gleich zu sehen sein),
/// danach hoechstens alle 20 s, und nur die Ordner, in die etwas gekommen ist (nicht jedes Mal die ganze
/// Bibliothek – das kostete bei grossen Ordnern am NAS viel Zeit und liess die Statuszeile flackern). dir = Zielordner
pub(crate) fn index_soon_in(app: &AppHandle, dir: Option<&std::path::Path>) {
    /// (Auftrag laeuft schon, letztes Einlesen)
    static PLAN: Mutex<(bool, Option<Instant>)> = parking_lot::const_mutex((false, None));
    let mut l = PLAN.lock();
    if let Some(d) = dir {
        ARRIVED.lock().get_or_insert_with(Default::default).insert(d.to_string_lossy().to_string());
    }
    if !l.0 {
        l.0 = true;
        let wait = index_wait(l.1.map(|x| x.elapsed()));
        let app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(wait);
            // laeuft gerade ein anderes Einlesen: warten (hoechstens 10 Minuten), sonst ginge der Auftrag verloren
            for _ in 0..600 {
                if app.state::<AppState>().indexer.lock().is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
            // was ab jetzt kommt, gehoert zum naechsten Auftrag
            let mut l = PLAN.lock();
            *l = (false, Some(Instant::now()));
            let dirs: Vec<String> = ARRIVED.lock().take().map(|s| s.into_iter().collect()).unwrap_or_default();
            drop(l);
            crate::start_index_only(&app, if dirs.is_empty() { None } else { Some(dirs) });
        });
    }
}

/// Pause vor dem naechsten Einlesen; last = Zeit seit dem letzten
fn index_wait(last: Option<Duration>) -> Duration {
    let gap = Duration::from_secs(20);
    last.map(|x| gap.saturating_sub(x)).unwrap_or_default().max(Duration::from_secs(2))
}

/// fuer den Server (Hochladen im Browser, Umzug): diesen Ordner bald einlesen
pub fn index_folder_soon(app: &AppHandle, dir: Option<&std::path::Path>) {
    index_soon_in(app, dir);
}

pub(crate) fn index_soon(app: &AppHandle) {
    index_soon_in(app, None);
}

/// Handy: das aktuelle Ziel (zuletzt gekoppelt, syncPcId). Ein früher gekoppelter PC kann noch in der Liste stehen –
/// bisher nahm jede Stelle den ersten, nach einem Wechsel also womöglich den alten.
pub(crate) fn current_pc(c: &Connection) -> anyhow::Result<Option<w::Peer>> {
    let cur = db::setting_get(c, "syncPcId")?.and_then(|v| v.as_str().map(String::from));
    let pcs: Vec<w::Peer> = w::peers(c)?.into_iter().filter(|p| p.role == "pc").collect();
    Ok(pcs.iter().find(|p| Some(&p.device) == cur.as_ref()).or(pcs.first()).cloned())
}

// ---------- Handy: anfragen ----------
pub(crate) fn post(host: &str, op: &str, me: &str, key: &[u8], plain: &[u8], timeout: u64) -> anyhow::Result<Vec<u8>> {
    post_w(host, op, me, key, plain, timeout).map_err(|e| match e {
        w::PostErr::Connection(m) | w::PostErr::Rejected(m) => anyhow::anyhow!("{m}"),
    })
}

/// wie post, aber unterscheidet: Verbindung weg (Connection) oder der PC hat geantwortet und abgelehnt (Rejected)
/// Eine Verbindung für viele Anfragen (0.3.0): früher baute jede Anfrage – jedes Stück jeder Datei – eine neue
/// TCP-Verbindung auf; im WLAN kostet das je Anfrage Zeit (Aufbau, langsamer Start). Mehrere Sendefäden teilen sich
/// den Agent, er hält je Faden eine Verbindung offen.
fn agent() -> &'static ureq::Agent {
    static A: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    A.get_or_init(|| {
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_idle_connections(8)
            .max_idle_connections_per_host(6)
            .max_idle_age(Duration::from_secs(30))
            .build()
            .into()
    })
}

pub(crate) fn post_w(host: &str, op: &str, me: &str, key: &[u8], plain: &[u8], timeout: u64) -> Result<Vec<u8>, w::PostErr> {
    let rej = |m: String| w::PostErr::Rejected(m);
    let body = w::seal(key, &format!("{op}:{me}"), plain).map_err(|e| rej(e.to_string()))?;
    let send = || -> Result<(u16, Vec<u8>), String> {
        let mut resp = agent()
            .post(&format!("http://{host}/v1/{op}"))
            .config()
            .timeout_global(Some(Duration::from_secs(timeout)))
            .build()
            .header("x-uf-dev", me)
            .send(&body[..])
            .map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        let data = resp.body_mut().with_config().limit(64 * 1024 * 1024).read_to_vec().map_err(|e| e.to_string())?;
        Ok((status, data))
    };
    // eine gehaltene Verbindung kann inzwischen geschlossen sein (PC neu gestartet, WLAN kurz weg): einmal neu versuchen –
    // alle Anfragen lassen sich wiederholen (Stücke tragen ihren Versatz, Änderungen ihre Nummer)
    let (status, data) = send().or_else(|_| send()).map_err(|e| w::PostErr::Connection(format!("PC nicht erreichbar ({e})")))?;
    if status != 200 {
        return Err(rej(String::from_utf8_lossy(&data).to_string()));
    }
    w::open(key, &format!("{op}-r:{me}"), &data).map_err(|e| rej(e.to_string()))
}

/// Handy: mit dem Code aus dem QR koppeln
fn join(app: &AppHandle, code: &str) -> anyhow::Result<String> {
    let state = app.state::<AppState>();
    let inv = Invite::parse(code)?;
    let key = inv.key_bytes()?;
    let c = state.db.conn()?;
    let me = w::Hello { v: w::PROTO, device: uf_core::changes::device(&c)?, name: w::my_name(&c)?, owner: None, app: Some(app_info(app)) };
    let mut err = anyhow::anyhow!("PC nicht gefunden");
    for h in &inv.hosts {
        let host = format!("{h}:{}", inv.port);
        match post(&host, "pair", &me.device, &key, &serde_json::to_vec(&me)?, 8) {
            Ok(r) => {
                let pc: w::Hello = serde_json::from_slice(&r)?;
                // „Jemand anderes“ gilt in beide Richtungen: dann ist auch der PC fuer dieses Handy fremd
                let owner = pc.owner.clone().unwrap_or_else(|| "mine".into());
                w::add_peer(&c, &pc.device, &pc.name, "pc", &key, Some(&host), &owner)?;
                w::set_peer_app(&c, &pc.device, pc.app.as_ref())?;
                // Anderer PC als zuletzt: die Regeln (was gesichert wird) bleiben, aber ihre Zielpfade gehörten dem
                // alten PC – der neue legt sie in seinem eigenen Sicherungsordner an; alte Übertragungen entfallen.
                let last = db::setting_get(&c, "syncPcId")?.and_then(|v| v.as_str().map(String::from));
                if last.as_deref().is_some_and(|l| l != pc.device) {
                    let n = uf_core::syncrules::rehome(&c, &me.device)?;
                    uf_core::uflog!("abgleich", "Anderer PC: {n} Regeln auf seinen Sicherungsordner umgestellt");
                    db::setting_set(&c, "syncSetupDone", &serde_json::json!(false))?;
                }
                // was der vorige PC über die frühere Fotosicherung gesagt hat, gilt für diesen nicht
                if last.as_deref() != Some(pc.device.as_str()) {
                    db::setting_set(&c, "syncPhotosPc", &Value::Null)?;
                    db::setting_set(&c, "syncRulesPc", &Value::Null)?;
                }
                db::setting_set(&c, "syncPcId", &serde_json::json!(pc.device))?;
                return Ok(pc.name);
            }
            Err(e) => err = e,
        }
    }
    Err(err)
}

#[derive(serde::Serialize, Default)]
struct Report {
    pc: String,
    sent: usize,
    got: usize,
    photos: usize,
    photos_left: usize,
    waiting: Option<String>,
    /// Fotos geteilter Alben, die neu angekommen sind
    shared: usize,
    /// ausgelassene Fotos in diesem Lauf (fehlt, nicht lesbar, vom PC abgelehnt) und je Grund
    skipped: usize,
    skip_why: std::collections::BTreeMap<String, usize>,
    /// schon frueher ausgelassen, Datei unveraendert (nicht neu versucht)
    skipped_before: usize,
    /// Fotos aufgehoert wegen Verbindungsfehler (Rest beim naechsten Abgleich)
    stopped: Option<String>,
    /// Dateien aus Ordner-Regeln und Auftraegen (0.2.0)
    files: usize,
    /// Hinweis zu den Ordnern (z. B. „pc-old“ = PC kennt keine Ordner-Regeln, „charging“ = warten aufs Ladekabel)
    folders: Option<String>,
}

/// Ordner fuer Fotos geteilter Alben: <Bilder>/Unforget/Geteilt (am Handy im Foto-Ordner „Pictures“, der ohnehin
/// eingelesen wird; sonst wird der Ordner aufgenommen)
fn shared_base(c: &Connection) -> anyhow::Result<std::path::PathBuf> {
    let roots = library::roots(c)?;
    let pics = roots.iter().filter(|r| r.area != "documents").find(|r| r.path.trim_end_matches(['/', '\\']).to_lowercase().ends_with("pictures")).map(|r| std::path::PathBuf::from(&r.path));
    let base = pics.clone().unwrap_or_else(|| {
        if cfg!(target_os = "android") { std::path::PathBuf::from("/storage/emulated/0/Pictures") } else { dirs_pictures() }
    });
    // Ordnername in der Sprache beim ersten Anlegen; ein vorhandener bleibt (nie umbenennen)
    let un = base.join("Unforget");
    let dir = ["Geteilt", "Shared"].iter().map(|n| un.join(n)).find(|d| d.exists()).unwrap_or_else(|| un.join(if db::lang_en(c) { "Shared" } else { "Geteilt" }));
    if pics.is_none() {
        std::fs::create_dir_all(&dir)?;
        let _ = library::add_root(c, &dir.to_string_lossy());
    }
    Ok(dir)
}

fn dirs_pictures() -> std::path::PathBuf {
    std::env::var("USERPROFILE").map(|h| std::path::PathBuf::from(h).join("Pictures")).unwrap_or_else(|_| std::env::temp_dir())
}

/// Empfaenger: fehlende Fotos geteilter Alben vom PC holen (in Stuecken, Hash wird geprueft)
fn fetch_shared(c: &Connection, me: &str, key: &[u8], host: &str, from: &str) -> anyhow::Result<usize> {
    let want = uf_core::share::wanted(c, from)?;
    if want.is_empty() {
        return Ok(0);
    }
    let base = shared_base(c)?;
    let mut n = 0;
    for (hash, title) in want {
        let dir = base.join({
            let t = w::safe_name(&title);
            if t.is_empty() { "Album".to_string() } else { t }
        });
        let mut off = 0u64;
        loop {
            let r = post(host, "get", me, key, &serde_json::to_vec(&w::Get { hash: hash.clone(), offset: off })?, 120)?;
            let (up, bytes) = w::unpack_up(&r)?;
            let len = bytes.len() as u64;
            // 1.2 (Abnahme P6): ein Foto, das hier nicht abgelegt werden kann (Rechte, Prüfung), hält nicht den ganzen
            // Abgleich an – auslassen, im Protokoll vermerken, beim nächsten Abgleich neu versuchen
            let got = match w::receive_into(&dir, &up, bytes) {
                Ok(g) => g,
                Err(e) => {
                    uf_core::uflog!("abgleich", "Geteiltes Foto ausgelassen: {e}");
                    break;
                }
            };
            if let Some(p) = got {
                // 1.2: Herkunft nach Kennung merken – Trennen nimmt nur die Fotos dieses Geräts mit
                uf_core::unpair::shared_note(c, from, &hash, &p)?;
                n += 1;
                break;
            }
            if len == 0 {
                anyhow::bail!("Foto unvollstaendig");
            }
            off += len;
        }
    }
    Ok(n)
}

/// Handys, die nach automatischen Zuordnungen gefragt haben, während hier noch sortiert wurde
static PEOPLE_WAIT: std::sync::LazyLock<Mutex<std::collections::HashSet<String>>> = std::sync::LazyLock::new(Default::default);

/// PC/Server: fertig sortiert – wartende Handys gleich wieder abgleichen lassen (A4.18)
pub fn people_ready() {
    let list = std::mem::take(&mut *PEOPLE_WAIT.lock());
    for dev in list {
        crate::live::nudge(&dev);
    }
}

/// Änderungen austauschen läuft nie zweimal gleichzeitig (Abgleich und „schnell austauschen“ teilen sich die Stände)
static EXCHANGE: Mutex<()> = parking_lot::const_mutex(());

/// Handy: nur Änderungen hin und her (Regeln, Namen, Alben …) – ohne Dateien. Geht auch, während ein Abgleich gerade
/// Dateien überträgt: so kommt eine am PC geänderte Regel in Sekunden ans Handy und umgekehrt (Live-Kanal, App wieder
/// vorne, „Jetzt abgleichen“ während eines laufenden Abgleichs). Läuft höchstens einmal gleichzeitig.
pub fn exchange_soon(app: &AppHandle) {
    static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !cfg!(mobile) && std::env::var("UNFORGET_LIVE").is_err() || RUNNING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let r = (|| -> anyhow::Result<(usize, usize)> {
            let state = app.state::<AppState>();
            let c = state.db.conn()?;
            let me = uf_core::changes::device(&c)?;
            let Some(pc) = current_pc(&c)? else { return Ok((0, 0)) };
            let key = w::peer_key(&c, &pc.device)?.unwrap_or_default();
            let Some(host) = pc.addr.clone() else { return Ok((0, 0)) };
            exchange(&app, &c, &me, &key, &host, &pc.device)
        })();
        if let Err(e) = r {
            uf_core::uflog!("abgleich", "Austausch ausgelassen: {e}");
        }
        RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
    });
}

/// Änderungen hin und her; liefert die Zahl der übernommenen. Meldet der Oberfläche sofort, wenn Regeln oder
/// Übertragungen dabei waren (nicht erst nach den Dateien).
fn exchange(app: &AppHandle, c: &Connection, me: &str, key: &[u8], host: &str, pc_dev: &str) -> anyhow::Result<(usize, usize)> {
    let _g = EXCHANGE.lock();
    let state = app.state::<AppState>();
    // Stände frisch lesen (ein paralleler Austausch kann sie schon weitergezählt haben)
    let pc = w::peer(c, pc_dev)?.ok_or_else(|| anyhow::anyhow!("Noch nicht mit einem PC verbunden"))?;
    let (mut sent, mut got) = (0, 0);
    let mut folders = false;
    // 1. eigene Aenderungen schicken
    let mut since = pc.pushed_seq;
    loop {
        let mut out = w::outgoing(c, since, 1000)?;
        if out.changes.is_empty() {
            break;
        }
        // PC von jemand anderem: nur Hinzufuegungen zu dessen geteilten Alben (share.rs)
        let list: Vec<uf_core::changes::Change> = out.changes.into_iter().map(Into::into).collect();
        out.changes = uf_core::share::filter_out(c, &pc, list)?.into_iter().map(Into::into).collect();
        sent += out.changes.len();
        let upto = out.upto;
        post(host, "push", me, key, &serde_json::to_vec(&out)?, 30)?;
        w::set_seqs(c, &pc.device, None, Some(upto))?;
        since = upto;
    }
    // 2. Aenderungen des PCs holen
    // seit dem Schicken hier Geaendertes kennt der PC noch nicht
    let pushed = since;
    let side = uf_core::sync::Side::hub(c, since)?;
    let mut since = pc.pulled_seq;
    loop {
        let s = db::settings_all(c).unwrap_or_default();
        let photos_when = if s.get("syncPhotos").and_then(|v| v.as_bool()) == Some(false) {
            "off"
        } else if !charging_only(&s) {
            "always"
        } else {
            "charging"
        };
        let r = post(host, "pull", me, key, &serde_json::to_vec(&w::Pull { since, name: Some(w::my_name(c)?), photos_when: Some(photos_when.into()), app: Some(app_info(app)) })?, 30)?;
        let ch: w::Changes = serde_json::from_slice(&r)?;
        w::set_own_name(c, &pc.device, ch.name.as_deref())?;
        // Version des PCs merken (M08)
        if w::peer_app(c, &pc.device).ok().flatten() != Some(ch.app.clone()) {
            w::set_peer_app(c, &pc.device, ch.app.as_ref())?;
            let _ = app.emit("sync-changed", ());
        }
        if let Some(k) = &ch.kind {
            db::setting_set(c, "syncPcKind", &Value::from(k.as_str()))?;
        }
        if ch.changes.is_empty() && ch.upto <= since {
            break;
        }
        let list: Vec<uf_core::changes::Change> = ch.changes.into_iter().map(Into::into).collect();
        let list = uf_core::share::filter_in(c, &pc, list)?;
        folders |= list.iter().any(|x| x.kind == "sync_rule" || x.kind == "sync_job");
        side.refresh(c)?;
        let m = uf_core::sync::merge_from(&mut state.db.conn()?, &list, &side)?;
        uf_core::share::claim(c, &pc, &list)?;
        got += m.taken;
        w::set_seqs(c, &pc.device, Some(ch.upto), None)?;
        since = ch.upto;
    }
    w::set_seen(c, &pc.device, Some(host))?;
    if sent + got > 0 {
        uf_core::uflog!("abgleich", "Austausch: gesendet {sent}, erhalten {got}{}", if folders { " (Ordner)" } else { "" });
    }
    if folders {
        let _ = app.emit("sync-folders", ());
    }
    if got > 0 {
        let _ = app.emit("sync-changed", ());
    }
    // 3. A4.18: automatisch zugeordnete Personen (nur am Handy, es erkennt Gesichter nicht selbst). Ein älterer PC kennt
    // die Anfrage nicht: nur ins Protokoll, der Abgleich geht weiter.
    let mut auto = false;
    if pc.owner != "other" && (cfg!(mobile) || std::env::var("UNFORGET_LIVE").is_ok()) {
        let ask = |a: &uf_core::autosync::Ask| -> anyhow::Result<uf_core::autosync::Reply> { Ok(serde_json::from_slice(&post(host, "auto", me, key, &serde_json::to_vec(a)?, 60)?)?) };
        // auto gilt auch bei einem Abbruch mittendrin: das Uebernommene gleich zeigen
        if let Err(e) = uf_core::autosync::fetch(&mut state.db.conn()?, pushed, &mut auto, ask) {
            uf_core::uflog!("abgleich", "Automatisch zugeordnete Personen ausgelassen: {e}");
        }
    }
    if got > 0 || auto {
        state.people.mark();
        let _ = app.emit("library-changed", ());
    }
    Ok((sent, got))
}

/// Handy: einmal abgleichen (Aenderungen hin und her, dann Fotos)
fn run(app: &AppHandle) -> anyhow::Result<Report> {
    // Bitten des PCs bis hierher beantwortet dieser Lauf (die Fotos werden erst danach zusammengestellt)
    let ask = crate::transfer::ask_now();
    let state = app.state::<AppState>();
    let c = state.db.conn()?;
    let me = uf_core::changes::device(&c)?;
    let pc = current_pc(&c)?.ok_or_else(|| anyhow::anyhow!("Noch nicht mit einem PC verbunden"))?;
    let key = w::peer_key(&c, &pc.device)?.unwrap_or_default();
    let host = pc.addr.clone().ok_or_else(|| anyhow::anyhow!("Adresse des PCs unbekannt"))?;
    let mut rep = Report { pc: pc.name.clone(), ..Default::default() };
    // 1.+2. Änderungen hin und her (die Anzahl gesendeter zählt der Bericht nicht mehr einzeln)
    (rep.sent, rep.got) = exchange(app, &c, &me, &key, &host, &pc.device)?;
    // 2a. Online-Ortsnamen mit dem eigenen PC tauschen (Handy ohne Internet bekommt die Namen des PCs).
    // Ein PC vor 0.1.12 kennt „geo“ nicht: Fehler nur ins Protokoll, der Abgleich geht weiter.
    if pc.owner != "other" {
        let mine = w::Geo { entries: uf_core::albums::geo_all(&c)? };
        match post(&host, "geo", &me, &key, &serde_json::to_vec(&mine)?, 30).and_then(|r| Ok(serde_json::from_slice::<w::Geo>(&r)?)) {
            Ok(g) => {
                if uf_core::albums::geo_merge(&c, &g.entries)? > 0 {
                    let _ = app.emit("library-changed", ());
                }
            }
            Err(e) => uf_core::uflog!("abgleich", "Ortsnamen ausgelassen: {e}"),
        }
    }
    // Ab hier werden Dateien übertragen: EIN Stand für Ordner und Fotos zusammen (transfer.rs) – am Handy und am PC
    // überall derselbe, auch während die Ordner laufen (vorher zeigte der PC dann den alten Foto-Stand)
    crate::bg::clear_stop();
    crate::transfer::start(&c, ask);
    let tx_post = (host.as_str(), me.as_str(), key.as_slice());
    // „Nur im WLAN“: über mobile Daten keine Dateien (Änderungen oben sind klein und dürfen)
    if !crate::bg::network_ok(&c) {
        uf_core::uflog!("abgleich", "Nur im WLAN: gerade mobile Daten – Dateien warten");
        crate::transfer::end(app, &c, crate::transfer::open_now(), Some("nowifi"), tx_post);
        rep.waiting = Some("nowifi".into());
        return Ok(rep);
    }
    // 1.2.2: Sicherungsziel am PC/Server nicht gefunden (Laufwerk ab, Ordner nach Umzug weg) -> Dateien pausieren,
    // statt bei jedem Abgleich Fehler zu sammeln. Ein älterer PC kennt das Feld nicht (dann wie bisher).
    if pc.owner != "other" {
        let probe = post(&host, "have", &me, &key, &serde_json::to_vec(&w::Have { hashes: vec![] })?, 30).ok().and_then(|r| serde_json::from_slice::<w::Missing>(&r).ok());
        if probe.is_some_and(|m| m.lost) {
            uf_core::uflog!("abgleich", "Sicherungsziel am PC/Server nicht gefunden – Dateien pausiert");
            crate::transfer::end(app, &c, crate::transfer::open_now(), Some("target"), tx_post);
            rep.waiting = Some("target".into());
            return Ok(rep);
        }
    }
    let res = (|| -> anyhow::Result<(u64, Option<&'static str>)> {
        let (mut open, mut reason) = (0u64, None);
        // 2b. Ordner (0.2.0): Ordnerliste melden, Regeln „laufend sichern“, Einmal-Auftraege in beide Richtungen.
        // Ein PC vor 0.2.0 kennt das nicht: Hinweis in der Liste, Fotos gehen weiter wie bisher.
        if pc.owner != "other" {
            // merken, zu welchem PC die Regeln gehören (join: bei einem anderen PC werden ihre Zielpfade neu aufgelöst)
            if db::setting_get(&c, "syncPcId")?.and_then(|v| v.as_str().map(String::from)).as_deref() != Some(pc.device.as_str()) {
                db::setting_set(&c, "syncPcId", &serde_json::json!(pc.device))?;
            }
            let (files, note, left) = crate::syncfolders::phone_step(app, &c, &me, &key, &host)?;
            rep.files = files;
            if left > 0 {
                open += left;
                reason = Some("charging");
            }
            rep.folders = note;
        }
        // 2c. Fotos geteilter Alben holen (PC von jemand anderem): als Kopie nach „Unforget/Geteilt/<Album>“
        if pc.owner == "other" {
            let n = fetch_shared(&c, &me, &key, &host, &pc.device)?;
            rep.shared = n;
            if n > 0 {
                start_index(app);
            }
        }
        // 3. Fotos zum PC
        let (po, pr) = photos(app, &c, &me, &key, &host, &pc, &mut rep)?;
        open += po;
        // ein Verbindungsabbruch wiegt schwerer als „wartet aufs Ladekabel“
        reason = match (pr, reason) {
            (Some(p), _) if p != "charging" => Some(p),
            (p, r) => r.or(p),
        };
        Ok((open, reason))
    })();
    // angehalten (Benachrichtigung „Anhalten“, Zeitlimit von Android): offen ist, was dieser Lauf noch vorhatte
    let halted = crate::bg::take_stop();
    match &res {
        Ok((open, _)) if halted.is_some() => crate::transfer::end(app, &c, crate::transfer::open_now().max(*open), halted, tx_post),
        Ok((open, reason)) => crate::transfer::end(app, &c, *open, *reason, tx_post),
        Err(e) => {
            let why = if e.to_string().starts_with("PC nicht erreichbar") { crate::transfer::conn_reason() } else { "error" };
            crate::transfer::end(app, &c, crate::transfer::open_now(), Some(why), tx_post);
        }
    }
    res?;
    if let Some(m) = &rep.stopped {
        anyhow::bail!("{m}");
    }
    Ok(rep)
}

/// Handy: Bildschirm an lassen (FLAG_KEEP_SCREEN_ON, nur solange Unforget im Vordergrund ist) bzw. wieder normal
pub(crate) fn keep_screen(on: bool) {
    #[cfg(target_os = "android")]
    {
        if let Some(h) = crate::MEDIA.get() {
            let _ = h.run_mobile_plugin::<serde_json::Value>("keepScreenOn", serde_json::json!({ "on": on }));
        }
    }
    let _ = on;
}

/// „Nur beim Laden“ (Sichern): Einstellung syncPhotosAlways = false. Seit 0.3.0 Standard aus – wie andere
/// Foto-Sicherungen geht es auch ohne Kabel (abschaltbar unter Sichern → Wann)
pub(crate) fn charging_only(s: &serde_json::Map<String, Value>) -> bool {
    s.get("syncPhotosAlways").and_then(|v| v.as_bool()) == Some(false)
}

/// Laedt das Handy gerade? (Android: BatteryManager ueber das Plugin; sonst „ja“)
pub(crate) fn charging() -> bool {
    #[cfg(target_os = "android")]
    {
        #[derive(serde::Deserialize)]
        struct P {
            charging: bool,
        }
        if let Some(h) = crate::MEDIA.get() {
            return h.run_mobile_plugin::<P>("power", ()).map(|p| p.charging).unwrap_or(false);
        }
    }
    true
}

/// Fotos zum PC. Liefert (noch offen, Grund) für den gemeinsamen Stand des Abgleichs (transfer::end in run)
fn photos(app: &AppHandle, c: &Connection, me: &str, key: &[u8], host: &str, pc: &w::Peer, rep: &mut Report) -> anyhow::Result<(u64, Option<&'static str>)> {
    let s = db::settings_all(c).unwrap_or_default();
    // Fotos, die hier zu einem geteilten Album des PCs hinzugefuegt wurden: gehen immer zum Ersteller
    // (auch ohne eingestellte Sicherung, ohne gewaehlten Ordner und ohne Ladekabel)
    let for_creator = if pc.owner == "other" { uf_core::share::to_creator(c, &pc.device)? } else { Default::default() };
    let backup = s.get("syncPhotos").and_then(|v| v.as_bool()) != Some(false);
    if !backup && for_creator.is_empty() {
        return Ok((0, None));
    }
    // Ordner, die gesichert werden (leer = alle Foto-Ordner); jeweils als Anfang des Pfads
    let folders: Vec<String> = s.get("syncFolders").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    let mut q = c.prepare(
        "SELECT a.hash, MIN(f.rel_path), r.path, a.size, a.taken_at, COALESCE(a.mtime,0), a.name FROM asset a JOIN file f ON f.asset_id=a.id JOIN root r ON r.id=f.root_id
         WHERE a.area='photos' AND r.area IN ('photos','mixed') GROUP BY a.hash ORDER BY a.taken_at DESC",
    )?;
    let all: Vec<(String, String, String, u64, i64, i64, String)> = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get::<_, Option<String>>(6)?.unwrap_or_default())))?
        .collect::<Result<_, _>>()?;
    let full = |root: &str, rel: &str| format!("{}/{}", root.trim_end_matches('/'), rel);
    // Ordner mit eigener Regel („laufend sichern“, 0.2.0) gehen ueber die Regel, nicht noch einmal als Foto
    // dazu jede ausgeschaltete Regel: „Aus“ im Sync-Explorer = Ausnahme, der Ordner gehoert nicht zu „Alle uebrigen“
    let ruled: Vec<String> = if pc.owner == "other" { vec![] } else { uf_core::syncrules::list(c, Some(me))?.into_iter().map(|r| r.phone).collect() };
    let in_rule = |p: &str| ruled.iter().any(|r| uf_core::syncrules::overlaps(r, p) && p.len() >= r.len());
    // neue Ordner, die noch nicht gefragt wurden („anzeigen? sichern?“), gehen nicht still mit (0.3.0)
    let known = uf_core::phonedirs::known(c)?;
    let undecided = |p: &str| pc.owner != "other" && uf_core::phonedirs::undecided(&known, p);
    let chosen: Vec<_> = all
        .into_iter()
        .filter(|x| for_creator.contains(&x.0) || (backup && (folders.is_empty() || folders.iter().any(|f| full(&x.2, &x.1).starts_with(f.as_str()))) && !in_rule(&full(&x.2, &x.1)) && !undecided(&full(&x.2, &x.1))))
        .collect();
    // was fehlt am PC? (in Bloecken)
    let mut missing = std::collections::HashSet::new();
    for part in chosen.chunks(2000) {
        let h = w::Have { hashes: part.iter().map(|x| x.0.clone()).collect() };
        let r = post(host, "have", me, key, &serde_json::to_vec(&h)?, 60)?;
        let m: w::Missing = serde_json::from_slice(&r)?;
        missing.extend(m.missing);
    }
    let n_chosen = chosen.len();
    let mut todo: Vec<w::PhotoItem> = chosen
        .into_iter()
        .filter(|x| missing.contains(&x.0))
        .map(|(hash, rel, root, size, taken, mtime, name)| {
            let rel_dir = std::path::Path::new(&rel).parent().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
            let rel_dir = format!("{}/{}", std::path::Path::new(&root).file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default(), rel_dir);
            let shared = for_creator.contains(&hash);
            w::PhotoItem { path: std::path::PathBuf::from(full(&root, &rel)), hash, name, rel_dir, taken, mtime, size, shared }
        })
        .collect();
    // frueher ausgelassene Fotos (fehlt, nicht lesbar, abgelehnt) nicht bei jedem Abgleich neu versuchen – erst wenn
    // sich die Datei geaendert hat (bzw. „abgelehnt“ nach einem Tag)
    let mut skips: Vec<w::Skip> = s.get("syncSkipped").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    let now = db::now_ms();
    let n_missing = todo.len();
    let gone = prune_skips(&mut skips, &missing);
    todo.retain(|it| !skips.iter().any(|sk| sk.hash == it.hash && w::still_skipped(sk, it, now)));
    rep.skipped_before = n_missing - todo.len();
    // Fotos fuer geteilte Alben zuerst
    todo.sort_by_key(|x| !x.shared);
    rep.photos_left = todo.len();
    let always = !charging_only(&s);
    let plugged = always || charging();
    uf_core::uflog!(
        "abgleich",
        "Fotos: {n_chosen} gewaehlt ({}), fehlen laut PC {n_missing}, davon frueher ausgelassen {}, Ladekabel {}, ohne Kabel senden {}",
        if folders.is_empty() { "alle Foto-Ordner".to_string() } else { format!("{} Ordner", folders.len()) },
        rep.skipped_before,
        if charging() { "ja" } else { "nein" },
        if always { "ja" } else { "nein" }
    );
    let tx_post = (host, me, key);
    if todo.is_empty() {
        // Ausgelassene sind inzwischen geloescht oder am PC: der PC soll sie nicht weiter melden
        if gone {
            report(c, me, key, host, &skips, Default::default())?;
        }
        return Ok((0, None));
    }
    if !plugged {
        // ohne Ladekabel nur die (wenigen) Fotos fuer geteilte Alben
        let before = todo.len();
        todo.retain(|x| x.shared);
        rep.waiting = Some("charging".into());
        if todo.is_empty() {
            uf_core::uflog!("abgleich", "Fotos: {before} warten aufs Ladekabel");
            return Ok((before as u64, Some("charging")));
        }
    }
    let total = todo.len();
    let _ = app.emit("sync-progress", (0, total));
    // durchgehender Stand ueber alle Laeufe (transfer.rs): offen = alles, was noch zum PC muss
    let open_all = (n_missing - rep.skipped_before) as u64;
    crate::transfer::plan(app, c, open_all, tx_post);
    // angehalten (Benachrichtigung, Zeitlimit): nicht weiter
    let mut go = |_: usize, it: &w::PhotoItem| !crate::bg::stopped() && (always || it.shared || charging());
    let mut send = |up: &w::Up, bytes: &[u8]| -> Result<(), w::PostErr> {
        let body = w::pack_up(up, bytes).map_err(|e| w::PostErr::Rejected(e.to_string()))?;
        let t = Instant::now();
        let r = post_w(host, "up", me, key, &body, 120).map(|_| ());
        crate::transfer::meter_net(t.elapsed(), bytes.len() as u64);
        if r.is_ok() && up.offset + bytes.len() as u64 >= up.total {
            crate::transfer::meter_file();
        }
        // große Videos: Lebenszeichen zwischen den Stücken
        crate::transfer::alive(app, tx_post);
        r
    };
    let mut prog = |i: usize, n: usize| {
        let _ = app.emit("sync-progress", (i, n));
        crate::transfer::tick(app, i as u64, tx_post);
    };
    // Bildschirm an lassen, solange gesendet wird (nur wenn Unforget vorne ist; geht er aus, haelt Android die App an)
    keep_screen(true);
    let up = w::upload_photos(&todo, &mut go, &mut send, &mut prog);
    keep_screen(false);
    let _ = app.emit("sync-progress", Value::Null);
    let (photo_open, photo_reason) = {
        let done = (up.sent + up.skipped.len()) as u64;
        // Ausgelassene zählen als erledigt (der gemeinsame Stand soll bei 0 offen enden)
        crate::transfer::tick(app, done, tx_post);
        let open = open_all.saturating_sub(done);
        let reason = if up.stopped.is_some() { Some(crate::transfer::conn_reason()) } else if up.waiting > 0 || (!plugged && open > 0) { Some("charging") } else { None };
        (if reason.is_some() { open } else { 0 }, reason)
    };
    rep.photos = up.sent;
    rep.photos_left = up.left + if plugged { 0 } else { n_missing - rep.skipped_before - total };
    if up.waiting > 0 {
        rep.waiting = Some("charging".into());
    }
    rep.stopped = up.stopped.clone();
    rep.skipped = up.skipped.len();
    for sk in &up.skipped {
        *rep.skip_why.entry(sk.reason.clone()).or_default() += 1;
    }
    // Protokoll: ohne Dateinamen (nur Art und Grund); die Namen stehen in der App
    for sk in up.skipped.iter().take(20) {
        let ext = sk.name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
        uf_core::uflog!("abgleich", "Foto ausgelassen ({ext}): {} {}", sk.reason, sk.detail);
    }
    uf_core::uflog!(
        "abgleich",
        "Fotos gesendet {}, ausgelassen {} {:?}, warten aufs Ladekabel {}, offen {}{}",
        up.sent,
        up.skipped.len(),
        rep.skip_why,
        up.waiting,
        rep.photos_left,
        up.stopped.as_ref().map(|m| format!(", Abbruch: {m}")).unwrap_or_default()
    );
    // Gedaechtnis der Ausgelassenen: erneut versuchte raus (gesendet oder gleich wieder dabei), neue dazu
    let sent: std::collections::HashSet<&str> = todo.iter().take(up.sent + up.skipped.len()).map(|t| t.hash.as_str()).collect();
    skips.retain(|sk| !sent.contains(sk.hash.as_str()) && !up.skipped.iter().any(|n| n.hash == sk.hash));
    skips.extend(up.skipped.iter().cloned());
    skips.truncate(2000);
    report(c, me, key, host, &skips, up)?;
    // Abbruch (Verbindung): run meldet erst den Stand, dann den Fehler
    Ok((photo_open, photo_reason))
}

/// Ausgelassene, die nicht mehr fehlen (am Handy geloescht, abgewaehlt oder inzwischen am PC), vergessen
fn prune_skips(skips: &mut Vec<w::Skip>, missing: &std::collections::HashSet<String>) -> bool {
    let n = skips.len();
    skips.retain(|sk| missing.contains(&sk.hash));
    skips.len() != n
}

/// Ausgelassene merken und dem PC berichten – immer alle, die noch fehlen, nicht nur die dieses Laufs (sonst hiesse es
/// dort nach dem naechsten gesendeten Foto „Alles aktuell“). Ein PC vor 0.1.14.1 kennt die Anfrage nicht -> nur Protokoll
fn report(c: &Connection, me: &str, key: &[u8], host: &str, skips: &[w::Skip], mut up: w::UploadReport) -> anyhow::Result<()> {
    up.skipped = skips.iter().take(100).cloned().collect();
    if let Err(e) = post(host, "report", me, key, &serde_json::to_vec(&up)?, 30) {
        uf_core::uflog!("abgleich", "Bericht an den PC ausgelassen: {e}");
        if up.sent == 0 && e.to_string().starts_with("PC nicht erreichbar") {
            // nicht angekommen: beim naechsten Abgleich noch einmal
            return Ok(());
        }
    }
    let _ = db::setting_set(c, "syncSkipped", &serde_json::to_value(skips).unwrap_or_default());
    Ok(())
}

// ---------- Befehle ----------
#[uf_cmd::command]
pub async fn sync_state(state: State<'_, AppState>) -> R<Value> {
    let c = state.db.conn().map_err(err)?;
    let n = net().lock();
    // 0.4 Server, Mitglied: nur eigene Handys und die eigene Einladung
    let member = uf_core::nas::current().filter(|s| !s.admin);
    let invite = n.invite.as_ref().filter(|x| Instant::now() < x.2).filter(|_| member.as_ref().is_none_or(|s| n.invite_account == Some(s.account))).map(|(i, _, until)| {
        let text = i.to_text();
        serde_json::json!({ "text": text, "svg": qr_svg(&text), "minutes": until.saturating_duration_since(Instant::now()).as_secs() / 60 + 1, "hosts": i.hosts })
    });
    let mut peers = w::peers(&c).map_err(err)?;
    if let Some(s) = &member {
        let mine = uf_core::nas::phones_of(&c, s.account).map_err(err)?;
        peers.retain(|p| mine.contains(&p.device));
    }
    // PC: letzter Bericht je Handy (Fotos gesendet/ausgelassen/warten), Handy: eigene ausgelassene Fotos
    let reports: serde_json::Map<String, Value> = peers.iter().filter_map(|p| db::setting_get(&c, &format!("syncReport:{}", p.device)).ok().flatten().map(|v| (p.device.clone(), v))).collect();
    let skipped = db::setting_get(&c, "syncSkipped").ok().flatten().unwrap_or(Value::Array(vec![]));
    Ok(serde_json::json!({
        "reports": reports,
        "skipped": skipped,
        "me": { "id": uf_core::changes::device(&c).map_err(err)?, "name": w::my_name(&c).map_err(err)? },
        // Handy: der PC/Server, mit dem es gerade abgleicht (nach einem Wechsel stehen ältere noch in peers)
        "pc": db::setting_get(&c, "syncPcId").ok().flatten(),
        "peers": peers,
        "invite": invite,
        "listening": n.listening,
        "busy": n.busy,
        "last": n.last,
    }))
}

fn qr_svg(text: &str) -> String {
    qrcode::QrCode::new(text.as_bytes())
        .map(|q| q.render::<qrcode::render::svg::Color>().min_dimensions(220, 220).quiet_zone(true).build())
        .unwrap_or_default()
}

/// PC: Einladung (QR-Code) erzeugen und Anfragen annehmen
#[uf_cmd::command]
pub async fn sync_invite(app: AppHandle, state: State<'_, AppState>, owner: Option<String>) -> R<()> {
    // 0.4 Server: Mitglieder koppeln nur eigene Handys; das Konto wird Besitzer
    let scope = uf_core::nas::current();
    {
        let mut n = net().lock();
        n.invite_owner = if owner.as_deref() == Some("other") && scope.as_ref().is_none_or(|s| s.admin) { "other".into() } else { "mine".into() };
        n.invite_account = scope.as_ref().map(|s| s.account);
    }
    let c = state.db.conn().map_err(err)?;
    let key = w::new_key();
    let port = bind_addr().rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(w::PORT);
    // zum Testen ohne Freigabe in der Firewall: UNFORGET_SYNC_HOSTS=127.0.0.1 (zusammen mit UNFORGET_SYNC_BIND)
    let hosts = std::env::var("UNFORGET_SYNC_HOSTS").map(|h| h.split(',').map(String::from).collect()).unwrap_or_else(|_| local_ips());
    let inv = Invite { v: w::PROTO, hosts, port, key: w::b64(&key), id: uf_core::changes::device(&c).map_err(err)?, name: w::my_name(&c).map_err(err)? };
    if inv.hosts.is_empty() {
        return Err("Dieser PC ist mit keinem Netzwerk verbunden".into());
    }
    net().lock().invite = Some((inv, key.to_vec(), Instant::now() + Duration::from_secs(INVITE_MINUTES * 60)));
    start_server(&app);
    Ok(())
}

/// Wessen Geraet: mine | other (bestimmt, was abgeglichen wird – share.rs)
#[uf_cmd::command]
pub async fn sync_owner(app: AppHandle, state: State<'_, AppState>, device: String, owner: String) -> R<()> {
    let c = state.db.conn().map_err(err)?;
    w::set_owner(&c, &device, &owner).map_err(err)?;
    // schon gesicherte Fotos: sichtbar (meins) oder nur im Geraete-Album (jemand anderes)
    uf_core::share::refresh_area(&c).map_err(err)?;
    state.people.mark();
    let _ = app.emit("sync-changed", ());
    let _ = app.emit("library-changed", ());
    Ok(())
}

/// Gekoppeltes Geraet hier umbenennen (nur lokal; der Fotoordner bleibt)
#[uf_cmd::command]
pub async fn sync_rename(app: AppHandle, state: State<'_, AppState>, device: String, name: String) -> R<()> {
    w::set_alias(&state.db.conn().map_err(err)?, &device, &name).map_err(err)?;
    let _ = app.emit("sync-changed", ());
    Ok(())
}

#[uf_cmd::command]
pub async fn sync_invite_stop() -> R<()> {
    net().lock().invite = None;
    Ok(())
}

/// Handy: mit dem gescannten oder eingetippten Code koppeln, gleich danach abgleichen
#[uf_cmd::command]
pub async fn sync_join(app: AppHandle, code: String) -> R<String> {
    let a = app.clone();
    let name = crate::async_runtime::spawn_blocking(move || join(&a, &code)).await.map_err(err)?.map_err(err)?;
    let _ = app.emit("sync-changed", ());
    // automatischer Abgleich gleich ab jetzt, nicht erst nach dem naechsten Start
    phone_loop(&app);
    crate::live::phone_loop(&app);
    crate::bg::schedule(&app);
    Ok(name)
}

/// Handy: jetzt abgleichen
#[uf_cmd::command]
pub async fn sync_now(app: AppHandle) -> R<Value> {
    {
        let mut n = net().lock();
        if n.busy {
            // läuft schon (z. B. lange Übertragung): Änderungen trotzdem gleich austauschen
            drop(n);
            exchange_soon(&app);
            return Err("Abgleich laeuft schon".into());
        }
        n.busy = true;
    }
    let a = app.clone();
    let r = crate::async_runtime::spawn_blocking(move || {
        // Handy: das eben gemachte Foto gleich mitnehmen; dieser Lauf erledigt, was bis hier geweckt hat
        crate::quick::settle(&a);
        WAKE.store(false, std::sync::atomic::Ordering::SeqCst);
        run(&a)
    })
    .await
    .map_err(err)?;
    // Protokoll: nur Zahlen (kein Geraetename)
    match &r {
        Ok(rep) => uf_core::uflog!("abgleich", "fertig: gesendet {}, erhalten {}, Fotos {} (offen {}), geteilt {}{}", rep.sent, rep.got, rep.photos, rep.photos_left, rep.shared, if rep.waiting.is_some() { ", wartet" } else { "" }),
        Err(e) => uf_core::uflog!("abgleich", "Fehler: {e}"),
    }
    let v = match r {
        Ok(rep) => serde_json::json!({ "ok": true, "at": db::now_ms(), "report": rep }),
        Err(e) => serde_json::json!({ "ok": false, "at": db::now_ms(), "error": e.to_string() }),
    };
    {
        let mut n = net().lock();
        n.busy = false;
        n.last = Some(v.clone());
    }
    let _ = app.emit("sync-changed", ());
    Ok(v)
}

/// PC: „Jetzt prüfen“ – was fehlt am PC und kommt beim naechsten Abgleich wieder (Regel wie missing()), was liegt an
/// anderer Stelle, im Papierkorb oder in einem nicht erreichbaren Ordner. Dazu je eigenem Handy, wie es Fotos sendet.
#[uf_cmd::command]
pub async fn sync_check(state: State<'_, AppState>) -> R<Value> {
    let c = state.db.conn().map_err(err)?;
    let ck = crate::async_runtime::spawn_blocking({
        let db = state.db.clone();
        move || -> anyhow::Result<w::Check> { w::check_photos(&db.conn()?) }
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    let phones: Vec<Value> = w::peers(&c)
        .map_err(err)?
        .into_iter()
        .filter(|p| p.role == "phone" && p.owner == "mine")
        .map(|p| serde_json::json!({ "name": p.name, "photosWhen": w::photos_when(&c, &p.device).ok().flatten() }))
        .collect();
    uf_core::uflog!("abgleich", "Pruefen: fehlen {}, anderswo {}, Papierkorb {}, nicht erreichbar {}", ck.missing, ck.elsewhere, ck.trash, ck.unknown);
    Ok(serde_json::json!({ "missing": ck.missing, "bytes": ck.bytes, "elsewhere": ck.elsewhere, "trash": ck.trash, "unknown": ck.unknown, "phones": phones }))
}

#[uf_cmd::command]
pub async fn sync_remove(app: AppHandle, state: State<'_, AppState>, device: String, drop_shared: Option<bool>) -> R<()> {
    let mut c = state.db.conn().map_err(err)?;
    // Handy: von diesem PC geteilte Fotos (Pictures/Unforget/Geteilt) auf Wunsch in den Papierkorb von Unforget –
    // 1.2: nur die nach Kennung zugeordneten, nie die anderer Geräte oder vor 1.2 empfangene
    if drop_shared == Some(true) {
        let dir = shared_base(&c).map_err(err)?;
        let sp = uf_core::unpair::shared_split(&c, &dir, &device).map_err(err)?;
        let ids = uf_core::unpair::ids_of_files(&c, &sp.paths).map_err(err)?;
        if !ids.is_empty() {
            uf_core::trash::delete(&mut c, &ids).map_err(err)?;
            // leer gewordene Albumordner weg („Geteilt“ selbst bleibt)
            let files: Vec<std::path::PathBuf> = sp.paths.iter().map(std::path::PathBuf::from).collect();
            uf_core::fsops::remove_empty_dirs(&files, &[dir.clone()]);
        }
        uf_core::unpair::shared_forget(&c, &device).map_err(err)?;
        let _ = app.emit("library-changed", ());
    }
    w::remove_peer(&c, &device).map_err(err)?;
    let _ = app.emit("sync-changed", ());
    Ok(())
}

/// Handy: wie viele von diesem PC geteilte Fotos liegen hier (Abfrage beim Trennen); legacy = vor 1.2 empfangen,
/// keinem Gerät zugeordnet – bleiben beim Trennen liegen
#[uf_cmd::command]
pub async fn sync_shared_info(state: State<'_, AppState>, device: Option<String>) -> R<Value> {
    let c = state.db.conn().map_err(err)?;
    let dir = shared_base(&c).map_err(err)?;
    let sp = uf_core::unpair::shared_split(&c, &dir, device.as_deref().unwrap_or("")).map_err(err)?;
    Ok(serde_json::json!({ "path": dir.to_string_lossy().replace("/storage/emulated/0/", ""), "files": sp.files, "bytes": sp.bytes, "legacy": sp.legacy, "legacyBytes": sp.legacy_bytes }))
}

/// PC: was beim Trennen eines Handys betroffen waere
#[uf_cmd::command]
pub async fn sync_unpair_plan(state: State<'_, AppState>, device: String) -> R<uf_core::unpair::Plan> {
    let db = state.db.clone();
    crate::async_runtime::spawn_blocking(move || uf_core::unpair::plan(&db.conn()?, &device)).await.map_err(err)?.map_err(err)
}

/// PC: Handy trennen – keep | forget | purge (unpair.rs)
#[uf_cmd::command]
pub async fn sync_unpair(app: AppHandle, state: State<'_, AppState>, device: String, level: uf_core::unpair::Level, keep_people: bool) -> R<uf_core::unpair::Done> {
    let db = state.db.clone();
    let d = crate::async_runtime::spawn_blocking(move || uf_core::unpair::unpair(&mut db.conn()?, &device, level, keep_people)).await.map_err(err)?.map_err(err)?;
    uf_core::uflog!("abgleich", "Getrennt ({level:?}): aus dem Index {}, Personen {}, Papierkorb {} ({} MB)", d.unindexed, d.people, d.trashed, d.bytes / 1_048_576);
    if level != uf_core::unpair::Level::Keep {
        // Vorschau- und Gesichtsbilder der entfernten Fotos gleich aufraeumen (das Einlesen danach traegt nichts aus)
        if let Ok(g) = state.db.conn().map_err(anyhow::Error::from).and_then(|c| uf_core::cachegc::run(&c, &state.cache)) {
            uf_core::uflog!("einlesen", "Verwaiste Bilder entfernt: {} ({} MB), Eintraege {}", g.files, g.bytes / 1_048_576, g.assets);
        }
        state.people.mark();
        start_index(&app);
    }
    let _ = app.emit("sync-changed", ());
    let _ = app.emit("library-changed", ());
    Ok(d)
}

/// Beim Start: PC mit gekoppelten Handys nimmt Anfragen an; Handy gleicht im Hintergrund ab
pub fn startup(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Ok(c) = state.db.conn() else { return };
    let peers = w::peers(&c).unwrap_or_default();
    if cfg!(desktop) && peers.iter().any(|p| p.role == "phone") {
        start_server(app);
    }
    if cfg!(mobile) && peers.iter().any(|p| p.role == "pc") {
        phone_loop(app);
    }
    // Live-Kanal: Dateilisten und „jetzt abgleichen“ in Sekunden, solange die App offen ist
    crate::live::phone_loop(app);
}

/// Handy: im Hintergrund abgleichen, solange die App laeuft (still, ohne Meldung). Kurz nach dem Start,
/// dann alle 15 Minuten. War der PC nicht erreichbar (z. B. ausser Haus), jede Minute neu versuchen,
/// damit es nach der Rueckkehr ins WLAN gleich weitergeht. Laeuft hoechstens einmal.
static WAKE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Handy: Abgleich bald (statt erst nach der Pause) – nach dem Einlesen neuer Fotos, wenn Unforget wieder vorne ist
pub fn wake(app: &AppHandle) {
    if cfg!(mobile) || std::env::var("UNFORGET_LIVE").is_ok() {
        WAKE.store(true, std::sync::atomic::Ordering::SeqCst);
        phone_loop(app);
    }
}

/// Abgleich bestellt oder am Laufen?
pub(crate) fn pending() -> bool {
    WAKE.load(std::sync::atomic::Ordering::SeqCst) || net().lock().busy
}

fn phone_loop(app: &AppHandle) {
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        // kurz nach dem Start; geweckt (App vorne) schon nach 5 s, ohne Fenster (neues Foto) sofort
        for i in 0..40 {
            let front = crate::transfer::FOREGROUND.load(std::sync::atomic::Ordering::Relaxed);
            if WAKE.load(std::sync::atomic::Ordering::SeqCst) && (!front || i >= 10) {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        loop {
            let st = app.state::<AppState>();
            let Ok(c) = st.db.conn() else { break };
            if !w::peers(&c).unwrap_or_default().iter().any(|p| p.role == "pc") {
                // getrennt: Schleife beenden, beim naechsten Koppeln startet sie neu
                STARTED.store(false, std::sync::atomic::Ordering::SeqCst);
                break;
            }
            let paused = db::setting_get(&c, "syncPaused").ok().flatten().and_then(|v| v.as_bool()).unwrap_or(false);
            drop(c);
            let mut delay = 15 * 60;
            if !paused {
                // laeuft schon einer (Zeichen in „Fotos“, „Jetzt abgleichen“): danach gleich weiter – was seitdem dazukam
                // oder der PC erbeten hat, kennt der nicht
                while net().lock().busy {
                    std::thread::sleep(Duration::from_millis(300));
                }
                let a = app.clone();
                let r = crate::async_runtime::block_on(async move { sync_now(a).await });
                delay = match r {
                    // „laeuft schon“ = kein Fehler
                    Err(_) => 1,
                    Ok(v) if v.get("ok").and_then(|x| x.as_bool()) != Some(true) => 60,
                    Ok(v) => {
                        // noch etwas offen (und kein Warten aufs Ladekabel) oder das Handy liest noch ein: gleich weiter
                        let rep = &v["report"];
                        let left = rep["photos_left"].as_u64().unwrap_or(0);
                        let waiting = !rep["waiting"].is_null();
                        let reading = crate::transfer::last().map(|t| t.indexing.is_some()).unwrap_or(false);
                        // am PC wird gerade gewählt, was gesichert wird: bald wieder fragen
                        let setup = rep["folders"].as_str() == Some("setup");
                        // 1.2.2: Sicherungsziel am PC/Server fehlt: jede Minute nachfragen (geht weiter, sobald es wieder da ist)
                        let target = rep["waiting"].as_str() == Some("target");
                        if (left > 0 && !waiting) || reading { 5 } else if setup { 10 } else if target { 60 } else { 15 * 60 }
                    }
                };
            }
            // warten – frueher weiter, wenn geweckt (Einlesen fertig, App wieder vorne, neu gekoppelt)
            for _ in 0..delay {
                if WAKE.swap(false, std::sync::atomic::Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ein einzelnes Foto ist nach 2 s dran, bei laufender Übertragung wird höchstens alle 20 s eingelesen
    #[test]
    fn index_soon_for_single_photo() {
        let s = Duration::from_secs;
        assert_eq!(index_wait(None), s(2));
        assert_eq!(index_wait(Some(s(300))), s(2));
        assert_eq!(index_wait(Some(s(5))), s(15));
        assert_eq!(index_wait(Some(s(19))), s(2));
    }

    /// am Handy geloeschte Ausgelassene verschwinden aus dem Bericht
    #[test]
    fn deleted_skips_are_forgotten() {
        let sk = |h: &str| w::Skip { hash: h.into(), name: h.into(), reason: "rejected".into(), detail: String::new(), size: 1, mtime: 1, at: 1 };
        let mut l = vec![sk("a"), sk("b")];
        let missing = ["b".to_string()].into_iter().collect();
        assert!(prune_skips(&mut l, &missing));
        assert_eq!(l.iter().map(|s| s.hash.as_str()).collect::<Vec<_>>(), ["b"]);
        assert!(!prune_skips(&mut l, &missing));
    }
}
