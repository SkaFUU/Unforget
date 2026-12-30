// Start: Navigation wie eine Galerie (PC: Seitenleiste, Handy: untere Leiste), Sprache, Verbindung zur Logik.
// mobile: Android-App oder schmales Browser-Fenster am Server (gleiches Handy-Layout)
const App = { settings: {}, view: 'photos', mobile: /Android/i.test(navigator.userAgent) || (Api.server && matchMedia('(max-width: 640px)').matches) };
if (App.mobile) document.documentElement.classList.add('mobile');

(() => {
  const $ = s => document.querySelector(s);
  // Aufbau (docs/konzept-bedienung.md): oben ansehen (Fotos, Alben, Karte, Dokumente, Personen), darunter verwalten
  // (Ordner, Handys; ab 0.4 Speicher), unten Papierkorb und Einstellungen. „tools“ hat keinen Menüpunkt mehr: Ordnen,
  // Exportieren und Verlauf öffnen sich aus „Ordner“. Handy: Fotos · Alben · Dateien · Sichern · Mehr (0.4).
  const VIEWS = ['photos', 'albums', 'map', 'docs', 'people', 'files', 'folders', 'phones', 'backup', 'shares', 'users', 'audit', 'tools', 'trash', 'settings'];
  // nur für Verwalter am Server (Menüpunkte .srv-admin)
  const ADMIN_VIEWS = ['shares', 'users'];
  // Handy: diese Bereiche liegen hinter „Mehr“
  const MORE = ['map', 'people', 'folders', 'tools', 'trash', 'settings', 'shares', 'users', 'audit'];
  // welcher Menüpunkt leuchtet (Unterseiten gehören zu ihrem Bereich)
  // 0.4: „Ordner“ heißt „Dateien“; Ordnen/Exportieren und die Fotos-Ordneransicht öffnen sich aus „Dateien“
  const NAV_OF = { tools: 'files', folders: 'files' };

  function show(v) {
    if (!VIEWS.includes(v)) v = 'photos';
    // M9: Verwalter-Ansichten nur für Verwalter – auch nicht über die gemerkte Ansicht eines anderen Kontos im selben Browser
    if (Api.server && App.role !== 'admin' && ADMIN_VIEWS.includes(v)) v = 'photos';
    // 1.2.7 Protokoll gibt es nur am Server (jedes Konto: seine Freigaben)
    if (v === 'audit' && !Api.server) v = 'photos';
    // „Sichern“ gibt es nur am Handy, „Handys“ nur an PC und Server
    if (v === 'backup' && (!App.mobile || Api.server)) v = 'phones';
    if (v === 'phones' && App.mobile && !Api.server) v = 'backup';
    App.view = v;
    Util.pref.set('view', v);
    // Blasen und Menüs der alten Ansicht schließen (A03: eine offene Erklärung fing danach Klicks ab)
    Util.closeFloating();
    for (const x of VIEWS) $('#v-' + x).hidden = x !== v;
    // schmaler Browser am Server: der Reiter „Sichern“ steht dort für „Handys“
    // 0.4 Handy-App: Leiste Fotos · Alben · Dateien · Sichern · Mehr – „Dokumente“ öffnet sich aus „Dateien“
    const phoneApp = App.mobile && !Api.server;
    // Handy: „Foto-Ordner“ (und Ordnen/Exportieren daraus) gehört zu Fotos – dort öffnet es der Chip „Alle Ordner“
    const navKey = v === 'phones' && App.mobile ? 'backup' : phoneApp && v === 'docs' ? 'files' : phoneApp && (v === 'folders' || v === 'tools') ? 'photos' : NAV_OF[v] || v;
    let lit = false;
    document.querySelectorAll('#nav [data-view]').forEach(b => {
      const on = b.dataset.view === navKey && b.offsetParent !== null;
      b.classList.toggle('on', on);
      if (on) { lit = true; b.setAttribute('aria-current', 'page'); } else b.removeAttribute('aria-current');
    });
    // immer nur ein Reiter markiert (E): „Mehr“ nur, wenn kein sichtbarer Reiter zuständig ist
    $('#navMore').classList.toggle('on', MORE.includes(v) && !lit);
    $('#moreSheet').hidden = true;
    if (v === 'settings') SettingsView.render();
    if (v === 'trash') Tools.show();
    if (v === 'backup') Backup.render();
    if (v === 'people') People.show();
    if (v === 'map') MapView.show();
    if (v === 'albums') Albums.show();
    if (v === 'folders') Folders.show();
    if (v === 'files') FileMan.show();
    if (v === 'shares') Nas.shares();
    if (v === 'users') Nas.users();
    if (v === 'audit') Audit.page();
    if (v === 'phones') Phones.page();
    if (v === 'docs') Docs.show();
    if (v === 'tools') Tools.show();
  }
  App.show = show;
  // Sprache wechseln (Einstellungen → Allgemein, Handy-Blatt „Mehr“)
  App.setLang = l => { I18n.setLang(l); applyLang(); };

  // Taste „?“: Übersicht aller Tastenkürzel (Liste hier pflegen, wenn ein Kürzel dazukommt)
  const KEYS = [
    ['Zeitleiste', [
      ['Strg+F', 'Suchen'], ['Strg+A', 'Alle auswählen'], ['Strg+C', 'Auswahl kopieren'], ['Entf', 'Auswahl löschen'], ['Esc', 'Auswahl aufheben'],
      ['Strg+Klick', 'Einzelne Fotos dazu wählen'], ['Umschalt+Klick', 'Bereich auswählen'], ['Strg+Mausrad', 'Größer / kleiner (Tage, Monate, Jahre)']]],
    ['Bildansicht', [
      ['← →', 'Voriges / nächstes Foto'], ['Esc', 'Schließen'], ['F', 'Favorit'], ['I', 'Info ein/aus'], ['G', 'Gesichter zeigen'],
      ['R / Umschalt+R', 'Drehen rechts / links'], ['+ − 0', 'Zoomen / zurücksetzen'], ['Entf', 'Löschen']]],
    ['Dokumente', [['Strg+F', 'Im Text suchen'], ['Pfeiltasten', 'Dokument wählen'], ['Enter', 'Öffnen'], ['Entf', 'Löschen'], ['Esc', 'Schließen']]],
    ['Personen', [
      ['Strg+Klick', 'Mehrere Gesichter wählen'], ['Umschalt+Klick', 'Bereich auswählen'], ['Rahmen ziehen', 'Viele auf einmal wählen'],
      ['Rechtsklick', 'Namen zuweisen'], ['Strg+Z', 'Rückgängig'], ['Esc', 'Auswahl aufheben / zurück']]],
    ['Schnell zuordnen', [
      ['Enter', 'Vorschlag übernehmen'], ['1 … 9', 'Andere Person aus der Liste'], ['Buchstabe tippen', 'Anderen Namen eingeben'],
      ['0', 'Weiß nicht'], ['Entf', 'Kein Gesicht'], ['→', 'Überspringen'], ['← / Strg+Z', 'Rückgängig'], ['Esc', 'Beenden']]],
    ['Überall', [['?', 'Diese Übersicht'], ['Esc', 'Fenster / Menü schließen']]],
  ];
  App.showKeys = () => {
    if (document.querySelector('.keys-help')) return;
    const { h } = Util;
    Ask.alert(h('div', { class: 'keys-help' }, h('h2', {}, T('Tastenkürzel')),
      h('div', { class: 'keys-grid' }, KEYS.map(([title, rows]) => h('section', {}, h('h3', {}, T(title)),
        h('table', {}, rows.map(([k, d]) => h('tr', {}, h('td', {}, h('kbd', {}, T(k))), h('td', {}, T(d))))))))), { kind: 'wide' });
  };
  document.addEventListener('keydown', e => {
    if (e.key !== '?' || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.target.closest?.('input, textarea, select, [contenteditable]') || document.querySelector('.ask-back')) return;
    e.preventDefault();
    App.showKeys();
  });

  function applyLang() {
    I18n.translateDom(document.body);
    document.documentElement.lang = I18n.lang;
    Libraries.redraw();
    Timeline.relabel();
    Search.relabel();
    if (App.view === 'settings') SettingsView.render();
    if (App.view === 'people') People.render();
    MapView.relabel();
    if (App.view === 'albums') Albums.render();
    if (App.view === 'folders') Folders.render();
    Docs.relabel();
    Tools.relabel();
    Onboard.relabel();
    // Übertragungsstand (Statuszeile links unten, Leiste am Handy) neu schreiben – zusammengesetzte Texte
    // erkennt translateDom nicht
    Transfer.load();
    // Sprache auch fuer Meldungen aus Rust (z. B. „Unforget ist bereit“)
    Api.invoke('settings_set', { key: 'lang', value: I18n.lang }).catch(() => {});
  }

  /// Darf Unforget beendet werden? Fragt nach ungespeicherten Änderungen, hier und in der Server-Ansicht
  const mayQuit = async () => await ExtView.mayQuit() && await Api.invoke('quit_srv').catch(() => true);
  App.mayQuit = mayQuit;
  let quitAsking = false;
  async function askQuit() {
    await Api.invoke('quit_ack', { open: ExtView.dirty() });
    if (quitAsking) return;
    quitAsking = true;
    try { if (await mayQuit()) await Api.invoke('bg_apply', { hide: false }); } finally { quitAsking = false; }
  }

  // Erstes Schließen des Fensters (Windows): im Hintergrund weiterlaufen und mit Windows starten – oder beenden.
  // Danach gilt die Antwort (Einstellungen → Allgemein → Im Hintergrund).
  let bgAsking = false;
  async function askBackground() {
    await Api.invoke('quit_ack', { open: false });
    if (bgAsking) return;
    bgAsking = true;
    const { h } = Util;
    const a = await Ask.confirm(h('div', {}, h('b', {}, T('Unforget im Hintergrund weiterlaufen lassen?')),
      h('p', { class: 'hint' }, T('Dann sichern deine Handys auch, wenn dieses Fenster zu ist. Unforget bleibt als Symbol unten rechts in der Taskleiste und startet mit Windows.')),
      h('p', { class: 'hint' }, T('Ändern kannst du das unter Einstellungen → Allgemein.'))),
    { ok: T('Im Hintergrund weiterlaufen'), cancel: T('Abbrechen'), extra: [{ label: T('Beenden'), value: 'quit' }] });
    bgAsking = false;
    if (!a) return;  // Abbrechen: Fenster bleibt offen, beim nächsten Schließen wird wieder gefragt
    const run = a !== 'quit';
    if (!run && !await mayQuit()) return;
    await SettingsView.set('bgRun', run);
    if (run) await Api.invoke('autostart_set', { on: true }).catch(e => Api.log('autostart', String(e)));
    await Api.invoke('bg_apply', { hide: run }).catch(e => Ask.alert(T(String(e))));
  }

  async function start() {
    // Handy: Verlaufseintrag für die Zurück-Taste sofort, nicht erst nach dem Laden (sonst schliesst ein frühes Zurück
    // die App); der Handler dazu steht weiter unten
    if (App.mobile && history.state?.uf !== 1) history.pushState({ uf: 1 }, '');
    // Handy-App (nicht der schmale Browser am Server): eigene Leiste (Dateien statt Dokumente)
    document.documentElement.classList.toggle('phone-app', App.mobile && !Api.server);
    document.querySelectorAll('#nav [data-view]').forEach(b => { b.onclick = () => show(b.dataset.view); });
    // Statuszeile: läuft eine Übertragung -> „Handys“ bzw. „Sichern“, sonst „Ordner“ (dort steht, was eingelesen wird)
    $('#status').onclick = () => show(App.mobile ? 'folders' : 'folders');
    $('#txStatus').onclick = () => show(App.mobile ? 'backup' : 'phones');
    $('#navMore').onclick = () => {
      $('#moreStatus').textContent = $('#status .st-text').textContent;
      $('#moreSheet').hidden = false;
      // 0.4.3: Esc schließt das Blatt (oberste Ebene, wie Menüs und Fenster)
      Util.layer($('#moreSheet'), () => { $('#moreSheet').hidden = true; });
    };
    $('#moreSheet').onclick = e => { if (e.target === e.currentTarget) e.currentTarget.hidden = true; };
    document.querySelectorAll('#moreSheet [data-go]').forEach(b => { b.onclick = () => show(b.dataset.go); });
    Theme.onChange(() => { if (App.view === 'settings') SettingsView.render(); });
    // 1.3 Browser am Server, sicher verbunden (HTTPS/localhost): als App installierbar (sw.js speichert nichts)
    if (Api.server && window.isSecureContext && 'serviceWorker' in navigator) navigator.serviceWorker.register('sw.js', { scope: './' }).catch(() => {});

    $('#tlAdd').onclick = () => SettingsView.addFolder();
    $('#tlBackup').onclick = () => show('backup');
    $('#tlPhone').onclick = () => { if (App.mobile && !Api.server) return show('backup'); show('phones'); Phones.connect(); };
    if (Api.server && App.mobile) $('#nav [data-view="backup"] span').textContent = T('Handys');
    await SettingsView.load();
    SettingsView.init($('#setBox'));
    People.init();
    Albums.init();
    Search.init();
    Tools.init();
    Docs.init();
    // Handy: Ordner-Leiste in „Fotos“ (vor der Zeitleiste, die den gewaehlten Ordner schon braucht)
    await PhotoFolders.init();
    // PC: Bibliotheken (Auswahl gilt fuer alle Ansichten)
    await Libraries.load();
    Transfer.init();
    Timeline.init((data, i) => {
      // Ordner nicht erreichbar (NAS aus): Hinweis, die Ansicht zeigt dann nur das Vorschaubild
      if (data.off?.includes(data.ids[i])) Files.toast(T('Der Ordner dieses Fotos ist gerade nicht erreichbar (z. B. NAS aus) – nur das Vorschaubild.'));
      Viewer.open(data, i, j => Timeline.reveal(j));
    });
    applyLang();
    Files.loadFavs();
    // UNFORGET_VIEW (nur zum Testen): Startbereich, z. B. people, people:quiz, albums:open, photos:filter
    const dev = (await Api.invoke('dev_view').catch(() => null) || '').split(':');
    if (dev[0]) Api.log('dev', 'Startansicht ' + dev.join(':'));
    if (dev[1] === 'zones') Util.pref.set('mapZones', true);
    if (dev[0] === 'tools' && dev[1] === 'demo') { Tools.setTab('organize'); setTimeout(() => Tools.demo(dev.slice(2).join(':')), 2500); }
    else if (dev[0] === 'tools' && dev[1] === 'docs') setTimeout(() => Tools.organizeDocs(), 2500);
    // tools:docexport = Dokumente exportieren
    else if (dev[0] === 'tools' && dev[1] === 'docexport') setTimeout(() => Tools.exportDocs(), 1500);
    else if (dev[0] === 'tools' && dev[1]) Tools.setTab(dev[1]);
    // M9: am Server erst die Rolle kennen, dann die gemerkte Ansicht wiederherstellen
    if (Api.server && !App.role) await Account.init();
    show(dev[0] || Util.pref.get('view', 'photos'));
    // Test des Update-Ablaufs ohne Klicken: UNFORGET_VIEW=update:install
    if (dev[0] === 'update' && dev[1] === 'install') setTimeout(() => Api.invoke('update_install').catch(e => Api.log('update', String(e))), 3000);
    // settings:storage:<Ordner> = Sicherungsordner setzen, einmal sichern, Abschnitt zeigen
    // settings:pack:<id> = Zusatzpaket ohne Rueckfrage laden (Emulator-Test), danach den Abschnitt zeigen
    if (dev[0] === 'settings' && dev[1] === 'pack') setTimeout(async () => {
      const r = await Api.invoke('packs_install', { id: dev[2] }).then(() => 'ok', e => String(e));
      Api.log('dev', `Paket ${dev[2]}: ${r}`);
      await SettingsView.render();
      SettingsView.showPacks();
    }, 3000);
    if (dev[0] === 'settings' && dev[1] === 'storage') setTimeout(async () => {
      const dir = dev.slice(2).join(':');
      if (dir) {
        await SettingsView.set('backupDir', dir);
        Api.log('dev', 'backup_now ' + JSON.stringify(await Api.invoke('backup_now').catch(e => String(e))));
      }
      await SettingsView.render();
      SettingsView.open('library', 'setStorage');
    }, 2500);
    if (dev[1] === 'licenses') setTimeout(() => SettingsView.showLicenses(), 2000);
    if (dev[1] === 'cats') setTimeout(() => $('.cats')?.scrollIntoView(), 1500);
    if (dev[1] === 'clip') setTimeout(() => SettingsView.open('library'), 1500);
    if (dev[1] === 'quiz') setTimeout(() => FaceQuiz.open(), 1500);
    if (dev[0] === 'albums' && dev[1] === 'open') setTimeout(() => Albums.openFirst(), 1500);
    // photos:file = erstes Foto oeffnen und das Datei-Menue zeigen; photos:file:<Ordner> kopiert es zusaetzlich dorthin (zweimal)
    if (dev[0] === 'photos' && dev[1] === 'done') setTimeout(() => Onboard.demoDone(), 2500);
    if (dev[0] === 'photos' && dev[1] === 'file') setTimeout(async () => {
      Timeline.current().data && Viewer.open(Timeline.current().data, 0);
      const dir = dev.slice(2).join(':'), ids = [Timeline.current().data.ids[0]];
      if (dir) for (let k = 0; k < 2; k++) Api.log('dev', 'copy_to ' + JSON.stringify(await Api.invoke('copy_to', { ids, dir }).catch(e => String(e))));
      document.querySelector('#viewer .v-more').click();
    }, 4000);
    // photos:select[:<Ordner>] = ersten Tag und einzelne Fotos auswaehlen, Menue der Auswahl zeigen; mit Ordner: Auswahl dorthin kopieren
    if (dev[0] === 'photos' && dev[1] === 'select') setTimeout(async () => {
      document.querySelector('#tlInner .thead .chk')?.click();
      for (const i of [9, 11, 12]) Timeline.toggle(i, false);
      const dir = dev.slice(2).join(':');
      if (dir) Api.log('dev', 'copy_to ' + JSON.stringify(await Api.invoke('copy_to', { ids: Timeline.selected(), dir }).catch(e => String(e))));
      Api.log('dev', 'Auswahl ' + Timeline.selected().length);
      document.querySelector('#tlSelBar .more').click();
    }, 4000);
    // photos:fav = Fotos 1–3 und 5 als Favoriten (umschalten), dann Filter „Favoriten“ und Bildansicht
    if (dev[0] === 'photos' && dev[1] === 'fav') setTimeout(async () => {
      for (const i of [0, 1, 2, 4]) Timeline.toggle(i, false);
      await Files.toggleFav(Timeline.selected());
      Timeline.clearSel();
      Search.showFavs();
      setTimeout(() => {
        Api.log('dev', 'Favoriten-Filter: ' + Timeline.current().data.ids.length);
        Viewer.open(Timeline.current().data, 1);
      }, 1500);
    }, 4000);
    // photos:trash (NUR mit einer Test-Bibliothek!): 3 Fotos loeschen, eines wiederherstellen, Papierkorb zeigen
    if (dev[0] === 'photos' && dev[1] === 'trash') setTimeout(async () => {
      const ids = Timeline.current().data.ids.slice(0, 3);
      const r = await Api.invoke('trash_delete', { ids }).catch(e => String(e));
      Api.log('dev', 'trash_delete ' + JSON.stringify(r));
      const list = await Api.invoke('trash_list');
      const back = await Api.invoke('trash_restore', { ids: [list[list.length - 1].id], batch: null }).catch(e => String(e));
      Api.log('dev', 'trash_restore ' + JSON.stringify(back));
      setTimeout(async () => {
        Api.log('dev', 'Zeitleiste ' + Timeline.current().data.ids.length + ', Papierkorb ' + (await Api.invoke('trash_list')).length);
        App.show('trash');
      }, 4000);
    }, 4000);
    // photos:edit (NUR mit einer Test-Bibliothek!): drehen, Datum von Hand, Ausschnitt als neue Datei, Zuschneiden zeigen
    if (dev[0] === 'photos' && dev[1] === 'edit') setTimeout(async () => {
      const ids = Timeline.current().data.ids;
      const log = async (what, p) => Api.log('dev', what + ' ' + JSON.stringify(await p.then(x => x ?? 'ok').catch(e => 'FEHLER ' + e)));
      await log('rotate', Files.rotate(ids[0], true, true));
      await log('date_fix', Api.invoke('date_fix', { ids: [ids[1]], ms: new Date(1995, 5, 17, 10, 30).getTime(), shift: null }));
      await log('crop', Api.invoke('edit_crop', { id: ids[2], rect: [0.25, 0.25, 0.5, 0.5], replace: false }));
      const d = await Api.invoke('asset_detail', { id: ids[1], exif: false });
      Api.log('dev', `Datum ${new Date(d.taken_at).toISOString()} (${d.date_src})`);
      setTimeout(() => { Viewer.open(Timeline.current().data, 0); setTimeout(() => document.querySelector('#viewer .v-edit').click(), 2500); }, 3000);
    }, 4000);
    // photos:faces = erstes Foto mit mehreren Gesichtern oeffnen, Rahmen einblenden
    if (dev[0] === 'photos' && dev[1] === 'faces') setTimeout(async () => {
      const tl = Timeline.current().data;
      for (let i = 0; i < Math.min(400, tl.ids.length); i++) {
        const fs = await Api.invoke('asset_faces', { id: tl.ids[i] }).catch(() => []);
        if (fs.length >= 3 && fs.some(f => f.name)) {
          Viewer.open(tl, i);
          const b = document.querySelector('#viewer .v-faces');
          if (!b.classList.contains('on')) b.click();
          return;
        }
      }
    }, 3000);
    // docs:add:<Ordner> = Dokument-Ordner aufnehmen; docs:search:<Text> = suchen; docs:open = erstes Dokument zeigen; docs:grid = Kacheln
    if (dev[0] === 'docs') setTimeout(async () => {
      if (dev[1] === 'add') Api.log('dev', 'library_add ' + JSON.stringify(await Api.invoke('library_add', { path: dev.slice(2).join(':'), area: 'documents' }).catch(e => String(e))));
      if (dev[1] === 'grid' || dev[1] === 'list') Util.pref.set('docMode', dev[1]);
      if (dev[1] === 'search') Docs.search(dev.slice(2).join(':'));
      if (dev[1] === 'sugg') return setTimeout(() => Docs.openSugg(), 1500);
      if (dev[1] === 'drag') return setTimeout(() => Docs.demoDrag(dev[2].split(',').map(Number)), 4000);
      if (dev[1] === 'region' || dev[1] === 'logo') { setTimeout(() => Docs.openFirst(), 1000); return setTimeout(() => Docs.demoRegion(dev[2].split(',').map(Number), dev[1] === 'logo'), 4000); }
      setTimeout(() => { if (dev[1] !== 'add') Docs.openFirst(); Docs.show(); }, dev[1] === 'add' ? 0 : 1500);
    }, 2500);
    // people:sugg = Filter „nur mit Vorschlag“
    if (dev[0] === 'people' && dev[1] === 'sugg') { Util.pref.set('pplFilter', 'suggest'); setTimeout(() => People.render(), 2500); }
    if (dev[0] === 'photos' && dev[1] === 'filter') setTimeout(() => $('#tlFilterBtn').click(), 1500);
    if (dev[0] === 'photos' && dev[1] === 'search') setTimeout(() => {
      const i = $('#tlSearch');
      i.value = dev.slice(2).join(':');
      i.dispatchEvent(new Event('input'));
      setTimeout(() => Api.log('dev', `Suche „${i.value}“: ${Timeline.current().data.ids.length} Einträge, Abschnitte ${JSON.stringify(Timeline.current().data.sec || null)}`), 8000);
    }, 1500);
    // gebündelt: während des Einlesens (z. B. neue Fotos vom Handy) höchstens alle 3 s alles nachführen – kein Flackern
    const reload = Util.throttle(() => {
      Timeline.reload(); PhotoFolders.changed(); Libraries.changed(); People.changed(); MapView.changed(); Albums.changed(); Folders.changed(); Docs.changed(); Search.changed(); Tools.changed();
      if (App.view === 'settings') SettingsView.render();
    }, 3000, 400);
    await Api.listen('library-changed', reload);
    // 1.2.8: Personen wurden im Hintergrund neu gruppiert – nur, was Personen zeigt
    await Api.listen('people-changed', Util.throttle(() => { People.changed(); Albums.changed(); Search.changed(); }, 3000, 400));
    // neue Fotos (schneller Weg: Kamera am Handy, neue Datei im Ordner am PC/Server): Raster sofort, der Rest gebündelt.
    // Das Raster hält dabei die Stelle (wer oben ist, sieht das neue Foto oben; wer weiter unten ist, bleibt dort).
    await Api.listen('library-new', () => Timeline.reload());
    // 1.3: laufende Fernseher-Wiedergabe (Fernbedienung unten rechts)
    Cast.init();
    // Windows: Fenster zum ersten Mal geschlossen -> einmal fragen, ob Unforget im Hintergrund weiterlaufen soll
    if (Api.desktop) {
      await Api.listen('bg-ask', askBackground);
      await Api.listen('quit-ask', askQuit);
      Api.invoke('quit_ready').catch(() => {});
    }
    // Updates: einmal fragen, dann nur nach Zustimmung automatisch (nicht beim Testen mit UNFORGET_VIEW).
    // Server (0.4.3): nur Verwalter – Ergebnis eines Updates, Frage nach der Update-Suche, Hinweis (update.js)
    if (!dev[0] && (Api.server || !App.mobile)) Update.start();
    // Handy: nach der Rueckkehr in die App (z. B. Berechtigung fuer Fotos erteilt) neu einlesen
    // Tippen auf „Unforget sichert …“: gleich „Sichern“ zeigen
    const takeView = () => Api.invoke('bg_view').then(v => { if (v === 'backup') show('backup'); }).catch(() => {});
    if (App.mobile && !Api.server) takeView();
    // M16: Fotos-Zugriff (Handy) – Hinweis auf der Startseite, nach dem Erteilen sofort einlesen
    MediaAccess.init();
    if (App.mobile) document.addEventListener('visibilitychange', () => {
      if (document.hidden) return;
      if (!Api.server) takeView();
      Api.invoke('index_start').catch(() => {});
      // „Zugriff auf alle Dateien“ gerade erlaubt? Dann liest Rust neu ein
      Api.invoke('files_access').catch(() => {});
      if (App.view === 'settings') SettingsView.render();
    });
    // Handy: Tastatur offen (Fenster schrumpft mit adjustResize) – untere Leiste und runde Knöpfe ausblenden, sonst
    // sitzen sie direkt über der Tastatur (M26)
    if (App.mobile) {
      let tall = innerHeight;
      const kbd = () => {
        tall = Math.max(tall, innerHeight);
        const a = document.activeElement;
        const typing = a && (a.tagName === 'TEXTAREA' || (a.tagName === 'INPUT' && !/^(checkbox|radio|range|button|submit|file)$/.test(a.type)) || a.isContentEditable);
        document.documentElement.classList.toggle('kbd-open', !!typing && innerHeight < tall * 0.8);
      };
      addEventListener('resize', kbd);
      document.addEventListener('focusin', () => setTimeout(kbd, 300));
      document.addEventListener('focusout', () => setTimeout(kbd, 300));
      // Drehen: neue Bezugshöhe
      addEventListener('orientationchange', () => { tall = 0; setTimeout(kbd, 500); });
    }
    // Handy: Zurueck-Taste/-Geste schliesst zuerst Blatt/Fenster, Bildansicht, Auswahl, dann zurueck zu den Fotos,
    // erst dort raus (Feinschliff B). Im Browser: der Eintrag im Verlauf entsteht gleich beim Laden und wird nach
    // jedem Schritt neu gesetzt – auch wenn ein Schritt scheitert, sonst schliesst das naechste Zurueck die Seite.
    if (App.mobile) {
      // ein Schritt zurück; true = nichts mehr offen, ganz oben bei den Fotos -> App verlassen
      const backOnce = () => {
        let leave = false;
        try {
          const esc = () => document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
          // oberste Ebene: Blase, Menü-Blatt, Fenster (wie ein Tippen daneben), „Schnell zuordnen“ … (util.js closeTop)
          if (QrScan.back()) { /* Scanner zu */ }
          else if (document.querySelector('.sheet-back:not(#moreSheet)')) Util.closeMenu();
          else if (Util.closeTop(true)) { /* geschlossen */ }
          // „Text“ (0.4.2): erst das Ergebnis-Blatt, dann den Auswahlmodus
          else if (TextGrab.back()) { /* zu */ }
          else if (!$('#moreSheet').hidden) $('#moreSheet').hidden = true;
          else if (ExtView.isOpen()) ExtView.close();
          else if (!$('#viewer').hidden) esc();
          else if (SettingsView.back()) { /* Unterseite -> Liste */ }
          else if (Docs.viewerOpen()) Docs.closeViewer();
          else if (Timeline.selected().length && App.view === 'photos') Timeline.clearSel();
          else if (typeof Albums !== 'undefined' && Albums.back?.()) { /* Albumseite -> Alben */ }
          // „Dateien“: erst die Auswahl, dann dorthin, woher man kam (wie Google Files), erst ganz oben weiter
          else if (FileMan.backStep()) { /* zurück */ }
          else if (App.view !== 'photos') show('photos');
          else leave = true;
        } catch (e) { Api.log('zurück', String(e)); if (App.view !== 'photos') show('photos'); }
        return leave;
      };
      // App am Handy: die Zurück-Taste kommt direkt von Android (Tauri „back-button“), unabhängig vom Verlauf der
      // WebView – Chrome überspringt Verlaufseinträge ohne vorheriges Tippen, dann schloss Zurück sofort die App.
      // Ganz oben: in den Hintergrund wie bei Android üblich. Im Browser (Server-Ausgabe): über den Verlauf.
      let native = false;
      const tapp = !Api.server && window.__TAURI__?.app;
      if (tapp?.onBackButtonPress) {
        try { await tapp.onBackButtonPress(() => { if (backOnce()) Api.invoke('app_leave').catch(() => {}); }); native = true; }
        catch (e) { Api.log('zurück', 'Taste nicht abfangbar: ' + e); }
      }
      if (!native) {
        addEventListener('popstate', () => {
          if (backOnce()) history.back();
          else history.pushState({ uf: 1 }, '');
        });
        // nach dem Wiederaufnehmen: der Verlaufseintrag muss da sein
        document.addEventListener('visibilitychange', () => { if (!document.hidden && history.state?.uf !== 1) history.pushState({ uf: 1 }, ''); });
        // Chrome überspringt beim Zurück Einträge, die ohne Tippen angelegt wurden (der beim Laden) – dann verließ Zurück
        // die Seite ganz (A06). Bei der ersten Berührung/Taste einen Eintrag mit Nutzer-Geste nachlegen.
        const arm = () => { history.pushState({ uf: 1 }, ''); removeEventListener('pointerdown', arm, true); removeEventListener('keydown', arm, true); };
        addEventListener('pointerdown', arm, true);
        addEventListener('keydown', arm, true);
      }
    }
    await Api.listen('index-progress', p => { Status.update(p); Onboard.progress(p); });
    // 1.2.10: „Gesichter werden sortiert …“ in der Statuszeile
    // ohne Inhalt = Abgleich nach dem Wiederverbinden (api.js RESYNC): Stand selbst holen (Abnahme F3)
    const busyNow = () => Api.invoke('people_busy').then(Status.people, () => {});
    await Api.listen('people-busy', on => on == null ? busyNow() : Status.people(on));
    busyNow();
    Onboard.init();
    // „Öffnen mit → Unforget“: fremde Datei nur ansehen
    ExtView.init();
    Status.update(await Api.invoke('index_status'));
    Timeline.reload();
  }
  addEventListener('DOMContentLoaded', start);
  // Kontextmenue der WebView aus (ausser in Eingabefeldern)
  // (Textebene über Dokumenten: langer Druck markiert dort Text – Android braucht dafür das contextmenu-Ereignis)
  addEventListener('contextmenu', e => { if (!e.target.closest('input, textarea, .tl')) e.preventDefault(); });
})();
