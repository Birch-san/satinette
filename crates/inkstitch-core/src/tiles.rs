//! Meander fill tiles (port of `lib/tiles.py` from Ink/Stitch v3.3.0,
//! GPL-3.0-or-later).
//!
//! A tile is a small SVG of straight line segments plus a parallelogram (the
//! element with `class="para"`) whose sides give the two directions in which
//! the tile repeats. [`Tile::to_graph`] repeats the scaled and rotated tile
//! over a shape and keeps the segments that lie inside it.
//!
//! The 75 tiles bundled with Ink/Stitch v3.3.0 are embedded from
//! `crates/inkstitch-core/tiles/<id>/{tile.svg,tile.json}` (Ink/Stitch's
//! `tiles/` directory, unchanged; the directory name is the tile id). Ink/Stitch
//! also loads tiles from the user's Inkscape configuration folder; that is not
//! supported here.
//!
//! The SVGs are read with a small scanner that understands what these files
//! use: `path` elements (only the end points of each subpath matter), the
//! `para` polygon or path, and `translate`/`matrix`/`scale` transforms on the
//! elements and their parent groups. Coordinates follow inkex exactly,
//! including its relative-command round trip in `Path.transform`; the test
//! `tiles_match_inkex` checks every tile bit for bit against a dump of the
//! oracle's own `lib.tiles`.

use crate::geom::Point;
use crate::kernel;
use crate::stitches::meander_fill::Graph;
use geos::{Geom, Geometry, PreparedGeometry};
use std::sync::OnceLock;

macro_rules! tile {
    ($id:literal) => {
        ($id, include_str!(concat!("../tiles/", $id, "/tile.svg")), include_str!(concat!("../tiles/", $id, "/tile.json")))
    };
}

/// `(id, tile.svg, tile.json)`, in Ink/Stitch's order (`sorted(os.listdir(...))`).
static TILE_FILES: [(&str, &str, &str); 75] = [
    tile!("N3-11a"),
    tile!("N3-12"),
    tile!("N3-16a"),
    tile!("N3-17"),
    tile!("N3-18"),
    tile!("N3-18-modified"),
    tile!("N3-20"),
    tile!("N3-23b"),
    tile!("N3-25c"),
    tile!("N3-26b"),
    tile!("N3-27"),
    tile!("N3-30a"),
    tile!("N3-51b"),
    tile!("N3-57f-modified"),
    tile!("N3-58b"),
    tile!("N3-6"),
    tile!("N3-7"),
    tile!("N3-8a"),
    tile!("N3-8a-modified"),
    tile!("N3-8b"),
    tile!("N4-13b"),
    tile!("N4-13c"),
    tile!("N4-13d"),
    tile!("N4-13e"),
    tile!("N4-13f"),
    tile!("N4-16a"),
    tile!("N4-19"),
    tile!("N4-20"),
    tile!("N4-21c"),
    tile!("N4-22"),
    tile!("N4-23a"),
    tile!("N4-23c"),
    tile!("N4-27"),
    tile!("N4-29e"),
    tile!("N4-29f"),
    tile!("N4-31"),
    tile!("N4-38"),
    tile!("N4-42e"),
    tile!("N4-44"),
    tile!("N4-52"),
    tile!("N4-54d"),
    tile!("N4-5a"),
    tile!("N4-5a-2"),
    tile!("N4-82"),
    tile!("N4-85d"),
    tile!("N5-1e1"),
    tile!("N5-1q2"),
    tile!("N5-1t"),
    tile!("N6-1"),
    tile!("N6-2"),
    tile!("N6-5b"),
    tile!("N6-6a"),
    tile!("N6-6c"),
    tile!("NC5-11a"),
    tile!("NC5-20a"),
    tile!("P3-1"),
    tile!("P3-12"),
    tile!("P4-1"),
    tile!("P4-10"),
    tile!("P4-15"),
    tile!("P4-19"),
    tile!("P4-23"),
    tile!("P4-24"),
    tile!("P4-25"),
    tile!("P4-43"),
    tile!("P4-43-modified"),
    tile!("P4-47"),
    tile!("P5-10_11"),
    tile!("P5-19"),
    tile!("P5-23_24"),
    tile!("P5-4"),
    tile!("P6-6_11"),
    tile!("diamond-square"),
    tile!("hexagon"),
    tile!("weird-one"),
];

/// A meander tile: its line segments centred on the origin and the two
/// vectors by which it repeats.
#[derive(Clone, Debug)]
pub struct Tile {
    pub id: String,
    pub name: String,
    /// `Tile.tile`: segments relative to the centre of their bounding box.
    pub tile: Vec<(Point, Point)>,
    pub shift0: Point,
    pub shift1: Point,
}

/// `all_tiles()`: every bundled tile, in Ink/Stitch's order. Tiles that
/// cannot be read are skipped (as Ink/Stitch does).
pub fn all_tiles() -> &'static [Tile] {
    static TILES: OnceLock<Vec<Tile>> = OnceLock::new();
    TILES.get_or_init(|| TILE_FILES.iter().filter_map(|(dir, svg, json)| Tile::load(dir, svg, json)).collect())
}

/// `(id, name)` of every tile sorted by name (Ink/Stitch's `sorted(tiles.all_tiles())`,
/// the order of the "Meander Pattern" choices).
pub fn tile_options() -> Vec<(&'static str, &'static str)> {
    let mut v: Vec<(&str, &str)> = all_tiles().iter().map(|t| (t.id.as_str(), t.name.as_str())).collect();
    v.sort_by(|a, b| a.1.cmp(b.1));
    v
}

/// The default `meander_pattern`: `min(tiles.all_tiles()).id` (smallest name).
pub fn default_tile_id() -> &'static str {
    all_tiles().iter().min_by(|a, b| a.name.cmp(&b.name)).map(|t| t.id.as_str()).unwrap_or("")
}

/// `meander_fill.get_tile(tile_id)`: the tile with this id, or the last tile
/// (Python's `dict.popitem()`) for an unknown id.
pub fn get_tile(tile_id: &str) -> Option<&'static Tile> {
    let tiles = all_tiles();
    tiles.iter().find(|t| t.id == tile_id).or_else(|| tiles.last())
}

impl Tile {
    fn load(dir: &str, svg: &str, json: &str) -> Option<Tile> {
        let meta: serde_json::Value = serde_json::from_str(json).ok()?;
        let id = meta.get("id")?.as_str().unwrap_or(dir).to_string();
        let name = meta.get("name")?.as_str().unwrap_or(&id).to_string();
        let doc = parse_xml(svg)?;
        let root = doc.first()?;
        let viewbox = viewbox_transform(root);

        // _load_paths
        let mut lines: Vec<(Point, Point)> = Vec::new();
        for (i, el) in doc.iter().enumerate().skip(1) {
            if el.tag != "path" {
                continue;
            }
            let t = viewbox.mul(&node_transform(&doc, i));
            for sp in transformed_subpath_nodes(el.attr("d").unwrap_or(""), &t) {
                if let (Some(&first), Some(&last)) = (sp.first(), sp.last()) {
                    lines.push((first, last));
                }
            }
        }
        if lines.is_empty() {
            return None;
        }
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &(a, b) in &lines {
            for p in [a, b] {
                min_x = min_x.min(p.x);
                min_y = min_y.min(p.y);
                max_x = max_x.max(p.x);
                max_y = max_y.max(p.y);
            }
        }
        let center = Point::new((max_x + min_x) / 2.0, (max_y + min_y) / 2.0);
        let tile = lines.into_iter().map(|(a, b)| (a - center, b - center)).collect();

        // _load_parallelogram (falling back to _load_dimensions)
        let para = doc.iter().enumerate().skip(1).find(|(_, e)| e.attr("class") == Some("para"));
        let (shift0, shift1) = match para {
            Some((i, el)) => {
                let d = match el.tag.as_str() {
                    "path" => el.attr("d").unwrap_or("").to_string(),
                    "polygon" => format!("M{} Z", el.attr("points").unwrap_or("")),
                    "polyline" => format!("M{}", el.attr("points").unwrap_or("")),
                    _ => return None,
                };
                let t = viewbox.mul(&node_transform(&doc, i));
                let sp = transformed_subpath_nodes(&d, &t).into_iter().next()?;
                if sp.len() < 3 {
                    return None;
                }
                (sp[1] - sp[0], sp[2] - sp[1])
            }
            None => {
                let (w, h) = viewport_size(root)?;
                (Point::new(w, 0.0), Point::new(0.0, h))
            }
        };
        Some(Tile { id, name, tile, shift0, shift1 })
    }

    /// `_scale_and_rotate`
    fn scale_and_rotate(&self, x_scale: f64, y_scale: f64, angle: f64) -> (Point, Point, Vec<(Point, Point)>) {
        let shift0 = self.shift0.scale(x_scale, y_scale).rotate(angle);
        let shift1 = self.shift1.scale(x_scale, y_scale).rotate(angle);
        let tile = self.tile.iter().map(|&(s, e)| (s.scale(x_scale, y_scale).rotate(angle), e.scale(x_scale, y_scale).rotate(angle))).collect();
        (shift0, shift1, tile)
    }

    /// `Tile.to_graph(shape, scale, angle)`: repeat the tile over the shape and
    /// keep the segments the shape contains (end points rounded to whole px),
    /// then drop self-loops and, repeatedly, nodes of degree ≤ 1.
    pub fn to_graph(&self, shape: &Geometry, scale: (f64, f64), angle: f64) -> crate::error::Result<Graph> {
        let (shift0, shift1, tile) = self.scale_and_rotate(scale.0, scale.1, angle);
        let (min_x, min_y, max_x, max_y) = kernel::bounds(shape)?;
        let shape_center = Point::new((max_x + min_x) / 2.0, (max_y + min_y) / 2.0);
        let (shape_width, shape_height) = (max_x - min_x, max_y - min_y);
        let prepared = shape.to_prepared_geom()?;
        generate_graph(&prepared, shape_center, shape_width, shape_height, shift0, shift1, &tile)
    }
}

/// Python's `Point.length()`: `(x ** 2 + y ** 2) ** 0.5`.
fn py_length(p: Point) -> f64 {
    (p.x.powf(2.0) + p.y.powf(2.0)).powf(0.5)
}

fn generate_graph(
    shape: &PreparedGeometry,
    shape_center: Point,
    shape_width: f64,
    shape_height: f64,
    shift0: Point,
    shift1: Point,
    tile: &[(Point, Point)],
) -> crate::error::Result<Graph> {
    let mut graph = Graph::new();

    let shape_diagonal = py_length(Point::new(shape_width, shape_height));
    let num_tiles = (shape_diagonal / py_length(shift0).min(py_length(shift1))).ceil();
    if !num_tiles.is_finite() || num_tiles > 1.0e6 {
        return Err(crate::error::Error::Other("meander tile is too small for the shape".into()));
    }
    let num_tiles = num_tiles as i64;

    let tile_diagonal = py_length(shift0 + shift1);
    let x_cutoff = shape_width / 2.0 + tile_diagonal;
    let y_cutoff = shape_height / 2.0 + tile_diagonal;

    for repeat0 in -num_tiles..num_tiles {
        for repeat1 in -num_tiles..num_tiles {
            let offset0 = shift0 * repeat0 as f64;
            let offset1 = shift1 * repeat1 as f64;
            let offset = offset0 + offset1;

            if offset.x.abs() > x_cutoff || offset.y.abs() > y_cutoff {
                continue;
            }

            // _translate_tile
            let shift = offset + shape_center;
            for &(start, end) in tile {
                let a = as_int(start + shift);
                let b = as_int(end + shift);
                let line = kernel::line_string(&[Point::new(a.0 as f64, a.1 as f64), Point::new(b.0 as f64, b.1 as f64)])?;
                if shape.contains(&line)? {
                    graph.add_edge(a, b);
                }
            }
        }
    }

    graph.remove_dead_ends();
    Ok(graph)
}

/// `Point.as_int().as_tuple()`: Python `int(round(x))` (half to even).
fn as_int(p: Point) -> (i64, i64) {
    (p.x.round_ties_even() as i64, p.y.round_ties_even() as i64)
}

// ---------------------------------------------------------------------------
// Minimal SVG reading

#[derive(Debug)]
struct Element {
    /// Local name for SVG elements (no prefix or `svg:`), else the full prefixed name.
    tag: String,
    attrs: Vec<(String, String)>,
    parent: Option<usize>,
}

impl Element {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

/// Elements in document order (the root first), with their parents.
fn parse_xml(s: &str) -> Option<Vec<Element>> {
    let b = s.as_bytes();
    let mut out: Vec<Element> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &s[i..];
        if rest.starts_with("<!--") {
            i += rest.find("-->")? + 3;
        } else if rest.starts_with("<![CDATA[") {
            i += rest.find("]]>")? + 3;
        } else if rest.starts_with("<?") {
            i += rest.find("?>")? + 2;
        } else if rest.starts_with("<!") {
            i += rest.find('>')? + 1;
        } else if rest.starts_with("</") {
            i += rest.find('>')? + 1;
            stack.pop();
        } else {
            // start tag
            let mut j = i + 1;
            while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'>' && b[j] != b'/' {
                j += 1;
            }
            let name = &s[i + 1..j];
            let tag = name.strip_prefix("svg:").unwrap_or(name).to_string();
            let mut attrs = Vec::new();
            let self_closing;
            loop {
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j >= b.len() {
                    return None;
                }
                if b[j] == b'>' {
                    self_closing = false;
                    j += 1;
                    break;
                }
                if b[j] == b'/' {
                    self_closing = true;
                    j += s[j..].find('>')? + 1;
                    break;
                }
                let k0 = j;
                while j < b.len() && b[j] != b'=' && !b[j].is_ascii_whitespace() {
                    j += 1;
                }
                let key = s[k0..j].to_string();
                while j < b.len() && b[j] != b'"' && b[j] != b'\'' {
                    j += 1;
                }
                let quote = *b.get(j)?;
                let v0 = j + 1;
                let v1 = v0 + s[v0..].find(quote as char)?;
                attrs.push((key, unescape(&s[v0..v1])));
                j = v1 + 1;
            }
            out.push(Element { tag, attrs, parent: stack.last().copied() });
            if !self_closing {
                stack.push(out.len() - 1);
            }
            i = j;
        }
    }
    Some(out)
}

fn unescape(v: &str) -> String {
    if !v.contains('&') {
        return v.to_string();
    }
    v.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// An affine transform `[a c e; b d f]`. The tiles only use translations and
/// uniform scales, for which this plain arithmetic equals inkex's complex form.
#[derive(Copy, Clone, Debug)]
struct Mat {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
}

impl Mat {
    const IDENTITY: Mat = Mat { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    /// `self @ other` (apply `other` first).
    fn mul(&self, o: &Mat) -> Mat {
        Mat {
            a: self.a * o.a + self.c * o.b,
            b: self.b * o.a + self.d * o.b,
            c: self.a * o.c + self.c * o.d,
            d: self.b * o.c + self.d * o.d,
            e: self.a * o.e + self.c * o.f + self.e,
            f: self.b * o.e + self.d * o.f + self.f,
        }
    }

    fn apply(&self, p: Point) -> Point {
        Point::new(self.a * p.x + self.c * p.y + self.e, self.b * p.x + self.d * p.y + self.f)
    }

    /// `Transform(str(t))`: inkex hands Ink/Stitch the `transform` attribute
    /// in its lossy string form (six significant digits; translations and
    /// scales written as such).
    fn str_roundtrip(&self) -> Mat {
        const TOL: f64 = 1e-5;
        let g6 = |x: f64| format!("{x:.5e}").parse::<f64>().unwrap_or(x);
        let Mat { a, b, c, d, e, f } = *self;
        if (a - 1.0).abs() <= TOL && (d - 1.0).abs() <= TOL && b.abs() <= TOL && c.abs() <= TOL {
            if e.hypot(f) <= TOL {
                return Mat::IDENTITY;
            }
            return Mat { e: g6(e), f: g6(f), ..Mat::IDENTITY };
        }
        if e.abs() <= TOL && f.abs() <= TOL && b.abs() <= TOL && c.abs() <= TOL {
            return Mat { a: g6(a), d: g6(d), ..Mat::IDENTITY };
        }
        Mat { a: g6(a), b: g6(b), c: g6(c), d: g6(d), e: g6(e), f: g6(f) }
    }

    /// An SVG `transform` attribute (a list of `name(args)`).
    fn parse(s: &str) -> Mat {
        let mut m = Mat::IDENTITY;
        let mut rest = s;
        while let Some(open) = rest.find('(') {
            let name = rest[..open].trim().trim_start_matches(',').trim();
            let Some(close) = rest[open..].find(')') else { break };
            let args: Vec<f64> =
                rest[open + 1..open + close].split(|c: char| c == ',' || c.is_whitespace()).filter(|t| !t.is_empty()).filter_map(|t| t.parse().ok()).collect();
            let arg = |i: usize, default: f64| args.get(i).copied().unwrap_or(default);
            let t = match name {
                "matrix" if args.len() == 6 => Mat { a: args[0], b: args[1], c: args[2], d: args[3], e: args[4], f: args[5] },
                "translate" => Mat { e: arg(0, 0.0), f: arg(1, 0.0), ..Mat::IDENTITY },
                "scale" => Mat { a: arg(0, 1.0), d: arg(1, arg(0, 1.0)), ..Mat::IDENTITY },
                "rotate" => {
                    let (s, c) = arg(0, 0.0).to_radians().sin_cos();
                    let (cx, cy) = (arg(1, 0.0), arg(2, 0.0));
                    Mat { e: cx, f: cy, ..Mat::IDENTITY }.mul(&Mat { a: c, b: s, c: -s, d: c, e: 0.0, f: 0.0 }).mul(&Mat { e: -cx, f: -cy, ..Mat::IDENTITY })
                }
                _ => Mat::IDENTITY,
            };
            m = m.mul(&t);
            rest = &rest[open + close + 1..];
        }
        m
    }
}

/// `get_node_transform(node)` without the viewBox part: the node's own
/// transform composed with those of its parent groups (`g`, `a`).
fn node_transform(doc: &[Element], i: usize) -> Mat {
    let mut mat = Mat::IDENTITY;
    let mut node = Some(i);
    while let Some(n) = node {
        let el = &doc[n];
        if let Some(t) = el.attr("transform") {
            mat = Mat::parse(t).str_roundtrip().mul(&mat);
        }
        node = el.parent.filter(|&p| matches!(doc[p].tag.as_str(), "g" | "a"));
    }
    mat
}

/// inkex `parse_unit` + `convert_unit(..., 'px')` for a length.
fn length_to_px(s: &str) -> Option<f64> {
    let s = s.trim();
    let split = s.find(|c: char| c.is_ascii_alphabetic() || c == '%').unwrap_or(s.len());
    let value: f64 = s[..split].trim().parse().ok()?;
    // inkex.units.CONVERSIONS
    let factor = match &s[split..] {
        "" | "px" => 1.0,
        "mm" => 3.779527559055118,
        "cm" => 37.79527559055118,
        "in" => 96.0,
        "pt" => 1.3333333333333333,
        "pc" => 16.0,
        _ => return None,
    };
    Some(value * factor)
}

fn viewbox_numbers(root: &Element) -> Vec<f64> {
    root.attr("viewBox")
        .unwrap_or("0 0 0 0")
        .replace(',', " ")
        .split_whitespace()
        .filter_map(|t| t.parse().ok())
        .collect()
}

/// `get_doc_size(svg)`
fn doc_size(root: &Element) -> Option<(f64, f64)> {
    let (w, h) = (root.attr("width"), root.attr("height"));
    match (w, h) {
        (Some(w), Some(h)) if !(w == "100%" && h == "100%") => Some((length_to_px(w)?, length_to_px(h)?)),
        _ => {
            let vb = viewbox_numbers(root);
            Some((*vb.get(2)?, *vb.get(3)?))
        }
    }
}

/// `get_viewbox_transform(svg)`: translate by the viewBox origin, then scale
/// (each written with `%f`, i.e. rounded to 6 decimals, as Ink/Stitch does).
fn viewbox_transform(root: &Element) -> Mat {
    let round6 = |v: f64| format!("{v:.6}").parse::<f64>().unwrap_or(v);
    let vb = viewbox_numbers(root);
    let (dx, dy) = (-vb.first().copied().unwrap_or(0.0), -vb.get(1).copied().unwrap_or(0.0));
    let translate = Mat { e: round6(dx), f: round6(dy), ..Mat::IDENTITY };
    let Some((doc_w, doc_h)) = doc_size(root) else { return translate };
    let (vw, vh) = (vb.get(2).copied().unwrap_or(0.0), vb.get(3).copied().unwrap_or(0.0));
    if vw == 0.0 || vh == 0.0 {
        return translate;
    }
    let (mut sx, mut sy) = (doc_w / vw, doc_h / vh);
    let aspect = root.attr("preserveAspectRatio").unwrap_or("xMidYMid meet");
    if aspect != "none" {
        let s = if aspect.contains("slice") { sx.max(sy) } else { sx.min(sy) };
        sx = s;
        sy = s;
    }
    translate.mul(&Mat { a: round6(sx), d: round6(sy), ..Mat::IDENTITY })
}

/// inkex `svg.viewport_width/height` (used when a tile has no parallelogram).
fn viewport_size(root: &Element) -> Option<(f64, f64)> {
    doc_size(root)
}

/// `apply_transforms(path, node).to_superpath()`, keeping only the node
/// points of each subpath. inkex's `Path.transform` turns a relative command
/// into absolute coordinates, transforms it and makes it relative again to the
/// *transformed* previous point; the superpath then adds it back. That round
/// trip can move a point by an ulp, so it is reproduced here.
fn transformed_subpath_nodes(d: &str, t: &Mat) -> Vec<Vec<Point>> {
    let mut out: Vec<Vec<Point>> = Vec::new();
    let mut lx = Lexer { s: d.as_bytes(), i: 0 };
    let mut previous = Point::default();
    let mut previous_new = Point::default();
    let mut first = Point::default();
    let mut first_new = Point::default();
    let mut start_zone = true;
    let mut cmd = 0u8;
    loop {
        if let Some(c) = lx.command() {
            cmd = c;
        } else if cmd == 0 || !lx.has_number() {
            break;
        } else if cmd == b'M' {
            cmd = b'L';
        } else if cmd == b'm' {
            cmd = b'l';
        }
        let rel = cmd.is_ascii_lowercase();
        let upper = cmd.to_ascii_uppercase();
        let nargs = match upper {
            b'M' | b'L' | b'T' => 2,
            b'H' | b'V' => 1,
            b'C' => 6,
            b'S' | b'Q' => 4,
            b'A' => 7,
            b'Z' => 0,
            _ => break,
        };
        let mut args = [0.0; 7];
        let mut ok = true;
        for a in args.iter_mut().take(nargs) {
            match lx.number() {
                Some(v) => *a = v,
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            break;
        }
        if upper == b'Z' {
            if start_zone {
                // a path starting with Z: nothing to anchor
            }
            if let Some(sp) = out.last_mut() {
                if let Some(&f) = sp.first() {
                    sp.push(f);
                }
            }
            previous = first;
            previous_new = first_new;
            start_zone = true;
            if lx.command_ahead().is_none() {
                cmd = 0;
            }
            continue;
        }
        // end point delta/absolute of this command (H/V become lines)
        let end = match upper {
            b'H' => {
                if rel {
                    Point::new(args[0], 0.0)
                } else {
                    Point::new(args[0], previous.y)
                }
            }
            b'V' => {
                if rel {
                    Point::new(0.0, args[0])
                } else {
                    Point::new(previous.x, args[0])
                }
            }
            _ => Point::new(args[nargs - 2], args[nargs - 1]),
        };
        let (abs_old, abs_new) = if rel {
            let abs_old = previous + end;
            let rel_new = t.apply(abs_old) - previous_new;
            (abs_old, previous_new + rel_new)
        } else {
            (end, t.apply(end))
        };
        if start_zone {
            first = abs_old;
            first_new = abs_new;
        }
        if upper == b'M' {
            out.push(vec![abs_new]);
        } else {
            match out.last_mut() {
                Some(sp) => sp.push(abs_new),
                None => out.push(vec![abs_new]),
            }
        }
        previous = abs_old;
        previous_new = abs_new;
        start_zone = false;
    }
    out
}

struct Lexer<'a> {
    s: &'a [u8],
    i: usize,
}

impl Lexer<'_> {
    fn skip_sep(&mut self) {
        while self.i < self.s.len() && (self.s[self.i].is_ascii_whitespace() || self.s[self.i] == b',') {
            self.i += 1;
        }
    }
    fn command_ahead(&mut self) -> Option<u8> {
        self.skip_sep();
        self.s.get(self.i).copied().filter(|c| c.is_ascii_alphabetic() && !matches!(c, b'e' | b'E'))
    }
    fn command(&mut self) -> Option<u8> {
        let c = self.command_ahead()?;
        self.i += 1;
        Some(c)
    }
    fn has_number(&mut self) -> bool {
        self.skip_sep();
        self.s.get(self.i).is_some_and(|c| c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.'))
    }
    fn number(&mut self) -> Option<f64> {
        self.skip_sep();
        let start = self.i;
        let s = self.s;
        let mut i = self.i;
        if i < s.len() && (s[i] == b'-' || s[i] == b'+') {
            i += 1;
        }
        let mut seen_dot = false;
        let mut digits = 0;
        while i < s.len() && (s[i].is_ascii_digit() || (s[i] == b'.' && !seen_dot)) {
            if s[i] == b'.' {
                seen_dot = true;
            } else {
                digits += 1;
            }
            i += 1;
        }
        if digits == 0 {
            return None;
        }
        if i < s.len() && (s[i] == b'e' || s[i] == b'E') {
            let mut k = i + 1;
            if k < s.len() && (s[k] == b'-' || s[k] == b'+') {
                k += 1;
            }
            if k < s.len() && s[k].is_ascii_digit() {
                while k < s.len() && s[k].is_ascii_digit() {
                    k += 1;
                }
                i = k;
            }
        }
        self.i = i;
        std::str::from_utf8(&s[start..i]).ok()?.parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_tiles_load() {
        assert_eq!(all_tiles().len(), 75);
        assert_eq!(default_tile_id(), "N3-11a");
        assert_eq!(get_tile("hexagon").map(|t| t.id.as_str()), Some("hexagon"));
        assert_eq!(get_tile("no-such-tile").map(|t| t.id.as_str()), Some("weird-one"));
        let opts = tile_options();
        assert_eq!(opts.len(), 75);
        assert_eq!(opts[0], ("N3-11a", "N3-11a"));
        assert_eq!(opts[74], ("weird-one", "weird one"));
    }

    #[test]
    fn schema_lists_the_tiles() {
        let s = crate::schema::schema();
        let def = s.fill.iter().find(|p| p.name == "meander_pattern").expect("meander_pattern param");
        let ids: Vec<&str> = def.options.iter().filter_map(|o| o.id.as_str()).collect();
        let ours: Vec<&str> = tile_options().iter().map(|t| t.0).collect();
        assert_eq!(ids, ours);
    }
}
