// Eigenes Protokoll "uf": Bilder und Videos direkt aus Rust in die WebView, ohne Umweg ueber IPC/Base64.
//   uf://localhost/thumb/<id>    Raster-Vorschau (wird bei Bedarf sofort erzeugt)
//   uf://localhost/view/<id>     Bild fuer die Bildansicht (Original oder grosse Vorschau bei HEIC usw.)
//   uf://localhost/file/<id>     Originaldatei, mit Range-Anfragen (Videos spulen)
//   uf://localhost/motion/<id>   Video eines bewegten Fotos (motion.rs), mit Range-Anfragen
//   uf://localhost/page/<id>/<n> Seite n (ab 0) eines Dokuments als Bild (PDF gerechnet, Bilder wie view)
// Unter Windows heisst die Adresse http://uf.localhost/…
use crate::AppState;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use http::{header, Request, Response, StatusCode};

const CHUNK: u64 = 4 * 1024 * 1024;

pub fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref() {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("bmp") => "image/bmp",
        Some("mp4" | "m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("3gp") => "video/3gpp",
        Some("webm") => "video/webm",
        Some("pdf") => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// %XX und + aus einer Adresse (Pfade in fthumb?p=…)
fn urlencoding_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or(""), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 3;
                        continue;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            x => out.push(x),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn status(code: StatusCode, msg: &str) -> Response<Vec<u8>> {
    Response::builder()
        .status(code)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(msg.as_bytes().to_vec())
        .unwrap()
}

fn whole(path: &Path, cache: &str) -> Response<Vec<u8>> {
    match std::fs::read(path) {
        Ok(b) => Response::builder()
            .header(header::CONTENT_TYPE, mime(path))
            .header(header::CACHE_CONTROL, cache)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(b)
            .unwrap(),
        Err(e) => status(StatusCode::NOT_FOUND, &e.to_string()),
    }
}

/// Datei mit Range-Unterstuetzung (Videos: die WebView fragt Stueck fuer Stueck)
fn ranged(path: &Path, range: Option<&str>) -> Response<Vec<u8>> {
    let Ok(mut f) = File::open(path) else { return status(StatusCode::NOT_FOUND, "Datei nicht gefunden") };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let parse = |r: &str| -> Option<(u64, Option<u64>)> {
        let r = r.strip_prefix("bytes=")?;
        let (a, b) = r.split_once('-')?;
        if a.is_empty() {
            // letzte n Bytes
            let n: u64 = b.parse().ok()?;
            return Some((len.saturating_sub(n), None));
        }
        Some((a.parse().ok()?, if b.is_empty() { None } else { b.parse().ok() }))
    };
    let Some((start, end)) = range.and_then(parse) else {
        if len <= 32 * 1024 * 1024 {
            return whole(path, "no-cache");
        }
        // grosse Datei ohne Range: erstes Stueck als Teilantwort, die WebView fragt dann nach
        return ranged(path, Some("bytes=0-"));
    };
    if start >= len {
        return Response::builder()
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{len}"))
            .body(vec![])
            .unwrap();
    }
    let end = end.unwrap_or(len - 1).min(len - 1).min(start + CHUNK - 1);
    let mut buf = vec![0u8; (end - start + 1) as usize];
    if f.seek(SeekFrom::Start(start)).is_err() || f.read_exact(&mut buf).is_err() {
        return status(StatusCode::INTERNAL_SERVER_ERROR, "Lesefehler");
    }
    Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(header::CONTENT_TYPE, mime(path))
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"))
        .header(header::CONTENT_LENGTH, buf.len().to_string())
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        // 1.4: docview.js liest die Gesamtgröße (Datei in Stücken holen)
        .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, "Content-Range")
        .body(buf)
        .unwrap()
}

/// 1.4 Dokumente ansehen (ui/js/docview.js): leerer Rahmen, der das HTML von OpenDocument.core per Nachricht von der
/// Seite nimmt. Er führt nichts aus dem Dokument aus: das HTML wird mit DOMParser gelesen (Skripte darin laufen so nie),
/// bereinigt (Skripte, Rahmen, Objekte, on…-Attribute, javascript:-Adressen raus) und als Seite eingesetzt.
/// Die Sicherheitsrichtlinie lässt nur genau dieses eine Skript zu (sha256), dazu Inline-Stile und eingebettete
/// Schriften/Bilder; kein Netz, keine Formulare. Wichtig für Android: dort bekommt auch ein Rahmen mit sandbox die
/// Brücke zur App – fremdes Skript darf darin deshalb nie laufen. Die Seite lädt ihn mit sandbox ohne
/// allow-same-origin. Das Skript meldet Wischen am Rand, hält Links fest und passt Text/Folien auf die Breite an und
/// zoomt mit zwei Fingern nur den Inhalt (die App selbst zoomt nicht).
/// Ändert sich DOCFRAME_JS, muss der Hash in DOCFRAME_CSP mit (Test docframe_hash).
pub const DOCFRAME_CSP: &str = "default-src 'none'; script-src 'sha256-jxqDQCsZFh7ckbVIrDWBIcp9WmCuk4Yve26cbTMP2eI='; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; media-src data: blob:; base-uri 'none'; form-action 'none'";
macro_rules! docframe_js { () => { r#"(function () {
  var fit = false, t = null, done = false, f = 1, z = 1, pw = 0, pin = null;
  var BAD = 'script,noscript,iframe,frame,frameset,object,embed,applet,base,form,portal,meta[http-equiv],link';
  var URLA = /^(href|src|xlink:href|action|formaction|data|poster|background)$/i;
  function clean(d) {
    var n = d.querySelectorAll(BAD), i, j;
    for (i = n.length - 1; i >= 0; i--) n[i].remove();
    var all = d.getElementsByTagName('*');
    for (i = 0; i < all.length; i++) {
      var el = all[i];
      for (j = el.attributes.length - 1; j >= 0; j--) {
        var a = el.attributes[j];
        if (/^on/i.test(a.name) || (URLA.test(a.name) && /^\s*(javascript|vbscript|data:text\/html)/i.test(a.value))) el.removeAttribute(a.name);
      }
    }
  }
  // Text, Folien, Zeichnung: auf die Breite des Fensters verkleinern (Handy); Tabellen bleiben waagrecht scrollbar
  function fitW() {
    var b = document.body, r = document.documentElement, x = scrollX, y = scrollY;
    if (!fit || !b || pin) return;
    b.style.zoom = b.style.width = '';
    var w = r.scrollWidth, v = r.clientWidth;
    f = w > v + 1 ? Math.max(0.25, v / w) : 1;
    pw = 0;
    put();
    if (z > 1) scrollTo(x, y);
  }
  // f = Einpassen, z = Zoom des Nutzers; gezoomt bleibt die Breite fest, sonst bräche der Text neu um
  function put() {
    var b = document.body;
    if (z > 1 && !pw) {
      b.style.zoom = f === 1 ? '' : String(f);
      var c = getComputedStyle(b);
      pw = b.clientWidth - parseFloat(c.paddingLeft) - parseFloat(c.paddingRight);
    }
    b.style.boxSizing = z > 1 ? 'content-box' : '';
    b.style.width = z > 1 ? pw + 'px' : '';
    b.style.zoom = f * z === 1 ? '' : String(f * z);
  }
  function mid(e) {
    var a = e.touches[0], b = e.touches[1];
    return { x: (a.clientX + b.clientX) / 2, y: (a.clientY + b.clientY) / 2, d: Math.max(1, Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY)) };
  }
  // Lage im Fenster; ältere WebViews geben sie bei CSS-Zoom ungezoomt an
  function box(el) {
    var r = el.getBoundingClientRect(), k = 'currentCSSZoom' in el ? 1 : f * z;
    return { x: r.left * k, y: r.top * k, w: r.width * k, h: r.height * k };
  }
  // Während der Geste nur verschieben und vergrößern (auch bei großen Dateien flüssig), am Ende richtig setzen
  function pinEnd() {
    var p = pin, s = document.documentElement.style;
    pin = null;
    if (!p) return;
    s.transform = s.transformOrigin = '';
    if (!p.m) return;
    var el = document.elementFromPoint(p.x, p.y), a = el && box(el), k = p.n / z;
    var fx = a && a.w ? (p.x - a.x) / a.w : 0, fy = a && a.h ? (p.y - a.y) / a.h : 0;
    z = p.n < 1.02 ? 1 : p.n;
    put();
    scrollTo((p.sx + p.x) * k - p.m.x, (p.sy + p.y) * k - p.m.y);
    if (!a || el === document.body || el === document.documentElement) return;
    a = box(el);
    scrollBy(a.x + fx * a.w - p.m.x, a.y + fy * a.h - p.m.y);
  }
  addEventListener('touchmove', function (e) {
    if (!pin || e.touches.length !== 2) return;
    e.preventDefault();
    var m = pin.m = mid(e), s = document.documentElement.style;
    pin.n = Math.max(1, Math.min(5, z * m.d / pin.d));
    s.transformOrigin = (pin.sx + pin.x) + 'px ' + (pin.sy + pin.y) + 'px';
    s.transform = 'translate(' + (m.x - pin.x) + 'px,' + (m.y - pin.y) + 'px) scale(' + pin.n / z + ')';
  }, { passive: false, capture: true });
  addEventListener('touchcancel', function () { t = null; pinEnd(); }, { passive: true, capture: true });
  function can(el, d) {
    for (; el && el.nodeType === 1; el = el.parentElement) {
      var s = getComputedStyle(el);
      if (el.scrollWidth > el.clientWidth + 1 && /(auto|scroll)/.test(s.overflowX)) {
        if (d > 0 ? el.scrollLeft + el.clientWidth < el.scrollWidth - 1 : el.scrollLeft > 0) return true;
      }
    }
    var r = document.scrollingElement;
    return !!r && (d > 0 ? r.scrollLeft + r.clientWidth < r.scrollWidth - 1 : r.scrollLeft > 0);
  }
  addEventListener('load', function () { if (z === 1) fitW(); }, true);
  addEventListener('resize', fitW);
  addEventListener('touchstart', function (e) {
    var p = e.touches[0];
    if (e.touches.length === 2) { pin = mid(e); pin.n = z; pin.sx = scrollX; pin.sy = scrollY; } else pinEnd();
    t = e.touches.length === 1 ? { x: p.clientX, y: p.clientY, r: can(e.target, 1), l: can(e.target, -1) } : null;
  }, { passive: true, capture: true });
  addEventListener('touchend', function (e) {
    pinEnd();
    if (!t) return;
    var p = e.changedTouches[0], dx = p.clientX - t.x, dy = p.clientY - t.y, s = t;
    t = null;
    if (Math.abs(dx) < 70 || Math.abs(dx) < 2 * Math.abs(dy) || z > 1) return;
    if (dx < 0 && !s.r) parent.postMessage({ ufSwipe: 1 }, '*');
    if (dx > 0 && !s.l) parent.postMessage({ ufSwipe: -1 }, '*');
  }, { passive: true, capture: true });
  addEventListener('click', function (e) {
    var a = e.target.closest && e.target.closest('a[href]');
    if (a && a.getAttribute('href').charAt(0) !== '#') e.preventDefault();
  }, true);
  addEventListener('message', function (e) {
    if (done || e.source !== parent || !e.data || typeof e.data.ufHtml !== 'string') return;
    done = true;
    fit = !!e.data.ufFit;
    var d = new DOMParser().parseFromString(e.data.ufHtml, 'text/html');
    clean(d);
    // odr blendet Folien/Zeilenblöcke per Stil aus und mit seinem Skript ein (hier gesperrt): der Browser zeichnet bei Bedarf
    var st = d.createElement('style');
    st.textContent = '@media screen{.odr-document .odr-chunk{content-visibility:auto!important}}html{touch-action:pan-x pan-y}';
    d.head.appendChild(st);
    document.replaceChild(document.adoptNode(d.documentElement), document.documentElement);
    fitW();
    requestAnimationFrame(fitW);
  });
  parent.postMessage({ ufFrame: 'ready' }, '*');
})();"# }; }
pub const DOCFRAME_JS: &str = docframe_js!();
pub const DOCFRAME_HTML: &str = concat!(
    r#"<!doctype html><html><head><meta charset="utf-8"><meta name="referrer" content="no-referrer"></head><body><script>"#,
    docframe_js!(),
    "</script></body></html>"
);

fn docframe(html: &str, csp: &str) -> Response<Vec<u8>> {
    Response::builder()
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CONTENT_SECURITY_POLICY, csp)
        .header(header::CACHE_CONTROL, "no-cache")
        .header("X-Content-Type-Options", "nosniff")
        .body(html.as_bytes().to_vec())
        .unwrap()
}

/// 0.4 Dateien ansehen (fview.rs): Adressen, die woanders liegende Dateien holen – eigener Faden-Vorrat, damit sie
/// die Vorschaubilder der Bibliothek nicht aufhalten
pub fn remote_kind(path: &str) -> bool {
    matches!(path.trim_start_matches('/').split(['/', '?']).next().unwrap_or(""), "fraw" | "fview" | "fpage" | "rthumb")
}

/// Bereich „bytes=a-b“: (Anfang, Ende) bzw. die letzten n Bytes (None, Some(n))
fn range_of(r: &str) -> Option<(Option<u64>, Option<u64>)> {
    let (a, b) = r.strip_prefix("bytes=")?.split_once('-')?;
    Some((if a.is_empty() { None } else { Some(a.parse().ok()?) }, if b.is_empty() { None } else { Some(b.parse().ok()?) }))
}

/// woanders liegende Datei in Stücken (Videos: die WebView fragt Stück für Stück)
fn ranged_src(app: &crate::AppHandle, s: &crate::fview::Src, name: &str, range: Option<&str>) -> Response<Vec<u8>> {
    const PIECE: u64 = 2 << 20;
    let (start, end) = match range.and_then(range_of) {
        Some((Some(a), b)) => (a, b),
        // letzte n Bytes: erst die Größe erfahren
        Some((None, Some(n))) => match crate::fview::read(app, s, 0, 1) {
            Ok((_, total)) => (total.saturating_sub(n), None),
            Err(e) => return status(StatusCode::NOT_FOUND, &e.to_string()),
        },
        _ => (0, None),
    };
    let want = match end {
        Some(e) if e >= start => (e - start + 1).min(PIECE),
        _ => PIECE,
    };
    let (buf, total) = match crate::fview::read(app, s, start, want) {
        Ok(x) => x,
        Err(e) => return status(StatusCode::NOT_FOUND, &e.to_string()),
    };
    if buf.is_empty() {
        return Response::builder()
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{total}"))
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(vec![])
            .unwrap();
    }
    Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(header::CONTENT_TYPE, mime(Path::new(name)))
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_RANGE, format!("bytes {start}-{}/{total}", start + buf.len() as u64 - 1))
        .header(header::CONTENT_LENGTH, buf.len().to_string())
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, "Content-Range")
        .body(buf)
        .unwrap()
}

fn fview(state: &AppState, req: &Request<Vec<u8>>, kind: &str) -> Response<Vec<u8>> {
    let q = req.uri().query().unwrap_or("");
    let get = |k: &str| q.split('&').find_map(|kv| kv.strip_prefix(&format!("{k}="))).map(urlencoding_decode).unwrap_or_default();
    let p = get("p");
    let (size, mtime) = (get("s").parse::<u64>().unwrap_or(0), get("t").parse::<i64>().unwrap_or(0));
    let Some(app) = crate::AppHandle::global() else { return status(StatusCode::SERVICE_UNAVAILABLE, "App nicht bereit") };
    let s = match crate::fview::src(state, &p) {
        Ok(s) => s,
        Err(e) => return status(StatusCode::NOT_FOUND, &e.to_string()),
    };
    let name = p.rsplit(['/', '\\', ':']).next().unwrap_or_default().to_string();
    let bytes = |r: anyhow::Result<(Vec<u8>, &'static str)>| match r {
        Ok((b, m)) => Response::builder()
            .header(header::CONTENT_TYPE, m)
            .header(header::CACHE_CONTROL, "max-age=600")
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(b)
            .unwrap(),
        Err(e) => status(StatusCode::NOT_FOUND, &e.to_string()),
    };
    match kind {
        "fraw" => match &s {
            crate::fview::Src::Local(real) => ranged(real, req.headers().get(header::RANGE).and_then(|v| v.to_str().ok())),
            _ => ranged_src(&app, &s, &name, req.headers().get(header::RANGE).and_then(|v| v.to_str().ok())),
        },
        "fview" => bytes(crate::fview::fetch(state, &s, &p, size, mtime, &get("k")).and_then(|local| {
            if !matches!(s, crate::fview::Src::Local(_)) {
                crate::fview::thumb_from_copy(state, &p, size, mtime, &local);
            }
            uf_core::docs::view_bytes(&local)
        })),
        "fpage" => bytes(
            crate::fview::fetch(state, &s, &p, size, mtime, &get("k"))
                .and_then(|local| uf_core::docs::pdf_page_jpeg(&local, get("n").parse().unwrap_or(0)).map(|b| (b, "image/jpeg"))),
        ),
        _ => match crate::fview::thumb(state, &p, size, mtime) {
            Ok(t) => whole(&t, "max-age=86400"),
            Err(e) => status(StatusCode::NOT_FOUND, &e.to_string()),
        },
    }
}

pub fn handle(state: &AppState, req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let path = req.uri().path().trim_start_matches('/');
    if remote_kind(path) {
        return fview(state, req, path);
    }
    if path == "docframe" {
        return docframe(DOCFRAME_HTML, DOCFRAME_CSP);
    }
    if path == "editframe" {
        return docframe(crate::editframe::EDITFRAME_HTML, &crate::editframe::csp());
    }
    // Vorschaubild einer beliebigen Datei in „Dateien“: fthumb?p=<Pfad> (Rechte wie beim Auflisten; am Server mit
    // dem Sichtbereich des Kontos)
    if path == "fthumb" {
        let q = req.uri().query().unwrap_or("");
        let p = q.split('&').find_map(|kv| kv.strip_prefix("p=")).map(|v| urlencoding_decode(v)).unwrap_or_default();
        return match state.db.conn().map_err(anyhow::Error::from).and_then(|c| uf_core::fileman::file_thumb(&c, &state.cache, &p)) {
            Ok(t) => whole(&t, "max-age=86400"),
            Err(e) => status(StatusCode::NOT_FOUND, &e.to_string()),
        };
    }
    // Vorschaubild einer Datei am Handy (Handy als Speicherort am PC/Server): pthumb?d=<Gerät>&p=<Pfad>&t=<Stand>
    if path == "pthumb" {
        let q = req.uri().query().unwrap_or("");
        let get = |k: &str| q.split('&').find_map(|kv| kv.strip_prefix(&format!("{k}="))).map(urlencoding_decode).unwrap_or_default();
        return match crate::phonefs::thumb(state, &get("d"), &get("p"), &get("t")) {
            Ok(t) => whole(&t, "max-age=86400"),
            Err(e) => status(StatusCode::NOT_FOUND, &e.to_string()),
        };
    }
    let mut it = path.split('/');
    let (Some(kind), Some(id)) = (it.next(), it.next().and_then(|s| s.parse::<i64>().ok())) else {
        return status(StatusCode::BAD_REQUEST, "unbekannte Adresse");
    };
    let range = req.headers().get(header::RANGE).and_then(|v| v.to_str().ok());
    // fremde Dateien („Öffnen mit“, cmd/ext.rs): nur ansehen, nicht in der Bibliothek
    if kind.starts_with("ext") {
        let Some(p) = crate::cmd::ext::path_of(id as usize) else { return status(StatusCode::NOT_FOUND, "nicht geöffnet") };
        let bytes = |r: anyhow::Result<(Vec<u8>, &'static str)>| match r {
            Ok((b, m)) => Response::builder()
                .header(header::CONTENT_TYPE, m)
                .header(header::CACHE_CONTROL, "max-age=600")
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .body(b)
                .unwrap(),
            Err(e) => status(StatusCode::NOT_FOUND, &e.to_string()),
        };
        return match kind {
            "ext" => ranged(&p, range),
            "extview" => bytes(uf_core::docs::view_bytes(&p)),
            "extthumb" => match crate::cmd::ext::thumb(&state.cache, id as usize) {
                Ok(t) => whole(&t, "max-age=86400"),
                Err(e) => status(StatusCode::NOT_FOUND, &e.to_string()),
            },
            "extpage" => bytes(uf_core::docs::pdf_page_jpeg(&p, it.next().and_then(|s| s.parse().ok()).unwrap_or(0)).map(|b| (b, "image/jpeg"))),
            _ => status(StatusCode::BAD_REQUEST, "unbekannte Adresse"),
        };
    }
    match kind {
        "thumb" => match uf_core::library::ensure_thumb(&state.db, &state.cache, id) {
            Ok(p) => whole(&p, "max-age=86400"),
            Err(e) => status(StatusCode::NOT_FOUND, &e.to_string()),
        },
        "face" => match uf_core::library::face_crop(&state.db, &state.cache, id) {
            Ok(p) => whole(&p, "max-age=86400"),
            Err(e) => status(StatusCode::NOT_FOUND, &e.to_string()),
        },
        "facectx" => match uf_core::library::face_context(&state.db, &state.cache, id) {
            Ok(p) => whole(&p, "max-age=86400"),
            Err(e) => status(StatusCode::NOT_FOUND, &e.to_string()),
        },
        // Dokumentseite n (ab 0) gross: page/<id>/<n>
        "page" => match uf_core::docs::page_image(&state.db, &state.cache, id, it.next().and_then(|s| s.parse().ok()).unwrap_or(0)) {
            Ok(p) => whole(&p, "max-age=3600"),
            Err(e) => status(StatusCode::NOT_FOUND, &e.to_string()),
        },
        "view" => match uf_core::library::ensure_view(&state.db, &state.cache, id) {
            Ok(p) => whole(&p, "max-age=3600"),
            // 0.4 „Platz schaffen“: vom Handy entfernt – Original vom PC/Server holen (einmal, dann im Cache)
            Err(e) => match crate::space::fetch(&state.db, &state.data.join("cache"), id) {
                Ok(Some(src)) => {
                    let ext = src.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
                    if uf_core::thumbs::web_displayable(&ext) {
                        whole(&src, "max-age=3600")
                    } else {
                        let dst = src.with_extension("ansicht.jpg");
                        match if dst.is_file() { Ok(()) } else { uf_core::thumbs::make_preview(&src, false, &dst) } {
                            Ok(()) => whole(&dst, "max-age=3600"),
                            Err(e2) => status(StatusCode::NOT_FOUND, &e2.to_string()),
                        }
                    }
                }
                Ok(None) => status(StatusCode::NOT_FOUND, &e.to_string()),
                Err(e2) => status(StatusCode::NOT_FOUND, &e2.to_string()),
            },
        },
        // bewegtes Foto: das Video (beim ersten Mal aus der Datei in den Cache; Original bleibt unberuehrt)
        "motion" => {
            let fetch = || crate::space::fetch(&state.db, &state.data.join("cache"), id);
            match uf_core::motion::ensure(&state.db, &state.cache, id, &fetch) {
                Ok(p) => ranged(&p, range),
                Err(e) => status(StatusCode::NOT_FOUND, &e.to_string()),
            }
        }
        "file" => {
            let p = state.db.conn().map_err(|e| e.to_string()).and_then(|c| uf_core::library::asset_path(&c, id).map_err(|e| e.to_string()));
            match p {
                Ok(p) => ranged(&p, range),
                Err(e) => match crate::space::fetch(&state.db, &state.data.join("cache"), id) {
                    Ok(Some(src)) => ranged(&src, range),
                    Ok(None) => status(StatusCode::NOT_FOUND, &e),
                    Err(e2) => status(StatusCode::NOT_FOUND, &e2.to_string()),
                },
            }
        }
        _ => status(StatusCode::BAD_REQUEST, "unbekannte Adresse"),
    }
}

#[cfg(test)]
mod docframe_tests {
    use base64::Engine;
    use sha2::Digest;

    // 1.4: die Richtlinie des Dokument-Rahmens lässt nur genau sein eigenes Skript zu
    #[test]
    fn docframe_hash() {
        let h = base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(super::DOCFRAME_JS.as_bytes()));
        assert!(super::DOCFRAME_CSP.contains(&format!("script-src 'sha256-{h}';")), "Hash in DOCFRAME_CSP neu setzen: {h}");
        assert!(super::DOCFRAME_HTML.contains(&format!("<script>{}</script>", super::DOCFRAME_JS)));
        assert!(!super::DOCFRAME_CSP.contains("script-src 'unsafe-inline'"));
    }
}
