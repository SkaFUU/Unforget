// 0.4 Abschnitt 5b: Netzlaufwerk in „Dateien“ (Handy-Darstellung) über die Oberfläche – PC-Testinstanz (CDP 9224,
// Handy wird nachgestellt) oder Testhandy (9223). Nur gegen eine Test-Freigabe, nur Testdaten.
//   node tools/ui-check/netdrive-ui.mjs --host 192.168.1.53 --share "Smb Test" --user smb-test --pass smb-pass-123
//        [--port 9224] [--shots <Ordner>] [--theme light|dark]
import fs from 'node:fs';
import path from 'node:path';
const args = process.argv.slice(2);
const opt = (n, d) => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : d; };
const host = opt('--host'), share = opt('--share'), user = opt('--user'), pass = opt('--pass');
const port = opt('--port', '9224'), shots = opt('--shots'), theme = opt('--theme');
const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = list.find(t => t.type === 'page' && !/devtools:|^https?:\/\/127\.0\.0\.1:8/.test(t.url));
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise(r => ws.onopen = r);
let id = 0; const w = new Map(); const errors = [];
ws.onmessage = m => {
  const d = JSON.parse(m.data);
  if (d.id && w.has(d.id)) { w.get(d.id)(d.result ?? d); w.delete(d.id); return; }
  if (d.method === 'Runtime.exceptionThrown') errors.push(d.params.exceptionDetails.exception?.description || d.params.exceptionDetails.text);
  if (d.method === 'Runtime.consoleAPICalled' && d.params.type === 'error') errors.push(d.params.args.map(a => a.value ?? a.description).join(' '));
};
const call = (method, params) => new Promise(res => { const my = ++id; w.set(my, res); ws.send(JSON.stringify({ id: my, method, params })); });
const ev = async e => {
  const r = await call('Runtime.evaluate', { expression: `(async () => { const sleep = ms => new Promise(r => setTimeout(r, ms)); const $ = s => document.querySelector(s), $$ = s => [...document.querySelectorAll(s)]; ${e} })()`, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
  return r.result?.value;
};
await call('Runtime.enable');
let fails = 0;
const check = (ok, what, info = '') => { if (!ok) fails++; console.log(`${ok ? 'OK    ' : 'FEHLER'} ${what}${info ? ' – ' + info : ''}`); };
const sleep = ms => new Promise(r => setTimeout(r, ms));
const tag = theme || 'std';
const shot = async name => {
  if (!shots) return;
  fs.mkdirSync(shots, { recursive: true });
  const s = await call('Page.captureScreenshot', { format: 'png' });
  fs.writeFileSync(path.join(shots, `netdrive-${tag}-${name}.png`), Buffer.from(s.data, 'base64'));
};
// Menü am Element (lang drücken = contextmenu) bzw. „…“: Beschriftungen
const menuLabels = () => ev(`return $$('.ctxmenu .cm-item b').map(b => b.textContent)`);
const closeMenu = () => ev(`Util.closeMenu(); return 1`);

if (theme) await ev(`Theme.set('${theme}'); return 1`);
const emulate = !(await ev(`return App.mobile`));
if (emulate) {
  await call('Emulation.setDeviceMetricsOverride', { width: 412, height: 915, deviceScaleFactor: 2.625, mobile: true });
  await ev(`App.mobile = true; document.documentElement.classList.add('mobile'); return 1`);
}
// Ausgangslage: keine Test-Laufwerke von früheren Läufen
await ev(`$$('.ask-back').forEach(b => b.querySelector('.ask-btns button')?.click()); await sleep(200); $$('.ask-back').forEach(b => b.remove());
  for (const d of await Api.invoke('net_list')) if (d.name.startsWith('UI-Test')) await Api.invoke('net_remove', { id: d.id }); App.show('files'); await FileMan.show(); await FileMan.go(null); await sleep(600); return 1`);
check(await ev(`return !!$('#fmNetAdd') && $$('.fm-sub').some(x => x.textContent === T('Netzlaufwerke'))`), 'Speicherorte: Abschnitt „Netzlaufwerke“ mit „hinzufügen“');
await shot('1-orte');

// Formular: erst falsches Passwort (Fenster bleibt offen, Meldung darin), dann richtig
await ev(`$('#fmNetAdd').click(); await sleep(300);
  const ins = $$('.nd-form input'); const set = (i, v) => { ins[i].value = v; ins[i].dispatchEvent(new Event('input')); };
  set(0, ${JSON.stringify(host)}); set(1, ${JSON.stringify(share)}); set(2, ${JSON.stringify(user)}); set(3, 'falsch'); set(4, 'UI-Test NAS');
  $('.nd-form .ask-btns .primary').click(); return 1`);
let err = '';
for (let i = 0; i < 40 && !err; i++) { await sleep(250); err = await ev(`return $('.nd-form .nd-err')?.textContent || ''`); }
check(/Anmeldung|sign|login/i.test(err) && await ev(`return !!$('.nd-form')`), 'falsches Passwort: Meldung im Fenster, Fenster bleibt', err);
await shot('2-fehler');
await ev(`const p = $$('.nd-form input')[3]; p.value = ${JSON.stringify(pass)}; $('.nd-form .ask-btns .primary').click(); return 1`);
let gone = false;
for (let i = 0; i < 40 && !gone; i++) { await sleep(250); gone = await ev(`return !$('.nd-form')`); }
check(gone, 'richtiges Passwort: verbunden, Fenster zu');
await sleep(1200);
const pl = await ev(`const b = $$('.fm-place').find(x => x.textContent.includes('UI-Test NAS')); return b ? { text: b.textContent, bar: !!b.querySelector('.fm-space'), more: !!b.parentElement.querySelector('button:not(.fm-place)') } : null`);
check(!!pl && pl.text.includes(share), 'Speicherort mit Server und Freigabe', pl?.text);
check(pl?.bar, 'Speicheranzeige');
check(pl?.more, '„…“ am Laufwerk');
await shot('3-verbunden');

// öffnen, Ordner anlegen (wie „Neuer Ordner“), Menü prüfen
await ev(`$$('.fm-place').find(x => x.textContent.includes('UI-Test NAS')).click(); await sleep(1200); return 1`);
check(await ev(`return $$('#fmBody .fm-item').some(x => x.textContent.includes('Ordner'))`), 'Inhalt der Freigabe');
check(await ev(`return $('#fmPath').textContent.includes('UI-Test NAS')`), 'Pfadleiste');
const root = await ev(`const d = (await Api.invoke('net_list')).find(d => d.name === 'UI-Test NAS'); await Api.invoke('net_mkdir', { path: 'smb:' + d.id + ':/', name: 'UI Weg' }); await FileMan.show(); return 'smb:' + d.id + ':/'`);
await sleep(800);
await ev(`$$('#fmBody .fm-item').find(x => x.textContent.includes('UI Weg')).dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true })); await sleep(200); $('#fmAct').click(); await sleep(300); return 1`);
const lab = await menuLabels();
check(lab.includes(await ev(`return T('Endgültig löschen …')`)) && !lab.includes(await ev(`return T('In den Papierkorb')`)), 'Menü: „Endgültig löschen …“ statt Papierkorb', lab.join(' | '));
check(lab.includes(await ev(`return T('Aufs Handy holen …')`)), 'Menü: „Aufs Handy holen …“');
check(!lab.some(l => /übertragen|transfer to/i.test(l)), 'Menü: kein „Auf PC/Server übertragen“');
check(!(await ev(`return !$('#fmSend').hidden`)), 'kein „Übertragen“-Knopf am Netzlaufwerk');
await shot('4-menue');
// Löschen: eigene Rückfrage, erst abbrechen, dann wirklich
await ev(`$$('.ctxmenu .cm-item').find(b => b.textContent.includes(T('Endgültig löschen …'))).click(); await sleep(300); return 1`);
const q = await ev(`return $('.ask-back .ask')?.textContent || ''`);
check(/Papierkorb|trash/i.test(q) && await ev(`return !!$('.ask-back .primary.danger')`), 'Rückfrage: kein Papierkorb, roter Knopf', q.slice(0, 80));
await shot('5-loeschen');
await ev(`$$('.ask-back .ask-btns button').find(b => !b.classList.contains('primary')).click(); await sleep(300); return 1`);
check(await ev(`return $$('#fmBody .fm-item').some(x => x.textContent.includes('UI Weg'))`), 'abgebrochen: bleibt');
await ev(`$('#fmAct').click(); await sleep(300); $$('.ctxmenu .cm-item').find(b => b.textContent.includes(T('Endgültig löschen …'))).click(); await sleep(300); $('.ask-back .primary.danger').click(); await sleep(1500); return 1`);
check(!(await ev(`return $$('#fmBody .fm-item').some(x => x.textContent.includes('UI Weg'))`)), 'gelöscht');

// Ändern (Felder vorbelegt, Passwort leer = unverändert) und Entfernen
await ev(`await FileMan.go(null); await sleep(500); $$('.fm-place').find(x => x.textContent.includes('UI-Test NAS')).parentElement.querySelector('button:not(.fm-place)').click(); await sleep(300); return 1`);
const ml = await menuLabels();
check(ml.length === 2, '„…“: Bearbeiten und Entfernen', ml.join(' | '));
await ev(`$$('.ctxmenu .cm-item')[0].click(); await sleep(300); return 1`);
const vals = await ev(`return $$('.nd-form input').map(i => i.value)`);
check(vals[0] === host && vals[1] === share && vals[3] === '' && vals[4] === 'UI-Test NAS', 'Bearbeiten: vorbelegt, Passwort leer', JSON.stringify(vals));
await ev(`const n = $$('.nd-form input')[4]; n.value = 'UI-Test Umbenannt'; $('.nd-form .ask-btns .primary').click(); return 1`);
gone = false;
for (let i = 0; i < 40 && !gone; i++) { await sleep(250); gone = await ev(`return !$('.nd-form')`); }
check(gone && await ev(`await sleep(600); return $$('.fm-place').some(x => x.textContent.includes('UI-Test Umbenannt'))`), 'gespeichert ohne neues Passwort');
await ev(`$$('.fm-place').find(x => x.textContent.includes('UI-Test Umbenannt')).parentElement.querySelector('button:not(.fm-place)').click(); await sleep(300); $$('.ctxmenu .cm-item')[1].click(); await sleep(300); $('.ask-back .primary').click(); await sleep(800); return 1`);
check(!(await ev(`return $$('.fm-place').some(x => x.textContent.includes('UI-Test'))`)), 'entfernt');
check(!errors.length, 'keine JS-Fehler', errors.join(' / '));
if (emulate) {
  await ev(`App.mobile = false; document.documentElement.classList.remove('mobile'); return 1`);
  await call('Emulation.clearDeviceMetricsOverride');
}
console.log(`== ${fails ? fails + ' FEHLER' : 'alles OK'}`);
ws.close();
process.exit(fails ? 1 : 0);
