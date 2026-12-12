// Inhaltssuche auf Deutsch mit dem echten Modell (src-tauri/models/siglip2; fehlt es, wird der Test uebersprungen):
// deutsche Alltagsbegriffe muessen dem englischen Begriff jetzt deutlich naeher sein als vorher.
use uf_core::clip;

fn cos(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[test]
fn deutsche_begriffe_wie_englische() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/siglip2");
    if !dir.join("clip.json").is_file() {
        eprintln!("Modell fehlt – übersprungen");
        return;
    }
    let mut t = clip::Text::new(&dir, 2).unwrap();
    for (de, en) in [("Vogel", "bird"), ("Hund", "dog"), ("Auto", "car"), ("Vögel", "bird"), ("rotes Auto", "red car"), ("Sonnenuntergang am Meer", "sunset at the sea")] {
        let e_en = t.embed(en).unwrap();
        let vorher = cos(&t.embed(de).unwrap(), &e_en);
        let jetzt = cos(&t.embed_query(de).unwrap(), &e_en);
        eprintln!("{de:<26} vorher {vorher:.3}  jetzt {jetzt:.3}");
        assert!(jetzt > 0.9, "{de}: {jetzt}");
        assert!(jetzt > vorher, "{de}: {jetzt} <= {vorher}");
    }
    // englische Suchtexte bleiben genau gleich (abgestimmte Treffergrenze)
    assert_eq!(t.embed_query("bird").unwrap(), t.embed("bird").unwrap());
}
