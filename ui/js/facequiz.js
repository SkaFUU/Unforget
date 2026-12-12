// Schnell zuordnen: jede offene Gruppe nacheinander zur Schnellpruefung („Wer ist das?“) mit Vorschlag.
// Falsche Gesichter anklicken = abwaehlen, Enter ordnet den Rest zu. Nach jeder Antwort wird neu gerechnet –
// aehnliche Gesichter wandern mit, das Programm lernt mit jeder Antwort.
// Offen sind: unbenannte Gruppen und automatisch zugeordnete (noch nicht bestaetigte) Gesichter einer Person.
// Zweiter Modus (check): einzelne Auffaelligkeiten aus „Erneut pruefen“ durchgehen.
// Fragen und Vorschlaege rechnet Rust (people.rs: quiz_next, face_candidates), hier nur Anzeige und Tasten.
const FaceQuiz = (() => {
  const { h } = Util;
  let el = null, q = null, token = 0, answered = 0, changed = false, busy = false;
  let mode = 'groups', checks = [], ci = 0;
  let skipped = new Set();
  const excluded = new Set();

  const groups = () => People.view?.groups || [];
  const groupOf = name => groups().find(g => g.name === name);
  const avatar = name => { const g = groupOf(name); return g ? h('img', { src: Api.face(People.cover(g)) }) : null; };
  const kbd = k => h('kbd', {}, k);
  const date = f => Util.fmtDate(new Date(f.t));

  // ---------- Antworten ----------
  async function run(fn) {
    if (busy) return;
    busy = true;
    try { await fn(); } catch (e) { Ask.alert(String(e)); } finally { busy = false; }
    show();
  }
  // Gruppe: ausgewaehlte = name, abgewaehlte = sicher nicht diese Person ('!name').
  // Ist die Person auf einem Foto schon bestaetigt, kann das Gesicht dort nicht sie sein.
  const answerGroup = name => run(async () => {
    await Api.invoke('people_assign', { ids: q.faces.map(f => f.id), name, skip: [...excluded] });
    answered++;
    changed = true;
  });
  const answerOne = name => run(async () => {
    if (name !== undefined) {
      await Api.invoke('people_set', { ids: [q.f.id], name });
      answered++;
      changed = true;
    }
    ci++;
  });
  function skip() {
    if (mode === 'check') { ci++; show(); return; }
    for (const f of q.faces) skipped.add(f.id);
    show();
  }
  const undo = () => run(async () => {
    const n = await Api.invoke('people_undo');
    if (!n) return;
    answered = Math.max(0, answered - 1);
    changed = true;
    if (mode === 'check') ci = Math.max(0, ci - 1);
  });

  // Bildausschnitt mit etwas Umgebung (hilft beim Erkennen); bis dahin das kleine Gesichtsbild
  function context(id) {
    const img = h('img', { class: 'qz-img', src: Api.face(id) });
    const big = new Image();
    big.onload = () => { img.src = big.src; };
    big.src = Api.faceCtx(id);
    return img;
  }

  function stats() {
    return mode === 'check'
      ? T('Auffälligkeit {0} von {1}', Math.min(ci + 1, checks.length), checks.length)
      : T('{0} beantwortet · {1} Gesichter noch offen', answered, q?.open_faces ?? 0);
  }

  async function show() {
    if (!el) return;
    const my = ++token;
    excluded.clear();
    let next;
    if (mode === 'check') {
      // Auffaelligkeiten, die sich inzwischen erledigt haben, ueberspringen
      while (ci < checks.length && await Api.invoke('face_name', { id: checks[ci].f.id }).catch(() => null) !== checks[ci].name) ci++;
      next = ci < checks.length ? { ...checks[ci] } : null;
      if (next) next.cands = await Api.invoke('face_candidates', { id: next.f.id, exclude: next.name }).catch(() => []);
    } else next = await Api.invoke('quiz_next', { skipped: [...skipped] }).catch(e => { Api.log('quiz_next', String(e)); return null; });
    if (my !== token || !el) return;
    q = next;
    // fuer Avatare und Namen: Stand der Personen-Ansicht auffrischen (im Hintergrund)
    if (changed) People.reload();
    const body = el.querySelector('.qz-body');
    body.replaceChildren();
    el.querySelector('.qz-stats').textContent = stats();
    if (!q) {
      body.append(h('div', { class: 'qz-done' }, h('b', {}, mode === 'check' ? T('Alle Auffälligkeiten durchgesehen.') : T('Fertig – keine offenen Gruppen mehr.')),
        mode === 'check' ? null : h('div', { class: 'hint' }, T('Übersprungene kommen beim nächsten Öffnen wieder.')),
        h('button', { onclick: close }, T('Schließen'))));
      return;
    }
    if (mode === 'check') showCheck(body); else showGroup(body);
  }

  function showGroup(body) {
    const { kind, name, faces, rep, more, sugg, others } = q;
    q.others = others || [];
    const blk = new Set(q.blk);
    const inp = nameInput(n => answerGroup(n));
    const tiles = h('div', { class: 'qz-tiles' }, People.byYear(faces, f => {
      const b = blk.has(f.id);
      const t = h('div', { class: 'qz-tile' + (b ? ' blk' : ''), 'data-alt': b ? '≠' : null, title: date(f) + '\n' +
        (b ? T('{0} ist auf diesem Foto schon – wird nicht {0} zugeordnet', sugg) : T('Klick: falsch / richtig')) },
        h('img', { src: Api.face(f.id) }), h('span', {}, Util.icon('i-close')));
      t.onclick = () => { excluded.has(f.id) ? excluded.delete(f.id) : excluded.add(f.id); t.classList.toggle('off', excluded.has(f.id)); count(); };
      t.oncontextmenu = e => { e.preventDefault(); openPhotos([f]); };
      return t;
    }));
    const cnt = h('span', { class: 'hint' });
    const count = () => { cnt.textContent = T('{0} von {1} ausgewählt', faces.length - excluded.size, faces.length); };
    count();
    const years = [...new Set(faces.map(f => new Date(f.t).getFullYear()))].sort();
    body.append(
      h('div', { class: 'qz-left' }, context(rep),
        h('div', { class: 'hint' }, years.length > 1 ? years[0] + '–' + years[years.length - 1] : String(years[0])),
        h('button', { class: 'qz-photo', onclick: () => openPhotos(faces) }, T('Fotos ansehen'))),
      h('div', { class: 'qz-right' },
        h('h2', {}, kind === 'auto' ? T('Sind das alle {0}?', name) : T('Wer ist das?')),
        h('div', { class: 'hint' }, kind === 'auto' ? T('Automatisch zugeordnet. Falsche anklicken, dann Enter.') : T('Falsche Gesichter anklicken (abwählen), dann Namen wählen.'),
          more > 0 ? ' ' + T('(+{0} weitere danach)', more) : ''),
        tiles, cnt,
        sugg ? h('button', { class: 'qz-sugg', onclick: () => answerGroup(sugg) }, avatar(sugg),
          h('span', {}, kind === 'auto' ? T('Ja, {0}', sugg) : sugg), kbd('Enter')) : null,
        q.others.length ? h('div', { class: 'qz-names' }, q.others.map((n, i) => h('button', { onclick: () => answerGroup(n) }, avatar(n), h('span', {}, n), kbd(String(i + 1))))) : null,
        inp, actions(() => answerGroup('#ignore'))));
  }

  function showCheck(body) {
    const { kind, f, name, alt, others: same } = q;
    let cands = q.cands || [];
    if (alt) cands = [alt, ...cands.filter(n => n !== alt)];
    q.sugg = undefined;  // Enter = bleibt
    q.others = cands.slice(0, 9);
    body.append(
      h('div', { class: 'qz-left' }, context(f.id),
        h('div', { class: 'hint' }, date(f)),
        h('button', { class: 'qz-photo', onclick: () => openPhotos([f]) }, T('Ganzes Foto'))),
      h('div', { class: 'qz-right' },
        h('h2', {}, T('Ist das {0}?', name)),
        h('div', { class: 'hint' }, kind === 'twice'
          ? T('{0} ist auf diesem Foto mehrmals zugeordnet – das geht nicht.', name)
          : T('Passt besser zu {0} ({1} % statt {2} %).', alt, Math.round(q.alt_sim * 100), Math.round(q.own * 100))),
        same?.length ? h('div', { class: 'qz-faces' }, same.map(x => h('img', { src: Api.face(x.id), title: T('Ebenfalls als {0} zugeordnet', name) }))) : null,
        h('button', { class: 'qz-sugg', onclick: () => answerOne() }, avatar(name), h('span', {}, T('Ja, bleibt {0}', name)), kbd('Enter')),
        q.others.length ? h('div', { class: 'qz-names' }, q.others.map((n, i) => h('button', { onclick: () => answerOne(n) }, avatar(n), h('span', {}, n), kbd(String(i + 1))))) : null,
        nameInput(n => answerOne(n)),
        actions(() => answerOne('#ignore'), () => answerOne('#none'))));
  }

  // Fotos in der Bildansicht (ueber dem Fenster)
  async function openPhotos(faces) {
    const tl = await Api.invoke('photos_of', { ids: [...new Set(faces.map(f => f.a))] }).catch(() => null);
    if (tl?.ids.length) Viewer.open(tl, 0);
  }

  function nameInput(onName) {
    const inp = h('input', { type: 'text', list: 'personNames', placeholder: T('Anderer Name … (Enter)') });
    inp.addEventListener('keydown', e => {
      e.stopPropagation();
      if (e.key === 'Enter' && inp.value.trim()) onName(inp.value.trim());
      if (e.key === 'Escape') inp.blur();
    });
    return inp;
  }
  function actions(onStranger, onNone = null) {
    return h('div', { class: 'qz-actions' },
      h('button', { onclick: onStranger, title: T('Fremde Person oder kein Gesicht – wird nicht mehr gefragt') }, T('Fremd / kein Gesicht'), kbd(T('Entf'))),
      onNone ? h('button', { onclick: onNone }, T('Weiß nicht'), kbd('0')) : null,
      h('button', { onclick: skip }, T('Überspringen'), kbd('→')));
  }

  function onKey(e) {
    if (!el) return;
    if (document.activeElement?.tagName === 'INPUT') return;
    if (!document.getElementById('viewer').hidden || document.querySelector('.ask-back')) return;
    const k = e.key;
    if (k === 'Escape') close();
    else if (k === 'ArrowLeft' || k === 'Backspace' || ((e.ctrlKey || e.metaKey) && k.toLowerCase() === 'z')) undo();
    else if (!q) return;
    else if (k === 'Enter') { if (mode === 'check') answerOne(); else if (q.sugg) answerGroup(q.sugg); }
    else if (/^[1-9]$/.test(k) && q.others[+k - 1]) { mode === 'check' ? answerOne(q.others[+k - 1]) : answerGroup(q.others[+k - 1]); }
    else if (k === 'Delete') { mode === 'check' ? answerOne('#ignore') : answerGroup('#ignore'); }
    else if (k === '0' && mode === 'check') answerOne('#none');
    else if (k === 'ArrowRight') skip();
    else if (k.length === 1 && /\p{L}/u.test(k) && !e.ctrlKey && !e.metaKey) { el.querySelector('.qz-right input')?.focus(); return; }  // Tippen = anderer Name
    else return;
    e.preventDefault();
  }

  function start(m, list = []) {
    close();
    mode = m;
    checks = list;
    ci = 0;
    skipped = new Set();
    answered = 0;
    changed = false;
    el = h('div', { class: 'quiz' }, h('div', { class: 'qz-card' },
      h('div', { class: 'qz-head' }, h('b', {}, m === 'check' ? T('Auffälligkeiten prüfen') : T('Schnell zuordnen')), h('span', { class: 'qz-stats' }),
        h('button', { class: 'qz-undo', onclick: undo, title: T('Rückgängig (← oder Strg+Z)') }, Util.icon('i-undo'), T('Rückgängig')),
        h('button', { onclick: close, title: 'Esc' }, Util.icon('i-close'))),
      h('div', { class: 'qz-body' }),
      h('div', { class: 'hint qz-foot' }, m === 'check'
        ? T('Enter = bleibt · 1–9 = andere Person · Name tippen = neue Person · Entf = fremd · 0 = weiß nicht · → überspringen · ← rückgängig · Esc beenden')
        : T('Falsche Gesichter anklicken · Enter = Vorschlag · 1–9 = andere Person · Name tippen = neue Person · Entf = fremd · → überspringen · ← rückgängig · Esc beenden'))));
    document.body.append(el);
    document.addEventListener('keydown', onKey);
    // Zurück (Handy/Browser) schließt das Fenster statt die Ansicht darunter zu wechseln (M19)
    Util.layer(el, close);
    show();
  }
  function close() {
    document.removeEventListener('keydown', onKey);
    el?.remove();
    el = null;
    token++;
    if (changed) { changed = false; People.reload(); }
  }

  return { open: () => start('groups'), check: list => start('check', list) };
})();
