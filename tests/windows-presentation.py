"""Sample the test window's composed client during a real held resize (pywin32, numpy).

PrintWindow is synchronous and can affect timing. Counts are observed changes,
not FPS. Post input independently so capture costs don't slow the pointer.
"""
import ctypes
from pathlib import Path
import runpy
import sys
import threading
import time

import numpy as np
import win32api
import win32con as wc
import win32gui as gui
import win32ui


run = runpy.run_path(str(Path(__file__).with_name("windows-resize.py")))["run"]
PAGE = b"""<!doctype html><title>Presentation</title>
<style>
body { margin:0; background:#c8f0a0; color:#333; font:14px/18px Consolas }
aside { position:fixed; top:0; left:40vw; width:2vw; height:100vh; background:#f0f; z-index:2 }
</style><aside></aside>""" + b"".join(
    f"<div>Row {i}: The quick brown fox jumps over the lazy dog while the "
    "window resizes and this local text reflows.</div>".encode() for i in range(140))


def sample(hwnd, scale):
    w, h = gui.GetClientRect(hwnd)[2:]
    handle = gui.GetDC(hwnd)
    src = win32ui.CreateDCFromHandle(handle)
    dst = src.CreateCompatibleDC()
    bmp = win32ui.CreateBitmap()
    bmp.CreateCompatibleBitmap(src, w, h)
    previous = dst.SelectObject(bmp)
    try:
        if not ctypes.windll.user32.PrintWindow(hwnd, dst.GetSafeHdc(), 3):
            raise RuntimeError("PrintWindow failed")
        # A shrink during PrintWindow leaves unused space in the destination.
        cw, ch = gui.GetClientRect(hwnd)[2:]
        pixels = np.frombuffer(bmp.GetBitmapBits(True), dtype=np.uint8).reshape(h, w, 4)
    finally:
        dst.SelectObject(previous)
        gui.DeleteObject(bmp.GetHandle())
        dst.DeleteDC()
        gui.ReleaseDC(hwnd, handle)
    w, h = min(w, cw), min(h, ch)
    b, g, r = pixels[round(120 * scale), :w, :3].T
    stripe = np.flatnonzero((r > 200) & (b > 200) & (g < 60))
    # Estimate the layout width from both edges, including during shrink.
    rendered = (int(stripe[0]) + int(stripe[-1]) + 1) / .82 if stripe.size else 0
    # Ignore the outer two physical pixels for fractional DPI rounding.
    edge = pixels[[round(y * scale) for y in (20, 63, 120)], w - 3, :3]
    bottom = pixels[h - 3, w // 2, :3]
    blank = bool((edge.max(axis=1) < 20).any() or bottom.max() < 20)
    return w, h, rendered, blank


def check(hwnd, _):
    scale = ctypes.windll.user32.GetDpiForWindow(hwnd) / 96
    original = gui.GetWindowRect(hwnd)
    full = gui.GetClientRect(hwnd)[2:]
    small = tuple(max(round(n * .6), round(limit * scale))
                  for n, limit in zip(full, (500, 320)))

    def settle(size):
        start = time.monotonic()
        while time.monotonic() - start < 15:
            w, h, rendered, blank = sample(hwnd, scale)
            if (w, h) == size and abs(rendered - w) <= 3 and not blank:
                return (time.monotonic() - start) * 1000
            time.sleep(.025)
        raise RuntimeError(f"Expected {size}, got {w}x{h}, marker width {rendered}, blank={blank}")

    settle(full)
    corner = win32api.MAKELONG(*gui.ClientToScreen(hwnd, full))
    gui.PostMessage(hwnd, wc.WM_NCLBUTTONDOWN, wc.HTBOTTOMRIGHT, corner)
    for label, start, end in (("shrink", full, small), ("grow", small, full)):
        samples, widths = [], set()
        target = start

        def move():
            nonlocal target
            begin = time.monotonic()
            while True:
                t = min(1., (time.monotonic() - begin) / 2)
                target = tuple(round(a + t * (b - a)) for a, b in zip(start, end))
                gui.PostMessage(hwnd, wc.WM_MOUSEMOVE, wc.MK_LBUTTON, win32api.MAKELONG(*target))
                widths.add(gui.GetClientRect(hwnd)[2])
                if t >= 1:
                    return
                time.sleep(.01)

        driver = threading.Thread(target=move)
        driver.start()
        try:
            while driver.is_alive():
                requested = target[0]
                w, _, rendered, blank = sample(hwnd, scale)
                samples.append((requested, w, rendered, blank))
                time.sleep(.016)
        finally:
            driver.join()
        if end == full:
            gui.PostMessage(hwnd, wc.WM_LBUTTONUP, 0, win32api.MAKELONG(*full))
        elapsed = settle(end)
        layouts = {round(r) for _, _, r, _ in samples if r}
        blanks = sum(blank for _, _, _, blank in samples)
        print(f"{label}: {len(widths)} client widths, {len(layouts)} page widths, "
              f"{blanks}/{len(samples)} black edges, settled in {elapsed:.0f} ms")
        if len(widths) < 5 or len(layouts) < 2:
            raise RuntimeError("No sustained live resizing")
        for name, errors in (
                ("window vs pointer", [abs(w - x) for x, w, _, _ in samples]),
                ("page vs window", [abs(r - w) for _, w, r, _ in samples if r])):
            median, p95 = np.percentile(errors, [50, 95])
            print(f"  {name}: median {median:.1f}px, p95 {p95:.1f}px")
        if any(not r for _, _, r, _ in samples) or blanks > 0:
            raise RuntimeError("Missing page marker or black edge during drag")
    if gui.GetWindowRect(hwnd) != original:
        raise RuntimeError("Window failed to return to the original bounds")


if __name__ == "__main__":
    run(Path(sys.argv[1] if len(sys.argv) > 1 else "out/Blood Desktop/blood-desktop.exe").resolve(),
        PAGE, check)
    print("PASS: live client and page presentation during shrink, growth and release")
