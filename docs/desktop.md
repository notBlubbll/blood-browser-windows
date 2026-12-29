# Blood Desktop for Windows x64

Extract the ZIP into its own folder. Open `blood-desktop.exe` or run `.\blood-desktop.exe https://example.com/`. Keep `blood_controller.dll` and `blood-browser-windows-x64.exe` beside it. Use an x64 Windows 10/11 PC with AVX2, Direct3D 12 and the Microsoft Visual C++ x64 runtime. The app starts the server automatically.

The default window, controls, keyboard routing and page texture use Blood `pkg/ui`. `blood_controller.dll` is the Rust code shared with the optional `blood-egui.exe` OpenGL shell. It handles CDP, process lifetime, browser state and pixel transfer. The controller does no drawing. Run `blood-egui.exe` for the older UI or if Direct3D 12 is unavailable.

**Use trusted test pages only.** Blood Browser runs with your Windows account's privileges, has no security sandbox and uses an unaudited TLS implementation. Avoid passwords, payments and sensitive information. The shell dismisses page dialogs. It does not implement a download manager, permission prompts, full IME support or session restore. Audio and video playback are unavailable.

## Controls

| Shortcut | Action |
| --- | --- |
| Ctrl+L | Select the address bar. Press Enter to open an HTTP(S) URL or send a search to DuckDuckGo. Bare domains default to HTTPS. |
| Ctrl+T / Ctrl+Tab / Ctrl+W | Open, switch or close tabs. Closing the last tab exits. |
| Alt+Left / Alt+Right | Back / forward |
| Ctrl+R or F5 | Reload |
| Ctrl+D | Toggle the bookmark for the current web address. Open Bookmarks to view saved URLs. |
| Ctrl+H | Open the last 200 distinct web addresses seen in this session. |

Bookmarks are plain text in `%LOCALAPPDATA%\BloodDesktop\bookmarks.json`. Session history lives in memory. The new tab page is embedded HTML rendered by Blood. The engine starts with a random bearer token on a loopback port and stays running for the window's lifetime. Each tab uses a page process. Windows Job Objects clean up the engine and its workers when the desktop process exits.

Authenticated CDP blocks requests to private networks by default. For local development only, launch with `BLOOD_DESKTOP_ALLOW_PRIVATE=1` in the environment. This gives every tab in that window access to localhost and private network addresses. Close that window before visiting external sites.

## Rendering

The Windows port adds an optional `bloodSurface` parameter to `Page.startScreencast` with `format: "png"`. The shell creates a new 64 MiB pagefile-backed `Local\BloodFrame-<key>` mapping for the active tab. The key is 32 random lowercase hexadecimal characters. Blood copies top-down, premultiplied RGBA8 pixels there and sends `Blood.frame` over CDP with the key, width, height and frame number. The shell copies `width × height × 4` bytes before sending `Page.screencastFrameAck`. One frame can be outstanding. Each viewport dimension is capped at 4096.

Shared mode skips PNG encoding, Base64 and image transport over the socket. It still uses CPU rasterization, a memory copy and a GPU upload. A 16 ms minimum capture interval is a scheduling limit; achieved frame rate depends on page work. Canvas changes can take up to the engine's 250 ms recheck interval to be noticed. The status bar shows the active transport. If the mapping is unavailable the engine sends a standard PNG frame. Set `BLOOD_DESKTOP_PNG=1` to force that path. Ordinary CDP clients need no changes.

## Build and verify

Use Windows x64, PowerShell 7, stable Rust (MSVC), Visual Studio C++ Build Tools, a Windows SDK, Clang, LLD and Blood 0.0.21 (default location `$HOME\.blood`, override with `-BloodHome`). Extract the `windows-cli-candidate` artifact from the manual Windows workflow into `out\candidate` with its checksum, revision and licenses. From the repository root:

```powershell
pwsh -File scripts/build-desktop.ps1 -EngineDir out\candidate -Smoke
```

The script checks the engine checksum, builds the controller and both shells, runs Rust and Blood unit tests, and packages `out\blood-desktop-windows-x64.zip`. `-Smoke` requires an interactive desktop. The Blood UI test exercises page input, opening a tab, the address field and Back, then saves `out\blood-ui-smoke.png`. The egui run also checks switching and closing tabs and navigation history. See `out\desktop-smoke.txt` and `out\desktop-smoke.png`. Set `BB_SMOKE_WEB=1` for the optional egui HTTPS check. To exercise PNG fallback, set `BLOOD_DESKTOP_PNG=1` and run either executable with `--smoke` in a writable directory.

With Python and `pywin32`, run `python tests/windows-ui.py` after packaging to test Win32 input. It starts an ephemeral loopback fixture, enables private networks only for the test process and sends mouse and keyboard messages directly to that process's window. It checks navigation through a page click and the address field, then closes the test window.

## Blood UI on Windows

[Blood 0.0.21 `pkg/ui`](https://github.com/anomalyco/blood/tree/v0.0.21/pkg/ui) includes an experimental [Win32, Direct3D 12 and DirectWrite backend](https://github.com/anomalyco/blood/tree/v0.0.21/pkg/ui/win). A native window opened on Windows 10 with a GTX 1080. The separate `tests/blood-ui` probe passed two opaque 640×400 Blood Browser captures through the same `Window.upload_external` slot, drew them with `View.image` offscreen and verified BGRA samples after each upload.

The [D3D12 upload implementation](https://github.com/anomalyco/blood/blob/v0.0.21/pkg/ui/win/d3d12_win.c#L837-L910) allocates a fresh texture and waits for GPU idle before and after each copy. The shell skips uploads until a new page frame arrives. The Win32 host omits middle and right mouse button events, so the Blood shell currently supports left-click and wheel input. Use the egui shell for additional pointer buttons.

To reproduce the offscreen check, prepare `work/source` and build the desktop bundle first. With Blood 0.0.21, Clang, LLD and Node.js installed, use an x64 Visual Studio Developer PowerShell from the repository root:

```powershell
Push-Location tests/blood-ui
blood pkg fetch
blood check
blood test
blood build frame_probe.main -o frame_probe.exe
Pop-Location
node tests/blood-ui/run.mjs
```

Only this test uses intermediate PNG and RGBA files. It checks pixel presentation independently of the live CDP transport and is not a frame-rate benchmark.

Of the [community graphics packages](https://useblood.dev/category/graphics/), `blood-icons` could supply toolbar art. `bgpu` offers lower-level GPU primitives, `blood-graphics` draws into a software framebuffer, and `blood-webgl` targets WebGL2. These would duplicate work already handled by the browser or the window toolkit. None is a dependency of the desktop build.
