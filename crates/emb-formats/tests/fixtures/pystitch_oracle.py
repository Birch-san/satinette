#!/usr/bin/env python3
"""Reference outputs for the emb-formats tests, straight from pystitch.

    pystitch_oracle.py write  CASE.plan [...]      -> CASE.csv, .pes, .dst, .jef, .exp, .vp3, .xxx next to each plan
    pystitch_oracle.py random OUT_DIR COUNT [SEED] -> random plans + their outputs
    pystitch_oracle.py encode CASE.pat [...]       -> CASE.csv, CASE.jef next to each pattern
    pystitch_oracle.py random-pat OUT_DIR COUNT [SEED]
    pystitch_oracle.py read   FILE.jef [...]       -> FILE.read.csv: pystitch.read() of the JEF, dumped as CSV

Needs the pystitch 1.0.1 sources on PYTHONPATH (or in $PYSTITCH_SRC).

`write` replays Ink/Stitch v3.3.0 `lib/output.py:write_embroidery_file` on a
stitch plan given as a text file:

    name <document name>                 (optional)
    origin <x> <y>                       (optional: the design's origin command)
    stop_position <x> <y>                (optional)
    rotate <degrees>                     (optional, rotate_on_export)
    set <key> <python literal>           (extra pystitch settings, as --key=value would give)
    block <rrggbb>                       (starts a colour block)
    s|j|t|c|p <x> <y>                    (stitch | jump | trim | color_change | stop, px)

`encode` runs the encoder alone (EmbPattern.get_normalized_pattern) on a raw
command list, then writes the result with the CSV writer and the JEF writer
(trims on), neither re-encoding:

    enc <key> <python literal>           (Transcoder settings; translate/scale take "x y")
    thread <rrggbb>
    c <command word> <x> <y>

Floats are written with repr() so both sides see the same doubles.
"""
import ast
import os
import random
import sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), *[".."] * 4))
sys.path.insert(0, os.environ.get("PYSTITCH_SRC", ROOT + "/../inkstitch-scratch/pystitch-src"))
import pystitch  # noqa: E402



def _thread_or_filler(self, index):
    """pystitch fills missing threads with a random colour; use the same
    reproducible stand-in as the Rust port (EmbPattern::get_random_thread)."""
    if len(self.threadlist) > index:
        return self.threadlist[index]
    m = (1 << 64) - 1
    h = ((index + 1) * 0x9E3779B97F4A7C15) & m
    h ^= h >> 29
    h = (h * 0xBF58476D1CE4E5B9) & m
    h ^= h >> 32
    thread = pystitch.EmbThread()
    thread.set(h & 0xFFFFFF)
    thread.description = "Random"
    return thread


pystitch.EmbPattern.get_thread_or_filler = _thread_or_filler

PIXELS_PER_MM = 96 / 25.4
DATE = "20240229123456"
KIND = {"s": pystitch.NEEDLE_AT, "j": pystitch.JUMP, "t": pystitch.TRIM, "c": pystitch.COLOR_CHANGE, "p": pystitch.STOP}


def parse(path):
    plan = dict(name="", origin=None, stop_position=None, rotate=0, settings={}, blocks=[])
    with open(path) as f:
        for line in f:
            line = line.rstrip("\n")
            if not line or line.startswith("#"):
                continue
            key, _, rest = line.partition(" ")
            if key == "name":
                plan["name"] = rest
            elif key in ("origin", "stop_position"):
                plan[key] = tuple(float(v) for v in rest.split())
            elif key == "rotate":
                plan["rotate"] = float(rest)
            elif key == "set":
                k, _, v = rest.partition(" ")
                plan["settings"][k] = ast.literal_eval(v) if v != "inf" else float("inf")
            elif key == "block":
                plan["blocks"].append((int(rest, 16), []))
            else:
                x, y = rest.split()
                plan["blocks"][-1][1].append((key, float(x), float(y)))
    return plan


def write(plan, file_path, extra):
    """lib/output.py write_embroidery_file, with the plan standing in for the StitchPlan and the svg."""
    scale = 10 / PIXELS_PER_MM

    if plan["origin"] is not None:
        origin = plan["origin"]
    else:
        xs = [s[1] for _, b in plan["blocks"] for s in b]
        ys = [s[2] for _, b in plan["blocks"] for s in b]
        origin = ((max(xs) + min(xs)) / 2, (max(ys) + min(ys)) / 2)

    pattern = pystitch.EmbPattern()
    pattern.extras['name'] = os.path.splitext(plan["name"])[0]

    last = (0, 0)
    for rgb, stitches in plan["blocks"]:
        pattern.add_thread({"name": None, "id": None, "manufacturer": None, "description": None, "chart": None, "rgb": rgb})
        for kind, x, y in stitches:
            if kind == "p" and plan["stop_position"] is not None:
                pattern.add_stitch_absolute(pystitch.JUMP, plan["stop_position"][0], plan["stop_position"][1])
            pattern.add_stitch_absolute(KIND[kind], x, y)
            last = (x, y)
    pattern.add_stitch_absolute(pystitch.END, last[0], last[1])

    settings = dict(extra)
    settings["rotate"] = plan["rotate"]
    settings.update(plan["settings"])
    forced = {
        "translate": (origin[0] * -1, origin[1] * -1),
        "scale": (scale, scale),
        "full_jump": True,
        "trims": True,
    }
    # The real function overrides these unconditionally; a `set` line may
    # still replace them here so the tests can reach the other encoder paths.
    for k, v in forced.items():
        if k not in plan["settings"]:
            settings[k] = v
    settings['encode'] = True
    if file_path.endswith('.csv'):
        for k, v in (('max_stitch', float('inf')), ('max_jump', float('inf')), ('explicit_trim', False)):
            if k not in plan["settings"]:
                settings[k] = v
    pystitch.write(pattern, file_path, settings)


FORMATS = ("pes", "dst", "jef", "exp", "vp3", "xxx")


def write_case(path):
    plan = parse(path)
    base = os.path.splitext(path)[0]
    for ext in ("csv",) + FORMATS:
        if os.path.exists(base + "." + ext):
            os.remove(base + "." + ext)
    write(plan, base + ".csv", {})
    for ext in FORMATS:
        try:
            write(plan, base + "." + ext, {"date": DATE})
        except Exception as e:
            # pystitch itself fails on some degenerate plans (the JEF writer
            # needs at least one thread). Leave no file: the port must fail too.
            if os.path.exists(base + "." + ext):
                os.remove(base + "." + ext)
            print("pystitch cannot write %s as %s: %r" % (path, ext, e), file=sys.stderr)


def fmt(v):
    return repr(float(v))


def random_plan(rng, index):
    lines = []
    lines.append("name case %d.svg" % index)
    x = rng.uniform(-200, 800)
    y = rng.uniform(-200, 800)
    grid = rng.random() < 0.25  # integer px coordinates
    if grid:
        x, y = round(x), round(y)

    def step(big=False):
        nonlocal x, y
        r = rng.random()
        if big or r < 0.06:
            d = rng.choice([60, 150, 400, 900])
        elif r < 0.12:
            d = 0
        else:
            d = rng.choice([1, 4, 8, 12, 30])
        x += rng.uniform(-d, d)
        y += rng.uniform(-d, d)
        if rng.random() < 0.1:
            x += rng.choice([-1, 1]) * rng.choice([48.0, 48.2, 96.0, 192.5])  # near the 127-unit limit
        if grid:
            x, y = round(x), round(y)

    first_point = (x, y)
    if rng.random() < 0.15:
        lines.append("origin %s %s" % (fmt(x), fmt(y)) if rng.random() < 0.5 else "origin %s %s" % (fmt(rng.uniform(0, 400)), fmt(rng.uniform(0, 400))))
    if rng.random() < 0.3:
        lines.append("stop_position %s %s" % (fmt(rng.uniform(-100, 600)), fmt(rng.uniform(-100, 600))))
    if rng.random() < 0.15:
        lines.append("rotate %s" % fmt(rng.choice([90, 180, 270, 0, 33.3])))
    r = rng.random()
    if r < 0.05:
        lines.append("set tie_on True")
        lines.append("set tie_off True")
    elif r < 0.10:
        lines.append("set explicit_trim True")
    elif r < 0.14:
        lines.append("set trims False")
    elif r < 0.18:
        lines.append("set max_stitch %s" % fmt(rng.choice([30, 60.5, 100])))
        lines.append("set max_jump %s" % fmt(rng.choice([40, 121, 127])))
    elif r < 0.21:
        lines.append("set full_jump False")
    elif r < 0.24:
        lines.append("set round True")
    elif r < 0.27:
        lines.append("set trim_at %d" % rng.choice([1, 2, 5]))
    elif r < 0.30:
        lines.append("set long_stitch_contingency %d" % rng.choice([0xF0, 0xF1, 0xF2]))

    palette = [0x000000, 0xFFFFFF, 0xFF0000, 0x00FF00, 0x0000FF, 0x939DC3, 0x515E97, 0x2C356B, 0x2A2829, 0xEC56A8,
               0x9772FE, 0xF3F1C1, 0xF0EEC0, 0x5E5E5E, 0x82A92F, 0xFCE9DB, 0xAB76B3, 0xEFD39A, 0xD2E4C9, 0x010101]
    nblocks = rng.choice([1, 1, 2, 3, 4, 7])
    prev_color = None
    for b in range(nblocks):
        color = rng.choice(palette) if rng.random() < 0.8 else rng.getrandbits(24)
        if color == prev_color and rng.random() < 0.7:
            color = rng.choice(palette)
        prev_color = color
        lines.append("block %06x" % color)
        emitted = 0
        # Ink/Stitch starts every block with a jump to its first stitch; sometimes leave it out.
        if rng.random() < 0.8:
            lines.append("j %s %s" % (fmt(x), fmt(y)))
        for _ in range(rng.choice([0, 1, 2, 5, 12, 25])):
            lines.append("s %s %s" % (fmt(x), fmt(y)))
            emitted += 1
            r = rng.random()
            if r < 0.08:
                lines.append("t %s %s" % (fmt(x), fmt(y)))
                step(big=rng.random() < 0.6)
                if rng.random() < 0.85:
                    lines.append("j %s %s" % (fmt(x), fmt(y)))
            elif r < 0.12:
                lines.append("p %s %s" % (fmt(x), fmt(y)))
                if rng.random() < 0.5:
                    step()
                    lines.append("j %s %s" % (fmt(x), fmt(y)))
            elif r < 0.15:
                lines.append("t %s %s" % (fmt(x), fmt(y)))
                lines.append("p %s %s" % (fmt(x), fmt(y)))
                step()
                lines.append("j %s %s" % (fmt(x), fmt(y)))
            elif r < 0.18:
                step(big=True)
                lines.append("j %s %s" % (fmt(x), fmt(y)))
                if rng.random() < 0.3:
                    step()
                    lines.append("j %s %s" % (fmt(x), fmt(y)))
            else:
                step()
        last_block = b == nblocks - 1
        if (not last_block and rng.random() < 0.95) or (last_block and rng.random() < 0.1):
            lines.append("c %s %s" % (fmt(x), fmt(y)))
            if rng.random() < 0.05:
                lines.append("c %s %s" % (fmt(x), fmt(y)))
        step(big=rng.random() < 0.5)
    if not any(l[:2] in ("s ", "j ", "t ", "c ", "p ") for l in lines):
        lines.append("s %s %s" % (fmt(first_point[0]), fmt(first_point[1])))
    return "\n".join(lines) + "\n"


def encode_case(path):
    pattern = pystitch.EmbPattern()
    settings = {}
    with open(path) as f:
        for line in f:
            line = line.rstrip("\n")
            if not line or line.startswith("#"):
                continue
            key, _, rest = line.partition(" ")
            if key == "enc":
                k, _, v = rest.partition(" ")
                if k in ("translate", "scale"):
                    settings[k] = tuple(float(q) for q in v.split())
                else:
                    settings[k] = float("inf") if v == "inf" else ast.literal_eval(v)
            elif key == "thread":
                pattern.add_thread(int(rest, 16))
            elif key == "c":
                cmd, x, y = rest.split()
                pattern.add_stitch_absolute(int(cmd), float(x), float(y))
    base = os.path.splitext(path)[0]
    for ext in (".csv", ".jef"):
        if os.path.exists(base + ext):
            os.remove(base + ext)
    encoded = pattern.get_normalized_pattern(settings)
    pystitch.write(encoded, base + ".csv", {"encode": False})
    try:
        pystitch.write(encoded, base + ".jef", {"encode": False, "trims": True, "date": DATE})
    except Exception as e:
        if os.path.exists(base + ".jef"):
            os.remove(base + ".jef")
        print("pystitch cannot write %s as JEF: %r" % (path, e), file=sys.stderr)


def random_pattern(rng):
    from pystitch import EmbConstant as C
    lines = []
    if rng.random() < 0.7:
        lines.append("enc max_stitch %s" % fmt(rng.choice([127, 121, 40.5, 12])))
    if rng.random() < 0.7:
        lines.append("enc max_jump %s" % fmt(rng.choice([127, 121, 60, 500])))
    for key in ("full_jump", "round", "explicit_trim", "tie_on", "tie_off", "writes_speeds"):
        if rng.random() < 0.4:
            lines.append("enc %s %s" % (key, rng.random() < 0.6))
    if rng.random() < 0.4:
        lines.append("enc needle_count %d" % rng.choice([1, 2, 3, 5, 15]))
    if rng.random() < 0.4:
        lines.append("enc thread_change_command %d" % rng.choice([C.COLOR_CHANGE, C.NEEDLE_SET, C.STOP]))
    if rng.random() < 0.5:
        lines.append("enc sequin_contingency %d" % rng.choice(
            [C.CONTINGENCY_SEQUIN_UTILIZE, C.CONTINGENCY_SEQUIN_JUMP, C.CONTINGENCY_SEQUIN_STITCH, C.CONTINGENCY_SEQUIN_REMOVE]))
    if rng.random() < 0.5:
        lines.append("enc long_stitch_contingency %d" % rng.choice(
            [C.CONTINGENCY_LONG_STITCH_NONE, C.CONTINGENCY_LONG_STITCH_JUMP_NEEDLE, C.CONTINGENCY_LONG_STITCH_SEW_TO]))
    if rng.random() < 0.5:
        lines.append("enc translate %s %s" % (fmt(rng.uniform(-300, 300)), fmt(rng.uniform(-300, 300))))
    if rng.random() < 0.5:
        sc = rng.choice([1.0, 10 / PIXELS_PER_MM, 0.5])
        lines.append("enc scale %s %s" % (fmt(sc), fmt(sc if rng.random() < 0.8 else -sc)))
    if rng.random() < 0.3:
        lines.append("enc rotate %s" % fmt(rng.choice([0, 90, 180, 45, -30.5])))
    for _ in range(rng.choice([0, 1, 2, 3, 6])):
        lines.append("thread %06x" % rng.getrandbits(24))

    sewing = [C.STITCH, C.NEEDLE_AT, C.SEW_TO]
    common = [C.JUMP, C.TRIM, C.STOP, C.COLOR_CHANGE, C.COLOR_BREAK, C.SEQUENCE_BREAK, C.STITCH_BREAK, C.SEQUIN_EJECT,
              C.SEQUIN_MODE, C.NEEDLE_SET, C.TIE_ON, C.TIE_OFF, C.FRAME_EJECT, C.SLOW, C.FAST]
    rare = [C.SET_CHANGE_SEQUENCE, C.CONTINGENCY_TIE_ON_THREE_SMALL, C.CONTINGENCY_TIE_OFF_THREE_SMALL,
            C.CONTINGENCY_TIE_ON_NONE, C.CONTINGENCY_TIE_OFF_NONE, C.OPTION_MAX_STITCH_LENGTH, C.OPTION_MAX_JUMP_LENGTH,
            C.OPTION_EXPLICIT_TRIM, C.OPTION_IMPLICIT_TRIM, C.CONTINGENCY_LONG_STITCH_NONE,
            C.CONTINGENCY_LONG_STITCH_JUMP_NEEDLE, C.CONTINGENCY_LONG_STITCH_SEW_TO, C.CONTINGENCY_SEQUIN_UTILIZE,
            C.CONTINGENCY_SEQUIN_JUMP, C.CONTINGENCY_SEQUIN_STITCH, C.CONTINGENCY_SEQUIN_REMOVE, C.MATRIX_TRANSLATE,
            C.MATRIX_SCALE_ORIGIN, C.MATRIX_ROTATE_ORIGIN, C.MATRIX_SCALE, C.MATRIX_ROTATE, C.MATRIX_RESET, 0x42, C.END]
    x = rng.uniform(-100, 100)
    y = rng.uniform(-100, 100)
    for _ in range(rng.choice([0, 1, 3, 10, 30, 60])):
        r = rng.random()
        if r < 0.6:
            cmd = rng.choice(sewing)
        elif r < 0.92:
            cmd = rng.choice(common)
        else:
            cmd = rng.choice(rare)
        d = rng.choice([0, 3, 10, 30, 130, 400])
        x += rng.uniform(-d, d)
        y += rng.uniform(-d, d)
        px, py = x, y
        if cmd in (C.OPTION_MAX_STITCH_LENGTH, C.OPTION_MAX_JUMP_LENGTH):
            px = rng.choice([127.0, 50.0, 20.5, 0.0])
        elif cmd in (C.MATRIX_SCALE_ORIGIN, C.MATRIX_SCALE):
            px, py = rng.choice([(2.0, 2.0), (0.5, 1.5), (-1.0, 1.0)])
        elif cmd in (C.MATRIX_ROTATE_ORIGIN, C.MATRIX_ROTATE):
            px = rng.choice([90.0, 30.0, -45.0])
        elif cmd == C.MATRIX_TRANSLATE:
            px, py = rng.uniform(-50, 50), rng.uniform(-50, 50)
        word = cmd
        if cmd in (C.COLOR_CHANGE, C.NEEDLE_SET, C.SET_CHANGE_SEQUENCE, C.COLOR_BREAK, C.STOP, C.STITCH) and rng.random() < 0.3:
            word = pystitch.encode_thread_change(
                cmd,
                rng.choice([None, 0, 1, 2, 7]),
                rng.choice([None, 0, 1, 4]),
                rng.choice([None, 0, 1, 2, 3]) if cmd == C.SET_CHANGE_SEQUENCE else None)
        lines.append("c %d %s %s" % (word, fmt(px), fmt(py)))
    return "\n".join(lines) + "\n"


def main(argv):
    if argv[1] == "write":
        for path in argv[2:]:
            write_case(path)
    elif argv[1] == "read":
        for path in argv[2:]:
            out = os.path.splitext(path)[0] + ".read.csv"
            try:
                pattern = pystitch.read(path)
                if any(t is None for t in pattern.threadlist):
                    raise ValueError("unconsumed colour 0 in the palette")  # the CSV writer would crash
                pystitch.write(pattern, out, {"encode": False})
            except Exception as e:
                if os.path.exists(out):
                    os.remove(out)
                print("pystitch cannot read %s: %r" % (path, e), file=sys.stderr)
    elif argv[1] == "encode":
        for path in argv[2:]:
            encode_case(path)
    elif argv[1] == "random-pat":
        out, count = argv[2], int(argv[3])
        rng = random.Random(int(argv[4]) if len(argv) > 4 else 1)
        os.makedirs(out, exist_ok=True)
        for i in range(count):
            path = os.path.join(out, "p%04d.pat" % i)
            with open(path, "w") as f:
                f.write(random_pattern(rng))
            try:
                encode_case(path)
            except Exception as e:
                print("pystitch cannot encode %s: %r" % (path, e), file=sys.stderr)
    elif argv[1] == "random":
        out, count = argv[2], int(argv[3])
        rng = random.Random(int(argv[4]) if len(argv) > 4 else 1)
        os.makedirs(out, exist_ok=True)
        made = 0
        i = 0
        while made < count:
            i += 1
            text = random_plan(rng, i)
            path = os.path.join(out, "r%04d.plan" % made)
            with open(path, "w") as f:
                f.write(text)
            write_case(path)
            made += 1
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv)
