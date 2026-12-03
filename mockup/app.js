/* =========================================================
   Rustash UI mockup — app.js
   Vanilla JS, no deps. All data is fake and in-memory.
   Sections: helpers · icons · fake data · state · rendering
   (sidebar, views, modals) · run simulator · events · boot
   ========================================================= */
'use strict';
(function () {

/* ---------- helpers ---------- */
const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => Array.from(r.querySelectorAll(s));
const esc = (s) => String(s == null ? '' : s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const clone = (o) => JSON.parse(JSON.stringify(o));
const fmt = (n) => Math.round(n).toLocaleString('en-US');
const uid = () => 'id' + Math.random().toString(36).slice(2, 9);
const rand = (a, b) => a + Math.random() * (b - a);
const pick = (arr) => arr[Math.floor(Math.random() * arr.length)];
const H = 3600e3, D = 24 * H;
const base = (p) => p.split('/').pop();
const segs = (p) => p.split('/');

function bytes(n) {
  const u = ['B', 'KB', 'MB', 'GB', 'TB'];
  let i = 0;
  while (n >= 1000 && i < u.length - 1) { n /= 1000; i++; }
  return `${n < 10 && i > 0 ? n.toFixed(1) : Math.round(n)} ${u[i]}`;
}
function ago(t) {
  const s = (Date.now() - t) / 1000;
  if (s < 60) return 'just now';
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
  const d = Math.floor(s / 86400);
  return d === 1 ? 'yesterday' : `${d} days ago`;
}
function clock(t) {
  return new Date(t).toLocaleString('en-US', { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', hour12: false });
}
function hm(t) { return new Date(t).toLocaleTimeString('en-US', { hour: '2-digit', minute: '2-digit', hour12: false }); }
function dur(ms) {
  const s = Math.max(0, Math.round(ms / 1000));
  if (s < 60) return `${s}s`;
  return `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, '0')}s`;
}

/* ---------- icons (inline SVG, 24px grid, stroke) ---------- */
const P = {
  home: '<path d="M3 10.5 12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-6h-6v6H4a1 1 0 0 1-1-1z"/>',
  folder: '<path d="M3 6.5A1.5 1.5 0 0 1 4.5 5H9l2 2h8.5A1.5 1.5 0 0 1 21 8.5v9a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5z"/>',
  play: '<path d="M7 4.5v15l12-7.5z"/>',
  flask: '<path d="M9 3h6M10 3v6l-5 9a2 2 0 0 0 1.8 3h10.4a2 2 0 0 0 1.8-3l-5-9V3"/><path d="M7.5 15h9"/>',
  edit: '<path d="M4 20h4L19 9l-4-4L4 16z"/><path d="m13.5 6.5 4 4"/>',
  trash: '<path d="M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3"/>',
  power: '<path d="M12 3v9"/><path d="M6.3 7.3a8 8 0 1 0 11.4 0"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  cloud: '<path d="M7 18a4.5 4.5 0 0 1-.6-9 6 6 0 0 1 11.5 1.5A4 4 0 0 1 17.5 18z"/>',
  drive: '<path d="M12 4 3 19h18z"/><path d="M7.5 12.5h9"/>',
  hdd: '<rect x="3" y="13" width="18" height="7" rx="2"/><path d="M5 13 7.5 5h9L19 13"/><path d="M7 16.5h.01M10 16.5h.01"/>',
  key: '<circle cx="8" cy="15" r="4"/><path d="m11 12 9-9M17 6l3 3M15 8l2 2"/>',
  lock: '<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>',
  unlock: '<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 7.5-2"/>',
  terminal: '<rect x="3" y="4" width="18" height="16" rx="2"/><path d="m7 9 3 3-3 3M13 15h4"/>',
  history: '<path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5M12 7v5l3 2"/>',
  gear: '<circle cx="12" cy="12" r="3"/><path d="M12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M5.3 18.7l2.1-2.1M16.6 7.4l2.1-2.1"/>',
  check: '<path d="m5 12.5 4.5 4.5L19 7.5"/>',
  x: '<path d="M6 6l12 12M18 6 6 18"/>',
  alert: '<path d="M12 3.5 2.5 20h19z"/><path d="M12 10v4.5M12 17.5h.01"/>',
  info: '<circle cx="12" cy="12" r="9"/><path d="M12 11v5.5M12 7.8h.01"/>',
  chevR: '<path d="m9 6 6 6-6 6"/>',
  chevD: '<path d="m6 9 6 6 6-6"/>',
  copy: '<rect x="8" y="8" width="12" height="12" rx="2"/><path d="M16 8V5a1 1 0 0 0-1-1H5a1 1 0 0 0-1 1v10a1 1 0 0 0 1 1h3"/>',
  refresh: '<path d="M20 11a8 8 0 0 0-14.5-4.5L4 8M4 4v4h4M4 13a8 8 0 0 0 14.5 4.5L20 16M20 20v-4h-4"/>',
  search: '<circle cx="11" cy="11" r="6.5"/><path d="m20 20-4.2-4.2"/>',
  ext: '<path d="M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"/>',
  sun: '<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/>',
  moon: '<path d="M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z"/>',
  monitor: '<rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/>',
  shield: '<path d="M12 3 4.5 6v6c0 4.5 3.2 7.8 7.5 9 4.3-1.2 7.5-4.5 7.5-9V6z"/><path d="m9 12 2 2 4-4"/>',
  file: '<path d="M14 3H6.5A1.5 1.5 0 0 0 5 4.5v15A1.5 1.5 0 0 0 6.5 21h11a1.5 1.5 0 0 0 1.5-1.5V8z"/><path d="M14 3v5h5"/>',
  dots: '<circle cx="5" cy="12" r="1.4"/><circle cx="12" cy="12" r="1.4"/><circle cx="19" cy="12" r="1.4"/>',
  upload: '<path d="M12 16V4M7 9l5-5 5 5M4 16v3a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-3"/>',
  download: '<path d="M12 4v12M7 11l5 5 5-5M4 16v3a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-3"/>',
  bell: '<path d="M6 16v-5a6 6 0 0 1 12 0v5l1.5 2h-15z"/><path d="M10 20.5a2 2 0 0 0 4 0"/>',
  stop: '<rect x="6" y="6" width="12" height="12" rx="2"/>',
  arrowR: '<path d="M5 12h14M13 6l6 6-6 6"/>',
  activity: '<path d="M3 12h4l3-8 4 16 3-8h4"/>',
  logo: '<path d="M4 8.5 12 4l8 4.5v7L12 20l-8-4.5z"/><path d="m4 8.5 8 4.5 8-4.5M12 13v7"/>',
  eye: '<path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z"/><circle cx="12" cy="12" r="3"/>',
  calendar: '<rect x="3.5" y="5" width="17" height="15" rx="2"/><path d="M3.5 10h17M8 3v4M16 3v4"/>',
  sync: '<path d="M4 8h13l-3-3M20 16H7l3 3"/>',
  filter: '<path d="M4 5h16l-6 8v6l-4-2v-4z"/>',
  dup: '<rect x="8" y="8" width="12" height="12" rx="2"/><path d="M4 16V5a1 1 0 0 1 1-1h11"/>',
};
const FILLED = new Set(['play', 'dots', 'stop']);
function icon(name, size = 16) {
  const f = FILLED.has(name);
  return `<svg width="${size}" height="${size}" viewBox="0 0 24 24" fill="${f ? 'currentColor' : 'none'}" stroke="currentColor" stroke-width="${f ? 0 : 1.8}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${P[name] || ''}</svg>`;
}

/* ---------- destinations & exclusion presets ---------- */
const DEST_KEYS = ['local', 'icloud', 'gdrive', 'onedrive'];
const DEST = {
  local:    { label: 'Local / external folder', short: 'Local', icon: 'hdd', c: 'var(--c-local)', desc: 'Another disk, external drive or network share' },
  icloud:   { label: 'iCloud Drive', short: 'iCloud', icon: 'cloud', c: 'var(--c-icloud)', desc: 'Apple ID with two-factor sign-in', acct: true },
  gdrive:   { label: 'Google Drive', short: 'Google Drive', icon: 'drive', c: 'var(--c-gdrive)', desc: 'Google account via OAuth', acct: true },
  onedrive: { label: 'OneDrive', short: 'OneDrive', icon: 'cloud', c: 'var(--c-onedrive)', desc: 'Microsoft account, personal or work', acct: true },
};
function destIcon(k, opts = {}) {
  const d = DEST[k];
  const cls = ['dest-ic', opts.lg ? 'lg' : '', opts.off ? 'off' : '', opts.bad ? 'bad' : ''].join(' ');
  const tip = opts.tip === false ? '' : ` data-tip="${esc(opts.tip || d.short)}"`;
  return `<span class="${cls}" style="--c:${d.c}"${tip}>${icon(d.icon, opts.lg ? 20 : 15)}</span>`;
}

const PRESETS = [
  { id: 'node_modules', label: 'node_modules', test: (p) => segs(p).includes('node_modules') },
  { id: 'git', label: '.git', test: (p) => segs(p).includes('.git') },
  { id: 'ds_store', label: '.DS_Store', test: (p) => base(p) === '.DS_Store' },
  { id: 'thumbs', label: 'Thumbs.db · desktop.ini', test: (p) => ['Thumbs.db', 'desktop.ini'].includes(base(p)) },
  { id: 'tmp', label: '*.tmp · *.swp · ~$*', test: (p) => /\.(tmp|temp|swp)$/i.test(p) || base(p).startsWith('~$') },
  { id: 'caches', label: 'Caches (.cache, __pycache__)', test: (p) => segs(p).some((s) => ['.cache', '__pycache__', 'Caches', '.pytest_cache', '.gradle'].includes(s)) },
  { id: 'build', label: 'Build output (target/, dist/)', test: (p) => segs(p).some((s) => ['target', 'dist', 'build', '.next'].includes(s)) },
  { id: 'venv', label: 'Virtualenvs (.venv)', test: (p) => segs(p).some((s) => ['.venv', 'venv'].includes(s)) },
];
const UNIT = { MB: 1e6, GB: 1e9 };

/* Fake file sample used by the exclusion preview (path, size in bytes). */
const SAMPLE = [
  ['Finance/2026 Taxes.pdf', 2.1e6], ['Finance/budget.xlsx', 88e3], ['Finance/receipts/r-0193.png', 410e3],
  ['Notes/ideas.md', 4e3], ['Notes/meeting-notes.txt', 9e3], ['Notes/.obsidian/workspace.json', 12e3],
  ['Clients/Acme/contract.docx', 240e3], ['Clients/Acme/~$contract.docx', 1e3],
  ['Clients/Globex/app/src/main.ts', 6e3], ['Clients/Globex/app/node_modules/react/index.js', 2e3],
  ['Projects/rustash/src/main.rs', 14e3], ['Projects/rustash/Cargo.toml', 1e3],
  ['Projects/rustash/target/debug/rustash', 48e6], ['Projects/rustash/.git/HEAD', 100],
  ['Projects/website/dist/bundle.js', 900e3], ['Projects/website/node_modules/vite/package.json', 3e3],
  ['Projects/ml/.venv/lib/site.py', 20e3], ['Projects/ml/__pycache__/model.cpython-312.pyc', 30e3], ['Projects/ml/train.py', 8e3],
  ['Archive/Old Scans/scan_001.tiff', 82e6], ['Archive/2019/trip.mov', 3.4e9], ['Archive/2019/report.bak', 500e3],
  ['.DS_Store', 6e3], ['Thumbs.db', 20e3], ['.cache/thumbnails/a1.png', 30e3], ['.config/app.toml', 1e3],
  ['install.tmp', 50e3], ['debug.log', 2.2e6], ['Photos/IMG_2041.HEIC', 3.1e6], ['Photos/IMG_2042.HEIC', 2.9e6],
  ['Photos/export/panorama.psd', 1.6e9],
];
/* Fake folder tree for the subfolder picker. */
const TREE = [
  { n: 'Archive', c: [{ n: '2019' }, { n: 'Old Scans' }] },
  { n: 'Clients', c: [{ n: 'Acme' }, { n: 'Globex', c: [{ n: 'app', c: [{ n: 'node_modules' }, { n: 'src' }] }] }] },
  { n: 'Finance', c: [{ n: 'receipts' }] },
  { n: 'Notes', c: [{ n: '.obsidian' }] },
  { n: 'Photos', c: [{ n: 'export' }] },
  { n: 'Projects', c: [
    { n: 'ml', c: [{ n: '.venv' }, { n: '__pycache__' }] },
    { n: 'rustash', c: [{ n: '.git' }, { n: 'src' }, { n: 'target' }] },
    { n: 'website', c: [{ n: 'dist' }, { n: 'node_modules' }] },
  ] },
  { n: '.cache', c: [{ n: 'thumbnails' }] },
  { n: '.config' },
];

function globRe(g) {
  let s = '';
  for (let i = 0; i < g.length; i++) {
    const ch = g[i];
    if (ch === '*') {
      if (g[i + 1] === '*') {
        i++;
        if (g[i + 1] === '/') { i++; s += '(?:.*/)?'; } else s += '.*';
      } else s += '[^/]*';
    } else if (ch === '?') s += '[^/]';
    else s += ch.replace(/[.+^${}()|[\]\\]/g, '\\$&');
  }
  return new RegExp('^' + s + '$', 'i');
}

/* Returns null (included) or { t: kind, d: detail } explaining the exclusion. */
function reasonFor(path, size, ex) {
  for (const u of ex.unchecked) if (path === u || path.startsWith(u + '/')) return { t: 'Unchecked folder', d: u + '/' };
  for (const id of ex.presets) {
    const pr = PRESETS.find((p) => p.id === id);
    if (pr && pr.test(path)) return { t: 'Preset', d: pr.label };
  }
  const b = base(path);
  const ext = b.includes('.') && !b.startsWith('.') ? b.split('.').pop().toLowerCase() : '';
  if (ext && ex.exts.includes(ext)) return { t: 'File type', d: '.' + ext };
  for (const r of ex.rules) {
    if (r.kind === 'path') {
      const pp = r.v.replace(/^\/+|\/+$/g, '');
      if (path === pp || path.startsWith(pp + '/')) return { t: 'Path', d: r.v };
    } else {
      try {
        const re = globRe(r.v);
        if (re.test(path) || (!r.v.includes('/') && re.test(b))) return { t: 'Pattern', d: r.v };
      } catch (e) { /* ignore bad glob */ }
    }
  }
  if (ex.skipHidden && segs(path).some((s) => s.startsWith('.'))) return { t: 'Hidden', d: 'skip hidden files' };
  if (ex.maxSize.on && size > ex.maxSize.val * UNIT[ex.maxSize.unit]) return { t: 'Too large', d: `> ${ex.maxSize.val} ${ex.maxSize.unit}` };
  return null;
}

/* ---------- fake data ---------- */
function exclDefaults(o) {
  return Object.assign({
    presets: [], exts: [], rules: [], unchecked: [], skipHidden: false,
    maxSize: { on: false, val: 2, unit: 'GB' }, symlinks: false, ignoreFiles: true, caseInsensitive: true,
  }, o || {});
}
function dests(o) {
  const d = {
    local: { on: false, folders: [] },
    icloud: { on: false, folder: 'Rustash/' },
    gdrive: { on: false, folder: 'Rustash/' },
    onedrive: { on: false, folder: 'Rustash/', kind: 'personal' },
  };
  for (const k in o) Object.assign(d[k], o[k], { on: true });
  return d;
}
/* Paths are stored Linux-style in this mockup and shown Windows-style by PP() when the Windows frame is active. */
function newSource() {
  return {
    id: uid(), name: '', path: '', files: 0, bytes: 0,
    enabled: true, // = "Include in Run all" (one concept)
    dests: dests({}),
    excl: exclDefaults({ presets: ['git', 'ds_store', 'thumbs', 'tmp', 'caches'] }),
    override: { on: false, deleted: 'trash', checksum: true },
    last: null, pendingDeletes: 0,
  };
}
function seedSources(now) {
  const mk = (o) => Object.assign(newSource(), o);
  return [
    mk({
      id: 's1', name: 'Documents', path: '~/Documents', files: 48213, bytes: 18.4e9,
      dests: dests({ local: { folders: ['/mnt/archive/Rustash/Documents'] }, gdrive: { folder: 'Backups/Documents' } }),
      excl: exclDefaults({ presets: ['git', 'ds_store', 'thumbs', 'tmp'], exts: ['log'], rules: [{ kind: 'path', v: 'Archive/Old Scans' }, { kind: 'glob', v: '**/*.bak' }] }),
      last: { at: now - 6.2 * H, status: 'ok', dur: '4m 12s', changed: 312 }, pendingDeletes: 18,
    }),
    mk({
      id: 's2', name: 'Projects', path: '~/dev', files: 211904, bytes: 42.7e9,
      dests: dests({ local: { folders: ['/mnt/archive/Rustash/dev', '/mnt/nas/backup/dev'] }, onedrive: { folder: 'Rustash/dev' } }),
      excl: exclDefaults({ presets: ['node_modules', 'git', 'caches', 'build', 'venv', 'ds_store'], exts: ['o', 'pyc'], rules: [{ kind: 'glob', v: '**/*.log' }], maxSize: { on: true, val: 2, unit: 'GB' } }),
      last: { at: now - 2.4 * H, status: 'warn', dur: '9m 03s', changed: 1877, msg: '3 files skipped: permission denied (see log)' }, pendingDeletes: 1240,
    }),
    mk({
      id: 's3', name: 'Photos', path: '~/Pictures', files: 31877, bytes: 212e9,
      dests: dests({ local: { folders: ['/mnt/archive/Rustash/Photos'] }, icloud: { folder: 'Rustash/Photos' }, gdrive: { folder: 'Backups/Photos' }, onedrive: { folder: 'Rustash/Photos' } }),
      excl: exclDefaults({ presets: ['ds_store', 'thumbs'], exts: ['aae'] }),
      last: { at: now - 3 * D - 4 * H, status: 'err', dur: '31m 40s', changed: 220, msg: 'OneDrive: sign-in expired, destination skipped' }, pendingDeletes: 3,
    }),
    mk({
      id: 's4', name: 'Game Saves', path: '~/Games/Saves', enabled: false, files: 1204, bytes: 3.1e9,
      dests: dests({ local: { folders: ['/run/media/athy/T7/Saves'] } }),
      last: { at: now - 9 * D, status: 'ok', dur: '0m 48s', changed: 14 },
    }),
  ];
}
function genHistory(sources, now) {
  const out = [];
  const trig = ['Manual', 'CLI', 'Manual', 'CLI', 'CLI'];
  let t = now - 2.4 * H;
  for (let i = 0; i < 24; i++) {
    const s = sources[i % 3 === 2 ? 2 : i % 2];
    let status = 'ok', msg = '';
    if (i === 0) { status = 'warn'; msg = '3 files skipped: permission denied'; }
    else if (s.id === 's3' && i < 8) { status = 'err'; msg = 'OneDrive: sign-in expired'; }
    else if (i % 9 === 4) { status = 'warn'; msg = '1 file changed during copy, retried'; }
    else if (i === 13) { status = 'err'; msg = 'Destination /mnt/nas/backup not mounted'; }
    out.push({
      id: uid(), at: t, src: s.id, srcName: s.name, trigger: trig[i % trig.length],
      dry: i === 6 || i === 15, status, msg,
      add: Math.round(rand(3, 400)), upd: Math.round(rand(0, 160)), del: Math.round(rand(0, 40)),
      bytes: rand(5e6, 3e9), dur: Math.round(rand(40, 900)) * 1000,
      dests: DEST_KEYS.filter((k) => s.dests[k].on),
    });
    t -= rand(5, 16) * H;
  }
  return out;
}
function seed() {
  const now = Date.now();
  const sources = seedSources(now);
  return {
    sources,
    accounts: {
      icloud: { status: 'connected', user: 'athy@example.com', used: 61e9, total: 200e9 },
      gdrive: { status: 'connected', user: 'athy.backup@example.com', used: 1.32e12, total: 2e12 },
      onedrive: { status: 'expired', user: 'athy@example.org', used: 402e9, total: 1e12 },
    },
    vault: { locked: false, masterSet: true, keychain: true, autoLock: '15' },
    settings: {
      theme: 'system',
      providers: { icloud: true, gdrive: true, onedrive: true },
      threshold: 500, deleted: 'trash', trashDays: 30,
      checksum: true, algo: 'blake3', concurrency: 4, bandwidth: 0, preserve: true,
      notifyFail: true, notifySuccess: false, notifyNative: true, updates: true,
    },
    history: genHistory(sources, now),
  };
}

let S = seed();
const ui = {
  view: 'dashboard', menu: null, notesOpen: false, platform: 'win', onbStep: 0,
  draft: null, draftNew: false, etab: 'general', pvFilter: 'all', ruleKind: 'path',
  treeOpen: new Set(['Projects', 'Clients', 'Archive']),
  hist: { q: '', status: 'all', src: 'all', open: new Set() },
  auto: { shell: 'pwsh', target: 'all', dry: false, quiet: false, output: 'human', noProgress: false, verbose: false, force: false, tty: true },
};
let RUN = null;
let MODAL = null;

const getSource = (id) => S.sources.find((s) => s.id === id);
const CLOUD = ['icloud', 'gdrive', 'onedrive'];
/* Provider switches (Settings → Cloud providers). A disabled provider is hidden everywhere; local is always on. */
const provOn = (k) => k === 'local' || !!S.settings.providers[k];
const visibleKeys = () => DEST_KEYS.filter(provOn);
const acctOk = (k) => k === 'local' || S.accounts[k].status === 'connected';
const activeKeys = (s) => DEST_KEYS.filter((k) => s.dests[k].on && provOn(k));
const destCount = (s) => activeKeys(s).length;
const needsVault = (s) => activeKeys(s).some((k) => k !== 'local');
const disabledUsed = (s) => CLOUD.filter((k) => s.dests[k].on && !provOn(k));
const included = () => S.sources.filter((s) => s.enabled && destCount(s));
const SIGNIN_LABEL = { icloud: 'Sign in with Apple ID', gdrive: 'Sign in with Google', onedrive: 'Sign in with Microsoft' };
const expiredLabel = (k) => (k === 'icloud' ? 'Re-verify needed' : 'Sign-in expired');
const fixLabel = (k) => (k === 'icloud' ? 'Re-verify' : 'Reconnect');
function acctProblem(k) {
  const a = S.accounts[k];
  if (a.status === 'connected') return '';
  if (k === 'icloud') return a.status === 'expired' ? 'iCloud needs you to re-verify (two-factor code)' : "iCloud Drive isn't signed in";
  return a.status === 'expired' ? `${DEST[k].label} sign-in expired` : `${DEST[k].label} isn't signed in`;
}
function PP(p) {
  if (!p || ui.platform !== 'win') return p;
  return p.replace(/^~/, 'C:/Users/Athy').replace(/^\/mnt\/archive/, 'E:').replace(/^\/mnt\/nas/, '//nas')
    .replace(/^\/run\/media\/athy\/T7/, 'F:').replace(/\//g, '\\');
}

function health(s) {
  if (!destCount(s)) return { cls: 'warn', label: 'No active destinations' };
  const bad = activeKeys(s).filter((k) => !acctOk(k));
  if (s.last && s.last.status === 'err') return { cls: 'err', label: 'Failed' };
  if (bad.length) return { cls: 'err', label: 'Needs sign-in' };
  if (!s.last) return { cls: 'accent', label: 'Never run' };
  if (s.last.status === 'warn') return { cls: 'warn', label: 'Warnings' };
  return { cls: 'ok', label: 'Healthy' };
}
const STATUS = { ok: ['ok', 'Success'], warn: ['warn', 'Warnings'], err: ['err', 'Failed'], cancelled: ['', 'Cancelled'], blocked: ['warn', 'Blocked'] };
const pill = (cls, label) => `<span class="pill ${cls}">${esc(label)}</span>`;
const statusPill = (st) => pill(STATUS[st][0], STATUS[st][1]);

/* ---------- toasts ---------- */
function toast(msg, kind = 'ok') {
  const ic = { ok: 'check', err: 'x', warn: 'alert', info: 'info' }[kind];
  const el = document.createElement('div');
  el.className = `toast ${kind}`;
  el.innerHTML = `${icon(ic, 16)}<span>${esc(msg)}</span>`;
  const box = $('#toasts');
  while (box.children.length >= 3) box.firstElementChild.remove();
  box.appendChild(el);
  setTimeout(() => { el.classList.add('out'); setTimeout(() => el.remove(), 250); }, 3200);
}
function copyText(text, label) {
  const done = () => toast(label || 'Copied to clipboard');
  const fallback = () => {
    const ta = document.createElement('textarea');
    ta.value = text; ta.style.position = 'fixed'; ta.style.opacity = '0';
    document.body.appendChild(ta); ta.select();
    try { document.execCommand('copy'); done(); } catch (e) { toast('Copy failed — select the text manually', 'warn'); }
    ta.remove();
  };
  if (navigator.clipboard && window.isSecureContext) navigator.clipboard.writeText(text).then(done, fallback);
  else fallback();
}

/* ---------- modal infrastructure ---------- */
/* openModal({ title, size, body: () => html, foot: () => html, onClose }) */
function openModal(m) {
  MODAL = Object.assign({ size: '', state: {} }, m);
  MODAL.returnFocus = document.activeElement;
  renderModal(true);
}
function renderModal(first) {
  const root = $('#modal-root');
  if (!MODAL) { root.innerHTML = ''; return; }
  const active = document.activeElement && document.activeElement.id;
  root.innerHTML = `
    <div class="modal-backdrop" data-action="modal-backdrop">
      <div class="modal ${MODAL.size}" role="dialog" aria-modal="true" aria-labelledby="modal-title">
        <div class="modal-head">
          ${MODAL.icon || ''}<h2 id="modal-title">${MODAL.title}</h2>
          <button class="btn ghost sm icon" data-action="close-modal" aria-label="Close">${icon('x', 16)}</button>
        </div>
        <div class="modal-body">${MODAL.body()}</div>
        ${MODAL.foot ? `<div class="modal-foot">${MODAL.foot()}</div>` : ''}
      </div>
    </div>`;
  const el = active && document.getElementById(active);
  if (el) el.focus();
  else if (first) {
    const f = $('.modal [autofocus]') || $('.modal-body input, .modal-body select, .modal-body button, .modal-foot .btn.primary') || $('.modal .btn');
    if (f) f.focus();
  }
}
function closeModal() {
  if (!MODAL) return;
  const m = MODAL; MODAL = null;
  renderModal();
  if (m.onClose) m.onClose();
  if (m.returnFocus && document.contains(m.returnFocus)) m.returnFocus.focus();
}
function confirmModal({ title, text, ok = 'Confirm', danger = false, onOk }) {
  openModal({
    title, icon: danger ? `<span style="color:var(--err)">${icon('alert', 18)}</span>` : '',
    body: () => `<p style="margin:0">${text}</p>`,
    foot: () => `<button class="btn" data-action="close-modal">Cancel</button>
      <button class="btn ${danger ? 'danger solid' : 'primary'}" data-action="modal-ok">${esc(ok)}</button>`,
    ok: () => { closeModal(); onOk(); },
  });
}

/* ---------- theme & platform ---------- */
const mq = window.matchMedia ? window.matchMedia('(prefers-color-scheme: dark)') : null;
function applyTheme() {
  const t = S.settings.theme === 'system' ? (mq && mq.matches ? 'dark' : 'light') : S.settings.theme;
  document.documentElement.dataset.theme = t;
}
if (mq && mq.addEventListener) mq.addEventListener('change', applyTheme);
function applyPlatform() { document.documentElement.dataset.platform = ui.platform; }
const KEYCHAIN = () => ({ win: 'Windows Credential Manager', linux: 'Secret Service (GNOME Keyring / KWallet)' }[ui.platform]);
const KEYCHAIN_SHORT = () => (ui.platform === 'win' ? 'Credential Manager' : 'Secret Service');
const CONFIG_PATH = () => ({ win: '%APPDATA%\\Rustash\\config.toml', linux: '~/.config/rustash/config.toml' }[ui.platform]);

/* ---------- sidebar ---------- */
function renderSidebar() {
  const item = (v, label, ic, badge) => `
    <button class="nav-item" data-action="go" data-view="${v}" ${ui.view === v || (v === 'dashboard' && ui.view === 'editor') ? 'aria-current="page"' : ''}>
      ${icon(ic, 17)}<span>${label}</span>${badge || ''}
    </button>`;
  const running = RUN && !RUN.done ? `<span class="badge" data-tip="Run in progress">${RUN.srcs.filter((s) => s.status === 'running').length}</span>` : '';
  const v = S.vault;
  const acctAlert = CLOUD.some((k) => provOn(k) && S.accounts[k].status === 'expired');
  $('#sidebar').innerHTML = `
    <div class="brand">
      <div class="brand-mark">${icon('logo', 18)}</div>
      <div><div class="brand-name">Rustash</div><div class="brand-sub">One-way mirror backups</div></div>
    </div>
    ${item('dashboard', 'Dashboard', 'home')}
    ${item('activity', 'Activity', 'activity', running)}
    ${item('history', 'History', 'history')}
    <div class="nav-label">Configure</div>
    ${item('accounts', 'Accounts', 'key', acctAlert ? '<span class="badge" style="background:var(--err);color:#fff" data-tip="A cloud sign-in needs attention">!</span>' : '')}
    ${item('automation', 'Automation', 'terminal')}
    ${item('settings', 'Settings', 'gear')}
    <div class="nav-spacer"></div>
    <button class="vault-chip ${v.locked ? 'locked' : 'unlocked'}" data-action="vault-chip"
      data-tip="${v.locked ? 'Credentials are encrypted and locked. Click to unlock.' : 'Credentials unlocked for this session. Click to lock.'}">
      ${icon(v.locked ? 'lock' : 'unlock', 18)}
      <div><div class="t">Vault ${v.locked ? 'locked' : 'unlocked'}</div><div class="s">${v.keychain ? 'Via ' + KEYCHAIN_SHORT() : 'Recovery passphrase'}</div></div>
    </button>
    <div class="sidebar-foot"><span>v0.1.0 · mockup</span><span>${{ win: 'Windows', linux: 'Linux' }[ui.platform]}</span></div>`;
}

/* ---------- view: dashboard ---------- */
const runAllLabel = (dry) => `${dry ? 'Dry run all' : 'Run all'} (${included().length})`;
function runAllButtons() {
  const n = included().length;
  const tip = n ? '' : ' data-tip="Switch on “Run all” for at least one source"';
  return `<span${tip}><button class="btn" data-action="dry-all" ${n ? '' : 'disabled'}>${icon('flask')} ${runAllLabel(true)}</button></span>
    <span${tip}><button class="btn primary" data-action="run-all" ${n ? '' : 'disabled'}>${icon('play', 14)} ${runAllLabel(false)}</button></span>`;
}
function viewDashboard() {
  const src = S.sources;
  if (!src.length) return viewOnboarding();
  const inc = included();
  const totalBytes = src.reduce((a, s) => a + s.bytes, 0);
  const totalFiles = src.reduce((a, s) => a + s.files, 0);
  const lastRun = src.filter((s) => s.last).sort((a, b) => b.last.at - a.last.at)[0];
  const attention = src.filter((s) => ['err', 'warn'].includes(health(s).cls));
  const expired = CLOUD.filter((k) => provOn(k) && S.accounts[k].status === 'expired' && src.some((s) => s.dests[k].on));

  const banners = [];
  if (S.vault.locked) banners.push(`<div class="banner warn">${icon('lock', 18)}<div class="grow"><b>Vault is locked</b>Cloud destinations are skipped until you unlock the credential vault.</div><button class="btn sm" data-action="unlock">Unlock</button></div>`);
  for (const k of expired) {
    const users = src.filter((s) => s.dests[k].on).map((s) => s.name);
    banners.push(`<div class="banner err">${icon('alert', 18)}<div class="grow"><b>${esc(acctProblem(k))}</b>${esc(users.join(', '))} can't mirror to ${DEST[k].label} until you ${k === 'icloud' ? 're-verify' : 'reconnect'}.</div><button class="btn sm" data-action="connect" data-k="${k}">${fixLabel(k)}</button></div>`);
  }

  return `<div class="page">
    <div class="page-head">
      <div><h1>Dashboard</h1><p>${src.length} sources · ${inc.length} in “Run all” · one-way mirror
        <button class="help" data-tip="One-way mirror: each destination becomes an exact copy of the source folder. Changes flow source → destination only. Files deleted from the source are moved to a trash folder on the destination." aria-label="What is a one-way mirror?">?</button></p></div>
      <div class="actions">
        <button class="btn" data-action="add-source">${icon('plus')} Add source</button>
        ${runAllButtons()}
      </div>
    </div>
    ${banners.length ? `<div class="stack-sm" style="margin-bottom:18px">${banners.join('')}</div>` : ''}
    <div class="grid-4">
      <div class="card stat"><div class="k">${icon('shield', 14)} Protected</div><div class="v">${bytes(totalBytes)}</div><div class="d">${fmt(totalFiles)} files</div></div>
      <div class="card stat"><div class="k">${icon('history', 14)} Last run</div><div class="v">${lastRun ? ago(lastRun.last.at) : '—'}</div><div class="d">${lastRun ? esc(lastRun.name) + ' · ' + STATUS[lastRun.last.status][1].toLowerCase() : 'No runs yet'}</div></div>
      <div class="card stat"><div class="k">${icon('play', 12)} Run all</div><div class="v">${inc.length} of ${src.length}</div><div class="d ellipsis">${inc.length ? esc(inc.map((s) => s.name).join(', ')) : 'No sources included'}</div></div>
      <div class="card stat"><div class="k">${icon('activity', 14)} Health</div><div class="v" style="color:${attention.length ? 'var(--warn)' : 'var(--ok)'}">${attention.length ? attention.length + ' need attention' : 'All good'}</div><div class="d">${attention.length ? esc(attention.map((s) => s.name).join(', ')) : 'Every source is healthy'}</div></div>
    </div>

    <div class="section-title"><h2>Sources</h2><span class="muted">Switch on the sources that “Run all” should include</span></div>
    <div class="source-list">${src.map(sourceRow).join('')}</div>
    <p class="muted small" style="margin-top:14px">Tip: <b>Dry run</b> shows exactly what would be copied, updated and deleted without touching anything.</p>
  </div>`;
}

function sourceRow(s) {
  const h = health(s);
  const keys = visibleKeys();
  const dIcons = keys.map((k) => {
    const on = s.dests[k].on;
    const tipExtra = k === 'local' && on ? ` (${s.dests.local.folders.length} folder${s.dests.local.folders.length === 1 ? '' : 's'})` : '';
    const bad = on && !acctOk(k);
    return destIcon(k, { off: !on, bad, tip: `${DEST[k].short}${tipExtra}${!on ? ': off' : bad ? `: ${k === 'icloud' ? 're-verify needed' : 'needs sign-in'}` : ''}` });
  }).join('');
  const notes = [];
  if (s.pendingDeletes > S.settings.threshold) notes.push(`<div class="warnline warn">${icon('alert', 14)} ${fmt(s.pendingDeletes)} deletions pending, over your limit of ${fmt(S.settings.threshold)}. The next run will ask you once.</div>`);
  else if (s.last && s.last.msg && !disabledUsed(s).some((k) => s.last.msg.includes(DEST[k].label))) notes.push(`<div class="warnline ${s.last.status === 'warn' ? 'warn' : ''}">${icon(s.last.status === 'warn' ? 'info' : 'alert', 14)} ${esc(s.last.msg)}</div>`);
  for (const k of disabledUsed(s)) notes.push(`<div class="warnline note">${icon('info', 14)} ${DEST[k].label} disabled in settings: skipped</div>`);
  if (!destCount(s)) notes.push(`<div class="warnline warn">${icon('alert', 14)} No active destinations. Edit the source to add one.</div>`);
  const running = RUN && !RUN.done && RUN.srcs.some((r) => r.id === s.id && r.status === 'running');
  const n = destCount(s);
  return `<div class="card source ${s.enabled ? '' : 'excluded'}">
    <div class="ficon">${icon('folder', 20)}</div>
    <div style="min-width:0">
      <div class="name">${esc(s.name)} ${running ? pill('accent running', 'Running') : pill(h.cls, h.label)}</div>
      <div class="path ellipsis" title="${esc(PP(s.path))}">${esc(PP(s.path))} · ${bytes(s.bytes)}</div>
    </div>
    <div class="meta">
      <div>Last run: ${s.last ? `${ago(s.last.at)} <span class="muted">· ${s.last.dur}</span>` : '<span class="muted">never</span>'}</div>
      <div class="muted">${n} destination${n === 1 ? '' : 's'} · ${fmt(s.files)} files</div>
    </div>
    <div class="dest-icons">${dIcons}</div>
    <label class="incl" data-tip="${s.enabled ? 'Included in Run all' : 'Not included in Run all (can still run on its own)'}">
      <span class="switch"><input type="checkbox" id="inc-${s.id}" data-change="include" data-id="${s.id}" ${s.enabled ? 'checked' : ''} aria-label="Include ${esc(s.name)} in Run all"><span></span></span>
      <span>Run all</span>
    </label>
    <div class="acts">
      <button class="btn sm" data-action="run" data-id="${s.id}" ${n ? '' : 'disabled'}>${icon('play', 12)} Run</button>
      <button class="btn sm ghost icon" data-action="dry" data-id="${s.id}" ${n ? '' : 'disabled'} data-tip="Dry run: preview changes" aria-label="Dry run ${esc(s.name)}">${icon('flask', 15)}</button>
      <button class="btn sm ghost icon" data-action="edit" data-id="${s.id}" data-tip="Edit source" aria-label="Edit ${esc(s.name)}">${icon('edit', 15)}</button>
      <div class="menu-wrap">
        <button class="btn sm ghost icon" data-action="menu" data-id="${s.id}" aria-haspopup="menu" aria-expanded="${ui.menu === s.id}" aria-label="More actions">${icon('dots', 15)}</button>
        ${ui.menu === s.id ? `<div class="menu" role="menu">
          <button role="menuitem" data-action="duplicate" data-id="${s.id}">${icon('dup', 15)} Duplicate</button>
          <button role="menuitem" data-action="src-history" data-id="${s.id}">${icon('history', 15)} View history</button>
          <button role="menuitem" data-action="copy-cli" data-id="${s.id}">${icon('terminal', 15)} Copy CLI command</button>
          <button role="menuitem" data-action="reveal" data-id="${s.id}">${icon('ext', 15)} Reveal source folder</button>
          <hr>
          <button role="menuitem" class="danger" data-action="delete-source" data-id="${s.id}">${icon('trash', 15)} Delete source…</button>
        </div>` : ''}
      </div>
    </div>
    ${notes.join('')}
  </div>`;
}

/* First run: welcome → choose cloud providers (same switches as Settings) → add first source. */
function providerRows(compact) {
  const local = `<div class="acct"><span class="dest-ic lg" style="--c:var(--c-local)">${icon('hdd', 20)}</span>
    <div><div class="t">Local folders &amp; drives</div><div class="d">Another disk, USB drive or network share. Always available.</div></div>
    <label class="switch" data-tip="Always on"><input type="checkbox" checked disabled aria-label="Local folders always available"><span></span></label></div>`;
  return local + CLOUD.map((k) => {
    const on = provOn(k), a = S.accounts[k];
    const signin = !on ? '' : a.status === 'connected'
      ? `<span class="small muted">${icon('check', 12)} ${esc(a.user)}</span>`
      : `<button class="btn sm ${compact ? 'primary' : ''}" data-action="connect" data-k="${k}">${a.status === 'expired' ? fixLabel(k) : SIGNIN_LABEL[k]}</button>`;
    return `<div class="acct">${destIcon(k, { lg: true, tip: false, off: !on })}
      <div><div class="t">${DEST[k].label}</div><div class="d">${on ? DEST[k].desc : 'Hidden everywhere in the app'}</div></div>
      <div class="row">${signin}<label class="switch"><input type="checkbox" id="prov-${k}" data-change="provider" data-k="${k}" ${on ? 'checked' : ''} aria-label="Use ${DEST[k].label}"><span></span></label></div></div>`;
  }).join('');
}
function viewOnboarding() {
  const st = ui.onbStep;
  const dots = `<div class="steps" style="max-width:220px;margin:0 auto 26px">${[0, 1, 2].map((i) => `<span class="${i <= st ? 'on' : ''}"></span>`).join('')}</div>`;
  let body;
  if (st === 0) body = `<div class="empty" style="padding-top:8px">
      <div class="ill">${icon('logo', 40)}</div>
      <h2>Welcome to Rustash</h2>
      <p>Rustash keeps exact copies of your folders on another drive or in the cloud. Changes flow one way only: from your folder to the backup.</p>
      <div class="mirror-diagram" style="justify-content:center;margin-top:18px">
        <span class="box">${icon('folder', 15)} Documents</span>
        <span class="arrow">${icon('arrowR', 16)} mirror</span>
        <span class="box">${icon('hdd', 15)} Backup drive</span>
        <span class="box">${icon('cloud', 15)} Cloud</span>
      </div>
      <div class="row" style="justify-content:center;margin-top:28px">
        <button class="btn primary" data-action="onb-next" id="onb-next">Get started ${icon('arrowR', 14)}</button>
        <button class="btn ghost" data-action="import-config">${icon('upload')} Import a config…</button>
      </div></div>`;
  else if (st === 1) body = `<div class="onb">
      <h2 style="font-size:19px;text-align:center">Where should backups go?</h2>
      <p class="muted" style="text-align:center;margin:6px 0 20px">Turn on the cloud services you use. The rest stay hidden. You can change this later in Settings.</p>
      <div class="card">${providerRows(true)}</div>
      <div class="row" style="justify-content:space-between;margin-top:20px">
        <button class="btn ghost" data-action="onb-back">Back</button>
        <button class="btn primary" data-action="onb-next" id="onb-next">Continue ${icon('arrowR', 14)}</button>
      </div></div>`;
  else body = `<div class="empty" style="padding-top:8px">
      <div class="ill">${icon('folder', 38)}</div>
      <h2>Add your first folder</h2>
      <p>Pick a folder, choose where it should be mirrored, done. Common junk like caches and temp files is skipped automatically.</p>
      <div class="row" style="justify-content:center;margin-top:24px">
        <button class="btn ghost" data-action="onb-back">Back</button>
        <button class="btn primary" data-action="onb-add" id="onb-add">${icon('folder')} Choose a folder…</button>
      </div></div>`;
  return `<div class="page" style="padding-top:44px">${dots}${body}</div>`;
}

/* ---------- view: source editor ---------- */
function validate(d) {
  const errors = [], warnings = [];
  if (!d.name.trim()) errors.push('Give this source a name');
  if (!d.path.trim()) errors.push('Choose a source folder');
  if (!destCount(d)) errors.push('Select at least one destination');
  if (d.dests.local.on && !d.dests.local.folders.length) errors.push('Add at least one local destination folder');
  for (const k of CLOUD) if (d.dests[k].on && provOn(k) && !acctOk(k)) warnings.push(`${acctProblem(k)}. Sign in before the first run`);
  return { errors, warnings };
}
const exclCount = (ex) => ex.presets.length + ex.exts.length + ex.rules.length + ex.unchecked.length + (ex.skipHidden ? 1 : 0) + (ex.maxSize.on ? 1 : 0);

function viewEditor() {
  const d = ui.draft;
  const v = validate(d);
  const tabs = [
    ['general', 'General', ''],
    ['dests', 'Destinations', `<span class="badge ${destCount(d) ? '' : 'err'}" id="tb-dests">${destCount(d)}</span>`],
    ['excl', 'Exclusions', `<span class="badge">${exclCount(d.excl)}</span>`],
  ];
  const body = { general: edGeneral, dests: edDests, excl: edExcl }[ui.etab](d);
  return `<div class="page">
    <div class="crumbs"><button data-action="cancel-edit">Dashboard</button>${icon('chevR', 12)}<span>${ui.draftNew ? 'New source' : esc(getSource(d.id) ? getSource(d.id).name : d.name)}</span></div>
    <div class="page-head">
      <div><h1>${ui.draftNew ? 'New source' : 'Edit source'}</h1><p>A source folder and where it should be mirrored to.</p></div>
      ${ui.draftNew ? '' : `<div class="actions"><button class="btn" data-action="dry" data-id="${d.id}">${icon('flask')} Dry run</button></div>`}
    </div>
    <div class="tabs" role="tablist">
      ${tabs.map(([k, l, b]) => `<button class="tab" role="tab" id="tab-${k}" aria-selected="${ui.etab === k}" data-action="etab" data-tab="${k}">${l}${b}</button>`).join('')}
    </div>
    <div role="tabpanel">${body}</div>
  </div>
  <div class="editor-foot" id="editor-foot">${editorFoot(v)}</div>`;
}
function editorFoot(v) {
  let msg;
  if (v.errors.length) msg = `<div class="val err">${icon('alert', 15)} ${esc(v.errors[0])}${v.errors.length > 1 ? ` <span class="muted">(+${v.errors.length - 1} more)</span>` : ''}</div>`;
  else if (v.warnings.length) msg = `<div class="val warn">${icon('info', 15)} ${esc(v.warnings[0])}</div>`;
  else msg = `<div class="val ok">${icon('check', 15)} Ready to save</div>`;
  return `${msg}<div class="grow"></div>
    <button class="btn" data-action="cancel-edit">Cancel</button>
    <button class="btn primary" data-action="save-source" ${v.errors.length ? 'disabled aria-disabled="true"' : ''}>${ui.draftNew ? 'Create source' : 'Save changes'}</button>`;
}
function refreshEditorChrome() {
  const f = $('#editor-foot');
  if (f) f.innerHTML = editorFoot(validate(ui.draft));
}

function edGeneral(d) {
  return `<div class="stack">
    <div class="card card-pad stack">
      <div class="field"><label for="f-name">Name</label>
        <input class="input" id="f-name" data-input="draft" data-path="name" value="${esc(d.name)}" placeholder="e.g. Documents" autocomplete="off"></div>
      <div class="field"><label for="f-path">Source folder</label>
        <div class="input-group">
          <input class="input mono" id="f-path" data-input="draft" data-path="path" value="${esc(PP(d.path))}" placeholder="${esc(PP('~/Documents'))}">
          <button class="btn" data-action="pick-folder" data-for="source">${icon('folder')} Browse…</button>
        </div>
        <div class="hint">${d.path ? `${fmt(d.files)} files · ${bytes(d.bytes)} <span class="muted">· scanned just now (fake)</span>` : 'The folder whose contents will be mirrored.'}</div>
      </div>
      <div class="row"><label class="switch"><input type="checkbox" id="f-enabled" data-change="draft-bool" data-path="enabled" ${d.enabled ? 'checked' : ''}><span></span></label>
        <label for="f-enabled"><b>Include in “Run all”</b><div class="muted small">Runs when you click Run all, or call <code>rustash run</code> without <code>--source</code>.</div></label></div>
    </div>
    <div class="banner info">${icon('sync', 18)}<div class="grow"><b>How mirroring works</b>Each destination becomes an exact copy of this folder. New and changed files are copied. Files you delete here are moved to <code>.rustash-trash</code> on the destination (kept ${S.settings.trashDays} days). If a run would delete more than ${fmt(S.settings.threshold)} files, Rustash asks you once first.</div></div>
    <details class="disclosure" ${d.override.on ? 'open' : ''}>
      <summary>${icon('chevR', 14).replace('<svg', '<svg class="chev"')} Override global mirror behaviour <span class="muted">(optional, per source)</span></summary>
      <div class="disc-body stack-sm">
        <label class="check"><input type="checkbox" data-change="draft-bool" data-path="override.on" ${d.override.on ? 'checked' : ''}> Use custom settings for this source</label>
        <div class="grid-2" style="${d.override.on ? '' : 'opacity:.5;pointer-events:none'}">
          <div class="field"><label>When files are removed from the source</label>
            <select class="select" data-change="draft-val" data-path="override.deleted">
              ${[['trash', 'Move to .rustash-trash on destination'], ['delete', 'Delete permanently']].map(([k, l]) => `<option value="${k}" ${d.override.deleted === k ? 'selected' : ''}>${l}</option>`).join('')}
            </select></div>
          <div class="field"><label>Verification</label>
            <label class="check" style="height:34px"><input type="checkbox" data-change="draft-bool" data-path="override.checksum" ${d.override.checksum ? 'checked' : ''}> Verify copies with checksums</label></div>
        </div>
      </div>
    </details>
  </div>`;
}

function edDests(d) {
  const card = (k) => {
    const on = d.dests[k].on;
    const a = S.accounts[k];
    let right = '';
    if (DEST[k].acct) right = a.status === 'connected' ? pill('ok', 'Connected') : a.status === 'expired' ? pill('err', expiredLabel(k)) : pill('', 'Not signed in');
    let body = '';
    if (on && k === 'local') {
      const fl = d.dests.local.folders;
      body = `<div class="stack-sm">
        <div class="label">Destination folders <span class="muted small" style="font-weight:400">(each one receives a full mirror)</span></div>
        <div class="list">${fl.length ? fl.map((f, i) => `<div class="list-row">${icon('hdd', 15)}<span class="mono grow ellipsis">${esc(PP(f))}</span>
            <span class="muted small">${['812 GB free', '2.1 TB free', '96 GB free'][i % 3]}</span>
            <button class="btn sm ghost icon" data-action="rm-local" data-i="${i}" aria-label="Remove ${esc(PP(f))}">${icon('x', 14)}</button></div>`).join('')
          : '<div class="list-empty">No folders yet. Add at least one.</div>'}</div>
        <div><button class="btn sm" data-action="pick-folder" data-for="local">${icon('plus', 14)} Add folder…</button></div>
      </div>`;
    } else if (on) {
      const prefix = { icloud: 'iCloud Drive /', gdrive: 'My Drive /', onedrive: 'OneDrive /' }[k];
      body = `<div class="stack-sm">
        ${a.status !== 'connected' ? `<div class="banner ${a.status === 'expired' ? 'err' : 'warn'}">${icon('alert', 16)}<div class="grow">${esc(acctProblem(k))}. You can save now and sign in later.</div><button class="btn sm" data-action="connect" data-k="${k}">${a.status === 'expired' ? fixLabel(k) : SIGNIN_LABEL[k]}</button></div>`
          : `<div class="small muted">Signed in as <b>${esc(a.user)}</b> · ${bytes(a.total - a.used)} free · <button class="link-btn" data-action="go" data-view="accounts">Manage</button></div>`}
        <div class="dest-grid">
          <div class="field ${k === 'onedrive' ? '' : 'full'}"><label for="f-${k}-folder">Folder in ${DEST[k].label}</label>
            <div class="input-group"><span class="btn" style="pointer-events:none;border-radius:var(--radius-sm) 0 0 var(--radius-sm);margin-right:-1px;color:var(--text-3)">${prefix}</span>
            <input class="input mono" id="f-${k}-folder" data-input="draft" data-path="dests.${k}.folder" value="${esc(d.dests[k].folder)}" style="border-radius:0 var(--radius-sm) var(--radius-sm) 0"></div></div>
          ${k === 'onedrive' ? `<div class="field"><label>Account type</label><div><div class="seg">
            ${[['personal', 'Personal'], ['business', 'Work / school']].map(([v, l]) => `<button data-action="draft-set" data-path="dests.onedrive.kind" data-v="${v}" aria-pressed="${d.dests.onedrive.kind === v}">${l}</button>`).join('')}</div></div></div>` : ''}
        </div>
      </div>`;
    }
    return `<div class="card dest-card ${on ? 'on' : ''}">
      <div class="dc-head" role="switch" tabindex="0" aria-checked="${on}" id="dc-${k}" data-action="toggle-dest" data-k="${k}">
        <span class="switch" aria-hidden="true"><input type="checkbox" tabindex="-1" ${on ? 'checked' : ''}><span></span></span>
        ${destIcon(k, { lg: true, tip: false })}
        <div class="grow"><div class="t">${DEST[k].label}</div><div class="d">${DEST[k].desc}</div></div>
        ${right}
      </div>
      ${body ? `<div class="dc-body">${body}</div>` : ''}
    </div>`;
  };
  const n = destCount(d);
  const hidden = disabledUsed(d);
  const anyCloud = CLOUD.some(provOn);
  return `<div class="stack">
    <p class="muted" style="margin:0">Turn on any combination. Every source needs <b>at least one</b> destination.</p>
    ${n ? '' : `<div class="banner err">${icon('alert', 16)}<div class="grow"><b>No destinations selected</b>Pick at least one place to mirror this folder to. Saving is disabled until you do.</div></div>`}
    ${visibleKeys().map(card).join('')}
    ${hidden.length ? `<p class="muted small" style="margin:0">${icon('info', 13)} This source also had ${hidden.map((k) => DEST[k].label).join(' and ')} turned on. ${hidden.length > 1 ? 'Those providers are' : 'That provider is'} disabled in Settings, so ${hidden.length > 1 ? 'they are' : 'it is'} kept but skipped.</p>` : ''}
    ${anyCloud ? '' : `<p class="muted small" style="margin:0">${icon('info', 13)} Cloud providers are turned off. <button class="link-btn" data-action="go" data-view="settings">Enable them in Settings</button></p>`}
  </div>`;
}

function treeHTML(nodes, prefix, parentOff, ex) {
  return `<ul>${nodes.map((n) => {
    const path = prefix ? `${prefix}/${n.n}` : n.n;
    const pr = PRESETS.find((p) => ex.presets.includes(p.id) && p.test(path));
    const hidden = ex.skipHidden && n.n.startsWith('.');
    const auto = pr ? pr.label : hidden ? 'hidden' : '';
    const unchecked = ex.unchecked.includes(path);
    const off = parentOff || unchecked || !!auto;
    const open = ui.treeOpen.has(path);
    const id = 'tree-' + path.replace(/[^a-z0-9]/gi, '_');
    return `<li data-open="${open}">
      <div class="node ${off ? 'off' : ''}">
        <button class="twisty ${n.c ? '' : 'leaf'}" data-action="tree-twisty" data-path="${esc(path)}" aria-label="${open ? 'Collapse' : 'Expand'} ${esc(n.n)}" ${n.c ? '' : 'tabindex="-1"'}>${icon('chevR', 12)}</button>
        <input type="checkbox" id="${id}" data-change="tree" data-path="${esc(path)}" ${!off ? 'checked' : ''} ${parentOff || auto ? 'disabled' : ''}>
        ${icon('folder', 14)}<label class="nm" for="${id}">${esc(n.n)}</label>
        ${auto ? `<span class="pill plain auto" data-tip="Excluded by ${pr ? 'preset' : 'the skip-hidden option'}">${esc(auto)}</span>` : ''}
      </div>
      ${n.c ? treeHTML(n.c, path, off, ex) : ''}
    </li>`;
  }).join('')}</ul>`;
}

function computePreview(d) {
  const rows = SAMPLE.map(([p, sz]) => ({ p, sz, r: reasonFor(p, sz, d.excl) }));
  const exc = rows.filter((r) => r.r);
  const total = d.files || 12000;
  const sampleBytes = rows.reduce((a, r) => a + r.sz, 0);
  const incBytes = rows.filter((r) => !r.r).reduce((a, r) => a + r.sz, 0);
  const excFiles = Math.round(total * (exc.length / rows.length) * 0.7);
  return { rows, excN: exc.length, incFiles: total - excFiles, excFiles, incBytes: (d.bytes || 4e9) * (incBytes / sampleBytes) };
}
function previewPanel(d) {
  const pv = computePreview(d);
  const ratio = (pv.incFiles / (pv.incFiles + pv.excFiles)) * 100;
  const list = pv.rows.filter((r) => ui.pvFilter === 'all' || (ui.pvFilter === 'inc' ? !r.r : r.r));
  return `<div class="card">
    <div class="card-head"><h3>${icon('eye', 15)} Preview</h3><span class="muted small">sample of ${SAMPLE.length} files</span>
      <button class="btn sm ghost icon" style="margin-left:auto" data-action="rescan" data-tip="Rescan source (fake)" aria-label="Rescan">${icon('refresh', 14)}</button></div>
    <div class="counts">
      <div><div class="v" style="color:var(--ok)">${fmt(pv.incFiles)}</div><div class="k">files included · ≈ ${bytes(pv.incBytes)}</div></div>
      <div><div class="v" style="color:var(--err)">${fmt(pv.excFiles)}</div><div class="k">files excluded</div></div>
    </div>
    <div class="ratio"><div style="width:${ratio}%"></div></div>
    <div style="padding:10px 14px 6px"><div class="seg">
      ${[['all', 'All'], ['inc', 'Included'], ['exc', 'Excluded']].map(([k, l]) => `<button data-action="pv-filter" data-v="${k}" aria-pressed="${ui.pvFilter === k}">${l}</button>`).join('')}
    </div></div>
    <div class="pv-list">${list.map((r) => `<div class="pv-row ${r.r ? 'exc' : 'inc'}">
      <span class="mk">${icon(r.r ? 'x' : 'check', 11)}</span>
      <div style="min-width:0"><div class="p">${esc(r.p)}</div>
      <div class="r">${r.r ? `${esc(r.r.t)}: <span class="mono">${esc(r.r.d)}</span>` : bytes(r.sz)}</div></div>
    </div>`).join('') || '<div class="list-empty">Nothing here</div>'}</div>
  </div>`;
}

function edExcl(d) {
  const ex = d.excl;
  return `<div class="excl-layout">
    <div class="stack">
      <div class="card card-pad">
        <h3>Quick presets</h3><p class="muted small" style="margin:0 0 10px">Common junk most people never want backed up.</p>
        <div class="chips">${PRESETS.map((p) => `<button class="chip" id="preset-${p.id}" data-action="toggle-preset" data-v="${p.id}" aria-pressed="${ex.presets.includes(p.id)}">${ex.presets.includes(p.id) ? icon('check', 13) : icon('plus', 13)} ${esc(p.label)}</button>`).join('')}</div>
      </div>

      <div class="card card-pad">
        <h3>File types</h3><p class="muted small" style="margin:0 0 10px">Type an extension and press <kbd>Enter</kbd>. Leading <code>*.</code> or <code>.</code> is optional.</p>
        <div class="tag-input" data-action="focus-tag">
          ${ex.exts.map((e, i) => `<span class="chip">.${esc(e)}<button class="x" data-action="rm-ext" data-i="${i}" aria-label="Remove .${esc(e)}">${icon('x', 12)}</button></span>`).join('')}
          <input id="ext-input" data-key="ext" placeholder="${ex.exts.length ? 'add more…' : 'e.g. iso, log, mkv'}" aria-label="Add file extension">
        </div>
        <div class="row wrap" style="margin-top:8px"><span class="muted small">Suggestions:</span>
          ${['iso', 'dmg', 'log', 'mkv', 'vmdk', 'part', 'crdownload'].filter((x) => !ex.exts.includes(x)).map((x) => `<button class="link-btn small" data-action="add-ext" data-v="${x}">.${x}</button>`).join(' ')}</div>
      </div>

      <div class="card card-pad">
        <h3>Specific files, folders &amp; patterns</h3>
        <p class="muted small" style="margin:0 0 10px">Paths are relative to the source folder. Globs support <code>*</code>, <code>**</code> and <code>?</code> — e.g. <code>**/*.bak</code>, <code>Videos/raw/**</code>.</p>
        <div class="row" style="margin-bottom:10px">
          <div class="seg">${[['path', 'Path'], ['glob', 'Glob']].map(([k, l]) => `<button data-action="rule-kind" data-v="${k}" aria-pressed="${ui.ruleKind === k}">${l}</button>`).join('')}</div>
          <input class="input mono grow" id="rule-input" data-key="rule" placeholder="${ui.ruleKind === 'path' ? 'Archive/Old Scans' : '**/*.bak'}" aria-label="New exclusion ${ui.ruleKind}">
          ${ui.ruleKind === 'path' ? `<button class="btn" data-action="pick-folder" data-for="rule" data-tip="Pick a file or folder inside the source">${icon('folder')}</button>` : ''}
          <button class="btn" data-action="add-rule">Add</button>
        </div>
        <div class="list">${ex.rules.length ? ex.rules.map((r, i) => `<div class="list-row"><span class="kind ${r.kind}">${r.kind}</span><span class="mono grow ellipsis">${esc(r.v)}</span>
          <button class="btn sm ghost icon" data-action="rm-rule" data-i="${i}" aria-label="Remove ${esc(r.v)}">${icon('x', 14)}</button></div>`).join('')
          : '<div class="list-empty">No custom rules.</div>'}</div>
      </div>

      <div class="card">
        <div class="card-head"><h3>Choose subfolders</h3><span class="muted small">Uncheck folders to leave them out</span>
          <button class="link-btn small" style="margin-left:auto" data-action="tree-all">Select all</button></div>
        <div class="tree">${treeHTML(TREE, '', false, ex)}</div>
      </div>

      <div class="card">
        <div class="set-row"><div class="txt"><div class="t">Skip hidden files and folders</div><div class="d">Names starting with a dot, plus files flagged hidden on Windows.</div></div>
          <label class="switch"><input type="checkbox" id="x-hidden" data-change="draft-bool" data-path="excl.skipHidden" ${ex.skipHidden ? 'checked' : ''} aria-label="Skip hidden files"><span></span></label></div>
      </div>

      <details class="disclosure" ${ex.maxSize.on || ex.symlinks ? 'open' : ''}>
        <summary>${icon('chevR', 14).replace('<svg', '<svg class="chev"')} Advanced <span class="muted">— file size limit, symlinks, ignore files</span></summary>
        <div class="disc-body" style="padding:0">
          <div class="set-row"><div class="txt"><div class="t">Skip files larger than</div><div class="d">Handy for VM images and raw video.</div></div>
            <input class="input w-num" type="number" min="1" id="x-maxval" data-change="draft-num" data-path="excl.maxSize.val" value="${ex.maxSize.val}" ${ex.maxSize.on ? '' : 'disabled'} aria-label="Max size">
            <select class="select" style="width:74px" data-change="draft-val" data-path="excl.maxSize.unit" ${ex.maxSize.on ? '' : 'disabled'} aria-label="Unit">${['MB', 'GB'].map((u) => `<option ${ex.maxSize.unit === u ? 'selected' : ''}>${u}</option>`).join('')}</select>
            <label class="switch"><input type="checkbox" id="x-max" data-change="draft-bool" data-path="excl.maxSize.on" ${ex.maxSize.on ? 'checked' : ''} aria-label="Enable size limit"><span></span></label></div>
          <div class="set-row"><div class="txt"><div class="t">Follow symbolic links</div><div class="d">Off: links are copied as links. On: their targets are copied.</div></div>
            <label class="switch"><input type="checkbox" data-change="draft-bool" data-path="excl.symlinks" ${ex.symlinks ? 'checked' : ''} aria-label="Follow symlinks"><span></span></label></div>
          <div class="set-row"><div class="txt"><div class="t">Respect <code>.rustashignore</code> files</div><div class="d">gitignore-style files placed anywhere inside the source.</div></div>
            <label class="switch"><input type="checkbox" data-change="draft-bool" data-path="excl.ignoreFiles" ${ex.ignoreFiles ? 'checked' : ''} aria-label="Respect ignore files"><span></span></label></div>
          <div class="set-row"><div class="txt"><div class="t">Case-insensitive matching</div><div class="d">Default on Windows.</div></div>
            <label class="switch"><input type="checkbox" data-change="draft-bool" data-path="excl.caseInsensitive" ${ex.caseInsensitive ? 'checked' : ''} aria-label="Case-insensitive"><span></span></label></div>
        </div>
      </details>
    </div>
    <div class="preview-panel" id="preview-panel">${previewPanel(d)}</div>
  </div>`;
}

/* ---------- run simulator ---------- */
const planFor = (s) => ({ add: Math.round(s.files * 0.0044) + 5, upd: Math.round(s.files * 0.0018) + 2, del: s.pendingDeletes, bytes: s.bytes * 0.006 + 4e7 });
/* Only enabled providers take part in runs; disabled ones are skipped silently (the dashboard row notes it). */
function targetsFor(s) {
  const out = [];
  if (s.dests.local.on) s.dests.local.folders.forEach((f) => out.push({ k: 'local', label: 'Local', sub: PP(f) }));
  for (const k of CLOUD) if (s.dests[k].on && provOn(k)) out.push({ k, label: DEST[k].label, sub: s.dests[k].folder });
  return out;
}
const RUN_FILES = ['Finance/2026 Taxes.pdf', 'Notes/ideas.md', 'Clients/Acme/contract.docx', 'Projects/rustash/src/main.rs', 'Photos/IMG_2041.HEIC', 'Photos/IMG_2042.HEIC', 'Finance/receipts/r-0193.png', 'Projects/website/src/index.html', 'Notes/meeting-notes.txt', 'Projects/ml/train.py'];
const LIMIT_GATE = 35; // % at which a run reaches the deletion phase

function requestRun(ids, dry) {
  if (RUN && !RUN.done) { toast('A run is already in progress', 'warn'); go('activity'); return; }
  const srcs = ids.map(getSource).filter((s) => s && destCount(s));
  if (!srcs.length) { toast('Nothing to run: no sources with active destinations', 'warn'); return; }
  if (dry) { openDryRun(srcs); return; }
  if (S.vault.locked && srcs.some(needsVault)) { openUnlock(() => requestRun(ids, false), 'Unlock the vault to run cloud destinations.'); return; }
  startRun(srcs);
}

function startRun(srcs) {
  RUN = {
    started: Date.now(), done: false, cancelled: false, limitAsked: false, deletesOk: false,
    srcs: srcs.map((s) => {
      const plan = planFor(s);
      return {
        id: s.id, name: s.name, path: PP(s.path), status: 'running', plan, risky: plan.del > S.settings.threshold, waiting: false,
        file: pick(RUN_FILES), stopMsg: '',
        dests: targetsFor(s).map((t) => ({
          ...t, pct: 0, status: 'running', speed: rand(2.5, 6) * (s.bytes > 100e9 ? 0.6 : 1),
          fail: acctOk(t.k) ? null : rand(6, 18), mbps: rand(8, 90), err: '',
        })),
      };
    }),
  };
  go('activity');
  RUN.timer = setInterval(tick, 200);
}
function tick() {
  if (!RUN || RUN.done) return;
  for (const s of RUN.srcs) {
    if (s.status !== 'running') continue;
    const gated = s.risky && !RUN.deletesOk && !RUN.skipDeletes;
    for (const d of s.dests) {
      if (d.status !== 'running') continue;
      d.pct = Math.min(gated ? LIMIT_GATE : 100, d.pct + d.speed * rand(0.4, 1.6));
      d.mbps = Math.max(2, d.mbps + rand(-6, 6));
      if (d.fail && d.pct >= d.fail) { d.status = 'err'; d.err = `${acctProblem(d.k)}. Fix it in Accounts.`; }
      else if (d.pct >= 100) d.status = 'ok';
    }
    s.waiting = gated && s.dests.filter((d) => d.status === 'running').every((d) => d.pct >= LIMIT_GATE) && s.dests.some((d) => d.status === 'running');
    if (Math.random() < 0.5 && !s.waiting) s.file = pick(RUN_FILES);
    if (s.dests.every((d) => d.status !== 'running')) s.status = s.dests.some((d) => d.status === 'err') ? 'err' : 'ok';
  }
  if (!RUN.limitAsked && RUN.srcs.some((s) => s.waiting)) { RUN.limitAsked = true; if (ui.view === 'activity') updateRunDom(); openLimitConfirm(); return; }
  if (RUN.srcs.every((s) => s.status !== 'running')) finishRun();
  else if (ui.view === 'activity') updateRunDom();
  else renderSidebar();
}
/* Deletion limit: asked once per run. Confirming lets every remaining deletion in this run proceed. */
function openLimitConfirm() {
  const risky = RUN.srcs.filter((s) => s.risky && s.status === 'running');
  const total = risky.reduce((a, s) => a + s.plan.del, 0);
  openModal({
    title: 'Deletion limit reached', icon: `<span style="color:var(--warn)">${icon('alert', 20)}</span>`,
    body: () => `<p style="margin-top:0">This run wants to delete <b>${fmt(total)} files</b> from ${risky.map((s) => `<b>${esc(s.name)}</b>`).join(', ')}'s destinations. Your limit is ${fmt(S.settings.threshold)}.</p>
      <p class="muted">Deleted files are moved to <code>.rustash-trash</code> on each destination and kept for ${S.settings.trashDays} days. If you continue, all remaining deletions in this run go ahead without asking again.</p>
      <p class="muted small" style="margin-bottom:0"><b>Skip deletions:</b> new and changed files are still copied; nothing is deleted this run.</p>`,
    foot: () => `<span class="left"><button class="link-btn" data-action="limit-review">Review in dry run</button></span>
      <button class="btn" data-action="limit-stop">Skip deletions</button>
      <button class="btn danger solid" data-action="limit-ok">Delete and continue</button>`,
    onClose: () => { if (RUN && !RUN.deletesOk && !RUN.done && RUN.srcs.some((s) => s.waiting)) skipRiskyDeletes(); },
  });
}
/* Declining skips deletions only for over-limit sources; their copies still run. */
function skipRiskyDeletes() {
  RUN.skipDeletes = true;
  for (const s of RUN.srcs) if (s.risky) { s.waiting = false; s.stopMsg = 'Deletions skipped (over the limit). New and changed files were copied.'; }
  toast('Deletions skipped. Copies continue', 'info');
}
function cancelRun() {
  if (!RUN || RUN.done) return;
  RUN.cancelled = true;
  for (const s of RUN.srcs) {
    for (const d of s.dests) if (d.status === 'running') d.status = 'cancelled';
    if (s.status === 'running') s.status = 'cancelled';
  }
  finishRun();
}
function finishRun() {
  clearInterval(RUN.timer);
  RUN.done = true; RUN.finished = Date.now();
  for (const r of RUN.srcs) {
    const s = getSource(r.id);
    const status = r.status;
    const okFrac = r.dests.reduce((a, d) => a + d.pct, 0) / (100 * r.dests.length || 1);
    const delDone = r.risky && !RUN.deletesOk ? 0 : Math.round(r.plan.del * okFrac);
    const entry = {
      id: uid(), at: RUN.started, src: r.id, srcName: r.name, trigger: 'Manual', dry: false, status: status === 'ok' && r.stopMsg ? 'warn' : status,
      msg: status === 'err' ? r.dests.find((d) => d.status === 'err').err : status === 'cancelled' ? 'Cancelled by user' : r.stopMsg,
      add: Math.round(r.plan.add * okFrac), upd: Math.round(r.plan.upd * okFrac), del: delDone,
      bytes: r.plan.bytes * okFrac, dur: RUN.finished - RUN.started, dests: [...new Set(r.dests.map((d) => d.k))],
    };
    S.history.unshift(entry);
    if (s) {
      s.last = { at: RUN.started, status: status === 'cancelled' ? 'warn' : entry.status, dur: dur(entry.dur), changed: entry.add + entry.upd + entry.del, msg: entry.msg };
      if (status === 'ok') s.pendingDeletes = 0;
    }
  }
  const failed = RUN.srcs.filter((s) => s.status === 'err').length;
  if (RUN.cancelled) toast('Run cancelled. Partial progress kept', 'warn');
  else if (failed) toast(`Run finished with ${failed} failed source${failed > 1 ? 's' : ''}`, 'err');
  else if (RUN.srcs.some((s) => s.stopMsg)) toast('Run finished. Over-limit deletions were skipped', 'warn');
  else toast('All sources mirrored successfully');
  render();
}

function viewActivity() {
  if (!RUN) {
    const recent = S.history.slice(0, 5);
    return `<div class="page">
      <div class="page-head"><div><h1>Activity</h1><p>Live progress appears here while a run is going.</p></div>
        <div class="actions">${runAllButtons()}</div></div>
      <div class="card empty" style="padding:36px"><div class="ill" style="width:60px;height:60px;border-radius:16px">${icon('activity', 28)}</div>
        <h2>Nothing running</h2><p>Start a run from the dashboard, or from a terminal with <code>rustash run</code>.</p></div>
      <div class="section-title"><h2>Recent runs</h2><button class="link-btn small" data-action="go" data-view="history">View all history</button></div>
      <div class="card">${historyTable(recent, true)}</div>
    </div>`;
  }
  const total = RUN.srcs.reduce((a, s) => a + s.dests.length, 0);
  const pct = RUN.srcs.reduce((a, s) => a + s.dests.reduce((b, d) => b + d.pct, 0), 0) / (total || 1);
  const anyErr = RUN.srcs.some((s) => s.status === 'err');
  const head = RUN.done
    ? (RUN.cancelled ? 'Run cancelled' : anyErr ? 'Run finished with errors' : 'Run complete')
    : `Mirroring ${RUN.srcs.length} source${RUN.srcs.length > 1 ? 's' : ''}…`;
  return `<div class="page">
    <div class="page-head">
      <div><h1>${head}</h1><p>Started ${hm(RUN.started)} · <span id="run-elapsed">${dur((RUN.finished || Date.now()) - RUN.started)}</span> elapsed</p></div>
      <div class="actions">${RUN.done
        ? `<button class="btn" data-action="go" data-view="history">${icon('history')} View in history</button><button class="btn primary" data-action="go" data-view="dashboard">Back to dashboard</button>`
        : `<button class="btn danger" data-action="cancel-run">${icon('stop', 14)} Cancel run</button>`}</div>
    </div>
    ${RUN.done && anyErr ? `<div class="banner err" style="margin-bottom:16px">${icon('alert', 18)}<div class="grow"><b>Some destinations failed</b>Other destinations completed normally. Fix the issue and run again. Only remaining changes will be copied.</div><button class="btn sm" data-action="go" data-view="accounts">Open Accounts</button></div>` : ''}
    <div class="card card-pad" style="margin-bottom:16px">
      <div class="row" style="margin-bottom:10px"><b>Overall</b><span class="grow"></span><span class="num" id="run-total-pct">${Math.floor(pct)}%</span></div>
      <div class="progress ${RUN.done ? (anyErr ? 'err' : 'ok') : ''}"><div id="run-total-bar" style="width:${pct}%"></div></div>
      <div class="grid-4" style="margin-top:14px" id="run-stats">${runStats()}</div>
    </div>
    ${RUN.srcs.map((s, i) => `<div class="card run-source" id="rs-${i}">
      <div class="card-head">${icon('folder', 16)}<h3>${esc(s.name)}</h3><span class="muted small mono">${esc(s.path)}</span><span style="margin-left:auto" id="rs-${i}-pill">${runPill(s)}</span></div>
      ${s.dests.map((d, j) => `<div class="run-dest" id="rd-${i}-${j}">
        ${destIcon(d.k, { tip: false })}
        <div style="min-width:0"><div style="font-weight:600">${esc(d.label)}</div><div class="muted small mono ellipsis" title="${esc(d.sub)}">${esc(d.sub)}</div></div>
        <div><div class="progress thin ${d.status === 'err' ? 'err' : d.status === 'ok' ? 'ok' : ''}" data-bar><div style="width:${d.pct}%"></div></div><div class="sub ${d.status === 'err' ? 'err' : ''}" data-sub>${destSub(s, d)}</div></div>
        <div class="pct" data-pct>${destPct(d)}</div>
      </div>`).join('')}
      <div class="current-file" id="rs-${i}-file">${currentFile(s)}</div>
    </div>`).join('')}
  </div>`;
}
function currentFile(s) {
  if (s.waiting) return `${icon('alert', 12)} Waiting for you to confirm ${fmt(s.plan.del)} deletions…`;
  if (s.status === 'running') return `${icon('file', 12)} ${esc(s.path)}${ui.platform === 'win' ? '\\' + esc(s.file.replace(/\//g, '\\')) : '/' + esc(s.file)}`;
  if (s.status === 'ok') return s.stopMsg ? esc(s.stopMsg) : 'All destinations are an exact mirror.';
  if (s.status === 'cancelled') return 'Cancelled. Files already copied are kept.';
  return 'Finished with errors.';
}
function runPill(s) {
  if (s.waiting) return pill('warn running', 'Needs confirmation');
  return s.status === 'running' ? pill('accent running', 'Running') : statusPill(s.status);
}
function destPct(d) { return d.status === 'ok' ? `<span style="color:var(--ok)">${icon('check', 14)} Done</span>` : d.status === 'err' ? `<span style="color:var(--err)">${icon('x', 14)} Failed</span>` : d.status === 'cancelled' ? 'Stopped' : Math.floor(d.pct) + '%'; }
function destSub(s, d) {
  if (d.status === 'err') return esc(d.err);
  const f = d.pct / 100;
  const del = s.risky && !RUN.deletesOk ? 0 : s.plan.del * f;
  return `+${fmt(s.plan.add * f)} copied · ~${fmt(s.plan.upd * f)} updated · −${fmt(del)} ${S.settings.deleted === 'trash' ? 'to trash' : 'deleted'}${d.status === 'running' && !s.waiting ? ` · ${d.mbps.toFixed(1)} MB/s` : ''}`;
}
function runStats() {
  let files = 0, b = 0, speed = 0;
  for (const s of RUN.srcs) for (const d of s.dests) {
    const f = d.pct / 100;
    files += (s.plan.add + s.plan.upd + (s.risky && !RUN.deletesOk ? 0 : s.plan.del)) * f;
    b += s.plan.bytes * f;
    if (d.status === 'running' && !s.waiting) speed += d.mbps;
  }
  const el = ((RUN.finished || Date.now()) - RUN.started);
  return `<div class="stat" style="padding:0"><div class="k">Files changed</div><div class="v num" style="font-size:17px">${fmt(files)}</div></div>
    <div class="stat" style="padding:0"><div class="k">Transferred</div><div class="v num" style="font-size:17px">${bytes(b)}</div></div>
    <div class="stat" style="padding:0"><div class="k">Speed</div><div class="v num" style="font-size:17px">${RUN.done ? '—' : speed.toFixed(1) + ' MB/s'}</div></div>
    <div class="stat" style="padding:0"><div class="k">Elapsed</div><div class="v num" style="font-size:17px">${dur(el)}</div></div>`;
}
function updateRunDom() {
  renderSidebar();
  const total = RUN.srcs.reduce((a, s) => a + s.dests.length, 0);
  const pct = RUN.srcs.reduce((a, s) => a + s.dests.reduce((b, d) => b + d.pct, 0), 0) / (total || 1);
  const set = (id, fn) => { const el = document.getElementById(id); if (el) fn(el); };
  set('run-total-bar', (el) => { el.style.width = pct + '%'; });
  set('run-total-pct', (el) => { el.textContent = Math.floor(pct) + '%'; });
  set('run-elapsed', (el) => { el.textContent = dur(Date.now() - RUN.started); });
  set('run-stats', (el) => { el.innerHTML = runStats(); });
  RUN.srcs.forEach((s, i) => {
    set(`rs-${i}-pill`, (el) => { el.innerHTML = runPill(s); });
    set(`rs-${i}-file`, (el) => { el.innerHTML = currentFile(s); });
    s.dests.forEach((d, j) => set(`rd-${i}-${j}`, (row) => {
      const bar = $('[data-bar]', row);
      bar.className = `progress thin ${d.status === 'err' ? 'err' : d.status === 'ok' ? 'ok' : ''}`;
      bar.firstElementChild.style.width = d.pct + '%';
      const sub = $('[data-sub]', row);
      sub.className = `sub ${d.status === 'err' ? 'err' : ''}`;
      sub.innerHTML = destSub(s, d);
      $('[data-pct]', row).innerHTML = destPct(d);
    }));
  });
}

/* ---------- dry run ---------- */
const DEL_SAMPLES = ['old-builds/release-2024.zip', 'Archive/2019/trip-raw/clip_0012.mov', 'experiments/tmp-data/run-77.csv', 'website/legacy/index.php', 'scratch/notes-old.md'];
function openDryRun(srcs) {
  const plans = srcs.map((s) => ({ s, plan: planFor(s), targets: targetsFor(s) }));
  const risky = plans.filter((p) => p.plan.del > S.settings.threshold);
  openModal({
    title: `Dry run: ${srcs.length === 1 ? esc(srcs[0].name) : srcs.length + ' sources'}`,
    icon: `<span style="color:var(--accent-text)">${icon('flask', 18)}</span>`,
    size: 'xl',
    body: () => `<p class="muted" style="margin-top:0">Nothing has been changed. This is exactly what a real run would do right now.</p>
      ${risky.length ? `<div class="banner warn" style="margin-bottom:14px">${icon('alert', 18)}<div class="grow"><b>Over your deletion limit</b>
        ${risky.map((p) => `<b style="display:inline">${esc(p.s.name)}</b> would remove <b style="display:inline">${fmt(p.plan.del)} files</b>`).join('; ')}. Your limit is ${fmt(S.settings.threshold)}.
        A real run asks you once; after you confirm, the rest of that run's deletions go ahead. Removed files go to <code>.rustash-trash</code> (kept ${S.settings.trashDays} days).</div></div>` : ''}
      ${plans.map((p) => `<div class="card" style="margin-bottom:12px">
        <div class="card-head">${icon('folder', 16)}<h3>${esc(p.s.name)}</h3><span class="muted small mono">${esc(PP(p.s.path))}</span>
          <span style="margin-left:auto" class="small"><span style="color:var(--ok)">+${fmt(p.plan.add)}</span> · <span style="color:var(--accent-text)">~${fmt(p.plan.upd)}</span> · <span style="color:var(--err)">−${fmt(p.plan.del)}</span> · ${bytes(p.plan.bytes)}</span></div>
        <table class="table"><thead><tr><th>Destination</th><th class="r">Add</th><th class="r">Update</th><th class="r">Delete</th><th class="r">Transfer</th><th>Note</th></tr></thead><tbody>
          ${p.targets.map((t) => `<tr><td><div class="row">${destIcon(t.k, { tip: false })}<div><div>${esc(t.label)}</div><div class="muted small mono">${esc(t.sub)}</div></div></div></td>
            <td class="r num" style="color:var(--ok)">${fmt(p.plan.add)}</td><td class="r num">${fmt(p.plan.upd)}</td><td class="r num" style="color:${p.plan.del > S.settings.threshold ? 'var(--err);font-weight:700' : 'inherit'}">${fmt(p.plan.del)}</td>
            <td class="r num">${bytes(p.plan.bytes)}</td><td>${acctOk(t.k) ? (S.vault.locked && t.k !== 'local' ? pill('warn', 'Vault locked') : pill('ok', 'Ready')) : pill('err', t.k === 'icloud' && S.accounts.icloud.status === 'expired' ? 'Re-verify' : 'Needs sign-in')}</td></tr>`).join('')}
        </tbody></table>
        <div style="padding:12px 16px"><div class="label" style="margin-bottom:6px">Sample of planned changes</div>
          <div class="change-list">
            ${RUN_FILES.slice(0, 4).map((f) => `<div><span class="a">+ add   </span>${esc(f)}</div>`).join('')}
            ${RUN_FILES.slice(4, 7).map((f) => `<div><span class="u">~ update</span>${esc(f)}</div>`).join('')}
            ${p.plan.del ? DEL_SAMPLES.slice(0, Math.min(5, p.plan.del)).map((f) => `<div><span class="x">− trash </span>${esc(f)}</div>`).join('') : ''}
            ${p.plan.del > 5 ? `<div class="muted">… and ${fmt(p.plan.del - 5)} more deletions</div>` : ''}
          </div></div>
      </div>`).join('')}`,
    foot: () => `<span class="left">Dry run took 2.4s (fake) · export as <button class="link-btn" data-action="toast" data-msg="Exported plan.json (mock)">JSON</button></span>
      <button class="btn" data-action="close-modal">Close</button>
      <button class="btn primary" data-action="dry-to-run">${icon('play', 13)} Run for real</button>`,
    srcs,
  });
}

/* ---------- view: history ---------- */
function historyRows() {
  const h = ui.hist;
  return S.history.filter((r) => (h.status === 'all' || r.status === h.status || (h.status === 'dry' && r.dry))
    && (h.src === 'all' || r.src === h.src)
    && (!h.q || (r.srcName + ' ' + r.msg + ' ' + r.trigger).toLowerCase().includes(h.q.toLowerCase())));
}
function fakeLog(r) {
  const t0 = r.at;
  const ts = (o) => `<span class="dim">${new Date(t0 + o).toISOString().slice(11, 19)}</span>`;
  const lines = [
    `${ts(0)} <span class="b">INFO</span>  run started · source "${esc(r.srcName)}" · trigger=${r.trigger.toLowerCase()}${r.dry ? ' · <span class="y">dry-run</span>' : ''}`,
    `${ts(800)} <span class="b">INFO</span>  scanned 48,213 entries in 1.9s (31,402 excluded by rules)`,
  ];
  r.dests.forEach((k, i) => {
    const o = 2000 + i * 900;
    lines.push(`${ts(o)} <span class="b">INFO</span>  [${k}] plan: +${r.add} ~${r.upd} −${r.del}`);
    if (r.status === 'err' && (k === 'onedrive' || i === r.dests.length - 1)) lines.push(`${ts(o + 400)} <span class="r">ERROR</span> [${k}] ${esc(r.msg)}`);
    else lines.push(`${ts(o + r.dur / 2)} <span class="g">OK</span>    [${k}] mirrored · ${bytes(r.bytes)} · verified (blake3)`);
  });
  if (r.status === 'warn') lines.push(`${ts(r.dur - 2000)} <span class="y">WARN</span>  ${esc(r.msg)}`);
  lines.push(`${ts(r.dur)} <span class="b">INFO</span>  run finished · status=${r.status} · ${dur(r.dur)}`);
  return lines.join('\n');
}
function historyTable(rows, compact) {
  if (!rows.length) return '<div class="list-empty" style="padding:30px">No runs match these filters.</div>';
  return `<table class="table"><thead><tr>${compact ? '' : '<th style="width:28px"></th>'}<th>Started</th><th>Source</th><th>Trigger</th><th>Result</th><th class="r">Changes</th><th class="r">Size</th><th class="r">Duration</th></tr></thead><tbody>
    ${rows.map((r) => {
      const open = !compact && ui.hist.open.has(r.id);
      return `<tr class="${compact ? '' : 'clickable'}" ${compact ? '' : `data-action="hist-toggle" data-id="${r.id}" aria-expanded="${open}" tabindex="0"`}>
        ${compact ? '' : `<td>${icon('chevR', 14).replace('<svg', '<svg class="chev"')}</td>`}
        <td><div>${clock(r.at)}</div><div class="muted small">${ago(r.at)}</div></td>
        <td><div class="row" style="gap:8px"><b>${esc(r.srcName)}</b>${r.dry ? pill('accent plain', 'Dry run') : ''}</div><div class="dest-icons" style="margin-top:4px">${r.dests.map((k) => destIcon(k, { tip: DEST[k].short })).join('')}</div></td>
        <td class="muted">${r.trigger}</td>
        <td>${statusPill(r.status)}${r.msg ? `<div class="muted small ellipsis" style="max-width:220px" title="${esc(r.msg)}">${esc(r.msg)}</div>` : ''}</td>
        <td class="r num small"><span style="color:var(--ok)">+${fmt(r.add)}</span> <span style="color:var(--accent-text)">~${fmt(r.upd)}</span> <span style="color:var(--err)">−${fmt(r.del)}</span></td>
        <td class="r num">${bytes(r.bytes)}</td><td class="r num">${dur(r.dur)}</td>
      </tr>${open ? `<tr class="detail"><td colspan="8"><div style="padding:14px 18px" class="stack-sm">
        <div class="term"><div class="term-bar">${icon('file', 12)} rustash-${new Date(r.at).toISOString().slice(0, 10)}.log<span class="grow"></span>
          <button class="btn sm" data-action="toast" data-msg="Log copied (mock)">${icon('copy', 12)} Copy</button></div>
          <div class="term-body" style="min-height:0">${fakeLog(r)}</div></div>
        <div class="row"><button class="btn sm" data-action="run" data-id="${r.src}">${icon('play', 11)} Run again</button>
          <button class="btn sm" data-action="toast" data-msg="Would open the log folder (mock)">${icon('ext', 13)} Open log file</button>
          <button class="btn sm ghost" data-action="toast" data-msg="Would list the ${fmt(r.add + r.upd + r.del)} changed files (mock)">Show changed files</button></div>
      </div></td></tr>` : ''}`;
    }).join('')}</tbody></table>`;
}
function viewHistory() {
  const rows = historyRows();
  const h = ui.hist;
  return `<div class="page">
    <div class="page-head"><div><h1>History</h1><p>Every run, scheduled or manual, GUI or CLI. Logs are kept 90 days.</p></div>
      <div class="actions"><button class="btn" data-action="toast" data-msg="Exported history.csv (mock)">${icon('download')} Export CSV</button></div></div>
    <div class="row wrap" style="margin-bottom:14px">
      <div class="input-group" style="width:260px"><input class="input" id="hist-q" data-input="hist-q" value="${esc(h.q)}" placeholder="Search source or message…" aria-label="Search history"></div>
      <select class="select" style="width:170px" data-change="hist-src" aria-label="Filter by source"><option value="all">All sources</option>${S.sources.map((s) => `<option value="${s.id}" ${h.src === s.id ? 'selected' : ''}>${esc(s.name)}</option>`).join('')}</select>
      <div class="seg" role="group" aria-label="Filter by result">${[['all', 'All'], ['ok', 'Success'], ['warn', 'Warnings'], ['err', 'Failed'], ['dry', 'Dry runs']].map(([k, l]) => `<button data-action="hist-status" data-v="${k}" aria-pressed="${h.status === k}">${l}</button>`).join('')}</div>
      <span class="grow"></span><span class="muted small">${rows.length} of ${S.history.length} runs</span>
    </div>
    <div class="card" id="hist-table">${historyTable(rows)}</div>
  </div>`;
}

/* ---------- view: accounts & credentials ---------- */
function acctCard(k) {
  const a = S.accounts[k];
  const users = S.sources.filter((s) => s.dests[k].on).map((s) => s.name);
  const st = a.status === 'connected' ? pill('ok', 'Connected') : a.status === 'expired' ? pill('err', expiredLabel(k)) : pill('', 'Not signed in');
  let actions;
  if (a.status === 'connected') actions = `<button class="btn sm" data-action="test-conn" data-k="${k}">Test</button><button class="btn sm ghost danger" data-action="disconnect" data-k="${k}">Sign out</button>`;
  else if (a.status === 'expired') actions = `<button class="btn sm primary" data-action="connect" data-k="${k}">${fixLabel(k)}</button><button class="btn sm ghost danger" data-action="disconnect" data-k="${k}">Sign out</button>`;
  else actions = `<button class="btn sm primary" data-action="connect" data-k="${k}">${SIGNIN_LABEL[k]}</button>`;
  const pct = a.total ? (a.used / a.total) * 100 : 0;
  const how = k === 'icloud' ? 'Apple ID, verified with a two-factor code' : 'OAuth token, refreshed automatically';
  return `<div class="acct">
    ${destIcon(k, { lg: true, tip: false })}
    <div style="min-width:0">
      <div class="t">${DEST[k].label} ${st}</div>
      <div class="d">${a.status === 'disconnected' ? DEST[k].desc : `${esc(a.user)} · ${how}`}${a.status === 'expired' ? (k === 'icloud' ? ' · <span style="color:var(--err)">Apple asks for a new code every so often</span>' : ' · <span style="color:var(--err)">expired 3 days ago</span>') : ''}</div>
      ${a.status !== 'disconnected' ? `<div class="quota"><div class="progress ${pct > 85 ? 'err' : ''}"><div style="width:${pct}%"></div></div><div class="lbl">${bytes(a.used)} of ${bytes(a.total)} used · used by ${users.length ? esc(users.join(', ')) : 'no sources yet'}</div></div>` : (users.length ? `<div class="d" style="color:var(--warn)">${esc(users.join(', '))} use this destination</div>` : '')}
      ${k === 'icloud' ? `<div class="d" style="margin-top:6px">${icon('info', 12)} Requires iCloud <b>Advanced Data Protection</b> to be off, and “Access iCloud Data on the Web” to be on.</div>` : ''}
    </div>
    <div class="row">${actions}</div>
  </div>`;
}
function viewAccounts() {
  const v = S.vault;
  const shown = CLOUD.filter(provOn);
  return `<div class="page">
    <div class="page-head"><div><h1>Accounts &amp; credentials</h1><p>Cloud sign-ins used as destinations. Secrets are always stored encrypted.</p></div></div>

    <div class="section-title" style="margin-top:0"><h2>Cloud accounts</h2><span class="muted">One account per provider · <button class="link-btn" data-action="go" data-view="settings">Choose providers</button></span></div>
    <div class="card" style="margin-bottom:8px">${shown.length ? shown.map(acctCard).join('')
      : `<div class="list-empty" style="padding:26px">No cloud providers are enabled. Local folders and drives always work. <button class="link-btn" data-action="go" data-view="settings">Enable providers in Settings</button></div>`}</div>

    <div class="section-title"><h2>Credential vault</h2><span class="muted">Where sign-ins are kept</span></div>
    <div class="card">
      <div class="card-head">${icon(v.locked ? 'lock' : 'unlock', 18)}<h3>Vault</h3>${v.locked ? pill('warn', 'Locked') : pill('ok', 'Unlocked')}
        <div style="margin-left:auto" class="row">
          ${v.locked ? `<button class="btn sm primary" data-action="unlock">${icon('unlock', 14)} Unlock…</button>` : `<button class="btn sm" data-action="lock">${icon('lock', 14)} Lock now</button>`}
          <button class="btn sm" data-action="master-pw">${v.masterSet ? 'Change recovery passphrase…' : 'Add recovery passphrase…'}</button>
        </div></div>
      ${v.masterSet ? '' : `<div style="padding:14px 18px 0"><div class="banner warn">${icon('alert', 16)}<div class="grow"><b>No recovery passphrase</b>The vault key lives only in ${KEYCHAIN()}. Add a passphrase in case the keyring is reset or you move to another computer.</div></div></div>`}
      <div class="set-row"><div class="txt"><div class="t">${icon('shield', 14)} Encrypted at rest</div><div class="d">Tokens and passwords live in <code>vault.bin</code> next to your config, encrypted with XChaCha20-Poly1305. The key is kept in ${KEYCHAIN()}${v.masterSet ? ' and can also be unlocked with your recovery passphrase' : ''}.</div></div></div>
      <div class="set-row"><div class="txt"><div class="t">Unlock automatically with ${KEYCHAIN_SHORT()}</div><div class="d">Recommended. The app and your scripts (${ui.platform === 'win' ? 'PowerShell' : 'bash, fish'}) run without prompts. Turn off to type the recovery passphrase each session.</div></div>
        <label class="switch"><input type="checkbox" id="keychain-sw" data-change="keychain" ${v.keychain ? 'checked' : ''} aria-label="Unlock automatically with ${KEYCHAIN_SHORT()}"><span></span></label></div>
      <div class="set-row"><div class="txt"><div class="t">Auto-lock the vault</div><div class="d">Applies while the app is open without automatic unlock.</div></div>
        <select class="select" style="width:160px" data-change="autolock" aria-label="Auto-lock">${[['5', 'After 5 minutes'], ['15', 'After 15 minutes'], ['60', 'After 1 hour'], ['quit', 'When Rustash quits'], ['never', 'Never']].map(([k, l]) => `<option value="${k}" ${v.autoLock === k ? 'selected' : ''}>${l}</option>`).join('')}</select></div>
    </div>
    <p class="muted small" style="margin-top:12px">${icon('info', 13)} Local folders need no credentials. Network shares use your system's own sign-in.</p>
  </div>`;
}

/* Sign-in flows (all fake). Google/Microsoft: one click, finish in the browser. iCloud: Apple ID + password, then 2FA code. */
function connectFlow(k) {
  if (k === 'icloud') return icloudFlow(S.accounts.icloud.status === 'expired');
  const who = { gdrive: ['Google', 'athy.backup@example.com'], onedrive: ['Microsoft', 'athy@example.org'] }[k];
  openModal({
    title: SIGNIN_LABEL[k], k, state: { step: 0, acct: S.accounts[k].user || who[1] },
    body: () => MODAL.state.step === 0
      ? `<div class="empty" style="padding:20px"><div class="ill" style="width:60px;height:60px">${icon('ext', 26)}</div>
          <h2>Finish in your browser</h2><p>We opened a ${who[0]} sign-in page. Approve Rustash there and come back. Rustash only gets access to its own backup folder.</p>
          <div class="progress indet" style="max-width:240px;margin:18px auto 0"><div></div></div>
          <p class="small">Browser didn't open? <button class="link-btn" data-action="toast" data-msg="Sign-in link copied (mock)">Copy sign-in link</button></p></div>`
      : `<div class="empty" style="padding:20px"><div class="ill" style="width:60px;height:60px;background:var(--ok-soft);color:var(--ok)">${icon('check', 28)}</div>
          <h2>${DEST[k].label} connected</h2><p>Signed in as <b>${esc(MODAL.state.acct)}</b>. You can close the browser tab.</p></div>`,
    foot: () => MODAL.state.step === 0 ? `<span class="left">Mock: completes by itself</span><button class="btn" data-action="close-modal">Cancel</button>` : `<button class="btn primary" data-action="close-modal">Done</button>`,
  });
  setTimeout(() => {
    if (MODAL && MODAL.k === k && MODAL.state.step === 0) { MODAL.state.step = 1; completeConnect(k, MODAL.state.acct); renderModal(true); toast(`${DEST[k].label} connected`); }
  }, 1600);
}
function icloudFlow(reverify) {
  openModal({
    title: reverify ? 'Re-verify iCloud' : 'Sign in to iCloud', k: 'icloud', state: { step: reverify ? 1 : 0, user: S.accounts.icloud.user || 'athy@example.com', err: '' },
    body: () => {
      const st = MODAL.state;
      const steps = `<div class="steps">${[0, 1, 2].map((i) => `<span class="${i <= st.step ? 'on' : ''}"></span>`).join('')}</div>`;
      if (st.step === 0) return `${steps}<div class="stack">
        <div class="field"><label for="ic-user">Apple ID</label><input class="input" id="ic-user" data-input="modal" data-k="user" value="${esc(st.user)}" autocomplete="off"></div>
        <div class="field"><label for="ic-pw">Password</label><input class="input" id="ic-pw" type="password" data-input="modal" data-k="pw" data-enter="icloud-next">
          <div class="hint">Stored only in Rustash's encrypted vault on this computer.</div></div>
        <div class="banner info">${icon('info', 16)}<div class="grow">iCloud <b style="display:inline">Advanced Data Protection</b> must be off, and “Access iCloud Data on the Web” on (Apple ID settings).</div></div>
        ${st.err ? `<div class="banner err">${icon('alert', 16)}<div class="grow">${esc(st.err)}</div></div>` : ''}
      </div>`;
      if (st.step === 1) return `${steps}<div style="text-align:center">
        <div class="ill" style="width:54px;height:54px;border-radius:14px;margin:0 auto 12px;display:grid;place-items:center;background:var(--accent-soft);color:var(--accent-text)">${icon('shield', 26)}</div>
        <h2>Enter verification code</h2><p class="muted">${reverify ? 'Apple asks for a new code every so often. ' : ''}Enter the 6-digit code shown on your iPhone, iPad or Mac.</p>
        <div class="code-inputs" style="margin:18px 0">${[0, 1, 2, 3, 4, 5].map((i) => `<input id="code-${i}" inputmode="numeric" maxlength="1" data-key="code" data-i="${i}" aria-label="Digit ${i + 1}">`).join('')}</div>
        <p class="small muted">Didn't get a code? <button class="link-btn" data-action="toast" data-msg="New code sent (mock)">Send again</button> · <button class="link-btn" data-action="toast" data-msg="Would send an SMS (mock)">Text me instead</button></p></div>`;
      return `${steps}<div class="empty" style="padding:20px"><div class="ill" style="width:60px;height:60px;background:var(--ok-soft);color:var(--ok)">${icon('check', 28)}</div>
        <h2>${reverify ? 'iCloud verified' : 'iCloud Drive connected'}</h2><p>Signed in as <b>${esc(st.user)}</b>. Apple will occasionally ask you to re-verify; Rustash will let you know.</p></div>`;
    },
    foot: () => {
      const st = MODAL.state;
      if (st.step === 0) return `<span class="left">Mock: any password works</span><button class="btn" data-action="close-modal">Cancel</button><button class="btn primary" data-action="icloud-next">Continue</button>`;
      if (st.step === 1) return `<button class="btn" data-action="close-modal">Cancel</button><button class="btn primary" data-action="icloud-verify">Verify</button>`;
      return `<button class="btn primary" data-action="close-modal">Done</button>`;
    },
  });
}
function completeConnect(k, user) {
  const a = S.accounts[k];
  a.status = 'connected'; a.user = user || a.user;
  if (!a.total) { a.total = { icloud: 200e9, gdrive: 2e12, onedrive: 1e12 }[k]; a.used = a.total * rand(0.1, 0.5); }
  for (const s of S.sources) if (s.dests[k].on && s.last && s.last.status === 'err' && /sign-in|expired|verif/i.test(s.last.msg || '')) { s.last.status = 'warn'; s.last.msg = `${DEST[k].label} reconnected. Run again to catch up`; }
  render();
}

function openUnlock(after, why) {
  openModal({
    title: 'Unlock vault', icon: `<span style="color:var(--warn)">${icon('lock', 18)}</span>`, state: { pw: '', err: '' },
    body: () => `<p style="margin-top:0" class="muted">${esc(why || 'Enter your recovery passphrase to unlock cloud sign-ins for this session.')}</p>
      <div class="field"><label for="unlock-pw">Recovery passphrase</label><input class="input" type="password" id="unlock-pw" data-input="modal" data-k="pw" data-enter="unlock-go" autofocus></div>
      ${MODAL && MODAL.state.err ? `<p style="color:var(--err)" class="small">${esc(MODAL.state.err)}</p>` : '<p class="small muted">Mock: any passphrase works except “wrong”.</p>'}`,
    foot: () => `<button class="btn" data-action="close-modal">Cancel</button><button class="btn primary" data-action="unlock-go">Unlock</button>`,
    after,
  });
}
function openMasterPw() {
  const set = S.vault.masterSet;
  openModal({
    title: set ? 'Change recovery passphrase' : 'Add recovery passphrase', state: { cur: '', a: '', b: '' },
    body: () => {
      const st = MODAL.state;
      const score = Math.min(4, (st.a.length >= 8) + (st.a.length >= 12) + /[0-9]/.test(st.a) + /[^A-Za-z0-9]/.test(st.a));
      const col = ['var(--err)', 'var(--err)', 'var(--warn)', 'var(--ok)', 'var(--ok)'][score];
      return `<div class="stack">
        <p class="muted" style="margin:0">Unlocks the vault if ${KEYCHAIN()} is unavailable, reset, or you move to another computer.</p>
        ${set ? `<div class="field"><label for="mp-cur">Current passphrase</label><input class="input" type="password" id="mp-cur" data-input="modal" data-k="cur" value="${esc(st.cur)}"></div>` : ''}
        <div class="field"><label for="mp-a">New passphrase</label><input class="input" type="password" id="mp-a" data-input="modal" data-k="a" data-rerender="1" value="${esc(st.a)}">
          <div class="strength"><div style="width:${score * 25}%;background:${col}"></div></div>
          <div class="hint">${['Too short: at least 8 characters', 'Weak', 'Okay', 'Strong', 'Very strong'][score]}. Four or more random words work well.</div></div>
        <div class="field"><label for="mp-b">Confirm</label><input class="input ${st.b && st.b !== st.a ? 'invalid' : ''}" type="password" id="mp-b" data-input="modal" data-k="b" data-rerender="1" value="${esc(st.b)}">
          ${st.b && st.b !== st.a ? '<div class="hint" style="color:var(--err)">Passphrases don\'t match</div>' : ''}</div>
        <div class="banner warn">${icon('alert', 16)}<div class="grow">Rustash can't recover this passphrase. Store it in your password manager.</div></div>
      </div>`;
    },
    foot: () => {
      const st = MODAL.state;
      const ok = st.a.length >= 8 && st.a === st.b && (!set || st.cur);
      return `<button class="btn" data-action="close-modal">Cancel</button><button class="btn primary" data-action="master-save" ${ok ? '' : 'disabled'}>${set ? 'Change passphrase' : 'Add passphrase'}</button>`;
    },
  });
}

/* ---------- view: automation / scripts ---------- */
const SHELLS = [['pwsh', 'PowerShell'], ['bash', 'bash / zsh'], ['fish', 'fish'], ['cmd', 'Windows .cmd']];
/* `rustash run` runs every source included in "Run all"; `--source NAME` runs one source regardless. */
function cliArgs() {
  const a = ui.auto;
  const s = a.target === 'all' || a.target === 'every' ? null : getSource(a.target);
  const parts = ['run'];
  if (a.target === 'every') parts.push('--all-sources');
  if (s) parts.push(`--source "${s.name}"`);
  if (a.dry) parts.push('--dry-run');
  if (a.output !== 'human') parts.push(`--output ${a.output}`);
  if (a.noProgress) parts.push('--no-progress');
  if (a.quiet) parts.push('--quiet');
  if (a.verbose) parts.push('--verbose');
  if (a.force) parts.push('--force-deletes');
  return parts.join(' ');
}
const EXIT_CODES = [
  [0, 'All selected sources succeeded (warnings allowed)'],
  [1, 'Completed, but some files or destinations failed'],
  [2, 'Usage or config error'],
  [3, 'Sign-in needed (expired token, iCloud re-verify, vault locked)'],
  [4, 'Another run holds the lock for a requested source'],
  [5, 'Deletion limit hit and not confirmed (answered “N”, or no terminal and no --force-deletes / --yes). Copies still ran; deletions were skipped'],
  [6, 'Destination unavailable (drive not mounted) and nothing else ran'],
  [130, 'Interrupted (Ctrl-C). State stays consistent'],
];
function snippet() {
  const a = ui.auto, args = cliArgs();
  const what = a.target === 'all' ? 'every source included in "Run all"' : a.target === 'every' ? 'every source (ignores the "Run all" switch)' : `source "${getSource(a.target).name}"`;
  const jq = a.output === 'json' ? ` | jq '.targets[] | select(.status != "ok")'` : a.output === 'ndjson' ? ` | jq -c 'select(.event == "target_done")'` : '';
  if (a.shell === 'bash') return `#!/usr/bin/env bash
# Rustash: mirror ${what}
rustash ${args}${jq}
code=${jq ? '${PIPESTATUS[0]}' : '$?'}
case $code in
  0) echo "Backup complete." ;;
  3) echo "Sign-in needed: open Rustash > Accounts, or run: rustash auth status" >&2 ;;
  4) echo "A backup is already running." >&2 ;;
  5) echo "Deletion limit hit; review with: rustash run --dry-run" >&2 ;;
  *) echo "rustash exited with code $code" >&2 ;;
esac
exit $code`;
  if (a.shell === 'fish') return `#!/usr/bin/env fish
# Rustash: mirror ${what}
rustash ${args}${jq}
set -l code ${jq ? '$pipestatus[1]' : '$status'}
switch $code
    case 0
        set_color green; echo 'Backup complete.'; set_color normal
    case 3
        echo 'Sign-in needed: rustash auth status' >&2
    case 4
        echo 'A backup is already running.' >&2
    case 5
        echo 'Deletion limit hit; try: rustash run --dry-run' >&2
    case '*'
        echo "rustash exited with code $code" >&2
end
exit $code`;
  if (a.shell === 'pwsh') return `# Rustash: mirror ${what}
${a.output === 'json' ? `$result = & rustash ${args} | ConvertFrom-Json
$result.targets | Where-Object status -ne 'ok' | Format-Table source, target, status, error` : a.output === 'ndjson' ? `& rustash ${args} | ForEach-Object { $_ | ConvertFrom-Json } |
    Where-Object event -eq 'target_done'` : `& rustash ${args}`}
switch ($LASTEXITCODE) {
    0 { Write-Host 'Backup complete.' -ForegroundColor Green }
    3 { Write-Warning 'Sign-in needed: open Rustash > Accounts, or run "rustash auth status".' }
    4 { Write-Warning 'A backup is already running.' }
    5 { Write-Warning 'Deletion limit hit. Review with --dry-run.' }
    default { Write-Error "Rustash exited with code $LASTEXITCODE" }
}
exit $LASTEXITCODE`;
  return `@echo off
rem Rustash: mirror ${what}
rustash.exe ${args}
set code=%ERRORLEVEL%
if %code%==0 echo Backup complete.
if %code%==3 echo Sign-in needed: rustash auth status 1>&2
if %code%==4 echo A backup is already running. 1>&2
if %code%==5 echo Deletion limit hit; review with: rustash run --dry-run 1>&2
exit /b %code%`;
}

/* Fake CLI output. Lines are HTML strings or progress-bar objects (animated by Replay). */
function termLines() {
  const a = ui.auto;
  const srcs = (a.target === 'all' ? included() : a.target === 'every' ? S.sources : [getSource(a.target)]).filter((s) => destCount(s));
  const prompt = a.shell === 'pwsh' ? 'PS&gt;' : a.shell === 'cmd' ? 'C:\\&gt;' : '$';
  const lines = [`<span class="dim">${prompt}</span> rustash ${esc(cliArgs())}`];
  const interactive = a.tty && a.output === 'human';
  const limit = S.settings.threshold;
  const results = srcs.map((s) => {
    const plan = planFor(s);
    const risky = !a.dry && !a.force && plan.del > limit;
    const tg = targetsFor(s).map((t) => ({ ...t, ok: acctOk(t.k) }));
    return { s, plan, risky, blocked: risky && !interactive, tg, failed: !a.dry && tg.some((t) => !t.ok) };
  });
  const askN = interactive ? results.filter((r) => r.risky).reduce((n, r) => n + r.plan.del, 0) : 0;
  // priority: 2 > 3 > 5 > 1 > 4 > 6 > 0 (target failures here are sign-in problems → 3)
  const code = a.dry ? 0 : results.some((r) => r.failed) ? 3 : results.some((r) => r.blocked) ? 5 : 0;
  const nOk = results.reduce((n, r) => n + r.tg.filter((t) => t.ok || a.dry).length, 0);
  const nSkip = results.filter((r) => r.blocked).length;
  const nFail = results.reduce((n, r) => n + (r.failed ? r.tg.filter((t) => !t.ok).length : 0), 0);
  const files = results.reduce((n, r) => n + r.plan.add + r.plan.upd + (r.blocked ? 0 : r.plan.del), 0);
  const tot = results.reduce((n, r) => n + r.plan.bytes, 0);
  if (!srcs.length) { lines.push('<span class="y">No sources to run. Switch on “Run all” for at least one source, or pass --source.</span>', '', '<span class="dim">exit code</span> <span class="r">2</span>'); return lines; }
  if (a.output !== 'human') {
    const tgts = [];
    results.forEach((r) => r.tg.forEach((t) => tgts.push({
      source: r.s.name, target: t.sub, kind: t.k,
      status: t.ok || a.dry ? 'ok' : 'failed',
      copied: r.plan.add, updated: r.plan.upd, trashed: r.blocked ? 0 : r.plan.del, bytes: Math.round(r.plan.bytes),
      ...(r.blocked ? { deletions: 'skipped_over_limit' } : {}), ...(t.ok || a.dry ? {} : { error: t.k === 'icloud' ? 'reverify_needed' : 'auth_expired' }),
    })));
    const color = (l) => esc(l).replace(/(&quot;[^&]*&quot;)(:)/g, '<span class="c">$1</span>$2').replace(/: (&quot;[^&]*&quot;)/g, ': <span class="g">$1</span>').replace(/: (\d+|true|false)/g, ': <span class="y">$1</span>');
    if (a.output === 'json') {
      const obj = { version: '0.1.0', dry_run: a.dry, exit_code: code, summary: { ok: nOk, deletions_skipped: nSkip, failed: nFail, files, bytes: Math.round(tot) }, targets: tgts };
      JSON.stringify(obj, null, 2).split('\n').forEach((l) => lines.push(color(l)));
    } else {
      lines.push(color(JSON.stringify({ event: 'run_started', sources: srcs.length, dry_run: a.dry })));
      tgts.forEach((t) => lines.push(color(JSON.stringify(Object.assign({ event: 'target_done' }, t)))));
      lines.push(color(JSON.stringify({ event: 'run_finished', exit_code: code, ok: nOk, deletions_skipped: nSkip, failed: nFail })));
    }
    lines.push('', `<span class="dim">exit code</span> <span class="${code ? 'r' : 'g'}">${code}</span>`);
    return lines;
  }
  if (!a.quiet) {
    lines.push(`<span class="w">Rustash 0.1.0</span> · ${srcs.length} source${srcs.length > 1 ? 's' : ''} · vault: ${S.vault.keychain ? `<span class="g">${KEYCHAIN_SHORT()} ✔</span>` : '<span class="y">passphrase (RUSTASH_PASSPHRASE_COMMAND)</span>'}${a.dry ? ' · <span class="y">DRY RUN, nothing will be changed</span>' : ''}`, '');
  }
  if (askN) {
    lines.push(`<span class="y">⚠ Deletion limit: this run would delete ${fmt(askN)} files (limit ${fmt(limit)})</span>`);
    lines.push(`<span class="c">?</span> <span class="w">Proceed with ${fmt(askN)} deletions?</span> <span class="dim">[y/N]</span> y`);
    lines.push('<span class="dim">  ok, all remaining deletions in this run will proceed</span>', '');
  }
  for (const r of results) {
    if (!a.quiet) {
      lines.push(`<span class="w">▸ ${esc(r.s.name)}</span>  <span class="dim">${esc(PP(r.s.path))}</span>`);
      lines.push(`  <span class="dim">scanned ${fmt(r.s.files)} files (${bytes(r.s.bytes)}) · ${fmt(r.s.files * 0.08)} excluded</span>`);
    }
    if (r.blocked) {
      lines.push(`  <span class="y">⚠ ${fmt(r.plan.del)} deletions exceed the limit (${fmt(limit)}) and there is no terminal to ask: deletions skipped, copies continue</span>`);
      lines.push(`  <span class="dim">  review with --dry-run, then re-run with --force-deletes (or --yes)</span>`);
    }
    const delN = r.blocked ? 0 : r.plan.del;
    for (const t of r.tg) {
      const ok = t.ok || a.dry;
      if (a.quiet && ok) continue;
      const label = `→ ${(t.k === 'local' ? 'Local' : DEST[t.k].short)}`.padEnd(15);
      const fail = t.k === 'icloud' ? '✖ re-verify needed: run `rustash auth login icloud`' : `✖ sign-in expired: run \`rustash auth login ${t.k}\``;
      if (a.noProgress || !a.tty) {
        lines.push(`  ${label}${ok ? `<span class="g">✔</span> ${fmt(r.plan.add)} copied · ${fmt(r.plan.upd)} updated · ${fmt(delN)} trashed` : `<span class="r">${fail}</span>`}`);
        continue;
      }
      lines.push({ bar: true, label, to: ok ? 100 : 34, ok,
        tail: ok ? `<span class="g">✔</span> <span class="g">${a.dry ? 'would ' : ''}+${fmt(r.plan.add)}</span> <span class="b">~${fmt(r.plan.upd)}</span> <span class="r">−${fmt(delN)}</span>` : `<span class="r">${fail}</span>` });
    }
    if (!a.quiet) lines.push('');
  }
  if (!a.quiet) {
    lines.push(`<span class="dim">  ${'SOURCE'.padEnd(13)}${'COPIED'.padStart(7)}${'UPDATED'.padStart(9)}${'TRASHED'.padStart(9)}${'SIZE'.padStart(10)}  STATUS</span>`);
    for (const r of results) {
      const st = r.failed ? `<span class="r">✖ ${r.tg.filter((t) => !t.ok).length}/${r.tg.length} failed</span>` : r.blocked ? '<span class="y">⚠ deletes skipped</span>' : r.failed ? `<span class="r">✖ ${r.tg.filter((t) => !t.ok).length}/${r.tg.length} failed</span>` : '<span class="g">✔ ok</span>';
      lines.push(`  ${esc(r.s.name.slice(0, 12)).padEnd(13)}${fmt(r.plan.add).padStart(7)}${fmt(r.plan.upd).padStart(9)}${(r.blocked ? '0' : fmt(r.plan.del)).padStart(9)}${bytes(r.plan.bytes).padStart(10)}  ${st}`);
    }
    lines.push('');
  }
  lines.push(`<span class="w">Summary</span>  <span class="g">✔ ${nOk} ok</span>   <span class="y">⚠ ${nSkip} with deletions skipped</span>   <span class="${nFail ? 'r' : 'dim'}">✖ ${nFail} failed</span>   ${fmt(files)} files · ${bytes(tot)} · 6m41s`);
  lines.push(`<span class="dim">exit code</span> <span class="${code ? 'r' : 'g'}">${code}</span>`);
  return lines;
}
function barLine(l, pct) {
  const n = Math.round((pct / 100) * 24);
  return `  ${l.label}<span class="${l.ok ? 'g' : 'r'}">${'█'.repeat(n)}</span><span class="dim">${'░'.repeat(24 - n)}</span> ${String(Math.round(pct)).padStart(3)}%  ${pct >= l.to ? l.tail : ''}`;
}
function termHTML(lines, upto, partial) {
  return lines.slice(0, upto).map((l, i) => (typeof l === 'string' ? l : barLine(l, i === upto - 1 && partial != null ? partial : l.to))).join('\n');
}
let replayTimer = null;
function replayTerm() {
  clearInterval(replayTimer);
  const lines = termLines();
  let i = 1, p = 0;
  if (!$('#term-out')) return;
  replayTimer = setInterval(() => {
    const el = $('#term-out');
    if (!el) { clearInterval(replayTimer); return; }
    const cur = lines[i - 1];
    if (cur && typeof cur !== 'string' && p < cur.to) { p = Math.min(cur.to, p + 9); el.innerHTML = termHTML(lines, i, p) + '\n<span class="cursor"></span>'; return; }
    if (i >= lines.length) { clearInterval(replayTimer); el.innerHTML = termHTML(lines, lines.length); return; }
    i++; p = 0;
    el.innerHTML = termHTML(lines, i, typeof lines[i - 1] === 'string' ? null : 0) + '\n<span class="cursor"></span>';
    el.scrollTop = el.scrollHeight;
  }, 70);
}

function viewAutomation() {
  const a = ui.auto;
  const opt = (k, flag, desc) => `<label class="check" data-tip="${esc(desc)}"><input type="checkbox" data-change="auto-opt" data-k="${k}" ${a[k] ? 'checked' : ''}> <code>${flag}</code></label>`;
  const nInc = included().length;
  return `<div class="page">
    <div class="page-head"><div><h1>Automation</h1><p>Run your backups from ${ui.platform === 'win' ? 'PowerShell' : 'bash or fish'} without opening the app. Scripts use the same sources and settings as this window.</p></div></div>
    ${S.vault.keychain ? '' : `<div class="banner warn" style="margin-bottom:16px">${icon('key', 16)}<div class="grow"><b>Scripts need the vault key</b>Turn on “Unlock automatically with ${KEYCHAIN_SHORT()}” in Accounts, or pass <code>--passphrase-command "…"</code> / set <code>RUSTASH_PASSPHRASE_COMMAND</code>. Otherwise cloud destinations fail with exit code 3.</div><button class="btn sm" data-action="go" data-view="accounts">Open Accounts</button></div>`}

    <div class="card" style="margin-bottom:16px">
      <div class="card-head"><h2>Script builder</h2></div>
      <div class="card-body stack">
        <div class="row wrap">
          <div class="seg" role="group" aria-label="Shell">${SHELLS.map(([k, l]) => `<button data-action="auto-shell" data-v="${k}" aria-pressed="${a.shell === k}">${l}</button>`).join('')}</div>
          <span class="grow"></span>
          <label class="label" for="auto-target">Run</label>
          <select class="select" id="auto-target" style="width:240px" data-change="auto-target"><option value="all">Sources in “Run all” (${nInc})</option><option value="every" ${a.target === 'every' ? 'selected' : ''}>All sources, ignore switch (${S.sources.length}) · --all-sources</option>${S.sources.map((s) => `<option value="${s.id}" ${a.target === s.id ? 'selected' : ''}>Only “${esc(s.name)}”</option>`).join('')}</select>
        </div>
        <div class="row wrap" style="gap:18px">
          <div class="row"><span class="label">--output</span><div class="seg" role="group" aria-label="Output format">${[['human', 'human'], ['json', 'json'], ['ndjson', 'ndjson']].map(([k, l]) => `<button data-action="auto-output" data-v="${k}" aria-pressed="${a.output === k}">${l}</button>`).join('')}</div></div>
          ${opt('dry', '--dry-run', 'Show what would change, change nothing')}
          ${opt('quiet', '--quiet', 'Only print errors and the final line')}
          ${opt('noProgress', '--no-progress', 'No progress bars (automatic when output is not a terminal)')}
          ${opt('verbose', '--verbose', 'More detail; diagnostics go to stderr')}
          ${opt('force', '--force-deletes', 'Alias: --yes. Answers yes to the deletion-limit question. Without it, unattended scripts skip deletions for over-limit sources (copies still run, exit code 5)')}<span class="muted small">alias <code>--yes</code></span>
        </div>
        <div class="term code-block"><div class="term-bar">${icon('file', 12)} ${{ bash: 'backup.sh', fish: 'backup.fish', pwsh: 'Backup.ps1', cmd: 'backup.cmd' }[a.shell]}<span class="grow"></span>
          <button class="btn sm" data-action="copy-snippet">${icon('copy', 12)} Copy</button></div>
          <div class="term-body" id="snippet">${esc(snippet())}</div></div>
        <div class="row small muted">One-liner: <code class="grow ellipsis" style="display:block">${esc((a.shell === 'cmd' ? 'rustash.exe ' : 'rustash ') + cliArgs())}</code>
          <button class="btn sm ghost" data-action="copy-oneliner">${icon('copy', 12)} Copy</button></div>
      </div>
    </div>

    <div class="card" style="margin-bottom:16px">
      <div class="card-head"><h2>Output preview</h2>
        <div class="seg" role="group" aria-label="Preview as" style="margin-left:8px">${[[true, 'In a terminal'], [false, 'Unattended script']].map(([v, l]) => `<button data-action="auto-tty" data-v="${v}" aria-pressed="${a.tty === v}">${l}</button>`).join('')}</div>
        <button class="btn sm" style="margin-left:auto" data-action="replay">${icon('play', 11)} Replay</button></div>
      <div class="card-body stack-sm">
        <p class="muted small" style="margin:0">${icon('info', 12)} Over the deletion limit (${fmt(S.settings.threshold)}), a terminal asks once: <code>Proceed? [y/N]</code>. With no terminal to ask (scheduled or piped), deletions are skipped for those sources (copies still run) and the exit code is 5, unless you pass <code>--force-deletes</code> (alias <code>--yes</code>).</p>
        <div class="term"><div class="term-bar">${icon('terminal', 12)} <span>${{ bash: 'bash', fish: 'fish', pwsh: 'PowerShell 7', cmd: 'Command Prompt' }[a.shell]}</span></div>
        <div class="term-body" id="term-out">${termHTML(termLines(), termLines().length)}</div></div></div>
    </div>

    <div class="card">
      <div class="card-head"><h2>Exit codes</h2><span class="muted small">Stable, so scripts can branch on them</span></div>
      <table class="table"><tbody>
        ${EXIT_CODES.map(([c, d]) => `<tr><td class="mono" style="width:60px"><b>${c}</b></td><td>${d}</td></tr>`).join('')}
      </tbody></table>
      <div class="card-body small muted" style="border-top:1px solid var(--border)">When several apply, the highest priority wins: 2 &gt; 3 &gt; 5 &gt; 1 &gt; 4 &gt; 6 &gt; 0.<br>Other commands: <code>rustash preview --source …</code>, <code>rustash list</code>, <code>rustash status</code>, <code>rustash history</code>, <code>rustash doctor</code>, <code>rustash auth login &lt;account&gt;</code>, <code>rustash config path</code>, <code>rustash completions ${ui.platform === 'win' ? 'powershell' : 'fish'}</code>.</div>
    </div>
  </div>`;
}

/* ---------- view: settings ---------- */
function viewSettings() {
  const st = S.settings;
  const sw = (k, label, desc) => `<div class="set-row"><div class="txt"><div class="t">${label}</div>${desc ? `<div class="d">${desc}</div>` : ''}</div>
    <label class="switch"><input type="checkbox" data-change="setting-bool" data-k="${k}" ${st[k] ? 'checked' : ''} aria-label="${esc(label)}"><span></span></label></div>`;
  return `<div class="page">
    <div class="page-head"><div><h1>Settings</h1><p>Defaults for every source. Individual sources can override mirror behaviour.</p></div></div>

    <div class="section-title" style="margin-top:0"><h2>Appearance</h2></div>
    <div class="card">
      <div class="set-row"><div class="txt"><div class="t">Theme</div><div class="d">System follows your ${ui.platform === 'win' ? 'Windows' : 'desktop'} light/dark setting.</div></div>
        <div class="seg" role="group" aria-label="Theme">${[['light', 'Light', 'sun'], ['dark', 'Dark', 'moon'], ['system', 'System', 'monitor']].map(([k, l, ic]) => `<button data-action="theme" data-v="${k}" aria-pressed="${st.theme === k}">${icon(ic, 14)} ${l}</button>`).join('')}</div></div>
    </div>

    <div class="section-title"><h2>Cloud providers</h2><span class="muted">Turned-off providers are hidden everywhere in the app</span></div>
    <div class="card">${providerRows(false)}</div>

    <div class="section-title"><h2>Mirror behaviour</h2><button class="help" data-tip="A one-way mirror makes each destination identical to the source. These settings decide how careful Rustash is when that means removing files." aria-label="About mirror behaviour">?</button></div>
    <div class="card">
      <div class="set-row"><div class="txt"><div class="t">${icon('shield', 14)} Deletion limit</div><div class="d">If a run would delete more files than this, Rustash asks once. After you confirm, the rest of that run's deletions go ahead.</div></div>
        <input class="input w-num" type="number" min="0" step="50" id="set-threshold" data-change="setting-num" data-k="threshold" value="${st.threshold}" aria-label="Deletion limit (files)"><span class="muted small">files</span></div>
      <div class="set-row" style="align-items:flex-start"><div class="txt"><div class="t">When a file is removed from the source</div><div class="d">What happens to its copy on each destination.</div>
        <div class="radio-cards" role="radiogroup" style="margin-top:10px;grid-template-columns:1fr 1fr">
          ${[['trash', 'Move to trash folder', `<code>.rustash-trash</code> on the destination, kept ${st.trashDays} days`], ['delete', 'Delete permanently', 'Exact mirror, no safety net']].map(([k, t, d]) => `<button class="radio-card" role="radio" aria-checked="${st.deleted === k}" data-action="setting-set" data-k="deleted" data-v="${k}"><span class="t">${t}${k === 'trash' ? ' <span class="pill accent plain" style="height:18px">Recommended</span>' : ''}</span><span class="d">${d}</span></button>`).join('')}
        </div>
        ${st.deleted === 'trash' ? `<div class="row small" style="margin-top:10px">Keep trashed files for <input class="input sm w-num" type="number" min="1" data-change="setting-num" data-k="trashDays" value="${st.trashDays}" style="width:64px" aria-label="Days"> days</div>` : ''}
        ${st.deleted === 'delete' ? `<div class="banner warn small" style="margin-top:10px">${icon('alert', 14)}<div class="grow">Accidental deletions in a source will be mirrored permanently on the next run.</div></div>` : ''}
      </div></div>
      <div class="set-row"><div class="txt"><div class="t">Verify copies with checksums</div><div class="d">Slower, but catches silent corruption. Off: compare size + modified time.</div></div>
        <select class="select sm" style="width:140px" data-change="setting-val" data-k="algo" ${st.checksum ? '' : 'disabled'} aria-label="Algorithm">${[['blake3', 'BLAKE3'], ['sha256', 'SHA-256'], ['xxh3', 'xxHash3']].map(([k, l]) => `<option value="${k}" ${st.algo === k ? 'selected' : ''}>${l}</option>`).join('')}</select>
        <label class="switch"><input type="checkbox" data-change="setting-bool" data-k="checksum" ${st.checksum ? 'checked' : ''} aria-label="Verify with checksums"><span></span></label></div>
      <div class="set-row"><div class="txt"><div class="t">Parallel transfers</div><div class="d">Files copied at once per destination.</div></div>
        <input type="range" min="1" max="16" value="${st.concurrency}" data-input="setting-range" data-k="concurrency" id="conc" aria-label="Parallel transfers" style="width:160px;accent-color:var(--accent)"><b class="num" id="conc-val" style="width:24px;text-align:right">${st.concurrency}</b></div>
      <div class="set-row"><div class="txt"><div class="t">Cloud upload limit</div><div class="d">0 = unlimited.</div></div>
        <input class="input w-num" type="number" min="0" data-change="setting-num" data-k="bandwidth" value="${st.bandwidth}" aria-label="MB/s"><span class="muted small">MB/s</span></div>
      ${sw('preserve', 'Preserve timestamps and permissions', 'Where the destination supports it (cloud drives keep modified time only).')}
    </div>

    <div class="section-title"><h2>Notifications</h2></div>
    <div class="card">
      ${sw('notifyFail', 'When a run fails or has warnings')}
      ${sw('notifySuccess', 'When a run succeeds')}
      ${sw('notifyNative', 'Use system notifications', 'Off: only shown inside the app.')}
    </div>

    <div class="section-title"><h2>Configuration</h2></div>
    <div class="card">
      <div class="set-row"><div class="txt"><div class="t">Config file</div><div class="d mono">${esc(CONFIG_PATH())}</div></div>
        <button class="btn sm" data-action="view-config">${icon('eye', 13)} View</button>
        <button class="btn sm" data-action="toast" data-msg="Would open the config folder (mock)">${icon('ext', 13)} Open folder</button></div>
      <div class="set-row"><div class="txt"><div class="t">Import / export</div><div class="d">Share sources and settings with another computer or person. Sign-ins are never exported.</div></div>
        <button class="btn sm" data-action="import-config">${icon('upload', 13)} Import…</button>
        <button class="btn sm" data-action="toast" data-msg="Exported rustash-config.toml (mock)">${icon('download', 13)} Export…</button></div>
      <div class="set-row"><div class="txt"><div class="t">Logs</div><div class="d">Kept 90 days.</div></div>
        <button class="btn sm" data-action="toast" data-msg="Would open the logs folder (mock)">Open logs folder</button></div>
    </div>

    <div class="section-title"><h2>About</h2></div>
    <div class="card">
      <div class="card-pad row">
        <div class="brand-mark" style="width:44px;height:44px;border-radius:12px">${icon('logo', 24)}</div>
        <div class="grow"><b>Rustash</b> 0.1.0 <span class="muted">(UI mockup)</span><div class="muted small">One-way mirror backups for Windows and Linux. Built with Rust + Tauri.</div>
          <div class="muted small" style="margin-top:2px">Cloud transfers powered by rclone.</div></div>
        <button class="btn sm" data-action="toast" data-msg="You're up to date (mock)">Check for updates</button>
        <button class="btn sm ghost" data-action="toast" data-msg="Would show open-source licenses (mock)">Licenses</button>
      </div>
      ${sw('updates', 'Check for updates automatically')}
    </div>
  </div>`;
}

function configToml() {
  const st = S.settings, q = (s) => JSON.stringify(s);
  const out = [`# ${CONFIG_PATH()}`, '# Generated by Rustash. Sign-ins live in vault.bin, never here.', '', '[settings]',
    `theme = ${q(st.theme)}`, `deletion_limit = ${st.threshold}  # ask once per run above this`,
    `on_delete = ${q(st.deleted)}  # trash | delete`, `trash_days = ${st.trashDays}`, `verify = ${st.checksum ? q(st.algo) : 'false'}`,
    `concurrency = ${st.concurrency}`, `upload_limit_mbps = ${st.bandwidth}`, '', '[providers]',
    ...CLOUD.map((k) => `${k} = ${!!st.providers[k]}`)];
  for (const s of S.sources) {
    out.push('', '[[source]]', `name = ${q(s.name)}`, `path = ${q(PP(s.path))}`, `include_in_run_all = ${s.enabled}`);
    if (s.dests.local.on) out.push(`dest.local = ${q(s.dests.local.folders.map(PP))}`);
    for (const k of CLOUD) if (s.dests[k].on) out.push(`dest.${k} = { folder = ${q(s.dests[k].folder)} }${provOn(k) ? '' : '  # provider disabled: skipped'}`);
    const ex = s.excl;
    out.push(`exclude.presets = ${q(ex.presets)}`);
    if (ex.exts.length) out.push(`exclude.extensions = ${q(ex.exts)}`);
    const paths = ex.rules.filter((r) => r.kind === 'path').map((r) => r.v).concat(ex.unchecked);
    const globs = ex.rules.filter((r) => r.kind === 'glob').map((r) => r.v);
    if (paths.length) out.push(`exclude.paths = ${q(paths)}`);
    if (globs.length) out.push(`exclude.globs = ${q(globs)}`);
    if (ex.skipHidden) out.push('exclude.hidden = true');
    if (ex.maxSize.on) out.push(`exclude.larger_than = "${ex.maxSize.val}${ex.maxSize.unit}"`);
  }
  return out.join('\n');
}

/* ---------- mockup notes panel ---------- */
function renderNotes() {
  const p = $('#notes-panel');
  p.hidden = !ui.notesOpen;
  $('#notes-fab').setAttribute('aria-expanded', ui.notesOpen);
  $('#notes-fab').textContent = ui.notesOpen ? 'Close notes' : 'Mockup notes';
  if (!ui.notesOpen) return;
  const j = (act, label, extra = '') => `<button class="nl" data-action="${act}" ${extra}>${label}</button>`;
  p.innerHTML = `
    <h3>What this is</h3>
    <p style="margin:0">A clickable, <b>non-functional</b> mockup of Rustash for Windows and Linux. All data is fake and lives in memory. Refreshing resets it. Nothing touches disk or network.</p>
    <h3>Screens to review</h3>
    <ul>
      <li>${j('notes-empty', 'First run')}: welcome → cloud providers → first folder</li>
      <li>${j('go', 'Dashboard', 'data-view="dashboard"')}: “Run all” switch per source, Run all (n)</li>
      <li>${j('edit', 'Source editor', 'data-id="s1"')}: General, Destinations, Exclusions</li>
      <li>${j('notes-excl', 'Exclusions + live preview')}</li>
      <li>${j('add-source', 'New source')}: try turning every destination off</li>
      <li>${j('run', 'Run “Projects”', 'data-id="s2"')} → deletion limit asks once</li>
      <li>${j('run', 'Run “Photos”', 'data-id="s3"')} → OneDrive fails mid-run</li>
      <li>${j('dry', 'Dry-run preview', 'data-id="s2"')}</li>
      <li>${j('go', 'History', 'data-view="history"')}: filter, expand a row for the log</li>
      <li>${j('go', 'Accounts', 'data-view="accounts"')}: sign-in, iCloud re-verify, vault</li>
      <li>${j('go', 'Automation', 'data-view="automation"')}: scripts + terminal preview</li>
      <li>${j('go', 'Settings', 'data-view="settings"')}: theme, cloud providers, deletion limit</li>
    </ul>
    <h3>Simulate</h3>
    <div>
      <button class="nbtn" data-action="notes-empty">First run</button>
      <button class="nbtn" data-action="notes-reset">Restore sample data</button>
      <button class="nbtn" data-action="notes-reverify">iCloud needs re-verify</button>
      <button class="nbtn" data-action="notes-expire">Expire Google sign-in</button>
      <button class="nbtn" data-action="vault-chip">${S.vault.locked ? 'Unlock' : 'Lock'} vault</button>
    </div>
    <div style="margin-top:6px">Window frame:
      ${[['win', 'Windows'], ['linux', 'Linux']].map(([k, l]) => `<button class="nbtn" data-action="platform" data-v="${k}" aria-pressed="${ui.platform === k}">${l}</button>`).join('')}</div>
    <p style="margin:8px 0 0">Tip: turn a provider off in Settings → Cloud providers and watch it disappear everywhere.</p>
    <h3>Intentionally fake</h3>
    <ul>
      <li>Folder pickers (real app: native dialog)</li>
      <li>Sign-in flows, 2FA, quotas</li>
      <li>File counts, preview sample, run progress, logs, CLI output</li>
      <li>Copy uses the clipboard; export / import / open buttons only show a toast</li>
    </ul>
    <h3>Keyboard</h3>
    <p style="margin:0">Tab through everything. <kbd>Esc</kbd> closes dialogs and menus. <kbd>Enter</kbd> adds chips and rules.</p>`;
}

/* ---------- folder picker (fake native dialog) ---------- */
const FP = {
  source: ['~/Documents', '~/Desktop', '~/Pictures', '~/Music', '~/dev', '~/Games/Saves', '~/Videos/Projects'],
  local: ['/mnt/archive/Rustash', '/mnt/archive/Rustash/Documents', '/run/media/athy/T7/Backups', '/mnt/nas/backup', '~/Backups'],
  rule: ['Archive', 'Archive/2019', 'Archive/Old Scans', 'Clients/Globex/app', 'Photos/export', 'Projects/website/dist', 'Finance/receipts'],
};
function openFolderPicker(kind) {
  const opts = FP[kind];
  openModal({
    title: kind === 'rule' ? 'Choose a file or folder to exclude' : 'Choose folder', size: 'lg', state: { sel: '' },
    body: () => `<p class="muted small" style="margin-top:0">${icon('info', 13)} In the real app this is the native ${ui.platform === 'win' ? 'Windows' : 'GTK/KDE'} folder dialog.</p>
      <div class="folder-picker"><div class="fp-bar">${icon('folder', 14)} ${kind === 'rule' ? esc(PP(ui.draft.path || '~/Documents')) : kind === 'local' ? 'Drives &amp; folders' : 'Home'}</div>
        <div class="fp-list" role="listbox">${opts.map((o, i) => `<button class="fp-item" role="option" id="fp-${i}" aria-selected="${MODAL && MODAL.state.sel === o}" data-action="fp-select" data-v="${esc(o)}">${icon(kind === 'local' && !o.startsWith('~') ? 'hdd' : 'folder', 16)}<span class="mono">${esc(kind === 'rule' ? (ui.platform === 'win' ? o.replace(/\//g, '\\') : o) : PP(o))}</span></button>`).join('')}</div></div>`,
    foot: () => `<span class="left">${MODAL.state.sel ? `<span class="mono">${esc(kind === 'rule' ? MODAL.state.sel : PP(MODAL.state.sel))}</span>` : 'Nothing selected'}</span>
      <button class="btn" data-action="close-modal">Cancel</button><button class="btn primary" data-action="fp-ok" ${MODAL.state.sel ? '' : 'disabled'}>Select</button>`,
    kind,
  });
}

/* ---------- router & render ---------- */
const VIEWS = { dashboard: viewDashboard, editor: viewEditor, activity: viewActivity, history: viewHistory, accounts: viewAccounts, automation: viewAutomation, settings: viewSettings };
function restoreFocus(id) {
  if (!id) return;
  const el = document.getElementById(id);
  if (!el) return;
  el.focus({ preventScroll: true });
  try { if (el.value != null && el.setSelectionRange && /text|password|search|^$/.test(el.type)) el.setSelectionRange(el.value.length, el.value.length); } catch (e) { /* number inputs etc. */ }
}
function render() {
  const active = document.activeElement && !MODAL ? document.activeElement.id : null;
  renderSidebar();
  const main = $('#main');
  const st = main.scrollTop;
  main.innerHTML = VIEWS[ui.view]();
  main.scrollTop = st;
  renderNotes();
  restoreFocus(active);
}
function go(view) {
  clearInterval(replayTimer);
  ui.view = view; ui.menu = null;
  render();
  $('#main').scrollTop = 0;
  $('#main').focus({ preventScroll: true });
}
function startEdit(s) {
  ui.draft = s ? clone(s) : newSource();
  ui.draftNew = !s;
  ui.etab = 'general';
  go('editor');
  if (!s) { const f = $('#f-name'); if (f) f.focus(); }
}
function setPath(obj, path, val) {
  const ks = path.split('.');
  let o = obj;
  for (let i = 0; i < ks.length - 1; i++) o = o[ks[i]];
  o[ks[ks.length - 1]] = val;
}
const getPath = (obj, path) => path.split('.').reduce((o, k) => o[k], obj);
function normExt(v) { return v.trim().replace(/^\*?\./, '').toLowerCase(); }
function addRule() {
  const inp = $('#rule-input');
  const v = inp && inp.value.trim();
  if (!v) return;
  const ex = ui.draft.excl;
  if (!ex.rules.some((r) => r.v === v && r.kind === ui.ruleKind)) ex.rules.push({ kind: ui.ruleKind, v });
  render(); restoreFocus('rule-input');
}

/* ---------- click actions ---------- */
const A = {
  go: (el) => go(el.dataset.view),
  'toggle-notes': () => { ui.notesOpen = !ui.notesOpen; renderNotes(); },
  'modal-backdrop': (el, e) => { if (e.target === el) closeModal(); },
  'close-modal': () => closeModal(),
  'modal-ok': () => MODAL.ok(),
  toast: (el) => toast(el.dataset.msg, 'info'),

  'add-source': () => startEdit(null),
  edit: (el) => startEdit(getSource(el.dataset.id)),
  run: (el) => { closeModal(); requestRun([el.dataset.id], false); },
  dry: (el) => requestRun([el.dataset.id], true),
  'run-all': () => { const ids = included().map((s) => s.id); if (!ids.length) { toast('No sources are included in “Run all”', 'warn'); return; } requestRun(ids, false); },
  'dry-all': () => { const ids = included().map((s) => s.id); if (!ids.length) { toast('No sources are included in “Run all”', 'warn'); return; } requestRun(ids, true); },
  menu: (el) => { ui.menu = ui.menu === el.dataset.id ? null : el.dataset.id; render(); const m = $('.menu button'); if (m) m.focus(); },
  duplicate: (el) => { const s = clone(getSource(el.dataset.id)); s.id = uid(); s.name += ' (copy)'; s.last = null; s.pendingDeletes = 0; S.sources.push(s); render(); toast(`Duplicated as “${s.name}”`); },
  'src-history': (el) => { ui.hist.src = el.dataset.id; go('history'); },
  'copy-cli': (el) => copyText(`rustash run --source "${getSource(el.dataset.id).name}"`, 'CLI command copied'),
  reveal: (el) => toast(`Would open ${getSource(el.dataset.id).path} in the file manager (mock)`, 'info'),
  'delete-source': (el) => {
    const s = getSource(el.dataset.id);
    confirmModal({ title: `Delete “${esc(s.name)}”?`, danger: true, ok: 'Delete source',
      text: `Rustash will stop mirroring <code>${esc(s.path)}</code>. <b>Files already on the destinations are kept</b> — delete them yourself if you no longer need them. History for this source is kept.`,
      onOk: () => { S.sources = S.sources.filter((x) => x.id !== s.id); render(); toast(`Deleted “${s.name}”`); } });
  },
  'import-config': () => {
    confirmModal({ title: 'Import configuration', ok: 'Import (mock)', text: 'In the real app a file dialog opens to choose a <code>config.toml</code>. Sources with the same name are replaced; credentials are never imported.',
      onOk: () => { if (!S.sources.length) { const fresh = seed(); S.sources = fresh.sources; } render(); toast('Imported 4 sources (mock)'); } });
  },

  /* editor */
  etab: (el) => { ui.etab = el.dataset.tab; render(); restoreFocus('tab-' + ui.etab); },
  'cancel-edit': () => { ui.draft = null; go('dashboard'); },
  'save-source': () => {
    const d = ui.draft;
    if (validate(d).errors.length) return;
    const i = S.sources.findIndex((s) => s.id === d.id);
    if (i >= 0) S.sources[i] = d; else S.sources.push(d);
    ui.draft = null;
    go('dashboard');
    toast(i >= 0 ? `Saved “${d.name}”` : `Created “${d.name}” — run a dry run first to check it`);
  },
  'pick-folder': (el) => openFolderPicker(el.dataset.for),
  'fp-select': (el) => { MODAL.state.sel = el.dataset.v; renderModal(); },
  'fp-ok': () => {
    const v = MODAL.state.sel, kind = MODAL.kind, d = ui.draft;
    closeModal();
    if (kind === 'source') {
      d.path = v;
      if (!d.name) d.name = base(v).replace(/^~$/, 'Home');
      d.files = Math.round(rand(2000, 90000)); d.bytes = rand(1e9, 60e9);
    } else if (kind === 'local') {
      if (!d.dests.local.folders.includes(v)) d.dests.local.folders.push(v);
      d.dests.local.on = true;
    } else {
      ui.ruleKind = 'path';
      if (!d.excl.rules.some((r) => r.v === v)) d.excl.rules.push({ kind: 'path', v });
    }
    render();
  },
  'rm-local': (el) => { ui.draft.dests.local.folders.splice(+el.dataset.i, 1); render(); },
  'toggle-dest': (el) => { const k = el.dataset.k; ui.draft.dests[k].on = !ui.draft.dests[k].on; render(); restoreFocus('dc-' + k); },
  'draft-set': (el) => { setPath(ui.draft, el.dataset.path, el.dataset.v); render(); },
  'toggle-preset': (el) => { const p = ui.draft.excl.presets, v = el.dataset.v; const at = p.indexOf(v); if (at >= 0) p.splice(at, 1); else p.push(v); render(); restoreFocus('preset-' + v); },
  'focus-tag': (el, e) => { if (e.target === el) $('#ext-input').focus(); },
  'rm-ext': (el) => { ui.draft.excl.exts.splice(+el.dataset.i, 1); render(); restoreFocus('ext-input'); },
  'add-ext': (el) => { const ex = ui.draft.excl.exts; if (!ex.includes(el.dataset.v)) ex.push(el.dataset.v); render(); },
  'rule-kind': (el) => { ui.ruleKind = el.dataset.v; render(); restoreFocus('rule-input'); },
  'add-rule': () => addRule(),
  'rm-rule': (el) => { ui.draft.excl.rules.splice(+el.dataset.i, 1); render(); },
  'tree-twisty': (el) => { const p = el.dataset.path; if (ui.treeOpen.has(p)) ui.treeOpen.delete(p); else ui.treeOpen.add(p); render(); },
  'tree-all': () => { ui.draft.excl.unchecked = []; render(); },
  'pv-filter': (el) => { ui.pvFilter = el.dataset.v; render(); },
  rescan: () => { ui.draft.files = Math.round(ui.draft.files * rand(0.98, 1.02)) || 12000; render(); toast('Rescanned (mock)', 'info'); },

  /* runs */
  'cancel-run': () => confirmModal({ title: 'Cancel this run?', ok: 'Cancel run', danger: true, text: 'Files already copied stay on the destinations. The next run picks up where this one stopped.', onOk: cancelRun }),
  'limit-ok': () => { RUN.deletesOk = true; RUN.srcs.forEach((s) => { s.waiting = false; }); closeModal(); toast('Deletions confirmed for this run', 'info'); },
  'limit-stop': () => closeModal(),
  'limit-review': () => { const ids = RUN.srcs.filter((s) => s.risky).map((s) => s.id); closeModal(); openDryRun(ids.map(getSource).filter(Boolean)); },
  'onb-next': () => { ui.onbStep = Math.min(2, ui.onbStep + 1); render(); restoreFocus(ui.onbStep === 2 ? 'onb-add' : 'onb-next'); },
  'onb-back': () => { ui.onbStep = Math.max(0, ui.onbStep - 1); render(); },
  'onb-add': () => { startEdit(null); openFolderPicker('source'); },
  'auto-tty': (el) => { ui.auto.tty = el.dataset.v === 'true'; render(); },
  'notes-reverify': () => { S.settings.providers.icloud = true; S.accounts.icloud.status = 'expired'; render(); toast('iCloud now asks for re-verification', 'warn'); },
  'dry-to-run': () => { const srcs = MODAL.srcs; closeModal(); if (S.vault.locked && srcs.some(needsVault)) { openUnlock(() => startRun(srcs)); return; } startRun(srcs); },

  /* history */
  'hist-toggle': (el) => { const id = el.dataset.id, o = ui.hist.open; if (o.has(id)) o.delete(id); else o.add(id); render(); },
  'hist-status': (el) => { ui.hist.status = el.dataset.v; render(); },

  /* accounts & vault */
  connect: (el) => connectFlow(el.dataset.k),
  'icloud-next': () => { const st = MODAL.state; if (!st.user || !st.pw) { st.err = 'Enter your Apple ID and password.'; renderModal(); return; } st.err = ''; st.step = 1; renderModal(true); },
  'icloud-verify': () => { MODAL.state.step = 2; completeConnect('icloud', MODAL.state.user); renderModal(true); toast('iCloud Drive connected'); },
  'test-conn': (el) => toast(`${DEST[el.dataset.k].label} reachable · ${Math.round(rand(30, 140))} ms (mock)`, 'info'),
  disconnect: (el) => {
    const k = el.dataset.k;
    const users = S.sources.filter((s) => s.dests[k].on).map((s) => esc(s.name));
    confirmModal({ title: `Sign out of ${DEST[k].label}?`, danger: true, ok: 'Sign out',
      text: `The sign-in is removed from the vault.${users.length ? ` <b>${users.join(', ')}</b> will skip this destination until you sign in again.` : ''} Files already in ${DEST[k].label} are not touched.`,
      onOk: () => { S.accounts[k].status = 'disconnected'; render(); toast(`Signed out of ${DEST[k].label}`, 'info'); } });
  },
  'vault-chip': () => { if (S.vault.locked) openUnlock(); else { S.vault.locked = true; render(); toast('Vault locked', 'info'); } },
  lock: () => { S.vault.locked = true; render(); toast('Vault locked', 'info'); },
  unlock: () => openUnlock(),
  'unlock-go': () => {
    const st = MODAL.state;
    if (!st.pw) { st.err = 'Enter your recovery passphrase.'; renderModal(); return; }
    if (st.pw === 'wrong') { st.err = 'Incorrect password. 4 attempts left before a 30 s delay.'; st.pw = ''; renderModal(); return; }
    const after = MODAL.after;
    S.vault.locked = false; closeModal(); render(); toast('Vault unlocked');
    if (after) after();
  },
  'master-pw': () => openMasterPw(),
  'master-save': () => { S.vault.masterSet = true; closeModal(); render(); toast('Recovery passphrase saved'); },

  /* automation */
  'auto-output': (el) => { ui.auto.output = el.dataset.v; render(); },
  'auto-shell': (el) => { ui.auto.shell = el.dataset.v; render(); },
  'copy-snippet': () => copyText(snippet(), 'Script copied'),
  'copy-oneliner': () => copyText('rustash ' + cliArgs(), 'Command copied'),
  replay: () => replayTerm(),

  /* settings */
  theme: (el) => { S.settings.theme = el.dataset.v; applyTheme(); render(); },
  'setting-set': (el) => { S.settings[el.dataset.k] = el.dataset.v; render(); },
  'view-config': () => openModal({ title: 'config.toml', size: 'lg',
    body: () => `<p class="muted small" style="margin-top:0">Preview of what the GUI would write. The CLI reads the same file.</p><div class="term"><div class="term-body" style="max-height:420px">${esc(configToml())}</div></div>`,
    foot: () => `<button class="btn" data-action="copy-config">${icon('copy', 13)} Copy</button><button class="btn primary" data-action="close-modal">Close</button>` }),
  'copy-config': () => copyText(configToml(), 'Config copied'),

  /* mockup controls */
  'notes-excl': () => { startEdit(getSource('s2') || S.sources[0]); ui.etab = 'excl'; render(); },
  'notes-empty': () => { S.sources = []; ui.draft = null; ui.onbStep = 0; S.settings.providers = { icloud: true, gdrive: true, onedrive: true }; CLOUD.forEach((k) => { S.accounts[k].status = 'disconnected'; }); go('dashboard'); toast('Simulating first run', 'info'); },
  'notes-reset': () => { if (RUN && !RUN.done) clearInterval(RUN.timer); RUN = null; S = seed(); applyTheme(); go('dashboard'); toast('Sample data restored', 'info'); },
  'notes-expire': () => { S.settings.providers.gdrive = true; S.accounts.gdrive.status = 'expired'; render(); toast('Google Drive sign-in marked expired', 'warn'); },
  platform: (el) => { ui.platform = el.dataset.v; ui.auto.shell = ui.platform === 'win' ? 'pwsh' : 'bash'; applyPlatform(); render(); },
};

/* ---------- change / input handlers ---------- */
const C = {
  'draft-bool': (el) => { setPath(ui.draft, el.dataset.path, el.checked); render(); },
  'draft-val': (el) => { setPath(ui.draft, el.dataset.path, el.value); render(); },
  'draft-num': (el) => { setPath(ui.draft, el.dataset.path, Math.max(1, +el.value || 1)); render(); },
  tree: (el) => {
    const p = el.dataset.path, ex = ui.draft.excl;
    ex.unchecked = ex.unchecked.filter((u) => u !== p && !u.startsWith(p + '/'));
    if (!el.checked) ex.unchecked.push(p);
    render();
  },
  include: (el) => { const s = getSource(el.dataset.id); s.enabled = el.checked; render(); restoreFocus(el.id); },
  provider: (el) => {
    const k = el.dataset.k; S.settings.providers[k] = el.checked; render(); restoreFocus(el.id);
    toast(el.checked ? `${DEST[k].label} enabled` : `${DEST[k].label} hidden. Sources keep their settings but skip it`, 'info');
  },
  'hist-src': (el) => { ui.hist.src = el.value; render(); },
  keychain: (el) => {
    if (el.checked) { S.vault.keychain = true; render(); toast(`Vault key stored in ${KEYCHAIN_SHORT()}`); return; }
    if (!S.vault.masterSet) { el.checked = true; toast('Add a recovery passphrase first, so you can still unlock the vault', 'warn'); openMasterPw(); return; }
    S.vault.keychain = false; render(); toast('Automatic unlock off. Scripts now need --passphrase-command', 'warn');
  },
  autolock: (el) => { S.vault.autoLock = el.value; toast('Auto-lock updated', 'info'); },
  'auto-opt': (el) => { ui.auto[el.dataset.k] = el.checked; render(); },
  'auto-target': (el) => { ui.auto.target = el.value; render(); },
  'setting-bool': (el) => { S.settings[el.dataset.k] = el.checked; render(); },
  'setting-num': (el) => { S.settings[el.dataset.k] = Math.max(0, +el.value || 0); render(); },
  'setting-val': (el) => { S.settings[el.dataset.k] = el.value; },
};
const I = {
  draft: (el) => { setPath(ui.draft, el.dataset.path, el.value); refreshEditorChrome(); },
  'hist-q': (el) => { ui.hist.q = el.value; render(); },
  modal: (el) => { MODAL.state[el.dataset.k] = el.value; if (el.dataset.rerender) renderModal(); },
  'setting-range': (el) => { S.settings[el.dataset.k] = +el.value; $('#conc-val').textContent = el.value; },
};

/* ---------- event wiring ---------- */
document.addEventListener('click', (e) => {
  const el = e.target.closest('[data-action]');
  if (!el) {
    if (ui.menu && !e.target.closest('.menu')) { ui.menu = null; render(); }
    return;
  }
  const name = el.dataset.action;
  if (name !== 'menu' && ui.menu && !el.closest('.modal')) ui.menu = null;
  const fn = A[name];
  if (fn) fn(el, e);
});
document.addEventListener('change', (e) => {
  const el = e.target.closest('[data-change]');
  if (el && C[el.dataset.change]) C[el.dataset.change](el, e);
});
document.addEventListener('input', (e) => {
  const el = e.target.closest('[data-input]');
  if (el && I[el.dataset.input]) I[el.dataset.input](el, e);
});
document.addEventListener('keydown', (e) => {
  const t = e.target;
  if (e.key === 'Escape') {
    if (MODAL) { closeModal(); return; }
    if (ui.menu) { ui.menu = null; render(); return; }
    if (ui.notesOpen) { ui.notesOpen = false; renderNotes(); $('#notes-fab').focus(); return; }
  }
  if (e.key === 'Tab' && MODAL) { // simple focus trap
    const f = $$('.modal button:not([disabled]), .modal input:not([disabled]), .modal select, .modal [tabindex="0"]');
    if (f.length) {
      const first = f[0], last = f[f.length - 1];
      if (e.shiftKey && document.activeElement === first) { last.focus(); e.preventDefault(); }
      else if (!e.shiftKey && document.activeElement === last) { first.focus(); e.preventDefault(); }
    }
  }
  const key = t.dataset && t.dataset.key;
  if (key === 'ext') {
    if (e.key === 'Enter' || e.key === ',') {
      e.preventDefault();
      const vals = t.value.split(/[,\s]+/).map(normExt).filter(Boolean);
      const ex = ui.draft.excl.exts;
      vals.forEach((v) => { if (!ex.includes(v)) ex.push(v); });
      render(); restoreFocus('ext-input');
    } else if (e.key === 'Backspace' && !t.value && ui.draft.excl.exts.length) {
      ui.draft.excl.exts.pop(); render(); restoreFocus('ext-input');
    }
    return;
  }
  if (key === 'rule' && e.key === 'Enter') { e.preventDefault(); addRule(); return; }
  if (key === 'code') {
    if (/^\d$/.test(e.key)) {
      e.preventDefault(); t.value = e.key;
      const next = document.getElementById('code-' + (+t.dataset.i + 1));
      if (next) next.focus(); else A['icloud-verify']();
    } else if (e.key === 'Backspace' && !t.value) {
      const prev = document.getElementById('code-' + (+t.dataset.i - 1));
      if (prev) { prev.value = ''; prev.focus(); }
    }
    return;
  }
  if (e.key === 'Enter' && t.dataset && t.dataset.enter) { e.preventDefault(); A[t.dataset.enter](); return; }
  // make non-button [data-action] elements (rows, switch cards) keyboard-activatable
  if ((e.key === 'Enter' || e.key === ' ') && t.dataset && t.dataset.action && !/^(BUTTON|A|INPUT|SELECT|TEXTAREA)$/.test(t.tagName)) {
    e.preventDefault(); t.click();
  }
});

/* ---------- boot ---------- */
applyTheme();
applyPlatform();
render();
})();
