// Handy: Reiter „Sichern“ (docs/konzept-bedienung.md) – die eine Stelle für alles zum Sichern am Handy.
// Nicht verbunden: „Mit PC verbinden“ (QR-Code scannen oder Code einfügen).
// Verbunden: Karte „Verbunden mit …“ mit dem Fortschritt beider Seiten, „Was wird gesichert“ (dieselben Zeilen und
// Wahlen wie „Einfach“ am PC: Aus · Laufend sichern · Einmal übertragen), „Wann“ (nur beim Laden, pausieren).
// Früher: Einstellungen → Abgleich mit dem PC mit drei gemischten Listen.
const Backup = (() => {
  const { h } = Util;
  const n = x => (x || 0).toLocaleString(Util.locale());
  const rel = p => (p || '').replace(/^\/storage\/emulated\/0\/?/, '');
  const low = s => String(s || '').toLowerCase();
  const when = ms => ms ? Util.fmtDateTime(new Date(ms)).slice(0, -3) : T('noch nie');
  let st = null, d = null, access = true, bg = null;

  const sec = () => document.getElementById('v-backup');
  // der PC/Server, mit dem das Handy gerade abgleicht – nach einem Wechsel stehen ältere (auch getrennte) noch in der
  // Liste; früher kam der erste davon (falscher Name, falscher Versionshinweis)
  const pcPeer = () => st?.peers?.find(p => p.role === 'pc' && p.device === st.pc)
    || st?.peers?.find(p => p.role === 'pc' && p.paired) || st?.peers?.find(p => p.role === 'pc');

  // Sofort zeichnen (letzter Stand bzw. Gerüst), dann in Stufen nachladen: die Ordnerliste (folders_view) liest beim
  // ersten Mal den ganzen Speicher und dauert – bis dahin bleibt die Seite nicht leer (0.4 Schluss A3)
  let seq = 0, loading = false;
  async function render() {
    if (App.view !== 'backup') return;
    const my = ++seq;
    loading = true;
    draw();
    const s1 = await Api.invoke('sync_state').catch(e => ({ peers: [], error: String(e) }));
    if (my !== seq) return;
    st = s1;
    draw();
    let d1 = null;
    if (pcPeer()) { try { d1 = await Api.invoke('folders_view', { device: null }); } catch (e) { Api.log('sichern', String(e)); } }
    const a1 = await Api.invoke('files_access').catch(() => true);
    const b1 = await Api.invoke('bg_state').catch(() => null);
    if (my !== seq) return;
    d = d1; access = a1; bg = b1; loading = false;
    draw();
  }

  // ---------- verbinden ----------
  // Code von Hand (ohne Kamera)
  const typed = async () => (await Ask.prompt(T('Code einfügen'), '', { ok: T('Verbinden'), hint: T('Den Code zeigt der PC unter „Handys“ → „Handy verbinden“ → „Code kopieren“.') })) || '';
  // QR-Code mit der Kamera (qrscan.js); geht die Kamera nicht, führt der Scanner zu „Code einfügen …“
  const scanned = async () => { const r = await QrScan.scan(); return r === QrScan.TIPPEN ? typed() : r; };

  async function join(get) {
    let code;
    try { code = await get(); } catch (e) { Ask.alert(T(String(e))); return; }
    if (!code) return;
    try {
      const name = await Api.invoke('sync_join', { code });
      Files.toast(T('Verbunden mit {0}.', name));
      await render();
      // gleich fragen, was gesichert werden soll (wer zuerst antwortet – Handy oder PC –, gilt)
      await firstChoice(name);
      Api.invoke('sync_now').finally(() => render());
    } catch (e) { Ask.alert(T(String(e))); }
    render();
  }

  // Erststart: „Was soll gesichert werden?“ – Kamera ist an, alles andere aus; übertragen wird nur, was hier gewählt ist
  async function firstChoice(pcName) {
    if (!d?.suggestions?.length) return;
    // erneut verbunden: die schon gewählten Ordner sind an (Regeln bleiben beim Trennen); ganz neu: nur die Kamera
    const parts = s => s.phones || [s];
    const had = s => parts(s).every(p => { const r = ruleFor(p.phone); return r && r.on && !r.conflict; });
    const any = (d.rules || []).some(r => r.on);
    const rows = d.suggestions.map((s, i) => ({ s, was: had(s), on: any ? had(s) : i === 0 && /kamera|camera/i.test(s.name) }));
    const body = h('div', { class: 'bk-first' },
      h('b', {}, T('Was soll gesichert werden?')),
      h('p', { class: 'hint' }, T('Verbunden mit {0}. Übertragen wird nur, was du hier wählst.', pcName)),
      h('div', { class: 'list' }, rows.map(x => {
        const sz = sizeOf(x.s.phones || [x.s]);
        return h('label', { class: 'li' }, h('div', { class: 'grow' }, h('b', {}, T(x.s.name)), h('div', { class: 'sub' }, sz.files ? `${T('{0} Dateien', n(sz.files))} · ${Util.fmtBytes(sz.bytes)}` : rel(x.s.phone))),
          h('input', { type: 'checkbox', checked: x.on, 'aria-label': T(x.s.name), onchange: e => { x.on = e.target.checked; } }));
      })),
      h('p', { class: 'hint' }, T('Mehr Ordner und „Einmal übertragen“ gibt es danach hier im Reiter „Sichern“.')));
    const ok = await Ask.confirm(body, { ok: T('Sichern starten'), cancel: T('Später entscheiden') });
    if (!ok) return;
    for (const x of rows) {
      if (x.on === x.was) continue;
      for (const p of parts(x.s)) {
        const r = ruleFor(p.phone);
        // an: neue Regel (oder vorhandene wieder ein); aus: vorhandene Regel ausschalten
        if (x.on) await Api.invoke('rule_save', { device: null, uid: r?.uid || null, phone: p.phone, pc: r?.pc || null, name: r?.name || p.name || x.s.name, on: true }).catch(e => Api.log('sichern', String(e)));
        else if (r?.on) await Api.invoke('rule_save', { device: null, uid: r.uid, phone: r.phone, pc: r.pc, name: r.name, on: false }).catch(e => Api.log('sichern', String(e)));
      }
    }
    // dem PC sagen: die Frage ist beantwortet (er wartet sonst auf „Übernehmen“)
    await SettingsView.set('syncSetupDone', true);
  }

  // ---------- Zeilen „Was wird gesichert“ ----------
  function sizeOf(parts) {
    let files = 0, bytes = 0;
    for (const p of parts) {
      const q = low(rel(p.phone));
      for (const x of d.tree) { const t = low(x.path); if (t === q || t.startsWith(q + '/')) { files += x.files; bytes += x.bytes; } }
    }
    return { files, bytes };
  }
  const ruleFor = phone => d.rules.find(r => low(r.phone) === low(phone));
  const upJob = phone => d.jobs.filter(j => j.dir === 'up' && low(j.src) === low(phone)).sort((a, b) => b.created - a.created)[0];
  const jobOpen = j => j && !j.cancelled && !['done', 'cancelled', 'error', 'nospace'].includes(j.progress?.state);

  function row(name, parts, isNew) {
    const xs = parts.map(p => ({ ...p, r: ruleFor(p.phone), j: upJob(p.phone) }));
    const on = x => x.r && x.r.on && !x.r.conflict;
    const sel = (d.caps?.syncFolders || []).map(low);
    const viaAll = phone => {
      const p = low(rel(phone));
      const photo = /^(dcim|pictures)(\/|$)/.test(p) || /^android\/media\/com\.whatsapp\/whatsapp\/media(\/|$)/.test(p) || /^whatsapp\/media(\/|$)/.test(p);
      const ph = low(phone);
      return d.photosOn && photo && (!sel.length || sel.some(f => ph.startsWith(f) || f.startsWith(ph + '/')));
    };
    const auto = !xs.some(x => x.r) && xs.some(x => viaAll(x.phone));
    const mode = xs.every(on) ? 'rule' : xs.some(x => jobOpen(x.j)) ? 'once' : auto ? 'rule' : 'off';
    const set = async m => {
      try {
        for (const x of xs) {
          if (m === 'rule') {
            if (!on(x)) await Api.invoke('rule_save', { device: null, uid: x.r?.uid || null, phone: x.phone, pc: x.r?.pc || null, name: x.r?.name || x.name, on: true });
            continue;
          }
          // aus: Regel ausschalten bzw. als Ausnahme anlegen (nimmt den Ordner auch aus der früheren Fotosicherung)
          if (x.r?.on) await Api.invoke('rule_save', { device: null, uid: x.r.uid, phone: x.r.phone, pc: x.r.pc, name: x.r.name, on: false });
          if (!x.r) await Api.invoke('rule_save', { device: null, uid: null, phone: x.phone, pc: null, name: x.name, on: false });
          if (jobOpen(x.j)) await Api.invoke('job_cancel', { device: null, uid: x.j.uid }).catch(() => {});
          // einmal: Ziel „~/Name“ löst der PC auf (sein Sicherungsordner / dieses Handy / Name)
          if (m === 'once') await Api.invoke('job_add', { device: null, dir: 'up', src: x.phone, dst: '~/' + (x.r?.name || x.name), name: x.r?.name || x.name });
        }
      } catch (e) { Ask.alert(T(String(e))); }
      // hier gewählt = „Was soll gesichert werden?“ ist beantwortet (der PC wartet sonst weiter auf „Übernehmen“)
      if (m !== 'off' && !App.settings.syncSetupDone) await SettingsView.set('syncSetupDone', true).catch(() => {});
      Api.invoke('sync_now').catch(() => {});
      render();
    };
    const sz = sizeOf(xs);
    const pending = xs.reduce((s, x) => s + (x.r?.progress?.pending || 0), 0);
    // 1.2.7: was die Regel wirklich lesen kann (ohne „Alle Dateien“ evtl. weniger, als hier gezählt) – dann nicht „gesichert“
    const seen = mode === 'rule' && !auto && xs.every(x => x.r?.progress?.files != null) ? xs.reduce((s, x) => s + x.r.progress.files, 0) : null;
    const unread = seen != null && sz.files > seen ? sz.files - seen : 0;
    // vom PC abgelehnt (z. B. dort kein Sicherungsordner gewählt, oder älterer PC): sagen, statt still nichts zu tun
    // 1.2.7 H-1: bei „Laufend“ zählt nur der Fehler der Regel, nicht der eines alten Einmal-Auftrags
    const failed = xs.map(x => (!on(x) && x.j?.progress?.state === 'error' && x.j.progress.error) || (on(x) && x.r.progress?.error) || null).find(Boolean);
    const x0 = xs[0];
    const state = mode === 'once' ? T('wird einmal übertragen')
      : mode === 'rule' && pending ? T('noch {0} offen', n(pending))
        : unread ? T('{0} nicht lesbar', n(unread))
          : failed ? ''
            : mode === 'rule' && auto ? T('frühere Fotosicherung')
              : mode === 'rule' && xs.some(x => x.r?.progress) ? T('gesichert')
                : x0.j && x0.j.progress?.state === 'done' ? T('übertragen am {0}', Util.fmtDate(new Date(x0.j.progress.at))) : '';
    const label = { off: T('Aus'), rule: T('Laufend'), once: T('Einmal') }[mode];
    const chip = h('button', { class: 'chip bk-sel' + (mode === 'off' ? '' : ' on'), disabled: d.pcState === 'old', 'aria-haspopup': 'menu', 'aria-label': T('Sichern: {0}', name) + ' – ' + label, onclick: () => Util.menu(chip, [
      { ic: mode === 'off' ? 'i-check' : null, label: T('Aus') , fn: () => set('off') },
      { ic: mode === 'rule' ? 'i-check' : null, label: T('Laufend sichern'), sub: T('Neues kommt von selbst'), fn: () => set('rule') },
      { ic: mode === 'once' ? 'i-check' : null, label: T('Einmal übertragen'), sub: T('jetzt einmal, danach nichts mehr'), fn: () => set('once') },
    ]) }, label, Util.icon('i-down'));
    const warn = xs.map(x => x.r?.conflict ? T('wird schon über „{0}“ gesichert', x.r.conflict) : null).find(Boolean)
      || (failed ? T('Nicht übertragen: {0}', T(failed)) : null)
      || (unread ? T('{0} Dateien hier kann Unforget nicht lesen – dafür „Zugriff auf alle Dateien“ erlauben.', n(unread)) : null);
    return h('div', { class: 'li' }, h('div', { class: 'grow' }, h('b', {}, name), isNew ? h('span', { class: 'tag new' }, T('neu')) : null,
      h('div', { class: 'sub' }, [sz.files ? T('{0} Dateien', n(sz.files)) : rel(x0.phone), state].filter(Boolean).join(' · ')),
      warn ? h('div', { class: 'hint warn' }, warn) : null), chip);
  }

  function rowsBox() {
    const covered = phone => d.suggestions.some(s => (s.phones || [s]).some(p => low(p.phone) === low(phone)));
    const rows = d.suggestions.map(s => row(T(s.name), (s.phones || [s]).map(p => ({ phone: p.phone, name: p.name || s.name }))));
    const fresh = (d.newDirs || []).filter(x => !covered(x.path)).map(x => row(T(x.name), [{ phone: x.path, name: x.name }], true));
    // eigene Regeln ohne Zeile darüber (z. B. am PC unter „Erweitert“ angelegt)
    const others = d.rules.filter(r => !covered(r.phone) && !(d.newDirs || []).some(x => low(x.path) === low(r.phone))).map(r => row(r.name, [{ phone: r.phone, name: r.name }]));
    const add = h('button', { class: 'li', onclick: async () => {
      const dir = await Api.pickFolder();
      if (!dir) return;
      try { await Api.invoke('rule_save', { device: null, uid: null, phone: dir, pc: null, name: Util.baseName(dir), on: true }); } catch (e) { return Ask.alert(T(String(e))); }
      if (!App.settings.syncSetupDone) await SettingsView.set('syncSetupDone', true).catch(() => {});
      Api.invoke('sync_now').catch(() => {});
      render();
    } }, Util.icon('i-plus'), h('span', { class: 'grow' }, T('Weiteren Ordner sichern …')));
    return h('div', { class: 'list' }, ...rows, ...fresh, ...others, add);
  }

  // gleiche Bedingung wie die Fehlerzeile in row(): Auftrag mit Fehler oder eingeschaltete Regel mit Fehler
  const ruleOn = src => (d?.rules || []).some(r => r.on && !r.conflict && low(r.phone) === low(src));
  const failedAny = () => (d?.jobs || []).some(j => j.progress?.state === 'error' && j.progress.error && !(j.dir === 'up' && ruleOn(j.src)))
    || (d?.rules || []).some(r => r.on && !r.conflict && r.progress?.error);
  // 1.2.7 H-1: offene Dateien laufender Regeln – dann nicht „alles gesichert“
  const pendingAll = () => (d?.rules || []).filter(r => r.on && !r.conflict).reduce((s, r) => s + (r.progress?.pending || 0), 0);
  // 1.2.7: Dateien, die eine laufende Regel nicht lesen kann (gleiche Rechnung wie „nicht lesbar“ in row())
  const unreadAll = () => !d?.tree ? 0 : (d?.rules || []).filter(r => r.on && !r.conflict && r.progress?.files != null)
    .reduce((s, r) => s + Math.max(0, sizeOf([{ phone: r.phone }]).files - r.progress.files), 0);

  // ---------- Karte: Verbindung und Fortschritt ----------
  function card() {
    const pc = pcPeer();
    const tx = Transfer.mine();
    const last = st.last, r = last?.report;
    let line, sub = null, cls = '';
    if (tx && !tx.ok) { line = tx.text; cls = tx.warn ? 'warn' : ''; sub = tx.busy ? T('Unforget offen lassen, bis die Übertragung fertig ist.') : null; }
    else if (st.busy) line = T('Gleicht ab …');
    else if (last && !last.ok) { cls = 'warn'; line = /^PC nicht erreichbar/.test(last.error) ? T('PC nicht erreicht – ist das Handy im selben WLAN und der PC an?') : T('Nicht erreicht: {0}', T(last.error)); sub = T('Es wird jede Minute neu versucht.'); }
    // nichts gewählt (keine Regel an, keine frühere Fotosicherung, nichts unterwegs): nicht „Fertig“ behaupten
    else if (r?.folders === 'setup' && !App.settings.syncSetupDone && !(d?.rules || []).some(x => x.on) && !(d?.jobs || []).some(jobOpen)) { line = T('Noch nichts ausgewählt'); sub = T('Wähle unten, was gesichert wird.'); }
    // 1.2.7 H-1: steht unten bei einem Ordner „Nicht übertragen …“, nicht „alles gesichert“ behaupten
    else if (tx?.ok && failedAny()) { line = T('Fertig – nicht alles übertragen'); cls = 'warn'; sub = T('Siehe die markierten Ordner unten.'); }
    else if (tx?.ok && pendingAll()) { line = T('Fertig – nicht alles übertragen'); cls = 'warn'; sub = T('noch {0} offen', n(pendingAll())); }
    else if (tx?.ok && unreadAll()) { line = T('Fertig – nicht alles übertragen'); cls = 'warn'; sub = T('Siehe die markierten Ordner unten.'); }
    else if (tx?.ok) { line = T('Fertig – alles gesichert'); cls = 'ok'; sub = T('Zuletzt abgeglichen {0}', when(last?.at || pc.seen)); }
    else line = T('Zuletzt abgeglichen {0}', when(last?.at || pc.seen));
    return h('div', { class: 'card ph-card' },
      h('div', { class: 'hx bk-pc' }, Util.icon('i-pc'), h('div', { class: 'grow' }, h('div', { class: 'hint' }, T('Verbunden mit')), h('b', {}, pc.name))),
      h('div', { class: 'ph-line ' + cls, role: 'status', 'aria-live': 'polite' }, cls === 'ok' ? Util.icon('i-check') : cls === 'warn' ? Util.icon('i-warn') : null, h('b', {}, line)),
      tx && (tx.busy || tx.warn) ? h('div', { class: 'pbar' + (tx.warn ? ' warn' : '') }, h('i', { style: `width:${Math.round(100 * Math.min(1, tx.pct || 0))}%` })) : null,
      sub ? h('div', { class: 'hint' }, sub) : null);
  }

  // 0.4: das Ziel beim Namen nennen („am Server ‚NAS‘“ statt „am PC“); die Art meldet der PC/Server beim Abgleich
  const isSrv = () => App.settings.syncPcKind === 'server';
  const at = pc => isSrv() ? T('am Server „{0}“', pc?.name || '') : T('am PC „{0}“', pc?.name || '');
  const toT = pc => isSrv() ? T('zum Server „{0}“', pc?.name || '') : T('zum PC „{0}“', pc?.name || '');
  const fromT = (pc, where) => isSrv() ? T('vom Server „{0}“ nach {1}', pc?.name || '', where) : T('vom PC „{0}“ nach {1}', pc?.name || '', where);

  async function unpair() {
    const pc = pcPeer();
    if (!await Ask.confirm(T('Verbindung zu „{0}“ trennen? Dort bleibt alles erhalten.', pc.name), { ok: T('Trennen'), danger: true })) return;
    let drop = false;
    // 1.2: nur Fotos dieses Geräts (nach Kennung); vor 1.2 empfangene sind keinem zugeordnet und bleiben liegen
    const sh = await Api.invoke('sync_shared_info', { device: pc.device }).catch(() => null);
    const legacy = sh?.legacy ? h('p', { class: 'hint' }, sh.legacy === 1
      ? T('1 älteres geteiltes Foto ({0}) ist keinem Gerät zugeordnet und bleibt liegen.', Util.fmtBytes(sh.legacyBytes))
      : T('{0} ältere geteilte Fotos ({1}) sind keinem Gerät zugeordnet und bleiben liegen.', sh.legacy, Util.fmtBytes(sh.legacyBytes))) : null;
    if (sh?.files) {
      const what = pc.owner === 'other' ? T('Fotos von {0}', pc.name) : T('Von „{0}“ geteilte Fotos', pc.name);
      const a = await Ask.confirm(h('div', {}, h('b', {}, T('{0} ({1}, {2} Fotos) behalten oder löschen?', what, Util.baseName(sh.path), sh.files)), h('p', { class: 'hint path' }, sh.path),
        h('p', { class: 'hint' }, T('Löschen legt sie in den Papierkorb von Unforget.')), legacy), { ok: T('Behalten'), extra: [{ label: T('In den Papierkorb'), value: 'drop', danger: true }] });
      if (!a) return;
      drop = a === 'drop';
    }
    await Api.invoke('sync_remove', { device: pc.device, dropShared: drop }).catch(e => Ask.alert(T(String(e))));
    render();
  }

  function draw() {
    const s = sec();
    if (!s || App.view !== 'backup') return;
    // noch gar nichts geladen (erstes Öffnen): Kopf und Gerüst der Karte
    if (!st) {
      const sk = h('div', { class: 'scroll pad bk-body' }, h('div', { class: 'card ph-card bk-skel', 'aria-busy': 'true' },
        h('div', { class: 'hx bk-pc' }, Util.icon('i-pc'), h('div', { class: 'grow' }, h('div', { class: 'hint loading' }, T('Wird geladen …')))),
        h('div', { class: 'ph-line' }, h('i', { class: 'skel' })), h('div', { class: 'ph-line' }, h('i', { class: 'skel short' }))));
      s.replaceChildren(h('header', { class: 'vbar' }, h('h1', {}, T('Sichern'))), sk);
      return;
    }
    const pc = pcPeer();
    const set = (k, v) => SettingsView.set(k, v).then(() => render());
    const more = pc ? Util.moreBtn(() => [
      { ic: 'i-sync', label: T('Jetzt abgleichen'), disabled: st.busy, fn: async () => { await Api.invoke('sync_now').catch(e => Ask.alert(T(String(e)))); render(); } },
      { ic: 'i-pen', label: isSrv() ? T('Server umbenennen …') : T('PC umbenennen …'), fn: () => SyncUI.rename(pc).then(render) },
      st.skipped?.length ? { ic: 'i-warn', label: T('Ausgelassene Fotos ({0})', st.skipped.length), fn: () => Ask.alert(h('div', {}, h('b', {}, T('Ausgelassene Fotos')), SyncUI.skipList(st.skipped, true)), { kind: 'wide' }) } : false,
      null,
      { ic: 'i-close', label: T('Trennen …'), danger: true, fn: unpair },
    ]) : null;
    const head = h('header', { class: 'vbar' }, h('h1', {}, T('Sichern')), h('div', { class: 'grow' }), more);
    const body = h('div', { class: 'scroll pad bk-body' });
    if (st.error) body.append(h('div', { class: 'note warn' }, Util.icon('i-warn'), h('div', { class: 'grow' }, I18n.msg(st.error))));
    if (!pc) {
      body.append(Util.blank('i-backup', T('Fotos auf den PC sichern'),
        T('Neue Fotos kommen von selbst auf deinen PC oder Server – wie eine Sicherung. Nur im eigenen WLAN, verschlüsselt, ohne Internet.'),
        h('div', { class: 'bk-join' },
          h('button', { class: 'primary', onclick: () => join(scanned) }, T('Mit PC verbinden')),
          h('button', { class: 'txt', onclick: () => join(typed) }, T('Code einfügen …')),
          h('p', { class: 'hint' }, T('Am PC oder Server: „Handys“ → „Handy verbinden“. Dann hier den Code scannen.')))));
    } else {
      body.append(card());
      // Versionsabgleich (M08): PC/Server älter oder neuer als diese App
      body.append(Util.versionBox(document.querySelector('#v-backup .ver-notes'), pc.device, p => p.device === pc.device));
      if (pc.owner === 'other') {
        body.append(h('div', { class: 'note plain' }, Util.icon('i-user'), h('div', { class: 'grow' }, T('„{0}“ gehört jemand anderem: Deine Fotos werden dort gesichert, du siehst nur mit dir geteilte Alben.', pc.name))));
      }
      if (d) {
        // 1.2.6: wohin PC/Server sichert (älterer PC sagt nichts → nichts zeigen)
        const tg = d.pcTarget;
        if (tg && tg.ok && tg.show) body.append(h('div', { class: 'note plain bk-target' }, Util.icon('i-folders'), h('div', { class: 'grow' }, T('Wird gesichert nach: {0} › {1}', pc.name, tg.show))));
        else if (tg && tg.ok === false) body.append(h('div', { class: 'note warn bk-target' }, Util.icon('i-warn'), h('div', { class: 'grow' }, isSrv() ? T('Ziel am Server noch nicht bestätigt – am Server unter „Handys“ das Ziel für dieses Handy wählen.') : T('Ziel am PC noch nicht bestätigt – am PC unter „Handys“ das Ziel für dieses Handy wählen.'))));
        if (d.pcState === 'old') body.append(h('div', { class: 'note warn' }, Util.icon('i-warn'), h('div', { class: 'grow' }, T('Unforget {0} aktualisieren – bis dahin werden nur Fotos gesichert, keine einzelnen Ordner.', at(pc)))));
        // ohne „Zugriff auf alle Dateien“ gibt Android nur Fotos und Videos heraus – deutlich sagen, mit Knopf
        if (!access) body.append(accessNote());
        body.append(h('h3', {}, T('Was wird gesichert')), rowsBox());
        // frühere Fotosicherung: nur zeigen, solange sie an ist
        if (d.photosOn) body.append(h('div', { class: 'list bk-legacy' }, h('label', { class: 'li' },
          h('div', { class: 'grow' }, h('b', {}, T('Alle übrigen Foto-Ordner')), h('div', { class: 'sub' }, T('frühere Fotosicherung: Foto-Ordner ohne eigene Zeile'))),
          h('input', { type: 'checkbox', checked: true, 'aria-label': T('Alle übrigen Foto-Ordner'), onchange: async e => {
            if (!e.target.checked && !await Ask.confirm(T('Frühere Fotosicherung ausschalten? Danach wird nur noch gesichert, was oben gewählt ist. Schon Gesichertes bleibt {0}.', at(pc)), { ok: T('Ausschalten') })) { e.target.checked = true; return; }
            set('syncPhotos', e.target.checked);
          } }))));
        const open = d.jobs.filter(jobOpen);
        if (open.length) body.append(h('h3', {}, T('Übertragungen')), h('div', { class: 'list' }, open.map(j => h('div', { class: 'li' }, Util.icon(j.dir === 'up' ? 'i-fwd' : 'i-back'),
          h('div', { class: 'grow' }, h('b', {}, j.name), h('div', { class: 'sub' }, j.dir === 'up' ? toT(pc) : fromT(pc, rel(j.dst)))),
          h('button', { onclick: async () => { await Api.invoke('job_cancel', { device: d.device, uid: j.uid, forget: false }).catch(e => Ask.alert(T(String(e)))); render(); } }, T('Abbrechen'))))));
      } else if (loading) {
        // Ordnerliste kommt noch: Platzhalter statt Lücke
        body.append(h('h3', {}, T('Was wird gesichert')), h('div', { class: 'list', 'aria-busy': 'true' },
          h('div', { class: 'li' }, h('div', { class: 'grow' }, h('i', { class: 'skel' }), h('div', { class: 'sub' }, T('Ordner werden gezählt …'))))));
      }
      // Wann (0.3.0): wie bei Google Fotos im Hintergrund, standardmäßig nur im WLAN, auch ohne Ladekabel
      const bgOn = App.settings.bgSync !== false;
      body.append(h('h3', {}, T('Wann')), h('div', { class: 'list' },
        h('label', { class: 'li' }, h('div', { class: 'grow' }, h('b', {}, T('Im Hintergrund sichern')), h('div', { class: 'sub' }, T('Läuft weiter, wenn Unforget zu ist oder der Bildschirm aus – mit Benachrichtigung „Unforget sichert …“.'))),
          h('input', { type: 'checkbox', checked: bgOn, onchange: e => set('bgSync', e.target.checked) })),
        h('label', { class: 'li' }, h('div', { class: 'grow' }, h('b', {}, T('Nur im WLAN')), h('div', { class: 'sub' }, T('Keine mobilen Daten.'))),
          h('input', { type: 'checkbox', checked: App.settings.syncWifiOnly !== false, onchange: e => set('syncWifiOnly', e.target.checked) })),
        h('label', { class: 'li' }, h('div', { class: 'grow' }, h('b', {}, T('Nur beim Laden')), h('div', { class: 'sub' }, T('Schont den Akku. „Einmal übertragen“ geht immer.'))),
          h('input', { type: 'checkbox', checked: App.settings.syncPhotosAlways === false, onchange: e => set('syncPhotosAlways', !e.target.checked) })),
        h('label', { class: 'li' }, h('div', { class: 'grow' }, h('b', {}, T('Sichern pausieren')), h('div', { class: 'sub' }, T('„Jetzt abgleichen“ geht trotzdem.'))),
          h('input', { type: 'checkbox', checked: !!App.settings.syncPaused, onchange: e => set('syncPaused', e.target.checked) }))));
      // Hinweise, wenn das Sichern im Hintergrund gebremst ist – nur mit Knopf, nie von selbst angefordert
      if (bgOn && bg?.android) {
        if (bg.notify === 'denied') body.append(h('div', { class: 'note warn' }, Util.icon('i-warn'),
          h('div', { class: 'grow' }, h('b', {}, T('Benachrichtigungen sind aus')), h('div', { class: 'sub' }, T('Ohne sie sichert Unforget nur, solange es offen ist.'))),
          h('button', { class: 'txt', onclick: () => Api.invoke('bg_action', { what: 'notify' }).catch(() => {}) }, T('Erlauben'))));
        if (bg.battery) body.append(h('div', { class: 'note plain' }, Util.icon('i-info'),
          h('div', { class: 'grow' }, h('b', {}, T('Akku-Optimierung bremst das Sichern')), h('div', { class: 'sub' }, T('Android hält Unforget im Hintergrund manchmal an. Für zuverlässiges Sichern in der Liste Unforget auf „Nicht optimieren“ stellen.'))),
          h('button', { class: 'txt', onclick: () => Api.invoke('bg_action', { what: 'battery' }).catch(() => {}) }, T('Einstellung öffnen'))));
      }
    }
    const sc = s.querySelector('.bk-body')?.scrollTop || 0;
    s.replaceChildren(head, body);
    body.scrollTop = sc;
  }

  const ACCESS_WHY = () => T('Ohne diese Freigabe sieht Unforget nur Fotos und Videos und sichert nur diese – andere Dateien in den gewählten Ordnern (PDF, ZIP, Dokumente …) fehlen am PC. Alles bleibt in deinem WLAN.');
  const openAccess = () => Api.invoke('files_access_request').catch(e => Api.log('sichern', String(e)));
  function accessNote() {
    return h('div', { class: 'note warn' }, Util.icon('i-warn'),
      h('div', { class: 'grow' }, h('b', {}, T('Nur Fotos und Videos sichtbar – Zugriff auf alle Dateien erlauben')), h('div', { class: 'sub' }, ACCESS_WHY())),
      h('button', { class: 'txt', onclick: openAccess }, T('Einstellung öffnen')));
  }
  // der PC bittet darum („Am Handy öffnen“): fragen – erlaubt wird nur in der Einstellung von Android
  // (App erst im Ereignis ansehen: beim Laden dieser Datei gibt es App noch nicht)
  Api.listen('access-ask', async () => {
    if (!App.mobile || Api.server || await Api.invoke('files_access').catch(() => true)) return;
    if (await Ask.confirm(h('div', {}, h('b', {}, T('Zugriff auf alle Dateien erlauben?')), h('p', { class: 'hint' }, T('Der PC bittet darum.') + ' ' + ACCESS_WHY())),
      { ok: T('Einstellung öffnen') })) openAccess();
  });
  // zurück aus der Einstellung von Android: Hinweis neu prüfen
  document.addEventListener('visibilitychange', () => { if (!document.hidden && App.view === 'backup') render(); });
  // 1.2: die Art des Ziels (PC/Server) kommt erst mit dem ersten Abgleich – nachlesen, sonst stünde bis zum
  // Neustart der App „PC umbenennen …“, obwohl ein Server gekoppelt ist
  Api.listen('sync-changed', async () => {
    const k = (await Api.invoke('settings_get').catch(() => null))?.syncPcKind;
    if (k) App.settings.syncPcKind = k;
    render();
  });
  Api.listen('sync-folders', () => render());
  document.addEventListener('transfer-changed', () => { if (App.view === 'backup' && st) draw(); });
  return { render, connect: () => join(scanned) };
})();
