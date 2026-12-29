"""Live Win32 regression for the tab loading glyph, F5 reload and Stop.

Requires pywin32, NumPy and an interactive desktop. The loopback fixture holds
reload responses open while the test captures the window with the existing
PrintWindow helper and compares only the active tab's icon crop and the
Reload/Stop button crop.
"""
import ctypes
import http.server
import os
from pathlib import Path
from queue import Empty, Queue
import runpy
import subprocess
import sys
import tempfile
import threading
import time
from urllib.parse import urlsplit

import numpy as np
import win32api
import win32con as wc
import win32gui as gui


helpers = runpy.run_path(str(Path(__file__).with_name("windows-compositor.py")))
capture = helpers["capture"]
buttons = runpy.run_path(str(Path(__file__).with_name("windows-buttons.py")))
find_window = buttons["find_window"]
click = buttons["click"]
HEADER = buttons["HEADER"]

# Logical client coordinates (DIPs) at the default 1120 DIP window width.
# TAB_ICON covers the 16 DIP active-tab icon plus a 2 DIP margin; the title
# text starts well to its right. RELOAD_BUTTON covers the 20 DIP toolbar glyph
# plus a 2 DIP margin inside the 34 DIP button.
TAB_ICON = (46, 10, 66, 30)
RELOAD_BUTTON = (83, 51, 107, 75)
RELOAD_CENTER = (95, 63)
STRIP_COLOR = np.array([111, 22, 28], dtype=np.uint8)  # 0x6f161c
PAGE_COLOR = np.array([216, 232, 192], dtype=np.int16)  # 0xd8e8c0
MIN_GLYPH_DIFF = 4
ANIMATION_WINDOW = 2.0
PAGE = b"""<!doctype html><title>Loading regression</title>
<style>html,body{margin:0;height:100%;background:#d8e8c0}</style>
<body><h1>Loading regression fixture</h1>
<script>
requestAnimationFrame(() => setTimeout(() => fetch('/ready/test'), 350));
</script></body>"""


class Fixture(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def handle(self):
        try:
            super().handle()
        except (ConnectionResetError, ConnectionAbortedError, BrokenPipeError):
            self.server.aborted.set()

    def reply(self, status, body=b""):
        try:
            self.send_response(status)
            self.send_header("Content-Type", "text/html")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            if body:
                self.wfile.write(body)
        except OSError:
            self.server.aborted.set()

    def do_GET(self):
        route = urlsplit(self.path).path
        if route == "/test":
            with self.server.lock:
                self.server.requests += 1
                number = self.server.requests
            if number > 1 and self.server.gate.is_set():
                self.server.waiting.set()
                self.server.release.wait(timeout=20)
            self.reply(200, PAGE)
        elif route == "/ready/test":
            self.server.ready.put(time.monotonic())
            self.reply(204)
        else:
            self.reply(204 if route == "/favicon.ico" else 404)


def diff_pixels(a, b, tolerance=8):
    if a.shape != b.shape:
        raise RuntimeError(f"Crops differ in shape: {a.shape} vs {b.shape}")
    delta = np.abs(a.astype(np.int16) - b.astype(np.int16))
    return int((delta.max(axis=2) > tolerance).sum())


def scaled_box(hwnd, box):
    scale = ctypes.windll.user32.GetDpiForWindow(hwnd) / 96
    return tuple(round(n * scale) for n in box)


def crop(image, box):
    x0, y0, x1, y1 = box
    if x0 < 0 or y0 < 0 or x1 > image.shape[1] or y1 > image.shape[0]:
        raise RuntimeError(f"Crop {box} outside {image.shape[1]}x{image.shape[0]} capture")
    return image[y0:y1, x0:x1].copy()


def move_pointer(hwnd, x, y):
    gui.PostMessage(hwnd, wc.WM_MOUSEMOVE, 0, win32api.MAKELONG(x, y))


def press_key(hwnd, vk):
    gui.PostMessage(hwnd, wc.WM_KEYDOWN, vk, 1)
    gui.PostMessage(hwnd, wc.WM_KEYUP, vk, 0xC0000001)


def neutral_point(hwnd):
    scale = ctypes.windll.user32.GetDpiForWindow(hwnd) / 96
    w, h = gui.GetClientRect(hwnd)[2:]
    return w // 2, min(h - 1, round((HEADER + 150) * scale))


def page_is_painted(hwnd, image):
    x, y = neutral_point(hwnd)
    return int(np.abs(image[y, x].astype(np.int16) - PAGE_COLOR).max()) <= 3


def check_glyph(region, label):
    background = np.empty_like(region)
    background[:] = STRIP_COLOR
    changed = diff_pixels(region, background)
    if changed < MIN_GLYPH_DIFF:
        raise RuntimeError(f"{label}: no visible glyph in crop ({changed} pixels differ from toolbar red)")


def wait_idle_controls(hwnd, icon_box, button_box, timeout=20):
    deadline = time.monotonic() + timeout
    previous = None
    stable = 0
    while time.monotonic() < deadline:
        image = capture(hwnd)
        if not page_is_painted(hwnd, image):
            previous = None
            stable = 0
            time.sleep(.05)
            continue
        current = (crop(image, icon_box), crop(image, button_box))
        if previous is not None and all(np.array_equal(a, b) for a, b in zip(current, previous)):
            stable += 1
            if stable >= 2:
                return current
        else:
            stable = 0
        previous = current
        time.sleep(.05)
    raise RuntimeError("Initial page, tab icon and toolbar did not settle")


def wait_loading_started(hwnd, icon_box, button_box, baseline_icon, baseline_button, timeout=10):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        image = capture(hwnd)
        icon = crop(image, icon_box)
        button = crop(image, button_box)
        if diff_pixels(button, baseline_button) >= MIN_GLYPH_DIFF:
            if diff_pixels(icon, baseline_icon) < MIN_GLYPH_DIFF:
                raise RuntimeError("Reload button changed to Stop without replacing the favicon")
            return icon, button
        time.sleep(.02)
    raise RuntimeError("Reload button did not switch to Stop while reload was delayed")


def collect_loading(hwnd, icon_box, button_box, baseline_icon, baseline_button):
    frames = []
    stop_frames = 0
    deadline = time.monotonic() + ANIMATION_WINDOW
    while time.monotonic() < deadline:
        image = capture(hwnd)
        icon = crop(image, icon_box)
        button = crop(image, button_box)
        frames.append(icon)
        if diff_pixels(icon, baseline_icon) < MIN_GLYPH_DIFF:
            raise RuntimeError("Tab icon showed the favicon again while the reload was still delayed")
        if diff_pixels(button, baseline_button) >= MIN_GLYPH_DIFF:
            stop_frames += 1
        time.sleep(.01)
    if not frames:
        raise RuntimeError("No PrintWindow captures were taken during loading")
    if stop_frames != len(frames):
        raise RuntimeError(
            f"Reload button left the Stop state while loading ({stop_frames}/{len(frames)} captures)")
    unique = []
    for frame in frames:
        if all(diff_pixels(frame, previous) >= MIN_GLYPH_DIFF for previous in unique):
            unique.append(frame)
    if len(unique) < 3:
        raise RuntimeError(
            f"Tab loading glyph did not visibly move: {len(unique)} distinct frame(s) "
            f"across {len(frames)} PrintWindow captures")
    return len(frames), len(unique)


def wait_restored(hwnd, icon_box, button_box, baseline_icon, baseline_button, timeout=15):
    deadline = time.monotonic() + timeout
    stable = 0
    while time.monotonic() < deadline:
        image = capture(hwnd)
        icon = crop(image, icon_box)
        button = crop(image, button_box)
        if diff_pixels(icon, baseline_icon) <= 2 and diff_pixels(button, baseline_button) <= 2:
            stable += 1
            if stable >= 2:
                return icon, button
        else:
            stable = 0
        time.sleep(.05)
    raise RuntimeError("Favicon and Reload button did not recover after loading stopped")


def verify_still_idle(hwnd, icon_box, button_box, baseline_icon, baseline_button, label):
    for _ in range(3):
        image = capture(hwnd)
        if diff_pixels(crop(image, icon_box), baseline_icon) > 2:
            raise RuntimeError(f"{label}: loading glyph resumed after stopping")
        if diff_pixels(crop(image, button_box), baseline_button) > 2:
            raise RuntimeError(f"{label}: Stop button did not stay reverted to Reload")
        time.sleep(.1)


def expect_ready(server, label, timeout=25):
    try:
        server.ready.get(timeout=timeout)
    except Empty as exc:
        raise RuntimeError(f"Timed out waiting for {label}") from exc


def exercise(hwnd, server, icon_box, button_box):
    move_pointer(hwnd, *neutral_point(hwnd))
    time.sleep(.1)
    base_icon, base_button = wait_idle_controls(hwnd, icon_box, button_box)
    check_glyph(base_icon, "Tab favicon")
    check_glyph(base_button, "Reload button")

    # F5 reload, with the fixture holding the document response open.
    server.gate.set()
    server.release.clear()
    server.waiting.clear()
    press_key(hwnd, wc.VK_F5)
    if not server.waiting.wait(timeout=15):
        raise RuntimeError("Delayed reload request did not reach the fixture")
    wait_loading_started(hwnd, icon_box, button_box, base_icon, base_button)
    frames, unique = collect_loading(hwnd, icon_box, button_box, base_icon, base_button)
    print(f"  loading: {frames} captures, {unique} distinct tab-icon frames, button showed Stop")

    server.release.set()
    expect_ready(server, "reloaded page")
    move_pointer(hwnd, *neutral_point(hwnd))
    time.sleep(.1)
    restored_icon, restored_button = wait_restored(hwnd, icon_box, button_box, base_icon, base_button)
    verify_still_idle(hwnd, icon_box, button_box, base_icon, base_button, "After reload")
    if server.requests != 2:
        raise RuntimeError(f"Expected 2 document requests after reload, saw {server.requests}")
    print("  completed: favicon and Reload button restored and stopped")

    # F5 reload again, then cancel while the server still holds the response.
    server.gate.set()
    server.release.clear()
    server.waiting.clear()
    before = server.requests
    press_key(hwnd, wc.VK_F5)
    if not server.waiting.wait(timeout=15):
        raise RuntimeError("Second delayed reload request did not reach the fixture")
    wait_loading_started(hwnd, icon_box, button_box, restored_icon, restored_button)
    time.sleep(.15)
    click(hwnd, *RELOAD_CENTER)
    time.sleep(.05)
    move_pointer(hwnd, *neutral_point(hwnd))
    time.sleep(.1)
    wait_restored(hwnd, icon_box, button_box, restored_icon, restored_button, timeout=10)
    server.release.set()
    try:
        server.ready.get(timeout=1.5)
    except Empty:
        pass
    else:
        raise RuntimeError("Stop did not cancel the delayed reload: the page load completed")
    verify_still_idle(hwnd, icon_box, button_box, restored_icon, restored_button, "After Stop")
    if server.requests != before + 1:
        raise RuntimeError("Stop test did not issue exactly one document request")
    print("  Stop cancelled the delayed reload before the response arrived")


def main(exe):
    ctypes.windll.user32.SetProcessDPIAware()
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as profile, \
            http.server.ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        server.lock = threading.Lock()
        server.requests = 0
        server.gate = threading.Event()
        server.waiting = threading.Event()
        server.release = threading.Event()
        server.aborted = threading.Event()
        server.ready = Queue()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        url = f"http://127.0.0.1:{server.server_port}/test"
        env = dict(os.environ, BLOOD_DESKTOP_ALLOW_PRIVATE="1", LOCALAPPDATA=profile)
        with subprocess.Popen([exe, url], cwd=exe.parent, env=env) as process:
            try:
                expect_ready(server, "initial page")
                hwnd = find_window(process)
                icon_box = scaled_box(hwnd, TAB_ICON)
                button_box = scaled_box(hwnd, RELOAD_BUTTON)
                exercise(hwnd, server, icon_box, button_box)
                gui.PostMessage(hwnd, wc.WM_CLOSE, 0, 0)
                if process.wait(timeout=10) != 0:
                    raise RuntimeError(f"Unexpected exit: {process.returncode}")
            finally:
                server.release.set()
                if process.poll() is None:
                    process.kill()
                server.shutdown()
    print("PASS: F5 reload animates the tab icon, shows Stop, restores favicon/Reload, and Stop cancels")


if __name__ == "__main__":
    main(Path(sys.argv[1] if len(sys.argv) > 1 else "out/Blood Desktop/blood-desktop.exe").resolve())
