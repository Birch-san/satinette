#!/usr/bin/env python3
"""Write the licences of every crate linked into the app, and of GEOS, as one text file.

    tools/third-party-licenses.py OUT.txt [target triple]

Release builds ship this file. Needs only cargo and the crates' sources, which a build has already fetched.
"""
import json
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
NAMES = ("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE")


def linked_packages(target):
    command = ["cargo", "metadata", "--format-version", "1", "--locked"]
    if target:
        command += ["--filter-platform", target]
    meta = json.loads(subprocess.run(command, cwd=ROOT, check=True, stdout=subprocess.PIPE).stdout)
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    todo = [p["id"] for p in meta["packages"] if p["name"] == "satinette"]
    seen = set()
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        # normal dependencies only: build and test tools are not in the app
        todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    return sorted((packages[i] for i in seen if packages[i]["source"]), key=lambda p: (p["name"], p["version"]))


def licence_files(folder):
    for base, folders, files in os.walk(folder):
        depth = os.path.relpath(base, folder).count(os.sep)
        if depth > 1:
            folders[:] = []
        for name in sorted(files):
            # font licences sit beside the fonts as Name.txt
            if name.upper().startswith(NAMES) or (name.endswith(".txt") and os.path.basename(base) == "fonts"):
                yield os.path.join(base, name)


def main():
    out, target = sys.argv[1], sys.argv[2] if len(sys.argv) > 2 else None
    texts = {}  # text -> who it covers, so shared texts appear once
    lines = ["Satinette contains the following third-party software.",
             "Its own licence is GPL-3.0-or-later; see LICENSE and CREDITS.md.", ""]
    for p in linked_packages(target):
        who = "%s %s" % (p["name"], p["version"])
        lines.append("%s (%s) %s" % (who, p["license"] or "see its licence file", p["repository"] or ""))
        found = False
        for path in licence_files(os.path.dirname(p["manifest_path"])):
            with open(path, encoding="utf-8", errors="replace") as f:
                texts.setdefault(f.read().strip(), []).append(who)
            found = True
        if not found:
            authors = ", ".join(p["authors"]) or "its authors"
            lines.append("    (no licence file in the package; copyright %s)" % authors)
    lines.append("GEOS 3.13.1 (LGPL-2.1-or-later) https://libgeos.org")
    with open(os.path.join(ROOT, "vendor/geos-src/source/COPYING"), encoding="utf-8") as f:
        texts.setdefault(f.read().strip(), []).append("GEOS 3.13.1")
    with open(out, "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
        for text, who in texts.items():
            f.write("\n%s\n%s\n%s\n\n%s\n" % ("=" * 78, ", ".join(dict.fromkeys(who)), "=" * 78, text))


if __name__ == "__main__":
    main()
