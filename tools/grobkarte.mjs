// Eingebaute Grobkarte für die Ansicht „Karte“ (ohne Internet): Land, Ländergrenzen und große Seen aus
// Natural Earth 1:110 Mio. (gemeinfrei, naturalearthdata.com) -> ui/vendor/grobkarte.json (klein: nur Koordinaten,
// auf 2 Nachkommastellen gerundet).
//   node tools/grobkarte.mjs <Ordner mit ne_110m_land.geojson, ne_110m_admin_0_boundary_lines_land.geojson, ne_110m_lakes.geojson>
import fs from 'node:fs';
import path from 'node:path';
const dir = process.argv[2];
const r2 = x => Math.round(x * 100) / 100;
const ring = c => c.map(([x, y]) => [r2(x), r2(y)]).filter((p, i, a) => i === 0 || p[0] !== a[i - 1][0] || p[1] !== a[i - 1][1]);
const read = n => JSON.parse(fs.readFileSync(path.join(dir, n), 'utf8')).features;
// Flächen als Liste von Ringen (nur Außenringe – für die Grobkarte reicht das), Linien als Liste von Linien
const polys = fs => fs.flatMap(f => f.geometry.type === 'Polygon' ? [f.geometry.coordinates[0]] : f.geometry.coordinates.map(p => p[0])).map(ring).filter(r => r.length > 3);
const lines = fs => fs.flatMap(f => f.geometry.type === 'LineString' ? [f.geometry.coordinates] : f.geometry.coordinates).map(ring).filter(r => r.length > 1);
const out = {
  quelle: 'Natural Earth 1:110m (public domain)',
  land: polys(read('ne_110m_land.geojson')),
  grenzen: lines(read('ne_110m_admin_0_boundary_lines_land.geojson')),
  seen: polys(read('ne_110m_lakes.geojson')),
};
const file = path.join(import.meta.dirname, '..', 'ui', 'vendor', 'grobkarte.json');
fs.writeFileSync(file, JSON.stringify(out));
console.log(`${file}: ${Math.round(fs.statSync(file).size / 1024)} KB, Land ${out.land.length}, Grenzen ${out.grenzen.length}, Seen ${out.seen.length}`);
