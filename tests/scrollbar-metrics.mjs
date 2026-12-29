// Exercise the engine independently of the D3D12 page overlay.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { resolve } from 'node:path';
import puppeteer from 'puppeteer-core';

const server = spawn(resolve(process.argv[2] ?? 'out/Blood Desktop/blood-browser-windows-x64.exe'),
  ['serve', '--cdp', '--port', '0'], { stdio: ['ignore', 'ignore', 'pipe'] });
const exit = once(server, 'exit');
let browser, timer;
try {
  const browserWSEndpoint = await new Promise((ok, fail) => {
    let output = '';
    timer = setTimeout(() => fail(Error('No DevTools endpoint')), 15000);
    exit.then(() => fail(Error('Unexpected exit')), fail);
    server.stderr.on('data', chunk => {
      output = (output + chunk).slice(-4096);
      const m = output.match(/DevTools listening on (ws:\/\/127\.0\.0\.1:\d+\/devtools\/browser\/\S+)\s/);
      if (m) ok(m[1]);
    });
  });
  clearTimeout(timer);
  browser = await puppeteer.connect({ browserWSEndpoint, defaultViewport: null });
  const page = await browser.newPage();
  const cdp = await page.createCDPSession();
  const metrics = {width: 640, height: 400, deviceScaleFactor: 1, mobile: false};
  const set = extra => cdp.send('Emulation.setDeviceMetricsOverride', {...metrics, ...extra});
  const size = () => page.evaluate(() => [innerWidth, innerHeight,
    document.documentElement.clientWidth, document.documentElement.clientHeight]);
  await set({});
  await page.goto('data:text/html,' + encodeURIComponent(
    '<!doctype html><style>body{margin:0;height:3000px}</style>'));
  assert.deepEqual(await size(), [640,400,640,400]);
  // Deliberately nonstandard test widths catch hard-coded geometry.
  const classic = {bloodScrollbarWidth:18, bloodScrollbarThin:9};
  await set(classic);
  assert.deepEqual(await size(), [640,400,622,400]);
  await page.evaluate(() => document.body.style.width = '637px');
  assert.deepEqual(await size(), [640,400,622,382]);
  await page.evaluate(() => document.documentElement.style.scrollbarWidth = 'thin');
  assert.deepEqual(await size(), [640,400,631,391]);
  await page.evaluate(() => document.documentElement.style.scrollbarWidth = 'none');
  assert.deepEqual(await size(), [640,400,640,400]);
  await page.evaluate(() => {
    document.documentElement.style.scrollbarWidth = 'auto';
    document.body.style.width = 'auto';
    document.body.style.overflow = 'hidden';
  });
  assert.deepEqual(await size(), [640,400,640,400]);
  await page.evaluate(() => document.body.style.overflow = 'visible');
  await page.evaluate(() => document.body.style.height = '100px');
  assert.deepEqual(await size(), [640,400,640,400]);
  const nested = () => page.evaluate(() => {
    const box = document.querySelector('section');
    return [box.clientWidth, box.clientHeight, box.firstChild.offsetWidth];
  });
  await page.evaluate(() => {
    document.body.innerHTML = '<section style="width:220px;height:80px;overflow:auto"><div style="height:600px"></div></section>';
  });
  assert.deepEqual(await nested(), [202,80,202]);
  await page.evaluate(() => document.querySelector('section div').style.width = '210px');
  assert.deepEqual(await nested(), [202,62,210]);
  await page.evaluate(() => document.querySelector('section').style.scrollbarWidth = 'none');
  assert.deepEqual(await nested(), [220,80,210]);
  await page.evaluate(() => document.body.innerHTML = '');
  await page.evaluate(() => document.body.style.height = '3000px');
  assert.deepEqual(await size(), [640,400,622,400]);
  await set({...classic, bloodOverlay:true});
  assert.deepEqual(await size(), [640,400,640,400]);
  await page.keyboard.press('PageDown');
  assert.equal(await page.evaluate(() => scrollY), 350);
  await page.keyboard.press('Home');
  assert.equal(await page.evaluate(() => scrollY), 0);
  await page.evaluate(() => addEventListener('keydown', e => e.preventDefault()));
  await page.keyboard.press('End');
  assert.equal(await page.evaluate(() => scrollY), 0);
  console.log('PASS: headless, desktop, cross-axis, thin, none, hidden, overlay, keyboard and cancellation');
} finally {
  clearTimeout(timer);
  browser?.disconnect();
  if (server.pid && server.exitCode === null) server.kill();
  if (server.pid) await exit;
}
