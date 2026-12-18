// Fremde Fotos, Videos und PDFs nur ansehen – sie kommen nicht in die Bibliothek:
// - „Öffnen mit → Unforget“ (cmd/ext.rs): die Oberfläche fragt beim Start, wenn das Fenster wieder nach vorn kommt und
//   auf das Ereignis „ext-open“.
// - 0.4 aus „Dateien“ (fview.rs), egal wo die Datei liegt: auf dem Gerät, auf einem Netzlaufwerk, am PC/Server oder auf
//   einem Handy. Wischen bzw. ←/→ zum vorigen/nächsten Foto oder Video des Ordners (Reihenfolge der Liste), nach unten
//   wischen bzw. Esc/Zurück schließt. Was woanders liegt, wird erst beim Anzeigen geholt (Fortschritt bei großen
//   Dateien), das nächste Bild vorab; Videos laufen in Stücken (Range) los. ⋯ = Aktionen von „Dateien“.
const ExtView = (() => {
  const { h, fmtBytes } = Util;
  const base = /Windows|Android/i.test(navigator.userAgent) ? 'http://uf.localhost/' : 'uf://localhost/';
  let el = null, files = [], i = 0, zoom = false, ops = null, cur = null;
  // 1.0 A6: Video-Steuerung (videoctl.js) des gerade gezeigten Videos; Vollbild (Android-App: über die App)
  let vctl = null, nfull = false;
  function stopVctl() {
    vctl?.detach(); vctl = null;
    if (nfull) { nfull = false; Api.invoke('video_fullscreen', { on: false, landscape: false }).catch(() => {}); }
    if (document.fullscreenElement && el?.contains(document.fullscreenElement)) document.exitFullscreen().catch(() => {});
  }
  async function full(v) {
    if (Api.can.fullscreen) {
      nfull = !nfull;
      await Api.invoke('video_fullscreen', { on: nfull, landscape: nfull && v.videoWidth > v.videoHeight }).catch(e => Api.log?.('extview', 'Vollbild: ' + e));
      return;
    }
    try { if (document.fullscreenElement) await document.exitFullscreen(); else await el.requestFullscreen(); } catch { /* nicht möglich */ }
  }

  // Kennung je Pfad für die Fortschrittsanzeige (nie der Pfad selbst – am Server sehen Ereignisse alle Konten);
  // bleibt gleich, damit die WebView das Bild zwischenspeichern kann
  const keys = new Map();
  const kOf = p => { if (!keys.has(p)) keys.set(p, Math.random().toString(36).slice(2, 10)); return keys.get(p); };

  // Adressen je Herkunft: „Öffnen mit“ (Nummer) bzw. „Dateien“ (Pfad)
  const url = {
    view: f => f.path != null ? Api.fview(f.path, f.size, f.mtime, kOf(f.path)) : `${base}extview/${f.id}`,
    raw: f => f.path != null ? Api.fraw(f.path) : `${base}ext/${f.id}`,
    page: (f, n) => f.path != null ? Api.fpage(f.path, f.size, f.mtime, n) : `${base}extpage/${f.id}/${n}`,
  };

  async function check(retries = 0) {
    // „Öffnen mit“ gibt es im Browser am Server nicht (A3: auch keine Abfrage)
    if (Api.server) return;
    let l = [];
    try { l = await Api.invoke('ext_take'); } catch { return; }
    if (l?.length) { files = l; ops = null; i = l.length - 1; render(); return; }
    // Android kopiert die Datei erst (grosse Videos) – kurz nachfragen
    if (retries > 0) setTimeout(() => check(retries - 1), 700);
  }

  /// aus „Dateien“: list = [{ path, name, size, mtime, kind: image|video|pdf, remote }], at = Startnummer,
  /// o = { menu(f) -> Einträge für ⋯ }
  function openFiles(list, at, o) {
    files = list; i = Math.max(0, at); ops = o || null;
    render();
  }

  // ---------- Fortschritt (Bild/PDF, das erst geholt wird) ----------
  let prog = null;
  function progress(f) {
    prog = h('div', { class: 'xv-prog', hidden: true }, h('span', { class: 'spin' }), h('span', { class: 'xv-prog-t' }), h('div', { class: 'pbar' }, h('i')));
    // kleine Dateien: kein Aufblitzen – erst zeigen, wenn es dauert
    const t = setTimeout(() => { if (prog?.isConnected) prog.hidden = false; }, 350);
    prog._t = t;
    if (f.remote) prog.querySelector('.xv-prog-t').textContent = T('Wird geholt …');
    return prog;
  }
  function onProgress(p) {
    const f = files[i];
    if (!prog?.isConnected || !f?.path || kOf(f.path) !== p.k) return;
    prog.hidden = false;
    prog.querySelector('.xv-prog-t').textContent = T('Wird geholt … {0} von {1}', fmtBytes(p.got), fmtBytes(p.total));
    prog.querySelector('.pbar i').style.width = `${p.total ? Math.round(p.got / p.total * 100) : 0}%`;
  }
  const progDone = () => { if (prog) { clearTimeout(prog._t); prog.remove(); prog = null; } };

  // nächstes Bild vorab holen (liegt es woanders, ist es beim Wischen schon da)
  let pre = null;
  function prefetch() {
    const n = files[i + 1];
    if (!n || n.kind !== 'image' || (n.size || 0) > 40e6) return;
    pre = new Image();
    pre.src = url.view(n);
  }

  // ---------- Textdateien (Nachtrag C): Festbreitenschrift, „Bearbeiten“ → Textfeld → „Speichern“ ----------
  // Kodierung/BOM/Zeilenenden bleiben (uf-core/textfile.rs); geänderte Datei seit dem Öffnen -> Frage
  let edit = null; // { ta, orig } solange bearbeitet wird
  const ENC = { utf8: 'UTF-8', utf8bom: 'UTF-8 (BOM)', cp1252: 'Windows-1252' };
  const textSub = f => [f.txt ? `${ENC[f.txt.enc] || f.txt.enc} · ${f.txt.mixed ? T('gemischte Zeilenenden') : f.txt.eol.toUpperCase()}` : '', f.size != null ? fmtBytes(f.size) : ''].filter(Boolean).join(' · ');
  const dirty = () => !!edit && edit.ta.value !== edit.orig;
  /// vor dem Verlassen (Schließen, Weiter, Zurück): ungespeicherte Änderungen verwerfen?
  async function mayLeave() {
    if (!dirty()) return true;
    return !!await Ask.confirm(T('Änderungen verwerfen?'), { ok: T('Verwerfen'), danger: true });
  }
  function textBody(f) {
    const box = h('div', { class: 'xv-textw' });
    const show = () => box.replaceChildren(h('pre', { class: 'xv-pre', tabindex: '0' }, f.txt.text || ' '));
    if (f.txt) { show(); return box; }
    box.append(progress(f));
    const me = f;
    Api.invoke('ft_read', { path: f.path }).then(r => {
      me.txt = r; me.size = r.size; me.mtime = r.mtime;
      if (files[i] !== me) return;
      progDone(); show();
      const hint = el?.querySelector('.xv-title .hint');
      if (hint) hint.textContent = textSub(me);
      el?.querySelector('.xv-edit-btn')?.removeAttribute('hidden');
    }).catch(e => { if (files[i] === me) { progDone(); box.replaceChildren(h('div', { class: 'xv-msg' }, I18n.msg(String(e).replace(/^Error:\s*/, '')))); } });
    return box;
  }
  function startEdit() {
    const f = files[i];
    if (!f?.txt || edit) return;
    const ta = h('textarea', { class: 'xv-ta', spellcheck: 'false', autocapitalize: 'off', autocomplete: 'off', wrap: 'off' });
    ta.value = f.txt.text;
    edit = { ta, orig: ta.value };
    el.querySelector('.xv-textw').replaceChildren(ta);
    el.classList.add('editing');
    paintTop();
    fitKeyboard();
    ta.focus();
    ta.setSelectionRange(0, 0);
  }
  async function stopEdit(ask = true) {
    if (ask && !await mayLeave()) return false;
    edit = null;
    el?.classList.remove('editing');
    const f = files[i];
    if (el && f?.txt) el.querySelector('.xv-textw')?.replaceChildren(h('pre', { class: 'xv-pre', tabindex: '0' }, f.txt.text || ' '));
    paintTop();
    fitKeyboard();
    return true;
  }
  async function save(mode = 'replace') {
    const f = files[i];
    if (!edit || !f) return;
    const text = edit.ta.value;
    const b = el.querySelector('.xv-save');
    if (b) b.disabled = true;
    try {
      const r = await Api.invoke('ft_save', { path: f.path, text, size: f.txt.size ?? f.size, mtime: f.txt.mtime ?? f.mtime, mode });
      if (r.conflict) {
        const c = await Ask.confirm(h('div', {}, h('b', {}, T('Die Datei wurde inzwischen geändert.')), h('p', { class: 'hint' }, T('Überschreiben ersetzt die andere Änderung. Als Kopie bleiben beide erhalten.'))),
          { ok: T('Überschreiben'), extra: [{ label: T('Als Kopie speichern'), value: 'copy' }] });
        if (c === true) return save('force');
        if (c === 'copy') return save('copy');
        return;
      }
      if (mode === 'copy') {
        f.path = r.path; f.name = r.path.split(/[\\/]/).pop();
        Files.toast(T('Als Kopie gespeichert: {0}', f.name));
      } else Files.toast(T('Gespeichert.'));
      f.txt = { ...f.txt, text, size: r.size, mtime: r.mtime };
      f.size = r.size; f.mtime = r.mtime;
      await stopEdit(false);
      const t = el?.querySelector('.xv-title');
      if (t) { t.querySelector('b').textContent = f.name; t.querySelector('.hint').textContent = textSub(f); }
    } catch (e) { Ask.alert(I18n.msg(String(e).replace(/^Error:\s*/, ''))); }
    finally { if (b) b.disabled = false; }
  }
  // Kopfzeile je nach Zustand: ansehen (Bearbeiten, ⋯) bzw. bearbeiten (Abbrechen, Speichern)
  function paintTop() {
    const f = files[i], box = el?.querySelector('.xv-acts');
    if (!box || !f) return;
    if (edit) {
      box.replaceChildren(h('button', { class: 'xv-tbtn', onclick: () => stopEdit() }, T('Abbrechen')), h('button', { class: 'xv-tbtn primary xv-save', onclick: () => save() }, T('Speichern')));
      return;
    }
    const kids = [];
    // 0.4.2 „Text“ (wie Lens) bei Bildern
    if (f.kind === 'image') kids.push(h('button', { class: 'xv-tbtn xv-textbtn', title: T('Text aus dem Foto kopieren (T)'), onclick: startText }, Util.icon('i-textscan', 'ic sm'), h('span', {}, T('Text'))));
    // 1.2 P13 Drucken (auch als Standardprogramm geöffnet); am Handy nur Dateien dieses Handys
    if (printable(f)) kids.push(h('button', { class: 'xv-tbtn xv-printbtn', title: T('Drucken (Strg+P)'), onclick: () => printCur() }, Util.icon('i-print', 'ic sm'), h('span', {}, T('Drucken'))));
    if (f.kind === 'text' && ops) {
      const ro = !f.writable;
      kids.push(h('button', { class: 'xv-tbtn xv-edit-btn', hidden: !f.txt, disabled: ro, title: ro ? T('Kein Schreibrecht in diesem Ordner – nur ansehen.') : T('Bearbeiten'), onclick: startEdit }, Util.icon('i-pen', 'ic sm'), h('span', {}, T('Bearbeiten'))));
      if (ro) kids.push(h('span', { class: 'xv-ro hint' }, T('nur lesen')));
    }
    if (ops) { const more = Util.ibtn('i-more', T('Weitere Aktionen'), e => Util.menu(e.currentTarget, ops.menu(f))); more.classList.add('xv-more'); more.setAttribute('aria-haspopup', 'menu'); kids.push(more); }
    box.replaceChildren(...kids);
  }
  // Handy: der Druckdienst braucht eine Datei auf dem Handy (nicht PC/Server, Netzlaufwerk, anderes Handy)
  const printable = f => f?.kind === 'image' && !(Api.can.printNative && (f.remote || (f.path != null && !f.path.startsWith('/'))));
  function printCur() {
    const f = files[i];
    if (!printable(f)) return;
    Print.file(url.view(f), f.path != null ? { paths: [f.path] } : { ext: [f.id] }, f.name);
  }
  // ---------- „Text“: Auswahl über dem Bild (textgrab.js); Blättern gesperrt, Doppelklick zoomt ----------
  function imgRect() {
    const img = el?.querySelector('img.xv-img');
    if (!img?.naturalWidth) return null;
    const r = img.getBoundingClientRect(), s = Math.min(r.width / img.naturalWidth, r.height / img.naturalHeight);
    const w = img.naturalWidth * s, hh = img.naturalHeight * s;
    return { x: r.left + (r.width - w) / 2, y: r.top + (r.height - hh) / 2, w, h: hh };
  }
  function startText() {
    const f = files[i];
    if (!el || f?.kind !== 'image' || TextGrab.active() || !imgRect()) return;
    el.classList.add('texting');
    TextGrab.start({
      mount: el,
      imgRect,
      run: rect => Api.invoke('fv_text', f.path != null ? { path: f.path, size: f.size, mtime: f.mtime, rect } : { ext: f.id, rect }),
      dblclick: () => { zoom = !zoom; el?.classList.toggle('zoom', zoom); },
      onEnd: () => el?.classList.remove('texting'),
    });
  }

  // Handy: bei offener Tastatur nur den sichtbaren Teil nutzen, damit das Textfeld nicht verdeckt wird
  function fitKeyboard() {
    const vv = window.visualViewport;
    if (!el || !vv) return;
    if (!edit) { el.style.height = ''; el.style.top = ''; return; }
    el.style.top = vv.offsetTop + 'px';
    el.style.height = vv.height + 'px';
  }
  window.visualViewport?.addEventListener('resize', fitKeyboard);
  window.visualViewport?.addEventListener('scroll', fitKeyboard);

  function body(f) {
    if (f.kind === 'text') return textBody(f);
    let b;
    if (f.kind === 'video') {
      // 0.4.3: nicht per Tab fokussierbar – ein fokussiertes Video schluckt Esc (Bedienleiste des Browsers); Leertaste/K
      // spielt bzw. hält über die Ansicht an
      // 1.0 A6: Steuerung wie YouTube (videoctl.js) mit eigener Leiste statt der eingebauten
      const v = h('video', { class: 'xv-video', src: url.raw(f), autoplay: true, playsinline: true, preload: 'auto', tabindex: '-1' });
      b = h('div', { class: 'xv-vwrap' }, v);
      vctl?.detach();
      vctl = VideoCtl.attach(v, { host: b, bar: true, fullscreen: () => full(v) });
      v.onerror = () => { if (vctl?.video === v) { vctl.detach(); vctl = null; } b.replaceWith(h('div', { class: 'xv-msg' }, T('Dieses Video kann hier nicht abgespielt werden (Codec fehlt).'), ops ? h('p', { class: 'hint' }, T('Über ⋯ → „Öffnen mit …“ geht es mit einer anderen App.')) : '')); };
      return b;
    }
    if (f.kind === 'pdf') {
      const box = h('div', { class: 'xv-pages' });
      const fill = n => box.replaceChildren(...Array.from({ length: Math.max(1, n) }, (_, k) =>
        h('img', { src: url.page(f, k), loading: k < 2 ? 'eager' : 'lazy', alt: T('Seite {0}', k + 1), draggable: 'false' })));
      if (f.pages != null) fill(f.pages);
      else {
        const pg = progress(f);
        box.append(pg);
        const me = f;
        Api.invoke('fv_pdf', { path: f.path, size: f.size, mtime: f.mtime, k: kOf(f.path) }).then(r => {
          me.pages = r.pages;
          if (files[i] !== me) return;
          progDone(); fill(r.pages);
          const hint = el?.querySelector('.xv-title .hint');
          if (hint) hint.textContent = sub(me);
        }).catch(e => { if (files[i] === me) { progDone(); box.replaceChildren(h('div', { class: 'xv-msg' }, I18n.msg(String(e).replace(/^Error:\s*/, '')))); } });
      }
      return box;
    }
    // 1.1 A5: Word/Excel – der Kern holt die Datei (Fortschritt wie PDF) und liefert HTML bzw. ein Tabellenblatt
    if (f.kind === 'office') {
      const box = h('div', { class: 'xv-office' });
      const pg = progress(f);
      box.append(pg);
      const me = f;
      const args = { path: f.path, size: f.size, mtime: f.mtime, k: kOf(f.path) };
      const load = sheet => Api.invoke('fv_office', { ...args, sheet });
      load(0).then(r => {
        if (files[i] !== me) return;
        progDone();
        box.replaceChildren(OfficeView.render(r, load));
      }).catch(e => { if (files[i] === me) { progDone(); box.replaceChildren(h('div', { class: 'xv-msg' }, I18n.msg(String(e).replace(/^Error:\s*/, '')), ops ? h('p', { class: 'hint' }, T('Über ⋯ → „Öffnen mit …“ geht es mit einer anderen App.')) : '')); } });
      return box;
    }
    const wrap = h('div', { class: 'xv-imgw' });
    const img = h('img', { class: 'xv-img', alt: '', draggable: 'false', ondblclick: () => { zoom = !zoom; el.classList.toggle('zoom', zoom); } });
    const pg = progress(f);
    img.onload = () => { progDone(); prefetch(); };
    img.onerror = () => { progDone(); img.replaceWith(h('div', { class: 'xv-msg' }, T('Diese Datei lässt sich nicht anzeigen.'))); };
    img.src = url.view(f);
    wrap.append(img, pg);
    return wrap;
  }

  const sub = f => [f.pages > 1 ? T('{0} Seiten', f.pages) : '', f.size ? fmtBytes(f.size) : ''].filter(Boolean).join(' · ');

  function render() {
    const f = files[i];
    if (!f) return close();
    TextGrab.stop();
    progDone();
    // laufendes Video anhalten, bevor das nächste kommt
    el?.querySelector('video')?.pause();
    stopVctl();
    el?.remove();
    zoom = false;
    cur = f;
    edit = null;
    const stage = h('div', { class: 'xv-stage' + (f.kind === 'pdf' ? ' pdf' : f.kind === 'text' ? ' text' : f.kind === 'office' ? ' office' : '') }, body(f));
    const nav = (d, ic, label) => files.length > 1 ? h('button', { class: 'xv-nav ' + (d < 0 ? 'prev' : 'next'), title: label, 'aria-label': label, disabled: d < 0 ? i === 0 : i === files.length - 1, onclick: () => step(d) }, Util.icon(ic)) : null;
    el = h('div', { id: 'extView', class: 'xv' + (ops ? ' fm' : '') + (f.kind === 'text' ? ' textmode' : ''), role: 'dialog', 'aria-label': f.name },
      h('div', { class: 'xv-top' },
        h('button', { class: 'xv-x', title: T('Schließen (Esc)'), 'aria-label': T('Schließen (Esc)'), onclick: close }, Util.icon('i-close')),
        h('div', { class: 'xv-title' }, h('b', {}, f.name), h('span', { class: 'hint' }, f.kind === 'text' ? textSub(f) : sub(f))),
        files.length > 1 ? h('span', { class: 'xv-count' }, `${i + 1} / ${files.length}`) : null,
        h('div', { class: 'xv-acts' })),
      stage,
      nav(-1, 'i-back', T('Voriges')), nav(1, 'i-fwd', T('Nächstes')),
      ops ? null : h('div', { class: 'xv-note' }, T('Nur angesehen – nicht in deiner Bibliothek.')));
    if (f.kind !== 'text') swipe(stage);
    // 1.2.10: als Standardprogramm geöffnet, während die Server-Ansicht darüber liegt → sonst sähe man nur den Kopf
    // (der Rest des Fensters gehört der Server-Ansicht). Kurz zu „Dieses Gerät“, nicht gespeichert.
    if (typeof ServerUI !== 'undefined') ServerUI.reveal();
    document.body.append(el);
    paintTop();
    removeEventListener('keydown', key, true);
    addEventListener('keydown', key, true);
  }

  function step(d) {
    const j = i + d;
    if (j < 0 || j >= files.length) return false;
    if (dirty()) { mayLeave().then(ok => { if (ok) { edit = null; i = j; render(); } }); return true; }
    i = j; render();
    return true;
  }

  // ---------- Wischen (Handy): links/rechts = voriges/nächstes, nach unten = schließen ----------
  function swipe(stage) {
    let t0 = null;
    stage.addEventListener('touchstart', e => {
      t0 = null;
      if (zoom || e.touches.length !== 1) return;
      const t = e.touches[0];
      // Bedienleiste eines Videos (unten) nicht als Wischen nehmen (1.0 A6: eigene Leiste .vc-bar)
      if (e.target.closest?.('.vc-bar, .ov-tabs')) return;
      // 1.1 A5-K4: breite Tabelle scrollt zuerst selbst; nur ein Wisch, der an ihrem Rand beginnt, blättert weiter
      const ov = typeof OfficeView !== 'undefined' ? OfficeView.touchInfo(e.target) : null;
      const sc = ov?.sc;
      t0 = { x: t.clientX, y: t.clientY, top: stage.scrollTop + (sc?.scrollTop || 0), sc, ov };
    }, { passive: true });
    const atTop = () => stage.scrollTop <= 0 && (t0.sc?.scrollTop || 0) <= 0;
    const mayPage = dx => typeof OfficeView === 'undefined' || OfficeView.mayPage(t0.ov, dx);
    stage.addEventListener('touchmove', e => {
      if (!t0) return;
      const t = e.touches[0], dx = t.clientX - t0.x, dy = t.clientY - t0.y;
      const c = stage.firstElementChild;
      if (Math.abs(dx) > Math.abs(dy)) c.style.transform = mayPage(dx) ? `translateX(${dx}px)` : '';
      // nach unten nur, wenn die Seite oben steht (PDF scrollt sonst)
      else if (dy > 0 && t0.top <= 0 && atTop()) { c.style.transform = `translateY(${dy}px)`; el.style.background = `rgba(0,0,0,${Math.max(0.3, 1 - dy / 400)})`; }
    }, { passive: true });
    const end = e => {
      if (!t0) return;
      const t = e.changedTouches[0], dx = t.clientX - t0.x, dy = t.clientY - t0.y;
      const c = stage.firstElementChild;
      const down = dy > 110 && Math.abs(dy) > Math.abs(dx) && t0.top <= 0 && atTop();
      const page = mayPage(dx);
      t0 = null;
      if (down) return close();
      if (page && Math.abs(dx) > 60 && Math.abs(dx) > Math.abs(dy) && step(dx < 0 ? 1 : -1)) return;
      if (c) c.style.transform = '';
      if (el) el.style.background = '';
    };
    stage.addEventListener('touchend', end);
    stage.addEventListener('touchcancel', end);
  }

  /// schließen; beim Bearbeiten mit Änderungen erst fragen (force = ohne Frage, z. B. Tests)
  function close(force = false) {
    if (!force && dirty()) { mayLeave().then(ok => { if (ok) { edit = null; close(true); } }); return; }
    edit = null;
    TextGrab.stop();
    removeEventListener('keydown', key, true);
    progDone();
    el?.querySelector('video')?.pause();
    stopVctl();
    el?.remove();
    el = null;
    files = [];
    ops = null;
    cur = null;
    pre = null;
  }
  function key(e) {
    if (!el || document.querySelector('.ask-back, .ctxmenu') || TextGrab.active()) return;
    // 0.4.3: Tab bleibt in der Ansicht (sonst landet der Fokus auf der Seite dahinter, z. B. auf einem Element mit
    // Hinweis-Blase – Esc schlösse dann nur die Blase, nicht die Ansicht)
    if (e.key === 'Tab') {
      const f = [...el.querySelectorAll('button:not(:disabled), a[href], input, textarea, select, [tabindex]:not([tabindex="-1"])')].filter(x => x.getClientRects().length);
      if (!f.length) return;
      const i = f.indexOf(document.activeElement);
      if (!el.contains(document.activeElement) || (e.shiftKey ? i <= 0 : i === f.length - 1)) {
        e.preventDefault();
        (e.shiftKey ? f[f.length - 1] : f[0]).focus();
      }
      return;
    }
    // im Textfeld: nur Esc und Strg+S (Speichern). Esc schließt die Ansicht wie sonst auch (0.4.3) – mit
    // ungespeicherten Änderungen erst nach Rückfrage („Änderungen verwerfen?“)
    if (edit) {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') save();
      else if (e.key === 'Escape') close();
      else return;
      e.preventDefault(); e.stopPropagation();
      return;
    }
    if (e.target?.matches?.('input:not([type=range]), textarea')) return;
    if (e.key === 'Escape') close();
    else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'p') { if (printable(files[i])) printCur(); }
    else if (e.key.toLowerCase() === 't' && files[i]?.kind === 'image' && !e.ctrlKey && !e.metaKey) startText();
    // 1.0 A6: Video – Leertaste/K, ←/→, J/L steuern das Video (Blättern über die Knöpfe oder Wischen)
    else if (vctl?.video.isConnected && !(e.key === ' ' && e.target?.closest?.('button')) && vctl.key(e)) { e.stopPropagation(); return; }
    // 1.1 A5: in der Tabelle scrollen die Pfeile die Tabelle (Blättern über die Knöpfe)
    else if (e.key.startsWith('Arrow') && e.target?.closest?.('.ov-grid')) return;
    else if (e.key === 'ArrowLeft') step(-1);
    else if (e.key === 'ArrowRight') step(1);
    else return;
    e.preventDefault(); e.stopPropagation();
  }

  /// nach Löschen/Verschieben aus der Ansicht: Eintrag weg, das nächste zeigen (keins mehr: schließen)
  function remove(path) {
    const k = files.findIndex(f => f.path === path);
    if (k < 0) return;
    files.splice(k, 1);
    if (!files.length) return close();
    if (k < i) i--;
    if (i >= files.length) i = files.length - 1;
    render();
  }

  function init() {
    check(4);
    Api.listen('ext-open', () => check(2)).catch(() => {});
    Api.listen('fv-progress', onProgress).catch(() => {});
    document.addEventListener('visibilitychange', () => { if (!document.hidden) check(6); });
    addEventListener('focus', () => check(0));
  }

  return { init, check, close, openFiles, remove, isOpen: () => !!el, current: () => cur, startText,
    // Textdateien: bearbeiten (auch für Tests), Zustand
    edit: startEdit, save, editing: () => !!edit, dirty };
})();
