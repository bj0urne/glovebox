#!/usr/bin/env python3
"""Draws Glovebox's app icon in the spirit of a classic glass-and-metal macOS icon:
a brushed-metal macOS-shaped squircle, a glossy black bezel, and a convex glass
display showing a dot-matrix play button.

The bezel and the screen are scaled copies of the outer macOS shape (same
superellipse, smaller), so their corners keep the same proportions as the icon's
own corners instead of getting tighter the further in they sit.

Needs Pillow, numpy and scipy. Writes:
  packaging/glovebox.png      1024x1024 (macOS .icns source, Apple icon grid)
  packaging/glovebox-512.png  512x512 (Linux)
  packaging/glovebox.ico      16-256 px (Windows)
  packaging/icons/*.png       16-64 px (Linux icon theme, small macOS sizes)
  ui/icons/app.png          256x256 (Linux window icon)
  ui/icons/app-*.png        16-48 px (the icon in Glovebox's top row)
"""
import os
import numpy as np
from PIL import Image, ImageChops, ImageDraw, ImageFilter
from scipy import ndimage

HERE = os.path.dirname(os.path.abspath(__file__))
S = 2                      # supersampling factor
N = 1024 * S
yy, xx = np.mgrid[0:N, 0:N].astype(np.float32)
C = N / 2
EXP = 5.0                  # superellipse exponent of the macOS shape


def L(a):
    return Image.fromarray(np.clip(a * 255, 0, 255).astype(np.uint8), "L")


def rgb(a):
    return Image.fromarray(np.clip(a, 0, 255).astype(np.uint8), "RGB")


def vgrad(top, bottom, y0=0, y1=N):
    t = np.clip((yy - y0) / (y1 - y0), 0, 1)[..., None]
    return np.array(top, np.float32) + (np.array(bottom, np.float32) - np.array(top, np.float32)) * t


def shape(half):
    """macOS squircle of the given half-size, centred. Returns (soft mask, signed
    distance to its outline in px, inside positive)."""
    hard = (np.abs((xx - C) / half) ** EXP + np.abs((yy - C) / half) ** EXP) <= 1.0
    d_in = ndimage.distance_transform_edt(hard)
    d_out = ndimage.distance_transform_edt(~hard)
    sd = np.where(hard, d_in - 0.5, 0.5 - d_out).astype(np.float32)
    return np.clip(sd + 0.5, 0, 1), sd


def band(d, a, b, soft=1.0):
    """1 where a <= d < b, soft-edged."""
    return np.clip((d - a) / soft + 0.5, 0, 1) * np.clip((b - d) / soft + 0.5, 0, 1)


def draw(half, metal_w, bezel_w):
    """The whole icon at N x N. half: half the body's width; metal_w and bezel_w: ring
    widths along the sides (all in 1/1024 of the canvas)."""
    HALF, METAL, BEZEL = half * S, metal_w * S, bezel_w * S
    rng = np.random.default_rng(11)

    body, d_body = shape(HALF)
    bez, d_bez = shape(HALF - METAL)
    scr, d_scr = shape(HALF - METAL - BEZEL)
    top_scr = C - (HALF - METAL - BEZEL)
    bot_scr = C + (HALF - METAL - BEZEL)

    img = Image.new("RGBA", (N, N), (0, 0, 0, 0))

    # --- brushed aluminium
    metal = vgrad((222, 225, 230), (118, 122, 129), C - HALF, C + HALF)
    streaks = rng.normal(0, 1, (N, N // 6)).astype(np.float32)
    streaks = np.array(Image.fromarray(streaks).resize((N, N), Image.BILINEAR))
    k = np.ones(70 * S) / (70 * S)
    streaks = np.apply_along_axis(lambda row: np.convolve(row, k, "same"), 1, streaks)
    streaks /= streaks.std() + 1e-6
    metal += streaks[..., None] * 6
    metal += (np.exp(-(((xx - yy) / N + 0.2) ** 2) / 0.015) * 24)[..., None]    # diagonal sheen
    img.paste(rgb(metal), (0, 0), L(body))
    # rounded edge: bright rim on top, darker toward the bottom, a hairline outline
    lit = vgrad((255, 255, 255), (80, 82, 86), C - HALF, C + HALF)
    img.paste(rgb(lit), (0, 0), L(band(d_body, 0, 5 * S, 1.5) * 0.75))
    img.paste((28, 30, 34), (0, 0), L(band(d_body, -1, 1.2 * S, 1.0) * 0.7))
    # the metal rolls over into the bezel: shade just outside the bezel
    img.paste((40, 42, 46), (0, 0), L(np.clip(1 + d_bez / (8 * S), 0, 1) * (1 - bez) * body * 0.55))

    # --- glossy black bezel
    bz = vgrad((30, 31, 34), (8, 8, 10), top_scr - BEZEL, bot_scr + BEZEL)
    img.paste(rgb(bz), (0, 0), L(bez))
    # bezel's top-edge highlight (rounded lip) and its inner edge catching light at the bottom
    img.paste((150, 152, 158), (0, 0), L(band(d_bez, 0, 3 * S, 1.2) * np.clip((C - yy) / HALF, 0, 1) * 0.45))
    img.paste((90, 96, 104), (0, 0), L(band(d_scr, -3 * S, 0, 1.2) * np.clip((yy - C) / HALF, 0, 1) * 0.6))

    # --- the display glass (convex): brighter in the middle, darker toward the edges
    glass = vgrad((10, 34, 30), (2, 9, 8), top_scr, bot_scr)
    rr = np.clip((np.abs((xx - C) / (HALF - METAL - BEZEL)) ** 4 + np.abs((yy - C) / (HALF - METAL - BEZEL)) ** 4), 0, 1)
    glass *= (1.15 - 0.55 * rr)[..., None]
    glass *= (1 - 0.5 * np.exp(-np.maximum(d_scr, 0) / (22 * S)))[..., None]  # inner shadow at the rim
    img.paste(rgb(glass), (0, 0), L(scr))

    # --- dot matrix
    LIT = (92, 242, 214)
    pitch, rad = 44 * S, 14.5 * S
    lengths = {0: 9, 1: 7, 2: 6, 3: 4, 4: 2, 5: 1}     # play triangle rows
    c0 = -3
    lit_m = Image.new("L", (N, N), 0)
    ghost_m = Image.new("L", (N, N), 0)
    dl, dg = ImageDraw.Draw(lit_m), ImageDraw.Draw(ghost_m)
    for j in range(-9, 10):
        for i in range(-9, 10):
            x, y = C + i * pitch, C + j * pitch
            if not (0 <= x < N and 0 <= y < N) or d_scr[int(y), int(x)] < rad + 12 * S:
                continue
            on = c0 <= i < c0 + lengths.get(abs(j), 0)
            (dl if on else dg).ellipse([x - rad, y - rad, x + rad, y + rad], fill=255)

    screen_L = L(scr)
    g = Image.new("RGBA", (N, N), LIT + (0,))
    g.putalpha(ImageChops.multiply(ghost_m.point(lambda a: int(a * 0.09)), screen_L))
    img = Image.alpha_composite(img, g)
    for blur, strength in ((64 * S, 0.6), (20 * S, 0.85)):
        gl = lit_m.filter(ImageFilter.GaussianBlur(blur)).point(lambda a: min(255, int(a * strength * 1.6)))
        layer = Image.new("RGBA", (N, N), LIT + (0,))
        layer.putalpha(ImageChops.multiply(gl, screen_L))
        img = Image.alpha_composite(img, layer)
    core = Image.new("RGBA", (N, N), (196, 255, 242, 0))
    core.putalpha(lit_m)
    img = Image.alpha_composite(img, core)
    rim = Image.new("RGBA", (N, N), LIT + (0,))
    rim.putalpha(ImageChops.subtract(lit_m, lit_m.filter(ImageFilter.MinFilter(11))).point(lambda a: int(a * 0.7)))
    img = Image.alpha_composite(img, rim)

    # scanlines
    sl = np.zeros((N, N), np.float32)
    sl[:: 6 * S, :] = 0.07
    sc = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    sc.putalpha(L(sl * scr))
    img = Image.alpha_composite(img, sc)

    # --- convex glass sheen
    H = bot_scr - top_scr
    # 1) the big curved highlight over the top part of the glass, ending in a soft arc
    ex, ey = (HALF - METAL - BEZEL) * 1.35, H * 0.62
    cy = top_scr - H * 0.16
    inside = ((xx - C) / ex) ** 2 + ((yy - cy) / ey) ** 2
    arc = np.clip((1 - inside) / 0.06, 0, 1)                     # soft lower edge
    fall = np.clip(1 - (yy - top_scr) / (H * 0.5), 0, 1) ** 1.3   # strong at top, fading down
    gloss = arc * (0.05 + 0.20 * fall) * np.clip(d_scr / (5 * S), 0, 1)
    gl_img = Image.new("RGBA", (N, N), (255, 255, 255, 0))
    gl_img.putalpha(L(gloss).filter(ImageFilter.GaussianBlur(2 * S)))
    img = Image.alpha_composite(img, gl_img)
    # 2) a faint glow along the bottom inside edge, light passing through the curved glass
    bottom = np.exp(-np.maximum(d_scr, 0) / (10 * S)) * np.clip((yy - C) / (H / 2), 0, 1) ** 2 * scr
    bl = Image.new("RGBA", (N, N), (150, 255, 235, 0))
    bl.putalpha(L(bottom * 0.22))
    img = Image.alpha_composite(img, bl)
    # 3) a small soft specular spot near the top-left
    spot = np.exp(-(((xx - (C - H * 0.28)) / (H * 0.10)) ** 2 + ((yy - (top_scr + H * 0.10)) / (H * 0.045)) ** 2)) * scr
    sp = Image.new("RGBA", (N, N), (255, 255, 255, 0))
    sp.putalpha(L(spot * 0.22))
    img = Image.alpha_composite(img, sp)

    # --- soft shadow under the icon
    shadow = L(body).filter(ImageFilter.GaussianBlur(20 * S)).point(lambda a: int(a * 0.42))
    sh = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    sh.putalpha(shadow)
    sh = ImageChops.offset(sh, 0, 12 * S)
    return Image.alpha_composite(sh, img)


def small(px):
    """The icon for small sizes, fitted to the pixel grid: a body an even number of px wide
    and rings a whole number of px wide. Plain shrinking leaves the straight sides of the
    metal ring as faint part-pixels while its corners stay bright, so the icon seems to have
    white corners."""
    u = 1024 / px
    half = np.ceil(px * 412 / 1024 - 0.1)
    metal_w = max(1, round(px * 54 / 1024))
    bezel_w = max(1, round(px * 34 / 1024))
    return draw(half * u, metal_w * u, bezel_w * u).resize((px, px), Image.BOX)


# Apple grid: 824px body inside 1024
final = draw(412, 54, 34).resize((1024, 1024), Image.LANCZOS)
final.save(os.path.join(HERE, "glovebox.png"))
final.resize((512, 512), Image.LANCZOS).save(os.path.join(HERE, "glovebox-512.png"))
final.resize((256, 256), Image.LANCZOS).save(os.path.join(HERE, "..", "ui", "icons", "app.png"))

# 16-64 px at every size Windows asks for (100-200% display scaling)
SMALL = [16, 20, 24, 28, 32, 36, 40, 48, 56, 64]
frames = {px: small(px) for px in SMALL}
os.makedirs(os.path.join(HERE, "icons"), exist_ok=True)
for px in (16, 24, 32, 48, 64):            # Linux icon theme, macOS .icns
    frames[px].save(os.path.join(HERE, "icons", f"{px}.png"))
for px in (16, 20, 24, 28, 32, 48):        # Glovebox's own top row (16px, by display scale)
    frames[px].save(os.path.join(HERE, "..", "ui", "icons", f"app-{px}.png"))
large = [final.resize((px, px), Image.LANCZOS) for px in (96, 128, 256)]
every = list(frames.values()) + large
every[-1].save(os.path.join(HERE, "glovebox.ico"), sizes=[f.size for f in every], append_images=every[:-1])
print("icon written")
