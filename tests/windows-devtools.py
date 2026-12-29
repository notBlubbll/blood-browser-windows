"""Live inspector regression: pywin32, websocket-client and WebView2 required."""
from collections import namedtuple
import ctypes
import http.server
import importlib
import json
import os
from pathlib import Path
from queue import Empty, Queue
import subprocess
import tempfile
import threading
import time
import urllib.request
from urllib.parse import parse_qs, urlsplit

import websocket
import win32api
import win32con
import win32gui
import win32process

buttons = importlib.import_module("windows-buttons")

ENTRY = "https://blood-devtools.invalid/devtools_app.html?can_dock=true"
DEVTOOLS_EXE = "blood-devtools.exe"
SIZE_ROUTE = "/size"
PROBE_ROUTE = "/pick-probe"
HEADER = buttons.HEADER
DOCK_SPLITTER = 6.0  # desktop/ui/dock.blood DOCK_SPLITTER (logical DIPs)
WS_CHILD = 0x40000000
FORBIDDEN_STYLES = (
    ("WS_CAPTION", 0x00C00000),
    ("WS_THICKFRAME", 0x00040000),
    ("WS_POPUP", 0x80000000),
    ("WS_SYSMENU", 0x00080000),
)
PageSize = namedtuple("PageSize", "width height sequence")

# The fixture reports its viewport continuously so the test can observe real
# page shrinks/restores. overflow:hidden keeps scrollbars from changing height.
PAGE = buttons.PAGE + """
<style>html, body { overflow: hidden; }</style>
<script>
let sizeBusy = false;
let sizeSequence = 0;
function reportSize() {
  if (sizeBusy) return;
  sizeBusy = true;
  const done = () => { sizeBusy = false; };
  const sequence = ++sizeSequence;
  fetch(`/size?w=${innerWidth}&h=${innerHeight}&n=${sequence}`).then(done, done);
}
addEventListener("resize", reportSize);
setInterval(reportSize, 100);
reportSize();
document.addEventListener("mousemove", event => {
  if (event.clientX >= 0 && event.clientX < 300 && event.clientY >= 0 && event.clientY < 60) {
    fetch("/pick-probe").catch(() => {});
  }
});
</script>"""


class Fixture(buttons.Fixture):
    def do_GET(self):
        route = self.path.split("?", 1)[0]
        if route == "/test":
            data = PAGE.encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        if route in (SIZE_ROUTE, PROBE_ROUTE):
            self.server.events.put(self.path)
            self.send_response(204)
            self.end_headers()
            return
        super().do_GET()

    def log_message(self, *_):
        pass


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
function ownLabel(el) {
    const title = [...el.children].find(child => child.classList.contains('tree-element-title'));
    if (title) return title.textContent;
    if (el.matches('.tree-element-title')) return el.textContent;
    let text = '';
    for (const child of el.childNodes) {
        if (child.nodeType === 3) {
            text += child.textContent;
            continue;
        }
        if (child.nodeType !== 1) continue;
        if (child.matches('ol, ul, li, [role="group"]')) continue;
        text += child.textContent || '';
    }
    return text;
}
function editorContent() {
    const prompt = deepAll(document).find(el => el.id === 'console-prompt');
    if (!prompt) return null;
    const editor = deepAll(prompt).find(el => el.matches('devtools-text-editor'));
    if (!editor) return null;
    return deepAll(editor).find(el => el.matches('.cm-content[contenteditable="true"]')) || null;
}
"""

WAIT_TREE_JS = DEEP_JS + r"""
(() => {
    for (const outline of deepAll(document).filter(el => el.matches('.elements-tree-outline'))) {
        const items = deepAll(outline).filter(el =>
            el.matches('li[role="treeitem"], li.tree-element'));
        if (items.length) return items.length;
    }
    return false;
})()
"""

TOGGLE_INSPECT_JS = DEEP_JS + r"""
(() => {
    const button = deepAll(document).find(el =>
        el.matches('devtools-button[jslog*="elements.toggle-element-search"]'));
    const inner = button && button.shadowRoot && button.shadowRoot.querySelector('button');
    if (!inner) return false;
    inner.click();
    return true;
})()
"""

INSPECT_TOGGLED_JS = DEEP_JS + r"""
(() => {
    const button = deepAll(document).find(el =>
        el.matches('devtools-button[jslog*="elements.toggle-element-search"]'));
    const inner = button && button.shadowRoot && button.shadowRoot.querySelector('button');
    return !!inner && (inner.classList.contains('toggled') ||
        inner.getAttribute('aria-pressed') === 'true');
})()
"""

SELECTED_PAD_JS = DEEP_JS + r"""
(() => {
    const selected = deepAll(document).filter(el =>
        el.matches('li.selected, li[role="treeitem"][selected], .tree-element.selected'));
    for (const el of selected) {
        const label = ownLabel(el).replace(/\u200b/g, '');
        if (label.includes('id="pad"')) return label;
    }
    return false;
})()
"""

FOCUS_PROMPT_JS = DEEP_JS + r"""
(() => {
    const content = editorContent();
    if (!content) return false;
    content.focus();
    const active = content.getRootNode().activeElement;
    return active === content || content.contains(active);
})()
"""

DOCK_SIDE_JS = (
    "['right','bottom','left','undocked'].find(side => "
    "document.body.classList.contains(side)) || null"
)
BLOOD_DOCK_READY_JS = (
    "document.documentElement.dataset.bloodDockReady === 'true'"
)


def prompt_contains_js(command):
    return DEEP_JS + r"""
(() => {
    const content = editorContent();
    if (!content) return false;
    return content.textContent.replace(/\u200b/g, '').includes(""" + json.dumps(command) + r""");
})()
"""


def until(check, timeout=20, errors=(OSError, ValueError, StopIteration)):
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
        time.sleep(.1)
    raise TimeoutError(f"No result within {timeout}s: {last!r}")


def frontend(profile):
    port_file = next(Path(profile).rglob("DevToolsActivePort"), None)
    if port_file is None:
        raise OSError("DevToolsActivePort not found")
    lines = port_file.read_text().splitlines()
    if not lines or not lines[0].strip():
        raise ValueError("DevToolsActivePort is empty")
    port = lines[0].strip()
    with urllib.request.urlopen(f"http://127.0.0.1:{port}/json/list", timeout=2) as reply:
        targets = json.load(reply)
    urls = [target.get("url") for target in targets]
    for target in targets:
        if target.get("url") == ENTRY and target.get("webSocketDebuggerUrl"):
            return target["webSocketDebuggerUrl"]
    raise ValueError(f"DevTools frontend target {ENTRY!r} not available: {urls!r}")


class CDP:
    def __init__(self, ws):
        self.ws = ws
        self.sequence = 0

    def call(self, method, timeout=20, **params):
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

    def evaluate(self, expression, timeout=20):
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


def window_area(hwnd):
    left, top, right, bottom = win32gui.GetWindowRect(hwnd)
    return max(0, right - left) * max(0, bottom - top)


def client_screen_rect(hwnd):
    left, top = win32gui.ClientToScreen(hwnd, (0, 0))
    _, _, width, height = win32gui.GetClientRect(hwnd)
    return (left, top, left + width, top + height)


def ancestor_depth(hwnd, ancestor):
    depth = 0
    while hwnd and depth < 128:
        if hwnd == ancestor:
            return depth
        hwnd = win32gui.GetParent(hwnd)
        depth += 1
    return None


def visible_top_level(name):
    found = []

    def visit(hwnd, _):
        if win32gui.IsWindowVisible(hwnd) and window_process_name(hwnd) == name:
            found.append(hwnd)
        return True

    win32gui.EnumWindows(visit, None)
    return found


def devtools_descendants(blood_hwnd):
    found = []

    def visit(child, _):
        if window_process_name(child) == DEVTOOLS_EXE:
            found.append(child)
        return True

    win32gui.EnumChildWindows(blood_hwnd, visit, None)
    return found


def embedded_inspector(blood_hwnd):
    """Return the visible blood-devtools.exe child nearest to the Blood HWND."""
    ranked = []
    for hwnd in devtools_descendants(blood_hwnd):
        if not win32gui.IsWindowVisible(hwnd):
            continue
        depth = ancestor_depth(hwnd, blood_hwnd)
        if depth is not None:
            ranked.append((depth, -window_area(hwnd), hwnd))
    return min(ranked)[2] if ranked else None


def check_no_standalone():
    standalone = visible_top_level(DEVTOOLS_EXE)
    if standalone:
        details = [(hwnd, win32gui.GetWindowText(hwnd), win32gui.GetClassName(hwnd))
                   for hwnd in standalone]
        raise AssertionError(f"Visible standalone {DEVTOOLS_EXE} windows: {details}")


def check_embedded(blood_hwnd):
    """Verify the inspector is a borderless WS_CHILD under Blood, with no title/gap."""
    check_no_standalone()
    root = embedded_inspector(blood_hwnd)
    if root is None:
        raise LookupError(f"No visible embedded {DEVTOOLS_EXE} window under Blood HWND {blood_hwnd}")
    if win32gui.GetAncestor(root, win32con.GA_ROOT) != blood_hwnd:
        raise AssertionError(
            f"Inspector root {root} root ancestor "
            f"{win32gui.GetAncestor(root, win32con.GA_ROOT)} != Blood HWND {blood_hwnd}")
    style = win32gui.GetWindowLong(root, win32con.GWL_STYLE) & 0xFFFFFFFF
    if not style & WS_CHILD:
        raise AssertionError(f"Inspector root lacks WS_CHILD: style=0x{style:08x}")
    for name, flag in FORBIDDEN_STYLES:
        if style & flag:
            raise AssertionError(f"Inspector root has forbidden {name}: style=0x{style:08x}")
    window_rect = win32gui.GetWindowRect(root)
    client_rect = client_screen_rect(root)
    tolerance = 4
    if any(abs(a - b) > tolerance for a, b in zip(window_rect, client_rect)):
        raise AssertionError(
            f"Inspector root has a non-client frame/title: "
            f"window={window_rect} client={client_rect}")
    # The visible host content must start at the inspector's top-left and fill
    # it, so no caption bar or blank strip can appear above the DevTools
    # frontend. Ignore msedgewebview2.exe's internal D3D composition window,
    # whose bounds are not the host pane's content bounds.
    children = []

    def visit(child, _):
        if (win32gui.IsWindowVisible(child) and window_area(child) > 0
                and window_process_name(child) == DEVTOOLS_EXE):
            children.append(child)
        return True

    win32gui.EnumChildWindows(root, visit, None)
    content = max([root] + children, key=window_area)
    content_rect = win32gui.GetWindowRect(content)
    for label, actual, expected in zip(("left", "top", "right", "bottom"),
                                        content_rect, client_rect):
        if abs(actual - expected) > tolerance:
            raise AssertionError(
                f"DevTools content {label}={actual} does not fill inspector "
                f"{client_rect}: content={content_rect} hwnd={content}")
    # No visible window from the host process may be outside the inspector root.
    visible = [hwnd for hwnd in devtools_descendants(blood_hwnd)
               if win32gui.IsWindowVisible(hwnd)]
    stray = [hwnd for hwnd in visible if ancestor_depth(hwnd, root) is None]
    if stray:
        raise AssertionError(f"Visible {DEVTOOLS_EXE} windows outside inspector root "
                              f"{root}: {stray}")
    host_pid = win32process.GetWindowThreadProcessId(root)[1]
    visible_host = []

    def find_top(hwnd, _):
        if (win32gui.IsWindowVisible(hwnd)
                and win32process.GetWindowThreadProcessId(hwnd)[1] == host_pid):
            visible_host.append(hwnd)
        return True

    win32gui.EnumWindows(find_top, None)
    if visible_host:
        details = [(hwnd, win32gui.GetWindowText(hwnd), win32gui.GetClassName(hwnd))
                   for hwnd in visible_host]
        raise AssertionError(f"Visible top-level window for host PID {host_pid}: {details}")
    return root


def check_right_dock(root, blood_hwnd, size, baseline):
    client = client_screen_rect(blood_hwnd)
    rect = win32gui.GetWindowRect(root)
    scale = ctypes.windll.user32.GetDpiForWindow(blood_hwnd) / 96
    tolerance = round(8 * scale)
    if abs(rect[2] - client[2]) > tolerance or abs(rect[3] - client[3]) > tolerance:
        raise AssertionError(f"Right-docked inspector not flush with right/bottom: "
                              f"{rect} vs {client}")
    body_top = client[1] + round(HEADER * scale)
    if abs(rect[1] - body_top) > tolerance:
        raise AssertionError(f"Right-docked inspector not at the body top {body_top}: {rect}")
    if not (rect[0] >= client[0] - tolerance and rect[1] >= client[1] - tolerance
            and rect[2] <= client[2] + tolerance and rect[3] <= client[3] + tolerance):
        raise AssertionError(f"Inspector outside Blood client area: {rect} vs {client}")
    width = rect[2] - rect[0]
    height = rect[3] - rect[1]
    if width < round(100 * scale) or width > (client[2] - client[0]) * 0.75:
        raise AssertionError(f"Unexpected right-docked inspector width {width} in {client}")
    if height < (client[3] - client[1]) * 0.45:
        raise AssertionError(f"Right-docked inspector too short {height} in {client}")
    expected_width = (rect[0] - client[0]) / scale - DOCK_SPLITTER
    if abs(expected_width - size.width) > 3:
        raise AssertionError(f"Page width {size.width} does not end at the splitter before "
                              f"inspector left {expected_width}")
    if abs(size.height - baseline.height) > 3:
        raise AssertionError(f"Right dock changed page height: {size} vs baseline {baseline}")
    return rect


def check_bottom_dock(root, blood_hwnd, size, baseline):
    client = client_screen_rect(blood_hwnd)
    rect = win32gui.GetWindowRect(root)
    scale = ctypes.windll.user32.GetDpiForWindow(blood_hwnd) / 96
    tolerance = round(8 * scale)
    if (abs(rect[0] - client[0]) > tolerance or abs(rect[2] - client[2]) > tolerance
            or abs(rect[3] - client[3]) > tolerance):
        raise AssertionError(f"Bottom-docked inspector not flush with left/right/bottom: "
                              f"{rect} vs {client}")
    if not (rect[1] >= client[1] - tolerance and rect[1] <= client[3] + tolerance):
        raise AssertionError(f"Inspector outside Blood client area: {rect} vs {client}")
    width = rect[2] - rect[0]
    height = rect[3] - rect[1]
    if height < round(80 * scale) or height > (client[3] - client[1]) * 0.8:
        raise AssertionError(f"Unexpected bottom-docked inspector height {height} in {client}")
    if width < (client[2] - client[0]) * 0.5:
        raise AssertionError(f"Bottom-docked inspector too narrow {width} in {client}")
    if abs(size.width - baseline.width) > 3:
        raise AssertionError(f"Bottom dock changed page width: {size} vs baseline {baseline}")
    expected_height = (rect[1] - client[1]) / scale - HEADER - DOCK_SPLITTER
    if abs(expected_height - size.height) > 3:
        raise AssertionError(f"Page height {size.height} does not end at inspector top "
                              f"{expected_height}")
    return rect


def wait_geometry(check, *args, timeout=15):
    try:
        return until(lambda: check(*args), timeout=timeout,
                     errors=(AssertionError, LookupError, OSError, ValueError))
    except TimeoutError as error:
        raise TimeoutError(f"{check.__name__}: {error}") from error


def wait_embedded(blood_hwnd, timeout=15):
    try:
        return until(lambda: check_embedded(blood_hwnd), timeout=timeout,
                     errors=(AssertionError, LookupError, OSError, ValueError))
    except TimeoutError as error:
        raise TimeoutError(f"check_embedded: {error}") from error


def dispatch_key(cdp, key, code, vk, modifiers):
    for kind in ("keyDown", "keyUp"):
        cdp.call("Input.dispatchKeyEvent", type=kind, key=key, code=code,
                 windowsVirtualKeyCode=vk, nativeVirtualKeyCode=vk, modifiers=modifiers)


def toggle_dock(cdp, side):
    # Real DevTools shortcut Ctrl+Shift+D (main.toggle-dock) toggles right <-> bottom.
    dispatch_key(cdp, "D", "KeyD", 68, 2 | 8)
    until(lambda: cdp.evaluate(DOCK_SIDE_JS) == side, timeout=15,
          errors=(OSError, ValueError, RuntimeError, websocket.WebSocketException))


def page_size(events, accept=None, timeout=20, after=0):
    deadline = time.monotonic() + timeout
    last = None
    kept = []
    try:
        while time.monotonic() < deadline:
            try:
                event = events.get(timeout=.1)
            except Empty:
                continue
            if not event.startswith(SIZE_ROUTE + "?"):
                kept.append(event)
                continue
            query = parse_qs(urlsplit(event).query)
            size = PageSize(int(query["w"][0]), int(query["h"][0]),
                             int(query.get("n", ["0"])[0]))
            if size.sequence <= after:
                continue
            last = size
            if accept is None or accept(size):
                return size
        raise TimeoutError(f"No matching page size within {timeout}s: last={last!r}")
    finally:
        for event in kept:
            events.put(event)


def expect_page_size(events, accept, label, timeout=20, after=0):
    try:
        return page_size(events, accept, timeout, after)
    except TimeoutError as error:
        raise TimeoutError(f"{label}: {error}") from error


def expect_closed(ws, hwnd, timeout=20):
    for msg in (win32con.WM_KEYDOWN, win32con.WM_KEYUP):
        win32gui.PostMessage(hwnd, msg, win32con.VK_F12, 1)
    deadline = time.monotonic() + timeout
    ws.settimeout(.5)
    while time.monotonic() < deadline:
        try:
            message = ws.recv()
        except websocket.WebSocketTimeoutException:
            continue
        except (websocket.WebSocketConnectionClosedException, OSError):
            return
        if not message:
            return
    raise TimeoutError("DevTools CDP socket did not close after F12")


def test_embedded(cdp, blood_hwnd, events, baseline):
    cdp_errors = (OSError, ValueError, RuntimeError, websocket.WebSocketException)
    until(lambda: cdp.evaluate("!!globalThis.InspectorFrontendAPI"), errors=cdp_errors)
    url = cdp.evaluate("location.href")
    if url != ENTRY:
        raise AssertionError(f"DevTools frontend URL {url!r} != {ENTRY!r}")
    # The bridge sets bloodDockReady after applying the initial preferred side.
    # Do not inspect or toggle docking before that handshake completes.
    until(lambda: cdp.evaluate(BLOOD_DOCK_READY_JS), timeout=15, errors=cdp_errors)
    until(lambda: cdp.evaluate(DOCK_SIDE_JS) == "right", timeout=15, errors=cdp_errors)
    root = wait_embedded(blood_hwnd, timeout=20)

    right_size = expect_page_size(
        events,
        lambda size: size.width <= baseline.width - 80
        and abs(size.height - baseline.height) <= 3,
        "page size with right-docked DevTools", after=baseline.sequence)
    root = wait_embedded(blood_hwnd)
    right_rect = wait_geometry(check_right_dock, root, blood_hwnd, right_size, baseline)

    # Real DevTools UI shortcut toggles dock side from right to bottom.
    toggle_dock(cdp, "bottom")
    bottom_size = expect_page_size(
        events,
        lambda size: abs(size.width - baseline.width) <= 3
        and size.height <= baseline.height - 80,
        "page size with bottom-docked DevTools", after=right_size.sequence)
    root = wait_embedded(blood_hwnd)
    bottom_rect = wait_geometry(check_bottom_dock, root, blood_hwnd, bottom_size, baseline)
    if bottom_rect[2] - bottom_rect[0] <= right_rect[2] - right_rect[0]:
        raise AssertionError(f"Bottom-docked pane {bottom_rect} not wider than "
                              f"right-docked pane {right_rect}")

    # Toggle back to right and verify both page dimensions restore.
    toggle_dock(cdp, "right")
    right_size = expect_page_size(
        events,
        lambda size: size.width <= baseline.width - 80
        and abs(size.height - baseline.height) <= 3,
        "page size after toggling back to right", after=bottom_size.sequence)
    root = wait_embedded(blood_hwnd)
    right_rect = wait_geometry(check_right_dock, root, blood_hwnd, right_size, baseline)

    # The child pane must follow the browser window when it moves.
    original = win32gui.GetWindowRect(blood_hwnd)
    pane_before = win32gui.GetWindowRect(root)
    screen_w = ctypes.windll.user32.GetSystemMetrics(0)
    screen_h = ctypes.windll.user32.GetSystemMetrics(1)
    dx = 24 if original[2] + 24 <= screen_w else -24
    dy = 18 if original[3] + 18 <= screen_h else -18
    win32gui.SetWindowPos(
        blood_hwnd, 0, original[0] + dx, original[1] + dy,
        original[2] - original[0], original[3] - original[1],
        win32con.SWP_NOZORDER | win32con.SWP_NOACTIVATE)
    until(lambda: win32gui.GetWindowRect(blood_hwnd) != original, timeout=10)
    moved = win32gui.GetWindowRect(blood_hwnd)
    move_dx, move_dy = moved[0] - original[0], moved[1] - original[1]
    until(lambda: win32gui.GetWindowRect(root)
          == (pane_before[0] + move_dx, pane_before[1] + move_dy,
              pane_before[2] + move_dx, pane_before[3] + move_dy), timeout=10)
    root = wait_embedded(blood_hwnd)
    wait_geometry(check_right_dock, root, blood_hwnd, right_size, baseline)
    win32gui.SetWindowPos(
        blood_hwnd, 0, original[0], original[1],
        original[2] - original[0], original[3] - original[1],
        win32con.SWP_NOZORDER | win32con.SWP_NOACTIVATE)
    until(lambda: win32gui.GetWindowRect(blood_hwnd) == original, timeout=10)
    until(lambda: win32gui.GetWindowRect(root) == pane_before, timeout=10)
    root = wait_embedded(blood_hwnd)

    # Resize while right-docked: page innerWidth follows, innerHeight stays.
    scale = ctypes.windll.user32.GetDpiForWindow(blood_hwnd) / 96
    shrink_w = round(120 * scale)
    original = win32gui.GetWindowRect(blood_hwnd)
    target_w = original[2] - original[0] - shrink_w
    win32gui.SetWindowPos(
        blood_hwnd, 0, 0, 0, target_w, original[3] - original[1],
        win32con.SWP_NOMOVE | win32con.SWP_NOZORDER | win32con.SWP_NOACTIVATE)
    until(lambda: win32gui.GetWindowRect(blood_hwnd)[2]
          - win32gui.GetWindowRect(blood_hwnd)[0] == target_w, timeout=10)
    resized_right = expect_page_size(
        events,
        lambda size: size.width <= right_size.width - 30
        and abs(size.height - right_size.height) <= 3,
        "page size after shrinking width while right-docked", after=right_size.sequence)
    if resized_right.width >= right_size.width:
        raise AssertionError("Right-docked page width did not shrink with the window")
    root = wait_embedded(blood_hwnd)
    wait_geometry(check_right_dock, root, blood_hwnd, resized_right, baseline)
    win32gui.SetWindowPos(
        blood_hwnd, 0, 0, 0, original[2] - original[0], original[3] - original[1],
        win32con.SWP_NOMOVE | win32con.SWP_NOZORDER | win32con.SWP_NOACTIVATE)
    until(lambda: win32gui.GetWindowRect(blood_hwnd) == original, timeout=10)
    restored_right = expect_page_size(
        events,
        lambda size: abs(size.width - right_size.width) <= 2
        and abs(size.height - right_size.height) <= 3,
        "page size after restoring width while right-docked", after=resized_right.sequence)
    root = wait_embedded(blood_hwnd)
    wait_geometry(check_right_dock, root, blood_hwnd, restored_right, baseline)

    # Resize while bottom-docked: page innerHeight follows, innerWidth stays.
    toggle_dock(cdp, "bottom")
    bottom_size = expect_page_size(
        events,
        lambda size: abs(size.width - baseline.width) <= 3
        and size.height <= baseline.height - 80,
        "page size with bottom-docked DevTools", after=restored_right.sequence)
    root = wait_embedded(blood_hwnd)
    wait_geometry(check_bottom_dock, root, blood_hwnd, bottom_size, baseline)
    original = win32gui.GetWindowRect(blood_hwnd)
    shrink_h = round(100 * scale)
    target_h = original[3] - original[1] - shrink_h
    win32gui.SetWindowPos(
        blood_hwnd, 0, 0, 0, original[2] - original[0], target_h,
        win32con.SWP_NOMOVE | win32con.SWP_NOZORDER | win32con.SWP_NOACTIVATE)
    until(lambda: win32gui.GetWindowRect(blood_hwnd)[3]
          - win32gui.GetWindowRect(blood_hwnd)[1] == target_h, timeout=10)
    resized_bottom = expect_page_size(
        events,
        lambda size: abs(size.width - baseline.width) <= 3
        and size.height <= bottom_size.height - 20,
        "page size after shrinking height while bottom-docked", after=bottom_size.sequence)
    if resized_bottom.height >= bottom_size.height:
        raise AssertionError("Bottom-docked page height did not shrink with the window")
    root = wait_embedded(blood_hwnd)
    wait_geometry(check_bottom_dock, root, blood_hwnd, resized_bottom, baseline)
    win32gui.SetWindowPos(
        blood_hwnd, 0, 0, 0, original[2] - original[0], original[3] - original[1],
        win32con.SWP_NOMOVE | win32con.SWP_NOZORDER | win32con.SWP_NOACTIVATE)
    until(lambda: win32gui.GetWindowRect(blood_hwnd) == original, timeout=10)
    restored_bottom = expect_page_size(
        events,
        lambda size: abs(size.width - baseline.width) <= 3
        and abs(size.height - bottom_size.height) <= 2,
        "page size after restoring height while bottom-docked", after=resized_bottom.sequence)
    root = wait_embedded(blood_hwnd)
    wait_geometry(check_bottom_dock, root, blood_hwnd, restored_bottom, baseline)

    toggle_dock(cdp, "right")
    final_right = expect_page_size(
        events,
        lambda size: size.width <= baseline.width - 80
        and abs(size.height - baseline.height) <= 3,
        "page size after final toggle to right", after=restored_bottom.sequence)
    root = wait_embedded(blood_hwnd)
    wait_geometry(check_right_dock, root, blood_hwnd, final_right, baseline)
    return final_right


def post_mouse_move(hwnd, x, y):
    scale = ctypes.windll.user32.GetDpiForWindow(hwnd) / 96
    point = round(x * scale) | (round(y * scale) << 16)
    win32gui.PostMessage(hwnd, win32con.WM_MOUSEMOVE, 0, point)


def click_page(hwnd, x, y):
    # Without a synthetic WM_MOUSEMOVE: Blood's pointer tracking would notice
    # that the real cursor is elsewhere and emit a Leave that hides the pick.
    scale = ctypes.windll.user32.GetDpiForWindow(hwnd) / 96
    point = round(x * scale) | (round(y * scale) << 16)
    win32gui.PostMessage(hwnd, win32con.WM_LBUTTONDOWN, 1, point)
    win32gui.PostMessage(hwnd, win32con.WM_LBUTTONUP, 0, point)


def wait_picker_active(hwnd, events, timeout=15):
    """Wait until Blood intercepts pointer movement instead of sending it to the page."""
    deadline = time.monotonic() + timeout
    quiet = 0
    while time.monotonic() < deadline:
        post_mouse_move(hwnd, 60, HEADER + 30)
        heard = False
        end = time.monotonic() + 0.25
        kept = []
        while time.monotonic() < end:
            try:
                event = events.get(timeout=max(0.0, end - time.monotonic()))
            except Empty:
                break
            if event.startswith(PROBE_ROUTE):
                heard = True
                break
            kept.append(event)
        for event in kept:
            events.put(event)
        if heard:
            quiet = 0
        else:
            quiet += 1
            if quiet >= 2:
                return
        time.sleep(0.05)
    raise TimeoutError("Element picker did not take over page pointer movement")


def test_view(cdp, hwnd, events):
    until(lambda: cdp.evaluate(WAIT_TREE_JS))
    # Wait for the real Elements tree before asking the frontend to enter pick mode.
    if cdp.evaluate(TOGGLE_INSPECT_JS):
        until(lambda: cdp.evaluate(INSPECT_TOGGLED_JS))
    else:
        cdp.evaluate("InspectorFrontendAPI.enterInspectElementMode()")
    # The pick command crosses the WebView -> Host -> Blood pipe asynchronously.
    wait_picker_active(hwnd, events)
    # Click the local test pad and wait for its row to be selected in the Elements tree.
    click_page(hwnd, 60, buttons.HEADER + 30)
    until(lambda: cdp.evaluate(SELECTED_PAD_JS))
    cdp.evaluate("InspectorFrontendAPI.showPanel('console')")
    until(lambda: cdp.evaluate(FOCUS_PROMPT_JS))
    command = "fetch('/console-' + document.getElementById('pad').id)"
    cdp.call("Input.insertText", text=command)
    until(lambda: cdp.evaluate(prompt_contains_js(command)))
    for kind in ("keyDown", "keyUp"):
        cdp.call("Input.dispatchKeyEvent", type=kind, key="Enter", code="Enter",
                 windowsVirtualKeyCode=13)
    buttons.expect_all(events, ["/console-pad"])
    expect_closed(cdp.ws, hwnd)


def main():
    ctypes.windll.user32.SetProcessDPIAware()
    exe = Path("out/Blood Desktop/blood-desktop.exe").resolve()
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as profile, \
            http.server.ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        server.events = Queue()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        # Enable a temporary debug endpoint only on this isolated test WebView.
        env = dict(os.environ, LOCALAPPDATA=profile, BLOOD_DESKTOP_ALLOW_PRIVATE="1",
                   WEBVIEW2_USER_DATA_FOLDER=profile,
                   WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--remote-debugging-port=0")
        with subprocess.Popen([exe, f"http://127.0.0.1:{server.server_port}/test"],
                               env=env) as proc:
            try:
                buttons.expect_all(server.events, ["/ready/test"])
                hwnd = buttons.find_window(proc)
                buttons.wait_for_page(hwnd, server.events)
                baseline = page_size(server.events, timeout=15)
                for msg in (win32con.WM_KEYDOWN, win32con.WM_KEYUP):
                    win32gui.PostMessage(hwnd, msg, win32con.VK_F12, 1)
                ws = until(
                    lambda: websocket.create_connection(
                        frontend(profile), suppress_origin=True, timeout=5),
                    errors=(OSError, ValueError, StopIteration, websocket.WebSocketException))
                try:
                    cdp = CDP(ws)
                    docked = test_embedded(cdp, hwnd, server.events, baseline)
                    # Keep the existing live Elements picker and Console checks.
                    test_view(cdp, hwnd, server.events)
                finally:
                    ws.close()
                expect_page_size(
                    server.events,
                    lambda size: abs(size.width - baseline.width) <= 2
                    and abs(size.height - baseline.height) <= 2,
                    "page size restored after F12 close", after=docked.sequence)
                until(lambda: embedded_inspector(hwnd) is None, timeout=15)
                check_no_standalone()
                buttons.wait_for_page(hwnd, server.events)
                win32gui.PostMessage(hwnd, win32con.WM_CLOSE, 0, 0)
                assert proc.wait(timeout=20) == 0
            finally:
                if proc.poll() is None:
                    proc.kill()
                server.shutdown()
    print("PASS: embedded WS_CHILD DevTools, right/bottom dock, move/resize, F12 restore, "
          "Elements picker, Console evaluation in Blood, close and continue browsing")


if __name__ == "__main__":
    main()
