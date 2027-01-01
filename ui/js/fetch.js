// 1.6 Zeichen „Neue Fotos holen“ im Kopf von „Fotos“ (A3.10, A3.11): dreht sich, solange geholt bzw. gesendet wird,
// danach steht kurz da, was herauskam. PC/Server bitten die eigenen Handys (Rust: sync_fetch in live.rs), die
// Handy-App gleicht selbst ab (sync_now). Sichtbar nur, wenn ein eigenes Gerät verbunden ist.
const Fetch = (() => {
  const { h } = Util;
  const phoneApp = () => App.mobile && !Api.server;
  const sleep = ms => new Promise(r => setTimeout(r, ms));
  const btn = () => document.getElementById('tlSync');
  let busy = false, last = null, wake = null;

  const say = (text, kind) => Files.toast(h('span', { class: 'fetch-msg', role: 'status' }, kind ? Util.icon(kind === 'ok' ? 'i-check' : 'i-warn') : null, h('span', {}, text)));
  const label = () => {
    const b = btn();
    if (!b) return;
    b.title = busy ? T('Holt neue Fotos …') : phoneApp() ? T('Jetzt abgleichen') : T('Neue Fotos vom Handy holen');
    if (busy && phoneApp()) b.title = T('Gleicht ab …');
    b.setAttribute('aria-label', b.title);
    b.setAttribute('aria-busy', String(busy));
    b.classList.toggle('busy', busy);
  };

  /// Warum das Handy gerade nicht sendet
  const why = r => ({
    paused: T('Sichern ist am Handy angehalten'),
    nowifi: T('Handy wartet aufs WLAN'),
    charging: T('Handy sendet nur beim Laden'),
    target: T('Sicherungsziel nicht gefunden – Laufwerk verbunden?'),
    bglimit: T('Android hat das Sichern kurz angehalten – geht von selbst weiter'),
    notarget: T('Noch kein Ordner für Handyfotos gewählt – siehe „Handys“'),
    nothing: T('Vom Handy ist noch nichts zum Sichern ausgewählt'),
  })[r] || T('Übertragung unterbrochen – geht von selbst weiter');
  const left = (n, where) => n === 1 ? T('1 Foto ausgelassen – siehe „{0}“', where) : T('{0} Fotos ausgelassen – siehe „{1}“', n.toLocaleString(Util.locale()), where);
  const news = n => n === 1 ? T('1 neues Foto') : T('{0} neue Fotos', n.toLocaleString(Util.locale()));

  /// Ergebnis für PC/Server als [Text, Art]
  function result(phones) {
    const got = phones.reduce((s, p) => s + p.got, 0), many = phones.length > 1;
    const off = phones.filter(p => p.state === 'offline'), wait = phones.filter(p => p.state === 'waiting');
    if (!got && off.length === phones.length) return [many ? T('Kein Handy verbunden. Bitte Unforget am Handy öffnen.') : T('Handy nicht verbunden. Bitte Unforget am Handy öffnen.'), 'warn'];
    const skip = phones.filter(p => p.state === 'done').reduce((s, p) => s + (p.skipped || 0), 0);
    const bad = [
      ...(skip ? [left(skip, T('Handys'))] : []),
      ...wait.map(p => many ? `${p.name}: ${why(p.reason)}` : why(p.reason)),
      ...(!off.length ? [] : [many ? T('Nicht verbunden: {0}. Bitte Unforget am Handy öffnen.', off.map(p => p.name).join(', ')) : T('Handy nicht verbunden. Bitte Unforget am Handy öffnen.')]),
    ];
    if (!bad.length) return [got ? news(got) : T('Alles aktuell'), 'ok'];
    return [[got ? news(got) : many && phones.length > wait.length + off.length ? T('Keine neuen Fotos') : null, ...bad].filter(Boolean).join(' · '), wait.length || skip || !many ? 'warn' : got ? 'ok' : null];
  }

  async function fromPhones() {
    let r = await Api.invoke('sync_fetch', {});
    if (!r.phones.length) { refresh(); return [T('Kein Handy verbunden. Bitte Unforget am Handy öffnen.'), 'warn']; }
    while (r.phones.some(p => p.state === 'asking' || p.state === 'running')) {
      await sleep(700);
      r = await Api.invoke('sync_fetch', { at: r.at });
    }
    // „3 neue Fotos“ erst, wenn sie auch in der Zeitleiste stehen (höchstens 10 s, z. B. bei offener Suche)
    if (r.phones.some(p => p.got)) {
      for (let i = 0; i < 40 && r.unread; i++) { await sleep(250); r = await Api.invoke('sync_fetch', { at: r.at }); }
      // von einem anderen Nachladen überholt: noch einmal
      for (let i = 0; i < 5 && !await Timeline.reload(); i++) await sleep(100);
    }
    return result(r.phones);
  }

  async function toPc() {
    let r, photos = 0, files = 0;
    // es läuft schon einer: auf dessen Ende warten und danach noch einen – der laufende kennt das eben gemachte Foto nicht
    for (let i = 0; i < 2; i++) {
      try { r = await Api.invoke('sync_now'); break; } catch (e) {
        if (!/laeuft schon/.test(String(e))) throw e;
        const old = (await Api.invoke('sync_state')).last?.at;
        for (;;) {
          await Promise.race([sleep(3000), new Promise(res => { wake = res; })]);
          const s = await Api.invoke('sync_state');
          r = s.last;
          if (r?.at !== old || !s.busy) break;
        }
        if (!i && r?.ok) { photos = r.report.photos; files = r.report.files; }
      }
    }
    if (!r?.ok) return [/^(PC nicht erreichbar|Adresse des PCs)/.test(r?.error || '') ? T('PC nicht erreicht – ist das Handy im selben WLAN und der PC an?') : T('Nicht erreicht: {0}', T(r?.error || '')), 'warn'];
    const x = r.report, n = photos + files + x.photos + x.files, sent = !n ? null : files + x.files ? n === 1 ? T('1 neue Datei gesendet') : T('{0} neue Dateien gesendet', n.toLocaleString(Util.locale()))
      : n === 1 ? T('1 neues Foto gesendet') : T('{0} neue Fotos gesendet', n.toLocaleString(Util.locale()));
    const reason = x.waiting === 'nowifi' ? T('Wartet aufs WLAN (Nur im WLAN)') : x.waiting === 'charging' || x.folders === 'charging' ? T('Sendet nur beim Laden')
      : x.waiting === 'target' ? why('target') : x.stopped || x.photos_left ? why() : null;
    const skip = (x.skipped || 0) + (x.skipped_before || 0);
    if (!reason && skip) return [[sent, left(skip, T('Sichern'))].filter(Boolean).join(' · '), 'warn'];
    if (reason) return [[sent, reason].filter(Boolean).join(' · '), 'warn'];
    if (!n && x.folders === 'setup' && !App.settings.syncSetupDone) return [T('Noch nichts zum Sichern ausgewählt – siehe „Sichern“'), 'warn'];
    return [sent || T('Alles aktuell'), 'ok'];
  }

  async function run() {
    if (busy) return;
    busy = true;
    label();
    try {
      say(...await (phoneApp() ? toPc() : fromPhones()));
    } catch (e) {
      say(T(String(e?.message || e)), 'warn');
    }
    busy = false;
    label();
  }

  /// Knopf zeigen, sobald ein eigenes Gerät verbunden ist
  async function refresh() {
    const s = await Api.invoke('sync_state').catch(() => null);
    if (!s || !btn()) return;
    const role = phoneApp() ? 'pc' : 'phone';
    btn().hidden = !s.peers.some(p => p.role === role && p.owner !== 'other');
  }

  function init() {
    btn().onclick = run;
    label();
    refresh();
    const soon = Util.throttle(refresh, 1000);
    Api.listen('sync-changed', () => { wake?.(); soon(); });
  }
  return { init, run, label, result };
})();
