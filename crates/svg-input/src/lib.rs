//! Load an Inkscape / Ink/Stitch SVG document into the engine's host-neutral
//! [`Design`], interpreting the document the way Ink/Stitch v3.3.0 does.
//!
//! This is a port of the document-facing half of Ink/Stitch
//! (<https://inkstitch.org>, GPL-3.0-or-later): `lib/elements/utils/nodes.py`
//! (which nodes are embroidered), `lib/elements/element.py` (path, colours,
//! stroke width), `lib/svg/{path,units,clip}.py`, `lib/commands.py`,
//! `lib/marker.py`, `lib/metadata.py`, `lib/elements/clone.py` and the parts
//! of `lib/update.py` that apply to documents of version 2 and later —
//! together with the inkex behaviour those rely on (path → cubic superpath
//! conversion, shape paths, transform parsing *and its lossy string round
//! trip*, the CSS cascade and colour parsing).

mod clip_path;
mod dom;
pub mod font_svg;
pub mod lettering;
pub mod inkex_path;
mod path_data;
pub mod style;
pub mod transform;
pub mod units;

use dom::{Dom, NodeId, INKSCAPE_NS, INKSTITCH_NS, XLINK_NS};
use inkex_path::{attr_transform_rounded, csp_transform, is_embroiderable, own_transform, shape_commands};
use inkstitch_core::design::{Color, Command, Design, GradientStop, Marker, Metadata, Paint, SourceObject};
use inkstitch_core::geom::{flatten, Point, SubPath};
use transform::Transform;
use inkstitch_core::kernel::{self, Geom, Geometry};
use inkstitch_core::svgpath::{to_superpath, PathCmd};
use std::collections::{BTreeMap, HashMap, HashSet};
use style::{PaintValue, StyleSheets};

#[derive(Debug, thiserror::Error)]
pub enum SvgError {
    #[error("cannot read {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("XML error: {0}")]
    Xml(String),
    #[error("not an SVG document (root element is <{0}>)")]
    NotSvg(String),
    /// Ink/Stitch refuses documents with several `origin` / `stop_position`
    /// commands.
    #[error("there is more than one {command} command in the document, but there can only be one")]
    MultipleGlobalCommands { command: String },
}

/// Things worth telling the user about a loaded document.
#[derive(Clone, Debug, Default)]
pub struct LoadReport {
    /// `inkstitch_svg_version` from the metadata (0 when absent/unparsable).
    pub svg_version: i64,
    /// Whether legacy parameters were updated in memory (version 1..=3).
    pub legacy_update_applied: bool,
    pub warnings: Vec<String>,
    /// `<use>` clones that were resolved into objects.
    pub clones: usize,
    /// Embroiderable elements skipped because they have no path data.
    pub empty_paths: usize,
    /// Embroiderable elements with neither fill nor stroke.
    pub unpainted: usize,
    /// `<text>` / `<image>` elements (not embroiderable).
    pub text_elements: usize,
    pub image_elements: usize,
}

/// Load an SVG document. `name` is the document name without extension.
pub fn load_svg(text: &str, name: &str) -> Result<Design, SvgError> {
    load_svg_with_report(text, name).map(|(d, _)| d)
}

pub fn load_svg_file(path: &std::path::Path) -> Result<Design, SvgError> {
    let text = std::fs::read_to_string(path).map_err(|source| SvgError::Io { path: path.display().to_string(), source })?;
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    load_svg_in(&text, &name, path.parent()).map(|(d, _)| d)
}

/// Like [`load_svg_with_report`], with the folder images are relative to.
pub fn load_svg_in(text: &str, name: &str, base_dir: Option<&std::path::Path>) -> Result<(Design, LoadReport), SvgError> {
    let dom = Dom::parse(text)?;
    if !dom.is(dom.root, "svg") {
        return Err(SvgError::NotSvg(dom.node(dom.root).tag.clone()));
    }
    let mut loader = Loader::new(dom);
    loader.base_dir = base_dir.map(|d| d.to_path_buf());
    loader.update_legacy_document();
    let design = loader.load(name)?;
    Ok((design, loader.report))
}

/// Like [`load_svg`], also returning diagnostics.
pub fn load_svg_with_report(text: &str, name: &str) -> Result<(Design, LoadReport), SvgError> {
    let dom = Dom::parse(text)?;
    if !dom.is(dom.root, "svg") {
        return Err(SvgError::NotSvg(dom.node(dom.root).tag.clone()));
    }
    let mut loader = Loader::new(dom);
    loader.update_legacy_document();
    let design = loader.load(name)?;
    Ok((design, loader.report))
}

const COMMANDS: [&str; 12] = [
    "starting_point",
    "ending_point",
    "target_point",
    "autoroute_start",
    "autoroute_end",
    "stop",
    "trim",
    "ignore_object",
    "satin_cut_point",
    "ignore_layer",
    "origin",
    "stop_position",
];

const MARKERS: [&str; 3] = ["anchor-line", "pattern", "guide-line"];

const MAX_CLONE_DEPTH: usize = 32;

/// A parsed visual command (Ink/Stitch `Command`).
#[derive(Clone, Debug)]
struct CommandInfo {
    name: String,
    target_point: Point,
    connector: NodeId,
    use_node: NodeId,
    target: NodeId,
    symbol_is_end: bool,
}

/// Result of Ink/Stitch's `_get_color`.
#[derive(Clone, Debug, PartialEq)]
enum ElementColor {
    None,
    Solid(Color),
    /// A `linearGradient` (with other than exactly one stop).
    LinearGradient(NodeId),
    /// Some other paint server or value Ink/Stitch renders black.
    Other,
}

struct Loader {
    dom: Dom,
    sheets: StyleSheets,
    viewbox: Transform,
    /// id → first element carrying it (document order).
    by_id: HashMap<String, NodeId>,
    /// `#id` → connector paths mentioning it, in document order.
    connectors: HashMap<String, Vec<NodeId>>,
    index_dirty: bool,
    /// All ids currently in the tree (inkex `svg.ids`).
    id_set: HashSet<String>,
    ignore_layer_uses: Vec<NodeId>,
    synth_ids: usize,
    report: LoadReport,
    /// `<image>` elements met while walking (guides, not stitched).
    image_nodes: Vec<NodeId>,
    /// Folder of the SVG file, for images given by relative path.
    base_dir: Option<std::path::PathBuf>,
}

/// `EmbroideryElement.stroke_scale` for the node transform `t`.
fn stroke_scale(t: &Transform) -> f64 {
    // Point.length() is (x ** 2 + y ** 2) ** 0.5
    let length = |p: Point| (p.x.powf(2.0) + p.y.powf(2.0)).powf(0.5);
    let translate = t.apply(Point::new(0.0, 0.0));
    let sx = length(t.apply(Point::new(1.0, 0.0)) - translate);
    let sy = length(t.apply(Point::new(0.0, 1.0)) - translate);
    (sx + sy) / 2.0
}

fn truthy_param(value: &str) -> bool {
    matches!(value.to_ascii_lowercase().as_str(), "yes" | "y" | "true" | "t" | "1")
}

impl Loader {
    fn new(dom: Dom) -> Loader {
        let root = dom.root;
        let viewbox = units::viewbox_transform(dom.attr(root, "width"), dom.attr(root, "height"), dom.attr(root, "viewBox"), dom.attr(root, "preserveAspectRatio"));
        let mut sheets = StyleSheets::default();
        let mut id_set = HashSet::new();
        for n in dom.subtree(root) {
            if dom.is(n, "style") {
                sheets.add_sheet(&dom.node(n).text);
            }
            if let Some(id) = dom.attr(n, "id") {
                id_set.insert(id.to_string());
            }
        }
        Loader {
            dom,
            sheets,
            viewbox,
            by_id: HashMap::new(),
            connectors: HashMap::new(),
            index_dirty: true,
            id_set,
            ignore_layer_uses: Vec::new(),
            synth_ids: 0,
            report: LoadReport::default(),
            image_nodes: Vec::new(),
            base_dir: None,
        }
    }

    // ------------------------------------------------------------------
    // indexes

    fn ensure_index(&mut self) {
        if !self.index_dirty {
            return;
        }
        self.by_id.clear();
        self.connectors.clear();
        for n in self.dom.subtree(self.dom.root) {
            if let Some(id) = self.dom.attr(n, "id") {
                self.by_id.entry(id.to_string()).or_insert(n);
            }
            let start = self.dom.attr_ns(n, INKSCAPE_NS, "connection-start");
            let end = self.dom.attr_ns(n, INKSCAPE_NS, "connection-end");
            if let Some(s) = start {
                self.connectors.entry(s.to_string()).or_default().push(n);
            }
            if let Some(e) = end {
                if start != Some(e) {
                    self.connectors.entry(e.to_string()).or_default().push(n);
                }
            }
        }
        self.index_dirty = false;
    }

    fn element_by_id(&mut self, id: &str) -> Option<NodeId> {
        self.ensure_index();
        self.by_id.get(id).copied()
    }

    /// Ink/Stitch `get_node_by_url("#id")`.
    fn node_by_url(&mut self, url: Option<&str>) -> Option<NodeId> {
        let id = url?.strip_prefix('#')?.to_string();
        self.element_by_id(&id)
    }

    /// inkex `element.href`.
    fn href(&mut self, node: NodeId) -> Option<NodeId> {
        let r = self.dom.attr(node, "href").filter(|s| !s.is_empty()).or_else(|| self.dom.attr_ns(node, XLINK_NS, "href")).filter(|s| !s.is_empty())?;
        let id = r.trim_matches('#').to_string();
        self.element_by_id(&id)
    }

    // ------------------------------------------------------------------
    // parameters and style

    fn param(&self, node: NodeId, name: &str) -> Option<&str> {
        self.dom.attr_ns(node, INKSTITCH_NS, name).map(str::trim).filter(|s| !s.is_empty())
    }

    fn bool_param(&self, node: NodeId, name: &str, default: bool) -> bool {
        self.param(node, name).map(truthy_param).unwrap_or(default)
    }

    fn set_param(&mut self, node: NodeId, name: &str, value: impl Into<String>) {
        self.dom.set_attr_ns(node, INKSTITCH_NS, name, value);
    }

    fn get_style(&self, node: NodeId, prop: &str, default: Option<&str>) -> Option<String> {
        style::get_style(&self.dom, &self.sheets, node, prop, default)
    }

    /// inkex `get_computed_style` for paint properties
    /// (`_PaintValueConverter`). `Err` stands for `ColorError`/`ValueError`.
    fn computed_paint(&mut self, node: NodeId, prop: &str, depth: usize) -> Result<ElementColor, style::ColorError> {
        let (raw, element) = style::computed_raw(&self.dom, &self.sheets, node, prop);
        let value = raw.unwrap_or_else(|| if prop == "stroke" { "none" } else { "black" }.to_string());
        match style::parse_paint(&value)? {
            PaintValue::None => Ok(ElementColor::None),
            PaintValue::Color(c) => Ok(ElementColor::Solid(c)),
            PaintValue::Context => Ok(ElementColor::Other),
            PaintValue::CurrentColor => match element {
                Some(el) if depth < 8 && !(prop == "color" && el == node) => self.computed_paint(el, "color", depth + 1),
                Some(_) => Err(style::ColorError),
                None => Ok(ElementColor::None),
            },
            PaintValue::Url { id, fallback } => {
                if element.is_none() {
                    return Ok(ElementColor::None);
                }
                match self.element_by_id(&id) {
                    Some(server) => Ok(if self.dom.is(server, "linearGradient") { ElementColor::LinearGradient(server) } else { ElementColor::Other }),
                    None => match fallback {
                        Some(f) => style::parse_color(&f, false).map(ElementColor::Solid),
                        None => Err(style::ColorError),
                    },
                }
            }
        }
    }

    /// inkex `gradient.stops`: own stops, or those of the gradient it links to.
    fn gradient_stops(&mut self, gradient: NodeId) -> Vec<NodeId> {
        let source = match self.href(gradient) {
            Some(h) if self.dom.is(h, "linearGradient") || self.dom.is(h, "radialGradient") => h,
            _ => gradient,
        };
        self.dom.children(source).iter().copied().filter(|&c| self.dom.is(c, "stop")).collect()
    }

    /// `stop.get_computed_style('stop-color')`; `Err` for `ColorError`.
    fn stop_color(&mut self, stop: NodeId) -> Result<ElementColor, style::ColorError> {
        let (raw, element) = style::computed_raw(&self.dom, &self.sheets, stop, "stop-color");
        let value = raw.unwrap_or_else(|| "black".to_string());
        if value == "currentColor" {
            return match element {
                Some(el) => self.computed_paint(el, "color", 1),
                None => Ok(ElementColor::None),
            };
        }
        style::parse_color(&value, false).map(ElementColor::Solid)
    }

    /// Ink/Stitch `EmbroideryElement._get_color(node, location, default)`.
    fn get_color(&mut self, node: NodeId, prop: &str, default: ElementColor) -> ElementColor {
        match self.computed_paint(node, prop, 0) {
            Ok(ElementColor::LinearGradient(g)) => {
                let stops = self.gradient_stops(g);
                if stops.len() == 1 {
                    // Inkscape swatch: a gradient with a single stop
                    self.stop_color(stops[0]).unwrap_or(default)
                } else {
                    ElementColor::LinearGradient(g)
                }
            }
            Ok(c) => c,
            Err(_) => default,
        }
    }

    fn fill_color(&mut self, node: NodeId) -> ElementColor {
        self.get_color(node, "fill", ElementColor::Solid(Color::BLACK))
    }

    fn stroke_color(&mut self, node: NodeId) -> ElementColor {
        self.get_color(node, "stroke", ElementColor::None)
    }

    /// The `Paint` of a multi-stop linear gradient fill, following
    /// `lib/stitches/linear_gradient_fill.py::_get_gradient_info`: the end
    /// points are the gradient's own `x1 y1 x2 y2` (missing or percentage
    /// values count as 0; `gradientUnits` is ignored) through
    /// `gradientTransform` and the node transform.
    fn gradient_paint(&mut self, node: NodeId, gradient: NodeId) -> Paint {
        let stop_nodes = self.gradient_stops(gradient);
        if stop_nodes.is_empty() {
            // Ink/Stitch fails on `stops[0]`
            return Paint::Solid(Color::BLACK);
        }
        let mut stops = Vec::with_capacity(stop_nodes.len());
        for s in stop_nodes {
            let color = match self.stop_color(s) {
                Ok(ElementColor::Solid(c)) => c,
                _ => Color::BLACK,
            };
            let offset_attr = self.dom.attr(s, "offset").unwrap_or("0").trim();
            let offset = match offset_attr.strip_suffix('%') {
                Some(p) => units::python_float(p).map(|v| v / 100.0),
                None => units::python_float(offset_attr),
            }
            .unwrap_or(0.0);
            let (raw, _) = style::computed_raw(&self.dom, &self.sheets, s, "stop-opacity");
            let opacity = raw
                .and_then(|v| {
                    let v = v.trim().to_string();
                    match v.strip_suffix('%') {
                        Some(p) => units::python_float(p).map(|x| x / 100.0),
                        None => units::python_float(&v),
                    }
                })
                .unwrap_or(1.0)
                .clamp(0.0, 1.0);
            stops.push(GradientStop { offset, color, opacity });
        }
        // `gradient.apply_transform()` (unrounded gradientTransform) runs
        // before the start and end are read; the default underlay angle
        // (`FillStitch.fill_underlay_angle` → `gradient_angle`) is computed
        // earlier, from the untransformed x1 y1 x2 y2.
        let grad_t = self.dom.attr(gradient, "gradientTransform").map(units::parse_transform);
        let dim = |name: &str| units::opt_to_px(self.dom.attr(gradient, name));
        let raw1 = Point::new(dim("x1"), dim("y1"));
        let raw2 = Point::new(dim("x2"), dim("y2"));
        let (p1, p2) = match &grad_t {
            Some(g) => (g.apply(raw1), g.apply(raw2)),
            None => (raw1, raw2),
        };
        let t = self.node_transform(node);
        let (start, end) = (t.apply(p1), t.apply(p2));
        let angle_line = Some([t.apply(raw1), t.apply(raw2)]).filter(|l| l[0] != start || l[1] != end);
        Paint::LinearGradient { start, end, stops, angle_line }
    }

    // ------------------------------------------------------------------
    // transforms

    /// Ink/Stitch `get_node_transform`: the node's and its ancestor groups'
    /// transforms (each one through inkex's lossy string form), then the
    /// viewBox transform. The chain stops at the first ancestor that is
    /// neither `<g>` nor `<a>`.
    fn node_transform(&self, node: NodeId) -> Transform {
        let mut mat = Transform::IDENTITY;
        let mut cur = Some(node);
        while let Some(n) = cur {
            if let Some(t) = attr_transform_rounded(&self.dom, n) {
                mat = t.then_inner(&mat);
            }
            cur = self.dom.parent(n).filter(|&p| self.dom.is(p, "g") || self.dom.is(p, "a"));
        }
        self.viewbox.then_inner(&mat)
    }

    /// inkex `element.composed_transform()`: all ancestors, unrounded, no
    /// viewBox.
    fn composed_transform(&self, node: NodeId) -> Transform {
        let mut mat = own_transform(&self.dom, node);
        for a in self.dom.ancestors(node) {
            mat = own_transform(&self.dom, a).then_inner(&mat);
        }
        mat
    }

    /// `node.transform = t`.
    fn set_transform(&mut self, node: NodeId, t: &Transform) {
        let s = t.to_svg_string();
        if s.is_empty() {
            self.dom.remove_attr_ns(node, "", "transform");
        } else {
            self.dom.set_attr_ns(node, "", "transform", s);
        }
    }

    // ------------------------------------------------------------------
    // paths

    /// `EmbroideryElement.path`: the untransformed superpath.
    fn element_csp(&self, node: NodeId) -> Vec<SubPath> {
        to_superpath(&shape_commands(&self.dom, node))
    }

    /// `EmbroideryElement.parse_path()`.
    fn parse_path(&self, node: NodeId) -> Vec<SubPath> {
        csp_transform(&self.element_csp(node), &self.node_transform(node))
    }

    // ------------------------------------------------------------------
    // commands

    fn is_command(&self, node: NodeId) -> bool {
        self.dom.attr_ns(node, INKSCAPE_NS, "connection-start").is_some() || self.dom.attr_ns(node, INKSCAPE_NS, "connection-end").is_some()
    }

    fn is_command_symbol(&self, node: NodeId) -> bool {
        self.dom.attr_ns(node, XLINK_NS, "href").and_then(|h| h.strip_prefix("#inkstitch_")).is_some_and(|name| COMMANDS.contains(&name))
    }

    /// `BaseCommand.parse_symbol`: command name from the symbol's id.
    fn symbol_command_name(&self, symbol: NodeId) -> Option<String> {
        if !self.dom.is(symbol, "symbol") {
            return None;
        }
        let name = self.dom.attr(symbol, "id")?.strip_prefix("inkstitch_")?;
        // "inkstitch_trim-5" (duplicated symbol) is still "trim"
        Some(name.split('-').next().unwrap_or(name).to_string())
    }

    fn use_position(&self, use_node: NodeId) -> Point {
        let f = |name: &str| self.dom.attr(use_node, name).and_then(units::python_float).unwrap_or(0.0);
        self.node_transform(use_node).apply(Point::new(f("x"), f("y")))
    }

    /// `Command(connector)`; `None` where Python raises `CommandParseError`.
    fn parse_command(&mut self, connector: NodeId) -> Option<CommandInfo> {
        let d = self.dom.attr(connector, "d")?;
        if to_superpath(&path_data::parse_path(d)).is_empty() {
            return None;
        }
        let start_url = self.dom.attr_ns(connector, INKSCAPE_NS, "connection-start").map(str::to_string);
        let end_url = self.dom.attr_ns(connector, INKSCAPE_NS, "connection-end").map(str::to_string);
        let mut neighbors = [self.node_by_url(start_url.as_deref())?, self.node_by_url(end_url.as_deref())?];
        let symbol_is_end = !self.dom.is(neighbors[0], "use");
        if symbol_is_end {
            neighbors.reverse();
        }
        if !self.dom.is(neighbors[0], "use") {
            return None;
        }
        let use_node = neighbors[0];
        let href = self.dom.attr_ns(use_node, XLINK_NS, "href").map(str::to_string);
        let symbol = self.node_by_url(href.as_deref())?;
        let name = self.symbol_command_name(symbol)?;
        Some(CommandInfo { name, target_point: self.use_position(use_node), connector, use_node, target: neighbors[1], symbol_is_end })
    }

    /// Ink/Stitch `find_commands(node)`.
    fn find_commands(&mut self, node: NodeId) -> Vec<CommandInfo> {
        let Some(id) = self.dom.attr(node, "id") else { return Vec::new() };
        let key = format!("#{id}");
        self.ensure_index();
        let Some(connectors) = self.connectors.get(&key).cloned() else { return Vec::new() };
        connectors.into_iter().filter_map(|c| self.parse_command(c)).collect()
    }

    /// `_standalone_commands`: every `<use>` of an Ink/Stitch symbol.
    fn standalone_commands(&mut self) -> Vec<(String, NodeId)> {
        let mut out = Vec::new();
        for n in self.dom.descendants(self.dom.root) {
            if !self.dom.is(n, "use") {
                continue;
            }
            let Some(href) = self.dom.attr_ns(n, XLINK_NS, "href").filter(|h| h.starts_with("#inkstitch_")).map(str::to_string) else { continue };
            let Some(symbol) = self.node_by_url(Some(&href)) else { continue };
            if let Some(name) = self.symbol_command_name(symbol) {
                out.push((name, n));
            }
        }
        out
    }

    // ------------------------------------------------------------------
    // markers

    /// Which Ink/Stitch marker (`anchor-line`, `pattern`, `guide-line`) the
    /// node's inline style puts at its start, if any.
    ///
    /// Ink/Stitch looks for the literal text
    /// `marker-start:url(#inkstitch-<kind>-marker` in the `style` attribute;
    /// by then inkex has rewritten the attribute in normalised form (no
    /// spaces, `marker` shorthand expanded), so the check is made on the
    /// parsed declarations.
    fn marker_kind(&self, node: NodeId) -> Option<&'static str> {
        let style = self.dom.attr(node, "style")?;
        if !style.contains("marker") {
            return None;
        }
        let decls = style::parse_declarations(style);
        let value = decls.iter().find(|d| d.name == "marker-start").or_else(|| decls.iter().find(|d| d.name == "marker"))?;
        let v: String = value.value.chars().filter(|c| !c.is_whitespace() && *c != '"' && *c != '\'').collect();
        MARKERS.into_iter().find(|m| v.starts_with(&format!("url(#inkstitch-{m}-marker")))
    }

    /// Ink/Stitch `has_marker(node)`.
    fn has_marker(&self, node: NodeId) -> bool {
        self.marker_kind(node).is_some()
    }

    /// The marker elements `get_marker_elements` would find for `node`: its
    /// embroiderable siblings (children of the parent group) that carry an
    /// Ink/Stitch marker, grouped by kind.
    fn markers_for(&mut self, node: NodeId) -> Vec<Marker> {
        let Some(parent) = self.dom.parent(node).filter(|&p| self.dom.is(p, "g")) else { return Vec::new() };
        let mut out = Vec::new();
        for kind in MARKERS {
            for sibling in self.dom.children(parent).to_vec() {
                if self.marker_kind(sibling) != Some(kind) || !is_embroiderable(&self.dom, sibling) {
                    continue;
                }
                let has_fill = self.fill_color(sibling) != ElementColor::None;
                let has_stroke = self.stroke_color(sibling) != ElementColor::None;
                out.push(Marker { kind: kind.to_string(), path: self.parse_path(sibling), has_fill, has_stroke, params: self.params_of(sibling) });
            }
        }
        out
    }

    // ------------------------------------------------------------------
    // clipping

    /// inkex `element.path` for the content of a clip: a shape's own path, a
    /// `<use>`'s referenced path, or (groups, `clipPath`) the concatenation
    /// of the children's transformed paths — see [`clip_path`].
    fn clip_content(&mut self, node: NodeId, depth: usize) -> Vec<clip_path::Seg> {
        if depth > MAX_CLONE_DEPTH {
            return Vec::new();
        }
        if is_embroiderable(&self.dom, node) {
            return if self.dom.is(node, "path") {
                self.dom.attr(node, "d").map(clip_path::from_d).unwrap_or_default()
            } else if self.dom.is(node, "circle") || self.dom.is(node, "ellipse") {
                // "M .. a .. a .. z": the arcs are relative
                clip_path::from_commands(&shape_commands(&self.dom, node), Some(b"Maaz"))
            } else {
                clip_path::from_commands(&shape_commands(&self.dom, node), None)
            };
        }
        if self.dom.is(node, "use") {
            return match self.href(node) {
                Some(h) => {
                    let t = own_transform(&self.dom, h);
                    clip_path::transform(&self.clip_content(h, depth + 1), &t)
                }
                None => Vec::new(),
            };
        }
        if !(self.dom.is(node, "g") || self.dom.is(node, "clipPath") || self.dom.is(node, "a") || self.dom.is(node, "symbol") || self.dom.is(node, "svg")) {
            return Vec::new();
        }
        let mut out = Vec::new();
        for child in self.dom.children(node).to_vec() {
            let t = own_transform(&self.dom, child);
            out.extend(clip_path::transform(&self.clip_content(child, depth + 1), &t));
        }
        out
    }

    /// `_get_path_effects`.
    fn powerclip_mode(&mut self, node: NodeId) -> &'static str {
        let Some(effects) = self.dom.attr_ns(node, INKSCAPE_NS, "path-effect").map(str::to_string) else { return "standard" };
        for effect in effects.split(';') {
            let Some(e) = self.element_by_id(effect.get(1..).unwrap_or("")) else { continue };
            if self.dom.attr(e, "effect") != Some("powerclip") {
                continue;
            }
            let flag = |name: &str| matches!(self.dom.attr(e, name), Some("1" | "true" | "True"));
            return if flag("hide_clip") || flag("flatten") {
                "ignore"
            } else if flag("inverse") {
                "inverse"
            } else {
                "effect"
            };
        }
        "standard"
    }

    /// The clip outline of one node or group in document pixels, before
    /// flattening (`lib/svg/clip.py::_clip_paths` up to `clip_element.paths`).
    fn clip_outline(&mut self, node: NodeId) -> Option<Vec<SubPath>> {
        let (raw, element) = style::computed_raw(&self.dom, &self.sheets, node, "clip-path");
        element?;
        let raw = raw?;
        let rest = raw.trim().strip_prefix("url(")?;
        let target = rest[..rest.find(')')?].trim().trim_matches(|c| c == '"' || c == '\'').trim_start_matches('#').to_string();
        let clip = self.element_by_id(&target)?;
        let composed = self.composed_transform(node);
        match self.powerclip_mode(node) {
            "ignore" => None,
            "inverse" => {
                let path = self.dom.descendants(clip).into_iter().find(|&p| self.dom.is(p, "path") && self.dom.attr(p, "class") == Some("powerclip"))?;
                // path.transform @= transform, then the path is read as an element
                let t = own_transform(&self.dom, path).then_inner(&composed).str_roundtrip().unwrap_or(Transform::IDENTITY);
                let mut mat = t;
                let mut cur = self.dom.parent(path).filter(|&p| self.dom.is(p, "g") || self.dom.is(p, "a"));
                while let Some(n) = cur {
                    if let Some(pt) = attr_transform_rounded(&self.dom, n) {
                        mat = pt.then_inner(&mat);
                    }
                    cur = self.dom.parent(n).filter(|&p| self.dom.is(p, "g") || self.dom.is(p, "a"));
                }
                Some(csp_transform(&self.element_csp(path), &self.viewbox.then_inner(&mat)))
            }
            _ => {
                // clip.transform = composed transform of the clipped node
                let mut mat = composed.str_roundtrip().unwrap_or(Transform::IDENTITY);
                let mut cur = self.dom.parent(clip).filter(|&p| self.dom.is(p, "g") || self.dom.is(p, "a"));
                while let Some(n) = cur {
                    if let Some(pt) = attr_transform_rounded(&self.dom, n) {
                        mat = pt.then_inner(&mat);
                    }
                    cur = self.dom.parent(n).filter(|&p| self.dom.is(p, "g") || self.dom.is(p, "a"));
                }
                let content = to_superpath(&clip_path::to_commands(&self.clip_content(clip, 0)));
                Some(csp_transform(&content, &self.viewbox.then_inner(&mat)))
            }
        }
    }

    /// `_clip_paths`' polygon: rings with more than three points, the largest
    /// one as shell and the others as holes, made valid.
    fn clip_geometry(outline: &[SubPath]) -> Option<Geometry> {
        let mut rings: Vec<Vec<Point>> = flatten(outline).into_iter().filter(|p| p.len() > 3).collect();
        if rings.is_empty() {
            return None;
        }
        let area = |ring: &Vec<Point>| -> f64 {
            let mut closed = ring.clone();
            if closed.first() != closed.last() {
                closed.push(closed[0]);
            }
            kernel::polygon(&closed, &[]).and_then(|g| g.area()).unwrap_or(0.0)
        };
        let mut keyed: Vec<(f64, Vec<Point>)> = rings.drain(..).map(|r| (area(&r), r)).collect();
        // Python's sort is stable; reverse=True keeps the original order of equal keys
        keyed.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut closed: Vec<Vec<Point>> = keyed
            .into_iter()
            .map(|(_, mut r)| {
                if r.first() != r.last() {
                    r.push(r[0]);
                }
                r
            })
            .collect();
        let shell = closed.remove(0);
        kernel::polygon(&shell, &closed).ok()?.make_valid().ok()
    }

    /// `get_clip_path(node)`, expressed as an outline for
    /// `SourceObject::clip` (see the field's documentation).
    fn clip_for(&mut self, node: NodeId) -> Option<Vec<SubPath>> {
        let mut outlines: Vec<Vec<SubPath>> = Vec::new();
        let mut chain = vec![node];
        chain.extend(self.dom.ancestors(node).filter(|&a| self.dom.is(a, "g")));
        for n in chain {
            if let Some(o) = self.clip_outline(n) {
                if flatten(&o).iter().any(|p| p.len() > 3) {
                    outlines.push(o);
                }
            }
        }
        match outlines.len() {
            0 => None,
            1 => outlines.pop(),
            _ => {
                // nested clips: intersect them as Ink/Stitch does (an empty
                // intermediate result is replaced by the next clip) and hand
                // the result on as rings.
                let mut clip: Option<Geometry> = None;
                for o in &outlines {
                    let g = Self::clip_geometry(o);
                    clip = match (clip, g) {
                        (Some(c), Some(g)) if !c.is_empty().unwrap_or(true) => c.intersection(&g).ok(),
                        (_, Some(g)) => Some(g),
                        (c, None) => c,
                    };
                }
                let clip = clip.filter(|c| !c.is_empty().unwrap_or(true))?;
                let mut out = Vec::new();
                for poly in kernel::polygons(&clip).ok()? {
                    let (shell, holes) = kernel::polygon_rings(&poly).ok()?;
                    for ring in std::iter::once(shell).chain(holes) {
                        out.push(SubPath { nodes: ring.into_iter().map(|p| [p, p, p]).collect(), closed: true, closed_absolute: true });
                    }
                }
                (!out.is_empty()).then_some(out)
            }
        }
    }

    // ------------------------------------------------------------------
    // traversal (lib/elements/utils/nodes.py)

    fn is_clone(&mut self, node: NodeId) -> bool {
        self.dom.is(node, "use") && self.href(node).is_some() && !self.is_command_symbol(node)
    }

    /// `iterate_nodes`' `walk`: post-order list of nodes to embroider.
    fn walk(&mut self, node: NodeId, out: &mut Vec<NodeId>) {
        if self.bool_param(node, "ignore_object", false) || self.find_commands(node).iter().any(|c| c.name == "ignore_object") {
            return;
        }
        let is_group = self.dom.is(node, "g");
        if is_group && self.dom.attr_ns(node, INKSCAPE_NS, "groupmode") == Some("layer") {
            let ignored = self.ignore_layer_uses.iter().any(|&u| self.dom.ancestors(u).any(|a| a == node));
            if ignored {
                return;
            }
        }
        let embroiderable = is_embroiderable(&self.dom, node);
        if (embroiderable || is_group) && self.get_style(node, "display", Some("inline")).is_none() {
            return;
        }
        // defs, masks and clippaths can contain embroiderable elements but
        // should never be rendered directly
        if self.dom.is(node, "defs") || self.dom.is(node, "mask") || self.dom.is(node, "clipPath") {
            return;
        }
        if self.is_command(node) || self.dom.attr_ns(node, INKSCAPE_NS, "connector-type").is_some_and(|v| !v.is_empty()) {
            return;
        }
        for child in self.dom.children(node).to_vec() {
            self.walk(child, out);
        }
        if is_group {
            return;
        }
        if (embroiderable || self.is_clone(node)) && !self.has_marker(node) {
            out.push(node);
        } else if self.dom.is(node, "text") {
            self.report.text_elements += 1;
        } else if self.dom.is(node, "image") {
            self.report.image_elements += 1;
            self.image_nodes.push(node);
        }
    }

    fn params_of(&self, node: NodeId) -> BTreeMap<String, String> {
        self.dom.node(node).attrs.iter().filter(|a| a.ns == INKSTITCH_NS).map(|a| (a.name.clone(), a.value.clone())).collect()
    }

    /// inkex's `equivalent_transform_scale` of the document.
    fn viewport_scale(&self) -> f64 {
        let root = self.dom.root;
        let viewbox = self.dom.attr(root, "viewBox").map(units::numbers).filter(|v| v.len() == 4);
        let side = |name: &str, i: usize| {
            let user = viewbox.as_ref().map_or(0.0, |v| v[i]);
            let size = self.dom.attr(root, name).map_or(0.0, units::to_px);
            let size = if size != 0.0 { size } else { user };
            size / if user != 0.0 { user } else { size }
        };
        let scale = side("width", 2).max(side("height", 3));
        if scale.is_finite() && scale != 0.0 {
            scale
        } else {
            1.0
        }
    }

    fn synth_id(&mut self, prefix: &str) -> String {
        loop {
            self.synth_ids += 1;
            let id = format!("{prefix}-{}", self.synth_ids);
            if !self.id_set.contains(&id) {
                return id;
            }
        }
    }

    /// `node_to_elements`, producing the object the elements are made from.
    fn node_to_objects(&mut self, node: NodeId, depth: usize, out: &mut Vec<SourceObject>) {
        // node.style('display'): the inline style only
        if style::inline_style(&self.dom, node).iter().any(|d| d.name == "display" && d.value == "none") {
            return;
        }
        if self.is_clone(node) {
            self.clone_to_objects(node, depth, out);
            return;
        }
        if !is_embroiderable(&self.dom, node) {
            return;
        }
        let commands_abs: Vec<PathCmd> = shape_commands(&self.dom, node);
        if commands_abs.is_empty() {
            self.report.empty_paths += 1;
            return;
        }
        if self.has_marker(node) || self.bool_param(node, "sew_stack_only", false) {
            return;
        }

        let fill_color = self.fill_color(node);
        let stroke_color = self.stroke_color(node);
        let fill = match fill_color {
            _ if self.get_style(node, "fill-opacity", None).as_deref() == Some("0") => None,
            ElementColor::None => None,
            ElementColor::Solid(c) => Some(Paint::Solid(c)),
            ElementColor::LinearGradient(g) => Some(self.gradient_paint(node, g)),
            ElementColor::Other => Some(Paint::Solid(Color::BLACK)),
        };
        // Stroke.color hands a gradient to ThreadColor, which makes it black
        let stroke = match stroke_color {
            ElementColor::None => None,
            ElementColor::Solid(c) => Some(Paint::Solid(c)),
            ElementColor::LinearGradient(_) | ElementColor::Other => Some(Paint::Solid(Color::BLACK)),
        };
        if fill.is_none() && stroke.is_none() {
            self.report.unpainted += 1;
            return;
        }

        let transform = self.node_transform(node);
        let path = csp_transform(&to_superpath(&commands_abs), &transform);
        let width = self.get_style(node, "stroke-width", Some("1.0")).and_then(|w| units::convert_length(&w)).unwrap_or(1.0);
        let stroke_width = width * stroke_scale(&transform);
        let stroke_dashed = self.get_style(node, "stroke-dasharray", None).is_some();

        let mut params = self.params_of(node);
        // Not Ink/Stitch parameters: SVG style values the satin code reads
        // (`get_join_style_args`). The colon keeps them apart from real ones.
        for prop in ["stroke-linejoin", "stroke-miterlimit"] {
            if let Some(v) = self.get_style(node, prop, None) {
                params.insert(format!("svg:{prop}"), v);
            }
        }
        // where Inkscape turns the object about, px from its middle (cross stitch grids turn about it too)
        for axis in ["transform-center-x", "transform-center-y"] {
            if let Some(v) = self.dom.attr_ns(node, INKSCAPE_NS, axis).filter(|v| !v.is_empty()) {
                params.insert(format!("inkscape:{axis}"), (units::to_px(v) * self.viewport_scale()).to_string());
            }
        }
        let commands = self.find_commands(node).into_iter().map(|c| Command { name: c.name, target_point: c.target_point }).collect();
        let id = match self.dom.attr(node, "id") {
            Some(id) => id.to_string(),
            None => {
                // Ink/Stitch would have inkex invent a random id when needed
                let tag = self.dom.node(node).tag.clone();
                self.synth_id(&tag)
            }
        };
        out.push(SourceObject {
            id,
            label: self.dom.attr_ns(node, INKSCAPE_NS, "label").map(str::to_string),
            path,
            fill,
            stroke,
            stroke_width,
            stroke_dashed,
            stroke_pressure: None,
            stroke_alignment: Default::default(),
            params,
            commands,
            markers: self.markers_for(node),
            clip: self.clip_for(node),
            transform: transform.to_affine(),
            knockout_original: None,
            density_image: None,
            density_mask: None,
            lettering: None,
            two_tone: None,
        });
    }

    // ------------------------------------------------------------------
    // clones (lib/elements/clone.py)

    /// Register the ids of a subtree that was just added to the document,
    /// renaming duplicates the way inkex does (appending `-1`).
    fn register_node(&mut self, node: NodeId) {
        if let Some(id) = self.dom.attr(node, "id").map(str::to_string) {
            let mut new_id = id.clone();
            while self.id_set.contains(&new_id) {
                new_id.push_str("-1");
            }
            if new_id != id {
                self.dom.set_attr_ns(node, "", "id", new_id.clone());
            }
            self.id_set.insert(new_id);
        }
        self.index_dirty = true;
    }

    /// Remove a subtree from the document.
    fn delete(&mut self, node: NodeId) {
        for n in self.dom.subtree(node) {
            if let Some(id) = self.dom.attr(n, "id") {
                self.id_set.remove(id);
            }
        }
        self.dom.detach(node);
        self.index_dirty = true;
    }

    /// `clone_with_fixup(parent, node)`.
    fn clone_with_fixup(&mut self, parent: NodeId, node: NodeId) -> NodeId {
        let mut id_map: HashMap<String, String> = HashMap::new();
        let ret = self.clone_children(parent, node, &mut id_map);
        for n in self.dom.subtree(ret) {
            for attr in ["connection-start", "connection-end"] {
                if let Some(new) = self.dom.attr_ns(n, INKSCAPE_NS, attr).and_then(|v| id_map.get(v)).cloned() {
                    self.dom.set_attr_ns(n, INKSCAPE_NS, attr, new);
                }
            }
        }
        self.index_dirty = true;
        ret
    }

    fn clone_children(&mut self, parent: NodeId, node: NodeId, id_map: &mut HashMap<String, String>) -> NodeId {
        let cloned = self.dom.copy_no_children(node);
        self.dom.append_child(parent, cloned);
        self.register_node(cloned);
        match (self.dom.attr(node, "id"), self.dom.attr(cloned, "id")) {
            (Some(old), Some(new)) => {
                id_map.insert(format!("#{old}"), format!("#{new}"));
            }
            _ => {
                // inkex gives both nodes random ids here; only the copy needs one
                let tag = self.dom.node(node).tag.clone();
                let id = self.synth_id(&tag);
                self.dom.set_attr_ns(cloned, "", "id", id.clone());
                self.id_set.insert(id);
            }
        }
        for child in self.dom.children(node).to_vec() {
            if !self.dom.is(child, "title") {
                self.clone_children(cloned, child, id_map);
            }
        }
        cloned
    }

    /// `lib/svg/svg.py::point_upwards`.
    fn point_upwards(&mut self, node: NodeId) {
        let t = self.composed_transform(node);
        let Some(mut compensation) = Transform::new(t.a(), t.b(), t.c(), t.d(), 0.0, 0.0).inverse() else { return };
        let scale_vector = compensation.apply(Point::new(1.0, 1.0));
        let scale_factor = 2f64.sqrt() / (scale_vector.x * scale_vector.x + scale_vector.y * scale_vector.y).sqrt();
        compensation.add_scale(scale_factor, scale_factor);
        let f = |name: &str| self.dom.attr(node, name).and_then(units::python_float).unwrap_or(0.0);
        let correction = Transform::translate(f("x"), f("y")).then_inner(&compensation);
        let new = own_transform(&self.dom, node).then_inner(&correction);
        self.set_transform(node, &new);
        self.dom.remove_attr_ns(node, "", "x");
        self.dom.remove_attr_ns(node, "", "y");
    }

    /// `Command.clone(new_target)`: copy a command's group, symbol and
    /// connector next to the new target.
    fn clone_command(&mut self, command: &CommandInfo, new_target: NodeId) -> Option<NodeId> {
        let group = self.dom.parent(command.connector)?;
        let new_parent = self.dom.parent(new_target)?;
        let relative = self.composed_transform(command.target).inverse()?.then_inner(&self.composed_transform(group));
        let cloned_group = self.dom.copy_no_children(group);
        let group_t = own_transform(&self.dom, new_target).then_inner(&relative);
        self.set_transform(cloned_group, &group_t);
        self.dom.append_child(new_parent, cloned_group);
        self.register_node(cloned_group);

        let symbol = self.dom.copy_no_children(command.use_node);
        self.dom.append_child(cloned_group, symbol);
        self.register_node(symbol);
        self.point_upwards(symbol);

        let connector = self.dom.copy_no_children(command.connector);
        self.dom.insert_child(cloned_group, 0, connector);
        self.register_node(connector);
        let ensure_id = |this: &mut Loader, n: NodeId| -> String {
            match this.dom.attr(n, "id") {
                Some(id) => id.to_string(),
                None => {
                    let id = this.synth_id("node");
                    this.dom.set_attr_ns(n, "", "id", id.clone());
                    this.id_set.insert(id.clone());
                    id
                }
            }
        };
        let symbol_id = ensure_id(self, symbol);
        let target_id = ensure_id(self, new_target);
        let (symbol_attr, target_attr) = if command.symbol_is_end { ("connection-end", "connection-start") } else { ("connection-start", "connection-end") };
        self.dom.set_attr_ns(connector, INKSCAPE_NS, symbol_attr, format!("#{symbol_id}"));
        self.dom.set_attr_ns(connector, INKSCAPE_NS, target_attr, format!("#{target_id}"));
        self.index_dirty = true;
        Some(cloned_group)
    }

    /// `Clone.apply_angles`.
    fn apply_angles(&mut self, use_node: NodeId, cloned_node: NodeId, transform: &Transform) {
        let clone_fill_angle = self.param(use_node, "angle").and_then(units::python_float);
        let flip = self.bool_param(use_node, "flip_angle", false);
        let angle_transform = Transform::new(transform.a(), transform.b(), transform.c(), transform.d(), 0.0, 0.0);
        for node in self.dom.subtree(cloned_node) {
            if !is_embroiderable(&self.dom, node) {
                continue;
            }
            let has_fill = self.get_style(node, "fill", Some("black")).is_some() && self.get_style(node, "fill-opacity", None).as_deref() != Some("0");
            if !has_fill {
                continue;
            }
            let mut element_angle = match clone_fill_angle {
                Some(a) => a,
                None => {
                    let element_angle = self.dom.attr_ns(node, INKSTITCH_NS, "angle").and_then(units::python_float).unwrap_or(0.0);
                    let rot = units::parse_transform(&format!("rotate({})", -element_angle));
                    let v = angle_transform.then_inner(&rot).apply(Point::new(1.0, 0.0));
                    // Vector2d.angle is None for a zero vector
                    let angle = if v.x == 0.0 && v.y == 0.0 { 0.0 } else { v.y.atan2(v.x) };
                    -angle.to_degrees()
                }
            };
            if flip {
                element_angle = -element_angle;
            }
            let rounded = (element_angle * 1e6).round() / 1e6;
            self.set_param(node, "angle", format!("{rounded}"));
        }
    }

    /// `Clone.resolve_clone()`: returns the resolved node followed by the
    /// command groups copied for it.
    fn resolve_clone(&mut self, use_node: NodeId, depth: usize) -> Option<Vec<NodeId>> {
        if depth > MAX_CLONE_DEPTH {
            self.report.warnings.push("clone nesting too deep (cyclic <use> references?)".to_string());
            return None;
        }
        let parent = self.dom.parent(use_node)?;
        let source = self.href(use_node)?;
        let source_parent = self.dom.parent(source)?;
        if self.dom.ancestors(use_node).any(|a| a == source) {
            self.report.warnings.push("a <use> element references one of its own ancestors; skipped".to_string());
            return None;
        }
        let mut cloned = self.clone_with_fixup(parent, source);

        // resolve nested clones as if they sat next to the source
        self.dom.append_child(source_parent, cloned);
        if self.is_clone(cloned) {
            if let Some(resolved) = self.resolve_clone(cloned, depth + 1) {
                self.dom.replace(cloned, resolved[0]);
                self.delete(cloned);
                cloned = resolved[0];
                self.register_subtree_ids(cloned);
            }
        } else {
            let mut nested = Vec::new();
            for n in self.dom.descendants(cloned) {
                if self.is_clone(n) {
                    nested.push(n);
                }
            }
            for n in nested {
                if let Some(resolved) = self.resolve_clone(n, depth + 1) {
                    self.dom.replace(n, resolved[0]);
                    self.delete(n);
                    self.register_subtree_ids(resolved[0]);
                }
            }
        }
        self.dom.append_child(parent, cloned);
        self.index_dirty = true;

        let f = |name: &str| self.dom.attr(use_node, name).and_then(units::python_float).unwrap_or(0.0);
        let clone_translate = units::parse_transform(&format!("translate({}, {})", f("x"), f("y")));
        let use_t = own_transform(&self.dom, use_node).then_inner(&clone_translate);
        let is_symbol = self.dom.is(cloned, "symbol");
        if is_symbol {
            for child in self.dom.children(cloned).to_vec() {
                let t = use_t.then_inner(&own_transform(&self.dom, child));
                self.set_transform(child, &t);
            }
        } else {
            let t = use_t.then_inner(&own_transform(&self.dom, cloned));
            self.set_transform(cloned, &t);
        }

        // cloned_node.style = self.node.style + cloned_node.style
        let mut merged = style::inline_style(&self.dom, use_node);
        for d in style::inline_style(&self.dom, cloned) {
            match merged.iter_mut().find(|m| m.name == d.name) {
                Some(m) => {
                    if !m.important || d.important {
                        *m = d;
                    }
                }
                None => merged.push(d),
            }
        }
        if merged.is_empty() {
            self.dom.remove_attr_ns(cloned, "", "style");
        } else {
            let s = merged.iter().map(|d| format!("{}:{}", d.name, d.value)).collect::<Vec<_>>().join(";");
            self.dom.set_attr_ns(cloned, "", "style", s);
        }

        let source_transform = if is_symbol { self.composed_transform(parent) } else { self.composed_transform(source_parent) };
        if let Some(inv) = source_transform.inverse() {
            let angle_transform = self.composed_transform(use_node).then_inner(&inv);
            self.apply_angles(use_node, cloned, &angle_transform);
        }

        let mut ret = vec![cloned];
        // point_command_symbols_up
        for n in self.dom.descendants(cloned) {
            if self.dom.is(n, "use") {
                if let Some(h) = self.href(n) {
                    if self.dom.attr(h, "id").is_some_and(|id| id.starts_with("inkstitch_")) {
                        self.point_upwards(n);
                    }
                }
            }
        }
        for command in self.find_commands(source) {
            if let Some(group) = self.clone_command(&command, cloned) {
                ret.push(group);
            }
        }
        Some(ret)
    }

    /// Re-register ids after a subtree moved back into the tree (no renames
    /// are expected; this only keeps `id_set` in sync).
    fn register_subtree_ids(&mut self, node: NodeId) {
        for n in self.dom.subtree(node) {
            if let Some(id) = self.dom.attr(n, "id") {
                self.id_set.insert(id.to_string());
            }
        }
        self.index_dirty = true;
    }

    /// `Clone.to_stitch_groups` / `clone_elements`: the objects of the
    /// resolved copy.
    fn clone_to_objects(&mut self, use_node: NodeId, depth: usize, out: &mut Vec<SourceObject>) {
        if !self.bool_param(use_node, "clone", true) {
            return;
        }
        let Some(cloned_nodes) = self.resolve_clone(use_node, depth) else { return };
        self.report.clones += 1;
        let mut nodes = Vec::new();
        self.walk(cloned_nodes[0], &mut nodes);
        for n in nodes {
            self.node_to_objects(n, depth + 1, out);
        }
        for n in cloned_nodes {
            self.delete(n);
        }
    }

    // ------------------------------------------------------------------
    // metadata, legacy update, top level

    fn metadata_element(&self) -> Option<NodeId> {
        self.dom.children(self.dom.root).iter().copied().find(|&c| self.dom.is(c, "metadata"))
    }

    /// `InkStitchMetadata[name]`: the JSON-decoded text of the item.
    fn metadata_item(&self, name: &str) -> Option<serde_json::Value> {
        let md = self.metadata_element()?;
        let item = self.dom.children(md).iter().copied().find(|&c| {
            let n = self.dom.node(c);
            n.ns == INKSTITCH_NS && n.tag == name
        })?;
        serde_json::from_str(self.dom.node(item).text.trim()).ok().filter(|v: &serde_json::Value| !v.is_null())
    }

    fn metadata(&self) -> Metadata {
        let number = |name: &str| -> Option<f64> {
            match self.metadata_item(name)? {
                serde_json::Value::Number(n) => n.as_f64(),
                serde_json::Value::String(s) => units::python_float(&s),
                _ => None,
            }
        };
        let defaults = Metadata::default();
        Metadata {
            min_stitch_len_mm: number("min_stitch_len_mm").unwrap_or(defaults.min_stitch_len_mm),
            collapse_len_mm: number("collapse_len_mm").unwrap_or(defaults.collapse_len_mm),
            min_satin_stroke_width_mm: number("min_satin_stroke_width_mm").unwrap_or(defaults.min_satin_stroke_width_mm),
            rotate_on_export: number("rotate_on_export").unwrap_or(0.0),
            thread_palette: match self.metadata_item("thread-palette") {
                Some(serde_json::Value::String(s)) => Some(s),
                _ => None,
            },
            ..defaults
        }
    }

    /// `update_inkstitch_document` for what can be done without the GUI:
    /// the parameter changes of versions 2, 3 and 4.
    fn update_legacy_document(&mut self) {
        // "//*[local-name()='inkstitch_svg_version']//text()"
        let version_text = self.dom.subtree(self.dom.root).into_iter().find(|&n| self.dom.node(n).tag == "inkstitch_svg_version").map(|n| self.dom.node(n).text.trim().to_string());
        let file_version: i64 = version_text.and_then(|t| t.parse().ok()).unwrap_or(0);
        self.report.svg_version = file_version;
        const CURRENT: i64 = 4;
        if file_version == CURRENT {
            return;
        }
        if file_version > CURRENT {
            self.report.warnings.push(format!("document was written by a newer Ink/Stitch (svg version {file_version}); not everything may work as expected"));
            return;
        }
        let has_inkstitch = self.dom.subtree(self.dom.root).into_iter().any(|n| {
            let node = self.dom.node(n);
            node.ns == INKSTITCH_NS || node.attrs.iter().any(|a| a.ns == INKSTITCH_NS || (a.ns.is_empty() && a.name.starts_with("embroider_")))
        });
        if !has_inkstitch {
            // a new document: nothing to update
            return;
        }
        if file_version < 1 {
            self.report.warnings.push(
                "legacy Ink/Stitch document without a version (or version 0): the version 1 parameter migration (embroider_* attributes, numeric methods, old defaults) is not implemented; update the file in Ink/Stitch first".to_string(),
            );
        }
        if file_version < 3 && self.standalone_legacy_commands() {
            self.report.warnings.push("document uses pre-v3 command symbols (inkstitch_fill_start, ...); renaming/repositioning them is not implemented".to_string());
        }
        self.report.legacy_update_applied = true;
        let nodes: Vec<NodeId> = self.dom.descendants(self.dom.root).into_iter().filter(|&n| is_embroiderable(&self.dom, n)).collect();
        for node in nodes {
            for version in (file_version + 1)..=CURRENT {
                match version {
                    2 => {
                        // _update_to_two: node.style("stroke") is the inline style with its default
                        let stroked = style::inline_style(&self.dom, node).iter().any(|d| d.name == "stroke" && d.value != "none");
                        if self.dom.node(node).tag == "polyline" && stroked {
                            self.set_param(node, "stroke_method", "manual_stitch");
                        }
                    }
                    3 => {
                        if self.param(node, "stroke_method") == Some("zigzag_stitch") {
                            let pull = self.param(node, "pull_compensation_mm").map(str::to_string);
                            if let Some(p) = pull.filter(|p| p != "0") {
                                if let Some(v) = units::python_float(&p) {
                                    self.set_param(node, "stroke_pull_compensation_mm", format!("{}", v / 2.0));
                                }
                            }
                        }
                        if self.bool_param(node, "satin_column", false) {
                            self.set_param(node, "start_at_nearest_point", "False");
                            self.set_param(node, "end_at_nearest_point", "False");
                        }
                    }
                    4 => {
                        if self.fill_color(node) != ElementColor::None {
                            let max_len = self.param(node, "max_stitch_length_mm").and_then(units::python_float);
                            if max_len.is_none() || max_len == Some(0.0) {
                                // the default fill stitch length changed from 3 to 4
                                self.set_param(node, "max_stitch_length_mm", "3");
                            }
                            if !self.bool_param(node, "auto_fill", true) {
                                self.set_param(node, "fill_method", "legacy_fill");
                                self.dom.remove_attr_ns(node, INKSTITCH_NS, "auto_fill");
                            }
                            if self.param(node, "fill_method") == Some("auto_fill") {
                                self.set_param(node, "fill_method", "tatami_fill");
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn standalone_legacy_commands(&self) -> bool {
        const LEGACY: [&str; 7] =
            ["inkstitch_fill_start", "inkstitch_fill_end", "inkstitch_satin_start", "inkstitch_satin_end", "inkstitch_run_start", "inkstitch_run_end", "inkstitch_ripple_target"];
        self.dom.subtree(self.dom.root).into_iter().any(|n| self.dom.is(n, "symbol") && self.dom.attr(n, "id").is_some_and(|id| LEGACY.iter().any(|l| id.starts_with(l))))
    }

    fn load(&mut self, name: &str) -> Result<Design, SvgError> {
        let standalone = self.standalone_commands();
        self.ignore_layer_uses = standalone.iter().filter(|(n, _)| n == "ignore_layer").map(|(_, u)| *u).collect();
        let global = |this: &Loader, command: &str| -> Result<Option<Point>, SvgError> {
            let found: Vec<NodeId> = standalone.iter().filter(|(n, _)| n == command).map(|(_, u)| *u).collect();
            match found.len() {
                0 => Ok(None),
                1 => Ok(Some(this.use_position(found[0]))),
                _ => Err(SvgError::MultipleGlobalCommands { command: command.to_string() }),
            }
        };
        let origin = global(self, "origin")?;
        let stop_position = global(self, "stop_position")?;

        let mut nodes = Vec::new();
        self.walk(self.dom.root, &mut nodes);
        let mut objects = Vec::new();
        for node in nodes {
            self.node_to_objects(node, 0, &mut objects);
        }
        let images = self.image_nodes.clone().into_iter().filter_map(|n| self.raster_image(n)).collect();
        Ok(Design { name: name.to_string(), metadata: self.metadata(), objects, origin, stop_position, images })
    }
}

impl Loader {
    /// An `<image>` as a raster guide: PNG from a `data:` URI or a file
    /// (relative to the SVG's folder), placed by `x`, `y`, `width`, `height`,
    /// `preserveAspectRatio` and the transforms above it.
    fn raster_image(&self, node: NodeId) -> Option<inkstitch_core::design::RasterImage> {
        use base64::Engine;
        let href = self.dom.attr(node, "href").filter(|s| !s.is_empty()).or_else(|| self.dom.attr_ns(node, XLINK_NS, "href"))?.trim().to_string();
        let bytes = if let Some(data) = href.strip_prefix("data:") {
            let (_, b64) = data.split_once(";base64,")?;
            let clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
            base64::engine::general_purpose::STANDARD.decode(clean).ok()?
        } else {
            let path = href.strip_prefix("file://").unwrap_or(&href);
            let path = std::path::Path::new(path);
            let full = if path.is_absolute() { path.to_path_buf() } else { self.base_dir.as_ref()?.join(path) };
            std::fs::read(full).ok()?
        };
        let decoded = image::load_from_memory(&bytes).ok()?.to_rgb8();
        let (iw, ih) = (decoded.width() as f64, decoded.height() as f64);
        let len = |a: &str, d: f64| self.dom.attr(node, a).and_then(units::convert_length).unwrap_or(d);
        let (x, y) = (len("x", 0.0), len("y", 0.0));
        let (w, h) = (len("width", iw), len("height", ih));
        // preserveAspectRatio: "none", or align (default xMidYMid) with meet/slice
        let par = self.dom.attr(node, "preserveAspectRatio").unwrap_or("xMidYMid meet").trim().to_string();
        let (sx, sy, ox, oy) = if par.starts_with("none") {
            (w / iw, h / ih, 0.0, 0.0)
        } else {
            let k = if par.contains("slice") { (w / iw).max(h / ih) } else { (w / iw).min(h / ih) };
            let (dw, dh) = (w - iw * k, h - ih * k);
            let fx = if par.contains("xMin") { 0.0 } else if par.contains("xMax") { 1.0 } else { 0.5 };
            let fy = if par.contains("YMin") { 0.0 } else if par.contains("YMax") { 1.0 } else { 0.5 };
            (k, k, dw * fx, dh * fy)
        };
        let t = self.node_transform(node).to_affine();
        let s = inkstitch_core::geom::Affine::new(sx, 0.0, 0.0, sy, x + ox, y + oy);
        let transform = inkstitch_core::geom::Affine::new(
            t.a * s.a + t.c * s.b,
            t.b * s.a + t.d * s.b,
            t.a * s.c + t.c * s.d,
            t.b * s.c + t.d * s.d,
            t.a * s.e + t.c * s.f + t.e,
            t.b * s.e + t.d * s.f + t.f,
        );
        let id = self.dom.attr(node, "id").unwrap_or("").to_string();
        let name = self.dom.attr_ns(node, INKSCAPE_NS, "label").map(str::to_string).unwrap_or_else(|| id.clone());
        Some(inkstitch_core::design::RasterImage {
            id,
            name,
            hidden: false,
            width: decoded.width() as usize,
            height: decoded.height() as usize,
            rgb: std::sync::Arc::new(decoded.into_raw()),
            transform,
        })
    }
}
