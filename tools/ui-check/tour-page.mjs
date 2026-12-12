// Prüfungen, die im Browser laufen (werden als Quelltext in die Seite geschickt). Teil von tour.mjs.
// Jede Funktion ist für sich lauffähig (keine Verweise nach außen), sie bekommt ihre Optionen als Argument.

// Prüft den aktuellen Zustand. o = { mobile, expectLayer, minTarget }
// Liefert { findings: [{ check, sev, sig, label, rect, detail }], top, controls: [Texte], texts: [Dialogtexte] }
export function pageCheck(o) {
  const vw = innerWidth, vh = innerHeight;
  const F = [];
  const clean = s => (s || '').replace(/\s+/g, ' ').trim();
  const label = el => clean(el.getAttribute?.('aria-label') || (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' ? el.placeholder || el.value : el.textContent) || el.title || el.getAttribute?.('title')).slice(0, 60);
  const sig = el => {
    const parts = [];
    for (let e = el, k = 0; e && e !== document.body && e !== document.documentElement && k < 4; e = e.parentElement, k++) {
      parts.unshift(e.tagName.toLowerCase() + (e.id ? '#' + e.id : '') + [...e.classList].filter(c => !/^(on|sel|selected|active|hover|focus|open|show|busy|loaded|vis|in)$/.test(c)).slice(0, 2).map(c => '.' + c).join(''));
      if (e.id) break;
    }
    return parts.join('>');
  };
  const R = el => el.getBoundingClientRect();
  const rectOf = el => { const r = R(el); return [Math.round(r.left), Math.round(r.top), Math.round(r.width), Math.round(r.height)]; };
  const add = (check, sev, el, detail, rect) => F.push({ check, sev, sig: el ? sig(el) : '', label: el ? label(el) : '', rect: rect || (el ? rectOf(el) : null), detail: detail || '' });
  const vis = el => {
    if (!el || !el.getBoundingClientRect) return false;
    if (el.checkVisibility && !el.checkVisibility({ opacityProperty: true, visibilityProperty: true })) return false;
    const r = R(el);
    return r.width > 1 && r.height > 1;
  };
  const inVp = r => r.bottom > 0 && r.right > 0 && r.top < vh && r.left < vw;
  const skipZone = el => !!el.closest('.leaflet-container, svg, canvas, video, [data-tour-mark]');

  // ---- Farben ----
  const parse = c => { const m = c && c.match(/rgba?\(([^)]+)\)/); if (!m) return null; const p = m[1].split(/[ ,/]+/).filter(Boolean).map(Number); return { r: p[0], g: p[1], b: p[2], a: p.length > 3 ? p[3] : 1 }; };
  const over = (top, bot) => { const a = top.a + bot.a * (1 - top.a); if (!a) return { r: 255, g: 255, b: 255, a: 0 }; return { r: (top.r * top.a + bot.r * bot.a * (1 - top.a)) / a, g: (top.g * top.a + bot.g * bot.a * (1 - top.a)) / a, b: (top.b * top.a + bot.b * bot.a * (1 - top.a)) / a, a }; };
  const lum = c => { const f = v => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }; return 0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b); };
  const ratio = (a, b) => { const x = lum(a), y = lum(b); return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05); };
  const pageBg = (() => { let c = { r: 255, g: 255, b: 255, a: 1 }; for (const e of [document.documentElement, document.body]) { const p = parse(getComputedStyle(e).backgroundColor); if (p && p.a) c = over(p, c); } return c; })();
  // Hintergrund unter einem Punkt: gestapelte Elemente von oben nach unten; Bild/Video darunter = unbekannt
  function bgAt(x, y, from) {
    const st = document.elementsFromPoint(x, y);
    let i = st.indexOf(from);
    if (i < 0) { i = st.findIndex(e => e.contains(from) || from.contains(e)); if (i < 0) i = 0; }
    const layers = [];
    for (let k = i; k < st.length; k++) {
      const e = st[k], cs = getComputedStyle(e);
      if (/^(IMG|VIDEO|CANVAS|PICTURE|IFRAME|OBJECT|EMBED)$/.test(e.tagName) || (cs.backgroundImage && cs.backgroundImage !== 'none')) return null;
      const c = parse(cs.backgroundColor);
      if (c && c.a > 0) { layers.push({ ...c, a: c.a * (+cs.opacity || 1) }); if (c.a >= 1 && (+cs.opacity || 1) >= 1) break; }
    }
    let c = pageBg;
    for (let k = layers.length - 1; k >= 0; k--) c = over(layers[k], c);
    return c;
  }
  const effBg = el => { // Hintergrund über die Vorfahren (für Kästen)
    const chain = []; for (let e = el; e; e = e.parentElement) chain.push(e);
    let c = pageBg;
    for (let k = chain.length - 1; k >= 0; k--) { const p = parse(getComputedStyle(chain[k]).backgroundColor); if (p && p.a) c = over(p, c); }
    return c;
  };

  // ---- oberste Ebene ----
  const KNOWN_LAYER = '.ask-back, .ctxmenu, .sheet-back, #moreSheet, #viewer, #extView, .xv, #editor, .fq, .quiz, .onb, .ob-back';
  const layerCands = [...document.body.children].filter(e => {
    if (!vis(e) || e.id === 'app' || e.tagName === 'SCRIPT' || e.matches('[data-tour-mark]')) return false;
    const cs = getComputedStyle(e);
    if (cs.position !== 'fixed' && cs.position !== 'absolute') return false;
    if (e.matches('.ctxmenu')) return true;
    const r = R(e);
    return r.width * r.height > 0.25 * vw * vh;
  });
  // auch Ebenen innerhalb von #app (z. B. #viewer, #moreSheet), wenn sie den Schirm decken
  for (const e of document.querySelectorAll(KNOWN_LAYER)) if (!layerCands.includes(e) && vis(e) && !e.matches('[data-tour-mark]')) { const cs = getComputedStyle(e); if ((cs.position === 'fixed' || cs.position === 'absolute') && (e.matches('.ctxmenu') || R(e).width * R(e).height > 0.25 * vw * vh)) layerCands.push(e); }
  const z = e => { let v = 0; for (let x = e; x && x !== document.body; x = x.parentElement) { const n = parseInt(getComputedStyle(x).zIndex); if (!isNaN(n)) v = Math.max(v, n); } return v; };
  const order = (a, b) => (z(a) - z(b)) || (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING ? -1 : 1);
  layerCands.sort(order);
  // ein Menü-Blatt am Handy liegt über seiner Abdeckung (.sheet-back): das Menü ist oben
  let top = layerCands[layerCands.length - 1] || null;
  if (top && top.matches('.sheet-back') && document.querySelector('.ctxmenu')) top = document.querySelector('.ctxmenu');
  const scope = top || document.body;
  if (o.expectLayer === false && top && !top.matches('#moreSheet[hidden]')) add('ebene', 'Blocker', top, 'Ebene ist offen, ohne dass sie aufgerufen wurde (sperrt die Seite)');

  // ---- 0.4.4 Video im Betrachter: Bedienelemente überlappen nicht ----
  // a) eingebaute Leiste des Browsers (video[controls], unten im Videofeld, ~56 px) unter einem Knopf des Betrachters
  //    (am Handy lag sie unter Teilen/Bearbeiten/Info/Löschen); b) eigene Video-Leiste: kein Teil überdeckt einen
  //    anderen oder einen Knopf der Leisten, alles im Fenster
  {
    const vwr = document.getElementById('viewer');
    const vid = vwr && !vwr.hidden ? vwr.querySelector('.v-box:not(.v-nb) video:not(.v-mvid)') : null;
    if (vid && vis(vid)) {
      const hit = (a, b) => a.left < b.right - 1 && b.left < a.right - 1 && a.top < b.bottom - 1 && b.top < a.bottom - 1;
      // Knöpfe der Leisten (Aktionsleiste: vor 0.4.4 direkt in .v-bottom, danach in .vb-acts)
      const btns = [...vwr.querySelectorAll('.v-top button, .v-bottom button, .v-prev, .v-next')].filter(x => vis(x) && !x.closest('.vb-video'));
      const MSG = 'Video im Betrachter: Bedienelemente überlappen – ';
      if (vid.controls) {
        const r = R(vid), band = { left: Math.max(0, r.left), right: Math.min(vw, r.right), top: Math.min(vh, r.bottom) - 56, bottom: Math.min(vh, r.bottom) };
        const b = btns.find(x => hit(R(x), band));
        if (b) add('video-bedienung', 'schwer', b, MSG + 'die Video-Leiste des Browsers liegt unter „' + label(b).slice(0, 30) + '“', [Math.round(band.left), Math.round(band.top), Math.round(band.right - band.left), 56]);
      }
      // eigene Leisten: Handy .vb-video (0.4.4), PC .vc-bar (1.0 A6, videoctl.js – blendet beim Abspielen aus: .vc-off)
      const own = [...vwr.querySelectorAll('.vb-video button, .vb-video input, .vb-video .vbv-t, .vb-video .vbv-d, .vc-bar button, .vc-bar input, .vc-bar .vc-t, .vc-bar .vc-d')].filter(vis);
      // c) gar keine Bedienung, obwohl die Leisten eingeblendet sind (weder eingebaute noch eigene Leiste)
      if (!vid.controls && !own.length && !vwr.classList.contains('chrome-off') && !vid.closest('.vc-off') && !vwr.querySelector('.v-msg:not([hidden])'))
        add('video-bedienung', 'schwer', vid, MSG.replace('überlappen – ', 'fehlen – ') + 'weder die Leiste des Browsers noch die eigene Video-Leiste ist zu sehen');
      for (let i = 0; i < own.length; i++) {
        const a = R(own[i]);
        if (a.left < -1 || a.top < -1 || a.right > vw + 1 || a.bottom > vh + 1) add('video-bedienung', 'schwer', own[i], MSG + 'ragt aus dem Fenster');
        for (const x of [...own.slice(i + 1), ...btns]) if (hit(a, R(x))) { add('video-bedienung', 'schwer', own[i], MSG + 'deckt ' + sig(x) + ' „' + label(x).slice(0, 30) + '“'); break; }
      }
    }
  }

  // ---- Bedienelemente ----
  const CTRL = 'button, a[href], input:not([type=hidden]), select, textarea, [role=button], [role=menuitem], [role=tab], [role=switch], [role=checkbox], summary';
  const clipOf = new Map();
  function clip(el) { // sichtbarer Ausschnitt (Viewport ∩ Vorfahren mit overflow ≠ visible)
    if (!el || el === document.body || el === document.documentElement) return { l: 0, t: 0, r: vw, b: vh };
    if (clipOf.has(el)) return clipOf.get(el);
    const p = clip(el.parentElement);
    const cs = getComputedStyle(el);
    let c = p;
    if (cs.overflowX !== 'visible' || cs.overflowY !== 'visible') {
      const r = R(el);
      c = { l: cs.overflowX !== 'visible' ? Math.max(p.l, r.left) : p.l, t: cs.overflowY !== 'visible' ? Math.max(p.t, r.top) : p.t, r: cs.overflowX !== 'visible' ? Math.min(p.r, r.right) : p.r, b: cs.overflowY !== 'visible' ? Math.min(p.b, r.bottom) : p.b };
    }
    if (cs.position === 'fixed') c = { l: 0, t: 0, r: vw, b: vh };
    clipOf.set(el, c);
    return c;
  }
  const fixedChrome = el => { for (let e = el; e && e !== document.body; e = e.parentElement) { const p = getComputedStyle(e).position; if (p === 'fixed' || p === 'sticky') return e; } return null; };
  const scroller = el => { for (let e = el.parentElement; e && e !== document.body; e = e.parentElement) { const cs = getComputedStyle(e); if (/(auto|scroll)/.test(cs.overflowY + cs.overflowX) && (e.scrollHeight > e.clientHeight + 1 || e.scrollWidth > e.clientWidth + 1)) return e; } return document.scrollingElement.scrollHeight > vh + 1 ? document.scrollingElement : null; };
  const controls = [...scope.querySelectorAll(CTRL)].filter(el => vis(el) && !el.disabled && getComputedStyle(el).pointerEvents !== 'none' && !skipZone(el));
  const seen = [];
  for (const el of controls) {
    const r = R(el);
    const cx = r.left + r.width / 2, cy = r.top + r.height / 2;
    const c = clip(el.parentElement);
    if (cx < c.l || cx > c.r || cy < c.t || cy > c.b || !inVp(r)) continue;   // weggescrollt bzw. ausserhalb
    seen.push(label(el));
    const t = document.elementFromPoint(cx, cy);
    if (!t) continue;
    const ok = el === t || el.contains(t) || (el.labels && [...el.labels].some(l => l.contains(t))) || (el.closest('label') && el.closest('label').contains(t)) || (t.tagName === 'LABEL' && t.control === el);
    if (ok) continue;
    // fixe Leiste über einem scrollbaren Element: Scrollen holt es hervor
    const fc = fixedChrome(t);
    if (fc && !fc.contains(el) && scroller(el)) continue;
    add('klick-blocker', 'Blocker', el, 'Klick in die Mitte trifft ' + sig(t) + (label(t) ? ' „' + label(t).slice(0, 30) + '“' : ''));
  }

  // ---- Texte (Zeilen-Rechtecke, auf den sichtbaren Ausschnitt beschnitten) ----
  const texts = [];
  const tw = document.createTreeWalker(scope, NodeFilter.SHOW_TEXT, { acceptNode: n => n.textContent.trim() ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT });
  const rng = document.createRange();
  for (let n; (n = tw.nextNode());) {
    const p = n.parentElement;
    if (!p || /^(SCRIPT|STYLE|NOSCRIPT|OPTION|TITLE|TEXTAREA)$/.test(p.tagName) || skipZone(p) || !vis(p)) continue;
    const cs = getComputedStyle(p);
    if (parse(cs.color)?.a === 0) continue;
    rng.selectNodeContents(n);
    const c = clip(p);
    const rects = [...rng.getClientRects()].map(r => ({ l: Math.max(r.left, c.l), t: Math.max(r.top, c.t), r: Math.min(r.right, c.r), b: Math.min(r.bottom, c.b) })).filter(r => r.r - r.l > 1 && r.b - r.t > 1);
    if (!rects.length) continue;
    texts.push({ n, p, rects });
  }
  const area = r => Math.max(0, r.r - r.l) * Math.max(0, r.b - r.t);
  const inter = (a, b) => area({ l: Math.max(a.l, b.l), t: Math.max(a.t, b.t), r: Math.min(a.r, b.r), b: Math.min(a.b, b.b) });

  // Programm-Reste im Text: null, undefined, NaN, [object Object], {0}
  for (const x of texts) {
    const t = x.n.textContent;
    if (/^\s*(null|undefined|NaN|true|false)\s*$|\[object \w+\]|\bundefined\b|\bNaN\b|\{\d\}/.test(t) && !x.p.closest('pre, code, .xv-pre, .lic-text, textarea'))
      add('programm-text', 'schwer', x.p, `sichtbarer Text „${clean(t).slice(0, 50)}“`);
  }

  // Text über Text
  const lines = texts.flatMap((x, i) => x.rects.map(r => ({ ...r, i })));
  lines.sort((a, b) => a.t - b.t);
  const pairSeen = new Set();
  for (let a = 0; a < lines.length; a++) {
    for (let b = a + 1; b < lines.length && lines[b].t < lines[a].b; b++) {
      const A = texts[lines[a].i], B = texts[lines[b].i];
      if (A.p === B.p || A.p.contains(B.p) || B.p.contains(A.p)) continue;
      const x = inter(lines[a], lines[b]);
      if (x > 6 && x > 0.25 * Math.min(area(lines[a]), area(lines[b]))) {
        const k = sig(A.p) + '|' + sig(B.p);
        if (pairSeen.has(k)) continue;
        pairSeen.add(k);
        add('text-ueberlappt', 'mittel', A.p, 'überdeckt Text ' + sig(B.p) + ' „' + clean(B.n.textContent).slice(0, 30) + '“', [Math.round(lines[a].l), Math.round(lines[a].t), Math.round(lines[a].r - lines[a].l), Math.round(lines[a].b - lines[a].t)]);
      }
    }
  }
  // Text über Bedienelement. Kein Fund: Text einer festen/klebenden Leiste bzw. eines offenen Seitenpanels über Inhalt,
  // der darunter scrollt (untere Leiste über der Kartenliste, Dokumentansicht über der Liste) – Scrollen holt ihn hervor
  const overlay = p => fixedChrome(p) || p.closest('#docPane, #docView, .dv, .ask-btns');
  for (const el of controls) {
    // nur der sichtbare Teil des Knopfs (in einer scrollbaren Liste ist der Rest abgeschnitten, nicht „unter“ etwas)
    const r = R(el), ce = clip(el.parentElement);
    const cr = { l: Math.max(r.left, ce.l), t: Math.max(r.top, ce.t), r: Math.min(r.right, ce.r), b: Math.min(r.bottom, ce.b) };
    if (cr.r - cr.l < 2 || cr.b - cr.t < 2) continue;
    for (const x of texts) {
      if (el.contains(x.p) || x.p.contains(el)) continue;
      const lab = el.closest('label'); if (lab && lab.contains(x.p)) continue;
      const ov = overlay(x.p);
      if (ov && !ov.contains(el) && scroller(el)) continue;
      for (const lr of x.rects) {
        const v = inter(lr, cr);
        if (!(v > 6 && v > 0.3 * area(lr))) continue;
        // liegt an der Überschneidung der Knopf oben, ist er bedienbar und der Text darunter verdeckt – kein Fund hier
        const ix = (Math.max(lr.l, cr.l) + Math.min(lr.r, cr.r)) / 2, iy = (Math.max(lr.t, cr.t) + Math.min(lr.b, cr.b)) / 2;
        const top = document.elementFromPoint(ix, iy);
        if (top && (el === top || el.contains(top))) continue;
        add('text-ueber-knopf', 'mittel', x.p, 'liegt über ' + sig(el) + ' „' + label(el).slice(0, 30) + '“'); break;
      }
    }
  }

  // ---- abgeschnittene Texte ----
  const owners = [...new Set(texts.map(x => x.p))];
  const cand = new Set(owners);
  for (const p of owners) for (let e = p.parentElement, k = 0; e && k < 3 && e !== scope; e = e.parentElement, k++) cand.add(e);
  for (const el of cand) {
    if (!vis(el) || el.matches('input, textarea, select') || skipZone(el)) continue;
    const cs = getComputedStyle(el);
    if (/(auto|scroll)/.test(cs.overflowX + cs.overflowY)) continue;
    const media = el.querySelector('img, video, canvas, svg:not(.icon):not([class*="i-"])');
    const txt = clean(el.textContent);
    if (!txt || media && !cs.textOverflow.includes('ellipsis')) continue;
    if ((cs.overflowX === 'hidden' || cs.overflowX === 'clip' || cs.textOverflow === 'ellipsis') && el.scrollWidth > el.clientWidth + 1 && el.clientWidth > 0) {
      if (cs.textOverflow === 'ellipsis') {
        const q = el.clientWidth / el.scrollWidth;
        if (q < 0.55) add('stark-gekuerzt', 'Optik', el, `nur ${Math.round(q * 100)} % sichtbar: „${txt.slice(0, 50)}“`);
      } else add('abgeschnitten', 'mittel', el, `rechts abgeschnitten ohne „…“: „${txt.slice(0, 50)}“`);
    }
    if ((cs.overflowY === 'hidden' || cs.overflowY === 'clip') && el.scrollHeight > el.clientHeight + 3 && el.clientHeight > 0 && (cs.webkitLineClamp === 'none' || !cs.webkitLineClamp) && owners.includes(el))
      add('abgeschnitten', 'mittel', el, `unten abgeschnitten: „${txt.slice(0, 50)}“`);
  }

  // ---- Kästen: Text zu nah am Rand, Rahmen im Rahmen ----
  const boxInfo = new Map();
  function box(el) {
    if (boxInfo.has(el)) return boxInfo.get(el);
    let v = null;
    if (vis(el) && !skipZone(el) && el !== document.body && el !== scope.parentElement) {
      const cs = getComputedStyle(el);
      const sides = ['Top', 'Right', 'Bottom', 'Left'].map(s => parseFloat(cs['border' + s + 'Width']) >= 1 && (parse(cs['border' + s + 'Color'])?.a || 0) >= 0.15 && cs['border' + s + 'Style'] !== 'none');
      const own = parse(cs.backgroundColor);
      const parentBg = el.parentElement ? effBg(el.parentElement) : pageBg;
      const bgBox = own && own.a >= 0.5 && ratio(over(own, parentBg), parentBg) > 1.08;
      const bdBox = sides.some(Boolean) && sides.some((s, i) => s && ratio(over(parse(cs['border' + ['Top', 'Right', 'Bottom', 'Left'][i] + 'Color']), parentBg), parentBg) > 1.05);
      if (bgBox || bdBox) v = { el, sides: bgBox ? [true, true, true, true] : sides, cs, framed: bgBox || sides.filter(Boolean).length >= 3 };
    }
    boxInfo.set(el, v);
    return v;
  }
  // je Seite der nächste Vorfahr, der an dieser Seite einen sichtbaren Rand (bzw. eigenen Hintergrund) hat
  const SIDES = [['oben', 0, 'Top'], ['rechts', 1, 'Right'], ['unten', 2, 'Bottom'], ['links', 3, 'Left']];
  const padHits = new Map();
  for (const x of texts) {
    for (const [s, si, S] of SIDES) {
      let b = null;
      for (let e = x.p, k = 0; e && e !== document.body && k < 7; e = e.parentElement, k++) { const q = box(e); if (q && q.sides[si]) { b = q; break; } }
      if (!b || b.el.matches('input, select, textarea')) continue;
      const r = R(b.el);
      if (r.width < 28 || r.height < 16) continue;            // Zahl-Plaketten
      const vert = si === 0 || si === 2;
      if (vert && r.height < 36) continue;                    // Plaketten/Tags: oben/unten zählt die Zeilenhöhe
      if (parseFloat(b.cs.borderRadius) >= r.height / 2 - 1 && r.height < 40) continue; // Pillen/Chips: rund, Text mittig
      const edge = si === 0 ? r.top + parseFloat(b.cs.borderTopWidth) : si === 1 ? r.right - parseFloat(b.cs.borderRightWidth) : si === 2 ? r.bottom - parseFloat(b.cs.borderBottomWidth) : r.left + parseFloat(b.cs.borderLeftWidth);
      const c = clip(b.el.parentElement);                     // Ausschnitt OHNE den Kasten selbst
      for (const lr of x.rects) {
        // im Scroll-Ausschnitt eines äußeren Scrollers angeschnitten: zählt nicht
        if ((si === 3 && lr.l <= c.l + 1) || (si === 1 && lr.r >= c.r - 1) || (si === 0 && lr.t <= c.t + 1) || (si === 2 && lr.b >= c.b - 1)) continue;
        const v = si === 0 ? lr.t - edge : si === 1 ? edge - lr.r : si === 2 ? edge - lr.b : lr.l - edge;
        const lim = vert ? 3 : 6;
        if (v < lim && v > -40) {
          const prev = padHits.get(b.el);
          if (!prev || v < prev.v) padHits.set(b.el, { v, s, t: clean(x.n.textContent).slice(0, 40) });
        }
      }
      void S;
    }
  }
  for (const [el, h] of padHits) add(h.v < 0 ? 'text-ragt-raus' : 'innenabstand', h.v < 0 ? 'mittel' : 'Optik', el, `Text „${h.t}“ ${h.v < 0 ? 'ragt ' + Math.round(-h.v) + ' px über den Rand' : 'nur ' + Math.round(h.v) + ' px vom Rand'} (${h.s})`);
  // Rahmen im Rahmen / Kasten im Kasten (ohne Bedienelemente)
  // (ohne Balken: Fortschritt/Belegung haben keinen Text und sind flach)
  const framed = [...scope.querySelectorAll('*')].filter(e => !e.matches(CTRL + ', label, table, thead, tbody, tr, td, th, img, li, kbd, i') && box(e)?.framed && (R(e).height >= 24 || clean(e.textContent)));
  for (const B of framed) {
    const rb = R(B);
    for (const D of framed) {
      if (D === B || !B.contains(D)) continue;
      // nur der nächste umrandete Vorfahr
      let p = D.parentElement; while (p && p !== B && !(box(p)?.framed)) p = p.parentElement;
      if (p !== B) continue;
      const rd = R(D);
      const ins = [rd.left - rb.left, rd.top - rb.top, rb.right - rd.right, rb.bottom - rd.bottom];
      if (ins.filter(v => v <= 16).length >= 3 && rd.width * rd.height >= 0.6 * rb.width * rb.height) add('doppelter-rahmen', 'Optik', D, 'Rahmen direkt im Rahmen ' + sig(B) + ' (Abstände ' + ins.map(Math.round).join('/') + ' px)');
      else if (rd.width >= 0.8 * rb.width && rd.height > 30) add('kasten-im-kasten', 'Optik', D, 'umrandeter Kasten in umrandetem Kasten ' + sig(B));
    }
  }

  // ---- Kontrast ----
  const done = new Set();
  for (const x of texts) {
    const p = x.p;
    if (done.has(p)) continue; done.add(p);
    if (p.closest(':disabled, [aria-disabled=true], .disabled, [disabled]')) continue;
    const lr = x.rects[0];
    const cx = (lr.l + lr.r) / 2, cy = (lr.t + lr.b) / 2;
    if (cx < 0 || cy < 0 || cx > vw || cy > vh) continue;
    const bg = bgAt(cx, cy, p);
    if (!bg) continue;
    const cs = getComputedStyle(p);
    let fg = parse(cs.color); if (!fg) continue;
    let op = 1; for (let e = p; e; e = e.parentElement) op *= +getComputedStyle(e).opacity || 1;
    fg = over({ ...fg, a: fg.a * op }, bg);
    const q = ratio(fg, bg), size = parseFloat(cs.fontSize), bold = +cs.fontWeight >= 700;
    const min = size >= 24 || (size >= 18.66 && bold) ? 3 : 4.5;
    if (q < min) add('kontrast', q < 3 ? 'mittel' : 'Optik', p, `Kontrast ${q.toFixed(2)}:1 (nötig ${min}:1), „${clean(x.n.textContent).slice(0, 40)}“`);
  }
  for (const inp of scope.querySelectorAll('input[placeholder]:not([type=hidden]), textarea[placeholder]')) {
    if (!vis(inp) || inp.value) continue;
    const r = R(inp); if (!inVp(r)) continue;
    const bg = bgAt(r.left + 4, r.top + r.height / 2, inp); if (!bg) continue;
    const pc = parse(getComputedStyle(inp, '::placeholder').color); if (!pc) continue;
    const q = ratio(over(pc, bg), bg);
    if (q < 4.5) add('kontrast', q < 3 ? 'mittel' : 'Optik', inp, `Platzhalter „${inp.placeholder.slice(0, 30)}“ Kontrast ${q.toFixed(2)}:1`);
  }

  // ---- Handy: Bedienelemente kleiner als 40×40 ----
  if (o.mobile) {
    for (const el of controls) {
      let t = el;
      if (el.matches('input[type=checkbox], input[type=radio]') && el.closest('label')) t = el.closest('label');
      const r = R(t);
      if (!inVp(r)) continue;
      if (r.width >= (o.minTarget || 40) && r.height >= (o.minTarget || 40)) continue;
      if (el.matches('a') && el.closest('p, li') && clean(el.closest('p, li').textContent).length > clean(el.textContent).length + 10) continue; // Link im Fließtext
      // größere klickbare Fläche drumherum
      let big = false; for (let e = t.parentElement, k = 0; e && k < 3; e = e.parentElement, k++) { if (e.matches(CTRL + ', label, [onclick]') || getComputedStyle(e).cursor === 'pointer') { const q = R(e); if (q.width >= 40 && q.height >= 40) { big = true; break; } } }
      if (big) continue;
      add('ziel-zu-klein', Math.min(r.width, r.height) < 32 ? 'mittel' : 'Optik', el, `${Math.round(r.width)}×${Math.round(r.height)} px`);
    }
  }

  // ---- waagrechtes Scrollen der Seite / ragt rechts raus ----
  const sw = Math.max(document.documentElement.scrollWidth, document.body.scrollWidth);
  if (sw > vw + 1) add('quer-scrollen', 'mittel', null, `Seite ${sw} px breit bei ${vw} px Fenster`, [0, 0, vw, 20]);
  if (!top) {
    const root = document.querySelector('.view:not([hidden])');
    if (root) {
      let outN = 0;
      for (const el of root.querySelectorAll('*')) {
        if (outN > 3) break;
        const r = R(el);
        if (r.right > vw + 2 && r.left < vw && vis(el) && !skipZone(el)) {
          const c = clip(el.parentElement);
          if (c.r < vw - 1 || r.left >= c.r) continue;  // in einer Leiste, die selbst scrollt/schneidet
          add('ragt-raus', 'mittel', el, `rechter Rand bei ${Math.round(r.right)} px (Fenster ${vw})`); outN++;
        }
      }
      // leere Ansicht
      const n = [...root.querySelectorAll('*')].filter(e => vis(e)).length;
      if (n < 4 || clean(root.innerText).length < 2) add('leer', 'schwer', root, `Ansicht zeigt fast nichts (${n} Elemente)`);
    }
  }
  const dlg = [...document.querySelectorAll('.ask-text, .ctxmenu .cm-item, h1, h2')].filter(vis).map(e => clean(e.textContent).slice(0, 80));
  return { findings: F, top: top ? sig(top) : null, controls: seen, texts: dlg, n: controls.length };
}

// Ebenen-Stand (zum Vergleichen vor/nach einem Klick bzw. Esc)
// 0.4.2 Fokus-Zustand (nach einem echten Tab in tour.mjs): ragt der Fokusrahmen des aktiven Elements über eine
// Beschriftung, einen Text oder ein benachbartes Bedienelement? Liefert { sig, label, finding | null } (sig = Kennung,
// damit tour.mjs einen Umlauf erkennt)
export function pageFocusOne() {
  const el = document.activeElement;
  if (!el || el === document.body || el === document.documentElement) return { sig: '' };
  const clean = s => (s || '').replace(/\s+/g, ' ').trim();
  const label = e => clean(e.getAttribute?.('aria-label') || (e.tagName === 'INPUT' || e.tagName === 'TEXTAREA' ? e.placeholder || e.value : e.textContent) || e.title).slice(0, 60);
  const sig = e => { const p = []; for (let x = e, k = 0; x && x !== document.body && k < 4; x = x.parentElement, k++) { p.unshift(x.tagName.toLowerCase() + (x.id ? '#' + x.id : '') + [...x.classList].slice(0, 2).map(c => '.' + c).join('')); if (x.id) break; } return p.join('>'); };
  const s = sig(el) + '|' + label(el);
  const cs = getComputedStyle(el);
  if (!el.matches(':focus-visible') || cs.outlineStyle === 'none') return { sig: s };
  const w = parseFloat(cs.outlineWidth) || 0, off = parseFloat(cs.outlineOffset) || 0;
  const ext = w + off;  // so weit ragt der Rahmen über den Rand hinaus (≤ 0: nach innen)
  if (ext <= 0.5) return { sig: s };
  const r = el.getBoundingClientRect();
  const ring = { l: r.left - ext, t: r.top - ext, r: r.right + ext, b: r.bottom + ext };
  // berühren zählt mit: mindestens GAP px Luft zwischen Rahmen und Nachbar (gemeldet war ein Rahmen, der genau an
  // die Zeile der Beschriftung „Name“ stieß)
  const GAP = 2;
  const hit = q => Math.min(ring.r + GAP, q.right) - Math.max(ring.l - GAP, q.left) > 0 && Math.min(ring.b + GAP, q.bottom) - Math.max(ring.t - GAP, q.top) > 0;
  // Nachbarn: Textzeilen und Bedienelemente in der Nähe, die nicht zum Element gehören
  const cand = [];
  const near = 40;
  const box = el.closest('label, .field, .row, .li, form, .card, .ask, section') || el.parentElement;
  const tw = document.createTreeWalker(box || document.body, NodeFilter.SHOW_TEXT, { acceptNode: n => n.textContent.trim() ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT });
  for (let n; (n = tw.nextNode());) {
    if (el.contains(n)) continue;
    const rg = document.createRange(); rg.selectNodeContents(n);
    for (const q of rg.getClientRects()) if (q.width > 1 && Math.abs(q.top - r.top) < r.height + near) cand.push(['Text', q, n.textContent.trim().slice(0, 30)]);
  }
  for (const c of (box || document.body).querySelectorAll('button, a[href], input:not([type=hidden]), select, textarea, [role=button]')) {
    if (c === el || el.contains(c) || c.contains(el)) continue;
    const q = c.getBoundingClientRect();
    if (q.width > 1 && q.height > 1) cand.push(['Bedienelement', q, label(c)]);
  }
  const bad = cand.find(([, q]) => hit(q));
  if (!bad) return { sig: s };
  return { sig: s, finding: { check: 'fokus', sev: 'mittel', sig: sig(el), label: label(el), rect: [Math.round(ring.l), Math.round(ring.t), Math.round(ring.r - ring.l), Math.round(ring.b - ring.t)],
    detail: `Fokusrahmen (${w}px, Abstand ${off}px) überlappt ${bad[0]} „${bad[2]}“` } };
}

export function pageLayers() {
  const v = e => !!e && !e.hidden && e.getClientRects().length > 0 && getComputedStyle(e).visibility !== 'hidden';
  const q = s => document.querySelector(s);
  let ext = false, ed = false, docv = false, sub = '';
  try { ext = ExtView.isOpen(); } catch { /* fehlt */ }
  try { ed = !!Editor.active?.(); } catch { /* fehlt */ }
  try { docv = !!Docs.viewerOpen(); } catch { /* fehlt */ }
  try { sub = (document.querySelector('#v-settings .set-sub:not([hidden]) h2, #v-settings .sv-head h2')?.textContent || '').trim(); } catch { /* egal */ }
  const other = [...document.body.children].filter(e => e.id !== 'app' && !e.matches('script, .ask-back, .ctxmenu, .sheet-back, [data-tour-mark], .toast, .tip') && v(e) && /fixed|absolute/.test(getComputedStyle(e).position) && e.getBoundingClientRect().width * e.getBoundingClientRect().height > 0.25 * innerWidth * innerHeight).map(e => e.tagName.toLowerCase() + (e.id ? '#' + e.id : '') + '.' + [...e.classList].slice(0, 2).join('.'));
  let nav = '';
  try { nav = [FileMan.current?.() || '', Util.pref.get('setSec', ''), q('#v-albums')?.classList.contains('alb-open') ? 'album' : '', (q('.view:not([hidden]) .tabs .on, .view:not([hidden]) [aria-selected=true]')?.textContent || '').trim()].join('|'); } catch { /* egal */ }
  return { ask: document.querySelectorAll('.ask-back').length, menu: !!q('.ctxmenu'), more: v(q('#moreSheet')), viewer: v(q('#viewer')), ext, ed, docv, view: typeof App !== 'undefined' ? App.view : '', sub, other: other.join(','), sel: (() => { try { return Timeline.selected().length; } catch { return 0; } })(), nav };
}

// rote Rahmen um Fundstellen zeichnen (für das Bildschirmfoto), list = [{ rect:[x,y,w,h], n }]
export function pageMark(list) {
  for (const m of list) {
    if (!m.rect) continue;
    const [x, y, w, h] = m.rect;
    const d = document.createElement('div');
    d.setAttribute('data-tour-mark', '');
    d.style.cssText = `position:fixed;left:${x - 3}px;top:${y - 3}px;width:${w + 6}px;height:${h + 6}px;border:3px solid #ff00aa;box-shadow:0 0 0 2px #fff;z-index:2147483647;pointer-events:none;border-radius:4px`;
    const t = document.createElement('span');
    t.textContent = m.n;
    t.style.cssText = 'position:absolute;left:-3px;top:-22px;background:#ff00aa;color:#fff;font:bold 13px sans-serif;padding:1px 5px;border-radius:3px';
    d.append(t);
    document.body.append(d);
  }
  return list.length;
}
export function pageUnmark() { document.querySelectorAll('[data-tour-mark]').forEach(e => e.remove()); return 1; }

// Klickbare Knöpfe einer Ansicht/Ebene (für den Rundgang): je Art nur der erste
export function pageTriggers(o) {
  const clean = s => (s || '').replace(/\s+/g, ' ').trim();
  const lab = el => clean(el.getAttribute('aria-label') || el.textContent || el.title).slice(0, 60);
  const sel = o.scope ? document.querySelector(o.scope) : null;
  const scope = sel || document.querySelector('.view:not([hidden])');
  if (!scope) return [];
  const extra = o.chrome ? [...document.querySelectorAll('#tlBar button, #status, #txStatus, #acctBtn, #libSw button, #navMore')] : [];
  const deny = new RegExp(o.deny, 'i');
  const out = [], keys = new Set();
  const all = [...scope.querySelectorAll('button, [role=button], summary, input[type=checkbox]'), ...extra];
  for (const el of all) {
    if (el.disabled || el.closest('#nav, .leaflet-container, [data-tour-mark]')) continue;
    if (el.checkVisibility && !el.checkVisibility({ opacityProperty: true, visibilityProperty: true }) && !(el.type === 'checkbox' && el.closest('label'))) continue;
    const r = (el.type === 'checkbox' && el.closest('label') ? el.closest('label') : el).getBoundingClientRect();
    if (r.width < 2 || r.height < 2 || r.bottom < 0 || r.top > innerHeight) continue;
    const l = lab(el) || (el.type === 'checkbox' ? lab(el.closest('label') || el.parentElement) : '');
    if (deny.test(l) || deny.test(el.className)) continue;
    const key = (el.type === 'checkbox' ? 'cb:' : '') + (el.className || el.tagName) + '|' + l.replace(/\d+/g, '#');
    if (keys.has(key)) continue;
    keys.add(key);
    // eindeutige Adresse: Pfad über nth-child
    const path = []; for (let e = el; e && e !== document.body; e = e.parentElement) { if (e.id) { path.unshift('#' + CSS.escape(e.id)); break; } path.unshift(`${e.tagName.toLowerCase()}:nth-child(${[...e.parentElement.children].indexOf(e) + 1})`); }
    out.push({ path: path.join('>'), label: l, kind: el.type === 'checkbox' ? 'toggle' : 'click' });
    if (out.length >= o.max) break;
  }
  return out;
}
