// 0.4.2 Freigaben auf das Datenlaufwerk: Auf welchem Laufwerk liegt ein Pfad, und gibt es ein eigenes Datenlaufwerk?
// Datenlaufwerk = ein Einhängepunkt unter /srv (das Proxmox-Script hängt /srv/nas ein; ebenso eigene Mounts wie
// /srv/fotos). Alles andere liegt auf der Systemplatte des Containers („/“). Grundlage: /proc/self/mountinfo.
// Nur lesen; nichts wird eingehängt oder verändert.
use serde::Serialize;

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Drive {
    /// Einhängepunkt, auf dem der Pfad liegt
    pub mount: String,
    /// eigenes Datenlaufwerk (unter /srv) statt Systemplatte
    pub data: bool,
    pub free: Option<u64>,
    pub total: Option<u64>,
}

/// Ein Einhängepunkt: Gerät (major:minor, 3. Feld) und Pfad (5. Feld; Leerzeichen als \040)
#[derive(Debug, Clone, PartialEq)]
pub struct Mount {
    pub dev: String,
    pub path: String,
}

pub fn parse_mountinfo(s: &str) -> Vec<Mount> {
    s.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            Some(Mount { dev: f.get(2)?.to_string(), path: f.get(4)?.replace("\\040", " ").replace("\\011", "\t").replace("\\134", "\\") })
        })
        .collect()
}

fn under(p: &str, m: &str) -> bool {
    m == "/" || p == m || p.starts_with(&format!("{m}/"))
}

/// längster Einhängepunkt, unter dem der Pfad liegt
pub fn mount_of<'a>(mounts: &'a [Mount], path: &str) -> Option<&'a Mount> {
    mounts.iter().filter(|m| under(path, &m.path)).max_by_key(|m| m.path.len())
}

fn root_dev(mounts: &[Mount]) -> Option<&str> {
    mounts.iter().rev().find(|m| m.path == "/").map(|m| m.dev.as_str())
}

/// Datenlaufwerk = Einhängepunkt unter /srv auf einem ANDEREN Gerät als „/“. Der abgeschottete Dienst sieht /srv
/// selbst als Bind-Mount (systemd ReadWritePaths) – das ist dieselbe Systemplatte und zählt nicht.
pub fn is_data(mounts: &[Mount], m: &Mount) -> bool {
    (m.path == "/srv" || m.path.starts_with("/srv/")) && Some(m.dev.as_str()) != root_dev(mounts)
}

/// Datenlaufwerke (Pfade)
pub fn data_mounts(mounts: &[Mount]) -> Vec<String> {
    let mut v: Vec<String> = mounts.iter().filter(|m| is_data(mounts, m)).map(|m| m.path.clone()).collect();
    v.sort();
    v.dedup();
    v
}

fn mounts() -> Vec<Mount> {
    std::fs::read_to_string("/proc/self/mountinfo").map(|s| parse_mountinfo(&s)).unwrap_or_default()
}

fn space(p: &str) -> (Option<u64>, Option<u64>) {
    uf_core::platform::disk_space(std::path::Path::new(p)).map(|(f, t)| (Some(f), Some(t))).unwrap_or((None, None))
}

/// Laufwerk eines Pfads (darf es noch nicht geben)
pub fn drive_of(path: &str) -> Drive {
    let all = mounts();
    let (mount, data) = match mount_of(&all, path.trim()) {
        // Bind-Mount der Systemplatte (z. B. /srv im Dienst): als Systemplatte „/“ zeigen
        Some(m) if is_data(&all, m) => (m.path.clone(), true),
        _ => ("/".to_string(), false),
    };
    let (free, total) = space(&mount);
    Drive { mount, data, free, total }
}

/// Vorschlag für neue Freigaben: das Datenlaufwerk mit dem meisten freien Platz (None = keins)
pub fn suggest() -> Option<Drive> {
    data_mounts(&mounts())
        .into_iter()
        .map(|m| {
            let (free, total) = space(&m);
            Drive { mount: m, data: true, free, total }
        })
        .max_by_key(|d| d.free.unwrap_or(0))
}

/// 0.4.4 Ort neuer Freigaben – EINE Regel für „Freigabe anlegen“ und die eigene Freigabe beim Benutzer (anlegen):
/// gibt es ein Datenlaufwerk, dann das mit dem meisten Platz, sonst direkt unter /srv
pub fn share_base() -> String {
    suggest().map(|d| d.mount).unwrap_or_else(|| "/srv".into())
}

pub fn share_path(name: &str) -> String {
    format!("{}/{}", share_base(), name)
}

/// Ordner leer? (Unforgets versteckte Einträge und ein leerer Papierkorb zählen nicht, emptydir.rs) – None = gibt es nicht
pub fn dir_empty(p: &std::path::Path) -> Option<bool> {
    crate::emptydir::is_empty(p)
}

/// leeren Ordner löschen (samt Unforgets versteckten Einträgen); Ok(true) = gelöscht
#[cfg(test)]
pub fn remove_if_empty(p: &std::path::Path) -> std::io::Result<bool> {
    crate::emptydir::remove_if_empty(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounts_and_drives() {
        // Auszug wie im Container vom Proxmox-Script (Systemplatte /, Datenlaufwerk /srv/nas)
        let mi = "100 90 0:55 / / rw,relatime - zfs rpool/data/subvol-190-disk-0 rw\n\
                  101 100 0:56 / /srv/nas rw,relatime - zfs zpool/subvol-190-disk-0 rw\n\
                  102 100 0:57 / /proc rw - proc proc rw\n\
                  103 100 0:58 / /srv/mit\\040leer rw - zfs zpool/x rw\n";
        let m = parse_mountinfo(mi);
        assert_eq!(m.iter().map(|x| x.path.as_str()).collect::<Vec<_>>(), vec!["/", "/srv/nas", "/proc", "/srv/mit leer"]);
        let at = |p: &str| mount_of(&m, p).map(|x| x.path.clone()).unwrap_or_default();
        assert_eq!(at("/srv/nas/public"), "/srv/nas");
        assert_eq!(at("/srv/nas"), "/srv/nas");
        assert_eq!(at("/srv/server"), "/", "Fall des Nutzers: /srv/server liegt auf der Systemplatte");
        assert_eq!(at("/srv/nasx/a"), "/", "nur ganze Pfadteile");
        assert_eq!(data_mounts(&m), vec!["/srv/mit leer", "/srv/nas"]);
        assert_eq!(data_mounts(&parse_mountinfo("1 1 0:1 / / rw - ext4 x rw\n")), Vec::<String>::new());
        // im abgeschotteten Dienst (ReadWritePaths=/srv): /srv ist ein Bind-Mount derselben Systemplatte (0:55) –
        // gemessen auf einem Test-Container, 0.4.2-Kandidat zeigte dort „Datenlaufwerk“ für /srv/server
        let svc = parse_mountinfo("100 90 0:55 / / ro,relatime - zfs rpool/x rw\n\
                                   110 100 0:55 /srv /srv rw,relatime - zfs rpool/x rw\n\
                                   111 110 0:56 / /srv/nas rw,relatime - zfs zpool/y rw\n");
        let srv = mount_of(&svc, "/srv/server").unwrap();
        assert_eq!(srv.path, "/srv");
        assert!(!is_data(&svc, srv), "Bind-Mount der Systemplatte ist kein Datenlaufwerk");
        assert!(is_data(&svc, mount_of(&svc, "/srv/nas/public").unwrap()));
        assert_eq!(data_mounts(&svc), vec!["/srv/nas"]);
    }

    #[test]
    fn empty_dirs() {
        let d = std::env::temp_dir().join(format!("uf-drives-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(uf_core::trash::DIR)).unwrap();
        assert_eq!(dir_empty(&d), Some(true), "nur leerer Papierkorb");
        std::fs::write(d.join(uf_core::trash::DIR).join("x"), "1").unwrap();
        assert_eq!(dir_empty(&d), Some(false), "Papierkorb mit Inhalt");
        assert!(!remove_if_empty(&d).unwrap());
        std::fs::remove_file(d.join(uf_core::trash::DIR).join("x")).unwrap();
        assert!(remove_if_empty(&d).unwrap());
        assert!(!d.exists());
        assert_eq!(dir_empty(&d), None);
    }
}
