"""Optional live Win32 mouse button test. Requires pywin32 and an interactive desktop."""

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

import win32con
import win32gui
import win32process


HEADER = 86  # Logical points: Blood Desktop header without a bookmarks bar.
TIMEOUT = 20
PAGE = """<!doctype html><title>Buttons test</title>
<style>
body { margin: 0; background: #abc; }
#pad { position: absolute; left: 0; top: 0; width: 300px; height: 60px; background: #def; }
#left, #middle { position: absolute; left: 0; width: 300px; height: 50px; font: 24px sans-serif; }
#left { top: 80px; background: #fdd; }
#middle { top: 140px; background: #dfd; }
</style>
<body>
<div id="pad"></div>
<a id="left" href="/left">left link</a>
<a id="middle" href="/middle">middle link</a>
<a id="context" style="position:absolute;left:320px;top:10px;width:180px;height:60px" href="/context">menu link</a>
<script>
document.addEventListener("mousemove", e => {
  if (e.clientX === 80 || e.clientX === 81) fetch("/presented");
});
const report = (type, e) => fetch(`/event?type=${type}&button=${e.button}&prevented=${e.defaultPrevented}&target=${e.target.id}`, { keepalive: true });
for (const type of ["mousedown", "mouseup", "contextmenu", "auxclick"]) {
  document.addEventListener(type, (e) => {
    if (type === "contextmenu" && e.target.id === "pad") e.preventDefault();
    report(type, e);
  });
}
requestAnimationFrame(() => setTimeout(() => fetch("/ready" + location.pathname), 350));
</script>"""
LANDING = """<!doctype html><title>{route}</title>
<body style="margin:0;background:#abc">
<script>requestAnimationFrame(() => setTimeout(() => fetch("/ready{route}"), 350))</script>"""
BUTTONS = {
    "right": (win32con.WM_RBUTTONDOWN, win32con.MK_RBUTTON, win32con.WM_RBUTTONUP),
    "middle": (win32con.WM_MBUTTONDOWN, win32con.MK_MBUTTON, win32con.WM_MBUTTONUP),
}


class Fixture(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        route = self.path.split("?", 1)[0]
        if route == "/test":
            body = PAGE
        elif route in ("/left", "/middle", "/context"):
            body = LANDING.format(route=route)
        else:
            body = ""
        data = body.encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)
        if route not in ("/test", "/favicon.ico"):
            self.server.events.put(self.path)


def find_window(process):
    handles = []

    def find(hwnd, _):
        if win32process.GetWindowThreadProcessId(hwnd)[1] == process.pid and win32gui.IsWindowVisible(hwnd):
            handles.append(hwnd)

    win32gui.EnumWindows(find, None)
    if not handles:
        raise RuntimeError("No visible Blood UI window")
    return max(handles, key=lambda h: win32gui.GetClientRect(h)[2])


def click(hwnd, x, y):
    scale = ctypes.windll.user32.GetDpiForWindow(hwnd) / 96
    point = round(x * scale) | (round(y * scale) << 16)
    for msg, flags in [(win32con.WM_MOUSEMOVE, 0), (win32con.WM_LBUTTONDOWN, 1),
                       (win32con.WM_LBUTTONUP, 0)]:
        win32gui.PostMessage(hwnd, msg, flags, point)


def button_click(hwnd, x, y, button):
    scale = ctypes.windll.user32.GetDpiForWindow(hwnd) / 96
    point = round(x * scale) | (round(y * scale) << 16)
    down, flag, up = BUTTONS[button]
    for msg, flags in [(win32con.WM_MOUSEMOVE, 0), (down, flag), (up, 0)]:
        win32gui.PostMessage(hwnd, msg, flags, point)


def page_event(kind, button, target, prevented=False):
    return f"/event?type={kind}&button={button}&prevented={str(prevented).lower()}&target={target}"


def wait_for_page(hwnd, events):
    # A DOM timer can fire before D3D12 presents the first interactive frame.
    scale = ctypes.windll.user32.GetDpiForWindow(hwnd) / 96
    deadline = time.monotonic() + TIMEOUT
    x = 80
    while time.monotonic() < deadline:
        x = 161 - x
        point = round(x * scale) | (round((HEADER + 15) * scale) << 16)
        win32gui.PostMessage(hwnd, win32con.WM_MOUSEMOVE, 0, point)
        try:
            if events.get(timeout=.15) == "/presented":
                return
        except Empty:
            pass
    raise RuntimeError("No interactive page surface")


def expect_all(events, expected, timeout=TIMEOUT):
    pending = list(expected)
    seen = []
    deadline = time.monotonic() + timeout
    while pending:
        try:
            event = events.get(timeout=max(0.0, deadline - time.monotonic()))
        except Empty:
            break
        seen.append(event)
        if event in pending:
            pending.remove(event)
    if pending:
        raise RuntimeError(f"Missing page callbacks {pending}; saw {seen}")
    return seen


def main(exe):
    ctypes.windll.user32.SetProcessDPIAware()
    with tempfile.TemporaryDirectory() as profile, http.server.ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        server.events = Queue()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        url = f"http://127.0.0.1:{server.server_port}/test"
        env = dict(os.environ, BLOOD_DESKTOP_ALLOW_PRIVATE="1", LOCALAPPDATA=profile)
        with subprocess.Popen([exe, url], cwd=exe.parent, env=env) as process:
            try:
                expect_all(server.events, ["/ready/test"])
                hwnd = find_window(process)
                wait_for_page(hwnd, server.events)
                button_click(hwnd, 150, HEADER + 30, "right")
                expect_all(server.events, [
                    page_event("mousedown", 2, "pad"),
                    page_event("contextmenu", 2, "pad", prevented=True),
                    page_event("mouseup", 2, "pad"),
                ])
                button_click(hwnd, 150, HEADER + 30, "middle")
                expect_all(server.events, [
                    page_event("mousedown", 1, "pad"),
                    page_event("mouseup", 1, "pad"),
                    page_event("auxclick", 1, "pad"),
                ])
                button_click(hwnd, 350, HEADER + 30, "right")
                expect_all(server.events, [page_event("contextmenu", 2, "context"),
                                           page_event("mouseup", 2, "context")])
                time.sleep(.35)  # CDP reply and menu presentation
                click(hwnd, 399, HEADER + 54)
                expect_all(server.events, ["/context", "/ready/context"])
                button_click(hwnd, 350, 21, "middle")  # Close the background tab.
                button_click(hwnd, 150, HEADER + 165, "middle")
                expect_all(server.events, [
                    page_event("mousedown", 1, "middle"),
                    page_event("mouseup", 1, "middle"),
                    page_event("auxclick", 1, "middle"),
                    "/middle",
                ])
                click(hwnd, 150, HEADER + 105)  # Original tab must still be active.
                expect_all(server.events, ["/left", "/ready/left"])
                win32gui.PostMessage(hwnd, win32con.WM_CLOSE, 0, 0)
                if process.wait(timeout=10) != 0:
                    raise RuntimeError(f"Unexpected exit: {process.returncode}")
            finally:
                if process.poll() is None:
                    process.kill()
                server.shutdown()
    print("PASS: right-click link menu, contextmenu prevention, auxclick and background middle-click tab")


if __name__ == "__main__":
    main(Path(sys.argv[1] if len(sys.argv) > 1 else "out/Blood Desktop/blood-desktop.exe").resolve())
