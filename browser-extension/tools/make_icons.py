"""Draws the extension's toolbar icons (icons/*.png): ShapeCraft's warehouse with its blue cube, the same shape
content.js draws as SVG. Run: python3 tools/make_icons.py (needs Pillow). Drawn in code; no outside artwork."""
from pathlib import Path
from PIL import Image, ImageDraw

S = 1024  # drawn big, then scaled down for smooth edges
OUT = Path(__file__).resolve().parent.parent / "icons"


def p(x, y, pad=0.16):
    # 24-unit artwork into the square, leaving a margin.
    k = S * (1 - 2 * pad) / 24
    return (S * pad + x * k, S * pad + y * k)


img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
d.rounded_rectangle((0, 0, S - 1, S - 1), radius=S * 0.22, fill=(28, 28, 30, 255))
house = [p(3, 10.5), p(12, 4), p(21, 10.5), p(21, 20), p(17.8, 20), p(17.8, 12.8), p(6.2, 12.8), p(6.2, 20), p(3, 20)]
w = int(S * 0.68 / 24 * 1.8)
d.line(house + [house[0]], fill=(255, 255, 255, 255), width=w, joint="curve")
d.polygon([p(12, 12.2), p(15.3, 14), p(15.3, 17.7), p(12, 19.5), p(8.7, 17.7), p(8.7, 14)], fill=(61, 123, 255, 255))
d.polygon([p(12, 15.8), p(12, 19.5), p(15.3, 17.7), p(15.3, 14)], fill=(42, 95, 214, 255))
d.polygon([p(12, 12.2), p(15.3, 14), p(12, 15.8), p(8.7, 14)], fill=(120, 165, 255, 255))
OUT.mkdir(exist_ok=True)
for size in (16, 32, 48, 128):
    img.resize((size, size), Image.LANCZOS).save(OUT / f"{size}.png", optimize=True)
