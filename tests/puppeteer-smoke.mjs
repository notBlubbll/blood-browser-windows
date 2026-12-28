// Node 20+. Connect to a running test server, leaving it alive for other clients.
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { writeFile } from 'node:fs/promises';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const endpoint = new URL(process.argv[2] || process.env.CDP_URL || 'http://127.0.0.1:9222');
assert.ok(['127.0.0.1', '[::1]', 'localhost'].includes(endpoint.hostname)
  && endpoint.protocol === 'http:' && !endpoint.username && !endpoint.password,
  'Use a loopback HTTP endpoint without credentials');

const icon = 'iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAYAAAAf8/9hAAAAIklEQVR4nGOQi+r5TwlmoJoBO+WsSMKjBowaMFwNGLDcCABTJApvQBeWLQAAAABJRU5ErkJggg==';
const viewport = { width: 640, height: 400, deviceScaleFactor: 1 };
const hits = new Set();
const server = http.createServer((request, response) => {
  const route = request.url;
  if (!['/warmup', '/second'].includes(route)) {
    response.writeHead(404).end();
    return;
  }
  hits.add(route);
  response.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', 'Cache-Control': 'no-store' });
  response.end(`<!doctype html><title>${route}</title>
    <style>body{background:${route === '/warmup' ? '#fff' : '#f4f1ea'};font:24px Arial}</style>
    <img id="icon" src="data:image/png;base64,${icon}">
    <h1>${route}</h1><p id="result">pending</p>
    <script>document.getElementById('result').textContent = 6 * 7</script>`);
});

async function capture(page, route) {
  const url = `http://127.0.0.1:${server.address().port}${route}`;
  const start = performance.now();
  const response = await page.goto(url, { waitUntil: 'load', timeout: 30000 });
  const loaded = performance.now();
  const base64 = await page.screenshot({ type: 'png', encoding: 'base64' });
  const end = performance.now();

  assert.equal(response?.status(), 200);
  assert.ok(hits.has(route));
  assert.equal(await page.title(), route);
  assert.deepEqual(await page.evaluate(() => [
    document.getElementById('result').textContent, document.getElementById('icon').naturalWidth,
  ]), ['42', 16]);
  assert.match(base64, /^iVBORw0KGgo/);
  const png = Buffer.from(base64, 'base64');
  assert.equal(png.readUInt32BE(16), viewport.width);
  assert.equal(png.readUInt32BE(20), viewport.height);
  assert.equal(png.subarray(-8, -4).toString('ascii'), 'IEND');
  return { base64, navigationMs: loaded - start, screenshotMs: end - loaded, totalMs: end - start };
}

server.listen(0, '127.0.0.1');
await once(server, 'listening');
let browser, page;
try {
  browser = await puppeteer.connect({
    browserURL: endpoint.origin, defaultViewport: viewport, protocolTimeout: 30000,
  });
  console.log('Connected to', await browser.version());
  page = await browser.newPage();
  const warmup = await capture(page, '/warmup');
  const count = Number(process.env.BB_SAMPLES ?? '1');
  assert.ok(Number.isInteger(count) && count >= 1 && count <= 1000);
  const samples = [];
  for (let i = 0; i < count; i++) {
    const { base64, ...timings } = await capture(page, '/second');
    assert.ok(warmup.base64 !== base64, 'Second navigation returned the first screenshot');
    samples.push(timings);
    if (!i && process.env.BB_CAPTURE) {
      await writeFile(`${process.env.BB_CAPTURE}.b64`, base64);
      await writeFile(`${process.env.BB_CAPTURE}.png`, Buffer.from(base64, 'base64'));
    }
  }
  console.log(JSON.stringify(samples[0]));
  if (count > 1) {
    const median = key => {
      const sorted = samples.map(s => s[key]).sort((a, b) => a - b);
      return (sorted[Math.floor((count - 1) / 2)] + sorted[Math.floor(count / 2)]) / 2;
    };
    console.log(JSON.stringify({ count, medianNavigationMs: median('navigationMs'),
      medianScreenshotMs: median('screenshotMs'), medianTotalMs: median('totalMs') }));
  }
} finally {
  try {
    await page?.close();
  } finally {
    server.close();
    server.closeAllConnections();
    await browser?.disconnect();
  }
}
const probe = await fetch(new URL('/json/version', endpoint), { signal: AbortSignal.timeout(5000) });
assert.equal(probe.status, 200, 'CDP server unavailable after disconnect');
console.log('PASS: CDP server is still running');
