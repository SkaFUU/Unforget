// Ordner: alles, was Ordner und Dateien betrifft (docs/konzept-bedienung.md).
// Oben die Ordner, die Unforget zeigt (Name, Art Fotos/Dokumente, Bibliothek, Anzahl, Einlese-Stand, ⋯), dazu
// „Ordner hinzufügen“, „Ordnen …“, „Exportieren …“, „Verlauf“ (früher Menüpunkt „Werkzeuge“ und die Ordnerlisten in
// den Einstellungen). Darunter der Ordnerbaum (wie auf der Festplatte) und die Fotos des gewählten Ordners.
const Folders = (() => {
  const { h, pref } = Util;
  const MAX = 1500;  // so viele Kacheln auf einmal, der Rest ueber die Bildansicht
  let list = null, tree = null, roots = [], cur = null, open = new Set(pref.get('foldersOpen', [])), seq = 0;
  const nf = x => (x || 0).toLocaleString(Util.locale());

  // Baum aus "a/b/c"-Ordnern bauen; Zwischenordner ohne eigene Fotos entstehen mit
  function build(folders) {
    const rs = new Map();
    for (const f of folders) {
      if (!rs.has(f.root)) rs.set(f.root, { key: f.root + ':', root: f.root, dir: '', name: Util.baseName(f.root_path), path: f.root_path, count: 0, total: 0, cover: null, kids: new Map() });
      let node = rs.get(f.root);
      const parts = f.dir ? f.dir.split('/') : [];
      parts.forEach((p, i) => {
        if (!node.kids.has(p)) {
          const dir = parts.slice(0, i + 1).join('/');
          node.kids.set(p, { key: f.root + ':' + dir, root: f.root, dir, name: p, count: 0, total: 0, cover: null, kids: new Map() });
        }
        node = node.kids.get(p);
      });
      node.count = f.count;
      node.cover = f.cover;
    }
    const sum = n => { n.total = n.count; for (const k of n.kids.values()) n.total += sum(k); return n.total; };
    for (const r of rs.values()) sum(r);
    return [...rs.values()];
  }

  async function reload() {
    [list, roots] = await Promise.all([
      Api.invoke('folders').catch(e => { Api.log('folders', String(e)); return []; }),
      Api.invoke('library_list').catch(() => []),
    ]);
    tree = build(list);
    if (!cur && tree.length) cur = pref.get('folder', null) || { root: tree[0].root, dir: '' };
    render();
  }

  // ---------- Kopf und Ordnerliste ----------
  async function addFolder(area) {
    if (area === 'documents') { await Docs.addFolder(); return reload(); }
    if (await MediaAccess.explain()) return;
    const p = await Api.pickFolder().catch(() => null);
    if (!p) return;
    try { await Api.invoke('library_add', { path: p }); } catch (e) { Ask.alert(T(String(e))); }
    reload();
  }
  function head() {
    const add = h('button', { class: 'primary', 'aria-haspopup': 'menu', title: T('Ordner hinzufügen'), onclick: () => Util.menu(add, [
      { ic: 'i-photos', label: T('Ordner mit Fotos …'), fn: () => addFolder('photos') },
      { ic: 'i-docs', label: T('Ordner mit Dokumenten …'), sub: T('Rechnungen, Verträge, Scans'), fn: () => addFolder('documents') },
    ]) }, Util.icon('i-plus'), h('span', {}, T('Ordner hinzufügen')));
    // 0.4: heißt „Fotos nach Ordnern“ (Dateien verwaltet „Dateien“); Mitglieder am Server: nur ansehen
    return h('header', { class: 'vbar' }, h('h1', {}, T('Fotos nach Ordnern')), h('div', { class: 'grow' }),
      h('button', { class: 'pc-wide srv-admin-only', onclick: () => Tools.open('organize'), title: T('Fotos oder Dokumente umbenennen und in Ordner einsortieren') }, T('Ordnen …')),
      h('button', { class: 'pc-wide srv-admin-only', onclick: () => Tools.open('export'), title: T('Kopien in einen anderen Ordner, auf Wunsch verkleinert') }, T('Exportieren …')),
      h('button', { class: 'pc-wide srv-admin-only', onclick: () => Tools.open('history'), title: T('Jeden Lauf von „Ordnen“ ansehen und zurücknehmen') }, T('Verlauf')),
      h('button', { class: 'pc-wide', onclick: () => Tools.open('dups'), title: T('Gleiche Dateien an mehreren Orten finden und die Kopien in den Papierkorb legen') }, T('Doppelte Dateien …')),
      App.role === 'member' ? null : add,
      // Mitglieder am Server: nur „Doppelte Dateien“ (Rechte prüft der Server je Datei)
      App.role === 'member' ? (App.mobile ? Util.moreBtn(() => [{ ic: 'i-copy', label: T('Doppelte Dateien …'), fn: () => Tools.open('dups') }]) : null) : Util.moreBtn(() => [
        ...(App.mobile ? [{ label: T('Ordnen …'), fn: () => Tools.open('organize') }, { label: T('Exportieren …'), fn: () => Tools.open('export') }, { label: T('Verlauf'), fn: () => Tools.open('history') }, { label: T('Doppelte Dateien …'), fn: () => Tools.open('dups') }, null] : []),
        App.mobile && !Api.server ? false : { ic: 'i-folders', label: T('Bibliotheken verwalten …'), fn: () => Libraries.manage() },
        { ic: 'i-sync', label: T('Alle Ordner neu einlesen'), fn: () => Api.invoke('index_start').catch(e => Ask.alert(T(String(e)))) },
        { ic: 'i-pause', label: T('Einlesen anhalten'), fn: () => Api.invoke('index_stop').catch(e => Ask.alert(T(String(e)))) },
      ]));
  }

  // 1.2.12 „Ordner umhängen“: neuer Pfad, Einträge samt Alben, Favoriten, Personen, Stichwörtern und Löschprotokoll
  // bleiben (relative Pfade, sonst Prüfsumme); danach werden nur die Unterschiede eingelesen
  async function remap(r) {
    const p = await Api.pickFolder().catch(() => null);
    if (!p) return;
    let chk;
    try { chk = await Api.invoke('library_remap_check', { id: r.id, path: p }); } catch (e) { return Ask.alert(T(String(e))); }
    const part = chk.sample ? chk.found / chk.sample : 1;
    let txt = T('„{0}“ umhängen auf\n{1}?', Util.baseName(r.path), p) + '\n\n' + T('{0} von {1} geprüften Dateien liegen dort schon am selben Platz.', nf(chk.found), nf(chk.sample));
    if (chk.sample && part < 0.5) txt += '\n\n' + T('Achtung: Die meisten Dateien fehlen dort. Anders abgelegte Dateien werden über die Prüfsumme wiedergefunden, Fehlendes fällt aus der Bibliothek.');
    txt += '\n\n' + T('Alben, Favoriten, Personen und Stichwörter bleiben erhalten. Vorher wird die Datenbank gesichert.');
    if (!await Ask.confirm(txt, { ok: T('Umhängen'), danger: chk.sample > 0 && part < 0.5 })) return;
    try {
      await Api.invoke('library_remap', { id: r.id, path: p });
      Files.toast(T('Ordner umgehängt – Unterschiede werden eingelesen.'));
    } catch (e) { Ask.alert(T(String(e))); }
    reload();
  }

  function rootRow(r) {
    const docs = r.area === 'documents';
    const lib = docs ? null : Libraries.ofPath(r.path);
    const state = !r.reachable ? h('span', { class: 'tag new' }, Util.icon('i-warn'), T('nicht erreichbar'))
      : r.last_err ? h('span', { class: 'hint warn' }, T(r.last_err))
        : r.last_scan ? h('span', Util.tipped({ class: 'tag ok' }, T('zuletzt eingelesen {0}', Util.fmtDateTime(new Date(r.last_scan)))), Util.icon('i-check'), T('eingelesen'))
          : h('span', { class: 'hint' }, T('wird eingelesen …'));
    const remove = async () => {
      const txt = docs ? T('„{0}“ aus den Dokumenten entfernen?\n\nDie Dateien selbst werden nicht gelöscht.', Util.baseName(r.path)) + '\n\n' + r.path
        : T('„{0}“ aus der Bibliothek entfernen?\n\nDie Fotos selbst werden nicht gelöscht. Namen und Gesichter bleiben gespeichert, falls die Fotos über einen anderen Ordner wieder auftauchen.', Util.baseName(r.path)) + '\n\n' + r.path;
      if (!await Ask.confirm(txt, { ok: T('Entfernen'), danger: true })) return;
      await Api.invoke('library_remove', { id: r.id }).catch(e => Ask.alert(T(String(e))));
      reload();
    };
    const canRemap = App.role !== 'member';
    const remapLink = !r.reachable && canRemap ? h('a', { href: '#', class: 'fd-remap', onclick: e => { e.preventDefault(); remap(r); } }, T('Umhängen …')) : null;
    return h('div', { class: 'li fd-root' + (r.reachable ? '' : ' off') }, Util.icon(docs ? 'i-docs' : 'i-folders'),
      h('div', { class: 'grow' }, h('b', {}, Util.baseName(r.path)), h('div', { class: 'sub' }, r.path, r.last_scan && r.reachable && !r.last_err ? ' · ' + T('zuletzt eingelesen {0}', Util.fmtDateTime(new Date(r.last_scan))) : ''),
        remapLink ? h('div', { class: 'sub' }, T('Ordner verschoben oder umbenannt?'), ' ', remapLink) : null),
      h('span', { class: 'tag' }, docs ? T('Dokumente') : T('Fotos')),
      lib ? h('span', { class: 'hint fd-lib' }, lib.name) : null,
      h('span', { class: 'hint fd-cnt' }, T('{0} Dateien', nf(r.count))),
      state,
      Util.moreBtn(() => [
        { ic: 'i-sync', label: T('Neu einlesen'), fn: () => Api.invoke('index_start').catch(e => Ask.alert(T(String(e)))) },
        App.mobile || Api.server ? false : { ic: 'i-folders', label: T('Im Explorer zeigen'), fn: () => Api.invoke('reveal_path', { path: r.path }).catch(e => Ask.alert(T(String(e)))) },
        canRemap ? { ic: 'i-fwd', label: T('Ordner umhängen …'), sub: T('Neuer Pfad, alles bleibt erhalten'), fn: () => remap(r) } : false,
        null,
        { ic: 'i-close', label: T('Aus Unforget entfernen …'), danger: true, fn: remove },
      ], T('Aktionen für {0}', Util.baseName(r.path)), 'plain'));
  }

  // ---------- Baum ----------
  const saveOpen = () => pref.set('foldersOpen', [...open]);
  function nodeEl(n, depth) {
    const kids = [...n.kids.values()].sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }));
    const isOpen = open.has(n.key) || depth === 0;
    const isCur = cur && cur.root === n.root && cur.dir === n.dir;
    const row = h('div', { class: 'fd-row' + (isCur ? ' on' : ''), style: `padding-left:${8 + depth * 16}px`, title: n.path || n.dir || n.name,
      role: 'treeitem', 'aria-expanded': kids.length ? String(isOpen) : null, 'aria-selected': String(!!isCur),
      onclick: () => { cur = { root: n.root, dir: n.dir }; pref.set('folder', cur); render(); } },
      kids.length && depth > 0 ? h('span', { class: 'fd-tog', onclick: e => { e.stopPropagation(); open.has(n.key) ? open.delete(n.key) : open.add(n.key); saveOpen(); render(); } },
        Util.icon(isOpen ? 'i-down' : 'i-fwd', 'ic sm')) : h('span', { class: 'fd-tog' }),
      Util.icon('i-folders', 'ic fd-ic'),
      h('span', { class: 'fd-name' }, n.name),
      h('span', { class: 'fd-n' }, nf(n.total)));
    return [row, isOpen ? kids.map(k => nodeEl(k, depth + 1)) : []];
  }

  function find(nodes, root, dir) {
    for (const n of nodes) {
      if (n.root === root && n.dir === dir) return n;
      const k = find([...n.kids.values()], root, dir);
      if (k) return k;
    }
    return null;
  }

  // ---------- Handy: eine Ordner-Ansicht mit Kacheln („Auf diesem Handy“), erreichbar aus „Fotos → Ordner …“ und „Mehr“ ----------
  // Antippen zeigt den Ordner in „Fotos“, die Nadel heftet ihn dort in der Leiste an. Welche Ordner Unforget zeigt
  // (hinzufügen, entfernen) und Ordnen/Exportieren/Verlauf stehen unter ⋯.
  let showRoots = false, phoneSig = null;
  async function renderPhone(sec) {
    const all = await PhotoFolders.entries().catch(() => []);
    if (App.view !== 'folders') return;
    // F1: eine Gruppe (Kamera, Screenshots, WhatsApp) und ein Ordner, der sie allein ausmacht, nicht doppelt; Ordner
    // in einer Gruppe mit Untertitel „in WhatsApp“; gleich benannte Ordner mit dem Pfad als Untertitel
    const groups = all.filter(f => f.path.startsWith('@') && f.path !== '@fav');
    const inGroup = f => groups.find(g => PhotoFolders.inGroup(g.path, f.path));
    const es = all.filter(f => {
      if (f.path.startsWith('@')) return true;
      const g = inGroup(f);
      return !(g && g.count === f.count);
    }).map(f => {
      if (f.path.startsWith('@')) return f;
      const g = inGroup(f);
      // gleich benannte Ordner (WhatsApp: „Sent“, „Private“ je in Images und Video): Untertitel mit dem Ordner
      // darüber („in WhatsApp Video“), damit jeder Eintrag eindeutig ist (0.4 Schluss A4)
      // Ordner darüber, relativ zum Speicher; so viele Stufen, bis er sich von allen gleichnamigen unterscheidet
      const ups = p => p.replace(/^\/storage\/emulated\/0\/?/, '').split(/[\\/]/).filter(Boolean).slice(0, -1);
      const twins = all.filter(x => !x.path.startsWith('@') && x.path !== f.path && x.name === f.name);
      if (!twins.length) return { ...f, sub: g ? T('in {0}', g.name) : '' };
      const mine = ups(f.path), tail = (a, k) => a.slice(-k).join('/');
      let k = 1;
      while (k < mine.length && twins.some(x => tail(ups(x.path), k) === tail(mine, k))) k++;
      return { ...f, sub: mine.length ? T('in {0}', tail(mine, k)) : T('Interner Speicher') };
    });
    // gleiche Ordner, gleiche Zahlen: nichts neu zeichnen (sonst laden alle Titelbilder neu – Flackern beim Einlesen)
    const sig = JSON.stringify([es, roots, showRoots, I18n.lang]);
    headSig = null; shownKey = null;
    if (sig === phoneSig && sec.querySelector('.pf-grid')) return;
    phoneSig = sig;
    const grid = h('div', { class: 'pf-grid' }, es.map(f => h('div', { class: 'pf-card' + (f.current ? ' on' : ''), 'aria-label': f.name,
      onclick: async () => { await PhotoFolders.select(f.path); App.show('photos'); } },
      h('div', { class: 'pf-cover' }, f.cover ? h('img', { 'data-src': Api.thumb(f.cover), alt: '', onerror: e => { e.target.parentNode.classList.add('broken'); e.target.parentNode.prepend(Util.icon(f.icon || 'i-folders')); } }) : Util.icon(f.icon || 'i-folders'),
        h('button', { class: 'pf-pin' + (f.pinned ? ' on' : ''), 'aria-pressed': String(f.pinned), 'aria-label': f.pinned ? T('Aus der Leiste in „Fotos“ lösen') : T('In der Leiste in „Fotos“ anheften'),
          onclick: async e => { e.stopPropagation(); await PhotoFolders.pin(f.path, !f.pinned); renderPhone(sec); } }, Util.icon('i-pin'))),
      h('b', { class: 'ell' }, f.name), f.sub ? h('span', { class: 'hint ell' }, f.sub) : '', h('span', { class: 'hint' }, f.count === 1 ? T('1 Foto oder Video') : T('{0} Fotos und Videos', nf(f.count))))));
    // F3: „Foto-Ordner“ gehört zu Fotos (geöffnet über den Chip „Alle Ordner“) – Zurück führt dorthin
    const headEl = h('header', { class: 'vbar' }, Util.ibtn('i-back', T('Zurück zu Fotos'), () => App.show('photos'), 'plain'), h('h1', {}, T('Foto-Ordner')), h('div', { class: 'grow' }),
      Util.moreBtn(() => [
        { ic: 'i-plus', label: T('Ordner mit Fotos …'), fn: () => addFolder('photos') },
        { ic: 'i-plus', label: T('Ordner mit Dokumenten …'), fn: () => addFolder('documents') },
        { ic: 'i-folders', label: showRoots ? T('Angezeigte Ordner ausblenden') : T('Angezeigte Ordner verwalten'), fn: () => { showRoots = !showRoots; renderPhone(sec); } },
        null,
        { label: T('Ordnen …'), fn: () => Tools.open('organize') }, { label: T('Exportieren …'), fn: () => Tools.open('export') }, { label: T('Verlauf'), fn: () => Tools.open('history') },
        null,
        { ic: 'i-sync', label: T('Alle Ordner neu einlesen'), fn: () => Api.invoke('index_start').catch(e => Ask.alert(T(String(e)))) },
      ]));
    sec.querySelector('header').replaceWith(headEl);
    sec.querySelector('.fd-wrap').hidden = true;
    sec.querySelector('#fdRoots').replaceChildren(...(showRoots ? [h('div', { class: 'list' }, roots.map(rootRow))] : []));
    sec.querySelector('#fdEmpty').replaceChildren(...(es.length > 1 || roots.length ? [
      h('p', { class: 'hint pf-hint' }, T('Auf diesem Handy. Antippen zeigt den Ordner in „Fotos“, die Nadel heftet ihn dort an.')), grid]
      : [Util.blank('i-folders', T('Noch keine Fotos gefunden'), T('Erlaube Unforget den Zugriff auf deine Fotos oder füge einen Ordner hinzu.'),
        h('button', { class: 'primary', onclick: () => addFolder('photos') }, T('Ordner hinzufügen …')))]));
    loadCovers(grid);
  }

  // Titelbilder: sichtbare zuerst, von oben nach unten (0.4 B4). Die Bild-Warteschlange in Rust nimmt die neueste
  // Anfrage zuerst (protoqueue.rs) – darum von unten nach oben anfragen, dann kommen die oberen zuerst dran.
  // Weiter unten erst beim Scrollen.
  let coverIo = null;
  function loadCovers(grid) {
    coverIo?.disconnect();
    coverIo = new IntersectionObserver(es => {
      const vis = es.filter(e => e.isIntersecting).sort((a, b) => b.boundingClientRect.top - a.boundingClientRect.top || b.boundingClientRect.left - a.boundingClientRect.left);
      for (const e of vis) { coverIo.unobserve(e.target); e.target.src = e.target.dataset.src; }
    }, { rootMargin: '0px 0px 300px 0px' });
    for (const img of grid.querySelectorAll('img[data-src]')) coverIo.observe(img);
  }

  // Kacheln je Foto weiterverwenden (wie in „Fotos“): kommen während einer Übertragung neue Dateien dazu, bleiben die
  // vorhandenen Kacheln samt geladenem Bild stehen, nur die neuen werden eingefügt (Platzhalter in Theme-Farbe, das Bild
  // erscheint erst fertig geladen). Gleiche Daten -> nichts neu zeichnen.
  let tiles = new Map(), shownKey = null, shownTl = null, headSig = null;
  function tileFor(id) {
    let t = tiles.get(id);
    if (t) return t;
    const img = h('img', { 'data-src': Api.thumb(id), draggable: 'false', alt: '', onerror: e => e.target.parentNode.classList.add('broken') });
    img.addEventListener('load', () => img.classList.add('ok'));
    t = h('div', { class: 'tile pg', 'aria-label': T('Foto öffnen'), onclick: () => { const i = shownTl.ids.indexOf(id); if (i >= 0) Viewer.open(shownTl, i); },
      oncontextmenu: e => { e.preventDefault(); Files.menu(e.clientX, e.clientY, id); } }, img);
    tiles.set(id, t);
    return t;
  }
  const sameTl = (a, b) => a && b && a.ids.length === b.ids.length && a.ids.every((x, i) => x === b.ids[i])
    && a.day.every((x, i) => x === b.day[i]) && a.video.every((x, i) => !!x === !!b.video[i]);

  async function render() {
    const sec = document.getElementById('v-folders');
    if (!tree || App.view !== 'folders') return;
    if (App.mobile && !Api.server) return renderPhone(sec);
    // Kopf, Ordnerliste und Baum nur bei geänderten Angaben neu (sonst springen Knöpfe und Scrollstelle)
    const st = Status.last?.();
    const sig = JSON.stringify([roots, list, cur, [...open], st && [st.added, st.changed, st.removed], I18n.lang, App.mobile]);
    const same = sig === headSig;
    headSig = sig;
    phoneSig = null;
    if (!same) sec.querySelector('header').replaceWith(head());
    const rootsBox = sec.querySelector('#fdRoots'), wrap = sec.querySelector('.fd-wrap');
    const treeBox = sec.querySelector('#fdTree'), body = sec.querySelector('#fdBody');
    if (same && !roots.length) return;
    if (!roots.length) {
      shownKey = null;
      rootsBox.replaceChildren();
      wrap.hidden = true;
      sec.querySelector('#fdEmpty').replaceChildren(Util.blank('i-folders', T('Noch kein Ordner'),
        T('Füge einen Ordner mit Fotos oder Dokumenten hinzu – gern auch auf einem Netzlaufwerk. Unforget liest nur und lädt nichts hoch.'),
        h('button', { class: 'primary', onclick: () => addFolder('photos') }, T('Ordner hinzufügen …'))));
      return;
    }
    if (!same) {
      sec.querySelector('#fdEmpty').replaceChildren();
      wrap.hidden = false;
      rootsBox.replaceChildren(...[h('div', { class: 'list' }, roots.map(rootRow)),
        st && (st.added || st.changed || st.removed) ? h('div', { class: 'hint fd-last' }, T('Zuletzt eingelesen: {0} neu, {1} geändert, {2} entfernt', nf(st.added), nf(st.changed), nf(st.removed))) : null].filter(Boolean));
    }
    if (!tree.length) {
      shownKey = null;
      treeBox.replaceChildren();
      body.replaceChildren(h('div', { class: 'hint pad' }, T('Noch keine Fotos eingelesen.')));
      return;
    }
    if (!same) {
      const sc = treeBox.scrollTop;
      treeBox.setAttribute('role', 'tree');
      treeBox.replaceChildren(...tree.map(n => nodeEl(n, 0)).flat(Infinity).filter(x => x != null && x !== false));
      treeBox.scrollTop = sc;
    }
    const node = find(tree, cur?.root, cur?.dir) || tree[0];
    cur = { root: node.root, dir: node.dir };
    const rec = pref.get('folderRecursive', true);
    const my = ++seq;
    const tl = await Api.invoke('folder_photos', { root: node.root, dir: node.dir, recursive: rec }).catch(() => null);
    if (my !== seq || !tl) return;
    // derselbe Ordner mit denselben Fotos: Raster bleibt, wie es ist
    const key = `${node.root}:${node.dir}:${rec}:${I18n.lang}`;
    const sameDir = key === shownKey && body.querySelector('.pgrid, .hint.pad');
    if (sameDir && sameTl(shownTl, tl)) return;
    if (key !== shownKey) tiles = new Map();
    shownKey = key;
    shownTl = tl;
    const keep = sameDir ? body.scrollTop : 0;
    const rootNode = tree.find(r => r.root === node.root);
    const crumbs = [rootNode?.name, ...(node.dir ? node.dir.split('/') : [])].filter(Boolean).join(' › ');
    const used = new Map(), want = [];
    let m = null;
    tl.ids.slice(0, MAX).forEach((id, i) => {
      const mk = Math.floor(tl.day[i] / 100);
      if (mk !== m) {
        m = mk;
        const hk = 'm' + mk;
        let hd = tiles.get(hk);
        if (!hd) hd = h('div', { class: 'pg-year pg-day' }, new Date(Math.floor(mk / 100), mk % 100 - 1, 1).toLocaleDateString(Util.locale(), { month: 'long', year: 'numeric' }));
        used.set(hk, hd);
        want.push(hd);
      }
      const t = tileFor(id);
      const v = t.querySelector('.vid');
      if (tl.video[i] && !v) t.append(h('span', { class: 'vid' }, Util.icon('i-play')));
      else if (!tl.video[i] && v) v.remove();
      used.set(id, t);
      want.push(t);
    });
    tiles = used;
    // derselbe Ordner, Raster steht schon: nur einfügen/entfernen, was sich geändert hat (vorhandene Kacheln bleiben liegen)
    const old = sameDir && body.querySelector('.pgrid');
    if (old && tl.ids.length) {
      want.forEach((el, k) => { if (old.children[k] !== el) old.insertBefore(el, old.children[k] || null); });
      while (old.children.length > want.length) old.lastElementChild.remove();
      body.querySelector('.fd-head .hint').textContent = T('{0} Fotos', nf(tl.ids.length));
      body.querySelector(':scope > .more')?.remove();
      if (tl.ids.length > MAX) body.append(h('button', { class: 'more', onclick: () => Viewer.open(tl, MAX) }, T('… und {0} weitere ansehen', nf(tl.ids.length - MAX))));
      return;
    }
    const grid = h('div', { class: 'pgrid' }, want);
    body.replaceChildren(...[
      h('div', { class: 'fd-head' },
        h('div', Util.tipped({ class: 'fd-path' }, (rootNode?.path || '') + (node.dir ? '\\' + node.dir.replace(/\//g, '\\') : '')), crumbs),
        h('span', { class: 'hint' }, T('{0} Fotos', nf(tl.ids.length))),
        h('div', { class: 'grow' }),
        h('label', { class: 'opt' }, h('input', { type: 'checkbox', checked: rec, onchange: e => { pref.set('folderRecursive', e.target.checked); render(); } }), T('Mit Unterordnern'))),
      tl.ids.length ? grid : h('div', { class: 'hint pad' }, T('Keine Fotos direkt in diesem Ordner.')),
      tl.ids.length > MAX ? h('button', { class: 'more', onclick: () => Viewer.open(tl, MAX) }, T('… und {0} weitere ansehen', nf(tl.ids.length - MAX))) : null].filter(Boolean));
    body.scrollTop = keep;
  }

  const show = () => { if (tree) render(); reload(); };
  const changed = () => { if (App.view === 'folders') reload(); else tree = null; };
  return { show, changed, render, addFolder };
})();
