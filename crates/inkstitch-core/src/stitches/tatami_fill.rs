//! Tatami (auto) fill: rows of stitches joined by travel stitches hidden under
//! later rows (port of `lib/stitches/tatami_fill.py` from Ink/Stitch v3.3.0,
//! GPL-3.0-or-later).
//!
//! The grating segments plus the shape's outline form a graph that has an
//! Eulerian circuit; a Hierholzer walk that prefers segments gives the
//! back-and-forth row order, and travel between rows runs through a second
//! graph laid over the shape's interior. networkx's iteration order decides
//! many ties, so the graphs use [`super::graph::MultiGraph`], which mirrors it.

use super::fill::{intersect_region_with_grating, stitch_row, Segment};
use super::graph::{Attrs, Key, Kind, MultiGraph, NodeId};
use crate::error::{Error, Result};
use crate::geom::{Point, PIXELS_PER_MM};
use crate::kernel::{self, Geom, Geometry};
use crate::plan::{Stitch, Tags};
use crate::stitches::running_stitch::even_running_stitch;
use crate::utils::clamp_path::clamp_path_to_polygon;
use crate::utils::geometry::{ensure_multi_line_string, ensure_polygon, offset_points};
use crate::utils::prng::join_args;
use crate::utils::smoothing::smooth_path;
use geos::Precision;
use std::collections::HashMap;
use std::f64::consts::PI;

/// Parameters of `tatami_fill(...)`, with the Python defaults in `Default`.
#[derive(Clone, Debug)]
pub struct TatamiParams {
    pub angle: f64,
    pub row_spacing: f64,
    pub end_row_spacing: Option<f64>,
    pub max_stitch_length: f64,
    pub running_stitch_length: f64,
    pub running_stitch_tolerance: f64,
    pub staggers: f64,
    pub skip_last: bool,
    pub starting_point: Option<Point>,
    pub ending_point: Option<Point>,
    pub underpath: bool,
    pub gap_fill_rows: i64,
    pub enable_random_stitch_length: bool,
    pub random_sigma: f64,
    pub random_seed: String,
    pub pull_compensation_px: (f64, f64),
    pub pull_compensation_percent: (f64, f64),
}

impl Default for TatamiParams {
    fn default() -> Self {
        TatamiParams {
            angle: 0.0,
            row_spacing: 0.25 * PIXELS_PER_MM,
            end_row_spacing: None,
            max_stitch_length: 3.0 * PIXELS_PER_MM,
            running_stitch_length: 1.5 * PIXELS_PER_MM,
            running_stitch_tolerance: 0.2 * PIXELS_PER_MM,
            staggers: 4.0,
            skip_last: false,
            starting_point: None,
            ending_point: None,
            underpath: true,
            gap_fill_rows: 0,
            enable_random_stitch_length: false,
            random_sigma: 0.0,
            random_seed: String::new(),
            pull_compensation_px: (0.0, 0.0),
            pull_compensation_percent: (0.0, 0.0),
        }
    }
}

// ---------------------------------------------------------------------------
// graph data

#[derive(Clone, Debug, Default)]
pub struct NodeData {
    pub outline: Option<u32>,
    pub projection: Option<f64>,
}

impl Attrs for NodeData {
    fn update(&mut self, o: &Self) {
        if o.outline.is_some() {
            self.outline = o.outline;
        }
        if o.projection.is_some() {
            self.projection = o.projection;
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct EdgeData {
    pub outline: Option<u32>,
    pub index: Option<u32>,
    pub weight: Option<f64>,
    /// Index into [`Graphs::segments`] (`geometry` + `underpath_edges`).
    pub segment: Option<u32>,
}

impl Attrs for EdgeData {
    fn update(&mut self, o: &Self) {
        if o.outline.is_some() {
            self.outline = o.outline;
        }
        if o.index.is_some() {
            self.index = o.index;
        }
        if o.weight.is_some() {
            self.weight = o.weight;
        }
        if o.segment.is_some() {
            self.segment = o.segment;
        }
    }
}

pub type FillGraph = MultiGraph<NodeData, EdgeData>;

/// The `geometry` and `underpath_edges` of a segment edge. Python shares
/// these lists between copies of the edge's data dict; an index does too.
#[derive(Clone, Debug, Default)]
pub struct SegmentInfo {
    pub geometry: Vec<Point>,
    pub underpath_edges: Vec<(Point, Point)>,
}

/// `PathEdge(nodes, key)`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PathEdge {
    pub a: Point,
    pub b: Point,
    pub key: Key,
}

impl PathEdge {
    fn new(a: Point, b: Point, key: Key) -> Self {
        PathEdge { a, b, key }
    }
    pub fn is_outline(&self) -> bool {
        self.key.is_outline()
    }
    pub fn is_segment(&self) -> bool {
        self.key.is_segment()
    }
}

pub(crate) const SEGMENT: Key = Key::Named(Kind::Segment);
const OUTLINE: Key = Key::Named(Kind::Outline);
const EXTRA: Key = Key::Named(Kind::Extra);
const INITIAL: Key = Key::Named(Kind::Initial);
const TRAVEL: Key = Key::Named(Kind::Travel);
const COLLAPSED: Key = Key::Named(Kind::Collapsed);

/// The shape's outlines (`ensure_multi_line_string(shape.boundary).geoms`)
/// with the GEOS operations the graph code needs.
pub(crate) struct Outlines {
    lines: Vec<Geometry>,
}

impl Outlines {
    pub(crate) fn new(shape: &Geometry) -> Result<Self> {
        let boundary = shape.boundary()?;
        let mls = ensure_multi_line_string(&boundary, 0.0)?;
        let lines = kernel::parts(&mls)?;
        Ok(Outlines { lines })
    }

    /// `which_outline(shape, coords)`
    fn which(&self, p: Point) -> Result<u32> {
        if self.lines.len() <= 1 {
            return Ok(0);
        }
        let point = kernel::point(p)?;
        let mut best = 0u32;
        let mut best_d = f64::INFINITY;
        for (i, line) in self.lines.iter().enumerate() {
            let d = line.distance(&point)?;
            if d < best_d {
                best_d = d;
                best = i as u32;
            }
        }
        Ok(best)
    }

    /// `project(shape, coords, outline_index)`
    fn project(&self, p: Point, outline: u32) -> Result<f64> {
        let point = kernel::point(p)?;
        Ok(self.lines[outline as usize].project(&point)?)
    }

    fn interpolate(&self, outline: u32, d: f64) -> Result<Point> {
        Ok(kernel::point_coords(&self.lines[outline as usize].interpolate(d)?)?)
    }
}

// ---------------------------------------------------------------------------

/// `tatami_fill(shape, angle, row_spacing, ...)`.
pub fn tatami_fill(shape: &Geometry, params: &TatamiParams) -> Result<Vec<Stitch>> {
    let p = params;
    let has_pull_compensation = p.pull_compensation_px != (0.0, 0.0) || p.pull_compensation_percent != (0.0, 0.0);
    let adjusted;
    let shape = if has_pull_compensation {
        let spacing = p.row_spacing.min(p.end_row_spacing.filter(|&e| e != 0.0).unwrap_or(p.row_spacing));
        adjusted = adjust_shape_for_pull_compensation(shape, p.angle, spacing, p.pull_compensation_px, p.pull_compensation_percent)?;
        &adjusted
    } else {
        shape
    };

    let rows = intersect_region_with_grating(shape, p.angle, p.row_spacing, p.end_row_spacing, false)?;
    if rows.is_empty() {
        return fallback(shape, p.running_stitch_length, p.running_stitch_tolerance);
    }
    let segments: Vec<Segment> = rows.into_iter().flatten().collect();
    let outlines = Outlines::new(shape)?;
    let mut infos: Vec<SegmentInfo> = Vec::new();
    let mut fill_graph = build_fill_stitch_graph(&outlines, &segments, p.starting_point, p.ending_point, &mut infos)?;

    if fill_graph.has_no_edges() {
        return fallback(shape, p.running_stitch_length, p.running_stitch_tolerance);
    }

    graph_make_valid(&mut fill_graph)?;

    let mut travel_graph = build_travel_graph(&fill_graph, shape, &outlines, p.angle, p.underpath, &mut infos)?;
    if travel_graph.is_empty() {
        return fallback(shape, p.running_stitch_length, p.running_stitch_tolerance);
    }

    let path = find_stitch_path(&fill_graph, &travel_graph, p.starting_point, p.ending_point, p.underpath)?;
    let path = fill_gaps(path, round_to_multiple_of_2(p.gap_fill_rows));
    path_to_stitches(shape, path, &mut travel_graph, &fill_graph, &infos, p)
}

fn round_to_multiple_of_2(number: i64) -> i64 {
    // Python: number % 2 == 1 (false for negative odd numbers)
    if number.rem_euclid(2) == 1 {
        number + 1
    } else {
        number
    }
}

fn adjust_shape_for_pull_compensation(shape: &Geometry, angle: f64, row_spacing: f64, px: (f64, f64), percent: (f64, f64)) -> Result<Geometry> {
    let rows = intersect_region_with_grating(shape, angle, row_spacing, None, false)?;
    if rows.is_empty() {
        return Ok(Geom::clone(shape)?);
    }
    let buffer_amount = row_spacing / 2.0 + 0.01;
    let mut buffered = Vec::new();
    for segment in rows.into_iter().flatten() {
        // (start, end) = segment: Python unpacks the first two coordinates.
        let (start, end) = (segment[0], segment[1]);
        let (new_start, new_end) = offset_points(start, end, px, percent);
        buffered.push(kernel::line_string(&[new_start, new_end])?.buffer(buffer_amount, 16)?);
    }
    let union = Geometry::create_geometry_collection(buffered)?.unary_union()?;
    let polygon = ensure_polygon(&union)?;
    if polygon.is_empty()? {
        return Ok(polygon);
    }
    let (ext, holes) = kernel::polygon_rings(&polygon)?;
    let exterior = smooth_path(&ext, 0.2, 5)?;
    let min_hole_area = row_spacing * row_spacing;
    let mut interiors = Vec::new();
    for hole in holes {
        if kernel::polygon(&hole, &[])?.area()? > min_hole_area {
            interiors.push(smooth_path(&hole, 1.0, 5)?);
        }
    }
    let shape = kernel::polygon(&exterior, &interiors)?.make_valid()?;
    Ok(ensure_polygon(&shape)?)
}

/// `build_fill_stitch_graph(shape, segments, starting_point, ending_point)`.
pub(crate) fn build_fill_stitch_graph(
    outlines: &Outlines,
    segments: &[Segment],
    starting_point: Option<Point>,
    ending_point: Option<Point>,
    infos: &mut Vec<SegmentInfo>,
) -> Result<FillGraph> {
    build_graph(outlines, segments, starting_point, ending_point, infos, false)
}

/// Ours, for rows that do not come in pairs across the shape (the relief
/// fill): as [`build_fill_stitch_graph`], but the outline edges are doubled
/// only between the nodes that need it ([`pair_odd_nodes_along_outlines`]),
/// so that `graph_make_valid` has little or nothing left to do. Its
/// `eulerize` counts edges, not length, and would rather sew a long row twice
/// than travel along the outline.
pub(crate) fn build_fill_stitch_graph_paired(
    outlines: &Outlines,
    segments: &[Segment],
    starting_point: Option<Point>,
    ending_point: Option<Point>,
    infos: &mut Vec<SegmentInfo>,
) -> Result<FillGraph> {
    build_graph(outlines, segments, starting_point, ending_point, infos, true)
}

fn build_graph(
    outlines: &Outlines,
    segments: &[Segment],
    starting_point: Option<Point>,
    ending_point: Option<Point>,
    infos: &mut Vec<SegmentInfo>,
    paired: bool,
) -> Result<FillGraph> {
    let mut graph = FillGraph::new();
    for segment in segments {
        let id = infos.len() as u32;
        infos.push(SegmentInfo { geometry: segment.clone(), underpath_edges: Vec::new() });
        graph.add_edge(segment[0], segment[segment.len() - 1], SEGMENT, &EdgeData { segment: Some(id), ..Default::default() });
    }
    let nodes: Vec<NodeId> = graph.nodes().collect();
    tag_nodes_with_outline_and_projection(&mut graph, outlines, &nodes)?;
    add_edges_between_outline_nodes(&mut graph, !paired);
    if paired {
        pair_odd_nodes_along_outlines(&mut graph, outlines)?;
    }

    if let Some(sp) = starting_point {
        insert_node(&mut graph, outlines, sp, infos)?;
    }
    if let Some(ep) = ending_point {
        insert_node(&mut graph, outlines, ep, infos)?;
    }
    Ok(graph)
}

fn insert_node(graph: &mut FillGraph, outlines: &Outlines, point: Point, infos: &mut Vec<SegmentInfo>) -> Result<()> {
    let outline = outlines.which(point)?;
    let projection = outlines.project(point, outline)?;
    let node = outlines.interpolate(outline, projection)?;
    let projected_point = kernel::point(node)?;

    let mut edges: Vec<(NodeId, NodeId, EdgeData)> = graph
        .edges()
        .into_iter()
        .filter(|(_, _, key, data)| *key == OUTLINE && data.outline == Some(outline))
        .map(|(u, v, _, d)| (u, v, d.clone()))
        .collect();

    let nearest = |graph: &FillGraph, edges: &[(NodeId, NodeId, EdgeData)]| -> Result<Option<usize>> {
        let mut best: Option<(usize, f64)> = None;
        for (i, (u, v, _)) in edges.iter().enumerate() {
            let d = kernel::line_string(&[graph.point(*u), graph.point(*v)])?.distance(&projected_point)?;
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some((i, d));
            }
        }
        Ok(best.map(|b| b.0))
    };

    if !edges.is_empty() {
        let Some(i) = nearest(graph, &edges)? else {
            return Ok(());
        };
        let (u, v, data) = edges.swap_remove(i);
        let (pu, pv) = (graph.point(u), graph.point(v));
        graph.remove_edge(u, v, OUTLINE);
        graph.add_edge(pu, node, OUTLINE, &data);
        graph.add_edge(node, pv, OUTLINE, &data);
    } else {
        // The node lies on an outline which has no intersection with any segment.
        for (u, v, key, data) in graph.edges() {
            if key == OUTLINE {
                edges.push((u, v, data.clone()));
            }
        }
        let Some(i) = nearest(graph, &edges)? else {
            return Err(Error::Other("tatami fill: no outline edge to connect the start/end point to".into()));
        };
        let (u, v) = (edges[i].0, edges[i].1);
        let (pu, pv) = (graph.point(u), graph.point(v));
        let mut line = vec![pu, node];
        if pu.distance(node) > 10.0 {
            line = kernel::coords(&kernel::line_string(&line)?.densify(10.0)?)?;
        }
        let id1 = infos.len() as u32;
        infos.push(SegmentInfo { geometry: line.clone(), underpath_edges: Vec::new() });
        line.reverse();
        let id2 = infos.len() as u32;
        infos.push(SegmentInfo { geometry: line, underpath_edges: Vec::new() });
        graph.add_edge(pu, node, SEGMENT, &EdgeData { segment: Some(id1), ..Default::default() });
        graph.add_edge(node, pv, SEGMENT, &EdgeData { segment: Some(id2), ..Default::default() });
    }

    let id = graph.node_id(node).expect("node was just added");
    tag_nodes_with_outline_and_projection(graph, outlines, &[id])?;
    Ok(())
}

fn tag_nodes_with_outline_and_projection(graph: &mut FillGraph, outlines: &Outlines, nodes: &[NodeId]) -> Result<()> {
    for &n in nodes {
        let p = graph.point(n);
        let outline = outlines.which(p)?;
        let projection = outlines.project(p, outline)?;
        graph.add_node(p, &NodeData { outline: Some(outline), projection: Some(projection) });
    }
    Ok(())
}

fn add_boundary_travel_nodes(graph: &mut FillGraph, outlines: &Outlines) -> Result<()> {
    for (outline_index, outline) in outlines.lines.iter().enumerate() {
        let coords = kernel::coords(outline)?;
        let mut prev: Option<Point> = None;
        for point in coords {
            if let Some(prev) = prev {
                let length = point.distance(prev);
                if length > 1.0 {
                    let segment = kernel::line_string(&[prev, point])?;
                    for i in 1..(length as i64) {
                        let sub = segment.interpolate(i as f64)?;
                        let subpoint = kernel::point_coords(&sub)?;
                        let projection = outline.project(&sub)?;
                        graph.add_node(subpoint, &NodeData { outline: Some(outline_index as u32), projection: Some(projection) });
                    }
                }
            }
            let projection = outline.project(&kernel::point(point)?)?;
            graph.add_node(point, &NodeData { outline: Some(outline_index as u32), projection: Some(projection) });
            prev = Some(point);
        }
    }
    Ok(())
}

/// `add_edges_between_outline_nodes(graph, duplicate_every_other)`.
fn add_edges_between_outline_nodes(graph: &mut FillGraph, duplicate_every_other: bool) {
    let mut nodes: Vec<(NodeId, u32, f64)> = graph
        .nodes()
        .map(|n| {
            let d = graph.data(n);
            (n, d.outline.unwrap_or(u32::MAX), d.projection.unwrap_or(f64::NAN))
        })
        .collect();
    // stable sort by (outline, projection)
    nodes.sort_by(|a, b| a.1.cmp(&b.1).then(a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal)));

    let mut start = 0;
    while start < nodes.len() {
        let outline = nodes[start].1;
        let mut end = start;
        while end < nodes.len() && nodes[end].1 == outline {
            end += 1;
        }
        let group: Vec<NodeId> = nodes[start..end].iter().map(|n| n.0).collect();
        let n = group.len();
        for i in 0..n {
            let (a, b) = (group[i], group[(i + 1) % n]);
            let data = EdgeData { outline: Some(outline), index: Some(i as u32), ..Default::default() };
            graph.add_edge_ids(a, b, OUTLINE, &data);
            if duplicate_every_other && i % 2 == 0 {
                graph.add_edge_ids(a, b, EXTRA, &data);
            }
        }
        start = end;
    }
}

/// Ours: on each outline, the nodes with an odd number of edges are paired
/// up in turn round the outline, and the outline between each pair is
/// doubled (an `EXTRA` edge), taking whichever of the two ways of pairing
/// them is shorter. On an outline with an odd number of such nodes (rows
/// that run from one outline to another) one is left over, for
/// [`graph_make_valid_by_length`].
fn pair_odd_nodes_along_outlines(graph: &mut FillGraph, outlines: &Outlines) -> Result<()> {
    let mut nodes: Vec<(NodeId, u32, f64)> = graph
        .nodes()
        .map(|n| {
            let d = graph.data(n);
            (n, d.outline.unwrap_or(u32::MAX), d.projection.unwrap_or(f64::NAN))
        })
        .collect();
    // the order add_edges_between_outline_nodes used
    nodes.sort_by(|a, b| a.1.cmp(&b.1).then(a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal)));
    let mut start = 0;
    while start < nodes.len() {
        let outline = nodes[start].1;
        let mut end = start;
        while end < nodes.len() && nodes[end].1 == outline {
            end += 1;
        }
        let group = &nodes[start..end];
        start = end;
        let n = group.len();
        let Some(line) = outlines.lines.get(outline as usize) else { continue };
        if n < 3 {
            continue;
        }
        let total = line.length()?;
        let arc = |i: usize| if i + 1 < n { group[i + 1].2 - group[i].2 } else { total - group[n - 1].2 + group[0].2 };
        let all_odd: Vec<usize> = (0..n).filter(|&i| graph.degree(group[i].0) % 2 == 1).collect();
        if all_odd.len() < 2 {
            continue;
        }
        // the outline edges from node `a` round to node `b`
        let span = |a: usize, b: usize| -> Vec<usize> {
            let mut out = Vec::new();
            let mut i = a;
            while i != b {
                out.push(i);
                i = (i + 1) % n;
            }
            out
        };
        let cost = |edges: &[usize]| edges.iter().map(|&i| arc(i)).sum::<f64>();
        // the two ways round of pairing an even number of odd nodes, the shorter
        let best = |odd: &[usize]| -> Vec<usize> {
            let m = odd.len();
            let first: Vec<usize> = (0..m).step_by(2).flat_map(|k| span(odd[k], odd[k + 1])).collect();
            let second: Vec<usize> = (1..m).step_by(2).flat_map(|k| span(odd[k], odd[(k + 1) % m])).collect();
            if cost(&second) < cost(&first) {
                second
            } else {
                first
            }
        };
        let chosen = if all_odd.len() % 2 == 0 {
            best(&all_odd)
        } else {
            // rows run from here to another outline: one node is left over for
            // graph_make_valid, whichever leaves the shortest pairing
            (0..all_odd.len())
                .map(|skip| {
                    let rest: Vec<usize> = all_odd.iter().enumerate().filter(|&(k, _)| k != skip).map(|(_, &i)| i).collect();
                    best(&rest)
                })
                .min_by(|a, b| cost(a).total_cmp(&cost(b)))
                .unwrap_or_default()
        };
        for i in chosen {
            let data = EdgeData { outline: Some(outline), index: Some(i as u32), ..Default::default() };
            graph.add_edge_ids(group[i].0, group[(i + 1) % n].0, EXTRA, &data);
        }
    }
    Ok(())
}

fn is_eulerian(graph: &FillGraph) -> bool {
    graph.nodes().all(|n| graph.degree(n).is_multiple_of(2)) && graph.is_connected()
}

/// `graph_make_valid(graph)`: make the graph Eulerian with
/// `networkx.eulerize` and copy the duplicated edges back under derived keys.
pub(crate) fn graph_make_valid(graph: &mut FillGraph) -> Result<()> {
    if is_eulerian(graph) {
        return Ok(());
    }
    let newgraph = eulerize(graph)?;
    for (u, v, key, _data) in newgraph.edges() {
        let Key::Int(k) = key else {
            continue;
        };
        let (pu, pv) = (newgraph.point(u), newgraph.point(v));
        let (Some(a), Some(b)) = (graph.node_id(pu), graph.node_id(pv)) else {
            continue;
        };
        let Some(kd) = graph.keydict(a, b) else {
            continue;
        };
        let find = |kind: Kind| kd.iter().find(|(kk, _)| *kk == Key::Named(kind)).map(|(_, d)| d.clone());
        let (kind, data) = if let Some(d) = find(Kind::Segment) {
            (Kind::Segment, d)
        } else if let Some(d) = find(Kind::Outline) {
            (Kind::Outline, d)
        } else if let Some(d) = find(Kind::Extra) {
            (Kind::Extra, d)
        } else if let Some(d) = find(Kind::Initial) {
            (Kind::Initial, d)
        } else {
            continue;
        };
        graph.add_edge_ids(a, b, Key::Dup(kind, k), &data);
    }
    Ok(())
}

/// Ours (relief fill): as [`graph_make_valid`], but the odd nodes are paired
/// by the length of the paths between them, not their number of edges: the
/// outline between two nodes counts its length, a row three times its length
/// (it would be sewn again). The duplicated edges are outline rather than
/// row wherever both join the same two nodes.
pub(crate) fn graph_make_valid_by_length(graph: &mut FillGraph, outlines: &Outlines, infos: &[SegmentInfo]) -> Result<()> {
    if is_eulerian(graph) {
        return Ok(());
    }
    if !graph.is_connected() {
        return Err(Error::Other("tatami fill: G is not connected".into()));
    }
    // the length of each outline edge, by (outline, index), as add_edges_between_outline_nodes numbered them
    let mut nodes: Vec<(NodeId, u32, f64)> = graph
        .nodes()
        .map(|n| {
            let d = graph.data(n);
            (n, d.outline.unwrap_or(u32::MAX), d.projection.unwrap_or(f64::NAN))
        })
        .collect();
    nodes.sort_by(|a, b| a.1.cmp(&b.1).then(a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal)));
    let mut arcs: std::collections::HashMap<(u32, u32), f64> = std::collections::HashMap::new();
    let mut start = 0;
    while start < nodes.len() {
        let outline = nodes[start].1;
        let mut end = start;
        while end < nodes.len() && nodes[end].1 == outline {
            end += 1;
        }
        let group = &nodes[start..end];
        start = end;
        let total = match outlines.lines.get(outline as usize) {
            Some(l) => l.length()?,
            None => continue,
        };
        let n = group.len();
        for i in 0..n {
            let a = if i + 1 < n { group[i + 1].2 - group[i].2 } else { total - group[n - 1].2 + group[0].2 };
            arcs.insert((outline, i as u32), a.max(0.0));
        }
    }
    let lengths: Vec<f64> = infos.iter().map(|i| i.geometry.windows(2).map(|w| w[0].distance(w[1])).sum()).collect();
    let weight = |d: &EdgeData| -> f64 {
        if let Some(id) = d.segment {
            return 3.0 * lengths.get(id as usize).copied().unwrap_or(1.0);
        }
        match (d.outline, d.index) {
            (Some(o), Some(i)) => arcs.get(&(o, i)).copied().unwrap_or(1.0),
            _ => 1.0,
        }
    };
    let odd: Vec<NodeId> = graph.nodes().filter(|&n| graph.degree(n) % 2 == 1).collect();
    let mut pairs: Vec<(NodeId, NodeId, Vec<NodeId>, f64)> = Vec::new();
    for i in 0..odd.len() {
        for j in i + 1..odd.len() {
            let path = graph
                .bidirectional_dijkstra(odd[i], odd[j], &weight)
                .ok_or_else(|| Error::Other("tatami fill: no path between odd nodes".into()))?;
            let cost: f64 = path
                .windows(2)
                .map(|w| graph.keydict(w[0], w[1]).map(|kd| kd.iter().map(|(_, d)| weight(d)).fold(f64::INFINITY, f64::min)).unwrap_or(1.0))
                .sum();
            pairs.push((odd[i], odd[j], path, cost));
        }
    }
    // minimum total length among the matchings that pair every node: max weight of (upper - cost)
    let scaled: Vec<i64> = pairs.iter().map(|p| (p.3 * 100.0).round() as i64).collect();
    let upper = scaled.iter().sum::<i64>() + 1;
    let edges: Vec<(NodeId, NodeId, i64)> = pairs.iter().zip(&scaled).map(|(p, c)| (p.1, p.0, upper - c)).collect();
    let matching = super::matching::max_weight_matching(&edges);
    for (m, n) in matching {
        let Some(path) = pairs.iter().find(|p| (p.0 == m && p.1 == n) || (p.0 == n && p.1 == m)).map(|p| p.2.clone()) else {
            continue;
        };
        for w in path.windows(2) {
            let (a, b) = (w[0], w[1]);
            let Some(kd) = graph.keydict(a, b) else { continue };
            // the cheapest edge between the two nodes
            let Some((key, data)) = kd.iter().min_by(|x, y| weight(&x.1).total_cmp(&weight(&y.1))).map(|(k, d)| (*k, d.clone())) else {
                continue;
            };
            let kind = key.kind().unwrap_or(Kind::Outline);
            let k = match graph.new_edge_key(a, b) {
                Key::Int(k) => k,
                _ => 0,
            };
            // a fresh key: Dup keys of one kind between two nodes must differ
            let mut k = k;
            while graph.has_edge_key(a, b, Key::Dup(kind, k)) {
                k += 1;
            }
            graph.add_edge_ids(a, b, Key::Dup(kind, k), &data);
        }
    }
    Ok(())
}

/// `networkx.eulerize(G)` (returns the new MultiGraph, edges added with
/// integer keys).
fn eulerize(graph: &FillGraph) -> Result<FillGraph> {
    if graph.is_empty() {
        return Err(Error::Other("Cannot Eulerize null graph".into()));
    }
    if !graph.is_connected() {
        return Err(Error::Other("tatami fill: G is not connected".into()));
    }
    let odd: Vec<NodeId> = graph.nodes().filter(|&n| graph.degree(n) % 2 == 1).collect();
    let mut g = graph.copy();
    if odd.is_empty() {
        return Ok(g);
    }
    // shortest (unweighted) paths between every pair of odd nodes
    let mut pairs: Vec<(NodeId, NodeId, Vec<NodeId>)> = Vec::new();
    for i in 0..odd.len() {
        for j in i + 1..odd.len() {
            let path = g
                .bidirectional_shortest_path(odd[i], odd[j])
                .ok_or_else(|| Error::Other("tatami fill: no path between odd nodes".into()))?;
            pairs.push((odd[i], odd[j], path));
        }
    }
    let upper = (g.node_count() + 1) as i64;
    let edges: Vec<(NodeId, NodeId, i64)> = pairs.iter().map(|(m, n, p)| (*n, *m, upper - p.len() as i64)).collect();
    let matching = super::matching::max_weight_matching(&edges);
    for (m, n) in matching {
        let path = pairs
            .iter()
            .find(|(a, b, _)| (*a == m && *b == n) || (*a == n && *b == m))
            .map(|(_, _, p)| p.clone())
            .unwrap_or_default();
        for w in path.windows(2) {
            let key = g.new_edge_key(w[0], w[1]);
            g.add_edge_ids(w[0], w[1], key, &EdgeData::default());
        }
    }
    Ok(g)
}

pub(crate) fn fallback(shape: &Geometry, running_stitch_length: f64, running_stitch_tolerance: f64) -> Result<Vec<Stitch>> {
    let boundary = ensure_multi_line_string(&shape.boundary()?, 0.0)?;
    if boundary.get_num_geometries()? == 0 {
        return Ok(Vec::new());
    }
    let outline = kernel::coords(&boundary.get_geometry_n(0)?)?;
    Ok(even_running_stitch(&outline, &[running_stitch_length], running_stitch_tolerance)?.into_iter().map(Stitch::at).collect())
}

/// `build_travel_graph(fill_stitch_graph, shape, fill_stitch_angle, underpath)`.
pub(crate) fn build_travel_graph(fill_graph: &FillGraph, shape: &Geometry, outlines: &Outlines, angle: f64, underpath: bool, infos: &mut [SegmentInfo]) -> Result<FillGraph> {
    let mut graph = FillGraph::new();
    for n in fill_graph.nodes() {
        graph.add_node(fill_graph.point(n), fill_graph.data(n));
    }

    let mut grating = true;
    let mut travel_edges = Vec::new();
    if underpath {
        match build_travel_edges(shape, angle)? {
            None => grating = false,
            Some((boundary_points, edges)) => {
                travel_edges = edges;
                for p in boundary_points {
                    let outline = outlines.which(p)?;
                    let projection = outlines.project(p, outline)?;
                    graph.add_node(p, &NodeData { outline: Some(outline), projection: Some(projection) });
                }
            }
        }
    }
    if !underpath || !grating {
        add_boundary_travel_nodes(&mut graph, outlines)?;
    }
    add_edges_between_outline_nodes(&mut graph, false);
    if underpath && grating {
        process_travel_edges(&mut graph, fill_graph, shape, &travel_edges, infos)?;
    }
    Ok(graph)
}

fn weight_edges_by_length(graph: &mut FillGraph, multiplier: f64) {
    let edges: Vec<(NodeId, NodeId, Key)> = graph.edges().into_iter().map(|(u, v, k, _)| (u, v, k)).collect();
    for (u, v, k) in edges {
        let w = multiplier * graph.point(u).distance(graph.point(v));
        if let Some(d) = graph.edge_data_mut(u, v, k) {
            d.weight = Some(w);
        }
    }
}

fn process_travel_edges(graph: &mut FillGraph, fill_graph: &FillGraph, shape: &Geometry, travel_edges: &[Vec<Point>], infos: &mut [SegmentInfo]) -> Result<()> {
    weight_edges_by_length(graph, 3.0);

    // get_segments(fill_stitch_graph): the geometries of all segment edges
    struct Seg {
        geom: Geometry,
        bbox: (f64, f64, f64, f64),
        start: Point,
        end: Point,
    }
    let mut segs = Vec::new();
    for (_, _, key, data) in fill_graph.edges() {
        if !key.is_segment() {
            continue;
        }
        let Some(id) = data.segment else { continue };
        let geometry = &infos[id as usize].geometry;
        if geometry.len() < 2 {
            continue;
        }
        let geom = kernel::line_string(geometry)?;
        let bbox = kernel::bounds(&geom)?;
        segs.push(Seg { geom, bbox, start: geometry[0], end: geometry[geometry.len() - 1] });
    }

    let outline = shape.boundary()?.simplify(0.5 * PIXELS_PER_MM)?.set_precision(0.000001, Precision::ValidOutput)?;

    for coords in travel_edges {
        if coords.len() < 2 {
            continue;
        }
        let p1 = coords[0];
        let p2 = coords[coords.len() - 1];
        let ls = kernel::line_string(coords)?;
        let (minx, miny, maxx, maxy) = kernel::bounds(&ls)?;
        let prepared = ls.to_prepared_geom()?;
        for seg in &segs {
            let (sx0, sy0, sx1, sy1) = seg.bbox;
            if sx0 > maxx || sx1 < minx || sy0 > maxy || sy1 < miny {
                continue;
            }
            if prepared.crosses(&seg.geom)? {
                let (Some(a), Some(b)) = (fill_graph.node_id(seg.start), fill_graph.node_id(seg.end)) else {
                    continue;
                };
                if let Some(id) = fill_graph.edge_data(a, b, SEGMENT).and_then(|d| d.segment) {
                    infos[id as usize].underpath_edges.push((p1, p2));
                }
            }
        }

        let mut weight = p1.distance(p2);
        weight /= ls.distance(&outline)? + 0.1;
        graph.add_edge(p1, p2, TRAVEL, &EdgeData { weight: Some(weight), ..Default::default() });
    }
    Ok(())
}

fn travel_grating(shape: &Geometry, angle: f64, row_spacing: f64) -> Result<Vec<Segment>> {
    let rows = intersect_region_with_grating(shape, angle, row_spacing, None, false)?;
    Ok(rows.into_iter().flatten().collect())
}

/// `build_travel_edges(shape, fill_angle)`: (boundary points, travel edges),
/// or None for `NoGratingsError`.
#[allow(clippy::type_complexity)]
fn build_travel_edges(shape: &Geometry, fill_angle: f64) -> Result<Option<(Vec<Point>, Vec<Vec<Point>>)>> {
    let scale = if shape.area()? < 10000.0 { 0.5 } else { 1.0 };
    let g1 = travel_grating(shape, fill_angle + PI / 4.0, scale * 2.0 * PIXELS_PER_MM)?;
    let g2 = travel_grating(shape, fill_angle - PI / 4.0, scale * 2.0 * PIXELS_PER_MM)?;
    let g3 = travel_grating(shape, fill_angle - PI / 2.0, scale * 2f64.sqrt() * PIXELS_PER_MM)?;

    let endpoints: Vec<Point> = g1.iter().chain(&g2).chain(&g3).flatten().copied().collect();

    if g1.is_empty() || g2.is_empty() {
        return Ok(None);
    }
    let mls = |g: &[Segment]| -> Result<Geometry> {
        if g.is_empty() {
            Ok(Geometry::create_empty_collection(geos::GeometryTypes::MultiLineString)?)
        } else {
            Ok(kernel::multi_line_string(g)?)
        }
    };
    let grating1 = mls(&g1)?;
    let grating2 = mls(&g2)?;
    let grating3 = mls(&g3)?;

    let diagonal_edges = ensure_multi_line_string(&grating1.sym_difference(&grating2)?, 0.0)?;
    let vertical_edges = ensure_multi_line_string(&grating3.difference(&grating1)?.snap(&diagonal_edges, 0.005)?, 0.0)?;

    let mut edges = kernel::line_strings(&diagonal_edges)?;
    edges.extend(kernel::line_strings(&vertical_edges)?);
    Ok(Some((endpoints, edges)))
}

fn nearest_node(points: impl Iterator<Item = Point>, point: Point) -> Option<Point> {
    let mut best: Option<(Point, f64)> = None;
    for p in points {
        let d = p.distance(point);
        if best.is_none_or(|(_, bd)| d < bd) {
            best = Some((p, d));
        }
    }
    best.map(|b| b.0)
}

/// `find_stitch_path(graph, travel_graph, starting_point, ending_point, underpath)`.
pub(crate) fn find_stitch_path(
    fill_graph: &FillGraph,
    travel_graph: &FillGraph,
    starting_point: Option<Point>,
    ending_point: Option<Point>,
    underpath: bool,
) -> Result<Vec<PathEdge>> {
    let mut graph = fill_graph.copy();

    let starting_point = match starting_point {
        Some(p) => p,
        None => graph.point(0),
    };
    let starting_node = nearest_node(graph.points().iter().copied(), starting_point).ok_or_else(|| Error::Other("empty fill graph".into()))?;
    let (ending_point, ending_node) = match ending_point {
        Some(ep) => (ep, nearest_node(graph.points().iter().copied(), ep).unwrap_or(starting_node)),
        None => (starting_point, starting_node),
    };

    let mut path: Vec<PathEdge> = Vec::new();
    let end_id = graph.node_id(ending_node).expect("node of graph");
    let mut vertex_stack: Vec<(NodeId, Option<Key>)> = vec![(end_id, None)];
    let mut last: Option<(NodeId, Option<Key>)> = None;

    let first_outline = |n: Point| -> Option<u32> {
        let id = travel_graph.node_id(n)?;
        let (_, kd) = travel_graph.neighbors(id).next()?;
        kd.iter().find(|(k, _)| *k == OUTLINE).and_then(|(_, d)| d.outline)
    };
    let outline_start = first_outline(starting_node);
    let outline_end = first_outline(ending_node);

    while let Some(&(current, current_key)) = vertex_stack.last() {
        if graph.degree(current) == 0 {
            if let Some((lv, lk)) = last {
                path.push(PathEdge::new(graph.point(lv), graph.point(current), lk.unwrap_or(SEGMENT)));
            }
            last = Some((current, current_key));
            vertex_stack.pop();
        } else {
            let (next_vertex, next_key) = pick_edge(&graph.edges_of(current));
            vertex_stack.push((next_vertex, Some(next_key)));
            graph.remove_edge(current, next_vertex, next_key);
        }
    }

    if underpath || outline_start == outline_end {
        if starting_node != ending_node {
            path.insert(0, PathEdge::new(starting_node, ending_node, INITIAL));
        }
    } else {
        let composed = fill_graph.copy().compose(travel_graph);
        let (Some(s), Some(e)) = (composed.node_id(starting_node), composed.node_id(ending_node)) else {
            return Err(Error::Other("tatami fill: start/end node missing".into()));
        };
        let start_path = composed
            .bidirectional_dijkstra(s, e, |d| d.weight.unwrap_or(1.0))
            .ok_or_else(|| Error::Other("tatami fill: no path between start and end".into()))?;
        for (i, w) in start_path.windows(2).enumerate() {
            let has_segment = composed.keydict(w[0], w[1]).is_some_and(|kd| kd.iter().any(|(k, _)| *k == SEGMENT));
            let key = if has_segment { Key::Start(Kind::Segment, i as u32) } else { Key::Start(Kind::Outline, i as u32) };
            path.insert(i, PathEdge::new(composed.point(w[0]), composed.point(w[1]), key));
        }
    }

    let real_start = nearest_node(travel_graph.points().iter().copied(), starting_point).unwrap_or(starting_node);
    path.insert(0, PathEdge::new(real_start, starting_node, OUTLINE));

    let outline_nodes = travel_graph.nodes().filter(|&n| travel_graph.data(n).outline.is_some()).map(|n| travel_graph.point(n));
    let real_end = nearest_node(outline_nodes, ending_point).unwrap_or(ending_node);
    path.push(PathEdge::new(ending_node, real_end, OUTLINE));

    Ok(path)
}

/// `pick_edge(edges)`: the first edge keyed exactly "segment", else the first.
fn pick_edge(edges: &[(NodeId, Key)]) -> (NodeId, Key) {
    edges.iter().find(|(_, k)| *k == SEGMENT).copied().unwrap_or(edges[0])
}

/// `fill_gaps(path, num_rows)`.
fn fill_gaps(path: Vec<PathEdge>, num_rows: i64) -> Vec<PathEdge> {
    if num_rows <= 0 {
        return path;
    }
    let path = remove_loops(path);
    if path.len() < 3 {
        return path;
    }
    let mut new_path: Vec<PathEdge> = Vec::new();
    let mut last_edge: Option<PathEdge> = None;
    let mut rows_in_section = 0;
    for edge in path {
        if let Some(last) = last_edge {
            if edge.is_segment() && last.is_outline() {
                rows_in_section += 1;
            }
            if edge.is_outline() && last.is_outline() {
                if rows_in_section > 3 {
                    if let Some(next_edge) = new_path.pop() {
                        fill_gap(&mut new_path, num_rows);
                        new_path.push(next_edge);
                    }
                }
                rows_in_section = 0;
            }
        }
        last_edge = Some(edge);
        new_path.push(edge);
    }
    new_path
}

fn remove_loops(path: Vec<PathEdge>) -> Vec<PathEdge> {
    if path.len() < 2 {
        return path;
    }
    let mut new_path: Vec<PathEdge> = Vec::new();
    let mut seen_nodes: HashMap<(u64, u64), usize> = HashMap::new();
    let key = |p: Point| ((p.x + 0.0).to_bits(), (p.y + 0.0).to_bits());
    for edge in path {
        if edge.is_segment() {
            new_path.push(edge);
            seen_nodes.clear();
            continue;
        }
        if let Some(&idx) = seen_nodes.get(&key(edge.b)) {
            new_path.truncate(idx);
            seen_nodes.clear();
            continue;
        }
        new_path.push(edge);
        seen_nodes.insert(key(edge.b), new_path.len());
    }
    new_path
}

fn fill_gap(path: &mut Vec<PathEdge>, num_rows: i64) {
    let n = path.len();
    if n < 3 {
        return;
    }
    let original_end = path[n - 1].b;
    let mut last_row = (path[n - 1].a, path[n - 1].b);
    let penultimate_row = (path[n - 3].a, path[n - 3].b);
    let last_row_direction = (last_row.1 - last_row.0).unit_py();

    let mut offset_direction = last_row_direction.rotate_left();
    if (last_row.1 - penultimate_row.0).dot(offset_direction) < 0.0 {
        offset_direction = offset_direction * -1.0;
    }
    let spacing = (last_row.1 - penultimate_row.0).dot(offset_direction);
    let offset = offset_direction * spacing;

    for _ in 0..num_rows {
        let (mut end, mut start) = last_row;
        start += offset;
        end += offset;
        path.push(PathEdge::new(last_row.1, start, SEGMENT));
        path.push(PathEdge::new(start, end, SEGMENT));
        last_row = (start, end);
    }
    path.push(PathEdge::new(last_row.1, original_end, SEGMENT));
}

/// `collapse_sequential_outline_edges(path, graph)`.
pub(crate) fn collapse_sequential_outline_edges(path: &[PathEdge], graph: &FillGraph) -> Vec<PathEdge> {
    let mut start_of_run: Option<Point> = None;
    let mut new_path = Vec::new();
    for edge in path {
        if edge.is_segment() {
            if let Some(sor) = start_of_run {
                let neighbours = match (graph.node_id(sor), graph.node_id(edge.a)) {
                    (Some(a), Some(b)) => graph.has_edge(a, b),
                    _ => false,
                };
                new_path.push(PathEdge::new(sor, edge.a, if neighbours { OUTLINE } else { COLLAPSED }));
                start_of_run = None;
            }
            new_path.push(*edge);
        } else if start_of_run.is_none() {
            start_of_run = Some(edge.a);
        }
    }
    if let (Some(sor), Some(last)) = (start_of_run, path.last()) {
        if sor != last.b {
            new_path.push(PathEdge::new(sor, last.b, COLLAPSED));
        }
    }
    new_path
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn travel(
    shape: &Geometry,
    travel_graph: &FillGraph,
    edge: &PathEdge,
    running_stitch_length: f64,
    running_stitch_tolerance: f64,
    skip_last: bool,
    underpath: bool,
) -> Result<Vec<Stitch>> {
    let (Some(s), Some(e)) = (travel_graph.node_id(edge.a), travel_graph.node_id(edge.b)) else {
        return Err(Error::Other("tatami fill: travel node not in graph".into()));
    };
    let path: Vec<Point> = match travel_graph.bidirectional_dijkstra(s, e, |d| d.weight.unwrap_or(1.0)) {
        Some(p) => p.into_iter().map(|n| travel_graph.point(n)).collect(),
        None => vec![edge.a, edge.b],
    };
    // (Python compares a list with a tuple here, which is never equal.)
    let path = if underpath { smooth_path(&path, 2.0, 5)? } else { path };
    let path = if path.len() > 1 {
        clamp_path_to_polygon(&path, shape, 0.0, true)?
    } else if path.is_empty() {
        return Ok(Vec::new());
    } else {
        path
    };

    let points = even_running_stitch(&path, &[running_stitch_length], running_stitch_tolerance)?;
    let stitches: Vec<Stitch> = points.into_iter().map(|p| Stitch::tagged(p, Tags::TRAVEL)).collect();

    if skip_last && !edge.is_outline() {
        Ok(stitches)
    } else {
        Ok(stitches.into_iter().skip(1).collect())
    }
}

fn path_to_stitches(
    shape: &Geometry,
    path: Vec<PathEdge>,
    travel_graph: &mut FillGraph,
    fill_graph: &FillGraph,
    infos: &[SegmentInfo],
    p: &TatamiParams,
) -> Result<Vec<Stitch>> {
    let path = collapse_sequential_outline_edges(&path, fill_graph);
    let mut stitches: Vec<Stitch> = Vec::new();

    if let Some(first) = path.first() {
        if !first.is_segment() {
            stitches.push(Stitch::at(first.a));
        }
    }

    for (i, edge) in path.iter().enumerate() {
        if edge.is_segment() {
            let seed = join_args(&[&p.random_seed, &i]);
            stitch_row(
                &mut stitches,
                edge.a,
                edge.b,
                p.angle,
                p.row_spacing,
                p.max_stitch_length,
                p.staggers,
                p.skip_last,
                p.enable_random_stitch_length,
                p.random_sigma,
                &seed,
            );
            // note: gap fill segments won't be in the graph
            if let (Some(a), Some(b)) = (fill_graph.node_id(edge.a), fill_graph.node_id(edge.b)) {
                if let Some(id) = fill_graph.edge_data(a, b, SEGMENT).and_then(|d| d.segment) {
                    for &(u, v) in &infos[id as usize].underpath_edges {
                        if let (Some(x), Some(y)) = (travel_graph.node_id(u), travel_graph.node_id(v)) {
                            travel_graph.remove_edge(x, y, TRAVEL);
                        }
                    }
                }
            }
        } else {
            stitches.extend(travel(shape, travel_graph, edge, p.running_stitch_length, p.running_stitch_tolerance, p.skip_last, p.underpath)?);
        }
    }
    Ok(stitches)
}
