// Abgleich PC/Server <-> Handy (Rust: uf-app syncnet.rs).
// PC und Server: die Ansicht „Handys“ (phones.js) – hier nur die gemeinsamen Dialoge (Umbenennen, Trennen, Prüfen).
// Handy: der Reiter „Sichern“ steht in backup.js.
// Regeln: Fotos nur Handy → PC; am Handy Geloeschtes bleibt am PC; Namen/Alben/Angaben in beide Richtungen.
const SyncUI = (() => {
  const { h } = Util;

  // „Name dieses Geräts“ (deviceName): so heißt dieses Gerät auf den anderen
  function nameField(s) {
    return h('div', { class: 'field' }, h('span', {}, T('Name dieses Geräts')),
      h('input', { type: 'text', value: App.settings.deviceName || '', placeholder: s.me?.name || '', maxlength: 60,
        onchange: e => SettingsView.set('deviceName', e.target.value.trim()).then(() => render()) }),
      h('span', { class: 'hint' }, T('So heißt dieses Gerät auf deinen anderen Geräten.')));
  }
  // gekoppeltes Gerät hier umbenennen (nur hier; der Fotoordner bleibt gleich)
  async function rename(p) {
    const n = await Ask.prompt(T('Name für „{0}“ (nur auf diesem Gerät; leer = den Namen des Geräts nehmen):', p.own_name), p.alias || p.own_name);
    if (n == null) return;
    await Api.invoke('sync_rename', { device: p.device, name: n }).catch(e => Ask.alert(T(String(e))));
    render();
  }

  // Ansichten „Handys“ (PC/Server) bzw. „Sichern“ (Handy) neu zeichnen
  function render() {
    if (App.view === 'phones') Phones.page();
    if (App.view === 'backup') Backup.render();
  }

  // PC: Handy trennen – nur trennen (Standard) | aus Unforget entfernen | … und Sicherung löschen (unpair.rs).
  // Alben, Favoriten und Namen bleiben immer; Dateien nur in den Papierkorb, mit zweiter Rückfrage.
  async function unpair(p) {
    let plan;
    try { plan = await Api.invoke('sync_unpair_plan', { device: p.device }); } catch (e) { return Ask.alert(T(String(e))); }
    const whose = p.owner === 'other' ? T('Fotos von {0}', p.name) : T('Sicherung von „{0}“', p.name);
    const size = `${plan.files.toLocaleString(Util.locale())} ${T('Dateien')}, ${Util.fmtBytes(plan.bytes)}`;
    const opt = (v, label, hint, dis) => h('label', { class: 'field check' + (dis ? ' off' : '') },
      h('input', { type: 'radio', name: 'unpair', value: v, checked: v === (p.paired === false ? 'forget' : 'keep'), disabled: !!dis }),
      h('span', {}, label), h('span', { class: 'hint' }, hint));
    const people = h('input', { type: 'checkbox', checked: true });
    const box = h('div', { class: 'unpair' },
      h('b', {}, T('„{0}“ trennen', p.name)),
      p.paired === false ? null : opt('keep', T('Nur trennen'), T('Alles bleibt, Regeln ruhen. Wird dasselbe Handy wieder verbunden, geht es nahtlos weiter.')),
      opt('forget', T('Trennen und aus Unforget entfernen'), T('{0}: aus Bibliothek und Index, Regeln und Aufträge weg. Die Dateien bleiben auf der Platte.', whose)),
      opt('purge', T('… und Sicherungsordner löschen'), !plan.reachable ? T('Gerade nicht erreichbar (NAS aus?) – Löschen geht erst, wenn der Ordner wieder da ist.')
        : plan.remote ? T('Was Unforget von diesem Handy empfangen hat ({0}) kommt in den Ordner .unforget-papierkorb daneben.', size)
        : T('Was Unforget von diesem Handy empfangen hat ({0}) kommt in den Papierkorb.', size), !plan.reachable),
      h('label', { class: 'field check' }, people, h('span', {}, T('Personen ohne verbleibende Fotos behalten')), h('span', { class: 'hint' }, T('Namen und Training bleiben.'))),
      h('p', { class: 'hint' }, T('Alben, Favoriten und Namen bleiben immer – Alben ohne Fotos stehen leer da.')));
    if (!await Ask.confirm(box, { ok: T('Weiter') })) return;
    const level = box.querySelector('input[name=unpair]:checked')?.value || 'keep';
    if (level === 'purge' && !await Ask.confirm(plan.remote ? T('{0} in den Ordner .unforget-papierkorb daneben legen? ({1})', whose, size) : T('{0} in den Papierkorb legen? ({1})', whose, size),
      { ok: T('Löschen'), danger: true })) return;
    try {
      const d = await Api.invoke('sync_unpair', { device: p.device, level, keepPeople: people.checked });
      if (level !== 'keep') Files.toast(T('Entfernt: {0} aus dem Index, {1} in den Papierkorb.', d.unindexed, d.trashed));
    } catch (e) { Ask.alert(T(String(e))); }
    render();
  }

  // Ausgelassene Fotos (Datei fehlt, nicht lesbar, vom PC abgelehnt): Grund in Worten, Liste zum Aufklappen
  const why = r => ({ missing: T('Datei fehlt'), unreadable: T('nicht lesbar'), rejected: T('vom Ziel abgelehnt') })[r] || r;
  function skipList(list, open = false) {
    if (!list?.length) return null;
    return h('details', { class: 'sync-skips', open }, h('summary', {}, T('Ausgelassene Fotos ({0})', list.length)),
      h('div', { class: 'hint' }, T('Diese Fotos werden erst wieder versucht, wenn sich die Datei ändert (abgelehnte nach einem Tag).')),
      ...list.slice(0, 200).map(sk => h('div', { class: 'sync-skip' }, h('span', {}, sk.name), h('span', { class: 'hint' }, ' – ' + why(sk.reason) + (sk.detail ? ` (${sk.detail})` : '')))));
  }
  // PC „Jetzt prüfen“: was fehlt am PC und kommt beim naechsten Abgleich von selbst wieder (gleiche Regel wie beim
  // Abgleich), was liegt an anderer Stelle, im Papierkorb oder in einem gerade nicht erreichbaren Ordner
  async function check() {
    let g;
    try { g = await Api.invoke('sync_check'); } catch (e) { return Ask.alert(T(String(e))); }
    const n = x => x.toLocaleString(Util.locale());
    const lines = [];
    if (g.elsewhere) lines.push(T('{0} liegen schon an anderer Stelle in der Bibliothek (nicht neu übertragen).', n(g.elsewhere)));
    if (g.trash) lines.push(T('{0} liegen im Papierkorb von Unforget (kommen nicht wieder).', n(g.trash)));
    if (g.unknown) lines.push(T('{0} liegen in einem gerade nicht erreichbaren Ordner (kommen nicht doppelt).', n(g.unknown)));
    const ws = (g.phones || []).map(p => p.photosWhen);
    const when = !g.missing ? '' : ws.includes('off') ? T('Bei mindestens einem Handy ist „Fotos zum PC senden“ aus – dort einschalten.')
      : ws.includes('charging') ? T('Das Handy sendet Fotos nur, während es lädt – sie kommen beim nächsten Laden im selben WLAN.')
      : ws.every(w => w === 'always') ? T('Sie kommen beim nächsten Abgleich (am Handy „Jetzt abgleichen“ oder von selbst).')
      : T('Das Handy sendet, wie es dort eingestellt ist (z. B. nur beim Laden).');
    await Ask.alert(h('div', {},
      h('b', {}, g.missing ? T('{0} Fotos fehlen am PC ({1}) und kommen beim nächsten Abgleich wieder, soweit sie noch am Handy liegen.', n(g.missing), Util.fmtBytes(g.bytes))
        : T('Es fehlen keine Fotos.')),
      ...lines.map(l => h('p', { class: 'hint' }, l)),
      when ? h('p', { class: 'hint' }, when) : null));
  }

  return { render, rename, unpair, check, skipList };
})();
