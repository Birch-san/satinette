//! Auto-route satin columns: port of Ink/Stitch v3.3.0
//! `lib/stitches/auto_satin.py` and `lib/stitches/utils/autoroute.py`
//! (GPL-3.0-or-later, © Ink/Stitch authors).
//!
//! Satin columns (and running stitch paths given as travel routes) are diced
//! into 1 mm pieces that become the edges of a graph; jumps are added so the
//! graph is connected (in the given order when `preserve_order`), and a walk
//! that covers every edge is found: the shortest path from start to end, with
//! every branch off it travelled down and back. A piece walked twice is sewn
//! as running stitch the first time and as satin the second, so the satin
//! covers the running stitch. The walk then becomes new satin columns (cut
//! out of the originals) and running stitches, in sewing order.
//!
//! Notes on the port:
//!
//! * The graph mirrors networkx 3.x `Graph`/`DiGraph` iteration order
//!   (insertion-ordered adjacency), which decides the breadth-first and
//!   depth-first searches. Nodes are identified, as in Ink/Stitch, by the
//!   printed form of their point (GEOS WKT, which rounds coordinates below 1
//!   to 16 decimals).
//! * Ink/Stitch picks the nearest pair of nodes for a jump and the leftmost
//!   node to start from out of Python sets of strings, whose order changes
//!   from run to run; where several are equally near (or equally far left),
//!   Ink/Stitch's choice is not reproducible, and ours is the first in graph
//!   order.
//! * New satins and running stitches are written into the SVG by inkex with
//!   six significant digits; the coordinates returned here are rounded the
//!   same way. Placing them inside a transformed group rounds them again in
//!   that group's frame: that is the caller's business.

use crate::design::{Metadata, SourceObject};
use crate::elements::satin::{self, linref, SatinGeometry};
use crate::elements::{kinds_for_object, stroke, Element, ElementKind};
use crate::error::{Error, Result};
use crate::geom::{CspNode, Point, SubPath, PIXELS_PER_MM};
use crate::kernel::{self, Geom, Geometry, GeometryTypes};
use crate::params::ParamAccess;
use crate::utils::geometry::{cut, line_interpolate, line_interpolate_normalized, line_length};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Options of `auto_satin()`.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Sew the elements in the order given (only cutting them and adding
    /// running stitch); otherwise any order that keeps jumps short.
    pub preserve_order: bool,
    /// Start (end) at the node nearest to this point; by default the leftmost
    /// (rightmost) node, of the first (last) element when `preserve_order`.
    pub starting_point: Option<Point>,
    pub ending_point: Option<Point>,
    /// Trim instead of jumping where a jump would show, and drop the running
    /// stitch that follows a trim.
    pub trim: bool,
}

/// An element made by auto-satin, in sewing order.
#[derive(Clone, Debug)]
pub struct Routed {
    pub obj: SourceObject,
    /// The input it was cut from (an index into the elements given).
    pub source: usize,
    /// A satin column (otherwise a running stitch).
    pub satin: bool,
    /// Ends with a trim (`Options::trim`).
    pub trim_after: bool,
}

/// How an object takes part in auto-satin: as a satin column or as a running
/// stitch route; `None` if it does not (fills).
pub fn routable(obj: &SourceObject, metadata: &Metadata) -> Option<ElementKind> {
    let kinds = kinds_for_object(obj, metadata.satin_threshold_px());
    if kinds.contains(&ElementKind::Satin) {
        Some(ElementKind::Satin)
    } else if kinds.contains(&ElementKind::ShapeSatin) {
        Some(ElementKind::ShapeSatin)
    } else if kinds.contains(&ElementKind::Stroke) {
        Some(ElementKind::Stroke)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// inkex output precision

/// `float(f"{x:.6g}")`: a number as inkex writes it into a path.
pub fn round_g6(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    // the decimal exponent as `g` formatting finds it, after rounding to six digits
    let sci = format!("{x:.5e}");
    let exp: i32 = sci.rsplit('e').next().and_then(|e| e.parse().ok()).unwrap_or(0);
    let text = if (-4..6).contains(&exp) { format!("{x:.*}", (5 - exp) as usize) } else { sci };
    text.parse().unwrap_or(x)
}

fn round_points(points: &[Point]) -> Vec<Point> {
    points.iter().map(|p| Point::new(round_g6(p.x), round_g6(p.y))).collect()
}

fn polyline_subpath(points: &[Point]) -> SubPath {
    SubPath { nodes: points.iter().map(|&p| -> CspNode { [p, p, p] }).collect(), closed: false, closed_absolute: false }
}

/// `set_precision(LineString(points), 0.00001)`; empty when it collapses.
fn set_precision(points: &[Point]) -> Result<Vec<Point>> {
    if points.len() < 2 {
        return Ok(Vec::new());
    }
    let reduced = kernel::line_string(points)?.set_precision(0.00001, geos::Precision::ValidOutput)?;
    if reduced.is_empty()? || reduced.geometry_type()? != GeometryTypes::LineString {
        return Ok(Vec::new());
    }
    Ok(kernel::coords(&reduced)?)
}

/// Python's `round()`: halves go to the even neighbour.
fn py_round(x: f64) -> f64 {
    x.round_ties_even()
}

// ---------------------------------------------------------------------------
// satin columns: the editing operations auto-satin uses

/// A satin column object with what auto-satin needs of it.
struct Satin {
    obj: SourceObject,
    /// `Satin`, or `ShapeSatin` for our filled-shape satins.
    kind: ElementKind,
    geom: SatinGeometry,
}

impl Satin {
    fn new(obj: SourceObject, kind: ElementKind, metadata: &Metadata) -> Result<Satin> {
        let el = Element { index: 0, obj: &obj, kind, metadata };
        let geom = satin::geometry(&el)?;
        Ok(Satin { obj, kind, geom })
    }

    /// `find_cut_points(split_point)` for a fraction of the way along.
    fn find_cut_points(&self, split_point: f64) -> Option<(Point, Point)> {
        let n = self.geom.pairs.len() * 2;
        let index = py_round(n as f64 * split_point);
        if !(index >= 0.0) {
            return None;
        }
        let index = index as usize;
        let point = |i: usize| self.geom.pairs.get(i / 2).map(|p| if i % 2 == 0 { p.0 } else { p.1 });
        if index % 2 == 0 {
            Some((point(index)?, point(index + 1)?))
        } else {
            Some((point(index - 1)?, point(index)?))
        }
    }

    /// `split(None, cut_points)`: the parts before and after the cut.
    fn split(&self, cut_points: (Point, Point), metadata: &Metadata) -> Result<[Option<Satin>; 2]> {
        let rails = &self.geom.rails;
        if rails.len() != 2 {
            return Ok([None, None]);
        }
        let cut_points = [cut_points.0, cut_points.1];
        let (rev0, rev1) = self.geom.rails_to_reverse;
        // `_cut_rails`
        let mut path_lists: [Vec<Option<Vec<Point>>>; 2] = [Vec::new(), Vec::new()];
        let cut_at = |i: usize| cut(&rails[i], linref::project(&rails[i], cut_points[i]), false);
        if rev0 == rev1 {
            for i in 0..2 {
                let (before, after) = cut_at(i);
                path_lists[0].push(before);
                path_lists[1].push(after);
            }
        } else {
            let (before, after) = cut_at(0);
            path_lists[0].push(before);
            path_lists[1].push(after);
            let (before, after) = cut_at(1);
            path_lists[1].push(before);
            path_lists[0].push(after);
        }
        if rev0 {
            path_lists.swap(0, 1);
        }

        // prevent error when split points lies at the start or end of the satin column
        let mut cleaned: Vec<Option<Vec<Vec<Point>>>> = Vec::with_capacity(2);
        for list in path_lists {
            let list: Option<Vec<Vec<Point>>> = list.into_iter().collect();
            cleaned.push(list.filter(|paths| paths.iter().all(|p| line_length(p) >= self.geom.zigzag_spacing)));
        }

        // `_assign_rungs_to_split_rails`
        let rungs = self.geom.rungs.iter().filter(|r| r.len() >= 2).map(|r| Ok((r, kernel::line_string(r)?))).collect::<Result<Vec<_>>>()?;
        for list in cleaned.iter_mut().flatten() {
            let a = kernel::line_string(&list[0])?;
            let b = kernel::line_string(&list[1])?;
            let mut found = Vec::new();
            for (rung, g) in &rungs {
                if a.intersects(g)? && b.intersects(g)? {
                    found.push((*rung).clone());
                }
            }
            list.extend(found);
        }

        // `_add_rungs_if_necessary`
        for list in cleaned.iter_mut().flatten() {
            let num_paths = list.len();
            if num_paths == 2 || num_paths == 4 {
                self.add_rung(list, 0.3, false);
            }
            if num_paths == 2 {
                self.add_rung(list, 0.5, true);
                self.add_rung(list, -0.3, false);
            }
        }

        let mut out = cleaned.into_iter().map(|list| list.map(|paths| self.coordinates_to_satin(&paths, metadata)).transpose());
        let first = out.next().unwrap_or(Ok(None))?;
        let second = out.next().unwrap_or(Ok(None))?;
        Ok([first, second])
    }

    fn add_rung(&self, path_list: &mut Vec<Vec<Point>>, position: f64, normalized: bool) {
        let at = |line: &[Point], d: f64| if normalized { line_interpolate_normalized(line, d) } else { line_interpolate(line, d) };
        let rung_start = at(&path_list[0], position);
        let (rev0, rev1) = self.geom.rails_to_reverse;
        let rung_end = if rev0 == rev1 { at(&path_list[1], position) } else { at(&path_list[1], -position) };
        // make it a bit bigger so that it definitely intersects
        let mut rung = linref::scale(&[rung_start, rung_end], 1.1, None);
        if line_length(&rung) < 5.0 {
            rung = linref::scale(&rung, 3.0, None);
        }
        path_list.push(rung);
    }

    /// `reverse()`: the same satin, sewn from the other end.
    fn reverse(&self, metadata: &Metadata) -> Result<Option<Satin>> {
        if self.kind == ElementKind::ShapeSatin {
            // ours: a filled-shape satin stays one, with its ends (and rungs) swapped
            let Some(ring) = satin::shape::Ring::of_object(&self.obj) else {
                return Ok(None);
            };
            let (e, _) = satin::shape::ends_of(&self.obj, &ring);
            let mut obj = self.obj.clone();
            obj.params.insert(satin::shape::ENDS_PARAM.into(), satin::shape::format_ends(&[e[2], e[3], e[0], e[1]]));
            let rungs = satin::shape::data_rungs(&self.obj);
            if !rungs.is_empty() {
                let flipped: Vec<(f64, f64)> = rungs.iter().map(|(t, u)| (1.0 - u, 1.0 - t)).collect();
                obj.params.insert(satin::shape::RUNGS_PARAM.into(), satin::shape::format_rungs(&flipped));
            }
            return Ok(Some(Satin::new(obj, ElementKind::ShapeSatin, metadata)?));
        }
        let rails = &self.geom.rails;
        if !self.geom.rungs.is_empty() {
            let mut lists: Vec<Vec<Point>> = rails.iter().map(|r| r.iter().rev().copied().collect()).collect();
            lists.extend(self.geom.rungs.iter().cloned());
            return Ok(Some(self.coordinates_to_satin(&lists, metadata)?));
        }
        if rails.len() != 2 {
            return Ok(None);
        }
        // two rails and no rungs, which may now differ in their number of points: add one
        let mut lists: Vec<Vec<Point>> = rails.iter().rev().map(|r| r.iter().rev().copied().collect()).collect();
        let rung = linref::scale(&[line_interpolate(&lists[0], 0.2), line_interpolate(&lists[1], 0.2)], 1.1, None);
        lists.push(rung);
        Ok(Some(self.coordinates_to_satin(&lists, metadata)?))
    }

    /// `apply_transform()`: written out again, as its drawn subpaths.
    fn rewritten(&self, metadata: &Metadata) -> Result<Satin> {
        if self.kind == ElementKind::ShapeSatin {
            // ours: nothing to write out again (no inkex rounding happens to it)
            return Satin::new(self.obj.clone(), self.kind, metadata);
        }
        if self.geom.data_rungs.is_empty() {
            return self.coordinates_to_satin(&self.geom.filtered_subpaths, metadata);
        }
        // ours: data rungs would be lost with their tag; keep them as drawn rungs
        let mut paths = self.geom.filtered_subpaths.clone();
        paths.extend(self.geom.data_rungs.iter().cloned());
        self.coordinates_to_satin(&paths, metadata)
    }

    /// `_coordinates_to_satin`: a copy of this satin's object with these subpaths.
    fn coordinates_to_satin(&self, paths: &[Vec<Point>], metadata: &Metadata) -> Result<Satin> {
        let mut obj = self.obj.clone();
        obj.path = paths.iter().filter(|p| !p.is_empty()).map(|p| polyline_subpath(&round_points(p))).collect();
        obj.commands.clear();
        // our filled-shape satins become plain ones
        obj.params.remove(satin::shape::SHAPE_PARAM);
        obj.params.remove(satin::shape::ENDS_PARAM);
        obj.params.remove(satin::shape::RUNGS_PARAM);
        if self.kind == ElementKind::ShapeSatin {
            // sewn in the fill's colour, as a satin column of rails and rungs
            obj.stroke = obj.fill.clone();
            obj.stroke_dashed = false;
            obj.stroke_pressure = None;
            obj.params.insert("satin_column".into(), "True".into());
        }
        obj.fill = None;
        Satin::new(obj, ElementKind::Satin, metadata)
    }
}

// ---------------------------------------------------------------------------
// graph pieces and operations

/// `SatinSegment`: a stretch of an input satin, as fractions of its centre line.
#[derive(Clone, Copy, Debug)]
struct SatinSegment {
    elem: usize,
    start: f64,
    end: f64,
    reverse: bool,
}

impl SatinSegment {
    fn new(elem: usize, start: f64, end: f64, reverse: bool) -> SatinSegment {
        if start > end {
            SatinSegment { elem, start: end, end: start, reverse: true }
        } else {
            SatinSegment { elem, start, end, reverse }
        }
    }

    fn key(&self) -> (usize, u64, u64) {
        (self.elem, self.start.to_bits(), self.end.to_bits())
    }

    fn reversed(&self) -> SatinSegment {
        SatinSegment { reverse: !self.reverse, ..*self }
    }

    fn is_sequential(&self, other: &SatinSegment) -> bool {
        if self.elem != other.elem || self.reverse != other.reverse {
            return false;
        }
        if self.reverse {
            self.start == other.end
        } else {
            self.end == other.start
        }
    }

    fn add(&self, other: &SatinSegment) -> SatinSegment {
        if self.reverse {
            SatinSegment::new(self.elem, other.start, self.end, true)
        } else {
            SatinSegment::new(self.elem, self.start, other.end, false)
        }
    }

    /// `center_line`: this stretch of the satin's centre line, in sewing direction.
    fn center_line(&self, satin_center: &[Point]) -> Vec<Point> {
        let mut line = satin_center.to_vec();
        if self.start < 1.0 {
            line = cut(&line, self.start, true).1.unwrap_or_default();
        }
        if self.end > 0.0 && !line.is_empty() {
            line = cut(&line, (self.end - self.start) / (1.0 - self.start), true).0.unwrap_or_default();
        }
        if self.reverse {
            line.reverse();
        }
        line
    }

    fn start_point(&self, satin_center: &[Point]) -> Point {
        line_interpolate_normalized(satin_center, self.start)
    }

    fn end_point(&self, satin_center: &[Point]) -> Point {
        line_interpolate_normalized(satin_center, self.end)
    }

    /// `break_up(segment_size)`.
    fn break_up(&self, satin_center: &[Point], segment_size: f64) -> Vec<SatinSegment> {
        let num_segments = (line_length(&self.center_line(satin_center)) / segment_size).ceil() as usize;
        let mut segments: Vec<SatinSegment> = (0..num_segments)
            .map(|i| SatinSegment::new(self.elem, i as f64 / num_segments as f64, (i + 1) as f64 / num_segments as f64, self.reverse))
            .collect();
        if self.reverse {
            segments.reverse();
        }
        segments
    }
}

/// `RunningStitch`: running stitch along a path.
#[derive(Clone, Debug)]
struct RunningStitch {
    path: Vec<Point>,
    /// The input element it belongs to.
    elem: usize,
}

impl RunningStitch {
    fn new(path: &[Point], elem: usize) -> Result<RunningStitch> {
        // set geometry precision to avoid a FloatingPointError later on
        Ok(RunningStitch { path: set_precision(path)?, elem })
    }

    fn start_point(&self) -> Point {
        self.path.first().copied().unwrap_or_default()
    }

    fn end_point(&self) -> Point {
        self.path.last().copied().unwrap_or_default()
    }

    fn reversed(&self) -> Result<RunningStitch> {
        let rev: Vec<Point> = self.path.iter().rev().copied().collect();
        RunningStitch::new(&rev, self.elem)
    }

    fn is_sequential(&self, other: &RunningStitch) -> Result<bool> {
        if self.elem != other.elem {
            return Ok(false);
        }
        if self.start_point() == other.end_point() && self.end_point() == other.start_point() {
            // do not create a closed path
            return Ok(false);
        }
        // (both read their `bean_stitch_repeats` from the same element, so they agree)
        if self.path.len() < 2 || other.path.len() < 2 {
            return Ok(false);
        }
        Ok(kernel::line_string(&self.path)?.distance(&kernel::line_string(&other.path)?)? < 0.5)
    }

    fn add(&self, other: &RunningStitch) -> Result<RunningStitch> {
        let joined: Vec<Point> = self.path.iter().chain(other.path.iter()).copied().collect();
        RunningStitch::new(&joined, self.elem)
    }
}

#[derive(Clone, Debug)]
enum Segment {
    Satin(SatinSegment),
    Run(Rc<RunningStitch>),
}

#[derive(Clone, Debug)]
enum Operation {
    Satin(SatinSegment),
    Run(RunningStitch),
    Jump { start: Point, end: Point, from: Option<usize>, to: Option<usize> },
}

// ---------------------------------------------------------------------------
// a networkx-ordered Graph / DiGraph

type NodeId = usize;

#[derive(Clone, Debug)]
struct Node {
    point: Point,
    element: Option<usize>,
}

#[derive(Clone, Debug, Default)]
struct EdgeData {
    segment: Option<Segment>,
    element: Option<usize>,
    jump: bool,
}

impl EdgeData {
    /// `datadict.update(attr)`
    fn update(&mut self, other: &EdgeData) {
        if other.segment.is_some() {
            self.segment = other.segment.clone();
            self.element = other.element;
        }
        if other.jump {
            self.jump = true;
        }
    }
}

/// A node's name: `str(shapely.Point)`, i.e. GEOS WKT, which prints numbers
/// in fixed notation with at most 16 decimals (shortest form otherwise).
fn wkt_number(x: f64) -> u64 {
    let a = x.abs();
    let v = if x == 0.0 {
        0.0
    } else if a >= 1e-5 && a < 1e17 {
        format!("{x:.16}").parse::<f64>().unwrap_or(x)
    } else {
        x
    };
    (v + 0.0).to_bits()
}

fn node_key(p: Point) -> (u64, u64) {
    (wkt_number(p.x), wkt_number(p.y))
}

#[derive(Clone, Debug)]
struct Graph {
    directed: bool,
    nodes: Vec<Node>,
    index: HashMap<(u64, u64), NodeId>,
    /// Successors (`_succ`), or neighbours (`_adj`) when undirected, in insertion order.
    succ: Vec<Vec<(NodeId, usize)>>,
    /// Predecessors (`_pred`) of a directed graph.
    pred: Vec<Vec<(NodeId, usize)>>,
    edges: Vec<EdgeData>,
}

impl Graph {
    fn new(directed: bool) -> Graph {
        Graph { directed, nodes: Vec::new(), index: HashMap::new(), succ: Vec::new(), pred: Vec::new(), edges: Vec::new() }
    }

    /// `add_node(str(point), point=point[, element=element])`.
    fn add_node(&mut self, point: Point, element: Option<usize>) -> NodeId {
        let key = node_key(point);
        if let Some(&id) = self.index.get(&key) {
            self.nodes[id].point = point;
            if element.is_some() {
                self.nodes[id].element = element;
            }
            return id;
        }
        let id = self.nodes.len();
        self.nodes.push(Node { point, element });
        self.index.insert(key, id);
        self.succ.push(Vec::new());
        self.pred.push(Vec::new());
        id
    }

    fn node_of(&self, point: Point) -> Option<NodeId> {
        self.index.get(&node_key(point)).copied()
    }

    fn edge_index(&self, u: NodeId, v: NodeId) -> Option<usize> {
        self.succ[u].iter().find(|(n, _)| *n == v).map(|(_, e)| *e)
    }

    fn has_edge(&self, u: NodeId, v: NodeId) -> bool {
        self.edge_index(u, v).is_some()
    }

    fn add_edge(&mut self, u: NodeId, v: NodeId, data: &EdgeData) {
        if let Some(e) = self.edge_index(u, v) {
            self.edges[e].update(data);
            return;
        }
        let e = self.edges.len();
        let mut d = EdgeData::default();
        d.update(data);
        self.edges.push(d);
        self.succ[u].push((v, e));
        if self.directed {
            self.pred[v].push((u, e));
        } else if u != v {
            self.succ[v].push((u, e));
        }
    }

    fn remove_edge(&mut self, u: NodeId, v: NodeId) {
        self.succ[u].retain(|(n, _)| *n != v);
        if self.directed {
            self.pred[v].retain(|(n, _)| *n != u);
        } else if u != v {
            self.succ[v].retain(|(n, _)| *n != u);
        }
    }

    fn edge(&self, u: NodeId, v: NodeId) -> Option<&EdgeData> {
        self.edge_index(u, v).map(|e| &self.edges[e])
    }

    /// `G.edges(data=True)` in networkx order.
    fn edge_list(&self) -> Vec<(NodeId, NodeId, usize)> {
        let mut out = Vec::new();
        let mut seen = vec![false; self.nodes.len()];
        for n in 0..self.nodes.len() {
            for &(nbr, e) in &self.succ[n] {
                if self.directed || !seen[nbr] {
                    out.push((n, nbr, e));
                }
            }
            seen[n] = true;
        }
        out
    }

    /// `nx.Graph(G)`: an undirected copy (which reorders neighbours as the
    /// edges are added again).
    fn to_undirected(&self) -> Graph {
        let mut g = Graph::new(false);
        g.nodes = self.nodes.clone();
        g.index = self.index.clone();
        g.succ = vec![Vec::new(); self.nodes.len()];
        g.pred = vec![Vec::new(); self.nodes.len()];
        for (u, v, e) in self.edge_list() {
            g.add_edge(u, v, &self.edges[e]);
        }
        g
    }

    /// `nx.shortest_path(G, source, target)` (unweighted: bidirectional BFS).
    fn shortest_path(&self, source: NodeId, target: NodeId) -> Option<Vec<NodeId>> {
        let (pred, succ, w) = self.bidirectional_pred_succ(source, target)?;
        let mut path = Vec::new();
        let mut w = Some(w);
        while let Some(n) = w {
            path.push(n);
            w = pred[&n];
        }
        path.reverse();
        let mut w = succ[path.last()?];
        while let Some(n) = w {
            path.push(n);
            w = succ[&n];
        }
        Some(path)
    }

    #[allow(clippy::type_complexity)]
    fn bidirectional_pred_succ(&self, source: NodeId, target: NodeId) -> Option<(HashMap<NodeId, Option<NodeId>>, HashMap<NodeId, Option<NodeId>>, NodeId)> {
        let mut pred: HashMap<NodeId, Option<NodeId>> = HashMap::from([(source, None)]);
        let mut succ: HashMap<NodeId, Option<NodeId>> = HashMap::from([(target, None)]);
        if source == target {
            return Some((pred, succ, source));
        }
        let gpred = if self.directed { &self.pred } else { &self.succ };
        let gsucc = &self.succ;
        let mut forward_fringe = vec![source];
        let mut reverse_fringe = vec![target];
        while !forward_fringe.is_empty() && !reverse_fringe.is_empty() {
            if forward_fringe.len() <= reverse_fringe.len() {
                let this_level = std::mem::take(&mut forward_fringe);
                for v in this_level {
                    for &(w, _) in &gsucc[v] {
                        if !pred.contains_key(&w) {
                            forward_fringe.push(w);
                            pred.insert(w, Some(v));
                        }
                        if succ.contains_key(&w) {
                            return Some((pred, succ, w));
                        }
                    }
                }
            } else {
                let this_level = std::mem::take(&mut reverse_fringe);
                for v in this_level {
                    for &(w, _) in &gpred[v] {
                        if !succ.contains_key(&w) {
                            succ.insert(w, Some(v));
                            reverse_fringe.push(w);
                        }
                        if pred.contains_key(&w) {
                            return Some((pred, succ, w));
                        }
                    }
                }
            }
        }
        None
    }

    /// `nx.dfs_labeled_edges(G, source)` of an undirected graph, as a list.
    fn dfs_labeled_edges(&self, source: NodeId) -> Vec<(NodeId, NodeId, Label)> {
        let mut out = vec![(source, source, Label::Forward)];
        let mut visited = vec![false; self.nodes.len()];
        visited[source] = true;
        let mut stack: Vec<(NodeId, usize)> = vec![(source, 0)];
        while let Some(&(parent, pos)) = stack.last() {
            let children = &self.succ[parent];
            let mut descended = false;
            let mut i = pos;
            while i < children.len() {
                let child = children[i].0;
                i += 1;
                if visited[child] {
                    out.push((parent, child, Label::Nontree));
                } else {
                    out.push((parent, child, Label::Forward));
                    visited[child] = true;
                    if let Some(top) = stack.last_mut() {
                        top.1 = i;
                    }
                    stack.push((child, 0));
                    descended = true;
                    break;
                }
            }
            if !descended {
                stack.pop();
                if let Some(&(grandparent, _)) = stack.last() {
                    out.push((grandparent, parent, Label::Reverse));
                }
            }
        }
        out.push((source, source, Label::Reverse));
        out
    }

    /// `nx.connected_components(G)` of an undirected graph, each in BFS order.
    fn connected_components(&self) -> Vec<Vec<NodeId>> {
        let mut seen = vec![false; self.nodes.len()];
        let mut out = Vec::new();
        for v in 0..self.nodes.len() {
            if seen[v] {
                continue;
            }
            seen[v] = true;
            let mut comp = vec![v];
            let mut level = vec![v];
            while !level.is_empty() {
                let mut next = Vec::new();
                for u in level {
                    for &(w, _) in &self.succ[u] {
                        if !seen[w] {
                            seen[w] = true;
                            comp.push(w);
                            next.push(w);
                        }
                    }
                }
                level = next;
            }
            out.push(comp);
        }
        out
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Label {
    Forward,
    Reverse,
    Nontree,
}

// ---------------------------------------------------------------------------
// the algorithm

struct Input<'a> {
    el: Element<'a>,
    satin: Option<Satin>,
    run: Option<Rc<RunningStitch>>,
}

struct Router<'a> {
    inputs: Vec<Input<'a>>,
    metadata: &'a Metadata,
    opts: Options,
}

/// Find an order to sew a list of satin columns (and running stitch routes),
/// adding running stitch and jumps as necessary, and cutting satins so jumps
/// stay short. `elements` must be satin columns and strokes (see
/// [`routable`]); the result replaces them all.
pub fn auto_satin(elements: &[Element], opts: &Options) -> Result<Vec<Routed>> {
    let Some(first) = elements.first() else {
        return Ok(Vec::new());
    };
    let metadata = first.metadata;
    let mut inputs = Vec::with_capacity(elements.len());
    for (i, el) in elements.iter().enumerate() {
        let (satin, run) = match el.kind {
            ElementKind::Satin | ElementKind::ShapeSatin => (Some(Satin::new(el.obj.clone(), el.kind, metadata)?), None),
            _ => {
                // Technically a stroke could have several subpaths; like Ink/Stitch, use the first.
                let path = el.paths().into_iter().next().unwrap_or_default();
                (None, Some(Rc::new(RunningStitch::new(&path, i)?)))
            }
        };
        inputs.push(Input { el: *el, satin, run });
    }
    let router = Router { inputs, metadata, opts: opts.clone() };
    router.route()
}

impl Router<'_> {
    fn center(&self, elem: usize) -> &[Point] {
        self.inputs[elem].satin.as_ref().map(|s| s.geom.center_line.as_slice()).unwrap_or(&[])
    }

    fn route(&self) -> Result<Vec<Routed>> {
        let mut graph = self.build_graph();
        let on_element = self.nodes_on_elements(&graph);
        self.add_jumps(&mut graph, &on_element)?;
        let (start, end) = self.starting_and_ending_nodes(&graph, &on_element);
        let (Some(start), Some(end)) = (start, end) else {
            return Ok(Vec::new());
        };
        let path = self.find_path(&mut graph, start, end);
        let operations = self.path_to_operations(&graph, &path)?;
        let operations = self.collapse_sequential_segments(operations)?;
        let (mut routed, trims) = self.operations_to_elements_and_trims(&operations)?;
        if self.opts.trim {
            routed = add_trims(routed, &trims);
        }
        Ok(routed)
    }

    fn build_graph(&self) -> Graph {
        let mut graph = Graph::new(self.opts.preserve_order);
        // Take each satin and dice it up into pieces 1mm long. This allows
        // many possible spots for jump-stitches between satins.
        for (i, input) in self.inputs.iter().enumerate() {
            let segments: Vec<Segment> = match (&input.satin, &input.run) {
                (Some(satin), _) => {
                    SatinSegment::new(i, 0.0, 1.0, false).break_up(&satin.geom.center_line, PIXELS_PER_MM).into_iter().map(Segment::Satin).collect()
                }
                (None, Some(run)) if !run.path.is_empty() => vec![Segment::Run(run.clone())],
                _ => Vec::new(),
            };
            for segment in segments {
                let (sp, ep) = self.segment_points(&segment);
                let u = graph.add_node(sp, Some(i));
                let v = graph.add_node(ep, Some(i));
                let data = EdgeData { segment: Some(segment), element: Some(i), jump: false };
                graph.add_edge(u, v, &data);
                if self.opts.preserve_order {
                    // allow travel in either direction along a satin
                    graph.add_edge(v, u, &data);
                }
            }
        }
        graph
    }

    fn segment_points(&self, segment: &Segment) -> (Point, Point) {
        match segment {
            Segment::Satin(s) => (s.start_point(self.center(s.elem)), s.end_point(self.center(s.elem))),
            Segment::Run(r) => (r.start_point(), r.end_point()),
        }
    }

    /// `get_nodes_on_element` for every element, in graph order.
    fn nodes_on_elements(&self, graph: &Graph) -> Vec<Vec<NodeId>> {
        let mut out: Vec<Vec<NodeId>> = vec![Vec::new(); self.inputs.len()];
        let mut seen: HashSet<(usize, NodeId)> = HashSet::new();
        for (u, v, e) in graph.edge_list() {
            if let Some(elem) = graph.edges[e].element {
                for n in [u, v] {
                    if seen.insert((elem, n)) {
                        out[elem].push(n);
                    }
                }
            }
        }
        out
    }

    fn add_jumps(&self, graph: &mut Graph, on_element: &[Vec<NodeId>]) -> Result<()> {
        if self.opts.preserve_order {
            self.add_ordered_jumps(graph, on_element)
        } else {
            self.add_unordered_jumps(graph);
            Ok(())
        }
    }

    fn add_ordered_jumps(&self, graph: &mut Graph, on_element: &[Vec<NodeId>]) -> Result<()> {
        // For each sequential pair of elements, add the shortest possible
        // jump between them; its direction enforces the order.
        let mut last_element: Option<usize> = None;
        for e1 in 0..self.inputs.len().saturating_sub(1) {
            let e2 = e1 + 1;
            // Try to fix missing links
            if let Some(last) = last_element {
                if insert_smallest_jump(graph, &on_element[last], &on_element[e2]) {
                    last_element = None;
                }
            }
            if !insert_smallest_jump(graph, &on_element[e1], &on_element[e2]) {
                last_element = Some(e1);
            }
        }
        // add jumps between the subpaths of a stroke, too
        for input in &self.inputs {
            if input.satin.is_some() {
                continue;
            }
            let lines: Vec<Vec<Point>> = input.el.paths().into_iter().filter(|p| p.len() > 1).collect();
            let geoms = lines.iter().map(|l| kernel::line_string(l)).collect::<kernel::GResult<Vec<_>>>()?;
            for i in 0..geoms.len() {
                for j in (i + 1)..geoms.len() {
                    if geoms[i].distance(&geoms[j])? == 0.0 {
                        continue;
                    }
                    let (p1, p2) = kernel::nearest_points(&geoms[i], &geoms[j])?;
                    insert_jump(graph, p1, p2);
                }
            }
        }
        Ok(())
    }

    /// `_add_unordered_jumps`: `nx.k_edge_augmentation(graph, 1, avail=possible_jumps(graph))`,
    /// i.e. a minimum spanning tree over the connected components, with the
    /// nearest pair of nodes between two components as their edge.
    fn add_unordered_jumps(&self, graph: &mut Graph) {
        let components = graph.connected_components();
        if components.len() < 2 {
            return;
        }
        // `possible_jumps`: (component i, component j, node, node, length) for i < j
        let mut candidates: Vec<(usize, usize, NodeId, NodeId, f64)> = Vec::new();
        for i in 0..components.len() {
            for j in (i + 1)..components.len() {
                let mut best: Option<(NodeId, NodeId, f64)> = None;
                for &a in &components[i] {
                    for &b in &components[j] {
                        let d = graph.nodes[a].point.distance(graph.nodes[b].point);
                        if best.is_none_or(|(_, _, bd)| d < bd) {
                            best = Some((a, b, d));
                        }
                    }
                }
                if let Some((a, b, d)) = best {
                    // (the jump names the nodes by their points' printed form)
                    let a = graph.node_of(graph.nodes[a].point).unwrap_or(a);
                    let b = graph.node_of(graph.nodes[b].point).unwrap_or(b);
                    if !graph.has_edge(a, b) {
                        candidates.push((i, j, a, b, d));
                    }
                }
            }
        }
        // the metagraph of components: node i's neighbours in the order the candidates were added
        let k = components.len();
        let mut meta_adj: Vec<Vec<usize>> = vec![Vec::new(); k];
        for (c, &(i, j, ..)) in candidates.iter().enumerate() {
            meta_adj[i].push(c);
            meta_adj[j].push(c);
        }
        // `C.edges(data=True)` order, then a stable sort by weight (Kruskal)
        let mut seen = vec![false; k];
        let mut order: Vec<usize> = Vec::new();
        for n in 0..k {
            for &c in &meta_adj[n] {
                let (i, j, ..) = candidates[c];
                let other = if i == n { j } else { i };
                if !seen[other] {
                    order.push(c);
                }
            }
            seen[n] = true;
        }
        order.sort_by(|&a, &b| candidates[a].4.total_cmp(&candidates[b].4));
        let mut parent: Vec<usize> = (0..k).collect();
        fn find(parent: &mut [usize], x: usize) -> usize {
            let mut r = x;
            while parent[r] != r {
                r = parent[r];
            }
            let mut y = x;
            while parent[y] != r {
                let next = parent[y];
                parent[y] = r;
                y = next;
            }
            r
        }
        let mut tree: Vec<usize> = Vec::new();
        for c in order {
            let (i, j, ..) = candidates[c];
            let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
            if ri != rj {
                parent[ri] = rj;
                tree.push(c);
            }
        }
        // the tree's `edges(data=True)` order: by metanode, neighbours in the order Kruskal added them
        let mut tree_adj: Vec<Vec<usize>> = vec![Vec::new(); k];
        for &c in &tree {
            let (i, j, ..) = candidates[c];
            tree_adj[i].push(c);
            tree_adj[j].push(c);
        }
        let mut seen = vec![false; k];
        for n in 0..k {
            for &c in &tree_adj[n] {
                let (i, j, a, b, _) = candidates[c];
                let other = if i == n { j } else { i };
                if !seen[other] {
                    graph.add_edge(a, b, &EdgeData { jump: true, ..Default::default() });
                }
            }
            seen[n] = true;
        }
    }

    /// `get_starting_and_ending_nodes`.
    fn starting_and_ending_nodes(&self, graph: &Graph, on_element: &[Vec<NodeId>]) -> (Option<NodeId>, Option<NodeId>) {
        let last = self.inputs.len() - 1;
        let start = self.find_node(graph, self.opts.starting_point, false, &on_element[0]);
        let end = self.find_node(graph, self.opts.ending_point, true, &on_element[last]);
        (start, end)
    }

    fn find_node(&self, graph: &Graph, point: Option<Point>, rightmost: bool, on_element: &[NodeId]) -> Option<NodeId> {
        let all: Vec<NodeId>;
        let nodes: &[NodeId] = if self.opts.preserve_order {
            on_element
        } else {
            all = (0..graph.nodes.len()).collect();
            &all
        };
        if nodes.is_empty() {
            return if graph.nodes.is_empty() { None } else { Some(0) };
        }
        let mut best = nodes[0];
        for &n in &nodes[1..] {
            let better = match point {
                None if rightmost => graph.nodes[n].point.x > graph.nodes[best].point.x,
                None => graph.nodes[n].point.x < graph.nodes[best].point.x,
                Some(p) => graph.nodes[n].point.distance(p) < graph.nodes[best].point.distance(p),
            };
            if better {
                best = n;
            }
        }
        Some(best)
    }

    /// `find_path`: a walk that sews every edge (see the module notes).
    fn find_path(&self, graph: &mut Graph, start: NodeId, end: NodeId) -> Vec<(NodeId, NodeId)> {
        let path = match graph.shortest_path(start, end) {
            Some(p) => p,
            None => {
                // They did something strange: add a jump from start to end so at least we don't fail.
                let (a, b) = (graph.nodes[start].point, graph.nodes[end].point);
                insert_jump(graph, a, b);
                graph.shortest_path(start, end).unwrap_or_else(|| vec![start])
            }
        };
        let mut g = graph.to_undirected();
        for w in path.windows(2) {
            g.remove_edge(w[0], w[1]);
        }
        let mut final_path = Vec::new();
        let mut prev: Option<NodeId> = None;
        for &node in &path {
            if let Some(p) = prev {
                final_path.push((p, node));
            }
            prev = Some(node);
            for (n1, n2, label) in g.dfs_labeled_edges(node) {
                if n1 == n2 {
                    continue;
                }
                match label {
                    Label::Forward => {
                        final_path.push((n1, n2));
                        g.remove_edge(n1, n2);
                    }
                    Label::Reverse => final_path.push((n2, n1)),
                    Label::Nontree => {
                        // a dead end into part of the graph already walked: down and back
                        if g.has_edge(n1, n2) {
                            final_path.push((n1, n2));
                            final_path.push((n2, n1));
                            g.remove_edge(n1, n2);
                        }
                    }
                }
            }
        }
        final_path
    }

    /// `path_to_operations`.
    fn path_to_operations(&self, graph: &Graph, path: &[(NodeId, NodeId)]) -> Result<Vec<Operation>> {
        let g = graph.to_undirected();
        let mut operations = Vec::with_capacity(path.len());
        for &(start, end) in path {
            let segment = g.edge(start, end).and_then(|d| d.segment.clone());
            let start_point = g.nodes[start].point;
            match segment {
                Some(Segment::Satin(s)) => {
                    let s = if s.start_point(self.center(s.elem)) != start_point { s.reversed() } else { s };
                    operations.push(Operation::Satin(s));
                }
                Some(Segment::Run(r)) => {
                    let r = if r.start_point() != start_point { r.reversed()? } else { (*r).clone() };
                    operations.push(Operation::Run(r));
                }
                None => operations.push(Operation::Jump { start: start_point, end: g.nodes[end].point, from: g.nodes[start].element, to: g.nodes[end].element }),
            }
        }
        // The walk sews some satin pieces twice: the first time as running
        // stitch, which the satin then covers.
        let mut seen: HashSet<(usize, u64, u64)> = HashSet::new();
        for i in (0..operations.len()).rev() {
            if let Operation::Satin(s) = &operations[i] {
                if !seen.insert(s.key()) {
                    let line = s.center_line(self.center(s.elem));
                    operations[i] = Operation::Run(RunningStitch::new(&line, s.elem)?);
                }
            }
        }
        Ok(operations)
    }

    fn collapse_sequential_segments(&self, old: Vec<Operation>) -> Result<Vec<Operation>> {
        let mut new: Vec<Operation> = Vec::with_capacity(old.len());
        for op in old {
            let merged = match (new.last(), &op) {
                (Some(Operation::Satin(a)), Operation::Satin(b)) if a.is_sequential(b) => Some(Operation::Satin(a.add(b))),
                (Some(Operation::Run(a)), Operation::Run(b)) if a.is_sequential(b)? => Some(Operation::Run(a.add(b)?)),
                _ => None,
            };
            match merged {
                Some(m) => *new.last_mut().ok_or_else(|| Error::Other("empty operation list".into()))? = m,
                None => new.push(op),
            }
        }
        Ok(new)
    }

    /// `operations_to_elements_and_trims`: the new elements, and the indices
    /// of those after which a jump would show.
    fn operations_to_elements_and_trims(&self, operations: &[Operation]) -> Result<(Vec<Routed>, HashSet<usize>)> {
        let mut routed: Vec<Routed> = Vec::new();
        let mut trims = HashSet::new();
        for op in operations {
            match op {
                Operation::Satin(s) => {
                    if let Some(obj) = self.satin_to_element(s)? {
                        routed.push(Routed { obj, source: s.elem, satin: true, trim_after: false });
                    }
                }
                Operation::Run(r) => {
                    if r.path.len() >= 2 {
                        routed.push(Routed { obj: self.running_stitch_to_element(r), source: r.elem, satin: false, trim_after: false });
                    }
                }
                Operation::Jump { start, end, from, to } => {
                    if !routed.is_empty() && self.opts.trim && self.should_trim(*start, *end, *from, *to)? {
                        trims.insert(routed.len() - 1);
                    }
                }
            }
        }
        Ok((routed, trims))
    }

    /// `JumpStitch.should_trim`: the jump shows for more than 1 mm outside
    /// the elements it joins.
    fn should_trim(&self, start: Point, end: Point, from: Option<usize>, to: Option<usize>) -> Result<bool> {
        let mut jump: Geometry = kernel::line_string(&[start, end])?;
        for elem in [from, to].into_iter().flatten() {
            if let Some(shape) = self.shape(elem)? {
                jump = jump.difference(&shape)?;
            }
        }
        Ok(jump.length()? > PIXELS_PER_MM)
    }

    fn shape(&self, elem: usize) -> Result<Option<Geometry>> {
        let input = &self.inputs[elem];
        match &input.satin {
            Some(s) if s.geom.line_string_rails.len() == 2 => Ok(Some(kernel::multi_line_string(&s.geom.line_string_rails)?)),
            Some(_) => Ok(None),
            None => stroke::shape(&input.el),
        }
    }

    /// `SatinSegment.to_satin`.
    fn satin_to_element(&self, seg: &SatinSegment) -> Result<Option<SourceObject>> {
        let Some(original) = &self.inputs[seg.elem].satin else {
            return Ok(None);
        };
        // get cut points before actually cutting the satin to avoid rounding
        // errors which may produce gaps in between the satins
        let start_cut = if seg.start > 0.0 { Some(original.find_cut_points(seg.start)) } else { None };
        let end_cut = if seg.end < 1.0 { Some(original.find_cut_points(seg.end)) } else { None };
        let mut owned: Option<Satin> = None;
        if let Some(cp) = start_cut {
            let Some(cp) = cp else { return Ok(None) };
            let [_, after] = original.split(cp, self.metadata)?;
            match after {
                Some(s) => owned = Some(s),
                None => return Ok(None),
            }
        }
        if let Some(cp) = end_cut {
            let Some(cp) = cp else { return Ok(None) };
            let [before, _] = owned.as_ref().unwrap_or(original).split(cp, self.metadata)?;
            match before {
                Some(s) => owned = Some(s),
                None => return Ok(None),
            }
        }
        let reversed;
        let satin = owned.as_ref().unwrap_or(original);
        let satin = if seg.reverse {
            match satin.reverse(self.metadata)? {
                Some(s) => {
                    reversed = s;
                    &reversed
                }
                None => return Ok(None),
            }
        } else {
            satin
        };
        let mut satin = satin.rewritten(self.metadata)?;
        ensure_even_repeats(&mut satin.obj);
        Ok(Some(satin.obj))
    }

    /// `RunningStitch.to_element`: a dashed stroke (running stitch) in the
    /// original's colour, with its running stitch length.
    fn running_stitch_to_element(&self, run: &RunningStitch) -> SourceObject {
        let input = &self.inputs[run.elem].el;
        let original = input.obj;
        // ours: a filled-shape satin's thread is its fill colour
        let thread = if input.kind == ElementKind::ShapeSatin { original.fill.clone() } else { original.stroke.clone() };
        let length = ["running_stitch_length_mm", "center_walk_underlay_stitch_length_mm", "contour_underlay_stitch_length_mm"]
            .iter()
            .find_map(|name| original.params.get(*name).filter(|v| !v.is_empty()).cloned());
        let mut params = std::collections::BTreeMap::new();
        if let Some(length) = length {
            params.insert("running_stitch_length_mm".to_string(), length);
        }
        for name in ["min_jump_stitch_length_mm", "bean_stitch_repeats"] {
            if let Some(v) = original.params.get(name) {
                params.insert(name.to_string(), v.clone());
            }
        }
        // (`name_elements`: Ink/Stitch's mark for running stitch it routed under satins)
        params.insert("path_type".to_string(), "satin-underpath".to_string());
        SourceObject {
            id: original.id.clone(),
            label: original.label.clone(),
            path: vec![polyline_subpath(&round_points(&run.path))],
            fill: None,
            stroke: thread,
            stroke_width: original.stroke_width,
            stroke_dashed: true,
            params,
            transform: original.transform,
            ..Default::default()
        }
    }
}

/// `_insert_smallest_jump`: the shortest jump from a node of one element to a
/// node of the other, in that direction; false if either has no nodes.
fn insert_smallest_jump(graph: &mut Graph, nodes1: &[NodeId], nodes2: &[NodeId]) -> bool {
    let mut best: Option<(NodeId, NodeId, f64)> = None;
    for &a in nodes1 {
        for &b in nodes2 {
            let d = graph.nodes[a].point.distance(graph.nodes[b].point);
            if best.is_none_or(|(_, _, bd)| d < bd) {
                best = Some((a, b, d));
            }
        }
    }
    match best {
        Some((a, b, _)) => {
            graph.add_edge(a, b, &EdgeData { jump: true, ..Default::default() });
            true
        }
        None => false,
    }
}

/// `_insert_jump`: a jump both ways between two points (made nodes if new).
fn insert_jump(graph: &mut Graph, p1: Point, p2: Point) {
    let a = graph.add_node(p1, None);
    let b = graph.add_node(p2, None);
    let jump = EdgeData { jump: true, ..Default::default() };
    graph.add_edge(a, b, &jump);
    graph.add_edge(b, a, &jump);
}

/// `_ensure_even_repeats`: an odd number of centre walk repeats would leave
/// the needle at the wrong end.
fn ensure_even_repeats(obj: &mut SourceObject) {
    let repeats = obj.get_int_param("center_walk_underlay_repeats", Some(2)).unwrap_or(2);
    if repeats % 2 == 1 {
        obj.params.insert("center_walk_underlay_repeats".into(), (repeats - 1).max(2).to_string());
    }
}

/// `add_trims`: trims after the given elements and at the end; a running
/// stitch right after a trim is not needed.
fn add_trims(routed: Vec<Routed>, trims: &HashSet<usize>) -> Vec<Routed> {
    let n = routed.len();
    let mut out: Vec<Routed> = Vec::with_capacity(n);
    let mut just_trimmed = false;
    let mut just_removed = false;
    for (i, mut r) in routed.into_iter().enumerate() {
        if just_trimmed && !r.satin {
            just_removed = true;
            continue;
        }
        if trims.contains(&i) {
            r.trim_after = true;
            just_trimmed = true;
        } else {
            just_trimmed = false;
        }
        out.push(r);
        just_removed = false;
    }
    // trim at the end, too
    if n > 0 && !trims.contains(&(n - 1)) && !just_removed {
        if let Some(last) = out.last_mut() {
            last.trim_after = true;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_round_goes_to_even() {
        for (x, want) in [(0.5, 0.0), (1.5, 2.0), (2.5, 2.0), (3.5, 4.0), (2.4, 2.0), (2.6, 3.0), (7.0, 7.0)] {
            assert_eq!(py_round(x), want, "{x}");
        }
    }

    #[test]
    fn node_names_round_small_numbers_like_geos() {
        // POINT (0.1234567890123457 0) for 0.12345678901234568
        assert_eq!(node_key(Point::new(0.12345678901234568, 0.0)), node_key(Point::new(0.1234567890123457, 0.0)));
        assert_ne!(node_key(Point::new(1234.5678901234567, 0.0)), node_key(Point::new(1234.567890123457, 0.0)));
        assert_eq!(node_key(Point::new(-0.0, 1.0)), node_key(Point::new(0.0, 1.0)));
    }

    #[test]
    fn dfs_labels_match_networkx() {
        // a triangle a-b-c with a tail c-d, from a
        let mut g = Graph::new(false);
        let n: Vec<NodeId> = (0..4).map(|i| g.add_node(Point::new(i as f64, 0.0), None)).collect();
        for (u, v) in [(0, 1), (1, 2), (2, 0), (2, 3)] {
            g.add_edge(n[u], n[v], &EdgeData { jump: true, ..Default::default() });
        }
        let labels: Vec<(usize, usize, Label)> = g.dfs_labeled_edges(n[0]);
        use Label::*;
        // networkx 3.x: list(nx.dfs_labeled_edges(G, 0))
        assert_eq!(
            labels,
            vec![
                (0, 0, Forward),
                (0, 1, Forward),
                (1, 0, Nontree),
                (1, 2, Forward),
                (2, 1, Nontree),
                (2, 0, Nontree),
                (2, 3, Forward),
                (3, 2, Nontree),
                (2, 3, Reverse),
                (1, 2, Reverse),
                (0, 1, Reverse),
                (0, 2, Nontree),
                (0, 0, Reverse)
            ]
        );
    }
}
