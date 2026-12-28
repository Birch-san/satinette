#!/usr/bin/env python3
"""Convert a GIMP palette (.gpl, the format of Ink/Stitch's thread palettes) to an
Adobe Swatch Exchange file (.ase), which Affinity can import:
Swatches panel > panel menu > Import Palette.

    tools/gpl_to_ase.py "InkStitch Madeira Rayon.gpl" "palettes/Madeira Rayon.ase"
    tools/gpl_to_ase.py IN.gpl OUT.ase --only 1800,1801,1838     (just these threads, in this order)

Ink/Stitch writes swatch names as "Colour Name  Number"; they become "Number Colour Name"
so that swatches sort and search by thread number.
"""
import re
import struct
import sys


def read_gpl(path):
    swatches = []
    with open(path, encoding="utf-8") as f:
        if f.readline().strip() != "GIMP Palette":
            sys.exit(f"{path}: not a GIMP palette")
        for line in f:
            line = line.strip()
            if not line or line.startswith("#") or re.match(r"^(Name|Columns):", line):
                continue
            m = re.match(r"^(\d+)\s+(\d+)\s+(\d+)\s*(.*)$", line)
            if not m:
                sys.exit(f"{path}: cannot read line {line!r}")
            r, g, b = (int(v) for v in m.group(1, 2, 3))
            name = " ".join(m.group(4).split())
            n = re.match(r"^(.*?)\s+(\S*\d\S*)$", name)
            if n:
                name = f"{n.group(2)} {n.group(1)}"
            swatches.append((name, r, g, b))
    return swatches


def ase_name(name):
    encoded = (name + "\0").encode("utf-16-be")
    return struct.pack(">H", len(encoded) // 2) + encoded


def write_ase(path, swatches):
    blocks = []
    for name, r, g, b in swatches:
        # colour type 2 = "normal" (not a global or spot colour)
        body = ase_name(name) + b"RGB " + struct.pack(">fff", r / 255, g / 255, b / 255) + struct.pack(">H", 2)
        blocks.append(struct.pack(">HI", 0x0001, len(body)) + body)
    with open(path, "wb") as f:
        f.write(b"ASEF" + struct.pack(">HHI", 1, 0, len(blocks)))
        f.writelines(blocks)


def main():
    args = sys.argv[1:]
    only = None
    if len(args) == 4 and args[2] == "--only":
        only = [n.strip() for n in args[3].split(",") if n.strip()]
        args = args[:2]
    if len(args) != 2:
        sys.exit(__doc__)
    swatches = read_gpl(args[0])
    if only is not None:
        by_number = {name.split(" ", 1)[0]: s for s in swatches for name in [s[0]]}
        missing = [n for n in only if n not in by_number]
        if missing:
            sys.exit(f"not in {args[0]}: {', '.join(missing)}")
        swatches = [by_number[n] for n in only]
    write_ase(args[1], swatches)
    print(f"{len(swatches)} swatches -> {args[1]}")


if __name__ == "__main__":
    main()
