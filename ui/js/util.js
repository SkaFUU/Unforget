// Allgemeine Hilfsfunktionen der Oberflaeche (aus Sort My Pictures uebernommen, ohne Speicher)
const Util = (() => {
  const pad = (n, w = 2) => String(n).padStart(w, '0');
  const dayKey = d => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
  // Deutsch 04.11.2026, Englisch 2026-11-04 (eindeutig fuer UK und US)
  const fmtDate = d => I18n.lang === 'en' ? dayKey(d) : `${pad(d.getDate())}.${pad(d.getMonth() + 1)}.${d.getFullYear()}`;
  const fmtDateTime = d => `${fmtDate(d)} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
  // Größen mit dem Dezimalzeichen der Sprache (Deutsch 5,7 MB, Englisch 5.7 MB)
  const dec1 = x => x.toLocaleString(locale(), { minimumFractionDigits: 1, maximumFractionDigits: 1 });
  // unter 1 KB in Byte (17 Byte waren „0 KB“, M11)
  const fmtBytes = b => b > 1e9 ? `${dec1(b / 1e9)} GB` : b > 1e6 ? `${dec1(b / 1e6)} MB` : b >= 1e3 ? `${Math.round(b / 1e3)} KB` : `${Math.max(0, Math.round(b || 0))} B`;
  const fmtDuration = ms => { const s = Math.round(ms / 1000); return s >= 3600 ? `${Math.floor(s / 3600)}:${pad(Math.floor(s / 60) % 60)}:${pad(s % 60)}` : `${Math.floor(s / 60)}:${pad(s % 60)}`; };
  const fmtCoord = (lat, lon) => `${lat.toFixed(5)}, ${lon.toFixed(5)}`;
  const escapeHtml = s => String(s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const locale = () => I18n.lang === 'en' ? 'en-GB' : 'de-AT';

  function debounce(fn, ms) {
    let t;
    return (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); };
  }
  // höchstens alle ms einmal: kurz nach dem ersten Ereignis, dann gebündelt (letzter Stand kommt immer an).
  // Anders als debounce wartet es bei Dauerfeuer (z. B. Einlesen während einer Übertragung) nicht ewig.
  function throttle(fn, ms, first = 150) {
    let t = 0, last = 0, args = null;
    const run = () => { t = 0; last = Date.now(); const a = args; args = null; fn(...a); };
    return (...a) => {
      args = a;
      if (t) return;
      t = setTimeout(run, Math.max(first, last + ms - Date.now()));
    };
  }

  // DOM-Element erzeugen: h('div', { class: 'x', onclick: fn }, kind1, kind2 …)
  function h(tag, attrs = {}, ...kids) {
    const el = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs)) {
      if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
      else if (k === 'class') el.className = v;
      else if (k === 'html') el.innerHTML = v;
      else if (v !== false && v != null) el.setAttribute(k, v === true ? '' : v);
    }
    for (const c of kids.flat(Infinity)) if (c != null && c !== false) el.append(c);
    // Barrierearmut: anklickbare Elemente, die kein Knopf sind, per Tastatur erreichbar (Tab, Enter, Leertaste)
    if (attrs.onclick && !NATIVE.has(tag) && !el.hasAttribute('tabindex')) {
      el.tabIndex = 0;
      if (!el.hasAttribute('role')) el.setAttribute('role', 'button');
      el.addEventListener('keydown', e => {
        if (e.target !== el || (e.key !== 'Enter' && e.key !== ' ')) return;
        e.preventDefault();
        el.click();
      });
    }
    return el;
  }
  const NATIVE = new Set(['button', 'a', 'input', 'select', 'textarea', 'label', 'summary', 'details']);

  // Symbolknopf: h-Kurzform mit Symbol; name = Text für Bildschirmleser und Maus-Hinweis
  const ibtn = (ic, name, onclick, cls = '') => h('button', { class: 'ibtn ' + cls, title: name, 'aria-label': name, onclick }, icon(ic));
  // Knopf mit Symbol und Text
  const btn = (ic, label, onclick, cls = '') => h('button', { class: cls, onclick }, ic ? icon(ic) : null, h('span', {}, label));
  // „nutzt das Internet“ (früher 🌐)
  const online = () => h('span', { class: 'online', title: T('Nutzt das Internet'), 'data-tip': T('Nutzt das Internet'), role: 'img', 'aria-label': T('Nutzt das Internet') }, icon('i-globe'));
  // A8: feste Webadressen (Weiterleitungen unter mt-automation.at/unforget/ – zeigen immer auf die aktuelle Seite, auch
  // nach einem Umzug der Website) und der Quellcode (AGPL-3.0 §13). Englisch: eigene Adressen, sonst Deutsch.
  const WEB = 'https://www.mt-automation.at/unforget/';
  const SOURCE = 'https://github.com/SkaFUU/Unforget';
  const webUrl = page => {
    const en = typeof I18n !== 'undefined' && I18n.lang === 'en';
    const p = { site: '', guide: en ? 'guide' : 'anleitung', terms: en ? 'terms' : 'nutzungsbedingungen', privacy: en ? 'privacy' : 'datenschutz', license: 'lizenz' }[page];
    return page === 'imprint' ? 'https://www.mt-automation.at/impressum.html' : page === 'source' ? SOURCE : page === 'osm' ? 'https://www.openstreetmap.org/copyright' : WEB + (p ?? '');
  };
  // Im Browser (Server) ein neuer Tab; in der App öffnet das System den Browser (open_system prüft die Adresse)
  const openWeb = page => {
    const u = webUrl(page);
    if (Api.server) { window.open(u, '_blank', 'noopener'); return; }
    Api.invoke('open_system', { what: u }).catch(e => Ask.alert(T(String(e))));
  };

  // Hilfe: ⓘ öffnet eine Sprechblase (kein Fenster); Klick daneben, Esc oder erneuter Klick schließt
  let tipEl = null;
  const closeTip = () => { tipEl?.remove(); tipEl = null; };
  function info(text) {
    const b = h('button', { class: 'infob', 'aria-label': T('Erklärung'), 'aria-expanded': 'false', onclick: e => {
      e.stopPropagation(); e.preventDefault();
      if (tipEl && tipEl._for === b) return closeTip();
      closeTip();
      tipEl = h('div', { class: 'tip', role: 'tooltip' }, text);
      tipEl._for = b;
      document.body.append(tipEl);
      const r = b.getBoundingClientRect(), t = tipEl.getBoundingClientRect();
      tipEl.style.left = Math.max(8, Math.min(r.left, innerWidth - t.width - 8)) + 'px';
      tipEl.style.top = (r.bottom + 6 + t.height > innerHeight ? Math.max(8, r.top - t.height - 6) : r.bottom + 6) + 'px';
    } }, icon('i-info'));
    return b;
  }
  addEventListener('mousedown', e => { if (tipEl && !tipEl.contains(e.target) && e.target.closest?.('.infob') !== tipEl._for) closeTip(); }, true);
  // Esc: siehe closeTop() unten (eine Ebene je Druck)
  addEventListener('scroll', closeTip, true);

  // Menü an einem Knopf (PC: unter dem Knopf, Handy: Blatt von unten). items: { ic, label, fn, danger, sub } oder null = Trennlinie.
  // Tastatur: Pfeile, Enter, Esc. Jede Aktion, die es per Rechtsklick gibt, hat so auch einen sichtbaren Weg.
  let menuEl = null, menuBack = null;
  const closeMenu = () => { menuEl?.remove(); menuBack?.remove(); menuEl = menuBack = null; };
  function menu(anchor, items, pos) {
    closeMenu();
    const from = document.activeElement;
    const done = fn => () => { closeMenu(); try { from?.focus?.(); } catch { /* egal */ } fn?.(); };
    menuEl = h('div', { class: 'ctxmenu' + (App.mobile ? ' sheetmenu' : ''), role: 'menu' }, items.filter(x => x !== false && x !== undefined).map(x => x == null ? h('hr')
      : h('button', { class: 'cm-item' + (x.danger ? ' danger' : ''), role: 'menuitem', disabled: !!x.disabled, onclick: done(x.fn) },
        x.ic ? icon(x.ic) : null, h('b', {}, x.label), x.sub ? h('span', { class: 'hint' }, x.sub) : null)));
    if (App.mobile) { menuBack = h('div', { class: 'sheet-back', onclick: closeMenu }); document.body.append(menuBack); }
    document.body.append(menuEl);
    if (!App.mobile) {
      const r = pos ? { left: pos.x, right: pos.x, bottom: pos.y, top: pos.y } : anchor.getBoundingClientRect(), m = menuEl.getBoundingClientRect();
      menuEl.style.left = Math.max(4, Math.min(pos ? r.left : r.right - m.width, innerWidth - m.width - 4)) + 'px';
      menuEl.style.top = (r.bottom + 4 + m.height > innerHeight ? Math.max(4, r.top - m.height - 4) : r.bottom + 4) + 'px';
    }
    menuEl.addEventListener('keydown', e => {
      const bs = [...menuEl.querySelectorAll('button:not(:disabled)')], i = bs.indexOf(document.activeElement);
      if (e.key === 'ArrowDown') { e.preventDefault(); bs[(i + 1) % bs.length]?.focus(); }
      if (e.key === 'ArrowUp') { e.preventDefault(); bs[(i - 1 + bs.length) % bs.length]?.focus(); }
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); done()(); }
    });
    menuEl.querySelector('button:not(:disabled)')?.focus();
  }
  addEventListener('mousedown', e => { if (menuEl && !menuEl.contains(e.target)) closeMenu(); }, true);
  // kurzes Vibrieren beim langen Drücken – nur nach einem echten Tippen (Chrome blockt es sonst mit Warnung, A11)
  const buzz = ms => { try { if (navigator.userActivation?.hasBeenActive !== false) navigator.vibrate?.(ms); } catch { /* egal */ } };

  // ---------- Ebenen: Esc (und am Handy Zurück) schließt immer die oberste (M18, M19, A06) ----------
  // Reihenfolge: Erklär-Blase, Menü, Fenster (.ask-back: wie ein Tippen daneben), eigene Ebenen (layer()).
  // Ein Fenster, das ein Tippen daneben bewusst nicht schließt, bleibt auch bei Esc offen (und behält seine eigene
  // Esc-Behandlung). force (Zurück am Handy): ein solches Fenster trotzdem entfernen.
  const layers = [];
  function layer(el, close) { layers.push({ el, close }); }
  function closeTop(force = false) {
    if (tipEl) { closeTip(); return true; }
    if (menuEl) { closeMenu(); return true; }
    const a = [...document.querySelectorAll('.ask-back')].pop();
    if (a) {
      a.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
      if (document.contains(a) && force) a.remove();
      return !document.contains(a);
    }
    while (layers.length) {
      const l = layers.pop();
      if (document.contains(l.el) && !l.el.hidden) { l.close(); return true; }
    }
    return false;
  }
  addEventListener('keydown', e => {
    if (e.key !== 'Escape' || e.defaultPrevented) return;
    // Eingabefeld im Fenster hat seine eigene Esc-Behandlung (Ask.prompt) – nur, wenn sie nicht gegriffen hat
    if (closeTop()) { e.preventDefault(); e.stopPropagation(); }
  }, true);
  // Ansicht wechselt: Blasen und Menüs zu (A03) – sie gehören zur alten Ansicht und fingen sonst Klicks ab
  function closeFloating() { closeTip(); closeMenu(); tipHide(); }

  // Knopf „⋯ Weitere Aktionen“ mit Menü
  const moreBtn = (items, name, cls = '') => { const b = ibtn('i-more', name || T('Weitere Aktionen'), () => menu(b, typeof items === 'function' ? items() : items), cls); b.setAttribute('aria-haspopup', 'menu'); return b; };

  // Leere Ansicht: Symbol, Titel, ein Satz, höchstens ein Knopf
  const blank = (ic, title, text, action) => h('div', { class: 'blank' }, icon(ic), h('b', {}, title), text ? h('p', {}, text) : null, action || null);
  // Hinweisleiste: eine Zeile; kind '' | 'warn' | 'plain'; actions = Knöpfe (class txt)
  const note = (ic, content, actions = [], kind = '') => h('div', { class: 'note ' + kind, role: 'status' }, ic ? icon(ic) : null, h('div', { class: 'grow' }, content), actions);
  // Name eines Ordners statt Pfad: letzter Teil; der Pfad steht klein darunter bzw. im Hinweis
  const baseName = p => String(p || '').replace(/[\\/]+$/, '').split(/[\\/]/).pop() || String(p || '');

  // Symbolknöpfe ohne Text bekommen ihren Maus-Hinweis als Namen für Bildschirmleser (auch die aus index.html)
  function nameButtons(root) {
    for (const b of root.querySelectorAll?.('button[title]:not([aria-label])') || []) {
      if (!b.textContent.trim() || b.textContent.trim().length <= 2) b.setAttribute('aria-label', b.title);
    }
  }
  addEventListener('DOMContentLoaded', () => {
    nameButtons(document);
    new MutationObserver(ms => { for (const m of ms) for (const n of m.addedNodes) if (n.nodeType === 1) { if (n.matches?.('button[title]:not([aria-label])') && n.textContent.trim().length <= 2) n.setAttribute('aria-label', n.title); nameButtons(n); } })
      .observe(document.body, { childList: true, subtree: true });
  });

  // Icon aus dem SVG-Sprite in index.html
  function icon(name, cls = 'ic') {
    const NS = 'http://www.w3.org/2000/svg';
    const s = document.createElementNS(NS, 'svg');
    s.setAttribute('class', cls);
    const u = document.createElementNS(NS, 'use');
    u.setAttribute('href', '#' + name);
    s.append(u);
    return s;
  }

  // Blatt von unten (Handy): folgt beim Ziehen dem Finger und rastet weich oben oder unten ein.
  // el: das Blatt (position absolut/fixed unten); o.handle(e): beginnt die Beruehrung am Griff?
  // o.peek(): wie viel zugeklappt sichtbar bleibt (px); o.onToggle(open)
  function dragSheet(el, o) {
    let open = false, start = null;
    const closedOff = () => Math.max(0, el.offsetHeight - o.peek());
    const place = y => { el.style.transform = `translateY(${y}px)`; };
    function set(v, anim = true) {
      open = v;
      el.classList.toggle('sheet-noanim', !anim);
      el.classList.toggle('open', v);
      if (!v) el.scrollTop = 0;
      place(v ? 0 : closedOff());
      if (!anim) requestAnimationFrame(() => el.classList.remove('sheet-noanim'));
      o.onToggle?.(v);
    }
    el.addEventListener('touchstart', e => {
      const onHandle = o.handle(e);
      // offen und ganz oben: auch im Inhalt nach unten ziehen klappt zu
      if (!onHandle && !(open && el.scrollTop <= 0)) return;
      start = { y: e.touches[0].clientY, off: open ? 0 : closedOff(), t: Date.now(), moved: false, handle: onHandle };
    }, { passive: true });
    el.addEventListener('touchmove', e => {
      if (!start) return;
      const dy = e.touches[0].clientY - start.y;
      if (!start.moved && !start.handle && dy < 0) { start = null; return; }  // im Inhalt nach oben = scrollen
      if (!start.moved && Math.abs(dy) < 6) return;
      start.moved = true;
      e.preventDefault();
      el.classList.add('sheet-drag');
      place(Math.min(closedOff(), Math.max(0, start.off + dy)));
    }, { passive: false });
    el.addEventListener('touchend', e => {
      if (!start) return;
      const s = start;
      start = null;
      el.classList.remove('sheet-drag');
      if (!s.moved) return;  // nur getippt: der click-Handler entscheidet
      settle(s.off, e.changedTouches[0].clientY - s.y, Date.now() - s.t);
    });
    function settle(off, dy, ms) {
      el._dragAt = Date.now();
      const v = dy / Math.max(1, ms);
      set(v < -0.35 ? true : v > 0.35 ? false : off + dy < closedOff() / 2);
    }
    // von aussen steuern (z. B. nach oben wischen irgendwo auf dem Bild): begin -> move(dy) … -> end(dy)
    let ext = null;
    const outside = {
      begin() { ext = { off: open ? 0 : closedOff(), t: Date.now() }; el.classList.add('sheet-drag'); },
      move(dy) { if (ext) place(Math.min(closedOff(), Math.max(0, ext.off + dy))); },
      end(dy) { if (!ext) return; const x = ext; ext = null; el.classList.remove('sheet-drag'); settle(x.off, dy, Date.now() - x.t); },
    };
    return { set, isOpen: () => open, refresh: () => place(open ? 0 : closedOff()), dragged: () => Date.now() - (el._dragAt || 0) < 400, ...outside };
  }

  // Weich weiterblaettern (Bildansicht, Dokumente): altes Element gleitet hinaus, go() zeigt das neue,
  // das von der Seite hereingleitet. dir 1 = naechstes (nach links wischen). fresh() liefert das neue Element.
  function slideTo(oldEl, dir, go, fresh) {
    const w = innerWidth;
    oldEl.style.transition = 'transform .17s ease-in, opacity .17s';
    oldEl.style.transform = `translateX(${-dir * w}px)`;
    oldEl.style.opacity = '0.4';
    setTimeout(() => {
      go();
      const nb = fresh();
      if (!nb) return;
      nb.style.transition = 'none';
      nb.style.transform = `translateX(${dir * w * 0.4}px)`;
      nb.style.opacity = '0';
      requestAnimationFrame(() => requestAnimationFrame(() => {
        nb.style.transition = 'transform .22s cubic-bezier(.2, .8, .2, 1), opacity .22s';
        nb.style.transform = '';
        nb.style.opacity = '';
        setTimeout(() => { nb.style.transition = ''; }, 260);
      }));
    }, 160);
  }
  // zurueckfedern (kein naechstes Element oder zu wenig gewischt)
  function springBack(el) {
    el.style.transition = 'transform .2s cubic-bezier(.2, .8, .2, 1), opacity .2s';
    el.style.transform = '';
    el.style.opacity = '';
    setTimeout(() => { el.style.transition = ''; }, 220);
  }

  // Kleiner Speicher fuer Bedienkomfort (Kachelgroesse usw.); alles Wichtige liegt in der Datenbank
  const pref = {
    get: (k, d) => { try { const v = localStorage.getItem('unforget.' + k); return v == null ? d : JSON.parse(v); } catch { return d; } },
    set: (k, v) => { try { localStorage.setItem('unforget.' + k, JSON.stringify(v)); } catch { /* egal */ } },
  };

  // ---------- Hinweise ohne Maus (0.4, Restpunkt aus 0.3.x) ----------
  // Ein Hinweis im „title“ erscheint sonst nur beim Darüberfahren mit der Maus. Darum:
  // - Tastatur: bekommt ein Element mit title den Fokus (Tab), zeigt eine Blase den Text;
  // - Tippen: Elemente mit data-tip (reine Angaben wie „noch ohne Text“, Speicheranzeige, ✓) sind fokussierbar und
  //   zeigen den Hinweis beim Antippen; Elemente, die selbst etwas tun (Kacheln), zeigen ihn beim langen Drücken,
  //   wenn sie data-tip tragen.
  // Text: data-tip (wenn gesetzt, sonst title).
  let uiTip = null, tipFor = null, tipTimer = 0;
  function tipShow(el) {
    const text = el.dataset.tip || el.getAttribute('title') || el.dataset.tipTitle;
    if (!text) return;
    tipHide();
    uiTip = document.createElement('div');
    uiTip.className = 'ui-tip';
    uiTip.id = 'uiTip';
    uiTip.setAttribute('role', 'tooltip');
    uiTip.textContent = text;
    document.body.append(uiTip);
    const r = el.getBoundingClientRect(), t = uiTip.getBoundingClientRect();
    const x = Math.max(8, Math.min(innerWidth - t.width - 8, r.left + r.width / 2 - t.width / 2));
    const below = r.bottom + 8 + t.height < innerHeight;
    uiTip.style.left = x + 'px';
    uiTip.style.top = (below ? r.bottom + 6 : Math.max(8, r.top - t.height - 6)) + 'px';
    tipFor = el;
    el.setAttribute('aria-describedby', 'uiTip');
    // der Browser zeigt title sonst zusätzlich: solange die Blase steht, zwischenparken
    if (el.hasAttribute('title')) { el.dataset.tipTitle = el.getAttribute('title'); el.removeAttribute('title'); }
  }
  function tipHide() {
    clearTimeout(tipTimer);
    if (tipFor) {
      tipFor.removeAttribute('aria-describedby');
      if (tipFor.dataset.tipTitle != null) { tipFor.setAttribute('title', tipFor.dataset.tipTitle); delete tipFor.dataset.tipTitle; }
    }
    uiTip?.remove();
    uiTip = tipFor = null;
  }
  let keyNav = false;
  addEventListener('keydown', e => { if (e.key === 'Tab') keyNav = true; if (e.key === 'Escape') tipHide(); }, true);
  addEventListener('pointerdown', () => { keyNav = false; }, true);
  document.addEventListener('focusin', e => {
    const el = e.target;
    if (!(el instanceof Element)) return;
    if (keyNav && (el.hasAttribute('title') || el.dataset.tip)) tipShow(el); else if (tipFor && tipFor !== el) tipHide();
  });
  document.addEventListener('focusout', e => { if (e.target === tipFor) tipHide(); });
  addEventListener('scroll', () => tipHide(), true);
  // Antippen (Angaben) bzw. langes Drücken (Kacheln mit data-tip)
  let lp = 0;
  document.addEventListener('pointerdown', e => {
    clearTimeout(lp);
    const el = e.target.closest?.('[data-tip]');
    if (!el || e.pointerType === 'mouse') return;
    lp = setTimeout(() => { tipShow(el); tipTimer = setTimeout(tipHide, 4000); }, 550);
  });
  ['pointerup', 'pointercancel', 'pointermove'].forEach(t => document.addEventListener(t, e => { if (t !== 'pointermove' || Math.abs(e.movementX) + Math.abs(e.movementY) > 6) clearTimeout(lp); }));
  document.addEventListener('click', e => {
    const el = e.target.closest?.('[data-tip]');
    // 1.2.5: Schaltfläche in einer Angabe mit Hinweis (z. B. „Ändern“ neben dem Ziel) – Klick gehört der Schaltfläche,
    // sonst schluckt stopPropagation ihn und es passiert nichts außer dem Hinweis
    const act = e.target.closest?.('button, a, input, select, textarea, label, [role=button]');
    const own = act && act !== el && el?.contains(act);
    // reine Angabe (keine Schaltfläche): Antippen zeigt den Hinweis
    if (el && el.dataset.tipTap != null && !own) { e.stopPropagation(); if (tipFor === el) tipHide(); else { tipShow(el); clearTimeout(tipTimer); tipTimer = setTimeout(tipHide, 4000); } }
    else if (uiTip && !e.target.closest?.('.ui-tip')) tipHide();
  }, true);
  // Angabe mit Hinweis: fokussierbar, Antippen zeigt ihn (für Elemente ohne eigene Aktion)
  const tipped = (attrs, text) => ({ ...attrs, 'data-tip': text, 'data-tip-tap': '', tabindex: '0', title: text });

  // Versionsabgleich (M08): Hinweise zu gekoppelten Geräten mit älterer bzw. neuerer Unforget-Version.
  // only(p) wählt die Geräte (z. B. nur den PC); Ergebnis: Liste von Hinweis-Elementen (leer = alles gleich)
  async function versionNotes(only = () => true) {
    if (Api.server && App.role === 'member') return [];
    const list = await Api.invoke('peer_versions').catch(() => []);
    return list.filter(p => only(p) && (p.state === 'older' || p.state === 'newer')).map(p => {
      const where = p.role === 'pc' ? T('dem PC „{0}“', p.name) : T('dem Handy „{0}“', p.name);
      const v = p.version ? ` (${p.version})` : '';
      return h('div', { class: 'note warn ver-note' }, icon('i-warn'), h('div', { class: 'grow' },
        p.state === 'older'
          ? [h('b', {}, T('Auf {0} läuft eine ältere Unforget-Version{1} – bitte dort aktualisieren.', where, v)),
            h('div', { class: 'hint' }, T('Bis dahin gehen dort neue Funktionen nicht (z. B. Vorschaubilder und Textdateien in „Dateien“); Sichern und Abgleich laufen weiter.'))]
          : [h('b', {}, T('Auf {0} läuft eine neuere Unforget-Version{1} – bitte hier aktualisieren.', where, v)),
            h('div', { class: 'hint' }, App.mobile && !Api.server ? T('Neue Version aus dem Play Store bzw. von der Unforget-Seite installieren.') : T('Einstellungen › Über › Nach Updates suchen.'))]));
    });
  }
  // 1.2.6 A3: Kasten für die Hinweise in einer Ansicht, die oft neu gezeichnet wird. Er übernimmt sofort die Hinweise
  // des bisherigen Kastens (old, gleicher Schlüssel) und tauscht nur, wenn sich etwas geändert hat – leer und dann
  // gefüllt sprang die Seite bei jedem Neuzeichnen für ein paar Frames
  function versionBox(old, key, only) {
    const vn = h('div', { class: 'ver-notes', 'data-k': key });
    if (old && old.dataset.k === key) vn.append(...old.childNodes);
    const html = els => [...els].map(x => x.outerHTML).join('');
    versionNotes(only).then(n => { if (html(n) !== html(vn.children)) vn.replaceChildren(...n); });
    return vn;
  }

  return { buzz, layer, closeTop, closeFloating, versionNotes, versionBox, tipped, tipShow, tipHide, pad, dayKey, fmtDate, fmtDateTime, fmtBytes, fmtDuration, fmtCoord, escapeHtml, locale, debounce, throttle, h, icon, ibtn, btn, online, webUrl, openWeb, info, blank, note, baseName, menu, moreBtn, closeMenu, pref, dragSheet, slideTo, springBack };
})();
