// 1.0 A6: Video-Steuerung wie YouTube – für den Betrachter (viewer.js) und die Dateien-Ansicht (extview.js).
//   Touch: 1× tippen = Pause/Weiter (Leisten zeigen), 2× tippen links/rechts = −10/+10 s (weiteres Tippen addiert),
//          lang drücken = 2× Geschwindigkeit, solange gedrückt.
//   Maus:  Klick = Pause/Weiter, Doppelklick links/rechts = ∓10 s, gedrückt halten = 2×.
//   Tasten (key()): Leertaste/K Pause, ←/→ und J/L ∓10 s.
// Wischen (Bewegung > 10 px) und alles in Leisten/Knöpfen löst nichts aus. Pointer-Ereignisse kommen über window,
// damit Tippen auch zählt, wenn der Betrachter den Zeiger einfängt (setPointerCapture).
// Eigene Leiste (opts.bar): Abspielen, Zeit, Verlaufsbalken, Länge, Ton, Vollbild – blendet beim Abspielen nach 3 s aus.
const VideoCtl = (() => {
  const { h } = Util;
  const MOVE = 10, HOLD_MS = 450, DBL_MS = 300, SEEK_KEEP_MS = 800, HIDE_MS = 3000, STEP = 10;
  const fmtT = s => {
    s = Math.max(0, Math.floor(s || 0));
    const m = Math.floor(s / 60), hh = Math.floor(m / 60), ss = String(s % 60).padStart(2, '0');
    return hh ? `${hh}:${String(m % 60).padStart(2, '0')}:${ss}` : `${m}:${ss}`;
  };
  const toggle = v => { if (v.paused || v.ended) v.play().catch(() => {}); else v.pause(); };
  function seekBy(v, d) {
    const max = Number.isFinite(v.duration) ? v.duration : Infinity;
    v.currentTime = Math.max(0, Math.min(max, v.currentTime + d));
  }

  /**
   * v: <video>; opts: host (Element für Anzeigen/Leiste, Vorgabe v.parentElement), bar (eigene Leiste ja/nein),
   * chrome(show) (Leisten des Betrachters zeigen/verbergen, wenn keine eigene Leiste), fullscreen() (eigener Vollbild-Knopf),
   * ignore (Selektor: dort beginnt keine Geste, z. B. Leisten des Betrachters)
   * Rückgabe: { key(e) → true, wenn verarbeitet; poke() Leisten zeigen; detach() }
   */
  function attach(v, opts = {}) {
    const host = opts.host || v.parentElement;
    v.controls = false;
    v.removeAttribute('controls');
    v.disablePictureInPicture = true;
    host.classList.add('vc-host');
    // Anzeigen: ∓10 s links/rechts, 2× oben, Abspielen/Pause kurz in der Mitte
    const fl = { l: h('div', { class: 'vc-flash vc-l', hidden: true }), r: h('div', { class: 'vc-flash vc-r', hidden: true }),
      fast: h('div', { class: 'vc-fast', hidden: true }, '2×'), mid: h('div', { class: 'vc-mid', hidden: true }, Util.icon('i-play')) };
    host.append(fl.l, fl.r, fl.fast, fl.mid);

    // ---------- eigene Leiste ----------
    let bar = null, seek = null, dragging = false;
    const el = s => bar.querySelector(s);
    if (opts.bar) {
      seek = h('input', { class: 'vc-seek', type: 'range', min: '0', max: '0', step: 'any', value: '0', 'aria-label': T('Position im Video') });
      bar = h('div', { class: 'vc-bar' },
        h('button', { class: 'vc-play', 'aria-label': T('Pause'), title: T('Pause') + ' (K)', onclick: () => toggle(v) }, Util.icon('i-pause')),
        h('span', { class: 'vc-t' }, '0:00'), seek, h('span', { class: 'vc-d' }, '0:00'),
        h('button', { class: 'vc-mute', 'aria-label': T('Ton aus'), onclick: () => { v.muted = !v.muted; } }, Util.icon('i-sound')),
        opts.fullscreen ? h('button', { class: 'vc-full', 'aria-label': T('Vollbild'), title: T('Vollbild'), onclick: () => opts.fullscreen() }, Util.icon('i-expand')) : null);
      seek.addEventListener('input', () => { dragging = true; v.currentTime = +seek.value; el('.vc-t').textContent = fmtT(+seek.value); poke(); });
      // danach Fokus abgeben: sonst bekäme der Balken Leertaste/Pfeile statt des Videos
      seek.addEventListener('change', () => { dragging = false; sync(); seek.blur(); });
      seek.addEventListener('pointerup', () => { dragging = false; setTimeout(() => seek.blur(), 0); });
      host.append(bar);
    }
    function sync() {
      if (!bar) return;
      const d = Number.isFinite(v.duration) ? v.duration : 0;
      seek.max = String(d);
      if (!dragging) seek.value = String(v.currentTime);
      el('.vc-t').textContent = fmtT(v.currentTime);
      el('.vc-d').textContent = fmtT(d);
      const paused = v.paused || v.ended, pl = el('.vc-play');
      pl.querySelector('use').setAttribute('href', paused ? '#i-play' : '#i-pause');
      pl.setAttribute('aria-label', paused ? T('Abspielen') : T('Pause'));
      const mu = el('.vc-mute');
      mu.querySelector('use').setAttribute('href', v.muted ? '#i-mute' : '#i-sound');
      mu.setAttribute('aria-label', v.muted ? T('Ton an') : T('Ton aus'));
    }

    // ---------- Leisten zeigen, beim Abspielen nach 3 s verbergen ----------
    let hideT = 0;
    const showBars = on => { if (bar) host.classList.toggle('vc-off', !on); else opts.chrome?.(on); };
    function poke() {
      showBars(true);
      clearTimeout(hideT);
      if (!v.paused && !v.ended) hideT = setTimeout(() => { if (!v.paused && !dragging && !held) showBars(false); }, HIDE_MS);
    }
    const onState = () => { sync(); if (v.paused || v.ended) { clearTimeout(hideT); showBars(true); } else poke(); };
    const EV = ['timeupdate', 'durationchange', 'loadedmetadata', 'volumechange', 'seeked'];
    for (const ev of EV) v.addEventListener(ev, sync);
    for (const ev of ['play', 'pause', 'ended']) v.addEventListener(ev, onState);
    const mm = e => { if (e.pointerType === 'mouse') poke(); };
    if (bar) host.addEventListener('pointermove', mm);

    // ---------- Anzeigen ----------
    let flT = {}, acc = { l: 0, r: 0 };
    function flash(side, sec) {
      const o = side === 'l' ? fl.l : fl.r;
      acc[side] = sec;
      o.textContent = (side === 'l' ? '−' : '+') + sec + ' s';
      o.hidden = false;
      o.classList.remove('vc-pop'); void o.offsetWidth; o.classList.add('vc-pop');
      clearTimeout(flT[side]);
      flT[side] = setTimeout(() => { o.hidden = true; acc[side] = 0; }, SEEK_KEEP_MS);
    }
    function midFlash() {
      fl.mid.querySelector('use').setAttribute('href', v.paused ? '#i-pause' : '#i-play');
      fl.mid.hidden = false;
      fl.mid.classList.remove('vc-pop'); void fl.mid.offsetWidth; fl.mid.classList.add('vc-pop');
      clearTimeout(flT.mid);
      flT.mid = setTimeout(() => { fl.mid.hidden = true; }, 600);
    }
    function seekSide(side) {
      seekBy(v, side === 'l' ? -STEP : STEP);
      flash(side, acc[side] + STEP);
      poke();
    }

    // ---------- Gesten ----------
    let down = null, held = false, holdT = 0, tapT = 0, lastTap = null, seekMode = null;
    const sideOf = x => { const r = host.getBoundingClientRect(); return x < r.left + r.width / 2 ? 'l' : 'r'; };
    function startHold() {
      held = true;
      v.dataset.rate = String(v.playbackRate);
      v.playbackRate = 2;
      if (v.paused) v.play().catch(() => {});
      // 1.0 M21: oben im sichtbaren Bild (nicht im schwarzen Rand über einem Hochformat-/Querformat-Video)
      // eine sichtbare obere Leiste des Betrachters (Handy) nicht verdecken
      const bar = host.closest('#viewer:not(.chrome-off)')?.querySelector('.v-top');
      const below = bar ? bar.getBoundingClientRect().bottom - host.getBoundingClientRect().top + 8 : 8;
      fl.fast.style.top = Math.max(below, picTop() + 12) + 'px';
      fl.fast.hidden = false;
    }
    // Oberkante des gezeigten Bilds im Host (object-fit: contain lässt oben/unten Rand)
    function picTop() {
      const hr = host.getBoundingClientRect(), vr = v.getBoundingClientRect();
      let top = vr.top - hr.top;
      if (v.videoWidth && v.videoHeight) top += Math.max(0, (vr.height - v.videoHeight * Math.min(vr.width / v.videoWidth, vr.height / v.videoHeight)) / 2);
      return top;
    }
    function endHold() {
      if (!held) return;
      held = false;
      v.playbackRate = +(v.dataset.rate || 1) || 1;
      fl.fast.hidden = true;
      poke();
    }
    function onDown(e) {
      if (e.button !== 0 || !e.isPrimary) return;
      if (!host.contains(e.target) || e.target.closest('.vc-bar, button, input, a, select' + (opts.ignore ? ', ' + opts.ignore : ''))) return;
      if (!v.isConnected) return;
      down = { id: e.pointerId, x: e.clientX, y: e.clientY, type: e.pointerType, moved: false };
      clearTimeout(holdT);
      holdT = setTimeout(() => { if (down && !down.moved) startHold(); }, HOLD_MS);
    }
    function onMove(e) {
      if (!down || e.pointerId !== down.id || down.moved) return;
      if (Math.hypot(e.clientX - down.x, e.clientY - down.y) > MOVE) { down.moved = true; clearTimeout(holdT); endHold(); }
    }
    function onUp(e) {
      if (!down || e.pointerId !== down.id) return;
      const d = down;
      down = null;
      clearTimeout(holdT);
      if (held) { endHold(); return; }
      if (d.moved || e.type === 'pointercancel') return;
      tap(d.x, d.type);
    }
    function tap(x, type) {
      const now = Date.now(), side = sideOf(x);
      // nach einem Doppeltippen: jedes weitere Tippen auf derselben Seite springt weiter
      if (seekMode && seekMode.side === side && now - seekMode.t < SEEK_KEEP_MS) { seekMode.t = now; seekSide(side); return; }
      seekMode = null;
      // Doppeltippen: zweites Tippen in derselben Hälfte (wie YouTube, kein genauer Abstand nötig)
      if (lastTap && now - lastTap.t < DBL_MS && sideOf(lastTap.x) === side) {
        clearTimeout(tapT);
        // Maus: der erste Klick hat schon umgeschaltet – zurücknehmen
        if (lastTap.type === 'mouse' && lastTap.done) toggle(v);
        lastTap = null;
        seekMode = { side, t: now };
        seekSide(side);
        return;
      }
      lastTap = { t: now, x, type, done: false };
      if (type === 'mouse') { lastTap.done = true; toggle(v); midFlash(); poke(); return; }
      // Touch: erst nach der Doppeltipp-Zeit entscheiden (wie YouTube)
      clearTimeout(tapT);
      tapT = setTimeout(() => { toggle(v); midFlash(); poke(); }, DBL_MS);
    }
    // Handy: langes Drücken öffnet kein Menü; Doppelklick zoomt/vergrößert nicht
    const noCtx = e => { if (e.pointerType !== 'mouse' || held) e.preventDefault(); };
    const noDbl = e => { e.preventDefault(); e.stopPropagation(); };
    addEventListener('pointerdown', onDown, true);
    addEventListener('pointermove', onMove, true);
    addEventListener('pointerup', onUp, true);
    addEventListener('pointercancel', onUp, true);
    v.addEventListener('contextmenu', noCtx);
    v.addEventListener('dblclick', noDbl);

    function key(e) {
      if (e.ctrlKey || e.metaKey || e.altKey) return false;
      const k = e.key.length === 1 ? e.key.toLowerCase() : e.key;
      if (k === ' ' || k === 'k') { toggle(v); midFlash(); poke(); }
      else if (k === 'ArrowLeft' || k === 'j') seekKey('l');
      else if (k === 'ArrowRight' || k === 'l') seekKey('r');
      else return false;
      e.preventDefault();
      return true;
    }
    function seekKey(side) {
      // schnell hintereinander gedrückt: Anzeige zählt weiter
      seekBy(v, side === 'l' ? -STEP : STEP);
      flash(side, acc[side] + STEP);
      poke();
    }
    function detach() {
      removeEventListener('pointerdown', onDown, true);
      removeEventListener('pointermove', onMove, true);
      removeEventListener('pointerup', onUp, true);
      removeEventListener('pointercancel', onUp, true);
      clearTimeout(holdT); clearTimeout(tapT); clearTimeout(hideT);
      for (const k in flT) clearTimeout(flT[k]);
      if (held) { held = false; v.playbackRate = 1; }
      host.removeEventListener('pointermove', mm);
      for (const o of [fl.l, fl.r, fl.fast, fl.mid, bar]) o?.remove();
      host.classList.remove('vc-host', 'vc-off');
      opts.chrome?.(true);
    }
    sync();
    poke();
    return { key, poke, detach, video: v };
  }
  return { attach, fmtT };
})();
