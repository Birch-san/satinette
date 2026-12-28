//! Port of Ink/Stitch `lib/stitches/utils/stitches.py` (GPL-3.0-or-later).

use crate::error::Result;
use crate::geom::{self, Point};
use crate::kernel;
use crate::plan::Stitch;
use crate::utils::geometry::{line_interpolate, line_length, point_line_distance};

/// `apply_stitches(line, max_stitch_length, num_staggers, row_spacing,
/// row_num, threshold=None)`: place stitches every `max_stitch_length[0]`
/// along `line`, staggered by row, then re-insert corners of the line that
/// the stitched line would cut by more than `threshold` (default
/// `row_spacing / 2`).
///
/// Faithful quirk: Python computes `projections = [0] + np.arange(start,
/// length, stitch_length)`, which *adds* 0 to the array rather than
/// prepending a zero, so the line's start point is NOT included unless the
/// stagger offset is 0; likewise the end point is not added. With fewer than
/// two stitches the line's two end points are used instead.
pub fn apply_stitches(
    line: &[Point],
    max_stitch_length: &[f64],
    num_staggers: f64,
    row_spacing: f64,
    row_num: i64,
    threshold: Option<f64>,
) -> Result<Vec<Point>> {
    let (Some(&first), Some(&last), Some(&stitch_length)) = (line.first(), line.last(), max_stitch_length.first()) else {
        return Ok(line.to_vec());
    };
    // sanity check to avoid division by zero.
    let num_staggers = if num_staggers == 0.0 { 1.0 } else { num_staggers };
    let start = crate::stitches::running_stitch::py_mod(row_num as f64 / num_staggers, 1.0) * stitch_length;
    let length = line_length(line);

    // np.arange(start, stop, step): ceil((stop - start) / step) values. numpy
    // steps by what the second value has over the first, and multiplies and
    // adds in one rounding where the processor can (measured, on arm64).
    let step = (start + stitch_length) - start;
    let mut projections: Vec<f64> = Vec::new();
    if stitch_length > 0.0 {
        let count = ((length - start) / stitch_length).ceil();
        if count > 0.0 && count.is_finite() {
            projections = (0..count as u64).map(|i| (i as f64).mul_add(step, start)).collect();
        }
    }
    let mut points: Vec<Point> = projections.iter().map(|&d| line_interpolate(line, d)).collect();

    if points.len() < 2 {
        points = vec![first, last];
    }
    let stitched_line = points.clone();

    // stitched_line may round corners, which will look terrible. This finds the corners.
    let threshold = match threshold {
        Some(t) if t != 0.0 => t,
        _ => row_spacing / 2.0,
    };
    let simplified_points: Vec<Point> = if line.len() >= 2 {
        // preserve_topology=False: plain Douglas-Peucker in GEOS
        kernel::coords(&kernel::line_string(line)?.simplify(threshold)?)?
    } else {
        line.to_vec()
    };

    // Insert the corner points at their place along the line
    // (np.searchsorted side='left', np.insert before the original index).
    let mut extras: Vec<(usize, Point)> = Vec::new();
    for point in simplified_points {
        if point_line_distance(point, &stitched_line) > threshold {
            let projection = geom::project(line, point);
            let index = projections.partition_point(|&x| x < projection);
            extras.push((index, point));
        }
    }
    if !extras.is_empty() {
        // np.insert is stable for equal indices.
        extras.sort_by_key(|e| e.0);
        let mut merged = Vec::with_capacity(points.len() + extras.len());
        let mut e = extras.into_iter().peekable();
        for (i, p) in points.iter().enumerate() {
            while let Some(&(idx, extra)) = e.peek() {
                if idx <= i {
                    merged.push(extra);
                    e.next();
                } else {
                    break;
                }
            }
            merged.push(*p);
        }
        merged.extend(e.map(|(_, extra)| extra));
        points = merged;
    }

    Ok(points)
}

/// `filter_small_stitches(stitches, min_stitch_len=0.1)`: drop stitches not
/// more than `min_stitch_len` away from the last kept stitch.
pub fn filter_small_stitches(stitches: &[Stitch], min_stitch_len: Option<f64>) -> Vec<Stitch> {
    let Some(first) = stitches.first() else {
        return Vec::new();
    };
    let min_stitch_len = min_stitch_len.unwrap_or(0.1);

    let mut filtered = vec![*first];
    let mut last = first.point();
    for stitch in &stitches[1..] {
        let length = (stitch.point() - last).length();
        if length <= min_stitch_len {
            // duplicate stitch, skip this one
            continue;
        }
        last = stitch.point();
        filtered.push(*stitch);
    }
    filtered
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Point {
        Point::new(x, y)
    }

    #[test]
    fn stitches_and_corner() {
        let line = [p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0)];
        let out = apply_stitches(&line, &[4.0], 4.0, 1.0, 1, None).unwrap();
        // projections 1, 5, 9, 13, 17; corner (10,0) re-inserted before 13; the line start
        // (0,0) is more than the threshold from the stitched line and is inserted first.
        assert_eq!(out, vec![p(0.0, 0.0), p(1.0, 0.0), p(5.0, 0.0), p(9.0, 0.0), p(10.0, 0.0), p(10.0, 3.0), p(10.0, 7.0), p(10.0, 10.0)]);
    }

    #[test]
    fn small() {
        let s = [Stitch::new(0.0, 0.0), Stitch::new(0.05, 0.0), Stitch::new(0.2, 0.0)];
        assert_eq!(filter_small_stitches(&s, None).len(), 2);
    }
}
