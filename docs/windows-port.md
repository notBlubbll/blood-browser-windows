# Native Windows CDP port

The first milestone is a persistent `blood-browser.exe serve --cdp --port 9222` that accepts successive `puppeteer.connect({browserURL})` clients. Keep one server process alive. Start a child for each new page and allow repeated navigations within that page. Reusing the same child for unrelated pages can wait until cleanup is measurable.

This is a proposed design. Paths below refer to [upstream 658e97f](https://github.com/context-dot-dev/blood-browser/tree/658e97f65d88883c766573f0af973c47211acc61/pkg/app) under `pkg/app/`. The matching [Blood standard library](https://github.com/anomalyco/blood/tree/v0.0.21/std) is version 0.0.21. Recheck the APIs when updating the source.

## What to reuse

Keep the upstream renderer, network stack, Windows certificate helper, CDP dispatch tables, WebSocket listener and page framing. Windows already renders individual pages. The missing integration sits between the server and its children. For example, [pool.blood:119–151](https://github.com/context-dot-dev/blood-browser/blob/658e97f65d88883c766573f0af973c47211acc61/pkg/app/pool.blood#L119-L151) creates a Unix socket pair, duplicates one endpoint onto descriptor 0 and starts the child with POSIX spawn actions. Simply removing the CLI guards would make those paths reachable.

## First patch series

1. **Isolate child transport.** Move spawn, read, write, shutdown and close operations behind a small interface. Begin with the existing Unix behavior. Update `worker.blood:77–126`, `cdp_page.blood:292–294` and `cdp_cycle.blood:34–79,98–110,146–200,341` to pass the actual channel into `Line.open`, the reader and the writer. Preserve frame boundaries, short reads/writes, backpressure and EOF. Run the existing Unix CDP tests before adding Windows behavior.
2. **Implement and test a Windows channel.** Evaluate `std.sys.spawn_io` (`std/sys/process/capture.blood`) with an owned child handle and a dedicated loopback socket. Blood's Windows poller uses `WSAPoll` (`std/sys/pal/win/poll.blood`), which accepts sockets only. Use `std.sys.Net` for socket operations; Blood's descriptors are indexes into its own Windows handle table. Retain the current child environment filtering. Bind the internal listener to an ephemeral loopback port and authenticate just the intended child before accepting frames. Use a private inherited channel for bootstrap data. Close the listener on success or timeout. Verify the spawn API supports the required inheritance and lifecycle before committing to this design.
3. **Own child lifetimes.** Replace POSIX wait/kill in `cdp_front.blood` (`stop_page`, `reap`, `serve_profile`), `cdp_target.blood` (`page_crashed`) and `cdp_pool.blood` (`discard_spare`). Keep process handles until exit is observed. Socket EOF alone cannot confirm exit. Exercise timeout, cancellation, crash and server exit. Check Windows Job Object ownership and kill-on-close semantics so children cannot outlive a failed server. Replace POSIX limits in `worker.blood:206–216` with Windows enforcement and document any unsupported limits.
4. **Wire up page assignment.** Update `cdp_front.blood` (`put`, `peer_event`, `assign_page`, `accept_peers`) to use the transport. Start with `process_per_page = true` in `cdp_cli.blood`. Keep the Linux prepared-page launcher off and skip `prime_pool` and `park_page`. `cdp_cycle.blood:282–296` checks `/proc/self/fd` or `/dev/fd` before reusing a child. Windows needs its own resource baseline first.
5. **Expose the supported command.** Only after the channel and cleanup tests pass, enable the `CDP_PAGE_ARG` and CDP server branches in [main.blood:13–53](https://github.com/context-dot-dev/blood-browser/blob/658e97f65d88883c766573f0af973c47211acc61/pkg/app/main.blood#L13-L53). Preserve `__windows_root`. Leave plain HTTP `serve`, WebDriver, MCP, `--remote-debugging-pipe` and pooled workers gated. Review `package.blood` FFI declarations and function capability requirements as new code becomes reachable. Test Ctrl+C while the server is idle.

## Acceptance on Windows x64

Build the patched CLI using the [build instructions](../README.md#build-and-test). Verify `version`, `doctor` and the existing upstream Windows CLI smoke suite first. In a separate terminal, launch the future server on a private test machine:

```powershell
.\out\blood-browser-windows-x64.exe serve --cdp --port 9222
```

From the port repository:

```powershell
npm ci --ignore-scripts
npm run smoke
npm run smoke
```

Both runs must connect to the same server. Each creates its own page, loads two distinct local documents with JavaScript and an embedded image, checks Base64 PNG output, closes its page, disconnects and probes `/json/version`. The timed interval begins immediately before the second navigation and ends when the Base64 screenshot arrives. Browser launch, connection, warm-up and assertions are outside that interval.

Separately verify that a hung page times out, a child crash leaves the server usable, no child survives shutdown, and handle count and memory stay bounded across repeated connections. Compare screenshot pixels with a known fixture before treating faster timing as an improvement. A Chromium run only validates the test harness.

## Follow-up patches

- **HTTP service:** port `serve.blood` and the worker pool in `pool.blood`. Use buffered transfers on Windows where `pool_payload.blood` uses Linux `memfd_create`, `pipe2`, `splice` or `sendfile`. Replace `/proc` memory sampling with Windows process metrics. Update the Windows `serve` expectation in `tests/smoke/smoke.mjs:139–143` when support lands.
- **Reuse and unattended operation:** verify handle and memory baselines, cross-page cleanup and worker retirement before enabling spares. Measure process startup, browser connection, same-page navigation, paint and Base64 delivery separately. Add restart supervision only after long-running tests pass.
