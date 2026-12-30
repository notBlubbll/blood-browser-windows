"""Live visible regression and lightweight benchmark for Blood Desktop's Direct3D 12
composited scrolling.

Requires pywin32, NumPy and an interactive desktop.

    python tests/windows-scroll-visible.py [path/to/blood-desktop.exe]

The test launches a fresh Blood Desktop with an isolated profile and a
loopback fixture.  It posts WM_MOUSEMOVE and WM_MOUSEWHEEL only to the
launched BloodUiWindowClass HWND.  Every visual assertion reads the actual
desktop pixels of this test window's own client rectangle with BitBlt from the
screen DC after verifying the window belongs to the launched process, is
visible, uncloaked, foreground and unobstructed at sampled points; no
PrintWindow, no global input and no unrelated screen pixels are read.

The fixture has a known layout: a fixed top header, a viewport-sticky header
directly below it, 240 unique solid-colour rows and a fixed bottom wheel
blocker.  html/body keep overflow visible on purpose: overflow-x:hidden makes
overflow-y compute to auto, turning body into a separate sticky scrollport that
does not scroll with the viewport.  Every
settled capture is compared pixel for pixel (interior rows, excluding band
boundaries) against the layout expected for the page's scrollY.  The test
covers single notches, up/down reversal, rapid bursts in both directions and a
rapid direction reversal, fixed/sticky header stability, no blank or stale
bands after the burst ends, cancelable wheel events, and first-visible-movement
and settlement latency.

Each measured scroll action also records lightweight benchmark deltas: CPU time
from GetProcessTimes for the shell process and its page/engine descendants, GPU
Engine PDH counters when available, and BLOOD_DESKTOP_TRACE_FRAMES upload
counters explicitly labelled as a proxy.
"""

import argparse
import colorsys
import ctypes
from ctypes import wintypes
import http.server
import json
import os
from pathlib import Path
from queue import Empty, Queue
import re
import statistics
import subprocess
import tempfile
import threading
import time
from urllib.parse import parse_qs, urlsplit

import numpy as np
import win32api
import win32con as wc
import win32gui as gui
import win32process
import win32ui


WINDOW_CLASS = "BloodUiWindowClass"
FIXED_H = 36
STICKY_H = 32
BLOCK_H = 44
ROW_H = 24
ROWS = 240

FIXED_COLOR = (7, 211, 173)
STICKY_COLOR = (244, 162, 97)
BLOCK_COLOR = (106, 76, 147)
PAGE_BG = (16, 20, 24)

# GPU/compositor output should reproduce solid sRGB fills exactly.  Allow a
# couple of levels for raster/format differences but keep it far below the
# distance between adjacent fixture rows.
TOL = 4
WHEEL_DELTA = 120
WHEEL_CSS_PER_NOTCH = 24.0
MIN_CHANGED = 500

# Screen-pixel observation includes one BitBlt round trip and the polling
# interval, so latencies are conservative upper bounds and these are
# deliberately generous ceilings for catching real stalls, not a perf budget.
FIRST_MOVE_LIMIT_MS = 2000.0
SETTLE_LIMIT_MS = 5000.0

DWMWA_CLOAKED = 14
PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
TH32CS_SNAPPROCESS = 0x2


def row_colors(count):
    colors = []
    for i in range(count):
        hue = (i * 0.618033988749895) % 1.0
        colors.append(tuple(round(c * 255) for c in colorsys.hsv_to_rgb(hue, 0.62, 0.82)))
    return colors


ROW_COLORS = row_colors(ROWS)


def make_page():
    rows = "".join(
        f'<div class="row" style="background:rgb({r},{g},{b})"></div>'
        for r, g, b in ROW_COLORS)
    css = f"""
html,body{{margin:0;background:rgb({PAGE_BG[0]},{PAGE_BG[1]},{PAGE_BG[2]})}}
#fixed{{position:fixed;top:0;left:0;right:0;height:{FIXED_H}px;background:rgb({FIXED_COLOR[0]},{FIXED_COLOR[1]},{FIXED_COLOR[2]});z-index:10}}
#sticky{{position:sticky;top:{FIXED_H}px;height:{STICKY_H}px;margin-top:{FIXED_H}px;background:rgb({STICKY_COLOR[0]},{STICKY_COLOR[1]},{STICKY_COLOR[2]});z-index:9}}
.row{{height:{ROW_H}px}}
#blocker{{position:fixed;left:0;right:0;bottom:0;height:{BLOCK_H}px;background:rgb({BLOCK_COLOR[0]},{BLOCK_COLOR[1]},{BLOCK_COLOR[2]});z-index:20}}
"""
    script = """
const root = document.documentElement;
function send(q) { fetch('/event?' + q).catch(() => {}); }
function ready() {
  send('kind=ready&w=' + root.clientWidth + '&h=' + root.clientHeight +
       '&dpr=' + devicePixelRatio +
       '&max=' + Math.max(0, root.scrollHeight - root.clientHeight) +
       '&y=' + scrollY);
}
requestAnimationFrame(() => setTimeout(ready, 350));
addEventListener('scroll', () => send('kind=scroll&y=' + scrollY));
addEventListener('wheel', e => {
  const id = (e.target && e.target.id) || 'page';
  send('kind=wheel&delta=' + e.deltaY + '&target=' + id +
       '&prevented=' + (e.defaultPrevented ? 1 : 0));
}, {passive: false});
let hoverX = -1, hoverY = -1;
addEventListener('mousemove', e => {
  const x = Math.round(e.clientX), y = Math.round(e.clientY);
  if (x !== hoverX || y !== hoverY) {
    hoverX = x; hoverY = y;
    send('kind=hover&x=' + x + '&y=' + y);
  }
});
document.getElementById('blocker').addEventListener('wheel', e => {
  e.preventDefault();
}, {passive: false});
"""
    return (
        "<!doctype html><title>Visible scroll</title><style>" + css +
        f"</style><div id=\"fixed\"></div><div id=\"sticky\"></div>"
        f"<div id=\"rows\">{rows}</div><div id=\"blocker\"></div>"
        "<script>" + script + "</script>"
    ).encode("utf-8")


class Fixture(http.server.BaseHTTPRequestHandler):
    def handle(self):
        try:
            super().handle()
        except ConnectionResetError:
            pass  # The test browser exits with outstanding requests.

    def do_GET(self):
        route = urlsplit(self.path)
        if route.path == "/test":
            page = self.server.page
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.send_header("Content-Length", str(len(page)))
            self.end_headers()
            self.wfile.write(page)
            return
        if route.path == "/event":
            query = parse_qs(route.query)
            kind = query.get("kind", [""])[0]
            data = {k: v[0] for k, v in query.items() if k != "kind"}
            self.server.events.put((time.perf_counter(), kind, data))
        self.send_response(204)
        self.end_headers()

    def log_message(self, *_):
        pass


class Events:
    def __init__(self, queue):
        self.queue = queue
        self.all = []

    def drain(self):
        while True:
            try:
                self.all.append(self.queue.get_nowait())
            except Empty:
                return

    def next(self, timeout=0.05):
        try:
            event = self.queue.get(timeout=timeout)
        except Empty:
            return None
        self.all.append(event)
        return event

    def wait(self, predicate, timeout, what):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            event = self.next(timeout=min(0.05, max(0.0, deadline - time.monotonic())))
            if event is not None and predicate(event):
                return event
        raise RuntimeError(f"Timed out waiting for {what}; last events: {self.all[-12:]}")


class PROCESSENTRY32W(ctypes.Structure):
    _fields_ = [
        ("dwSize", wintypes.DWORD),
        ("cntUsage", wintypes.DWORD),
        ("th32ProcessID", wintypes.DWORD),
        ("th32DefaultHeapID", ctypes.c_size_t),
        ("th32ModuleID", wintypes.DWORD),
        ("cntThreads", wintypes.DWORD),
        ("th32ParentProcessID", wintypes.DWORD),
        ("pcPriClassBase", wintypes.LONG),
        ("dwFlags", wintypes.DWORD),
        ("szExeFile", wintypes.WCHAR * 260),
    ]


KERNEL32 = ctypes.WinDLL("kernel32", use_last_error=True)
KERNEL32.CreateToolhelp32Snapshot.argtypes = [wintypes.DWORD, wintypes.DWORD]
KERNEL32.CreateToolhelp32Snapshot.restype = wintypes.HANDLE
KERNEL32.Process32FirstW.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESSENTRY32W)]
KERNEL32.Process32FirstW.restype = wintypes.BOOL
KERNEL32.Process32NextW.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESSENTRY32W)]
KERNEL32.Process32NextW.restype = wintypes.BOOL
KERNEL32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
KERNEL32.OpenProcess.restype = wintypes.HANDLE
KERNEL32.GetProcessTimes.argtypes = [
    wintypes.HANDLE, ctypes.POINTER(wintypes.FILETIME),
    ctypes.POINTER(wintypes.FILETIME), ctypes.POINTER(wintypes.FILETIME),
    ctypes.POINTER(wintypes.FILETIME)]
KERNEL32.GetProcessTimes.restype = wintypes.BOOL
KERNEL32.CloseHandle.argtypes = [wintypes.HANDLE]
KERNEL32.CloseHandle.restype = wintypes.BOOL

DWMAPI = ctypes.WinDLL("dwmapi")
DWMAPI.DwmGetWindowAttribute.argtypes = [
    wintypes.HWND, wintypes.DWORD, ctypes.c_void_p, wintypes.DWORD]
DWMAPI.DwmGetWindowAttribute.restype = ctypes.c_long


def _root_window(hwnd):
    return gui.GetAncestor(hwnd, wc.GA_ROOT) or hwnd


def _is_cloaked(hwnd):
    cloaked = wintypes.DWORD(0)
    result = DWMAPI.DwmGetWindowAttribute(
        wintypes.HWND(hwnd), DWMWA_CLOAKED, ctypes.byref(cloaked),
        ctypes.sizeof(cloaked))
    return result == 0 and cloaked.value != 0


def _sample_points(left, top, width, height):
    mx = max(4, min(16, width // 6))
    my = max(4, min(16, height // 6))
    xs = (left + mx, left + width // 2, left + width - mx - 1)
    ys = (top + my, top + height // 2, top + height - my - 1)
    return [(x, y) for y in ys for x in xs]


def require_visible_owned(hwnd, pid):
    if not gui.IsWindow(hwnd):
        raise RuntimeError(f"Test window {hwnd} no longer exists")
    owner = win32process.GetWindowThreadProcessId(hwnd)[1]
    if owner != pid:
        raise RuntimeError(f"Test window {hwnd} belongs to pid {owner}, expected {pid}")
    if gui.GetClassName(hwnd) != WINDOW_CLASS:
        raise RuntimeError(f"Test window {hwnd} is not {WINDOW_CLASS}")
    if not gui.IsWindowVisible(hwnd) or gui.IsIconic(hwnd):
        raise RuntimeError(f"Test window {hwnd} is not visible")
    if _is_cloaked(hwnd):
        raise RuntimeError(f"Test window {hwnd} is DWM-cloaked")
    foreground = gui.GetForegroundWindow()
    if foreground != hwnd:
        raise RuntimeError(
            f"Test window {hwnd} is not foreground (foreground is {foreground})")
    width, height = gui.GetClientRect(hwnd)[2:]
    if width <= 0 or height <= 0:
        raise RuntimeError(f"Test window has empty client rect {width}x{height}")
    left, top = gui.ClientToScreen(hwnd, (0, 0))
    vx = win32api.GetSystemMetrics(wc.SM_XVIRTUALSCREEN)
    vy = win32api.GetSystemMetrics(wc.SM_YVIRTUALSCREEN)
    vw = win32api.GetSystemMetrics(wc.SM_CXVIRTUALSCREEN)
    vh = win32api.GetSystemMetrics(wc.SM_CYVIRTUALSCREEN)
    if left < vx or top < vy or left + width > vx + vw or top + height > vy + vh:
        raise RuntimeError(
            f"Test window client {left},{top} {width}x{height} is outside the "
            f"virtual screen {vx},{vy} {vw}x{vh}")
    for point in _sample_points(left, top, width, height):
        hit = gui.WindowFromPoint(point)
        if not hit or _root_window(hit) != hwnd:
            raise RuntimeError(
                f"Test window {hwnd} is occluded at {point} by {hit} "
                f"({gui.GetClassName(hit) if hit else 'none'})")
    return left, top, width, height


def _set_foreground(hwnd):
    """Ask Windows to focus one of our own windows without synthetic input."""
    user32 = ctypes.windll.user32
    current = win32api.GetCurrentThreadId()
    foreground = gui.GetForegroundWindow()
    target = win32process.GetWindowThreadProcessId(foreground)[0] if foreground else 0
    attached = bool(user32.AttachThreadInput(current, target, True)) if target and target != current else False
    try:
        try:
            gui.BringWindowToTop(hwnd)
        except Exception:
            pass
        try:
            gui.SetForegroundWindow(hwnd)
        except Exception:
            pass
    finally:
        if attached:
            user32.AttachThreadInput(current, target, False)


def ensure_foreground(hwnd, timeout=5.0):
    deadline = time.perf_counter() + timeout
    while True:
        if gui.GetForegroundWindow() == hwnd:
            return
        if time.perf_counter() >= deadline:
            raise RuntimeError(
                f"Test window {hwnd} did not become foreground "
                f"(foreground is {gui.GetForegroundWindow()})")
        _set_foreground(hwnd)
        time.sleep(0.05)


def restore_foreground(hwnd):
    if hwnd and gui.IsWindow(hwnd) and gui.GetForegroundWindow() != hwnd:
        _set_foreground(hwnd)


def capture(hwnd, pid):
    left, top, width, height = require_visible_owned(hwnd, pid)
    screen = gui.GetDC(0)
    if not screen:
        raise RuntimeError("GetDC(screen) failed")
    try:
        source = win32ui.CreateDCFromHandle(screen)
        memory = source.CreateCompatibleDC()
        bitmap = win32ui.CreateBitmap()
        bitmap.CreateCompatibleBitmap(source, width, height)
        previous = memory.SelectObject(bitmap)
        try:
            memory.BitBlt((0, 0), (width, height), source, (left, top), wc.SRCCOPY)
            bits = bitmap.GetBitmapBits(True)
            image = np.frombuffer(bits, dtype=np.uint8).reshape(
                height, width, 4)[:, :, 2::-1].copy()
        finally:
            memory.SelectObject(previous)
            gui.DeleteObject(bitmap.GetHandle())
            memory.DeleteDC()
    finally:
        gui.ReleaseDC(0, screen)
    after = require_visible_owned(hwnd, pid)
    if after != (left, top, width, height):
        raise RuntimeError(
            f"Test window changed during capture: {after} != {(left, top, width, height)}")
    return image


def _ticks(ft):
    return ((ft.dwHighDateTime & 0xFFFFFFFF) << 32) | (ft.dwLowDateTime & 0xFFFFFFFF)


def _process_table():
    snapshot = KERNEL32.CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
    if not snapshot or snapshot == wintypes.HANDLE(-1).value:
        raise OSError(ctypes.get_last_error(), "CreateToolhelp32Snapshot failed")
    table = {}
    entry = PROCESSENTRY32W()
    entry.dwSize = ctypes.sizeof(entry)
    try:
        ok = KERNEL32.Process32FirstW(snapshot, ctypes.byref(entry))
        while ok:
            table[entry.th32ProcessID] = (entry.th32ParentProcessID, entry.szExeFile)
            ok = KERNEL32.Process32NextW(snapshot, ctypes.byref(entry))
    finally:
        KERNEL32.CloseHandle(snapshot)
    return table


def process_family(main_pid):
    table = _process_table()
    members = {main_pid}
    changed = True
    while changed:
        changed = False
        for pid, (parent, _) in table.items():
            if parent in members and pid not in members:
                members.add(pid)
                changed = True
    return {pid: table[pid][1] for pid in members if pid in table}


def _process_cpu(pid):
    handle = KERNEL32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
    if not handle:
        return None
    try:
        creation, exit_time, kernel, user = (wintypes.FILETIME() for _ in range(4))
        if not KERNEL32.GetProcessTimes(
                handle, ctypes.byref(creation), ctypes.byref(exit_time),
                ctypes.byref(kernel), ctypes.byref(user)):
            return None
        return (_ticks(kernel) + _ticks(user)) / 1e7, _ticks(creation)
    finally:
        KERNEL32.CloseHandle(handle)


class CpuSampler:
    def __init__(self, main_pid):
        self.main_pid = main_pid

    def sample(self):
        result = {}
        for pid, name in process_family(self.main_pid).items():
            times = _process_cpu(pid)
            if times is not None:
                result[pid] = (name, times[0], times[1])
        return result

    def delta(self, before, after):
        shell = pages = 0.0
        shell_count = page_count = 0
        for pid, (name, cpu, created) in after.items():
            old = before.get(pid)
            if old is not None:
                if old[2] != created:
                    continue
                elapsed = max(0.0, cpu - old[1])
            else:
                elapsed = max(0.0, cpu)
            if pid == self.main_pid:
                shell += elapsed
                shell_count += 1
            else:
                pages += elapsed
                page_count += 1
        return {"shell_ms": round(shell * 1000, 3),
                "pages_ms": round(pages * 1000, 3),
                "shell_procs": shell_count, "page_procs": page_count}


class GpuSampler:
    """Low-overhead per-process GPU Engine counters via PDH, when available."""

    OBJECT = "GPU Engine"
    COUNTERS = ("Running Time", "Utilization Percentage")

    def __init__(self, main_pid):
        self.main_pid = main_pid
        self.pdh = None
        self.query = None
        self.counters = []
        self.before = {}
        self.error = None

    def start(self):
        self.close()
        try:
            import win32pdh
        except Exception as error:
            self.error = f"win32pdh unavailable: {error}"
            return
        try:
            pids = set(process_family(self.main_pid))
            _, instances = win32pdh.EnumObjectItems(
                None, None, self.OBJECT, win32pdh.PERF_DETAIL_WIZARD)
            selected = []
            for instance in instances:
                match = re.match(r"pid_(\d+)_", instance)
                if match and int(match.group(1)) in pids:
                    selected.append((int(match.group(1)), instance))
            if not selected:
                self.error = "no GPU Engine instances for the test processes"
                return
            self.pdh = win32pdh
            self.query = win32pdh.OpenQuery()
            for pid, instance in selected:
                for counter in self.COUNTERS:
                    path = win32pdh.MakeCounterPath(
                        (None, self.OBJECT, instance, None, 0, counter))
                    try:
                        handle = win32pdh.AddCounter(self.query, path)
                    except Exception:
                        continue
                    self.counters.append((pid, counter, handle))
            if not self.counters:
                self.close()
                self.error = "no GPU Engine counters were added"
                return
            win32pdh.CollectQueryData(self.query)
            self.before = self._read()
            self.error = None
        except Exception as error:
            self.close()
            self.error = f"PDH GPU counters failed: {error}"

    def _read(self):
        values = {}
        for pid, counter, handle in self.counters:
            try:
                status, value = self.pdh.GetFormattedCounterValue(
                    handle, self.pdh.PDH_FMT_DOUBLE)
            except Exception:
                continue
            if status & 0x80000000:
                continue
            values[(pid, counter, handle)] = float(value)
        return values

    def stop(self):
        if self.query is None:
            return None
        try:
            self.pdh.CollectQueryData(self.query)
            after = self._read()
        except Exception as error:
            self.error = f"PDH GPU counters failed: {error}"
            return None
        finally:
            self.close()
        shell_s = pages_s = shell_pct = pages_pct = 0.0
        for key, value in after.items():
            pid, counter, _ = key
            if counter == "Running Time":
                before = self.before.get(key)
                if before is None:
                    continue
                seconds = max(0.0, value - before) / 1e7
                if pid == self.main_pid:
                    shell_s += seconds
                else:
                    pages_s += seconds
            elif pid == self.main_pid:
                shell_pct = max(shell_pct, value)
            else:
                pages_pct = max(pages_pct, value)
        return {"shell_ms": round(shell_s * 1000, 3),
                "pages_ms": round(pages_s * 1000, 3),
                "shell_max_pct": round(shell_pct, 2),
                "pages_max_pct": round(pages_pct, 2)}

    def close(self):
        if self.query is not None:
            try:
                self.pdh.CloseQuery(self.query)
            except Exception:
                pass
        self.query = None
        self.counters = []


class TraceSampler:
    """BLOOD_DESKTOP_TRACE_FRAMES upload counters, used as a lightweight proxy."""

    def __init__(self, path):
        self.path = Path(path)
        self.offset = 0

    def start(self):
        try:
            self.offset = self.path.stat().st_size
        except OSError:
            self.offset = 0

    def stop(self):
        try:
            with self.path.open("rb") as handle:
                handle.seek(self.offset)
                data = handle.read()
        except OSError:
            data = b""
        end = data.rfind(b"\n")
        frames = rows = total_bytes = quads = 0
        if end >= 0:
            for line in data[:end].split(b"\n"):
                try:
                    w, _h, _changed, _shift, uploaded, bands = (
                        int(value) for value in line.split(b","))
                except ValueError:
                    continue
                frames += 1
                rows += uploaded
                total_bytes += uploaded * w * 4
                quads += bands
        return {"frames": frames, "rows": rows, "bytes": total_bytes,
                "quads": quads}


def find_top(image):
    marker = np.array(FIXED_COLOR, dtype=np.int16)
    rows = np.flatnonzero(
        (np.abs(image.astype(np.int16) - marker) <= TOL).all(axis=2).mean(axis=1) > 0.5)
    if not rows.size:
        raise RuntimeError("Fixed page header marker not found")
    return int(rows[0])


def changed_pixels(a, b):
    return int((np.abs(a.astype(np.int16) - b.astype(np.int16)).max(axis=2) > 8).sum())


def expected_rows(inner_h, dpr, height, scroll_y):
    """Expected RGB for each device row of the page viewport at scroll_y."""
    css_y = (np.arange(height, dtype=np.float64) + 0.5) / dpr
    rows = np.empty((height, 3), dtype=np.uint8)
    fixed = css_y < FIXED_H
    sticky = (css_y >= FIXED_H) & (css_y < FIXED_H + STICKY_H)
    block = (css_y >= inner_h - BLOCK_H) & ~fixed & ~sticky
    rows[fixed] = FIXED_COLOR
    rows[sticky] = STICKY_COLOR
    rows[block] = BLOCK_COLOR
    rest = ~(fixed | sticky | block)
    doc_y = css_y[rest] + scroll_y
    index = np.floor((doc_y - (FIXED_H + STICKY_H)) / ROW_H).astype(np.int64)
    palette = np.array(ROW_COLORS, dtype=np.uint8)
    colors = np.empty((index.size, 3), dtype=np.uint8)
    colors[:] = PAGE_BG
    valid = (index >= 0) & (index < len(ROW_COLORS))
    colors[valid] = palette[index[valid]]
    rows[rest] = colors
    return rows


def comparison_rows(rows):
    """Rows away from colour transitions, where fractional scaling could blend."""
    height = len(rows)
    boundary = np.zeros(height, dtype=bool)
    changes = np.flatnonzero(np.any(rows[1:] != rows[:-1], axis=1)) + 1
    for change in changes:
        boundary[max(0, change - 1):min(height, change + 1)] = True
    valid = ~boundary
    valid[:2] = False
    valid[-2:] = False
    return valid


def mismatch_count(crop, inner_h, dpr, scroll_y):
    height, width = crop.shape[:2]
    if height < 8 or width < 8:
        return 1 << 30
    rows = expected_rows(inner_h, dpr, height, scroll_y)
    valid = comparison_rows(rows)
    if not valid.any():
        return 1 << 30
    diff = np.abs(crop[valid, 2:width - 2].astype(np.int16)
                   - rows[valid, None, :].astype(np.int16))
    return int((diff.max(axis=2) > TOL).sum())


def compare_layout(crop, inner_h, dpr, scroll_y, label):
    height, width = crop.shape[:2]
    rows = expected_rows(inner_h, dpr, height, scroll_y)
    valid = comparison_rows(rows)
    if not valid.any():
        raise RuntimeError(f"{label}: no comparable rows for {width}x{height}")
    diff = np.abs(crop[valid, 2:width - 2].astype(np.int16)
                   - rows[valid, None, :].astype(np.int16))
    bad = diff.max(axis=2) > TOL
    count = int(bad.sum())
    if count:
        bad_rows = np.flatnonzero(bad.any(axis=1))
        valid_indices = np.flatnonzero(valid)
        row = int(valid_indices[bad_rows[0]])
        got = crop[row, 2:width - 2]
        raise RuntimeError(
            f"{label}: {count} pixels differ from known layout at scrollY={scroll_y:g} "
            f"(first bad row {row}: got {got[0].tolist()}, expected {rows[row].tolist()}, "
            f"{len(bad_rows)} bad rows)")
    return int(diff.size), int(diff.max()) if diff.size else 0


def find_window(process, timeout=20):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        found = []

        def visit(hwnd, _):
            if (win32process.GetWindowThreadProcessId(hwnd)[1] == process.pid
                    and gui.IsWindowVisible(hwnd)
                    and gui.GetClassName(hwnd) == WINDOW_CLASS):
                found.append(hwnd)

        gui.EnumWindows(visit, None)
        if found:
            return max(found, key=lambda h: gui.GetClientRect(h)[2] * gui.GetClientRect(h)[3])
        if process.poll() is not None:
            raise RuntimeError(f"Blood Desktop exited before opening a window: {process.returncode}")
        time.sleep(0.05)
    raise RuntimeError("Missing BloodUiWindowClass window")


class ScrollProbe:
    def __init__(self, hwnd, events, ready, pid, trace_path=None):
        self.hwnd = hwnd
        self.pid = pid
        self.events = events
        self.cpu = CpuSampler(pid)
        self.gpu = GpuSampler(pid)
        self.trace = TraceSampler(trace_path) if trace_path else None
        self.benchmarks = []
        self.fixed_color = np.array(FIXED_COLOR, dtype=np.int16)
        self.sticky_color = np.array(STICKY_COLOR, dtype=np.int16)
        _, _, data = ready
        self.inner_w = int(float(data["w"]))
        self.inner_h = int(float(data["h"]))
        self.dpr = float(data["dpr"])
        self.max_scroll = float(data["max"])
        self.current_y = float(data.get("y", 0.0))
        self.scale = ctypes.windll.user32.GetDpiForWindow(hwnd) / 96.0
        self.client_w, self.client_h = gui.GetClientRect(hwnd)[2:]
        self.top = None
        self.width = None
        self.height = None
        self.pointer = (0, 0)
        self.initial_crop = None
        self.current_crop = None
        self.last_t0 = 0.0

    def wait_initial(self, timeout=20):
        deadline = time.monotonic() + timeout
        previous = None
        last_error = None
        while time.monotonic() < deadline:
            try:
                image = capture(self.hwnd, self.pid)
                top = find_top(image)
            except Exception as error:
                last_error = error
                previous = None
                time.sleep(0.05)
                continue
            self.top = top
            self.width = min(self.client_w, round(self.inner_w * self.dpr))
            self.height = min(self.client_h - top, round(self.inner_h * self.dpr))
            if self.width < 100 or self.height < 100:
                last_error = RuntimeError(f"tiny page {self.width}x{self.height}")
                previous = None
                time.sleep(0.05)
                continue
            crop = image[top:top + self.height, 0:self.width]
            try:
                self.check_header(crop, "initial")
            except Exception as error:
                last_error = error
                previous = None
                time.sleep(0.05)
                continue
            if mismatch_count(crop, self.inner_h, self.dpr, self.current_y) == 0:
                if previous is not None and np.array_equal(crop, previous):
                    self.initial_crop = crop.copy()
                    self.current_crop = crop.copy()
                    _, max_diff = compare_layout(
                        crop, self.inner_h, self.dpr, self.current_y, "initial")
                    print(f"  page {self.inner_w}x{self.inner_h} CSS, dpr {self.dpr:.4f}, "
                          f"{self.width}x{self.height} device px at y={top}, "
                          f"max scroll {self.max_scroll:g}, initial max channel diff {max_diff}")
                    return
                previous = crop.copy()
            else:
                previous = None
            time.sleep(0.03)
        raise RuntimeError(f"Initial page never matched the known layout: {last_error}")

    def check_header(self, crop, label):
        for name, expected, center in (
                ("fixed", self.fixed_color, FIXED_H / 2.0),
                ("sticky", self.sticky_color, FIXED_H + STICKY_H / 2.0)):
            row = int(round(center * self.dpr))
            row = min(max(row, 0), self.height - 1)
            for fx in (0.1, 0.5, 0.9):
                col = min(max(int(round(fx * (self.width - 1))), 0), self.width - 1)
                got = crop[row, col].astype(np.int16)
                if np.abs(got - expected).max() > TOL:
                    raise RuntimeError(
                        f"{label}: {name} header wrong at ({col},{row}): "
                        f"got {got.tolist()}, expected {expected.tolist()}")

    def check_frame_integrity(self, crop, label):
        self.check_header(crop, label)
        first_row = int(np.ceil((FIXED_H + STICKY_H) * self.dpr)) + 2
        last_row = int(np.floor((self.inner_h - BLOCK_H) * self.dpr)) - 2
        first_row = max(first_row, 0)
        last_row = min(last_row, self.height)
        if last_row - first_row < 4 or self.width < 8:
            return
        region = crop[first_row:last_row, 2:self.width - 2]
        reference = region[:, :1, :].astype(np.int16)
        spread = np.abs(region.astype(np.int16) - reference).max(axis=2)
        nonuniform = np.flatnonzero((spread > 8).any(axis=1))
        if nonuniform.size:
            raise RuntimeError(
                f"{label}: non-uniform page row {first_row + int(nonuniform[0])} "
                f"(max horizontal difference {int(spread[nonuniform[0]].max())})")
        for name, color in (("black", (0, 0, 0)),
                             ("white", (255, 255, 255)),
                             ("page background", PAGE_BG)):
            hit = np.flatnonzero(
                (np.abs(reference[:, 0, :] - np.array(color, dtype=np.int16)) <= TOL).all(axis=1))
            if hit.size:
                raise RuntimeError(
                    f"{label}: blank {name} band at row {first_row + int(hit[0])}")

    def capture_page(self, label):
        image = capture(self.hwnd, self.pid)
        actual_top = find_top(image)
        if abs(actual_top - self.top) > 1:
            raise RuntimeError(
                f"{label}: fixed page header moved from {self.top} to {actual_top}")
        crop = image[actual_top:actual_top + self.height, 0:self.width]
        if crop.shape != (self.height, self.width, 3):
            raise RuntimeError(
                f"{label}: page crop {crop.shape} != {(self.height, self.width, 3)}")
        return crop

    def hover_at(self, css_x, css_y, label, timeout=8.0):
        client_x = int(round(css_x * self.scale))
        client_y = self.top + int(round(css_y * self.scale))
        self.pointer = (client_x, client_y)
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            self.events.drain()
            stamp = time.perf_counter()
            gui.PostMessage(
                self.hwnd, wc.WM_MOUSEMOVE, 0, win32api.MAKELONG(client_x, client_y))
            attempt_end = min(deadline, time.monotonic() + 0.35)
            while time.monotonic() < attempt_end:
                event = self.events.next(timeout=0.03)
                if event is None or event[0] < stamp or event[1] != "hover":
                    continue
                x = float(event[2].get("x", "-999"))
                y = float(event[2].get("y", "-999"))
                if abs(x - css_x) <= 3 and abs(y - css_y) <= 3:
                    return
        raise RuntimeError(f"{label}: hover did not reach CSS ({css_x:.0f},{css_y:.0f})")

    def post_wheel(self, delta):
        point = win32api.MAKELONG(*gui.ClientToScreen(self.hwnd, self.pointer))
        gui.PostMessage(self.hwnd, wc.WM_MOUSEWHEEL, (delta & 0xFFFF) << 16, point)

    def verify_hold(self, label, duration):
        end = time.monotonic() + duration
        count = 0
        while time.monotonic() < end:
            crop = self.capture_page(label + " hold")
            self.check_frame_integrity(crop, label + " hold")
            compare_layout(crop, self.inner_h, self.dpr, self.current_y, label + " hold")
            count += 1
            time.sleep(0.05)
        print(f"  {label}: layout and headers held for {duration * 1000:.0f} ms ({count} captures)")

    def perform(self, label, deltas, gap=0.0, hold=0.0):
        for delta in deltas:
            if delta % WHEEL_DELTA:
                raise ValueError(f"Unexpected wheel delta {delta}")
        self.events.drain()
        previous_y = self.current_y
        start_crop = self.current_crop
        notches = sum(-delta // WHEEL_DELTA for delta in deltas)
        expected_y = max(0.0, min(self.max_scroll,
                                   previous_y + notches * WHEEL_CSS_PER_NOTCH))

        cpu_before = self.cpu.sample()
        self.gpu.start()
        if self.trace:
            self.trace.start()

        t0 = time.perf_counter()
        self.last_t0 = t0
        for index, delta in enumerate(deltas):
            if gap and index:
                time.sleep(gap)
            self.post_wheel(delta)

        first_ms = None
        first_match_ms = None
        consecutive = 0
        captures = 0
        final_crop = None
        settled_ms = None
        wheels_seen = 0
        deadline = time.perf_counter() + SETTLE_LIMIT_MS / 1000.0 + 1.0
        while time.perf_counter() < deadline:
            crop = self.capture_page(label)
            now = time.perf_counter()
            captures += 1
            self.check_frame_integrity(crop, label)
            while True:
                event = self.events.next(timeout=0)
                if event is None:
                    break
                if event[0] >= t0 and event[1] == "wheel":
                    wheels_seen += 1
            if first_ms is None and changed_pixels(crop, start_crop) >= MIN_CHANGED:
                first_ms = (now - t0) * 1000.0
            if mismatch_count(crop, self.inner_h, self.dpr, expected_y) == 0:
                if consecutive == 0:
                    first_match_ms = (now - t0) * 1000.0
                consecutive += 1
                if consecutive >= 2 and wheels_seen >= len(deltas):
                    final_crop = crop
                    settled_ms = first_match_ms
                    break
            else:
                consecutive = 0
                first_match_ms = None
        cpu_after = self.cpu.sample()
        gpu_metrics = self.gpu.stop()
        trace_metrics = self.trace.stop() if self.trace else None
        if final_crop is None:
            raise RuntimeError(
                f"{label}: page did not settle at scrollY={expected_y:g} within "
                f"{SETTLE_LIMIT_MS:.0f} ms ({captures} captures, "
                f"{wheels_seen}/{len(deltas)} wheel events seen)")
        if first_ms is None:
            raise RuntimeError(f"{label}: no visible page movement detected")
        if first_ms > FIRST_MOVE_LIMIT_MS:
            raise RuntimeError(
                f"{label}: first visible movement took {first_ms:.1f} ms "
                f"(limit {FIRST_MOVE_LIMIT_MS:.0f} ms)")
        if settled_ms > SETTLE_LIMIT_MS:
            raise RuntimeError(
                f"{label}: settlement took {settled_ms:.1f} ms "
                f"(limit {SETTLE_LIMIT_MS:.0f} ms)")

        _, max_diff = compare_layout(
            final_crop, self.inner_h, self.dpr, expected_y, label)

        def scroll_matches(event):
            return (event[1] == "scroll" and event[0] >= t0
                    and abs(float(event[2].get("y", "nan")) - expected_y) <= 0.5)

        if not any(scroll_matches(event) for event in self.events.all):
            self.events.wait(scroll_matches, 2.0, f"{label} DOM scrollY={expected_y:g}")

        self.current_y = expected_y
        self.current_crop = final_crop.copy()
        cpu_metrics = self.cpu.delta(cpu_before, cpu_after)
        record = {
            "action": label,
            "from_y": previous_y,
            "to_y": expected_y,
            "first_visible_ms": round(first_ms, 3),
            "settled_ms": round(settled_ms, 3),
            "captures": captures,
            "wheel_events": wheels_seen,
            "max_channel_diff": max_diff,
            "cpu": cpu_metrics,
            "gpu": gpu_metrics,
            "trace_proxy": trace_metrics,
        }
        if gpu_metrics is None and self.gpu.error:
            record["gpu_unavailable"] = self.gpu.error
        self.benchmarks.append(record)
        gpu_text = ("GPU n/a" if gpu_metrics is None else
                     f"GPU shell {gpu_metrics['shell_ms']:.1f} ms "
                     f"pages {gpu_metrics['pages_ms']:.1f} ms")
        trace_text = ("" if trace_metrics is None else
                       f", trace proxy frames {trace_metrics['frames']} "
                       f"rows {trace_metrics['rows']} bytes {trace_metrics['bytes']}")
        print(f"  {label}: scrollY {previous_y:g} -> {expected_y:g} CSS, "
              f"first visible {first_ms:.1f} ms, settled {settled_ms:.1f} ms "
              f"({captures} captures, max channel diff {max_diff}), "
              f"CPU shell {cpu_metrics['shell_ms']:.1f} ms "
              f"pages {cpu_metrics['pages_ms']:.1f} ms, {gpu_text}{trace_text}",
              flush=True)
        print("BENCH " + json.dumps(record, sort_keys=True), flush=True)
        if hold > 0:
            self.verify_hold(label, hold)
        return first_ms, settled_ms

    def check_wheel_prevented(self):
        self.hover_at(self.inner_w / 2.0, self.inner_h - BLOCK_H / 2.0, "wheel blocker")
        time.sleep(0.15)
        self.events.drain()
        before = self.capture_page("before blocked wheel")
        self.check_frame_integrity(before, "before blocked wheel")
        compare_layout(before, self.inner_h, self.dpr, self.current_y,
                        "before blocked wheel")

        t0 = time.perf_counter()
        for index in range(2):
            if index:
                time.sleep(0.03)
            self.post_wheel(-WHEEL_DELTA)

        got = []
        deadline = time.monotonic() + 2.0
        while len(got) < 2 and time.monotonic() < deadline:
            event = self.events.next(timeout=0.05)
            if (event is not None and event[0] >= t0 and event[1] == "wheel"
                    and event[2].get("target") == "blocker"):
                got.append(event)
        if len(got) < 2:
            raise RuntimeError(
                f"Missing prevented wheel events on blocker: {self.events.all[-12:]}")
        for event in got:
            if event[2].get("prevented") != "1":
                raise RuntimeError(f"Blocked wheel was not defaultPrevented: {event}")
            if float(event[2].get("delta", "0")) <= 0:
                raise RuntimeError(f"Unexpected wheel delta on blocker: {event}")

        time.sleep(0.25)
        self.events.drain()
        scrolled = [event for event in self.events.all
                    if event[0] >= t0 and event[1] == "scroll"]
        if scrolled:
            raise RuntimeError(f"Prevented wheel scrolled the page: {scrolled}")
        after = self.capture_page("after blocked wheel")
        self.check_frame_integrity(after, "after blocked wheel")
        compare_layout(after, self.inner_h, self.dpr, self.current_y,
                        "after blocked wheel")
        changed = changed_pixels(before, after)
        if changed:
            raise RuntimeError(f"Prevented wheel changed {changed} page pixels")
        print(f"  wheel preventDefault: 2 wheel events prevented at scrollY "
              f"{self.current_y:g}, 0 scroll events, 0 changed pixels")


def print_benchmark_summary(benchmarks):
    if not benchmarks:
        return

    def stats(key):
        values = sorted(record[key] for record in benchmarks)
        return {"min": round(values[0], 3),
                "median": round(statistics.median(values), 3),
                "max": round(values[-1], 3)}

    summary = {
        "actions": len(benchmarks),
        "first_visible_ms": stats("first_visible_ms"),
        "settled_ms": stats("settled_ms"),
        "cpu_shell_ms": round(
            sum(record["cpu"]["shell_ms"] for record in benchmarks), 3),
        "cpu_pages_ms": round(
            sum(record["cpu"]["pages_ms"] for record in benchmarks), 3),
    }
    gpu_records = [record for record in benchmarks if record["gpu"]]
    if gpu_records:
        summary["gpu_actions"] = len(gpu_records)
        summary["gpu_shell_ms"] = round(
            sum(record["gpu"]["shell_ms"] for record in gpu_records), 3)
        summary["gpu_pages_ms"] = round(
            sum(record["gpu"]["pages_ms"] for record in gpu_records), 3)
    trace_records = [record for record in benchmarks if record["trace_proxy"]]
    if trace_records:
        summary["trace_proxy_frames"] = sum(
            record["trace_proxy"]["frames"] for record in trace_records)
        summary["trace_proxy_rows"] = sum(
            record["trace_proxy"]["rows"] for record in trace_records)
        summary["trace_proxy_bytes"] = sum(
            record["trace_proxy"]["bytes"] for record in trace_records)
        summary["trace_proxy_quads"] = sum(
            record["trace_proxy"]["quads"] for record in trace_records)
    print("BENCH_SUMMARY " + json.dumps(summary, sort_keys=True), flush=True)


def main(exe):
    ctypes.windll.user32.SetProcessDPIAware()
    original_foreground = gui.GetForegroundWindow()
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as profile, \
            http.server.ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        server.page = make_page()
        server.events = Queue()
        threading.Thread(target=server.serve_forever, daemon=True).start()

        trace_path = Path(profile) / "frames.csv"
        env = dict(os.environ,
                   BLOOD_DESKTOP_ALLOW_PRIVATE="1",
                   LOCALAPPDATA=profile,
                   WEBVIEW2_USER_DATA_FOLDER=profile)
        for key in ("BLOOD_DESKTOP_FULL_FRAMES", "BLOOD_DESKTOP_PNG",
                    "BLOOD_DESKTOP_SCROLLBARS"):
            env.pop(key, None)
        env["BLOOD_DESKTOP_TRACE_FRAMES"] = str(trace_path)

        url = f"http://127.0.0.1:{server.server_port}/test"
        with subprocess.Popen([str(exe), url], cwd=str(exe.parent), env=env) as process:
            try:
                events = Events(server.events)
                hwnd = find_window(process)
                ensure_foreground(hwnd)
                ready = events.wait(lambda event: event[1] == "ready", 25, "page ready")
                print(f"TEST exe={exe} pid={process.pid} hwnd={hwnd}", flush=True)

                probe = ScrollProbe(hwnd, events, ready, process.pid, trace_path)
                probe.wait_initial()
                probe.hover_at(probe.inner_w / 2.0, probe.inner_h / 2.0, "page center")

                print("Single notches and up/down reversal:", flush=True)
                probe.perform("single down", [-WHEEL_DELTA])
                probe.perform("single up", [WHEEL_DELTA])
                probe.perform("reversal down x3", [-WHEEL_DELTA] * 3)
                probe.perform("reversal up x1", [WHEEL_DELTA])
                probe.perform("reversal down x2", [-WHEEL_DELTA] * 2)
                probe.perform("reversal up x4", [WHEEL_DELTA] * 4)

                print("Rapid bursts and reversal:", flush=True)
                probe.perform("rapid burst down x10", [-WHEEL_DELTA] * 10, gap=0.004, hold=0.7)
                probe.perform("rapid burst up x6", [WHEEL_DELTA] * 6, gap=0.004, hold=0.5)
                probe.perform("rapid reversal burst +8/-10",
                               [-WHEEL_DELTA] * 8 + [WHEEL_DELTA] * 10,
                               gap=0.006, hold=0.5)
                probe.perform("rapid burst down x20", [-WHEEL_DELTA] * 20, gap=0.003, hold=0.5)
                probe.perform("rapid burst up x22", [WHEEL_DELTA] * 22, gap=0.003, hold=0.7)

                initial_diff = int(np.abs(
                    probe.current_crop.astype(np.int16)
                    - probe.initial_crop.astype(np.int16)).max())
                if initial_diff > TOL:
                    raise RuntimeError(
                        f"Round trip back to top differs from the initial frame by {initial_diff}")
                print(f"  round trip back to top matches initial frame "
                      f"(max channel diff {initial_diff})", flush=True)

                print("Wheel cancellation:", flush=True)
                probe.check_wheel_prevented()
                probe.hover_at(probe.inner_w / 2.0, probe.inner_h / 2.0, "page center")
                probe.perform("wheel after blocker", [-WHEEL_DELTA])
                time.sleep(0.1)
                probe.events.drain()
                normal = [event for event in probe.events.all
                          if event[0] >= probe.last_t0 and event[1] == "wheel"]
                if not normal or any(event[2].get("prevented") != "0" for event in normal):
                    raise RuntimeError(
                        f"Normal wheel missing or prevented after leaving blocker: {normal}")
                print(f"  wheel after leaving blocker: {len(normal)} page wheel event(s), "
                      f"default not prevented, scrollY {probe.current_y:g}", flush=True)

                gui.PostMessage(hwnd, wc.WM_CLOSE, 0, 0)
                if process.wait(timeout=15) != 0:
                    raise RuntimeError(f"Unexpected exit: {process.returncode}")
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait(timeout=5)
                server.shutdown()
                server.server_close()
                restore_foreground(original_foreground)
    print_benchmark_summary(probe.benchmarks)
    print("PASS: GPU-composited scrolling matched the known layout through single steps, "
          "up/down reversal, rapid bursts, fixed/sticky headers, wheel preventDefault and "
          "latency/settlement measurements")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Visible GPU-composited scrolling test")
    parser.add_argument("exe", nargs="?",
                        default="out/Blood Desktop/blood-desktop.exe")
    args = parser.parse_args()
    binary = Path(args.exe).resolve()
    if not binary.is_file():
        raise SystemExit(f"Missing {binary}")
    main(binary)
