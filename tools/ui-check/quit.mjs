// Beenden der PC-App mit ungespeicherten Änderungen (tray.rs ask_quit, main.js mayQuit, extview.js) – eigene Instanz,
// eigener Datenordner und eigenes WebView2-Profil; die installierte App bleibt unberührt. Nur Windows.
//   node tools/ui-check/quit.mjs [--exe <unforget.exe>] [--port <n>] [--out <ordner>] [--only <teil,…>]
// Geprüft für docx und txt: Fenster schließen (X) mit „im Hintergrund weiterlaufen“ aus → Abbrechen / Verwerfen /
// Speichern, Speichern schlägt fehl; „Beenden“ in der Frage beim ersten Schließen; vor einem Update; nichts offen;
// Oberfläche hängt; Server-Ansicht. „Beenden“ am Symbol unten rechts nimmt denselben Weg wie das X (ask_quit).
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { ROOT, open, cdp, sleep, at } from '../edit-probe/lib.mjs';

const argv = process.argv.slice(2), opt = (n, d) => { const i = argv.indexOf(n); return i >= 0 ? argv[i + 1] : d; };
const EXE = opt('--exe', path.join(ROOT, 'src-tauri/target/debug/unforget.exe')), ONLY = opt('--only', '');
const OUT = opt('--out', path.join(os.tmpdir(), 'uf-quit'));
let port = +opt('--port', 9351), bad = 0;
const ok = (n, v, more = '') => { if (!v) bad++; console.log(v ? '  OK  ' : '  FEHLT', n, v ? '' : more); };
fs.rmSync(OUT, { recursive: true, force: true, maxRetries: 5 });
const FX = path.join(ROOT, 'tools/test-formats/office/muster.docx'), TXT = 'Erste Zeile\r\n';

// Fenster dieses einen Prozesses: close = X, dlg = Windows-Frage da?, yes/no = Knopf darin
const PS = path.join(os.tmpdir(), `uf-quit-${process.pid}.ps1`);
fs.writeFileSync(PS, `param([uint32]$id,[string]$do)
Add-Type @'
using System;using System.Text;using System.Collections.Generic;using System.Runtime.InteropServices;
public class W{delegate bool P(IntPtr h,IntPtr l);[DllImport("user32")]static extern bool EnumWindows(P p,IntPtr l);[DllImport("user32")]static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);[DllImport("user32",CharSet=CharSet.Unicode)]static extern int GetClassName(IntPtr h,StringBuilder s,int n);[DllImport("user32",CharSet=CharSet.Unicode)]static extern int GetWindowText(IntPtr h,StringBuilder s,int n);[DllImport("user32")]public static extern bool IsWindowVisible(IntPtr h);[DllImport("user32")]public static extern bool PostMessage(IntPtr h,uint m,IntPtr w,IntPtr l);
public static List<string> All(uint pid){var r=new List<string>();EnumWindows((h,l)=>{uint p;GetWindowThreadProcessId(h,out p);if(p==pid&&IsWindowVisible(h)){var c=new StringBuilder(200);var t=new StringBuilder(200);GetClassName(h,c,200);GetWindowText(h,t,200);r.Add(h.ToInt64()+"|"+c+"|"+t);}return true;},IntPtr.Zero);return r;}}
'@
$all=[W]::All($id); $dlg=$all|?{$_ -match '\\|#32770\\|'}|select -First 1; $main=$all|?{$_ -match '\\|Unforget' -and $_ -notmatch '#32770'}|select -First 1
switch($do){ 'close'{ if($main){[void][W]::PostMessage([IntPtr][int64]($main -split '\\|')[0],0x10,[IntPtr]::Zero,[IntPtr]::Zero);'1'} } 'dlg'{ if($dlg){'1'} }
 default{ if($dlg){[void][W]::PostMessage([IntPtr][int64]($dlg -split '\\|')[0],0x466,[IntPtr]$(if($do -eq 'yes'){1}else{2}),[IntPtr]::Zero);'1'} } }
`, 'utf8');
const win = (id, what) => execFileSync('powershell', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', PS, id, what], { encoding: 'utf8' }).trim() === '1';

async function app(name, { bg = false, env = {} } = {}) {
  const dir = path.join(OUT, name), docs = path.join(dir, 'Dokumente'), data = path.join(dir, 'daten'), p = port++;
  fs.mkdirSync(docs, { recursive: true }); fs.mkdirSync(data);
  fs.copyFileSync(FX, path.join(docs, 'a.docx')); fs.writeFileSync(path.join(docs, 'a.txt'), TXT);
  const proc = spawn(EXE, [], { stdio: 'ignore', env: { ...process.env, UNFORGET_DATA: data, UNFORGET_VIEW: 'files', UNFORGET_TEST_NOFOCUS: '1', UNFORGET_SYNC_BIND: `127.0.0.1:${p + 38700}`,
    WEBVIEW2_USER_DATA_FOLDER: path.join(data, 'wv2'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${p} --disable-features=CalculateNativeWinOcclusion --disable-backgrounding-occluded-windows`, ...env } });
  let gone = false; proc.on('exit', () => { gone = true; });
  const kill = () => { if (!gone) try { process.kill(proc.pid); } catch { /* weg */ } };
  process.on('exit', kill);
  const c = await cdp(p, t => t.type === 'page' && !/devtools:|^about:blank/.test(t.url), false);
  // Seite weg (App beendet) oder hängt: Antwort kommt nie
  const ev = (code, ms = 20000) => Promise.race([c.page(`const $=s=>document.querySelector(s),$$=s=>[...document.querySelectorAll(s)];${code}`), sleep(ms).then(() => { throw new Error('keine Antwort'); })]);
  const until = async (code, ms = 15000) => { const end = Date.now() + ms; for (;;) { const v = gone ? null : await ev(`return ${code}`, 3000).catch(() => null); if (v || gone || Date.now() > end) return v; await sleep(120); } };
  const ends = async (ms = 8000) => { for (const end = Date.now() + ms; !gone && Date.now() < end;) await sleep(50); return gone; };
  await until(`typeof App!=='undefined'&&typeof FileMan!=='undefined'&&document.readyState==='complete'`, 60000);
  await ev(`I18n.setLang('de');await Api.invoke('library_add',{path:${JSON.stringify(docs)},area:'documents'}).catch(()=>{});${bg === null ? '' : `await SettingsView.set('bgRun',${bg});`}return 1`);
  const btn = t => `$$('.ask-back button').find(b=>b.textContent.trim()===${JSON.stringify(t)})`;
  const press = async t => { const v = await until(`!!${btn(t)}`, 6000); if (v) await ev(`${btn(t)}.click();return 1`, 2000).catch(() => {}); return !!v; };
  const change = async ext => {
    await ev(`App.show('files');await sleep(200);FileMan.go(${JSON.stringify(docs)});return 1`);
    const s = `$$('#fmBody .fm-item:not(.dir)').find(x=>x.dataset.path?.endsWith('a.${ext}'))`;
    await until(`!!${s}`);
    await ev(`const e=${s};e.click();await sleep(300);if(!ExtView.isOpen())e.dispatchEvent(new MouseEvent('dblclick',{bubbles:true}));return 1`);
    await until(`!!$('#extView .xv-edit-btn:not([hidden]):not(:disabled)')`);
    await ev(`$('#extView .xv-edit-btn').click();return 1`);
    if (ext === 'txt') {
      await until(`!!$('#extView textarea')`);
      await ev(`const t=$('#extView textarea');t.focus();t.value='NEU '+t.value;t.dispatchEvent(new Event('input',{bubbles:true}));return 1`);
      // 1.4.0 kennt ExtView.dirty() noch nicht
      return await ev(`return ExtView.dirty?ExtView.dirty():ExtView.editing()`);
    }
    await until(`!!$('#extView iframe[src*=editframe]')`);
    for (let k = 0; k < 80 && !await c.inFrame(`return !!document.querySelector('[contenteditable]:not([contenteditable=false])')`).catch(() => false); k++) await sleep(100);
    await sleep(300);
    const q = await c.inFrame(at('Normaler Text')), o = await ev(`const r=$('#extView .dvw-frame').getBoundingClientRect();return{x:r.left,y:r.top}`);
    await c.click(o.x + q.x, o.y + q.y); await sleep(150); await c.type('NEU ');
    return !!await until('ExtView.dirty()', 5000);
  };
  const file = ext => path.join(docs, 'a.' + ext);
  const text = ext => { if (ext === 'txt') return fs.readFileSync(file(ext), 'utf8'); const d = open(fs.readFileSync(file(ext)), 'a.docx'); try { return d.text(); } finally { d.close(); } };
  const native = async (ms = 9000) => { for (const end = Date.now() + ms; Date.now() < end;) if (win(proc.pid, 'dlg')) return true; return false; };
  return { port: p, ev, until, ends, press, change, file, text, native, c, kill, close: () => win(proc.pid, 'close'), win: w => win(proc.pid, w), gone: () => gone };
}
const ASK = `!!$('.ask-back')&&/ungespeicherte Änderungen/.test($('.ask-back').textContent)`;

async function editor(ext) {
  const a = await app(ext), alt = a.text(ext);
  ok(`${ext}: Änderung offen`, await a.change(ext));
  a.close();
  ok(`${ext}: X fragt nach`, await a.until(ASK, 6000), a.gone() ? 'App ist ohne Frage beendet, Änderung verloren' : '');
  if (a.gone()) return;
  a.close(); await sleep(1200);
  ok(`${ext}: zweites X, nur eine Frage`, await a.ev(`return $$('.ask-back').length===1`));
  await a.press('Abbrechen'); await sleep(500);
  ok(`${ext}: Abbrechen lässt alles offen`, !a.gone() && await a.ev('return ExtView.dirty()') && a.text(ext) === alt);
  // echter Fehler beim Speichern: an der Stelle der Zwischendatei liegt ein Ordner
  const im = path.join(path.dirname(a.file(ext)), `.a.${ext}.uf-speichern`);
  fs.mkdirSync(im); fs.writeFileSync(path.join(im, 'x'), 'x');
  a.close(); await a.press('Speichern'); await sleep(2000);
  const msg = await a.ev(`return $$('.ask-back').map(x=>x.textContent).join()+$$('.toast').map(x=>x.textContent).join()`);
  ok(`${ext}: Speichern schlägt fehl, App und Änderung bleiben`, !a.gone() && await a.ev('return ExtView.dirty()') && a.text(ext) === alt, msg);
  console.log('     Meldung:', msg.slice(0, 160));
  await a.ev(`$$('.ask-back button').forEach(b=>b.click());return 1`); await sleep(300);
  fs.rmSync(im, { recursive: true });
  a.close(); await a.press('Speichern');
  ok(`${ext}: gespeichert und beendet`, await a.ends() && a.text(ext).includes('NEU '), a.text(ext).slice(0, 80));
  const b = await app(ext + '-verwerfen'); await b.change(ext); b.close(); await b.press('Verwerfen');
  ok(`${ext}: Verwerfen beendet, Datei unverändert`, await b.ends() && b.text(ext) === alt);
}

const teile = {
  docx: () => editor('docx'), txt: () => editor('txt'),
  async erste() {
    const a = await app('erste', { bg: null });
    ok('erste: Änderung offen', await a.change('txt'));
    a.close();
    ok('erste: „Beenden“ in der ersten Frage', await a.press('Beenden'));
    ok('erste: fragt nach Änderungen', await a.until(ASK, 6000));
    await a.press('Abbrechen'); await sleep(500);
    ok('erste: Abbrechen lässt alles offen', !a.gone() && await a.ev('return ExtView.dirty()'));
    a.close();
    ok('erste: Antwort nicht gemerkt, fragt wieder', await a.press('Beenden')); await a.press('Speichern');
    ok('erste: gespeichert und beendet', await a.ends() && a.text('txt').startsWith('NEU '));
  },
  async update() {
    const a = await app('update');
    ok('update: Änderung offen', await a.change('docx'));
    // Update vortäuschen, nichts laden
    await a.ev(`window.__upd=0;const i=Api.invoke;Api.invoke=(n,x)=>n==='update_check'?Promise.resolve({version:'9.9.9',current:'1'}):n==='update_install'?(window.__upd++,Promise.resolve()):i(n,x);Update.check(true);return 1`);
    await a.press('Jetzt installieren');
    ok('update: fragt vorher', await a.until(ASK, 6000) && await a.ev('return window.__upd===0'));
    await a.press('Abbrechen'); await sleep(500);
    ok('update: Abbrechen installiert nicht', await a.ev('return window.__upd===0&&ExtView.dirty()'));
    await a.ev('Update.check(true);return 1'); await a.press('Jetzt installieren'); await a.press('Speichern');
    ok('update: erst gespeichert, dann installiert', await a.until('window.__upd===1', 8000) && a.text('docx').includes('NEU '));
    a.kill(); await a.ends();
  },
  // echte Prüfung und echtes Herunterladen von einem Server auf 127.0.0.1; das Paket ist nicht gültig signiert, darum
  // wird nie ein Installationsprogramm gestartet
  async updateecht() {
    const http = await import('node:http');
    let loads = 0;
    const s = http.createServer((q, r) => {
      if (q.url === '/paket') { loads++; r.setHeader('content-length', 200000); return r.end(Buffer.alloc(200000, 65)); }
      r.setHeader('content-type', 'application/json');
      r.end(JSON.stringify({ version: '99.0.0', notes: 'Prüfung', platforms: { 'windows-x86_64': { url: `http://127.0.0.1:${s.address().port}/paket`, signature: 'AAAA' } } }));
    });
    await new Promise(r => s.listen(0, '127.0.0.1', r));
    const a = await app('updateecht', { env: { UNFORGET_UPDATE_URL: `http://127.0.0.1:${s.address().port}/latest.json` } });
    ok('echtes Update: Änderung offen', await a.change('docx'));
    await a.ev('Update.check(true);return 1');
    ok('echtes Update: neue Version gefunden', await a.until(`/99\\.0\\.0/.test($('.ask-back')?.textContent)`), await a.ev(`return $('.ask-back')?.textContent||''`));
    await a.press('Jetzt installieren');
    ok('echtes Update: fragt vorher, lädt noch nichts', await a.until(ASK, 6000) && loads === 0);
    await a.press('Abbrechen'); await sleep(800);
    ok('echtes Update: Abbrechen lädt nichts, Änderung bleibt', loads === 0 && await a.ev('return ExtView.dirty()'));
    await a.ev('Update.check(true);return 1'); await a.press('Jetzt installieren'); await a.press('Speichern');
    ok('echtes Update: gespeichert, dann geladen, falsche Signatur abgelehnt', await a.until(`/nicht richtig signiert/.test($$('.ask-back').at(-1)?.textContent)&&!/minisign/.test($$('.ask-back').at(-1)?.textContent)`, 20000) && loads === 1 && a.text('docx').includes('NEU ') && !a.gone(), `${loads} ` + await a.ev(`return $$('.ask-back').map(x=>x.textContent).join()`));
    console.log('     Meldung:', await a.ev(`return $$('.ask-back').at(-1)?.textContent`));
    a.kill(); await a.ends(); s.close();
  },
  async haengt() {
    for (const bg of [false, null]) {
      const n = bg === null ? 'hängt (erstes Schließen)' : 'hängt', a = await app(bg === null ? 'haengt0' : 'haengt', { bg });
      await a.change('txt');
      a.c.call('Runtime.evaluate', { expression: 'while(true);' }); await sleep(300);
      a.close();
      ok(`${n}: Windows-Frage kommt`, await a.native());
      a.win('no'); await sleep(1500);
      ok(`${n}: Abbrechen lässt die App offen`, !a.gone());
      a.close(); await a.native(); a.win('yes');
      ok(`${n}: „Trotzdem beenden“ geht`, await a.ends());
      a.kill();
    }
  },
  // Server-Ansicht im selben Fenster: kleine Seite statt eines Servers, meldet offene Änderungen
  async server() {
    const http = await import('node:http');
    const s = http.createServer((q, r) => { r.setHeader('content-type', 'text/html'); r.end('<script>let offen=true;const ExtView={dirty:()=>offen}</script>Server'); });
    await new Promise(r => s.listen(0, '127.0.0.1', r));
    const url = `http://127.0.0.1:${s.address().port}/`;
    for (const offen of [true, false]) {
      const a = await app('server' + (offen ? '1' : '0'));
      await a.ev(`await SettingsView.set('serverUrl',${JSON.stringify(url)});await Api.invoke('server_view',{show:true,top:40});return 1`); await sleep(1500);
      if (!offen) { const c2 = await cdp(a.port, t => t.url.startsWith(url), false); await c2.page('offen=false;return 1'); }
      a.close();
      if (offen) {
        ok('server: offene Änderung, Windows-Frage kommt', await a.native());
        a.win('no'); await sleep(1000); ok('server: Abbrechen lässt die App offen', !a.gone());
        a.close(); await a.native(); a.win('yes');
        ok('server: „Trotzdem beenden“ geht', await a.ends());
      } else ok('server: nichts offen, beendet ohne Frage', await a.ends(5000));
      a.kill();
    }
    s.close(); s.closeAllConnections();
  },
  async leer() {
    const a = await app('leer');
    a.close();
    ok('nichts offen: beendet ohne Frage', await a.ends(4000));
  },
};
for (const [n, f] of Object.entries(teile)) if (!ONLY || ONLY.split(',').includes(n)) try { console.log('==', n); await f(); } catch (e) { ok(n + ': Ablauf', false, String(e.stack).split('\n').slice(0, 3).join(' ')); }
fs.rmSync(PS, { force: true });
console.log(bad ? `${bad} FEHLER` : 'alles in Ordnung');
process.exit(bad ? 1 : 0);
