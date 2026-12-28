//! Cross stitch fill (port of `lib/stitches/cross_stitch.py`,
//! `lib/stitches/cross_stitch_half.py` and `lib/stitches/utils/cross_stitch.py`
//! from Ink/Stitch v3.3.0, GPL-3.0-or-later).
//!
//! The shape is laid out as a grid of cells; every cell covered enough by the
//! shape gets a cross. Whole crosses are sewn as one closed walk per connected
//! area: each cross is a small round trip from one of its points back to it,
//! inserted into the walk where the walk passes that point, so that the same
//! diagonal is always on top. A cross has two *good* points, from which its
//! round trip hides its own travel, and others from which it does not.
//! Half crosses (one diagonal) are routed like a tatami fill at 45°.
//!
//! Ink/Stitch keeps the crosses in Python sets of plain objects, which iterate
//! in memory-address order, so where several crosses are equally good its
//! result changes from run to run (same crosses, another order). Here they are
//! taken in the order they were laid out: row by row, from the left.

use super::graph::{Key, Kind, MultiGraph};
use super::running_stitch::{bean_stitch_ignoring_tags, py_mod};
use super::tatami_fill::{
    build_fill_stitch_graph, build_travel_graph, collapse_sequential_outline_edges, fallback, find_stitch_path, graph_make_valid, travel, Outlines, PathEdge,
    SegmentInfo, SEGMENT,
};
use crate::error::Result;
use crate::geom::Point;
use crate::kernel::{self, Geom, Geometry};
use crate::plan::{Stitch, Tags};
use crate::utils::geometry::{ensure_multi_line_string_points, multi_polygon_members, rotate_geometry, rotation, segmentize};
use std::collections::{HashMap, VecDeque};

/// The cross stitch settings of a fill, in px and with the Python properties'
/// defaults and limits applied.
#[derive(Clone, Debug)]
pub struct CrossStitchParams {
    /// `cross_stitch_method`, e.g. `half_cross_flipped`
    pub method: String,
    pub thread_count: i64,
    pub pattern_size: (f64, f64),
    pub canvas_grid_origin: bool,
    pub offset: (f64, f64),
    /// degrees
    pub rotation: f64,
    /// percent
    pub coverage: f64,
    pub max_stitch_length: f64,
    /// `inkscape:transform-center-x` / `-y` in px (y up): where the grid is
    /// turned about when it is not aligned with the canvas.
    pub transform_center: Option<(f64, f64)>,
}

/// `cross_stitch(fill, shape, starting_point, ending_point)`: the stitches of
/// each connected area.
pub fn cross_stitch(p: &CrossStitchParams, shape: &Geometry, start: Option<Point>, end: Option<Point>) -> Result<Vec<Vec<Stitch>>> {
    let center = rotation_center(p, shape)?;
    let turned;
    let (shape, start, end) = if p.rotation == 0.0 {
        (shape, start, end)
    } else {
        turned = rotate_geometry(shape, -p.rotation, center)?;
        let turn = rotation(-p.rotation, center);
        (&turned, start.map(&turn), end.map(&turn))
    };
    let thread_count = p.thread_count.saturating_abs();
    let mut lists = if p.method.starts_with("half") {
        half_cross_stitch(p, shape, start, end, thread_count / 2, None, 0)?
    } else {
        // starts and ends at the same position
        let (start, end) = if start.is_none() { (end, None) } else { (start, end) };
        even_cross_stitch(p, shape, start, end, thread_count - thread_count % 2)?
    };
    if p.rotation != 0.0 {
        let (sin, cos) = p.rotation.to_radians().sin_cos();
        for s in lists.iter_mut().flatten() {
            let (dx, dy) = (s.x - center.x, s.y - center.y);
            s.x = center.x + cos * dx - sin * dy;
            s.y = center.y + sin * dx + cos * dy;
        }
    }
    Ok(lists)
}

/// The rotation centre of `_grid_rotate`.
fn rotation_center(p: &CrossStitchParams, shape: &Geometry) -> Result<Point> {
    if p.rotation == 0.0 {
        return Ok(Point::new(0.0, 0.0));
    }
    if p.canvas_grid_origin {
        return Ok(Point::new(p.offset.0, p.offset.1));
    }
    let (minx, miny, maxx, maxy) = kernel::bounds(shape)?;
    Ok(match p.transform_center {
        Some((x, y)) => {
            let center = kernel::point_coords(&kernel::line_string(&[Point::new(minx, miny), Point::new(maxx, maxy)])?.get_centroid()?)?;
            Point::new(center.x + x, center.y - y)
        }
        None => Point::new(minx, maxy),
    })
}

/// How many cells of the grid get a cross (`CrossGeometries(...).boxes`).
pub fn cross_count(p: &CrossStitchParams, shape: &Geometry) -> Result<usize> {
    // Ink/Stitch's own check looks at plain crosses, on the unturned grid
    let plain = CrossStitchParams { method: "simple_cross".into(), ..p.clone() };
    Ok(CrossGeometries::new(&plain, shape, None)?.crosses.len())
}

// ---------------------------------------------------------------------------
// the grid

/// One cell of the grid.
struct Cross {
    center: Point,
    /// top left, top right, bottom right, bottom left
    corners: [Point; 4],
    /// left, top, right, bottom
    middles: [Point; 4],
    square: Geometry,
}

struct CrossGeometries {
    crosses: Vec<Cross>,
}

impl CrossGeometries {
    fn new(p: &CrossStitchParams, shape: &Geometry, original_shape: Option<&Geometry>) -> Result<Self> {
        let (box_x, box_y) = p.pattern_size;
        let (minx, miny, maxx, maxy) = kernel::bounds(shape)?;
        let (mut offset_x, mut offset_y) = p.offset;
        if !p.canvas_grid_origin {
            let (x, y) = match original_shape {
                Some(o) => (o.get_x_min()?, o.get_y_min()?),
                None => (minx, miny),
            };
            offset_x -= py_mod(x, box_x);
            offset_y += py_mod(y, box_y);
        }
        let square = [Point::new(0.0, 0.0), Point::new(box_x, 0.0), Point::new(box_x, box_y), Point::new(0.0, box_y)];
        let square_geometry = kernel::polygon(&square, &[])?;
        let full_area = square_geometry.area()?;
        let center = kernel::point_coords(&square_geometry.get_centroid()?)?;
        let grid = Grid {
            box_x,
            box_y,
            minx: minx - py_mod(minx, box_x) - offset_x,
            miny: miny - py_mod(miny, box_y) + offset_y,
            maxx: maxx + box_x - py_mod(maxx, box_x),
            maxy: maxy + box_y - py_mod(maxy, box_y),
        };
        let upright = [Point::new(0.0, center.y), Point::new(center.x, 0.0), Point::new(box_x, center.y), Point::new(center.x, box_y)];

        let dense = p.method.contains("dense");
        let snap = if dense { Some(SnapPoints::new(&grid)) } else { None };
        let prepared = shape.to_prepared_geom()?;
        let mut crosses = Vec::new();
        for shift in [Point::new(0.0, 0.0), center].into_iter().take(if dense { 2 } else { 1 }) {
            let mut y = grid.miny - shift.y;
            while y <= grid.maxy {
                let mut x = grid.minx - shift.x;
                while x <= grid.maxx {
                    let at = Point::new(x, y);
                    x += box_x;
                    let corners = square.map(|c| c + at);
                    let cell = kernel::polygon(&corners, &[])?;
                    if !prepared.intersects(&cell)? {
                        continue;
                    }
                    if !prepared.contains(&cell)? {
                        let covered = cell.intersection(shape)?.area()?;
                        // (a NaN here must not pass)
                        if !(covered / full_area * 100.0 + 0.0001 >= p.coverage) {
                            continue;
                        }
                    }
                    let mut middles = upright.map(|c| c + at);
                    if let Some(snap) = &snap {
                        middles = middles.map(|m| snap.nearest(m));
                    }
                    crosses.push(Cross { center: kernel::point_coords(&cell.get_centroid()?)?, corners, middles, square: cell });
                }
                y += box_y;
            }
        }
        Ok(CrossGeometries { crosses })
    }
}

/// The extent of the grid (`_adapted_minx` etc.).
struct Grid {
    box_x: f64,
    box_y: f64,
    minx: f64,
    miny: f64,
    maxx: f64,
    maxy: f64,
}

/// `_potential_middle_points()` with a lookup for the nearest one, so that the
/// two overlapping grids of dense crosses share exactly the same points.
struct SnapPoints {
    points: Vec<Point>,
    buckets: HashMap<(i64, i64), Vec<u32>>,
    cell: (f64, f64),
}

impl SnapPoints {
    fn new(g: &Grid) -> Self {
        let mut snap = SnapPoints { points: Vec::new(), buckets: HashMap::new(), cell: (g.box_x / 2.0, g.box_y / 2.0) };
        let mut y = g.miny - g.box_y;
        while y <= g.maxy + g.box_y {
            let mut x = g.minx - g.box_x;
            while x <= g.maxx + g.box_x {
                snap.add(Point::new(x + g.box_x / 2.0, y));
                snap.add(Point::new(x, y + g.box_y / 2.0));
                x += g.box_x;
            }
            y += g.box_y;
        }
        snap
    }

    fn bucket(&self, p: Point) -> (i64, i64) {
        ((p.x / self.cell.0).floor() as i64, (p.y / self.cell.1).floor() as i64)
    }

    fn add(&mut self, p: Point) {
        let key = self.bucket(p);
        self.buckets.entry(key).or_default().push(self.points.len() as u32);
        self.points.push(p);
    }

    /// The nearest point, the first one of equally near ones. The points
    /// asked for lie on the grid, rounding errors aside.
    fn nearest(&self, p: Point) -> Point {
        let (bx, by) = self.bucket(p);
        let mut best: Option<(f64, u32)> = None;
        for key in (-1..=1).flat_map(|i| (-1..=1).map(move |j| (bx + i, by + j))) {
            for &i in self.buckets.get(&key).into_iter().flatten() {
                let d = self.points[i as usize].distance(p);
                if best.is_none_or(|b| (d, i) < b) {
                    best = Some((d, i));
                }
            }
        }
        best.map_or(p, |(_, i)| self.points[i as usize])
    }
}

// ---------------------------------------------------------------------------
// whole crosses

type PointId = u32;

/// A cross as the walk sees it: its points by number.
struct CrossNodes {
    kind: CrossKind,
    center: PointId,
    /// top left, top right, bottom right, bottom left
    corners: [PointId; 4],
    /// left, top, right, bottom
    middles: [PointId; 4],
}

#[derive(Copy, Clone, Debug, PartialEq)]
enum CrossKind {
    Simple,
    Upright,
    /// a simple cross over an upright one
    Double,
    /// an upright cross over a simple one
    Smyrna,
}

impl CrossKind {
    /// `_choose_cross_class()`
    fn of(method: &str) -> Self {
        if method.contains("upright") {
            CrossKind::Upright
        } else if method.contains("double") {
            CrossKind::Double
        } else if method.contains("smyrna") {
            CrossKind::Smyrna
        } else {
            CrossKind::Simple
        }
    }
}

impl CrossNodes {
    fn good_points(&self) -> [PointId; 2] {
        match self.kind {
            CrossKind::Simple | CrossKind::Double => [self.corners[1], self.corners[3]],
            CrossKind::Upright | CrossKind::Smyrna => [self.middles[1], self.middles[3]],
        }
    }

    fn bad_points(&self) -> Vec<PointId> {
        let [tl, tr, br, bl] = self.corners;
        match self.kind {
            CrossKind::Simple | CrossKind::Double => vec![tl, br],
            CrossKind::Upright => vec![self.middles[0], self.middles[2]],
            CrossKind::Smyrna => vec![tl, tr, bl, br],
        }
    }

    fn connection_points(&self) -> Vec<PointId> {
        match self.kind {
            CrossKind::Simple | CrossKind::Double => self.corners.to_vec(),
            _ => self.good_points().into_iter().chain(self.bad_points()).collect(),
        }
    }

    /// `cycle_from_point(starting_point)`: the round trip that sews this cross,
    /// without the starting point itself. `n` is the number of there-and-backs
    /// along each diagonal.
    fn cycle_from(&self, start: PointId, n: usize) -> Vec<PointId> {
        let c = self.center;
        let [tl, tr, br, bl] = self.corners;
        let [left, top, right, bottom] = self.middles;
        let mut out = Vec::with_capacity(8 * n + 8);
        // `[a, b] * n`
        let pairs = |out: &mut Vec<PointId>, a: PointId, b: PointId, n: usize| {
            for _ in 0..n {
                out.extend([a, b]);
            }
        };
        let fewer = n.saturating_sub(1);
        match self.kind {
            CrossKind::Simple | CrossKind::Double => {
                // the upright cross under a double one, from centre to centre
                let upright = |out: &mut Vec<PointId>| {
                    if self.kind == CrossKind::Double {
                        pairs(out, left, right, n);
                        out.push(c);
                        pairs(out, top, bottom, n);
                        out.push(c);
                    }
                };
                if start == tl || start == br {
                    let other = if start == tl { br } else { tl };
                    pairs(&mut out, other, start, fewer);
                    out.extend([other, c]);
                    upright(&mut out);
                    pairs(&mut out, tr, bl, n);
                    // this is bad travel
                    out.extend([c, start]);
                } else {
                    let other = if start == tr { bl } else { tr };
                    out.push(c);
                    if start == tr {
                        pairs(&mut out, tl, br, n);
                    } else {
                        pairs(&mut out, br, tl, n);
                    }
                    out.push(c);
                    upright(&mut out);
                    pairs(&mut out, other, start, n);
                }
            }
            CrossKind::Upright => {
                if start == top || start == bottom {
                    let other = if start == top { bottom } else { top };
                    out.push(c);
                    pairs(&mut out, left, right, n);
                    out.push(c);
                    pairs(&mut out, other, start, n);
                } else {
                    let other = if start == left { right } else { left };
                    pairs(&mut out, other, start, fewer);
                    out.extend([other, c]);
                    pairs(&mut out, top, bottom, n);
                    // this is bad travel
                    out.extend([c, start]);
                }
            }
            CrossKind::Smyrna => {
                if start == top || start == bottom {
                    let other = if start == top { bottom } else { top };
                    out.push(c);
                    pairs(&mut out, tl, br, n);
                    out.push(c);
                    pairs(&mut out, bl, tr, n);
                    out.push(c);
                    pairs(&mut out, left, right, n);
                    out.push(c);
                    pairs(&mut out, other, start, n);
                } else {
                    if start == tl || start == br {
                        let other = if start == tl { br } else { tl };
                        pairs(&mut out, other, start, fewer);
                        out.extend([other, c]);
                        if start == tl {
                            pairs(&mut out, bl, tr, n);
                        } else {
                            pairs(&mut out, tr, bl, n);
                        }
                    } else {
                        let other = if start == tr { bl } else { tr };
                        out.push(c);
                        if start == tr {
                            pairs(&mut out, tl, br, n);
                        } else {
                            pairs(&mut out, br, tl, n);
                        }
                        out.extend([c, other]);
                        pairs(&mut out, start, other, fewer);
                    }
                    out.push(c);
                    pairs(&mut out, left, right, n);
                    out.push(c);
                    if start == tl {
                        pairs(&mut out, bottom, top, n);
                    } else {
                        pairs(&mut out, top, bottom, n);
                    }
                    // this is bad travel
                    out.extend([c, start]);
                }
            }
        }
        out
    }
}

/// The crosses not sewn yet, and which of them have a good or a bad point
/// where. Lists keep the order the crosses were laid out in.
struct Remaining<'a> {
    crosses: &'a [CrossNodes],
    left: Vec<bool>,
    by_good: Vec<Vec<u32>>,
    by_bad: Vec<Vec<u32>>,
}

impl<'a> Remaining<'a> {
    fn new(crosses: &'a [CrossNodes], points: usize) -> Self {
        let mut r = Remaining { crosses, left: vec![true; crosses.len()], by_good: vec![Vec::new(); points], by_bad: vec![Vec::new(); points] };
        for (i, cross) in crosses.iter().enumerate() {
            for p in cross.good_points() {
                r.by_good[p as usize].push(i as u32);
            }
            for p in cross.bad_points() {
                r.by_bad[p as usize].push(i as u32);
            }
        }
        r
    }

    fn remove(&mut self, cross: u32) {
        self.left[cross as usize] = false;
        for p in self.crosses[cross as usize].good_points() {
            self.by_good[p as usize].retain(|&c| c != cross);
        }
        for p in self.crosses[cross as usize].bad_points() {
            self.by_bad[p as usize].retain(|&c| c != cross);
        }
    }

    fn count_at(&self, p: PointId) -> usize {
        self.by_good[p as usize].len() + self.by_bad[p as usize].len()
    }
}

type CrossGraph = MultiGraph<(), ()>;

fn even_cross_stitch(p: &CrossStitchParams, shape: &Geometry, start: Option<Point>, end: Option<Point>, thread_count: i64) -> Result<Vec<Vec<Stitch>>> {
    // Flipped: the shape is turned by 90° and the stitches back again, so the
    // rest needs only one kind of cross.
    let flipped = p.method.contains("flip");
    let turned;
    let (shape, start, end) = if flipped {
        turned = rotate_geometry(shape, 90.0, Point::new(0.0, 0.0))?;
        let turn = |p: Point| Point::new(-p.y, p.x);
        (&turned, start.map(turn), end.map(turn))
    } else {
        (shape, start, end)
    };

    let grid = CrossGeometries::new(p, shape, None)?;
    let kind = CrossKind::of(&p.method);

    // `_build_connect_subgraphs`: the graph of centres and connection points.
    // Its node numbers serve as point numbers; points only passed on the way
    // (the middles of a double cross) are numbered after them.
    let mut graph = CrossGraph::new();
    for cross in &grid.crosses {
        let connections: Vec<Point> = match kind {
            CrossKind::Simple | CrossKind::Double => cross.corners.to_vec(),
            CrossKind::Upright => [1, 3, 0, 2].map(|i| cross.middles[i]).to_vec(),
            CrossKind::Smyrna => {
                let [tl, tr, br, bl] = cross.corners;
                vec![cross.middles[1], cross.middles[3], tl, tr, bl, br]
            }
        };
        graph.add_node(cross.center, &());
        for &c in &connections {
            graph.add_node(c, &());
        }
        for c in connections {
            graph.add_edge(cross.center, c, Key::Named(Kind::Segment), &());
        }
    }
    let mut points = graph.points().to_vec();
    let mut passed: HashMap<(u64, u64), PointId> = HashMap::new();
    let mut number = |q: Point| -> PointId {
        graph.node_id(q).unwrap_or_else(|| {
            *passed.entry((q.x.to_bits(), q.y.to_bits())).or_insert_with(|| {
                points.push(q);
                points.len() as PointId - 1
            })
        })
    };
    let crosses: Vec<CrossNodes> = grid
        .crosses
        .iter()
        .map(|c| CrossNodes { kind, center: number(c.center), corners: c.corners.map(&mut number), middles: c.middles.map(&mut number) })
        .collect();

    let cycles = build_eulerian_cycles(&graph, &crosses, &points, start, end, (thread_count / 2).max(1) as usize)?;

    // `_cycles_to_stitches`
    let place = |id: PointId| {
        let q = points[id as usize];
        if flipped {
            Point::new(q.y, -q.x)
        } else {
            q
        }
    };
    let mut out = Vec::with_capacity(cycles.len());
    for cycle in cycles {
        let Some(&first) = cycle.first() else { continue };
        let mut last = place(first);
        let mut stitches = vec![Stitch::tagged(last, Tags::CROSS_STITCH)];
        for id in &cycle[1..] {
            let point = place(*id);
            if point == last {
                continue;
            }
            stitches.extend(segmentize(&[last, point], p.max_stitch_length).into_iter().map(|q| Stitch::tagged(q, Tags::CROSS_STITCH)));
            last = point;
        }
        out.push(stitches);
    }
    Ok(out)
}

/// `get_corner(point, subcrosses)`: the connection point nearest to `point`.
fn get_corner<'a>(point: Point, crosses: impl Iterator<Item = &'a CrossNodes>, points: &[Point]) -> Result<PointId> {
    let ids: Vec<PointId> = crosses.flat_map(|c| c.connection_points()).collect();
    let snap = ids.iter().map(|&i| kernel::point(points[i as usize])).collect::<kernel::GResult<Vec<_>>>()?;
    let nearest = kernel::nearest_points(&Geometry::create_multipoint(snap)?, &kernel::point(point)?)?.0;
    Ok(ids.iter().copied().find(|&i| points[i as usize] == nearest).unwrap_or(ids[0]))
}

/// `_build_eulerian_cycles` with `organize`: one closed walk per connected
/// area, the area of the starting point first, that of the ending point last.
fn build_eulerian_cycles(graph: &CrossGraph, crosses: &[CrossNodes], points: &[Point], start: Option<Point>, end: Option<Point>, repeats: usize) -> Result<Vec<Vec<PointId>>> {
    if crosses.is_empty() {
        return Ok(Vec::new());
    }
    let components = graph.connected_components();
    let mut component_of = vec![0usize; graph.node_count()];
    for (i, c) in components.iter().enumerate() {
        for &n in c {
            component_of[n as usize] = i;
        }
    }
    // the order the areas are sewn in
    let mut order: Vec<usize> = (0..components.len()).collect();
    let locate = |order: &[usize], point: Point| -> Result<(PointId, usize)> {
        let corner = get_corner(point, crosses.iter(), points)?;
        let index = order.iter().position(|&c| c == component_of[corner as usize]).unwrap_or(0);
        Ok((corner, index))
    };
    let mut start = start;
    let mut travel: Vec<PointId> = Vec::new();
    if let Some(s) = start {
        let (starting_corner, first) = locate(&order, s)?;
        order.swap(0, first);
        if let Some(e) = end {
            let (ending_corner, last) = locate(&order, e)?;
            let n = order.len();
            order.swap(n - 1, last);
            if last == 0 {
                // both in the first area: walk to the end, then sew from there
                let area = graph.subgraph_copy(&components[order[0]]);
                if let (Some(a), Some(b)) = (area.node_id(points[starting_corner as usize]), area.node_id(points[ending_corner as usize])) {
                    let path = area.bidirectional_shortest_path(a, b).unwrap_or_default();
                    travel = path.into_iter().filter_map(|n| graph.node_id(area.point(n))).collect();
                }
                start = end;
            }
        }
    }

    let mut members: Vec<Vec<u32>> = vec![Vec::new(); components.len()];
    for (i, cross) in crosses.iter().enumerate() {
        members[component_of[cross.center as usize]].push(i as u32);
    }
    let mut remaining = Remaining::new(crosses, points.len());
    let mut cycles = Vec::with_capacity(order.len());
    let count = order.len();
    for (i, component) in order.into_iter().enumerate() {
        let subcrosses = &members[component];
        if subcrosses.is_empty() {
            continue;
        }
        let of_area = || subcrosses.iter().map(|&c| &crosses[c as usize]);
        let starting_corner = match (start, end) {
            (Some(s), _) if i == 0 => get_corner(s, of_area(), points)?,
            (_, Some(e)) if i == count - 1 => get_corner(e, of_area(), points)?,
            _ => {
                // a good corner belonging to only one cross, to avoid starting inside the shape
                let corners = || of_area().flat_map(|c| c.good_points());
                corners().find(|&c| remaining.count_at(c) == 1).or_else(|| corners().last()).unwrap_or(0)
            }
        };
        let mut cycle = std::mem::take(&mut travel);
        cycle.extend(build_simple_cycles(&mut remaining, subcrosses.len(), starting_corner, repeats));
        cycles.push(cycle);
    }
    Ok(cycles)
}

/// `_build_simple_cycles`: one walk from `start` through all crosses
/// connected to it.
fn build_simple_cycles(remaining: &mut Remaining, count: usize, start: PointId, repeats: usize) -> Vec<PointId> {
    let crosses = remaining.crosses;
    let Some(&first) = remaining.by_good[start as usize].first().or_else(|| remaining.by_bad[start as usize].first()) else {
        return Vec::new();
    };
    let mut path: VecDeque<PointId> = crosses[first as usize].cycle_from(start, repeats).into();
    remaining.remove(first);
    let mut left = count - 1;

    while left > 0 {
        let before = left;
        // round trips from good points, wherever the walk passes one
        let mut new_path = VecDeque::with_capacity(path.len());
        while let Some(current) = path.pop_front() {
            new_path.push_back(current);
            for cross in remaining.by_good[current as usize].clone() {
                for q in crosses[cross as usize].cycle_from(current, repeats).into_iter().rev() {
                    path.push_front(q);
                }
                remaining.remove(cross);
                left -= 1;
            }
        }
        path = new_path;
        // none left: one from a bad point, then look again
        if left > 0 {
            if let Some(at) = path.iter().position(|&q| !remaining.by_bad[q as usize].is_empty()) {
                let cross = remaining.by_bad[path[at] as usize][0];
                let rest = path.split_off(at + 1);
                path.extend(crosses[cross as usize].cycle_from(path[at], repeats));
                path.extend(rest);
                remaining.remove(cross);
                left -= 1;
            }
        }
        if left == before {
            break;
        }
    }
    path.push_front(start);
    path.into()
}

// ---------------------------------------------------------------------------
// half crosses

/// `half_cross_stitch(...)`: `original_shape` keeps the grid in place when the
/// shape had to be split up.
fn half_cross_stitch(p: &CrossStitchParams, shape: &Geometry, start: Option<Point>, end: Option<Point>, bean_repeats: i64, original_shape: Option<&Geometry>, depth: usize) -> Result<Vec<Vec<Stitch>>> {
    let grid = CrossGeometries::new(p, shape, original_shape)?;
    if grid.crosses.is_empty() {
        return Ok(Vec::new());
    }
    let diagonals: Vec<Vec<Point>> = grid
        .crosses
        .iter()
        .map(|c| if p.method.contains("flipped") { [c.corners[3], c.corners[1]] } else { [c.corners[0], c.corners[2]] })
        .map(|d| segmentize(&d, p.max_stitch_length))
        .collect();
    // a small buffer connects cells that only touch at corners
    let squares = grid.crosses.into_iter().map(|c| c.square).collect();
    let outline = Geometry::create_geometry_collection(squares)?.unary_union()?.buffer(0.00001, 16)?;
    let mut outlines = multi_polygon_members(&outline, 0.0)?;
    if outlines.len() > 1 && depth < 8 {
        return half_cross_multiple(p, outlines, start, end, bean_repeats, shape, depth + 1);
    }
    if outlines.is_empty() {
        return Ok(Vec::new());
    }
    let outline = outlines.swap_remove(0);
    let merged = kernel::multi_line_string(&diagonals)?.line_merge()?;
    let segments = ensure_multi_line_string_points(&merged, 0.0)?;
    let stitches = lines_to_stitches(&segments, &outline, p.max_stitch_length, bean_repeats, start, end)?;
    Ok(if stitches.is_empty() { Vec::new() } else { vec![stitches] })
}

/// `cross_stitch_multiple(...)`: the separate parts of the outline in turn.
fn half_cross_multiple(p: &CrossStitchParams, outlines: Vec<Geometry>, start: Option<Point>, end: Option<Point>, bean_repeats: i64, original: &Geometry, depth: usize) -> Result<Vec<Vec<Stitch>>> {
    let start_point = start.map(kernel::point).transpose()?;
    let mut shapes: Vec<(f64, Geometry)> = Vec::with_capacity(outlines.len());
    for s in outlines {
        let key = match &start_point {
            Some(sp) => s.distance(sp)?,
            None => s.get_x_min()?,
        };
        shapes.push((key, s));
    }
    shapes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut start = start;
    let mut stitches: Vec<Vec<Stitch>> = Vec::new();
    for (i, (_, polygon)) in shapes.iter().enumerate() {
        let end = match shapes.get(i + 1) {
            Some((_, next)) => Some(kernel::nearest_points(polygon, next)?.0),
            None => end,
        };
        stitches.extend(half_cross_stitch(p, polygon, start, end, bean_repeats, Some(original), depth)?);
        if let Some(last) = stitches.last().and_then(|s| s.last()) {
            start = Some(last.point());
        }
    }
    Ok(stitches)
}

fn lines_to_stitches(segments: &[Vec<Point>], shape: &Geometry, max_stitch_length: f64, bean_repeats: i64, start: Option<Point>, end: Option<Point>) -> Result<Vec<Stitch>> {
    let outlines = Outlines::new(shape)?;
    let mut infos: Vec<SegmentInfo> = Vec::new();
    let mut graph = build_fill_stitch_graph(&outlines, segments, start, end, &mut infos)?;
    if graph.has_no_edges() {
        return fallback(shape, max_stitch_length, 0.2);
    }
    if !graph.is_connected() {
        // the largest connected component, the first of equally large ones
        let components = graph.connected_components();
        let largest = components.iter().rev().max_by_key(|c| c.len());
        if let Some(c) = largest {
            graph = graph.subgraph_copy(c);
        }
    }
    graph_make_valid(&mut graph)?;
    let travel_graph = build_travel_graph(&graph, shape, &outlines, 0.0, false, &mut infos)?;
    let path = find_stitch_path(&graph, &travel_graph, start, end, false)?;

    // `path_to_stitches`
    let path: Vec<PathEdge> = collapse_sequential_outline_edges(&path, &graph);
    let mut stitches: Vec<Stitch> = Vec::new();
    if let Some(first) = path.first().filter(|e| e.key != SEGMENT) {
        stitches.push(Stitch::at(first.a));
    }
    for edge in &path {
        if !edge.is_segment() {
            stitches.extend(travel(shape, &travel_graph, edge, max_stitch_length, 0.2, false, false)?);
            continue;
        }
        let info = match (graph.node_id(edge.a), graph.node_id(edge.b)) {
            (Some(a), Some(b)) => graph.edge_data(a, b, SEGMENT).and_then(|d| d.segment).and_then(|i| infos.get(i as usize)),
            _ => None,
        };
        let Some(info) = info else { continue };
        let mut row = info.geometry.clone();
        if row.first() != Some(&edge.a) {
            row.reverse();
        }
        // a row sewn a second time to get somewhere is travel
        let original = edge.key == SEGMENT;
        let n = row.len();
        stitches.extend(row.into_iter().enumerate().map(|(i, q)| {
            let mut tags = if original { Tags::CROSS_STITCH | Tags::FILL_ROW } else { Tags::TRAVEL };
            if original && i == 0 {
                tags.add(Tags::FILL_ROW_START);
            }
            if original && i + 1 == n {
                tags.add(Tags::FILL_ROW_END);
            }
            Stitch::tagged(q, tags)
        }));
    }
    if bean_repeats >= 1 {
        stitches = bean_stitch_ignoring_tags(&stitches, &[bean_repeats], Tags::TRAVEL | Tags::FILL_ROW_START);
    }
    Ok(stitches)
}
