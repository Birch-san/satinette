//! Steps applied to a design before it is stitched. Both are ours (Ink/Stitch
//! has neither) and both are off unless the design's metadata turns them on,
//! so Ink/Stitch parity is unaffected by default.
//!
//! **Knock-out** (`Metadata::knockout`): where an object higher in the
//! stacking order covers part of a fill (a pupil on the white of an eye), that
//! part of the fill is not stitched, so threads do not pile up under threads
//! that hide them. The hole is made `knockout_overlap_mm` smaller than the
//! covering object, so the fill still reaches a little under its edge and no
//! gap opens when the fabric pulls. Fills, satin columns and filled-shape
//! satins cover; running stitches do not (they are too thin to hide a fill).
//! Per object, `knockout` = False keeps a fill whole and `knockout_cover` =
//! False stops an object from cutting holes in what is below it. A fill that
//! falls apart into several pieces becomes several fills, because Ink/Stitch
//! fills take one outline (largest ring) with holes.
//!
//! **Automatic order** (`Metadata::auto_order`): objects are re-ordered to
//! reduce colour changes and jumps. Objects that overlap keep their stacking
//! order (the upper one is stitched later, so it lies on top); objects that do
//! not overlap may move freely. Greedy: keep sewing the current colour while
//! any object of it is free to go, nearest first; otherwise switch to the
//! colour that can sew the most objects in one go.
//!
//! **Appliqué** (`applique` = True on a filled object): instead of filling the
//! shape, sew a placement line, stop (lay the fabric), a tack-down, stop (trim
//! the fabric), and a satin cover along the edge, all in the object's stroke
//! colour (or its fill colour). `applique_cover_width_mm` (3) sets the cover
//! width, `applique_tackdown` = `zigzag` (default) or `running`. The fabric
//! counts as covering for knock-out.
//!
//! **Auto-route** (`auto_route` = a group name): see [`auto_route`].
//!
//! **Basting** (`Metadata::basting`; objects with `basting` = False are left
//! out of it): a long running stitch around the design,
//! sewn first, without lock stitches so it pulls out easily, in the first
//! colour so it adds no thread change.
//!
//! The stacking order is the Affinity layer order (`_layer_index`, set by the
//! bridge) or, for SVG files, document order.

use crate::design::{Basting, Design, Paint, SourceObject};
use crate::elements::satin::{self, shape};
use crate::elements::{kinds_for_object, Element, ElementKind};
use crate::geom::{flatten, Point, SubPath, PIXELS_PER_MM};
use crate::kernel::{self, Geom, Geometry};
use crate::params::ParamAccess;
use std::collections::BTreeMap;

mod auto_route;
mod dashes;
mod join_fill;
mod skeleton;
pub use auto_route::{can_route, route_group, AUTO_ROUTE, AUTO_ROUTE_KEYS, AUTO_ROUTE_ORDER, AUTO_ROUTE_TRIM};
pub use dashes::{dash_spans, wants_dashes, DASH_GAP, DASH_KEYS, DASH_LENGTH, SATIN_DASHED};
pub use join_fill::{wants_join, JOINED_BY, JOIN_FILL, JOIN_FILL_FEATHER, JOIN_FILL_KEYS, JOIN_FILL_LONG_AND_SHORT, JOIN_FILL_OVERLAP};

/// The design as it will be stitched.
pub struct Prepared {
    pub design: Design,
    /// For each object of `design`, the index of the object it came from.
    pub origin: Vec<usize>,
    /// Notes per original object index, for the explanations.
    pub notes: BTreeMap<usize, Vec<String>>,
    /// What automatic order achieved, when it is on.
    pub summary: Option<String>,
    /// Notes about the design as a whole (basting).
    pub design_notes: Vec<String>,
    /// The stitch plan of `design`, when it was already generated while
    /// checking the order.
    plan: Option<(crate::plan::StitchPlan, Vec<crate::elements::ElementIssue>)>,
}

impl Prepared {
    fn identity(design: &Design) -> Prepared {
        Prepared { design: design.clone(), origin: (0..design.objects.len()).collect(), notes: BTreeMap::new(), summary: None, design_notes: Vec::new(), plan: None }
    }

    /// Original object indices in stitching order (each once).
    pub fn order(&self) -> Vec<usize> {
        let mut out: Vec<usize> = Vec::new();
        for &o in &self.origin {
            if out.last() != Some(&o) && !out.contains(&o) {
                out.push(o);
            }
        }
        out
    }
}

fn stacking(obj: &SourceObject, index: usize) -> f64 {
    obj.params.get("_layer_index").and_then(|v| v.trim().parse().ok()).unwrap_or(index as f64)
}

fn name(obj: &SourceObject, index: usize) -> String {
    format!("\u{201c}{}\u{201d}", obj.label.clone().filter(|l| !l.is_empty()).unwrap_or_else(|| format!("Object {}", index + 1)))
}

fn ignored(obj: &SourceObject) -> bool {
    obj.get_boolean_param("ignore_object", false) || obj.commands.iter().any(|c| c.name == "ignore_object")
}

/// The filled area of a path as Ink/Stitch sees it: the largest ring is the
/// outline and every other ring a hole.
pub fn fill_polygon(path: &[SubPath]) -> Option<Geometry> {
    let mut rings: Vec<Vec<Point>> = flatten(path).into_iter().filter(|r| r.len() >= 3).collect();
    if rings.is_empty() {
        return None;
    }
    let area = |r: &Vec<Point>| -> f64 {
        let mut a = 0.0;
        for i in 0..r.len() {
            let (p, q) = (r[i], r[(i + 1) % r.len()]);
            a += p.x * q.y - q.x * p.y;
        }
        (a / 2.0).abs()
    };
    rings.sort_by(|a, b| area(b).total_cmp(&area(a)));
    let close = |mut r: Vec<Point>| {
        if r.first() != r.last() {
            r.push(r[0]);
        }
        r
    };
    let rings: Vec<Vec<Point>> = rings.into_iter().map(close).filter(|r| r.len() >= 4).collect();
    let (shell, holes) = rings.split_first()?;
    let g = kernel::polygon(shell, holes).ok()?;
    let g = if g.is_valid().unwrap_or(false) { g } else { g.make_valid().ok()? };
    (!g.is_empty().unwrap_or(true)).then_some(g)
}

fn buffered_lines(path: &[SubPath], half_width: f64) -> Option<Geometry> {
    let lines: Vec<Vec<Point>> = flatten(path).into_iter().filter(|l| l.len() >= 2).collect();
    if lines.is_empty() {
        return None;
    }
    kernel::multi_line_string(&lines).ok()?.buffer(half_width.max(0.01), 8).ok()
}

/// The area an element's stitches cover.
fn element_footprint(el: &Element) -> Option<Geometry> {
    match el.kind {
        ElementKind::Fill | ElementKind::ShapeSatin => fill_polygon(&el.obj.path),
        ElementKind::Satin => {
            let info = satin::info(el).ok()?;
            if let [r1, r2] = info.rails.as_slice() {
                // a closed satin (a loop): the band between its rails; tracing
                // one rail and back along the other would leave a hole at the seam
                let closed = |r: &[Point]| r.len() >= 4 && r[0].distance(*r.last().unwrap()) < 0.05 * PIXELS_PER_MM;
                if closed(r1) && closed(r2) {
                    let band = kernel::polygon(r1, &[])
                        .and_then(|g| g.make_valid())
                        .and_then(|a| kernel::polygon(r2, &[]).and_then(|g| g.make_valid()).and_then(|b| a.sym_difference(&b)));
                    if let Ok(band) = band {
                        let rails = kernel::multi_line_string(&info.rails).ok()?.buffer(0.25 * PIXELS_PER_MM, 8).ok()?;
                        return band.union(&rails).ok();
                    }
                }
                let mut ring: Vec<Point> = r1.clone();
                ring.extend(r2.iter().rev());
                ring.push(r1[0]);
                if ring.len() >= 4 {
                    if let Ok(g) = kernel::polygon(&ring, &[]).and_then(|g| g.make_valid()) {
                        // rails that touch or cross give a thin or empty polygon: add the rails themselves
                        let rails = kernel::multi_line_string(&info.rails).ok()?.buffer(0.25 * PIXELS_PER_MM, 8).ok()?;
                        return g.union(&rails).ok();
                    }
                }
            }
            buffered_lines(&el.obj.path, el.stroke_width() / 2.0)
        }
        ElementKind::Stroke => buffered_lines(&el.obj.path, (el.stroke_width() / 2.0).max(0.25 * PIXELS_PER_MM)),
    }
}

fn union_all(parts: impl IntoIterator<Item = Geometry>) -> Option<Geometry> {
    let mut acc: Option<Geometry> = None;
    for g in parts {
        acc = Some(match acc {
            None => g,
            Some(a) => a.union(&g).ok()?,
        });
    }
    acc
}

/// The part of an object's stitches that hides what is below it.
struct Footprint {
    covering: Option<Geometry>,
    /// The part of `covering` sewn as fill stitching (for fills cut only by fills).
    covering_fill: Option<Geometry>,
}

/// On a fill: what cuts holes in it when knock-out is on. Unset (or "anything"):
/// whatever covers it; "fills": only fill stitching, not satins or lines, which
/// lie well on top of a fill.
pub const KNOCKOUT_BY: &str = "knockout_by";
pub const KNOCKOUT_BY_FILLS: &str = "fills";

/// Whether only fills above cut holes in this fill.
pub fn knockout_by_fills(obj: &SourceObject) -> bool {
    obj.params.get(KNOCKOUT_BY).is_some_and(|v| v.trim().eq_ignore_ascii_case(KNOCKOUT_BY_FILLS))
}

fn footprint(design: &Design, index: usize, obj: &SourceObject) -> Footprint {
    if ignored(obj) {
        return Footprint { covering: None, covering_fill: None };
    }
    let threshold = design.metadata.satin_threshold_px();
    let mut covering = Vec::new();
    let mut covering_fill = Vec::new();
    for kind in kinds_for_object(obj, threshold) {
        let el = Element { index: index as u32, obj, kind, metadata: &design.metadata };
        if let Some(g) = element_footprint(&el) {
            if kind == ElementKind::Fill {
                if let Ok(c) = Geom::clone(&g) {
                    covering_fill.push(c);
                }
            }
            if kind != ElementKind::Stroke {
                covering.push(g);
            }
        }
    }
    if !obj.get_boolean_param("knockout_cover", true) {
        return Footprint { covering: None, covering_fill: None };
    }
    Footprint { covering: union_all(covering), covering_fill: union_all(covering_fill) }
}

trait CloneGeom {
    fn clone_geom(&self) -> geos::GResult<Geometry>;
}

impl CloneGeom for Geometry {
    fn clone_geom(&self) -> geos::GResult<Geometry> {
        Geom::clone(self)
    }
}

fn polygon_to_path(poly: &Geometry) -> Option<Vec<SubPath>> {
    let (shell, holes) = kernel::polygon_rings(poly).ok()?;
    let ring = |r: Vec<Point>| SubPath { nodes: r.into_iter().map(|p| [p, p, p]).collect(), closed: true, closed_absolute: true };
    let mut out = vec![ring(shell)];
    out.extend(holes.into_iter().map(ring));
    Some(out)
}

/// Knock-out. Returns the new object list (with origins) and notes.
fn knockout(design: &Design, footprints: &[Footprint]) -> (Vec<SourceObject>, Vec<usize>, BTreeMap<usize, Vec<String>>) {
    let overlap = design.metadata.knockout_overlap_mm.max(0.0) * PIXELS_PER_MM;
    let min_area = (0.8 * PIXELS_PER_MM).powi(2);
    let mut objects = Vec::with_capacity(design.objects.len());
    let mut origin = Vec::with_capacity(design.objects.len());
    let mut notes: BTreeMap<usize, Vec<String>> = BTreeMap::new();

    for (i, obj) in design.objects.iter().enumerate() {
        let is_fill_target = obj.fill.is_some() && !shape::is_shape_satin(obj) && !is_applique(obj) && !ignored(obj) && obj.get_boolean_param("knockout", true);
        let fill = if is_fill_target { fill_polygon(&obj.path) } else { None };
        let Some(fill) = fill else {
            objects.push(obj.clone());
            origin.push(i);
            continue;
        };
        let z = stacking(obj, i);
        let mut coverers = Vec::new();
        let mut names = Vec::new();
        // satins that join this fill already meet it as they should
        let joined: Vec<&str> = obj.params.get(JOINED_BY).map(|v| v.split(',').collect()).unwrap_or_default();
        let fills_only = knockout_by_fills(obj);
        for (j, other) in design.objects.iter().enumerate() {
            if j == i || stacking(other, j) <= z || joined.contains(&other.id.as_str()) {
                continue;
            }
            let covering = if fills_only { &footprints[j].covering_fill } else { &footprints[j].covering };
            if let Some(c) = covering {
                if fill.intersects(c).unwrap_or(false) {
                    if let Ok(c) = c.clone_geom() {
                        coverers.push(c);
                        names.push(name(other, j));
                    }
                }
            }
        }
        let hole = union_all(coverers).and_then(|c| c.buffer(-overlap, 8).ok()).filter(|h| !h.is_empty().unwrap_or(true));
        let Some(hole) = hole else {
            objects.push(obj.clone());
            origin.push(i);
            continue;
        };
        let rest = fill.difference(&hole).ok().and_then(|g| if g.is_valid().unwrap_or(false) { Some(g) } else { g.make_valid().ok() });
        let Some(rest) = rest else {
            objects.push(obj.clone());
            origin.push(i);
            continue;
        };
        let before = fill.area().unwrap_or(0.0);
        let after = rest.area().unwrap_or(0.0);
        if before - after < 1e-6 {
            objects.push(obj.clone());
            origin.push(i);
            continue;
        }
        let mut pieces: Vec<Geometry> = kernel::polygons(&rest).unwrap_or_default().into_iter().filter(|p| p.area().unwrap_or(0.0) >= min_area).collect();
        pieces.sort_by(|a, b| b.area().unwrap_or(0.0).total_cmp(&a.area().unwrap_or(0.0)));
        let percent = 100.0 * (1.0 - after / before.max(1e-9));
        let note = notes.entry(i).or_default();
        let by = names.join(", ");
        if pieces.is_empty() {
            note.push(format!("Knock-out: entirely covered by {by}, so its fill is not stitched."));
        } else {
            note.push(format!(
                "{}: {percent:.0}% of the fill is covered by {by} and is left out; the fill still reaches {:.1} mm under {}.{}",
                if fills_only { "Knock-out (by fills only)" } else { "Knock-out" },
                design.metadata.knockout_overlap_mm,
                if names.len() == 1 { "its edge" } else { "their edges" },
                if pieces.len() > 1 { format!(" The rest falls into {} pieces, each sewn as its own fill.", pieces.len()) } else { String::new() }
            ));
        }

        // the stroke (if any) keeps the original outline, in its usual place
        let stroke_part = obj.stroke.as_ref().map(|_| SourceObject { fill: None, ..obj.clone() });
        let stroke_first = obj.get_boolean_param("stroke_first", false);
        if stroke_first {
            if let Some(s) = stroke_part.clone() {
                objects.push(s);
                origin.push(i);
            }
        }
        let n = pieces.len();
        for (k, piece) in pieces.iter().enumerate() {
            let Some(path) = polygon_to_path(piece) else { continue };
            let original = obj.knockout_original.clone().unwrap_or_else(|| obj.path.clone());
            let mut part = SourceObject { path, stroke: None, knockout_original: Some(original), ..obj.clone() };
            let last = k + 1 == n && (stroke_part.is_none() || stroke_first);
            if !last {
                // trims and stops belong after the object as a whole
                part.params.remove("trim_after");
                part.params.remove("stop_after");
                part.commands.retain(|c| c.name != "trim" && c.name != "stop");
            }
            objects.push(part);
            origin.push(i);
        }
        if !stroke_first {
            if let Some(s) = stroke_part {
                objects.push(s);
                origin.push(i);
            }
        }
    }
    (objects, origin, notes)
}

/// Units that must stay together (the pieces of one original object), in
/// their current order.
struct Unit {
    original: usize,
    members: Vec<usize>,
    colors: Vec<crate::design::Color>,
    /// Where the stitches are (for distances between objects).
    footprint: Option<Geometry>,
    /// The footprint plus everything a closed line encloses (for stacking:
    /// an outline or basting line drawn below the objects it surrounds stays
    /// before them).
    extent: Option<Geometry>,
    z: f64,
}

type Color = crate::design::Color;

/// Score of a sequence: colour changes, then jumps, then total travel.
#[derive(Copy, Clone, Debug, PartialEq, PartialOrd)]
struct Cost(usize, usize, f64);

struct Planner<'a> {
    units: &'a [Unit],
    preds: Vec<Vec<usize>>,
    /// footprint distance between units (symmetric), `None` when unknown
    dist: Vec<Vec<Option<f64>>>,
    collapse_px: f64,
}

impl Planner<'_> {
    fn cost(&self, seq: &[usize]) -> Cost {
        let mut changes = 0;
        let mut jumps = 0;
        let mut travel = 0.0;
        let mut color: Option<Color> = None;
        let mut prev: Option<usize> = None;
        for &u in seq {
            for c in &self.units[u].colors {
                if color.is_some() && color != Some(*c) {
                    changes += 1;
                }
                color = Some(*c);
            }
            if let (Some(p), Some(d)) = (prev, prev.and_then(|p| self.dist[p][u])) {
                let _ = p;
                travel += d;
                if d > self.collapse_px {
                    jumps += 1;
                }
            }
            if !self.units[u].colors.is_empty() {
                prev = Some(u);
            }
        }
        Cost(changes, jumps, travel)
    }

    fn valid(&self, seq: &[usize]) -> bool {
        let mut pos = vec![usize::MAX; seq.len()];
        for (i, &u) in seq.iter().enumerate() {
            pos[u] = i;
        }
        (0..seq.len()).all(|u| self.preds[u].iter().all(|&p| pos[p] < pos[u]))
    }

    /// Greedy: keep the current colour while possible (nearest first); then
    /// switch to the colour chosen by `pick_color`.
    fn greedy(&self, by_count: bool) -> Vec<usize> {
        let n = self.units.len();
        let mut placed = vec![false; n];
        let mut seq = Vec::with_capacity(n);
        let mut current: Option<Color> = None;
        let mut last: Option<usize> = None;
        while seq.len() < n {
            let free: Vec<usize> = (0..n).filter(|&u| !placed[u] && self.preds[u].iter().all(|&p| placed[p])).collect();
            if free.is_empty() {
                seq.extend((0..n).filter(|&u| !placed[u]));
                break;
            }
            let first = |u: usize| self.units[u].colors.first().copied();
            let mut options: Vec<usize> = free.iter().copied().filter(|&u| first(u).is_none() || first(u) == current).collect();
            if options.is_empty() {
                let color = if by_count {
                    let mut candidates: Vec<Color> = free.iter().filter_map(|&u| first(u)).collect();
                    candidates.dedup();
                    let mut best: Option<(usize, Color)> = None;
                    for color in candidates {
                        let mut done = placed.clone();
                        let mut count = 0;
                        while let Some(u) = (0..n).find(|&u| !done[u] && self.preds[u].iter().all(|&p| done[p]) && self.units[u].colors.iter().all(|c| *c == color)) {
                            done[u] = true;
                            count += 1;
                        }
                        if best.map(|(c, _)| count > c).unwrap_or(true) {
                            best = Some((count, color));
                        }
                    }
                    best.map(|(_, c)| c)
                } else {
                    free.first().and_then(|&u| first(u))
                };
                options = free.iter().copied().filter(|&u| first(u) == color).collect();
                if options.is_empty() {
                    options = free.clone();
                }
            }
            let d = |u: usize| last.and_then(|l| self.dist[l][u]).unwrap_or(0.0);
            let next = options.into_iter().min_by(|&a, &b| d(a).total_cmp(&d(b)).then(a.cmp(&b))).unwrap();
            placed[next] = true;
            seq.push(next);
            if let Some(c) = self.units[next].colors.last() {
                current = Some(*c);
                last = Some(next);
            }
        }
        seq
    }

    /// Move single units to better places while that lowers the cost.
    fn improve(&self, mut seq: Vec<usize>) -> Vec<usize> {
        let n = seq.len();
        let mut best = self.cost(&seq);
        for _round in 0..8 {
            let mut better = false;
            for i in 0..n {
                for j in 0..n {
                    if i == j {
                        continue;
                    }
                    let mut cand = seq.clone();
                    let u = cand.remove(i);
                    cand.insert(j, u);
                    if !self.valid(&cand) {
                        continue;
                    }
                    let c = self.cost(&cand);
                    if c < best {
                        best = c;
                        seq = cand;
                        better = true;
                    }
                }
            }
            if !better {
                break;
            }
        }
        seq
    }
}

/// The order with the fewest estimated colour changes and jumps, and notes on what moved.
fn same_route(a: &SourceObject, b: &SourceObject) -> bool {
    matches!((a.params.get(auto_route::UNIT), b.params.get(auto_route::UNIT)), (Some(x), Some(y)) if x == y)
}

fn auto_order(design: &Design, objects: Vec<SourceObject>, origin: Vec<usize>) -> (Vec<SourceObject>, Vec<usize>, BTreeMap<usize, Vec<String>>) {
    let mut notes: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    let threshold = design.metadata.satin_threshold_px();
    // group consecutive members by origin
    let mut units: Vec<Unit> = Vec::new();
    for (k, &o) in origin.iter().enumerate() {
        match units.last_mut() {
            // a route moves as one
            Some(u) if u.original == o || same_route(&objects[*u.members.last().unwrap()], &objects[k]) => u.members.push(k),
            _ => units.push(Unit { original: o, members: vec![k], colors: Vec::new(), footprint: None, extent: None, z: stacking(&design.objects[o], o) }),
        }
    }
    for u in &mut units {
        let mut parts = Vec::new();
        let mut enclosed = Vec::new();
        for &k in &u.members {
            let obj = &objects[k];
            if ignored(obj) {
                continue;
            }
            for kind in kinds_for_object(obj, threshold) {
                let el = Element { index: k as u32, obj, kind, metadata: &design.metadata };
                u.colors.push(el.color());
                if let Some(g) = element_footprint(&el) {
                    parts.push(g);
                }
                if matches!(kind, ElementKind::Stroke | ElementKind::Satin) && obj.path.iter().any(|sp| sp.closed) {
                    if let Some(g) = fill_polygon(&obj.path) {
                        enclosed.push(g);
                    }
                }
            }
        }
        u.footprint = union_all(parts);
        let extent_parts: Vec<Geometry> = u.footprint.iter().map(|g| Geom::clone(g)).filter_map(Result::ok).chain(enclosed).collect();
        u.extent = union_all(extent_parts);
    }
    let n = units.len();
    let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut dist: Vec<Vec<Option<f64>>> = vec![vec![None; n]; n];
    for a in 0..n {
        for b in (a + 1)..n {
            let (Some(fa), Some(fb)) = (&units[a].footprint, &units[b].footprint) else { continue };
            let d = fa.distance(fb).unwrap_or(f64::INFINITY);
            dist[a][b] = Some(d);
            dist[b][a] = Some(d);
            // overlapping objects keep their stacking order
            let (ea, eb) = (units[a].extent.as_ref().unwrap_or(fa), units[b].extent.as_ref().unwrap_or(fb));
            if ea.intersects(eb).unwrap_or(false) {
                let (lower, upper) = if units[a].z <= units[b].z { (a, b) } else { (b, a) };
                preds[upper].push(lower);
            }
        }
    }
    let planner = Planner { units: &units, preds, dist, collapse_px: design.metadata.collapse_len_mm * PIXELS_PER_MM };
    let layer: Vec<usize> = (0..n).collect();
    let layer_valid = planner.valid(&layer);
    let mut candidates = vec![planner.greedy(true), planner.greedy(false)];
    if layer_valid {
        candidates.push(layer.clone());
    }
    let mut best: Option<(Cost, Vec<usize>)> = None;
    for c in candidates {
        let c = planner.improve(c);
        let cost = planner.cost(&c);
        if best.as_ref().map(|(b, _)| cost < *b).unwrap_or(true) {
            best = Some((cost, c));
        }
    }
    let (best_cost, mut sequence) = best.unwrap_or((planner.cost(&layer), layer.clone()));
    let layer_cost = planner.cost(&layer);
    if layer_valid && !(best_cost < layer_cost) {
        sequence = layer.clone();
    }
    for (pos, &u) in sequence.iter().enumerate() {
        if pos != u {
            notes.entry(units[u].original).or_default().push(format!("Automatic order: sewn {} (layer order would sew it {}).", ordinal(pos + 1), ordinal(u + 1)));
        }
    }
    let mut slots: Vec<Option<SourceObject>> = objects.into_iter().map(Some).collect();
    let mut new_objects = Vec::with_capacity(slots.len());
    let mut new_origin = Vec::with_capacity(slots.len());
    for u in sequence {
        for &k in &units[u].members {
            if let Some(o) = slots[k].take() {
                new_objects.push(o);
                new_origin.push(origin[k]);
            }
        }
    }
    (new_objects, new_origin, notes)
}

fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (1, x) if x != 11 => "st",
        (2, x) if x != 12 => "nd",
        (3, x) if x != 13 => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

pub const APPLIQUE_PARAM: &str = "applique";

pub fn is_applique(obj: &SourceObject) -> bool {
    obj.fill.is_some() && obj.get_boolean_param(APPLIQUE_PARAM, false) && !ignored(obj)
}

/// The objects that sew an appliqué: placement line, tack-down, satin cover.
fn expand_applique(obj: &SourceObject, index: usize, notes: &mut BTreeMap<usize, Vec<String>>) -> Vec<SourceObject> {
    let color = obj.stroke.as_ref().or(obj.fill.as_ref()).map(|p| Paint::Solid(p.color()));
    // `_mm` parameters (and their defaults, given in mm) are read in px
    let cover_px = obj.float_param("applique_cover_width_mm", 3.0).max(0.0);
    let cover_mm = cover_px / PIXELS_PER_MM;
    let tackdown = obj.get_str_param("applique_tackdown", "zigzag").to_string();
    let label = obj.label.clone().filter(|l| !l.is_empty()).unwrap_or_else(|| format!("Object {}", index + 1));
    let part = |what: &str, path: Vec<SubPath>, width_px: f64, params: &[(&str, &str)]| SourceObject {
        id: obj.id.clone(),
        label: Some(format!("{label} ({what})")),
        path,
        fill: None,
        stroke: color.clone(),
        stroke_width: width_px,
        stroke_dashed: false,
        stroke_pressure: None,
        stroke_alignment: Default::default(),
        params: params
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .chain(obj.params.get(BASTING_PARAM).map(|v| (BASTING_PARAM.to_string(), v.clone())))
            .collect(),
        commands: Vec::new(),
        markers: Vec::new(),
        clip: None,
        transform: obj.transform,
        knockout_original: None,
        density_image: None,
        density_mask: None,
        lettering: None,
        two_tone: None,
    };
    let mut out = vec![part("placement", obj.path.clone(), 1.0, &[("running_stitch_length_mm", "2.5"), ("stop_after", "True")])];
    if tackdown == "running" {
        out.push(part("tack-down", obj.path.clone(), 1.0, &[("running_stitch_length_mm", "2.0"), ("repeats", "2"), ("stop_after", "True")]));
    } else {
        out.push(part(
            "tack-down",
            obj.path.clone(),
            1.5 * PIXELS_PER_MM,
            &[("stroke_method", "zigzag_stitch"), ("zigzag_spacing_mm", "2.0"), ("stop_after", "True")],
        ));
    }
    // one cover satin per outline, built as two rails with rungs (see `cover_rails`)
    for sp in obj.path.iter().filter(|sp| sp.nodes.len() > 1) {
        let path = flatten(std::slice::from_ref(sp)).into_iter().next().and_then(|ring| cover_rails(&ring, cover_px)).unwrap_or_else(|| vec![sp.clone()]);
        let mut cover = part("cover", path, cover_px, &[("satin_column", "True")]);
        // keep trims and stops the user asked for after the whole appliqué
        cover.params.extend(obj.params.iter().filter(|(k, _)| matches!(k.as_str(), "trim_after" | "stop_after")).map(|(k, v)| (k.clone(), v.clone())));
        out.push(cover);
    }
    notes.entry(index).or_default().push(format!(
        "Appliqué: placement line, stop (lay the fabric on it), {} tack-down, stop (trim the fabric close to it), then a {cover_mm:.1} mm satin cover. \
         The machine shows each stop as a colour change. The fill itself is not stitched.",
        if tackdown == "running" { "running-stitch" } else { "zig-zag" }
    ));
    out
}

/// A satin border along a closed outline, as two rails and rungs: the outline
/// grown and shrunk by half the width, opened at the point farthest from the
/// middle (usually a smooth, outward bulge), with a rung every 4 mm. Ink/Stitch's
/// own stroke-to-satin conversion fails at sharp inward points (a heart's
/// notch), where the inner edge crosses itself.
fn cover_rails(ring: &[Point], width: f64) -> Option<Vec<SubPath>> {
    let outline = shape::Ring::new(ring.to_vec())?;
    let poly = kernel::polygon(&outline.pts, &[]).ok()?.make_valid().ok()?;
    let edge = |d: f64| -> Option<shape::Ring> {
        let g = poly.buffer(d, 8).ok()?;
        let biggest = kernel::polygons(&g).ok()?.into_iter().max_by(|a, b| a.area().unwrap_or(0.0).total_cmp(&b.area().unwrap_or(0.0)))?;
        shape::Ring::new(kernel::polygon_rings(&biggest).ok()?.0)
    };
    let (outer, inner) = (edge(width / 2.0)?, edge(-width / 2.0)?);
    // same direction as the outline
    let signed = |pts: &[Point]| pts.windows(2).map(|w| w[0].x * w[1].y - w[1].x * w[0].y).sum::<f64>();
    let orient = |r: shape::Ring| -> Option<shape::Ring> {
        if signed(&r.pts).signum() == signed(&outline.pts).signum() {
            Some(r)
        } else {
            shape::Ring::new(r.pts.iter().rev().copied().collect())
        }
    };
    let (outer, inner) = (orient(outer)?, orient(inner)?);
    let n = outline.pts.len() as f64;
    let centre = outline.pts.iter().fold(Point::new(0.0, 0.0), |a, p| a + *p) * (1.0 / n);
    let seam = outline.pts.iter().copied().max_by(|a, b| a.distance(centre).total_cmp(&b.distance(centre)))?;
    let open = |r: &shape::Ring| {
        let t = r.project(seam);
        r.forward(t, t - 1e-7)
    };
    let (rail1, rail2) = (open(&outer), open(&inner));
    let mut out = vec![rail1.clone(), rail2.clone()];
    let count = (outline.length / (4.0 * PIXELS_PER_MM)).round().max(6.0) as usize;
    let t0 = outline.project(seam);
    for k in 1..count {
        let p = outline.point_at(t0 + k as f64 / count as f64);
        let near = |rail: &[Point]| {
            let d = crate::geom::project(rail, p);
            crate::utils::geometry::line_interpolate(rail, d)
        };
        let (a, b) = (near(&rail1), near(&rail2));
        let len = a.distance(b);
        if len < 1e-6 {
            continue;
        }
        let ext = (b - a) * (0.3 * PIXELS_PER_MM / len);
        out.push(vec![a - ext, b + ext]);
    }
    Some(out.into_iter().map(|line| SubPath { nodes: line.into_iter().map(|p| [p, p, p]).collect(), closed: false, closed_absolute: false }).collect())
}

/// The appliqué fabric shapes as an SVG at actual size (millimetres), to print
/// or send to a cutting machine; `None` when the design has no appliqué.
pub fn applique_cut_svg(design: &Design) -> Option<String> {
    let k = 1.0 / PIXELS_PER_MM;
    let rings: Vec<(String, Vec<Vec<Point>>)> = design
        .objects
        .iter()
        .filter(|o| is_applique(o))
        .map(|o| (o.label.clone().unwrap_or_default(), flatten(&o.path).into_iter().filter(|r| r.len() > 2).collect()))
        .collect();
    let (min, max) = crate::geom::bounding_box(rings.iter().flat_map(|(_, rs)| rs.iter().flatten().copied()))?;
    let margin = 5.0;
    let (w, h) = ((max.x - min.x) * k + 2.0 * margin, (max.y - min.y) * k + 2.0 * margin);
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.3}mm\" height=\"{h:.3}mm\" viewBox=\"0 0 {w:.3} {h:.3}\">\n\
         <!-- appliqué fabric shapes at actual size, as placed in the design; cut on the line -->\n"
    );
    for (label, rs) in &rings {
        let mut d = String::new();
        for r in rs {
            for (i, p) in r.iter().enumerate() {
                d.push_str(&format!("{}{:.3},{:.3} ", if i == 0 { "M" } else { "L" }, (p.x - min.x) * k + margin, (p.y - min.y) * k + margin));
            }
            d.push_str("Z ");
        }
        let title = label.replace('&', "&amp;").replace('<', "&lt;");
        svg.push_str(&format!("<path d=\"{}\" fill=\"none\" stroke=\"black\" stroke-width=\"0.2\"><title>{title}</title></path>\n", d.trim()));
    }
    svg.push_str("</svg>\n");
    Some(svg)
}

/// The thread an element starts with: its own colour, except that a
/// pooled-edge fill starts with its rim colour (with its underlay).
fn first_thread(el: &Element) -> crate::design::Color {
    use crate::elements::fill::{darker, FillParams, POOLED_EDGE_FILL};
    let color = el.color();
    if el.kind == crate::elements::ElementKind::Fill {
        let p = FillParams::read(el);
        if p.fill_method == POOLED_EDGE_FILL {
            return p.pooled_edge_color.unwrap_or_else(|| darker(color));
        }
    }
    color
}

/// The basting line around everything in `objects`, in the thread the
/// design starts with.
/// The narrowest inset an island's basting may use (mm): closer to the edge
/// than this, the stitching may not cover it.
pub const ISLAND_BASTING_MIN_INSET_MM: f64 = 0.3;

/// A part counts as thin (letters, lines) when shrinking it by 1 mm leaves
/// less than this share of its area: too thin to hide a basting line.
const THIN_PART_AREA_KEPT: f64 = 0.4;
/// Thin parts closer than this (mm: letters that touch or nearly touch) share
/// one line; elsewhere the thread is trimmed between them.
const THIN_JOIN_MM: f64 = 1.0;
/// Thin parts smaller than this (mm, both ways) get no basting.
const THIN_LEAST_MM: f64 = 3.0;
/// Stitch length along the middle of thin parts, short enough to follow
/// their curves without leaving them.
pub const THIN_BASTING_STITCH_MM: f64 = 1.5;

/// One line of basting: around the design (pulled out afterwards), just
/// inside a part, or along the middle of thin parts (both covered, so they stay in).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BasteLine {
    Removable,
    Inside,
    Middle,
}

/// Ours: one closed line just inside each separate part of the design's
/// footprint, `margin` (negative: inside; otherwise 1 mm inside) from its
/// edge, or closer where a part is narrow, down to 0.3 mm; such a line stays
/// in, covered. Thin parts (letters, lines; see [`THIN_PART_AREA_KEPT`])
/// have no room for a line inside their edge: they get one along their
/// middle (`skeleton`), shared by parts that touch or nearly touch (a
/// joined-up word), also covered. Ordered nearest-first from the first.
fn island_rings(all: &Geometry, margin: f64) -> Vec<(Vec<Point>, BasteLine)> {
    let wanted = if margin < 0.0 { -margin } else { PIXELS_PER_MM };
    let least = ISLAND_BASTING_MIN_INSET_MM * PIXELS_PER_MM;
    let mut rings: Vec<(Vec<Point>, BasteLine)> = Vec::new();
    let mut thin: Vec<Geometry> = Vec::new();
    for island in kernel::polygons(all).unwrap_or_default() {
        let area = island.area().unwrap_or(0.0);
        let kept = island.buffer(-PIXELS_PER_MM, 8).ok().and_then(|g| g.area().ok()).unwrap_or(0.0);
        if area <= 0.0 || kept < THIN_PART_AREA_KEPT * area {
            // too small to need holding (an i's dot): no line, and no trim for it
            let (x0, y0, x1, y1) = kernel::bounds(&island).unwrap_or_default();
            if (x1 - x0).max(y1 - y0) >= THIN_LEAST_MM * PIXELS_PER_MM {
                thin.push(island);
            }
            continue;
        }
        let mut inset = wanted.max(least);
        let shrunk = loop {
            let g = island.buffer(-inset, 8).ok().filter(|g| !g.is_empty().unwrap_or(true));
            if g.is_some() || inset <= least {
                break g;
            }
            inset = (inset / 2.0).max(least);
        };
        let Some(shrunk) = shrunk.and_then(|g| g.topology_preserve_simplify(0.1 * PIXELS_PER_MM).ok()) else { continue };
        for poly in kernel::polygons(&shrunk).unwrap_or_default() {
            if let Ok((outer, _)) = kernel::polygon_rings(&poly) {
                // too small to hold a stitch or two
                if crate::geom::polyline_length(&outer) >= 2.0 * PIXELS_PER_MM {
                    rings.push((outer, BasteLine::Inside));
                }
            }
        }
    }
    // thin parts: along the middle, from the leftmost to the nearest next;
    // parts that (nearly) touch are one line
    let mut left: Vec<Geometry> = thin;
    let mut line: Vec<Point> = Vec::new();
    let mut current: Option<Geometry> = None;
    while !left.is_empty() {
        let next = match &current {
            None => (0..left.len()).min_by(|&a, &b| {
                let x = |g: &Geometry| kernel::bounds(g).map(|b| b.0).unwrap_or(f64::INFINITY);
                x(&left[a]).total_cmp(&x(&left[b]))
            }),
            Some(c) => (0..left.len()).min_by(|&a, &b| c.distance(&left[a]).unwrap_or(f64::INFINITY).total_cmp(&c.distance(&left[b]).unwrap_or(f64::INFINITY))),
        }
        .unwrap_or(0);
        let part = left.remove(next);
        let joined = current.as_ref().is_some_and(|c| c.distance(&part).unwrap_or(f64::INFINITY) <= THIN_JOIN_MM * PIXELS_PER_MM);
        if !joined && line.len() >= 2 {
            rings.push((std::mem::take(&mut line), BasteLine::Middle));
        }
        if !joined {
            line.clear();
        }
        // end near the part sewn after it, if that one joins on
        let after = (0..left.len())
            .min_by(|&a, &b| part.distance(&left[a]).unwrap_or(f64::INFINITY).total_cmp(&part.distance(&left[b]).unwrap_or(f64::INFINITY)))
            .filter(|&k| part.distance(&left[k]).unwrap_or(f64::INFINITY) <= THIN_JOIN_MM * PIXELS_PER_MM);
        if let Some(walk) = skeleton::centre_walk(&part, line.last().copied(), after.map(|k| &left[k])) {
            line.extend(walk);
        }
        current = Some(part);
    }
    if line.len() >= 2 {
        rings.push((line, BasteLine::Middle));
    }
    // nearest next, so the jumps between them stay short
    let mut ordered: Vec<(Vec<Point>, BasteLine)> = Vec::with_capacity(rings.len());
    while !rings.is_empty() {
        let at = ordered.last().map(|r| r.0[0]).unwrap_or(Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
        let next = if at.x.is_finite() {
            (0..rings.len()).min_by(|&a, &b| rings[a].0.iter().map(|p| p.distance(at)).fold(f64::INFINITY, f64::min).total_cmp(&rings[b].0.iter().map(|p| p.distance(at)).fold(f64::INFINITY, f64::min))).unwrap_or(0)
        } else {
            // start with the leftmost
            (0..rings.len()).min_by(|&a, &b| rings[a].0.iter().map(|p| p.x).fold(f64::INFINITY, f64::min).total_cmp(&rings[b].0.iter().map(|p| p.x).fold(f64::INFINITY, f64::min))).unwrap_or(0)
        };
        let (mut ring, kind) = rings.remove(next);
        let closed = ring.first() == ring.last();
        // an open line starts at its end nearer the last one
        if at.x.is_finite() && !closed && ring.last().unwrap().distance(at) < ring[0].distance(at) {
            ring.reverse();
        }
        // start each ring at its point nearest the last one
        if at.x.is_finite() && closed && ring.len() > 2 {
            if closed {
                ring.pop();
            }
            let k = (0..ring.len()).min_by(|&a, &b| ring[a].distance(at).total_cmp(&ring[b].distance(at))).unwrap_or(0);
            ring.rotate_left(k);
            if closed {
                ring.push(ring[0]);
            }
        }
        ordered.push((ring, kind));
    }
    ordered
}

/// `basting` = False on an object (ours): leave it out of the basting, which
/// is then worked out from the other objects only (text held by its own
/// underlay when its turn comes, say).
pub const BASTING_PARAM: &str = "basting";

/// Set by the Affinity bridge on an object inside a warp group: the group's name. Affinity's scripting
/// API reads only the object's own outline, not the warp, so the object is sewn as drawn before warping.
pub const WARPED_BY: &str = "_warped_by";

/// What to tell the user about an object a warp group draws differently from how it is sewn.
pub fn warp_warning(obj: &SourceObject) -> Option<String> {
    let group = obj.params.get(WARPED_BY).filter(|g| !g.is_empty())?;
    Some(format!(
        "\u{201c}{group}\u{201d} warps this in Affinity, but Affinity's scripting cannot read warps, so it is sewn unwarped. To sew the warped shape: duplicate the group, convert the copy to curves (Layer \u{25b8} Convert to Curves), hide the original, and check the copy's stitch settings."
    ))
}

pub fn basted(obj: &SourceObject) -> bool {
    obj.get_boolean_param(BASTING_PARAM, true)
}

/// `shape` with its notches narrower than `width` closed over (a
/// morphological closing: grown by half the width, then shrunk back). Inside
/// corners elsewhere are rounded off to that radius; the rest is unchanged.
/// `None` when there is nothing to close.
pub fn bridge_notches(shape: &Geometry, width: f64) -> Option<Geometry> {
    if !(width > 0.0) {
        return None;
    }
    let r = width / 2.0;
    shape.buffer(r, 16).ok()?.buffer(-r, 16).ok()
}

/// The basting object, and what each of its lines is.
fn basting_object(design: &Design, objects: &[SourceObject]) -> Option<(SourceObject, Vec<BasteLine>)> {
    let threshold = design.metadata.satin_threshold_px();
    let mut parts = Vec::new();
    for (k, obj) in objects.iter().enumerate() {
        if ignored(obj) || !basted(obj) {
            continue;
        }
        for kind in kinds_for_object(obj, threshold) {
            let el = Element { index: k as u32, obj, kind, metadata: &design.metadata };
            if let Some(g) = element_footprint(&el) {
                parts.push(g);
            }
        }
    }
    let all = union_all(parts)?;
    // a negative distance (outline only) puts the line inside the design's edge, e.g. under a border satin
    let margin = design.metadata.basting_margin_mm * PIXELS_PER_MM;
    let mut kinds = Vec::new();
    let rings: Vec<Vec<Point>> = match design.metadata.basting {
        Basting::None => return None,
        Basting::Islands => {
            let rings = island_rings(&all, margin);
            if rings.is_empty() {
                return None;
            }
            kinds = rings.iter().map(|r| r.1).collect();
            rings.into_iter().map(|r| r.0).collect()
        }
        Basting::Box => {
            let margin = margin.max(0.0);
            let (x0, y0, x1, y1) = kernel::bounds(&all).ok()?;
            let (x0, y0, x1, y1) = (x0 - margin, y0 - margin, x1 + margin, y1 + margin);
            vec![vec![Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1), Point::new(x0, y0)]]
        }
        Basting::Outline => {
            // notches narrower than the bridge closed over: grown by half of it, then shrunk back
            let all = bridge_notches(&all, design.metadata.basting_bridge_mm * PIXELS_PER_MM).unwrap_or(all);
            let grown = all.buffer(margin, 8).ok()?;
            let one = if kernel::polygons(&grown).ok()?.len() > 1 { grown.convex_hull().ok()? } else { grown };
            let simple = one.topology_preserve_simplify(0.25 * PIXELS_PER_MM).ok()?;
            let poly = kernel::polygons(&simple).ok()?.into_iter().max_by(|a, b| a.area().unwrap_or(0.0).total_cmp(&b.area().unwrap_or(0.0)))?;
            vec![kernel::polygon_rings(&poly).ok()?.0]
        }
    };
    // in the thread sewn first, so the basting adds no colour change
    let threshold_color = objects.iter().filter(|o| !ignored(o)).find_map(|o| {
        kinds_for_object(o, threshold).first().map(|k| first_thread(&Element { index: 0, obj: o, kind: *k, metadata: &design.metadata }))
    })?;
    let mut params = BTreeMap::new();
    params.insert("running_stitch_length_mm".to_string(), format!("{}", design.metadata.basting_stitch_mm.max(0.5)));
    params.insert("ties".to_string(), "3".to_string()); // no lock stitches: easy to pull out
    kinds.resize(rings.len(), BasteLine::Removable);
    let b = SourceObject {
        id: "basting".into(),
        label: Some("Basting".into()),
        path: rings
            .into_iter()
            .zip(&kinds)
            .map(|(ring, kind)| {
                let closed = *kind != BasteLine::Middle;
                SubPath { nodes: ring.into_iter().map(|p| [p, p, p]).collect(), closed, closed_absolute: closed }
            })
            .collect(),
        fill: None,
        stroke: Some(Paint::Solid(threshold_color)),
        stroke_width: 1.0,
        params,
        ..Default::default()
    };
    Some((b, kinds))
}

/// Apply knock-out and automatic order as the design's metadata asks.
/// The parameter that makes an object carry lettering (ours): text in an
/// Ink/Stitch font laid out along it by the host (`SourceObject::lettering`),
/// sewn in its place.
pub const LETTERING_PARAM: &str = "lettering";

/// Every parameter of an object that carries lettering (read by the host's layout).
pub const LETTERING_KEYS: [&str; 12] = [
    LETTERING_PARAM,
    "lettering_text",
    "lettering_font",
    "lettering_scale",
    "lettering_align",
    "lettering_back_and_forth",
    "lettering_trim",
    "lettering_colors",
    "lettering_letter_spacing_mm",
    "lettering_word_spacing_mm",
    "lettering_line_height_mm",
    "lettering_underlay_first",
];

fn lettering_of(obj: &SourceObject) -> Option<&crate::design::Lettering> {
    obj.lettering.as_deref().filter(|_| obj.get_boolean_param(LETTERING_PARAM, false) && !ignored(obj))
}

/// Lettering objects replaced by their glyphs' objects, which belong to them.
fn expand_lettering(design: &Design) -> Option<(Design, Vec<usize>)> {
    if !design.objects.iter().any(|o| lettering_of(o).is_some()) {
        return None;
    }
    let mut objects = Vec::with_capacity(design.objects.len());
    let mut origin = Vec::with_capacity(design.objects.len());
    for (i, obj) in design.objects.iter().enumerate() {
        let Some(lettering) = lettering_of(obj) else {
            objects.push(obj.clone());
            origin.push(i);
            continue;
        };
        for glyph in &lettering.objects {
            let mut g = glyph.clone();
            // they stack, cut holes and are reported as the object they belong to
            g.id = obj.id.clone();
            for key in ["_layer_index", "knockout_cover", BASTING_PARAM] {
                if let Some(v) = obj.params.get(key) {
                    g.params.insert(key.to_string(), v.clone());
                }
            }
            objects.push(g);
            origin.push(i);
        }
        // trims and stops asked for on the object come after all of its letters
        if let Some(last) = objects.last_mut().filter(|_| !lettering.objects.is_empty()) {
            for key in ["trim_after", "stop_after"] {
                if obj.get_boolean_param(key, false) {
                    last.params.insert(key.to_string(), "True".into());
                }
            }
        }
    }
    Some((Design { objects, ..design.clone() }, origin))
}

/// What a later step reports, mapped back to the objects of the design a
/// step (`origin`, with its own `notes`) was given.
fn remap(mut p: Prepared, origin: &[usize], mut notes: BTreeMap<usize, Vec<String>>) -> Prepared {
    p.origin = p.origin.iter().map(|&o| if o == usize::MAX { o } else { origin[o] }).collect();
    for (o, n) in std::mem::take(&mut p.notes) {
        notes.entry(origin[o]).or_default().extend(n);
    }
    p.notes = notes;
    p
}

pub fn prepare(design: &Design) -> Prepared {
    match expand_lettering(design) {
        None => prepare_routed(design),
        Some((lettered, origin)) => remap(prepare_routed(&lettered), &origin, BTreeMap::new()),
    }
}

fn prepare_routed(design: &Design) -> Prepared {
    match auto_route::auto_route(design) {
        None => prepare_attached(design),
        Some((routed, origin, notes)) => remap(prepare_attached(&routed), &origin, notes),
    }
}

fn prepare_attached(design: &Design) -> Prepared {
    let attached;
    let design = match attach_density_images(design) {
        Some(d) => {
            attached = d;
            &attached
        }
        None => design,
    };
    // satin lines that join the fill below (objects keep their places)
    let (joined, mut join_notes) = match join_fill::join_fills(design) {
        Some((d, n)) => (Some(d), n),
        None => (None, BTreeMap::new()),
    };
    let design = joined.as_ref().unwrap_or(design);
    let Some((split, split_origin, split_notes)) = split_edges(design) else {
        let mut p = prepare_inner(design);
        for (o, n) in std::mem::take(&mut p.notes) {
            join_notes.entry(o).or_default().extend(n);
        }
        p.notes = join_notes;
        return p;
    };
    // the later steps see the split design; map what they report back to the original objects
    let mut p = prepare_inner(&split);
    p.origin = p
        .origin
        .iter()
        .map(|&o| if o == usize::MAX { o } else { split_origin[o] })
        .collect();
    let mut notes = join_notes;
    for (o, n) in split_notes {
        notes.entry(o).or_default().extend(n);
    }
    for (o, n) in std::mem::take(&mut p.notes) {
        notes.entry(split_origin[o]).or_default().extend(n);
    }
    p.notes = notes;
    p
}

/// `fill_satin_edge` on a fill (ours): a satin just inside the outline, in
/// the stroke's colour and width, whose inner ends are feathered into a fill
/// that stops short of the satin's full width, so the two do not stack.
pub const SATIN_EDGE: &str = "fill_satin_edge";

/// The satin edge lies where a stroke of its width would be drawn (centred on the outline, or
/// outside or inside it if the object has a stroke aligned so) instead of just inside the outline.
pub const SATIN_EDGE_ON_STROKE: &str = "fill_satin_edge_on_stroke";

/// Underlay for the satin edge (ours): Ink/Stitch's centre-walk, contour and
/// zig-zag underlay of the edge satin, kept to the part of its width every
/// stitch covers (the inner ends vary, so only the outer part is sure).
pub const SATIN_EDGE_UNDERLAY: [&str; 3] =
    ["fill_satin_edge_center_walk_underlay", "fill_satin_edge_contour_underlay", "fill_satin_edge_zigzag_underlay"];

/// Whether an object's fill has a satin edge (which takes over its stroke).
pub fn has_satin_edge(obj: &SourceObject) -> bool {
    obj.fill.is_some() && obj.get_boolean_param(SATIN_EDGE, false) && !is_applique(obj)
}

/// The settings of a fill's satin edge, as the edge will be sewn.
#[derive(Debug, Clone)]
pub struct SatinEdge {
    /// Width in document pixels.
    pub width: f64,
    /// How far the inner ends vary, as a fraction of the width.
    pub feather: f64,
    /// How far the fill reaches under the shortest inner ends, in pixels.
    pub overlap: f64,
    pub color: crate::design::Color,
    /// Sewn in the two threads of an image-led pooled-edge fill.
    pub two_tone: bool,
    /// Inner ends alternate long and short instead of varying at random.
    pub long_and_short: bool,
    /// How far the satin reaches outside the outline, in pixels: 0 just inside it.
    pub outside: f64,
}

impl SatinEdge {
    pub fn of(obj: &SourceObject, satin_threshold_px: f64) -> SatinEdge {
        use crate::elements::fill::{darker, POOLED_EDGE_COLOR, POOLED_EDGE_FILL};
        // `_mm` parameters come in pixels already
        let width = match obj
            .get_float_param("fill_satin_edge_width_mm", None)
            .filter(|w| *w > 0.0)
        {
            Some(w) => w,
            None if obj.stroke.is_some() && obj.stroke_width > 0.0 => obj.stroke_width,
            None => 1.5 * PIXELS_PER_MM,
        };
        let fill_color = obj.fill.as_ref().map(|f| f.color()).unwrap_or_default();
        let pooled = obj.get_str_param("fill_method", "") == POOLED_EDGE_FILL;
        let color = match &obj.stroke {
            Some(s) => s.color(),
            None if pooled => obj
                .params
                .get(POOLED_EDGE_COLOR)
                .and_then(|v| crate::design::Color::from_hex(v))
                .unwrap_or_else(|| darker(fill_color)),
            None => fill_color,
        };
        let width = width.max(satin_threshold_px).max(0.5 * PIXELS_PER_MM);
        let outside = if obj.get_boolean_param(SATIN_EDGE_ON_STROKE, false) {
            match obj.stroke_alignment {
                crate::design::StrokeAlignment::Outside if obj.stroke.is_some() => width,
                crate::design::StrokeAlignment::Inside if obj.stroke.is_some() => 0.0,
                _ => width / 2.0,
            }
        } else {
            0.0
        };
        SatinEdge {
            width,
            outside,
            feather: (obj.float_param("fill_satin_edge_feather_percent", 50.0) / 100.0)
                .clamp(0.0, 0.9),
            overlap: obj.float_param("fill_satin_edge_overlap_mm", 0.2).max(0.0),
            color,
            two_tone: wants_density_image(obj)
                && obj.get_boolean_param("fill_satin_edge_two_tone", true),
            long_and_short: obj.get_boolean_param("fill_satin_edge_long_and_short", false),
        }
    }

    /// How far inside the outline the fill stops (negative: how far it reaches past it, under a
    /// satin that lies outside).
    pub fn fill_inset(&self) -> f64 {
        (self.width * (1.0 - self.feather) - self.overlap).max(0.0) - self.outside
    }
}

fn signed_area(r: &[Point]) -> f64 {
    let mut a = 0.0;
    for i in 0..r.len() {
        let (p, q) = (r[i], r[(i + 1) % r.len()]);
        a += p.x * q.y - q.x * p.y;
    }
    a / 2.0
}

/// The rings of an area as closed subpaths: each outline turning the way
/// `clockwise` says (on screen, y down), each hole the other way.
fn area_paths(g: &Geometry, clockwise: bool) -> Vec<SubPath> {
    let mut out = Vec::new();
    for poly in kernel::polygons(g).unwrap_or_default() {
        let Ok((ext, holes)) = kernel::polygon_rings(&poly) else {
            continue;
        };
        let rings =
            std::iter::once((ext, clockwise)).chain(holes.into_iter().map(|h| (h, !clockwise)));
        for (mut ring, cw) in rings {
            if ring.len() < 4 {
                continue;
            }
            if (signed_area(&ring) > 0.0) != cw {
                ring.reverse();
            }
            out.push(SubPath {
                nodes: ring.into_iter().map(|p| [p, p, p]).collect(),
                closed: true,
                closed_absolute: true,
            });
        }
    }
    out
}

/// Gives `trim_after` / `stop_after` (and trim and stop commands) to the last
/// of the parts an object is split into, so they happen after all of it.
fn finish_parts(mut parts: Vec<SourceObject>) -> Vec<SourceObject> {
    let after = ["trim_after", "stop_after"];
    let carried: Vec<(String, String)> = parts
        .iter()
        .flat_map(|o| {
            after
                .iter()
                .filter_map(|k| o.params.get(*k).map(|v| (k.to_string(), v.clone())))
        })
        .collect();
    let commands: Vec<crate::design::Command> = parts
        .first()
        .map(|o| {
            o.commands
                .iter()
                .filter(|c| c.name == "trim" || c.name == "stop")
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let n = parts.len();
    for (i, o) in parts.iter_mut().enumerate() {
        o.commands.retain(|c| c.name != "trim" && c.name != "stop");
        for k in after {
            o.params.remove(k);
        }
        if i + 1 == n {
            o.params.extend(carried.iter().cloned());
            o.commands.extend(commands.iter().cloned());
        }
    }
    parts
}

/// Splits objects whose stroke is not simply centred on their outline: a
/// fill's satin edge becomes a fill that stops short plus a satin inside the
/// outline; a stroke aligned inside or outside a closed outline is moved to
/// lie where Affinity draws it. `None` when no object needs it.
fn split_edges(design: &Design) -> Option<(Design, Vec<usize>, BTreeMap<usize, Vec<String>>)> {
    use crate::design::StrokeAlignment;
    // (a satin drawn as two or more subpaths is a pair of rails: alignment means nothing there)
    let aligned = |o: &SourceObject| {
        o.stroke.is_some()
            && o.stroke_alignment != StrokeAlignment::Center
            && !o.path.is_empty()
            && o.path.iter().all(|s| s.closed)
            && !is_applique(o)
            && !(o.get_boolean_param("satin_column", false) && o.path.len() > 1)
    };
    let threshold = design.metadata.satin_threshold_px();
    if !design
        .objects
        .iter()
        .any(|o| !ignored(o) && (has_satin_edge(o) || aligned(o) || dashes::wants_dashes(o, threshold)))
    {
        return None;
    }
    let px = PIXELS_PER_MM;
    let mut objects = Vec::with_capacity(design.objects.len() + 2);
    let mut origin = Vec::with_capacity(design.objects.len() + 2);
    let mut notes: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (i, obj) in design.objects.iter().enumerate() {
        if dashes::wants_dashes(obj, threshold) {
            let before = design.objects[..i].iter().rev().find(|o| !ignored(o) && !o.path.is_empty());
            let (parts, note) = dashes::dash_parts(obj, before);
            if !note.is_empty() {
                notes.entry(i).or_default().push(note);
            }
            for part in finish_parts(parts) {
                objects.push(part);
                origin.push(i);
            }
            continue;
        }
        let shape = if ignored(obj) {
            None
        } else {
            fill_polygon(&obj.path)
        };
        let clockwise = obj
            .path
            .iter()
            .map(|s| {
                flatten(std::slice::from_ref(s))
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
            })
            .max_by(|a, b| signed_area(a).abs().total_cmp(&signed_area(b).abs()))
            .map(|r| signed_area(&r) > 0.0)
            .unwrap_or(true);
        let parts: Vec<SourceObject> = match shape {
            Some(shape) if has_satin_edge(obj) => {
                let edge = SatinEdge::of(obj, threshold);
                let original = obj
                    .knockout_original
                    .clone()
                    .unwrap_or_else(|| obj.path.clone());
                let centre = shape
                    .buffer(edge.outside - edge.width / 2.0, 8)
                    .ok()
                    .and_then(|g| g.topology_preserve_simplify(0.02 * px).ok())
                    .filter(|g| !g.is_empty().unwrap_or(true));
                let inset = edge.fill_inset();
                let fill_shape = if inset != 0.0 {
                    shape.buffer(-inset, 8).ok()
                } else {
                    Some(Clone::clone(&shape))
                }
                .filter(|g| !g.is_empty().unwrap_or(true));
                let mut parts = Vec::new();
                if let Some(fill_shape) = fill_shape {
                    let mut f = SourceObject {
                        stroke: None,
                        knockout_original: Some(original),
                        ..obj.clone()
                    };
                    if inset != 0.0 {
                        f.path = area_paths(&fill_shape, clockwise);
                    }
                    parts.push(f);
                }
                match centre {
                    Some(centre) => {
                        // one satin per ring: a satin with several subpaths would take them as rails
                        let mut satins = Vec::new();
                        for ring in area_paths(&centre, true) {
                        let mut params = BTreeMap::new();
                        params.insert("satin_column".to_string(), "True".to_string());
                        params.insert("random_width_decrease_percent".to_string(), format!("0 {}", (edge.feather * 100.0).round()));
                        params.insert("knockout_cover".to_string(), "False".to_string());
                        for k in ["random_seed", "_layer_index", "trim_after", "stop_after", BASTING_PARAM] {
                            if let Some(v) = obj.params.get(k) {
                                params.insert(k.to_string(), v.clone());
                            }
                        }
                        {
                            use crate::elements::satin::{SATIN_TWO_TONE_CUT, SATIN_TWO_TONE_LEAST, SATIN_TWO_TONE_SNAP, SATIN_TWO_TONE_STRETCH};
                            for (from, to) in [
                                ("fill_satin_edge_two_tone_cut_mm", SATIN_TWO_TONE_CUT),
                                ("fill_satin_edge_two_tone_least_percent", SATIN_TWO_TONE_LEAST),
                                ("fill_satin_edge_two_tone_snap_percent", SATIN_TWO_TONE_SNAP),
                                ("fill_satin_edge_two_tone_stretch_mm", SATIN_TWO_TONE_STRETCH),
                            ] {
                                if let Some(v) = obj.params.get(from) {
                                    params.insert(to.to_string(), v.clone());
                                }
                            }
                        }
                        // on the stroke: corners turned the way the stroke turns them
                        if obj.get_boolean_param(SATIN_EDGE_ON_STROKE, false) {
                            for k in ["svg:stroke-linejoin", "svg:stroke-miterlimit"] {
                                if let Some(v) = obj.params.get(k) {
                                    params.insert(k.to_string(), v.clone());
                                }
                            }
                        }
                        if edge.long_and_short {
                            params.insert(crate::elements::satin::SATIN_LONG_AND_SHORT.to_string(), "True".to_string());
                        }
                        if let Some(v) = obj.params.get("fill_satin_edge_spacing_mm") {
                            params.insert("zigzag_spacing_mm".to_string(), v.clone());
                        }
                        // the first rail is the outer one: "outer inner", as Ink/Stitch splits it
                        if let Some(v) = obj.params.get("fill_satin_edge_pull_compensation_mm").filter(|v| !v.trim().is_empty()) {
                            params.insert("pull_compensation_mm".to_string(), v.clone());
                        }
                        // underlay only where every stitch covers it: the first rail is the
                        // outer one, the second's ends vary by `feather` of the width
                        let sure = edge.width * (1.0 - edge.feather);
                        let unsure_mm = (edge.width - sure) / px;
                        let [walk, contour, zigzag] = SATIN_EDGE_UNDERLAY.map(|k| obj.get_boolean_param(k, false));
                        if walk {
                            params.insert("center_walk_underlay".into(), "True".into());
                            params.insert("center_walk_underlay_position".into(), format!("{:.1}", 50.0 * sure / edge.width));
                        }
                        if contour {
                            params.insert("contour_underlay".into(), "True".into());
                            params.insert("contour_underlay_inset_mm".into(), format!("0.4 {:.3}", unsure_mm + 0.4));
                        }
                        if zigzag {
                            params.insert("zigzag_underlay".into(), "True".into());
                            params.insert("zigzag_underlay_inset_mm".into(), format!("0.2 {:.3}", unsure_mm + 0.2));
                        }
                        let mut satin = SourceObject {
                            id: obj.id.clone(),
                            label: obj.label.clone(),
                            path: vec![ring],
                            fill: None,
                            stroke: Some(Paint::Solid(edge.color)),
                            stroke_width: edge.width,
                            params,
                            commands: obj.commands.iter().filter(|c| c.name == "trim" || c.name == "stop").cloned().collect(),
                            ..Default::default()
                        };
                        if edge.two_tone {
                            if let Some(f) = parts.first() {
                                satin.params.insert(crate::elements::satin::SATIN_TWO_TONE.to_string(), "True".to_string());
                                satin.two_tone = two_tone_for(&satin, std::slice::from_ref(f)).map(std::sync::Arc::new);
                            }
                        }
                        satins.push(satin);
                        }
                        if obj.get_boolean_param("stroke_first", false) {
                            parts.splice(0..0, satins);
                        } else {
                            parts.extend(satins);
                        }
                    }
                    None => notes.entry(i).or_default().push(format!(
                        "Satin edge: the shape is nowhere wider than the edge ({:.1} mm), so it has none.",
                        edge.width / px
                    )),
                }
                finish_parts(parts)
            }
            Some(shape) if aligned(obj) => {
                let inside = obj.stroke_alignment == StrokeAlignment::Inside;
                let half = obj.stroke_width / 2.0;
                let line = shape
                    .buffer(if inside { -half } else { half }, 8)
                    .ok()
                    .filter(|g| !g.is_empty().unwrap_or(true));
                let mut parts = Vec::new();
                if obj.fill.is_some() {
                    parts.push(SourceObject {
                        stroke: None,
                        ..obj.clone()
                    });
                }
                match line {
                    Some(line) => {
                        let rings = area_paths(&line, clockwise);
                        // a satin takes several subpaths as rails, so each ring is a satin of its own
                        let groups: Vec<Vec<SubPath>> =
                            if obj.get_boolean_param("satin_column", false) {
                                rings.into_iter().map(|r| vec![r]).collect()
                            } else {
                                vec![rings]
                            };
                        let strokes: Vec<SourceObject> = groups
                            .into_iter()
                            .map(|path| SourceObject {
                                path,
                                fill: None,
                                stroke_alignment: StrokeAlignment::Center,
                                knockout_original: None,
                                ..obj.clone()
                            })
                            .collect();
                        if obj.get_boolean_param("stroke_first", false) {
                            parts.splice(0..0, strokes);
                        } else {
                            parts.extend(strokes);
                        }
                        notes.entry(i).or_default().push(format!(
                            "The stroke is aligned {} the outline, so it is sewn there (its middle {:.2} mm {}), as Affinity draws it.",
                            if inside { "inside" } else { "outside" },
                            half / px,
                            if inside { "in" } else { "out" }
                        ));
                    }
                    None => notes.entry(i).or_default().push(
                        "The stroke is aligned inside a shape narrower than it, so it is not sewn."
                            .into(),
                    ),
                }
                finish_parts(parts)
            }
            _ => vec![obj.clone()],
        };
        for part in parts {
            objects.push(part);
            origin.push(i);
        }
    }
    Some((
        Design {
            objects,
            ..design.clone()
        },
        origin,
        notes,
    ))
}

fn prepare_inner(design: &Design) -> Prepared {
    let m = &design.metadata;
    let has_applique = design.objects.iter().any(is_applique);
    if !m.knockout && !m.auto_order && !has_applique && m.basting == Basting::None {
        return Prepared::identity(design);
    }
    let footprints: Vec<Footprint> = if m.knockout {
        design.objects.iter().enumerate().map(|(i, o)| footprint(design, i, o)).collect()
    } else {
        Vec::new()
    };
    let (objects, origin, mut notes) = if m.knockout {
        knockout(design, &footprints)
    } else {
        (design.objects.clone(), (0..design.objects.len()).collect(), BTreeMap::new())
    };
    let (objects, origin) = if has_applique {
        let mut out_objects = Vec::with_capacity(objects.len() + 4);
        let mut out_origin = Vec::with_capacity(objects.len() + 4);
        for (obj, o) in objects.into_iter().zip(origin) {
            if is_applique(&obj) {
                for part in expand_applique(&obj, o, &mut notes) {
                    out_objects.push(part);
                    out_origin.push(o);
                }
            } else {
                out_objects.push(obj);
                out_origin.push(o);
            }
        }
        (out_objects, out_origin)
    } else {
        (objects, origin)
    };
    let prepared = order_step(design, objects, origin, notes);
    add_basting(design, prepared)
}

/// Basting goes first, whatever the order; it belongs to no object.
fn add_basting(design: &Design, mut p: Prepared) -> Prepared {
    if design.metadata.basting == Basting::None {
        return p;
    }
    if let Some((b, kinds)) = basting_object(design, &p.design.objects) {
        let m = &design.metadata;
        // under each part: one object per line, locked (it stays in, covered)
        // and trimmed, so no jump thread crosses a gap and gets caught under the stitching
        let count = |k: BasteLine| kinds.iter().filter(|x| **x == k).count();
        let (in_count, middle_count) = (count(BasteLine::Inside), count(BasteLine::Middle));
        let parts: Vec<SourceObject> = if m.basting == Basting::Islands {
            b.path
                .iter()
                .zip(&kinds)
                .map(|(sp, &kind)| {
                    let mut part = SourceObject { path: vec![sp.clone()], ..b.clone() };
                    part.params.remove("ties");
                    if kind == BasteLine::Middle {
                        let stitch = m.basting_stitch_mm.min(THIN_BASTING_STITCH_MM);
                        part.params.insert("running_stitch_length_mm".into(), format!("{stitch}"));
                    }
                    part.params.insert("trim_after".into(), "True".into());
                    part
                })
                .collect()
        } else {
            vec![b]
        };
        let n = parts.len();
        for (k, part) in parts.into_iter().enumerate() {
            p.design.objects.insert(k, part);
            p.origin.insert(k, usize::MAX);
        }
        p.plan = None;
        let note = if m.basting == Basting::Islands {
            let mut text = String::from("Basting, sewn first, ");
            if in_count > 0 {
                text.push_str(&format!(
                    "{:.1} mm stitches: a line {:.1} mm inside each part wide enough for one ({in_count}; closer to the edge where a part is narrow), \
                     which stays in, covered by the stitching",
                    m.basting_stitch_mm,
                    if m.basting_margin_mm < 0.0 { -m.basting_margin_mm } else { 1.0 },
                ));
            }
            if middle_count > 0 {
                text.push_str(&format!(
                    "{}a line along the middle of the parts too thin for that, such as letters ({middle_count}; one for each run of parts that touch, \
                     {:.1} mm stitches to follow their curves), covered too",
                    if in_count > 0 { "; and " } else { "" },
                    m.basting_stitch_mm.min(THIN_BASTING_STITCH_MM),
                ));
            }
            text.push_str(". Every line is locked and the thread trimmed after it.");
            if in_count == 0 {
                text = text.replacen("sewn first, ", &format!("sewn first, {:.1} mm stitches: ", m.basting_stitch_mm), 1);
            }
            let _ = n;
            text
        } else {
            let bridged = m.basting == Basting::Outline && m.basting_bridge_mm > 0.0;
            let place = if m.basting == Basting::Outline && m.basting_margin_mm < 0.0 {
                format!(
                    "a line {:.1} mm inside the design's edge (stays in, under whatever covers it{})",
                    -m.basting_margin_mm,
                    if bridged { ", except where it crosses a bridged notch" } else { "" }
                )
            } else {
                format!("a {} {:.1} mm around the design", if m.basting == Basting::Box { "box" } else { "line" }, m.basting_margin_mm.max(0.0))
            };
            let place = if bridged {
                format!("{place}, straight across notches narrower than {:.1} mm", m.basting_bridge_mm)
            } else {
                place
            };
            format!("Basting: {place}, {:.1} mm stitches, sewn first without lock stitches.", m.basting_stitch_mm)
        };
        // by id: a lettering's glyphs (or a split fill's parts) are one object here
        let mut left_out: Vec<&str> = p.design.objects.iter().zip(&p.origin).filter(|(o, &k)| k != usize::MAX && !basted(o)).map(|(o, _)| o.id.as_str()).collect();
        left_out.sort();
        left_out.dedup();
        let note = match left_out.len() {
            0 => note,
            1 => format!("{note} One object is left out of it."),
            n => format!("{note} {n} objects are left out of it."),
        };
        p.design_notes.push(note);
    }
    p
}

fn order_step(design: &Design, objects: Vec<SourceObject>, origin: Vec<usize>, mut notes: BTreeMap<usize, Vec<String>>) -> Prepared {
    let m = &design.metadata;
    if !m.auto_order {
        return Prepared { design: Design { objects, ..design.clone() }, origin, notes, summary: None, design_notes: Vec::new(), plan: None };
    }
    let (auto_objects, auto_origin, auto_notes) = auto_order(design, objects.clone(), origin.clone());
    let layer = Design { objects, ..design.clone() };
    let (layer_plan, layer_issues) = crate::elements::generate_stitch_plan(&layer);
    let score = |p: &crate::plan::StitchPlan| (p.color_blocks.len().saturating_sub(1), p.num_jumps());
    let (lc, lj) = score(&layer_plan);
    if auto_origin == origin {
        let summary = format!("Automatic order kept the layer order: nothing better found ({lc} colour changes, {lj} jumps).");
        return Prepared { design: layer, origin, notes, summary: Some(summary), design_notes: Vec::new(), plan: Some((layer_plan, layer_issues)) };
    }
    // the order is chosen on estimates: keep it only if the real stitch plan is better
    let auto = Design { objects: auto_objects, ..design.clone() };
    let (auto_plan, auto_issues) = crate::elements::generate_stitch_plan(&auto);
    let (ac, aj) = score(&auto_plan);
    if (ac, aj) < (lc, lj) {
        for (k, v) in auto_notes {
            notes.entry(k).or_default().extend(v);
        }
        let summary = format!("Automatic order: {lc} \u{2192} {ac} colour changes, {lj} \u{2192} {aj} jumps.");
        Prepared { design: auto, origin: auto_origin, notes, summary: Some(summary), design_notes: Vec::new(), plan: Some((auto_plan, auto_issues)) }
    } else {
        let summary = format!("Automatic order kept the layer order: no other order found does better ({lc} colour changes, {lj} jumps).");
        Prepared { design: layer, origin, notes, summary: Some(summary), design_notes: Vec::new(), plan: Some((layer_plan, layer_issues)) }
    }
}

/// Stitch the design after [`prepare`]. Stitches' `source` refers to the
/// objects of `design` (not of the prepared copy).
pub fn generate(design: &Design) -> (crate::plan::StitchPlan, Vec<crate::elements::ElementIssue>, Prepared) {
    let mut prepared = prepare(design);
    let (mut plan, mut issues) = prepared.plan.take().unwrap_or_else(|| crate::elements::generate_stitch_plan(&prepared.design));
    for obj in &design.objects {
        if let Some(message) = warp_warning(obj) {
            issues.push(crate::elements::ElementIssue { id: obj.id.clone(), message });
        }
    }
    for block in &mut plan.color_blocks {
        for s in &mut block.stitches {
            if let Some(&o) = prepared.origin.get(s.source as usize) {
                // basting belongs to no object
                s.source = if o == usize::MAX { crate::plan::Stitch::NO_SOURCE } else { o as u32 };
            }
        }
    }
    (plan, issues, prepared)
}


/// Whether an object is a pooled-edge fill that takes its density from an image.
pub fn wants_density_image(obj: &SourceObject) -> bool {
    use crate::elements::fill::{POOLED_EDGE_FILL, POOLED_FROM_IMAGE};
    obj.fill.is_some() && obj.get_str_param("fill_method", "") == POOLED_EDGE_FILL && obj.get_boolean_param(POOLED_FROM_IMAGE, false)
}

/// Whether a relief fill wants its depth image.
pub fn wants_relief_image(obj: &SourceObject) -> bool {
    obj.fill.is_some() && obj.get_str_param("fill_method", "") == crate::elements::fill::RELIEF_FILL
}

/// Whether an object reads an image layer (a pooled edge's painting, a relief fill's depth).
pub fn wants_image(obj: &SourceObject) -> bool {
    wants_density_image(obj) || wants_relief_image(obj)
}

/// The image an object reads: for a relief fill the layer `relief_image` names
/// (name or id), or else one whose name has "depth" in it (the one overlapping
/// the shape most, if several); otherwise [`density_image_for`].
pub fn image_for<'a>(obj: &SourceObject, images: &'a [crate::design::RasterImage]) -> Option<&'a crate::design::RasterImage> {
    if !wants_relief_image(obj) {
        return density_image_for(obj, images);
    }
    let named = obj.get_str_param(crate::elements::fill::RELIEF_IMAGE, "").trim();
    if !named.is_empty() {
        return images.iter().find(|i| i.name == named || i.id == named);
    }
    let depth: Vec<&crate::design::RasterImage> = images.iter().filter(|i| i.name.to_lowercase().contains("depth")).collect();
    if depth.len() <= 1 {
        return depth.into_iter().next();
    }
    let shape = fill_polygon(&obj.path)?;
    depth.into_iter().max_by(|a, b| image_overlap(&shape, a).total_cmp(&image_overlap(&shape, b)))
}

fn image_overlap(shape: &Geometry, img: &crate::design::RasterImage) -> f64 {
    let t = img.transform;
    let (w, h) = (img.width as f64, img.height as f64);
    let corners: Vec<Point> = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h), (0.0, 0.0)].iter().map(|&(x, y)| t.apply(Point::new(x, y))).collect();
    kernel::polygon(&corners, &[]).and_then(|r| shape.intersection(&r)).and_then(|g| g.area()).unwrap_or(0.0)
}

/// The image a pooled-edge fill takes its density from: the one named by
/// `pooled_image` (layer name or id), or else the one overlapping it most.
pub fn density_image_for<'a>(obj: &SourceObject, images: &'a [crate::design::RasterImage]) -> Option<&'a crate::design::RasterImage> {
    let named = obj.get_str_param(crate::elements::fill::POOLED_IMAGE, "").trim();
    if !named.is_empty() {
        return images.iter().find(|i| i.name == named || i.id == named);
    }
    let shape = fill_polygon(&obj.path)?;
    images
        .iter()
        .filter_map(|img| {
            let t = img.transform;
            let (w, h) = (img.width as f64, img.height as f64);
            let ring: Vec<Point> = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h), (0.0, 0.0)].iter().map(|&(x, y)| t.apply(Point::new(x, y))).collect();
            let rect = kernel::polygon(&ring, &[]).ok()?;
            let area = shape.intersection(&rect).ok()?.area().ok()?;
            (area > 0.0).then_some((area, img))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, img)| img)
}

/// A copy of the design with images attached to the fills that ask for one
/// (and to the satins that share such a fill's threads), or `None` when none does.
pub fn attach_density_images(design: &Design) -> Option<Design> {
    if design.images.is_empty() || !design.objects.iter().any(wants_image) {
        return None;
    }
    let mut d = design.clone();
    for (index, obj) in d.objects.iter_mut().enumerate() {
        if wants_image(obj) {
            obj.density_image = image_for(obj, &design.images).map(|img| std::sync::Arc::new(img.clone()));
            if obj.density_image.is_some() && ignores_above(obj) {
                obj.density_mask = density_mask_for(design, index).map(std::sync::Arc::new);
            }
        }
    }
    let fills: Vec<SourceObject> = d.objects.iter().filter(|o| o.density_image.is_some()).cloned().collect();
    for obj in &mut d.objects {
        if obj.get_boolean_param(crate::elements::satin::SATIN_TWO_TONE, false) {
            obj.two_tone = two_tone_for(obj, &fills).map(std::sync::Arc::new);
        }
    }
    Some(d)
}

/// Whether an image-led fill leaves out its image under objects on top.
fn ignores_above(obj: &SourceObject) -> bool {
    if wants_relief_image(obj) {
        obj.get_boolean_param(crate::elements::fill::RELIEF_IGNORE_ABOVE, false)
    } else {
        obj.get_boolean_param(crate::elements::fill::POOLED_IMAGE_IGNORE_ABOVE, false)
    }
}

/// Ours: where an image-led fill should not read its image: under every
/// object sewn after it (veins, a body), widened by
/// `pooled_image_ignore_margin_mm`. Objects whose part over the fill lies
/// mostly within 2 mm of its outline (a border) are left out, so the painting's
/// pooled edge under them is still read. `None` when nothing lies over it.
pub fn density_mask_for(design: &Design, index: usize) -> Option<Vec<(Vec<Point>, Vec<Vec<Point>>)>> {
    let obj = &design.objects[index];
    let margin = if wants_relief_image(obj) {
        obj.float_param(crate::elements::fill::RELIEF_IGNORE_MARGIN, 1.0)
    } else {
        obj.float_param(crate::elements::fill::POOLED_IMAGE_IGNORE_MARGIN, 0.5)
    }
    .max(0.0);
    let outline = fill_polygon(obj.knockout_original.as_deref().unwrap_or(&obj.path))?;
    let band = outline.boundary().ok()?.buffer(2.0 * PIXELS_PER_MM, 8).ok()?;
    let threshold = design.metadata.satin_threshold_px();
    let mut parts = Vec::new();
    for (j, other) in design.objects.iter().enumerate().skip(index + 1) {
        if ignored(other) || other.path.is_empty() {
            continue;
        }
        let covered = kinds_for_object(other, threshold)
            .into_iter()
            .filter_map(|kind| element_footprint(&Element { index: j as u32, obj: other, kind, metadata: &design.metadata }));
        let Some(g) = union_all(covered) else { continue };
        let Ok(over) = g.intersection(&outline) else { continue };
        let area = over.area().unwrap_or(0.0);
        if !(area > 0.0) {
            continue;
        }
        let near_edge = over.intersection(&band).and_then(|b| b.area()).unwrap_or(0.0);
        if near_edge >= 0.6 * area {
            continue;
        }
        if let Ok(wide) = g.buffer(margin, 8) {
            parts.push(wide);
        }
    }
    let mask = union_all(parts)?;
    let polys = kernel::polygons(&mask).ok()?;
    let rings: Vec<_> = polys.iter().filter_map(|p| kernel::polygon_rings(p).ok()).collect();
    (!rings.is_empty()).then_some(rings)
}

/// The geometry of a mask attached by [`density_mask_for`].
pub fn density_mask_geometry(mask: &[(Vec<Point>, Vec<Vec<Point>>)]) -> Option<Geometry> {
    union_all(mask.iter().filter_map(|(shell, holes)| kernel::polygon(shell, holes).ok()))
}

/// The image-led pooled-edge fill a satin runs along (its outline within
/// 3 mm of the satin's line on average), as a [`crate::design::TwoTone`].
pub fn two_tone_for(satin: &SourceObject, fills: &[SourceObject]) -> Option<crate::design::TwoTone> {
    use crate::elements::fill::{darker, POOLED_EDGE_COLOR};
    let line: Vec<Point> = flatten(&satin.path).into_iter().flatten().collect();
    if line.is_empty() {
        return None;
    }
    let step = (line.len() / 200).max(1);
    let best = fills
        .iter()
        .filter_map(|f| {
            let outline_path = f.knockout_original.clone().unwrap_or_else(|| f.path.clone());
            let boundary = fill_polygon(&outline_path)?.boundary().ok()?;
            let ds: Vec<f64> = line.iter().step_by(step).filter_map(|&q| boundary.distance(&kernel::point(q).ok()?).ok()).collect();
            let mean = ds.iter().sum::<f64>() / ds.len().max(1) as f64;
            (mean <= 3.0 * PIXELS_PER_MM).then_some((mean, f, outline_path))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    let (_, fill, outline) = best;
    let light = match &fill.fill {
        Some(Paint::Solid(c)) => *c,
        Some(Paint::LinearGradient { stops, .. }) => stops.first().map(|s| s.color)?,
        _ => return None,
    };
    let dark = fill.params.get(POOLED_EDGE_COLOR).and_then(|v| crate::design::Color::from_hex(v)).unwrap_or_else(|| darker(light));
    Some(crate::design::TwoTone {
        fill_id: fill.id.clone(),
        image: fill.density_image.clone()?,
        outline,
        light,
        dark,
        detail: fill.float_param("pooled_image_detail_mm", 1.0).max(0.1 * PIXELS_PER_MM),
        contrast: (fill.float_param("pooled_image_contrast_percent", 100.0) / 100.0).max(0.0),
        lightness: (fill.float_param("pooled_image_lightness_percent", 0.0) / 100.0).clamp(-1.0, 1.0),
    })
}
