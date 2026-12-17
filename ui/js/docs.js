// Dokumente: Liste oder Kacheln (neueste zuerst), Volltextsuche im Text, Filter nach Art, rechts das gewaehlte Dokument
// mit Angaben (Art, Datum, Betrag, Absender, Fristen – erkannt oder von Hand), Seiten und Text.
// Oben: „Demnächst fällig“ (Fristen) und „Ist das ein Dokument?“ (Fotos, die wie Dokumente aussehen).
// Die Dateien bleiben, wo sie sind (Ordner unter Einstellungen → Dokumente); Unforget liest sie nur.
const Docs = (() => {
  const { h, pref } = Util;
  const STEP = 300;  // so viele Eintraege auf einmal, dann „Weitere zeigen“
  let items = null, counts = null, roots = [], text = '', cur = null, detail = null, page = 0, shown = STEP, seq = 0, dseq = 0;
  let dtype = null;          // Filter nach Art (null = alle, '' = ohne Art)
  let upcoming = [];         // offene Fristen
  let sugg = null;           // Vorschlaege [[id, Punkte] …]; null = Inhaltssuche aus
  let suggOpen = false, suggHidden = false, suggCur = null;
  let selMode = false;       // Rahmen in der Seitenvorschau ziehen
  let region = null;         // { id, page, rect, text, logo, busy }
  let found = null;          // Treffer eines Ausschnitts oder einer gespeicherten Suche
  let rules = [];            // gespeicherte Suchen und Regeln
  const mode = () => pref.get('docMode', 'list');
  const n = x => (x || 0).toLocaleString(Util.locale());
  const sec = () => document.getElementById('v-docs');

  // Farbe und Kurzname je Dateiart (Symbol statt Vorschaubild bei Word/Tabellen)
  const TYPE = { pdf: ['PDF', 'pdf'], docx: ['DOCX', 'word'], docm: ['DOCM', 'word'], odt: ['ODT', 'word'], xlsx: ['XLSX', 'sheet'], xlsm: ['XLSM', 'sheet'], xls: ['XLS', 'sheet'], ods: ['ODS', 'sheet'] };
  const typeOf = d => TYPE[d.ext] || [d.ext.toUpperCase(), 'img'];

  // Arten (Schluessel wie in uf-core/facts.rs) und Fristen
  const KINDS = ['invoice', 'receipt', 'warranty', 'contract', 'authority', 'bank', 'insurance', 'health', 'vehicle', 'other'];
  const kindName = k => ({
    invoice: T('Rechnung'), receipt: T('Kassenbon'), warranty: T('Garantie'), contract: T('Vertrag'), authority: T('Behörde'), bank: T('Bank'),
    insurance: T('Versicherung'), health: T('Gesundheit'), vehicle: T('Fahrzeug'), other: T('Sonstiges'),
  })[k] || k;
  const kindPlural = k => ({
    invoice: T('Rechnungen'), receipt: T('Kassenbons'), warranty: T('Garantien'), contract: T('Verträge'), authority: T('Behörden'), bank: T('Bank'),
    insurance: T('Versicherungen'), health: T('Gesundheit'), vehicle: T('Fahrzeug'), other: T('Sonstiges'), '': T('Ohne Art'),
  })[k] ?? k;
  const DUES = ['pay', 'warranty', 'cancel', 'end'];
  const dueName = k => ({ pay: T('Zahlen bis'), warranty: T('Garantie bis'), cancel: T('Kündigen bis'), end: T('Läuft ab') })[k] || k;
  const CURRENCIES = ['EUR', 'CHF', 'USD', 'GBP'];

  // Betrag: mit Waehrung als Geldbetrag, sonst mit 2 Nachkommastellen
  function money(a, c) {
    if (a == null) return '';
    try { if (c) return new Intl.NumberFormat(Util.locale(), { style: 'currency', currency: c }).format(a); } catch { /* unbekannte Waehrung */ }
    return a.toLocaleString(Util.locale(), { minimumFractionDigits: 2, maximumFractionDigits: 2 }) + (c ? ' ' + c : '');
  }
  const amountText = a => a == null ? '' : a.toLocaleString(Util.locale(), { minimumFractionDigits: 2, maximumFractionDigits: 2, useGrouping: false });
  // "1.234,56", "1234.56", "12" -> Zahl; leer -> null; Unsinn -> undefined
  function parseAmount(s) {
    s = s.trim().replace(/[€$£\s]|EUR|CHF|USD|GBP/gi, '');
    if (!s) return null;
    const i = Math.max(s.lastIndexOf(','), s.lastIndexOf('.'));
    const dec = i >= 0 && s.length - i - 1 <= 2 ? i : -1;
    const int = (dec >= 0 ? s.slice(0, dec) : s).replace(/[.,']/g, '');
    const v = Number(int + (dec >= 0 ? '.' + s.slice(dec + 1) : ''));
    return /^-?\d+$/.test(int) && Number.isFinite(v) ? v : undefined;
  }
  // Tag <-> ms (12 Uhr Ortszeit wie im Kern)
  const dayValue = ms => { if (ms == null) return ''; const d = new Date(ms); return `${d.getFullYear()}-${Util.pad(d.getMonth() + 1)}-${Util.pad(d.getDate())}`; };
  const parseDay = v => { if (!v) return null; const [y, m, d] = v.split('-').map(Number); return new Date(y, m - 1, d, 12).getTime(); };
  // „heute“, „in 5 Tagen“, „seit 3 Tagen“
  function rel(ms) {
    const a = new Date(ms), b = new Date();
    const days = Math.round((new Date(a.getFullYear(), a.getMonth(), a.getDate()) - new Date(b.getFullYear(), b.getMonth(), b.getDate())) / 864e5);
    if (days === 0) return T('heute');
    if (days === 1) return T('morgen');
    if (days === -1) return T('gestern');
    return days > 0 ? T('in {0} Tagen', days) : T('seit {0} Tagen', -days);
  }
  const overdue = ms => ms < parseDay(dayValue(Date.now()));

  function badge(d) {
    const [label, cls] = typeOf(d);
    return h('span', { class: 'tag doc-type', 'data-kind': cls }, label);
  }

  // Vorschaubild oder Symbol (Word/Tabellen, nicht lesbar)
  function thumb(d, cls) {
    const [label, kind] = typeOf(d);
    const icon = h('div', { class: 'doc-icon ' + kind }, h('span', {}, label));
    if (d.thumb < 0) return h('div', { class: cls }, icon);
    // richtig herum wie die Seite selbst (Drehung nur in der Anzeige, display_rot)
    const img = h('img', { 'data-src': Api.thumb(d.id), class: d.rot ? 'r' + d.rot : '', draggable: 'false', onerror: () => img.replaceWith(icon) });
    return h('div', { class: cls }, img);
  }

  // Textstelle mit Treffern (\u0001…\u0002 aus der Suche) sicher als HTML
  const snippetHtml = s => Util.escapeHtml(s).replace(/\u0001/g, '<mark>').replace(/\u0002/g, '</mark>').replace(/\s*\n\s*/g, ' · ');

  // Suchbegriffe im ganzen Text markieren (ohne Gross/Klein, Umlaute wie in der Suche egal)
  const fold = s => s.normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase();
  function markText(body, q) {
    const words = (q.match(/"[^"]+"|\S+/g) || []).map(w => fold(w.replace(/"/g, '').trim())).filter(w => /[\p{L}\p{N}]/u.test(w));
    if (!words.length) return [body];
    // gefaltete Zeichen haben dieselbe Laenge wie das Original, solange je Zeichen ein Grundzeichen bleibt
    const f = [...body].map(c => fold(c) || c);
    const flat = f.join('');
    if (flat.length !== body.length) return [body];
    const hits = [];
    for (const w of words) {
      let i = 0;
      while ((i = flat.indexOf(w, i)) >= 0) { hits.push([i, i + w.length]); i += w.length; }
    }
    hits.sort((a, b) => a[0] - b[0]);
    const out = [];
    let at = 0;
    for (const [a, b] of hits) {
      if (a < at) continue;
      out.push(body.slice(at, a), h('mark', {}, body.slice(a, b)));
      at = b;
    }
    out.push(body.slice(at));
    return out;
  }

  // ---------- Textebene (0.3.0): Text im Bild markieren und kopieren ----------
  // Unsichtbarer Text über der Seite: je Zeile gedreht und auf die Breite gestreckt (Rust: docs_layer – PDF-Text aus
  // PDFium, sonst die Texterkennung). Markieren mit Maus/Finger, Strg+C bzw. Kopieren von Android; Suchtreffer hinterlegt.
  const layers = new Map();  // `${id}:${page}` -> Promise<{ src, lines }>
  const layerData = (id, pg) => {
    const k = id + ':' + pg;
    if (!layers.has(k)) layers.set(k, Api.invoke('docs_layer', { id, page: pg }).catch(() => ({ src: '', lines: [] })));
    return layers.get(k);
  };
  // Kopieren aus der Textebene: je Zeile eine Zeile (die Auswahl allein kennt keine Umbrüche zwischen den Zeilen),
  // über mehrere Seiten (große Ansicht) mit Leerzeile zwischen den Seiten
  const layersIn = host => host?.closest?.('.tl') ? [host.closest('.tl')] : host?.querySelectorAll ? [...host.querySelectorAll('.tl')] : [];
  function selectedText() {
    const sel = getSelection();
    if (!sel.rangeCount || sel.isCollapsed) return null;
    const r = sel.getRangeAt(0);
    const host = r.commonAncestorContainer.nodeType === 1 ? r.commonAncestorContainer : r.commonAncestorContainer.parentElement;
    const pages = layersIn(host).map(layer => [...layer.querySelectorAll(':scope > span')].filter(s => r.intersectsNode(s)).map(s => {
      const x = document.createRange();
      x.selectNodeContents(s);
      if (r.compareBoundaryPoints(Range.START_TO_START, x) > 0) x.setStart(r.startContainer, r.startOffset);
      if (r.compareBoundaryPoints(Range.END_TO_END, x) < 0) x.setEnd(r.endContainer, r.endOffset);
      return x.toString();
    }).filter(Boolean)).filter(p => p.length);
    return pages.length ? pages.map(p => p.join('\n')).join('\n\n') : null;
  }
  document.addEventListener('copy', e => {
    const t = selectedText();
    if (t == null) return;
    e.clipboardData.setData('text/plain', t);
    e.preventDefault();
  });

  // Markieren bleibt in der Textebene: Die ganze Ebene nimmt die Maus an (auch Lücken zwischen den Zeilen und der Rand –
  // dort sucht der Browser die nächste Zeile), und während der Auswahl ist außerhalb des Bereichs (eine Seite bzw. alle
  // Seiten der großen Ansicht) nichts markierbar. Zeigt die Maus neben die Seite, bleibt die Auswahl in der Ebene, statt
  // auf das Bild bzw. die ganze Seite zu springen. (Eine wandernde Abdeckfläche wie „endOfContent“ in pdf.js brach in
  // WebView2 das Ziehen ab – gemessen 2026-11-23.)
  // Mit der Maus (PC, Browser) markiert Unforget selbst: Anfang und Ende rasten an der nächsten Zeile ein (über Text die
  // genaue Stelle, in einer Lücke bzw. neben der Seite Anfang oder Ende der nächsten Zeile in Leserichtung) – das geht
  // auch über mehrere Seiten der großen Ansicht. Doppel-/Dreifachklick (Wort, Zeile) macht der Browser.
  const scopeOf = el => el?.closest?.('.tl-scope') || el?.closest?.('.tl-box');
  let selScope = null, drag = null;
  const textEnd = (s, end) => {
    const w = document.createTreeWalker(s, NodeFilter.SHOW_TEXT);
    let n = w.nextNode(), last = n;
    if (!end) return n ? [n, 0] : [s, 0];
    while (n) { last = n; n = w.nextNode(); }
    return last ? [last, last.length] : [s, s.childNodes.length];
  };
  function caretAt(scope, x, y) {
    const hit = document.elementFromPoint(x, y);
    if (hit?.closest?.('.tl > span') && scope.contains(hit)) {
      const r = document.caretRangeFromPoint?.(x, y);
      if (r && hit.contains(r.startContainer)) return [r.startContainer, r.startOffset];
    }
    // nächste Zeile (senkrecht doppelt gewichtet), dann vor oder hinter ihr – entlang ihrer Richtung (gedrehte Seiten)
    let best = null, bd = Infinity;
    for (const s of scope.querySelectorAll('.tl > span')) {
      const b = s.getBoundingClientRect();
      if (!b.width && !b.height) continue;
      const dx = Math.max(0, b.left - x, x - b.right), dy = Math.max(0, b.top - y, y - b.bottom);
      const d = Math.hypot(dx, dy * 2);
      if (d < bd) { bd = d; best = [s, b]; }
    }
    if (!best) return null;
    // in Zeilenrichtung gerechnet: über/unter der Zeile -> deren Anfang/Ende (die Grenze zur Nachbarzeile),
    // daneben -> Anfang, wenn davor, sonst Ende
    const [s, b] = best;
    const a = (+s.dataset.a || 0) * Math.PI / 180;
    const ux = Math.cos(a), uy = Math.sin(a);
    const px = x - (b.left + b.right) / 2, py = y - (b.top + b.bottom) / 2;
    const t = px * ux + py * uy, n = -px * uy + py * ux;
    const half = (Math.abs(uy) > 0.7 ? b.width : b.height) / 2;
    return textEnd(s, Math.abs(n) > half ? n > 0 : t > 0);
  }
  function autoScroll(scope, y) {
    const sc = scope.closest('.dv-stage, .doc-zoom, #docPane');
    if (!sc) return;
    const r = sc.getBoundingClientRect();
    if (y > r.bottom - 30) sc.scrollTop += 24; else if (y < r.top + 30) sc.scrollTop -= 24;
  }
  // Bereich mit markierbarer Textebene (tl-sel): am PC nur der, in dem zuletzt markiert wurde – so zieht ein Markieren
  // anderswo (z. B. im Text darunter) nie die unsichtbaren Zeilen mit; am Handy sind die Ebenen immer markierbar
  const activate = scope => {
    if (selScope === scope) return;
    selScope?.classList.remove('tl-sel');
    selScope = scope;
    scope?.classList.add('tl-sel');
  };
  function selStart(e) {
    if (e.button > 0) return;
    const layer = e.target.closest?.('.tl');
    // neben der Seite (Vorschau, große Ansicht) angefangen: dann markiert der Zug nichts – nie die ganze Seite
    const around = !layer && e.target.closest?.('.doc-zoom, .dv-stage');
    activate(layer ? scopeOf(layer) : null);
    drag = null;
    if (layer || around) document.documentElement.classList.add('tl-selecting');
  }
  // Maus: eigenes Markieren (einfacher Klick und Ziehen); detail = Klickzahl (2/3 = Wort/Zeile vom Browser)
  function mouseStart(e) {
    if (e.button !== 0 || e.detail > 1 || e.shiftKey || App.mobile) return;
    const layer = e.target.closest?.('.tl');
    const scope = layer && scopeOf(layer);
    // neben der Seite: Auswahl weg, nichts Neues anfangen (sonst markiert der Browser den ganzen Kasten)
    if (!scope) {
      if (e.target.closest?.('.doc-zoom, .dv-stage') && !e.target.closest('button, a, input')) { e.preventDefault(); getSelection().removeAllRanges(); }
      return;
    }
    const a = caretAt(scope, e.clientX, e.clientY);
    if (!a) return;
    e.preventDefault();
    drag = { scope, a, x: e.clientX, y: e.clientY, moved: false };
    getSelection().collapse(a[0], a[1]);
  }
  function selMove(e) {
    if (!drag) return;
    if (!(e.buttons & 1)) { drag = null; return; }
    if (!drag.moved && Math.hypot(e.clientX - drag.x, e.clientY - drag.y) < 3) return;
    drag.moved = true;
    autoScroll(drag.scope, e.clientY);
    const f = caretAt(drag.scope, e.clientX, e.clientY);
    if (f) getSelection().setBaseAndExtent(drag.a[0], drag.a[1], f[0], f[1]);
  }
  // Loslassen: die Sperre außerhalb endet; die Ebene bleibt markierbar (sonst verschwände die Auswahl)
  function selEnd() {
    drag = null;
    if (!App.mobile) document.documentElement.classList.remove('tl-selecting');
  }
  document.addEventListener('pointerdown', selStart, true);
  document.addEventListener('mousedown', mouseStart, true);
  document.addEventListener('mousemove', selMove, true);
  document.addEventListener('pointerup', () => setTimeout(selEnd, 0), true);
  document.addEventListener('pointercancel', () => setTimeout(selEnd, 0), true);
  document.addEventListener('selectionchange', () => {
    if (!App.mobile) return;
    // Handy: Auswahl per langem Drücken und Griffen – solange sie in einer Ebene liegt, ist außerhalb nichts markierbar
    const sel = getSelection();
    const n = sel.anchorNode?.nodeType === 1 ? sel.anchorNode : sel.anchorNode?.parentElement;
    const layer = sel.rangeCount && !sel.isCollapsed ? n?.closest?.('.tl') : null;
    activate(layer ? scopeOf(layer) : null);
    document.documentElement.classList.toggle('tl-selecting', !!layer);
  });

  function attachLayer(box, img, id, pg) {
    const layer = h('div', { class: 'tl' });
    box.classList.add('tl-box');
    box.append(layer);
    let data = null, lastW = 0;
    const draw = () => {
      const W = img.clientWidth;
      if (!data?.lines.length || !W || !img.isConnected) return;
      if (W === lastW && layer.childElementCount) return;
      lastW = W;
      const q = (text || '').trim();
      const spans = data.lines.map(l => h('span', { 'data-a': l.angle, style: `left:${l.cx * 100}%;top:${l.cy * 100}%;font-size:${Math.max(3, l.lh * W * 0.88).toFixed(1)}px` }, ...markText(l.text, q)));
      // absolut gesetzt = Block: beim Kopieren kommt je Zeile ein Zeilenumbruch
      layer.replaceChildren(...spans);
      // erst alle einfügen, dann messen, dann strecken (eine Layout-Runde)
      const nat = spans.map(s => s.offsetWidth || 1);
      spans.forEach((s, i) => { const l = data.lines[i]; s.style.transform = `translate(-50%,-50%) rotate(${l.angle}deg) scaleX(${(l.lw * W / nat[i]).toFixed(4)})`; });
    };
    layerData(id, pg).then(d => { data = d; if (img.complete) draw(); else img.addEventListener('load', draw, { once: true }); });
    if (window.ResizeObserver) new ResizeObserver(() => draw()).observe(img);
    return box;
  }
  // ganzer Text in die Zwischenablage (ohne Seitenvorschübe)
  async function copyAll(d) {
    const t = (d.text || '').replace(/\n?\f\n?/g, '\n\n');
    await copyText(t);
  }
  async function copyText(t) {
    try { await navigator.clipboard.writeText(t); }
    catch {
      const ta = h('textarea', { style: 'position:fixed;left:-9999px' }, t);
      document.body.append(ta); ta.select(); document.execCommand('copy'); ta.remove();
    }
    Files.toast(T('Text kopiert.'));
  }

  const dateText = d => Util.fmtDate(new Date(d.date));
  // Titel aus den Eigenschaften nur zeigen, wenn er mehr sagt als der Dateiname (Scanner schreiben oft den Namen hinein)
  const stem = s => s.replace(/\.[^.]+$/, '').toLowerCase().replace(/[\s_-]+/g, ' ').trim();
  const titleOf = d => d.title && stem(d.title) !== stem(d.name) ? d.title : null;

  async function reload() {
    const my = ++seq;
    const [list, c, r] = await Promise.all([
      (found ? findList() : Api.invoke('docs_list', { text, dtype })).catch(e => { Api.log('docs', String(e)); return []; }),
      Api.invoke('docs_counts').catch(() => null),
      Api.invoke('library_list').catch(() => []),
    ]);
    if (my !== seq) return;
    items = list; counts = c; roots = r.filter(x => x.area === 'documents' || x.area === 'mixed');
    if (cur && !items.some(d => d.id === cur)) cur = null;
    setBadge(c?.due || 0);
    render();
    if (cur) showDetail(cur, true);
  }

  // Fristen und Vorschlaege (nicht bei jedem Tastendruck der Suche)
  async function loadExtras() {
    const [u, s] = await Promise.all([
      Api.invoke('docs_upcoming').catch(() => []),
      Api.invoke('docs_suggest').catch(e => { Api.log('docs', String(e)); return null; }),
    ]);
    upcoming = u; sugg = s;
    rules = await Api.invoke('docs_rules').catch(() => []);
    setBadge(u.length);
    if (App.view === 'docs') render();
  }

  // Zahl offener Fristen an „Dokumente“ in der Seitenleiste
  function setBadge(k) {
    const b = document.querySelector('#nav [data-view="docs"]');
    if (!b) return;
    let el = b.querySelector('.nbadge');
    if (!k) { el?.remove(); return; }
    if (!el) b.append(el = h('span', { class: 'nbadge' }));
    el.textContent = k;
    el.title = T('{0} Fristen demnächst fällig', k);
  }

  function emptyCard() {
    return h('div', { class: 'empty welcome' },
      h('h2', {}, T('Deine Dokumente')),
      h('p', {}, T('Wähle die Ordner mit deinen Rechnungen, Verträgen, Garantiescheinen und anderen Dokumenten – gern auch auf einem Netzlaufwerk. Unforget liest PDF, Word, Excel und Bilder und macht den Text durchsuchbar.')),
      h('p', { class: 'hint' }, T('Die Dateien bleiben, wo sie sind, und werden nur gelesen. Gescannte Seiten und Fotos von Kassenzetteln liest die eingebaute Texterkennung. Alles bleibt auf diesem Gerät.')),
      h('button', { class: 'primary', onclick: addFolder }, T('Dokument-Ordner hinzufügen …')),
      sugg?.length ? h('p', { class: 'hint' }, T('Oder übernimm Fotos, die wie Dokumente aussehen:'), ' ',
        h('button', { onclick: () => { suggOpen = true; render(); } }, T('{0} Vorschläge ansehen', n(sugg.length)))) : null);
  }

  async function addFolder() {
    const p = await Api.pickFolder().catch(() => null);
    if (!p) return;
    try { await Api.invoke('library_add', { path: p, area: 'documents' }); } catch (e) { return Ask.alert(T(String(e))); }
    Files.toast(T('Dokument-Ordner hinzugefügt – die Dokumente werden jetzt eingelesen.'));
    reload();
  }

  function dueChip(d) {
    if (!d.due_at) return null;
    return h('span', { class: 'doc-duechip' + (overdue(d.due_at) ? ' over' : ''), title: rel(d.due_at), 'data-tip': rel(d.due_at) }, dueName(d.due_kind) + ' ' + Util.fmtDate(new Date(d.due_at)));
  }

  function row(d) {
    const on = d.id === cur;
    const open = () => select(d.id);
    const ctx = e => { e.preventDefault(); menu(e.clientX, e.clientY, d.id); };
    const who = d.sender || titleOf(d);
    if (mode() === 'grid') {
      return h('div', { class: 'doc-tile' + (on ? ' on' : ''), 'data-id': d.id, onclick: open, ondblclick: () => openBig(d.id), oncontextmenu: ctx, title: d.name },
        found ? hitCheck(d) : null,
        thumb(d, 'doc-tthumb'),
        h('div', { class: 'doc-tname' }, who || d.name),
        h('div', { class: 'doc-tmeta hint' }, badge(d), ' ', dateText(d), d.amount != null ? h('b', { class: 'doc-amt' }, money(d.amount, d.currency)) : null),
        d.dtype || d.due_at ? h('div', { class: 'doc-tmeta' }, d.dtype ? h('span', { class: 'doc-kind' }, kindName(d.dtype)) : null, dueChip(d)) : null);
    }
    return h('div', { class: 'doc-row' + (on ? ' on' : ''), 'data-id': d.id, onclick: open, ondblclick: () => openBig(d.id), oncontextmenu: ctx },
      found ? hitCheck(d) : null,
      thumb(d, 'doc-rthumb'),
      h('div', { class: 'doc-rmain' },
        h('div', { class: 'doc-rname' }, d.name, titleOf(d) ? h('span', { class: 'hint' }, ' – ' + titleOf(d)) : null),
        d.snippet ? h('div', { class: 'doc-snip', html: snippetHtml(d.snippet) }) : null,
        h('div', { class: 'doc-rmeta hint' }, badge(d), ' ', dateText(d),
          d.dtype ? h('span', { class: 'doc-kind' }, kindName(d.dtype)) : null,
          d.sender ? h('span', { class: 'doc-who' }, d.sender) : null,
          d.amount != null ? h('b', { class: 'doc-amt' }, money(d.amount, d.currency)) : null,
          d.pages ? ' · ' + (d.pages === 1 ? T('1 Seite') : T('{0} Seiten', n(d.pages))) : '',
          ' · ' + Util.fmtBytes(d.size),
          d.needs_ocr ? h('span', { class: 'doc-ocr', title: T('Gescannt oder Foto: die Texterkennung liest es im Hintergrund'), 'data-tip': T('Gescannt oder Foto: die Texterkennung liest es im Hintergrund') }, T('noch ohne Text')) : null,
          dueChip(d))));
  }

  // Filter nach Art (nur Arten, die vorkommen)
  function typeChips() {
    const box = sec().querySelector('#docTypes');
    const t = counts?.types || [];
    if (!counts?.docs || t.length < 2 && !dtype && !rules.length) { box.hidden = true; return; }
    box.hidden = false;
    const cnt = k => t.find(x => x[0] === k)?.[1] || 0;
    const chip = (k, label, c) => h('button', { class: 'chip' + (dtype === k ? ' on' : ''), onclick: () => { dtype = dtype === k ? null : k; found = null; shown = STEP; reload(); } },
      label, h('span', { class: 'n' }, n(c)));
    box.replaceChildren(...[
      h('button', { class: 'chip' + (dtype == null && !found ? ' on' : ''), onclick: () => { dtype = null; found = null; shown = STEP; reload(); } }, T('Alle'), h('span', { class: 'n' }, n(counts.docs))),
      ...KINDS.filter(k => cnt(k) || dtype === k).map(k => chip(k, kindPlural(k), cnt(k))),
      cnt('') || dtype === '' ? chip('', kindPlural(''), cnt('')) : null,
      ...rules.map(r => h('button', { class: 'chip rule' + (found?.ruleId === r.id ? ' on' : ''), title: r.auto ? T('Regel: ordnet auch neue Dokumente zu') : T('Gespeicherte Suche'),
        onclick: () => openRule(r) }, Util.icon(r.auto ? 'i-settings' : 'i-pin'), r.name, h('span', { class: 'n' }, n(r.count))))].filter(Boolean));
  }

  // „Demnächst fällig“: offene Fristen, die naechste zuerst
  function dueCard() {
    return h('div', { class: 'doc-card' },
      h('div', { class: 'doc-chead' }, h('b', {}, T('Demnächst fällig')),
        h('span', { class: 'hint' }, T('Erinnerung vor Zahlungsfristen, Garantie- und Vertragsende'))),
      ...upcoming.slice(0, 8).map(u => h('div', { class: 'doc-due' + (overdue(u.at) ? ' over' : ''), onclick: () => select(u.id), title: u.name },
        h('span', { class: 'doc-dkind' }, dueName(u.kind)),
        h('span', { class: 'doc-dwhen' }, Util.fmtDate(new Date(u.at)), h('span', { class: 'hint' }, ' · ' + rel(u.at))),
        h('span', { class: 'doc-dwho' }, u.sender || titleOf(u) || u.name),
        h('span', { class: 'doc-amt' }, money(u.amount, u.currency)),
        h('button', { class: 'small', title: T('Erledigt – nicht mehr erinnern'), onclick: async e => {
          e.stopPropagation();
          await Api.invoke('docs_due_done', { id: u.id, kind: u.kind, done: true }).catch(err => Ask.alert(String(err)));
          Files.toast(T('Erledigt.'));
          await loadExtras();
          reload();
        } }, '✓ ' + T('Erledigt')))),
      upcoming.length > 8 ? h('div', { class: 'hint' }, T('… und {0} weitere', upcoming.length - 8)) : null);
  }

  // „Ist das ein Dokument?“: ein paar Vorschaubilder, Ansehen oder spaeter
  function suggCard() {
    return h('div', { class: 'doc-card' },
      h('div', { class: 'doc-chead' }, h('b', {}, T('Ist das ein Dokument?')),
        h('span', { class: 'hint' }, T('{0} Fotos sehen aus wie Dokumente – Kassenzettel, Briefe, Formulare.', n(sugg.length)))),
      h('div', { class: 'doc-sstrip', onclick: () => { suggOpen = true; render(); } }, ...sugg.slice(0, 10).map(([id]) => h('img', { 'data-src': Api.thumb(id), draggable: 'false' }))),
      h('div', { class: 'row' },
        h('button', { class: 'primary', onclick: () => { suggOpen = true; render(); } }, T('Ansehen')),
        h('button', { onclick: () => { suggHidden = true; render(); } }, T('Später'))));
  }

  // Vorschlaege beantworten (eins nach dem anderen oder alle uebrigen ablehnen)
  async function answer(ids, accept) {
    try { await Api.invoke('docs_pick', { ids, accept }); } catch (e) { return Ask.alert(T(String(e))); }
    sugg = sugg.filter(([id]) => !ids.includes(id));
    if (ids.includes(suggCur)) suggCur = sugg.find(([id]) => !ids.includes(id))?.[0] ?? null;
    if (accept) Files.toast(ids.length === 1 ? T('In die Dokumente übernommen – der Text wird gelesen.') : T('{0} Fotos in die Dokumente übernommen.', ids.length));
    if (!sugg.length) suggOpen = false;
    render();
    if (!accept && ids.length > 1) Files.toast(T('{0} Fotos werden nicht mehr vorgeschlagen.', ids.length));
  }

  function suggView(box) {
    box.className = 'scroll doc-sugg';
    const tiles = sugg.slice(0, shown).map(([id]) => h('div', { class: 'doc-stile' + (id === suggCur ? ' on' : ''), 'data-id': id },
      h('img', { 'data-src': Api.thumb(id), draggable: 'false', onclick: () => { suggCur = id; render(); } }),
      h('div', { class: 'row' },
        h('button', { class: 'small', onclick: () => answer([id], true) }, '✓ ' + T('Dokument')),
        h('button', { class: 'small', onclick: () => answer([id], false) }, T('Kein Dokument')))));
    box.replaceChildren(
      h('div', { class: 'doc-shead' },
        h('div', {}, h('b', {}, T('Fotos, die wie Dokumente aussehen')),
          h('p', { class: 'hint' }, T('Übernommene Fotos ziehen zu den Dokumenten um: Sie verschwinden aus der Zeitleiste, die Datei bleibt, wo sie ist, und ihr Text wird gelesen. Das kannst du beim Dokument jederzeit zurücknehmen.'))),
        h('div', { class: 'row' },
          h('button', { onclick: async () => { if (await Ask.confirm(T('Die übrigen {0} Vorschläge ablehnen? Sie werden nicht mehr vorgeschlagen.', n(sugg.length)))) answer(sugg.map(s => s[0]), false); } }, T('Übrige ablehnen')),
          h('button', { class: 'primary', onclick: () => { suggOpen = false; suggCur = null; reload(); } }, T('Fertig')))),
      h('div', { class: 'doc-sgrid' }, ...tiles),
      sugg.length > shown ? h('button', { class: 'more', onclick: () => { shown += STEP; render(); } }, T('Weitere zeigen ({0})', n(sugg.length - shown))) : null);
    // rechts gross
    const pane = sec().querySelector('#docPane');
    if (!suggCur) { pane.hidden = true; return; }
    pane.hidden = false;
    pane.replaceChildren(
      h('div', { class: 'doc-phead' }, h('div', { class: 'doc-ptitle' }, h('b', {}, T('Ist das ein Dokument?'))),
        h('button', { class: 'x', title: T('Schließen (Esc)'), onclick: () => { suggCur = null; render(); } }, Util.icon('i-close'))),
      h('div', { class: 'row doc-acts' },
        h('button', { class: 'primary', onclick: () => answer([suggCur], true) }, T('Ja, Dokument')),
        h('button', { onclick: () => answer([suggCur], false) }, T('Nein, Foto')),
        h('div', { class: 'grow' }),
        h('button', { title: T('Nach links drehen'), onclick: () => rotate(suggCur, false) }, Util.icon('i-rotl')),
        h('button', { title: T('Nach rechts drehen'), onclick: () => rotate(suggCur, true) }, Util.icon('i-rotr'))),
      h('div', { class: 'doc-preview' }, h('img', { src: Api.view(suggCur), draggable: 'false' })));
  }

  function render() {
    const s = sec();
    if (!items || App.view !== 'docs') return;
    const box = s.querySelector('#docList');
    typeChips();
    s.querySelector('#docCount').textContent = text || found
      ? T('{0} Treffer', n(items.length))
      : items.length ? T('{0} Dokumente', n(items.length)) : '';
    s.querySelectorAll('#docMode button').forEach(b => b.classList.toggle('on', b.dataset.m === mode()));
    if (suggOpen && sugg?.length) return suggView(box);
    if (!roots.length && !items.length) {
      box.className = 'scroll';
      box.replaceChildren(emptyCard());
      s.querySelector('#docPane').hidden = true;
      return;
    }
    box.className = 'scroll ' + (mode() === 'grid' ? 'doc-grid' : 'doc-list');
    const st = box.scrollTop;
    const top = [];
    if (found) top.push(foundCard());
    else if (!text && dtype == null) {
      if (upcoming.length) top.push(dueCard());
      if (sugg?.length && !suggHidden) top.push(suggCard());
    }
    const kids = [...top, ...items.slice(0, shown).map(row)];
    if (!items.length) {
      // über Karten (Suchtreffer, Fristen, Vorschläge) inline, sonst würde die Ebene ihre Knöpfe verdecken
      kids.push(h('div', { class: top.length ? 'empty inline' : 'empty' }, h('p', {}, found ? T('Keine Dokumente gefunden.') : text ? T('Nichts gefunden für „{0}“.', text) : dtype != null ? T('Keine Dokumente dieser Art.') : T('Noch keine Dokumente eingelesen.')),
        text || dtype != null ? null : h('p', { class: 'hint' }, Status.text())));
    }
    if (items.length > shown) kids.push(h('button', { class: 'more', onclick: () => { shown += STEP; render(); } }, T('Weitere zeigen ({0})', n(items.length - shown))));
    box.replaceChildren(...kids.flat(Infinity).filter(x => x != null && x !== false));
    box.scrollTop = st;
    s.querySelector('#docPane').hidden = !cur || App.mobile;
    if (cur && detail?.id === cur) renderDetail();
  }

  function select(id) {
    if (cur === id) return;
    cur = id;
    page = 0;
    pzoom = 1;
    selMode = false;
    if (region?.id !== id) region = null;
    sec().querySelectorAll('#docList [data-id]').forEach(e => e.classList.toggle('on', +e.dataset.id === id));
    showDetail(id);
  }

  async function showDetail(id, keepPage) {
    const my = ++dseq;
    const d = await Api.invoke('docs_detail', { id }).catch(e => { Api.log('docs', String(e)); return null; });
    if (my !== dseq || !d) return;
    // Seite nur behalten, wenn dasselbe Dokument schon zu sehen war (sonst die Seite mit dem Treffer)
    const same = keepPage && detail?.id === d.id;
    detail = d;
    if (!same) {
      // bei einer Suche gleich die Seite mit dem ersten Treffer zeigen
      const parts = d.text.split('\f');
      const hit = text ? parts.findIndex(p => markText(p, text).length > 1) : -1;
      page = hit > 0 && d.pages && hit < d.pages ? hit : 0;
    }
    renderDetail();
  }

  // nach einer Korrektur: Details, Liste und Fristen neu
  async function refresh() {
    await Promise.all([showDetail(cur, true), loadExtras()]);
    reload();
  }

  // ---------- Nach Ausschnitt finden und ordnen ----------
  // Fotos: drehen (verlustfrei, wie in der Bildansicht), nur das Dokument zeigen, als Kopie speichern
  const scanInfo = new Map();   // id -> true (Blatt erkannt) | false | null (wird gerechnet)
  const shownImg = new Set();
  async function rotate(id, cw) {
    try { await Api.invoke('edit_rotate', { id, cw }); } catch (e) { return Ask.alert(T(String(e))); }
    Api.bump(id);
    scanInfo.delete(id);
    if (region?.id === id) region = null;
    Api.invoke('index_start').catch(() => {});
    if (suggOpen) render(); else refresh();
  }
  function imgBar(d) {
    const on = App.settings.docScan !== false;
    shownImg.add(d.id);
    const sc = scanInfo.get(d.id);
    if (sc === undefined && on) {
      scanInfo.set(d.id, null);
      Api.invoke('docs_scan', { id: d.id }).then(v => { scanInfo.set(d.id, v); if (v) Api.bump(d.id); if (detail?.id === d.id) renderDetail(); }).catch(() => scanInfo.set(d.id, false));
    }
    return [
      d.rots?.[0] ? h('button', { title: T('Die Drehung in die Datei schreiben – sonst dreht Unforget nur die Anzeige'), onclick: () => saveTurn(d) }, T('Drehung in Datei speichern …')) : null,
      h('label', { class: 'opt', title: T('Zeigt bei Fotos von Dokumenten nur das Blatt – gerade gezogen, ohne Tisch und Hintergrund. Das Foto selbst bleibt unverändert.') },
        h('input', { type: 'checkbox', checked: on, onchange: async e => {
          await SettingsView.set('docScan', e.target.checked);
          scanInfo.clear();
          shownImg.forEach(id => Api.bump(id));
          region = null;
          renderDetail();
        } }), T('Nur das Dokument')),
      Util.info(T('Zeigt bei Fotos von Dokumenten nur das Blatt – gerade gezogen, ohne Tisch und Hintergrund. Das Foto selbst bleibt unverändert.')),
      on && sc ? h('button', { title: T('Das gerade gezogene Dokument als neue Datei neben das Foto legen – das Foto bleibt'), onclick: async () => {
        try { const p = await Api.invoke('docs_scan_copy', { id: d.id }); Files.toast(T('Als Kopie gespeichert: {0}', p.split(/[\\/]/).pop())); } catch (e) { Ask.alert(T(String(e))); }
      } }, T('Als Kopie speichern')) : null,
      on && sc === false ? h('span', { class: 'hint' }, T('kein Blatt erkannt – ganzes Foto')) : null];
  }
  // Drehen (nur die Anzeige, die Datei bleibt): Seite pg um 90° weiter; von Hand geht vor der automatischen Lage
  const forget = id => { Api.bump(id); for (const k of [...layers.keys()]) if (k.startsWith(id + ':')) layers.delete(k); };
  async function turn(d, pg, cw) {
    const deg = ((d.rots?.[pg] || 0) + (cw ? 90 : 270)) % 360;
    try { await Api.invoke('docs_rotate', { id: d.id, page: pg, deg }); } catch (e) { return Ask.alert(T(String(e))); }
    forget(d.id);
    if (mv && !mv.root.hidden) mv.root.dataset.id = '';
    refresh();
  }
  // auf ausdrücklichen Wunsch die Drehung in die Datei (nur Bilder; verlustfrei, Sicherung im Papierkorb)
  async function saveTurn(d) {
    if (!await Ask.confirm(h('div', {}, h('b', {}, T('Drehung in die Datei speichern?')),
      h('p', { class: 'hint' }, T('Unforget dreht das Dokument sonst nur in der Anzeige. Gespeichert wird nur die Ausrichtung – ohne Qualitätsverlust; eine Sicherung des Originals kommt in den Papierkorb von Unforget. Die Datei ändert sich dadurch und wird beim nächsten Abgleich neu gesichert bzw. übertragen.'))),
      { ok: T('In Datei speichern') })) return;
    try { await Api.invoke('docs_rotate_save', { id: d.id }); } catch (e) { return Ask.alert(T(String(e))); }
    forget(d.id);
    scanInfo.delete(d.id);
    Api.invoke('index_start').catch(() => {});
    Files.toast(T('Drehung gespeichert.'));
    refresh();
  }
  const turnBtns = (d, pg) => [
    h('button', { title: T('Nach links drehen (nur die Anzeige)'), onclick: () => turn(d, typeof pg === 'function' ? pg() : pg, false) }, Util.icon('i-rotl')),
    h('button', { title: T('Nach rechts drehen (nur die Anzeige)'), onclick: () => turn(d, typeof pg === 'function' ? pg() : pg, true) }, Util.icon('i-rotr'))];
  const cropBar = (d, img) => h('div', { class: 'doc-cropbar' }, turnBtns(d, page),
    // Lupe: nur über das Symbol, Doppelklick oder Strg+Mausrad (ein einfacher Klick markiert bzw. tut nichts)
    h('button', { class: 'pz-btn', title: pzoom > 1.01 ? T('Verkleinern (Doppelklick, Strg+Mausrad)') : T('Vergrößern (Doppelklick, Strg+Mausrad)'),
      'aria-label': T('Vergrößern'), onclick: e => { const z = e.currentTarget.closest('.doc-preview')?.querySelector('.doc-zoom'); if (z) zoomTo(z, pzoom > 1.01 ? 1 : 2); } }, Util.icon(pzoom > 1.01 ? 'i-zoomout' : 'i-zoom')),
    h('button', { title: T('Große Ansicht (Doppelklick in der Liste, Enter)'), 'aria-label': T('Große Ansicht'), onclick: () => openBig(d.id) }, Util.icon('i-expand')),
    h('div', { class: 'grow' }),
    h('button', { class: selMode ? 'on' : '', title: T('Rahmen um ein Logo oder einen Namen ziehen und alle Dokumente damit finden'),
      onclick: () => { selMode = !selMode; renderDetail(); } }, selMode ? T('Rahmen ziehen … (abbrechen)') : T('Ausschnitt suchen')),
    Util.info(T('Rahmen um ein Logo oder einen Namen ziehen und alle Dokumente damit finden')),
    // Fotos: „Drehung speichern“ und „Nur das Dokument“ in eigener Zeile darunter
    img ? h('div', { class: 'doc-cropopts' }, imgBar(d)) : null);

  // ---------- Zoom (Vorschau am PC und große Ansicht) ----------
  // Vorschau: Kasten .doc-zoom mit --z; die Seite ist bei 1 so groß wie bisher (Breite bzw. 70 % der Höhe)
  let pzoom = 1;
  const ZMAX = 5;
  function zoomTo(box, z, at) {
    z = Math.max(1, Math.min(ZMAX, z));
    const z0 = +box.style.getPropertyValue('--z') || 1;
    if (Math.abs(z - z0) < 0.001) return;
    const r = box.getBoundingClientRect();
    const ax = at ? at.clientX - r.left : box.clientWidth / 2, ay = at ? at.clientY - r.top : box.clientHeight / 2;
    const px = box.scrollLeft + ax, py = box.scrollTop + ay;
    box.style.setProperty('--z', z);
    box.classList.toggle('zoomed', z > 1.01);
    if (box.classList.contains('doc-zoom')) {
      pzoom = z;
      const b = box.closest('.doc-preview')?.querySelector('.pz-btn');
      if (b) { b.replaceChildren(Util.icon(z > 1.01 ? 'i-zoomout' : 'i-zoom')); b.title = z > 1.01 ? T('Verkleinern (Doppelklick, Strg+Mausrad)') : T('Vergrößern (Doppelklick, Strg+Mausrad)'); }
    } else if (mv) { mv.zoom = z; mvZoomLabel(); }
    // der Punkt unter der Maus bleibt, wo er ist
    const k = z / z0;
    box.scrollLeft = px * k - ax;
    box.scrollTop = py * k - ay;
  }
  // Strg+Mausrad und Doppelklick (nicht auf Text – dort markiert der Doppelklick ein Wort)
  function zoomable(box, dbl = 2.5) {
    box.addEventListener('wheel', e => {
      if (!e.ctrlKey) return;
      e.preventDefault();
      zoomTo(box, (+box.style.getPropertyValue('--z') || 1) * Math.exp(-e.deltaY * 0.0015), e);
    }, { passive: false });
    box.addEventListener('dblclick', e => {
      if (e.target.closest('.tl > span') || e.target.closest('button')) return;
      getSelection().removeAllRanges();
      zoomTo(box, (+box.style.getPropertyValue('--z') || 1) > 1.01 ? 1 : dbl, e);
    });
    return box;
  }
  function zoomBox(inner, img) {
    const box = h('div', { class: 'doc-zoom' }, inner);
    box.style.setProperty('--z', pzoom);
    box.classList.toggle('zoomed', pzoom > 1.01);
    const ar = () => { if (img.naturalWidth) box.style.setProperty('--ar', img.naturalWidth / img.naturalHeight); };
    img.complete ? ar() : img.addEventListener('load', ar, { once: true });
    return zoomable(box);
  }

  // Bild mit Rahmen: im Auswahl-Modus zieht man ihn mit der Maus
  function selectable(img, d) {
    const wrap = h('div', { class: 'doc-crop' + (selMode ? ' on' : '') }, img);
    const place = (el, r) => { el.style.cssText = `left:${r[0] * 100}%;top:${r[1] * 100}%;width:${r[2] * 100}%;height:${r[3] * 100}%`; };
    if (region && region.id === d.id && region.page === page) {
      const b = h('div', { class: 'doc-cropbox' });
      place(b, region.rect);
      wrap.append(b);
    }
    if (!selMode) return attachLayer(wrap, img, d.id, page);
    let start = null, box = null;
    const pos = e => { const r = img.getBoundingClientRect(); return [Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)), Math.min(1, Math.max(0, (e.clientY - r.top) / r.height))]; };
    const rectOf = (a, b) => [Math.min(a[0], b[0]), Math.min(a[1], b[1]), Math.abs(a[0] - b[0]), Math.abs(a[1] - b[1])];
    wrap.addEventListener('pointerdown', e => {
      e.preventDefault();
      start = pos(e);
      wrap.querySelectorAll('.doc-cropbox').forEach(x => x.remove());
      box = h('div', { class: 'doc-cropbox' });
      wrap.append(box);
      place(box, [start[0], start[1], 0, 0]);
      try { wrap.setPointerCapture(e.pointerId); } catch { /* ohne Erfassung geht es auch */ }
    });
    wrap.addEventListener('pointermove', e => { if (start) place(box, rectOf(start, pos(e))); });
    wrap.addEventListener('pointerup', e => {
      if (!start) return;
      const r = rectOf(start, pos(e));
      start = null;
      if (r[2] < 0.015 || r[3] < 0.008) { box.remove(); return; }
      selMode = false;
      readRegion(d.id, page, r);
    });
    return wrap;
  }

  async function readRegion(id, pg, rect) {
    region = { id, page: pg, rect, text: '', logo: false, busy: true };
    renderDetail();
    const r = await Api.invoke('docs_region', { id, page: pg, rect }).catch(e => { Ask.alert(T(String(e))); return null; });
    if (region?.id !== id || region.rect !== rect) return;
    if (!r) { region = null; renderDetail(); return; }
    region = { ...region, ...r, busy: false };
    renderDetail();
  }

  function regionBox(d) {
    if (!region || region.id !== d.id) return null;
    if (region.busy) return h('div', { class: 'doc-region hint' }, T('Lese den Ausschnitt …'));
    const inp = h('input', { type: 'text', value: region.text, placeholder: T('Kein Text erkannt – hier eingeben oder nach dem Logo suchen'), oninput: e => { region.text = e.target.value; btn.disabled = e.target.value.trim().length < 3; } });
    const btn = h('button', { class: 'primary', disabled: region.text.trim().length < 3, onclick: findText }, T('Mit diesem Text suchen'));
    return h('div', { class: 'doc-region' }, inp,
      h('div', { class: 'row' }, btn,
        region.logo ? h('button', { onclick: findLogo, title: T('Findet Dokumente mit ähnlichem Bild oben auf der ersten Seite') }, T('Ähnliches Logo suchen')) : null,
        h('button', { class: 'x', title: T('Ausschnitt verwerfen'), onclick: () => { region = null; renderDetail(); } }, Util.icon('i-close'))));
  }

  // Absender-Vorschlag: „Firma · Strasse · Ort“ -> Firma
  const firstPart = s => s.split(/[·|•]/)[0].trim().slice(0, 60);

  function setFound(f) {
    found = { sender: '', kind: '', name: '', auto: false, off: new Set(), pending: 0, ...f };
    shown = STEP;
    const b = sec().querySelector('#docList');
    if (b) b.scrollTop = 0;
    reload();
  }
  const findText = () => setFound({ type: 'text', text: region.text.trim(), label: '„' + region.text.trim() + '“', sender: firstPart(region.text), name: firstPart(region.text).slice(0, 40) });
  const findLogo = () => setFound({ type: 'logo', doc: region.id, page: region.page, rect: region.rect, label: T('diesem Logo'), sender: detail?.sender || '', name: detail?.sender || '' });
  function openRule(r) {
    if (found?.ruleId === r.id) { found = null; reload(); return; }
    setFound({ type: 'rule', ruleId: r.id, rule: r, label: '„' + r.name + '“' });
  }

  // Treffer holen: Text, Logo oder gespeicherte Suche
  async function findList() {
    const f = found;
    if (f.type === 'text') return Api.invoke('docs_find_text', { text: f.text });
    if (f.type === 'rule') return Api.invoke('docs_rule_hits', { id: f.ruleId });
    const r = await Api.invoke('docs_find_logo', { id: f.doc, page: f.page, rect: f.rect });
    f.pending = r.pending;
    return r.items;
  }

  function hitCheck(d) {
    return h('input', { type: 'checkbox', class: 'doc-hit', checked: !found.off.has(d.id), title: T('Beim Zuordnen mitnehmen'), onclick: e => e.stopPropagation(),
      onchange: e => { if (e.target.checked) found.off.delete(d.id); else found.off.add(d.id); } });
  }

  async function applyFound() {
    const ids = items.map(d => d.id).filter(id => !found.off.has(id));
    const sender = found.sender.trim() || null, kind = found.kind || null;
    if (!ids.length || (!sender && !kind)) return Ask.alert(T('Bitte Absender oder Art angeben und mindestens ein Dokument anhaken.'));
    const what = [sender ? T('Absender „{0}“', sender) : null, kind ? T('Art „{0}“', kindName(kind)) : null].filter(Boolean).join(', ');
    if (!await Ask.confirm(T('{0} Dokumenten {1} geben?\n\nDas gilt wie eine Korrektur von Hand und lässt sich beim Dokument zurücksetzen. Die Dateien bleiben unverändert.', n(ids.length), what))) return;
    try { await Api.invoke('docs_apply', { ids, sender, dtype: kind }); } catch (e) { return Ask.alert(T(String(e))); }
    Files.toast(T('{0} Dokumente zugeordnet.', n(ids.length)));
    await reload();
  }

  async function saveFound() {
    const f = found;
    const name = f.name.trim();
    if (!name) return Ask.alert(T('Bitte einen Namen eingeben.'));
    const sender = f.auto ? f.sender.trim() || null : null, dtype2 = f.auto ? f.kind || null : null;
    if (f.auto && !sender && !dtype2) return Ask.alert(T('Für eine Regel bitte Absender oder Art angeben.'));
    try {
      const id = await Api.invoke('docs_rule_add', { rule: { name, kind: f.type, text: f.type === 'text' ? f.text : null, sender, dtype: dtype2, auto: f.auto }, doc: f.doc ?? null, page: f.page ?? null, rect: f.rect ?? null });
      Files.toast(f.auto ? T('Regel gespeichert – sie gilt auch für neue Dokumente.') : T('Suche gespeichert.'));
      await loadExtras();
      const r = rules.find(x => x.id === id);
      if (r) setFound({ type: 'rule', ruleId: id, rule: r, label: '„' + r.name + '“' });
    } catch (e) { Ask.alert(T(String(e))); }
  }

  async function deleteRule(r) {
    if (!await Ask.confirm(r.auto ? T('Regel „{0}“ löschen? Die Angaben werden wieder wie erkannt ausgewertet; deine Korrekturen bleiben.', r.name) : T('Gespeicherte Suche „{0}“ löschen?', r.name), { ok: T('Löschen'), danger: true })) return;
    await Api.invoke('docs_rule_delete', { id: r.id }).catch(e => Ask.alert(String(e)));
    found = null;
    await loadExtras();
    reload();
  }

  // Karte ueber den Treffern: zuordnen, merken
  function foundCard() {
    const f = found;
    const kind = h('select', { onchange: e => { f.kind = e.target.value; } }, h('option', { value: '' }, T('Art nicht ändern')), KINDS.map(k => h('option', { value: k, selected: f.kind === k }, kindName(k))));
    const inp = (key, ph2) => h('input', { type: 'text', value: f[key], placeholder: ph2, oninput: e => { f[key] = e.target.value; } });
    return h('div', { class: 'doc-card doc-found' },
      h('div', { class: 'doc-chead' }, h('b', {}, T('{0} Dokumente mit {1}', n(items.length), f.label)), h('div', { class: 'grow' }),
        h('button', { class: 'x', title: T('Treffer schließen'), onclick: () => { found = null; shown = STEP; reload(); } }, Util.icon('i-close'))),
      f.pending ? h('div', { class: 'hint' }, T('{0} Dokumente sind für die Logo-Suche noch nicht vorbereitet – das läuft im Hintergrund nach den Regeln unter „Einlesen“.', n(f.pending))) : null,
      f.type === 'logo' ? h('div', { class: 'hint' }, T('Ähnlichkeit nach Bild: bitte die Treffer ansehen und falsche abhaken.')) : null,
      h('div', { class: 'doc-frow' }, inp('sender', T('Absender')), kind, h('button', { onclick: applyFound }, T('Angehakten zuordnen'))),
      f.type === 'rule'
        ? h('div', { class: 'doc-frow' }, f.rule.auto ? h('span', { class: 'hint' }, T('Regel: {0}', [f.rule.sender, f.rule.dtype ? kindName(f.rule.dtype) : null].filter(Boolean).join(', '))) : null,
          h('button', { onclick: () => deleteRule(f.rule) }, f.rule.auto ? T('Regel löschen') : T('Suche löschen')))
        : h('div', { class: 'doc-frow' }, inp('name', T('Name der Suche')),
          h('label', { class: 'opt', title: T('Neue Dokumente mit diesem Ausschnitt bekommen automatisch den Absender und die Art von oben. Deine Korrekturen haben Vorrang.') },
            h('input', { type: 'checkbox', checked: f.auto, onchange: e => { f.auto = e.target.checked; } }), T('Auch neue Dokumente so zuordnen')),
          Util.info(T('Neue Dokumente mit diesem Ausschnitt bekommen automatisch den Absender und die Art von oben. Deine Korrekturen haben Vorrang.')),
          h('button', { onclick: saveFound }, T('Merken'))));
  }

  // Angaben: Art, Datum, Betrag, Absender, Fristen – erkannt oder von Hand (von Hand hat Vorrang, ↺ = wieder wie erkannt)
  function factsBox(d) {
    const user = d.user || {};
    const mine = k => Object.prototype.hasOwnProperty.call(user, k);
    const save = async (key, value, reset = false) => {
      try { await Api.invoke('docs_set', { id: d.id, key, value, reset }); } catch (e) { return Ask.alert(T(String(e))); }
      refresh();
    };
    const back = (k, auto) => mine(k)
      ? h('button', { class: 'link doc-back', title: auto != null && auto !== '' ? T('Wieder wie erkannt: {0}', auto) : T('Wieder wie erkannt'), onclick: () => save(k, null, true) }, Util.icon('i-reset'))
      : null;
    const src = (k, auto) => h('span', { class: 'hint doc-fsrc' }, mine(k) ? T('von dir') : auto != null ? T('erkannt') : '');

    const kind = h('select', { onchange: e => save('dtype', e.target.value || null) },
      h('option', { value: '' }, '–'), ...KINDS.map(k => h('option', { value: k, selected: d.dtype === k }, kindName(k))));
    const date = h('input', { type: 'date', value: dayValue(d.date), onchange: async e => {
      const ms = parseDay(e.target.value);
      if (ms == null) return;
      try { await Api.invoke('date_fix', { ids: [d.id], ms, shift: null }); } catch (err) { return Ask.alert(T(String(err))); }
      refresh();
    } });
    const dateBack = d.date_fixed ? h('button', { class: 'link doc-back', title: T('Korrektur entfernen – wieder das Datum aus dem Dokument'), onclick: async () => {
      await Api.invoke('date_fix', { ids: [d.id], ms: null, shift: null }).catch(err => Ask.alert(String(err)));
      refresh();
    } }, Util.icon('i-reset')) : null;
    const amount = h('input', { type: 'text', inputmode: 'decimal', class: 'doc-amtin', value: amountText(d.amount), placeholder: '0,00', onchange: e => {
      const v = parseAmount(e.target.value);
      if (v === undefined) { e.target.classList.add('bad'); return; }
      e.target.classList.remove('bad');
      save('amount', v);
    } });
    const cur$ = h('select', { onchange: e => save('currency', e.target.value || null) },
      h('option', { value: '' }, '–'), ...[...new Set([...CURRENCIES, d.currency].filter(Boolean))].map(c => h('option', { value: c, selected: d.currency === c }, c)));
    const sender = h('input', { type: 'text', value: d.sender || '', placeholder: T('Firma, Amt, Geschäft …'), onchange: e => save('sender', e.target.value) });
    sender.addEventListener('keydown', e => { if (e.key === 'Enter') e.target.blur(); });
    amount.addEventListener('keydown', e => { if (e.key === 'Enter') e.target.blur(); });

    // Fristen: eine je Art; von Hand entfernte (at = null) nicht zeigen
    const dueRow = x => {
      const inp = h('input', { type: 'date', value: dayValue(x.at), onchange: async e => {
        const at = parseDay(e.target.value);
        if (at == null) return;
        await Api.invoke('docs_due_set', { id: d.id, kind: x.kind, at, reset: false }).catch(err => Ask.alert(String(err)));
        refresh();
      } });
      const done = h('label', { class: 'doc-done', title: T('Erledigt – nicht mehr erinnern') },
        h('input', { type: 'checkbox', checked: x.done, onchange: async e => {
          await Api.invoke('docs_due_done', { id: d.id, kind: x.kind, done: e.target.checked }).catch(err => Ask.alert(String(err)));
          refresh();
        } }), T('erledigt'));
      return [h('dt', {}, dueName(x.kind)),
        h('dd', { class: x.done ? 'doc-isdone' : '' }, inp, done,
          h('span', { class: 'hint' }, x.done || Math.abs(x.at - Date.now()) > 90 * 864e5 ? '' : rel(x.at)),
          h('span', { class: 'hint doc-fsrc' }, x.src === 'user' ? T('von dir') : T('erkannt')),
          x.src === 'user' ? h('button', { class: 'link doc-back', title: T('Wieder wie erkannt'), onclick: async () => {
            await Api.invoke('docs_due_set', { id: d.id, kind: x.kind, at: null, reset: true }).catch(err => Ask.alert(String(err)));
            refresh();
          } }, Util.icon('i-reset')) : null,
          h('button', { class: 'link doc-back', title: T('Frist entfernen'), onclick: async () => {
            await Api.invoke('docs_due_set', { id: d.id, kind: x.kind, at: null, reset: false }).catch(err => Ask.alert(String(err)));
            refresh();
          } }, Util.icon('i-close')))];
    };
    const shownDues = d.dues.filter(x => x.at != null);
    const free = DUES.filter(k => !shownDues.some(x => x.kind === k));
    const add = free.length ? h('select', { class: 'doc-addue', onchange: async e => {
      const kind = e.target.value;
      if (!kind) return;
      // Vorschlag: Zahlen in 14 Tagen, sonst in einem Jahr; das Datum laesst sich danach aendern
      const base = new Date();
      const at = parseDay(dayValue(kind === 'pay' ? base.getTime() + 14 * 864e5 : new Date(base.getFullYear() + 1, base.getMonth(), base.getDate()).getTime()));
      await Api.invoke('docs_due_set', { id: d.id, kind, at, reset: false }).catch(err => Ask.alert(String(err)));
      refresh();
    } }, h('option', { value: '' }, T('+ Frist …')), ...free.map(k => h('option', { value: k }, dueName(k)))) : null;
    // von Hand entfernte, erkannte Frist wiederherstellen
    const gone = d.dues.filter(x => x.at == null);

    return h('div', { class: 'doc-facts' },
      h('h3', {}, T('Angaben')),
      h('dl', { class: 'doc-meta doc-fgrid' },
        h('dt', {}, T('Art')), h('dd', {}, kind, src('dtype', d.auto.dtype), back('dtype', d.auto.dtype ? kindName(d.auto.dtype) : '')),
        h('dt', {}, T('Datum')), h('dd', {}, date, h('span', { class: 'hint doc-fsrc' }, d.date_src ? T(d.date_src) : ''), dateBack),
        h('dt', {}, T('Betrag')), h('dd', {}, amount, cur$, src('amount', d.auto.amount), back('amount', d.auto.amount != null ? money(d.auto.amount, d.auto.currency) : ''), mine('amount') ? null : back('currency', d.auto.currency)),
        h('dt', {}, T('Absender')), h('dd', {}, sender, src('sender', d.auto.sender), back('sender', d.auto.sender)),
        ...shownDues.flatMap(dueRow),
        add || gone.length ? [h('dt', {}, shownDues.length ? '' : T('Fristen')), h('dd', {}, add,
          ...gone.map(x => h('button', { class: 'link', title: T('Wieder wie erkannt'), onclick: async () => {
            await Api.invoke('docs_due_set', { id: d.id, kind: x.kind, at: null, reset: true }).catch(err => Ask.alert(String(err)));
            refresh();
          } }, dueName(x.kind))))] : null),
      h('p', { class: 'hint doc-fhint' }, T('Erkannt aus dem Text – deine Änderungen haben immer Vorrang und bleiben, auch wenn das Dokument neu gelesen wird. Die Datei selbst wird nicht verändert.')));
  }

  function renderDetail() {
    const pane = sec().querySelector('#docPane');
    const d = detail;
    if (suggOpen && sugg?.length) return;
    if (!d || d.id !== cur) { pane.hidden = true; if (!App.mobile && mvOpen()) mv.root.hidden = true; return; }
    // Handy: Vollbild statt Seitenleiste
    if (App.mobile) { pane.hidden = true; return renderMobile(d); }
    // PC: große Ansicht offen -> mitführen (die Seitenleiste darunter bleibt, wie sie war)
    if (mvOpen()) renderMobile(d);
    pane.hidden = false;
    const st = pane.scrollTop;
    const pages = d.pages || 0;
    const f = d.files.find(x => x.exists) || d.files[0];
    const isImg = !TYPE[d.ext];
    let preview = null;
    // Vorschau: ein einfacher Klick tut nichts (Markieren bleibt ungestört); groß über das Symbol, Doppelklick, Strg+Rad
    if (d.ext === 'pdf' && pages > 0 && d.thumb >= 0) {
      const img = h('img', { src: Api.page(d.id, page), draggable: 'false', alt: '', title: selMode ? T('Rahmen um Logo oder Schrift ziehen') : null });
      preview = h('div', { class: 'doc-preview' },
        pages > 1 ? h('div', { class: 'doc-pnav' },
          h('button', { disabled: page <= 0, onclick: () => { page--; pzoom = 1; renderDetail(); } }, '‹'),
          h('span', {}, T('Seite {0} von {1}', page + 1, pages)),
          h('button', { disabled: page >= pages - 1, onclick: () => { page++; pzoom = 1; renderDetail(); } }, '›')) : null,
        cropBar(d, false), regionBox(d), zoomBox(selectable(img, d), img));
    } else if (isImg) {
      // dasselbe Bild wie fuer Ausschnitte und Logo-Kacheln (auf Wunsch nur das Dokument)
      const img = h('img', { src: Api.page(d.id, 0), draggable: 'false', alt: '' });
      preview = h('div', { class: 'doc-preview' }, cropBar(d, true), regionBox(d), zoomBox(selectable(img, d), img));
    }
    const kids = [
      h('div', { class: 'doc-phead' },
        h('div', { class: 'doc-ptitle' }, h('b', {}, titleOf(d) || d.name), titleOf(d) ? h('div', { class: 'hint' }, d.name) : null),
        h('button', { class: 'x', title: T('Schließen (Esc)'), onclick: () => { cur = null; detail = null; render(); } }, Util.icon('i-close'))),
      // wie am Handy: zuerst das Wichtigste auf einen Blick
      h('div', { class: 'doc-sum' }, ...summary(d, false)),
      h('div', { class: 'row doc-acts' },
        // „Öffnen“ = große Ansicht in Unforget (mit Text); das eigene Programm bleibt daneben erreichbar
        h('button', { class: 'primary', onclick: () => openBig(d.id) }, T('Öffnen')),
        h('button', { title: Api.server ? T('Die Datei im Browser öffnen bzw. herunterladen') : T('Im Standardprogramm öffnen (z. B. PDF-Leser)'), onclick: () => Files.open(d.id) },
          Util.icon('i-openext'), (Api.server ? T('Datei öffnen') : Api.can.share ? T('Öffnen mit …') : T('Mit Programm öffnen'))),
        Api.can.reveal ? h('button', { onclick: () => Files.reveal(d.id) }, T('Im Ordner zeigen')) : null,
        Api.can.share ? h('button', { onclick: () => Share.toApps([d.id]) }, Util.icon('i-share'), T('Teilen …')) : null,
        h('button', { onclick: () => Files.copyTo(d.id) }, T('Kopieren nach …')),
        !Api.can.clipboard ? null : h('button', { onclick: () => Files.clipboard(d.id), title: T('Datei in die Zwischenablage – danach mit Strg+V in einen Ordner, eine Mail oder einen Chat einfügen') }, T('Kopieren')),
        d.picked ? h('button', { title: T('Ist kein Dokument – zurück in die Zeitleiste'), onclick: async () => {
          try { await Api.invoke('docs_unpick', { id: d.id }); } catch (e) { return Ask.alert(T(String(e))); }
          Files.toast(T('Zurück bei den Fotos.'));
          cur = null; detail = null; reload();
        } }, T('Zurück zu den Fotos')) : null,
        h('button', { title: T('Löschen – in den Papierkorb von Unforget'), onclick: async () => { if (await Files.remove(d.id, 'doc')) { cur = null; reload(); } } }, Util.icon('i-trash')),
        Util.ibtn('i-more', T('Weitere Aktionen'), e => { const r = (e?.currentTarget || document.activeElement).getBoundingClientRect(); menu(r.right - 250, r.bottom + 4, d.id); })),
      factsBox(d),
      h('dl', { class: 'doc-meta' },
        pages ? [h('dt', {}, T('Seiten')), h('dd', {}, n(pages))] : null,
        h('dt', {}, T('Größe')), h('dd', {}, Util.fmtBytes(d.size), ' · ', badge(d)),
        f ? [h('dt', {}, T('Datei')), h('dd', { class: 'path', title: f.path }, (p => { const x = String(p || '').split(/[\\/]/).filter(Boolean); return x.slice(-2).join(' › '); })(f.path))] : null,
        d.files.length > 1 ? [h('dt', {}, T('Kopien')), h('dd', {}, d.files.slice(1).map(x => h('div', Util.tipped({ class: 'path' }, x.path), (p => { const x = String(p || '').split(/[\\/]/).filter(Boolean); return x.slice(-2).join(' › '); })(x.path))))] : null),
      preview,
      h('div', { class: 'doc-texthead' }, h('h3', {}, T('Text')),
        d.text ? h('button', { title: T('Ganzen Text in die Zwischenablage – einzelne Stellen markierst du direkt im Bild'), onclick: () => copyAll(d) }, T('Ganzen Text kopieren')) : null),
      d.src === 'ocr' || d.src === 'pdf+ocr'
        ? h('div', { class: 'hint doc-ocrnote' }, d.text ? T('Mit der Texterkennung gelesen – einzelne Zeichen können falsch sein.') : null) : null,
      d.text
        ? h('pre', { class: 'doc-text' }, ...d.text.split('\f').flatMap((p, i) => [
          i ? h('span', { class: 'doc-pbreak', title: T('Diese Seite oben zeigen'), onclick: () => { page = i; renderDetail(); } }, T('Seite {0}', i + 1)) : null,
          ...markText(i ? p.replace(/^\n/, '') : p, text)]))
        : h('div', { class: 'hint' }, d.needs_ocr
          ? (App.settings.ocr === false
            ? T('In diesem Dokument ist kein Text gespeichert (gescannt oder Foto). Die Texterkennung ist ausgeschaltet – du kannst sie unter Einstellungen → Dokumente einschalten.')
            : T('In diesem Dokument ist kein Text gespeichert (gescannt oder Foto). Die Texterkennung liest es im Hintergrund – unter Einstellungen → Einlesen legst du fest, wann.'))
          : d.src === 'ocr' || d.src === 'pdf+ocr'
            ? T('Die Texterkennung hat hier keinen Text gefunden.')
            : T('Kein Text gefunden. Das Dokument ist vielleicht mit einem Passwort geschützt oder beschädigt – unter dem Dateinamen findest du es trotzdem.'))];
    // dasselbe Dokument neu gezeichnet (nach einer Korrektur): an derselben Stelle bleiben
    const same = pane.dataset.id === String(d.id);
    pane.dataset.id = d.id;
    pane.replaceChildren(...kids.flat(Infinity).filter(x => x != null && x !== false));
    pane.scrollTop = same ? st : 0;
  }

  // Kurz-Info (Handy unten, PC oben in der Vorschau): Titel, Art · Datum · Absender, Betrag, naechste offene Frist
  function summary(d, title = true) {
    const due = d.dues.filter(x => x.at != null && !x.done).sort((a, b) => a.at - b.at)[0];
    const line = [kindName(d.dtype), d.date ? Util.fmtDate(new Date(d.date)) : null, d.sender].filter(Boolean).join(' · ');
    return [
      h('div', { class: 'dv-line' },
        h('div', { class: 'dv-main' }, title ? h('b', {}, titleOf(d) || d.name) : null, h('div', { class: title ? 'hint' : 'dv-sub' }, line || T('Noch keine Angaben erkannt'))),
        d.amount != null ? h('b', { class: 'dv-amt' }, money(d.amount, d.currency)) : null),
      due ? h('div', { class: 'dv-due' + (due.at < Date.now() ? ' late' : '') }, dueName(due.kind), ' ', Util.fmtDate(new Date(due.at)), ' · ', rel(due.at)) : null];
  }

  // ---------- Handy: Dokument im Vollbild (wie die Bildansicht) ----------
  // Oben die Seiten (zwei Finger = zoomen, senkrecht durch die Seiten), links/rechts wischen = naechstes Dokument,
  // unten immer die Kurz-Info (Art · Datum · Absender · Betrag, naechste Frist); hochziehen/tippen = alle Angaben.
  let mv = null;  // { root, stage, sheet, open, zoom }
  // PC (auch Browser am Server): dieselbe große Ansicht – Doppelklick/Enter in der Liste, „Öffnen“, Symbol in der
  // Vorschau. Seiten untereinander, Zoom (Strg+Mausrad, Doppelklick, + / −), Text markieren und kopieren, ← → blättern,
  // Esc schließt (zurück zur Liste mit demselben Dokument).
  const mvOpen = () => !!mv && !mv.root.hidden;
  function mvClose() {
    if (!mv) return;
    mv.root.hidden = true;
    mv.root.dataset.id = '';
    if (!App.mobile) { renderDetail(); sec().querySelector(`#docList [data-id="${cur}"]`)?.scrollIntoView({ block: 'nearest' }); return; }
    cur = null; detail = null;
    render();
  }
  function openBig(id) {
    if (!mv) mvBuild();
    mv.root.hidden = false;
    mv.root.dataset.id = '';
    document.activeElement?.closest?.('input, textarea, select') && !mv.root.contains(document.activeElement) && document.activeElement.blur();
    if (cur !== id) select(id);
    else if (detail?.id === id) renderMobile(detail);
  }
  // Seite, die gerade am meisten zu sehen ist (große Ansicht)
  function mvPage() {
    const st = mv.stage.getBoundingClientRect();
    let best = 0, area = -1;
    mv.stage.querySelectorAll('.dv-page').forEach((p, k) => {
      const r = p.getBoundingClientRect();
      const a = Math.max(0, Math.min(r.bottom, st.bottom) - Math.max(r.top, st.top));
      if (a > area) { area = a; best = k; }
    });
    return best;
  }
  const mvZoomLabel = () => { const l = mv?.top.querySelector('.dv-zl'); if (l) l.textContent = Math.round(mv.zoom * 100) + ' %'; };
  function mvKey(e) {
    // 1.0 M19: Esc schließt die große Ansicht auch, wenn ein Feld darin (Datum, Betrag …) den Fokus hat –
    // vorher das Feld verlassen, damit seine Änderung gespeichert wird
    if (e.key === 'Escape' && e.target.closest('input, textarea, select') && mv.root.contains(e.target)) { e.preventDefault(); e.target.blur(); mvClose(); return; }
    if (e.target.closest('input, textarea, select')) return;
    // 1.1 A5: Pfeile scrollen die Excel-Tabelle
    if (e.key.startsWith('Arrow') && e.target.closest('.ov-grid')) return;
    const k = e.key;
    if (k === 'Escape') { e.preventDefault(); mvClose(); }
    else if ((k === 'ArrowRight' || k === 'ArrowLeft') && !e.ctrlKey && !e.altKey) { e.preventDefault(); mvGo(k === 'ArrowRight' ? 1 : -1); }
    else if ((k === '+' || k === '=') && !e.altKey) { e.preventDefault(); zoomTo(mv.stage, mv.zoom * 1.25); }
    else if (k === '-' && !e.altKey) { e.preventDefault(); zoomTo(mv.stage, mv.zoom / 1.25); }
    else if (k === '0' && !e.altKey) { e.preventDefault(); zoomTo(mv.stage, 1); }
    else if (k === 'Delete' && cur) mv.top.querySelector('.dv-del')?.click();
  }
  function mvGo(k) {
    const i = (items || []).findIndex(d => d.id === cur);
    const j = i + k;
    if (i < 0 || j < 0 || j >= items.length) return;
    if (j >= shown) shown = j + STEP;
    mv.zoom = 1;
    select(items[j].id);
    if (!App.mobile) sec().querySelector(`#docList [data-id="${items[j].id}"]`)?.scrollIntoView({ block: 'nearest' });
  }
  function mvBuild() {
    const root = h('div', { id: 'docView', class: 'dv' + (App.mobile ? '' : ' pc'), hidden: true, role: 'dialog', 'aria-label': T('Dokument') });
    const stage = h('div', { class: 'dv-stage' });
    const sheet = h('div', { class: 'dv-sheet' });
    const top = h('div', { class: 'dv-top' });
    root.append(top, stage, sheet);
    document.body.append(root);
    mv = { root, stage, sheet, top, open: false, zoom: 1 };
    // Wischen: waagrecht = naechstes/voriges Dokument (nur ungezoomt), zwei Finger = zoomen
    // Wischen wie in der Bildansicht: waagrecht folgt die Seite dem Finger und gleitet zum naechsten Dokument;
    // nach oben am Ende der Seiten (oder bei einer Seite) zieht die Angaben hoch – ueberall, nicht nur am Griff
    let t0 = null, pinch = null;
    const dist = t => Math.hypot(t[0].clientX - t[1].clientX, t[0].clientY - t[1].clientY);
    const content = () => stage.firstElementChild;
    const atBottom = () => stage.scrollTop + stage.clientHeight >= stage.scrollHeight - 4;
    stage.addEventListener('touchstart', e => {
      if (e.touches.length === 2) { pinch = { d: dist(e.touches), z: mv.zoom }; t0 = null; }
      // 1.1 A5: auf den Blatt-Knöpfen nicht wischen. A5-K4: in einer Tabelle (scrollt selbst) blättert nur ein Wisch,
      // der an ihrem Rand beginnt (OfficeView.mayPage); hochziehen der Angaben dort nicht
      else if (e.touches.length === 1 && !e.target.closest?.('.ov-tabs')) t0 = { x: e.touches[0].clientX, y: e.touches[0].clientY, t: Date.now(), dir: null, bottom: atBottom(), ov: OfficeView.touchInfo(e.target) };
      else t0 = null;
    }, { passive: true });
    stage.addEventListener('touchmove', e => {
      if (pinch && e.touches.length === 2) {
        e.preventDefault();
        mv.zoom = Math.max(1, Math.min(5, pinch.z * dist(e.touches) / pinch.d));
        stage.style.setProperty('--z', mv.zoom);
        return;
      }
      if (!t0 || mv.zoom > 1.02) return;
      const dx = e.touches[0].clientX - t0.x, dy = e.touches[0].clientY - t0.y;
      if (!t0.dir && Math.hypot(dx, dy) > 8) {
        t0.dir = Math.abs(dx) > Math.abs(dy) * 1.2 ? (OfficeView.mayPage(t0.ov, dx) ? 'h' : 'scroll') : dy < 0 && t0.bottom && !t0.ov ? 'up' : 'scroll';
        if (t0.dir === 'up') mv.drag.begin();
      }
      // beim Blaettern nach unten das Ende erreicht: dieselbe Bewegung zieht jetzt die Angaben hoch
      if (t0.dir === 'scroll' && dy < 0 && atBottom() && !t0.ov) { t0.dir = 'up'; t0.y = e.touches[0].clientY; mv.drag.begin(); return; }
      if (t0.dir === 'h') { e.preventDefault(); const c = content(); if (c) { c.style.transition = 'none'; c.style.transform = `translateX(${dx}px)`; } }
      else if (t0.dir === 'up') { e.preventDefault(); mv.drag.move(dy); }
    }, { passive: false });
    stage.addEventListener('touchend', e => {
      if (pinch) { if (e.touches.length < 2) pinch = null; return; }
      if (!t0) return;
      const s = t0;
      t0 = null;
      const t = e.changedTouches[0], dx = t.clientX - s.x, dy = t.clientY - s.y;
      if (s.dir === 'up') { mv.drag.end(dy); return; }
      if (s.dir !== 'h') return;
      const k = dx < 0 ? 1 : -1, i = (items || []).findIndex(d => d.id === cur), c = content();
      // A5-K4: Richtung gewechselt oder Tabelle doch gescrollt – nicht blättern
      if (!OfficeView.mayPage(s.ov, dx)) { if (c) Util.springBack(c); return; }
      // das neue Dokument kommt erst nach dem Laden: renderMobile laesst es dann hereingleiten (mv.slideIn)
      if (Math.abs(dx) > 60 && i + k >= 0 && i + k < items.length && c) Util.slideTo(c, k, () => { mv.slideIn = k; mvGo(k); }, () => null);
      else if (c) Util.springBack(c);
    });
    // Handy: Doppeltippen 2,5-fach / zurueck; PC: Doppelklick (nicht auf Text) und Strg+Mausrad an der Mausposition
    if (App.mobile) stage.addEventListener('dblclick', () => { mv.zoom = mv.zoom > 1.02 ? 1 : 2.5; stage.style.setProperty('--z', mv.zoom); });
    else zoomable(stage);
    // Blatt: Tippen auf die Kurz-Info klappt auf/zu, Ziehen folgt dem Finger und rastet weich ein
    mv.drag = Util.dragSheet(sheet, {
      handle: e => !!e.target.closest('.dv-head'),
      peek: () => sheet.querySelector('.dv-head')?.offsetHeight || 90,
      onToggle: v => { mv.open = v; },
    });
  }
  function mvSheet(open) {
    if (mv.drag.dragged()) return;  // Loslassen nach dem Ziehen ist kein Tippen
    mv.drag.set(open);
  }
  // 1.1 A5: Word als Seite, Excel als Tabelle (docs_office); geht das nicht, der gelesene Text wie bisher
  function officeBox(d, fallback) {
    const box = h('div', { class: 'dv-office' }, h('p', { class: 'hint ov-empty loading' }, T('Wird geladen …')));
    const load = sheet => Api.invoke('docs_office', { id: d.id, sheet });
    load(0).then(r => {
      if (!box.isConnected && mv.root.dataset.id !== String(d.id)) return;
      box.replaceChildren(OfficeView.render(r, load));
    }).catch(e => box.replaceChildren(h('div', { class: 'ov-note' }, I18n.msg(String(e).replace(/^Error:\s*/, ''))), fallback()));
    return box;
  }
  function renderMobile(d) {
    if (!mv) mvBuild();
    const fresh = mv.root.hidden || mv.root.dataset.id !== String(d.id);
    mv.root.hidden = false;
    mv.root.dataset.id = d.id;
    // 1.0 M19: Fokus aus Feldern dahinter (Suchfeld) nehmen – sonst ging Esc/Pfeile ins verdeckte Feld, Esc schloss nichts
    const fa = document.activeElement;
    if (fa && fa !== document.body && !mv.root.contains(fa)) fa.blur();
    const i = (items || []).findIndex(x => x.id === d.id);
    const pages = d.pages || 0;
    const isImg = !TYPE[d.ext];
    // oben: Schliessen, Zaehler, Loeschen, weitere Aktionen; am PC dazu Name, Blättern, Zoom, Drehen, Text, Programm
    const pc = !App.mobile;
    const tb = (ic, title, fn, cls) => h('button', { class: cls || '', title, 'aria-label': title, onclick: fn }, Util.icon(ic));
    mv.top.replaceChildren(...[
      h('button', { class: 'dv-x', title: pc ? T('Schließen (Esc)') : T('Schließen'), onclick: mvClose }, Util.icon('i-close')),
      h('span', { class: 'dv-count' }, i >= 0 ? `${i + 1} / ${items.length}` : ''),
      pc ? h('span', { class: 'dv-title', title: d.name }, titleOf(d) || d.name) : null,
      h('div', { class: 'grow' }),
      pc ? [
        tb('i-back', T('Voriges Dokument (←)'), () => mvGo(-1)), tb('i-fwd', T('Nächstes Dokument (→)'), () => mvGo(1)),
        h('span', { class: 'dv-sep' }),
        tb('i-zoomout', T('Verkleinern (−, Strg+Mausrad)'), () => zoomTo(mv.stage, mv.zoom / 1.25)),
        h('button', { class: 'dv-zl', title: T('Ganze Breite (0)'), onclick: () => zoomTo(mv.stage, 1) }, Math.round(mv.zoom * 100) + ' %'),
        tb('i-zoom', T('Vergrößern (+, Strg+Mausrad)'), () => zoomTo(mv.stage, mv.zoom * 1.25)),
        h('span', { class: 'dv-sep' }),
        pages > 0 || isImg ? turnBtns(d, () => mvPage()) : null,
        d.text ? tb('i-copy', T('Ganzen Text kopieren'), () => copyAll(d)) : null,
        tb('i-openext', Api.server ? T('Die Datei im Browser öffnen bzw. herunterladen') : Api.can.share ? T('Öffnen mit …') : T('Mit Programm öffnen'), () => Files.open(d.id)),
      ] : null,
      h('button', { class: 'dv-del', title: T('Löschen – in den Papierkorb von Unforget'), onclick: async () => {
        if (await Files.remove(d.id, 'doc')) { const next = items[i + 1] || items[i - 1]; reload(); next ? select(next.id) : mvClose(); }
      } }, Util.icon('i-trash')),
      h('button', { title: T('Weitere Aktionen'), onclick: e => {
        const r = e.currentTarget.getBoundingClientRect();
        Files.menu(r.right - 250, r.bottom + 4, d.id, [
          d.text ? [T('Ganzen Text kopieren'), () => copyAll(d)] : null,
          d.picked ? [T('Zurück zu den Fotos'), async () => {
            try { await Api.invoke('docs_unpick', { id: d.id }); } catch (err) { return Ask.alert(T(String(err))); }
            Files.toast(T('Zurück bei den Fotos.')); mvClose(); reload();
          }] : null].filter(Boolean), true);
      } }, Util.icon('i-more'))].flat(Infinity).filter(x => x != null && x !== false));
    // Seiten: PDF alle Seiten untereinander, Bild das (auf Wunsch gerade gezogene) Blatt, sonst Text
    if (fresh) {
      mv.zoom = 1;
      mv.stage.style.setProperty('--z', 1);
      // je Seite das Bild mit Textebene (markieren und kopieren)
      const pageBox = (src, k, lazy) => { const img = h('img', { src, draggable: 'false', loading: lazy ? 'lazy' : 'eager', alt: '' }); return attachLayer(h('div', { class: 'dv-page' }, img), img, d.id, k); };
      const imgs = d.ext === 'pdf' && pages > 0 && d.thumb >= 0
        ? Array.from({ length: pages }, (_, k) => pageBox(Api.page(d.id, k), k, k > 1))
        : isImg ? [pageBox(Api.page(d.id, 0), 0, false)] : [];
      // tl-scope: Markieren geht über alle Seiten, aber nie über das Bild hinaus (selStart)
      const noPreview = () => h('div', { class: 'dv-nopreview' }, badge(d), h('pre', { class: 'doc-text' }, (d.text || '').slice(0, 4000)));
      mv.stage.replaceChildren(imgs.length
        ? h('div', { class: 'dv-pages tl-scope' }, ...imgs)
        : ['word', 'sheet'].includes(TYPE[d.ext]?.[1]) ? officeBox(d, noPreview) : noPreview());
      mv.stage.scrollTop = 0;
      // nach dem Wischen: von der Seite hereingleiten
      const nb = mv.stage.firstElementChild;
      if (mv.slideIn && nb) {
        const k = mv.slideIn;
        mv.slideIn = 0;
        nb.style.transition = 'none';
        nb.style.transform = `translateX(${k * innerWidth * 0.4}px)`;
        nb.style.opacity = '0';
        requestAnimationFrame(() => requestAnimationFrame(() => {
          nb.style.transition = 'transform .22s cubic-bezier(.2, .8, .2, 1), opacity .22s';
          nb.style.transform = '';
          nb.style.opacity = '';
        }));
      }
    }
    // unten: Kurz-Info und (aufgeklappt) alle Angaben, Datei, Text
    const f = d.files.find(x => x.exists) || d.files[0];
    const st = mv.sheet.scrollTop;
    mv.sheet.replaceChildren(
      h('div', { class: 'dv-head', onclick: () => mvSheet(!mv.open) }, h('div', { class: 'dv-grip' }), ...summary(d)),
      h('div', { class: 'dv-body' },
        factsBox(d),
        h('div', { class: 'row doc-acts' },
          h('button', { onclick: () => Files.copyTo(d.id) }, T('Kopieren nach …')),
          // nur die Anzeige (die Datei bleibt); bei PDF die gerade gezeigte Seite
          pages > 0 || isImg ? h('button', { title: T('Nur die Anzeige – die Datei bleibt unverändert'), onclick: () => turn(d, mvPage(), true) }, [Util.icon('i-rotr'), T('Drehen')]) : null,
          isImg && d.rots?.[0] ? h('button', { onclick: () => saveTurn(d) }, T('Drehung in Datei speichern …')) : null),
        h('dl', { class: 'doc-meta' },
          pages ? [h('dt', {}, T('Seiten')), h('dd', {}, n(pages))] : null,
          h('dt', {}, T('Größe')), h('dd', {}, Util.fmtBytes(d.size), ' · ', badge(d)),
          f ? [h('dt', {}, T('Datei')), h('dd', { class: 'path' }, (p => { const x = String(p || '').split(/[\\/]/).filter(Boolean); return x.slice(-2).join(' › '); })(f.path))] : null),
        d.text ? [h('h3', {}, T('Text')), h('pre', { class: 'doc-text' }, ...markText(d.text.replace(/\f/g, '\n\n'), text))] : null));
    // neuer Inhalt: Hoehe hat sich geaendert – ohne Animation an die richtige Stelle
    mv.drag.set(mv.open, false);
    mv.sheet.scrollTop = fresh ? 0 : st;
  }

  const menu = (x, y, id) => Files.menu(x, y, id, [], true);

  function setMode(m) { pref.set('docMode', m); render(); }

  // Auswahl mit den Pfeiltasten verschieben
  function move(k) {
    if (!items?.length) return;
    const i = items.findIndex(d => d.id === cur);
    const cols = mode() === 'grid' ? Math.max(1, Math.floor(sec().querySelector('#docList').clientWidth / 190)) : 1;
    const step = { ArrowDown: cols, ArrowUp: -cols, ArrowRight: mode() === 'grid' ? 1 : 0, ArrowLeft: mode() === 'grid' ? -1 : 0 }[k] || 0;
    if (!step) return;
    const j = Math.max(0, Math.min(items.length - 1, i < 0 ? 0 : i + step));
    if (j >= shown) { shown = j + STEP; render(); }
    select(items[j].id);
    sec().querySelector(`#docList [data-id="${items[j].id}"]`)?.scrollIntoView({ block: 'nearest' });
  }

  function init() {
    const s = sec();
    const input = s.querySelector('#docSearch');
    const go = Util.debounce(() => { text = input.value.trim(); found = null; shown = STEP; reload(); }, 250);
    input.addEventListener('input', go);
    input.addEventListener('keydown', e => { if (e.key === 'Escape') { input.value = ''; text = ''; reload(); input.blur(); } });
    s.querySelectorAll('#docMode button').forEach(b => { b.onclick = () => setMode(b.dataset.m); });
    s.querySelector('#docAdd').onclick = addFolder;
    s.querySelector('#docSort').onclick = () => Tools.organizeDocs();
    // ⋯: Seltenes (Ordnen, Ordner hinzufügen) – „Welche Ordner“ steht unter „Ordner“
    const more = s.querySelector('#docMore');
    more.onclick = () => Util.menu(more, [
      { label: T('Ordnen …'), sub: T('umbenennen und einsortieren'), fn: () => Tools.organizeDocs() },
      { ic: 'i-export', label: T('Dokumente exportieren …'), sub: T('Zeitraum und Art wählen – als Ordner oder ZIP'), fn: () => Tools.exportDocs() },
      { ic: 'i-plus', label: T('Ordner mit Dokumenten …'), fn: addFolder },
      { ic: 'i-folders', label: T('Ordner verwalten'), fn: () => App.show('folders') },
    ]);
    document.addEventListener('keydown', e => {
      if (App.view !== 'docs' || document.getElementById('viewer').hidden === false || document.querySelector('.ask-back')) return;
      // große Ansicht offen: deren Tasten (mvKey)
      if (mvOpen()) { mvKey(e); return; }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') { e.preventDefault(); input.focus(); input.select(); return; }
      if (e.target.closest('input, textarea, select')) return;
      if (suggOpen) {
        if (e.key === 'Escape') { if (suggCur) suggCur = null; else suggOpen = false; render(); }
        return;
      }
      if (e.key.startsWith('Arrow')) { e.preventDefault(); move(e.key); }
      else if (e.key === 'Enter' && cur) openBig(cur);
      else if (e.key === 'Escape' && cur) { cur = null; detail = null; render(); }
      else if (e.key === 'Delete' && cur) Files.remove(cur, 'doc').then(ok => { if (ok) { cur = null; reload(); } });
    });
    // Zahl offener Fristen gleich beim Start
    setTimeout(() => Api.invoke('docs_upcoming').then(u => { upcoming = u; setBadge(u.length); }).catch(() => {}), 1500);
  }

  // Handy: ohne „Zugriff auf alle Dateien“ sieht Unforget nur Bilder, keine PDF-/Office-Dateien
  async function accessCard() {
    if (!App.mobile) return;
    const ok = await Api.invoke('files_access').catch(() => true);
    let el = document.getElementById('docAccess');
    if (ok) { el?.remove(); return; }
    if (el) return;
    el = h('div', { id: 'docAccess', class: 'ob-card acc-card' },
      h('b', {}, T('PDF- und Office-Dateien freigeben')),
      h('p', { class: 'hint' }, T('Android gibt Unforget ohne Freigabe nur Bilder heraus. Mit „Zugriff auf alle Dateien“ liest Unforget auch PDF, Word und Excel – alles bleibt auf diesem Gerät.')),
      h('div', { class: 'row' }, h('button', { class: 'primary', onclick: () => Api.invoke('files_access_request') }, T('Einstellung öffnen'))));
    sec().querySelector('.vbar').after(el);
  }
  const show = () => { if (items) render(); reload(); loadExtras(); accessCard(); };
  // zurueck aus den Einstellungen von Android: Hinweis neu pruefen
  document.addEventListener('visibilitychange', () => { if (!document.hidden && App.view === 'docs') accessCard(); });
  const changed = () => {
    if (App.view === 'docs') { if (!found) { reload(); loadExtras(); } }
    else { items = null; Api.invoke('docs_upcoming').then(u => { upcoming = u; setBadge(u.length); }).catch(() => {}); }
  };
  const relabel = () => { if (App.view === 'docs') render(); if (detail) renderDetail(); };
  // zum Testen (UNFORGET_VIEW=docs:search:<Text>, docs:sugg)
  const search = q => { const i = sec().querySelector('#docSearch'); i.value = q; i.dispatchEvent(new Event('input')); };
  const openFirst = () => items?.[0] && select(items[0].id);
  const openSugg = async () => { await loadExtras(); if (sugg?.length) { suggOpen = true; suggCur = sugg[0][0]; render(); } };
  // fuer Werkzeuge → Ordnen: die gerade gezeigten Dokumente (gefiltert = Suche oder Art)
  const current = () => ({ ids: (items || []).map(d => d.id), filtered: !!text || dtype != null || !!found });
  // ein bestimmtes Dokument zeigen (z. B. aus einer Frist-Meldung): Suche und Filter weg
  async function openId(id) {
    text = ''; dtype = null; found = null; suggOpen = false; shown = STEP;
    const i = sec().querySelector('#docSearch');
    if (i) i.value = '';
    App.show('docs');
    await reload();
    const j = items?.findIndex(d => d.id === id) ?? -1;
    if (j >= shown) { shown = j + STEP; render(); }
    cur = null;
    select(id);
    sec().querySelector(`#docList [data-id="${id}"]`)?.scrollIntoView({ block: 'center' });
  }
  // zum Testen (UNFORGET_VIEW=docs:region:x,y,b,h und docs:logo:x,y,b,h)
  // das Ziehen mit der Maus nachstellen (ohne Eingaben am Desktop)
  async function demoDrag(rect) {
    const d = items?.find(x => x.ext === 'pdf' && x.thumb > 0);
    if (!d) return;
    select(d.id);
    await new Promise(r => setTimeout(r, 800));
    selMode = true;
    renderDetail();
    const w = sec().querySelector('.doc-crop'), img = w.querySelector('img');
    await img.decode().catch(() => {});
    const b = img.getBoundingClientRect();
    const ev = (t, x, y) => w.dispatchEvent(new PointerEvent(t, { bubbles: true, pointerId: 1, clientX: b.left + x * b.width, clientY: b.top + y * b.height }));
    ev('pointerdown', rect[0], rect[1]);
    ev('pointermove', rect[0] + rect[2] / 2, rect[1] + rect[3] / 2);
    ev('pointerup', rect[0] + rect[2], rect[1] + rect[3]);
    Api.log('dev', 'Ausschnitt ' + JSON.stringify(region));
  }
  async function demoRegion(rect, logo) {
    const d = items?.find(x => x.ext === 'pdf' && x.thumb > 0);
    if (!d) return;
    select(d.id);
    await new Promise(r => setTimeout(r, 800));
    await readRegion(d.id, 0, rect);
    if (logo) findLogo(); else if (region?.text) findText();
  }
  return { init, show, changed, relabel, addFolder, search, openFirst, openSugg, current, openId, demoRegion, demoDrag, viewerOpen: mvOpen, closeViewer: mvClose };
})();
