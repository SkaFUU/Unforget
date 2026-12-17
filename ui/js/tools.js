// Werkzeuge: Ordnen (Kopieren, Verschieben, in der Bibliothek umsortieren – nach Mustern wie in Sort My Pictures),
// Export (Kopien, auf Wunsch verkleinert) und Verlauf (Zuruecknehmen). Die Arbeit macht Rust (organize.rs);
// hier nur Einstellungen, Vorschau, Rueckfragen und Fortschritt.
const Tools = (() => {
  const { h, pref } = Util;
  const nf = n => (n || 0).toLocaleString(Util.locale());
  let tab = pref.get('toolsTab', 'organize');
  let cfg = null, scope = 'all', given = null, pv = null, pvErr = null, pvBusy = false, seq = 0;
  let task = null, lastResult = null, journals = null;
  let exp = null;

  const en = () => I18n.lang === 'en';
  function defaults() {
    const e = en();
    return { mode: 'copy', target: '', month: true, monthTpl: '{YYYY}/{MM}_{MMMM}', fileTpl: '{DD}_{hh}-{mm}-{ss}',
      events: true, eventTpl: e ? '{YYYY}/{CAT}/{MM}_{MMMM}_{PLACE}' : '{YYYY}/{KAT}/{MM}_{MMMM}_{ORT}',
      persons: false, personTpl: e ? 'People/{PERSON}/{YYYY}/{MM}_{MMMM}' : 'Personen/{PERSON}/{YYYY}/{MM}_{MMMM}',
      rules: 'Screenshot => Screenshots\n-WA0 => WhatsApp', rulesTpl: e ? '{YYYY}/{RULE}' : '{YYYY}/{REGEL}', rulesExcl: true,
      lowerExt: true, photoWord: e ? 'Photos' : 'Fotos', videoWord: 'Videos', months: e ? 'en' : 'de-AT',
      vacFolder: e ? 'Holidays' : 'Urlaube', tripFolder: e ? 'Day trips' : 'Ausflüge', workFolder: e ? 'Business trips' : 'Dienstreisen',
      area: 'photos', docDirTpl: e ? '{YYYY}/{TYPES}' : '{YYYY}/{ARTEN}', docFileTpl: e ? '{YYYY}-{MM}-{DD} {TYPE} {SENDER}' : '{YYYY}-{MM}-{DD} {ART} {ABSENDER}' };
  }
  const docs = () => cfg.area === 'documents';
  // Auswahl aus den Dokumenten nur beim Ordnen (Export ist nur fuer Fotos)
  const docScope = () => docs() && tab === 'organize';
  const load = () => { if (!cfg) cfg = { ...defaults(), ...(App.settings.organize || {}) }; };
  const save = Util.debounce(() => Api.invoke('settings_set', { key: 'organize', value: cfg }).catch(() => {}), 500);

  // Welche Fotos: alle, die aktuelle Suche in „Fotos“ oder eine mitgegebene Auswahl (Album, Person)
  function scopeIds() {
    if (scope === 'given' && given) return given.ids;
    if (docScope()) { const d = Docs.current(); return scope === 'docs' && d.filtered ? d.ids : null; }
    if (scope === 'search') { const c = Timeline.current(); return c.query ? c.data.ids : null; }
    return null;
  }
  function scopeSelect(onchange) {
    if (docScope()) {
      const d = Docs.current();
      const opts = [['all', T('Alle Dokumente')]];
      if (d.filtered) opts.push(['docs', T('Aktuelle Auswahl in „Dokumente“ ({0})', nf(d.ids.length))]);
      if (given?.docs) opts.push(['given', `${given.label} (${nf(given.ids.length)})`]);
      if (!opts.some(o => o[0] === scope)) scope = 'all';
      return h('select', { onchange: e => { scope = e.target.value; onchange(); } },
        opts.map(([v, l]) => h('option', { value: v, selected: v === scope }, l)));
    }
    const c = Timeline.current();
    const opts = [['all', T('Alle Fotos der Bibliothek')]];
    if (c.query) opts.push(['search', T('Aktuelle Suche in „Fotos“ ({0})', nf(c.data.ids.length))]);
    if (given && !given.docs) opts.push(['given', `${given.label} (${nf(given.ids.length)})`]);
    if (!opts.some(o => o[0] === scope)) scope = 'all';
    return h('select', { onchange: e => { scope = e.target.value; onchange(); } },
      opts.map(([v, l]) => h('option', { value: v, selected: v === scope }, l)));
  }

  // Kein Menüpunkt „Werkzeuge“ mehr: Ordnen, Exportieren und Verlauf sind Seiten von „Ordner“ (mit Zurück-Pfeil),
  // der Papierkorb ist ein eigener Bereich (App.view „trash“).
  const inTrash = () => App.view === 'trash';
  const sec = () => document.getElementById(inTrash() ? 'v-trash' : 'v-tools');
  const TITLES = { organize: 'Ordnen', export: 'Exportieren', history: 'Verlauf', trash: 'Papierkorb', dups: 'Doppelte Dateien' };
  function render() {
    if (App.view !== 'tools' && !inTrash()) return;
    load();
    if (inTrash()) tab = 'trash'; else if (tab === 'trash') tab = 'organize';
    const s = sec();
    const body = h('div', { class: 'scroll pad tools-body' });
    s.replaceChildren(h('header', { class: 'vbar' },
      inTrash() ? null : Util.ibtn('i-back', T('Zurück zu „Ordner“'), () => App.show('folders'), 'plain'),
      h('h1', {}, T(TITLES[tab]))), body, h('div', { id: 'taskBox' }));
    if (tab === 'organize') renderOrganize(body);
    else if (tab === 'export') renderExport(body);
    else if (tab === 'trash') renderTrash(body);
    else if (tab === 'dups') renderDups(body);
    else renderHistory(body);
    progress();
  }

  // ---------- Ordnen ----------
  const MODES = [
    ['copy', 'Kopieren', 'Kopien in einen Zielordner. Die Originale bleiben unverändert.'],
    ['move', 'Verschieben', 'In einen Zielordner verschieben. Jedes Original wird erst entfernt, wenn die Datei am Ziel vollständig angekommen und geprüft ist – auf demselben Laufwerk wird nur umbenannt.'],
    ['inplace', 'In der Bibliothek umsortieren', 'Die Fotos bleiben in ihrem Bibliotheksordner und werden dort in die neue Ordnerstruktur gebracht (nur umbenannt, nichts gelöscht). Duplikate kommen in „_Duplikate“.'],
  ];

  function text(key, attrs = {}) {
    return h('input', { type: 'text', value: cfg[key], spellcheck: 'false', ...attrs, oninput: e => { cfg[key] = e.target.value; changed(); } });
  }
  function check(key, label, rerender = false) {
    return h('label', { class: 'opt' }, h('input', { type: 'checkbox', checked: !!cfg[key], onchange: e => { cfg[key] = e.target.checked; changed(); if (rerender) render(); } }), label);
  }
  function row(label, ...kids) { return h('div', { class: 'org-row' }, h('span', { class: 'fl' }, label), h('div', { class: 'org-in' }, ...kids)); }
  const ph = s => h('div', { class: 'hint org-ph' }, s);

  const changed = () => { save(); schedule(); };
  const schedule = Util.debounce(() => preview(), 400);

  async function pickTarget(key, obj, after) {
    const p = await Api.pickFolder().catch(() => null);
    if (!p) return;
    obj[key] = p;
    after();
  }

  // ---------- Vorlagen: setzen dieselben Felder; „Eigenes Muster“ zeigt alle Felder ----------
  const PRESETS = {
    photos: [
      ['ym', 'Jahr / Monat', d => ({ month: true, monthTpl: d.monthTpl, events: false, persons: false, fileTpl: d.fileTpl })],
      ['yme', 'Jahr / Monat / Ereignis', d => ({ month: true, monthTpl: d.monthTpl, events: true, eventTpl: d.eventTpl, persons: false, fileTpl: d.fileTpl })],
      ['rename', 'Nur umbenennen', () => ({ month: false, events: false, persons: false, fileTpl: '{YYYY}-{MM}-{DD}_{hh}-{mm}-{ss}' })],
    ],
    documents: [
      ['year_type', 'Jahr / Art', d => ({ docDirTpl: d.docDirTpl, docFileTpl: d.docFileTpl })],
      ['type_year', 'Art / Jahr', d => ({ docDirTpl: en() ? '{TYPES}/{YYYY}' : '{ARTEN}/{YYYY}', docFileTpl: d.docFileTpl })],
      ['year_sender', 'Jahr / Absender', d => ({ docDirTpl: en() ? '{YYYY}/{SENDER}' : '{YYYY}/{ABSENDER}', docFileTpl: d.docFileTpl })],
      ['rename', 'Nur umbenennen', d => ({ docDirTpl: '', docFileTpl: d.docFileTpl })],
    ],
  };
  const area = () => docs() ? 'documents' : 'photos';
  // welche Vorlage passt zu den jetzigen Feldern? (sonst „Eigenes Muster“)
  function presetNow() {
    const saved = pref.get('orgPreset:' + area(), null);
    if (saved === 'custom') return 'custom';
    const d = defaults();
    for (const [k, , f] of PRESETS[area()]) if (Object.entries(f(d)).every(([key, v]) => cfg[key] === v)) return k;
    return 'custom';
  }
  function presetPicker() {
    const nowP = presetNow();
    return [h('h3', {}, T('Vorlage')),
      h('div', { class: 'seg org-mode org-preset' }, [...PRESETS[area()].map(([k, l]) => [k, T(l)]), ['custom', T('Eigenes Muster')]].map(([k, l]) =>
        h('button', { class: nowP === k ? 'on' : '', onclick: () => {
          pref.set('orgPreset:' + area(), k);
          const p = PRESETS[area()].find(x => x[0] === k);
          if (p) Object.assign(cfg, p[2](defaults()));
          changed(); render();
        } }, l)))];
  }

  // Fotos oder Dokumente ordnen
  function areaSeg() {
    return h('div', { class: 'seg org-area' }, [['photos', T('Fotos')], ['documents', T('Dokumente')]].map(([k, l]) =>
      h('button', { class: (cfg.area || 'photos') === k ? 'on' : '', onclick: () => { cfg.area = k; scope = 'all'; pv = null; changed(); render(); } }, l)));
  }

  const DOC_MODES = [
    ['copy', 'Kopieren', 'Kopien in einen Zielordner. Die Originale bleiben unverändert.'],
    ['move', 'Verschieben', 'In einen Zielordner verschieben. Jedes Original wird erst entfernt, wenn die Datei am Ziel vollständig angekommen und geprüft ist – auf demselben Laufwerk wird nur umbenannt.'],
    ['inplace', 'In den Dokument-Ordnern umsortieren', 'Die Dokumente bleiben in ihrem Dokument-Ordner und werden dort umbenannt bzw. in die neue Ordnerstruktur gebracht (nichts gelöscht). Duplikate kommen in „_Duplikate“.'],
  ];

  function renderOrganizeDocs(body) {
    const inplace = cfg.mode === 'inplace';
    const mode = DOC_MODES.find(m => m[0] === cfg.mode) || DOC_MODES[0];
    const form = h('div', { class: 'org-form' },
      h('h3', {}, T('Was ordnen')), areaSeg(),
      h('h3', {}, T('Welche Dokumente')),
      row(T('Auswahl'), scopeSelect(() => preview())),
      h('h3', {}, T('Was passiert')),
      h('div', { class: 'seg org-mode' }, DOC_MODES.map(([k, l]) => h('button', { class: cfg.mode === k ? 'on' : '', onclick: () => { cfg.mode = k; changed(); render(); } }, T(l)))),
      h('div', { class: 'hint' }, T(mode[2])),
      inplace ? null : row(T('Zielordner'), text('target', { placeholder: T('Ordner wählen …'), class: 'org-path' }),
        h('button', { onclick: () => pickTarget('target', cfg, () => { changed(); render(); }) }, T('Wählen …'))),
      ...presetPicker(),
      // Musterfelder und Platzhalter nur bei „Eigenes Muster“
      presetNow() !== 'custom' ? h('div', { class: 'hint' }, T('Art, Datum, Absender und Betrag kommen aus den Angaben beim Dokument – korrigiere sie dort, bevor du ordnest.')) : [
        h('h3', {}, T('Ordnerstruktur')),
        row(T('Muster'), text('docDirTpl', { placeholder: inplace ? T('leer = im selben Ordner bleiben (nur umbenennen)') : T('leer = alle in den Zielordner') })),
        h('h3', {}, T('Dateinamen')),
        row(T('Muster'), text('docFileTpl', { placeholder: T('leer = Originalname') })),
        ph(en()
          ? T('{YYYY} {MM} {MMMM} {DD} Datum des Dokuments · {TYPE} Art (Invoice …) · {TYPES} Mehrzahl für Ordner · {SENDER} Absender · {AMOUNT} Betrag · {CURRENCY} Währung · {TITLE} Titel · {NAME} Originalname')
          : T('{YYYY} {MM} {MMMM} {DD} Datum des Dokuments · {ART} Art (Rechnung …) · {ARTEN} Mehrzahl für Ordner (Rechnungen …) · {ABSENDER} · {BETRAG} · {WAEHRUNG} · {TITEL} Titel · {NAME} Originalname')),
        h('div', { class: 'hint' }, T('Art, Datum, Absender und Betrag kommen aus den Angaben beim Dokument – korrigiere sie dort, bevor du ordnest. Fehlt etwas, bleibt der Platzhalter einfach leer.')),
        check('lowerExt', T('Dateiendung klein schreiben')),
        row(T('Monatsnamen'), h('select', { onchange: e => { cfg.months = e.target.value; changed(); } },
          [['de-AT', 'Jänner, Februar …'], ['de-DE', 'Januar, Februar …'], ['en', 'January, February …']].map(([v, l]) => h('option', { value: v, selected: cfg.months === v }, l))))]);
    const prev = h('div', { class: 'org-prev', id: 'orgPrev' });
    body.append(h('div', { class: 'org' }, form, prev));
    renderPreview();
    preview();
  }

  function renderOrganize(body) {
    if (docs()) return renderOrganizeDocs(body);
    const inplace = cfg.mode === 'inplace';
    const mode = MODES.find(m => m[0] === cfg.mode) || MODES[0];
    const form = h('div', { class: 'org-form' },
      h('h3', {}, T('Was ordnen')), areaSeg(),
      h('h3', {}, T('Welche Fotos')),
      row(T('Auswahl'), scopeSelect(() => preview())),
      h('h3', {}, T('Was passiert')),
      h('div', { class: 'seg org-mode' }, MODES.map(([k, l]) => h('button', { class: cfg.mode === k ? 'on' : '', onclick: () => { cfg.mode = k; changed(); render(); } }, T(l)))),
      h('div', { class: 'hint' }, T(mode[2])),
      inplace ? null : row(T('Zielordner'), text('target', { placeholder: T('Ordner wählen …'), class: 'org-path' }),
        h('button', { onclick: () => pickTarget('target', cfg, () => { changed(); render(); }) }, T('Wählen …'))),
      ...presetPicker(),
      presetNow() !== 'custom' ? null : customPhotos(inplace));
    const prev = h('div', { class: 'org-prev', id: 'orgPrev' });
    body.append(h('div', { class: 'org' }, form, prev));
    renderPreview();
    preview();
  }

  // Fotos: alle Musterfelder (nur bei „Eigenes Muster“)
  function customPhotos(inplace) {
    return [
      h('h3', {}, T('Ordnerstruktur')),
      check('month', T('Monatsordner'), true),
      cfg.month ? row(T('Muster'), text('monthTpl')) : null,
      check('events', T('Ereignisordner (Urlaube, Ausflüge … aus den Alben)'), true),
      cfg.events ? [
        row(T('Muster'), text('eventTpl')),
        row(T('Ordnernamen'), h('label', { class: 'org-lbl' }, T('Urlaub'), text('vacFolder', { class: 'org-s' })), h('label', { class: 'org-lbl' }, T('Ausflug'), text('tripFolder', { class: 'org-s' })), h('label', { class: 'org-lbl' }, T('Dienstreise'), text('workFolder', { class: 'org-s' }))),
        ph(T('{KAT} Ordnername der Art (eigene Kategorien: ihr Ordnername) · {ORT} Name des Albums · {KOORD} Koordinate · {TAGE} Dauer · {ANZ} Anzahl · Enddatum mit E davor, z. B. {EDD}.{EMM}.')),
        h('div', { class: 'hint' }, inplace ? T('Beim Umsortieren kommt ein Foto aus einem Ereignis nur in den Ereignisordner.') : T('Fotos aus Ereignissen liegen zusätzlich im Monatsordner (als zweite Kopie).'))] : null,
      check('persons', T('Personenordner (zusätzliche Kopien)'), true),
      cfg.persons ? row(T('Muster'), text('personTpl')) : null,
      h('details', { class: 'org-more' }, h('summary', {}, T('Sonderordner nach Dateinamen')),
        h('div', { class: 'hint' }, T('Je Zeile „Muster => Ordner“. Muster ist ein Teil des Dateinamens (ohne Groß/Klein) oder /RegEx/.')),
        h('textarea', { rows: 4, spellcheck: 'false', oninput: e => { cfg.rules = e.target.value; changed(); } }, cfg.rules),
        row(T('Muster'), text('rulesTpl')),
        check('rulesExcl', T('Nicht zusätzlich im Monatsordner'))),
      h('h3', {}, T('Dateinamen')),
      row(T('Muster'), text('fileTpl', { placeholder: T('leer = Originalname') })),
      ph(T('{YYYY} {YY} {MM} {MMMM} {DD} {WT} {hh} {mm} {ss} · {NAME} Originalname · {TYP} Fotos/Videos · {KAMERA} Modell')),
      check('lowerExt', T('Dateiendung klein schreiben')),
      row(T('Monatsnamen'), h('select', { onchange: e => { cfg.months = e.target.value; changed(); } },
        [['de-AT', 'Jänner, Februar …'], ['de-DE', 'Januar, Februar …'], ['en', 'January, February …']].map(([v, l]) => h('option', { value: v, selected: cfg.months === v }, l)))),
      row(T('Wort für {TYP}'), text('photoWord', { class: 'org-s' }), text('videoWord', { class: 'org-s' }))];
  }

  async function preview() {
    if (App.view !== 'tools' || tab !== 'organize') return;
    const my = ++seq;
    pvBusy = true;
    renderPreview();
    const r = await Api.invoke('organize_preview', { cfg: { ...cfg, lang: I18n.lang }, scope: scopeIds() }).then(x => [x, null], e => [null, String(e)]);
    if (my !== seq) return;
    [pv, pvErr] = r;
    pvBusy = false;
    renderPreview();
  }

  // Ordnerbaum aus [Pfad, Anzahl]
  function tree(dirs) {
    const root = { kids: new Map(), n: 0, total: 0 };
    for (const [p, n] of dirs) {
      let node = root;
      for (const seg of p ? p.split('/') : []) {
        if (!node.kids.has(seg)) node.kids.set(seg, { kids: new Map(), n: 0, total: 0 });
        node = node.kids.get(seg);
      }
      node.n += n;
    }
    const sum = x => { x.total = x.n; for (const k of x.kids.values()) x.total += sum(k); return x.total; };
    sum(root);
    const el = (name, x, depth) => {
      const kids = [...x.kids.entries()].sort((a, b) => a[0].localeCompare(b[0], undefined, { numeric: true }));
      const label = h('span', { class: 'ot-name' }, Util.icon('i-folders', 'ic'), name, h('span', { class: 'ot-n' }, nf(x.total)));
      if (!kids.length) return h('div', { class: 'ot-leaf' }, label);
      return h('details', { open: depth < 1 }, h('summary', {}, label), h('div', { class: 'ot-kids' }, kids.map(([k, v]) => el(k, v, depth + 1))));
    };
    const top = [...root.kids.entries()].sort((a, b) => a[0].localeCompare(b[0], undefined, { numeric: true }));
    return h('div', { class: 'otree' }, root.n ? h('div', { class: 'ot-leaf' }, h('span', { class: 'ot-name' }, T('(oberste Ebene)'), h('span', { class: 'ot-n' }, nf(root.n)))) : null,
      top.map(([k, v]) => el(k, v, 0)));
  }

  function renderPreview() {
    const box = document.getElementById('orgPrev');
    if (!box) return;
    const running = task?.running;
    const inplace = cfg.mode === 'inplace';
    const startLabel = { copy: T('Kopieren starten'), move: T('Verschieben starten'), inplace: T('Umsortieren starten') }[cfg.mode];
    const can = pv && !pvErr && !running && (pv.ops > 0 || pv.dups > 0) && (inplace || cfg.target.trim());
    const kids = [h('div', { class: 'org-bar' }, h('h3', {}, T('Vorschau')), pvBusy ? h('span', { class: 'hint' }, T('rechne …')) : null, h('div', { class: 'grow' }),
      h('button', { class: 'primary', disabled: !can, onclick: start }, startLabel))];
    if (pvErr) kids.push(h('div', { class: 'warn' }, T(pvErr)));
    else if (pv) {
      kids.push(h('div', { class: 'info' }, [
        docs() ? T('{0} Dokumente ({1})', nf(pv.ops), Util.fmtBytes(pv.bytes)) : T('{0} Fotos → {1} Dateien ({2})', nf(pv.files), nf(pv.ops), Util.fmtBytes(pv.bytes)),
        pv.same ? T('{0} liegen schon richtig', nf(pv.same)) : null,
        pv.dups ? T('{0} Duplikate (gleicher Inhalt an mehreren Orten) → „_Duplikate“ zum Prüfen', nf(pv.dups)) : null,
        pv.no_target ? T('{0} Fotos ohne Ziel (kein Monats-, Ereignis- oder Sonderordner)', nf(pv.no_target)) : null,
      ].filter(Boolean).join('\n')));
      if (!inplace && !cfg.target.trim()) kids.push(h('div', { class: 'warn' }, T('Noch kein Zielordner gewählt.')));
      if (pv.no_trash) kids.push(h('div', { class: 'warn' }, T('Ein Teil der Originale liegt auf einem Laufwerk ohne Papierkorb (Netzlaufwerk oder USB) und auf einem anderen Laufwerk als das Ziel. Vor dem Start wirst du gefragt, ob sie nach geprüfter Kopie gelöscht werden oder liegen bleiben.')));
      if (docs()) {
        if (pv.target_in_library) kids.push(h('div', { class: 'hint' }, T('Das Ziel liegt in deiner Bibliothek: liegt es in einem Dokument-Ordner, bleiben die Dokumente mit allen Angaben sichtbar.')));
        else if (cfg.mode === 'move' && cfg.target.trim()) kids.push(h('div', { class: 'hint' }, T('Das Ziel ist kein Dokument-Ordner: verschobene Dokumente verschwinden aus Unforget. Füge den Zielordner danach unter Einstellungen → Dokumente hinzu – Angaben und Korrekturen bleiben dabei erhalten.')));
      } else if (pv.target_in_library) kids.push(h('div', { class: 'hint' }, cfg.mode === 'copy'
        ? T('Das Ziel liegt in deiner Bibliothek: die Kopien erscheinen nicht doppelt (gleicher Inhalt = dasselbe Foto), belegen aber Platz.')
        : T('Das Ziel liegt in deiner Bibliothek: die Fotos bleiben in Unforget sichtbar.')));
      else if (cfg.mode === 'move' && cfg.target.trim()) kids.push(h('div', { class: 'hint' }, T('Das Ziel ist kein Bibliotheksordner: verschobene Fotos verschwinden aus Unforget. Füge den Zielordner danach unter „Einstellungen“ hinzu – Namen, Gesichter und Alben bleiben dabei erhalten.')));
      if (pv.dirs.length) kids.push(h('h3', {}, T('Ordner')), tree(pv.dirs));
      if (pv.samples.length) kids.push(h('h3', {}, T('Beispiele')), h('div', { class: 'org-samples' },
        pv.samples.map(([a, b]) => h('div', { class: 'os-row' }, h('span', Util.tipped({ class: 'os-a' }, a), a.split(/[\\/]/).pop()), h('span', { class: 'os-arrow' }, '→'), h('span', Util.tipped({ class: 'os-b' }, b), b)))));
    }
    box.replaceChildren(...kids.flat(Infinity).filter(x => x != null && x !== false));
  }

  async function start() {
    if (!pv) return;
    const size = Util.fmtBytes(pv.bytes);
    const q = {
      copy: T('{0} Dateien ({1}) nach „{2}“ kopieren?\n\nDie Originale bleiben unverändert. Schon vorhandene gleiche Dateien werden übersprungen, nichts wird überschrieben.', nf(pv.ops), size, cfg.target),
      move: T('{0} Fotos nach „{1}“ verschieben?\n\nJedes Original wird erst entfernt, wenn die Datei am Ziel vollständig angekommen und geprüft ist – dann in den Papierkorb. Auf demselben Laufwerk wird nur umbenannt. Lässt sich unter „Verlauf“ zurücknehmen.', nf(pv.files), cfg.target),
      inplace: T('{0} Fotos in der Bibliothek umsortieren?\n\nDie Dateien werden nur umbenannt bzw. in andere Ordner gelegt, nichts wird gelöscht. Lässt sich unter „Verlauf“ zurücknehmen.', nf(pv.files)),
    }[cfg.mode];
    const qd = docs() ? {
      copy: q,
      move: T('{0} Dokumente nach „{1}“ verschieben?\n\nJedes Original wird erst entfernt, wenn die Datei am Ziel vollständig angekommen und geprüft ist – dann in den Papierkorb. Auf demselben Laufwerk wird nur umbenannt. Lässt sich unter „Verlauf“ zurücknehmen.', nf(pv.files), cfg.target),
      inplace: T('{0} Dokumente in ihren Dokument-Ordnern umsortieren bzw. umbenennen?\n\nDie Dateien werden nur umbenannt bzw. in andere Ordner gelegt, nichts wird gelöscht. Lässt sich unter „Verlauf“ zurücknehmen.', nf(pv.files)),
    }[cfg.mode] : q;
    if (!await Ask.confirm(qd, { ok: { copy: T('Kopieren'), move: T('Verschieben'), inplace: T('Umsortieren') }[cfg.mode] })) return;
    let del = false;
    if (pv.no_trash) {
      const r = await Ask.confirm(T('Ein Teil der Originale liegt auf einem Laufwerk ohne Papierkorb (Netzlaufwerk oder USB).\n\nSollen diese Originale nach der geprüften Kopie endgültig gelöscht werden – oder liegen bleiben (dann sind die Fotos an beiden Orten)?'),
        { ok: T('Originale behalten'), extra: [{ label: T('Nach Prüfung endgültig löschen'), value: 'delete', danger: true }] });
      if (!r) return;
      del = r === 'delete';
    }
    lastResult = null;
    try {
      await Api.invoke('organize_run', { cfg: { ...cfg, lang: I18n.lang }, scope: scopeIds(), deleteWithoutTrash: del });
      task = { running: true, task: 'organize', done: 0, total: pv.files + pv.dups };
      progress();
      renderPreview();
    } catch (e) { Ask.alert(T(String(e))); }
  }

  // ---------- Fortschritt (unten, in allen Reitern) ----------
  function progress() {
    for (const b of document.querySelectorAll('#taskBox, .task-slot')) progressInto(b);
  }
  function progressInto(box) {
    const p = task?.running ? task : lastResult;
    if (!p) { box.replaceChildren(); box.className = ''; return; }
    box.className = 'task-box';
    const what = { organize: T('Ordnen'), export: T('Export'), undo: T('Zurücknehmen'), docexport: T('Export') }[p.task] || '';
    if (p.running) {
      const pct = p.total ? 100 * p.done / p.total : 0;
      const rate = p.secs > 1 ? p.bytes / p.secs : 0;
      box.replaceChildren(
        h('div', { class: 'tb-text' }, h('b', {}, what), ' · ', T('{0} von {1}', nf(p.done), nf(p.total)),
          p.bytes ? ` · ${Util.fmtBytes(p.bytes)}` : '', rate ? ` · ${Util.fmtBytes(rate)}/s` : '', p.errors ? h('span', { class: 'warn' }, ' · ' + T('{0} Fehler', nf(p.errors))) : null),
        h('div', { class: 'tb-bar' }, h('i', { style: `width:${pct.toFixed(1)}%` })),
        h('button', { onclick: () => Api.invoke('task_stop') }, T('Abbrechen')));
      return;
    }
    const parts = [];
    if (p.moved) parts.push(p.task === 'undo' ? T('{0} zurück', nf(p.moved)) : T('{0} verschoben', nf(p.moved)));
    if (p.copied) parts.push(p.task === 'undo' ? T('{0} Kopien entfernt', nf(p.copied)) : p.task === 'export' || p.task === 'docexport' ? T('{0} exportiert', nf(p.copied)) : T('{0} kopiert', nf(p.copied)));
    if (p.skipped) parts.push(T('{0} übersprungen (schon da)', nf(p.skipped)));
    if (p.dups) parts.push(T('{0} Duplikate beiseitegelegt', nf(p.dups)));
    if (p.trashed) parts.push(T('{0} Originale im Papierkorb', nf(p.trashed)));
    if (p.deleted) parts.push(T('{0} Originale gelöscht (nach Prüfung)', nf(p.deleted)));
    if (p.kept) parts.push(T('{0} Originale liegen geblieben', nf(p.kept)));
    if (p.emptied) parts.push(T('{0} leere Ordner entfernt', nf(p.emptied)));
    if (!parts.length) parts.push(T('Nichts zu tun'));
    box.replaceChildren(
      h('div', { class: 'tb-text' }, h('b', {}, p.cancelled ? T('{0} abgebrochen', what) : p.error ? T('{0} fehlgeschlagen', what) : T('{0} fertig', what)), ' · ', parts.join(' · '),
        p.errors ? h('span', { class: 'warn' }, ' · ' + T('{0} Fehler', nf(p.errors))) : null,
        p.error ? h('div', { class: 'warn' }, T(p.error)) : null,
        p.failed?.length ? h('details', {}, h('summary', {}, T('Fehler zeigen')), h('div', { class: 'tb-fail' }, p.failed.map(([f, m]) => h('div', {}, `${f}: ${T(m)}`)))) : null),
      // exportierte Dokumente: PC im Explorer zeigen; Handy eine ZIP teilen (einen Ordner zeigt die App „Dateien“)
      p.log && !(p.task === 'docexport' && App.mobile && !/\.zip$/i.test(p.log))
        ? h('button', { onclick: () => showResult(p.log, p.task === 'docexport') }, p.task === 'docexport' ? (App.mobile ? T('ZIP teilen …') : T('Im Ordner zeigen')) : T('Protokoll zeigen')) : null,
      p.journal ? h('button', { onclick: () => undo(p.journal) }, T('Zurücknehmen')) : null,
      h('button', { onclick: () => { lastResult = null; progress(); } }, Util.icon('i-close')));
  }

  // ---------- Export ----------
  let libCount = null;
  function renderExport(body) {
    exp = exp || { target: '', maxPx: 2048, quality: 88, fileTpl: '', area: 'photos', ...pref.get('export', {}) };
    const set = (k, v) => { exp[k] = v; pref.set('export', exp); };
    // Fotos oder Dokumente exportieren
    body.append(h('div', { class: 'seg org-area' }, [['photos', T('Fotos')], ['documents', T('Dokumente')]].map(([k, l]) =>
      h('button', { class: (exp.area || 'photos') === k ? 'on' : '', onclick: () => { set('area', k); render(); } }, l))));
    if (exp.area === 'documents') return renderDocExport(body);
    const ids = scopeIds();
    // alle Fotos: Anzahl aus der Datenbank (die Zeitleiste kann gerade gefiltert sein)
    if (!ids && libCount == null) Api.invoke('stats').then(s => { libCount = s.photos + s.videos; if (tab === 'export') render(); }).catch(() => {});
    const n = ids ? ids.length : libCount || 0;
    body.append(h('div', { class: 'org-form exp' },
      h('h3', {}, T('Welche Fotos')),
      row(T('Auswahl'), scopeSelect(() => render())),
      h('div', { class: 'hint' }, T('Tipp: in einem Album oder bei einer Person „Exportieren …“ wählen – oder in „Fotos“ suchen bzw. filtern.')),
      h('h3', {}, T('Wohin')),
      row(T('Zielordner'), h('input', { type: 'text', class: 'org-path', value: exp.target, placeholder: T('Ordner wählen …'), oninput: e => set('target', e.target.value) }),
        h('button', { onclick: () => pickTarget('target', exp, () => { pref.set('export', exp); render(); }) }, T('Wählen …'))),
      h('h3', {}, T('Größe')),
      row(T('Fotos'), h('select', { onchange: e => { set('maxPx', +e.target.value); render(); } },
        [[0, T('Original (unverändert)')], [3840, '3840 px (4K)'], [2048, '2048 px'], [1600, '1600 px'], [1024, '1024 px']].map(([v, l]) => h('option', { value: v, selected: exp.maxPx === v }, l)))),
      exp.maxPx ? row(T('JPEG-Qualität'), h('input', { type: 'number', min: 40, max: 100, value: exp.quality, onchange: e => set('quality', Math.min(100, Math.max(40, +e.target.value || 88))) })) : null,
      h('div', { class: 'hint' }, exp.maxPx ? T('Verkleinerte Fotos werden als JPEG gespeichert (längere Seite höchstens so groß, kleinere bleiben). Aufnahmedaten wie Ort und Kamera sind darin nicht enthalten. Videos werden immer im Original kopiert.') : T('Die Dateien werden unverändert kopiert und nach dem Schreiben geprüft.')),
      h('h3', {}, T('Dateinamen')),
      row(T('Muster'), h('input', { type: 'text', value: exp.fileTpl, placeholder: T('leer = Originalname'), oninput: e => set('fileTpl', e.target.value) })),
      ph(T('{YYYY} {MM} {MMMM} {DD} {hh} {mm} {ss} · {NAME} Originalname · {KAMERA} Modell')),
      h('div', { class: 'row' }, h('button', { class: 'primary', disabled: !!task?.running || !n, onclick: () => runExport(n) }, T('{0} Fotos exportieren', nf(n))))));
  }

  async function runExport(n) {
    if (!exp.target.trim()) { Ask.alert(T('Bitte zuerst einen Zielordner wählen.')); return; }
    const ids = scopeIds();
    if (!await Ask.confirm(T('{0} Fotos nach „{1}“ exportieren?\n\nVorhandene Dateien werden nicht überschrieben.', nf(n), exp.target), { ok: T('Exportieren') })) return;
    lastResult = null;
    try {
      await Api.invoke('export_run', { ids, opts: { ...exp, months: cfg?.months || (en() ? 'en' : 'de-AT'), lang: I18n.lang } });
      task = { running: true, task: 'export', done: 0, total: n };
      render();
    } catch (e) { Ask.alert(T(String(e))); }
  }

  // ---------- Dokumente exportieren (Zeitraum + Art -> Ordner oder ZIP, lesbare Namen) ----------
  let dex = null, dexPv = null, dexErr = null, dexSeq = 0;
  const DOC_KINDS = ['invoice', 'receipt', 'warranty', 'contract', 'insurance', 'bank', 'health', 'authority', 'vehicle', 'other', ''];
  const kindLabel = k => ({ invoice: T('Rechnungen'), receipt: T('Kassenbons'), warranty: T('Garantien'), contract: T('Verträge'), insurance: T('Versicherungen'),
    bank: T('Bank'), health: T('Gesundheit'), authority: T('Behörden'), vehicle: T('Fahrzeug'), other: T('Sonstiges'), '': T('Ohne Art') })[k] ?? k;
  // Zeitraum -> [von, bis) in ms und Name (alle: 0, 0)
  function period(t) {
    const y = +t.year;
    if (t.per === 'all') return [0, 0, ''];
    if (t.per === 'year') return [new Date(y, 0, 1).getTime(), new Date(y + 1, 0, 1).getTime(), String(y)];
    if (t.per === 'month') return [new Date(y, t.m - 1, 1).getTime(), new Date(y, t.m, 1).getTime(), `${y}-${Util.pad(t.m)}`];
    return [new Date(y, (t.q - 1) * 3, 1).getTime(), new Date(y, t.q * 3, 1).getTime(), `${y}-Q${t.q}`];
  }
  const dexOpts = () => { const [from, to, label] = period(dex); return { target: dex.target, from, to, label, kinds: dex.kinds, zip: dex.zip, lang: I18n.lang }; };
  function renderDocExport(body) {
    const d = new Date();
    dex = dex || { per: 'year', year: d.getFullYear(), q: Math.floor(d.getMonth() / 3) + 1, m: d.getMonth() + 1, kinds: [], target: '', zip: false, ...pref.get('docExport', {}) };
    const set = (k, v) => { dex[k] = v; pref.set('docExport', dex); render(); };
    const now = d.getFullYear();
    const mon = i => new Date(2000, i, 1).toLocaleString(Util.locale(), { month: 'long' });
    const form = h('div', { class: 'org-form' },
      h('h3', {}, T('Zeitraum')),
      h('div', { class: 'seg org-mode' }, [['all', T('Alle')], ['year', T('Jahr')], ['quarter', T('Quartal')], ['month', T('Monat')]].map(([k, l]) =>
        h('button', { class: dex.per === k ? 'on' : '', onclick: () => set('per', k) }, l))),
      dex.per === 'all' ? null : h('div', { class: 'row' },
        h('select', { 'aria-label': T('Jahr'), onchange: e => set('year', +e.target.value) }, Array.from({ length: 12 }, (_, i) => now - i).map(y => h('option', { value: y, selected: +dex.year === y }, y))),
        dex.per === 'quarter' ? h('select', { 'aria-label': T('Quartal'), onchange: e => set('q', +e.target.value) }, [1, 2, 3, 4].map(q => h('option', { value: q, selected: +dex.q === q }, T('{0}. Quartal', q)))) : null,
        dex.per === 'month' ? h('select', { 'aria-label': T('Monat'), onchange: e => set('m', +e.target.value) }, Array.from({ length: 12 }, (_, i) => h('option', { value: i + 1, selected: +dex.m === i + 1 }, mon(i)))) : null),
      h('div', { class: 'hint' }, T('Maßgeblich ist das Datum des Dokuments.')),
      h('h3', {}, T('Welche Arten')),
      h('div', { class: 'chips' }, h('button', { class: 'chip' + (!dex.kinds.length ? ' on' : ''), onclick: () => set('kinds', []) }, T('Alle')),
        DOC_KINDS.map(k => h('button', { class: 'chip' + (dex.kinds.includes(k) ? ' on' : ''),
          onclick: () => set('kinds', dex.kinds.includes(k) ? dex.kinds.filter(x => x !== k) : [...dex.kinds, k]) }, kindLabel(k)))),
      h('h3', {}, T('Wohin')),
      row(T('Zielordner'), h('input', { type: 'text', class: 'org-path', value: dex.target, placeholder: T('Ordner wählen …'), oninput: e => { dex.target = e.target.value; pref.set('docExport', dex); } }),
        h('button', { onclick: () => pickTarget('target', dex, () => { pref.set('docExport', dex); render(); }) }, T('Wählen …'))),
      h('div', { class: 'seg org-mode' }, [[false, T('Als Ordner')], [true, T('Als ZIP-Datei')]].map(([k, l]) =>
        h('button', { class: !!dex.zip === k ? 'on' : '', onclick: () => set('zip', k) }, l))),
      h('div', { class: 'hint' }, T('Kopien mit lesbaren Namen: Datum, Art, Absender und Betrag. Die Originale bleiben, wie sie sind.')));
    const prev = h('div', { class: 'org-prev', id: 'dexPrev' });
    body.append(h('div', { class: 'org' }, form, prev));
    dexPreview();
  }
  async function dexPreview() {
    const my = ++dexSeq;
    const r = await Api.invoke('docs_export_preview', { opts: dexOpts() }).then(x => [x, null], e => [null, String(e)]);
    if (my !== dexSeq) return;
    [dexPv, dexErr] = r;
    const box = document.getElementById('dexPrev');
    if (!box) return;
    const p = dexPv;
    const can = p && p.rows.length && dex.target.trim() && !task?.running;
    const kids = [h('div', { class: 'org-bar' }, h('h3', {}, T('Vorschau')), h('div', { class: 'grow' }),
      h('button', { class: 'primary', disabled: !can, onclick: dexStart }, p ? T('{0} Dokumente exportieren', nf(p.rows.length)) : T('Exportieren')))];
    if (dexErr) kids.push(h('div', { class: 'warn' }, T(dexErr)));
    else if (p) {
      kids.push(h('div', { class: 'info' }, T('{0} Dokumente ({1})', nf(p.rows.length), Util.fmtBytes(p.bytes))));
      if (!dex.target.trim()) kids.push(h('div', { class: 'warn' }, T('Noch kein Zielordner gewählt.')));
      if (!p.rows.length) kids.push(h('div', { class: 'hint pad' }, T('Keine Dokumente in diesem Zeitraum.')));
      else kids.push(h('div', { class: 'dex-list' }, p.rows.slice(0, 60).map(r => h('div', { class: 'os-row' },
        h('span', { class: 'os-a' }, Util.fmtDate(new Date(r.date)) + ' · ' + [kindLabel(r.dtype || ''), r.sender].filter(Boolean).join(' · ')),
        h('span', { class: 'os-b hint' }, r.name)))),
        p.rows.length > 60 ? h('div', { class: 'hint' }, T('… und {0} weitere', nf(p.rows.length - 60))) : null);
    }
    box.replaceChildren(...kids.flat(Infinity).filter(x => x != null && x !== false));
  }
  async function dexStart() {
    if (!await Ask.confirm(T('{0} Dokumente nach „{1}“ exportieren?\n\nEs werden geprüfte Kopien angelegt, die Originale bleiben unverändert.', nf(dexPv.rows.length), dex.target), { ok: T('Exportieren') })) return;
    lastResult = null;
    try {
      await Api.invoke('docs_export_run', { opts: dexOpts() });
      task = { running: true, task: 'docexport', done: 0, total: dexPv.rows.length };
      progress();
    } catch (e) { Ask.alert(T(String(e))); }
  }

  // ---------- Verlauf ----------
  async function renderHistory(body) {
    const intro = h('div', { class: 'hint' }, T('Jeder Lauf von „Ordnen“ lässt sich zurücknehmen.'), ' ',
      Util.info(T('Kopien werden entfernt (nur wenn sie noch genau dem Original gleichen), verschobene Dateien kommen an ihren alten Platz.')));
    // 1.2.6 A3: erst laden, dann tauschen – der zuletzt geholte Verlauf steht sofort da, der neue ersetzt ihn
    const wrap = h('div', {});
    body.append(wrap);
    const mode = m => ({ copy: T('Kopiert'), move: T('Verschoben'), inplace: T('Umsortiert') }[m] || m);
    if (journals) drawHistory(wrap, intro, mode);
    else wrap.append(h('div', { class: 'jr-list list' }, h('div', { class: 'li hint loading' }, T('Lade …'))));
    const old = JSON.stringify(journals);
    const fresh = await Api.invoke('journal_list').catch(() => []);
    if (!wrap.isConnected || (journals && JSON.stringify(fresh) === old)) return;
    journals = fresh;
    drawHistory(wrap, intro, mode);
  }
  function drawHistory(wrap, intro, mode) {
    if (!journals.length) { wrap.replaceChildren(Util.blank('i-undo', T('Noch nichts geordnet'), T('Hier steht jeder Lauf von „Ordnen“ – und lässt sich zurücknehmen.'))); return; }
    const list = h('div', { class: 'jr-list list' });
    wrap.replaceChildren(intro, list);
    list.replaceChildren(...(journals.map(j => h('div', { class: 'jr li' },
      h('div', { class: 'jr-main grow' },
        h('b', {}, mode(j.mode)), ' · ', Util.fmtDateTime(new Date(j.created)),
        h('div', { class: 'hint' }, [j.moves ? T('{0} verschoben', nf(j.moves)) : null, j.copies ? T('{0} kopiert', nf(j.copies)) : null, j.target || null].filter(Boolean).join(' · '))),
      j.log ? h('button', { onclick: () => showResult(j.log, false) }, T('Protokoll')) : null,
      h('button', { disabled: !!task?.running, onclick: () => undo(j.id) }, T('Zurücknehmen')),
      Util.ibtn('i-close', T('Aus dem Verlauf entfernen (die Dateien bleiben, wie sie sind)'), async () => {
        if (!await Ask.confirm(T('Eintrag aus dem Verlauf entfernen? Danach lässt sich dieser Lauf nicht mehr zurücknehmen. Die Dateien bleiben, wie sie sind.'), { ok: T('Entfernen'), danger: true })) return;
        await Api.invoke('journal_forget', { id: j.id }).catch(e => Ask.alert(String(e)));
        render();
      }, 'plain')))));
  }

  // ---------- Papierkorb ----------
  // zwei Quellen: Fotos/Dokumente der Bibliothek (trash_*, mit Vorschau) und übrige Dateien aus „Dateien“ bzw. dem
  // Explorer (fm_trash_*, 0.4: Papierkorb je Freigabe). Eine Leiste für beide; ohne Auswahl wirkt sie auf alles.
  // 1.2.6 A3: erst laden, dann tauschen – der zuletzt geholte Stand steht sofort da; Antippen zur Auswahl zeichnet nur
  // Kachel und Leiste neu (kein Neuladen, die Scrollstelle bleibt)
  let trashSel = new Set(), fileSel = new Set(), trashData = null;
  async function renderTrash(body) {
    const box = h('div', {});
    body.append(box);
    if (trashData) drawTrash(box);
    else box.append(h('div', { class: 'hint loading' }, T('Lade …')));
    const old = JSON.stringify(trashData);
    let err = null;
    const [items, files] = await Promise.all([
      Api.invoke('trash_list').catch(e => { err = I18n.msg(String(e)); return null; }),
      Api.invoke('fm_trash_list').catch(() => [])]);
    if (!box.isConnected) return;
    if (!items) { trashData = null; box.replaceChildren(h('div', { class: 'hint' }, err)); return; }
    const fresh = { items, files };
    if (JSON.stringify(fresh) === old) return;
    trashData = fresh;
    drawTrash(box);
  }
  function drawTrash(box) {
    const { items, files } = trashData;
    const ids = new Set(items.map(x => x.id));
    trashSel = new Set([...trashSel].filter(id => ids.has(id)));
    const fps = new Set(files.map(x => x.path));
    fileSel = new Set([...fileSel].filter(p => fps.has(p)));
    if (!items.length && !files.length) { box.replaceChildren(Util.blank('i-trash', T('Der Papierkorb ist leer'), T('Gelöschte Fotos und Dokumente bleiben hier, bis du sie endgültig löschst.'))); return; }
    const size = items.reduce((s, x) => s + x.size, 0) + files.reduce((s, x) => s + x.size, 0);
    const run = async (purge, ask) => {
      const all = !trashSel.size && !fileSel.size;
      if (ask && !await Ask.confirm(ask, { ok: T('Endgültig löschen'), danger: true })) return;
      const failed = [];
      try {
        if (items.length && (all || trashSel.size)) failed.push(...(await Api.invoke(purge ? 'trash_purge' : 'trash_restore', { ids: all ? null : [...trashSel], batch: null })).failed);
        if (files.length && (all || fileSel.size)) {
          const paths = all ? files.map(x => x.path) : [...fileSel];
          failed.push(...(await Api.invoke(purge ? 'fm_trash_purge' : 'fm_trash_restore', { paths })).failed);
        }
        if (failed.length) Ask.alert(T('{0} Dateien:', failed.length) + '\n' + failed.slice(0, 15).join('\n'));
      } catch (e) { Ask.alert(T(String(e))); }
      // 1.2.6 A4: Erledigtes gleich weg (nicht erst nach dem Neuladen); Fehlgeschlagenes bringt der frische Stand zurück
      if (trashData) trashData = all ? { items: [], files: [] }
        : { items: items.filter(x => !trashSel.has(x.id)), files: files.filter(x => !fileSel.has(x.path)) };
      trashSel.clear(); fileSel.clear();
      render();
    };
    const total = items.length + files.length;
    const mkBar = () => {
      const n = trashSel.size + fileSel.size;
      return h('div', { class: 'row trash-bar' },
        h('b', {}, n ? T('{0} ausgewählt', nf(n)) : T('{0} Dateien · {1}', nf(total), Util.fmtBytes(size))),
        Util.info(T('Antippen wählt aus. Gelöschtes liegt im Ordner „.unforget-papierkorb“ seines Bibliotheksordners. „Wiederherstellen“ legt es an den alten Platz zurück, „Endgültig löschen“ entfernt es (auf lokalen Laufwerken über den Windows-Papierkorb).\n\n„Sicherung“ = das Original eines gedrehten oder zugeschnittenen Fotos. Wiederherstellen macht die Bearbeitung rückgängig; endgültig löschen behält die bearbeitete Version.')),
        n ? h('button', { onclick: clearSel }, T('Auswahl aufheben')) : null,
        h('div', { class: 'grow' }),
        h('button', { class: 'primary', onclick: () => run(false) }, n ? T('Wiederherstellen') : T('Alle wiederherstellen')),
        h('button', { class: 'danger', onclick: () => run(true, n ? T('{0} Dateien endgültig löschen?', nf(n)) : T('Papierkorb leeren? Alle {0} Dateien werden endgültig gelöscht.', nf(total))) },
          n ? T('Endgültig löschen') : T('Papierkorb leeren')));
    };
    let bar = mkBar();
    const reBar = () => { const b = mkBar(); bar.replaceWith(b); bar = b; };
    function clearSel() {
      trashSel.clear(); fileSel.clear();
      box.querySelectorAll('.tile.sel').forEach(t => t.classList.remove('sel'));
      box.querySelectorAll('.fm-item.on').forEach(t => { t.classList.remove('on'); t.setAttribute('aria-selected', 'false'); });
      reBar();
    }
    // übrige Dateien als Liste (wie „Dateien“); Antippen wählt aus
    const fileList = files.length ? h('div', {},
      items.length ? h('h3', { class: 'trash-sub' }, T('Weitere Dateien')) : null,
      h('div', { class: 'fm-list list' }, files.map(x => h('div', {
        class: 'fm-item' + (fileSel.has(x.path) ? ' on' : ''), role: 'option', tabindex: '0', 'aria-selected': String(fileSel.has(x.path)),
        title: `${T('Alter Ort')}: ${x.orig}\n${T('Gelöscht')}: ${Util.fmtDateTime(new Date(x.deleted))}${x.by ? '\n' + T('gelöscht von {0}', x.by) : ''}`,
        onclick: e => {
          const on = !fileSel.has(x.path);
          on ? fileSel.add(x.path) : fileSel.delete(x.path);
          e.currentTarget.classList.toggle('on', on); e.currentTarget.setAttribute('aria-selected', String(on));
          reBar();
        },
        onkeydown: e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); e.currentTarget.click(); } },
      }, h('span', { class: 'fm-ic' }, Util.icon(x.dir ? 'i-folders' : 'i-file')),
        // 1.2.7: wer gelöscht hat (Server-Protokoll)
        h('span', { class: 'fm-name ell' }, x.name, h('span', { class: 'hint' }, ' · ' + x.orig.replace(/[\\/][^\\/]*$/, '') + (x.by ? ' · ' + T('gelöscht von {0}', x.by) : ''))),
        h('span', { class: 'fm-size hint' }, x.dir ? '' : Util.fmtBytes(x.size)),
        h('span', { class: 'fm-date hint' }, Util.fmtDate(new Date(x.deleted))))))) : null;
    const grid = h('div', { class: 'pgrid' }, items.map(x => h('div', {
      class: 'tile pg' + (trashSel.has(x.id) ? ' sel' : ''),
      title: x.kind === 'backup'
        ? `${x.path}\n${T('Sicherung des Originals vor dem Bearbeiten – „Wiederherstellen“ ersetzt die bearbeitete Version wieder durch das Original.')}`
        : `${x.path}\n${T('Gelöscht')}: ${Util.fmtDateTime(new Date(x.deleted))}`,
      onclick: e => {
        const on = !trashSel.has(x.id);
        on ? trashSel.add(x.id) : trashSel.delete(x.id);
        e.currentTarget.classList.toggle('sel', on);
        reBar();
      },
    }, h('img', { 'data-src': Api.thumb(x.asset_id), draggable: 'false', onerror: e => e.target.parentNode.classList.add('broken') }),
      h('span', { class: 'chk' }),
      x.kind === 'backup' ? h('span', { class: 'tbadge' }, T('Sicherung')) : null)));
    box.replaceChildren(...[bar, items.length ? grid : null, fileList].filter(Boolean));
  }

  // ---------- Doppelte Dateien (0.4.5) ----------
  // Wie „Doppelte Dateien“ in Google Files: je Kopie ein Kontrollkästchen (angehakt = in den Papierkorb); vorgeschlagen
  // ist eine Datei, die bleibt, die übrigen sind angehakt. Die letzte Datei, die bleibt, lässt sich nicht anhaken. Kopien
  // in „_Duplikate“ (nicht eingelesen) haben keine Datei-Nummer – sie gehen über ihren Pfad (loose). Ein Knopf legt sie in
  // den Papierkorb, „Rückgängig“ holt sie zurück. Nur gleicher Inhalt; Rust prüft vor dem Löschen Byte für Byte und
  // lässt immer eine Datei übrig (dups.rs).
  let dups = null, dupErr = null, dupKind = 'all', dupShow = 60;
  const dupPick = new Map(); // Gruppe (key) -> Set(Kopien, die in den Papierkorb sollen: Datei-Nummer bzw. 'p:'+Pfad)
  const ck = c => c.file || 'p:' + c.path;
  const DUP_KINDS = [['all', 'Alle'], ['photo', 'Fotos'], ['video', 'Videos'], ['doc', 'Dokumente']];
  function dupState(g) {
    let s = dupPick.get(g.key);
    if (!s) {
      // vorausgewählt wie dups.rs preselected: nicht die bleibende, nicht gesperrt, nicht in einer Freigabe anderer (M7)
      s = new Set(g.copies.filter(c => !c.keep && !c.locked && !c.shared).map(ck));
      dupPick.set(g.key, s);
    }
    return s;
  }
  // Ordner kurz: die letzten drei Teile („…\Fotos\2024\Urlaub“) – der ganze Pfad steht im Tooltip der Zeile
  function shortFolder(p) {
    const sep = p.includes('\\') ? '\\' : '/';
    const parts = p.split(/[\\/]/).filter(Boolean);
    return parts.length > 3 ? '…' + sep + parts.slice(-3).join(sep) : p;
  }
  // neu zeichnen ohne die Stelle in der Liste zu verlieren (Schalter, „Weitere anzeigen“)
  function dupRerender() {
    const top = sec()?.querySelector('.tools-body')?.scrollTop || 0;
    const focus = document.activeElement?.closest?.('.dup-row')?.title;
    render();
    const b = sec()?.querySelector('.tools-body');
    if (b) b.scrollTop = top;
    if (focus) [...document.querySelectorAll('.dup-row')].find(r => r.title === focus)?.querySelector('input:not([disabled]), button')?.focus({ preventScroll: true });
  }
  async function loadDups() {
    dupErr = null;
    try { dups = await Api.invoke('dups_list'); } catch (e) { dups = null; dupErr = I18n.msg(String(e)); }
    dupPick.clear();
  }
  function dupTotals() {
    let files = 0, bytes = 0;
    for (const g of dups.groups) { const n = dupState(g).size; files += n; bytes += n * g.size; }
    return { files, bytes };
  }
  async function renderDups(body) {
    if (!dups && !dupErr) { body.append(h('div', { class: 'hint loading' }, T('Lade …'))); await loadDups(); if (tab === 'dups' && App.view === 'tools') render(); return; }
    if (dupErr) { body.append(h('div', { class: 'warn' }, dupErr)); return; }
    if (!dups.groups.length) {
      body.append(Util.blank('i-check', T('Keine doppelten Dateien'), T('Jede Datei liegt nur einmal in der Bibliothek.')));
      return;
    }
    const has = k => k === 'all' || dups.groups.some(g => g.kind === k);
    if (!has(dupKind)) dupKind = 'all';
    const shown = dups.groups.filter(g => dupKind === 'all' || g.kind === dupKind);
    const tot = dupTotals();
    const run = async () => {
      const picked = dups.groups.flatMap(g => [...dupState(g)]);
      const files = picked.filter(k => typeof k === 'number'), loose = picked.filter(k => typeof k === 'string').map(k => k.slice(2));
      if (!picked.length) return;
      // M7: angehakte Kopien in Freigaben, die auch andere sehen – sind danach auch für sie weg
      const others = dups.groups.reduce((n, g) => n + g.copies.filter(c => c.shared && dupState(g).has(ck(c))).length, 0);
      if (!await Ask.confirm(T('{0} Kopien in den Papierkorb legen?\n\nVon jeder Datei bleibt die mit „Bleibt“ markierte. Vorher vergleicht Unforget jede Kopie Byte für Byte mit ihr – was nicht genau gleich ist, bleibt liegen. „Rückgängig“ und der Papierkorb holen alles zurück.', nf(picked.length)) +
        (others ? '\n\n' + T('Achtung: {0} davon liegen in Freigaben, die auch andere sehen – dort sind sie danach auch für sie weg.', nf(others)) : ''), { ok: T('In den Papierkorb') })) return;
      let r;
      try { r = await Api.invoke('dups_trash', { files, loose }); } catch (e) { Ask.alert(I18n.msg(String(e))); return; }
      await loadDups();
      render();
      Files.toast(T('{0} Kopien im Papierkorb · {1} frei', nf(r.done), Util.fmtBytes(r.bytes)),
        r.done ? h('button', { onclick: async () => {
          try { await Api.invoke('trash_restore', { ids: null, batch: r.batch }); } catch (e) { Ask.alert(I18n.msg(String(e))); }
          document.querySelector('.toast')?.remove();
          await loadDups(); render();
        } }, T('Rückgängig')) : null);
      const notes = [...r.skipped, ...r.failed];
      if (notes.length) Ask.alert(T('{0} Dateien sind geblieben:', nf(notes.length)) + '\n' + notes.slice(0, 15).join('\n') + (notes.length > 15 ? '\n…' : ''));
    };
    body.append(h('div', { class: 'trash-bar dup-bar' },
      h('div', { class: 'dup-sum' },
        // Zahl und Einheit nie getrennt umbrechen („399 KB“, „6 Kopien“)
        h('b', {}, T('{0} Dateien mehrfach · {1} Kopien · {2} frei', nf(dups.groups.length), nf(tot.files), Util.fmtBytes(tot.bytes)).replace(/(\d) /g, '$1 ')),
        Util.info(T('Gleicher Inhalt an mehreren Orten – zum Beispiel ein Foto im Kamera-Ordner und noch einmal unter „Download“. Unforget zeigt so ein Foto nur einmal, die Kopien belegen aber Platz.\n\nAngehakt = kommt in den Papierkorb. Vorgeschlagen bleibt die Datei im eigentlichen Ordner (nicht Download, WhatsApp oder „_Duplikate“), ohne „Kopie“ im Namen, sonst die älteste. Eine Datei bleibt immer.') +
          (Api.server ? '\n\n' + T('Gezeigt werden nur Dateien, deren Kopien du alle sehen darfst. Wo du nur lesen darfst, bleibt die Datei. Kopien in Freigaben, die auch andere sehen, bleiben bevorzugt und sind nie vorausgewählt.') : ''))),
      h('button', { class: 'primary', disabled: !tot.files, onclick: run }, T('{0} Kopien in den Papierkorb', nf(tot.files)))));
    if (DUP_KINDS.filter(([k]) => has(k)).length > 2) {
      body.append(h('div', { class: 'seg dup-kinds' }, DUP_KINDS.filter(([k]) => has(k)).map(([k, l]) =>
        h('button', { class: k === dupKind ? 'on' : '', 'aria-pressed': String(k === dupKind), onclick: () => { dupKind = k; dupShow = 60; render(); } }, T(l)))));
    }
    const list = h('div', { class: 'dup-list' });
    for (const g of shown.slice(0, dupShow)) {
      const s = dupState(g);
      const staying = g.copies.filter(c => !s.has(ck(c))).length;
      const rows = g.copies.map(c => {
        const gone = s.has(ck(c));
        // die letzte bleibende Datei lässt sich nicht anhaken; schreibgeschützte bleiben immer
        const fixed = c.locked || (!gone && staying <= 1);
        const box = h('input', { type: 'checkbox', checked: gone, disabled: fixed,
          'aria-label': T('„{0}“ in den Papierkorb', c.name),
          onchange: e => { e.target.checked ? s.add(ck(c)) : s.delete(ck(c)); dupRerender(); } });
        return h('div', { class: 'dup-row' + (gone ? ' gone' : ''), title: c.path },
          h('label', { class: 'dup-chk pick' }, box),
          h('div', { class: 'grow dup-where' }, h('div', { class: 'ell dup-name' }, c.name), h('div', { class: 'hint ell' }, shortFolder(c.folder)),
            // M8: darf umbrechen (Handy 360 dp), damit der Name der Freigabe immer lesbar bleibt
            c.shared ? h('div', { class: 'hint dup-shared' }, Util.icon('i-people', 'ic sm'), h('span', {}, T('auch für andere sichtbar (Freigabe „{0}“)', c.shared))) : null),
          h('span', { class: 'hint dup-date' }, Util.fmtDate(new Date(c.mtime))),
          gone ? h('span', { class: 'tag del' }, T('→ Papierkorb')) : c.locked ? h('span', { class: 'tag' }, T('Nur lesen')) : h('span', { class: 'tag ok' }, T('Bleibt')));
      });
      list.append(h('div', { class: 'dup-group card' },
        h('div', { class: 'dup-thumb tile' }, h('img', { 'data-src': Api.thumb(g.asset), alt: '', draggable: 'false', onerror: e => e.target.parentNode.classList.add('broken') })),
        h('div', { class: 'grow dup-copies' },
          h('div', { class: 'hint' }, T('{0} Kopien · je {1}', nf(g.copies.length), Util.fmtBytes(g.size))),
          ...rows)));
    }
    body.append(list);
    if (shown.length > dupShow) body.append(h('div', { class: 'row' }, h('button', { onclick: () => { dupShow += 120; dupRerender(); } },T('Weitere {0} anzeigen', nf(shown.length - dupShow)))));
  }

  // Protokoll bzw. exportierte Dokumente zeigen: PC im Explorer; Handy (kein Explorer) Protokoll als Liste in der App,
  // ZIP der Dokumente ueber das Teilen-Menue
  async function showResult(path, pack) {
    if (!App.mobile) return Api.invoke('reveal_path', { path }).catch(e => Ask.alert(T(String(e))));
    const share = () => Api.invoke('file_share', { path, title: pack ? T('Dokumente') : T('Protokoll') }).catch(e => Ask.alert(T(String(e))));
    if (pack) return share();
    let text;
    try { text = await Api.invoke('log_read', { path }); } catch (e) { return Ask.alert(T(String(e))); }
    // CSV „Quelle;Ziel;Status“ (Felder in Anfuehrungszeichen) -> Zeilen; am Handy nur Dateinamen, ganzer Pfad beim Antippen
    const fields = line => { const out = []; let cur = '', q = false;
      for (let i = 0; i < line.length; i++) { const ch = line[i];
        if (q) { if (ch === '"' && line[i + 1] === '"') { cur += '"'; i++; } else if (ch === '"') q = false; else cur += ch; }
        else if (ch === '"') q = true; else if (ch === ';') { out.push(cur); cur = ''; } else cur += ch; }
      out.push(cur); return out; };
    const rows = text.split(/\r?\n/).slice(1).filter(l => l.trim()).map(fields);
    const base = p => (p || '').split(/[\\/]/).pop();
    const list = h('div', { class: 'log-list' }, rows.length ? rows.map(([a, b, s]) => h('details', { class: 'log-row' },
      h('summary', {}, h('span', { class: 'log-st' + (/fehler|error/i.test(s) ? ' warn' : '') }, s), ' ', base(a) || base(b), b && base(b) !== base(a) ? ` → ${base(b)}` : ''),
      h('div', { class: 'hint' }, a), b ? h('div', { class: 'hint' }, '→ ' + b) : null)) : h('p', { class: 'hint' }, T('Leer')));
    const a = await Ask.confirm(h('div', { class: 'log-view' }, h('b', {}, T('Protokoll')), h('p', { class: 'hint' }, T('{0} Einträge', nf(rows.length))), list),
      { kind: 'wide', ok: T('Schließen'), cancel: '', extra: [{ label: T('Teilen …'), value: 'share' }] });
    if (a === 'share') share();
  }

  async function undo(id) {
    const j = (journals || await Api.invoke('journal_list').catch(() => [])).find(x => x.id === id);
    const txt = j ? T('Diesen Lauf zurücknehmen?\n\n{0} Dateien kommen an ihren alten Platz, {1} Kopien werden entfernt (nur wenn sie noch genau dem Original gleichen).', nf(j.moves), nf(j.copies)) : T('Diesen Lauf zurücknehmen?');
    if (!await Ask.confirm(txt, { ok: T('Zurücknehmen') })) return;
    lastResult = null;
    try {
      await Api.invoke('journal_undo', { id, lang: I18n.lang });
      task = { running: true, task: 'undo', done: 0, total: (j?.moves || 0) + (j?.copies || 0) };
      progress();
    } catch (e) { Ask.alert(T(String(e))); }
  }

  // Album/Person: Auswahl mitgeben und Export bzw. Ordnen oeffnen
  function exportIds(ids, label) {
    given = { ids, label };
    scope = 'given';
    tab = 'export';
    load();
    cfg.area = 'photos';
    App.show('tools');
  }
  // aus „Dokumente“: Ordnen fuer Dokumente oeffnen (aktuelle Auswahl, wenn gefiltert)
  function organizeDocs() {
    load();
    cfg.area = 'documents';
    given = null;
    scope = Docs.current().filtered ? 'docs' : 'all';
    tab = 'organize';
    pref.set('toolsTab', tab);
    save();
    App.show('tools');
  }

  function init() {
    Api.listen('task-progress', p => {
      task = p;
      if (!p.running) {
        lastResult = p;
        task = null;
        if (App.view === 'tools') { if (tab === 'history') render(); else { progress(); preview(); } }
      } else progress();
    });
    Api.invoke('task_status').then(p => { if (p?.running) task = p; }).catch(() => {});
  }

  const show = () => { libCount = null; render(); };
  // nur zum Testen (UNFORGET_VIEW=tools:demo:<Ordner>): Kopieren ohne Rueckfrage starten
  async function demo(target) {
    load();
    cfg = { ...cfg, mode: 'copy', target };
    await Api.invoke('organize_run', { cfg: { ...cfg, lang: I18n.lang }, scope: null, deleteWithoutTrash: false }).catch(e => Api.log('demo', String(e)));
  }
  const setTab = t => { tab = t; pref.set('toolsTab', t); };
  // Seite öffnen (aus „Ordner“): organize | export | history
  const open = t => { if (t === 'dups') { dups = null; dupErr = null; dupKind = 'all'; dupShow = 60; } setTab(t); App.show('tools'); };
  // aus „Dokumente“: Export der Dokumente öffnen
  const exportDocs = () => { exp = { ...(exp || pref.get('export', {})), area: 'documents' }; pref.set('export', exp); open('export'); };
  const relabel = () => { if (App.view === 'tools' || inTrash()) render(); };
  const changedLib = () => {
    if (App.view === 'tools' && tab === 'organize' && !task?.running) preview();
    if (inTrash()) render();
  };
  return { init, show, open, relabel, changed: changedLib, exportIds, organizeDocs, exportDocs, setTab, demo };
})();
