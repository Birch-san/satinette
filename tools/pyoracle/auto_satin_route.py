# Ink/Stitch auto_satin on every satin/stroke of an SVG, node sets ordered; dumps ops; writes the routed SVG.
# usage: run.sh py_route.py in.svg out.svg preserve_order(0/1) trim(0/1)
import sys, os
import inkex
import lib.stitches.utils.autoroute as ar
def get_nodes_on_element(graph, element):
    nodes = {}
    for s, e, el in graph.edges(data='element'):
        if el is element:
            nodes[s] = 1; nodes[e] = 1
    return list(nodes)
ar.get_nodes_on_element = get_nodes_on_element
import lib.stitches.auto_satin as AS
_c = AS.collapse_sequential_segments
ELEMS = []
_b = AS.build_graph
def build_graph(elements, preserve_order=False):
    ELEMS[:] = elements
    return _b(elements, preserve_order)
def fmt(op):
    n = type(op).__name__
    if n == 'SatinSegment': return 'S %d %.6f %.6f %s' % (ELEMS.index(op.satin), op.start, op.end, op.reverse)
    if n == 'RunningStitch':
        c = list(op.path.coords); return 'R %d n=%d (%.3f,%.3f)-(%.3f,%.3f)' % (ELEMS.index(op.original_element), len(c), c[0][0], c[0][1], c[-1][0], c[-1][1])
    return 'J (%.3f,%.3f)-(%.3f,%.3f)' % (op.start.x, op.start.y, op.end.x, op.end.y)
def collapse(ops):
    out = _c(ops)
    for o in out: print('op', fmt(o), file=sys.stderr)
    return out
AS.build_graph = build_graph; AS.collapse_sequential_segments = collapse
from lib.elements import SatinColumn, Stroke
from lib.elements.utils.nodes import nodes_to_elements, iterate_nodes
doc = inkex.load_svg(sys.argv[1])
root = doc.getroot()
els = [e for e in nodes_to_elements(iterate_nodes(root)) if isinstance(e, (SatinColumn, Stroke))]
AS.auto_satin(els, preserve_order=sys.argv[3] == '1', trim=sys.argv[4] == '1')
doc.write(sys.argv[2])
