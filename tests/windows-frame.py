"""Verify the integrated Windows caption using messages to our own test HWND."""
import ctypes
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

import win32api
import win32con as wc
import win32gui as gui
import win32process


def until(predicate, description):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        if result := predicate():
            return result
        time.sleep(.05)
    raise RuntimeError(f"Timed out: {description}")


def find(pid):
    found = []

    def visit(hwnd, _):
        if (win32process.GetWindowThreadProcessId(hwnd)[1] == pid
                and gui.IsWindowVisible(hwnd) and gui.GetClassName(hwnd) == "BloodUiWindowClass"):
            found.append(hwnd)

    gui.EnumWindows(visit, None)
    return found[0] if found else None


def check(hwnd):
    scale = ctypes.windll.user32.GetDpiForWindow(hwnd) / 96

    def point(x, y):
        width = gui.GetClientRect(hwnd)[2]
        return (width if x < 0 else 0) + round(x * scale), round(y * scale)

    def hit(x, y):
        screen = gui.ClientToScreen(hwnd, point(x, y))
        return gui.SendMessage(hwnd, wc.WM_NCHITTEST, 0, win32api.MAKELONG(*screen))

    def caption_click(x, code):
        client = point(x, 15)
        if hit(x, 15) != code:
            raise RuntimeError(f"Missing caption control {code}")
        screen = gui.ClientToScreen(hwnd, client)
        gui.PostMessage(hwnd, wc.WM_NCLBUTTONDOWN, code, win32api.MAKELONG(*screen))
        gui.PostMessage(hwnd, wc.WM_LBUTTONUP, 0, win32api.MAKELONG(*client))

    until(lambda: hit(110, 20) == wc.HTCLIENT, "interactive tab")
    for x, y, expected in [(110, 1, wc.HTTOP), (110, 63, wc.HTCLIENT),
                           (-190, 15, wc.HTCAPTION), (-115, 15, wc.HTMINBUTTON),
                           (-70, 15, wc.HTMAXBUTTON), (-23, 15, wc.HTCLOSE),
                           (-23, 38, wc.HTCLOSE), (-23, 40, wc.HTCLIENT)]:
        actual = hit(x, y)
        if actual != expected:
            raise RuntimeError(f"Hit at {x},{y}: {actual}, expected {expected}")
    original = gui.GetClientRect(hwnd)
    outer = gui.GetWindowRect(hwnd)
    # Drag each edge past the minimum; Escape should put the exact pre-drag
    # rectangle back. Send messages only to this fixture's window.
    width, height = original[2:]
    minimum = (round(500 * scale), round(320 * scale))
    for edge, start, end, size in [
        (wc.HTLEFT, (-2, height // 2), (width, height // 2), (minimum[0], height)),
        (wc.HTRIGHT, (width + 2, height // 2), (0, height // 2), (minimum[0], height)),
        (wc.HTTOP, (width // 2, 1), (width // 2, height), (width, minimum[1])),
        (wc.HTBOTTOM, (width // 2, height + 2), (width // 2, 0), (width, minimum[1])),
    ]:
        screen = win32api.MAKELONG(*gui.ClientToScreen(hwnd, start))
        if gui.SendMessage(hwnd, wc.WM_NCHITTEST, 0, screen) != edge:
            raise RuntimeError(f"Missing resize edge {edge}")
        gui.PostMessage(hwnd, wc.WM_NCLBUTTONDOWN, edge, screen)
        gui.PostMessage(hwnd, wc.WM_MOUSEMOVE, wc.MK_LBUTTON, win32api.MAKELONG(*end))
        until(lambda: gui.GetClientRect(hwnd)[2:] == size, f"minimum {size} at edge {edge}")
        gui.PostMessage(hwnd, wc.WM_KEYDOWN, wc.VK_ESCAPE, 1)
        gui.PostMessage(hwnd, wc.WM_KEYUP, wc.VK_ESCAPE, 0xC0000001)
        until(lambda: gui.GetWindowRect(hwnd) == outer, "Escape restores original bounds")
    for state in (wc.SW_SHOWMAXIMIZED, wc.SW_SHOWNORMAL):
        screen = gui.ClientToScreen(hwnd, point(-190, 15))
        gui.PostMessage(hwnd, wc.WM_NCLBUTTONDBLCLK, wc.HTCAPTION, win32api.MAKELONG(*screen))
        until(lambda: gui.GetWindowPlacement(hwnd)[1] == state, "title bar double-click")
    for code in (wc.HTCLIENT, wc.HTCLOSE):
        gui.PostMessage(hwnd, wc.WM_KEYDOWN, wc.VK_F11, 0)
        gui.PostMessage(hwnd, wc.WM_KEYUP, wc.VK_F11, 0)
        until(lambda: hit(-23, 15) == code, "F11 caption visibility")
    until(lambda: gui.GetClientRect(hwnd) == original, "fullscreen restore")
    caption_click(-70, wc.HTMAXBUTTON)
    until(lambda: gui.GetWindowPlacement(hwnd)[1] == wc.SW_SHOWMAXIMIZED, "maximize")
    caption_click(-70, wc.HTMAXBUTTON)
    until(lambda: gui.GetClientRect(hwnd) == original, "restore")
    caption_click(-115, wc.HTMINBUTTON)
    until(lambda: gui.IsIconic(hwnd), "minimize")
    gui.ShowWindow(hwnd, wc.SW_RESTORE)
    until(lambda: gui.GetClientRect(hwnd) == original, "restore after minimize")
    caption_click(-23, wc.HTCLOSE)


if __name__ == "__main__":
    ctypes.windll.user32.SetProcessDPIAware()
    exe = Path(sys.argv[1] if len(sys.argv) > 1 else "out/Blood Desktop/blood-desktop.exe").resolve()
    with tempfile.TemporaryDirectory() as profile:
        with subprocess.Popen([exe], cwd=exe.parent, env=dict(os.environ, LOCALAPPDATA=profile)) as process:
            try:
                check(until(lambda: find(process.pid), "Blood window"))
                if process.wait(timeout=12) != 0:
                    raise RuntimeError(f"Unexpected exit: {process.returncode}")
            finally:
                if process.poll() is None:
                    process.kill()
    print("PASS: caption, four resize edges, minimum size, Escape, F11, maximize, minimize, restore and close")
