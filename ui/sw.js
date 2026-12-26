// 1.3 Service Worker (nur über HTTPS bzw. localhost): macht Unforget im Browser als App installierbar.
// Speichert bewusst nichts – Fotos und Seiten bleiben privat auf dem Server. Nur wenn der Server nicht erreichbar
// ist, kommt statt der Fehlerseite des Browsers ein kurzer Hinweis.
'use strict';
self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', e => e.waitUntil(self.clients.claim()));

function offline() {
  const de = !/^en/i.test((self.navigator && self.navigator.language) || 'de');
  const t = de
    ? ['Server nicht erreichbar', 'Unforget erreicht den Server gerade nicht. Ist das Gerät im eigenen Netz (WLAN) und der Server eingeschaltet?', 'Nochmal versuchen']
    : ['Server not reachable', 'Unforget cannot reach the server right now. Is this device on your home network (Wi-Fi) and the server switched on?', 'Try again'];
  const html = `<!doctype html><html lang="${de ? 'de' : 'en'}"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Unforget</title><style>body{font:15px/1.5 system-ui,sans-serif;margin:0;display:grid;place-items:center;min-height:100vh;background:#f3f4f7;color:#1a1d23}
@media (prefers-color-scheme:dark){body{background:#16181c;color:#e9ebef}}main{max-width:360px;padding:24px;text-align:center}
button{font:inherit;padding:10px 18px;border-radius:10px;border:0;background:#3557d0;color:#fff;cursor:pointer}</style></head>
<body><main><h1 style="font-size:20px">${t[0]}</h1><p>${t[1]}</p><button onclick="location.reload()">${t[2]}</button></main></body></html>`;
  return new Response(html, { status: 503, headers: { 'content-type': 'text/html; charset=utf-8', 'cache-control': 'no-store' } });
}

self.addEventListener('fetch', e => {
  if (e.request.mode !== 'navigate') return;   // alles andere geht direkt ans Netz
  e.respondWith(fetch(e.request).catch(offline));
});
