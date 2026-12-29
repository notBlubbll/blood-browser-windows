# Blood Browser for Windows

An experimental native Windows x64 port of [Blood Browser](https://github.com/context-dot-dev/blood-browser) with a desktop window and a persistent loopback CDP server. Puppeteer can navigate and capture repeatedly using one warm page.

The [Windows engine build and tests](https://github.com/notBlubbll/blood-browser-windows/actions/runs/52421078876) passed with upstream `658e97f`. See [Windows support and limits](docs/windows-port.md). **There is no security sandbox.** Keep the debugging port private: a local client can control the browser and access local files. Use only with trusted content.

## Blood Desktop

![Blood Desktop on Windows showing the Spicy Red tab strip, toolbar and new tab page](docs/blood-desktop.png)

Get the `blood-desktop-windows-x64` artifact from the [Windows workflow](https://github.com/notBlubbll/blood-browser-windows/actions/workflows/windows.yml). Extract the archive and the ZIP inside it, then open `blood-desktop.exe`. Keep the files together.

[Blood UI](desktop/ui/main.blood) draws the Windows frame using [Chromium 159 measurements](docs/chromium-frame.md), [Chromium icons](desktop/chromium/icons/sources.json) and the [Spicy Red](https://github.com/Attacktive/Spicy-Red-Theme) palette. Tabs share the title bar with the window controls. Right-click a page, link, tab or the address bar for actions. Middle-click a link to open a background tab or a tab to close it.

Blood Browser renders pages, including the new tab page. On simple pages it repaints only newly exposed rows during vertical scrolling. A Rust controller manages the running engine and transfers changed rows through shared memory. Blood UI composites the page with Direct3D 12. The ZIP also includes `blood-egui.exe`, the earlier OpenGL shell. See the [desktop guide](docs/desktop.md) for builds, shortcuts and differences from Chromium.

The Blood UI window uses [Windows Fluent page scrollbars](docs/chromium-frame.md#windows-page-scrollbars). Classic bars stay visible while needed. Set `BLOOD_DESKTOP_SCROLLBARS=overlay` to auto-hide or `device` to follow the Windows setting at launch.

## Run the CDP server separately

Place the executable from the build in `out/`. Start the server in one terminal:

```powershell
.\out\blood-browser-windows-x64.exe serve --cdp --port 9222
```

In another terminal, with Node.js 20+:

```powershell
npm ci --ignore-scripts
npm run smoke
```

To keep a page warm in your own Node.js module:

```js
import puppeteer from 'puppeteer-core';
const browser = await puppeteer.connect({ browserURL: 'http://127.0.0.1:9222' });
try {
  const page = await browser.newPage();
  for (const url of ['https://example.com/', 'https://example.org/']) {
    await page.goto(url, { waitUntil: 'load' });
    const base64 = await page.screenshot({ type: 'png', encoding: 'base64' });
    console.log(url, base64.length);
  }
  await page.close();
} finally {
  await browser.disconnect();
}
```

## Get the current engine

With Git 2.31+ and Python 3.9+:

```powershell
git clone https://github.com/notBlubbll/blood-browser-windows.git
cd blood-browser-windows
python scripts/prepare.py
git -C work/source diff --cached --stat
```

Run `python scripts/prepare.py` again to fetch the latest upstream `main` and apply `patches/*.patch` in filename order. No commit in this repository is needed when upstream advances. A Git submodule would record a fixed commit in the parent repository.

| Location | Purpose |
| --- | --- |
| [Upstream source](https://github.com/context-dot-dev/blood-browser/tree/main) → `upstream/` | Independent, shallow Git clone. Fetches update its Git objects; its checked-out files are left alone. |
| `work/source/` | Detached worktree at the requested revision with Windows patches staged. Build and inspect this tree. |
| `work/prepared.txt` | Upstream SHA followed by the patched Git tree ID. Keep these with build logs. |
| [patches/](patches/) | The Windows-specific changes tracked here. |
| `out/` | Local build output. |

For reproducible source selection use a release tag or full commit SHA, for example:

```powershell
python scripts/prepare.py --ref 658e97f65d88883c766573f0af973c47211acc61
```

Preparation tests new patches in a separate worktree. A conflict leaves the previous source available. If you have local edits, new files or ignored build products in `work/source`, save them elsewhere before refreshing. Run one preparation at a time. Review upstream changes before building a floating revision.

### Develop a patch

Edit `work/source/`. Existing patches are already staged there. To turn new changes into a separate patch, include new files with `git add -N` and use Git's own output option to preserve bytes on Windows:

```powershell
git -C work/source diff --check
git -C work/source diff --binary --output=../../patches/0005-example.patch
```

Inspect the patch and back up your edits. Restore only the edits you have exported to the staged baseline and move any new files out of the worktree. Re-run preparation, review `git -C work/source diff --cached`, then commit the patch in the parent repository. Do not commit generated source, dependencies or binaries here.

### Optional font directory

The first patch adds `BLOOD_WINDOWS_FONT_DIR`. Point it at a directory of local font files **before launching a patched build**. It replaces discovery of system and user fonts for that process and separates its font index from the default profile. Leave it unset for normal font coverage. A small directory can reduce scan time but can also remove glyphs and change layout. No fonts are bundled.

## Build and test

The [build entrypoint](scripts/build-windows.sh) targets Windows x64 from Linux. Follow its prerequisites and the [upstream Windows guide](https://github.com/context-dot-dev/blood-browser/blob/main/docs/WINDOWS.md). Use the Blood toolchain version from the prepared `workspace.blood`.

```bash
python3 scripts/prepare.py
bash scripts/build-windows.sh
```

`python -m unittest discover -s tests` exercises refresh, revision selection, conflicting patches and local edit protection with a disposable Git repository. The [compatibility workflow](https://github.com/notBlubbll/blood-browser-windows/actions/workflows/upstream.yml) also checks patch application against upstream on pushes, pull requests, manual runs and weekly. It never writes to the repository. A green check covers source preparation and script syntax only.

The [Windows build workflow](https://github.com/notBlubbll/blood-browser-windows/actions/workflows/windows.yml) is manual. Supply a reviewed, full upstream SHA. It cross-compiles on Ubuntu, then tests font discovery, Base64 PNG output, Puppeteer reconnects and worker cleanup on Windows. The installer digest is pinned; review it when changing toolchains. The `windows-cli-candidate` artifact includes the executable, checksum, revision and licenses for three days.

See [tests and timing options](docs/windows-port.md#tests) for the automated launchers and repeatable screenshot benchmark.

## Upstream attribution

Blood Browser is [MIT licensed](https://github.com/context-dot-dev/blood-browser/blob/main/LICENSE) by Context.dev and Blood Browser contributors. The upstream source remains in its own repository. Retain the upstream license and applicable [third-party notices](https://github.com/context-dot-dev/blood-browser/blob/main/THIRD-PARTY.md) when distributing builds.
