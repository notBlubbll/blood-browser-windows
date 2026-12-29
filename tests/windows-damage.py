"""Verify that the packaged engine actually paints strips and the UI uploads them."""
import csv
import ctypes
import os
from pathlib import Path
import runpy
import sys
import tempfile
import time
from unittest.mock import patch

import win32api
import win32con as wc
import win32gui as gui


compositor = runpy.run_path(str(Path(__file__).with_name("windows-compositor.py")))
run = compositor["run"]
PAGE = b"""<!doctype html><style>
body { margin:0; font:16px/28px Arial }
div:nth-child(odd) { background:#abc }
</style>""" + b"".join(f"<div>Scroll row {n}</div>".encode() for n in range(160)) + b"""
<script>
setTimeout(() => {
    document.querySelectorAll('div')[5].style.background = '#e63574';
    fetch('/size?w='+innerWidth+'&h='+innerHeight+'&dpr='+devicePixelRatio);
}, 700);
</script>"""


def check(exe, pinned, full=False):
    shots = {}
    with tempfile.TemporaryDirectory() as tmp:
        trace = Path(tmp) / "rows.csv"

        def records():
            if not trace.exists():
                return []
            with trace.open() as f:
                return [tuple(map(int, row)) for row in csv.reader(f) if len(row) == 6 and all(row)]

        def wait_for(predicate):
            deadline = time.monotonic() + 8
            while time.monotonic() < deadline:
                rows = records()
                if predicate(rows):
                    return rows
                time.sleep(.025)
            raise RuntimeError(f"Missing frame update: {records()}")

        def exercise(hwnd, reports):
            reports.get(timeout=15)
            # Width, height, changed rows, scroll offset, uploaded rows, quads.
            if full:
                time.sleep(.4)
                rows = records()
            else:
                rows = wait_for(lambda data: any(
                    0 < changed == upload < h // 3 and not shift and quads > 1
                    for _, h, changed, shift, upload, quads in data))
            point = (150, 210)
            gui.PostMessage(hwnd, wc.WM_MOUSEMOVE, 0, win32api.MAKELONG(*point))
            screen = win32api.MAKELONG(*gui.ClientToScreen(hwnd, point))
            start = len(rows)
            top = round(86 * ctypes.windll.user32.GetDpiForWindow(hwnd) / 96)
            for step, delta in enumerate([-120] * 8 + [120] * 6, 1):
                count = len(rows)
                gui.PostMessage(hwnd, wc.WM_MOUSEWHEEL, (delta & 0xffff) << 16, screen)
                rows = wait_for(lambda data: len(data) > count)
                if not pinned and step in (1, 8, 14):
                    # The trace precedes GPU submission. Let DWM present the
                    # frame before the engine's next 250 ms full recheck.
                    time.sleep(.09)
                    shots[step] = compositor["capture"](hwnd)[top:]
            moves = rows[start:]
            strips = [r for r in moves if r[3] and r[2] == abs(r[3]) == r[4] and r[5] > 1]
            fraction = sum(r[4] for r in moves) / sum(r[1] for r in moves)
            print(f"fixed header={pinned}, full={full}: {len(strips)}/{len(moves)} strip paints, "
                  f"{fraction:.1%} of full upload volume")
            if full:
                if fraction != 1 or any(r[3] for r in moves):
                    raise RuntimeError("Reference did not use full frames")
            elif pinned:
                if any(r[3] for r in moves):
                    raise RuntimeError("Fixed content was incorrectly scrolled")
            elif {r[3] > 0 for r in strips} != {True, False} or fraction >= .5:
                raise RuntimeError(f"Expected bidirectional strip reuse: {moves}")

        header = b'<header style="position:fixed;top:0;background:red">Fixed</header>'
        with patch.dict(os.environ, BLOOD_DESKTOP_TRACE_FRAMES=str(trace)):
            os.environ.pop("BLOOD_DESKTOP_FULL_FRAMES", None)
            if full:
                os.environ["BLOOD_DESKTOP_FULL_FRAMES"] = "1"
            run(exe, PAGE + (header if pinned else b""), exercise)
    return shots


if __name__ == "__main__":
    binary = Path(sys.argv[1] if len(sys.argv) > 1 else "out/Blood Desktop/blood-desktop.exe")
    partial = check(binary.resolve(), False)
    reference = check(binary.resolve(), False, True)
    for step in partial:
        compositor["compare_allowance"](partial[step], reference[step], f"wheel {step}")
    check(binary.resolve(), True)
    print("PASS: localized edits, vertical scroll reuse, fixed-position fallback")
