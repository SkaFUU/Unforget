// Dateien von Fotos holen: im Standardprogramm oeffnen, in die Zwischenablage, als Kopie in einen Ordner,
// im Explorer zeigen. Geht fuer ein Foto (id) oder eine Auswahl (Liste von ids). Originale bleiben, wie sie sind.
const Files = (() => {
  const { h, pref } = Util;
  const dirName = p => p.replace(/[\\/]+$/, '').split(/[\\/]/).pop() || p;
  const list = x => Array.isArray(x) ? x : [x];
  const n = x => x.toLocaleString(Util.locale());
  const fail = e => Ask.alert(String(e));

  // Android: fremde Dateien aendern (drehen, loeschen, ordnen) und Dokumente lesen geht nur mit
  // „Zugriff auf alle Dateien“. Scheitert etwas daran, fragen und die Einstellungsseite oeffnen.
  const denied = msgs => App.mobile && msgs.some(m => /os error (1|13)\b|Permission denied|not permitted/i.test(m));
  async function askAccess() {
    if (await Api.invoke('files_access').catch(() => true)) return false;
    const ok = await Ask.confirm(T('Android lässt Unforget fremde Dateien nur lesen. Zum Drehen, Löschen und Ordnen von Fotos und zum Lesen von PDF- und Office-Dateien braucht Unforget „Zugriff auf alle Dateien“.\n\nDie Einstellung öffnet sich – dort Unforget erlauben und zurückkommen.'), { ok: T('Einstellung öffnen') });
    if (ok) await Api.invoke('files_access_request').catch(e => Api.log('access', String(e)));
    return ok;
  }

  let toastEl = null, toastT = 0;
  function toast(...kids) {
    toastEl?.remove();
    toastEl = h('div', { class: 'toast' }, ...kids);
    document.body.append(toastEl);
    clearTimeout(toastT);
    toastT = setTimeout(() => { toastEl?.remove(); toastEl = null; }, 6000);
  }
  // Fortschritt beim Kopieren vieler Dateien
  let busy = false;
  Api.listen('copy-progress', ([done, total]) => {
    if (!busy) return;
    toast(T('Kopiere {0} von {1} …', n(done), n(total)));
    clearTimeout(toastT);
  });

  // Browser (Server-Edition): die Datei in einem neuen Tab; einen Explorer gibt es dort nicht
  const open = id => Api.server ? window.open(Api.file(id), '_blank', 'noopener') : Api.invoke('open_external', { id }).catch(fail);
  const reveal = id => Api.server ? null : Api.invoke('show_in_folder', { id }).catch(fail);

  // 1.2.12 Server-Ansicht in der PC-App: Die Seite hat keine App-Rechte. Sie holt am Server einen Einmal-Schlüssel
  // (Rechte wie beim Herunterladen) und gibt ihn über eine Scheinadresse an die App; die App lädt die Originale in
  // einen Temp-Ordner, legt sie in die Zwischenablage und meldet sich über window.__ufCopy zurück.
  const APP = 'https://unforget-app.invalid/';
  const mb = b => n(Math.round(b / 1048576)) + ' MB';
  function copyToast(msg) {
    toast(msg, ' ', h('button', { class: 'link', onclick: () => { location.assign(APP + 'kopieren-stop'); } }, T('Abbrechen')));
    clearTimeout(toastT);
  }
  window.__ufCopy = st => {
    if (st.state === 'run') copyToast(st.totalBytes > 50 * 1048576 ? T('Kopiere {0} von {1} ({2} von {3}) …', n(st.done + 1), n(st.total), mb(st.bytes), mb(st.totalBytes)) : T('Kopiere {0} von {1} …', n(st.done + 1), n(st.total)));
    else if (st.state === 'ok') toast(st.failed ? T('{0} Dateien kopiert, {1} konnten nicht geholt werden.', n(st.n), n(st.failed))
      : st.n > 1 ? T('{0} Dateien kopiert – mit Strg+V in einen Ordner, eine Mail oder einen Chat einfügen.', n(st.n))
      : T('Datei kopiert – mit Strg+V in einen Ordner, eine Mail oder einen Chat einfügen.'));
    else if (st.state === 'cancel') toast(T('Kopieren abgebrochen.'));
    else { toastEl?.remove(); fail(st.msg || T('Kopieren in die Zwischenablage fehlgeschlagen')); }
  };
  async function srvClipboard(ids) {
    try {
      // eigene Adresse der Hülle (nicht Api.invoke: steht nicht in der Befehlsliste der Mitglieder; Rechte prüft der Server)
      const res = await fetch('api/copy_ticket', { method: 'POST', credentials: 'same-origin', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ ids }) });
      if (!res.ok) throw await res.text();
      const r = await res.json();
      copyToast(T('Hole {0} Dateien vom Server …', n(r.n)));
      location.assign(APP + 'kopieren?t=' + encodeURIComponent(r.t) + '&b=' + encodeURIComponent(new URL('./', location.href).href));
    } catch (e) { fail(e); }
  }

  async function clipboard(ids) {
    ids = list(ids);
    if (Api.server) return srvClipboard(ids);
    try {
      await Api.invoke('copy_clipboard', { ids });
      toast(ids.length > 1 ? T('{0} Dateien kopiert – mit Strg+V in einen Ordner, eine Mail oder einen Chat einfügen.', n(ids.length))
        : T('Datei kopiert – mit Strg+V in einen Ordner, eine Mail oder einen Chat einfügen.'));
    } catch (e) { fail(e); }
  }

  // ask: immer Ordner waehlen; sonst den zuletzt benutzten nehmen
  async function copyTo(ids, ask = true) {
    ids = list(ids);
    let dir = pref.get('copyDir', null);
    if (ask || !dir) {
      dir = await Api.pickFolder().catch(() => null);
      if (!dir) return;
      pref.set('copyDir', dir);
    }
    busy = true;
    if (ids.length > 1) toast(T('Kopiere {0} von {1} …', 0, n(ids.length)));
    try {
      const r = await Api.invoke('copy_to', { ids, dir });
      const name = dirName(dir);
      const msg = ids.length === 1
        ? (r.same ? T('Liegt schon in „{0}“.', name) : T('Kopiert nach „{0}“.', name))
        : T('{0} kopiert nach „{1}“.', n(r.copied), name) + (r.same ? ' ' + T('{0} lagen schon dort.', n(r.same)) : '');
      toast(msg, r.last && Api.can.reveal ? h('button', { onclick: () => Api.invoke('reveal_path', { path: r.last }) }, T('Im Ordner zeigen')) : null);
      if (r.failed.length) Ask.alert(T('{0} Dateien konnten nicht kopiert werden:', r.failed.length) + '\n' + r.failed.slice(0, 15).join('\n') + (r.failed.length > 15 ? '\n…' : ''));
    } catch (e) { fail(e); }
    busy = false;
  }

  // ---------- Favoriten ----------
  const favs = new Set();
  const isFav = id => favs.has(id);
  async function loadFavs() {
    const v = await Api.invoke('fav_list').catch(() => []);
    favs.clear();
    for (const id of v) favs.add(id);
    document.dispatchEvent(new Event('fav-changed'));
  }
  // alle schon Favoriten -> entfernen, sonst alle hinzufuegen
  async function toggleFav(ids) {
    ids = list(ids);
    const on = !ids.every(isFav);
    try { await Api.invoke('fav_set', { ids, on }); } catch (e) { return fail(e); }
    for (const id of ids) on ? favs.add(id) : favs.delete(id);
    document.dispatchEvent(new Event('fav-changed'));
    if (ids.length > 1) toast(on ? T('{0} Fotos zu den Favoriten hinzugefügt.', n(ids.length)) : T('{0} Fotos aus den Favoriten entfernt.', n(ids.length)));
  }

  // ---------- Loeschen: in den Papierkorb von Unforget (Werkzeuge → Papierkorb), mit Rueckgaengig ----------
  // Antwort: true, wenn geloescht wurde; what = 'doc' fuer Dokumente (nur andere Texte)
  async function remove(ids, what) {
    ids = list(ids);
    const doc = what === 'doc';
    const text = doc ? (ids.length === 1 ? T('Dieses Dokument löschen?') : T('{0} Dokumente löschen?', n(ids.length)))
      : ids.length === 1 ? T('Dieses Foto löschen?') : T('{0} Fotos löschen?', n(ids.length));
    if (!await Ask.confirm(h('div', {}, h('b', {}, text), h('p', { class: 'hint' },
      T('Die Dateien kommen in den Papierkorb von Unforget (Ordner „.unforget-papierkorb“ im selben Bibliotheksordner). Unter Werkzeuge → Papierkorb kannst du sie wiederherstellen oder endgültig löschen.'))),
      { ok: T('Löschen'), danger: true })) return false;
    let r;
    try { r = await Api.invoke('trash_delete', { ids }); } catch (e) { fail(e); return false; }
    if (r.done) toast(doc ? (r.done === 1 ? T('Dokument gelöscht.') : T('{0} Dokumente gelöscht.', n(r.done)))
      : r.done === 1 ? T('Foto gelöscht.') : T('{0} Fotos gelöscht.', n(r.done)), ' ',
      h('button', { onclick: async () => {
        toastEl?.remove();
        try { const b = await Api.invoke('trash_restore', { ids: null, batch: r.batch }); toast(T('{0} wiederhergestellt.', n(b.done))); } catch (e) { fail(e); }
      } }, T('Rückgängig')));
    if (r.failed.length && denied(r.failed) && await askAccess()) return r.done > 0;
    if (r.failed.length) Ask.alert(T('{0} Dateien konnten nicht gelöscht werden:', r.failed.length) + '\n' + r.failed.slice(0, 15).join('\n'));
    return r.done > 0;
  }

  // ---------- Bearbeiten ----------
  // Drehen: nur die EXIF-Ausrichtung (verlustfrei); Sicherung des Originals im Papierkorb
  async function rotate(ids, cw, quiet = false) {
    ids = list(ids);
    const failed = [];
    for (const id of ids) {
      try { await Api.invoke('edit_rotate', { id, cw }); Api.bump(id); } catch (e) { failed.push(String(e)); }
    }
    document.dispatchEvent(new CustomEvent('photos-edited', { detail: ids }));
    const ok = ids.length - failed.length;
    if (failed.length && denied(failed) && await askAccess()) return ok > 0;
    if (failed.length) Ask.alert(ids.length === 1 ? failed[0] : T('{0} Fotos konnten nicht gedreht werden:', failed.length) + '\n' + [...new Set(failed)].join('\n'));
    else if (!quiet) toast(ok === 1 ? T('Gedreht.') : T('{0} Fotos gedreht.', n(ok)), ' ',
      h('button', { onclick: () => { toastEl?.remove(); rotate(ids, !cw, true); } }, T('Rückgängig')));
    return ok > 0;
  }

  // Datum von Hand (nur in Unforget, die Dateien bleiben unveraendert)
  const pad = x => String(x).padStart(2, '0');
  const localInput = ms => { const d = new Date(ms); return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`; };
  // first: Datum des ersten Fotos (ms); fixed: hat schon eine Korrektur
  async function editDate(ids, first, fixed) {
    ids = list(ids);
    if (first == null) {
      const d = await Api.invoke('asset_detail', { id: ids[0], exif: false }).catch(() => null);
      if (!d) return false;
      first = d.taken_at;
      fixed = d.date_src === 'von Hand';
    }
    const many = ids.length > 1;
    const inp = h('input', { type: 'datetime-local', step: 1, value: localInput(first) });
    const shift = h('input', { type: 'checkbox', checked: true });
    const box = h('div', { class: 'date-edit' },
      h('b', {}, many ? T('Datum von {0} Fotos ändern', n(ids.length)) : T('Datum ändern')),
      h('p', { class: 'hint' }, T('Das Datum wird nur in Unforget geändert, die Dateien bleiben unverändert.')),
      inp,
      many ? h('label', { class: 'row' }, shift, ' ', T('Alle um denselben Abstand verschieben (die Abstände zwischen den Fotos bleiben)')) : null);
    setTimeout(() => inp.focus(), 50);
    const r = await Ask.confirm(box, { ok: T('Übernehmen'), extra: fixed ? [{ label: T('Korrektur entfernen'), value: 'clear' }] : [] });
    if (!r) return false;
    let args;
    if (r === 'clear') args = { ids, ms: null, shift: null };
    else {
      const ms = new Date(inp.value).getTime();
      if (!Number.isFinite(ms)) return false;
      args = many && shift.checked ? { ids, ms: null, shift: ms - first } : { ids, ms, shift: null };
    }
    try { await Api.invoke('date_fix', args); } catch (e) { fail(e); return false; }
    toast(r === 'clear' ? T('Wieder das Datum aus der Datei.') : many ? T('Datum von {0} Fotos geändert.', n(ids.length)) : T('Datum geändert.'));
    return true;
  }

  function toAlbum(ids, x, y) {
    ids = list(ids);
    Albums.addMenu(x, y, ids.length === 1 ? ids[0] : ids, title => title && ids.length > 1 && toast(T('{0} Fotos zum Album „{1}“ hinzugefügt.', n(ids.length), title)));
  }

  let menu = null;
  const closeMenu = () => { menu?.remove(); menu = null; };
  document.addEventListener('mousedown', e => { if (menu && !menu.contains(e.target)) closeMenu(); }, true);
  document.addEventListener('keydown', e => { if (menu && e.key === 'Escape') { closeMenu(); e.stopPropagation(); } }, true);

  // Menue fuer ein Foto oder eine Auswahl; doc = Dokumente (ohne Drehen, Alben, Favoriten)
  function showMenu(x, y, ids, more = [], doc = false) {
    closeMenu();
    ids = list(ids);
    const one = ids.length === 1;
    const last = pref.get('copyDir', null);
    // hint = sichtbare zweite Zeile (auch am Handy), tip = nur Maus-Hinweis (z. B. voller Pfad)
    const item = (label, fn, hint, tip) => h('button', { class: 'cm-item', title: tip || '', onclick: () => { closeMenu(); fn(); } },
      h('span', { class: 'cm-tx' }, h('b', {}, label), hint ? h('span', { class: 'cm-sub' }, hint) : null));
    const photo = !doc;
    // Handy und Browser (Server): kein Standardprogramm, keine Zwischenablage fuer Dateien, kein Explorer
    const pc = !App.mobile && !Api.server;
    menu = h('div', { class: 'ctxmenu' },
      one ? null : h('div', { class: 'cm-head' }, T('{0} ausgewählt', n(ids.length))),
      ...Share.appItems(ids).map(([l, fn, hint]) => item(l, fn, hint)),
      photo ? item(T('Auf Fernseher zeigen …'), () => Cast.pick(ids, 0), T('Über Google Cast, z. B. Chromecast oder Google TV')) : null,
      // Dokumente öffnet „Öffnen“ in Unforget (große Ansicht); hier das eigene Programm bzw. die Datei im Browser
      one && Api.can.open ? item(Api.can.share ? T('Öffnen mit …') : doc ? T('Mit Programm öffnen') : T('Öffnen'), () => open(ids[0])) : null,
      one && doc && Api.server ? item(T('Datei öffnen'), () => open(ids[0]), T('Im Browser öffnen bzw. herunterladen')) : null,
      Api.can.clipboard ? item(T('Kopieren (Strg+C)'), () => clipboard(ids)) : null,
      last ? item(T('Kopieren nach „{0}“', dirName(last)), () => copyTo(ids, false), null, last) : null,
      item(T('Kopieren nach …'), () => copyTo(ids, true)),
      photo ? item(ids.every(isFav) ? T('Aus den Favoriten entfernen') : T('Zu den Favoriten'), () => toggleFav(ids)) : null,
      photo ? item(T('Zu Album hinzufügen …'), () => toAlbum(ids, x, y)) : null,
      photo ? h('hr') : null,
      photo ? item(T('Nach links drehen'), () => rotate(ids, false), T('Nur die Ausrichtung in der Datei wird geändert – ohne Qualitätsverlust')) : null,
      photo ? item(T('Nach rechts drehen'), () => rotate(ids, true)) : null,
      photo ? item(T('Datum ändern …'), () => editDate(ids), T('Nur in Unforget, die Dateien bleiben unverändert')) : null,
      photo ? item(T('Drucken …'), () => Print.ids(ids), one ? null : T('Ein Foto je Seite; Videos werden übersprungen')) : null,
      one || doc || App.mobile ? null : item(T('Exportieren …'), () => Tools.exportIds(ids, T('{0} ausgewählte Fotos', n(ids.length))), T('Als Kopien in einen Ordner, auf Wunsch verkleinert')),
      h('hr'),
      one && pc ? item(T('Im Ordner zeigen'), () => reveal(ids[0])) : null,
      item(T('Löschen (Entf)'), () => remove(ids, doc ? 'doc' : undefined), T('In den Papierkorb von Unforget – lässt sich wiederherstellen')),
      more.length ? [h('hr'), more.map(([l, fn]) => item(l, fn))] : null);
    document.body.append(menu);
    // Handy: als Blatt von unten statt am Finger
    if (App.mobile) { menu.classList.add('sheetmenu'); return; }
    const r = menu.getBoundingClientRect();
    menu.style.left = Math.max(4, Math.min(x, innerWidth - r.width - 4)) + 'px';
    menu.style.top = Math.max(4, Math.min(y, innerHeight - r.height - 4)) + 'px';
  }

  // Allgemeines Menue (⋯-Knoepfe): items = [[Text, Funktion, Tooltip?] | 'hr' | null]; am Handy als Blatt von unten
  function popup(anchor, items) {
    closeMenu();
    const item = ([label, fn, hint]) => h('button', { class: 'cm-item', onclick: () => { closeMenu(); fn(); } },
      h('span', { class: 'cm-tx' }, h('b', {}, label), hint ? h('span', { class: 'cm-sub' }, hint) : null));
    menu = h('div', { class: 'ctxmenu' }, items.filter(Boolean).map(x => x === 'hr' ? h('hr') : item(x)));
    document.body.append(menu);
    if (App.mobile) { menu.classList.add('sheetmenu'); return; }
    const a = anchor.getBoundingClientRect(), r = menu.getBoundingClientRect();
    menu.style.left = Math.max(4, Math.min(a.right - r.width, innerWidth - r.width - 4)) + 'px';
    menu.style.top = Math.max(4, Math.min(a.bottom + 4, innerHeight - r.height - 4)) + 'px';
  }

  return { open, reveal, clipboard, copyTo, toAlbum, toast, menu: showMenu, popup, closeMenu, isFav, toggleFav, loadFavs, remove, rotate, editDate, askAccess, denied };
})();
