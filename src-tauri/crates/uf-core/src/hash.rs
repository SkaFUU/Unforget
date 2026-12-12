// Inhalts-Hash zum Wiedererkennen einer Datei unabhaengig vom Pfad (verschoben, umbenannt, auf dem Handy).
// Schnell auch uebers Netzlaufwerk: Groesse + BLAKE3 ueber die ersten und letzten 256 KB (kleine Dateien ganz).
// Fotos unterscheiden sich praktisch immer schon im Kopf (EXIF, Vorschaubild), Videos am Ende (moov/Index).
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

const PART: u64 = 256 * 1024;

pub fn quick_hash(path: &Path) -> io::Result<(String, u64)> {
    let mut f = File::open(path)?;
    let size = f.metadata()?.len();
    let mut h = blake3::Hasher::new();
    h.update(b"uf1");
    h.update(&size.to_le_bytes());
    if size <= 2 * PART {
        let mut buf = Vec::with_capacity(size as usize);
        f.read_to_end(&mut buf)?;
        h.update(&buf);
    } else {
        let mut buf = vec![0u8; PART as usize];
        f.read_exact(&mut buf)?;
        h.update(&buf);
        f.seek(SeekFrom::Start(size - PART))?;
        f.read_exact(&mut buf)?;
        h.update(&buf);
    }
    Ok((h.finalize().to_hex()[..32].to_string(), size))
}
