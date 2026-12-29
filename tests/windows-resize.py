"""Verify continuous drag and page reflow, sending messages only to the fixture HWND."""
import ctypes
import http.server
import os
from pathlib import Path
from queue import Empty, Queue
import subprocess
import sys
import tempfile
import threading
import time
from urllib.parse import parse_qs, urlsplit

import win32api
import win32con as wc
import win32gui as gui
import win32process


PAGE = b"""<!doctype html><title>Resize test</title>
<body style="margin:0;background:#abc">
<script>
let seq = 0, pending = false;
function report() {
  if (pending) return;
  pending = true;
  fetch(`/size?w=${innerWidth}&h=${innerHeight}&dpr=${devicePixelRatio}&seq=${seq++}`)
    .then(() => pending = false, () => pending = false);
}
// Sample instead of creating a network request on every resize event.
setInterval(report, 60);
report();
</script>"""


class Fixture(http.server.BaseHTTPRequestHandler):
    def handle(self):
        try:
            super().handle()
        except ConnectionResetError:
            pass  # The test browser exits with outstanding requests.

    def do_GET(self):
        route = urlsplit(self.path)
        if route.path == "/test":
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.send_header("Content-Length", str(len(self.server.page)))
            self.end_headers()
            self.wfile.write(self.server.page)
            return
        if route.path == "/size":
            query = parse_qs(route.query)
            self.server.sizes.put((time.monotonic(), int(query["w"][0]), int(query["h"][0]),
                                   float(query["dpr"][0])))
        self.send_response(204)
        self.end_headers()

    def log_message(self, *_):
        pass


def find(pid):
    found = []

    def visit(hwnd, _):
        if (win32process.GetWindowThreadProcessId(hwnd)[1] == pid
                and gui.IsWindowVisible(hwnd) and gui.GetClassName(hwnd) == "BloodUiWindowClass"):
            found.append(hwnd)

    gui.EnumWindows(visit, None)
    return found[0] if found else None


def check(hwnd, reports):
    scale = ctypes.windll.user32.GetDpiForWindow(hwnd) / 96
    width, height = gui.GetClientRect(hwnd)[2:]
    original = gui.GetWindowRect(hwnd)

    def expect(rect, label):
        # A fresh page report must match both the requested bounds and
        # the client in logical pixels, excluding the 86 DIP header.
        start = time.monotonic()
        last = None
        while time.monotonic() - start < 15:
            try:
                stamp, w, h, dpr = reports.get(timeout=.2)
            except Empty:
                continue
            last = w, h, dpr
            expected_dpr = min(scale, (4096 * 96 // max(w, h)) / 96)
            cw, ch = gui.GetClientRect(hwnd)[2:]
            if (stamp >= start and gui.GetWindowRect(hwnd) == rect
                    and abs(dpr - expected_dpr) < .001
                    and abs(cw / scale - w) <= 1 and abs(ch / scale - 86 - h) <= 1):
                return
        raise RuntimeError(f"{label}: expected {rect}, got {gui.GetWindowRect(hwnd)}, page {last}")

    def post(msg, screen, flags=0):
        gui.PostMessage(hwnd, msg, flags, win32api.MAKELONG(*gui.ScreenToClient(hwnd, screen)))

    expect(original, "initial load")
    for edge, corner, sign in [(wc.HTBOTTOMRIGHT, (width, height), -1), (wc.HTTOPLEFT, (-1, 1), 1)]:
        x, y = gui.ClientToScreen(hwnd, corner)
        point = win32api.MAKELONG(x, y)
        if gui.SendMessage(hwnd, wc.WM_NCHITTEST, 0, point) != edge:
            raise RuntimeError(f"Missing resize corner {edge}")
        gui.PostMessage(hwnd, wc.WM_NCLBUTTONDOWN, edge, point)
        # Keep moving without waiting for individual resize acknowledgements.
        # Shrink and reverse direction while still holding the button.
        for start, end in [(0, 1), (1, 0)]:
            begin = time.monotonic()
            windows, pages = set(), set()
            while True:
                t = min(1, (time.monotonic() - begin) / 1.2)
                delta = sign * scale * (start + (end - start) * t)
                dx, dy = round(320 * delta), round(200 * delta)
                post(wc.WM_MOUSEMOVE, (x + dx, y + dy), wc.MK_LBUTTON)
                windows.add(gui.GetClientRect(hwnd)[2:])
                while True:
                    try:
                        stamp, w, h, _ = reports.get_nowait()
                    except Empty:
                        break
                    if stamp >= begin:
                        pages.add((w, h))
                if t >= 1:
                    break
                time.sleep(.01)
            print(f"Corner {edge}: {len(windows)} window sizes, {len(pages)} page sizes during movement")
            if len(windows) < 4 or len(pages) < 2:
                raise RuntimeError("Resize stalled during continuous movement")
            left, top, right, bottom = original
            target = ((left, top, right + dx, bottom + dy) if sign < 0
                      else (left + dx, top + dy, right, bottom))
            expect(target, "before release")
        # The release itself can carry one last movement. Subsequent motion
        # must leave the window alone even if another button press is held.
        shift = 12 if sign > 0 else 0
        post(wc.WM_LBUTTONUP, (x + shift, y + shift))
        post(wc.WM_MOUSEMOVE, (x + 80, y + 80), wc.MK_LBUTTON)
        expect((left + shift, top + shift, right, bottom), "after release")


def run(exe, page, test):
    ctypes.windll.user32.SetProcessDPIAware()
    with tempfile.TemporaryDirectory() as profile, \
            http.server.ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        server.sizes = Queue()
        server.page = page
        threading.Thread(target=server.serve_forever, daemon=True).start()
        env = dict(os.environ, BLOOD_DESKTOP_ALLOW_PRIVATE="1", LOCALAPPDATA=profile)
        url = f"http://127.0.0.1:{server.server_port}/test"
        with subprocess.Popen([exe, url], cwd=exe.parent, env=env) as process:
            try:
                deadline = time.monotonic() + 15
                while not (hwnd := find(process.pid)):
                    if process.poll() is not None or time.monotonic() > deadline:
                        raise RuntimeError("Missing Blood window")
                    time.sleep(.05)
                test(hwnd, server.sizes)
                gui.PostMessage(hwnd, wc.WM_CLOSE, 0, 0)
                if process.wait(timeout=10) != 0:
                    raise RuntimeError(f"Unexpected exit: {process.returncode}")
            finally:
                if process.poll() is None:
                    process.kill()
                server.shutdown()


def main(exe):
    run(exe, PAGE, check)
    print("PASS: live drag, viewport reflow, anchored opposite corners and release")


if __name__ == "__main__":
    main(Path(sys.argv[1] if len(sys.argv) > 1 else "out/Blood Desktop/blood-desktop.exe").resolve())
