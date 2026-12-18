// Ansicht „Handys“ (PC und Server): alles zum Sichern an EINER Stelle (docs/konzept-bedienung.md).
// Kopf: je Handy ein Chip, „Handy verbinden“, Einfach | Erweitert, ⋯ (Umbenennen, Meins/Jemand anderes, Jetzt prüfen,
// Trennen). Darunter eine Karte mit dem Fortschritt in Worten und dem Sicherungsordner.
// Einfach: nur die wichtigsten Ordner, je Zeile Aus · Laufend sichern · Einmal übertragen, Ziel als Text mit „Ändern“.
// Erweitert: zwei Seiten wie ein Dateimanager (links Handy, rechts PC/Server) mit Pfadleiste, Zurück/Hoch,
// Ordnern und Dateien (Größe, Geändert), Mehrfachauswahl, Ziehen; darunter „Übertragungen“ und „Regeln“.
// Rust: uf-app syncfolders.rs / syncnet.rs, Kern uf-core/syncrules.rs. Das Handy bleibt Client.
const Phones = (() => {
  const { h } = Util;
  const ROOT = '/storage/emulated/0';
  const DL = ROOT + '/Download/Unforget';
  const n = x => (x || 0).toLocaleString(Util.locale());
  const rel = p => (p || '').replace(/^\/storage\/emulated\/0\/?/, '');
  const sep = p => (p.includes('\\') ? '\\' : '/');
  const join = (a, b) => a.replace(/[\\/]+$/, '') + sep(a) + b;
  const low = s => String(s || '').toLowerCase();
  const fmtTime = ms => ms ? Util.fmtDateTime(new Date(ms)).slice(0, -3) : '';
  const dur = s => s < 90 ? T('{0} s', Math.max(1, Math.round(s))) : s < 5400 ? T('{0} min', Math.round(s / 60)) : T('{0} h', (s / 3600).toFixed(1));
  const ago = ms => {
    if (!ms) return T('noch nie');
    const m = Math.round((Date.now() - ms) / 60000);
    return m < 1 ? T('gerade eben') : m < 60 ? T('vor {0} min', m) : m < 60 * 24 ? T('vor {0} h', Math.round(m / 60)) : Util.fmtDateTime(new Date(ms));
  };
  const here = () => Api.server ? T('Dieser Server') : T('Dieser PC');
  const hereIcon = () => Api.server ? 'i-disk' : 'i-pc';

  // Zustand der Ansicht
  let st = null;       // sync_state
  let dev = null;      // gewähltes Handy (Gerätekennung)
  let d = null;        // folders_view dieses Handys
  let lost = [];       // 1.2.1: target_lost – Sicherungsziele, die fehlen
  let mode = Util.pref.get('sfMode', 'simple');
  let tab = 'rules';
  // Erweitert: links Handy-Pfad (relativ zum Speicher, '' = oben), rechts PC-Ordner
  const ex = { ph: '', phHist: [], phSel: new Set(), phFiles: null, phFilesAt: 0, phBusy: false, pc: null, pcList: null, pcHist: [], pcSel: new Set() };

  const sec = () => document.getElementById('v-phones');
  const phones = () => (st?.peers || []).filter(p => p.role === 'phone');
  const peer = () => phones().find(p => p.device === dev);

  // Erst alles laden, dann tauschen und zeichnen – nie zwischendurch „Lade …“ (das flackerte während Übertragungen);
  // hat sich nichts geändert, bleibt die Ansicht, wie sie ist (Scrollstelle, Auswahl, offene Ordner)
  let shown = '';
  async function page(want, force = true) {
    if (App.view !== 'phones') return;
    const nst = await Api.invoke('sync_state').catch(e => ({ peers: [], error: String(e) }));
    const ps = (nst?.peers || []).filter(p => p.role === 'phone');
    if (want && ps.some(p => p.device === want)) dev = want;
    if (!ps.some(p => p.device === dev)) dev = Util.pref.get('phPick', null);
    if (!ps.some(p => p.device === dev)) dev = ps[0]?.device || null;
    if (dev) Util.pref.set('phPick', dev);
    let nd = null;
    if (dev && ps.find(p => p.device === dev)?.owner === 'mine') {
      try { nd = await Api.invoke('folders_view', { device: dev }); } catch (e) { Api.log('handys', String(e)); nd = d; }
    }
    // 1.2.1: Sicherungsziele, die fehlen (Karte oben)
    const nl = await Api.invoke('target_lost').catch(() => []);
    st = nst; d = nd; lost = nl || [];
    if (mode === 'advanced' && d && !ex.pcList) await pcGo(d.target || null, false);
    const sig = JSON.stringify([st, d, dev, mode, lost]);
    if (!force && sig === shown) return;
    shown = sig;
    draw();
  }
  const reload = () => page();
  // von Ereignissen (Übertragung läuft): gebündelt und nur bei Änderung neu zeichnen
  const refresh = Util.throttle(() => page(undefined, false), 2500, 300);

  // ---------- Kopf ----------
  function head() {
    const ps = phones(), p = peer();
    const mine = p?.owner === 'mine';
    const more = p ? Util.moreBtn(() => [
      { ic: 'i-pen', label: T('Umbenennen …'), fn: () => SyncUI.rename(p).then(reload) },
      // 0.4 Server, Mitglied: das Handy gehört immer ihm; „Jetzt prüfen“ vergleicht mit der ganzen Bibliothek (Verwalter)
      App.role === 'member' ? false : { ic: 'i-user', label: mine ? T('Gehört jemand anderem …') : T('Ist mein Gerät …'), sub: mine ? T('getrennt sichern') : T('alles abgleichen'), fn: () => owner(p) },
      mine && d?.target && App.role !== 'member' ? { ic: 'i-search', label: T('Jetzt prüfen'), sub: T('fehlt etwas am PC?'), fn: () => SyncUI.check() } : false,
      st.reports?.[p.device]?.report?.skipped?.length ? { ic: 'i-warn', label: T('Ausgelassene Fotos ({0})', st.reports[p.device].report.skipped.length), fn: () => skipped(p) } : false,
      null,
      { ic: 'i-close', label: p.paired === false ? T('Entfernen …') : T('Trennen …'), danger: true, fn: () => SyncUI.unpair(p).then(reload) },
    ], T('Aktionen für {0}', p.name)) : null;
    return h('header', { class: 'vbar ph-head' }, h('h1', {}, T('Handys')),
      h('div', { class: 'chips ph-pick', role: 'tablist' }, ps.map(x => h('button', { class: 'chip' + (x.device === dev ? ' on' : ''), role: 'tab', 'aria-selected': String(x.device === dev),
        onclick: () => { resetEx(); page(x.device); } }, Util.icon('i-phone'), x.name))),
      ps.length ? h('button', { class: 'txt', onclick: connect }, Util.icon('i-plus'), h('span', {}, T('Handy verbinden …'))) : null,
      h('div', { class: 'grow' }),
      mine && d ? h('div', { class: 'seg', role: 'tablist' }, [['simple', T('Einfach')], ['advanced', T('Erweitert')]].map(([k, l]) =>
        h('button', { class: mode === k ? 'on' : '', role: 'tab', 'aria-selected': String(mode === k), onclick: async () => { mode = k; Util.pref.set('sfMode', k); if (k === 'advanced' && !ex.pcList) await pcGo(d.target || null, false); draw(); } }, l))) : null,
      more);
  }

  async function owner(p) {
    const to = p.owner === 'mine' ? 'other' : 'mine';
    const ok = await Ask.confirm(h('div', {}, h('b', {}, to === 'other' ? T('„{0}“ gehört jemand anderem?', p.name) : T('„{0}“ ist dein Gerät?', p.name)),
      h('p', { class: 'hint' }, to === 'other'
        ? T('Die Fotos des Geräts werden hier gesichert, aber getrennt als eigenes Album. Es sieht nur Alben, die du mit ihm teilst – keine Favoriten, Namen oder anderen Fotos.')
        : T('Alles gleicht sich ab – Namen, Alben, Favoriten, Angaben.'))), { ok: T('Ändern') });
    if (!ok) return;
    await Api.invoke('sync_owner', { device: p.device, owner: to }).catch(e => Ask.alert(T(String(e))));
    reload();
  }
  function skipped(p) {
    const x = st.reports?.[p.device];
    Ask.alert(h('div', {}, h('b', {}, T('Ausgelassene Fotos')), SyncUI.skipList(x?.report?.skipped, true)), { kind: 'wide' });
  }

  // 1.2.7 H-1: Fehler eines alten Einmal-Auftrags zählt nicht mehr, wenn der Ordner inzwischen laufend gesichert wird
  const ruleOn = src => (d?.rules || []).some(r => r.on && !r.conflict && String(r.phone).toLowerCase() === String(src).toLowerCase());
  const failedErr = () => (d?.jobs || []).map(j => j.progress?.state === 'error' && !(j.dir === 'up' && ruleOn(j.src)) && j.progress.error).find(Boolean)
    || (d?.rules || []).map(r => r.on && !r.conflict && r.progress?.error).find(Boolean) || null;

  // ---------- Karte: Fortschritt und Sicherungsordner ----------
  function statusCard() {
    const p = peer();
    const tx = Transfer.forDevice(dev);
    const jobsOpen = (d?.jobs || []).filter(j => !j.cancelled && !['done', 'cancelled', 'error', 'nospace'].includes(j.progress?.state)).length;
    let line, sub = null, bar = null, cls = '';
    if (p.paired === false) { line = T('Getrennt – die Regeln ruhen.'); sub = T('Erneut verbinden macht nahtlos weiter.'); cls = 'warn'; }
    // 1.2.5: Ziel fehlt oder liegt im Datenordner – es wird nichts übertragen, also nicht „Fertig“ behaupten
    else if (d && (!d.target || d.targetInData)) { line = T('Pausiert – erst festlegen, wohin gesichert wird'); sub = T('Siehe „Wohin sichern?“ unten.'); cls = 'warn'; }
    else if (tx && !tx.ok) { line = tx.text; bar = tx.busy || tx.warn ? tx : null; cls = tx.warn ? 'warn' : ''; sub = tx.busy ? T('„Fertig“ steht hier erst, wenn nichts mehr offen ist.') : tx.wait && !d?.live ? T('Unforget am Handy öffnen, dann geht es gleich weiter.') : null; }
    else if (jobsOpen) { line = T('{0} Übertragungen warten auf den nächsten Abgleich des Handys.', jobsOpen); }
    // noch nichts gewählt: nicht „Fertig – alles gesichert“ behaupten
    // 1.2.7: nach erneutem Verbinden sind Regeln schon an – dann nur noch „Übernehmen“ offen, nicht „nichts ausgewählt“
    else if (d?.pending && p.owner === 'mine' && (d.rules || []).some(r => r.on)) { line = T('Wartet auf „Übernehmen“'); sub = T('Das Handy sendet erst, wenn du unten übernimmst.'); }
    else if (d?.pending && p.owner === 'mine') { line = T('Noch nichts ausgewählt'); sub = T('Wähle unten, was gesichert wird.'); }
    // 1.2.7 H-1: Auftrag oder Regel mit Fehler – nicht „alles gesichert“ behaupten, den ersten Fehler nennen
    else if (tx?.ok && failedErr()) { line = T('Fertig – nicht alles übertragen'); cls = 'warn'; sub = T('Fehler: {0}', T(failedErr())); }
    else if (tx?.ok) { line = T('Fertig – alles gesichert'); cls = 'ok'; sub = T('Zuletzt abgeglichen {0}', ago(p.seen)); }
    else { line = p.seen ? T('Zuletzt abgeglichen {0}', ago(p.seen)) : T('Noch nicht abgeglichen'); }
    if (d?.live && !sub && p.paired !== false) sub = T('Unforget ist am Handy gerade offen – Änderungen wirken sofort.');
    const mine = p.owner === 'mine';
    return h('div', { class: 'card ph-card' },
      h('div', { class: 'ph-line ' + cls, role: 'status', 'aria-live': 'polite' }, cls === 'ok' ? Util.icon('i-check') : cls === 'warn' ? Util.icon('i-warn') : null, h('b', {}, line)),
      bar ? h('div', { class: 'pbar' + (bar.warn ? ' warn' : '') }, h('i', { style: `width:${Math.round(100 * Math.min(1, bar.pct || 0))}%` })) : null,
      sub ? h('div', { class: 'hint' }, sub) : null,
      h('div', { class: 'ph-target hint' }, mine ? T('Sicherungsordner') + ': ' : T('Fotos von {0} liegen in', p.name) + ': ',
        tgtLabel(d?.target || (App.role === 'member' ? '' : App.settings.syncTarget) || ''),
        mine ? [' · ', (d?.layout || App.settings.syncLayout || 'date') === 'date' ? T('Unterordner Jahr / Monat') : T('Unterordner wie am Handy')] : null,
        // 1.2.7: Mitglied ohne Ziel – „Wohin sichern?“ unten sagt, was zu tun ist; hier kein leerer Ordner-Dialog
        App.role === 'member' && !d?.target ? null : [' · ', h('button', { class: 'link', onclick: target }, T('Ändern …'))]),
      // 0.4: Speicher des Handys (meldet es beim Abgleich, mit „Zugriff auf alle Dateien“)
      storageBox());
  }
  // Ziel in der Kartenzeile. Server: „Freigabe › Unterordner“; liegt es nicht in einer eigenen Freigabe (z. B. Handy
  // eines Mitglieds beim Verwalter) wie bisher: Ordnername und in Klammern der Ordner, in dem er liegt (1.2.1)
  function tgtLabel(t) {
    if (!t) return h('span', { class: 'warn' }, T('noch keiner gewählt'));
    const s = !Api.server ? '' : t === d?.target && d?.targetShow ? d.targetShow : shareShow(t, d?.baseKind === 'phone' ? dev : '');
    if (s) return h('b', Util.tipped({}, t), s);
    const b = h('b', Util.tipped({}, t), Util.baseName(t));
    const up = s === null ? '' : t.replace(/[\\/]+$/, '').replace(/[\\/]?[^\\/]*$/, '');
    return up ? [b, h('span', {}, ' (' + up + ')')] : b;
  }
  function storageBox() {
    const u = d?.caps?.storage;
    if (!u?.total) return null;
    return h('div', { class: 'ph-storage' }, h('div', { class: 'row' }, h('div', { class: 'hint grow' }, h('b', {}, T('Speicher am Handy')), u.at ? ' · ' + T('Stand {0}', ago(u.at)) : ''),
      h('button', { class: 'txt', onclick: () => Space.open({ device: dev, name: peer().name }) }, Util.icon('i-trash', 'ic sm'), ' ', T('Platz schaffen …'))),
      FileMan.usageBar(u, { rest: 'rest' }));
  }

  // nur die Statuskarte tauschen (laufende Übertragung), und nur wenn sich ihr Text oder Balken geändert hat
  function drawStatus() {
    const old = sec()?.querySelector('.ph-card');
    if (!old || !peer()) return;
    const neu = statusCard();
    if (neu.outerHTML === old.outerHTML) return;
    // Balken weich nachführen statt neu einsetzen
    const ob = old.querySelector('.pbar i'), nb = neu.querySelector('.pbar i');
    if (ob && nb && old.querySelector('.ph-line')?.outerHTML === neu.querySelector('.ph-line')?.outerHTML) { ob.style.width = nb.style.width; return; }
    old.replaceWith(neu);
  }

  // 1.2.6 G: Server – Ziel als „Freigabe › Unterordner“. Das Ziel gibt es evtl. noch nicht (entsteht beim ersten
  // Abgleich): beim nächsten vorhandenen Elternordner fragen. '' = liegt nicht in einer eigenen Freigabe
  // device: eigenes Ziel dieses Handys – in den Freigaben seines Eigentümers nachsehen
  async function shareShowOf(p, device) {
    let up = String(p || '').replace(/[\\/]+$/, ''), rest = [];
    while (up) {
      try {
        const d = await Api.invoke('dirs_list', device ? { path: up, device } : { path: up });
        return d.show ? [d.show, ...rest].join(' › ') : '';
      } catch { const i = Math.max(up.lastIndexOf('/'), up.lastIndexOf('\\')); rest.unshift(up.slice(i + 1)); up = i > 0 ? up.slice(0, i) : ''; }
    }
    return '';
  }
  // für die Statuskarte (wird oft neu gezeichnet und per outerHTML verglichen): Ergebnis merken; null = wird geholt
  const shareShown = new Map();
  function shareShow(p, device) {
    const k = (device || '') + '|' + p;
    if (shareShown.has(k)) return shareShown.get(k);
    shareShown.set(k, null);
    shareShowOf(p, device).then(s => { shareShown.set(k, s); drawStatus(); });
    return null;
  }

  // Sicherungsordner und Aufteilung – das einzige Zuhause dieser beiden Einstellungen
  async function target() {
    // 1.2.6: eigenes Ziel dieses Handys (Mitglied, eigene Freigabe, Handy eines anderen Kontos) – nur dieses Handy
    const perPhone = d?.baseKind === 'phone';
    const member = App.role === 'member';
    const cur = (perPhone ? d?.base : App.settings.syncTarget) || '';
    const lay = App.settings.syncLayout || 'date';
    let layNow = lay;
    // 1.2.6 G: am Server nur Freigaben mit Schreibrecht – Feld zeigt „Freigabe › Unterordner“, gewählt wird per Liste
    const srv = !!Api.server;
    let val = cur;
    const inp = h('input', { type: 'text', value: srv ? '' : cur, ...(srv ? { readonly: '' } : {}),'aria-label': T('Sicherungsordner'), placeholder: srv ? T('Noch kein Ordner gewählt') : T('z. B. ein Ordner am NAS') });
    const showSrv = async p => {
      inp.value = p || '';
      if (!p) return;
      const s = await shareShowOf(p, perPhone ? dev : '');
      if (val === p && s) inp.value = s;
    };
    // Ziel des Handys: Anzeige vom Server (der Verwalter kann die Freigabe eines Mitglieds evtl. nicht auflisten)
    if (srv && perPhone && cur && d?.baseShow) inp.value = d.baseShow;
    else if (srv) showSrv(cur);
    const seg = h('div', { class: 'seg seg-full' });
    const drawSeg = () => seg.replaceChildren(...[['date', T('Jahr / Monat')], ['phone', T('Wie am Handy')]].map(([k, l]) =>
      h('button', { class: layNow === k ? 'on' : '', onclick: () => { layNow = k; drawSeg(); } }, l)));
    drawSeg();
    const ok = await Ask.confirm(h('div', { class: 'ph-dlg tg-dlg' }, h('b', {}, T('Sicherungsordner')),
      h('p', { class: 'hint' }, perPhone ? T('Hierher kommen die Fotos und Ordner dieses Handys, in einen eigenen Ordner. Andere Handys bleiben, wo sie sind.')
        : srv ? T('Hierher kommen die Fotos und Ordner aller Handys, je Handy in einen eigenen Ordner.') : T('Hierher kommen die Fotos und Ordner aller Handys, je Handy in einen eigenen Ordner. Gern auch ein Netzlaufwerk.')),
      h('div', { class: 'org-in' }, inp, h('button', { onclick: async () => {
        const x = await Api.pickFolder(srv ? val : inp.value, perPhone ? dev : undefined);
        if (!x) return;
        if (srv) { val = x; showSrv(x); } else inp.value = x;
      } }, T('Wählen …'))),
      // Aufteilung gilt für alle Handys – Einstellung des Verwalters
      member ? null : h('div', { class: 'tg-lay' }, h('span', {}, T('Fotos ohne eigene Zeile ablegen nach')), seg),
      h('p', { class: 'hint' }, T('Schon Gesichertes bleibt, wo es ist. Der neue Ordner gilt ab dem nächsten Abgleich.'))), { ok: T('Übernehmen') });
    if (!ok) return;
    const nv = (srv ? val : inp.value).trim();
    // 1.2.1: neuer Ordner – erst abgleichen, was dort schon liegt (nichts doppelt holen)
    if (perPhone) { if (nv && nv !== cur && !await moveTo({ kind: 'phone', device: dev }, nv)) return; }
    else if (nv !== cur) { if (nv && cur) { if (!await moveTo({ kind: 'photos' }, nv)) return; } else await SettingsView.set('syncTarget', nv); }
    if (!member && layNow !== lay) await SettingsView.set('syncLayout', layNow);
    reload();
  }

  // ---------- 1.2.5: „Wohin sichern?“ – Ziel bestätigen statt still einen Vorschlag nehmen ----------
  function whereCard(d) {
    const box = h('div', { class: 'grow' }, h('b', {}, T('Wohin sichern?')), ' ',
      d.targetInData ? T('Der Sicherungsordner liegt im Datenordner von Unforget (am Server die Systemplatte) – dort wird nicht gesichert.') : T('Ohne Sicherungsordner wird nichts übertragen.'));
    const btns = h('div', { class: 'row-btns' });
    const card = h('div', { class: 'note warn' }, Util.icon('i-warn'), box, btns);
    Api.invoke('sync_default_target').then(tg => {
      // A4-1: Mitglied ohne Freigabe (own=false, noShare) kann weder anlegen noch wählen
      if ((tg.own || (App.role === 'member' && tg.noShare)) && !tg.suggest) { box.append(h('div', { class: 'sub' }, T('Du hast noch keine eigene Freigabe – bitte den Verwalter fragen.'))); return; }
      const use = async (p) => {
        // 1.2.6: Ziel nur dieses Handys (Mitglied u. a.) – das globale Ziel bleibt
        if (d.baseKind === 'phone') { if (await moveTo({ kind: 'phone', device: dev }, p)) reload(); return; }
        const cur = App.settings.syncTarget || '';
        if (cur && cur !== p) { if (!await moveTo({ kind: 'photos' }, p)) return; } else await SettingsView.set('syncTarget', p);
        reload();
      };
      if (tg.suggest) {
        // 1.2.6 G: am Server „Freigabe › Unterordner“ statt des vollen Pfads
        box.append(h('div', { class: 'sub' }, T('Vorschlag:'), ' ', h('span', Util.tipped({ class: 'path' }, tg.suggest), tg.suggestShow || tg.suggest)));
        btns.append(h('button', { class: 'primary', onclick: () => use(tg.suggest) }, T('Hierhin sichern')));
      } else if (tg.choices?.length) {
        // 1.2.6 F: mehrere Freigaben mit Schreibrecht – keine raten, zur Wahl stellen
        box.append(h('div', { class: 'sub' }, T('In welche Freigabe sichern?')));
        btns.append(...tg.choices.map(c => h('button', { onclick: () => use(c.path) }, c.name + ' › Handys')));
      } else if (tg.noShare) box.append(h('div', { class: 'sub' }, T('Keine Freigabe zum Sichern gefunden – unter „Freigaben“ eine anlegen oder einen Ordner wählen.')));
      if (!tg.own) btns.append(h('button', { class: 'txt', onclick: target }, tg.suggest ? T('Anderer Ordner …') : T('Wählen …')));
    }).catch(() => btns.append(h('button', { class: 'txt', onclick: target }, T('Wählen …'))));
    return card;
  }

  // ---------- 1.2.1: Sicherungsziel fehlt ----------
  // Ziel wechseln: erst zählen, was im neuen Ordner schon liegt; kommt etwas neu, vorher fragen; dann umstellen
  async function moveTo(args, path) {
    const said = (r) => r.fresh === 1 ? T('{0} von {1} schon da, 1 kommt neu', n(r.here), n(r.total))
      : T('{0} von {1} schon da, {2} kommen neu', n(r.here), n(r.total), n(r.fresh));
    Files.toast(T('Prüfe den Ordner …'));
    let r;
    try { r = await Api.invoke('target_move', { ...args, path, apply: false }); } catch (e) { Ask.alert(T(String(e))); return false; }
    if (r.total && r.fresh && !await Ask.confirm(h('div', {}, h('b', {}, said(r)),
      h('p', { class: 'hint' }, T('Was im neuen Ordner fehlt, holt Unforget beim nächsten Abgleich noch einmal vom Handy – soweit es dort noch liegt.')),
      h('p', { class: 'hint path' }, path)), { ok: T('Übernehmen') })) return false;
    try { r = await Api.invoke('target_move', { ...args, path, apply: true }); } catch (e) { Ask.alert(T(String(e))); return false; }
    if (args.kind === 'photos') App.settings.syncTarget = path;
    if (r.total) Files.toast(said(r));
    // alten Ordner prüfen/aufräumen darf nur der Verwalter
    if (r.old && App.role !== 'member') offerOld(args, r.old);
    return true;
  }
  // 1.2.2: alter Ordner enthält nur Kopien (Größe + Inhalt mit dem neuen Ziel verglichen) -> Papierkorb anbieten,
  // nie von selbst löschen
  async function offerOld(args, old) {
    let cp;
    try { cp = await Api.invoke('target_old', { ...args, old, trash: false }); } catch { return; }
    if (!cp) return;
    const mb = Util.fmtBytes(cp.bytes);
    if (!await Ask.confirm(h('div', {}, h('b', {}, T('Alter Ordner enthält nur Kopien ({0} Dateien, {1}) – in den Papierkorb?', n(cp.files), mb)),
      h('p', { class: 'hint path' }, old),
      h('p', { class: 'hint' }, T('Jede Datei liegt mit gleichem Inhalt im neuen Ziel.'))), { ok: T('In den Papierkorb'), cancel: T('Behalten') })) return;
    try { await Api.invoke('target_old', { ...args, old, trash: true }); Files.toast(T('Alter Ordner liegt im Papierkorb.')); }
    catch (e) { Ask.alert(T(String(e))); }
  }
  // je fehlendes Ziel eine Karte; Regeln unter einem fehlenden Sicherungsordner stecken in dessen Karte
  function lostCards() {
    const inside = (a, b) => { const x = low(a).replace(/[\\/]+$/, ''), y = low(b); return y === x || y.startsWith(x + '\\') || y.startsWith(x + '/'); };
    const ph = lost.filter(l => l.kind === 'photos');
    const xs = [...ph, ...lost.filter(l => l.kind === 'rule' && l.device === dev && !ph.some(p => inside(p.path, l.path)))];
    return xs.map(l => h('div', { class: 'note lost', role: 'alert' }, Util.icon('i-warn'),
      h('div', { class: 'grow' },
        h('b', {}, T('Sicherungsziel nicht gefunden: {0} – Laufwerk verbunden?', l.path)),
        h('div', { class: 'sub' }, l.kind === 'rule' ? T('Ordner „{0}“', l.name) + ' · ' : '',
          T('Bis dahin holt Unforget nichts und legt nichts neu an – so kommt nichts doppelt.'), ' ',
          h('button', { class: 'link', onclick: () => recreate(l) }, T('Ordner neu anlegen …')))),
      h('button', { class: 'txt', onclick: () => change(l) }, T('Ziel ändern …')),
      h('button', { class: 'txt', onclick: recheck }, T('Erneut prüfen'))));
  }
  async function recheck() {
    const before = lost.length;
    lost = await Api.invoke('target_lost', { recheck: true }).catch(() => lost);
    Files.toast(lost.length < before ? T('Sicherungsziel wieder gefunden.') : T('Noch nicht gefunden.'));
    reload();
  }
  async function change(l) {
    const x = await Api.pickFolder(l.path);
    if (x && await moveTo(l.kind === 'rule' ? { kind: 'rule', device: l.device, rule: l.rule } : { kind: 'photos' }, x)) reload();
  }
  // bewusst schwer erreichbar und nur mit Rückfrage samt Zahl der Dateien, die dann noch einmal kommen
  async function recreate(l) {
    const ok = await Ask.confirm(h('div', {}, h('b', {}, T('Ordner „{0}“ neu anlegen?', Util.baseName(l.path))),
      h('p', { class: 'hint' }, T('Dann holt Unforget {0} Dateien noch einmal vom Handy, soweit sie dort noch liegen. Liegen sie nur an einem anderen Ort (z. B. nach einem Umzug am NAS), besser „Ziel ändern …“ wählen – sonst gibt es sie doppelt.', n(l.files))),
      h('p', { class: 'hint path' }, l.path)), { ok: T('{0} Dateien neu holen', n(l.files)), danger: true });
    if (!ok) return;
    await Api.invoke('target_recreate', { path: l.path }).catch(e => Ask.alert(T(String(e))));
    reload();
  }

  // ---------- Einfach ----------
  const ruleFor = phone => d.rules.find(r => low(r.phone) === low(phone));
  const upJob = phone => d.jobs.filter(j => j.dir === 'up' && low(j.src) === low(phone)).sort((a, b) => b.created - a.created)[0];
  // Anzahl und Größe eines Handy-Ordners samt Unterordnern (aus der Ordnerliste des Handys)
  function sizeOf(phone) {
    const p = low(rel(phone));
    let files = 0, bytes = 0;
    for (const x of d.tree) { const q = low(x.path); if (q === p || q.startsWith(p + '/')) { files += x.files; bytes += x.bytes; } }
    return { files, bytes };
  }
  // Regel-Ziel ändern (Liste und Ordnerzeile): wie „Ziel ändern“ auf der roten Karte – zählen, fragen, umschreiben
  async function ruleTarget(r) {
    // 1.2.8: Mitglied ohne Freigabe – derselbe Hinweis wie auf der Karte statt eines leeren Auswahldialogs
    if (App.role === 'member') {
      const tg = await Api.invoke('sync_default_target').catch(() => null);
      if (tg && (tg.own || tg.noShare) && !tg.suggest) return Ask.alert(T('Du hast noch keine eigene Freigabe – bitte den Verwalter fragen.'));
    }
    const dir = await Api.pickFolder(r.pc);
    if (dir && await moveTo({ kind: 'rule', device: dev, rule: r.uid }, dir)) reload();
  }
  async function saveRule(args) {
    try { await Api.invoke('rule_save', { device: dev, ...args }); } catch (e) { Ask.alert(T(String(e))); }
    await reload();
  }
  async function removeRule(r) {
    if (!await Ask.confirm(T('Regel „{0}“ entfernen? Die Dateien am PC bleiben.', r.name), { ok: T('Entfernen'), danger: true })) return;
    await Api.invoke('rule_remove', { device: dev, uid: r.uid }).catch(e => Ask.alert(T(String(e))));
    await reload();
  }
  // Ziel als kurzer Text: unter dem Sicherungsordner „Handy › Kamera“, sonst der Ordnername (voller Pfad als Hinweis)
  function targetText(pc) {
    const base = d?.base || (App.role === 'member' ? '' : App.settings.syncTarget) || '';
    if (base && low(pc).startsWith(low(base))) return pc.slice(base.length).replace(/^[\\/]+/, '').split(/[\\/]/).join(' › ');
    if (pc.startsWith('~/')) return pc.slice(2);
    return Util.baseName(pc);
  }

  // eine Zeile = ein oder mehrere Handy-Ordner (WhatsApp: neue und alte Ablage), parts: [{ phone, name, hint }]
  function row(name, parts, isNew) {
    const xs = parts.map(p => {
      const r = ruleFor(p.phone), j = upJob(p.phone), jp = j?.progress || {};
      return { ...p, r, j, jp, jobOpen: j && !j.cancelled && !['done', 'cancelled', 'error', 'nospace'].includes(jp.state) };
    });
    const on = x => x.r && x.r.on && !x.r.conflict;
    // Alte Fotosicherung („Alle übrigen Foto-Ordner“): ein Foto-Ordner ohne eigene Regel läuft darüber mit
    const sel = (d.caps?.syncFolders || []).map(low);
    const viaAll = phone => {
      const p = low(rel(phone));
      const photo = /^(dcim|pictures)(\/|$)/.test(p) || /^android\/media\/com\.whatsapp\/whatsapp\/media(\/|$)/.test(p) || /^whatsapp\/media(\/|$)/.test(p);
      const ph = low(phone);
      return d.photosOn && photo && (!sel.length || sel.some(f => ph.startsWith(f) || f.startsWith(ph + '/')));
    };
    const auto = !xs.some(x => x.r) && xs.some(x => viaAll(x.phone));
    const mode = xs.every(on) ? 'rule' : xs.some(x => x.jobOpen) ? 'once' : auto ? 'rule' : 'off';
    const blocked = xs.some(x => x.hint && !(x.r && x.r.on)) || !d.target && xs.some(x => !x.r);
    const set1 = async (x, m) => {
      const { r, phone } = x;
      if (m === 'rule') {
        if (!on(x)) await Api.invoke('rule_save', r ? { device: dev, uid: r.uid, phone: r.phone, pc: r.pc, name: r.name, on: true } : { device: dev, uid: null, phone, pc: null, name: x.name, on: true });
        return;
      }
      // aus: Regel ausschalten bzw. als Ausnahme anlegen (nimmt den Ordner auch aus der alten Fotosicherung;
      // das Ziel bleibt gemerkt), offene Übertragung abbrechen
      if (r?.on) await Api.invoke('rule_save', { device: dev, uid: r.uid, phone: r.phone, pc: r.pc, name: r.name, on: false });
      if (!r) await Api.invoke('rule_save', { device: dev, uid: null, phone, pc: null, name: x.name, on: false });
      if (x.jobOpen) await Api.invoke('job_cancel', { device: dev, uid: x.j.uid }).catch(() => {});
      if (m === 'once') {
        const fresh = await Api.invoke('folders_view', { device: dev });
        const dst = fresh.rules.find(q => low(q.phone) === low(phone))?.pc;
        if (dst) await copy('up', phone, dst, x.name, true);
      }
    };
    const set = async m => {
      if (m === mode && !auto) return;
      try { for (const x of xs) await set1(x, m); } catch (e) { Ask.alert(T(String(e))); }
      if (m === 'once') Files.toast(started());
      reload();
    };
    const sz = xs.reduce((a, x) => { const s = sizeOf(x.phone); return { files: a.files + s.files, bytes: a.bytes + s.bytes }; }, { files: 0, bytes: 0 });
    const x0 = xs[0];
    // Überschneidung in Worten: ein Unterordner hat schon eine eigene Regel (die Meldung aus dem Kern nennt sie)
    const overlap = m => { const k = /„(.+?)“/.exec(m || ''); return k ? T('Ein Unterordner wird schon einzeln gesichert („{0}“) – unter Erweitert → Regeln ändern.', k[1]) : T(m); };
    const warn = xs.map(x => x.r?.conflict ? T('wird schon über „{0}“ gesichert', x.r.conflict) : x.hint && mode !== 'rule' ? overlap(x.hint) : null).find(Boolean);
    // Stand rechts: offen / gesichert / einmal übertragen am …
    const pending = xs.reduce((s, x) => s + (x.r?.progress?.pending || 0), 0);
    const state = mode === 'once' ? h('span', { class: 'hint' }, stateText(xs.find(x => x.jobOpen).j))
      : mode === 'rule' && pending ? h('span', { class: 'hint' }, T('noch {0} offen', n(pending)))
        : mode === 'rule' && !auto && xs.some(x => x.r?.progress) ? h('span', { class: 'okc' }, T('gesichert'))
          : mode === 'off' && x0.j && x0.jp.state === 'done' ? h('span', { class: 'hint' }, T('übertragen am {0}', Util.fmtDate(new Date(x0.jp.at))))
            : mode === 'off' && x0.j && !x0.j.cancelled && ['error', 'nospace'].includes(x0.jp.state) ? h('span', { class: 'hint warn' }, stateText(x0.j)) : null;
    const ruled = xs.filter(x => x.r && (x.r.on || mode === 'once'));
    const tgt = mode === 'off' ? h('span', { class: 'hint' }, '–')
      : ruled.length ? ruled.map(x => h('div', Util.tipped({}, x.r.pc), targetText(x.r.pc), ' ',
        h('button', { class: 'link', onclick: () => ruleTarget(x.r) }, T('Ändern'))))
        : h('span', { class: 'hint' }, auto ? T('alte Fotosicherung') : '');
    return h('div', { class: 'li sf-li' + (blocked ? ' off' : '') },
      h('div', { class: 'sf-name' }, h('b', {}, name), isNew ? h('span', { class: 'tag new' }, T('neu am Handy')) : null,
        h('div', { class: 'sub' }, xs.map(x => rel(x.phone)).join(' · ')),
        warn ? h('div', { class: 'hint warn' }, warn) : null),
      h('span', { class: 'hint sf-size' }, sz.files ? `${n(sz.files)} · ${Util.fmtBytes(sz.bytes)}` : ''),
      h('div', { class: 'seg sf-mode', role: 'radiogroup', 'aria-label': T('Sichern: {0}', name) }, [['off', T('Aus')], ['rule', T('Laufend sichern')], ['once', T('Einmal übertragen')]].map(([k, l]) =>
        h('button', { class: (mode === k ? 'on' : '') + (k === 'off' ? ' off' : ''), role: 'radio', 'aria-checked': String(mode === k), disabled: blocked && k !== 'off', onclick: () => set(k) }, l))),
      h('div', { class: 'sf-tgt' }, tgt),
      h('div', { class: 'sf-state' }, state));
  }
  // Meldung nach dem Anlegen: bei offener App am Handy geht es gleich los
  const started = () => d?.live ? T('Übertragung angelegt – startet gleich.') : T('Übertragung angelegt – startet, sobald Unforget am Handy offen ist.');
  const stateText = j => {
    const p = j.progress || {};
    if (j.cancelled || p.state === 'cancelled') return T('abgebrochen');
    if (p.state === 'done') return T('fertig');
    if (p.state === 'nospace') return T('zu wenig Platz am Handy');
    if (p.state === 'error') return T('Fehler: {0}', T(p.error || ''));
    if (p.state === 'running') return p.files ? T('{0} von {1} Dateien', n(p.done_files), n(p.files)) : T('läuft');
    return d?.live ? T('startet gleich') : T('wartet, bis Unforget am Handy offen ist');
  };

  function simple() {
    const covered = phone => d.suggestions.some(s => (s.phones || [s]).some(p => low(p.phone) === low(phone)));
    const rows = d.suggestions.map(s => row(T(s.name), (s.phones || [s]).map(p => ({ phone: p.phone, name: p.name || s.name, hint: p.hint }))));
    // neue Ordner am Handy: normale Zeile mit Marke, nie doppelt zu einer Zeile darüber
    const fresh = (d.newDirs || []).filter(x => !covered(x.path)).map(x => row(T(x.name), [{ phone: x.path, name: x.name, hint: null }], true));
    // alles andere zählt nur: eigene Regeln ohne Zeile und weitere Ordner des Handys
    const shownPaths = [...d.suggestions.flatMap(s => (s.phones || [s]).map(p => low(rel(p.phone)))), ...(d.newDirs || []).map(x => low(rel(x.path)))];
    const isShown = p => shownPaths.some(s => p === s || p.startsWith(s + '/'));
    const tops = new Set();
    for (const x of d.tree) {
      const p = low(x.path);
      if (!x.files || isShown(p)) continue;
      // Ordner oberhalb einer Zeile (z. B. Pictures über Pictures/Screenshots): seine übrigen Unterordner einzeln zählen
      const parts = x.path.split('/');
      let k = 1;
      while (k < parts.length && shownPaths.some(s => s.startsWith(low(parts.slice(0, k).join('/')) + '/'))) k++;
      tops.add(low(parts.slice(0, k).join('/')));
    }
    const moreN = tops.size;
    // alte Fotosicherung nur noch, solange sie an ist (bei neuen Kopplungen ist sie aus und erscheint nicht)
    const legacy = d.photosOn ? h('div', { class: 'li sf-li' },
      h('div', { class: 'sf-name' }, h('b', {}, T('Alle übrigen Foto-Ordner')), ' ', Util.info(T('Die frühere Fotosicherung: Foto-Ordner ohne eigene Zeile gehen in den Sicherungsordner dieses Handys. Schaltest du sie aus, wird nur noch gesichert, was oben gewählt ist – die Zeile verschwindet dann und steht unter Erweitert → Regeln.'))),
      h('span', { class: 'sf-size' }),
      h('div', { class: 'seg sf-mode' }, [[false, T('Aus')], [true, T('Laufend sichern')]].map(([k, l]) =>
        h('button', { class: (d.photosOn === k ? 'on' : '') + (k ? '' : ' off'), onclick: async () => { await Api.invoke('photos_set', { device: dev, on: k }).catch(e => Ask.alert(T(String(e)))); reload(); } }, l))),
      h('div', { class: 'sf-tgt' }, d.target ? targetText(d.target) : ''), h('div', { class: 'sf-state' })) : null;
    return h('div', { class: 'sf-simple' },
      rows.length || fresh.length ? h('div', { class: 'list' }, ...rows, ...fresh, legacy,
        moreN ? h('button', { class: 'li sf-more', onclick: async () => { mode = 'advanced'; Util.pref.set('sfMode', mode); if (!ex.pcList) await pcGo(d.target || null, false); draw(); } },
          h('span', { class: 'grow' }, T('+ {0} weitere Ordner – unter Erweitert', n(moreN))), Util.icon('i-fwd', 'ic sm')) : null)
        : Util.blank('i-folders', T('Noch keine Ordnerliste'), d.treeAt ? T('Keiner der üblichen Ordner gefunden – unter „Erweitert“ jeden Ordner wählen.') : T('Die Ordner des Handys erscheinen nach seinem nächsten Abgleich. Öffne Unforget am Handy.')),
      h('p', { class: 'hint sf-legend' }, T('Laufend sichern: Neues kommt bei jedem Abgleich, am Handy Gelöschtes bleibt hier. Einmal übertragen: jetzt einmal, danach nichts mehr.')));
  }

  // ---------- Erweitert: zwei Seiten ----------
  const resetEx = () => { Object.assign(ex, { ph: '', phHist: [], phSel: new Set(), phFiles: null, phFilesAt: 0, pc: null, pcList: null, pcHist: [], pcSel: new Set() }); };
  // Unterordner eines Handy-Pfads aus der flachen Ordnerliste, mit Summen
  function phDirs(path) {
    const pre = path ? low(path) + '/' : '';
    const m = new Map();
    for (const x of d.tree) {
      const p = low(x.path);
      if (pre && !p.startsWith(pre)) continue;
      const rest = x.path.slice(pre.length);
      const name = rest.split('/')[0];
      if (!name) continue;
      const k = low(name);
      const e = m.get(k) || { name, path: (path ? path + '/' : '') + name, files: 0, bytes: 0, mtime: 0 };
      e.files += x.files; e.bytes += x.bytes; e.mtime = Math.max(e.mtime, x.mtime || 0);
      m.set(k, e);
    }
    return [...m.values()].sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }));
  }
  // Dateien eines Handy-Ordners: das Handy liefert sie in Sekunden, solange Unforget dort offen ist (Befehl phone_list)
  async function phLoadFiles() {
    ex.phFiles = null;
    if (!d.caps?.list || ex.phBusy) return;
    ex.phBusy = true;
    const path = ex.ph;
    try {
      const r = await Api.invoke('phone_list', { device: dev, path: ROOT + (path ? '/' + path : '') });
      if (path === ex.ph) { ex.phFiles = r; ex.phFilesAt = Date.now(); }
    } catch (e) { if (path === ex.ph) ex.phFiles = { error: String(e) }; }
    ex.phBusy = false;
    if (App.view === 'phones' && mode === 'advanced') draw();
  }
  function phGo(path, push = true) {
    if (push) ex.phHist.push(ex.ph);
    ex.ph = path; ex.phSel = new Set();
    phLoadFiles();
    draw();
  }
  async function pcGo(path, push = true) {
    try {
      const l = await Api.invoke('pc_dirs', { path: path || null });
      if (push && ex.pcList) ex.pcHist.push(ex.pc);
      ex.pcList = l; ex.pc = path || null; ex.pcSel = new Set();
    } catch (e) { Ask.alert(T(String(e))); }
  }

  const mark = on => on ? h('span', Util.tipped({ class: 'sf-mark', role: 'img', 'aria-label': T('wird laufend gesichert') }, T('wird laufend gesichert')), Util.icon('i-sync')) : h('span', {});
  // Zeile einer Liste; Klick wählt (Strg/Umschalt = mehrere), Doppelklick öffnet Ordner; Ziehen auf die andere Seite
  function fileRow(side, it, selSet, order, onOpen) {
    const key = it.path;
    const el = h('div', { class: 'frow' + (selSet.has(key) ? ' selx' : '') + (it.dir ? ' dir' : ''), 'data-side': side, 'data-path': it.full || it.path, role: 'row', tabindex: 0,
      'aria-selected': String(selSet.has(key)),
      onclick: e => {
        if (e.shiftKey && selSet.last) {
          const a = order.indexOf(selSet.last), b = order.indexOf(key);
          if (a >= 0 && b >= 0) for (let i = Math.min(a, b); i <= Math.max(a, b); i++) selSet.add(order[i]);
        } else if (e.ctrlKey || e.metaKey || e.target.closest('.fl-chk')) { selSet.has(key) ? selSet.delete(key) : selSet.add(key); }
        else { selSet.clear(); selSet.add(key); }
        selSet.last = key;
        draw();
      },
      ondblclick: () => it.dir && onOpen(it),
      onkeydown: e => { if (e.key === 'Enter' && it.dir) { e.preventDefault(); onOpen(it); } if (e.key === ' ') { e.preventDefault(); el.click(); } },
    },
      h('span', { class: 'fl-chk' }, h('input', { type: 'checkbox', class: 'pick', tabindex: -1, checked: selSet.has(key), 'aria-label': it.name })),
      Util.icon(it.dir ? 'i-folders' : 'i-file', 'ic fl-ic'),
      h('span', { class: 'ell', title: it.name }, it.name),
      h('span', { class: 'r hint' }, it.size ? Util.fmtBytes(it.size) : it.dir ? '' : '0 KB'),
      h('span', { class: 'hint fl-date' }, fmtTime(it.mtime)),
      mark(it.ruled));
    drag(el, side, it);
    return el;
  }
  const crumbs = (parts, go) => h('div', { class: 'inp crumbs', role: 'navigation' }, parts.map((p, i) => [i ? h('span', { class: 'hint' }, '›') : null,
    h('button', { class: 'link', onclick: () => go(i) }, p)]));

  function advanced() {
    // ----- links: Handy -----
    const dirs = phDirs(ex.ph).map(x => ({ ...x, dir: true, size: x.bytes, full: ROOT + '/' + x.path, ruled: d.rules.some(r => r.on && !r.conflict && low(r.phone) === low(ROOT + '/' + x.path)) }));
    const pf = ex.phFiles;
    const files = (pf?.files || []).map(f => ({ name: f.name, path: (ex.ph ? ex.ph + '/' : '') + f.name, full: ROOT + '/' + (ex.ph ? ex.ph + '/' : '') + f.name, size: f.size, mtime: f.mtime }));
    const phItems = [...dirs, ...files];
    const phOrder = phItems.map(x => x.path);
    const phParts = [peer().name, ...(ex.ph ? ex.ph.split('/') : [])];
    const phNote = !d.treeAt ? T('Die Ordnerliste kommt beim nächsten Abgleich des Handys.')
      : !d.caps?.list ? T('Dateien erscheinen ab Unforget 0.3 am Handy – bis dahin siehst du die Ordner.')
        : pf?.error ? T('Unforget am Handy öffnen, dann erscheint der Inhalt.')
          : ex.phBusy ? T('Lade Inhalt vom Handy …') : !pf && ex.ph ? T('Unforget am Handy öffnen, dann erscheint der Inhalt.') : null;
    const left = h('div', { class: 'card pane', role: 'grid', 'aria-label': peer().name },
      h('div', { class: 'ptool' },
        Util.ibtn('i-back', T('Zurück'), () => { if (ex.phHist.length) phGo(ex.phHist.pop(), false); }, 'plain'),
        Util.ibtn('i-up', T('Eine Ebene höher'), () => { if (ex.ph) phGo(ex.ph.split('/').slice(0, -1).join('/')); }, 'plain'),
        crumbs(phParts, i => phGo(phParts.slice(1, i + 1).join('/'))),
        Util.ibtn('i-sync', T('Neu laden'), () => { phLoadFiles(); reload(); }, 'plain')),
      h('div', { class: 'frow hd', role: 'row' }, h('span', {}), h('span', {}), h('span', {}, T('Name')), h('span', { class: 'r' }, T('Größe')), h('span', {}, T('Geändert')), h('span', {})),
      h('div', { class: 'pane-list scroll' }, phItems.map(it => fileRow('phone', it, ex.phSel, phOrder, x => phGo(x.path))),
        phNote ? h('div', { class: 'hint pane-note' }, phNote) : !phItems.length ? h('div', { class: 'hint pane-note' }, T('Leer')) : null),
      // Summen über alle Dateien (die Liste selbst zeigt höchstens 20 000 je Ordner)
      pf && pf.total > files.length ? h('div', { class: 'hint pane-note' }, T('… und {0} weitere – zum Auswählen den ganzen Ordner nehmen', n(pf.total - files.length))) : null,
      h('div', { class: 'pane-foot hint' }, ex.phSel.size ? T('{0} gewählt', n(ex.phSel.size)) : `${n(dirs.reduce((s, x) => s + x.files, 0) + (pf?.total ?? files.length))} · ${Util.fmtBytes(dirs.reduce((s, x) => s + x.bytes, 0) + (pf?.bytes ?? files.reduce((s, x) => s + x.size, 0)))}`,
        pf?.files && ex.phFilesAt ? ' · ' + T('Stand: {0}', ago(ex.phFilesAt)) : ''));

    // ----- rechts: PC / Server -----
    const pl = ex.pcList;
    const pcItems = [...(pl?.dirs || []).map(x => ({ name: pl.path ? x.name : Util.baseName(x.path) || x.path, path: x.path, dir: true, mtime: x.mtime, kind: x.kind,
      ruled: d.rules.some(r => r.on && low(r.pc) === low(x.path)) })), ...(pl?.files || []).map(x => ({ name: x.name, path: x.path, size: x.size, mtime: x.mtime }))];
    const pcOrder = pcItems.map(x => x.path);
    const s = pl?.path ? sep(pl.path) : '\\';
    const segs = pl?.path ? pl.path.split(/[\\/]/).filter(Boolean) : [];
    const pathAt = i => (pl.path.startsWith('\\\\') ? '\\\\' : pl.path.startsWith('/') ? '/' : '') + segs.slice(0, i + 1).join(s) + (i === 0 && /^[A-Za-z]:$/.test(segs[0]) ? '\\' : '');
    const right = h('div', { class: 'card pane', role: 'grid', 'aria-label': here(), 'data-side': 'pc', 'data-path': pl?.path || '' },
      h('div', { class: 'ptool' },
        Util.ibtn('i-back', T('Zurück'), async () => { if (ex.pcHist.length) { await pcGo(ex.pcHist.pop(), false); draw(); } }, 'plain'),
        Util.ibtn('i-up', T('Eine Ebene höher'), async () => { await pcGo(pl?.parent || null); draw(); }, 'plain'),
        crumbs([here(), ...segs], async i => { await pcGo(i === 0 ? null : pathAt(i - 1)); draw(); }),
        Util.ibtn('i-sync', T('Neu laden'), async () => { await pcGo(ex.pc, false); draw(); }, 'plain')),
      h('div', { class: 'frow hd', role: 'row' }, h('span', {}), h('span', {}), h('span', {}, T('Name')), h('span', { class: 'r' }, T('Größe')), h('span', {}, T('Geändert')), h('span', {})),
      h('div', { class: 'pane-list scroll' }, pcItems.map(it => fileRow('pc', it, ex.pcSel, pcOrder, async x => { await pcGo(x.path); draw(); })),
        !pcItems.length ? h('div', { class: 'hint pane-note' }, pl?.path ? T('Leer') : T('Ordner wählen')) : null),
      pl?.total > (pl?.files || []).length ? h('div', { class: 'hint pane-note' }, T('… und {0} weitere – zum Auswählen den ganzen Ordner nehmen', n(pl.total - pl.files.length))) : null,
      h('div', { class: 'pane-foot hint' }, ex.pcSel.size ? T('{0} gewählt', n(ex.pcSel.size))
        : pl?.path ? [pl.total != null ? `${n(pl.total)} · ${Util.fmtBytes(pl.bytes || 0)}` : null, pl.free != null ? T('{0} frei', Util.fmtBytes(pl.free)) : null].filter(Boolean).join(' · ') : ''));

    // ----- Mitte: Knöpfe (dasselbe wie Ziehen) -----
    const phSel = phItems.filter(x => ex.phSel.has(x.path)), pcSel = pcItems.filter(x => ex.pcSel.has(x.path));
    const canRule = phSel.length > 0 && phSel.every(x => x.dir) && !!pl?.path;
    const canUp = phSel.length > 0 && !!pl?.path && (phSel.every(x => x.dir) || !!d.caps?.list);
    const canDown = pcSel.length > 0;
    const mid = h('div', { class: 'pane-mid' },
      h('button', { class: 'primary', disabled: !canRule, title: T('Gewählte Handy-Ordner laufend in den rechten Ordner sichern'), onclick: () => doRule(phSel, pl.path) }, Util.icon('i-sync'), h('span', {}, T('Laufend sichern'))),
      h('button', { disabled: !canUp, title: T('Gewähltes vom Handy einmal in den rechten Ordner übertragen'), onclick: () => doUp(phSel, pl.path) }, h('span', {}, T('Einmal übertragen')), Util.icon('i-fwd')),
      h('button', { disabled: !canDown, title: T('Gewähltes einmal aufs Handy übertragen'), onclick: () => doDown(pcSel) }, Util.icon('i-back'), h('span', {}, T('Aufs Handy'))),
      h('div', { class: 'hint' }, T('oder ziehen')));

    // 0.4: die Dateien des Handys stehen jetzt in „Dateien“ (Handy als Speicherort, mit Sicherungs-Symbol je Ordner);
    // „Erweitert“ ist die vollständige Liste der Regeln und Übertragungen
    void left; void mid; void right;
    const toFiles = () => { App.show('files'); FileMan.go(`@ph:${dev}:${ROOT}`); };
    return h('div', { class: 'sf-adv' },
      h('div', { class: 'note plain' }, Util.icon('i-folders'), h('div', { class: 'grow' }, T('Die Ordner und Dateien des Handys siehst du in „Dateien“ – dort per Rechtsklick „Sichern: Aus · Laufend · Einmal“.')),
        h('button', { class: 'txt', onclick: toFiles }, T('Im Explorer zeigen'))),
      lower());
  }

  // unten: Übertragungen (Warteschlange) und Regeln
  function lower() {
    const jobs = d.jobs, rules = d.rules;
    const running = rules.filter(r => r.on && !r.conflict && r.progress?.pending);
    const tabs = h('div', { class: 'tabs', role: 'tablist' }, [['transfers', T('Übertragungen'), jobs.length + running.length], ['rules', T('Regeln'), rules.length + (d.photosOn ? 1 : 0)]].map(([k, l, c]) =>
      h('button', { class: tab === k ? 'on' : '', role: 'tab', 'aria-selected': String(tab === k), onclick: () => { tab = k; draw(); } }, l + (c ? ' ' + n(c) : ''))));
    let body;
    if (tab === 'transfers') {
      const rows = [
        ...running.map(r => h('div', { class: 'li' }, Util.icon('i-sync'), h('div', { class: 'grow' }, h('b', {}, r.name), ' ', h('span', { class: 'sub' }, T('laufend') + ' · ' + rel(r.phone) + ' → ' + targetText(r.pc))),
          h('span', { class: 'hint' }, T('noch {0} offen', n(r.progress.pending))))),
        ...jobs.map(j => {
          const p = j.progress || {};
          const fin = j.cancelled || ['done', 'cancelled', 'nospace', 'error'].includes(p.state);
          const pct = p.bytes ? Math.min(100, Math.round(100 * (p.done_bytes || 0) / p.bytes)) : p.files ? Math.round(100 * (p.done_files || 0) / p.files) : 0;
          const up = j.dir === 'up';
          return h('div', { class: 'li' }, Util.icon(up ? 'i-fwd' : 'i-back'),
            h('div', { class: 'grow' }, h('b', {}, j.name), ' ', h('span', { class: 'sub' }, T('einmal') + ' · ' + (up ? rel(j.src) + ' → ' + targetText(j.dst) : Util.baseName(j.src) + ' → ' + T('Handy') + ': ' + rel(j.dst))),
              !fin && p.state === 'running' ? h('div', { class: 'pbar' }, h('i', { style: `width:${pct}%` })) : null),
            h('span', { class: 'hint' + (p.state === 'error' || p.state === 'nospace' ? ' warn' : '') }, stateText(j)),
            h('button', { onclick: async () => { await Api.invoke('job_cancel', { device: dev, uid: j.uid, forget: fin }).catch(e => Ask.alert(T(String(e)))); reload(); } }, fin ? T('Aus der Liste') : T('Abbrechen')));
        })];
      const finished = jobs.filter(j => j.cancelled || ['done', 'cancelled', 'nospace', 'error'].includes(j.progress?.state));
      body = rows.length ? h('div', {}, h('div', { class: 'list' }, rows),
        finished.length > 1 ? h('div', { class: 'row' }, h('button', { class: 'txt', onclick: async () => {
          for (const j of finished) await Api.invoke('job_cancel', { device: dev, uid: j.uid, forget: true }).catch(() => {});
          reload();
        } }, T('Erledigte aus der Liste nehmen'))) : null) : h('p', { class: 'hint' }, T('Keine Übertragung offen.'));
    } else {
      const rows = [
        ...rules.map(r => h('div', { class: 'li' + (r.on ? '' : ' off') },
          h('input', { type: 'checkbox', checked: r.on, 'aria-label': T('Laufend sichern: {0}', r.name), onchange: e => saveRule({ uid: r.uid, phone: r.phone, pc: r.pc, name: r.name, on: e.target.checked }) }),
          h('div', { class: 'grow' }, h('b', {}, r.name), h('div', { class: 'sub' }, rel(r.phone) + ' → ' + r.pc),
            r.conflict ? h('div', { class: 'hint warn' }, T('wird schon über „{0}“ gesichert', r.conflict)) : !r.on && d.photosOn ? h('div', { class: 'hint' }, T('aus – auch nicht über „Alle übrigen Foto-Ordner“')) : null),
          h('button', { class: 'txt', onclick: () => { App.show('files'); FileMan.go(`@ph:${dev}:${r.phone}`); } }, T('Im Explorer zeigen')),
          h('button', { class: 'txt', onclick: () => ruleTarget(r) }, T('Ziel ändern …')),
          Util.ibtn('i-close', T('Regel entfernen'), () => removeRule(r), 'plain'))),
        h('div', { class: 'li' + (d.photosOn ? '' : ' off') },
          h('input', { type: 'checkbox', checked: !!d.photosOn, 'aria-label': T('Alle übrigen Foto-Ordner'), onchange: async e => { await Api.invoke('photos_set', { device: dev, on: e.target.checked }).catch(er => Ask.alert(T(String(er)))); reload(); } }),
          h('div', { class: 'grow' }, h('b', {}, T('Alle übrigen Foto-Ordner')), h('div', { class: 'sub' }, T('frühere Fotosicherung: Foto-Ordner ohne eigene Regel') + (d.target ? ' → ' + d.target : ''))))];
      body = h('div', { class: 'list' }, rows);
    }
    return h('div', { class: 'sf-lower' }, tabs, body);
  }

  // ----- Aktionen (Knöpfe und Ziehen) -----
  async function doRule(items, pcDir) {
    for (const it of items) {
      const hint = await Api.invoke('rule_hint', { device: dev, phone: it.full }).catch(() => null);
      if (hint) { await Ask.alert(T('„{0}“: Laufend sichern geht nicht: {1}', it.name, T(hint))); continue; }
      try { await Api.invoke('rule_save', { device: dev, uid: null, phone: it.full, pc: join(pcDir, it.name), name: it.name, on: true }); } catch (e) { Ask.alert(T(String(e))); }
    }
    ex.phSel = new Set();
    reload();
  }
  async function doUp(items, pcDir) {
    const dirs = items.filter(x => x.dir), files = items.filter(x => !x.dir);
    for (const it of dirs) await copy('up', it.full, join(pcDir, it.name), it.name, true);
    if (files.length) await copyFiles('up', files.map(f => f.full), pcDir);
    Files.toast(started());
    ex.phSel = new Set();
    reload();
  }
  async function doDown(items) {
    const all = !!d.caps?.allFiles;
    const base = all ? ROOT + (ex.ph ? '/' + ex.ph : '') : DL;
    const ok = await Ask.confirm(h('div', {}, h('b', {}, items.length === 1 ? T('„{0}“ einmal aufs Handy übertragen nach {1}?', items[0].name, rel(base) || T('Interner Speicher')) : T('{0} Einträge einmal aufs Handy übertragen nach {1}?', items.length, rel(base) || T('Interner Speicher'))),
      all ? null : h('p', { class: 'hint' }, T('Ohne „Zugriff auf alle Dateien“ am Handy kommt die Kopie nach Download/Unforget.')),
      h('p', { class: 'hint' }, d?.live ? T('Startet gleich.') : T('Startet, sobald Unforget am Handy offen ist.'))), { ok: T('Übertragen') });
    if (!ok) return;
    const dirs = items.filter(x => x.dir), files = items.filter(x => !x.dir);
    for (const it of dirs) await copy('down', it.path, base + '/' + it.name, it.name, true);
    if (files.length) await copyFiles('down', files.map(f => f.path), base);
    ex.pcSel = new Set();
    reload();
  }
  // einzelne Dateien: eine Übertragung mit Dateiliste (ab Handy 0.3, sonst gibt es links keine Dateien)
  async function copyFiles(dir, paths, dst) {
    try { await Api.invoke('job_add_files', { device: dev, dir, files: paths, dst }); } catch (e) { Ask.alert(T(String(e))); }
  }
  // Einmal übertragen; ab 2 GB mit Rückfrage (Größe, Dauer, freier Platz am Ziel)
  async function copy(dir, src, dst, name, quiet = false) {
    let est = null;
    try { est = await Api.invoke('job_estimate', { device: dev, dir, src, dst }); } catch { /* ohne Schätzung */ }
    if (est && est.free != null && est.bytes > est.free) return Ask.alert(T('Am Ziel ist zu wenig Platz: {0} nötig, {1} frei.', Util.fmtBytes(est.bytes), Util.fmtBytes(est.free)));
    if (est && est.bytes >= 2 * 1024 ** 3) {
      const ok = await Ask.confirm(h('div', {}, h('b', {}, T('{0} Dateien, {1} übertragen?', n(est.files), Util.fmtBytes(est.bytes))),
        h('p', { class: 'hint' }, T('Dauer etwa {0} im WLAN.', dur(est.secs))),
        est.free != null ? h('p', { class: 'hint' }, T('Frei am Ziel: {0}', Util.fmtBytes(est.free))) : null), { ok: T('Übertragen') });
      if (!ok) return;
    }
    try { await Api.invoke('job_add', { device: dev, dir, src, dst, name }); } catch (e) { return Ask.alert(T(String(e))); }
    if (quiet) return;
    Files.toast(started());
    await reload();
  }

  // ----- Ziehen (Maus und Finger) von einer Seite auf die andere -----
  let dragging = null;
  function drag(el, side, it) {
    el.addEventListener('pointerdown', e => {
      if (e.button > 0 || e.target.closest('button, input')) return;
      const start = { x: e.clientX, y: e.clientY };
      let ghost = null;
      const selSet = side === 'phone' ? ex.phSel : ex.pcSel;
      const move = ev => {
        if (!ghost && Math.hypot(ev.clientX - start.x, ev.clientY - start.y) < 8) return;
        if (!ghost) {
          if (!selSet.has(it.path)) { selSet.clear(); selSet.add(it.path); }
          dragging = { side };
          ghost = h('div', { class: 'sf-ghost' }, Util.icon(side === 'phone' ? 'i-phone' : hereIcon()), selSet.size > 1 ? T('{0} Einträge', selSet.size) : it.name);
          document.body.append(ghost);
          el.setPointerCapture?.(ev.pointerId);
        }
        ev.preventDefault();
        ghost.style.left = ev.clientX + 12 + 'px';
        ghost.style.top = ev.clientY + 8 + 'px';
        document.querySelectorAll('.pane.drop').forEach(x => x.classList.remove('drop'));
        dropPane(ev)?.classList.add('drop');
      };
      const up = ev => {
        el.removeEventListener('pointermove', move);
        el.removeEventListener('pointerup', up);
        el.removeEventListener('pointercancel', up);
        if (!ghost) return;
        ghost.remove();
        document.querySelectorAll('.pane.drop').forEach(x => x.classList.remove('drop'));
        const t = ev.type === 'pointerup' ? dropPane(ev) : null;
        dragging = null;
        if (t) dropped(side);
        else draw();
      };
      el.addEventListener('pointermove', move);
      el.addEventListener('pointerup', up);
      el.addEventListener('pointercancel', up);
    });
  }
  function dropPane(ev) {
    const panes = [...document.querySelectorAll('#v-phones .pane')];
    const t = document.elementFromPoint(ev.clientX, ev.clientY)?.closest('.pane');
    if (!t || !dragging) return null;
    return (panes.indexOf(t) === 0) === (dragging.side === 'phone') ? null : t;
  }
  async function dropped(side) {
    const pl = ex.pcList;
    if (side === 'phone') {
      if (!pl?.path) return Ask.alert(T('Rechts zuerst einen Ordner öffnen.'));
      const dirs = phDirs(ex.ph).map(x => ({ ...x, dir: true, full: ROOT + '/' + x.path }));
      const files = (ex.phFiles?.files || []).map(f => ({ name: f.name, path: (ex.ph ? ex.ph + '/' : '') + f.name, full: ROOT + '/' + (ex.ph ? ex.ph + '/' : '') + f.name }));
      const items = [...dirs, ...files].filter(x => ex.phSel.has(x.path));
      if (!items.length) return;
      const onlyDirs = items.every(x => x.dir);
      const a = await Ask.confirm(h('div', {}, h('b', {}, items.length === 1 ? T('„{0}“ vom Handy nach {1}', items[0].name, Util.baseName(pl.path)) : T('{0} Einträge vom Handy nach {1}', items.length, Util.baseName(pl.path))),
        h('p', { class: 'hint' }, T('Laufend sichern: Neues kommt bei jedem Abgleich, am Handy Gelöschtes bleibt hier. Einmal übertragen: jetzt einmal, danach nichts mehr.'))),
      { ok: T('Einmal übertragen'), extra: onlyDirs ? [{ label: T('Laufend sichern'), value: 'rule' }] : [] });
      if (!a) return draw();
      return a === 'rule' ? doRule(items, pl.path) : doUp(items, pl.path);
    }
    const items = [...(pl?.dirs || []).map(x => ({ name: x.name || Util.baseName(x.path), path: x.path, dir: true })), ...(pl?.files || []).map(x => ({ name: x.name, path: x.path }))].filter(x => ex.pcSel.has(x.path));
    if (items.length) doDown(items);
  }

  // ---------- Assistent „Handy verbinden“ ----------
  let wiz = null;
  async function connect() {
    if (wiz) return;
    const tg = await Api.invoke('sync_default_target').catch(() => ({ current: App.settings.syncTarget || null, suggest: '' }));
    // 1.2.5: ein Ziel im Datenordner gilt nicht (dort wird nicht gesichert); der Vorschlag wird erst nach Rückfrage übernommen
    let targetDir = (tg.inData ? '' : tg.current) || tg.suggest;
    let picked = false;
    let whose = 'mine';
    const known = new Set(phones().map(p => p.device));
    const body = h('div', { class: 'wiz' });
    let timer = 0, closed = false;
    const close = async (stop = true) => { closed = true; clearTimeout(timer); back.remove(); wiz = null; if (stop) await Api.invoke('sync_invite_stop').catch(() => {}); };
    const invite = async () => {
      try { await Api.invoke('sync_invite', { owner: whose }); } catch (e) { body.replaceChildren(h('b', {}, T('Handy verbinden')), h('p', { class: 'warn' }, T(String(e))), h('div', { class: 'ask-btns' }, h('button', { onclick: () => close() }, T('Schließen')))); return false; }
      return true;
    };
    const tick = async () => {
      if (closed) return;
      const s = await Api.invoke('sync_state').catch(() => null);
      const fresh = s?.peers.find(p => p.role === 'phone' && !known.has(p.device));
      if (fresh) {
        // verbunden: selbst gewählten Sicherungsordner übernehmen; ein bloßer Vorschlag wird auf der Handy-Seite bestätigt
        // (1.2.5: nie still – am Server landete so alles im Datenordner auf der Systemplatte)
        if (!tg.own && App.role !== 'member' && picked && targetDir) await SettingsView.set('syncTarget', targetDir);
        await close(false);
        Files.toast(T('Verbunden mit {0}.', fresh.name));
        return page(fresh.device);
      }
      if (s?.invite) drawQr(s.invite); else if (s && !s.invite) { if (!await invite()) return; }
      timer = setTimeout(tick, 2000);
    };
    const drawQr = inv => body.replaceChildren(
      h('div', { class: 'wiz-steps', 'aria-hidden': 'true' }, h('i', { class: 'on' }), h('i', { class: 'on' }), h('i', {})),
      h('b', {}, T('Handy verbinden')),
      h('div', { class: 'wiz-row' },
        h('div', { class: 'sync-qr', html: inv.svg, role: 'img', 'aria-label': T('QR-Code zum Verbinden') }),
        h('div', { class: 'wiz-text' },
          h('p', {}, h('b', {}, '1. '), T('Unforget am Handy öffnen.')),
          h('p', {}, h('b', {}, '2. '), T('Dort „Sichern“ → „Mit PC verbinden“ antippen und diesen Code scannen.')),
          // 1.2.7: ohne eigene Freigabe nur der Hinweis, nicht „Die Fotos kommen nach Du hast …“
          h('div', { class: 'card wiz-target' }, !targetDir && (tg.own || App.role === 'member') ? null : h('div', { class: 'hint' }, whose === 'mine' ? T('Die Fotos kommen nach') : T('Die Fotos dieses Geräts kommen getrennt nach')),
            h('b', {}, targetDir ? Util.baseName(targetDir) : tg.own || App.role === 'member' ? T('Du hast noch keine eigene Freigabe – bitte den Verwalter fragen.') : T('noch keiner gewählt')), ' ',
            (App.settings.syncTarget && !tg.inData) || tg.own || App.role === 'member' ? null : h('button', { class: 'link', onclick: async () => { const x = await Api.pickFolder(targetDir); if (x) { targetDir = x; picked = true; drawQr(inv); } } }, T('Ändern …')),
            targetDir ? h('div', { class: 'hint path' }, targetDir) : null,
            tg.inData && !picked ? h('div', { class: 'hint warn' }, T('Der bisherige Sicherungsordner liegt im Datenordner von Unforget – dort wird nicht gesichert.')) : null,
            !targetDir && tg.noShare && App.role !== 'member' ? h('div', { class: 'hint' }, T('Keine Freigabe zum Sichern gefunden – unter „Freigaben“ eine anlegen oder einen Ordner wählen.')) : null,
            targetDir && !picked && !App.settings.syncTarget ? h('div', { class: 'hint' }, T('Vorschlag – nach dem Verbinden fragt Unforget, ob es hierhin sichern soll.')) : null),
          h('p', { class: 'hint' }, T('Gültig noch {0} Minuten.', inv.minutes), ' ', Api.server ? '' : T('Fragt Windows nach dem Netzwerk: „Zulassen“.'), ' ',
            Util.info(T('Adresse: {0}\n\nOhne Kamera: am Handy „Code einfügen“ wählen und diesen Text eingeben:\n{1}\n\nJeder Windows-Benutzer hat in Unforget eine eigene Bibliothek mit eigenen Handys und Namen.', inv.hosts.join(', '), inv.text))),
          // ohne Kamera/Scanner: der Code als Text (am Handy „Code einfügen …“)
          h('p', {}, h('button', { class: 'link', onclick: async () => { try { await navigator.clipboard.writeText(inv.text); Files.toast(T('Code kopiert – am Handy unter „Code einfügen …“ einsetzen.')); } catch { Ask.alert(h('div', {}, h('b', {}, T('Code zum Verbinden')), h('textarea', { class: 'wiz-code', readonly: true, rows: 5 }, inv.text)), { kind: 'wide' }); } } }, T('Scannen geht nicht? Code kopieren')),
            tg.own ? null : h('br'), tg.own ? null : h('button', { class: 'link', onclick: async () => { whose = whose === 'mine' ? 'other' : 'mine'; await invite(); } }, whose === 'mine' ? T('Das Handy gehört jemand anderem') : T('Es ist doch mein eigenes Handy'))))),
      h('div', { class: 'ask-btns' }, h('button', { onclick: () => close() }, T('Abbrechen'))));
    const back = h('div', { class: 'ask-back', onmousedown: e => { if (e.target === back) close(); } }, h('div', { class: 'ask wide wiz-dlg' }, body));
    back.addEventListener('keydown', e => { if (e.key === 'Escape') { e.stopPropagation(); close(); } });
    wiz = back;
    body.append(h('b', {}, T('Handy verbinden')), h('p', { class: 'hint' }, T('Einen Moment …')));
    document.body.append(back);
    Ask.modal(back);
    if (await invite()) tick();
  }

  // ---------- Zeichnen ----------
  function draw() {
    const s = sec();
    if (!s || App.view !== 'phones') return;
    const p = peer();
    const kids = [head()];
    const body = h('div', { class: 'scroll ph-body' });
    if (st?.error) body.append(h('div', { class: 'note warn' }, Util.icon('i-warn'), h('div', { class: 'grow' }, I18n.msg(st.error))));
    body.append(...lostCards());
    if (!p) {
      body.append(Util.blank('i-phone', T('Noch kein Handy verbunden'),
        T('Neue Handyfotos kommen von selbst hierher – im eigenen WLAN, verschlüsselt, ohne Internet.'),
        h('button', { class: 'primary', onclick: connect }, T('Handy verbinden …'))));
    } else {
      body.append(statusCard());
      // Versionsabgleich (M08): Handy älter oder neuer als diese App
      body.append(Util.versionBox(s.querySelector('.ver-notes'), p.device, x => x.device === p.device));
      if (p.owner !== 'mine') {
        body.append(h('div', { class: 'note plain' }, Util.icon('i-user'), h('div', { class: 'grow' }, T('Dieses Handy gehört jemand anderem: Seine Fotos werden hier gesichert und stehen unter Alben als eigenes Album. Was gesichert wird, stellt der Besitzer am Handy ein.'))));
      } else if (!d) {
        body.append(h('p', { class: 'hint loading' }, T('Lade …')));
      } else {
        // 1.2.5: ohne bestätigtes Ziel (oder Ziel im Datenordner) zuerst „Wohin sichern?“ – nie still ein Vorschlag
        const noTarget = !d.target || d.targetInData;
        if (noTarget) body.append(whereCard(d));
        if (d.pending) body.append(h('div', { class: 'note' }, Util.icon('i-info'),
          h('div', { class: 'grow' }, h('b', {}, T('Was soll gesichert werden?')), ' ', T('Übertragen wird nur, was du unten wählst. Das Handy sendet erst, wenn du übernimmst.')),
          h('button', { class: 'primary', disabled: noTarget, title: noTarget ? T('Erst festlegen, wohin gesichert wird') : null, onclick: async () => { await Api.invoke('folders_setup_done', { device: dev }).catch(e => Ask.alert(T(String(e)))); reload(); } }, T('Übernehmen'))));
        else if (d.treeAt && d.caps == null) body.append(h('div', { class: 'note warn' }, Util.icon('i-warn'), h('div', { class: 'grow' }, T('Unforget am Handy aktualisieren, dann erscheinen hier seine Ordner. Fotos gehen bis dahin wie bisher.'))));
        // ohne „Zugriff auf alle Dateien“ sichert das Handy nur Fotos und Videos – deutlich sagen, nicht still nur einen Teil
        else if (d.treeAt && !d.caps?.allFiles) body.append(h('div', { class: 'note warn' }, Util.icon('i-warn'),
          h('div', { class: 'grow' }, h('b', {}, T('Nur Fotos und Videos sichtbar – Zugriff auf alle Dateien erlauben')),
            h('div', { class: 'sub' }, T('Ohne diese Freigabe am Handy sieht Unforget dort nur Fotos und Videos: Andere Dateien in den gewählten Ordnern (PDF, ZIP, Dokumente …) werden nicht gesichert, und weitere Ordner fehlen in der Liste.'))),
          h('button', { class: 'txt', title: T('Am Handy erscheint die Frage mit dem Knopf zur Einstellung'), onclick: async () => {
            const on = await Api.invoke('phone_ask_access', { device: dev }).catch(() => false);
            Files.toast(on ? T('Am Handy erscheint jetzt die Frage – dort „Einstellung öffnen“ tippen und Unforget erlauben.') : T('Sobald Unforget am Handy offen ist, erscheint dort die Frage.'));
          } }, T('Am Handy öffnen'))));
        body.append(mode === 'advanced' ? advanced() : simple());
      }
    }
    kids.push(body);
    const sc = s.querySelector('.ph-body')?.scrollTop || 0;
    // Scrollstellen der Listen (Erweitert: Handy- und PC-Seite, Übertragungen) behalten
    const lists = [...s.querySelectorAll('.pane-list, .sf-adv .list')].map(x => x.scrollTop);
    s.replaceChildren(...kids);
    body.scrollTop = sc;
    s.querySelectorAll('.pane-list, .sf-adv .list').forEach((x, i) => { if (lists[i]) x.scrollTop = lists[i]; });
  }

  Api.listen('sync-folders', () => { if (App.view === 'phones' && !App.mobile) refresh(); });
  // Stand der Übertragung: nur die Statuskarte nachführen (gebündelt), nicht die ganze Seite
  Api.listen('sync-transfer', Util.throttle(() => { if (App.view === 'phones') drawStatus(); }, 2000, 300));
  Api.listen('phone-list', () => { if (App.view === 'phones' && mode === 'advanced' && d?.caps?.list && !ex.phFiles) phLoadFiles(); });
  // neues Handy gekoppelt (ohne Assistent, z. B. per Code): Ansicht zeigen, „Was soll gesichert werden?“
  const asked = new Set();
  Api.listen('sync-changed', async () => {
    if (App.mobile && !Api.server) return;
    const pend = await Api.invoke('folders_pending').catch(() => []);
    const fresh = pend.find(x => !asked.has(x));
    if (!fresh) { if (App.view === 'phones') reload(); return; }
    asked.add(fresh);
    if (wiz) return;  // der Assistent zeigt das Handy selbst
    App.show('phones');
    page(fresh);
  });
  return { page, connect, open: p => { App.show('phones'); page(p?.device); } };
})();
