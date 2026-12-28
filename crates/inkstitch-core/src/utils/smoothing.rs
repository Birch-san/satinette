//! Port of Ink/Stitch `lib/utils/smoothing.py` (GPL-3.0-or-later).

use crate::error::Result;
use crate::geom::Point;
use crate::stitches::running_stitch::stitch_curve_evenly;

/// numpy `isclose(x, 0)` with default tolerances.
#[inline]
fn is_close_to_zero(x: f64) -> bool {
    x.abs() <= 1e-8
}

/// `_remove_duplicate_coordinates(coords_array)`: drop points whose x and y
/// are both within 1e-8 of the *preceding input point* (not of the last kept
/// point, as in numpy's `diff`).
pub fn remove_duplicate_coordinates(coords: &[Point]) -> Vec<Point> {
    let mut out = Vec::with_capacity(coords.len());
    for (i, &p) in coords.iter().enumerate() {
        if i == 0 {
            out.push(p);
            continue;
        }
        let d = p - coords[i - 1];
        if !(is_close_to_zero(d.x) && is_close_to_zero(d.y)) {
            out.push(p);
        }
    }
    out
}

/// `smooth_path(path, smoothness=1.0, iterations=5)`.
///
/// The path is first resampled with [`stitch_curve_evenly`] (stitch length
/// `5 * smoothness`, tolerance `2 * smoothness`) and then corner-cut
/// (Chaikin, 3:1) `iterations` times. The original start and end points are
/// kept. `smoothness == 0` returns the path unchanged.
pub fn smooth_path(path: &[Point], smoothness: f64, iterations: usize) -> Result<Vec<Point>> {
    if smoothness == 0.0 || path.is_empty() {
        return Ok(path.to_vec());
    }

    let (mut points, _) = stitch_curve_evenly(path, &[smoothness * 5.0], smoothness * 2.0, 0)?;
    for _ in 0..iterations {
        let n = points.len();
        if n == 0 {
            continue;
        }
        // ll repeats every point twice; r pairs each copy with a neighbour:
        //   r[0] = P0, r[2k] = P(k-1), r[2k+1] = P(k+1), r[last] = P(n-1)
        let mut next = Vec::with_capacity(n * 2);
        for k in 0..n {
            let before = if k == 0 { points[0] } else { points[k - 1] };
            let after = if k == n - 1 { points[n - 1] } else { points[k + 1] };
            let ll = points[k];
            next.push(Point::new(ll.x * 0.75 + before.x * 0.25, ll.y * 0.75 + before.y * 0.25));
            next.push(Point::new(ll.x * 0.75 + after.x * 0.25, ll.y * 0.75 + after.y * 0.25));
        }
        points = next;
    }

    // we want to keep the old start and end points
    let mut out = Vec::with_capacity(points.len() + 2);
    out.push(path[0]);
    out.extend(points);
    out.push(path[path.len() - 1]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_keeps_ends_and_counts() {
        let path = [Point::new(0.0, 0.0), Point::new(20.0, 0.0), Point::new(20.0, 20.0)];
        let s = smooth_path(&path, 1.0, 5).unwrap();
        assert_eq!(s[0], path[0]);
        assert_eq!(*s.last().unwrap(), path[2]);
        let (resampled, _) = stitch_curve_evenly(&path, &[5.0], 2.0, 0).unwrap();
        assert_eq!(s.len(), resampled.len() * 32 + 2);
        assert_eq!(smooth_path(&path, 0.0, 5).unwrap(), path.to_vec());
        // one iteration by hand on a 2-point array
        let one = smooth_path(&[Point::new(0.0, 0.0), Point::new(4.0, 0.0), Point::new(8.0, 0.0)], 1.0, 1).unwrap();
        // resampled = [(4,0),(8,0)] -> [(4,0),(5,0),(7,0),(8,0)]
        assert_eq!(one.len(), 6);
        assert!((one[2].x - 5.0).abs() < 1e-4 && (one[3].x - 7.0).abs() < 1e-4, "{one:?}");
    }

    #[test]
    fn dedupe() {
        let pts = [Point::new(0.0, 0.0), Point::new(0.0, 1e-9), Point::new(1.0, 0.0)];
        assert_eq!(remove_duplicate_coordinates(&pts).len(), 2);
    }
}
