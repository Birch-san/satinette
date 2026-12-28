"""Ink/Stitch's own CSV output, with the cross stitch code's Python sets of crosses made insertion-ordered.

Ink/Stitch keeps the crosses of a cross stitch fill in sets of plain objects, which iterate in memory-address order, so
the installed program sews the same design in a different order from run to run. This runs the installed Ink/Stitch
v3.3.0's own modules (see tools/pyoracle/README.md) with one change: the name `set` in its two cross stitch modules is a
set that iterates in the order things were added. ORDERED=0 leaves it alone.

usage: PYORACLE_DIR=... tools/pyoracle/run.sh ordered_crosses.py in.svg out.csv
"""
import io, os, sys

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

from lib.extensions.output import Output
buf = io.BytesIO()
class W:
    buffer = buf
    def write(self, s): buf.write(s.encode() if isinstance(s, str) else s)
    def flush(self): pass
source, target = sys.argv[1], sys.argv[2]
real, sys.stdout = sys.stdout, W()
try:
    Output().run(args=["--format=csv", source])
except SystemExit:
    pass
finally:
    sys.stdout = real
with open(target, "wb") as f:
    f.write(buf.getvalue())
