// Gemeinfreie NASA-Bilder (images.nasa.gov) fuer Store-Screenshots laden: Natur, Tiere, Landschaft, Erde.
//   node nasa-get.mjs <zielordner>   -> <ziel>/<nasa_id>.jpg + credits.json
import fs from 'node:fs';
import path from 'node:path';
const out = process.argv[2];
fs.mkdirSync(out, { recursive: true });
const Q = ['Kennedy wildlife bird', 'osprey', 'alligator Kennedy', 'manatee', 'Merritt Island sunset', 'rainbow', 'aurora',
  'Antarctica IceBridge', 'Greenland iceberg', 'glacier Alaska', 'sand dunes', 'coral reef', 'volcano eruption', 'waterfall',
  'Saturn rings', 'Milky Way', 'snow Armstrong', 'butterfly', 'sea turtle', 'Hawaii coast', 'mountain lake', 'flowers garden'];
const bad = /astronaut|crew|people|person|portrait|employee|student|visitor|team|engineer|officials|ceremony|administrator|tour|kids|children|family|worker|technician|meets|speaks|director|manager/i;
const credits = [];
const seen = new Set();
for (const q of Q) {
  const r = await (await fetch(`https://images-api.nasa.gov/search?q=${encodeURIComponent(q)}&media_type=image&page_size=40`)).json();
  let n = 0;
  for (const it of r.collection.items) {
    const d = it.data[0];
    const text = `${d.title} ${d.description || ''} ${(d.keywords || []).join(' ')}`;
    if (seen.has(d.nasa_id) || bad.test(text)) continue;
    const m = await (await fetch(it.href)).json().catch(() => []);
    const url = m.find(u => /~large\.jpg$/i.test(u)) || m.find(u => /~medium\.jpg$/i.test(u));
    if (!url) continue;
    const buf = Buffer.from(await (await fetch(url.replace(/^http:/, 'https:'))).arrayBuffer());
    if (buf.length < 60000) continue;
    const f = d.nasa_id.replace(/[^\w.-]/g, '_') + '.jpg';
    fs.writeFileSync(path.join(out, f), buf);
    seen.add(d.nasa_id);
    credits.push({ file: f, nasa_id: d.nasa_id, title: d.title, center: d.center, date: d.date_created, url: `https://images.nasa.gov/details/${encodeURIComponent(d.nasa_id)}` });
    if (++n >= 4) break;
  }
  console.log(q, n);
}
fs.writeFileSync(path.join(out, 'credits.json'), JSON.stringify(credits, null, 1));
console.log('gesamt', credits.length);
