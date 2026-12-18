// 1.2.7 Server: Verwalten → Protokoll. Wer hat in den Freigaben gelöscht, umbenannt oder verschoben – aus dem Browser,
// am Handy oder im Windows-Explorer (Samba). Mitglieder sehen nur ihre Freigaben und keine IP/Rechnernamen (das
// filtert der Server). Gelöschtes, das noch im Papierkorb liegt, lässt sich hier zurückholen.
const Audit = (() => {
  const { h } = Util;
  const $ = s => document.querySelector(s);
  const PAGE = 200;
  const DAY = 86400000;
  let f = { share: '', user: '', span: '7', op: '' };
  let data = null, rows = [];

  async function call(body) {
    const r = await fetch('api/audit', { method: 'POST', credentials: 'same-origin', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
    if (r.status === 401) { location.href = 'login'; throw 'Bitte anmelden'; }
    const t = await r.text();
    if (!r.ok) throw t || r.statusText;
    return JSON.parse(t);
  }

  function filter(before) {
    const q = { limit: PAGE };
    if (f.share) q.share = +f.share;
    if (f.user.startsWith('a:')) q.account = +f.user.slice(2);
    if (f.user.startsWith('s:')) q.smb_user = f.user.slice(2);
    if (f.span === '1') { const d = new Date(); d.setHours(0, 0, 0, 0); q.from = d.getTime(); }
    else if (f.span) q.from = Date.now() - +f.span * DAY;
    if (f.op) q.op = f.op;
    if (before) q.before = before;
    return q;
  }

  // Pfad in der Freigabe: „Familie › Urlaub“
  function where(shareId, dir) {
    const sh = data.shares.find(s => s.id === shareId);
    if (!sh) return dir;
    const norm = p => String(p || '').replace(/\\/g, '/').replace(/\/+$/, '');
    const base = norm(sh.path), d = norm(dir);
    const rest = d.toLowerCase().startsWith(base.toLowerCase()) ? d.slice(base.length).split('/').filter(Boolean) : [d];
    return [sh.name, ...rest].join(' › ');
  }

  function what(r) {
    const name = Util.baseName(r.path);
    if (r.n > 1) return r.op === 'del' ? T('{0} Dateien gelöscht', r.n) : r.op === 'ren' ? T('{0} Dateien umbenannt', r.n) : T('{0} Dateien verschoben', r.n);
    if (r.op === 'ren') return T('{0} umbenannt in {1}', name, Util.baseName(r.path2));
    if (r.op === 'move') return T('{0} verschoben nach {1}', name, where(r.share_id, String(r.path2 || '').replace(/[\\/][^\\/]*$/, '')));
    return T('{0} gelöscht', name);
  }

  function row(r) {
    const who = (r.account != null && data.accounts[r.account]) || r.smb_user || T('unbekannt');
    const via = r.source === 'smb' ? T('im Explorer') : r.source === 'app' ? T('am Handy') : T('im Browser');
    // Rechner/IP liefert der Server nur dem Verwalter
    const pc = [r.host, r.ip && r.ip !== r.host ? (r.host ? `(${r.ip})` : r.ip) : ''].filter(Boolean).join(' ');
    const when = Util.fmtDateTime(new Date(r.at)) + (r.n > 1 && r.last - r.at >= 1000 ? ' – ' + Util.fmtDateTime(new Date(r.last)).split(' ').pop() : '');
    const restore = r.restorable ? h('button', { onclick: async e => {
      e.currentTarget.disabled = true;
      try {
        const o = await call({ op: 'restore', id: r.id });
        if (o.failed?.length) Ask.alert(T('Nicht alles zurückgeholt:') + '\n' + o.failed.join('\n'));
        else Files.toast(T('Wiederhergestellt: {0}', o.done));
        load();
      } catch (x) { Ask.alert(I18n.msg(String(x))); e.currentTarget.disabled = false; }
    } }, Util.icon('i-undo'), h('span', {}, T('Wiederherstellen'))) : null;
    return h('div', { class: 'card au-row' }, Util.icon(r.op === 'del' ? 'i-trash' : r.op === 'ren' ? 'i-pen' : 'i-fwd'),
      h('div', { class: 'grow' },
        h('b', { class: 'ell' }, what(r)),
        h('div', { class: 'hint' }, where(r.share_id, r.dir)),
        h('div', { class: 'hint' }, [who, via, pc, when].filter(Boolean).join(' · '))),
      restore);
  }

  function select(key, opts, label) {
    const s = h('select', { 'aria-label': label, onchange: () => { f[key] = s.value; load(); } }, ...opts.map(([v, t]) => h('option', { value: v }, t)));
    s.value = f[key];
    return s;
  }

  async function page() {
    const box = $('#auBody');
    box.replaceChildren(h('div', { class: 'hint' }, T('Laden …')));
    try {
      const [first, who] = await Promise.all([call({ op: 'list', filter: filter() }), call({ op: 'who' })]);
      data = first; rows = first.rows;
      const users = who.map(w => [w.account != null ? 'a:' + w.account : 's:' + w.smb, w.name || w.smb || T('unbekannt')]).sort((a, b) => a[1].localeCompare(b[1]));
      const bar = h('div', { class: 'au-filter' },
        select('share', [['', T('Alle Freigaben')], ...data.shares.map(s => [String(s.id), s.name])], T('Freigabe')),
        select('user', [['', T('Alle Benutzer')], ...users], T('Benutzer')),
        select('span', [['1', T('Heute')], ['7', T('Letzte 7 Tage')], ['30', T('Letzte 30 Tage')], ['', T('Jeder Zeitraum')]], T('Zeitraum')),
        select('op', [['', T('Alle Aktionen')], ['del', T('Gelöscht')], ['ren', T('Umbenannt')], ['move', T('Verschoben')]], T('Aktion')));
      const keep = data.admin ? h('button', { class: 'txt', onclick: setDays }, T('Aufbewahren …')) : null;
      box.replaceChildren(
        h('div', { class: 'hint' }, T('Wer in den Freigaben gelöscht, umbenannt oder verschoben hat – im Browser, am Handy und im Windows-Explorer.'), ' ', keep),
        ...[data.full === false ? fullCard() : null, bar, h('div', { id: 'auList' })].filter(Boolean));
      paint();
    } catch (e) { box.replaceChildren(h('div', { class: 'warn' }, I18n.msg(String(e)))); }
  }

  async function load() {
    try { data = await call({ op: 'list', filter: filter() }); rows = data.rows; paint(); }
    catch (e) { Ask.alert(I18n.msg(String(e))); }
  }

  async function more(b) {
    b.disabled = true;
    try {
      const d = await call({ op: 'list', filter: filter(rows[rows.length - 1].id) });
      rows = rows.concat(d.rows); Object.assign(data.accounts, d.accounts); paint();
    } catch (e) { Ask.alert(I18n.msg(String(e))); b.disabled = false; }
  }

  function paint() {
    const list = $('#auList');
    if (!list) return;
    if (!rows.length) return list.replaceChildren(Util.blank('i-log', T('Keine Einträge'), T('In diesem Zeitraum wurde nichts gelöscht, umbenannt oder verschoben.')));
    list.replaceChildren(...rows.map(row), ...(rows.length % PAGE === 0 ? [h('button', { class: 'au-more', onclick: e => more(e.currentTarget) }, T('Weitere laden'))] : []));
  }

  // Server vor 1.2.7 vom Proxmox-Script angelegt: das System verwirft beim Massenlöschen im Explorer sonst Einträge
  function fullCard() {
    const card = h('div', { class: 'card warnc au-full' },
      h('div', {}, T('Beim Löschen sehr vieler Dateien auf einmal im Explorer können Einträge fehlen. Läuft Unforget in einem eigenen Container, kann es das Systemprotokoll dafür anpassen.')),
      h('button', { onclick: async e => {
        e.currentTarget.disabled = true;
        try { await call({ op: 'full_on' }); card.remove(); Files.toast(T('Vollständiges Protokoll ist aktiv')); }
        catch (x) { Ask.alert(I18n.msg(String(x))); e.currentTarget.disabled = false; }
      } }, T('Vollständig protokollieren aktivieren')));
    return card;
  }

  async function setDays() {
    try {
      const cur = await call({ op: 'days' });
      const v = await Ask.prompt(T('Einträge wie viele Tage aufbewahren?'), String(cur.days), { hint: T('1 bis 3650 Tage. Ältere Einträge werden einmal am Tag entfernt.') });
      if (v == null) return;
      await call({ op: 'set_days', days: parseInt(v, 10) });
    } catch (e) { Ask.alert(I18n.msg(String(e))); }
  }

  return { page };
})();
