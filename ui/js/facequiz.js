// Fragen zu Personen: nur, wo Unforget unsicher ist oder jemanden noch nicht kennt (A4.10–A4.12).
// check = unsichere Gesichter einer Person, odd = ein bestaetigtes passt nicht, sugg = Gruppe mit gutem Vorschlag,
// group = Unbekannte auf mehreren Fotos. Falsche Gesichter anklicken = abwaehlen, Enter ordnet den Rest zu.
// „Weiß nicht“ merkt sich Rust: dieselbe Frage kommt nicht wieder. Nach jeder Antwort wird neu gerechnet.
// Solange noch sortiert wird, wartet die naechste Frage kurz – sie koennte sich von selbst erledigen. Dauert es laenger
// (grosse Bibliothek), kommt sie trotzdem und wird danach aufgefrischt.
// Fragen und Vorschlaege rechnet Rust (people.rs: quiz_next), hier nur Anzeige und Tasten.
const FaceQuiz = (() => {
  const { h } = Util;
  let el = null, q = null, token = 0, changed = false, busy = false;
  let enter = null;  // was Enter tut
  const excluded = new Set();
  const WAIT = 2500;   // so lange wartet eine Frage hoechstens auf das Sortieren (ms)
  let hold = 0;        // Frage gerade von selbst gewechselt: ein Klick auf die alte zaehlt nicht

  const groups = () => People.view?.groups || [];
  const groupOf = name => groups().find(g => g.name === name);
  const avatar = name => { const g = groupOf(name); return g ? h('img', { src: Api.face(People.cover(g)) }) : null; };
  const kbd = k => h('kbd', {}, k);
  const date = f => Util.fmtDate(new Date(f.t));

  // ---------- Antworten ----------
  // sorted = false: die Antwort aendert an der Einteilung nichts
  async function run(fn, sorted = true) {
    if (busy || Date.now() < hold) return;
    busy = true;
    try { await fn(); changed = true; } catch (e) { Ask.alert(String(e)); } finally { busy = false; }
    show(sorted);
  }
  const ids = () => q.faces.map(f => f.id);
  // Name: ausgewaehlte = name, abgewaehlte = sicher nicht diese Person ('!name').
  // Ist die Person auf einem Foto schon bestaetigt, kann das Gesicht dort nicht sie sein.
  const answer = name => run(() => q.kind === 'odd' || name[0] === '!'
    ? Api.invoke('people_set', { ids: ids(), name })
    : Api.invoke('people_assign', { ids: ids(), name, skip: [...excluded] }));
  // „Weiß nicht“ und „bleibt so“: Zuordnung unveraendert, nicht mehr fragen
  const skip = () => run(() => Api.invoke('quiz_skip', { ids: ids(), gid: q.kind === 'sugg' || q.kind === 'group' ? q.gid : null }), false);
  const undo = () => run(() => Api.invoke('people_undo'));

  // Bildausschnitt mit etwas Umgebung (hilft beim Erkennen); bis dahin das kleine Gesichtsbild
  function context(id) {
    const img = h('img', { class: 'qz-img', src: Api.face(id) });
    const big = new Image();
    big.onload = () => { img.src = big.src; };
    big.src = Api.faceCtx(id);
    return img;
  }

  const sorting = () => Api.invoke('people_busy').catch(() => false);
  const pause = ms => new Promise(r => setTimeout(r, ms));
  const stats = more => { el.querySelector('.qz-stats').textContent = [!q ? '' : q.open === 1 ? T('letzte Frage') : T('noch {0} Fragen', q.open),
    more && q ? T('Gesichter werden sortiert …') : ''].filter(Boolean).join(' · '); };
  const message = (...kids) => el.querySelector('.qz-body').replaceChildren(h('div', { class: 'qz-done' }, ...kids));
  const waiting = () => { stats(); message(h('b', {}, T('Gesichter werden sortiert …')), h('div', { class: 'hint' }, T('Danach geht es mit der nächsten Frage weiter.'))); };

  async function show(sorted = true) {
    if (!el) return;
    const my = ++token, gone = () => my !== token || !el;
    const body = el.querySelector('.qz-body');
    // die beantwortete Frage nimmt nichts mehr an
    q = enter = null;
    body.inert = true;
    let more = false;
    if (sorted) {
      const t0 = Date.now();
      let told = false;
      while ((more = await sorting()) && !gone() && Date.now() - t0 < WAIT) {
        if (!told && Date.now() - t0 > 300) { told = true; waiting(); }
        await pause(100);
      }
      if (gone()) return;
    }
    try {
      const next = await Api.invoke('quiz_next');
      if (gone()) return;
      paint(next, more);
    } catch (e) {
      Api.log('quiz_next', String(e));
      if (gone()) return;
      body.inert = false;
      stats();
      message(h('b', {}, T('Die nächste Frage konnte nicht geladen werden.')), h('div', { class: 'hint' }, T(String(e?.message || e))),
        h('button', { class: 'primary', onclick: () => show() }, T('Erneut versuchen')));
      return;
    }
    if (!more) return;
    // es wird noch sortiert: danach noch einmal nachsehen
    while (await sorting()) { if (gone()) return; await pause(700); }
    if (gone() || busy) return;
    const next = await Api.invoke('quiz_next').catch(() => undefined);
    if (gone() || busy) return;
    if (next === undefined) { if (!q) show(false); return; }
    const key = x => x && x.kind + '|' + (x.name || '') + '|' + (x.sugg || '') + '|' + x.faces.map(f => f.id).sort((a, b) => a - b).join();
    // unveraendert, oder jemand ist schon dabei: stehen lassen
    const using = q && (excluded.size || el.querySelector('.qz-right input')?.value || !document.getElementById('viewer').hidden);
    if (q && (using || key(next) === key(q))) { if (next) q.open = next.open; stats(); if (changed) People.reload(); return; }
    if (q) hold = Date.now() + 500;
    paint(next, false);
  }

  function paint(next, more) {
    q = next;
    enter = null;
    excluded.clear();
    // fuer Avatare und Namen: Stand der Personen-Ansicht auffrischen (im Hintergrund)
    if (changed) People.reload();
    const body = el.querySelector('.qz-body');
    body.inert = false;
    stats(more);
    if (!q && more) return waiting();
    if (!q) {
      body.replaceChildren(h('div', { class: 'qz-done' }, h('b', {}, T('Fertig – keine offenen Fragen mehr.')),
        h('div', { class: 'hint' }, T('Neue Fotos ordnet Unforget von selbst zu. Gefragt wird nur, wenn es unsicher ist.')),
        h('button', { class: 'primary', onclick: close }, T('Schließen'))));
      return;
    }
    ask(body);
  }

  function ask(body) {
    const { kind, name, faces, rep, more, sugg, others, alt, twice } = q;
    const one = faces.length === 1 && !more, who = kind === 'odd' ? name : sugg;
    const title = kind === 'odd' ? T('Ist das wirklich {0}?', name) : !sugg ? T('Wer ist das?') : one ? T('Ist das {0}?', sugg) : T('Sind das alle {0}?', sugg);
    const hint = kind === 'odd' ? (alt ? T('Sieht eher nach {0} aus.', alt) : T('{0} ist auf diesem Foto mehrmals zugeordnet.', name))
      : one ? null : sugg ? T('Falsche Gesichter anklicken, dann bestätigen.') : T('Falsche Gesichter anklicken (abwählen), dann Namen wählen.');
    const years = [...new Set(faces.map(f => new Date(f.t).getFullYear()))].sort();
    let tiles = null, cnt = null;
    if (!one) {
      const blk = new Set(q.blk);
      cnt = h('span', { class: 'hint' });
      const count = () => { cnt.textContent = T('{0} von {1} ausgewählt', faces.length - excluded.size, faces.length); };
      tiles = h('div', { class: 'qz-tiles' }, People.byYear(faces, f => {
        const b = blk.has(f.id);
        const t = h('div', { class: 'qz-tile' + (b ? ' blk' : ''), 'data-alt': b ? '≠' : null, title: date(f) + '\n' +
          (b ? T('{0} ist auf diesem Foto schon – wird nicht {0} zugeordnet', sugg) : T('Klick: falsch / richtig')) },
          h('img', { src: Api.face(f.id) }), h('span', {}, Util.icon('i-close')));
        t.onclick = () => { excluded.has(f.id) ? excluded.delete(f.id) : excluded.add(f.id); t.classList.toggle('off', excluded.has(f.id)); count(); };
        t.oncontextmenu = e => { e.preventDefault(); openPhotos([f]); };
        return t;
      }));
      count();
    }
    enter = kind === 'odd' ? skip : sugg ? () => answer(sugg) : null;
    // mehrere unsichere einer Person koennen verschiedene andere sein: dann nur Ja/Nein, keine Namen zur Wahl
    const pick = kind !== 'check' || one;
    q.others = pick ? others : [];
    body.replaceChildren(...[
      h('div', { class: 'qz-left' }, context(rep),
        h('div', { class: 'hint' }, one ? date(faces[0]) : years.length > 1 ? years[0] + '–' + years[years.length - 1] : String(years[0])),
        h('button', { class: 'qz-photo', onclick: () => openPhotos(faces) }, one ? T('Ganzes Foto') : T('Fotos ansehen'))),
      h('div', { class: 'qz-right' },
        h('h2', {}, title),
        hint || more > 0 ? h('div', { class: 'hint' }, hint || '', more > 0 ? ' ' + T('(+{0} weitere danach)', more) : '') : null,
        twice.length ? h('div', { class: 'qz-faces' }, twice.map(x => h('img', { src: Api.face(x.id), title: T('Ebenfalls als {0} zugeordnet', name) }))) : null,
        tiles, cnt,
        who ? h('div', { class: 'qz-yes' },
          h('button', { class: 'qz-sugg', onclick: enter }, avatar(who), h('span', {}, kind === 'odd' ? T('Ja, bleibt {0}', who) : T('Ja, {0}', who)), kbd('Enter')),
          h('button', { class: 'qz-no', onclick: () => answer('!' + who) }, one ? T('Nein') : T('Nein, keines'))) : null,
        q.others.length ? h('div', { class: 'qz-names' }, q.others.map((n, i) => h('button', { title: n, onclick: () => answer(n) }, avatar(n), h('span', {}, n), kbd(String(i + 1))))) : null,
        pick ? nameInput(answer) : null,
        h('div', { class: 'qz-actions' },
          h('button', { onclick: skip, title: T('Diese Frage kommt nicht wieder.') }, T('Weiß nicht'), kbd('→')),
          h('button', { onclick: () => answer('#ignore'), title: T('Fremde Person oder kein Gesicht – wird nicht mehr gefragt') }, T('Fremd / kein Gesicht'), kbd(T('Entf')))))].filter(Boolean));
  }

  // Fotos in der Bildansicht (ueber dem Fenster)
  async function openPhotos(faces) {
    const tl = await Api.invoke('photos_of', { ids: [...new Set(faces.map(f => f.a))] }).catch(() => null);
    if (tl?.ids.length) Viewer.open(tl, 0);
  }

  function nameInput(onName) {
    const inp = h('input', { type: 'text', list: 'personNames', placeholder: q.sugg || q.others.length ? T('Anderer Name … (Enter)') : T('Name … (Enter)') });
    inp.addEventListener('keydown', e => {
      e.stopPropagation();
      if (e.key === 'Enter' && inp.value.trim()) onName(inp.value.trim());
      if (e.key === 'Escape') inp.blur();
    });
    return inp;
  }

  function onKey(e) {
    if (!el) return;
    if (document.activeElement?.tagName === 'INPUT') return;
    if (!document.getElementById('viewer').hidden || document.querySelector('.ask-back')) return;
    const k = e.key;
    if (k === 'Escape') close();
    else if (k === 'ArrowLeft' || k === 'Backspace' || ((e.ctrlKey || e.metaKey) && k.toLowerCase() === 'z')) undo();
    else if (!q) return;
    else if (k === 'Enter') enter?.();
    else if (/^[1-9]$/.test(k) && q.others[+k - 1]) answer(q.others[+k - 1]);
    else if (k === 'Delete') answer('#ignore');
    else if (k === 'ArrowRight' || k === '0') skip();
    else if (k.length === 1 && /\p{L}/u.test(k) && !e.ctrlKey && !e.metaKey) { el.querySelector('.qz-right input')?.focus(); return; }  // Tippen = anderer Name
    else return;
    e.preventDefault();
  }

  function open() {
    close();
    changed = false;
    el = h('div', { class: 'quiz' }, h('div', { class: 'qz-card' },
      h('div', { class: 'qz-head' }, h('b', {}, T('Fragen zu Personen')), h('span', { class: 'qz-stats' }),
        h('button', { class: 'qz-undo', onclick: undo, title: T('Rückgängig (← oder Strg+Z)') }, Util.icon('i-undo'), T('Rückgängig')),
        h('button', { onclick: close, title: 'Esc' }, Util.icon('i-close'))),
      h('div', { class: 'qz-body' })));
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

  return { open };
})();
