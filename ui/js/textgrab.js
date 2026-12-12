// 0.4.2 „Text“ im Betrachter (wie Lens): Rahmen um Text ziehen (oder „Ganzes Bild“) → erkannter Text in einem Blatt,
// bearbeitbar, „Kopieren“ und „Teilen“. Für den Foto-Betrachter (viewer.js) und „Dateien“ (extview.js).
// Gelesen wird am Gerät (am Server-Browser: am Server) in voller Auflösung – cmd/textgrab.rs. Nichts wird gespeichert.
// Während der Auswahl: Wischen und Blättern gesperrt (die Ebene liegt über dem Bild), Zoomen geht weiter
// (Mausrad, zwei Finger; der Betrachter zoomt, der Rahmen bleibt am Text, weil er in Bildkoordinaten gemerkt ist).
// Beenden: X, Esc, Zurück (main.js backOnce → TextGrab.back).
// host = { imgRect() -> {x, y, w, h} (Bild auf dem Bildschirm), run(rect | null) -> Promise<{text, ms}>,
//          wheel?(e), pinch?({phase: 'start'|'move'|'end', x, y, k, dx, dy}), dblclick?(e), onEnd?() }
const TextGrab = (() => {
  const { h } = Util;
  let st = null;

  const active = () => !!st;

  function start(host) {
    stop();
    const layer = h('div', { class: 'tg', role: 'dialog', 'aria-label': T('Text auswählen') });
    const sel = h('div', { class: 'tg-sel', hidden: true }, ...['nw', 'ne', 'sw', 'se'].map(c => h('span', { class: 'tg-h ' + c, 'data-c': c })));
    const hint = h('div', { class: 'tg-hint' }, T('Rahmen um den Text ziehen'));
    const top = h('div', { class: 'tg-top' },
      h('button', { class: 'tg-x', title: T('Beenden (Esc)'), 'aria-label': T('Beenden (Esc)'), onclick: () => stop() }, Util.icon('i-close')),
      h('b', { class: 'tg-title' }, T('Text')),
      h('button', { class: 'tg-whole', onclick: () => { st.rect = null; paint(); read(null); } }, T('Ganzes Bild')));
    const area = h('div', { class: 'tg-area' }, sel);
    layer.append(area, top, hint);
    (host.mount || document.body).append(layer);
    st = { host, layer, area, sel, hint, top, rect: null, seq: 0, sheet: null, pts: new Map(), drag: null, pinch: null };
    area.addEventListener('pointerdown', down);
    area.addEventListener('pointermove', move);
    area.addEventListener('pointerup', up);
    area.addEventListener('pointercancel', up);
    area.addEventListener('wheel', e => { e.preventDefault(); st?.host.wheel?.(e); paint(); }, { passive: false });
    area.addEventListener('dblclick', e => { st?.host.dblclick?.(e); requestAnimationFrame(paint); });
    addEventListener('keydown', key, true);
    addEventListener('resize', paint);
    paint();
  }

  // ---------- Rahmen: in Bildkoordinaten (0..1) gemerkt, auf dem Bildschirm aus der Lage des Bilds gezeichnet ----------
  const toImg = (x, y) => { const r = st.host.imgRect(); return r ? [Math.min(1, Math.max(0, (x - r.x) / r.w)), Math.min(1, Math.max(0, (y - r.y) / r.h))] : null; };
  function paint() {
    if (!st) return;
    const r = st.host.imgRect(), s = st.rect;
    st.sel.hidden = !s || !r;
    st.hint.hidden = !!s || !!st.sheet;
    if (!s || !r) return;
    const a = st.layer.getBoundingClientRect();
    Object.assign(st.sel.style, { left: `${r.x - a.left + s.x * r.w}px`, top: `${r.y - a.top + s.y * r.h}px`, width: `${s.w * r.w}px`, height: `${s.h * r.h}px` });
    // PC: das Blatt rechts oben verdeckt den Rahmen? Dann auf die andere Seite (am Handy liegt es unten)
    if (st.sheet && !App.mobile) {
      const sx0 = r.x + s.x * r.w, sx1 = sx0 + s.w * r.w, sy0 = r.y + s.y * r.h, sy1 = sy0 + s.h * r.h;
      const over = left => {
        st.sheet.classList.toggle('left', left);
        const b = st.sheet.getBoundingClientRect();
        return Math.max(0, Math.min(b.right, sx1) - Math.max(b.left, sx0)) * Math.max(0, Math.min(b.bottom, sy1) - Math.max(b.top, sy0));
      };
      const right = over(false);
      if (right > 0 && over(true) >= right) st.sheet.classList.remove('left');
    }
  }

  function down(e) {
    if (!st || (e.pointerType === 'mouse' && e.button !== 0)) return;
    e.preventDefault();
    st.pts.set(e.pointerId, { x: e.clientX, y: e.clientY });
    try { st.area.setPointerCapture(e.pointerId); } catch { /* synthetisch */ }
    if (st.pts.size === 2) {
      // zwei Finger: zoomen statt Rahmen
      st.drag = null;
      const [p, q] = [...st.pts.values()];
      st.pinch = { d: Math.hypot(p.x - q.x, p.y - q.y), x: (p.x + q.x) / 2, y: (p.y + q.y) / 2 };
      st.host.pinch?.({ phase: 'start', x: st.pinch.x, y: st.pinch.y, k: 1, dx: 0, dy: 0 });
      return;
    }
    if (st.pts.size > 2) return;
    const pt = toImg(e.clientX, e.clientY);
    if (!pt) return;
    const c = e.target.closest?.('.tg-h')?.dataset.c;
    const s = st.rect;
    if (c && s) {
      // Ecke nachziehen: gegenüberliegende Ecke bleibt fest
      st.drag = { mode: 'corner', fix: [c.includes('w') ? s.x + s.w : s.x, c.includes('n') ? s.y + s.h : s.y] };
    } else if (s && pt[0] > s.x && pt[0] < s.x + s.w && pt[1] > s.y && pt[1] < s.y + s.h) {
      st.drag = { mode: 'move', from: pt, orig: { ...s } };
    } else {
      st.drag = { mode: 'new', fix: pt };
      st.rect = { x: pt[0], y: pt[1], w: 0, h: 0 };
    }
    paint();
  }

  function move(e) {
    if (!st || !st.pts.has(e.pointerId)) return;
    st.pts.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (st.pinch && st.pts.size === 2) {
      const [p, q] = [...st.pts.values()];
      const d = Math.hypot(p.x - q.x, p.y - q.y), x = (p.x + q.x) / 2, y = (p.y + q.y) / 2;
      st.host.pinch?.({ phase: 'move', x, y, k: d / Math.max(1, st.pinch.d), dx: x - st.pinch.x, dy: y - st.pinch.y });
      paint();
      return;
    }
    const dr = st.drag;
    if (!dr) return;
    const pt = toImg(e.clientX, e.clientY);
    if (!pt) return;
    if (dr.mode === 'move') {
      const o = dr.orig;
      st.rect = { ...o, x: Math.min(1 - o.w, Math.max(0, o.x + pt[0] - dr.from[0])), y: Math.min(1 - o.h, Math.max(0, o.y + pt[1] - dr.from[1])) };
    } else {
      const [fx, fy] = dr.fix;
      st.rect = { x: Math.min(fx, pt[0]), y: Math.min(fy, pt[1]), w: Math.abs(pt[0] - fx), h: Math.abs(pt[1] - fy) };
    }
    paint();
  }

  function up(e) {
    if (!st) return;
    st.pts.delete(e.pointerId);
    if (st.pinch) {
      if (st.pts.size < 2) { st.host.pinch?.({ phase: 'end' }); st.pinch = null; st.drag = null; paint(); }
      return;
    }
    const dr = st.drag;
    st.drag = null;
    if (!dr) return;
    // zu kleiner Rahmen (nur angetippt): weg; sonst gleich lesen (wie Lens)
    const r = st.host.imgRect(), s = st.rect;
    if (!s || !r || s.w * r.w < 16 || s.h * r.h < 12) {
      if (dr.mode === 'new') st.rect = null;
      paint();
      return;
    }
    paint();
    read([s.x, s.y, s.w, s.h]);
  }

  // ---------- Lesen und Ergebnis-Blatt ----------
  async function read(rect) {
    if (!st) return;
    const my = ++st.seq;
    sheet({ busy: true });
    let g;
    try {
      g = await st.host.run(rect);
    } catch (err) {
      if (!st || my !== st.seq) return;
      const m = String(err).replace(/^Error:\s*/, '');
      if (m === 'ocr-paket-fehlt') {
        if (await offerPack()) return read(rect);
        return stop();
      }
      return sheet({ error: I18n.msg(m) });
    }
    if (!st || my !== st.seq) return;
    sheet({ text: (g.text || '').trim(), ms: g.ms });
  }

  // Handy ohne Zusatzpaket: einmal fragen, laden (mit Fortschritt), dann weiter
  async function offerPack() {
    const p = (await Api.invoke('packs_list').catch(() => [])).find(x => x.id === 'ocr');
    const size = p?.size ? Util.fmtBytes(p.size) : '';
    sheet({ busy: true, msg: T('Zusatzpaket „Texterkennung“ fehlt …') });
    const ok = await Ask.confirm(h('div', {}, h('b', {}, T('Texterkennung herunterladen?')),
      h('p', {}, size ? T('Für „Text“ braucht Unforget das Zusatzpaket „Texterkennung“ ({0}). Es wird einmal geladen und läuft danach ohne Internet auf diesem Handy.', size)
        : T('Für „Text“ braucht Unforget das Zusatzpaket „Texterkennung“. Es wird einmal geladen und läuft danach ohne Internet auf diesem Handy.'))),
      { ok: T('Herunterladen') });
    if (!ok || !st) return false;
    let un = null;
    try {
      un = await Api.listen('pack-progress', ev => {
        const [id, done, total] = ev.payload || ev;
        if (id === 'ocr') sheet({ busy: true, msg: T('Texterkennung wird geladen … {0} von {1}', Util.fmtBytes(done), Util.fmtBytes(total)) });
      }).catch(() => null);
      await Api.invoke('packs_install', { id: 'ocr' });
      return !!st;
    } catch (err) {
      Ask.alert(T('Herunterladen fehlgeschlagen: {0}', I18n.msg(String(err).replace(/^Error:\s*/, ''))));
      return false;
    } finally { if (typeof un === 'function') un(); }
  }

  function sheet(o) {
    if (!st) return;
    const old = st.sheet;
    const body = [];
    if (o.busy) body.push(h('div', { class: 'tg-busy' }, h('span', { class: 'spin' }), h('span', {}, o.msg || T('Text wird gelesen …'))));
    else if (o.error) body.push(h('div', { class: 'warn' }, o.error));
    else if (!o.text) body.push(h('p', { class: 'tg-empty' }, T('Kein Text gefunden – Rahmen größer ziehen?')));
    else {
      const ta = h('textarea', { class: 'tg-text', spellcheck: 'false', 'aria-label': T('Erkannter Text') });
      ta.value = o.text;
      ta.rows = Math.min(10, Math.max(3, o.text.split('\n').length + 1));
      const copy = h('button', { class: 'primary tg-copy', onclick: async () => { await copyText(ta.value); copy.textContent = T('Kopiert'); setTimeout(() => { if (copy.isConnected) copy.textContent = T('Kopieren'); }, 1600); } }, T('Kopieren'));
      const share = h('button', { class: 'tg-share', onclick: () => shareText(ta.value) }, T('Teilen'));
      body.push(ta, h('div', { class: 'hint' }, T('Einzelne Zeichen können falsch sein.')), h('div', { class: 'tg-btns' }, share, copy));
    }
    const sh = h('div', { class: 'tg-sheet', role: 'region', 'aria-label': T('Erkannter Text') },
      h('div', { class: 'tg-shead' }, h('b', {}, T('Erkannter Text')), h('button', { class: 'tg-sclose', title: T('Schließen'), 'aria-label': T('Schließen'), onclick: () => closeSheet() }, Util.icon('i-close'))),
      ...body);
    // Zeigen/Klicken im Blatt nicht als Rahmen nehmen
    sh.addEventListener('pointerdown', e => e.stopPropagation());
    if (old) old.replaceWith(sh); else st.layer.append(sh);
    st.sheet = sh;
    st.layer.classList.add('with-sheet');
    paint();
  }
  function closeSheet() {
    if (!st?.sheet) return false;
    st.seq++;
    st.sheet.remove();
    st.sheet = null;
    st.layer.classList.remove('with-sheet');
    paint();
    return true;
  }

  async function copyText(t) {
    try { await navigator.clipboard.writeText(t); }
    catch {
      const ta = h('textarea', { style: 'position:fixed;left:-9999px' }, t);
      document.body.append(ta); ta.select(); document.execCommand('copy'); ta.remove();
    }
  }
  // Teilen: Handy-App = Teilen-Menü von Android; Browser mit Teilen (Handy) = navigator.share; sonst kopieren
  async function shareText(t) {
    if (!Api.server) {
      try { await Api.invoke('share_text', { text: t }); return; }
      catch (e) { if (!/teilen-fehlt/.test(String(e))) { Ask.alert(I18n.msg(String(e).replace(/^Error:\s*/, ''))); return; } }
    } else if (navigator.share) {
      try { await navigator.share({ text: t }); return; } catch (e) { if (e?.name === 'AbortError') return; }
    }
    await copyText(t);
    Files.toast(T('Kopiert – jetzt in eine andere App einfügen.'));
  }

  function key(e) {
    if (!st || document.querySelector('.ask-back')) return;
    if (e.key === 'Escape') { back(); e.preventDefault(); e.stopPropagation(); return; }
    // im Textfeld normal tippen; sonst Pfeiltasten usw. nicht an den Betrachter (Blättern ist gesperrt)
    if (e.target?.closest?.('textarea, input')) return;
    if (['ArrowLeft', 'ArrowRight', 'Delete', 'f', 'g', 'i', 'r', 'R'].includes(e.key)) { e.preventDefault(); e.stopPropagation(); }
  }

  /// Zurück/Esc: erst das Blatt, dann den Modus schließen; false = nichts offen
  function back() {
    if (!st) return false;
    if (!closeSheet()) stop();
    return true;
  }

  function stop() {
    if (!st) return;
    const s = st;
    st = null;
    removeEventListener('keydown', key, true);
    removeEventListener('resize', paint);
    s.layer.remove();
    s.host.onEnd?.();
  }

  return { start, stop, active, back, redraw: () => paint() };
})();
