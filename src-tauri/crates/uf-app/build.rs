fn main() {
    // wie tauri-build: cfg(desktop) bzw. cfg(mobile) je nach Ziel
    println!("cargo::rustc-check-cfg=cfg(desktop)");
    println!("cargo::rustc-check-cfg=cfg(mobile)");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if os == "android" || os == "ios" {
        println!("cargo:rustc-cfg=mobile");
    } else {
        println!("cargo:rustc-cfg=desktop");
    }
    // Lizenzen fest ins Programm (am Handy liegen die Ressourcen in der APK, nicht als Dateien):
    // $OUT_DIR/licenses.rs = [(Dateiname, Text)] aus <Repo>/licenses und <Repo>/LICENSE
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("licenses.rs");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut items = vec![];
    if let Ok(rd) = std::fs::read_dir(root.join("licenses")) {
        let mut files: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
        files.sort();
        for p in files {
            items.push((p.file_name().unwrap().to_string_lossy().to_string(), p));
        }
    }
    let lic = root.join("LICENSE");
    if lic.is_file() {
        items.push(("LICENSE-unforget.txt".into(), lic));
    }
    let body: String = items.iter().map(|(n, p)| format!("({n:?}, include_str!({:?})),\n", p.display().to_string())).collect();
    std::fs::write(&out, format!("pub const LICENSES: &[(&str, &str)] = &[\n{body}];\n")).unwrap();
    println!("cargo:rerun-if-changed=../../../licenses");
    println!("cargo:rerun-if-changed=../../../LICENSE");
    build_id(&root);
}

/// Build-Kennung fuer „Über“ und den Versionsabgleich (M08): Commit (aus .git gelesen, ohne git-Programm; im Quellpaket
/// ohne .git: $UF_COMMIT oder „-“) und Baudatum (UTC). Neu bei jedem Commit (.git/HEAD, refs).
fn build_id(root: &std::path::Path) {
    let git = root.join(".git");
    let commit = std::env::var("UF_COMMIT").ok().filter(|s| !s.is_empty()).or_else(|| {
        let head = std::fs::read_to_string(git.join("HEAD")).ok()?;
        let head = head.trim();
        let id = match head.strip_prefix("ref: ") {
            Some(r) => std::fs::read_to_string(git.join(r)).ok().map(|s| s.trim().to_string()).or_else(|| {
                std::fs::read_to_string(git.join("packed-refs")).ok()?.lines().find(|l| l.ends_with(&format!(" {r}"))).map(|l| l[..40.min(l.len())].to_string())
            })?,
            None => head.to_string(),
        };
        Some(id.chars().take(7).collect())
    });
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    // Tage seit 1970 -> Datum (proleptischer Gregorianischer Kalender)
    let z = secs / 86400 + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    println!("cargo:rustc-env=UF_BUILD={} {y:04}-{m:02}-{d:02}", commit.unwrap_or_else(|| "-".into()));
    println!("cargo:rerun-if-env-changed=UF_COMMIT");
    for p in ["HEAD", "refs/heads", "packed-refs"] {
        if git.join(p).exists() {
            println!("cargo:rerun-if-changed={}", git.join(p).display());
        }
    }
}
