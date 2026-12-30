// Abgleich PC <-> Handy, Uebertragung: gekoppelte Geraete, Verschluesselung, Anfragen und Antworten.
// Der PC nimmt im eigenen WLAN Anfragen an (die App: src-tauri/src/syncnet.rs), das Handy fragt. Kein Internet,
// keine Cloud. Koppeln: der PC zeigt einen QR-Code mit seinen Adressen und einem zufaelligen Schluessel (32 Byte);
// das Handy meldet sich damit an, danach gilt dieser Schluessel nur zwischen genau diesen beiden Geraeten.
// Jede Nachricht ist mit ChaCha20-Poly1305 verschluesselt und gegen Aenderungen gesichert; die Art der Anfrage und
// die Geraetekennung gehen als zusaetzliche Daten mit ein (eine Nachricht laesst sich nicht fuer etwas anderes
// wiederverwenden). Fotos gehen in Stuecken; der PC prueft am Ende den Inhalts-Hash.
use crate::changes::{self, Change};
use crate::db;
use anyhow::{anyhow, bail, Result};
use base64::Engine;
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const PROTO: u32 = 1;
pub const PORT: u16 = 47833;
/// Groesse eines Stuecks beim Senden von Fotos/Videos
pub const CHUNK: usize = 4 * 1024 * 1024;

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::URL_SAFE_NO_PAD;

pub fn new_key() -> [u8; 32] {
    ChaCha20Poly1305::generate_key(&mut OsRng).into()
}

/// verschluesseln: Nonce (12) + Geheimtext; aad = Art der Anfrage + Geraet
pub fn seal(key: &[u8], aad: &str, plain: &[u8]) -> Result<Vec<u8>> {
    let c = ChaCha20Poly1305::new(Key::from_slice(key));
    let nonce = ChaCha20Poly1305::generate_nonce(&mut OsRng);
    let mut out = nonce.to_vec();
    out.extend(c.encrypt(&nonce, Payload { msg: plain, aad: aad.as_bytes() }).map_err(|_| anyhow!("Verschluesseln fehlgeschlagen"))?);
    Ok(out)
}

pub fn open(key: &[u8], aad: &str, data: &[u8]) -> Result<Vec<u8>> {
    if data.len() < 12 + 16 {
        bail!("Nachricht zu kurz");
    }
    let c = ChaCha20Poly1305::new(Key::from_slice(key));
    c.decrypt(Nonce::from_slice(&data[..12]), Payload { msg: &data[12..], aad: aad.as_bytes() })
        .map_err(|_| anyhow!("Nachricht ungueltig (falscher Schluessel oder veraendert)"))
}

// ---------- Einladung (QR-Code am PC) ----------
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Invite {
    pub v: u32,
    /// Adressen des PCs im WLAN (IPv4), Port
    pub hosts: Vec<String>,
    pub port: u16,
    /// Schluessel (Base64)
    pub key: String,
    /// Kennung und Name des PCs
    pub id: String,
    pub name: String,
}

impl Invite {
    /// Text im QR-Code
    pub fn to_text(&self) -> String {
        format!("unforget://pair?d={}", B64.encode(serde_json::to_vec(self).unwrap_or_default()))
    }
    /// aus dem gescannten Text (oder dem eingetippten Code)
    pub fn parse(s: &str) -> Result<Invite> {
        let d = s.trim().split("d=").nth(1).unwrap_or(s.trim());
        let inv: Invite = serde_json::from_slice(&B64.decode(d.trim()).map_err(|_| anyhow!("Kein Unforget-Code"))?)?;
        if inv.v != PROTO {
            bail!("Andere Version von Unforget – bitte beide Geraete aktualisieren");
        }
        Ok(inv)
    }
    pub fn key_bytes(&self) -> Result<Vec<u8>> {
        let k = B64.decode(&self.key)?;
        if k.len() != 32 {
            bail!("Schluessel ungueltig");
        }
        Ok(k)
    }
}

pub fn b64(k: &[u8]) -> String {
    B64.encode(k)
}

// ---------- gekoppelte Geraete ----------
#[derive(Serialize, Debug, Clone)]
pub struct Peer {
    pub device: String,
    /// angezeigter Name: eigener Name (alias) oder der Name, den das Geraet selbst meldet
    pub name: String,
    /// Name, den das Geraet selbst meldet
    pub own_name: String,
    /// eigener Name fuer dieses Geraet (nur hier)
    pub alias: Option<String>,
    pub role: String,
    /// mine | other (wessen Geraet)
    pub owner: String,
    pub addr: Option<String>,
    pub added: i64,
    pub seen: Option<i64>,
    pub pulled_seq: i64,
    pub pushed_seq: i64,
    /// gekoppelt (Schluessel da); „Nur trennen“ (unpair.rs) laesst den Eintrag ohne Schluessel stehen
    pub paired: bool,
}

pub fn peers(c: &Connection) -> Result<Vec<Peer>> {
    let mut s = c.prepare("SELECT device, COALESCE(NULLIF(alias,''), name), name, alias, role, owner, addr, added, seen, pulled_seq, pushed_seq, length(key) > 0 FROM peer ORDER BY added")?;
    let v = s
        .query_map([], |r| {
            Ok(Peer {
                device: r.get(0)?,
                name: r.get(1)?,
                own_name: r.get(2)?,
                alias: r.get(3)?,
                role: r.get(4)?,
                owner: r.get(5)?,
                addr: r.get(6)?,
                added: r.get(7)?,
                seen: r.get(8)?,
                pulled_seq: r.get(9)?,
                pushed_seq: r.get(10)?,
                paired: r.get(11)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

pub fn peer(c: &Connection, device: &str) -> Result<Option<Peer>> {
    Ok(peers(c)?.into_iter().find(|p| p.device == device))
}

/// Neu koppeln (oder erneut): owner = mine | other. Ein schon bekanntes Geraet behaelt eigenen Namen und Fotoordner.
pub fn add_peer(c: &Connection, device: &str, name: &str, role: &str, key: &[u8], addr: Option<&str>, owner: &str) -> Result<()> {
    let owner = if owner == "other" { "other" } else { "mine" };
    c.execute(
        "INSERT INTO peer(device, name, role, key, addr, added, owner) VALUES(?1,?2,?3,?4,?5,?6,?7)
         ON CONFLICT(device) DO UPDATE SET name=?2, role=?3, key=?4, addr=COALESCE(?5, addr), owner=?7",
        params![device, name, role, key, addr, db::now_ms(), owner],
    )?;
    Ok(())
}

/// Name, den das andere Geraet beim Abgleich meldet (der eigene Name dafuer bleibt)
pub fn set_own_name(c: &Connection, device: &str, name: Option<&str>) -> Result<()> {
    if let Some(n) = name.map(str::trim).filter(|n| !n.is_empty()) {
        c.execute("UPDATE peer SET name=?2 WHERE device=?1", params![device, n])?;
    }
    Ok(())
}

/// Wessen Geraet (mine | other) – spaeter in der Liste aenderbar
pub fn set_owner(c: &Connection, device: &str, owner: &str) -> Result<()> {
    let owner = if owner == "other" { "other" } else { "mine" };
    c.execute("UPDATE peer SET owner=?2 WHERE device=?1", params![device, owner])?;
    // schon gesicherte Fotos dieses Geraets gehoeren mit dazu (share::refresh_area zeigt/versteckt sie)
    c.execute("UPDATE received SET owner=?2 WHERE device=?1", params![device, owner])?;
    Ok(())
}

/// Eigener Name fuer ein gekoppeltes Geraet (nur hier; leer = wieder den gemeldeten Namen zeigen)
pub fn set_alias(c: &Connection, device: &str, alias: &str) -> Result<()> {
    let a = alias.trim();
    c.execute("UPDATE peer SET alias=?2 WHERE device=?1", params![device, if a.is_empty() { None } else { Some(a) }])?;
    Ok(())
}

/// Ordner der Fotosicherung fuer ein Geraet: beim ersten Foto aus dem Namen festgelegt, danach fest
/// (Umbenennen aendert den Ordner nicht, die Zuordnung laeuft ueber die Geraetekennung)
pub fn peer_folder(c: &Connection, device: &str) -> Result<String> {
    let (folder, name): (Option<String>, String) = c.query_row("SELECT folder, COALESCE(NULLIF(alias,''), name) FROM peer WHERE device=?", [device], |r| Ok((r.get(0)?, r.get(1)?)))?;
    if let Some(f) = folder.filter(|f| !f.trim().is_empty()) {
        return Ok(f);
    }
    c.execute("UPDATE peer SET folder=?2 WHERE device=?1", params![device, name])?;
    Ok(name)
}

pub fn remove_peer(c: &Connection, device: &str) -> Result<()> {
    c.execute("DELETE FROM peer WHERE device=?", [device])?;
    Ok(())
}

pub fn peer_key(c: &Connection, device: &str) -> Result<Option<Vec<u8>>> {
    Ok(c.query_row("SELECT key FROM peer WHERE device=? AND length(key) > 0", [device], |r| r.get(0)).optional()?)
}

pub fn set_seen(c: &Connection, device: &str, addr: Option<&str>) -> Result<()> {
    c.execute("UPDATE peer SET seen=?2, addr=COALESCE(?3, addr) WHERE device=?1", params![device, db::now_ms(), addr])?;
    Ok(())
}

pub fn set_seqs(c: &Connection, device: &str, pulled: Option<i64>, pushed: Option<i64>) -> Result<()> {
    if let Some(p) = pulled {
        c.execute("UPDATE peer SET pulled_seq=MAX(pulled_seq, ?2) WHERE device=?1", params![device, p])?;
    }
    if let Some(p) = pushed {
        c.execute("UPDATE peer SET pushed_seq=MAX(pushed_seq, ?2) WHERE device=?1", params![device, p])?;
    }
    Ok(())
}

/// Name dieses Geraets (Einstellung deviceName, sonst Rechnername bzw. „Handy“)
pub fn my_name(c: &Connection) -> Result<String> {
    if let Some(n) = db::setting_get(c, "deviceName")?.and_then(|v| v.as_str().map(String::from)).filter(|s| !s.trim().is_empty()) {
        return Ok(n);
    }
    // Windows: Rechnername; Linux (Server): Hostname – sonst hiesse jeder Server am Handy nur „PC“
    let host = std::env::var("COMPUTERNAME").ok().or_else(|| {
        if cfg!(target_os = "linux") {
            std::env::var("HOSTNAME").ok().or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        } else {
            None
        }
    });
    let host = host.map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && s != "localhost");
    Ok(host.unwrap_or_else(|| if !cfg!(target_os = "android") { "PC".into() } else if db::lang_en(c) { "Phone".into() } else { "Handy".into() }))
}

// ---------- Versionsabgleich (0.4.0, M08) ----------
/// Stufe der Funktionen auf der Leitung. Erhoehen, sobald die Gegenseite etwas Neues koennen muss.
/// 0 = vor der 0.4.0-Freigabe (schickt kein AppInfo); 1 = 0.4.0: Dateien fremder Orte mit Vorschaubildern und
/// Textdateien (fm thumb/textget/textput/textnew, get mit len), Vorschaubilder des Handys als Ort am PC
/// 2 = Word-/odt-Dateien fremder Orte bearbeiten (fm docstat/docput/docback)
pub const FEATURES: u32 = 2;

/// Was fuer eine App der Absender ist. Aeltere Staende (0.3.x, fruehe 0.4-Builds) schicken nichts = aelter.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct AppInfo {
    pub version: String,
    pub features: u32,
    /// Commit und Baudatum, nur zum Anzeigen („Über“)
    #[serde(default)]
    pub build: String,
}

fn semver(v: &str) -> (u64, u64, u64) {
    let mut it = v.split(['+', '-']).next().unwrap_or("").split('.').map(|x| x.trim().parse::<u64>().unwrap_or(0));
    (it.next().unwrap_or(0), it.next().unwrap_or(0), it.next().unwrap_or(0))
}

/// Gegenseite im Vergleich zu mir: Less = aelter (auch: schickt gar nichts), Greater = neuer. Erst die Versionsnummer,
/// bei gleicher Nummer die Funktionsstufe (fruehe Builds derselben Nummer).
pub fn compare(mine: &AppInfo, peer: Option<&AppInfo>) -> std::cmp::Ordering {
    match peer {
        None => std::cmp::Ordering::Less,
        Some(p) => (semver(&p.version), p.features).cmp(&(semver(&mine.version), mine.features)),
    }
}

/// gemerkt je Geraet: None = seit dieser Version noch kein Austausch; Some(None) = Gegenseite schickt nichts (alt)
pub fn peer_app(c: &Connection, device: &str) -> Result<Option<Option<AppInfo>>> {
    Ok(crate::db::setting_get(c, &format!("peerApp:{device}"))?.map(|v| serde_json::from_value(v).ok()))
}

pub fn set_peer_app(c: &Connection, device: &str, app: Option<&AppInfo>) -> Result<()> {
    crate::db::setting_set(c, &format!("peerApp:{device}"), &serde_json::to_value(app)?)
}

// ---------- Anfragen (Inhalt jeweils JSON, verschluesselt) ----------
#[derive(Serialize, Deserialize, Debug)]
pub struct Hello {
    pub v: u32,
    pub device: String,
    pub name: String,
    /// Antwort des PCs beim Koppeln: wessen Geraet das Handy ist (mine | other). Fehlt bei 0.1.10 = mine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// App-Version (ab 0.4.0)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<AppInfo>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Pull {
    pub since: i64,
    /// aktueller Name des fragenden Geraets (ab 0.1.11; aeltere schicken ihn nicht)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// wie das Handy Fotos sendet: charging | always | off (ab 0.1.14; aeltere PCs lassen das Feld aus)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photos_when: Option<String>,
    /// App-Version des Handys (ab 0.4.0)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<AppInfo>,
}
#[derive(Serialize, Deserialize, Debug)]
pub struct Changes {
    pub changes: Vec<ChangeW>,
    /// hoechster Stand des Absenders, bis zu dem die Liste vollstaendig ist
    pub upto: i64,
    /// aktueller Name des Absenders (ab 0.1.11)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// was der Absender ist: "pc" | "server" (ab 0.4; das Handy nennt das Ziel dann richtig: „Am Server ‚NAS‘“)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// App-Version des Absenders (ab 0.4.0; in der Antwort auf pull)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<AppInfo>,
}

/// Aenderung auf der Leitung (Change hat kein Deserialize, damit der Kern unveraendert bleibt)
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ChangeW {
    pub seq: i64,
    pub at: i64,
    pub device: String,
    pub kind: String,
    pub key: String,
    pub value: Option<serde_json::Value>,
}
impl From<Change> for ChangeW {
    fn from(c: Change) -> Self {
        ChangeW { seq: c.seq, at: c.at, device: c.device, kind: c.kind, key: c.key, value: c.value }
    }
}
impl From<ChangeW> for Change {
    fn from(c: ChangeW) -> Self {
        Change { seq: c.seq, at: c.at, device: c.device, kind: c.kind, key: c.key, value: c.value }
    }
}

/// eigene Aenderungen ab seq (hoechstens n, aelteste zuerst)
pub fn outgoing(c: &Connection, since: i64, n: usize) -> Result<Changes> {
    let all = changes::since(c, since)?;
    let part: Vec<ChangeW> = all.into_iter().take(n).map(Into::into).collect();
    let upto = part.last().map(|x| x.seq).unwrap_or(since);
    Ok(Changes { changes: part, upto, name: None, kind: None, app: None })
}

/// Foto eines geteilten Albums holen (Empfaenger fragt, ab 0.1.11): Stueck ab offset
#[derive(Serialize, Deserialize, Debug)]
pub struct Get {
    pub hash: String,
    pub offset: u64,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Have {
    pub hashes: Vec<String>,
}
#[derive(Serialize, Deserialize, Debug)]
pub struct Missing {
    pub missing: Vec<String>,
    /// 1.2.2: ein Sicherungsziel dieses Handys (Fotos oder eine seiner Regeln) ist am PC/Server nicht zu finden – das
    /// Handy pausiert die Dateien und sagt es (freiwilliges Feld, ein älteres Handy bzw. ein älterer PC übergeht es)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lost: bool,
}

/// 1.2.2: Ist ein Sicherungsziel dieses Handys gerade verloren (Liste syncTargetLost: Fotos, oder eine seiner Regeln)?
/// Neu geprüft (Laufwerk wieder da -> Hinweis weg): das pausierte Handy fragt sonst nichts an, was ihn löschen würde.
/// Kostet nur etwas, wenn die Liste nicht leer ist.
pub fn target_lost(c: &Connection, device: &str) -> bool {
    crate::synctarget::recheck(c).unwrap_or_default().iter().any(|l| l.kind == "photos" || (l.kind == "rule" && l.device == device))
}

/// Online-Ortsnamen (geocache) zwischen eigenen Geraeten (ab 0.1.12, Anfrage „geo“): das Handy schickt seine,
/// der PC antwortet mit seinen. Aeltere PCs kennen die Anfrage nicht (Fehler, das Handy macht weiter),
/// aeltere Handys fragen nie. Nie an „Jemand anderes“.
#[derive(Serialize, Deserialize, Debug, Default)]
pub struct Geo {
    #[serde(default)]
    pub entries: Vec<(String, String)>,
}

/// Liegt ein Ort erreichbar da? Der Ordner selbst oder – falls er geloescht wurde – wenigstens ein Ordner darueber
/// (Laufwerk/Freigabe da). Ist gar nichts erreichbar (NAS aus, USB-Platte ab), ist der Ort unbekannt, nicht leer.
pub fn reachable(p: &Path) -> bool {
    p.exists() || p.ancestors().skip(1).any(|a| !a.as_os_str().is_empty() && a.exists())
}

/// Zielordner der Fotosicherung (Einstellung syncTarget), falls eingestellt
pub fn sync_target(c: &Connection) -> Result<Option<PathBuf>> {
    Ok(db::setting_get(c, "syncTarget")?.and_then(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from)))
}

/// Wie ein Foto (Hash) am PC liegt
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Here {
    /// eine Datei ist da (empfangen oder irgendwo in der Bibliothek)
    Present,
    /// liegt im Papierkorb von Unforget (absichtlich geloescht, nicht neu holen)
    Trash,
    /// eine Datei liegt in einem gerade nicht erreichbaren Bibliotheksordner (unbekannt -> nicht neu holen)
    Unknown,
    /// keine Datei am PC
    Missing,
}

/// Wo liegt dieses Foto am PC? Zaehlt nur, was es als Datei wirklich gibt (0.2.0: am PC Geloeschtes – im Explorer oder
/// im geleerten Papierkorb – kommt wieder, solange es am Handy liegt).
pub fn here(c: &Connection, hash: &str) -> Result<Here> {
    let in_trash: bool = c.prepare_cached("SELECT EXISTS(SELECT 1 FROM trash t JOIN asset a ON a.id=t.asset_id WHERE a.hash=?)")?.query_row([hash], |r| r.get(0))?;
    if in_trash {
        return Ok(Here::Trash);
    }
    let rec: Vec<String> = c.prepare_cached("SELECT path FROM received WHERE hash=? AND resend=0")?.query_map([hash], |r| r.get(0))?.collect::<Result<_, _>>()?;
    if rec.iter().any(|p| Path::new(p).is_file()) {
        return Ok(Here::Present);
    }
    let files: Vec<(String, String)> = c
        .prepare_cached("SELECT r.path, f.rel_path FROM asset a JOIN file f ON f.asset_id=a.id JOIN root r ON r.id=f.root_id WHERE a.hash=?")?
        .query_map([hash], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut unknown = false;
    for (root, rel) in &files {
        if crate::library::abs_path(root, rel).is_file() {
            return Ok(Here::Present);
        }
        // Ordner geloescht, Laufwerk da -> fehlt; Laufwerk/Freigabe selbst weg -> unbekannt
        if !reachable(Path::new(root)) {
            unknown = true;
        }
    }
    Ok(if unknown { Here::Unknown } else { Here::Missing })
}

/// 0.4 „Platz schaffen“: Datei am PC/Server, deren Inhalt nachweislich diese Prüfsumme hat (empfangen oder in der
/// Bibliothek; nicht im Papierkorb). Die Prüfsumme wird an der Datei selbst neu gerechnet. Mit Sichtbereich (Server):
/// nur Dateien, die das Konto sieht.
pub fn present_path(c: &Connection, hash: &str) -> Result<Option<PathBuf>> {
    if here(c, hash)? != Here::Present {
        return Ok(None);
    }
    let mut cands: Vec<PathBuf> = c.prepare_cached("SELECT path FROM received WHERE hash=? AND resend=0")?.query_map([hash], |r| r.get::<_, String>(0))?.filter_map(|x| x.ok()).map(PathBuf::from).collect();
    let files: Vec<(String, String)> = c
        .prepare_cached("SELECT r.path, f.rel_path FROM asset a JOIN file f ON f.asset_id=a.id JOIN root r ON r.id=f.root_id WHERE a.hash=?")?
        .query_map([hash], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    cands.extend(files.iter().map(|(root, rel)| crate::library::abs_path(root, rel)));
    let scope = crate::nas::current();
    for p in cands {
        if !p.is_file() || scope.as_ref().is_some_and(|s| !s.sees(&p.to_string_lossy(), false)) {
            continue;
        }
        if crate::hash::quick_hash(&p).map(|(h, _)| h == hash).unwrap_or(false) {
            return Ok(Some(p));
        }
    }
    Ok(None)
}

/// Fotos vom Handy, die der PC nicht (mehr) als Datei hat – auch wenn sie frueher schon kamen oder noch als Eintrag in
/// der Bibliothek stehen. Nicht: im Papierkorb von Unforget, in einem gerade nicht erreichbaren Bibliotheksordner.
/// Ist der Zielordner nicht erreichbar (NAS aus), fehlt nichts – sonst kaeme spaeter alles doppelt.
/// Ohne eingestellten Zielordner: wie bisher (was die Bibliothek kennt oder schon empfangen ist, fehlt nicht).
pub fn missing(c: &Connection, hashes: &[String]) -> Result<Vec<String>> {
    let Some(target) = sync_target(c)? else {
        let mut s = c.prepare_cached("SELECT EXISTS(SELECT 1 FROM asset WHERE hash=?1) OR EXISTS(SELECT 1 FROM received WHERE hash=?1)")?;
        let mut out = vec![];
        for h in hashes {
            if !s.query_row([h], |r| r.get::<_, bool>(0))? {
                out.push(h.clone());
            }
        }
        return Ok(out);
    };
    // 1.2.1: Ziel nicht erreichbar oder verloren (Ordner nach Umzug weg, nur die Freigabe darüber noch da) -> nichts,
    // sonst käme alles doppelt in einen neu angelegten Ordner
    if matches!(crate::synctarget::photos(c, &target)?, crate::synctarget::State::Lost | crate::synctarget::State::Away) {
        return Ok(vec![]);
    }
    let mut out = vec![];
    for h in hashes {
        if here(c, h)? == Here::Missing {
            out.push(h.clone());
        }
    }
    Ok(out)
}

/// „Jetzt prüfen“ (PC): Was kommt beim naechsten Abgleich wieder? Gezaehlt werden Fotos von eigenen Handys
/// (received) und Fotos, die in der Bibliothek ohne vorhandene Datei stehen.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Check {
    /// fehlen am PC – kommen beim naechsten Abgleich wieder, soweit sie noch am Handy liegen
    pub missing: usize,
    /// Groesse der fehlenden, soweit bekannt
    pub bytes: u64,
    /// empfangene Datei fehlt, das Foto liegt aber an anderer Stelle in der Bibliothek (nicht neu uebertragen)
    pub elsewhere: usize,
    /// im Papierkorb von Unforget (kommt nicht wieder)
    pub trash: usize,
    /// liegt in einem gerade nicht erreichbaren Bibliotheksordner (kommt nicht wieder)
    pub unknown: usize,
    #[serde(skip)]
    pub hashes: Vec<String>,
}

/// Zaehlen nach derselben Regel wie missing(). Ist der Zielordner nicht erreichbar, wird abgebrochen.
pub fn check_photos(c: &Connection) -> Result<Check> {
    let Some(target) = sync_target(c)? else { bail!("Kein Zielordner fuer Handyfotos eingestellt (Einstellungen → Abgleich)") };
    match crate::synctarget::photos(c, &target)? {
        crate::synctarget::State::Away => bail!("Zielordner nicht erreichbar – Laufwerk oder NAS verbunden?"),
        crate::synctarget::State::Lost => bail!("Sicherungsziel nicht gefunden – Laufwerk verbunden?"),
        _ => {}
    }
    // Kandidaten: empfangen von eigenen Geraeten (auch getrennten) + Fotos der Bibliothek ohne vorhandenen Datei-Eintrag
    let mut cand: Vec<(String, bool)> = c
        .prepare("SELECT hash, path FROM received WHERE owner='mine'")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .filter_map(|r| r.ok())
        .map(|(h, p)| (h, !Path::new(&p).is_file()))
        .collect();
    let mut seen: std::collections::HashSet<String> = cand.iter().map(|x| x.0.clone()).collect();
    let orphans: Vec<String> = c
        .prepare("SELECT hash FROM asset WHERE area='photos' AND NOT EXISTS(SELECT 1 FROM file f WHERE f.asset_id=asset.id)")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for h in orphans {
        if seen.insert(h.clone()) {
            cand.push((h, true));
        }
    }
    // Fotos aus Bibliotheksordnern im Zielordner (Handy-Sicherung): Datei weg (Ordner geloescht, Eintrag steht noch)
    let norm = |p: &str| p.replace('\\', "/").trim_end_matches('/').to_lowercase();
    let t = norm(&target.to_string_lossy());
    let in_target: Vec<(String, String, String)> = c
        .prepare("SELECT a.hash, r.path, f.rel_path FROM asset a JOIN file f ON f.asset_id=a.id JOIN root r ON r.id=f.root_id WHERE a.area='photos'")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
        .filter_map(|r| r.ok())
        .filter(|(_, root, _)| {
            let r = norm(root);
            r == t || r.starts_with(&format!("{t}/")) || t.starts_with(&format!("{r}/"))
        })
        .collect();
    for (h, root, rel) in in_target {
        let p = crate::library::abs_path(&root, &rel);
        if !p.is_file() && p.starts_with(&target) && seen.insert(h.clone()) {
            cand.push((h, true));
        }
    }
    let mut size = c.prepare("SELECT MAX(size) FROM asset WHERE hash=?")?;
    let mut ck = Check::default();
    for (hash, own_file_gone) in cand {
        match here(c, &hash)? {
            Here::Missing => {
                ck.missing += 1;
                ck.bytes += size.query_row([&hash], |r| r.get::<_, Option<i64>>(0))?.unwrap_or(0).max(0) as u64;
                ck.hashes.push(hash);
            }
            Here::Present if own_file_gone => ck.elsewhere += 1,
            Here::Trash => ck.trash += 1,
            Here::Unknown => ck.unknown += 1,
            Here::Present => {}
        }
    }
    Ok(ck)
}

/// Wie das Handy Fotos sendet (charging | always | off), aus seiner Abfrage (ab 0.1.14)
pub fn set_photos_when(c: &Connection, device: &str, when: Option<&str>) -> Result<()> {
    if let Some(w) = when.filter(|w| ["charging", "always", "off"].contains(w)) {
        c.execute("UPDATE peer SET photos_when=?2 WHERE device=?1", params![device, w])?;
    }
    Ok(())
}

pub fn photos_when(c: &Connection, device: &str) -> Result<Option<String>> {
    Ok(c.query_row("SELECT photos_when FROM peer WHERE device=?", [device], |r| r.get(0)).optional()?.flatten())
}

/// Kopf eines Stuecks (davor 4 Byte Laenge, danach die Bytes)
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Up {
    pub hash: String,
    pub name: String,
    /// Ordner am Handy relativ zur Wurzel (z. B. „DCIM/Camera“), fuer „wie am Handy“
    pub rel_dir: String,
    /// Aufnahmedatum (ms), fuer „Handy/JJJJ/MM“
    pub taken: i64,
    pub mtime: i64,
    pub total: u64,
    pub offset: u64,
    /// Foto fuer ein geteiltes Album (ab 0.1.11): kommt auch ohne eingestellten Zielordner an
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
}

pub fn pack_up(up: &Up, bytes: &[u8]) -> Result<Vec<u8>> {
    let head = serde_json::to_vec(up)?;
    let mut v = (head.len() as u32).to_le_bytes().to_vec();
    v.extend(head);
    v.extend_from_slice(bytes);
    Ok(v)
}
pub fn unpack_up(data: &[u8]) -> Result<(Up, &[u8])> {
    if data.len() < 4 {
        bail!("leer");
    }
    let n = u32::from_le_bytes(data[..4].try_into()?) as usize;
    if data.len() < 4 + n {
        bail!("Kopf unvollstaendig");
    }
    Ok((serde_json::from_slice(&data[4..4 + n])?, &data[4 + n..]))
}

/// Ersatz-Zielordner fuer Fotos geteilter Alben, wenn keine Sicherung eingestellt ist
pub fn default_target() -> PathBuf {
    std::env::var("USERPROFILE").map(|h| PathBuf::from(h).join("Pictures").join("Unforget")).unwrap_or_else(|_| std::env::temp_dir().join("Unforget"))
}

/// Datei-/Ordnername ohne Zeichen, die Windows nicht erlaubt
pub fn safe_name(s: &str) -> String {
    s.trim().chars().map(|ch| if "<>:\"|?*\\/".contains(ch) || ch.is_control() { '_' } else { ch }).collect::<String>().trim_end_matches(['.', ' ']).to_string()
}

/// Zielordner fuer Handyfotos: Einstellungen syncTarget (Ordner) und syncLayout ("date" = Handy/JJJJ/MM, "phone" = wie am Handy).
/// folder = fester Ordner des Geraets (peer_folder)
/// Ziel eines Handys ohne den Handy-Ordner: 0.4 die eigene Freigabe des Besitzers (Server, Konto), sonst der
/// Sicherungsordner (syncTarget). None = nichts eingestellt.
/// 1.2.6: zuerst ein festgehaltenes Ziel (phoneBase:<Gerät>, gesetzt, als die eigene Freigabe nachträglich markiert
/// oder aufgehoben wurde – ein bestätigtes Ziel wechselt nicht still).
pub fn base_of(c: &Connection, device: &str) -> Result<Option<PathBuf>> {
    if let Some(p) = db::setting_get(c, &format!("phoneBase:{device}"))?.and_then(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from)) {
        return Ok(Some(p));
    }
    if let Some(sh) = crate::nas::phone_owner(c, device)?.map(|a| crate::nas::personal_share(c, a)).transpose()?.flatten() {
        return Ok(Some(PathBuf::from(sh.path)));
    }
    sync_target(c)
}

/// Grundordner eines Handys: <Ziel>/<Handy-Ordner>
pub fn phone_base(c: &Connection, device: &str) -> Result<Option<PathBuf>> {
    Ok(base_of(c, device)?.map(|b| b.join(safe_name(&peer_folder(c, device).unwrap_or_default()))))
}

pub fn target_dir(c: &Connection, device: &str, up: &Up, folder: &str) -> Result<PathBuf> {
    let set = base_of(c, device)?;
    let base = match set {
        Some(b) => b,
        // Foto fuer ein geteiltes Album: auch ohne Zielordner (unter Bilder\Unforget)
        None if up.shared => default_target(),
        None => bail!("Kein Zielordner fuer Handyfotos eingestellt (Einstellungen → Abgleich)"),
    };
    // 1.2.5: nie in den Datenordner (Server: /var/lib/unforget auf der Systemplatte); Fotos geteilter Alben ausgenommen
    if !up.shared && crate::synctarget::in_data_dir(c, &base) {
        bail!(crate::synctarget::IN_DATA);
    }
    let layout = db::setting_get(c, "syncLayout")?.and_then(|v| v.as_str().map(String::from)).unwrap_or_else(|| "date".into());
    let safe = |s: &str| s.chars().map(|ch| if "<>:\"|?*\\".contains(ch) || ch.is_control() { '_' } else { ch }).collect::<String>();
    let dev = safe_name(folder);
    let mut p = base.join(if !dev.is_empty() { dev } else if db::lang_en(c) { "Phone".into() } else { "Handy".into() });
    if layout == "phone" {
        for part in up.rel_dir.split('/').filter(|x| !x.is_empty() && *x != "." && *x != "..") {
            p.push(safe(part));
        }
    } else {
        let d = chrono::DateTime::from_timestamp_millis(up.taken).unwrap_or_default().naive_utc();
        p.push(format!("{:04}", chrono::Datelike::year(&d)));
        p.push(format!("{:02}", chrono::Datelike::month(&d)));
    }
    Ok(p)
}

// ---------- Fotos senden (Handy) ----------
/// Ein Foto, das zum PC soll (aus der Bibliothek des Handys)
#[derive(Debug, Clone)]
pub struct PhotoItem {
    pub hash: String,
    pub path: PathBuf,
    pub name: String,
    pub rel_dir: String,
    pub taken: i64,
    pub mtime: i64,
    /// Groesse laut Bibliothek
    pub size: u64,
    pub shared: bool,
}

/// Fehler beim Senden eines Stuecks: Verbindung (PC weg, WLAN weg) -> aufhoeren und spaeter weitermachen;
/// abgelehnt (der PC hat geantwortet, will dieses Foto aber nicht) -> dieses Foto auslassen, weiter mit dem naechsten
#[derive(Debug)]
pub enum PostErr {
    Connection(String),
    Rejected(String),
}

/// Ein ausgelassenes Foto (Name nur fuer die Anzeige in der App, nie ins Protokoll)
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Skip {
    pub hash: String,
    pub name: String,
    /// missing | unreadable | rejected
    pub reason: String,
    #[serde(default)]
    pub detail: String,
    /// Stand der Datei beim Auslassen (erst wieder versuchen, wenn sie sich aendert)
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub mtime: i64,
    #[serde(default)]
    pub at: i64,
}

/// Ergebnis eines Sendelaufs
#[derive(Serialize, Deserialize, Debug, Default, Clone)]
pub struct UploadReport {
    pub sent: usize,
    pub skipped: Vec<Skip>,
    /// noch offen, weil das Ladekabel fehlt
    pub waiting: usize,
    /// aufgehoert wegen Verbindungsfehler (Text), Rest beim naechsten Abgleich
    pub stopped: Option<String>,
    /// noch offen insgesamt (nach Abbruch oder Warten)
    pub left: usize,
}

fn mtime_of(md: &std::fs::Metadata) -> i64 {
    md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Fotos der Reihe nach senden. Ein Foto, das fehlt, nicht lesbar ist oder vom PC abgelehnt wird, wird ausgelassen
/// (gezaehlt, Grund gemerkt) – der Lauf geht mit dem naechsten weiter. Nur bei Verbindungsfehlern wird aufgehoert
/// (stopped); was schon angekommen ist, fragt der naechste Abgleich nicht mehr an. Hat sich eine Datei seit dem
/// Einlesen geaendert (Groesse/Zeit anders), wird ihr Inhalts-Hash neu berechnet, sonst lehnte der PC sie ab.
/// go(i) vor jedem Foto: false = aufhoeren (z. B. Ladekabel abgezogen) -> waiting.
pub fn upload_photos(
    items: &[PhotoItem],
    go: &mut dyn FnMut(usize, &PhotoItem) -> bool,
    post: &mut dyn FnMut(&Up, &[u8]) -> std::result::Result<(), PostErr>,
    progress: &mut dyn FnMut(usize, usize),
) -> UploadReport {
    use std::io::Read;
    let mut rep = UploadReport::default();
    let skip = |rep: &mut UploadReport, it: &PhotoItem, reason: &str, detail: String, size: u64, mtime: i64| {
        rep.skipped.push(Skip { hash: it.hash.clone(), name: it.name.clone(), reason: reason.into(), detail, size, mtime, at: db::now_ms() });
    };
    for (i, it) in items.iter().enumerate() {
        if !go(i, it) {
            rep.waiting = items.len() - i;
            rep.left = rep.waiting;
            break;
        }
        progress(i, items.len());
        let md = match std::fs::metadata(&it.path) {
            Ok(m) if m.is_file() => m,
            Ok(m) => { skip(&mut rep, it, "unreadable", "keine Datei".into(), m.len(), mtime_of(&m)); continue; }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => { skip(&mut rep, it, "missing", String::new(), it.size, it.mtime); continue; }
            Err(e) => { skip(&mut rep, it, "unreadable", e.to_string(), it.size, it.mtime); continue; }
        };
        let (size, mtime) = (md.len(), mtime_of(&md));
        // seit dem Einlesen geaendert: Hash passt nicht mehr zum Inhalt -> neu berechnen (PC prueft ihn am Ende)
        let hash = if size != it.size || (it.mtime > 0 && mtime > 0 && (mtime - it.mtime).abs() > 2000) {
            match crate::hash::quick_hash(&it.path) {
                Ok((h, _)) => h,
                Err(e) => { skip(&mut rep, it, "unreadable", e.to_string(), size, mtime); continue; }
            }
        } else {
            it.hash.clone()
        };
        let mut f = match std::fs::File::open(&it.path) {
            Ok(f) => f,
            Err(e) => { skip(&mut rep, it, "unreadable", e.to_string(), size, mtime); continue; }
        };
        let mut off = 0u64;
        let mut buf = vec![0u8; CHUNK];
        let outcome: std::result::Result<(), (String, String)> = loop {
            // ein Stueck voll lesen (read liefert evtl. weniger)
            let mut n = 0;
            let r = loop {
                match f.read(&mut buf[n..]) {
                    Ok(0) => break Ok(()),
                    Ok(k) => { n += k; if n == buf.len() { break Ok(()); } }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => break Err(e),
                }
            };
            if let Err(e) = r {
                break Err(("unreadable".into(), e.to_string()));
            }
            let up = Up { hash: hash.clone(), name: it.name.clone(), rel_dir: it.rel_dir.clone(), taken: it.taken, mtime: it.mtime, total: size, offset: off, shared: it.shared };
            match post(&up, &buf[..n]) {
                Ok(()) => {}
                Err(PostErr::Rejected(m)) => break Err(("rejected".into(), m)),
                Err(PostErr::Connection(m)) => {
                    rep.stopped = Some(m);
                    break Ok(());
                }
            }
            off += n as u64;
            if n == 0 || off >= size {
                break Ok(());
            }
        };
        if rep.stopped.is_some() {
            rep.left = items.len() - i;
            break;
        }
        match outcome {
            Ok(()) => rep.sent += 1,
            Err((reason, detail)) => skip(&mut rep, it, &reason, detail, size, mtime),
        }
        progress(i + 1, items.len());
    }
    rep
}

/// Ausgelassene Fotos nicht bei jedem Abgleich neu versuchen: nur wenn sich die Datei geaendert hat (anderer Stand
/// beim naechsten Einlesen) – oder bei „abgelehnt“ (Grund am PC, z. B. Platte voll) nach einem Tag.
pub fn still_skipped(s: &Skip, it: &PhotoItem, now: i64) -> bool {
    if s.reason == "rejected" {
        return now - s.at < 24 * 3600 * 1000;
    }
    let (size, mtime) = std::fs::metadata(&it.path).map(|m| (m.len(), mtime_of(&m))).unwrap_or((it.size, it.mtime));
    s.size == size && s.mtime == mtime
}

/// Ein Stueck eines Fotos speichern; beim letzten Stueck pruefen und an den Zielort legen. Antwort: fertiger Pfad
pub fn receive(c: &Connection, device: &str, folder: &str, up: &Up, bytes: &[u8]) -> Result<Option<PathBuf>> {
    let dir = target_dir(c, device, up, folder)?;
    // 0.4: Handy eines Kontos schreibt nur, wo der Besitzer schreiben darf
    if let Some(s) = crate::nas::current() {
        if !s.writes(&dir.to_string_lossy()) {
            bail!("Kein Schreibrecht im Zielordner");
        }
    }
    // 1.2.1: verlorenes Ziel nie still neu anlegen; ein neues bekommt beim ersten Foto seine Kennung
    if let Some(base) = base_of(c, device)? {
        match crate::synctarget::photos(c, &base)? {
            crate::synctarget::State::Lost | crate::synctarget::State::Away => bail!("Sicherungsziel nicht gefunden – Laufwerk verbunden?"),
            crate::synctarget::State::New => {
                std::fs::create_dir_all(&base)?;
                crate::synctarget::mark(c, &base);
            }
            crate::synctarget::State::Ok => {}
        }
    }
    let done = receive_into(&dir, up, bytes)?;
    if let Some(dst) = &done {
        let owner: String = c.query_row("SELECT owner FROM peer WHERE device=?", [device], |r| r.get(0)).optional()?.unwrap_or_else(|| "mine".into());
        c.execute(
            "INSERT OR REPLACE INTO received(hash, device, path, at, owner) VALUES(?,?,?,?,?)",
            params![up.hash, device, dst.to_string_lossy(), db::now_ms(), owner],
        )?;
    }
    Ok(done)
}

/// Ein Stueck in einen Ordner schreiben; beim letzten Stueck Hash pruefen und unter dem Dateinamen ablegen
/// (gibt es ihn schon, mit Zusatz „ (2)“). Fuer empfangene Sicherungen und fuer Fotos geteilter Alben.
/// Endung für die halbe Datei („.jpg“), nur Buchstaben/Ziffern, höchstens 8 Zeichen; sonst leer
fn part_ext(name: &str) -> String {
    match Path::new(name).extension().and_then(|e| e.to_str()) {
        Some(e) if !e.is_empty() && e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()) => format!(".{}", e.to_ascii_lowercase()),
        _ => String::new(),
    }
}

pub fn receive_into(dir: &Path, up: &Up, bytes: &[u8]) -> Result<Option<PathBuf>> {
    use std::io::{Seek, SeekFrom, Write};
    if up.hash.len() != 32 || !up.hash.chars().all(|ch| ch.is_ascii_hexdigit()) {
        bail!("Hash ungueltig");
    }
    let dir = dir.to_path_buf();
    let tmp_dir = dir.join(".unforget-eingang");
    std::fs::create_dir_all(&tmp_dir)?;
    // 1.2 (Abnahme P6): mit der Endung des Fotos – Android ohne „Alle Dateien“ lässt in „Pictures“ nur Bild- und
    // Videodateien anlegen (nach Endung); „<hash>.part“ scheiterte dort mit EPERM. Der Ordner ist versteckt (Punkt),
    // die Medienübersicht liest ihn nicht ein.
    let part = tmp_dir.join(format!("{}.part{}", up.hash, part_ext(&up.name)));
    let mut f = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(&part)?;
    f.seek(SeekFrom::Start(up.offset))?;
    f.write_all(bytes)?;
    drop(f);
    if up.offset + (bytes.len() as u64) < up.total {
        return Ok(None);
    }
    let (h, size) = crate::hash::quick_hash(&part)?;
    if h != up.hash || size != up.total {
        let _ = std::fs::remove_file(&part);
        bail!("Pruefung fehlgeschlagen – wird neu gesendet");
    }
    // Dateiname wie am Handy; gibt es ihn schon (anderes Foto), mit Zusatz
    let name: String = Path::new(&up.name).file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| format!("{}.jpg", up.hash));
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) => (s.to_string(), format!(".{e}")),
        None => (name.clone(), String::new()),
    };
    let mut dst = dir.join(&name);
    // liegt dort schon genau dieses Foto (z. B. Ordner wiederhergestellt, erneut angefordert): nicht doppelt ablegen
    if dst.is_file() && crate::hash::quick_hash(&dst).map(|(h, s)| h == up.hash && s == up.total).unwrap_or(false) {
        let _ = std::fs::remove_file(&part);
        let _ = std::fs::remove_dir(&tmp_dir);
        return Ok(Some(dst));
    }
    let mut k = 1;
    loop {
        match crate::platform::rename_noreplace(&part, &dst) {
            Ok(()) => break,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && k < 1000 => {
                k += 1;
                dst = dir.join(format!("{stem} ({k}){ext}"));
            }
            Err(e) => return Err(e.into()),
        }
    }
    if up.mtime > 0 {
        let _ = std::fs::File::options().write(true).open(&dst).and_then(|f| f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(up.mtime as u64)));
    }
    let _ = std::fs::remove_dir(&tmp_dir);
    Ok(Some(dst))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// M08: Versionen vergleichen; alte Nachrichten ohne app und neue mit app verstehen beide Seiten
    #[test]
    fn app_versions() {
        use std::cmp::Ordering::*;
        let a = |v: &str, f: u32| AppInfo { version: v.into(), features: f, build: String::new() };
        let me = a("0.4.0", 1);
        assert_eq!(compare(&me, None), Less, "schickt nichts = aelter");
        assert_eq!(compare(&me, Some(&a("0.4.0", 1))), Equal);
        assert_eq!(compare(&me, Some(&a("0.4.0", 0))), Less, "frueher Build derselben Nummer");
        assert_eq!(compare(&me, Some(&a("0.3.9", 5))), Less);
        assert_eq!(compare(&me, Some(&a("0.4.1", 1))), Greater);
        assert_eq!(compare(&me, Some(&a("0.10.0", 1))), Greater, "Zahlen, nicht Text");
        assert_eq!(compare(&me, Some(&a("0.4.0+abc", 1))), Equal);
        // 0.3-Hello (ohne app) lesen und eine neue Hello in der alten Form lesen (unbekannte Felder egal)
        let old: Hello = serde_json::from_str(r#"{"v":1,"device":"d","name":"PC"}"#).unwrap();
        assert!(old.app.is_none());
        let new = serde_json::to_string(&Hello { v: PROTO, device: "d".into(), name: "x".into(), owner: None, app: Some(me.clone()) }).unwrap();
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct Hello03 { v: u32, device: String, name: String }
        assert!(serde_json::from_str::<Hello03>(&new).is_ok());
        let p: Pull = serde_json::from_str(r#"{"since":3}"#).unwrap();
        assert!(p.app.is_none());
        // merken: nie gesehen / alt / neu
        let dir = std::env::temp_dir().join(format!("uf-peerapp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let d = crate::db::Db::open(&dir.join("t.db")).unwrap();
        let c = d.conn().unwrap();
        assert_eq!(peer_app(&c, "h").unwrap(), None);
        set_peer_app(&c, "h", None).unwrap();
        assert_eq!(peer_app(&c, "h").unwrap(), Some(None));
        set_peer_app(&c, "h", Some(&me)).unwrap();
        assert_eq!(peer_app(&c, "h").unwrap(), Some(Some(me)));
    }

    #[test]
    fn seal_open_and_invite() {
        let k = new_key();
        let m = seal(&k, "push:abc", b"hallo").unwrap();
        assert_eq!(open(&k, "push:abc", &m).unwrap(), b"hallo");
        assert!(open(&k, "pull:abc", &m).is_err(), "andere Anfrage");
        assert!(open(&new_key(), "push:abc", &m).is_err(), "anderer Schluessel");
        let mut bad = m.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert!(open(&k, "push:abc", &bad).is_err(), "veraendert");

        let inv = Invite { v: PROTO, hosts: vec!["192.168.1.20".into()], port: PORT, key: b64(&k), id: "pc1".into(), name: "Büro-PC".into() };
        let back = Invite::parse(&inv.to_text()).unwrap();
        assert_eq!(back, inv);
        assert_eq!(back.key_bytes().unwrap(), k.to_vec());
        assert!(Invite::parse("irgendwas").is_err());
    }

    // Ortsnamen PC -> Handy: Tausch ueber „geo“, eigene Eintraege bleiben, Ungueltiges wird verworfen,
    // Albummitte am Handy etwas daneben findet den Namen trotzdem
    #[test]
    fn geo_names_travel() {
        use crate::albums;
        let dir = std::env::temp_dir().join(format!("uf-geo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let pc_db = db::Db::open(&dir.join("pc.db")).unwrap();
        let ph_db = db::Db::open(&dir.join("handy.db")).unwrap();
        let (pc, ph) = (pc_db.conn().unwrap(), ph_db.conn().unwrap());
        albums::geo_set(&pc, 47.4681, 13.6262, &serde_json::json!({ "country": "Testland", "state": "Nord", "town": "Ort A" })).unwrap();
        albums::geo_set(&pc, 48.2001, 16.3702, &serde_json::json!({ "country": "Testland", "state": "", "town": "Ort B" })).unwrap();
        albums::geo_set(&ph, 48.2001, 16.3702, &serde_json::json!({ "country": "Testland", "state": "", "town": "Ort B (Handy)" })).unwrap();

        // Leitung: Handy schickt seine, PC antwortet mit allen
        let up: Geo = serde_json::from_slice(&serde_json::to_vec(&Geo { entries: albums::geo_all(&ph).unwrap() }).unwrap()).unwrap();
        assert_eq!(albums::geo_merge(&pc, &up.entries).unwrap(), 0, "PC behaelt seinen Namen");
        let down: Geo = serde_json::from_slice(&serde_json::to_vec(&Geo { entries: albums::geo_all(&pc).unwrap() }).unwrap()).unwrap();
        assert_eq!(albums::geo_merge(&ph, &down.entries).unwrap(), 1, "nur der fehlende kommt dazu");

        let names = albums::geo_names(&ph).unwrap();
        assert_eq!(names.get(47.4681, 13.6262).as_deref(), Some("Ort A, Testland"));
        assert_eq!(names.get(48.2001, 16.3702).as_deref(), Some("Ort B (Handy), Testland"), "eigener bleibt");
        // Albummitte am Handy ~600 m daneben: naechster Eintrag; 10 km daneben: keiner
        assert_eq!(names.get(47.4730, 13.6300).as_deref(), Some("Ort A, Testland"));
        assert_eq!(names.get(47.5600, 13.6262), None);

        // Ungueltiges vom anderen Geraet: wird uebergangen, nichts stuerzt ab
        let bad = vec![
            ("kein,schluessel".to_string(), r#"{"town":"X","country":"Y"}"#.to_string()),
            ("91.0,10.0".to_string(), r#"{"town":"X","country":"Y"}"#.to_string()),
            ("10.0,10.0".to_string(), "kein json".to_string()),
            ("11.0,11.0".to_string(), r#"{"state":"nur Land"}"#.to_string()),
            ("12.0,12.0".to_string(), r#"{"town":"Ort C","country":"Testland","extra":"weg"}"#.to_string()),
        ];
        assert_eq!(albums::geo_merge(&ph, &bad).unwrap(), 1);
        assert_eq!(albums::geo_names(&ph).unwrap().get(12.0, 12.0).as_deref(), Some("Ort C, Testland"));
        assert!(!albums::geo_all(&ph).unwrap().iter().any(|(_, v)| v.contains("extra")));
        // Antwort ohne Eintraege (z. B. „Jemand anderes“) und leeres Objekt sind gueltig
        assert!(serde_json::from_slice::<Geo>(b"{}").unwrap().entries.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 0.2.0: Was in den gesicherten Handy-Ordnern liegt, muss am PC sein. Zielordner geloescht -> alles fehlt und kommt
    /// wieder (auch von einem frueher gekoppelten Geraet, auch ohne received-Zeile, nur noch als Eintrag in der
    /// Bibliothek); Papierkorb von Unforget -> nicht; geleert -> wieder; woanders in der Bibliothek -> nicht doppelt;
    /// Zielordner nicht erreichbar (NAS aus) -> nichts.
    #[test]
    fn missing_after_target_deleted() {
        let dir = std::env::temp_dir().join(format!("uf-miss-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db = db::Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        let ziel = dir.join("ziel");
        db::setting_set(&c, "syncTarget", &serde_json::json!(ziel.to_string_lossy())).unwrap();
        // Geraet A empfaengt fuenf Fotos; Ziel gehoert zur Bibliothek (wie nach dem Einlesen: Asset + Datei)
        add_peer(&c, "phA", "Handy", "phone", &[0u8; 32], None, "mine").unwrap();
        c.execute("INSERT INTO root(id, path, added) VALUES(1, ?, 1)", [ziel.to_string_lossy()]).unwrap();
        let mut sent = vec![];
        for i in 0..5u32 {
            let data: Vec<u8> = (0..(1000 + i * 37)).map(|k| ((k * 13 + i) % 251) as u8).collect();
            let src = dir.join(format!("q{i}.jpg"));
            std::fs::write(&src, &data).unwrap();
            let (hash, size) = crate::hash::quick_hash(&src).unwrap();
            let up = Up { hash: hash.clone(), name: format!("IMG_{i}.jpg"), rel_dir: "DCIM/Camera".into(), taken: 1_700_000_000_000, mtime: 0, total: size, offset: 0, shared: false };
            let dst = receive(&c, "phA", "Handy", &up, &data).unwrap().unwrap();
            let rel = dst.strip_prefix(&ziel).unwrap().to_string_lossy().replace('\\', "/");
            c.execute("INSERT INTO asset(id, hash, size, kind, taken_at, day, created, updated) VALUES(?1, ?2, ?3, 'photo', 0, 20231114, 0, 0)", params![i + 1, hash, size as i64]).unwrap();
            c.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(?1, 1, ?2, '', ?3, 0)", params![i + 1, rel, size as i64]).unwrap();
            sent.push((hash, up, data));
        }
        let all: Vec<String> = sent.iter().map(|s| s.0.clone()).collect();
        let ck = check_photos(&c).unwrap();
        assert_eq!((ck.missing, ck.elsewhere, ck.trash), (0, 0, 0), "alles da");
        assert!(missing(&c, &all).unwrap().is_empty());
        // Trennen, dasselbe Handy neu gekoppelt (neue Kennung B)
        remove_peer(&c, "phA").unwrap();
        add_peer(&c, "phB", "Handy", "phone", &[1u8; 32], None, "mine").unwrap();
        // Foto 3 im Papierkorb von Unforget, Foto 4 zusaetzlich woanders in der Bibliothek, Foto 5 nur noch als Eintrag
        // (received weg, Datei-Eintrag beim Einlesen entfernt – wie in der Datenbank beim Nutzer)
        c.execute("INSERT INTO trash(asset_id, root_id, rel_path, trash_rel, size, mtime, batch, deleted) VALUES(3, 1, 'x', 'x', 1, 0, 1, 1)", []).unwrap();
        let anders = dir.join("anderswo");
        std::fs::create_dir_all(&anders).unwrap();
        std::fs::write(anders.join("kopie.jpg"), &sent[3].2).unwrap();
        c.execute("INSERT INTO root(id, path, added) VALUES(2, ?, 1)", [anders.to_string_lossy()]).unwrap();
        c.execute("INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(4, 2, 'kopie.jpg', '', 1, 0)", []).unwrap();
        c.execute("DELETE FROM received WHERE hash=?", [&sent[4].0]).unwrap();
        c.execute("DELETE FROM file WHERE asset_id=5", []).unwrap();
        // Zielordner geloescht (die uebrigen Datei-Eintraege bleiben, wie beim Einlesen eines leeren Ordners)
        std::fs::remove_dir_all(&ziel).unwrap();
        // 1.2.1: ganzer Zielordner weg = Ziel verloren -> nichts anfordern, bis der Nutzer ihn bewusst neu anlegt
        assert!(missing(&c, &all).unwrap().is_empty(), "verloren: nichts neu anfordern");
        assert!(check_photos(&c).is_err());
        // 1.2.2: das Handy erfährt es („have“ -> lost) und pausiert; ein älteres Handy/ein älterer PC übergeht das Feld
        assert!(target_lost(&c, "phB"), "verloren: Handy pausiert");
        let j = serde_json::to_string(&Missing { missing: vec![], lost: false }).unwrap();
        assert_eq!(j, r#"{"missing":[]}"#);
        assert!(!serde_json::from_str::<Missing>(&j).unwrap().lost);
        crate::synctarget::recreate(&c, &ziel).unwrap();
        assert!(!target_lost(&c, "phB"), "wieder da: Handy macht weiter");
        let ck = check_photos(&c).unwrap();
        assert_eq!((ck.missing, ck.elsewhere, ck.trash, ck.unknown), (3, 1, 1, 0), "{ck:?}");
        assert_eq!(ck.bytes, sent[0].1.total + sent[1].1.total + sent[4].1.total);
        // von selbst, ohne Knopf: missing meldet 1, 2 und 5
        assert_eq!(missing(&c, &all).unwrap(), vec![all[0].clone(), all[1].clone(), all[4].clone()]);
        // das Handy (neue Kennung B) sendet sie: kommen an, nichts doppelt
        for i in [0usize, 1, 4] {
            let (_, up, d) = &sent[i];
            assert!(receive(&c, "phB", "Handy", up, d).unwrap().unwrap().is_file());
        }
        assert!(missing(&c, &all).unwrap().is_empty(), "alle wieder da");
        let (_, up0, d0) = &sent[0];
        let again = receive(&c, "phB", "Handy", up0, d0).unwrap().unwrap();
        let n = std::fs::read_dir(again.parent().unwrap()).unwrap().filter(|e| !e.as_ref().unwrap().file_name().to_string_lossy().starts_with('.')).count();
        assert_eq!(n, 3, "nicht doppelt");
        // Papierkorb geleert (Eintrag weg, Datei weg): Foto 3 kommt wieder
        c.execute("DELETE FROM trash", []).unwrap();
        assert_eq!(missing(&c, &all).unwrap(), vec![all[2].clone()]);
        // Zielordner nicht erreichbar (NAS aus): nichts fehlt, Pruefen meldet es
        if cfg!(windows) {
            db::setting_set(&c, "syncTarget", &serde_json::json!("\\\\nicht-da-uf\\freigabe\\ziel")).unwrap();
            assert!(missing(&c, &all).unwrap().is_empty(), "NAS aus: nichts als fehlend");
            assert!(check_photos(&c).is_err());
        }
        // Bibliotheksordner nicht erreichbar: dessen Fotos sind unbekannt, nicht fehlend
        db::setting_set(&c, "syncTarget", &serde_json::json!(ziel.to_string_lossy())).unwrap();
        c.execute("UPDATE root SET path='Q:/gibt-es-nicht/fotos' WHERE id=2", []).unwrap();
        std::fs::remove_dir_all(&ziel).unwrap();
        assert!(!missing(&c, &all).unwrap().contains(&all[3]), "Foto 4 liegt im nicht erreichbaren Ordner");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Fehler bei einzelnen Fotos halten den Lauf nicht auf (0.1.14: ein Fehler brach alles ab, jeder Abgleich blieb
    /// an derselben Datei haengen). Nur ein Verbindungsfehler hoert auf; der Rest kommt beim naechsten Mal.
    #[test]
    fn upload_skips_bad_files() {
        let dir = std::env::temp_dir().join(format!("uf-upload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db = db::Db::open(&dir.join("pc.db")).unwrap();
        let c = db.conn().unwrap();
        db::setting_set(&c, "syncTarget", &serde_json::json!(dir.join("ziel").to_string_lossy())).unwrap();
        add_peer(&c, "ph", "Handy", "phone", &[0u8; 32], None, "mine").unwrap();
        let src = dir.join("handy");
        std::fs::create_dir_all(&src).unwrap();
        // 8 Fotos wie in der Bibliothek des Handys (Hash/Groesse beim Einlesen)
        let mut items = vec![];
        for i in 0..8u32 {
            let p = src.join(format!("IMG_{i}.jpg"));
            let data: Vec<u8> = (0..(600_000 + i * 1000)).map(|k| ((k * 7 + i * 3) % 251) as u8).collect();
            std::fs::write(&p, &data).unwrap();
            let (hash, size) = crate::hash::quick_hash(&p).unwrap();
            let mtime = std::fs::metadata(&p).map(|m| mtime_of(&m)).unwrap();
            items.push(PhotoItem { hash, path: p, name: format!("IMG_{i}.jpg"), rel_dir: "DCIM/Camera".into(), taken: 1_700_000_000_000, mtime, size, shared: false });
        }
        // Foto 2 inzwischen geloescht, Foto 3 ist ein Ordner statt einer Datei, Foto 4 nach dem Einlesen bearbeitet
        // (laenger -> alter Hash passt nicht), Foto 5 lehnt der PC ab
        std::fs::remove_file(&items[2].path).unwrap();
        std::fs::remove_file(&items[3].path).unwrap();
        std::fs::create_dir_all(&items[3].path).unwrap();
        std::fs::write(&items[4].path, vec![9u8; 700_123]).unwrap();
        let mut post = |up: &Up, bytes: &[u8]| -> std::result::Result<(), PostErr> {
            if up.name == "IMG_5.jpg" {
                return Err(PostErr::Rejected("Zielordner voll".into()));
            }
            receive(&c, "ph", "Handy", up, bytes).map(|_| ()).map_err(|e| PostErr::Rejected(e.to_string()))
        };
        let rep = upload_photos(&items, &mut |_, _| true, &mut post, &mut |_, _| {});
        assert_eq!(rep.sent, 5, "{rep:?}");
        assert!(rep.stopped.is_none());
        let why: Vec<(String, String)> = rep.skipped.iter().map(|s| (s.name.clone(), s.reason.clone())).collect();
        assert_eq!(why, vec![("IMG_2.jpg".into(), "missing".into()), ("IMG_3.jpg".into(), "unreadable".into()), ("IMG_5.jpg".into(), "rejected".into())]);
        // alle anderen sind am PC, das bearbeitete mit neuem Inhalt
        let got: Vec<String> = std::fs::read_dir(dir.join("ziel").join("Handy").join("2023").join("11")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).filter(|n| !n.starts_with('.')).collect();
        let mut got = got;
        got.sort();
        assert_eq!(got, ["IMG_0.jpg", "IMG_1.jpg", "IMG_4.jpg", "IMG_6.jpg", "IMG_7.jpg"]);
        assert_eq!(std::fs::read(dir.join("ziel/Handy/2023/11/IMG_4.jpg")).unwrap().len(), 700_123);
        // beim naechsten Mal: ausgelassene ohne Aenderung bleiben ausgelassen; abgelehnte nach einem Tag wieder
        let now = db::now_ms();
        let s2 = &rep.skipped[0];
        assert!(still_skipped(s2, &items[2], now), "fehlt weiter");
        assert!(still_skipped(&rep.skipped[2], &items[5], now));
        assert!(!still_skipped(&rep.skipped[2], &items[5], now + 25 * 3600 * 1000), "abgelehnt: nach einem Tag neu");
        assert!(still_skipped(&rep.skipped[1], &items[3], now), "nicht lesbar, unveraendert");
        // die fehlende Datei taucht wieder auf (anderer Stand): wieder versuchen
        std::fs::write(&items[2].path, vec![1u8; 10]).unwrap();
        assert!(!still_skipped(s2, &items[2], now));
        std::fs::remove_file(&items[2].path).unwrap();
        // Verbindung bricht beim dritten Foto ab: aufhoeren, Rest offen
        let mut n = 0;
        let mut flaky = |_: &Up, _: &[u8]| -> std::result::Result<(), PostErr> {
            n += 1;
            if n == 3 { Err(PostErr::Connection("PC nicht erreichbar".into())) } else { Ok(()) }
        };
        let ok: Vec<PhotoItem> = items.iter().filter(|x| x.path.is_file()).cloned().collect();
        let r2 = upload_photos(&ok, &mut |_, _| true, &mut flaky, &mut |_, _| {});
        assert_eq!((r2.sent, r2.left, r2.stopped.is_some(), r2.skipped.len()), (2, ok.len() - 2, true, 0));
        // Ladekabel abgezogen vor dem vierten Foto: warten statt weiter
        let r3 = upload_photos(&ok, &mut |i, _| i < 3, &mut |_: &Up, _: &[u8]| Ok(()), &mut |_, _| {});
        assert_eq!((r3.sent, r3.waiting), (3, ok.len() - 3));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Ordner, in dem die (einzige) Datei unter root landet – sucht den Eingangsordner
    fn done_dir(root: &Path) -> PathBuf {
        for e in walkdir_all(root) {
            if e.file_name().map(|n| n == ".unforget-eingang").unwrap_or(false) {
                return e.parent().unwrap().to_path_buf();
            }
        }
        panic!("kein Eingangsordner unter {root:?}");
    }

    fn walkdir_all(root: &Path) -> Vec<PathBuf> {
        let mut out = vec![];
        let mut st = vec![root.to_path_buf()];
        while let Some(d) = st.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    st.push(p.clone());
                }
                out.push(p);
            }
        }
        out
    }

    #[test]
    fn receive_in_pieces() {
        let dir = std::env::temp_dir().join(format!("uf-wire-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db = db::Db::open(&dir.join("t.db")).unwrap();
        let c = db.conn().unwrap();
        db::setting_set(&c, "syncTarget", &serde_json::json!(dir.join("ziel").to_string_lossy())).unwrap();
        // Datei groesser als zwei Teile des Hashes, damit quick_hash Anfang und Ende nimmt
        let data: Vec<u8> = (0..700_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let src = dir.join("quelle.jpg");
        std::fs::write(&src, &data).unwrap();
        let (hash, size) = crate::hash::quick_hash(&src).unwrap();
        let up = |off: usize, _n: usize| Up {
            hash: hash.clone(),
            name: "IMG_1.jpg".into(),
            rel_dir: "DCIM/Camera".into(),
            taken: 1_700_000_000_000,
            mtime: 1_700_000_000_000,
            total: size,
            offset: off as u64,
            shared: false,
        };
        assert!(receive(&c, "ph", "Handy Anna", &up(0, 300_000), &data[..300_000]).unwrap().is_none());
        // 1.2 (P6): die halbe Datei trägt die Endung des Fotos (Android lässt in „Pictures“ nur Bilder anlegen)
        let inbox = done_dir(&dir.join("ziel")).join(".unforget-eingang");
        assert!(inbox.join(format!("{hash}.part.jpg")).is_file(), "{inbox:?}");
        assert_eq!(part_ext("a.HEIC"), ".heic");
        assert_eq!(part_ext("ohne"), "");
        assert_eq!(part_ext("x.j/pg"), "");
        assert_eq!(part_ext("x.verylongext"), "");
        let done = receive(&c, "ph", "Handy Anna", &up(300_000, 400_000), &data[300_000..]).unwrap().unwrap();
        assert_eq!(std::fs::read(&done).unwrap(), data);
        assert!(done.to_string_lossy().contains("Handy Anna"), "{done:?}");
        assert!(done.ends_with("2023/11/IMG_1.jpg") || done.ends_with(r"2023\11\IMG_1.jpg"), "{done:?}");
        assert!(missing(&c, &[hash.clone(), "0".repeat(32)]).unwrap() == vec!["0".repeat(32)]);
        // falsche Daten: abgelehnt
        let mut wrong = up(0, 700_000);
        wrong.name = "IMG_2.jpg".into();
        let mut d2 = data.clone();
        d2[10] ^= 1;
        assert!(receive(&c, "ph", "Handy Anna", &wrong, &d2).is_err());
    }
}
