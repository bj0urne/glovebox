#!/usr/bin/env python3
"""Makes the display font, ui/fonts/GloveboxDots-Square.ttf: a square-dot matrix with
clear gaps between the dots, for every script, all on one dot grid.

  - Latin, digits, punctuation: Doto Bold (ui/fonts/Doto-Bold.ttf, already renamed
    "Glovebox Dots") with every round dot replaced by a smaller square one.
  - Everything Doto lacks comes from bitmap fonts, one square dot per pixel, first match wins:
      1. Fusion Pixel 10px (kana, kanji/hanzi, hangul, Cyrillic, Greek, more Latin)
      2. Fusion Pixel 12px (rarer kanji/hanzi)
      3. GNU Unifont + Unifont Upper (Arabic, Hebrew, Thai, Indic..., symbols, emoji)
    Cyrillic and Greek letters that look like a Latin one use Doto's.

So the whole display text is one font and never falls back to a smooth system font.

Needs fontTools and brotli, and the bitmap fonts, which aren't in the repository
(all SIL OFL 1.1, see ui/fonts/OFL-*.txt):
    npm pack @fontsource/fusion-pixel-10px-proportional-jp@6.0.2
    npm pack @fontsource/fusion-pixel-12px-proportional-jp@6.0.2
    apt install fonts-unifont          (15.1.01)
Unpack the two npm packages, then:
    make_square_dots.py <fusion 10px dir> <fusion 12px dir> <dir with unifont.otf>
"""
import glob
import os
import sys
import unicodedata
from collections import Counter, defaultdict

from fontTools.feaLib.builder import addOpenTypeFeaturesFromString
from fontTools.pens.recordingPen import DecomposingRecordingPen
from fontTools.ttLib import TTFont, newTable
from fontTools.ttLib.tables._c_m_a_p import CmapSubtable
from fontTools.ttLib.tables._g_l_y_f import Glyph, GlyphComponent, GlyphCoordinates
from fontTools.ttLib.tables.ttProgram import Program

HERE = os.path.dirname(os.path.abspath(__file__))
SRC = os.path.join(HERE, "..", "ui", "fonts", "Doto-Bold.ttf")
DST = os.path.join(HERE, "..", "ui", "fonts", "GloveboxDots-Square.ttf")
PITCH = 100        # the dot grid, in font units (1000 per em)
SIDE = 66          # square dot size
OFF = 18           # where Doto's first dot starts in its grid cell
TILE_W, TILE_H = 5, 2   # added glyphs are composites of small dot patterns (keeps the file small)

if len(sys.argv) != 4:
    sys.exit(__doc__)
FUSION10, FUSION12, UNIFONT = sys.argv[1:]


def square(x, y):
    """A dot's corners, clockwise like TrueType outer contours."""
    return [(x, y), (x, y + SIDE), (x + SIDE, y + SIDE), (x + SIDE, y)]


# ---- Doto: round dots -> square dots
f = TTFont(SRC)
glyf, hmtx = f["glyf"], f["hmtx"]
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
            pts += square(round(cx - SIDE / 2), round(cy - SIDE / 2))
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
print(f"{changed} dots made square, {kept} other contours kept")


# ---- the bitmap fonts: outline -> set of (column, row) pixels, row 0 on the baseline
def pixels(glyph_set, name, unit):
    pen = DecomposingRecordingPen(glyph_set)
    glyph_set[name].draw(pen)
    edges, first, cur = [], None, None          # vertical edges: x, y0, y1, direction

    def line(a, b):
        if a[0] == b[0] and a[1] != b[1]:
            edges.append((a[0], min(a[1], b[1]), max(a[1], b[1]), 1 if b[1] > a[1] else -1))
        elif a[1] != b[1]:
            raise ValueError(f"{name}: not a pixel outline")
    for op, args in pen.value:
        if op == "moveTo":
            first = cur = args[0]
        elif op == "lineTo":
            line(cur, args[0])
            cur = args[0]
        elif op in ("closePath", "endPath"):
            line(cur, first)
        else:
            raise ValueError(f"{name}: curve in a pixel font")
    if not edges:
        return frozenset()
    out = set()
    for r in range(int(min(e[1] for e in edges) // unit), int(-(-max(e[2] for e in edges) // unit))):
        cy, wind, prev = (r + 0.5) * unit, 0, 0
        for x, d in sorted((x, d) for x, a, b, d in edges if a < cy < b):
            if wind:
                out.update((c, r) for c in range(round(prev / unit), round(x / unit)))
            wind, prev = wind + d, x
    return frozenset(out)


def wanted(cp):
    cat = unicodedata.category(chr(cp))
    return cat not in ("Cc", "Cs", "Co", "Cn")   # no control codes, private use, unassigned


have = dict(f.getBestCmap())
new = {}                                          # code point -> (pixels, advance in dots)


def take(path, unit, shift=None):
    font = TTFont(path)
    gs, n = font.getGlyphSet(), 0
    todo = {cp: name for cp, name in font.getBestCmap().items()
            if wanted(cp) and cp not in have and cp not in new}
    got = {cp: (pixels(gs, name, unit), round(font["hmtx"][name][0] / unit))
           for cp, name in todo.items()}
    down = shift(got) if shift else {}
    for cp, (px, adv) in got.items():
        d = down.get(cp, 0)
        new[cp] = (frozenset((c, r - d) for c, r in px), adv)
        n += 1
    print(f"{n:6} from {os.path.basename(path)}")


def script(cp):
    return unicodedata.name(chr(cp), "?").split()[0]


def onto_baseline(got):
    """Unifont centres many scripts (the Indic ones above all) in its 16-pixel cell, one or two
    pixels above the baseline. The display's line is 12 dots high, so set those on the baseline."""
    low = defaultdict(Counter)
    for cp, (px, _) in got.items():
        if px and unicodedata.category(chr(cp)) == "Lo":
            low[script(cp)][min(r for _, r in px)] += 1
    lift = {}
    for s, c in low.items():
        row, n = c.most_common(1)[0]
        if 1 <= row <= 3 and n > sum(c.values()) * 0.4 and s not in ("ARABIC", "SYRIAC"):
            lift[s] = row
    return {cp: lift[script(cp)] for cp in got if script(cp) in lift}


# Unifont draws these scripts' vowel signs and marks over a 16-pixel letter cell, in the order they
# are typed. Text shaping moves some of them in front of their letter, so they'd land on the wrong
# one. Here letters and spacing signs get their own width instead, and the marks above and below
# are centred on the letter by the font ("mark" feature, further down).
CELL16 = {"DEVANAGARI", "BENGALI", "GURMUKHI", "GUJARATI", "ORIYA", "TAMIL", "TELUGU", "KANNADA",
          "MALAYALAM", "SINHALA", "MYANMAR", "KHMER", "TIBETAN", "BALINESE", "JAVANESE", "SUNDANESE"}
HEADLINE = {"DEVANAGARI", "BENGALI", "GURMUKHI"}      # letters hang from one line: no gap between them
bases, floating = {}, {}                              # code point -> column to centre marks on


def own_widths():
    for cp, (px, adv) in list(new.items()):
        s, cat = script(cp), unicodedata.category(chr(cp))
        if s not in CELL16 or not px or cat not in ("Lo", "Mc", "Mn", "Nd"):
            continue
        if cp in (0x17BE, 0x17BF, 0x17C0, 0x17C4, 0x17C5):
            # Khmer vowels written around the letter: shaping adds the left half (U+17C1) itself
            px = frozenset((c, r) for c, r in px if c >= -8)
        if cat == "Mn":
            floating[cp] = (min(c for c, _ in px) + max(c for c, _ in px) + 1) / 2
            continue
        # the hook of a sign like Hindi's short i reaches over the letter beside it: it takes no width
        body = [c for c, r in px if r <= 9] if cat == "Mc" else [c for c, _ in px]
        body = body or [c for c, _ in px]
        c0, c1 = min(body), max(body)
        new[cp] = (frozenset((c - c0, r) for c, r in px), c1 - c0 + (1 if s in HEADLINE else 2))
        bases[cp] = (c1 - c0 + 1) / 2


# Cyrillic and Greek letters drawn the same as a Latin one: Doto's, so words look of a piece
LOOKALIKE = dict(zip("АВЕЅІЈКМНОРСТХаеѕіјорсхуԛԝ" "ΑΒΕΖΗΙΚΜΝΟΡΤΥΧο" "ЁЇёї" "ΪΫ",
                     "ABESIJKMHOPCTXaesijopcxyqw" "ABEZHIKMNOPTYXo" "ËÏëï" "ÏŸ"))
for ch, latin in LOOKALIKE.items():
    if ord(latin) in have:
        have[ord(ch)] = have[ord(latin)]

for p in sorted(glob.glob(os.path.join(FUSION10, "**", "*.woff2"), recursive=True)):
    take(p, 100)
for p in sorted(glob.glob(os.path.join(FUSION12, "**", "*.woff2"), recursive=True)):
    take(p, 100)
take(os.path.join(UNIFONT, "unifont.otf"), 4, onto_baseline)
own_widths()


# Unifont Upper: emoji and musical/letterlike symbols; its historic scripts would not fit in one font
_emoji = lambda cp: 0x1D400 <= cp <= 0x1D7FF or 0x1F000 <= cp <= 0x1FAFF
_wanted, wanted = wanted, lambda cp: _emoji(cp) and _wanted(cp)
take(os.path.join(UNIFONT, "unifont_upper.otf"), 4)

# ---- add them, as composites of dot tiles
order = f.getGlyphOrder()[:]
tiles = {}


def simple(pts):
    g = Glyph()
    g.numberOfContours = len(pts) // 4
    g.coordinates = GlyphCoordinates(pts)
    g.endPtsOfContours = list(range(3, len(pts), 4))
    g.flags = bytearray([1] * len(pts))
    g.program = Program()
    g.program.fromBytecode(b"")
    return g


def tile(pattern):
    if pattern not in tiles:
        name = f"dots{len(tiles)}"
        g = simple([p for c, r in sorted(pattern) for p in square(OFF + PITCH * c, OFF + PITCH * r)])
        glyf.glyphs[name] = g
        g.recalcBounds(glyf)
        hmtx.metrics[name] = (0, g.xMin)
        order.append(name)
        tiles[pattern] = name
    return tiles[pattern]


by_shape, cmap = {}, have
for cp, (px, adv) in sorted(new.items()):
    # characters that look the same share a glyph, except Arabic letters: each has its own joined forms
    key = (px, adv, cp if script(cp) == "ARABIC" else 0)
    if key not in by_shape:
        name = f"u{cp:04X}"
        g = Glyph()
        if px:
            c0, r0 = min(c for c, _ in px), min(r for _, r in px)
            cells = defaultdict(set)
            for c, r in px:
                tc, tr = (c - c0) // TILE_W, (r - r0) // TILE_H
                cells[tc, tr].add((c - c0 - tc * TILE_W, r - r0 - tr * TILE_H))
            g.numberOfContours = -1
            g.components = []
            for (tc, tr), pat in sorted(cells.items()):
                comp = GlyphComponent()
                comp.glyphName = tile(frozenset(pat))
                comp.x = PITCH * (c0 + tc * TILE_W)
                comp.y = PITCH * (r0 + tr * TILE_H)
                comp.flags = 0x4                      # round to grid, like any plain component
                g.components.append(comp)
        else:
            g.numberOfContours = 0
        glyf.glyphs[name] = g
        if px:
            g.recalcBounds(glyf)
        hmtx.metrics[name] = (adv * PITCH, g.xMin if px else 0)
        order.append(name)
        by_shape[key] = name
    cmap[cp] = by_shape[key]
if len(order) > 65535:
    sys.exit(f"{len(order)} glyphs: more than one font can hold")

f.setGlyphOrder(order)
glyf.glyphOrder = order
f["maxp"].numGlyphs = len(order)
f["cmap"].tables = []
for fmt, enc, table in ((4, 1, {k: v for k, v in cmap.items() if k < 0x10000}), (12, 10, cmap)):
    t = CmapSubtable.newSubtable(fmt)
    t.platformID, t.platEncID, t.language, t.cmap = 3, enc, 0, table
    f["cmap"].tables.append(t)
f["post"] = newTable("post")                      # no glyph names: they'd add half a megabyte
f["post"].formatType = 3.0
for k in ("italicAngle", "underlinePosition", "underlineThickness", "isFixedPitch",
          "minMemType42", "maxMemType42", "minMemType1", "maxMemType1"):
    setattr(f["post"], k, 0)
if "GDEF" in f:
    del f["GDEF"]                                 # it only knew Doto's own accents

# ---- Arabic letters join: point the shaper at the initial / medial / final forms
forms = defaultdict(list)
for cp in list(range(0xFB50, 0xFE00)) + list(range(0xFE70, 0xFEFD)):
    d = unicodedata.decomposition(chr(cp)).split()
    if cp not in cmap or not d or d[0] not in ("<initial>", "<medial>", "<final>"):
        continue
    src = [int(x, 16) for x in d[1:]]
    if any(s not in cmap for s in src):
        continue
    kind = {"<initial>": "init", "<medial>": "medi", "<final>": "fina"}[d[0]]
    if len(src) == 1:
        forms[kind].append((cmap[src[0]], cmap[cp]))
finals = dict(forms["fina"])
starts, middles = dict(forms["init"]), dict(forms["medi"])
fea = ["languagesystem DFLT dflt;", "languagesystem arab dflt;"]
for kind in ("init", "medi", "fina"):
    fea.append(f"feature {kind} {{ script arab;")
    fea += [f"  sub {a} by {b};" for a, b in sorted(set(forms[kind])) if a != b]
    fea.append(f"}} {kind};")
lam = cmap[0x644]
fea.append("feature rlig { script arab; lookupflag IgnoreMarks;")
for alef in (0x622, 0x623, 0x625, 0x627):         # lam + alef is always one sign
    end = finals.get(cmap[alef], cmap[alef])
    iso = {0x622: 0xFEF5, 0x623: 0xFEF7, 0x625: 0xFEF9, 0x627: 0xFEFB}[alef]
    fea.append(f"  sub {starts[lam]} {end} by {cmap[iso]};")
    fea.append(f"  sub {middles[lam]} {end} by {cmap[iso + 1]};")
fea.append("} rlig;")
marks = sorted({cmap[cp] for cp in cmap if unicodedata.category(chr(cp)) in ("Mn", "Me")
                and cp in new and new[cp][1] == 0})
# whole columns, so the marks stay on the dot grid
for g_, x in sorted({cmap[cp]: int(x) for cp, x in floating.items()}.items()):
    fea.append(f"markClass {g_} <anchor {x * PITCH} 0> @FLOAT;")
fea.append("feature mark {")
for g_, x in sorted({cmap[cp]: int(x) for cp, x in bases.items()}.items()):
    fea.append(f"  pos base {g_} <anchor {x * PITCH} 0> mark @FLOAT;")
fea.append("} mark;")
fea.append("table GDEF { GlyphClassDef , , [" + " ".join(marks) + "], ; } GDEF;")
addOpenTypeFeaturesFromString(f, "\n".join(fea))

f.save(DST)
print(f"{len(cmap)} characters, {len(order)} glyphs ({len(tiles)} dot tiles), "
      f"{os.path.getsize(DST) / 1e6:.1f} MB -> {os.path.relpath(DST)}")
