#!/usr/bin/env python3
"""Author the cross stitch fixtures (synthetic shapes).  gencross.py OUTDIR  writes cross_*.svg"""
import os, sys
SHAPES = {
 "rect": "M 50,50 H 150 V 110 H 50 Z",
 "hole": "M 40,40 H 180 V 160 H 40 Z M 90,80 V 120 H 130 V 80 Z",
 "blob": "M 100,40 C 150,40 180,70 180,110 C 180,160 140,170 100,160 C 60,150 30,140 40,100 C 45,70 60,40 100,40 Z",
 "star": "M 110,20 L 130,80 L 195,80 L 142,118 L 162,180 L 110,142 L 58,180 L 78,118 L 25,80 L 90,80 Z",
 "twoshapes": "M 30,30 H 90 V 90 H 30 Z M 120,40 H 180 V 100 H 120 Z",
 "ring": "M 170,100 A 60,60 0 1 1 50,100 A 60,60 0 1 1 170,100 Z M 135,100 A 25,25 0 1 0 85,100 A 25,25 0 1 0 135,100 Z",
 "neck": "M 30,30 H 110 V 95 H 140 V 30 H 220 V 130 H 140 V 99 H 110 V 130 H 30 Z",
 # joined only at corners / by slivers thinner than a cross
 "dumbbell": "M 30,30 H 90 V 78 H 130 V 30 H 190 V 130 H 130 V 82 H 90 V 130 H 30 Z",
 "stairs": "M 40,40 H 80 V 80 H 120 V 120 H 160 V 160 H 118 V 118 H 78 V 78 H 40 Z",
 "dot": "M 47,47 H 57 V 55 H 47 Z",
 "tiny": "M 50,50 H 56 V 56 H 50 Z",
 "small": "M 47,47 H 72 V 70 H 47 Z",
}
STYLE = "fill:#ff0000;stroke:none"
def path(d, attrs="", style=STYLE, id="p1"):
    return f'<path id="{id}" d="{d}" style="{style}" {attrs}/>'
def params(**kw):
    kw = {"fill_method": "cross_stitch", **kw}
    return " ".join(f'inkstitch:{k}="{v}"' if ":" not in k else f'{k}="{v}"' for k, v in kw.items())
PREV = '<path id="s0" d="M 300,200 L 300,210" style="fill:none;stroke:#0000ff;stroke-width:1" inkstitch:stroke_method="running_stitch"/>'
NEXT = '<path id="s9" d="M 330,60 L 340,70" style="fill:none;stroke:#0000ff;stroke-width:1" inkstitch:stroke_method="running_stitch"/>'
SYMBOLS = '<defs><symbol id="inkstitch_starting_point"><circle r="5"/></symbol><symbol id="inkstitch_ending_point"><circle r="5"/></symbol></defs>'
def command(name, x, y, target="p1", n=0):
    return (f'<use xlink:href="#inkstitch_{name}" x="{x}" y="{y}" id="cmd{n}"/>'
            f'<path id="con{n}" d="M {x},{y} L {x+1},{y+1}" style="stroke:#000;fill:none" inkscape:connection-start="#cmd{n}" inkscape:connection-end="#{target}"/>')
CASES = {}
def case(name, *elements): CASES["cross_"+name] = elements
METHODS = ["simple_cross","half_cross","upright_cross","dense_upright_cross","double_cross","smyrna_cross"]
METHODS += [m+"_flipped" for m in METHODS]
for m in METHODS:
    case(f"rect_{m}", path(SHAPES["rect"], params(cross_stitch_method=m)))
    case(f"blob_{m}", path(SHAPES["blob"], params(cross_stitch_method=m, cross_thread_count=2)))
    case(f"hole_{m}_s", SYMBOLS, path(SHAPES["hole"], params(cross_stitch_method=m, pattern_size_mm="4 5", cross_thread_count=6)), command("starting_point", 175, 120), command("ending_point", 45, 45, n=1))
case("rect_default", path(SHAPES["rect"], params()))
for m in ("simple_cross", "half_cross"):
    k = "x" if m[0]=="s" else "h"
    def c(name, shape, *extra, **kw): case(f"{k}_{name}", *([SYMBOLS] if extra else []), path(SHAPES[shape], params(cross_stitch_method=m, **kw)), *extra)
    c("star", "star"); c("ring", "ring"); c("neck", "neck"); c("dumbbell", "dumbbell"); c("stairs", "stairs", pattern_size_mm=2); c("two", "twoshapes"); c("small", "small", canvas_grid_origin="False")
    c("size2", "blob", pattern_size_mm=2); c("size5_2", "star", pattern_size_mm="5 2"); c("size007", "dot", pattern_size_mm="0.5 0.05")
    c("cov1", "star", fill_coverage=1); c("cov20", "blob", fill_coverage=20); c("cov80", "ring", fill_coverage=80); c("cov100", "star", fill_coverage=100, pattern_size_mm=2)
    c("nocanvas", "blob", canvas_grid_origin="False"); c("nocanvas_star", "star", canvas_grid_origin="False", cross_offset_mm="0.5 1.2")
    c("off1", "blob", cross_offset_mm=1); c("off13", "ring", cross_offset_mm="1 2.5"); c("offneg", "blob", cross_offset_mm="-1 1")
    for t in (0, 1, 2, 3, 5, 8, -4): c(f"t{t}".replace("-","m"), "small", cross_thread_count=t)
    c("rot30", "blob", cross_rotation=30); c("rot45_nc", "star", cross_rotation=45, canvas_grid_origin="False"); c("rotm12_off", "ring", cross_rotation=-12.5, cross_offset_mm="1 2")
    c("rot_se", "hole", command("starting_point",175,120), command("ending_point",45,45,n=1), cross_rotation=20)
    c("maxlen1", "blob", max_cross_stitch_length_mm=1.5); c("maxlen01", "small", max_cross_stitch_length_mm=0.05)
    c("expand", "star", expand_mm=1.5); c("shrink", "dumbbell", expand_mm=-1); c("shrink_two", "twoshapes", expand_mm=-1)
    c("start", "blob", command("starting_point",175,120)); c("end", "blob", command("ending_point",60,60,n=1)); c("se_same", "blob", command("starting_point",100,100), command("ending_point",100,100,n=1))
    c("se_two", "twoshapes", command("starting_point",175,60), command("ending_point",40,80,n=1)); c("se_neck", "neck", command("starting_point",200,60), command("ending_point",40,120,n=1))
    c("se_stairs", "stairs", command("starting_point",150,150), command("ending_point",50,50,n=1), pattern_size_mm=2)
    case(f"{k}_prevnext", PREV, path(SHAPES["twoshapes"], params(cross_stitch_method=m)), NEXT)
    c("tiny", "tiny")
    kw = {"cross_stitch_method": m, "cross_rotation": 25, "canvas_grid_origin": "False", "inkscape:transform-center-x": "12.5", "inkscape:transform-center-y": "-30"}
    case(f"{k}_rot_center", '<g transform="translate(3,4) scale(1.5)">', path(SHAPES["star"], params(**kw).replace("inkstitch:inkscape:", "inkscape:")), "</g>")
if __name__ == "__main__":
    out = sys.argv[1]; os.makedirs(out, exist_ok=True)
    for name, elements in CASES.items():
        size = 'width="400" height="400"' if name != "cross_x_rot_center" else 'width="150mm" height="150mm" viewBox="0 0 400 400"'
        open(f"{out}/{name}.svg","w").write('<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" '
           'xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" xmlns:xlink="http://www.w3.org/1999/xlink" ' + size + '>\n'
           '<metadata><inkstitch:inkstitch_svg_version>4</inkstitch:inkstitch_svg_version></metadata>\n' + "\n".join(elements) + "\n</svg>\n")
    print(len(CASES))
