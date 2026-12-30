// Erste Fotosuche nach dem Start messen (A6.1, A6.2) und die Zeilen bei 360 dp mit 130 % Schrift ansehen (A6.4).
// Eigener Server auf 127.0.0.1 mit eigenem Datenordner, Browser ohne Fenster, nur Prüfbilder.
//   node tools/ui-check/search-first.mjs --photos <ordner> [--exe <unforget-server>] [--out <ordner>] [--port <n>] [--nur-bilder]
// Je zwei Neustarts ohne und mit Last (ein Rechen-Prozess je Kern): sofort suchen und nach einer Wartezeit suchen.
// Prüfgrenze: in unter 1 s stehen Treffer oder der Hinweis da; ist die Inhaltssuche geladen, die Treffer selbst.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { ROOT, cdp, sleep, browser } from '../edit-probe/lib.mjs';

const argv = process.argv.slice(2), opt = (n, d) => { const i = argv.indexOf(n); return i >= 0 ? argv[i + 1] : d; };
const PORT = +opt('--port', 9371), URL0 = `http://127.0.0.1:${PORT + 100}/`, OUT = opt('--out', path.join(os.tmpdir(), 'uf-search-first'));
const EXE = opt('--exe', path.join(ROOT, 'src-tauri/target/debug/unforget-server.exe')), PHOTOS = opt('--photos');
if (!PHOTOS || !fs.existsSync(PHOTOS)) throw new Error('--photos <ordner mit Prüfbildern> fehlt');
const data = path.join(OUT, 'daten'), lib = path.join(OUT, 'fotos');
for (const d of [data, lib]) fs.rmSync(d, { recursive: true, force: true, maxRetries: 20, retryDelay: 250 });
fs.mkdirSync(data, { recursive: true });
fs.cpSync(PHOTOS, lib, { recursive: true });
const WORT = opt('--wort', 'Rechnung');
let fails = 0;
const check = (ok, what, info = '') => { if (!ok) fails++; console.log(`${ok ? 'OK    ' : 'FEHLER'} ${what}${info ? ' – ' + info : ''}`); };

let srv = null, load = [];
const stopLoad = () => { load.forEach(p => p.kill()); load = []; };
const stopSrv = () => new Promise(r => { if (!srv || srv.exitCode != null) return r(); srv.once('exit', r); srv.kill(); });
process.on('exit', () => { stopLoad(); try { srv?.kill(); } catch { /* weg */ } });
async function startSrv(first) {
  srv = spawn(EXE, ['--data', data, '--listen', `127.0.0.1:${PORT + 100}`, '--ui', path.join(ROOT, 'ui'), '--no-samba'], { stdio: ['ignore', 'pipe', 'ignore'], env: { ...process.env, UNFORGET_SYNC_BIND: `127.0.0.1:${PORT + 38700}` } });
  let out = '';
  srv.stdout.on('data', d => { out += d; });
  for (let i = 0; i < 1200; i++) {
    const code = /\b[A-HJ-NP-Z2-9]{8}\b/.exec(out)?.[0];
    if (first ? code : await fetch(URL0 + 'login').then(r => r.ok, () => false)) return code;
    await sleep(50);
  }
  throw new Error('Server startet nicht');
}
const code = await startSrv(true);
browser('C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', PORT, path.join(OUT, 'edge'), URL0 + 'login');
const c = await cdp(PORT, undefined, false);
await sleep(1000);
await c.page(`await fetch('/login',{method:'POST',body:new URLSearchParams({code:'${code}',user:'pruefer',pass:'pruef-${process.pid}-lokal'})});return 1`);
const ready = async () => { for (let i = 0; i < 400; i++) { if (await c.page(`return typeof Timeline!=='undefined'&&!!document.querySelector('#tlSearch')&&!!Timeline.current?.().data?.ids?.length`).catch(() => false)) return; await sleep(50); } throw new Error('Oberfläche ohne Fotos'); };
const go = async () => { await c.call('Page.navigate', { url: URL0 }); await sleep(150); await ready(); };
await c.call('Page.navigate', { url: URL0 });
await sleep(1500);
await c.page(`await Api.invoke('library_add',{path:${JSON.stringify(lib)}});return 1`);
let st;
for (let i = 0; i < 300; i++) { st = await c.page(`return Api.invoke('clip_status')`); if (st.total > 0 && st.done >= st.total) break; await sleep(1000); }
check(st.available && st.done === st.total && st.done > 0, 'Bildinhalte eingelesen', JSON.stringify(st));

// Suche über das Suchfeld wie getippt; misst ab der Eingabe (mit der Verzögerung beim Tippen)
const find = q => c.page(`const i=document.querySelector('#tlSearch');const t0=performance.now();i.focus();i.value=${JSON.stringify(q)};i.dispatchEvent(new Event('input',{bubbles:true}));
  let some=null,hits=null,done=null,hint=false;const alt=Timeline.current().data;
  while(performance.now()-t0<60000){const n=document.querySelector('#tlNote'),d=Timeline.current().data,neu=d!==alt||!n.hidden;
    const busy=!n.hidden&&!!n.querySelector('.spin');hint||=busy;
    if(neu&&some==null)some=performance.now()-t0; if(d!==alt&&hits==null)hits=performance.now()-t0; if(d!==alt&&!busy){done=performance.now()-t0;break} await new Promise(r=>setTimeout(r,10))}
  const d=Timeline.current().data;return{some:Math.round(some),hits:hits&&Math.round(hits),done:Math.round(done),hint,n:d.ids.length,sec:d.sec||null}`);
const text = r => `erste Anzeige ${r.some} ms, erste Treffer ${r.hits} ms, fertig ${r.done} ms, Hinweis ${r.hint ? 'ja' : 'nein'}, ${r.n} Treffer`;
for (const busy of argv.includes('--nur-bilder') ? [] : [false, true]) {
  const tag = busy ? 'mit Last' : 'ohne Last';
  if (busy) load = os.cpus().map(() => spawn(process.execPath, ['-e', 'for(;;)Math.sqrt(Math.random())'], { stdio: 'ignore' }));
  for (const wait of [0, 12000]) {
    await stopSrv(); await startSrv(false); await go(); await sleep(wait);
    const a = await find(WORT);
    check(a.some < 1000 && a.hits != null && a.hits < 1000 && a.done != null && (wait ? a.done < 1000 : true), `${tag}, ${wait ? wait / 1000 + ' s nach dem Start' : 'sofort'}: erste Suche`, text(a));
    const b = await find('Baum');
    check(b.done < 1000, `${tag}: zweite Suche`, text(b));
  }
}
stopLoad();

// Ansehen: 360 dp, Schrift 130 % (wie der WebView am Handy: nur die Schrift wächst), dazu PC; hell und dunkel
// einmalige Frage nach Updates beantworten, sie verdeckt sonst alles
await go();
await c.page(`for(let i=0;i<300;i++){const b=[...document.querySelectorAll('button')].find(b=>b.offsetParent&&b.textContent.trim()==='Nein');if(b){b.click();break}await new Promise(r=>setTimeout(r,50))}await new Promise(r=>setTimeout(r,500));return 1`);
const shot = async n => fs.writeFileSync(path.join(OUT, n + '.png'), Buffer.from((await c.call('Page.captureScreenshot', { format: 'png' })).result.data, 'base64'));
const big = `document.querySelectorAll('[data-gross]').forEach(e=>{e.style.fontSize='';delete e.dataset.gross});for(const [e,f] of [...document.body.querySelectorAll('*')].map(e=>[e,parseFloat(getComputedStyle(e).fontSize)])){e.style.fontSize=f*1.3+'px';e.dataset.gross=1}`;
const cut = sel => c.page(`const w=innerWidth;return [...document.querySelectorAll(${JSON.stringify(sel)})].filter(e=>e.offsetParent&&e.textContent.trim()).filter(e=>{const r=document.createRange();r.selectNodeContents(e);const b=r.getBoundingClientRect();return b.right>w+1||b.left<-1||e.scrollWidth>e.clientWidth+1&&getComputedStyle(e).display!=='inline'}).map(e=>e.textContent.trim().slice(0,60))`);
for (const [name, w, hgt, mob] of [['360', 360, 760, true], ['pc', 1280, 800, false]]) for (const dark of [false, true]) {
  const t = `${name}-${dark ? 'dunkel' : 'hell'}`;
  await c.call('Emulation.setDeviceMetricsOverride', { width: w, height: hgt, deviceScaleFactor: mob ? 2 : 1, mobile: mob });
  await c.call('Emulation.setUserAgentOverride', { userAgent: mob ? 'Mozilla/5.0 (Linux; Android 15) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Mobile Safari/537.36' : 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36' });
  await c.call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: dark ? 'dark' : 'light' }] });
  await go(); await c.page(`App.show('photos');return 1`); await sleep(300); const s = await find(WORT); await sleep(700);
  check(s.n > 0 && s.sec?.some(x => x[0] === 'content'), `${t}: Treffer nach Bildinhalt`, text(s));
  if (mob) { await c.page(big + 'return 1'); await sleep(200); }
  const x = await cut('.thead b, .thead span');
  check(!x.length, `${t}: Überschriften der Suche nicht abgeschnitten`, x.join(' | '));
  await shot('suche-' + t);
  // Hinweis: die zweite Anfrage künstlich aufhalten
  await c.page(`const o=Api.invoke;window.o0=o;Api.invoke=(k,a)=>k==='search'?(a.quick?o(k,{...a}).then(d=>({...d,ids:d.ids.slice(0,2),day:d.day.slice(0,2),video:d.video.slice(0,2),t:d.t.slice(0,2),sec:undefined,pending:true})):new Promise(()=>{})):o(k,a);Timeline.reload();await sleep(700);${mob ? big.replace('document.body', `document.querySelector('#tlNote')`) : ''}return 1`);
  check(await c.page(`const n=document.querySelector('#tlNote');return !n.hidden&&n.getBoundingClientRect().height>20&&n.textContent.length>10`), `${t}: Hinweis sichtbar`);
  await shot('hinweis-' + t);
  // Freigaben mit langen Namen (Antwort des Servers nachgestellt, unter Windows gibt es keine Freigaben)
  await c.page(`Api.invoke=window.o0;const f=window.fetch;window.fetch=(u,o)=>String(u).endsWith('api/nas')?Promise.resolve(new Response(JSON.stringify({srvOnly:true,roots:[],samba:null,accounts:[{id:1,user:'pruefer',role:'admin'},{id:2,user:'Maximiliane-Musterfrau',role:'member'}],
    shares:[{id:1,name:'Maximiliane-Musterfrau',path:'/srv/daten/unforget/Freigaben/Maximiliane-Musterfrau/Eigene-Dateien',personal:2,show:true,trash:true,net:true,snapshots:true}],rights:[{share_id:1,account:2,level:2}],space:[{id:1,exists:true,size:123456789,free:5e11,total:1e12}],suggest:null}),{headers:{'content-type':'application/json'}})):f(u,o);
    App.show('shares');await sleep(900);${mob ? big : ''}return 1`);
  await sleep(200);
  const y = [...await cut('.nas-share .chip, .nas-share b, .nas-share .hint, .nas-share button'),
    ...await c.page(`return [...document.querySelectorAll('#shBody *')].filter(e=>e.offsetParent&&e.getBoundingClientRect().right>innerWidth+1).map(e=>'zu breit: '+e.tagName+' '+e.textContent.trim().slice(0,30))`)];
  check(await c.page(`return !!document.querySelector('.nas-share .chip')`) && !y.length, `${t}: Freigaben nicht abgeschnitten`, y.join(' | '));
  await shot('freigaben-' + t);
  if (mob) { await c.page(`document.querySelector('.nas-rights').scrollIntoView({block:'center'});return 1`); await sleep(200); await shot('rechte-' + t); }
}
check(!c.errs.length, 'keine JS-Fehler', c.errs.slice(0, 3).join(' | '));
console.log(fails ? `${fails} Fehler` : 'alles in Ordnung', '– Bilder in', OUT);
process.exit(fails ? 1 : 0);
