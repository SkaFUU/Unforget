// 1.2.1 „Netzlaufwerke einrichten“ (Windows-App, mit einem Unforget-Server verbunden): die Bereiche des eigenen Kontos
// (server_login → „shares“) als Laufwerke verbinden – dauerhaft, beschriftet mit dem Bereichsnamen.
// - Anmeldung: einmal das Passwort; es landet nur in der Windows-Anmeldeinformationsverwaltung (wie cmdkey, Ziel =
//   Server-Host, Kommentar „Unforget“), nie in der Datenbank, nie im Protokoll.
// - Verbinden: WNetAddConnection2 mit CONNECT_UPDATE_PROFILE (wie net use /persistent:yes), ohne Passwort im Aufruf.
// - Schon verbundene Bereiche – auch unter anderem Buchstaben oder über eine andere Adresse desselben Servers – werden
//   erkannt; Laufwerke auf Bereiche, die es am Server für dieses Konto nicht mehr gibt, heißen „veraltet“.
// - Derselbe Server: gleicher Name, gleiche IPv4 (DNS) oder gleicher NetBIOS-Name; die Adresse der Server-Verbindung
//   (serverUrl) und die im Dialog gewählte gelten immer als derselbe Server (z. B. DHCP-Adresse und feste Adresse).
use crate::*;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct MappedDrive {
    /// „Z“
    pub letter: String,
    /// \\host\freigabe
    pub remote: String,
    pub host: String,
    pub share: String,
    /// verbunden (false = gespeichert, aber gerade nicht erreichbar)
    pub available: bool,
    /// zeigt auf diesen Server
    pub same: bool,
    /// Bereich gibt es für dieses Konto (nur bei same)
    pub known: bool,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct MapState {
    pub drives: Vec<MappedDrive>,
    /// freie Buchstaben (absteigend, Z zuerst)
    pub free: Vec<String>,
    /// Vorschlag je noch nicht verbundenem Bereich: Name → Buchstabe
    pub suggest: Vec<(String, String)>,
}

/// \\host\freigabe[\…] → (host, freigabe)
pub fn parse_unc(remote: &str) -> Option<(String, String)> {
    let r = remote.strip_prefix(r"\\")?;
    let mut it = r.split('\\');
    let host = it.next().filter(|h| !h.is_empty())?;
    let share = it.next().filter(|s| !s.is_empty())?;
    Some((host.to_string(), share.to_string()))
}

/// Host ohne Schema/Port aus der Server-Adresse (http://192.168.1.20:8080 → 192.168.1.20)
pub fn url_host(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let hp = rest.split('/').next().unwrap_or_default();
    if let Some(v6) = hp.strip_prefix('[') {
        return v6.split(']').next().unwrap_or_default().to_string();
    }
    hp.split(':').next().unwrap_or_default().to_string()
}

/// freie Buchstaben (D–Z, ohne belegte), Z zuerst – wie Windows beim Verbinden
pub fn free_letters(used_mask: u32, mapped: &[String]) -> Vec<String> {
    ('D'..='Z').rev().filter(|c| used_mask & (1 << (*c as u32 - 'A' as u32)) == 0 && !mapped.iter().any(|m| m.eq_ignore_ascii_case(&c.to_string()))).map(String::from).collect()
}

/// Laufwerke einordnen und Buchstaben vorschlagen. same(host) sagt, ob ein Host derselbe Server ist.
pub fn classify(mut drives: Vec<MappedDrive>, shares: &[String], free: Vec<String>, same: impl Fn(&str) -> bool) -> MapState {
    for d in &mut drives {
        d.same = same(&d.host);
        d.known = d.same && shares.iter().any(|s| s.eq_ignore_ascii_case(&d.share));
    }
    let mut left = free.clone().into_iter();
    let suggest = shares
        .iter()
        .filter(|s| !drives.iter().any(|d| d.same && d.share.eq_ignore_ascii_case(s)))
        .filter_map(|s| Some((s.clone(), left.next()?)))
        .collect();
    MapState { drives, free, suggest }
}

/// IPv4-Adressen eines Hosts (Name oder IP)
fn resolve(host: &str) -> Vec<std::net::Ipv4Addr> {
    use std::net::ToSocketAddrs;
    (host, 445u16).to_socket_addrs().map(|it| it.filter_map(|a| match a.ip() { std::net::IpAddr::V4(v) => Some(v), _ => None }).collect()).unwrap_or_default()
}

/// Vergleicher „derselbe Server“ für die bekannten Adressen (Dialog-Host, Host der Server-Verbindung)
fn same_server(known: &[String]) -> impl Fn(&str) -> bool {
    let known: Vec<String> = known.iter().filter(|k| !k.is_empty()).map(|k| k.to_lowercase()).collect();
    let ips: Vec<std::net::Ipv4Addr> = known.iter().flat_map(|k| resolve(k)).collect();
    let nb: Vec<String> = ips.iter().filter_map(|ip| crate::netdrive::nb_name(*ip)).map(|n| n.to_lowercase()).collect();
    move |h: &str| {
        let h = h.to_lowercase();
        if known.contains(&h) {
            return true;
        }
        let hips = resolve(&h);
        if hips.iter().any(|i| ips.contains(i)) {
            return true;
        }
        // NetBIOS: Name des Hosts direkt (BUERO-NAS) oder per Abfrage an seine Adresse
        !nb.is_empty() && (nb.contains(&h) || hips.iter().filter_map(|ip| crate::netdrive::nb_name(*ip)).any(|n| nb.contains(&n.to_lowercase())))
    }
}

#[derive(Deserialize, Debug)]
pub struct MapItem {
    pub share: String,
    pub letter: String,
}

#[derive(Serialize, Debug)]
pub struct MapResult {
    pub share: String,
    pub letter: String,
    /// 0 = verbunden, sonst Windows-Fehlercode (Oberfläche übersetzt)
    pub code: u32,
}

/// Stand: verbundene Laufwerke, freie Buchstaben, Vorschläge. host = Adresse im Dialog, shares = Bereiche des Kontos.
#[uf_cmd::command]
pub async fn wmap_state(state: State<'_, AppState>, host: String, shares: Vec<String>) -> R<MapState> {
    let c = state.db.conn().map_err(err)?;
    let url = db::setting_get(&c, "serverUrl").map_err(err)?.and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
    crate::async_runtime::spawn_blocking(move || {
        let (drives, mask) = sys::list()?;
        let mapped: Vec<String> = drives.iter().map(|d| d.letter.clone()).collect();
        let free = free_letters(mask, &mapped);
        // NetBIOS/DNS nur, wenn es überhaupt Netzlaufwerke gibt
        let same = same_server(&[host.trim().to_string(), url_host(&url)]);
        Ok(classify(drives, &shares, free, same))
    })
    .await
    .map_err(err)?
}

/// Verbinden: Anmeldung in der Windows-Anmeldeinformationsverwaltung speichern, dann je Bereich ein dauerhaftes Laufwerk
#[uf_cmd::command]
pub async fn wmap_connect(host: String, user: String, pass: String, items: Vec<MapItem>) -> R<Vec<MapResult>> {
    let host = host.trim().to_string();
    if host.is_empty() || host.contains(['\\', '/', ' ']) {
        return Err("Adresse ungültig".into());
    }
    crate::async_runtime::spawn_blocking(move || {
        sys::cred_write(&host, &user, &pass)?;
        drop(pass);
        Ok(items
            .into_iter()
            .map(|it| {
                let code = sys::connect(&it.letter, &host, &it.share);
                if code == 0 {
                    sys::set_label(&host, &it.share, &it.share);
                }
                MapResult { share: it.share, letter: it.letter, code }
            })
            .collect())
    })
    .await
    .map_err(err)?
}

/// Trennen (auch veraltete). Letztes Laufwerk auf den Host: den von Unforget angelegten Anmelde-Eintrag mit entfernen.
/// Antwort: 0 oder Windows-Fehlercode (2401 = Dateien offen)
#[uf_cmd::command]
pub async fn wmap_disconnect(letter: String) -> R<u32> {
    crate::async_runtime::spawn_blocking(move || {
        let (drives, _) = sys::list()?;
        let Some(d) = drives.iter().find(|d| d.letter.eq_ignore_ascii_case(&letter)).cloned() else { return Ok(0) };
        let code = sys::disconnect(&d.letter);
        if code == 0 {
            sys::del_label(&d.host, &d.share);
            let (rest, _) = sys::list()?;
            if !rest.iter().any(|r| r.host.eq_ignore_ascii_case(&d.host)) {
                sys::cred_delete_own(&d.host);
            }
        }
        Ok(code)
    })
    .await
    .map_err(err)?
}

#[cfg(windows)]
mod sys {
    use super::{parse_unc, MappedDrive};
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::NetworkManagement::WNet::*;
    use windows::Win32::Security::Credentials::*;
    use windows::Win32::System::Registry::*;

    const COMMENT: &str = "Unforget";
    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// alle Laufwerke mit Netzverbindung (auch gespeicherte, gerade nicht erreichbare) und die Maske belegter Buchstaben
    pub fn list() -> Result<(Vec<MappedDrive>, u32), String> {
        let mask = unsafe { windows::Win32::Storage::FileSystem::GetLogicalDrives() };
        let mut out = Vec::new();
        for c in 'A'..='Z' {
            let local = w(&format!("{c}:"));
            let mut buf = vec![0u16; 1024];
            let mut n = buf.len() as u32;
            let r = unsafe { WNetGetConnectionW(PCWSTR(local.as_ptr()), Some(PWSTR(buf.as_mut_ptr())), &mut n) };
            // 0 = verbunden, 1201 = gespeichert, aber nicht verbunden
            if r.0 == 0 || r.0 == 1201 {
                let remote = String::from_utf16_lossy(&buf[..buf.iter().position(|x| *x == 0).unwrap_or(0)]);
                if let Some((host, share)) = parse_unc(&remote) {
                    out.push(MappedDrive { letter: c.to_string(), remote, host, share, available: r.0 == 0, same: false, known: false });
                }
            }
        }
        Ok((out, mask))
    }

    pub fn cred_write(host: &str, user: &str, pass: &str) -> Result<(), String> {
        let mut target = w(host);
        let mut comment = w(COMMENT);
        let mut name = w(user);
        let mut blob: Vec<u8> = pass.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        let cred = CREDENTIALW {
            Type: CRED_TYPE_DOMAIN_PASSWORD,
            TargetName: PWSTR(target.as_mut_ptr()),
            Comment: PWSTR(comment.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_ENTERPRISE,
            UserName: PWSTR(name.as_mut_ptr()),
            ..Default::default()
        };
        let r = unsafe { CredWriteW(&cred, 0) };
        blob.iter_mut().for_each(|b| *b = 0);
        r.map_err(|e| format!("Anmeldung konnte nicht gespeichert werden ({})", e.code().0 as u32 & 0xFFFF))
    }

    /// nur den eigenen Eintrag (Kommentar „Unforget“) – einen vom User selbst angelegten nicht
    pub fn cred_delete_own(host: &str) {
        let target = w(host);
        let mut p: *mut CREDENTIALW = std::ptr::null_mut();
        if unsafe { CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_DOMAIN_PASSWORD, None, &mut p) }.is_err() || p.is_null() {
            return;
        }
        let own = unsafe { (*p).Comment.to_string().map(|c| c == COMMENT).unwrap_or(false) };
        unsafe { CredFree(p as *const _) };
        if own {
            let _ = unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_DOMAIN_PASSWORD, None) };
        }
    }

    pub fn connect(letter: &str, host: &str, share: &str) -> u32 {
        let mut local = w(&format!("{}:", letter.trim_end_matches(':')));
        let mut remote = w(&format!(r"\\{host}\{share}"));
        let nr = NETRESOURCEW { dwType: RESOURCETYPE_DISK, lpLocalName: PWSTR(local.as_mut_ptr()), lpRemoteName: PWSTR(remote.as_mut_ptr()), ..Default::default() };
        unsafe { WNetAddConnection2W(&nr, PCWSTR::null(), PCWSTR::null(), CONNECT_UPDATE_PROFILE) }.0
    }

    pub fn disconnect(letter: &str) -> u32 {
        let local = w(&format!("{}:", letter.trim_end_matches(':')));
        unsafe { WNetCancelConnection2W(PCWSTR(local.as_ptr()), CONNECT_UPDATE_PROFILE, false) }.0
    }

    fn label_key(host: &str, share: &str) -> Vec<u16> {
        w(&format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\MountPoints2\##{host}#{share}"))
    }

    /// Beschriftung im Explorer (sonst „share (\\host)“)
    pub fn set_label(host: &str, share: &str, label: &str) {
        let key = label_key(host, share);
        let name = w("_LabelFromReg");
        let val = w(label);
        let _ = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), REG_SZ.0, Some(val.as_ptr() as *const _), (val.len() * 2) as u32) };
    }

    pub fn del_label(host: &str, share: &str) {
        let key = label_key(host, share);
        let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr())) };
    }
}

#[cfg(not(windows))]
mod sys {
    use super::MappedDrive;
    const NO: &str = "Netzlaufwerke gibt es nur in der Windows-App.";
    pub fn list() -> Result<(Vec<MappedDrive>, u32), String> {
        Err(NO.into())
    }
    pub fn cred_write(_: &str, _: &str, _: &str) -> Result<(), String> {
        Err(NO.into())
    }
    pub fn cred_delete_own(_: &str) {}
    pub fn connect(_: &str, _: &str, _: &str) -> u32 {
        50
    }
    pub fn disconnect(_: &str) -> u32 {
        50
    }
    pub fn set_label(_: &str, _: &str, _: &str) {}
    pub fn del_label(_: &str, _: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(letter: &str, remote: &str) -> MappedDrive {
        let (host, share) = parse_unc(remote).unwrap();
        MappedDrive { letter: letter.into(), remote: remote.into(), host, share, available: true, same: false, known: false }
    }

    #[test]
    fn unc_and_host() {
        assert_eq!(parse_unc(r"\\192.168.1.10\Fotos"), Some(("192.168.1.10".into(), "Fotos".into())));
        assert_eq!(parse_unc(r"\\nas\Familie Fotos\Unterordner"), Some(("nas".into(), "Familie Fotos".into())));
        assert_eq!(parse_unc(r"\\nas"), None);
        assert_eq!(parse_unc(r"C:\x"), None);
        assert_eq!(url_host("http://192.168.1.20:8080"), "192.168.1.20");
        assert_eq!(url_host("https://nas.local"), "nas.local");
        assert_eq!(url_host("http://[fe80::1]:8080"), "fe80::1");
    }

    #[test]
    fn letters_from_z_without_used() {
        // C: und Z: belegt (Maske), Y: als gespeichertes Netzlaufwerk
        let mask = (1 << 2) | (1 << 25);
        let f = free_letters(mask, &["Y".into()]);
        assert_eq!(&f[..3], &["X", "W", "V"]);
        assert!(!f.contains(&"C".to_string()) && !f.contains(&"A".to_string()) && !f.contains(&"Z".to_string()));
    }

    #[test]
    fn classify_known_stale_and_suggest() {
        // Server unter .10 und .155 (DHCP); Z: zeigt auf den alten Bereich „public“, Y: auf „Fotos“ über die andere Adresse
        let drives = vec![d("Z", r"\\192.168.1.10\public"), d("Y", r"\\192.168.1.155\fotos"), d("X", r"\\andere-nas\Fotos")];
        let shares = vec!["Fotos".to_string(), "Michael".to_string(), "Familie".to_string()];
        let same = |h: &str| h == "192.168.1.10" || h == "192.168.1.155";
        let s = classify(drives, &shares, vec!["W".into(), "V".into()], same);
        let z = &s.drives[0];
        assert!(z.same && !z.known, "Z: veraltet");
        let y = &s.drives[1];
        assert!(y.same && y.known, "Y: schon verbunden (Groß/klein egal, andere Adresse)");
        assert!(!s.drives[2].same, "fremder Server bleibt unberührt");
        // Fotos ist verbunden; Michael → W, Familie → V
        assert_eq!(s.suggest, vec![("Michael".into(), "W".into()), ("Familie".into(), "V".into())]);
    }

    #[test]
    fn classify_runs_out_of_letters() {
        let s = classify(vec![], &["A".into(), "B".into()], vec!["Z".into()], |_| false);
        assert_eq!(s.suggest, vec![("A".into(), "Z".into())]);
    }
}
