# Credits

Satinette is not made, endorsed or supported by the Ink/Stitch project, Inkscape, Canva or
Affinity, or any embroidery machine maker. Their names are used only to say what it works with.

The whole is licensed **GPL-3.0-or-later** (see [LICENSE](LICENSE)), because most of the engine is derived from Ink/Stitch.

## Ink/Stitch

The stitch engine is a Rust port of [Ink/Stitch](https://inkstitch.org) 3.3.0
([source](https://github.com/inkstitch/inkstitch)), copyright © the Ink/Stitch authors, GPL-3.0-or-later. Everything good
about how fills, satins and lines are sewn here started there. Ported or taken from it:

- the algorithms for lines, satin columns, fills, underlays, lock stitches, the stitch plan, auto-route and lettering
  (`crates/inkstitch-core`, `crates/svg-input`);
- the parameters, with their names, defaults and descriptions (`crates/inkstitch-core/src/params_schema.json`);
- the tartan palettes' notation, for which Ink/Stitch in turn credits [pyTartan](https://github.com/clsn/pyTartan);
- the meander tiles (`crates/inkstitch-core/tiles`) and thread palettes (`crates/thread-palettes/palettes`, `palettes/`).

The features that are not from Ink/Stitch are listed in [docs/features.md](docs/features.md). Please don't take problems with
Satinette to the Ink/Stitch project.

The lettering fonts are **not** included: they are read from your own Ink/Stitch installation. Each has its own licence
(shown in the app) and its own designer to thank.

## Inkscape's inkex

`crates/svg-input` and parts of `crates/inkstitch-core` (`geom.rs`, `svgpath.rs`, `tiles.rs`) reproduce the path, arc,
Bézier, transform, unit and style handling of [inkex](https://gitlab.com/inkscape/extensions), Inkscape's Python extension
library, and are derived from it. GPL-2.0-or-later. Copyright © 2005 Aaron Spike; 2006 Jean-Francois Barraud; 2010 Alvin
Penner; 2010 Nick Drobchenko; 2018, 2020 Martin Owens; 2023 Jonathan Neuhauser; and the Inkscape extensions contributors.

## pystitch and pyembroidery

`crates/emb-formats` (the PES, DST, JEF, EXP, VP3, XXX and CSV files) is a port of
[pystitch](https://github.com/inkstitch/pystitch) 1.0.1, the Ink/Stitch project's fork of
[pyembroidery](https://github.com/EmbroidePy/pyembroidery) by Tatarize. MIT licence:

> Copyright (c) 2018
>
> Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
> documentation files (the "Software"), to deal in the Software without restriction, including without limitation the
> rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
> persons to whom the Software is furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
> Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
> WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
> COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
> OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

## Geometry

- [GEOS](https://libgeos.org) 3.13.1, LGPL-2.1-or-later, is built from its release sources and linked statically. The
  build scripts here let you rebuild the app with a changed GEOS. `tartan_fill.rs` also contains a port of its smallest
  enclosing circle (© Refractions Research, Vivid Solutions).
- `vendor/geos-src` is a modified copy of the [geos-src](https://github.com/georust/geos) crate by Gaute Hope (MIT; its
  licence is beside it).
- Some small functions reproduce, step for step, what Ink/Stitch gets from these Python libraries, so that results agree
  to the last bit: [Shapely](https://github.com/shapely/shapely) (BSD-3-Clause), [NetworkX](https://networkx.org)
  (BSD-3-Clause, © 2004–2026 NetworkX Developers, Aric Hagberg, Dan Schult, Pieter Swart), [NumPy](https://numpy.org)
  (BSD-3-Clause, © 2005–2024 NumPy Developers), [trimesh](https://trimesh.org) (MIT, © 2023 Michael Dawson-Haggerty) and
  [CPython](https://www.python.org) (PSF-2.0, © Python Software Foundation).

## The app

The window is made with [egui](https://github.com/emilk/egui) and [wgpu](https://wgpu.rs). Released apps contain a
`THIRD-PARTY-LICENSES.txt` with the licence of every library inside; `tools/third-party-licenses.py` makes it.

Depth maps for relief fills are pictures you make yourself. [docs/depth-maps.md](docs/depth-maps.md) suggests
[Depth Anything 3](https://github.com/ByteDance-Seed/depth-anything-3); neither it nor any model is included or needed.
