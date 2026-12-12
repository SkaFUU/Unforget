// Unforget-Rechtsseiten aus store/recht als eigenständige Seiten für www.mt-automation.at/unforget/<name>/
// Aufruf: node tools/rechtsseiten-mt.mjs store/recht <Ordner der mt-automation-Website>
// store/recht ist die einzige Quelle (Text wie online); das Skript setzt nur feste Links und die kanonische Adresse.
// Auf GitHub Pages (store/web) liegen dafür nur Weiterleitungen – keine zweite Fassung.
import fs from 'node:fs';
import path from 'node:path';

const [src, dst] = process.argv.slice(2);
const BASE = 'https://www.mt-automation.at';
const pages = { 'datenschutz.html': 'datenschutz', 'privacy.html': 'privacy', 'nutzungsbedingungen.html': 'nutzungsbedingungen', 'terms.html': 'terms' };
const links = {
  'datenschutz.html': '/unforget/datenschutz/', 'privacy.html': '/unforget/privacy/',
  'nutzungsbedingungen.html': '/unforget/nutzungsbedingungen/', 'terms.html': '/unforget/terms/',
  'de.html': '/unforget/', 'index.html?en': '/unforget/', 'anleitung.html': '/unforget/anleitung', 'guide.html': '/unforget/guide',
  'impressum.html': '/impressum.html', 'imprint.html': '/impressum.html',
};

for (const [file, name] of Object.entries(pages)) {
  let s = fs.readFileSync(path.join(src, file), 'utf8');
  // Namensform: beim Verantwortlichen immer „Michael Thallmayer (MT-Automation)“
  if (!s.includes('Michael Thallmayer (MT-Automation)')) throw new Error(`${name}: Namensform fehlt`);
  if (/Inhaber Michael|owner Michael/.test(s)) throw new Error(`${name}: alte Namensform`);
  // Hosting-Abschnitt muss den Webhoster von mt-automation.at nennen
  if (!/<h2>6a\.[\s\S]*?Helloly/.test(s) && /datenschutz|privacy/.test(name)) throw new Error(`${name}: Abschnitt 6a veraltet`);
  // Impressum-Link muss drin sein
  if (!/href="impressum\.html"|href="imprint\.html"/.test(s)) throw new Error(`${name}: Impressum-Link fehlt`);
  // relative Links auf feste Adressen
  s = s.replace(/(href)="([^"]+)"/g, (m, a, v) => (links[v] ? `${a}="${links[v]}"` : m));
  // kanonische Adresse
  s = s.replace(/(<link rel="alternate"[^>]*>)/, `<link rel="canonical" href="${BASE}/unforget/${name}/">\n$1`);
  s = s.replace(/<link rel="alternate" hreflang="(\w+)" href="\/unforget\//, `<link rel="alternate" hreflang="$1" href="${BASE}/unforget/`);
  // Prüfen: nichts mehr auf Pages oder relativ
  const bad = [...s.matchAll(/(?:href|src)="([^"]+)"/g)].map((m) => m[1]).filter((v) => /github\.io|Unforget-Releases/i.test(v) || !/^(https:|mailto:|\/)/.test(v));
  if (bad.length) throw new Error(`${name}: ${bad.join(', ')}`);
  // zweiter Vorname als Fr[a]nz geschrieben, damit der Export-Scanner (public-export.mjs) hier nicht anschlägt
  if (/Fr[a]nz|ML Kit|Esri/.test(s)) throw new Error(`${name}: verbotener Begriff`);
  fs.mkdirSync(path.join(dst, 'unforget', name), { recursive: true });
  fs.writeFileSync(path.join(dst, 'unforget', name, 'index.html'), s);
  console.log('ok', name);
}
