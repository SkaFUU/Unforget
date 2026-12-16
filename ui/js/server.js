// 0.4 Windows-App ↔ Server (Konzept 0.4, Abschnitt 4): Einstellungen → Server (Adresse), oben „Dieses Gerät |
// Mein Server“ (1.2.2: im selben Fenster) und einmal „Bibliothek auf den Server umziehen“ (E6, servermove.rs).
// Die Server-Ansicht ist der Server wie im Browser (Anmeldung dort); diese App rechnet dafür nichts.
const ServerUI = (() => {
  const { h } = Util;
  const $ = s => document.querySelector(s);
  let st = null;
  const fail = e => Ask.alert(T(String(e)));
  const nf = n => (n ?? 0).toLocaleString(I18n.lang === 'en' ? 'en' : 'de-AT');
  const url = () => App.settings.serverUrl || '';

  // ---------- 1.2.2 oben: Dieses Gerät | Mein Server (im selben Fenster) ----------
  // Die Leiste gehört zur App; darunter liegt entweder diese App oder der Server als eigene Ansicht ohne App-Rechte
  // (lib.rs server_view). Die Wahl bleibt gespeichert (serverView), beim Start geht es dort weiter.
  let mode = 'local';
  let busy = false;
  const barOk = () => Api.desktop && !Api.server && !App.mobile && !!url();

  function paintSwitch() {
    let bar = $('#srvBar');
    if (!barOk()) {
      if (bar) { bar.remove(); $('#srvDown')?.remove(); document.documentElement.classList.remove('srvbar'); Api.invoke('server_view', { show: false }).catch(() => {}); mode = 'local'; }
      return;
    }
    if (!bar) {
      bar = h('div', { id: 'srvBar' },
        h('div', { class: 'seg', role: 'group', 'aria-label': T('Dieses Gerät oder Mein Server') },
          h('button', { 'data-m': 'local', title: T('Diese App mit der Bibliothek auf diesem Gerät'), onclick: () => show('local') }, T('Dieses Gerät')),
          h('button', { 'data-m': 'server', title: T('Den Server im selben Fenster zeigen'), onclick: () => show('server') }, T('Mein Server'))),
        h('span', { class: 'hint ell srv-host' }));
      document.body.prepend(bar);
      document.documentElement.classList.add('srvbar');
    }
    bar.querySelector('.srv-host').textContent = mode === 'server' ? url().replace(/^\w+:\/\//, '') : '';
    bar.querySelectorAll('[data-m]').forEach(b => { const on = b.dataset.m === mode; b.classList.toggle('on', on); b.setAttribute('aria-pressed', String(on)); });
  }

  // nicht erreichbar: Hinweis statt Server, mit Wechsel zu „Dieses Gerät“
  function down(err) {
    $('#srvDown')?.remove();
    document.body.append(h('div', { id: 'srvDown', role: 'alert' }, h('div', { class: 'card srv-down' },
      h('b', {}, T('Mein Server ist nicht erreichbar.')),
      // rohe Meldung des Systems („os error 10061“) nur als Tooltip; angezeigt wird ein verständlicher Satz
      h('div', { class: 'hint', title: err ? String(err) : '' }, url().replace(/^\w+:\/\//, '') + (err ? ' – ' + (/os error|io:|error sending|connect|timed? ?out|dns/i.test(String(err))
        ? T('Keine Verbindung. Läuft der Server und stimmt die Adresse?') : I18n.msg(String(err))) : '')),
      h('div', { class: 'row' }, h('button', { class: 'primary', onclick: () => show('local') }, T('Zu „Dieses Gerät“ wechseln')),
        h('button', { onclick: () => show('server') }, T('Erneut versuchen'))))));
  }

  // lokale Rückfrage, während der Server zu sehen ist: zu „Dieses Gerät“ wechseln (nicht gespeichert)
  function reveal() {
    if (mode === 'server' && !$('#srvDown')) show('local', false);
  }

  async function show(m, save = true) {
    if (busy || !barOk()) return;
    busy = true;
    try {
      mode = m;
      paintSwitch();
      $('#srvDown')?.remove();
      if (save && App.settings.serverView !== m) await SettingsView.set('serverView', m);
      if (m === 'local') { await Api.invoke('server_view', { show: false }); return; }
      try { await Api.invoke('server_probe', { url: url() }); } catch (e) { await Api.invoke('server_view', { show: false }).catch(() => {}); return down(e); }
      if (mode !== 'server') return;
      await Api.invoke('server_view', { show: true, top: $('#srvBar').getBoundingClientRect().height });
    } catch (e) { fail(e); } finally { busy = false; }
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
        // 1.2.1: erste Adresse → Abschnitt „Netzlaufwerke“ gleich zeigen (nicht erst beim nächsten Öffnen)
        if (winOk() && !$('#srvDrives')) msg.after(h('h3', {}, T('Netzlaufwerke')), drivesCard());
      } catch (e) { msg.textContent = I18n.msg(String(e)); }
    };
    box.replaceChildren(
      h('div', { class: 'hint' }, T('Unforget kann auch auf einem Server im Haus laufen (z. B. am NAS). Hier verbindest du diese App damit: Oben wechselst du dann zwischen „Dieses Gerät“ und „Mein Server“, die Bibliothek hier bleibt unverändert.')),
      h('label', { class: 'field' }, h('span', { class: 'fl' }, T('Adresse')), h('div', { class: 'row' }, addr, h('button', { onclick: probe }, T('Prüfen')),
        h('button', { class: 'primary', onclick: async () => { await probe(); if (url()) show('server'); } }, T('Server zeigen')))),
      msg,
      ...(winOk() ? [h('h3', {}, T('Netzlaufwerke')), drivesCard()] : []),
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
    notePending(who.shares);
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

  // ---------- 1.2.1 Netzlaufwerke einrichten (winmap.rs) ----------
  // Bereiche des eigenen Kontos als Laufwerke im Explorer. Das Passwort lebt nur in diesem Dialog und in der
  // Windows-Anmeldeinformationsverwaltung (Rust), nie in den Einstellungen.
  const winOk = () => Api.desktop && !Api.server && /Windows/i.test(navigator.userAgent) && !!url();
  const hostOf = u => { const r = (u || '').replace(/^\w+:\/\//, '').split('/')[0]; return r.startsWith('[') ? r.slice(1, r.indexOf(']')) : r.split(':')[0]; };
  let pending = 0; // Bereiche, die nach der letzten Anmeldung noch nicht verbunden waren (Hinweis-Karte)

  function drivesCard() {
    const box = h('div', { id: 'srvDrives' },
      h('div', { class: 'hint' }, T('Alle Bereiche, auf die dein Konto Rechte hat, als Laufwerke im Explorer – dauerhaft, mit dem Namen des Bereichs.')),
      pending ? h('div', { class: 'card warnc srv-note' }, h('div', { class: 'grow' }, h('b', {}, pending === 1 ? T('Ein Bereich ist noch nicht als Laufwerk verbunden.') : T('{0} Bereiche sind noch nicht als Laufwerk verbunden.', pending))),
        h('button', { class: 'primary', onclick: () => drives() }, T('Einrichten …'))) : null,
      h('div', { class: 'row' }, h('button', { onclick: () => drives() }, T('Netzlaufwerke einrichten …'))));
    return box;
  }
  const repaintCard = () => { const old = $('#srvDrives'); if (old) old.replaceWith(drivesCard()); };

  // nach jeder Anmeldung (auch beim Umzug): fehlen noch Laufwerke? → Hinweis-Karte
  async function notePending(shares) {
    if (!winOk() || !shares) return;
    try {
      const st = await Api.invoke('wmap_state', { host: hostOf(url()), shares: shares.map(s => s.name) });
      pending = st.suggest.length;
    } catch { pending = 0; }
    repaintCard();
  }

  function codeMsg(code, letter, share, host) {
    switch (code) {
      case 85: case 1202: return T('Buchstabe {0}: ist schon belegt.', letter);
      case 1219: return T('Windows ist mit diesem Server schon unter einem anderen Namen verbunden. Bitte zuerst die anderen Laufwerke auf diesen Server trennen.');
      case 86: case 1326: return T('Name oder Passwort falsch.');
      case 67: return T('Bereich „{0}“ ist im Windows-Netz nicht erreichbar – ist am Server „Im Windows-Netz anbieten“ an?', share);
      case 53: return T('Der Server {0} ist im Windows-Netz nicht erreichbar.', host);
      case 2401: return T('Auf dem Laufwerk sind noch Dateien offen. Bitte schließen und erneut versuchen.');
      default: return T('Windows-Fehler {0}', code);
    }
  }

  // 1.2.4: nur ein Dialog zugleich (Knopf in Einstellungen, Dateien oder aus der Server-Ansicht)
  let drivesOpen = false;
  async function drives() {
    if (drivesOpen) return;
    drivesOpen = true;
    try { await drivesRun(); } finally { drivesOpen = false; }
  }
  async function drivesRun() {
    // 1. Adresse (änderbar: z. B. feste statt DHCP-Adresse) und Anmeldung. Adresse und Server-Name kommen nur aus den
    // Einstellungen dieser App, nie von der Server-Seite (1.2.4: der Knopf dort öffnet nur diesen Dialog)
    const host = h('input', { type: 'text', value: hostOf(url()), spellcheck: false, 'aria-label': T('Adresse des Servers im Windows-Netz') });
    const user = h('input', { type: 'text', value: App.settings.serverUser || '', autocomplete: 'username' });
    const pass = h('input', { type: 'password', autocomplete: 'current-password' });
    const ok1 = await Ask.confirm(h('div', { class: 'srv-wiz' }, h('b', {}, T('Netzlaufwerke einrichten')),
      h('p', {}, T('Mein Server laut Einstellungen dieser App: {0}', url().replace(/^\w+:\/\//, ''))),
      h('label', { class: 'field' }, h('span', { class: 'fl' }, T('Server')), host),
      h('div', { class: 'hint' }, T('Die Laufwerke zeigen auf diese Adresse. Hat der Server eine feste Adresse, nimm diese.')),
      h('label', { class: 'field' }, h('span', { class: 'fl' }, T('Name')), user), h('label', { class: 'field' }, h('span', { class: 'fl' }, T('Passwort')), pass),
      h('div', { class: 'hint' }, T('Das Passwort speichert Windows (Anmeldeinformationsverwaltung), nicht Unforget.'))), { ok: T('Anmelden') });
    if (!ok1) return;
    const H = host.value.trim();
    let pw = pass.value; pass.value = '';
    let who;
    try { who = await Api.invoke('server_login', { url: url(), user: user.value, pass: pw }); } catch (e) { pw = ''; return fail(e); }
    const shares = who.shares || [];
    if (!shares.length) { pw = ''; return Ask.alert(T('Dein Konto hat am Server keine Bereiche.')); }

    // 2. Liste: verbunden / neu (Haken + Buchstabe) / veraltet; „Trennen“ wirkt sofort und zeichnet neu
    const list = h('div', { class: 'list wmap' });
    let rows = [];
    const paint = async () => {
      let st;
      try { st = await Api.invoke('wmap_state', { host: H, shares: shares.map(s => s.name) }); } catch (e) { list.replaceChildren(h('div', { class: 'hint' }, I18n.msg(String(e)))); return; }
      const sug = Object.fromEntries(st.suggest);
      const cut = d => h('button', { onclick: async () => {
        let code; try { code = await Api.invoke('wmap_disconnect', { letter: d.letter }); } catch (e) { return fail(e); }
        if (code) Ask.alert(codeMsg(code, d.letter, d.share, d.host)); else paint();
      } }, T('Trennen'));
      const right = l => l >= 2 ? T('lesen und schreiben') : T('nur lesen');
      rows = [];
      const items = shares.map(s => {
        const d = st.drives.find(x => x.same && x.share.toLowerCase() === s.name.toLowerCase());
        if (d) return h('div', { class: 'field check' }, h('span', { class: 'fl ell' }, h('b', {}, s.name), ' ', h('span', { class: 'hint' }, right(s.level))),
          h('span', { class: 'hint' }, d.host.toLowerCase() === H.toLowerCase() ? T('verbunden als {0}:', d.letter) : T('verbunden als {0}: (über {1})', d.letter, d.host)), cut(d));
        const c = h('input', { type: 'checkbox', checked: !!sug[s.name] });
        const sel = h('select', { 'aria-label': T('Laufwerksbuchstabe für {0}', s.name) }, st.free.map(l => h('option', { value: l, selected: l === sug[s.name] }, l + ':')));
        rows.push({ s, c, sel });
        return h('label', { class: 'field check' }, c, h('span', { class: 'fl ell' }, h('b', {}, s.name), ' ', h('span', { class: 'hint' }, right(s.level))), sel);
      });
      const stale = st.drives.filter(d => d.same && !d.known).map(d => h('div', { class: 'field check' },
        h('span', { class: 'fl ell' }, h('b', {}, d.letter + ': '), d.remote), h('span', { class: 'hint' }, T('veraltet – den Bereich gibt es nicht mehr')), cut(d)));
      list.replaceChildren(...items, ...(stale.length ? [h('div', { class: 'hint' }, T('Veraltete Laufwerke auf diesen Server:')), ...stale] : []));
    };
    await paint();
    const ok2 = await Ask.confirm(h('div', { class: 'srv-wiz' }, h('b', {}, T('Bereiche als Laufwerke verbinden')),
      h('p', { class: 'hint' }, '\\\\' + H), list), { ok: T('Verbinden'), kind: 'wide' });
    const pick = rows.filter(r => r.c.checked).map(r => ({ share: r.s.name, letter: r.sel.value }));
    if (!ok2 || !pick.length) { pw = ''; return notePending(shares); }
    const dup = pick.map(p => p.letter).find((l, i, a) => a.indexOf(l) !== i);
    if (dup) { pw = ''; return Ask.alert(T('Buchstabe {0}: ist doppelt gewählt.', dup)); }

    // 3. verbinden und Ergebnis zeigen
    let res;
    try { res = await Api.invoke('wmap_connect', { host: H, user: who.smb || user.value, pass: pw, items: pick }); } catch (e) { pw = ''; return fail(e); }
    pw = '';
    const bad = res.filter(r => r.code);
    const good = res.length - bad.length;
    Ask.alert(h('div', {}, h('b', {}, good === 1 ? T('Ein Laufwerk verbunden.') : good ? T('{0} Laufwerke verbunden.', good) : T('Nichts verbunden.')),
      bad.map(r => h('p', {}, r.share + ': ' + codeMsg(r.code, r.letter, r.share, H)))));
    notePending(shares);
  }

  function init() {
    if (!Api.desktop || Api.server) return;
    Api.listen('move-progress', onProgress);
    // 1.2.4: Knopf „Netzlaufwerke einrichten …“ in der Server-Ansicht (lib.rs fängt die Scheinadresse ab) –
    // kurz zu „Dieses Gerät“ (nicht gespeichert), dann der Dialog dieser App
    Api.listen('srv-netdrives', () => { if (!winOk() || drivesOpen) return; reveal(); drives(); });
    paintSwitch();
    // 1.2.2: dort weiter, wo zuletzt (Server nicht erreichbar → Hinweis mit Wechsel)
    if (barOk() && App.settings.serverView === 'server') show('server', false);
  }
  addEventListener('DOMContentLoaded', () => setTimeout(init, 500));
  return { render, paintSwitch, reveal, drives, winOk };
})();
