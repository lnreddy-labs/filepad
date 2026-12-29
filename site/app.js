(() => {
  'use strict';

  const TOTAL_LOG_WINDOWS = 840;
  const DEFAULT_LOG_WINDOW = 12;
  const LOG_WINDOW_BYTES = 262144; // 256 KB
  const LOG_LINES_PER_WINDOW = 18;

  // Deterministic pseudo-random helper for consistent log windows & minimap spikes.
  function mulberry32(seed) {
    let a = seed >>> 0;
    return () => {
      a |= 0;
      a = (a + 0x6d2b79f5) | 0;
      let t = Math.imul(a ^ (a >>> 15), 1 | a);
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  }

  // Hand-crafted rich default window (Window 12 of 840: 3 ERROR, 4 WARN, 11 INFO).
  const WINDOW_12_LINES = [
    '2026-12-27T06:14:22.018Z INFO  [stream] window offset 0x002C0000 (2.8 MB) aligned on UTF-8 boundary',
    '2026-12-27T06:14:22.094Z INFO  [io]     read 262,144 bytes from /var/log/production.log in 0.7ms',
    '2026-12-27T06:14:22.144Z WARN  [cache]  evicted 1,240 stale entries from L2 ring buffer (pressure=82%)',
    '2026-12-27T06:14:22.219Z INFO  [http]   GET /api/v2/sessions/active 200 OK (6ms) req_id=4a91c0',
    '2026-12-27T06:14:22.409Z ERROR [db]     deadlock detected on shard_04 — retrying tx #88412 (1/3)',
    '2026-12-27T06:14:22.495Z INFO  [db]     retry succeeded on shard_04 in 18ms (rows_affected=14)',
    '2026-12-27T06:14:22.612Z INFO  [worker] batch #44120 committed 8,192 rows to events_2026_12',
    '2026-12-27T06:14:22.731Z WARN  [pool]   connection checkout latency elevated (142ms > 100ms threshold)',
    '2026-12-27T06:14:22.884Z INFO  [sync]   checkpoint #9104 flushed cleanly to wal_seg_0039',
    '2026-12-27T06:14:23.015Z ERROR [auth]   token signature mismatch for req_id=9f2a1c (key_id=k7)',
    '2026-12-27T06:14:23.102Z INFO  [audit]  recorded rejected bearer token from 10.42.8.19',
    '2026-12-27T06:14:23.229Z INFO  [index]  compacted inverted postings seg_0081 (412 MB -> 198 MB)',
    '2026-12-27T06:14:23.380Z WARN  [disk]   write queue depth=38 on nvme0n1p1 (avg_wait=11.4ms)',
    '2026-12-27T06:14:23.512Z INFO  [http]   POST /v1/ingest 202 Accepted (14ms) payload=48.2KB',
    '2026-12-27T06:14:23.649Z ERROR [net]    upstream timeout 504 on region=eu-west-1 host=edge-03',
    '2026-12-27T06:14:23.702Z INFO  [net]    circuit breaker shifted traffic to replica-02 (healthy)',
    '2026-12-27T06:14:23.818Z WARN  [tls]    cert for metrics.internal expires in 13 days',
    '2026-12-27T06:14:23.941Z INFO  [health] all 12 readiness probes passing (rss=42.8 MB)',
  ];

  // Deterministic hotspot clusters so minimap ticks match actual window contents.
  const LOG_TEMPLATES = {
    INFO: [
      ['stream', (off, mb) => `window offset ${off} (${mb} MB) aligned on UTF-8 boundary`],
      ['http', () => 'POST /v1/ingest 202 Accepted (12ms) req_id=7c30e1'],
      ['http', () => 'GET /api/v2/status 200 OK (3ms) keepalive=true'],
      ['worker', (_o, _m, n) => `batch #${44000 + n} committed 4,096 rows in 29ms`],
      ['sync', (_o, _m, n) => `checkpoint #${9000 + n} flushed cleanly to wal_seg_0041`],
      ['index', (_o, _m, n) => `segment seg_${String(n % 99).padStart(4, '0')} verified crc32=ok`],
      ['io', () => 'read 262,144 bytes from /var/log/production.log in 0.6ms'],
      ['health', () => 'all 12 readiness probes passing (rss=43.1 MB)'],
      ['db', () => 'replica lag 4.2ms across shard_01..shard_08'],
      ['audit', () => 'session rotation completed for 128 active workers'],
    ],
    WARN: [
      ['cache', () => 'evicted 980 stale entries from L2 ring buffer (pressure=79%)'],
      ['pool', (_o, _m, n) => `connection checkout latency elevated (${108 + (n % 90)}ms > 100ms)`],
      ['disk', (_o, _m, n) => `write queue depth=${24 + (n % 30)} on nvme0n1p1`],
      ['retry', () => 'retrying idempotent webhook delivery attempt 2/5'],
      ['tls', () => 'leaf certificate for ingest.internal rotates in 9 days'],
      ['gc', () => 'page cache trim reclaimed 18.4 MB in 4.1ms'],
    ],
    ERROR: [
      ['db', (_o, _m, n) => `deadlock detected on shard_0${(n % 6) + 1} — retrying (1/3)`],
      ['auth', (_o, _m, n) => `token signature mismatch for req_id=${(n * 2654435761 >>> 0).toString(16).slice(0, 6)}`],
      ['net', () => 'upstream timeout 504 on region=eu-west-1 host=edge-02'],
      ['parser', (_o, _m, n) => `malformed JSON payload at byte ${n * 19} (unexpected EOF)`],
      ['queue', () => 'dead-letter queue threshold breached (depth=142 > 100)'],
    ],
  };

  function getWindowOffset(winNum) {
    return (winNum - 1) * LOG_WINDOW_BYTES;
  }

  function formatHexOffset(offset) {
    return `0x${offset.toString(16).toUpperCase().padStart(8, '0')}`;
  }

  function getWindowHotspot(winNum) {
    if (winNum === DEFAULT_LOG_WINDOW) return { err: 3, warn: 4 };
    // Cluster realistic incident spikes across the 840-window log with quiet dark gaps between them.
    const r = mulberry32(winNum * 7919 + 13)();
    const inIncident =
      (winNum >= 96 && winNum <= 116) ||
      (winNum >= 265 && winNum <= 292) ||
      (winNum >= 488 && winNum <= 518) ||
      (winNum >= 682 && winNum <= 700) ||
      (winNum >= 792 && winNum <= 808);

    if (inIncident) {
      return {
        err: r > 0.42 ? 2 + Math.floor(r * 2) : 0,
        warn: r > 0.25 ? 2 + Math.floor(r * 3) : 1,
      };
    }
    return {
      err: r > 0.985 ? 1 : 0,
      warn: r > 0.92 ? 1 : 0,
    };
  }

  const generatedLogCache = new Map();

  function getDefaultLogWindowLines(winNum) {
    if (winNum === DEFAULT_LOG_WINDOW) {
      return WINDOW_12_LINES;
    }
    if (generatedLogCache.has(winNum)) {
      return generatedLogCache.get(winNum);
    }

    const rng = mulberry32(winNum * 4099 + 97);
    const { err: errTarget, warn: warnTarget } = getWindowHotspot(winNum);
    const levels = Array(LOG_LINES_PER_WINDOW).fill('INFO');

    const chosen = new Set();
    let placedErr = 0;
    while (placedErr < errTarget && chosen.size < LOG_LINES_PER_WINDOW) {
      const idx = 1 + Math.floor(rng() * (LOG_LINES_PER_WINDOW - 2));
      if (!chosen.has(idx)) {
        chosen.add(idx);
        levels[idx] = 'ERROR';
        placedErr += 1;
      }
    }
    let placedWarn = 0;
    while (placedWarn < warnTarget && chosen.size < LOG_LINES_PER_WINDOW) {
      const idx = Math.floor(rng() * LOG_LINES_PER_WINDOW);
      if (!chosen.has(idx)) {
        chosen.add(idx);
        levels[idx] = 'WARN';
        placedWarn += 1;
      }
    }

    const offset = getWindowOffset(winNum);
    const offHex = formatHexOffset(offset);
    const mbText = (offset / (1024 * 1024)).toFixed(1);
    const baseMs = Date.UTC(2026, 11, 27, 6, 0, 0) + (winNum - 1) * 72000;

    const lines = levels.map((lvl, idx) => {
      const ts = new Date(baseMs + idx * 185 + Math.floor(rng() * 140)).toISOString();
      if (idx === 0 && lvl === 'INFO') {
        return `${ts} INFO  [stream] window offset ${offHex} (${mbText} MB) aligned on UTF-8 boundary`;
      }
      const list = LOG_TEMPLATES[lvl];
      const [mod, msgFn] = list[Math.floor(rng() * list.length)];
      const lvlPad = lvl.padEnd(5, ' ');
      const modPad = `[${mod}]`.padEnd(8, ' ');
      return `${ts} ${lvlPad} ${modPad} ${msgFn(offHex, mbText, winNum * 10 + idx)}`;
    });

    generatedLogCache.set(winNum, lines);
    return lines;
  }

  // Real binary firmware image (256 bytes = 16 hex rows) with ELF64 header + metadata strings + ASCII table.
  function buildFirmwareBytes() {
    const buf = new Uint8Array(256);
    const header = [
      // ELF64 magic, class=2, data=LE, version=1, OSABI=0
      0x7f, 0x45, 0x4c, 0x46, 0x02, 0x01, 0x01, 0x00,
      0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
      // e_type=ET_DYN (3), e_machine=x86_64 (0x3E), e_version=1, e_entry=0x1040
      0x03, 0x00, 0x3e, 0x00, 0x01, 0x00, 0x00, 0x00,
      0x40, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
      // e_phoff=0x40, e_shoff=0x000134A8
      0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
      0xa8, 0x34, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00,
      // e_flags, e_ehsize=64, e_phentsize=56, e_phnum=13, e_shentsize=64, e_shnum=30, e_shstrndx=29
      0x00, 0x00, 0x00, 0x00, 0x40, 0x00, 0x38, 0x00,
      0x0d, 0x00, 0x40, 0x00, 0x1e, 0x00, 0x1d, 0x00,
    ];
    buf.set(header, 0);

    const enc = new TextEncoder();
    const strings = [
      [0x40, 'FILEPAD_FW_v0.5.0'],
      [0x58, 'target=x86_64-win'],
      [0x70, 'BOOT_OK;WIN=256KB'],
      [0x88, 'ATOMIC_SPLICE=1'],
      [0x9c, 'CRC32:0xA834F12C'],
      [0xb4, '0123456789ABCDEF'],
      [0xc8, 'ABCDEFGHIJKLMNOP'],
      [0xd8, 'QRSTUVWXYZabcdef'],
      [0xe8, 'ghijklmnopqrstuv'],
    ];
    strings.forEach(([off, str]) => {
      buf.set(enc.encode(str), off);
    });
    // End-of-header sentinel bytes
    buf.set([0xde, 0xad, 0xbe, 0xef, 0x00, 0x05, 0x00, 0x00], 0xf8);
    return buf;
  }

  const FIRMWARE_BYTES = buildFirmwareBytes();

  const SAMPLE_CSV_RAW = [
    'order_id,customer,plan,amount_usd,status,region,created_at',
    'ORD-9041,"Northwind Labs",Team,480.00,Paid,us-east,2026-12-20',
    'ORD-9042,"Kestrel Systems",Enterprise,1950.00,Paid,eu-west,2026-12-21',
    'ORD-9043,"Helios Bio",Starter,95.00,Pending,ap-south,2026-12-21',
    'ORD-9044,"Vanguard Robotics",Enterprise,2400.00,Paid,us-west,2026-12-22',
    'ORD-9045,"Cinder Studio",Team,480.00,Refunded,eu-central,2026-12-23',
    'ORD-9046,"Meridian Freight",Team,480.00,Paid,us-east,2026-12-24',
    'ORD-9047,"Solstice Health",Enterprise,3200.00,Paid,us-west,2026-12-25',
    'ORD-9048,"Quarry Analytics",Starter,95.00,Pending,eu-west,2026-12-26',
    'ORD-9049,"Boreal Energy",Enterprise,1950.00,Paid,ap-southeast,2026-12-26',
    'ORD-9050,"Atlas Foundry",Team,480.00,Paid,us-east,2026-12-27',
  ].join('\n');

  const SAMPLE_JSON_RAW = JSON.stringify(
    {
      service: 'filepad-workspace',
      version: '0.5.0',
      platforms: ['Windows', 'macOS', 'Linux'],
      streaming: {
        enabled: true,
        thresholdMb: 16,
        windowBytes: 262144,
        atomicSpliceSave: true,
        liveTailFollow: true,
      },
      privacy: {
        offlineOnly: true,
        aiBloat: false,
        telemetryEndpoint: null,
        recoveryExcludes: ['.env*', '*.pem', '*.key', 'id_rsa'],
      },
      themes: ['Dark', 'Light', 'HighContrast', 'System'],
      inspectors: ['JSON/JSONL', 'CSV/Excel', 'SQLite SQL', 'Logs', 'Parquet', 'Hex', 'Archives', 'DevTools'],
      shortcuts: {
        quickOpen: 'Ctrl+P',
        commandPalette: 'Ctrl+Shift+P',
        findInFiles: 'Ctrl+Shift+F',
        bookmarks: 'Ctrl+F2',
      },
    },
    null,
    2
  );

  const SAMPLE_MD_RAW = [
    '# Filepad v0.5.0 Release Notes',
    '',
    'Filepad is a **100% offline, native Rust + GPUI** editor for Windows, macOS, and Linux—zero AI bloat, zero telemetry, zero Electron.',
    '',
    '## Highlights',
    '',
    '- **Daily-Driver Superpowers**: Auto-titled persistent scratchpads, built-in side-by-side & semantic JSON/YAML diff, bookmarks, macros, and code folding',
    '- **True Portable Mode & CLI**: Drop `portable.flag` (or pass `--portable`), pipe `cmd | filepad -`, and route opens via Single-Instance IPC',
    '- **Unified Native Inspectors**: JSONPath & JSONL, Excel `.xlsx`/`.ods` + CSV stats, read-only SQLite SQL runner, Apache Parquet, `.tar.gz`/`.zst` archives, and Offline Dev Tools (JWT, X.509, `.env`, `.har`, `.ipynb`)',
    '- **Scale Without Stalling**: Async 256 KB streaming windows, live OS `notify` reload, and streaming `tail -f` with Error-Density Minimap',
    '',
    '> Zero telemetry, zero forced AI, and memory-safe Rust binaries for Windows, macOS, and Linux.',
    '',
    '## Checklist',
    '',
    '- [x] Cross-platform builds for Windows x86_64, macOS arm64/x86_64, and Linux x86_64',
    '- [x] Built-in side-by-side diff, bookmarks, macros, and `pulldown-cmark` Markdown',
    '- [x] Offline Dev Tools drawer for JWT, Base64, X.509, `.env`, `.har`, and `.ipynb`',
    '',
    '## Streaming Window Example',
    '',
    '```rust',
    'pub fn read_text_window_aligned(path: &Path, offset: u64, enc: Encoding) -> io::Result<TextWindow> {',
    '    let slice = read_aligned_slice(path, offset, 262_144)?;',
    '    Ok(decode_with_offset_map(slice, enc))',
    '}',
    '```',
  ].join('\n');

  const DEMO_FILES = {
    log: {
      id: 'log',
      filename: 'production.log',
      breadcrumb: 'logs / production.log',
      kind: 'Log',
      encoding: 'UTF-8',
      eol: 'LF',
      size: '214.6 MB',
      streaming: true,
      editable: true,
      modes: [
        { id: 'raw', label: 'Raw' },
        { id: 'filtered', label: 'Filtered' },
      ],
      defaultMode: 'raw',
    },
    csv: {
      id: 'csv',
      filename: 'orders.csv',
      breadcrumb: 'data / orders.csv',
      kind: 'CSV',
      encoding: 'UTF-8',
      eol: 'CRLF',
      size: '48 KB',
      streaming: false,
      editable: true,
      modes: [
        { id: 'table', label: 'Table' },
        { id: 'raw', label: 'Raw' },
      ],
      defaultMode: 'table',
      raw: SAMPLE_CSV_RAW,
    },
    json: {
      id: 'json',
      filename: 'service.json',
      breadcrumb: 'config / service.json',
      kind: 'JSON',
      encoding: 'UTF-8',
      eol: 'LF',
      size: '6 KB',
      streaming: false,
      editable: true,
      modes: [
        { id: 'tree', label: 'Tree' },
        { id: 'raw', label: 'Raw' },
      ],
      defaultMode: 'tree',
      raw: SAMPLE_JSON_RAW,
    },
    hex: {
      id: 'hex',
      filename: 'firmware.bin',
      breadcrumb: 'firmware / firmware.bin',
      kind: 'Binary',
      encoding: 'Binary',
      eol: '—',
      size: '2.0 MB',
      streaming: false,
      editable: false,
      modes: [
        { id: 'hex', label: 'Hex' },
        { id: 'strings', label: 'Strings' },
      ],
      defaultMode: 'hex',
    },
    md: {
      id: 'md',
      filename: 'notes.md',
      breadcrumb: 'docs / notes.md',
      kind: 'Markdown',
      encoding: 'UTF-8',
      eol: 'LF',
      size: '14 KB',
      streaming: false,
      editable: true,
      modes: [
        { id: 'preview', label: 'Preview' },
        { id: 'raw', label: 'Raw' },
      ],
      defaultMode: 'preview',
      raw: SAMPLE_MD_RAW,
    },
  };

  const state = {
    tab: 'log',
    mode: 'raw',
    windowIdx: DEFAULT_LOG_WINDOW, // 1..840
    logFilters: new Set(), // 'ERROR' | 'WARN' | 'INFO'
    searchQuery: '',
    editingWindow: false,
    savedFlashTimer: null,
    jsonCollapsed: new Set(),
    cursor: { line: 1, col: 1 },
    editedContent: {
      log: {}, // keyed by windowIdx
      csv: null,
      json: null,
      md: null,
    },
  };

  const encoder = new TextEncoder();

  function escapeHtml(str) {
    return String(str)
      .replaceAll('&', '&amp;')
      .replaceAll('<', '&lt;')
      .replaceAll('>', '&gt;')
      .replaceAll('"', '&quot;')
      .replaceAll("'", '&#39;');
  }

  function escapeRegex(str) {
    return str.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  }

  function isSafeUrl(url) {
    if (typeof url !== 'string') return false;
    return url.startsWith('https://') || url.startsWith('http://') || url.startsWith('/');
  }

  function formatBytes(bytes) {
    if (!bytes || typeof bytes !== 'number' || Number.isNaN(bytes)) return '7.5 MB';
    const mb = bytes / (1024 * 1024);
    return `${mb.toFixed(1)} MB`;
  }

  let inEditorHighlight = false;

  // Safely escape text and highlight case-insensitive query matches without touching HTML tags/entities.
  function renderTextWithSearch(text, query) {
    const raw = String(text);
    const q = (query || '').trim();
    if (!q) return escapeHtml(raw);
    const re = new RegExp(`(${escapeRegex(q)})`, 'gi');
    const parts = raw.split(re);
    const markOpen = inEditorHighlight
      ? '<mark class="search-hl" style="padding:0;border-radius:0">'
      : '<mark class="search-hl">';
    return parts
      .map((part, idx) =>
        idx % 2 === 1 ? `${markOpen}${escapeHtml(part)}</mark>` : escapeHtml(part)
      )
      .join('');
  }

  function countQueryMatches(text, query) {
    const q = (query || '').trim();
    if (!q || !text) return 0;
    const re = new RegExp(escapeRegex(q), 'gi');
    const matches = String(text).match(re);
    return matches ? matches.length : 0;
  }

  function getActiveRawText() {
    if (state.tab === 'log') {
      const edited = state.editedContent.log[state.windowIdx];
      if (typeof edited === 'string') return edited;
      return getDefaultLogWindowLines(state.windowIdx).join('\n');
    }
    if (state.tab === 'hex') {
      return extractAsciiStrings(FIRMWARE_BYTES).map((s) => s.text).join('\n');
    }
    const edited = state.editedContent[state.tab];
    return typeof edited === 'string' ? edited : DEMO_FILES[state.tab].raw;
  }

  function setActiveRawText(value) {
    if (state.tab === 'log') {
      state.editedContent.log[state.windowIdx] = value;
    } else if (state.tab !== 'hex') {
      state.editedContent[state.tab] = value;
    }
  }

  function getActiveFileBytes() {
    if (state.tab === 'hex') {
      return FIRMWARE_BYTES;
    }
    return encoder.encode(getActiveRawText());
  }

  function getLogLineLevel(line) {
    const colMatch = line.match(/^\d{4}-\d{2}-\d{2}T[\d:.]+Z\s+(ERROR|WARN|INFO|DEBUG|TRACE)\b/);
    if (colMatch) {
      return colMatch[1] === 'ERROR' || colMatch[1] === 'WARN' || colMatch[1] === 'INFO'
        ? colMatch[1]
        : 'OTHER';
    }
    const leadMatch = line.match(/^(ERROR|WARN|INFO)\b/);
    if (leadMatch) return leadMatch[1];
    if (/\sERROR\s/.test(line)) return 'ERROR';
    if (/\sWARN\s/.test(line)) return 'WARN';
    if (/\sINFO\s/.test(line)) return 'INFO';
    return 'OTHER';
  }

  function getBaseLineNumber() {
    if (state.tab === 'log') {
      return (state.windowIdx - 1) * LOG_LINES_PER_WINDOW + 1;
    }
    return 1;
  }

  // RFC-4180 aware CSV parser (handles quoted commas and escaped double quotes).
  function parseCsv(text) {
    const rows = [];
    const lines = String(text).replace(/\r\n/g, '\n').replace(/\r/g, '\n').split('\n');
    for (const line of lines) {
      if (!line.length && rows.length > 0) continue;
      const cells = [];
      let cur = '';
      let inQuotes = false;
      for (let i = 0; i < line.length; i += 1) {
        const ch = line[i];
        if (inQuotes) {
          if (ch === '"') {
            if (line[i + 1] === '"') {
              cur += '"';
              i += 1;
            } else {
              inQuotes = false;
            }
          } else {
            cur += ch;
          }
        } else if (ch === '"') {
          inQuotes = true;
        } else if (ch === ',') {
          cells.push(cur);
          cur = '';
        } else {
          cur += ch;
        }
      }
      cells.push(cur);
      rows.push(cells);
    }
    return rows;
  }

  function extractAsciiStrings(bytes, minLen = 4) {
    const results = [];
    let start = -1;
    let buf = '';
    for (let i = 0; i <= bytes.length; i += 1) {
      const b = i < bytes.length ? bytes[i] : 0;
      if (b >= 0x20 && b <= 0x7e) {
        if (start === -1) start = i;
        buf += String.fromCharCode(b);
      } else {
        if (buf.length >= minLen) {
          results.push({ offset: start, text: buf });
        }
        start = -1;
        buf = '';
      }
    }
    return results;
  }

  function formatLogLineInner(line, query) {
    const match = line.match(/^(\d{4}-\d{2}-\d{2}T[\d:.]+Z)(\s+)(ERROR|WARN|INFO|DEBUG|TRACE)(\s+)(\[[^\]]+\])(.*)$/);
    if (!match) {
      return renderTextWithSearch(line, query);
    }
    const [, ts, sp1, lvl, sp2, mod, rest] = match;
    const lvlClass =
      lvl === 'ERROR' ? 'lvl-error' : lvl === 'WARN' ? 'lvl-warn' : 'lvl-info';
    return (
      `<span class="log-ts">${renderTextWithSearch(ts, query)}</span>` +
      escapeHtml(sp1) +
      `<span class="${lvlClass}">${renderTextWithSearch(lvl, query)}</span>` +
      escapeHtml(sp2) +
      `<span class="log-mod">${renderTextWithSearch(mod, query)}</span>` +
      renderTextWithSearch(rest, query)
    );
  }

  function highlightJsonLine(line, query) {
    // Tokenize safely per line for overlay editor and raw view.
    const tokenRe = /("(?:\\.|[^"\\])*")(\s*:)?|\b(true|false|null)\b|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/g;
    let out = '';
    let lastIndex = 0;
    let m;
    while ((m = tokenRe.exec(line)) !== null) {
      if (m.index > lastIndex) {
        out += renderTextWithSearch(line.slice(lastIndex, m.index), query);
      }
      if (m[1] !== undefined) {
        if (m[2] !== undefined) {
          out += `<span class="json-key">${renderTextWithSearch(m[1], query)}</span>${escapeHtml(m[2])}`;
        } else {
          out += `<span class="json-str">${renderTextWithSearch(m[1], query)}</span>`;
        }
      } else if (m[3] !== undefined) {
        const cls = m[3] === 'null' ? 'json-null' : 'json-bool';
        out += `<span class="${cls}">${renderTextWithSearch(m[3], query)}</span>`;
      } else {
        out += `<span class="json-num">${renderTextWithSearch(m[0], query)}</span>`;
      }
      lastIndex = tokenRe.lastIndex;
    }
    if (lastIndex < line.length) {
      out += renderTextWithSearch(line.slice(lastIndex), query);
    }
    return out;
  }

  function highlightMarkdownLine(line, query, inFence) {
    if (line.trimStart().startsWith('```')) {
      return `<span class="json-null">${renderTextWithSearch(line, query)}</span>`;
    }
    if (inFence) {
      return `<span class="json-str">${renderTextWithSearch(line, query)}</span>`;
    }
    if (/^#{1,6}\s/.test(line)) {
      return `<span class="lvl-warn">${renderTextWithSearch(line, query)}</span>`;
    }
    if (/^\s*>\s/.test(line)) {
      return `<span class="log-ts">${renderTextWithSearch(line, query)}</span>`;
    }
    if (/^\s*[-*]\s/.test(line)) {
      return `<span class="lvl-info">${renderTextWithSearch(line.slice(0, line.indexOf(line.trimStart()) + 1), query)}</span>${renderTextWithSearch(line.slice(line.indexOf(line.trimStart()) + 1), query)}`;
    }
    return renderTextWithSearch(line, query);
  }

  function highlightCsvLine(line, isHeader, query) {
    if (isHeader) {
      return `<span class="json-key">${renderTextWithSearch(line, query)}</span>`;
    }
    return renderTextWithSearch(line, query);
  }

  function buildEditorHighlightHtml(text, query = '') {
    const q = (query || '').trim();
    const lines = String(text).split('\n');
    let inFence = false;
    inEditorHighlight = true;
    try {
      const html = lines.map((line, idx) => {
        if (state.tab === 'log') {
          return formatLogLineInner(line, q);
        }
        if (state.tab === 'json') {
          return highlightJsonLine(line, q);
        }
        if (state.tab === 'csv') {
          return highlightCsvLine(line, idx === 0, q);
        }
        if (state.tab === 'md') {
          const isFence = line.trimStart().startsWith('```');
          const out = highlightMarkdownLine(line, q, inFence);
          if (isFence) inFence = !inFence;
          return out;
        }
        return renderTextWithSearch(line, q);
      });
      // Append trailing newline so <pre> height matches <textarea> when text ends with '\n'.
      return html.join('\n') + (text.endsWith('\n') ? '\n ' : '\n');
    } finally {
      inEditorHighlight = false;
    }
  }

  function renderLogView(query) {
    const rawLines = getActiveRawText().split('\n');
    const baseLn = getBaseLineNumber();
    const activeFilters = state.logFilters;

    const visible = [];
    rawLines.forEach((line, idx) => {
      const lvl = getLogLineLevel(line);
      if (state.mode === 'filtered' && activeFilters.size > 0 && !activeFilters.has(lvl)) {
        return;
      }
      visible.push({ line, ln: baseLn + idx, lvl });
    });

    const matchCount = query
      ? visible.reduce((sum, item) => sum + countQueryMatches(item.line, query), 0)
      : 0;

    if (!visible.length) {
      return {
        html: '<div class="demo-empty">No log lines match the active level filters. Clear a chip or switch to Raw.</div>',
        matchCount: 0,
      };
    }

    const html = visible
      .map(({ line, ln, lvl }) => {
        const errClass = lvl === 'ERROR' ? ' is-error-hl' : '';
        return (
          `<div class="log-line${errClass}">` +
          `<span class="log-ln">${ln}</span>` +
          `<span class="log-msg">${formatLogLineInner(line, query)}</span>` +
          `</div>`
        );
      })
      .join('');

    return { html, matchCount };
  }

  function renderRawCodeView(text, lineFormatter, query) {
    const lines = String(text).split('\n');
    const baseLn = getBaseLineNumber();
    const matchCount = query ? countQueryMatches(text, query) : 0;
    let inFence = false;
    const html = lines
      .map((line, idx) => {
        let content;
        if (state.tab === 'md') {
          const isFence = line.trimStart().startsWith('```');
          content = highlightMarkdownLine(line, query, inFence);
          if (isFence) inFence = !inFence;
        } else {
          content = lineFormatter(line, idx, query);
        }
        return (
          `<div class="log-line">` +
          `<span class="log-ln">${baseLn + idx}</span>` +
          `<span class="log-msg">${content || '&nbsp;'}</span>` +
          `</div>`
        );
      })
      .join('');
    return { html, matchCount };
  }

  function renderCsvTableView(query) {
    const raw = getActiveRawText();
    const rows = parseCsv(raw);
    if (!rows.length) {
      return { html: '<div class="demo-empty">CSV buffer is empty.</div>', matchCount: 0 };
    }
    const headers = rows[0];
    const bodyRows = rows.slice(1);
    let matchCount = 0;

    const headHtml = headers
      .map((cell) => {
        matchCount += countQueryMatches(cell, query);
        return `<th>${renderTextWithSearch(cell, query)}</th>`;
      })
      .join('');

    const bodyHtml = bodyRows
      .map((row) => {
        const tds = headers
          .map((_, colIdx) => {
            const val = row[colIdx] ?? '';
            matchCount += countQueryMatches(val, query);
            return `<td>${renderTextWithSearch(val, query)}</td>`;
          })
          .join('');
        return `<tr>${tds}</tr>`;
      })
      .join('');

    return {
      html: `<div class="csv-table-wrap"><table class="csv-table"><thead><tr>${headHtml}</tr></thead><tbody>${bodyHtml}</tbody></table></div>`,
      matchCount,
    };
  }

  function renderJsonNode(value, key, path, isLast, depth, query) {
    const indent = '  '.repeat(depth);
    const comma = isLast ? '' : ',';
    const keyHtml =
      key !== null
        ? `<span class="json-key">&quot;${renderTextWithSearch(key, query)}&quot;</span>: `
        : '';

    if (value === null) {
      return `<div class="json-row">${indent}${keyHtml}<span class="json-null">${renderTextWithSearch('null', query)}</span>${comma}</div>`;
    }
    if (typeof value === 'boolean') {
      return `<div class="json-row">${indent}${keyHtml}<span class="json-bool">${renderTextWithSearch(String(value), query)}</span>${comma}</div>`;
    }
    if (typeof value === 'number') {
      return `<div class="json-row">${indent}${keyHtml}<span class="json-num">${renderTextWithSearch(String(value), query)}</span>${comma}</div>`;
    }
    if (typeof value === 'string') {
      return `<div class="json-row">${indent}${keyHtml}<span class="json-str">&quot;${renderTextWithSearch(value, query)}&quot;</span>${comma}</div>`;
    }

    const isArr = Array.isArray(value);
    const openChar = isArr ? '[' : '{';
    const closeChar = isArr ? ']' : '}';
    const entries = isArr ? value.map((v, i) => [null, v, `${path}[${i}]`]) : Object.entries(value).map(([k, v]) => [k, v, `${path}.${k}`]);

    if (!entries.length) {
      return `<div class="json-row">${indent}${keyHtml}${openChar}${closeChar}${comma}</div>`;
    }

    const collapsed = state.jsonCollapsed.has(path);
    const summaryLabel = isArr
      ? `${entries.length} ${entries.length === 1 ? 'item' : 'items'}`
      : `${entries.length} ${entries.length === 1 ? 'key' : 'keys'}`;
    const toggleBtn =
      `<button type="button" class="json-toggle" data-json-path="${escapeHtml(path)}" aria-expanded="${String(!collapsed)}" aria-label="${collapsed ? 'Expand' : 'Collapse'} ${escapeHtml(key !== null ? String(key) : 'node')}">` +
      `${collapsed ? '&#9656;' : '&#9662;'}</button>`;

    if (collapsed) {
      return (
        `<div class="json-row">${indent}${toggleBtn}${keyHtml}${openChar} ` +
        `<span class="json-null">${escapeHtml(summaryLabel)}</span> ${closeChar}${comma}</div>`
      );
    }

    const childrenHtml = entries
      .map(([childKey, childVal, childPath], idx) =>
        renderJsonNode(childVal, childKey, childPath, idx === entries.length - 1, depth + 1, query)
      )
      .join('');

    return (
      `<div class="json-branch">` +
      `<div class="json-row">${indent}${toggleBtn}${keyHtml}${openChar}</div>` +
      `${childrenHtml}` +
      `<div class="json-row">${indent}${closeChar}${comma}</div>` +
      `</div>`
    );
  }

  function renderJsonTreeView(query) {
    const raw = getActiveRawText();
    const matchCount = query ? countQueryMatches(raw, query) : 0;
    try {
      const parsed = JSON.parse(raw);
      return {
        html: `<div class="json-tree">${renderJsonNode(parsed, null, '$', true, 0, query)}</div>`,
        matchCount,
      };
    } catch (err) {
      const fallback = renderRawCodeView(raw, (line, _idx, q) => highlightJsonLine(line, q), query);
      return {
        html: `<div class="demo-empty">Invalid JSON (${escapeHtml(err.message)}) — showing raw text.</div>${fallback.html}`,
        matchCount: fallback.matchCount,
      };
    }
  }

  function renderHexView(query) {
    const bytes = getActiveFileBytes();
    const rows = [];
    let matchCount = 0;

    for (let off = 0; off < bytes.length; off += 16) {
      const slice = bytes.subarray(off, Math.min(off + 16, bytes.length));
      const offStr = off.toString(16).toUpperCase().padStart(8, '0');
      const hexParts = [];
      let ascii = '';
      for (let i = 0; i < 16; i += 1) {
        if (i < slice.length) {
          const b = slice[i];
          hexParts.push(b.toString(16).toUpperCase().padStart(2, '0'));
          ascii += b >= 0x20 && b <= 0x7e ? String.fromCharCode(b) : '.';
        } else {
          hexParts.push('  ');
          ascii += ' ';
        }
        if (i === 7) hexParts.push('');
      }
      const hexStr = hexParts.join(' ');
      if (query) {
        matchCount += countQueryMatches(hexStr, query) + countQueryMatches(ascii, query);
      }
      rows.push(
        `<div class="hex-row">` +
        `<span class="hex-off">${offStr}</span>` +
        `<span class="hex-bytes">${renderTextWithSearch(hexStr, query)}</span>` +
        `<span class="hex-ascii">|${renderTextWithSearch(ascii, query)}|</span>` +
        `</div>`
      );
    }

    return { html: `<div class="hex-dump">${rows.join('')}</div>`, matchCount };
  }

  function renderStringsView(query) {
    const bytes = getActiveFileBytes();
    const found = extractAsciiStrings(bytes, 4);
    let matchCount = 0;
    const html = found
      .map(({ offset, text }) => {
        matchCount += countQueryMatches(text, query);
        const offHex = `0x${offset.toString(16).toUpperCase().padStart(4, '0')}`;
        return (
          `<div class="log-line">` +
          `<span class="log-ln">${offHex}</span>` +
          `<span class="log-msg">${renderTextWithSearch(text, query)}</span>` +
          `</div>`
        );
      })
      .join('');
    return {
      html: html || '<div class="demo-empty">No printable ASCII strings found.</div>',
      matchCount,
    };
  }

  function formatInlineMarkdown(text, query) {
    // Tokenize inline code, bold, and italic before inserting <mark class="search-hl"> tags
    // so searching for '*' or '`' never splits generated HTML tags.
    const tokenRe = /(`[^`]+`|\*\*[^*]+\*\*|\*[^*]+\*)/g;
    return String(text)
      .split(tokenRe)
      .map((segment, idx) => {
        if (idx % 2 === 1) {
          if (segment.startsWith('`') && segment.endsWith('`')) {
            return `<code>${renderTextWithSearch(segment.slice(1, -1), query)}</code>`;
          }
          if (segment.startsWith('**') && segment.endsWith('**')) {
            return `<strong>${renderTextWithSearch(segment.slice(2, -2), query)}</strong>`;
          }
          if (segment.startsWith('*') && segment.endsWith('*')) {
            return `<em>${renderTextWithSearch(segment.slice(1, -1), query)}</em>`;
          }
        }
        return renderTextWithSearch(segment, query);
      })
      .join('');
  }

  function renderMarkdownPreview(query) {
    const raw = getActiveRawText();
    const matchCount = query ? countQueryMatches(raw, query) : 0;
    const lines = raw.replace(/\r\n/g, '\n').split('\n');
    const out = [];
    let i = 0;

    while (i < lines.length) {
      const line = lines[i];

      if (line.trimStart().startsWith('```')) {
        const lang = line.trim().slice(3).trim();
        const codeLines = [];
        i += 1;
        while (i < lines.length && !lines[i].trimStart().startsWith('```')) {
          codeLines.push(lines[i]);
          i += 1;
        }
        i += 1; // skip closing fence
        const cls = lang ? ` class="lang-${escapeHtml(lang)}"` : '';
        out.push(`<pre><code${cls}>${renderTextWithSearch(codeLines.join('\n'), query)}</code></pre>`);
        continue;
      }

      if (!line.trim()) {
        i += 1;
        continue;
      }

      const heading = line.match(/^(#{1,6})\s+(.+)$/);
      if (heading) {
        const level = Math.min(4, heading[1].length);
        out.push(`<h${level}>${formatInlineMarkdown(heading[2], query)}</h${level}>`);
        i += 1;
        continue;
      }

      if (/^>\s?/.test(line)) {
        const qLines = [];
        while (i < lines.length && /^>\s?/.test(lines[i])) {
          qLines.push(lines[i].replace(/^>\s?/, ''));
          i += 1;
        }
        out.push(`<blockquote>${formatInlineMarkdown(qLines.join(' '), query)}</blockquote>`);
        continue;
      }

      if (/^[-*]\s+/.test(line)) {
        const items = [];
        while (i < lines.length && /^[-*]\s+/.test(lines[i])) {
          const itemText = lines[i].replace(/^[-*]\s+/, '');
          const task = itemText.match(/^\[([ xX])\]\s+(.*)$/);
          if (task) {
            const checked = task[1].toLowerCase() === 'x';
            items.push(
              `<li class="md-task"><span class="md-check" aria-hidden="true">${checked ? '&#9745;' : '&#9744;'}</span> ${formatInlineMarkdown(task[2], query)}</li>`
            );
          } else {
            items.push(`<li>${formatInlineMarkdown(itemText, query)}</li>`);
          }
          i += 1;
        }
        out.push(`<ul>${items.join('')}</ul>`);
        continue;
      }

      const pLines = [];
      while (
        i < lines.length &&
        lines[i].trim() &&
        !lines[i].trimStart().startsWith('```') &&
        !/^(#{1,6}\s|>\s?|[-*]\s+)/.test(lines[i])
      ) {
        pLines.push(lines[i]);
        i += 1;
      }
      out.push(`<p>${formatInlineMarkdown(pLines.join(' '), query)}</p>`);
    }

    return { html: `<div class="md-preview">${out.join('')}</div>`, matchCount };
  }

  function setButtonLabel(btn, text) {
    if (!btn) return;
    const labelSpan = btn.querySelector('[data-btn-label], span:last-child');
    if (labelSpan && btn.querySelector('svg')) {
      labelSpan.textContent = text;
      return;
    }
    const svg = btn.querySelector('svg');
    if (svg) {
      // Preserve inline SVG icon and replace only text nodes.
      Array.from(btn.childNodes).forEach((node) => {
        if (node.nodeType === Node.TEXT_NODE) node.remove();
      });
      btn.appendChild(document.createTextNode(` ${text}`));
    } else {
      btn.textContent = text;
    }
  }

  function updateBanner(customText = null, isSavedFlash = false) {
    const banner = document.getElementById('demo-banner');
    if (!banner) return;
    const file = DEMO_FILES[state.tab];

    banner.classList.toggle('is-editing', state.editingWindow || isSavedFlash);
    banner.classList.toggle('is-saved', isSavedFlash);

    if (customText) {
      banner.textContent = customText;
      return;
    }

    if (state.tab === 'log') {
      const off = getWindowOffset(state.windowIdx);
      const offHex = formatHexOffset(off);
      const mb = (off / (1024 * 1024)).toFixed(1);
      banner.textContent = state.editingWindow
        ? `Editing window ${state.windowIdx} of ${TOTAL_LOG_WINDOWS} (256 KB slice · ${offHex}) — press Ctrl+S to save in place.`
        : `Streaming mode (${file.size}) · Window ${state.windowIdx} of ${TOTAL_LOG_WINDOWS} · Offset ${offHex} (${mb} MB) — 256 KB disk slice.`;
      return;
    }

    if (!file.editable) {
      banner.textContent = `Read-only binary view (${file.size}) — hex inspection of ${file.filename}.`;
      return;
    }

    banner.textContent = state.editingWindow
      ? `Editing ${file.filename} (${file.size} · ${file.encoding}) — press Ctrl+S to save buffer.`
      : `Local file (${file.size} · ${file.encoding} · ${file.eol}) — click Edit window to modify buffer.`;
  }

  function updateCursorStatus(line, col) {
    state.cursor = { line, col };
    const el = document.getElementById('demo-status-cursor');
    if (el) {
      el.textContent = `Ln ${line}, Col ${col}`;
    }
  }

  function computeCursorFromTextarea(ta) {
    const pos = ta.selectionStart || 0;
    const before = ta.value.slice(0, pos);
    const lines = before.split('\n');
    const line = getBaseLineNumber() + lines.length - 1;
    const col = lines[lines.length - 1].length + 1;
    return { line, col };
  }

  function renderEditorGutter(text) {
    const gutter = document.getElementById('demo-edit-gutter');
    if (!gutter) return;
    const lineCount = Math.max(1, String(text).split('\n').length);
    const base = getBaseLineNumber();
    const nums = [];
    for (let i = 0; i < lineCount; i += 1) {
      nums.push(base + i);
    }
    gutter.textContent = nums.join('\n');
  }

  function syncEditorOverlay(text) {
    const highlight = document.getElementById('demo-edit-highlight');
    if (highlight) {
      highlight.innerHTML = buildEditorHighlightHtml(text, state.searchQuery);
    }
    renderEditorGutter(text);
  }

  function syncEditorScroll() {
    const ta = document.getElementById('demo-edit-textarea');
    const highlight = document.getElementById('demo-edit-highlight');
    const gutter = document.getElementById('demo-edit-gutter');
    if (!ta) return;
    if (highlight) {
      highlight.scrollTop = ta.scrollTop;
      highlight.scrollLeft = ta.scrollLeft;
    }
    if (gutter) {
      gutter.scrollTop = ta.scrollTop;
    }
  }

  function renderModeControls(file) {
    const group = document.getElementById('demo-mode-group');
    if (!group) return;
    const modes =
      state.mode === 'hex' && !file.modes.some((m) => m.id === 'hex')
        ? [...file.modes, { id: 'hex', label: 'Hex' }]
        : file.modes;
    group.innerHTML = modes
      .map((m) => {
        const checked = state.mode === m.id && !state.editingWindow;
        return (
          `<button type="button" class="demo-mode-btn${checked ? ' is-active' : ''}" ` +
          `role="radio" aria-checked="${String(checked)}" data-mode="${escapeHtml(m.id)}">` +
          `${escapeHtml(m.label)}</button>`
        );
      })
      .join('');
  }

  function renderFilterChips() {
    const container = document.getElementById('demo-filter-chips');
    if (!container) return;

    if (state.tab !== 'log') {
      container.innerHTML = '';
      container.hidden = true;
      return;
    }

    container.hidden = false;
    const lines = getActiveRawText().split('\n');
    const counts = { ERROR: 0, WARN: 0, INFO: 0 };
    lines.forEach((line) => {
      const lvl = getLogLineLevel(line);
      if (lvl in counts) counts[lvl] += 1;
    });

    const defs = [
      { level: 'ERROR', cls: 'lvl-error' },
      { level: 'WARN', cls: 'lvl-warn' },
      { level: 'INFO', cls: 'lvl-info' },
    ];

    container.innerHTML = defs
      .map(({ level, cls }) => {
        const pressed = state.logFilters.has(level);
        return (
          `<button type="button" class="filter-chip ${cls}${pressed ? ' is-active' : ''}" ` +
          `data-filter-level="${level}" aria-pressed="${String(pressed)}">` +
          `<span>${level}</span> <span class="filter-count">${counts[level]}</span>` +
          `</button>`
        );
      })
      .join('');
  }

  let minimapBuilt = false;

  function ensureMinimap() {
    const minimap = document.getElementById('demo-minimap');
    if (!minimap || minimapBuilt) return;
    minimapBuilt = true;
    minimap.setAttribute('role', 'slider');
    minimap.setAttribute('aria-label', 'Log error density minimap');
    minimap.setAttribute('aria-valuemin', '1');
    minimap.setAttribute('aria-valuemax', String(TOTAL_LOG_WINDOWS));
    minimap.setAttribute('tabindex', '0');

    const frag = document.createDocumentFragment();
    // Sample 112 vertical buckets across the 840-window log; only emit ticks for clear bursts
    // or rare isolated spikes so quiet dark zones remain visible like Zed / VS Code.
    const buckets = 112;
    for (let i = 0; i < buckets; i += 1) {
      const startWin = Math.floor((i / buckets) * TOTAL_LOG_WINDOWS) + 1;
      const endWin = Math.max(startWin, Math.floor(((i + 1) / buckets) * TOTAL_LOG_WINDOWS));
      let errSum = 0;
      let warnSum = 0;
      for (let w = startWin; w <= endWin; w += 1) {
        const d = getWindowHotspot(w);
        errSum += d.err;
        warnSum += d.warn;
      }
      if (errSum >= 2 || warnSum >= 2) {
        const tick = document.createElement('span');
        const isErr = errSum >= 2;
        tick.className = `minimap-tick ${isErr ? 'lvl-error is-error' : 'lvl-warn is-warn'}`;
        tick.style.top = `${((i + 0.5) / buckets) * 100}%`;
        tick.style.opacity = isErr ? (errSum >= 5 ? '0.88' : '0.68') : warnSum >= 5 ? '0.62' : '0.45';
        frag.appendChild(tick);
      } else if (errSum === 1 || warnSum === 1) {
        const keep = mulberry32(i * 3571 + 7)();
        if (errSum === 1 ? keep > 0.4 : keep > 0.78) {
          const tick = document.createElement('span');
          const isErr = errSum === 1;
          tick.className = `minimap-tick ${isErr ? 'lvl-error is-error' : 'lvl-warn is-warn'}`;
          tick.style.top = `${((i + 0.5) / buckets) * 100}%`;
          tick.style.opacity = isErr ? '0.52' : '0.35';
          frag.appendChild(tick);
        }
      }
    }

    const viewport = document.createElement('span');
    viewport.className = 'minimap-viewport';
    viewport.id = 'demo-minimap-viewport';
    frag.appendChild(viewport);
    minimap.innerHTML = '';
    minimap.appendChild(frag);
  }

  function updateMinimap() {
    const minimap = document.getElementById('demo-minimap');
    if (!minimap) return;
    const isLog = state.tab === 'log';
    minimap.hidden = !isLog;
    if (!isLog) return;

    ensureMinimap();
    minimap.setAttribute('aria-valuenow', String(state.windowIdx));
    const vp = document.getElementById('demo-minimap-viewport');
    if (vp) {
      const pct = ((state.windowIdx - 1) / (TOTAL_LOG_WINDOWS - 1)) * 100;
      vp.style.top = `${Math.max(0, Math.min(94, pct))}%`;
    }
  }

  function updatePager() {
    const pager = document.getElementById('demo-pager');
    const prevBtn = document.getElementById('demo-prev-window');
    const nextBtn = document.getElementById('demo-next-window');
    const label = document.getElementById('demo-pager-label');
    if (!pager) return;

    const isLog = state.tab === 'log';
    pager.hidden = !isLog;
    if (!isLog) return;

    if (label) {
      label.textContent = `Window ${state.windowIdx} of ${TOTAL_LOG_WINDOWS}`;
    }
    if (prevBtn) prevBtn.disabled = state.windowIdx <= 1;
    if (nextBtn) nextBtn.disabled = state.windowIdx >= TOTAL_LOG_WINDOWS;
  }

  function updateSearchCount(count) {
    const el = document.getElementById('demo-search-count');
    if (!el) return;
    const q = state.searchQuery.trim();
    if (!q) {
      el.textContent = '';
      el.classList.remove('has-matches', 'no-matches');
      return;
    }
    el.textContent = count === 1 ? '1 match' : `${count} matches`;
    el.classList.toggle('has-matches', count > 0);
    el.classList.toggle('no-matches', count === 0);
  }

  function renderDemo({ preserveTextareaFocus = false } = {}) {
    const file = DEMO_FILES[state.tab];
    const breadcrumb = document.getElementById('demo-breadcrumb');
    const contentEl = document.getElementById('demo-content');
    const editorWrap = document.getElementById('demo-editor-wrap');
    const textarea = document.getElementById('demo-edit-textarea');
    const editBtn = document.getElementById('demo-edit-toggle');
    const searchInput = document.getElementById('demo-search-input');

    // Update sidebar tabs
    document.querySelectorAll('.demo-file-btn[data-file]').forEach((btn) => {
      const active = btn.dataset.file === state.tab;
      btn.classList.toggle('is-active', active);
      btn.setAttribute('aria-selected', String(active));
    });

    if (breadcrumb) breadcrumb.textContent = file.breadcrumb;

    // Status bar metadata
    const statusType = document.getElementById('demo-status-type');
    const statusEnc = document.getElementById('demo-status-encoding');
    const statusEol = document.getElementById('demo-status-eol');
    const statusSize = document.getElementById('demo-status-size');
    const statusMode = document.getElementById('demo-status-mode');
    if (statusType) statusType.textContent = file.kind;
    if (statusEnc) statusEnc.textContent = file.encoding;
    if (statusEol) statusEol.textContent = file.eol;
    if (statusSize) statusSize.textContent = file.size;
    if (statusMode) {
      const modeText = state.editingWindow
        ? 'Editing'
        : file.streaming
          ? 'Streaming'
          : !file.editable
            ? 'Read-only'
            : 'Local';
      statusMode.classList.toggle('is-editing', state.editingWindow);
      const dot = statusMode.querySelector('.status-dot');
      if (dot) {
        statusMode.replaceChildren(dot, document.createTextNode(` ${modeText}`));
      } else {
        statusMode.textContent = modeText;
      }
    }

    // Edit toggle visibility & state
    if (editBtn) {
      editBtn.hidden = !file.editable;
      editBtn.disabled = !file.editable;
      editBtn.setAttribute('aria-pressed', String(state.editingWindow));
      editBtn.classList.toggle('is-active', state.editingWindow);
      setButtonLabel(editBtn, state.editingWindow ? 'Done editing' : 'Edit window');
    }

    if (searchInput) {
      searchInput.placeholder = state.tab === 'log' ? 'Search entire file…' : 'Search current file…';
    }

    renderModeControls(file);
    renderFilterChips();
    updatePager();
    updateMinimap();
    updateBanner();

    const query = state.searchQuery.trim();

    if (state.editingWindow && file.editable && editorWrap && textarea && contentEl) {
      const rawText = getActiveRawText();
      contentEl.hidden = true;
      editorWrap.hidden = false;
      if (textarea.value !== rawText) {
        textarea.value = rawText;
      }
      syncEditorOverlay(textarea.value);
      syncEditorScroll();
      updateSearchCount(query ? countQueryMatches(textarea.value, query) : 0);
      if (preserveTextareaFocus) {
        const cur = computeCursorFromTextarea(textarea);
        updateCursorStatus(cur.line, cur.col);
      } else {
        updateCursorStatus(getBaseLineNumber(), 1);
      }
      return;
    }

    if (editorWrap) editorWrap.hidden = true;
    if (contentEl) contentEl.hidden = false;

    let rendered = { html: '', matchCount: 0 };

    if (state.mode === 'hex') {
      rendered = renderHexView(query);
    } else if (state.mode === 'strings') {
      rendered = renderStringsView(query);
    } else if (state.tab === 'log') {
      rendered = renderLogView(query);
    } else if (state.tab === 'csv') {
      rendered =
        state.mode === 'table'
          ? renderCsvTableView(query)
          : renderRawCodeView(getActiveRawText(), (line, idx, q) => highlightCsvLine(line, idx === 0, q), query);
    } else if (state.tab === 'json') {
      rendered =
        state.mode === 'tree'
          ? renderJsonTreeView(query)
          : renderRawCodeView(getActiveRawText(), (line, _idx, q) => highlightJsonLine(line, q), query);
    } else if (state.tab === 'md') {
      rendered =
        state.mode === 'preview'
          ? renderMarkdownPreview(query)
          : renderRawCodeView(getActiveRawText(), null, query);
    }

    if (contentEl) {
      contentEl.innerHTML = rendered.html;
    }
    updateSearchCount(rendered.matchCount);
    updateCursorStatus(getBaseLineNumber(), 1);
  }

  function selectFile(fileId, requestedMode = null) {
    if (!(fileId in DEMO_FILES)) return;
    const file = DEMO_FILES[fileId];
    state.tab = fileId;
    const validMode =
      requestedMode && (requestedMode === 'hex' || file.modes.some((m) => m.id === requestedMode))
        ? requestedMode
        : file.defaultMode;
    state.mode = validMode;
    state.editingWindow = false;
    state.logFilters.clear();
    if (fileId === 'log' && validMode === 'filtered') {
      state.logFilters.add('ERROR');
      state.logFilters.add('WARN');
    }
    renderDemo();
  }

  function jumpToLogWindow(winNum) {
    const clamped = Math.max(1, Math.min(TOTAL_LOG_WINDOWS, Math.round(winNum)));
    if (clamped === state.windowIdx) return;
    state.windowIdx = clamped;
    renderDemo();
  }

  function flashSavedBanner() {
    if (state.savedFlashTimer) {
      clearTimeout(state.savedFlashTimer);
    }
    updateBanner('Saved window in place — atomic splice simulated.', true);
    state.savedFlashTimer = setTimeout(() => {
      state.savedFlashTimer = null;
      updateBanner();
    }, 2200);
  }

  // Safely hydrate release metadata from GET /api/release without unsafe innerHTML.
  async function hydrateRelease() {
    try {
      const res = await fetch('/api/release', { headers: { Accept: 'application/json' } });
      if (!res.ok) return;
      const data = await res.json();
      if (!data || typeof data !== 'object') return;

      const tag = typeof data.tag === 'string' && data.tag.trim() ? data.tag.trim() : 'v0.5.0';
      const sizeText = formatBytes(data.windowsAsset?.size);

      document.querySelectorAll('[data-release-tag]').forEach((el) => {
        el.textContent = tag;
      });
      document.querySelectorAll('[data-release-meta]').forEach((el) => {
        el.textContent = `${tag} · ${sizeText} · x86_64`;
      });
      document.querySelectorAll('[data-asset-size]').forEach((el) => {
        el.textContent = sizeText;
      });
      document.querySelectorAll('[data-mobile-bar-meta]').forEach((el) => {
        el.textContent = `Windows · ${sizeText}`;
      });

      if (isSafeUrl(data.windowsAsset?.downloadUrl)) {
        document.querySelectorAll('[data-download-link]').forEach((el) => {
          el.setAttribute('href', data.windowsAsset.downloadUrl);
        });
      }
      if (isSafeUrl(data.releaseUrl)) {
        document.querySelectorAll('[data-release-url]').forEach((el) => {
          el.setAttribute('href', data.releaseUrl);
        });
      }
      if (isSafeUrl(data.allReleasesUrl)) {
        document.querySelectorAll('[data-all-releases-url]').forEach((el) => {
          el.setAttribute('href', data.allReleasesUrl);
        });
      }
      if (isSafeUrl(data.windowsAsset?.sha256Url)) {
        document.querySelectorAll('[data-sha256-url]').forEach((el) => {
          el.setAttribute('href', data.windowsAsset.sha256Url);
        });
      }

      if (typeof data.windowsAsset?.sha256 === 'string' && data.windowsAsset.sha256.trim()) {
        const shaEl = document.getElementById('release-sha256');
        if (shaEl) shaEl.textContent = data.windowsAsset.sha256.trim();
      }

      if (Array.isArray(data.highlights) && data.highlights.length > 0) {
        const listEl = document.getElementById('release-highlights');
        if (listEl) {
          const frag = document.createDocumentFragment();
          data.highlights.forEach((item) => {
            if (typeof item !== 'string' || !item.trim()) return;
            const li = document.createElement('li');
            li.textContent = item.trim();
            frag.appendChild(li);
          });
          if (frag.childNodes.length > 0) {
            listEl.replaceChildren(frag);
          }
        }
      }
    } catch {
      // Gracefully keep static v0.5.0 fallback content.
    }
  }

  let liveRegion = null;
  function announce(message) {
    if (!liveRegion) {
      liveRegion = document.createElement('div');
      liveRegion.setAttribute('role', 'status');
      liveRegion.setAttribute('aria-live', 'polite');
      liveRegion.className = 'sr-only';
      liveRegion.style.cssText =
        'position:absolute;width:1px;height:1px;padding:0;margin:-1px;overflow:hidden;clip:rect(0,0,0,0);white-space:nowrap;border:0;';
      document.body.appendChild(liveRegion);
    }
    liveRegion.textContent = '';
    setTimeout(() => {
      liveRegion.textContent = message;
    }, 20);
  }

  async function copyText(text) {
    if (navigator.clipboard && window.isSecureContext) {
      try {
        await navigator.clipboard.writeText(text);
        return true;
      } catch {
        // Fallback below
      }
    }
    try {
      const ta = document.createElement('textarea');
      ta.value = text;
      ta.setAttribute('readonly', '');
      ta.style.cssText = 'position:fixed;left:-9999px;top:0;opacity:0;';
      document.body.appendChild(ta);
      ta.select();
      const ok = document.execCommand('copy');
      ta.remove();
      return ok;
    } catch {
      return false;
    }
  }

  function wireCopyButtons() {
    document.querySelectorAll('[data-copy-target]').forEach((btn) => {
      const targetId = btn.getAttribute('data-copy-target');
      if (!targetId) return;
      const originalText = btn.textContent.trim();
      let timer = null;

      btn.addEventListener('click', async () => {
        const target = document.getElementById(targetId);
        if (!target) return;
        const text = (target.textContent || '').trim();
        if (!text) return;

        const ok = await copyText(text);
        if (timer) clearTimeout(timer);
        if (ok) {
          btn.classList.add('is-copied');
          setButtonLabel(btn, 'Copied');
          announce('Copied to clipboard');
        } else {
          setButtonLabel(btn, 'Select & Copy');
          announce('Unable to copy automatically');
        }
        timer = setTimeout(() => {
          btn.classList.remove('is-copied');
          setButtonLabel(btn, originalText);
        }, 1800);
      });
    });
  }

  function wireMobileDrawer() {
    const menuBtn = document.getElementById('mobile-menu-btn');
    const drawer = document.getElementById('mobile-nav-drawer');
    if (!menuBtn || !drawer) return;

    const setOpen = (open, restoreFocus = false) => {
      if (open) {
        drawer.removeAttribute('hidden');
        drawer.classList.add('is-open');
      } else {
        drawer.classList.remove('is-open');
        drawer.setAttribute('hidden', '');
      }
      menuBtn.setAttribute('aria-expanded', String(open));
      menuBtn.classList.toggle('is-open', open);
      if (!open && restoreFocus) menuBtn.focus();
    };

    menuBtn.addEventListener('click', () => {
      const currentlyOpen = menuBtn.getAttribute('aria-expanded') === 'true';
      setOpen(!currentlyOpen);
    });

    drawer.querySelectorAll('a').forEach((link) => {
      link.addEventListener('click', () => setOpen(false));
    });

    document.addEventListener('keydown', (e) => {
      if (e.key === 'Escape' && menuBtn.getAttribute('aria-expanded') === 'true') {
        setOpen(false, true);
      }
    });
  }

  function wireHeroJumps() {
    const prefersReduced =
      window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    document.querySelectorAll('[data-jump-demo]').forEach((el) => {
      el.addEventListener('click', (e) => {
        const fileId = el.getAttribute('data-jump-demo');
        if (!fileId || !(fileId in DEMO_FILES)) return;
        const jumpMode = el.getAttribute('data-jump-mode');
        e.preventDefault();
        selectFile(fileId, jumpMode);
        const section = document.getElementById('interactive-demo');
        if (section) {
          section.scrollIntoView({
            behavior: prefersReduced ? 'auto' : 'smooth',
            block: 'start',
          });
        }
        const tabBtn = document.querySelector(`.demo-file-btn[data-file="${fileId}"]`);
        if (tabBtn) tabBtn.focus({ preventScroll: true });
      });
    });
  }

  function initDemo() {
    const demoWin = document.getElementById('demo-window');
    if (!demoWin) return;

    // File sidebar buttons
    const fileList = document.getElementById('demo-file-list');
    fileList?.addEventListener('click', (e) => {
      const btn = e.target.closest('.demo-file-btn[data-file]');
      if (!btn) return;
      selectFile(btn.dataset.file);
    });

    // Context-aware segmented mode control
    const modeGroup = document.getElementById('demo-mode-group');
    modeGroup?.addEventListener('click', (e) => {
      const btn = e.target.closest('.demo-mode-btn[data-mode]');
      if (!btn) return;
      const nextMode = btn.dataset.mode;
      state.editingWindow = false;
      state.mode = nextMode;
      if (state.tab === 'log') {
        if (nextMode === 'raw') {
          state.logFilters.clear();
        } else if (nextMode === 'filtered' && state.logFilters.size === 0) {
          // Activate ERROR + WARN by default so switching to Filtered immediately highlights issues.
          state.logFilters.add('ERROR');
          state.logFilters.add('WARN');
        }
      }
      renderDemo();
    });

    // Log filter chips
    const filterChips = document.getElementById('demo-filter-chips');
    filterChips?.addEventListener('click', (e) => {
      const chip = e.target.closest('.filter-chip[data-filter-level]');
      if (!chip || state.tab !== 'log') return;
      const level = chip.dataset.filterLevel;
      if (state.logFilters.has(level)) {
        state.logFilters.delete(level);
      } else {
        state.logFilters.add(level);
      }
      state.editingWindow = false;
      state.mode = state.logFilters.size > 0 ? 'filtered' : 'raw';
      renderDemo();
    });

    // Window pager
    document.getElementById('demo-prev-window')?.addEventListener('click', () => {
      jumpToLogWindow(state.windowIdx - 1);
    });
    document.getElementById('demo-next-window')?.addEventListener('click', () => {
      jumpToLogWindow(state.windowIdx + 1);
    });

    // Minimap click & keyboard navigation
    const minimap = document.getElementById('demo-minimap');
    if (minimap) {
      const jumpFromPointer = (clientY) => {
        const rect = minimap.getBoundingClientRect();
        if (rect.height <= 0) return;
        const ratio = Math.max(0, Math.min(1, (clientY - rect.top) / rect.height));
        const target = 1 + Math.round(ratio * (TOTAL_LOG_WINDOWS - 1));
        jumpToLogWindow(target);
      };
      minimap.addEventListener('click', (e) => jumpFromPointer(e.clientY));
      minimap.addEventListener('keydown', (e) => {
        if (e.key === 'ArrowUp' || e.key === 'ArrowLeft') {
          e.preventDefault();
          jumpToLogWindow(state.windowIdx - 10);
        } else if (e.key === 'ArrowDown' || e.key === 'ArrowRight') {
          e.preventDefault();
          jumpToLogWindow(state.windowIdx + 10);
        } else if (e.key === 'Home') {
          e.preventDefault();
          jumpToLogWindow(1);
        } else if (e.key === 'End') {
          e.preventDefault();
          jumpToLogWindow(TOTAL_LOG_WINDOWS);
        }
      });
    }

    // Single Edit window toggle
    const editBtn = document.getElementById('demo-edit-toggle');
    editBtn?.addEventListener('click', () => {
      if (!DEMO_FILES[state.tab].editable) return;
      state.editingWindow = !state.editingWindow;
      renderDemo();
      if (state.editingWindow) {
        const ta = document.getElementById('demo-edit-textarea');
        if (ta) ta.focus();
      }
    });

    // Live overlay editor wiring
    const textarea = document.getElementById('demo-edit-textarea');
    if (textarea) {
      const updateFromTa = () => {
        const val = textarea.value;
        setActiveRawText(val);
        syncEditorOverlay(val);
        syncEditorScroll();
        const cur = computeCursorFromTextarea(textarea);
        updateCursorStatus(cur.line, cur.col);
        renderFilterChips();
        updateSearchCount(state.searchQuery.trim() ? countQueryMatches(val, state.searchQuery) : 0);
      };
      textarea.addEventListener('input', updateFromTa);
      textarea.addEventListener('scroll', syncEditorScroll);
      textarea.addEventListener('click', () => {
        const cur = computeCursorFromTextarea(textarea);
        updateCursorStatus(cur.line, cur.col);
      });
      textarea.addEventListener('keyup', () => {
        const cur = computeCursorFromTextarea(textarea);
        updateCursorStatus(cur.line, cur.col);
      });
      textarea.addEventListener('keydown', (e) => {
        if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
          e.preventDefault();
          setActiveRawText(textarea.value);
          flashSavedBanner();
        }
      });
      document.addEventListener('selectionchange', () => {
        if (document.activeElement === textarea && state.editingWindow) {
          const cur = computeCursorFromTextarea(textarea);
          updateCursorStatus(cur.line, cur.col);
        }
      });
    }

    // Interactive JSON tree collapse/expand
    const contentEl = document.getElementById('demo-content');
    contentEl?.addEventListener('click', (e) => {
      const toggle = e.target.closest('.json-toggle[data-json-path]');
      if (!toggle) return;
      const path = toggle.dataset.jsonPath;
      if (state.jsonCollapsed.has(path)) {
        state.jsonCollapsed.delete(path);
      } else {
        state.jsonCollapsed.add(path);
      }
      renderDemo();
    });

    // Live search input
    const searchInput = document.getElementById('demo-search-input');
    searchInput?.addEventListener('input', () => {
      state.searchQuery = searchInput.value;
      renderDemo({ preserveTextareaFocus: state.editingWindow });
    });
    searchInput?.addEventListener('keydown', (e) => {
      if (e.key === 'Escape' && searchInput.value) {
        e.preventDefault();
        searchInput.value = '';
        state.searchQuery = '';
        renderDemo();
      }
    });

    // Theme toggle
    const themeBtn = document.getElementById('demo-theme-toggle');
    themeBtn?.addEventListener('click', () => {
      const next = demoWin.dataset.theme === 'dark' ? 'light' : 'dark';
      demoWin.dataset.theme = next;
      themeBtn.setAttribute('aria-pressed', String(next === 'light'));
      setButtonLabel(themeBtn, `Theme: ${next === 'dark' ? 'Dark' : 'Light'}`);
    });

    // Keyboard shortcuts scoped cleanly so browser tab navigation isn't hijacked unexpectedly.
    document.addEventListener('keydown', (e) => {
      const mod = e.ctrlKey || e.metaKey;
      if (!mod) return;

      const key = e.key.toLowerCase();
      if (e.shiftKey && key === 'f') {
        if (searchInput) {
          e.preventDefault();
          searchInput.focus();
          searchInput.select();
        }
        return;
      }

      if (key === 's' && state.editingWindow && demoWin.contains(document.activeElement)) {
        e.preventDefault();
        if (textarea) setActiveRawText(textarea.value);
        flashSavedBanner();
        return;
      }

      // Ctrl/Cmd + 1..4 inside #demo-window switches view modes cleanly.
      if (!e.shiftKey && !e.altKey && ['1', '2', '3', '4'].includes(key) && demoWin.contains(document.activeElement)) {
        const file = DEMO_FILES[state.tab];
        e.preventDefault();
        if (key === '1' && file.modes[0]) {
          state.editingWindow = false;
          state.mode = file.modes[0].id;
          if (state.tab === 'log') state.logFilters.clear();
          renderDemo();
        } else if (key === '2' && file.modes[1]) {
          state.editingWindow = false;
          state.mode = file.modes[1].id;
          if (state.tab === 'log' && state.mode === 'filtered' && state.logFilters.size === 0) {
            state.logFilters.add('ERROR');
            state.logFilters.add('WARN');
          }
          renderDemo();
        } else if (key === '3') {
          // Inspect active file's true UTF-8 / binary bytes in Hex view.
          state.editingWindow = false;
          state.mode = 'hex';
          renderDemo();
        } else if (key === '4' && file.editable) {
          state.editingWindow = !state.editingWindow;
          renderDemo();
          if (state.editingWindow && textarea) textarea.focus();
        }
      }
    });

    renderDemo();
  }

  document.addEventListener('DOMContentLoaded', () => {
    wireMobileDrawer();
    wireCopyButtons();
    wireHeroJumps();
    initDemo();
    hydrateRelease();
  });
})();
