// 1.2.8: Personen neu gruppieren außerhalb der Sperre.
// Am großen Server dauert eine Einteilung Minuten. Früher lief sie unter state.people.lock(), und people_names,
// albums_list, Suche usw. warteten so lange. Jetzt: unter der Sperre nur Eingaben abgreifen (job) und das Ergebnis
// einsetzen (install); gerechnet wird dazwischen ohne Sperre. Bis dahin gilt die bisherige Einteilung.
// Läufe stapeln sich nicht: einer zur Zeit (run), und was währenddessen dazukommt (dirty), nimmt der nächste mit.
// 1.2.10: Niemand wartet mehr auf einen Lauf, auch nicht nach dem Start. Jede Einteilung wird gespeichert
// (people-saved.json); nach dem Start lädt der Hintergrund-Thread zuerst sie (Sekunden statt Minuten) und rechnet
// dann neu. Bis sie geladen ist, gilt eine leere Einteilung; die Oberfläche zeigt „Gesichter werden sortiert …“.
use parking_lot::{Mutex, MutexGuard};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use uf_core::db::Db;
use uf_core::people::{self, People};

struct Inner {
    m: Mutex<People>,
    /// ein Lauf zur Zeit
    run: Mutex<()>,
    /// Hintergrund-Thread angestoßen
    busy: AtomicBool,
    db: Db,
}

pub struct PeopleCell(Arc<Inner>);

/// wie MutexGuard<People>; beim Loslassen: hat sich etwas geändert, rechnet ein Hintergrund-Thread neu
pub struct PeopleGuard<'a> {
    g: MutexGuard<'a, People>,
    cell: &'a PeopleCell,
}

impl std::ops::Deref for PeopleGuard<'_> {
    type Target = People;
    fn deref(&self) -> &People {
        &self.g
    }
}
impl std::ops::DerefMut for PeopleGuard<'_> {
    fn deref_mut(&mut self) -> &mut People {
        &mut self.g
    }
}
impl Drop for PeopleGuard<'_> {
    fn drop(&mut self) {
        if self.g.dirty || !self.g.ready() {
            self.cell.kick();
        }
    }
}

/// Hinweis in der Oberfläche an/aus („Gesichter werden sortiert …“)
fn emit_busy(on: bool) {
    if let Some(app) = crate::host::AppHandle::global() {
        let _ = app.emit("people-busy", on);
    }
}

impl PeopleCell {
    pub fn new(db: Db) -> Self {
        let mut p = People::default();
        p.deferred = true;
        PeopleCell(Arc::new(Inner { m: Mutex::new(p), run: Mutex::new(()), busy: AtomicBool::new(false), db }))
    }

    /// Zugriff, wartet nie auf einen Lauf. Gibt es noch keine Einteilung (Start), gilt bis dahin eine leere, und
    /// der Hintergrund-Thread lädt die gespeicherte bzw. rechnet die erste (beim Loslassen angestoßen).
    pub fn lock(&self) -> PeopleGuard<'_> {
        PeopleGuard { g: self.0.m.lock(), cell: self }
    }

    /// Hintergrundarbeit steht an oder läuft (für den Hinweis beim Laden der Oberfläche)
    pub fn busy(&self) -> bool {
        // try_lock: hält gerade jemand die Sperre (Ansicht), nicht darauf warten
        self.0.busy.load(Ordering::Acquire) || self.0.m.try_lock().is_some_and(|p| p.busy())
    }

    /// Gesichter, Namen oder Einstellungen haben sich geändert: neu gruppieren im Hintergrund (wartet nie)
    pub fn mark(&self) {
        self.0.m.lock().dirty = true;
        self.kick();
    }

    /// Änderungen vom Handy oder Umzug übernehmen; bei Mitgliedern mit der Prüfung A5.5 (people::merge_member). Die
    /// Sperre gilt nur kurz davor. side: was das Gerät vom Protokoll hier schon hat. Antwort: Ergebnis und die übernommene Liste
    pub fn merge(&self, scope: Option<&uf_core::nas::Scope>, side: &uf_core::sync::Side, list: Vec<uf_core::changes::Change>) -> anyhow::Result<(uf_core::sync::Merged, Vec<uf_core::changes::Change>)> {
        let Some(s) = scope.filter(|s| !s.admin) else {
            return Ok((uf_core::sync::merge_from(&mut self.0.db.conn()?, &list, side)?, list));
        };
        let seen = self.lock().member_groups(&self.0.db, s)?;
        people::merge_member(&self.0.db, s, side, seen, list)
    }

    /// Hintergrund-Lauf anstoßen (einer zur Zeit)
    pub fn kick(&self) {
        if self.0.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let inner = self.0.clone();
        let spawned = std::thread::Builder::new().name("people".into()).spawn(move || {
            // 1.2.10: immer Hintergrund-Priorität (früher erbte der Thread die des Anstoßenden – aus einer Anfrage
            // heraus also volle)
            uf_core::platform::background_thread();
            emit_busy(true);
            loop {
                let ok = match inner.settle() {
                    Ok(()) => true,
                    Err(e) => {
                        uf_core::uflog!("fehler", "Personen gruppieren: {e}");
                        false
                    }
                };
                inner.busy.store(false, Ordering::Release);
                // dazwischen vorgemerkt, während busy noch stand? dann selbst weitermachen (nach einem Fehler erst
                // beim nächsten Anlass, nicht in einer Schleife)
                let again = ok && {
                    let p = inner.m.lock();
                    p.dirty || !p.ready()
                };
                if !again || inner.busy.swap(true, Ordering::AcqRel) {
                    break;
                }
            }
            emit_busy(false);
        });
        if spawned.is_err() {
            self.0.busy.store(false, Ordering::Release);
        }
    }
}

impl Inner {
    fn settle(&self) -> anyhow::Result<()> {
        let _one = self.run.lock();
        // 1.2.10: nach dem Start zuerst die gespeicherte Einteilung (ohne Rechnen), danach im Hintergrund neu rechnen
        if !self.m.lock().ready() {
            match people::load_saved(&self.db) {
                Ok(Some(d)) => {
                    let ms = d.ms();
                    let mut p = self.m.lock();
                    if !p.ready() {
                        p.install(d);
                        p.dirty = true;
                        drop(p);
                        uf_core::uflog!("personen", "gespeicherte Einteilung geladen in {ms:.0} ms");
                        changed();
                    }
                }
                Ok(None) => {}
                Err(e) => uf_core::uflog!("fehler", "Personen: gespeicherte Einteilung laden: {e}"),
            }
        }
        let mut done_any = false;
        loop {
            let job = {
                let mut p = self.m.lock();
                if !p.dirty && p.ready() {
                    break;
                }
                p.running = true;
                p.job()
            };
            let t0 = std::time::Instant::now();
            let r = people::run(&self.db, job);
            let mut p = self.m.lock();
            p.running = false;
            // Fehler: beim nächsten Anlass wieder versuchen (nicht in einer Schleife)
            p.install(r?);
            done_any = true;
            // nach JEDEM Lauf speichern (Abnahme F2): während des Einlesens kommt ständig Neues dazu (dirty), die
            // Schleife endet dann lange nicht – ein Neustart dazwischen hätte sonst nie eine Datei
            let saved = p.saved();
            drop(p);
            let ms = t0.elapsed().as_millis();
            if ms >= 1000 {
                uf_core::uflog!("personen", "neu gruppiert in {ms} ms (ohne Sperre)");
            }
            if let Some(s) = saved {
                if let Err(e) = s.write(&self.db) {
                    uf_core::uflog!("fehler", "Personen: Einteilung speichern: {e}");
                }
            }
        }
        if done_any {
            changed();
            crate::syncnet::people_ready();
        }
        Ok(())
    }
}

/// Oberfläche nachziehen (Personen, Alben „mit …“, Suche) – nur diese, nicht Zeitleiste & Co.
fn changed() {
    if let Some(app) = crate::host::AppHandle::global() {
        // 1.2.10: Alben/Orte hängen an den Personen – hier im Hintergrund vorrechnen, damit albums_list/map_zones
        // nach dem Nachziehen nicht selbst rechnen (Sekunden am Server)
        let t0 = std::time::Instant::now();
        if let Err(e) = crate::cmd::albums::albums_state(&app.state::<crate::AppState>()) {
            uf_core::uflog!("fehler", "Alben vorrechnen: {e}");
        }
        let ms = t0.elapsed().as_millis();
        if ms >= 1000 {
            uf_core::uflog!("personen", "Alben vorgerechnet in {ms} ms");
        }
        let _ = app.emit("people-changed", ());
    }
}
