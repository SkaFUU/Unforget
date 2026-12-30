// Einzige Bruecke zur Logik (Rust). Die Oberflaeche ruft nur diese Funktionen auf.
// Zwei Huellen (0.3.0): Tauri (PC, Handy) und unforget-server (Browser). Beide verstehen dieselben Befehle:
// Tauri ueber den Befehl „uf“ (Name + Argumente), der Server ueber POST /api/<Befehl>; Ereignisse kommen bei Tauri
// als Event, im Browser ueber /api/events (Server-Sent Events).
const Api = (() => {
  // 1.2.1: Tauri spielt __TAURI__ auch in Fenster mit fremder Adresse ein (Server-Fenster der PC-App); dort gilt
  // nur der Server-Weg. Eigene Seite der App: tauri.localhost (Windows, Android) bzw. tauri:// (andere Systeme).
  const tauri = (location.hostname === 'tauri.localhost' || location.protocol === 'tauri:') ? window.__TAURI__ : null;
  const server = !tauri;
  // Befehle, die es nur mit Tauri gibt (Fenster, Updater)
  const NATIVE = new Set(['update_check', 'update_install', 'share_files', 'tray_status', 'bg_apply', 'quit_ready', 'quit_ack', 'quit_srv', 'autostart_get', 'autostart_set', 'test_build']);
  let invoke, listen;
  // Verbindung zum Server (nur Browser): Hinweisband oben, solange er nicht antwortet (M06), bzw. nach einem Update
  // „Neue Version – neu laden“ (M05). Ein Band, kein Fenster: die Seite bleibt bedienbar.
  const Conn = (() => {
    let down = false, ping = null, el = null;
    const tt = s => typeof T === 'function' ? T(s) : s;
    const band = (cls, text, btn) => {
      el?.remove();
      el = document.createElement('div');
      el.id = 'connNote'; el.className = 'conn-note ' + cls; el.setAttribute('role', 'status');
      const s = document.createElement('span'); s.textContent = text; el.append(s);
      if (btn) { const b = document.createElement('button'); b.textContent = btn[0]; b.onclick = btn[1]; el.append(b); }
      document.body.append(el);
    };
    return {
      isDown: () => down,
      down() {
        // 0.4.3: beim Server-Update ist der Neustart erwartet – das Fenster „Wird aktualisiert …“ sagt es schon
        if (down || document.getElementById('updProgress')) return;
        down = true;
        band('warn', tt('Server nicht erreichbar – Unforget versucht es weiter. Angezeigtes kann veraltet sein.'));
        ping = setInterval(() => invoke('app_version').catch(() => {}), 5000);
      },
      up() {
        if (!down) return;
        down = false; clearInterval(ping); ping = null;
        if (el?.classList.contains('warn')) { el.remove(); el = null; }
      },
      newVersion() {
        if (el?.classList.contains('newver')) return;
        band('newver', tt('Der Server wurde aktualisiert.'), [tt('Neu laden'), () => location.reload()]);
      },
    };
  })();
  // Argumentfehler aus Rust („Argumente: invalid type: null …“) sind Programmfehler, keine Meldung für Menschen (M22):
  // ins Protokoll, angezeigt wird ein verständlicher Satz
  const plain = (cmd, e) => {
    const m = String(e);
    if (/^Argumente:|invalid type:|missing field|unknown variant/.test(m)) {
      invoke('ui_log', { msg: `Argumentfehler ${cmd}: ${m}` }).catch(() => {});
      return typeof T === 'function' ? T('Das ging gerade nicht – bitte noch einmal versuchen.') : m;
    }
    return e;
  };
  if (!server) {
    const raw = (cmd, args) => NATIVE.has(cmd) ? tauri.core.invoke(cmd, args) : tauri.core.invoke('uf', { cmd, args: args || {} });
    invoke = (cmd, args) => raw(cmd, args).catch(e => { throw plain(cmd, e); });
    listen = (ev, fn) => tauri.event.listen(ev, e => fn(e.payload));
  } else {
    // Server: Stand (Version + Build) der ersten Antwort merken; ändert er sich, wurde der Server aktualisiert (M05).
    // Netzfehler: Hinweis „Server nicht erreichbar“, bis wieder eine Antwort kommt (M06).
    let build = null;
    // A3: Mitglieder bekommen vom Server die Liste ihrer Befehle (/api/account info „cmds“, Verwalter: keine Liste =
    // alles). Andere Befehle (Hintergrund-Abfragen wie Einlese-Stand, Bibliotheksordner) gar nicht erst schicken –
    // gleiche Meldung wie der Server, aber kein HTTP 400 in der Konsole. Der Server prüft trotzdem jeden Aufruf.
    let cmds = null;
    const allowed = () => {
      if (!cmds) cmds = fetch('api/account', { method: 'POST', credentials: 'same-origin', headers: { 'content-type': 'application/json' }, body: '{"op":"info"}' })
        .then(r => { if (!r.ok) { cmds = null; return null; } return r.json(); }).then(i => Array.isArray(i?.cmds) ? new Set(i.cmds) : null)
        .catch(() => { cmds = null; return null; });
      return cmds;
    };
    invoke = async (cmd, args) => {
      const ok = await allowed();
      if (ok && !ok.has(cmd)) throw typeof T === 'function' ? T('Das darf nur ein Verwalter.') : 'Das darf nur ein Verwalter.';
      let r;
      try {
        r = await fetch('api/' + encodeURIComponent(cmd), {
          method: 'POST', credentials: 'same-origin', headers: { 'content-type': 'application/json' }, body: JSON.stringify(args || {}),
        });
      } catch (e) { Conn.down(); throw typeof T === 'function' ? T('Server nicht erreichbar.') : 'Server nicht erreichbar.'; }
      Conn.up();
      const b = r.headers.get('x-uf-build');
      if (b) { if (build && b !== build) Conn.newVersion(); build = build || b; }
      if (r.status === 401) { location.href = 'login'; throw 'Bitte anmelden'; }
      const t = await r.text();
      if (!r.ok) throw plain(cmd, t || r.statusText);
      return t ? JSON.parse(t) : null;
    };
    // ein gemeinsamer Ereignis-Strom; je Name die Empfaenger
    const subs = new Map();
    // 1.2.6 A2: Der Browser hält je Server nur 6 Verbindungen; jeder offene Strom belegt eine. Darum:
    // – versteckte Tabs schließen ihren Strom (nach kurzer Gnadenfrist) und öffnen ihn beim Wiedersichtbarwerden,
    // – ein endgültig geschlossener Strom (401, 502/503 beim Neustart) wird selbst neu geöffnet (Backoff 1–30 s,
    //   vorher Sitzung/Version prüfen: 401 → Anmeldung),
    // – Wachhund: der Server schickt alle 20 s „_ping“; 45 s Stille (Ruhezustand, tote Verbindung) → neu öffnen,
    // – nach jedem Wiederöffnen Abgleich: verpasste Ereignisse einmal ohne Inhalt auslösen.
    const RESYNC = ['library-changed', 'libraries-changed', 'sync-changed', 'phone-list', 'files-changed', 'people-busy'];
    let es = null, started = false, ever = false, last = 0, wd = null, retry = 0, retryT = null, hideT = null;
    const fire = (ev, p) => { for (const fn of subs.get(ev) || []) { try { fn(p); } catch (err) { console.error(err); } } };
    const close = () => {
      es?.close(); es = null;
      clearInterval(wd); wd = null; clearTimeout(retryT); retryT = null;
    };
    const again = () => {
      clearTimeout(retryT);
      const ms = Math.min(30000, 1000 * 2 ** retry++);
      retryT = setTimeout(async () => {
        retryT = null;
        if (document.hidden || es) return;
        try { await invoke('app_version'); } catch { return again(); }
        open();
      }, ms);
    };
    const open = () => {
      if (!started || es || document.hidden) return;
      const me = es = new EventSource('api/events', { withCredentials: true });
      last = Date.now();
      me.onopen = () => {
        if (es !== me) return;
        retry = 0; last = Date.now();
        if (Conn.isDown()) invoke('app_version').catch(() => {});
        if (ever) RESYNC.forEach(ev => fire(ev, null));
        ever = true;
      };
      me.onerror = () => {
        if (es !== me) return;
        Conn.down();
        // CONNECTING: der Browser versucht es selbst weiter; CLOSED: er gibt auf – dann selbst
        if (me.readyState === EventSource.CLOSED) { close(); again(); }
      };
      me.onmessage = m => {
        if (es !== me) return;
        last = Date.now();
        let e; try { e = JSON.parse(m.data); } catch { return; }
        if (e.event !== '_ping') fire(e.event, e.payload);
      };
      wd = setInterval(() => {
        if (es === me && Date.now() - last > 45000) { close(); Conn.down(); open(); }
      }, 5000);
    };
    const shown = () => { clearTimeout(hideT); hideT = null; if (!document.hidden) open(); };
    document.addEventListener('visibilitychange', () => {
      if (!document.hidden) return shown();
      // kurzer Tab-Wechsel: Strom behalten (kein unnötiger Abgleich)
      if (!hideT) hideT = setTimeout(() => { hideT = null; if (document.hidden) close(); }, 15000);
    });
    addEventListener('pagehide', () => { clearTimeout(hideT); hideT = null; close(); });
    addEventListener('pageshow', shown);
    listen = (ev, fn) => {
      if (!subs.has(ev)) subs.set(ev, new Set());
      subs.get(ev).add(fn);
      if (!started) { started = true; open(); }
      return Promise.resolve(() => subs.get(ev).delete(fn));
    };
  }
  // Eigenes Protokoll fuer Bilder/Videos: Windows und Android ueber http://uf.localhost, sonst uf://localhost;
  // im Browser (Server) unter /uf/
  const base = server ? 'uf/' : /Windows|Android/i.test(navigator.userAgent) ? 'http://uf.localhost/' : 'uf://localhost/';
  const log = (...a) => server && Conn.isDown() ? Promise.resolve() : invoke('ui_log', { msg: a.map(x => typeof x === 'string' ? x : JSON.stringify(x)).join(' ') }).catch(() => {});
  addEventListener('error', e => log('Fehler:', e.message, `${e.filename}:${e.lineno}`));
  addEventListener('unhandledrejection', e => log('Fehler (Promise):', String(e.reason)));
  // nach dem Bearbeiten (Drehen, Zuschneiden) neue Adresse, sonst zeigt die WebView das zwischengespeicherte Bild
  const ver = new Map();
  const v = id => ver.has(id) ? `?v=${ver.get(id)}` : '';
  return {
    invoke, listen, log,
    /// Browser-Oberflaeche des Servers (keine Fenster-/Explorer-Funktionen)
    server,
    /// Windows-App (eigenes Fenster, Symbol in der Taskleiste, Autostart) – nicht Handy, nicht Browser
    desktop: !server && !/Android/i.test(navigator.userAgent),
    /// 0.4: was dieses Geraet kann – Knoepfe ohne Funktion gar nicht erst zeigen (statt „Auf diesem System nicht möglich“).
    /// open = Datei mit anderer App öffnen, reveal = im Explorer zeigen, clipboard = Dateien in die Zwischenablage,
    /// share = Teilen-Menü (Handy). Browser am Server: nichts davon (dort öffnet ein neuer Tab).
    can: (() => { const android = !server && /Android/i.test(navigator.userAgent), win = !server && !android;
      // fullscreen: Video-Vollbild über die App (die Android-WebView kann kein Element-Vollbild, 0.4.4)
      // printNative: Drucken über den Druckdienst von Android (die WebView kann kein window.print, 1.2 P13)
      // 1.2.12: Server-Ansicht in der PC-App kopiert über die App (Einmal-Schlüssel, siehe Files.clipboard)
      return { open: win || android, reveal: win, clipboard: win || (server && window.__ufWinApp === 1), share: android, fullscreen: android, printNative: android }; })(),
    bump: id => ver.set(id, Date.now()),
    thumb: id => `${base}thumb/${id}${v(id)}`,
    view: id => `${base}view/${id}${v(id)}`,
    file: id => `${base}file/${id}${v(id)}`,
    // bewegtes Foto: das Video dazu
    motion: id => `${base}motion/${id}${v(id)}`,
    page: (id, n) => `${base}page/${id}/${n}${v(id)}`,
    // 0.4: Vorschaubild einer beliebigen Bild-/Videodatei in „Dateien“ (Pfad; Rechte prüft der Kern)
    fthumb: (path, mtime) => `${base}fthumb?p=${encodeURIComponent(path)}${mtime ? `&t=${mtime}` : ''}`,
    // 0.4: Vorschaubild einer Datei am Handy (Handy als Speicherort am PC/Server, über die Kopplung)
    pthumb: (dev, path, mtime) => `${base}pthumb?d=${encodeURIComponent(dev)}&p=${encodeURIComponent(path)}&t=${mtime || ''}`,
    // 0.4 Ansehen aus „Dateien“, egal wo die Datei liegt (Pfad wie in „Dateien“: lokal, „smb:…“, „@pc:…“, „@ph:…“):
    // Vorschaubild, Bild für die Ansicht (k = Kennung für den Fortschritt), Datei in Stücken (Videos), PDF-Seite
    rthumb: (path, size, mtime) => `${base}rthumb?p=${encodeURIComponent(path)}&s=${size || 0}&t=${mtime || 0}`,
    fview: (path, size, mtime, k) => `${base}fview?p=${encodeURIComponent(path)}&s=${size || 0}&t=${mtime || 0}${k ? `&k=${k}` : ''}`,
    fraw: path => `${base}fraw?p=${encodeURIComponent(path)}`,
    fpage: (path, size, mtime, n) => `${base}fpage?p=${encodeURIComponent(path)}&s=${size || 0}&t=${mtime || 0}&n=${n}`,
    // 1.4: abgeschotteter Rahmen für Dokumente (docview.js) – eigene Sicherheitsrichtlinie, erlaubt das HTML von odr
    docFrame: () => `${base}docframe`,
    // zum Bearbeiten: zusätzlich nur die festen Skripte von odr (uf-app/editframe.rs)
    editFrame: () => `${base}editframe`,
    face: id => `${base}face/${id}`,
    faceCtx: id => `${base}facectx/${id}`,
    // Handy und Server: eigene Ordnerliste (Android gibt bei der Auswahl keine Pfade heraus, der Browser kennt die
    // Ordner des Servers nicht)
    // start: aktueller Ordner (1.2.6), der Wähler beginnt dort
    // device (Server): Ziel dieses Handys wählen – in den Freigaben seines Eigentümers
    pickFolder: (start, device) => server || /Android/i.test(navigator.userAgent) ? Ask.folder(undefined, start, server ? device : '') : tauri.dialog.open({ directory: true, multiple: false, title: T('Ordner wählen'), ...(start ? { defaultPath: start } : {}) }),
  };
})();
