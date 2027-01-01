// Einstellungen: Bibliothek (Ordner), Indexieren, Aufnahmedatum, Online-Funktionen.
// Werte liegen in der Datenbank (setting); hier nur Anzeige und Aendern.
const SettingsView = (() => {
  const { h } = Util;
  const DEFAULTS = { utcPrefixes: 'PXL_', videoDateFromName: true, threads: 0, rescanMinutes: 10, tiles: false,
    clip: true, clipDevice: 'cpu', ocr: true, ocrDevice: 'cpu',
    faces: true, faceDevice: 'cpu', faceMinSize: 40, faceThreshold: 0.5, faceWindow: 12, faceMinGroup: 3, faceUseLib: true,
    homeAuto: true, nearKm: 5, autoDaily: true, dailyMinDays: 20, dailyRadiusKm: 1.5, vacEnabled: true, vacKm: 50, vacMinDays: 2, vacMaxGap: 3,
    tripEnabled: true, tripMinPics: 3, workEnabled: true, workRuleEnabled: true, workNoWeekend: true, workMaxPerDay: 5, workSamePlace: true,
    includeNoGps: true, geocode: false, customCats: [], updateAuto: false,
    idxCharging: false, idxWindow: false, idxFrom: '22:00', idxTo: '06:00', backupDir: '', backupKeep: 7 };
  let gpuList = null;
  // Zusatzpakete (Modelle): am PC im Programm, am Handy auf Wunsch
  let packs = null;
  const packProg = {};
  const packText = id => ({
    // Gesichter erkennt seit 0.3.0 nur noch PC/Server; ein früher geladenes Paket lässt sich hier noch entfernen
    faces: [T('Gesichter'), T('Wird am Handy nicht mehr gebraucht – Gesichter erkennt der PC oder Server.')],
    ocr: [T('Texterkennung'), T('Liest Kassenzettel, Scans und Fotos von Dokumenten.')],
    clip: [T('Inhaltssuche'), T('Findet Fotos nach dem, was darauf zu sehen ist. Groß – am besten im WLAN laden.')],
  })[id] || [id, ''];
  function packsBox() {
    const box = h('div', { class: 'packs' });
    const draw = () => box.replaceChildren(...(packs || []).filter(p => p.id !== 'faces' || (p.installed && !p.builtin)).map(p => {
      const [name, desc] = packText(p.id);
      const mb = (p.size / 1e6).toLocaleString(Util.locale(), { maximumFractionDigits: 0 }) + ' MB';
      const pr = packProg[p.id];
      let act;
      if (p.builtin) act = h('span', { class: 'hint' }, T('im Programm enthalten'));
      else if (pr) act = h('div', { class: 'pack-bar' }, h('i', { style: `width:${pr.total ? (100 * pr.done / pr.total).toFixed(1) : 0}%` }), h('span', {}, pr.err ? T(pr.err) : T('lade … {0}', Math.round(100 * pr.done / (pr.total || 1)) + ' %')));
      else if (p.installed) act = h('button', { onclick: async () => {
        if (!await Ask.confirm(T('Paket „{0}“ entfernen? Es lässt sich jederzeit wieder laden. Schon erkannte Gesichter, Texte usw. bleiben gespeichert.', name), { ok: T('Entfernen'), danger: true })) return;
        await Api.invoke('packs_remove', { id: p.id }).catch(e => Ask.alert(String(e)));
        packs = null; render();
      } }, T('Entfernen'));
      else act = h('button', { class: 'primary', onclick: async () => {
        if (!await Ask.confirm(T('„{0}“ herunterladen ({1})?\n\nGeladen wird nur diese Datei von GitHub (SkaFUU/Unforget), geprüft mit einer festen Prüfsumme. Es werden keine Fotos oder Daten gesendet.', name, mb), { ok: T('Herunterladen') })) return;
        packProg[p.id] = { done: 0, total: p.size };
        draw();
        try { await Api.invoke('packs_install', { id: p.id }); delete packProg[p.id]; Files.toast(T('„{0}“ ist installiert.', name)); packs = null; render(); }
        catch (e) { packProg[p.id] = { ...packProg[p.id], err: String(e) }; draw(); setTimeout(() => { delete packProg[p.id]; draw(); }, 8000); }
      } }, T('Herunterladen') + ' · ' + mb);
      return h('div', { class: 'pack' }, h('div', { class: 'pack-main' }, h('b', {}, name), h('div', { class: 'hint' }, desc)), act);
    }));
    box.draw = draw;
    draw();
    return box;
  }
  let packBox = null;
  Api.listen('pack-progress', ([id, done, total]) => { if (packProg[id] && !packProg[id].err) { packProg[id] = { done, total }; packBox?.draw(); } });
  let box;

  async function load() {
    App.settings = { ...DEFAULTS, ...(await Api.invoke('settings_get').catch(() => ({}))) };
  }
  const set = async (key, value) => {
    const old = App.settings[key];
    App.settings[key] = value;
    // 1.2.6: abgelehnt (z. B. Sicherungsziel im Datenordner) -> alten Wert behalten, Grund zeigen
    try { await Api.invoke('settings_set', { key, value }); } catch (e) { App.settings[key] = old; Ask.alert(I18n.msg(String(e))); return false; }
    // „Wann einlesen“: Uhrzeiten ein-/ausblenden, Karte in „Fotos“ nachziehen
    if (key.startsWith('idx')) { setTimeout(() => { render(); Onboard.refresh(); }, 600); }
    if (key === 'ocr') render();
    if (key === 'faceUseLib' && !value) Api.invoke('people_forget').catch(e => Ask.alert(String(e)));
  };

  function field(label, input, help) {
    return h('label', { class: 'field' }, h('span', { class: 'fl' }, label), input, help ? h('span', { class: 'hint' }, help) : null);
  }
  function check(key, label, help, online = false) {
    const i = h('input', { type: 'checkbox', checked: !!App.settings[key], onchange: e => set(key, e.target.checked) });
    return h('label', { class: 'field check' }, i, h('span', { class: 'fl' }, label, online ? Util.online() : null), help ? h('span', { class: 'hint' }, help) : null);
  }

  function num(key, label, min, step, help) {
    return field(label, h('input', { type: 'number', min, step, value: App.settings[key],
      onchange: e => set(key, Math.max(min, Number.isFinite(+e.target.value) && e.target.value !== '' ? +e.target.value : DEFAULTS[key])) }), help);
  }

  async function addFolder() {
    if (await MediaAccess.explain()) return;
    const p = await Api.pickFolder().catch(() => null);
    if (!p) return;
    try { await Api.invoke('library_add', { path: p }); } catch (e) { Ask.alert(String(e)); }
    render();
  }

  // Lizenzen: Auswahl der Datei, Text darunter
  async function showLicenses() {
    const list = await Api.invoke('licenses').catch(() => []);
    if (!list.length) return Ask.alert(T('Keine Lizenzdateien gefunden.'));
    const name = n => n.replace(/^LICENSE-|^THIRD-PARTY-/, '').replace(/\.txt$/, '');
    const label = n => n === 'LICENSE-unforget.txt' ? 'Unforget' : n.startsWith('THIRD-PARTY-rust') ? T('Rust-Bibliotheken (Liste)') : name(n);
    const pre = h('pre', { class: 'lic-text' }, list[0][1]);
    const models = h('p', { class: 'hint' }, T('Eingebaute Modelle: YuNet und SFace (Gesichter), SigLIP 2 von Google (Inhaltssuche), PP-OCRv5 von PaddlePaddle (Texterkennung). Die Symbole der Oberfläche sind eigene Zeichnungen.'));
    const sel = h('select', { onchange: e => { pre.textContent = list[+e.target.value][1]; pre.scrollTop = 0; } },
      list.map(([n], i) => h('option', { value: i }, label(n))));
    await Ask.alert(h('div', { class: 'lic' }, h('b', {}, T('Lizenzen')), models, sel, pre), { kind: 'wide lic-dlg' });
  }

  // ---------- Speicherort und Sicherung ----------
  // 0.4.5: Hinweis auf doppelte Dateien („n doppelte Dateien · x GB“, wie der Speicher-Hinweis bei Google Files).
  // Lädt nach (ganzer Inhaltsvergleich kann dauern), die Seite wartet nicht; ohne Kopien bleibt er unsichtbar.
  function dupHint(nf) {
    const box = h('div', { class: 'dup-hint', hidden: true });
    Api.invoke('dups_list').then(l => {
      if (!l?.files) return;
      box.replaceChildren(h('h3', {}, T('Doppelte Dateien')),
        h('div', { class: 'row' }, h('span', { class: 'grow' }, T('{0} doppelte Dateien · {1}', nf(l.files), Util.fmtBytes(l.bytes)).replace(/(\d) /g, '$1 ')),
          h('button', { onclick: () => Tools.open('dups') }, T('Ansehen …'))));
      box.hidden = false;
    }).catch(() => {});
    return box;
  }

  function storageSection(si) {
    const run = async (cmd, args) => { try { await Api.invoke(cmd, args); } catch (e) { Ask.alert(String(e)); } };
    const moveDb = async () => {
      const dir = await Api.pickFolder().catch(() => null);
      if (!dir) return;
      if (!await Ask.confirm(T('Datenbank nach „{0}“ verschieben? Unforget startet danach neu. Die bisherige Datei bleibt als Reserve liegen.', dir + '\\Unforget'))) return;
      run('storage_move_db', { dir });
    };
    const moveCache = async () => {
      const dir = await Api.pickFolder().catch(() => null);
      if (!dir) return;
      if (!await Ask.confirm(T('Vorschaubilder nach „{0}“ kopieren? Das kann bei vielen Fotos ein paar Minuten dauern, Unforget startet danach neu.', dir + '\\Unforget-Vorschaubilder'))) return;
      Files.toast(T('Kopiere Vorschaubilder …'));
      run('storage_move_cache', { dir });
    };
    const reset = async what => {
      if (!await Ask.confirm(T('Wieder den Standard-Ort verwenden? Unforget startet danach neu.'))) return;
      run('storage_reset', { what });
    };
    const backupDir = async () => {
      const dir = await Api.pickFolder().catch(() => null);
      if (!dir) return;
      await set('backupDir', dir);
      await run('backup_now');
      render();
    };
    const place = (label, path, isDefault, help, onMove, what) => h('div', { class: 'store' },
      h('div', {}, h('b', {}, label), ' ', h('span', { class: 'hint' }, isDefault ? T('(Standard)') : '')),
      h('div', { class: 'path' }, path),
      h('div', { class: 'hint' }, help),
      h('div', { class: 'row' }, h('button', { onclick: onMove }, T('Verschieben …')), isDefault ? null : h('button', { onclick: () => reset(what) }, T('Standard-Ort'))));
    return [
      h('h3', { id: 'setStorage' }, T('Speicherort und Sicherung')),
      place(T('Datenbank (Namen, Gesichter, Alben, Favoriten)'), si.data, si.data_default,
        T('Nur auf ein Laufwerk in diesem Gerät (z. B. D:). Auf einem Netzlaufwerk ist die Datenbank nicht sicher – dafür gibt es unten die Sicherung.'), moveDb, 'data'),
      place(T('Vorschaubilder'), si.cache, si.cache_default,
        T('Überall möglich, auch auf einem Netzlaufwerk (dann blättert es etwas langsamer). Geht dort etwas verloren, rechnet Unforget die Bilder neu.') + (si.cache_remote ? ' ' + T('Liegt gerade auf einem Netzlaufwerk.') : ''), moveCache, 'cache'),
      h('h3', {}, T('Sicherung der Datenbank')),
      h('div', { class: 'hint' }, T('Einmal am Tag legt Unforget eine Kopie der Datenbank in einen Ordner deiner Wahl – gern ein Netzlaufwerk oder NAS. Die Fotos selbst sind nicht dabei, nur was Unforget über sie weiß (Namen, Gesichter, Alben …).')),
      h('div', { class: 'row' },
        si.backup_dir ? h('span', Util.tipped({}, si.backup_dir), h('b', {}, Util.baseName(si.backup_dir)), h('span', { class: 'hint path' }, ' ' + si.backup_dir)) : h('span', { class: 'path' }, T('kein Ordner gewählt')),
        h('button', { onclick: backupDir }, si.backup_dir ? T('Anderer Ordner …') : T('Ordner wählen …')),
        si.backup_dir ? h('button', { onclick: async () => { await run('backup_now'); Files.toast(T('Gesichert.')); render(); } }, T('Jetzt sichern')) : null,
        si.backup_dir ? h('button', { onclick: async () => { await set('backupDir', ''); render(); } }, T('Aus')) : null),
      si.backup_dir ? num('backupKeep', T('Sicherungen aufheben'), 1, 1) : null,
      si.backup_error ? h('div', { class: 'warn' }, T('Letzte Sicherung fehlgeschlagen: {0}', I18n.msg(si.backup_error))) : null,
      si.backups.length ? h('div', { class: 'backups' }, si.backups.map(b => h('div', { class: 'row' },
        h('span', {}, Util.fmtDateTime(new Date(b.time))), h('span', { class: 'hint' }, Util.fmtBytes(b.size)),
        h('button', { onclick: async () => {
          if (!await Ask.confirm(T('Die Datenbank vom {0} wiederherstellen? Alles, was du seither geändert hast (Namen, Alben …), geht verloren. Die jetzige Datenbank bleibt als Reserve liegen. Unforget startet danach neu.', Util.fmtDateTime(new Date(b.time))), { ok: T('Wiederherstellen') })) return;
          run('backup_restore', { path: b.path });
        } }, T('Wiederherstellen'))))) : null,
    ];
  }
  Api.listen('storage-progress', ([d, t]) => Files.toast(T('Kopiere Vorschaubilder … {0} / {1}', d.toLocaleString(Util.locale()), t.toLocaleString(Util.locale()))));

  async function render() {
    if (!box) return;
    const syncMe = (await Api.invoke('sync_state').catch(() => null))?.me || null;
    const autostart = Api.desktop ? await Api.invoke('autostart_get').catch(() => false) : false;
    const openWeb = Util.openWeb;
    if (!gpuList) gpuList = await Api.invoke('gpus').catch(() => []);
    packs = await Api.invoke('packs_list').catch(() => []);
    packBox = packsBox();
    const st = await Api.invoke('stats').catch(() => null);
    const cs = await Api.invoke('clip_status').catch(() => null);
    const version = await Api.invoke('app_version').catch(() => '?');
    // Build (Commit, Baudatum) – unterscheidet Stände derselben Versionsnummer (M08)
    const build = await Api.invoke('app_build').catch(() => '');
    const io = await Api.invoke('index_overview').catch(() => null);
    const si = await Api.invoke('storage_info').catch(() => null);
    // Handy: „Zugriff auf alle Dateien“ (Dokumente lesen, Fotos drehen/loeschen/ordnen)
    const access = App.mobile ? await Api.invoke('files_access').catch(() => true) : true;
    const time = key => h('input', { type: 'time', value: App.settings[key], onchange: e => e.target.value && set(key, e.target.value) });
    const nf = x => (x || 0).toLocaleString(Util.locale());
    const threads = h('input', { type: 'number', min: 0, max: 32, value: App.settings.threads, onchange: e => set('threads', Math.max(0, +e.target.value || 0)) });
    const utc = h('input', { type: 'text', value: App.settings.utcPrefixes, onchange: e => set('utcPrefixes', e.target.value) });
    // Grafikkarte: ein Schalter statt Geraeteauswahl (nimmt die erste Grafikkarte; Schluessel clipDevice/ocrDevice bleiben)
    const gpuSwitch = (key, label) => (gpuList || []).length ? h('label', { class: 'field check' },
      h('input', { type: 'checkbox', checked: String(App.settings[key] || 'cpu').startsWith('gpu'),
        onchange: e => set(key, e.target.checked ? 'gpu:' + gpuList[0][0] : 'cpu') }),
      h('span', { class: 'fl' }, label), h('span', { class: 'hint' }, T('Grafikkarte: {0}. Meist ist der Prozessor gleich schnell – nur bei sehr vielen Fotos ausprobieren.', gpuList[0][1]))) : null;
    // Gesichter: „streng ↔ locker“ statt Zahl (gleicher Schluessel faceThreshold, 0.40–0.60)
    const strict = h('div', { class: 'set-slider' },
      h('span', { class: 'hint' }, T('streng')),
      h('input', { type: 'range', min: 0.4, max: 0.6, step: 0.01, value: App.settings.faceThreshold, onchange: e => set('faceThreshold', +e.target.value) }),
      h('span', { class: 'hint' }, T('locker')));

    // Aufbau (docs/konzept-bedienung.md, Abschnitt 7): jede Einstellung hat genau EIN Zuhause.
    // Nicht hier: Ordner (→ „Ordner“), Handys und Sicherungsordner (→ „Handys“ bzw. am Handy „Sichern“),
    // Album-Regeln (→ Alben), Zonen (→ Karte).
    // Seltene Feinheiten stehen je Abschnitt unter „Weitere Optionen“ (früher eigener Abschnitt „Erweitert“).
    const more = (...kids) => h('details', { class: 'set-more' }, h('summary', {}, T('Weitere Optionen')), ...kids.flat(3).filter(Boolean));
    const goto = (view, label) => h('button', { class: 'link', onclick: () => App.show(view) }, label);
    const devName = h('input', { type: 'text', value: App.settings.deviceName || '', placeholder: syncMe?.name || '', maxlength: 60,
      onchange: e => set('deviceName', e.target.value.trim()) });
    const S = [
      { id: 'general', title: T('Allgemein'), desc: App.mobile ? T('Darstellung, Sprache, Name dieses Geräts') : Api.desktop ? T('Darstellung, Sprache, Name dieses Geräts, im Hintergrund, Öffnen mit') : T('Darstellung, Sprache, Name dieses Geräts, Öffnen mit'), body: () => [
        h('h3', {}, T('Darstellung')),
        h('div', { class: 'seg' }, Object.entries(Theme.THEMES).map(([k, [label, ic]]) =>
          h('button', { class: Theme.key === k ? 'on' : '', 'aria-pressed': String(Theme.key === k), onclick: () => Theme.set(k) }, Util.icon(ic), h('span', {}, T(label))))),
        h('h3', {}, T('Sprache')),
        h('div', { class: 'seg' }, [['de', 'Deutsch'], ['en', 'English']].map(([k, l]) =>
          h('button', { class: I18n.lang === k ? 'on' : '', 'aria-pressed': String(I18n.lang === k), onclick: () => App.setLang(k) }, l))),
        h('h3', {}, T('Dieses Gerät')),
        field(T('Name dieses Geräts'), devName, T('So heißt dieses Gerät auf deinen anderen Geräten.')),
        // Windows: im Hintergrund weiterlaufen (Symbol in der Taskleiste) und mit Windows starten
        Api.desktop ? [h('h3', {}, T('Im Hintergrund')),
          check('bgRun', T('Beim Schließen im Hintergrund weiterlaufen'), T('Unforget bleibt als Symbol unten rechts in der Taskleiste – Handys sichern weiter, neue Fotos werden eingelesen. Beenden über das Symbol.')),
          h('label', { class: 'field check' },
            h('input', { type: 'checkbox', checked: autostart, onchange: async e => {
              try { await Api.invoke('autostart_set', { on: e.target.checked }); } catch (er) { e.target.checked = !e.target.checked; Ask.alert(T(String(er))); }
            } }),
            h('span', { class: 'fl' }, T('Mit Windows starten')), h('span', { class: 'hint' }, T('Startet ohne Fenster, nur als Symbol in der Taskleiste.')))] : null,
        Api.server ? null : [h('h3', {}, T('Öffnen mit')), Onboard.openerBox()],
        App.mobile ? null : [h('h3', {}, T('Tastenkürzel')),
          h('div', { class: 'row' }, h('button', { onclick: () => App.showKeys() }, T('Alle Tastenkürzel anzeigen')), h('span', { class: 'hint' }, T('oder Taste ?')))],
      ] },
      { id: 'library', title: T('Bibliothek'), desc: T('Wann einlesen, Speicherort, Sicherung der Datenbank'), body: () => [
        h('div', { class: 'hint' }, T('Welche Ordner Unforget zeigt, steht unter '), goto('folders', App.mobile && !Api.server ? T('Foto-Ordner') : T('Ordner')), '.'),
        App.mobile && !Api.server ? h('div', { class: 'field status' },
          h('span', { class: 'fl' }, h('span', { class: access ? 'okc' : 'warn' }, Util.icon(access ? 'i-check' : 'i-warn')),
            h('b', {}, access ? T('Zugriff auf alle Dateien erlaubt') : T('Zugriff auf alle Dateien fehlt')),
            h('button', { class: 'link', onclick: () => Api.invoke('files_access_request') }, access ? T('Einstellung') : T('Einstellung öffnen'))),
          h('div', { class: 'hint' }, T('Nötig für PDF- und Office-Dateien und zum Drehen, Löschen und Ordnen von Fotos. Ohne Freigabe liest Unforget nur Bilder und Videos.'))) : null,
        h('h3', { id: 'setIdx' }, T('Wann einlesen')),
        h('div', { class: 'hint' }, T('Neue Fotos erscheinen immer sofort. Hier legst du fest, wann Unforget rechnen darf (Gesichter, Bildinhalte, Texterkennung).')),
        io?.battery ? check('idxCharging', T('Nur beim Laden'), io.on_ac ? T('Gerade angesteckt.') : T('Gerade nicht angesteckt.')) : null,
        App.mobile ? null : check('idxWindow', T('Nur zu bestimmten Uhrzeiten'), T('Z. B. nachts, damit der Rechner tagsüber nicht ausgebremst wird.')),
        App.settings.idxWindow && !App.mobile ? h('div', { class: 'row' }, T('von'), time('idxFrom'), T('bis'), time('idxTo')) : null,
        io?.waiting ? h('div', { class: 'row' }, h('span', { class: 'warn' }, io.waiting === 'paused' ? T('Gerade von dir angehalten.') : io.waiting === 'charger' ? T('Wartet gerade auf das Ladekabel.') : T('Wartet gerade bis {0}.', io.waiting.slice(5))),
          h('button', { onclick: async () => { await Api.invoke(io.waiting === 'paused' ? 'index_pause' : 'index_force', { on: false }); setTimeout(render, 800); } }, io.waiting === 'paused' ? T('Fortsetzen') : T('Jetzt trotzdem weiter'))) : null,
        // K1: Speicherort/Sicherung der Datenbank (Laufwerk, Netzlaufwerk, Verschieben) gibt es am Handy nicht
        si && !(App.mobile && !Api.server) ? storageSection(si) : null,
        App.mobile && !Api.server ? null : dupHint(nf),
        more(
          App.mobile ? null : field(T('Rechenleistung (Threads, 0 = automatisch)'), threads),
          field(T('Nach neuen Fotos suchen alle … Minuten (0 = nur beim Start)'),
            h('input', { type: 'number', min: 0, max: 1440, value: App.settings.rescanMinutes, onchange: e => set('rescanMinutes', Math.max(0, +e.target.value || 0)) })),
          field(T('Dateinamen mit Weltzeit (Anfänge)'), utc, T('Durch Komma getrennt. Dateinamen von Google-Pixel-Handys (PXL_) enthalten Weltzeit statt Ortszeit.')),
          check('videoDateFromName', T('Videos: Datum aus dem Dateinamen bevorzugen'), T('Viele Handys speichern im Video die Zeit ungenau.')),
          st && !App.mobile ? h('div', { class: 'info' },
            `${T('{0} Fotos · {1} Videos', st.photos.toLocaleString(Util.locale()), st.videos.toLocaleString(Util.locale()))}\n` +
            `${T('Fotos mit Standort')}: ${st.with_gps.toLocaleString(Util.locale())}\n` +
            `${T('Datenbank')}: ${st.db_path}\n${T('Vorschaubilder')}: ${st.cache_path}`) : null),
      ] },
      { id: 'detect', title: T('Erkennung'), desc: App.mobile ? T('Inhaltssuche, Texterkennung') : T('Gesichter, Inhaltssuche, Texterkennung'), body: () => [
        h('div', { class: 'hint' }, T('Was Unforget aus Fotos und Dokumenten herausliest. Alles läuft auf diesem Gerät.')),
        // Handy: keine Gesichtserkennung – Namen kommen vom PC oder Server
        App.mobile ? h('div', { class: 'hint' }, T('Gesichter erkennt der PC oder Server. Die Namen kommen beim Abgleich aufs Handy.')) : [h('h3', {}, T('Gesichter')),
          check('faces', T('Gesichter erkennen'), T('Gespeichert werden Gesichtsmerkmale und kleine Ausschnitte – nur auf diesem Gerät.')),
          field(T('Wie ähnlich Gesichter sein müssen'), strict,
            T('Werden Personen vermischt: strenger. Wird eine Person auf viele Gruppen verteilt: lockerer.')),
          check('faceUseLib', T('Personen merken'), T('Unforget lernt aus den Namen, die du vergibst. So erkennt es Personen auch dann wieder, wenn ihre alten Fotos nicht mehr da sind. Ausschalten löscht das Gelernte, die Namen bleiben.'))],
        h('h3', {}, T('Inhaltssuche')),
        cs?.available ? [
          check('clip', T('Fotos nach Inhalt durchsuchen'), T('Findet Fotos nach dem, was darauf zu sehen ist – z. B. Traktor, Hund, Schnee.')),
          h('div', { class: 'hint' }, T('{0} von {1} Fotos eingelesen', nf(cs.done), nf(cs.total))),
        ] : h('div', { class: 'hint' }, App.mobile ? T('Die Inhaltssuche ist ein Zusatzpaket (unten).') : T('Die Inhaltssuche ist nicht installiert.')),
        h('h3', {}, T('Texterkennung')),
        // K2: am Handy ohne geladenes Paket kein „an“, das nichts tut – Zustand klar mit Knopf zum Laden
        App.mobile && !Api.server && !(packs || []).some(p => p.id === 'ocr' && (p.installed || p.builtin))
          ? h('div', { class: 'field status' }, h('span', { class: 'fl' }, h('b', {}, T('Text in Dokumenten und Scans lesen')), h('span', { class: 'tag' }, T('Paket fehlt'))),
            h('div', { class: 'hint' }, T('Zuerst unten das Zusatzpaket „Texterkennung“ herunterladen – danach liest Unforget Kassenzettel, Briefe und gescannte PDFs.')),
            h('div', { class: 'row' }, h('button', { onclick: () => document.getElementById('setPacks')?.scrollIntoView({ block: 'start', behavior: 'smooth' }) }, T('Zum Herunterladen'))))
          : check('ocr', T('Text in Dokumenten und Scans lesen'), T('Macht Kassenzettel, Briefe und gescannte PDFs durchsuchbar.')),
        // Zusatzpakete: am PC im Programm enthalten, darum nur am Handy
        App.mobile && !Api.server ? [h('h3', { id: 'setPacks' }, T('Zusatzpakete')),
          h('div', { class: 'hint' }, T('Damit die App klein bleibt, kommen Texterkennung und Inhaltssuche nur auf Wunsch dazu.')),
          packBox] : null,
        App.mobile ? null : more(
          cs?.available ? gpuSwitch('clipDevice', T('Grafikkarte für die Inhaltssuche')) : null,
          App.settings.ocr ? gpuSwitch('ocrDevice', T('Grafikkarte für die Texterkennung')) : null,
          field(T('Mindestgröße Gesicht (Pixel)'), h('input', { type: 'number', min: 10, max: 200, value: App.settings.faceMinSize, onchange: e => set('faceMinSize', Math.max(10, +e.target.value || 40)) }),
            T('Kleinere Gesichter (Hintergrund) werden ignoriert. Gilt für neu eingelesene Fotos.')),
          field(T('Zeitfenster für Kinder (Monate, 0 = aus)'), h('input', { type: 'number', min: 0, max: 240, step: 1, value: App.settings.faceWindow,
            onchange: e => set('faceWindow', Math.max(0, +e.target.value || 0)) }),
            T('Automatisch zugeordnet wird nur, wenn ein Gesicht bestätigten Gesichtern der Person aus dieser Zeit ähnelt. So werden zwei Babys, die Jahre auseinander liegen, nicht vermischt.')),
          field(T('Gruppen zeigen ab Gesichtern'), h('input', { type: 'number', min: 1, max: 50, value: App.settings.faceMinGroup,
            onchange: e => set('faceMinGroup', Math.max(1, +e.target.value || 3)) }))),
      ] },
      { id: 'privacy', title: T('Datenschutz & Online'), desc: T('Was das Internet nutzt (von Haus aus nichts)'), body: () => [
        h('div', { class: 'hint' }, T('Alles läuft auf diesem Gerät. Nur was hier eingeschaltet ist, nutzt das Internet.')),
        check('tiles', T('Kartenhintergrund laden'), T('Lädt Kartenbilder von OpenStreetMap bzw. OpenTopoMap. Aus: eingebaute Grobkarte.'), true),
        check('geocode', T('Ortsnamen von OpenStreetMap'),
          T('Sendet je Album einen Kartenpunkt an OpenStreetMap. Die Namen bleiben gespeichert und gehen beim Abgleich an deine eigenen Geräte.'), true),
        h('div', { class: 'row' }, h('button', { onclick: async () => {
          if (!await Ask.confirm(T('Gespeicherte Ortsnamen löschen?'), { ok: T('Löschen'), danger: true })) return;
          await Api.invoke('geo_clear').catch(e => Ask.alert(String(e)));
        } }, T('Gespeicherte Ortsnamen löschen'))),
        App.mobile || Api.server ? null : check('updateAuto', T('Beim Start nach Updates suchen'),
          T('Fragt bei GitHub nach einer neuen Version. Installiert wird erst nach Rückfrage und nur ein vom Herausgeber signiertes Update.'), true),
      ] },
      // Browser (Server): Konto – Name, Passwort, Abmelden
      Api.server ? { id: 'account', title: T('Konto'), desc: T('Name, Passwort, Abmelden'), body: () => [h('div', { id: 'setAccount' })] } : null,
      // 1.3 Server: HTTPS mit eigener Zertifizierungsstelle, Zertifikat je Gerät (secure.js)
      Api.server ? { id: 'https', title: T('Sichere Verbindung'), desc: T('HTTPS, Zertifikat für dieses Gerät'), body: () => [h('div', { id: 'setHttps' })] } : null,
      // 0.4: Windows-App mit einem Server verbinden, Bibliothek umziehen (server.js)
      Api.desktop && !App.mobile ? { id: 'server', title: T('Server'), desc: T('Server im Haus verbinden, Bibliothek umziehen'), body: () => [h('div', { id: 'setServer' })] } : null,
      { id: 'about', title: T('Über'), desc: T('Version, Updates, Lizenzen, Problem melden'), body: () => [
        h('div', { class: 'about-head', html: '<svg><use href="#i-logo"/></svg>' }, h('div', {}, h('b', {}, 'Unforget'), h('span', { class: 'hint' }, version), build ? h('span', { class: 'hint about-build' }, T('Build {0}', build)) : '')),
        h('div', { class: 'hint' }, T('Fotos und Dokumente ohne Cloud. Kostenlos, © Michael Thallmayer (MT-Automation).')),
        App.mobile || Api.server ? null : h('div', { class: 'row' }, h('button', { onclick: () => Update.check(true) }, T('Jetzt nach Updates suchen'), Util.online())),
        // 0.4.3 Server (nur Verwalter): Hinweis, „Jetzt aktualisieren“, Update-Suche, automatisch (update.js)
        Api.server && App.role === 'admin' ? h('div', { id: 'setUpdate' }) : null,
        h('div', { class: 'row' }, h('button', { onclick: showLicenses }, T('Lizenzen anzeigen')),
          // Webseite im Browser (die App selbst laedt nichts)
          h('button', { title: T('Öffnet die Seite im Browser'), onclick: () => openWeb('guide') }, T('Anleitung'), Util.online()),
          h('button', { title: T('Öffnet die Seite im Browser'), onclick: () => openWeb('terms') }, T('Nutzungsbedingungen'), Util.online()),
          h('button', { title: T('Öffnet die Seite im Browser'), onclick: () => openWeb('privacy') }, T('Datenschutzerklärung'), Util.online()),
          h('button', { title: T('Öffnet die Seite im Browser'), onclick: () => openWeb('imprint') }, T('Impressum'), Util.online())),
        // A8: freie Software (AGPL-3.0-only) – §13: jeder Nutzer, auch über das Netz (Server), kommt an den Quellcode
        h('div', { class: 'hint' }, T('Unforget ist freie Software unter der GNU AGPL 3.0. Den Quellcode gibt es öffentlich auf GitHub.')),
        h('div', { class: 'row' }, h('button', { title: T('Öffnet die Seite im Browser'), onclick: () => openWeb('source') }, T('Quellcode'), Util.online()),
          h('button', { title: T('Öffnet die Seite im Browser'), onclick: () => openWeb('license') }, T('Lizenz (AGPL-3.0)'), Util.online())),
        h('h3', {}, T('Problem melden')),
        h('div', { class: 'hint' }, T('Etwas geht nicht oder ist unklar? Du siehst vorher genau, was mitgeschickt wird.')),
        h('div', { class: 'row' }, h('button', { onclick: () => Report.open() }, T('Problem melden …'))),
        h('div', { class: 'hint' }, T('Kontakt: {0}', Report.CONTACT), h('br'), T('MT-Automation, Rauchenwarth, Österreich')),
      ] },
    ].filter(Boolean);
    // 0.4 Server, Mitglied: nur Darstellung/Sprache, Konto und Über – Einstellungen des Servers ändert der Verwalter
    if (App.role === 'member') {
      const g = S.find(x => x.id === 'general');
      g.desc = T('Darstellung, Sprache');
      const body = g.body;
      g.body = () => body().slice(0, 4);
      S.splice(0, S.length, ...S.filter(x => ['general', 'account', 'https', 'about'].includes(x.id)));
    }
    layout(S);
    if (typeof Account !== 'undefined') Account.render(document.getElementById('setAccount'));
    if (document.getElementById('setUpdate')) Update.render(document.getElementById('setUpdate'));
    if (document.getElementById('setHttps')) Secure.render(document.getElementById('setHttps'));
    if (pendingAnchor) { const a = pendingAnchor; pendingAnchor = null; setTimeout(() => document.getElementById(a)?.scrollIntoView({ block: 'start' }), 50); }
  }

  // Wie Alben entstehen (Wohnort, Urlaube, Ausfluege, Dienstreisen, ohne Standort, eigene Kategorien)
  function albumRules() {
    const catBox = h('div', { class: 'cats' });
    Categories.render(catBox);
    return [
      h('div', { class: 'hint' }, T('Alben entstehen automatisch aus Fotos mit Standort – wie in Sort My Pictures.')),
      h('h3', {}, T('Wohnort')),
      check('homeAuto', T('Automatisch erkennen'), T('Ort mit den meisten Aufnahmetagen. Wird ignoriert, sobald auf der Karte eine Zone „Zuhause“ existiert.')),
      num('nearKm', T('Umkreis zu Hause (km)'), 0.5, 0.5, T('Alles weiter weg zählt als unterwegs (Ausflug).')),
      check('autoDaily', T('Automatisch erkennen (Arbeit, Familie …)'), T('Orte in der Nähe, die sehr oft vorkommen, gelten nicht als Ausflug.')),
      num('dailyMinDays', T('ab wie vielen Tagen'), 2, 1),
      num('dailyRadiusKm', T('Radius (km)'), 0.1, 0.1),
      h('h3', {}, T('Urlaube')),
      check('vacEnabled', T('Urlaube erkennen')),
      num('vacKm', T('Mindestentfernung (km)'), 1, 1),
      num('vacMinDays', T('Mindestdauer (Tage)'), 1, 1),
      num('vacMaxGap', T('Erlaubte Tage ohne Bilder'), 0, 1, T('Tage ohne Fotos innerhalb eines Urlaubs – aber nur, wenn an diesen Tagen kein Foto nahe zu Hause entstand.')),
      h('h3', {}, T('Ausflüge')),
      check('tripEnabled', T('Ausflüge erkennen'), T('Ein Tag mit mehreren Bildern außerhalb des Umkreises zu Hause.')),
      num('tripMinPics', T('Mindestens Bilder'), 1, 1),
      h('h3', {}, T('Dienstreisen')),
      check('workEnabled', T('Dienstreisen erkennen'), T('Fahrten in eine Zone „Dienstort“ sind immer Dienstreisen. Zusätzlich die Regel unten.')),
      check('workRuleEnabled', T('Regel für mehrtägige Fahrten')),
      check('workNoWeekend', T('… nur Werktage (kein Sa/So)')),
      num('workMaxPerDay', T('… weniger Bilder pro Tag als'), 0, 0.5),
      check('workSamePlace', T('Einzeltage (Mo–Fr) am selben Ort auch')),
      h('h3', {}, T('Fotos ohne Standort')),
      check('includeNoGps', T('Im Zeitraum eines Ereignisses mitnehmen'), T('Z.B. Videos oder Screenshots ohne Standort, die zwischen dem ersten und letzten Urlaubsfoto entstanden.')),
      h('h3', {}, T('Eigene Kategorien')),
      catBox,
      h('h3', {}, T('Zonen')),
      h('div', { class: 'hint' }, T('Zonen (Zuhause, Alltagsort, Dienstort, benannter Ort) setzt du auf der Karte: dort „Zonen“ einschalten und „Zone setzen“.')),
    ];
  }

  // ---------- Aufbau: PC links Abschnitte, rechts der gewaehlte; Handy Liste -> Unterseite; Suche ueber alles ----------
  // cur: gewaehlter Abschnitt (Handy: null = Liste); erst beim ersten Aufbau festlegen (App gibt es dann schon)
  let cur, query = '', pendingAnchor = null;
  function layout(S) {
    if (cur === undefined) cur = App.mobile ? null : Util.pref.get('setSec', 'general');
    const search = h('input', { type: 'search', class: 'set-search', placeholder: T('Einstellung suchen …'), value: query,
      oninput: Util.debounce(e => { query = e.target.value.trim().toLowerCase(); layout(S); document.querySelector('.set-search')?.focus(); }, 200) });
    const page = s => h('section', { class: 'set-sec', 'data-sec': s.id }, h('h2', {}, s.title), ...[s.body()].flat(3).filter(Boolean));
    let main;
    if (query) {
      // Suche: alle Abschnitte, nur passende Felder (und ihre Ueberschriften)
      main = h('div', { class: 'set-main' }, ...S.map(page));
      for (const sec of main.querySelectorAll('.set-sec')) {
        let any = false;
        for (const el of sec.children) {
          if (el.tagName === 'H2') continue;
          const hit = el.textContent.toLowerCase().includes(query) || [...el.querySelectorAll('input,textarea')].some(i => (i.placeholder || '').toLowerCase().includes(query));
          el.hidden = !hit && el.tagName !== 'H3';
          if (hit) any = true;
        }
        // Zwischenueberschriften ohne Treffer darunter ausblenden
        let last = null;
        for (const el of sec.children) { if (el.tagName === 'H3') { if (last) last.hidden = true; last = el; } else if (!el.hidden) last = null; }
        if (last) last.hidden = true;
        sec.hidden = !any;
      }
      if (![...main.children].some(x => !x.hidden)) main.append(h('p', { class: 'hint' }, T('Nichts gefunden für „{0}“.', query)));
    } else if (App.mobile && !cur) {
      main = h('div', { class: 'set-list' }, S.map(s => h('button', { class: 'set-item', onclick: () => { cur = s.id; layout(S); box.scrollTop = 0; } },
        h('div', {}, h('b', {}, s.title), h('div', { class: 'hint' }, s.desc)), h('span', { class: 'set-chev' }, '›'))));
    } else {
      const s = S.find(x => x.id === cur) || S[0];
      main = h('div', { class: 'set-main' },
        App.mobile ? h('button', { class: 'set-back', onclick: () => { cur = null; layout(S); } }, '‹ ' + T('Einstellungen')) : null,
        page(s));
    }
    const nav = App.mobile ? null : h('nav', { class: 'set-nav' }, S.map(s =>
      h('button', { class: s.id === cur && !query ? 'on' : '', onclick: () => { cur = s.id; query = ''; Util.pref.set('setSec', cur); layout(S); box.scrollTop = 0; } }, s.title)));
    // K3: am Handy das Suchfeld nur auf der Übersicht (Unterseite: „‹ Einstellungen“ und Titel)
    const showSearch = !App.mobile || !cur || query;
    box.replaceChildren(showSearch ? h('div', { class: 'set-top' }, search) : '', h('div', { class: 'set-wrap' }, nav, main));
    if (typeof Account !== 'undefined') Account.render(document.getElementById('setAccount'));
    if (document.getElementById('setUpdate')) Update.render(document.getElementById('setUpdate'));
    if (document.getElementById('setHttps')) Secure.render(document.getElementById('setHttps'));
    if (typeof ServerUI !== 'undefined') ServerUI.render(document.getElementById('setServer'));
  }

  /** Abschnitt oeffnen (z. B. von „Wann einlesen?“): sec = Abschnitt, anchor = Element-ID darin */
  async function open(sec, anchor) {
    // frühere Abschnitte: Handy-Abgleich → „Handys“ bzw. „Sichern“, Dokumente → „Ordner“, Erweitert → Bibliothek
    if (sec === 'sync') return App.show(App.mobile ? 'backup' : 'phones');
    if (sec === 'docs') return App.show('folders');
    if (sec === 'advanced') sec = 'library';
    cur = sec;
    query = '';
    pendingAnchor = anchor || null;
    if (!App.mobile) Util.pref.set('setSec', sec);
    if (App.view !== 'settings') App.show('settings'); else await render();
  }
  // Handy: Zurueck-Taste in einer Unterseite -> zur Liste
  function back() { if (App.mobile && cur && App.view === 'settings') { cur = null; render(); return true; } return false; }

  // Abschnitt Zusatzpakete zeigen (z. B. aus Personen, wenn das Paket fehlt)
  const showPacks = () => open('detect', 'setPacks');
  return { init: el => { box = el; }, load, render, set, addFolder, showLicenses, showPacks, open, back, albumRules, DEFAULTS };
})();

// Fortschritt des Hintergrund-Laufs (unten in der Seitenleiste und in den Einstellungen)
const Status = (() => {
  let p = null;
  const n = x => (x || 0).toLocaleString(Util.locale());
  function text() {
    if (!p) return '';
    if (p.running) {
      if (p.phase === 'walk') return T('Suche Dateien … {0}', n(p.done));
      // nur neue Auswertung unveraenderter Dateien (neue App-Version): eigener Text, kein „geändert“
      if (p.phase === 'meta' && p.refresh && p.refresh >= p.total) return T('Metadaten werden einmalig aktualisiert … {0} / {1}', n(p.done), n(p.total));
      if (p.phase === 'meta') return T('Lese Metadaten … {0} / {1}', n(p.done), n(p.total));
      if (p.phase === 'docs') return T('Lese Dokumente … {0} / {1}', n(p.done), n(p.total));
      if (p.phase === 'tiles') return T('Bereite Dokumente für die Logo-Suche vor … {0} / {1}', n(p.done), n(p.total));
      if (p.phase === 'facts') return T('Werte Dokumente aus … {0} / {1}', n(p.done), n(p.total));
      if (p.phase === 'ocr') return T('Texterkennung … {0} / {1}', n(p.done), n(p.total));
      if (p.phase === 'thumbs') return T('Vorschaubilder … {0} / {1}', n(p.done), n(p.total));
      if (p.phase === 'faces') return T('Vorschaubilder und Gesichter … {0} / {1}', n(p.done), n(p.total));
      if (p.phase === 'clip') return T('Bildinhalte für die Suche … {0} / {1}', n(p.done), n(p.total));
      return T('Indexieren');
    }
    if (p.waiting === 'paused') return T('Gesichter und Inhaltssuche angehalten');
    if (p.waiting === 'charger') return T('Wartet auf das Ladekabel');
    if (p.waiting?.startsWith('time:')) return T('Geht um {0} weiter', p.waiting.slice(5));
    // Zahlen des letzten Laufs („x neu, y geändert“) stehen in „Ordner“, nicht in der Statuszeile
    // 1.2.10: Personen werden im Hintergrund sortiert – sichtbar statt still
    const parts = [faces ? T('Gesichter werden sortiert …') : p.phase === 'stopped' ? T('Einlesen angehalten') : T('Alles eingelesen')];
    if (p.errors) parts.push(p.err_file ? T('{0} Fehler ({1})', n(p.errors), p.err_file) : T('{0} Fehler', n(p.errors)));
    if (p.error) parts.push(I18n.msg(p.error));
    return parts.join(' · ');
  }
  let faces = false;
  // Ereignis „people-busy“ (bzw. people_busy beim Start)
  function people(on) {
    faces = !!on;
    if (p) update(p);
  }
  function update(np) {
    p = np;
    const el = document.getElementById('status');
    el.querySelector('.st-text').textContent = text();
    el.classList.toggle('busy', !!p?.running || (faces && !p?.waiting));
    const idle = !!p && !p.running && !p.waiting && p.phase !== 'stopped' && !p.errors && !p.error && !faces;
    const ok = el.querySelector('.st-ok');
    if (ok) ok.hidden = !idle;
    const bar = el.querySelector('.st-bar i');
    bar.style.width = p?.running && p.total ? (100 * p.done / p.total).toFixed(1) + '%' : '0';
    const sp = document.getElementById('setProgress');
    if (sp) sp.textContent = text();
    tray();
  }
  // Windows: derselbe Text am Symbol in der Taskleiste (läuft eine Übertragung, steht die vorne)
  let trayLast = '';
  const tray = Util.debounce(() => {
    if (!Api.desktop) return;
    const tx = document.querySelector('#txStatus:not([hidden]) .tx-text')?.textContent || '';
    const t = tx || text();
    if (t === trayLast) return;
    trayLast = t;
    Api.invoke('tray_status', { text: t }).catch(() => {});
  }, 1500);
  document.addEventListener('transfer-changed', tray);
  return { update, people, text, last: () => p };
})();
