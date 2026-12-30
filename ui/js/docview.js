// 1.4: Dokumente ansehen (nur lesen) mit OpenDocument.core (MPL-2.0, ui/vendor/odr) – ersetzt den eigenen
// Office-Betrachter. Für „Dateien“ (extview.js) und „Dokumente“ (docs.js), gleich in PC-App, Handy-App und Browser.
//  - Die Bytes holt die Seite über die eigenen Adressen (Api.file, Api.fraw, ext/…), auch in Stücken (Range).
//  - Das Rechnen läuft im Worker (docworker.js), die Oberfläche bleibt bedienbar.
//  - Das HTML von odr bringt eigene Skripte, Stile und Schriften mit; es läuft in einem abgeschotteten Rahmen
//    (docframe, sandbox ohne allow-same-origin) mit eigener Sicherheitsrichtlinie – die strenge Richtlinie der App
//    bleibt, und ein Dokument kommt weder an die App noch ins Netz.
const DocView = (() => {
  const { h, fmtBytes } = Util;
  // Formate, die odr liest (PDF bleibt beim eigenen Weg mit Seitenbildern, Text beim Textbetrachter)
  const EXT = ['doc', 'docx', 'docm', 'odt', 'rtf', 'xls', 'xlsx', 'xlsm', 'ods', 'ppt', 'pptx', 'pptm', 'odp', 'odg'];
  const MAX = 300 * 1024 * 1024;
  const extOf = name => (String(name || '').match(/\.([^.\\/]+)$/)?.[1] || '').toLowerCase();
  const isDoc = name => EXT.includes(extOf(name));

  // ---------- Worker: einer für alles, nach einem Absturz ein frischer ----------
  // Der Speicher des Moduls (WASM) schrumpft nie von selbst: Ist keine Ansicht mehr offen, endet der ganze Worker.
  let w = null, seq = 0, idle = 0;
  const wait = new Map(), frames = new Map();
  const inUse = new Set(); // Ansichten, die den Worker benutzt haben
  function sweep() {
    for (const fr of frames.keys()) if (!fr.isConnected) frames.delete(fr);
    for (const b of inUse) if (!b.isConnected) inUse.delete(b);
    if (!inUse.size) kill();
  }
  function worker() {
    if (w) return w;
    w = new Worker('js/docworker.js', { type: 'module' });
    clearInterval(idle); idle = setInterval(sweep, 1000);
    w.onmessage = e => { const p = wait.get(e.data?.id); if (p) { wait.delete(e.data.id); p(e.data); } };
    w.onerror = e => { e.preventDefault?.(); kill({ error: 'load', detail: e.message }); };
    return w;
  }
  function kill(r) {
    w?.terminate(); w = null;
    clearInterval(idle);
    const all = [...wait.values()]; wait.clear();
    all.forEach(p => p(r || { error: 'broken' }));
  }
  const call = (op, x = {}) => new Promise(res => { const id = ++seq; wait.set(id, res); worker().postMessage({ id, op, ...x }); })
    .then(r => { if (r.fatal) kill(); return r; });

  // ---------- Bytes holen: ganze Antwort oder Stück für Stück (206 mit Content-Range) ----------
  async function grab(url, onProg, cache = 'default') {
    let r = await fetch(url, { credentials: 'same-origin', cache });
    if (r.status !== 200 && r.status !== 206) throw new Error((await r.text().catch(() => '')) || `HTTP ${r.status}`);
    if (r.status === 200) {
      const total = +r.headers.get('Content-Length') || 0;
      if (total > MAX) throw Object.assign(new Error('big'), { big: total });
      if (!r.body || !total) return r.arrayBuffer();
      const out = new Uint8Array(total), rd = r.body.getReader();
      let got = 0;
      for (;;) {
        const { done, value } = await rd.read();
        if (done) break;
        if (got + value.length > total) throw new Error('length');
        out.set(value, got); got += value.length; onProg(got, total);
      }
      return out.buffer;
    }
    const total = +(/\/(\d+)\s*$/.exec(r.headers.get('Content-Range') || '')?.[1]) || 0;
    if (!total) throw new Error('Content-Range');
    if (total > MAX) throw Object.assign(new Error('big'), { big: total });
    const out = new Uint8Array(total);
    let got = 0;
    for (;;) {
      const b = new Uint8Array(await r.arrayBuffer());
      if (!b.length || got + b.length > total) throw new Error('length');
      out.set(b, got); got += b.length; onProg(got, total);
      if (got >= total) return out.buffer;
      r = await fetch(url, { credentials: 'same-origin', cache, headers: { Range: `bytes=${got}-` } });
      if (r.status !== 206) throw new Error((await r.text().catch(() => '')) || `HTTP ${r.status}`);
    }
  }

  // ---------- Rahmen: docframe nimmt das HTML per Nachricht und meldet Wischen ----------
  addEventListener('message', e => {
    for (const [fr, fn] of frames) {
      if (!fr.isConnected) { frames.delete(fr); continue; }
      if (e.source === fr.contentWindow) fn(e.data || {});
    }
  });
  // fit: auf die Fensterbreite verkleinern (nicht bei Tabellen, die bleiben waagrecht scrollbar)
  function frame(html, onSwipe, fit) {
    const fr = h('iframe', { class: 'dvw-frame', sandbox: 'allow-scripts', referrerpolicy: 'no-referrer', title: T('Dokument') });
    frames.set(fr, d => {
      if (d.ufFrame === 'ready') { fr.contentWindow.postMessage({ ufHtml: html, ufFit: !!fit }, '*'); html = null; }
      else if (d.ufSwipe && onSwipe) onSwipe(d.ufSwipe > 0 ? 1 : -1);
    });
    fr.src = Api.docFrame();
    return fr;
  }

  const msgOf = (r, name) => ({
    password: T('Diese Datei ist mit einem Passwort geschützt.'),
    wrongpw: T('Das Passwort stimmt nicht.'),
    crypto: T('Diese Datei ist verschlüsselt und lässt sich hier nicht öffnen.'),
    type: T('Dieses Format kann hier nicht angezeigt werden.'),
    broken: T('„{0}“ ist beschädigt oder unvollständig und lässt sich nicht anzeigen.', name),
    load: T('Der Dokument-Betrachter konnte nicht starten.'),
  })[r.error] || T('Diese Datei lässt sich nicht anzeigen.');

  // DATE_GAP: Hinweis zu falsch angezeigten Datumswerten (Fehler in odr-core 7.18.0, siehe dateGap in docworker.js)
  const DATE_GAP = () => T('Datum und Uhrzeit können hier anders aussehen als in Excel, zum Beispiel als Zahl oder mit dem Monat zuerst.');

  /** Ansicht eines Dokuments als Element.
   *  src: { url, name } – url liefert die Datei (Range wird beachtet)
   *  opt: { hint: () => Element|null (unter Fehlermeldungen), onSwipe: dir => void (Wischen im Dokument, ±1),
   *         onShown: pw => void (pw: eingegebenes Passwort oder undefined) } */
  function mount(src, opt = {}) {
    const box = h('div', { class: 'dvw' });
    const bar = h('div', { class: 'dvw-tabs', hidden: true, role: 'tablist' });
    const note = h('div', { class: 'dvw-note', hidden: true, role: 'note' });
    const stage = h('div', { class: 'dvw-stage' });
    box.append(bar, note, stage);
    const status = (text, pct) => {
      const p = h('div', { class: 'dvw-wait' }, h('span', { class: 'spin' }), h('span', { class: 'dvw-wait-t' }, text));
      if (pct != null) p.append(h('div', { class: 'pbar' }, h('i', { style: `width:${pct}%` })));
      stage.replaceChildren(p);
    };
    const fail = (text, ...more) => stage.replaceChildren(h('div', { class: 'dvw-msg' }, h('p', {}, text), ...more, opt.hint?.() || ''));
    let buf = null, views = [], cur = -1, doc = 0, okPw;
    const alive = () => box.isConnected;

    async function show(index) {
      cur = index;
      bar.querySelectorAll('button').forEach(b => b.setAttribute('aria-selected', String(+b.dataset.i === index)));
      status(T('Wird aufbereitet …'));
      const r = await call('render', { index, doc });
      if (!alive() || cur !== index) return;
      note.hidden = !r.dateGap;
      if (r.error) return fail(msgOf(r, src.name));
      if (r.dateGap) note.textContent = DATE_GAP();
      stage.replaceChildren(frame(r.html, opt.onSwipe, views.find(v => v.index === index)?.kind !== 'sheet'));
      opt.onShown?.(okPw);
    }

    async function open(pw) {
      inUse.add(box);
      status(T('Wird aufbereitet …'));
      const r = await call('open', { bytes: buf, name: src.name, pw });
      if (!alive()) return;
      if (r.error === 'password' || r.error === 'wrongpw') return askPw(r);
      if (r.error) { buf = null; return fail(msgOf(r, src.name)); }
      buf = null;
      doc = r.doc; okPw = pw;
      views = r.views || [];
      // Tabellen: je Blatt ein Reiter; sonst (Text, Folien, Zeichnung) das ganze Dokument untereinander
      const sheets = views.filter(v => v.kind === 'sheet');
      if (sheets.length > 1) {
        bar.replaceChildren(...sheets.map(v => h('button', { role: 'tab', 'data-i': v.index, onclick: () => show(v.index) }, v.name.replace(/_/g, ' '))));
        bar.hidden = false;
      }
      const first = sheets[0] || views.find(v => v.kind === 'document') || views[0];
      if (!first) return fail(T('Das Dokument ist leer.'));
      show(first.index);
    }

    function askPw(r) {
      const inp = h('input', { type: 'password', class: 'dvw-pw', autocomplete: 'off', 'aria-label': T('Passwort') });
      const go = () => { if (inp.value) open(inp.value); };
      inp.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); e.stopPropagation(); go(); } });
      fail(msgOf(r, src.name), h('div', { class: 'dvw-pwrow' }, inp, h('button', { class: 'btn primary', onclick: go }, T('Öffnen'))));
      setTimeout(() => inp.focus(), 0);
    }

    (async () => {
      status(T('Wird geholt …'));
      try {
        let shown = 0;
        buf = await grab(src.url, (got, total) => {
          const now = performance.now();
          if (now - shown < 120 || !alive()) return;
          shown = now;
          status(T('Wird geholt … {0} von {1}', fmtBytes(got), fmtBytes(total)), Math.round(got / total * 100));
        });
      } catch (e) {
        if (!alive()) return;
        return fail(e?.big ? T('Die Datei ist zu groß zum Ansehen ({0}).', fmtBytes(e.big)) : I18n.msg(String(e?.message || e).replace(/^Error:\s*/, '')));
      }
      if (alive()) open();
    })();
    return box;
  }

  // ---------- Bearbeiten (Stufe 1: Text in docx und odt) ----------
  const EDIT_MAX = 30 * 1024 * 1024; // wie uf-core/docfile.rs
  const canEdit = name => ['docx', 'odt'].includes(extOf(name));
  const editMsg = (r, name) => ({
    noedit: T('Diese Datei lässt sich hier nicht bearbeiten.'),
    check: T('Die Prüfung vor dem Speichern ist fehlgeschlagen. Die Datei ist unverändert, deine Änderungen sind noch da. Mach die letzten rückgängig und speichere dann noch einmal.'),
    layout: T('Eine Änderung passt nicht zum Aufbau dieser Datei, zum Beispiel ein neuer Absatz in einem Formularfeld. Es wurde nichts gespeichert, deine Änderungen sind noch da. Mach die letzten rückgängig und speichere dann noch einmal.'),
    frame: T('Der Bearbeiten-Modus konnte nicht starten.'),
  })[r.error] || msgOf(r, name);

  /** Dokument zum Bearbeiten als Element.
   *  src: { url, name, pw, size } – size: Größe laut fd_stat (passt sie nicht, hat sich die Datei gerade geändert)
   *  opt: { onReady(), onChange(), onKey('save'), onFail() }
   *  → { box, dirty(), can(): {undo, redo}, undo(), redo(), only(): ''|'tracked'|'signed'|'unknown', data(): Promise<Uint8Array> } */
  function editor(src, opt = {}) {
    const box = h('div', { class: 'dvw' });
    const note = h('div', { class: 'dvw-note', hidden: true, role: 'note' });
    const stage = h('div', { class: 'dvw-stage' });
    box.append(note, stage);
    let buf = null, fr = null, st = { dirty: false, canUndo: false, canRedo: false }, only = '', n = 0, up = false, refAt = 0;
    const asks = new Map(), alive = () => box.isConnected;
    const wait = text => stage.replaceChildren(h('div', { class: 'dvw-wait' }, h('span', { class: 'spin' }), h('span', { class: 'dvw-wait-t' }, text)));
    const fail = text => { if (alive()) { stage.replaceChildren(h('div', { class: 'dvw-msg' }, h('p', {}, text))); opt.onFail?.(); } };
    // Befehl an das Dokument im Rahmen; ohne Antwort nach 20 s ein Fehler statt ewigem Warten
    const ask = (name, args = []) => new Promise((res, rej) => {
      if (!fr?.contentWindow) return rej(new Error('frame'));
      const id = ++n, t = setTimeout(() => { asks.delete(id); rej(new Error('timeout')); }, 20000);
      asks.set(id, d => { clearTimeout(t); asks.delete(id); d.error ? rej(new Error(d.error.message || String(d.error))) : res(d.value); });
      fr.contentWindow.postMessage({ id, call: name, args }, '*');
    });
    const refused = () => { if (Date.now() - refAt > 4000) { refAt = Date.now(); Files.toast(T('Das lässt sich hier nicht ändern.')); } };
    function onMsg(d) {
      if (d.ufKey === 'save') return opt.onKey?.('save');
      if (d.ufRefused) return refused();
      if (typeof d !== 'string') return;
      let m; try { m = JSON.parse(d); } catch { return; }
      const x = m.detail || {};
      if (m.type === 'answer') asks.get(x.id)?.(x);
      else if (m.type === 'ready' && !up) {
        up = true;
        ask('editing.enable').then(ok => { if (!ok) throw new Error('enable'); if (alive()) opt.onReady?.(); }).catch(() => fail(editMsg({ error: 'frame' })));
      } else if (m.type === 'editChange') { st = x; opt.onChange?.(); }
      else if (m.type === 'editRefused') refused();
    }
    (async () => {
      wait(T('Wird geholt …'));
      try { buf = await grab(src.url, () => {}, 'no-store'); }
      catch (e) { return fail(I18n.msg(String(e?.message || e))); }
      if (!alive()) return;
      if (src.size != null && buf.byteLength !== src.size) return fail(T('Die Datei wurde inzwischen geändert.'));
      inUse.add(box);
      wait(T('Wird aufbereitet …'));
      const r = await call('edit', { bytes: buf, name: src.name, pw: src.pw, origin: location.origin });
      if (!alive()) return;
      if (r.error) return fail(editMsg(r, src.name));
      only = r.only;
      if (only) {
        note.textContent = only === 'signed' ? T('Diese Datei ist digital unterschrieben. Änderungen werden als Kopie ohne Unterschrift gespeichert, das Original bleibt.')
          : only === 'tracked' ? T('In dieser Datei werden Änderungen nachverfolgt. Deine Änderungen werden nicht mitgeschrieben, darum wird als Kopie gespeichert.')
          : T('Diese Datei ließ sich nicht ganz prüfen, darum wird als Kopie gespeichert.');
        note.hidden = false;
      }
      let html = r.html;
      const hold = r.hold;
      fr = h('iframe', { class: 'dvw-frame', sandbox: 'allow-scripts', referrerpolicy: 'no-referrer', title: T('Dokument') });
      frames.set(fr, d => { if (d.ufFrame === 'ready' && html != null) { fr.contentWindow.postMessage({ ufHtml: html, ufHold: hold }, '*'); html = null; } else onMsg(d); });
      fr.src = Api.editFrame();
      stage.replaceChildren(fr);
      setTimeout(() => { if (!up) fail(editMsg({ error: 'frame' })); }, 30000);
    })();
    return {
      box, dirty: () => !!st.dirty, can: () => ({ undo: !!st.canUndo, redo: !!st.canRedo }), only: () => only,
      undo: () => ask('editing.undo').catch(() => {}), redo: () => ask('editing.redo').catch(() => {}),
      async data() {
        const ops = await ask('editing.getOperations');
        const r = await call('build', { bytes: buf, name: src.name, pw: src.pw, ops });
        if (r.error) { Api.log?.('docview', 'Speichern: ' + (r.detail || r.error)); throw new Error(editMsg(r, src.name)); }
        if (r.bytes.length > EDIT_MAX) throw new Error(T('Die Datei ist zu groß zum Bearbeiten ({0}).', fmtBytes(r.bytes.length)));
        return r.bytes;
      },
    };
  }
  /// für fd_save (Befehle nehmen nur Text)
  const b64 = bytes => new Promise((res, rej) => { const f = new FileReader(); f.onload = () => res(f.result.slice(f.result.indexOf(',') + 1)); f.onerror = () => rej(f.error); f.readAsDataURL(new Blob([bytes])); });

  return { isDoc, extOf, mount, EXT, canEdit, editor, b64, EDIT_MAX };
})();
