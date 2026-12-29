"""Optional live Win32 system cursor test. Requires pywin32 and an interactive desktop."""

import contextlib
import ctypes
from ctypes import wintypes
import http.server
import os
from pathlib import Path
from queue import Empty, Queue
import subprocess
import sys
import tempfile
import threading
import time

import win32api
import win32con
import win32gui
import win32process


TIMEOUT = 20
CURSOR_TIMEOUT = 6
USER32 = ctypes.windll.user32
USER32.IsZoomed.argtypes = [wintypes.HWND]
USER32.IsZoomed.restype = wintypes.BOOL
PAGE = """<!doctype html><title>Cursor test</title>
<style>
html, body { margin: 0; background: #abc; }
#link { position: absolute; display: block; left: 40px; top: 40px; width: 180px; height: 60px; background: #fdd; }
#input { position: absolute; left: 260px; top: 40px; width: 220px; height: 40px; font: 20px sans-serif; }
#crosshair { position: absolute; left: 40px; top: 140px; width: 180px; height: 60px; background: #dfd; cursor: crosshair; }
#default { position: absolute; left: 260px; top: 140px; width: 220px; height: 60px; background: #ddf; cursor: default; }
</style>
<body>
<a id="link" href="/link">link</a>
<input id="input" type="text" placeholder="text">
<div id="crosshair"></div>
<div id="default"></div>
<script>requestAnimationFrame(() => setTimeout(() => fetch("/ready" + location.pathname), 350))</script></body>"""

# Chromium 159 Windows non-touch layout in logical points (desktop/ui/main.blood).
HEADER = 86
TOOLBAR_Y = 63
PAGE_INFO = (174, TOOLBAR_Y)
TOOLBAR_RELOAD = (95, TOOLBAR_Y)
TAB = (150, 20)
EDIT_LEFT = 194
EDIT_RIGHT_INSET = 61  # omnibox padding, trailing gap, menu button and nav padding
# Centers of the fixture elements in page CSS pixels (relative to the page top-left).
PAGE_LINK = (130, 70)
PAGE_INPUT = (370, 60)
PAGE_CROSSHAIR = (130, 170)
PAGE_DEFAULT = (370, 170)
CURSOR_IDS = {
    "arrow": win32con.IDC_ARROW,
    "ibeam": win32con.IDC_IBEAM,
    "hand": win32con.IDC_HAND,
    "cross": win32con.IDC_CROSS,
    "sizewe": win32con.IDC_SIZEWE,
}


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
        if route.startswith("/ready"):
            self.server.events.put(route)

    def log_message(self, *_):
        pass


def is_zoomed(hwnd):
    return bool(USER32.IsZoomed(wintypes.HWND(hwnd)))


def find_window(pid):
    found = []

    def visit(hwnd, _):
        if (win32process.GetWindowThreadProcessId(hwnd)[1] == pid
                and win32gui.IsWindowVisible(hwnd)
                and win32gui.GetClassName(hwnd) == "BloodUiWindowClass"):
            found.append(hwnd)

    win32gui.EnumWindows(visit, None)
    return found[0] if found else None


def activate(hwnd, timeout=3.0):
    if not hwnd or not win32gui.IsWindow(hwnd):
        return False
    if win32gui.IsIconic(hwnd):
        win32gui.ShowWindow(hwnd, win32con.SW_RESTORE)
    deadline = time.monotonic() + timeout
    while True:
        if win32gui.GetForegroundWindow() == hwnd:
            return True
        if time.monotonic() >= deadline:
            return False
        foreground = win32gui.GetForegroundWindow()
        target = win32process.GetWindowThreadProcessId(foreground)[0] if foreground else 0
        current = win32api.GetCurrentThreadId()
        attached = bool(USER32.AttachThreadInput(current, target, True)) if target and target != current else False
        try:
            try:
                win32gui.BringWindowToTop(hwnd)
            except Exception:
                pass
            try:
                win32gui.SetForegroundWindow(hwnd)
            except Exception:
                pass
        finally:
            if attached:
                USER32.AttachThreadInput(current, target, False)
        time.sleep(.05)


def move_pointer(screen, steps=8, timeout=1.0):
    start = win32api.GetCursorPos()
    for i in range(1, steps + 1):
        point = (round(start[0] + (screen[0] - start[0]) * i / steps),
                 round(start[1] + (screen[1] - start[1]) * i / steps))
        win32api.SetCursorPos(point)
        time.sleep(.015)
    deadline = time.monotonic() + timeout
    while True:
        win32api.SetCursorPos(screen)
        time.sleep(.02)
        if win32api.GetCursorPos() == screen:
            return
        if time.monotonic() >= deadline:
            raise RuntimeError(f"Pointer did not reach {screen}: {win32api.GetCursorPos()}")


def load_cursors():
    handles = {name: win32gui.LoadCursor(0, idc) for name, idc in CURSOR_IDS.items()}
    if not all(handles.values()):
        raise RuntimeError(f"Missing system cursors: {handles}")
    return handles


def expect_cursor(hwnd, label, screen, expected, handles, timeout=CURSOR_TIMEOUT):
    if not activate(hwnd):
        raise RuntimeError(f"{label}: cannot bring the test window to the foreground")
    covered = win32gui.WindowFromPoint(screen)
    if covered != hwnd:
        raise RuntimeError(f"{label}: point {screen} is over window {covered}, not {hwnd}")
    move_pointer(screen)
    names = {handle: name for name, handle in handles.items()}
    deadline = time.monotonic() + timeout
    last = None
    nudges = 0
    while time.monotonic() < deadline:
        flags, handle, pos = win32gui.GetCursorInfo()
        last = (flags, handle, pos)
        if pos != screen:
            # Another process or the user moved the pointer; re-assert the target.
            win32api.SetCursorPos(screen)
            time.sleep(.02)
            continue
        if handle == handles[expected]:
            return
        nudges += 1
        if nudges % 10 == 0:
            # Keep delivering WM_MOUSEMOVE without leaving the target.
            win32api.SetCursorPos((screen[0], screen[1] + (1 if (nudges // 10) % 2 else -1)))
            time.sleep(.02)
            win32api.SetCursorPos(screen)
        time.sleep(.02)
    flags, handle, pos = last
    raise RuntimeError(
        f"{label} at screen {screen}: expected {expected} ({handles[expected]}), "
        f"got {names.get(handle, hex(handle))} ({handle}), flags={flags}, pointer={pos}")


def restore_cursor(pos):
    try:
        if win32api.GetCursorPos() == pos:
            width = USER32.GetSystemMetrics(0)
            win32api.SetCursorPos((pos[0] - 1 if pos[0] >= width - 1 else pos[0] + 1, pos[1]))
        win32api.SetCursorPos(pos)
    except Exception:
        pass


def expect_callback(events, expected, timeout=TIMEOUT):
    deadline = time.monotonic() + timeout
    seen = []
    while time.monotonic() < deadline:
        try:
            event = events.get(timeout=max(0.0, deadline - time.monotonic()))
        except Empty:
            break
        seen.append(event)
        if event == expected:
            return
    raise RuntimeError(f"Missing page callback {expected}; saw {seen}")


@contextlib.contextmanager
def launch(exe, url=None, extra_env=None):
    with tempfile.TemporaryDirectory() as profile:
        env = dict(os.environ, LOCALAPPDATA=profile)
        if extra_env:
            env.update(extra_env)
        args = [str(exe)] + ([url] if url else [])
        process = subprocess.Popen(args, cwd=exe.parent, env=env)
        try:
            deadline = time.monotonic() + TIMEOUT
            while not (hwnd := find_window(process.pid)):
                if process.poll() is not None:
                    raise RuntimeError(f"Blood UI exited before showing a window: {process.returncode}")
                if time.monotonic() > deadline:
                    raise RuntimeError("Missing visible BloodUiWindowClass window")
                time.sleep(.05)
            yield process, hwnd
        finally:
            if process.poll() is None:
                process.kill()
                try:
                    process.wait(timeout=5)
                except Exception:
                    pass


def close(process, hwnd):
    activate(hwnd)
    win32gui.PostMessage(hwnd, win32con.WM_CLOSE, 0, 0)
    if process.wait(timeout=10) != 0:
        raise RuntimeError(f"Unexpected exit: {process.returncode}")


def check(hwnd):
    handles = load_cursors()
    if is_zoomed(hwnd):
        win32gui.ShowWindow(hwnd, win32con.SW_RESTORE)
    if not activate(hwnd):
        raise RuntimeError("Blood UI window did not come to the foreground")
    scale = USER32.GetDpiForWindow(hwnd) / 96
    width, height = win32gui.GetClientRect(hwnd)[2:]
    width_dip = width / scale
    edit_x = (EDIT_LEFT + width_dip - EDIT_RIGHT_INSET) / 2
    if edit_x <= EDIT_LEFT + 10:
        raise RuntimeError(f"Address field is too narrow: {width_dip} DIP")
    origin = win32gui.ClientToScreen(hwnd, (0, 0))
    resize = (origin[0] - 1, origin[1] + height // 2)
    hit = win32gui.SendMessage(hwnd, win32con.WM_NCHITTEST, 0, win32api.MAKELONG(*resize))
    if hit != win32con.HTLEFT:
        raise RuntimeError(f"Resize side at {resize} hits {hit}, expected HTLEFT ({win32con.HTLEFT})")
    print(f"Client {width}x{height} px at {origin}, scale {scale:.4g}, edit x={edit_x:.1f} DIP")
    checks = [
        ("address edit field", edit_x, TOOLBAR_Y, "ibeam"),
        ("page info icon", *PAGE_INFO, "arrow"),
        ("toolbar reload", *TOOLBAR_RELOAD, "arrow"),
        ("tab", *TAB, "arrow"),
        ("resize side", None, None, "sizewe"),
        ("address edit field again", edit_x, TOOLBAR_Y, "ibeam"),
    ]
    for index, (label, x, y, expected) in enumerate(checks):
        if x is None:
            screen, where = resize, "left border"
        else:
            screen = win32gui.ClientToScreen(hwnd, (round(x * scale), round(y * scale)))
            where = f"({x:.1f}, {y:.1f}) DIP"
        expect_cursor(hwnd, label, screen, expected, handles,
                      TIMEOUT if index == 0 else CURSOR_TIMEOUT)
        print(f"{label} at {where}: {expected}")


def check_page(hwnd):
    handles = load_cursors()
    if is_zoomed(hwnd):
        win32gui.ShowWindow(hwnd, win32con.SW_RESTORE)
    if not activate(hwnd):
        raise RuntimeError("Blood UI window did not come to the foreground")
    scale = USER32.GetDpiForWindow(hwnd) / 96
    width, height = win32gui.GetClientRect(hwnd)[2:]
    if width / scale < 600 or height / scale < HEADER + 240:
        raise RuntimeError(f"Page viewport is too small: {width / scale:.1f}x{height / scale:.1f} DIP")
    print(f"Page client {width}x{height} px, scale {scale:.4g}")
    checks = [
        ("page link", PAGE_LINK[0], HEADER + PAGE_LINK[1], "hand"),
        ("page text input", PAGE_INPUT[0], HEADER + PAGE_INPUT[1], "ibeam"),
        ("page CSS crosshair", PAGE_CROSSHAIR[0], HEADER + PAGE_CROSSHAIR[1], "cross"),
        ("page default", PAGE_DEFAULT[0], HEADER + PAGE_DEFAULT[1], "arrow"),
        ("frame toolbar after page", *TOOLBAR_RELOAD, "arrow"),
    ]
    for index, (label, x, y, expected) in enumerate(checks):
        screen = win32gui.ClientToScreen(hwnd, (round(x * scale), round(y * scale)))
        expect_cursor(hwnd, label, screen, expected, handles,
                      TIMEOUT if index == 0 else CURSOR_TIMEOUT)
        print(f"{label} at ({x:.1f}, {y:.1f}) DIP: {expected}")


def run(exe):
    original_cursor = win32api.GetCursorPos()
    original_foreground = win32gui.GetForegroundWindow()
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        server.events = Queue()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            url = f"http://127.0.0.1:{server.server_port}/test"
            with launch(exe) as (process, hwnd):
                check(hwnd)
                close(process, hwnd)
            with launch(exe, url, {"BLOOD_DESKTOP_ALLOW_PRIVATE": "1"}) as (process, hwnd):
                expect_callback(server.events, "/ready/test")
                check_page(hwnd)
                close(process, hwnd)
        finally:
            restore_cursor(original_cursor)
            if original_foreground and win32gui.IsWindow(original_foreground):
                activate(original_foreground)
            server.shutdown()


def main(exe):
    USER32.SetProcessDPIAware()
    run(exe)
    print("PASS: I-beam on the address edit field, arrow on page info, toolbar and tab, sizewe on the resize side, "
          "I-beam again, hand on a page link, I-beam on a text input, crosshair on CSS crosshair, "
          "arrow on default page content and on the frame toolbar")


if __name__ == "__main__":
    main(Path(sys.argv[1] if len(sys.argv) > 1 else "out/Blood Desktop/blood-desktop.exe").resolve())
