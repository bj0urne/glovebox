#!/usr/bin/env python3
"""Makes the display font: Doto Bold (OFL) with every round dot replaced by a
smaller square dot on the same grid, so the display reads as a square-dot matrix
with clear gaps between the dots, even at small sizes.

Needs fontTools. Reads ui/fonts/Doto-Bold.ttf (already renamed "Glovebox Dots"),
writes ui/fonts/GloveboxDots-Square.ttf.
"""
import os
from fontTools.ttLib import TTFont
from fontTools.ttLib.tables._g_l_y_f import GlyphCoordinates

HERE = os.path.dirname(os.path.abspath(__file__))
SRC = os.path.join(HERE, "..", "ui", "fonts", "Doto-Bold.ttf")
DST = os.path.join(HERE, "..", "ui", "fonts", "GloveboxDots-Square.ttf")
SIDE = 66          # square dot size in font units; the grid pitch is 100

f = TTFont(SRC)
glyf = f["glyf"]
changed = kept = 0
for name in f.getGlyphOrder():
    g = glyf[name]
    if g.isComposite() or g.numberOfContours <= 0:
        continue
    coords, ends, _ = g.getCoordinates(glyf)
    pts, new_ends, start = [], [], 0
    for e in ends:
        c = coords[start:e + 1]
        start = e + 1
        xs, ys = [p[0] for p in c], [p[1] for p in c]
        w, h = max(xs) - min(xs), max(ys) - min(ys)
        if 50 <= w <= 100 and 50 <= h <= 100 and abs(w - h) < 6:   # a dot
            cx, cy = (min(xs) + max(xs)) / 2, (min(ys) + max(ys)) / 2
            a = SIDE / 2
            # clockwise, like TrueType outer contours
            pts += [(round(cx - a), round(cy - a)), (round(cx - a), round(cy + a)),
                    (round(cx + a), round(cy + a)), (round(cx + a), round(cy - a))]
            changed += 1
        else:
            pts += [tuple(p) for p in c]
            kept += 1
        new_ends.append(len(pts) - 1)
    g.coordinates = GlyphCoordinates(pts)
    g.endPtsOfContours = new_ends
    g.flags = bytearray([1] * len(pts))
    g.program = None if not hasattr(g, "program") else g.program
    g.recalcBounds(glyf)
f.save(DST)
print(f"{changed} dots made square, {kept} other contours kept -> {os.path.relpath(DST)}")
