// 0.4.4 Leere Freigabe-Ordner: Was zählt als leer, und welcher Ordner darf überhaupt weg?
// Leer = nichts außer Unforgets eigenen versteckten Einträgen (Name beginnt mit „.unforget“, z. B. .unforget-papierkorb,
// .unforget-trash, .unforget-eingang, oder endet auf „.uf-part“) – und auch die nur, wenn darin selbst nichts anderes
// liegt: ein Papierkorb mit Dateien ist Inhalt. Verknüpfungen sind immer Inhalt (nie folgen).
// Gelöscht wird nur ein Ordner unter /srv, nie /srv selbst und nie ein Einhängepunkt (z. B. /srv/nas).
// Nur std: der root-Helfer unforget-nas bindet die Datei ebenfalls ein (#[path]) und prüft dort selbst noch einmal.
use std::path::Path;

/// Eintrag von Unforget (versteckt, darf mit einem leeren Ordner weg)
pub fn ours(name: &str) -> bool {
    name.starts_with(".unforget") || name.ends_with(".uf-part")
}

fn only_ours(p: &Path, depth: u32) -> std::io::Result<bool> {
    if depth > 16 {
        return Ok(false);
    }
    for e in std::fs::read_dir(p)? {
        let e = e?;
        let t = e.file_type()?;
        if t.is_symlink() || !ours(&e.file_name().to_string_lossy()) {
            return Ok(false);
        }
        if t.is_dir() && !only_ours(&e.path(), depth + 1)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Ordner leer (im Sinne oben)? None = gibt es nicht bzw. nicht lesbar
pub fn is_empty(p: &Path) -> Option<bool> {
    if !p.is_dir() {
        return None;
    }
    only_ours(p, 0).ok()
}

/// leeren Ordner samt Unforgets versteckten Einträgen löschen; Ok(true) = gelöscht, Ok(false) = nicht leer/fehlt
pub fn remove_if_empty(p: &Path) -> std::io::Result<bool> {
    if is_empty(p) != Some(true) {
        return Ok(false);
    }
    for e in std::fs::read_dir(p)? {
        let e = e?;
        if e.file_type()?.is_dir() {
            std::fs::remove_dir_all(e.path())?;
        } else {
            std::fs::remove_file(e.path())?;
        }
    }
    std::fs::remove_dir(p)?;
    Ok(true)
}

/// Einhängepunkte aus /proc/self/mountinfo (5. Feld; Leerzeichen als \040)
pub fn mount_points(mountinfo: &str) -> Vec<String> {
    mountinfo.lines().filter_map(|l| l.split(' ').nth(4)).map(|p| p.replace("\\040", " ").replace("\\011", "\t").replace("\\134", "\\")).collect()
}

/// Darf dieser Ordner (wenn leer) gelöscht werden? Nur unter /srv, nicht /srv selbst, kein „.“/„..“, kein Einhängepunkt
pub fn removable(path: &str, mountinfo: &str) -> Result<(), String> {
    let p = path.trim_end_matches('/');
    let parts: Vec<&str> = p.split('/').collect();
    let ok = p.starts_with("/srv/") && parts.len() >= 3 && parts[1..].iter().all(|x| !x.is_empty() && *x != "." && *x != "..") && !p.contains(['\n', '\0']);
    if !ok {
        return Err(format!("{path}: nur Ordner unter /srv"));
    }
    if mount_points(mountinfo).iter().any(|m| m.trim_end_matches('/') == p) {
        return Err(format!("{path} ist ein Einhängepunkt (Laufwerk) – bleibt"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unforget_entries_count_as_empty() {
        let d = std::env::temp_dir().join(format!("uf-emptydir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".unforget-papierkorb")).unwrap();
        std::fs::create_dir_all(d.join(".unforget-eingang")).unwrap();
        std::fs::write(d.join(".unforget-eingang/a.jpg.uf-part"), "x").unwrap();
        std::fs::write(d.join(".unforget-marker"), "x").unwrap();
        assert_eq!(is_empty(&d), Some(true), "nur Unforgets versteckte Einträge");
        std::fs::write(d.join(".unforget-papierkorb/foto.jpg"), "1").unwrap();
        assert_eq!(is_empty(&d), Some(false), "Papierkorb mit Inhalt");
        assert!(!remove_if_empty(&d).unwrap());
        assert!(d.join(".unforget-papierkorb/foto.jpg").exists(), "nichts angefasst");
        std::fs::remove_file(d.join(".unforget-papierkorb/foto.jpg")).unwrap();
        std::fs::write(d.join("desktop.ini"), "x").unwrap();
        assert_eq!(is_empty(&d), Some(false), "fremde Datei");
        std::fs::remove_file(d.join("desktop.ini")).unwrap();
        std::fs::create_dir_all(d.join("2024")).unwrap();
        assert_eq!(is_empty(&d), Some(false), "auch ein leerer Unterordner des Nutzers bleibt");
        std::fs::remove_dir(d.join("2024")).unwrap();
        assert!(remove_if_empty(&d).unwrap());
        assert!(!d.exists());
        assert_eq!(is_empty(&d), None);
        assert!(!remove_if_empty(&d).unwrap());
    }

    #[test]
    fn only_below_srv_and_never_a_mount() {
        let mi = "100 90 0:55 / / rw - zfs rpool/x rw\n101 100 0:56 / /srv/nas rw - zfs zpool/y rw\n103 100 0:58 / /srv/mit\\040leer rw - zfs zpool/z rw\n";
        assert!(removable("/srv/server", mi).is_ok());
        assert!(removable("/srv/nas/anna", mi).is_ok());
        assert!(removable("/srv/server/", mi).is_ok());
        for bad in ["/srv", "/srv/", "/srvx/a", "/etc/samba", "srv/a", "/srv/../etc", "/srv/./a", "/srv//a", "/mnt/fotos", "/srv/nas", "/srv/nas/", "/srv/mit leer", "/"] {
            assert!(removable(bad, mi).is_err(), "muss abgelehnt werden: {bad}");
        }
    }
}
