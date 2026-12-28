#!/usr/bin/env python3
"""Compare two stitch-plan CSV dumps (the format written by Ink/Stitch's CSV
output and by `stitchctl --format csv`).

Usage: csvdiff.py OURS.csv REFERENCE.csv [--tol 0.01] [--show N]

Coordinates are in 1/10 mm. Prints a summary and exits 0 if the stitch
sequences match (same commands, positions within --tol), 1 otherwise.
"""
import csv
import math
import sys


def load(path):
    rows = []
    with open(path, newline="") as f:
        for row in csv.reader(f):
            if row and row[0] == "*":
                rows.append((row[2].strip(), float(row[3]), float(row[4])))
    return rows


def summary(rows):
    counts = {}
    for cmd, _, _ in rows:
        counts[cmd] = counts.get(cmd, 0) + 1
    xs = [r[1] for r in rows] or [0]
    ys = [r[2] for r in rows] or [0]
    return counts, (min(xs), min(ys), max(xs), max(ys))


def blocks(rows):
    """Split into colour blocks: list of lists."""
    out = [[]]
    for r in rows:
        out[-1].append(r)
        if r[0] == "COLOR_CHANGE":
            out.append([])
    return out


def nearest_dist(p, pts):
    return min(math.hypot(p[1] - q[1], p[2] - q[2]) for q in pts) if pts else float("inf")


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    tol = 0.01
    show = 10
    argv = sys.argv[1:]
    for i, a in enumerate(argv):
        if a == "--tol":
            tol = float(argv[i + 1])
            args.remove(argv[i + 1])
        if a == "--show":
            show = int(argv[i + 1])
            args.remove(argv[i + 1])
    ours, ref = load(args[0]), load(args[1])
    co, bo = summary(ours)
    cr, br = summary(ref)
    print(f"ours: {len(ours)} rows {co}")
    print(f"ref:  {len(ref)} rows {cr}")
    print("bounds ours: " + ", ".join(f"{v:.2f}" for v in bo))
    print("bounds ref:  " + ", ".join(f"{v:.2f}" for v in br))

    n = min(len(ours), len(ref))
    first_bad = None
    max_dev = 0.0
    for i in range(n):
        a, b = ours[i], ref[i]
        d = math.hypot(a[1] - b[1], a[2] - b[2])
        if a[0] != b[0] or d > tol:
            if first_bad is None:
                first_bad = i
        elif d > max_dev:
            max_dev = d
    exact = first_bad is None and len(ours) == len(ref)
    if exact:
        print(f"MATCH: identical sequences (max deviation {max_dev:.5f})")
        return 0

    if first_bad is None:
        first_bad = n
    print(f"MISMATCH: first difference at stitch index {first_bad} (of ours {len(ours)}, ref {len(ref)})")
    lo = max(0, first_bad - 2)
    for i in range(lo, min(max(len(ours), len(ref)), first_bad + show)):
        a = ours[i] if i < len(ours) else None
        b = ref[i] if i < len(ref) else None
        fa = f"{a[0]:<12} {a[1]:9.3f} {a[2]:9.3f}" if a else " " * 32
        fb = f"{b[0]:<12} {b[1]:9.3f} {b[2]:9.3f}" if b else ""
        mark = "  " if (a and b and a[0] == b[0] and math.hypot(a[1] - b[1], a[2] - b[2]) <= tol) else "!!"
        print(f"  {i:6d} {mark} {fa} | {fb}")

    # Looser, order-independent similarity per colour block: how far is each
    # of our stitches from the nearest reference stitch and vice versa.
    ob, rb = blocks(ours), blocks(ref)
    print(f"colour blocks: ours {len(ob)}, ref {len(rb)}")
    for i in range(min(len(ob), len(rb))):
        a = [r for r in ob[i] if r[0] == "STITCH"]
        b = [r for r in rb[i] if r[0] == "STITCH"]
        if not a or not b:
            print(f"  block {i}: ours {len(a)} stitches, ref {len(b)}")
            continue
        step_a = max(1, len(a) // 400)
        step_b = max(1, len(b) // 400)
        da = [nearest_dist(p, b) for p in a[::step_a]]
        db = [nearest_dist(p, a) for p in b[::step_b]]
        print(f"  block {i}: ours {len(a)} stitches, ref {len(b)}; "
              f"mean/max dist to nearest ref stitch {sum(da)/len(da):.2f}/{max(da):.2f}, "
              f"ref->ours {sum(db)/len(db):.2f}/{max(db):.2f} (1/10 mm)")
    return 1


if __name__ == "__main__":
    sys.exit(main())
