// Word- und Textdateien über ein Netzlaufwerk speichern (netdrive.rs swap/heal): eigene PC-Instanz gegen eine eigene
// Freigabe [ufsave] auf einem Test-Linux mit Samba. Nur auf Testmaschinen: smbd wird dort beendet und neu gestartet.
//   node tools/ui-check/netsave.mjs --ssh <user@rechner> --host <Adresse der Freigabe> [--exec "<Befehl davor> -- bash"]
//        [--exe <unforget.exe>] [--port <n>] [--out <ordner>]
// Geprüft: ersetzen und zurückholen ohne Reste; Verbindung reißt beim Austauschen → Datei wieder da, neue Fassung als
// Kopie; vorhandenes .uf-alt / .uf-speichern geht nicht verloren; keine Schreibrechte und „nur lesen“ → klare Meldung;
// volles Laufwerk → klare Meldung, nichts Halbes bleibt; anderswo offen (hier unter Windows über net use) → klare Meldung.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import crypto from 'node:crypto';
import { ROOT, cdp, sleep } from '../edit-probe/lib.mjs';

const argv = process.argv.slice(2), opt = (n, d) => { const i = argv.indexOf(n); return i >= 0 ? argv[i + 1] : d; };
const SSH = opt('--ssh'), HOST = opt('--host'), EXEC = opt('--exec', 'bash'), PORT = +opt('--port', 9421), OUT = opt('--out', path.join(os.tmpdir(), 'uf-netsave'));
if (!SSH || !HOST) { console.log('--ssh und --host fehlen'); process.exit(2); }
const EXE = opt('--exe', path.join(ROOT, 'src-tauri/target/debug/unforget.exe')), PW = crypto.randomBytes(12).toString('hex'), D = '/var/ufsave';
let bad = 0;
const ok = (n, v, m = '') => { if (!v) bad++; console.log(v ? '  OK  ' : '  FEHLT', n, v ? '' : JSON.stringify(m)); };
const sh = s => execFileSync('ssh', [SSH, EXEC], { input: s + '\n', stdio: ['pipe', 'pipe', 'pipe'], maxBuffer: 1 << 26 }).toString().trim();
const md = b => crypto.createHash('md5').update(b).digest('hex');
const put = (n, b) => sh(`base64 -d > "${D}/${n}" <<'E'\n${Buffer.from(b).toString('base64').replace(/(.{76})/g, '$1\n')}\nE\nchown ufsave "${D}/${n}"`);
// Name → md5 aller Dateien im Ordner
const dir = (d = '.') => Object.fromEntries(sh(`cd "${D}/${d}" && find . -maxdepth 1 -type f -exec md5sum {} +; true`).split('\n').filter(Boolean).map(l => [l.slice(34).replace(/^\.\//, ''), l.slice(0, 32)]));
const leeren = () => sh(`find ${D} -maxdepth 1 -type f -delete`);
const FX = n => fs.readFileSync(path.join(ROOT, 'tools/test-formats/office', n));
const A = FX('muster.docx');
fs.rmSync(OUT, { recursive: true, force: true }); fs.mkdirSync(path.join(OUT, 'daten'), { recursive: true });
let proc = null;
try {
  sh(`test -e /etc/samba/smb.conf.ufsave || cp -a /etc/samba/smb.conf /etc/samba/smb.conf.ufsave
id ufsave >/dev/null 2>&1 || useradd -M -s /usr/sbin/nologin ufsave
printf '%s\\n%s\\n' ${PW} ${PW} | smbpasswd -s -a ufsave >/dev/null
rm -rf ${D}; mkdir -p ${D}/fest; chown ufsave ${D}
printf '\\n[ufsave]\\n path = ${D}\\n valid users = ufsave\\n read only = no\\n store dos attributes = yes\\n' >> /etc/samba/smb.conf
systemctl restart smbd`);
  proc = spawn(EXE, [], { stdio: 'ignore', env: { ...process.env, UNFORGET_DATA: path.join(OUT, 'daten'), UNFORGET_VIEW: 'files', UNFORGET_TEST_NOFOCUS: '1', UNFORGET_SYNC_BIND: `127.0.0.1:${PORT + 38700}`, WEBVIEW2_USER_DATA_FOLDER: path.join(OUT, 'daten/wv2'), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}` } });
  const c = await cdp(PORT, t => t.type === 'page' && !/devtools:|^about:blank/.test(t.url), false);
  for (let i = 0; i < 100 && !await c.page(`return typeof Api!=='undefined'&&document.readyState==='complete'`).catch(() => 0); i++) await sleep(200);
  const inv = async (cmd, a = {}) => { const r = await c.page(`try{return{v:await Api.invoke(${JSON.stringify(cmd)},${JSON.stringify(a)})}}catch(e){return{e:String(e?.message||e)}}`); return r.e ? { fehler: r.e } : r.v ?? {}; };
  // eine andere, gültige Fassung zum Speichern
  const mk = await import('../test-formats/makedocs.mjs'), { unzip } = await import('../edit-probe/zipread.mjs');
  const B = Buffer.from(mk.zip(unzip(A).map(e => e[0] === 'word/document.xml' ? [e[0], Buffer.from(e[1].toString('utf8').replace('Normaler Text', 'Neue Fassung'))] : e)));
  const dr = await inv('net_add', { host: HOST, share: 'ufsave', user: 'ufsave', pass: PW, name: 'Speichertest' });
  if (!dr.id) throw new Error('net_add ' + JSON.stringify(dr));
  const P = n => `smb:${dr.id}:/${n}`, stat = n => inv('fd_stat', { path: P(n) });
  const save = (n, b, st, mode = 'replace') => inv('fd_save', { path: P(n), data: b.toString('base64'), size: st.size, mtime: st.mtime, mode });

  put('a.docx', A); let st = await stat('a.docx'), r = await save('a.docx', B, st), l = dir();
  ok('ersetzen, keine Reste', !r.fehler && l['a.docx'] === md(B) && Object.keys(l).length === 1, [r, l]);
  st = await stat('a.docx'); r = await inv('fd_restore', { path: P('a.docx'), size: st.size, mtime: st.mtime });
  ok('Original zurück', dir()['a.docx'] === md(A), r);
  leeren();

  // Verbindung weg, während die bisherige Datei beiseite liegt: sobald .uf-alt da ist, Samba hart beenden
  for (const zugriff of ['stat', 'liste', 'speichern']) {
    put('v.docx', A); st = await stat('v.docx');
    sh(`cat > /tmp/ufsave.sh <<'E'
for i in $(seq 1 6000); do if [ -e "${D}/.v.docx.uf-alt" ]; then systemctl kill -s KILL smbd; systemctl stop smbd; echo gekappt > /tmp/ufsave.log; exit; fi; sleep 0.002; done
E
rm -f /tmp/ufsave.log; tc qdisc add dev eth0 root netem delay 150ms; setsid bash /tmp/ufsave.sh >/dev/null 2>&1 &`);
    r = await save('v.docx', B, st);
    sh('tc qdisc del dev eth0 root 2>/dev/null; pkill -f /tmp/ufsave.sh; true');
    l = dir();
    ok(`Abbruch (${zugriff}): Lage hergestellt, Fehler gemeldet`, sh('cat /tmp/ufsave.log; true') === 'gekappt' && !l['v.docx'] && l['.v.docx.uf-alt'] === md(A) && r.fehler, [r, l]);
    sh('systemctl start smbd'); await sleep(1500);
    if (zugriff === 'stat') r = await stat('v.docx');
    else if (zugriff === 'liste') r = await inv('net_list_dir', { path: P('') });
    else r = await save('v.docx', B, st);
    l = dir();
    if (zugriff === 'speichern') ok('  noch einmal speichern: neue Fassung da, nichts verloren', l['v.docx'] === md(B) && !Object.keys(l).some(x => /\.uf-/.test(x)), [r, l]);
    else ok(`  danach: Original zurück, neue Fassung als Kopie`, l['v.docx'] === md(A) && l['v (Kopie).docx'] === md(B) && Object.keys(l).length === 2, [r, l]);
    leeren();
  }

  put('r.docx', A); put('.r.docx.uf-alt', 'einziges Original'); put('.r.docx.uf-speichern', 'nicht gespeicherte Fassung');
  r = await save('r.docx', B, await stat('r.docx')); l = dir();
  ok('vorhandene Reste werden Kopien, nichts gelöscht', l['r.docx'] === md(B) && Object.values(l).includes(md('einziges Original')) && Object.values(l).includes(md('nicht gespeicherte Fassung')) && !Object.keys(l).some(x => /\.uf-/.test(x)), [r, l]);
  leeren();

  put('fest/n.docx', A); put('fest/n.txt', 'Hallo'); sh(`chown -R root ${D}/fest; chmod 755 ${D}/fest; chmod 444 ${D}/fest/*`);
  put('attr.docx', A); sh(`chmod 444 ${D}/attr.docx`);
  for (const n of ['fest/n.docx', 'attr.docx']) {
    r = await save(n, B, await stat(n));
    ok(`${n}: „Keine Schreibrechte“`, /^Keine Schreibrechte/.test(r.fehler || '') && dir(path.posix.dirname(n))[path.posix.basename(n)] === md(A), r);
  }
  const t = await inv('ft_read', { path: P('fest/n.txt') });
  r = await inv('ft_save', { path: P('fest/n.txt'), text: 'neu', size: t.size, mtime: t.mtime, mode: 'replace' });
  ok('fest/n.txt: „Keine Schreibrechte“', /^Keine Schreibrechte/.test(r.fehler || ''), r);
  ok('keine Reste im festen Ordner', Object.keys(dir('fest')).length === 2, dir('fest'));

  // ganz volles Laufwerk
  sh(`mkdir -p ${D}/voll; mount -t tmpfs -o size=1m,uid=$(id -u ufsave) ufsave ${D}/voll`);
  const text = 'neu\n'.repeat(30000);
  put('voll/a.docx', A); put('voll/a.txt', 'alt');
  sh(`dd if=/dev/zero of=${D}/voll/fuell bs=4k 2>/dev/null; true`);
  const vorher = JSON.stringify(dir('voll'));
  for (const n of ['voll/a.docx', 'voll/a.txt']) for (const mode of ['replace', 'copy']) {
    st = await stat('voll/a.docx');
    if (n.endsWith('txt')) { const x = await inv('ft_read', { path: P(n) }); r = await inv('ft_save', { path: P(n), text, size: x.size, mtime: x.mtime, mode }); }
    else r = await save(n, B, st, mode);
    ok(`${n} ${mode}: „Speicherplatz ist voll“, nichts Halbes`, r.fehler === 'Der Speicherplatz ist voll. Nichts gespeichert.' && JSON.stringify(dir('voll')) === vorher, [r, dir('voll')]);
  }
  sh(`rm ${D}/voll/fuell`); r = await save('voll/a.docx', B, await stat('voll/a.docx'), 'copy');
  ok('wieder Platz: Kopie vollständig', !r.fehler && dir('voll')['a (Kopie).docx'] === md(B) && Object.keys(dir('voll')).length === 3, [r, dir('voll')]);

  // anderswo ohne Freigabe geöffnet
  if (process.platform === 'win32') {
    const unc = `\\\\${HOST}\\ufsave`;
    put('o.docx', A); put('o.txt', 'alt'); st = await stat('o.docx');
    r = await save('o.docx', B, st); st = await stat('o.docx'); // Sicherung für „Original wiederherstellen“
    const x = await inv('ft_read', { path: P('o.txt') });
    execFileSync('net', ['use', unc, PW, '/user:ufsave', '/persistent:no'], { stdio: 'pipe' });
    const halter = spawn('powershell', ['-NoProfile', '-Command', `$a=[IO.File]::Open('${unc}\\o.docx','Open','Read','None');$b=[IO.File]::Open('${unc}\\o.txt','Open','Read','None');'offen';Start-Sleep 60`]);
    try {
      await new Promise((g, b) => { halter.stdout.once('data', g); halter.once('exit', () => b(new Error('nicht geöffnet'))); });
      const zu = 'Die Datei ist gerade in einem anderen Programm geöffnet. Nichts gespeichert.';
      r = await save('o.docx', A, st); ok('anderswo offen: docx speichern', r.fehler === zu, r);
      r = await inv('fd_restore', { path: P('o.docx'), size: st.size, mtime: st.mtime }); ok('anderswo offen: Original zurück', r.fehler === zu, r);
      r = await inv('ft_save', { path: P('o.txt'), text: 'neu', size: x.size, mtime: x.mtime, mode: 'replace' }); ok('anderswo offen: Text', r.fehler === zu, r);
      r = await inv('ft_read', { path: P('o.txt') }); ok('anderswo offen: Text öffnen', r.fehler === 'Die Datei ist gerade in einem anderen Programm geöffnet.', r);
    } finally {
      try { process.kill(halter.pid); } catch { /* weg */ }
      await sleep(500); execFileSync('net', ['use', unc, '/delete', '/y'], { stdio: 'pipe' });
    }
    l = dir(); ok('  Dateien unverändert, keine Reste', l['o.docx'] === md(B) && l['o.txt'] === md('alt') && !Object.keys(l).some(k => /^o \(|\.uf-/.test(k)), l);
  }
  await inv('net_remove', { id: dr.id });
  r = await inv('net_add', { host: HOST, share: 'ufsave', user: 'ufsave', pass: 'falsch', name: 'x' });
  ok('falsches Passwort meldet weiter die Anmeldung', /Anmeldung/.test(r.fehler || ''), r);
} catch (e) { ok('Ablauf', false, String(e.stack).replaceAll(PW, '***').slice(0, 700)); }
finally {
  if (proc) try { process.kill(proc.pid); } catch { /* weg */ }
  try {
    sh(`tc qdisc del dev eth0 root 2>/dev/null; test -e /etc/samba/smb.conf.ufsave && mv /etc/samba/smb.conf.ufsave /etc/samba/smb.conf; smbpasswd -x ufsave >/dev/null; umount ${D}/voll 2>/dev/null; mountpoint -q ${D}/voll || rm -rf ${D}; rm -f /tmp/ufsave.*; systemctl restart smbd; userdel ufsave; true`);
  } catch (e) { console.log('AUFRÄUMEN FEHLT', String(e.message).replaceAll(PW, '***').slice(0, 300)); }
}
console.log(bad ? `${bad} FEHLER` : 'alles in Ordnung');
process.exit(bad ? 1 : 0);
