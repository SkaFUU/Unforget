// Pixel aus Chrome holen (diag.html) und als RGBA-Rohdaten nach %TEMP%\uf-faces\diag\ schreiben.
// Aufruf: node tools/compare-faces/diag-old.js
const http = require('http');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { spawn } = require('child_process');

const base = path.join(os.tmpdir(), 'uf-faces');
const sample = path.join(base, 'sample');
const out = path.join(base, 'diag');
fs.mkdirSync(out, { recursive: true });
const list = fs.readdirSync(sample).sort();
let edge;
const server = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x');
  if (u.pathname === '/diag.html') { res.writeHead(200, { 'Content-Type': 'text/html' }); res.end(fs.readFileSync(path.join(__dirname, 'diag.html'))); return; }
  if (u.pathname === '/list') { res.end(JSON.stringify(list)); return; }
  if (u.pathname.startsWith('/img/')) { res.end(fs.readFileSync(path.join(sample, path.basename(u.pathname)))); return; }
  if (u.pathname === '/raw') {
    const chunks = [];
    req.on('data', c => chunks.push(c));
    req.on('end', () => {
      const p = u.searchParams;
      fs.writeFileSync(path.join(out, `${p.get('f')}.${p.get('k')}.${p.get('w')}x${p.get('h')}.rgba`), Buffer.concat(chunks));
      console.log(p.get('f'), p.get('k'), p.get('w'), 'x', p.get('h'), p.get('bw') ? `(Bitmap ${p.get('bw')}x${p.get('bh')})` : '');
      res.end('ok');
    });
    return;
  }
  if (u.pathname === '/done') { res.end('ok'); edge?.kill(); server.close(); return; }
  res.writeHead(404); res.end();
});
server.listen(0, '127.0.0.1', () => {
  const exe = ['C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', 'C:/Program Files/Microsoft/Edge/Application/msedge.exe'].find(f => fs.existsSync(f));
  const prof = fs.mkdtempSync(path.join(os.tmpdir(), 'uf-edge-'));
  edge = spawn(exe, ['--headless=new', '--disable-gpu', '--no-first-run', `--user-data-dir=${prof}`, `http://127.0.0.1:${server.address().port}/diag.html`], { stdio: 'ignore' });
});
