// 0.4: Was ein Konto aufrufen darf. Verwalter: alle Befehle. Mitglieder: nur die Liste unten (alles andere –
// Einstellungen des Servers, Bibliotheksordner, Handys, Papierkorb, Ordnen, Export, Pfade – bleibt beim Verwalter).
// Befehle mit Foto-/Gesichts-Nummern pruefen fuer jedes Konto, ob es sie sehen (lesen) bzw. aendern (schreiben)
// darf; Listen filtert der Kern selbst (nas.rs, view_ids). Unbekannt = verboten.
use serde_json::Value;
use uf_core::nas::Scope;
use uf_core::rusqlite::Connection;

#[derive(Clone, Copy, Debug)]
enum A {
    /// keine Nummern
    No,
    /// Foto/Dokument sehen: Argument (Zahl bzw. Liste)
    See(&'static str),
    /// Foto/Dokument aendern
    Write(&'static str),
    /// Gesicht(er): das Foto dazu sehen
    Face(&'static str),
    /// Handy (Geraete-Kennung): Mitglieder nur eigene Handys (nas_phone); fehlt sie, ist es der Server selbst – nein
    Phone(&'static str),
}

/// Befehle fuer Mitglieder (und die Pruefung der Argumente, die fuer alle Konten gilt)
const MEMBER: &[(&str, A)] = &[
    // App, Anzeige
    ("app_version", A::No),
    ("app_build", A::No),
    ("licenses", A::No),
    ("settings_get", A::No),
    ("clip_status", A::No),
    ("packs_list", A::No),
    ("index_status", A::No),
    ("task_status", A::No),
    ("ui_log", A::No),
    ("libraries_list", A::No),
    ("libraries_select", A::No),
    // Fotos, Karte, Suche (Ergebnisse filtert der Kern)
    ("timeline", A::No),
    ("geo", A::No),
    ("geo_place", A::No),
    ("search", A::No),
    ("search_warm", A::No),
    // A3: Kameras und Zeitraum fuer die Suchfilter – nur aus Fotos, die das Konto sieht (search.rs)
    ("search_facets", A::No),
    ("photos_of", A::No),
    ("folder_photos", A::No),
    // Ordnerleiste in „Fotos“ (0.4): der Befehl filtert auf die Freigaben des Kontos
    ("folders", A::No),
    ("asset_detail", A::See("id")),
    ("asset_albums", A::See("id")),
    ("asset_faces", A::See("id")),
    ("fav_list", A::No),
    ("fav_set", A::See("ids")),
    // Papierkorb in Fotos: loeschen mit Schreibrecht; Liste/Wiederherstellen/Leeren filtert der Befehl
    ("trash_delete", A::Write("ids")),
    ("trash_list", A::No),
    ("trash_restore", A::No),
    ("trash_purge", A::No),
    // 0.4.5 Doppelte Dateien: Liste und Löschen prüft der Kern je Pfad (sehen alle Kopien, schreiben am Ort)
    ("dups_list", A::No),
    ("dups_trash", A::No),
    // Dateien (Rechte prueft der Kern je Pfad, fileman.rs)
    ("fm_places", A::No),
    ("fm_list", A::No),
    ("fm_page", A::No),
    // 0.4 Handy als Speicherort, Platz schaffen: nur eigene Handys (phonefs::owner_ok prüft das Konto)
    ("phone_places", A::No),
    ("phone_fm", A::No),
    ("phone_space", A::No),
    ("fm_usage", A::No),
    ("fm_mkdir", A::No),
    ("fm_rename", A::No),
    ("fm_transfer", A::No),
    ("fm_trash", A::No),
    ("fm_trash_list", A::No),
    ("fm_trash_restore", A::No),
    ("fm_trash_purge", A::No),
    // 0.4 Ansehen aus „Dateien“: PDF-Seitenzahl (Rechte prüft fview::src je Pfad wie in „Dateien“)
    ("fv_pdf", A::No),
    // Textdateien: lesen/schreiben/neu – Lese- bzw. Schreibrecht prüft der Kern je Pfad (fileman::allow)
    ("ft_read", A::No),
    ("ft_save", A::No),
    ("fd_stat", A::No),
    ("fd_save", A::No),
    ("fd_restore", A::No),
    ("ft_new", A::No),
    // Bearbeiten (Schreibrecht in der Freigabe)
    ("edit_rotate", A::Write("id")),
    ("edit_crop", A::Write("id")),
    ("edit_apply", A::Write("id")),
    ("date_fix", A::Write("ids")),
    // Alben
    ("albums_list", A::No),
    ("album_photos", A::No),
    ("album_create", A::See("ids")),
    ("album_add", A::See("ids")),
    // Personen (Namen gelten fuer den Haushalt, gezeigt nur mit eigenen Fotos)
    ("people_view", A::No),
    ("people_busy", A::No),
    ("people_names", A::No),
    ("group_photos", A::No),
    ("face_name", A::Face("id")),
    ("face_candidates", A::Face("id")),
    ("people_set", A::Face("ids")),
    ("people_assign", A::Face("ids")),
    // A5.5: nur Personen, von denen das Konto ein Foto sieht (prueft der Befehl, People::denied)
    ("people_rename", A::No),
    ("people_birth", A::No),
    ("people_done", A::No),
    // Dokumente
    ("docs_list", A::No),
    ("docs_counts", A::No),
    ("docs_upcoming", A::No),
    ("docs_find_text", A::No),
    ("docs_rules", A::No),
    ("docs_detail", A::See("id")),
    ("docs_layer", A::See("id")),
    ("docs_region", A::See("id")),
    // 0.4.2 „Text“ im Betrachter: nur lesen, nichts gespeichert
    ("photo_text", A::See("id")),
    ("fv_text", A::No),
    ("docs_set", A::Write("id")),
    ("docs_due_set", A::Write("id")),
    ("docs_due_done", A::Write("id")),
    ("docs_rotate", A::Write("id")),
    // Handys (0.4): eigene koppeln, sehen, einrichten, trennen; Ziele prueft der Kern (nur wo das Konto schreiben darf)
    ("sync_state", A::No),
    ("sync_fetch", A::No),
    ("sync_invite", A::No),
    ("sync_invite_stop", A::No),
    ("sync_rename", A::Phone("device")),
    ("sync_unpair_plan", A::Phone("device")),
    ("sync_unpair", A::Phone("device")),
    ("folders_view", A::Phone("device")),
    ("folders_setup_done", A::Phone("device")),
    ("folders_pending", A::No),
    ("photos_set", A::Phone("device")),
    ("rule_save", A::Phone("device")),
    ("rule_remove", A::Phone("device")),
    ("rule_hint", A::Phone("device")),
    ("job_add", A::Phone("device")),
    ("job_cancel", A::Phone("device")),
    ("job_estimate", A::Phone("device")),
    ("job_add_files", A::Phone("device")),
    ("phone_list", A::Phone("device")),
    ("phone_ask_access", A::Phone("device")),
    ("pc_dirs", A::No),
    ("sync_default_target", A::No),
    // 1.2.6: Ordnerwähler (nur beschreibbare Freigaben des Kontos, files.rs) und eigenes Ziel des eigenen Handys
    // (target_move lässt Mitgliedern nur kind „phone“, Pfad mit Schreibrecht)
    ("dirs_list", A::No),
    ("target_move", A::Phone("device")),
    // 1.3 Auf Fernseher abspielen: nur sichtbare Fotos; Sitzungen anderer Konten sieht/steuert der Befehl nicht
    // (cast/mod.rs); Fernseher von Hand eintragen ja, entfernen nur der Verwalter
    ("cast_devices", A::No),
    ("cast_add_ip", A::No),
    ("cast_start", A::See("ids")),
    ("cast_ctl", A::No),
    ("cast_status", A::No),
];

fn nums(args: &Value, key: &str) -> Vec<i64> {
    match args.get(key) {
        Some(Value::Number(n)) => n.as_i64().into_iter().collect(),
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_i64).collect(),
        _ => vec![],
    }
}

fn face_asset(c: &Connection, face: i64) -> Option<i64> {
    c.query_row("SELECT asset_id FROM face WHERE id=?", [face], |r| r.get(0)).ok()
}

/// Darf das Konto den Befehl mit diesen Argumenten aufrufen?
pub fn check(c: &Connection, s: &Scope, cmd: &str, args: &Value) -> Result<(), String> {
    let rule = MEMBER.iter().find(|(n, _)| *n == cmd).map(|x| x.1);
    let Some(rule) = rule else {
        return if s.admin { Ok(()) } else { Err("Das darf nur ein Verwalter.".into()) };
    };
    // 1.2.6: Mitglieder ändern nur das Ziel ihres Handys – andere Ziele sind Sache des Verwalters (nicht „dein Handy“)
    if cmd == "target_move" && !s.admin && args.get("kind").and_then(Value::as_str) != Some("phone") {
        return Err("Das darf nur ein Verwalter.".into());
    }
    let deny = || Err::<(), String>("Kein Zugriff auf dieses Foto oder Dokument.".into());
    let e = |x: anyhow::Error| x.to_string();
    match rule {
        A::No => Ok(()),
        A::See(k) => {
            for id in nums(args, k) {
                if !s.sees_asset(c, id).map_err(e)? {
                    return deny();
                }
            }
            Ok(())
        }
        A::Write(k) => {
            for id in nums(args, k) {
                if !s.sees_asset(c, id).map_err(e)? || !s.writes_asset(c, id).map_err(e)? {
                    return Err("Dafür fehlt das Schreibrecht in dieser Freigabe.".into());
                }
            }
            Ok(())
        }
        A::Face(k) => {
            for f in nums(args, k) {
                match face_asset(c, f) {
                    Some(a) if s.sees_asset(c, a).map_err(e)? => {}
                    _ => return deny(),
                }
            }
            Ok(())
        }
        A::Phone(k) => {
            if s.admin {
                return Ok(());
            }
            let dev = args.get(k).and_then(Value::as_str).unwrap_or_default();
            if !dev.is_empty() && uf_core::nas::phones_of(c, s.account).map_err(e)?.iter().any(|d| d == dev) {
                Ok(())
            } else {
                Err("Das ist nicht dein Handy.".into())
            }
        }
    }
}

/// M10: Ereignisse gehen an alle angemeldeten Browser – je Verbindung nur, was das Konto sehen darf.
/// index-progress: Ordner/Fehler nur bei sichtbarem Ordner (wie index_status). Übertragungen, Umzug, Ordnen und
/// Handy-Pfade: Mitglieder bekommen Zahlen und Zustände, keine Datei-/Ordnernamen (die Ereignisse sind nicht je Konto).
/// Alle anderen Ereignisse tragen nur „hat sich geändert“ bzw. Zahlen und gehen unverändert.
pub fn event_for(s: &Scope, event: &str, payload: &Value) -> Value {
    const NAMED: &[&str] = &["remote-progress", "move-progress", "task-progress", "phone-list"];
    match event {
        "index-progress" => match serde_json::from_value::<uf_core::index::Progress>(payload.clone()) {
            Ok(p) => serde_json::to_value(p.for_scope(s)).unwrap_or(Value::Null),
            Err(_) => Value::Null,
        },
        e if NAMED.contains(&e) && !s.admin => redact(payload),
        // 1.3: Fernseher-Wiedergabe nur an das Konto, das sie gestartet hat (und Verwalter)
        "cast-status" if !s.admin && payload.get("owner").and_then(Value::as_i64) != Some(s.account) => Value::Null,
        _ => payload.clone(),
    }
}

/// Texte leeren ausser Zustandsfeldern (Richtung, Phase, Zustand, Grund, Geräte-Kennung)
fn redact(v: &Value) -> Value {
    const KEEP: &[&str] = &["dir", "phase", "state", "reason", "device"];
    fn go(v: &Value, key: &str) -> Value {
        match v {
            Value::String(_) if KEEP.contains(&key) => v.clone(),
            Value::String(_) => Value::String(String::new()),
            Value::Array(a) => Value::Array(a.iter().filter(|x| !x.is_string() || KEEP.contains(&key)).map(|x| go(x, key)).collect()),
            Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), go(x, k))).collect()),
            _ => v.clone(),
        }
    }
    go(v, "")
}

/// Bilder/Dateien ueber /uf/<art>/<nummer>: gehoeren sie zu einem sichtbaren Foto/Dokument?
pub fn check_uf(c: &Connection, s: &Scope, path: &str) -> bool {
    let mut it = path.trim_start_matches('/').split('/');
    let (Some(kind), Some(id)) = (it.next(), it.next().and_then(|x| x.parse::<i64>().ok())) else { return false };
    let asset = match kind {
        "thumb" | "view" | "page" | "file" | "motion" => Some(id),
        "face" | "facectx" => face_asset(c, id),
        // fremde Dateien („Öffnen mit“) gibt es am Server nicht
        _ => None,
    };
    let Some(a) = asset else { return false };
    if s.sees_asset(c, a).unwrap_or(false) {
        return true;
    }
    // Vorschaubild im Papierkorb: die Datei liegt nicht mehr in der Bibliothek; erlaubt, wenn das Konto den
    // Papierkorb-Eintrag sieht (Schreibrecht am alten Ort, wie trash_list)
    kind == "thumb" && uf_core::trash::list(c).map(|l| l.iter().any(|e| e.asset_id == a && s.writes(&e.path))).unwrap_or(false)
}

/// Befehle fuer Mitglieder (Oberflaeche: /api/account info „cmds“; Tests)
pub fn member_commands() -> Vec<&'static str> {
    MEMBER.iter().map(|x| x.0).collect()
}
