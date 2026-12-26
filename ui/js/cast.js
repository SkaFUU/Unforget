// 1.3 „Auf Fernseher zeigen“ (Google Cast). Wer sendet, entscheidet die Hülle: im Browser und im Server-Fenster der
// PC-App der Server („Mein Server“), sonst die App selbst („Dieses Gerät“) – Api.invoke geht jeweils dorthin.
// Hier nur: Fernseher wählen (Suche im Netz, „TV-IP eingeben“), Diashow, kleine Fernbedienung unten rechts.
const Cast = (() => {
  const { h } = Util;
  const MAX = 500;                    // so viele Fotos gehen höchstens mit (rund um das gewählte)
  const SECS = [5, 10, 20];           // Diashow: Sekunden je Bild
  const pref = Util.pref;
  let bar = null;
  const live = new Map();             // Gerät → letzter Stand

  // nicht zu viele mitschicken: das gewählte und die Nachbarn
  function window_(ids, idx) {
    if (ids.length <= MAX) return { ids, idx };
    const from = Math.max(0, Math.min(idx - Math.floor(MAX / 2), ids.length - MAX));
    return { ids: ids.slice(from, from + MAX), idx: idx - from };
  }

  /** Fernseher wählen und abspielen: ids in Reihenfolge, idx = erstes Foto */
  function pick(ids, idx = 0) {
    ({ ids, idx } = window_(ids, idx));
    if (!ids.length) return;
    let slide = ids.length > 1 && pref.get('castSlide', false), secs = pref.get('castSecs', 10);
    const list = h('div', { class: 'fp-list cast-list' });
    const back = h('div', { class: 'ask-back', onmousedown: e => { if (e.target === back) done(); } });
    const done = () => { back.remove(); removeEventListener('keydown', key, true); };
    const key = e => { if (e.key === 'Escape') { e.stopPropagation(); e.preventDefault(); done(); } };
    const play = async d => {
      done();
      pref.set('castLast', d.id);
      // Toast vorher: ein Fehler des Fernsehers (kommt per Ereignis, evtl. vor der Antwort) darf ihn überdecken, nicht umgekehrt
      Files.toast(T('Wird auf „{0}“ gezeigt …', d.name));
      try { update(await Api.invoke('cast_start', { device: d.id, ids, idx, slideshow: slide ? secs : 0 })); }
      catch (e) { Ask.alert(String(e)); }
    };
    const row = d => h('div', { class: 'cast-row' },
      h('button', { class: 'fp-row', onclick: () => play(d) }, Util.icon('i-tv'),
        h('span', { class: 'cast-name' }, h('b', {}, d.name), d.model ? h('span', { class: 'hint' }, d.model) : d.manual ? h('span', { class: 'hint' }, T('von Hand eingetragen')) : null),
        live.has(d.id) ? h('span', { class: 'chip' }, T('läuft')) : null),
      d.manual && (!Api.server || App.role === 'admin') ? Util.ibtn('i-close', T('Eintrag entfernen'), async () => {
        await Api.invoke('cast_remove_ip', { ip: d.ip }).catch(e => Ask.alert(String(e)));
        load(false);
      }) : null);
    const load = async refresh => {
      list.replaceChildren(h('div', { class: 'hint fp-none' }, T('Suche Fernseher im Netz …')));
      try {
        const r = await Api.invoke('cast_devices', { refresh });
        (r.sessions || []).forEach(update);
        const last = pref.get('castLast', '');
        const devs = (r.devices || []).sort((a, b) => (b.id === last) - (a.id === last) || a.name.localeCompare(b.name));
        list.replaceChildren(...(devs.length ? devs.map(row)
          : [h('div', { class: 'hint fp-none' }, T('Kein Fernseher gefunden. Ist er eingeschaltet und im selben WLAN? Sonst unten die IP-Adresse des Fernsehers eingeben.'))]));
      } catch (e) { list.replaceChildren(h('div', { class: 'hint fp-none' }, I18n.msg(String(e)))); }
    };
    const addIp = async () => {
      const ip = await Ask.prompt(T('IP-Adresse des Fernsehers'), '', { hint: T('Steht am Fernseher meist unter Einstellungen → Netzwerk, z. B. 192.168.1.50.'), ok: T('Hinzufügen') });
      if (!ip) return;
      list.replaceChildren(h('div', { class: 'hint fp-none' }, T('Verbinde …')));
      try { const d = await Api.invoke('cast_add_ip', { ip }); await load(false); pref.set('castLast', d.id); }
      catch (e) { await Ask.alert(String(e)); load(false); }
    };
    const opts = ids.length > 1 ? h('label', { class: 'field check cast-slide' },
      h('input', { type: 'checkbox', checked: !!slide, onchange: e => { slide = e.target.checked; pref.set('castSlide', slide); } }),
      h('span', { class: 'fl' }, T('Als Diashow')),
      h('select', { onchange: e => { secs = +e.target.value; pref.set('castSecs', secs); } },
        SECS.map(s => h('option', { value: s, selected: s === secs ? '' : null }, T('{0} s je Bild', s))))) : null;
    back.append(h('div', { class: 'ask fp cast-pick' },
      h('div', { class: 'ask-text' }, h('b', {}, T('Auf Fernseher zeigen')),
        h('div', { class: 'hint' }, ids.length > 1 ? T('{0} Fotos und Videos', ids.length) : T('1 Foto oder Video'))),
      list, opts,
      h('div', { class: 'ask-btns' },
        h('button', { onclick: addIp }, T('TV-IP eingeben …')),
        h('button', { onclick: () => load(true) }, T('Neu suchen')),
        h('button', { onclick: done }, T('Abbrechen')))));
    document.body.append(back);
    Ask.modal(back);
    addEventListener('keydown', key, true);
    load(false);
  }

  // Fernbedienung: eine Leiste je laufendem Fernseher
  const STATE = { connecting: 'Verbinde …', loading: 'Lädt …', buffering: 'Lädt …', playing: 'Läuft', paused: 'Pause', ended: 'Beendet' };
  // Antworten auf Befehle und Ereignisse können sich überholen: nur neuere Stände (rev) zählen
  const seen = new Map();             // Gerät → höchster gesehener Stand
  function update(st) {
    if (!st?.device) return;
    if (st.rev <= (seen.get(st.device) || 0)) return;
    seen.set(st.device, st.rev);
    const was = live.get(st.device);
    if (st.state === 'ended') {
      live.delete(st.device);
      if (st.error) Files.toast(T(st.error));
    } else live.set(st.device, st);
    if (st.error && st.state !== 'ended' && st.error !== was?.error) Files.toast(T(st.error));
    render();
  }
  function render() {
    if (!live.size) { bar?.remove(); bar = null; return; }
    if (!bar) { bar = h('div', { class: 'cast-bar', role: 'region', 'aria-label': T('Fernseher') }); document.body.append(bar); }
    bar.replaceChildren(...[...live.values()].map(st => {
      const ctl = (action, extra) => Api.invoke('cast_ctl', { device: st.device, action, ...extra }).then(s => s ? update(s) : (live.delete(st.device), render())).catch(e => Ask.alert(String(e)));
      const paused = st.state === 'paused';
      return h('div', { class: 'cast-one' },
        Util.icon('i-tv'),
        h('div', { class: 'cast-info' },
          h('b', {}, st.deviceName || st.device),
          h('span', { class: 'hint' }, [T(STATE[st.state] || st.state), st.total > 1 ? `${st.idx + 1} / ${st.total}` : '', st.slideshow ? T('Diashow') : ''].filter(Boolean).join(' · '))),
        st.total > 1 ? Util.ibtn('i-back', T('Zurück'), () => ctl('prev')) : null,
        Util.ibtn(paused ? 'i-play' : 'i-pause', paused ? T('Weiter') : T('Pause'), () => ctl(paused ? 'play' : 'pause')),
        st.total > 1 ? Util.ibtn('i-fwd', T('Weiter zum nächsten'), () => ctl('next')) : null,
        st.total > 1 ? Util.ibtn('i-slides', st.slideshow ? T('Diashow aus') : T('Diashow an'), () => ctl('slideshow', { secs: st.slideshow ? 0 : pref.get('castSecs', 10) }), st.slideshow ? 'on' : '') : null,
        Util.ibtn('i-close', T('Beenden'), () => ctl('stop')));
    }));
  }

  function init() {
    Api.listen('cast-status', update);
    Api.invoke('cast_status').then(l => (l || []).forEach(update)).catch(() => {});
  }

  return { pick, init };
})();
