// Personen: alle benannten Personen (Klick = alle Fotos der Person) und die Zahl der offenen Fragen (facequiz.js).
// Aehnliche Gesichter ordnet Unforget von selbst zu, bestaetigen muss man nichts (A4.10–A4.14).
// „Von Hand sortieren“ (Menue ⋯) wie in Sort My Pictures: Gruppen benennen, zusammenfuehren (gleicher Name),
// Gesichter per Drag & Drop, Rahmen oder Rechtsklick verschieben.
// Die Rechnung (Gruppieren, Vorschlaege, Fragen) laeuft in Rust (people.rs), hier nur Anzeige.
// Besondere Namen: '#none' = „Nicht zugeordnet“, '#ignore' = fremd / kein Gesicht, '!Name' = sicher nicht diese Person.
const People = (() => {
  const { h, pref } = Util;
  let box = null, view = null, expanded = null, showIgnored = false, person = null, loading = null;
  let manual = false;     // „Von Hand sortieren“
  const sel = new Set();  // ausgewaehlte Gesichter (Strg/Umschalt + Klick, Rahmen)
  let order = [], lastClicked = null;
  let twice = new Set();  // bestaetigte Gesichter einer Person, die auf demselben Foto mehrmals vorkommt
  let faceById = new Map();
  const face = id => Api.face(id);
  const dateOf = f => new Date(f.t);
  // noch nicht untersuchte Fotos: das Handy erkennt Gesichter nicht selbst, dort ginge die Zahl nie weg (A4.18)
  const waiting = p => App.mobile && !Api.server ? 0 : p.pending;

  // Feste Reihenfolge der unbenannten Gruppen: Rust gibt jeder Gruppe eine feste Kennung (people.rs stable_ids,
  // bleibt bei denselben Gesichtern gleich); der Platz haengt an dieser Kennung – neue Gruppen kommen ans Ende
  const rankOf = new Map();
  let nextRank = 0;
  const rank = id => { if (!rankOf.has(id)) rankOf.set(id, nextRank++); return rankOf.get(id); };
  const stableOrder = groups => { groups.forEach(g => rank(g.id)); return [...groups].sort((a, b) => rank(a.id) - rank(b.id)); };

  // Platzhalter: verschwindet eine Gruppe durch Zuordnen/Ignorieren, bleibt an ihrer Stelle „✓ P2 zugeordnet“,
  // bis man die Ansicht verlaesst – nichts rueckt nach. „Rueckgaengig“ nur beim letzten Schritt (people_undo).
  const ghosts = new Map();   // Gruppen-Kennung -> { text, step, ids }
  let shown = [];             // zuletzt gezeigte unbenannte Gruppen [{ id, ids }]
  const seen = new Set();     // einmal gezeigte Gruppen bleiben sichtbar, auch wenn sie klein werden
  // Buendel nach „Alle uebernehmen“: ein spaeterer Vorschlag fuer dieselbe Person ist eine neue Karte (am Ende),
  // an der alten Stelle steht der Platzhalter
  const taken = new Map();    // Name -> Zaehler
  let step = 0, diffed = 0;   // step: Zaehler der eigenen Zuordnungen (je ein Schritt in people_undo)
  // neuer Schritt: Namen aus zurueckgenommenen Schritten der Platzhalter vergessen
  const bump = () => { step++; for (const gh of ghosts.values()) if (gh.names) gh.names = gh.names.filter(([s]) => s < step); };
  const renamed = (old, n) => {
    bump();
    for (const gh of ghosts.values()) if (gh.names && gh.names[gh.names.length - 1][1] === old) gh.names.push([step, n]);
  };
  // nach einer Zuordnung: verschwundene Gruppen -> Platzhalter; Text danach, wohin ihre Gesichter gingen
  // now: Kennungen der jetzt vorhandenen Gruppen und Buendel
  function makeGhosts(p, now) {
    if (diffed === step) return;
    diffed = step;
    const where = new Map();
    for (const g of p.groups) for (const f of g.faces) where.set(f.id, g.name ? 'n:' + g.name : 'g');
    for (const f of p.unassigned) where.set(f.id, 'none');
    for (const g of p.ignored_groups) for (const f of g) where.set(f.id, 'ignore');
    for (const s of shown) {
      if (now.has(s.id) || ghosts.has(s.id)) continue;
      const cnt = new Map();
      for (const id of s.ids) { const w = where.get(id); if (w) cnt.set(w, (cnt.get(w) || 0) + 1); }
      const [w] = [...cnt].sort((a, b) => b[1] - a[1])[0] || [];
      if (!w || w === 'g') continue;  // in einer anderen Gruppe aufgegangen
      const named = w.startsWith('n:');
      const text = w === 'ignore' ? T('Ignoriert') : w === 'none' ? T('Nicht zugeordnet') : T('{0} zugeordnet', w.slice(2));
      // names: [Schritt, Name] – Umbenennen haengt an, Rueckgaengig (step sinkt) zeigt wieder den alten
      ghosts.set(s.id, { text, ok: named, step, ids: s.ids, names: named ? [[step, w.slice(2)]] : null });
      if (expanded === s.id) expanded = null;
    }
  }
  // nach Rueckgaengig: die zurueckgekommene Gruppe bekommt den Platz ihres Platzhalters
  function restoreGhosts(p) {
    for (const [gid, gh] of ghosts) {
      if (gh.step <= step) continue;
      ghosts.delete(gid);
      if (gid.startsWith('s:')) {
        // Buendel: wieder die alte Kennung (und damit die alte Stelle)
        const k = gid.slice(2), i = k.lastIndexOf('#');
        taken.set(i < 0 ? k : k.slice(0, i), i < 0 ? 0 : +k.slice(i + 1));
        continue;
      }
      const ids = new Set(gh.ids);
      const g = p.groups.find(x => !x.name && x.faces.filter(f => ids.has(f.id)).length * 2 >= ids.size);
      if (g && g.id !== gid) rankOf.set(g.id, rank(gid));
    }
  }
  function ghostEl(gid, gh, canUndo) {
    return h('div', { class: 'pcard pghost' },
      h('span', {}, (gh.ok ? '✓ ' : '') + (gh.names ? T('{0} zugeordnet', gh.names.filter(([s]) => s <= step).pop()[1]) : gh.text)),
      canUndo && gh.step === step ? h('button', { onclick: undo }, T('Rückgängig')) : null);
  }
  // Gesichter nach Aufnahmedatum, mit der Jahreszahl als Trenner zwischen den Jahren
  function byYear(faces, make) {
    const out = [];
    let y = null;
    for (const f of [...faces].sort((a, b) => a.t - b.t)) {
      const fy = dateOf(f).getFullYear();
      if (fy !== y) { y = fy; out.push(h('div', { class: 'yr' }, h('span', {}, String(fy)))); }
      out.push(make(f));
    }
    return out;
  }
  // bestes bestaetigtes Gesicht als Bild der Person
  const cover = g => (g.faces.filter(f => !f.auto).sort((a, b) => (b.q ?? 1) - (a.q ?? 1))[0] || g.faces[0])?.id;

  // ---------- Kurze Meldungen ----------
  let toastEl = null, toastT = 0;
  function toast(text) {
    toastEl?.remove();
    toastEl = h('div', { class: 'toast' }, text);
    document.body.append(toastEl);
    clearTimeout(toastT);
    toastT = setTimeout(() => { toastEl?.remove(); toastEl = null; }, 6000);
  }

  // ---------- Laden / Speichern ----------
  async function reload() {
    const my = loading = Api.invoke('people_view');
    try { view = await my; } catch (e) { Api.log('people_view', String(e)); return; }
    if (my !== loading) return;
    render();
  }
  // Gesichter, deren Foto die Person schon hat -> Rueckfrage (wie in Sort My Pictures)
  async function setNames(ids, name) {
    if (!ids.length) return;
    if (name && name[0] !== '#' && name[0] !== '!') {
      const clash = await Api.invoke('people_clash', { ids, name }).catch(() => []);
      if (clash.length) {
        const n = new Set(clash.map(id => faceById.get(id)?.a)).size;
        const all = clash.length === ids.length;
        if (!await Ask.confirm(all
          ? T('{0} ist auf diesem Foto schon vorhanden.\n\nOK = trotzdem zuordnen\nAbbrechen = nichts ändern', name)
          : T('{0} ist auf {1} dieser Fotos schon vorhanden.\n\nOK = trotzdem alle zuordnen\nAbbrechen = diese Gesichter auslassen, die anderen zuordnen', name, n))) {
          if (all) return;
          const skip = new Set(clash);
          ids = ids.filter(id => !skip.has(id));
        }
      }
    }
    bump();
    await Api.invoke('people_set', { ids, name: name || null }).catch(e => Ask.alert(String(e)));
    await reload();
  }
  // ganze Gruppe(n) per Vorschlag zuordnen (Regeln aus cluster.rs: Person schon auf dem Foto -> zweitbeste)
  async function assignSuggest(ids, name) {
    sel.clear(); closeMenu(); bump();
    await Api.invoke('people_assign', { ids, name, skip: [] }).catch(e => Ask.alert(String(e)));
    await reload();
  }
  // Mitglieder am Server ordnen nicht zu: kein Rückgängig (der Verlauf gehört dem Verwalter)
  const canUndo = () => view?.questions != null;
  const undoButton = () => {
    const b = document.getElementById('pplUndo');
    b.disabled = !view?.can_undo;
    b.hidden = !view?.face_count || !canUndo();
  };
  async function undo() {
    if (!canUndo()) return;
    const had = view.can_undo;
    const n = await Api.invoke('people_undo').catch(() => null);
    const done = n || (n === 0 && had);  // 0 trotz offenem Schritt: verbraucht, ändert aber nichts (z. B. vom Abgleich überholt)
    if (done && person?.was.at(-1)?.[0] === step) person.gid = person.was.pop()[1];  // zurück zur Person vor dem Umbenennen
    if (done && step > 0) { step--; diffed = step; }
    toast(n ? T('Rückgängig: {0} Gesichter', n) : done ? T('Nichts zurückgenommen: Das würde an den Namen nichts ändern.') : T('Nichts zum Rückgängigmachen.'));
    await reload();
  }

  // Namen setzen und Auswahl leeren
  let afterAssign = null;  // z. B. Bildansicht neu zeichnen
  const assign = async (ids, name) => { sel.clear(); closeMenu(); await setNames(ids, name); const f = afterAssign; afterAssign = null; f?.(); };
  const askName = async () => ((await Ask.prompt(T('Name der Person:'), '', { list: 'personNames' })) || '').trim();
  const refreshSel = () => {
    box?.querySelectorAll('.face').forEach(el => el.classList.toggle('sel', sel.has(+el.dataset.id)));
    updateSelInfo();
  };

  // ---------- Rechtsklick-Menue: Gesichter einer Person zuweisen ----------
  let menu = null;
  function closeMenu() { menu?.remove(); menu = null; }
  // ids: zuzuweisende Gesichter (Standard: Auswahl); onDone: nach dem Zuweisen (z. B. aus der Bildansicht)
  async function showMenu(x, y, ids = [...sel], onDone = null) {
    closeMenu();
    if (!view) await reload();
    afterAssign = onDone;
    const named = (view?.groups || []).filter(g => g.name).sort((a, b) => a.name.localeCompare(b.name));
    const inp = h('input', { type: 'text', placeholder: T('Name eintippen …') });
    const list = h('div', { class: 'cm-list' });
    const item = (label, fn, cls = '') => h('button', { class: 'cm-item ' + cls, onclick: fn }, label);
    // Lage: am Mauszeiger; passt es unten nicht, nach oben aufklappen (nach jedem Fuellen neu, die Liste aendert die Hoehe)
    const place = () => {
      if (!menu || App.mobile) return;
      const r = menu.getBoundingClientRect();
      menu.style.left = Math.max(4, Math.min(x, innerWidth - r.width - 4)) + 'px';
      const top = y + r.height <= innerHeight - 4 ? y : y - r.height;
      menu.style.top = Math.max(4, Math.min(top, innerHeight - r.height - 4)) + 'px';
    };
    const fill = () => {
      const q = inp.value.trim(), ql = q.toLowerCase();
      list.replaceChildren();
      const m = named.filter(g => g.name.toLowerCase().includes(ql))
        .sort((a, b) => (b.name.toLowerCase() === ql) - (a.name.toLowerCase() === ql) || (b.name.toLowerCase().startsWith(ql)) - (a.name.toLowerCase().startsWith(ql)));
      for (const g of m.slice(0, 40)) {
        list.append(item([h('img', { src: face(cover(g)) }), h('b', {}, g.name), h('span', { class: 'hint' }, g.faces.length)], () => assign(ids, g.name)));
      }
      if (q && !named.some(g => g.name.toLowerCase() === ql)) list.append(item('+ ' + T('Neue Person „{0}“', q), () => assign(ids, q), 'new'));
      if (!list.children.length) list.append(h('div', { class: 'hint' }, T('Noch keine Personen – Namen eintippen und Enter.')));
      place();
    };
    inp.oninput = fill;
    inp.onkeydown = e => {
      if (e.key === 'Enter') list.querySelector('button')?.click();
      if (e.key === 'Escape') { e.stopPropagation(); closeMenu(); }
    };
    menu = h('div', { class: 'ctxmenu' },
      h('div', { class: 'cm-head' }, T('{0} Gesichter zuweisen an:', ids.length)), inp, list, h('hr'),
      item(T('Nicht zugeordnet'), () => assign(ids, '#none')),
      item(T('Kein Gesicht (ausblenden)'), () => assign(ids, '#ignore')),
      onDone ? item(T('Name entfernen'), () => assign(ids, null)) : item(T('Auswahl aufheben'), () => { sel.clear(); closeMenu(); refreshSel(); }));
    // Handy: als Blatt von unten (wie die anderen Menues)
    if (App.mobile) menu.classList.add('sheetmenu');
    document.body.append(menu);
    fill();
    inp.focus();
  }
  document.addEventListener('mousedown', e => { if (menu && !menu.contains(e.target)) closeMenu(); }, true);

  // ---------- Rahmen: auf freier Flaeche ziehen markiert alle Gesichter im Rechteck (Strg = dazu) ----------
  function lasso(el) {
    el.addEventListener('mousedown', e => {
      if (e.button !== 0 || e.target.closest('.face, button, input, select, textarea, a, .pchip, .pavatar, label')) return;
      if (e.offsetX > e.target.clientWidth) return;  // Bildlaufleiste
      const x0 = e.clientX, y0 = e.clientY, add = e.ctrlKey || e.metaKey || e.shiftKey;
      const base = add ? new Set(sel) : new Set();
      const faces = [...el.querySelectorAll('.face')].map(f => [f, f.getBoundingClientRect()]);
      let rect = null;
      e.preventDefault();
      const move = m => {
        if (!rect && Math.hypot(m.clientX - x0, m.clientY - y0) < 6) return;
        if (!rect) { rect = h('div', { class: 'lasso' }); document.body.append(rect); }
        const l = Math.min(x0, m.clientX), t = Math.min(y0, m.clientY), r = Math.max(x0, m.clientX), b = Math.max(y0, m.clientY);
        Object.assign(rect.style, { left: l + 'px', top: t + 'px', width: (r - l) + 'px', height: (b - t) + 'px' });
        sel.clear();
        for (const id of base) sel.add(id);
        for (const [f, fr] of faces) if (fr.right > l && fr.left < r && fr.bottom > t && fr.top < b) sel.add(+f.dataset.id);
        refreshSel();
      };
      const up = () => { removeEventListener('mousemove', move); removeEventListener('mouseup', up); rect?.remove(); };
      addEventListener('mousemove', move);
      addEventListener('mouseup', up);
    });
  }

  const setDone = (g, done) => Api.invoke('people_done', { name: g.name, done }).then(() => true, e => { Ask.alert(T(String(e))); return false; });

  async function resetAll() {
    if (!await Ask.confirm(T('Alle Namen und Ausschlüsse der Gesichter löschen? Unforget vergisst dabei auch, wie die Personen aussehen. (Die Erkennung selbst bleibt gespeichert.)'), { ok: T('Löschen'), danger: true })) return;
    const r = await Api.invoke('people_reset').catch(e => { Ask.alert(T(String(e))); return null; });
    await reload();
    if (!r) return;
    toast(r.n ? T('{0} Zuordnungen gelöscht – Strg+Z macht es rückgängig.', r.n)
      : r.done && r.asked ? T('„Fertig“ ist überall entfernt, übersprungene Fragen werden wieder gestellt – Strg+Z macht es rückgängig.')
      : r.done ? T('„Fertig“ ist bei allen Personen entfernt – Strg+Z macht es rückgängig.')
      : r.asked ? T('Übersprungene Fragen werden wieder gestellt – Strg+Z macht es rückgängig.') : T('Es war kein Name vergeben.'));
  }

  // Ziel fuer Drag & Drop: onDrop(ids) bekommt die gezogenen Gesichter
  function dropTarget(el, onDrop) {
    el.addEventListener('dragover', e => { if (e.dataTransfer.types.includes('application/x-faces')) { e.preventDefault(); el.classList.add('over'); } });
    el.addEventListener('dragleave', e => { if (!el.contains(e.relatedTarget)) el.classList.remove('over'); });
    el.addEventListener('drop', e => {
      e.preventDefault();
      el.classList.remove('over');
      document.body.classList.remove('dragging-faces');
      const ids = JSON.parse(e.dataTransfer.getData('application/x-faces') || '[]');
      if (ids.length) onDrop(ids);
    });
    return el;
  }

  // Fotos zu Gesichtern in der Bildansicht oeffnen (nach Datum, beim angeklickten)
  async function openPhotos(faces, at = null) {
    const ids = [...new Set(faces.map(f => f.a))];
    const tl = await Api.invoke('photos_of', { ids }).catch(() => null);
    if (!tl?.ids.length) return;
    Viewer.open(tl, Math.max(0, at == null ? 0 : tl.ids.indexOf(at)));
  }

  // Ein Gesicht: ziehen, Strg+Klick auswaehlen, Klick oeffnet die Bildansicht
  function faceEl(f, list, { group = null, removeTo = '#none', small = false, blk = null } = {}) {
    order.push(f.id);
    const two = group?.name && twice.has(f.id);
    const mark = blk ? (blk.alt ? blk.alt + '?' : '≠') : null;
    const blkTitle = blk ? (blk.alt ? T('{0} ist auf diesem Foto schon – passt am zweitbesten zu {1}, wird {1} zugeordnet', group.suggest[0], blk.alt)
      : T('{0} ist auf diesem Foto schon – wird nicht {0} zugeordnet', group.suggest[0])) : '';
    const auto = f.auto && group?.name, ask = f.ask && group?.name;
    const el = h('div', { class: 'face' + (ask ? ' auto' : '') + (sel.has(f.id) ? ' sel' : '') + (small ? ' small' : '') + (blk ? ' blk' : '') + (two ? ' twice' : ''),
      draggable: 'true', 'data-id': f.id, 'data-alt': mark },
      h('img', { 'data-src': face(f.id), draggable: 'false',
        title: Util.fmtDate(dateOf(f)) + (blkTitle ? '\n' + blkTitle : '') + (two ? '\n' + T('{0} ist auf diesem Foto mehrmals zugeordnet – das geht nicht.', group.name) : '') +
          (auto ? ` (${T('automatisch zugeordnet')}, ${Math.round((f.sim ?? 0) * 100)} %)` : '') + '\n' +
          T('Strg+Klick: auswählen · Umschalt+Klick: Bereich · auf freier Fläche ziehen: Rahmen · Rechtsklick: Namen zuweisen') }),
      small ? null : [
        ask ? h('button', { class: 'ok', title: T('Ja, das ist {0}', group.name), onclick: e => { e.stopPropagation(); assign([f.id], group.name); } }, '✓') : null,
        h('button', { title: removeTo === '#ignore' ? T('Kein Gesicht / endgültig ausblenden') : removeTo[0] === '!' ? T('Nicht {0}', removeTo.slice(1)) : T('Nicht diese Person – nach „Nicht zugeordnet“'),
          onclick: e => { e.stopPropagation(); assign(sel.has(f.id) ? [...sel] : [f.id], removeTo); } }, Util.icon('i-close'))]);
    el.addEventListener('click', e => {
      if (e.shiftKey && lastClicked && order.includes(lastClicked)) {
        const a = order.indexOf(lastClicked), b = order.indexOf(f.id);
        for (const id of order.slice(Math.min(a, b), Math.max(a, b) + 1)) sel.add(id);
        refreshSel();
        return;
      }
      if (e.ctrlKey || e.metaKey) {
        if (sel.has(f.id)) sel.delete(f.id); else sel.add(f.id);
        lastClicked = f.id;
        refreshSel();
        return;
      }
      openPhotos(list, f.a);
    });
    el.addEventListener('dragstart', e => {
      const ids = sel.has(f.id) ? [...sel] : [f.id];
      e.dataTransfer.setData('application/x-faces', JSON.stringify(ids));
      e.dataTransfer.effectAllowed = 'move';
      document.body.classList.add('dragging-faces');
    });
    el.addEventListener('dragend', () => document.body.classList.remove('dragging-faces'));
    el.addEventListener('contextmenu', e => {
      e.preventDefault();
      if (!sel.has(f.id)) { sel.clear(); sel.add(f.id); lastClicked = f.id; refreshSel(); }
      showMenu(e.clientX, e.clientY);
    });
    return el;
  }

  function updateSelInfo() {
    const el = box?.querySelector('#pplSel');
    if (!el) return;
    el.hidden = !sel.size;
    el.querySelector('span').textContent = T('{0} Gesichter ausgewählt – ziehen oder:', sel.size);
  }

  const opt = (key, label, def = false) => {
    const i = h('input', { type: 'checkbox', checked: pref.get(key, def), onchange: e => { pref.set(key, e.target.checked); render(); } });
    return h('label', { class: 'opt' }, i, label);
  };

  function render() {
    if (!box || App.view !== 'people') return;
    if (view) prepare(view);
    if (person) return renderPerson();
    const scroll = box.scrollTop;
    order = [];
    closeMenu();
    const p = view;
    const info = document.getElementById('pplInfo');
    if (!p) { box.replaceChildren(h('div', { class: 'hint pad loading' }, T('Lade …'))); reload(); return; }
    restoreGhosts(p);
    // Knoepfe oben nur, wenn es Gesichter gibt
    undoButton();
    document.getElementById('pplMore').hidden = !p.face_count;
    // 1.2.10: nach dem Start, bis die gespeicherte Einteilung geladen ist (sonst stünde hier „keine Gesichter“)
    if (p.loading) {
      info.textContent = '';
      box.replaceChildren(h('div', { class: 'hint pad loading' }, T('Gesichter werden sortiert …')));
      return;
    }
    if (!p.face_count) {
      info.textContent = '';
      // Handy (0.3.0): keine eigene Gesichtserkennung – Personen und Namen kommen per Abgleich vom PC
      if (App.mobile) {
        box.replaceChildren(h('div', { class: 'empty welcome' },
          h('h2', {}, T('Personen')),
          h('p', {}, T('Gesichter erkennt und benennt Unforget am PC. Die Namen kommen beim Abgleich hierher – dann findest du hier alle Personen und kannst nach ihnen suchen.'))));
        return;
      }
      box.replaceChildren(h('div', { class: 'empty' }, h('p', {}, p.pending
        ? T('Die Gesichtserkennung läuft im Hintergrund – noch {0} Fotos.', p.pending.toLocaleString(Util.locale()))
        : T('Noch keine Gesichter erkannt. Die Erkennung läuft beim Indexieren im Hintergrund (Einstellungen → Gesichtserkennung).'))));
      return;
    }
    const named = p.groups.filter(g => g.name).sort((a, b) => a.name.localeCompare(b.name));
    if (!manual) return renderPeople(p, named, scroll);
    const minG = App.settings.faceMinGroup || 3;
    const showSmall = pref.get('pplSmall', false);
    const allUnnamed = p.groups.filter(g => !g.name);
    // Buendel: alle unbenannten Gruppen mit demselben Namensvorschlag als EINE Karte „P1? · n Gesichter aus m Gruppen“
    // (oben, vor den Gruppen ohne Vorschlag); Gesichter nach Sicherheit (Aehnlichkeit zur vorgeschlagenen Person)
    const byName = new Map();
    for (const g of allUnnamed) if (g.suggest) { if (!byName.has(g.suggest[0])) byName.set(g.suggest[0], []); byName.get(g.suggest[0]).push(g); }
    const size = gs => gs.reduce((s, g) => s + g.faces.length, 0);
    const allBundles = stableOrder([...byName].sort((a, b) => size(b[1]) - size(a[1])).map(([name, gs]) => ({
      id: 's:' + name + (taken.get(name) ? '#' + taken.get(name) : ''), name, groups: gs, blk: gs.flatMap(g => g.blk),
      faces: gs.flatMap(g => g.faces).sort((a, b) => (b.sim ?? 0) - (a.sim ?? 0)) })));
    // kleine Buendel (unter faceMinGroup Gesichtern) wie kleine Gruppen nur mit „Kleine Gruppen zeigen“ –
    // sonst je eine fast leere Karte; einmal gezeigte bleiben (nichts rueckt nach)
    const bundles = allBundles.filter(b => showSmall || b.faces.length >= minG || seen.has(b.id));
    const unnamed = stableOrder(allUnnamed.filter(g => !g.suggest)).filter(g => showSmall || g.faces.length >= minG || seen.has(g.id));
    for (const g of [...bundles, ...unnamed]) seen.add(g.id);
    const hidden = allUnnamed.filter(g => !g.suggest).length - unnamed.length +
      allBundles.filter(b => !bundles.includes(b)).reduce((s, b) => s + b.groups.length, 0);
    makeGhosts(p, new Set([...p.groups.map(g => g.id), ...allBundles.map(b => b.id)]));
    shown = [...bundles, ...unnamed].map(g => ({ id: g.id, ids: g.faces.map(f => f.id) }));
    // Karten und Platzhalter in fester Reihenfolge (Buendel-Platzhalter bei den Buendeln)
    const withGhosts = (list, make, bundle) => [...list.map(g => [rank(g.id), () => make(g)]),
      ...[...ghosts].filter(([gid]) => rankOf.has(gid) && gid.startsWith('s:') === bundle).map(([gid, gh]) => [rank(gid), () => ghostEl(gid, gh, p.can_undo)])]
      .sort((a, b) => a[0] - b[0]).map(x => x[1]());
    info.textContent = T('{0} Gesichter · {1} Personen benannt · {2} unbenannte Gruppen', p.face_count, named.length, allUnnamed.length) +
      (hidden ? T(' ({0} kleine ausgeblendet)', hidden) : '') + (p.ignored ? T(' · {0} ignoriert', p.ignored) : '') +
      (waiting(p) ? ' · ' + T('{0} Fotos werden noch untersucht', p.pending.toLocaleString(Util.locale())) : '') +
      (p.busy ? ' · ' + T('Gesichter werden sortiert …') : '');

    const dl = h('datalist', { id: 'personNames' }, named.map(g => h('option', { value: g.name })));
    const out = [dl, h('div', { class: 'phead pmanual' }, h('button', { class: 'back', onclick: () => setManual(false), title: T('Zurück') }, '‹'), h('b', {}, T('Von Hand sortieren')))];

    // Alle Personen als runde Bilder (wie in einer Galerie): Klick zeigt ihre Fotos
    if (named.length) {
      const byCount = [...named].sort((a, b) => b.photos - a.photos || a.name.localeCompare(b.name));
      out.push(h('div', { class: 'pavatars' }, byCount.map(g => dropTarget(h('button', { class: 'pavatar', title: T('{0} Fotos', g.photos), onclick: () => openPerson(g.id) },
        h('img', { src: face(cover(g)) }), h('b', {}, g.name), h('span', { class: 'hint' }, g.photos)), ids => assign(ids, g.name)))));
    }

    // Auswahl-Leiste
    out.push(selBar());

    // Fertige Personen klein als Leiste (bleiben Ziel fuer Drag & Drop)
    const fin = named.filter(g => g.done && expanded !== g.id);
    const open = named.filter(g => !fin.includes(g));
    if (fin.length && !pref.get('pplHideDone', false)) {
      out.push(h('h3', {}, T('Fertig')), h('div', { class: 'ppl-done' }, fin.map(g => dropTarget(h('div', { class: 'pchip', title: T('Klick: wieder aufklappen · Gesichter hierher ziehen = {0}', g.name),
        onclick: async () => { if (await setDone(g, false)) { g.done = false; render(); } } },
        h('img', { src: face(cover(g)) }), h('b', {}, g.name), h('span', {}, g.faces.length)), ids => assign(ids, g.name)))));
    }
    if (open.length) out.push(h('h3', {}, T('Personen')), h('div', { class: 'pcards' }, open.map(card)));
    const ghostsOf = bundle => [...ghosts.keys()].some(gid => gid.startsWith('s:') === bundle);
    if (bundles.length || ghostsOf(true)) out.push(h('h3', {}, T('Vorschläge'), ' ', Util.info(T('„Alle übernehmen“ ordnet alle Gesichter der Karte dieser Person zu. Ist die Person auf einem Foto schon, bekommt das Gesicht die zweitähnlichste. Strg+Z macht es rückgängig.'))),
      h('div', { class: 'pcards' }, withGhosts(bundles, bundleCard, true)));
    if (unnamed.length || ghostsOf(false)) out.push(h('h3', {}, T('Ohne Namen')), h('div', { class: 'hint ppl-how' }, T('Namen eintippen und Enter. Derselbe Name bei mehreren Gruppen führt sie zusammen.')));
    out.push(h('div', { class: 'pcards' }, withGhosts(unnamed.slice(0, 200), card, false)));
    if (unnamed.length > 200) out.push(h('div', { class: 'hint' }, T('… und {0} weitere Gruppen', unnamed.length - 200)));

    // Ignorierte (fremd / kein Gesicht): zugeklappt; aufgeklappt nach Aehnlichkeit gruppiert, um daraus Personen zu machen
    const ig = p.ignored_groups;
    if (ig.length && showIgnored) {
      out.push(h('h3', { class: 'ig-head' }, T('Ignoriert ({0}) – fremd oder kein Gesicht', p.ignored)));
      out.push(h('div', { class: 'hint' }, T('Für eine neue Person: Namen eintippen oder Gesichter markieren und Rechtsklick. „Zurückholen“ macht die Gruppe wieder offen.')));
      out.push(h('div', { class: 'pcards' }, ig.slice(0, 200).map(ignoredCard)));
    }

    // Unten: Nicht zugeordnet + neue Person (beides Ziele fuer Drag & Drop)
    const un = p.unassigned;
    if (!App.mobile) out.push(h('div', { class: 'ppl-bottom' },
      dropTarget(h('div', { class: 'pcard unassigned' },
        h('div', { class: 'pcard-title' }, T('Nicht zugeordnet ({0})', un.length),
          h('span', { class: 'hint' }, ' ' + T('Hierher kommt, was du mit ✕ entfernst. Später auf eine Person ziehen.'))),
        h('div', { class: 'faces' }, byYear(un.slice(0, 400), f => faceEl(f, un, { removeTo: '#ignore' }))),
        un.length > 400 ? h('div', { class: 'hint' }, T('… und {0} weitere', un.length - 400)) : null), ids => assign(ids, '#none')),
      dropTarget(h('div', { class: 'pcard newp', onclick: async () => { if (sel.size) { const n = await askName(); if (n) assign([...sel], n); } } },
        h('div', { class: 'big-plus' }, '+'), h('div', {}, T('Neue Person')), h('div', { class: 'hint' }, T('Gesichter hierher ziehen'))),
        async ids => { const n = await askName(); if (n) assign(ids, n); })));
    box.replaceChildren(...out.flat(Infinity).filter(x => x != null && x !== false));
    box.scrollTop = scroll;
    updateSelInfo();
    requestAnimationFrame(fitMore);
  }

  // Auswahl-Leiste
  const selBar = () => h('div', { id: 'pplSel', class: 'ppl-sel', hidden: !sel.size },
    h('span', {}), h('button', { onclick: e => { const r = e.target.getBoundingClientRect(); showMenu(r.left, r.bottom + 4); } }, T('Namen zuweisen …')),
    h('button', { onclick: async () => { const n = await askName(); if (n) assign([...sel], n); } }, T('Neue Person …')),
    h('button', { onclick: () => assign([...sel], '#none') }, T('Nicht zugeordnet')),
    h('button', { onclick: () => { sel.clear(); render(); } }, T('Auswahl aufheben')));

  // Nachschlagen: Gesicht nach Kennung, Personen mehrmals auf demselben Foto
  function prepare(p) {
    faceById = new Map();
    for (const g of p.groups) for (const f of g.faces) faceById.set(f.id, f);
    for (const f of p.unassigned) faceById.set(f.id, f);
    for (const g of p.ignored_groups) for (const f of g) faceById.set(f.id, f);
    twice = new Set();
    for (const g of p.groups) {
      if (!g.name) continue;
      const by = new Map();
      for (const f of g.faces) if (!f.auto) { if (!by.has(f.a)) by.set(f.a, []); by.get(f.a).push(f.id); }
      for (const v of by.values()) if (v.length > 1) v.forEach(id => twice.add(id));
    }
  }

  function setManual(on) {
    manual = on;
    person = null;
    expanded = null;
    sel.clear();
    render();
    box.scrollTop = 0;
  }

  // ---------- Die Seite: offene Fragen und alle Personen ----------
  function renderPeople(p, named, scroll) {
    document.getElementById('pplInfo').textContent = [named.length === 1 ? T('1 Person') : named.length ? T('{0} Personen', named.length) : '',
      waiting(p) ? T('{0} Fotos werden noch untersucht', p.pending.toLocaleString(Util.locale())) : '',
      p.busy ? T('Gesichter werden sortiert …') : ''].filter(Boolean).join(' · ');
    const out = [h('datalist', { id: 'personNames' }, named.map(g => h('option', { value: g.name })))];
    // Handy: Namen kommen vom PC; Mitglieder am Server werden nicht gefragt (questions = null)
    const n = App.mobile ? null : p.questions;
    if (n) {
      out.push(h('div', { class: 'pask' },
        h('div', { class: 'pask-t' }, h('b', {}, n === 1 ? T('1 offene Frage') : T('{0} offene Fragen', n)),
          h('div', { class: 'hint' }, named.length ? T('Hier ist Unforget unsicher oder kennt die Person noch nicht. Alles andere ist schon zugeordnet.')
            : T('Sag Unforget, wer die Personen sind. Ein paar Fotos genügen, ähnliche Gesichter werden danach von selbst zugeordnet.'))),
        h('button', { class: 'primary', id: 'pplQuiz', onclick: () => FaceQuiz.open() }, T('Fragen beantworten'))));
    } else if (n === 0 && named.length && !p.busy && !p.pending) {
      out.push(h('div', { class: 'hint pask-ok' }, Util.icon('i-check'), T('Keine offenen Fragen')));
    }
    if (named.length) {
      const byCount = [...named].sort((a, b) => b.photos - a.photos || a.name.localeCompare(b.name));
      out.push(h('div', { class: 'pavatars' }, byCount.map(g => h('button', { class: 'pavatar', title: g.photos === 1 ? T('1 Foto') : T('{0} Fotos', g.photos), onclick: () => openPerson(g.id) },
        h('img', { src: face(cover(g)) }), h('b', {}, g.name), h('span', { class: 'hint' }, g.photos)))));
    } else if (App.mobile) {
      out.push(h('div', { class: 'empty welcome' }, h('p', {}, Api.server ? T('Noch keine Namen. Zum Benennen Unforget am PC in einem breiten Fenster öffnen.')
        : T('Noch keine Namen. Vergeben werden sie am PC oder Server und kommen beim Abgleich hierher.'))));
    } else if (n == null) {
      // Mitglied am Server: gefragt wird nur der Verwalter
      out.push(h('div', { class: 'empty' }, h('p', {}, T('Noch keine Namen. Unforget fragt danach den Verwalter dieses Servers. Du kannst Gesichter auch selbst benennen.')),
        h('button', { onclick: () => setManual(true) }, T('Von Hand sortieren'))));
    } else if (!n && !p.busy) {
      out.push(h('div', { class: 'empty' }, h('p', {}, T('Noch keine Namen. Unforget fragt, sobald eine Person auf mindestens 3 Fotos ist.')),
        h('button', { onclick: () => setManual(true) }, T('Von Hand sortieren'))));
    }
    box.replaceChildren(...out);
    box.scrollTop = scroll;
  }

  // ---------- Karten: Raster gleich hoher Karten; zugeklappt zwei Reihen Gesichter, Fusszeile Name/„Name?“ + ⋮ ----------
  const PEEK = 16;  // zugeklappt hoechstens so viele Gesichter (zwei Reihen werden gezeigt, der Rest abgeschnitten)
  const selectAll = ids => { const all = ids.every(id => sel.has(id)); for (const id of ids) all ? sel.delete(id) : sel.add(id); refreshSel(); };
  const moreBtn = (id, n, isOpen) => h('button', { class: 'pmore', title: isOpen ? '' : T('Alle Gesichter zeigen'),
    'data-n': n, onclick: e => { e.stopPropagation(); expanded = isOpen ? null : id; render(); } }, isOpen ? T('Weniger') : T('Alle · {0}', n));
  const dots = items => h('button', { class: 'pdots', title: T('Mehr …'), onclick: e => { e.stopPropagation(); Files.popup(e.currentTarget, items); } }, Util.icon('i-vmore'));
  // Gesichterflaeche: zugeklappt feste Hoehe (zwei Reihen), aufgeklappt alles
  // bySim: aufgeklappt in der gegebenen Reihenfolge (Sicherheit) statt nach Jahren
  function facesBox(list, all, opts, id, isOpen, badges = [], bySim = false) {
    return h('div', { class: 'pbody' },
      h('div', { class: 'faces' }, isOpen && !bySim ? byYear(list, f => faceEl(f, all, opts(f))) : (isOpen ? list : list.slice(0, PEEK)).map(f => faceEl(f, all, opts(f)))),
      badges.filter(Boolean).length ? h('div', { class: 'pbadges' }, badges) : null,
      all.length > 4 || isOpen ? moreBtn(id, all.length, isOpen) : null);
  }
  // „Alle · n“ nur, wenn zugeklappt wirklich Gesichter abgeschnitten sind (haengt von der Kartenbreite ab)
  function fitMore() {
    for (const b of box.querySelectorAll('.pcard:not(.open) .pbody')) {
      const f = b.querySelector('.faces'), m = b.querySelector('.pmore');
      if (f && m) m.hidden = f.scrollHeight <= f.clientHeight + 2 && f.children.length >= +(m.dataset.n || 0);
      const take = b.parentNode.querySelector('.suggest.take'), check = b.parentNode.querySelector('.suggest.check');
      if (take && check) { const cut = !!m && !m.hidden; take.hidden = cut; check.hidden = !cut; }
    }
  }

  // Vorschlag als eine Karte: „P1? · 85 Gesichter aus 12 Gruppen“; ✕ = sicher nicht P1, „Alle uebernehmen“ = ein Schritt
  function bundleCard(b) {
    const ids = b.faces.map(f => f.id);
    const isOpen = expanded === b.id;
    const pseudo = { name: null, suggest: [b.name, 0] };
    const blk = new Map(b.blk.map(([id, alt]) => [id, { alt }]));
    const opts = f => ({ group: pseudo, blk: blk.get(f.id) || null, removeTo: '!' + b.name });
    const el = h('div', { class: 'pcard bundle' + (isOpen ? ' open' : '') },
      h('div', { class: 'pcard-title' }, T('{0}?', b.name),
        h('span', { class: 'hint' }, ' · ' + (b.groups.length > 1 ? T('{0} Gesichter aus {1} Gruppen', ids.length, b.groups.length) : ids.length === 1 ? T('1 Gesicht') : T('{0} Gesichter', ids.length)))),
      facesBox(b.faces, b.faces, opts, b.id, isOpen, [], true),
      h('div', { class: 'pcard-foot' },
        // „Alle uebernehmen“ erst, wenn man alle Gesichter sieht (aufgeklappt oder klein): gemessen ist rund jedes
        // fuenfte Gesicht in einem Vorschlag nicht die Person – blind uebernehmen wuerde Fehler bestaetigen
        // bis 10 Gesichter beide Knoepfe; fitMore laesst „Alle uebernehmen“ nur stehen, wenn nichts abgeschnitten ist
        isOpen || ids.length <= 10
          ? h('button', { class: 'suggest take', title: T('Alle {0} Gesichter {1} zuordnen – ist {1} auf einem Foto schon, bekommt das Gesicht die zweitähnlichste Person. Strg+Z macht es rückgängig.', ids.length, b.name),
            onclick: () => { taken.set(b.name, (taken.get(b.name) || 0) + 1); assignSuggest(ids, b.name); } }, T('Alle übernehmen'))
          : null,
        isOpen ? null : h('button', { class: 'suggest check', hidden: ids.length <= 10, title: T('Alle Gesichter zeigen – passt eines nicht: ✕, dann „Alle übernehmen“'),
          onclick: () => { expanded = b.id; render(); box.querySelector('.pcard.open')?.scrollIntoView({ block: 'nearest' }); } }, T('{0}? · prüfen', b.name)),
        dots([
          [T('Fotos'), () => openPhotos(b.faces)],
          [T('Alle auswählen'), () => selectAll(ids), T('Alle Gesichter dieser Karte auswählen (dann Rechtsklick oder ziehen)')],
          [T('Anderer Name …'), async () => { const n = await askName(); if (n) setNames(ids, n); }],
          'hr',
          [T('Ignorieren'), () => assign(ids, '#ignore'), T('Diese Gesichter ignorieren (keine Person)')]])));
    return dropTarget(el, dropIds => assign(dropIds, b.name));
  }

  function ignoredCard(faces) {
    const ids = faces.map(f => f.id);
    const id = 'i:' + ids[0];
    const isOpen = expanded === id;
    return h('div', { class: 'pcard ignored' + (isOpen ? ' open' : '') },
      facesBox(faces, faces, () => ({ removeTo: '#none' }), id, isOpen),
      h('div', { class: 'pcard-foot' },
        h('input', { type: 'text', list: 'personNames', placeholder: T('Name …'), title: T('{0} Gesichter', faces.length),
          onchange: e => { const n = e.target.value.trim(); if (n) assign(ids, n); } }),
        dots([
          [T('Fotos'), () => openPhotos(faces)],
          [T('Alle auswählen'), () => selectAll(ids), T('Alle Gesichter dieser Gruppe auswählen (dann Rechtsklick oder ziehen)')],
          'hr',
          [T('Zurückholen'), () => assign(ids, null), T('Wieder als offene Gruppe anzeigen')]])));
  }

  function card(g) {
    const ids = g.faces.map(f => f.id);
    const isOpen = expanded === g.id;
    const blk = new Map(g.blk.map(([id, alt]) => [id, { alt }]));
    const opts = f => ({ group: g, blk: blk.get(f.id) || null });
    const autoCount = g.name ? g.faces.filter(f => f.ask).length : 0;
    const twiceFaces = g.name ? g.faces.filter(f => twice.has(f.id)) : [];
    const twiceBadge = twiceFaces.length ? h('span', { class: 'pbadge warn', title: T('{0} ist auf manchen Fotos mehrmals zugeordnet.', g.name) },
      Util.icon('i-warn'), T('{0} doppelt', new Set(twiceFaces.map(f => f.a)).size)) : null;
    const autoBadge = autoCount ? h('span', { class: 'pbadge', title: unsureText(autoCount), 'data-tip': unsureText(autoCount) }, T('{0} unsicher', autoCount)) : null;
    let body;
    if (isOpen && g.name) {
      body = h('div', { class: 'pbody' }, personFaces(g, opts),
        h('div', { class: 'pbadges' }, twiceBadge),
        moreBtn(g.id, g.faces.length, true));
    } else {
      // zugeklappt: bei Personen zuerst die unsicheren
      const list = g.name ? [...g.faces.filter(f => f.ask), ...g.faces.filter(f => !f.ask)] : g.faces;
      body = facesBox(list, g.faces, opts, g.id, isOpen, [autoBadge, twiceBadge]);
    }
    const items = [
      [T('Fotos'), () => openPhotos(g.faces), T('{0} Gesichter · {1} Fotos', g.faces.length, g.photos)],
      [T('Alle auswählen'), () => selectAll(ids), T('Alle Gesichter dieser Gruppe auswählen (dann Rechtsklick oder ziehen)')],
      !g.name && g.suggest ? [T('Anderer Name …'), async () => { const n = await askName(); if (n) setNames(ids, n); }] : null,
      'hr',
      g.name ? [T('Fertig'), async () => {
        if (!await setDone(g, true)) return;
        if (expanded === g.id) expanded = null;
        reload();
      }, T('Mit dieser Person fertig: klein oben ablegen.')]
        : [T('Ignorieren'), () => assign(ids, '#ignore'), T('Diese Gruppe ignorieren (keine Person)')]];
    // Fusszeile: Vorschlag als Knopf „P1?“, sonst das Namensfeld
    const nameField = h('input', { type: 'text', list: 'personNames', value: g.name || '', placeholder: T('Name …'),
      title: T('{0} Gesichter · {1} Fotos', g.faces.length, g.photos),
      onchange: async e => {
        const n = e.target.value.trim();
        if (g.name && n) { if (n !== g.name) { await Api.invoke('people_rename', { old: g.name, new: n }).then(() => renamed(g.name, n), err => Ask.alert(T(String(err)))); await reload(); } }
        else setNames(ids, n || null);
      } });
    const el = h('div', { class: 'pcard' + (isOpen ? ' open' : '') + (g.name ? ' named' : '') },
      body,
      h('div', { class: 'pcard-foot' },
        !g.name && g.suggest ? h('button', { class: 'suggest', title: T('Ähnelt {0} ({1} %) – Klick ordnet die ganze Gruppe {0} zu', g.suggest[0], Math.round(g.suggest[1] * 100)),
          onclick: () => assignSuggest(ids, g.suggest[0]) }, T('{0}?', g.suggest[0])) : nameField,
        dots(items)));
    // Gesichter auf eine Gruppe ziehen: benannt = dieser Person zuordnen, unbenannt = Gruppe zuerst benennen
    return dropTarget(el, async dropIds => {
      if (g.name) return assign(dropIds, g.name);
      const n = await askName();
      if (n) assign([...new Set([...ids, ...dropIds])], n);
    });
  }

  // ---------- Eine Person: alle Fotos ----------
  const unsureText = n => n === 1 ? T('Bei einem Gesicht unsicher: ✓ stimmt, ✕ entfernt.') : T('Bei {0} Gesichtern unsicher: ✓ stimmt, ✕ entfernt.', n);
  // Gesichter einer Person: unsichere zuerst, dann alle nach Jahren
  function personFaces(g, opts = () => ({ group: g, removeTo: '!' + g.name })) {
    const ask = g.faces.filter(f => f.ask), rest = g.faces.filter(f => !f.ask);
    const list = fs => h('div', { class: 'faces' }, byYear(fs, f => faceEl(f, g.faces, opts(f))));
    return [ask.length ? [h('div', { class: 'hint' }, unsureText(ask.length)), list(ask)] : [],
      rest.length ? [ask.length ? h('div', { class: 'hint' }, T('Alle anderen')) : [], list(rest)] : []].flat(3);
  }
  function openPerson(gid, faces = false) {
    // of: Fotos, zu denen tl gehört; was: [Schritt, Kennung] vor jedem Umbenennen
    person = { gid, tl: null, of: null, faces, was: person?.gid === gid ? person.was : [] };
    sel.clear();
    renderPerson();
    box.scrollTop = 0;
  }
  async function personPhotos() {
    const p = person;
    const tl = await Api.invoke('group_photos', { gid: p.gid }).catch(() => null);
    if (person !== p) return;
    p.tl = tl;
    renderPerson();
  }
  function closePerson() { person = null; render(); }
  function renderPerson() {
    let g = view?.groups.find(x => x.id === person.gid);
    // Umbenennen zurueckgenommen: bei der Person bleiben
    while (!g && person.was.length) {
      person.gid = person.was.pop()[1];
      g = view?.groups.find(x => x.id === person.gid);
    }
    if (!g) { person = null; return render(); }
    // Fotos der Person haben sich geändert (umbenannt, zurückgenommen, neu gruppiert): neu holen
    const of = g.id + ':' + g.faces.map(f => f.a).sort((a, b) => a - b).join();
    if (person.of !== of) { person.of = of; personPhotos(); }
    const tl = person.tl, scroll = box.scrollTop;
    order = [];
    closeMenu();
    undoButton();
    document.getElementById('pplInfo').textContent = '';
    const grid = h('div', { class: 'pgrid' });
    if (tl && !person.faces) {
      let y = null;
      tl.ids.forEach((id, i) => {
        const yr = String(tl.day[i]).slice(0, 4);
        if (yr !== y) { y = yr; grid.append(h('div', { class: 'pg-year' }, yr)); }
        grid.append(h('div', { class: 'tile pg', onclick: () => Viewer.open(tl, i), oncontextmenu: e => { e.preventDefault(); Files.menu(e.clientX, e.clientY, id); } },
          h('img', { 'data-src': Api.thumb(id), draggable: 'false', onerror: e => e.target.parentNode.classList.add('broken') }),
          tl.video[i] ? h('span', { class: 'vid' }, Util.icon('i-play')) : null));
      });
    }
    box.replaceChildren(
      h('datalist', { id: 'personNames' }, view.groups.filter(x => x.name).map(x => h('option', { value: x.name }))),
      h('div', { class: 'phead' },
        h('button', { class: 'back', onclick: closePerson, title: T('Zurück') }, '‹'),
        h('img', { class: 'pface', 'data-src': face(cover(g)) }),
        h('div', { class: 'pname' },
          h('input', { type: 'text', value: g.name, list: 'personNames', onchange: async e => {
            const n = e.target.value.trim();
            if (!n || n === g.name) { e.target.value = g.name; return; }
            const p = person;
            try { await Api.invoke('people_rename', { old: g.name, new: n }); } catch (err) { e.target.value = g.name; Ask.alert(T(String(err))); return; }
            renamed(g.name, n);
            if (person === p) { p.was.push([step, p.gid]); p.gid = 'n:' + n; }
            await reload();
          } }),
          h('div', { class: 'hint' }, g.photos === 1 ? T('1 Foto') : T('{0} Fotos', g.photos))),
        h('div', { class: 'grow' }),
        h('div', { class: 'pbtns' }, h('button', { title: T('In „Fotos“ mit Filter auf diese Person – dort mit weiteren Filtern kombinierbar'),
          onclick: () => { App.show('photos'); Search.showPerson(g.name); } }, T('In Fotos filtern')),
        tl?.ids.length ? h('button', { title: T('Fotos dieser Person als Kopien in einen Ordner (auf Wunsch verkleinert)'), onclick: () => Tools.exportIds(tl.ids, T('Person „{0}“', g.name)) }, T('Exportieren …')) : null,
        h('button', { title: person.faces ? '' : T('Alle Gesichter dieser Person ansehen und falsche entfernen'), onclick: () => openPerson(g.id, !person.faces) }, person.faces ? T('Fotos ansehen') : T('Gesichter ansehen')))),
      // Geburtstag: freiwillig, nur hier – nirgends abgefragt
      h('label', { class: 'pbirth' },
        h('span', {}, T('Geburtstag (freiwillig)')),
        h('input', { type: 'date', value: g.birth || '', max: new Date().toISOString().slice(0, 10), onchange: async e => {
          const v = e.target.value || null;
          await Api.invoke('people_birth', { name: g.name, birth: v }).then(() => reload(), err => { Ask.alert(T(String(err))); e.target.value = g.birth || ''; });
        } }),
        h('span', { class: 'hint' }, T('Hilft, Kinder über die Jahre richtig zuzuordnen. Bei Erwachsenen nicht nötig.'))),
      person.faces ? h('div', {}, selBar(), h('div', { class: 'pcard open pfaces' }, personFaces(g)))
        : tl ? grid : h('div', { class: 'hint pad loading' }, T('Lade …')));
    box.scrollTop = scroll;
    updateSelInfo();
  }

  function init() {
    const sec = document.getElementById('v-people');
    box = sec.querySelector('#pplBox');
    lasso(box);
    // ⋯: Seltenes – „Alle Namen löschen“ rot am Ende (beides nur, wer auch gefragt wird)
    const more = document.getElementById('pplMore');
    more.onclick = () => {
      const tog = (key, label) => ({ ic: pref.get(key, false) ? 'i-check' : null, label, fn: () => { pref.set(key, !pref.get(key, false)); render(); } });
      const sort = { ic: manual ? 'i-check' : 'i-grid', label: T('Von Hand sortieren'), fn: () => setManual(!manual) };
      const admin = !App.mobile && view?.questions != null;
      const again = admin && view.asked ? { ic: 'i-undo', label: T('Übersprungene Fragen wieder zeigen'), fn: async () => { await Api.invoke('quiz_again').catch(e => Ask.alert(String(e))); await reload(); } } : false;
      if (App.mobile) return Util.menu(more, [sort]);
      const end = admin ? [null, { ic: 'i-trash', label: T('Alle Namen löschen …'), danger: true, fn: resetAll }] : [];
      if (!manual || person) return Util.menu(more, [sort, again, ...end]);
      Util.menu(more, [
        sort, again,
        null,
        tog('pplSmall', T('Kleine Gruppen zeigen')),
        { ic: showIgnored ? 'i-check' : null, label: T('Ignorierte zeigen'), fn: () => { showIgnored = !showIgnored; render(); if (showIgnored) box.querySelector('.ig-head')?.scrollIntoView({ behavior: 'smooth', block: 'start' }); } },
        tog('pplHideDone', T('Fertige ausblenden')),
        ...end,
      ]);
    };
    document.getElementById('pplUndo').onclick = undo;
    document.addEventListener('keydown', e => {
      if (App.view !== 'people' || document.querySelector('.quiz, .ask-back') || !document.getElementById('viewer').hidden) return;
      if (e.key === 'Escape' && sel.size && !menu) { sel.clear(); refreshSel(); return; }
      if (e.key === 'Escape' && person) { closePerson(); return; }
      if (e.key === 'Escape' && manual && !menu) { setManual(false); return; }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z' && document.activeElement?.tagName !== 'INPUT') { e.preventDefault(); undo(); }
    });
  }
  // beim Wechsel in den Bereich: aktuellen Stand holen
  const show = () => { manual = false; ghosts.clear(); seen.clear(); taken.clear(); if (view) render(); reload(); };
  // Bibliothek hat sich geaendert (Indexlauf): nur neu laden, wenn sichtbar. 1.2.6 A3: versteckt bleibt der alte Stand
  // stehen – show() zeichnet ihn sofort und tauscht nach reload (statt „Lade …“ beim Zurückkehren)
  const changed = () => { if (App.view === 'people' && !document.querySelector('.quiz')) reload(); };

  return { init, show, changed, reload, render, byYear, nameMenu: showMenu, toast, cover, get view() { return view; } };
})();
