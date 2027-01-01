// Alben: automatisch erkannte (Urlaube, Ausfluege, Dienstreisen, eigene Kategorien) und eigene Alben.
// Die Erkennung laeuft in Rust (analyze.rs, wie Sort My Pictures). Hier: Uebersicht nach Jahren, Filter nach Art,
// ein Album mit seinen Fotos; Art aendern, umbenennen, als geprueft markieren, Fotos entfernen/zurueckholen.
// Online-Ortsnamen (🌐, Einstellung geocode) werden hier nachgeladen: hoechstens eine Anfrage pro Sekunde.
const Albums = (() => {
  const { h, pref } = Util;
  let data = null, box = null, open = null, loading = null;
  const kindOf = id => data?.kinds.find(k => k.id === id) || { id, label: id, plural: id, color: '#868e96' };
  // eigene Kategorie ohne Namen: Rust nennt sie „Kategorie {n}“
  const unnamed = s => { const m = /^Kategorie (\d+)$/.exec(s || ''); return m ? T('Kategorie {0}', m[1]) : s; };
  const kindLabel = k => (k.custom ? unnamed(k.label) : T(k.label));
  const kindPlural = k => (k.custom ? unnamed(k.plural) : T(k.plural));
  // Begruendung aus Rust: { t, a, parts }
  const reasonText = r => !r ? '' : T(r.t, ...r.a.map(x => T(x))) + (r.parts?.length ? ` (${r.parts.map(reasonText).join(', ')})` : '');
  // Nie rohe Koordinaten als Titel: ohne Ortsnamen „Ausflug · 14. Juni 2025“, mehrtaegig „Urlaub · Juni 2025“
  // (Koordinaten nur in den Details des Albums)
  const title = a => a.kind === 'device' ? (a.title || T('Gerät'))
    : a.title && a.place_src !== 'coord' ? shortPlace(a.title)
    : a.place_src === 'coord' ? kindDate(a) : (a.title || T('Ohne Titel'));
  // H1: „Mariazell, Österreich“ -> „Mariazell“, wenn Österreich das Heimatland ist (das Land, das in den Ortsnamen
  // der Alben am häufigsten vorkommt); andere Länder bleiben
  let homeCountry = null;
  const findHome = () => {
    const n = {};
    for (const a of data?.albums || []) { const p = (a.title || '').split(', '); if (a.place_src !== 'coord' && p.length > 1) n[p.at(-1)] = (n[p.at(-1)] || 0) + 1; }
    const best = Object.entries(n).sort((x, y) => y[1] - x[1])[0];
    homeCountry = best && best[1] >= 2 ? best[0] : null;
  };
  const shortPlace = t => homeCountry && t.endsWith(', ' + homeCountry) ? t.slice(0, -(homeCountry.length + 2)) : t;
  function kindDate(a) {
    if (!a.start) return kindLabel(kindOf(a.kind));
    const loc = Util.locale(), s = new Date(a.start), e = new Date(a.end || a.start);
    if (a.days <= 1) return s.toLocaleDateString(loc, { day: 'numeric', month: 'long', year: 'numeric' });
    const month = (d, y) => d.toLocaleDateString(loc, y ? { month: 'long', year: 'numeric' } : { month: 'long' });
    const same = s.getMonth() === e.getMonth() && s.getFullYear() === e.getFullYear();
    return same ? month(s, true) : `${month(s, s.getFullYear() !== e.getFullYear())} – ${month(e, true)}`;
  }
  const coords = a => a.place_src === 'coord' && a.lat != null ? `${a.lat.toFixed(3)}, ${a.lon.toFixed(3)}` : '';
  function range(a) {
    if (!a.start) return '';
    const s = new Date(a.start), e = new Date(a.end);
    return a.days > 1 || (a.kind === 'device' && Util.fmtDate(s) !== Util.fmtDate(e)) ? `${Util.fmtDate(s)} – ${Util.fmtDate(e)}` : Util.fmtDate(s);
  }

  async function reload() {
    const my = loading = Api.invoke('albums_list');
    let d;
    try { d = await my; } catch (e) { Api.log('albums_list', String(e)); return; }
    if (my !== loading) return;
    data = d;
    findHome();
    render();
    geocode();
  }

  // ---------- Online-Ortsnamen (Nominatim), nur wenn eingeschaltet ----------
  let geoBusy = false;
  async function geocode() {
    if (geoBusy || !App.settings.geocode) return;
    const todo = await Api.invoke('geo_missing').catch(() => []);
    if (!todo.length) return;
    geoBusy = true;
    let n = 0;
    try {
      for (const [lat, lon] of todo) {
        if (!App.settings.geocode) break;
        status(T('Ortsnamen (online) … {0} / {1}', ++n, todo.length));
        try {
          const url = `https://nominatim.openstreetmap.org/reverse?format=jsonv2&zoom=10&accept-language=${I18n.lang}&lat=${lat.toFixed(4)}&lon=${lon.toFixed(4)}`;
          const res = await fetch(url, { headers: { Accept: 'application/json' } });
          // A8: gesperrt oder zu viele Anfragen – diesen Durchlauf beenden (nicht weiter anklopfen), beim nächsten Mal weiter
          if (res.status === 403 || res.status === 429) { Api.log('geocode', `Nominatim ${res.status}, Pause`); break; }
          if (res.ok) {
            const a = (await res.json()).address || {};
            await Api.invoke('geo_set', { lat, lon, value: { country: a.country || '', state: a.state || '',
              town: a.city || a.town || a.village || a.municipality || a.county || a.state || '' } });
          }
        } catch (e) { Api.log('geocode', String(e)); }
        await new Promise(r => setTimeout(r, 1100));  // Nominatim: hoechstens eine Anfrage pro Sekunde
      }
    } finally { geoBusy = false; status(''); }
    const d = await Api.invoke('albums_list').catch(() => null);
    if (d) { data = d; render(); }
  }
  const status = t => { const el = document.getElementById('albStatus'); if (el) el.textContent = t; };
  // Einmal fragen (wie die Karte beim Hintergrund): nur wenn es Alben ohne Ortsnamen gibt und geocode aus ist.
  // Antwort gilt fuer dieses Geraet (pref, nicht abgeglichen); aendern unter Einstellungen → Datenschutz & Online
  function geoAsk() {
    if (App.settings.geocode || pref.get('albGeoAsked', false) || !data.albums.some(a => a.place_src === 'coord')) return null;
    const answer = async on => {
      pref.set('albGeoAsked', true);
      if (on) {
        App.settings.geocode = true;
        await Api.invoke('settings_set', { key: 'geocode', value: true }).catch(e => Ask.alert(String(e)));
      }
      render();
      if (on) geocode();
    };
    return Util.note('i-globe', [T('Ortsnamen für Alben aus dem Internet holen?'), ' ', h('span', { class: 'hint' }, T('Sendet je Album einen Kartenpunkt an OpenStreetMap.'))], [
      h('button', { class: 'txt', onclick: () => answer(true) }, T('Einschalten')),
      h('button', { class: 'txt', onclick: () => answer(false) }, T('Nein'))]);
  }

  // ---------- Uebersicht ----------
  function render() {
    if (!box || App.view !== 'albums') return;
    // H3: ein geöffnetes Album ist eine eigene Seite (Kopf der Übersicht mit „Neues Album“, Regeln, Chips aus)
    document.getElementById('v-albums').classList.toggle('alb-open', !!open);
    if (open) return renderAlbum();
    const sec = document.getElementById('v-albums');
    if (!data) { box.replaceChildren(h('div', { class: 'hint pad loading' }, T('Lade …'))); return; }
    const filter = pref.get('albFilter', 'all');
    const counts = {};
    for (const a of data.albums) counts[a.kind] = (counts[a.kind] || 0) + 1;
    const chips = [['all', T('Alle'), data.albums.filter(a => a.kind !== 'none').length]]
      .concat(data.kinds.filter(k => counts[k.id]).map(k => [k.id, kindPlural(k), counts[k.id], k.color]))
      .concat(counts.manual ? [['manual', T('Eigene Alben'), counts.manual]] : [])
      .concat(counts.device ? [['device', T('Geräte'), counts.device]] : []);
    sec.querySelector('#albChips').replaceChildren(...chips.map(([id, label, n, color]) =>
      h('button', { class: 'chip' + (filter === id ? ' on' : ''), onclick: () => { pref.set('albFilter', id); render(); } },
        color ? h('i', { class: 'dot', style: `background:${color}` }) : null, label, h('span', { class: 'n' }, n))));
    const list = data.albums.filter(a => filter === 'all' ? a.kind !== 'none' : a.kind === filter)
      .sort((a, b) => (b.start || 0) - (a.start || 0));
    sec.querySelector('#albCount').textContent = T('{0} Alben', list.length);
    if (!data.albums.length) {
      box.replaceChildren(Util.blank('i-albums', T('Noch keine Alben'), data.with_gps
        ? T('Keine Urlaube oder Ausflüge erkannt. Die Grenzen lassen sich oben unter „Regeln …“ anpassen.')
        : T('Alben entstehen von selbst aus Fotos mit Standort (Urlaube, Ausflüge, Dienstreisen) – oder du legst eigene an.'),
        h('button', { class: 'primary', onclick: () => document.getElementById('albNew').click() }, T('Neues Album …'))));
      return;
    }
    const out = [geoAsk()].filter(Boolean);
    let y = null, grid = null;
    for (const a of list) {
      const yr = a.start ? new Date(a.start).getFullYear() : '';
      if (yr !== y) { y = yr; out.push(h('h3', { class: 'alb-year' }, String(yr || T('Ohne Datum')))); grid = h('div', { class: 'alb-grid' }); out.push(grid); }
      grid.append(card(a));
    }
    // A8: Ortsnamen kommen (wenn eingeschaltet) aus OpenStreetMap/Nominatim – Namensnennung nach ODbL
    if (App.settings.geocode && list.length) out.push(h('p', { class: 'hint alb-attr' }, T('Ortsnamen:'), ' ',
      h('a', { href: '#', onclick: e => { e.preventDefault(); Util.openWeb('osm'); } }, '© ' + T('OpenStreetMap-Mitwirkende')), ' (ODbL)'));
    box.replaceChildren(...out.flat(Infinity).filter(x => x != null && x !== false));
  }

  function card(a) {
    if (a.kind === 'device') return h('button', { class: 'alb-card', onclick: () => openAlbum(a.id) },
      h('div', { class: 'alb-cover' }, a.cover ? h('img', { 'data-src': Api.thumb(a.cover), draggable: 'false' }) : null),
      h('div', { class: 'alb-title' }, Util.icon('i-phone', 'ic sm'), ' ', title(a)),
      h('div', { class: 'hint' }, [T('Fotos von diesem Gerät'), T('{0} Fotos', a.count), a.ok ? T('in meiner Zeitleiste') : null].filter(Boolean).join(' · ')));
    const k = a.kind === 'manual' ? { label: 'Eigenes Album', color: 'var(--muted)' } : kindOf(a.kind);
    return h('button', { class: 'alb-card', onclick: () => openAlbum(a.id) },
      h('div', { class: 'alb-cover' }, a.cover ? h('img', { 'data-src': Api.thumb(a.cover), draggable: 'false' }) : null,
        a.ok ? h('span', Util.tipped({ class: 'alb-ok' }, T('Geprüft')), Util.icon('i-check')) : null),
      h('div', { class: 'alb-title', title: a.title || '' }, title(a)),
      // H2: Punkt vor der Art (bleibt mit ihr zusammen), Zeitraum und Anzahl danach; höchstens zwei Zeilen
      h('div', { class: 'hint alb-meta' }, h('span', { class: 'alb-kind' }, h('i', { class: 'dot', style: `background:${k.color}` }), a.kind === 'manual' ? manualLabel(a) : kindLabel(k)),
        [a.place_src === 'coord' && a.days <= 1 ? null : range(a), T('{0} Fotos', a.count)].filter(Boolean).map(x => [' · ', x])));
  }

  // eigenes Album / geteilt mit … / von <Gerät>
  const manualLabel = a => a.from ? T('von {0}', a.from) : a.shared ? T('Eigenes Album · geteilt') : T('Eigenes Album');

  // „Teilen …“: mit gekoppelten Geräten von jemand anderem (an/aus); später auch an andere Apps
  async function shareMenu(anchor, a, ids) {
    const s = a.from ? { devices: [] } : await Api.invoke('album_shares', { id: a.id }).catch(() => ({ devices: [] }));
    const items = s.devices.map(d => [(d.on ? '✓ ' : '  ') + d.name, async () => {
      await Api.invoke('album_share', { id: a.id, device: d.device, on: !d.on }).catch(e => Ask.alert(T(String(e))));
      Files.toast(d.on ? T('„{0}“ ist nicht mehr mit {1} geteilt.', title(a), d.name) : T('„{0}“ wird beim nächsten Abgleich mit {1} geteilt.', title(a), d.name));
      changed();
    }, T('Fotos gehen als Kopie hin, ohne Personennamen. {0} darf Fotos hinzufügen, entfernen und löschen kannst nur du.', d.name)]);
    if (!a.from && !s.devices.length) items.push([T('Noch kein Gerät von jemand anderem verbunden'), () => App.show('phones'),
      T('Unter „Handys“ → „Handy verbinden“ → „Das Handy gehört jemand anderem“')]);
    const apps = Share.appItems(ids, title(a));
    if (apps.length) { if (items.length) items.push('hr'); items.push(...apps); }
    Files.popup(anchor, items);
  }

  // ---------- Ein Album ----------
  // 1.2.6 A3: dasselbe Album erneut (nach Umbenennen, Entfernen, Rückkehr): erst laden, dann tauschen – die Fotos
  // bleiben stehen, die Scrollstelle auch (vorher „Lade …“ und Sprung nach oben)
  // Ein anderes Album: die Übersicht bleibt stehen, bis die Fotos da sind; erst nach 300 ms die Albumseite ohne Fotos
  let want = null;
  async function openAlbum(id) {
    const same = open?.id === id && !!open.photos;
    want = id;
    const late = same ? 0 : setTimeout(() => { if (want === id && open?.id !== id) { open = { id, photos: null }; renderAlbum(); } }, 300);
    const p = await Api.invoke('album_photos', { id }).catch(e => { Ask.alert(String(e)); return null; });
    clearTimeout(late);
    if (want !== id) return;
    if (!p) { if (open?.id === id && !open.photos) { open = null; render(); } return; }
    if (open?.id !== id) open = { id, photos: null };
    open.photos = p;
    renderAlbum();
    if (open) open.keep = true;
  }
  function closeAlbum() { want = null; open = null; render(); }
  // Handy: Zurück – erst die Auswahl, dann das Album schliessen (true = erledigt)
  function back() {
    if (App.view !== 'albums' || !open) return false;
    if (open.sel) { open.sel = null; renderAlbum(); } else closeAlbum();
    return true;
  }
  async function changed() {
    await reload();
    if (open) openAlbum(open.id);
  }

  // onTap(i, id): statt die Bildansicht zu öffnen (z. B. Auswählen im Geräte-Album)
  function grid(tl, onMenu, onTap, act) {
    const g = h('div', { class: 'pgrid' });
    let d = null;
    tl.ids.forEach((id, i) => {
      if (tl.day[i] !== d) {
        d = tl.day[i];
        const s = String(d), date = new Date(+s.slice(0, 4), +s.slice(4, 6) - 1, +s.slice(6, 8));
        g.append(h('div', { class: 'pg-year pg-day' }, date.toLocaleDateString(Util.locale(), { weekday: 'short', day: 'numeric', month: 'long', year: 'numeric' })));
      }
      const t = h('div', { class: 'tile pg', onclick: () => onTap ? onTap(i, id) : Viewer.open(tl, i),
        oncontextmenu: e => { e.preventDefault(); onMenu?.(e, id); } },
        h('img', { 'data-src': Api.thumb(id), draggable: 'false', onerror: e => e.target.parentNode.classList.add('broken') }),
        tl.video[i] ? h('span', { class: 'vid' }, Util.icon('i-play')) : null,
        act ? h('button', { class: 'ibtn tile-act', title: act.name, 'aria-label': act.name, onclick: e => { e.stopPropagation(); act.fn(id); } }, Util.icon(act.ic)) : null);
      g.append(t);
    });
    return g;
  }

  let menu = null;
  const closeMenu = () => { menu?.remove(); menu = null; };
  document.addEventListener('mousedown', e => { if (menu && !menu.contains(e.target)) closeMenu(); }, true);
  function popup(x, y, items) {
    closeMenu();
    menu = h('div', { class: 'ctxmenu' }, items.map(([label, fn]) => h('button', { class: 'cm-item', onclick: () => { closeMenu(); fn(); } }, label)));
    document.body.append(menu);
    const r = menu.getBoundingClientRect();
    menu.style.left = Math.max(4, Math.min(x, innerWidth - r.width - 4)) + 'px';
    menu.style.top = Math.max(4, Math.min(y, innerHeight - r.height - 4)) + 'px';
  }

  // Geräte-Album eines fremden Geräts: Schalter „In meiner Zeitleiste zeigen“, einzelne Fotos „Zu meinen Fotos“
  function renderDevice(a) {
    const p = open.photos;
    const dev = a.id.slice(2);
    const adopted = new Set(p?.adopted || []);
    const sel = open.sel;   // null = ansehen, Set = auswählen
    const act = async (on) => {
      const ids = [...sel];
      if (!ids.length) return;
      await Api.invoke('device_adopt', { ids, on }).catch(e => Ask.alert(T(String(e))));
      Files.toast(on ? T('{0} Fotos sind jetzt in deinen Fotos.', ids.length) : T('{0} Fotos sind wieder nur hier im Geräte-Album.', ids.length));
      open.sel = null;
      changed();
    };
    const head = h('div', { class: 'phead' },
      h('button', { class: 'back', onclick: () => { if (open.sel) { open.sel = null; renderAlbum(); } else closeAlbum(); }, title: T('Zurück') }, '‹'),
      h('div', { class: 'pname' }, h('b', { class: 'alb-devname' }, title(a)),
        h('div', { class: 'hint' }, T('Fotos von diesem Gerät'), ' · ', T('{0} Fotos', a.count), adopted.size ? ' · ' + T('{0} in meinen Fotos', adopted.size) : '')),
      h('div', { class: 'grow' }),
      sel ? [h('span', { class: 'hint' }, T('{0} ausgewählt', sel.size)),
        h('button', { class: 'primary', disabled: !sel.size, onclick: () => act(true) }, T('Zu meinen Fotos')),
        h('button', { disabled: !sel.size, onclick: () => act(false), title: T('Wieder nur hier im Geräte-Album zeigen') }, T('Nicht in meinen Fotos')),
        h('button', { onclick: () => { open.sel = null; renderAlbum(); } }, T('Fertig'))]
        : h('button', { onclick: () => { open.sel = new Set(); renderAlbum(); } }, T('Auswählen')));
    const show = h('label', { class: 'field check alb-show' },
      h('input', { type: 'checkbox', checked: !!a.ok, onchange: async e => {
        await Api.invoke('device_show', { device: dev, on: e.target.checked }).catch(err => Ask.alert(T(String(err))));
        changed();
      } }),
      h('span', {}, T('In meiner Zeitleiste zeigen')),
      h('span', { class: 'hint' }, T('Alle Fotos dieses Geräts erscheinen dann auch in Fotos, Suche und Karte. Sonst nur die, die du „Zu meinen Fotos“ nimmst.')));
    const g = p ? grid(p.tl, null, sel ? (i, id) => { sel.has(id) ? sel.delete(id) : sel.add(id); renderDevice(a); } : null)
      : h('div', { class: 'hint pad loading' }, T('Lade …'));
    if (p) [...g.querySelectorAll('.tile')].forEach((t, i) => {
      const id = p.tl.ids[i];
      if (adopted.has(id)) t.append(h('span', Util.tipped({ class: 'alb-mine' }, T('In meinen Fotos')), Util.icon('i-check')));
      if (sel) t.classList.toggle('sel', sel.has(id));
    });
    box.replaceChildren(...[head, show, g,
      h('div', { class: 'hint alb-tip' }, T('Gesichert wird, was der Besitzer am Gerät einstellt. Nicht übernommene Fotos erscheinen nur hier.'))].filter(Boolean));
  }

  function renderAlbum() {
    document.getElementById('v-albums').classList.toggle('alb-open', !!open);
    const a = data?.albums.find(x => x.id === open.id);
    if (!a) { open = null; return render(); }
    document.getElementById('albCount').textContent = '';
    if (a.kind === 'device') return renderDevice(a);
    const manual = a.kind === 'manual';
    const received = manual && !!a.from;   // geteilt von jemand anderem: nur hinzufügen
    const p = open.photos;
    const sel = received ? null : open.sel;   // null = ansehen, Set = auswählen (Entfernen nur über die Auswahl, H3)
    const set = async args => { await Api.invoke('album_set', { id: a.id, kind: null, name: null, ok: null, ...args }).catch(e => Ask.alert(String(e))); changed(); };
    const kinds = data.kinds.map(k => h('option', { value: k.id, selected: k.id === a.kind }, kindLabel(k) + (k.id === a.auto_kind && a.kind !== a.auto_kind ? ' (' + T('Vorschlag') + ')' : '')));
    const removeSel = async () => {
      const ids = [...(sel || [])];
      if (!ids.length) return;
      await Api.invoke('album_exclude', { id: a.id, ids, back: false }).catch(err => Ask.alert(String(err)));
      Files.toast(T('{0} Fotos aus dem Album genommen – unter „Entfernt“ zurückholbar.', ids.length));
      open.sel = null;
      changed();
    };
    if (sel) {
      // Auswahl: eigene Leiste statt des Albumkopfs (wie Google Fotos)
      const bar = h('div', { class: 'phead alb-selbar' },
        h('button', { class: 'back', onclick: () => { open.sel = null; renderAlbum(); }, title: T('Auswahl aufheben') }, '×'),
        h('b', { class: 'alb-selcount' }, T('{0} ausgewählt', sel.size)),
        h('button', { class: 'danger', disabled: !sel.size, onclick: removeSel, title: T('Aus dem Album entfernen'), 'aria-label': T('Aus dem Album entfernen') }, Util.icon('i-trash'), h('span', {}, T('Entfernen'))));
      const g = p ? grid(p.tl, null, (i, id) => { sel.has(id) ? sel.delete(id) : sel.add(id); renderAlbum(); }) : null;
      if (g) [...g.querySelectorAll('.tile')].forEach((t, i) => t.classList.toggle('sel', sel.has(p.tl.ids[i])));
      const st = box.scrollTop;
      box.replaceChildren(...[bar, g].filter(Boolean));
      box.scrollTop = st;
      return;
    }
    // lange drücken (Handy) bzw. Rechtsklick: Auswahl mit diesem Foto beginnen
    const startSel = (e, id) => { if (received) return; if (App.mobile) { open.sel = new Set([id]); Util.buzz(15); renderAlbum(); } else removeMenu(e, id); };
    const head = h('div', { class: 'phead' },
      h('button', { class: 'back', onclick: closeAlbum, title: T('Zurück') }, '‹'),
      h('div', { class: 'pname' },
        h('input', { type: 'text', value: manual || a.place_src === 'manual' ? a.title : '', placeholder: title(a), disabled: received,
          title: received ? T('Umbenennen kann nur, wer das Album geteilt hat') : manual ? '' : T('Name des Albums – leer lassen für den erkannten Ort'),
          onchange: e => set({ name: e.target.value }) }),
        h('div', { class: 'hint' }, received ? T('von {0}', a.from) + ' · ' + T('Umbenennen kann nur, wer das Album geteilt hat') + ' · ' : a.shared ? T('geteilt mit {0} Gerät(en)', a.shared) + ' · ' : '',
          range(a), ' · ', T('{0} Fotos', a.count), a.days > 1 ? ' · ' + T('{0} Tage', a.days) : '',
          a.max_km != null ? ' · ' + T('bis {0} km von zu Hause', Math.round(a.max_km)) : '',
          null)),
      h('div', { class: 'grow' }),
      h('div', { class: 'pbtns' }, !received && p?.tl.ids.length ? h('button', { onclick: () => { open.sel = new Set(); renderAlbum(); } }, T('Auswählen')) : null,
      manual ? h('button', { class: 'alb-share', onclick: e => shareMenu(e.currentTarget, a, p?.tl.ids || []) }, T('Teilen …')) : null,
      p?.tl.ids.length ? h('button', { title: T('Fotos dieses Albums als Kopien in einen Ordner (auf Wunsch verkleinert)'), onclick: () => Tools.exportIds(p.tl.ids, T('Album „{0}“', title(a))) }, T('Exportieren …')) : null,
      received ? h('button', { onclick: async () => {
        if (!await Ask.confirm(T('Album „{0}“ bei dir entfernen? {1} behält es; die Fotos, die schon hier sind, bleiben.', a.title, a.from), { ok: T('Entfernen'), danger: true })) return;
        await Api.invoke('album_delete', { id: a.id }).catch(e => Ask.alert(T(String(e))));
        open = null; reload();
      } }, T('Album bei mir entfernen'))
      : manual ? h('button', { onclick: async () => {
        if (!await Ask.confirm(a.shared ? T('Album „{0}“ löschen? Es verschwindet auch bei den Geräten, mit denen es geteilt ist. Die Fotos selbst bleiben erhalten.', a.title)
          : T('Album „{0}“ löschen? Die Fotos selbst bleiben erhalten.', a.title), { ok: T('Löschen'), danger: true })) return;
        await Api.invoke('album_delete', { id: a.id }).catch(e => Ask.alert(String(e)));
        open = null; reload();
      } }, T('Album löschen')) : [
        h('select', { title: T('Art des Albums'), onchange: e => set({ kind: e.target.value }) }, kinds),
        h('button', { class: a.ok ? 'on-ok' : '', title: T('Album als geprüft markieren'), onclick: () => set({ ok: !a.ok }) }, a.ok ? [Util.icon('i-check'), T('Geprüft')] : T('Als geprüft markieren'))]));
    const why = a.reason ? h('div', { class: 'hint alb-why' }, T('Erkannt als {0}: {1}', kindLabel(kindOf(a.auto_kind)), reasonText(a.reason))) : null;
    const exclude = async (id, back) => { await Api.invoke('album_exclude', { id: a.id, ids: [id], back }).catch(err => Ask.alert(String(err))); changed(); };
    const removeMenu = (e, id) => popup(e.clientX, e.clientY, [[T('Aus dem Album entfernen'), () => exclude(id, false)]]);
    const backMenu = (e, id) => popup(e.clientX, e.clientY, [[T('Zurückholen'), () => exclude(id, true)]]);
    const st = box.scrollTop;
    box.replaceChildren(...[head, why,
      p ? grid(p.tl, received ? null : startSel, null, null) : h('div', { class: 'hint pad loading' }, T('Lade …')),
      p?.excluded.ids.length ? [h('h3', {}, T('Entfernt ({0})', p.excluded.ids.length)), grid(p.excluded, backMenu, null, { ic: 'i-undo', name: T('Zurückholen'), fn: id => exclude(id, true) })] : null,
      h('div', { class: 'hint alb-tip' }, received ? T('Geteiltes Album: Du kannst Fotos hinzufügen (Bildansicht → Info → „Zu Album hinzufügen“). Entfernen und löschen kann nur {0}.', a.from)
        : manual ? T('Fotos hinzufügen: in der Bildansicht unter Info → „Zu Album hinzufügen“ oder in „Fotos“ über die Auswahl.') : T('Fotos aus dem Album nehmen: „Auswählen“ (oder lange drücken); unter „Entfernt“ holst du sie zurück.')),
    ].flat().filter(Boolean));
    box.scrollTop = open.keep ? st : 0;
  }

  // ---------- Bildansicht: Foto zu einem eigenen Album ----------
  // assetId: ein Foto (Haken = schon drin, Klick nimmt es wieder heraus) oder eine Liste (nur hinzufuegen)
  async function addMenu(x, y, assetId, onDone) {
    if (!data) data = await Api.invoke('albums_list').catch(() => null);
    const own = (data?.albums || []).filter(a => a.kind === 'manual');
    const ids = Array.isArray(assetId) ? assetId : [assetId];
    const one = ids.length === 1;
    const inAlb = new Set(one ? await Api.invoke('asset_albums', { id: ids[0] }).catch(() => []) : []);
    const items = own.map(a => [(inAlb.has(a.id) ? '✓ ' : '') + (a.title || T('Ohne Titel')) + (a.from ? ' · ' + T('von {0}', a.from) : ''), async () => {
      // geteiltes Album von jemand anderem: nur hinzufügen (entfernen kann nur der Ersteller)
      if (inAlb.has(a.id) && a.from) return Ask.alert(T('Aus einem geteilten Album kann nur {0} Fotos entfernen.', a.from));
      try {
        if (inAlb.has(a.id)) await Api.invoke('album_exclude', { id: a.id, ids, back: false });
        else await Api.invoke('album_add', { id: a.id, ids });
      } catch (e) { return Ask.alert(T(String(e))); }
      onDone?.(a.title);
    }]);
    items.push(['+ ' + T('Neues Album …'), async () => {
      const n = ((await Ask.prompt(T('Name des Albums:'))) || '').trim();
      if (!n) return;
      await Api.invoke('album_create', { title: n, ids }).catch(e => Ask.alert(String(e)));
      onDone?.(n);
    }]);
    popup(x, y, items);
  }

  function init() {
    box = document.getElementById('albBox');
    document.getElementById('albNew').onclick = async () => {
      const n = ((await Ask.prompt(T('Name des Albums:'))) || '').trim();
      if (!n) return;
      const id = await Api.invoke('album_create', { title: n, ids: [] }).catch(e => { Ask.alert(String(e)); return null; });
      await reload();
      if (id) openAlbum(id);
    };
    // ⋯: Wie Alben entstehen (die Regeln standen frueher in den Einstellungen; gleiche Schluessel)
    document.getElementById('albMore').onclick = rules;
    document.addEventListener('keydown', e => {
      if (App.view === 'albums' && e.key === 'Escape' && open && document.getElementById('viewer').hidden && !document.querySelector('.ask-back')) closeAlbum();
    });
  }
  // Regeln als Fenster; danach neu rechnen lassen
  async function rules() {
    await Ask.alert(h('div', { class: 'alb-rules' }, h('h2', {}, T('Wie Alben entstehen')), ...SettingsView.albumRules().flat().filter(Boolean)), { kind: 'wide', ok: T('Fertig') });
    reload();
  }
  // offenes Album beim Zurückkehren neu holen: anderswo hinzugefügte Fotos fehlten sonst („0 Fotos“ trotz 3)
  const show = async () => { if (data) render(); await reload(); if (open && App.view === 'albums') openAlbum(open.id); };
  // 1.2.6 A3: versteckt bleibt der alte Stand stehen – show() zeichnet ihn sofort und tauscht nach reload
  const changedLib = () => { if (App.view === 'albums') changed(); };
  // nur zum Testen (UNFORGET_VIEW=albums:open): neuestes Album oeffnen
  const openFirst = async () => { if (!data) await reload(); const a = data?.albums.filter(x => x.kind !== 'none').sort((x, y) => y.start - x.start)[0]; if (a) openAlbum(a.id); };
  return { init, show, changed: changedLib, render, addMenu, openFirst, back, albumsOf: id => Api.invoke('asset_albums', { id }) };
})();
