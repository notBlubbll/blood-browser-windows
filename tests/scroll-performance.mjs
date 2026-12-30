// Headless direct-surface scroll performance and shared-pixel correctness.
// Usage: node tests/scroll-performance.mjs [--require-stationary] [--refresh-rate] [--preview-only] [executable]
//
// The surface probe uses Page.startScreencast bloodSurface, reconstructs each
// frame from Blood.frame metadata plus the changed strip, and checks it against
// both the full shared-memory viewport and a fresh non-incremental reference.
// --require-stationary asserts that the opaque top/bottom-bar fixture actually
// delivered nonzero scrollTopRows/scrollBottomRows metadata and reused frames;
// it is intentionally not required by default so the baseline stays compatible.
// --preview-only runs only the focused compositor scroll-preview check on the
// plain fixture: it holds the ACK of one direct Blood.frame, verifies certified
// Blood.scrollPreview events (exact baseFrameId and cumulative scrollRows) for
// wheel inputs before the next authoritative frame, then releases the ACK and
// checks that the next authoritative shared mapping reconciles with the base.
// --refresh-rate runs only the focused screencast cadence check: it uses the
// normal production engine launch (serve --cdp --port 0, without
// --disable-frame-rate-limit) so any hidden upstream page-frame cadence limit
// is detected rather than bypassed. It starts with Page.startScreencast
// bloodRefreshMilliHz and changes cadence live with Blood.setRefreshRate
// {bloodRefreshMilliHz}, timing Blood.frame arrivals on a timer-driven light
// page and reporting PERF_REFRESH metrics. A 120000 mHz (120 Hz) request must
// approach 8.33 ms and is never allowed to pass at the residual 16 ms (~60 Hz)
// cap; 86-110 Hz is reported as 'cap-removed' and >=110 Hz as 'near-target'.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { once } from 'node:events';
import http from 'node:http';
import { resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { Worker } from 'node:worker_threads';
import puppeteer from 'puppeteer-core';

const cli = process.argv.slice(2);
const requireStationary = cli.includes('--require-stationary');
const refreshRateMode = cli.includes('--refresh-rate');
const previewOnlyMode = cli.includes('--preview-only');
if (refreshRateMode && previewOnlyMode) throw new Error('--refresh-rate and --preview-only cannot be combined');
const positionalArgs = cli.filter(arg => arg !== '--require-stationary' && arg !== '--refresh-rate' && arg !== '--preview-only');
for (const arg of positionalArgs) {
  if (arg.startsWith('--')) throw new Error(`Unknown option: ${arg}`);
}
const exe = resolve(positionalArgs[0] ?? 'out/Blood Desktop/blood-browser-windows-x64.exe');
const WIDTH = 1608;
const HEIGHT = 960;
const STRIDE = WIDTH * 4;
const FRAME_BYTES = WIDTH * HEIGHT * 4;
const CAPACITY = 4096 * 4096 * 4;
const WHEEL_DELTA = 80;
const BURST_SLOTS = 60;
const PERIOD = 1000 / 60;
const MAX_IN_FLIGHT = 8;
const env = {...process.env};
delete env.BLOOD_BROWSER_TOKEN;

const PY_SURFACE = String.raw`
import ctypes, sys
from ctypes import wintypes
CAPACITY = 64 * 1024 * 1024
k32 = ctypes.WinDLL('kernel32', use_last_error=True)
k32.CreateFileMappingW.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, wintypes.DWORD, wintypes.LPCWSTR]
k32.CreateFileMappingW.restype = wintypes.HANDLE
k32.MapViewOfFile.argtypes = [wintypes.HANDLE, wintypes.DWORD, wintypes.DWORD, wintypes.DWORD, ctypes.c_size_t]
k32.MapViewOfFile.restype = ctypes.c_void_p
k32.UnmapViewOfFile.argtypes = [ctypes.c_void_p]
k32.CloseHandle.argtypes = [wintypes.HANDLE]
name = 'Local\\BloodFrame-' + sys.argv[1]
handle = k32.CreateFileMappingW(ctypes.c_void_p(-1).value, None, 0x04, 0, CAPACITY, name)
if not handle:
    raise ctypes.WinError(ctypes.get_last_error())
if ctypes.get_last_error() == 183:
    raise RuntimeError('mapping already exists: ' + name)
view = k32.MapViewOfFile(handle, 0x04, 0, 0, CAPACITY)
if not view:
    raise ctypes.WinError(ctypes.get_last_error())
out = sys.stdout.buffer
out.write(b'READY\n')
out.flush()
for line in sys.stdin:
    parts = line.split()
    if not parts:
        continue
    if parts[0] == 'READ':
        count = int(parts[1]) * int(parts[2]) * 4
        out.write(ctypes.string_at(view, count))
        out.flush()
    elif parts[0] == 'EXIT':
        break
k32.UnmapViewOfFile(view)
k32.CloseHandle(handle)
`;

class ByteReader {
  constructor(stream) {
    this.chunks = [];
    this.total = 0;
    this.ended = false;
    this.error = null;
    this.waiting = [];
    stream.on('data', chunk => {
      this.chunks.push(chunk);
      this.total += chunk.length;
      this.wake();
    });
    stream.on('end', () => {
      this.ended = true;
      this.wake();
    });
    stream.on('error', error => {
      this.error = error;
      this.wake();
    });
  }
  wake() {
    const waiting = this.waiting.splice(0);
    for (const resolve of waiting) resolve();
  }
  async waitReady() {
    if (this.error) throw this.error;
    if (this.ended) throw new Error('shared surface helper ended');
    await new Promise(resolve => this.waiting.push(resolve));
  }
  async readLine() {
    while (true) {
      if (this.chunks.length) {
        const joined = this.chunks.length === 1 ? this.chunks[0] : Buffer.concat(this.chunks);
        const newline = joined.indexOf(10);
        if (newline >= 0) {
          const line = joined.subarray(0, newline).toString('utf8');
          const rest = joined.subarray(newline + 1);
          this.chunks = rest.length ? [Buffer.from(rest)] : [];
          this.total = rest.length;
          return line;
        }
      }
      await this.waitReady();
    }
  }
  async readExact(count) {
    while (this.total < count) await this.waitReady();
    const result = Buffer.allocUnsafe(count);
    let offset = 0;
    while (offset < count) {
      const chunk = this.chunks[0];
      const take = Math.min(chunk.length, count - offset);
      chunk.copy(result, offset, 0, take);
      offset += take;
      if (take === chunk.length) this.chunks.shift();
      else this.chunks[0] = chunk.subarray(take);
      this.total -= take;
    }
    return result;
  }
}

class SharedSurface {
  constructor() {
    this.key = randomBytes(16).toString('hex');
    this.child = null;
    this.reader = null;
    this.stderr = '';
  }
  async start() {
    this.child = spawn('python', ['-u', '-c', PY_SURFACE, this.key], {
      stdio: ['pipe', 'pipe', 'pipe'],
      windowsHide: true,
      env,
    });
    this.child.stderr.on('data', chunk => {
      this.stderr += String(chunk);
    });
    this.reader = new ByteReader(this.child.stdout);
    const ready = await this.reader.readLine();
    if (ready !== 'READY') {
      throw new Error(`Shared surface helper failed: ${ready} ${this.stderr}`.trim());
    }
  }
  async read() {
    this.child.stdin.write(`READ ${WIDTH} ${HEIGHT}\n`);
    return await this.reader.readExact(FRAME_BYTES);
  }
  async close() {
    if (!this.child) return;
    try {
      this.child.stdin.write('EXIT\n');
      this.child.stdin.end();
    } catch {}
    if (this.child.exitCode === null) await once(this.child, 'exit').catch(() => {});
    this.child = null;
  }
}

function fixtureHtml(mode) {
  if (mode === 'stationary') {
    const rows = [];
    for (let i = 0; i < 48; i++) {
      rows.push(`<div class="row">Stationary row ${i} — plain contrasting body</div>`);
    }
    return `<!doctype html><meta charset="utf-8"><title>stationary bands</title>
<style>
*{box-sizing:border-box}
html,body{margin:0;padding:0;background:#fff;color:#111;font:16px Arial,sans-serif}
.top-bar{position:fixed;top:0;left:0;right:0;width:100%;height:44px;line-height:44px;padding:0 16px;background:#1d4ed8;color:#fff;font-weight:700;z-index:20}
.bottom-bar{position:fixed;bottom:0;left:0;right:0;width:100%;height:44px;line-height:44px;padding:0 16px;background:#b91c1c;color:#fff;font-weight:700;z-index:20}
.row{height:48px;line-height:48px;padding:0 16px;border-bottom:1px solid #cbd5e1;background:#fff;color:#111;white-space:nowrap}
.row:nth-child(even){background:#eef2ff}
</style>
<body><div class="top-bar">Fixed opaque top bar</div><main>${rows.join('')}</main><div class="bottom-bar">Fixed opaque bottom bar</div></body>`;
  }
  if (mode === 'refresh-light') {
    return `<!doctype html><meta charset="utf-8"><title>refresh cadence light</title>
<style>
*{box-sizing:border-box}
html,body{margin:0;padding:0;background:#fff;color:#111;font:16px Arial,sans-serif}
#tick{display:inline-block;margin:24px;padding:8px 12px;background:#1d4ed8;color:#fff;border-radius:6px}
</style>
<body><div id="tick">tick 0</div>
<script>
const el = document.getElementById('tick');
let n = 0;
window.__ticks = 0;
const step = () => {
  n++;
  window.__ticks = n;
  el.textContent = 'tick ' + n;
};
// Timers, not requestAnimationFrame: default rAF is tied to 60 Hz page frames
// and cannot offer updates for a 120 Hz screencast. 4 ms offers up to 250 Hz.
setInterval(step, 4);
step();
</script></body>`;
  }
  const plain = mode === 'plain';
  const visual = mode === 'visual';
  const heavy = mode === 'shadow-heavy';
  const cards = heavy ? 600 : 300;
  const cardHeight = heavy ? 96 : (plain ? 64 : 84);
  const shadow = heavy ? '0 10px 32px rgba(15,23,42,.35)'
    : (plain ? 'none' : '0 2px 8px rgba(15,23,42,.18)');
  const headerBackground = visual ? 'rgba(255,255,255,.65)' : '#f8fafc';
  const cardBackground = plain ? '#fff' : 'linear-gradient(90deg,#ffffff,#f1f5f9)';
  const bodyBackground = plain ? '#fff' : 'linear-gradient(180deg,#f8fafc,#e2e8f0 55%,#f8fafc)';
  const rows = [];
  for (let i = 0; i < cards; i++) {
    rows.push(`<article class="card"><h2>Card ${i} — synthetic record</h2><p>Local synthetic paragraph for record ${i}, containing enough words to shape a realistic text line.</p><div class="meta">Metadata · item ${i} · status ok</div></article>`);
  }
  const header = plain ? '' : `<header class="fixed">Synthetic fixed header${visual ? ' <span id="dynamic">Dynamic state 0</span>' : ''}</header>`;
  const sticky = plain ? '' : '<div class="sticky">Sticky section heading</div>';
  return `<!doctype html><meta charset="utf-8"><title>scroll performance ${mode}</title>
<style>
*{box-sizing:border-box}
html,body{margin:0;padding:0;background:${bodyBackground};color:#111;font:14px Arial,sans-serif}
header.fixed{position:fixed;top:0;left:0;right:0;height:48px;padding:14px 16px;background:${headerBackground};border-bottom:1px solid #cbd5e1;z-index:20;font-weight:700}
#dynamic{margin-left:16px;padding:2px 6px;background:#e2e8f0;border-radius:4px;font-weight:400}
.sticky{position:sticky;top:0;height:44px;padding:12px 16px;background:#e2e8f0;border-bottom:1px solid #cbd5e1;z-index:10;font-weight:700}
.card{padding:10px 16px;min-height:${cardHeight}px;border:${plain ? '0' : '1px solid #e2e8f0'};border-bottom:1px solid #e5e7eb;border-radius:${plain ? '0' : '8px'};margin:${plain ? '0' : '10px 16px'};background:${cardBackground};box-shadow:${shadow}}
.card h2{margin:0 0 4px;font-size:16px}
.card p{margin:0 0 4px;color:#475569}
.meta{font-size:12px;color:#64748b}
.mutated .card:nth-child(3){background:#dbeafe}
</style>
<body>${header}${sticky}
<main>${rows.join('')}</main>
<script>
window.__setState = stage => {
  const d = document.getElementById('dynamic');
  if (d) {
    d.textContent = 'Dynamic state ' + stage;
    d.style.background = stage ? '#fde68a' : '#e2e8f0';
  }
  document.body.classList.toggle('mutated', stage > 0);
};
</script></body>`;
}

function stats(values) {
  const sorted = values.filter(v => typeof v === 'number' && Number.isFinite(v)).sort((a, b) => a - b);
  if (!sorted.length) return null;
  const q = p => {
    const i = (sorted.length - 1) * p;
    const lo = Math.floor(i), hi = Math.ceil(i);
    return sorted[lo] + (sorted[hi] - sorted[lo]) * (i - lo);
  };
  return {
    n: sorted.length,
    mean: +sorted.reduce((a, b) => a + b, 0) / sorted.length,
    min: sorted[0],
    p50: q(0.5),
    p95: q(0.95),
    max: sorted[sorted.length - 1],
  };
}

function normalizeFrameMeta(ev, height) {
  const top = ev.scrollTopRows === undefined ? 0 : Number(ev.scrollTopRows);
  const bottom = ev.scrollBottomRows === undefined ? 0 : Number(ev.scrollBottomRows);
  return {
    firstRow: Number(ev.firstRow),
    rowCount: Number(ev.rowCount),
    scrollRows: Number(ev.scrollRows ?? 0),
    scrollTopRows: top,
    scrollBottomRows: bottom,
    width: Number(ev.width),
    height: Number(ev.height),
    fullViewport: Number(ev.firstRow) === 0 && Number(ev.rowCount) >= height,
  };
}

// Reconstruct the full viewport from the previous frame, the new frame's damage
// strip, and Blood.frame metadata. Optional scrollTopRows/scrollBottomRows are
// stationary physical bands outside the scrollRows translation (default 0).
function reconstructFrame(previous, nextShared, meta, height = HEIGHT, stride = STRIDE) {
  const {firstRow, rowCount, scrollRows, scrollTopRows = 0, scrollBottomRows = 0} = meta;
  assert.ok(Number.isInteger(firstRow) && firstRow >= 0, `bad firstRow ${firstRow}`);
  assert.ok(Number.isInteger(rowCount) && rowCount >= 0, `bad rowCount ${rowCount}`);
  assert.ok(Number.isInteger(scrollRows), `bad scrollRows ${scrollRows}`);
  assert.ok(Number.isInteger(scrollTopRows) && scrollTopRows >= 0, `bad scrollTopRows ${scrollTopRows}`);
  assert.ok(Number.isInteger(scrollBottomRows) && scrollBottomRows >= 0, `bad scrollBottomRows ${scrollBottomRows}`);
  assert.ok(firstRow + rowCount <= height, `damage outside viewport: ${firstRow}+${rowCount}`);
  const top = scrollTopRows;
  const bottom = height - scrollBottomRows;
  assert.ok(top <= bottom, `stationary bands overlap: ${top}/${bottom}`);
  const result = Buffer.from(previous);
  if (scrollRows !== 0) {
    if (scrollRows > 0) {
      for (let y = top; y + scrollRows < bottom; y++) {
        previous.copy(result, y * stride, (y + scrollRows) * stride, (y + scrollRows + 1) * stride);
      }
    } else {
      const shift = -scrollRows;
      for (let y = bottom - 1; y - shift >= top; y--) {
        previous.copy(result, y * stride, (y - shift) * stride, (y - shift + 1) * stride);
      }
    }
  }
  if (rowCount > 0) {
    nextShared.copy(result, firstRow * stride, firstRow * stride, (firstRow + rowCount) * stride);
  }
  return result;
}

function selfTestReconstruction() {
  const height = 8;
  const width = 2;
  const stride = width * 4;
  const make = rows => {
    const b = Buffer.alloc(rows.length * stride);
    rows.forEach((v, r) => b.fill(v, r * stride, (r + 1) * stride));
    return b;
  };
  const prev = make([0, 1, 2, 3, 4, 5, 6, 7]);
  // Positive scroll: top row 0 and bottom row 7 stationary; rows 1..6 translate up by 2;
  // strip replaces the vacated rows 5..6.
  const nextDown = make([0, 3, 4, 5, 6, 90, 91, 7]);
  const metaDown = {firstRow: 5, rowCount: 2, scrollRows: 2, scrollTopRows: 1, scrollBottomRows: 1};
  assert.ok(reconstructFrame(prev, nextDown, metaDown, height, stride).equals(nextDown));
  // Negative scroll: rows 1..6 translate down by 2; strip replaces vacated rows 1..2.
  const nextUp = make([0, 80, 81, 1, 2, 3, 4, 7]);
  const metaUp = {firstRow: 1, rowCount: 2, scrollRows: -2, scrollTopRows: 1, scrollBottomRows: 1};
  assert.ok(reconstructFrame(prev, nextUp, metaUp, height, stride).equals(nextUp));
  // Missing optional fields default to 0: classic top/bottom incremental strips.
  const down = make([1, 2, 3, 4, 5, 6, 7, 70]);
  assert.ok(reconstructFrame(prev, down, {firstRow: 7, rowCount: 1, scrollRows: 1}, height, stride).equals(down));
  const up = make([70, 0, 1, 2, 3, 4, 5, 6]);
  assert.ok(reconstructFrame(prev, up, {firstRow: 0, rowCount: 1, scrollRows: -1}, height, stride).equals(up));
  // No translation, but stationary metadata present and a partial damage strip.
  const still = make([0, 1, 2, 99, 4, 5, 6, 7]);
  assert.ok(reconstructFrame(prev, still, {firstRow: 3, rowCount: 1, scrollRows: 0, scrollTopRows: 1, scrollBottomRows: 1}, height, stride).equals(still));
  console.log('PASS: stationary motion reconstruction unit checks (default, positive, negative, top/bottom bands)');
}

function compareFrames(actual, expected, label) {
  if (actual.equals(expected)) return;
  let first = -1;
  for (let i = 0; i < actual.length; i++) if (actual[i] !== expected[i]) { first = i; break; }
  const pixel = Math.floor(first / 4);
  throw new Error(`${label}: first differing byte=${first} pixel=(${pixel % WIDTH},${Math.floor(pixel / WIDTH)}) actual=${actual[first]} expected=${expected[first]}`);
}

async function launchEngine() {
  const server = spawn(exe, ['serve', '--cdp', '--port', '0'], {
    env,
    stdio: ['ignore', 'inherit', 'pipe'],
    windowsHide: true,
  });
  const exit = once(server, 'exit');
  const ws = await new Promise((ok, fail) => {
    let output = '';
    const timer = setTimeout(() => fail(Error('No DevTools endpoint in 30s')), 30000);
    exit.then(([code]) => fail(Error(`Server exited: ${code}`)), fail);
    server.stderr.on('data', chunk => {
      output = (output + chunk).slice(-4096);
      const m = output.match(/DevTools listening on (ws:\/\/127\.0\.0\.1:\d+\/devtools\/browser\/\S+)\s/);
      if (m) { clearTimeout(timer); ok(m[1]); }
    });
  });
  return {server, exit, ws};
}

async function waitFor(predicate, timeoutMs, label) {
  const deadline = performance.now() + timeoutMs;
  while (performance.now() < deadline) {
    if (predicate()) return;
    await delay(5);
  }
  throw new Error(`Timed out waiting for ${label}`);
}

async function waitQuiet(getCount, quietMs = 380, timeoutMs = 10000) {
  const deadline = performance.now() + timeoutMs;
  let last = getCount();
  let since = performance.now();
  while (performance.now() < deadline) {
    await delay(10);
    const count = getCount();
    if (count !== last) { last = count; since = performance.now(); }
    else if (performance.now() - since >= quietMs) return;
  }
  throw new Error('Page never became frame-quiet');
}

async function runFixedBurst(cdp, deltaY) {
  const records = Array.from({length: BURST_SLOTS}, (_, i) => ({
    slot: i, target: null, sentAt: null, ackAt: null, skipped: false, inFlightAtSend: null,
  }));
  const pending = [];
  let inFlight = 0;
  let resolveDone, rejectDone;
  const done = new Promise((res, rej) => { resolveDone = res; rejectDone = rej; });
  const worker = new Worker(`
    const { parentPort, workerData } = require('node:worker_threads');
    const { slots, period } = workerData;
    const start = performance.now();
    for (let i = 0; i < slots; i++) {
      const target = start + i * period;
      while (performance.now() < target) {}
      parentPort.postMessage({slot: i, target: performance.now()});
    }
    parentPort.postMessage({done: true});
  `, {eval: true, workerData: {slots: BURST_SLOTS, period: PERIOD}});
  worker.on('message', msg => {
    if (msg.done) { resolveDone(); return; }
    const rec = records[msg.slot];
    rec.target = msg.target;
    const now = performance.now();
    if (inFlight >= MAX_IN_FLIGHT || now - msg.target > PERIOD) {
      rec.skipped = true;
      rec.skipReason = inFlight >= MAX_IN_FLIGHT ? 'inflight' : 'late';
      return;
    }
    inFlight++;
    rec.sentAt = now;
    rec.inFlightAtSend = inFlight;
    pending.push(cdp.send('Input.dispatchMouseEvent', {
      type: 'mouseWheel', x: WIDTH / 2, y: HEIGHT / 2, deltaX: 0, deltaY,
    }).then(() => {
      rec.ackAt = performance.now();
    }).catch(error => {
      rec.error = String(error);
    }).finally(() => {
      inFlight--;
    }));
  });
  worker.on('error', error => rejectDone(error));
  await done;
  await worker.terminate();
  await Promise.all(pending);
  return records;
}

async function runPerformance(page, origin) {
  console.log(`PERF executable: ${exe}`);
  for (const mode of ['realistic', 'shadow-heavy']) {
    const surface = new SharedSurface();
    let cdp;
    try {
      await surface.start();
      cdp = await page.createCDPSession();
      const frames = [];
      const fallbackFrames = [];
      const pendingAcks = new Set();
      let ackErrors = 0;
      function ack(sessionId) {
        const p = cdp.send('Page.screencastFrameAck', {sessionId})
          .catch(() => { ackErrors++; })
          .finally(() => pendingAcks.delete(p));
        pendingAcks.add(p);
      }
      cdp.on('Blood.frame', ev => {
        frames.push({t: performance.now(), ...normalizeFrameMeta(ev, HEIGHT)});
        ack(ev.sessionId);
      });
      cdp.on('Page.screencastFrame', ev => {
        fallbackFrames.push({t: performance.now()});
        ack(ev.sessionId);
      });
      await cdp.send('Page.startScreencast', {
        format: 'png', maxFramesInFlight: 1, bloodSurface: surface.key,
        bloodIncremental: true, bloodSnapScroll: true, bloodScrollbars: true,
      });
      await page.goto(`${origin}/?mode=${mode}&nonce=${randomBytes(4).toString('hex')}`, {waitUntil: 'load', timeout: 60000});
      await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
      await waitFor(() => frames.length > 0, 10000, `${mode} initial frame`);
      await waitQuiet(() => frames.length, 400, 12000);

      const startY = await page.evaluate(() => scrollY);
      const framesBefore = frames.length;
      const burstStart = performance.now();
      const wheels = await runFixedBurst(cdp, WHEEL_DELTA);
      const sent = wheels.filter(w => !w.skipped);
      const firstSentAt = sent.length ? sent[0].sentAt : null;
      const lastSentAt = sent.length ? sent[sent.length - 1].sentAt : null;
      assert.ok(sent.length > 0, `${mode}: no wheel input was sent`);
      const expectedY = startY + sent.length * WHEEL_DELTA;

      let finalY = startY;
      const matchDeadline = performance.now() + 5000;
      let stableSince = performance.now();
      let lastY = startY;
      while (performance.now() < matchDeadline) {
        finalY = await page.evaluate(() => scrollY);
        if (finalY !== lastY) { lastY = finalY; stableSince = performance.now(); }
        if (finalY === expectedY) break;
        if (performance.now() - stableSince > 300) break;
        await delay(5);
      }
      await waitQuiet(() => frames.length, 180, 6000);
      const phaseFrames = frames.slice(framesBefore);
      assert.ok(phaseFrames.length > 0, `${mode}: no direct frames received`);
      const firstFrame = phaseFrames[0];
      const settledFrame = phaseFrames[phaseFrames.length - 1];
      const intervals = [];
      for (let i = 1; i < phaseFrames.length; i++) intervals.push(phaseFrames[i].t - phaseFrames[i - 1].t);
      const span = phaseFrames.length > 1 ? settledFrame.t - firstFrame.t : 0;
      const fps = span > 0 ? ((phaseFrames.length - 1) * 1000) / span : 0;
      const ackedInputs = sent.filter(w => w.ackAt !== null);
      const sendCadence = stats(sent.slice(1).map((w, i) => w.sentAt - sent[i].sentAt));
      const inputAck = stats(ackedInputs.map(w => w.ackAt - w.sentAt));
      const frameIntervals = stats(intervals);
      const firstFrameLatencyMs = firstFrame.t - firstSentAt;
      const lastWheelToSettledFrameMs = settledFrame.t - lastSentAt;
      const reusedFrames = phaseFrames.filter(f => f.scrollRows !== 0).length;
      const fullFrames = phaseFrames.filter(f => f.fullViewport).length;
      const skippedReasons = {};
      for (const w of wheels) if (w.skipped) skippedReasons[w.skipReason] = (skippedReasons[w.skipReason] || 0) + 1;
      const metrics = {
        fixture: mode,
        viewport: [WIDTH, HEIGHT],
        offered: wheels.length,
        sent: sent.length,
        acknowledgedInputs: ackedInputs.length,
        skipped: wheels.length - sent.length,
        skippedReasons,
        sendCadenceMs: sendCadence && {mean: +sendCadence.mean.toFixed(2), p50: +sendCadence.p50.toFixed(2), p95: +sendCadence.p95.toFixed(2), max: +sendCadence.max.toFixed(2)},
        inputAckLatencyMs: inputAck && {mean: +inputAck.mean.toFixed(2), p95: +inputAck.p95.toFixed(2), max: +inputAck.max.toFixed(2)},
        firstFrameLatencyMs: +firstFrameLatencyMs.toFixed(2),
        fps: +fps.toFixed(2),
        framesReceived: phaseFrames.length,
        lastWheelToSettledFrameMs: +lastWheelToSettledFrameMs.toFixed(2),
        burstStartToSettledFrameMs: +(settledFrame.t - burstStart).toFixed(2),
        frameIntervalMs: frameIntervals && {mean: +frameIntervals.mean.toFixed(2), p50: +frameIntervals.p50.toFixed(2), p95: +frameIntervals.p95.toFixed(2), max: +frameIntervals.max.toFixed(2)},
        reusedFrames,
        fullFrames,
        contentViewportFrames: phaseFrames.filter(f => f.firstRow === 48 && f.rowCount === 912).length,
        expectedScrollY: expectedY,
        finalScrollY: finalY,
      };
      console.log('PERF ' + JSON.stringify(metrics));

      // Independent pacing: all 60 offered slots are either sent and acknowledged, or
      // explicitly counted as skipped. No drop is silent.
      assert.equal(wheels.length, BURST_SLOTS);
      assert.equal(sent.length + wheels.length - sent.length, BURST_SLOTS);
      assert.equal(ackedInputs.length, sent.length, `${mode}: unacknowledged wheel inputs`);
      assert.equal(finalY, expectedY, `${mode}: final scrollY ${finalY} != ${expectedY}`);
      assert.equal(fallbackFrames.length, 0, `${mode}: unexpected PNG screencast fallback`);
      assert.equal(ackErrors, 0, `${mode}: frame ACK errors`);
      assert.ok(firstFrameLatencyMs < 2000, `${mode}: first frame latency ${firstFrameLatencyMs} ms`);
      assert.ok(lastWheelToSettledFrameMs < 2000, `${mode}: last wheel-to-settle ${lastWheelToSettledFrameMs} ms`);
      await waitQuiet(() => frames.length, 120, 3000);
      await Promise.all([...pendingAcks]);
      await cdp.send('Page.stopScreencast');
      console.log(`PASS: ${mode} 60 Hz burst (sent ${sent.length}/${wheels.length}, skipped ${wheels.length - sent.length}, first frame ${firstFrameLatencyMs.toFixed(1)} ms, ${fps.toFixed(1)} fps, settle ${lastWheelToSettledFrameMs.toFixed(1)} ms)`);
    } finally {
      try { await cdp?.send('Page.stopScreencast'); } catch {}
      await surface.close();
      try { await cdp?.detach(); } catch {}
    }
  }
}

async function collectIncrementalCheckpoints(page, origin, mode, steps) {
  const surface = new SharedSurface();
  const cdp = await page.createCDPSession();
  const queue = [];
  let processing = false;
  let processingError = null;
  let processedFrames = 0;
  let prev = null;
  let fallbackFrames = 0;
  const checkpointList = [];
  const frameLog = [];

  async function pump() {
    if (processing) return;
    processing = true;
    try {
      while (queue.length) {
        const ev = queue.shift();
        const actual = await surface.read();
        const meta = normalizeFrameMeta(ev, HEIGHT);
        let reconstructed;
        if (prev === null) {
          reconstructed = actual;
        } else {
          reconstructed = reconstructFrame(prev, actual, meta);
          compareFrames(reconstructed, actual, `${mode} reconstruction`);
        }
        prev = reconstructed;
        processedFrames++;
        frameLog.push({...meta, scrollRows: meta.scrollRows, actualAt: ev.t});
        await cdp.send('Page.screencastFrameAck', {sessionId: ev.sessionId});
      }
    } catch (error) {
      processingError = error;
    } finally {
      processing = false;
    }
  }
  cdp.on('Blood.frame', ev => {
    queue.push({...ev, t: performance.now()});
    pump();
  });
  cdp.on('Page.screencastFrame', ev => {
    fallbackFrames++;
    cdp.send('Page.screencastFrameAck', {sessionId: ev.sessionId}).catch(() => {});
  });

  async function waitDrained(timeoutMs = 10000) {
    const deadline = performance.now() + timeoutMs;
    while ((queue.length || processing) && !processingError && performance.now() < deadline) await delay(5);
    if (processingError) throw processingError;
    if (queue.length || processing) throw new Error(`${mode}: frame processing did not drain`);
  }
  async function waitFramesQuiet(quietMs = 320, timeoutMs = 10000) {
    const deadline = performance.now() + timeoutMs;
    let last = processedFrames;
    let since = performance.now();
    while (performance.now() < deadline) {
      await delay(15);
      await waitDrained();
      if (processedFrames !== last) { last = processedFrames; since = performance.now(); }
      else if (performance.now() - since >= quietMs) return;
    }
    throw new Error(`${mode}: frames did not settle`);
  }
  async function stepWheel(deltaY) {
    const before = processedFrames;
    await cdp.send('Input.dispatchMouseEvent', {
      type: 'mouseWheel', x: WIDTH / 2, y: HEIGHT / 2, deltaX: 0, deltaY,
    });
    await waitFor(() => processedFrames > before || processingError, 8000, `${mode} wheel frame`);
    if (processingError) throw processingError;
    await waitDrained();
  }
  async function addCheckpoint(name, stage, expectedY) {
    await waitFramesQuiet(250);
    await waitDrained();
    const y = await page.evaluate(() => scrollY);
    assert.equal(y, expectedY, `${mode} ${name}: scrollY ${y} != ${expectedY}`);
    assert.ok(prev, `${mode} ${name}: no shared frame`);
    checkpointList.push({name: `${mode}-${name}`, mode, stage, scrollY: y, pixels: Buffer.from(prev)});
  }

  try {
    await surface.start();
    await cdp.send('Page.startScreencast', {
      format: 'png', maxFramesInFlight: 1, bloodSurface: surface.key,
      bloodIncremental: true, bloodSnapScroll: true, bloodScrollbars: true,
    });
    await page.goto(`${origin}/?mode=${mode}&nonce=${randomBytes(4).toString('hex')}`, {waitUntil: 'load', timeout: 60000});
    await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
    await waitFor(() => processedFrames > 0 || processingError, 12000, `${mode} initial frame`);
    if (processingError) throw processingError;
    await waitFramesQuiet(350);
    let currentY = 0;
    let stage = 0;
    await addCheckpoint('initial', 0, 0);
    for (const step of steps) {
      if (step.wheel) {
        for (let i = 0; i < step.wheel; i++) {
          await stepWheel(step.deltaY);
          currentY += step.deltaY;
        }
      }
      if (step.stage !== undefined) {
        const before = processedFrames;
        stage = step.stage;
        await page.evaluate(s => window.__setState(s), stage);
        await waitFor(() => processedFrames > before || processingError, 8000, `${mode} dynamic frame`);
        if (processingError) throw processingError;
      }
      await addCheckpoint(step.name, stage, currentY);
    }
    await waitDrained();
    assert.equal(fallbackFrames, 0, `${mode}: unexpected PNG screencast fallback`);
    return {
      checkpoints: checkpointList,
      frames: frameLog,
      reusedFrames: frameLog.filter(f => f.scrollRows !== 0).length,
      positiveScrollRows: frameLog.filter(f => f.scrollRows > 0).length,
      negativeScrollRows: frameLog.filter(f => f.scrollRows < 0).length,
      stationaryTop: frameLog.filter(f => f.scrollTopRows !== 0).length,
      stationaryBottom: frameLog.filter(f => f.scrollBottomRows !== 0).length,
      stationaryBoth: frameLog.filter(f => f.scrollRows !== 0 && f.scrollTopRows > 0 && f.scrollBottomRows > 0).length,
      stationaryTopValues: [...new Set(frameLog.map(f => f.scrollTopRows).filter(v => v !== 0))].sort((a, b) => a - b),
      stationaryBottomValues: [...new Set(frameLog.map(f => f.scrollBottomRows).filter(v => v !== 0))].sort((a, b) => a - b),
    };
  } finally {
    try { await cdp.send('Page.stopScreencast'); } catch {}
    await waitDrained().catch(() => {});
    await surface.close();
    try { await cdp.detach(); } catch {}
  }
}

async function verifyFreshReferences(page, origin, checkpoints) {
  const surface = new SharedSurface();
  const cdp = await page.createCDPSession();
  const frames = [];
  const fallbackFrames = [];
  const pendingAcks = new Set();
  function ack(sessionId) {
    const p = cdp.send('Page.screencastFrameAck', {sessionId}).catch(() => {})
      .finally(() => pendingAcks.delete(p));
    pendingAcks.add(p);
  }
  cdp.on('Blood.frame', ev => {
    frames.push({t: performance.now(), ...normalizeFrameMeta(ev, HEIGHT)});
    ack(ev.sessionId);
  });
  cdp.on('Page.screencastFrame', ev => {
    fallbackFrames.push({t: performance.now()});
    ack(ev.sessionId);
  });
  try {
    await surface.start();
    await cdp.send('Page.startScreencast', {
      format: 'png', maxFramesInFlight: 1, bloodSurface: surface.key,
      bloodIncremental: false, bloodSnapScroll: true, bloodScrollbars: true,
    });
    let checked = 0;
    for (const checkpoint of checkpoints) {
      const before = frames.length;
      await page.goto(`${origin}/?mode=${checkpoint.mode}&ref=${randomBytes(4).toString('hex')}`, {waitUntil: 'load', timeout: 60000});
      await waitFor(() => frames.length > before, 12000, `${checkpoint.name} initial reference frame`);
      await waitQuiet(() => frames.length, 120, 5000);
      if (checkpoint.stage !== 0) {
        await page.evaluate(stage => window.__setState(stage), checkpoint.stage);
      }
      assert.equal(checkpoint.scrollY % WHEEL_DELTA, 0, `${checkpoint.name}: reference scroll is not a whole number of wheel steps`);
      const wheelSteps = checkpoint.scrollY / WHEEL_DELTA;
      for (let i = 0; i < wheelSteps; i++) {
        const beforeWheel = frames.length;
        await cdp.send('Input.dispatchMouseEvent', {
          type: 'mouseWheel', x: WIDTH / 2, y: HEIGHT / 2, deltaX: 0, deltaY: WHEEL_DELTA,
        });
        await waitFor(() => frames.length > beforeWheel, 12000, `${checkpoint.name} reference wheel frame ${i + 1}`);
      }
      if (wheelSteps > 0) {
        const gotY = await page.evaluate(() => scrollY);
        assert.equal(gotY, checkpoint.scrollY, `${checkpoint.name}: reference scrollY ${gotY} != ${checkpoint.scrollY}`);
      }
      await waitQuiet(() => frames.length, 150, 5000);
      await Promise.all([...pendingAcks]);
      const reference = await surface.read();
      compareFrames(checkpoint.pixels, reference, `${checkpoint.name} fresh non-incremental reference`);
      checked++;
    }
    assert.equal(fallbackFrames.length, 0, 'reference: unexpected PNG screencast fallback');
    console.log(`PASS: fresh non-incremental references matched ${checked} checkpoints byte-for-byte (${FRAME_BYTES} bytes each)`);
  } finally {
    try { await cdp.send('Page.stopScreencast'); } catch {}
    await surface.close();
    try { await cdp.detach(); } catch {}
  }
}

const REFRESH_MEASURE_MS = 1200;
// Cadence checks compare medians with generous tolerance instead of tight
// speed thresholds. A request counts as achieved up to 1.4x its nominal
// interval (120000 mHz -> up to 11.67 ms / ~85.7 Hz), which leaves room for
// scheduler and CDP jitter while staying far away from the residual 16 ms
// (~60 Hz) direct-surface cap.
const REFRESH_PASS_RATIO = 1.4;
const REFRESH_LOW_RATIO = 0.75;
const REFRESH_RESIDUAL_CAP_MS = 16;
// The signature of a retained 16 ms cap (or a ~60 Hz limit) is a median in
// this band. Values above it are treated as an overloaded, inconclusive sample
// rather than being silently accepted as high refresh.
const REFRESH_CAP_BAND_MIN_MS = 14.5;
const REFRESH_CAP_BAND_MAX_MS = 18.5;
// A passing 120000 mHz sample in this range is high refresh with the cap
// removed, but is not close enough to call it 120 Hz.
const REFRESH_NEAR_TARGET_HZ = 110;
const REFRESH_HIGH_ATTEMPTS = 2;

function nominalIntervalFor(milliHz) {
  return 1000 / (milliHz / 1000);
}

function standardCadenceStatus(sample) {
  const p50 = sample.frameIntervalMs?.p50;
  if (typeof p50 !== 'number' || !Number.isFinite(p50) || p50 <= 0) return 'invalid';
  if (p50 < sample.nominalIntervalMs * REFRESH_LOW_RATIO) return 'too-fast';
  if (p50 <= sample.nominalIntervalMs * REFRESH_PASS_RATIO) return 'achieved';
  return 'slow';
}

function classifyHighRefresh(sample, referencesHealthy) {
  const p50 = sample.frameIntervalMs?.p50;
  if (typeof p50 !== 'number' || !Number.isFinite(p50) || p50 <= 0) return 'inconclusive-invalid';
  if (p50 < sample.nominalIntervalMs * REFRESH_LOW_RATIO) return 'too-fast';
  if (p50 <= sample.nominalIntervalMs * REFRESH_PASS_RATIO) return 'achieved';
  if (p50 >= REFRESH_CAP_BAND_MIN_MS && p50 <= REFRESH_CAP_BAND_MAX_MS) {
    return referencesHealthy ? 'residual-16ms-cap' : 'inconclusive-overloaded';
  }
  if (p50 > REFRESH_CAP_BAND_MAX_MS) return 'inconclusive-overloaded';
  return 'inconclusive-jitter';
}

function annotateHighRefresh(sample, referencesHealthy) {
  sample.classification = classifyHighRefresh(sample, referencesHealthy);
  sample.capDetected = sample.classification === 'residual-16ms-cap';
  sample.referencesHealthy = referencesHealthy;
  sample.targetHz = sample.requestedHz;
  sample.nearTargetHz = REFRESH_NEAR_TARGET_HZ;
  sample.cadenceBand = sample.classification !== 'achieved'
    ? sample.classification
    : (sample.observedHz >= REFRESH_NEAR_TARGET_HZ ? 'near-target' : 'cap-removed');
  sample.claimsTargetHz = sample.cadenceBand === 'near-target';
  return sample;
}

async function setRefreshRate(cdp, milliHz) {
  const reply = await cdp.send('Blood.setRefreshRate', {bloodRefreshMilliHz: milliHz});
  assert.ok(reply !== null && typeof reply === 'object' && !Array.isArray(reply),
    `Blood.setRefreshRate(${milliHz}) returned ${JSON.stringify(reply)}`);
  return reply;
}

async function runRefreshRateCheck(page, origin) {
  console.log(`REFRESH executable: ${exe}`);
  const surface = new SharedSurface();
  const cdp = await page.createCDPSession();
  const frames = [];
  const pendingAcks = new Set();
  let fallbackFrames = 0;
  let ackErrors = 0;
  function ack(sessionId) {
    const p = cdp.send('Page.screencastFrameAck', {sessionId})
      .catch(() => { ackErrors++; })
      .finally(() => pendingAcks.delete(p));
    pendingAcks.add(p);
  }
  cdp.on('Blood.frame', ev => {
    frames.push({t: performance.now(), sessionId: ev.sessionId});
    ack(ev.sessionId);
  });
  cdp.on('Page.screencastFrame', ev => {
    fallbackFrames++;
    ack(ev.sessionId);
  });

  async function measure(label, milliHz, response) {
    const nominalMs = nominalIntervalFor(milliHz);
    // Discard two frames so a rate change has taken effect before sampling.
    const warmBase = frames.length;
    await waitFor(() => frames.length >= warmBase + 2, 12000, `${label} warm-up frames`);
    const startIndex = frames.length;
    const startedAt = performance.now();
    while (performance.now() - startedAt < REFRESH_MEASURE_MS) await delay(10);
    const samples = frames.slice(startIndex);
    assert.ok(samples.length >= 3, `${label}: only ${samples.length} frames in ${REFRESH_MEASURE_MS} ms`);
    const intervals = [];
    for (let i = 1; i < samples.length; i++) intervals.push(samples[i].t - samples[i - 1].t);
    const frameIntervals = stats(intervals);
    const span = samples[samples.length - 1].t - samples[0].t;
    const observedHz = span > 0 ? ((samples.length - 1) * 1000) / span : 0;
    return {
      phase: label,
      requestedMilliHz: milliHz,
      requestedHz: +(milliHz / 1000).toFixed(3),
      nominalIntervalMs: +nominalMs.toFixed(3),
      passRatio: REFRESH_PASS_RATIO,
      passBoundaryMs: +(nominalMs * REFRESH_PASS_RATIO).toFixed(3),
      observedHz: +observedHz.toFixed(2),
      frames: samples.length,
      intervals: intervals.length,
      spanMs: +span.toFixed(2),
      frameIntervalMs: frameIntervals && {
        n: frameIntervals.n,
        mean: +frameIntervals.mean.toFixed(2),
        min: +frameIntervals.min.toFixed(2),
        p50: +frameIntervals.p50.toFixed(2),
        p95: +frameIntervals.p95.toFixed(2),
        max: +frameIntervals.max.toFixed(2),
      },
      setRefreshRateReply: response ?? null,
    };
  }

  try {
    await surface.start();
    await cdp.send('Page.startScreencast', {
      format: 'png', maxFramesInFlight: 1, bloodSurface: surface.key,
      bloodIncremental: true, bloodSnapScroll: true, bloodScrollbars: true,
      bloodRefreshMilliHz: 30000,
    });
    await page.goto(`${origin}/?mode=refresh-light&nonce=${randomBytes(4).toString('hex')}`, {waitUntil: 'load', timeout: 60000});
    const animateDeadline = performance.now() + 10000;
    let ticks = 0;
    while (performance.now() < animateDeadline) {
      ticks = await page.evaluate(() => window.__ticks ?? 0);
      if (ticks >= 4) break;
      await delay(10);
    }
    assert.ok(ticks >= 4, `refresh fixture did not animate (ticks=${ticks})`);
    await waitFor(() => frames.length > 0, 15000, 'refresh initial frame');

    const phases = {};
    // Page.startScreencast bloodRefreshMilliHz alone: 30 Hz (~33.33 ms).
    phases.start30000 = await measure('start-30000', 30000);
    phases.live59940 = await measure('live-59940', 59940, await setRefreshRate(cdp, 59940));
    phases.live60000 = await measure('live-60000', 60000, await setRefreshRate(cdp, 60000));

    const standardRefs = () => [phases.start30000, phases.live59940, phases.live60000]
      .every(phase => standardCadenceStatus(phase) === 'achieved');
    const reply120000 = await setRefreshRate(cdp, 120000);
    const highAttempts = [];
    for (let attempt = 1; attempt <= REFRESH_HIGH_ATTEMPTS; attempt++) {
      const label = attempt === 1 ? 'live-120000' : `live-120000-retry${attempt - 1}`;
      const sample = await measure(label, 120000, reply120000);
      annotateHighRefresh(sample, standardRefs());
      highAttempts.push(sample);
      if (!sample.classification.startsWith('inconclusive')) break;
    }
    phases.restore30000 = await measure('restore-30000', 30000, await setRefreshRate(cdp, 30000));

    const standardPhases = [phases.start30000, phases.live59940, phases.live60000, phases.restore30000];
    for (const phase of standardPhases) phase.classification = standardCadenceStatus(phase);
    const referencesHealthy = standardPhases.every(phase => phase.classification === 'achieved');
    for (const attempt of highAttempts) annotateHighRefresh(attempt, referencesHealthy);
    phases.live120000 = highAttempts[highAttempts.length - 1];

    for (const phase of [phases.start30000, phases.live59940, phases.live60000, ...highAttempts, phases.restore30000]) {
      console.log('PERF_REFRESH ' + JSON.stringify(phase));
    }

    for (const phase of [...standardPhases, ...highAttempts]) {
      assert.ok(phase.intervals >= 10, `${phase.phase}: only ${phase.intervals} frame intervals measured`);
    }
    assert.equal(fallbackFrames, 0, 'refresh: unexpected PNG screencast fallback');
    assert.equal(ackErrors, 0, 'refresh: frame ACK errors');

    for (const phase of standardPhases) {
      assert.equal(phase.classification, 'achieved',
        `${phase.phase}: median ${phase.frameIntervalMs.p50} ms vs nominal ${phase.nominalIntervalMs} ms (pass boundary ${phase.passBoundaryMs} ms, classification=${phase.classification})`);
    }

    const high = phases.live120000;
    const highP50 = high.frameIntervalMs.p50;
    assert.notEqual(high.classification, 'residual-16ms-cap',
      `FAIL: live bloodRefreshMilliHz=120000 measured median ${highP50} ms (${high.observedHz} Hz), matching the residual ${REFRESH_RESIDUAL_CAP_MS} ms cap (~${(1000 / REFRESH_RESIDUAL_CAP_MS).toFixed(1)} Hz) while all standard cadences were healthy; expected ~${high.nominalIntervalMs} ms (120 Hz), not a ~60 Hz pass`);
    assert.equal(high.classification, 'achieved',
      `${high.classification.startsWith('inconclusive') ? 'INCONCLUSIVE' : 'FAIL'}: live bloodRefreshMilliHz=120000 measured median ${highP50} ms (${high.observedHz} Hz), expected <= ${high.passBoundaryMs} ms (~${high.nominalIntervalMs} ms / 120 Hz); classification=${high.classification}${high.classification === 'inconclusive-overloaded' ? ' (machine could not sustain 120 Hz; not a pass)' : ''}`);

    console.log(`PASS: refresh cadence start=30000 ${phases.start30000.frameIntervalMs.p50.toFixed(2)} ms, live=59940 ${phases.live59940.frameIntervalMs.p50.toFixed(2)} ms, live=60000 ${phases.live60000.frameIntervalMs.p50.toFixed(2)} ms, live=120000 ${highP50.toFixed(2)} ms (${high.observedHz} Hz observed, requested=${high.requestedHz} Hz, band=${high.cadenceBand}, claimsTargetHz=${high.claimsTargetHz}, attempts=${highAttempts.length}), restore=30000 ${phases.restore30000.frameIntervalMs.p50.toFixed(2)} ms`);
  } finally {
    try { await cdp.send('Page.stopScreencast'); } catch {}
    await Promise.all([...pendingAcks]);
    await surface.close();
    try { await cdp.detach(); } catch {}
  }
}

async function runPreviewOnlyCheck(page, origin) {
  console.log(`PREVIEW executable: ${exe}`);
  const surface = new SharedSurface();
  const cdp = await page.createCDPSession();
  const frames = [];
  const previews = [];
  const fallbackFrames = [];
  const pendingAcks = new Set();
  let ackErrors = 0;
  let holdNext = true;
  let heldFrame = null;
  let nextHeld = null;
  let heldAcked = false;
  let nextAcked = false;
  let stopped = false;
  function ack(sessionId) {
    const p = cdp.send('Page.screencastFrameAck', {sessionId})
      .catch(() => { ackErrors++; })
      .finally(() => pendingAcks.delete(p));
    pendingAcks.add(p);
    return p;
  }
  cdp.on('Blood.frame', ev => {
    const frame = {
      t: performance.now(),
      sessionId: Number(ev.sessionId),
      ...normalizeFrameMeta(ev, HEIGHT),
    };
    frames.push(frame);
    if (stopped) return;
    if (holdNext && heldFrame === null) {
      // Explicitly withhold Page.screencastFrameAck for the direct base frame.
      heldFrame = frame;
      holdNext = false;
      return;
    }
    if (holdNext && nextHeld === null) {
      // Also hold the reconciling frame until its mapping has been read.
      nextHeld = frame;
      holdNext = false;
      return;
    }
    ack(frame.sessionId);
  });
  cdp.on('Page.screencastFrame', ev => {
    fallbackFrames.push({t: performance.now()});
    if (!stopped) ack(ev.sessionId);
  });
  cdp.on('Blood.scrollPreview', ev => {
    previews.push({
      t: performance.now(),
      baseFrameId: Number(ev.baseFrameId),
      scrollRows: Number(ev.scrollRows),
      scrollTopRows: Number(ev.scrollTopRows ?? 0),
      scrollBottomRows: Number(ev.scrollBottomRows ?? 0),
    });
  });
  async function wheel() {
    await cdp.send('Input.dispatchMouseEvent', {
      type: 'mouseWheel', x: WIDTH / 2, y: HEIGHT / 2, deltaX: 0, deltaY: WHEEL_DELTA,
    });
  }
  async function bounded(promise, ms) {
    let timer;
    try {
      return await Promise.race([promise, new Promise(resolve => { timer = setTimeout(resolve, ms); })]);
    } finally {
      clearTimeout(timer);
    }
  }

  try {
    await surface.start();
    await page.goto(`${origin}/?mode=plain&nonce=${randomBytes(4).toString('hex')}`, {waitUntil: 'load', timeout: 60000});
    await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
    assert.equal(await page.evaluate(() => scrollY), 0, 'preview: fixture did not start at scrollY 0');
    await cdp.send('Page.startScreencast', {
      format: 'png', maxFramesInFlight: 1, bloodSurface: surface.key,
      bloodIncremental: true, bloodSnapScroll: true, bloodScrollbars: true,
    });
    await waitFor(() => heldFrame !== null || fallbackFrames.length > 0, 10000, 'preview held direct frame');
    assert.equal(fallbackFrames.length, 0, 'preview: unexpected PNG screencast fallback');
    assert.ok(heldFrame !== null, 'preview: no direct Blood.frame was emitted to hold');
    assert.equal(frames.length, 1, 'preview: more than one frame arrived before the base was held');
    assert.equal(heldFrame.width, WIDTH, `preview: held frame width ${heldFrame.width}`);
    assert.equal(heldFrame.height, HEIGHT, `preview: held frame height ${heldFrame.height}`);
    assert.equal(heldFrame.scrollRows, 0, 'preview: initial base frame should not be shifted');
    assert.equal(previews.length, 0, 'preview: unexpected preview before any wheel input');
    const baseId = heldFrame.sessionId;
    assert.ok(Number.isInteger(baseId) && baseId > 0, `preview: bad base frame id ${baseId}`);
    const basePixels = await surface.read();

    await wheel();
    await waitFor(() => previews.length >= 1, 8000, 'first Blood.scrollPreview');
    const firstPreview = previews[0];
    assert.equal(firstPreview.baseFrameId, baseId, `preview: first baseFrameId ${firstPreview.baseFrameId} != ${baseId}`);
    assert.equal(firstPreview.scrollRows, WHEEL_DELTA, `preview: first scrollRows ${firstPreview.scrollRows} != ${WHEEL_DELTA}`);
    assert.equal(firstPreview.scrollTopRows, heldFrame.scrollTopRows, 'preview: first scrollTopRows bands');
    assert.equal(firstPreview.scrollBottomRows, heldFrame.scrollBottomRows, 'preview: first scrollBottomRows bands');
    assert.equal(frames.length, 1, 'preview: authoritative frame arrived before the held ACK was released');
    assert.equal(await page.evaluate(() => scrollY), WHEEL_DELTA, 'preview: first wheel did not scroll the page');

    await wheel();
    await waitFor(() => previews.length >= 2, 8000, 'second Blood.scrollPreview');
    const secondPreview = previews[1];
    assert.equal(secondPreview.baseFrameId, baseId, `preview: second baseFrameId ${secondPreview.baseFrameId} != ${baseId}`);
    assert.equal(secondPreview.scrollRows, WHEEL_DELTA * 2, `preview: second scrollRows ${secondPreview.scrollRows} != ${WHEEL_DELTA * 2}`);
    assert.equal(secondPreview.scrollTopRows, heldFrame.scrollTopRows, 'preview: second scrollTopRows bands');
    assert.equal(secondPreview.scrollBottomRows, heldFrame.scrollBottomRows, 'preview: second scrollBottomRows bands');
    assert.equal(frames.length, 1, 'preview: authoritative frame arrived before the held ACK was released');
    assert.equal(await page.evaluate(() => scrollY), WHEEL_DELTA * 2, 'preview: second wheel did not scroll the page');

    // Release the held ACK; the next authoritative Blood.frame must reconcile
    // the mapping against the base frame it previewed from.
    holdNext = true;
    heldAcked = true;
    await ack(heldFrame.sessionId);
    await waitFor(() => nextHeld !== null || fallbackFrames.length > 0, 10000, 'reconciling authoritative frame');
    assert.equal(fallbackFrames.length, 0, 'preview: unexpected PNG screencast fallback after release');
    assert.ok(nextHeld !== null, 'preview: no authoritative Blood.frame after releasing the held ACK');
    assert.ok(nextHeld.t >= secondPreview.t, 'preview: authoritative frame arrived before the last preview');
    assert.ok(nextHeld.sessionId > baseId, `preview: next frame id ${nextHeld.sessionId} did not advance from ${baseId}`);
    assert.equal(await page.evaluate(() => scrollY), WHEEL_DELTA * 2, 'preview: page position changed after release');
    const actual = await surface.read();
    const reconstructed = reconstructFrame(basePixels, actual, nextHeld);
    compareFrames(reconstructed, actual, 'preview authoritative mapping reconciliation');
    nextAcked = true;
    await ack(nextHeld.sessionId);
    assert.equal(ackErrors, 0, 'preview: frame ACK errors');
    console.log(`PASS: --preview-only baseFrameId=${baseId}, firstScrollRows=${firstPreview.scrollRows}, secondScrollRows=${secondPreview.scrollRows}, nextFrameId=${nextHeld.sessionId}, nextScrollRows=${nextHeld.scrollRows}`);
  } finally {
    stopped = true;
    if (heldFrame !== null && !heldAcked) { heldAcked = true; ack(heldFrame.sessionId); }
    if (nextHeld !== null && !nextAcked) { nextAcked = true; ack(nextHeld.sessionId); }
    try { await bounded(cdp.send('Page.stopScreencast').catch(() => {}), 3000); } catch {}
    await bounded(Promise.allSettled([...pendingAcks]), 3000);
    await surface.close();
    try { await cdp.detach(); } catch {}
  }
}

async function main() {
  selfTestReconstruction();
  const originServer = http.createServer((req, res) => {
    const target = new URL(req.url, 'http://127.0.0.1');
    const mode = target.searchParams.get('mode') || 'plain';
    res.writeHead(200, {'Content-Type': 'text/html; charset=utf-8', 'Cache-Control': 'no-store'});
    res.end(fixtureHtml(mode));
  });
  originServer.listen(0, '127.0.0.1');
  await once(originServer, 'listening');
  const origin = `http://127.0.0.1:${originServer.address().port}`;
  let launched, browser, perfPage, visualPage, refPage;
  try {
    // Always the normal production launch: --refresh-rate must detect any
    // hidden upstream page-frame cadence cap, not bypass it with a flag.
    launched = await launchEngine();
    browser = await puppeteer.connect({
      browserWSEndpoint: launched.ws,
      defaultViewport: {width: WIDTH, height: HEIGHT, deviceScaleFactor: 1},
      protocolTimeout: 120000,
    });
    if (previewOnlyMode) {
      perfPage = await browser.newPage();
      try {
        await runPreviewOnlyCheck(perfPage, origin);
      } finally {
        await perfPage.close();
      }
      return;
    }
    if (refreshRateMode) {
      perfPage = await browser.newPage();
      try {
        await runRefreshRateCheck(perfPage, origin);
      } finally {
        await perfPage.close();
      }
      return;
    }
    perfPage = await browser.newPage();
    await runPerformance(perfPage, origin);
    await perfPage.close();

    visualPage = await browser.newPage();
    const plain = await collectIncrementalCheckpoints(visualPage, origin, 'plain', [
      {name: 'down', wheel: 5, deltaY: 80},
      {name: 'up', wheel: 3, deltaY: -80},
      {name: 'down-again', wheel: 2, deltaY: 80},
    ]);
    assert.ok(plain.reusedFrames > 0, 'plain fixture did not exercise incremental scroll reuse');
    assert.ok(plain.positiveScrollRows > 0, 'plain fixture did not exercise positive scrollRows');
    assert.ok(plain.negativeScrollRows > 0, 'plain fixture did not exercise negative scrollRows');
    await visualPage.close();

    visualPage = await browser.newPage();
    const stationary = await collectIncrementalCheckpoints(visualPage, origin, 'stationary', [
      {name: 'down', wheel: 5, deltaY: 80},
      {name: 'up', wheel: 3, deltaY: -80},
      {name: 'down-again', wheel: 2, deltaY: 80},
    ]);
    if (requireStationary) {
      assert.ok(stationary.reusedFrames > 0, '--require-stationary: no reused Blood.frame');
      assert.ok(stationary.positiveScrollRows > 0, '--require-stationary: no positive scrollRows frame');
      assert.ok(stationary.negativeScrollRows > 0, '--require-stationary: no negative scrollRows frame');
      assert.ok(stationary.stationaryTop > 0, '--require-stationary: no nonzero scrollTopRows metadata');
      assert.ok(stationary.stationaryBottom > 0, '--require-stationary: no nonzero scrollBottomRows metadata');
      assert.ok(stationary.stationaryBoth > 0, '--require-stationary: no reused frame with both stationary bands');
      console.log(`PASS: --require-stationary observed reuse=${stationary.reusedFrames}, +scrollRows=${stationary.positiveScrollRows}, -scrollRows=${stationary.negativeScrollRows}, topRows=${JSON.stringify(stationary.stationaryTopValues)}, bottomRows=${JSON.stringify(stationary.stationaryBottomValues)}, both=${stationary.stationaryBoth}`);
    }
    await visualPage.close();

    visualPage = await browser.newPage();
    const visual = await collectIncrementalCheckpoints(visualPage, origin, 'visual', [
      {name: 'down', wheel: 8, deltaY: 80},
      {name: 'up', wheel: 4, deltaY: -80},
      {name: 'dynamic-1', stage: 1},
      {name: 'down-after-dynamic', wheel: 5, deltaY: 80},
      {name: 'dynamic-2', stage: 2},
      {name: 'up-after-dynamic', wheel: 3, deltaY: -80},
    ]);
    await visualPage.close();

    const allCheckpoints = [...plain.checkpoints, ...stationary.checkpoints, ...visual.checkpoints];
    console.log(`PASS: reconstructed full shared viewport matched on every frame (plain frames=${plain.frames.length}, reuse=${plain.reusedFrames}, +scrollRows=${plain.positiveScrollRows}, -scrollRows=${plain.negativeScrollRows}; stationary frames=${stationary.frames.length}, reuse=${stationary.reusedFrames}, +scrollRows=${stationary.positiveScrollRows}, -scrollRows=${stationary.negativeScrollRows}, topRows=${stationary.stationaryTop}, bottomRows=${stationary.stationaryBottom}, both=${stationary.stationaryBoth}, topValues=${JSON.stringify(stationary.stationaryTopValues)}, bottomValues=${JSON.stringify(stationary.stationaryBottomValues)}; visual frames=${visual.frames.length}, reuse=${visual.reusedFrames}, stationaryTopMeta=${visual.stationaryTop}, stationaryBottomMeta=${visual.stationaryBottom})`);
    refPage = await browser.newPage();
    await verifyFreshReferences(refPage, origin, allCheckpoints);
    await refPage.close();
    console.log('PASS: scroll performance and shared-pixel correctness');
  } finally {
    try { await browser?.disconnect(); } catch {}
    if (launched && launched.server.exitCode === null) launched.server.kill();
    if (launched) await launched.exit.catch(() => {});
    originServer.close();
    originServer.closeAllConnections?.();
  }
}

await main();
