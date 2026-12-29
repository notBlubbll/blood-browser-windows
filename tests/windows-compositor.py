"""Compare composed page pixels with default compositing and BLOOD_DESKTOP_FULL_FRAMES=1."""
import ctypes, os, runpy, sys, time
from pathlib import Path
from queue import Empty
import numpy as np
import win32api, win32con as wc, win32gui as gui, win32ui

run = runpy.run_path(str(Path(__file__).with_name("windows-resize.py")))["run"]
MARKER = np.array([7, 211, 173], dtype=np.int16)
TOL = 2
STATES = ("initial", "scrolled", "changed", "reverse")

def make_page():
    rows = []
    for i in range(100):
        r, g, b = (37 + i * 53) % 200 + 20, (71 + i * 97) % 200 + 20, (113 + i * 37) % 200 + 20
        fg = "#000" if 299 * r + 587 * g + 114 * b > 140000 else "#fff"
        rows.append(f'<div class="row" style="background:rgb({r},{g},{b});color:{fg}">Row {i:03d} / colorful compositor fixture text sample {i:03d}</div>')
    return ("""<!doctype html><title>Compositor</title><style>
html,body{margin:0;background:#101418;overflow-x:hidden}
#fixed{position:fixed;top:0;left:0;width:100%;height:36px;background:#07d3ad;color:#111;font:700 20px/36px Consolas,monospace;text-align:center;z-index:10;user-select:none}
#rows{padding-top:36px}
.row{height:28px;font:16px/28px Consolas,monospace;padding-left:12px;white-space:nowrap;user-select:none}
#toggle{position:fixed;right:20px;bottom:20px;width:140px;height:64px;background:#e63946;z-index:11;cursor:pointer}
</style><div id="fixed">Fixed Header</div><div id="rows">""" + "".join(rows) + """</div>
<div id="toggle"></div><script>
const send = (w, h, d) => fetch(`/size?w=${w}&h=${h}&dpr=${d}`);
requestAnimationFrame(() => setTimeout(() => send(innerWidth, innerHeight, devicePixelRatio), 350));
let hovered = false, timer, changed = 0;
addEventListener('mousemove', () => { if (!hovered) { hovered = true; send(0, 1, 3); } });
const report = () => { clearTimeout(timer); timer = setTimeout(() => send(0, Math.round(scrollY), 1), 120); };
addEventListener('scroll', report); addEventListener('wheel', report);
const toggle = document.getElementById('toggle');
toggle.addEventListener('click', () => { changed = changed ? 0 : 1;
  toggle.style.background = changed ? '#2a9d8f' : '#e63946'; send(0, changed + 1, 2); });
</script>""").encode()

PAGE = make_page()

def capture(hwnd):
    w, h = gui.GetClientRect(hwnd)[2:]
    handle = gui.GetDC(hwnd)
    src = win32ui.CreateDCFromHandle(handle)
    dst, bmp = src.CreateCompatibleDC(), win32ui.CreateBitmap()
    bmp.CreateCompatibleBitmap(src, w, h)
    previous = dst.SelectObject(bmp)
    try:
        if not ctypes.windll.user32.PrintWindow(hwnd, dst.GetSafeHdc(), 3):
            raise RuntimeError("PrintWindow failed")
        if gui.GetClientRect(hwnd)[2:] != (w, h):
            raise RuntimeError("Client resized during capture")
        return np.frombuffer(bmp.GetBitmapBits(True), dtype=np.uint8).reshape(h, w, 4)[:, :, 2::-1].copy()
    finally:
        dst.SelectObject(previous); gui.DeleteObject(bmp.GetHandle())
        dst.DeleteDC(); gui.ReleaseDC(hwnd, handle)
def find_top(image):
    rows = np.flatnonzero((np.abs(image.astype(np.int16) - MARKER) <= TOL).all(axis=2).mean(axis=1) > .5)
    if not rows.size: raise RuntimeError("Fixed page header marker not found")
    return int(rows[0])
def changed_pixels(a, b):
    return int((np.abs(a.astype(np.int16) - b.astype(np.int16)).max(axis=2) > 8).sum())
def settle(hwnd, top, width, height, label, previous=None, timeout=20):
    stable, prev_crop, deadline = 0, None, time.monotonic() + timeout
    while time.monotonic() < deadline:
        image = capture(hwnd)
        if abs(find_top(image) - top) > 1:
            raise RuntimeError(f"{label}: fixed header moved from {top}")
        crop = image[top:top + height, :width].copy()
        if crop.shape[:2] != (height, width):
            raise RuntimeError(f"{label}: crop {crop.shape[:2]} != {(height, width)}")
        fresh = previous is None or changed_pixels(crop, previous) >= 1000
        if fresh and prev_crop is not None and np.array_equal(crop, prev_crop):
            stable += 1
            if stable >= 2: return crop
        else:
            stable = 0
        prev_crop = crop
        time.sleep(.08)
    raise RuntimeError(f"{label}: capture did not settle")
def collect(hwnd, events):
    def drain():
        while True:
            try: events.get_nowait()
            except Empty: return

    def wait(predicate, what, timeout=20):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            try: item = events.get(timeout=.1)
            except Empty: continue
            if predicate(item): return item
        raise RuntimeError(f"Timed out waiting for {what}")

    def post_move(x, y):
        gui.PostMessage(hwnd, wc.WM_MOUSEMOVE, 0, win32api.MAKELONG(round(x), round(y)))

    def wheel(x, y, notches, predicate, what):
        lparam = win32api.MAKELONG(*gui.ClientToScreen(hwnd, (round(x), round(y))))
        delta = -120 if notches < 0 else 120
        for _ in range(3):
            drain()
            post_move(x, y)
            time.sleep(.05)
            for _ in range(abs(notches)):
                gui.PostMessage(hwnd, wc.WM_MOUSEWHEEL, (delta & 0xFFFF) << 16, lparam)
                time.sleep(.03)
            try: return wait(predicate, what, timeout=4)
            except RuntimeError: pass
        raise RuntimeError(f"Timed out waiting for {what}")

    _, inner_w, inner_h, dpr = wait(lambda e: e[1] > 0 and e[3] > 0, "page ready")
    inner_w, inner_h, dpr = int(inner_w), int(inner_h), float(dpr)
    client_w, client_h = gui.GetClientRect(hwnd)[2:]
    drain()
    deadline = time.monotonic() + 15
    while True:
        post_move(client_w // 2, client_h // 2)
        try: event = events.get(timeout=.2)
        except Empty: event = None
        if event and event[3] == 3: break
        if time.monotonic() > deadline: raise RuntimeError("Timed out waiting for page hover")
    time.sleep(.5)
    top = find_top(capture(hwnd))
    width, height = min(client_w, round(inner_w * dpr)), min(client_h - top, round(inner_h * dpr))
    scale = ctypes.windll.user32.GetDpiForWindow(hwnd) / 96
    print(f"  viewport {inner_w}x{inner_h} CSS, dpr {dpr:.4f}, page {width}x{height} at y={top}, scale {scale:.4f}")
    x, y = client_w // 2, top + height // 2
    shots = {"initial": settle(hwnd, top, width, height, "initial")}
    wheel(x, y, -6, lambda e: e[3] == 1 and e[2] > 50, "wheel down scroll")
    time.sleep(.5)
    shots["scrolled"] = settle(hwnd, top, width, height, "scrolled", shots["initial"])
    drain()
    click_x, click_y = round((inner_w - 90) * dpr), top + round((inner_h - 52) * dpr)
    post_move(click_x, click_y)
    time.sleep(.03)
    point = win32api.MAKELONG(click_x, click_y)
    gui.PostMessage(hwnd, wc.WM_LBUTTONDOWN, wc.MK_LBUTTON, point)
    gui.PostMessage(hwnd, wc.WM_LBUTTONUP, 0, point)
    wait(lambda e: e[3] == 2 and e[2] == 2, "click color change")
    time.sleep(.5)
    shots["changed"] = settle(hwnd, top, width, height, "changed", shots["scrolled"])
    wheel(x, y, 10, lambda e: e[3] == 1 and e[2] == 0, "wheel up to top")
    time.sleep(.5)
    shots["reverse"] = settle(hwnd, top, width, height, "reverse", shots["changed"])
    return shots

def compare_allowance(a, b, label):
    if a.shape != b.shape:
        raise RuntimeError(f"{label}: page shapes differ {a.shape} vs {b.shape}")
    h, w = a.shape[:2]
    exact = np.abs(a.astype(np.int16) - b.astype(np.int16))
    best = int(exact.max())
    for dy in (0, -1, 1):
        for dx in (0, -1, 1):
            ay0, ay1, ax0, ax1 = max(0, dy), min(h, h + dy), max(0, dx), min(w, w + dx)
            if ay1 <= ay0 or ax1 <= ax0: continue
            diff = np.abs(a[ay0:ay1, ax0:ax1].astype(np.int16) - b[ay0 - dy:ay1 - dy, ax0 - dx:ax1 - dx].astype(np.int16))
            peak = int(diff.max())
            if peak <= TOL:
                print(f"  {label}: match (shift {dy},{dx}, max channel diff {peak})")
                return
            best = min(best, peak)
    bad = int((exact.max(axis=2) > TOL).sum())
    raise RuntimeError(f"{label}: differs (max channel diff {best}, {bad} pixels over {TOL})")

def run_mode(exe, full_frames):
    key, old, result = "BLOOD_DESKTOP_FULL_FRAMES", os.environ.get("BLOOD_DESKTOP_FULL_FRAMES"), {}
    if full_frames: os.environ[key] = "1"
    else: os.environ.pop(key, None)
    try:
        print(f"Run: {key}={'1' if full_frames else 'unset'}")
        run(exe, PAGE, lambda hwnd, events: result.update(collect(hwnd, events)))
    finally:
        if old is None: os.environ.pop(key, None)
        else: os.environ[key] = old
    return result

def main(exe):
    default, full = run_mode(exe, False), run_mode(exe, True)
    print("State changes within each run:")
    for name, shots in (("default", default), ("full", full)):
        for i, first in enumerate(STATES):
            for j, second in enumerate(STATES[i + 1:], i + 1):
                count = changed_pixels(shots[first], shots[second])
                if count < 1000:
                    raise RuntimeError(f"{name}: {first} and {second} differ in only {count} pixels")
                if j == i + 1:
                    print(f"  {name}: {first} -> {second}: {count} changed pixels")
    print("Cross-run page comparison:")
    for state in STATES:
        compare_allowance(default[state], full[state], state)
    print("PASS: default and BLOOD_DESKTOP_FULL_FRAMES=1 page pixels match across "
          "initial, scrolled, clicked and reverse-scrolled states")

if __name__ == "__main__":
    ctypes.windll.user32.SetProcessDPIAware()
    main(Path(sys.argv[1] if len(sys.argv) > 1 else "out/Blood Desktop/blood-desktop.exe").resolve())