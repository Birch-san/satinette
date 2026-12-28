//! Linear-referencing and affine helpers used by the satin column code.
//!
//! Everything here reproduces the arithmetic of the library call the Python
//! makes (GEOS `LengthIndexedLine`, `shapely.ops.substring`,
//! `shapely.affinity.scale/rotate`) on plain point lists, so the hot loops of
//! the satin generator need no FFI and still give the same numbers.

use crate::geom::Point;
use crate::utils::geometry::{line_interpolate, line_length, point_segment_distance};

/// A polyline with its cumulative segment lengths, for repeated
/// `interpolate(…, normalized=True)` calls (GEOS-identical arithmetic: the
/// running total is the same left-to-right sum GEOS accumulates).
#[derive(Clone, Debug)]
pub struct IndexedLine {
    pub points: Vec<Point>,
    /// `cum[i]` = length before segment `i`; `cum[n-1]` = total length.
    cum: Vec<f64>,
    seg: Vec<f64>,
}

impl IndexedLine {
    pub fn new(points: Vec<Point>) -> IndexedLine {
        let mut cum = Vec::with_capacity(points.len());
        let mut seg = Vec::with_capacity(points.len().saturating_sub(1));
        let mut total = 0.0;
        cum.push(total);
        for w in points.windows(2) {
            let l = w[1].distance(w[0]);
            seg.push(l);
            total += l;
            cum.push(total);
        }
        IndexedLine { points, cum, seg }
    }

    #[inline]
    pub fn length(&self) -> f64 {
        self.cum.last().copied().unwrap_or(0.0)
    }

    /// shapely `line.interpolate(distance)`.
    pub fn interpolate(&self, distance: f64) -> Point {
        let Some(&first) = self.points.first() else {
            return Point::default();
        };
        let mut length = distance;
        if length < 0.0 {
            length += self.length();
        }
        if length <= 0.0 {
            return first;
        }
        // first segment i with cum[i] + seg[i] > length, i.e. cum[i + 1] > length
        let i = self.cum[1..].partition_point(|&c| c <= length);
        if i >= self.seg.len() {
            return self.points[self.points.len() - 1];
        }
        let frac = (length - self.cum[i]) / self.seg[i];
        let (p0, p1) = (self.points[i], self.points[i + 1]);
        if frac <= 0.0 {
            p0
        } else if frac >= 1.0 {
            p1
        } else {
            Point::new((p1.x - p0.x) * frac + p0.x, (p1.y - p0.y) * frac + p0.y)
        }
    }

    /// shapely `line.interpolate(fraction, normalized=True)`.
    #[inline]
    pub fn interpolate_normalized(&self, fraction: f64) -> Point {
        self.interpolate(fraction * self.length())
    }
}

/// shapely `line.project(point)` (GEOS `LengthIndexOfPoint::indexOf`).
pub fn project(line: &[Point], p: Point) -> f64 {
    let mut min_distance = f64::INFINITY;
    let mut pt_measure = -1.0;
    let mut segment_start = 0.0;
    for w in line.windows(2) {
        let (p0, p1) = (w[0], w[1]);
        let seg_distance = point_segment_distance(p, p0, p1);
        let seg_length = p0.distance(p1);
        let proj = if p == p0 {
            0.0
        } else if p == p1 {
            1.0
        } else if p0 == p1 {
            0.0
        } else {
            let dx = p1.x - p0.x;
            let dy = p1.y - p0.y;
            let len2 = dx * dx + dy * dy;
            ((p.x - p0.x) * dx + (p.y - p0.y) * dy) / len2
        };
        let measure = if proj <= 0.0 {
            segment_start
        } else if proj <= 1.0 {
            segment_start + proj * seg_length
        } else {
            segment_start + seg_length
        };
        if seg_distance < min_distance && measure > -1.0 {
            pt_measure = measure;
            min_distance = seg_distance;
        }
        segment_start += seg_length;
    }
    pt_measure
}

/// `shapely.ops.substring(line, start, end)` (not normalised). Returns a
/// single point where shapely returns a `Point`.
pub fn substring(line: &[Point], start_dist: f64, end_dist: f64) -> Vec<Point> {
    let length = line_length(line);
    let (mut start_dist, mut end_dist) = (start_dist, end_dist);

    if start_dist == end_dist {
        return vec![line_interpolate(line, start_dist)];
    } else if start_dist >= length && end_dist >= length {
        return vec![line_interpolate(line, length)];
    } else if -start_dist >= length && -end_dist >= length {
        return vec![line_interpolate(line, 0.0)];
    }

    if start_dist < 0.0 && 0.0 < end_dist && start_dist.abs() + end_dist == length {
        return vec![line_interpolate(line, end_dist)];
    } else if end_dist < 0.0 && 0.0 < start_dist && end_dist.abs() + start_dist == length {
        return vec![line_interpolate(line, start_dist)];
    }

    let start_point = line_interpolate(line, start_dist);
    let end_point = line_interpolate(line, end_dist);

    if start_dist < 0.0 {
        start_dist += length;
    }
    if end_dist < 0.0 {
        end_dist += length;
    }

    let reverse = start_dist > end_dist;
    if reverse {
        std::mem::swap(&mut start_dist, &mut end_dist);
    }
    if start_dist < 0.0 {
        start_dist = 0.0;
    }

    let mut out = Vec::with_capacity(line.len() + 1);
    out.push(if reverse { end_point } else { start_point });

    let mut current = 0.0;
    for w in line.windows(2) {
        if start_dist < current && current < end_dist {
            out.push(w[0]);
        } else if current >= end_dist {
            break;
        }
        let dx = w[1].x - w[0].x;
        let dy = w[1].y - w[0].y;
        current += (dx * dx + dy * dy).sqrt();
    }

    if reverse {
        out.push(start_point);
        out.reverse();
    } else {
        out.push(end_point);
    }
    out
}

/// `shapely.ops.substring(line, start, end, normalized=True)`.
pub fn substring_normalized(line: &[Point], start: f64, end: f64) -> Vec<Point> {
    let length = line_length(line);
    if start == end {
        return vec![line_interpolate(line, start * length)];
    } else if start >= 1.0 && end >= 1.0 {
        return vec![line_interpolate(line, length)];
    } else if -start >= 1.0 && -end >= 1.0 {
        return vec![line_interpolate(line, 0.0)];
    }
    substring(line, start * length, end * length)
}

fn bbox_center(points: &[Point]) -> Point {
    let mut min = Point::new(f64::INFINITY, f64::INFINITY);
    let mut max = Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in points {
        min.x = min.x.min(p.x);
        min.y = min.y.min(p.y);
        max.x = max.x.max(p.x);
        max.y = max.y.max(p.y);
    }
    Point::new((max.x + min.x) / 2.0, (max.y + min.y) / 2.0)
}

/// `shapely.affinity.scale(line, fact, fact, origin=…)`; `origin = None` is
/// shapely's default, the centre of the bounding box.
pub fn scale(points: &[Point], fact: f64, origin: Option<Point>) -> Vec<Point> {
    let o = origin.unwrap_or_else(|| bbox_center(points));
    let xoff = o.x - o.x * fact;
    let yoff = o.y - o.y * fact;
    points.iter().map(|p| Point::new(fact * p.x + 0.0 * p.y + xoff, 0.0 * p.x + fact * p.y + yoff)).collect()
}

/// `shapely.affinity.rotate(line, 90)` about the centre of the bounding box.
pub fn rotate90(points: &[Point]) -> Vec<Point> {
    let o = bbox_center(points);
    // cos(pi/2) is snapped to 0 by shapely, sin is 1
    let (cosp, sinp) = (0.0, 1.0);
    let xoff = o.x - o.x * cosp + o.y * sinp;
    let yoff = o.y - o.x * sinp - o.y * cosp;
    points.iter().map(|p| Point::new(cosp * p.x + -sinp * p.y + xoff, sinp * p.x + cosp * p.y + yoff)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_matches_plain() {
        let pts = vec![Point::new(0.0, 0.0), Point::new(3.0, 4.0), Point::new(3.0, 10.0), Point::new(-2.0, 10.5)];
        let l = IndexedLine::new(pts.clone());
        assert_eq!(l.length(), line_length(&pts));
        for i in -5..40 {
            let d = i as f64 * 0.61;
            assert_eq!(l.interpolate(d), line_interpolate(&pts, d), "d={d}");
        }
    }

    #[test]
    fn substring_cases() {
        let l = vec![Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0)];
        assert_eq!(substring(&l, 5.0, 15.0), vec![Point::new(5.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 5.0)]);
        assert_eq!(substring(&l, 15.0, 5.0), vec![Point::new(10.0, 5.0), Point::new(10.0, 0.0), Point::new(5.0, 0.0)]);
        assert_eq!(substring(&l, 0.0, 0.0), vec![Point::new(0.0, 0.0)]);
        assert_eq!(substring(&l, 2.0, -2.0), vec![Point::new(2.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 8.0)]);
        assert_eq!(project(&l, Point::new(12.0, 5.0)), 15.0);
    }
}
