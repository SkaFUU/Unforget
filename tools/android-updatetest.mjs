// Update-Pfad am Gerät prüfen: alte APK -> neue APK per "adb install -r" (Daten bleiben), dann muss Unforget starten.
//   node tools/android-updatetest.mjs --serial <adb-Serial> [--old <alte.apk>] [<neue.apk>]
// Ohne --old: nur die neue APK als Update über die vorhandene Installation (für ein echtes Handy).
// Mit --old: zuerst die alte APK installieren (nur Testhandy!), Unforget einmal starten, dann das Update.
// Prüft nach dem Start: Prozess lebt nach 15 s, Absturzpuffer leer, WorkManager ohne Fehler.
// Nie: deinstallieren, Daten löschen, "pm clear", Eingaben außerhalb von Unforget.
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const PKG = 'com.skafuu.unforget';
const args = process.argv.slice(2);
const opt = n => { const i = args.indexOf(n); return i >= 0 ? args.splice(i, 2)[1] : undefined; };
const serial = opt('--serial');
const old = opt('--old');
const root = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/(\w:)/, '$1')), '..');
const neu = args[0] ?? path.join(root, 'build', 'android', 'Unforget-' + JSON.parse(fs.readFileSync(path.join(root, 'src-tauri', 'tauri.conf.json'), 'utf8')).version + '-arm64.apk');
if (!serial) { console.error('--serial fehlt (adb devices)'); process.exit(2); }
const sdk = process.env.ANDROID_HOME ?? path.join(process.env.LOCALAPPDATA ?? '', 'Android', 'Sdk');
const adbExe = path.join(sdk, 'platform-tools', process.platform === 'win32' ? 'adb.exe' : 'adb');
const adb = (...a) => execFileSync(adbExe, ['-s', serial, ...a], { encoding: 'utf8' });
const sleep = ms => new Promise(r => setTimeout(r, ms));

async function startAndCheck(label) {
  const since = adb('shell', 'date', '+%m-%d_%H:%M:%S.000').trim().replace('_', ' ');
  adb('shell', 'monkey', '-p', PKG, '-c', 'android.intent.category.LAUNCHER', '1');
  await sleep(15000);
  const pid = adb('shell', `pidof ${PKG} || true`).trim();
  const crash = adb('logcat', '-b', 'crash', '-d', '-T', since).trim();
  const wm = adb('logcat', '-d', '-T', since, 'WM-WorkerWrapper:E', 'WM-WorkerFactory:E', 'AndroidRuntime:E', '*:S').split('\n')
    .filter(l => l.includes(PKG) || l.includes('WM-')).join('\n').trim();
  const ok = pid && !crash;
  console.log(`${ok ? 'OK ' : 'FEHLER'} ${label}: pid=${pid || '-'}${crash ? '\n' + crash : ''}${wm ? '\n' + wm : ''}`);
  return ok;
}

let ok = true;
if (old) {
  console.log(`Alte APK: ${old}`);
  adb('install', '-r', old);
  ok = await startAndCheck('alte Version startet') && ok;
}
console.log(`Update: ${neu}`);
adb('install', '-r', neu);
console.log(adb('shell', 'dumpsys', 'package', PKG).split('\n').filter(l => /versionName|lastUpdateTime/.test(l)).map(l => l.trim()).join('  '));
ok = await startAndCheck('neue Version startet nach Update') && ok;
process.exit(ok ? 0 : 1);
