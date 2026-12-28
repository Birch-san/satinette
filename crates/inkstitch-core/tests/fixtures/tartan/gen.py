#!/usr/bin/env python3
"""Author the tartan fill fixtures (synthetic shapes and made-up tartans).  gen.py OUTDIR  writes tartan_*.svg"""
import json, os, re, sys
K = 0.6  # shapes and command positions below are written larger than they are used, to keep the references small
def small(d):
    flags = r"( 0 [01] [01] )"
    return "".join(p if i % 2 else re.sub(r"\d+(\.\d+)?", lambda m: f"{float(m[0]) * K:g}", p) for i, p in enumerate(re.split(flags, d)))
SHAPES = {
 "rect": "M 40,40 H 240 V 180 H 40 Z",
 "hole": "M 30,30 H 250 V 230 H 30 Z M 100,90 V 170 H 180 V 90 Z",
 "blob": "M 140,30 C 220,30 250,90 240,150 C 230,220 170,250 120,230 C 50,210 20,170 30,110 C 40,60 80,30 140,30 Z",
 "star": "M 140,20 L 172,105 L 262,108 L 190,162 L 216,250 L 140,198 L 64,250 L 90,162 L 18,108 L 108,105 Z",
 "two": "M 30,30 H 120 V 150 H 30 Z M 160,50 C 230,50 260,90 240,140 C 220,180 160,170 150,120 Z",
 "ring": "M 230,130 A 100,100 0 1 1 30,130 A 100,100 0 1 1 230,130 Z M 180,130 A 50,50 0 1 0 80,130 A 50,50 0 1 0 180,130 Z",
 "tiny": "M 50,50 H 70 V 66 H 50 Z",
}
P = {
 "three": "(#1b4d3e)/6.0 (#c0392b)3.0 (#f1c40f)/2.0",
 "lines": "(#1b4d3e)/8.0 (#f1c40f)0.5 (#2c3e80)6.0 (#ffffff)/0.6",       # thin stripes inside and at a pivot
 "linefirst": "(#ffffff)/0.6 (#2c3e80)6.0 (#c0392b)0.8 (#1b4d3e)/5.0",
 "same": "(#1b4d3e)/7.0 (#c0392b)4.0 (#1b4d3e)0.5 (#c0392b)/5.0",         # a line of a colour that fills as well
 "gap": "(#1b4d3e)/5.0 (#000000)?3.0 (#c0392b)4.0 (#2c3e80)*2.0 (#f1c40f)/2.0",
 "weft": "(#1b4d3e)/5.0 (#c0392b)/4.0 | (#2c3e80)/6.0 (#f1c40f)0.5 (#ffffff)/3.0",
 "repeat": "...(#1b4d3e)5.0 (#c0392b)3.0 (#f1c40f)0.5 (#2c3e80)4.0...",
 "count": "G/12 R6 B8 Y1 W/4",
 "onlylines": "(#c0392b)/0.5 (#2c3e80)0.8 (#1b4d3e)/0.6",
 "register": "Threadcount:\nG12R6B8Y2W4\n\nPallet:\nG=1B4D3EGREEN;R=C0392BRED;B=2C3E80BLUE;Y=F1C40FYELLOW;W=FFFFFFWHITE;\n",
}
SHAPES = {k: small(d) for k, d in SHAPES.items()}
def esc(s): return s.replace("&", "&amp;").replace('"', "&quot;").replace("\n", "&#10;")
def path(d, tartan=None, attrs="", style="fill:#1b4d3e;stroke:none", id="p1"):
    t = "" if tartan is None else ' inkstitch:tartan="%s"' % esc(json.dumps(tartan))
    return f'<path id="{id}" d="{d}" style="{style}" inkstitch:fill_method="tartan_fill"{t} {attrs}/>'
def svg(body):
    return ('<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape"'
        ' xmlns:inkstitch="http://inkstitch.org/namespace" width="300" height="300">\n'
        '<metadata><inkstitch:inkstitch_svg_version>4</inkstitch:inkstitch_svg_version></metadata>\n' + body + '\n</svg>\n')
out = sys.argv[1]; os.makedirs(out, exist_ok=True)
def cmd(kind, x, y, target="p1"):
    x, y = x * K, y * K
    return (f'<defs><symbol id="inkstitch_{kind}"><title>{kind}</title><path d="M 0,0 L 1,1"/></symbol></defs>'
        f'<use id="use_{kind}" xlink:href="#inkstitch_{kind}" x="{x}" y="{y}" height="100%" width="100%"/>'
        f'<path id="conn_{kind}" d="M {x},{y} L 100,100" style="stroke:#000;fill:none" inkscape:connection-start="#use_{kind}" inkscape:connection-end="#{target}"/>')
def c(name, shape, code=None, extra="", **attrs):
    keys = {k: attrs.pop(k) for k in ("rotate","offset_x","offset_y","symmetry","scale","min_stripe_width") if k in attrs}
    tartan = None
    if code: tartan = {"palette": P[code], "rotate": 0.0, "offset_x": 0.0, "offset_y": 0.0, "symmetry": True, "scale": 100, "min_stripe_width": 1.0, "output": "embroidery", **keys}
    attrs.setdefault("fill_underlay", "False"); attrs.setdefault("row_spacing_mm", 0.5)
    a = " ".join(f'inkstitch:{k}="{v}"' for k, v in attrs.items())
    open(f"{out}/tartan_{name}.svg", "w").write(svg(path(SHAPES[shape], tartan, a) + extra))

c("default", "blob")
for s in SHAPES:
    if s != "tiny": c(f"shape_{s}", s, "three")
for p in P:
    c(f"palette_{p}", "blob", p, symmetry=(p != "repeat"))
c("asymmetric", "rect", "three", symmetry=False)
c("asymmetric_lines", "rect", "lines", symmetry=False)
c("linefirst_asymmetric", "rect", "linefirst", symmetry=False)
for r in (15, 45, -30, 90): c(f"rotate_{str(r).replace('-','m')}", "star", "lines", rotate=r)
c("offset", "rect", "three", offset_x=2.5, offset_y=-4)
c("scale_60", "blob", "three", scale=60)
c("scale_250", "hole", "lines", scale=250)
c("minwidth_0", "blob", "lines", min_stripe_width=0)
c("minwidth_4", "blob", "three", min_stripe_width=4)
for a in (0, 45, 90, 30, 20.5): c(f"angle_{str(a).replace('.','_')}", "blob", "three", tartan_angle=a)
c("angle_0_hole", "hole", "three", tartan_angle=0, rotate=10)
for r in (1, 3, 5): c(f"rows_{r}", "blob", "three", rows_per_thread=r)
c("spacing", "blob", "three", row_spacing_mm=0.25, max_stitch_length_mm=3, staggers=6)
c("spacing_wide", "star", "lines", row_spacing_mm=0.9, max_stitch_length_mm=5.5, staggers=3)
c("stagger_0", "rect", "three", staggers=0)
c("running", "blob", "lines", running_stitch_length_mm=1.5, running_stitch_tolerance_mm=0.2)
c("bean", "blob", "lines", bean_stitch_repeats="1")
c("bean_two", "rect", "onlylines", bean_stitch_repeats="2 1")
c("skip_last", "blob", "three", skip_last="True")
c("underlay", "blob", "three", fill_underlay="True")
c("underlay_two", "two", "lines", fill_underlay="True", expand_mm=0.3)
c("expand", "blob", "three", expand_mm=1)
c("trim_after", "two", "same", trim_after="True")
c("fillangle", "hole", "three", angle=30)
for h in (3, 5, 8.5): c(f"herring_{str(h).replace('.','_')}", "blob", "three", herringbone_width_mm=h)
c("herring_lines", "rect", "lines", herringbone_width_mm=4)
c("herring_hole", "hole", "three", herringbone_width_mm=6, rotate=20)
c("herring_star", "star", "gap", herringbone_width_mm=5)
c("herring_rows1", "blob", "weft", herringbone_width_mm=4, rows_per_thread=1)
c("herring_rows3", "ring", "count", herringbone_width_mm=7, rows_per_thread=3)
c("herring_two", "two", "same", herringbone_width_mm=5)
c("herring_rotate", "blob", "repeat", herringbone_width_mm=5, rotate=-35, symmetry=False)
start, end = cmd("starting_point", 60, 60), cmd("ending_point", 220, 200)
for n, sh, e, kw in [("s", "rect", start, {}), ("e", "rect", end, {}), ("se", "hole", start + end, {}), ("se_stop", "hole", start + end, {"stop_at_ending_point": "True"}),
                     ("e_stop_lines", "blob", end, {"stop_at_ending_point": "True"}), ("stop", "blob", "", {"stop_at_ending_point": "True"}),
                     ("se_two", "two", start + end, {}), ("se_two_stop", "two", start + end, {"stop_at_ending_point": "True", "fill_underlay": "True"}), ("trim", "blob", cmd("trim", 150, 100), {})]:
    c(f"cmd_{n}", sh, "lines", extra=e, **kw)
c("tiny", "tiny", "three")
open(f"{out}/tartan_defaults.svg", "w").write(svg(path(SHAPES["rect"], {"palette": P["lines"], "rotate": 0, "offset_x": 0, "offset_y": 0, "symmetry": True, "scale": 100, "min_stripe_width": 1})))
open(f"{out}/tartan_group.svg", "w").write(svg('<g transform="translate(20,10) rotate(12) scale(0.9)">' + path(SHAPES["hole"], {"palette": P["three"], "rotate": 0, "offset_x": 1, "offset_y": 0, "symmetry": True, "scale": 100, "min_stripe_width": 1}, 'inkstitch:row_spacing_mm="0.4"') + '</g>'))
print(len([f for f in os.listdir(out) if f.startswith("tartan_")]))
