"""Rebuild desktop/chromium/masks.bin with skia-python==144.1 and numpy.

Port of Chromium's ui/gfx/paint_vector_icon.cc and the Win32 caption
painters, revision d5259508ce2741a8a95a777bc5322901f84ffbf2.
Copyright The Chromium Authors. See desktop/chromium/LICENSE.
"""
import hashlib
import json
import math
from pathlib import Path
import re
import struct
import sys

import skia as sk


ROOT = Path(__file__).resolve().parents[1] / "desktop/chromium"
SIZES = dict(back=20, forward=20, reload=20, home=20, menu=20, star=20,
             starred=20, sliders=16, search=16, globe=16, chevron=18,
             plus=16, close=16, stop=20, folder=20, http=16, warning=16)


def verify_sources():
    manifest = json.loads((ROOT / "icons/sources.json").read_text(encoding="utf-8-sig"))
    if set(manifest["icons"]) != set(SIZES):
        sys.exit("Vector icon list disagrees with sources.json")
    files = {name: ROOT / f"icons/{name}.icon" for name in SIZES}
    files.update({name: ROOT / name for name in manifest["bitmap_icons"]})
    for name, file in files.items():
        if hashlib.sha256(file.read_bytes()).hexdigest() != manifest["details"][name]["sha256"]:
            sys.exit(f"Source digest mismatch: {file}")


def representation(name, pixels):
    source = (ROOT / f"icons/{name}.icon").read_text(encoding="utf-8-sig")
    source = re.sub(r"//.*", "", source)
    reps = {}
    for line in source.splitlines():
        if not line.strip():
            continue
        op, *args = line.strip().rstrip(",").split(",")
        args = [float(a.strip().rstrip("f")) for a in args]
        if op == "CANVAS_DIMENSIONS":
            commands = reps[int(args[0])] = []
        else:
            commands.append((op, args))
    # GetRepForPxSize: exact match, largest divisor, next larger, largest.
    size = max((s for s in reps if pixels % s == 0),
               default=min((s for s in reps if s > pixels), default=max(reps)))
    return size, reps[size]


def vector(canvas, name, px):
    size, commands = representation(name, px)
    canvas.scale(px / size, px / size)
    path = None
    previous = None
    for op, args in [("NEW_PATH", []), *commands]:
        if op == "NEW_PATH":
            if path is not None:
                canvas.drawPath(path, paint)
            path = sk.Path()
            path.setFillType(sk.PathFillType.kEvenOdd)
            paint = sk.Paint(AntiAlias=True, StrokeCap=sk.Paint.kRound_Cap)
        elif op == "FILL_RULE_NONZERO":
            path.setFillType(sk.PathFillType.kWinding)
        elif op == "FLIPS_IN_RTL":
            continue  # LTR desktop
        elif op == "STROKE":
            paint.setStyle(sk.Paint.kStroke_Style)
            paint.setStrokeWidth(args[0])
        elif op in ("ARC_TO", "R_ARC_TO"):
            rx, ry, angle, large, cw, x, y = args
            arc = path.arcTo if op == "ARC_TO" else path.rArcTo
            arc(rx, ry, angle, sk.Path.kLarge_ArcSize if large else sk.Path.kSmall_ArcSize,
                sk.PathDirection.kCW if cw else sk.PathDirection.kCCW, x, y)
        elif op in ("H_LINE_TO", "V_LINE_TO"):
            pt = path.getPoint(path.countPoints() - 1)
            path.lineTo(args[0], pt.y()) if op == "H_LINE_TO" else path.lineTo(pt.x(), args[0])
        elif op == "R_H_LINE_TO":
            path.rLineTo(args[0], 0)
        elif op == "R_V_LINE_TO":
            path.rLineTo(0, args[0])
        elif op == "CUBIC_TO_SHORTHAND":
            last = path.getPoint(path.countPoints() - 1)
            control = (path.getPoint(path.countPoints() - 2)
                       if previous in ("CUBIC_TO", "R_CUBIC_TO", "CUBIC_TO_SHORTHAND") else last)
            path.cubicTo(2 * last.x() - control.x(), 2 * last.y() - control.y(), *args)
        else:
            if op == "R_MOVE_TO" and previous == "CLOSE":
                path.rLineTo(0, 0)
            methods = {"MOVE_TO": path.moveTo, "R_MOVE_TO": path.rMoveTo,
                       "LINE_TO": path.lineTo, "R_LINE_TO": path.rLineTo,
                       "CUBIC_TO": path.cubicTo, "R_CUBIC_TO": path.rCubicTo,
                       "QUADRATIC_TO": path.quadTo, "R_QUADRATIC_TO": path.rQuadTo,
                       "CIRCLE": path.addCircle, "CLOSE": path.close}
            methods[op](*args)
        previous = op
    canvas.drawPath(path, paint)


def caption(canvas, name, n, scale):
    # chrome/browser/ui/views/frame/{windows_caption_button,windows_icon_painter}.cc
    w = int(scale + .5)
    p = sk.Paint(Style=sk.Paint.kStroke_Style, StrokeWidth=w)
    if name == "minimize":
        canvas.drawLine(0, n // 2, n, n // 2, p)
    elif name == "exit":
        p.setAntiAlias(True)
        p.setStrokeWidth(w * 1.1)
        path = sk.Path().moveTo(0, 0).lineTo(n, n).moveTo(n, 0).lineTo(0, n)
        canvas.drawPath(path, p)
    else:
        modern = name.endswith("11")
        p.setAntiAlias(modern)
        r = int(1.5 * scale) if modern else 0
        d = (2 * scale if modern else int(2 * scale)) if name.startswith("restore") else 0
        half = w / 2
        front = sk.Rect.MakeLTRB(half, d + half, n - d - half, n - half)
        canvas.drawRoundRect(front, r, r, p)
        if d:
            grow = d - half if modern else half
            radius = r + grow if modern else 0
            clip = sk.RRect.MakeRectXY(front.makeOutset(grow, grow), radius, radius)
            canvas.clipRRect(clip, sk.ClipOp.kDifference, modern)
            back = sk.RRect()
            back.setRectRadii(front.makeOffset(d, -d), [sk.Point(k, k) for k in (r, 2*r, r, r)])
            canvas.drawRRect(back, p)


def render(name, dip, dpi):
    scale = dpi / 96
    n = math.ceil(dip * scale) if name in SIZES else int(dip * scale + .5)
    surface = sk.Surface(n, n)
    canvas = surface.getCanvas()
    canvas.clear(0)
    if name == "favicon":
        image = sk.Image.open(str(ROOT / ("favicon100.png" if dpi <= 96 else "favicon200.png")))
        canvas.drawImageRect(image, sk.Rect.MakeWH(n, n), sk.SamplingOptions(sk.FilterMode.kLinear))
    elif name in SIZES:
        vector(canvas, name, n)
    elif name.startswith("foot"):
        # HorizontalTabStyleViews::GetPath, the outer bottom quarter circles.
        canvas.clear(sk.ColorBLACK)
        canvas.drawCircle(0 if name == "footL" else n, 0, n,
                          sk.Paint(AntiAlias=True, BlendMode=sk.BlendMode.kClear))
    else:
        caption(canvas, name, n, scale)
    alpha = surface.makeImageSnapshot().toarray()[:, :, 3]
    if not alpha.any():
        raise ValueError(f"{name}: empty at {dpi} dpi")
    return struct.pack("<16sHB", name.encode(), dpi, n) + alpha.tobytes()


if __name__ == "__main__":
    verify_sources()
    sizes = dict(SIZES, minimize=10, maximize10=10, maximize11=10,
                 restore10=10, restore11=10, exit=10, footL=12, footR=12, favicon=16)
    data = b"".join(render(name, dip, dpi) for name, dip in sizes.items()
                    for dpi in (96, 101, 108, 120, 132, 144, 156, 168, 180, 192, 216, 240, 288, 336, 384))
    dest = ROOT / "masks.bin"
    if "--check" in sys.argv:
        if dest.read_bytes() != data:
            sys.exit("Outdated Chromium icon masks")
    else:
        dest.write_bytes(data)
    print(f"{len(sizes)} symbols, {len(data)} bytes")
