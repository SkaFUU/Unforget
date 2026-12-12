// 1.1 A5 „Office anzeigen“: Word (docx/odt) als Seite, Excel (xlsx/xls/ods) als Tabelle mit Blatt-Umschalter – nur ansehen.
// Für „Dateien“ (extview.js, fv_office) und „Dokumente“ (docs.js, docs_office). Das HTML macht der Kern (officeview.rs)
// aus einer festen Liste von Tags; hier wird es zusätzlich gegen diese Liste geprüft (alles andere fällt weg).
const OfficeView = (() => {
  const { h } = Util;
  const WORD = ['docx', 'docm', 'odt'], SHEET = ['xlsx', 'xlsm', 'xls', 'ods'];
  const extOf = name => (String(name || '').match(/\.([^.]+)$/)?.[1] || '').toLowerCase();
  const isOffice = name => WORD.includes(extOf(name)) || SHEET.includes(extOf(name));
  const isSheet = name => SHEET.includes(extOf(name));

  // ---------- Word ----------
  const TAGS = new Set(['H1', 'H2', 'H3', 'H4', 'H5', 'H6', 'P', 'B', 'I', 'U', 'S', 'BR', 'UL', 'OL', 'LI', 'TABLE', 'TBODY', 'TR', 'TD', 'IMG', 'SPAN']);
  function clean(root) {
    for (const el of [...root.querySelectorAll('*')]) {
      if (!el.isConnected) continue;
      if (!TAGS.has(el.tagName)) { el.replaceWith(...el.childNodes); continue; }
      for (const a of [...el.attributes]) {
        const n = a.name, v = a.value;
        const ok = (n === 'style' && /^text-align:(center|right|justify)$/.test(v))
          || (n === 'src' && el.tagName === 'IMG' && /^data:image\/(png|jpeg|gif|bmp|webp|svg\+xml);base64,[A-Za-z0-9+/=]+$/.test(v))
          || (n === 'width' && el.tagName === 'IMG' && /^\d{1,4}$/.test(v))
          || (n === 'alt' && el.tagName === 'IMG' && v === '')
          || (n === 'colspan' && el.tagName === 'TD' && /^\d{1,3}$/.test(v))
          || (n === 'class' && /^(e|tab)$/.test(v));
        if (!ok) el.removeAttribute(n);
      }
    }
    return root;
  }
  function doc(d) {
    const tpl = document.createElement('template');
    tpl.innerHTML = d.html || '';
    const page = h('div', { class: 'ov-page' });
    page.append(clean(tpl.content));
    if (!page.textContent.trim() && !page.querySelector('img')) page.append(h('p', { class: 'hint' }, T('Das Dokument ist leer.')));
    const notes = [
      d.cut ? T('Sehr langes Dokument: nur der Anfang wird gezeigt. Ganz über „Öffnen mit …“.') : '',
      // 1.1 A5-K3: fehlende Bilder sagen, warum – der Text bleibt ganz da
      d.skipped_img ? T('{0} Bilder werden hier nicht angezeigt (zu groß oder Format geht nicht). Mit Bildern über „Öffnen mit …“.', d.skipped_img) : '',
    ].filter(Boolean);
    return h('div', { class: 'ov ov-doc' }, notes.length ? h('div', { class: 'ov-note' }, notes.join(' ')) : null, page);
  }

  // ---------- Tabelle ----------
  const colName = n => { let s = ''; n += 1; while (n > 0) { const m = (n - 1) % 26; s = String.fromCharCode(65 + m) + s; n = Math.floor((n - 1) / 26); } return s; };
  const nf = () => new Intl.NumberFormat(I18n.lang === 'de' ? 'de-AT' : 'en-GB', { maximumFractionDigits: 10 });
  function cellText(c, fmt) {
    if (!c) return ['', ''];
    const [t, v] = c;
    if (t === 'n') return [fmt.format(v), 'n'];
    if (t === 'b') return [v ? T('WAHR') : T('FALSCH'), 'b'];
    if (t === 'e') return [String(v), 'e'];
    if (t === 't') return [String(v).replace(/:00$/, ''), 'n'];
    if (t === 'd') {
      const m = String(v).match(/^(\d{4})-(\d\d)-(\d\d)(?:T(\d\d):(\d\d)(?::(\d\d))?)?/);
      if (!m) return [String(v), ''];
      const dt = new Date(+m[1], +m[2] - 1, +m[3], +(m[4] || 0), +(m[5] || 0), +(m[6] || 0));
      const loc = I18n.lang === 'de' ? 'de-AT' : 'en-GB';
      const time = (m[4] && (m[4] !== '00' || m[5] !== '00' || (m[6] && m[6] !== '00')));
      return [time ? dt.toLocaleString(loc, { dateStyle: 'medium', timeStyle: 'short' }) : dt.toLocaleDateString(loc, { dateStyle: 'medium' }), 'n'];
    }
    return [String(v), ''];
  }
  const CHUNK = 200;
  /** s = Ergebnis (sheet), load(i) = Promise auf ein anderes Blatt */
  function sheet(s, load) {
    const fmt = nf();
    const ncol = Math.max(1, ...s.rows.map(r => r.length));
    const box = h('div', { class: 'ov ov-sheet' });
    const scroller = h('div', { class: 'ov-grid', tabindex: '0' });
    const table = h('table', { class: 'ov-table' });
    const head = h('tr', {}, h('th', { class: 'ov-corner' }), ...Array.from({ length: ncol }, (_, k) => h('th', {}, colName(s.col0 + k))));
    const body = h('tbody');
    table.append(h('thead', {}, head), body);
    scroller.append(table);
    let done = 0;
    const more = () => {
      const end = Math.min(s.rows.length, done + CHUNK);
      const frag = document.createDocumentFragment();
      for (let r = done; r < end; r++) {
        const row = s.rows[r];
        const tr = h('tr', {}, h('th', {}, String(s.row0 + r + 1)));
        for (let k = 0; k < ncol; k++) {
          const [txt, cls] = cellText(row[k], fmt);
          const td = document.createElement('td');
          if (cls) td.className = cls;
          td.textContent = txt;
          tr.append(td);
        }
        frag.append(tr);
      }
      body.append(frag);
      done = end;
      if (done >= s.rows.length) io.disconnect();
      else { body.append(sentinel); }
    };
    // weitere Zeilen erst beim Hinscrollen (große Tabellen bleiben flüssig)
    const sentinel = h('tr', { class: 'ov-more' }, h('td', { colspan: String(ncol + 1) }, '…'));
    const io = new IntersectionObserver(es => { if (es.some(e => e.isIntersecting)) { sentinel.remove(); more(); } }, { root: scroller, rootMargin: '600px' });
    more();
    if (done < s.rows.length) io.observe(sentinel);
    if (!s.rows.length) scroller.replaceChildren(h('p', { class: 'hint ov-empty' }, T('Dieses Blatt ist leer.')));
    const tabs = s.names.length > 1 ? h('div', { class: 'ov-tabs', role: 'tablist' }, ...s.names.map((n, i) =>
      h('button', { class: i === s.index ? 'on' : '', role: 'tab', 'aria-selected': String(i === s.index), title: n, onclick: () => {
        if (i === s.index || !load) return;
        box.classList.add('busy');
        load(i).then(r => box.replaceWith(r?.sheet ? sheet(r.sheet, load) : render(r, load))).catch(e => { box.classList.remove('busy'); Ask.alert(I18n.msg(String(e).replace(/^Error:\s*/, ''))); });
      } }, n))) : null;
    const note = s.cut ? h('div', { class: 'ov-note' }, T('Große Tabelle: gezeigt werden {0} von {1} Zeilen und {2} von {3} Spalten. Ganz über „Öffnen mit …“.',
      fmt.format(s.rows.length), fmt.format(s.total_rows), fmt.format(ncol), fmt.format(s.total_cols))) : null;
    box.append(...[note, scroller, tabs].filter(Boolean));
    return box;
  }

  /** Ergebnis von fv_office/docs_office als Element; load(i) holt ein anderes Blatt */
  function render(r, load) {
    if (r?.sheet) return sheet(r.sheet, load);
    if (r?.doc) return doc(r.doc);
    return h('div', { class: 'xv-msg' }, T('Diese Datei lässt sich nicht anzeigen.'));
  }

  // ---------- Wischen in Tabellen (1.1 A5-K4, wie Google Fotos/Files) ----------
  // Beim Berühren merken, ob der Finger in einer waagrecht scrollbaren Tabelle liegt und ob sie am Rand steht.
  // Weiterblättern nur, wenn der Wisch am passenden Rand beginnt (rechts → nächste, links → vorige) und die Tabelle
  // dabei nicht gescrollt hat. Wer die Tabelle bis an den Rand scrollt, blättert mit demselben Wisch nicht weiter.
  function touchInfo(target) {
    const sc = target?.closest?.('.ov-grid, .ov-page table');
    if (!sc) return null;
    const wide = sc.scrollWidth > sc.clientWidth + 1;
    return { sc, wide, sl: sc.scrollLeft, atLeft: sc.scrollLeft <= 1, atRight: sc.scrollLeft + sc.clientWidth >= sc.scrollWidth - 1 };
  }
  /** darf ein waagrechter Wisch um dx zur vorigen/nächsten Datei blättern? (info von touchInfo, null = keine Tabelle) */
  function mayPage(info, dx) {
    if (!info || !info.wide) return true;
    if (Math.abs(info.sc.scrollLeft - info.sl) > 1) return false;
    return dx < 0 ? info.atRight : info.atLeft;
  }

  return { isOffice, isSheet, render, extOf, touchInfo, mayPage };
})();
