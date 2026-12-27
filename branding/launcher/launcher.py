"""Draws the ground of the launcher window: crates/xhape-ui/ui/launcher-ground.png, at twice its 800x400 size.

Needs numpy and pillow. The surfaces are those of the Patreon cover (branding/patreon/surfaces.py), folded for the
window; the logo, the texts and the keys are drawn by launcher.slint in the 396px between them.
"""

import sys
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[2]
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT / "branding/patreon"))
import surfaces  # noqa: E402

SCALE, SMOOTH = 2, 4
WIDTH, HEIGHT = 800, 400
SCREEN, GRID, SEAM, PHOSPHOR, INK = "#031315", "#091D1F", "#0A1416", "#B4E966", "#EBE7DF"

# The folds of each side as (x, top, bottom), in window pixels.
LEFT = [(-52, -40, 440), (56, 58, 342), (150, 14, 386), (202, 74, 326)]
RIGHT = [(WIDTH - x, top, bottom) for x, top, bottom in reversed(LEFT)]


def main():
    scaled = lambda folds, by: [tuple(value * by for value in fold) for fold in folds]
    width, height = WIDTH * SCALE, HEIGHT * SCALE
    ground = Image.new("RGB", (width, height), SCREEN)
    grid = ImageDraw.Draw(ground)
    for x in range(0, width, 32 * SCALE):
        grid.rectangle([x, 0, x + SCALE - 1, height], fill=GRID)
    for y in range(8 * SCALE, height, 32 * SCALE):
        grid.rectangle([0, y, width, y + SCALE - 1], fill=GRID)
    quads = surfaces.quads_of(scaled(LEFT, SCALE), scaled(RIGHT, SCALE))
    drawn = surfaces.draw(width, height, quads, [0.5, 0.45, 0.35, 0.6, 0.45, 0.5])
    ground.paste(drawn, mask=drawn)

    # Outlines and handles, drawn larger and reduced for smooth edges.
    by = SCALE * SMOOTH
    fine = ground.resize((width * SMOOTH, height * SMOOTH), Image.Resampling.NEAREST)
    pen = ImageDraw.Draw(fine)
    quads = surfaces.quads_of(scaled(LEFT, by), scaled(RIGHT, by))
    for quad in quads:
        pen.line([*quad, quad[0]], fill=SEAM, width=3 * by)
    for quad in (quads[1], quads[4]):
        pen.line([*quad, quad[0]], fill=PHOSPHOR, width=2 * by)
        for x, y in quad:
            pen.rectangle([x - 5 * by, y - 5 * by, x + 5 * by - 1, y + 5 * by - 1], fill=INK)
    fine.reduce(SMOOTH).save(ROOT / "crates/xhape-ui/ui/launcher-ground.png", optimize=True)


if __name__ == "__main__":
    main()
