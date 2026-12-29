"""Check real page scroll events and the pixels of the Blood UI scrollbars."""
import ctypes
import os
from pathlib import Path
from queue import Empty
import runpy
import sys
import time
from unittest.mock import patch

import numpy as np
import win32api
import win32con as wc
import win32gui as gui

helpers = runpy.run_path(str(Path(__file__).with_name("windows-compositor.py")))
PAGE = b"""<!doctype html><style>
html,body{margin:0;background:#10805e}
#sheet{height:4000px;width:3000px}
#inner{position:fixed;left:40px;top:40px;width:280px;height:220px;overflow:auto;background:#103050}
#inner div{height:1500px}
button{position:fixed;left:370px;top:48px;width:180px;height:60px}
</style><div id="sheet"></div><section id="inner"><div></div></section>
<button id="mode">Hide</button><script>
const root=document.documentElement, nested=document.getElementById('inner');
function report(k, x, y) {fetch(`/size?w=${Math.round(x)}&h=${Math.round(y)}&dpr=${k}`)}
addEventListener('scroll',()=>report(2,scrollX,scrollY));
nested.addEventListener('scroll',()=>report(3,nested.scrollLeft,nested.scrollTop));
document.getElementById('mode').onclick=()=>{
    root.style.scrollbarWidth='none';
    nested.style.overflow='hidden';
    report(4,root.clientWidth,root.clientHeight);
};
document.getElementById('sheet').onmousedown=()=>report(5,0,0);
setTimeout(()=>report(1,root.clientWidth,root.clientHeight),450);
</script>"""


def exercise(hwnd, reports):
    scale = ctypes.windll.user32.GetDpiForWindow(hwnd) / 96
    w, h = gui.GetClientRect(hwnd)[2:]
    top = round(86 * scale)

    def wait(kind, accept=lambda x, y: True):
        deadline = time.monotonic() + 8
        recent = []
        while time.monotonic() < deadline:
            try:
                _, x, y, code = reports.get(timeout=.1)
            except Empty:
                continue
            recent.append((code, x, y))
            if code == 5:
                raise AssertionError("Scrollbar press reached underlying content")
            if code == kind and accept(x, y):
                return x, y
        raise AssertionError(f"Expected page report {kind}: {recent[-10:]}")

    def post(msg, x, y, buttons=0):
        gui.PostMessage(hwnd, msg, buttons, win32api.MAKELONG(round(x), round(y)))

    def drag(x, y, to_x, to_y):
        post(wc.WM_MOUSEMOVE, x, y)
        time.sleep(.08)
        post(wc.WM_LBUTTONDOWN, x, y, wc.MK_LBUTTON)
        for i in range(1, 7):
            post(wc.WM_MOUSEMOVE, x + (to_x - x) * i / 6, y + (to_y - y) * i / 6, wc.MK_LBUTTON)
            time.sleep(.045)
        post(wc.WM_LBUTTONUP, to_x, to_y)

    def click(x, y):
        post(wc.WM_MOUSEMOVE, x, y)
        post(wc.WM_LBUTTONDOWN, x, y, wc.MK_LBUTTON)
        post(wc.WM_LBUTTONUP, x, y)

    def capture():
        time.sleep(.2)
        return helpers["capture"](hwnd).astype(np.int16)

    cw, ch = wait(1)
    if abs(w / scale - cw - 15) > 2 or abs((h - top) / scale - ch - 15) > 2:
        raise AssertionError(f"Expected classic scrollbar gutters: {cw}x{ch}, client {w}x{h}")
    x = (w + cw * scale) / 2
    y = (h + top + ch * scale) / 2
    time.sleep(1)  # classic scrollbars must stay visible beyond overlay expiry
    image = capture()
    column = image[top + 30:h - 50, round(x)]
    if not all((np.abs(column - color) <= 2).all(axis=1).any() for color in (139, 252)):
        raise AssertionError(f"Missing track/thumb: {np.unique(column,axis=0)[:6]}")
    click(x, top + (ch - 9) * scale)
    wait(2, lambda x, y: y == 40)
    drag(x, top + 55 * scale, x, h - 55 * scale)
    wait(2, lambda x, y: y > 3200)
    moved = capture()
    if np.array_equal(image[top + 36:top + 85, round(x)], moved[top + 36:top + 85, round(x)]):
        raise AssertionError("Thumb did not move on a solid page")
    click(x, top + 120 * scale)
    wait(2, lambda x, y: 2000 < y < 3000)
    drag(80 * scale, y, w - 80 * scale, y)
    wait(2, lambda x, y: x > 1500)
    drag(313 * scale, top + 65 * scale, 313 * scale, top + 215 * scale)
    wait(3, lambda x, y: y > 700)
    click(430 * scale, top + 70 * scale)
    full_w, full_h = wait(4)
    if abs(full_w * scale - w) > 2 or abs(full_h * scale + top - h) > 2:
        raise AssertionError("CSS hiding failed to release the gutters")
    hidden = capture()
    if np.max(np.abs(hidden[top + 40:h - 50, round(x)] - [16, 128, 94])) > 2:
        raise AssertionError("Hidden scrollbar is still painted")
    print("PASS: classic gutters, both thumb drags, paging, nested scroll, solid page and CSS hiding")


OVERLAY = b"""<!doctype html><style>body{margin:0;height:3000px;background:#10805e}</style>
<script>
function emit(id) {fetch(`/size?w=${document.documentElement.clientWidth}&h=${Math.round(scrollY)}&dpr=${id}`)}
addEventListener('mousedown',()=>emit(3));
addEventListener('scroll',()=>emit(2));
setTimeout(()=>emit(1),450);
</script>"""


STATIC = b"""<!doctype html><style>
html{color-scheme:dark;scrollbar-width:thin}
body{margin:0;height:3000px;background:#10805e}
</style>"""


def static_dark(hwnd, _):
    """Measure a real held arrow and snap-back without any script in the page."""
    scale = ctypes.windll.user32.GetDpiForWindow(hwnd) / 96
    w, h = gui.GetClientRect(hwnd)[2:]
    top = round(86 * scale)
    x = w - round(5 * scale)

    def post(msg, px, py, buttons=0):
        gui.PostMessage(hwnd, msg, buttons, win32api.MAKELONG(px, py))

    def thumb():
        column = helpers["capture"](hwnd)[top+round(12*scale):h-round(12*scale), x].astype(np.int16)
        mask = np.logical_or((np.abs(column-159) <= 2).all(axis=1),
                             (np.abs(column-209) <= 2).all(axis=1))
        rows = np.flatnonzero(mask)
        if len(rows) < 15:
            return None
        return int(rows[0]) + top + round(12*scale)

    def until(check):
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            y = thumb()
            if y is not None and check(y):
                return y
            time.sleep(.04)
        raise AssertionError(f"Dark thin thumb did not reach expected position, y={y}")

    initial = until(lambda y: abs(y-top-12*scale) < 5)
    image = helpers["capture"](hwnd).astype(np.int16)
    row = image[h//2]
    track = np.flatnonzero((np.abs(row-44) <= 2).all(axis=1))
    assert abs(len(track) - 10*scale) <= 2, f"Unexpected thin width {len(track)}"
    bottom = h - round(6*scale)
    post(wc.WM_MOUSEMOVE, x, bottom)
    post(wc.WM_LBUTTONDOWN, x, bottom, wc.MK_LBUTTON)
    try:
        # A single 40 px line moves the thumb by less than 10 DIP.
        until(lambda y: y > initial + 25*scale)
    finally:
        post(wc.WM_LBUTTONUP, x, bottom)
    time.sleep(.25)
    origin = thumb()
    assert origin is not None
    grab = origin + round(30*scale)
    post(wc.WM_LBUTTONDOWN, x, grab, wc.MK_LBUTTON)
    try:
        post(wc.WM_MOUSEMOVE, x, grab + 160, wc.MK_LBUTTON)
        until(lambda y: y > origin + 100)
        post(wc.WM_MOUSEMOVE, x-round(160*scale), grab + 160, wc.MK_LBUTTON)
        until(lambda y: abs(y-origin) <= 2)
    finally:
        post(wc.WM_LBUTTONUP, x-round(160*scale), grab + 160)
    print("PASS: dark thin track and thumb, held arrow repeat, sideways snap-back")


def overlay(hwnd, reports):
    scale = ctypes.windll.user32.GetDpiForWindow(hwnd) / 96
    w, h = gui.GetClientRect(hwnd)[2:]
    top = round(86 * scale)
    _, cw, _, kind = reports.get(timeout=12)
    assert kind == 1 and abs(w - cw * scale) <= 2, "Overlay reserved a gutter"
    x, y = w - round(5 * scale), top + round(65 * scale)

    def move(px):
        gui.PostMessage(hwnd, wc.WM_MOUSEMOVE, 0, win32api.MAKELONG(px, y))

    def visible():
        column = helpers["capture"](hwnd)[top + 30:h - 50, x].astype(np.int16)
        return (np.abs(column - [16, 128, 94]).max(axis=1) > 8).sum() > 20

    move(w // 2)
    time.sleep(1.1)
    assert not visible(), "Overlay still visible while idle"
    move(x)
    time.sleep(.1)
    assert not visible(), "Invisible track activated on proximity alone"
    for msg, btn in ((wc.WM_LBUTTONDOWN, wc.MK_LBUTTON), (wc.WM_LBUTTONUP, 0)):
        gui.PostMessage(hwnd, msg, btn, win32api.MAKELONG(x, y))
    assert reports.get(timeout=5)[3] == 3, "Invisible scrollbar intercepted click"
    move(w // 2)
    point = win32api.MAKELONG(*gui.ClientToScreen(hwnd, (w // 2, y)))
    gui.PostMessage(hwnd, wc.WM_MOUSEWHEEL, (-120 & 0xffff) << 16, point)
    _, _, sy, kind = reports.get(timeout=5)
    assert kind == 2 and sy > 0, "Wheel did not scroll"
    time.sleep(.12)
    assert visible(), "Wheel failed to reveal the minimal thumb"
    assert np.max(np.abs(helpers["capture"](hwnd)[h//2, x].astype(np.int16)
                         - [16, 128, 94])) <= 2, "Minimal overlay showed a track"
    # Windows sends a real WM_MOUSELEAVE immediately after a synthetic move
    # when another window covers the fixture. Use thumb capture to hold the
    # expanded state without moving the user's cursor. Hover is unit-tested.
    point = win32api.MAKELONG(x, y)
    gui.PostMessage(hwnd, wc.WM_LBUTTONDOWN, wc.MK_LBUTTON, point)
    try:
        time.sleep(1)
        assert visible(), "Overlay faded during thumb capture"
        assert np.max(np.abs(helpers["capture"](hwnd)[h//2, x].astype(np.int16)
                             - 252)) <= 2, "Capture failed to expand the track"
    finally:
        gui.PostMessage(hwnd, wc.WM_LBUTTONUP, 0, point)
    move(w // 2)
    time.sleep(1.1)
    assert not visible(), "Overlay failed to fade after leaving"
    assert reports.empty(), "Stationary thumb click generated a page event"
    print("PASS: overlay sizing, idle fade, click-through, wheel reveal, capture and leave")


if __name__ == "__main__":
    binary = Path(sys.argv[1] if len(sys.argv) > 1 else "out/Blood Desktop/blood-desktop.exe")
    with patch.dict(os.environ, BLOOD_DESKTOP_SCROLLBARS="classic"):
        helpers["run"](binary.resolve(), PAGE, exercise)
        helpers["run"](binary.resolve(), STATIC, static_dark)
    with patch.dict(os.environ, BLOOD_DESKTOP_SCROLLBARS="overlay"):
        helpers["run"](binary.resolve(), OVERLAY, overlay)
