// 0.4 Textdateien aus „Dateien“ ansehen und einfach bearbeiten (.txt, .log, .csv, .md als reiner Text).
// Kodierung: UTF-8 mit BOM, UTF-8, sonst Windows-1252. Beim Speichern bleiben Kodierung, BOM und Zeilenenden wie sie
// waren: Zeilen am Anfang und am Ende, die sich nicht geändert haben, behalten ihr eigenes Zeilenende (auch bei
// gemischten Dateien); neue bzw. geänderte Zeilen bekommen das häufigste Zeilenende der Datei.
// Zurückgeschrieben wird zuerst in eine Hilfsdatei daneben, dann ersetzt – bei Abbruch geht nichts verloren. Hat sich
// die Datei seit dem Öffnen geändert (Größe/Zeit), meldet save() einen Konflikt statt zu schreiben.
use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

/// bis zu dieser Größe in Unforget ansehen/bearbeiten; größere nur „Öffnen mit …“
pub const MAX: u64 = 5 * 1024 * 1024;

/// Windows-1252, Bytes 0x80..0x9F (die übrigen = Latin-1). Undefinierte Stellen bleiben als Steuerzeichen (U+0081 …),
/// damit sie unverändert zurückgeschrieben werden.
const CP1252: [u32; 32] = [
    0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x8D, 0x017D, 0x8F, //
    0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
];

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Text {
    /// Inhalt mit „\n“ als Zeilenende (so wie ihn ein Textfeld liefert)
    pub text: String,
    /// utf8 | utf8bom | cp1252
    pub enc: &'static str,
    /// häufigstes Zeilenende: crlf | lf | cr (ohne Zeilenumbruch: lf)
    pub eol: &'static str,
    /// verschiedene Zeilenenden gemischt
    pub mixed: bool,
}

/// Zeilen mit ihrem eigenen Ende („\r\n“, „\n“, „\r“ oder „“ bei der letzten)
fn lines(s: &str) -> Vec<(&str, &str)> {
    let mut out = vec![];
    let b = s.as_bytes();
    let (mut start, mut i) = (0, 0);
    while i < b.len() {
        match b[i] {
            b'\r' if b.get(i + 1) == Some(&b'\n') => {
                out.push((&s[start..i], "\r\n"));
                i += 2;
                start = i;
            }
            b'\r' => {
                out.push((&s[start..i], "\r"));
                i += 1;
                start = i;
            }
            b'\n' => {
                out.push((&s[start..i], "\n"));
                i += 1;
                start = i;
            }
            _ => i += 1,
        }
    }
    out.push((&s[start..], ""));
    out
}

fn majority(ls: &[(&str, &str)]) -> (&'static str, bool) {
    let (mut crlf, mut lf, mut cr) = (0, 0, 0);
    for (_, e) in ls {
        match *e {
            "\r\n" => crlf += 1,
            "\n" => lf += 1,
            "\r" => cr += 1,
            _ => {}
        }
    }
    let mixed = [crlf, lf, cr].iter().filter(|&&n| n > 0).count() > 1;
    let e = if crlf >= lf && crlf >= cr && crlf > 0 { "crlf" } else if cr > lf { "cr" } else { "lf" };
    (e, mixed)
}

fn eol_str(e: &str) -> &'static str {
    match e {
        "crlf" => "\r\n",
        "cr" => "\r",
        _ => "\n",
    }
}

/// Rohtext (mit den Zeilenenden der Datei) und Kodierung
fn raw(b: &[u8]) -> Result<(String, &'static str)> {
    if b.starts_with(&[0xFF, 0xFE]) || b.starts_with(&[0xFE, 0xFF]) {
        bail!("UTF-16 wird hier nicht unterstützt – bitte mit „Öffnen mit …“ öffnen.");
    }
    if let Some(rest) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return Ok((String::from_utf8(rest.to_vec()).map_err(|_| anyhow!("Die Datei ist kein gültiges UTF-8."))?, "utf8bom"));
    }
    if let Ok(s) = std::str::from_utf8(b) {
        return Ok((s.to_string(), "utf8"));
    }
    Ok((b.iter().map(|&x| if (0x80..0xA0).contains(&x) { char::from_u32(CP1252[(x - 0x80) as usize]).unwrap_or('\u{FFFD}') } else { x as char }).collect(), "cp1252"))
}

/// Datei-Inhalt lesen (Kodierung erkennen, Zeilenenden auf „\n“)
pub fn decode(b: &[u8]) -> Result<Text> {
    let (s, enc) = raw(b)?;
    let ls = lines(&s);
    let (eol, mixed) = majority(&ls);
    let text = ls.iter().map(|(l, e)| if e.is_empty() { l.to_string() } else { format!("{l}\n") }).collect();
    Ok(Text { text, enc, eol, mixed })
}

fn encode_str(s: &str, enc: &str) -> Result<Vec<u8>> {
    match enc {
        "utf8bom" => Ok([&[0xEF, 0xBB, 0xBF][..], s.as_bytes()].concat()),
        "cp1252" => s
            .chars()
            .map(|c| {
                let u = c as u32;
                if u < 0x80 || (0xA0..=0xFF).contains(&u) {
                    Ok(u as u8)
                } else if let Some(i) = CP1252.iter().position(|&x| x == u) {
                    Ok(0x80 + i as u8)
                } else {
                    Err(anyhow!("Das Zeichen „{c}“ gibt es in dieser Datei (Windows-1252) nicht."))
                }
            })
            .collect(),
        _ => Ok(s.as_bytes().to_vec()),
    }
}

/// Neuen Text (mit „\n“) so kodieren wie die Datei orig: Kodierung/BOM wie bisher; unveränderte Zeilen am Anfang und am
/// Ende behalten ihr eigenes Zeilenende, die übrigen bekommen das häufigste.
pub fn encode_like(orig: &[u8], new_text: &str) -> Result<Vec<u8>> {
    let (s, enc) = if orig.is_empty() { (String::new(), "utf8") } else { raw(orig)? };
    let old = lines(&s);
    let (maj, _) = majority(&old);
    let maj = if old.len() <= 1 { if cfg!(windows) && orig.is_empty() { "\r\n" } else { "\n" } } else { eol_str(maj) };
    let new: Vec<&str> = new_text.split('\n').collect();
    let n = new.len();
    let mut ends: Vec<&str> = (0..n).map(|i| if i + 1 < n { maj } else { "" }).collect();
    // gleicher Anfang
    let mut a = 0;
    while a < n && a < old.len() && new[a] == old[a].0 {
        if a + 1 < n && !old[a].1.is_empty() {
            ends[a] = old[a].1;
        }
        a += 1;
    }
    // gleiches Ende (nicht über den Anfang hinaus)
    let mut z = 0;
    while z < n - a.min(n) && z < old.len() - a.min(old.len()) && new[n - 1 - z] == old[old.len() - 1 - z].0 {
        let (i, j) = (n - 1 - z, old.len() - 1 - z);
        if i + 1 < n && !old[j].1.is_empty() {
            ends[i] = old[j].1;
        }
        z += 1;
    }
    // dazwischen gleich viele Zeilen (Zeilen nur geändert): jede behält ihr eigenes Ende
    if n - z - a == old.len() - z - a.min(old.len()) {
        for k in a..n - z {
            if k + 1 < n && !old[k].1.is_empty() {
                ends[k] = old[k].1;
            }
        }
    }
    let mut out = String::with_capacity(new_text.len() + n);
    for (l, e) in new.iter().zip(ends) {
        out.push_str(l);
        out.push_str(e);
    }
    encode_str(&out, enc)
}

fn micros(t: std::time::SystemTime) -> i64 {
    t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros() as i64).unwrap_or(0)
}

/// Stand für die Konfliktprüfung: Größe und Änderungszeit in Mikrosekunden (feiner als die Liste in „Dateien“, damit
/// auch eine gleich große Änderung in derselben Millisekunde auffällt). Geht nur von ft_read zu ft_save.
pub fn stamp(p: &Path) -> Result<(u64, i64)> {
    let m = fs::metadata(p)?;
    Ok((m.len(), m.modified().map(micros).unwrap_or(0)))
}

#[derive(Serialize, Debug, Clone, Default)]
pub struct Saved {
    /// seit dem Öffnen anders geändert: nichts geschrieben
    pub conflict: bool,
    pub path: String,
    pub size: u64,
    pub mtime: i64,
}

/// freier Name „<Name> (Kopie).txt“, „<Name> (Kopie 2).txt“ …
pub fn copy_name(name: &str, exists: impl Fn(&str) -> bool) -> String {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    (1..10000).map(|k| if k == 1 { format!("{stem} (Kopie){ext}") } else { format!("{stem} (Kopie {k}){ext}") }).find(|c| !exists(c)).unwrap_or_else(|| format!("{stem} ({}){ext}", crate::db::now_ms()))
}

/// Hilfsdatei neben der Datei (versteckt, wird nach dem Ersetzen nicht mehr gebraucht)
pub fn tmp_name(name: &str) -> String {
    format!(".{name}.uf-speichern")
}

/// Text in eine Datei auf diesem Gerät speichern. mode: replace (mit Konfliktprüfung gegen expect), force (ohne),
/// copy (als Kopie daneben). Kodierung und Zeilenenden wie die Datei jetzt.
pub fn save(real: &Path, new_text: &str, expect: (u64, i64), mode: &str) -> Result<Saved> {
    let cur = fs::read(real)?;
    if mode == "replace" && stamp(real)? != expect {
        let (size, mtime) = stamp(real)?;
        return Ok(Saved { conflict: true, path: real.to_string_lossy().to_string(), size, mtime });
    }
    let bytes = encode_like(&cur, new_text)?;
    let dir = real.parent().ok_or_else(|| anyhow!("Ungültiger Pfad."))?;
    let name = real.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let dst: PathBuf = if mode == "copy" { dir.join(copy_name(&name, |c| dir.join(c).exists())) } else { real.to_path_buf() };
    write_replace(&dst, &bytes)?;
    let (size, mtime) = stamp(&dst)?;
    Ok(Saved { conflict: false, path: dst.to_string_lossy().to_string(), size, mtime })
}

/// erst die Hilfsdatei ganz schreiben, dann über die Datei legen
pub fn write_replace(dst: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let name = dst.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let tmp = dst.with_file_name(tmp_name(&name));
    let r = (|| -> Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, dst)?;
        Ok(())
    })();
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}

/// neue leere Textdatei (freier Name) im Ordner dir; Antwort: Pfad
pub fn create(dir: &Path, name: &str) -> Result<PathBuf> {
    // Name kommt aus der Namensfrage (0.4, M09): keine Pfadteile, keine verbotenen Zeichen
    let base = if name.trim().is_empty() { "Neue Textdatei.txt".to_string() } else { crate::fileman::valid_name(name)? };
    let mut p = dir.join(&base);
    let (stem, ext) = match base.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (base.clone(), String::new()),
    };
    let mut k = 1;
    while p.exists() {
        k += 1;
        p = dir.join(format!("{stem} ({k}){ext}"));
    }
    fs::OpenOptions::new().write(true).create_new(true).open(&p)?;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_and_roundtrip() {
        // UTF-8 ohne/mit BOM, Windows-1252 mit Umlauten, CRLF und LF
        let cases: Vec<(&[u8], &str, &str)> = vec![
            (b"Gr\xc3\xbc\xc3\x9fe\nZeile 2\n", "utf8", "lf"),
            (b"\xef\xbb\xbfGr\xc3\xbc\xc3\x9fe\r\nZeile 2\r\n", "utf8bom", "crlf"),
            (b"Gr\xfc\xdfe \x80 \x84so\x93\r\nZeile 2", "cp1252", "crlf"),
        ];
        for (b, enc, eol) in cases {
            let t = decode(b).unwrap();
            assert_eq!((t.enc, t.eol), (enc, eol));
            assert!(t.text.starts_with("Grüße"), "{:?}", t.text);
            assert!(!t.text.contains('\r'));
            // unverändert gespeichert = Byte für Byte gleich
            assert_eq!(encode_like(b, &t.text).unwrap(), b.to_vec(), "{enc}");
        }
        assert_eq!(decode(b"Gr\xfc\xdfe \x80 \x84so\x93").unwrap().text, "Grüße € „so“");
    }

    #[test]
    fn edit_keeps_bytes_outside() {
        // gemischte Zeilenenden: geänderte Zeile in der Mitte, Rest bleibt Byte für Byte
        let orig = b"eins\r\nzwei\nDrei\r\nvier\n".to_vec();
        let t = decode(&orig).unwrap();
        assert!(t.mixed);
        let new = t.text.replace("zwei", "ZWEI \u{e4}");
        let out = encode_like(&orig, &new).unwrap();
        assert_eq!(out, b"eins\r\nZWEI \xc3\xa4\nDrei\r\nvier\n".to_vec());
        // Zeile eingefügt in CRLF-Datei: neue Zeile bekommt CRLF
        let orig = b"a\r\nb\r\nc".to_vec();
        assert_eq!(encode_like(&orig, "a\nneu\nb\nc").unwrap(), b"a\r\nneu\r\nb\r\nc".to_vec());
        // Windows-1252: Zeichen, das es dort nicht gibt -> klare Meldung
        assert!(encode_like(b"\xfc", "ü \u{1F600}").is_err());
        assert_eq!(encode_like(b"\xfc\r\n", "Ä\n").unwrap(), b"\xc4\r\n".to_vec());
    }

    #[test]
    fn save_conflict_copy_and_tmp() {
        let d = std::env::temp_dir().join(format!("uf-text-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let p = d.join("notiz.txt");
        fs::write(&p, b"Hallo\r\nWelt\r\n").unwrap();
        let st = stamp(&p).unwrap();
        let s = save(&p, "Hallo\nWelt!\n", st, "replace").unwrap();
        assert!(!s.conflict);
        assert_eq!(fs::read(&p).unwrap(), b"Hallo\r\nWelt!\r\n");
        assert!(!d.join(tmp_name("notiz.txt")).exists(), "Hilfsdatei weg");
        // inzwischen anders geändert: Konflikt, nichts geschrieben. Linux stempelt die Änderungszeit grob (Takt ~4 ms):
        // gleich große Änderung im selben Takt wäre im Test sonst nicht zu unterscheiden.
        std::thread::sleep(std::time::Duration::from_millis(30));
        fs::write(&p, b"von woanders\r\n").unwrap();
        let s2 = save(&p, "mein Text\n", (s.size, s.mtime), "replace").unwrap();
        assert!(s2.conflict);
        assert_eq!(fs::read(&p).unwrap(), b"von woanders\r\n");
        // als Kopie: beide bleiben
        let s3 = save(&p, "mein Text\n", (s.size, s.mtime), "copy").unwrap();
        assert!(s3.path.ends_with("notiz (Kopie).txt"));
        assert_eq!(fs::read(&p).unwrap(), b"von woanders\r\n");
        assert_eq!(fs::read(&s3.path).unwrap(), b"mein Text\r\n");
        // neue Datei: freier Name
        let n1 = create(&d, "").unwrap();
        let n2 = create(&d, "").unwrap();
        assert_eq!((n1.file_name().unwrap().to_str().unwrap(), n2.file_name().unwrap().to_str().unwrap()), ("Neue Textdatei.txt", "Neue Textdatei (2).txt"));
        let _ = fs::remove_dir_all(&d);
    }
}
