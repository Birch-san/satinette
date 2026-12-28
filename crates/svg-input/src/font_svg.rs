//! Reading an Ink/Stitch lettering font's SVG (`ltr.svg` and friends): the
//! objects of each glyph layer, as Ink/Stitch's `FontVariant._load_glyphs`
//! and `Glyph` take them (port of `lib/lettering/font_variant.py` and
//! `glyph.py`, v3.3.0, GPL-3.0-or-later, © Ink/Stitch authors).

use crate::dom::{Dom, NodeId, INKSCAPE_NS};
use crate::inkex_path::own_transform;
use crate::path_data::parse_path;
use crate::transform::Transform;
use crate::{units, Loader, SvgError};
use inkstitch_core::geom::Point;
use inkstitch_core::svgpath::{arc_to_cubics, PathCmd};
use inkstitch_core::design::SourceObject;

/// One glyph layer: its name (the layer label after `GlyphLayer-`) and its
/// objects, in document coordinates of the font SVG (transforms applied, the
/// SVG's viewBox not: Ink/Stitch copies the paths as they are).
pub struct FontGlyphLayer {
    pub name: String,
    pub objects: Vec<SourceObject>,
    /// Left edge of the glyph's paths before it was moved to x = 0 (`Glyph.min_x`).
    pub min_x: f64,
    /// Width of its paths (`Glyph.width`).
    pub width: f64,
}

pub struct FontSvg {
    /// y of the guide labelled "baseline" (0 without one), before the glyphs were moved.
    pub baseline: f64,
    pub glyphs: Vec<FontGlyphLayer>,
    pub warnings: Vec<String>,
}

const LAYER_PREFIX: &str = "GlyphLayer-";

/// Load the glyph layers of a font SVG, each moved so that its left edge is
/// at x = 0 and the baseline at y = 0. Paths are rewritten the way inkex
/// rewrites them on the way (absolute, transformed, six significant digits),
/// since that rounding reaches the stitches.
pub fn load_font_svg(text: &str) -> Result<FontSvg, SvgError> {
    let mut dom = Dom::parse(text)?;
    if !dom.is(dom.root, "svg") {
        return Err(SvgError::NotSvg(dom.node(dom.root).tag.clone()));
    }
    let baseline = baseline(&dom);
    // `_clean_group`: a glyph layer becomes a plain group, shown even when the layer is hidden
    let layers: Vec<_> = dom
        .subtree(dom.root)
        .into_iter()
        .filter(|&n| dom.is(n, "g") && dom.attr_ns(n, INKSCAPE_NS, "label").is_some_and(|l| l.starts_with(LAYER_PREFIX)))
        .collect();
    for &layer in &layers {
        dom.remove_attr_ns(layer, INKSCAPE_NS, "groupmode");
        dom.remove_attr_ns(layer, "", "display");
        if let Some(style) = dom.attr(layer, "style").map(str::to_string) {
            let kept: Vec<&str> = style.split(';').filter(|d| d.split(':').next().map(str::trim) != Some("display")).collect();
            dom.set_attr_ns(layer, "", "style", kept.join(";"));
        }
    }
    apply_transforms(&mut dom);
    set_style(&mut dom, &layers);
    // `Glyph._process_group`: the paths take the document's viewBox scale
    // (`get_correction_transform`), so fonts drawn in mm come out in px
    let root = dom.root;
    let viewbox = units::viewbox_transform(dom.attr(root, "width"), dom.attr(root, "height"), dom.attr(root, "viewBox"), dom.attr(root, "preserveAspectRatio"));
    // as `-Transform(str(-viewbox))`: the inverse goes through inkex's six-digit string form
    let viewbox = viewbox.inverse().and_then(|inv| inv.str_roundtrip().unwrap_or(Transform::IDENTITY).inverse()).unwrap_or(viewbox);
    for &layer in &layers {
        move_layer(&mut dom, layer, &viewbox);
    }
    // the baseline guide, in user units, converted to px
    let baseline = viewbox.apply(Point::new(0.0, baseline)).y - viewbox.apply(Point::new(0.0, 0.0)).y;
    // `Glyph`: each layer's paths measured, then moved to the origin
    let mut extents = Vec::with_capacity(layers.len());
    for &layer in &layers {
        let paths: Vec<_> = dom
            .descendants(layer)
            .into_iter()
            .filter(|&n| dom.is(n, "path") && dom.attr_ns(n, INKSCAPE_NS, "connection-end").is_none())
            .collect();
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for &n in &paths {
            if let Some((a, b)) = dom.attr(n, "d").and_then(|d| x_extent(&parse_path(d))) {
                lo = lo.min(a);
                hi = hi.max(b);
            }
        }
        if lo > hi {
            // no paths: Ink/Stitch cannot make a glyph of it
            extents.push(None);
            continue;
        }
        // `_move_to_origin`: every path (command connectors too) and every `use`
        let to_origin = Transform::translate(-lo, -baseline);
        move_layer(&mut dom, layer, &to_origin);
        extents.push(Some((lo, hi - lo)));
    }
    let mut loader = Loader::new(dom);
    // the glyphs' own coordinates: the font's paths are copied into the document as they are
    loader.viewbox = Transform::IDENTITY;
    loader.update_legacy_document();
    let mut glyphs = Vec::new();
    for (layer, extent) in layers.into_iter().zip(extents) {
        let Some((min_x, width)) = extent else { continue };
        let label = loader.dom.attr_ns(layer, INKSCAPE_NS, "label").unwrap_or("").to_string();
        let mut name = label.replacen(LAYER_PREFIX, "", 1);
        // `Glyph.__init__`: legacy labels that kept the prefix
        if name.chars().count() > 11 {
            name = name.chars().skip(11).collect();
        }
        let mut nodes = Vec::new();
        loader.walk(layer, &mut nodes);
        let mut objects = Vec::new();
        for node in nodes {
            loader.node_to_objects(node, 0, &mut objects);
        }
        glyphs.push(FontGlyphLayer { name, objects, min_x, width });
    }
    Ok(FontSvg { baseline, glyphs, warnings: loader.report.warnings.clone() })
}

/// `Glyph._process_baseline` with `InkscapeGuide`: Inkscape's guide position
/// counts y up from the bottom of the page.
fn baseline(dom: &Dom) -> f64 {
    let root = dom.root;
    let page_height = dom
        .attr(root, "viewBox")
        .and_then(|vb| vb.replace(',', " ").split_whitespace().nth(3).and_then(|h| h.parse::<f64>().ok()))
        .or_else(|| dom.attr(root, "height").and_then(units::convert_length))
        .unwrap_or(0.0);
    for n in dom.subtree(root) {
        if dom.node(n).tag != "guide" || dom.parent(n).is_none_or(|p| dom.node(p).tag != "namedview") {
            continue;
        }
        if dom.attr_ns(n, INKSCAPE_NS, "label") != Some("baseline") {
            continue;
        }
        let y = dom
            .attr(n, "position")
            .and_then(|p| p.replace(',', " ").split_whitespace().nth(1).and_then(|v| v.parse::<f64>().ok()))
            .unwrap_or(0.0);
        return page_height - y;
    }
    0.0
}

/// Python's `"{:.6g}".format(x)`, read back: inkex's precision for path data.
pub fn round_g6(x: f64) -> f64 {
    inkstitch_core::stitches::auto_satin::round_g6(x)
}

fn rp(p: Point) -> Point {
    Point::new(round_g6(p.x), round_g6(p.y))
}

/// inkex `path.to_absolute().transform(t)`, rounded as `str(path)` writes it.
fn transform_commands(cmds: &[PathCmd], t: &Transform) -> Vec<PathCmd> {
    let translation = t.is_translate();
    let mut out = Vec::with_capacity(cmds.len());
    let mut current = Point::new(0.0, 0.0);
    let mut start = current;
    for c in cmds {
        match *c {
            PathCmd::Move(p) => {
                out.push(PathCmd::Move(rp(t.apply(p))));
                current = p;
                start = p;
            }
            PathCmd::Line(p) => {
                out.push(PathCmd::Line(rp(t.apply(p))));
                current = p;
            }
            PathCmd::Curve(a, b, p) => {
                out.push(PathCmd::Curve(rp(t.apply(a)), rp(t.apply(b)), rp(t.apply(p))));
                current = p;
            }
            PathCmd::Quad(a, p) => {
                out.push(PathCmd::Quad(rp(t.apply(a)), rp(t.apply(p))));
                current = p;
            }
            PathCmd::Arc { rx, ry, x_axis_rotation, large_arc, sweep, to } => {
                if translation {
                    out.push(PathCmd::Arc { rx: round_g6(rx), ry: round_g6(ry), x_axis_rotation: round_g6(x_axis_rotation), large_arc, sweep, to: rp(t.apply(to)) });
                } else {
                    // ours: an arc under rotation or scaling goes as the curves it draws
                    for (a, b, p) in arc_to_cubics(current, rx, ry, x_axis_rotation, large_arc, sweep, to) {
                        out.push(PathCmd::Curve(rp(t.apply(a)), rp(t.apply(b)), rp(t.apply(p))));
                    }
                }
                current = to;
            }
            PathCmd::Close { .. } => {
                // `to_absolute` makes every close-path the absolute `Z`
                out.push(PathCmd::Close { absolute: true });
                current = start;
            }
        }
    }
    out
}

/// Path data that reads back as exactly these numbers.
fn write_path(cmds: &[PathCmd]) -> String {
    let mut s = String::new();
    let p = |q: Point| format!("{:?},{:?} ", q.x, q.y);
    for c in cmds {
        match *c {
            PathCmd::Move(a) => s += &format!("M {}", p(a)),
            PathCmd::Line(a) => s += &format!("L {}", p(a)),
            PathCmd::Curve(a, b, c) => s += &format!("C {}{}{}", p(a), p(b), p(c)),
            PathCmd::Quad(a, b) => s += &format!("Q {}{}", p(a), p(b)),
            PathCmd::Arc { rx, ry, x_axis_rotation, large_arc, sweep, to } => {
                s += &format!("A {rx:?} {ry:?} {x_axis_rotation:?} {} {} {}", large_arc as u8, sweep as u8, p(to))
            }
            PathCmd::Close { absolute } => s += if absolute { "Z " } else { "z " },
        }
    }
    s.trim_end().to_string()
}

/// `Font._set_style`: paths whose own style says `fill:none` are drawn 1 px
/// wide, and dashed ones get the same dashes (auto-satin's running stitches
/// half as wide), so the font's running stitches are taken alike.
fn set_style(dom: &mut Dom, layers: &[NodeId]) {
    for &layer in layers {
        for n in dom.descendants(layer) {
            if !dom.is(n, "path") {
                continue;
            }
            let style = dom.attr(n, "style").unwrap_or("").to_string();
            let mut decls: Vec<(String, String)> = style
                .split(';')
                .filter_map(|d| d.split_once(':').map(|(k, v)| (k.trim().to_string(), v.trim().to_string())))
                .filter(|(k, _)| !k.is_empty())
                .collect();
            let get = |decls: &[(String, String)], k: &str| decls.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
            if get(&decls, "fill").as_deref() != Some("none") {
                continue;
            }
            let set = |decls: &mut Vec<(String, String)>, k: &str, v: &str| match decls.iter_mut().find(|(key, _)| key == k) {
                Some(d) => d.1 = v.to_string(),
                None => decls.push((k.to_string(), v.to_string())),
            };
            set(&mut decls, "stroke-width", "1px");
            if get(&decls, "stroke-dasharray").is_some_and(|v| !v.is_empty() && v != "none") {
                set(&mut decls, "stroke-dasharray", "3, 1");
                if dom.attr(n, "id").is_some_and(|id| id.starts_with("autosatinrun")) {
                    set(&mut decls, "stroke-width", "0.5px");
                }
            }
            let text: Vec<String> = decls.iter().map(|(k, v)| format!("{k}:{v}")).collect();
            dom.set_attr_ns(n, "", "style", text.join(";"));
        }
    }
}

/// Move a glyph layer's paths (rounded as inkex writes them) and the
/// positions of its `use` elements (command symbols).
fn move_layer(dom: &mut Dom, layer: NodeId, t: &Transform) {
    for n in dom.descendants(layer) {
        if dom.is(n, "path") {
            let Some(d) = dom.attr(n, "d").map(str::to_string) else { continue };
            dom.set_attr_ns(n, "", "d", write_path(&transform_commands(&parse_path(&d), t)));
        } else if dom.is(n, "use") {
            let num = |a: &str| dom.attr(n, a).and_then(units::convert_length).unwrap_or(0.0);
            let p = t.apply(Point::new(num("x"), num("y")));
            dom.set_attr_ns(n, "", "x", format!("{:?}", p.x));
            dom.set_attr_ns(n, "", "y", format!("{:?}", p.y));
        }
    }
}

/// `FontVariant._apply_transforms`: every path takes its transforms (its own
/// and its groups'), and the transforms are dropped.
fn apply_transforms(dom: &mut Dom) {
    let root = dom.root;
    let all = dom.subtree(root);
    let composed = |dom: &Dom, n: NodeId| {
        let mut m = own_transform(dom, n);
        for a in dom.ancestors(n) {
            m = own_transform(dom, a).then_inner(&m);
        }
        m
    };
    let paths: Vec<(NodeId, Transform)> = all.iter().copied().filter(|&n| dom.is(n, "path")).map(|n| (n, composed(dom, n))).collect();
    let uses: Vec<(NodeId, Transform)> = all.iter().copied().filter(|&n| dom.is(n, "use")).map(|n| (n, composed(dom, n))).collect();
    for (n, t) in paths {
        let Some(d) = dom.attr(n, "d").map(str::to_string) else { continue };
        dom.set_attr_ns(n, "", "d", write_path(&transform_commands(&parse_path(&d), &t)));
        dom.remove_attr_ns(n, "", "transform");
    }
    for (n, t) in uses {
        let num = |a: &str| dom.attr(n, a).and_then(units::convert_length).unwrap_or(0.0);
        let p = t.apply(Point::new(num("x"), num("y")));
        dom.set_attr_ns(n, "", "x", format!("{:?}", p.x));
        dom.set_attr_ns(n, "", "y", format!("{:?}", p.y));
        dom.remove_attr_ns(n, "", "transform");
    }
    for n in all {
        if dom.is(n, "g") {
            dom.remove_attr_ns(n, "", "transform");
        }
    }
}

/// Horizontal extent of path commands (inkex `Path.bounding_box`).
fn x_extent(cmds: &[PathCmd]) -> Option<(f64, f64)> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut add = |x: f64| {
        lo = lo.min(x);
        hi = hi.max(x);
    };
    let mut current = Point::new(0.0, 0.0);
    let mut start = current;
    let cubic = |add: &mut dyn FnMut(f64), p0: f64, p1: f64, p2: f64, p3: f64| {
        add(p3);
        let a = -p0 + 3.0 * p1 - 3.0 * p2 + p3;
        let b = 2.0 * (p0 - 2.0 * p1 + p2);
        let c = p1 - p0;
        let mut ts = Vec::new();
        if a.abs() < 1e-12 {
            if b.abs() > 1e-12 {
                ts.push(-c / b);
            }
        } else {
            let disc = b * b - 4.0 * a * c;
            if disc >= 0.0 {
                let r = disc.sqrt();
                ts.push((-b + r) / (2.0 * a));
                ts.push((-b - r) / (2.0 * a));
            }
        }
        for t in ts.into_iter().filter(|t| *t > 0.0 && *t < 1.0) {
            let u = 1.0 - t;
            add(u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3);
        }
    };
    for c in cmds {
        match *c {
            PathCmd::Move(p) => {
                add(p.x);
                current = p;
                start = p;
            }
            PathCmd::Line(p) => {
                add(p.x);
                current = p;
            }
            PathCmd::Curve(a, b, p) => {
                cubic(&mut add, current.x, a.x, b.x, p.x);
                current = p;
            }
            PathCmd::Quad(q, p) => {
                // as the equivalent cubic
                let a = current + (q - current) * (2.0 / 3.0);
                let b = p + (q - p) * (2.0 / 3.0);
                cubic(&mut add, current.x, a.x, b.x, p.x);
                current = p;
            }
            PathCmd::Arc { rx, ry, x_axis_rotation, large_arc, sweep, to } => {
                let mut from = current;
                for (a, b, p) in arc_to_cubics(current, rx, ry, x_axis_rotation, large_arc, sweep, to) {
                    cubic(&mut add, from.x, a.x, b.x, p.x);
                    from = p;
                }
                current = to;
            }
            PathCmd::Close { .. } => current = start,
        }
    }
    (lo <= hi).then_some((lo, hi))
}
