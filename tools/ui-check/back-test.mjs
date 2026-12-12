// 0.4 Feinschliff B: Zurück-Taste am Testhandy (nur Unforget bedienen; Devtools-APK, Seite über CDP 9223).
// Ablauf: jedes Blatt -> Zurück -> Blatt UND Abdeckung weg, Taps gehen; jeder Reiter -> Zurück -> Fotos -> Zurück ->
// App zu; Dateien -> Downloads -> Zurück -> Dateien-Start; Ordnerkette 3 tief -> Zurück Ordner für Ordner; Betrachter
// aus „Dateien“ (Wischen, ⋯, Zurück, nach unten wischen); dasselbe nach App-Neustart.   node tools/ui-check/back-test.mjs [--serial P11286000224]
import { execFileSync } from 'node:child_process';
const args = process.argv.slice(2);
const serial = args[args.indexOf('--serial') + 1] && args.includes('--serial') ? args[args.indexOf('--serial') + 1] : 'P11286000224';
const ADB = `${process.env.LOCALAPPDATA}\\Android\\Sdk\\platform-tools\\adb.exe`;
const adb = (...a) => execFileSync(ADB, ['-s', serial, ...a], { encoding: 'utf8' });
const PKG = 'com.skafuu.unforget';
const sleep = ms => new Promise(r => setTimeout(r, ms));
const results = [];
const check = (ok, what, info = '') => { results.push([ok, what, info]); console.log(`${ok ? 'OK    ' : 'FEHLER'} ${what}${info ? ' – ' + info : ''}`); };
const front = () => /com\.skafuu\.unforget\//.test((adb('shell', 'dumpsys', 'activity', 'activities').split('\n').find(l => /topResumedActivity/.test(l)) || ''));
const back = async () => { adb('shell', 'input', 'keyevent', 'KEYCODE_BACK'); await sleep(700); };

let ws, id = 0, w = new Map();
async function connect() {
  for (let i = 0; i < 40; i++) {
    try {
      const pid = adb('shell', 'pidof', PKG).trim();
      if (pid) {
        adb('forward', 'tcp:9223', `localabstract:webview_devtools_remote_${pid}`);
        const list = await (await fetch('http://127.0.0.1:9223/json')).json();
        const page = list.find(t => t.type === 'page');
        if (page) {
          ws = new WebSocket(page.webSocketDebuggerUrl);
          await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
          ws.onclose = () => console.log('(Verbindung zur Seite getrennt)');
          ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && w.has(d.id)) { w.get(d.id)(d.result ?? d); w.delete(d.id); } };
          if (await ev(`return typeof App !== 'undefined' && !!App.view`)) return;
        }
      }
    } catch { /* noch nicht da */ }
    await sleep(1000);
  }
  throw new Error('Unforget am Handy nicht erreichbar');
}
const call = (method, params) => new Promise(res => { const my = ++id; w.set(my, res); ws.send(JSON.stringify({ id: my, method, params })); });
async function ev(e) {
  const r = await call('Runtime.evaluate', { expression: `(async () => { const sleep = ms => new Promise(r => setTimeout(r, ms)); const $ = s => document.querySelector(s), $$ = s => [...document.querySelectorAll(s)]; ${e} })()`, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
  return r.result?.value;
}
async function start(cold = false) {
  if (cold) { adb('shell', 'am', 'force-stop', PKG); await sleep(800); }
  adb('shell', 'input', 'keyevent', 'KEYCODE_WAKEUP');
  try { adb('shell', 'wm', 'dismiss-keyguard'); } catch { /* keine Sperre */ }
  adb('shell', 'am', 'start', '-n', `${PKG}/.MainActivity`);
  await sleep(4000);
  await connect();
  // die Seite lädt beim ersten Start evtl. einmal neu: warten, dann frisch verbinden
  await sleep(4000);
  try { ws.close(); } catch { /* egal */ }
  await connect();
  await sleep(1000);
}
const covered = `return { sheet: !!$('.ctxmenu') || !$('#moreSheet').hidden, cover: !!$('.sheet-back:not(#moreSheet)') || !$('#moreSheet').hidden, ask: !!$('.ask-back') }`;
// nach dem Schließen: geht ein Tap wieder? (Element in der Mitte des Bildschirms ist nicht die Abdeckung)
const tapFree = `const el = document.elementFromPoint(innerWidth / 2, innerHeight / 2); return !el?.closest('.sheet-back, .ctxmenu, .ask-back')`;

async function sheets() {
  const cases = [
    ['Mehr', `App.show('photos'); await sleep(300); $('#navMore').click(); await sleep(400);`],
    ['Dateien ⋯', `App.show('files'); FileMan.go(null); await sleep(800); $('#fmMore').click(); await sleep(400);`],
    ['Sichern ⋯', `App.show('backup'); await sleep(1500); ($$('#v-backup .vbar button.ibtn').pop() || $$('#v-backup button.ibtn')[0])?.click(); await sleep(400);`],
    ['Auswahl ⋯', `App.show('files'); FileMan.go('/storage/emulated/0/Pictures/UfTest'); await sleep(1500); $$('#fmBody .fm-item')[0]?.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true })); await sleep(400); $('#fmSelBar button:last-child')?.click(); await sleep(400);`],
  ];
  // Fenster, das beim Start von selbst kommt (z. B. „Neue Ordner gefunden“): Zurück schliesst es zuerst
  await sleep(2500);
  const ask = await ev(`return $('.ask-back')?.textContent.trim().slice(0, 50) || ''`);
  if (ask) {
    await back();
    const still = await ev(`return !!$('.ask-back')`), free = await ev(tapFree);
    check(!still && free, `Fenster „${ask}…“: Zurück schliesst es, Taps gehen`);
  }
  for (const [name, open] of cases) {
    console.log('… ' + name);
    await ev(open + ' return 1');
    const before = await ev(covered);
    await back();
    const after = await ev(covered);
    const free = await ev(tapFree);
    check(before.sheet && !after.sheet && !after.cover && free, `Blatt „${name}“: Zurück schliesst Blatt und Abdeckung, Taps gehen`, JSON.stringify({ vorher: before, nachher: after, frei: free }));
    // Auswahl aufheben für die nächsten Schritte
    await ev(`Util.closeMenu(); FileMan.backStep(); return 1`).catch(() => {});
  }
}

async function tabs(tag) {
  for (const v of ['albums', 'files', 'backup', 'map', 'people', 'settings']) {
    await ev(`App.show('${v}'); if ('${v}' === 'files') FileMan.go(null); await sleep(700); return 1`);
    await back();
    const at = await ev(`return App.view`);
    check(at === 'photos' && front(), `${tag}: Reiter ${v} → Zurück → Fotos`, at);
  }
  await back();
  await sleep(800);
  check(!front(), `${tag}: Fotos → Zurück → App zu`);
}

async function files(tag) {
  await ev(`App.show('files'); FileMan.go(null); await sleep(1200); $$('.fm-cat').find(b => /Download/.test(b.textContent))?.click(); await sleep(1500); return 1`);
  const inDl = await ev(`return FileMan.current()`);
  await back();
  const after = await ev(`return { cur: FileMan.current(), view: App.view }`);
  check(/Download$/.test(inDl || '') && after.cur == null && after.view === 'files', `${tag}: Dateien → Downloads → Zurück → Dateien-Start`, JSON.stringify(after));
  // Ordnerkette 3 tief (Antippen wie der Nutzer: go())
  const chain = ['/storage/emulated/0', '/storage/emulated/0/Pictures', '/storage/emulated/0/Pictures/UfTest'];
  await ev(`FileMan.go(null); await sleep(300); for (const p of ${JSON.stringify(chain)}) { FileMan.go(p); await sleep(900); } return 1`);
  const seen = [];
  for (let i = 0; i < 4; i++) { await back(); seen.push(await ev(`return App.view === 'files' ? (FileMan.current() || 'Start') : App.view`)); }
  check(seen.join('|') === [chain[1], chain[0], 'Start', 'photos'].join('|'), `${tag}: Ordnerkette 3 tief → Zurück Ordner für Ordner`, seen.map(s => s.split('/').pop()).join(' → '));
}

// 0.4 Betrachter aus „Dateien“: Foto antippen -> Betrachter; Wischen -> nächstes; ⋯ -> Zurück schließt nur das Menü;
// Zurück schließt den Betrachter, Ordner und Scrollstelle bleiben; nach unten wischen schließt ebenso
async function viewer(tag) {
  const dir = '/storage/emulated/0/Pictures/UfTest';
  await ev(`App.show('files'); FileMan.go(null); await sleep(300); FileMan.go('${dir}'); await sleep(1800); $('#fmBody').scrollTop = 200; await sleep(500); return 1`);
  const st0 = await ev(`return $('#fmBody').scrollTop`);
  const pick = `const it = $$('#fmBody .fm-item:not(.dir)').find(x => /\\.(jpe?g|png|webp|heic)$/i.test(x.dataset.path)); it?.click(); await sleep(1800); return ExtView.isOpen() ? ExtView.current()?.name : null`;
  const n0 = await ev(pick);
  check(!!n0, `${tag}: Foto in „Dateien“ antippen → Betrachter in Unforget`, n0 || 'nicht offen');
  if (!front()) return check(false, `${tag}: Unforget nicht vorne – kein Wischen`);
  adb('shell', 'input', 'swipe', '900', '1300', '150', '1300', '250');
  await sleep(1500);
  const n1 = await ev(`return ExtView.current()?.name`);
  check(!!n1 && n1 !== n0, `${tag}: nach links wischen → nächste Datei`, `${n0} → ${n1}`);
  await ev(`$('#extView .xv-more')?.click(); await sleep(500); return 1`);
  const menu = await ev(`return !!$('.ctxmenu')`);
  await back();
  const am = await ev(`return { menu: !!$('.ctxmenu'), cover: !!$('.sheet-back:not(#moreSheet)'), open: ExtView.isOpen() }`);
  check(menu && !am.menu && !am.cover && am.open, `${tag}: Betrachter ⋯ → Zurück schließt nur das Menü`, JSON.stringify(am));
  await back();
  const av = await ev(`return { open: ExtView.isOpen(), cur: FileMan.current(), view: App.view, st: $('#fmBody').scrollTop }`);
  check(!av.open && av.cur === dir && av.view === 'files' && Math.abs(av.st - st0) < 2, `${tag}: Zurück schließt den Betrachter, Ordner und Scrollstelle bleiben`, JSON.stringify({ ...av, vorher: st0 }));
  // nach unten wischen schließt
  await ev(pick);
  if (front()) adb('shell', 'input', 'swipe', '540', '900', '540', '1700', '250');
  await sleep(1200);
  const ad = await ev(`return { open: ExtView.isOpen(), cur: FileMan.current() }`);
  check(!ad.open && ad.cur === dir, `${tag}: nach unten wischen schließt den Betrachter`, JSON.stringify(ad));
  await ev(`FileMan.go(null); App.show('photos'); await sleep(500); return 1`);
}

await start();
await sheets();
await files('Start');
await viewer('Start');
await tabs('Start');
// nach Neustart (Prozess beendet, kalt gestartet): dasselbe
await start(true);
await sheets();
await files('nach Neustart');
await viewer('nach Neustart');
await tabs('nach Neustart');
// Wiederaufnahme: Home, dann zurück in die App
await start();
adb('shell', 'input', 'keyevent', 'KEYCODE_HOME');
await sleep(1500);
adb('shell', 'am', 'start', '-n', `${PKG}/.MainActivity`);
await sleep(2500);
// beim Wiederaufnehmen fragt die App ggf. „Neue Ordner am Handy“ – das erste Zurück schließt richtigerweise das Fenster
const dlg = await ev(`return [...document.querySelectorAll('.ask-back')].length`);
if (dlg) { await back(); check(await ev(`return document.querySelectorAll('.ask-back').length`) === 0, 'nach Wiederaufnahme: Zurück schließt zuerst das Fenster'); }
await ev(`App.show('backup'); await sleep(600); return 1`);
await back();
check(await ev(`return App.view`) === 'photos' && front(), 'nach Wiederaufnahme: Sichern → Zurück → Fotos');
const bad = results.filter(r => !r[0]).length;
console.log(`== ${results.length} Schritte, ${bad ? bad + ' FEHLER' : 'alles OK'}`);
ws?.close();
process.exit(bad ? 1 : 0);
