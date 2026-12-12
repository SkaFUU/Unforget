// Ereignis-Erkennung: Rust (uf-core/analyze.rs) gegen das alte JavaScript (Sort My Pictures, analyze.js) vergleichen.
// Aufruf: node tools/compare-albums/golden.js <Pfad zu sort-my-pictures> <unforget.db>
// Beide rechnen auf denselben Fotos (aus der Datenbank) mit denselben Einstellungen. Faelle: Standard, andere
// Grenzwerte, Zonen (aus den Daten erzeugt), eigene Kategorien mit Personen, manuelle Aenderungen.
// Zwischendateien liegen in %TEMP%\uf-albums (keine echten Orte im Repo).
const fs = require('fs');
const os = require('os');
const path = require('path');
const vm = require('vm');
const { execFileSync } = require('child_process');
const { DatabaseSync } = require('node:sqlite');

const old = path.resolve(process.argv[2] || '');
const dbPath = path.resolve(process.argv[3] || '');
const base = path.join(os.tmpdir(), 'uf-albums');
fs.mkdirSync(base, { recursive: true });

// --- altes analyze.js laden ---
const T = (s, ...a) => String(s).replace(/\{(\d+)\}/g, (m, i) => (a[i] !== undefined ? a[i] : m));
const ctx = { T, I18n: { lang: 'de' }, console, localStorage: { getItem: () => null, setItem() {} } };
vm.createContext(ctx);
const load = f => vm.runInContext(fs.readFileSync(path.join(old, 'src/js', f), 'utf8').replace(/^const (\w+) =/m, 'var $1 ='), ctx);
load('util.js');
ctx.Geo = { lookup: () => null, format: () => '' };
load('analyze.js');

// --- Fotos aus der Datenbank (gleiche Reihenfolge wie in Rust) ---
const db = new DatabaseSync(dbPath, { readOnly: true });
const rows = db.prepare(`SELECT a.id, a.taken_at AS t, a.lat, a.lon FROM asset a WHERE a.area='photos' AND a.hidden=0
  AND EXISTS(SELECT 1 FROM file f WHERE f.asset_id=a.id) ORDER BY a.taken_at, a.id`).all();
// Personen je Foto aus bestaetigten Namen (Testnamen P1..P13)
const persons = {};
for (const r of db.prepare(`SELECT f.asset_id AS a, p.name FROM face_label l JOIN face f ON f.id=l.face_id JOIN person p ON p.id=l.person_id WHERE l.state='confirmed'`).all()) {
  (persons[r.a] ||= []).includes(r.name) || persons[r.a].push(r.name);
}

const DEFAULTS = {
  homeAuto: true, nearKm: 5, autoDaily: true, dailyMinDays: 20, dailyRadiusKm: 1.5, vacEnabled: true, vacKm: 50, vacMinDays: 2,
  vacMaxGap: 3, tripEnabled: true, tripMinPics: 3, includeNoGps: true, workEnabled: true, workRuleEnabled: true, workNoWeekend: true,
  workMaxPerDay: 5, workSamePlace: true, customCats: [], geocode: false,
};

function runOld(c) {
  const items = rows.map(r => ({ id: r.id, name: String(r.id), date: new Date(r.t), hasGps: r.lat != null && r.lon != null, lat: r.lat, lon: r.lon,
    persons: c.persons && persons[r.id] ? new Set(persons[r.id]) : undefined }));
  const s = { ...DEFAULTS, ...c.settings };
  const files = Object.fromEntries((c.excluded || []).map(id => [id, true]));
  const a = ctx.Analyze.run(items, s, c.zones || [], { events: c.overrides || {}, files });
  return {
    homes: a.homes.map(h => ({ lat: h.lat, lon: h.lon, r: h.r, auto: h.auto })), autoDaily: a.autoDaily.length, withGps: a.withGps,
    events: a.events.map(e => ({ key: e.id, kind: e.kind, autoKind: e.autoKind, items: e.items.map(m => m.id), far: e.far.length,
      excluded: e.excludedItems.map(m => m.id), start: +e.start, end: +e.end, lat: e.lat, lon: e.lon, maxKm: e.maxKm, days: e.days,
      weekendDays: e.weekendDays, perDay: e.perDay, reason: e.reason, place: e.place, ok: !!e.ok })),
  };
}

function runRust(name, c) {
  const inp = path.join(base, name + '-case.json'), out = path.join(base, name + '-rust.json');
  fs.writeFileSync(inp, JSON.stringify({ settings: { ...DEFAULTS, ...c.settings }, zones: c.zones || [], overrides: c.overrides || {},
    excluded: c.excluded || [], persons: c.persons ? persons : {} }));
  const exe = path.join(__dirname, '..', '..', 'src-tauri', 'target', 'release', 'examples', 'analyze.exe');
  execFileSync(exe, [dbPath, inp, out], { stdio: ['ignore', 'ignore', 'inherit'] });
  return JSON.parse(fs.readFileSync(out, 'utf8'));
}

const near = (a, b) => a === b || (Number.isFinite(a) && Number.isFinite(b) && Math.abs(a - b) <= 1e-9 * Math.max(1, Math.abs(a)));
function compare(name, o, r) {
  const diffs = [];
  if (o.withGps !== r.withGps) diffs.push(`withGps ${o.withGps} / ${r.withGps}`);
  if (o.autoDaily !== r.autoDaily) diffs.push(`autoDaily ${o.autoDaily} / ${r.autoDaily}`);
  if (o.homes.length !== r.homes.length || o.homes.some((h, i) => !near(h.lat, r.homes[i].lat) || !near(h.lon, r.homes[i].lon))) diffs.push('homes');
  if (o.events.length !== r.events.length) diffs.push(`Anzahl ${o.events.length} / ${r.events.length}`);
  const n = Math.min(o.events.length, r.events.length);
  for (let i = 0; i < n && diffs.length < 15; i++) {
    const a = o.events[i], b = r.events[i];
    for (const k of Object.keys(a)) {
      const x = a[k], y = b[k];
      const same = Array.isArray(x) ? JSON.stringify(x) === JSON.stringify(y) : typeof x === 'number' ? near(x, y) : x === y;
      if (!same) diffs.push(`#${i} ${k}: ${JSON.stringify(x).slice(0, 80)} / ${JSON.stringify(y).slice(0, 80)}`);
    }
  }
  const kinds = {};
  for (const e of o.events) kinds[e.kind] = (kinds[e.kind] || 0) + 1;
  console.log(`${diffs.length ? 'ABWEICHUNG' : 'gleich    '} ${name.padEnd(10)} ${o.events.length} Ereignisse ${JSON.stringify(kinds)}`);
  for (const d of diffs) console.log('    ' + d);
  return !diffs.length;
}

// --- Faelle ---
const cases = { standard: {} };
cases.grenzen = { settings: { vacMaxGap: 0, vacKm: 100, vacMinDays: 3, tripMinPics: 1, includeNoGps: false, workNoWeekend: false, workMaxPerDay: 20, autoDaily: false, nearKm: 2 } };
const base0 = runOld({});
const ev = base0.events;
const pick = i => ev[Math.min(i, ev.length - 1)];
const home = base0.homes[0] || { lat: 0, lon: 0 };
const zones = [
  { id: 'z0', type: 'home', name: 'Zuhause', lat: home.lat, lon: home.lon, r: 3 },
  { id: 'z1', type: 'work', name: 'Dienstort', lat: pick(1).lat, lon: pick(1).lon, r: 5 },
  { id: 'z2', type: 'named', name: 'Testort', lat: pick(3).lat, lon: pick(3).lon, r: 10 },
  { id: 'z3', type: 'ignore', name: '', lat: pick(5).lat, lon: pick(5).lon, r: 2 },
];
cases.zonen = { zones };
cases.kategorien = {
  zones, persons: true,
  settings: { customCats: [
    { id: 1, name: 'Personen', persons: 'P3, p5' },
    { id: 2, name: 'Sommer', months: '000001110000', from: 'vac' },
    { id: 3, name: 'Weit', kmMin: '300' },
    { id: 4, name: 'Kurz am Wochenende', week: 'onlyweekend', daysMax: 2, from: 'trip' },
    { id: 5, name: '', zone: 'z2' },
    { id: 6, name: 'Aus', on: false, kmMin: 0 },
    { id: 7, name: 'Viele Bilder', picsMin: 40, week: 'workdays' },
    { id: 8, name: 'Ort', place: 'n_' },
  ] },
  overrides: { [pick(0).key]: { kind: 'none' }, [pick(2).key]: { name: 'Umbenannt', ok: true }, [pick(4).key]: { kind: 'c:3' } },
  excluded: pick(6).items.slice(0, 3),
};

let ok = true;
for (const [name, c] of Object.entries(cases)) ok = compare(name, runOld(c), runRust(name, c)) && ok;
console.log(ok ? 'Alle Faelle gleich.' : 'Es gibt Abweichungen.');
process.exit(ok ? 0 : 1);
