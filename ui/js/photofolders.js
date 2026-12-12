// Fotos nach Ordnern umschalten (wie Google Fotos „Auf dem Gerät“) – am Handy, am PC und am Server (0.4, Fund 14).
// Leiste oben in „Fotos“: „Alle“ · Favoriten · angeheftete Ordner · „Alle Ordner“ · ⋯ (Leiste anpassen).
// Am PC/Server fassen Kamera, Screenshots und WhatsApp die Ordner aller Handys zusammen (im Sicherungsordner
// „<Handy>/Kamera“, „…/DCIM/Camera“, „…/Screenshots“, Windows „Bilder\Screenshots“, alles mit „WhatsApp“ im Pfad).
// Je Ordner „In ‚Alle‘ ausblenden“: „Alle“ zeigt ihn dann nicht (gewählt zeigt er sich weiter).
// Gemerkt wird je Gerät: Handy/PC in der Einstellung photoFolders (nie abgeglichen), am Server je Browser.
// { pinned: [Eintrag …], hidden: [Eintrag …], current: Eintrag|null, init: true, v }
const PhotoFolders = (() => {
  const { h } = Util;
  let list = null;
  const KEY = 'photoFolders';
  const st = () => (Api.server ? Util.pref.get(KEY, null) : App.settings.photoFolders) || { pinned: [], hidden: [], current: null };
  const save = v => {
    const next = { ...st(), ...v, init: true };
    if (Api.server) { Util.pref.set(KEY, next); return Promise.resolve(); }
    return SettingsView.set(KEY, next);
  };
  // mit dem Trenner des Bibliotheksordners (Windows \, sonst /)
  const pathOf = f => {
    if (!f.dir) return f.root_path;
    const sep = f.root_path.includes('\\') ? '\\' : '/';
    return f.root_path.replace(/[\\/]+$/, '') + sep + f.dir.replace(/\//g, sep);
  };
  const base = p => p.replace(/[\\/]+$/, '').split(/[\\/]/).pop();
  // besondere Einträge: Favoriten, und Gruppen über alle Handys/Ordner
  const FAV = '@fav', WA = '@wa', CAM = '@cam', SHOT = '@shot';
  const isWa = p => /whatsapp/i.test(p);
  const isCam = p => /^(camera|kamera)$/i.test(base(p));
  const isShot = p => /^(screenshots?|bildschirmfotos)$/i.test(base(p));
  const GROUPS = { [WA]: isWa, [CAM]: isCam, [SHOT]: isShot };
  const label = p => {
    if (p === FAV) return T('Favoriten');
    if (p === WA) return 'WhatsApp';
    if (p === CAM) return T('Kamera');
    if (p === SHOT) return T('Screenshots');
    if (isCam(p)) return T('Kamera');
    if (isShot(p)) return T('Screenshots');
    return base(p);
  };
  // Eintrag -> Ordnerpfade (Gruppen aufgelöst)
  const expand = e => GROUPS[e] ? (list || []).filter(f => GROUPS[e](f.path)).map(f => f.path) : [e];

  // Bereich für Zeitleiste und Suche: gewählter Eintrag, sonst die ausgeblendeten als „-Pfad“; null = alles
  const dirs = () => {
    const s = st();
    if (s.current) {
      if (s.current === FAV) return [FAV];
      const d = expand(s.current);
      return d.length ? d : ['@none'];
    }
    const hide = (s.hidden || []).flatMap(expand).filter(Boolean);
    return hide.length ? hide.map(p => '-' + p) : null;
  };

  let favCount = 0;
  async function load() {
    list = (await Api.invoke('folders').catch(() => [])).map(f => ({ ...f, path: pathOf(f) })).filter(f => f.count > 0);
    favCount = (await Api.invoke('fav_list').catch(() => [])).length;
    const has = g => list.some(f => GROUPS[g](f.path));
    // erstes Mal: Favoriten, Kamera, Screenshots, WhatsApp anheften (falls vorhanden)
    if (!st().init) {
      if (App.mobile && !Api.server) {
        const want = [/\/DCIM\/Camera$/i, /\/Screenshots$/i];
        const pinned = [FAV, ...want.map(re => list.filter(f => re.test(f.path)).sort((a, b) => b.count - a.count)[0]?.path).filter(Boolean)];
        await save({ pinned, hidden: [], current: null, v: 3 });
      } else {
        // PC/Server: Favoriten stehen schon in der Filterleiste darunter – hier nicht doppelt
        await save({ pinned: [CAM, SHOT].filter(has), pinnedOnce: [CAM, SHOT].filter(has), hidden: [], current: null, v: 3, waPinned: false });
      }
    } else if ((st().v || 1) < 2) {
      // bestehende Installation (vor 0.3.0): Favoriten einmalig nachholen; ein einzeln angehefteter
      // WhatsApp-Unterordner geht im Ganzen auf (WhatsApp selbst siehe unten)
      const old = st().pinned.filter(p => !isWa(p));
      const cur = st().current && isWa(st().current) ? WA : st().current;
      await save({ pinned: [FAV, ...old.filter(p => p !== FAV)], current: cur, v: 2 });
    }
    // WhatsApp (am PC/Server auch Kamera, Screenshots) einmal anheften, sobald es zum ersten Mal auftaucht (die Ordner
    // werden oft erst nach dem ersten Start eingelesen); löst der Nutzer es danach, bleibt es gelöst
    if (has(WA) && !st().waPinned) {
      await save({ pinned: [...st().pinned.filter(p => p !== WA), WA], waPinned: true });
    }
    if (!(App.mobile && !Api.server)) {
      const once = st().pinnedOnce || [];
      const add = [CAM, SHOT].filter(g => has(g) && !once.includes(g));
      if (add.length) {
        // vor WhatsApp einreihen: Favoriten · Kamera · Screenshots · WhatsApp
        const p = st().pinned.filter(x => !add.includes(x));
        const at = p.includes(WA) ? p.indexOf(WA) : p.length;
        await save({ pinned: [...p.slice(0, at), ...add, ...p.slice(at)], pinnedOnce: [...once, ...add] });
      }
    }
    return list;
  }

  function select(path) {
    if ((st().current || null) === path) return Promise.resolve();
    return save({ current: path }).then(() => { render(); Timeline.rescope(); });
  }
  function pin(path, on) {
    const p = st().pinned.filter(x => x !== path);
    return save({ pinned: on ? [...p, path] : p }).then(render);
  }
  function hide(path, on) {
    const x = (st().hidden || []).filter(p => p !== path);
    return save({ hidden: on ? [...x, path] : x }).then(() => { render(); if (!st().current) Timeline.rescope(); });
  }

  function render() {
    const bar = document.getElementById('pfBar');
    if (!bar) return;
    bar.hidden = false;
    const s = st();
    // ein gewählter, aber nicht angehefteter Ordner steht trotzdem in der Leiste (solange er gewählt ist)
    const shown = [...s.pinned, ...(s.current && !s.pinned.includes(s.current) ? [s.current] : [])];
    const hid = s.hidden || [];
    const chip = (p, text, ic) => h('button', {
      class: 'chip' + ((s.current || null) === p ? ' on' : '') + (p && hid.includes(p) ? ' pf-hidden' : ''), 'aria-pressed': String((s.current || null) === p),
      title: p && hid.includes(p) ? T('In „Alle“ ausgeblendet') : '',
      onclick: () => select(p),
      // rechte Maustaste / langes Drücken: anpassen
      oncontextmenu: p ? e => { e.preventDefault(); chipMenu(e.currentTarget, p); } : undefined,
    }, ic ? Util.icon(ic) : null, text);
    bar.replaceChildren(
      chip(null, hid.length ? T('Alle ({0} ausgeblendet)', hid.length) : T('Alle')),
      ...shown.map(p => chip(p, label(p), p === FAV ? 'i-heart' : null)),
      h('button', { class: 'chip more', onclick: () => App.show('folders') }, T('Alle Ordner')),
      h('button', { class: 'chip more', 'aria-label': T('Leiste anpassen …'), title: T('Leiste anpassen …'), onclick: customize }, '⋯'));
    bar.querySelector('.on')?.scrollIntoView({ inline: 'nearest', block: 'nearest' });
  }

  function chipMenu(anchor, p) {
    const s = st();
    Util.menu(anchor, [
      p !== FAV ? { ic: 'i-photos', label: (s.hidden || []).includes(p) ? T('In „Alle“ wieder zeigen') : T('In „Alle“ ausblenden'), fn: () => hide(p, !(s.hidden || []).includes(p)) } : null,
      { ic: 'i-close', label: T('Aus der Leiste nehmen'), fn: () => pin(p, false) },
      { ic: 'i-pen', label: T('Leiste anpassen …'), fn: customize },
    ].filter(Boolean));
  }

  // alle Einträge: Gruppen (Kamera, Screenshots, WhatsApp, nur wenn vorhanden), dann die einzelnen Ordner
  /// gehört der Ordner path zur Gruppe g (@cam, @shot, @wa)?
  const inGroup = (g, path) => !!GROUPS[g]?.(path);
  async function entries() {
    await load();
    const grp = (g, sub) => {
      const fs = list.filter(f => GROUPS[g](f.path));
      return fs.length ? [{ path: g, count: fs.reduce((s, f) => s + f.count, 0), cover: fs.slice().sort((a, b) => b.count - a.count)[0].cover, sub }] : [];
    };
    const special = [
      { path: FAV, count: favCount, cover: null, icon: 'i-heart', sub: T('Alle Favoriten') },
      ...grp(CAM, T('Kamera aller Handys')), ...grp(SHOT, T('Alle Screenshots')), ...grp(WA, T('Alle WhatsApp-Ordner')),
    ];
    const s = st();
    return [...special, ...list.slice().sort((a, b) => b.count - a.count)].map(f => ({ ...f, name: label(f.path), pinned: s.pinned.includes(f.path), hidden: (s.hidden || []).includes(f.path), current: s.current === f.path }));
  }

  // „Leiste anpassen“: je Eintrag „In der Leiste“ und „In ‚Alle‘ zeigen“
  async function customize() {
    const es = await entries();
    const rows = es.map(e => {
      const pinBox = h('input', { type: 'checkbox', checked: e.pinned, 'aria-label': T('{0} in der Leiste', e.name), onchange: () => pin(e.path, pinBox.checked) });
      const allBox = e.path === FAV ? h('span') : h('input', { type: 'checkbox', checked: !e.hidden, 'aria-label': T('{0} in „Alle“ zeigen', e.name), onchange: () => hide(e.path, !allBox.checked) });
      return h('tr', {}, h('td', { class: 'ell' }, h('b', {}, e.name), h('div', { class: 'hint ell' }, e.sub || e.path)), h('td', { class: 'num hint' }, (e.count || 0).toLocaleString(Util.locale())), h('td', {}, pinBox), h('td', {}, allBox));
    });
    await Ask.alert(h('div', { class: 'pf-custom' }, h('b', {}, T('Leiste anpassen')),
      h('p', { class: 'hint' }, T('Gilt nur auf diesem Gerät. Ausgeblendete Ordner zeigt „Alle“ nicht – gewählt sind sie weiter sichtbar.')),
      h('div', { class: 'pf-scroll' }, h('table', { class: 'pf-table' }, h('thead', {}, h('tr', {}, h('th', {}, T('Ordner')), h('th', {}, T('Fotos')), h('th', {}, T('In der Leiste')), h('th', {}, T('In „Alle“')))), h('tbody', {}, rows)))), { kind: 'wide' });
  }

  // beim Start: Standard-Einträge einmal anlegen, Leiste zeigen
  async function init() {
    if (!st().init || (st().v || 1) < 2 || !App.mobile || Api.server) await load().catch(() => {});
    render();
  }
  // Favoriten gewählt und ein Herz geändert: Ansicht nachziehen
  document.addEventListener('fav-changed', () => { if (st().current === FAV) Timeline.rescope(); });
  // Ordnerliste hat sich geändert (neu eingelesen): Gruppen neu, gewählter Ordner weg -> „Alle“
  async function changed() {
    const c = st().current;
    const l = await load().catch(() => null);
    render();
    if (l && c && c !== FAV && !GROUPS[c] && !l.some(f => f.path === c)) select(null);
    else if (c && GROUPS[c]) Timeline.rescope();
  }

  return { init, render, dirs, changed, label, entries, inGroup, select, pin, hide, customize, current: () => st().current || null, openList: () => App.show('folders') };
})();
