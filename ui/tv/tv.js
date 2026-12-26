// 1.4 Unforget am Fernseher (Google TV / Android TV über die TV-App, oder ein Browser am Fernseher).
// Nur mit dem Steuerkreuz bedienbar: Pfeiltasten, OK (Enter), Zurück (Escape/Backspace bzw. Zurück-Taste der App).
// Startseite mit Reihen (Zuletzt, Ordner, Jahre, Einstellungen) → Raster → Vollbild mit Diashow.
// Kopplung: der Fernseher zeigt einen 6-stelligen Code und einen QR-Code; ein angemeldetes Konto gibt ihn am Handy
// oder PC ein (Einstellungen → Konto → Fernseher anmelden). Danach hat der Fernseher eine eigene Sitzung (uf-server tv.rs).
// Schonend für den Server: Vorschaubilder nur für Sichtbares, höchstens 3 gleichzeitig; Zeitleiste und Ordner einmal
// laden (frühestens nach 10 Minuten neu); im Vollbild nur das aktuelle und das nächste Bild.

// Bewegung mit dem Steuerkreuz – reine Funktionen (Test: tools/tv-nav-test.mjs)
const TvNav = {
  /// Raster: i = Kachel (-1 = Leiste darüber), n Kacheln, cols Spalten. Links/rechts bleiben in der Zeile.
  grid(i, key, n, cols) {
    if (n <= 0) return -1;
    if (i < 0) return key === 'ArrowDown' ? 0 : -1;
    const col = i % cols;
    switch (key) {
      case 'ArrowLeft': return col > 0 ? i - 1 : i;
      case 'ArrowRight': return col < cols - 1 && i + 1 < n ? i + 1 : i;
      case 'ArrowUp': return i - cols >= 0 ? i - cols : -1;
      case 'ArrowDown': {
        if (i + cols < n) return i + cols;
        // letzte Zeile nur teilweise voll: auf die letzte Kachel, wenn sie weiter unten liegt
        return Math.floor((n - 1) / cols) > Math.floor(i / cols) ? n - 1 : i;
      }
      default: return i;
    }
  },
  /// Reihen der Startseite: pos = { r, c: [Spalte je Reihe] }, lens = Länge je Reihe (leere Reihen werden übersprungen)
  rows(pos, key, lens) {
    const c = pos.c.slice();
    let r = pos.r;
    if (key === 'ArrowUp' || key === 'ArrowDown') {
      const d = key === 'ArrowUp' ? -1 : 1;
      for (let x = r + d; x >= 0 && x < lens.length; x += d) if (lens[x] > 0) { r = x; break; }
    } else if (key === 'ArrowLeft') c[r] = Math.max(0, (c[r] || 0) - 1);
    else if (key === 'ArrowRight') c[r] = Math.min(Math.max(0, lens[r] - 1), (c[r] || 0) + 1);
    return { r, c };
  },
};
if (typeof module !== 'undefined') module.exports = TvNav;

if (typeof document !== 'undefined') (() => {
  const $ = s => document.querySelector(s);
  const h = (tag, attrs = {}, ...kids) => {
    const e = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs)) {
      if (v == null || v === false) continue;
      if (k === 'class') e.className = v; else if (k.startsWith('on')) e[k] = v; else e.setAttribute(k, v);
    }
    for (const k of kids.flat()) if (k != null) e.append(k);
    return e;
  };
  const app = window.UfTv || null;   // Brücke der Android-App (fehlt im Browser)
  const store = (k, v) => { try { if (v === undefined) return localStorage.getItem('uf-tv-' + k); localStorage.setItem('uf-tv-' + k, v); } catch { return null; } };
  const theme = () => { document.documentElement.dataset.theme = store('theme') || (matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark'); };
  theme();
  document.title = 'Unforget';

  // ---------- Verbindung ----------
  class Offline extends Error {}
  class NoSession extends Error {}
  // fetch mit Zeitgrenze: ein ausgeschalteter Server-PC antwortet oft gar nicht (sonst 2 min Warten)
  function tfetch(u, opts = {}, ms = 8000) {
    const c = new AbortController(), to = setTimeout(() => c.abort(), ms);
    return fetch(u, { ...opts, signal: c.signal }).finally(() => clearTimeout(to));
  }
  async function api(cmd, args) {
    let r;
    try {
      r = await tfetch('../api/' + cmd, { method: 'POST', credentials: 'same-origin', headers: { 'content-type': 'application/json' }, body: JSON.stringify(args || {}) }, 20000);
    } catch { throw new Offline(); }
    if (r.status === 401) throw new NoSession();
    if (r.status >= 500) throw new Offline();
    const t = await r.text();
    if (!r.ok) throw new Error(t || r.statusText);
    return t ? JSON.parse(t) : null;
  }
  const url = (kind, id) => `../uf/${kind}/${id}`;

  // ---------- Vorschaubilder: nur Sichtbares, höchstens 3 gleichzeitig ----------
  const Thumbs = (() => {
    const queue = [];
    let busy = 0;
    const pump = () => {
      while (busy < 3 && queue.length) {
        const img = queue.shift();
        if (!img.isConnected || img.src) continue;
        busy++;
        const done = () => { busy--; img.onload = img.onerror = null; pump(); };
        img.onload = done;
        img.onerror = () => { img.classList.add('broken'); done(); };
        img.src = img.dataset.src;
      }
    };
    return {
      want(img) { if (!img.src && !queue.includes(img)) { queue.push(img); pump(); } },
      // beim Wechsel der Ansicht: Wartendes verwerfen (der Server soll nichts Unsichtbares rechnen)
      clear() { queue.length = 0; },
    };
  })();
  const thumb = id => { const i = h('img', { alt: '', 'data-src': url('thumb', id), decoding: 'async' }); return i; };

  // ---------- Daten (einmal laden, frühestens nach 10 Minuten neu) ----------
  const Data = {
    at: 0, tl: null, folders: null,
    async load(force) {
      if (!force && this.tl && Date.now() - this.at < 600000) return;
      const [tl, folders] = await Promise.all([api('timeline', {}), api('folders', {})]);
      this.tl = tl; this.folders = folders; this.at = Date.now();
    },
    years() {
      const tl = this.tl, out = [];
      for (let i = 0; i < tl.ids.length; i++) {
        const y = Math.floor((tl.day[i] || 0) / 10000);
        if (!y) continue;
        const last = out[out.length - 1];
        if (last && last.year === y) last.n++; else if (!out.some(o => o.year === y)) out.push({ year: y, n: 1, cover: tl.ids[i] });
        else out.find(o => o.year === y).n++;
      }
      return out.sort((a, b) => b.year - a.year);
    },
    yearList(y) {
      const tl = this.tl, ids = [], video = [];
      for (let i = 0; i < tl.ids.length; i++) if (Math.floor((tl.day[i] || 0) / 10000) === y) { ids.push(tl.ids[i]); video.push(tl.video[i]); }
      return { ids, video };
    },
  };
  const folderName = f => {
    const s = (f.dir || f.root_path || '').replace(/[\\/]+$/, '').split(/[\\/]/).pop();
    return s || f.root_path || '–';
  };

  // ---------- Bildschirme ----------
  const root = $('#tv');
  let screen = null;          // { key(e) → true wenn behandelt, back() → true wenn behandelt, leave() }
  const show = (s, el) => { screen?.leave?.(); Thumbs.clear(); screen = s; root.replaceChildren(el); };

  function message(title, text, btns) {
    const el = h('div', { class: 'msg' }, h('h1', {}, title), text ? h('p', {}, text) : null, h('div', { class: 'btns' }, btns.map(([l]) => h('button', { class: 'btn' }, l))));
    let f = 0;
    const paint = () => el.querySelectorAll('.btn').forEach((b, i) => b.classList.toggle('focus', i === f));
    paint();
    show({
      key(e) {
        if (e.key === 'ArrowLeft') f = Math.max(0, f - 1); else if (e.key === 'ArrowRight') f = Math.min(btns.length - 1, f + 1);
        else if (e.key === 'Enter') btns[f][1](); else return false;
        paint(); return true;
      },
    }, el);
  }

  function offline() {
    message(T('Server nicht erreichbar'), T('Ist der Server eingeschaltet und der Fernseher im selben Netz?'),
      [[T('Erneut versuchen'), start], ...(app?.changeServer ? [[T('Anderer Server'), () => app.changeServer()]] : [])]);
  }
  // Fehler beim Laden: Server weg → Meldung; Sitzung weg (am Handy abgemeldet) → neu koppeln
  // Ladefehler im Vollbild: Server weg (nicht nur dieses Bild) → Offline-Meldung
  const reachable = () => tfetch('/healthz', { cache: 'no-store' }, 5000).then(r => r.ok, () => false);
  // Anmeldestand: true/false, null = Server nicht erreichbar
  const pairedNow = () => tfetch('info', { credentials: 'same-origin', cache: 'no-store' }, 5000).then(r => r.ok ? r.json() : null).then(j => j ? !!j.paired : null, () => null);
  // am Handy/PC abgemeldet: sofort alles anhalten, nichts Geladenes mehr zeigen, Zwischenspeicher leeren, neu koppeln
  function signedOut() { screen?.leave?.(); screen = null; root.replaceChildren(); Data.tl = Data.folders = null; Data.at = 0; app?.signedOut?.(); pair(); }
  // regelmäßig nachfragen (kleine Antwort): gecachte Bilder liefen sonst ohne gültige Anmeldung weiter
  setInterval(async () => { if (document.hidden || !screen || screen.pairing) return; if ((await pairedNow()) === false && screen && !screen.pairing) signedOut(); }, 15000);
  const fail = e => { if (e instanceof NoSession) signedOut(); else if (e instanceof Offline) offline(); else message(T('Das ging gerade nicht'), String(e.message || e), [[T('Erneut versuchen'), start]]); };

  // ---------- Kopplung ----------
  let pairTimer = null;
  async function pair() {
    clearTimeout(pairTimer);
    const name = app?.deviceName?.() || T('Fernseher');
    let r;
    try {
      const res = await tfetch('pair', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ op: 'start', name, base: location.origin }) });
      if (res.status === 429) { message(T('Bitte kurz warten'), T('Zu viele offene Codes – bitte etwas warten.'), [[T('Erneut versuchen'), pair]]); return; }
      if (!res.ok) throw new Offline();
      r = await res.json();
    } catch { return offline(); }
    const qr = h('div', { class: 'qr' });
    if (r.qr) qr.innerHTML = r.qr;
    const el = h('div', { class: 'pair' },
      h('div', { class: 'pair-text' },
        h('h1', {}, T('Fernseher anmelden')),
        h('p', {}, T('Am Handy oder PC in Unforget: Einstellungen → Konto → Fernseher anmelden, dann diesen Code eingeben – oder den QR-Code scannen.')),
        h('div', { class: 'code', 'aria-label': T('Code') }, r.code.slice(0, 3) + ' ' + r.code.slice(3)),
        h('p', { class: 'dim' }, T('Der Code gilt {0} Minuten.', r.minutes)),
        h('p', { class: 'dim' }, location.host)),
      qr);
    show({ pairing: true, leave() { clearTimeout(pairTimer); } }, el);
    let lost = 0;
    const poll = async () => {
      let s;
      try {
        const res = await tfetch('pair', { method: 'POST', credentials: 'same-origin', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ op: 'poll', secret: r.secret }) });
        s = res.ok ? (await res.json()).state : 'wait';
        lost = 0;
      } catch { s = 'wait'; lost++; }
      if (!el.isConnected) return;
      if (lost >= 3) return offline();   // Server weg (ca. 6 s): Meldung statt stummem Warten
      if (s === 'ok') { app?.paired?.(); return start(); }
      if (s === 'gone') return pair();   // abgelaufen: neuer Code
      pairTimer = setTimeout(poll, 2000);
    };
    pairTimer = setTimeout(poll, 2000);
  }

  // ---------- Startseite ----------
  let homePos = { r: 0, c: [] };
  async function home(force) {
    try { await Data.load(force); } catch (e) { return fail(e); }
    const tl = Data.tl;
    const recent = { ids: tl.ids.slice(0, 500), video: tl.video.slice(0, 500) };
    const folders = Data.folders.filter(f => f.count > 0 && f.cover).sort((a, b) => folderName(a).localeCompare(folderName(b)));
    const years = Data.years();
    const speed = +(store('speed') || 10);
    const rows = [
      { title: T('Zuletzt'), items: recent.ids.slice(0, 40).map((id, i) => ({ id, label: null, video: recent.video[i], open: () => viewer(recent, i, false) })) },
      { title: T('Ordner'), items: folders.map(f => ({ id: f.cover, label: folderName(f), sub: T('{0} Fotos', f.count), open: () => folderGrid(f) })) },
      { title: T('Jahre'), items: years.map(y => ({ id: y.cover, label: String(y.year), sub: T('{0} Fotos', y.n), open: () => grid(String(y.year), Data.yearList(y.year)) })) },
      { title: T('Einstellungen'), items: [
        { label: T('Diashow: {0} s', speed), open: () => { store('speed', speed === 5 ? 10 : speed === 10 ? 20 : 5); home(); } },
        { label: (document.documentElement.dataset.theme === 'light' ? T('Hell') : T('Dunkel')), open: () => { store('theme', document.documentElement.dataset.theme === 'light' ? 'dark' : 'light'); theme(); home(); } },
        { label: T('Neu laden'), open: () => home(true) },
        ...(app?.changeServer ? [{ label: T('Anderer Server'), open: () => app.changeServer() }] : []),
      ] },
    ];
    const lens = rows.map(r => r.items.length);
    if (!lens[homePos.r]) homePos = TvNav.rows({ r: -1, c: homePos.c }, 'ArrowDown', lens);
    const el = h('div', { class: 'home' }, h('div', { class: 'brand' }, 'Unforget'));
    const rowEls = rows.map(r => {
      const track = h('div', { class: 'track' });
      const re = h('section', { class: 'row' + (r.items.length ? '' : ' empty') }, h('h2', {}, r.title), track);
      if (!r.items.length) track.append(h('div', { class: 'dim' }, T('Nichts gefunden')));
      el.append(re);
      return { re, track };
    });
    // je Reihe nur die Karten um die Auswahl herum (viele Ordner: der Fernseher soll flüssig bleiben)
    const paint = () => {
      rows.forEach((r, ri) => {
        if (!r.items.length) return;
        const c = homePos.c[ri] || 0, { re, track } = rowEls[ri];
        const from = Math.max(0, c - 2), to = Math.min(r.items.length, from + 9);
        track.replaceChildren(...r.items.slice(from, to).map((it, k) => {
          const i = from + k;
          const card = h('div', { class: 'card' + (it.id ? '' : ' plain') + (ri === homePos.r && i === c ? ' focus' : '') },
            it.id ? thumb(it.id) : null, it.video ? h('span', { class: 'badge' }, '▶') : null,
            it.label ? h('div', { class: 'cap' }, h('b', {}, it.label), it.sub ? h('span', {}, it.sub) : null) : null);
          return card;
        }));
        if (from > 0) track.prepend(h('div', { class: 'more' }, '‹'));
        re.classList.toggle('cur', ri === homePos.r);
        track.querySelectorAll('img').forEach(Thumbs.want);
      });
      // Zeile mittig – aber nie so, dass der Titel oben halb abgeschnitten steht
      const cur = rowEls[homePos.r]?.re;
      if (cur) {
        const top = cur.offsetTop - (el.clientHeight - cur.offsetHeight) / 2;
        el.scrollTo({ top: cur.offsetTop + cur.offsetHeight <= el.clientHeight ? 0 : top, behavior: 'smooth' });
      }
    };
    show({
      key(e) {
        if (e.key === 'Enter') { rows[homePos.r].items[homePos.c[homePos.r] || 0]?.open(); return true; }
        if (!e.key.startsWith('Arrow')) return false;
        homePos = TvNav.rows(homePos, e.key, lens);
        paint(); return true;
      },
    }, el);
    paint();
  }

  async function folderGrid(f) {
    let list;
    try { list = await api('folder_photos', { root: f.root, dir: f.dir, recursive: false }); } catch (e) { return fail(e); }
    grid(folderName(f), list);
  }

  // ---------- Raster (virtuell: nur die Zeilen um die Auswahl) ----------
  function grid(title, list, at = 0) {
    const n = list.ids.length, cols = 6;
    let i = Math.min(at, n - 1);
    const bar = h('div', { class: 'bar' }, h('h1', {}, title), h('span', { class: 'dim' }, T('{0} Fotos', n)), h('div', { class: 'btn slide' }, '▶ ' + T('Diashow')));
    const body = h('div', { class: 'gbody' });
    const el = h('div', { class: 'grid' }, bar, body);
    const paint = () => {
      bar.querySelector('.slide').classList.toggle('focus', i < 0);
      const fr = Math.max(0, Math.floor(Math.max(i, 0) / cols) - 1);
      const from = fr * cols, to = Math.min(n, from + cols * 4);
      body.replaceChildren(...list.ids.slice(from, to).map((id, k) => h('div', { class: 'tile' + (from + k === i ? ' focus' : '') }, thumb(id), list.video[from + k] ? h('span', { class: 'badge' }, '▶') : null)));
      body.querySelectorAll('img').forEach(Thumbs.want);
    };
    show({
      key(e) {
        if (e.key === 'Enter') { if (i < 0) viewer(list, 0, true, back); else viewer(list, i, false, back); return true; }
        if (!e.key.startsWith('Arrow')) return false;
        i = TvNav.grid(i, e.key, n, cols);
        paint(); return true;
      },
      back() { home(); return true; },
    }, el);
    const back = idx => grid(title, list, idx);
    paint();
  }

  // ---------- Vollbild mit Diashow ----------
  function viewer(list, start, slideshow, back = () => home()) {
    let i = start, playing = slideshow, timer = null, info = false, was = false;
    const speed = +(store('speed') || 10) * 1000;
    const img = h('img', { class: 'full', alt: '' });
    const vid = h('video', { class: 'full', playsinline: '', preload: 'metadata' });
    const note = h('div', { class: 'note' });
    const ov = h('div', { class: 'info' });
    const state = h('div', { class: 'state' });
    const el = h('div', { class: 'viewer' }, img, vid, note, ov, state);
    let pre = null, watch = null;
    const next = d => { const j = i + d; if (j < 0 || j >= list.ids.length) return false; i = j; load(); return true; };
    // Diashow läuft im Kreis (Bilderrahmen); die Pfeiltasten bleiben an den Enden stehen
    const advance = () => { if (!next(1) && list.ids.length > 1) { i = 0; load(); } };
    const schedule = () => {
      clearTimeout(timer);
      if (!playing || list.video[i]) return;   // Videos laufen bis zum Ende
      timer = setTimeout(advance, speed);
    };
    const paintState = () => { state.textContent = playing ? '▶' : '❚❚'; state.classList.toggle('on', info || (!playing && slideshow)); };
    const load = () => {
      clearTimeout(timer); clearTimeout(watch);
      const id = list.ids[i];
      note.textContent = '';
      ov.classList.remove('on'); info = false;
      if (list.video[i]) {
        img.hidden = true; vid.hidden = false;
        vid.src = url('file', id);
        vid.play().catch(() => {});
      } else {
        vid.pause(); vid.removeAttribute('src'); vid.load(); vid.hidden = true;
        img.hidden = false;
        img.onload = () => schedule();
        img.onerror = async () => { const p = await pairedNow(); if (!el.isConnected) return; if (p === null) return offline(); if (p === false) return signedOut(); note.textContent = T('Dieses Bild kann nicht angezeigt werden.'); schedule(); };
        img.src = url('view', id);
        // hängt das Laden: ist der Server noch da? (langsamer Server → weiter warten)
        watch = setTimeout(async () => { if (img.complete || list.ids[i] !== id) return; if (!(await reachable()) && el.isConnected && list.ids[i] === id) offline(); }, 8000);
        // nur das nächste Bild vorab (nicht mehr – der Server rechnet Ansichten bei Bedarf)
        const k = i + 1 < list.ids.length ? i + 1 : 0, nid = list.ids[k];
        if (k !== i && !list.video[k]) { pre = new Image(); pre.src = url('view', nid); }
      }
      paintState();
    };
    vid.onended = () => { if (playing) advance(); };
    vid.onerror = async () => {
      if (!vid.getAttribute('src')) return;
      const p = await pairedNow(); if (!el.isConnected) return; if (p === null) return offline(); if (p === false) return signedOut();
      note.textContent = T('Dieses Video kann der Fernseher nicht abspielen (Format). Am PC oder Handy ansehen.');
      if (playing) { clearTimeout(timer); timer = setTimeout(advance, 4000); }
    };
    const showInfo = async () => {
      info = !info;
      ov.classList.toggle('on', info);
      paintState();
      if (!info) return;
      const id = list.ids[i];
      ov.textContent = '…';
      try {
        const d = await api('asset_detail', { id, exif: false });
        if (list.ids[i] !== id) return;
        const when = d.taken_at ? new Date(d.taken_at).toLocaleString(I18n.lang === 'en' ? 'en-GB' : 'de-AT', { dateStyle: 'full', timeStyle: 'short' }) : '';
        const name = d.name || (d.files?.[0]?.rel || '').split(/[\\/]/).pop();
        ov.replaceChildren(h('b', {}, when || name), h('span', {}, name), h('span', { class: 'dim' }, `${i + 1} / ${list.ids.length}`));
      } catch { ov.replaceChildren(h('span', { class: 'dim' }, `${i + 1} / ${list.ids.length}`)); }
    };
    show({
      key(e) {
        if (e.key === 'ArrowRight') { next(1); return true; }
        if (e.key === 'ArrowLeft') { next(-1); return true; }
        if (e.key === 'Enter') {
          // OK: Info zeigen und anhalten; noch einmal OK: Info weg, weiter wie vorher
          if (!info) { was = playing; playing = false; if (list.video[i]) vid.pause(); }
          else { playing = was; if (list.video[i]) vid.play().catch(() => {}); }
          showInfo(); schedule(); return true;
        }
        if (e.key === 'MediaPlayPause' || e.key === ' ') {
          playing = !playing; slideshow = true;
          if (list.video[i]) { if (vid.paused) vid.play().catch(() => {}); else vid.pause(); }
          paintState(); schedule(); return true;
        }
        return e.key.startsWith('Arrow');
      },
      back() { back(i); return true; },
      leave() { clearTimeout(timer); clearTimeout(watch); vid.pause(); vid.removeAttribute('src'); vid.load(); pre = null; app?.keepScreenOn?.(false); },
    }, el);
    app?.keepScreenOn?.(true);
    load();
  }

  // ---------- Tasten ----------
  const BACK = new Set(['Escape', 'Backspace', 'GoBack', 'BrowserBack']);
  addEventListener('keydown', e => {
    if (!screen) return;
    if (BACK.has(e.key)) { e.preventDefault(); if (!window.tvBack()) app?.exit?.(); return; }
    if (screen.key?.(e)) e.preventDefault();
  });
  /// Zurück-Taste (die App fragt hier nach): true = behandelt, false = App schließen
  window.tvBack = () => !!screen?.back?.();

  async function start() {
    let info;
    try {
      const r = await tfetch('info', { credentials: 'same-origin', cache: 'no-store' });
      if (!r.ok) throw 0;
      info = await r.json();
    } catch { return offline(); }
    if (!info.paired) return Data.tl ? signedOut() : pair();
    home(true);
  }
  start();
})();
