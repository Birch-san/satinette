//! Circular fill: a double spiral around a target point, clipped to the
//! shape and routed like tatami fill (port of `lib/stitches/circular_fill.py`
//! from Ink/Stitch v3.3.0, GPL-3.0-or-later).

use super::contour_fill::make_fermat_spiral;
use super::graph::NodeId;
use super::running_stitch::{bean_stitch_ignoring_tags, even_running_stitch, running_stitch};
use super::tatami_fill::{
    build_fill_stitch_graph, build_travel_graph, collapse_sequential_outline_edges, fallback, find_stitch_path, graph_make_valid, travel, FillGraph,
    Outlines, PathEdge, SegmentInfo, SEGMENT,
};
use crate::error::Result;
use crate::geom::{substring, Point};
use crate::kernel::{self, Geom, Geometry, GeometryTypes};
use crate::plan::{Stitch, Tags};
use crate::utils::prng::join_args;

#[derive(Clone, Debug)]
pub struct CircularParams {
    pub angle: f64,
    pub row_spacing: f64,
    pub end_row_spacing: Option<f64>,
    pub staggers: f64,
    pub running_stitch_length: f64,
    pub running_stitch_tolerance: f64,
    pub bean_stitch_repeats: Vec<i64>,
    pub repeats: i64,
    pub skip_last: bool,
    pub starting_point: Option<Point>,
    pub ending_point: Option<Point>,
    pub underpath: bool,
    pub enable_random_stitch_length: bool,
    pub random_sigma: f64,
    pub random_seed: String,
}

fn circle(center: &Geometry, radius: f64) -> Result<Vec<Point>> {
    let disc = center.buffer(radius, 16)?;
    Ok(kernel::coords(&disc.get_exterior_ring()?)?)
}

/// `circular_fill(shape, angle, row_spacing, ...)`.
///
/// `target` is the centre point as a geometry: when it is the shape's
/// centroid it carries the shape's fixed precision model, so that (as in
/// shapely) the circles are buffered on that grid.
pub fn circular_fill(shape: &Geometry, target: &Geometry, p: &CircularParams) -> Result<Vec<Stitch>> {
    let center = target;
    let distance = shape.hausdorff_distance(center)?;
    let mut radius = p.row_spacing;
    let end_row_spacing = p.end_row_spacing.filter(|&e| e != 0.0);

    if radius > distance {
        // the shape is smaller than row_spacing: a simple circle of that size.
        // (Python passes the stitch length unwrapped here, which raises.)
        let pts = circle(center, radius)?;
        let stitches = even_running_stitch(&pts, &[p.running_stitch_length], p.running_stitch_tolerance)?;
        return Ok(apply_bean_stitch_and_repeats(stitches.into_iter().map(Stitch::at).collect(), p.repeats, &p.bean_stitch_repeats));
    }

    let mut circles: Vec<Vec<Point>> = vec![circle(center, 0.1)?];
    let stop_at_distance = distance + end_row_spacing.unwrap_or(p.row_spacing) * 2.0;
    while radius < stop_at_distance {
        circles.push(circle(center, radius)?);
        match end_row_spacing {
            Some(e) => radius += p.row_spacing + (e - p.row_spacing) * (radius / distance),
            None => radius += p.row_spacing,
        }
    }
    circles.reverse();

    let start = circles[0][0];
    let double_spiral = make_fermat_spiral(&circles, p.running_stitch_length, start)?;
    let intersection = kernel::line_string(&double_spiral)?.intersection(shape)?;

    if intersection.geometry_type()? == GeometryTypes::LineString {
        let path = kernel::coords(&intersection)?;
        let path = apply_start_end_commands(shape, path, p.starting_point, p.ending_point)?;
        let stitches = running_stitch(
            &path,
            &[p.running_stitch_length],
            p.running_stitch_tolerance,
            p.enable_random_stitch_length,
            p.random_sigma,
            &p.random_seed,
        )?;
        return Ok(apply_bean_stitch_and_repeats(stitches.into_iter().map(Stitch::at).collect(), p.repeats, &p.bean_stitch_repeats));
    }

    let mut segments: Vec<Vec<Point>> = Vec::new();
    for n in 0..intersection.get_num_geometries()? {
        let line = intersection.get_geometry_n(n)?;
        if line.geometry_type()? != GeometryTypes::LineString {
            continue;
        }
        let coords = running_stitch(
            &kernel::coords(&line)?,
            &[p.running_stitch_length],
            p.running_stitch_tolerance,
            p.enable_random_stitch_length,
            p.random_sigma,
            &join_args(&[&p.random_seed, &n]),
        )?;
        segments.push(coords);
    }

    let result = route_rows(
        shape,
        &segments,
        p.starting_point,
        p.ending_point,
        p.angle,
        p.running_stitch_length,
        p.running_stitch_tolerance,
        p.skip_last,
        p.underpath,
        false,
    )?;
    Ok(apply_bean_stitch_and_repeats(result, p.repeats, &p.bean_stitch_repeats))
}

/// Sews rows already stitched along curves (each ending on the shape's
/// outline) as circular fill does: the tatami fill graph joins them, with
/// travel along the outline or under the rows.
#[allow(clippy::too_many_arguments)]
pub(crate) fn route_rows(
    shape: &Geometry,
    segments: &[Vec<Point>],
    starting_point: Option<Point>,
    ending_point: Option<Point>,
    angle: f64,
    running_stitch_length: f64,
    running_stitch_tolerance: f64,
    skip_last: bool,
    underpath: bool,
    paired: bool,
) -> Result<Vec<Stitch>> {
    let outlines = Outlines::new(shape)?;
    let mut infos: Vec<SegmentInfo> = Vec::new();
    let mut fill_graph = if paired {
        super::tatami_fill::build_fill_stitch_graph_paired(&outlines, segments, starting_point, ending_point, &mut infos)?
    } else {
        build_fill_stitch_graph(&outlines, segments, starting_point, ending_point, &mut infos)?
    };
    if fill_graph.has_no_edges() {
        return fallback(shape, running_stitch_length, running_stitch_tolerance);
    }
    if paired {
        super::tatami_fill::graph_make_valid_by_length(&mut fill_graph, &outlines, &infos)?;
    } else {
        graph_make_valid(&mut fill_graph)?;
    }

    let mut travel_graph = build_travel_graph(&fill_graph, shape, &outlines, angle, underpath, &mut infos)?;
    let path = find_stitch_path(&fill_graph, &travel_graph, starting_point, ending_point, underpath)?;
    path_to_stitches(shape, &path, &mut travel_graph, &fill_graph, &infos, running_stitch_length, running_stitch_tolerance, skip_last, underpath)
}

fn apply_bean_stitch_and_repeats(mut stitches: Vec<Stitch>, repeats: i64, bean_stitch_repeats: &[i64]) -> Vec<Stitch> {
    if bean_stitch_repeats.iter().any(|&r| r != 0) {
        stitches = bean_stitch_ignoring_tags(&stitches, bean_stitch_repeats, Tags::TRAVEL);
    }
    for i in 1..repeats {
        if i % 2 == 1 {
            let rev: Vec<Stitch> = stitches.iter().rev().copied().collect();
            stitches.extend(rev);
        } else {
            let copy = stitches.clone();
            stitches.extend(copy);
        }
    }
    stitches
}

fn apply_start_end_commands(shape: &Geometry, mut path: Vec<Point>, starting_point: Option<Point>, ending_point: Option<Point>) -> Result<Vec<Point>> {
    if starting_point.is_none() && ending_point.is_none() {
        return Ok(path);
    }
    let boundary = shape.boundary()?;
    let outline = if boundary.geometry_type()? == GeometryTypes::MultiLineString { Geom::clone(&boundary.get_geometry_n(0)?)? } else { boundary };
    let outline_pts = kernel::coords(&outline)?;
    let sequence = |a: Point, b: Point| -> Result<Vec<Point>> {
        let start_dist = outline.project(&kernel::point(a)?)?;
        let end_dist = outline.project(&kernel::point(b)?)?;
        Ok(substring(&outline_pts, start_dist, end_dist))
    };
    if let Some(sp) = starting_point {
        if let Some(&first) = path.first() {
            let mut start = sequence(sp, first)?;
            start.extend(path);
            path = start;
        }
    }
    if let Some(ep) = ending_point {
        if let Some(&last) = path.last() {
            let end = sequence(last, ep)?;
            path.extend(end);
        }
    }
    Ok(path)
}

/// `path_to_stitches(shape, path, travel_graph, fill_stitch_graph,
/// running_stitch_length, running_stitch_tolerance, skip_last, underpath)`
/// of circular_fill.py (also used by the linear gradient fill): segments are
/// stitched along their own geometry.
#[allow(clippy::too_many_arguments)]
pub(crate) fn path_to_stitches(
    shape: &Geometry,
    path: &[PathEdge],
    travel_graph: &mut FillGraph,
    fill_graph: &FillGraph,
    infos: &[SegmentInfo],
    running_stitch_length: f64,
    running_stitch_tolerance: f64,
    skip_last: bool,
    underpath: bool,
) -> Result<Vec<Stitch>> {
    let path = collapse_sequential_outline_edges(path, fill_graph);
    let mut stitches: Vec<Stitch> = Vec::new();
    if let Some(first) = path.first() {
        if !first.is_segment() {
            stitches.push(Stitch::tagged(first.a, Tags::TRAVEL));
        }
    }
    let segment_info = |a: Point, b: Point| -> Option<&SegmentInfo> {
        let (x, y): (NodeId, NodeId) = (fill_graph.node_id(a)?, fill_graph.node_id(b)?);
        let id = fill_graph.edge_data(x, y, SEGMENT)?.segment?;
        infos.get(id as usize)
    };
    for edge in &path {
        if edge.is_segment() {
            let Some(info) = segment_info(edge.a, edge.b) else {
                continue;
            };
            let mut geometry = info.geometry.clone();
            if geometry.first() != Some(&edge.a) {
                geometry.reverse();
            }
            let mut new_stitches: Vec<Stitch> = geometry.into_iter().map(Stitch::at).collect();
            if skip_last {
                new_stitches.pop();
            }
            stitches.extend(new_stitches);
            for &(u, v) in &info.underpath_edges {
                if let (Some(x), Some(y)) = (travel_graph.node_id(u), travel_graph.node_id(v)) {
                    travel_graph.remove_edge(x, y, super::graph::Key::Named(super::graph::Kind::Travel));
                }
            }
        } else {
            stitches.extend(travel(shape, travel_graph, edge, running_stitch_length, running_stitch_tolerance, skip_last, underpath)?);
        }
    }
    Ok(stitches)
}
