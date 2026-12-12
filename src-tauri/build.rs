fn main() {
    // Lizenzen bettet jetzt crates/uf-app/build.rs ein (0.3.0).
    // Oberflaeche wird ins Programm eingebettet: eigene rerun-Zeilen schalten Cargos Standard ab,
    // daher ui/ ausdruecklich beobachten (sonst bleibt eine alte Oberflaeche in APK/Installer)
    println!("cargo:rerun-if-changed=../ui");
    tauri_build::build()
}
