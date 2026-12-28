#!/usr/bin/env python3
"""Extract the parameter schema from Ink/Stitch's `@param(...)` decorators.

Usage: extract_params.py /path/to/inkstitch/lib > params_schema.json

Parses the element classes with `ast` (nothing is imported or executed) and
writes, per element kind, the list of parameters with label, tooltip, type,
unit, default, options and the conditions under which each is shown.
"""
import ast
import json
import sys
from pathlib import Path

FILES = {
    "common": ["elements/element.py"],
    "fill": ["elements/fill_stitch.py"],
    "stroke": ["elements/stroke.py"],
    "satin": ["elements/satin_column.py"],
}
CLASSES = {"common": "EmbroideryElement", "fill": "FillStitch", "stroke": "Stroke", "satin": "SatinColumn"}


class Resolver:
    def __init__(self, tree, class_node):
        self.env = {}
        for node in tree.body:
            self._bind(node)
        for node in class_node.body:
            self._bind(node)

    def _bind(self, node):
        if isinstance(node, ast.Assign) and len(node.targets) == 1 and isinstance(node.targets[0], ast.Name):
            self.env[node.targets[0].id] = node.value

    def ev(self, node, depth=0):
        if depth > 12:
            return {"$src": ast.unparse(node)}
        if isinstance(node, ast.Constant):
            return node.value
        if isinstance(node, ast.UnaryOp) and isinstance(node.op, ast.USub):
            v = self.ev(node.operand, depth + 1)
            return -v if isinstance(v, (int, float)) else {"$src": ast.unparse(node)}
        if isinstance(node, (ast.List, ast.Tuple)):
            return [self.ev(e, depth + 1) for e in node.elts]
        if isinstance(node, ast.Call):
            fn = node.func.id if isinstance(node.func, ast.Name) else getattr(node.func, "attr", None)
            if fn in ("_", "N_") and node.args:
                return self.ev(node.args[0], depth + 1)
            if fn == "ParamOption":
                args = [self.ev(a, depth + 1) for a in node.args]
                kw = {k.arg: self.ev(k.value, depth + 1) for k in node.keywords}
                return {"id": args[0], "name": args[1] if len(args) > 1 else kw.get("name", args[0]),
                        "hidden": bool(kw.get("hidden", False))}
            if fn == "format" and isinstance(node.func, ast.Attribute):
                return self.ev(node.func.value, depth + 1)
        if isinstance(node, ast.Name) and node.id in self.env:
            return self.ev(self.env[node.id], depth + 1)
        if isinstance(node, ast.JoinedStr):
            return "".join(str(self.ev(v.value if isinstance(v, ast.FormattedValue) else v, depth + 1)) for v in node.values)
        if isinstance(node, ast.BinOp) and isinstance(node.op, ast.Add):
            a, b = self.ev(node.left, depth + 1), self.ev(node.right, depth + 1)
            if isinstance(a, str) and isinstance(b, str):
                return a + b
            if isinstance(a, list) and isinstance(b, list):
                return a + b
        return {"$src": ast.unparse(node)}


LOCKS = [("half_stitch", "Half Stitch"), ("arrow", "Arrow"), ("back_forth", "Back and forth"), ("bowtie", "Bowtie"),
         ("cross", "Cross"), ("star", "Star"), ("simple", "Simple"), ("triangle", "Triangle"), ("zigzag", "Zig-zag"),
         ("custom", "Custom")]
ABSOLUTE = ["back_forth", "custom"]
SVG = ["arrow", "bowtie", "cross", "star", "simple", "triangle", "zigzag", "custom"]


def tile_options(lib):
    """`sorted(tiles.all_tiles())`: the bundled meander tiles (`<lib>/../tiles/<id>/tile.json`), sorted by name."""
    tiles = []
    for meta in sorted((Path(lib).parent / "tiles").glob("*/tile.json")):
        data = json.loads(meta.read_text())
        tiles.append({"id": data["id"], "name": data["name"], "hidden": False})
    return sorted(tiles, key=lambda t: t["name"])


def fix_special(p, lib=None):
    src = json.dumps(p)
    if p.get("options") == {"$src": "sorted(tiles.all_tiles())"} and lib is not None:
        p["options"] = tile_options(lib)
    if "LOCK_DEFAULTS" in src:
        if p["name"] in ("lock_start", "lock_end"):
            p["options"] = [{"id": i, "name": n, "hidden": False} for i, n in LOCKS]
        if "select_items" in p:
            which = "lock_start" if "start" in p["name"] else "lock_end"
            ids = ABSOLUTE if p["name"].endswith("_mm") else SVG
            p["select_items"] = [[which, i] for i in ids]
    return p


def extract(lib, kind):
    out = []
    for rel in FILES[kind]:
        tree = ast.parse((lib / rel).read_text())
        for cls in [n for n in tree.body if isinstance(n, ast.ClassDef) and n.name == CLASSES[kind]]:
            r = Resolver(tree, cls)
            for fn in [n for n in cls.body if isinstance(n, ast.FunctionDef)]:
                for dec in fn.decorator_list:
                    if isinstance(dec, ast.Call) and getattr(dec.func, "id", None) == "param":
                        args = [r.ev(a) for a in dec.args]
                        p = {"name": args[0], "label": args[1] if len(args) > 1 else args[0]}
                        for k in dec.keywords:
                            p[k.arg] = r.ev(k.value)
                        out.append(fix_special(p, lib))
    out.sort(key=lambda p: (p.get("sort_index", 0) if isinstance(p.get("sort_index", 0), (int, float)) else 0))
    return out


def main():
    lib = Path(sys.argv[1])
    schema = {kind: extract(lib, kind) for kind in FILES}
    json.dump(schema, sys.stdout, indent=1, ensure_ascii=False)


if __name__ == "__main__":
    main()
