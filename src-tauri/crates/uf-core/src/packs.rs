// Zusatzpakete (Modelle): Gesichter, Texterkennung, Inhaltssuche. Am PC sind sie im Programm enthalten; am Handy kommen
// sie nur auf Wunsch dazu (App bleibt klein). Ein Paket ist eine ZIP-Datei mit fester Groesse und SHA-256 (packs.json,
// erzeugt von tools/packs.mjs). Entpackt wird in <Datenordner>/models – dort sucht das Programm zuerst.
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Pack {
    pub id: String,
    pub file: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Deserialize, Debug)]
pub struct Catalog {
    /// Adresse des Ordners mit den Paketen (Release-Anhaenge), mit „/“ am Ende
    pub base: String,
    pub packs: Vec<Pack>,
}

/// Paketliste dieser Version (fest eingebaut, damit nur gepruefte Dateien installiert werden)
pub fn catalog() -> Catalog {
    serde_json::from_str(include_str!("packs.json")).expect("packs.json")
}

/// Datei, an der man ein installiertes Paket erkennt (relativ zu models/)
pub fn marker(id: &str) -> &'static str {
    match id {
        "faces" => "yunet.onnx",
        "ocr" => "ocr/rec.onnx",
        "clip" => "siglip2/clip.json",
        _ => "",
    }
}

#[derive(Serialize, Debug)]
pub struct Info {
    pub id: String,
    pub size: u64,
    /// im Datenordner installiert (laesst sich entfernen)
    pub installed: bool,
    /// im Programm enthalten (PC)
    pub builtin: bool,
}

/// Stand aller Pakete. data = <Datenordner>/models, builtin = Modelle im Programm
pub fn list(data: &Path, builtin: &Path) -> Vec<Info> {
    catalog()
        .packs
        .into_iter()
        .map(|p| Info {
            installed: data.join(marker(&p.id)).is_file(),
            builtin: builtin.join(marker(&p.id)).is_file(),
            id: p.id,
            size: p.size,
        })
        .collect()
}

pub fn find(id: &str) -> Result<Pack> {
    catalog().packs.into_iter().find(|p| p.id == id).ok_or_else(|| anyhow!("unbekanntes Paket {id}"))
}

/// SHA-256 einer Datei (hex)
pub fn sha256(p: &Path) -> Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Heruntergeladenes Paket pruefen (Groesse, Pruefsumme) und nach dest entpacken; die Liste der Dateien merken
pub fn install_zip(zip: &Path, pack: &Pack, dest: &Path) -> Result<()> {
    let len = std::fs::metadata(zip)?.len();
    if len != pack.size {
        bail!("Paket unvollständig ({len} statt {} Bytes)", pack.size);
    }
    if sha256(zip)? != pack.sha256 {
        bail!("Prüfsumme des Pakets stimmt nicht – es wird nicht installiert");
    }
    std::fs::create_dir_all(dest)?;
    let mut z = zip::ZipArchive::new(std::fs::File::open(zip)?).context("Paket ist keine ZIP-Datei")?;
    let mut files = Vec::new();
    for i in 0..z.len() {
        let mut e = z.by_index(i)?;
        // nur Pfade innerhalb von models/ (kein ../)
        let Some(rel) = e.enclosed_name() else { bail!("ungültiger Pfad im Paket") };
        let out = dest.join(&rel);
        if e.is_dir() {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(d) = out.parent() {
            std::fs::create_dir_all(d)?;
        }
        let part = PathBuf::from(format!("{}.part", out.display()));
        let mut w = std::fs::File::create(&part)?;
        std::io::copy(&mut e, &mut w)?;
        drop(w);
        std::fs::rename(&part, &out)?;
        files.push(rel.to_string_lossy().replace('\\', "/"));
    }
    std::fs::write(dest.join(format!(".{}.files", pack.id)), files.join("\n"))?;
    Ok(())
}

/// Paket aus dem Datenordner entfernen (nur seine Dateien)
pub fn remove(id: &str, dest: &Path) -> Result<()> {
    let list = dest.join(format!(".{id}.files"));
    let text = std::fs::read_to_string(&list).unwrap_or_default();
    for rel in text.lines().filter(|l| !l.is_empty() && !l.contains("..")) {
        let _ = std::fs::remove_file(dest.join(rel));
    }
    // leere Unterordner (ocr/, siglip2/)
    for rel in text.lines() {
        if let Some((d, _)) = rel.rsplit_once('/') {
            let _ = std::fs::remove_dir(dest.join(d));
        }
    }
    let _ = std::fs::remove_file(list);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn install_and_remove() {
        let dir = std::env::temp_dir().join(format!("uf-packs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zp = dir.join("p.zip");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&zp).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("ocr/rec.onnx", o).unwrap();
            z.write_all(b"modell").unwrap();
            z.start_file("ocr/rec.yml", o).unwrap();
            z.write_all(b"zeichen").unwrap();
            z.finish().unwrap();
        }
        let p = Pack { id: "ocr".into(), file: "p.zip".into(), size: std::fs::metadata(&zp).unwrap().len(), sha256: sha256(&zp).unwrap() };
        let dest = dir.join("models");
        // falsche Pruefsumme / Groesse: nichts installiert
        assert!(install_zip(&zp, &Pack { sha256: "0".repeat(64), ..p.clone() }, &dest).is_err());
        assert!(install_zip(&zp, &Pack { size: 1, ..p.clone() }, &dest).is_err());
        assert!(!dest.join("ocr/rec.onnx").exists());
        install_zip(&zp, &p, &dest).unwrap();
        assert_eq!(std::fs::read(dest.join("ocr/rec.onnx")).unwrap(), b"modell");
        assert!(list(&dest, &dir.join("nix")).iter().any(|i| i.id == "ocr" && i.installed && !i.builtin));
        remove("ocr", &dest).unwrap();
        assert!(!dest.join("ocr").exists());
        // ZIP mit ../ wird abgelehnt
        let bad = dir.join("bad.zip");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&bad).unwrap());
            z.start_file("../boese.txt", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b"x").unwrap();
            z.finish().unwrap();
        }
        let bp = Pack { id: "faces".into(), file: "bad.zip".into(), size: std::fs::metadata(&bad).unwrap().len(), sha256: sha256(&bad).unwrap() };
        assert!(install_zip(&bad, &bp, &dest).is_err());
        assert!(!dir.join("boese.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
