// Karte: alle Fotos mit Standort als Vorschaubilder mit Anzahl (nach Bildschirmraster zusammengefasst, wie in einer
// Galerie-App). Rechts die Fotos im aktuellen Ausschnitt – hineinzoomen = nach Ort filtern.
// Kartenkacheln kommen aus dem Internet und sind nur an, wenn „Kartenhintergrund laden“ (🌐) eingeschaltet ist.
const MapView = (() => {
  const { h, pref } = Util;
  const CELL = 60;      // Rastergroesse in Pixeln
  const MERGE = 58;     // naeher beisammen ueberdecken sich die Bilder (52 px)
  const LIST_MAX = 400; // so viele Kacheln rechts, der Rest per Bildansicht
  let map = null, tiles = null, tilesKey = null, pins = null, geo = null, inView = [], sec = null, loading = null;

  // Kartenquellen (A8: nur freie Quellen; Esri entfernt – dessen Basiskarten gibt es nur mit ArcGIS-Konto/Schlüssel).
  // Ein gemerktes 'street'/'sat' fällt über source() auf OpenStreetMap zurück.
  const SOURCES = {
    osm: { label: 'OpenStreetMap', url: 'https://tile.openstreetmap.org/{z}/{x}/{y}.png', max: 19, attr: () => '&copy; ' + T('OpenStreetMap-Mitwirkende') },
    topo: { label: 'Gelände (OpenTopoMap)', url: 'https://{s}.tile.opentopomap.org/{z}/{x}/{y}.png', max: 17, attr: () => '&copy; ' + T('OpenStreetMap-Mitwirkende') + ', SRTM | &copy; OpenTopoMap (CC-BY-SA)' },
  };

  // Lädt die Quelle wirklich? OpenStreetMap liefert bei einer Sperre (z. B. ohne Referer) „200“ mit einem Hinweisbild
  // statt der Karte – erkennbar an „Cache-Control: no-cache“ ohne „Expires“ (beide Kopfzeilen darf die Seite lesen).
  // Eine Probe je Quelle und Sitzung; echte Fehler (403, kein Netz) zählt danach der Layer selbst.
  const probes = {};
  function probe(key) {
    if (probes[key]) return probes[key];
    const s = SOURCES[key];
    const u = s.url.replace('{s}', 'a').replace(/\{[zxy]\}/g, '0');
    return probes[key] = fetch(u).then(r => r.ok && !(/no-cache/.test(r.headers.get('cache-control') || '') && !r.headers.get('expires')))
      .catch(() => false)
      // nicht ladbar: eine Minute merken (nicht bei jedem Foto neu fragen), dann wieder versuchen
      .then(ok => { if (!ok) { Api.log('karte', `Kartenbilder ${key} laden nicht`); setTimeout(() => delete probes[key], 60000); } return ok; });
  }
  /// Kachel-Layer erst nach bestandener Probe; onFail(), wenn die Quelle nicht lädt (dann keine Fehlerkacheln zeigen)
  function tileLayer(key, onReady, onFail) {
    const s = SOURCES[key] || SOURCES.osm;
    probe(SOURCES[key] ? key : 'osm').then(ok => {
      if (!ok) return onFail();
      const layer = L.tileLayer(s.url, { maxZoom: 19, maxNativeZoom: s.max, attribution: s.attr() });
      let good = 0, bad = 0;
      layer.on('tileload', () => good++);
      layer.on('tileerror', () => { if (++bad >= 4 && good === 0) { layer.remove(); onFail(); } });
      onReady(layer);
    });
  }
  const source = () => { const k = pref.get('mapSrc', 'osm'); return SOURCES[k] ? k : 'osm'; };

  // ---------- Zonen: Zuhause, Alltagsort (kein Ausflug), Dienstort, benannter Ort ----------
  const ZONE_TYPES = { home: ['Zuhause', '#ae3ec9'], ignore: ['Alltagsort (kein Ausflug)', '#868e96'], work: ['Dienstort', '#1971c2'], named: ['Benannter Ort', '#f08c00'] };
  let zoneLayer = null, zoneData = null, addMode = false;

  async function loadZones() {
    zoneData = await Api.invoke('map_zones').catch(e => { Api.log('map_zones', String(e)); return null; });
    drawZones();
  }
  function drawZones() {
    if (!zoneLayer) return;
    zoneLayer.clearLayers();
    const on = pref.get('mapZones', false);
    sec.querySelector('#mapAddZone').hidden = !on;
    if (!on || !zoneData) return;
    // automatisch erkannt (gestrichelt): Wohnort und Alltagsorte – lassen sich als Zone uebernehmen
    for (const hm of zoneData.homes.filter(x => x.auto)) {
      L.circle([hm.lat, hm.lon], { radius: hm.r * 1000, color: ZONE_TYPES.home[1], weight: 2, fill: false, dashArray: '6 4' })
        .bindPopup(() => autoPopup(T('Wohnort (automatisch, {0} Tage)', hm.days), { type: 'home', lat: hm.lat, lon: hm.lon, r: hm.r, name: T('Zuhause') }))
        .addTo(zoneLayer);
    }
    for (const d of zoneData.auto_daily) {
      L.circle([d.lat, d.lon], { radius: d.r * 1000, color: ZONE_TYPES.ignore[1], weight: 2, fillOpacity: 0.08, dashArray: '4 4' })
        .bindPopup(() => autoPopup(`${T('Alltagsort (automatisch)')} · ${T('{0} Tage', d.days)}`, { type: 'ignore', lat: d.lat, lon: d.lon, r: d.r, name: T('Alltagsort') }))
        .addTo(zoneLayer);
    }
    for (const z of zoneData.zones) {
      const [label, color] = ZONE_TYPES[z.type] || ZONE_TYPES.named;
      const circle = L.circle([z.lat, z.lon], { radius: z.r * 1000, color, weight: 2, fillOpacity: 0.12 })
        .bindTooltip(`${Util.escapeHtml(z.name || T(label))} (${T(label)})`).addTo(zoneLayer);
      circle.on('click', () => editZone(z, circle.getLatLng()));
      const handle = L.marker([z.lat, z.lon], { draggable: true, zIndexOffset: 1000,
        icon: L.divIcon({ className: 'zone-handle', html: `<span style="background:${color}"></span>`, iconSize: [16, 16] }) }).addTo(zoneLayer);
      handle.on('drag', e => circle.setLatLng(e.target.getLatLng()));
      handle.on('dragend', e => { const p = e.target.getLatLng(); saveZone({ ...z, lat: p.lat, lon: p.lng }); });
      handle.on('click', () => editZone(z, handle.getLatLng()));
    }
  }
  function autoPopup(text, preset) {
    return h('div', { class: 'zone-pop' }, h('b', {}, text),
      h('button', { onclick: () => { map.closePopup(); newZone(preset); } }, T('Als Zone übernehmen')));
  }
  async function saveZone(z) {
    await Api.invoke('zone_set', { zone: { id: z.id, type: z.type, name: z.name || null, lat: z.lat, lon: z.lon, r: +z.r || 1 } }).catch(e => Ask.alert(String(e)));
    await loadZones();
    Albums.changed();
  }
  function newZone(p) {
    const z = { id: 'z' + Date.now().toString(36), type: 'named', name: '', r: 1, ...p };
    saveZone(z).then(() => editZone(z, L.latLng(z.lat, z.lon)));
  }
  function editZone(z, at) {
    const name = h('input', { type: 'text', value: z.name || '', placeholder: T('Name') });
    const type = h('select', {}, Object.entries(ZONE_TYPES).map(([k, [l]]) => h('option', { value: k, selected: z.type === k }, T(l))));
    const r = h('input', { type: 'number', min: 0.1, step: 0.1, value: z.r });
    const box = h('div', { class: 'zone-pop' },
      h('label', {}, T('Art'), type), h('label', {}, T('Name'), name), h('label', {}, T('Radius (km)'), r),
      h('div', { class: 'row' },
        h('button', { class: 'primary', onclick: () => { map.closePopup(); saveZone({ ...z, type: type.value, name: name.value.trim(), r: Math.max(0.1, +r.value || 1) }); } }, T('Speichern')),
        h('button', { onclick: async () => {
          map.closePopup();
          await Api.invoke('zone_delete', { id: z.id }).catch(e => Ask.alert(String(e)));
          await loadZones();
          Albums.changed();
        } }, T('Löschen'))),
      h('div', { class: 'hint' }, T('Punkt in der Mitte ziehen = verschieben.')));
    L.popup({ minWidth: 220 }).setLatLng(at).setContent(box).openOn(map);
  }
  function setAddMode(on) {
    addMode = on;
    map.getContainer().classList.toggle('add-mode', on);
    sec.querySelector('#mapAddZone').classList.toggle('on', on);
  }

  function init() {
    sec = document.getElementById('v-map');
    map = L.map(sec.querySelector('#mapEl'), { worldCopyJump: true, minZoom: 2, zoomControl: true });
    // Quellenangabe nur für geladene Kartenbilder (kein „Leaflet“-Vorsatz)
    map.attributionControl.setPrefix(false);
    zoneLayer = L.layerGroup().addTo(map);
    map.on('click', e => { if (addMode) { setAddMode(false); newZone({ lat: e.latlng.lat, lon: e.latlng.lng }); } });
    sec.querySelector('#mapMore').onclick = e => moreMenu(e.currentTarget);
    sec.querySelector('#mapZones').onclick = () => { const on = !pref.get('mapZones', false); pref.set('mapZones', on); setAddMode(false); drawZones(); if (!zoneData) loadZones(); zonesBtn(); };
    zonesBtn();
    sec.querySelector('#mapAddZone').onclick = () => setAddMode(!addMode);
    const v = pref.get('mapView', null);
    if (v) map.setView([v.lat, v.lon], v.z); else map.setView([47.5, 13], 5);
    pins = L.layerGroup().addTo(map);
    map.on('moveend', () => {
      const c = map.getCenter();
      pref.set('mapView', { lat: c.lat, lon: c.lng, z: map.getZoom() });
      draw();
    });
    sec.querySelector('#mapFit').onclick = fitAll;
    // Handy: Kopf kompakt (I) – Zonen, Zone setzen, Alle zeigen und Hintergrund im ⋯
    if (App.mobile) {
      const b = sec.querySelector('#mapMore');
      b.replaceChildren(Util.icon('i-more'));
      b.classList.add('ibtn');
      b.setAttribute('aria-label', T('Weitere Aktionen'));
      b.title = T('Weitere Aktionen');
    }
  }

  const zonesBtn = () => { const b = sec.querySelector('#mapZones'), on = pref.get('mapZones', false); b.classList.toggle('on', on); b.setAttribute('aria-pressed', String(on)); };
  // Kartenhintergrund: aus dem Internet laden (an/aus) und welche Karte
  function moreMenu(anchor) {
    const on = !!App.settings.tiles, cur = pref.get('mapSrc', 'osm');
    const zones = pref.get('mapZones', false);
    Util.menu(anchor, [
      ...(App.mobile ? [
        { ic: 'i-expand', label: T('Alle zeigen'), fn: fitAll },
        { ic: zones ? 'i-check' : null, label: T('Zonen zeigen'), sub: T('Zuhause, Alltagsort, Dienstort, benannter Ort'), fn: () => sec.querySelector('#mapZones').click() },
        zones ? { ic: 'i-plus', label: T('Zone setzen'), sub: T('Danach auf die Karte tippen'), fn: () => setAddMode(true) } : null,
        null] : []),
      { ic: on ? 'i-check' : null, label: T('Kartenhintergrund aus dem Internet laden'), sub: on ? '' : T('aus: eingebaute Grobkarte'), fn: () => setTilesOn(!on) },
      ...(on ? [null, ...Object.entries(SOURCES).map(([k, s]) => ({ ic: k === cur ? 'i-check' : null, label: T(s.label), fn: () => { pref.set('mapSrc', k); setTiles(); } }))] : []),
    ]);
  }

  // Eingebaute Grobkarte (Land, Grenzen, große Seen; Natural Earth, gemeinfrei): damit die Karte ohne Internet nie
  // leer ist. Wird ausgeblendet, sobald Kartenbilder geladen sind.
  let coarse = null, coarseLoading = false;
  async function setCoarse(on) {
    if (!on) { coarse?.remove(); return; }
    if (!coarse && !coarseLoading) {
      coarseLoading = true;
      try {
        const g = await (await fetch('vendor/grobkarte.json')).json();
        const ll = r => r.map(([x, y]) => [y, x]);
        const css = getComputedStyle(document.documentElement);
        const land = css.getPropertyValue('--btn').trim() || '#ddd', line = css.getPropertyValue('--inputb').trim() || '#999', water = css.getPropertyValue('--bg').trim() || '#fff';
        const pane = map.createPane('grob');
        pane.style.zIndex = 150;
        pane.style.pointerEvents = 'none';
        // die Welt dreimal nebeneinander (Leaflet wiederholt Vektoren nicht von selbst)
        const shift = (r, d) => r.map(([la, lo]) => [la, lo + d]);
        const layers = [];
        for (const d of [-360, 0, 360]) {
          layers.push(L.polygon(g.land.map(r => shift(ll(r), d)), { pane: 'grob', stroke: true, color: line, weight: 0.6, fillColor: land, fillOpacity: 1, interactive: false }));
          layers.push(L.polyline(g.grenzen.map(r => shift(ll(r), d)), { pane: 'grob', color: line, weight: 0.6, opacity: 0.8, interactive: false }));
          layers.push(L.polygon(g.seen.map(r => shift(ll(r), d)), { pane: 'grob', stroke: false, fillColor: water, fillOpacity: 1, interactive: false }));
        }
        coarse = L.layerGroup(layers);
      } catch (e) { Api.log('karte', 'Grobkarte: ' + e); }
      coarseLoading = false;
    }
    if (coarse && !tilesShown()) coarse.addTo(map);
  }
  // Kartenbilder sichtbar? (aus, noch in der Probe oder nicht ladbar -> Grobkarte)
  let tilesFailed = false;
  const tilesShown = () => !!App.settings.tiles && !!tiles && !tilesFailed;
  // Farben der Grobkarte folgen hell/dunkel
  Theme.onChange(() => { if (coarse) { coarse.remove(); coarse = null; if (map && !tilesShown()) setCoarse(true); } });
  // von außen (Bildansicht → „Auf der Karte zeigen“)
  const goTo = (lat, lon) => { if (map) map.setView([lat, lon], Math.max(map.getZoom(), 13)); };

  async function setTilesOn(v) {
    App.settings.tiles = v;
    await Api.invoke('settings_set', { key: 'tiles', value: v }).catch(e => Ask.alert(String(e)));
    setTiles();
  }

  // Kacheln nur mit Einstellung „Kartenhintergrund laden“; sonst einmal die Frage auf der Karte
  let tilesAsk = 0;
  function setTiles() {
    const on = !!App.settings.tiles;
    const key = source();
    if (tiles && (!on || tilesKey !== key)) { tiles.remove(); tiles = null; }
    if (on && !tiles && tilesKey !== key + ':wait') {
      tilesFailed = false;
      tilesKey = key + ':wait';
      const my = ++tilesAsk;
      tileLayer(key, layer => {
        if (my !== tilesAsk || !App.settings.tiles) return;
        tiles = layer.addTo(map); tilesKey = key; tilesFailed = false;
        setCoarse(false); hintBar();
      }, () => {
        if (my !== tilesAsk) return;
        tiles?.remove(); tiles = null; tilesKey = key; tilesFailed = true;
        setCoarse(true); hintBar();
      });
    }
    if (!on) { tilesAsk++; tilesKey = null; tilesFailed = false; }
    map.getContainer().classList.toggle('no-tiles', !tilesShown());
    setCoarse(!tilesShown());
    hintBar();
  }
  // Hinweisleiste unten auf der Karte: einmal fragen; danach über „…“ bzw. Einstellungen → Datenschutz & Online.
  // Laden die Kartenbilder nicht: kurz sagen, Grobkarte bleibt, andere Karte wählbar.
  function hintBar() {
    const on = !!App.settings.tiles;
    map.getContainer().classList.toggle('no-tiles', !tilesShown());
    const hint = sec.querySelector('#mapHint');
    const ask = !on && !pref.get('mapTilesNo', false);
    hint.hidden = !ask && !(on && tilesFailed);
    if (on && tilesFailed) hint.replaceChildren(Util.note('i-globe', T('Kartenbilder von {0} laden gerade nicht – eingebaute Grobkarte.', T((SOURCES[source()] || SOURCES.osm).label)), [
      h('button', { class: 'txt', onclick: e => moreMenu(e.currentTarget) }, T('Andere Karte')),
      h('button', { class: 'txt', onclick: () => { delete probes[source()]; tilesKey = null; setTiles(); } }, T('Nochmal'))], 'plain'));
    else if (ask) hint.replaceChildren(Util.note('i-globe', T('Eingebaute Grobkarte. Straßen und Orte kommen mit dem Kartenhintergrund aus dem Internet.'), [
      h('button', { class: 'txt', onclick: () => setTilesOn(true) }, T('Laden')),
      h('button', { class: 'txt', onclick: () => { pref.set('mapTilesNo', true); setTiles(); } }, T('Nein'))], 'plain'));
  }

  async function load() {
    const my = loading = Api.invoke('geo');
    let g;
    try { g = await my; } catch (e) { Api.log('geo', String(e)); return; }
    if (my !== loading) return;
    const first = !geo && !pref.get('mapView', null);
    geo = g;
    if (first && geo.ids.length) fitAll(); else draw();
  }

  function fitAll() {
    if (!geo?.ids.length) return;
    const b = L.latLngBounds(geo.ids.map((_, i) => [geo.lat[i], geo.lon[i]]));
    map.fitBounds(b, { padding: [30, 30], maxZoom: 15 });
  }

  // Fotos im Ausschnitt nach Bildschirmraster zusammenfassen; jedes Feld zeigt das neueste Foto
  function draw() {
    if (!geo || !map) return;
    pins.clearLayers();
    const view = map.getBounds(), pad = view.pad(0.15);
    const cells = new Map();
    inView = [];
    for (let i = 0; i < geo.ids.length; i++) {
      const ll = L.latLng(geo.lat[i], geo.lon[i]);
      if (!pad.contains(ll)) continue;
      if (view.contains(ll)) inView.push(i);
      const p = map.latLngToContainerPoint(ll);
      const k = Math.floor(p.x / CELL) + ',' + Math.floor(p.y / CELL);
      let c = cells.get(k);
      if (!c) cells.set(k, c = { idx: [], lat: 0, lon: 0, x: 0, y: 0 });
      c.idx.push(i);  // Daten sind neueste zuerst -> idx[0] = neuestes Foto
      c.lat += geo.lat[i];
      c.lon += geo.lon[i];
      c.x += p.x;
      c.y += p.y;
    }
    // Felder, deren Bilder sich ueberdecken wuerden, zusammenlegen (die groessten behalten ihren Platz)
    const keep = [];
    for (const c of [...cells.values()].sort((a, b) => b.idx.length - a.idx.length)) {
      const x = c.x / c.idx.length, y = c.y / c.idx.length;
      const near = keep.find(k => Math.abs(k.px - x) < MERGE && Math.abs(k.py - y) < MERGE);
      if (near) {
        near.idx.push(...c.idx);
        near.lat += c.lat; near.lon += c.lon;
      } else keep.push({ ...c, px: x, py: y });
    }
    for (const c of keep) {
      c.idx.sort((a, b) => a - b);  // wieder neueste zuerst
      const n = c.idx.length;
      const icon = L.divIcon({ className: 'geo-pin', iconSize: [52, 52], iconAnchor: [26, 26],
        html: `<img data-src="${Api.thumb(geo.ids[c.idx[0]])}" draggable="false">` + (n > 1 ? `<b>${n >= 9950 ? Math.round(n / 1000) + 'k' : n > 999 ? (n / 1000).toFixed(1).replace(/\.0$/, '') + 'k' : n}</b>` : '') });
      L.marker([c.lat / n, c.lon / n], { icon, title: T('{0} Fotos', n) }).on('click', () => openCell(c)).addTo(pins);
    }
    renderList();
  }

  // Klick auf ein Feld: hineinzoomen, bis die Fotos auseinandergehen; liegen sie am selben Ort: ansehen
  function openCell(c) {
    const b = L.latLngBounds(c.idx.map(i => [geo.lat[i], geo.lon[i]]));
    const same = b.getNorthEast().distanceTo(b.getSouthWest()) < 30;
    if (c.idx.length > 1 && !same && map.getZoom() < map.getMaxZoom()) map.fitBounds(b, { padding: [60, 60], maxZoom: map.getMaxZoom() });
    else openViewer(c.idx, 0);
  }

  // Ausschnitt der Daten im Format der Zeitleiste fuer die Bildansicht
  function openViewer(idx, at) {
    Viewer.open({ ids: idx.map(i => geo.ids[i]), t: idx.map(i => geo.t[i]), day: idx.map(i => geo.day[i]), video: idx.map(i => geo.video[i]) }, at);
  }

  let listT = 0;
  function renderList() {
    clearTimeout(listT);
    listT = setTimeout(() => {
      const list = sec.querySelector('#mapList');
      const n = inView.length;
      sec.querySelector('#mapCount').textContent = geo.ids.length
        ? T('{0} von {1} Fotos mit Standort im Ausschnitt', n.toLocaleString(Util.locale()), geo.ids.length.toLocaleString(Util.locale())) : '';
      if (!geo.ids.length) { list.replaceChildren(h('div', { class: 'hint pad' }, T('Noch keine Fotos mit Standort.'))); return; }
      const show = inView.slice(0, LIST_MAX);
      let y = null;
      const out = [];
      show.forEach((i, j) => {
        const yr = String(geo.day[i]).slice(0, 4);
        if (yr !== y) { y = yr; out.push(h('div', { class: 'pg-year' }, yr)); }
        out.push(h('div', { class: 'tile pg', onclick: () => openViewer(inView, j), title: Util.fmtDate(new Date(geo.t[i])) },
          h('img', { 'data-src': Api.thumb(geo.ids[i]), draggable: 'false', onerror: e => e.target.parentNode.classList.add('broken') }),
          geo.video[i] ? h('span', { class: 'vid' }, Util.icon('i-play')) : null));
      });
      if (n > LIST_MAX) out.push(h('button', { class: 'more', onclick: () => openViewer(inView, LIST_MAX) }, T('… und {0} weitere ansehen', (n - LIST_MAX).toLocaleString(Util.locale()))));
      if (!n) out.push(h('div', { class: 'hint pad' }, T('Keine Fotos in diesem Ausschnitt.')));
      list.replaceChildren(h('div', { class: 'pgrid' }, out));
      list.scrollTop = 0;
    }, 120);
  }

  function show() {
    if (!map) init();
    setTiles();
    setTimeout(() => { map.invalidateSize(); draw(); }, 0);
    if (!geo) load();
    loadZones();
  }
  // Bibliothek hat sich geaendert: neu laden, wenn sichtbar
  const changed = () => { if (App.view === 'map') { load(); loadZones(); } else { geo = null; zoneData = null; } };

  return { show, changed, goTo, ZONE_TYPES, tileLayer, source, relabel: () => { if (sec && App.view === 'map') { setTiles(); renderList(); drawZones(); } } };
})();
