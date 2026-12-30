// 0.4 Abschnitt 5b: fremdes Netzlaufwerk (SMB2/3) als Speicherort in „Dateien“ am Handy.
// „Netzlaufwerk hinzufügen“: Adresse (Server, Freigabe), Benutzer, Passwort – das Passwort liegt im Android-Keystore
// (Secrets.kt), nie in der Datenbank. Danach durchsuchen, öffnen, teilen, hoch-/herunterladen, kopieren, verschieben,
// umbenennen, löschen – nur von Hand. KEINE automatische Sicherung dorthin (die bleibt Unforget-PC/-Server).
// Nur SMB2/3 (Bibliothek smb2: reines Rust, kein SMB1).
// Pfade in der Oberfläche: „smb:<id>:<Pfad im Laufwerk>“ (mit „/“).
use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

// ---------- Suche im Netz: Geraete mit SMB (Port 445) im eigenen /24-Netz, Name per NetBIOS ----------
// Nur lesen: je Adresse ein Verbindungsversuch auf 445 (kurz, kein Login) und eine NetBIOS-Namensabfrage (UDP 137).
#[derive(Serialize, Clone, Debug)]
pub struct Found {
    pub host: String,
    pub name: Option<String>,
}

/// eigene IPv4-Adresse im lokalen Netz (ohne Verkehr: UDP-„connect“ legt nur die Route fest)
fn local_v4() -> Option<std::net::Ipv4Addr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    match s.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(v) if v.is_private() => Some(v),
        _ => None,
    }
}

/// NetBIOS-Name eines Rechners (Node-Status-Abfrage auf UDP 137), z. B. „NAS“ oder „BUERO-PC“
pub fn nb_name(ip: std::net::Ipv4Addr) -> Option<String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.set_read_timeout(Some(std::time::Duration::from_millis(600))).ok()?;
    let mut q = vec![0x55, 0xAA, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0x20];
    // Name „*“ (0x2A, dann 15 Nullen), halbbyteweise als 'A'+Wert
    for b in std::iter::once(0x2Au8).chain(std::iter::repeat(0).take(15)) {
        q.push(b'A' + (b >> 4));
        q.push(b'A' + (b & 0x0F));
    }
    q.extend_from_slice(&[0, 0x00, 0x21, 0x00, 0x01]);
    s.send_to(&q, (ip, 137)).ok()?;
    let mut buf = [0u8; 1024];
    let n = s.recv(&mut buf).ok()?;
    let r = &buf[..n];
    let count = *r.get(56)? as usize;
    // Eintraege: 15 Zeichen Name, 1 Zeichen Art, 2 Bytes Flags (Gruppe = 0x8000); Rechnername = eindeutig, Art 0x00/0x20
    let mut best = None;
    for i in 0..count {
        let e = r.get(57 + i * 18..57 + i * 18 + 18)?;
        let group = e[16] & 0x80 != 0;
        if !group && (e[15] == 0x20 || e[15] == 0x00) {
            let name = String::from_utf8_lossy(&e[..15]).trim_end().to_string();
            if !name.is_empty() {
                best = Some(name);
                if e[15] == 0x20 {
                    break;
                }
            }
        }
    }
    best
}

/// Geraete mit Windows-Freigaben (SMB) im eigenen Netz suchen (dauert wenige Sekunden)
#[uf_cmd::command]
pub async fn net_discover() -> R<Vec<Found>> {
    crate::async_runtime::spawn_blocking(|| {
        let Some(me) = local_v4() else { return Err("Kein WLAN bzw. kein lokales Netz gefunden.".to_string()) };
        let [a, b, c, own] = me.octets();
        let ips: Vec<std::net::Ipv4Addr> = (1..=254u8).filter(|&d| d != own).map(|d| std::net::Ipv4Addr::new(a, b, c, d)).collect();
        let open: Vec<std::net::Ipv4Addr> = std::thread::scope(|sc| {
            let hs: Vec<_> = ips
                .chunks(4)
                .map(|ch| {
                    sc.spawn(move || {
                        ch.iter()
                            .copied()
                            .filter(|ip| std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from((*ip, 445)), std::time::Duration::from_millis(350)).is_ok())
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
        });
        let mut out: Vec<Found> = std::thread::scope(|sc| {
            let hs: Vec<_> = open.iter().map(|ip| sc.spawn(move || Found { host: ip.to_string(), name: nb_name(*ip) })).collect();
            hs.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        out.sort_by_key(|f| f.host.split('.').next_back().and_then(|x| x.parse::<u8>().ok()).unwrap_or(0));
        Ok(out)
    })
    .await
    .map_err(err)?
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Drive {
    pub id: String,
    pub name: String,
    /// Server (Name oder IP), optional mit :Port
    pub host: String,
    pub share: String,
    pub user: String,
}

const KEY: &str = "netDrives";

fn drives(c: &uf_core::rusqlite::Connection) -> anyhow::Result<Vec<Drive>> {
    Ok(db::setting_get(c, KEY)?.and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default())
}

fn drive(app: &AppHandle, id: &str) -> anyhow::Result<Drive> {
    let c = app.state::<AppState>().db.conn()?;
    drives(&c)?.into_iter().find(|d| d.id == id).ok_or_else(|| anyhow::anyhow!("Netzlaufwerk nicht gefunden"))
}

// ---------- Passwort: Android-Keystore (Secrets.kt); anderswo nur im Speicher (Tests am PC) ----------
static MEM: Mutex<Option<HashMap<String, String>>> = parking_lot::const_mutex(None);

fn secret_put(id: &str, value: &str) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let h = crate::MEDIA.get().ok_or("Plugin fehlt")?;
        return h.run_mobile_plugin::<Value>("secretPut", serde_json::json!({ "id": format!("smb:{id}"), "value": value })).map(|_| ());
    }
    #[allow(unreachable_code)]
    {
        MEM.lock().get_or_insert_with(Default::default).insert(id.into(), value.into());
        Ok(())
    }
}
fn secret_get(id: &str) -> Option<String> {
    #[cfg(target_os = "android")]
    {
        #[derive(Deserialize)]
        struct V {
            value: Option<String>,
        }
        return crate::MEDIA.get().and_then(|h| h.run_mobile_plugin::<V>("secretGet", serde_json::json!({ "id": format!("smb:{id}") })).ok()).and_then(|v| v.value);
    }
    #[allow(unreachable_code)]
    MEM.lock().as_ref().and_then(|m| m.get(id).cloned())
}
fn secret_del(id: &str) {
    #[cfg(target_os = "android")]
    if let Some(h) = crate::MEDIA.get() {
        let _ = h.run_mobile_plugin::<Value>("secretDel", serde_json::json!({ "id": format!("smb:{id}") }));
    }
    MEM.lock().as_mut().map(|m| m.remove(id));
}

// ---------- Verbindungen (je Laufwerk eine, bei Bedarf neu) ----------
struct Conn {
    client: smb2::SmbClient,
    tree: smb2::Tree,
}
static CONNS: std::sync::OnceLock<tokio::sync::Mutex<HashMap<String, Conn>>> = std::sync::OnceLock::new();
fn conns() -> &'static tokio::sync::Mutex<HashMap<String, Conn>> {
    CONNS.get_or_init(Default::default)
}

fn addr(host: &str) -> String {
    let h = host.trim().trim_start_matches("\\\\").trim_start_matches("smb://").trim_end_matches(['/', '\\']);
    if h.contains(':') && !h.starts_with('[') { h.to_string() } else { format!("{h}:445") }
}

async fn open(d: &Drive, pass: &str) -> Result<Conn, String> {
    // erst kurz prüfen, ob der Rechner antwortet (sonst wartet SMB lange auf die Zeitgrenze, M20)
    let a = addr(&d.host);
    let reach = tokio::time::timeout(std::time::Duration::from_secs(2), tokio::net::TcpStream::connect(a.clone())).await;
    if !matches!(reach, Ok(Ok(_))) {
        return Err(unreachable_msg());
    }
    let mut client = smb2::connect(&a, &d.user, pass).await.map_err(|e| nice(&e))?;
    let tree = client.connect_share(&d.share).await.map_err(|e| nice(&e))?;
    Ok(Conn { client, tree })
}

/// „nicht erreichbar“ – am Handy mit dem Hinweis aufs WLAN, am PC/Server allgemein (M20)
fn unreachable_msg() -> String {
    if cfg!(mobile) { "Netzlaufwerk nicht erreichbar (gleiches WLAN? Adresse richtig?)." } else { "Netzlaufwerk nicht erreichbar (Adresse richtig? Gerät eingeschaltet?)." }.into()
}

const NOT_FOUND: &str = "Nicht gefunden.";
/// Fehler von SMB in verständlichen Worten
fn nice(e: &smb2::Error) -> String {
    let s = e.to_string();
    let l = s.to_lowercase();
    match e.kind() {
        smb2::ErrorKind::SharingViolation => return IN_USE.into(),
        smb2::ErrorKind::DiskFull => return FULL.into(),
        smb2::ErrorKind::ConnectionLost | smb2::ErrorKind::TimedOut => return unreachable_msg(),
        _ => {}
    }
    // QUOTA_EXCEEDED, DISK_QUOTA_EXCEEDED, MEDIA_WRITE_PROTECTED kennt smb2 nur als Zahl
    if let Some(s) = e.status().and_then(|s| by_status(s.0)) {
        s.into()
    } else if l.contains("logon") || l.contains("access_denied") || l.contains("guest") || l.contains("auth") {
        "Anmeldung abgelehnt – Benutzer oder Passwort prüfen.".into()
    } else if l.contains("bad_network_name") || l.contains("network name") {
        "Freigabe nicht gefunden – Namen prüfen.".into()
    } else if l.contains("timed out") || l.contains("timeout") || l.contains("refused") || l.contains("unreachable") || l.contains("connect") {
        unreachable_msg()
    } else if l.contains("not_found") || l.contains("not found") {
        NOT_FOUND.into()
    } else if l.contains("collision") || l.contains("exists") {
        "Gibt es dort schon.".into()
    } else {
        uf_core::uflog!("netz", "Fehler vom Netzlaufwerk: {s}");
        "Das Netzlaufwerk meldet einen Fehler. Bitte noch einmal versuchen.".into()
    }
}
fn by_status(n: u32) -> Option<&'static str> {
    match n {
        0xC000_0044 | 0xC000_0802 => Some(FULL),
        0xC000_00A2 => Some(LOCKED),
        _ => None,
    }
}

/// am Server fehlt das Recht dafür (die Anmeldung selbst hat geklappt)
const NO_RIGHT: &str = "Kein Zugriff – dafür fehlen am Server die Rechte.";
const FULL: &str = "Der Speicherplatz ist voll.";
const IN_USE: &str = "Die Datei ist gerade in einem anderen Programm geöffnet.";
const LOCKED: &str = "Das Netzlaufwerk ist schreibgeschützt.";
const NO_WRITE: &str = "Keine Schreibrechte für diese Datei oder ihren Ordner. Nichts gespeichert.";
fn nice_op(e: &smb2::Error) -> String {
    let l = e.to_string().to_lowercase();
    if l.contains("access_denied") || l.contains("access denied") { NO_RIGHT.into() } else { nice(e) }
}
fn no_write(e: String) -> String {
    match e.as_str() {
        NO_RIGHT => NO_WRITE.into(),
        FULL | IN_USE | LOCKED => format!("{e} Nichts gespeichert."),
        _ => e,
    }
}

/// mit einer (wiederverwendeten) Verbindung arbeiten; bricht sie ab, einmal neu verbinden
macro_rules! with_conn {
    ($app:expr, $id:expr, |$c:ident| $body:expr) => {{
        let d = drive($app, $id).map_err(|e| e.to_string())?;
        let pass = secret_get(&d.id).unwrap_or_default();
        let mut map = conns().lock().await;
        if !map.contains_key(&d.id) {
            let c = open(&d, &pass).await?;
            map.insert(d.id.clone(), c);
        }
        let first: Result<_, smb2::Error> = {
            let $c = map.get_mut(&d.id).unwrap();
            $body
        };
        match first {
            Ok(v) => Ok(v),
            Err(e) if e.to_string().to_lowercase().contains("disconnect") || e.to_string().to_lowercase().contains("broken pipe") || e.to_string().to_lowercase().contains("reset") => {
                map.remove(&d.id);
                let c = open(&d, &pass).await?;
                map.insert(d.id.clone(), c);
                let $c = map.get_mut(&d.id).unwrap();
                $body.map_err(|e| nice_op(&e))
            }
            Err(e) => Err(nice_op(&e)),
        }
    }};
}

/// „smb:<id>:<pfad>“ → (id, pfad im Laufwerk ohne führenden /)
fn split(p: &str) -> Result<(String, String), String> {
    let rest = p.strip_prefix("smb:").ok_or("Kein Netzlaufwerk-Pfad")?;
    let (id, path) = rest.split_once(':').ok_or("Kein Netzlaufwerk-Pfad")?;
    let path = path.replace('\\', "/");
    if path.split('/').any(|x| x == "..") {
        return Err("Ungültiger Pfad.".into());
    }
    Ok((id.to_string(), path.trim_matches('/').to_string()))
}
fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() { name.to_string() } else { format!("{dir}/{name}") }
}
fn ms(t: smb2::pack::FileTime) -> i64 {
    t.to_system_time().and_then(|s| s.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0)
}

// ---------- Befehle: Laufwerke ----------
#[uf_cmd::command]
pub async fn net_list(state: State<'_, AppState>) -> R<Vec<Drive>> {
    drives(&state.db.conn().map_err(err)?).map_err(err)
}

/// hinzufügen (oder ändern, id gesetzt): erst verbinden und die oberste Ebene lesen – nur was klappt, wird gespeichert
#[uf_cmd::command]
pub async fn net_add(app: AppHandle, id: Option<String>, name: Option<String>, host: String, share: String, user: String, pass: Option<String>) -> R<Drive> {
    let share = share.trim().trim_matches(['/', '\\']).to_string();
    if host.trim().is_empty() || share.is_empty() {
        return Err("Server und Freigabe angeben.".into());
    }
    // dasselbe Laufwerk (Server, Freigabe, Benutzer) nicht zweimal (M27); Ändern eines bestehenden geht
    {
        let st = app.state::<AppState>();
        let have = drives(&st.db.conn().map_err(err)?).map_err(err)?;
        if let Some(x) = dup(&have, id.as_deref(), &host, &share, &user) {
            return Err(format!("Dieses Netzlaufwerk ist schon verbunden: {}", x.name));
        }
    }
    let id = id.unwrap_or_else(|| format!("{:x}", db::now_ms()));
    let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| format!("{share} ({})", host.trim()));
    let d = Drive { id: id.clone(), name, host: host.trim().into(), share, user: user.trim().into() };
    // Passwort: neu angegeben, sonst das gespeicherte (Ändern ohne neues Passwort)
    let pass = pass.or_else(|| secret_get(&id)).unwrap_or_default();
    let mut c = open(&d, &pass).await?;
    c.client.list_directory(&mut c.tree, "").await.map_err(|e| nice(&e))?;
    secret_put(&id, &pass)?;
    let st = app.state::<AppState>();
    let db_c = st.db.conn().map_err(err)?;
    let mut all = drives(&db_c).map_err(err)?;
    all.retain(|x| x.id != id);
    all.push(d.clone());
    db::setting_set(&db_c, KEY, &serde_json::to_value(&all).map_err(err)?).map_err(err)?;
    conns().lock().await.insert(id, c);
    Ok(d)
}

/// schon verbundenes gleiches Laufwerk (Server, Freigabe, Benutzer ohne Groß/klein), außer dem, das geändert wird
fn dup<'a>(have: &'a [Drive], editing: Option<&str>, host: &str, share: &str, user: &str) -> Option<&'a Drive> {
    let n = |s: &str| s.trim().trim_matches(['/', '\\']).to_lowercase();
    have.iter().find(|x| Some(x.id.as_str()) != editing && n(&x.host) == n(host) && n(&x.share) == n(share) && n(&x.user) == n(user))
}

#[uf_cmd::command]
pub async fn net_remove(state: State<'_, AppState>, id: String) -> R<()> {
    let c = state.db.conn().map_err(err)?;
    let mut all = drives(&c).map_err(err)?;
    all.retain(|x| x.id != id);
    db::setting_set(&c, KEY, &serde_json::to_value(&all).map_err(err)?).map_err(err)?;
    secret_del(&id);
    conns().lock().await.remove(&id);
    Ok(())
}

// ---------- Befehle: Dateien auf dem Laufwerk ----------
#[derive(Serialize)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub dir: bool,
    pub size: u64,
    pub mtime: i64,
    pub cat: &'static str,
}

/// Inhalt eines Ordners (versteckte und Papierkorb-Ordner wie in „Dateien“ ausgelassen)
#[uf_cmd::command]
pub async fn net_list_dir(app: AppHandle, path: String) -> R<Value> {
    let (id, p) = split(&path)?;
    let (entries, fs) = with_conn!(&app, &id, |c| {
        match c.client.list_directory(&mut c.tree, &p).await {
            Ok(e) => Ok((e, c.client.fs_info(&mut c.tree).await.ok())),
            Err(e) => Err(e),
        }
    })?;
    // abgebrochenes Speichern: Original zurückholen, dann neu lesen
    let names: Vec<String> = entries.iter().map(|e| e.name.clone()).collect();
    let entries = if !stranded(&names).is_empty() && heal(&Smb { app: &app, id: &id }, &p, None, true).await.unwrap_or(false) {
        with_conn!(&app, &id, |c| c.client.list_directory(&mut c.tree, &p).await)?
    } else {
        entries
    };
    let mut out: Vec<Entry> = entries
        .into_iter()
        .filter(|e| e.name != "." && e.name != ".." && !uf_core::fileman::hidden_name(&e.name))
        .map(|e| Entry {
            path: format!("smb:{id}:/{}", join(&p, &e.name)),
            cat: if e.is_directory { "dir" } else { uf_core::fileman::category(&e.name) },
            dir: e.is_directory,
            size: e.size,
            mtime: ms(e.modified),
            name: e.name,
        })
        .collect();
    out.sort_by(|a, b| b.dir.cmp(&a.dir).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(serde_json::json!({ "entries": out, "free": fs.as_ref().map(|f| f.free_bytes), "total": fs.as_ref().map(|f| f.total_bytes) }))
}

#[uf_cmd::command]
pub async fn net_mkdir(app: AppHandle, path: String, name: String) -> R<String> {
    let (id, p) = split(&path)?;
    let name = uf_core::fileman::valid_name(&name).map_err(err)?;
    let target = join(&p, &name);
    with_conn!(&app, &id, |c| c.client.create_directory(&c.tree, &target).await)?;
    Ok(format!("smb:{id}:/{target}"))
}

#[uf_cmd::command]
pub async fn net_rename(app: AppHandle, path: String, name: String) -> R<String> {
    let (id, p) = split(&path)?;
    if p.is_empty() {
        return Err("Die Freigabe selbst lässt sich hier nicht umbenennen.".into());
    }
    let name = uf_core::fileman::valid_name(&name).map_err(err)?;
    let parent = p.rsplit_once('/').map(|x| x.0).unwrap_or("");
    let to = join(parent, &name);
    forget_readers(&format!("smb:{id}:/{p}")).await;
    with_conn!(&app, &id, |c| c.client.rename(&c.tree, &p, &to).await)?;
    Ok(format!("smb:{id}:/{to}"))
}

/// Löschen (auf fremden Laufwerken gibt es keinen Papierkorb von Unforget – die Oberfläche fragt vorher)
#[uf_cmd::command]
pub async fn net_delete(app: AppHandle, paths: Vec<String>) -> R<Value> {
    let mut done = 0;
    let mut failed = vec![];
    for path in &paths {
        let (id, p) = split(path)?;
        if p.is_empty() {
            failed.push(format!("{path}: Die Freigabe selbst lässt sich nicht löschen."));
            continue;
        }
        match delete_tree(&app, &id, &p).await {
            Ok(()) => done += 1,
            Err(e) => failed.push(format!("{}: {e}", p.rsplit('/').next().unwrap_or(&p))),
        }
    }
    Ok(serde_json::json!({ "done": done, "failed": failed }))
}

/// Ordner mit Inhalt bzw. Datei löschen
fn delete_tree<'a>(app: &'a AppHandle, id: &'a str, p: &'a str) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>> {
    Box::pin(async move {
        forget_readers(&format!("smb:{id}:/{p}")).await;
        let info = with_conn!(app, id, |c| c.client.stat(&mut c.tree, p).await)?;
        if info.is_directory {
            let entries = with_conn!(app, id, |c| c.client.list_directory(&mut c.tree, p).await)?;
            for e in entries.into_iter().filter(|e| e.name != "." && e.name != "..") {
                delete_tree(app, id, &join(p, &e.name)).await?;
            }
            with_conn!(app, id, |c| c.client.delete_directory(&c.tree, p).await)
        } else {
            with_conn!(app, id, |c| c.client.delete_file(&c.tree, p).await)
        }
    })
}

/// freier Name im Ordner (nie überschreiben): „x.jpg“, „x (2).jpg“ …
async fn free_name(app: &AppHandle, id: &str, dir: &str, name: &str) -> Result<String, String> {
    let entries = with_conn!(app, id, |c| c.client.list_directory(&mut c.tree, dir).await)?;
    let have: std::collections::HashSet<String> = entries.into_iter().map(|e| e.name.to_lowercase()).collect();
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    let mut cand = name.to_string();
    let mut k = 1;
    while have.contains(&cand.to_lowercase()) {
        k += 1;
        cand = format!("{stem} ({k}){ext}");
    }
    Ok(cand)
}

/// Datei vom Laufwerk in eine lokale Datei holen (in Stücken); Antwort: Größe
async fn fetch_to(app: &AppHandle, id: &str, p: &str, dst: &Path, track: bool) -> Result<u64, String> {
    use std::io::Write;
    let reader = with_conn!(app, id, |c| c.client.open_file_reader(&c.tree, p).await)?;
    let total = reader.size();
    let part = PathBuf::from(format!("{}.uf-part", dst.display()));
    let r = async {
        let mut f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        let mut off = 0u64;
        while off < total {
            if track && crate::filenet::cancelled() {
                return Err("abgebrochen".to_string());
            }
            let n = (total - off).min(1 << 20);
            let buf = reader.read_at(off, n).await.map_err(|e| nice(&e))?;
            if buf.is_empty() {
                return Err("Datei kürzer als erwartet".into());
            }
            f.write_all(&buf).map_err(|e| e.to_string())?;
            off += buf.len() as u64;
            if track {
                crate::filenet::report(app, |x| x.sent += buf.len() as u64);
            }
        }
        f.sync_all().map_err(|e| e.to_string())?;
        Ok(())
    }
    .await;
    let _ = reader.close().await;
    if let Err(e) = r {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, dst).map_err(|e| e.to_string())?;
    Ok(total)
}

/// lokale Datei aufs Laufwerk (in Stücken, nie überschreiben); prüft am Ende die Größe. Antwort: Pfad am Laufwerk
async fn send_from(app: &AppHandle, id: &str, src: &Path, dir: &str, track: bool) -> Result<String, String> {
    use std::io::Read;
    let name = src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let name = free_name(app, id, dir, &name).await?;
    let target = join(dir, &name);
    let total = std::fs::metadata(src).map_err(|e| e.to_string())?.len();
    let mut w = with_conn!(app, id, |c| c.client.create_file_writer_exclusive(&c.tree, &target).await)?;
    let r = async {
        let mut f = std::fs::File::open(src).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 1 << 20];
        loop {
            if track && crate::filenet::cancelled() {
                return Err("abgebrochen".to_string());
            }
            let n = f.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            w.write_chunk(&buf[..n]).await.map_err(|e| nice(&e))?;
            if track {
                crate::filenet::report(app, |x| x.sent += n as u64);
            }
        }
        Ok(())
    }
    .await;
    match r {
        Ok(()) => {
            let written = w.finish().await.map_err(|e| nice(&e))?;
            if written != total {
                let _ = with_conn!(app, id, |c| c.client.delete_file(&c.tree, &target).await);
                return Err("Größe stimmt nicht – bitte neu übertragen.".into());
            }
            Ok(target)
        }
        Err(e) => {
            drop(w);
            let _ = with_conn!(app, id, |c| c.client.delete_file(&c.tree, &target).await);
            Err(e)
        }
    }
}

/// Kopieren/Verschieben zwischen Handy und Laufwerk bzw. innerhalb des Laufwerks – im Hintergrund (eine Anzeige mit den
/// Übertragungen zum eigenen PC/Server). Verschieben löscht die Quelle erst, wenn die Kopie vollständig da ist.
#[uf_cmd::command]
pub async fn net_transfer(app: AppHandle, paths: Vec<String>, dest: String, mv: Option<bool>) -> R<()> {
    let mv = mv.unwrap_or(false);
    let to_net = dest.starts_with("smb:");
    let from_net = paths.first().is_some_and(|p| p.starts_with("smb:"));
    if paths.iter().any(|p| p.starts_with("smb:") != from_net) {
        return Err("Bitte nur Einträge von einem Ort zugleich.".into());
    }
    // Liste: (Quelle, Unterordner am Ziel)
    let mut list: Vec<(String, String)> = vec![];
    if from_net {
        for p in &paths {
            let (id, rel) = split(p)?;
            collect_net(&app, &id, &rel, "", &mut list).await?;
        }
    } else {
        for p in &paths {
            let pb = PathBuf::from(p);
            if pb.is_dir() {
                let base = pb.parent().map(Path::to_path_buf).unwrap_or_default();
                for f in crate::filenet::files_in(&pb) {
                    let rel = f.strip_prefix(&base).ok().and_then(|r| r.parent()).map(|x| x.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                    list.push((f.to_string_lossy().to_string(), rel));
                }
            } else {
                list.push((p.clone(), String::new()));
            }
        }
    }
    if list.is_empty() {
        return Err("Keine Dateien.".into());
    }
    crate::filenet::start(&app, if to_net { "up" } else { "down" }, list.len(), 0, &dest)?;
    let app2 = app.clone();
    std::thread::Builder::new()
        .name("uf-net".into())
        .spawn(move || {
            let app = app2;
            crate::async_runtime::block_on(async {
                let mut done_src: Vec<String> = vec![];
                for (src, rel) in &list {
                    if crate::filenet::cancelled() {
                        break;
                    }
                    let name = src.rsplit(['/', '\\', ':']).next().unwrap_or_default().to_string();
                    crate::filenet::report(&app, |x| x.current = name.clone());
                    let r = copy_one(&app, src, rel, &dest).await;
                    match r {
                        Ok(()) => {
                            crate::filenet::report(&app, |x| x.done += 1);
                            done_src.push(src.clone());
                        }
                        Err(e) => crate::filenet::report(&app, |x| x.failed.push(format!("{name}: {e}"))),
                    }
                }
                if mv {
                    for s in &done_src {
                        if s.starts_with("smb:") {
                            if let Ok((id, p)) = split(s) {
                                let _ = delete_tree(&app, &id, &p).await;
                            }
                        } else {
                            let _ = std::fs::remove_file(s);
                        }
                    }
                }
            });
            crate::filenet::report(&app, |x| {
                x.running = false;
                x.current.clear();
            });
            let _ = app.emit("files-changed", ());
        })
        .map_err(err)?;
    Ok(())
}

/// Dateien unter einem Laufwerk-Pfad (Ordner aufgeklappt), mit Unterordner relativ zum gewählten Eintrag
fn collect_net<'a>(app: &'a AppHandle, id: &'a str, p: &'a str, rel: &'a str, out: &'a mut Vec<(String, String)>) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>> {
    Box::pin(async move {
        let info = with_conn!(app, id, |c| c.client.stat(&mut c.tree, p).await)?;
        if info.is_directory {
            let me = p.rsplit('/').next().unwrap_or(p).to_string();
            let sub = join(rel, &me);
            let entries = with_conn!(app, id, |c| c.client.list_directory(&mut c.tree, p).await)?;
            for e in entries.into_iter().filter(|e| e.name != "." && e.name != ".." && !uf_core::fileman::hidden_name(&e.name)) {
                let child = join(p, &e.name);
                if e.is_directory {
                    collect_net(app, id, &child, &sub, out).await?;
                } else {
                    out.push((format!("smb:{id}:/{child}"), sub.clone()));
                }
            }
        } else {
            out.push((format!("smb:{id}:/{p}"), rel.to_string()));
        }
        Ok(())
    })
}

/// eine Datei: Laufwerk→Handy, Handy→Laufwerk oder innerhalb des Laufwerks (über einen Zwischenspeicher)
async fn copy_one(app: &AppHandle, src: &str, rel: &str, dest: &str) -> Result<(), String> {
    let name = src.rsplit(['/', '\\', ':']).next().unwrap_or_default().to_string();
    if dest.starts_with("smb:") {
        let (did, dpath) = split(dest)?;
        // Unterordner am Ziel anlegen
        let mut dir = dpath.clone();
        for part in rel.split('/').filter(|x| !x.is_empty()) {
            dir = join(&dir, part);
            let d2 = dir.clone();
            let _ = with_conn!(app, &did, |c| c.client.create_directory(&c.tree, &d2).await);
        }
        // innerhalb des Laufwerks: über eine Zwischendatei mit demselben Namen (eigener Unterordner im Cache)
        let local = if src.starts_with("smb:") {
            let (sid, sp) = split(src)?;
            let tmpdir = cache_dir(app).join(format!("kopie-{}", db::now_ms()));
            std::fs::create_dir_all(&tmpdir).map_err(|e| e.to_string())?;
            let tmp = tmpdir.join(&name);
            if let Err(e) = fetch_to(app, &sid, &sp, &tmp, true).await {
                let _ = std::fs::remove_dir_all(&tmpdir);
                return Err(e);
            }
            tmp
        } else {
            PathBuf::from(src)
        };
        let r = send_from(app, &did, &local, &dir, !src.starts_with("smb:")).await;
        if src.starts_with("smb:") {
            if let Some(d) = local.parent() {
                let _ = std::fs::remove_dir_all(d);
            }
        }
        r.map(|_| ())
    } else {
        // Laufwerk -> Handy (Ordner anlegen, nie überschreiben)
        let (sid, sp) = split(src)?;
        let mut dir = PathBuf::from(dest);
        for part in rel.split('/').filter(|x| !x.is_empty()) {
            dir = dir.join(part);
        }
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut dst = dir.join(&name);
        let mut k = 1;
        while dst.exists() {
            k += 1;
            let (stem, ext) = match name.rsplit_once('.') {
                Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
                _ => (name.clone(), String::new()),
            };
            dst = dir.join(format!("{stem} ({k}){ext}"));
        }
        fetch_to(app, &sid, &sp, &dst, true).await?;
        crate::syncfolders::scan_files(vec![dst.to_string_lossy().to_string()]);
        Ok(())
    }
}

// ---------- Lesen in Stücken (Ansicht in Unforget, Vorschaubilder, Videos streamen; fview.rs) ----------
// Eigene Leseverbindung je Laufwerk, damit Ordnerlisten nicht hinter Videostücken warten. Geöffnete Dateien kurz
// merken: ein Video fragt Stück für Stück, Vorschaubilder lesen nur den Dateianfang.
static READ_CONNS: std::sync::OnceLock<tokio::sync::Mutex<HashMap<String, Conn>>> = std::sync::OnceLock::new();
type Open = (String, std::sync::Arc<smb2::FileReader>, std::time::Instant);
static READERS: Mutex<Vec<Open>> = parking_lot::const_mutex(Vec::new());

fn lost(e: &smb2::Error) -> bool {
    let l = e.to_string().to_lowercase();
    l.contains("disconnect") || l.contains("broken pipe") || l.contains("reset") || l.contains("session") || l.contains("closed")
}

/// geöffnete Datei (gemerkt oder neu); fresh = nicht die gemerkte nehmen (nach einem Fehler)
async fn reader(app: &AppHandle, path: &str, fresh: bool) -> Result<std::sync::Arc<smb2::FileReader>, String> {
    if !fresh {
        if let Some(r) = READERS.lock().iter_mut().find(|x| x.0 == path) {
            r.2 = std::time::Instant::now();
            return Ok(r.1.clone());
        }
    }
    let (id, p) = split(path)?;
    let d = drive(app, &id).map_err(|e| e.to_string())?;
    let pass = secret_get(&d.id).unwrap_or_default();
    let mut map = READ_CONNS.get_or_init(Default::default).lock().await;
    if fresh {
        map.remove(&id);
    }
    if !map.contains_key(&id) {
        map.insert(id.clone(), open(&d, &pass).await?);
    }
    let c = map.get_mut(&id).unwrap();
    let r = match c.client.open_file_reader(&c.tree, &p).await {
        Ok(r) => r,
        Err(e) if lost(&e) => {
            map.insert(id.clone(), open(&d, &pass).await?);
            let c = map.get_mut(&id).unwrap();
            c.client.open_file_reader(&c.tree, &p).await.map_err(|e| nice(&e))?
        }
        Err(e) => return Err(nice(&e)),
    };
    drop(map);
    let r = std::sync::Arc::new(r);
    let old: Vec<Open> = {
        let mut g = READERS.lock();
        let mut old = vec![];
        let mut i = 0;
        while i < g.len() {
            if g[i].0 == path || g[i].2.elapsed() > std::time::Duration::from_secs(30) {
                old.push(g.remove(i));
            } else {
                i += 1;
            }
        }
        if g.len() >= 6 {
            old.push(g.remove(0));
        }
        g.push((path.to_string(), r.clone(), std::time::Instant::now()));
        old
    };
    // nicht mehr gebrauchte Dateien schließen (wenn sie gerade niemand liest)
    for (_, o, _) in old {
        if let Ok(o) = std::sync::Arc::try_unwrap(o) {
            let _ = o.close().await;
        }
    }
    Ok(r)
}

/// gemerkte offene Dateien unter einem Pfad schließen (vor Löschen, Umbenennen, Verschieben – sonst lehnt der Server ab)
async fn forget_readers(path: &str) {
    let pre = format!("{}/", path.trim_end_matches('/'));
    let old: Vec<Open> = {
        let mut g = READERS.lock();
        let mut out = vec![];
        let mut i = 0;
        while i < g.len() {
            if g[i].0 == path || g[i].0.starts_with(&pre) {
                out.push(g.remove(i));
            } else {
                i += 1;
            }
        }
        out
    };
    for (_, o, _) in old {
        if let Ok(o) = std::sync::Arc::try_unwrap(o) {
            let _ = o.close().await;
        }
    }
}

async fn read_range_async(app: AppHandle, path: String, off: u64, len: u64) -> Result<(Vec<u8>, u64), String> {
    for fresh in [false, true] {
        let r = reader(&app, &path, fresh).await?;
        let total = r.size();
        if off >= total {
            return Ok((vec![], total));
        }
        match r.read_at(off, len.min(total - off)).await {
            Ok(b) => return Ok((b, total)),
            Err(e) if fresh => return Err(nice(&e)),
            Err(_) => {}
        }
    }
    Err("Lesefehler".into())
}

/// Stück einer Datei auf dem Laufwerk: (Bytes ab off, höchstens len; Gesamtgröße). Blockiert; geht auch aus einem
/// Faden der asynchronen Laufzeit heraus (dann in einem eigenen Faden).
pub fn read_range(app: &AppHandle, path: &str, off: u64, len: u64) -> Result<(Vec<u8>, u64), String> {
    block(read_range_async(app.clone(), path.to_string(), off, len))
}

/// asynchrone Arbeit blockierend ausführen – auch aus einem Faden der Laufzeit (dann in einem eigenen Faden)
pub fn block<T: Send + 'static>(f: impl std::future::Future<Output = Result<T, String>> + Send + 'static) -> Result<T, String> {
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::spawn(move || crate::async_runtime::block_on(f)).join().map_err(|_| "Fehler beim Netzlaufwerk".to_string())?
    } else {
        crate::async_runtime::block_on(f)
    }
}

// ---------- Textdateien (0.4 Nachtrag C, uf-core/textfile.rs) ----------
/// ganze Datei (höchstens textfile::MAX), Größe, Änderungszeit
pub async fn text_read(app: &AppHandle, path: &str) -> Result<(Vec<u8>, u64, i64), String> {
    match whole_read(app, path, uf_core::textfile::MAX).await {
        Err(e) if e == NOT_FOUND && heal_file(app, path, true).await => whole_read(app, path, uf_core::textfile::MAX).await,
        r => r,
    }
}

/// Größe und Änderungszeit (Stand für die Konfliktprüfung)
pub async fn stamp(app: &AppHandle, path: &str) -> Result<(u64, i64), String> {
    let (id, p) = split(path)?;
    let info = match with_conn!(app, &id, |c| c.client.stat(&mut c.tree, &p).await) {
        Err(e) if e == NOT_FOUND && heal_file(app, path, true).await => with_conn!(app, &id, |c| c.client.stat(&mut c.tree, &p).await)?,
        r => r?,
    };
    Ok((info.size, ms(info.modified)))
}

async fn whole_read(app: &AppHandle, path: &str, max: u64) -> Result<(Vec<u8>, u64, i64), String> {
    let (id, p) = split(path)?;
    let info = with_conn!(app, &id, |c| c.client.stat(&mut c.tree, &p).await)?;
    if info.size > max {
        return Err("Zu groß zum Bearbeiten – bitte mit „Öffnen mit …“ öffnen.".into());
    }
    // nichts Altes aus einer gemerkten Datei
    forget_readers(path).await;
    let mut out = Vec::with_capacity(info.size as usize);
    while (out.len() as u64) < info.size {
        let (b, _) = read_range_async(app.clone(), path.to_string(), out.len() as u64, 1 << 20).await?;
        if b.is_empty() {
            break;
        }
        out.extend(b);
    }
    forget_readers(path).await;
    Ok((out, info.size, ms(info.modified)))
}

/// Bytes als neue Datei (exklusiv: nie überschreiben)
async fn write_new(app: &AppHandle, id: &str, target: &str, bytes: &[u8]) -> Result<(), String> {
    let mut w = with_conn!(app, id, |c| c.client.create_file_writer_exclusive(&c.tree, target).await)?;
    let mut r = Ok(());
    for b in bytes.chunks(1 << 20) {
        r = w.write_chunk(b).await;
        if r.is_err() {
            break;
        }
    }
    let r = match r {
        Ok(()) => w.finish().await.map_err(|e| nice_op(&e)),
        Err(e) => {
            let _ = w.abort().await;
            Err(nice_op(&e))
        }
    };
    let e = match r {
        Ok(n) if n == bytes.len() as u64 => return Ok(()),
        Ok(_) => "Größe stimmt nicht – bitte erneut speichern.".into(),
        Err(e) => e,
    };
    // die angefangene Datei ist unsere (exklusiv angelegt): nicht halb liegen lassen
    let _ = with_conn!(app, id, |c| c.client.delete_file(&c.tree, target).await);
    Err(e)
}

/// Text speichern (mode replace/force/copy wie textfile::save): Hilfsdatei daneben ganz schreiben, dann die alte Datei
/// beiseite, die neue an ihren Platz, die alte weg – klappt ein Schritt nicht, kommt die alte zurück.
pub async fn text_save(app: &AppHandle, path: &str, text: &str, expect: (u64, i64), mode: &str) -> Result<uf_core::textfile::Saved, String> {
    whole_save(app, path, uf_core::textfile::MAX, expect, mode, |cur, _| Ok(uf_core::textfile::encode_like(cur, text)?)).await
}

/// Dokument speichern (docfile.rs): Sicherung des bisherigen Inhalts im Datenordner dieses Geräts
pub async fn doc_save(app: &AppHandle, st: &uf_core::docfile::Store, path: &str, bytes: Vec<u8>, expect: (u64, i64), mode: &str) -> Result<uf_core::textfile::Saved, String> {
    uf_core::docfile::check(path.rsplit('/').next().unwrap_or_default(), &bytes).map_err(err)?;
    let copy = mode == "copy";
    let s = whole_save(app, path, uf_core::docfile::MAX, expect, mode, |cur, stamp| {
        if !copy {
            st.keep(path, cur, stamp)?;
        }
        Ok(bytes)
    })
    .await?;
    if !s.conflict && !copy {
        // gespeichert ist gespeichert, auch wenn sich der neue Stand hier nicht merken lässt
        let _ = st.done(path, (s.size, s.mtime));
    }
    Ok(s)
}

/// gesicherte Fassung zurückholen (docfile.rs)
pub async fn doc_restore(app: &AppHandle, st: &uf_core::docfile::Store, path: &str, expect: (u64, i64)) -> Result<uf_core::textfile::Saved, String> {
    let s = whole_save(app, path, uf_core::docfile::MAX, expect, "replace", |cur, stamp| st.swap_out(path, cur, stamp)).await?;
    if !s.conflict {
        let _ = st.swap_done(path, (s.size, s.mtime));
    }
    Ok(s)
}

/// gemeinsamer Weg: lesen, Konflikt prüfen, neuen Inhalt aus dem bisherigen bilden (make), sicher ersetzen
async fn whole_save(app: &AppHandle, path: &str, max: u64, expect: (u64, i64), mode: &str, make: impl FnOnce(&[u8], (u64, i64)) -> anyhow::Result<Vec<u8>>) -> Result<uf_core::textfile::Saved, String> {
    let (id, p) = split(path)?;
    let mut got = whole_read(app, path, max).await;
    if matches!(&got, Err(e) if e == NOT_FOUND) && heal_file(app, path, false).await {
        got = whole_read(app, path, max).await;
    }
    let (cur, size, mtime) = match got {
        // inzwischen gelöscht oder umbenannt: nur noch als Kopie
        Err(e) if e == NOT_FOUND && mode == "copy" => (Vec::new(), 0, 0),
        Err(e) if e == NOT_FOUND => return Ok(uf_core::textfile::Saved::gone(path)),
        r => r.map_err(no_write)?,
    };
    if mode == "replace" && (size, mtime) != expect {
        return Ok(uf_core::textfile::Saved { conflict: true, path: path.into(), size, mtime, gone: false });
    }
    if mode != "copy" {
        // „Nur lesen“ an der Datei: Umbenennen ginge trotzdem
        let info = with_conn!(app, &id, |c| c.client.stat(&mut c.tree, &p).await)?;
        if info.attributes.contains(smb2::FileAttributes::READONLY) {
            return Err(NO_WRITE.into());
        }
        // Samba meldet fehlende Dateirechte nicht als „Nur lesen“: zum Schreiben öffnen, ohne etwas zu ändern
        with_conn!(app, &id, |c| match c.tree.open_file_readwrite(c.client.connection_mut(), &p).await {
            Ok((h, _)) => c.tree.close_handle(c.client.connection_mut(), h).await,
            Err(e) => Err(e),
        })
        .map_err(no_write)?;
    }
    let bytes = make(&cur, (size, mtime)).map_err(|e| e.to_string())?;
    let fs = Smb { app, id: &id };
    let target = if mode == "copy" {
        let (dir, name) = dir_name(&p);
        fresh(&fs, &dir, &name, &bytes).await.map_err(no_write)?
    } else {
        forget_readers(path).await;
        swap(&fs, &p, &bytes).await.map_err(no_write)?;
        p.clone()
    };
    let info = with_conn!(app, &id, |c| c.client.stat(&mut c.tree, &target).await)?;
    Ok(uf_core::textfile::Saved { conflict: false, path: format!("smb:{id}:/{target}"), size: info.size, mtime: ms(info.modified), gone: false })
}

// ---------- sicher austauschen ----------
// .<name>.uf-part = wird gerade geschrieben (unvollständig), .<name>.uf-speichern = neue Fassung, vollständig,
// .<name>.uf-alt = bisherige Datei, solange die neue an ihren Platz kommt. Bricht die Verbindung dazwischen ab, holt
// heal() die bisherige Datei beim nächsten Zugriff zurück; überschrieben oder still gelöscht wird dabei nichts.
trait Files: Sync {
    fn names(&self, dir: &str) -> impl std::future::Future<Output = Result<Vec<String>, String>> + Send;
    fn read(&self, p: &str) -> impl std::future::Future<Output = Result<Vec<u8>, String>> + Send;
    /// neu anlegen, nie überschreiben
    fn write(&self, p: &str, bytes: &[u8]) -> impl std::future::Future<Output = Result<(), String>> + Send;
    /// umbenennen, nie überschreiben
    fn rename(&self, from: &str, to: &str) -> impl std::future::Future<Output = Result<(), String>> + Send;
    fn delete(&self, p: &str) -> impl std::future::Future<Output = Result<(), String>> + Send;
}
struct Smb<'a> {
    app: &'a AppHandle,
    id: &'a str,
}
impl Files for Smb<'_> {
    async fn names(&self, dir: &str) -> Result<Vec<String>, String> {
        let e = with_conn!(self.app, self.id, |c| c.client.list_directory(&mut c.tree, dir).await)?;
        Ok(e.into_iter().map(|e| e.name).collect())
    }
    async fn read(&self, p: &str) -> Result<Vec<u8>, String> {
        Ok(whole_read(self.app, &format!("smb:{}:/{p}", self.id), uf_core::docfile::MAX).await?.0)
    }
    async fn write(&self, p: &str, bytes: &[u8]) -> Result<(), String> {
        write_new(self.app, self.id, p, bytes).await
    }
    async fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        with_conn!(self.app, self.id, |c| c.client.rename(&c.tree, from, to).await)
    }
    async fn delete(&self, p: &str) -> Result<(), String> {
        with_conn!(self.app, self.id, |c| c.client.delete_file(&c.tree, p).await)
    }
}

/// Austauschen und Zurückholen nie gleichzeitig
static SWAP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn dir_name(p: &str) -> (String, String) {
    p.rsplit_once('/').map(|(d, n)| (d.to_string(), n.to_string())).unwrap_or_else(|| (String::new(), p.to_string()))
}
fn has(names: &[String], n: &str) -> bool {
    let n = n.to_lowercase();
    names.iter().any(|x| x.to_lowercase() == n)
}
fn free_copy(names: &[String], name: &str) -> String {
    uf_core::textfile::copy_name(name, |c| has(names, c))
}
fn old_name(name: &str) -> String {
    format!(".{name}.uf-alt")
}
/// Dateien, von denen nur noch die beiseite gelegte Fassung da ist
fn stranded(names: &[String]) -> Vec<String> {
    names.iter().filter_map(|n| n.strip_prefix('.')?.strip_suffix(".uf-alt")).filter(|n| !n.is_empty() && !has(names, n)).map(String::from).collect()
}

/// nach einem Abbruch: bisherige Datei(en) im Ordner zurückholen. only = nur diese; copy = eine dabei liegen gebliebene
/// neue Fassung als „… (Kopie)“ sichtbar machen. true = etwas zurückgeholt.
async fn heal<F: Files>(fs: &F, dir: &str, only: Option<&str>, copy: bool) -> Result<bool, String> {
    let _g = SWAP.lock().await;
    let mut names = fs.names(dir).await?;
    let mut any = false;
    for n in stranded(&names) {
        if only.is_some_and(|o| o.to_lowercase() != n.to_lowercase()) {
            continue;
        }
        if let Err(e) = fs.rename(&join(dir, &old_name(&n)), &join(dir, &n)).await {
            uf_core::uflog!("netz", "abgebrochenes Speichern: Zurückholen ging nicht: {e}");
            continue;
        }
        any = true;
        uf_core::uflog!("netz", "abgebrochenes Speichern: bisherige Datei zurückgeholt");
        let tmp = uf_core::textfile::tmp_name(&n);
        if copy && has(&names, &tmp) {
            let c = free_copy(&names, &n);
            if fs.rename(&join(dir, &tmp), &join(dir, &c)).await.is_ok() {
                names.push(c);
            }
        }
        names.push(n);
    }
    Ok(any)
}
async fn heal_file(app: &AppHandle, path: &str, copy: bool) -> bool {
    let Ok((id, p)) = split(path) else { return false };
    let (dir, name) = dir_name(&p);
    heal(&Smb { app, id: &id }, &dir, Some(&name), copy).await.unwrap_or(false)
}

/// p (vorhanden) durch bytes ersetzen
async fn swap<F: Files>(fs: &F, p: &str, bytes: &[u8]) -> Result<(), String> {
    let _g = SWAP.lock().await;
    let (dir, name) = dir_name(p);
    let at = |n: &str| join(&dir, n);
    let (tmp_n, old_n, part_n) = (uf_core::textfile::tmp_name(&name), old_name(&name), format!(".{name}.uf-part"));
    let mut names = fs.names(&dir).await?;
    // Reste eines früheren Abbruchs: gleicher Inhalt wie jetzt kann weg, alles andere wird eine sichtbare Kopie
    for n in [&tmp_n, &old_n] {
        if !has(&names, n) {
            continue;
        }
        if fs.read(&at(n)).await? == bytes {
            fs.delete(&at(n)).await?;
        } else {
            let c = free_copy(&names, &name);
            fs.rename(&at(n), &at(&c)).await?;
            names.push(c);
        }
    }
    if has(&names, &part_n) {
        fs.delete(&at(&part_n)).await?;
    }
    if let Err(e) = fs.write(&at(&part_n), bytes).await {
        let _ = fs.delete(&at(&part_n)).await;
        return Err(e);
    }
    let r = async {
        fs.rename(&at(&part_n), &at(&tmp_n)).await?;
        fs.rename(p, &at(&old_n)).await?;
        fs.rename(&at(&tmp_n), p).await
    }
    .await;
    if let Err(e) = r {
        // nachsehen, wie weit es wirklich kam (die Antwort kann verloren gegangen sein)
        let Ok(now) = fs.names(&dir).await else { return Err(e) };
        let done = has(&now, &name) && has(&now, &old_n) && !has(&now, &tmp_n) && !has(&now, &part_n);
        if !done {
            let back = has(&now, &name) || (has(&now, &old_n) && fs.rename(&at(&old_n), p).await.is_ok());
            if back {
                // die Änderung ist noch offen, der Aufrufer meldet den Fehler
                for n in [&tmp_n, &part_n] {
                    if has(&now, n) {
                        let _ = fs.delete(&at(n)).await;
                    }
                }
            }
            return Err(e);
        }
    }
    let _ = fs.delete(&at(&old_n)).await;
    Ok(())
}

/// bytes als „<name> (Kopie)“ daneben, erst ganz geschrieben unter ihrem Namen sichtbar; Antwort: Pfad
async fn fresh<F: Files>(fs: &F, dir: &str, name: &str, bytes: &[u8]) -> Result<String, String> {
    let _g = SWAP.lock().await;
    let have = fs.names(dir).await?;
    let n = free_copy(&have, name);
    let (t, part_n) = (join(dir, &n), format!(".{n}.uf-part"));
    let part = join(dir, &part_n);
    if has(&have, &part_n) {
        fs.delete(&part).await?;
    }
    let mut r = fs.write(&part, bytes).await;
    if r.is_ok() {
        r = fs.rename(&part, &t).await;
        if r.is_err() {
            // die Antwort kann verloren gegangen sein
            if let Ok(now) = fs.names(dir).await {
                if has(&now, &n) && !has(&now, &part_n) {
                    return Ok(t);
                }
            }
        }
    }
    if let Err(e) = r {
        let _ = fs.delete(&part).await;
        return Err(e);
    }
    Ok(t)
}

/// neue leere Textdatei im Ordner dir (freier Name); Antwort: Pfad
pub async fn text_new(app: &AppHandle, dir: &str, name: &str) -> Result<String, String> {
    let (id, d) = split(dir)?;
    let base = if name.trim().is_empty() { "Neue Textdatei.txt".to_string() } else { uf_core::fileman::valid_name(name).map_err(err)? };
    let n = free_name(app, &id, &d, &base).await?;
    let t = join(&d, &n);
    write_new(app, &id, &t, &[]).await.map_err(no_write)?;
    Ok(format!("smb:{id}:/{t}"))
}

fn cache_dir(app: &AppHandle) -> PathBuf {
    let d = app.path().app_cache_dir().unwrap_or_else(|_| std::env::temp_dir()).join("uf-net");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Datei ansehen („Öffnen mit …“) bzw. teilen: erst in den Zwischenspeicher der App holen
#[uf_cmd::command]
pub async fn net_open(app: AppHandle, path: String, share: Option<bool>) -> R<()> {
    let (id, p) = split(&path)?;
    let name = p.rsplit('/').next().unwrap_or("datei").to_string();
    let dir = cache_dir(&app);
    // alte Kopien weg (höchstens die letzten)
    if let Ok(rd) = std::fs::read_dir(&dir) {
        let mut v: Vec<_> = rd.flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
        v.sort();
        for (_, x) in v.iter().rev().skip(5) {
            let _ = std::fs::remove_file(x);
        }
    }
    let dst = dir.join(&name);
    fetch_to(&app, &id, &p, &dst, false).await?;
    if share.unwrap_or(false) {
        crate::platform::share(&[dst.to_string_lossy().to_string()], &name)
    } else {
        crate::platform::open(&dst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// M27: dasselbe Laufwerk nicht zweimal; Ändern des bestehenden und anderer Benutzer gehen
    #[test]
    fn duplicate_drive() {
        let d = |id: &str, host: &str, share: &str, user: &str| Drive { id: id.into(), name: format!("{share} ({host})"), host: host.into(), share: share.into(), user: user.into() };
        let have = vec![d("a", "192.168.1.53", "Smb Tour", "smb-test")];
        assert!(dup(&have, None, "192.168.1.53", "smb tour", "SMB-Test").is_some(), "gleich, nur Groß/klein");
        assert!(dup(&have, None, "192.168.1.53", "/Smb Tour/", "smb-test").is_some(), "mit Schrägstrichen");
        assert!(dup(&have, Some("a"), "192.168.1.53", "Smb Tour", "smb-test").is_none(), "eigenes Ändern");
        assert!(dup(&have, None, "192.168.1.53", "Smb Tour", "anna").is_none(), "anderer Benutzer");
        assert!(dup(&have, None, "nas", "Smb Tour", "smb-test").is_none(), "anderer Server");
    }

    /// Ordner im Speicher; ab Schritt cut ist die Verbindung weg (landed: der Schritt kam noch an, nur die Antwort nicht)
    #[derive(Default)]
    struct Mem {
        f: Mutex<std::collections::BTreeMap<String, Vec<u8>>>,
        step: std::sync::atomic::AtomicUsize,
        cut: Option<usize>,
        once: bool,
        landed: bool,
    }
    impl Mem {
        fn op<T>(&self, f: impl FnOnce(&mut std::collections::BTreeMap<String, Vec<u8>>) -> Result<T, String>) -> Result<T, String> {
            let k = self.step.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let lost = self.cut.is_some_and(|c| if self.once { k == c } else { k >= c });
            if lost && !(self.landed && Some(k) == self.cut) {
                return Err("weg".into());
            }
            let r = f(&mut self.f.lock());
            if lost { Err("weg".into()) } else { r }
        }
        fn get(&self, n: &str) -> Option<Vec<u8>> {
            self.f.lock().get(n).cloned()
        }
    }
    impl Files for Mem {
        async fn names(&self, _: &str) -> Result<Vec<String>, String> {
            self.op(|f| Ok(f.keys().cloned().collect()))
        }
        async fn read(&self, p: &str) -> Result<Vec<u8>, String> {
            self.op(|f| f.get(p).cloned().ok_or(NOT_FOUND.into()))
        }
        async fn write(&self, p: &str, b: &[u8]) -> Result<(), String> {
            self.op(|f| if f.contains_key(p) { Err("da".into()) } else { f.insert(p.into(), b.into()); Ok(()) })
        }
        async fn rename(&self, a: &str, b: &str) -> Result<(), String> {
            self.op(|f| {
                if f.contains_key(b) {
                    return Err("da".into());
                }
                let v = f.remove(a).ok_or(NOT_FOUND)?;
                f.insert(b.into(), v);
                Ok(())
            })
        }
        async fn delete(&self, p: &str) -> Result<(), String> {
            self.op(|f| f.remove(p).map(|_| ()).ok_or(NOT_FOUND.into()))
        }
    }

    /// Abbruch an jeder Stelle: nach dem nächsten Zugriff ist die Datei da, mit alter oder neuer Fassung
    #[test]
    fn swap_abort_anywhere() {
        crate::async_runtime::block_on(async {
            let (mut healed, mut fine) = (0, 0);
            for cut in 0..14 {
                for (once, landed) in [(false, false), (false, true), (true, false), (true, true)] {
                    let mut m = Mem { cut: Some(cut), once, landed, ..Default::default() };
                    m.f.lock().insert("v.docx".into(), b"alt".to_vec());
                    let r = swap(&m, "v.docx", b"neu").await;
                    m.cut = None;
                    let ctx = format!("cut {cut} once {once} landed {landed}: {r:?} {:?}", m.f.lock());
                    let gone = m.get("v.docx").is_none();
                    assert_eq!(heal(&m, "", None, true).await.unwrap(), gone, "{ctx}");
                    let now = m.get("v.docx");
                    if r.is_ok() {
                        fine += 1;
                        assert_eq!(now.as_deref(), Some(&b"neu"[..]), "{ctx}");
                    } else {
                        assert!(now.as_deref() == Some(b"alt") || now.as_deref() == Some(b"neu"), "{ctx}");
                    }
                    if gone {
                        healed += 1;
                        assert_eq!(m.get("v (Kopie).docx").as_deref(), Some(&b"neu"[..]), "neue Fassung bleibt sichtbar, {ctx}");
                    }
                    swap(&m, "v.docx", b"neu2").await.unwrap();
                    assert_eq!(m.get("v.docx").as_deref(), Some(&b"neu2"[..]), "{ctx}");
                    assert!(!m.f.lock().keys().any(|k| k.starts_with('.')), "keine Reste, {ctx}");
                }
            }
            assert!(healed > 0 && fine > 0);
        });
    }

    /// Kopie: bricht es irgendwo ab, liegt nie eine halbe Datei unter dem Namen der Kopie
    #[test]
    fn copy_abort_anywhere() {
        crate::async_runtime::block_on(async {
            for cut in 0..6 {
                for (once, landed) in [(false, false), (false, true), (true, false), (true, true)] {
                    let mut m = Mem { cut: Some(cut), once, landed, ..Default::default() };
                    m.f.lock().insert("v.docx".into(), b"alt".to_vec());
                    let r = fresh(&m, "", "v.docx", b"neu").await;
                    m.cut = None;
                    let ctx = format!("cut {cut} once {once} landed {landed}: {r:?} {:?}", m.f.lock());
                    assert_eq!(m.get("v.docx").as_deref(), Some(&b"alt"[..]), "{ctx}");
                    let c = m.get("v (Kopie).docx");
                    assert!(c.is_none() || c.as_deref() == Some(b"neu"), "{ctx}");
                    assert!(r.is_err() || c.is_some(), "{ctx}");
                    let t = fresh(&m, "", "v.docx", b"neu2").await.unwrap();
                    assert_eq!(m.get(&t).as_deref(), Some(&b"neu2"[..]), "{ctx}");
                    assert!(!m.f.lock().keys().any(|k| k.starts_with('.')), "keine Reste, {ctx}");
                }
            }
        });
    }

    #[test]
    fn clear_messages() {
        let p = |s| smb2::Error::Protocol { status: s, command: smb2::types::Command::Create };
        use smb2::types::status::NtStatus as N;
        for (s, want) in [
            (N::SHARING_VIOLATION, "Die Datei ist gerade in einem anderen Programm geöffnet. Nichts gespeichert."),
            (N::DISK_FULL, "Der Speicherplatz ist voll. Nichts gespeichert."),
            (N(0xC000_0044), "Der Speicherplatz ist voll. Nichts gespeichert."),
            (N(0xC000_00A2), "Das Netzlaufwerk ist schreibgeschützt. Nichts gespeichert."),
            (N::ACCESS_DENIED, NO_WRITE),
            (N(0xC000_0185), "Das Netzlaufwerk meldet einen Fehler. Bitte noch einmal versuchen."),
        ] {
            assert_eq!(no_write(nice_op(&p(s))), want);
        }
    }

    #[test]
    fn leftovers_never_lost() {
        crate::async_runtime::block_on(async {
            let m = Mem::default();
            for (n, v) in [("v.docx", "jetzt"), (".v.docx.uf-alt", "einziges Original"), (".v.docx.uf-speichern", "fremd")] {
                m.f.lock().insert(n.into(), v.into());
            }
            assert!(!heal(&m, "", None, true).await.unwrap(), "vorhandene Datei bleibt");
            assert_eq!(m.get("v.docx").as_deref(), Some(&b"jetzt"[..]));
            swap(&m, "v.docx", b"neu").await.unwrap();
            let all: Vec<_> = m.f.lock().values().cloned().collect();
            assert!(all.contains(&b"einziges Original".to_vec()) && all.contains(&b"fremd".to_vec()) && all.len() == 3);
            // gleicher Inhalt: keine überflüssige Kopie
            m.f.lock().insert(".v.docx.uf-speichern".into(), b"neu3".to_vec());
            swap(&m, "v.docx", b"neu3").await.unwrap();
            assert_eq!(m.f.lock().len(), 3);
        });
    }
}