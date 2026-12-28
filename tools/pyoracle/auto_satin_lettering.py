# Ink/Stitch's batch lettering through its own modules, with auto-satin's node sets made ordered
# (so ties are broken by graph order, like ours). usage: run.sh py_lettering.py out.zip base.svg [batch_lettering args...]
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
from lib.extensions.batch_lettering import BatchLettering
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
