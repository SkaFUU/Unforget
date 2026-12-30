// Fremde Fotos, Videos und PDFs nur ansehen – sie kommen nicht in die Bibliothek:
// - „Öffnen mit“ (cmd/ext.rs): die Oberfläche fragt beim Start, wenn das Fenster wieder nach vorn kommt und
//   auf das Ereignis „ext-open“.
//   1.2.13 wie die Fotoanzeige von Windows: Bild sofort zeigen, danach den Ordner lesen (ext_dir) und darin
//   weiterblättern (Reihenfolge wie im Explorer), Bildleiste unten, Zoom, Info, Drehen, Entf, Strg+C, F11, F5.
// - 0.4 aus „Dateien“ (fview.rs), egal wo die Datei liegt: auf dem Gerät, auf einem Netzlaufwerk, am PC/Server oder auf
//   einem Handy. Wischen bzw. ←/→ zum vorigen/nächsten Foto oder Video des Ordners (Reihenfolge der Liste), nach unten
//   wischen bzw. Esc/Zurück schließt. Was woanders liegt, wird erst beim Anzeigen geholt (Fortschritt bei großen
//   Dateien), das nächste Bild vorab; Videos laufen in Stücken (Range) los. ⋯ = Aktionen von „Dateien“.
const ExtView = (() => {
  const { h, fmtBytes } = Util;
  const base = /Windows|Android/i.test(navigator.userAgent) ? 'http://uf.localhost/' : 'uf://localhost/';
  let el = null, files = [], i = 0, ops = null, cur = null;
  // „Öffnen mit“ im Ordner: { bin } (Laufwerk mit Papierkorb); Messwert „Bild da“ (Date.now) für Tests
  let dir = null, dirTok = 0, shownAt = 0;
  // 1.0 A6: Video-Steuerung (videoctl.js) des gerade gezeigten Videos; Vollbild (Android-App: über die App)
  let vctl = null, nfull = false;
  function stopVctl() {
    vctl?.detach(); vctl = null;
    if (nfull) { nfull = false; Api.invoke('video_fullscreen', { on: false, landscape: false }).catch(() => {}); }
  }
  async function full(v) {
    if (Api.can.fullscreen) {
      nfull = !nfull;
      await Api.invoke('video_fullscreen', { on: nfull, landscape: nfull && v.videoWidth > v.videoHeight }).catch(e => Api.log?.('extview', 'Vollbild: ' + e));
      return;
    }
    toggleFull();
  }
  // 1.2.13 F11: die ganze Ansicht im Vollbild (bleibt beim Blättern)
  async function toggleFull(on) {
    try {
      const is = !!document.fullscreenElement;
      if (on === undefined) on = !is;
      if (on && !is) await document.documentElement.requestFullscreen();
      else if (!on && is) await document.exitFullscreen();
    } catch { /* nicht möglich */ }
  }

  // Kennung je Pfad für die Fortschrittsanzeige (nie der Pfad selbst – am Server sehen Ereignisse alle Konten);
  // bleibt gleich, damit die WebView das Bild zwischenspeichern kann
  const keys = new Map();
  const kOf = p => { if (!keys.has(p)) keys.set(p, Math.random().toString(36).slice(2, 10)); return keys.get(p); };

  // Adressen je Herkunft: „Öffnen mit“ (Nummer) bzw. „Dateien“ (Pfad). v = Stand nach dem Drehen (neu laden)
  const vq = f => f.v ? `?v=${f.v}` : '';
  const url = {
    view: f => f.path != null ? Api.fview(f.path, f.size, f.mtime, kOf(f.path)) : `${base}extview/${f.id}${vq(f)}`,
    raw: f => f.path != null ? Api.fraw(f.path) : `${base}ext/${f.id}${vq(f)}`,
    page: (f, n) => f.path != null ? Api.fpage(f.path, f.size, f.mtime, n) : `${base}extpage/${f.id}/${n}`,
    thumb: f => f.path != null ? ops?.thumb?.(f) : `${base}extthumb/${f.id}${vq(f)}`,
  };
  const isExt = f => f && f.path == null;
  // Drehen, Löschen, Kopieren: nur am PC (am Handy ist die geöffnete Datei eine Kopie der App)
  const extAct = f => isExt(f) && Api.desktop;

  async function check(retries = 0) {
    // „Öffnen mit“ gibt es im Browser am Server nicht (A3: auch keine Abfrage)
    if (Api.server) return;
    let l = [];
    try { l = await Api.invoke('ext_take'); } catch { return; }
    if (l?.length) {
      files = l; ops = null; dir = null; i = l.length - 1; render();
      // eine Datei: danach (Bild steht schon) den Ordner dazuholen
      if (l.length === 1 && l[0].kind !== 'pdf') loadDir(l[0]);
      return;
    }
    // Android kopiert die Datei erst (grosse Videos) – kurz nachfragen
    if (retries > 0) setTimeout(() => check(retries - 1), 700);
  }

  // ---------- 1.2.13 Ordner der geöffneten Datei (nichts davon kommt in die Bibliothek) ----------
  const coll = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
  async function loadDir(f) {
    const tok = ++dirTok;
    // erst nach dem ersten Bild (sonst bremst ein großer Ordner bzw. ein Netzlaufwerk den Start)
    await new Promise(r => setTimeout(r, 0));
    let r;
    try { r = await Api.invoke('ext_dir', { id: f.id }); } catch (e) { Api.log?.('extview', 'Ordner: ' + e); return; }
    if (tok !== dirTok || !el || files[i] !== f) return;
    const list = r.items.sort((a, b) => coll.compare(a.name, b.name));
    const at = list.findIndex(x => x.id === f.id);
    if (at < 0) return;
    list[at] = Object.assign(f, list[at], { v: f.v });
    files = list; i = at; dir = { bin: r.bin };
    chrome();
    prefetch();
  }

  /// aus „Dateien“: list = [{ path, name, size, mtime, kind: image|video|pdf, remote }], at = Startnummer,
  /// o = { menu(f) -> Einträge für ⋯, thumb(f) -> Vorschaubild, del(f), info(f) }
  function openFiles(list, at, o) {
    files = list; i = Math.max(0, at); ops = o || null; dir = null; dirTok++;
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

  // nächstes und voriges Bild vorab holen (liegt es woanders, ist es beim Wischen schon da)
  let pre = [];
  function prefetch() {
    pre = [files[i + 1], files[i - 1]].filter(n => n && n.kind === 'image' && (n.size || 0) <= 40e6).map(n => { const im = new Image(); im.src = url.view(n); return im; });
  }

  // ---------- Textdateien (Nachtrag C): Festbreitenschrift, „Bearbeiten“ → Textfeld → „Speichern“ ----------
  // Kodierung/BOM/Zeilenenden bleiben (uf-core/textfile.rs); geänderte Datei seit dem Öffnen -> Frage
  let edit = null; // { ta, orig } bzw. { doc } (Word/odt, docview.js editor) solange bearbeitet wird
  const ENC = { utf8: 'UTF-8', utf8bom: 'UTF-8 (BOM)', cp1252: 'Windows-1252' };
  const textSub = f => [f.txt ? `${ENC[f.txt.enc] || f.txt.enc} · ${f.txt.mixed ? T('gemischte Zeilenenden') : f.txt.eol.toUpperCase()}` : '', f.size != null ? fmtBytes(f.size) : ''].filter(Boolean).join(' · ');
  const dirty = () => !!edit && (edit.doc ? edit.doc.dirty() : edit.ta.value !== edit.orig);
  // Browser: Tab neu laden oder schließen (auch der Sprung zur Anmeldung) fragt mit dem Fenster des Browsers nach
  if (Api.server) addEventListener('beforeunload', e => { if (dirty()) { e.preventDefault(); e.returnValue = ''; } });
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
    if (f?.kind === 'office') return startDoc(f);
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
    if (el && f?.kind === 'office') { fitKeyboard(); render(); return true; }
    if (el && f?.txt) el.querySelector('.xv-textw')?.replaceChildren(h('pre', { class: 'xv-pre', tabindex: '0' }, f.txt.text || ' '));
    paintTop();
    fitKeyboard();
    return true;
  }
  /// Datei inzwischen geändert bzw. nicht mehr da (r.gone: nur noch als Kopie)
  const askConflict = r => Ask.confirm(r.gone
    ? h('div', {}, h('b', {}, T('Die Datei ist nicht mehr da.')), h('p', { class: 'hint' }, T('Sie wurde inzwischen gelöscht oder umbenannt. Deine Änderungen sind noch offen und lassen sich als Kopie speichern.')))
    : h('div', {}, h('b', {}, T('Die Datei wurde inzwischen geändert.')), h('p', { class: 'hint' }, T('Überschreiben ersetzt die andere Änderung. Als Kopie bleiben beide erhalten.'))),
  { ok: T('Als Kopie speichern'), extra: r.gone ? [] : [{ label: T('Überschreiben'), value: 'force' }] });
  let saving = null; // läuft gerade (samt Rückfragen)
  const save = mode => (saving = doSave(mode).finally(() => { saving = null; }));
  /// vor dem Beenden der App: true = nichts offen, gespeichert oder verworfen
  async function mayQuit() {
    if (saving) await saving;
    if (!dirty()) return true;
    const me = edit;
    const c = await Ask.confirm(h('div', {}, h('b', {}, T('Änderungen speichern?')), h('p', { class: 'hint' }, T('„{0}“ hat ungespeicherte Änderungen. Beim Beenden gehen sie sonst verloren.', files[i].name))),
      { ok: T('Speichern'), extra: [{ label: T('Verwerfen'), value: 'drop', danger: true }] });
    if (c !== true) return c === 'drop';
    if (edit === me) await save();
    return !dirty();
  }
  async function doSave(mode = 'replace') {
    const f = files[i];
    if (!edit || !f) return;
    if (edit.doc) return saveDoc(mode);
    const text = edit.ta.value;
    const b = el.querySelector('.xv-save');
    if (b) b.disabled = true;
    try {
      const r = await Api.invoke('ft_save', { path: f.path, text, size: f.txt.size ?? f.size, mtime: f.txt.mtime ?? f.mtime, mode });
      if (r.conflict) {
        const c = await askConflict(r);
        if (c === 'force') return doSave('force');
        if (c === true) return doSave('copy');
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
  // ---------- Word/odt bearbeiten: Stand merken (fd_stat), Bytes holen, im Rahmen bearbeiten, speichern (fd_save) ----------
  const docEditable = f => f?.kind === 'office' && !!ops && f.path != null && DocView.canEdit(f.name);
  /// Stand der Datei: gibt es eine Sicherung („Original wiederherstellen“ im ⋯-Menü)?
  function docStat(f) {
    if (!docEditable(f) || !f.writable) return;
    Api.invoke('fd_stat', { path: f.path }).then(s => { f.backup = s.backup; if (files[i] === f && !edit) paintTop(); }).catch(() => {});
  }
  async function startDoc(f) {
    if (edit || busy || !docEditable(f) || !f.shown) return;
    busy = true;
    let s;
    try { s = await Api.invoke('fd_stat', { path: f.path }); } catch (e) { busy = false; return Ask.alert(errMsg(e)); }
    busy = false;
    if (files[i] !== f || edit || !el) return;
    if (s.size > DocView.EDIT_MAX) return Ask.alert(T('Die Datei ist zu groß zum Bearbeiten ({0}).', fmtBytes(s.size)));
    const me = { stamp: s, ready: false, busy: false };
    const mine = fn => (...a) => { if (edit === me) fn(...a); };
    me.doc = DocView.editor({ url: url.raw(f), name: f.name, pw: f.pw, size: s.size }, {
      onReady: mine(() => { me.ready = true; paintTop(); }), onChange: mine(() => paintTop()), onKey: mine(() => save()),
      onFail: mine(() => { me.ready = false; paintTop(); }),
    });
    edit = me;
    el.querySelector('.xv-stage').replaceChildren(me.doc.box);
    el.classList.add('editing');
    paintTop();
    fitKeyboard();
  }
  async function saveDoc(mode) {
    const f = files[i], me = edit;
    if (me.busy || !me.ready) return;
    if (me.doc.only()) mode = 'copy';
    if (mode === 'replace' && !me.doc.dirty()) return stopEdit(false);
    me.busy = me.doc.box.inert = true; // während des Speicherns nichts ändern
    paintTop();
    const end = () => { me.busy = me.doc.box.inert = false; if (edit === me) paintTop(); };
    try {
      const data = await DocView.b64(await me.doc.data());
      const r = await Api.invoke('fd_save', { path: f.path, data, size: me.stamp.size, mtime: me.stamp.mtime, mode });
      end();
      if (r.conflict) {
        const c = await askConflict(r);
        if (edit === me && (c === true || c === 'force')) return saveDoc(c === true ? 'copy' : 'force');
        return;
      }
      f.size = r.size; f.mtime = r.mtime;
      if (mode === 'copy') { f.path = r.path; f.name = r.path.split(/[\\/]/).pop(); f.backup = ''; Files.toast(T('Als Kopie gespeichert: {0}', f.name)); }
      else Files.toast(T('Gespeichert.'));
      if (edit === me) await stopEdit(false);
    } catch (e) { end(); Ask.alert(errMsg(e)); }
  }
  async function restoreDoc(f) {
    const orig = f.backup === 'orig';
    if (!await Ask.confirm(h('div', {}, h('b', {}, orig ? T('Original wiederherstellen?') : T('Bearbeitete Fassung zurückholen?')), h('p', { class: 'hint' }, T('Die jetzige Fassung wird aufgehoben und lässt sich 30 Tage lang zurückholen.'))), { ok: T('Wiederherstellen') })) return;
    try {
      const s = await Api.invoke('fd_stat', { path: f.path });
      const r = s.backup === f.backup ? await Api.invoke('fd_restore', { path: f.path, size: s.size, mtime: s.mtime }) : { conflict: true };
      if (r.conflict) { docStat(f); return Ask.alert(r.gone ? T('Die Datei ist nicht mehr da.') : T('Die Datei wurde inzwischen geändert.')); }
      f.size = r.size; f.mtime = r.mtime;
      Files.toast(T('Wiederhergestellt.'));
      if (files[i] === f && !edit) render();
    } catch (e) { Ask.alert(errMsg(e)); }
  }
  const menuOf = f => [
    ...(docEditable(f) && f.backup ? [{ ic: 'i-undo', label: f.backup === 'orig' ? T('Original wiederherstellen') : T('Bearbeitete Fassung zurückholen'), fn: () => restoreDoc(f) }] : []),
    ...(ops ? ops.menu(f) : isExt(f) ? extMenu(f) : []),
  ];
  function docActs() {
    const { doc, ready, busy: b } = edit, c = doc.can(), off = !ready || b, only = !!doc.only();
    const ib = (ic, label, on, fn, cls = '') => { const x = Util.ibtn(ic, label, fn); x.disabled = off || !on; if (cls) x.classList.add(cls); return x; };
    return [
      ib('i-undo', T('Rückgängig'), c.undo, () => doc.undo()), ib('i-undo', T('Wiederholen'), c.redo, () => doc.redo(), 'xv-redo'),
      h('button', { class: 'xv-tbtn', disabled: b, onclick: () => stopEdit() }, T('Abbrechen')),
      h('button', { class: 'xv-tbtn primary xv-save', disabled: off || (only && !doc.dirty()), onclick: () => save() }, b ? T('Speichert …') : only ? T('Als Kopie speichern') : T('Speichern')),
      only ? '' : ib('i-more', T('Weitere Aktionen'), true, e => Util.menu(e.currentTarget, [{ ic: 'i-copy', label: T('Als Kopie speichern'), fn: () => save('copy') }]), 'xv-more'),
    ].filter(Boolean);
  }
  // Kopfzeile je nach Zustand: ansehen (Bearbeiten, ⋯) bzw. bearbeiten (Abbrechen, Speichern)
  function paintTop() {
    const f = files[i], box = el?.querySelector('.xv-acts');
    if (!box || !f) return;
    if (edit?.doc) return box.replaceChildren(...docActs());
    if (edit) {
      box.replaceChildren(h('button', { class: 'xv-tbtn', onclick: () => stopEdit() }, T('Abbrechen')), h('button', { class: 'xv-tbtn primary xv-save', onclick: () => save() }, T('Speichern')));
      return;
    }
    const kids = [];
    // 0.4.2 „Text“ (wie Lens) bei Bildern
    if (f.kind === 'image') kids.push(h('button', { class: 'xv-tbtn xv-textbtn', title: T('Text aus dem Foto kopieren (T)'), onclick: startText }, Util.icon('i-textscan', 'ic sm'), h('span', {}, T('Text'))));
    // 1.2 P13 Drucken (auch als Standardprogramm geöffnet); am Handy nur Dateien dieses Handys
    if (printable(f)) kids.push(h('button', { class: 'xv-tbtn xv-printbtn', title: T('Drucken (Strg+P)'), onclick: () => printCur() }, Util.icon('i-print', 'ic sm'), h('span', {}, T('Drucken'))));
    if ((f.kind === 'text' && ops) || docEditable(f)) {
      const ro = !f.writable;
      kids.push(h('button', { class: 'xv-tbtn xv-edit-btn', hidden: f.kind === 'text' ? !f.txt : !f.shown, disabled: ro, title: ro ? T('Kein Schreibrecht in diesem Ordner – nur ansehen.') : T('Bearbeiten'), onclick: startEdit }, Util.icon('i-pen', 'ic sm'), h('span', {}, T('Bearbeiten'))));
      if (ro) kids.push(h('span', { class: 'xv-ro hint' }, T('nur lesen')));
    }
    // 1.2.13 „Öffnen mit“: Info und ⋯ (Drehen, Kopieren, Im Explorer zeigen, Drucken, Löschen)
    if (isExt(f) && f.kind !== 'pdf') kids.push(Util.ibtn('i-info', T('Info (I)'), toggleInfo));
    if (menuOf(f).length) { const more = Util.ibtn('i-more', T('Weitere Aktionen'), e => Util.menu(e.currentTarget, menuOf(f))); more.classList.add('xv-more'); more.setAttribute('aria-haspopup', 'menu'); kids.push(more); }
    box.replaceChildren(...kids);
  }
  // Handy: der Druckdienst braucht eine Datei auf dem Handy (nicht PC/Server, Netzlaufwerk, anderes Handy)
  const printable = f => f?.kind === 'image' && !(Api.can.printNative && (f.remote || (f.path != null && !f.path.startsWith('/'))));
  function printCur() {
    const f = files[i];
    if (!printable(f)) return;
    Print.file(url.view(f), f.path != null ? { paths: [f.path] } : { ext: [f.id] }, f.name);
  }

  // ---------- 1.2.13 Aktionen für „Öffnen mit“ ----------
  const errMsg = e => I18n.msg(String(e).replace(/^Error:\s*/, ''));
  function extMenu(f) {
    if (!Api.desktop) return [];
    const photo = f.kind === 'image' || f.kind === 'video';
    return [
      photo ? { ic: 'i-rotl', label: T('Nach links drehen'), fn: () => rotate(false) } : null,
      photo ? { ic: 'i-rotr', label: T('Nach rechts drehen (Strg+R)'), fn: () => rotate(true) } : null,
      { ic: 'i-copy', label: T('Kopieren (Strg+C)'), fn: copyCur },
      Api.desktop ? { ic: 'i-folders', label: T('Im Explorer zeigen'), fn: () => Api.invoke('ext_reveal', { id: f.id }).catch(e => Ask.alert(errMsg(e))) } : null,
      printable(f) ? { ic: 'i-print', label: T('Drucken (Strg+P)'), fn: printCur } : null,
      { ic: 'i-trash', label: T('Löschen (Entf)'), danger: true, fn: delCur },
    ].filter(Boolean);
  }
  let busy = false;
  async function rotate(cw) {
    const f = files[i];
    if (!extAct(f) || busy || !(f.kind === 'image' || f.kind === 'video')) return;
    busy = true;
    try {
      const asset = await Api.invoke('ext_rotate', { id: f.id, cw });
      // Datei gehört zur Bibliothek: Kachel und Ansicht dort neu laden (wie Files.rotate)
      if (asset != null) { Api.bump(asset); document.dispatchEvent(new CustomEvent('photos-edited', { detail: [asset] })); }
      f.v = (f.v || 0) + 1;
      if (files[i] === f) render();
      refreshStrip();
    } catch (e) { Ask.alert(errMsg(e)); } finally { busy = false; }
  }
  async function copyCur() {
    const f = files[i];
    if (!extAct(f)) return;
    try { await Api.invoke('ext_copy', { id: f.id }); Files.toast(T('In die Zwischenablage kopiert – im Explorer mit Strg+V einfügen.')); }
    catch (e) { Ask.alert(errMsg(e)); }
  }
  async function delCur() {
    const f = files[i];
    if (!f) return;
    if (!isExt(f)) { if (ops?.del) ops.del(f); return; }
    if (!extAct(f)) return;
    if (busy) return;
    // je Datei fragen (PDF, mehrere Dateien, Ordner noch nicht gelesen); unbekannt = vorsichtig „endgültig“
    const bin = await Api.invoke('ext_bin', { id: f.id }).catch(() => false);
    const ok = await Ask.confirm(h('div', {}, h('b', {}, f.name),
      h('p', {}, bin ? T('In den Papierkorb verschieben?') : T('Dieses Laufwerk hat keinen Papierkorb. Die Datei wird endgültig gelöscht.'))),
    { ok: bin ? T('Löschen') : T('Endgültig löschen'), danger: true });
    if (!ok) return;
    busy = true;
    try {
      const trashed = await Api.invoke('ext_trash', { id: f.id });
      busy = false;
      removeAt(files.indexOf(f));
      Files.toast(trashed ? T('In den Papierkorb verschoben.') : T('Gelöscht.'));
    } catch (e) { busy = false; Ask.alert(errMsg(e)); }
  }

  // ---------- 1.2.13 Info (I): Aufnahme, Kamera, Auflösung, Größe, Ort – direkt aus der Datei ----------
  let infoOn = false;
  function toggleInfo() {
    const f = files[i];
    if (!isExt(f)) { if (ops?.info) ops.info(f); return; }
    infoOn = !infoOn;
    Util.pref.set('extInfo', infoOn);
    paintInfo();
  }
  async function paintInfo() {
    el?.querySelector('.xv-info')?.remove();
    const f = files[i];
    if (!el || !infoOn || !isExt(f) || f.kind === 'pdf') return;
    const box = h('aside', { class: 'xv-info', 'aria-label': T('Info') },
      h('div', { class: 'xv-info-h' }, h('b', {}, T('Info')), Util.ibtn('i-close', T('Schließen'), toggleInfo)),
      h('div', { class: 'xv-info-b' }, h('span', { class: 'spin' })));
    el.append(box);
    let r;
    try { r = f.info && f.info.v === f.v ? f.info : (f.info = { ...await Api.invoke('ext_info', { id: f.id }), v: f.v }); }
    catch (e) { box.querySelector('.xv-info-b').replaceChildren(h('p', { class: 'hint' }, errMsg(e))); return; }
    if (files[i] !== f || !box.isConnected) return;
    const row = (k, v) => v ? h('div', { class: 'xv-info-r' }, h('span', { class: 'hint' }, k), h('span', {}, v)) : null;
    const mp = r.w && r.h ? `${r.w} × ${r.h}` + (r.w * r.h >= 1e6 ? ` (${(r.w * r.h / 1e6).toLocaleString(Util.locale(), { maximumFractionDigits: 1 })} MP)` : '') : '';
    const place = r.lat != null ? (r.place || Util.fmtCoord(r.lat, r.lon)) : '';
    box.querySelector('.xv-info-b').replaceChildren(...[
      row(T('Aufgenommen'), r.taken ? Util.fmtDateTime(new Date(r.taken)) : T('unbekannt')),
      row(T('Kamera'), r.camera),
      row(T('Auflösung'), mp),
      row(T('Dauer'), r.duration_ms ? Util.fmtDuration(r.duration_ms) : ''),
      row(T('Größe'), fmtBytes(r.size)),
      row(T('Ort'), place),
      row(T('Geändert'), r.mtime ? Util.fmtDateTime(new Date(r.mtime)) : ''),
      row(T('Ordner'), r.folder),
    ].filter(Boolean));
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
    stopShow();
    el.classList.add('texting');
    TextGrab.start({
      mount: el,
      imgRect,
      run: rect => Api.invoke('fv_text', f.path != null ? { path: f.path, size: f.size, mtime: f.mtime, rect } : { ext: f.id, rect }),
      wheel: e => zoomAt(e.clientX, e.clientY, z.s * Math.exp(-e.deltaY * 0.0022)),
      dblclick: e => dbl(e),
      onEnd: () => el?.classList.remove('texting'),
    });
  }

  // ---------- 1.2.13 Zoom: Strg+Rad, +/−, Doppelklick (Einpassen ↔ 100 %), gezoomt mit der Maus verschieben ----------
  let z = { s: 1, x: 0, y: 0 };
  const zoomed = () => z.s > 1.01;
  const imgW = () => el?.querySelector('.xv-imgw');
  function applyZoom() {
    const w = imgW();
    if (!w) return;
    w.style.transform = zoomed() ? `translate(${z.x}px,${z.y}px) scale(${z.s})` : '';
    el.classList.toggle('zoomed', zoomed());
  }
  function zoomAt(cx, cy, ns) {
    const w = imgW(), img = w?.querySelector('img.xv-img');
    if (!w || !img?.naturalWidth) return;
    // höchstens 4× die volle Auflösung, mindestens 8× Einpassen
    const max = Math.max(8, 4 * img.naturalWidth / Math.max(1, img.clientWidth));
    ns = Math.max(1, Math.min(max, ns));
    if (ns > 1.01) stopShow();
    const r = el.querySelector('.xv-stage').getBoundingClientRect();
    const px = cx - r.left, py = cy - r.top;
    z.x = px - (px - z.x) * ns / z.s;
    z.y = py - (py - z.y) * ns / z.s;
    z.s = ns;
    if (ns <= 1.001) z = { s: 1, x: 0, y: 0 };
    applyZoom();
  }
  const resetZoom = () => { z = { s: 1, x: 0, y: 0 }; applyZoom(); };
  // Doppelklick: eingepasst -> 100 % (kleine Bilder: doppelt), gezoomt -> einpassen
  function dbl(e) {
    const img = el?.querySelector('img.xv-img');
    if (!img?.naturalWidth) return;
    if (zoomed()) return resetZoom();
    const s100 = img.naturalWidth / Math.max(1, img.clientWidth);
    zoomAt(e.clientX, e.clientY, s100 > 1.05 ? s100 : 2);
  }
  function zoomKey(k) {
    const r = el.querySelector('.xv-stage').getBoundingClientRect();
    if (k === 0) resetZoom(); else zoomAt(r.left + r.width / 2, r.top + r.height / 2, z.s * (k > 0 ? 1.25 : 0.8));
  }
  function panDrag(wrap) {
    let d = null;
    wrap.addEventListener('pointerdown', e => {
      if (!zoomed() || e.button !== 0 || e.pointerType === 'touch') return;
      d = { x: e.clientX - z.x, y: e.clientY - z.y, id: e.pointerId };
      wrap.setPointerCapture(e.pointerId);
      wrap.classList.add('panning');
      e.preventDefault();
    });
    wrap.addEventListener('pointermove', e => { if (d && e.pointerId === d.id) { z.x = e.clientX - d.x; z.y = e.clientY - d.y; applyZoom(); } });
    const up = e => { if (d && e.pointerId === d.id) { d = null; wrap.classList.remove('panning'); } };
    wrap.addEventListener('pointerup', up);
    wrap.addEventListener('pointercancel', up);
  }

  // 1.4 zwei Finger (Handy; die Seite selbst zoomt nicht mehr): Bild per transform, PDF-Seiten breiter, Text größer.
  // Gilt nur für die offene Datei – render() baut die Ansicht neu, damit ist der Zoom beim Schließen/Blättern weg.
  let pz = 1; // Zoom von PDF und Text (--z an der Bühne)
  function pinchZoom(stage, kind) {
    pz = 1;
    let p = null, pan = null;
    const at = t => ({ x: (t[0].clientX + t[1].clientX) / 2, y: (t[0].clientY + t[1].clientY) / 2, d: Math.max(1, Math.hypot(t[0].clientX - t[1].clientX, t[0].clientY - t[1].clientY)) });
    const box = () => kind === 'text' ? stage.querySelector('.xv-pre, .xv-ta') : stage;
    const start = e => {
      p = pan = null;
      if (e.touches.length === 2) {
        const c = stage.firstElementChild, b = box(), r = b?.getBoundingClientRect();
        if (!b) return;
        p = { ...at(e.touches), z: kind === 'image' ? z.s : pz, b, r, l: b.scrollLeft, t: b.scrollTop };
        if (kind === 'image') imgW()?.classList.add('panning');
        else if (c) c.style.transform = ''; // angefangenes Wischen zurück
      } else if (e.touches.length === 1 && kind === 'image' && zoomed()) {
        pan = { x: e.touches[0].clientX - z.x, y: e.touches[0].clientY - z.y };
        imgW()?.classList.add('panning');
      }
    };
    stage.addEventListener('touchstart', start, { passive: true });
    stage.addEventListener('touchmove', e => {
      if (p && e.touches.length === 2) {
        e.preventDefault();
        const n = at(e.touches);
        if (kind === 'image') {
          zoomAt(n.x, n.y, p.z * n.d / p.d);
          if (zoomed()) { z.x += n.x - p.x; z.y += n.y - p.y; applyZoom(); }
          p.x = n.x; p.y = n.y;
          return;
        }
        pz = Math.max(1, Math.min(5, p.z * n.d / p.d));
        stage.style.setProperty('--z', pz);
        const k = pz / p.z;
        p.b.scrollLeft = (p.l + p.x - p.r.left) * k - (n.x - p.r.left);
        p.b.scrollTop = (p.t + p.y - p.r.top) * k - (n.y - p.r.top);
      } else if (pan && e.touches.length === 1) {
        e.preventDefault();
        z.x = e.touches[0].clientX - pan.x; z.y = e.touches[0].clientY - pan.y;
        applyZoom();
      }
    }, { passive: false });
    const end = e => { imgW()?.classList.remove('panning'); start(e); };
    stage.addEventListener('touchend', end);
    stage.addEventListener('touchcancel', end);
  }

  // ---------- 1.2.13 Diashow (F5): alle 4 s weiter, Videos bis zum Ende; am Ende von vorn ----------
  let show = null;
  const SHOW_MS = 4000;
  function startShow() {
    if (files.length < 2 && files[0]?.kind !== 'video') return;
    stopShow();
    show = { t: 0 };
    el?.classList.add('show');
    toggleFull(true);
    showNext();
    Files.toast(T('Diashow – Esc beendet'));
  }
  function showNext() {
    if (!show) return;
    clearTimeout(show.t);
    const f = files[i];
    // render() startet showNext() selbst – hier nicht nochmal (sonst zwei Wächter am Video, doppelter Schritt)
    const go = () => { if (!show) return; if (!step(1)) { i = -1; step(1); } };
    if (f?.kind === 'video') { const v = el?.querySelector('video'); if (v) { v.addEventListener('ended', go, { once: true }); return; } }
    show.t = setTimeout(go, SHOW_MS);
  }
  function stopShow() {
    if (!show) return;
    clearTimeout(show.t);
    show = null;
    el?.classList.remove('show');
  }

  // ---------- 1.2.13 Bildleiste unten: Vorschaubilder des Ordners (nur die sichtbaren laden), Klick springt hin ----------
  const TW = 68; // Breite je Bild inkl. Abstand (app.css .xv-strip)
  let strip = null, stripOn = Util.pref.get('extStrip', true);
  const stripWanted = () => files.length > 1 && (isExt(files[i]) || !!ops?.thumb) && !App.mobile;
  function buildStrip() {
    const inner = h('div', { class: 'xv-strip-in' });
    const s = h('div', { class: 'xv-strip', role: 'listbox', 'aria-label': T('Bildleiste') }, inner);
    s.addEventListener('scroll', () => paintStrip(), { passive: true });
    // Rad in der Leiste: waagrecht schieben (nicht blättern)
    s.addEventListener('wheel', e => { e.stopPropagation(); if (!e.ctrlKey) { e.preventDefault(); s.scrollLeft += e.deltaY || e.deltaX; } }, { passive: false });
    s._in = inner;
    return s;
  }
  function paintStrip(center = false) {
    if (!strip?.isConnected) return;
    const inner = strip._in, W = strip.clientWidth;
    inner.style.width = `${files.length * TW}px`;
    if (center) strip.scrollLeft = Math.max(0, i * TW - (W - TW) / 2);
    const a = Math.max(0, Math.floor(strip.scrollLeft / TW) - 4), b = Math.min(files.length, Math.ceil((strip.scrollLeft + W) / TW) + 4);
    const have = new Map([...inner.children].map(c => [c._f, c]));
    const want = new Set();
    for (let k = a; k < b; k++) {
      const f = files[k];
      want.add(f);
      let c = have.get(f);
      if (!c) {
        const src = url.thumb(f);
        // ohne Vorschaubild (Dokumente, Text …): die Endung statt eines leeren Kästchens
        const ext = () => h('span', { class: 'xv-th-ext' }, (/\.([^.\\/]{1,5})$/.exec(f.name || '')?.[1] || '').toUpperCase());
        c = h('button', { class: 'xv-th' + (f.kind === 'video' ? ' vid' : ''), title: f.name, role: 'option', tabindex: '-1', onclick: () => jump(files.indexOf(f)) },
          src ? h('img', { src, alt: '', loading: 'lazy', draggable: 'false', onerror: e => e.target.replaceWith(ext()) }) : ext());
        c._f = f;
        inner.append(c);
      }
      c.style.left = `${k * TW}px`;
      c.classList.toggle('on', k === i);
      c.setAttribute('aria-selected', String(k === i));
    }
    for (const [f, c] of have) if (!want.has(f)) c.remove();
  }
  function refreshStrip() {
    if (!strip) return;
    strip._in.replaceChildren();
    paintStrip();
  }
  function placeStrip() {
    if (!el) return;
    const on = stripOn && stripWanted();
    if (!on) { strip?.remove(); return; }
    if (!strip) strip = buildStrip();
    if (!strip.isConnected) el.querySelector('.xv-stage').after(strip);
    paintStrip(true);
  }
  function toggleStrip() {
    stripOn = !stripOn;
    Util.pref.set('extStrip', stripOn);
    placeStrip();
    paintStripBtn();
  }
  function paintStripBtn() {
    const b = el?.querySelector('.xv-stripbtn');
    if (!b) return;
    b.hidden = !stripWanted();
    b.classList.toggle('on', stripOn);
    b.setAttribute('aria-pressed', String(stripOn));
  }
  function jump(k) {
    if (k < 0 || k >= files.length || k === i) return;
    if (dirty()) return;
    i = k; render();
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
      v.addEventListener('loadeddata', () => { shownAt = Date.now(); }, { once: true });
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
    // 1.4: Word, Excel, PowerPoint, OpenDocument, RTF – OpenDocument.core (docview.js) rechnet in der Seite
    if (f.kind === 'office') {
      shownAt = Date.now();
      f.shown = false;
      docStat(f);
      return DocView.mount({ url: url.raw(f), name: f.name }, {
        hint: () => ops ? h('p', { class: 'hint' }, T('Über ⋯ → „Öffnen mit …“ geht es mit einer anderen App.')) : null,
        onSwipe: d => { if (!zoomed() && !edit) step(d); },
        onShown: pw => { f.pw = pw; f.shown = true; if (files[i] === f && !edit) paintTop(); },
      });
    }
    const wrap = h('div', { class: 'xv-imgw' });
    const img = h('img', { class: 'xv-img', alt: '', draggable: 'false' });
    // am Rahmen, nicht am Bild: beim Verschieben fängt der Rahmen den Zeiger (setPointerCapture)
    wrap.addEventListener('dblclick', dbl);
    const pg = progress(f);
    img.onload = () => { shownAt = Date.now(); progDone(); prefetch(); };
    img.onerror = () => { progDone(); img.replaceWith(h('div', { class: 'xv-msg' }, T('Diese Datei lässt sich nicht anzeigen.'))); };
    img.src = url.view(f);
    wrap.append(img, pg);
    panDrag(wrap);
    return wrap;
  }

  const sub = f => [f.pages > 1 ? T('{0} Seiten', f.pages) : '', f.size ? fmtBytes(f.size) : ''].filter(Boolean).join(' · ');

  // Zähler, Pfeile und Bildleiste nach dem Blättern bzw. wenn der Ordner dazukommt
  function chrome() {
    if (!el) return;
    const c = el.querySelector('.xv-count');
    c.hidden = files.length <= 1;
    c.textContent = `${i + 1} / ${files.length}`;
    const [p, n] = [el.querySelector('.xv-nav.prev'), el.querySelector('.xv-nav.next')];
    p.hidden = n.hidden = files.length <= 1;
    p.disabled = i === 0; n.disabled = i === files.length - 1;
    placeStrip();
    paintStripBtn();
  }

  function render() {
    const f = files[i];
    if (!f) return close();
    TextGrab.stop();
    progDone();
    // laufendes Video anhalten, bevor das nächste kommt
    el?.querySelector('video')?.pause();
    stopVctl();
    el?.remove();
    z = { s: 1, x: 0, y: 0 };
    cur = f;
    edit = null;
    const media = f.kind === 'image' || f.kind === 'video';
    const stage = h('div', { class: 'xv-stage' + (f.kind === 'pdf' ? ' pdf' : f.kind === 'text' ? ' text' : f.kind === 'office' ? ' office' : '') }, body(f));
    const nav = (d, ic, label) => h('button', { class: 'xv-nav ' + (d < 0 ? 'prev' : 'next'), title: label, 'aria-label': label, onclick: () => step(d) }, Util.icon(ic));
    el = h('div', { id: 'extView', class: 'xv' + (ops ? ' fm' : '') + (f.kind === 'text' ? ' textmode' : '') + (show ? ' show' : ''), role: 'dialog', 'aria-label': f.name },
      h('div', { class: 'xv-top' },
        h('button', { class: 'xv-x', title: T('Schließen (Esc)'), 'aria-label': T('Schließen (Esc)'), onclick: () => close() }, Util.icon('i-close')),
        h('div', { class: 'xv-title' }, h('b', {}, f.name), h('span', { class: 'hint' }, f.kind === 'text' ? textSub(f) : sub(f))),
        h('span', { class: 'xv-count' }),
        App.mobile ? null : h('button', { class: 'xv-stripbtn', title: T('Bildleiste ein/aus'), 'aria-label': T('Bildleiste ein/aus'), onclick: toggleStrip }, Util.icon('i-rows')),
        h('div', { class: 'xv-acts' })),
      stage,
      nav(-1, 'i-back', T('Voriges')), nav(1, 'i-fwd', T('Nächstes')),
      ops ? null : h('div', { class: 'xv-note' }, T('Nur angesehen – nicht in deiner Bibliothek.')));
    if (f.kind !== 'text') swipe(stage);
    if (f.kind === 'image' || f.kind === 'pdf' || f.kind === 'text') pinchZoom(stage, f.kind); else pz = 1;
    // 1.2.13 Mausrad: ohne Strg blättern, mit Strg zoomen (nur Bilder/Videos – PDF und Tabellen scrollen)
    if (media) stage.addEventListener('wheel', wheel, { passive: false });
    // 1.2.10: als Standardprogramm geöffnet, während die Server-Ansicht darüber liegt → sonst sähe man nur den Kopf
    // (der Rest des Fensters gehört der Server-Ansicht). Kurz zu „Dieses Gerät“, nicht gespeichert.
    if (typeof ServerUI !== 'undefined') ServerUI.reveal();
    document.body.append(el);
    chrome();
    paintTop();
    if (infoOn) paintInfo();
    if (show) showNext();
    removeEventListener('keydown', key, true);
    addEventListener('keydown', key, true);
  }

  let wheelAt = 0;
  function wheel(e) {
    if (e.target.closest?.('.vc-bar')) return;
    e.preventDefault();
    if (e.ctrlKey || e.metaKey) { if (files[i]?.kind === 'image') zoomAt(e.clientX, e.clientY, z.s * Math.exp(-e.deltaY * 0.0022)); return; }
    // ein Rastschritt = ein Bild (Touchpads liefern viele kleine Schritte)
    const now = performance.now();
    if (now - wheelAt < 180 || Math.abs(e.deltaY) < 4) return;
    wheelAt = now;
    step(e.deltaY > 0 ? 1 : -1);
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
      if (edit || zoomed() || pz > 1.02 || e.touches.length !== 1) return;
      const t = e.touches[0];
      // Bedienleiste eines Videos (unten) nicht als Wischen nehmen (1.0 A6: eigene Leiste .vc-bar)
      // 1.4: Reiter der Tabellenblätter nicht als Wischen; im Dokument selbst (Rahmen) meldet docview.js das Wischen
      if (e.target.closest?.('.vc-bar, .dvw-tabs')) return;
      t0 = { x: t.clientX, y: t.clientY, top: stage.scrollTop };
    }, { passive: true });
    const atTop = () => stage.scrollTop <= 0;
    const mayPage = () => true;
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
    stopShow();
    TextGrab.stop();
    removeEventListener('keydown', key, true);
    progDone();
    el?.querySelector('video')?.pause();
    stopVctl();
    if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
    el?.remove();
    el = null;
    strip?.remove();
    strip = null;
    files = [];
    ops = null;
    dir = null;
    dirTok++;
    cur = null;
    pre = [];
  }
  function key(e) {
    if (!el || TextGrab.active()) return;
    // Esc hat schon eine Ebene darüber geschlossen (Menü, Fenster – util.js closeTop läuft vorher)
    if (e.key === 'Escape' && e.defaultPrevented) return;
    // offenes ⋯-Menü: Esc schließt nur das Menü (nicht die Ansicht dahinter)
    if (document.querySelector('.ctxmenu')) { if (e.key === 'Escape') { Util.closeMenu(); e.preventDefault(); e.stopPropagation(); } return; }
    if (document.querySelector('.ask-back')) return;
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
    const f = files[i], k = e.key, ctrl = e.ctrlKey || e.metaKey, lk = k.toLowerCase();
    const media = f?.kind === 'image' || f?.kind === 'video';
    // Diashow: jede Taste außer F5/F11 beendet sie (Esc nur das)
    if (show && k !== 'F11' && k !== 'F5') { stopShow(); if (k === 'Escape') { toggleFull(false); e.preventDefault(); e.stopPropagation(); return; } }
    if (k === 'Escape') { if (zoomed()) resetZoom(); else if (document.fullscreenElement) toggleFull(false); else close(); }
    else if (k === 'F11') toggleFull();
    else if (k === 'F5') { if (show) stopShow(); else if (media) startShow(); }
    else if (ctrl && lk === 'p') { if (printable(f)) printCur(); }
    else if (ctrl && lk === 'r') { if (extAct(f)) rotate(!e.shiftKey); }
    else if (ctrl && lk === 'c') { if (window.getSelection()?.toString()) return; if (extAct(f)) copyCur(); else return; }
    else if (k === 'Delete') delCur();
    else if (lk === 'i' && !ctrl && (isExt(f) || ops?.info)) toggleInfo();
    else if (f?.kind === 'image' && (k === '+' || k === '=' || k === '-' || (k === '0' && ctrl))) zoomKey(k === '0' ? 0 : k === '-' ? -1 : 1);
    else if (lk === 't' && f?.kind === 'image' && !ctrl) startText();
    // 1.0 A6: Video – Leertaste/K, ←/→, J/L steuern das Video (Blättern über die Knöpfe oder Wischen)
    else if (vctl?.video.isConnected && !(k === ' ' && e.target?.closest?.('button')) && vctl.key(e)) { e.stopPropagation(); return; }
    else if (k === 'ArrowLeft') step(-1);
    else if (k === 'ArrowRight') step(1);
    else if (k === 'Home' && files.length > 1 && media) jump(0);
    else if (k === 'End' && files.length > 1 && media) jump(files.length - 1);
    else if (ctrl && (k === 'F5' || lk === 'r')) { /* Neu laden der Seite nie aus der Ansicht */ }
    else return;
    e.preventDefault(); e.stopPropagation();
  }

  function removeAt(k) {
    if (k < 0) return;
    files.splice(k, 1);
    if (!files.length) return close();
    if (k < i) i--;
    if (i >= files.length) i = files.length - 1;
    strip?._in.replaceChildren();
    render();
  }
  /// nach Löschen/Verschieben aus der Ansicht: Eintrag weg, das nächste zeigen (keins mehr: schließen)
  function remove(path) { removeAt(files.findIndex(f => f.path === path)); }

  function init() {
    infoOn = !!Util.pref.get('extInfo', false);
    check(4);
    Api.listen('ext-open', () => check(2)).catch(() => {});
    Api.listen('fv-progress', onProgress).catch(() => {});
    document.addEventListener('visibilitychange', () => { if (!document.hidden) check(6); });
    addEventListener('focus', () => check(0));
  }

  return { init, check, close, mayQuit, openFiles, remove, isOpen: () => !!el, current: () => cur, startText,
    // Textdateien: bearbeiten (auch für Tests), Zustand
    edit: startEdit, save, editing: () => !!edit, dirty,
    // 1.2.13 Tests: Ordner, Stelle, Zoom, Zeitpunkt „Bild da“
    state: () => ({ n: files.length, i, name: files[i]?.name, zoom: z.s, strip: !!strip?.isConnected, info: !!el?.querySelector('.xv-info'), show: !!show, shownAt, bin: dir?.bin }) };
})();
