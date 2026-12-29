"""Compare the composed Blood UI smoke page to a native-scale engine capture."""
import base64
import io
import json
from pathlib import Path
import subprocess
import sys

from PIL import Image, ImageChops


ROOT = Path(__file__).resolve().parents[1]


def check(path):
    with Image.open(path) as shot:
        window = shot.convert("RGB")
    # Default 1120 x 760 DIP smoke window. Infer DPI from its physical size
    # so the test also works on an artifact captured on another display.
    dpi = round(window.width * 96 / 1120)
    if abs(window.height - 760 * dpi / 96) > 1:
        raise ValueError("Expected a default-size Blood UI smoke screenshot")
    html = (ROOT / "desktop/src/home.html").read_text(encoding="utf-8")
    engine = ROOT / "out/Blood Desktop/blood-browser-windows-x64.exe"
    for header in (86, 120):  # optional bookmark bar
        top = int(header * window.height / 760 + .5)
        scale = min(dpi, 4096 * 96 // 1120) / 96
        if scale != dpi / 96:
            raise ValueError("Smoke viewport exceeds the native-resolution surface limit")
        data = subprocess.check_output([
            engine, "screenshot", "--viewport", f"1120x{760 - header}",
            "--scale", str(scale), "--html", html, "--json",
        ])
        with Image.open(io.BytesIO(base64.b64decode(json.loads(data)["base64"]))) as shot:
            raw = shot.convert("RGB")
        # Engine rounds its raster up. The client can clip its last row/column.
        w, h = min(window.width, raw.width), min(window.height - top, raw.height)
        source = raw.crop((0, 0, w, h))
        diff = ImageChops.difference(source, window.crop((0, top, w, top + h)))
        # Ignore flat fills: mostly solid backgrounds can hide text blurring.
        flat = {(87, 15, 19), (111, 22, 28), (255, 255, 255)}
        def values(image):
            return image.get_flattened_data() if hasattr(image, "get_flattened_data") else image.getdata()

        pixels = [max(d) for color, d in zip(values(source), values(diff)) if color not in flat]
        if pixels and sum(d <= 2 for d in pixels) / len(pixels) >= .99:
            print(f"PASS: {dpi} DPI, {len(pixels)} detail pixels, engine {raw.size}, page {w}x{h}")
            return
    raise RuntimeError("Page differs from the native engine raster; check DPI and texture sampling")


if __name__ == "__main__":
    check(Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "out/blood-ui-smoke.png")
