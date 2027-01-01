// Kommen neue Fotos bei geschlossener App von selbst zum PC, auch mehrere nacheinander? (Android, nur Emulator)
//   node tools/photo-wake.mjs --serial emulator-5554 [--apk <…-devtools.apk>] [--only 1,3] [--gap 8]
//   Fälle: 1 weggewischt, 2 von Android beendet, 3 kurz geöffnet, 4 Serie, 5 umgeschaltet, 6 Weckauftrag bei Android verloren
// Braucht: laufenden Emulator, APK mit --devtools, src-tauri/target/debug/unforget-server. Löscht die App-Daten im Emulator.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs'; import os from 'node:os'; import path from 'node:path'; import crypto from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { cdp } from './edit-probe/lib.mjs';
const ROOT = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const arg = (n, d) => { const i = process.argv.indexOf('--' + n); return i < 0 ? d : process.argv[i + 1]; };
const serial = arg('serial', ''), apk = arg('apk'), gap = +arg('gap', 8) * 1000, MAX = 60000, APP = 'com.skafuu.unforget';
if (!/^emulator-\d+$/.test(serial)) { console.error('--serial emulator-… fehlt (nur Emulatoren)'); process.exit(2); }
const sdk = process.env.ANDROID_HOME || path.join(process.env.LOCALAPPDATA || os.homedir(), 'Android', 'Sdk');
const ADB = path.join(sdk, 'platform-tools', process.platform === 'win32' ? 'adb.exe' : 'adb');
const adb = (...a) => execFileSync(ADB, ['-s', serial, ...a], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], maxBuffer: 1e8 });
const sh = c => { try { return adb('shell', c).trim(); } catch (e) { return 'ERR ' + (e.stdout || '') + (e.stderr || ''); } };
const sleep = ms => new Promise(r => setTimeout(r, ms));
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'uf-wake-')), ziel = path.join(tmp, 'ziel'), data = path.join(tmp, 'pc');
fs.mkdirSync(ziel); fs.mkdirSync(data);
const PORT = 9581, SYNC = 48581, URL_ = `http://127.0.0.1:${PORT}`;
const logf = path.join(tmp, 'server.log'), log = fs.openSync(logf, 'a');
const srv = spawn(path.join(ROOT, 'src-tauri/target/debug/unforget-server' + (process.platform === 'win32' ? '.exe' : '')),
  ['--data', data, '--listen', `127.0.0.1:${PORT}`, '--ui', path.join(ROOT, 'ui'), '--no-samba'],
  { stdio: ['ignore', log, log], env: { ...process.env, UNFORGET_SYNC_BIND: `127.0.0.1:${SYNC}`, UNFORGET_SYNC_HOSTS: '10.0.2.2' } });
// 8 x 8 Bildpunkte, grau; angehängte Zufallsbytes machen jedes Foto einmalig
const JPG = '/9j/4AAQSkZJRgABAQEAYABgAAD/2wBDAAMCAgMCAgMDAwMEAwMEBQgFBQQEBQoHBwYIDAoMDAsKCwsNDhIQDQ4RDgsLEBYQERMUFRUVDA8XGBYUGBIUFRT/2wBDAQMEBAUEBQkFBQkUDQsNFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBT/wAARCAAIAAgDASIAAhEBAxEB/8QAHwAAAQUBAQEBAQEAAAAAAAAAAAECAwQFBgcICQoL/8QAtRAAAgEDAwIEAwUFBAQAAAF9AQIDAAQRBRIhMUEGE1FhByJxFDKBkaEII0KxwRVS0fAkM2JyggkKFhcYGRolJicoKSo0NTY3ODk6Q0RFRkdISUpTVFVWV1hZWmNkZWZnaGlqc3R1dnd4eXqDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uHi4+Tl5ufo6erx8vP09fb3+Pn6/8QAHwEAAwEBAQEBAQEBAQAAAAAAAAECAwQFBgcICQoL/8QAtREAAgECBAQDBAcFBAQAAQJ3AAECAxEEBSExBhJBUQdhcRMiMoEIFEKRobHBCSMzUvAVYnLRChYkNOEl8RcYGRomJygpKjU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6goOEhYaHiImKkpOUlZaXmJmaoqOkpaanqKmqsrO0tba3uLm6wsPExcbHyMnK0tPU1dbX2Nna4uPk5ebn6Onq8vP09fb3+Pn6/9oADAMBAAIRAxEAPwAooooA/9k=';
const only = arg('only', '1,2,3,4,5,6').split(',').map(Number);
let bad = 0;
try {
  let cookie = '';
  const inv = async (cmd, a = {}) => {
    const r = await fetch(`${URL_}/api/${cmd}`, { method: 'POST', headers: { 'content-type': 'application/json', cookie, origin: URL_ }, body: JSON.stringify(a) });
    const t = await r.text(); if (!r.ok) throw new Error(`${cmd} ${r.status} ${t}`);
    try { return JSON.parse(t); } catch { return t; }
  };
  const phone = async () => {
    adb('forward', 'tcp:9582', `localabstract:webview_devtools_remote_${sh('pidof ' + APP)}`);
    const c = await cdp(9582, undefined, false);
    c.inv = (cmd, a = {}) => c.page(`return Api.invoke(${JSON.stringify(cmd)},${JSON.stringify(a)})`);
    return c;
  };
  const set = async (key, value) => { const c = await phone(); await c.inv('settings_set', { key, value }); c.close(); };
  const open = async () => { sh(`am start -W -n ${APP}/.MainActivity`); await sleep(4000); };
  const swipe = async () => {
    sh('input keyevent 3'); await sleep(1500); sh('input keyevent 187'); await sleep(2000);
    sh('input swipe 540 1200 540 100 200'); await sleep(2500); sh('input keyevent 3'); await sleep(1500);
  };
  // ohne .unforget-eingang: dort liegt ein Foto nur, solange es noch übertragen wird
  const list = d => fs.readdirSync(d, { withFileTypes: true }).filter(e => !e.name.startsWith('.')).flatMap(e => e.isDirectory() ? list(path.join(d, e.name)) : [e.name]);
  const jpg = Buffer.from(JPG, 'base64');
  let k = 0;
  const photo = () => {
    const n = `IMG_wake_${Date.now()}_${k++}.jpg`, l = path.join(tmp, n);
    fs.writeFileSync(l, Buffer.concat([jpg, crypto.randomBytes(3000)])); adb('push', l, '/data/local/tmp/' + n); fs.unlinkSync(l);
    const t = Date.now();
    sh(`mkdir -p /sdcard/DCIM/Camera; cp /data/local/tmp/${n} /sdcard/DCIM/Camera/${n}; rm /data/local/tmp/${n}; content call --uri content://media --method scan_file --arg /sdcard/DCIM/Camera/${n}`);
    return { n, t };
  };
  const wait = async p => { while (Date.now() - p.t < MAX) { if (list(ziel).includes(p.n)) return (Date.now() - p.t) / 1000; await sleep(100); } return null; };
  // steht der Weckauftrag (Auftrag mit Auslöser Mediathek) bei Android?
  const armed = () => sh(`dumpsys jobscheduler | grep -A30 -E '^ +JOB .*${APP}/' | grep 'Required constraints:.*CONTENT_TRIGGER'`).includes('CONTENT_TRIGGER');
  // n Fotos: gap 0 = Serie (jede Sekunde), sonst jeweils nach der Ankunft des vorigen und der Pause
  const run = async (name, n, series) => {
    sh(`cmd jobscheduler reset-execution-quota -u 0 ${APP}`);
    let r = [], off = 0;
    if (series) { const ps = []; for (let i = 0; i < n; i++) { ps.push(wait(photo())); await sleep(1000); } r = await Promise.all(ps); await sleep(gap); if (!armed()) off++; }
    else for (let i = 0; i < n; i++) { r.push(await wait(photo())); await sleep(gap); if (!armed()) off++; }
    const miss = r.filter(x => x === null).length; bad += miss + off;
    console.log(`${miss || off ? 'FEHLER' : 'ok    '} ${name}: ${r.map(x => x === null ? 'nicht in 60 s' : x.toFixed(1) + ' s').join(', ')}${off ? ` – Weckauftrag ${off}-mal nicht angemeldet` : ''}`);
  };

  if (apk) adb('install', '-r', apk);
  sh(`pm clear ${APP}`); sh(`appops set ${APP} MANAGE_EXTERNAL_STORAGE allow`);
  for (const x of ['POST_NOTIFICATIONS', 'READ_MEDIA_IMAGES', 'READ_MEDIA_VIDEO', 'ACCESS_MEDIA_LOCATION']) sh(`pm grant ${APP} android.permission.${x}`);
  sh('svc wifi enable; dumpsys battery reset');
  for (let i = 0; i < 200 && !await fetch(URL_ + '/login').then(r => r.ok, () => false); i++) await sleep(100);
  await sleep(1500);
  const code = /\b[A-HJ-NP-Z2-9]{8}\b/.exec(fs.readFileSync(logf, 'utf8'))?.[0];
  const res = await fetch(URL_ + '/login', { method: 'POST', redirect: 'manual', headers: { origin: URL_ }, body: new URLSearchParams({ user: 'test', pass: crypto.randomBytes(12).toString('hex'), code }) });
  cookie = res.headers.getSetCookie().map(x => x.split(';')[0]).join('; ');
  await open();
  await inv('sync_invite');
  const c = await phone(); await c.inv('sync_join', { code: (await inv('sync_state')).invite.text }); c.close(); await sleep(2000);
  const device = (await inv('sync_state')).peers.find(p => p.role === 'phone')?.device;
  if (!device) throw new Error('Verbinden mit dem Testserver hat nicht geklappt');
  await inv('settings_set', { key: 'syncTarget', value: ziel }); await inv('photos_set', { device, on: true }); await inv('folders_setup_done', { device });
  if (await wait(photo()) === null) throw new Error('auch bei offener App kommt kein Foto an');

  if (only.includes(1)) { await swipe(); await run('weggewischt', 3); }
  if (only.includes(2)) { await open(); sh('input keyevent 3'); await sleep(1500); sh(`am kill ${APP}`); await run('von Android beendet', 3); }
  if (only.includes(3)) { await open(); await swipe(); await run('kurz geöffnet und wieder weggewischt', 2); }
  if (only.includes(4)) { await open(); await swipe(); await run('Serie', 12, true); await run('nach der Serie', 1); }
  if (only.includes(5)) {
    await open(); sh('dumpsys battery unplug'); await set('syncPhotosAlways', false); sh('input keyevent 3'); await sleep(4000); photo(); await sleep(6000);
    await open(); await set('syncPhotosAlways', true); await sleep(1500); await swipe(); await run('umgeschaltet und weggewischt', 2);
  }
  if (only.includes(6)) for (const how of ['Öffnen der App', 'Start im Hintergrund', 'Senden']) {
    // WorkManager hält den Auftrag weiter für angemeldet, bei Android ist er weg
    await open(); await swipe();
    if (how === 'Senden' && await wait(photo()) === null) throw new Error('Foto kam nicht an');
    const jobs = () => sh('dumpsys jobscheduler').split(/\n(?= +JOB )/).filter(x => x.includes(APP + '/')).map(x => ({ id: /#?u0a\d+\/(\d+)/.exec(x)?.[1], trig: /Required constraints:.*CONTENT_TRIGGER/.test(x), time: /Required constraints:.*TIMING_DELAY/.test(x) }));
    const NS = '-n androidx.work.systemjobscheduler';
    for (const j of jobs().filter(j => j.trig)) sh(`cmd jobscheduler cancel ${NS} ${APP} ${j.id}`);
    if (armed()) throw new Error('Weckauftrag ließ sich nicht entfernen');
    if (how === 'Öffnen der App') await open();
    // startet nur den Prozess: vor der Zeit läuft die Arbeit selbst nicht
    if (how === 'Start im Hintergrund') for (const j of jobs().filter(j => j.time)) sh(`cmd jobscheduler run -f ${NS} ${APP} ${j.id}`);
    for (let i = 0; i < 30 && !armed(); i++) await sleep(500);
    const ok = armed(); if (!ok) bad++;
    console.log(`${ok ? 'ok    ' : 'FEHLER'} verlorener Weckauftrag nach ${how}: ${ok ? 'wieder angemeldet' : 'fehlt weiter'}`);
    if (ok) { if (how === 'Öffnen der App') await swipe(); await run('Fotos danach', 2); }
  }
} catch (e) { bad++; console.error('FEHLER', e.message); }
finally {
  sh('dumpsys battery reset'); srv.kill(); await sleep(500); fs.closeSync(log);
  try { fs.rmSync(tmp, { recursive: true, force: true }); } catch {}
}
console.log(bad ? `${bad} Fehler` : 'alle Fotos innerhalb von 60 s');
process.exit(bad ? 1 : 0);