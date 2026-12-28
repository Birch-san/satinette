# Ink/Stitch's batch lettering through its own modules (tools/pyoracle/README.md), with the cross stitch code's sets of
# crosses made insertion-ordered (see ordered_crosses.py).
# usage: run.sh ordered_lettering.py out.zip base.svg [batch_lettering args...]
import sys, os, io
import lib.utils.paths as paths
BUNDLE = os.path.expanduser("~/Library/Application Support/org.inkscape.Inkscape/config/inkscape/extensions/inkstitch/inkstitch.app/Contents/Resources")
_orig = paths.get_bundled_dir
def get_bundled_dir(name):
    return os.path.join(BUNDLE, name)
paths.get_bundled_dir = get_bundled_dir
import lib.stitches.utils.autoroute as ar
def get_nodes_on_element(graph, element):
    nodes = {}
    for start_node, end_node, element_for_edge in graph.edges(data='element'):
        if element_for_edge is element:
            nodes[start_node] = 1
            nodes[end_node] = 1
    return list(nodes)
if os.environ.get("ORDERED", "1") == "1":
    ar.get_nodes_on_element = get_nodes_on_element
import lib.lettering.font as fontmod
class OrderedSet:
    def __init__(self, items=()): self.d = dict.fromkeys(items)
    def add(self, x): self.d[x] = None
    def remove(self, x): del self.d[x]
    def __iter__(self): return iter(self.d)
    def __len__(self): return len(self.d)
    def __contains__(self, x): return x in self.d

import lib.stitches.utils.cross_stitch, lib.stitches.cross_stitch
if os.environ.get("ORDERED", "1") == "1":
    sys.modules["lib.stitches.utils.cross_stitch"].set = OrderedSet
    sys.modules["lib.stitches.cross_stitch"].set = OrderedSet

from lib.extensions.batch_lettering import BatchLettering
# Batch lettering forgets to tell the font its scale, which the lettering dialog does, so that a cross stitch font's
# crosses grow with the letters. Do as the dialog.
SCALE = next((int(a.split("=")[1]) for a in sys.argv if a.startswith("--scale=")), 100)
_render = fontmod.Font.render_text
fontmod.Font.render_text = lambda self, *a, **k: _render(self, *a, **{**k, "scale": SCALE})
out = sys.argv[1]
ext = BatchLettering()
buf = io.BytesIO()
class W:
    buffer = buf
    def write(self, s): buf.write(s.encode() if isinstance(s, str) else s)
    def flush(self): pass
sys.stdout = W()
try:
    ext.run(args=sys.argv[3:] + [sys.argv[2]])
except SystemExit as e:
    code = e.code
sys.stdout = sys.__stdout__
with open(out, "wb") as f:
    f.write(buf.getvalue())
print("wrote", len(buf.getvalue()), file=sys.stderr)
