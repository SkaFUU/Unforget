// 0.4 Windows-App ↔ Server (Konzept 0.4, Abschnitt 4): Einstellungen → Server (Adresse, im Fenster öffnen),
// oben links „Dieser PC · Server“ und einmal „Bibliothek auf den Server umziehen“ (E6, servermove.rs).
// Das Server-Fenster ist der Server wie im Browser (Anmeldung dort); diese App rechnet dafür nichts.
const ServerUI = (() => {
  const { h } = Util;
  const $ = s => document.querySelector(s);
  let st = null;
  const fail = e => Ask.alert(T(String(e)));
  const nf = n => (n ?? 0).toLocaleString(I18n.lang === 'en' ? 'en' : 'de-AT');
  const url = () => App.settings.serverUrl || '';

  // ---------- oben links: Dieser PC · Server ----------
  function paintSwitch() {
    let sw = $('#srvSw');
    if (!Api.desktop || App.mobile || !url()) { sw?.remove(); return; }
    if (!sw) {
      sw = h('div', { id: 'srvSw', class: 'seg srv-sw', role: 'group', 'aria-label': T('Dieser PC oder Server') },
        h('button', { class: 'on', 'aria-pressed': 'true', title: T('Diese Bibliothek am PC') }, T('Dieser PC')),
        h('button', { 'aria-pressed': 'false', title: T('Den Server im eigenen Fenster öffnen'), onclick: () => Api.invoke('server_open', {}).catch(fail) }, T('Server')));
      $('#nav .brand').after(sw);
    }
  }

  // ---------- Einstellungen → Server ----------
  async function render(box) {
    if (!box) return;
    let plan = null;
    try { plan = await Api.invoke('move_plan'); } catch { /* ohne Bibliothek */ }
    st = plan?.state || st;
    const addr = h('input', { type: 'text', value: url(), placeholder: '192.168.1.20:8080', 'aria-label': T('Adresse des Servers'), spellcheck: false });
    const msg = h('div', { class: 'hint' });
    const probe = async () => {
      msg.textContent = T('Prüfe …');
      try {
        const r = await Api.invoke('server_probe', { url: addr.value });
        addr.value = r.url;
        await SettingsView.set('serverUrl', r.url);
        msg.textContent = T('Unforget-Server gefunden.');
        paintSwitch();
      } catch (e) { msg.textContent = I18n.msg(String(e)); }
    };
    box.replaceChildren(
      h('div', { class: 'hint' }, T('Unforget kann auch auf einem Server im Haus laufen (z. B. am NAS). Hier verbindest du diese App damit: Der Server öffnet sich in einem eigenen Fenster, „Dieser PC“ bleibt unverändert.')),
      h('label', { class: 'field' }, h('span', { class: 'fl' }, T('Adresse')), h('div', { class: 'row' }, addr, h('button', { onclick: probe }, T('Prüfen')),
        h('button', { class: 'primary', onclick: async () => { await probe(); if (url()) Api.invoke('server_open', { url: url() }).catch(fail); } }, T('Im Fenster öffnen')))),
      msg,
      h('h3', {}, T('Bibliothek auf den Server umziehen')),
      moveCard(plan));
  }

  function moveCard(plan) {
    const box = h('div', { id: 'srvMove' });
    const last = plan?.last, run = plan?.interrupted;
    const parts = [h('div', { class: 'hint' }, T('Einmal: Die Fotos und Dokumente der gewählten Bibliotheksordner werden in deine eigene Freigabe am Server kopiert – geprüft mit Prüfsumme. Danach kommen Namen und Personen, Alben, Favoriten, Dokument-Angaben und Datumskorrekturen mit. Am PC bleibt alles, wie es ist; nichts wird gelöscht. Einen laufenden Abgleich PC ⇄ Server gibt es nicht.'))];
    if (st?.running) parts.push(progress(st));
    else {
      if (run) parts.push(h('div', { class: 'card warnc srv-note' }, h('div', { class: 'grow' }, h('b', {}, T('Umzug unterbrochen')), h('div', { class: 'hint' }, T('Bereits Übertragenes wird übersprungen.'))),
        h('button', { class: 'primary', onclick: () => wizard(run.roots) }, T('Weiter …'))));
      if (last) parts.push(h('div', { class: 'hint' }, last.complete ? T('Zuletzt umgezogen am {0}: {1} Dateien ({2} waren schon da), {3} Angaben übernommen.', Util.fmtDateTime(new Date(last.at)), nf(last.done), nf(last.skipped), nf(last.taken))
        : T('Letzter Versuch am {0}: {1} von {2} Dateien, {3} Fehler.', Util.fmtDateTime(new Date(last.at)), nf(last.done), nf(last.files), nf(last.failed))));
      parts.push(h('div', { class: 'row' }, h('button', { onclick: () => wizard(null), disabled: !url() }, T('Umziehen …')), url() ? null : h('span', { class: 'hint' }, T('Zuerst die Adresse prüfen.'))));
    }
    box.replaceChildren(...parts);
    return box;
  }

  const PH = { files: () => T('Dateien werden übertragen …'), index: () => T('Der Server liest ein …'), names: () => T('Namen, Alben, Favoriten werden übernommen …'), done: () => T('Fertig') };
  function progress(x) {
    const pct = x.bytes ? Math.round(x.sent / x.bytes * 100) : 0;
    return h('div', { class: 'card srv-prog' },
      h('b', {}, PH[x.phase]?.() || ''),
      h('div', { class: 'hint' }, T('{0} von {1} Dateien', nf(x.done), nf(x.files)), ' · ', Util.fmtBytes(x.sent), ' / ', Util.fmtBytes(x.bytes),
        x.skipped ? ' · ' + T('{0} schon da', nf(x.skipped)) : '', x.failed?.length ? ' · ' + T('{0} Fehler', x.failed.length) : '', x.current ? ' · ' + x.current : ''),
      h('div', { class: 'pbar' }, h('i', { style: `width:${x.phase === 'files' ? pct : 100}%` })),
      h('div', { class: 'row' }, h('button', { onclick: () => Api.invoke('move_cancel') }, T('Anhalten'))));
  }

  function onProgress(x) {
    const was = st?.running;
    st = x;
    const box = $('#srvMove');
    if (box) box.replaceWith(moveCard({ state: x }));
    if (was && !x.running) {
      if (x.failed?.length) Ask.alert(h('div', {}, h('b', {}, T('Umzug mit Fehlern beendet')), h('p', {}, T('{0} von {1} Dateien sind am Server. Mit „Weiter …“ setzt der Umzug fort.', nf(x.done), nf(x.files))),
        h('ul', {}, x.failed.slice(0, 10).map(f => h('li', {}, I18n.msg(f))))));
      else if (!x.cancel) Ask.alert(h('div', {}, h('b', {}, T('Umzug fertig')), h('p', {}, T('{0} Dateien am Server ({1} waren schon da), {2} Angaben übernommen. Am PC bleibt alles, wie es ist.', nf(x.done), nf(x.skipped), nf(x.taken)))));
      const sb = document.getElementById('setServer');
      if (sb) render(sb);
    }
  }

  // Assistent: anmelden, Ordner wählen, starten
  async function wizard(roots) {
    // 1. Anmelden (Passwort wird nicht gespeichert)
    const user = h('input', { type: 'text', value: App.settings.serverUser || '', autocomplete: 'username' });
    const pass = h('input', { type: 'password', autocomplete: 'current-password' });
    const ok1 = await Ask.confirm(h('div', { class: 'srv-wiz' }, h('b', {}, T('Am Server anmelden')), h('p', { class: 'hint' }, url()),
      h('label', { class: 'field' }, h('span', { class: 'fl' }, T('Name')), user), h('label', { class: 'field' }, h('span', { class: 'fl' }, T('Passwort')), pass)), { ok: T('Anmelden') });
    if (!ok1) return;
    let who;
    try { who = await Api.invoke('server_login', { url: url(), user: user.value, pass: pass.value }); } catch (e) { return fail(e); }
    if (!who.share) return Ask.alert(T('Du hast am Server keine eigene Freigabe – bitte den Verwalter fragen.'));
    // 2. Ordner wählen (Fortsetzen: dieselben wie zuvor)
    let plan;
    try { plan = await Api.invoke('move_plan'); } catch (e) { return fail(e); }
    if (!roots) {
      const boxes = plan.roots.map(r => ({ r, c: h('input', { type: 'checkbox', checked: r.online && r.files > 0, disabled: !r.online }) }));
      const sum = h('div', { class: 'hint' });
      const upd = () => { const sel = boxes.filter(b => b.c.checked); sum.textContent = T('{0} Dateien, {1}', nf(sel.reduce((a, b) => a + b.r.files, 0)), Util.fmtBytes(sel.reduce((a, b) => a + b.r.bytes, 0))); };
      boxes.forEach(b => b.c.onchange = upd); upd();
      const ok2 = await Ask.confirm(h('div', { class: 'srv-wiz' }, h('b', {}, T('Welche Ordner umziehen?')),
        h('p', { class: 'hint' }, T('Ziel: deine Freigabe „{0}“ am Server. Jeder Ordner kommt dort in einen eigenen Unterordner.', who.share.name)),
        h('div', { class: 'list' }, boxes.map(b => h('label', { class: 'field check' }, b.c, h('span', { class: 'fl ell' }, b.r.path),
          h('span', { class: 'hint' }, b.r.online ? T('{0} Dateien, {1}', nf(b.r.files), Util.fmtBytes(b.r.bytes)) : T('nicht erreichbar'))))),
        sum), { ok: T('Umzug starten'), kind: 'wide' });
      if (!ok2) return;
      roots = boxes.filter(b => b.c.checked).map(b => b.r.id);
      if (!roots.length) return;
    }
    try { await Api.invoke('move_start', { roots }); } catch (e) { return fail(e); }
    const sb = document.getElementById('setServer');
    if (sb) render(sb);
  }

  function init() {
    if (!Api.desktop || Api.server) return;
    Api.listen('move-progress', onProgress);
    paintSwitch();
  }
  addEventListener('DOMContentLoaded', () => setTimeout(init, 500));
  return { render, paintSwitch };
})();
