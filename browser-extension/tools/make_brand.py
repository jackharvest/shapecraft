"""Makes the extension's brand pieces from the app's and the website's own:

- brand.js: the "ShapeCraft" wordmark as outlines (Inter Bold, tracking -0.035em, as on the website and in the ads),
  and the Shape Warehouse icon exactly as the app draws it (crates/ui-egui/src/icons.rs, Icon::Warehouse).
- icons/*.png: the toolbar icon, that same warehouse in the app's dark icon cell.

Run: python3 tools/make_brand.py /path/to/Inter-Bold.otf   (needs fontTools and Pillow)
Outlines, not a font file: pages show the wordmark the same everywhere and load nothing.
"""
import json
import sys
from pathlib import Path

from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont
from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent.parent
TRACK = -0.035  # em, the website's .wm letter-spacing

# ——— The app's Shape Warehouse icon (24-unit square), dark theme colours (theme/mod.rs) ———
ICON = 0xE0E0E0           # Tokens::icon
GREY = tuple(int(c * 0.62) for c in (0xE0, 0xE0, 0xE0))  # two_tone(): the thin lines
CELL = 0x323232           # Tokens::button: the icon cell, and the box's cut lines (gap())
CX, CY, R = 12.0, 17.4, 2.75
H = R * 0.5
WAREHOUSE = {
    "thin": 1.5,  # the walls, door and ground, in grey
    "lines": [
        [(3.5, 20.5), (3.5, 10.2), (12.0, 4.5), (20.5, 10.2), (20.5, 20.5)],
        [(2.5, 20.5), (21.5, 20.5)],
        [(7.2, 20.5), (7.2, 11.8), (16.8, 11.8), (16.8, 20.5)],
        [(7.2, 13.9), (16.8, 13.9)],
    ],
    "box": [(CX, CY - R), (CX + R * 0.87, CY - H), (CX + R * 0.87, CY + H), (CX, CY + R), (CX - R * 0.87, CY + H),
            (CX - R * 0.87, CY - H)],
    "cut": 0.9,
    "cuts": [[(CX - R * 0.87, CY - H), (CX, CY), (CX + R * 0.87, CY - H)], [(CX, CY), (CX, CY + R)]],
}


def hexc(v):
    return "#%06x" % v if isinstance(v, int) else "#%02x%02x%02x" % v


# ——— Kerning from the font's own GPOS pair tables ———

def pair_kern(font, left, right):
    gpos = font["GPOS"].table
    for lookup in gpos.LookupList.Lookup:
        for sub in lookup.SubTable:
            if lookup.LookupType == 9:
                sub = sub.ExtSubTable
            if getattr(sub, "LookupType", lookup.LookupType) != 2 or left not in sub.Coverage.glyphs:
                continue
            if sub.Format == 1:
                for rec in sub.PairSet[sub.Coverage.glyphs.index(left)].PairValueRecord:
                    if rec.SecondGlyph == right:
                        return getattr(rec.Value1, "XAdvance", 0) or 0
            else:
                c1 = sub.ClassDef1.classDefs.get(left, 0)
                c2 = sub.ClassDef2.classDefs.get(right, 0)
                v = sub.Class1Record[c1].Class2Record[c2].Value1
                if v is not None and getattr(v, "XAdvance", 0):
                    return v.XAdvance
    return 0


def wordmark(path):
    font = TTFont(path)
    upm = font["head"].unitsPerEm
    cmap = font.getBestCmap()
    gs = font.getGlyphSet()
    hmtx = font["hmtx"]
    track = TRACK * upm
    parts, x, prev = {}, 0.0, None
    bounds = BoundsPen(gs)
    for word in ("Shape", "Craft"):
        pen = SVGPathPen(gs)
        for ch in word:
            g = cmap[ord(ch)]
            if prev:
                x += pair_kern(font, prev, g)
            # y flipped: font units go up, SVG goes down.
            gs[g].draw(TransformPen(pen, (1, 0, 0, -1, x, 0)))
            gs[g].draw(TransformPen(bounds, (1, 0, 0, -1, x, 0)))
            x += hmtx[g][0] + track
            prev = g
        parts[word.lower()] = pen.getCommands()
    x0, y0, x1, y1 = bounds.bounds
    return {"upm": upm, "box": [round(x0), round(y0), round(x1 - x0), round(y1 - y0)], **parts}


def toolbar_icons():
    s = 1024
    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    d.rounded_rectangle((0, 0, s - 1, s - 1), radius=s * 0.22, fill=hexc(CELL))
    pad = 0.08  # the cell is all icon at toolbar sizes
    k = s * (1 - 2 * pad) / 24
    p = lambda x, y: (s * pad + x * k, s * pad + y * k)
    for line in WAREHOUSE["lines"]:
        d.line([p(*q) for q in line], fill=GREY, width=round(WAREHOUSE["thin"] * k), joint="curve")
    d.polygon([p(*q) for q in WAREHOUSE["box"]], fill=hexc(ICON))
    for line in WAREHOUSE["cuts"]:
        d.line([p(*q) for q in line], fill=hexc(CELL), width=round(WAREHOUSE["cut"] * k))
    out = HERE / "icons"
    out.mkdir(exist_ok=True)
    for size in (16, 32, 48, 128):
        img.resize((size, size), Image.LANCZOS).save(out / f"{size}.png", optimize=True)


def main():
    if len(sys.argv) != 2:
        sys.exit("usage: make_brand.py /path/to/Inter-Bold.otf")
    brand = {
        "wordmark": wordmark(sys.argv[1]),
        "gradient": ["#5b86ff", "#1d4fff", "#7a5bff"],  # the website's .grad on "Craft"
        "warehouse": {**WAREHOUSE, "ink": hexc(ICON), "grey": hexc(GREY), "cell": hexc(CELL)},
    }
    js = ("// Made by tools/make_brand.py: the wordmark's outlines (Inter Bold, SIL Open Font License 1.1) and the app's\n"
          "// Shape Warehouse icon. Don't edit by hand.\n"
          '"use strict";\nglobalThis.SC_BRAND = ' + json.dumps(brand, separators=(",", ":")) + ";\n")
    (HERE / "brand.js").write_text(js)
    toolbar_icons()
    print("brand.js", len(js), "bytes; icons made")


main()
