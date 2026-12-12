// Bearbeiten-Bildschirm (wie Galerie-Apps am Handy): Bild oben in voller Breite, Werkzeuge fest darunter, oben Abbrechen
// und Speichern. Zuschneiden und Drehen in einem Werkzeug: 90° drehen, spiegeln, geraderichten (±45°), Seitenverhaeltnis,
// Zuruecksetzen. Erst „Speichern“ aendert die Datei (uf_core::edit::apply_edit) – neue Datei oder Original ersetzen.
// Reihenfolge wie in Rust: rot (Vierteldrehungen im Uhrzeigersinn) → flip (waagrecht) → angle → rect (0..1 im Ergebnis).
const Editor = (() => {
  const { h } = Util;
  const PAD = 26;          // Rand um das Bild, damit die Anfasser ganz greifbar sind
  const MIN = 0.04;        // kleinster Ausschnitt (Anteil)
  let st = null;           // { id, name, img, rot, flip, angle, r, aspect, el, canvas, box, view }

  const full = () => ({ x: 0, y: 0, w: 1, h: 1 });
  const active = () => !!st;
  // Groesse des Bildes nach dem Drehen (in Bildpunkten des geladenen Bildes)
  const dims = () => st.rot % 2 ? [st.img.naturalHeight, st.img.naturalWidth] : [st.img.naturalWidth, st.img.naturalHeight];
  // Vergroesserung beim Geraderichten, damit keine leeren Ecken entstehen (wie edit.rs: straighten)
  function zoomK() {
    const [w, hh] = dims();
    const a = Math.abs(st.angle) * Math.PI / 180, c = Math.cos(a), s = Math.sin(a);
    return Math.max(c + s * hh / w, c + s * w / hh);
  }
  const dirty = () => st && (st.rot % 4 || st.flip || Math.abs(st.angle) >= 0.01 || st.r.x > 0.001 || st.r.y > 0.001 || st.r.w < 0.999 || st.r.h < 0.999);

  // Seitenverhaeltnisse; bei Hochformat umgedreht (3:4 statt 4:3)
  const ASPECTS = [['free', T('Frei'), 0], ['orig', T('Original'), -1], ['1', '1:1', 1], ['4:3', '4:3', 4 / 3], ['16:9', '16:9', 16 / 9], ['3:2', '3:2', 3 / 2]];
  function aspectVal(key) {
    const [w, hh] = dims();
    const a = ASPECTS.find(x => x[0] === key)?.[2] || 0;
    if (a === -1) return w / hh;
    if (!a) return 0;
    return hh > w ? 1 / a : a;
  }
  const aspectLabel = ([key, label, a]) => {
    if (a <= 1) return label;
    const [w, hh] = dims();
    return hh > w ? label.split(':').reverse().join(':') : label;
  };

  async function open(id, opts = {}) {
    if (st) return;
    const d = await Api.invoke('asset_detail', { id, exif: false }).catch(() => null);
    const img = new Image();
    img.src = Api.view(id);
    try { await img.decode(); } catch { return Ask.alert(T('Das Bild lässt sich nicht laden.')); }
    st = { id, name: d?.name || '', motion: d?.motion || null, img, rot: 0, flip: false, angle: 0, r: full(), aspect: 'free' };
    build();
    if (opts.rotate) turn(opts.rotate > 0);
    else layout();
  }

  function build() {
    const canvas = h('canvas', { class: 'ed-canvas' });
    const handles = ['nw', 'n', 'ne', 'e', 'se', 's', 'sw', 'w'].map(k => h('span', { class: 'ed-h ' + k, onpointerdown: e => drag(e, k) }, h('i')));
    const box = h('div', { class: 'ed-box', onpointerdown: e => drag(e, 'move') }, h('div', { class: 'ed-grid' }), handles);
    const view = h('div', { class: 'ed-view' }, canvas, box);
    const slider = h('input', { type: 'range', min: -45, max: 45, step: 0.5, value: 0, class: 'ed-slider', 'aria-label': T('Geraderichten'),
      oninput: e => { st.angle = +e.target.value; box.classList.add('fine'); layout(); },
      onchange: () => box.classList.remove('fine'),
      ondblclick: () => { st.angle = 0; layout(); } });
    const deg = h('span', { class: 'ed-deg' });
    const chips = h('div', { class: 'ed-chips' });
    const el = h('div', { id: 'editor', class: 'ed' },
      h('div', { class: 'ed-top' },
        h('button', { class: 'ed-cancel', onclick: cancel }, T('Abbrechen')),
        h('span', { class: 'ed-title' }, T('Bearbeiten')),
        h('button', { class: 'primary ed-save', onclick: save }, T('Speichern'))),
      view,
      h('div', { class: 'ed-tools' },
        h('div', { class: 'ed-row ed-straight' }, h('span', { class: 'ed-lbl' }, T('Geraderichten')), slider, deg),
        chips,
        h('div', { class: 'ed-row ed-acts' },
          h('button', { onclick: () => turn(false), title: T('90° nach links drehen (Umschalt+R)') }, h('span', { html: '<svg class="ic"><use href="#i-rotl"/></svg>' }), h('span', {}, T('Drehen'))),
          h('button', { onclick: mirror, title: T('Waagrecht spiegeln') }, h('span', { html: '<svg class="ic"><use href="#i-flip"/></svg>' }), h('span', {}, T('Spiegeln'))),
          h('button', { onclick: reset, title: T('Alle Änderungen zurücksetzen') }, h('span', { html: '<svg class="ic"><use href="#i-reset"/></svg>' }), h('span', {}, T('Zurücksetzen'))))));
    document.body.append(el);
    Object.assign(st, { el, canvas, box, view, slider, deg, chips });
    addEventListener('resize', layout);
    document.addEventListener('keydown', key, true);
  }

  function renderChips() {
    st.chips.replaceChildren(...ASPECTS.map(a => h('button', { class: 'chip' + (st.aspect === a[0] ? ' on' : ''),
      onclick: () => { st.aspect = a[0]; st.r = full(); fitAspect(); renderChips(); draw(); } }, aspectLabel(a))));
  }

  // Bild in die freie Flaeche einpassen und mit Drehung/Spiegelung/Geraderichten zeichnen
  function layout() {
    if (!st) return;
    const vr = st.view.getBoundingClientRect();
    const [w, hh] = dims();
    const s = Math.min((vr.width - 2 * PAD) / w, (vr.height - 2 * PAD) / hh);
    const cw = Math.max(1, w * s), ch = Math.max(1, hh * s);
    st.area = { x: (vr.width - cw) / 2, y: (vr.height - ch) / 2, w: cw, h: ch };
    const dpr = Math.min(devicePixelRatio || 1, 2.5), c = st.canvas;
    c.width = Math.round(cw * dpr); c.height = Math.round(ch * dpr);
    Object.assign(c.style, { left: st.area.x + 'px', top: st.area.y + 'px', width: cw + 'px', height: ch + 'px' });
    const x = c.getContext('2d');
    x.setTransform(1, 0, 0, 1, 0, 0);
    x.clearRect(0, 0, c.width, c.height);
    x.translate(c.width / 2, c.height / 2);
    x.rotate(st.angle * Math.PI / 180);
    const k = zoomK();
    x.scale(k, k);
    if (st.flip) x.scale(-1, 1);
    x.rotate(st.rot * Math.PI / 2);
    const iw = st.img.naturalWidth * s * dpr, ih = st.img.naturalHeight * s * dpr;
    x.imageSmoothingQuality = 'high';
    x.drawImage(st.img, -iw / 2, -ih / 2, iw, ih);
    st.deg.textContent = (st.angle > 0 ? '+' : '') + st.angle.toFixed(st.angle % 1 ? 1 : 0) + '°';
    st.slider.value = st.angle;
    renderChips();
    draw();
  }
  function draw() {
    const a = st.area, r = st.r;
    st.box.style.cssText = `left:${a.x + r.x * a.w}px;top:${a.y + r.y * a.h}px;width:${r.w * a.w}px;height:${r.h * a.h}px`;
    st.el.querySelector('.ed-save').classList.toggle('dim', !dirty());
  }
  // groesstes Rechteck mit dem Seitenverhaeltnis mittig im aktuellen Rahmen
  function fitAspect() {
    const a = aspectVal(st.aspect);
    if (!a) return;
    const r = st.r, A = st.area || { w: 1, h: 1 };
    const cx = r.x + r.w / 2, cy = r.y + r.h / 2;
    let w = r.w, hh = w * A.w / a / A.h;
    if (hh > r.h) { hh = r.h; w = hh * A.h * a / A.w; }
    st.r = { x: cx - w / 2, y: cy - hh / 2, w, h: hh };
  }

  // Rahmen ziehen: Ecken/Kanten aendern die Groesse, innen verschieben; Raster nur waehrend des Ziehens
  function drag(e, mode) {
    if (e.button > 0) return;
    e.preventDefault(); e.stopPropagation();
    const s = { px: e.clientX, py: e.clientY, r: { ...st.r } }, A = st.area;
    st.box.classList.add('drag');
    const move = ev => {
      const dx = (ev.clientX - s.px) / A.w, dy = (ev.clientY - s.py) / A.h;
      let { x, y, w, h: hh } = s.r;
      if (mode === 'move') {
        x = Math.min(Math.max(0, x + dx), 1 - w); y = Math.min(Math.max(0, y + dy), 1 - hh);
      } else {
        let x1 = x + w, y1 = y + hh;
        if (mode.includes('w')) x = Math.min(Math.max(0, x + dx), x1 - MIN);
        if (mode.includes('e')) x1 = Math.max(Math.min(1, x1 + dx), x + MIN);
        if (mode.includes('n')) y = Math.min(Math.max(0, y + dy), y1 - MIN);
        if (mode.includes('s')) y1 = Math.max(Math.min(1, y1 + dy), y + MIN);
        w = x1 - x; hh = y1 - y;
        const a = aspectVal(st.aspect);
        if (a) {
          // Hoehe aus der Breite (Kanten oben/unten: Breite aus der Hoehe), die gegenueberliegende Ecke bleibt
          if (mode === 'n' || mode === 's') { w = hh * A.h * a / A.w; if (x + w > 1) w = 1 - x; hh = w * A.w / a / A.h; if (mode === 'n') y = y1 - hh; }
          else { hh = w * A.w / a / A.h; if (mode.includes('n')) { if (y1 - hh < 0) { hh = y1; w = hh * A.h * a / A.w; } y = y1 - hh; } else if (y + hh > 1) { hh = 1 - y; w = hh * A.h * a / A.w; } }
          if (mode.includes('w')) x = x1 - w;
        }
      }
      st.r = { x, y, w, h: hh };
      draw();
    };
    const up = () => { st?.box.classList.remove('drag'); removeEventListener('pointermove', move); removeEventListener('pointerup', up); removeEventListener('pointercancel', up); };
    addEventListener('pointermove', move);
    addEventListener('pointerup', up);
    addEventListener('pointercancel', up);
  }

  // 90° drehen: Rahmen mitdrehen
  function turn(cw) {
    const r = st.r;
    st.r = cw ? { x: 1 - r.y - r.h, y: r.x, w: r.h, h: r.w } : { x: r.y, y: 1 - r.x - r.w, w: r.h, h: r.w };
    // gespiegelt dreht die Vierteldrehung (sie wirkt vor dem Spiegeln) andersherum; Geraderichten bleibt
    st.rot = (st.rot + (cw !== st.flip ? 1 : 3)) % 4;
    layout();
    if (st.aspect !== 'free') { fitAspect(); draw(); }
  }
  // spiegeln: Rahmen spiegeln, Geraderichten kehrt sich um (sonst kippt das Bild)
  function mirror() {
    const r = st.r;
    st.r = { ...r, x: 1 - r.x - r.w };
    st.flip = !st.flip;
    st.angle = -st.angle;
    layout();
  }
  function reset() {
    Object.assign(st, { rot: 0, flip: false, angle: 0, r: full(), aspect: 'free' });
    layout();
  }

  function close() {
    if (!st) return;
    removeEventListener('resize', layout);
    document.removeEventListener('keydown', key, true);
    st.el.remove();
    st = null;
  }
  async function cancel() {
    if (dirty() && !await Ask.confirm(T('Änderungen verwerfen?'), { ok: T('Verwerfen'), cancel: T('Weiter bearbeiten'), danger: true })) return;
    close();
  }

  async function save() {
    if (!dirty()) return close();
    const id = st.id, r = st.r;
    const edit = { rot: st.rot, flip: st.flip, angle: st.angle, rect: [r.x, r.y, r.w, r.h] };
    const turnOnly = Math.abs(st.angle) < 0.01 && r.x < 0.001 && r.y < 0.001 && r.w > 0.999 && r.h > 0.999;
    const ext = (st.name.match(/\.(\w+)$/)?.[1] || '').toLowerCase();
    // JPEG, PNG, BMP bleiben im Format; nur Drehen geht bei allen Fotos ohne Qualitaetsverlust, Spiegeln bei JPEG/TIFF/WebP
    const canReplace = ['jpg', 'jpeg', 'png', 'bmp'].includes(ext) || (turnOnly && (!st.flip || ['tif', 'tiff', 'dng', 'webp'].includes(ext)));
    const newName = st.name.replace(/\.\w+$/, '') + '_' + T('bearbeitet') + '.' + (['jpg', 'jpeg', 'png', 'bmp'].includes(ext) ? ext : 'jpg');
    const how = await Ask.confirm(h('div', {}, h('b', {}, T('Bearbeitung speichern')),
      h('p', { class: 'hint' }, canReplace
        ? T('Als neue Datei neben dem Original („{0}“) – oder das Original ersetzen? Beim Ersetzen kommt die alte Version in den Papierkorb von Unforget und lässt sich zurückholen. Aufnahmedatum, Ort und Kamera bleiben erhalten.', newName)
        : T('Das Ergebnis wird als neue JPEG-Datei neben dem Original gespeichert („{0}“), das Original bleibt unverändert. Aufnahmedatum, Ort und Kamera werden übernommen.', newName))),
      { ok: T('Als neue Datei'), kind: 'save', extra: canReplace ? [{ label: T('Original ersetzen'), value: 'replace' }] : [] });
    if (!how) return;
    let replace = how === 'replace';
    // bewegtes Foto: nur Drehen behaelt die Bewegung (das Video dreht mit); neu gerechnete Bildpunkte verlieren sie –
    // nie stillschweigend, Vorschlag: als Kopie (Original mit Bewegung bleibt)
    let motionOk = false;
    if (replace && st.motion && st.motion !== 'live' && !turnOnly) {
      const m = await Ask.confirm(h('div', {}, h('b', {}, T('Die Bewegung geht dabei verloren – als Kopie speichern?')),
        h('p', { class: 'hint' }, T('Das ist ein bewegtes Foto. Beim Ersetzen bleibt nur das Standbild. Als Kopie bleibt das Original mit Bewegung erhalten.'))),
        { ok: T('Als Kopie speichern'), kind: 'save', extra: [{ label: T('Trotzdem ersetzen'), value: 'lose' }] });
      if (!m) return;
      if (m === 'lose') motionOk = true; else replace = false;
    }
    st.el.classList.add('busy');
    let path;
    try { path = await Api.invoke('edit_apply', { id, edit, replace, suffix: T('bearbeitet'), motion_ok: motionOk }); }
    catch (e) {
      st?.el.classList.remove('busy');
      if (Files.denied([String(e)]) && await Files.askAccess()) return;
      return Ask.alert(T(String(e)));
    }
    close();
    if (replace) {
      Api.bump(id);
      document.dispatchEvent(new CustomEvent('photos-edited', { detail: [id] }));
      Files.toast(T('Gespeichert.'), ' ', h('button', { onclick: async () => {
        const b = (await Api.invoke('trash_list').catch(() => [])).filter(x => x.asset_id === id && x.kind === 'backup').map(x => x.id);
        if (!b.length) return Ask.alert(T('Keine Sicherung mehr im Papierkorb.'));
        await Api.invoke('trash_restore', { ids: b, batch: null }).catch(e => Ask.alert(T(String(e))));
        Api.bump(id);
        document.dispatchEvent(new CustomEvent('photos-edited', { detail: [id] }));
      } }, T('Original wiederherstellen')));
    } else {
      Files.toast(T('Gespeichert als „{0}“.', path.split(/[\\/]/).pop()), ' ',
        !Api.can.reveal ? '' : h('button', { onclick: () => Api.invoke('reveal_path', { path }) }, T('Im Ordner zeigen')));
    }
  }

  function key(e) {
    if (!st || document.querySelector('.ask-back')) return;
    if (e.target.closest?.('input[type=text], textarea')) return;
    const k = e.key.toLowerCase();
    if (e.key === 'Escape') cancel();
    else if (e.key === 'Enter') save();
    else if (k === 'r' && !e.ctrlKey && !e.metaKey) turn(!e.shiftKey);
    else return;
    e.preventDefault(); e.stopPropagation();
  }

  return { open, active, close };
})();
