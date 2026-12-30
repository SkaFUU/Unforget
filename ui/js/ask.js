// Rueckfragen und Meldungen als eigenes Fenster (statt confirm/alert). Enter = OK, Esc = Abbrechen.
const Ask = (() => {
  const { h } = Util;
  // Barrierearmut: Fenster als Dialog melden, Fokus im Fenster halten und danach zurückgeben
  function modal(back) {
    const box = back.querySelector('.ask');
    // 1.2.2: läge die Server-Ansicht darüber, zuerst zurück zu „Dieses Gerät“ (sonst wäre die Rückfrage verdeckt)
    if (typeof ServerUI !== 'undefined') ServerUI.reveal();
    box?.setAttribute('role', 'dialog');
    box?.setAttribute('aria-modal', 'true');
    const prev = document.activeElement;
    back.addEventListener('keydown', e => {
      if (e.key !== 'Tab') return;
      const f = [...back.querySelectorAll('button, input, select, textarea, [tabindex]')].filter(x => !x.disabled && x.offsetParent !== null && x.tabIndex >= 0);
      if (!f.length) return;
      const first = f[0], last = f[f.length - 1];
      if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus(); }
      else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
    });
    new MutationObserver((_, o) => { if (!document.contains(back)) { o.disconnect(); try { prev?.focus?.(); } catch { /* egal */ } } }).observe(document.body, { childList: true });
  }
  // extra: weitere Knoepfe [{ label, value, danger }] – liefern ihren value; danger: OK-Knopf rot (nur Loeschen/Entfernen)
  function dialog(text, { ok = T('OK'), cancel = T('Abbrechen'), kind = '', extra = [], danger = false } = {}) {
    return new Promise(resolve => {
      const done = v => { back.remove(); removeEventListener('keydown', key, true); resolve(v); };
      const key = e => {
        // zwei Fragen übereinander: nur die oberste nimmt Tasten an
        if ([...document.querySelectorAll('.ask-back')].pop() !== back) return;
        if (e.key === 'Escape') { e.stopPropagation(); e.preventDefault(); done(false); }
        if (e.key === 'Enter') { e.stopPropagation(); e.preventDefault(); done(true); }
      };
      const back = h('div', { class: 'ask-back', onmousedown: e => { if (e.target === back) done(false); } },
        h('div', { class: 'ask ask-fix ' + kind },
          // reiner Text (oft eine Rust-Meldung, Ask.alert(String(e))): übersetzen, bekannte Fehler mit vollem Hinweis
          h('div', { class: 'ask-text' }, typeof text === 'string' ? I18n.msg(text) : text),
          h('div', { class: 'ask-btns' },
            cancel ? h('button', { onclick: () => done(false) }, cancel) : null,
            extra.map(x => h('button', { class: x.danger ? 'primary danger' : '', onclick: () => done(x.value) }, x.label)),
            h('button', { class: danger ? 'primary danger' : 'primary', onclick: () => done(true) }, ok))));
      document.body.append(back);
      modal(back);
      addEventListener('keydown', key, true);
      back.querySelector('.primary').focus();
    });
  }
  // Text abfragen: liefert den Text oder null (Abbrechen)
  // list: id einer <datalist> fuer Vorschlaege (z. B. 'personNames' nur bei Personen)
  // selName: nur den Namen vor der Endung markieren (wie der Explorer beim Umbenennen)
  function prompt(text, value = '', { list = null, ok = null, hint = null, selName = false } = {}) {
    return new Promise(resolve => {
      const inp = h('input', { type: 'text', value, list });
      const done = v => { back.remove(); resolve(v); };
      inp.addEventListener('keydown', e => {
        e.stopPropagation();
        if (e.key === 'Escape') { e.preventDefault(); done(null); }
        if (e.key === 'Enter') { e.preventDefault(); done(inp.value); }
      });
      const back = h('div', { class: 'ask-back', onmousedown: e => { if (e.target === back) done(null); } },
        h('div', { class: 'ask' },
          h('div', { class: 'ask-text' }, text),
          inp,
          hint ? h('p', { class: 'hint' }, hint) : null,
          h('div', { class: 'ask-btns' },
            h('button', { onclick: () => done(null) }, T('Abbrechen')),
            h('button', { class: 'primary', onclick: () => done(inp.value) }, ok || T('OK')))));
      document.body.append(back);
      modal(back);
      inp.focus();
      if (selName) { const d = value.lastIndexOf('.'); inp.setSelectionRange(0, d > 0 ? d : value.length); }
    });
  }
  // Ordner waehlen am Handy: eigene Liste der Unterordner (die Auswahl von Android liefert keine Pfade)
  // 1.2.6: start = aktueller Ordner; fehlt er, beim nächsten vorhandenen Elternordner beginnen
  // device (Server, 1.2.6): Ziel dieses Handys – die beschreibbaren Freigaben seines Eigentümers
  function folder(title = T('Ordner wählen'), start = '', device = '') {
    const dl = path => Api.invoke('dirs_list', device ? { path, device } : { path });
    return new Promise(resolve => {
      const done = v => { back.remove(); resolve(v); };
      const head = h('div', { class: 'fp-path' }), list = h('div', { class: 'fp-list' }), choose = h('button', { class: 'primary', disabled: '' }, T('Diesen Ordner wählen'));
      let cur = '';
      async function go(path) {
        try {
          const d = await dl(path);
          cur = d.path;
          // 1.2.6 F: Server – oben die Freigaben mit Schreibrecht (paths), Anzeige „Freigabe › Unterordner“ (show)
          head.textContent = d.show != null ? (d.show || T('Freigaben')) : d.path.replace(/^\/storage\/emulated\/0/, T('Interner Speicher'));
          choose.disabled = !cur;
          list.replaceChildren(...[
            d.parent != null ? h('button', { class: 'fp-row up', onclick: () => go(d.parent) }, '‹ ' + T('Zurück')) : null,
            ...d.dirs.map((n, i) => h('button', { class: 'fp-row', onclick: () => go(d.paths ? d.paths[i] : d.path.replace(/\/$/, '') + '/' + n) }, Util.icon('i-folders'), n)),
            d.dirs.length ? null : h('div', { class: 'hint fp-none' }, T('Keine Unterordner'))].filter(Boolean));
          list.scrollTop = 0;
        } catch (e) { cur = ''; choose.disabled = true; list.replaceChildren(h('div', { class: 'hint fp-none' }, I18n.msg(String(e)))); }
      }
      choose.onclick = () => done(cur);
      const back = h('div', { class: 'ask-back', onmousedown: e => { if (e.target === back) done(null); } },
        h('div', { class: 'ask fp' },
          h('div', { class: 'ask-text' }, h('b', {}, title)),
          head, list,
          h('div', { class: 'ask-btns' }, h('button', { onclick: () => done(null) }, T('Abbrechen')), choose)));
      document.body.append(back);
      modal(back);
      (async () => {
        let p = String(start || '').replace(/[\\/]+$/, '');
        while (p) {
          const ok = await dl(p).then(() => true, () => false);
          if (ok) return go(p);
          const i = Math.max(p.lastIndexOf('/'), p.lastIndexOf('\\'));
          p = i > 0 ? p.slice(0, i) : '';
        }
        go('');
      })();
    });
  }
  return {
    folder, modal,
    confirm: (text, o) => dialog(text, o),
    // Meldungen kommen oft als Fehler aus Rust (deutsch): hier uebersetzen
    alert: (text, o = {}) => {
      // Meldungen (meist Fehler aus Rust) ins Protokoll – Rust ersetzt Pfade und Namen durch Platzhalter
      if (typeof text === 'string') Api.log('Meldung:', text);
      return dialog(typeof text === 'string' ? I18n.msg(text) : text, { ...o, cancel: null });
    },
    prompt,
  };
})();
