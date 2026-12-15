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
/// 1.2: nichts Verstecktes – ZFS hängt einen Snapshot beim ersten Zugriff selbst ein (/srv/nas/.zfs/snapshot/<snap>,
/// Abnahme P2: stand sonst als Datenlaufwerk mit seinen Ordnern unter „Ordner ohne Freigabe“)
pub fn is_data(mounts: &[Mount], m: &Mount) -> bool {
    (m.path == "/srv" || m.path.starts_with("/srv/"))
        && !m.path.split('/').any(|c| c.starts_with('.'))
        && Some(m.dev.as_str()) != root_dev(mounts)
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

/// 1.2 Vorgängerversionen: Snapshot-Name von sanoid (autosnap_2026-12-15_10:00:01_hourly) – nur die passen zu den
/// shadow:-Zeilen in samba_conf
pub fn is_autosnap(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("autosnap_") else { return false };
    let (Some(ts), Some(kind)) = (rest.get(..19), rest.get(19..)) else { return false };
    let shape = ts.chars().enumerate().all(|(i, c)| match i {
        4 | 7 => c == '-',
        10 => c == '_',
        13 | 16 => c == ':',
        _ => c.is_ascii_digit(),
    });
    shape && ["_frequently", "_hourly", "_daily", "_weekly", "_monthly", "_yearly"].contains(&kind)
}

/// Snapshots von sanoid für einen Ordner: Einhängepunkt (Dataset) und Anzahl in <Einhängepunkt>/.zfs/snapshot.
/// 0 = keine (kein ZFS, kein sanoid oder nicht sichtbar) – dann bietet die Oberfläche die Option nicht an.
pub fn snapshots(path: &str) -> (String, usize) {
    let all = mounts();
    let m = mount_of(&all, path).map(|m| m.path.clone()).unwrap_or_else(|| "/".into());
    (m.clone(), snap_count(&std::path::Path::new(&m).join(".zfs/snapshot")))
}

pub fn snap_count(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir).map(|rd| rd.flatten().filter(|e| is_autosnap(&e.file_name().to_string_lossy())).count()).unwrap_or(0)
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

/// 1.2 verwaiste Ordner: erste Ebene unter den Wurzeln (/srv und jedes Datenlaufwerk), die keine Freigabe bzw. kein
/// Bibliotheksordner sind, keine enthalten und in keiner liegen (keep); keine Verknüpfung, nicht versteckt, kein
/// Einhängepunkt, nicht lost+found. Nur lesen.
pub fn orphan_dirs(roots: &[String], mounts: &[String], keep: &[String]) -> Vec<String> {
    let keep: Vec<String> = keep.iter().map(|k| k.replace('\\', "/").trim_end_matches('/').to_string()).collect();
    let mut out = vec![];
    for r in roots {
        let Ok(rd) = std::fs::read_dir(r) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "lost+found" || !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let p = format!("{}/{name}", r.trim_end_matches('/'));
            let used = keep.iter().any(|k| *k == p || k.starts_with(&format!("{p}/")) || p.starts_with(&format!("{k}/")));
            if !used && !mounts.iter().any(|m| m.trim_end_matches('/') == p) {
                out.push(p);
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Wurzeln für orphan_dirs und Einhängepunkte (Linux-Server)
pub fn orphan_roots() -> (Vec<String>, Vec<String>) {
    let all = mounts();
    let mut roots = vec!["/srv".to_string()];
    roots.extend(data_mounts(&all));
    (roots, all.into_iter().map(|m| m.path).collect())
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

    /// 1.2: nur sanoid-Snapshots zählen (simuliertes .zfs/snapshot, kein echtes ZFS nötig)
    #[test]
    fn autosnap_names() {
        assert!(is_autosnap("autosnap_2026-12-15_10:00:01_hourly"));
        assert!(is_autosnap("autosnap_2026-01-01_00:00:00_monthly"));
        for bad in ["autosnap_2026-12-15_10:00:01", "autosnap_2026-12-15_10:00:01_minutely", "manual_2026-12-15_10:00:01_hourly", "autosnap_2026-12-15T10:00:01_daily", "autosnap_", "x"] {
            assert!(!is_autosnap(bad), "{bad}");
        }
        let d = std::env::temp_dir().join(format!("uf-snap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let sd = d.join(".zfs/snapshot");
        assert_eq!(snap_count(&sd), 0, "fehlt: keine");
        // „:“ im Namen geht unter Windows nicht – Ordner nur unter Linux anlegen
        #[cfg(unix)]
        for n in ["autosnap_2026-12-15_10:00:01_hourly", "autosnap_2026-12-15_00:00:01_daily", "vor-update"] {
            std::fs::create_dir_all(sd.join(n)).unwrap();
        }
        #[cfg(unix)]
        assert_eq!(snap_count(&sd), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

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
        // 1.2 (Abnahme P2): von ZFS eingehängter Snapshot ist kein Datenlaufwerk
        let snap = parse_mountinfo(&format!("{mi}104 101 0:59 / /srv/nas/.zfs/snapshot/autosnap_2026-12-15_09:55:11_hourly ro - zfs zpool/subvol-190-disk-0@autosnap_2026-12-15_09:55:11_hourly ro\n"));
        assert_eq!(data_mounts(&snap), vec!["/srv/mit leer", "/srv/nas"]);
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

    /// 1.2: verwaist = erste Ebene, nicht benutzt, nicht versteckt, kein Einhängepunkt
    #[test]
    fn orphans_found() {
        let d = std::env::temp_dir().join(format!("uf-orph-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let r = d.to_string_lossy().replace('\\', "/");
        for x in ["alt-anna/2024", "Familie", "fotos/2024", ".unforget-papierkorb", "lost+found", "nas", "Bilder"] {
            std::fs::create_dir_all(d.join(x)).unwrap();
        }
        std::fs::write(d.join("datei.txt"), "x").unwrap();
        let keep = vec![format!("{r}/Familie"), format!("{r}/fotos/2024"), format!("{r}\\Bilder\\")];
        let found = orphan_dirs(&[r.clone()], &[format!("{r}/nas")], &keep);
        assert_eq!(found, vec![format!("{r}/alt-anna")]);
        let _ = std::fs::remove_dir_all(&d);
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
