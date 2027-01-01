// Zeitleiste: virtualisiertes Raster nach Tag, Monat oder Jahr. Im DOM stehen nur die sichtbaren Kacheln,
// deshalb bleibt es auch bei 50 000+ Fotos fluessig. Strg+Mausrad (bzw. Pinch) aendert die Kachelgroesse,
// die Leiste rechts springt nach Datum.
const Timeline = (() => {
  const { h, pref } = Util;
  const GAP = 3, HEAD = 46, PAD = 14, TOP = 6, BUF = 600;
  const MIN = 64, MAX = 480;
  let data = { ids: [], t: [], day: [], video: [] };
  let mode = pref.get('tlMode', 'day');
  let size = pref.get('tlSize', 170);
  let groups = [], cols = 1, tile = size, total = 0, ver = 0;
  let scroller, inner, scrub, bubble, mark, emptyEl, countEl;
  const tiles = new Map(), heads = new Map();
  let old = null;  // beim Neuladen: bisherige Kacheln nach Foto-ID
  let offline = new Set();  // Fotos in gerade nicht erreichbaren Ordnern (grau)
  // Handy: schmale Raender, Kacheln fast ohne Abstand, Datumsleiste ueber den Bildern
  const M = /Android/i.test(navigator.userAgent);
  const gap = M ? 2 : GAP, pad = M ? 0 : PAD, side = M ? 0 : 40;
  // Handy: Spaltenzahl statt Kachelgroesse (zwei Finger zum Aendern)
  let mcols = pref.get('tlColsM', 4);
  let onOpen = () => {};

  const keyOf = d => mode === 'day' ? d : mode === 'month' ? Math.floor(d / 100) : Math.floor(d / 10000);

  function buildGroups() {
    groups = [];
    // Suche „beste Treffer zuerst“: Abschnitte statt Tage
    if (data.sec?.length) {
      let start = 0;
      for (const [kind, n] of data.sec) { groups.push({ key: 'sec:' + kind, start, n, top: 0, rows: 0, height: 0 }); start += n; }
      return;
    }
    let g = null;
    for (let i = 0; i < data.ids.length; i++) {
      const k = keyOf(data.day[i]);
      if (!g || g.key !== k) groups.push(g = { key: k, start: i, n: 0, top: 0, rows: 0, height: 0 });
      g.n++;
    }
  }

  function layout() {
    const width = Math.max(100, scroller.clientWidth - pad * 2 - side);  // rechts Platz fuer die Datumsleiste
    cols = M ? mcols : Math.max(1, Math.round((width + gap) / (size + gap)));
    tile = (width - gap * (cols - 1)) / cols;
    let y = TOP;
    for (const g of groups) {
      g.top = y;
      g.rows = Math.ceil(g.n / cols);
      g.height = HEAD + g.rows * (tile + gap);
      y += g.height;
    }
    total = y + 40;
    inner.style.height = total + 'px';
    ver++;
    drawScrub();
  }

  // Gruppe an Position y (binaere Suche)
  function groupAt(y) {
    let lo = 0, hi = groups.length - 1;
    while (lo < hi) {
      const m = (lo + hi + 1) >> 1;
      if (groups[m].top <= y) lo = m; else hi = m - 1;
    }
    return lo;
  }
  const posOf = i => {
    let lo = 0, hi = groups.length - 1;
    while (lo < hi) { const m = (lo + hi + 1) >> 1; if (groups[m].start <= i) lo = m; else hi = m - 1; }
    const g = groups[lo];
    return g.top + HEAD + Math.floor((i - g.start) / cols) * (tile + gap);
  };
  // erstes sichtbares Foto und sein Abstand zum oberen Rand (zum Festhalten beim Umrechnen)
  // Handy: Einlese-Karte liegt im Scrollbereich ueber dem Raster (scrollen mit weg);
  // y-Werte des Rasters zaehlen ab dessen Oberkante
  const off = () => inner.offsetTop;
  const sy = () => Math.max(0, scroller.scrollTop - off());
  const setY = y => { scroller.scrollTop = y + off(); };
  function anchor() {
    if (!groups.length) return null;
    const y = sy();
    const g = groups[groupAt(y)];
    const r = Math.max(0, Math.floor((y - g.top - HEAD) / (tile + gap)));
    const i = Math.min(g.start + r * cols, g.start + g.n - 1);
    return { id: data.ids[i], off: posOf(i) - y, top: scroller.scrollTop < 4 };
  }
  function restore(a) {
    if (!a || a.top) { scroller.scrollTop = 0; return; }
    const i = data.ids.indexOf(a.id);
    if (i >= 0) setY(posOf(i) - a.off);
  }

  function label(g) {
    const k = g.key, loc = Util.locale();
    if (k === 'sec:text') return T('Name, Ordner, Person, Album');
    if (k === 'sec:content') return T('Auf dem Bild erkannt');
    if (mode === 'year') return String(k);
    if (mode === 'month') return new Date(Math.floor(k / 100), (k % 100) - 1, 1).toLocaleDateString(loc, { month: 'long', year: 'numeric' });
    const d = new Date(Math.floor(k / 10000), Math.floor(k / 100) % 100 - 1, k % 100);
    return d.toLocaleDateString(loc, { weekday: 'short', day: 'numeric', month: 'long', year: 'numeric' });
  }

  function tileEl(i) {
    const id = data.ids[i];
    const el = h('div', { class: 'tile' + (sel.has(id) ? ' sel' : '') + (Files.isFav(id) ? ' isfav' : '') + (offline.has(id) ? ' off' : ''), 'data-i': i,
      title: offline.has(id) ? T('Ordner gerade nicht erreichbar (z. B. NAS aus)') : null },
      h('img', { 'data-src': Api.thumb(id), draggable: 'false', decoding: 'async', alt: '' }),
      data.video[i] ? h('span', { class: 'vid' }, Util.icon('i-play')) : null,
      h('span', { class: 'chk', title: T('Auswählen') }),
      h('span', { class: 'favm' }, Util.icon('i-heart')));
    el.firstChild.onerror = () => el.classList.add('broken');
    return el;
  }

  // ---------- Auswahl (Strg+Klick, Shift+Klick, Haken, Tageskopf, Strg+A) ----------
  const sel = new Set();
  let lastI = null;
  // Auswahl begonnen, noch nichts gewählt (Handy: Knopf „Auswählen“ statt langem Drücken)
  let picking = false;
  function startSelect() { picking = true; selChanged(); }
  function selChanged() {
    for (const [i, t] of tiles) t.classList.toggle('sel', sel.has(data.ids[i]));
    for (const [gi, el] of heads) el.classList.toggle('sel', groupAll(groups[gi]));
    const on = sel.size > 0 || picking;
    document.getElementById('v-photos').classList.toggle('selecting', on);
    const bar = document.getElementById('tlSelBar');
    bar.hidden = !on;
    if (on) bar.querySelector('.n').textContent = T('{0} ausgewählt', sel.size.toLocaleString(Util.locale()));
  }
  const groupAll = g => { for (let i = g.start; i < g.start + g.n; i++) if (!sel.has(data.ids[i])) return false; return g.n > 0; };
  function toggle(i, range) {
    const id = data.ids[i];
    if (range && lastI != null && lastI < data.ids.length) {
      const [a, b] = lastI < i ? [lastI, i] : [i, lastI];
      for (let k = a; k <= b; k++) sel.add(data.ids[k]);
    } else if (sel.has(id)) sel.delete(id);
    else sel.add(id);
    lastI = i;
    selChanged();
  }
  function toggleGroup(g) {
    const all = groupAll(g);
    for (let i = g.start; i < g.start + g.n; i++) all ? sel.delete(data.ids[i]) : sel.add(data.ids[i]);
    lastI = g.start;
    selChanged();
  }
  function selectAll() { for (const id of data.ids) sel.add(id); selChanged(); }
  function clearSel() { if (!sel.size && !picking) return; picking = false; sel.clear(); lastI = null; selChanged(); }
  // Auswahl in der Reihenfolge der Zeitleiste
  const selected = () => data.ids.filter(id => sel.has(id));

  function render() {
    if (!groups.length) {
      for (const m of [tiles, heads]) { for (const el of m.values()) el.remove(); m.clear(); }
      return;
    }
    const y0 = scroller.scrollTop - off();
    const top = y0 - BUF, bot = y0 + scroller.clientHeight + BUF;
    const needT = new Set(), needH = new Set();
    const step = tile + gap;
    for (let gi = groupAt(Math.max(0, top)); gi < groups.length && groups[gi].top <= bot; gi++) {
      const g = groups[gi];
      needH.add(gi);
      let el = heads.get(gi);
      if (!el) {
        el = h('div', { class: 'thead' + (groupAll(g) ? ' sel' : ''), 'data-g': gi },
          h('span', { class: 'chk', title: T('Alle dieses Abschnitts auswählen') }), h('b', {}, label(g)), h('span', {}, String(g.n)));
        heads.set(gi, el);
        inner.append(el);
      }
      if (el._v !== ver) { el._v = ver; el.style.transform = `translate(${M ? 12 : PAD}px, ${g.top}px)`; }
      const r0 = Math.max(0, Math.floor((top - g.top - HEAD) / step));
      const r1 = Math.min(g.rows - 1, Math.floor((bot - g.top - HEAD) / step));
      for (let r = r0; r <= r1; r++) {
        for (let c = 0; c < cols; c++) {
          const i = g.start + r * cols + c;
          if (i >= g.start + g.n) break;
          needT.add(i);
          let t = tiles.get(i);
          if (!t) {
            t = old?.get(data.ids[i]);
            if (t) { old.delete(data.ids[i]); t.dataset.i = i; t._v = -1; t.classList.toggle('off', offline.has(data.ids[i])); }
            else { t = tileEl(i); inner.append(t); }
            tiles.set(i, t);
          }
          if (t._v !== ver) {
            t._v = ver;
            t.style.cssText = `width:${tile}px;height:${tile}px;transform:translate(${pad + c * step}px,${g.top + HEAD + r * step}px)`;
          }
        }
      }
    }
    for (const [i, el] of tiles) if (!needT.has(i)) { el.remove(); tiles.delete(i); }
    for (const [i, el] of heads) if (!needH.has(i)) { el.remove(); heads.delete(i); }
    placeMark();
  }
  let raf = 0;
  const schedule = () => { if (!raf) raf = requestAnimationFrame(() => { raf = 0; render(); }); };

  // ---------- Datumsleiste rechts ----------
  function drawScrub() {
    scrub.querySelectorAll('.syr').forEach(e => e.remove());
    if (!groups.length || data.sec?.length) return;
    const H = scrub.clientHeight;
    let lastY = -100, lastYear = null;
    for (const g of groups) {
      const year = mode === 'year' ? g.key : mode === 'month' ? Math.floor(g.key / 100) : Math.floor(g.key / 10000);
      if (year === lastYear) continue;
      lastYear = year;
      const y = g.top / total * H;
      if (y - lastY < 16) continue;
      lastY = y;
      scrub.append(h('div', { class: 'syr', style: `top:${y}px` }, String(year)));
    }
  }
  function placeMark() {
    const max = Math.max(1, total - scroller.clientHeight);
    mark.style.top = Math.min(1, sy() / max) * (scrub.clientHeight - 4) + 'px';
  }
  function scrubLabel(frac) {
    const g = groups[groupAt(frac * (total - scroller.clientHeight))];
    if (!g) return '';
    if (data.sec?.length) return label(g);
    const d = data.day[g.start];
    return new Date(Math.floor(d / 10000), Math.floor(d / 100) % 100 - 1, 1).toLocaleDateString(Util.locale(), { month: 'short', year: 'numeric' });
  }
  function initScrub() {
    const frac = e => { const r = scrub.getBoundingClientRect(); return Math.min(1, Math.max(0, (e.clientY - r.top) / r.height)); };
    const showBubble = e => {
      const f = frac(e);
      bubble.hidden = !groups.length;
      bubble.textContent = scrubLabel(f);
      bubble.style.top = f * scrub.clientHeight + 'px';
    };
    let drag = false, tap = null;
    const jump = e => { setY(frac(e) * (total - scroller.clientHeight)); showBubble(e); };
    // Handy (wie Google Fotos): Leiste selbst laesst Tipps zum Foto durch (CSS), nur der sichtbare Griff ist greifbar.
    // Ziehen verschiebt relativ zum Griff, ein Tipp ohne Ziehen springt nie.
    if (document.documentElement.classList.contains('mobile')) {
      let g = null, hideT = 0;
      scroller.addEventListener('scroll', () => {
        scrub.classList.add('act');
        clearTimeout(hideT);
        hideT = setTimeout(() => scrub.classList.remove('act'), 1500);
      }, { passive: true });
      mark.addEventListener('pointerdown', e => {
        e.stopPropagation(); e.preventDefault();
        g = { id: e.pointerId, y: e.clientY, top: mark.offsetTop, moved: false };
        mark.setPointerCapture(e.pointerId);
        scrub.classList.add('drag');
      });
      mark.addEventListener('pointermove', e => {
        if (!g || e.pointerId !== g.id) return;
        const dy = e.clientY - g.y;
        if (!g.moved && Math.abs(dy) < 6) return;
        g.moved = true;
        const f = Math.min(1, Math.max(0, (g.top + dy) / Math.max(1, scrub.clientHeight - 4)));
        setY(f * (total - scroller.clientHeight));
        bubble.hidden = !groups.length;
        bubble.textContent = scrubLabel(f);
        bubble.style.top = f * scrub.clientHeight + 'px';
      });
      const end = () => { g = null; scrub.classList.remove('drag'); bubble.hidden = true; };
      mark.addEventListener('pointerup', end);
      mark.addEventListener('pointercancel', end);
      return;
    }
    // Knoepfe unter der Leiste haben Vorrang (z. B. „Ausblenden“ einer Karte oben rechts im Scrollbereich):
    // dort startet kein Schnellscrollen, ein Tipp loest den Knopf aus
    const UI = 'button, a[href], input, select, textarea, label, [role="button"], .chk';
    const under = e => {
      for (const el of document.elementsFromPoint(e.clientX, e.clientY)) {
        if (scrub.contains(el)) continue;
        return el.closest(UI);
      }
      return null;
    };
    scrub.addEventListener('pointerdown', e => {
      const u = under(e);
      if (u) { tap = { el: u, x: e.clientX, y: e.clientY }; return; }
      drag = true; scrub.setPointerCapture(e.pointerId); scrub.classList.add('drag'); jump(e);
    });
    scrub.addEventListener('pointermove', e => {
      if (drag) return jump(e);
      const u = under(e);
      scrub.style.cursor = u ? 'pointer' : '';
      if (u) bubble.hidden = true; else showBubble(e);
    });
    scrub.addEventListener('pointerup', e => {
      if (tap) {
        const t = tap; tap = null;
        if (Math.hypot(e.clientX - t.x, e.clientY - t.y) < 12 && under(e) === t.el) { if (/^(INPUT|SELECT|TEXTAREA)$/.test(t.el.tagName)) t.el.focus(); t.el.click(); }
        return;
      }
      drag = false; scrub.classList.remove('drag');
    });
    scrub.addEventListener('pointercancel', () => { tap = null; drag = false; scrub.classList.remove('drag'); });
    scrub.addEventListener('pointerleave', () => { if (!drag) bubble.hidden = true; });
  }

  // ---------- Zoom: eine Stufe fuer Kachelgroesse und Tag/Monat/Jahr (wie Apple Fotos) ----------
  // Wert 0–300: 0–99 Jahre, 100–199 Monate, 200–300 Tage; je Bereich die Kachelgroesse
  const ZMAX = { year: 140, month: 140, day: MAX };
  const MODES = ['year', 'month', 'day'];
  const zOf = (m, s) => { const k = MODES.indexOf(m); return k * 100 + Math.round((Math.min(ZMAX[m], Math.max(MIN, s)) - MIN) / (ZMAX[m] - MIN) * (k === 2 ? 100 : 99)); };
  const fromZ = z => { z = Math.max(0, Math.min(300, z)); const k = Math.min(2, Math.floor(z / 100)), m = MODES[k]; return [m, MIN + (z - k * 100) / (k === 2 ? 100 : 99) * (ZMAX[m] - MIN)]; };
  const modeName = m => ({ day: T('Tage'), month: T('Monate'), year: T('Jahre') })[m];
  function zoomUi() {
    const el = document.getElementById('tlZoom');
    if (!el) return;
    el.querySelector('input').value = zOf(mode, size);
    el.querySelector('.zl').textContent = modeName(mode);
  }
  function setZoom(z, keepAt = null) {
    const [m, s] = fromZ(z);
    if (m !== mode) setMode(m, s);
    else setSize(s, keepAt);
  }
  function setSize(s, keepAt = null) {
    s = Math.max(MIN, Math.min(ZMAX[mode] || MAX, s));
    if (Math.abs(s - size) < 0.5) return;
    const a = anchor();
    size = s;
    pref.set('tlSize', Math.round(size));
    zoomUi();
    layout();
    restore(keepAt || a);
    render();
  }

  function setMode(m, s = null) {
    if (m === mode) return;
    const a = anchor();
    mode = m;
    if (s != null) { size = s; pref.set('tlSize', Math.round(size)); }
    pref.set('tlMode', m);
    zoomUi();
    for (const map of [tiles, heads]) { for (const el of map.values()) el.remove(); map.clear(); }
    buildGroups();
    layout();
    restore(a);
    render();
  }

  // gleiche Fotos in gleicher Reihenfolge (Neuladen ohne Änderung, z. B. während des Einlesens): nichts neu aufbauen
  const sameData = (a, b) => a && b && a.ids.length === b.ids.length && a.ids.every((x, i) => x === b.ids[i])
    && JSON.stringify(a.off || []) === JSON.stringify(b.off || []) && JSON.stringify(a.sec || null) === JSON.stringify(b.sec || null)
    && JSON.stringify(a.day || null) === JSON.stringify(b.day || null) && JSON.stringify(a.video || null) === JSON.stringify(b.video || null);
  function setData(d) {
    if (groups.length && sameData(data, d)) return;
    const a = groups.length ? anchor() : null;
    // Kacheln derselben Fotos weiterverwenden (Neuladen waehrend des Einlesens: kein Flackern, Bilder nicht neu laden)
    old = new Map();
    for (const [i, el] of tiles) old.set(data.ids[i], el);
    tiles.clear();
    data = d;
    // Fotos in nicht erreichbaren Ordnern (NAS aus): grau, Oeffnen mit Hinweis
    offline = new Set(d.off || []);
    // Auswahl behalten, soweit die Fotos in der neuen Liste noch vorkommen (nach dem Einlesen, beim Eingrenzen der Suche)
    if (sel.size) { const now = new Set(d.ids); for (const id of [...sel]) if (!now.has(id)) sel.delete(id); lastI = null; }
    for (const el of heads.values()) el.remove();
    heads.clear();
    buildGroups();
    layout();
    restore(a);
    render();
    for (const el of old.values()) el.remove();
    old = null;
    selChanged();
    const v = d.video.reduce((s, x) => s + x, 0);
    const n = x => x.toLocaleString(Util.locale());
    countEl.textContent = query && d.pending && !d.ids.length ? '' : query
      // Ordner-Chip aktiv: sagen, dass nur dort gesucht wurde (M16)
      ? (d.ids.length ? T('{0} Treffer', n(d.ids.length)) : noHits())
      : d.ids.length ? T('{0} Fotos · {1} Videos', n(d.ids.length - v), n(v)) : '';
    emptyEl.hidden = d.ids.length > 0 || !!query;
    // Reihenfolge waehlbar, sobald der Bildinhalt mitgesucht wurde
    const order = document.getElementById('tlOrder');
    order.hidden = !(d.sec?.length || (query?.text?.trim() && !query.byScore && d.ids.length));
    order.querySelectorAll('button').forEach(b => b.classList.toggle('on', (b.dataset.o === 'score') === !!query?.byScore));
  }

  // Suche/Filter (search.js): null = alles
  let query = null, seq = 0;
  // Bereich: am Handy der gewaehlte Ordner (photofolders.js), am PC die gewaehlten Bibliotheken (libraries.js)
  const scope = () => (typeof PhotoFolders !== 'undefined' && PhotoFolders.dirs()) || (typeof Libraries !== 'undefined' && Libraries.dirs()) || null;
  /// liefert true, wenn der Stand gezeigt wird (nicht von einem späteren Nachladen überholt)
  async function reload(fresh = false) {
    const my = ++seq;
    // neue Suche ohne schnelle Antwort (Server ausgelastet, gerade gestartet): sagen, dass gesucht wird
    const slow = fresh === true && query ? setTimeout(() => { if (my === seq) note({ ids: data.ids, pending: true }, T('Sucht …')); }, 350) : 0;
    try {
      const sc = scope(), q = query;
      const d = q ? await Api.invoke('search', { q, scope: sc, quick: true }) : await Api.invoke('timeline', { scope: sc });
      if (my !== seq) return;
      setData(d);
      note(d);
      // Inhaltssuche lädt noch (erste Suche nach dem Start): Treffer nach Namen stehen schon da, der Rest kommt nach
      if (d.pending) Api.invoke('search', { q, scope: sc }).then(x => { if (my === seq) { setData(x); note(x); } })
        .catch(e => { Api.log('timeline', String(e)); if (my === seq) note({ ...d, pending: false }); });
      return true;
    } catch (e) { Api.log('timeline', String(e)); if (my === seq) note({ ids: data.ids }); }
    finally { clearTimeout(slow); }
  }
  // Zeile über den Treffern: Bildinhalte werden noch durchsucht; am Handy auch „Keine Treffer“ (dort fehlt der Zähler)
  function note(d, busyText = T('Bildinhalte werden noch durchsucht …')) {
    const el = document.getElementById('tlNote');
    const busy = !!(query && d.pending), none = !!(M && query && !busy && !d.ids.length);
    el.hidden = !busy && !none;
    el.replaceChildren(...(busy ? [h('span', { class: 'spin' }), h('span', {}, busyText)] : none ? [h('span', {}, noHits())] : []));
  }
  const noHits = () => PhotoFolders.current?.() ? T('Keine Treffer in „{0}“ – „Alle“ wählen, um überall zu suchen', PhotoFolders.label(PhotoFolders.current())) : T('Keine Treffer');
  function setQuery(q) {
    const was = !!query;
    query = q;
    reload(true).then(() => { if (was !== !!q || q) scroller.scrollTop = 0; });
  }

  function init(open) {
    onOpen = open;
    scroller = document.getElementById('tl');
    inner = document.getElementById('tlInner');
    scrub = document.getElementById('scrub');
    bubble = document.getElementById('scrubBubble');
    mark = document.getElementById('scrubMark');
    emptyEl = document.getElementById('tlEmpty');
    countEl = document.getElementById('tlCount');
    // Karten in den Scrollbereich (vor das Raster), damit sie mit den Fotos wegscrollen (PC und Handy)
    {
      const cards = [document.getElementById('tlCard')];
      scroller.prepend(...cards);
      // Karte kommt/geht: Raster rutscht, sichtbaren Bereich neu zeichnen
      const ro = new ResizeObserver(() => schedule());
      for (const c of cards) ro.observe(c);
    }
    scroller.addEventListener('scroll', schedule, { passive: true });
    new ResizeObserver(Util.debounce(() => { const a = anchor(); layout(); restore(a); render(); }, 60)).observe(scroller);
    // Strg+Mausrad / Pinch (kommt in der WebView als Strg+Rad): Kachelgroesse um die Mausposition
    scroller.addEventListener('wheel', e => {
      if (!e.ctrlKey) return;
      e.preventDefault();
      const tEl = e.target.closest('.tile');
      const keep = tEl ? { id: data.ids[+tEl.dataset.i], off: tEl.getBoundingClientRect().top - scroller.getBoundingClientRect().top } : null;
      // eine Stufe: unter der kleinsten Kachel weiter zu Monaten, dann Jahren (und zurueck)
      setZoom(zOf(mode, size) - e.deltaY * 0.08, keep);
    }, { passive: false });
    // Klick: oeffnen; Haken, Strg+Klick oder waehrend einer Auswahl: auswaehlen; Shift+Klick: Bereich
    let longAt = 0;
    inner.addEventListener('click', e => {
      if (Date.now() - longAt < 700) return;  // Loslassen nach langem Druecken
      const hd = e.target.closest('.thead');
      if (hd) { if (e.target.closest('.chk') || sel.size || picking) toggleGroup(groups[+hd.dataset.g]); return; }
      const t = e.target.closest('.tile');
      if (!t) return;
      const i = +t.dataset.i;
      if (e.shiftKey) toggle(i, true);
      else if (e.ctrlKey || e.metaKey || sel.size || picking || e.target.closest('.chk')) toggle(i, false);
      else onOpen(data, i);
    });
    // Handy: zwei Finger = Spaltenzahl aendern (Griff der Datumsleiste: initScrub)
    if (M) {
      let pinch = null;
      const dist = t => Math.hypot(t[0].clientX - t[1].clientX, t[0].clientY - t[1].clientY);
      scroller.addEventListener('touchstart', e => { if (e.touches.length === 2) pinch = { d: dist(e.touches) }; }, { passive: true });
      scroller.addEventListener('touchmove', e => {
        if (!pinch || e.touches.length !== 2) return;
        const r = dist(e.touches) / pinch.d;
        const n = r > 1.3 ? mcols - 1 : r < 0.77 ? mcols + 1 : mcols;
        if (n === mcols) return;
        pinch.d = dist(e.touches);
        const k = MODES.indexOf(mode);
        // wie am PC eine Stufe: ueber 8 Spalten zu Monaten/Jahren, unter 4 (Monate/Jahre) zurueck zu feiner
        if (n > 8 && k > 0) { mcols = 6; pref.set('tlColsM', 6); return setMode(MODES[k - 1]); }
        if (n < 4 && k < 2) { mcols = 6; pref.set('tlColsM', 6); return setMode(MODES[k + 1]); }
        if (n < 2 || n > 8) return;
        const a = anchor();
        mcols = n;
        pref.set('tlColsM', n);
        layout(); restore(a); render();
      }, { passive: true });
      scroller.addEventListener('touchend', e => { if (e.touches.length < 2) pinch = null; }, { passive: true });
    }
    // Rechtsklick auf eine Kachel: Datei oeffnen, kopieren, im Ordner zeigen (bei Auswahl fuer alle ausgewaehlten)
    // Handy: langes Druecken waehlt aus (wie in der Galerie), danach waehlt Tippen weitere
    inner.addEventListener('contextmenu', e => {
      const t = e.target.closest('.tile');
      if (!t) return;
      e.preventDefault();
      if (M) { longAt = Date.now(); if (!sel.has(data.ids[+t.dataset.i])) toggle(+t.dataset.i, false); Util.buzz(20); return; }
      const id = data.ids[+t.dataset.i];
      if (sel.has(id) && sel.size > 1) Files.menu(e.clientX, e.clientY, selected());
      else Files.menu(e.clientX, e.clientY, id, sel.size ? [] : [[T('Auswählen'), () => toggle(+t.dataset.i, false)]]);
    });
    // Leiste der Auswahl
    const bar = document.getElementById('tlSelBar');
    // Handy: nur Symbole (Text passt nicht in eine Zeile)
    if (M) bar.querySelector('.all').hidden = true;
    bar.querySelector('.share').onclick = () => Share.toApps(selected());
    bar.querySelector('.x').onclick = clearSel;
    bar.querySelector('.all').onclick = selectAll;
    bar.querySelector('.clip').onclick = () => Files.clipboard(selected());
    bar.querySelector('.clip').hidden = !Api.can.clipboard;
    bar.querySelector('.copy').onclick = () => Files.copyTo(selected());
    bar.querySelector('.fav').onclick = () => Files.toggleFav(selected());
    const del = async () => { if (await Files.remove(selected())) clearSel(); };
    bar.querySelector('.del').onclick = del;
    // bearbeitete Fotos: Vorschau neu laden
    document.addEventListener('photos-edited', e => {
      const ids = new Set(e.detail);
      for (const [i, t] of tiles) if (ids.has(data.ids[i])) t.querySelector('img').dataset.src = Api.thumb(data.ids[i]);
    });
    document.addEventListener('fav-changed', () => {
      for (const [i, t] of tiles) t.classList.toggle('isfav', Files.isFav(data.ids[i]));
      if (query?.fav) reload();
    });
    bar.querySelector('.alb').onclick = e => { const r = e.currentTarget.getBoundingClientRect(); Files.toAlbum(selected(), r.left, r.bottom + 4); };
    bar.querySelector('.more').onclick = e => { const r = e.currentTarget.getBoundingClientRect(); Files.menu(r.right - 250, r.bottom + 4, selected()); };
    document.addEventListener('keydown', e => {
      if (App.view !== 'photos' || !document.getElementById('viewer').hidden || document.querySelector('.ask-back, .ctxmenu')) return;
      if (e.target.closest?.('input, textarea, select')) return;
      const k = e.key.toLowerCase();
      if ((e.ctrlKey || e.metaKey) && k === 'a') { e.preventDefault(); selectAll(); }
      else if ((e.ctrlKey || e.metaKey) && k === 'c' && sel.size && Api.can.clipboard) { e.preventDefault(); Files.clipboard(selected()); }
      else if ((e.ctrlKey || e.metaKey) && k === 'p' && sel.size) { e.preventDefault(); Print.ids(selected()); }
      else if (e.key === 'Escape' && sel.size) clearSel();
      else if (e.key === 'Delete' && sel.size) del();
    });
    // Zoom-Leiste: Regler, − / +, Name der Stufe (Tippen wechselt Tage → Monate → Jahre, v. a. am Handy)
    const zb = document.getElementById('tlZoom');
    zb.querySelector('input').oninput = e => setZoom(+e.target.value);
    zb.querySelector('.zm').onclick = () => setZoom(zOf(mode, size) - 25);
    zb.querySelector('.zp').onclick = () => setZoom(zOf(mode, size) + 25);
    zb.querySelector('.zl').onclick = () => setMode(MODES[(MODES.indexOf(mode) + 2) % 3]);
    if (size > (ZMAX[mode] || MAX)) size = ZMAX[mode];
    zoomUi();
    initScrub();
  }

  // Bildansicht hat geblaettert: Foto im Raster sichtbar halten
  function reveal(i) {
    const y = posOf(i), v = sy();
    if (y < v || y + tile > v + scroller.clientHeight) setY(y - scroller.clientHeight / 3);
  }

  // anderer Bereich gewaehlt: neu laden, nach oben
  const rescope = () => reload().then(() => { scroller.scrollTop = 0; });
  return { init, reload, rescope, reveal, setQuery, selectAll, clearSel, startSelect, selected, toggle, setMode, mode: () => mode, current: () => ({ data, query }), relabel: () => { for (const el of heads.values()) el.remove(); heads.clear(); zoomUi(); render(); } };
})();
