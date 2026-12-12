// Warteschlange fuer Bilder des uf-Protokolls (Vorschaubilder, Gesichter, grosse Ansicht).
// Beim schnellen Scrollen fragt die Oberflaeche viele Kacheln an, die gleich wieder weg sind. Deshalb:
// - die NEUESTE Anfrage zuerst (was gerade sichtbar ist), nicht der Reihe nach;
// - Anfragen, die zu lange gewartet haben, werden ohne Rechnen mit 503 beantwortet (die Oberflaeche fragt neu,
//   wenn die Kachel wieder sichtbar ist);
// - Protokoll: alle 30 s eine Zusammenfassung (Anzahl, Wartezeit, Rechenzeit, Fehler, verworfene, Schlange),
//   langsame Anfragen und Fehler einzeln – nur Nummern, Formate und Zeiten.
// Dateien (Videos mit Range-Anfragen) und PDF-Seiten laufen wie bisher auf dem allgemeinen Pool.
use parking_lot::{Condvar, Mutex};
use std::collections::VecDeque;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use crate::AppHandle;
use http::{header, Request, Response, StatusCode};

/// so lange darf eine Anfrage warten; danach ist die Kachel meist laengst weggescrollt
const STALE: Duration = Duration::from_secs(6);
const STATS_EVERY: Duration = Duration::from_secs(30);

type Respond = Box<dyn FnOnce(Response<Vec<u8>>) + Send>;
struct Job {
    t0: Instant,
    app: AppHandle,
    req: Request<Vec<u8>>,
    respond: Respond,
}

#[derive(Default)]
struct Stats {
    n: u64,
    errors: u64,
    stale: u64,
    wait_sum: Duration,
    wait_max: Duration,
    work_sum: Duration,
    work_max: Duration,
    queue_max: usize,
    logged: u32,
    since: Option<Instant>,
}

struct Q {
    jobs: Mutex<VecDeque<Job>>,
    cv: Condvar,
    stats: Mutex<Stats>,
}

fn q() -> &'static Q {
    static Q0: OnceLock<Q> = OnceLock::new();
    Q0.get_or_init(|| {
        let n = if cfg!(mobile) { 3 } else { 6 };
        for i in 0..n {
            std::thread::Builder::new().name(format!("uf-bild-{i}")).spawn(worker).expect("Thread");
        }
        Q { jobs: Mutex::new(VecDeque::new()), cv: Condvar::new(), stats: Mutex::new(Stats::default()) }
    })
}

/// Anfragen, die ueber die Schlange laufen (Bilder); alles andere direkt
pub fn queued(path: &str) -> bool {
    let k = path.trim_start_matches('/').split('/').next().unwrap_or("");
    matches!(k, "thumb" | "face" | "facectx" | "view")
}

pub fn push(app: AppHandle, req: Request<Vec<u8>>, respond: Respond) {
    let q = q();
    let mut j = q.jobs.lock();
    j.push_back(Job { t0: Instant::now(), app, req, respond });
    let len = j.len();
    drop(j);
    {
        let mut s = q.stats.lock();
        s.queue_max = s.queue_max.max(len);
    }
    q.cv.notify_one();
}

fn worker() {
    let q = q();
    loop {
        let job = {
            let mut j = q.jobs.lock();
            while j.is_empty() {
                q.cv.wait(&mut j);
            }
            // neueste zuerst
            j.pop_back().unwrap()
        };
        let wait = job.t0.elapsed();
        let path = job.req.uri().path().to_string();
        if wait > STALE {
            let mut s = q.stats.lock();
            s.stale += 1;
            drop(s);
            (job.respond)(Response::builder().status(StatusCode::SERVICE_UNAVAILABLE).header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*").body(b"veraltet".to_vec()).unwrap());
            continue;
        }
        let t1 = Instant::now();
        let state = job.app.state::<crate::AppState>();
        let res = crate::protocol::handle(&state, &job.req);
        let work = t1.elapsed();
        let ok = res.status().is_success();
        let err = if ok { None } else { Some(String::from_utf8_lossy(res.body()).chars().take(160).collect::<String>()) };
        (job.respond)(res);
        record(&state, &path, wait, work, err);
    }
}

fn record(state: &crate::AppState, path: &str, wait: Duration, work: Duration, err: Option<String>) {
    let q = q();
    let mut s = q.stats.lock();
    let now = Instant::now();
    let since = *s.since.get_or_insert(now);
    s.n += 1;
    s.wait_sum += wait;
    s.work_sum += work;
    s.wait_max = s.wait_max.max(wait);
    s.work_max = s.work_max.max(work);
    // einzeln: Fehler und sehr langsame Anfragen (hoechstens 10 je Zeitraum, damit das Protokoll klein bleibt)
    let slow = work > Duration::from_secs(3) || wait > Duration::from_secs(3);
    if (err.is_some() || slow) && s.logged < 10 {
        s.logged += 1;
        let mut it = path.trim_start_matches('/').split('/');
        let kind = it.next().unwrap_or("").to_string();
        let id: i64 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        let ext = state.db.conn().ok().and_then(|c| c.query_row("SELECT COALESCE(ext,'') FROM asset WHERE id=?", [id], |r| r.get::<_, String>(0)).ok()).unwrap_or_default();
        let what = match &err {
            Some(e) => format!("Fehler: {e}"),
            None => "langsam".into(),
        };
        if err.is_some() {
            s.errors += 1;
        }
        uf_core::uflog!("vorschau", "{kind} {id} ({ext}): {what} – gewartet {} ms, gerechnet {} ms", wait.as_millis(), work.as_millis());
    } else if err.is_some() {
        s.errors += 1;
    }
    if now.duration_since(since) >= STATS_EVERY {
        let n = s.n.max(1) as u32;
        let len = q.jobs.lock().len();
        uf_core::uflog!(
            "vorschau",
            "{} Anfragen in {} s: Warten Ø {} ms / max {} ms, Rechnen Ø {} ms / max {} ms, Fehler {}, verworfen {}, Schlange max {} (jetzt {})",
            s.n,
            now.duration_since(since).as_secs(),
            (s.wait_sum / n).as_millis(),
            s.wait_max.as_millis(),
            (s.work_sum / n).as_millis(),
            s.work_max.as_millis(),
            s.errors,
            s.stale,
            s.queue_max,
            len
        );
        *s = Stats { since: Some(now), ..Default::default() };
    }
}
