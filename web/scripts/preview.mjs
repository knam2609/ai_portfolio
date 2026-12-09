#!/usr/bin/env node
/**
 * Serve dist/ on 127.0.0.1:4321 with the headers from dist/_headers, the way Cloudflare
 * Pages will, so the CSP and the chat can be tested together before deploying.
 * (`astro preview` does not apply _headers.) Development only; loopback only.
 *
 *   npm run build && npm run preview
 */
import { createReadStream, existsSync, readFileSync, statSync } from 'node:fs';
import { createServer } from 'node:http';
import { extname, join, normalize, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const DIST = fileURLToPath(new URL('../dist', import.meta.url));
const HOST = '127.0.0.1';
const PORT = Number(process.env.PORT ?? 4321);

const TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.webp': 'image/webp',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.txt': 'text/plain; charset=utf-8',
};

/** Parse the `_headers` format: a path pattern, then indented `Name: value` lines. */
function parseHeaders(text) {
  const rules = [];
  for (const line of text.split('\n')) {
    if (!line.trim() || line.trim().startsWith('#')) continue;
    if (!/^\s/.test(line)) {
      rules.push({ pattern: line.trim(), headers: [] });
    } else {
      const i = line.indexOf(':');
      rules.at(-1)?.headers.push([line.slice(0, i).trim(), line.slice(i + 1).trim()]);
    }
  }
  return rules;
}

function matches(pattern, path) {
  if (pattern.endsWith('*')) return path.startsWith(pattern.slice(0, -1));
  return path === pattern;
}

if (!existsSync(join(DIST, '_headers'))) {
  console.error('dist/_headers is missing: run `npm run build` first');
  process.exit(1);
}
const rules = parseHeaders(readFileSync(join(DIST, '_headers'), 'utf8'));

/** Map a URL path to a file inside dist/, or null. Never leaves dist/. */
function resolveFile(urlPath) {
  let path;
  try {
    path = decodeURIComponent(urlPath);
  } catch {
    return null;
  }
  if (path.includes('\0')) return null;
  const full = normalize(join(DIST, path));
  if (full !== DIST && !full.startsWith(DIST + sep)) return null;
  for (const candidate of [full, join(full, 'index.html')]) {
    if (existsSync(candidate) && statSync(candidate).isFile()) return candidate;
  }
  return null;
}

createServer((req, res) => {
  const url = new URL(req.url ?? '/', `http://${HOST}`);
  for (const rule of rules) {
    if (matches(rule.pattern, url.pathname)) {
      for (const [name, value] of rule.headers) res.setHeader(name, value);
    }
  }
  if (req.method !== 'GET' && req.method !== 'HEAD') {
    res.writeHead(405).end();
    return;
  }
  // Like Pages: /about -> /about/ for directory pages.
  if (!url.pathname.endsWith('/') && !extname(url.pathname) && resolveFile(`${url.pathname}/`)) {
    res.writeHead(308, { location: `${url.pathname}/${url.search}` }).end();
    return;
  }
  const file = resolveFile(url.pathname);
  const status = file ? 200 : 404;
  const body = file ?? join(DIST, '404.html');
  res.writeHead(status, {
    'content-type': TYPES[extname(body)] ?? 'application/octet-stream',
  });
  if (req.method === 'HEAD') res.end();
  else createReadStream(body).pipe(res);
}).listen(PORT, HOST, () => {
  console.log(`serving dist/ with _headers on http://${HOST}:${PORT}`);
});
