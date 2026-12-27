// Serves the BuilderGo shorts folder read-only on localhost and saves exported GLBs into a FasterMilender project.
// Usage: node tools/balaban-export/server.mjs projects/gercekci   then open http://127.0.0.1:17500/s/chicago/_export.html
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const shorts = path.join(os.homedir(), 'BuilderGo', 'shorts');
const project = path.resolve(process.argv[2] ?? 'projects/gercekci');
const types = { '.html': 'text/html', '.js': 'text/javascript', '.jpg': 'image/jpeg', '.png': 'image/png', '.glb': 'model/gltf-binary', '.json': 'application/json' };

http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const end = (code, body = '') => { res.writeHead(code); res.end(body); };
  if (req.method === 'POST' && url.pathname === '/save') {
    if (req.headers.origin !== 'http://127.0.0.1:17500') return end(403);
    const name = url.searchParams.get('name') ?? '';
    if (!/^(envs|characters|props)\/[a-z0-9_]+\.glb$/.test(name)) return end(400);
    const out = path.join(project, name);
    fs.mkdirSync(path.dirname(out), { recursive: true });
    const file = fs.createWriteStream(out);
    req.pipe(file);
    file.on('finish', () => end(200, 'ok'));
    file.on('error', e => end(500, String(e)));
    return;
  }
  const rel = decodeURIComponent(url.pathname);
  if (!rel.startsWith('/s/')) return end(404);
  const file = rel.endsWith('/_export.html') ? path.join(here, 'export.html') : path.join(shorts, rel.slice(3));
  if (!file.startsWith(shorts) && !file.startsWith(here)) return end(403);
  if (!fs.existsSync(file) || !fs.statSync(file).isFile()) return end(404);
  res.writeHead(200, { 'Content-Type': types[path.extname(file)] ?? 'application/octet-stream' });
  fs.createReadStream(file).pipe(res);
}).listen(17500, '127.0.0.1', () => console.log('http://127.0.0.1:17500/s/chicago/_export.html'));
