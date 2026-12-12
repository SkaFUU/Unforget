// Server-Oberfläche als Verwalter und als Mitglied durchgehen (0.4): jede Ansicht öffnen und prüfen, dass
//   - kein JS-Fehler fällt,
//   - kein Aufruf vom Server abgewiesen wird (403 = die Oberfläche bietet etwas an, das die Rolle nicht darf),
//   - die Ansicht etwas zeichnet,
//   - Mitglieder keine Verwalter-Teile sehen (Freigaben, Benutzer, Handys anderer, Einstellungen des Servers).
// Steuert einen Browser mit --remote-debugging-port (Edge/Chrome, nur gegen eine Prüf-Instanz mit Testdaten!).
//   node tools/ui-check/nas.mjs --base http://127.0.0.1:8091 --user Anna --pass anna-pass-1 --role member
//        [--port 9230] [--mobile] [--theme light|dark] [--shots <ordner> --tag <name>]
//   node tools/ui-check/nas.mjs --role pc --port 9224      (Windows-App, eigene PC-Testinstanz)
import fs from 'node:fs';
import path from 'node:path';

const args = process.argv.slice(2);
const opt = (n, d) => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : d; };
const port = opt('--port', '9230');
const base = opt('--base', 'http://127.0.0.1:8091').replace(/\/$/, '');
const user = opt('--user'), pass = opt('--pass');
const role = opt('--role', 'member');
const mobile = args.includes('--mobile');
const theme = opt('--theme', 'light');
const shots = opt('--shots');
const tag = opt('--tag', `${role}-${mobile ? 'mobil' : 'pc'}-${theme}`);

const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = list.find(t => t.type === 'page' && !/devtools:/.test(t.url)) || list[0];
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise(r => ws.onopen = r);
let id = 0;
const errors = [], denied = [];
const waiting = new Map();
ws.onmessage = m => {
  const d = JSON.parse(m.data);
  if (d.id && waiting.has(d.id)) { waiting.get(d.id)(d.result ?? d); waiting.delete(d.id); return; }
  if (d.method === 'Runtime.exceptionThrown') {
    const x = d.params.exceptionDetails, e = x.exception;
    errors.push([x.text, e?.description ?? e?.value, x.url ? `${x.url}:${x.lineNumber + 1}` : ''].filter(Boolean).join(' '));
  }
  if (d.method === 'Runtime.consoleAPICalled' && d.params.type === 'error') errors.push('console.error ' + d.params.args.map(a => a.value ?? a.description).join(' '));
  if (d.method === 'Network.responseReceived') {
    const r = d.params.response;
    // A3: auch 400 (so weist guard.rs Verwalter-Befehle ab – Mitglied-Oberfläche darf sie gar nicht erst schicken)
    if (/\/(api|uf)\//.test(r.url) && (r.status === 400 || r.status === 403 || r.status >= 500)) denied.push(`${r.status} ${r.url.replace(base, '')}`);
  }
};
const call = (method, params) => new Promise(res => { const my = ++id; waiting.set(my, res); ws.send(JSON.stringify({ id: my, method, params })); });
const ev = async e => {
  const r = await call('Runtime.evaluate', { expression: `(async () => { const sleep = ms => new Promise(r => setTimeout(r, ms)); const $$ = s => [...document.querySelectorAll(s)]; ${e} })()`, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
  return r.result?.value;
};
const sleep = ms => new Promise(r => setTimeout(r, ms));
await call('Runtime.enable');
await call('Network.enable');

let fails = 0;
const check = (ok, what, info = '') => { if (!ok) fails++; console.log(`${ok ? 'OK    ' : 'FEHLER'} ${what}${info ? ' – ' + info : ''}`); };
const shot = async name => {
  if (!shots) return;
  fs.mkdirSync(shots, { recursive: true });
  const s = await call('Page.captureScreenshot', { format: 'png' });
  fs.writeFileSync(path.join(shots, `nas-${tag}-${name}.png`), Buffer.from(s.data, 'base64'));
};

// Größe vor dem Laden (die Oberfläche entscheidet beim Start über App.mobile)
if (mobile) await call('Emulation.setDeviceMetricsOverride', { width: 412, height: 915, deviceScaleFactor: 2.625, mobile: true });
else await call('Emulation.setDeviceMetricsOverride', { width: 1400, height: 900, deviceScaleFactor: 1, mobile: false });

// --role pc: Windows-App (PC-Testinstanz, CDP 9224) – keine Anmeldung, keine Verwaltung von Konten
if (role === 'pc') {
  await call('Page.reload', {});
  await sleep(6000);
  // leere Testinstanz: Testordner aufnehmen (nur Testdaten!)
  const lib = opt('--addlib');
  if (lib) await ev(`await Api.invoke('library_add', { path: ${JSON.stringify(lib)} }).catch(() => 0); await sleep(4000); return 1`);
} else {
  // M9: --after-admin Name:Passwort – im selben Browser war vorher ein Verwalter in „Freigaben“/„Benutzer“
  // (gemerkte Ansicht); das Mitglied muss danach auf „Fotos“ landen, ohne abgewiesene Aufrufe
  const prev = opt('--after-admin');
  if (prev) {
    const [au, ap] = prev.split(':');
    await call('Page.navigate', { url: base + '/login' });
    await sleep(1500);
    await ev(`await fetch('logout', { credentials: 'same-origin' }).catch(() => 0);
      await fetch('login', { method: 'POST', body: new URLSearchParams({ user: ${JSON.stringify(au)}, pass: ${JSON.stringify(ap)} }), credentials: 'same-origin', redirect: 'manual' }); return 1`);
    await call('Page.navigate', { url: base + '/' });
    await sleep(5000);
    const v = await ev(`App.show('${opt('--admin-view', 'shares')}'); await sleep(1500); return App.view`);
    console.log(`(vorher Verwalter in „${v}“)`);
  }
  // abmelden, anmelden (Formular wie im Browser), Oberfläche laden
  await call('Page.navigate', { url: base + '/login' });
  await sleep(1500);
  await ev(`await fetch('logout', { credentials: 'same-origin' }).catch(() => 0);
    await fetch('login', { method: 'POST', body: new URLSearchParams({ user: ${JSON.stringify(user)}, pass: ${JSON.stringify(pass)} }), credentials: 'same-origin', redirect: 'manual' }); return 1`);
  await call('Page.navigate', { url: base + '/' });
  await sleep(5000);
}
await ev(`Theme.set('${theme}'); return 1`);
if (mobile && !(await ev(`return App.mobile`))) await ev(`App.mobile = true; document.documentElement.classList.add('mobile'); return 1`);
const me = await ev(`return { role: App.role, mobile: App.mobile, server: !!Api.server }`);
if (role === 'pc') check(!me.server && !me.role, 'Windows-App ohne Konto', JSON.stringify(me));
else check(me.role === role, 'angemeldet mit Rolle ' + role, JSON.stringify(me));
// A3: schon beim Start (Suche, Einlese-Stand, Übertragungen …) nichts abgewiesen
if (role !== 'pc') check(denied.length === 0, 'Start: nichts abgewiesen', denied.join(' | '));
// M9: Mitglied startet nie in einer Verwalter-Ansicht (auch nicht über die gemerkte Ansicht) und kann sie nicht öffnen
if (role === 'member') {
  const v0 = await ev(`return App.view`);
  check(!['shares', 'users'].includes(v0), 'Start-Ansicht keine Verwalter-Ansicht', v0);
  const v1 = await ev(`App.show('users'); await sleep(800); const v = App.view; App.show('photos'); await sleep(300); return v`);
  check(v1 === 'photos', 'Verwalter-Ansicht für Mitglied nicht wählbar', v1);
  check(denied.length === 0, 'danach nichts abgewiesen', denied.join(' | '));
}

// Nav: was sieht diese Rolle?
// am Handy liegen Bereiche hinter „Mehr“ (#moreSheet): dort zählen sie mit
const navVisible = await ev(`const bar = $$('#nav [data-view]').filter(b => !b.hidden && getComputedStyle(b).display !== 'none').map(b => b.dataset.view);
  const more = App.mobile ? $$('#moreSheet [data-go]').filter(b => !b.hidden).map(b => b.dataset.go) : [];
  return [...bar, ...more.map(v => v + '*')]`).then(v => v.map(x => x.replace('*', '')));
console.log('Menü:', navVisible.join(', '));
if (role !== 'admin') for (const v of ['shares', 'users']) check(!navVisible.includes(v), `${role === 'pc' ? 'Windows-App' : 'Mitglied'}: „${v}“ nicht im Menü`);
if (role === 'pc') check(navVisible.includes('files'), 'Windows-App: „Dateien“ im Menü');
if (role === 'admin') for (const v of ['shares', 'users', 'files']) check(navVisible.includes(v), `Verwalter sieht „${v}“`);

const VIEWS = ['photos', 'albums', 'map', 'docs', 'people', 'files', 'phones', 'trash', 'settings', ...(role === 'admin' ? ['shares', 'users'] : [])];
for (const v of VIEWS) {
  const e0 = errors.length, d0 = denied.length;
  await ev(`App.show('${v}'); return 1`);
  await sleep(2500);
  const r = await ev(`const s = document.querySelector('section.view:not([hidden])') || document.getElementById('v-${v}');
    const vis = el => el && el.getClientRects().length > 0;
    const n = s ? [...s.querySelectorAll('*')].filter(vis).length : 0;
    const text = s ? s.innerText.slice(0, 160).replace(/\\s+/g, ' ') : '';
    const adminBits = s ? [...s.querySelectorAll('.srv-admin-only')].filter(vis).length : 0;
    return { id: s?.id, n, text, adminBits, warn: s ? [...s.querySelectorAll('.warn')].filter(vis).map(x => x.innerText.slice(0, 120)) : [] }`);
  check(errors.length === e0, `${v}: kein JS-Fehler`, errors.slice(e0).join(' | '));
  check(denied.length === d0, `${v}: nichts abgewiesen`, denied.slice(d0).join(' | '));
  check(r.n > 3, `${v}: gezeichnet (${r.n} Elemente, ${r.id})`, r.text);
  if (role === 'member') check(r.adminBits === 0, `${v}: keine Verwalter-Teile`);
  if (r.warn.length) console.log(`       Hinweis in ${v}: ${r.warn.join(' | ')}`);
  await shot(v);
}

// Verwalter: Fehler beim Speichern erscheint im offenen Dialog (nichts neu tippen), z. B. doppelter Name
if (role === 'admin') {
  await ev(`App.show('shares'); await sleep(1500); document.getElementById('shNew').click(); await sleep(400);
    const f = document.querySelector('.nas-form'); const [n, p] = f.querySelectorAll('input[type=text]');
    n.value = 'Familie'; n.dispatchEvent(new Event('input')); p.value = (document.querySelector('#shBody .nas-share .hint')?.innerText || '').split(' · ')[0]; p.dispatchEvent(new Event('input'));
    f.requestSubmit(); await sleep(1500); return 1`);
  const r = await ev(`const f = document.querySelector('.nas-form'); const e = f?.querySelector('.nas-err');
    return { open: !!f, err: e && !e.hidden ? e.innerText : '', name: f?.querySelector('input')?.value }`);
  check(r.open && r.err && r.name === 'Familie', 'Fehler im offenen Dialog, Eingaben bleiben', JSON.stringify(r));
  await shot('dialog-fehler');
  await ev(`document.querySelector('.nas-form button[type=button]')?.click(); return 1`);
}

// Einstellungen: Mitglied nur Allgemein, Konto, Über
if (role === 'member') {
  await ev(`App.show('settings'); return 1`); await sleep(1500);
  const secs = await ev(`return $$('#v-settings h2, #v-settings h3').filter(x => x.getClientRects().length).map(x => x.innerText.trim()).slice(0, 20)`);
  console.log('Einstellungen:', secs.join(' · '));
  check(!secs.some(s => /Bibliothek|Library|Abgleich|Sync|Gesichter|Faces/i.test(s)), 'Mitglied: keine Server-Einstellungen');
}

console.log(`== ${fails ? fails + ' FEHLER' : 'alles OK'}`);
ws.close();
process.exit(fails ? 1 : 0);
