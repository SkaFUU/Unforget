// 0.4 Abschnitt 5b: Netzlaufwerk (SMB2/3) Ende zu Ende über die App-Befehle (PC-Testinstanz CDP 9224 oder Testhandy
// 9223) gegen eine Test-Freigabe – nur Testdaten.
//   node tools/ui-check/netdrive.mjs --host 192.168.1.53 --share "Smb Test" --user smb-test --pass smb-pass-123 --local <Ordner>
//        [--port 9224] [--local-remote <Pfad am Gerät>]
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { execFileSync } from 'node:child_process';
const args = process.argv.slice(2);
const opt = (n, d) => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : d; };
const host = opt('--host'), share = opt('--share'), user = opt('--user'), pass = opt('--pass'), local = opt('--local');
const port = opt('--port', '9224');
// Testhandy: Dateien liegen dort unter --local-remote (per adb hin- und zurückkopiert); am PC direkt unter --local
const dev = opt('--local-remote');
const adb = (...a) => execFileSync(`${process.env.LOCALAPPDATA}\\Android\\Sdk\\platform-tools\\adb.exe`, ['-s', opt('--serial', 'P11286000224'), ...a], { encoding: 'utf8' });
const at = p => dev ? dev + '/' + path.relative(local, p).split(path.sep).join('/') : p;
const pushUp = () => { if (dev) { adb('shell', 'rm', '-rf', dev); adb('shell', 'mkdir', '-p', dev + '/down'); adb('push', path.join(local, 'up'), dev + '/'); } };
const pullDown = name => { if (dev) adb('pull', `${dev}/down/${name}`, path.join(local, 'down', name)); };
const gone = p => dev ? !adb('shell', `ls '${at(p)}' 2>/dev/null || true`).trim() : !fs.existsSync(p);
let fails = 0;
const check = (ok, what, info = '') => { if (!ok) fails++; console.log(`${ok ? 'OK    ' : 'FEHLER'} ${what}${info ? ' – ' + info : ''}`); };
const sleep = ms => new Promise(r => setTimeout(r, ms));
const sha = p => crypto.createHash('sha256').update(fs.readFileSync(p)).digest('hex');
const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = list.find(t => t.type === 'page' && !/devtools:|^https?:\/\/127\.0\.0\.1:8/.test(t.url));
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise(r => ws.onopen = r);
let id = 0; const w = new Map();
ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && w.has(d.id)) { w.get(d.id)(d.result ?? d); w.delete(d.id); } };
const call = (method, params) => new Promise(res => { const my = ++id; w.set(my, res); ws.send(JSON.stringify({ id: my, method, params })); });
const inv = async (cmd, a = {}) => {
  const r = await call('Runtime.evaluate', { expression: `Api.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(a)}).then(v => JSON.stringify(v ?? null))`, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(String(r.exceptionDetails.exception?.value ?? r.exceptionDetails.exception?.description ?? r.exceptionDetails.text));
  return JSON.parse(r.result.value);
};
const tryInv = async (cmd, a) => { try { return [await inv(cmd, a), null]; } catch (e) { return [null, String(e.message)]; } };
const waitXfer = async () => { for (let i = 0; i < 240; i++) { const x = await inv('remote_status'); if (x && !x.running) return x; await sleep(500); } return null; };

// Reste eines abgebrochenen Laufs entfernen
for (const d of await inv('net_list')) if (d.name === 'Test-NAS') {
  try { await inv('net_delete', { paths: [`smb:${d.id}:/Vom Handy`] }); } catch { /* nicht da */ }
  await inv('net_remove', { id: d.id });
}
// hinzufügen: falsches Passwort, falsche Freigabe, richtig
let [, e1] = await tryInv('net_add', { host, share, user, pass: 'falsch' });
check(/Anmeldung abgelehnt/.test(e1 || ''), 'falsches Passwort: verständlich abgelehnt', e1);
let [, e2] = await tryInv('net_add', { host, share: 'gibtsnicht', user, pass });
check(!!e2, 'falsche Freigabe: abgelehnt', e2);
const [drv, e3] = await tryInv('net_add', { host, share, user, pass, name: 'Test-NAS' });
check(!!drv, 'Netzlaufwerk hinzugefügt', e3 || drv.name);
const drives = await inv('net_list');
check(drives.some(d => d.id === drv.id) && !JSON.stringify(drives).includes(pass), 'gespeichert – ohne Passwort in den Einstellungen');
const root = `smb:${drv.id}:/`;
let l = await inv('net_list_dir', { path: root });
check(l.entries.some(e => e.name === 'Ordner' && e.dir), 'Liste oben', l.entries.map(e => e.name).join(', '));
check(l.total > 0 && l.free > 0, 'Speicheranzeige', `${l.free} frei von ${l.total}`);
l = await inv('net_list_dir', { path: root + 'Ordner' });
check(l.entries.some(e => e.name === 'vorhanden.txt'), 'Unterordner');
// Ordner anlegen, hochladen (Datei + Ordner), herunterladen, vergleichen
const nd = await inv('net_mkdir', { path: root, name: 'Vom Handy' });
check(nd === root + 'Vom Handy', 'Ordner angelegt');
fs.rmSync(local, { recursive: true, force: true });
fs.mkdirSync(path.join(local, 'up', 'Sub'), { recursive: true });
fs.writeFileSync(path.join(local, 'up', 'gross.bin'), crypto.randomBytes(5 * 1024 * 1024 + 77));
fs.writeFileSync(path.join(local, 'up', 'Sub', 'klein.txt'), 'klein');
fs.writeFileSync(path.join(local, 'up', 'weg.txt'), 'weg');
fs.mkdirSync(path.join(local, 'down'), { recursive: true });
pushUp();
await inv('net_transfer', { paths: [at(path.join(local, 'up', 'gross.bin')), at(path.join(local, 'up', 'Sub'))], dest: nd });
let x = await waitXfer();
check(x && x.done === 2 && !x.failed.length, 'hochgeladen (Datei + Ordner)', JSON.stringify(x?.failed));
l = await inv('net_list_dir', { path: nd });
check(l.entries.some(e => e.name === 'gross.bin' && e.size === 5 * 1024 * 1024 + 77) && l.entries.some(e => e.name === 'Sub' && e.dir), 'am Laufwerk: Größe stimmt, Ordner da');
await inv('net_transfer', { paths: [at(path.join(local, 'up', 'gross.bin'))], dest: nd });
x = await waitXfer();
l = await inv('net_list_dir', { path: nd });
check(l.entries.some(e => e.name === 'gross (2).bin'), 'nie überschreiben: zweiter Name');
await inv('net_transfer', { paths: [nd + '/gross.bin'], dest: at(path.join(local, 'down')) });
x = await waitXfer();
pullDown('gross.bin');
check(x?.done === 1 && sha(path.join(local, 'down', 'gross.bin')) === sha(path.join(local, 'up', 'gross.bin')), 'heruntergeladen und gleich');
// umbenennen, kopieren und verschieben auf dem Laufwerk
const rn = await inv('net_rename', { path: nd + '/gross (2).bin', name: 'kopie.bin' });
check(rn === nd + '/kopie.bin', 'umbenannt');
await inv('net_transfer', { paths: [nd + '/kopie.bin'], dest: root + 'Ordner' });
x = await waitXfer();
l = await inv('net_list_dir', { path: root + 'Ordner' });
check(x?.done === 1 && l.entries.some(e => e.name === 'kopie.bin'), 'kopiert auf dem Laufwerk');
await inv('net_transfer', { paths: [root + 'Ordner/kopie.bin'], dest: nd + '/Sub', mv: true });
x = await waitXfer();
const a1 = (await inv('net_list_dir', { path: root + 'Ordner' })).entries.map(e => e.name);
const a2 = (await inv('net_list_dir', { path: nd + '/Sub' })).entries.map(e => e.name);
check(!a1.includes('kopie.bin') && a2.includes('kopie.bin'), 'verschoben (Quelle erst danach weg)');
// verschieben Handy -> Laufwerk: am Handy erst nach vollständiger Kopie weg
await inv('net_transfer', { paths: [at(path.join(local, 'up', 'weg.txt'))], dest: nd, mv: true });
x = await waitXfer();
check(x?.done === 1 && gone(path.join(local, 'up', 'weg.txt')), 'verschoben vom Handy');
// löschen (Ordner mit Inhalt)
const del = await inv('net_delete', { paths: [nd] });
check(del.done === 1 && !(await inv('net_list_dir', { path: root })).entries.some(e => e.name === 'Vom Handy'), 'gelöscht (Ordner mit Inhalt)');
let [, e4] = await tryInv('net_list_dir', { path: root + '../etc' });
check(!!e4, '„..“ abgelehnt', e4);
await inv('net_remove', { id: drv.id });
check(!(await inv('net_list')).some(d => d.id === drv.id), 'entfernt');
if (dev) adb('shell', 'rm', '-rf', dev);
console.log(`== ${fails ? fails + ' FEHLER' : 'alles OK'}`);
ws.close();
process.exit(fails ? 1 : 0);
