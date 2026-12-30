// Updates 🌐: beim ersten Start einmal fragen, ob automatisch gesucht werden soll (Vorauswahl: nein).
// Automatisch = beim Start bei GitHub nachsehen. Sonst nur ueber „Jetzt nach Updates suchen“ in den Einstellungen.
// Installiert wird nur ein vom Herausgeber signiertes Update (prueft der Rust-Teil).
// Server (0.4.3, nur Verwalter): der Server selbst sucht einmal am Tag (uf-server update.rs), die Oberflaeche zeigt
// den Hinweis, „Jetzt aktualisieren“ (Einstellungen → Über) und danach das Ergebnis: aktualisiert, zurückgetauscht
// (neue Version startete nicht) oder abgebrochen (z. B. Prüfsumme). Normale Benutzer sehen nichts davon.
const Update = (() => {
  const { h } = Util;
  let busy = false;

  // Einmalige Frage beim ersten Start
  async function ask() {
    if (App.settings.updateAsked) return;
    const yes = await Ask.confirm(
      T('Automatisch nach Updates suchen?\n\nUnforget fragt dann beim Start bei GitHub nach, ob es eine neue Version gibt. Dabei wird nur die übliche Anfrage gesendet (IP-Adresse, Programmversion) – keine Fotos, Namen oder sonstigen Daten.\n\nDu kannst das jederzeit in den Einstellungen ändern oder dort selbst nach Updates suchen.'),
      // Vorauswahl „Nein“: Enter und Esc = nein, „Ja“ nur per Klick
      { ok: T('Nein'), cancel: null, extra: [{ label: T('Ja, automatisch'), value: 'yes' }] });
    await SettingsView.set('updateAuto', yes === 'yes');
    await SettingsView.set('updateAsked', true);
  }

  // Der Updater meldet auf Englisch und technisch: ins Protokoll damit, der Nutzer bekommt einen klaren Satz
  function report(e, start, show = true) {
    const s = String(e);
    Api.log('update', s);
    if (!show) return;
    if (/^(Kein Update gefunden|Testbuild)/.test(s)) return Ask.alert(s);
    const why = /minisign|signature|signed|base64|Invalid (symbol|byte|last|padding|input)/i.test(s) ? T('Das Paket ist nicht richtig signiert und wurde nicht installiert.')
      : /error sending request|valid release JSON|request failed|connect|timed? ?out|dns|decoding response/i.test(s) ? T('Der Update-Server ist nicht erreichbar. Bitte Internetverbindung prüfen und später noch einmal versuchen.')
      : T('Bitte später noch einmal versuchen.');
    return Ask.alert(start + ' ' + why + '\n\n' + T('Es wurde nichts verändert.'));
  }

  // Nach Updates suchen; manual: auch „aktuell“ bzw. Fehler melden
  async function check(manual = false) {
    if (Api.server) return srvCheck(manual);
    if (busy) return;
    busy = true;
    try {
      const u = await Api.invoke('update_check');
      if (!u) { if (manual) await Ask.alert(T('Unforget ist aktuell (Version {0}).', await Api.invoke('app_version'))); return; }
      const text = T('Version {0} ist verfügbar (installiert: {1}).', u.version, u.current) + (u.notes ? '\n\n' + u.notes : '') +
        '\n\n' + T('Jetzt installieren? Unforget wird dafür kurz beendet und startet danach neu.');
      if (await Ask.confirm(text, { ok: T('Jetzt installieren'), cancel: T('Später') })) await install();
    } catch (e) {
      report(e, T('Die Suche nach Updates ist fehlgeschlagen.'), manual);
    } finally { busy = false; }
  }

  async function install() {
    if (!await App.mayQuit()) return;
    const bar = h('i'), info = h('div', { class: 'hint' }, T('Lade herunter …'));
    const back = h('div', { class: 'ask-back' },
      h('div', { class: 'ask' }, h('div', { class: 'ask-text' }, T('Update wird installiert')), h('div', { class: 'upd-bar' }, bar), info));
    document.body.append(back); Ask.modal(back);
    const off = await Api.listen('update-progress', ([done, total]) => {
      const mb = x => (x / 1048576).toFixed(1).replace('.', I18n.lang === 'de' ? ',' : '.');
      if (total) bar.style.width = (100 * done / total).toFixed(1) + '%';
      info.textContent = total ? T('{0} von {1} MB', mb(done), mb(total)) : T('{0} MB', mb(done));
    });
    try {
      await Api.invoke('update_install');   // beendet Unforget, der Installer startet es neu
    } catch (e) {
      back.remove();
      report(e, T('Das Update ist fehlgeschlagen.'));
    } finally { off?.(); }
  }

  // ---------------------------------------------------------------- Server (0.4.3)
  async function srv(body) {
    const r = await fetch('api/update', { method: 'POST', credentials: 'same-origin', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
    if (r.status === 401) { location.href = 'login'; throw 'Bitte anmelden'; }
    const t = await r.text();
    if (!r.ok) throw t || r.statusText;
    return JSON.parse(t);
  }
  const LATER = 'ufUpdLater';
  const pref = (k, v) => { try { if (v === undefined) return localStorage.getItem(k); localStorage.setItem(k, v); } catch { return null; } };

  // Wie aktualisiert man diesen Server, wenn nicht über den Knopf?
  function howText(st) {
    if (st.mode === 'docker') return T('Dieser Server läuft in Docker. Aktualisieren im Ordner mit docker-compose.yml: {0}', st.cmd);
    if (st.mode === 'manual') return T('Aktualisieren als root auf dem Server: {0}', st.cmd);
    return '';
  }
  // 1.1.0 (A9 K4): derselbe Hinweis als Element – Befehl als Code ohne Umbruch, mit Kopieren-Knopf
  function howNode(st) {
    const mark = '\u0001';
    const [pre, post = ''] = howText({ ...st, cmd: mark }).split(mark);
    const btn = h('button', { class: 'small', onclick: async () => {
      try { await navigator.clipboard.writeText(st.cmd); }
      catch {
        // http im eigenen Netz: keine Clipboard-API, daher der alte Weg
        const ta = h('textarea', { style: 'position:fixed;left:-9999px' }, st.cmd);
        document.body.append(ta); ta.select(); document.execCommand('copy'); ta.remove();
      }
      btn.textContent = T('Kopiert');
      setTimeout(() => { if (btn.isConnected) btn.textContent = T('Kopieren'); }, 1600);
    } }, T('Kopieren'));
    return h('div', { class: 'hint upd-how' }, pre, h('code', { class: 'upd-cmd' }, st.cmd), post, ' ', btn);
  }
  const newText = st => T('Neue Version {0} verfügbar (installiert: {1}).', st.latest.version, st.current) + (st.latest.notes ? '\n\n' + st.latest.notes : '');

  // Hinweis (einmal je Version und Browser; „Später“ merkt sich die Version – in Einstellungen → Über bleibt er)
  async function offer(st, manual = false) {
    if (st.mode !== 'ui') {
      await Ask.alert(h('div', {}, newText(st), h('div', { class: 'upd-how-gap' }), howNode(st)));
      pref(LATER, st.latest.version);
      return;
    }
    const go = await Ask.confirm(newText(st) + '\n\n' + T('Der Server startet dafür kurz neu. Die vorige Version wird aufbewahrt – startet die neue nicht, geht es automatisch zurück.'),
      { ok: T('Jetzt aktualisieren'), cancel: T('Später') });
    if (go) await srvInstall(st);
    else if (!manual) pref(LATER, st.latest.version);
  }

  async function srvCheck(manual) {
    if (busy) return;
    busy = true;
    try {
      const st = await srv({ op: 'check' });
      if (st.newer) await offer(st, true);
      else if (manual) await Ask.alert(T('Unforget ist aktuell (Version {0}).', st.current));
    } catch (e) {
      if (manual) Ask.alert(String(e));
    } finally { busy = false; render(); }
  }

  const STEP = {
    fetch: 'Neue Version wird gesucht …', download: 'Lade herunter …', verify: 'Prüfsumme wird geprüft …', backup: 'Vorige Version wird aufbewahrt …',
    install: 'Wird installiert …', check: 'Neue Version startet …', rollback: 'Neue Version startet nicht – zurück zur vorigen …',
  };

  // „Jetzt aktualisieren“: Helfer anstoßen, warten, bis der Dienst wieder antwortet und unforget-update fertig ist
  async function srvInstall(st) {
    const before = st.run?.at || '';
    const info = h('div', { class: 'hint' }, T('Update wird vorbereitet …'));
    const back = h('div', { class: 'ask-back' },
      h('div', { class: 'ask' }, h('div', { class: 'ask-text' }, T('Wird aktualisiert …')), h('div', { class: 'upd-bar busy' }, h('i')), info,
        h('div', { class: 'hint' }, T('Die Seite lädt danach von selbst neu. Unforget ist dabei kurz nicht erreichbar.'))));
    back.id = 'updProgress';
    document.body.append(back); Ask.modal(back);
    try { await srv({ op: 'install' }); } catch (e) { back.remove(); Ask.alert(String(e)); return; }
    const t0 = Date.now();
    for (;;) {
      await new Promise(r => setTimeout(r, 2000));
      let s = null;
      try { s = await srv({ op: 'state' }); } catch { info.textContent = T('Server startet neu …'); }
      const run = s?.run;
      if (run && run.at !== before) {
        if (run.state === 'running') info.textContent = T(STEP[run.step] || 'Wird aktualisiert …');
        else if (run.state === 'ok' && s.current === run.to) { location.reload(); return; }
        else if (run.state !== 'ok') { back.remove(); await result(s); render(); return; }
      }
      if (Date.now() - t0 > 15 * 60000) {
        back.remove();
        Ask.alert(T('Das Update dauert ungewöhnlich lange. Stand auf dem Server: journalctl -t unforget-update'));
        return;
      }
    }
  }

  // Ergebnis eines Updates, das hier noch niemand gesehen hat: einmal zeigen (true = gezeigt)
  async function result(st) {
    const run = st.run;
    if (!run?.at || run.at === st.seen || !['ok', 'rolledback', 'failed', 'current'].includes(run.state)) return false;
    if (run.state === 'current' && !run.ui) return false;
    await srv({ op: 'seen', at: run.at }).catch(() => {});
    if (run.state === 'ok') { Files.toast(T('Aktualisiert auf {0}.', run.to)); return true; }
    if (run.state === 'current') { await Ask.alert(T('Unforget ist aktuell (Version {0}).', st.current)); return true; }
    if (run.state === 'rolledback') {
      await Ask.alert(T('Das Update auf {0} ist fehlgeschlagen: Die neue Version ist nicht richtig gestartet. Unforget läuft wieder mit {1} wie vorher, es ist nichts verloren.\n\nDen Grund zeigt der Server mit: journalctl -t unforget-update', run.to || '?', run.from || st.current));
      return true;
    }
    const why = {
      checksum: T('Die Prüfsumme des Pakets stimmt nicht.'),
      download: T('Die neue Version ließ sich nicht herunterladen.'),
      space: T('Auf dem Server ist zu wenig Platz, um die vorige Version aufzubewahren.'),
      url: T('Die Adresse des Pakets ist nicht erlaubt.'),
      package: T('Das Paket ist unvollständig.'),
    }[run.step] || T('Fehler: {0}', run.step);
    await Ask.alert(T('Update abgebrochen. {0} Es wurde nichts verändert – Unforget läuft weiter mit {1}.', why, st.current));
    return true;
  }

  // Einstellungen → Über (nur Verwalter): Stand, Knöpfe, Schalter
  let box = null;
  async function render(el) {
    if (el) box = el;
    if (!box || !box.isConnected || !Api.server || App.role !== 'admin') return;
    let st;
    try { st = await srv({ op: 'state' }); } catch { return; }
    if (!st.current) return;
    const toggle = (on, label, help, fn) => h('label', { class: 'field check' },
      h('input', { type: 'checkbox', checked: !!on, onchange: async e => { try { await srv({ op: 'set', ...fn(e.target.checked) }); } catch (x) { Ask.alert(String(x)); } render(); } }),
      h('span', { class: 'fl' }, label), help ? h('span', { class: 'hint' }, help) : null);
    const when = st.lastCheck ? Util.fmtDateTime(new Date(st.lastCheck)) : '';
    box.replaceChildren(...[
      h('h3', {}, T('Updates')),
      st.newer
        ? h('div', { class: 'note upd-note' }, Util.icon('i-info'), h('div', { class: 'grow' },
            h('b', {}, T('Neue Version {0} verfügbar (installiert: {1}).', st.latest.version, st.current)),
            st.latest.notes ? h('div', { class: 'hint upd-notes' }, st.latest.notes) : null,
            st.mode === 'ui' ? null : howNode(st)))
        : h('div', { class: 'hint' }, st.error ? T('Letzte Prüfung fehlgeschlagen: {0}', st.error) : when ? T('Unforget ist aktuell (geprüft {0}).', when) : ''),
      h('div', { class: 'row' },
        st.newer && st.mode === 'ui' ? h('button', { class: 'primary', onclick: () => srvInstall(st) }, T('Jetzt aktualisieren')) : null,
        h('button', { onclick: () => srvCheck(true) }, T('Jetzt nach Updates suchen'), Util.online())),
      toggle(st.check === true, T('Einmal am Tag nach Updates suchen'),
        T('Der Server fragt bei GitHub nach einer neuen Version (dabei gehen nur IP-Adresse und Programmversion mit). Den Hinweis sehen nur Verwalter.'),
        on => ({ check: on })),
      st.mode === 'ui' ? toggle(st.auto, T('Automatisch aktualisieren'),
        T('Nachts, nur wenn gerade nichts eingelesen oder abgeglichen wird. Die vorige Version bleibt aufbewahrt; startet die neue nicht, geht es automatisch zurück.'),
        on => ({ auto: on })) : null].filter(Boolean));
  }

  // Verwalter am Server: Ergebnis zeigen, einmal fragen, Hinweis auf eine neue Version
  async function srvStart() {
    let st;
    try { st = await srv({ op: 'state' }); } catch { return; }
    if (!st.current) return;   // kein Verwalter
    if (await result(st)) return;
    if (st.check == null) {
      const yes = await Ask.confirm(
        T('Soll der Server einmal am Tag nach Updates suchen?\n\nEr fragt dann bei GitHub nach, ob es eine neue Version gibt. Dabei geht nur die übliche Anfrage mit (IP-Adresse, Programmversion) – keine Fotos, Namen oder sonstigen Daten. Den Hinweis sehen nur Verwalter; installiert wird erst nach Rückfrage.\n\nÄndern unter Einstellungen → Über.'),
        { ok: T('Nein'), cancel: null, extra: [{ label: T('Ja, automatisch'), value: 'yes' }] });
      st = await srv({ op: 'set', check: yes === 'yes' }).catch(() => st);
      if (yes === 'yes') st = await srv({ op: 'check' }).catch(() => st);
    }
    if (st.newer && pref(LATER) !== st.latest.version) await offer(st);
  }

  // Beim Start: erst fragen, dann (wenn erlaubt) nach einer kurzen Pause nachsehen
  async function start() {
    if (Api.server) return srvStart();
    // 1.2.7 S-1: der Testbuild aktualisiert nie (Rust sperrt es), also auch nicht danach fragen
    if (await Api.invoke('test_build').catch(() => false)) return;
    await ask();
    if (App.settings.updateAuto) setTimeout(() => check(false), 15000);
  }

  return { start, check, render };
})();
