'use strict';

const http = require('node:http');
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');

const HOST = '0.0.0.0';
const PORT = Number(process.env.PORT) || 8080;
const ROOT_DIR = path.resolve(__dirname);
const INDEX_PATH = path.join(ROOT_DIR, 'index.html');

const GITHUB_REPO = 'lnreddy-labs/filepad';
const GITHUB_LATEST_RELEASE_URL = `https://api.github.com/repos/${GITHUB_REPO}/releases/latest`;
const RELEASE_CACHE_TTL_MS = 300 * 1000;
const RELEASE_ERROR_RETRY_MS = 60 * 1000;
const GITHUB_TIMEOUT_MS = 4000;
const SHA_FETCH_TIMEOUT_MS = 2000;

const FALLBACK_RELEASE = Object.freeze({
  tag: 'v0.5.0',
  name: 'v0.5.0',
  publishedAt: '2026-12-29T00:00:00Z',
  releaseUrl: 'https://github.com/lnreddy-labs/filepad/releases/tag/v0.5.0',
  allReleasesUrl: 'https://github.com/lnreddy-labs/filepad/releases',
  repoUrl: 'https://github.com/lnreddy-labs/filepad',
  windowsAsset: Object.freeze({
    name: 'filepad-windows-x86_64.zip',
    size: 0,
    downloadUrl: 'https://github.com/lnreddy-labs/filepad/releases/download/v0.5.0/filepad-windows-x86_64.zip',
    sha256: '',
    sha256Url: 'https://github.com/lnreddy-labs/filepad/releases/download/v0.5.0/filepad-windows-x86_64.zip.sha256',
  }),
  highlights: Object.freeze([
    '100% offline, zero AI bloat, zero telemetry — cross-platform Windows, macOS (Cmd shortcuts), and Linux',
    'Persistent auto-titled scratchpads, built-in side-by-side & semantic JSON/YAML diff, bookmarks, macros, and code folding',
    'True Portable Mode (portable.flag / --portable), CLI & stdin piping, and Single-Instance IPC',
    'Unified inspectors for JSONPath/JSONL, Excel/CSV stats, read-only SQLite SQL runner, Parquet, .tar.gz/.zst, and Offline Dev Tools (JWT, X.509, .env, .har, .ipynb)',
  ]),
});

const MIME_TYPES = Object.freeze({
  '.html': 'text/html; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.js': 'application/javascript; charset=utf-8',
  '.mjs': 'application/javascript; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.woff2': 'font/woff2',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.webp': 'image/webp',
  '.json': 'application/json; charset=utf-8',
  '.txt': 'text/plain; charset=utf-8',
  '.ico': 'image/x-icon',
});

const BLOCKED_FILES = new Set([
  'server.js',
  'package.json',
  'package-lock.json',
  'npm-shrinkwrap.json',
  'pnpm-lock.yaml',
  'yarn.lock',
  'dockerfile',
  'docker-compose.yml',
  'docker-compose.yaml',
  'procfile',
]);

const VERSIONED_REF_PATHS = new Set([
  'styles.css',
  'app.js',
  'favicon.svg',
  'assets/fonts.css',
]);

const SECURITY_HEADERS = Object.freeze({
  'X-Content-Type-Options': 'nosniff',
  'Referrer-Policy': 'strict-origin-when-cross-origin',
  'X-Frame-Options': 'DENY',
  'Content-Security-Policy':
    "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'",
});

const fileCache = new Map();
let releaseCache = {
  payload: FALLBACK_RELEASE,
  json: Buffer.from(JSON.stringify(FALLBACK_RELEASE), 'utf8'),
  expiresAt: 0,
};
let releaseInFlight = null;

function computeEtag(buffer) {
  return `"${crypto.createHash('sha256').update(buffer).digest('hex').slice(0, 10)}"`;
}

function unquoteEtag(etag) {
  return etag.replace(/^W\//, '').replace(/^"(.*)"$/, '$1');
}

function matchesIfNoneMatch(headerValue, etag) {
  if (!headerValue) return false;
  const trimmed = headerValue.trim();
  if (trimmed === '*') return true;
  const target = unquoteEtag(etag);
  return trimmed.split(',').some((candidate) => unquoteEtag(candidate.trim()) === target);
}

function readFileCached(absPath) {
  let stat;
  try {
    stat = fs.statSync(absPath);
  } catch {
    fileCache.delete(absPath);
    return null;
  }
  if (!stat.isFile()) return null;

  const cached = fileCache.get(absPath);
  if (cached && cached.mtimeMs === stat.mtimeMs && cached.size === stat.size) {
    return cached;
  }

  let data;
  try {
    data = fs.readFileSync(absPath);
  } catch {
    fileCache.delete(absPath);
    return null;
  }

  const entry = {
    data,
    etag: computeEtag(data),
    mtimeMs: stat.mtimeMs,
    size: stat.size,
  };
  fileCache.set(absPath, entry);
  return entry;
}

function resolveSafeStaticPath(decodedPathname) {
  if (!decodedPathname || decodedPathname.includes('\0') || decodedPathname.includes('\\')) {
    return null;
  }

  const normalized = path.posix.normalize(decodedPathname);
  if (!normalized.startsWith('/')) return null;

  const relativePosix = normalized.slice(1);
  if (!relativePosix) return null;

  const segments = relativePosix.split('/');
  for (const seg of segments) {
    if (!seg || seg === '.' || seg === '..' || seg.startsWith('.')) {
      return null;
    }
  }

  const lowerRel = relativePosix.toLowerCase();
  if (
    BLOCKED_FILES.has(lowerRel) ||
    lowerRel.startsWith('node_modules/')
  ) {
    return null;
  }

  const candidate = path.resolve(ROOT_DIR, ...segments);
  if (candidate !== ROOT_DIR && !candidate.startsWith(ROOT_DIR + path.sep)) {
    return null;
  }

  let realCandidate;
  try {
    realCandidate = fs.realpathSync(candidate);
  } catch {
    return null;
  }

  if (realCandidate !== ROOT_DIR && !realCandidate.startsWith(ROOT_DIR + path.sep)) {
    return null;
  }

  return realCandidate;
}

function renderIndexHtml() {
  const indexEntry = readFileCached(INDEX_PATH);
  if (!indexEntry) return null;

  let html = indexEntry.data.toString('utf8');
  html = html.replace(
    /\b(href|src)=(["'])(\/?(?:styles\.css|app\.js|favicon\.svg|assets\/fonts\.css))\2/g,
    (match, attr, quote, rawRef) => {
      const cleanRel = rawRef.startsWith('/') ? rawRef.slice(1) : rawRef;
      if (!VERSIONED_REF_PATHS.has(cleanRel)) return match;
      const assetPath = path.join(ROOT_DIR, ...cleanRel.split('/'));
      const assetEntry = readFileCached(assetPath);
      if (!assetEntry) return match;
      const version = unquoteEtag(assetEntry.etag);
      return `${attr}=${quote}${rawRef}?v=${version}${quote}`;
    }
  );

  return Buffer.from(html, 'utf8');
}

function isTrustedGitHubUrl(value) {
  return typeof value === 'string' && value.startsWith('https://github.com/');
}

function parseSha256Hex(raw) {
  if (typeof raw !== 'string') return '';
  const match = raw.match(/\b([a-f0-9]{64})\b/i);
  return match ? match[1].toLowerCase() : '';
}

async function fetchSha256FromAsset(shaUrl) {
  if (!isTrustedGitHubUrl(shaUrl)) return '';
  try {
    const res = await fetch(shaUrl, {
      headers: {
        'User-Agent': 'filepad-site',
        Accept: 'text/plain',
      },
      signal: AbortSignal.timeout(SHA_FETCH_TIMEOUT_MS),
    });
    if (!res.ok) return '';
    const text = await res.text();
    return parseSha256Hex(text);
  } catch {
    return '';
  }
}

function cleanMarkdownText(line) {
  let text = line.trim();
  // Strip markdown links [label](url) -> label
  text = text.replace(/\[([^\]]+)\]\([^)]+\)/g, '$1');
  // Strip inline images ![alt](url) -> alt
  text = text.replace(/!\[([^\]]*)\]\([^)]+\)/g, '$1');
  // Strip trailing GitHub auto-generated PR attribution (" by @user in https://...")
  text = text.replace(/\s+by\s+@[a-zA-Z0-9_-]+\s+in\s+https?:\/\/\S+$/i, '');
  // Strip bold/italic/code/strikethrough markers
  text = text.replace(/(\*\*|__|~~|`)/g, '');
  // Collapse whitespace
  text = text.replace(/\s+/g, ' ').trim();
  if (text.length > 160) {
    text = `${text.slice(0, 157).trimEnd()}...`;
  }
  return text;
}

function parseReleaseHighlights(body, maxItems = 6) {
  if (typeof body !== 'string' || !body.trim()) return [];

  const bullets = [];
  const paragraphs = [];
  const seen = new Set();
  let inCodeFence = false;

  for (const rawLine of body.split(/\r?\n/)) {
    const trimmed = rawLine.trim();
    if (trimmed.startsWith('```') || trimmed.startsWith('~~~')) {
      inCodeFence = !inCodeFence;
      continue;
    }
    if (inCodeFence || !trimmed) continue;
    // Skip HTML comments, horizontal rules, markdown headings, tables, and GitHub changelog links
    if (
      trimmed.startsWith('<!--') ||
      /^[-*_]{3,}$/.test(trimmed) ||
      /^#{1,6}\s/.test(trimmed) ||
      trimmed.startsWith('|') ||
      /^(\*\*)?Full Changelog(\*\*)?:/i.test(trimmed) ||
      /^SHA-?256\b/i.test(trimmed) ||
      /^[a-f0-9]{64}\b/i.test(trimmed)
    ) {
      continue;
    }

    const bulletMatch = trimmed.match(/^(?:[-*+]|\d+[.)])\s+(?:\[[ xX]\]\s+)?(.+)$/);
    if (bulletMatch) {
      const cleaned = cleanMarkdownText(bulletMatch[1]);
      const key = cleaned.toLowerCase();
      if (cleaned.length >= 6 && !seen.has(key)) {
        seen.add(key);
        bullets.push(cleaned);
        if (bullets.length >= maxItems) break;
      }
      continue;
    }

    const cleaned = cleanMarkdownText(trimmed);
    const key = cleaned.toLowerCase();
    if (cleaned.length >= 12 && !seen.has(key)) {
      seen.add(key);
      paragraphs.push(cleaned);
    }
  }

  if (bullets.length > 0) return bullets.slice(0, maxItems);
  return paragraphs.slice(0, maxItems);
}

async function fetchLatestReleaseFromGitHub() {
  const res = await fetch(GITHUB_LATEST_RELEASE_URL, {
    headers: {
      'User-Agent': 'filepad-site',
      Accept: 'application/vnd.github+json',
    },
    signal: AbortSignal.timeout(GITHUB_TIMEOUT_MS),
  });

  if (!res.ok) {
    throw new Error(`GitHub API responded ${res.status}`);
  }

  const data = await res.json();
  if (!data || typeof data !== 'object' || typeof data.tag_name !== 'string' || !data.tag_name) {
    throw new Error('Invalid GitHub release payload');
  }

  const tag = data.tag_name;
  const name = typeof data.name === 'string' && data.name.trim() ? data.name.trim() : tag;
  const publishedAt =
    typeof data.published_at === 'string' && data.published_at
      ? data.published_at
      : FALLBACK_RELEASE.publishedAt;
  const releaseUrl = isTrustedGitHubUrl(data.html_url)
    ? data.html_url
    : `https://github.com/${GITHUB_REPO}/releases/tag/${encodeURIComponent(tag)}`;

  const assets = Array.isArray(data.assets) ? data.assets : [];
  const winAssetRaw = assets.find(
    (a) =>
      a &&
      typeof a.name === 'string' &&
      /windows.*\.zip$/i.test(a.name) &&
      isTrustedGitHubUrl(a.browser_download_url)
  );

  let windowsAsset = FALLBACK_RELEASE.windowsAsset;
  if (winAssetRaw) {
    const shaAssetRaw = assets.find(
      (a) =>
        a &&
        typeof a.name === 'string' &&
        a.name.toLowerCase() === `${winAssetRaw.name}.sha256`.toLowerCase() &&
        isTrustedGitHubUrl(a.browser_download_url)
    );

    const sha256Url = shaAssetRaw
      ? shaAssetRaw.browser_download_url
      : tag === FALLBACK_RELEASE.tag && winAssetRaw.name === FALLBACK_RELEASE.windowsAsset.name
        ? FALLBACK_RELEASE.windowsAsset.sha256Url
        : '';

    let sha256 = '';
    if (typeof winAssetRaw.digest === 'string' && winAssetRaw.digest.toLowerCase().startsWith('sha256:')) {
      sha256 = parseSha256Hex(winAssetRaw.digest.slice(7));
    }
    if (!sha256 && tag === FALLBACK_RELEASE.tag && winAssetRaw.name === FALLBACK_RELEASE.windowsAsset.name) {
      sha256 = FALLBACK_RELEASE.windowsAsset.sha256;
    }
    if (!sha256 && sha256Url) {
      sha256 = await fetchSha256FromAsset(sha256Url);
    }

    const size =
      typeof winAssetRaw.size === 'number' && Number.isFinite(winAssetRaw.size) && winAssetRaw.size >= 0
        ? winAssetRaw.size
        : FALLBACK_RELEASE.windowsAsset.size;

    windowsAsset = {
      name: winAssetRaw.name,
      size,
      downloadUrl: winAssetRaw.browser_download_url,
      sha256,
      sha256Url,
    };
  }

  const parsedHighlights = parseReleaseHighlights(data.body);
  const highlights =
    parsedHighlights.length > 0 ? parsedHighlights : [...FALLBACK_RELEASE.highlights];

  return {
    tag,
    name,
    publishedAt,
    releaseUrl,
    allReleasesUrl: FALLBACK_RELEASE.allReleasesUrl,
    repoUrl: FALLBACK_RELEASE.repoUrl,
    windowsAsset,
    highlights,
  };
}

async function getReleaseJsonBuffer() {
  const now = Date.now();
  if (now < releaseCache.expiresAt) {
    return releaseCache.json;
  }

  if (!releaseInFlight) {
    releaseInFlight = (async () => {
      try {
        const payload = await fetchLatestReleaseFromGitHub();
        const json = Buffer.from(JSON.stringify(payload), 'utf8');
        releaseCache = {
          payload,
          json,
          expiresAt: Date.now() + RELEASE_CACHE_TTL_MS,
        };
      } catch {
        releaseCache = {
          payload: releaseCache.payload || FALLBACK_RELEASE,
          json: releaseCache.json,
          expiresAt: Date.now() + RELEASE_ERROR_RETRY_MS,
        };
      } finally {
        releaseInFlight = null;
      }
      return releaseCache.json;
    })();
  }

  return releaseInFlight;
}

function sendBuffer(req, res, statusCode, headers, body) {
  const finalHeaders = {
    ...SECURITY_HEADERS,
    ...headers,
    'Content-Length': body.length,
  };
  res.writeHead(statusCode, finalHeaders);
  if (req.method === 'HEAD') {
    res.end();
  } else {
    res.end(body);
  }
}

function sendJson(req, res, statusCode, cacheControl, bodyBuffer) {
  sendBuffer(
    req,
    res,
    statusCode,
    {
      'Content-Type': 'application/json; charset=utf-8',
      'Cache-Control': cacheControl,
    },
    bodyBuffer
  );
}

function sendText(req, res, statusCode, message, extraHeaders = {}) {
  sendBuffer(
    req,
    res,
    statusCode,
    {
      'Content-Type': 'text/plain; charset=utf-8',
      'Cache-Control': 'no-store',
      ...extraHeaders,
    },
    Buffer.from(message, 'utf8')
  );
}

function serveIndex(req, res) {
  const htmlBuffer = renderIndexHtml();
  if (!htmlBuffer) {
    sendText(req, res, 500, 'Internal Server Error');
    return;
  }
  sendBuffer(
    req,
    res,
    200,
    {
      'Content-Type': 'text/html; charset=utf-8',
      'Cache-Control': 'no-store, no-cache, must-revalidate',
      Pragma: 'no-cache',
      Expires: '0',
    },
    htmlBuffer
  );
}

function serveStaticFile(req, res, absPath, parsedUrl) {
  const entry = readFileCached(absPath);
  if (!entry) {
    sendText(req, res, 404, 'Not Found');
    return;
  }

  const ext = path.extname(absPath).toLowerCase();
  const contentType = MIME_TYPES[ext] || 'application/octet-stream';
  const hasVersion = parsedUrl.searchParams.has('v') && parsedUrl.searchParams.get('v') !== '';
  const cacheControl = hasVersion ? 'public, max-age=31536000, immutable' : 'public, max-age=3600';

  if (matchesIfNoneMatch(req.headers['if-none-match'], entry.etag)) {
    res.writeHead(304, {
      ...SECURITY_HEADERS,
      ETag: entry.etag,
      'Cache-Control': cacheControl,
    });
    res.end();
    return;
  }

  sendBuffer(
    req,
    res,
    200,
    {
      'Content-Type': contentType,
      'Cache-Control': cacheControl,
      ETag: entry.etag,
    },
    entry.data
  );
}

const HEALTHZ_BODY = Buffer.from('{"ok":true}', 'utf8');
const API_NOT_FOUND_BODY = Buffer.from('{"error":"Not found"}', 'utf8');

const server = http.createServer(async (req, res) => {
  try {
    if (req.method !== 'GET' && req.method !== 'HEAD') {
      sendText(req, res, 405, 'Method Not Allowed', { Allow: 'GET, HEAD' });
      return;
    }

    let parsedUrl;
    try {
      parsedUrl = new URL(req.url || '/', 'http://localhost');
    } catch {
      sendText(req, res, 400, 'Bad Request');
      return;
    }

    let decodedPath;
    try {
      decodedPath = decodeURIComponent(parsedUrl.pathname);
    } catch {
      sendText(req, res, 400, 'Bad Request');
      return;
    }

    if (decodedPath === '/healthz') {
      sendJson(req, res, 200, 'no-store', HEALTHZ_BODY);
      return;
    }

    if (decodedPath === '/api/release') {
      const jsonBuffer = await getReleaseJsonBuffer();
      sendJson(req, res, 200, 'public, max-age=300', jsonBuffer);
      return;
    }

    if (decodedPath === '/api' || decodedPath.startsWith('/api/')) {
      sendJson(req, res, 404, 'no-store', API_NOT_FOUND_BODY);
      return;
    }

    if (decodedPath === '/' || decodedPath === '/index.html') {
      serveIndex(req, res);
      return;
    }

    const ext = path.posix.extname(decodedPath);
    const hasBlockedPattern =
      decodedPath.includes('\0') ||
      decodedPath.includes('\\') ||
      decodedPath.split('/').some((seg) => seg.startsWith('.') && seg.length > 0);

    if (hasBlockedPattern) {
      sendText(req, res, 404, 'Not Found');
      return;
    }

    const safePath = resolveSafeStaticPath(decodedPath);
    if (safePath) {
      serveStaticFile(req, res, safePath, parsedUrl);
      return;
    }

    if (ext) {
      sendText(req, res, 404, 'Not Found');
      return;
    }

    serveIndex(req, res);
  } catch {
    if (!res.headersSent) {
      sendText(req, res, 500, 'Internal Server Error');
    } else {
      res.end();
    }
  }
});

server.on('error', (err) => {
  console.error('Server error:', err.message);
  process.exit(1);
});

server.listen(PORT, HOST, () => {
  console.log(`filepad-site listening on http://${HOST}:${PORT}`);
});

function shutdown() {
  server.close(() => {
    process.exit(0);
  });
  setTimeout(() => process.exit(0), 5000).unref();
}

process.on('SIGTERM', shutdown);
process.on('SIGINT', shutdown);
