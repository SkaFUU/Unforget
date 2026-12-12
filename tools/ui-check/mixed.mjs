// 0.4 Schlusstest: gemischte Versionen (nur Testdaten). Drei Instanzen:
//   alt  = Unforget 0.3.0 am PC (CDP 9225, Abgleich 127.0.0.1:47935)
//   neu  = Unforget 0.4 am PC (CDP 9224), hier in der Rolle „Handy“
//   srv  = Server 0.4 (Prüf-Instanz, --base), Abgleich 127.0.0.1:47991
// A) neues „Handy“ ↔ alter PC: koppeln, abgleichen, „Dateien“ meldet verständlich „älter“
// B) alter PC als „Handy“ ↔ neuer Server: koppeln, abgleichen ohne Fehler (neue Felder/Arten werden übergangen)
//   node tools/ui-check/mixed.mjs --base http://127.0.0.1:8091 --admin Verwalter:verwalter-1 --target <Ordner>
const args = process.argv.slice(2);
const opt = (n, d) => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : d; };
const base = opt('--base', 'http://127.0.0.1:8091');
const [au, ap] = opt('--admin', 'Verwalter:verwalter-1').split(':');
const target = opt('--target');
let fails = 0;
const check = (ok, what, info = '') => { if (!ok) fails++; console.log(`${ok ? 'OK    ' : 'FEHLER'} ${what}${info ? ' – ' + info : ''}`); };
const sleep = ms => new Promise(r => setTimeout(r, ms));
const conn = async port => {
  const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
  const page = list.find(t => t.type === 'page' && !/devtools:|^https?:\/\/127\.0\.0\.1:8/.test(t.url));
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise(r => ws.onopen = r);
  let id = 0;
  const inv = (cmd, a = {}) => new Promise((res, rej) => {
    const my = ++id;
    const h = m => { const d = JSON.parse(m.data); if (d.id !== my) return; ws.removeEventListener('message', h); const r = d.result; if (r.exceptionDetails) rej(new Error(r.exceptionDetails.exception?.description || String(r.exceptionDetails.exception?.value) || r.exceptionDetails.text)); else res(JSON.parse(r.result.value)); };
    ws.addEventListener('message', h);
    ws.send(JSON.stringify({ id: my, method: 'Runtime.evaluate', params: { expression: `Api.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(a)}).then(v => JSON.stringify(v ?? null))`, awaitPromise: true, returnByValue: true } }));
  });
  return { inv, close: () => ws.close() };
};
const toLocal = text => { const u = new URL(text); const i = JSON.parse(Buffer.from(u.searchParams.get('d'), 'base64url').toString('utf8')); i.hosts = ['127.0.0.1']; return 'unforget://pair?d=' + Buffer.from(JSON.stringify(i)).toString('base64url'); };

const alt = await conn(9225), neu = await conn(9224);
check((await alt.inv('app_version')).startsWith('0.3'), 'alt ist 0.3', await alt.inv('app_version'));
check((await neu.inv('app_version')).startsWith('0.4'), 'neu ist 0.4', await neu.inv('app_version'));

// ---------- A) neues Handy ↔ alter PC ----------
await alt.inv('settings_set', { key: 'syncTarget', value: target });
await alt.inv('sync_invite', { owner: 'mine' });
const inviteAlt = (await alt.inv('sync_state')).invite.text;
const nameA = await neu.inv('sync_join', { code: toLocal(inviteAlt) });
check(!!nameA, 'A: neues „Handy“ koppelt mit altem PC', nameA);
await alt.inv('sync_invite_stop');
let errA = '';
try { await neu.inv('sync_now'); } catch (e) { errA = String(e); }
await sleep(6000);
const stA = await neu.inv('sync_state');
check(!errA && !stA.last?.error, 'A: Abgleich neu → alt ohne Fehler', errA || JSON.stringify(stA.last).slice(0, 160));
let fmErr = '';
try { await neu.inv('remote_fm', { cmd: 'places', args: {} }); } catch (e) { fmErr = String(e); }
check(/älter/.test(fmErr), 'A: „Dateien“ am alten PC: verständliche Meldung', fmErr.slice(0, 120));
const altPeers = (await alt.inv('sync_state')).peers.map(p => p.name);
check(altPeers.length >= 1, 'A: alter PC sieht das Handy', altPeers.join(', '));

// ---------- B) alter PC als Handy ↔ neuer Server ----------
const lr = await fetch(base + '/login', { method: 'POST', body: new URLSearchParams({ user: au, pass: ap }), redirect: 'manual' });
const ck = (lr.headers.get('set-cookie') || '').split(';')[0];
const api = async (cmd, body = {}) => { const r = await fetch(`${base}/api/${cmd}`, { method: 'POST', headers: { cookie: ck, 'content-type': 'application/json' }, body: JSON.stringify(body) }); const t = await r.text(); if (!r.ok) throw new Error(`${cmd}: ${t}`); return t ? JSON.parse(t) : null; };
await api('sync_invite', {});
const invSrv = (await api('sync_state')).invite.text;
let nameB = '', errB = '';
try { nameB = await alt.inv('sync_join', { code: invSrv }); } catch (e) { errB = String(e); }
check(!!nameB, 'B: alte Version koppelt mit neuem Server', nameB || errB);
try { await alt.inv('sync_now'); } catch (e) { errB = String(e); }
await sleep(8000);
const stB = await alt.inv('sync_state');
check(!errB && !stB.last?.error, 'B: Abgleich alt → neuer Server ohne Fehler', errB || JSON.stringify(stB.last).slice(0, 200));
const srvPeers = (await api('sync_state')).peers;
check(srvPeers.some(p => p.seen), 'B: Server sieht das alte Gerät', srvPeers.map(p => `${p.name}:${p.seen ? 'gesehen' : '-'}`).join(', '));
console.log(`== ${fails ? fails + ' FEHLER' : 'alles OK'}`);
alt.close(); neu.close();
process.exit(fails ? 1 : 0);
