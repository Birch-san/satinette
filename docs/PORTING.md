# Shared brief for workers porting Ink/Stitch to Rust

## What we are building
A Rust workspace (this repository) that re-implements the
Ink/Stitch embroidery engine (GPL-3.0-or-later; keep that licence, credit the
original in module docs) so it can be driven from Affinity instead of Inkscape.

## Where things are
Paths beginning `../inkstitch-scratch/` are a folder beside this repository for reference sources, experiments and oracle
output. It is not published. To port something, unpack the Ink/Stitch v3.3.0 and pystitch 1.0.1 sources there.

- Reference Python source, **the version to port**: `../inkstitch-scratch/inkstitch-v3.3.0/lib/`
  (v3.3.0; matches the installed binary used as oracle). Do NOT port from
  Ink/Stitch's main branch (it has drifted).
- pystitch source (embroidery file formats): `../inkstitch-scratch/pystitch-src/pystitch/`
- inkex (Inkscape extension library, path/transform/bezier semantics):
  `/Applications/Inkscape.app/Contents/Resources/share/inkscape/extensions/inkex/`
- Rust workspace: this repository
  - `crates/inkstitch-core/src/`: `geom.rs` (Point, Affine, polyline linear referencing, SubPath/superpath,
    inkex-compatible `flatten`), `design.rs` (host-neutral input model: Design / SourceObject / Paint / Command / Marker / Metadata),
    `params.rs` (`ParamAccess` trait = Python `get_*_param`; `_mm` params come back in px), `plan.rs`
    (Stitch, Tags bitset, StitchGroup, ColorBlock, StitchPlan, `stitch_groups_to_stitch_plan`), `lock.rs`,
    `svgpath.rs` (path data parser → superpath), `kernel.rs` (helpers over the `geos` crate),
    `elements/mod.rs` (Element, dispatch to `elements/{fill,stroke,satin}.rs`, `embroider`, `next_stitch`), `error.rs`.
  - READ those files before writing code; reuse them, don't duplicate.
- Fixtures are synthetic shapes. Never commit anyone's artwork.
- Scratch area for your experiments, test SVGs, oracle output: `../inkstitch-scratch/<your-topic>/` (create it).

## The oracle
The real Ink/Stitch v3.3.0 runs headless:

    IS="$HOME/Library/Application Support/org.inkscape.Inkscape/config/inkscape/extensions/inkstitch/inkstitch.app/Contents/MacOS/inkstitch"
    "$IS" --extension=output --format=csv  some.svg > ref.csv 2> ref.err     # stitch plan, coordinates in 1/10 mm, origin at bbox centre
    "$IS" --extension=output --format=jef  some.svg > ref.jef

**Every SVG you author must contain `<metadata><inkstitch:inkstitch_svg_version>4</inkstitch:inkstitch_svg_version></metadata>` in the root `<svg>`** (with `xmlns:inkstitch="http://inkstitch.org/namespace"`), otherwise the oracle pops a blocking dialog on the user's screen and hangs. Always run it with `< /dev/null` and a timeout (`perl -e 'alarm 60; exec @ARGV' "$IS" ...`), and kill any oracle process you leave behind.

**Use `tools/oracle.sh csv|jef file.svg` rather than calling `$IS` directly.** Ink/Stitch caches stitch groups on disk
(`~/Library/Application Support/inkstitch/cache`) and the cache returns stale results: the user's own Inkscape
sessions left entries that came back for their real artwork, and one run's entries leaked into a later run on a
different file. Both made correct ports look wrong (and could make wrong ones look right). The wrapper gives each run
an empty private HOME (hence an empty cache), stdin from /dev/null and a timeout.

(~3 s per run. CSV rows starting with `*` are `index, command, x, y`.) Use it constantly: write a small SVG exercising
one feature/parameter combination, run the oracle, run ours, compare with
`tools/csvdiff.py ours.csv ref.csv`.
Ink/Stitch SVG conventions: user units are px at 96 dpi when the root has no viewBox (simplest for tests: `<svg xmlns=... width="400" height="400">`),
parameters are attributes in the `http://inkstitch.org/namespace` namespace (`inkstitch:running_stitch_length_mm="2"`).
Our side (once the peers' crates land): `cargo run -q -p stitchctl -- convert in.svg --format csv -o ours.csv`.
If `stitchctl`/`svg-input` are not usable yet, build `Design` values by hand in Rust tests instead.

## Fidelity target
Port the algorithm faithfully — same structure, same order of operations, same constants and defaults — so that output
matches the oracle stitch-for-stitch wherever the algorithm is deterministic arithmetic. Where exact parity is impractical
(e.g. tie-breaking inside networkx/GEOS internals), match as closely as possible and SAY SO in your final report
(which cases, how far off). Do not invent behaviour; when unsure read the Python again. Port every parameter the Python
reads (defaults included), even ones the samples do not use.

## Conventions
- Units: everything inside the engine is px (96/inch). `PIXELS_PER_MM = 96/25.4`.
- shapely == GEOS. Use the `geos` crate (already a dependency, statically built) via `crate::kernel` for buffer /
  offset_curve / boolean ops / make_valid / nearest_points / prepared geometry / STRtree, so results match shapely.
  For linear referencing on plain polylines prefer `geom::{interpolate, project, substring}` (no FFI).
  shapely defaults to remember: `buffer(d)` uses quad_segs=16 (resolution), round joins/caps; `offset_curve` default
  quad_segs=16, join round, mitre_limit 5; `simplify(tol)` defaults to preserve_topology=True.
- networkx: re-implement the specific algorithm used; watch out for iteration order (Python dicts are insertion-ordered) since it affects results.
- Python `random`: check `lib/utils/prng.py` — Ink/Stitch uses its own deterministic hash-based PRNG for most stitch randomisation; port it exactly.
- No `unsafe`. No panics on bad user geometry: return `crate::error::Error` (use `Element::fatal` for user-facing element errors).
  Avoid `unwrap()` on anything derived from user input.
- Performance matters (the result feeds a live preview): avoid quadratic loops where the Python used an index, avoid
  needless allocation in inner loops, keep data in flat `Vec<Point>`. Don't micro-optimise at the cost of fidelity.
- Keep modules focused; add unit tests next to the code (`#[cfg(test)]`) with expected values taken from the oracle.
- Several workers edit this workspace at the same time. ONLY create/modify the files assigned to you. If you need a
  change in a shared file (`geom.rs`, `plan.rs`, `kernel.rs`, `elements/mod.rs`, `lib.rs`, `Cargo.toml`), make the
  smallest additive edit (a new function / a `pub mod` line / a dependency) and mention it in your report. Never
  reformat or reorganise files you do not own. Do not run `cargo fmt` on the whole workspace.
- Do not `git commit`, do not touch git state. Do not write outside the workspace and the scratch area.
- `cargo build`/`cargo test -p <your crate>` must pass when you finish (other crates may be mid-edit by peers; if a
  peer's file breaks the build, wait a minute and retry rather than "fixing" their file).

## Your final report (it is read by the coordinating agent, not the user)
State: files written; what is ported and verified against the oracle (with the concrete comparisons you ran and their
results); what is ported but unverified; what is NOT ported; known deviations; any edits to shared files.
Be precise and honest — an unverified claim of parity is worse than a stated gap.

## Foundations now available (read the source; every public fn is documented)
- `crate::utils::{geometry, prng, smoothing, clamp_path, list, string}` — ports of `lib/utils/*.py`.
  `geometry`: `cut`, `cut_multiple`, `roll_linear_ring`, `reverse_line_string`, `ensure_multi_line_string(_points)`,
  `ensure_geometry_collection`, `ensure_multi_polygon`, `ensure_multi_point`, `ensure_polygon`, `offset_points`,
  `line_interpolate` (GEOS-exact arithmetic), `segmentize`, `remove_duplicate_points`, …
  `prng`: bit-exact port (seeds are "/"-joined strings: Python `f(seed, "x")` → `f(&join_args(&[&seed, &"x"]))`; floats in seeds need `PyFloat`).
- `crate::stitches::running_stitch` — `running_stitch`, `even_running_stitch`, `random_running_stitch`, `bean_stitch`,
  `zigzag_stitch`, `split_segment_*`, `AngleInterval`, … verified stitch-for-stitch against the oracle (27 fixtures).
- `crate::stitches::utils::stitches::{apply_stitches, filter_small_stitches}`.
- Test helpers for oracle comparisons: `crates/inkstitch-core/tests/common/mod.rs` (documented at the top) and the
  example test `tests/running_stitch_oracle.rs`. Fixture generator example: `../inkstitch-scratch/foundations/gen.py`.
- Python-parity gotchas in `geom::Point`: Python `unit()` returns (0,0) for a zero vector and divides → use `unit_py()`;
  Python `p / k` is `p * (1.0/k)` → use `div_py(k)`; Python `a * b` on two points is `a.dot(b)`.
- `plan::Stitch` has a `source` field: build stitches with `Stitch::new/at/tagged` or `..Stitch::new(x, y)`, not full literals.

## GEOS version
The workspace now builds GEOS 3.13.1 statically (vendor/geos-src), the same release the oracle's shapely uses, so
overlay/buffer/offset results — including the number and order of pieces in collections — should match shapely.
`utils/clamp_path.rs` still contains a normalisation step for newer GEOS; it is inert on 3.13.
To see exactly what the oracle's own GEOS returns for an operation:
`python3 ../inkstitch-scratch/foundations/geos313.py <Op> 'WKT A' ['WKT B']`.
