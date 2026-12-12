// Aufnahmedatum der Fotos der Testmenge (tools/compare-faces/labels.js) – nur lesend, nur das Datum.
// Aufruf: cargo run --release -p uf-core --example face_dates -- <labels-list.txt> <dates.json>
// Ausgabe: [ms je Foto in derselben Reihenfolge] – keine Pfade, keine Namen.
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let list = std::fs::read_to_string(&a[1])?;
    let cfg = uf_core::dates::DateCfg { utc_prefixes: vec!["PXL_".into()], video_date_from_name: true };
    let mut out = Vec::new();
    let (mut exif, mut name, mut mtime) = (0, 0, 0);
    for line in list.lines().filter(|l| !l.trim().is_empty()) {
        let p = std::path::Path::new(line.trim());
        let m = uf_core::meta::read(p, false);
        let mt = std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0);
        let fname = p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
        let r = uf_core::dates::resolve(false, &fname, m.meta_date, mt, &cfg);
        match r.src {
            uf_core::dates::SRC_EXIF => exif += 1,
            uf_core::dates::SRC_MTIME => mtime += 1,
            _ => name += 1,
        }
        out.push(r.ms);
    }
    eprintln!("{} Fotos: EXIF {exif}, Dateiname {name}, Aenderungsdatum {mtime}", out.len());
    std::fs::write(&a[2], serde_json::to_string(&out)?)?;
    Ok(())
}
