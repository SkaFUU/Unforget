// 1.2.8: Personen neu gruppieren außerhalb der Sperre.
// Am großen Server dauert eine Einteilung Minuten. Früher lief sie unter state.people.lock(), und people_names,
// albums_list, Suche usw. warteten so lange. Jetzt: unter der Sperre nur Eingaben abgreifen (job) und das Ergebnis
// einsetzen (install); gerechnet wird dazwischen ohne Sperre. Bis dahin gilt die bisherige Einteilung.
// Läufe stapeln sich nicht: einer zur Zeit (run), und was währenddessen dazukommt (dirty), nimmt der nächste mit.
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
        if self.g.dirty {
            self.cell.kick();
        }
    }
}

impl PeopleCell {
    pub fn new(db: Db) -> Self {
        let mut p = People::default();
        p.deferred = true;
        PeopleCell(Arc::new(Inner { m: Mutex::new(p), run: Mutex::new(()), busy: AtomicBool::new(false), db }))
    }

    /// Zugriff. Gibt es noch keine Einteilung (Start), wird sie zuerst gerechnet – ohne Sperre, also wartet nur,
    /// wer sie braucht, und mehrere Wartende teilen sich denselben Lauf.
    pub fn lock(&self) -> PeopleGuard<'_> {
        if self.0.m.lock().cl.is_none() {
            if let Err(e) = self.0.settle() {
                uf_core::uflog!("fehler", "Personen gruppieren: {e}");
            }
        }
        PeopleGuard { g: self.0.m.lock(), cell: self }
    }

    /// nach einer Änderung (Benennen, Zusammenführen, Rückgängig …): warten, bis die neue Einteilung steht –
    /// ohne die Sperre zu halten, die anderen lesen solange die bisherige
    pub fn settle(&self) -> anyhow::Result<()> {
        self.0.settle()
    }

    /// Gesichter, Namen oder Einstellungen haben sich geändert: neu gruppieren im Hintergrund (wartet nie)
    pub fn mark(&self) {
        self.0.m.lock().dirty = true;
        self.kick();
    }

    /// Hintergrund-Lauf anstoßen (einer zur Zeit)
    pub fn kick(&self) {
        if self.0.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let inner = self.0.clone();
        let spawned = std::thread::Builder::new().name("people".into()).spawn(move || loop {
            if let Err(e) = inner.settle() {
                uf_core::uflog!("fehler", "Personen gruppieren: {e}");
            }
            inner.busy.store(false, Ordering::Release);
            // dazwischen vorgemerkt, während busy noch stand? dann selbst weitermachen
            if !inner.m.lock().dirty || inner.busy.swap(true, Ordering::AcqRel) {
                break;
            }
        });
        if spawned.is_err() {
            self.0.busy.store(false, Ordering::Release);
        }
    }
}

impl Inner {
    fn settle(&self) -> anyhow::Result<()> {
        let _one = self.run.lock();
        let mut changed = false;
        loop {
            let job = {
                let mut p = self.m.lock();
                if !p.dirty && p.cl.is_some() {
                    break;
                }
                p.job()
            };
            let t0 = std::time::Instant::now();
            let done = match people::run(&self.db, job) {
                Ok(d) => d,
                Err(e) => {
                    // beim nächsten Anlass wieder versuchen (nicht in einer Schleife)
                    return Err(e);
                }
            };
            self.m.lock().install(done);
            changed = true;
            let ms = t0.elapsed().as_millis();
            if ms >= 1000 {
                uf_core::uflog!("personen", "neu gruppiert in {ms} ms (ohne Sperre)");
            }
        }
        // Oberfläche nachziehen (Personen, Alben „mit …“, Suche) – nur diese, nicht Zeitleiste & Co.
        if changed {
            if let Some(app) = crate::host::AppHandle::global() {
                let _ = app.emit("people-changed", ());
            }
        }
        Ok(())
    }
}
