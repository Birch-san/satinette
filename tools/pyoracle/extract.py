"""Extract the PYZ (pure-python modules) of the installed Ink/Stitch PyInstaller bundle into ./pyz/
as .pyc files usable by python3.12. Reads the local binary only."""
import os, struct, zlib, marshal, sys, importlib.util
EXE = os.path.expanduser("~/Library/Application Support/org.inkscape.Inkscape/config/inkscape/extensions/inkstitch/inkstitch.app/Contents/MacOS/inkstitch")
data = open(EXE, "rb").read()
MAGIC = b"MEI\014\013\012\013\016"
pos = data.rfind(MAGIC)
assert pos >= 0
# cookie: magic(8) len(4) toc(4) toclen(4) pyver(4) pylibname(64)
pkglen, toc, toclen, pyver = struct.unpack("!IIII", data[pos+8:pos+24])
end = pos + 24 + 64
start = end - pkglen
toc_data = data[start+toc:start+toc+toclen]
entries = []
p = 0
while p < len(toc_data):
    (elen,) = struct.unpack("!I", toc_data[p:p+4])
    epos, clen, ulen, cflag, typ = struct.unpack("!IIIBc", toc_data[p+4:p+18])
    name = toc_data[p+18:p+elen].rstrip(b"\0").decode()
    entries.append((name, epos, clen, ulen, cflag, typ))
    p += elen
pyz = [e for e in entries if e[5] == b"z"]
print("entries", len(entries), "pyz", [e[0] for e in pyz])
name, epos, clen, ulen, cflag, typ = pyz[0]
blob = data[start+epos:start+epos+clen]
assert blob[:4] == b"PYZ\0"
(toc_off,) = struct.unpack("!i", blob[8:12])
toc = marshal.loads(blob[toc_off:])
if isinstance(toc, list): toc = dict(toc)
out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "pyz")
pyc_magic = importlib.util.MAGIC_NUMBER
n = 0
for modname, val in toc.items():
    ispkg, off, ln = val[0], val[1], val[2]
    try:
        raw = zlib.decompress(blob[off:off+ln])
    except zlib.error:
        print('skip', modname); continue
    parts = modname.split(".")
    if ispkg == 1:
        path = os.path.join(out, *parts, "__init__.pyc")
    else:
        path = os.path.join(out, *parts[:-1], parts[-1] + ".pyc")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(pyc_magic + b"\0" * 12 + raw)
    n += 1
print("wrote", n)
