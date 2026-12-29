# Blood Desktop for Windows x64

Extract the ZIP into its own folder. Open `blood-desktop.exe` or run `.\blood-desktop.exe https://example.com/`. Keep the `DevTools` folder, `blood_controller.dll` and `blood-browser-windows-x64.exe` beside it. Use an x64 Windows 10/11 PC with AVX2, Direct3D 12 and the Microsoft Visual C++ x64 runtime. The app starts the server automatically.

The default window, controls, keyboard routing and page texture use Blood `pkg/ui`. `blood_controller.dll` is the Rust code shared with the optional `blood-egui.exe` OpenGL shell. It handles CDP, process lifetime, browser state and pixel transfer. The controller does no drawing. Run `blood-egui.exe` for the older UI (without Developer tools) or if Direct3D 12 is unavailable.

**Use trusted test pages only.** Blood Browser runs with your Windows account's privileges, has no security sandbox and uses an unaudited TLS implementation. Avoid passwords, payments and sensitive information. The shell dismisses page dialogs. It does not implement a download manager, permission prompts, full IME support or session restore. Audio and video playback are unavailable.

## Controls

The tab strip, toolbar and new tab page use the palette from Attacktive's [Spicy Red 1.2.0](https://github.com/Attacktive/Spicy-Red-Theme) (MIT). Blood draws the controls directly. No extension installation is needed. Use the chevron to switch between all open tabs, the star to bookmark a web page, and the three-dot menu for bookmarks, history and page information.

Drag a tab to another position in the strip to reorder tabs within the same window. Press Escape during the drag to cancel it and keep the previous order. Tabs cannot be detached into a separate window.

Loaded tabs share the default favicon. While a tab is navigating or reloading, its tab icon shows an animated loading indicator instead and the toolbar Reload button becomes Stop. Use Stop to cancel the load. When loading completes or stops, the default favicon and Reload button return.

Over the address edit field the window shows the system I-beam cursor, limited to the centered 24-DIP text view inside the 28-DIP field. For page content, Blood follows only the mapped CSS cursor keywords using the system cursor and queries the computed style on page pointer movement, coalescing those queries. Custom cursor images and unmapped keywords fall back to the arrow. A CSS cursor change made while the pointer is stationary is not guaranteed to appear until the pointer moves. Unlike Chromium on Windows, Blood keeps the I-beam over selected address text that is hovered without dragging; Chromium shows the arrow.

Right-click a tab to duplicate or close it, the address field to copy, paste or select all, or the page for navigation and selection actions. On a web link you can also copy its address or open it in a background tab. Middle-click a link to open a background tab, or a tab to close it. Pages receive `contextmenu` and `auxclick` and can cancel the corresponding default action.

Double-click the address text to select the entire URL. A single click places the caret, and dragging selects a range.

The Blood UI window uses [Chromium's Windows Fluent scrollbar measurements](chromium-frame.md#windows-page-scrollbars). Drag a thumb, click the track to move one page, Shift+click to jump, or hold an arrow or the track to repeat. The page can handle keys first. Arrow keys, Page Up/Down, Home/End and Space/Shift+Space scroll ordinary page content.

The default `classic` mode keeps bars visible while needed and reserves space in the page viewport. Set `BLOOD_DESKTOP_SCROLLBARS=overlay` before launch for a slim thumb that appears on scroll. Hover while it is visible to expand the track and buttons over 100 ms. After 750 ms idle, the bar fades over 100 ms and lets clicks through. Set the variable to `device` to read Windows' **Always show scrollbars** setting at startup. Restart to pick up preference changes. These options apply to the Blood UI shell. The egui fallback and ordinary headless sessions retain their previous layout.

Blood reports scroll positions and styles separately from frame damage. The desktop requests `bloodScrollbars` with `Page.startScreencast` and `bloodScrollbarWidth`, `bloodScrollbarThin` and `bloodOverlay` with `Emulation.setDeviceMetricsOverride`. `Blood.scrollbars` reports up to 64 visible scroll areas from the top document. `Blood.scrollTo` checks the current loader and updates the actual scroll offset, including on solid backgrounds. CSS `scrollbar-width`, `scrollbar-color`, color scheme and basic `::-webkit-scrollbar` dimensions and hiding are supported. Classic mode reserves gutters in the viewport and ordinary nested scroll containers. Complex clipping, overlapping layers, transformed elements, left-side placement, iframe bars and custom pseudo-element artwork remain incomplete.

Drag the empty space beside the tabs to move the window. Double-click it to maximize or restore. F11 toggles fullscreen. Drag any edge or corner to resize. Press Escape during a drag to restore the previous bounds. The minimum client area is 500 × 320 device-independent pixels.

| Shortcut | Action |
| --- | --- |
| Ctrl+L or F6 | Select the address bar. Press Enter to open an HTTP(S) URL or send a search to DuckDuckGo. Bare domains default to HTTPS. |
| Ctrl+T / Ctrl+Tab / Ctrl+W | Open, switch or close tabs. Closing the last tab exits. |
| Ctrl+Shift+Tab / Ctrl+1–8 / Ctrl+9 | Go to the previous tab, a numbered tab or the last tab. |
| Alt+Left / Alt+Right | Back / forward |
| Ctrl+R or F5 | Reload |
| Ctrl+D | Toggle the bookmark for the current web address. Open Bookmarks to view saved URLs. |
| Ctrl+Shift+B | Show or hide the bookmarks bar. The bar is hidden when empty. |
| Ctrl+Shift+O | Toggle the bookmarks panel. |
| Ctrl+H | Open the last 200 distinct web addresses seen in this session. |
| F12 or Ctrl+Shift+I | Toggle Developer tools for this tab. |
| Ctrl+Shift+D | Toggle the Developer tools dock between right and bottom. |
| Ctrl+Shift+J | Open Console. |
| Ctrl+Shift+C | Start the element picker. Click the page to inspect or press Escape to cancel. |

Bookmarks are plain text in `%LOCALAPPDATA%\BloodDesktop\bookmarks.json`. Session history lives in memory. The new tab page is embedded HTML rendered by Blood. The engine starts with a random bearer token on a loopback port and stays running for the window's lifetime. Each tab uses a page process. Windows Job Objects clean up the engine and its workers when the desktop process exits.

Authenticated CDP blocks requests to private networks by default. For local development only, launch with `BLOOD_DESKTOP_ALLOW_PRIVATE=1` in the environment. This gives every tab in that window access to localhost and private network addresses. Close that window before visiting external sites.

## Developer tools

Developer tools are available only in the Blood UI shell, not in `blood-egui.exe`. Use **F12**, **Ctrl+Shift+I**, **Menu → Developer tools** or right-click a page and choose **Inspect**. The Blood UI shell embeds one inspector pane in the Blood window, docked on the right by default or at the bottom. Choose the dock side from the official DevTools menu or press **Ctrl+Shift+D** to toggle between right and bottom. The chosen side is saved in `%LOCALAPPDATA%\BloodDesktop\settings.json`. Drag the splitter between the page and the pane to resize it. Only the right and bottom docks are supported; there is no detached DevTools window.

Each shell has one inspector. It belongs to the tab that opened it: switching to another tab hides the pane, and returning shows it again. Opening tools on a different tab replaces the inspector. Closing the inspected tab closes its inspector.

Keep the `DevTools` folder beside `blood-desktop.exe`. The embedded inspector requires the Microsoft Edge WebView2 Evergreen Runtime and .NET Framework 4.8. WebView2 is used only for the inspector pane; the inspected page runs in Blood. `blood-devtools.exe` loads packaged modules from a virtual origin and connects directly to Blood's page WebSocket. The shell supplies the bearer credential through a pipe. DevTools preferences persist under `%LOCALAPPDATA%\BloodDesktop\DevTools`.

Elements displays Blood's DOM and Console evaluates expressions in that page. Only run code you trust. Highlighting uses a single border rectangle. Blood exposes limited computed CSS properties and lacks matched stylesheet rules. Panels that need unsupported CDP methods, including animation debugging, profiling and audits, can be empty or report errors. Blood menus and popups temporarily hide the embedded DevTools child window until they close. Device emulation and the device toolbar are unavailable. Only the mapped CSS cursor keywords are supported. Left docking and tearing DevTools off into a separate window are unavailable, as are external links, downloads and Chrome's dynamic browser theme.

The [DevTools revision](https://github.com/ChromeDevTools/devtools-frontend/tree/40da9a2f224cd64c35cc55d804891e70885339ba) follows Chromium 159.0.8154.113. Packaging uses Python 3 to verify the versioned frontend bundles, third-party notices and WebView2 SDK against `desktop/devtools/{resources,notices}.json`. The first build needs internet access; later builds reuse verified files in `out/devtools-cache`. `scripts/devtools.py --update-lock` refreshes the hashes for review after a deliberate pin change. A live test, `python tests/windows-devtools.py`, requires Python 3.10+, `pywin32` and `websocket-client`. It enables WebView2 remote debugging only in an isolated test profile.

### Embedded DevTools layering

The Blood UI shell draws with `pkg/ui`'s Win32 Direct3D 12 backend. Blood 0.0.21 `pkg/ui/win/shell_win.c` creates a `WS_EX_NOREDIRECTIONBITMAP` window and binds its swap chain with `IDCompositionDevice::CreateTargetForHwnd(hwnd, TRUE, ...)` (`shell_win.c:1664` and `shell_win.c:1714`). The inspector is a separate native WinForms `WS_CHILD` window (`blood-devtools.exe`, `desktop/devtools/Host.cs:258-283`) hosting WebView2.

Per Microsoft's [`IDCompositionDesktopDevice::CreateTargetForHwnd`](https://learn.microsoft.com/en-us/windows/win32/api/dcomp/nf-dcomp-idcompositiondesktopdevice-createtargetforhwnd) documentation, `topmost` is "TRUE if the visual tree should be displayed on top of the children of the window specified by the hwnd parameter; otherwise, the visual tree is displayed behind the children", and "The topmost parameter determines whether child windows clip the visual tree." With `TRUE`, the Blood D3D12 visual is composited above every child HWND regardless of Z-order, so it covers the DevTools child.

Observed symptom: Blood reserves the dock rectangle as an opaque `#202124` pane drawn by Blood (`desktop/ui/main.blood:595-614`, `rgb(0x202124)` at `:597`). With `TRUE`, the pane appears as solid `#202124` on screen even though the inspector is loaded and the protocol works: WebView2 renders the full DevTools UI and CDP responds, while the screen shows only the Blood pane. In the probe saved under `out/visible-check/`, a WebView2 CDP screenshot of the pane (`probe-cdp.png`) contained 1326 distinct colours, the screen grab of the same rectangle (`probe-pane.png`, `probe-screen-client.png`) was `rgb(32, 33, 36)` for all 514,560 pixels, and `WindowFromPoint` at the pane centre returned WebView2's `Chrome_RenderWidgetHostHWND` (`probe-log.txt`). Hit-testing and the inspector protocol therefore both look healthy while nothing of the inspector is visible.

No vendor edit: the pinned `pkg/ui` package stays unchanged. `desktop/ui/dcomp_layer.c`, compiled into the shell through `desktop/ui/package.blood` (`c_sources: ["buttons.c", "dcomp_layer.c"]`), defines the exported `DCompositionCreateDevice` and forwards it to `dcomp.dll`. It wraps the returned `IDCompositionDevice` (IID `C37EA93A-E7AA-450D-B16F-9746CB0407F3`) in a vtable shim whose `CreateTargetForHwnd` ignores the requested flag and passes `FALSE`; `QueryInterface`, `AddRef`, `Release`, `Commit`, `WaitForCommitCompletion`, `GetFrameStatistics` and `CreateVisual` pass through. With `FALSE`, Microsoft documents that "the visual tree is displayed behind the children": the Blood visual is still shown through the `WS_EX_NOREDIRECTIONBITMAP` window, but child HWNDs are composited above it. `desktop/ui/buttons.c:478-480` also sets `WS_CLIPCHILDREN` on the frame window so child HWNDs are painted above the DirectComposition visual.

Why on-screen checks are needed alongside automated inspector checks: `tests/windows-devtools.py` verifies the inspector through the WebView2 remote debugging connection (frontend URL, `InspectorFrontendAPI`, Elements picker, Console evaluation) and through Win32 window queries (the `WS_CHILD` style, absence of caption/popup styles, parent relationship, pane geometry while right- and bottom-docked, and moving or resizing the window). None of these checks read the pixels Windows actually composites on screen, so a DirectComposition layering regression passes every automated inspector check while the user sees only the `#202124` pane. The layering must therefore also be checked by capturing the real desktop pixels with the Blood window foreground and unobstructed and comparing the docked pane against what WebView2 reports. The shim changes the composition order per the documented `FALSE` semantics above; its on-screen effect still requires that screen-pixel check on a rebuilt `blood-desktop.exe` and is not established by the inspector-protocol test alone.

The live screen-pixel regression is `python tests/windows-devtools-visible.py [path\to\blood-desktop.exe] [--out DIR]`. It requires Python 3.10+, `pywin32`, Pillow, NumPy, `websocket-client` and an interactive desktop. Run it from the repository root; the default executable is `out\Blood Desktop\blood-desktop.exe` and the default output directory is the executable's folder. It launches a dedicated instance with an isolated profile and a loopback fixture, maximizes it, opens DevTools with F12, waits until the Elements tree contains the fixture DOM, and asserts the test window is foreground and topmost with no other window over the pane before each capture. It saves only the test pane's physical screen crop (`<state>_screen.png`) and the matching WebView2 CDP `Page.captureScreenshot` crop (`<state>_cdp.png`), plus `visible-report.json`, under the output directory. It covers right and bottom docks with Ctrl+Shift+D, restore/maximize while open, F12 close and reopen, and real Win32 clicks on the visible Console and Elements tabs. It exits nonzero on any mismatch or abort.

## Rendering

The [Windows frame reference](chromium-frame.md) traces measurements to Chromium 159.0.8154.113, with its default horizontal tabs, non-touch controls and left-to-right layout. The [icon manifest](https://github.com/notBlubbll/blood-browser-windows/blob/main/desktop/chromium/icons/sources.json) records the source files. Loaded tabs share the default favicon, and the tab icon shows an animated loading indicator during navigation or reload. The page-info symbol follows the URL scheme and does not attest to certificate validity.

Differences remain: Blood draws its own text, menus, panels, focus and hover effects. It keeps Home visible and shows a sandbox warning on external pages. The new tab page uses Blood branding, DuckDuckGo and fixed shortcuts. Tab reordering by dragging works only within the window and does not claim exact Chrome tab-drag parity; tab detachment, Chrome profiles, extensions, tab groups, hover cards and split tabs are unavailable. The egui fallback has a separate layout and no Developer tools.

The Windows port adds an optional `bloodSurface` parameter to `Page.startScreencast` with `format: "png"`. The shell creates a new 64 MiB pagefile-backed `Local\BloodFrame-<key>` mapping for the active tab. The key is 32 random lowercase hexadecimal characters. Blood keeps a complete top-down, premultiplied RGBA8 frame there. `Blood.frame` carries the key, width, height, frame number and the changed interval in device pixels (`firstRow`, `rowCount`). A positive `scrollRows` moves existing pixels up before the interval is replaced. The shell reads the needed pixels before sending `Page.screencastFrameAck`. One frame can be outstanding. Each viewport dimension is capped at 4096.

Both shells request the monitor's pixel density from the renderer. The page keeps its logical viewport and input coordinates. If either bitmap dimension would exceed 4096 pixels, the controller lowers the raster scale to fit. Blood UI aligns page and icon textures to physical pixel boundaries.

The desktop requests `bloodSnapScroll` to align the vertical paint origin with device pixels, leaving DOM scroll positions and input coordinates unchanged. With `bloodIncremental`, small vertical scrolls over an unchanged, simple layout reuse the overlapping pixels. The engine moves them in shared memory and paints just the exposed strip. It checks the document, layout, font and style state. Fixed or sticky elements, animations, pictures, form controls, selections and many visual effects require a full paint. For full paints at the same size, Blood compares the result with the acknowledged frame and updates the interval between the first and last changed rows. Resizing still requires a full paint and upload when the bitmap dimensions change.

Blood UI uploads the new interval and uses Direct3D 12 to draw it alongside slices of the retained page textures. It rebuilds from the complete mapping on a frame gap, a size change, large updates or when the slices would exceed 32 quads or two frames of pixel data. The egui fallback reads the complete mapping. Set `BLOOD_DESKTOP_FULL_FRAMES=1` before launch to disable strip painting and partial GPU uploads. For diagnostics, set `BLOOD_DESKTOP_TRACE_FRAMES` to a new file path. Blood UI logs CSV rows: width, height, changed rows, signed scroll rows, rows copied for upload, quad count.

Shared mode skips PNG encoding, Base64 and image transport over the socket. The 16 ms capture interval includes time spent laying out and painting. CPU rasterization, memory copies and GPU upload still affect the achieved frame rate. Canvas changes can take up to the engine's 250 ms recheck interval to be noticed. Open Page information to see the active transport. If the mapping is unavailable the engine sends a standard PNG frame. Set `BLOOD_DESKTOP_PNG=1` to force that path. Ordinary CDP clients need no changes.

## Build and verify

Use Windows x64, PowerShell 7, stable Rust (MSVC), Visual Studio C++ Build Tools, a Windows SDK, Clang, LLD, Python 3 and Blood 0.0.21 (default location `$HOME\.blood`, override with `-BloodHome`). Building the DevTools frontend requires Python 3 and internet access on the first build; later builds reuse verified files in `out/devtools-cache`. Extract the `windows-cli-candidate` artifact from the manual Windows workflow into `out\candidate` with its checksum, revision and licenses. From the repository root:

```powershell
pwsh -File scripts/build-desktop.ps1 -EngineDir out\candidate -Smoke
```

The script checks the engine checksum, builds the controller and both shells, runs Rust and Blood unit tests, and packages `out\blood-desktop-windows-x64.zip`. `-Smoke` requires an interactive desktop. The Blood UI test exercises page input, opening a tab, the address field and Back, then saves `out\blood-ui-smoke.png`. The egui run also checks switching and closing tabs and navigation history. See `out\desktop-smoke.txt` and `out\desktop-smoke.png`. Set `BB_SMOKE_WEB=1` for the optional egui HTTPS check. To exercise PNG fallback, set `BLOOD_DESKTOP_PNG=1` and run either executable with `--smoke` in a writable directory.

The desktop test scripts require Python 3.10+. With `pywin32`, run `python tests/windows-ui.py` after packaging to test Win32 input. It starts an ephemeral loopback fixture, uses a temporary bookmarks file, enables private networks only for the test process and sends mouse and keyboard messages directly to that process's window. It checks a page click, the address field, Back, Forward and the bookmarks bar, then closes the test window.

`python tests/windows-buttons.py` checks DOM events, menu suppression and background links. `python tests/windows-frame.py` checks the integrated caption, window commands, fullscreen, minimum size and Escape. `python tests/windows-resize.py` checks the page pixel ratio and viewport during continuous corner drags. With Pillow installed, `python tests/theme-pixels.py` checks the colors and layout of `out\blood-ui-smoke.png` at the default window size. `python tests/windows-dpi.py` compares the same capture against a fresh engine render at the monitor's scale.

With pywin32, NumPy and an interactive desktop, `python tests/windows-loading.py` is a live Win32 regression for the tab loading indicator, F5 reload and Stop. It holds the reload response open, compares the active tab icon and Reload/Stop button crops from `PrintWindow`, checks that the tab loading glyph animates and the button switches to Stop, then checks restoration and that Stop cancels a delayed reload.

`python tests/windows-cursors.py` is an optional live Win32 cursor test that requires pywin32 and an interactive desktop. It checks the system I-beam over the address edit field, the arrow over page information, toolbar and tab, the horizontal resize cursor on the resize border, and the I-beam again; on a page it checks the hand over a link, I-beam over a text input, crosshair for `cursor: crosshair`, arrow for `cursor: default` and arrow over the frame toolbar after moving from the page.

With pywin32, NumPy and an interactive desktop, `python tests/windows-tab-drag.py` is a live Win32 regression for within-window tab reordering. It opens three colored tabs through real middle-clicks on links, drags tabs with Win32 mouse messages, and verifies the resulting order through tab clicks, page signals and captured page colors. It also covers page state preservation, a small-movement click that must not reorder, Escape cancellation, the visible reorder animation, closing a tab after reordering and no page reloads during reordering.

With NumPy and pywin32, `python tests/windows-presentation.py` samples the fixture's client area with `PrintWindow` while another thread posts drag messages. The test tracks a viewport-relative marker on a page of text, checks for black edges and reports window and page lag in physical pixels. Sampling affects timing, so the counts describe observed widths, not display FPS.

`python tests/windows-damage.py` verifies partial uploads, compares text and backgrounds against full paints during bidirectional scrolling, and checks that fixed content disables scroll reuse. `python tests/windows-compositor.py` compares whole page captures with and without compositing optimizations across scrolling and a scripted color change on a fixed overlay.

`node tests/scrollbar-metrics.mjs` exercises the engine's viewport and keyboard behavior. `python tests/windows-scrollbars.py` drives the native window and checks track and thumb colors, input, CSS hiding, overlay fade and click-through.

The package embeds `desktop/chromium/masks.bin` and includes the Chromium and Material Symbols licenses in `Desktop-dependencies.txt`. To reproduce the masks, install `skia-python==144.1` and `numpy`, then run `python scripts/chromium-icons.py --check` from the repository root. Omit `--check` to regenerate. The script uses the checked-in source assets and needs no network. At a custom display scale the window uses the nearest available mask.

## Blood UI on Windows

[Blood 0.0.21 `pkg/ui`](https://github.com/anomalyco/blood/tree/v0.0.21/pkg/ui) includes an experimental [Win32, Direct3D 12 and DirectWrite backend](https://github.com/anomalyco/blood/tree/v0.0.21/pkg/ui/win). A native window opened on Windows 10 with a GTX 1080. The separate `tests/blood-ui` probe passed two opaque 640×400 Blood Browser captures through the same `Window.upload_external` slot, drew them with `View.image` offscreen and verified BGRA samples after each upload.

The [D3D12 upload implementation](https://github.com/anomalyco/blood/blob/v0.0.21/pkg/ui/win/d3d12_win.c#L837-L910) allocates a fresh texture and waits for GPU idle before and after each copy. The shell skips page uploads until a new frame arrives. `desktop/ui/buttons.c` subclasses the existing window to supply right and middle button events and Windows title bar hit testing. The pinned UI package stays unchanged.

The tab layout reads the viewport width, so `pkg/ui` cannot replay it during the native Windows sizing loop. The shell captures mouse drags on resize borders and applies the latest position once per UI turn. The UI thread runs one priority level above normal during capture. Windows still handles title bar movement and keyboard sizing.

On DirectComposition, the shell reuses the display buffers during a drag and grows them in chunks when necessary. It paints the unused edges so Windows can expose them between frames. Layout, input and the page viewport follow the visible area. Release or cancellation restores the exact buffer size. The HWND swap-chain fallback resizes on every change because Windows stretches that surface. The composition target is kept behind child HWNDs so the embedded DevTools window is visible (see [Embedded DevTools layering](#embedded-devtools-layering)).

The controller sends one viewport change at a time. When the engine replies, it skips intermediate mouse positions and sends the latest size. While waiting, Blood clips the last page frame at its original scale and fills exposed space with the color of its top-left pixel.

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
