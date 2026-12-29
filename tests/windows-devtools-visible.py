"""Live screen-visibility regression for the embedded DevTools pane.

Requires pywin32, Pillow, NumPy, websocket-client and an interactive desktop.

    python tests/windows-devtools-visible.py [path/to/blood-desktop.exe] [--out DIR]

The test launches a fresh Blood Desktop instance with an isolated profile and a
loopback fixture, maximizes it, opens DevTools with F12 and waits until the
Elements tree contains the fixture DOM.  Every visual assertion uses physical
desktop pixels captured with PIL ImageGrab and clipped to this test window's
inspector pane.  The same pane is captured with WebView2 CDP
Page.captureScreenshot and the two images are compared statistically and by
checking the toolbar, tab text and DOM text regions.

It also checks right and bottom docking with Ctrl+Shift+D, restoring and
maximizing while DevTools is open, closing and reopening with F12, and real
Win32 mouse messages sent to the owned WebView2 HWND to select the visible
Console and Elements tabs.

Only windows belonging to the launched process are touched.  The foreground
window is restored at the end.
"""

import argparse
import base64
import ctypes
from ctypes import wintypes
import http.server
import io
import json
import os
from pathlib import Path
from queue import Empty, Queue
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request

import numpy as np
from PIL import Image, ImageGrab
import websocket
import win32api
import win32con
import win32gui
import win32process

sys.stdout.reconfigure(encoding="utf-8", errors="replace")

ENTRY = "https://blood-devtools.invalid/devtools_app.html?can_dock=true"
DEVTOOLS_EXE = "blood-devtools.exe"
HEADER = 86.0
WS_CHILD = 0x40000000
TIMEOUT = 25

PAGE = """<!doctype html><title>Buttons test</title>
<style>
body { margin: 0; background: #abc; }
#pad { position: absolute; left: 0; top: 0; width: 300px; height: 60px; background: #def; }
#left { position: absolute; left: 0; top: 80px; width: 300px; height: 50px; background: #fdd; }
</style>
<body>
<div id="pad">visible pad</div>
<h1 id="probe">Blood check</h1>
<a id="left" href="/left">left link</a>
<script>
requestAnimationFrame(() => setTimeout(() => fetch("/ready/test"), 350));
</script>"""


class Fixture(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        route = self.path.split("?", 1)[0]
        body = PAGE if route == "/test" else ""
        data = body.encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)
        if route == "/ready/test":
            self.server.events.put(route)

    def log_message(self, *_):
        pass


def until(check, timeout=TIMEOUT, errors=(Exception,), interval=0.1):
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        try:
            result = check()
            if result:
                return result
            last = result
        except errors as error:
            last = error
        time.sleep(interval)
    raise TimeoutError(f"No result within {timeout}s: {last!r}")


_PROCESS_NAMES = {}


def process_name(pid):
    if pid not in _PROCESS_NAMES:
        access = win32con.PROCESS_QUERY_INFORMATION | win32con.PROCESS_VM_READ
        handle = win32api.OpenProcess(access, False, pid)
        try:
            path = win32process.GetModuleFileNameEx(handle, 0)
        finally:
            win32api.CloseHandle(handle)
        _PROCESS_NAMES[pid] = Path(path).name.lower()
    return _PROCESS_NAMES[pid]


def window_process_name(hwnd):
    try:
        return process_name(win32process.GetWindowThreadProcessId(hwnd)[1])
    except Exception:
        return ""


def find_process_window(pid):
    handles = []

    def visit(hwnd, _):
        if win32process.GetWindowThreadProcessId(hwnd)[1] == pid and win32gui.IsWindowVisible(hwnd):
            handles.append(hwnd)
        return True

    win32gui.EnumWindows(visit, None)
    if not handles:
        raise RuntimeError(f"No visible window for process {pid}")
    return max(handles, key=lambda h: win32gui.GetClientRect(h)[2])


def client_screen_rect(hwnd):
    left, top = win32gui.ClientToScreen(hwnd, (0, 0))
    _, _, width, height = win32gui.GetClientRect(hwnd)
    return (left, top, left + width, top + height)


def window_area(hwnd):
    left, top, right, bottom = win32gui.GetWindowRect(hwnd)
    return max(0, right - left) * max(0, bottom - top)


def ancestor_depth(hwnd, ancestor):
    depth = 0
    while hwnd and depth < 128:
        if hwnd == ancestor:
            return depth
        hwnd = win32gui.GetParent(hwnd)
        depth += 1
    return None


def devtools_descendants(blood_hwnd):
    found = []

    def visit(child, _):
        if window_process_name(child) == DEVTOOLS_EXE:
            found.append(child)
        return True

    win32gui.EnumChildWindows(blood_hwnd, visit, None)
    return found


def embedded_inspector(blood_hwnd):
    ranked = []
    for child in devtools_descendants(blood_hwnd):
        if not win32gui.IsWindowVisible(child):
            continue
        depth = ancestor_depth(child, blood_hwnd)
        if depth is not None:
            ranked.append((depth, -window_area(child), child))
    return min(ranked)[2] if ranked else None


def check_embedded(blood_hwnd):
    root = embedded_inspector(blood_hwnd)
    if root is None:
        raise LookupError(f"No visible embedded {DEVTOOLS_EXE} under Blood HWND {blood_hwnd}")
    style = win32gui.GetWindowLong(root, win32con.GWL_STYLE) & 0xFFFFFFFF
    if not style & WS_CHILD:
        raise AssertionError(f"Inspector root lacks WS_CHILD: 0x{style:08x}")
    if win32gui.GetAncestor(root, win32con.GA_ROOT) != blood_hwnd:
        raise AssertionError("Inspector root is not a child of the test Blood HWND")
    return root


def pane_rect(blood_hwnd):
    root = check_embedded(blood_hwnd)
    rect = win32gui.GetWindowRect(root)
    client = client_screen_rect(blood_hwnd)
    if not (rect[2] - rect[0] > 0 and rect[3] - rect[1] > 0):
        raise AssertionError(f"Inspector pane has empty bounds: {rect}")
    if (rect[0] < client[0] or rect[1] < client[1]
            or rect[2] > client[2] + 2 or rect[3] > client[3] + 2):
        raise AssertionError(f"Inspector pane {rect} outside Blood client {client}")
    return root, rect


def frontend_ws_url(profile):
    port_file = next(Path(profile).rglob("DevToolsActivePort"), None)
    if port_file is None:
        raise OSError("DevToolsActivePort not found")
    lines = port_file.read_text().splitlines()
    if not lines or not lines[0].strip():
        raise ValueError("DevToolsActivePort is empty")
    port = lines[0].strip()
    with urllib.request.urlopen(f"http://127.0.0.1:{port}/json/list", timeout=2) as reply:
        targets = json.load(reply)
    for target in targets:
        if target.get("url") == ENTRY and target.get("webSocketDebuggerUrl"):
            return target["webSocketDebuggerUrl"]
    raise ValueError(f"DevTools target not ready: {[t.get('url') for t in targets]!r}")


class CDP:
    def __init__(self, ws):
        self.ws = ws
        self.sequence = 0

    def call(self, method, timeout=TIMEOUT, **params):
        self.sequence += 1
        request_id = self.sequence
        self.ws.send(json.dumps(dict(id=request_id, method=method, params=params)))
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            try:
                message = self.ws.recv()
            except websocket.WebSocketTimeoutException:
                continue
            if not message:
                raise RuntimeError(f"CDP connection closed during {method}")
            reply = json.loads(message)
            if reply.get("id") != request_id:
                continue
            if "error" in reply:
                raise RuntimeError(f"CDP {method} failed: {reply['error']}")
            return reply["result"]
        raise TimeoutError(f"No CDP reply for {method} within {timeout}s")

    def evaluate(self, expression, timeout=TIMEOUT):
        result = self.call("Runtime.evaluate", timeout=timeout, expression=expression,
                            returnByValue=True, awaitPromise=True)
        if "exceptionDetails" in result:
            details = result["exceptionDetails"]
            exception = details.get("exception", {})
            raise RuntimeError(
                f"JavaScript error: {exception.get('description') or details.get('text')}")
        remote = result["result"]
        if remote.get("subtype") == "error":
            raise RuntimeError(f"JavaScript error: {remote.get('description')}")
        return remote.get("value")


DEEP_JS = r"""
function deepAll(root, out = []) {
    if (!root) return out;
    for (const el of root.querySelectorAll('*')) {
        out.push(el);
        if (el.shadowRoot) deepAll(el.shadowRoot, out);
    }
    if (root.shadowRoot) deepAll(root.shadowRoot, out);
    return out;
}
function stripZeroWidth(text) {
    return (text || '').replace(/\u200b/g, '');
}
"""

TREE_WITH_PAD_JS = DEEP_JS + r"""
(() => {
    const outline = deepAll(document).find(el =>
        el.matches && el.matches('.elements-tree-outline') && el.tagName === 'OL');
    if (!outline) return false;
    const text = stripZeroWidth(outline.textContent);
    return text.includes('visible pad') && text.includes('<div id="pad">');
})()
"""

LAYOUT_INFO_JS = DEEP_JS + r"""
(() => {
    const all = deepAll(document);
    const scale = window.devicePixelRatio || 1;
    const tabs = all.filter(el => el.matches && el.matches('.tabbed-pane-header-tab'))
        .map(el => {
            const r = el.getBoundingClientRect();
            return {text: stripZeroWidth(el.textContent).trim(),
                    selected: el.classList.contains('selected'),
                    x: r.x, y: r.y, width: r.width, height: r.height};
        })
        .filter(t => t.width > 0 && t.height > 0 && t.y >= 0 && t.y < 40);
    const headers = all.filter(el =>
        el.matches && el.matches('.tabbed-pane-header'))
        .map(el => el.getBoundingClientRect())
        .filter(r => r.width > 100 && r.height > 10 && r.y <= 1);
    const hr = headers.length ? headers[0] : null;
    const padText = all.find(el =>
        el.matches && el.matches('.webkit-html-text-node') &&
        stripZeroWidth(el.textContent).trim() === 'visible pad');
    const pr = padText ? padText.getBoundingClientRect() : null;
    const outline = all.find(el =>
        el.matches && el.matches('.elements-tree-outline') && el.tagName === 'OL');
    const prompt = all.find(el => el.id === 'console-prompt');
    const cr = prompt ? prompt.getBoundingClientRect() : null;
    return JSON.stringify({
        url: location.href,
        title: document.title,
        bodyClass: document.body.className,
        dockReady: document.documentElement.dataset.bloodDockReady === 'true',
        scale,
        innerWidth,
        innerHeight,
        tabs,
        toolbar: hr ? {x: hr.x, y: hr.y, width: hr.width, height: hr.height} : null,
        padText: pr ? {x: pr.x, y: pr.y, width: pr.width, height: pr.height} : null,
        treePresent: !!outline,
        treeText: outline ? stripZeroWidth(outline.textContent) : null,
        consolePrompt: cr ? {x: cr.x, y: cr.y, width: cr.width, height: cr.height} : null
    });
})()
"""

DOCK_SIDE_JS = (
    "['right','bottom','left','undocked'].find(side => "
    "document.body.classList.contains(side)) || null"
)
BLOOD_DOCK_READY_JS = "document.documentElement.dataset.bloodDockReady === 'true'"


def dispatch_key(cdp, key, code, vk, modifiers):
    for kind in ("keyDown", "keyUp"):
        cdp.call("Input.dispatchKeyEvent", type=kind, key=key, code=code,
                 windowsVirtualKeyCode=vk, nativeVirtualKeyCode=vk, modifiers=modifiers)


def wait_frontend(cdp, side=None):
    errors = (OSError, ValueError, RuntimeError, TimeoutError,
              websocket.WebSocketException)
    until(lambda: cdp.evaluate("!!globalThis.InspectorFrontendAPI"), errors=errors)
    until(lambda: cdp.evaluate(BLOOD_DOCK_READY_JS), errors=errors)
    if side is not None:
        until(lambda: cdp.evaluate(DOCK_SIDE_JS) == side, errors=errors)
    until(lambda: cdp.evaluate(TREE_WITH_PAD_JS), timeout=35, errors=errors)
    # Let the selected panel and the embedded HWND settle before a capture.
    time.sleep(0.6)


def layout_info(cdp):
    return json.loads(cdp.evaluate(LAYOUT_INFO_JS))


def top_foreground_errors(hwnd, rect):
    errors = []
    if win32gui.GetForegroundWindow() != hwnd:
        errors.append(
            f"foreground is {win32gui.GetForegroundWindow()} "
            f"({win32gui.GetWindowText(win32gui.GetForegroundWindow())!r}), expected {hwnd}")
    if not (win32gui.GetWindowLong(hwnd, win32con.GWL_EXSTYLE) & win32con.WS_EX_TOPMOST):
        errors.append("test window is not in the topmost band")
    margin = 4
    width = rect[2] - rect[0]
    height = rect[3] - rect[1]
    samples = [
        (rect[0] + margin, rect[1] + margin),
        (rect[2] - margin - 1, rect[1] + margin),
        (rect[0] + margin, rect[3] - margin - 1),
        (rect[2] - margin - 1, rect[3] - margin - 1),
        ((rect[0] + rect[2]) // 2, (rect[1] + rect[3]) // 2),
        (rect[0] + width // 4, rect[1] + height // 4),
        (rect[0] + 3 * width // 4, rect[1] + 3 * height // 4),
    ]
    for point in samples:
        top = win32gui.WindowFromPoint(point)
        if top == 0 or ancestor_depth(top, hwnd) is None:
            errors.append(
                f"point {point} inside pane is covered by hwnd {top} "
                f"class={win32gui.GetClassName(top) if top else None!r} "
                f"title={win32gui.GetWindowText(top) if top else ''!r} "
                f"process={window_process_name(top) if top else ''!r}")
    return errors


def bring_to_front(hwnd, rect, timeout=8):
    user32 = ctypes.windll.user32
    if user32.IsIconic(hwnd):
        win32gui.ShowWindow(hwnd, win32con.SW_RESTORE)
    win32gui.SetWindowPos(
        hwnd, win32con.HWND_TOPMOST, 0, 0, 0, 0,
        win32con.SWP_NOMOVE | win32con.SWP_NOSIZE | win32con.SWP_SHOWWINDOW)
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        user32.keybd_event(win32con.VK_MENU, 0, 0, 0)
        win32gui.BringWindowToTop(hwnd)
        user32.SetForegroundWindow(hwnd)
        user32.keybd_event(win32con.VK_MENU, 0, win32con.KEYEVENTF_KEYUP, 0)
        time.sleep(0.15)
        last = top_foreground_errors(hwnd, rect)
        if not last:
            return
    raise AssertionError("Could not make the test pane foreground/topmost: " + "; ".join(last))


def grab_pane(hwnd, rect):
    errors = top_foreground_errors(hwnd, rect)
    if errors:
        bring_to_front(hwnd, rect)
    errors = top_foreground_errors(hwnd, rect)
    if errors:
        raise AssertionError("Refusing to capture obscured pane: " + "; ".join(errors))
    shot = ImageGrab.grab(all_screens=True).convert("RGB")
    vx = ctypes.windll.user32.GetSystemMetrics(76)
    vy = ctypes.windll.user32.GetSystemMetrics(77)
    crop = (rect[0] - vx, rect[1] - vy, rect[2] - vx, rect[3] - vy)
    if crop[0] < 0 or crop[1] < 0 or crop[2] > shot.width or crop[3] > shot.height:
        raise AssertionError(f"Pane crop {crop} outside screen grab {shot.size}")
    # Re-check immediately after grabbing that no other window took the pane.
    errors = top_foreground_errors(hwnd, rect)
    if errors:
        raise AssertionError("Pane lost foreground during capture: " + "; ".join(errors))
    return shot.crop(crop)


def cdp_screenshot(cdp):
    data = cdp.call("Page.captureScreenshot", format="png")["data"]
    return Image.open(io.BytesIO(base64.b64decode(data))).convert("RGB")


def physical_rect(rect, scale, width, height):
    x0 = max(0, int(round(rect["x"] * scale)))
    y0 = max(0, int(round(rect["y"] * scale)))
    x1 = min(width, int(round((rect["x"] + rect["width"]) * scale)))
    y1 = min(height, int(round((rect["y"] + rect["height"]) * scale)))
    if x1 <= x0 or y1 <= y0:
        raise AssertionError(f"Empty physical rect for {rect} at scale {scale}")
    return (x0, y0, x1, y1)


def region_stats(screen_arr, cdp_arr, box):
    x0, y0, x1, y1 = box
    a = screen_arr[y0:y1, x0:x1]
    b = cdp_arr[y0:y1, x0:x1]
    diff = np.abs(a - b)
    mae = float(diff.mean())
    close = float((diff.max(axis=2) <= 8).mean())
    dark_a = int((a.mean(axis=2) < 150).sum())
    dark_b = int((b.mean(axis=2) < 150).sum())
    light_a = float((a.mean(axis=2) > 200).mean())
    light_b = float((b.mean(axis=2) > 200).mean())
    return {
        "mae": round(mae, 3),
        "close_fraction": round(close, 5),
        "dark_screen": dark_a,
        "dark_cdp": dark_b,
        "light_fraction_screen": round(light_a, 4),
        "light_fraction_cdp": round(light_b, 4),
    }


def analyze_capture(name, screen_img, cdp_full, info, out_dir, content="elements"):
    screen_img.save(out_dir / f"{name}_screen.png")
    pw, ph = screen_img.size
    cw, ch = cdp_full.size
    if abs(cw - pw) > 4 or abs(ch - ph) > 4:
        raise AssertionError(
            f"{name}: CDP screenshot {cdp_full.size} does not match pane {screen_img.size}")
    if cw < pw or ch < ph:
        raise AssertionError(
            f"{name}: CDP screenshot {cdp_full.size} is smaller than pane {screen_img.size}")
    cdp_img = cdp_full.crop((0, 0, pw, ph))
    cdp_img.save(out_dir / f"{name}_cdp.png")
    screen_arr = np.asarray(screen_img, dtype=np.int16)
    cdp_arr = np.asarray(cdp_img, dtype=np.int16)
    diff = np.abs(screen_arr - cdp_arr)
    mae = float(diff.mean())
    close_fraction = float((diff.max(axis=2) <= 8).mean())
    gray_a = screen_arr.mean(axis=2)
    gray_b = cdp_arr.mean(axis=2)
    correlation = float(np.corrcoef(gray_a.ravel(), gray_b.ravel())[0, 1])
    flat_screen = np.unique(screen_arr.reshape(-1, 3), axis=0)
    unique_screen = int(len(flat_screen))
    colors, counts = np.unique(
        screen_arr.reshape(-1, 3), axis=0, return_counts=True)
    dominant = float(counts.max() / counts.sum())

    failures = []
    if unique_screen <= 2 or dominant > 0.97:
        failures.append(
            f"{name}: physical screen pane is flat: unique_colors={unique_screen} "
            f"dominant_fraction={dominant:.4f}")
    if mae > 3.0:
        failures.append(f"{name}: screen/CDP mean absolute error {mae:.2f} exceeds 3.0")
    if close_fraction < 0.99:
        failures.append(
            f"{name}: only {close_fraction:.4f} of pixels agree within 8/255 (need 0.99)")
    if correlation < 0.985:
        failures.append(f"{name}: screen/CDP correlation {correlation:.4f} below 0.985")

    scale = info["scale"]
    tabs = {tab["text"]: tab for tab in info["tabs"]}
    if info.get("toolbar") is None:
        failures.append(f"{name}: DevTools DOM has no toolbar")
    else:
        toolbar = info["toolbar"]
        if not (toolbar["y"] <= 1 and toolbar["height"] >= 20):
            failures.append(f"{name}: DevTools toolbar rect is not at the top: {toolbar}")
    for label in ("Elements", "Console", "Sources"):
        tab = tabs.get(label)
        if tab is None:
            failures.append(f"{name}: DevTools DOM is missing visible tab {label!r}")
            continue
        box = physical_rect(tab, scale, pw, ph)
        stats = region_stats(screen_arr, cdp_arr, box)
        if stats["dark_cdp"] < 20:
            failures.append(f"{name}: CDP tab {label!r} has no text pixels: {stats}")
        if stats["dark_screen"] < max(20, int(0.5 * stats["dark_cdp"])):
            failures.append(f"{name}: screen tab {label!r} text is not visible: {stats}")
        if stats["light_fraction_screen"] < 0.3:
            failures.append(
                f"{name}: screen tab {label!r} lacks the light toolbar background: {stats}")
        if stats["mae"] > 4.0 or stats["close_fraction"] < 0.98:
            failures.append(f"{name}: screen tab {label!r} differs from CDP: {stats}")

    if content == "elements":
        pad_rect = info.get("padText")
        if not info.get("treePresent") or "visible pad" not in (info.get("treeText") or ""):
            failures.append(f"{name}: Elements tree does not contain the fixture DOM")
        elif pad_rect is None:
            failures.append(f"{name}: could not locate the 'visible pad' DOM text row")
        else:
            box = physical_rect(pad_rect, scale, pw, ph)
            stats = region_stats(screen_arr, cdp_arr, box)
            if stats["dark_cdp"] < 10:
                failures.append(f"{name}: CDP DOM text row has no text pixels: {stats}")
            if stats["dark_screen"] < max(10, int(0.5 * stats["dark_cdp"])):
                failures.append(f"{name}: screen DOM text is not visible: {stats}")
            if stats["light_fraction_screen"] < 0.3:
                failures.append(f"{name}: screen DOM row lacks the light panel background: {stats}")
            if stats["mae"] > 8.0 or stats["close_fraction"] < 0.97:
                failures.append(f"{name}: screen DOM row differs from CDP: {stats}")
    else:
        prompt_rect = info.get("consolePrompt")
        if prompt_rect is None:
            failures.append(f"{name}: Console panel has no #console-prompt DOM element")
        else:
            box = physical_rect(prompt_rect, scale, pw, ph)
            stats = region_stats(screen_arr, cdp_arr, box)
            if stats["dark_cdp"] > 0 and stats["dark_screen"] < max(1, int(0.5 * stats["dark_cdp"])):
                failures.append(f"{name}: screen Console prompt is not visible: {stats}")
            if stats["light_fraction_screen"] < 0.3:
                failures.append(
                    f"{name}: screen Console prompt lacks the light panel background: {stats}")
            if stats["mae"] > 8.0 or stats["close_fraction"] < 0.97:
                failures.append(f"{name}: screen Console prompt differs from CDP: {stats}")

    result = {
        "name": name,
        "screen_png": str(out_dir / f"{name}_screen.png"),
        "cdp_png": str(out_dir / f"{name}_cdp.png"),
        "pane_size": [pw, ph],
        "cdp_full_size": [cw, ch],
        "scale": scale,
        "body_class": info["bodyClass"],
        "selected_tabs": [tab["text"] for tab in info["tabs"] if tab["selected"]],
        "unique_screen_colors": unique_screen,
        "dominant_fraction": round(dominant, 5),
        "mae": round(mae, 4),
        "close_fraction": round(close_fraction, 6),
        "correlation": round(correlation, 6),
        "failures": failures,
    }
    return result


def capture_state(name, cdp, hwnd, out_dir, side=None, expect_selected=None,
                   content="elements"):
    if side is not None:
        until(lambda: cdp.evaluate(DOCK_SIDE_JS) == side)
    info = layout_info(cdp)
    if expect_selected is not None:
        selected = [tab["text"] for tab in info["tabs"] if tab["selected"]]
        if expect_selected not in selected:
            raise AssertionError(f"{name}: expected selected tab {expect_selected!r}, got {selected}")
    _, rect = pane_rect(hwnd)
    bring_to_front(hwnd, rect)
    screen = grab_pane(hwnd, rect)
    cdp_full = cdp_screenshot(cdp)
    screen = grab_pane(hwnd, rect)
    result = analyze_capture(name, screen, cdp_full, info, out_dir, content=content)
    status = "PASS" if not result["failures"] else "FAIL"
    print(f"{status} {name}: pane={result['pane_size']} cdp={result['cdp_full_size']} "
          f"mae={result['mae']} close={result['close_fraction']} "
          f"corr={result['correlation']} unique={result['unique_screen_colors']} "
          f"dominant={result['dominant_fraction']} body={result['body_class']!r} "
          f"selected={result['selected_tabs']}", flush=True)
    for failure in result["failures"]:
        print(f"  FAILURE: {failure}", flush=True)
    return result


def click_owned_child(hwnd, rect, target_screen_pt):
    bring_to_front(hwnd, rect)
    top = win32gui.WindowFromPoint(target_screen_pt)
    if top == 0 or ancestor_depth(top, hwnd) is None:
        raise AssertionError(
            f"Click target {target_screen_pt} is not an owned child of {hwnd}: "
            f"hwnd={top} class={win32gui.GetClassName(top) if top else None!r}")
    process = window_process_name(top)
    if process not in (DEVTOOLS_EXE, "msedgewebview2.exe"):
        raise AssertionError(f"Click target {top} belongs to unexpected process {process!r}")
    cx, cy = win32gui.ScreenToClient(top, target_screen_pt)
    lp = win32api.MAKELONG(cx & 0xFFFF, cy & 0xFFFF)
    win32gui.PostMessage(top, win32con.WM_MOUSEMOVE, 0, lp)
    time.sleep(0.05)
    win32gui.PostMessage(top, win32con.WM_LBUTTONDOWN, win32con.MK_LBUTTON, lp)
    time.sleep(0.08)
    win32gui.PostMessage(top, win32con.WM_LBUTTONUP, 0, lp)
    return top, (cx, cy), process


def click_tab(cdp, hwnd, out_dir, label):
    info = layout_info(cdp)
    tab = next((t for t in info["tabs"] if t["text"] == label), None)
    if tab is None:
        raise AssertionError(f"Visible DevTools tab {label!r} not found in {info['tabs']}")
    _, rect = pane_rect(hwnd)
    scale = info["scale"]
    point = (
        rect[0] + int(round((tab["x"] + tab["width"] / 2) * scale)),
        rect[1] + int(round((tab["y"] + tab["height"] / 2) * scale)),
    )
    target, local, process = click_owned_child(hwnd, rect, point)
    print(f"CLICK {label!r} -> hwnd={target} process={process} local={local} "
          f"screen={point}", flush=True)
    until(lambda: label in [
        t["text"] for t in layout_info(cdp)["tabs"] if t["selected"]], timeout=10,
        errors=(AssertionError, OSError, ValueError, RuntimeError, websocket.WebSocketException))
    time.sleep(0.6)


def capture_states(cdp, hwnd, out_dir):
    results = []
    results.append(capture_state("right_maximized", cdp, hwnd, out_dir,
                                  side="right", expect_selected="Elements"))
    dispatch_key(cdp, "D", "KeyD", 68, 2 | 8)
    until(lambda: cdp.evaluate(DOCK_SIDE_JS) == "bottom", timeout=15)
    time.sleep(0.7)
    results.append(capture_state("bottom_maximized", cdp, hwnd, out_dir,
                                  side="bottom", expect_selected="Elements"))
    win32gui.ShowWindow(hwnd, win32con.SW_RESTORE)
    until(lambda: not ctypes.windll.user32.IsZoomed(hwnd), timeout=10)
    time.sleep(0.7)
    results.append(capture_state("bottom_restored", cdp, hwnd, out_dir,
                                  side="bottom", expect_selected="Elements"))
    win32gui.ShowWindow(hwnd, win32con.SW_MAXIMIZE)
    until(lambda: ctypes.windll.user32.IsZoomed(hwnd), timeout=10)
    time.sleep(0.7)
    results.append(capture_state("bottom_maximized_again", cdp, hwnd, out_dir,
                                  side="bottom", expect_selected="Elements"))
    dispatch_key(cdp, "D", "KeyD", 68, 2 | 8)
    until(lambda: cdp.evaluate(DOCK_SIDE_JS) == "right", timeout=15)
    time.sleep(0.7)
    results.append(capture_state("right_maximized_again", cdp, hwnd, out_dir,
                                  side="right", expect_selected="Elements"))
    win32gui.ShowWindow(hwnd, win32con.SW_RESTORE)
    until(lambda: not ctypes.windll.user32.IsZoomed(hwnd), timeout=10)
    time.sleep(0.7)
    results.append(capture_state("right_restored", cdp, hwnd, out_dir,
                                  side="right", expect_selected="Elements"))
    win32gui.ShowWindow(hwnd, win32con.SW_MAXIMIZE)
    until(lambda: ctypes.windll.user32.IsZoomed(hwnd), timeout=10)
    time.sleep(0.7)
    results.append(capture_state("right_maximized_after_restore", cdp, hwnd, out_dir,
                                  side="right", expect_selected="Elements"))
    return results


def f12(hwnd):
    for message in (win32con.WM_KEYDOWN, win32con.WM_KEYUP):
        win32gui.PostMessage(hwnd, message, win32con.VK_F12, 1)


def wait_closed(hwnd, timeout=20):
    until(lambda: embedded_inspector(hwnd) is None, timeout=timeout)
    time.sleep(0.5)


def open_cdp(profile, timeout=TIMEOUT):
    errors = (OSError, ValueError, RuntimeError, StopIteration, TypeError,
              websocket.WebSocketException)
    ws = until(
        lambda: websocket.create_connection(frontend_ws_url(profile),
                                             suppress_origin=True, timeout=5),
        timeout=timeout, errors=errors)
    return CDP(ws)


def restore_foreground(original):
    if original and win32gui.IsWindow(original) and original != win32gui.GetForegroundWindow():
        user32 = ctypes.windll.user32
        user32.keybd_event(win32con.VK_MENU, 0, 0, 0)
        try:
            win32gui.SetForegroundWindow(original)
        finally:
            user32.keybd_event(win32con.VK_MENU, 0, win32con.KEYEVENTF_KEYUP, 0)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("exe", nargs="?",
                        default=str(Path("out/Blood Desktop/blood-desktop.exe")))
    parser.add_argument("--out", default=None)
    args = parser.parse_args()
    exe = Path(args.exe).resolve()
    if not exe.is_file():
        raise SystemExit(f"Missing {exe}")
    out_dir = Path(args.out).resolve() if args.out else exe.parent
    out_dir.mkdir(parents=True, exist_ok=True)

    ctypes.windll.user32.SetProcessDPIAware()
    original_foreground = win32gui.GetForegroundWindow()
    results = []
    failures = []
    proc = None
    ws = None
    server = None
    profile_dir = None
    hwnd = None
    try:
        profile_dir = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Fixture)
        server.events = Queue()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        url = f"http://127.0.0.1:{server.server_port}/test"
        env = dict(
            os.environ,
            LOCALAPPDATA=profile_dir.name,
            BLOOD_DESKTOP_ALLOW_PRIVATE="1",
            WEBVIEW2_USER_DATA_FOLDER=profile_dir.name,
            WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--remote-debugging-port=0",
        )
        proc = subprocess.Popen([str(exe), url], cwd=str(exe.parent), env=env)
        until(lambda: server.events.get(timeout=0.2) == "/ready/test", timeout=25)
        hwnd = find_process_window(proc.pid)
        if win32gui.GetClassName(hwnd) != "BloodUiWindowClass":
            raise AssertionError(
                f"Unexpected test window class {win32gui.GetClassName(hwnd)!r} for HWND {hwnd}")
        print(f"TEST exe={exe} pid={proc.pid} hwnd={hwnd} out={out_dir}", flush=True)

        win32gui.ShowWindow(hwnd, win32con.SW_MAXIMIZE)
        until(lambda: ctypes.windll.user32.IsZoomed(hwnd), timeout=15)
        f12(hwnd)
        ws = open_cdp(profile_dir.name)
        cdp = ws
        wait_frontend(cdp, side="right")
        print("ELEMENTS ready: tree contains fixture DOM", flush=True)

        results.extend(capture_states(cdp, hwnd, out_dir))

        # Close with F12 and reopen with F12.
        ws.ws.close()
        ws = None
        f12(hwnd)
        wait_closed(hwnd)
        print("F12 closed DevTools pane", flush=True)
        f12(hwnd)
        ws = open_cdp(profile_dir.name)
        cdp = ws
        wait_frontend(cdp, side="right")
        print("F12 reopened DevTools pane with Elements loaded", flush=True)
        results.append(capture_state("right_reopened_maximized", cdp, hwnd, out_dir,
                                      side="right", expect_selected="Elements"))

        # Real Win32 clicks on the visible DevTools tabs inside the owned WebView2 HWND.
        click_tab(cdp, hwnd, out_dir, "Console")
        console_dom = cdp.evaluate(
            DEEP_JS + "!!deepAll(document).find(el => el.id === 'console-prompt')")
        if not console_dom:
            raise AssertionError("Console tab click did not show the Console panel DOM")
        results.append(capture_state("console_clicked_maximized", cdp, hwnd, out_dir,
                                      side="right", expect_selected="Console",
                                      content="console"))
        click_tab(cdp, hwnd, out_dir, "Elements")
        until(lambda: cdp.evaluate(TREE_WITH_PAD_JS), timeout=15)
        time.sleep(0.6)
        results.append(capture_state("elements_clicked_maximized", cdp, hwnd, out_dir,
                                      side="right", expect_selected="Elements"))

        for result in results:
            for failure in result["failures"]:
                failures.append(failure)
    except Exception as error:
        failures.append(f"ABORT: {type(error).__name__}: {error}")
    finally:
        if ws is not None:
            try:
                ws.ws.close()
            except Exception:
                pass
        if proc is not None and proc.poll() is None:
            if hwnd and win32gui.IsWindow(hwnd):
                try:
                    win32gui.PostMessage(hwnd, win32con.WM_CLOSE, 0, 0)
                    proc.wait(timeout=15)
                except Exception:
                    proc.kill()
            else:
                proc.kill()
        if proc is not None and proc.poll() is None:
            proc.kill()
        if server is not None:
            server.shutdown()
            server.server_close()
        if profile_dir is not None:
            profile_dir.cleanup()
        restore_foreground(original_foreground)

    if not results and not failures:
        failures.append("ABORT: no screen captures were produced")
    report_path = out_dir / "visible-report.json"
    report = {
        "exe": str(exe),
        "out_dir": str(out_dir),
        "results": results,
        "failures": failures,
    }
    report_path.write_text(json.dumps(report, indent=2), encoding="utf-8")
    if failures:
        print("FAIL: DevTools pane visibility check", flush=True)
        for failure in failures:
            print(f"  - {failure}", flush=True)
        print(f"REPORT {report_path}", flush=True)
        raise SystemExit(1)
    print(f"PASS: DevTools pane visible in physical screen pixels for right/bottom, "
          f"restore/maximize, F12 reopen and real tab clicks ({len(results)} captures)",
          flush=True)
    print(f"REPORT {report_path}", flush=True)


if __name__ == "__main__":
    main()
