// Eigene Kategorien fuer automatische Alben (wie in Sort My Pictures): Regeln wie „Fernreise: Urlaub ab 800 km“.
// Leere Felder = egal, die erste passende Kategorie gewinnt. Gespeichert als Einstellung customCats.
const Categories = (() => {
  const { h } = Util;
  const FROM = [['any', 'alle Ereignisse'], ['vac', 'Urlaube'], ['trip', 'Ausflüge'], ['work', 'Dienstreisen']];
  const WEEK = [['any', 'egal'], ['weekend', 'mit Wochenende (Sa/So)'], ['onlyweekend', 'nur am Wochenende'], ['workdays', 'nur Werktage (Mo–Fr)']];
  const PRESETS = [
    { name: 'Neue Kategorie', nameEn: 'New category' },
    { name: 'Fernreise', nameEn: 'Long-haul trip', from: 'vac', kmMin: 800, color: '#d6336c' },
    { name: 'Wochenendtrip', nameEn: 'Weekend trip', from: 'vac', daysMax: 3, week: 'weekend', color: '#7048e8' },
    { name: 'Skiurlaub', nameEn: 'Ski holiday', from: 'vac', months: '111000000011', color: '#1098ad' },
    { name: 'Sommerurlaub', nameEn: 'Summer holiday', from: 'vac', months: '000001110000', color: '#f59f00' },
    { name: 'Wanderungen', nameEn: 'Hikes', from: 'trip', week: 'weekend', kmMax: 150, color: '#5c940d' },
  ];
  const MONTHS = () => Array.from({ length: 12 }, (_, i) => new Date(2000, i, 1).toLocaleDateString(Util.locale(), { month: 'short' }).replace('.', ''));
  let box = null, zones = [], counts = {}, timer = 0;

  function newCat(p) {
    const { nameEn, ...rest } = p;
    const name = I18n.lang === 'en' ? nameEn : rest.name;
    return { id: Date.now().toString(36) + Math.random().toString(36).slice(2, 5), on: true, from: 'any', kmMin: '', kmMax: '',
      daysMin: '', daysMax: '', picsMin: '', week: 'any', months: '111111111111', zone: '', place: '', persons: '',
      color: '#f08c00', ...rest, name, folder: name };
  }
  const cats = () => (App.settings.customCats || []).map(c => ({ ...c }));
  async function save(list, redraw) {
    clearTimeout(timer);
    App.settings.customCats = list;
    const go = async () => {
      await Api.invoke('settings_set', { key: 'customCats', value: list }).catch(e => Ask.alert(String(e)));
      await loadCounts();
      if (redraw) draw(); else updateCounts();
    };
    if (redraw) await go(); else timer = setTimeout(go, 500);
  }
  async function loadCounts() {
    const a = await Api.invoke('albums_list').catch(() => null);
    counts = {};
    for (const x of a?.albums || []) if (x.auto_kind) counts[x.auto_kind] = (counts[x.auto_kind] || 0) + 1;
  }
  function updateCounts() {
    box?.querySelectorAll('.cat').forEach((el, i) => {
      const c = (App.settings.customCats || [])[i];
      const hint = el.querySelector('.cat-count');
      if (c && hint) hint.textContent = c.on === false ? T('ausgeschaltet') : T('{0} Ereignisse passen', counts['c:' + c.id] || 0);
    });
  }

  function draw() {
    if (!box) return;
    const list = cats();
    const commit = redraw => save(list.map(c => ({ ...c })), redraw);
    const mshort = MONTHS();
    const out = [h('div', { class: 'hint' }, T('Sortieren erkannte Ereignisse nach eigenen Regeln in eigene Ordner, z. B. „Fernreise: Urlaub ab 800 km“. Leere Felder = egal. Die erste passende Kategorie gewinnt.'))];
    list.forEach((c, i) => {
      const set = (k, v, redraw) => { c[k] = v; commit(redraw); };
      const num = (k, ph) => h('input', { type: 'number', min: 0, value: c[k] ?? '', placeholder: ph, oninput: e => set(k, e.target.value === '' ? '' : +e.target.value) });
      const sel = (k, opts) => h('select', { onchange: e => set(k, e.target.value) }, opts.map(([v, l]) => h('option', { value: v, selected: (c[k] || opts[0][0]) === v }, T(l))));
      const months = h('span', { class: 'months' }, mshort.map((m, mi) => h('label', {},
        h('input', { type: 'checkbox', checked: (c.months || '111111111111')[mi] === '1', onchange: e => {
          const a = [...(c.months || '111111111111')]; a[mi] = e.target.checked ? '1' : '0'; set('months', a.join(''));
        } }), m)));
      const zoneSel = h('select', { onchange: e => set('zone', e.target.value) }, h('option', { value: '' }, T('– egal –')),
        zones.map(z => h('option', { value: z.id, selected: c.zone === z.id }, `${z.name || T(MapView.ZONE_TYPES[z.type]?.[0] || z.type)} (${z.r} km)`)));
      out.push(h('div', { class: 'cat' + (c.on === false ? ' off' : '') },
        h('div', { class: 'cat-head' },
          h('input', { type: 'checkbox', checked: c.on !== false, title: T('Ein/aus'), onchange: e => set('on', e.target.checked, true) }),
          h('input', { type: 'color', value: c.color || '#f08c00', title: T('Farbe'), onchange: e => set('color', e.target.value, true) }),
          h('input', { type: 'text', class: 'cat-name', value: c.name, placeholder: T('Name'), oninput: e => { if (!c.folder || c.folder === c.name) c.folder = e.target.value; set('name', e.target.value); } }),
          h('button', { title: T('Nach oben (wird zuerst geprüft)'), disabled: i === 0, onclick: () => { [list[i - 1], list[i]] = [list[i], list[i - 1]]; commit(true); } }, '▲'),
          h('button', { title: T('Nach unten'), disabled: i === list.length - 1, onclick: () => { [list[i + 1], list[i]] = [list[i], list[i + 1]]; commit(true); } }, '▼'),
          h('button', { title: T('Löschen'), onclick: async () => { if (await Ask.confirm(T('Kategorie „{0}“ löschen?', c.name), { ok: T('Löschen'), danger: true })) { list.splice(i, 1); commit(true); } } }, Util.icon('i-close'))),
        h('div', { class: 'cat-grid' },
          h('label', {}, T('Gilt für')), sel('from', FROM),
          h('label', {}, T('Entfernung (km)')), h('span', { class: 'range' }, num('kmMin', T('ab')), '–', num('kmMax', T('bis'))),
          h('label', {}, T('Dauer (Tage)')), h('span', { class: 'range' }, num('daysMin', T('ab')), '–', num('daysMax', T('bis'))),
          h('label', {}, T('Mindestens Bilder')), num('picsMin', T('egal')),
          h('label', {}, T('Wochentage')), sel('week', WEEK),
          h('label', {}, T('Monate')), months,
          h('label', {}, T('Zone')), zoneSel,
          h('label', {}, T('Ort enthält')), h('input', { type: 'text', value: c.place || '', placeholder: T('egal'), oninput: e => set('place', e.target.value) }),
          h('label', {}, T('Personen')), h('input', { type: 'text', value: c.persons || '', placeholder: T('egal (kommagetrennt)'), oninput: e => set('persons', e.target.value) })),
        h('div', { class: 'hint cat-count' })));
    });
    const preset = h('select', {}, PRESETS.map((p, i) => h('option', { value: i }, I18n.lang === 'en' ? p.nameEn : p.name)));
    out.push(h('div', { class: 'row' }, preset, h('button', { onclick: () => {
      list.push(newCat(PRESETS[preset.value]));
      commit(true).then(() => { const el = box.querySelector('.cat:last-of-type .cat-name'); el?.focus(); el?.select(); });
    } }, '+ ' + T('Kategorie hinzufügen'))));
    box.replaceChildren(...out.flat(Infinity).filter(x => x != null && x !== false));
    updateCounts();
  }

  async function render(el) {
    box = el;
    draw();
    const [z] = await Promise.all([Api.invoke('map_zones').catch(() => null), loadCounts()]);
    zones = z?.zones || [];
    if (box === el) draw();
  }
  return { render };
})();
