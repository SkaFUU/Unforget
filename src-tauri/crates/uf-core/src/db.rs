// SQLite-Datenbank im App-Datenordner. Jeder Aufruf holt sich eine eigene Verbindung (WAL: Lesen und Schreiben parallel).
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Stufe der Datenbank, die diese Version anlegt (steht in der Tabelle uf_schema, ab 17).
const VERSION: i64 = 25;
/// Stufe, die eine ältere Unforget-Version mindestens kennen muss, um die Datenbank zu öffnen – steht in
/// PRAGMA user_version (0.3.0 prüft nur diesen Wert und lehnt alles über 16 ab, die App startet dann nicht).
/// Regel: Schritte, die nur neue Tabellen anlegen, erhöhen nur VERSION; ältere Versionen lesen die Datenbank weiter.
/// COMPAT nur erhöhen, wenn ältere Versionen vorhandene Tabellen sonst falsch lesen oder schreiben würden
/// (auch neue Spalten ohne Vorgabewert, da alte INSERTs sie nicht kennen).
const COMPAT: i64 = 16;

/// 1.2.6: Schreibsperre im Hintergrund kurz halten (die Oberfläche wartet sonst). Wer länger als 200 ms schreibt
/// oder wartet, kommt ins Protokoll – höchstens 30 Mal je Start, damit es klein bleibt.
/// Hintergrund-Transaktion beginnen. Das Warten auf die Sperre (ein anderer hält sie) zählt nicht als
/// eigene Sperrzeit; ab 200 ms Warten eine eigene Zeile im Protokoll. Ende mit tx_end.
pub fn tx_begin<'a>(c: &'a mut Connection, what: &str) -> Result<(rusqlite::Transaction<'a>, std::time::Instant)> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let t0 = std::time::Instant::now();
    let tx = c.transaction()?;
    let ms = t0.elapsed().as_millis();
    if ms >= 200 && N.fetch_add(1, Ordering::Relaxed) < 30 {
        crate::uflog!("db", "lange auf Schreibsperre gewartet: {what} {ms} ms");
    }
    Ok((tx, std::time::Instant::now()))
}

/// 1.2.6: Transaktion aus tx_begin abschließen; ist sie lang, steht im Protokoll auch, wie viel davon das
/// Abschließen (commit) war
pub fn tx_end(tx: rusqlite::Transaction<'_>, what: &str, t0: std::time::Instant) -> Result<()> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let body = t0.elapsed().as_millis();
    tx.commit()?;
    let ms = t0.elapsed().as_millis();
    if ms >= 200 && N.fetch_add(1, Ordering::Relaxed) < 30 {
        crate::uflog!("db", "lange Schreibsperre: {what} {ms} ms (davon Abschluss {} ms)", ms - body);
    }
    Ok(())
}

#[derive(Clone)]
pub struct Db {
    path: PathBuf,
}

const FULL: &str = "Der Speicherplatz ist voll.";
const TROUBLE: &str = "Unforget kommt gerade nicht an seine Datenbank. Bitte noch einmal versuchen.";
/// Ordner der zuletzt geöffneten Datenbank (für die Frage nach dem freien Platz)
static DIR: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Fehler beim Lesen/Schreiben der Datenbank in verständlichen Worten; alles andere bleibt. Auf ganz voller Platte
/// meldet SQLite oft nur „disk I/O error“, darum zählt dann der freie Platz. Die Meldung von SQLite hängt als Ursache dran.
pub fn plain(e: anyhow::Error) -> anyhow::Error {
    let free = || {
        let d = DIR.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
        Some(crate::platform::disk_space(&d)?.0)
    };
    plain_with(e, free)
}
fn plain_with(e: anyhow::Error, free: impl FnOnce() -> Option<u64>) -> anyhow::Error {
    use rusqlite::ErrorCode as K;
    let head = e.to_string();
    if head == FULL || head == TROUBLE {
        return e;
    }
    let Some(code) = e.downcast_ref::<rusqlite::Error>().and_then(|x| x.sqlite_error_code()) else { return e };
    let s = match code {
        K::DiskFull => FULL,
        K::SystemIoFailure | K::CannotOpen => match free() {
            Some(n) if n < 1 << 20 => FULL,
            _ => TROUBLE,
        },
        _ => return e,
    };
    crate::uflog!("db", "{s} ({head})");
    e.context(s)
}
/// wie plain, für Befehle, die speichern
pub fn unsaved(e: anyhow::Error) -> anyhow::Error {
    let e = plain(e);
    match e.to_string().as_str() {
        FULL => e.context("Der Speicherplatz ist voll. Nichts gespeichert."),
        TROUBLE => e.context("Unforget kommt gerade nicht an seine Datenbank. Nichts gespeichert."),
        _ => e,
    }
}

impl Db {
    pub fn open(path: &Path) -> Result<Db> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        *DIR.lock().unwrap_or_else(|e| e.into_inner()) = path.parent().map(Path::to_path_buf);
        let db = Db { path: path.to_path_buf() };
        let c = db.conn()?;
        // WAL bleibt in der Datei gespeichert; einmal beim Öffnen reicht. In conn() wartete es auf jede
        // Schreibsperre (gemessen bis 1,2 s) – auch reine Lesebefehle hingen dann.
        c.pragma_update(None, "journal_mode", "WAL")?;
        migrate(&c)?;
        checkpointer(&db.path);
        Ok(db)
    }

    pub fn conn(&self) -> Result<Connection> {
        self.connect().map_err(plain)
    }
    fn connect(&self) -> Result<Connection> {
        let mut c = Connection::open(&self.path)?;
        c.busy_timeout(Duration::from_secs(15))?;
        c.pragma_update(None, "synchronous", "NORMAL")?;
        c.pragma_update(None, "foreign_keys", "ON")?;
        // 1.2.6: das Übertragen aus dem WAL in die Datenbank macht ein eigener Faden (checkpointer) – sonst trifft es
        // den, der gerade schreibt, z. B. einen Klick in der Oberfläche (gemessen bis 0,8 s). Hier nur als Notbremse.
        c.pragma_update(None, "wal_autocheckpoint", 20000)?;
        // Transaktionen holen die Schreibsperre gleich am Anfang: sonst bricht eine Transaktion, die erst liest
        // und dann schreibt, sofort mit „database is locked“ ab, wenn das Einlesen gerade schreibt (busy_timeout
        // greift dann nicht) – am Handy z. B. zweimal schnell drehen
        c.set_transaction_behavior(rusqlite::TransactionBehavior::Immediate);
        Ok(c)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// 1.2.6: WAL im Hintergrund in die Datenbank übertragen (PASSIVE: wartet auf niemanden, hält keine
/// Schreibsperre). Einmal je Datenbank; endet, wenn die Datei weg ist (Tests).
/// Nicht zu oft: ist die WAL ganz übertragen, fängt der nächste Schreiber sie von vorn an und schreibt sie dabei
/// fest auf die Platte (fsync) – unter Sperre, beim Einlesen gemessen bis 0,9 s. Darum während des Schreibens
/// höchstens alle 30 s, sonst sobald 6 s lang nichts geschrieben wurde (das Einlesen pausiert oft ein paar Sekunden).
/// Solange geschrieben wird, bleibt seine Verbindung offen: schließt die letzte Verbindung, überträgt SQLite die
/// ganze WAL und löscht sie – ebenfalls unter Sperre (das Einlesen öffnet und schließt laufend). Ist 6 s lang
/// nichts geschrieben worden, schließt er sie, damit die Datei nicht gesperrt bleibt.
fn checkpointer(path: &Path) {
    static STARTED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
    {
        let mut s = STARTED.lock().unwrap_or_else(|e| e.into_inner());
        if s.iter().any(|p| p == path) {
            return;
        }
        s.push(path.to_path_buf());
    }
    let path = path.to_path_buf();
    let _ = std::thread::Builder::new().name("db-checkpoint".into()).spawn(move || {
        let mut last_ckpt = std::time::Instant::now();
        // In Ruhe: Größe und Zeitstempel der -wal beim Schließen. Erst wenn sich die ändern, wird wieder geöffnet –
        // sonst hielte das Nachsehen selbst die Datei immer wieder offen.
        let wal = PathBuf::from(format!("{}-wal", path.display()));
        let wal_sig = || std::fs::metadata(&wal).ok().map(|m| (m.len(), m.modified().ok()));
        let mut rest: Option<Option<(u64, Option<std::time::SystemTime>)>> = None;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            // die ganze Runde unter KEEP: let_go wartet sie ab und findet die Verbindung danach sicher
            let mut keep = KEEP.lock().unwrap_or_else(|e| e.into_inner());
            if !path.exists() {
                keep.retain(|k| k.0 != path);
                STARTED.lock().unwrap_or_else(|e| e.into_inner()).retain(|p| p != &path);
                return;
            }
            let held = keep.iter().position(|k| k.0 == path);
            if held.is_none() && rest.as_ref().is_some_and(|s| *s == wal_sig()) {
                continue;
            }
            rest = None;
            let (c, last, quiet) = match held {
                Some(i) => {
                    let k = keep.swap_remove(i);
                    (k.1, k.2, k.3)
                }
                None => match Connection::open(&path) {
                    Ok(c) => {
                        let _ = c.busy_timeout(Duration::from_millis(100));
                        (c, -1, 0)
                    }
                    Err(_) => continue,
                },
            };
            let ver: i64 = c.query_row("PRAGMA data_version", [], |r| r.get(0)).unwrap_or(-2);
            let quiet = if ver == last { quiet + 1 } else { 0 };
            let idle = quiet >= 3;
            if idle || last_ckpt.elapsed() >= Duration::from_secs(30) {
                let t0 = std::time::Instant::now();
                let _ = c.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()));
                last_ckpt = std::time::Instant::now();
                let ms = t0.elapsed().as_millis();
                if ms >= 1000 {
                    crate::uflog!("db", "WAL übertragen: {ms} ms (im Hintergrund)");
                }
            }
            if !idle {
                keep.push((path.clone(), c, ver, quiet));
            } else {
                drop(c);
                rest = Some(wal_sig());
            }
        }
    });
}

/// Vom checkpointer offen gehaltene Verbindungen: Datei, Verbindung, ihr letzter Stand (data_version ändert sich,
/// wenn andere Verbindungen schreiben) und wie viele Runden schon nichts geschrieben wurde
static KEEP: std::sync::Mutex<Vec<(PathBuf, Connection, i64, u32)>> = std::sync::Mutex::new(Vec::new());

/// Gehaltene Verbindung sofort schließen – vor dem Umbenennen oder Löschen der Datenbank (Windows sperrt offene
/// Dateien). Der checkpointer öffnet sie erst wieder, wenn die Datei noch da ist.
pub fn let_go(path: &Path) {
    KEEP.lock().unwrap_or_else(|e| e.into_inner()).retain(|k| k.0 != path);
}

fn migrate(c: &Connection) -> Result<()> {
    migrate_until(c, VERSION)
}

/// Schritte bis einschliesslich Version max (Tests: alte Datenbanken nachbauen)
fn migrate_until(c: &Connection, max: i64) -> Result<()> {
    let uv: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0))?;
    // user_version = nötige Lesestufe; darüber kann diese Version die Datenbank nicht sicher benutzen
    if uv > VERSION {
        anyhow::bail!("Datenbank ist von einer neueren Unforget-Version ({uv})");
    }
    let level: Option<i64> = c
        .query_row("SELECT level FROM uf_schema WHERE id = 1", [], |r| r.get(0))
        .optional()
        .or_else(|e| if e.to_string().contains("no such table") { Ok(None) } else { Err(e) })?;
    // eigene Stufe: aus uf_schema (eine neuere Version kann mehr eingetragen haben), sonst user_version
    let v = level.unwrap_or(uv).max(uv);
    if v < 1 && max >= 1 {
        c.execute_batch(&format!("BEGIN;\n{}\nPRAGMA user_version = 1;\nCOMMIT;", include_str!("schema.sql")))?;
    }
    if v < 2 && max >= 2 {
        // Inhaltssuche: Bildmerkmale je Asset (fp16), model = Kennung des Modells; emb NULL = nicht lesbar
        c.execute_batch(
            "BEGIN;
             CREATE TABLE clip(
               asset_id INTEGER PRIMARY KEY REFERENCES asset(id) ON DELETE CASCADE,
               model    TEXT NOT NULL,
               emb      BLOB
             );
             PRAGMA user_version = 2;
             COMMIT;",
        )?;
    }
    if v < 3 && max >= 3 {
        // Favoriten (haengen am Asset, bleiben also beim Verschieben/Umbenennen erhalten)
        c.execute_batch(
            "BEGIN;
             CREATE TABLE fav(
               asset_id INTEGER PRIMARY KEY REFERENCES asset(id) ON DELETE CASCADE,
               added    INTEGER NOT NULL
             );
             PRAGMA user_version = 3;
             COMMIT;",
        )?;
    }
    if v < 4 && max >= 4 {
        // Papierkorb (trash.rs): wo die Datei war und wo sie jetzt liegt; batch = ein Loeschvorgang
        c.execute_batch(
            "BEGIN;
             CREATE TABLE trash(
               id        INTEGER PRIMARY KEY,
               asset_id  INTEGER NOT NULL REFERENCES asset(id) ON DELETE CASCADE,
               root_id   INTEGER NOT NULL REFERENCES root(id) ON DELETE CASCADE,
               rel_path  TEXT    NOT NULL,
               trash_rel TEXT    NOT NULL,
               size      INTEGER NOT NULL,
               mtime     INTEGER NOT NULL,
               batch     INTEGER NOT NULL,
               deleted   INTEGER NOT NULL
             );
             PRAGMA user_version = 4;
             COMMIT;",
        )?;
    }
    if v < 5 && max >= 5 {
        // Bearbeiten (edit.rs): Datum von Hand; im Papierkorb auch Sicherungen der Originale (kind='backup')
        // samt Umrechnung der Bildkoordinaten seit dem Original (xform, JSON mit 6 Zahlen)
        c.execute_batch(
            "BEGIN;
             ALTER TABLE asset ADD COLUMN date_fix INTEGER;
             ALTER TABLE trash ADD COLUMN kind TEXT NOT NULL DEFAULT 'deleted';
             ALTER TABLE trash ADD COLUMN xform TEXT;
             PRAGMA user_version = 5;
             COMMIT;",
        )?;
    }
    if v < 6 && max >= 6 {
        // Dokumente (docs.rs): Kennzahlen je Asset, Volltext in doc_fts (rowid = asset_id).
        // dtype … due werden aus dem Text bestimmt; user = Korrekturen von Hand (JSON, haben Vorrang).
        // device/updated: fuer den spaeteren Abgleich zwischen Geraeten.
        c.execute_batch(
            "BEGIN;
             CREATE TABLE doc(
               asset_id  INTEGER PRIMARY KEY REFERENCES asset(id) ON DELETE CASCADE,
               pages     INTEGER,
               chars     INTEGER NOT NULL DEFAULT 0,
               src       TEXT,
               needs_ocr INTEGER NOT NULL DEFAULT 0,
               title     TEXT,
               dtype     TEXT,
               doc_date  INTEGER,
               amount    REAL,
               currency  TEXT,
               sender    TEXT,
               due       INTEGER,
               user      TEXT NOT NULL DEFAULT '{}',
               device    TEXT NOT NULL,
               updated   INTEGER NOT NULL
             );
             CREATE VIRTUAL TABLE doc_fts USING fts5(name, body, tokenize = 'unicode61 remove_diacritics 2');
             -- Suche mitten im Wort (\"schnitzel\" findet \"Schweinschnitzel\"): Dreiergruppen, ohne Umlaut-Unterschied
             CREATE VIRTUAL TABLE doc_tri USING fts5(name, body, tokenize = 'trigram remove_diacritics 1');
             -- Texterkennung (ocr.rs): erkannte Zeilen je Seite mit Lage (JSON), fuer Markierungen im Bild und D3
             CREATE TABLE doc_page(
               asset_id INTEGER NOT NULL REFERENCES asset(id) ON DELETE CASCADE,
               page     INTEGER NOT NULL,
               width    INTEGER NOT NULL,
               height   INTEGER NOT NULL,
               rotated  INTEGER NOT NULL DEFAULT 0,
               lines    TEXT    NOT NULL,
               PRIMARY KEY(asset_id, page)
             );
             CREATE INDEX root_area ON root(area);
             CREATE INDEX asset_area ON asset(area) WHERE area<>'photos';
             PRAGMA user_version = 6;
             COMMIT;",
        )?;
    }
    if v < 7 && max >= 7 {
        // Fristen je Dokument (facts.rs; doc.due bleibt ungenutzt): eine je Art (pay|warranty|cancel|end).
        // src 'auto' = aus dem Text (wird bei neuer Auswertung ersetzt), 'user' = von Hand (at NULL = von Hand entfernt).
        // Vorschlaege „Ist das ein Dokument?“ aus den Fotos: state 1 = ist eines (Asset wandert nach area='documents'), 0 = keines.
        c.execute_batch(
            "BEGIN;
             CREATE TABLE doc_due(
               asset_id INTEGER NOT NULL REFERENCES asset(id) ON DELETE CASCADE,
               kind     TEXT    NOT NULL,
               at       INTEGER,
               src      TEXT    NOT NULL DEFAULT 'auto',
               done     INTEGER NOT NULL DEFAULT 0,
               device   TEXT    NOT NULL,
               updated  INTEGER NOT NULL,
               PRIMARY KEY(asset_id, kind)
             );
             CREATE INDEX doc_due_at ON doc_due(at) WHERE done=0 AND at IS NOT NULL;
             CREATE TABLE doc_pick(
               asset_id INTEGER PRIMARY KEY REFERENCES asset(id) ON DELETE CASCADE,
               state    INTEGER NOT NULL,
               device   TEXT    NOT NULL,
               updated  INTEGER NOT NULL
             );
             PRAGMA user_version = 7;
             COMMIT;",
        )?;
    }
    if v < 8 && max >= 8 {
        // Aenderungsprotokoll fuer den Abgleich zwischen Geraeten (changes.rs): neuester Stand je (kind, key);
        // eigene Alben bekommen eine geraeteunabhaengige Kennung
        c.execute_batch(
            "BEGIN;
             CREATE TABLE change(
               seq    INTEGER PRIMARY KEY AUTOINCREMENT,
               at     INTEGER NOT NULL,
               device TEXT    NOT NULL,
               kind   TEXT    NOT NULL,
               key    TEXT    NOT NULL,
               value  TEXT
             );
             CREATE UNIQUE INDEX change_key ON change(kind, key);
             ALTER TABLE album ADD COLUMN uid TEXT;
             PRAGMA user_version = 8;
             COMMIT;",
        )?;
    }
    if v < 9 && max >= 9 {
        // Steuermappe/UVA: USt je Satz (JSON [{rate, net, vat}]) und Eingang/Ausgang (in|out) aus dem Text;
        // Dokument-Ordner mit eigenen Ausgangsrechnungen
        c.execute_batch(
            "BEGIN;
             ALTER TABLE doc ADD COLUMN vat TEXT;
             ALTER TABLE doc ADD COLUMN direction TEXT;
             ALTER TABLE root ADD COLUMN docs_out INTEGER NOT NULL DEFAULT 0;
             PRAGMA user_version = 9;
             COMMIT;",
        )?;
    }
    if v < 10 && max >= 10 {
        // Nach Ausschnitt finden (rules.rs): Bildmerkmale von Kacheln der ersten Seite, gespeicherte Suchen/Regeln, Logo-Treffer
        c.execute_batch(
            "BEGIN;
             CREATE TABLE doc_tile(
               asset_id INTEGER NOT NULL REFERENCES asset(id) ON DELETE CASCADE,
               idx      INTEGER NOT NULL,
               model    TEXT    NOT NULL,
               emb      BLOB    NOT NULL,
               PRIMARY KEY(asset_id, idx)
             );
             CREATE TABLE doc_rule(
               id      INTEGER PRIMARY KEY,
               name    TEXT    NOT NULL,
               kind    TEXT    NOT NULL,
               text    TEXT,
               emb     BLOB,
               model   TEXT,
               sender  TEXT,
               dtype   TEXT,
               auto    INTEGER NOT NULL DEFAULT 0,
               device  TEXT    NOT NULL,
               created INTEGER NOT NULL
             );
             CREATE TABLE doc_rule_hit(
               asset_id INTEGER NOT NULL REFERENCES asset(id) ON DELETE CASCADE,
               rule_id  INTEGER NOT NULL REFERENCES doc_rule(id) ON DELETE CASCADE,
               score    REAL    NOT NULL,
               PRIMARY KEY(asset_id, rule_id)
             );
             PRAGMA user_version = 10;
             COMMIT;",
        )?;
    }
    if v < 11 && max >= 11 {
        // Abgleich PC <-> Handy (sync.rs, syncnet.rs): gekoppelte Geraete mit eigenem Schluessel und Stand,
        // empfangene Fotos (Hash -> Datei im Zielordner), damit nichts doppelt kommt – auch nach dem Loeschen am Handy
        c.execute_batch(
            "BEGIN;
             CREATE TABLE peer(
               device     TEXT PRIMARY KEY,
               name       TEXT    NOT NULL,
               role       TEXT    NOT NULL,           -- pc | phone (die Rolle des anderen Geraets)
               key        BLOB    NOT NULL,           -- 32 Byte, aus dem QR-Code
               addr       TEXT,                       -- Handy: zuletzt erreichbare Adresse(n) des PCs
               added      INTEGER NOT NULL,
               seen       INTEGER,
               pulled_seq INTEGER NOT NULL DEFAULT 0, -- Stand des anderen, bis zu dem wir alles haben
               pushed_seq INTEGER NOT NULL DEFAULT 0  -- eigener Stand, bis zu dem der andere alles hat
             );
             CREATE TABLE received(
               hash    TEXT PRIMARY KEY,
               device  TEXT NOT NULL,
               path    TEXT NOT NULL,
               at      INTEGER NOT NULL
             );
             PRAGMA user_version = 11;
             COMMIT;",
        )?;
    }
    if v < 12 && max >= 12 {
        // Geraete und Teilen (share.rs): wessen Geraet (meins | jemand anderes), eigener Name fuer ein Geraet,
        // fester Ordner der Fotosicherung (bleibt beim Umbenennen), geteilte Alben, „Zu meinen Fotos“ und der
        // Schalter „Fotos dieses Geraets in meiner Zeitleiste“. Bestehende Kopplungen sind „meins“.
        c.execute_batch(
            "BEGIN;
             ALTER TABLE peer ADD COLUMN owner  TEXT NOT NULL DEFAULT 'mine';  -- mine | other
             ALTER TABLE peer ADD COLUMN alias  TEXT;                          -- eigener Name (nur hier)
             ALTER TABLE peer ADD COLUMN folder TEXT;                          -- Ordner der Sicherung im Zielordner
             UPDATE peer SET folder=name;
             ALTER TABLE album ADD COLUMN shared_from TEXT;                    -- geteilt von (Geraetekennung), NULL = eigenes
             ALTER TABLE album ADD COLUMN shared_name TEXT;                    -- Name des teilenden Geraets
             ALTER TABLE album ADD COLUMN gone INTEGER NOT NULL DEFAULT 0;     -- geteiltes Album „bei mir entfernt“
             CREATE TABLE album_share(                                         -- eigenes Album, geteilt mit einem Geraet
               album_key TEXT    NOT NULL,                                     -- manual:<uid>
               device    TEXT    NOT NULL,
               added     INTEGER NOT NULL,
               PRIMARY KEY(album_key, device)
             );
             ALTER TABLE received ADD COLUMN owner TEXT NOT NULL DEFAULT 'mine'; -- von einem fremden Geraet (bleibt nach dem Trennen)
             CREATE TABLE adopt(hash TEXT PRIMARY KEY, added INTEGER NOT NULL); -- fremdes Foto „zu meinen Fotos“
             CREATE TABLE peer_show(device TEXT PRIMARY KEY);                  -- fremdes Geraet: Fotos in der Zeitleiste
             PRAGMA user_version = 12;
             COMMIT;",
        )?;
    }
    if v < 13 && max >= 13 {
        // Geburtstag einer Person (freiwillig, „JJJJ-MM-TT“): hilft, Kinder ueber die Jahre richtig zuzuordnen
        c.execute_batch(
            "BEGIN;
             ALTER TABLE person ADD COLUMN birth TEXT;
             PRAGMA user_version = 13;
             COMMIT;",
        )?;
    }
    if v < 14 && max >= 14 {
        // „Fehlende neu übertragen“ (syncwire::resend_gone): empfangenes Foto, dessen Datei am PC fehlt, beim naechsten
        // Abgleich erneut anfordern (1 = angefordert; receive legt die Zeile neu an -> wieder 0).
        // Wie das Handy Fotos sendet (charging | always | off), meldet es beim Abgleich (ab 0.1.14; aeltere: NULL)
        c.execute_batch(
            "BEGIN;
             ALTER TABLE received ADD COLUMN resend INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE peer ADD COLUMN photos_when TEXT;
             PRAGMA user_version = 14;
             COMMIT;",
        )?;
    }
    if v < 15 && max >= 15 {
        // Bibliotheken am PC (libraries.rs): eigene, benannte Gruppen von Ordnern (z. B. „NAS“). „Dieser PC“ und je
        // Handy (Sync-Zielordner) ergeben sich von selbst. Nur lokal – Pfade gelten nur auf diesem PC, nicht abgleichen.
        c.execute_batch(
            "BEGIN;
             CREATE TABLE library(
               id      INTEGER PRIMARY KEY,
               name    TEXT    NOT NULL,
               created INTEGER NOT NULL
             );
             CREATE TABLE library_dir(
               library_id INTEGER NOT NULL REFERENCES library(id) ON DELETE CASCADE,
               path       TEXT    NOT NULL,
               PRIMARY KEY(library_id, path)
             );
             PRAGMA user_version = 15;
             COMMIT;",
        )?;
    }
    if v < 16 && max >= 16 {
        // Sync-Explorer (rules.rs): Regeln und Auftraege selbst stehen im Aenderungsprotokoll (change, Arten sync_rule
        // und sync_job); hier nur der lokale Stand: was je Regel/Auftrag angekommen ist, Fortschritt, Ordnerliste des
        // Handys und seine Faehigkeiten
        c.execute_batch(
            "BEGIN;
             CREATE TABLE sync_file(
               device  TEXT    NOT NULL,
               owner   TEXT    NOT NULL,
               rel     TEXT    NOT NULL,
               size    INTEGER NOT NULL,
               mtime   INTEGER NOT NULL,
               hash    TEXT    NOT NULL,
               pc_path TEXT    NOT NULL,
               at      INTEGER NOT NULL,
               PRIMARY KEY(device, owner, rel)
             );
             CREATE TABLE sync_progress(
               device     TEXT    NOT NULL,
               owner      TEXT    NOT NULL,
               state      TEXT    NOT NULL DEFAULT 'queued',
               files      INTEGER,
               bytes      INTEGER,
               done_files INTEGER NOT NULL DEFAULT 0,
               done_bytes INTEGER NOT NULL DEFAULT 0,
               pending    INTEGER,
               error      TEXT,
               at         INTEGER NOT NULL,
               PRIMARY KEY(device, owner)
             );
             CREATE TABLE phone_tree(
               device TEXT    NOT NULL,
               path   TEXT    NOT NULL,
               files  INTEGER NOT NULL,
               bytes  INTEGER NOT NULL,
               PRIMARY KEY(device, path)
             );
             ALTER TABLE peer ADD COLUMN tree_at INTEGER;
             ALTER TABLE peer ADD COLUMN caps TEXT;
             PRAGMA user_version = 16;
             COMMIT;",
        )?;
    }
    if v < 17 && max >= 17 {
        // 0.4 NAS (nur Server, nas.rs): Freigaben, Rechte je Konto, Handy gehoert einem Konto, persoenliche Favoriten.
        // Konten selbst (Name, Passwort) liegen in server-auth.json der Server-Huelle. Lokal, nie abgeglichen.
        c.execute_batch(
            "BEGIN;
             CREATE TABLE nas_share(
               id       INTEGER PRIMARY KEY,
               name     TEXT    NOT NULL UNIQUE COLLATE NOCASE,
               path     TEXT    NOT NULL,
               show     INTEGER NOT NULL DEFAULT 0,
               trash    INTEGER NOT NULL DEFAULT 1,
               net      INTEGER NOT NULL DEFAULT 1,
               personal INTEGER,
               created  INTEGER NOT NULL
             );
             CREATE TABLE nas_right(
               share_id INTEGER NOT NULL REFERENCES nas_share(id) ON DELETE CASCADE,
               account  INTEGER NOT NULL,
               level    INTEGER NOT NULL,
               PRIMARY KEY(share_id, account)
             );
             CREATE TABLE nas_phone(
               device  TEXT    PRIMARY KEY,
               account INTEGER NOT NULL
             );
             CREATE TABLE nas_fav(
               account  INTEGER NOT NULL,
               asset_id INTEGER NOT NULL REFERENCES asset(id) ON DELETE CASCADE,
               added    INTEGER NOT NULL,
               PRIMARY KEY(account, asset_id)
             );
             CREATE TABLE IF NOT EXISTS uf_schema(id INTEGER PRIMARY KEY CHECK(id = 1), level INTEGER NOT NULL);
             INSERT OR REPLACE INTO uf_schema(id, level) VALUES(1, 17);
             COMMIT;",
        )?;
    }
    if v < 18 && max >= 18 {
        // 0.4 „Platz schaffen“ (Handy, uf-app space.rs): vom Handy entfernt, weil nachweislich am PC/Server – die
        // Galerie zeigt das Foto weiter (Vorschaubild hier, Original bei Bedarf vom PC/Server). Nur neue Tabelle.
        c.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS offload(
               asset_id INTEGER PRIMARY KEY REFERENCES asset(id) ON DELETE CASCADE,
               hash     TEXT    NOT NULL,
               path     TEXT    NOT NULL,
               size     INTEGER NOT NULL,
               at       INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS uf_schema(id INTEGER PRIMARY KEY CHECK(id = 1), level INTEGER NOT NULL);
             INSERT INTO uf_schema(id, level) VALUES(1, 18) ON CONFLICT(id) DO UPDATE SET level = max(level, 18);
             COMMIT;",
        )?;
    }
    if v < 19 && max >= 19 {
        // 0.4 bewegte Fotos (motion.rs): je geprueftem Foto der Stand (hash) und, falls bewegt, die Art mit Lage des
        // Videos in der Datei bzw. dem MOV eines Live Photos (partner). kind NULL = geprueft, keine Bewegung.
        // Nur neue Tabelle: aeltere Versionen lesen die Datenbank weiter (COMPAT bleibt).
        c.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS motion(
               asset_id INTEGER PRIMARY KEY REFERENCES asset(id) ON DELETE CASCADE,
               hash     TEXT    NOT NULL,
               kind     TEXT,
               off      INTEGER,
               len      INTEGER,
               partner  INTEGER REFERENCES asset(id) ON DELETE SET NULL
             );
             CREATE INDEX IF NOT EXISTS motion_partner ON motion(partner);
             CREATE TABLE IF NOT EXISTS uf_schema(id INTEGER PRIMARY KEY CHECK(id = 1), level INTEGER NOT NULL);
             INSERT INTO uf_schema(id, level) VALUES(1, 19) ON CONFLICT(id) DO UPDATE SET level = max(level, 19);
             COMMIT;",
        )?;
    }
    if v < 20 && max >= 20 {
        // 1.0 M23: Index der vorhandenen Bildmerkmale. Die Inhaltssuche prueft je Suche, ob Merkmale dazugekommen
        // sind (clip::Index::refresh) – ohne Index las das die ganze Tabelle samt Merkmalen (35 000 Fotos: 0,25 s je
        // Abfrage, zwei je Suche beim Einlesen), mit Index wenige Millisekunden. Nur ein Index: COMPAT bleibt.
        c.execute_batch(
            "BEGIN;
             CREATE INDEX IF NOT EXISTS clip_ok ON clip(model, asset_id) WHERE emb IS NOT NULL;
             CREATE TABLE IF NOT EXISTS uf_schema(id INTEGER PRIMARY KEY CHECK(id = 1), level INTEGER NOT NULL);
             INSERT INTO uf_schema(id, level) VALUES(1, 20) ON CONFLICT(id) DO UPDATE SET level = max(level, 20);
             COMMIT;",
        )?;
    }
    if v < 21 && max >= 21 {
        // 1.2: geteilte Fotos am Handy merken, von welchem Gerät (Kennung, nicht Name) sie kamen – Trennen betrifft
        // nur dessen Fotos (shared_in). Freigabe-Option „Vorgängerversionen“ (nas_share.snapshots, Server).
        // Neue Tabelle und neue Spalte mit Vorgabewert: ältere Versionen lesen und schreiben weiter (COMPAT bleibt).
        c.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS shared_in(
               path   TEXT    PRIMARY KEY,
               hash   TEXT    NOT NULL,
               device TEXT    NOT NULL,
               at     INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS shared_in_device ON shared_in(device);
             ALTER TABLE nas_share ADD COLUMN snapshots INTEGER NOT NULL DEFAULT 0;
             CREATE TABLE IF NOT EXISTS uf_schema(id INTEGER PRIMARY KEY CHECK(id = 1), level INTEGER NOT NULL);
             INSERT INTO uf_schema(id, level) VALUES(1, 21) ON CONFLICT(id) DO UPDATE SET level = max(level, 21);
             COMMIT;",
        )?;
    }
    if v < 22 && max >= 22 {
        // 1.2.7: Protokoll (audit.rs) – wer hat in Freigaben gelöscht, umbenannt, verschoben; Lesezeiger im Journal.
        // Nur neue Tabellen (COMPAT bleibt).
        c.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS audit(
               id       INTEGER PRIMARY KEY,
               at       INTEGER NOT NULL,
               last     INTEGER NOT NULL,
               source   TEXT    NOT NULL,
               account  INTEGER,
               smb_user TEXT    NOT NULL DEFAULT '',
               ip       TEXT    NOT NULL DEFAULT '',
               host     TEXT    NOT NULL DEFAULT '',
               op       TEXT    NOT NULL,
               share_id INTEGER NOT NULL,
               dir      TEXT    NOT NULL,
               dir2     TEXT    NOT NULL DEFAULT '',
               path     TEXT    NOT NULL,
               path2    TEXT,
               n        INTEGER NOT NULL DEFAULT 1
             );
             CREATE INDEX IF NOT EXISTS audit_last ON audit(last);
             CREATE INDEX IF NOT EXISTS audit_share ON audit(share_id, id);
             CREATE INDEX IF NOT EXISTS audit_path ON audit(path);
             CREATE INDEX IF NOT EXISTS audit_dir ON audit(dir, last);
             CREATE TABLE IF NOT EXISTS audit_cursor(id INTEGER PRIMARY KEY CHECK(id = 1), cursor TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS uf_schema(id INTEGER PRIMARY KEY CHECK(id = 1), level INTEGER NOT NULL);
             INSERT INTO uf_schema(id, level) VALUES(1, 22) ON CONFLICT(id) DO UPDATE SET level = max(level, 22);
             COMMIT;",
        )?;
    }
    if v < 23 && max >= 23 {
        // Personen: Fragen, die mit „Weiß nicht“ oder „bleibt so“ beantwortet sind (kommen nicht wieder).
        // Nur eine neue Tabelle (COMPAT bleibt).
        c.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS face_asked(
               face_id INTEGER PRIMARY KEY REFERENCES face(id) ON DELETE CASCADE,
               at      INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS uf_schema(id INTEGER PRIMARY KEY CHECK(id = 1), level INTEGER NOT NULL);
             INSERT INTO uf_schema(id, level) VALUES(1, 23) ON CONFLICT(id) DO UPDATE SET level = max(level, 23);
             COMMIT;",
        )?;
    }
    if v < 24 && max >= 24 {
        // A5.5: „Fertig“ und Geburtstage von Mitgliedern (Handy, Umzug), die noch auf das Gesicht warten
        // (people::merge_member). Nur eine neue Tabelle (COMPAT bleibt).
        c.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS member_wait(
               id      INTEGER PRIMARY KEY,
               account INTEGER NOT NULL,
               at      INTEGER NOT NULL,
               device  TEXT    NOT NULL,
               kind    TEXT    NOT NULL,
               key     TEXT    NOT NULL,
               value   TEXT,
               UNIQUE(account, kind, key)
             );
             CREATE TABLE IF NOT EXISTS uf_schema(id INTEGER PRIMARY KEY CHECK(id = 1), level INTEGER NOT NULL);
             INSERT INTO uf_schema(id, level) VALUES(1, 24) ON CONFLICT(id) DO UPDATE SET level = max(level, 24);
             COMMIT;",
        )?;
    }
    if v < 25 && max >= 25 {
        // A4.18: Handy – automatische Zuordnungen vom PC/Server (autosync.rs), getrennt von den Namen von Hand.
        // Nur neue Tabellen (COMPAT bleibt).
        c.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS face_auto(
               face_id   INTEGER PRIMARY KEY REFERENCES face(id) ON DELETE CASCADE,
               person_id INTEGER NOT NULL REFERENCES person(id) ON DELETE CASCADE
             );
             CREATE INDEX IF NOT EXISTS face_auto_person ON face_auto(person_id);
             CREATE TABLE IF NOT EXISTS auto_sum(bucket TEXT PRIMARY KEY, sum TEXT NOT NULL, own TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS uf_schema(id INTEGER PRIMARY KEY CHECK(id = 1), level INTEGER NOT NULL);
             INSERT INTO uf_schema(id, level) VALUES(1, 25) ON CONFLICT(id) DO UPDATE SET level = max(level, 25);
             COMMIT;",
        )?;
    }
    if max >= VERSION {
        // Stufe festhalten (nie senken) und user_version auf die Lesestufe setzen – auch für Datenbanken aus
        // Vorabständen von 0.4, die noch user_version 17 eintrugen
        c.execute_batch(&format!(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS uf_schema(id INTEGER PRIMARY KEY CHECK(id = 1), level INTEGER NOT NULL);
             INSERT INTO uf_schema(id, level) VALUES(1, {lv}) ON CONFLICT(id) DO UPDATE SET level = max(level, excluded.level);
             PRAGMA user_version = {uv};
             COMMIT;",
            lv = v.max(VERSION),
            // hat eine neuere Version (mit uf_schema) eine höhere Lesestufe verlangt, bleibt sie
            uv = if level.is_some() { uv.max(COMPAT) } else { COMPAT }
        ))?;
    }
    Ok(())
}

// ---------- Favoriten ----------
/// Am Server haben Mitglieder eigene Favoriten (nas_fav); Verwalter, PC und Handy nutzen die gemeinsame Tabelle
fn member() -> Option<i64> {
    crate::nas::current().filter(|s| !s.admin).map(|s| s.account)
}

pub fn fav_list(c: &Connection) -> Result<Vec<i64>> {
    if let Some(acc) = member() {
        return crate::nas::fav_list(c, acc);
    }
    let mut s = c.prepare("SELECT asset_id FROM fav")?;
    let v = s.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
    Ok(v)
}

pub fn fav_set(c: &mut Connection, ids: &[i64], on: bool) -> Result<()> {
    if let Some(acc) = member() {
        return crate::nas::fav_set(c, acc, ids, on);
    }
    let tx = c.transaction()?;
    {
        let now = now_ms();
        let mut add = tx.prepare("INSERT OR IGNORE INTO fav(asset_id, added) SELECT id, ?2 FROM asset WHERE id=?1")?;
        let mut del = tx.prepare("DELETE FROM fav WHERE asset_id=?1")?;
        for &id in ids {
            if on {
                add.execute((id, now))?;
            } else {
                del.execute([id])?;
            }
        }
    }
    for &id in ids {
        crate::changes::fav(&tx, id, on)?;
    }
    tx.commit()?;
    Ok(())
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

// ---------- Einstellungen (Schluessel -> JSON) ----------
pub fn setting_get(c: &Connection, key: &str) -> Result<Option<serde_json::Value>> {
    let v: Option<String> = c.query_row("SELECT value FROM setting WHERE key = ?", [key], |r| r.get(0)).optional()?;
    Ok(v.and_then(|s| serde_json::from_str(&s).ok()))
}

/// Sprache der Oberflaeche ist Englisch (Einstellung lang, von der Oberflaeche gespeichert) – fuer Namen, die die App anlegt
pub fn lang_en(c: &Connection) -> bool {
    setting_get(c, "lang").ok().flatten().and_then(|v| v.as_str().map(|s| s == "en")).unwrap_or(false)
}

pub fn setting_set(c: &Connection, key: &str, value: &serde_json::Value) -> Result<()> {
    c.execute(
        "INSERT INTO setting(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        (key, value.to_string()),
    )?;
    Ok(())
}

pub fn settings_all(c: &Connection) -> Result<serde_json::Map<String, serde_json::Value>> {
    let mut st = c.prepare("SELECT key, value FROM setting")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut m = serde_json::Map::new();
    for r in rows {
        let (k, v) = r?;
        if let Ok(j) = serde_json::from_str(&v) {
            m.insert(k, j);
        }
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fehler der Datenbank in verständlichen Worten; ganz voll heißt bei SQLite oft „disk I/O error“
    #[test]
    fn clear_messages() {
        let e = |c: i32| anyhow::Error::from(rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(c), None));
        let p = |c, free: Option<u64>| plain_with(e(c), || free).to_string();
        assert_eq!(p(13, None), FULL);
        for c in [10, 778, 4874, 14] {
            assert_eq!(p(c, Some(8192)), FULL);
            assert_eq!(p(c, Some(1 << 30)), TROUBLE);
            assert_eq!(p(c, None), TROUBLE);
        }
        assert_eq!(p(5, Some(0)), e(5).to_string(), "gesperrt bleibt");
        assert_eq!(unsaved(plain(e(13))).to_string(), "Der Speicherplatz ist voll. Nichts gespeichert.");
        assert_eq!(unsaved(anyhow::anyhow!("anderes")).to_string(), "anderes");
    }

    /// Jede alte Version (mit Daten) laesst sich auf die neueste hochstufen; die Daten bleiben, die Abfragen laufen.
    #[test]
    fn migrate_every_version() {
        for start in 1..=VERSION {
            let c = Connection::open_in_memory().unwrap();
            c.pragma_update(None, "foreign_keys", "ON").unwrap();
            migrate_until(&c, start).unwrap();
            let v: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
            // ab 17 steht die Stufe in uf_schema; user_version bleibt bei der Lesestufe
            assert_eq!(v, start.min(COMPAT));
            // Daten wie in Version 1 (Spalten aus schema.sql)
            c.execute_batch(
                "INSERT INTO root(id, path, added) VALUES(1, 'C:/Fotos', 1);
                 INSERT INTO asset(id, hash, size, kind, ext, name, mtime, taken_at, day, created, updated)
                   VALUES(1, 'h1', 10, 'photo', 'jpg', 'a.jpg', 5, 1700000000000, 20231114, 1, 1),
                         (2, 'h2', 20, 'video', 'mp4', 'b.mp4', 5, 1700000000000, 20231114, 1, 1);
                 INSERT INTO file(asset_id, root_id, rel_path, dir, size, mtime) VALUES(1, 1, '2023/a.jpg', '2023', 10, 5), (2, 1, 'b.mp4', '', 20, 5);
                 INSERT INTO face(id, asset_id, idx, emb, model_ver) VALUES(1, 1, 0, x'00', 1);
                 INSERT INTO person(id, name, updated) VALUES(1, 'P1', 1);
                 INSERT INTO face_label(face_id, person_id, state, updated) VALUES(1, 1, 'confirmed', 1);
                 INSERT INTO album(id, kind, title, updated) VALUES(1, 'manual', 'Urlaub', 1);
                 INSERT INTO album_asset(album_id, asset_id) VALUES(1, 1);
                 INSERT INTO setting(key, value) VALUES('lang', '\"de\"');",
            )
            .unwrap();
            if start >= 3 {
                c.execute("INSERT INTO fav(asset_id, added) VALUES(2, 1)", []).unwrap();
            }
            if start >= 11 {
                c.execute("INSERT INTO peer(device, name, role, key, added) VALUES('ph1', 'Handy', 'phone', x'00', 1)", []).unwrap();
                c.execute("INSERT INTO received(hash, device, path, at) VALUES('h9', 'ph1', 'C:/Ziel/x.jpg', 1)", []).unwrap();
            }
            migrate(&c).unwrap();
            let v: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
            assert_eq!(v, COMPAT, "von {start}: Lesestufe für ältere Versionen");
            let lv: i64 = c.query_row("SELECT level FROM uf_schema", [], |r| r.get(0)).unwrap();
            assert_eq!(lv, VERSION, "von {start}");
            let n = |sql: &str| -> i64 { c.query_row(sql, [], |r| r.get(0)).unwrap() };
            assert_eq!((n("SELECT COUNT(*) FROM asset"), n("SELECT COUNT(*) FROM file"), n("SELECT COUNT(*) FROM face_label")), (2, 2, 1), "von {start}");
            assert_eq!(n("SELECT COUNT(*) FROM asset WHERE area='photos'"), 2);
            assert_eq!(n("SELECT COUNT(*) FROM fav"), if start >= 3 { 1 } else { 0 });
            // bestehende Kopplung: „meins“, Fotoordner = bisheriger Name
            if start >= 11 {
                let (owner, folder): (String, Option<String>) = c.query_row("SELECT owner, folder FROM peer WHERE device='ph1'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
                assert_eq!(owner, "mine", "von {start}");
                // von 11: Ordner = bisheriger Name; neu gekoppelt (12): wird beim ersten Foto festgelegt
                assert_eq!(folder.as_deref(), if start == 11 { Some("Handy") } else { None }, "von {start}");
                assert_eq!(crate::syncwire::peer_folder(&c, "ph1").unwrap(), "Handy");
                // empfangene Fotos: nicht neu angefordert, Sendeart des Handys noch unbekannt
                assert_eq!(n("SELECT COUNT(*) FROM received WHERE resend=0"), 1, "von {start}");
                assert_eq!(crate::syncwire::missing(&c, &["h9".into()]).unwrap().len(), 0);
                let pw: Option<String> = c.query_row("SELECT photos_when FROM peer WHERE device='ph1'", [], |r| r.get(0)).unwrap();
                assert_eq!(pw, None);
            }
            assert_eq!(n("SELECT COUNT(*) FROM album WHERE shared_from IS NULL AND gone=0"), 1);
            // Bibliotheken: anfangs keine eigenen; „Dieser PC“ umfasst alle Ordner
            assert_eq!(n("SELECT COUNT(*) FROM library"), 0, "von {start}");
            assert_eq!(crate::libraries::list(&c).unwrap().iter().filter(|l| l.kind == "pc").count(), 1, "von {start}");
            // Sync-Explorer: noch keine Regeln, Tabellen leer, Handy ohne Ordnerliste
            assert!(crate::syncrules::list(&c, None).unwrap().is_empty(), "von {start}");
            assert_eq!(n("SELECT COUNT(*) FROM sync_file") + n("SELECT COUNT(*) FROM sync_progress") + n("SELECT COUNT(*) FROM phone_tree"), 0);
            if start >= 11 {
                assert_eq!(n("SELECT COUNT(*) FROM peer WHERE tree_at IS NULL AND caps IS NULL"), 1, "von {start}");
            }
            // NAS (0.4): keine Freigaben, keine Rechte, alles sichtbar wie bisher
            assert_eq!(n("SELECT COUNT(*) FROM nas_share") + n("SELECT COUNT(*) FROM nas_right") + n("SELECT COUNT(*) FROM nas_phone") + n("SELECT COUNT(*) FROM nas_fav"), 0, "von {start}");
            // bewegte Fotos (0.4): noch nichts geprueft, die Zeitleiste zeigt alles
            assert_eq!(n("SELECT COUNT(*) FROM motion"), 0, "von {start}");
            // 1.0 (Stufe 20): Index der vorhandenen Bildmerkmale fuer die Inhaltssuche (M23)
            assert_eq!(n("SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='clip_ok'"), 1, "von {start}");
            // 1.2 (Stufe 21): geteilte Fotos noch keinem Gerät zugeordnet; Freigaben ohne Vorgängerversionen
            assert_eq!(n("SELECT COUNT(*) FROM shared_in"), 0, "von {start}");
            assert_eq!(n("SELECT COUNT(*) FROM pragma_table_info('nas_share') WHERE name='snapshots' AND dflt_value='0'"), 1, "von {start}");
            assert_eq!(n("SELECT COUNT(*) FROM member_wait"), 0, "von {start}");
            assert_eq!(n("SELECT COUNT(*) FROM face_auto") + n("SELECT COUNT(*) FROM auto_sum"), 0, "von {start}");
            // Personen ohne Geburtstag (freiwillig)
            assert_eq!(n("SELECT COUNT(*) FROM person WHERE birth IS NULL"), 1, "von {start}");
            let fk: i64 = c.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| r.get(0)).unwrap();
            assert_eq!(fk, 0, "Fremdschluessel von {start}");
            let ok: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
            assert_eq!(ok, "ok");
            // die Abfragen der aktuellen Version laufen auf der hochgestuften Datenbank
            assert_eq!(crate::library::timeline(&c).unwrap().ids.len(), 2, "von {start}");
            assert_eq!(crate::docs::counts(&c).unwrap().docs, 0);
            assert!(crate::docs::list(&c, "rechnung", None).unwrap().is_empty());
            assert!(crate::docs::upcoming(&c).unwrap().is_empty());
            // noch einmal: nichts passiert
            migrate(&c).unwrap();
        }
        // neuere Datenbank als das Programm: ablehnen statt kaputtmachen
        let c = Connection::open_in_memory().unwrap();
        c.pragma_update(None, "user_version", VERSION + 1).unwrap();
        assert!(migrate(&c).is_err());
    }

    /// Ältere Versionen (0.3.0 prüft user_version <= 16) öffnen eine Datenbank von 0.4; Vorabstände mit
    /// user_version 17 werden umgestellt; eine spätere Stufe mit nur neuen Tabellen öffnet diese Version weiter.
    #[test]
    fn older_versions_can_open() {
        let uv = |c: &Connection| -> i64 { c.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap() };
        let lv = |c: &Connection| -> i64 { c.query_row("SELECT level FROM uf_schema", [], |r| r.get(0)).unwrap() };
        // neu angelegt
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        assert!(uv(&c) <= 16, "0.3.0 muss sie öffnen können");
        // Vorabstand von 0.4: user_version 17, ohne uf_schema
        let c = Connection::open_in_memory().unwrap();
        migrate_until(&c, 16).unwrap();
        c.execute_batch("CREATE TABLE nas_share(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE, path TEXT NOT NULL, show INTEGER NOT NULL DEFAULT 0, trash INTEGER NOT NULL DEFAULT 1, net INTEGER NOT NULL DEFAULT 1, personal INTEGER, created INTEGER NOT NULL);
             CREATE TABLE nas_right(share_id INTEGER NOT NULL, account INTEGER NOT NULL, level INTEGER NOT NULL, PRIMARY KEY(share_id, account));
             CREATE TABLE nas_phone(device TEXT PRIMARY KEY, account INTEGER NOT NULL);
             CREATE TABLE nas_fav(account INTEGER NOT NULL, asset_id INTEGER NOT NULL, added INTEGER NOT NULL, PRIMARY KEY(account, asset_id));
             INSERT INTO nas_share(name, path, created) VALUES('Anna', '/srv/a', 1);
             PRAGMA user_version = 17;").unwrap();
        migrate(&c).unwrap();
        assert_eq!((uv(&c), lv(&c)), (COMPAT, VERSION));
        assert_eq!(c.query_row("SELECT COUNT(*) FROM nas_share", [], |r| r.get::<_, i64>(0)).unwrap(), 1, "Daten bleiben");
        // 1.1 kennt die Spalte snapshots (Stufe 21) nicht: ihr INSERT geht weiter, die Option ist dann aus
        c.execute("INSERT INTO nas_share(name, path, created) VALUES('Ben', '/srv/b', 1)", []).unwrap();
        assert_eq!(c.query_row("SELECT snapshots FROM nas_share WHERE name='Ben'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        // eine spätere Version mit nur neuen Tabellen (Stufe VERSION+1, Lesestufe 16): öffnen, Stufe nicht senken
        c.execute_batch(&format!("CREATE TABLE spaeter(x); UPDATE uf_schema SET level = {};", VERSION + 1)).unwrap();
        migrate(&c).unwrap();
        assert_eq!((uv(&c), lv(&c)), (COMPAT, VERSION + 1));
        // eine spätere Version verlangt Lesestufe 17: bleibt so (0.3 soll sie dann nicht öffnen)
        c.pragma_update(None, "user_version", 17).unwrap();
        migrate(&c).unwrap();
        assert_eq!(uv(&c), 17);
    }
}
