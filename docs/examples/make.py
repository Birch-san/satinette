#!/usr/bin/env python3
"""Draw the example designs in this folder. They are original, made for this project, GPL-3.0-or-later like the rest.

    docs/examples/make.py        (needs numpy and Pillow)

The "paintings" and depth maps inside them are computed here too, not photographs or scans.
"""
import base64
import io
import os

import numpy as np
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
HEAD = '''<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:inkstitch="http://inkstitch.org/namespace" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}">
<metadata><inkstitch:inkstitch_svg_version>4</inkstitch:inkstitch_svg_version></metadata>
'''


def write(name, w, h, body):
    with open(os.path.join(HERE, name), "w") as f:
        f.write(HEAD.format(w=w, h=h) + body.strip() + "\n</svg>\n")


def picture(pixels, name, x, y, w, h):
    out = io.BytesIO()
    Image.fromarray(pixels).save(out, "PNG", optimize=True)
    data = base64.b64encode(out.getvalue()).decode()
    return (f'<image id="{name}" x="{x}" y="{y}" width="{w}" height="{h}" preserveAspectRatio="none" style="display:none" '
            f'xlink:href="data:image/png;base64,{data}"/>\n')


def params(**kw):
    return " ".join(f'inkstitch:{k}="{v}"' for k, v in kw.items())


def smooth_noise(h, w, cell, rng):
    """Value noise in 0..1, `cell` pixels per bump."""
    coarse = rng.random((h // cell + 3, w // cell + 3)).astype(np.float32)
    big = Image.fromarray(coarse).resize((w + 2 * cell, h + 2 * cell), Image.BICUBIC)
    return np.clip(np.array(big)[cell:cell + h, cell:cell + w], 0, 1)


# ---- a whale: a watercolour wash sewn in two threads, with a satin edge that shares them
WHALE = ("M 8,36 C 8,20 24,12 42,13 C 58,14 68,24 76,30 C 80,33 84,30 84,25 C 80,22 77,17 78,12 C 84,12 88,15 90,19 "
         "C 92,15 96,12 102,12 C 103,18 100,23 95,25 C 96,40 84,54 62,58 C 34,62 8,56 8,36 Z")


def whale():
    k, w, h = 6, 108, 70  # pixels per mm
    rng = np.random.default_rng(4)
    y, x = np.mgrid[0:h * k, 0:w * k] / k
    # a wash laid from the top: strong along the back, thinning to the belly, with blooms and granulation
    tone = 0.62 - 0.52 * np.clip((y - 12 - 0.12 * np.abs(x - 42)) / 38, 0, 1)
    tone += 0.38 * (smooth_noise(h * k, w * k, 60, rng) - 0.5) + 0.12 * (smooth_noise(h * k, w * k, 9, rng) - 0.5)
    tone = np.clip(tone, 0.04, 1)[..., None]
    paper, pigment = np.array([250, 248, 242.0]), np.array([28, 62, 128.0])
    wash = (paper * (pigment / paper) ** tone).astype(np.uint8)
    # bare paper outside the whale (its outline, drawn roughly as the ellipse-ish body and tail, need not be exact)
    from PIL import ImageDraw
    mask = Image.new("L", (w * k, h * k), 0)
    ImageDraw.Draw(mask).polygon([(px * k, py * k) for px, py in outline(WHALE)], fill=255)
    wash = np.where(np.array(mask)[..., None] > 0, wash, paper.astype(np.uint8)).astype(np.uint8)
    body = picture(wash, "painting", 0, 0, w, h)
    body += (f'<path id="whale" d="{WHALE}" style="fill:#a9cdea;stroke:#1f4583;stroke-width:2.2" '
             + params(fill_method="pooled_edge_fill", pooled_edge_color="#1f4583", pooled_from_image="True", fill_satin_edge="True",
                      fill_satin_edge_two_tone="True") + '/>\n')
    body += '<path id="cheek" d="M 20,42 a 3.6,2.3 0 1 0 7.2,0 a 3.6,2.3 0 1 0 -7.2,0 Z" style="fill:#f29aa6"/>\n'
    body += '<path id="eye" d="M 22.4,34 a 2.1,2.6 0 1 0 4.2,0 a 2.1,2.6 0 1 0 -4.2,0 Z" style="fill:#23232b"/>\n'
    body += ('<path id="smile" d="M 11,44.5 C 14,48 18,49 22,48.4" style="fill:none;stroke:#23232b;stroke-width:1.3" '
             + params(satin_column="True") + '/>\n')
    for i, d in enumerate(["M 41,10 C 41,5 37,2.5 32,3.5", "M 43,10 C 43,5 47,2.5 52,3.5"]):
        body += (f'<path id="spout{i}" d="{d}" style="fill:none;stroke:#4d9ad6;stroke-width:1.6" ' + params(satin_column="True") + '/>\n')
    write("whale.svg", w, h, body)


def outline(d, steps=24):
    """Points along a path of M/C commands."""
    n = [float(v) for v in d.replace(",", " ").replace("M", " ").replace("C", " ").replace("Z", " ").split()]
    p = [(n[i], n[i + 1]) for i in range(0, len(n), 2)]
    out = [p[0]]
    for i in range(0, len(p) - 1, 3):
        a, b, c, e = (np.array(q) for q in p[i:i + 4])
        for t in np.linspace(0, 1, steps + 1)[1:]:
            out.append(tuple((1 - t) ** 3 * a + 3 * (1 - t) ** 2 * t * b + 3 * (1 - t) * t * t * c + t ** 3 * e))
    return out


# ---- a bear twice: straight rows, and rows that follow a depth map
def bear():
    def ellipse(cx, cy, rx, ry):
        return f"M {cx - rx},{cy} a {rx},{ry} 0 1 0 {2 * rx},0 a {rx},{ry} 0 1 0 {-2 * rx},0 Z"

    k, w, h = 8, 56, 56
    y, x = np.mgrid[0:h * k, 0:w * k] / k
    depth = np.zeros_like(x)
    # (centre, radii, how far its top stands forward)
    for cx, cy, rx, ry, base, top in [(28, 31, 21.5, 19.5, 0, 16), (12, 13.5, 7.5, 7.5, 0, 6), (44, 13.5, 7.5, 7.5, 0, 6), (28, 38, 9.5, 7.5, 13, 9)]:
        r = 1 - ((x - cx) / rx) ** 2 - ((y - cy) / ry) ** 2
        depth = np.maximum(depth, np.where(r > 0, base + top * np.sqrt(np.maximum(r, 0)), 0))
    grey = (255 * depth / depth.max()).astype(np.uint8)
    head = "M 28,12 C 33,12 37,13 40,15 C 40,9 44,6 47,7 C 52,8 53,14 50,19 C 48,21 47,21.5 46.5,22 C 49,26 49.5,30 49,33 C 48,44 39,50.5 28,50.5 C 17,50.5 8,44 7,33 C 6.5,30 7,26 9.5,22 C 9,21.5 8,21 6,19 C 3,14 4,8 9,7 C 12,6 16,9 16,15 C 19,13 23,12 28,12 Z"
    body = ""
    for i, method in enumerate(["auto_fill", "relief_fill"]):
        dx = i * 56
        body += f'<g transform="translate({dx},0)">\n'
        if method == "relief_fill":
            body += picture(grey, "depth", 0, 0, w, h)
        body += f'<path id="{method}" d="{head}" style="fill:#c98d54" ' + params(fill_method=method) + '/>\n'
        for j, (cx, cy, rx, ry) in enumerate([(19, 28, 1.9, 2.4), (37, 28, 1.9, 2.4), (28, 34.5, 3.2, 2.1)]):
            body += f'<path id="face{i}{j}" d="{ellipse(cx, cy, rx, ry)}" style="fill:#2b211c"/>\n'
        body += (f'<path id="mouth{i}" d="M 22.5,40 C 24,43.5 27,43 28,39.5 C 29,43 32,43.5 33.5,40" style="fill:none;stroke:#2b211c;stroke-width:1.1" '
                 + params(satin_column="True") + '/>\n</g>\n')
    write("bear.svg", 112, 58, body)


# ---- satins from filled shapes: no rails to draw, rungs added in the app
def moon():
    body = ('<path id="moon" d="M 30,6 C 14,8 5,20 6,33 C 7,47 19,57 34,55 C 25,51 19,43 19,31 C 19,20 23,11 30,6 Z" style="fill:#f2c14e" '
            + params(satin_shape="True", satin_rungs="0.25:0.22 0.5:0.5 0.75:0.78", max_stitch_length_mm="6") + '/>\n')
    for i, (cx, cy, s) in enumerate([(38, 20, 1.0), (47, 34, 0.7), (33, 38, 0.55)]):
        pts = []
        for n in range(10):
            r, a = (6.2 if n % 2 == 0 else 2.6) * s, np.pi * (n / 5 - 0.5)
            pts.append(f"{cx + r * np.cos(a):.2f},{cy + r * np.sin(a):.2f}")
        body += f'<path id="star{i}" d="M {" L ".join(pts)} Z" style="fill:#fff1b8" ' + params(fill_satin_edge="False") + '/>\n'
    write("moon.svg", 56, 62, body)


# ---- one of each fill, for trying things out (and the automatic build's test)
TARTAN = ('{"palette": "(#1b4d3e)/5.0 (#c0392b)2.0 (#1b4d3e)2.0 (#f1c40f)/1.2", "rotate": 0, "offset_x": 0, "offset_y": 0, "symmetry": true, '
          '"scale": 100, "min_stripe_width": 1.0, "output": "embroidery"}').replace('"', "&quot;")


def sampler():
    fills = [("auto_fill", "#d1495b"), ("contour_fill", "#edae49"), ("circular_fill", "#66a182"), ("meander_fill", "#2e4057"),
             ("cross_stitch", "#c1440e"), ("tartan_fill", "#1b4d3e"), ("pooled_edge_fill", "#a9cdea")]
    body = ""
    for i, (method, colour) in enumerate(fills):
        cx, extra = 14 + 26 * i, {"pooled_edge_fill": {"pooled_edge_color": "#1f4583"}, "cross_stitch": {"pattern_size_mm": 1.8}, "tartan_fill": {"tartan": TARTAN}}.get(method, {})
        heart = f"M {cx},24 C {cx - 16},13 {cx - 9},2 {cx},9 C {cx + 9},2 {cx + 16},13 {cx},24 Z"
        body += f'<path id="{method}" d="{heart}" style="fill:{colour}" ' + params(fill_method=method, **extra) + '/>\n'
    lines = [("satin", {"satin_column": "True"}, 2.4), ("dashed-satin", {"satin_column": "True", "satin_dashed": "True"}, 1.4),
             ("zigzag", {"stroke_method": "zigzag_stitch"}, 2.4), ("bean", {"bean_stitch_repeats": "2"}, 0.4), ("e-stitch", {"satin_column": "True", "satin_method": "e_stitch"}, 2.4), ("ripple", {"stroke_method": "ripple_stitch"}, 0.4), ("running", {}, 0.4)]
    for i, (name, extra, width) in enumerate(lines):
        x = 4 + 26 * i
        body += (f'<path id="{name}" d="M {x},36 C {x + 5},28 {x + 9},30 {x + 10},35 C {x + 11},40 {x + 16},40 {x + 20},32" '
                 f'style="fill:none;stroke:#444a6d;stroke-width:{width}" ' + params(**extra) + '/>\n')
    write("sampler.svg", 186, 44, body)


# ---- knock-out: a ladybird three times. The first body is told not to leave holes; the last is sewn whole before the others get their spots,
# so that stopping there shows both bodies bare and one finished (open it with "Knock out covered areas" ticked)
def ladybird():
    def ellipse(cx, cy, rx, ry):
        return f"M {cx - rx},{cy} a {rx},{ry} 0 1 0 {2 * rx},0 a {rx},{ry} 0 1 0 {-2 * rx},0 Z"

    def shell(i):
        extra = {"knockout": "False"} if i == 0 else {}
        return f'<path id="shell{i}" d="{ellipse(15 + 30 * i, 18, 11.5, 12)}" style="fill:#cf3a34" ' + params(**extra) + '/>\n'

    def spots(i):
        x, out = 15 + 30 * i, ""
        for j, (dx, y, r) in enumerate([(-5.6, 14.6, 2.3), (5.6, 14.6, 2.3), (-5.2, 22.4, 2.0), (5.2, 22.4, 2.0)]):
            out += f'<path id="spot{i}{j}" d="{ellipse(x + dx, y, r, r)}" style="fill:#2a2626" ' + params(trim_after="True") + '/>\n'
        out += (f'<path id="seam{i}" d="M {x},7.6 L {x},29.6" style="fill:none;stroke:#2a2626;stroke-width:1.2" ' + params(satin_column="True", trim_after="True") + '/>\n')
        out += f'<path id="head{i}" d="M {x - 7.4},9.2 C {x - 6.6},1.6 {x + 6.6},1.6 {x + 7.4},9.2 C {x + 3},6.8 {x - 3},6.8 {x - 7.4},9.2 Z" style="fill:#2a2626" ' + params(trim_after="True") + '/>\n'
        return out

    write("ladybird.svg", 90, 34, shell(0) + shell(1) + shell(2) + spots(2) + spots(0) + spots(1))


# ---- the two ways to blend a satin into a fill: each twice, without and with
def leaves():
    leaf = "M 34,27 C 33,12 22,5 5,5 C 6,20 17,29 34,27 Z"
    body = ""
    for i in range(2):
        # one object, with a fill and a stroke
        extra = {"fill_satin_edge": "True"} if i else {"satin_column": "True"}
        # (a satin edge lies inside the outline, a plain stroke across it)
        body += (f'<path id="leaf{i}" transform="translate({40 * i},0)" d="{leaf}" style="fill:#7fb069;stroke:#2f6b3c;stroke-width:2.6" ' + params(**extra) + '/>\n')
    write("leaf-one-object.svg", 80, 34, body)
    body = ""
    for i in range(2):
        # a fill, and a line of its own that follows one side of it
        body += f'<g transform="translate({40 * i},0)"><path id="blade{i}" d="{leaf}" style="fill:#7fb069"/>\n'
        body += ('<path id="edge%d" d="M 5,5 C 6,20 17,29 34,27" style="fill:none;stroke:#2f6b3c;stroke-width:2.6" ' % i
                 + params(satin_column="True", **({"satin_join_fill": "True"} if i else {})) + '/></g>\n')
    write("leaf-two-objects.svg", 80, 34, body)


if __name__ == "__main__":
    whale()
    bear()
    moon()
    sampler()
    ladybird()
    leaves()
