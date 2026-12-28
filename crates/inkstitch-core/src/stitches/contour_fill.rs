//! Contour fill: fill a shape with offset copies of its outline.
//!
//! Port of `lib/stitches/contour_fill.py` from Ink/Stitch (GPL-3.0-or-later,
//! © Ink/Stitch authors). The three strategies are
//! [`inner_to_outer`], [`single_spiral`] and [`double_spiral`]; all of them
//! work on the [`Tree`] of isocontours built by [`offset_polygon`].
//! [`make_spiral`] / [`make_fermat_spiral`] are also used by circular fill.
//!
//! The spiral interpolation reproduces the numpy / trimesh arithmetic of the
//! original (`trimesh.path.traversal.resample_path`, `np.linspace`, numpy's
//! pairwise summation) so that results agree to the last bit.

use crate::error::{Error, Result};
use crate::geom::Point;
use crate::kernel::{self, Geom, Geometry, GeometryTypes};
use crate::stitches::running_stitch::running_stitch;
use crate::utils::clamp_path::clamp_path_to_polygon;
use crate::utils::geometry::{
    cut, ensure_multi_line_string, geometry_collection_members, line_length, reverse_line_string, roll_linear_ring,
};
use crate::utils::smoothing::smooth_path;
use geos::JoinStyle;

/// Index of a node in a [`Tree`]. `ROOT` is Python's `'root'`; the node the
/// Python names `n` (an int from `generate_node_name`) is `n + 1`.
pub type NodeId = usize;

/// The root node (the polygon's exterior).
pub const ROOT: NodeId = 0;

/// Whether an isocontour descends from the outline or from a hole.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NodeType {
    Node,
    Hole,
}

/// One isocontour.
#[derive(Clone, Debug)]
pub struct TreeNode {
    pub node_type: NodeType,
    /// The containing isocontour, once known (holes start without one).
    pub parent: Option<NodeId>,
    /// The ring, as a closed coordinate list.
    pub val: Vec<Point>,
    /// Contained isocontours, in the order the edges were added (the
    /// iteration order of `tree[node]` in networkx).
    pub children: Vec<NodeId>,
}

/// A tree of isocontours: a parent contains its children.
#[derive(Clone, Debug, Default)]
pub struct Tree {
    pub nodes: Vec<TreeNode>,
}

impl Tree {
    fn add_node(&mut self, node_type: NodeType, parent: Option<NodeId>, val: Vec<Point>) -> NodeId {
        self.nodes.push(TreeNode { node_type, parent, val, children: Vec::new() });
        self.nodes.len() - 1
    }

    fn add_edge(&mut self, parent: NodeId, child: NodeId) {
        if !self.nodes[parent].children.contains(&child) {
            self.nodes[parent].children.push(child);
        }
    }

    /// Python truthiness of `tree.nodes[n].parent`: unset, and also the node
    /// named `0` (index 1), count as "no parent".
    fn has_truthy_parent(&self, node: NodeId) -> bool {
        matches!(self.nodes[node].parent, Some(p) if p != 1)
    }

    /// The rings of the tree in node order (for debugging / tests).
    pub fn rings(&self) -> impl Iterator<Item = &[Point]> {
        self.nodes.iter().map(|n| n.val.as_slice())
    }
}

fn user_error(msg: &str) -> Error {
    Error::Other(format!("contour fill: {msg}"))
}

// ---------------------------------------------------------------------------
// numpy helpers

/// numpy's pairwise summation (`ndarray.sum()` on a contiguous float64 array).
fn np_pairwise_sum(a: &[f64]) -> f64 {
    let n = a.len();
    if n < 8 {
        let mut res = 0.0;
        for v in a {
            res += *v;
        }
        res
    } else if n <= 128 {
        let mut r = [a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]];
        let mut i = 8;
        while i < n - (n % 8) {
            for j in 0..8 {
                r[j] += a[i + j];
            }
            i += 8;
        }
        let mut res = ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7]));
        while i < n {
            res += a[i];
            i += 1;
        }
        res
    } else {
        let mut n2 = n / 2;
        n2 -= n2 % 8;
        np_pairwise_sum(&a[..n2]) + np_pairwise_sum(&a[n2..])
    }
}

/// `np.linspace(0, stop, num)[i]`.
#[inline]
fn linspace_at(stop: f64, num: usize, i: usize) -> f64 {
    if i + 1 == num && num > 1 {
        return stop;
    }
    let div = (num - 1) as f64;
    let step = stop / div;
    if step == 0.0 {
        (i as f64 / div) * stop
    } else {
        i as f64 * step
    }
}

/// `trimesh.path.traversal.resample_path(points, count=count)`.
fn resample_path(points: &[Point], count: usize) -> Vec<Point> {
    let nseg = points.len().saturating_sub(1);
    if nseg == 0 {
        // numpy would fail on an empty array; degrade gracefully.
        return points.iter().copied().cycle().take(if points.is_empty() { 0 } else { count }).collect();
    }
    let mut norms = Vec::with_capacity(nseg);
    let mut unit = Vec::with_capacity(nseg);
    for w in points.windows(2) {
        let vx = w[1].x - w[0].x;
        let vy = w[1].y - w[0].y;
        let norm = (vx * vx + vy * vy).sqrt();
        norms.push(norm);
        if norm > 1e-12 {
            unit.push(Point::new(vx / norm, vy / norm));
        } else {
            unit.push(Point::new(vx, vy));
        }
    }
    let length = np_pairwise_sum(&norms);
    let mut cum = Vec::with_capacity(nseg);
    let mut acc = 0.0;
    for n in &norms {
        acc += *n;
        cum.push(acc);
    }

    let mut out = Vec::with_capacity(count);
    // The sample distances increase monotonically, so the binary search of
    // np.searchsorted(side='left') can be replaced by a forward scan.
    let mut pos = 0usize;
    for i in 0..count {
        let d = linspace_at(length, count, i);
        while pos < nseg && cum[pos] < d {
            pos += 1;
        }
        let p = pos.min(nseg - 1);
        let offset = if p == 0 { 0.0 } else { cum[p - 1] };
        let projection = d - offset;
        out.push(Point::new(points[p].x + unit[p].x * projection, points[p].y + unit[p].y * projection));
    }
    out
}

/// `_reorder_linear_ring`: roll the ring so it starts at the vertex nearest
/// to `start`.
fn reorder_linear_ring(ring: &mut [Point], start: Point) {
    let mut best = f64::INFINITY;
    let mut index = 0;
    for (i, p) in ring.iter().enumerate() {
        let dx = p.x - start.x;
        let dy = p.y - start.y;
        let d = (dx * dx + dy * dy).sqrt();
        if d < best {
            best = d;
            index = i;
        }
    }
    ring.rotate_left(index);
}

/// `_interpolate_linear_rings`: a path that starts on `ring1` near `start`
/// and goes once around, gradually moving over to `ring2`. Empty when the
/// ring is too short to resample.
fn interpolate_linear_rings(ring1: &[Point], ring2: &[Point], max_stitch_length: f64, start: Option<Point>) -> Result<Vec<Point>> {
    let n = 20.0 * line_length(ring1) / max_stitch_length;
    if !n.is_finite() || n < 2.0 {
        return Ok(Vec::new());
    }
    let num_points = n as usize;
    if num_points <= 1 || ring1.len() < 2 || ring2.len() < 2 {
        return Ok(Vec::new());
    }

    let mut r1 = resample_path(ring1, num_points);
    let mut r2 = resample_path(ring2, num_points);
    if let Some(start) = start {
        reorder_linear_ring(&mut r1, start);
        reorder_linear_ring(&mut r2, start);
    }

    let mut points = Vec::with_capacity(num_points);
    for i in 0..num_points {
        let w = linspace_at(1.0, num_points, i);
        let iw = 1.0 - w;
        points.push(Point::new(r1[i].x * iw + r2[i].x * w, r1[i].y * iw + r2[i].y * w));
    }
    if points.iter().any(|p| !p.is_finite()) {
        return Err(user_error("non-finite coordinates"));
    }
    Ok(kernel::coords(&kernel::line_string(&points)?.simplify(0.1)?)?)
}

/// `_make_spiral`: a single spiral through the rings, outermost first.
pub fn make_spiral(rings: &[Vec<Point>], stitch_length: f64, starting_point: Point) -> Result<Vec<Point>> {
    let mut path = Vec::new();
    let mut last: Option<Point> = None;
    for pair in rings.windows(2) {
        let part = interpolate_linear_rings(&pair[0], &pair[1], stitch_length, Some(starting_point))?;
        last = part.last().copied();
        if !part.is_empty() {
            // skip last to avoid duplicated points
            path.extend_from_slice(&part[..part.len() - 1]);
        }
    }
    if let Some(p) = last {
        path.push(p);
    }
    Ok(path)
}

/// `_make_fermat_spiral`: spiral inwards over every other ring, then back
/// outwards over the rings in between.
pub fn make_fermat_spiral(rings: &[Vec<Point>], stitch_length: f64, starting_point: Point) -> Result<Vec<Point>> {
    let even: Vec<Vec<Point>> = rings.iter().step_by(2).cloned().collect();
    let odd: Vec<Vec<Point>> = rings.iter().skip(1).step_by(2).cloned().collect();
    let mut path = make_spiral(&even, stitch_length, starting_point)?;
    let mut back = make_spiral(&odd, stitch_length, starting_point)?;
    back.reverse();
    path.extend(back);
    Ok(path)
}

// ---------------------------------------------------------------------------
// offset tree

/// `shapely.algorithms.cga.signed_area` of a closed ring.
fn signed_area(ring: &[Point]) -> f64 {
    let n = ring.len();
    if n < 3 {
        return 0.0;
    }
    // coords + [coords[1]]; sum(xs[1:-1] * (ys[2:] - ys[:-2])) / 2
    let at = |i: usize| if i < n { ring[i] } else { ring[1] };
    let terms: Vec<f64> = (1..n).map(|i| at(i).x * (at(i + 1).y - at(i - 1).y)).collect();
    np_pairwise_sum(&terms) / 2.0
}

/// `shapely.geometry.polygon.orient(polygon, -1)` as (exterior, interiors).
fn orient_cw<G: Geom>(polygon: &G) -> Result<(Vec<Point>, Vec<Vec<Point>>)> {
    let (mut ext, mut holes) = kernel::polygon_rings(polygon)?;
    if signed_area(&ext) / -1.0 < 0.0 {
        ext.reverse();
    }
    for hole in &mut holes {
        if signed_area(hole) / -1.0 > 0.0 {
            hole.reverse();
        }
    }
    Ok((ext, holes))
}

/// shapely `is_ccw` of a ring / line string.
fn is_ccw(ring: &[Point]) -> bool {
    if ring.len() < 4 {
        return false;
    }
    kernel::coord_seq(ring).and_then(|cs| cs.is_ccw()).unwrap_or(false)
}

/// A ring that does not degenerate to a straight line.
fn is_valid_ring(coords: &[Point]) -> bool {
    coords.len() > 3 || (coords.len() == 3 && coords[0] != coords[2])
}

/// `_offset_linear_ring` + `_take_only_valid_linear_rings`.
fn offset_linear_ring(ring: &[Point], offset: f64, resolution: i32, join_style: JoinStyle, mitre_limit: f64) -> Result<Vec<Vec<Point>>> {
    let polygon = kernel::polygon(ring, &[])?;
    let result = polygon.offset_curve(-offset, resolution, join_style, mitre_limit)?;
    let result = ensure_multi_line_string(&result, 0.0)?;
    let rings = result.simplify(0.01)?;

    let mut valid = Vec::new();
    for member in geometry_collection_members(&rings)? {
        match member.geometry_type()? {
            GeometryTypes::LineString | GeometryTypes::LinearRing => {
                if member.is_empty()? {
                    continue;
                }
                let coords = kernel::coords(&member)?;
                if is_valid_ring(&coords) {
                    valid.push(coords);
                }
            }
            _ => {}
        }
    }
    Ok(valid)
}

fn join_style_from(join_style: i64) -> JoinStyle {
    match join_style {
        2 => JoinStyle::Mitre,
        3 => JoinStyle::Bevel,
        _ => JoinStyle::Round,
    }
}

/// `_offset_polygon_and_holes`
fn offset_polygon_and_holes(tree: &Tree, poly: NodeId, holes: &[NodeId], offset: f64, join_style: JoinStyle) -> Result<(Vec<Vec<Point>>, Vec<Geometry>)> {
    let outer = offset_linear_ring(&tree.nodes[poly].val, offset, 5, join_style, 10.0)?;
    let mut inners = Vec::new();
    for &hole in holes {
        // take negative offset for holes
        let inner = offset_linear_ring(&tree.nodes[hole].val, -offset, 5, join_style, 10.0)?;
        if let Some(first) = inner.first() {
            inners.push(kernel::polygon(first, &[])?);
        }
    }
    Ok((outer, inners))
}

/// `_match_polygons_and_holes`
fn match_polygons_and_holes(outer: &[Vec<Point>], inners: Vec<Geometry>) -> Result<Vec<Geometry>> {
    let lines = outer.iter().map(|l| kernel::line_string(l)).collect::<kernel::GResult<Vec<_>>>()?;
    let polygonized = Geometry::polygonize(&lines)?;
    let polygons = kernel::parts(&polygonized)?;
    if inners.is_empty() {
        let mut out = Vec::with_capacity(polygons.len());
        for p in polygons {
            if !p.is_empty()? {
                out.push(p);
            }
        }
        return Ok(out);
    }
    let result = if polygons.is_empty() {
        Geometry::create_empty_collection(GeometryTypes::MultiPolygon)?
    } else {
        Geometry::create_multipolygon(polygons)?
    };
    let mut inners = Geometry::create_multipolygon(inners)?;
    if !inners.is_valid()? {
        inners = inners.make_valid()?;
    }
    Ok(geometry_collection_members(&result.difference(&inners)?)?)
}

/// `_convert_polygon_to_nodes`
fn convert_polygon_to_nodes(tree: &mut Tree, polygon: &Geometry, parent_polygon: NodeId, child_holes: &[NodeId]) -> Result<Option<(NodeId, Vec<NodeId>)>> {
    if polygon.area()? < 0.1 {
        return Ok(None);
    }
    if polygon.geometry_type()? != GeometryTypes::Polygon {
        return Ok(None);
    }
    let (exterior, interiors) = orient_cw(polygon)?;
    if !is_valid_ring(&exterior) {
        return Ok(None);
    }

    let node = tree.add_node(NodeType::Node, Some(parent_polygon), exterior);
    tree.add_edge(parent_polygon, node);

    let mut hole_nodes = Vec::with_capacity(interiors.len());
    for hole in interiors {
        let hole_polygon = kernel::polygon(&hole, &[])?;
        let hole_node = tree.add_node(NodeType::Hole, None, hole);
        for &previous_hole in child_holes {
            let previous = kernel::polygon(&tree.nodes[previous_hole].val, &[])?;
            if hole_polygon.contains(&previous)? {
                tree.nodes[previous_hole].parent = Some(hole_node);
                tree.add_edge(hole_node, previous_hole);
            }
        }
        hole_nodes.push(hole_node);
    }
    Ok(Some((node, hole_nodes)))
}

/// Convert a polygon to a tree of isocontours.
///
/// An isocontour is an offset version of the polygon's boundary; this keeps
/// offsetting inwards by `offset` until the polygon is filled. A parent
/// isocontour contains its children.
///
/// `join_style` is shapely's: 1 round, 2 mitre, 3 bevel. With `clockwise`
/// all rings are given clockwise point order (on screen, y down), otherwise
/// counter-clockwise.
pub fn offset_polygon(polygon: &Geometry, offset: f64, join_style: i64, clockwise: bool) -> Result<Tree> {
    if polygon.geometry_type()? != GeometryTypes::Polygon || polygon.is_empty()? {
        return Err(user_error("shape is not a polygon"));
    }
    if !(offset > 0.0) {
        return Err(user_error("row spacing must be positive"));
    }
    let join_style = join_style_from(join_style);
    let (exterior, interiors) = orient_cw(polygon)?;

    let mut tree = Tree::default();
    tree.add_node(NodeType::Node, None, exterior);
    let mut active_polygons = vec![ROOT];
    let mut active_holes: Vec<Vec<NodeId>> = vec![Vec::new()];
    for hole in interiors {
        let hole_node = tree.add_node(NodeType::Hole, None, hole);
        active_holes[0].push(hole_node);
    }

    while let (Some(current_poly), Some(current_holes)) = (active_polygons.pop(), active_holes.pop()) {
        let (outer, inners) = offset_polygon_and_holes(&tree, current_poly, &current_holes, offset, join_style)?;
        let polygons = match_polygons_and_holes(&outer, inners)?;

        for polygon in &polygons {
            if let Some((new_polygon, new_holes)) = convert_polygon_to_nodes(&mut tree, polygon, current_poly, &current_holes)? {
                active_polygons.push(new_polygon);
                active_holes.push(new_holes);
            }
        }

        for &previous_hole in &current_holes {
            // If the previous holes are not contained in the new holes they
            // have been merged with the outer polygon.
            if !tree.has_truthy_parent(previous_hole) {
                tree.nodes[previous_hole].parent = Some(current_poly);
                tree.add_edge(current_poly, previous_hole);
            }
        }
    }

    // _orient_tree. (Inkscape's inverted y axis flips the meaning of is_ccw.)
    for node in &mut tree.nodes {
        if is_ccw(&node.val) != clockwise {
            node.val.reverse();
        }
    }
    Ok(tree)
}

// ---------------------------------------------------------------------------
// inner to outer

struct NearestNeighbor {
    nearest_point_child: Point,
    proj_distance_parent: f64,
    child_node: NodeId,
}

fn geos_project(line: &Geometry, p: Point) -> Result<f64> {
    Ok(line.project(&kernel::point(p)?)?)
}

/// `_get_nearest_points_closer_than_thresh`: the first point along
/// `travel_line` within `threshold` of `next_line`, with its nearest point
/// on `next_line`.
fn nearest_points_closer_than_thresh(travel_line: &Geometry, next_line: &Geometry, threshold: f64) -> Result<Option<(Point, Point)>> {
    let threshold_area = next_line.buffer(threshold, 16)?;
    let portion = travel_line.intersection(&threshold_area)?;
    if portion.is_empty()? {
        return Ok(None);
    }
    let parent_point = portion.interpolate(0.0)?;
    Ok(Some(kernel::nearest_points(&parent_point, next_line)?))
}

/// `_create_nearest_points_list`
fn create_nearest_points_list(travel_line: &[Point], tree: &Tree, children: &[NodeId], threshold: f64, threshold_hard: f64) -> Result<Vec<NearestNeighbor>> {
    let mut out = Vec::with_capacity(children.len());
    if children.is_empty() {
        return Ok(out);
    }
    let travel = kernel::line_string(travel_line)?;
    for &child in children {
        if tree.nodes[child].val.len() < 2 {
            continue;
        }
        let next_line = kernel::line_string(&tree.nodes[child].val)?;
        let mut result = nearest_points_closer_than_thresh(&travel, &next_line, threshold)?;
        if result.is_none() {
            // where holes meet outer borders a distance up to 2 * used offset can arise
            result = nearest_points_closer_than_thresh(&travel, &next_line, threshold_hard)?;
        }
        // if we still didn't get a result, ignore this child
        let Some((parent_point, child_point)) = result else {
            continue;
        };
        out.push(NearestNeighbor {
            nearest_point_child: child_point,
            proj_distance_parent: geos_project(&travel, parent_point)?,
            child_node: child,
        });
    }
    Ok(out)
}

/// `_find_path_inner_to_outer`
fn find_path_inner_to_outer(tree: &mut Tree, node: NodeId, offset: f64, starting_point: Point, avoid_self_crossing: bool, forward: bool, depth: usize) -> Result<Vec<Point>> {
    if depth > 100_000 {
        return Err(user_error("offset tree too deep"));
    }
    let mut ring = tree.nodes[node].val.clone();
    if ring.len() < 2 {
        return Err(user_error("degenerate ring"));
    }
    if !forward && avoid_self_crossing {
        ring = reverse_line_string(&ring);
    }

    // reorder the coordinates of this ring so that it starts with a point
    // nearest the starting_point
    let start_distance = geos_project(&kernel::line_string(&ring)?, starting_point)?;
    let ring = roll_linear_ring(&ring, start_distance, false);
    tree.nodes[node].val = ring.clone();
    let mut current_ring: Option<Vec<Point>> = Some(ring);

    let children = tree.nodes[node].children.clone();
    let mut nearest = create_nearest_points_list(current_ring.as_deref().unwrap_or(&[]), tree, &children, 1.5 * offset, 2.05 * offset)?;
    nearest.sort_by(|a, b| a.proj_distance_parent.total_cmp(&b.proj_distance_parent));

    let mut result: Vec<Point> = Vec::new();
    if nearest.is_empty() {
        // We have no children, so we're at the center of a spiral. Reversing
        // the innermost ring gives a nicer visual appearance.
        if !avoid_self_crossing {
            current_ring = current_ring.map(|r| reverse_line_string(&r));
        }
    } else {
        if let Some(first) = current_ring.as_ref().and_then(|r| r.first()) {
            result.push(*first);
        }
        let mut distance_so_far = 0.0;
        for connection in &nearest {
            // (Python fails with an AttributeError here when nothing is left.)
            let Some(ring) = current_ring.take() else {
                return Err(user_error("ran out of ring while connecting contours"));
            };
            // Cut this ring into pieces before and after where this child will connect.
            let (before, mut after) = cut(&ring, connection.proj_distance_parent - distance_so_far, false);
            distance_so_far = connection.proj_distance_parent;

            // Stitch the part leading up to this child.
            if let Some(before) = before {
                result.extend(before);
            }

            // Stitch this child. It starts and ends in the same place, which
            // should be close to our current location.
            let child_path =
                find_path_inner_to_outer(tree, connection.child_node, offset, connection.nearest_point_child, avoid_self_crossing, !forward, depth + 1)?;
            result.extend(child_path);

            // Skip ahead a little bit on this ring before resuming, giving a
            // spiral pattern.
            if let Some(a) = after.take() {
                let (_skip, rest) = cut(&a, offset, false);
                after = rest;
                distance_so_far += offset;
            }
            current_ring = after;
        }
    }

    if let Some(mut ring) = current_ring {
        // skip a little at the end so we don't end exactly where we started.
        let remaining_length = line_length(&ring);
        if remaining_length > offset {
            if let (Some(before), _) = cut(&ring, remaining_length - offset, false) {
                ring = before;
            }
        }
        result.extend(ring);
    }
    Ok(result)
}

/// Fill a shape with spirals, from innermost to outermost.
#[allow(clippy::too_many_arguments)]
pub fn inner_to_outer(
    tree: &mut Tree,
    polygon: &Geometry,
    offset: f64,
    stitch_length: f64,
    tolerance: f64,
    smoothness: f64,
    starting_point: Point,
    avoid_self_crossing: bool,
    enable_random_stitch_length: bool,
    random_sigma: f64,
    random_seed: &str,
) -> Result<Vec<Point>> {
    if tree.nodes.is_empty() {
        return Ok(Vec::new());
    }
    let mut points = find_path_inner_to_outer(tree, ROOT, offset, starting_point, avoid_self_crossing, true, 0)?;
    if smoothness > 0.0 {
        let smoothed = smooth_path(&points, smoothness, 5)?;
        points = clamp_path_to_polygon(&smoothed, polygon, 0.0, true)?;
    }
    running_stitch(&points, &[stitch_length], tolerance, enable_random_stitch_length, random_sigma, random_seed)
}

// ---------------------------------------------------------------------------
// spirals

/// `_get_spiral_rings`: the chain of rings from the outline to the centre.
fn get_spiral_rings(tree: &Tree) -> Result<Vec<Vec<Point>>> {
    let mut rings = Vec::new();
    if tree.nodes.is_empty() {
        return Ok(rings);
    }
    let mut node = ROOT;
    loop {
        rings.push(tree.nodes[node].val.clone());
        if rings.len() > tree.nodes.len() {
            return Err(user_error("cycle in offset tree"));
        }
        let children = &tree.nodes[node].children;
        match children.len() {
            0 => break,
            1 => node = children[0],
            _ => {
                // We can only really fill a shape with a single spiral if
                // each parent has only one child. Do our best: pick the child
                // that's closest to the centre.
                let parent_center = kernel::line_string(&tree.nodes[node].val)?.get_centroid()?;
                let mut best = f64::INFINITY;
                let mut best_child = children[0];
                for &child in children {
                    let center = kernel::line_string(&tree.nodes[child].val)?.get_centroid()?;
                    let d = parent_center.distance(&center)?;
                    if d < best {
                        best = d;
                        best_child = child;
                    }
                }
                node = best_child;
            }
        }
    }
    Ok(rings)
}

#[allow(clippy::too_many_arguments)]
fn spiral_fill(
    tree: &Tree,
    stitch_length: f64,
    tolerance: f64,
    starting_point: Point,
    enable_random_stitch_length: bool,
    random_sigma: f64,
    random_seed: &str,
    fermat: bool,
) -> Result<Vec<Point>> {
    let rings = get_spiral_rings(tree)?;
    let path = if fermat {
        make_fermat_spiral(&rings, stitch_length, starting_point)?
    } else {
        make_spiral(&rings, stitch_length, starting_point)?
    };
    running_stitch(&path, &[stitch_length], tolerance, enable_random_stitch_length, random_sigma, random_seed)
}

/// Fill a shape with a single spiral going from outside to center.
pub fn single_spiral(
    tree: &mut Tree,
    stitch_length: f64,
    tolerance: f64,
    starting_point: Point,
    enable_random_stitch_length: bool,
    random_sigma: f64,
    random_seed: &str,
) -> Result<Vec<Point>> {
    spiral_fill(tree, stitch_length, tolerance, starting_point, enable_random_stitch_length, random_sigma, random_seed, false)
}

/// Fill a shape with a double spiral going from outside to center and back
/// to outside.
pub fn double_spiral(
    tree: &mut Tree,
    stitch_length: f64,
    tolerance: f64,
    starting_point: Point,
    enable_random_stitch_length: bool,
    random_sigma: f64,
    random_seed: &str,
) -> Result<Vec<Point>> {
    spiral_fill(tree, stitch_length, tolerance, starting_point, enable_random_stitch_length, random_sigma, random_seed, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairwise_sum_matches_simple_sum_for_small_inputs() {
        let v: Vec<f64> = (0..300).map(|i| 0.1 * i as f64).collect();
        assert!((np_pairwise_sum(&v) - v.iter().sum::<f64>()).abs() < 1e-9);
        assert_eq!(np_pairwise_sum(&v[..5]), v[..5].iter().sum::<f64>());
    }

    #[test]
    fn linspace_endpoints() {
        assert_eq!(linspace_at(3.0, 4, 0), 0.0);
        assert_eq!(linspace_at(3.0, 4, 3), 3.0);
        assert_eq!(linspace_at(3.0, 4, 1), 1.0);
    }

    #[test]
    fn square_tree() {
        let sq = kernel::polygon(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0), Point::new(0.0, 10.0)], &[]).unwrap();
        let tree = offset_polygon(&sq, 1.0, 2, true).unwrap();
        // rings at inset 0..4 (the inset-5 ring collapses)
        assert_eq!(tree.nodes.len(), 5);
        for (i, n) in tree.nodes.iter().enumerate() {
            assert_eq!(n.children.len(), if i == 4 { 0 } else { 1 });
        }
    }
}
