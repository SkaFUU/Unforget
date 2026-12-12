// Gesichtserkennung von Sort My Pictures auf der Stichprobe laufen lassen (unsichtbarer Edge), Ergebnis als JSON.
// Aufruf: node tools/compare-faces/run-old.js <Pfad zu sort-my-pictures>
// Stichprobe: %TEMP%\uf-faces\sample (cargo run --release -p uf-core --example faces -- sample <Ordner>)
const http = require('http');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { spawn } = require('child_process');

const old = path.resolve(process.argv[2] || '');
const base = path.join(os.tmpdir(), 'uf-faces');
const sample = path.join(base, 'sample');
if (!fs.existsSync(path.join(old, 'src/js/faces.js'))) { console.error('Pfad zu sort-my-pictures angeben'); process.exit(1); }
// optional: Liste mit vollen Pfaden (eine Datei je Zeile) und Name der Ergebnisdatei
const listFile = process.argv[3], outName = process.argv[4] || 'old.json';
const full = listFile ? fs.readFileSync(listFile, 'utf8').split(/\r?\n/).filter(Boolean) : null;
const list = full ? full.map((_, i) => String(i).padStart(5, '0') + path.extname(full[i]).toLowerCase()) : fs.readdirSync(sample).sort();
const fileOf = name => full ? full[parseInt(name, 10)] : path.join(sample, name);
const types = { '.js': 'text/javascript', '.html': 'text/html', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg', '.png': 'image/png', '.webp': 'image/webp' };

let edge;
const server = http.createServer((req, res) => {
  const u = decodeURIComponent(req.url.split('?')[0]);
  const send = (file) => fs.readFile(file, (e, b) => {
    if (e) { res.writeHead(404); res.end(); return; }
    res.writeHead(200, { 'Content-Type': types[path.extname(file).toLowerCase()] || 'application/octet-stream' });
    res.end(b);
  });
  if (u === '/harness.html') return send(path.join(__dirname, 'harness.html'));
  if (u === '/list') { res.end(JSON.stringify(list)); return; }
  if (u.startsWith('/img/')) return send(fileOf(path.basename(u)));
  if (u.startsWith('/old/')) return send(path.join(old, u.slice(5)));
  if (u === '/result' && req.method === 'POST') {
    const chunks = [];
    req.on('data', c => chunks.push(c));
    req.on('end', () => {
      const body = Buffer.concat(chunks).toString();
      res.end('ok');
      const j = JSON.parse(body);
      if (j.error) console.error('Fehler im Browser:', j.error);
      else {
        fs.writeFileSync(path.join(base, outName), body);
        const n = j.photos.length, nf = j.photos.reduce((a, p) => a + (p.faces?.length || 0), 0);
        console.log(`${n} Fotos, ${nf} Gesichter: ${(j.secs / n).toFixed(3)} s/Foto (${j.lanes} Worker)`);
      }
      edge?.kill();
      server.close();
    });
    return;
  }
  res.writeHead(404); res.end();
});
server.listen(0, '127.0.0.1', () => {
  const port = server.address().port;
  const exe = ['C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', 'C:/Program Files/Microsoft/Edge/Application/msedge.exe'].find(f => fs.existsSync(f));
  const prof = fs.mkdtempSync(path.join(os.tmpdir(), 'uf-edge-'));
  edge = spawn(exe, ['--headless=new', '--disable-gpu', '--no-first-run', `--user-data-dir=${prof}`, `http://127.0.0.1:${port}/harness.html`], { stdio: 'ignore' });
});
