//! Running stitch: port of Ink/Stitch `lib/stitches/running_stitch.py`
//! (GPL-3.0-or-later, © Ink/Stitch authors).
//!
//! Function names and argument order follow the Python. Differences forced
//! by Rust:
//!
//! * Paths are `&[Point]`; results are `Vec<Point>`.
//! * `stitch_length` is always a slice (Python passes a list; a pattern of
//!   several lengths is cycled through).
//! * Python default arguments: [`running_stitch`] and [`even_running_stitch`]
//!   use the Python defaults (`min_stitch_length=0.1`, `adapt_to_length=True`);
//!   the `*_with` variants take them explicitly.
//! * Functions that can raise in Python (`ValueError` from the segment
//!   cutters, `TypeError`/`ZeroDivisionError` on degenerate input) return
//!   [`crate::error::Result`].
//! * Random seeds are pre-joined strings, see [`crate::utils::prng`].

use crate::error::{Error, Result};
use crate::geom::Point;
use crate::plan::{Stitch, Tags};
use crate::utils::geometry::{line_interpolate, line_interpolate_normalized, line_length};
use crate::utils::prng;
use std::f64::consts::{PI, TAU};

/// Python float `%` (result takes the sign of the divisor).
#[inline]
pub fn py_mod(a: f64, b: f64) -> f64 {
    let m = a % b;
    if m != 0.0 && ((m < 0.0) != (b < 0.0)) {
        m + b
    } else {
        m
    }
}

/// Linear interpolation between a and b by factor t: `(1 - t) * a + t * b`.
#[inline]
pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    (1.0 - t) * a + t * b
}

/// `split_segment_even_n(a, b, segments, jitter_sigma=0.0, random_seed=None)`:
/// the `segments - 1` interior points splitting `a..b` into n even parts,
/// optionally jittered (only when a seed is given).
pub fn split_segment_even_n(a: Point, b: Point, segments: i64, jitter_sigma: f64, random_seed: Option<&str>) -> Vec<Point> {
    if segments <= 1 {
        return Vec::new();
    }
    let line = [a, b];
    let n = segments as f64;
    let mut splits: Vec<f64> = (1..segments).map(|k| k as f64 / n).collect();
    if let Some(seed) = random_seed {
        let rolls = prng::n_uniform_floats(splits.len(), seed);
        let scale = jitter_sigma / n;
        for (s, r) in splits.iter_mut().zip(rolls) {
            let jitter = (r * 2.0) - 1.0;
            *s += jitter * scale;
        }
    }
    // sort the splits in case a bad roll transposes any of them
    splits.sort_by(|x, y| x.total_cmp(y));
    splits.into_iter().map(|x| line_interpolate_normalized(&line, x)).collect()
}

/// `split_segment_even_dist(a, b, max_length, jitter_sigma=0.0, random_seed=None)`:
/// split into the fewest even parts no longer than `max_length`.
pub fn split_segment_even_dist(a: Point, b: Point, max_length: f64, jitter_sigma: f64, random_seed: Option<&str>) -> Vec<Point> {
    let distance = a.distance(b);
    let segments = (distance / max_length).ceil();
    if !segments.is_finite() {
        // Python: ZeroDivisionError / OverflowError for max_length == 0.
        return Vec::new();
    }
    split_segment_even_n(a, b, segments as i64, jitter_sigma, random_seed)
}

/// `split_segment_random_phase(a, b, length, length_sigma, random_seed)`:
/// split with a random phase and per-stitch length variation.
pub fn split_segment_random_phase(a: Point, b: Point, length: f64, length_sigma: f64, random_seed: &str) -> Vec<Point> {
    let line = [a, b];
    let mut progress = length * prng::uniform_floats(&prng::join_seed(random_seed, "phase"))[0];
    let mut splits = vec![progress];
    let distance = line_length(&line);
    if progress >= distance {
        return Vec::new();
    }
    for x in prng::iter_uniform_floats(random_seed) {
        let step = length * (1.0 + length_sigma * (x - 0.5) * 2.0);
        progress += step;
        if progress >= distance || !progress.is_finite() {
            break;
        }
        if step <= 0.0 && splits.len() > 10_000_000 {
            // Non-advancing input (length <= 0) loops forever in Python.
            break;
        }
        splits.push(progress);
    }
    splits.into_iter().map(|x| line_interpolate(&line, x)).collect()
}

/// `split_segment_stagger_phase(a, b, segment_length, num_staggers,
/// this_segment_num, min_val=0, max_val=None)`: split with a phase staggered
/// by row number, for aligned patterns. Only splits strictly between
/// `min_val` and `max_val` (default: the segment length) are kept.
pub fn split_segment_stagger_phase(
    a: Point,
    b: Point,
    segment_length: f64,
    num_staggers: f64,
    this_segment_num: f64,
    min_val: f64,
    max_val: Option<f64>,
) -> Vec<Point> {
    let line = [a, b];
    let distance = line_length(&line);
    let stagger_phase = py_mod(this_segment_num / num_staggers, 1.0);
    let stagger_offset = stagger_phase * segment_length;
    let max_val = max_val.unwrap_or(distance);

    let mut out = Vec::new();
    if !(segment_length > 0.0) {
        // Python would loop forever.
        return out;
    }
    let mut progress = stagger_offset;
    while progress < distance {
        if progress > min_val && progress < max_val {
            out.push(line_interpolate(&line, progress));
        }
        progress += segment_length;
    }
    out
}

/// Modular interval containing either the entire circle or less than half of it.
///
/// Partially based on <https://fgiesen.wordpress.com/2015/09/24/intervals-in-modular-arithmetic/>
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct AngleInterval {
    pub a: f64,
    pub b: f64,
    pub is_all: bool,
}

impl AngleInterval {
    pub fn new(a: f64, b: f64) -> AngleInterval {
        AngleInterval { a, b, is_all: false }
    }

    /// An interval containing all angles.
    pub fn all_angles() -> AngleInterval {
        AngleInterval { a: 0.0, b: TAU, is_all: true }
    }

    /// The angles under which a ball of radius `epsilon` centred at `p` is
    /// seen from the origin.
    pub fn from_ball(p: Point, epsilon: f64) -> AngleInterval {
        let d = p.length();
        if d <= epsilon {
            return AngleInterval::all_angles();
        }
        let center = p.angle();
        let delta = (epsilon / d).asin();
        AngleInterval::new(center - delta, center + delta)
    }

    /// The angles covered by segment `a..b` seen from the origin; `None` if
    /// the segment is radial (or passes through the origin's antipode).
    pub fn from_segment(a: Point, b: Point) -> Option<AngleInterval> {
        let angle_a = a.angle();
        let angle_b = b.angle();
        let diff = py_mod(angle_b - angle_a, TAU);
        if diff == 0.0 || diff == PI {
            None
        } else if diff < PI {
            // slightly larger than normal to avoid rounding error
            Some(AngleInterval::new(angle_a - 1e-6, angle_b + 1e-6))
        } else {
            Some(AngleInterval::new(angle_b - 1e-6, angle_a + 1e-6))
        }
    }

    #[inline]
    pub fn contains_angle(&self, angle: f64) -> bool {
        if self.is_all {
            return true;
        }
        py_mod(angle - self.a, TAU) <= py_mod(self.b - self.a, TAU)
    }

    #[inline]
    pub fn contains_point(&self, p: Point) -> bool {
        self.contains_angle(p.y.atan2(p.x))
    }

    /// Intersection, assuming each interval contains less than half the
    /// circle (or all of it). `None` when disjoint (or `other` is `None`).
    pub fn intersect(&self, other: Option<AngleInterval>) -> Option<AngleInterval> {
        let other = other?;
        if self.is_all {
            Some(other)
        } else if other.is_all {
            Some(*self)
        } else if self.contains_angle(other.a) {
            if other.contains_angle(self.b) {
                Some(AngleInterval::new(other.a, self.b))
            } else {
                Some(AngleInterval::new(other.a, other.b))
            }
        } else if other.contains_angle(self.a) {
            if self.contains_angle(other.b) {
                Some(AngleInterval::new(self.a, other.b))
            } else {
                Some(AngleInterval::new(self.a, self.b))
            }
        } else {
            None
        }
    }

    /// Cut segment `a..b` at the boundary of this interval (seen from
    /// `origin`). `Ok(None)` when the segment does not cross a boundary.
    pub fn cut_segment(&self, origin: Point, a: Point, b: Point) -> Result<Option<Point>> {
        if self.is_all {
            return Ok(None);
        }
        let Some(seg_arc) = AngleInterval::from_segment(a - origin, b - origin) else {
            return Ok(Some(a)); // b is exactly behind origin from a
        };
        if seg_arc.contains_angle(self.a) {
            cut_segment_with_angle(origin, self.a, a, b).map(Some)
        } else if seg_arc.contains_angle(self.b) {
            cut_segment_with_angle(origin, self.b, a, b).map(Some)
        } else {
            Ok(None)
        }
    }
}

/// Cut a segment at the intersection with a ray from `origin` at `angle`.
/// Assumes the crossing is inside the segment (error otherwise, like the
/// Python `ValueError`).
pub fn cut_segment_with_angle(origin: Point, angle: f64, a: Point, b: Point) -> Result<Point> {
    let p = a - origin;
    let d = b - a;
    let c = Point::new(angle.cos(), angle.sin());
    let t = (p.y * c.x - p.x * c.y) / (d.x * c.y - d.y * c.x);
    if t < -0.000001 || t > 1.000001 {
        return Err(Error::Other(format!("cut_segment_with_angle returned a parameter of {t}")));
    }
    Ok(a + d * t)
}

/// Cut a segment at the intersection with a circle of radius `r` centred at
/// `origin`. Assumes `a` is inside the circle and `b` outside.
pub fn cut_segment_with_circle(origin: Point, r: f64, a: Point, b: Point) -> Result<Point> {
    let p = a - origin;
    let d = b - a;
    // inner products
    let p2 = p.dot(p);
    let d2 = d.dot(d);
    let r2 = r * r;
    let pd = p.dot(d);
    // r2 = p2 + 2*pd*t + d2*t*t, quadratic formula
    let disc = pd * pd + r2 * d2 - p2 * d2;
    if disc < 0.0 || d2 == 0.0 {
        // Python: math domain error / ZeroDivisionError
        return Err(Error::Other("cut_segment_with_circle: segment does not cross the circle".into()));
    }
    let t = (disc.sqrt() - pd) / d2;
    if t < -0.000001 || t > 1.000001 {
        return Err(Error::Other(format!("cut_segment_with_circle returned a parameter of {t}")));
    }
    Ok(a + d * t)
}

/// Take a single stitch from `start` along `points[idx..]`, based on the
/// Zhao-Saalfeld sleeve-fitting simplification with an early stop at
/// `stitch_length`.
///
/// Returns `(stitch, next_idx)`: `(None, None)` when `idx` is past the end;
/// `(Some(last point), None)` when the rest of the path fits in one stitch;
/// otherwise the stitch position and the index of the first point not yet
/// consumed.
pub fn take_stitch(start: Point, points: &[Point], idx: usize, stitch_length: f64, tolerance: f64) -> Result<(Option<Point>, Option<usize>)> {
    if idx >= points.len() {
        return Ok((None, None));
    }

    let mut sleeve = AngleInterval::all_angles();
    let mut last = start;
    for i in idx..points.len() {
        let p = points[i];
        if sleeve.contains_point(p - start) {
            if start.distance(p) < stitch_length {
                // Python would crash on a later iteration if this were None
                // (cannot happen short of rounding trouble: p is inside both
                // intervals); keep the previous sleeve in that case.
                if let Some(s) = sleeve.intersect(Some(AngleInterval::from_ball(p - start, tolerance))) {
                    sleeve = s;
                }
                last = p;
                continue;
            } else {
                let cut = cut_segment_with_circle(start, stitch_length, last, p)?;
                return Ok((Some(cut), Some(i)));
            }
        } else {
            let Some(mut cut) = sleeve.cut_segment(start, last, p)? else {
                return Err(Error::Other("take_stitch: path leaves the tolerance sleeve without crossing its boundary".into()));
            };
            if start.distance(cut) > stitch_length {
                cut = cut_segment_with_circle(start, stitch_length, last, p)?;
            }
            return Ok((Some(cut), Some(i)));
        }
    }
    Ok((Some(points[points.len() - 1]), None))
}

fn check_lengths(stitch_length: &[f64]) -> Result<()> {
    if stitch_length.is_empty() {
        return Err(Error::Other("running stitch: empty stitch length list".into()));
    }
    Ok(())
}

/// `stitch_curve_evenly_strict(points, stitch_length, tolerance,
/// min_stitch_length, stitch_length_pos=0, stitch_distance_passed=0)`.
///
/// Splits a curve into stitches of the given length(s) *without* adapting
/// the length to the curve, carrying the distance already stitched over from
/// the previous curve so staggered rows keep their pattern. Includes the end
/// point but not the start point. Returns
/// `(stitches, stitch_length_pos, stitch_distance_passed)`.
pub fn stitch_curve_evenly_strict(
    points: &[Point],
    stitch_length: &[f64],
    tolerance: f64,
    min_stitch_length: f64,
    mut stitch_length_pos: usize,
    mut stitch_distance_passed: f64,
) -> Result<(Vec<Point>, usize, f64)> {
    if points.len() < 2 {
        return Ok((Vec::new(), stitch_length_pos, stitch_distance_passed));
    }
    check_lengths(stitch_length)?;
    let mut i: Option<usize> = Some(1);
    let mut last = points[0];
    let mut stitches: Vec<Point> = Vec::new();
    while let Some(idx) = i.filter(|&idx| idx < points.len()) {
        let mut stitch_len = stitch_length[stitch_length_pos % stitch_length.len()];

        if stitch_distance_passed + 1.0 < stitch_len {
            stitch_len -= stitch_distance_passed;
            stitch_len = stitch_len.max(0.1);
        }

        let (stitch, newidx) = take_stitch(last, points, idx, stitch_len, tolerance)?;
        if let Some(stitch) = stitch {
            let prev = stitches.last().copied();
            if prev.map_or(true, |prev| stitch.distance(prev) >= min_stitch_length) {
                if let Some(prev) = prev {
                    let distance_to_last_stitch = stitch.distance(prev);
                    if distance_to_last_stitch > stitch_length[stitch_length_pos % stitch_length.len()] + 0.001
                        && distance_to_last_stitch >= 2.0 * min_stitch_length
                    {
                        // we exceeded the maximum length and are able to split the stitch in half,
                        // keeping the original path in mind
                        let (split_stitch, _) = take_stitch(last, points, idx, distance_to_last_stitch / 2.0, tolerance)?;
                        if let Some(split_stitch) = split_stitch {
                            stitches.push(split_stitch);
                        }
                    }
                }
                // (skipped when minimum stitch length isn't met)
                stitches.push(stitch);
            }
            stitch_distance_passed += last.distance(stitch);
            // Remember the position within the intended stitch so short
            // stitches (at corners) don't break the row pattern.
            if stitch_distance_passed + 0.1 >= stitch_length[stitch_length_pos % stitch_length.len()] {
                stitch_distance_passed = 0.0;
                stitch_length_pos += 1;
                if stitch_length_pos >= stitch_length.len() {
                    stitch_length_pos = 0;
                }
            }
            i = newidx;
            last = stitch;
        }
    }
    let end = points[points.len() - 1];
    let distance_to_last_point = last.distance(end);
    if !stitches.is_empty() && distance_to_last_point < min_stitch_length {
        stitches.pop();
    }
    stitches.push(end);
    stitch_distance_passed += distance_to_last_point;
    Ok((stitches, stitch_length_pos, stitch_distance_passed))
}

/// `stitch_curve_evenly(points, stitch_length, tolerance, stitch_length_pos=0)`.
///
/// Splits a curve into stitches as close to even length as possible (the
/// length is re-derived before every stitch from the distance left), within
/// `tolerance` of the path. Includes the end point but not the start point.
/// Returns `(stitches, stitch_length_pos)`.
pub fn stitch_curve_evenly(points: &[Point], stitch_length: &[f64], tolerance: f64, mut stitch_length_pos: usize) -> Result<(Vec<Point>, usize)> {
    if points.len() < 2 {
        return Ok((Vec::new(), stitch_length_pos));
    }
    check_lengths(stitch_length)?;
    let mut dist_left = vec![0.0; points.len()];
    for j in (0..points.len() - 1).rev() {
        dist_left[j] = dist_left[j + 1] + points[j].distance(points[j + 1]);
    }

    let mut i: Option<usize> = Some(1);
    let mut last = points[0];
    let mut stitches: Vec<Point> = Vec::new();
    while let Some(idx) = i.filter(|&idx| idx < points.len()) {
        let d = last.distance(points[idx]) + dist_left[idx];
        if d == 0.0 {
            return Ok((stitches, stitch_length_pos));
        }
        let length = stitch_length[stitch_length_pos % stitch_length.len()];
        if length == 0.0 || !d.is_finite() {
            return Err(Error::Other("running stitch: stitch length must not be zero".into()));
        }
        // correction for rounding error
        let stitch_len = d / (d / length).ceil() + 0.000001;

        let (stitch, newidx) = take_stitch(last, points, idx, stitch_len, tolerance)?;
        i = newidx;
        if let Some(stitch) = stitch {
            stitches.push(stitch);
            last = stitch;
            stitch_length_pos += 1;
            if stitch_length_pos > stitch_length.len() - 1 {
                stitch_length_pos = 0;
            }
        }
    }
    Ok((stitches, stitch_length_pos))
}

/// `stitch_curve_randomly(points, stitch_length, tolerance,
/// stitch_length_sigma, random_seed, stitch_length_pos=0)`.
///
/// Splits a curve into stitches of random length in
/// `stitch_length * (1 ± sigma)`, with a randomised phase so the distribution
/// does not depend on direction. Includes the end point but not the start
/// point. Returns `(stitches, stitch_length_pos)`.
pub fn stitch_curve_randomly(
    points: &[Point],
    stitch_length: &[f64],
    tolerance: f64,
    stitch_length_sigma: f64,
    random_seed: &str,
    mut stitch_length_pos: usize,
) -> Result<(Vec<Point>, usize)> {
    if points.len() < 2 {
        return Ok((Vec::new(), stitch_length_pos));
    }
    check_lengths(stitch_length)?;
    let n = stitch_length.len();

    // Initialize stitch length bounds
    let mut min_stitch_length = f64::max(0.0, stitch_length[stitch_length_pos % n] * (1.0 - stitch_length_sigma));
    let mut max_stitch_length = stitch_length[stitch_length_pos % n] * (1.0 + stitch_length_sigma);

    let mut i: Option<usize> = Some(1);
    let mut last = points[0];
    let mut last_shortened = 0.0;
    let mut stitches: Vec<Point> = Vec::new();
    let mut rand_iter = prng::iter_uniform_floats(random_seed);
    while let Some(idx) = i.filter(|&idx| idx < points.len()) {
        if n > 1 {
            min_stitch_length = f64::max(0.0, stitch_length[stitch_length_pos % n] * (1.0 - stitch_length_sigma));
            max_stitch_length = stitch_length[stitch_length_pos % n] * (1.0 + stitch_length_sigma);
            stitch_length_pos += 1;
            if stitch_length_pos > n - 1 {
                stitch_length_pos = 0;
            }
        }

        let r = rand_iter.next().unwrap_or(0.5);
        // If the last stitch was shortened due to tolerance (or this is the first stitch),
        // reduce the lower length limit to randomize the phase. This prevents moiré and asymmetry.
        let stitch_len = lerp(last_shortened, 1.0, r) * lerp(min_stitch_length, max_stitch_length, r);

        let (stitch, newidx) = take_stitch(last, points, idx, stitch_len, tolerance)?;
        i = newidx;
        if let Some(stitch) = stitch {
            if stitch_len == 0.0 {
                // ZeroDivisionError in Python (a roll of exactly 0 on the first stitch).
                return Err(Error::Other("running stitch: random stitch length collapsed to zero".into()));
            }
            stitches.push(stitch);
            last_shortened = f64::min(last.distance(stitch) / stitch_len, 1.0);
            last = stitch;
        }
    }
    Ok((stitches, stitch_length_pos))
}

/// `path_to_curves(points, min_len)`: split a path at obvious corners (turn
/// of more than 45°) so they get stitched exactly. Consecutive curves share
/// their corner point. `min_len` is the minimum length a curve must have
/// before it may be split off, to avoid floods of corners in micro-messes.
pub fn path_to_curves(points: &[Point], min_len: f64) -> Vec<&[Point]> {
    if points.len() < 3 {
        return vec![points];
    }
    let mut curves = Vec::new();

    let mut last = 0;
    let mut last_seg = points[1] - points[0];
    let mut seg_len = last_seg.length();
    for i in 1..points.len() - 1 {
        // vectors of the last and next segments
        let a = last_seg;
        let b = points[i + 1] - points[i];
        let aabb = a.dot(a) * b.dot(b);
        let abab = a.dot(b) * a.dot(b).abs();

        // Test if the turn angle from vectors a to b is more than 45 degrees.
        // Optimized version of checking if cos(angle(a,b)) <= sqrt(0.5) and is defined
        if aabb > 0.0 && abab <= 0.5 * aabb {
            if seg_len >= min_len {
                curves.push(&points[last..=i]);
                last = i;
            }
            seg_len = 0.0;
        }

        if b.dot(b) > 0.0 {
            last_seg = b;
        }
        seg_len += b.length();
    }

    curves.push(&points[last..]);
    curves
}

/// `even_running_stitch(points, stitch_length, tolerance)` with the Python
/// defaults `min_stitch_length=0.1, adapt_to_length=True`.
pub fn even_running_stitch(points: &[Point], stitch_length: &[f64], tolerance: f64) -> Result<Vec<Point>> {
    even_running_stitch_with(points, stitch_length, tolerance, 0.1, true)
}

/// `even_running_stitch(points, stitch_length, tolerance, min_stitch_length,
/// adapt_to_length)`: turn a continuous path into a running stitch.
///
/// With `adapt_to_length` the stitches of each curve (between corners) are
/// made as even as possible including the first and last; without it the
/// given lengths are kept strictly ([`stitch_curve_evenly_strict`]) and
/// `min_stitch_length` filters short stitches. The first point is always the
/// first stitch. An empty path gives an empty result (Python: `None`).
pub fn even_running_stitch_with(
    points: &[Point],
    stitch_length: &[f64],
    tolerance: f64,
    min_stitch_length: f64,
    adapt_to_length: bool,
) -> Result<Vec<Point>> {
    let Some(&first) = points.first() else {
        return Ok(Vec::new());
    };
    let mut stitches = vec![first];
    let mut last_stitch_length_pos = 0;
    let mut stitch_distance_passed = 0.0;
    // Segments longer than twice tolerance are usually forced
    for curve in path_to_curves(points, 2.0 * tolerance) {
        if adapt_to_length {
            let (stitched_curve, pos) = stitch_curve_evenly(curve, stitch_length, tolerance, last_stitch_length_pos)?;
            last_stitch_length_pos = pos;
            stitches.extend(stitched_curve);
        } else {
            let (stitched_curve, pos, passed) =
                stitch_curve_evenly_strict(curve, stitch_length, tolerance, min_stitch_length, last_stitch_length_pos, stitch_distance_passed)?;
            last_stitch_length_pos = pos;
            stitch_distance_passed = passed;
            stitches.extend(stitched_curve);
        }
    }
    Ok(stitches)
}

/// `random_running_stitch(points, stitch_length, tolerance,
/// stitch_length_sigma, random_seed)`: running stitch with randomised phase
/// and stitch length (suitable for tightly spaced parallel curves). Curve
/// number `i` uses the seed `"{random_seed}/{i}"`.
pub fn random_running_stitch(points: &[Point], stitch_length: &[f64], tolerance: f64, stitch_length_sigma: f64, random_seed: &str) -> Result<Vec<Point>> {
    let Some(&first) = points.first() else {
        return Ok(Vec::new());
    };
    let mut stitches = vec![first];
    let mut last_stitch_length_pos = 0;
    for (i, curve) in path_to_curves(points, 2.0 * tolerance).into_iter().enumerate() {
        let (stitched_curve, pos) =
            stitch_curve_randomly(curve, stitch_length, tolerance, stitch_length_sigma, &prng::join_seed(random_seed, i), last_stitch_length_pos)?;
        last_stitch_length_pos = pos;
        stitches.extend(stitched_curve);
    }
    Ok(stitches)
}

/// `running_stitch(points, stitch_length, tolerance, is_random,
/// stitch_length_sigma, random_seed)` with the Python defaults
/// `min_stitch_length=0.1, adapt_to_length=True`.
///
/// `stitch_length_sigma` is a fraction (jitter percent / 100) and is only
/// used, together with `random_seed`, when `is_random`.
pub fn running_stitch(
    points: &[Point],
    stitch_length: &[f64],
    tolerance: f64,
    is_random: bool,
    stitch_length_sigma: f64,
    random_seed: &str,
) -> Result<Vec<Point>> {
    running_stitch_with(points, stitch_length, tolerance, is_random, stitch_length_sigma, random_seed, 0.1, true)
}

/// `running_stitch(...)` with explicit `min_stitch_length` and
/// `adapt_to_length` (both ignored when `is_random`).
#[allow(clippy::too_many_arguments)]
pub fn running_stitch_with(
    points: &[Point],
    stitch_length: &[f64],
    tolerance: f64,
    is_random: bool,
    stitch_length_sigma: f64,
    random_seed: &str,
    min_stitch_length: f64,
    adapt_to_length: bool,
) -> Result<Vec<Point>> {
    if is_random {
        random_running_stitch(points, stitch_length, tolerance, stitch_length_sigma, random_seed)
    } else {
        even_running_stitch_with(points, stitch_length, tolerance, min_stitch_length, adapt_to_length)
    }
}

/// `bean_stitch(stitches, repeats)`: backtrack each stitch to make it
/// heavier. `repeats` is a cyclic pattern: stitch `i` (counting the segments,
/// from 0) is followed by `repeats[i % len]` extra back-and-forth pairs, so
/// `[1]` triples every stitch and `[0, 1, 3]` leaves the first single, etc.
/// Works on any stitch-like type (`Point`, `Stitch`).
pub fn bean_stitch<T: Clone>(stitches: &[T], repeats: &[i64]) -> Vec<T> {
    bean_stitch_filtered(stitches, repeats, |_| false)
}

/// `bean_stitch(stitches, repeats, tags_to_ignore)`: stitches carrying any of
/// `tags_to_ignore` are not repeated (but still advance the pattern).
pub fn bean_stitch_ignoring_tags(stitches: &[Stitch], repeats: &[i64], tags_to_ignore: Tags) -> Vec<Stitch> {
    bean_stitch_filtered(stitches, repeats, |s| s.tags.0 & tags_to_ignore.0 != 0)
}

fn bean_stitch_filtered<T: Clone>(stitches: &[T], repeats: &[i64], ignore: impl Fn(&T) -> bool) -> Vec<T> {
    if stitches.len() < 2 || repeats.is_empty() {
        return stitches.to_vec();
    }

    let repeat_list_length = repeats.len();
    let mut new_stitches: Vec<T> = Vec::with_capacity(stitches.len() * 3);
    new_stitches.push(stitches[0].clone());

    for (i, stitch) in stitches[1..].iter().enumerate() {
        let repeat_list_pos = i % repeat_list_length;
        new_stitches.push(stitch.clone());

        if ignore(stitch) {
            continue;
        }

        for _ in 0..repeats[repeat_list_pos].max(0) {
            let n = new_stitches.len();
            let prev = new_stitches[n - 2].clone();
            let cur = new_stitches[n - 1].clone();
            new_stitches.push(prev);
            new_stitches.push(cur);
        }
    }

    new_stitches
}

/// `zigzag_stitch(stitches, zigzag_spacing, stroke_width, pull_compensation,
/// zigzag_angle=0)`.
///
/// Redistributes the stitches evenly along the path at `zigzag_spacing / 2`
/// (an even number of segments, so the zigzag starts and ends on the same
/// side) and moves them alternately left and right of the path by
/// `stroke_width / 2 + pull_compensation`. Note the input stitch positions
/// only define the path: the output generally has a different stitch count.
///
/// `zigzag_spacing` is the length of a full zig + zag (Python also accepts a
/// list and uses its first element — pass `spacing[0]`). `zigzag_angle` is in
/// degrees.
pub fn zigzag_stitch(stitches: &[Point], zigzag_spacing: f64, stroke_width: f64, pull_compensation: (f64, f64), zigzag_angle: f64) -> Vec<Point> {
    if stitches.len() < 2 {
        return stitches.to_vec();
    }

    // Build a line from the original stitches
    let total_length = line_length(stitches);
    if total_length == 0.0 {
        return stitches.to_vec();
    }

    // Get the half-spacing (distance between consecutive zigzag points)
    let half_spacing = zigzag_spacing / 2.0;

    // Calculate how many segments fit in the path
    let ratio = (total_length / half_spacing).round_ties_even();
    if !ratio.is_finite() || ratio > 1e9 {
        // Python: ZeroDivisionError for a zero spacing.
        return stitches.to_vec();
    }
    let mut num_segments = (ratio as i64).max(2);

    // Symmetric zigzag needs an odd number of points = even number of segments
    if num_segments % 2 == 1 {
        num_segments += 1;
    }

    let num_points = (num_segments + 1) as usize;

    // First, interpolate all positions along the path; these ORIGINAL
    // positions are needed to compute directions.
    let original_positions: Vec<Point> = (0..num_points)
        .map(|i| {
            let distance = (i as f64 / num_segments as f64) * total_length;
            line_interpolate(stitches, distance)
        })
        .collect();
    let mut new_stitches = original_positions.clone();

    // Now apply the zigzag offsets using the ORIGINAL positions for direction
    let offset1 = stroke_width / 2.0 + pull_compensation.0;
    let offset2 = stroke_width / 2.0 + pull_compensation.1;

    let angle_rad = zigzag_angle.to_radians();
    let cos_angle = angle_rad.cos();
    let sin_angle = angle_rad.sin();

    for i in 0..num_points {
        // Averaged tangent direction for symmetric stitches at corners
        let dir_vec = if i == 0 {
            original_positions[1] - original_positions[0]
        } else if i == num_points - 1 {
            original_positions[i] - original_positions[i - 1]
        } else {
            let incoming = original_positions[i] - original_positions[i - 1];
            let outgoing = original_positions[i + 1] - original_positions[i];
            // Normalize before averaging to give equal weight
            if incoming.length() > 0.0 && outgoing.length() > 0.0 {
                let incoming_unit = incoming.unit_py();
                let outgoing_unit = outgoing.unit_py();
                Point::new((incoming_unit.x + outgoing_unit.x) / 2.0, (incoming_unit.y + outgoing_unit.y) / 2.0)
            } else if incoming.length() > 0.0 {
                incoming
            } else {
                outgoing
            }
        };

        if dir_vec.length() == 0.0 {
            continue;
        }

        let segment_direction = dir_vec.unit_py();
        let mut zigzag_direction = segment_direction.rotate_left();

        // Rotate zigzag direction by the angle
        if zigzag_angle != 0.0 {
            let rotated_x = zigzag_direction.x * cos_angle - zigzag_direction.y * sin_angle;
            let rotated_y = zigzag_direction.x * sin_angle + zigzag_direction.y * cos_angle;
            zigzag_direction = Point::new(rotated_x, rotated_y);
        }

        // Alternate: even indices go one way, odd indices go the other
        if i % 2 == 1 {
            new_stitches[i] += zigzag_direction * -offset1;
        } else {
            new_stitches[i] += zigzag_direction * offset2;
        }
    }

    new_stitches
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Point {
        Point::new(x, y)
    }

    #[test]
    fn python_modulo() {
        assert_eq!(py_mod(-1.0, TAU), TAU - 1.0);
        assert_eq!(py_mod(7.0, TAU), 7.0 - TAU);
        assert_eq!(py_mod(2.5, 1.0), 0.5);
        assert_eq!(py_mod(0.0, TAU), 0.0);
    }

    #[test]
    fn even_split() {
        assert_eq!(split_segment_even_n(p(0.0, 0.0), p(8.0, 0.0), 4, 0.0, None), vec![p(2.0, 0.0), p(4.0, 0.0), p(6.0, 0.0)]);
        assert_eq!(split_segment_even_dist(p(0.0, 0.0), p(8.0, 0.0), 3.0, 0.0, None).len(), 2);
        assert!(split_segment_even_n(p(0.0, 0.0), p(8.0, 0.0), 1, 0.0, None).is_empty());
    }

    #[test]
    fn stagger_split() {
        let pts = split_segment_stagger_phase(p(0.0, 0.0), p(10.0, 0.0), 4.0, 4.0, 1.0, 0.0, None);
        assert_eq!(pts, vec![p(1.0, 0.0), p(5.0, 0.0), p(9.0, 0.0)]);
        // progress 0 is not > min_val
        let pts = split_segment_stagger_phase(p(0.0, 0.0), p(10.0, 0.0), 4.0, 4.0, 0.0, 0.0, None);
        assert_eq!(pts, vec![p(4.0, 0.0), p(8.0, 0.0)]);
    }

    #[test]
    fn straight_line_even() {
        let s = even_running_stitch(&[p(0.0, 0.0), p(10.0, 0.0)], &[3.0], 0.5).unwrap();
        assert_eq!(s.len(), 5);
        for (a, b) in s.iter().zip([0.0, 2.5, 5.0, 7.5, 10.0]) {
            assert!((a.x - b).abs() < 1e-5 && a.y == 0.0, "{s:?}");
        }
        assert_eq!(*s.last().unwrap(), p(10.0, 0.0));
    }

    #[test]
    fn corners_are_kept() {
        let path = [p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0)];
        assert_eq!(path_to_curves(&path, 1.0).len(), 2);
        let s = even_running_stitch(&path, &[4.0], 0.5).unwrap();
        assert!(s.contains(&p(10.0, 0.0)));
    }

    #[test]
    fn bean() {
        assert_eq!(bean_stitch(&[1, 2, 3], &[1]), vec![1, 2, 1, 2, 3, 2, 3]);
        assert_eq!(bean_stitch(&[1, 2, 3, 4], &[0, 2]), vec![1, 2, 3, 2, 3, 2, 3, 4]);
        assert_eq!(bean_stitch(&[1], &[1]), vec![1]);
    }

    #[test]
    fn zigzag_counts() {
        let z = zigzag_stitch(&[p(0.0, 0.0), p(10.0, 0.0)], 2.0, 2.0, (0.0, 0.0), 0.0);
        assert_eq!(z.len(), 11);
        assert_eq!(z[0], p(0.0, 1.0));
        assert_eq!(z[1], p(1.0, -1.0));
        assert_eq!(z[10], p(10.0, 1.0));
    }
}
