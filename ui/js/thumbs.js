// Laden der Vorschaubilder fuer alle Raster (Zeitleiste, Ordner, Alben, Personen, Karte, Dokumente).
// Bilder bekommen data-src statt src; geladen wird nur, was sichtbar ist (plus Puffer von einer Bereichshoehe davor und danach). Bei wirklich schnellem
// Scrollen wird pausiert, beim Langsamwerden (auch waehrend des Ausrollens) geht es weiter; hoechstens wenige Bilder
// gleichzeitig, zuerst die in der Bildschirmmitte, dann nach aussen, zuletzt der Puffer.
// Weggescrollte Bilder werden abgebrochen, fehlgeschlagene beim erneuten Sichtbarwerden neu versucht.
// Zusammenfassung alle 30 s ins Protokoll (nur Zahlen).
const Thumbs = (() => {
  const mobile = /Android/i.test(navigator.userAgent);
  const MAX = mobile ? 4 : 8;          // gleichzeitig
  // Hysterese: ab FAST_ON pausieren, unter FAST_OFF sofort wieder laden (auch mitten im Ausrollen)
  const FAST_ON = mobile ? 4000 : 6000;  // px/s
  const FAST_OFF = 1200;                 // px/s
  const TIMEOUT = 15000;               // ms je Bild
  const want = new Set();              // sichtbar oder im Puffer, noch nicht geladen (Reihenfolge legt pump() fest)
  let inflight = 0, fast = false, fastTimer = 0, fastT0 = 0;
  const st = { ok: 0, err: 0, timeout: 0, abort: 0, slow: 0, max: 0, pauses: 0, pauseMs: 0, since: Date.now() };

  // Ein IntersectionObserver je Scrollbereich (root = dieser Bereich): rootMargin wirkt nur am Rand des root,
  // mit root = Fenster hat ein innerer Scrollbereich (Zeitleiste, Raster) die Bilder schon vorher abgeschnitten.
  // Puffer: eine Bereichshoehe (100 %) davor und danach.
  const BUF = '100% 0px 100% 0px';
  function onIo(entries) {
    for (const e of entries) {
      const img = e.target;
      img._vis = e.isIntersecting;
      if (e.isIntersecting) { if (!img._done && !img._loading) want.add(img); }
      else { want.delete(img); if (img._loading) abort(img); }
    }
    pump();
  }
  const ios = new WeakMap();             // Scrollbereich -> Observer
  const winIo = new IntersectionObserver(onIo, { rootMargin: BUF });
  // senkrechter Scrollbereich. Nur waagerecht scrollende Leisten (z. B. Erinnerungen in der Zeitleiste) ueberspringen:
  // als root wuerde der aeussere Bereich nicht mehr abschneiden. Ein zu weit aussen gewaehlter root ist dagegen harmlos
  // (innere Bereiche schneiden weiter ab, nur der Puffer ist dann kleiner).
  const scrolls = el => {
    if (!/(auto|scroll)/.test(getComputedStyle(el).overflowY)) return false;
    return el.scrollHeight > el.clientHeight + 1 || el.scrollWidth <= el.clientWidth + 1;
  };
  // naechster Scrollbereich ueber dem Bild; Ergebnis je Vorfahr fuer einen Durchlauf merken (viele Bilder, gleiche Vorfahren)
  function ioFor(img, memo) {
    const seen = [];
    let root = null;
    for (let p = img.parentElement; p && p !== document.body && p !== document.documentElement; p = p.parentElement) {
      if (memo?.has(p)) { root = memo.get(p); break; }
      seen.push(p);
      if (scrolls(p)) { root = p; break; }
    }
    if (memo) for (const p of seen) memo.set(p, root);
    if (!root) return winIo;
    let o = ios.get(root);
    if (!o) { o = new IntersectionObserver(onIo, { root, rootMargin: BUF }); ios.set(root, o); }
    return o;
  }

  // Scroll-Tempo (alle Scrollbereiche, capture), geglaettet: Weg / Zeit ueber die letzten ~100 ms,
  // damit einzelne Ausreisser (ein langer Frame, ein Sprung) nicht umschalten
  const WIN = 100, MIN_DT = 30;          // ms
  const track = new WeakMap();           // Scrollbereich -> [{ y, t }]
  let vNow = 0, lastEv = 0;
  // Rueckfall fuer den Stillstand: 140 ms ohne Scroll-Ereignis. Haengt der Hauptthread kurz, steht das naechste
  // Ereignis evtl. noch in der Warteschlange -> erst nach dem naechsten Frame entscheiden (Scroll-Ereignisse sind dann
  // verarbeitet). Kommt kein Frame (Fenster verdeckt), nach 400 ms trotzdem freigeben - fast bleibt nie haengen.
  function armStill() {
    clearTimeout(fastTimer);
    fastTimer = setTimeout(() => {
      const seen = lastEv;
      let done = false;
      const fin = () => { if (done) return; done = true; if (lastEv === seen) { vNow = 0; setFast(false); } };
      requestAnimationFrame(fin);
      setTimeout(fin, 400);
    }, 140);
  }
  document.addEventListener('scroll', e => {
    const t = e.target === document ? document.scrollingElement : e.target;
    if (!t || t.scrollTop == null) return;
    const now = lastEv = performance.now(), y = t.scrollTop;
    let s = track.get(t);
    if (!s || now - s[s.length - 1].t > 200) { s = []; track.set(t, s); }
    s.push({ y, t: now });
    armStill();
    // Bezugspunkt = juengster Punkt, der mindestens WIN alt ist (Fenster ~100 ms)
    while (s.length > 2 && now - s[1].t >= WIN) s.shift();
    const dt = now - s[0].t;
    if (dt < MIN_DT) return;           // zu wenig Messzeit: nichts umschalten
    const v = vNow = Math.abs(y - s[0].y) / dt * 1000;
    if (v > FAST_ON) setFast(true);
    else if (v < FAST_OFF) setFast(false);
  }, true);
  function setFast(on) {
    if (on === fast) return;
    fast = on;
    const now = performance.now();
    if (on) { st.pauses++; fastT0 = now; }
    else { st.pauseMs += now - fastT0; pump(); }
  }

  // Reihenfolge: erst was auf dem Bildschirm ist, von der Mitte nach aussen; danach der Puffer (rootMargin)
  function pump() {
    if (fast || inflight >= MAX || !want.size) return;
    const W = innerWidth, H = innerHeight, cx = W / 2, cy = H / 2, list = [];
    for (const img of want) {
      if (!img.isConnected || !img._vis || img._done) { want.delete(img); continue; }
      const r = img.getBoundingClientRect();
      const d = Math.hypot((r.left + r.right) / 2 - cx, (r.top + r.bottom) / 2 - cy);
      const on = r.bottom > 0 && r.top < H && r.right > 0 && r.left < W;
      list.push({ img, k: on ? d : 1e6 + d });
    }
    list.sort((a, b) => a.k - b.k);
    for (const { img } of list) {
      if (inflight >= MAX) break;
      want.delete(img);
      start(img);
    }
  }
  function start(img) {
    img._loading = true; img._t0 = performance.now();
    inflight++;
    img._to = setTimeout(() => { if (img._loading) { st.timeout++; finish(img, false); retryLater(img); } }, TIMEOUT);
    img.src = img.dataset.src;
  }
  function abort(img) {
    st.abort++;
    img.removeAttribute('src');
    finish(img, false, true);
  }
  function finish(img, ok, aborted) {
    if (!img._loading) return;
    img._loading = false;
    inflight--;
    clearTimeout(img._to);
    const ms = performance.now() - img._t0;
    if (ok) {
      img._done = true; st.ok++; st.max = Math.max(st.max, ms); if (ms > 3000) st.slow++;
      img.parentElement?.classList.remove('broken');
      img._io?.unobserve(img);
    } else if (!aborted) {
      st.err++;
      img._fail = (img._fail || 0) + 1;
      img.parentElement?.classList.add('broken');
    }
    pump();
  }
  // fehlgeschlagen: neu versuchen, solange sichtbar (3-mal), sonst beim naechsten Sichtbarwerden
  function retryLater(img) {
    if ((img._fail || 0) > 3) return;
    setTimeout(() => { if (img._vis && img.isConnected && !img._done && !img._loading) { want.add(img); pump(); } }, 1200 * (img._fail || 1));
  }

  function register(img, memo) {
    const neu = img._reg !== img.dataset.src;
    if (!neu && img._done) return;
    // gleiches Bild, aber evtl. in einen anderen Scrollbereich umgehaengt: dann neuen Observer (der alte meldet es nie mehr)
    const o = ioFor(img, memo);
    if (!neu && img._io === o) return;
    if (neu) {
      img._reg = img.dataset.src;
      img._done = false; img._fail = 0;
    }
    if (!img._hooked) {
      img._hooked = true;
      img.addEventListener('load', () => finish(img, true));
      img.addEventListener('error', () => { if (img._loading) { finish(img, false); retryLater(img); } });
    }
    if (img._io && img._io !== o) img._io.unobserve(img);
    img._io = o;
    o.observe(img);
  }
  function scan(node, memo) {
    if (node.nodeType !== 1) return;
    if (node.tagName === 'IMG' && node.dataset.src) register(node, memo);
    node.querySelectorAll?.('img[data-src]').forEach(i => register(i, memo));
  }
  function drop(node) {
    if (node.nodeType !== 1) return;
    const list = node.tagName === 'IMG' ? [node] : node.querySelectorAll?.('img[data-src]') || [];
    for (const img of list) { want.delete(img); if (img._loading && !img.isConnected) abort(img); }
  }
  new MutationObserver(ms => {
    const memo = new Map();
    for (const m of ms) {
      if (m.type === 'attributes') { if (m.target.dataset.src && m.target.isConnected) register(m.target, memo); continue; }
      m.addedNodes.forEach(n => { if (n.isConnected) scan(n, memo); });
      m.removedNodes.forEach(drop);
    }
  }).observe(document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ['data-src'] });

  // wenn ein Bild nach dem Laden nicht mehr sichtbar wird, beim Wiederkommen aber kaputt ist: neu versuchen
  document.addEventListener('visibilitychange', () => { if (!document.hidden) pump(); });

  setInterval(() => {
    // laufende Pause anteilig in diesen Abschnitt zaehlen
    if (fast) { const now = performance.now(); st.pauseMs += now - fastT0; fastT0 = now; }
    const n = st.ok + st.err + st.timeout + st.abort + st.pauses;
    if (!n) { st.since = Date.now(); return; }
    Api.log(`Kacheln in ${Math.round((Date.now() - st.since) / 1000)} s: geladen ${st.ok}, Fehler ${st.err}, Zeitlimit ${st.timeout}, abgebrochen ${st.abort}, langsam (>3 s) ${st.slow}, laengste ${Math.round(st.max)} ms, wartend ${want.size}, laufend ${inflight}, pausiert wegen schnell: ${st.pauses}-mal / ${(st.pauseMs / 1000).toFixed(1)} s`);
    Object.assign(st, { ok: 0, err: 0, timeout: 0, abort: 0, slow: 0, max: 0, pauses: 0, pauseMs: 0, since: Date.now() });
  }, 30000);

  return { pending: () => ({ want: want.size, inflight, fast, v: Math.round(vNow) }) };
})();
