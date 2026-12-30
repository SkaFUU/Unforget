// Word-/odt-Dateien bearbeiten (ui/js/docview.js editor, extview.js) in einer eigenen Instanz der PC-App prüfen.
// Eigener Datenordner und eigenes WebView2-Profil; die installierte App bleibt unberührt.
//   node tools/ui-check/docedit.mjs [--exe <unforget.exe>] [--out <ordner>] [--port <n>] [--mob] [--keep]
//   --mob: Handy-Ansicht (360 × 760, Touch);  --cdp <port> --adb <gerät> --dir <ordner>: laufende Handy-App (Emulator)
//   --server: Browser-Oberfläche (Edge ohne Fenster) an einem eigenen Server auf 127.0.0.1:<port + 100>
// Geprüft: schreiben, rückgängig/wiederholen, speichern, Original wiederherstellen, Änderung von außen (Konflikt →
// Kopie), Abbrechen mit Rückfrage, Passwort bleibt, nachverfolgte Änderungen nur als Kopie, keine CSP-/JS-Fehler.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import * as mk from '../test-formats/makedocs.mjs';
import { unzip } from '../edit-probe/zipread.mjs';
import { ROOT, open, cdp, sleep, at, browser } from '../edit-probe/lib.mjs';

const argv = process.argv.slice(2), opt = (n, d) => { const i = argv.indexOf(n); return i >= 0 ? argv[i + 1] : d; };
const EXE = opt('--exe', path.join(ROOT, 'src-tauri/target/debug/unforget.exe')), PORT = +opt('--port', 9311), MOB = argv.includes('--mob'), SRV = argv.includes('--server');
const OUT = opt('--out', path.join(os.tmpdir(), 'uf-docedit' + (MOB ? '-mob' : '') + (SRV ? '-srv' : ''))), CDP = opt('--cdp'), DEV = opt('--adb');
fs.rmSync(OUT, { recursive: true, force: true });
const docs = path.join(OUT, 'Dokumente'), data = path.join(OUT, 'daten'), shots = path.join(OUT, 'bilder');
for (const d of [docs, data, shots]) fs.mkdirSync(d, { recursive: true });
const DIR = opt('--dir', docs), FX = path.join(ROOT, 'tools/test-formats/office');
const adb = (...a) => execFileSync(path.join(process.env.LOCALAPPDATA || '', 'Android/Sdk/platform-tools/adb.exe'), ['-s', DEV, ...a], { stdio: ['ignore', 'pipe', 'ignore'], maxBuffer: 1 << 28 });
const put = (n, b) => { fs.writeFileSync(path.join(docs, n), b); if (DEV) adb('push', path.join(docs, n), `${DIR}/${n}`); };
const weg = n => { fs.rmSync(path.join(docs, n)); if (DEV) adb('shell', 'rm', `${DIR}/${n}`); };
const get = n => { if (DEV) adb('pull', `${DIR}/${n}`, path.join(docs, n)); return fs.readFileSync(path.join(docs, n)); };
const list = () => DEV ? adb('shell', 'ls', DIR).toString().split(/\r?\n/).filter(Boolean) : fs.readdirSync(docs);
const fx = n => fs.readFileSync(path.join(FX, n));
if (DEV) adb('shell', 'mkdir', '-p', DIR);
const z = unzip(fx('muster.docx')).map(e => e[0] === 'word/document.xml' ? [e[0], Buffer.from(e[1].toString('utf8').replace(/<w:r[ >]/, m => '<w:ins w:id="9" w:author="x"/>' + m))] : e);
for (const n of ['muster.docx', 'muster.odt', 'passwort.docx']) put(n, fx(n));
put('konflikt.docx', fx('muster.docx'));
// Formularfeld für einfachen Text zwischen zwei Absätzen: zwei Absätze darin hält Word für beschädigt
const wp = t => `<w:p><w:r><w:t>${t}</w:t></w:r></w:p>`;
put('formular.docx', mk.zip(unzip(fx('muster.docx')).map(e => e[0] === 'word/document.xml' ? [e[0], Buffer.from(e[1].toString('utf8').replace('<w:body>', () => '<w:body>' + wp('Davor steht das') + '<w:sdt><w:sdtPr><w:id w:val="7"/><w:text/></w:sdtPr><w:sdtContent>' + wp('Feldinhalt') + '</w:sdtContent></w:sdt>' + wp('Danach steht das')))] : e)));
put('verfolgt.docx', mk.zip(z));

let proc = null, login = null;
if (SRV) {
  const url = `http://127.0.0.1:${PORT + 100}/`;
  proc = spawn(path.join(ROOT, 'src-tauri/target/debug/unforget-server.exe'), ['--data', data, '--listen', `127.0.0.1:${PORT + 100}`, '--ui', path.join(ROOT, 'ui'), '--no-samba'],
    { stdio: ['ignore', 'pipe', 'ignore'], env: { ...process.env, UNFORGET_SYNC_BIND: `127.0.0.1:${PORT + 38700}` } });
  const code = await new Promise((res, rej) => { let s = ''; proc.stdout.on('data', d => { s += d; const m = /\b[A-HJ-NP-Z2-9]{8}\b/.exec(s); if (m) res(m[0]); }); proc.on('exit', () => rej(new Error('Server beendet'))); setTimeout(() => rej(new Error('kein Einrichtungscode')), 30000).unref(); });
  login = `await fetch('/login',{method:'POST',body:new URLSearchParams({code:'${code}',user:'pruefer',pass:'pruef-${process.pid}-lokal'})});location.href='/';return 1`;
  browser('C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', PORT, path.join(OUT, 'edge'), url + 'login');
} else if (!CDP) proc = spawn(EXE, [], { stdio: 'ignore', env: { ...process.env, UNFORGET_DATA: data, UNFORGET_VIEW: 'files', UNFORGET_TEST_NOFOCUS: '1', UNFORGET_SYNC_BIND: `127.0.0.1:${PORT + 38700}`,
  WEBVIEW2_USER_DATA_FOLDER: path.join(data, 'wv2'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT} --disable-features=CalculateNativeWinOcclusion --disable-backgrounding-occluded-windows` } });
process.on('exit', () => { if (proc && !argv.includes('--keep')) try { process.kill(proc.pid); } catch { /* weg */ } });

let bad = 0;
const ok = (n, v, more = '') => { if (!v) bad++; console.log(v ? '  OK  ' : '  FEHLT', n, v ? '' : more); };
const c = await cdp(+(CDP || PORT), t => t.type === 'page' && !/devtools:|^about:blank/.test(t.url), false);
const ev = code => c.page(`const $=s=>document.querySelector(s),$$=s=>[...document.querySelectorAll(s)];${code}`);
const until = async (code, ms = 15000) => { const end = Date.now() + ms; for (;;) { const v = await ev(`return ${code}`).catch(() => null); if (v || Date.now() > end) return v; await sleep(120); } };
const shot = async n => { const r = await Promise.race([c.call('Page.captureScreenshot', { format: 'png' }), sleep(15000)]); if (r?.result) fs.writeFileSync(path.join(shots, n + '.png'), Buffer.from(r.result.data, 'base64')); };
if (login) { await sleep(500); await ev(login).catch(() => {}); await sleep(1500); }
await until(`typeof App!=='undefined'&&typeof FileMan!=='undefined'&&document.readyState==='complete'`, 60000);
if (!CDP) await c.call('Emulation.setDeviceMetricsOverride', MOB ? { width: 360, height: 760, deviceScaleFactor: 1, mobile: true } : { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
// das Prüffenster bekommt nie den Fokus (UNFORGET_TEST_NOFOCUS); ohne diese Zeile kommt Getipptes nur manchmal an
if (!CDP) await c.call('Emulation.setFocusEmulationEnabled', { enabled: true });
if (MOB && !CDP) await ev(`App.mobile=true;document.documentElement.classList.add('mobile');return 1`);
// die Prüfung sucht deutsche Beschriftungen; am Ende steht die Sprache wieder wie vorher
const LANG = await ev(`const l=I18n.lang;I18n.setLang('de');return l`);
// Handy mit 360 dp und mit großer Schrift (412 dp und 360 dp bei 130 %), beide Sprachen: kein Knopf abgeschnitten
async function narrow(n) {
  if (!MOB || CDP) return;
  for (const w of [360, 317, 277]) for (const l of ['en', 'de']) {
    await c.call('Emulation.setDeviceMetricsOverride', { width: w, height: 585, deviceScaleFactor: 1, mobile: true });
    // die Kopfzeile wird beim Umschalten nicht neu gezeichnet: Beschriftungen selbst übersetzen
    const r = await ev(`const b=$$('#extView .xv-acts .xv-tbtn'),de=b.map(x=>x.dataset.de??=x.textContent);I18n.setLang('${l}');b.forEach((x,i)=>x.textContent=T(de[i]));await new Promise(r=>setTimeout(r,300));
      return {t:b.map(x=>x.textContent).join(' | '),out:$$('#extView .xv-top button').filter(b=>b.offsetParent&&(r=>r.left<0||r.right>innerWidth||b.scrollWidth>b.clientWidth+1)(b.getBoundingClientRect())).map(b=>b.textContent||b.title)}`);
    ok(`${n}: ${w} px, ${r.t}: Knöpfe ganz zu sehen`, !r.out.length, r.out.join(', ')); await shot(`schmal-${n}-${w}-${l}`);
  }
  await c.call('Emulation.setDeviceMetricsOverride', { width: 360, height: 760, deviceScaleFactor: 1, mobile: true });
}
await ev(`window.__toast=[];const t=Files.toast;Files.toast=(...a)=>{window.__toast.push(a.map(x=>x?.textContent??String(x)).join(''));return t(...a)};return 1`).catch(() => {});

// Frische Instanz kennt keinen Ordner: den Testordner als Bibliothek anmelden, sonst ist er kein beschreibbarer Speicherort.
if (!CDP) await ev(`await Api.invoke('library_add',{path:${JSON.stringify(DIR)},area:'documents'}).catch(()=>{});return 1`);

// frischer Server fragt den Verwalter einmal nach der täglichen Updatesuche; das Fenster läge sonst über dem Dokument
if (login) { const no = `[...document.querySelectorAll('.ask-back button')].find(b=>b.textContent.trim()==='Nein')`; if (await until(`!!${no}`, 20000)) await ev(`${no}.click();return 1`); }

const openDoc = async (n, pw) => {
  await ev(`ExtView.close(true);App.show('files');await sleep(200);FileMan.go(${JSON.stringify(DIR)});return 1`);
  const s = `$$('#fmBody .fm-item:not(.dir)').find(x=>x.dataset.path?.split(/[\\\\/]/).pop()===${JSON.stringify(n)})`;
  await until(`!!${s}`);
  await ev(`const e=${s};e?.click();await sleep(300);if(!ExtView.isOpen())e?.dispatchEvent(new MouseEvent('dblclick',{bubbles:true}));return 1`);
  if (pw) { await until(`!!$('#extView .dvw-pw')`); await ev(`$('#extView .dvw-pw').value=${JSON.stringify(pw)};$('#extView .dvw-pwrow button').click();return 1`); }
  return until(`!!$('#extView .xv-edit-btn:not([hidden]):not(:disabled)')`);
};
const start = async () => { await ev(`$('#extView .xv-edit-btn').click();return 1`); return until(`!!$('#extView.editing .xv-acts .xv-tbtn:not(:disabled)')&&ExtView.editing()&&!!$('#extView iframe[src*=editframe]')&&!$('#extView .xv-more')?.disabled&&$$('#extView .xv-save').length===1&&($('#extView .xv-more')||$('#extView .dvw-note:not([hidden])'))&&true`); };
const type = async (find, text) => {
  // der Rahmen steht kurz vor dem Freischalten schon da: erst tippen, wenn sich der Text wirklich ändern lässt
  for (let k = 0; k < 60 && !await c.inFrame(`return !!document.querySelector('[contenteditable]:not([contenteditable=false])')`).catch(() => false); k++) await sleep(100);
  const p = await c.inFrame(at(find)), o = await ev(`const r=$('#extView .dvw-frame').getBoundingClientRect();return{x:r.left,y:r.top}`);
  if (!p) return false;
  await c.click(o.x + p.x, o.y + p.y); await sleep(150);
  await c.type(text); await sleep(250);
  return until('ExtView.dirty()', 4000);
};
const save = async () => { await ev(`window.__toast.length=0;$('#extView .xv-save').click();return 1`); };
const saved = () => until(`!ExtView.editing()&&!!$('#extView .xv-edit-btn:not([hidden])')`);
const btn = t => `$$('.ask-back button').find(b=>b.textContent.trim()===${JSON.stringify(t)})`;
const press = async t => { const v = await until(`!!${btn(t)}`, 6000); if (v) await ev(`${btn(t)}.click();return 1`); return v; };
const text = (n, pw) => { const d = open(get(n), n, undefined, pw); try { return d.text(); } finally { d.close(); } };

try {
  for (const n of ['muster.docx', 'muster.odt']) {
    console.log('==', n);
    ok('öffnet, „Bearbeiten“ da', await openDoc(n));
    if (!await start()) { ok('Bearbeiten startet', false, await ev(`return $('#extView .xv-stage').textContent+' | '+$('#extView .xv-acts').textContent`)); await shot(n + '-start'); continue; }
    ok('Bearbeiten startet', true);
    ok('schreiben', await type('Normaler Text', 'NEU äöü€ '));
    await shot(n + '-schreiben'); if (n === 'muster.docx') await narrow(n);
    await ev(`$$('#extView .xv-acts button')[0].click();return 1`);
    for (let k = 0; k < 40 && await ev('return ExtView.dirty()'); k++) await ev(`const b=$$('#extView .xv-acts button')[0];if(!b.disabled)b.click();await sleep(60);return 1`);
    ok('rückgängig bis zum Anfang', !await ev('return ExtView.dirty()'));
    for (let k = 0; k < 40 && await ev(`return !$('#extView .xv-redo').disabled`); k++) await ev(`$('#extView .xv-redo').click();await sleep(60);return 1`);
    ok('wiederholen', await ev('return ExtView.dirty()'));
    await save();
    ok('gespeichert', await saved(), await ev(`return $('.ask-back')?.textContent||''`));
    ok('Text in der Datei', text(n).includes('NEU äöü€'), text(n).slice(0, 120));
    const m = `(()=>{const b=$('#extView .xv-more');b.click();return $$('.ctxmenu button,.ctxmenu [role=menuitem]').map(x=>x.textContent.trim())})()`;
    await until(`!!$('#extView .xv-more')`); await sleep(500);
    const items = await ev(`return ${m}`);
    ok('Menü bietet „Original wiederherstellen“', items.some(x => /Original wiederherstellen/.test(x)), JSON.stringify(items));
    await shot(n + '-menue');
    await ev(`$$('.ctxmenu button,.ctxmenu [role=menuitem]').find(x=>/Original wiederherstellen/.test(x.textContent))?.click();return 1`);
    await press('Wiederherstellen');
    for (let k = 0; k < 100 && Buffer.compare(get(n), fx(n)); k++) await sleep(150);
    ok('Original Byte für Byte zurück', Buffer.compare(get(n), fx(n)) === 0);
  }

  console.log('== Konflikt');
  await openDoc('konflikt.docx'); await start();
  ok('schreiben', await type('Normaler Text', 'MEINS '));
  const fremd = Buffer.from(mk.zip(z)); put('konflikt.docx', fremd);
  await save();
  ok('Rückfrage „inzwischen geändert“', await until(`!!$('.ask-back')&&/inzwischen geändert/.test($('.ask-back').textContent)`));
  await shot('konflikt');
  await press('Als Kopie speichern');
  ok('als Kopie gespeichert', await saved());
  ok('fremde Änderung unberührt', Buffer.compare(get('konflikt.docx'), fremd) === 0);
  const kopie = list().find(x => /^konflikt.+\.docx$/.test(x));
  ok('Kopie enthält meinen Text', !!kopie && text(kopie).includes('MEINS'), String(kopie));

  console.log('== Datei inzwischen weg');
  put('weg.docx', fx('muster.docx')); await openDoc('weg.docx'); await start();
  ok('schreiben', await type('Normaler Text', 'RETTE '));
  weg('weg.docx');
  await save();
  ok('klarer Satz, kein Überschreiben', await until(`!!$('.ask-back')&&/nicht mehr da/.test($('.ask-back').textContent)&&/noch offen/.test($('.ask-back').textContent)`) && !await ev(`return /os error|Überschreiben/.test($('.ask-back').textContent)`), await ev(`return $('.ask-back')?.textContent||''`));
  await shot('weg');
  await press('Als Kopie speichern');
  ok('als Kopie gespeichert', await saved());
  const rest = list().find(x => /^weg.+\.docx$/.test(x));
  ok('Kopie enthält meinen Text, Datei bleibt weg', !!rest && text(rest).includes('RETTE') && !list().includes('weg.docx'), String(rest));

  console.log('== Abbrechen');
  await openDoc('muster.docx'); await start(); await type('Normaler Text', 'WEG ');
  await ev(`ExtView.close();return 1`);
  ok('Schließen fragt nach', await press('Verwerfen'));
  await until('!ExtView.isOpen()', 4000);
  ok('nichts gespeichert', Buffer.compare(get('muster.docx'), fx('muster.docx')) === 0);

  console.log('== Formularfeld');
  await openDoc('formular.docx'); ok('Bearbeiten startet', await start());
  const absatz = () => c.inFrame(`return document.querySelectorAll('x-p[data-odr-id]').length`), RET = ['Enter', 'Enter', 13, 0, '\r'], BK = ['Backspace', 'Backspace', 8], HOME = ['Home', 'Home', 36], ENTF = ['Delete', 'Delete', 46], END = ['End', 'End', 35];
  await type('Feldinhalt', 'X');
  const n0 = await absatz();
  await ev('window.__toast.length=0;return 1');
  await c.key(...RET); await sleep(200);
  ok('Enter im Feld gesperrt, mit Hinweis', await absatz() === n0 && (await until('window.__toast.some(t=>/lässt sich hier nicht/.test(t))', 3000)));
  // Einfügen ohne die echte Zwischenablage: dasselbe Ereignis, das der Browser schickt
  const paste = t => c.inFrame(`const d=new DataTransfer();d.setData('text/plain',${JSON.stringify(t)});const e=new InputEvent('beforeinput',{inputType:'insertFromPaste',dataTransfer:d,bubbles:true,cancelable:true,composed:true});getSelection().anchorNode.parentElement.dispatchEvent(e);return e.defaultPrevented`);
  await paste('Zeilenanfang\nzwei'); await sleep(200); ok('mehrzeilig einfügen im Feld gesperrt', await absatz() === n0 && !await c.inFrame(`return /Zeilenanfang/.test(document.body.textContent)`));
  await paste('Eingefügt'); await sleep(200); ok('einzeilig einfügen geht', await c.inFrame(`return /Eingefügt/.test(document.body.textContent)`));
  await c.key(...HOME); await c.key(...BK); await sleep(200); ok('Rücktaste am Feldanfang verbindet nicht', await absatz() === n0);
  await c.key(...END); await c.key(...ENTF); await sleep(200); ok('Entf am Feldende verbindet nicht', await absatz() === n0);
  await type('Danach steht das', 'Y'); await c.key(...HOME); await c.key(...BK); await sleep(200); ok('Rücktaste hinter dem Feld verbindet nicht', await absatz() === n0);
  await c.key(...END); await c.key(...RET); await sleep(200); ok('Enter daneben geht', await absatz() === n0 + 1);
  await c.type('neu'); await c.key(...HOME); await c.key(...BK); await sleep(200); ok('Rücktaste daneben verbindet wieder', await absatz() === n0);
  // Tabellenzelle leeren: der Absatz darin muss bleiben (prüft das Speichern)
  await type('Miete', 'Z'); await c.key(...END); await c.key('Home', 'Home', 36, 8); for (let k = 0; k < 3; k++) { await c.key(...BK); await sleep(100); }
  ok('Zelle geleert', !await c.inFrame(`return /Miete/.test(document.body.textContent)`) && await absatz() === n0);
  await c.key('a', 'KeyA', 65, 2); await c.key(...BK); await sleep(300); ok('alles markieren und löschen gesperrt', await absatz() === n0);
  await shot('formular'); await save();
  ok('gespeichert', await saved(), await ev(`return $('.ask-back')?.textContent||window.__toast.join()`));
  const fx1 = unzip(get('formular.docx')).find(e => e[0] === 'word/document.xml')[1].toString('utf8');
  ok('Feld hat einen Absatz', (/<w:sdtContent>([\s\S]*?)<\/w:sdtContent>/.exec(fx1)?.[1].match(/<w:p[ >]/g) || []).length === 1 && fx1.includes('X'));

  if (SRV) {
    console.log('== Tab neu laden');
    await openDoc('muster.docx'); await start(); await type('Normaler Text', 'WEG ');
    const frage = new Promise(r => { c.hooks.push(d => { if (d.method === 'Page.javascriptDialogOpening') { r(d.params.type); c.call('Page.handleJavaScriptDialog', { accept: false }); } }); setTimeout(() => r(''), 5000); });
    c.call('Page.reload');
    const art = await frage; await sleep(300);
    ok('Browser fragt nach, Änderungen bleiben', art === 'beforeunload' && await ev('return ExtView.dirty()'), art);
    await ev('ExtView.close();return 1'); await press('Verwerfen'); await until('!ExtView.isOpen()', 4000);
  }

  console.log('== Passwort');
  ok('öffnet mit Passwort', await openDoc('passwort.docx', 'test')); ok('Bearbeiten startet', await start());
  await type('Normaler Text', 'GEHEIM '); await save(); await saved();
  let zu = false; try { text('passwort.docx', 'falsch'); } catch { zu = true; }
  ok('gespeichert, Passwort gilt weiter', zu && text('passwort.docx', 'test').includes('GEHEIM'));

  console.log('== nachverfolgte Änderungen');
  const vor = get('verfolgt.docx');
  await openDoc('verfolgt.docx'); ok('Hinweis', await start() && await ev(`return !$('#extView .dvw-note').hidden&&$('#extView .xv-save').textContent==='Als Kopie speichern'`));
  await type('Normaler Text', 'KOPIE '); await shot('verfolgt'); await save(); await saved();
  const k2 = list().find(x => /^verfolgt.+\.docx$/.test(x));
  ok('nur Kopie, Original unverändert', !!k2 && text(k2).includes('KOPIE') && Buffer.compare(get('verfolgt.docx'), vor) === 0, String(k2));
  await ev('ExtView.close(true);return 1');

  console.log('== digital unterschrieben');
  for (const n of ['unterschrift.docx', 'unterschrift-paket.docx', 'unterschrift.odt']) {
    put(n, fx(n)); await openDoc(n);
    ok(n + ': Hinweis', await start() && await ev(`return /digital unterschrieben/.test($('#extView .dvw-note:not([hidden])')?.textContent)&&$('#extView .xv-save').textContent==='Als Kopie speichern'`));
    await type('Normaler Text', 'KOPIE '); await shot(n);
    await narrow(n);
    await save(); await saved();
    const [a, e] = [n.slice(0, n.lastIndexOf('.')), n.slice(n.lastIndexOf('.'))], k = list().find(x => x !== n && x.startsWith(a + ' ') && x.endsWith(e));
    ok(n + ': Kopie ohne Unterschrift, Original unverändert', !!k && text(k).includes('KOPIE') && !unzip(get(k)).some(x => /signatures?|sigs|psds/i.test(x[0])) && Buffer.compare(get(n), fx(n)) === 0, String(k));
    await ev('ExtView.close(true);return 1');
  }
} catch (e) { ok('Ablauf', false, e.stack.split('\n').slice(0, 3).join(' ')); await shot('fehler'); }
await ev(`I18n.setLang('${LANG}');return 1`).catch(() => {});
ok('keine JS-Fehler', !c.errs.length, c.errs.slice(0, 5).join(' | '));
ok('keine CSP-Verstöße', !c.csps.length, [...new Set(c.csps)].slice(0, 3).join(' | ').slice(0, 500));
console.log(bad ? `${bad} FEHLER` : 'alles in Ordnung', '– Bilder:', shots);
process.exit(bad ? 1 : 0);
