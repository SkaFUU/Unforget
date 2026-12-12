// PC und Browser: Bibliotheken wählen – EIN Umschalter oben in der Seitenleiste (früher eine Chip-Zeile in fünf Ansichten).
// „Alle Bibliotheken“ · „Dieser PC“ · eigene (z. B. „NAS“) · je Handy. Mehrfachauswahl, gemerkt lokal (Einstellung
// libSel, nie abgeglichen). Gefiltert wird im Kern (libraries.rs), alle Ansichten gleich.
// Verwalten (Name, Ordner, löschen) öffnet sich aus dem Umschalter und aus „Ordner“. „Dieser PC“ und je Handy
// (Sicherungsordner) entstehen von selbst. Ab 0.4 zeigt derselbe Platz „verbunden mit Server …“.
const Libraries = (() => {
  const { h } = Util;
  let libs = [], selected = [];
  const n = x => (x || 0).toLocaleString(Util.locale());
  const UNC = String.raw`\\nas\fotos`;
  const name = l => l.kind === 'pc' ? (Api.server ? T('Dieser Server') : T('Dieser PC')) : l.name;
  const icon = l => l.kind === 'phone' ? 'i-phone' : l.kind === 'pc' ? (Api.server ? 'i-disk' : 'i-pc') : 'i-folders';
  const shown = () => libs.filter(l => l.kind !== 'pc' || l.count > 0);

  // der Kern filtert selbst (Einstellung libSel); die Zeitleiste braucht keine Ordnerliste
  const dirs = () => null;

  async function load() {
    if (App.mobile && !Api.server) return;
    const r = await Api.invoke('libraries_list').catch(e => { Api.log('libraries', String(e)); return null; });
    if (!r) return;
    libs = r.libs;
    selected = r.selected.filter(k => libs.some(l => l.key === k));
    render();
  }

  function render() {
    const b = document.getElementById('libSw');
    if (!b) return;
    const list = shown();
    // nur zeigen, wenn es etwas zu wählen gibt
    b.hidden = App.mobile || list.length < 2;
    if (b.hidden) return;
    const sel = list.filter(l => selected.includes(l.key));
    const label = !sel.length ? T('Alle Bibliotheken') : sel.length === 1 ? name(sel[0]) : T('{0} Bibliotheken', sel.length);
    b.querySelector('span').textContent = label;
    b.querySelector('use').setAttribute('href', '#' + (sel.length === 1 ? icon(sel[0]) : Api.server ? 'i-disk' : 'i-pc'));
    b.title = T('Welche Bibliotheken gezeigt werden') + (sel.length > 1 ? '\n' + sel.map(name).join(', ') : '');
    b.classList.toggle('on', !!sel.length);
    b.onclick = () => openMenu(b);
  }

  // Menü am Umschalter: „Alle“, dann je Bibliothek ein Haken (Mehrfachauswahl), unten „verwalten“
  let menu = null;
  const closeMenu = () => { menu?.remove(); menu = null; document.getElementById('libSw')?.setAttribute('aria-expanded', 'false'); };
  document.addEventListener('mousedown', e => { if (menu && !menu.contains(e.target) && !e.target.closest?.('#libSw')) closeMenu(); }, true);
  document.addEventListener('keydown', e => { if (e.key === 'Escape' && menu) { closeMenu(); document.getElementById('libSw')?.focus(); } });
  function openMenu(anchor) {
    if (menu) return closeMenu();
    const draw = () => {
      const row = (key, ic, text, sub, on, off) => h('button', { class: 'cm-item' + (off ? ' offl' : ''), role: 'menuitemcheckbox', 'aria-checked': String(on),
        onclick: () => { key == null ? choose([]) : toggle(key); draw(); } },
        Util.icon(ic), h('b', {}, text), sub != null ? h('span', { class: 'hint' }, sub) : null,
        h('span', { class: 'cm-check' }, on ? Util.icon('i-check') : null));
      menu.replaceChildren(
        row(null, Api.server ? 'i-disk' : 'i-pc', T('Alle Bibliotheken'), null, !selected.length),
        h('hr'),
        ...shown().map(l => row(l.key, icon(l), name(l), n(l.count) + (l.online ? '' : ' · ' + T('nicht erreichbar')), selected.includes(l.key), !l.online)),
        h('hr'),
        h('button', { class: 'cm-item', role: 'menuitem', onclick: () => { closeMenu(); manage(); } }, Util.icon('i-settings'), h('b', {}, T('Bibliotheken verwalten …'))));
    };
    menu = h('div', { class: 'ctxmenu lib-menu', role: 'menu' });
    draw();
    document.body.append(menu);
    const r = anchor.getBoundingClientRect();
    menu.style.left = r.left + 'px';
    menu.style.top = r.bottom + 4 + 'px';
    menu.style.width = Math.max(260, r.width) + 'px';
    anchor.setAttribute('aria-expanded', 'true');
    menu.querySelector('button')?.focus();
  }

  function toggle(key) {
    const s = selected.includes(key) ? selected.filter(k => k !== key) : [...selected, key];
    // alle gewählt = wie „Alle“
    choose(s.length === shown().length ? [] : s);
  }
  async function choose(keys) {
    selected = keys;
    render();
    await Api.invoke('libraries_select', { keys }).catch(e => Ask.alert(T(String(e))));
    refreshViews();
  }
  function refreshViews() {
    Timeline.rescope();
    for (const m of [typeof MapView !== 'undefined' && MapView, typeof Docs !== 'undefined' && Docs, typeof People !== 'undefined' && People, typeof Albums !== 'undefined' && Albums]) {
      try { m?.changed?.(); } catch (e) { Api.log('libraries', String(e)); }
    }
  }

  // Verwalten: eigene Bibliotheken (Name, Ordner, löschen); automatische nur zur Info
  async function manage() {
    await load();
    const close = () => back.remove();
    const box = h('div', { class: 'lib-list' });
    const draw = () => box.replaceChildren(
      h('div', { class: 'list' }, libs.filter(l => l.kind !== 'custom').map(l => h('div', { class: 'li' }, Util.icon(icon(l)),
        h('div', { class: 'grow' }, h('b', {}, name(l)), ' ', h('span', { class: 'hint' }, n(l.count)),
          h('div', { class: 'sub' }, l.kind === 'pc' ? T('Alle Ordner, die zu keiner anderen Bibliothek gehören.') : T('Sicherungsordner dieses Handys (von selbst).')))))),
      ...libs.filter(l => l.kind === 'custom').map(l => edit(l, draw)),
      h('div', { class: 'row' }, h('button', { onclick: () => edit(null, draw, true) }, Util.icon('i-plus'), ' ', T('Neue Bibliothek …'))));
    draw();
    const back = h('div', { class: 'ask-back', onmousedown: e => { if (e.target === back) close(); } },
      h('div', { class: 'ask wide lib-dialog' },
        h('div', { class: 'ask-text' }, h('b', {}, T('Bibliotheken')),
          h('p', { class: 'hint' }, T('Eine Bibliothek ist eine Gruppe von Ordnern, z. B. alles auf dem NAS. Was gezeigt wird, wählst du oben links.'), ' ',
            Util.info(T('Jede Datei gehört zur Bibliothek mit dem genauesten Ordner – so erscheint nichts doppelt.'))), box),
        h('div', { class: 'ask-btns' }, h('button', { class: 'primary', onclick: close }, T('Fertig')))));
    document.body.append(back);
    Ask.modal(back); back.addEventListener('keydown', e => { if (e.key === 'Escape') { e.stopPropagation(); back.remove(); } });
  }

  // eine eigene Bibliothek bearbeiten (oder neu anlegen)
  function edit(l, redraw, isNew = false) {
    if (isNew) {
      Ask.prompt(T('Name der Bibliothek'), 'NAS').then(async nm => {
        if (!nm?.trim()) return;
        try { await Api.invoke('library_save', { id: null, name: nm.trim(), dirs: [] }); await load(); redraw(); } catch (e) { Ask.alert(T(String(e))); }
      });
      return null;
    }
    const save = async (nm, dirs) => {
      try { await Api.invoke('library_save', { id: +l.key.slice(4), name: nm, dirs }); await load(); redraw(); } catch (e) { Ask.alert(T(String(e))); }
    };
    const input = h('input', { type: 'text', value: l.name, 'aria-label': T('Name der Bibliothek'), onchange: e => save(e.target.value, l.dirs) });
    return h('div', { class: 'lib-item card' },
      h('div', { class: 'row' }, input, l.online ? null : h('span', { class: 'hint warn' }, T('gerade nicht erreichbar'))),
      ...l.dirs.map(d => h('div', { class: 'lib-dir' }, Util.icon('i-folders'), h('span', { class: 'grow' }, h('b', {}, Util.baseName(d)), h('div', { class: 'hint' }, d)),
        Util.ibtn('i-close', T('Ordner aus der Bibliothek nehmen (die Dateien bleiben)'), () => save(l.name, l.dirs.filter(x => x !== d)), 'plain'))),
      l.dirs.length ? null : h('p', { class: 'hint' }, T('Noch kein Ordner.')),
      h('div', { class: 'row' },
        h('button', { onclick: async () => { const d = await Api.pickFolder(); if (d) save(l.name, [...l.dirs, d]); } }, T('Ordner hinzufügen …')),
        Api.server ? null : h('button', { title: T('z. B. {0}', UNC), onclick: async () => {
          const d = await Ask.prompt(T('Netzwerkpfad (z. B. {0})', UNC));
          if (d?.trim()) save(l.name, [...l.dirs, d.trim()]);
        } }, T('Netzwerkpfad …')),
        h('div', { class: 'grow' }),
        h('button', { class: 'danger', onclick: async () => {
          if (!await Ask.confirm(T('Bibliothek „{0}“ löschen? Sie wird nur aus Unforget entfernt – die Ordner und Dateien bleiben, „Dieser PC“ zeigt sie dann.', l.name), { ok: T('Löschen'), danger: true })) return;
          await Api.invoke('library_delete', { id: +l.key.slice(4) }).catch(e => Ask.alert(T(String(e))));
          selected = selected.filter(k => k !== l.key);
          await Api.invoke('libraries_select', { keys: selected }).catch(() => {});
          await load(); redraw(); refreshViews();
        } }, T('Löschen'))));
  }

  // Name der Bibliothek, zu der ein Ordner gehört (für „Ordner“): die mit dem genauesten Ordner
  function ofPath(path) {
    const p = String(path || '').toLowerCase().replace(/[\\/]+$/, '');
    let best = null, len = -1;
    for (const l of libs) for (const d of l.dirs || []) {
      const x = d.toLowerCase().replace(/[\\/]+$/, '');
      if ((p === x || p.startsWith(x + '\\') || p.startsWith(x + '/')) && x.length > len) { best = l; len = x.length; }
    }
    return best ? { name: name(best), icon: icon(best), kind: best.kind } : null;
  }

  Api.listen('libraries-changed', () => load());
  return { load, dirs, manage, ofPath, changed: load, redraw: () => { if (libs.length) render(); }, place: () => {} };
})();
