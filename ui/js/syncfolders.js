// Handy-Seite der Ordner-Regeln (Rust: uf-app syncfolders.rs, Kern uf-core/syncrules.rs).
// Die Ansicht für PC und Server steht in phones.js („Handys“: Einfach und Erweitert).
// Hier: am Handy die Liste der Regeln und Übertragungen im Reiter „Sichern“ und die Frage bei neuen Ordnern.
const SyncFolders = (() => {
  const { h } = Util;
  const ROOT = '/storage/emulated/0';
  const DL = ROOT + '/Download/Unforget';
  const n = x => (x || 0).toLocaleString(Util.locale());
  const rel = p => (p || '').replace(/^\/storage\/emulated\/0\/?/, '');
  const sep = p => (p.includes('\\') ? '\\' : '/');
  const join = (a, b) => a.replace(/[\\/]+$/, '') + sep(a) + b;
  const lastPart = p => (p || '').replace(/[\\/]+$/, '').split(/[\\/]/).pop();
  const ago = ms => {
    if (!ms) return T('noch nie');
    const m = Math.round((Date.now() - ms) / 60000);
    return m < 1 ? T('gerade eben') : m < 60 ? T('vor {0} min', m) : m < 60 * 24 ? T('vor {0} h', Math.round(m / 60)) : Util.fmtDateTime(new Date(ms));
  };
  const dur = s => s < 90 ? T('{0} s', Math.max(1, Math.round(s))) : s < 5400 ? T('{0} min', Math.round(s / 60)) : T('{0} h', (s / 3600).toFixed(1));
  const stateText = j => {
    const p = j.progress || {};
    if (j.cancelled || p.state === 'cancelled') return T('abgebrochen');
    if (p.state === 'done') return T('fertig');
    if (p.state === 'nospace') return T('zu wenig Platz am Handy');
    if (p.state === 'error') return T('Fehler: {0}', T(p.error || ''));
    if (p.state === 'running') return p.files ? T('{0} von {1} Dateien', n(p.done_files), n(p.files)) : T('läuft');
    return T('wartet auf den nächsten Abgleich');
  };

  // ---------- Handy: neue Ordner einmal fragen („anzeigen? sichern?“) ----------
  // Nichts kommt still dazu: weder in die Bibliothek (Anzeige) noch in die Übertragung. Wird am PC schon „sichern?“
  // beantwortet, fragt das Handy nur noch „anzeigen?“.
  let asking = false, lastAsk = 0, later = 0;
  // 1.1: nie über einer Vollbild-Ansicht (Bild/Video, Datei, Dokument) fragen – der Dialog schluckte dort die
  // Wischgesten. Stattdessen warten, bis sie zu ist, und dann fragen; die Ordner bleiben bis dahin unentschieden.
  const viewOpen = () => document.body.classList.contains('viewing')
    || (typeof ExtView !== 'undefined' && ExtView.isOpen()) || (typeof Docs !== 'undefined' && !!Docs.viewerOpen?.());
  function askLater() {
    if (later) return;
    later = setInterval(() => { if (!viewOpen()) { clearInterval(later); later = 0; askNew(true); } }, 1000);
  }
  async function askNew(force = false) {
    if (!App.mobile || asking || (!force && Date.now() - lastAsk < 60000)) return;
    if (document.querySelector('.ask-back')) return;
    if (viewOpen()) return askLater();
    lastAsk = Date.now();
    let d;
    try { d = await Api.invoke('folders_new'); } catch { return; }
    if (!d.items.length) return;
    // während der Abfrage geöffnet: ebenfalls nachholen
    if (viewOpen()) return askLater();
    asking = true;
    const st = d.items.map(x => ({ ...x, show: true, sync: false }));
    const toggle = (label, get, set, disabled) => h('label', { class: 'check' + (disabled ? ' off' : '') },
      h('input', { type: 'checkbox', checked: get(), disabled, onchange: e => set(e.target.checked) }), label);
    // M15: bei vielen Ordnern alle auf einmal (Häkchen „Anzeigen“ stehen in derselben Reihenfolge wie st)
    const showAll = v => {
      st.forEach(x => { x.show = v; });
      body.querySelectorAll('.nf-row .nf-show input').forEach(i => { i.checked = v; });
    };
    const body = h('div', { class: 'nf' },
      h('b', {}, st.length === 1 ? T('Neuer Ordner „{0}“', T(st[0].name)) : T('Neue Ordner am Handy')),
      h('p', { class: 'hint' }, T('Unforget nimmt neue Ordner nicht von selbst auf. Wähle je Ordner, ob er hier angezeigt und ob er gesichert wird.')),
      st.length > 3 ? h('div', { class: 'nf-all' },
        h('button', { class: 'link', onclick: () => showAll(true) }, T('Alle anzeigen')),
        h('button', { class: 'link', onclick: () => showAll(false) }, T('Keine anzeigen'))) : null,
      ...st.map(x => h('div', { class: 'nf-row' },
        h('div', { class: 'sf-text' }, h('b', {}, T(x.name)), h('span', { class: 'hint' }, rel(x.path) + ' · ' + T('{0} Dateien', n(x.files)))),
        h('span', { class: 'nf-show' }, toggle(T('Anzeigen'), () => x.show, v => { x.show = v; })),
        d.paired ? (x.ruled ? h('span', { class: 'hint' }, T('schon entschieden'))
          : toggle(T('Sichern'), () => x.sync, v => { x.sync = v; })) : null)));
    const ok = await Ask.confirm(body, { ok: T('Übernehmen'), cancel: T('Später') });
    if (ok) {
      for (const x of st) {
        try { await Api.invoke('folders_decide', { path: x.path, show: x.show, sync: d.paired && !x.ruled ? x.sync : null }); } catch (e) { Ask.alert(T(String(e))); }
      }
      Files.toast(T('Ordner übernommen.'));
      if (App.view === 'backup') Backup.render();
    }
    asking = false;
  }
  // erst nach dem Laden aller Skripte (App steht in main.js, das nach diesem Skript kommt)
  addEventListener('load', () => {
    if (!App.mobile) return;
    setTimeout(() => askNew(true), 5000);
    document.addEventListener('visibilitychange', () => { if (!document.hidden) setTimeout(askNew, 1500); });
  });

  return { open: p => Phones.open(p), page: d => Phones.page(d), askNew };
})();

// M16 (1.0), nur Handy-App: darf Unforget die Fotos lesen? Ohne Zugriff Hinweis mit Knopf auf der Startseite und bei
// „Ordner hinzufügen“. Die Abfrage von Android lässt die Seite sichtbar (kein visibilitychange) – darum nach dem Start
// und nach dem Knopf kurz alle 2 s nachsehen; ist der Zugriff da, liest Rust sofort ein (media_access).
const MediaAccess = (() => {
  const { h } = Util;
  let ok = true, timer = 0, note = null;
  const on = () => App.mobile && !Api.server;
  async function check() {
    if (!on()) return true;
    const was = ok;
    ok = await Api.invoke('media_access').catch(() => true);
    if (note) note.hidden = ok;
    // gerade erlaubt: Rust liest schon ein – die Frage nach neuen Ordnern gleich stellen (nicht erst beim nächsten Start)
    if (ok && !was) setTimeout(() => SyncFolders.askNew(true), 3000);
    if (ok && timer) { clearInterval(timer); timer = 0; }
    return ok;
  }
  function poll(n) {
    clearInterval(timer);
    let i = 0;
    timer = setInterval(() => { if (++i > n) { clearInterval(timer); timer = 0; } else check(); }, 2000);
  }
  function ask() {
    Api.invoke('media_access_request').catch(e => Api.log('zugriff', String(e)));
    poll(60);
  }
  // „Ordner hinzufügen“ am Handy ohne Zugriff: erklären statt „liegt schon in der Bibliothek“
  async function explain() {
    if (!on() || await check()) return false;
    const yes = await Ask.confirm(T('Unforget darf deine Fotos noch nicht lesen. Erlaube den Zugriff – sonst bleiben Galerie und Ordner leer.'),
      { ok: T('Zugriff erlauben'), cancel: T('Später') });
    if (yes) ask();
    return true;
  }
  function init() {
    if (!on()) return;
    const empty = document.getElementById('tlEmpty');
    note = h('div', { class: 'note warn media-note', role: 'status', hidden: true }, Util.icon('i-warn'),
      h('div', { class: 'grow' }, h('b', {}, T('Unforget darf deine Fotos noch nicht lesen.')), ' ',
        T('Ohne diesen Zugriff bleibt die Galerie leer. Unforget liest nur und lädt nichts hoch.')),
      h('button', { class: 'primary', onclick: ask }, T('Zugriff erlauben')));
    empty?.querySelector('.wel-cards')?.before(note);
    check().then(x => { if (!x) poll(60); });
    document.addEventListener('visibilitychange', () => { if (!document.hidden) check(); });
  }
  return { init, check, explain, get ok() { return ok; } };
})();
