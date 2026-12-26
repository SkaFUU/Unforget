// 1.3 Sichere Verbindung (HTTPS) am Server: Einstellungen → Sichere Verbindung. Verwalter schalten HTTPS ein
// (uf-server https.rs, Port 8443). Jedes Gerät installiert einmal das Zertifikat des Servers (eigene kleine
// Zertifizierungsstelle, kein Internet nötig) – danach zeigt der Browser das Schloss. Ohne Zertifikat geht alles
// wie bisher, der Browser warnt nur.
const Secure = (() => {
  const { h } = Util;

  async function srv(body) {
    const r = await fetch('api/https', { method: 'POST', credentials: 'same-origin', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
    if (r.status === 401) { location.href = 'login'; throw 'Bitte anmelden'; }
    const t = await r.text();
    if (!r.ok) throw t || r.statusText;
    return JSON.parse(t);
  }

  // Anleitung je Gerät (kurz, ohne Fachwörter)
  function guide() {
    const step = (title, ...lines) => h('details', { class: 'sec-guide' }, h('summary', {}, title), h('ol', {}, ...lines.map(l => h('li', {}, l))));
    return h('div', { class: 'sec-guides' },
      step(T('Android-Handy oder -Tablet'),
        T('Oben auf „Zertifikat herunterladen“ tippen.'),
        T('Einstellungen öffnen und oben nach „Zertifikat“ suchen.'),
        T('„CA-Zertifikat“ bzw. „Zertifikat installieren“ wählen, Warnung mit „Trotzdem installieren“ bestätigen.'),
        T('Die Datei „unforget-ca.crt“ aus „Downloads“ wählen.')),
      step(T('iPhone oder iPad'),
        T('Diese Seite in Safari öffnen und auf „Zertifikat herunterladen“ tippen, dann „Erlauben“.'),
        T('Einstellungen → oben „Profil geladen“ → Installieren (Code des Geräts eingeben).'),
        T('Einstellungen → Allgemein → Info → ganz unten „Zertifikatsvertrauenseinstellungen“ → „Unforget lokale CA …“ einschalten.')),
      step(T('Windows-PC'),
        T('„Zertifikat herunterladen“ und die Datei öffnen → „Zertifikat installieren …“.'),
        T('„Aktueller Benutzer“ → „Alle Zertifikate in folgendem Speicher speichern“ → Durchsuchen → „Vertrauenswürdige Stammzertifizierungsstellen“.'),
        T('Weiter → Fertig stellen, die Sicherheitswarnung mit „Ja“ bestätigen. Den Browser neu starten.')),
      step(T('Mac'),
        T('„Zertifikat herunterladen“ und die Datei doppelklicken – sie landet in der Schlüsselbundverwaltung.'),
        T('Dort „Unforget lokale CA …“ doppelklicken → Vertrauen → „Immer vertrauen“.')),
      h('div', { class: 'hint' }, T('Firefox hat eine eigene Liste: Einstellungen → Datenschutz & Sicherheit → Zertifikate anzeigen → Zertifizierungsstellen → Importieren.')));
  }

  let box = null;
  async function render(el) {
    if (el) box = el;
    if (!box || !box.isConnected || !Api.server) return;
    let st;
    try { st = await srv({ op: 'state' }); } catch (e) { box.replaceChildren(h('div', { class: 'hint' }, String(e))); return; }
    if (!box.isConnected) return;
    const admin = App.role === 'admin';
    const until = ms => ms ? Util.fmtDate(new Date(ms)) : '';
    const out = [
      h('div', { class: 'hint' }, T('Mit HTTPS ist die Verbindung zum Server verschlüsselt, auch im eigenen WLAN. Dafür bekommt jedes Gerät einmal das Zertifikat dieses Servers – ohne Internet und ohne Konto bei einer Firma.')),
    ];
    if (admin) {
      out.push(h('label', { class: 'field check' },
        h('input', { type: 'checkbox', checked: !!st.enabled, onchange: async e => {
          try { await srv({ op: 'set', enabled: e.target.checked }); } catch (x) { Ask.alert(String(x)); }
          render();
        } }),
        h('span', { class: 'fl' }, T('Sichere Verbindung (HTTPS) einschalten')),
        h('span', { class: 'hint' }, T('Der Server ist dann zusätzlich über https auf Port {0} erreichbar. Die bisherige Adresse funktioniert weiter.', st.port))));
      if (st.error) out.push(h('div', { class: 'note warn' }, Util.icon('i-info'), h('div', { class: 'grow' }, T('HTTPS startet nicht: {0}', st.error))));
    }
    if (st.running) {
      if (st.secure) out.push(h('div', { class: 'note' }, Util.icon('i-check'), h('div', {}, T('Du bist sicher verbunden.'))));
      else if (st.url) out.push(h('div', { class: 'row' }, h('button', { class: 'primary', onclick: () => { location.href = st.url; } }, T('Zur sicheren Verbindung wechseln'))));
    } else if (!admin) {
      out.push(h('div', { class: 'hint' }, T('HTTPS ist auf diesem Server nicht eingeschaltet. Das kann ein Verwalter in den Einstellungen tun.')));
    }
    if (st.ca) {
      out.push(h('h3', {}, T('Zertifikat auf diesem Gerät installieren')),
        h('div', { class: 'hint' }, T('Einmal je Gerät. Ohne Zertifikat geht alles genauso, nur warnt der Browser vor der Verbindung.')),
        h('div', { class: 'row' }, h('button', { onclick: () => { const a = h('a', { href: 'unforget-ca.crt', download: 'unforget-ca.crt' }); document.body.append(a); a.click(); a.remove(); } }, T('Zertifikat herunterladen'))),
        guide(),
        h('div', { class: 'hint sec-fp' }, T('Zum Vergleichen (SHA-256): {0}', st.caSha256)),
        st.caUntil ? h('div', { class: 'hint' }, T('Zertifikat gültig bis {0}.', until(st.caUntil))) : null);
      if (admin && st.hosts?.length) out.push(h('div', { class: 'hint' }, T('Gilt für: {0} (Server-Zertifikat bis {1}, wird automatisch erneuert)', st.hosts.join(', '), until(st.until))));
    }
    box.replaceChildren(...out.filter(Boolean));
  }

  return { render };
})();
