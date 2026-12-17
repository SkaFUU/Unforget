// 0.4 Server: Verwalten → Freigaben und Benutzer (nur Verwalter). Freigaben = Ordner unter /srv, im Windows-Netz
// über Samba (uf-server samba.rs, Helfer unforget-nas), Rechte je Benutzer: kein Zugriff / lesen / lesen und
// schreiben. „In Fotos und Dokumenten zeigen“ (E7): an = Unforget liest sie ein; aus = reine Dateiablage.
// Benutzer: ein Benutzer je Person (Browser, Windows-App, Handy, Explorer mit demselben Passwort, E2).
const Nas = (() => {
  const { h } = Util;
  const $ = s => document.querySelector(s);
  let data = null;

  async function call(body) {
    const r = await fetch('api/nas', { method: 'POST', credentials: 'same-origin', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
    if (r.status === 401) { location.href = 'login'; throw 'Bitte anmelden'; }
    const t = await r.text();
    if (!r.ok) throw t || r.statusText;
    const v = JSON.parse(t);
    // Fehler beim Anwenden kommt als Text; op 'samba' (Status) hat samba: true/false = installiert – kein Fehler
    if (typeof v.samba === 'string') Ask.alert(h('div', {}, h('b', {}, T('In Unforget gespeichert, aber Samba hat die Änderung nicht übernommen:')), h('p', {}, I18n.msg(v.samba)), h('p', { class: 'hint' }, T('Die bisherige Einstellung im Windows-Netz bleibt, bis es beim nächsten Speichern klappt.'))));
    return v;
  }
  const fail = e => Ask.alert(T(String(e)));

  // ---------- Formular-Dialog ----------
  // submit(v): speichert; wirft es, bleibt der Dialog offen und zeigt den Fehler (nichts muss neu getippt werden)
  function form(title, fields, okLabel, submit) {
    return new Promise(resolve => {
      const done = v => { back.remove(); resolve(v); };
      const ok = h('button', { class: 'primary', type: 'submit' }, okLabel);
      const err = h('div', { class: 'warn nas-err', role: 'alert', hidden: true });
      const f = h('form', { class: 'ask nas-form', onsubmit: async e => {
        e.preventDefault();
        const v = Object.fromEntries(fields.filter(x => x.key).map(x => [x.key, x.value()]));
        if (!submit) return done(v);
        ok.disabled = true; err.hidden = true;
        try { await submit(v); done(v); }
        catch (x) { err.textContent = I18n.msg(String(x)); err.hidden = false; fields.find(y => y.bad?.(String(x)))?.input.focus(); }
        finally { ok.disabled = false; }
      } },
        h('div', { class: 'ask-text' }, h('b', {}, title)),
        ...fields.map(x => x.el),
        err,
        h('div', { class: 'ask-btns' }, h('button', { type: 'button', onclick: () => done(null) }, T('Abbrechen')), ok));
      const back = h('div', { class: 'ask-back', onmousedown: e => { if (e.target === back) done(null); } }, f);
      document.body.append(back);
      Ask.modal(back);
      f.querySelector('input')?.focus();
    });
  }
  const text = (key, label, value = '', o = {}) => {
    const i = h('input', { type: o.type || 'text', value, maxlength: o.max || 200, autocomplete: o.auto || 'off', required: o.required !== false, ...(o.min ? { minlength: o.min } : {}) });
    return { key, value: () => i.value.trim(), el: h('label', { class: 'field' }, h('span', { class: 'fl' }, label), i, o.hint ? h('span', { class: 'hint' }, o.hint) : null), input: i };
  };
  const check = (key, label, on, hint) => {
    const i = h('input', { type: 'checkbox', checked: !!on });
    return { key, value: () => i.checked, el: h('label', { class: 'field check' }, i, h('span', { class: 'fl' }, label), hint ? h('span', { class: 'hint' }, hint) : null), input: i };
  };
  const note = el => ({ el });

  // Linux-Server: Freigaben nur unter /srv (der Server prüft es auch, srv_path_ok); gleicher Text wie dort
  const SRV_MSG = 'Freigaben müssen unter /srv liegen, z. B. /srv/Familie – nur dort darf Unforget schreiben. Ein Laufwerk oder ZFS-Dataset hängst du zuerst unter /srv/… ein (Server-Anleitung, „Freigaben nur unter /srv“).';
  const underSrv = p => /^\/srv\/[^/]/.test(p.trim()) && !p.split('/').some(x => x === '..' || x === '.');
  const srvCheck = p => { if (data?.srvOnly && p.trim() && !underSrv(p)) throw SRV_MSG; };
  const pathField = (key, label, value, hint, required = true) => {
    const f = text(key, label, value, { max: 4000, required, hint });
    f.bad = m => m === SRV_MSG || /\/srv|Ordner|Pfad/.test(m);
    // gleich beim Tippen, nicht erst beim Speichern
    const w = h('span', { class: 'hint warn-text', hidden: true }, T(SRV_MSG));
    f.el.append(w);
    f.input.addEventListener('input', () => { w.hidden = !(data?.srvOnly && f.value() && !underSrv(f.value())); });
    return f;
  };

  // ---------- Freigaben ----------
  async function shares() {
    const box = $('#shBody');
    $('#shNew').onclick = () => editShare(null);
    try {
      const [d, st] = await Promise.all([call({ op: 'list' }), call({ op: 'samba' })]);
      data = d;
      // offerRoots() ist null, wenn kein Ordner frei ist – replaceChildren(null) schriebe „null“ (M03)
      box.replaceChildren(sambaCard(st), ...shareCards(), offerRoots() || '', orphanCard() || '');
    } catch (e) { box.replaceChildren(h('div', { class: 'warn' }, I18n.msg(String(e)))); }
  }

  function sambaCard(st) {
    // 0.4.1: Helfer mit Schalter (status.switch) und Samba installiert, gehört dieser Instanz → ein/aus in der Oberfläche
    if (st.helper && st.switch && st.samba && !st.foreign && !st.error && !st.off) return sambaSwitch(st);
    let msg, cls = 'card';
    if (st.off) { msg = T('Samba ist in dieser Instanz ausgeschaltet (--no-samba). Freigaben gelten nur in Unforget, nicht im Windows-Netz.'); cls += ' warnc'; }
    else if (st.foreign) { msg = T('Samba verwaltet eine andere Unforget-Instanz (Datenordner {0}). Änderungen hier kommen nicht ins Windows-Netz. Zum Übergeben auf dem Server als root: unforget-nas release', st.foreign); cls += ' warnc'; }
    else if (!st.helper) { msg = T('Samba ist auf diesem Server nicht eingerichtet. Unforget verwaltet die Freigaben trotzdem (Rechte, Dateien, Papierkorb); im Windows-Netz erscheinen sie erst nach der Einrichtung (sh server/install-nas.sh, siehe Anleitung).'); cls += ' warnc'; }
    else if (st.error) { msg = T('Samba-Helfer antwortet nicht: {0}', I18n.msg(st.error)); cls += ' warnc'; }
    else if (!st.samba || !st.running) { msg = T('Samba ist installiert, läuft aber nicht.'); cls += ' warnc'; }
    else if (!st.include) { msg = T('In /etc/samba/smb.conf fehlt die Zeile „include = /etc/samba/unforget.conf“.'); cls += ' warnc'; }
    else msg = st.wsddRunning ? T('Samba läuft. Windows findet den Server unter „Netzwerk“.') : T('Samba läuft. Unter „Netzwerk“ erscheint der Server nicht von selbst (wsdd fehlt) – im Explorer {0} eingeben.', '\\\\' + location.hostname + '\\' + T('Freigabe'));
    return h('div', { class: cls }, Util.icon(st.helper && st.running && !st.foreign ? 'i-check' : 'i-warn'), h('div', { class: 'grow' }, h('b', {}, T('Windows-Netz (Samba)')), h('div', { class: 'hint' }, msg),
      h('div', { class: 'hint' }, T('Sicher eingestellt: mindestens SMB2, kein Gastzugang, nur Benutzer aus Unforget.'))));
  }

  // „Im Windows-Netz anbieten (Samba)“: nur Verwalter (die Ansicht ist Verwaltern vorbehalten, der Server prüft es auch).
  // Ein/Aus geht über den Helfer unforget-nas; Freigaben, Benutzer und Rechte bleiben in beiden Fällen verwaltbar.
  function sambaSwitch(st) {
    const on = !!st.running;
    let msg;
    if (!on) msg = T('Aus: Im Windows-Explorer sind die Freigaben nicht erreichbar. In Unforget (Browser, Windows-App, Handys) gelten sie weiter. Freigaben, Benutzer und Rechte kannst du trotzdem anlegen und ändern.');
    else if (!st.include) msg = T('In /etc/samba/smb.conf fehlt die Zeile „include = /etc/samba/unforget.conf“.');
    else msg = st.wsddRunning ? T('An: Windows findet den Server unter „Netzwerk“. Anmelden mit dem Unforget-Namen und -Passwort.') : T('An: Unter „Netzwerk“ erscheint der Server nicht von selbst (wsdd fehlt) – im Explorer {0} eingeben.', '\\\\' + location.hostname + '\\' + T('Freigabe'));
    const busy = h('div', { class: 'hint', hidden: true }, T('Wird umgeschaltet …'));
    const box = h('input', { type: 'checkbox', checked: on, 'aria-label': T('Im Windows-Netz anbieten (Samba)'), onchange: async e => {
      const want = e.target.checked;
      if (!want && !await Ask.confirm(T('Samba ausschalten? Laufwerke und Freigaben im Windows-Explorer (z. B. Z:) sind dann nicht mehr erreichbar, bis du es wieder einschaltest. In Unforget bleibt alles erhalten.'), { ok: T('Ausschalten'), danger: true })) {
        e.target.checked = true;
        return;
      }
      e.target.disabled = true; busy.hidden = false;
      try { await call({ op: 'samba-set', on: want }); Files.toast(want ? T('Samba ist an.') : T('Samba ist aus.')); }
      catch (x) { fail(x); }
      shares();
    } });
    // aus ist eine bewusste Wahl (neutral); gelb nur, wenn an und etwas fehlt
    const bad = on && !st.include;
    return h('div', { class: 'card' + (bad ? ' warnc' : '') + ' nas-smb' }, Util.icon(bad ? 'i-warn' : on ? 'i-check' : 'i-disk'),
      h('div', { class: 'grow' },
        h('label', { class: 'li nas-smb-sw' }, h('div', { class: 'grow' }, h('b', {}, T('Im Windows-Netz anbieten (Samba)')), h('div', { class: 'hint' }, msg)), box),
        busy,
        h('div', { class: 'hint' }, T('Sicher eingestellt: mindestens SMB2, kein Gastzugang, nur Benutzer aus Unforget.')),
        // 0.4.4: geänderte Rechte trennt der Server sofort; Windows verbindet von selbst neu – aber nur mit EINEM Konto je Server
        on ? h('div', { class: 'hint' }, T('Windows meldet sich pro Server nur mit einem Benutzer an. Zum Testen mit einem anderen Benutzer das Handy oder einen zweiten PC nehmen.')) : null));
  }

  // Freigabe auf der Systemplatte, obwohl es ein Datenlaufwerk gibt (gelbe Warnung)
  const onSysDisk = s => { const sp = data.space?.find(x => x.id === s.id); return !!(data.suggest && sp?.drive && !sp.drive.data); };

  function shareCards() {
    // inline: steht zwischen Samba-Karte und Ordnerliste (die Vollflächen-Ebene .empty würde alles verdecken)
    if (!data.shares.length) return [h('div', { class: 'empty inline' }, h('p', {}, T('Noch keine Freigabe. „Neue Freigabe“ legt einen Ordner unter /srv an, den du im Windows-Explorer und in Unforget nutzen kannst.')))];
    return data.shares.map(s => {
      const sp = data.space.find(x => x.id === s.id) || {};
      const owner = s.personal != null ? data.accounts.find(a => a.id === s.personal) : null;
      const flags = [s.show ? T('in Fotos und Dokumenten') : T('reine Dateiablage'), s.trash ? T('Papierkorb (30 Tage)') : T('ohne Papierkorb'), s.net ? T('im Netzwerk sichtbar') : T('im Netzwerk versteckt'), s.snapshots ? T('Vorgängerversionen') : null].filter(Boolean);
      return h('div', { class: 'card nas-share' },
        h('div', { class: 'row' }, Util.icon('i-disk'), h('div', { class: 'grow' }, h('b', {}, s.name), owner ? h('span', { class: 'chip' }, T('eigene Freigabe von {0}', owner.user)) : null,
          h('div', { class: 'hint' }, s.path, sp.exists === false ? ' · ' + T('Ordner fehlt') : ''),
          h('div', { class: 'hint' }, flags.join(' · ')),
          h('div', { class: 'hint' + (onSysDisk(s) ? ' warn-text' : '') }, sp.size != null ? T('belegt {0}', Util.fmtBytes(sp.size)) : T('Größe wird berechnet …'),
            sp.drive ? ' · ' + driveText(sp.drive) : sp.total ? ' · ' + T('{0} frei von {1}', Util.fmtBytes(sp.free), Util.fmtBytes(sp.total)) : ''),
          // 0.4.4: auch eigene Freigaben (beim Benutzer angelegt) – nichts wird automatisch verschoben
          onSysDisk(s) ? h('div', { class: 'hint warn-text' }, T('Liegt auf der Systemplatte. Mit „Ändern …“ aufs Datenlaufwerk {0} umstellen.', data.suggest.mount)) : null),
          h('button', { onclick: () => editShare(s) }, Util.icon('i-pen'), h('span', {}, T('Ändern …'))),
          h('button', { class: 'danger', onclick: () => removeShare(s) }, Util.icon('i-trash'), h('span', {}, T('Entfernen …')))),
        rightsTable(s));
    });
  }

  function rightsTable(s) {
    const lv = a => data.rights.find(r => r.share_id === s.id && r.account === a.id)?.level || 0;
    const opts = [[0, T('kein Zugriff')], [1, T('lesen')], [2, T('lesen und schreiben')]];
    return h('table', { class: 'nas-rights' }, h('thead', {}, h('tr', {}, h('th', {}, T('Benutzer')), h('th', {}, T('Recht')))),
      h('tbody', {}, data.accounts.map(a => h('tr', { class: a.disabled ? 'off' : '' },
        h('td', {}, a.user, a.disabled ? h('span', { class: 'hint' }, ' · ' + T('gesperrt')) : ''),
        h('td', {}, h('select', { 'aria-label': T('Recht von {0} an {1}', a.user, s.name), onchange: async e => {
          try { data = await call({ op: 'right', id: s.id, account: a.id, level: +e.target.value }); } catch (er) { fail(er); }
          shares();
        } }, opts.map(([v, l]) => h('option', { value: v, selected: lv(a) === v }, l))))))));
  }

  // Bibliotheksordner, die noch keine Freigabe sind: mit einem Klick anbieten (nichts wird still freigegeben)
  function offerRoots() {
    const norm = p => p.replace(/\\/g, '/').replace(/\/+$/, '');
    const free = (data.roots || []).filter(r => !data.shares.some(s => norm(s.path) === norm(r)));
    if (!free.length) return null;
    return h('div', { class: 'card' }, h('div', { class: 'grow' }, h('b', {}, T('Bibliotheksordner als Freigabe anbieten')),
      h('div', { class: 'hint' }, T('Diese Ordner liest Unforget schon ein. Als Freigabe sind sie auch im Windows-Explorer erreichbar – nur für die Benutzer, denen du ein Recht gibst.')),
      h('div', { class: 'nas-offer' }, free.map(r => h('div', { class: 'row' }, h('span', { class: 'grow ell', title: r }, r),
        data.srvOnly && !underSrv(r)
          ? h('span', Util.tipped({ class: 'hint' }, T(SRV_MSG)), T('liegt nicht unter /srv'))
          : h('button', { onclick: () => editShare(null, { path: r, name: r.split(/[\\/]/).filter(Boolean).pop() || '', show: true }) }, T('Als Freigabe anbieten …')),
        // 0.4.2: ⋯ – den Ordner auch ganz aus der Bibliothek nehmen
        Util.moreBtn ? Util.moreBtn(() => [{ ic: 'i-trash', label: T('Aus der Bibliothek entfernen'), fn: () => unrootPath(r), danger: true }]) : null)))));
  }

  // 1.2: verwaiste Ordner – unter /srv bzw. dem Datenlaufwerk, aber keine Freigabe mehr (entfernte Freigabe, gelöschter
  // Benutzer). Wieder freigeben oder nach Bestätigung (Name und Größe) samt Inhalt löschen; nichts passiert von selbst
  function orphanCard() {
    const list = data.orphans || [];
    if (!list.length) return null;
    return h('div', { class: 'card warnc' }, Util.icon('i-warn'), h('div', { class: 'grow' }, h('b', {}, T('Ordner ohne Freigabe')),
      h('div', { class: 'hint' }, T('Diese Ordner liegen auf dem Server, gehören aber zu keiner Freigabe mehr (z. B. nach dem Entfernen einer Freigabe oder eines Benutzers). Sie belegen weiter Platz.')),
      h('div', { class: 'nas-offer' }, list.map(o => h('div', { class: 'row' },
        h('span', { class: 'grow ell', title: o.path }, o.path, h('span', { class: 'hint' }, ' · ' + (o.size != null ? Util.fmtBytes(o.size) : T('Größe wird berechnet …')))),
        h('button', { onclick: () => editShare(null, { path: o.path, name: o.path.split('/').filter(Boolean).pop() || '', show: true }) }, T('Wieder freigeben …')),
        h('button', { class: 'danger', onclick: () => removeOrphan(o) }, Util.icon('i-trash'), h('span', {}, T('Löschen …'))))))));
  }

  async function removeOrphan(o) {
    const name = o.path.split('/').filter(Boolean).pop() || o.path;
    const size = o.size != null ? Util.fmtBytes(o.size) : T('unbekannt (wird noch berechnet)');
    if (!await Ask.confirm(h('div', {}, h('b', {}, T('Ordner „{0}“ endgültig löschen?', name)),
      h('p', {}, T('{0} – belegt {1}.', o.path, size)),
      h('p', {}, T('Alle Dateien darin werden gelöscht, ohne Papierkorb. Das lässt sich nicht rückgängig machen.'))),
    { ok: T('Endgültig löschen'), danger: true })) return;
    Files.toast(T('Ordner „{0}“ wird gelöscht …', name));
    try { await call({ op: 'rmtree', path: o.path }); Files.toast(T('Ordner „{0}“ ist gelöscht.', name)); } catch (e) { fail(e); }
    shares();
  }

  // 0.4.2: Laufwerk eines Pfads als Text – „Datenlaufwerk · 1,5 TB frei“ bzw. „Systemplatte · 31 GB frei“
  const driveText = d => !d ? '' : d.free != null
    ? T(d.data ? 'Datenlaufwerk · {0} frei' : 'Systemplatte · {0} frei', Util.fmtBytes(d.free))
    : (d.data ? T('Datenlaufwerk') : T('Systemplatte'));
  const norm = p => (p || '').replace(/\\/g, '/').replace(/\/+$/, '');
  // 0.4.4 Ort einer neuen Freigabe – EINE Regel für „Neue Freigabe“ und die eigene Freigabe beim Benutzer: der Server
  // nennt ihn (base = Datenlaufwerk mit dem meisten Platz, sonst /srv; drives::share_base)
  const autoPath = n => {
    const c = (n || '').replace(/[^\p{L}\p{N} _.-]/gu, '').trim();
    return c ? `${data?.base || data?.suggest?.mount || '/srv'}/${c}` : '';
  };
  // Speicherort mit freiem Platz; gelbe Warnung, wenn er auf der Systemplatte läge, obwohl ein Datenlaufwerk da ist
  function locWatch(path, onWhere) {
    const base = data?.suggest?.mount || null;
    const loc = h('div', { class: 'hint nas-loc' });
    const sysWarn = h('div', { class: 'warn nas-syswarn', role: 'alert', hidden: true });
    let whereT = 0, whereSeq = 0;
    function where() {
      clearTimeout(whereT);
      whereT = setTimeout(async () => {
        const p = path.value(), my = ++whereSeq;
        if (!p || (data?.srvOnly && !underSrv(p))) { loc.textContent = ''; sysWarn.hidden = true; return; }
        const r = await call({ op: 'where', path: p }).catch(() => null);
        if (my !== whereSeq || !r) return;
        onWhere?.(r);
        loc.textContent = T('Speicherort: {0} – {1}', p, driveText(r.drive));
        const onSys = base && !r.drive.data;
        sysWarn.hidden = !onSys;
        if (onSys) sysWarn.textContent = T('Dieser Ordner liegt auf der Systemplatte ({0} frei), nicht auf dem Datenlaufwerk {1} ({2} frei). Die Systemplatte ist klein – Freigaben gehören aufs Datenlaufwerk.', Util.fmtBytes(r.drive.free ?? 0), base, Util.fmtBytes(data.suggest.free ?? 0));
      }, 200);
    }
    return { loc, sysWarn, where };
  }
  // vor dem Speichern: liegt der Ordner auf der Systemplatte, obwohl ein Datenlaufwerk da ist? Dann nachfragen
  async function confirmDrive(p) {
    const base = data?.suggest?.mount || null;
    const r = await call({ op: 'where', path: p }).catch(() => null);
    if (base && r && !r.drive.data && !await Ask.confirm(h('div', {}, h('b', {}, T('Freigabe auf der Systemplatte anlegen?')),
      h('p', {}, T('„{0}“ liegt auf der Systemplatte ({1} frei). Das Datenlaufwerk {2} hat {3} frei. Große Kopien brechen auf der Systemplatte ab, sobald sie voll ist.', p, Util.fmtBytes(r.drive.free ?? 0), base, Util.fmtBytes(data.suggest.free ?? 0)))),
      { ok: T('Trotzdem hier'), danger: true })) throw T('Bitte unter „Erweitert“ einen Ordner auf dem Datenlaufwerk wählen.');
  }
  // 0.4.4 nach Pfadwechsel/Entfernen: was aus dem alten Ordner wurde
  function oldDirToast(o) {
    if (!o?.path) return;
    if (o.removed) Files.toast(T('Der alte Ordner „{0}“ war leer und ist entfernt.', o.path));
    else if (o.exists) Files.toast(T('Der alte Ordner „{0}“ bleibt mit seinen Dateien liegen.', o.path));
  }

  async function editShare(s, preset = {}) {
    // Datenlaufwerk (Einhängepunkt unter /srv, z. B. /srv/nas): neue Freigaben dorthin, Pfad nur unter „Erweitert“
    const base = data?.suggest?.mount || null;
    const name = text('name', T('Name'), s?.name ?? preset.name ?? '', { max: 40, hint: T('So heißt die Freigabe im Windows-Explorer.') });
    const path = pathField('path', T('Ordner'), s?.path ?? preset.path ?? '', data?.srvOnly ? (base ? T('Vorschlag: auf dem Datenlaufwerk {0}. Fehlt der Ordner, legt Unforget ihn an.', base) : T('Unter /srv, z. B. /srv/Familie. Fehlt der Ordner, legt Unforget ihn an.')) : T('Fehlt der Ordner, legt Unforget ihn an.'));
    // 1.2: „Vorgängerversionen“ (Samba shadow_copy2 über ZFS-Snapshots von sanoid) – nur am Linux-Server, nur wenn
    // unter dem Ordner Snapshots liegen; ein schon eingeschaltetes Häkchen bleibt abwählbar
    const snap = data?.srvOnly ? check('snapshots', T('Vorgängerversionen'), !!s?.snapshots, ' ') : null;
    const snapHint = snap?.el.querySelector('.hint');
    const { loc, sysWarn, where } = locWatch(path, r => {
      if (!snap) return;
      const has = (r.snapshots ?? 0) > 0;
      snap.input.disabled = !has && !snap.input.checked;
      snap.el.classList.toggle('disabled', snap.input.disabled);
      snapHint.textContent = has ? T('{0} Snapshots gefunden. Im Windows-Explorer: Rechtsklick → Eigenschaften → Vorgängerversionen.', r.snapshots)
        : T('Keine Snapshots gefunden – dafür muss der Ordner auf einem ZFS-Dataset mit sanoid liegen (Server-Anleitung).');
    });
    if (snap && !snap.input.checked) snap.input.disabled = true; // bis „where“ antwortet
    // 1.2.6: eigene Freigabe eines Kontos (Ziel seiner Handys); je Konto höchstens eine
    const ownOf = a => data.shares.find(x => x.personal === a.id && x.id !== s?.id);
    const ownSel = h('select', {}, h('option', { value: '' }, T('Niemand (gemeinsame Freigabe)')),
      ...(data.accounts || []).map(a => { const o = ownOf(a); return h('option', { value: String(a.id), disabled: !!o }, o ? T('{0} (hat schon „{1}“)', a.user, o.name) : a.user); }));
    ownSel.value = s?.personal != null ? String(s.personal) : '';
    const own = { el: h('label', { class: 'field' }, h('span', { class: 'fl' }, T('Eigene Freigabe von')), ownSel,
      h('span', { class: 'hint' }, T('Handys dieses Kontos sichern hierhin. Ein schon bestätigtes Ziel eines Handys bleibt, wie es ist.'))) };
    if (!s && !preset.path) name.input.addEventListener('input', () => { if (!path.input.dataset.touched) { path.input.value = autoPath(name.value()); where(); } });
    path.input.addEventListener('input', () => { path.input.dataset.touched = '1'; where(); });
    where();
    // mit Datenlaufwerk: Pfad unter „Erweitert“ (bei einem schon anderswo liegenden Ordner offen, damit man ihn sieht)
    const pathBox = base ? { el: h('details', { class: 'nas-adv', open: !!(s && !norm(s.path).startsWith(norm(base) + '/')) || !!preset.path }, h('summary', {}, T('Erweitert')), path.el), key: null } : path;
    const fields = [name, { el: loc }, { el: sysWarn }, ...(base ? [] : [pathBox]),
      check('show', T('In Fotos und Dokumenten zeigen'), s ? s.show : preset.show ?? true, T('Aus = reine Dateiablage: nur unter „Dateien“ und im Explorer, Unforget liest sie nicht ein.')),
      check('trash', T('Papierkorb'), s ? s.trash : true, T('Gelöschtes kommt in den Ordner .unforget-papierkorb und wird nach 30 Tagen geleert.')),
      check('net', T('Im Netzwerk sichtbar'), s ? s.net : true, T('Aus = erscheint nicht unter „Netzwerk“; erreichbar nur, wer den Namen kennt ({0}).', '\\\\' + location.hostname + '\\' + (s?.name || T('Name')))),
      snap, own,
      // mit Datenlaufwerk: „Erweitert“ (nur der Ordner) am Ende, aufklappbar
      base ? pathBox : null,
      s ? null : note(h('div', { class: 'hint' }, T('Danach legst du fest, wer lesen oder schreiben darf. Am Anfang darfst nur du.')))].filter(Boolean);
    let saved = null;
    const v = await form(s ? T('Freigabe ändern') : T('Neue Freigabe'), fields, T('Speichern'), async () => {
      const v = { name: name.value(), path: path.value(), show: fields.find(f => f.key === 'show').value(), trash: fields.find(f => f.key === 'trash').value(), net: fields.find(f => f.key === 'net').value(), ...(snap ? { snapshots: snap.value() } : {}) };
      srvCheck(v.path);
      // aktuellen Stand holen (falls noch nicht da) – Warnung Systemplatte bestätigen lassen
      await confirmDrive(v.path);
      // Pfad einer bestehenden Freigabe gewechselt: Dateien im alten Ordner wandern nicht mit
      if (s && norm(s.path) !== norm(v.path)) {
        const o = await call({ op: 'where', path: s.path }).catch(() => null);
        if (o?.empty === false && !await Ask.confirm(h('div', {}, h('b', {}, T('Ordner der Freigabe wechseln?')),
          h('p', {}, T('Die Dateien in „{0}“ wandern nicht mit – sie bleiben dort. Die Freigabe zeigt danach „{1}“; Rechte und Windows-Netz ziehen mit.', s.path, v.path))),
          { ok: T('Wechseln') })) throw T('Nicht gewechselt.');
      }
      saved = await call({ op: 'save', id: s?.id ?? null, personal: ownSel.value === '' ? null : +ownSel.value, ...v });
    });
    if (v) { oldDirToast(saved?.oldDir); shares(); }
  }

  // 0.4.2: auch aus der Bibliothek? (sonst bliebe der Ordner unter „Bibliotheksordner als Freigabe anbieten“);
  // ein leerer Ordner wird mitgelöscht
  async function removeShare(s) {
    const inLib = (data.roots || []).some(r => norm(r) === norm(s.path));
    const lib = h('input', { type: 'checkbox' });
    const body = h('div', {}, h('p', {}, T('Freigabe „{0}“ entfernen? Der Ordner und alle Dateien darin bleiben erhalten – nur der Zugriff über das Netzwerk und die Rechte entfallen.', s.name)),
      inLib ? h('label', { class: 'field check' }, lib, h('span', { class: 'fl' }, T('Auch aus der Bibliothek entfernen')),
        h('span', { class: 'hint' }, T('Fotos und Dokumente daraus zeigt Unforget dann nicht mehr; die Dateien bleiben im Ordner.'))) : null,
      h('p', { class: 'hint' }, T('Ist der Ordner leer, wird er mitgelöscht.')));
    if (!await Ask.confirm(body, { ok: T('Entfernen'), danger: true })) return;
    try { const r = await call({ op: 'delete', id: s.id, lib: inLib && lib.checked }); if (r?.oldDir?.removed) oldDirToast(r.oldDir); } catch (e) { fail(e); }
    shares();
  }

  async function unrootPath(p) {
    if (!await Ask.confirm(T('„{0}“ aus der Bibliothek entfernen? Die Dateien bleiben im Ordner; Unforget zeigt die Fotos und Dokumente daraus nicht mehr.', p), { ok: T('Entfernen'), danger: true })) return;
    try { await call({ op: 'unroot', path: p }); } catch (e) { fail(e); }
    shares();
  }

  // ---------- Benutzer ----------
  async function users() {
    const box = $('#usBody');
    $('#usNew').onclick = newUser;
    try {
      data = await call({ op: 'list' });
      box.replaceChildren(
        h('div', { class: 'hint' }, T('Ein Benutzer je Person. Er gilt im Browser, in der Windows-App, am Handy und im Windows-Explorer (mit demselben Passwort).')),
        ...data.accounts.map(userCard));
    } catch (e) { box.replaceChildren(h('div', { class: 'warn' }, I18n.msg(String(e)))); }
  }

  function userCard(a) {
    const own = data.shares.find(s => s.personal === a.id);
    const n = data.rights.filter(r => r.account === a.id).length;
    return h('div', { class: 'card' + (a.disabled ? ' off' : '') }, Util.icon('i-user'),
      h('div', { class: 'grow' }, h('b', {}, a.user), h('span', { class: 'chip' }, a.role === 'admin' ? T('Verwalter') : T('Mitglied')), a.disabled ? h('span', { class: 'chip warn' }, T('gesperrt')) : null,
        h('div', { class: 'hint' }, T('Anmeldename im Explorer: {0}', a.smb)),
        h('div', { class: 'hint' }, own ? T('Eigene Freigabe: {0}', own.name) : T('Keine eigene Freigabe'), ' · ', T('Rechte an {0} Freigaben', n)),
        own && onSysDisk(own) ? h('div', { class: 'hint warn-text' }, T('Die eigene Freigabe liegt auf der Systemplatte. Unter „Freigaben“ mit „Ändern …“ aufs Datenlaufwerk {0} umstellen.', data.suggest.mount)) : null),
      Util.moreBtn ? Util.moreBtn(() => [
        { ic: 'i-pen', label: T('Umbenennen …'), fn: () => renameUser(a) },
        { ic: 'i-pen', label: T('Passwort zurücksetzen …'), fn: () => resetPass(a) },
        // am eigenen Konto nicht: sich selbst herabstufen, sperren oder löschen lehnt der Server ohnehin ab (400)
        a.id === App.me ? false : { ic: 'i-user', label: a.role === 'admin' ? T('Zum Mitglied machen') : T('Zum Verwalter machen'), fn: () => upd(a, { role: a.role === 'admin' ? 'member' : 'admin' }) },
        a.id === App.me ? false : { ic: a.disabled ? 'i-check' : 'i-close', label: a.disabled ? T('Entsperren') : T('Sperren'), fn: () => upd(a, { disabled: !a.disabled }) },
        a.id === App.me ? false : { ic: 'i-trash', label: T('Löschen …'), fn: () => delUser(a), danger: true },
      ]) : null);
  }

  async function acct(body) {
    const v = await Account.call(body);
    if (typeof v.samba === 'string') Ask.alert(h('div', {}, h('b', {}, T('In Unforget gespeichert, aber Samba hat die Änderung nicht übernommen:')), h('p', {}, I18n.msg(v.samba))));
    return v;
  }

  async function newUser() {
    const name = text('user', T('Name'), '', { max: 60, auto: 'off' });
    const pass = text('pass', T('Passwort'), '', { type: 'password', min: Account.MIN, auto: 'new-password', hint: T('Mindestens {0} Zeichen. Gilt auch im Windows-Explorer.', Account.MIN) });
    const meter = note(Account.strength(pass.input));
    const admin = check('admin', T('Verwalter'), false, T('Darf Freigaben und Benutzer verwalten und die Einstellungen des Servers ändern.'));
    const own = check('own', T('Eigene Freigabe anlegen'), true, T('Ziel für die Handys dieser Person; nur sie hat Zugriff (du nicht, außer du gibst dir ein Recht).'));
    // 0.4.4: Ort wie bei „Neue Freigabe“ (autoPath: Datenlaufwerk, sonst /srv); mit Datenlaufwerk unter „Erweitert“
    const base = data?.suggest?.mount || null;
    const path = pathField('sharePath', T('Ordner der eigenen Freigabe'), '', data?.srvOnly ? (base ? T('Vorschlag: auf dem Datenlaufwerk {0}. Fehlt der Ordner, legt Unforget ihn an.', base) : T('Unter /srv, z. B. /srv/Anna.')) : '', false);
    const { loc, sysWarn, where } = locWatch(path);
    name.input.addEventListener('input', () => { if (!path.input.dataset.touched) { path.input.value = autoPath(name.value()); where(); } });
    path.input.addEventListener('input', () => { path.input.dataset.touched = '1'; where(); });
    const pathBox = base ? { el: h('details', { class: 'nas-adv' }, h('summary', {}, T('Erweitert')), path.el), key: null } : { el: path.el, key: null };
    const locBox = { el: h('div', {}, loc, sysWarn), key: null };
    own.input.addEventListener('change', () => { pathBox.el.hidden = locBox.el.hidden = !own.input.checked; });
    const v = await form(T('Neuer Benutzer'), [name, pass, meter, admin, own, locBox, pathBox], T('Anlegen'), async v => {
      const sharePath = v.own ? path.value() : '';
      if (v.own) { srvCheck(sharePath); if (sharePath.trim()) await confirmDrive(sharePath); }
      await acct({ op: 'create', user: v.user, pass: v.pass, role: v.admin ? 'admin' : 'member', sharePath, own: !!v.own });
    });
    if (v) users();
  }

  // 0.4.2: Konto umbenennen (Verwalter, auch das eigene). Mit dem Passwort des Kontos gilt der neue Name sofort im
  // Explorer; ohne, sobald sich die Person einmal im Browser anmeldet. Rechte, eigene Freigabe, Handys, Sitzungen bleiben.
  async function renameUser(a) {
    const name = text('user', T('Neuer Name'), a.user, { max: 60, auto: 'off', hint: T('Damit meldet sich die Person an – im Browser, in der Windows-App und im Explorer. Der bisherige Name gilt danach nicht mehr.') });
    const pass = text('pass', T('Passwort dieses Kontos (freiwillig)'), '', { type: 'password', auto: 'off', required: false,
      hint: T('Mit Passwort gilt der neue Name sofort auch im Explorer. Ohne gilt er dort erst, wenn sich die Person einmal im Browser anmeldet – oder du setzt ihr ein neues Passwort.') });
    let res = null;
    const v = await form(T('{0} umbenennen', a.user), [name, pass, note(h('div', { class: 'hint' }, T('Rechte, eigene Freigabe, Handys und Anmeldungen bleiben erhalten.')))], T('Umbenennen'), async v => {
      if (v.user === a.user) throw T('Bitte einen anderen Namen eingeben.');
      res = await acct({ op: 'rename', id: a.id, user: v.user, pass: v.pass });
    });
    if (!v || !res) return;
    const r = res.renamed || {};
    Files.toast(res.note === 'smb-spaeter'
      ? T('Umbenannt in „{0}“. Im Explorer gilt „{1}“, sobald sich die Person einmal im Browser anmeldet.', r.user, r.smb)
      : T('Umbenannt in „{0}“. Anmeldename im Explorer: {1}', r.user, r.smb));
    // eigenes Konto: Anzeige oben (Konto-Knopf) nachziehen
    if (a.id === App.me) Account.init();
    users();
  }

  async function resetPass(a) {
    const pass = text('pass', T('Neues Passwort'), '', { type: 'password', min: Account.MIN, auto: 'new-password' });
    const v = await form(T('Passwort von {0} zurücksetzen', a.user), [pass, note(Account.strength(pass.input)), note(h('div', { class: 'hint' }, T('Die Person wird überall abgemeldet. Das neue Passwort gilt auch im Windows-Explorer.')))], T('Zurücksetzen'));
    if (!v) return;
    try { await acct({ op: 'reset', id: a.id, pass: v.pass }); Files.toast(T('Passwort zurückgesetzt.')); } catch (e) { fail(e); }
  }

  async function upd(a, change) {
    try { await acct({ op: 'update', id: a.id, ...change }); } catch (e) { fail(e); }
    users();
  }

  async function delUser(a) {
    if (!await Ask.confirm(T('Benutzer „{0}“ löschen? Seine Dateien bleiben erhalten; seine eigene Freigabe und seine Handys gehen an dich.', a.user), { ok: T('Löschen'), danger: true })) return;
    try { await acct({ op: 'delete', id: a.id }); } catch (e) { fail(e); }
    users();
  }

  return { shares, users };
})();
