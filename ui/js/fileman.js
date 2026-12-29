// 0.4 Dateien (PC, Server, Handy): Dateimanager über die Datei-Schnittstelle (uf-core/fileman.rs, Befehle fm_*).
// Maßstab: am PC wie der Windows-Explorer (Ordnerbaum links, Vor/Zurück/Hoch, Maustasten und Alt+Pfeile, Spalten
// Name · Änderungsdatum · Art · Größe zum Sortieren, Kachelansicht), am Handy wie Google Files (schlanke Kopfzeile,
// Liste mit Vorschaubild und Größe/Datum darunter, Raster als Umschalter, runder Knopf für „Neuer Ordner“, die
// Zurück-Geste geht einen Ordner hoch). Große Ordner öffnen sofort und füllen sich seitenweise (fm_page); die Liste
// zeichnet nur, was zu sehen ist (virtualisiert), Vorschaubilder kommen beim Scrollen nach.
// Speicherorte mit Speicherbalken (fm_usage: Fotos · Videos · WhatsApp · Downloads · Dokumente · Sonstiges).
// Handy: dazu der eigene PC/Server über die Abgleich-Verbindung (Pfade mit „@pc:“, remote_*) und eigene
// Netzlaufwerke (SMB, Pfade „smb:<id>:/…“, net_*). Rechte prüft der Kern.
const FileMan = (() => {
  const { h } = Util;
  const $ = s => document.querySelector(s);
  let places = [], cur = null, items = [], view = [], sel = new Set(), anchor = null, filter = '', loading = 0;
  let target = null, remoteErr = '', loadState = null, noAccess = false;
  const back = [], fwd = [];
  const mode = () => Util.pref.get('fmMode', 'list');
  // Kategorie „Downloads“: nach Datum, neueste zuerst – bis man selbst anders sortiert (D1)
  let catSort = null, catRoot = null;
  const sortBy = () => catSort && cur && catRoot && norm(cur) === norm(catRoot) ? catSort : Util.pref.get('fmSort', { key: 'name', dir: 1 });
  // versteckte Dateien/Ordner (Name beginnt mit „.“) standardmäßig aus (D2)
  const showHidden = () => Util.pref.get('fmHidden', false);
  const phone = () => App.mobile && !Api.server;
  const explorer = () => !phone();
  // Darstellung wie am Handy (Liste mit Name und darunter Größe/Datum, Auswahlleiste, runder Knopf): Handy-App UND Server im
  // schmalen Browser (A01). phone() bleibt für das, was nur die Handy-App kann (dieses Handy, Übertragen zum PC …).
  const compact = () => App.mobile;
  const R = '@pc:';
  const isR = p => typeof p === 'string' && p.startsWith(R);
  const un = p => isR(p) ? p.slice(R.length) : p;
  const re = p => R + p;
  // 0.4 Abschnitt 5b: fremde Netzlaufwerke (SMB2/3, netdrive.rs) – nur von Hand
  const isN = p => typeof p === 'string' && p.startsWith('smb:');
  let drives = [], xferNet = null;
  // 0.4: Handy als Speicherort am PC/Server (über die Kopplung, phonefs.rs) – Pfade „@ph:<Gerät>:/storage/…“
  const isP = p => typeof p === 'string' && p.startsWith('@ph:');
  const pDev = p => p.slice(4, p.indexOf(':', 4));
  const pPath = p => p.slice(p.indexOf(':', 4) + 1);
  const pre = (d, p) => `@ph:${d}:${p}`;
  let phones = [], backup = new Map(), bkRules = [];

  // Befehl am Gerät, am PC/Server (ohne Präfix; Antworten bekommen es wieder) bzw. am Netzlaufwerk
  async function fm(cmd, args, remote) {
    const first = args?.path ?? args?.paths?.[0] ?? args?.dest;
    if (isP(first)) {
      const d = pDev(first), a = {};
      for (const [k, v] of Object.entries(args || {})) a[k] = Array.isArray(v) ? v.map(x => isP(x) ? pPath(x) : x) : (k === 'path' || k === 'dest') && isP(v) ? pPath(v) : v;
      const r = await Api.invoke('phone_fm', { device: d, cmd, args: a });
      if (cmd === 'list') return r.map(i => ({ ...i, path: pre(d, i.path), asset: null }));
      if (cmd === 'mkdir' || cmd === 'rename') return pre(d, r);
      if (r && Array.isArray(r.paths)) return { ...r, paths: r.paths.map(x => pre(d, x)) };
      return r;
    }
    if (isN(args?.path)) {
      if (cmd === 'list') return (await Api.invoke('net_list_dir', { path: args.path })).entries.map(i => ({ ...i, asset: null }));
      if (cmd === 'mkdir') return Api.invoke('net_mkdir', args);
      if (cmd === 'rename') return Api.invoke('net_rename', args);
    }
    if (!remote) return Api.invoke('fm_' + cmd, args);
    const a = {};
    for (const [k, v] of Object.entries(args || {})) a[k] = Array.isArray(v) ? v.map(un) : (k === 'path' || k === 'dest') ? un(v) : v;
    const r = await Api.invoke('remote_fm', { cmd, args: a });
    if (cmd === 'list') return r.map(i => ({ ...i, path: re(i.path), asset: null }));
    if (cmd === 'mkdir' || cmd === 'rename') return re(r);
    if (r && Array.isArray(r.paths)) return { ...r, paths: r.paths.map(re) };
    return r;
  }

  const sep = p => (p.includes('\\') && !p.includes('/')) ? '\\' : '/';
  const join = (dir, name) => dir.replace(/[\\/]+$/, '') + sep(dir) + name;
  const parent = p => p.replace(/[\\/]+$/, '').replace(/[\\/][^\\/]*$/, '') || p;
  const base = p => p.replace(/[\\/]+$/, '').split(/[\\/]/).pop();
  const norm = p => p.replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();
  const placeOf = p => places.filter(x => norm(p) === norm(x.path) || norm(p).startsWith(norm(x.path) + '/')).sort((a, b) => b.path.length - a.path.length)[0];
  const canWrite = () => (placeOf(cur || '')?.level ?? 0) >= 2;
  const isPlaceRoot = p => { const pl = placeOf(p); return pl && norm(pl.path) === norm(p); };
  const upOf = p => (p == null || isPlaceRoot(p)) ? null : parent(p);

  const CAT_IC = { dir: 'i-folders', image: 'i-photos', video: 'i-play', doc: 'i-docs', audio: 'i-file', archive: 'i-file', apk: 'i-phone', other: 'i-file' };
  // als T('…') geschrieben, damit i18n-check die Texte findet
  const KIND = { share: () => T('Freigabe'), root: () => T('Bibliotheksordner'), target: () => T('Sicherungsordner'), net: () => T('Netzlaufwerk'), device: () => T('interner Speicher') };
  const ext = n => (n.match(/\.([^.]{1,8})$/)?.[1] || '').toUpperCase();
  const kindOf = it => it.dir ? T('Dateiordner') : ({ image: T('Bild'), video: T('Video'), doc: T('Dokument'), audio: T('Audio'), archive: T('Archiv'), apk: T('App-Paket') })[it.cat]
    || (ext(it.name) ? T('{0}-Datei', ext(it.name)) : T('Datei'));
  // Vorschaubilder überall (0.4): eingelesene aus der Bibliothek, sonst je Datei – woanders liegende (Netzlaufwerk,
  // PC/Server, Handy) über rthumb (Netzlaufwerk: nur der Dateianfang; Videos dort nie, das bräuchte die ganze Datei)
  const isPdf = it => /\.pdf$/i.test(it.name);
  const far = p => isR(p) || isN(p) || isP(p);
  // Versionsabgleich (M08): Geräte mit älterer Unforget-Version (PC als Ort: 'pc'; Handy als Ort: seine Kennung).
  // Dort keine Vorschaubilder und keine Textdateien anfordern – Symbole bzw. „Öffnen mit“, ohne Fehler.
  let oldPeers = new Set();
  const warnedOld = new Set();
  const peerDev = p => isP(p) ? pDev(p) : isR(p) ? 'pc' : null;
  const oldPeer = p => { const d = peerDev(p); return !!d && oldPeers.has(d); };
  const thumbable = it => !it.dir && !oldPeer(it.path) && (it.asset || it.cat === 'image' || (it.cat === 'video' && !isN(it.path)) || isPdf(it));
  // hier liegende Dateien immer über den Pfad (fthumb nimmt das Bild der Bibliothek, wenn es eins gibt, sonst rechnet es):
  // über die Foto-Kennung gab es 404, wenn das Foto gelöscht/ersetzt war oder sein Vorschaubild noch fehlte (A07)
  // Word/Excel & Co. haben nur als eingelesenes Dokument ein Seitenbild – das über die Kennung
  const thumbSrc = it => far(it.path) ? Api.rthumb(it.path, it.size, it.mtime)
    : it.asset && !(it.cat === 'image' || it.cat === 'video' || isPdf(it)) ? Api.thumb(it.asset) : Api.fthumb(it.path, it.mtime);
  // in Unforget ansehen (Betrachter): Fotos, Videos, PDF – Reihenfolge wie Rust (cmd/ext.rs kind_of)
  const viewKind = it => {
    if (it.dir) return null;
    const e = (it.name.match(/\.([^.]+)$/)?.[1] || '').toLowerCase();
    if (e === 'pdf') return 'pdf';
    if (/^(jpe?g|png|gif|webp|bmp|heic|heif|avif|tiff?|dng)$/.test(e)) return 'image';
    if (/^(mp4|m4v|mov|3gp|webm|mkv)$/.test(e)) return 'video';
    // Nachtrag C: reiner Text bis 5 MB (größer: „Öffnen mit …“)
    if (/^(txt|log|csv|md)$/.test(e) && (it.size || 0) <= 5 * 1024 * 1024) return oldPeer(it.path) ? null : 'text';
    // 1.4: Word, Excel, PowerPoint, OpenDocument, RTF ansehen – docview.js liest die Datei selbst (wie bei Bildern)
    if (DocView.isDoc(it.name)) return 'office';
    return null;
  };

  // ---------- Vorschaubilder laden: sichtbare zuerst, von oben; höchstens ein paar gleichzeitig (woanders liegende 3–4,
  // hier 6); Weggescrolltes wartet bzw. wird abgebrochen; nichts, solange „Dateien“ nicht zu sehen ist ----------
  const TQ = (() => {
    const wait = new Map(), run = new Map();
    let pend = false;
    // Handy als Speicherort rechnet je Bild in einem eigenen Faden: dort 4
    const limit = () => isP(cur || '') ? 4 : far(cur || '') ? 3 : 6;
    const box = () => $('#fmBody');
    // Rang: sichtbar = nach Lage (oben zuerst, dann links); knapp außerhalb danach
    function rank(img, br) {
      if (!img.isConnected) return Infinity;
      const r = img.getBoundingClientRect();
      const vis = r.bottom > br.top && r.top < br.bottom;
      return (vis ? 0 : 1e7 + Math.abs(r.top - br.top)) + r.top * 10 + r.left / 100;
    }
    function pump() {
      pend = false;
      const b = box();
      if (App.view !== 'files' || document.hidden || !b) return;
      // laufende, die nicht mehr im Bild sind: abbrechen, kommen zurück in die Warteschlange
      for (const [img, src] of run) if (!img.isConnected) { run.delete(img); img.removeAttribute('src'); wait.set(img, src); }
      if (wait.size > 3000) for (const img of wait.keys()) if (!img.isConnected) wait.delete(img);
      const br = b.getBoundingClientRect();
      while (run.size < limit() && wait.size) {
        let best = null, bk = Infinity;
        for (const img of wait.keys()) { const k = rank(img, br); if (k < bk) { bk = k; best = img; } }
        if (!best) break;
        const src = wait.get(best);
        wait.delete(best);
        run.set(best, src);
        const done = ok => {
          if (run.get(best) !== src) return;
          run.delete(best);
          if (!ok) best.dispatchEvent(new Event('fail'));
          kick();
        };
        best.onload = () => done(true);
        best.onerror = () => done(false);
        best.src = src;
      }
    }
    function kick() { if (!pend) { pend = true; setTimeout(pump, 0); } }
    function add(img, src) { wait.set(img, src); kick(); }
    function clear() { for (const img of run.keys()) img.removeAttribute('src'); run.clear(); wait.clear(); }
    return { add, kick, clear, busy: () => ({ wait: wait.size, run: run.size }) };
  })();

  function fail(e) { Ask.alert(T(String(e))); }
  function report(o, okText) {
    if (o.failed?.length) Ask.alert(h('div', {}, h('b', {}, T('Nicht alles hat geklappt:')), h('ul', {}, o.failed.slice(0, 12).map(f => h('li', {}, I18n.msg(f))))));
    else if (okText) Files.toast(okText);
  }

  // ---------- Speicherbalken (auch für „Handys“) ----------
  // Anteile in fester Reihenfolge und Farbe; Rest des belegten Platzes = Apps/System bzw. andere Ordner
  const PARTS = [['photos', 'var(--u-photo)'], ['videos', 'var(--u-video)'], ['whatsapp', 'var(--u-wa)'], ['downloads', 'var(--u-dl)'], ['docs', 'var(--u-doc)'], ['other', 'var(--u-other)']];
  const partLabel = k => ({ photos: T('Fotos'), videos: T('Videos'), whatsapp: T('WhatsApp'), downloads: T('Downloads'), docs: T('Dokumente'), other: T('Sonstiges'), rest: T('Apps und System'), restPc: T('Anderes auf dem Laufwerk') })[k];
  /// u = { total, free, photos … } (Aufteilung darf fehlen: dann nur belegt/frei); rest = Beschriftung des Rests
  function usageBar(u, { rest = 'rest', legend = true, busy = false } = {}) {
    if (!u || !u.total) return null;
    const used = u.total - (u.free ?? 0);
    const parts = PARTS.map(([k, c]) => [k, c, u[k] || 0]).filter(x => x[2] > 0);
    const known = parts.reduce((a, x) => a + x[2], 0);
    const other = Math.max(0, used - known);
    const pc = v => Math.max(0, Math.min(100, v / u.total * 100));
    // kleine Anteile mindestens 3 px breit, sonst sieht man ihre Farbe nicht (Ordner auf großem Laufwerk)
    const segs = parts.map(([k, c, v]) => h('i', { style: `width:${pc(v)}%;min-width:3px;background:${c}`, title: `${partLabel(k)}: ${Util.fmtBytes(v)}` }));
    segs.push(h('i', { style: `width:${pc(known ? other : used)}%;background:var(--u-rest)`, title: `${partLabel(known ? rest : 'rest')}: ${Util.fmtBytes(known ? other : used)}` }));
    const free = T('{0} frei von {1}', Util.fmtBytes(u.free ?? 0), Util.fmtBytes(u.total));
    return h('div', { class: 'ubar' },
      h('div', { class: 'ubar-line', role: 'img', 'aria-label': free }, ...segs),
      h('div', { class: 'ubar-free hint' }, free, busy ? ' · ' + T('wird berechnet …') : ''),
      legend && parts.length ? h('div', { class: 'ubar-leg' }, parts.map(([k, c, v]) => h('span', {}, h('i', { style: `background:${c}` }), h('span', { class: 'lbl' }, partLabel(k)), h('b', {}, Util.fmtBytes(v)))),
        other > 0 ? h('span', { class: 'rest' }, h('i', { style: 'background:var(--u-rest)' }), h('span', { class: 'lbl' }, partLabel(rest)), h('b', {}, Util.fmtBytes(other))) : '') : '');
  }
  const usage = new Map();
  let usageTimer = null;
  async function loadUsage() {
    clearTimeout(usageTimer);
    let busy = false;
    for (const pl of places.filter(p => !p.remote && p.kind !== 'net')) {
      try {
        const r = await Api.invoke('fm_usage', { path: pl.path });
        if (r.usage) usage.set(pl.path, { ...r.usage, total: pl.total ?? r.usage.total, free: pl.free ?? r.usage.free });
        if (r.busy) busy = true;
      } catch { /* ohne Aufteilung */ }
    }
    if (cur == null) paint();
    // im Hintergrund berechnet: nachfragen, solange es dauert
    if (busy && App.view === 'files') usageTimer = setTimeout(loadUsage, 2500);
  }

  // ---------- Laden ----------
  let showSeq = 0;
  async function show() {
    // Speicherorte erst fertig sammeln, dann übernehmen – zwei gleichzeitige Aufrufe dürfen nichts doppelt anhängen
    const my = ++showSeq;
    let pls;
    try { pls = await Api.invoke('fm_places'); } catch (e) { pls = []; }
    if (phone()) {
      // der eigene PC/Server (nur wenn verbunden und erreichbar)
      try {
        const r = await Api.invoke('remote_fm', { cmd: 'places', args: {} });
        target = r.target;
        pls = pls.concat(r.places.map(p => ({ ...p, path: re(p.path), remote: true })));
      } catch (e) { target = target ?? null; remoteErr = String(e); }
      try { drives = await Api.invoke('net_list'); } catch (e) { drives = []; }
      pls = pls.concat(drives.map(d => ({ kind: 'net', name: d.name, path: `smb:${d.id}:/`, level: 2, net: d })));
      // ohne „Zugriff auf alle Dateien“ zeigt Android in fremden Ordnern nur, was Unforget selbst angelegt hat (M24)
      noAccess = !(await Api.invoke('files_access').catch(() => true));
      for (const pl of pls.filter(p => p.kind === 'net')) Api.invoke('net_list_dir', { path: pl.path }).then(r => {
        pl.total = r.total; pl.free = r.free; pl.off = false; if (cur == null) paint();
      }).catch(e => { pl.off = String(e); if (cur == null) paint(); });
    }
    // PC/Server: eigene gekoppelte Handys als Speicherorte (erreichbar, solange Unforget dort offen ist)
    if (explorer()) {
      try { phones = await Api.invoke('phone_places'); } catch { phones = []; }
      pls = pls.concat(phones.map(p => ({ kind: 'phone', name: p.name, path: pre(p.device, '/storage/emulated/0'), level: 2, dev: p.device, off: !p.online,
        storage: p.storage, total: p.storage?.total ?? null, free: p.storage?.free ?? null })));
    }
    const pv = await Api.invoke('peer_versions').catch(() => []);
    // 'pc' = der PC/Server, mit dem dieses Handy gerade abgleicht (nicht ein früher gekoppelter)
    oldPeers = new Set(pv.filter(x => x.state === 'older').flatMap(x => x.role === 'pc' && x.current ? [x.device, 'pc'] : [x.device]));
    if (my !== showSeq) return;
    places = pls;
    if (cur && !placeOf(cur)) cur = null;
    loadUsage();
    if (explorer()) Tree.reset();
    await load();
  }

  // Ordner laden: erste Seite sofort, Rest seitenweise; ein neuer Aufruf bricht den laufenden ab
  async function load(keepSel = false) {
    const my = ++loading;
    if (!keepSel) { sel.clear(); anchor = null; }
    // anderer Ordner: angefangene Vorschaubilder des alten nicht weiter holen
    if (!keepSel) TQ.clear();
    if (cur == null) { items = []; loadState = null; paint(); return; }
    items = []; loadState = { n: 0, total: null };
    paint();
    const at = cur;
    if (isP(at)) loadBackup(pDev(at));
    try {
      if (isR(at) || isN(at) || isP(at)) {
        const v = await fm('list', { path: at }, isR(at));
        if (my !== loading) return;
        items = v; loadState = null;
      } else {
        let off = 0, lim = 150;
        for (;;) {
          const r = await Api.invoke('fm_page', { path: at, offset: off, limit: lim });
          if (my !== loading) return;
          items = items.concat(r.items);
          off += r.items.length;
          loadState = { n: off, total: r.total };
          if (off >= r.total || !r.items.length) break;
          paint(true);
          lim = 1000;
          await new Promise(res => setTimeout(res, 0));
        }
        loadState = null;
      }
    } catch (e) {
      if (my !== loading) return;
      items = []; loadState = null;
      Files.toast(T(String(e)));
      cur = upOf(at);
      if (cur !== at) return load();
    }
    if (keepSel) sel = new Set([...sel].filter(p => items.some(i => i.path === p)));
    paint();
  }

  // Offene Liste still nachladen (M12): von außen angelegte, geänderte oder gelöschte Dateien erscheinen, ohne den Ordner
  // neu zu öffnen. Nur wenn „Dateien“ zu sehen ist und nichts darüber liegt; Auswahl und Scrollstand bleiben.
  let quietTick = 0;
  async function refreshQuiet() {
    const at = cur;
    quietTick++;
    if (at == null || loadState || document.hidden || App.view !== 'files') return;
    if (far(at) && quietTick % 3) return;
    if (document.querySelector('.ask-back, .ctxmenu') || (document.getElementById('extView') && !document.getElementById('extView').hidden)) return;
    let v;
    try {
      if (far(at)) v = await fm('list', { path: at }, isR(at));
      else {
        const r = await Api.invoke('fm_page', { path: at, offset: 0, limit: 5000 });
        if (r.total > r.items.length) return;
        v = r.items;
      }
    } catch { return; }
    if (at !== cur || loadState) return;
    const sig = a => a.map(i => `${i.path}|${i.size}|${i.mtime}`).sort().join('\n');
    if (sig(v) === sig(items)) return;
    items = v;
    sel = new Set([...sel].filter(p => items.some(i => i.path === p)));
    paint();
  }

  // Handy als Speicherort: Sicherungsstand je Ordner (wie OneDrive: ✓ laufend, ↻ läuft, 1× einmal)
  async function loadBackup(d) {
    try {
      const v = await Api.invoke('folders_view', { device: d });
      const m = new Map();
      for (const r of v.rules || []) if (r.on && !r.conflict) m.set(r.phone.toLowerCase(), r.progress?.state === 'running' || r.progress?.pending ? 'run' : 'on');
      for (const j of v.jobs || []) if (j.dir === 'up' && !j.cancelled && !['done', 'cancelled', 'error', 'nospace'].includes(j.progress?.state)) m.set(j.src.toLowerCase(), j.progress?.state === 'running' ? 'run' : 'once');
      backup = m; bkRules = v.rules || [];
      cellCache.clear();
      if (isP(cur)) paint(true);
    } catch { /* ohne Symbole */ }
  }
  async function setBackup(it, m) {
    const d = pDev(it.path), phone = pPath(it.path), r = bkRules.find(x => x.phone.toLowerCase() === phone.toLowerCase());
    try {
      if (m === 'rule') await Api.invoke('rule_save', r ? { device: d, uid: r.uid, phone: r.phone, pc: r.pc, name: r.name, on: true } : { device: d, uid: null, phone, pc: null, name: it.name, on: true });
      else {
        // aus bzw. einmal: Regel aus (bzw. als Ausnahme anlegen – Ziel bleibt gemerkt)
        if (r?.on) await Api.invoke('rule_save', { device: d, uid: r.uid, phone: r.phone, pc: r.pc, name: r.name, on: false });
        if (!r) await Api.invoke('rule_save', { device: d, uid: null, phone, pc: null, name: it.name, on: false });
        if (m === 'once') {
          const v = await Api.invoke('folders_view', { device: d });
          const dst = (v.rules || []).find(q => q.phone.toLowerCase() === phone.toLowerCase())?.pc;
          if (dst) await Api.invoke('job_add', { device: d, dir: 'up', src: phone, dst, name: it.name });
        }
      }
      Files.toast(m === 'rule' ? T('„{0}“ wird laufend gesichert.', it.name) : m === 'once' ? T('„{0}“ wird einmal übertragen.', it.name) : T('„{0}“ wird nicht gesichert.', it.name));
    } catch (e) { fail(e); }
    loadBackup(d);
  }

  // Navigation wie im Explorer: Verlauf vor/zurück, hoch
  function go(path, { hist = true } = {}) {
    // derselbe Ordner noch einmal: neu laden (von außen Angelegtes erscheint, M12)
    if (path === cur) { if (cur != null) load(true); return; }
    // Gegenseite mit älterer Version: einmal je Gerät sagen, warum Vorschaubilder fehlen (M08)
    const od = peerDev(path);
    if (od && oldPeers.has(od) && !warnedOld.has(od)) {
      warnedOld.add(od);
      Files.toast(T('Dort läuft eine ältere Unforget-Version – bitte aktualisieren. Bis dahin ohne Vorschaubilder und Textdateien.'));
    }
    if (hist) { back.push(cur); if (back.length > 100) back.shift(); fwd.length = 0; }
    cur = path; filter = ''; const s = $('#fmSearch'); if (s) s.value = '';
    $('#fmBody').scrollTop = 0;
    load();
    if (explorer()) Tree.reveal(cur);
  }
  function goBack() { if (!back.length) return false; fwd.push(cur); cur = back.pop(); load(); if (explorer()) Tree.reveal(cur); return true; }
  function goFwd() { if (!fwd.length) return false; back.push(cur); cur = fwd.pop(); load(); if (explorer()) Tree.reveal(cur); return true; }
  function goUp() { if (cur == null) return false; go(upOf(cur)); return true; }

  // ---------- Zeichnen ----------
  function crumbs() {
    const box = $('#fmPath');
    const parts = [h('button', { class: 'crumb', onclick: () => go(null), 'data-drop': '' }, compact() ? T('Dateien') : T('Speicherorte'))];
    if (cur) {
      const pl = placeOf(cur);
      if (pl) {
        parts.push(h('span', { class: 'sep' }, '›'), h('button', { class: 'crumb', onclick: () => go(pl.path), 'data-drop': pl.path }, placeName(pl)));
        const rest = cur.slice(pl.path.replace(/[\\/]+$/, '').length).split(/[\\/]/).filter(Boolean);
        let p = pl.path;
        for (const r of rest) {
          p = join(p, r);
          const at = p;
          parts.push(h('span', { class: 'sep' }, '›'), h('button', { class: 'crumb', onclick: () => go(at), 'data-drop': at }, r));
        }
      }
    }
    box.replaceChildren(...parts);
    // Handy: Pfadleiste waagrecht scrollen, das Ende (aktueller Ordner) sichtbar
    if (compact()) box.scrollLeft = box.scrollWidth;
    const nb = $('#fmBack'), nf = $('#fmFwd'), nu = $('#fmUpDir');
    if (nb) { nb.disabled = !back.length; nf.disabled = !fwd.length; nu.disabled = cur == null; }
  }
  const placeName = pl => pl.kind === 'device' ? T('Dieses Handy') : pl.remote && target && phone() ? pl.name : pl.name;
  const placeIcon = pl => pl.kind === 'device' || pl.kind === 'phone' ? 'i-phone' : pl.kind === 'share' || pl.kind === 'net' ? 'i-disk' : pl.kind === 'target' ? 'i-backup' : 'i-folders';

  // Handy: Abkürzungen wie bei Google Files (nur mit „Zugriff auf alle Dateien“)
  const DEV = '/storage/emulated/0';
  const CATS = [['i-docs', 'Dokumente', null], ['i-download', 'Downloads', 'Download'], ['i-camera', 'Kamera', 'DCIM/Camera'], ['i-photos', 'Bilder', 'Pictures'], ['i-play', 'Videos', 'Movies'], ['i-music', 'Musik', 'Music']];
  const catLabel = k => ({ Dokumente: T('Dokumente'), Downloads: T('Downloads'), Kamera: T('Kamera'), Bilder: T('Bilder'), Videos: T('Videos'), Musik: T('Musik') })[k];
  // Kategorien kompakt wie Google Files: Symbol links, Text rechts, zwei Spalten
  function cats() {
    if (!phone() || !places.some(p => p.kind === 'device')) return null;
    return h('div', { class: 'fm-cats' }, CATS.map(([ic, k, rel]) => h('button', { class: 'fm-cat', onclick: () => rel ? openCat(DEV + '/' + rel, k) : App.show('docs') }, Util.icon(ic), h('span', { class: 'ell' }, catLabel(k)))));
  }
  // Kategorie öffnen: Downloads nach Datum (neueste zuerst); Zurück führt wieder zur Startseite (D1, B3)
  function openCat(path, k) {
    catSort = k === 'Downloads' ? { key: 'mtime', dir: -1 } : null;
    catRoot = path;
    go(path);
  }
  // Speicherort als Karte: Symbol, Name, Art; dünner Balken in voller Breite, Legende zweispaltig darunter,
  // „Platz schaffen“ in eigener Zeile darunter. noBar = Balken steht schon über der Gruppe (Laufwerk, 1.2 P12)
  function placeRow(pl, { noBar = false } = {}) {
    const u = usage.get(pl.path) || pl.storage || (pl.total != null ? { total: pl.total, free: pl.free } : null);
    const sub = pl.kind === 'net' ? `${pl.net.host} · ${pl.net.share}` : pl.kind === 'phone' ? (pl.off ? T('nicht verbunden – Unforget am Handy öffnen') : T('Handy · verbunden')) : (KIND[pl.kind]?.() || '');
    const big = pl.kind === 'device' || pl.kind === 'phone';
    const space = (pl.kind === 'device' && phone() && target) || pl.kind === 'phone'
      ? h('div', { class: 'fm-pact' }, h('button', { class: 'txt sp-btn', onclick: () => Space.open({ device: pl.kind === 'phone' ? pl.dev : null, name: pl.kind === 'phone' ? pl.name : '' }) }, Util.icon('i-trash', 'ic sm'), h('span', {}, T('Platz schaffen …')))) : '';
    return h('div', { class: 'fm-prow' + (pl.off ? ' off' : '') },
      h('div', { class: 'fm-ptop' },
        h('button', { class: 'fm-place', onclick: () => pl.off ? Files.toast(T('Das Handy ist gerade nicht verbunden – Unforget dort öffnen, dann erscheinen seine Dateien.')) : go(pl.path), ...(pl.off ? {} : { 'data-drop': pl.path }) },
          h('span', { class: 'fm-pic' }, Util.icon(placeIcon(pl))),
          h('span', { class: 'fm-ptxt' },
            h('b', { class: 'ell' }, placeName(pl)),
            // Handy nicht verbunden: der Hinweis darf umbrechen (360 px schnitt ihn ab)
            h('span', { class: pl.off && pl.kind === 'phone' ? 'hint' : 'hint ell' }, sub, pl.level < 2 ? ' · ' + T('nur lesen') : '', pl.off && pl.kind !== 'phone' ? ' · ' + T('nicht erreichbar') : ''))),
        pl.kind === 'net' ? Util.moreBtn(() => [
          { ic: 'i-pen', label: T('Bearbeiten …'), fn: () => netForm(pl.net) },
          { ic: 'i-trash', label: T('Entfernen'), danger: true, fn: () => netRemove(pl.net) },
        ], T('Netzlaufwerk {0}', pl.name)) : ''),
      noBar ? '' : usageBar(u, { rest: big ? 'rest' : 'restPc', legend: big && !!(usage.get(pl.path) || pl.storage) }),
      space);
  }
  // Freigaben/Ordner nach Laufwerk (gleicher Gesamt- und freier Platz) gruppiert: der Balken steht einmal als
  // eigene Zeile über den Karten, nicht in der ersten Karte (1.2 P12 – sah aus wie der Platz dieser Freigabe).
  // Handys und Netzlaufwerke behalten ihren Balken in der Karte.
  const ownBar = pl => pl.kind === 'device' || pl.kind === 'phone' || pl.kind === 'net';
  const placeRows = list => {
    const groups = new Map(), out = [];
    for (const pl of list) {
      if (ownBar(pl)) { out.push(pl); continue; }
      const u = usage.get(pl.path) || pl.storage || pl;
      const key = u?.total ? `${u.total}|${u.free}` : '';
      if (!groups.has(key)) { const g = { key, u: key ? { total: u.total, free: u.free } : null, list: [] }; groups.set(key, g); out.push(g); }
      groups.get(key).list.push(pl);
    }
    const drives = [...groups.values()].filter(g => g.key).length;
    let n = 0;
    return out.flatMap(x => {
      if (!x.list) return [placeRow(x)];
      const rows = x.list.map(pl => placeRow(pl, { noBar: true }));
      if (!x.key) return rows;
      n++;
      const label = drives > 1 ? T('Laufwerk {0}', n) : T('Speicher');
      return [h('div', { class: 'fm-drive' }, h('b', {}, label), usageBar(x.u, { rest: 'restPc', legend: false })), ...rows];
    });
  };
  function paintPlaces(body) {
    $('#fmCount').textContent = '';
    const local = places.filter(p => !p.remote && p.kind !== 'net'), remote = places.filter(p => p.remote), net = places.filter(p => p.kind === 'net');
    if (!places.length && !phone()) {
      body.replaceChildren(h('div', { class: 'empty' }, h('p', {}, Api.server ? T('Noch keine Freigabe für dich. Der Verwalter legt Freigaben unter „Freigaben“ an.') : T('Noch kein Ordner. Unter Fotos → Alle Ordner → Ordner hinzufügen.'))), mapRow() ? h('div', { class: 'fm-places pad' }, mapRow()) : '');
      return;
    }
    if (!phone()) { body.replaceChildren(h('div', { class: 'fm-places pad' }, placeRows(places), mapRow())); return; }
    const noDev = !local.some(p => p.kind === 'device');
    body.replaceChildren(h('div', { class: 'pad fm-home' }, cats() || '',
      h('h3', { class: 'fm-sub' }, T('Speichergeräte')),
      h('div', { class: 'fm-places' }, placeRows(local)),
      noDev ? h('div', { class: 'card warnc fm-note' }, h('div', { class: 'grow' }, T('Für den Speicher des Handys braucht Unforget „Zugriff auf alle Dateien“.')),
        h('button', { onclick: () => Api.invoke('files_access_request').then(show).catch(fail) }, T('Erlauben …'))) : '',
      h('h3', { class: 'fm-sub' }, target || T('PC oder Server')),
      remote.length ? h('div', { class: 'fm-places' }, placeRows(remote))
        : h('div', { class: 'hint fm-note' }, /älter|older/i.test(remoteErr) ? I18n.msg(remoteErr.replace(/^Error:\s*/, ''))
          : target === null && /verbunden/i.test(remoteErr) ? T('Noch nicht verbunden – unter „Sichern“ mit dem PC oder Server verbinden.') : T('Gerade nicht erreichbar (gleiches WLAN?).')),
      h('h3', { class: 'fm-sub' }, T('Netzlaufwerke')),
      h('div', { class: 'fm-places' }, ...placeRows(net),
        // „Netzlaufwerk hinzufügen“ als Zeile im Stil der Speicherort-Karten, Hinweis in voller Breite (A)
        h('div', { class: 'fm-prow' }, h('div', { class: 'fm-ptop' },
          h('button', { id: 'fmNetAdd', class: 'fm-place', onclick: () => netForm() }, h('span', { class: 'fm-pic' }, Util.icon('i-plus')),
            h('span', { class: 'fm-ptxt' }, h('b', {}, T('Netzlaufwerk hinzufügen …'))))),
          net.length ? '' : h('div', { class: 'hint fm-pnote' }, T('Freigabe eines anderen Geräts (SMB), z. B. NAS oder Windows-PC. Nur von Hand – gesichert wird weiter auf deinen PC oder Server.'))))));
  }

  // 1.2.4: „Netzlaufwerke einrichten …“ (Bereiche des eigenen Servers als Laufwerke im Explorer, winmap.rs) auch hier.
  // Windows-App (Dieses Gerät): direkt der Dialog in server.js. Server-Seite in der Windows-App (Mein Server, ohne
  // App-Rechte; __ufWinApp setzt lib.rs): Scheinadresse, die nur die App abfängt und dann ihren eigenen Dialog öffnet.
  // Browser und Handy: kein Knopf.
  const MAP_URL = 'https://unforget-app.invalid/netzlaufwerke';
  function mapRow() {
    const local = !Api.server && typeof ServerUI !== 'undefined' && ServerUI.winOk();
    const inApp = Api.server && window.__ufWinApp === 1;
    if (!local && !inApp) return '';
    return h('div', { class: 'fm-prow' }, h('div', { class: 'fm-ptop' },
      h('button', { id: 'fmWinMap', class: 'fm-place', onclick: () => local ? ServerUI.drives() : location.assign(MAP_URL) }, h('span', { class: 'fm-pic' }, Util.icon('i-disk')),
        h('span', { class: 'fm-ptxt' }, h('b', {}, T('Netzlaufwerke einrichten …')),
          h('span', { class: 'hint' }, T('Bereiche des Servers als Laufwerke im Explorer'))))));
  }

  // ---------- Netzlaufwerke: hinzufügen, ändern, entfernen ----------
  function netForm(d = null) {
    return new Promise(resolve => {
      const f = (label, key, attrs = {}) => {
        const inp = h('input', { type: 'text', value: d?.[key] ?? '', autocomplete: 'off', autocapitalize: 'off', spellcheck: 'false', ...attrs });
        return [h('label', {}, h('span', {}, label), inp), inp];
      };
      const [lHost, host] = f(T('Server (Name oder IP-Adresse)'), 'host', { placeholder: '192.168.1.10' });
      const [lShare, share] = f(T('Freigabe'), 'share', { placeholder: T('z. B. Fotos') });
      const [lUser, user] = f(T('Benutzername'), 'user');
      const [lPass, pass] = f(T('Passwort'), 'pass', { type: 'password', value: '', placeholder: d ? T('unverändert lassen') : '' });
      const [lName, name] = f(T('Name in Unforget (frei wählbar)'), 'name');
      const msg = h('div', { class: 'nd-err', role: 'alert' });
      const ok = h('button', { class: 'primary' }, d ? T('Speichern') : T('Verbinden'));
      const done = v => { back_.remove(); resolve(v); };
      ok.onclick = async () => {
        msg.textContent = '';
        ok.disabled = true; ok.textContent = T('Verbinde …');
        try {
          const r = await Api.invoke('net_add', { id: d?.id ?? null, host: host.value, share: share.value, user: user.value, pass: pass.value || (d ? null : ''), name: name.value });
          done(r);
          Files.toast(T('„{0}“ verbunden.', r.name));
          await show();
        } catch (e) {
          msg.textContent = I18n.msg(String(e).replace(/^Error:\s*/, ''));
          ok.disabled = false; ok.textContent = d ? T('Speichern') : T('Verbinden');
        }
      };
      // Suche im Netz (SMB-Geräte im eigenen WLAN): Treffer füllen den Server ein
      const found = h('div', { class: 'nd-found' });
      const scan = h('button', { class: 'txt', onclick: async () => {
        scan.disabled = true; found.replaceChildren(h('span', { class: 'hint' }, T('Sucht im Netz …')));
        try {
          const list = await Api.invoke('net_discover');
          found.replaceChildren(...(list.length ? list.map(x => h('button', { class: 'chip', onclick: () => { host.value = x.host; if (!name.value) name.value = x.name || ''; share.focus(); } }, Util.icon('i-disk', 'ic sm'), ' ', x.name ? `${x.name} (${x.host})` : x.host))
            : [h('span', { class: 'hint' }, T('Nichts gefunden – Adresse von Hand eintragen.'))]));
        } catch (e) { found.replaceChildren(h('span', { class: 'hint' }, I18n.msg(String(e)))); }
        scan.disabled = false;
      } }, Util.icon('i-search', 'ic sm'), ' ', T('Im Netz suchen'));
      const back_ = h('div', { class: 'ask-back', onmousedown: e => { if (e.target === back_) done(null); } },
        h('div', { class: 'ask nd-form' }, h('div', { class: 'ask-text' }, h('b', {}, d ? T('Netzlaufwerk ändern') : T('Netzlaufwerk hinzufügen'))),
          h('p', { class: 'hint' }, T('Nur SMB 2 und 3. Das Passwort bleibt verschlüsselt auf diesem Handy.')),
          d ? '' : h('div', { class: 'nd-scan' }, scan, found),
          lHost, lShare, lUser, lPass, lName, msg,
          h('div', { class: 'ask-btns' }, h('button', { onclick: () => done(null) }, T('Abbrechen')), ok)));
      back_.addEventListener('keydown', e => { e.stopPropagation(); if (e.key === 'Escape') done(null); if (e.key === 'Enter' && !ok.disabled) ok.click(); });
      document.body.append(back_);
      Ask.modal(back_);
      host.focus();
    });
  }
  async function netRemove(d) {
    if (!await Ask.confirm(T('„{0}“ aus Unforget entfernen? Die Dateien auf dem Laufwerk bleiben, wie sie sind.', d.name), { ok: T('Entfernen') })) return;
    try { await Api.invoke('net_remove', { id: d.id }); await show(); } catch (e) { fail(e); }
  }

  // ---------- Liste: sortieren, filtern, virtualisiert zeichnen ----------
  function sortView() {
    const f = filter.trim().toLowerCase();
    const s = sortBy();
    const cmp = {
      name: (a, b) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: 'base' }),
      mtime: (a, b) => (a.mtime || 0) - (b.mtime || 0),
      size: (a, b) => (a.size || 0) - (b.size || 0),
      cat: (a, b) => kindOf(a).localeCompare(kindOf(b)) || a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: 'base' }),
    }[s.key] || ((a, b) => 0);
    const vis = showHidden() ? items : items.filter(i => !i.name.startsWith('.'));
    view = (f ? vis.filter(i => i.name.toLowerCase().includes(f)) : vis.slice())
      .sort((a, b) => (b.dir - a.dir) || cmp(a, b) * s.dir || a.name.localeCompare(b.name));
  }
  function setSort(key) {
    const s = sortBy();
    catSort = null;
    Util.pref.set('fmSort', { key, dir: s.key === key ? -s.dir : (key === 'name' || key === 'cat' ? 1 : -1) });
    paint();
  }

  // Maße: Liste = feste Zeilenhöhe; Raster = Spalten nach Breite
  function geom(body) {
    const w = Math.max(200, body.clientWidth - 16);
    if (mode() === 'grid') {
      const min = compact() ? 104 : 128;
      const cols = Math.max(compact() ? 3 : 2, Math.floor(w / min));
      const tw = Math.floor(w / cols);
      return { grid: true, cols, tw, rowH: tw + (compact() ? 40 : 44) };
    }
    return { grid: false, cols: 1, tw: w, rowH: compact() ? 64 : 34 };
  }

  let vbox = null, vwin = null, rafPend = false;
  function paintList(body, f) {
    if (!vbox || !body.contains(vbox)) {
      vwin = h('div', { class: 'fm-vwin' });
      vbox = h('div', { class: 'fm-vbox', role: 'listbox', 'aria-multiselectable': 'true' }, vwin);
      body.replaceChildren(vbox);
    }
    vbox.className = 'fm-vbox m-' + mode();
    vbox.setAttribute('aria-label', base(cur));
    const g = geom(body);
    const rows = Math.ceil(view.length / g.cols);
    // Handy: unten Platz, damit der runde Knopf die letzte Zeile nicht verdeckt (D4)
    vbox.style.height = (rows * g.rowH + (compact() ? 96 : 16)) + 'px';
    const st = body.scrollTop, vh = body.clientHeight || 600;
    const r0 = Math.max(0, Math.floor(st / g.rowH) - 6), r1 = Math.min(rows, Math.ceil((st + vh) / g.rowH) + 6);
    const els = [];
    for (let r = r0; r < r1; r++) for (let c = 0; c < g.cols; c++) {
      const i = r * g.cols + c;
      if (i >= view.length) break;
      const el = cell(view[i]);
      el.style.top = (r * g.rowH + 8) + 'px';
      el.style.height = g.rowH + 'px';
      if (g.grid) { el.style.left = (c * g.tw + 8) + 'px'; el.style.width = g.tw + 'px'; }
      els.push(el);
    }
    vwin.replaceChildren(...els);
    TQ.kick();
    if (!view.length && !loadState) { vbox = null; body.replaceChildren(emptyNote(f)); }
  }
  // Leerer Ordner. Am Handy ohne „Zugriff auf alle Dateien“ ist ein Ordner im Gerätespeicher oft gar nicht leer – dann
  // das sagen, mit Knopf zur Einstellung (wie bei „Dokumente“), statt „Dieser Ordner ist leer.“ (M24)
  function emptyNote(f) {
    if (!f && noAccess && phone() && cur && !far(cur))
      return h('div', { class: 'empty' }, h('div', { class: 'card warnc fm-note' }, h('div', { class: 'grow' },
        h('b', {}, T('Unforget sieht hier nur eigene Dateien')),
        h('p', { class: 'hint' }, T('Android zeigt Unforget ohne „Zugriff auf alle Dateien“ nur Fotos, Videos und Dateien, die Unforget selbst angelegt hat. Andere Dateien in diesem Ordner sind da, aber nicht sichtbar.'))),
        h('button', { class: 'primary', onclick: () => Api.invoke('files_access_request').catch(fail) }, T('Zugriff erlauben …'))));
    return h('div', { class: 'empty' }, h('p', {}, f ? T('Nichts gefunden.') : T('Dieser Ordner ist leer.')));
  }
  function onScroll() {
    if (rafPend || cur == null) return;
    rafPend = true;
    requestAnimationFrame(() => { rafPend = false; if (vbox) paintList($('#fmBody'), filter); });
  }

  // Zelle (Listenzeile oder Kachel); Bilder werden beim Zeichnen geladen – nur, was sichtbar ist
  const cellCache = new Map();
  function cell(it) {
    const on = sel.has(it.path);
    const key = it.path + '|' + (on ? 1 : 0) + '|' + mode() + '|' + (compact() ? 1 : 0);
    const old = cellCache.get(it.path);
    if (old && old.key === key && old.it === it) return old.el;
    const ic = h('span', { class: 'fm-ic' + (thumbable(it) ? ' th' : '') + ' c-' + it.cat });
    if (thumbable(it)) {
      // Symbol, bis das Bild da ist (bleibt, wenn es keins gibt)
      const sym = Util.icon(CAT_IC[it.cat] || 'i-file');
      const img = h('img', { class: 'fm-th', alt: '', decoding: 'async', hidden: true });
      img.addEventListener('load', () => { img.hidden = false; sym.remove(); });
      img.addEventListener('fail', () => img.remove());
      ic.append(sym, img);
      TQ.add(img, thumbSrc(it));
    } else ic.append(Util.icon(CAT_IC[it.cat] || 'i-file'));
    // Handy als Speicherort: Sicherungs-Symbol am Ordner
    const bk = it.dir && isP(it.path) ? backup.get(pPath(it.path).toLowerCase()) : null;
    if (bk) ic.append(h('span', { class: 'fm-bk bk-' + bk, title: { on: T('Wird laufend gesichert'), run: T('Sicherung läuft'), once: T('Wird einmal übertragen') }[bk] },
      bk === 'once' ? '1×' : Util.icon(bk === 'run' ? 'i-sync' : 'i-check')));
    const date = it.mtime ? Util.fmtDate(new Date(it.mtime)) : '';
    const meta = it.dir ? date : [Util.fmtBytes(it.size), date].filter(Boolean).join(' · ');
    const kids = compact() || mode() === 'grid'
      ? [ic, h('span', { class: 'fm-txt' }, h('span', { class: 'fm-name', title: it.name }, it.name), h('span', { class: 'fm-meta hint' }, meta)), on && compact() ? h('span', { class: 'fm-check' }, Util.icon('i-check')) : '']
      : [ic, h('span', { class: 'fm-name ell', title: it.name }, it.name), h('span', { class: 'fm-date hint' }, it.mtime ? Util.fmtDateTime?.(new Date(it.mtime)) || date : ''),
        h('span', { class: 'fm-kind hint ell' }, kindOf(it)), h('span', { class: 'fm-size hint' }, it.dir ? '' : Util.fmtBytes(it.size))];
    const el = h('div', {
      class: 'fm-item' + (on ? ' on' : '') + (it.dir ? ' dir' : ''), tabindex: '0', role: 'option', 'aria-selected': String(on),
      draggable: !compact() && canWrite() ? 'true' : 'false', 'data-path': it.path, ...(it.dir ? { 'data-drop': it.path } : {}),
      onclick: e => pick(it, e), ondblclick: () => open(it),
      // Handy: langes Drücken wählt aus (Mehrfachauswahl), danach wählt Antippen weitere
      oncontextmenu: e => {
        e.preventDefault();
        if (App.mobile) { sel.add(it.path); anchor = it.path; Util.buzz(15); paint(); return; }
        if (!sel.has(it.path)) { sel = new Set([it.path]); paint(); } actionsMenu(e);
      },
      ondragstart: e => { if (!sel.has(it.path)) { sel = new Set([it.path]); paint(); } e.dataTransfer.setData('text/x-uf-paths', JSON.stringify([...sel])); e.dataTransfer.effectAllowed = 'copyMove'; },
    }, ...kids);
    cellCache.set(it.path, { key, it, el });
    return el;
  }

  function paint(partial = false) {
    const body = $('#fmBody');
    if (!body) return;
    const v = $('#v-files');
    v.classList.toggle('fm-root', cur == null);
    v.classList.toggle('fm-selmode', compact() && sel.size > 0);
    crumbs();
    paintSelBar();
    const tb = $('#fmTools');
    if (explorer()) Tree.mark(cur);
    if (cur == null) {
      tb.hidden = true; $('#fmCols').hidden = true; $('#fmFab').hidden = true; $('#fmLoad').hidden = true;
      $('#fmSearch').hidden = compact(); vbox = null; cellCache.clear();
      paintPlaces(body);
      return;
    }
    $('#fmSearch').hidden = false;
    tb.hidden = false;
    if (!partial) cellCache.clear();
    sortView();
    const nd = items.filter(i => i.dir).length;
    $('#fmCount').textContent = sel.size ? T('{0} ausgewählt', sel.size) : loadState ? T('lädt …') : T('{0} Ordner, {1} Dateien', nd, items.length - nd);
    const ld = $('#fmLoad');
    ld.hidden = !loadState;
    if (loadState) ld.firstChild.style.width = loadState.total ? `${Math.round(loadState.n / loadState.total * 100)}%` : '15%';
    $('#fmNew').disabled = !canWrite();
    $('#fmNew').hidden = compact();
    $('#fmFab').hidden = !compact() || !canWrite() || sel.size > 0;
    $('#fmUp').hidden = !Api.server;
    $('#fmUp').disabled = !canWrite();
    $('#fmAct').disabled = !sel.size;
    $('#fmAct').hidden = compact();
    // Handy: Auswahl am Handy -> „Übertragen …“ gleich sichtbar (Ziel: Ordner am PC/Server)
    const snd = $('#fmSend');
    snd.hidden = !(phone() && sel.size && !isR(cur) && !isN(cur) && target);
    snd.querySelector('span').textContent = T('Auf {0} übertragen …', target || '');
    // Spaltenköpfe (PC, Liste)
    const cols = $('#fmCols');
    cols.hidden = compact() || mode() !== 'list';
    if (!cols.hidden) {
      const s = sortBy();
      cols.replaceChildren(h('span'), ...[['name', T('Name')], ['mtime', T('Änderungsdatum')], ['cat', T('Art')], ['size', T('Größe')]].map(([k, l]) =>
        h('button', { class: 'fm-col' + (s.key === k ? ' on' : '') + (k === 'size' ? ' r' : ''), onclick: () => setSort(k), 'aria-sort': s.key === k ? (s.dir > 0 ? 'ascending' : 'descending') : 'none' },
          l, s.key === k ? h('span', { class: 'fm-arrow' }, s.dir > 0 ? '▲' : '▼') : '')));
    }
    if (!items.length && loadState) { vbox = null; body.replaceChildren(h('div', { class: 'fm-loading' }, h('span', { class: 'spin' }), T('lädt …'))); return; }
    paintList(body, filter.trim());
  }

  // Handy: Auswahlleiste statt der Kopfzeile (wie Google Files): ✕ · Anzahl · Teilen · Löschen · ⋯
  function paintSelBar() {
    const bar = $('#fmSelBar');
    if (!bar) return;
    bar.hidden = !(compact() && sel.size);
    if (bar.hidden) return;
    const files = [...sel].filter(p => !items.find(i => i.path === p)?.dir);
    bar.replaceChildren(
      Util.ibtn('i-close', T('Auswahl aufheben'), () => { sel.clear(); paint(); }),
      h('b', { class: 'grow' }, T('{0} ausgewählt', sel.size)),
      Util.ibtn('i-checkall', T('Alle auswählen'), () => { sel = new Set(view.map(i => i.path)); paint(); }),
      Api.can.share && files.length && !isR(cur) ? Util.ibtn('i-share', T('Teilen …'), () => shareSel()) : '',
      canWrite() ? Util.ibtn('i-trash', isN(cur) ? T('Endgültig löschen …') : T('In den Papierkorb …'), () => toTrash()) : '',
      Util.ibtn('i-more', T('Weitere Aktionen'), e => actionsMenu({ currentTarget: e.currentTarget })));
  }
  function shareSel() {
    if (isN(cur)) { const it = items.find(i => i.path === [...sel][0]); if (it) { Files.toast(T('Wird geholt …')); Api.invoke('net_open', { path: it.path, share: true }).catch(fail); } return; }
    Api.invoke('fm_share', { paths: [...sel].filter(p => !items.find(i => i.path === p)?.dir), title: '' }).catch(fail);
  }

  // ---------- Ordnerbaum (PC, Server): links, beliebig tief, bleibt stehen ----------
  const Tree = (() => {
    const kids = new Map(), open = new Set();
    let box = null;
    const key = p => norm(p);
    async function children(p) {
      if (kids.has(key(p))) return kids.get(key(p));
      kids.set(key(p), null);
      try {
        const v = (await fm('list', { path: p }, isR(p))).filter(i => i.dir).sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: 'base' }));
        kids.set(key(p), v);
      } catch { kids.set(key(p), []); }
      return kids.get(key(p));
    }
    function node(p, name, icon, depth) {
      const k = key(p), isOpen = open.has(k), list = kids.get(k);
      const leaf = Array.isArray(list) && !list.length;
      const row = h('div', { class: 'tr-row' + (cur && key(cur) === k ? ' on' : ''), style: `padding-left:${6 + depth * 14}px`, 'data-drop': p, title: name },
        h('button', { class: 'tr-tw' + (leaf ? ' leaf' : ''), 'aria-label': isOpen ? T('Zuklappen') : T('Aufklappen'), onclick: e => { e.stopPropagation(); toggle(p); } }, leaf ? '' : Util.icon(isOpen ? 'i-down' : 'i-fwd', 'ic sm')),
        // ganzer Name als Tooltip – im schmalen Baum oft nur zum Teil zu sehen (A10)
        h('button', { class: 'tr-name', title: name, onclick: () => go(p) }, Util.icon(icon, 'ic sm'), h('span', { class: 'ell' }, name)));
      const out = [row];
      if (isOpen && Array.isArray(list)) for (const d of list) out.push(...node(d.path, d.name, 'i-folders', depth + 1));
      else if (isOpen && list === null) out.push(h('div', { class: 'tr-row hint', style: `padding-left:${26 + depth * 14}px` }, T('lädt …')));
      return out;
    }
    function render() {
      box = box || $('#fmTree');
      if (!box || !explorer()) return;
      const st = box.scrollTop;
      box.replaceChildren(h('div', { class: 'tr-row tr-home' + (cur == null ? ' on' : '') }, h('span', { class: 'tr-tw leaf' }), h('button', { class: 'tr-name', onclick: () => go(null) }, Util.icon('i-disk', 'ic sm'), h('span', {}, T('Speicherorte')))),
        ...places.flatMap(pl => node(pl.path, placeName(pl), placeIcon(pl), 0)));
      box.scrollTop = st;
    }
    async function toggle(p) {
      const k = key(p);
      if (open.has(k)) open.delete(k); else { open.add(k); render(); await children(p); }
      render();
    }
    // aktuellen Ordner im Baum aufklappen und zeigen
    async function reveal(p) {
      if (p == null) { render(); return; }
      const pl = placeOf(p);
      if (!pl) { render(); return; }
      const chain = [pl.path];
      let q = pl.path;
      for (const part of p.slice(pl.path.replace(/[\\/]+$/, '').length).split(/[\\/]/).filter(Boolean).slice(0, -1)) { q = join(q, part); chain.push(q); }
      for (const c of chain) { open.add(key(c)); await children(c); }
      render();
      box?.querySelector('.tr-row.on')?.scrollIntoView({ block: 'nearest' });
    }
    function mark() { if (box) box.querySelectorAll('.tr-row').forEach(r => r.classList.toggle('on', r.dataset.drop != null && cur != null && key(r.dataset.drop) === key(cur))); }
    function reset() { kids.clear(); render(); if (cur) reveal(cur); }
    // nach Änderungen (neuer Ordner, Umbenennen, Verschieben): Kinder neu lesen
    function refresh(p) { if (p) kids.delete(key(p)); else kids.clear(); if (p && open.has(key(p))) children(p).then(render); else render(); }
    return { render, reveal, mark, reset, refresh };
  })();

  // ---------- Auswählen, Öffnen ----------
  function pick(it, e) {
    const shown = view.map(x => x.path);
    if (e.shiftKey && anchor) {
      const a = shown.indexOf(anchor), b = shown.indexOf(it.path);
      if (a >= 0 && b >= 0) { if (!e.ctrlKey && !e.metaKey) sel.clear(); shown.slice(Math.min(a, b), Math.max(a, b) + 1).forEach(p => sel.add(p)); }
    } else if (e.ctrlKey || e.metaKey) {
      sel.has(it.path) ? sel.delete(it.path) : sel.add(it.path);
      anchor = it.path;
    } else if (App.mobile && !sel.size) {
      return open(it);
    } else if (App.mobile) {
      sel.has(it.path) ? sel.delete(it.path) : sel.add(it.path);
    } else {
      sel = new Set([it.path]);
      anchor = it.path;
    }
    paint(true);
    document.querySelector(`#fmBody .fm-item[data-path="${CSS.escape(it.path)}"]`)?.focus();
  }
  // Antippen/Doppelklick: Ordner öffnen; Fotos, Videos, PDF gleich in Unforget ansehen (egal wo sie liegen); APK am
  // Handy: Hinweis (Android lässt Unforget nicht installieren); alles andere wie bisher mit einer anderen App
  function open(it) {
    if (it.dir) return go(it.path);
    if (viewKind(it)) return viewIn(it);
    if (it.cat === 'apk' && phone()) return apkHint(it);
    return openWith(it);
  }
  function viewIn(it) {
    // 1.4: nach dem Pfad suchen – wurde die Liste inzwischen neu geladen, ist „it“ ein altes Objekt (sonst ginge die erste Datei auf)
    const list = view.filter(x => viewKind(x)).map(x => x.path === it.path ? it : x);
    if (!list.includes(it)) list.unshift(it);
    ExtView.openFiles(list.map(x => ({ path: x.path, name: x.name, size: x.size, mtime: x.mtime, kind: viewKind(x), remote: far(x.path), it: x,
      writable: (placeOf(x.path)?.level ?? 0) >= 2 })),
      list.indexOf(it), { menu: viewerMenu,
        // 1.2.13 gleiche Tasten wie bei „Öffnen mit“: Bildleiste, Entf (Unforget-Papierkorb), I = Info
        thumb: f => thumbable(f.it) ? thumbSrc(f.it) : null,
        del: async f => { if ((placeOf(f.path)?.level ?? 0) >= 2 && await toTrash([f.path], { ask: true })) ExtView.remove(f.path); },
        info: f => info(f.it) });
  }
  // Messung am Testhandy: Android startet das Installationsprogramm und beendet es sofort wieder (Unforget hat und
  // bekommt kein Installationsrecht) – darum ein klarer Hinweis statt nichts
  async function apkHint(it) {
    const here = !far(it.path);
    const r = await Ask.confirm(h('div', {}, h('b', {}, it.name),
      h('p', {}, T('Zum Installieren bitte aufs Handy kopieren und mit der Dateien-App öffnen.')),
      here ? h('p', { class: 'hint' }, T('Die Datei liegt schon auf diesem Handy.')) : ''),
      here ? { ok: T('OK'), cancel: null } : { ok: T('Aufs Handy kopieren') });
    if (!r || here) return;
    Files.toast(T('Wird geholt …'));
    try {
      const dst = await Api.invoke('fv_save', { path: it.path, size: it.size, mtime: it.mtime });
      Files.toast(T('In „Download“ gespeichert: {0}', base(dst)));
    } catch (e) { fail(e); }
  }
  // ⋯ im Betrachter: die Wege von „Dateien“ für genau diese Datei
  function viewerMenu(f) {
    const it = f.it;
    const w = (placeOf(it.path)?.level ?? 0) >= 2;
    const local = !far(it.path);
    return [
      Api.can.open || Api.server || !local ? { ic: 'i-openext', label: Api.server ? T('Herunterladen') : Api.can.share ? T('Öffnen mit …') : T('Öffnen mit anderem Programm'), fn: () => Api.server ? downloadOne(it) : openWith(it) } : null,
      Api.can.share ? { ic: 'i-share', label: T('Teilen …'), fn: () => (local ? Api.invoke('fm_share', { paths: [it.path], title: '' }) : (Files.toast(T('Wird geholt …')), Api.invoke('fv_share', { path: it.path, size: it.size, mtime: it.mtime }))).catch(fail) } : null,
      { ic: 'i-copy', label: T('Kopieren nach …'), fn: async () => transfer([it.path], await pickDir(T('Kopieren nach'), fitsFor(it.path)), false) },
      w ? { ic: 'i-export', label: T('Verschieben nach …'), fn: async () => {
        const dest = await pickDir(T('Verschieben nach'), fitsFor(it.path));
        if (!dest) return;
        await transfer([it.path], dest, true);
        ExtView.remove(it.path);
      } } : null,
      { ic: 'i-info', label: T('Info'), fn: () => info(it) },
      w ? { ic: 'i-trash', label: T('Löschen …'), danger: true, fn: async () => { if (await toTrash([it.path], { ask: true })) ExtView.remove(it.path); } } : null,
    ].filter(Boolean);
  }
  function info(it) {
    const pl = placeOf(it.path);
    const dir = parent(it.path);
    const where = pl ? [placeName(pl), ...dir.slice(pl.path.replace(/[\\/]+$/, '').length).split(/[\\/]/).filter(Boolean)].join(' › ') : un(dir);
    const row = (k, v) => [h('dt', {}, k), h('dd', {}, v)];
    Ask.alert(h('div', {}, h('b', { class: 'ell' }, it.name),
      h('dl', { class: 'fv-info' }, ...row(T('Größe'), Util.fmtBytes(it.size)), ...row(T('Ort'), where),
        ...row(T('Geändert'), it.mtime ? (Util.fmtDateTime?.(new Date(it.mtime)) || Util.fmtDate(new Date(it.mtime))) : '–'), ...row(T('Art'), kindOf(it)))));
  }
  function downloadOne(it) {
    const href = isP(it.path) ? `uf/pget?d=${encodeURIComponent(pDev(it.path))}&p=${encodeURIComponent(pPath(it.path))}&dl=1` : fsUrl(it.path, true);
    const a = h('a', { href, download: it.name });
    document.body.append(a); a.click(); a.remove();
  }
  // bisheriger Weg: mit einer anderen App bzw. dem Standardprogramm (Server: neuer Tab)
  function openWith(it) {
    if (it.cat === 'apk' && phone()) return apkHint(it);
    if (isR(it.path)) { Files.toast(T('Wird geholt …')); return Api.invoke('remote_open', { path: un(it.path) }).catch(fail); }
    if (isN(it.path)) { Files.toast(T('Wird geholt …')); return Api.invoke('net_open', { path: it.path }).catch(fail); }
    if (isP(it.path)) {
      if (Api.server) return window.open(`uf/pget?d=${encodeURIComponent(pDev(it.path))}&p=${encodeURIComponent(pPath(it.path))}`, '_blank', 'noopener');
      Files.toast(T('Wird vom Handy geholt …'));
      return Api.invoke('phone_open', { device: pDev(it.path), path: pPath(it.path) }).catch(fail);
    }
    if (Api.server) window.open(fsUrl(it.path), '_blank', 'noopener');
    else Api.invoke('fm_open', { path: it.path }).catch(fail);
  }
  const fsUrl = (p, dl) => `uf/fsget?p=${encodeURIComponent(p)}${dl ? '&dl=1' : ''}`;

  // ---------- Aktionen ----------
  const selected = () => [...sel];
  // Ziele passend zur Quelle: Netzlaufwerk und PC/Server nur jeweils mit dem Handy; Handy (am PC) nur mit dem PC bzw.
  // innerhalb desselben Handys
  const fitsFor = src => p => isN(src) ? !p.remote : isR(src) ? p.kind !== 'net' : isP(src) ? p.kind !== 'phone' || p.dev === pDev(src) : !p.off;
  async function mkdir() {
    if (!cur || !canWrite()) return;
    const name = await Ask.prompt(T('Name des neuen Ordners'), T('Neuer Ordner'));
    if (!name) return;
    try { const p = await fm('mkdir', { path: cur, name }, isR(cur)); await load(); sel = new Set([p]); paint(true); if (explorer()) Tree.refresh(cur); } catch (e) { fail(e); }
  }
  // Nachtrag C: neue leere Textdatei (freier Name), gleich im Betrachter zum Bearbeiten
  // Neue Textdatei: erst den Namen fragen (M09), dann anlegen und gleich bearbeiten. Am Handy danach kein
  // Auswahlmodus (M10); am PC/Server ist sie markiert wie im Explorer.
  async function newText() {
    if (!cur || !canWrite()) return;
    let name = await Ask.prompt(T('Neue Textdatei'), T('Neue Textdatei') + '.txt', { ok: T('Anlegen'), selName: true });
    name = (name || '').trim();
    if (!name) return;
    if (!/\.(txt|log|csv|md)$/i.test(name)) name += '.txt';
    try {
      const p = await Api.invoke('ft_new', { dir: cur, name });
      await load(true);
      const it = items.find(x => x.path === p) || { path: p, name: base(p), size: 0, mtime: Date.now(), cat: 'doc' };
      sel = compact() ? new Set() : new Set([p]); anchor = p; paint(true);
      viewIn(it);
      // warten, bis der Text geladen ist, dann gleich bearbeiten
      for (let k = 0; k < 40 && !document.querySelector('#extView .xv-pre'); k++) await new Promise(r => setTimeout(r, 100));
      ExtView.edit();
    } catch (e) { fail(e); }
  }
  async function rename() {
    const [p] = selected();
    if (!p) return;
    const name = await Ask.prompt(T('Neuer Name'), base(p));
    if (!name || name === base(p)) return;
    try { const np = await fm('rename', { path: p, name }, isR(p)); await load(); sel = new Set([np]); paint(true); if (explorer()) Tree.refresh(cur); } catch (e) { fail(e); }
  }
  async function transfer(paths, dest, mv) {
    if (!paths.length || !dest) return;
    // Handy als Speicherort am PC/Server: zwischen Handy und PC/Server als geprüfte Übertragung (wie in „Handys“);
    // innerhalb desselben Handys direkt
    if ((isP(paths[0]) || isP(dest)) && !(isP(paths[0]) && isP(dest) && pDev(paths[0]) === pDev(dest))) {
      if (isP(paths[0]) && isP(dest)) return Ask.alert(T('Zwischen zwei Handys bitte über den PC: erst hierher kopieren, dann weiter.'));
      try {
        if (isP(paths[0])) await Api.invoke('job_add_files', { device: pDev(paths[0]), dir: 'up', files: paths.map(pPath), dst: dest });
        else await Api.invoke('job_add_files', { device: pDev(dest), dir: 'down', files: paths, dst: pPath(dest) });
        Files.toast(mv ? T('Zwischen Handy und PC wird kopiert (das Original bleibt) – geprüft, im Hintergrund. Fortschritt unter „Handys“.') : T('Wird übertragen – geprüft, im Hintergrund. Fortschritt unter „Handys“.'));
        sel.clear(); paint(true);
      } catch (e) { fail(e); }
      return;
    }
    // Netzlaufwerk (von/nach Handy oder auf dem Laufwerk): im Hintergrund; nicht direkt mit dem PC/Server
    if (isN(paths[0]) || isN(dest)) {
      if (isR(paths[0]) || isR(dest)) return Ask.alert(T('Zwischen Netzlaufwerk und PC/Server bitte über das Handy: erst aufs Handy holen, dann weiter übertragen.'));
      try {
        xferNet = places.find(p => p.kind === 'net' && (dest.startsWith(p.path) || paths[0].startsWith(p.path)))?.name || T('Netzlaufwerk');
        await Api.invoke('net_transfer', { paths, dest, mv });
        sel.clear(); paint(true);
      } catch (e) { xferNet = null; fail(e); }
      return;
    }
    // zwischen Handy und PC/Server: im Hintergrund, mit Prüfsumme (Verschieben löscht erst danach)
    if (isR(paths[0]) !== isR(dest)) {
      try {
        if (isR(dest)) await Api.invoke('remote_send', { paths, dir: un(dest), mv });
        else await Api.invoke('remote_fetch', { paths: paths.map(un), dst: dest, mv });
        sel.clear(); paint(true);
      } catch (e) { fail(e); }
      return;
    }
    try {
      const o = await fm('transfer', { paths, dest, mv }, isR(dest));
      report(o, mv ? T('{0} verschoben.', o.done) : T('{0} kopiert.', o.done));
      await load();
      if (explorer()) { Tree.refresh(dest); Tree.refresh(cur); }
    } catch (e) { fail(e); }
  }
  /// Löschen (Papierkorb bzw. auf dem Netzlaufwerk endgültig). ask = immer erst fragen (Betrachter). true = gelöscht
  async function toTrash(paths = selected(), { ask = true } = {}) {
    if (!paths.length) return false;
    const one = paths.length === 1 ? items.find(i => i.path === paths[0]) || { name: base(paths[0]) } : null;
    // Netzlaufwerk: kein Papierkorb – endgültig, daher eigene Rückfrage
    if (isN(paths[0])) {
      if (!await Ask.confirm(h('div', {}, h('b', {}, one ? T('„{0}“ endgültig löschen?', one.name) : T('{0} Einträge endgültig löschen?', paths.length)),
        h('p', {}, T('Auf dem Netzlaufwerk gibt es keinen Papierkorb – das lässt sich nicht rückgängig machen.'))), { ok: T('Endgültig löschen'), danger: true })) return false;
      try {
        const o = await Api.invoke('net_delete', { paths }); sel.clear(); await load(); report(o, T('{0} gelöscht.', o.done));
        return !o.failed?.length;
      } catch (e) { fail(e); return false; }
    }
    const remote = isR(paths[0]);
    // Handy als Speicherort: mit Rückfrage (Papierkorb am Handy)
    if (isP(paths[0])) {
      if (!await Ask.confirm(h('div', {}, h('b', {}, one ? T('„{0}“ am Handy in den Papierkorb legen?', one.name) : T('{0} Einträge am Handy in den Papierkorb legen?', paths.length)),
        h('p', { class: 'hint' }, T('Im Papierkorb am Handy 30 Tage wiederherstellbar.'))), { ok: T('In den Papierkorb'), danger: true })) return false;
    } else if (ask && !await Ask.confirm(h('div', {}, h('b', {}, one ? T('„{0}“ in den Papierkorb legen?', one.name) : T('{0} Einträge in den Papierkorb legen?', paths.length)),
      h('p', { class: 'hint' }, T('Lässt sich aus dem Papierkorb wiederherstellen.'))), { ok: T('In den Papierkorb'), danger: true })) return false;
    try {
      const o = await fm('trash', { paths }, remote);
      sel.clear();
      await load(true);
      if (explorer()) Tree.refresh(cur);
      if (o.failed?.length) { report(o); return false; }
      Files.toast(T('{0} in den Papierkorb gelegt.', o.done), ' ', h('button', { onclick: async () => {
        try { report(await fm('trash_restore', { paths: o.paths }, remote), T('Wiederhergestellt.')); await load(true); } catch (e) { fail(e); }
      } }, T('Rückgängig')));
      return true;
    } catch (e) { fail(e); return false; }
  }
  function download() {
    for (const p of selected()) {
      const it = items.find(i => i.path === p);
      if (!it || it.dir) continue;
      const a = h('a', { href: fsUrl(p, true), download: it.name });
      document.body.append(a); a.click(); a.remove();
    }
  }
  async function upload(files, dir = cur) {
    if (!files?.length || !dir) return;
    let ok = 0; const failed = [];
    for (const f of files) {
      Files.toast(T('Lade hoch: {0} …', f.name));
      try {
        const r = await fetch(`api/fs_upload?dir=${encodeURIComponent(dir)}&name=${encodeURIComponent(f.name)}`, { method: 'POST', credentials: 'same-origin', headers: { 'content-type': 'application/octet-stream' }, body: f });
        if (!r.ok) throw await r.text();
        ok++;
      } catch (e) { failed.push(`${f.name}: ${e}`); }
    }
    report({ failed }, T('{0} hochgeladen.', ok));
    await load();
  }
  // Handy -> PC/Server: Zielordner dort wählen; Kopieren (Standard) oder Verschieben (am Handy erst nach Prüfung löschen)
  async function sendToPc(mv = false) {
    const dest = await pickDir(T('Auf {0} übertragen', target || ''), p => p.remote);
    if (dest) transfer(selected(), dest, mv);
  }
  async function fetchHere(mv = false) {
    const dest = await pickDir(T('Aufs Handy holen'), p => !p.remote && p.kind !== 'net');
    if (dest) transfer(selected(), dest, mv);
  }
  function actionsMenu(e) {
    const one = sel.size === 1, w = canWrite();
    const it = one ? items.find(i => i.path === selected()[0]) : null;
    const phoneSel = isP(cur);
    const remoteSel = isR(cur), netSel = isN(cur), localSel = !remoteSel && !netSel && !phoneSel;
    const nets = places.filter(p => p.kind === 'net');
    // Ziele passend zur Quelle: Netzlaufwerk und PC/Server nur jeweils mit dem Handy; Handy (am PC) nur mit dem PC
    // bzw. innerhalb desselben Handys
    const fits = fitsFor(cur);
    // Handy-Ordner am PC: Sicherung wie in „Handys“ (dieselbe Regel)
    const bk = phoneSel && it?.dir ? (backup.get(pPath(it.path).toLowerCase()) || 'off') : null;
    const bkItems = bk ? [
      { ic: bk === 'on' || bk === 'run' ? 'i-check' : null, label: T('Sichern: Laufend'), sub: T('Neues kommt bei jedem Abgleich'), fn: () => setBackup(it, 'rule') },
      { ic: bk === 'once' ? 'i-check' : null, label: T('Sichern: Einmal'), sub: T('jetzt einmal übertragen'), fn: () => setBackup(it, 'once') },
      { ic: bk === 'off' ? 'i-check' : null, label: T('Sichern: Aus'), fn: () => setBackup(it, 'off') },
      { ic: 'i-phone', label: T('Sicherung verwalten'), fn: () => Phones.open({ device: pDev(it.path) }) }, null] : [];
    Util.menu(e?.currentTarget?.nodeType ? e.currentTarget : $('#fmAct'), [
      ...bkItems,
      it && !it.dir && viewKind(it) ? { ic: 'i-photos', label: T('In Unforget ansehen'), fn: () => viewIn(it) } : null,
      it && !it.dir && (Api.can.open || Api.server || isR(it.path) || isN(it.path) || isP(it.path)) ? { ic: 'i-openext', label: Api.can.share ? T('Öffnen mit …') : T('Öffnen'), fn: () => openWith(it) } : null,
      Api.can.share && localSel && selected().some(p => !items.find(i => i.path === p)?.dir) ? { ic: 'i-share', label: T('Teilen …'), fn: shareSel } : null,
      Api.can.share && netSel && it && !it.dir ? { ic: 'i-share', label: T('Teilen …'), fn: shareSel } : null,
      phone() && localSel && target ? { ic: 'i-up', label: T('Auf {0} übertragen …', target), fn: () => sendToPc(false) } : null,
      phone() && localSel && target && w ? { ic: 'i-up', label: T('Auf {0} verschieben …', target), sub: T('am Handy erst nach geprüfter Kopie löschen'), fn: () => sendToPc(true) } : null,
      phone() && localSel && nets.length ? { ic: 'i-disk', label: T('Aufs Netzlaufwerk kopieren …'), fn: async () => transfer(selected(), await pickDir(T('Aufs Netzlaufwerk kopieren'), p => p.kind === 'net'), false) } : null,
      phone() && (remoteSel || netSel) ? { ic: 'i-down', label: T('Aufs Handy holen …'), fn: () => fetchHere(false) } : null,
      one && w ? { ic: 'i-pen', label: T('Umbenennen …'), fn: rename } : null,
      { ic: 'i-copy', label: T('Kopieren nach …'), fn: async () => transfer(selected(), await pickDir(T('Kopieren nach'), fits), false) },
      w ? { ic: 'i-export', label: T('Verschieben nach …'), fn: async () => transfer(selected(), await pickDir(T('Verschieben nach'), fits), true) } : null,
      Api.server ? { ic: 'i-down', label: T('Herunterladen'), fn: download } : null,
      Api.desktop && one && localSel ? { ic: 'i-folders', label: T('Im Explorer zeigen'), fn: () => Api.invoke('reveal_path', { path: selected()[0] }).catch(fail) } : null,
      w && netSel ? { ic: 'i-trash', label: T('Endgültig löschen …'), fn: () => toTrash(), danger: true } : null,
      w && !netSel ? { ic: 'i-trash', label: T('In den Papierkorb …'), fn: () => toTrash(), danger: true } : null,
    ].filter(Boolean), e?.clientX != null && !e.currentTarget?.nodeType ? { x: e.clientX, y: e.clientY } : undefined);
  }
  // ⋯ in der Kopfzeile: Ansicht, Sortieren, Neuer Ordner (Handy), weitere Bereiche
  function moreMenu(btn) {
    const s = sortBy();
    const sortItem = (k, l) => ({ ic: s.key === k ? 'i-check' : null, label: l, sub: s.key === k ? (s.dir > 0 ? T('aufsteigend') : T('absteigend')) : null, fn: () => setSort(k) });
    // Gruppen, dazwischen eine Linie (null); leere Gruppen fallen weg. Dateimanager-Einträge zuerst (D5)
    const groups = [
      cur == null ? [] : [
        canWrite() ? { ic: 'i-plus', label: T('Neuer Ordner …'), fn: mkdir } : null,
        canWrite() ? { ic: 'i-docs', label: T('Neue Textdatei …'), fn: newText } : null,
        Api.server && canWrite() ? { ic: 'i-up', label: T('Hochladen …'), fn: () => $('#fmUpInp').click() } : null,
        view.length ? { ic: 'i-checkall', label: T('Alle auswählen'), fn: () => { sel = new Set(view.map(i => i.path)); paint(true); } } : null,
      ],
      [
        { ic: mode() === 'list' ? 'i-grid' : 'i-rows', label: mode() === 'list' ? T('Als Raster zeigen') : T('Als Liste zeigen'), fn: () => { Util.pref.set('fmMode', mode() === 'list' ? 'grid' : 'list'); paintMode(); paint(); } },
        sortItem('name', T('Nach Name')), sortItem('mtime', T('Nach Datum')), sortItem('size', T('Nach Größe')), sortItem('cat', T('Nach Art')),
        { ic: showHidden() ? 'i-check' : null, label: T('Versteckte Dateien zeigen'), sub: T('Ordner und Dateien, deren Name mit „.“ beginnt'), fn: () => { Util.pref.set('fmHidden', !showHidden()); cellCache.clear(); paint(); } },
      ],
      // Fotobezogenes nur am PC/Server (am Handy über Fotos → „Alle Ordner“)
      App.role === 'member' || phone() ? [] : [
        { ic: 'i-folders', label: T('Fotos nach Ordnern'), fn: () => App.show('folders') },
        { ic: 'i-tools', label: T('Ordnen und Exportieren …'), fn: () => App.show('tools') },
      ],
    ].map(g => g.filter(Boolean)).filter(g => g.length);
    Util.menu(btn, groups.flatMap((g, i) => i ? [null, ...g] : g));
  }

  // Zielordner wählen (Speicherorte und Unterordner, nur mit Schreibrecht wählbar); only = welche Speicherorte
  function pickDir(title, only = () => true) {
    return new Promise(resolve => {
      const done = v => { bk.remove(); resolve(v); };
      const head = h('div', { class: 'fp-path' }), list = h('div', { class: 'fp-list' }), choose = h('button', { class: 'primary' }, T('Hierhin'));
      let at = null;
      const mine = places.filter(only);
      const plName = pl => pl.kind === 'device' ? T('Dieses Handy') : pl.remote && target ? `${pl.name} · ${target}` : pl.name;
      async function to(path) {
        at = path;
        choose.disabled = !path || (placeOf(path)?.level ?? 0) < 2;
        if (!path) {
          head.textContent = T('Speicherorte');
          list.replaceChildren(...mine.map(pl => h('button', { class: 'fp-row', onclick: () => to(pl.path) }, Util.icon(pl.kind === 'device' ? 'i-phone' : 'i-disk'), plName(pl))),
            mine.length ? '' : h('div', { class: 'hint fp-none' }, T('Kein Speicherort erreichbar.')));
          return;
        }
        head.textContent = un(path);
        list.replaceChildren(h('div', { class: 'hint fp-none' }, T('lädt …')));
        try {
          const v = (await fm('list', { path }, isR(path))).filter(i => i.dir);
          const pl = placeOf(path);
          list.replaceChildren(h('button', { class: 'fp-row up', onclick: () => to(pl && norm(pl.path) === norm(path) ? null : parent(path)) }, '‹ ' + T('Zurück')),
            ...v.map(d => h('button', { class: 'fp-row', onclick: () => to(d.path) }, Util.icon('i-folders'), d.name)),
            v.length ? null : h('div', { class: 'hint fp-none' }, T('Keine Unterordner')));
        } catch (e) { list.replaceChildren(h('div', { class: 'hint fp-none' }, I18n.msg(String(e)))); }
      }
      choose.onclick = () => done(at);
      const bk = h('div', { class: 'ask-back', onmousedown: e => { if (e.target === bk) done(null); } },
        h('div', { class: 'ask fp' }, h('div', { class: 'ask-text' }, h('b', {}, title)), head, list,
          h('div', { class: 'ask-btns' }, h('button', { onclick: () => done(null) }, T('Abbrechen')), choose)));
      document.body.append(bk);
      Ask.modal(bk);
      to(cur && mine.some(pl => placeOf(cur) === pl) ? cur : null);
    });
  }

  // ---------- Übertragung zwischen Handy und PC/Server (Fortschritt, Ende) ----------
  function paintXfer(x) {
    const box = $('#fmXfer');
    if (!box) return;
    if (!x || (!x.running && !x.files)) { box.hidden = true; return; }
    box.hidden = false;
    const up = x.dir === 'up';
    const pct = x.bytes ? Math.min(100, Math.round(x.sent / x.bytes * 100)) : 0;
    box.replaceChildren(Util.icon(up ? 'i-up' : 'i-down'),
      h('div', { class: 'grow' },
        h('b', {}, x.running ? (up ? T('Überträgt auf {0} …', xferNet || target || T('PC oder Server')) : T('Holt aufs Handy …')) : T('Übertragung fertig')),
        h('div', { class: 'hint ell' }, T('{0} von {1} Dateien', x.done, x.files), x.current ? ' · ' + x.current : '', x.failed?.length ? ' · ' + T('{0} nicht übertragen', x.failed.length) : ''),
        x.running ? h('div', { class: 'pbar' }, h('i', { style: `width:${pct}%` })) : ''),
      x.running ? h('button', { onclick: () => Api.invoke('remote_cancel') }, T('Abbrechen'))
        : h('button', { onclick: () => { box.hidden = true; } }, T('OK')));
  }
  let wasRunning = false;
  function onXfer(x) {
    paintXfer(x);
    if (wasRunning && x && !x.running) {
      if (x.failed?.length) Ask.alert(h('div', {}, h('b', {}, T('Nicht alles hat geklappt:')), h('ul', {}, x.failed.slice(0, 12).map(f => h('li', {}, I18n.msg(f))))));
      else Files.toast(x.dir === 'up' ? T('{0} Dateien übertragen.', x.done) : T('{0} Dateien aufs Handy geholt.', x.done));
      if (App.view === 'files') show();
      xferNet = null;
    }
    wasRunning = !!x?.running;
  }

  // ---------- „Teilen → Unforget“ (Android): geteilte Dateien an den eigenen PC/Server ----------
  let sharing = false;
  async function takeShared() {
    if (!phone() || sharing) return;
    let s;
    try { s = await Api.invoke('shared_take'); } catch { return; }
    if (s.busy && !s.paths.length) { setTimeout(takeShared, 800); return; }
    if (!s.paths.length) return;
    sharing = true;
    try {
      if (!s.target) {
        await Ask.alert(h('div', {}, h('b', {}, T('{0} Dateien geteilt', s.paths.length)), h('p', {}, T('Zum Übertragen zuerst unter „Sichern“ mit dem PC oder Server verbinden, dann erneut teilen.'))));
        return;
      }
      target = s.target;
      if (!places.some(p => p.remote)) await show();
      const total = s.files.reduce((a, f) => a + f[1], 0);
      const ok = await Ask.confirm(h('div', {}, h('b', {}, s.paths.length === 1 ? T('„{0}“ auf {1} übertragen?', s.files[0][0], s.target) : T('{0} Dateien ({1}) auf {2} übertragen?', s.paths.length, Util.fmtBytes(total), s.target)),
        s.paths.length > 1 ? h('ul', { class: 'hint share-list' }, s.files.slice(0, 8).map(f => h('li', { class: 'ell' }, f[0])), s.files.length > 8 ? h('li', {}, '…') : '') : '',
        h('p', { class: 'hint' }, T('Als Nächstes wählst du den Ordner. Übertragen wird im Hintergrund, mit Prüfung am Ziel.'))), { ok: T('Ordner wählen …') });
      if (!ok) return;
      const dest = await pickDir(T('Auf {0} übertragen', s.target), p => p.remote);
      if (!dest) return;
      await Api.invoke('remote_send', { paths: s.paths, dir: un(dest), temp: true });
      App.show('files');
    } catch (e) { fail(e); } finally { sharing = false; }
  }

  // ---------- Ziehen und Ablegen ----------
  function dropTarget(e) { return e.target.closest?.('[data-drop]'); }
  function onDragOver(e) {
    const t = dropTarget(e);
    const files = e.dataTransfer.types.includes('Files');
    const ours = e.dataTransfer.types.includes('text/x-uf-paths');
    if (!(ours || (files && Api.server))) return;
    const dest = t ? t.dataset.drop : cur;
    if (!dest) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = ours && !(e.ctrlKey || e.metaKey) ? 'move' : 'copy';
    document.querySelectorAll('.fm-drop').forEach(x => x !== t && x.classList.remove('fm-drop'));
    t?.classList.add('fm-drop');
  }
  async function onDrop(e) {
    const t = dropTarget(e);
    document.querySelectorAll('.fm-drop').forEach(x => x.classList.remove('fm-drop'));
    const dest = t ? t.dataset.drop : cur;
    if (!dest) return;
    e.preventDefault();
    const raw = e.dataTransfer.getData('text/x-uf-paths');
    if (raw) {
      const paths = JSON.parse(raw).filter(p => norm(p) !== norm(dest) && norm(parent(p)) !== norm(dest));
      return transfer(paths, dest, !(e.ctrlKey || e.metaKey));
    }
    if (Api.server && e.dataTransfer.files.length) upload([...e.dataTransfer.files], dest);
  }

  // ---------- Tastatur und Maus (wie im Explorer) ----------
  function key(e) {
    if (App.view !== 'files' || document.querySelector('.ask-back')) return;
    // Alt+← / Alt+→ / Alt+↑ auch im Suchfeld
    if (e.altKey && e.key === 'ArrowLeft') { e.preventDefault(); goBack(); return; }
    if (e.altKey && e.key === 'ArrowRight') { e.preventDefault(); goFwd(); return; }
    if (e.altKey && e.key === 'ArrowUp') { e.preventDefault(); goUp(); return; }
    if (e.target.matches('input, textarea')) return;
    if (e.key === 'Delete' && sel.size && canWrite()) { e.preventDefault(); toTrash(); }
    else if (e.key === 'F2' && sel.size === 1 && canWrite()) { e.preventDefault(); rename(); }
    else if (e.key === 'F5') { e.preventDefault(); show(); }
    else if (e.key === 'Enter' && sel.size === 1) { const it = items.find(i => i.path === selected()[0]); if (it) { e.preventDefault(); open(it); } }
    else if (e.key === 'Backspace' && cur) { e.preventDefault(); goUp(); }
    else if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key.toLowerCase() === 'n' && cur) { e.preventDefault(); mkdir(); }
    else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'a' && cur) { e.preventDefault(); sel = new Set(view.map(i => i.path)); paint(true); }
    else if (e.key === 'Escape' && sel.size) { sel.clear(); paint(true); }
    else if ((e.key === 'ArrowDown' || e.key === 'ArrowUp') && cur && view.length && mode() === 'list') {
      e.preventDefault();
      const i = anchor ? view.findIndex(x => x.path === anchor) : -1;
      const j = Math.max(0, Math.min(view.length - 1, i + (e.key === 'ArrowDown' ? 1 : -1)));
      const p = view[j].path;
      if (e.shiftKey) sel.add(p); else sel = new Set([p]);
      anchor = p;
      const body = $('#fmBody'), g = geom(body), top = j * g.rowH;
      if (top < body.scrollTop) body.scrollTop = top; else if (top + g.rowH > body.scrollTop + body.clientHeight) body.scrollTop = top + g.rowH - body.clientHeight + 16;
      paint(true);
    }
  }

  /// Handy: Zurück-Geste/-Taste in „Dateien“ – erst Auswahl aufheben, dann einen Ordner hoch; ganz oben false
  // wie Google Files: dorthin, woher man kam (Downloads -> Startseite; Ordnerkette -> Ordner für Ordner);
  // ohne Verlauf (z. B. direkt hineingesprungen) einen Ordner hoch
  function backStep() {
    if (App.view !== 'files') return false;
    if (sel.size) { sel.clear(); paint(true); return true; }
    if (cur == null) return false;
    if (back.length) { fwd.length = 0; cur = back.pop(); load(); if (explorer()) Tree.reveal(cur); return true; }
    go(upOf(cur), { hist: false });
    return true;
  }

  function init() {
    const s = $('#fmSearch');
    s.oninput = () => { filter = s.value; $('#fmBody').scrollTop = 0; paint(true); };
    $('#fmNew').onclick = mkdir;
    $('#fmFab').onclick = mkdir;
    $('#fmAct').onclick = e => actionsMenu(e);
    $('#fmSend').onclick = () => sendToPc(false);
    $('#fmMore').onclick = e => moreMenu(e.currentTarget);
    $('#fmBack').onclick = goBack;
    $('#fmFwd').onclick = goFwd;
    $('#fmUpDir').onclick = goUp;
    const body = $('#fmBody');
    body.addEventListener('scroll', onScroll, { passive: true });
    new ResizeObserver(() => { if (cur != null && vbox) { cellCache.clear(); paintList(body, filter); } }).observe(body);
    // Handy: Übertragungen (Fortschritt) und „Teilen → Unforget“
    if (phone()) {
      Api.listen('remote-progress', onXfer);
      Api.invoke('remote_status').then(x => { wasRunning = !!x?.running; if (x?.running) paintXfer(x); }).catch(() => {});
      setTimeout(takeShared, 1500);
      document.addEventListener('visibilitychange', () => { if (!document.hidden) setTimeout(takeShared, 300); });
    }
    const inp = h('input', { id: 'fmUpInp', type: 'file', multiple: true, hidden: true, onchange: () => { upload([...inp.files]); inp.value = ''; } });
    document.body.append(inp);
    $('#fmUp').onclick = () => inp.click();
    document.querySelectorAll('#fmMode button').forEach(b => b.onclick = () => { Util.pref.set('fmMode', b.dataset.m); paintMode(); paint(); });
    paintMode();
    const v = $('#v-files');
    v.classList.toggle('fm-phone', compact());
    v.addEventListener('dragover', onDragOver);
    v.addEventListener('drop', onDrop);
    v.addEventListener('dragleave', e => { if (!v.contains(e.relatedTarget)) document.querySelectorAll('.fm-drop').forEach(x => x.classList.remove('fm-drop')); });
    // Maustasten Zurück/Vor (wie im Explorer); mousedown abfangen, sonst navigiert die WebView selbst
    v.addEventListener('mousedown', e => { if (e.button === 3 || e.button === 4) e.preventDefault(); });
    v.addEventListener('mouseup', e => { if (e.button === 3) { e.preventDefault(); goBack(); } else if (e.button === 4) { e.preventDefault(); goFwd(); } });
    body.addEventListener('click', e => { if (e.target.id === 'fmBody' || e.target.classList.contains('fm-vbox') || e.target.classList.contains('fm-vwin')) { sel.clear(); paint(true); } });
    document.addEventListener('keydown', key);
    // Vorschaubilder erst weiter holen, wenn „Dateien“ wieder zu sehen ist
    document.addEventListener('visibilitychange', () => { if (!document.hidden) TQ.kick(); });
    // offene Liste nachladen: lokal alle 5 s, fremde Orte alle 15 s (M12)
    setInterval(refreshQuiet, 5000);
    // zurück aus der Android-Einstellung „Zugriff auf alle Dateien“: neu laden, falls jetzt erlaubt
    if (phone()) document.addEventListener('visibilitychange', async () => {
      if (!document.hidden && noAccess && App.view === 'files' && await Api.invoke('files_access').catch(() => false)) show();
    });
    Api.listen('files-changed', Util.throttle(() => { if (App.view === 'files') { if (explorer()) Tree.refresh(); load(true); } }, 1500));
  }
  function paintMode() { document.querySelectorAll('#fmMode button').forEach(b => { const on = b.dataset.m === mode(); b.classList.toggle('on', on); b.setAttribute('aria-pressed', String(on)); }); }

  addEventListener('DOMContentLoaded', () => setTimeout(init, 0));
  return { show, go, upload, backStep, usageBar, goBack, goFwd, goUp, current: () => cur, count: () => ({ items: items.length, view: view.length, loading: !!loadState }),
    // Tests: Vorschaubild-Warteschlange (wartend, laufend)
    thumbs: () => TQ.busy() };
})();
