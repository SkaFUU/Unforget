// Fortschritt des Sicherns Handy -> PC/Server, durchgehend über alle Läufe (Rust: uf-app transfer.rs).
// EIN Text, überall derselbe (docs/konzept-bedienung.md, Abschnitt 5):
//   1. „Übertragung läuft: x von y · noch ca. … min“
//   2. „PC liest ein: x von y“ (am PC: „Liest ein: x von y“)
//   3. „Unterbrochen (Grund) – geht beim nächsten Abgleich weiter, noch x offen“
//   4. „Fertig – alles gesichert“
// „Fertig“ steht erst, wenn nichts mehr offen ist: keine Datei aus Fotosicherung, Regeln und Übertragungen, und der
// PC hat alles Empfangene eingelesen. Gezeigt wird an vier Stellen aus dieser einen Quelle: Statuszeile der
// Seitenleiste, Karte in „Handys“ (PC/Server), Reiter „Sichern“ und Zeile in „Fotos“ (Handy).
const Transfer = (() => {
  const { h } = Util;
  let data = null, timer = 0, busy = false;
  const nf = x => (x || 0).toLocaleString(Util.locale());
  const dur = s => s < 90 ? T('{0} s', Math.max(1, Math.round(s))) : s < 5400 ? T('{0} min', Math.round(s / 60)) : T('{0} h', (s / 3600).toFixed(1).replace('.', I18n.lang === 'en' ? '.' : ','));
  const why = r => ({ screen: T('Bildschirm aus'), charging: T('kein Ladekabel'), wifi: T('WLAN') })[r] || T('Verbindung');
  // meldet sich das Handy so lange nicht, gilt die Übertragung als unterbrochen (App zu, außer Reichweite)
  const STALE = 90 * 1000;

  /// Text und Anteil für einen Stand.
  /// o.idx = Einlese-Stand des PCs { running, done, total }, o.phone = Sicht des Handys („PC liest ein“),
  /// o.open = offene Dateien aus Regeln, o.jobs = offene Übertragungen, o.down = davon PC -> Handy.
  /// Ein Stand mit tx.all (Handy ab 0.3) zählt Fotos, Regeln und Übertragungen zum PC schon selbst – dann rechnet der PC
  /// nichts mehr dazu (vorher wurden offene Regel-Dateien doppelt gezählt). Ältere Handys: wie bisher.
  function describe(tx, idx, now, o = {}) {
    const all = !!tx?.all;
    const open = all ? 0 : (o.open || 0), jobs = all ? (o.down || 0) : (o.jobs || 0);
    let st = tx?.state;
    if (st === 'running' && now - tx.at > STALE) st = 'interrupted';
    const pct = tx?.total ? tx.sent / tx.total : 0;
    if (st === 'running') {
      return { busy: true, pct, text: (tx.total ? T('Übertragung läuft: {0} von {1}', nf(tx.sent), nf(tx.total)) : T('Übertragung läuft'))
        + (tx.eta ? ' · ' + T('noch ca. {0}', dur(tx.eta)) : '') + (tx.indexing ? ' · ' + T('Handy liest noch ein') : '') };
    }
    // ehrlich sagen, worauf gewartet wird (0.3.0): Anhalten, Zeitlimit von Android (mit Uhrzeit), WLAN
    if (st === 'waiting' && tx.reason === 'paused') {
      return { warn: true, pct, text: T('Angehalten – unter „Sichern“ wieder einschalten, noch {0} offen', nf(tx.open + open)) };
    }
    if (st === 'waiting' && tx.reason === 'bglimit') {
      const at = tx.until ? new Date(tx.until).toLocaleTimeString(Util.locale(), { hour: '2-digit', minute: '2-digit' }) : null;
      return { warn: true, pct, text: at ? T('Pausiert (Zeitlimit von Android) – geht um {0} weiter, noch {1} offen', at, nf(tx.open + open))
        : T('Pausiert (Zeitlimit von Android) – geht später weiter, noch {0} offen', nf(tx.open + open)) };
    }
    if (st === 'waiting' && tx.reason === 'nowifi') {
      return { wait: true, pct, text: T('Wartet aufs WLAN (Nur im WLAN), noch {0} offen', nf(tx.open + open)) };
    }
    // 1.2.2: Sicherungsziel am PC/Server nicht gefunden – Dateien pausiert, bis es wieder da ist
    if (st === 'waiting' && tx.reason === 'target') {
      const srv = o.phone && App.settings?.syncPcKind === 'server';
      return { warn: true, pct, text: !o.phone ? T('Pausiert – Sicherungsziel nicht gefunden (Laufwerk verbunden?)')
        : srv ? T('Pausiert – Sicherungsziel am Server nicht gefunden. Geht weiter, sobald es wieder da ist.')
          : T('Pausiert – Sicherungsziel am PC nicht gefunden (Laufwerk verbunden?). Geht weiter, sobald es wieder da ist.') };
    }
    if (st === 'interrupted' || st === 'waiting') {
      return { warn: true, pct, text: T('Unterbrochen ({0}) – geht beim nächsten Abgleich weiter, noch {1} offen', why(st === 'waiting' ? 'charging' : tx.reason), nf(tx.open + open)) };
    }
    if (open || jobs) {
      return { wait: true, pct: 0, text: open ? T('Noch {0} offen – geht beim nächsten Abgleich weiter', nf(open)) : T('{0} Übertragungen warten auf den nächsten Abgleich', nf(jobs)) };
    }
    if (idx?.running && idx.total) return { busy: true, pct: idx.done / idx.total, text: o.phone ? T('PC liest ein: {0} von {1}', nf(idx.done), nf(idx.total)) : T('Liest ein: {0} von {1}', nf(idx.done), nf(idx.total)) };
    if (idx?.running) return { busy: true, pct: 0, text: o.phone ? T('PC liest ein …') : T('Liest ein …') };
    if (tx && now - tx.at < 6 * 3600 * 1000) return { ok: true, pct: 1, text: T('Fertig – alles gesichert') };
    return null;
  }

  const bar = d => h('div', { class: 'pbar' + (d.warn ? ' warn' : '') }, h('i', { style: `width:${Math.round(100 * Math.min(1, d.pct || 0))}%` }));

  let again = false;
  async function load() {
    if (busy) { again = true; return; }
    busy = true;
    try { data = await Api.invoke('sync_transfer'); } catch { data = null; }
    busy = false;
    render();
    if (again) { again = false; soon(); }
  }
  // höchstens alle 0,7 s neu laden – nicht bei jedem Ereignis neu warten (sonst stünde die Anzeige still, solange
  // die Dateien schneller als alle 0,7 s kommen)
  const soon = () => { if (!timer) timer = setTimeout(() => { timer = 0; load(); }, 700); };

  /// Handy: eigener Stand (für „Fotos“ und „Sichern“)
  function mine() {
    if (!data) return null;
    return describe(data.me, data.pc, data.now || Date.now(), { phone: true });
  }
  /// PC/Server: Stand eines Handys (Ansicht „Handys“ und Statuszeile)
  function forDevice(dev) {
    const x = data?.devices?.[dev];
    return x ? describe(x.tx, data.index, data.now || Date.now(), { open: x.rulesOpen, jobs: x.jobsOpen, down: x.downOpen }) : null;
  }
  /// PC/Server: Unforget am Handy gerade offen?
  const live = dev => !!data?.devices?.[dev]?.live;

  function render() {
    if (!data) return;
    const now = data.now || Date.now();
    if (App.mobile && !Api.server) {
      const d = mine();
      // Punkt am Reiter „Sichern“: etwas läuft oder ist offen
      for (const dot of document.querySelectorAll('#nav [data-view="backup"] .nav-dot, #tlBackup .nav-dot')) dot.hidden = !(d && (d.busy || d.warn || d.wait));
      const el = document.getElementById('txBar');
      if (el) {
        // in „Fotos“ nur während/nach einer Unterbrechung und kurz nach „Fertig“
        // („Fertig“ nur, wenn auch wirklich etwas übertragen wurde – nicht nach einem Abgleich ohne Auswahl)
        const show = d && (d.ok ? (data.me?.sent || 0) > 0 && now - (data.me?.at || 0) < 60 * 1000 : true);
        el.hidden = !show;
        if (show) el.replaceChildren(h('div', { class: 'note' + (d.warn ? ' warn' : d.ok ? ' plain' : ''), role: 'status', onclick: () => App.show('backup') },
          d.ok ? Util.icon('i-check') : null,
          h('div', { class: 'grow' }, h('b', {}, d.text), d.ok ? null : bar(d), d.busy ? h('div', { class: 'hint' }, T('Unforget offen lassen, bis die Übertragung fertig ist.')) : null)));
      }
      document.dispatchEvent(new CustomEvent('transfer-changed'));
      return;
    }
    const el = document.getElementById('txStatus');
    if (!el) return;
    const rows = Object.keys(data.devices || {}).map(dev => [data.devices[dev].name, forDevice(dev)]).filter(r => r[1] && !r[1].ok);
    el.hidden = !rows.length;
    const kids = rows.map(([name, d]) => h('div', { class: 'tx-row' + (d.warn ? ' warn' : '') },
      h('div', { class: 'tx-text' }, h('b', {}, name), ' · ' + d.text), d.busy || d.warn ? bar(d) : null));
    // nur ändern, was sich geändert hat: gleicher Text -> nur den Balken nachführen (kein Neuaufbau, kein Flackern)
    const same = el.children.length === kids.length && kids.every((k, i) => el.children[i].querySelector('.tx-text')?.outerHTML === k.querySelector('.tx-text')?.outerHTML
      && !!el.children[i].querySelector('.pbar') === !!k.querySelector('.pbar'));
    if (same) kids.forEach((k, i) => { const ob = el.children[i].querySelector('.pbar i'), nb = k.querySelector('.pbar i'); if (ob && nb && ob.style.width !== nb.style.width) ob.style.width = nb.style.width; });
    else el.replaceChildren(...kids);
    // Statuszeile: „Alles gesichert und eingelesen“ nur, wenn auch nichts übertragen wird
    document.getElementById('statusBox')?.classList.toggle('tx-busy', rows.length > 0);
    document.dispatchEvent(new CustomEvent('transfer-changed'));
  }

  function init() {
    Api.listen('sync-transfer', soon);
    Api.listen('index-progress', soon);
    Api.listen('sync-folders', soon);
    // Dateien aus Regeln/Übertragungen: [i, n]; null = fertig (Handy)
    Api.listen('sync-files', soon);
    // veraltete Stände (Handy meldet sich nicht mehr) regelmäßig neu bewerten
    setInterval(load, 30 * 1000);
    if (App.mobile && !Api.server) {
      const vis = () => Api.invoke('sync_visible', { on: !document.hidden }).catch(() => {});
      document.addEventListener('visibilitychange', vis);
      vis();
    }
    load();
  }
  return { init, describe, load, forDevice, mine, live };
})();
