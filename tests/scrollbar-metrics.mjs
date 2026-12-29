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
  // A solid background may not produce a second PNG. The geometry channel
  // must still report a new offset, and an obsolete loader must do nothing.
  const nextBars = () => new Promise((ok, fail) => {
    timer = setTimeout(() => fail(Error('No Blood.scrollbars event')), 5000);
    cdp.once('Blood.scrollbars', event => { clearTimeout(timer); ok(event); });
  });
  cdp.on('Page.screencastFrame', ({sessionId}) => {
    cdp.send('Page.screencastFrameAck', {sessionId}).catch(() => {});
  });
  const first = nextBars();
  await cdp.send('Page.startScreencast', {format:'png', bloodScrollbars:true});
  const {loader, bars} = await first;
  assert.ok(loader);
  assert.equal(bars.length, 1);
  assert.equal(bars[0].node, 0);
  assert.deepEqual(bars[0].metrics,[0,0,640,400,622,3000,622,400,0,0,18,0]);
  const drag = (loader,offset) => cdp.send('Blood.scrollTo', {loader,node:0,vertical:true,offset});
  await drag('obsolete', 400);
  assert.equal(await page.evaluate(() => scrollY), 0);
  // Let the last script task settle. A CDP evaluation after the drag would
  // itself wake the page and mask a missing frame request on an idle page.
  await page.evaluate(() => addEventListener('scroll', () => {
    console.log('scroll-offset:' + scrollY);
  }, {once: true}));
  await new Promise(resolve => setTimeout(resolve, 350));
  const reported = new Promise((ok, fail) => {
    const alarm = setTimeout(() => fail(Error('No scroll event on idle page')), 5000);
    page.once('console', message => { clearTimeout(alarm); ok(message); });
  });
  const scrolled = nextBars();
  await drag(loader, 400);
  const [geometry, message] = await Promise.all([scrolled, reported]);
  assert.equal(geometry.bars[0].metrics[9], 400);
  assert.equal(message.text(), 'scroll-offset:400');
  assert.equal(await page.evaluate(() => scrollY), 400);
  const styled = nextBars();
  await page.evaluate(() => {
    document.documentElement.style.cssText = 'scrollbar-color:#776633 #22aaee;color-scheme:dark';
  });
  const [bar] = (await styled).bars;
  assert.equal(bar.dark,true);
  assert.equal(bar.colors,true);
  assert.equal(bar.thumb,0xff776633);
  assert.equal(bar.track,0xff22aaee);
  await cdp.send('Page.stopScreencast');
  await drag(loader, 0);
  await page.evaluate(() => document.documentElement.style.cssText = '');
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
  await set(classic);
  for (const [css, width, height] of [
    ['::-webkit-scrollbar{display:none}', 640, 400],
    ['::-webkit-scrollbar{width:7px}', 633, 400],
    ['html{overflow:scroll}body{height:5px}', 622, 382],
    ['html{overflow:clip}', 640, 400],
    ['html{overflow-x:auto}body{width:780px;height:5px}', 640, 382],
  ]) {
    await page.goto('data:text/html,' + encodeURIComponent(
      `<!doctype html><style>body{margin:0;height:3000px}${css}</style>`));
    assert.deepEqual(await size(), [640,400,width,height], css);
  }
  console.log('PASS: headless, desktop, idle scroll event, geometry, loader guard, colors, nested gutters, CSS visibility, overlay, keyboard and cancellation');
} finally {
  clearTimeout(timer);
  browser?.disconnect();
  if (server.pid && server.exitCode === null) server.kill();
  if (server.pid) await exit;
}
