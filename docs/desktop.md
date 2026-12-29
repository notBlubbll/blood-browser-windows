# Blood Desktop for Windows x64

Extract the ZIP into its own folder. Open `blood-desktop.exe` or run `.\blood-desktop.exe https://example.com/`. Keep `blood-browser-windows-x64.exe` beside it. The shell uses the local graphics driver for OpenGL. There is no separate runtime or server to install.

**Use trusted test pages only.** Blood Browser runs with your Windows account's privileges, has no security sandbox and uses an unaudited TLS implementation. Avoid passwords, payments and sensitive information. The shell dismisses page dialogs. It does not implement a download manager, permission prompts, full IME support or session restore. Audio and video playback are unavailable.

## Controls

| Shortcut | Action |
| --- | --- |
| Ctrl+L or F6 | Select the address bar. Press Enter to open an HTTP(S) URL or send a search to DuckDuckGo. Bare domains default to HTTPS. |
| Ctrl+T / Ctrl+Tab / Ctrl+W | Open, switch or close tabs. Closing the last tab exits. |
| Alt+Left / Alt+Right | Back / forward |
| Ctrl+R or F5 | Reload |
| Ctrl+D | Toggle the bookmark for the current web address. Use the bookmark icon to view saved URLs. |
| Ctrl+H | Open the last 200 distinct web addresses seen in this session. |

Bookmarks are plain text in `%LOCALAPPDATA%\BloodDesktop\bookmarks.json`. Session history lives in memory. The new tab page is embedded HTML rendered by Blood. The engine starts with a random bearer token on a loopback port and stays running for the window's lifetime. Each tab uses a page process. Windows Job Objects clean up the engine and its workers when the desktop process exits.

## Rendering

The Windows port adds an optional `bloodSurface` parameter to `Page.startScreencast` with `format: "png"`. The shell creates a new 64 MiB pagefile-backed `Local\BloodFrame-<key>` mapping for the active tab. The key is 32 random lowercase hexadecimal characters. Blood copies top-down, premultiplied RGBA8 pixels there and sends `Blood.frame` over CDP with the key, width, height and frame number. The shell copies `width × height × 4` bytes before sending `Page.screencastFrameAck`. One frame can be outstanding. Each viewport dimension is capped at 4096.

Shared mode skips PNG encoding, Base64 and image transport over the socket. It still uses CPU rasterization, a memory copy and a GPU upload. A 16 ms minimum capture interval is a scheduling limit; achieved frame rate depends on page work. Canvas changes can take up to the engine's 250 ms recheck interval to be noticed. The status bar shows the active transport. If the mapping is unavailable the engine sends a standard PNG frame. Set `BLOOD_DESKTOP_PNG=1` to force that path. Ordinary CDP clients need no changes.

## Build and verify

Use Windows x64, PowerShell 7, stable Rust (MSVC), Visual Studio C++ Build Tools and a Windows SDK. Extract the `windows-cli-candidate` artifact from the manual Windows workflow into `out\candidate` with its checksum, revision and licenses. From the repository root:

```powershell
pwsh -File scripts/build-desktop.ps1 -EngineDir out\candidate -Smoke
```

The script checks the engine checksum, builds with `desktop/Cargo.lock`, runs Rust tests and packages `out\blood-desktop-windows-x64.zip`. `-Smoke` requires an interactive desktop. It runs the native window against local documents and checks shared frames, a click, text entry, scrolling, tab creation, switching and closing, navigation history and a rendered screenshot. See `out\desktop-smoke.txt` and `out\desktop-smoke.png`. Set `BB_SMOKE_WEB=1` to also load `https://example.com/` and check its title and body. For a separate fallback check, set `BLOOD_DESKTOP_PNG=1` and run the packaged executable with `--smoke` in a writable directory. Look for `PASS PNG` in that directory's report.

## Could the shell use Blood UI?

[Blood 0.0.21 `pkg/ui`](https://github.com/anomalyco/blood/tree/v0.0.21/pkg/ui) includes an experimental [Win32, Direct3D 12 and DirectWrite backend](https://github.com/anomalyco/blood/tree/v0.0.21/pkg/ui/win). Its native controls and `Window.upload_external` / `View.image` are the most promising option for a future Blood shell. A port would still need to connect CDP, update a texture from the shared mapping, forward input and manage the engine lifetime. The packaged shell uses Rust, egui and OpenGL.

Of the [community graphics packages](https://useblood.dev/category/graphics/), `blood-icons` could supply toolbar art. `bgpu` offers lower-level GPU primitives, `blood-graphics` draws into a software framebuffer, and `blood-webgl` targets WebGL2. These would duplicate work already handled by the browser or the window toolkit. None is a dependency of the desktop build.
