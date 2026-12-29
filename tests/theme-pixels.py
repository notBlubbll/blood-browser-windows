"""Check a Blood UI --smoke capture with Pillow: python tests/theme-pixels.py [png].

Regions are fractions of the default window, so they scale with Windows DPI.
Allow minor renderer differences, and leave room for the optional bookmarks bar.
"""

import argparse
from pathlib import Path

from PIL import Image


FRAME = (87, 15, 19)
TOOLBAR = (111, 22, 28)
OMNIBOX = (60, 29, 33)
WHITE = (255, 255, 255)
CHECKS = [
    # Label, fractional bounds (left, top, right, bottom), RGB, minimum coverage.
    ("tab strip", (.55, .008, .85, .045), FRAME, .97),
    ("active tab", (.35, .016, .42, .051), TOOLBAR, .98),
    ("page margin", (.02, .18, .15, .90), FRAME, .98),
    ("page background", (.02, .16, .98, .92), FRAME, .55),
    ("toolbar top", (0, .056, 1, .0595), TOOLBAR, .98),
    ("toolbar", (0, .055, 1, .112), TOOLBAR, .20),
    ("address bar", (0, .055, 1, .112), OMNIBOX, .40),
    ("address field", (.45, .068, .75, .098), OMNIBOX, .97),
    ("search field", (.25, .45, .75, .57), WHITE, .35),
]

# The smoke sequence leaves the second of two standard tabs selected.
# Check the actual GPU composition as well as the headless layout bounds.
SYMBOLS = [
    ("tab search", 20, 20), ("favicon", 294, 20), ("tab close", 494, 20),
    ("new tab", 530, 20), ("minimize", 1005, 20), ("maximize", 1051, 20),
    ("window close", 1097, 20), ("home", 131, 63), ("menu", 1097, 63),
]


def coverage(image, bounds, target):
    region = image.crop(tuple(round(p * n) for p, n in zip(bounds, image.size * 2)))
    total = region.width * region.height
    if not total:
        return 0
    return sum(count for count, rgb in region.getcolors(total)
               if all(abs(a - b) <= 8 for a, b in zip(rgb, target))) / total


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("png", nargs="?", type=Path,
                        default=Path(__file__).resolve().parents[1] / "out/blood-ui-smoke.png")
    args = parser.parse_args()
    with Image.open(args.png) as source:
        image = source.convert("RGB")
    failed = False
    for name, bounds, target, minimum in CHECKS:
        value = coverage(image, bounds, target)
        failed |= value < minimum
        print(f"{'PASS' if value >= minimum else 'FAIL'}: {name} {value:.1%} (minimum {minimum:.0%})")
    for name, x, y in SYMBOLS:
        region = image.crop(tuple(round(p * scale) for p, scale in zip(
            (x - 9, y - 9, x + 9, y + 9), (image.width / 1120, image.height / 760) * 2)))
        # All three channels rise above the deep red theme on a light glyph.
        visible = sum(count for count, rgb in region.getcolors(region.width * region.height)
                      if min(rgb) >= 120)
        failed |= visible < 4
        print(f"{'PASS' if visible >= 4 else 'FAIL'}: {name} ({visible} light pixels)")
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
