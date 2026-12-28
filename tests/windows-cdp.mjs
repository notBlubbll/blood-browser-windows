// Launch only the specified Blood Browser executable. Each smoke run uses
// a fresh Puppeteer client, while the parent and its browser ID stay alive.
import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

const exe = resolve(process.argv[2] ?? 'out/blood-browser-windows-x64.exe');
const smoke = fileURLToPath(new URL('./puppeteer-smoke.mjs', import.meta.url));
const env = { ...process.env };
delete env.BLOOD_BROWSER_TOKEN;
const server = spawn(exe, ['serve', '--cdp', '--port', '0'], {
  env, stdio: ['ignore', 'inherit', 'pipe'],
});
const exited = once(server, 'exit');
let timer;
try {
  const ws = await new Promise((ok, fail) => {
    let output = '';
    timer = setTimeout(() => fail(Error('No DevTools URL in 15s')), 15000);
    exited.then(([code]) => fail(Error(`Server exited: ${code}`)), fail);
    server.stderr.on('data', chunk => {
      process.stderr.write(chunk);
      output = (output + chunk).slice(-4096);
      const m = output.match(/DevTools listening on (ws:\/\/127\.0\.0\.1:\d+\/devtools\/browser\/\S+)\s/);
      if (m) ok(new URL(m[1]));
    });
  });
  clearTimeout(timer);
  const origin = `http://${ws.host}`;
  for (let i = 0; i < 2; i++) {
    const { stdout } = await promisify(execFile)(process.execPath, [smoke, origin], { timeout: 90000 });
    process.stdout.write(stdout);
    const response = await fetch(`${origin}/json/version`, { signal: AbortSignal.timeout(5000) });
    assert.equal((await response.json()).webSocketDebuggerUrl, ws.href);
    assert.equal(server.exitCode, null);
  }
  console.log(`PASS: two clients used Blood Browser PID ${server.pid}`);
} finally {
  clearTimeout(timer);
  if (server.pid && server.exitCode === null) server.kill();
  if (server.pid) await exited;
}
