"""Live Win32 regression for tab drag reordering in Blood Desktop.

Requires pywin32, NumPy and an interactive desktop. Starts an isolated Blood
Desktop process with a temporary profile, opens three distinctly colored pages
as tabs through real middle-clicks on links, drags the tabs with Win32 mouse
messages and verifies the actual order through tab clicks, page signals and
captured page colors. It also covers page state preservation, a small
movement click, Escape cancellation, the visible reorder animation and closing
a tab after reordering.
"""

import ctypes
import http.server
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import threading
import time
from urllib.parse import parse_qs, urlsplit

import numpy as np
import win32api
import win32con as wc
import win32gui as gui


compositor = runpy.run_path(str(Path(__file__).with_name("windows-compositor.py")))
capture = compositor["capture"]
buttons = runpy.run_path(str(Path(__file__).with_name("windows-buttons.py")))
find_window = buttons["find_window"]
click = buttons["click"]
button_click = buttons["button_click"]

TIMEOUT = 25
HEADER = buttons["HEADER"]
PAGE_CLICK = (420, HEADER + 180)
PRESENT_Y = HEADER + 15
SAMPLE_BOX = (450, HEADER + 150, 550, HEADER + 230)
ANIMATION_WINDOW = 0.9
ANIMATION_PIXELS = 20
PALETTE = {
    "A": (230, 57, 70),    # #e63946
    "B": (42, 157, 143),   # #2a9d8f
    "C": (233, 196, 106),  # #e9c46a
}


class EventTimeout(RuntimeError):
    pass


class Events:
    def __init__(self):
        self.condition = threading.Condition()
        self.items = []

    def add(self, item):
        with self.condition:
            self.items.append(item)
            self.condition.notify_all()

    def mark(self):
        with self.condition:
            return len(self.items)

    def find(self, predicate, start=0):
        with self.condition:
            for item in self.items[start:]:
                if predicate(item):
                    return item
        return None

    def seen(self, predicate):
        return self.find(predicate) is not None

    def count(self, predicate):
        with self.condition:
            return sum(1 for item in self.items if predicate(item))

    def snapshot(self, start=0):
        with self.condition:
            return list(self.items[start:])

    def wait(self, predicate, label, timeout=TIMEOUT, start=0):
        deadline = time.monotonic() + timeout
        with self.condition:
            while True:
                for item in self.items[start:]:
                    if predicate(item):
                        return item
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    recent = self.items[max(0, len(self.items) - 25):]
                    raise EventTimeout(f"Timed out waiting for {label}; recent events: {recent}")
                self.condition.wait(remaining)


def page_html(tab_id):
    r, g, b = PALETTE[tab_id]
    script = """
let count = 0;
const id = "%s";
addEventListener("mousedown", e => {
  if (e.button !== 0) return;
  count += 1;
  fetch("/click?id=" + id + "&count=" + count, { keepalive: true });
});
addEventListener("mousemove", e => {
  if (e.clientX === 80 || e.clientX === 81) fetch("/presented/" + id);
});
fetch("/ready/" + id, { keepalive: true });
""" % tab_id
    return """<!doctype html><title>Page %s</title>
<style>
html, body { margin: 0; width: 100%%; height: 100%%; overflow: hidden; background: rgb(%d, %d, %d); }
a { position: absolute; top: 20px; width: 160px; height: 64px; background: #fff; color: #000; font: 20px sans-serif; }
#openB { left: 20px; }
#openC { left: 200px; }
</style>
<body>
<a id="openB" href="/tab/B">open B</a>
<a id="openC" href="/tab/C">open C</a>
<script>%s</script></body>""" % (tab_id, r, g, b, script)


class Fixture(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, status, body=b""):
        try:
            self.send_response(status)
            if body:
                self.send_header("Content-Type", "text/html")
                self.send_header("Cache-Control", "no-store")
                self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            if body:
                self.wfile.write(body)
        except (ConnectionResetError, ConnectionAbortedError, BrokenPipeError, OSError):
            pass  # The isolated browser exits with outstanding fetches.

    def do_GET(self):
        parsed = urlsplit(self.path)
        path = parsed.path
        query = parse_qs(parsed.query)
        events = self.server.events
        if path.startswith("/tab/"):
            tab_id = path[len("/tab/"):]
            events.add(("tab", tab_id))
            if tab_id not in PALETTE:
                self.reply(404)
                return
            self.reply(200, page_html(tab_id).encode("utf-8"))
        elif path.startswith("/ready/"):
            events.add(("ready", path[len("/ready/"):]))
            self.reply(204)
        elif path == "/click":
            events.add(("click", query.get("id", [""])[0], int(query.get("count", ["0"])[0])))
            self.reply(204)
        elif path.startswith("/presented/"):
            events.add(("presented", path[len("/presented/"):]))
            self.reply(204)
        elif path == "/favicon.ico":
            self.reply(204)
        else:
            self.reply(404)


def dpi_scale(hwnd):
    return ctypes.windll.user32.GetDpiForWindow(hwnd) / 96


def post_mouse(hwnd, message, x, y, flags=0):
    scale = dpi_scale(hwnd)
    gui.PostMessage(hwnd, message, flags, win32api.MAKELONG(round(x * scale), round(y * scale)))


def post_key(hwnd, vk):
    gui.PostMessage(hwnd, wc.WM_KEYDOWN, vk, 1)
    gui.PostMessage(hwnd, wc.WM_KEYUP, vk, 0xC0000001)


def strip_crop(hwnd, image):
    scale = dpi_scale(hwnd)
    height = min(image.shape[0], max(1, round(40 * scale)))
    return image[:height, :].copy()


def diff_pixels(a, b, tolerance=8):
    if a.shape != b.shape:
        raise RuntimeError(f"Crops differ in shape: {a.shape} vs {b.shape}")
    delta = np.abs(a.astype(np.int16) - b.astype(np.int16))
    return int((delta.max(axis=2) > tolerance).sum())


def wait_strip_stable(hwnd, timeout=5):
    deadline = time.monotonic() + timeout
    previous = None
    stable = 0
    while time.monotonic() < deadline:
        current = strip_crop(hwnd, capture(hwnd))
        if previous is not None and diff_pixels(current, previous) <= 2:
            stable += 1
            if stable >= 3:
                return current
        else:
            stable = 0
        previous = current
        time.sleep(.05)
    raise RuntimeError("Tab strip did not settle after the drag")


def wait_strip_changed(hwnd, previous, timeout=8):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        current = strip_crop(hwnd, capture(hwnd))
        if diff_pixels(current, previous) >= 50:
            return current
        time.sleep(.03)
    raise RuntimeError("Tab strip did not change after the drag")


def expect_color(hwnd, tab_id, timeout=8):
    expected = np.array(PALETTE[tab_id], dtype=np.int16)
    scale = dpi_scale(hwnd)
    x0, y0, x1, y1 = (round(v * scale) for v in SAMPLE_BOX)
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        image = capture(hwnd)
        region = image[y0:y1, x0:x1].astype(np.int16)
        if region.size:
            delta = np.abs(region - expected)
            last = (region.reshape(-1, 3).mean(axis=0).round(1).tolist(), int(delta.max()))
            if int(delta.max()) <= 4:
                return
        time.sleep(.03)
    raise RuntimeError(
        f"Page {tab_id} color {PALETTE[tab_id]} was not visible in the content area; last sample {last}")


def tab_span(hwnd, index, total, active):
    """Horizontal span of a tab in the current strip layout (desktop/ui/main.blood)."""
    scale = dpi_scale(hwnd)
    width = gui.GetClientRect(hwnd)[2] / scale
    fullscreen = False
    available = max(38.0, width - 40.0 - 28.0 - 42.0 - (0.0 if fullscreen else 137.0))
    slots = 1 + int((available - 38.0) / 14.0)
    visible = max(1, min(total, slots))
    first = active - slots + 1 if active >= slots else 0
    if not (first <= index < min(total, first + slots)):
        raise RuntimeError(f"Tab slot {index} is not visible (first={first}, slots={slots})")
    selected_step = min(238.0, max(38.0, available / visible))
    step = min(238.0, (available - selected_step) / max(1, visible - 1))
    tab_width = (selected_step if index == active else step) - 6.0
    left = 40.0 + (index - first) * step
    return left, left + tab_width


def tab_point(hwnd, index, total, active, fraction=0.5):
    left, right = tab_span(hwnd, index, total, active)
    return left + (right - left) * fraction, 20.0


def wait_presented(hwnd, events, tab_id, timeout=TIMEOUT):
    """Send real hover moves to the page until that page answers."""
    mark = events.mark()
    deadline = time.monotonic() + timeout
    x = 80
    while time.monotonic() < deadline:
        x = 161 - x
        post_mouse(hwnd, wc.WM_MOUSEMOVE, x, PRESENT_Y)
        until = time.monotonic() + 0.08
        while time.monotonic() < until:
            if events.find(lambda event: event == ("presented", tab_id), mark):
                return
            time.sleep(.01)
    others = sorted({event[1] for event in events.snapshot(mark)
                      if len(event) > 1 and event[0] == "presented"})
    raise RuntimeError(
        f"Timed out waiting for page {tab_id} to receive pointer input; pages that answered: {others}")


def drag_tabs(hwnd, start, end, escape=False, capture_after=False, steps=14, step_delay=.03):
    post_mouse(hwnd, wc.WM_MOUSEMOVE, *start)
    time.sleep(.08)
    post_mouse(hwnd, wc.WM_LBUTTONDOWN, *start, flags=wc.MK_LBUTTON)
    time.sleep(.06)
    frames = []
    for step in range(1, steps + 1):
        x = start[0] + (end[0] - start[0]) * step / steps
        y = start[1] + (end[1] - start[1]) * step / steps
        post_mouse(hwnd, wc.WM_MOUSEMOVE, x, y, flags=wc.MK_LBUTTON)
        if capture_after and step >= steps // 2:
            frames.append(strip_crop(hwnd, capture(hwnd)))
        time.sleep(step_delay)
    time.sleep(.1)
    if escape:
        post_key(hwnd, wc.VK_ESCAPE)
        time.sleep(.12)
    post_mouse(hwnd, wc.WM_LBUTTONUP, *end)
    if not capture_after:
        return []
    deadline = time.monotonic() + ANIMATION_WINDOW
    while True:
        frames.append(strip_crop(hwnd, capture(hwnd)))
        if time.monotonic() >= deadline:
            break
        time.sleep(.005)
    return frames


def exercise(hwnd, events):
    counts = {key: 0 for key in PALETTE}
    active = 0

    def ensure_ready(tab_id):
        if not events.seen(lambda event: event == ("ready", tab_id)):
            events.wait(lambda event: event == ("ready", tab_id),
                         f"page {tab_id} ready", timeout=TIMEOUT)

    def click_page(tab_id):
        ensure_ready(tab_id)
        # A queued mousemove can reach the newly active page before its first
        # frame is presented, while Blood UI still has no page hit target. Wait
        # for the real presented pixels before sending pointer input.
        expect_color(hwnd, tab_id)
        wait_presented(hwnd, events, tab_id)
        mark = events.mark()
        click(hwnd, *PAGE_CLICK)
        event = events.wait(lambda item: item[0] == "click",
                             f"click signal from page {tab_id}", timeout=TIMEOUT, start=mark)
        _, got, count = event
        if got != tab_id:
            raise RuntimeError(f"Expected active page {tab_id}, but page {got} received the click")
        counts[tab_id] += 1
        if count != counts[tab_id]:
            raise RuntimeError(
                f"Page {tab_id} state was not preserved: expected click #{counts[tab_id]}, page reported #{count}")
        expect_color(hwnd, tab_id)

    def verify_order(expected):
        nonlocal active
        for slot, tab_id in enumerate(expected):
            click(hwnd, *tab_point(hwnd, slot, len(expected), active, 0.5))
            active = slot
            click_page(tab_id)

    # Initial tab A: wait until the page accepts real pointer input and click it.
    verify_order(["A"])

    # Open B and C as background tabs using real middle-clicks on page links.
    for tab_id, link_x in (("B", 100), ("C", 280)):
        mark = events.mark()
        button_click(hwnd, link_x, HEADER + 50, "middle")
        events.wait(lambda event, wanted=tab_id: event == ("tab", wanted),
                     f"middle-click link to open background tab {tab_id}", timeout=TIMEOUT, start=mark)
    verify_order(["A", "B", "C"])
    print("  three tabs opened via middle-clicks; initial order A, B, C verified")

    # A small movement on B must count as a click, not a drag reorder.
    start = tab_point(hwnd, 1, 3, active, 0.5)
    drag_tabs(hwnd, start, (start[0] + 2.0, start[1] + 1.0), steps=2, step_delay=.04)
    active = 1
    click_page("B")
    verify_order(["A", "B", "C"])
    print("  small movement selected B without reordering")

    # Escape during a drag must cancel it and leave the active tab and order intact.
    click(hwnd, *tab_point(hwnd, 0, 3, active, 0.5))
    active = 0
    click_page("A")
    start = tab_point(hwnd, 0, 3, active, 0.5)
    end = tab_point(hwnd, 2, 3, active, 0.75)
    drag_tabs(hwnd, start, end, escape=True)
    time.sleep(.2)
    wait_strip_stable(hwnd)
    click_page("A")
    verify_order(["A", "B", "C"])
    print("  Escape cancelled the drag; A stayed active and the order stayed A, B, C")

    # Drag the first (active) tab to the last slot and observe the animation.
    click(hwnd, *tab_point(hwnd, 0, 3, active, 0.5))
    active = 0
    click_page("A")
    before = strip_crop(hwnd, capture(hwnd))
    start = tab_point(hwnd, 0, 3, active, 0.5)
    end = tab_point(hwnd, 2, 3, active, 0.75)
    frames = drag_tabs(hwnd, start, end, capture_after=True)
    final = wait_strip_stable(hwnd)
    if diff_pixels(final, before) < 50:
        raise RuntimeError("Dragging the first tab to the last did not change the tab strip")
    intermediate = [frame for frame in frames
                     if diff_pixels(frame, before) >= ANIMATION_PIXELS
                     and diff_pixels(frame, final) >= ANIMATION_PIXELS]
    if not intermediate:
        raise RuntimeError(
            f"Tab reorder animation was not observed: {len(frames)} PrintWindow captures, "
            "none differed from both the before and after strips")
    print(f"  first->last reorder animation: {len(frames)} captures, {len(intermediate)} intermediate frames")
    active = 2
    click_page("A")  # The dragged active tab stayed active at its new index.
    verify_order(["B", "C", "A"])
    print("  first->last reorder verified as B, C, A with A's page state intact")

    # Move the last tab back to the first slot while C (slot 1) is active.
    click(hwnd, *tab_point(hwnd, 1, 3, active, 0.5))
    active = 1
    click_page("C")
    before = strip_crop(hwnd, capture(hwnd))
    start = tab_point(hwnd, 2, 3, active, 0.5)
    end = tab_point(hwnd, 0, 3, active, 0.25)
    drag_tabs(hwnd, start, end)
    wait_strip_changed(hwnd, before)
    wait_strip_stable(hwnd)
    active = 2
    click_page("C")  # C shifted right with A's move and must still be active.
    verify_order(["A", "B", "C"])
    print("  last->first reorder verified as A, B, C with C still active")

    # Reorder again to [B, C, A], then close the first tab B by middle-click.
    before = strip_crop(hwnd, capture(hwnd))
    start = tab_point(hwnd, 0, 3, active, 0.5)
    end = tab_point(hwnd, 2, 3, active, 0.75)
    drag_tabs(hwnd, start, end)
    wait_strip_changed(hwnd, before)
    wait_strip_stable(hwnd)
    active = 1  # C moved from slot 2 to slot 1 with A's move.
    click_page("C")
    before_close = strip_crop(hwnd, capture(hwnd))
    button_click(hwnd, *tab_point(hwnd, 0, 3, active, 0.5), "middle")
    wait_strip_changed(hwnd, before_close)
    wait_strip_stable(hwnd)
    active = 0  # Closing B moved C to the first slot; C must remain active.
    click_page("C")
    verify_order(["C", "A"])
    print("  closing B after reorder left C, A with C's page state intact")

    for tab_id in PALETTE:
        loads = events.count(lambda event, wanted=tab_id: event == ("tab", wanted))
        if loads != 1:
            raise RuntimeError(
                f"Page {tab_id} was loaded {loads} times; tab drag must not reload pages")


def main(exe):
    ctypes.windll.user32.SetProcessDPIAware()
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as profile, \
            http.server.ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        server.events = Events()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        url = f"http://127.0.0.1:{server.server_port}/tab/A"
        env = dict(os.environ, BLOOD_DESKTOP_ALLOW_PRIVATE="1", LOCALAPPDATA=profile)
        with subprocess.Popen([str(exe), url], cwd=exe.parent, env=env) as process:
            try:
                server.events.wait(lambda event: event == ("ready", "A"),
                                    "initial page A ready", timeout=TIMEOUT)
                deadline = time.monotonic() + TIMEOUT
                while True:
                    try:
                        hwnd = find_window(process)
                        break
                    except RuntimeError:
                        if process.poll() is not None or time.monotonic() > deadline:
                            raise
                        time.sleep(.05)
                exercise(hwnd, server.events)
                gui.PostMessage(hwnd, wc.WM_CLOSE, 0, 0)
                if process.wait(timeout=10) != 0:
                    raise RuntimeError(f"Unexpected exit: {process.returncode}")
            finally:
                if process.poll() is None:
                    process.kill()
                server.shutdown()
    print("PASS: tab drag reorder first->last and last->first, page state preserved, "
          "small movement click, Escape cancellation, animation and close after reorder")


if __name__ == "__main__":
    main(Path(sys.argv[1] if len(sys.argv) > 1 else "out/Blood Desktop/blood-desktop.exe").resolve())
