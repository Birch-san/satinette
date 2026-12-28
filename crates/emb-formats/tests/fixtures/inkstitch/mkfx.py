#!/usr/bin/env python3
"""Author the tiny Ink/Stitch documents behind crates/emb-formats/tests/fixtures/inkstitch.
Every path is a manual stitch on whole pixels; the first stitch is at (100, 100)."""
import os, sys
out = sys.argv[1]

HEAD = '''<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:inkstitch="http://inkstitch.org/namespace" xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd" width="{w}" height="{h}" sodipodi:docname="{name}.svg">
{meta}<defs><symbol id="inkstitch_stop_position"><title>Jump destination for Stop commands (a.k.a. "Frame Out position").</title><path d="M 0,0 h 1"/></symbol><symbol id="inkstitch_origin"><title>Origin for exported embroidery files</title><path d="M 0,0 h 1"/></symbol></defs>
'''

def path(points, color="#000000", **attrs):
    d = "M " + " L ".join("%d,%d" % p for p in points)
    extra = "".join(' inkstitch:%s="%s"' % kv for kv in attrs.items())
    return '<path d="%s" style="fill:none;stroke:%s;stroke-width:1" inkstitch:stroke_method="manual_stitch"%s/>\n' % (d, color, extra)

def use(kind, x, y):
    return '<use xlink:href="#inkstitch_%s" x="%d" y="%d"/>\n' % (kind, x, y)

def doc(name, body, w=1200, h=1200, meta=""):
    # Without the version marker Ink/Stitch pops a blocking "Unversioned Ink/Stitch SVG" dialog.
    meta = '<metadata><inkstitch:inkstitch_svg_version>4</inkstitch:inkstitch_svg_version>%s</metadata>\n' % meta
    with open(os.path.join(out, name + ".svg"), "w") as f:
        f.write(HEAD.format(w=w, h=h, name=name, meta=meta) + body + "</svg>\n")

zig = [(100, 100), (110, 104), (120, 100), (130, 104), (140, 100)]
def shifted(pts, dx, dy):
    return [(x + dx, y + dy) for x, y in pts]

doc("basic", path(zig + [(140, 100), (140, 101), (141, 101), (160, 130)]))
doc("near_jump", path(zig) + path(shifted(zig, 60, 3)))                       # 5.3 mm away: jump, still under 12.7 mm
doc("long_jump", path(zig) + path(shifted(zig, 500, 333)))                    # jump longer than the JEF maximum, both axes
doc("long_jump_x", path(zig) + path(shifted(zig, 0, 48)) + path(shifted(zig, 96, 48)) + path(shifted(zig, -400, 49)))
doc("trim", path(zig, trim_after="True") + path(shifted(zig, 20, 30)))        # trim then a short hop
doc("trim_far", path(zig, trim_after="True") + path(shifted(zig, 700, -90)))
doc("stop", path(zig, stop_after="True") + path(shifted(zig, 20, 30)))
doc("trim_stop", path(zig, trim_after="True", stop_after="True") + path(shifted(zig, 20, 30), trim_after="True") + path(shifted(zig, 300, 30), stop_after="True"))
doc("stoppos_stop", path(zig, stop_after="True") + path(shifted(zig, 20, 30), stop_after="True") + path(shifted(zig, 40, 60)) + use("stop_position", 400, 700))
doc("stoppos_trim_stop", path(zig, trim_after="True", stop_after="True") + path(shifted(zig, 20, 30)) + use("stop_position", 90, 95))
doc("long_stitch", path([(100, 100), (110, 100), (300, 100), (300, 420), (310, 420), (100, 100), (148, 100), (149, 100), (197, 100), (245, 148)]))
doc("colors", path(zig, "#ff0000") + path(shifted(zig, 20, 30), "#00ff00") + path(shifted(zig, 40, 60), "#0000ff") + path(shifted(zig, 600, 60), "#0000ff") + path(shifted(zig, 60, 90), "#ffffff"))
doc("colors_same_janome", path(zig, "#000000") + path(shifted(zig, 20, 30), "#010101") + path(shifted(zig, 40, 60), "#020202") + path(shifted(zig, 60, 90), "#000000") + path(shifted(zig, 0, 120), "#fefefe") + path(shifted(zig, 0, 150), "#ffffff"))
doc("color_stop_color", path(zig, "#ff0000", stop_after="True") + path(shifted(zig, 20, 30), "#00ff00", stop_after="True", trim_after="True") + path(shifted(zig, 40, 60), "#00ff00") + path(shifted(zig, 40, 90), "#123456", stop_after="True"))
doc("origin-100-100-first_stitch", path(zig) + path(shifted(zig, 20, 30), "#ff0000") + use("origin", 100, 100))
doc("origin-150-120-offset", path(zig, trim_after="True") + path(shifted(zig, 320, 30)) + use("origin", 150, 120))
doc("origin-900-1000-far", path(zig) + use("origin", 900, 1000))
doc("hoop_50_limit", path([(100, 100), (288, 100), (288, 288), (100, 288), (100, 100)]))           # 49.7 mm
doc("hoop_126", path([(100, 100), (290, 100), (290, 290), (100, 290), (100, 100)]))                # 50.3 mm
doc("hoop_126_w", path([(100, 100), (570, 100), (570, 500), (100, 500), (100, 100)]))              # 124.4 x 105.8 mm
doc("hoop_140", path([(100, 100), (580, 100), (580, 520), (100, 520), (100, 100)]))                # 127 x 111.1 mm
doc("hoop_200", path([(100, 100), (700, 100), (700, 800), (100, 800), (100, 100)]))                # 158.75 x 185.2 mm
doc("hoop_none", path([(100, 100), (900, 100), (900, 1000), (100, 1000), (100, 100)]))             # 211.7 x 238.1 mm
doc("rotate-90-quarter", path(zig, trim_after="True") + path(shifted(zig, 520, 130), "#ff0000"), meta='<inkstitch:rotate_on_export>90</inkstitch:rotate_on_export>')
doc("rotate-180-half", path(zig, stop_after="True") + path(shifted(zig, 520, 130), "#ff0000"), meta='<inkstitch:rotate_on_export>180</inkstitch:rotate_on_export>')
doc("single_stitch_blocks", path([(100, 100), (101, 100)], "#ff0000") + path([(300, 100), (301, 100)], "#00ff00", trim_after="True") + path([(100, 300), (101, 300)], "#00ff00"))
