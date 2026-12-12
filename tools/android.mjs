// Android-App bauen (ohne symbolische Links – die erlaubt Windows nur im Entwicklermodus):
//   node tools/android.mjs [--release] [--abi x86_64|arm64]   ->  build/android/Unforget-<version>-<abi>[-debug].apk
//   node tools/android.mjs --bundle                            ->  build/android/Unforget-<version>.aab (Google Play:
//     arm64-v8a + x86_64, Release, unterschrieben mit dem Upload-Schluessel = android.jks)
// 1. Rust-Teil (src-tauri, Bibliothek unforget_lib) mit dem NDK uebersetzen
// 2. libunforget_lib.so nach gen/android/app/src/main/jniLibs/<abi>/ kopieren
// 3. Gradle (ohne den Rust-Schritt von Tauri) baut die APK; Release wird mit dem eigenen Schluessel unterschrieben
// Braucht: Java 21, Android SDK (%LOCALAPPDATA%\Android\Sdk) mit NDK, Rust-Ziel (rustup target add x86_64-linux-android aarch64-linux-android)
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import crypto from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { versionCode } from './version-code.mjs';

const root = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/(\w:)/, '$1')), '..');
const args = process.argv.slice(2);
const bundle = args.includes('--bundle');
const release = bundle || args.includes('--release');
const ABIS = {
  x86_64: { target: 'x86_64-linux-android', jni: 'x86_64', clang: 'x86_64-linux-android', flavor: 'X86_64', arch: 'x86_64', tl: 'x86_64' },
  arm64: { target: 'aarch64-linux-android', jni: 'arm64-v8a', clang: 'aarch64-linux-android', flavor: 'Arm64', arch: 'arm64', tl: 'aarch64' },
};
// App Bundle: arm64 (Pflicht bei Google Play) und x86_64 (Chromebooks, Emulatoren); Google verteilt je Geraet nur die passende
const abiList = bundle ? ['arm64', 'x86_64'] : [args[args.indexOf('--abi') + 1] || 'x86_64'];
if (abiList.some(a => !ABIS[a])) throw new Error('--abi x86_64 oder arm64');
if (bundle && args.includes('--devtools')) throw new Error('--devtools nie im App Bundle');
const API = 26;
const win = process.platform === 'win32';
const step = m => console.log(`\n== ${m}`);
const run = (cmd, a, cwd, env) => execFileSync(cmd, a, { cwd, env: { ...process.env, ...env }, stdio: 'inherit' });
// Oberfläche ohne Syntaxfehler (node --check, tools/check-ui.mjs) – vor jedem Paketbau
run(process.execPath, [path.join(path.dirname(new URL(import.meta.url).pathname.replace(/^\/(\w:)/, '$1')), 'check-ui.mjs')]);

const javaHome = process.env.JAVA_HOME && fs.existsSync(process.env.JAVA_HOME) ? process.env.JAVA_HOME
  : (win ? fs.readdirSync('C:\\Program Files\\Java').filter(d => /^jdk-2\d/.test(d)).sort().map(d => 'C:\\Program Files\\Java\\' + d).pop() : undefined);
const sdk = process.env.ANDROID_HOME ?? path.join(process.env.LOCALAPPDATA ?? os.homedir(), 'Android', 'Sdk');
const ndk = process.env.NDK_HOME ?? path.join(sdk, 'ndk', fs.readdirSync(path.join(sdk, 'ndk')).sort().pop());
const bin = path.join(ndk, 'toolchains', 'llvm', 'prebuilt', win ? 'windows-x86_64' : 'linux-x86_64', 'bin');
if (!javaHome) throw new Error('Java 21 fehlt (JAVA_HOME)');
if (!fs.existsSync(bin)) throw new Error('NDK fehlt: ' + ndk);
const conf = JSON.parse(fs.readFileSync(path.join(root, 'src-tauri', 'tauri.conf.json'), 'utf8'));
const version = conf.version;

const jniRoot = path.join(root, 'src-tauri', 'gen', 'android', 'app', 'src', 'main', 'jniLibs');
// nur die Bibliotheken dieses Laufs in die APK (sonst landen alte anderer Bauarten mit drin)
fs.rmSync(jniRoot, { recursive: true, force: true });
const cargo = path.join(os.homedir(), '.cargo', 'bin', win ? 'cargo.exe' : 'cargo');
// custom-protocol: Oberflaeche aus dem Programm (ohne: Tauri sucht den Entwicklungsserver)
// --devtools: Release mit WebView-Entwicklerschnittstelle (zum Messen am Testhandy, nie veroeffentlichen)
const feats = 'tauri/custom-protocol' + (args.includes('--devtools') ? ',tauri/devtools' : '');
// PDFium fuer Android (PDFs lesen), gleiche Version wie am PC (tools/pdfium/fetch.ps1), feste Pruefsumme
const PDFIUM = { arm64: ['arm64', '0495e57163429937caaee1bdd9b07924a7098dbd51d1b97645d124e349f097b4'], x86_64: ['x64', 'bd68707f29f2316c20f9d5c793b8731796a4a65408ac4d3c30bc606390354e41'] };

// App Bundle: Debug-Symbole fuer Google Play (Absturzberichte mit Funktionsnamen und Zeilen). Rust wird dafuer mit
// Zeilen-Debuginfo und ohne strip gebaut; ins Bundle kommt eine gestrippte Kopie, die volle landet in
// build/android/Unforget-<version>-native-debug-symbols.zip (<abi>/libunforget_lib.so), Upload in der Play Console
const symDir = path.join(root, 'build', 'android', 'symbols');
if (bundle) fs.rmSync(symDir, { recursive: true, force: true });
const symEnv = bundle ? { CARGO_PROFILE_RELEASE_STRIP: 'false', CARGO_PROFILE_RELEASE_DEBUG: 'line-tables-only' } : {};
const strip = path.join(bin, 'llvm-strip' + (win ? '.exe' : ''));

for (const abiArg of abiList) {
  const ABI = ABIS[abiArg];
  step(`Rust für ${ABI.target} (${release ? 'release' : 'debug'}${bundle ? ', mit Debug-Symbolen' : ''})`);
  const t = ABI.target.replaceAll('-', '_');
  const clang = path.join(bin, `${ABI.clang}${API}-clang${win ? '.cmd' : ''}`);
  const clangxx = path.join(bin, `${ABI.clang}${API}-clang++${win ? '.cmd' : ''}`);
  run(cargo, ['build', '--lib', '--target', ABI.target, '--features', feats, ...(release ? ['--release'] : [])], path.join(root, 'src-tauri'), {
    [`CC_${t}`]: clang, [`CXX_${t}`]: clangxx, [`AR_${t}`]: path.join(bin, 'llvm-ar' + (win ? '.exe' : '')),
    [`CARGO_TARGET_${t.toUpperCase()}_LINKER`]: clang,
    ANDROID_NDK_HOME: ndk, NDK_HOME: ndk, ANDROID_HOME: sdk,
    ...symEnv,
    // Build-ID (Play ordnet Symbole und Bundle darueber zu); der Linker setzt sie hier nicht von selbst
    ...(bundle ? { [`CARGO_TARGET_${t.toUpperCase()}_RUSTFLAGS`]: '-C link-arg=-Wl,--build-id=sha1' } : {}),
  });
  const so = path.join(root, 'src-tauri', 'target', ABI.target, release ? 'release' : 'debug', 'libunforget_lib.so');
  const jni = path.join(jniRoot, ABI.jni);
  fs.mkdirSync(jni, { recursive: true });
  if (bundle) {
    const sym = path.join(symDir, ABI.jni);
    fs.mkdirSync(sym, { recursive: true });
    fs.copyFileSync(so, path.join(sym, 'libunforget_lib.so'));
    // Build-ID verbindet Bundle und Symbole (Play ordnet so zu)
    const notes = execFileSync(path.join(bin, 'llvm-readelf' + (win ? '.exe' : '')), ['-n', so], { encoding: 'utf8' });
    if (!/Build ID/.test(notes)) throw new Error('libunforget_lib.so ohne Build-ID');
    run(strip, ['--strip-debug', '--strip-unneeded', '-o', path.join(jni, 'libunforget_lib.so'), so], root);
    console.log(`  Symbole ${ABI.jni}: ${(fs.statSync(so).size / 1e6).toFixed(1)} MB, im Bundle ${(fs.statSync(path.join(jni, 'libunforget_lib.so')).size / 1e6).toFixed(1)} MB`);
  } else {
    fs.copyFileSync(so, path.join(jni, 'libunforget_lib.so'));
  }
  // C++-Laufzeit (ONNX Runtime u. a.), falls dynamisch gebraucht
  const cxx = path.join(ndk, 'toolchains', 'llvm', 'prebuilt', win ? 'windows-x86_64' : 'linux-x86_64', 'sysroot', 'usr', 'lib', ABI.target, 'libc++_shared.so');
  if (fs.existsSync(cxx)) fs.copyFileSync(cxx, path.join(jni, 'libc++_shared.so'));
  console.log(`  -> ${path.relative(root, jni)} (${(fs.statSync(so).size / 1e6).toFixed(1)} MB)`);

  const pdfDir = path.join(root, 'src-tauri', 'pdfium', 'android', ABI.jni);
  const pdfSo = path.join(pdfDir, 'libpdfium.so');
  if (!fs.existsSync(pdfSo)) {
    step('PDFium für Android laden');
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'uf-pdfium-'));
    const tgz = path.join(tmp, 'p.tgz');
    execFileSync('curl.exe', ['-sfL', '-o', tgz, `https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/8125/pdfium-android-${PDFIUM[abiArg][0]}.tgz`], { stdio: 'inherit' });
    const h = crypto.createHash('sha256').update(fs.readFileSync(tgz)).digest('hex');
    if (h !== PDFIUM[abiArg][1]) throw new Error('PDFium: Prüfsumme falsch ' + h);
    execFileSync('tar.exe', ['-xzf', tgz, '-C', tmp], { stdio: 'inherit' });
    fs.mkdirSync(pdfDir, { recursive: true });
    fs.copyFileSync(path.join(tmp, 'lib', 'libpdfium.so'), pdfSo);
    fs.rmSync(tmp, { recursive: true, force: true });
  }
  fs.copyFileSync(pdfSo, path.join(jni, 'libpdfium.so'));
}

// 16-KB-Speicherseiten (Google Play, Android 15+): jede Bibliothek muss ihre LOAD-Segmente auf >= 16 KB ausrichten.
// NDK r28+ linkt das von sich aus; PDFium (chromium/8125) und libc++_shared sind schon so gebaut.
if (bundle) {
  step('16-KB-Ausrichtung prüfen');
  const readelf = path.join(bin, 'llvm-readelf' + (win ? '.exe' : ''));
  for (const abiArg of abiList) for (const f of fs.readdirSync(path.join(jniRoot, ABIS[abiArg].jni))) {
    const out = execFileSync(readelf, ['-lW', path.join(jniRoot, ABIS[abiArg].jni, f)], { encoding: 'utf8' });
    const aligns = out.split('\n').filter(l => /^\s+LOAD\s/.test(l)).map(l => parseInt(l.trim().split(/\s+/).pop(), 16));
    const ok = aligns.length && aligns.every(a => a >= 0x4000);
    console.log(`  ${ok ? 'ok  ' : 'FEHLT'} ${ABIS[abiArg].jni}/${f}  (${[...new Set(aligns)].map(a => '0x' + a.toString(16)).join(', ')})`);
    if (!ok) throw new Error(`${f} ist nicht auf 16 KB ausgerichtet`);
  }
}

// Schluessel fuer Release (nie ins Repo): %APPDATA%\Unforget-Signierung\android.jks
const env = { JAVA_HOME: javaHome, ANDROID_HOME: sdk };
if (release) {
  const keyDir = path.join(process.env.APPDATA ?? path.join(os.homedir(), '.config'), 'Unforget-Signierung');
  const jks = path.join(keyDir, 'android.jks'), passFile = path.join(keyDir, 'android-passwort.txt');
  if (!fs.existsSync(jks)) {
    step('Neuer App-Schlüssel ' + jks + '  ->  diesen Ordner sichern!');
    fs.mkdirSync(keyDir, { recursive: true });
    const pass = crypto.randomBytes(24).toString('base64url');
    fs.writeFileSync(passFile, pass);
    run(path.join(javaHome, 'bin', win ? 'keytool.exe' : 'keytool'), ['-genkeypair', '-keystore', jks, '-storetype', 'PKCS12', '-alias', 'unforget',
      '-keyalg', 'RSA', '-keysize', '4096', '-validity', '36500', '-dname', 'CN=Unforget, O=SkaFUU, C=AT', '-storepass', pass, '-keypass', pass]);
  }
  Object.assign(env, { UNFORGET_KEYSTORE: jks, UNFORGET_KEYSTORE_PASS: fs.readFileSync(passFile, 'utf8').trim() });
}

step((bundle ? 'App Bundle' : 'APK') + ' (Gradle, beim ersten Mal dauert es)');
const android = path.join(root, 'src-tauri', 'gen', 'android');
// Version wie am PC (versionCode steigt mit jeder Version: 0.1.8 -> 108); GitHub-APK und Google Play gleich
// (Vorabstand x.y.0-rc.N liegt knapp unter x.y.0, siehe tools/version-code.mjs)
fs.writeFileSync(path.join(android, 'app', 'tauri.properties'), `tauri.android.versionName=${version}\ntauri.android.versionCode=${versionCode(version)}\n`);
fs.writeFileSync(path.join(android, 'local.properties'), `sdk.dir=${sdk.replaceAll('\\', '\\\\').replace(':', '\\:')}\n`);
const prof = release ? 'Release' : 'Debug';
const gradle = win ? path.join(android, 'gradlew.bat') : path.join(android, 'gradlew');
const sel = abiList.map(a => ABIS[a]);
// Rust baut dieses Skript selbst (oben) – die Rust-Schritte von Tauri in Gradle auslassen
const flavor = bundle ? 'Universal' : sel[0].flavor;
const gArgs = [`${bundle ? 'bundle' : 'assemble'}${flavor}${prof}`, ...sel.flatMap(A => ['-x', `rustBuild${A.flavor}${prof}`]), ...(bundle ? ['-x', `rustBuildUniversal${prof}`] : []),
  `-PabiList=${sel.map(A => A.jni)}`, `-ParchList=${sel.map(A => A.arch)}`, `-PtargetList=${sel.map(A => A.tl)}`, '--console=plain', '-q'];
if (win) run(process.env.ComSpec ?? 'cmd.exe', ['/d', '/c', gradle, ...gArgs], android, env); else run(gradle, gArgs, android, env);
let src, dst;
if (bundle) {
  const outDir = path.join(android, 'app', 'build', 'outputs', 'bundle', 'universalRelease');
  src = path.join(outDir, fs.readdirSync(outDir).find(f => f.endsWith('.aab')));
  dst = path.join(root, 'build', 'android', `Unforget-${version}.aab`);
} else {
  const outDir = path.join(android, 'app', 'build', 'outputs', 'apk', sel[0].arch, release ? 'release' : 'debug');
  src = path.join(outDir, fs.readdirSync(outDir).find(f => f.endsWith('.apk')));
  dst = path.join(root, 'build', 'android', `Unforget-${version}-${sel[0].arch}${release ? '' : '-debug'}${args.includes('--devtools') ? '-devtools' : ''}.apk`);
}
fs.mkdirSync(path.dirname(dst), { recursive: true });
// Vorige APK aufheben: tools/android-updatetest.mjs installiert sie zuerst und dann die neue mit install -r
if (!bundle && fs.existsSync(dst)) {
  const prev = path.join(root, 'build', 'android', 'vorher');
  fs.mkdirSync(prev, { recursive: true });
  fs.copyFileSync(dst, path.join(prev, path.basename(dst)));
}
fs.copyFileSync(src, dst);
console.log(`  -> ${path.relative(root, dst)} (${(fs.statSync(dst).size / 1e6).toFixed(1)} MB)`);
if (bundle) {
  // ZIP mit <abi>/libunforget_lib.so auf oberster Ebene (Format, das die Play Console erwartet)
  const zip = path.join(root, 'build', 'android', `Unforget-${version}-native-debug-symbols.zip`);
  fs.rmSync(zip, { force: true });
  execFileSync(win ? 'tar.exe' : 'zip', win ? ['-a', '-c', '-f', zip, ...sel.map(A => A.jni)] : ['-r', zip, ...sel.map(A => A.jni)], { cwd: symDir, stdio: 'inherit' });
  console.log(`  -> ${path.relative(root, zip)} (${(fs.statSync(zip).size / 1e6).toFixed(1)} MB)`);
}
