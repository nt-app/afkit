// Static server for the design mockups (no dependencies).
// Usage: node design/serve.mjs [port]   ->   http://localhost:5178/
import { createServer } from 'node:http';
import { readFile, readdir } from 'node:fs/promises';
import { dirname, extname, join, normalize, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = dirname(fileURLToPath(import.meta.url));
const port = Number(process.argv[2] ?? process.env.PORT ?? 5178);

const types = {
  '.html': 'text/html; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.webp': 'image/webp',
  '.woff2': 'font/woff2',
};

const send = (res, status, type, body) => {
  res.writeHead(status, { 'content-type': type, 'cache-control': 'no-store' });
  res.end(body);
};

async function listing() {
  const files = (await readdir(root)).filter((f) => f.endsWith('.html')).sort();
  const items = files.map((f) => `<li><a href="/${f}">${f}</a></li>`).join('');
  return `<!doctype html><meta charset="utf-8"><title>AFKit design</title><ul>${items}</ul>`;
}

createServer(async (req, res) => {
  try {
    const { pathname } = new URL(req.url ?? '/', 'http://localhost');
    if (pathname === '/') {
      try {
        return send(res, 200, types['.html'], await readFile(join(root, 'index.html')));
      } catch {
        return send(res, 200, types['.html'], await listing());
      }
    }
    const file = normalize(join(root, decodeURIComponent(pathname)));
    if (!file.startsWith(root + sep)) return send(res, 403, 'text/plain; charset=utf-8', 'Forbidden');
    const body = await readFile(file);
    return send(res, 200, types[extname(file).toLowerCase()] ?? 'application/octet-stream', body);
  } catch {
    return send(res, 404, 'text/plain; charset=utf-8', 'Not found');
  }
}).listen(port, '127.0.0.1', () => {
  console.log(`AFKit design mockups: http://localhost:${port}/`);
});
