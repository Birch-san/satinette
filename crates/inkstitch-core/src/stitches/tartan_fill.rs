//! Tartan fill: warp and weft stripes, each sewn as every other block of rows,
//! so that where they cross the colours mix as in the woven cloth (port of
//! `lib/stitches/tartan_fill.py` from Ink/Stitch v3.3.0, GPL-3.0-or-later).
//!
//! Rows run diagonally over the whole pattern. Of every `2 * rows_per_thread`
//! rows, half belong to the warp and half to the weft; each is cut by the
//! stripes of its direction, joined at the stripes' edges to one line that
//! runs down the stripe, and routed colour by colour as a circular fill is.
//! Stripes too thin to fill become running stitch, sewn after the fills.

use super::circular_fill::path_to_stitches;
use super::linear_gradient_fill::remove_start_end_travel;
use super::running_stitch::bean_stitch_ignoring_tags;
use super::tatami_fill::{build_fill_stitch_graph, build_travel_graph, find_stitch_path, graph_make_valid, Outlines, SegmentInfo};
use super::utils::stitches::apply_stitches;
use crate::design::Color;
use crate::error::{Error, Result};
use crate::geom::{Point, Polyline, PIXELS_PER_MM};
use crate::kernel::{self, Geom, Geometry, GeometryTypes};
use crate::plan::{Stitch, Tags};
use crate::tartan::{entry, stripes_to_shapes, ByColor, ColorShapes, TartanSettings};
use crate::utils::geometry::{ensure_multi_line_string_points, line_length, rotation, segmentize};
use geos::JoinStyle;

/// The FillStitch properties the tartan fill reads (px, unless noted).
#[derive(Clone, Debug)]
pub struct TartanParams {
    pub settings: TartanSettings,
    /// Of the rows, against the stripes, in degrees.
    pub tartan_angle: f64,
    /// Of the fill, in radians (for its travel).
    pub angle: f64,
    pub row_spacing: f64,
    pub max_stitch_length: f64,
    pub staggers: f64,
    pub running_stitch_length: f64,
    pub running_stitch_tolerance: f64,
    pub rows_per_thread: usize,
    /// 0: plain rows.
    pub herringbone_width: f64,
    pub bean_stitch_repeats: Vec<i64>,
    pub skip_last: bool,
    pub stop_at_ending_point: bool,
}

/// A colour block; `runs` for the lines of thin stripes (`tartan_run`).
pub struct TartanGroup {
    pub color: Color,
    pub stitches: Vec<Stitch>,
    pub runs: bool,
}

type Bounds = (f64, f64, f64, f64);

/// `tartan_fill(fill, outline, starting_point, ending_point)`
pub fn tartan_fill(p: &TartanParams, outline: &Geometry, mut starting_point: Option<Point>, ending_point: Option<Point>) -> Result<Vec<TartanGroup>> {
    let s = &p.settings;
    let (warp, weft) = s.stripes();
    let center = rotation_center(outline)?;
    let dimensions = get_dimensions(p, outline, center)?;
    // The pattern is laid out over all of `dimensions`, whatever the shape
    // uses of it. Far more points than any design has is a slip in a setting.
    let (width, height) = (dimensions.2 - dimensions.0, dimensions.3 - dimensions.1);
    let row_length = if p.herringbone_width > 0.0 { p.herringbone_width.min(width) } else { width };
    let points = (height + p.herringbone_width.max(0.0)) / p.row_spacing * (width / row_length) * (row_length / p.max_stitch_length + 2.0);
    if !(points < 1e7) {
        return Err(Error::Other("The pattern of this tartan is too large to work out. Look for a setting that is far too high (rows per thread, offset, scale) or too low (herringbone width).".into()));
    }
    let warp_shapes = stripes_to_shapes(&warp, dimensions, outline, center, s, false)?;
    let weft_shapes = stripes_to_shapes(&weft, dimensions, outline, center, s, true)?;

    let (warp_lines, weft_lines) = if p.herringbone_width > 0.0 {
        let blocks = generate_herringbone_lines(p, dimensions, center)?;
        let (warp, weft) = split_herringbone_warp_weft(&blocks, p.rows_per_thread, p.running_stitch_length)?;
        (herringbone_warp(p, &warp, &warp_shapes, outline)?, herringbone_weft(p, &weft, &weft_shapes, outline)?)
    } else {
        let (warp, weft) = split_warp_weft(&generate_tartan_lines(p, dimensions, center)?, p.rows_per_thread);
        let (warp, weft) = (multi_line(&warp)?, multi_line(&weft)?);
        (color_segments(p, &warp, &warp_shapes, outline, false, false)?, color_segments(p, &weft, &weft_shapes, outline, true, false)?)
    };

    let mut fills: ByColor<Vec<Polyline>> = Vec::new();
    for (color, lines) in warp_lines.into_iter().chain(weft_lines) {
        entry(&mut fills, color).extend(lines);
    }
    // `_get_color_runs`
    let mut runs: ByColor<Vec<Polyline>> = Vec::new();
    for (shapes, stitch_length) in [(&warp_shapes, p.running_stitch_length), (&weft_shapes, p.max_stitch_length)] {
        for (color, group) in shapes.iter().filter(|(_, g)| !g.lines.is_empty()) {
            entry(&mut runs, *color).extend(group.lines.iter().map(|l| segmentize(l, stitch_length)));
        }
    }
    sort_fills_and_strokes(&mut fills, &mut runs);

    let outlines = Outlines::new(outline)?;
    let mut groups = fill_groups(p, outline, &outlines, &fills, starting_point, ending_point)?;
    if !p.stop_at_ending_point {
        starting_point = last_point(&groups).or(starting_point);
    }
    groups.extend(run_groups(p, outline, &outlines, &runs, starting_point, ending_point)?);
    Ok(groups)
}

fn last_point(groups: &[TartanGroup]) -> Option<Point> {
    groups.last().and_then(|g| g.stitches.last()).map(|s| s.point())
}

/// `sort_fills_and_strokes`: lines are sewn last, so that no fill covers them;
/// but the last fill whose colour has lines as well is sewn right before
/// them, to save a thread change.
fn sort_fills_and_strokes(fills: &mut ByColor<Vec<Polyline>>, strokes: &mut ByColor<Vec<Polyline>>) {
    let Some(fill) = fills.iter().rposition(|(c, _)| strokes.iter().any(|(k, _)| k == c)) else {
        return;
    };
    let last = fills.remove(fill);
    if let Some(stroke) = strokes.iter().position(|(c, _)| *c == last.0) {
        let first = strokes.remove(stroke);
        strokes.insert(0, first);
    }
    fills.push(last);
}

/// `_get_rotation_center(outline)`: the middle of the bounding box, by way of
/// GEOS's centroid of its diagonal (for the same rounding).
fn rotation_center(outline: &Geometry) -> Result<Point> {
    let (minx, miny, maxx, maxy) = kernel::bounds(outline)?;
    let diagonal = kernel::line_string(&[Point::new(minx, miny), Point::new(maxx, maxy)])?;
    Ok(kernel::point_coords(&diagonal.get_centroid()?)?)
}

/// `_get_dimensions(...)`: a rectangle that covers the shape however the
/// pattern is turned.
fn get_dimensions(p: &TartanParams, outline: &Geometry, center: Point) -> Result<Bounds> {
    let radius = minimum_bounding_radius(outline)?;
    let (warp_width, weft_width) = p.settings.widths();
    let extra = (warp_width * PIXELS_PER_MM).max(weft_width * PIXELS_PER_MM).max(2.0 * p.row_spacing * p.rows_per_thread as f64);
    Ok((
        center.x - radius - extra - p.settings.offset_x.abs() * PIXELS_PER_MM,
        center.y - radius - extra - p.settings.offset_y.abs() * PIXELS_PER_MM,
        center.x + radius + extra,
        center.y + radius + extra,
    ))
}

/// shapely's `minimum_bounding_radius(shape)`: of the smallest circle around
/// it. The `geos` crate does not bind that function, so this is a port of the
/// algorithm of GEOS 3.13.1 (`MinimumBoundingCircle.cpp`,
/// `Triangle::circumcentre`; LGPL-2.1, (c) Refractions Research, Vivid
/// Solutions), rather than one of our own, for the sake of the last bits: the
/// whole pattern is laid out from the radius, and where travel along the
/// outline puts its stitches turns on whether points are on it exactly.
fn minimum_bounding_radius(shape: &Geometry) -> Result<f64> {
    let hull = shape.convex_hull()?;
    if hull.geometry_type()? != GeometryTypes::Polygon {
        return Ok(hull.length()? / 2.0);
    }
    let mut pts = kernel::polygon_rings(&hull)?.0;
    pts.pop();
    let Some(&first) = pts.first() else { return Ok(0.0) };
    let least = |of: &dyn Fn(Point) -> f64, not: &[Point]| {
        let mut best = (f64::INFINITY, first);
        for &q in pts.iter().filter(|q| !not.contains(q)) {
            let v = of(q);
            if v < best.0 {
                best = (v, q);
            }
        }
        best.1
    };
    // the angle a-tail-b
    let angle_between = |a: Point, tail: Point, b: Point| {
        let angle = |to: Point| (to.y - tail.y).atan2(to.x - tail.x);
        let d = (angle(a) - angle(b)).abs();
        if d > std::f64::consts::PI { 2.0 * std::f64::consts::PI - d } else { d }
    };
    let is_obtuse = |a: Point, tail: Point, b: Point| (a.x - tail.x) * (b.x - tail.x) + (a.y - tail.y) * (b.y - tail.y) < 0.0;

    // the lowest point, and the one seen from it at the least angle to the x axis
    let mut p = least(&|q| q.y, &[]);
    let mut q = least(&|r| (r.y - p.y).abs() / ((r.x - p.x) * (r.x - p.x) + (r.y - p.y) * (r.y - p.y)).sqrt(), &[p]);
    for _ in 0..=pts.len() {
        let r = least(&|r| angle_between(p, r, q), &[p, q]);
        if is_obtuse(p, r, q) {
            break;
        } else if is_obtuse(r, p, q) {
            p = r;
        } else if is_obtuse(r, q, p) {
            q = r;
        } else {
            // the circle through all three
            let (ax, ay, bx, by) = (p.x - r.x, p.y - r.y, q.x - r.x, q.y - r.y);
            let det = |a: f64, b: f64, c: f64, d: f64| a * d - b * c;
            let denom = 2.0 * det(ax, ay, bx, by);
            let (a2, b2) = (ax * ax + ay * ay, bx * bx + by * by);
            let center = Point::new(r.x - det(ay, a2, by, b2) / denom, r.y + det(ax, a2, bx, b2) / denom);
            return Ok(center.distance(p));
        }
    }
    Ok(Point::new((p.x + q.x) / 2.0, (p.y + q.y) / 2.0).distance(p))
}

/// Rows between two lines, point by point, with staggered stitches.
fn staggered_rows(p: &TartanParams, left: &[Point], right: &[Point]) -> Result<Vec<Polyline>> {
    left.iter()
        .zip(right)
        .enumerate()
        .map(|(i, (&a, &b))| {
            // both ends are kept, or the sorting would go wrong
            let mut row = vec![a];
            row.extend(apply_stitches(&[a, b], &[p.max_stitch_length], p.staggers, p.row_spacing, i as i64, None)?);
            row.push(b);
            Ok(row)
        })
        .collect()
}

/// `_generate_herringbone_lines(...)`: the blocks whose rows slope one way,
/// and those whose rows slope the other.
fn generate_herringbone_lines(p: &TartanParams, (mut minx, miny, maxx, maxy): Bounds, center: Point) -> Result<[Vec<Vec<Polyline>>; 2]> {
    let width = p.herringbone_width;
    let turn = rotation(p.settings.rotate, center);
    let mut blocks = [Vec::new(), Vec::new()];
    let mut odd = true;
    while minx < maxx {
        odd = !odd;
        let right = minx + width;
        let level = |x: f64| [Point::new(x, miny), Point::new(x, maxy + width)];
        let raised = |x: f64| [Point::new(x, miny - width), Point::new(x, maxy)];
        let (left_line, right_line) = if odd { (level(minx), raised(right)) } else { (raised(minx), level(right)) };
        let rows = staggered_rows(p, &segmentize(&left_line, p.row_spacing), &segmentize(&right_line, p.row_spacing))?;
        let rows = rows.into_iter().map(|row| row.into_iter().map(&turn).collect()).collect();
        blocks[if odd { 0 } else { 1 }].push(rows);
        // a little space makes merging the lines easier (no spots with four line ends)
        minx += width + 0.005;
    }
    Ok(blocks)
}

/// `_generate_tartan_lines(...)`
fn generate_tartan_lines(p: &TartanParams, (minx, miny, maxx, maxy): Bounds, center: Point) -> Result<Vec<Polyline>> {
    let turn = rotation(p.settings.rotate + p.tartan_angle, center);
    let side = |x: f64| segmentize(&[turn(Point::new(x, miny)), turn(Point::new(x, maxy))], p.row_spacing);
    staggered_rows(p, &side(minx), &side(maxx))
}

/// `_split_warp_weft(lines, rows_per_thread)`
fn split_warp_weft(lines: &[Polyline], rows_per_thread: usize) -> (Vec<Polyline>, Vec<Polyline>) {
    let mut warp = Vec::new();
    let mut weft = Vec::new();
    for i in 0..rows_per_thread.min(lines.len()) {
        warp.extend(lines.iter().skip(i).step_by(rows_per_thread * 2).cloned());
        weft.extend(lines.iter().skip(i + rows_per_thread).step_by(rows_per_thread * 2).cloned());
    }
    (sort_lines(warp), sort_lines(weft))
}

/// `_sort_lines(lines)`: by first coordinate, every second one reversed.
fn sort_lines(mut lines: Vec<Polyline>) -> Vec<Polyline> {
    lines.sort_by(|a, b| a[0].x.total_cmp(&b[0].x).then(a[0].y.total_cmp(&b[0].y)));
    for line in lines.iter_mut().skip(1).step_by(2) {
        line.reverse();
    }
    lines
}

/// `_split_herringbone_warp_weft(...)`: warp rows, and weft rows joined at
/// alternate ends, per block.
#[allow(clippy::type_complexity)]
fn split_herringbone_warp_weft(blocks: &[Vec<Vec<Polyline>>; 2], rows_per_thread: usize, stitch_length: f64) -> Result<(Vec<Vec<Polyline>>, Vec<Vec<Polyline>>)> {
    let mut warp_blocks = Vec::new();
    let mut weft_blocks: Vec<Vec<Polyline>> = Vec::new();
    for (i, blocks) in blocks.iter().enumerate() {
        for block in blocks {
            let (a, b) = split_warp_weft(block, rows_per_thread);
            let (warp, weft) = if i == 0 { (a, b) } else { (b, a) };
            warp_blocks.push(warp);
            weft_blocks.push(weft);
        }
    }
    let mut connected_weft = Vec::new();
    // (a block of fewer than two rows ends in the last row of the block before it, as in Ink/Stitch)
    let mut last: Option<Polyline> = None;
    for rows in weft_blocks {
        let mut connected: Vec<Polyline> = Vec::new();
        for w in rows.windows(2) {
            let (Some(&a), Some(&b)) = (w[0].last(), w[1].first()) else { continue };
            connected.push(w[0].clone());
            connected.push(segmentize(&[a, b], stitch_length));
            last = Some(w[1].clone());
        }
        connected.extend(last.clone());
        connected_weft.push(merge(&connected)?);
    }
    Ok((warp_blocks, connected_weft))
}

/// A MultiLineString, which may be empty.
fn multi_line(lines: &[Polyline]) -> Result<Geometry> {
    let lines = lines.iter().filter(|l| l.len() > 1).map(|l| kernel::line_string(l)).collect::<kernel::GResult<Vec<_>>>()?;
    Ok(if lines.is_empty() { Geometry::create_empty_collection(GeometryTypes::MultiLineString)? } else { Geometry::create_multiline_string(lines)? })
}

/// shapely `line_merge(MultiLineString(lines))`
fn line_merge(lines: &[Polyline]) -> Result<Geometry> {
    Ok(multi_line(lines)?.line_merge()?)
}

/// As [`line_merge`], as a list of lines.
fn merge(lines: &[Polyline]) -> Result<Vec<Polyline>> {
    Ok(ensure_multi_line_string_points(&line_merge(lines)?, 0.0)?)
}

/// `_get_herringbone_color_segments(...)` of the warp.
fn herringbone_warp(p: &TartanParams, blocks: &[Vec<Polyline>], shapes: &ByColor<ColorShapes>, outline: &Geometry) -> Result<ByColor<Vec<Polyline>>> {
    let mut out: ByColor<Vec<Polyline>> = Vec::new();
    for block in blocks {
        for (color, segments) in color_segments(p, &line_merge(block)?, shapes, outline, false, true)? {
            entry(&mut out, color).extend(segments);
        }
    }
    Ok(out)
}

/// `_get_herringbone_color_segments(...)` of the weft, and
/// `_get_weft_herringbone_color_segments(...)`: the weft of a herringbone runs
/// across its blocks, so its pieces are joined from block to block.
fn herringbone_weft(p: &TartanParams, blocks: &[Vec<Polyline>], shapes: &ByColor<ColorShapes>, outline: &Geometry) -> Result<ByColor<Vec<Polyline>>> {
    let mut by_block: ByColor<Vec<Vec<Polyline>>> = Vec::new();
    for block in blocks {
        for (color, segments) in color_segments(p, &line_merge(block)?, shapes, outline, true, true)? {
            entry(&mut by_block, color).push(segments);
        }
    }

    let mut out: ByColor<Vec<Polyline>> = Vec::new();
    for (color, blocks) in by_block {
        let Some((_, group)) = shapes.iter().find(|(c, _)| *c == color) else { continue };
        let mut blocks: Vec<(Geometry, Vec<Polyline>)> =
            blocks.into_iter().map(|lines| Ok((multi_line(&lines)?.get_centroid()?, lines))).collect::<Result<_>>()?;
        let mut color_lines: Vec<Polyline> = Vec::new();
        for polygon in &group.polygons {
            let mut normal = Geom::clone(polygon)?;
            normal.normalize()?;
            let ring = kernel::polygon_rings(&normal)?.0;
            if ring.len() < 4 {
                continue;
            }
            let meets = |a: Point, b: Point| -> Result<bool> { Ok(kernel::line_string(&[a, b])?.intersects(outline)?) };
            let mut top = [ring[0], ring[1]];
            let mut bottom = [ring[3], ring[2]];
            let mut crosses = meets(top[0], top[1])? || meets(bottom[0], bottom[1])?;
            if !crosses && ring.len() > 4 {
                top = [ring[1], ring[2]];
                bottom = [ring[4], ring[3]];
                crosses = meets(top[0], top[1])? || meets(bottom[0], bottom[1])?;
            }

            // blocks in their order along the stripe
            let bottom_line = kernel::line_string(&bottom)?;
            let mut keyed = Vec::with_capacity(blocks.len());
            for block in blocks {
                keyed.push((bottom_line.project(&block.0)?, block));
            }
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
            blocks = keyed.into_iter().map(|k| k.1).collect();

            let mut lines: Vec<Polyline> = Vec::new();
            for line in blocks.iter().flat_map(|b| &b.1) {
                if kernel::line_string(line)?.intersects(&normal)? {
                    lines.push(line.clone());
                }
            }
            if lines.is_empty() {
                continue;
            }
            color_lines.extend(lines.iter().cloned());
            if crosses {
                color_lines.extend(weft_connectors(&lines, top, bottom, p.running_stitch_length)?);
            }
        }

        // The herringbone is likely to be as wide as a stripe or a part of it.
        // Then pieces may end up apart after merging, so the weft moves aside a little.
        let merged: Vec<Polyline> = merge(&color_lines)?.into_iter().map(|l| l.into_iter().map(|q| Point::new(q.x + 0.00123, q.y + 0.00123)).collect()).collect();
        let cut = ensure_multi_line_string_points(&multi_line(&merged)?.intersection(outline)?, 0.0)?;
        entry(&mut out, color).extend(cut);
    }
    Ok(out)
}

/// `_get_weft_herringbone_connectors(...)`
fn weft_connectors(lines: &[Polyline], mut top: [Point; 2], mut bottom: [Point; 2], stitch_length: f64) -> Result<Vec<Polyline>> {
    let mut connectors: Vec<Polyline> = Vec::new();
    let mut previous_end: Option<Point> = None;
    for line in lines.iter().rev() {
        let (Some(&(mut start)), Some(&(mut end))) = (line.first(), line.last()) else { continue };
        let Some(previous) = previous_end else {
            // turn the stripe's edges to run with the lines
            if kernel::line_string(&top)?.project_normalized(&kernel::point(start)?)? > 0.5 {
                top.reverse();
                bottom.reverse();
            }
            let edge = kernel::line_string(&top)?;
            if edge.project(&kernel::point(start)?)? > edge.project(&kernel::point(end)?)? {
                std::mem::swap(&mut start, &mut end);
            }
            previous_end = Some(end);
            continue;
        };
        let (top_edge, bottom_edge) = (kernel::line_string(&top)?, kernel::line_string(&bottom)?);
        let at_top = |q: Point| -> Result<bool> {
            let q = kernel::point(q)?;
            Ok(q.distance(&top_edge)? <= q.distance(&bottom_edge)?)
        };
        let previous_at_top = at_top(previous)?;
        if previous_at_top != at_top(start)? {
            std::mem::swap(&mut start, &mut end);
        }
        if previous != start {
            let side = if previous_at_top { -0.0001 } else { 0.0001 };
            let connector = kernel::line_string(&[previous, start])?.offset_curve(side, 8, JoinStyle::Round, 5.0)?;
            let connector = ensure_multi_line_string_points(&connector, 0.0)?.into_iter().next().unwrap_or_default();
            if let (Some(&a), Some(&b)) = (connector.first(), connector.last()) {
                connectors.push(vec![previous, a]);
                connectors.push(segmentize(&connector, stitch_length));
                connectors.push(vec![b, start]);
            }
        }
        previous_end = Some(end);
    }
    Ok(connectors)
}

/// `_get_tartan_color_segments(...)`
fn color_segments(p: &TartanParams, lines: &Geometry, shapes: &ByColor<ColorShapes>, outline: &Geometry, weft: bool, herringbone: bool) -> Result<ByColor<Vec<Polyline>>> {
    let mut out: ByColor<Vec<Polyline>> = Vec::new();
    if lines.is_empty()? {
        return Ok(out);
    }
    let boundary = outline.boundary()?;
    for (color, group) in shapes {
        for polygon in &group.polygons {
            let segments = segment_lines(p, polygon, lines, outline, &boundary, weft, herringbone)?;
            if !segments.is_empty() {
                entry(&mut out, *color).extend(segments);
            }
        }
    }
    Ok(out)
}

/// `_get_segment_lines(...)`: the rows within a stripe, joined where they end
/// inside the shape; each result starts and ends at the outline.
fn segment_lines(p: &TartanParams, polygon: &Geometry, lines: &Geometry, outline: &Geometry, boundary: &Geometry, weft: bool, herringbone: bool) -> Result<Vec<Polyline>> {
    if !lines.intersects(polygon)? {
        return Ok(Vec::new());
    }
    let rows = ensure_multi_line_string_points(&lines.intersection(polygon)?, 0.5)?;
    let mut segments: Vec<Polyline> = Vec::with_capacity(rows.len() * 2);
    let mut previous: Option<Point> = None;
    for row in rows {
        let (Some(&start), Some(&end)) = (row.first(), row.last()) else { continue };
        segments.push(row);
        if let Some(from) = previous.filter(|&q| q != start) {
            // `_get_connector`: not where either end is at the outline
            if kernel::point(from)?.distance(boundary)? > 0.005 && kernel::point(start)?.distance(boundary)? > 0.005 {
                segments.push(segmentize(&[from, start], p.running_stitch_length));
            }
        }
        previous = Some(end);
    }
    if segments.is_empty() {
        return Ok(Vec::new());
    }
    let mut merged = line_merge(&segments)?;
    if !(herringbone && weft) {
        merged = merged.intersection(outline)?;
    }
    if !herringbone {
        merged = connect_lines_to_outline(p, &merged, outline, boundary, weft)?;
    }
    Ok(ensure_multi_line_string_points(&merged, 0.0)?)
}

/// `_connect_lines_to_outline(...)`: line ends within the shape are led to the
/// outline (which comes up only with rows nearly along or across the stripes).
fn connect_lines_to_outline(p: &TartanParams, lines: &Geometry, outline: &Geometry, boundary: &Geometry, weft: bool) -> Result<Geometry> {
    let mut lines = ensure_multi_line_string_points(lines, 0.0)?;
    let mut connectors = Vec::new();
    for line in &lines {
        for end in line.first().into_iter().chain(line.last()) {
            let point = kernel::point(*end)?;
            if point.intersects(outline)? && point.distance(boundary)? > 0.05 {
                connectors.extend(connect_point_to_outline(p, *end, &point, outline, boundary, weft)?);
            }
        }
    }
    lines.extend(connectors);
    line_merge(&lines)
}

/// `_connect_point_to_outline(...)`: along the stripe to the nearest outline.
fn connect_point_to_outline(p: &TartanParams, at: Point, point: &Geometry, outline: &Geometry, boundary: &Geometry, weft: bool) -> Result<Option<Polyline>> {
    let scale = point.hausdorff_distance(outline)? * 2.0;
    // `_get_angled_line_from_point`, scaled about its middle as shapely does
    let angle = (if weft { p.settings.rotate } else { p.settings.rotate + 90.0 }).to_radians();
    let to = Point::new(at.x + angle.cos(), at.y + angle.sin());
    let middle = |a: f64, b: f64| (a.max(b) + a.min(b)) / 2.0;
    let (x0, y0) = (middle(at.x, to.x), middle(at.y, to.y));
    let grown = |q: Point| Point::new(scale * q.x + (x0 - x0 * scale), scale * q.y + (y0 - y0 * scale));
    let hits = boundary.intersection(&kernel::line_string(&[grown(at), grown(to)])?)?;
    if hits.is_empty()? {
        return Ok(None);
    }
    let (nearest, _) = kernel::nearest_points(&hits, point)?;
    Ok(Some(segmentize(&[at, nearest], p.running_stitch_length)))
}

/// `_get_fill_stitch_groups(...)`
fn fill_groups(p: &TartanParams, shape: &Geometry, outlines: &Outlines, colors: &ByColor<Vec<Polyline>>, starting_point: Option<Point>, ending_point: Option<Point>) -> Result<Vec<TartanGroup>> {
    let corner = kernel::polygon_rings(shape)?.0.get(1).copied();
    let mut start = starting_point.or(corner);
    let end = ending_point.or(corner);
    let mut groups: Vec<TartanGroup> = Vec::new();
    for (color, lines) in colors {
        if !p.stop_at_ending_point {
            start = last_point(&groups).or(start);
        }
        let segments: Vec<Polyline> = lines.iter().filter(|l| l.len() > 1).cloned().collect();
        if segments.is_empty() {
            continue;
        }
        if let Some(mut stitches) = route(p, shape, outlines, &segments, start, end)? {
            if !p.stop_at_ending_point {
                stitches = remove_start_end_travel(stitches, true, true);
            }
            groups.push(TartanGroup { color: *color, stitches, runs: false });
        }
    }
    Ok(groups)
}

/// `_get_run_stitch_groups(...)`
fn run_groups(p: &TartanParams, shape: &Geometry, outlines: &Outlines, colors: &ByColor<Vec<Polyline>>, mut start: Option<Point>, end: Option<Point>) -> Result<Vec<TartanGroup>> {
    let mut groups: Vec<TartanGroup> = Vec::new();
    for (color, lines) in colors {
        if !p.stop_at_ending_point {
            start = last_point(&groups).or(start);
        }
        // lines shorter than 0.5 mm are left out
        let segments: Vec<Polyline> = lines.iter().filter(|l| line_length(l) > 0.5 * PIXELS_PER_MM).cloned().collect();
        if segments.is_empty() {
            continue;
        }
        if let Some(stitches) = route(p, shape, outlines, &segments, start, end)? {
            let stitches = bean_stitch_ignoring_tags(&stitches, &p.bean_stitch_repeats, Tags::TRAVEL);
            groups.push(TartanGroup { color: *color, stitches, runs: true });
        }
    }
    Ok(groups)
}

/// The routing of `_segments_to_stitch_group(...)`.
fn route(p: &TartanParams, shape: &Geometry, outlines: &Outlines, segments: &[Polyline], start: Option<Point>, end: Option<Point>) -> Result<Option<Vec<Stitch>>> {
    let mut infos: Vec<SegmentInfo> = Vec::new();
    let mut graph = build_fill_stitch_graph(outlines, segments, start, end, &mut infos)?;
    if graph.has_no_edges() {
        return Ok(None);
    }
    graph_make_valid(&mut graph)?;
    let mut travel_graph = build_travel_graph(&graph, shape, outlines, p.angle, false, &mut infos)?;
    let path = find_stitch_path(&graph, &travel_graph, start, end, false)?;
    let stitches = path_to_stitches(shape, &path, &mut travel_graph, &graph, &infos, p.running_stitch_length, p.running_stitch_tolerance, p.skip_last, false)?;
    Ok(Some(stitches))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smallest_circle() {
        let p = Point::new;
        let r = |pts: &[Point]| minimum_bounding_radius(&kernel::polygon(pts, &[]).unwrap()).unwrap();
        assert!((r(&[p(0.0, 0.0), p(4.0, 0.0), p(2.0, 1.0)]) - 2.0).abs() < 1e-12);
        assert!((r(&[p(0.0, 0.0), p(3.0, 0.0), p(3.0, 4.0), p(0.0, 4.0)]) - 2.5).abs() < 1e-12);
        assert!((r(&[p(0.0, 0.0), p(3.0, 0.0), p(6.0, 0.0)]) - 3.0).abs() < 1e-12);
        let circle: Vec<Point> = (0..997).map(|i| (i as f64).sin_cos()).map(|(s, c)| p(7.0 + 5.0 * c, 5.0 * s - 2.0)).collect();
        assert!((r(&circle) - 5.0).abs() < 1e-3);
        // the points themselves are the check
        let cloud: Vec<Point> = (0..500).map(|i| i as f64).map(|i| p((i * 12.9898).sin() * 40.0, (i * 78.233).sin() * 25.0)).collect();
        let radius = r(&cloud);
        let widest = cloud.iter().flat_map(|a| cloud.iter().map(move |b| a.distance(*b))).fold(0.0, f64::max);
        assert!(radius >= widest / 2.0 - 1e-9 && radius <= widest / 3f64.sqrt() + 1e-9, "{radius} {widest}");
    }
}
