// Browser-Oberfläche des Servers: Konto (Einstellungen → Konto und Knopf unten in der Seitenleiste).
// Name ändern, Passwort ändern (altes Passwort nötig), abmelden, überall abmelden. Ein Konto je Server.
// Server: uf-server main.rs „/api/account“ (auth.rs). In der Windows-App und am Handy gibt es kein Konto.
const Account = (() => {
  const { h } = Util;
  let user = '';

  async function call(body) {
    const r = await fetch('api/account', { method: 'POST', credentials: 'same-origin', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
    if (r.status === 401) { location.href = 'login'; throw 'Bitte anmelden'; }
    const t = await r.text();
    if (!r.ok) throw t || r.statusText;
    return JSON.parse(t);
  }
  const logout = () => { location.href = 'logout'; };

  // Knopf unten in der Seitenleiste: Name, Menü mit „Konto …“ und „Abmelden“
  async function init() {
    if (!Api.server) return;
    let info;
    try { info = await call({ op: 'info' }); user = info.user; } catch { return; }
    // 0.4: Verwalter sehen „Freigaben“ und „Benutzer“; Mitglieder nur, was sie dürfen (html.srv-member blendet aus)
    App.role = info.role;
    App.smb = info.smb;
    App.me = info.id;
    document.documentElement.classList.toggle('srv-admin', info.role === 'admin');
    document.documentElement.classList.toggle('srv-member', info.role !== 'admin');
    document.querySelectorAll('#nav .srv-admin, #moreSheet .srv-admin').forEach(b => { b.hidden = info.role !== 'admin'; });
    // 1.2.7: Protokoll für jedes Konto am Server
    document.querySelectorAll('#nav .srv-any, #moreSheet .srv-any').forEach(b => { b.hidden = false; });
    tvFromHash();
    const b = document.getElementById('acctBtn');
    if (!b) return;
    b.hidden = false;
    paint();
    b.onclick = () => Util.menu(b, [
      { ic: 'i-user', label: T('Konto'), fn: () => SettingsView.open('account') },
      { ic: 'i-close', label: T('Abmelden'), fn: logout },
    ]);
  }
  function paint() {
    const b = document.getElementById('acctBtn');
    if (!b) return;
    b.querySelector('.ava').textContent = (user || '?').slice(0, 1);
    b.querySelector('.grow').textContent = user;
    b.setAttribute('aria-label', T('Konto: {0}', user));
  }

  function render(el) {
    if (!el || !Api.server) return;
    const msg = (node, text, ok) => { node.textContent = text; node.className = ok ? 'hint okc' : 'hint warn'; };
    // Name
    const name = h('input', { type: 'text', value: user, maxlength: 60, autocomplete: 'username', 'aria-label': T('Name') });
    const namePass = h('input', { type: 'password', autocomplete: 'current-password', placeholder: T('Passwort zur Bestätigung'), 'aria-label': T('Passwort zur Bestätigung') });
    const nameMsg = h('div', { class: 'hint', role: 'status' });
    const saveName = async () => {
      if (!name.value.trim() || name.value.trim() === user) return msg(nameMsg, T('Neuen Namen eingeben.'), false);
      try { user = (await call({ op: 'name', user: name.value, pass: namePass.value })).user; namePass.value = ''; paint(); msg(nameMsg, T('Name geändert.'), true); }
      catch (e) { msg(nameMsg, T(String(e)), false); }
    };
    // Passwort
    const old = h('input', { type: 'password', autocomplete: 'current-password', 'aria-label': T('Altes Passwort') });
    const p1 = h('input', { type: 'password', autocomplete: 'new-password', minlength: MIN, placeholder: T('mindestens {0} Zeichen', MIN), 'aria-label': T('Neues Passwort') });
    const p2 = h('input', { type: 'password', autocomplete: 'new-password', minlength: MIN, 'aria-label': T('Neues Passwort wiederholen') });
    const meter = strength(p1);
    const passMsg = h('div', { class: 'hint', role: 'status' });
    const savePass = async () => {
      if ([...p1.value].length < MIN) return msg(passMsg, T('Das neue Passwort braucht mindestens {0} Zeichen.', MIN), false);
      if (p1.value !== p2.value) return msg(passMsg, T('Die beiden neuen Passwörter sind verschieden.'), false);
      try { await call({ op: 'pass', old: old.value, new: p1.value }); old.value = p1.value = p2.value = ''; msg(passMsg, T('Passwort geändert. Andere Geräte wurden abgemeldet.'), true); }
      catch (e) { msg(passMsg, T(String(e)), false); }
    };
    const field = (label, input) => h('label', { class: 'field' }, h('span', { class: 'fl' }, label), input);
    el.replaceChildren(
      h('div', { class: 'hint' }, T('Dein Konto auf diesem Server. Erreichbar nur im eigenen Netz bzw. über VPN.')),
      App.smb ? h('div', { class: 'hint' }, T('Im Windows-Explorer meldest du dich mit dem Namen „{0}“ und demselben Passwort an.', App.smb)) : null,
      h('h3', {}, T('Name')),
      field(T('Name'), name), field(T('Passwort zur Bestätigung'), namePass),
      h('div', { class: 'row' }, h('button', { onclick: saveName }, T('Namen ändern')), nameMsg),
      h('h3', {}, T('Passwort ändern')),
      field(T('Altes Passwort'), old), field(T('Neues Passwort'), p1), meter, field(T('Neues Passwort wiederholen'), p2),
      h('div', { class: 'row' }, h('button', { class: 'primary', onclick: savePass }, T('Passwort ändern')), passMsg),
      tvBox(),
      h('h3', {}, T('Abmelden')),
      h('div', { class: 'row' }, h('button', { onclick: logout }, T('Abmelden')),
        h('button', { onclick: async () => { try { await call({ op: 'logout_others' }); Files.toast(T('Alle anderen Geräte sind abgemeldet.')); } catch (e) { Ask.alert(T(String(e))); } } }, T('Andere Geräte abmelden'))));
  }

  // 1.4 Fernseher anmelden: Code vom Fernseher eingeben (oder per QR: #tv=123456), Liste der Fernseher dieses Kontos
  let tvCode = '';
  const tvCall = async body => {
    const r = await fetch('api/tv', { method: 'POST', credentials: 'same-origin', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
    if (r.status === 401) { location.href = 'login'; throw 'Bitte anmelden'; }
    const t = await r.text();
    if (!r.ok) throw t || r.statusText;
    return JSON.parse(t);
  };
  function tvBox() {
    const code = h('input', { type: 'text', inputmode: 'numeric', maxlength: 7, autocomplete: 'off', value: tvCode, placeholder: '123456', 'aria-label': T('Code vom Fernseher'), class: 'tv-code' });
    const res = h('div', { class: 'hint', role: 'status' });
    const list = h('div', { class: 'tv-list' });
    const paintList = async () => {
      let v = [];
      try { v = await tvCall({ op: 'list' }); } catch { /* ältere Server: keine Liste */ }
      list.replaceChildren(...(v.length ? v.map(d => h('div', { class: 'row tv-dev' },
        h('span', { class: 'grow' }, d.name, ' · ', T('angemeldet am {0}', new Date(d.created).toLocaleDateString())),
        h('button', { onclick: async () => {
          if (!await Ask.confirm(T('Fernseher „{0}“ abmelden?', d.name), { ok: T('Abmelden') })) return;
          try { await tvCall({ op: 'remove', id: d.id }); paintList(); } catch (e) { Ask.alert(T(String(e))); }
        } }, T('Abmelden')))) : [h('div', { class: 'hint' }, T('Noch kein Fernseher angemeldet.'))]));
    };
    const go = async () => {
      const c = code.value.replace(/\D/g, '');
      if (c.length !== 6) { res.className = 'hint warn'; res.textContent = T('Den 6-stelligen Code vom Fernseher eingeben.'); return; }
      try {
        const r = await tvCall({ op: 'confirm', code: c });
        code.value = ''; tvCode = '';
        res.className = 'hint okc'; res.textContent = T('Fernseher „{0}“ ist angemeldet.', r.name);
        setTimeout(paintList, 2500);
      } catch (e) { res.className = 'hint warn'; res.textContent = T(String(e)); }
    };
    code.addEventListener('keydown', e => { if (e.key === 'Enter') go(); });
    paintList();
    if (tvCode) setTimeout(() => code.focus(), 50);
    return h('div', { id: 'tvPair' },
      h('h3', {}, T('Fernseher anmelden')),
      h('div', { class: 'hint' }, T('Unforget am Fernseher öffnen – er zeigt einen Code. Gib ihn hier ein; der Fernseher sieht dann, was dein Konto sieht.')),
      h('div', { class: 'row' }, code, h('button', { class: 'primary', onclick: go }, T('Fernseher anmelden')), res),
      list);
  }
  // QR-Code vom Fernseher: …/#tv=123456 → Konto-Einstellungen mit dem Code
  function tvFromHash() {
    const m = /^#tv=(\d{6})$/.exec(location.hash);
    if (!m) return;
    tvCode = m[1];
    history.replaceState(null, '', location.pathname + location.search);
    SettingsView.open('account');
    setTimeout(() => document.getElementById('tvPair')?.scrollIntoView({ block: 'center' }), 100);
  }

  // Mindestlänge wie am Server (uf-server auth.rs MIN_PASS)
  const MIN = 6;
  // Stärke-Anzeige unter dem neuen Passwort – nur Empfehlung: je Regel Haken oder Kreuz, Balken rot → gelb → grün
  function strength(inp) {
    const rules = [['len', T('mindestens 10 Zeichen')], ['case', T('Groß- und Kleinbuchstaben')], ['num', T('eine Zahl')], ['sym', T('ein Sonderzeichen')]];
    const items = rules.map(([k, l]) => h('li', { 'data-r': k }, h('span', { class: 'pw-ic' }), h('span', {}, l)));
    const bar = h('i'), word = h('b');
    const box = h('div', { class: 'pw' },
      h('div', { class: 'pw-bar', 'aria-hidden': 'true' }, bar),
      h('div', { class: 'hint', 'aria-live': 'polite' }, T('Stärke'), ': ', word),
      h('ul', { class: 'pw-rules' }, items),
      h('div', { class: 'hint' }, T('Empfehlung, keine Pflicht – mindestens nötig sind {0} Zeichen.', MIN)));
    const paint = () => {
      const p = inp.value;
      const r = { len: [...p].length >= 10, case: /\p{Ll}/u.test(p) && /\p{Lu}/u.test(p), num: /\d/.test(p), sym: /[^\p{L}\p{N}\s]/u.test(p) };
      const n = Object.values(r).filter(Boolean).length;
      const level = [...p].length < MIN ? 0 : Math.max(1, n);
      items.forEach(li => { const y = r[li.dataset.r]; li.className = y ? 'y' : 'n'; li.querySelector('.pw-ic').replaceChildren(Util.icon(y ? 'i-check' : 'i-close')); li.setAttribute('aria-label', li.textContent + ': ' + (y ? T('erfüllt') : T('fehlt'))); });
      bar.style.width = (p ? Math.max(8, level * 25) : 0) + '%';
      bar.className = level <= 1 ? 'lo' : level <= 3 ? 'mid' : 'hi';
      word.textContent = p ? [T('zu kurz'), T('schwach'), T('mittel'), T('gut'), T('stark')][level] : '–';
    };
    inp.addEventListener('input', paint);
    paint();
    return box;
  }

  addEventListener('DOMContentLoaded', () => setTimeout(init, 0));
  return { render, init, strength, call, MIN };
})();
