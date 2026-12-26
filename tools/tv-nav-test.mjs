// 1.4 Test der Steuerkreuz-Bewegung der Fernseher-Seite (ui/tv/tv.js, TvNav). Aufruf: node tools/tv-nav-test.mjs
import { createRequire } from 'node:module';
import assert from 'node:assert/strict';
const require = createRequire(import.meta.url);
const N = require('../ui/tv/tv.js');

// Raster: 6 Spalten, 14 Kacheln (Zeilen 0–5, 6–11, 12–13)
const g = (i, k) => N.grid(i, k, 14, 6);
assert.equal(g(-1, 'ArrowDown'), 0);
assert.equal(g(-1, 'ArrowRight'), -1);
assert.equal(g(0, 'ArrowUp'), -1);
assert.equal(g(3, 'ArrowUp'), -1);
assert.equal(g(0, 'ArrowLeft'), 0);
assert.equal(g(5, 'ArrowRight'), 5);           // Zeilenende: bleibt
assert.equal(g(6, 'ArrowLeft'), 6);            // Zeilenanfang: bleibt
assert.equal(g(4, 'ArrowDown'), 10);
assert.equal(g(10, 'ArrowDown'), 13);          // letzte Zeile nur teilweise: auf die letzte Kachel
assert.equal(g(13, 'ArrowDown'), 13);
assert.equal(g(13, 'ArrowRight'), 13);
assert.equal(g(13, 'ArrowUp'), 7);
assert.equal(N.grid(0, 'ArrowDown', 0, 6), -1); // leer
assert.equal(N.grid(2, 'ArrowDown', 3, 6), 2);  // eine Zeile

// Reihen: leere Reihe 1 wird übersprungen, Spalte je Reihe bleibt erhalten
const lens = [3, 0, 2, 4];
let p = { r: 0, c: [] };
p = N.rows(p, 'ArrowRight', lens); p = N.rows(p, 'ArrowRight', lens); p = N.rows(p, 'ArrowRight', lens);
assert.deepEqual(p, { r: 0, c: [2] });
p = N.rows(p, 'ArrowDown', lens);
assert.equal(p.r, 2);
p = N.rows(p, 'ArrowRight', lens); p = N.rows(p, 'ArrowRight', lens);
assert.equal(p.c[2], 1);
p = N.rows(p, 'ArrowUp', lens);
assert.equal(p.r, 0); assert.equal(p.c[0], 2);
p = N.rows(p, 'ArrowUp', lens);
assert.equal(p.r, 0);
p = N.rows({ r: 3, c: [] }, 'ArrowDown', lens);
assert.equal(p.r, 3);
p = N.rows({ r: 0, c: [] }, 'ArrowLeft', lens);
assert.equal(p.c[0], 0);
console.log('tv-nav: alle Prüfungen bestanden');
