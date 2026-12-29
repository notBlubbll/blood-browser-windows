"""Optional live Win32 input test. Requires pywin32 and an interactive desktop."""

import ctypes
import http.server
import json
import os
from pathlib import Path
from queue import Empty, Queue
import subprocess
import sys
import tempfile
import threading

import win32con
import win32gui
import win32process


class Fixture(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = b"""<!doctype html><title>Window test</title>
        <body style="margin:0;background:#abc">
        <button style="width:160px;height:60px" onclick="location.href='/clicked'">Click me</button>
        <script>requestAnimationFrame(()=>setTimeout(()=>fetch('/ready'+location.pathname),350))</script>"""
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
        if self.path.startswith("/ready"):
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


def double_click(hwnd, x, y):
    scale = ctypes.windll.user32.GetDpiForWindow(hwnd) / 96
    point = round(x * scale) | (round(y * scale) << 16)
    win32gui.PostMessage(hwnd, win32con.WM_MOUSEMOVE, 0, point)
    for _ in range(2):
        win32gui.PostMessage(hwnd, win32con.WM_LBUTTONDOWN, win32con.MK_LBUTTON, point)
        win32gui.PostMessage(hwnd, win32con.WM_LBUTTONUP, 0, point)


def key(hwnd, vk):
    win32gui.PostMessage(hwnd, win32con.WM_KEYDOWN, vk, 1)
    win32gui.PostMessage(hwnd, win32con.WM_KEYUP, vk, 0xC0000001)


def expect(events, path):
    try:
        observed = events.get(timeout=25)
    except Empty as exc:
        raise RuntimeError(f"No page callback for {path}") from exc
    if observed != path:
        raise RuntimeError(f"Expected {path}, got {observed}")


def main(exe):
    ctypes.windll.user32.SetProcessDPIAware()
    with tempfile.TemporaryDirectory() as profile, http.server.ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        server.events = Queue()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        url = f"http://127.0.0.1:{server.server_port}/test"
        bookmarks = Path(profile) / "BloodDesktop" / "bookmarks.json"
        bookmarks.parent.mkdir()
        bookmarks.write_text(json.dumps([url.replace("/test", "/saved")]), encoding="utf-8")
        env = dict(os.environ, BLOOD_DESKTOP_ALLOW_PRIVATE="1", LOCALAPPDATA=profile)
        with subprocess.Popen([exe, url], cwd=exe.parent, env=env) as process:
            try:
                expect(server.events, "/ready/test")
                hwnd = find_window(process)
                click(hwnd, 60, 150)  # 86-point header plus 34-point bookmarks bar.
                expect(server.events, "/ready/clicked")
                click(hwnd, 390, 63)
                key(hwnd, win32con.VK_END)
                for _ in "clicked":
                    key(hwnd, win32con.VK_BACK)
                for char in "typed":
                    win32gui.PostMessage(hwnd, win32con.WM_CHAR, ord(char), 1)
                key(hwnd, win32con.VK_RETURN)
                expect(server.events, "/ready/typed")
                click(hwnd, 23, 63)  # Toolbar Back.
                expect(server.events, "/ready/clicked")
                click(hwnd, 59, 63)  # Toolbar Forward.
                expect(server.events, "/ready/typed")
                # Two normal clicks select the whole address, so typing the
                # full replacement URL replaces it without End/Backspace or
                # clipboard access.
                double_click(hwnd, 390, 63)
                replacement = f"http://127.0.0.1:{server.server_port}/replaced"
                for char in replacement:
                    win32gui.PostMessage(hwnd, win32con.WM_CHAR, ord(char), 1)
                key(hwnd, win32con.VK_RETURN)
                expect(server.events, "/ready/replaced")
                click(hwnd, 45, 102)
                expect(server.events, "/ready/saved")
                win32gui.PostMessage(hwnd, win32con.WM_CLOSE, 0, 0)
                if process.wait(timeout=10) != 0:
                    raise RuntimeError(f"Unexpected exit: {process.returncode}")
            finally:
                if process.poll() is None:
                    process.kill()
                server.shutdown()
    print("PASS: Win32 click, DOM navigation, address editing, double-click address replacement, Enter, Back, Forward, bookmark and window close")


if __name__ == "__main__":
    main(Path(sys.argv[1] if len(sys.argv) > 1 else "out/Blood Desktop/blood-desktop.exe").resolve())
