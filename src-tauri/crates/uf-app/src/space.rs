// 0.4 „Platz schaffen“ am Handy (wie bei Google Fotos): Fotos/Videos/WhatsApp/Screenshots, die älter als ein gewähltes
// Datum sind und nachweislich am eigenen PC/Server liegen, vom Handy entfernen.
//   - Nachweis: der PC/Server rechnet die Prüfsumme an seiner Datei neu (Anfrage „present“, syncwire::present_path);
//     was er nicht bestätigt, bleibt am Handy
//   - Favoriten bleiben standardmäßig
//   - entfernt wird in den Papierkorb am Handy (fileman::trash, 30 Tage, wiederherstellbar); der PC behält alles
//   - die Galerie zeigt das Foto weiter (Tabelle offload, Vorschaubild bleibt; das Original holt fetch() bei Bedarf
//     vom PC/Server, Anfrage „hget“)
// Aufrufbar am Handy (space_plan/space_free) und vom PC über den Live-Kanal (live.rs).
use crate::*;
use uf_core::rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use uf_core::syncrules as r;
use uf_core::syncwire as w;

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Opts {
    /// nur Dateien älter als dieser Zeitpunkt (ms)
    pub before: i64,
    /// photos | videos | whatsapp | screenshots
    pub kinds: Vec<String>,
    #[serde(default = "yes")]
    pub keep_fav: bool,
}
fn yes() -> bool {
    true
}

#[derive(Serialize, Default, Debug)]
pub struct Plan {
    /// wird frei (nachweislich am PC/Server)
    pub files: usize,
    pub bytes: u64,
    /// passt zur Auswahl, liegt aber (noch) nicht nachweislich am PC/Server – bleibt
    pub kept_files: usize,
    pub kept_bytes: u64,
    /// je Art: (Dateien, Bytes), nur was frei wird
    pub by_kind: HashMap<String, (usize, u64)>,
    pub free: Option<u64>,
    pub total: Option<u64>,
    /// Name des PCs/Servers
    pub pc: String,
}

#[derive(Serialize, Default, Debug)]
pub struct Freed {
    pub files: usize,
    pub bytes: u64,
    pub failed: Vec<String>,
    /// im Papierkorb (für „Papierkorb jetzt leeren“)
    pub trash: Vec<String>,
}

struct Cand {
    asset: Option<i64>,
    path: PathBuf,
    size: u64,
    hash: String,
    kind: &'static str,
}

struct Pc {
    me: String,
    host: String,
    key: Vec<u8>,
    name: String,
}
fn pc(c: &Connection) -> anyhow::Result<Pc> {
    let me = uf_core::changes::device(c)?;
    let p = crate::syncnet::current_pc(c)?.filter(|p| p.owner != "other").ok_or_else(|| anyhow::anyhow!("Nicht mit einem PC oder Server verbunden"))?;
    let key = w::peer_key(c, &p.device)?.ok_or_else(|| anyhow::anyhow!("Bitte neu verbinden"))?;
    let host = p.addr.clone().ok_or_else(|| anyhow::anyhow!("Adresse unbekannt – einmal abgleichen"))?;
    Ok(Pc { me, host, key, name: p.name })
}

/// Art nach Ordner (WhatsApp, Screenshots) bzw. Foto/Video
fn kind_of(path: &Path, video: bool) -> &'static str {
    let l = path.to_string_lossy().to_lowercase().replace('\\', "/");
    if l.contains("/whatsapp/") || l.contains("/com.whatsapp/") {
        "whatsapp"
    } else if l.contains("/screenshots/") || l.contains("/screenshot/") {
        "screenshots"
    } else if video {
        "videos"
    } else {
        "photos"
    }
}

/// Kandidaten am Handy: eingelesene Fotos/Videos im Speicher des Handys; dazu WhatsApp-Medien, die nicht in der
/// Bibliothek sind (Prüfsumme hier gerechnet)
fn candidates(c: &Connection, o: &Opts) -> anyhow::Result<Vec<Cand>> {
    let want: HashSet<&str> = o.kinds.iter().map(String::as_str).collect();
    let favs: HashSet<i64> = if o.keep_fav { uf_core::db::fav_list(&c)?.into_iter().collect() } else { HashSet::new() };
    let mut s = c.prepare(
        "SELECT a.id, a.hash, a.kind, f.size, r.path, f.rel_path, COALESCE(a.taken_at, a.mtime, 0)
         FROM asset a JOIN file f ON f.asset_id=a.id JOIN root r ON r.id=f.root_id
         WHERE a.kind IN ('photo','video')
           AND a.id NOT IN (SELECT asset_id FROM trash)",
    )?;
    let rows: Vec<(i64, String, String, i64, String, String, i64)> =
        s.query_map([], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?, x.get(4)?, x.get(5)?, x.get(6)?)))?.collect::<Result<_, _>>()?;
    let mut out = vec![];
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for (id, hash, kind, size, root, rel, when) in rows {
        let p = uf_core::library::abs_path(&root, &rel);
        if !p.starts_with(r::PHONE_ROOT) || when >= o.before || favs.contains(&id) {
            continue;
        }
        let k = kind_of(&p, kind == "video");
        if !want.contains(k) || !p.is_file() {
            continue;
        }
        seen.insert(p.clone());
        out.push(Cand { asset: Some(id), path: p, size: size.max(0) as u64, hash, kind: k });
    }
    // WhatsApp-Medien ausserhalb der Bibliothek (Bilder, Videos, Sprachnachrichten, Dokumente der Chats)
    if want.contains("whatsapp") {
        for base in ["Android/media/com.whatsapp/WhatsApp/Media", "WhatsApp/Media"] {
            let root = Path::new(r::PHONE_ROOT).join(base);
            let mut todo = vec![root];
            while let Some(d) = todo.pop() {
                let Ok(rd) = std::fs::read_dir(&d) else { continue };
                for e in rd.flatten() {
                    let p = e.path();
                    let Ok(ft) = e.file_type() else { continue };
                    if ft.is_dir() {
                        if !e.file_name().to_string_lossy().starts_with('.') {
                            todo.push(p);
                        }
                        continue;
                    }
                    if seen.contains(&p) || e.file_name().to_string_lossy().starts_with('.') {
                        continue;
                    }
                    let Ok(m) = e.metadata() else { continue };
                    let mt = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(i64::MAX);
                    if mt >= o.before {
                        continue;
                    }
                    let Ok((hash, size)) = uf_core::hash::quick_hash(&p) else { continue };
                    out.push(Cand { asset: None, path: p, size, hash, kind: "whatsapp" });
                }
            }
        }
    }
    Ok(out)
}

/// beim PC/Server nachfragen, welche Prüfsummen dort nachweislich als Datei liegen
fn verified(pc: &Pc, hashes: &[String]) -> anyhow::Result<HashSet<String>> {
    let mut ok = HashSet::new();
    for ch in hashes.chunks(500) {
        let body = serde_json::to_vec(&w::Have { hashes: ch.to_vec() })?;
        let r = crate::syncnet::post(&pc.host, "present", &pc.me, &pc.key, &body, 120).map_err(|e| {
            if e.to_string().contains("unbekannte Anfrage") {
                anyhow::anyhow!("Unforget auf „{}“ ist älter – dort auf 0.4 aktualisieren, dann geht „Platz schaffen“.", pc.name)
            } else {
                e
            }
        })?;
        let v: Value = serde_json::from_slice(&r)?;
        for h in v.get("present").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            ok.insert(h.to_string());
        }
    }
    Ok(ok)
}

fn plan_inner(c: &Connection, o: &Opts) -> anyhow::Result<(Plan, Vec<Cand>)> {
    let pc = pc(c)?;
    let cands = candidates(c, o)?;
    let hashes: Vec<String> = cands.iter().map(|x| x.hash.clone()).collect::<HashSet<_>>().into_iter().collect();
    let ok = verified(&pc, &hashes)?;
    let mut plan = Plan { pc: pc.name.clone(), ..Default::default() };
    let mut go = vec![];
    for x in cands {
        if ok.contains(&x.hash) {
            plan.files += 1;
            plan.bytes += x.size;
            let e = plan.by_kind.entry(x.kind.to_string()).or_default();
            e.0 += 1;
            e.1 += x.size;
            go.push(x);
        } else {
            plan.kept_files += 1;
            plan.kept_bytes += x.size;
        }
    }
    if let Some((free, total)) = uf_core::platform::disk_space(Path::new(r::PHONE_ROOT)) {
        plan.free = Some(free);
        plan.total = Some(total);
    }
    Ok((plan, go))
}

pub fn plan(app: &AppHandle, o: &Opts) -> anyhow::Result<Plan> {
    let c = app.state::<AppState>().db.conn()?;
    Ok(plan_inner(&c, o)?.0)
}

/// Ausführen: Vorschaubild sichern, merken (offload), in den Papierkorb am Handy
pub fn free(app: &AppHandle, o: &Opts) -> anyhow::Result<Freed> {
    let st = app.state::<AppState>();
    let c = st.db.conn()?;
    let (_, go) = plan_inner(&c, o)?;
    let mut out = Freed::default();
    // Orte einmal laden statt je Datei (M20: Speicherplatz/canonicalize je Datei war am Handy sehr langsam)
    let bases = uf_core::fileman::Bases::load(&c)?;
    for x in go {
        if let Some(id) = x.asset {
            // Vorschaubild bleibt in der Galerie – vor dem Entfernen erzeugen
            let _ = uf_core::library::ensure_thumb(&st.db, &st.cache, id);
            c.execute(
                "INSERT OR REPLACE INTO offload(asset_id, hash, path, size, at) VALUES(?,?,?,?,?)",
                uf_core::rusqlite::params![id, x.hash, x.path.to_string_lossy(), x.size as i64, db::now_ms()],
            )?;
        }
        let p = x.path.to_string_lossy().to_string();
        match uf_core::fileman::trash_in(&c, &bases, std::slice::from_ref(&p)) {
            Ok(r) if r.done > 0 => {
                out.files += 1;
                out.bytes += x.size;
                out.trash.extend(r.paths);
            }
            Ok(r) => {
                out.failed.extend(r.failed);
                if let Some(id) = x.asset {
                    let _ = c.execute("DELETE FROM offload WHERE asset_id=?", [id]);
                }
            }
            Err(e) => {
                out.failed.push(format!("{}: {e}", x.path.display()));
                if let Some(id) = x.asset {
                    let _ = c.execute("DELETE FROM offload WHERE asset_id=?", [id]);
                }
            }
        }
    }
    uf_core::fileman::forget_usage(Path::new(r::PHONE_ROOT));
    let _ = app.emit("files-changed", ());
    let _ = app.emit("library-changed", ());
    Ok(out)
}

/// Original eines vom Handy entfernten Fotos (für Bildansicht/Video): einmal vom PC/Server holen, im Cache halten.
/// None = nicht ausgelagert (dann gilt der normale Pfad).
pub fn fetch(db: &uf_core::db::Db, cache_root: &Path, asset: i64) -> anyhow::Result<Option<PathBuf>> {
    let c = db.conn()?;
    let row: Option<(String, String)> = c
        .query_row("SELECT hash, path FROM offload WHERE asset_id=?", [asset], |x| Ok((x.get(0)?, x.get(1)?)))
        .optional()?;
    let Some((hash, path)) = row else { return Ok(None) };
    // wieder da (aus dem Papierkorb geholt): die Datei selbst
    if Path::new(&path).is_file() {
        return Ok(Some(PathBuf::from(path)));
    }
    let ext = Path::new(&path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let dir = cache_root.join("ausgelagert");
    std::fs::create_dir_all(&dir)?;
    let dst = dir.join(format!("{hash}.{ext}"));
    if dst.is_file() {
        return Ok(Some(dst));
    }
    let pc = pc(&c)?;
    drop(c);
    let part = dir.join(format!("{hash}.part"));
    let mut f = std::fs::File::create(&part)?;
    let mut off = 0u64;
    loop {
        let req = serde_json::json!({ "cmd": "hget", "hash": hash, "offset": off });
        let r = crate::syncnet::post(&pc.host, "fm", &pc.me, &pc.key, &crate::filenet::pack(&req, &[])?, 120)?;
        let (head, data) = crate::filenet::unpack(&r)?;
        let total = serde_json::from_slice::<Value>(head)?.get("total").and_then(Value::as_u64).unwrap_or(0);
        std::io::Write::write_all(&mut f, data)?;
        off += data.len() as u64;
        if data.is_empty() || off >= total {
            break;
        }
    }
    drop(f);
    anyhow::ensure!(uf_core::hash::quick_hash(&part)?.0 == hash, "Prüfsumme passt nicht");
    std::fs::rename(&part, &dst)?;
    Ok(Some(dst))
}

#[uf_cmd::command]
pub async fn space_plan(app: AppHandle, opts: Value) -> R<Plan> {
    crate::async_runtime::spawn_blocking(move || plan(&app, &serde_json::from_value(opts)?)).await.map_err(err)?.map_err(err)
}

#[uf_cmd::command]
pub async fn space_free(app: AppHandle, opts: Value) -> R<Freed> {
    crate::async_runtime::spawn_blocking(move || free(&app, &serde_json::from_value(opts)?)).await.map_err(err)?.map_err(err)
}

/// PC/Server: dasselbe für ein gekoppeltes Handy über den Live-Kanal (Unforget muss dort offen sein)
#[uf_cmd::command]
pub async fn phone_space(state: State<'_, AppState>, device: String, free: bool, opts: Value) -> R<Value> {
    crate::phonefs::check_owner(&state, &device)?;
    crate::async_runtime::spawn_blocking(move || crate::live::rpc(&device, if free { "space_free" } else { "space_plan" }, opts, Duration::from_secs(if free { 600 } else { 180 })))
        .await
        .map_err(err)?
}
