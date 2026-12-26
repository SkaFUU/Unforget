// Vollbild-Ansicht: Wischen/Pfeiltasten, Zoom (Mausrad, Doppelklick, Ziehen), Videos, Info-Panel mit Mini-Karte.
// Zuerst erscheint sofort das Vorschaubild, das grosse Bild ersetzt es, sobald es geladen ist.
const Viewer = (() => {
  const { h, fmtDateTime, fmtBytes, pref } = Util;
  let root, stage, zoomBox, info, data = null, idx = 0, onMove = () => {};
  let z = { s: 1, x: 0, y: 0 };
  let map = null, marker = null, tiles = null, seq = 0;

  function build() {
    root = document.getElementById('viewer');
    stage = root.querySelector('.v-stage');
    info = root.querySelector('.v-info');
    root.querySelector('.v-close').onclick = close;
    root.querySelector('.v-prev').onclick = () => go(-1);
    root.querySelector('.v-next').onclick = () => go(1);
    root.querySelector('.v-infobtn').onclick = toggleInfo;
    const cur = () => data.ids[idx];
    root.querySelector('.v-fav').onclick = () => Files.toggleFav(cur());
    // Bearbeiten: eigener Bildschirm (editor.js); Videos: nur das Datum
    root.querySelector('.v-edit').onclick = () => edit();
    document.addEventListener('dates-edited', () => { if (!root.hidden && root.classList.contains('with-info')) showInfo(); });
    // ⋮: Datei-Aktionen (am Handy nur, was dort geht); Foto eines fremden Geräts: „Zu meinen Fotos“
    root.querySelector('.v-more').onclick = async e => {
      const anchor = e.currentTarget, id = cur();
      const foreign = await Api.invoke('asset_foreign', { id }).catch(() => null);
      const mo = data.video[idx] ? null : await motionOf(id);
      const adopt = on => async () => {
        await Api.invoke('device_adopt', { ids: [id], on }).catch(err => Ask.alert(T(String(err))));
        Files.toast(on ? T('{0} Fotos sind jetzt in deinen Fotos.', 1) : T('{0} Fotos sind wieder nur hier im Geräte-Album.', 1));
      };
      Files.popup(anchor, [
        ...Share.appItems([id]),
        [T('Auf Fernseher zeigen …'), () => Cast.pick(data.ids, idx), T('Über Google Cast, z. B. Chromecast oder Google TV')],
        foreign === false ? [T('Zu meinen Fotos'), adopt(true), T('Foto eines fremden Geräts auch in deinen Fotos, der Suche und der Karte zeigen')] : null,
        foreign === true ? [T('Nicht in meinen Fotos'), adopt(false), T('Wieder nur hier im Geräte-Album zeigen')] : null,
        Api.can.open ? [Api.can.share ? T('Öffnen mit …') : T('Öffnen'), () => Files.open(id)] : null,
        Api.can.clipboard ? [T('Kopieren (Strg+C)'), () => Files.clipboard(id)] : null,
        Util.pref.get('copyDir', null) ? [T('Kopieren nach „{0}“', Util.baseName(Util.pref.get('copyDir', ''))), () => Files.copyTo(id, false)] : null,
        [T('Kopieren nach …'), () => Files.copyTo(id)],
        mo ? [T('Als Video speichern …'), () => saveMotion(id, mo), T('Die Bewegung als eigene Videodatei; das Foto bleibt unverändert')] : null,
        Api.can.reveal ? [T('Im Ordner zeigen'), () => Files.reveal(id)] : null,
        [T('Exportieren …'), () => Tools.exportIds([id], T('1 Foto')), T('Als Kopie in einen Ordner, auf Wunsch verkleinert')],
        data.video[idx] ? null : [T('Drucken …'), () => Print.ids([id]), App.mobile ? null : T('Strg+P')],
      ]);
    };
    root.querySelector('.v-del').onclick = removeCur;
    root.querySelector('.v-faces').onclick = () => toggleFaces();
    // bewegtes Foto: Bewegung an/aus (bleibt gespeichert), Ton auf Wunsch
    root.querySelector('.v-motion').onclick = () => {
      motionOn = !motionOn;
      pref.set('viewerMotion', motionOn);
      motionBtns(motionCur);
      if (motionOn) playMotion(); else stopMotion(zoomBox, true);
    };
    root.querySelector('.v-sound').onclick = () => {
      sound = !sound;
      motionBtns(motionCur);
      const v = zoomBox?.querySelector('video.v-mvid');
      if (v) v.muted = !sound; else if (sound) playMotion();
    };
    root.querySelector('.v-share').onclick = () => Share.toApps([cur()]);
    // 0.4.2 „Text“ (wie Lens): Rahmen ziehen oder ganzes Bild → Text kopieren/teilen (textgrab.js)
    root.querySelector('.v-text').onclick = () => startText();
    root.querySelector('.vb-text').onclick = () => startText();
    // Handy: Aktionsleiste unten (mit dem Daumen erreichbar) – dieselben Aktionen wie oben am PC
    root.querySelector('.vb-share').onclick = () => Share.toApps([cur()]);
    root.querySelector('.vb-edit').onclick = () => edit();
    root.querySelector('.vb-info').onclick = toggleInfo;
    root.querySelector('.vb-del').onclick = removeCur;
    vbarInit();
    // Handy: Tippen aufs Bild blendet die Leisten aus und wieder ein (nicht nach dem Gedrückthalten fürs bewegte Foto);
    // 0.4.4 auch aufs Video (es hat am Handy keine eingebaute Leiste mehr, die Video-Leiste blendet mit aus)
    stage.addEventListener('click', e => {
      if (Date.now() - heldAt < 400) return;
      // 1.0 A6: Tippen aufs Video steuert das Video (videoctl.js zeigt dabei die Leisten)
      if (App.mobile && !e.target.closest('button, video, .v-fbox, a, .vc-bar')) root.classList.toggle('chrome-off');
    });
    addEventListener('resize', Util.debounce(() => { if (!root.hidden) { if (z.s <= 1.01) place(0); drawFaces(); } }, 100));
    // Breite der Buehne aendert sich auch ohne Fenstergroesse (Infoleiste am PC ein/aus): Nachbarn neu legen,
    // sonst ragten sie ins Bild
    let lastW = 0;
    new ResizeObserver(() => {
      if (root.hidden || stage.clientWidth === lastW || anim || z.s > 1.01 || drag || pinch) return;
      lastW = stage.clientWidth;
      place(0);
    }).observe(stage);
    document.addEventListener('photos-edited', e => { if (!root.hidden && e.detail.includes(cur())) show(); });
    document.addEventListener('fav-changed', favBtn);
    // Handy: langes Druecken ist meist ein Zoom- oder Wischversuch – kein Menue
    stage.addEventListener('contextmenu', e => { e.preventDefault(); if (App.mobile) return; Files.menu(e.clientX, e.clientY, cur()); });
    // Handy: Info nur auf Wunsch (sie deckt sonst das halbe Bild zu)
    root.classList.toggle('with-info', App.mobile ? false : pref.get('viewerInfo', true));

    stage.addEventListener('wheel', e => {
      if (!zoomBox || zoomBox.dataset.kind !== 'photo') return;
      e.preventDefault();
      zoomAt(e.clientX, e.clientY, z.s * Math.exp(-e.deltaY * 0.0022));
    }, { passive: false });
    stage.addEventListener('dblclick', e => {
      if (!zoomBox || zoomBox.dataset.kind !== 'photo') return;
      if (z.s > 1.01) resetZoom(); else zoomAt(e.clientX, e.clientY, 2.5);
    });
    // Ziehen: gezoomt verschieben, sonst waagrecht wischen = blaettern, nach unten wischen = schliessen;
    // zwei Finger = zoomen
    let drag = null, pinch = null;
    const pts = new Map();
    const two = () => { const [a, b] = [...pts.values()]; return { d: Math.hypot(a.x - b.x, a.y - b.y), x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }; };
    stage.addEventListener('pointerdown', e => {
      // Video: am Handy darf man darauf wischen (es fuellt fast den Bildschirm), nur nicht in der Steuerleiste unten;
      // ohne Pointer-Capture, sonst kaeme das Tippen auf „Abspielen“ nicht mehr beim Video an
      // Gesichtsrahmen: am Handy darauf wischen erlaubt (Tippen oeffnet weiter die Namen), ebenfalls ohne Capture
      // (0.4.4: nur ein Video mit eingebauter Leiste, also am PC; am Handy wird darauf gewischt wie auf ein Foto)
      const onVideo = !!e.target.closest('video[controls]'), onFace = !!e.target.closest('.v-fbox');
      if (e.button !== 0 || e.target.closest('button, select, input, .vc-bar')) return;
      // schnell weiterwischen: laufendes Gleiten sofort abschliessen
      if (anim) settle();
      if (onFace && !App.mobile) return;
      if (onVideo && !(App.mobile && e.clientY < innerHeight - 110)) return;
      pts.set(e.pointerId, { x: e.clientX, y: e.clientY });
      if (!onVideo && !onFace) try { stage.setPointerCapture(e.pointerId); } catch { /* z. B. synthetisches Ereignis */ }
      if (pts.size === 2 && zoomBox?.dataset.kind === 'photo') {
        endHold();
        drag = null;
        if (zoomBox && z.s <= 1.01) zoomBox.style.transform = '';
        pinch = { ...two(), s: z.s };
        moving(true);
        return;
      }
      if (pts.size === 1) {
        // bewegtes Foto: gedrückt halten spielt die Bewegung (erneut) ab
        if (motionCur && z.s <= 1.01 && !onFace) holdT = setTimeout(() => { holding = true; heldAt = Date.now(); playMotion(); }, 350);
        drag = { x: e.clientX, y: e.clientY, zx: z.x, zy: z.y, id: e.pointerId };
        // Ebene schon beim Aufsetzen anlegen, damit die erste Bewegung nicht ruckelt (Tippen raeumt sie wieder ab)
        moving(true);
      }
    });
    stage.addEventListener('pointermove', e => {
      if (!pts.has(e.pointerId)) return;
      pts.set(e.pointerId, { x: e.clientX, y: e.clientY });
      if (pinch && pts.size === 2) {
        const t = two();
        zoomAt(t.x, t.y, pinch.s * t.d / pinch.d);
        return;
      }
      if (!drag) return;
      const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
      if (z.s > 1.01) { z.x = drag.zx + dx; z.y = drag.zy + dy; apply(); return; }
      if (!zoomBox) return;
      // Richtung einmal festlegen: waagrecht = blaettern, nach oben = Info (Handy), nach unten = schliessen
      if (!drag.dir && Math.hypot(dx, dy) > 8) {
        endHold();
        drag.dir = Math.abs(dx) > Math.abs(dy) ? 'h' : dy < 0 ? 'up' : 'down';
        if (drag.dir === 'up' && App.mobile) { ensureInfoSheet().begin(); if (!infoSheet.isOpen()) showInfo(); }
        if (drag.dir === 'down' && App.mobile && infoSheet?.isOpen()) { drag.dir = 'info'; infoSheet.begin(); }
      }
      zoomBox.style.transition = 'none';
      if (drag.dir === 'h') {
        // am ersten/letzten Bild gedaempft
        const x = (dx > 0 && !nb[-1]) || (dx < 0 && !nb[1]) ? dx * 0.3 : dx;
        const now = performance.now();
        drag.v = drag.pt ? (dx - drag.px) / Math.max(1, now - drag.pt) : 0;
        drag.px = dx; drag.pt = now;
        place(x);
      }
      else if (drag.dir === 'down') { zoomBox.style.transform = `translateY(${dpx(dy)}px)`; zoomBox.style.opacity = Math.max(0.3, 1 - dy / 400); }
      else if ((drag.dir === 'up' || drag.dir === 'info') && App.mobile) infoSheet.move(dy);
    });
    const end = e => {
      pts.delete(e.pointerId);
      if (holding) heldAt = Date.now();
      endHold();
      if (pinch) { if (pts.size < 2) { pinch = null; if (!anim) moving(false); apply(); } return; }
      if (!drag) return;
      const dx = e.clientX - drag.x, dy = e.clientY - drag.y, dir = drag.dir, drag0 = drag;
      drag = null;
      if (z.s > 1.01 || !zoomBox) { if (!anim) moving(false); return; }
      if ((dir === 'up' || dir === 'info') && App.mobile) { if (!anim) moving(false); infoSheet.end(dy); return; }
      if (dir === 'down' && dy > 110) { moving(false); close(); return; }
      if (dir === 'h') {
        // weiter bei einem Viertel der Breite oder einem schnellen Schwung in dieselbe Richtung
        const v = performance.now() - (drag0.pt || 0) > 80 ? 0 : drag0.v || 0;
        const fling = Math.abs(v) > 0.45 && Math.sign(v) === Math.sign(dx) && Math.abs(dx) > 16;
        if (Math.abs(dx) > slotW() * 0.25 || fling) { slide(dx < 0 ? 1 : -1); return; }
        place(0, true);
        return;
      }
      Util.springBack(zoomBox);
      restT = setTimeout(() => { if (!anim) moving(false); }, 240);
    };
    stage.addEventListener('pointerup', end);
    stage.addEventListener('pointercancel', end);

    document.addEventListener('keydown', e => {
      if (root.hidden || document.querySelector('.ask-back')) return;
      if (Editor.active() || TextGrab.active()) return;
      // Verlaufsbalken (range) ist kein Textfeld: Tasten gehen trotzdem ans Video
      if (e.target.closest?.('input:not([type=range]), textarea')) return;
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'c' && Api.can.clipboard) { Files.clipboard(data.ids[idx]); e.preventDefault(); return; }
      // 1.2 P13: Strg+P druckt das Foto (nicht die Oberfläche)
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'p') { e.preventDefault(); if (!data.video[idx]) Print.ids([data.ids[idx]]); return; }
      // 1.0 A6: Video – Leertaste/K, ←/→, J/L steuern das Video (Blättern dann über die Knöpfe oder Wischen)
      if (data.video[idx] && vctl?.video.isConnected && !(e.key === ' ' && e.target.closest?.('button')) && vctl.key(e)) return;
      if (e.key === 'ArrowLeft') { go(-1); e.preventDefault(); }
      else if (e.key === 'ArrowRight') { go(1); e.preventDefault(); }
      else if (e.key === 'Escape') close();
      else if (e.key === 'i') toggleInfo();
      else if (e.key === 'f' && !e.ctrlKey && !e.metaKey) Files.toggleFav(data.ids[idx]);
      else if (e.key === 'Delete') removeCur();
      else if (e.key.toLowerCase() === 'g' && !e.ctrlKey && !e.metaKey) toggleFaces();
      else if (e.key.toLowerCase() === 'r' && !e.ctrlKey && !e.metaKey && !data.video[idx]) edit(e.shiftKey ? -1 : 1);
      else if (e.key.toLowerCase() === 't' && !e.ctrlKey && !e.metaKey && !data.video[idx]) startText();
      else if (e.key === '+') zoomAt(innerWidth / 2, innerHeight / 2, z.s * 1.4);
      else if (e.key === '-') zoomAt(innerWidth / 2, innerHeight / 2, z.s / 1.4);
      else if (e.key === '0') resetZoom();
    });
  }

  // Bearbeiten: Fotos im eigenen Bildschirm (rotate: gleich 90° drehen, R/Umschalt+R), Videos nur das Datum
  async function edit(rotate = 0) {
    const id = data.ids[idx];
    if (!data.video[idx]) return Editor.open(id, { rotate });
    const d = await Api.invoke('asset_detail', { id, exif: false }).catch(() => null);
    if (d && await Files.editDate(id, d.taken_at, d.date_src === 'von Hand')) document.dispatchEvent(new CustomEvent('dates-edited'));
  }

  // Loeschen: Foto aus der eigenen Liste nehmen und das naechste zeigen (die Zeitleiste laedt selbst neu)
  async function removeCur() {
    const id = data.ids[idx];
    if (!await Files.remove(id)) return;
    const keep = data.ids.map((x, i) => x !== id ? i : -1).filter(i => i >= 0);
    const d = {};
    for (const k of ['ids', 't', 'day', 'video']) d[k] = keep.map(i => data[k][i]);
    data = d;
    if (!data.ids.length) return close();
    idx = Math.min(idx, data.ids.length - 1);
    show();
  }

  function favBtn() {
    if (!data || !root) return;
    const on = Files.isFav(data.ids[idx]), b = root.querySelector('.v-fav');
    b.classList.toggle('on', on);
    b.setAttribute('aria-pressed', String(on));
    b.title = on ? T('Aus den Favoriten entfernen (F)') : T('Favorit (F)');
  }

  function apply() {
    if (!zoomBox) return;
    // ungezoomt: gar kein transform (sonst eigene Ebene mit Naehten); gezoomt: Verschiebung auf Geraetepixel
    zoomBox.style.transform = z.s <= 1.001 && !z.x && !z.y ? '' : `translate(${dpx(z.x)}px, ${dpx(z.y)}px) scale(${z.s})`;
    zoomBox.style.setProperty('--zs', z.s);  // Namen an den Gesichtern bleiben beim Zoomen gleich gross
  }

  // ---------- Gesichter im Bild: Rahmen mit Namen, Klick = benennen ----------
  let facesOn = pref.get('viewerFaces', false), faceSeq = 0;
  function toggleFaces() {
    facesOn = !facesOn;
    pref.set('viewerFaces', facesOn);
    drawFaces();
    // Schalter im Info-Feld (Personen) nachziehen
    const t = info?.querySelector('.v-faces-toggle');
    if (t) t.textContent = facesLabel();
  }
  // Tastenhinweis (G) nur am PC
  const facesLabel = () => { const s = facesOn ? T('Rahmen ausblenden (G)') : T('Rahmen im Bild zeigen (G)'); return App.mobile ? s.replace(/\s*\(G\)$/, '') : s; };
  // Lage des Bilds im Bereich (object-fit: contain)
  function imgBox() {
    const img = zoomBox?.querySelector('img.full') || zoomBox?.querySelector('img');
    if (!img?.naturalWidth) return null;
    const W = zoomBox.clientWidth, H = zoomBox.clientHeight, iw = img.naturalWidth, ih = img.naturalHeight;
    const s = Math.min(W / iw, H / ih);
    return { x: (W - iw * s) / 2, y: (H - ih * s) / 2, w: iw * s, h: ih * s };
  }
  async function drawFaces() {
    const btn = root.querySelector('.v-faces');
    btn.classList.toggle('on', facesOn);
    btn.title = facesOn ? T('Gesichter ausblenden (G)') : T('Gesichter im Bild zeigen und benennen (G)');
    zoomBox?.querySelector('.v-fov')?.remove();
    if (!facesOn || !zoomBox || zoomBox.dataset.kind !== 'photo') return;
    const my = ++faceSeq, id = data.ids[idx];
    const fs = await Api.invoke('asset_faces', { id }).catch(() => []);
    if (my !== faceSeq || data.ids[idx] !== id) return;
    const b = imgBox();
    if (!b) {
      // grosses Bild noch nicht da: nach dem Laden zeichnen
      (zoomBox.querySelector('img.full') || zoomBox.querySelector('img'))?.addEventListener('load', () => drawFaces(), { once: true });
      return;
    }
    zoomBox.querySelector('.v-fov')?.remove();
    const ov = h('div', { class: 'v-fov', style: `left:${b.x}px;top:${b.y}px;width:${b.w}px;height:${b.h}px` });
    for (const f of fs) {
      if (f.state === 'ignore') continue;
      const kind = f.name && !f.auto ? 'named' : f.name ? 'auto' : 'unknown';
      const label = f.name ? f.name + (f.auto ? ' ?' : '') : '?';
      const el = h('div', { class: 'v-fbox ' + kind, style: `left:${f.x * 100}%;top:${f.y * 100}%;width:${f.w * 100}%;height:${f.h * 100}%`,
        title: f.auto ? T('Automatisch erkannt – Klick zum Bestätigen oder Ändern') : f.name ? T('Klick: Namen ändern') : T('Wer ist das? Klick: Namen geben'),
        onclick: e => {
          e.stopPropagation();
          const r = e.currentTarget.getBoundingClientRect();
          People.nameMenu(r.left, r.bottom + 4, [f.id], () => { drawFaces(); if (root.classList.contains('with-info')) showInfo(); });
        } },
        h('span', { class: 'v-fname' }, label));
      ov.append(el);
    }
    if (!fs.length) ov.append(h('div', { class: 'v-fnone' }, T('Keine Gesichter erkannt')));
    zoomBox.append(ov);
  }
  // ---------- Bewegte Fotos (wie Google Fotos): beim Öffnen einmal ohne Ton, dann bleibt das Standbild; gedrückt
  // halten spielt erneut; oben „Bewegung an/aus“ (gespeichert) und der Lautsprecher für Ton auf Wunsch. Das Video
  // (uf …/motion/<id>) liest Rust beim ersten Mal aus der Datei in den Cache – das Original bleibt unberührt. ----------
  const motionInfo = new Map();
  let motionOn = pref.get('viewerMotion', true), sound = false, motionCur = null, holdT = 0, holding = false, heldAt = 0;
  async function motionOf(id) {
    if (!motionInfo.has(id)) {
      const d = await Api.invoke('asset_detail', { id, exif: false }).catch(() => null);
      motionInfo.set(id, d?.motion ? { kind: d.motion, name: d.name || '' } : null);
    }
    return motionInfo.get(id);
  }
  function motionBtns(m) {
    const mb = root.querySelector('.v-motion'), sb = root.querySelector('.v-sound');
    mb.hidden = sb.hidden = !m;
    mb.classList.toggle('on', motionOn);
    mb.setAttribute('aria-pressed', String(motionOn));
    mb.querySelector('use').setAttribute('href', motionOn ? '#i-motion' : '#i-motion-off');
    mb.title = motionOn ? T('Bewegung aus') : T('Bewegung an');
    sb.querySelector('use').setAttribute('href', sound ? '#i-sound' : '#i-mute');
    sb.title = sound ? T('Ton aus') : T('Ton an');
    sb.classList.toggle('on', sound);
  }
  function playMotion(box = zoomBox) {
    if (!box || box.dataset.kind !== 'photo' || !motionCur) return;
    stopMotion(box, true);
    const id = data.ids[+box.dataset.j];
    const v = h('video', { class: 'v-mvid', src: Api.motion(id), playsinline: true, disablepictureinpicture: true, preload: 'auto' });
    v.muted = !sound;
    v.onended = () => { if (!holding) stopMotion(box); };
    v.onerror = () => v.remove();
    v.onplaying = () => v.classList.add('on');
    box.insertBefore(v, box.querySelector('.v-fov'));
    // Ton ohne vorheriges Tippen blockiert der Browser evtl.: dann stumm
    v.play().catch(() => { v.muted = true; v.play().catch(() => v.remove()); });
  }
  function stopMotion(box = zoomBox, now = false) {
    const v = box?.querySelector('video.v-mvid');
    if (!v) return;
    v.pause();
    if (now) return v.remove();
    v.classList.remove('on');
    setTimeout(() => v.remove(), 250);
  }
  function endHold() {
    clearTimeout(holdT);
    if (holding) { holding = false; stopMotion(); }
  }
  async function motionArrived() {
    const box = zoomBox, id = data.ids[idx];
    motionCur = null;
    motionBtns(null);
    if (data.video[idx]) return;
    const m = await motionOf(id);
    if (box !== zoomBox) return;
    motionCur = m;
    motionBtns(m);
    if (m && motionOn) playMotion(box);
  }
  // „Als Video speichern …“: am PC/Handy in einen Ordner, im Browser am Server als Download
  async function saveMotion(id, m) {
    const name = (m.name.replace(/\.[^.]+$/, '') || 'Foto') + (m.kind === 'live' ? '.mov' : '.mp4');
    if (Api.server) {
      const a = h('a', { href: Api.motion(id), download: name, hidden: true });
      document.body.append(a); a.click(); a.remove();
      return;
    }
    const dir = await Api.pickFolder();
    if (!dir) return;
    try {
      const p = await Api.invoke('motion_save', { id, dir });
      Files.toast(T('Gespeichert als „{0}“.', p.split(/[\\/]/).pop()), ' ',
        !Api.can.reveal ? '' : h('button', { onclick: () => Api.invoke('reveal_path', { path: p }) }, T('Im Ordner zeigen')));
    } catch (e) { Ask.alert(T(String(e))); }
  }

  // ---------- „Text“: Auswahlmodus (textgrab.js); Blättern gesperrt, Zoomen geht weiter ----------
  // Lage des angezeigten Bilds auf dem Bildschirm (mit Zoom): object-fit contain im v-box, dazu dessen transform
  function screenImgRect() {
    if (!zoomBox) return null;
    const img = [...zoomBox.querySelectorAll('img')].find(i => i.naturalWidth && i.isConnected);
    if (!img) return null;
    const W = zoomBox.clientWidth, H = zoomBox.clientHeight, s = Math.min(W / img.naturalWidth, H / img.naturalHeight);
    const b = { x: (W - img.naturalWidth * s) / 2, y: (H - img.naturalHeight * s) / 2, w: img.naturalWidth * s, h: img.naturalHeight * s };
    const r = zoomBox.getBoundingClientRect(), k = r.width / W;
    return { x: r.left + b.x * k, y: r.top + b.y * k, w: b.w * k, h: b.h * k };
  }
  function startText() {
    if (!data || data.video[idx] || !zoomBox || TextGrab.active()) return;
    const id = data.ids[idx];
    stopMotion(zoomBox, true);
    root.classList.add('texting');
    let p0 = null, last = null;
    TextGrab.start({
      mount: root,
      imgRect: screenImgRect,
      run: rect => Api.invoke('photo_text', { id, rect }),
      wheel: e => zoomAt(e.clientX, e.clientY, z.s * Math.exp(-e.deltaY * 0.0022)),
      dblclick: e => { if (z.s > 1.01) resetZoom(); else zoomAt(e.clientX, e.clientY, 2.5); },
      // zwei Finger: zoomen und (gezoomt) verschieben
      pinch: p => {
        if (p.phase === 'start') { p0 = { s: z.s }; last = { x: p.x, y: p.y }; return; }
        if (p.phase === 'end' || !p0) { p0 = last = null; return; }
        zoomAt(p.x, p.y, p0.s * p.k);
        if (z.s > 1.01) { z.x += p.x - last.x; z.y += p.y - last.y; apply(); }
        last = { x: p.x, y: p.y };
      },
      onEnd: () => root.classList.remove('texting'),
    });
  }

  function resetZoom() { z = { s: 1, x: 0, y: 0 }; apply(); stage.classList.remove('zoomed'); }
  function zoomAt(cx, cy, ns) {
    ns = Math.max(1, Math.min(12, ns));
    if (ns > 1.01) stopMotion(zoomBox, true);
    const r = stage.getBoundingClientRect();
    const px = cx - r.left, py = cy - r.top;
    z.x = px - (px - z.x) * ns / z.s;
    z.y = py - (py - z.y) * ns / z.s;
    z.s = ns;
    if (ns <= 1.001) { z = { s: 1, x: 0, y: 0 }; }
    stage.classList.toggle('zoomed', z.s > 1.01);
    apply();
  }

  // Handy: Info als Blatt von unten (gleitet hoch, mit dem Finger herunterziehen schliesst)
  let infoSheet = null;
  function ensureInfoSheet() {
    if (!infoSheet) infoSheet = Util.dragSheet(info, {
      handle: e => e.touches[0].clientY - info.getBoundingClientRect().top < 40,
      peek: () => 0,
      onToggle: v => { root.classList.toggle('with-info', v); },
    });
    return infoSheet;
  }
  function toggleInfo() {
    const on = !root.classList.contains('with-info');
    if (App.mobile) {
      if (on) showInfo();
      ensureInfoSheet().set(on);
      return;
    }
    root.classList.toggle('with-info', on);
    pref.set('viewerInfo', on);
    if (on) showInfo();
    setTimeout(() => { map?.invalidateSize(); drawFaces(); }, 50);
  }

  // ---------- Karussell: vorheriges / aktuelles / naechstes Bild nebeneinander ----------
  // Beim Ziehen bewegen sich alle drei mit dem Finger (nur transform). Nach dem Loslassen gleitet es von der
  // Fingerposition aus zu Ende; der Nachbar wird ohne Neuaufbau zum aktuellen Bild (kein Aufblitzen).
  const GAP = 24, SLIDE_MS = 220;
  let nb = { '-1': null, '1': null }, anim = null;
  const slotW = () => stage.clientWidth + GAP;
  function photoBox(j) {
    const id = data.ids[j];
    const low = h('img', { class: 'low', src: Api.thumb(id), draggable: 'false', alt: '' });
    const full = h('img', { class: 'full', draggable: 'false', alt: '' });
    full.onload = () => low.remove();
    full.onerror = () => { full.remove(); low.classList.add('only'); };
    full.src = Api.view(id);
    return h('div', { class: 'v-box', 'data-kind': 'photo', 'data-j': j }, low, full);
  }
  // Video als Nachbar: nur das Standbild; abgespielt wird erst, wenn es das aktuelle Bild ist
  const poster = j => {
    const img = h('img', { class: 'low only', src: Api.thumb(data.ids[j]), draggable: 'false', alt: '' });
    // kein Standbild lesbar: ruhiges Wiedergabe-Zeichen statt „kaputtes Bild“
    img.onerror = () => img.replaceWith(h('div', { class: 'v-vidph' }, Util.icon('i-play')));
    return img;
  };
  const boxFor = j => data.video[j] ? h('div', { class: 'v-box', 'data-kind': 'video', 'data-j': j }, poster(j)) : photoBox(j);
  // 1.0 A6: Steuerung wie YouTube (videoctl.js) – keine eingebaute Leiste mehr (deren Klick/Doppelklick störte).
  // Handy: Video-Leiste über der Aktionsleiste (0.4.4), die Leisten des Betrachters blenden mit aus;
  // PC: eigene Leiste unten im Bild
  let vctl = null;
  const chrome = on => {
    if (on) root.classList.remove('chrome-off');
    else if (!root.classList.contains('with-info') && !root.querySelector('.ctxmenu')) root.classList.add('chrome-off');
  };
  function playVideo(box) {
    const id = data.ids[+box.dataset.j];
    const own = !!App.mobile;
    const v = h('video', { src: Api.file(id), poster: Api.thumb(id), autoplay: true, playsinline: true });
    const msg = h('div', { class: 'v-msg', hidden: true },
      T('Dieses Video kann hier nicht abgespielt werden (Codec fehlt).'), ' ',
      h('button', { onclick: () => Files.open(id) }, Api.server ? T('Datei herunterladen') : T('Im Standardprogramm öffnen')));
    box.replaceChildren(v, msg);
    vctl?.detach();
    vctl = VideoCtl.attach(v, own ? { host: box, chrome, ignore: '.v-fbox' } : { host: box, bar: true, fullscreen: toggleFull, ignore: '.v-fbox' });
    v.onerror = () => { msg.hidden = false; if (vbV === v) vbarAttach(null); if (vctl?.video === v) { vctl.detach(); vctl = null; } };
    if (own) vbarAttach(v);
  }
  function stopVideo(box) {
    if (box?.dataset.kind !== 'video') return;
    const v = box.querySelector('video');
    v?.pause();
    if (v && vbV === v) vbarAttach(null);
    if (v && vctl?.video === v) { vctl.detach(); vctl = null; }
    box.replaceChildren(poster(+box.dataset.j));
  }

  // ---------- 0.4.4 Video-Leiste am Handy ----------
  // Wie Google Fotos: Abspielen, Zeit, Verlaufsbalken, Länge, Ton, Vollbild als eigene Zeile direkt über der
  // Aktionsleiste. Sie steckt in .v-bottom und blendet deshalb gemeinsam mit ihr ein und aus (Tippen ins Bild).
  let vbV = null, vbDrag = false;
  const fmtT = s => {
    s = Math.max(0, Math.floor(s || 0));
    const m = Math.floor(s / 60), hh = Math.floor(m / 60), ss = String(s % 60).padStart(2, '0');
    return hh ? `${hh}:${String(m % 60).padStart(2, '0')}:${ss}` : `${m}:${ss}`;
  };
  const vbEl = sel => root.querySelector('.vb-video' + (sel ? ' ' + sel : ''));
  function vbarInit() {
    const seek = vbEl('.vbv-seek');
    vbEl('.vbv-play').onclick = () => { if (!vbV) return; if (vbV.paused || vbV.ended) vbV.play().catch(() => {}); else vbV.pause(); };
    vbEl('.vbv-mute').onclick = () => { if (vbV) vbV.muted = !vbV.muted; };
    vbEl('.vbv-full').onclick = toggleFull;
    // Ziehen: sofort springen, Zeit mitlaufen lassen; timeupdate setzt den Balken währenddessen nicht zurück
    // 1.0 A6: Bedienen der Leiste hält die Leisten sichtbar (sonst blendeten sie beim Abspielen nach 3 s aus)
    vbEl().addEventListener('pointerdown', () => vctl?.poke());
    seek.addEventListener('input', () => { vctl?.poke(); vbDrag = true; if (vbV) { vbV.currentTime = +seek.value; vbEl('.vbv-t').textContent = fmtT(+seek.value); } });
    seek.addEventListener('change', () => { vbDrag = false; vbarSync(); seek.blur(); });
    seek.addEventListener('pointerup', () => { vbDrag = false; setTimeout(() => seek.blur(), 0); });
    document.addEventListener('fullscreenchange', () => { if (root && !nativeFull) fullBtn(document.fullscreenElement === root); });
  }
  function vbarSync() {
    const v = vbV;
    if (!v) return;
    const d = Number.isFinite(v.duration) ? v.duration : 0;
    const seek = vbEl('.vbv-seek');
    seek.max = String(d);
    if (!vbDrag) seek.value = String(v.currentTime);
    vbEl('.vbv-t').textContent = fmtT(v.currentTime);
    vbEl('.vbv-d').textContent = fmtT(d);
    const paused = v.paused || v.ended;
    const play = vbEl('.vbv-play');
    play.querySelector('use').setAttribute('href', paused ? '#i-play' : '#i-pause');
    play.setAttribute('aria-label', paused ? T('Abspielen') : T('Pause'));
    const mute = vbEl('.vbv-mute');
    mute.querySelector('use').setAttribute('href', v.muted ? '#i-mute' : '#i-sound');
    mute.setAttribute('aria-label', v.muted ? T('Ton an') : T('Ton aus'));
  }
  function vbarAttach(v) {
    // anderes Bild/Video oder Betrachter zu: Vollbild der App beenden
    if (vbV && vbV !== v && nativeFull) setNativeFull(false);
    vbV = v; vbDrag = false;
    vbEl().hidden = !v;
    if (!v) return;
    for (const ev of ['timeupdate', 'durationchange', 'loadedmetadata', 'play', 'pause', 'ended', 'volumechange', 'seeked']) v.addEventListener(ev, () => { if (vbV === v) vbarSync(); });
    vbarSync();
  }
  // Vollbild: der ganze Betrachter (die eigenen Leisten bleiben). Android-App: über die App (Systemleisten aus,
  // Querformat-Video quer) – die WebView kann kein Element-Vollbild (gemessen am Testhandy: der Knopf tat nichts)
  let nativeFull = false;
  function fullBtn(on) {
    const b = vbEl('.vbv-full');
    b.setAttribute('aria-label', on ? T('Vollbild beenden') : T('Vollbild'));
    root.classList.toggle('v-full', on);
  }
  async function setNativeFull(on) {
    if (nativeFull === on) return;
    nativeFull = on;
    fullBtn(on);
    const land = !!(vbV && vbV.videoWidth > vbV.videoHeight);
    await Api.invoke('video_fullscreen', { on, landscape: on && land }).catch(e => Api.log?.('viewer', 'Vollbild: ' + e));
  }
  async function toggleFull() {
    if (Api.can.fullscreen) return setNativeFull(!nativeFull);
    try {
      if (document.fullscreenElement) await document.exitFullscreen();
      else await root.requestFullscreen();
    } catch {
      try { if (vbV?.webkitEnterFullscreen) vbV.webkitEnterFullscreen(); else await vbV?.requestFullscreen(); } catch { /* nicht möglich */ }
    }
  }
  // auf ganze Geraetepixel runden (Bruchteile verschmieren das Bild und zeigen Naehte)
  const dpx = v => Math.round(v * devicePixelRatio) / devicePixelRatio;
  // will-change nur waehrend Bewegung (Klasse an der Buehne); restT = Zurueckfedern zu Ende -> Ruhezustand
  // Abbau erst nach kurzer Ruhe (IDLE_MS): bei schnellem Weiterwischen bleibt die Ebene stehen (kein Ruckeln durch
  // staendiges Neuzeichnen des grossen Bilds)
  const IDLE_MS = 600;
  let restT = 0;
  const moving = on => {
    clearTimeout(restT);
    if (on) stage.classList.add('v-moving');
    else restT = setTimeout(() => { if (!anim) stage.classList.remove('v-moving'); }, IDLE_MS);
  };
  // Lage der drei Plaetze; dx = Verschiebung durch den Finger. Ruhe (dx 0, ohne Animation): aktuelles Bild ganz
  // ohne transform, keine eigene Ebene
  function place(dx = 0, animate = false) {
    const w = slotW(), rest = !dx && !animate;
    const set = (el, x) => {
      if (!el) return;
      el.style.transition = animate ? `transform ${SLIDE_MS}ms cubic-bezier(.2,.8,.2,1)` : 'none';
      el.style.transform = rest && el === zoomBox ? '' : `translateX(${dpx(x)}px)`;
      el.style.opacity = '';
    };
    set(zoomBox, dx); set(nb[-1], dx - w); set(nb[1], dx + w);
    if (rest) { if (!anim) moving(false); return; }
    moving(true);
    // Zurueckfedern (nicht Weitergleiten, das schliesst settle() ab): danach Ruhezustand
    if (animate && !dx && !anim) restT = setTimeout(() => { if (!anim && z.s <= 1.01) place(0); }, SLIDE_MS + 30);
  }
  function neighbors() {
    for (const d of [-1, 1]) {
      const j = idx + d;
      if (nb[d] && +nb[d].dataset.j === j) continue;
      nb[d]?.remove(); nb[d] = null;
      if (j >= 0 && j < data.ids.length) { nb[d] = boxFor(j); nb[d].classList.add('v-nb'); stage.append(nb[d]); }
    }
    place(0);
  }
  // zum Nachbarn k (-1/+1) gleiten – von der aktuellen Fingerposition aus; false = keiner da (zurueckfedern)
  function slide(k) {
    if (!data || !nb[k]) { place(0, true); return false; }
    anim = { k, t: setTimeout(() => settle(), SLIDE_MS + 10) };
    place(-k * slotW(), true);
    return true;
  }
  // laufende Animation sofort abschliessen (z. B. bei schnellem Weiterwischen); drop = nur verwerfen
  function settle(drop) {
    if (!anim) return;
    clearTimeout(anim.t);
    const k = anim.k;
    anim = null;
    if (drop) return;
    const old = zoomBox;
    nb[-k]?.remove();
    stopVideo(old);
    stopMotion(old, true);
    old.querySelector('.v-fov')?.remove();
    old.classList.add('v-nb');
    nb[-k] = old;
    zoomBox = nb[k]; nb[k] = null;
    zoomBox.classList.remove('v-nb');
    idx += k;
    if (data.video[idx]) playVideo(zoomBox);
    arrived();
    onMove(idx);
  }
  // nach dem Ankommen: Zaehler, Favorit, Gesichter, Nachbarn, Info
  function arrived() {
    z = { s: 1, x: 0, y: 0 };
    stage.classList.remove('zoomed');
    zoomBox.style.setProperty('--zs', 1);
    root.querySelector('.v-prev').disabled = idx <= 0;
    root.querySelector('.v-next').disabled = idx >= data.ids.length - 1;
    root.querySelector('.v-count').textContent = `${idx + 1} / ${data.ids.length}`;
    // „Text“ nur bei Fotos
    root.querySelectorAll('.v-text, .vb-text').forEach(b => { b.hidden = !!data.video[idx]; });
    favBtn();
    neighbors();
    drawFaces();
    motionArrived();
    if (root.classList.contains('with-info')) showInfo();
  }

  // Pfeiltasten/-knoepfe: ebenfalls gleiten
  function go(d) {
    settle();
    if (!data || idx + d < 0 || idx + d >= data.ids.length) return;
    if (z.s > 1.01) resetZoom();
    slide(d);
  }

  function show() {
    Editor.close();
    TextGrab.stop();
    settle(true);
    stage.querySelectorAll('.v-box').forEach(e => e.remove());
    vbarAttach(null);
    vctl?.detach(); vctl = null;
    nb = { '-1': null, '1': null };
    zoomBox = boxFor(idx);
    stage.append(zoomBox);
    if (data.video[idx]) playVideo(zoomBox);
    arrived();
  }

  // ---------- Info-Panel ----------
  const row = (k, ...v) => h('div', { class: 'kv' }, h('span', { class: 'k' }, k), h('span', { class: 'v' }, ...v));
  async function showInfo() {
    const my = ++seq;
    const id = data.ids[idx];
    let d;
    try { d = await Api.invoke('asset_detail', { id, exif: false }); } catch (e) { info.textContent = I18n.msg(String(e)); return; }
    if (my !== seq) return;
    const date = new Date(d.taken_at);
    const loc = Util.locale();
    const mapBox = h('div', { class: 'v-map' });
    const file = d.files.find(f => f.exists) || d.files[0];
    const facesBox = h('div', { class: 'v-faces' });
    // Reihenfolge wie in Galerie-Apps: Datum, Ort (als Name), Personen, Alben, Datei. Pfad, Koordinaten und die
    // Angaben der Kamera stehen unter „Alle Angaben“ (Stil 0.3: Namen statt Pfade, keine Fachwörter im Hauptweg).
    const placeEl = h('div', { class: 'v-place' });
    const sepPath = p => (p || '').split(/[\\/]/).filter(Boolean);
    const dirParts = file ? sepPath(file.path).slice(0, -1) : [];
    const folder = dirParts.slice(-2).join(' › ');
    const facts = [d.motion ? T('Bewegtes Foto') : null, fmtBytes(d.size), d.width ? `${d.width} × ${d.height}` : null, d.model ? [d.make, d.model].filter(Boolean).join(' ') : null, d.duration_ms ? Util.fmtDuration(d.duration_ms) : null].filter(Boolean).join(' · ');
    const allBox = h('div', { class: 'exif' });
    const det = h('details', { class: 'v-all' }, h('summary', {}, T('Alle Angaben')), allBox);
    det.addEventListener('toggle', async () => {
      if (!det.open || allBox.childElementCount) return;
      allBox.append(...[
        file ? row(T('Pfad'), h('span', { class: 'path' }, file.path)) : null,
        d.files.length > 1 ? row(T('Kopien'), String(d.files.length)) : null,
        d.lat != null ? row(T('Koordinaten'), Util.fmtCoord(d.lat, d.lon)) : null,
        row(T('Datum aus'), d.date_src === 'von Hand' ? T('von Hand geändert') : T(d.date_src || '')),
      ].filter(Boolean));
      if (d.kind !== 'photo') return;
      const x = await Api.invoke('asset_detail', { id, exif: true }).catch(() => null);
      for (const [k, v] of x?.exif || []) allBox.append(row(k, v));
    });
    const showMap = !!App.settings.tiles;
    info.replaceChildren(...[
      h('div', { class: 'v-date' }, date.toLocaleDateString(loc, { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' })),
      h('div', { class: 'hint' }, date.toLocaleTimeString(loc, { hour: '2-digit', minute: '2-digit' }), d.date_src === 'von Hand' ? ' · ' + T('von Hand geändert') : '', ' · ',
        h('button', { class: 'link', title: T('Nur in Unforget, die Datei bleibt unverändert'),
          onclick: async () => { if (await Files.editDate(id, d.taken_at, d.date_src === 'von Hand')) showInfo(); } }, T('Datum ändern …'))),
      d.lat != null
        ? [h('h3', {}, T('Ort')), placeEl,
          h('button', { class: 'link v-tomap', onclick: () => { const lat = d.lat, lon = d.lon; close(); App.show('map'); setTimeout(() => MapView.goTo?.(lat, lon), 300); } }, T('Auf der Karte zeigen')),
          showMap ? mapBox : null]
        : null,
      // Rahmen im Bild ein-/ausschalten (Taste G)
      d.kind === 'photo' ? [h('h3', { class: 'v-ppl-head' }, T('Personen'), ' ',
        h('button', { class: 'link v-faces-toggle', onclick: () => { toggleFaces(); showInfo(); } }, facesLabel())), facesBox] : null,
      h('h3', {}, T('Alben')),
      h('button', { class: 'chip', onclick: e => { const r = e.currentTarget.getBoundingClientRect(); Albums.addMenu(r.left, r.bottom + 4, id, () => showInfo()); } }, Util.icon('i-plus'), T('Zu Album hinzufügen …')),
      h('h3', {}, T('Datei')),
      h('b', { class: 'v-fname' }, d.name || ''),
      h('div', { class: 'hint' }, facts),
      file ? h('div', Util.tipped({ class: 'hint' }, file.path), folder, file.exists ? null : h('span', { class: 'warn' }, ' · ' + T('Datei nicht gefunden')),
        !Api.can.reveal || !file.exists ? null : [' · ', h('button', { class: 'link', onclick: () => Files.reveal(id) }, T('Im Ordner zeigen'))]) : null,
      det,
    ].flat(3).filter(Boolean));
    if (d.lat != null) {
      if (showMap) miniMap(mapBox, d.lat, d.lon);
      Api.invoke('geo_place', { lat: d.lat, lon: d.lon }).then(p => {
        if (my !== seq) return;
        // ohne Ortsnamen keine Koordinaten als Ersatz (die stehen unter „Alle Angaben“)
        placeEl.textContent = p || '';
        placeEl.hidden = !p;
      }).catch(() => {});
    }
    if (d.kind === 'photo') fillFaces(facesBox, id, my);
  }

  // Gesichter des Fotos: Klick = Namen geben/aendern, Zeigen = Rahmen im Bild
  async function fillFaces(box, id, my) {
    const fs = await Api.invoke('asset_faces', { id }).catch(() => []);
    if (my !== seq) return;
    // ohne Gesichter kein Schalter „Rahmen im Bild zeigen“ daneben (M15)
    if (!fs.length) { box.previousElementSibling?.querySelector('.v-faces-toggle')?.remove(); box.append(h('div', { class: 'hint' }, T('Keine Gesichter erkannt'))); return; }
    for (const f of fs) {
      const label = f.state === 'ignore' ? T('ignoriert') : f.name ? f.name + (f.auto ? ' ?' : '') : T('Unbekannt');
      const b = h('button', { class: 'v-face' + (f.auto ? ' auto' : '') + (f.name && !f.auto ? ' named' : ''),
        title: f.auto ? T('Automatisch erkannt – Klick zum Bestätigen oder Ändern') : T('Klick: Namen geben oder ändern'),
        onclick: e => { const r = e.currentTarget.getBoundingClientRect(); People.nameMenu(r.left, r.bottom + 4, [f.id], () => { showInfo(); drawFaces(); }); },
        onmouseenter: () => mark(f), onmouseleave: () => mark(null) },
        h('img', { src: Api.face(f.id) }), h('span', {}, label));
      box.append(b);
    }
  }
  // Rahmen um ein Gesicht (Lage relativ zum Bild, das mit object-fit: contain im Bereich liegt)
  function mark(f) {
    zoomBox?.querySelector('.v-mark')?.remove();
    const img = zoomBox?.querySelector('img.full') || zoomBox?.querySelector('img');
    if (!f || !img?.naturalWidth) return;
    const W = zoomBox.clientWidth, H = zoomBox.clientHeight, iw = img.naturalWidth, ih = img.naturalHeight;
    const s = Math.min(W / iw, H / ih), ox = (W - iw * s) / 2, oy = (H - ih * s) / 2;
    zoomBox.append(h('div', { class: 'v-mark', style: `left:${ox + f.x * iw * s}px;top:${oy + f.y * ih * s}px;width:${f.w * iw * s}px;height:${f.h * ih * s}px` }));
  }

  function miniMap(box, lat, lon) {
    if (!map) {
      const el = h('div', { class: 'v-mapinner' });
      map = L.map(el, { zoomControl: false, attributionControl: true }).setView([lat, lon], 12);
      marker = L.circleMarker([lat, lon], { radius: 7, color: '#fff', weight: 2, fillColor: '#ff3b30', fillOpacity: 1 }).addTo(map);
      map._box = el;
    }
    box.append(map._box);
    // dieselbe Kartenquelle wie die große Karte; lädt sie nicht, bleibt der kleine Kasten weg (keine Fehlerkacheln)
    const want = !!App.settings.tiles, key = MapView.source();
    if (tiles && (!want || tiles._key !== key)) { tiles.remove(); tiles = null; }
    if (want && !tiles) {
      tiles = { _key: key, remove() {} };
      const t = tiles;
      MapView.tileLayer(key, layer => { if (tiles !== t) return; layer._key = key; tiles = layer.addTo(map); box.hidden = false; },
        () => { if (tiles?._key === key) { tiles.remove(); tiles = null; } box.hidden = true; });
    }
    setTimeout(() => { map.invalidateSize(); map.setView([lat, lon], map.getZoom() || 12); marker.setLatLng([lat, lon]); }, 0);
  }

  function open(d, i, move = () => {}) {
    if (!root) build();
    data = d;
    idx = i;
    onMove = move;
    // Handy: Info nur auf Wunsch – auch wenn die Ansicht nach dem ersten Öffnen erst auf Handy umgeschaltet hat (sonst
    // bliebe with-info vom PC stehen und blendete die untere Leiste samt Video-Leiste aus, 0.4.4)
    if (App.mobile) root.classList.remove('with-info');
    // liegengebliebenes Vollbild der App (z. B. App zwischendurch verlassen) beim Öffnen zurücksetzen
    if (nativeFull) setNativeFull(false);
    root.hidden = false;
    document.body.classList.add('viewing');
    show();
  }
  function close() {
    Editor.close();
    TextGrab.stop();
    root.hidden = true;
    document.body.classList.remove('viewing');
    settle(true);
    stage?.querySelectorAll('.v-box').forEach(e => e.remove());
    nb = { '-1': null, '1': null };
    zoomBox = null;
    vbarAttach(null);
    vctl?.detach(); vctl = null;
    root.classList.remove('chrome-off');
    if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
  }

  return { open, close, startText };
})();
