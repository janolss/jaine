#!/usr/bin/env python3
"""Draws the JAIne icons: a stylised J with an AI spark.

Writes app.png (1024, for `tauri icon`) and tray.png (monochrome template).
Run: python3 icon-src/make_icons.py  (needs Pillow)
"""
import math
from pathlib import Path
from PIL import Image, ImageDraw

OUT = Path(__file__).resolve().parent
S = 4  # supersampling


def stroke(draw, points, width, fill):
    r = width / 2
    for (x0, y0), (x1, y1) in zip(points, points[1:]):
        steps = max(1, int(math.hypot(x1 - x0, y1 - y0) / 2))
        for i in range(steps + 1):
            t = i / steps
            x, y = x0 + (x1 - x0) * t, y0 + (y1 - y0) * t
            draw.ellipse([x - r, y - r, x + r, y + r], fill=fill)


def j_path():
    pts = [(395, 250), (625, 250), (625, 640)]
    pts += [(450 + 175 * math.cos(a), 640 + 175 * math.sin(a))
            for a in [i * math.pi * 0.86 / 40 for i in range(41)]]
    return pts


def sparkle(cx, cy, r, inner=0.26):
    pts = []
    for i in range(8):
        a = i * math.pi / 4 - math.pi / 2
        d = r if i % 2 == 0 else r * inner
        pts.append((cx + d * math.cos(a), cy + d * math.sin(a)))
    return pts


def glyph(draw, fill, width, spark_scale=1.0):
    stroke(draw, j_path(), width, fill)
    draw.polygon(sparkle(405, 470, 115 * spark_scale), fill=fill)


def app(size=1024):
    big = size * S
    k = big / 1024
    img = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    # Vertical gradient clipped to a rounded square (macOS icon grid: 824 of 1024).
    grad = Image.new("RGBA", (big, big))
    gd = ImageDraw.Draw(grad)
    top, bottom = (104, 92, 255), (36, 38, 150)
    for y in range(big):
        t = y / big
        gd.line([(0, y), (big, y)], fill=tuple(int(a + (b - a) * t) for a, b in zip(top, bottom)) + (255,))
    mask = Image.new("L", (big, big), 0)
    inset = 100 * k
    ImageDraw.Draw(mask).rounded_rectangle([inset, inset, big - inset, big - inset], radius=185 * k, fill=255)
    img.paste(grad, (0, 0), mask)
    layer = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)
    scaled = lambda pts: [(x * k, y * k) for x, y in pts]
    stroke(d, scaled(j_path()), 112 * k, (255, 255, 255, 255))
    d.polygon(scaled(sparkle(405, 470, 115)), fill=(255, 214, 102, 255))
    img.alpha_composite(layer)
    return img.resize((size, size), Image.LANCZOS)


def tray(size=88):
    big = size * S
    layer = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)
    # Centre the glyph (about x 215-685, y 190-875) on a square canvas.
    x0, y0, w = 100, 175, 710
    k = big / w
    scaled = lambda pts: [((x - x0) * k, (y - y0) * k) for x, y in pts]
    stroke(d, scaled(j_path()), 135 * k, (0, 0, 0, 255))
    d.polygon(scaled(sparkle(385, 455, 125, 0.3)), fill=(0, 0, 0, 255))
    return layer.resize((size, size), Image.LANCZOS)


if __name__ == "__main__":
    app().save(OUT / "app.png")
    tray().save(OUT / "tray.png")
    # A preview of both on light and dark backgrounds.
    sheet = Image.new("RGBA", (900, 300), (240, 240, 244, 255))
    sheet.alpha_composite(app(256), (20, 20))
    for i, bg in enumerate([(236, 236, 240, 255), (40, 40, 44, 255)]):
        tile = Image.new("RGBA", (200, 260), bg)
        glyph_img = tray(88)
        if bg[0] < 100:
            glyph_img = Image.composite(Image.new("RGBA", glyph_img.size, (255, 255, 255, 255)), glyph_img, glyph_img.split()[3])
        tile.alpha_composite(glyph_img, (56, 20))
        small = tray(22) if bg[0] > 100 else glyph_img.resize((22, 22), Image.LANCZOS)
        tile.alpha_composite(small, (89, 150))
        sheet.alpha_composite(tile, (320 + i * 220, 20))
    sheet.save(OUT / "preview.png")
