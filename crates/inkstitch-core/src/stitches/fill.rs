//! Row ("grating") fill helpers and the legacy fill (port of
//! `lib/stitches/fill.py` from Ink/Stitch v3.3.0, GPL-3.0-or-later).
//!
//! `intersect_region_with_grating` cuts a shape into parallel rows,
//! `stitch_row` stitches one row with staggered needle positions. Both are
//! shared by tatami fill, its underlay and the legacy fill.

use crate::error::Result;
use crate::geom::{Point, PIXELS_PER_MM};
use crate::kernel::{self, Geom, Geometry, GeometryTypes};
use crate::plan::{Stitch, Tags};
use crate::stitches::running_stitch::{py_mod, split_segment_random_phase};
use std::f64::consts::PI;

/// One row piece: the coordinates of a LineString of the intersection of a
/// grating line with the shape (usually two points).
pub type Segment = Vec<Point>;

/// "east": the direction to the right along a row.
pub fn east(angle: f64) -> Point {
    Point::new(1.0, 0.0).rotate(-angle)
}

pub fn north(angle: f64) -> Point {
    east(angle).rotate(PI / 2.0)
}

fn row_num(point: Point, angle: f64, row_spacing: f64) -> f64 {
    (point.dot(north(angle)) / row_spacing).round_ties_even()
}

fn adjust_stagger(stitch: Point, angle: f64, row_spacing: f64, max_stitch_length: f64, staggers: f64) -> Point {
    let staggers = if staggers == 0.0 { 1.0 } else { staggers };
    let this_row_num = row_num(stitch, angle, row_spacing);
    let stagger_phase = py_mod(this_row_num / staggers, 1.0);
    let stagger_offset = stagger_phase * max_stitch_length;
    let offset = py_mod(stitch.dot(east(angle)) - stagger_offset, max_stitch_length);
    stitch - east(angle) * offset
}

/// `stitch_row(stitches, beg, end, angle, row_spacing, max_stitch_length,
/// staggers, skip_last, enable_random_stitch_length, random_sigma, random_seed)`.
#[allow(clippy::too_many_arguments)]
pub fn stitch_row(
    stitches: &mut Vec<Stitch>,
    beg: Point,
    end: Point,
    angle: f64,
    row_spacing: f64,
    max_stitch_length: f64,
    staggers: f64,
    skip_last: bool,
    enable_random_stitch_length: bool,
    random_sigma: f64,
    random_seed: &str,
) {
    if end == beg {
        stitches.push(Stitch::tagged(beg, Tags::FILL_ROW_START));
        return;
    }
    let beg_stitch = Stitch::tagged(beg, Tags::FILL_ROW_START);
    stitches.push(beg_stitch);

    if enable_random_stitch_length {
        for p in split_segment_random_phase(beg, end, max_stitch_length, random_sigma, random_seed) {
            stitches.push(Stitch::tagged(p, Tags::FILL_ROW));
        }
    } else {
        let row_direction = (end - beg).unit_py();
        let segment_length = (end - beg).length();

        // (Ink/Stitch appends the first stitch a second time here.)
        stitches.push(beg_stitch);

        let mut first_stitch = adjust_stagger(beg, angle, row_spacing, max_stitch_length, staggers);
        // we might have chosen our first stitch just outside this row, so move back in
        if (first_stitch - beg).dot(row_direction) < 0.0 {
            first_stitch += row_direction * max_stitch_length;
        }
        let mut offset = (first_stitch - beg).length();
        while offset < segment_length {
            stitches.push(Stitch::tagged(beg + row_direction * offset, Tags::FILL_ROW));
            offset += max_stitch_length;
        }
    }

    let last = stitches.last().map(|s| s.point()).unwrap_or(beg);
    if (end - last).length() > 0.1 * PIXELS_PER_MM && !skip_last {
        stitches.push(Stitch::tagged(end, Tags::FILL_ROW_END));
    } else if let Some(s) = stitches.last_mut() {
        s.add_tag(Tags::FILL_ROW_END);
    }
}

/// Bounds (minx, miny, maxx, maxy) of a geometry's vertices after
/// `shapely.affinity.rotate(shape, angle, origin='center', use_radians=True)`;
/// only the y range is needed.
fn rotated_y_bounds<G: Geom>(shape: &G, angle: f64) -> Result<(f64, f64)> {
    let (minx, miny, maxx, maxy) = kernel::bounds(shape)?;
    let mut cosp = angle.cos();
    let mut sinp = angle.sin();
    if cosp.abs() < 2.5e-16 {
        cosp = 0.0;
    }
    if sinp.abs() < 2.5e-16 {
        sinp = 0.0;
    }
    let x0 = (minx + maxx) / 2.0;
    let y0 = (miny + maxy) / 2.0;
    let yoff = y0 - x0 * sinp - y0 * cosp;
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for ring in all_rings(shape)? {
        for p in ring {
            let y = (sinp * p.x + cosp * p.y) + yoff;
            lo = lo.min(y);
            hi = hi.max(y);
        }
    }
    Ok((lo, hi))
}

/// Vertex lists of every ring/line of a (multi)polygon or line geometry.
fn all_rings<G: Geom>(g: &G) -> Result<Vec<Vec<Point>>> {
    use GeometryTypes::*;
    let mut out = Vec::new();
    match g.geometry_type()? {
        Polygon => {
            if !g.is_empty()? {
                let (ext, holes) = kernel::polygon_rings(g)?;
                out.push(ext);
                out.extend(holes);
            }
        }
        LineString | LinearRing | Point => out.push(kernel::coords(g)?),
        _ => {
            for i in 0..g.get_num_geometries()? {
                out.extend(all_rings(&g.get_geometry_n(i)?)?);
            }
        }
    }
    Ok(out)
}

/// `intersect_region_with_grating(shape, angle, row_spacing,
/// end_row_spacing=None, flip=False)`: rows of segments, each row sorted by
/// the distance of its first point from the bounding box's upper left.
pub fn intersect_region_with_grating<G: Geom>(
    shape: &G,
    angle: f64,
    row_spacing: f64,
    end_row_spacing: Option<f64>,
    flip: bool,
) -> Result<Vec<Vec<Segment>>> {
    let (minx, miny, maxx, maxy) = kernel::bounds(shape)?;
    let upper_left = Point::new(minx, miny);
    let lower_right = Point::new(maxx, maxy);
    let length = (upper_left - lower_right).length();
    let half_length = length / 2.0;

    let direction = Point::new(-1.0, 0.0).rotate(-angle);
    let normal = direction.rotate(-PI / 2.0);
    let center = Point::new((minx + maxx) / 2.0, (miny + maxy) / 2.0);

    let (mut start, mut end) = rotated_y_bounds(shape, angle)?;
    start -= center.y;
    end -= center.y;

    let height = (end - start).abs();
    if height == 0.0 || !height.is_finite() || row_spacing.is_nan() || row_spacing <= 0.0 {
        return Ok(Vec::new());
    }

    start -= py_mod(start + normal.dot(center), row_spacing);

    let mut current_row_y = start;
    let mut rows = Vec::new();
    while current_row_y < end {
        let p0 = center + normal * current_row_y + direction * half_length;
        let p1 = center + normal * current_row_y - direction * half_length;
        let grating_line = kernel::line_string(&[p0, p1])?;
        let res = grating_line.intersection(shape)?;

        let mut runs: Vec<Segment> = match res.geometry_type()? {
            GeometryTypes::MultiLineString | GeometryTypes::GeometryCollection => {
                let mut runs = Vec::new();
                for i in 0..res.get_num_geometries()? {
                    let g = res.get_geometry_n(i)?;
                    if g.geometry_type()? == GeometryTypes::LineString {
                        runs.push(kernel::coords(&g)?);
                    }
                }
                runs
            }
            GeometryTypes::Point | GeometryTypes::MultiPoint => Vec::new(),
            _ if res.is_empty()? => Vec::new(),
            _ => vec![kernel::coords(&res)?],
        };

        if !runs.is_empty() {
            // stable sort, like Python's list.sort
            let key = |seg: &Segment| (seg[0] - upper_left).length();
            runs.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal));
            if flip {
                runs.reverse();
                for run in &mut runs {
                    run.reverse();
                }
            }
            rows.push(runs);
        }

        match end_row_spacing {
            Some(ers) if ers != 0.0 => {
                current_row_y += row_spacing + (ers - row_spacing) * ((current_row_y - start) / height);
            }
            _ => current_row_y += row_spacing,
        }
    }
    Ok(rows)
}

// ---------------------------------------------------------------------------
// legacy fill

/// `legacy_fill(shape, angle, row_spacing, end_row_spacing, max_stitch_length,
/// flip, reverse, staggers, skip_last)`: one stitch list per contiguous patch.
#[allow(clippy::too_many_arguments)]
pub fn legacy_fill(
    shape: &Geometry,
    angle: f64,
    row_spacing: f64,
    end_row_spacing: Option<f64>,
    max_stitch_length: f64,
    flip: bool,
    reverse: bool,
    staggers: f64,
    skip_last: bool,
) -> Result<Vec<Vec<Stitch>>> {
    let rows_of_segments = intersect_region_with_grating(shape, angle, row_spacing, end_row_spacing, flip)?;
    let groups_of_segments = pull_runs(rows_of_segments, shape, row_spacing, end_row_spacing)?;
    let mut stitches: Vec<Vec<Stitch>> = groups_of_segments
        .iter()
        .map(|group| section_to_stitches(group, angle, row_spacing, max_stitch_length, staggers, skip_last))
        .collect();
    if reverse {
        stitches.reverse();
        for s in &mut stitches {
            s.reverse();
        }
    }
    Ok(stitches)
}

fn section_to_stitches(group: &[Segment], angle: f64, row_spacing: f64, max_stitch_length: f64, staggers: f64, skip_last: bool) -> Vec<Stitch> {
    let mut stitches = Vec::new();
    let mut swap = false;
    for segment in group {
        // (beg, end) = segment: a row with more than two points would raise in Python.
        let (mut beg, mut end) = (segment[0], segment[segment.len() - 1]);
        if swap {
            std::mem::swap(&mut beg, &mut end);
        }
        stitch_row(&mut stitches, beg, end, angle, row_spacing, max_stitch_length, staggers, skip_last, false, 0.0, "");
        swap = !swap;
    }
    stitches
}

fn is_same_run(segment1: &Segment, segment2: &Segment, shape: &Geometry, row_spacing: f64, end_row_spacing: Option<f64>) -> Result<bool> {
    let line1 = kernel::line_string(segment1)?;
    let line2 = kernel::line_string(segment2)?;
    let mut spacing = row_spacing;
    if let Some(e) = end_row_spacing {
        spacing = spacing.max(e);
    }
    if line1.distance(&line2)? > spacing * 1.1 {
        return Ok(false);
    }
    let s1e = segment1[segment1.len() - 1];
    let s2e = segment2[segment2.len() - 1];
    let quad = kernel::polygon(&[segment1[0], s1e, s2e, segment2[0], segment1[0]], &[])?;
    let quad_area = quad.area()?;
    let intersection_area = shape.intersection(&quad)?.area()?;
    Ok(intersection_area / quad_area >= 0.9)
}

fn pull_runs(rows: Vec<Vec<Segment>>, shape: &Geometry, row_spacing: f64, end_row_spacing: Option<f64>) -> Result<Vec<Vec<Segment>>> {
    let mut rows = rows;
    let mut runs = Vec::new();
    while !rows.is_empty() {
        let mut run: Vec<Segment> = Vec::new();
        let mut prev: Option<Segment> = None;
        for row in rows.iter_mut() {
            let first = row[0].clone();
            if let Some(p) = &prev {
                if !is_same_run(p, &first, shape, row_spacing, end_row_spacing)? {
                    break;
                }
            }
            run.push(first.clone());
            prev = Some(first);
            row.remove(0);
        }
        runs.push(run);
        rows.retain(|r| !r.is_empty());
    }
    Ok(runs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grating_of_square() {
        let sq = kernel::polygon(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0), Point::new(0.0, 10.0)], &[]).unwrap();
        let rows = intersect_region_with_grating(&sq, 0.0, 1.0, None, false).unwrap();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|r| r.len() == 1));
    }
}
