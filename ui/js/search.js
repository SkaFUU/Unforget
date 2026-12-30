// Suche und Filter in „Fotos“: freier Text (Datei, Ordner, Kamera, Person, Album/Ort, Jahr) und Filter
// (Personen, Zeitraum, Kamera, Foto/Video, Album bzw. Art, Standort). Die Zeitleiste zeigt dann nur die Treffer.
const Search = (() => {
  const { h } = Util;
  const q = { text: '', persons: [], from: null, to: null, camera: null, media: null, album: null, albumKind: null, gps: null, fav: false,
    byScore: Util.pref.get('searchByScore', true) };
  let panel, input, btn, facets = null, names = null, albums = null;

  const active = () => q.text.trim() || q.persons.length || q.from || q.to || q.camera || q.media || q.album || q.albumKind || q.gps != null || q.fav;
  const filterCount = () => q.persons.length + [q.fav, q.from || q.to, q.camera, q.media, q.album || q.albumKind, q.gps != null].filter(Boolean).length;
  const dayOf = v => v ? +v.replace(/-/g, '') : null;
  const dateVal = d => d ? `${String(d).slice(0, 4)}-${String(d).slice(4, 6)}-${String(d).slice(6, 8)}` : '';

  function apply() {
    Timeline.setQuery(active() ? { ...q } : null);
    const n = filterCount();
    btn.classList.toggle('on', n > 0);
    btn.querySelector('.n').textContent = n ? String(n) : '';
  }

  async function loadLists() {
    [facets, names, albums] = await Promise.all([
      Api.invoke('search_facets').catch(() => null),
      Api.invoke('people_names').catch(() => []),
      Api.invoke('albums_list').catch(() => null),
    ]);
  }

  // Filter als Chips unter der Kopfzeile (Stil 0.3; früher ein Formular, das die Fotos nach unten schob).
  // Ein Chip je Filter: Antippen öffnet die Auswahl; ein gesetzter Filter zeigt seinen Wert und ein ✕ zum Entfernen.
  // PC: immer sichtbar. Handy: mit „Filter“ ein-/ausblenden (dort auch die Stufe Tage/Monate/Jahre).
  async function renderPanel() {
    const phone = App.mobile;
    if (!phone) panel.hidden = false;
    if (panel.hidden) return;
    if (!facets) await loadLists();
    const set = (k, v) => { q[k] = v; apply(); renderPanel(); };
    const pick = (label, active, text, items, clear) => {
      const b = h('button', { class: 'chip' + (active ? ' on' : ''), 'aria-haspopup': 'menu', onclick: () => Util.menu(b, items(), null) },
        active ? text : label, active ? null : Util.icon('i-down', 'ic sm'));
      if (!active) return b;
      return h('span', { class: 'chip on chip-x' }, h('button', { class: 'chip-main', 'aria-haspopup': 'menu', onclick: e => Util.menu(e.currentTarget.parentNode, items()) }, text),
        h('button', { class: 'chip-clear', 'aria-label': T('{0} entfernen', label), onclick: clear }, Util.icon('i-close', 'ic sm')));
    };
    const item = (label, on, fn, sub) => ({ ic: on ? 'i-check' : null, label, sub, fn });
    const kinds = (albums?.kinds || []).filter(k => k.id !== 'none');
    const own = (albums?.albums || []).filter(a => a.kind === 'manual');
    const albumName = q.album ? (own.find(a => a.id === q.album)?.title || T('Ohne Titel')) : q.albumKind ? (() => { const k = kinds.find(x => x.id === q.albumKind); return k ? (k.custom ? k.plural : T(k.plural)) : ''; })() : '';
    const range = q.from || q.to;
    const fmtDay = d => { const s = dateVal(d); return s ? Util.fmtDate(new Date(s + 'T12:00:00')) : '…'; };
    // Zeitraum: kleines Fenster mit zwei Datumsfeldern (Jahre als Abkürzung)
    const pickRange = async () => {
      const from = h('input', { type: 'date', value: dateVal(q.from), min: dateVal(facets?.first_day), max: dateVal(facets?.last_day), 'aria-label': T('von') });
      const to = h('input', { type: 'date', value: dateVal(q.to), min: dateVal(facets?.first_day), max: dateVal(facets?.last_day), 'aria-label': T('bis') });
      const y0 = +(dateVal(facets?.first_day) || '').slice(0, 4), y1 = +(dateVal(facets?.last_day) || '').slice(0, 4);
      const years = y0 && y1 ? Array.from({ length: Math.min(12, y1 - y0 + 1) }, (_, i) => y1 - i) : [];
      const ok = await Ask.confirm(h('div', { class: 'sf-rangebox' }, h('b', {}, T('Zeitraum')),
        h('div', { class: 'row' }, from, '–', to),
        years.length ? h('div', { class: 'chips' }, years.map(y => h('button', { class: 'chip', onclick: () => { from.value = `${y}-01-01`; to.value = `${y}-12-31`; } }, String(y)))) : null), { ok: T('Übernehmen') });
      if (!ok) return;
      q.from = dayOf(from.value); q.to = dayOf(to.value);
      apply(); renderPanel();
    };
    const any = q.fav || q.persons.length || range || q.camera || q.media || q.album || q.albumKind || q.gps != null;
    const modeNames = { day: T('Tage'), month: T('Monate'), year: T('Jahre') };
    panel.replaceChildren(h('div', { class: 'sf-chips', role: 'toolbar', 'aria-label': T('Filter') },
      App.mobile && !Api.server ? null : h('button', { class: 'chip' + (q.fav ? ' on' : ''), 'aria-pressed': String(!!q.fav), onclick: () => set('fav', !q.fav) }, Util.icon('i-heart'), T('Favoriten')),
      // Personen: gewählte als eigene Chips, dazu „Person“
      ...q.persons.map(p => h('span', { class: 'chip on chip-x' }, h('span', { class: 'chip-main' }, p),
        h('button', { class: 'chip-clear', 'aria-label': T('{0} entfernen', p), onclick: () => set('persons', q.persons.filter(x => x !== p)) }, Util.icon('i-close', 'ic sm')))),
      (names || []).length ? pick(T('Person'), false, '', () => names.filter(([nm]) => !q.persons.includes(nm)).slice(0, 200).map(([nm, c]) => item(nm, false, () => set('persons', [...q.persons, nm]), String(c)))) : null,
      range ? h('span', { class: 'chip on chip-x' }, h('button', { class: 'chip-main', onclick: pickRange }, `${fmtDay(q.from)} – ${fmtDay(q.to)}`),
        h('button', { class: 'chip-clear', 'aria-label': T('{0} entfernen', T('Zeitraum')), onclick: () => { q.from = q.to = null; apply(); renderPanel(); } }, Util.icon('i-close', 'ic sm')))
        : h('button', { class: 'chip', onclick: pickRange }, T('Zeitraum'), Util.icon('i-down', 'ic sm')),
      pick(T('Art'), !!q.media, q.media === 'photo' ? T('Nur Fotos') : T('Nur Videos'), () => [
        item(T('Fotos und Videos'), !q.media, () => set('media', null)), item(T('Nur Fotos'), q.media === 'photo', () => set('media', 'photo')), item(T('Nur Videos'), q.media === 'video', () => set('media', 'video'))], () => set('media', null)),
      pick(T('Ort'), q.gps != null, q.gps ? T('mit Standort') : T('ohne Standort'), () => [
        item(T('egal'), q.gps == null, () => set('gps', null)), item(T('mit Standort'), q.gps === true, () => set('gps', true)), item(T('ohne Standort'), q.gps === false, () => set('gps', false))], () => set('gps', null)),
      (facets?.cameras || []).length ? pick(T('Kamera'), !!q.camera, q.camera, () => [item(T('egal'), !q.camera, () => set('camera', null)),
        ...facets.cameras.map(([c, cnt]) => item(c, q.camera === c, () => set('camera', c), String(cnt)))], () => set('camera', null)) : null,
      kinds.length || own.length ? pick(T('Album'), !!(q.album || q.albumKind), albumName, () => [
        item(T('egal'), !q.album && !q.albumKind, () => { q.album = q.albumKind = null; apply(); renderPanel(); }),
        ...kinds.map(k => item(k.custom ? k.plural : T(k.plural), q.albumKind === k.id, () => { q.album = null; q.albumKind = k.id; apply(); renderPanel(); })),
        own.length ? null : false,
        ...own.map(a => item(a.title || T('Ohne Titel'), q.album === a.id, () => { q.albumKind = null; q.album = a.id; apply(); renderPanel(); }))], () => { q.album = q.albumKind = null; apply(); renderPanel(); }) : null,
      // Handy: Stufe der Zeitleiste (am PC der Regler oben)
      phone ? pick(T('Ansicht'), false, '', () => ['day', 'month', 'year'].map(m => item(modeNames[m], Timeline.mode() === m, () => { Timeline.setMode(m); renderPanel(); }))) : null,
      phone ? h('button', { class: 'chip', onclick: () => Timeline.startSelect() }, Util.icon('i-check', 'ic sm'), T('Auswählen')) : null,
      any ? h('button', { class: 'txt', onclick: reset }, T('Zurücksetzen')) : null,
      Util.info(T('Die Suche findet Dateinamen, Ordner, Kamera, Personen, Alben/Orte und Jahre. Mehrere Wörter = alle müssen passen. Mit eingeschalteter Inhaltssuche auch, was auf dem Bild zu sehen ist (z. B. Traktor, Pferd, Schnee) – in vielen Sprachen.'))));
    // Zähler am Knopf „Filter“ (Handy)
    const cnt = (q.fav ? 1 : 0) + q.persons.length + (range ? 1 : 0) + (q.camera ? 1 : 0) + (q.media ? 1 : 0) + (q.album || q.albumKind ? 1 : 0) + (q.gps != null ? 1 : 0);
    const badge = btn?.querySelector('.n');
    if (badge) badge.textContent = cnt ? String(cnt) : '';
  }

  function reset() {
    Object.assign(q, { text: '', persons: [], from: null, to: null, camera: null, media: null, album: null, albumKind: null, gps: null, fav: false });
    input.value = '';
    apply();
    renderPanel();
  }

  function init() {
    panel = document.getElementById('tlFilters');
    input = document.getElementById('tlSearch');
    btn = document.getElementById('tlFilterBtn');
    const typed = Util.debounce(() => { q.text = input.value; apply(); }, 250);
    input.addEventListener('input', typed);
    // Inhaltssuche schon laden, solange getippt wird
    input.addEventListener('focus', () => { Api.invoke('search_warm').catch(() => {}); });
    input.addEventListener('keydown', e => { if (e.key === 'Escape') { input.value = ''; q.text = ''; apply(); input.blur(); } });
    btn.onclick = () => { panel.hidden = !panel.hidden; btn.setAttribute('aria-expanded', String(!panel.hidden)); if (!panel.hidden) { facets = null; renderPanel(); } };
    if (!App.mobile) { panel.hidden = false; setTimeout(renderPanel, 0); }
    // Reihenfolge der Treffer: beste zuerst (Abschnitte) oder nach Datum
    document.querySelectorAll('#tlOrder button').forEach(b => {
      b.onclick = () => { q.byScore = b.dataset.o === 'score'; Util.pref.set('searchByScore', q.byScore); apply(); };
    });
    // Strg+F = Suche
    document.addEventListener('keydown', e => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f' && App.view === 'photos') { e.preventDefault(); input.focus(); input.select(); }
    });
  }
  // von aussen: z. B. alle Fotos einer Person in der Zeitleiste
  function showPerson(name) {
    reset();
    q.persons = [name];
    apply();
  }
  function showFavs() { reset(); q.fav = true; apply(); }
  return { init, reset, showPerson, showFavs, relabel: () => renderPanel(), changed: () => { facets = null; renderPanel(); } };
})();
