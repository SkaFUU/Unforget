// „Problem melden“ (Einstellungen → Über): eigener Text, darunter sichtbar, was mitgeht (Version, System, Geraet,
// Sprache, letzte Protokollzeilen – ohne Pfade und Namen, siehe uf_core::log). Gesendet wird nichts von selbst:
// „Per E-Mail senden“ oeffnet die Mail-App vorausgefuellt; zu lang fuer eine Mail-Adresse -> Handy: Datei ueber das
// Teilen-Menue, PC: Datei speichern und Mail oeffnen. „Kopieren“ legt alles in die Zwischenablage.
const Report = (() => {
  const { h } = Util;
  // Kontaktadresse der App – Platzhalter, bis die echte Adresse feststeht
  const CONTACT = 'support@mt-automation.at';
  async function open() {
    // Windows reicht mailto:-Adressen nur bis etwa 2000 Zeichen weiter
    const MAX_URI = App.mobile ? 60000 : 1900;
    const info = await Api.invoke('report_info').catch(() => ({ version: '?', system: '?', device: '?', lines: [] }));
    const lines = info.lines.slice(-25);
    const what = h('textarea', { rows: 5, class: 'rep-what', placeholder: T('Was hast du gerade gemacht? Was ist passiert, was hättest du erwartet?') });
    const facts = [
      `Unforget ${info.version}`,
      `${T('System')}: ${info.system}`,
      `${T('Gerät')}: ${info.device}`,
      `${T('Sprache')}: ${I18n.lang === 'en' ? 'English' : 'Deutsch'}`,
    ];
    const attach = () => [...facts, '', T('Letzte Protokollzeilen:'), ...(lines.length ? lines : ['–'])].join('\n');
    const text = () => `${T('Was ist passiert?')}\n${what.value.trim() || '–'}\n\n${attach()}\n`;
    const subject = `Unforget ${info.version}: ${T('Problem')}`;

    const close = () => { back.remove(); removeEventListener('keydown', key, true); };
    const key = e => { if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); close(); } };
    const mail = async () => {
      const full = `mailto:${CONTACT}?subject=${encodeURIComponent(subject)}&body=${encodeURIComponent(text())}`;
      // Browser (Server-Edition): Mail-Programm des Browsers; zu lang -> Text als Datei herunterladen
      if (Api.server) {
        if (full.length > MAX_URI) {
          const a = document.createElement('a');
          a.href = URL.createObjectURL(new Blob([text()], { type: 'text/plain' }));
          a.download = 'unforget-problem.txt';
          a.click();
          setTimeout(() => URL.revokeObjectURL(a.href), 5000);
          location.href = `mailto:${CONTACT}?subject=${encodeURIComponent(subject)}&body=${encodeURIComponent(T('Die Protokollzeilen stehen in der Datei „unforget-problem.txt“ – bitte an diese Mail anhängen.'))}`;
        } else location.href = full;
        close();
        return;
      }
      try {
        if (full.length <= MAX_URI) { await Api.invoke('open_system', { what: full }); close(); return; }
        if (App.mobile) { await Api.invoke('report_share', { text: text(), title: T('Problem melden') }); close(); return; }
        // PC: zu lang fuer eine Mail-Adresse – als Datei speichern, Mail mit kurzem Text oeffnen
        const path = await window.__TAURI__.dialog.save({ defaultPath: 'unforget-problem.txt', filters: [{ name: T('Textdatei'), extensions: ['txt'] }] });
        if (!path) return;
        await Api.invoke('report_save', { text: text(), path });
        const short = `${T('Was ist passiert?')}\n${what.value.trim().slice(0, 600) || '–'}\n\n${facts.join('\n')}\n\n${T('Die Protokollzeilen stehen in der Datei „unforget-problem.txt“ – bitte an diese Mail anhängen.')}\n`;
        await Api.invoke('open_system', { what: `mailto:${CONTACT}?subject=${encodeURIComponent(subject)}&body=${encodeURIComponent(short)}` });
        Api.invoke('reveal_path', { path }).catch(() => {});
        close();
      } catch (e) {
        Ask.alert(String(e) === 'keine-mail-app' ? T('Keine Mail-App gefunden. Mit „Kopieren“ kannst du den Text in eine Nachricht einfügen.') : String(e));
      }
    };
    const copy = async () => {
      try { await navigator.clipboard.writeText(text()); Files.toast(T('Kopiert – jetzt in eine Mail oder Nachricht einfügen.')); }
      catch { Ask.alert(T('Kopieren nicht möglich.')); }
    };
    const back = h('div', { class: 'ask-back', onmousedown: e => { if (e.target === back) close(); } },
      h('div', { class: 'ask wide rep' },
        h('div', { class: 'ask-text' },
          h('b', {}, T('Problem melden')),
          h('p', { class: 'hint' }, T('Beschreib kurz, was passiert ist. Darunter steht, was zusätzlich mitgeht – du siehst alles, bevor du es selbst abschickst. Es wird nichts automatisch gesendet.')),
          h('label', { class: 'rep-l' }, T('Was ist passiert?')), what,
          h('label', { class: 'rep-l' }, T('Das geht mit:')),
          h('pre', { class: 'rep-pre' }, attach()),
          h('p', { class: 'hint' }, T('Ohne Dateinamen, Pfade, Namen und Orte. An: {0}', CONTACT))),
        h('div', { class: 'ask-btns' },
          h('button', { onclick: close }, T('Schließen')),
          h('button', { onclick: copy }, T('Kopieren')),
          h('button', { class: 'primary', onclick: mail }, T('Per E-Mail senden')))));
    document.body.append(back); Ask.modal(back);
    addEventListener('keydown', key, true);
    setTimeout(() => what.focus(), 50);
  }

  return { open, CONTACT };
})();
