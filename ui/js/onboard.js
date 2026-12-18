// Karte „Erstes Einlesen“ ueber der Zeitleiste: was gerade passiert, wie lange es noch dauert, dass es nur einmal ist
// und alles auf dem Geraet bleibt. Pausieren, „jetzt trotzdem“ (Ladekabel/Uhrzeit), danach ein kurzer Tipp.
// Kleine Laeufe (ein paar neue Fotos) zeigen keine Karte – nur die Leiste unten links.
const Onboard = (() => {
  const { h, pref } = Util;
  const BIG = 100;
  let el = null, ov = null, prog = null, phase = '', seq = 0, last = 0;
  let samples = [], wasBig = false, hidden = false, finished = false;
  const n = x => (x || 0).toLocaleString(Util.locale());

  const remaining = o => (o.items - o.thumbs) + (o.faces_on ? o.photos - o.faces_done : 0) + (o.clip_on ? o.photos - o.clip_done : 0);

  let inFlight = false;
  async function refresh(force = false) {
    // 1.2.10: nie mehrere zugleich (am Server dauerte die Zählung Sekunden, alle 2 s kam eine neue dazu)
    if (inFlight || (!force && Date.now() - last < 2000)) return;
    inFlight = true;
    const my = ++seq;
    const o = await Api.invoke('index_overview').catch(() => null).finally(() => { inFlight = false; last = Date.now(); });
    if (!o || my !== seq) return;
    ov = o;
    const rem = remaining(o);
    const now = Date.now();
    samples.push([now, o.thumbs, o.faces_done, o.clip_done]);
    samples = samples.filter(s => now - s[0] < 120000);
    if (rem >= BIG) { wasBig = true; finished = false; }
    if (wasBig && rem === 0) { finished = true; wasBig = false; hidden = false; }
    render();
  }

  // Restzeit: je Schritt das gemessene Tempo der letzten zwei Minuten, fuer noch nicht begonnene Schritte
  // uebliche Werte (Fotos pro Sekunde). Solange noch Fotos gesucht werden: keine Angabe.
  // M17: gemessen wird erst ab dem Moment, in dem der Schritt wirklich läuft (vorher: Fotos suchen, Modelle laden –
  // das zog das Tempo herunter: Handy „noch etwa 64 Minuten“, fertig nach 1,5 min), und höchstens über die letzten 60 s.
  // Angabe erst, wenn mindestens 15 s und 50 Fotos gemessen sind.
  const DEF = { thumbs: 15, faces: 8, clip: 12 };
  function rate(i) {
    if (samples.length < 3) return null;
    const b = samples[samples.length - 1];
    const moved = samples.findIndex(s => s[i] > samples[0][i]);
    if (moved < 0) return null;
    const recent = samples.findIndex(s => b[0] - s[0] <= 60000);
    const a = samples[Math.max(moved - 1, recent, 0)];
    const dt = (b[0] - a[0]) / 1000, d = b[i] - a[i];
    return dt >= 15 && d >= 50 ? d / dt : null;
  }
  function eta() {
    if (!ov || ov.waiting || ['walk', 'meta'].includes(phase)) return null;
    const left = { thumbs: ov.items - ov.thumbs, faces: ov.faces_on ? ov.photos - ov.faces_done : 0, clip: ov.clip_on ? ov.photos - ov.clip_done : 0 };
    // Vorschaubilder entstehen zusammen mit den Gesichtern: dann zaehlt nur der langsamere Schritt
    const r = { thumbs: rate(1), faces: rate(2), clip: rate(3) };
    if (!r.thumbs && !r.faces && !r.clip) return null;
    const t = k => left[k] / (r[k] || DEF[k]);
    return (ov.faces_on ? Math.max(t('faces'), t('thumbs')) : t('thumbs')) + t('clip');
  }
  function etaText() {
    const s = eta();
    if (s == null) return ov?.waiting ? '' : ['walk', 'meta'].includes(phase) ? T('Fotos werden gesucht …') : T('Restzeit wird berechnet …');
    if (s < 60) return T('noch weniger als eine Minute');
    const m = Math.round(s / 60);
    return m < 90 ? T('noch etwa {0} Minuten', m) : T('noch etwa {0} Stunden', (s / 3600).toFixed(1).replace('.0', ''));
  }

  function waitText(w) {
    if (w === 'paused') return T('Angehalten – Gesichter und Inhaltssuche ruhen. Neue Fotos erscheinen trotzdem.');
    if (w === 'charger') return T('Wartet auf das Ladekabel – so eingestellt unter Einstellungen → Einlesen.');
    if (w?.startsWith('time:')) return T('Geht um {0} weiter – so eingestellt unter Einstellungen → Einlesen.', w.slice(5));
    return '';
  }

  const step = (label, done, total, on = true) => {
    const ok = on && total > 0 && done >= total;
    return h('div', { class: 'ob-step' + (ok ? ' ok' : '') + (on ? '' : ' off') },
      h('span', { class: 'ob-ic' }, ok ? '✓' : on ? '○' : '–'),
      h('span', {}, label),
      h('span', { class: 'hint' }, on ? (total ? `${n(Math.min(done, total))} / ${n(total)}` : '') : T('aus')));
  };

  // Eine Hinweisleiste statt großer Karte (Stil 0.3): eine Zeile, „Einzelheiten“ zeigt die vier Schritte.
  const stepNow = () => {
    if (['walk', 'meta'].includes(phase)) return T('Fotos finden und Daten lesen');
    if (ov.thumbs < ov.items) return T('Vorschaubilder {0} von {1}', n(ov.thumbs), n(ov.items));
    if (ov.faces_on && ov.faces_done < ov.photos) return T('Gesichter {0} von {1}', n(ov.faces_done), n(ov.photos));
    if (ov.clip_on && ov.clip_done < ov.photos) return T('Bildinhalte {0} von {1}', n(ov.clip_done), n(ov.photos));
    return '';
  };
  let showDetail = false;
  function details(first) {
    return h('div', { class: 'card ob-detail' },
      h('b', {}, first ? T('Unforget liest deine Fotos zum ersten Mal ein') : T('Unforget liest neue Fotos ein')),
      h('div', { class: 'ob-steps' },
        ['walk', 'meta'].includes(phase)
          ? step(T('Fotos finden und Daten lesen'), phase === 'meta' ? prog.done : 0, phase === 'meta' ? prog.total : 0)
          : step(T('Fotos finden und Daten lesen'), ov.items, ov.items),
        step(T('Vorschaubilder'), ov.thumbs, ov.items),
        step(T('Gesichter erkennen'), ov.faces_done, ov.photos, ov.faces_on),
        step(T('Bildinhalte für die Suche'), ov.clip_done, ov.photos, ov.clip_on)),
      first ? h('p', {}, T('Das passiert nur einmal. Danach liest Unforget nur noch neue Fotos ein – das geht in Sekunden.')) : null,
      h('p', { class: 'hint' }, T('Alles bleibt auf diesem Gerät: nichts wird hochgeladen. Du kannst Unforget schon jetzt benutzen – die Suche nach Bildinhalten (z. B. „Traktor“) geht nach dem letzten Schritt.')),
      h('div', { class: 'row' }, h('button', { onclick: () => SettingsView.open('library', 'setIdx') }, T('Wann einlesen?'))));
  }

  function render() {
    if (!el) return;
    if (!ov) { el.hidden = true; return; }
    if (finished && !hidden) {
      el.hidden = false;
      el.replaceChildren(h('div', { class: 'note plain', role: 'status' }, h('span', { class: 'okc' }, Util.icon('i-check')),
        h('div', { class: 'grow' }, h('b', {}, T('Fertig – alle {0} Fotos und Videos sind eingelesen.', n(ov.items)))),
        ov.clip_on ? h('button', { class: 'txt', onclick: () => { finish(); const i = document.getElementById('tlSearch'); i.focus(); i.select(); } }, T('Suche ausprobieren')) : null,
        Util.ibtn('i-close', T('Schließen'), finish, 'plain')));
      return;
    }
    const rem = remaining(ov);
    if (hidden || (rem < BIG && !wasBig) || rem === 0) { el.hidden = true; return; }
    const first = ov.photos > 0 && (ov.faces_on ? ov.faces_done : ov.thumbs) < ov.photos * 0.5;
    const pct = Math.round(ov.frac * 100);
    const w = ov.waiting;
    el.hidden = false;
    el.replaceChildren(h('div', { class: 'note' + (w ? ' warn' : ''), role: 'status' }, Util.icon(w ? 'i-pause' : 'i-sync'),
      h('div', { class: 'grow' },
        h('b', {}, first ? T('Unforget liest zum ersten Mal ein') : T('Unforget liest neue Fotos ein')),
        w ? ' · ' + waitText(w) : [stepNow(), etaText()].filter(Boolean).map(x => ' · ' + x).join(''),
        h('div', { class: 'pbar' + (w ? ' warn' : '') }, h('i', { style: `width:${pct}%` }))),
      h('button', { class: 'txt', 'aria-expanded': String(showDetail), onclick: () => { showDetail = !showDetail; render(); } }, T('Einzelheiten')),
      w === 'paused' ? h('button', { class: 'txt', onclick: () => act('index_pause', { on: false }) }, T('Fortsetzen'))
        : w ? h('button', { class: 'txt', onclick: () => act('index_force') }, T('Jetzt trotzdem weiter'))
          : h('button', { class: 'txt', onclick: () => act('index_pause', { on: true }), title: T('Gesichter und Inhaltssuche anhalten, z. B. wenn der Rechner gerade gebraucht wird') }, T('Pause')),
      Util.ibtn('i-close', T('Ausblenden – der Fortschritt steht weiter unten links'), () => { hidden = true; render(); }, 'plain')),
      showDetail ? details(first) : '');
  }
  async function act(cmd, args) {
    await Api.invoke(cmd, args).catch(e => Ask.alert(String(e)));
    samples = [];
    setTimeout(() => refresh(true), 800);
  }
  function finish() { finished = false; render(); }

  // „Fotos immer mit Unforget öffnen?“ – Unforget wird nie von selbst Standard; hier steht, wie man es selbst einstellt
  function openerHow(box) {
    const old = box.querySelector('.ob-howbox');
    if (old) { old.remove(); return; }
    const steps = App.mobile ? [
      T('Ein Foto in einer anderen App öffnen (z. B. „Dateien“ oder WhatsApp), „Öffnen mit“ wählen, Unforget antippen und „Immer“ wählen.'),
      T('Öffnet es weiter eine andere App: Einstellungen → Apps → diese App → „Standardmäßig öffnen“ → „Standardeinstellungen löschen“, dann Schritt 1.'),
    ] : [
      T('Rechtsklick auf ein Foto → „Öffnen mit“ → „Andere App auswählen“ → Unforget wählen und „Immer“ anklicken.'),
      T('Oder in Windows: Einstellungen → Apps → Standard-Apps → Unforget → bei .jpg, .png, .mp4, .pdf … Unforget wählen.'),
    ];
    box.append(h('div', { class: 'ob-howbox' },
      h('ol', { class: 'ob-how' }, steps.map(s => h('li', {}, s))),
      h('p', { class: 'hint' }, T('Fremde Dateien zeigt Unforget nur an – sie kommen nicht in deine Bibliothek.'))));
  }
  function openerBox(onNo) {
    const box = h('div', { class: 'ob-opener' },
      h('b', {}, T('Fotos immer mit Unforget öffnen?')),
      h('p', { class: 'hint' }, T('Dann öffnen Fotos, Videos und PDFs aus anderen Apps (z. B. WhatsApp, Downloads) direkt in Unforget – nur zum Ansehen.')),
      h('div', { class: 'row' },
        h('button', { onclick: () => openerHow(box) }, T('So geht’s')),
        h('button', { onclick: () => Api.invoke('open_system', { what: 'defaultapps' }).catch(e => Ask.alert(T(String(e)))) }, T('Standard-Apps öffnen')),
        onNo ? h('button', { class: 'link', onclick: onNo }, T('Nein, danke')) : null));
    return box;
  }

  function progress(p) {
    prog = p;
    phase = p?.running ? p.phase : '';
    if (!p?.running) refresh(true); else refresh();
  }
  function init() {
    el = document.getElementById('tlCard');
    refresh(true);
    // Uhrzeit/Ladekabel aendern sich auch ohne Fortschritt
    setInterval(() => refresh(true), 30000);
  }
  // zum Testen (UNFORGET_VIEW=photos:done): Fertig-Karte zeigen
  async function demoDone() { if (!ov) await refresh(true); finished = true; hidden = false; render(); }
  return { init, progress, refresh: () => refresh(true), relabel: render, openerBox, demoDone };
})();
