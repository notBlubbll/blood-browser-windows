# Native Windows CDP

The [Windows CDP patch](../patches/0002-windows-cdp.patch) enables `serve --cdp` in the upstream Windows CLI. The program runs natively on Windows x64. The build workflow compiles it on Linux. The latest verified engine is [upstream 4d66cfb](https://github.com/context-dot-dev/blood-browser/tree/4d66cfb00b4dc40c9e0ac2b34c61bef052367d8b), verified by the successful [Windows engine build and Windows tests](https://github.com/notBlubbll/blood-browser-windows/actions/runs/52555434136). That run verifies the engine build and tests; the Blood Desktop shell changes are separate and are not included in those results. Earlier, the [verified build and Windows tests](https://github.com/notBlubbll/blood-browser-windows/actions/runs/52372922971) covered [upstream 658e97f](https://github.com/context-dot-dev/blood-browser/tree/658e97f65d88883c766573f0af973c47211acc61) and Blood 0.0.21.

## Operation

```powershell
.\out\blood-browser-windows-x64.exe serve --cdp --port 9222
```

Only loopback TCP listeners are supported. Keep the port private. Clients with access to the default unauthenticated listener can control a browser with access to local files and private networks. Use a dedicated test account and trusted pages. The process boundary provides crash recovery; the page runs with the caller's Windows privileges.

Keep the Puppeteer connection and page open across navigations to avoid worker startup and font discovery. Each client gets a private context by default. `browser.disconnect()` leaves the server running and releases the client's context. The upstream CDP implementation reports a Chrome-compatible product string. The executable launched by the tests is Blood Browser.

## Implementation

- `pkg/app/main.blood` and `cdp_cli.blood` enable the CDP server and its private child entry point. Windows forces `process_per_page`. Plain HTTP `serve`, WebDriver, MCP, remote debugging pipes and the Unix worker pool remain unsupported.
- `pkg/app/cdp_wire.blood` uses a temporary loopback listener for each new page. `packaging/windows/cdp_process.c` starts the same executable suspended, assigns it to a kill-on-close Job Object and forwards the port and a fresh 32-byte random value through a private, inherited pipe. Only allowlisted environment variables reach the child. The parent verifies the value before processing frames. The startup handshake runs synchronously, so a failed launch can delay other clients for several seconds.
- `packaging/windows/cdp_socket.c` maps Blood descriptors to nonblocking Winsock sockets. Blood retains socket ownership. `cdp_front.blood` uses the upstream poller, HTTP discovery and WebSocket dispatch. `cdp_cycle.blood` registers the page channel with the Windows poller. The renderer, page protocol and PNG encoder come from upstream.
- The supervisor tracks up to 32 page processes, including initial blank pages and children awaiting exit. The front loop reaps terminated processes and checks for Windows console events at least every 100 ms while idle. The Unix worker resource limits and process recycling are disabled. Job Objects enforce lifetime, without a hard Windows memory limit.

## Tests

From the repository root with Node.js 20+ and the executable in `out/`:

```powershell
npm ci --ignore-scripts
node tests/windows-cdp.mjs
node tests/windows-lifecycle.mjs
```

Both programs start and stop their own server on an ephemeral port. An optional first argument specifies the executable. The first test connects twice, verifies DOM, image dimensions and Base64 PNG data, and checks that the browser ID remains the same. The second test closes one page, forcibly stops another, verifies a new page can execute JavaScript, and stops the server with a live worker to check cleanup. A page crash message is expected in the second test.

For timings on a server you already launched, run:

```powershell
$env:BB_SAMPLES = '25'
$env:BB_CAPTURE = 'out\local-cdp'
npm run smoke
```

This writes `out/local-cdp.b64` and `out/local-cdp.png` from the first timed capture. Each sample navigates the same page to a local, uncached HTML document with JavaScript and an embedded image, then requests a 640×400 Base64 PNG. The total starts before navigation and ends on receipt of the screenshot. Startup, connection, warm-up, assertions and disk writes are excluded. Results depend on the fixture, machine and load. Long-running memory use, hung-page recovery and unattended service operation still need testing.

### Windows x64 test results

On the development machine with default font discovery, `BB_SAMPLES=100` and `node tests/windows-cdp.mjs` produced the following medians. Each client used a new page in the same server. Each column is calculated independently.

| Client | Navigation | Base64 screenshot | Total |
| --- | ---: | ---: | ---: |
| 1 | 7.29 ms | 6.69 ms | 14.06 ms |
| 2 | 6.79 ms | 6.44 ms | 13.23 ms |

The upstream `tests/smoke/smoke.mjs --js` suite passed 49 of 50 checks here. Its `depth: command line` fixture exceeded the default 5-second script settling limit, also reproduced on the pre-CDP baseline. With `--settle-ms 20000` added only to that fixture's `eval` invocation in a temporary copy, all 50 checks passed. The browser defaults and upstream tests are unchanged.
