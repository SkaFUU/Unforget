// Metadaten einer oder mehrerer Dateien anzeigen (zum Pruefen neuer Formate):
//   cargo run -p uf-core --example meta -- <Datei> [...]
fn main() {
    for a in std::env::args().skip(1) {
        let p = std::path::Path::new(&a);
        let video = p.extension().map(|e| uf_core::meta::is_video_ext(&e.to_string_lossy().to_lowercase())).unwrap_or(false);
        println!("== {a}");
        println!("{:?}", uf_core::meta::read(p, video));
        if !video {
            let f = std::fs::File::open(p).unwrap();
            match exif::Reader::new().read_from_container(&mut std::io::BufReader::new(f)) {
                Ok(e) => {
                    for f in e.fields() {
                        println!("  {} {:?} = {}", f.tag, f.ifd_num, f.display_value());
                    }
                }
                Err(e) => println!("  EXIF-Fehler: {e}"),
            }
        }
    }
}
