// Exercise the real child process boundary on a dedicated local test server.
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import { resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import puppeteer from 'puppeteer-core';

const exe = resolve(process.argv[2] ?? 'out/blood-browser-windows-x64.exe');
const env = { ...process.env };
delete env.BLOOD_BROWSER_TOKEN;
const server = spawn(exe, ['serve', '--cdp', '--port', '0', '--no-first-page'],
  { env, stdio: ['ignore', 'inherit', 'pipe'] });
const exit = once(server, 'exit');
function children() {
  const command = `Get-CimInstance Win32_Process -Filter "ParentProcessId=${server.pid}" |
    Where-Object { $_.CommandLine -match ' __cdp-page$' } |
    Select-Object -ExpandProperty ProcessId`;
  return execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', command],
    { timeout: 15000, encoding: 'utf8' }).trim().split(/\s+/).filter(Boolean).map(Number);
}
async function expectExit(pid) {
  for (let i = 0; i < 50; i++) {
    try { process.kill(pid, 0); } catch (e) {
      if (e.code === 'ESRCH') return;
      throw e;
    }
    await delay(100);
  }
  assert.fail(`Page process ${pid} survived`);
}
let browser, timer;
try {
  const ws = await new Promise((ok, fail) => {
    let output = '';
    timer = setTimeout(() => fail(Error('No DevTools URL in 15s')), 15000);
    exit.then(([code]) => fail(Error(`Server exited: ${code}`)), fail);
    server.stderr.on('data', chunk => {
      process.stderr.write(chunk);
      output = (output + chunk).slice(-4096);
      const m = output.match(/DevTools listening on (ws:\/\/127\.0\.0\.1:\d+\/devtools\/browser\/\S+)\s/);
      if (m) ok(m[1]);
    });
  });
  clearTimeout(timer);
  browser = await puppeteer.connect({ browserWSEndpoint: ws, protocolTimeout: 15000 });
  const first = await browser.newPage();
  assert.equal(await first.evaluate(() => 21 * 2), 42);
  const workers = children();
  assert.equal(workers.length, 1);
  await first.close();
  await expectExit(workers[0]);
  console.log('PASS: closing a page stops its process');
  const victim = await browser.newPage();
  victim.on('error', () => {});
  const targets = children();
  assert.equal(targets.length, 1);
  process.kill(targets[0]);
  await expectExit(targets[0]);
  const fresh = await browser.newPage();
  assert.equal(await fresh.evaluate(() => 6 * 7), 42);
  console.log('PASS: server accepted a page after a worker crash');
  const remaining = children();
  assert.equal(remaining.length, 1);
  server.kill();
  await exit;
  await expectExit(remaining[0]);
  console.log('PASS: abrupt server shutdown terminated the active worker');
} finally {
  clearTimeout(timer);
  if (server.pid && server.exitCode === null && !server.killed) server.kill();
  if (server.pid) await exit;
  await browser?.disconnect();
}
