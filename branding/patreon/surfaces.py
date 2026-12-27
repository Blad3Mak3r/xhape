"""Draws the projected surfaces of the Patreon cover: build/surfaces.png and build/quads.js, read by patreon-cover.html.

Needs numpy and pillow. Each surface is a pattern in the style of the VJ generators, corner-pinned onto a quad.
branding/launcher/launcher.py draws the launcher's ground with the same surfaces.
"""

import json
from pathlib import Path

import numpy as np
from PIL import Image

WIDTH, HEIGHT, SAMPLES = 2500, 625, 3
BUILD = Path(__file__).parent / "build"

# The folds of each side as (x, top, bottom); neighbouring surfaces share one.
LEFT = [(-70, -60, 700), (215, 92, 548), (520, 22, 612), (738, 128, 486)]
RIGHT = [(1762, 128, 486), (1980, 22, 612), (2285, 92, 548), (2570, -60, 700)]


def homography(quad):
    """The projection from page pixels to the unit square of a quad (top left, top right, bottom right, bottom left)."""
    rows, values = [], []
    for (x, y), (u, v) in zip(quad, [(0, 0), (1, 0), (1, 1), (0, 1)]):
        rows += [[x, y, 1, 0, 0, 0, -u * x, -u * y], [0, 0, 0, x, y, 1, -v * x, -v * y]]
        values += [u, v]
    solved = np.linalg.solve(np.array(rows, float), np.array(values, float))
    return np.append(solved, 1).reshape(3, 3)


def rgb(code):
    return np.array([int(code[i : i + 2], 16) for i in (0, 2, 4)], float)


def mix(a, b, amount):
    return a + (b - a) * np.clip(amount, 0, 1)[..., None]


def fract(x):
    return x - np.floor(x)


def polar(x, y):
    return np.hypot(x, y), np.arctan2(y, x) / (2 * np.pi)


def pick(on, front, back):
    return np.where(on[..., None], front, rgb(back))


# Patterns take coordinates from -1 to 1 (x narrowed by the aspect of the surface).
def tunnel(x, y):
    r, _ = polar(x, y)
    return pick(fract(r * 5.2) < 0.42, mix(rgb("b4e966"), rgb("1f7a3a"), r / 1.2), "04100a")


def bloom(x, y):
    r, turn = polar(x, y)
    return pick(fract(np.sqrt(r) * 7 + turn * 3) < 0.5, mix(rgb("ff3f8e"), rgb("7a4be0"), r / 1.05), "1c0626")


def weave(x, y):
    on = fract((x + y * 0.55) * 5 + 0.12 * np.sin(y * 7)) < 0.5
    return pick(on, mix(rgb("58d5d8"), rgb("e0709c"), (y + 1) / 2), "0b1420")


def tiles(x, y):
    a = x * 3.2 + 0.32 * np.sin(y * 3.2 * np.pi)
    b = y * 3.2 + 0.32 * np.sin(x * 3.2 * np.pi)
    return pick((np.floor(a) + np.floor(b)) % 2 == 0, rgb("f2a955"), "45101f")


def waves(x, y):
    depth = np.clip((y + 1) / 2, 0, None)
    on = fract(depth**0.6 * 11 + 0.75 * np.sin(x * 4 + depth * 3) * (1 - depth * 0.5)) < 0.34
    return pick(on, mix(rgb("8a6cf0"), rgb("4fdcd2"), depth), "0a0a26")


def swirl(x, y):
    r, turn = polar(x, y)
    return pick(fract(turn * 4 + r * 1.15) < 0.5, mix(rgb("ff86c8"), rgb("cdbdff"), (y + 1) / 2), "54206a")


PATTERNS = [tunnel, bloom, weave, tiles, waves, swirl]


def quads_of(*sides):
    """The quads between the folds of each side, from left to right."""
    return [
        [(a[0], a[1]), (b[0], b[1]), (b[0], b[2]), (a[0], a[2])]
        for folds in sides
        for a, b in zip(folds, folds[1:])
    ]


def draw(width, height, quads, aspects):
    """The surfaces on a transparent ground, one pattern for each quad; an aspect below 1 narrows its pattern."""
    out = np.zeros((height, width, 4))
    for quad, pattern, aspect in zip(quads, PATTERNS, aspects):
        left = max(0, quad[0][0])
        right = min(width, quad[1][0] + 1)
        x, y = np.meshgrid(
            (np.arange((right - left) * SAMPLES) + 0.5) / SAMPLES + left,
            (np.arange(height * SAMPLES) + 0.5) / SAMPLES,
        )
        h = homography(quad)
        w = h[2, 0] * x + h[2, 1] * y + 1
        u = (h[0, 0] * x + h[0, 1] * y + h[0, 2]) / w
        v = (h[1, 0] * x + h[1, 1] * y + h[1, 2]) / w
        inside = ((u >= 0) & (u <= 1) & (v >= 0) & (v <= 1)).astype(float)
        colour = pattern((u * 2 - 1) * aspect, v * 2 - 1) * inside[..., None]
        fine = np.dstack([colour, inside * 255])
        out[:, left:right] += fine.reshape(height, SAMPLES, right - left, SAMPLES, 4).mean((1, 3))
    alpha = out[..., 3:] / 255
    out[..., :3] = np.divide(out[..., :3], alpha, out=np.zeros_like(out[..., :3]), where=alpha > 0)
    return Image.fromarray(np.clip(out, 0, 255).round().astype("uint8"))


def main():
    quads = quads_of(LEFT, RIGHT)
    BUILD.mkdir(exist_ok=True)
    draw(WIDTH, HEIGHT, quads, [1.0, 0.75, 0.72, 0.72, 0.75, 1.0]).save(BUILD / "surfaces.png")
    (BUILD / "quads.js").write_text("const QUADS = " + json.dumps(quads) + ";\n")


if __name__ == "__main__":
    main()
