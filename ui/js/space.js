// 0.4 „Platz schaffen“ am Handy (wie bei Google Fotos): vom Handy entfernen, was nachweislich (Prüfsumme) am eigenen
// PC/Server liegt – Auswahl „älter als“ (3/6 Monate, 1–5 Jahre, eigenes Datum), Arten Fotos/Videos/WhatsApp/
// Screenshots, Favoriten standardmäßig behalten, Live-Vorschau im Speicherbalken („wird frei: x GB, n Dateien“).
// Entfernt wird in den Papierkorb am Handy; der PC behält alles; die Galerie zeigt Entferntes weiter (uf-app space.rs).
// Am Handy direkt (space_plan/space_free), am PC/Server für ein gekoppeltes Handy über den Live-Kanal (phone_space).
const Space = (() => {
  const { h } = Util;
  const ago = (n, unit) => { const d = new Date(); if (unit === 'm') d.setMonth(d.getMonth() - n); else d.setFullYear(d.getFullYear() - n); return d.getTime(); };
  // als T('…') geschrieben, damit i18n-check die Texte findet
  const PRESETS = [[3, 'm', () => T('3 Monate')], [6, 'm', () => T('6 Monate')], [1, 'y', () => T('1 Jahr')], [2, 'y', () => T('2 Jahre')], [3, 'y', () => T('3 Jahre')], [4, 'y', () => T('4 Jahre')], [5, 'y', () => T('5 Jahre')]];
  const KINDS = [['photos', () => T('Fotos')], ['videos', () => T('Videos')], ['whatsapp', () => T('WhatsApp')], ['screenshots', () => T('Screenshots')]];

  /// device = Gerätekennung (am PC/Server) oder null (dieses Handy); name = Anzeigename des Handys
  function open({ device = null, name = '' } = {}) {
    let preset = '6m', custom = '', kinds = new Set(KINDS.map(k => k[0])), keepFav = true, plan = null, seq = 0, timer = null, busy = false;
    const call = (free, opts) => device ? Api.invoke('phone_space', { device, free, opts }) : Api.invoke(free ? 'space_free' : 'space_plan', { opts });
    const before = () => {
      if (preset === 'custom') return custom ? new Date(custom + 'T00:00:00').getTime() : Date.now();
      const p = PRESETS.find(x => `${x[0]}${x[1]}` === preset);
      return ago(p[0], p[1]);
    };
    const opts = () => ({ before: before(), kinds: [...kinds], keepFav });

    const chips = h('div', { class: 'chips sp-chips' });
    const dateInp = h('input', { type: 'date', hidden: true, max: new Date().toISOString().slice(0, 10), onchange: () => { custom = dateInp.value; refresh(); } });
    const kindBox = h('div', { class: 'sp-kinds' });
    const fav = h('label', { class: 'sp-check' }, h('input', { type: 'checkbox', checked: true, onchange: e => { keepFav = e.target.checked; refresh(); } }), T('Favoriten behalten'));
    const preview = h('div', { class: 'sp-preview', role: 'status', 'aria-live': 'polite' });
    const go = h('button', { class: 'primary', disabled: true });
    const done = () => { clearTimeout(timer); back.remove(); };

    function paintChips() {
      chips.replaceChildren(...PRESETS.map(([n, u, l]) => h('button', { class: 'chip' + (preset === `${n}${u}` ? ' on' : ''), onclick: () => { preset = `${n}${u}`; dateInp.hidden = true; paintChips(); refresh(); } }, l())),
        h('button', { class: 'chip' + (preset === 'custom' ? ' on' : ''), onclick: () => { preset = 'custom'; dateInp.hidden = false; dateInp.focus(); paintChips(); refresh(); } }, T('Eigenes Datum …')));
      kindBox.replaceChildren(...KINDS.map(([k, l]) => h('label', { class: 'sp-check' }, h('input', { type: 'checkbox', checked: kinds.has(k), onchange: e => { e.target.checked ? kinds.add(k) : kinds.delete(k); refresh(); } }), l())));
    }
    function paintPreview(err) {
      if (err) { preview.replaceChildren(h('div', { class: 'warn-text' }, I18n.msg(String(err).replace(/^Error:\s*/, '')))); go.disabled = true; return; }
      if (!plan) { preview.replaceChildren(h('div', { class: 'hint sp-wait' }, h('span', { class: 'spin' }), T('Prüft mit {0} …', name || T('PC oder Server')))); go.disabled = true; return; }
      const { total, free } = plan;
      const used = total ? total - (free ?? 0) : 0;
      const pc = v => total ? Math.max(0, Math.min(100, v / total * 100)) : 0;
      preview.replaceChildren(
        total ? h('div', { class: 'ubar-line sp-line', role: 'img', 'aria-label': T('Wird frei: {0}', Util.fmtBytes(plan.bytes)) },
          h('i', { style: `width:${pc(used - plan.bytes)}%;background:var(--u-rest)` }),
          h('i', { class: 'sp-gain', style: `width:${pc(plan.bytes)}%;min-width:${plan.bytes ? 3 : 0}px` })) : '',
        h('div', { class: 'sp-big' }, h('b', {}, T('Wird frei: {0}', Util.fmtBytes(plan.bytes))), ' · ', T('{0} Dateien', plan.files)),
        total ? h('div', { class: 'hint' }, T('Danach frei: {0} von {1}', Util.fmtBytes((free ?? 0) + plan.bytes), Util.fmtBytes(total))) : '',
        plan.kept_files ? h('div', { class: 'hint' }, T('{0} weitere Dateien ({1}) bleiben am Handy – sie liegen noch nicht nachweislich auf {2}.', plan.kept_files, Util.fmtBytes(plan.kept_bytes), plan.pc)) : '');
      go.textContent = plan.files ? T('{0} freigeben', Util.fmtBytes(plan.bytes)) : T('Nichts zu tun');
      go.disabled = !plan.files || busy;
    }
    function refresh() {
      clearTimeout(timer);
      plan = null; paintPreview();
      const my = ++seq;
      timer = setTimeout(async () => {
        try { const p = await call(false, opts()); if (my === seq) { plan = p; paintPreview(); } } catch (e) { if (my === seq) paintPreview(e); }
      }, 350);
    }
    go.onclick = async () => {
      busy = true; go.disabled = true; go.textContent = T('Entfernt …');
      let r;
      try { r = await call(true, opts()); } catch (e) { busy = false; paintPreview(e); return; }
      done();
      const purge = async () => {
        try {
          if (device) await Api.invoke('phone_fm', { device, cmd: 'trash_purge', args: { paths: r.trash } });
          else await Api.invoke('fm_trash_purge', { paths: r.trash });
          Files.toast(T('Papierkorb geleert – {0} frei.', Util.fmtBytes(r.bytes)));
        } catch (e) { Ask.alert(T(String(e))); }
      };
      const ok = await Ask.confirm(h('div', {}, h('b', {}, T('{0} Dateien ({1}) in den Papierkorb am Handy gelegt.', r.files, Util.fmtBytes(r.bytes))),
        h('p', {}, T('Auf {0} bleibt alles, die Galerie zeigt die Fotos weiter. Frei wird der Platz, sobald der Papierkorb geleert ist – von selbst nach 30 Tagen oder jetzt.', plan?.pc || T('PC oder Server'))),
        r.failed?.length ? h('p', { class: 'warn-text' }, T('{0} ließen sich nicht entfernen.', r.failed.length)) : ''), { ok: T('Papierkorb jetzt leeren'), cancel: T('Später') });
      if (ok) await purge();
    };
    const back = h('div', { class: 'ask-back', onmousedown: e => { if (e.target === back) done(); } },
      h('div', { class: 'ask wide sp-dlg' },
        h('div', { class: 'ask-text' }, h('b', {}, T('Platz schaffen')), name ? h('span', { class: 'hint' }, ' · ' + name) : ''),
        h('p', { class: 'hint' }, T('Entfernt vom Handy, was nachweislich auf deinem PC oder Server liegt. Dort bleibt alles; die Galerie zeigt es weiter.')),
        h('h4', {}, T('Älter als')), chips, dateInp,
        h('h4', {}, T('Was')), kindBox, fav,
        preview,
        h('div', { class: 'ask-btns' }, h('button', { onclick: done }, T('Abbrechen')), go)));
    back.addEventListener('keydown', e => { if (e.key === 'Escape') { e.stopPropagation(); done(); } });
    document.body.append(back);
    Ask.modal(back);
    paintChips();
    refresh();
  }
  return { open };
})();
