//! Satin columns described as data rather than drawn helper lines. These are
//! extensions of ours; Ink/Stitch has nothing like them. Without their
//! parameters, satins behave exactly as in Ink/Stitch.
//!
//! **Shape satin** (`satin_shape` = True on an object with a fill): the closed
//! outline of the filled shape is split at two *ends* into two rails, so a
//! triangle, an oval or any other closed shape can be sewn as a satin column
//! without cutting it into two lines. `satin_shape_ends` = `"a0 a1 b0 b1"`
//! places the ends: positions along the outline as fractions of its length,
//! measured from the path's first node in drawing direction. End A runs from
//! `a0` to `a1` and end B from `b0` to `b1` (an end may be a single point,
//! `a0 == a1`, or a stretch of outline such as a triangle's base). Rail 1 is
//! the outline from `a1` forwards to `b0`, rail 2 the outline from `a0`
//! backwards to `b1`; both run from end A to end B. Without the parameter the
//! ends are found automatically ([`default_ends`]).
//!
//! **Data rungs** (`satin_rungs` = `"t:u t:u …"` on any satin): rungs given as
//! positions along rail 1 (`t`) and rail 2 (`u`), as fractions of each rail's
//! length after Ink/Stitch's own direction fixes. They steer the stitch angle
//! like drawn rungs do, without leaving lines on the canvas. When a satin has
//! data rungs and no drawn ones, the data rungs replace the rungs Ink/Stitch
//! would otherwise synthesize from the rail nodes.

use crate::design::SourceObject;
use crate::geom::{flatten, Point};
use crate::params::ParamAccess;

pub const SHAPE_PARAM: &str = "satin_shape";
pub const ENDS_PARAM: &str = "satin_shape_ends";
pub const RUNGS_PARAM: &str = "satin_rungs";

/// Whether the object's *fill* is sewn as a satin column.
pub fn is_shape_satin(obj: &SourceObject) -> bool {
    obj.fill.is_some() && obj.get_boolean_param(SHAPE_PARAM, false)
}

/// A closed outline with arc-length bookkeeping. `pts` is closed
/// (`pts[0] == pts[n-1]`).
#[derive(Clone, Debug)]
pub struct Ring {
    pub pts: Vec<Point>,
    /// cumulative length at each point
    cum: Vec<f64>,
    pub length: f64,
}

impl Ring {
    pub fn new(mut pts: Vec<Point>) -> Option<Ring> {
        pts.dedup_by(|a, b| a.distance(*b) < 1e-9);
        if pts.len() >= 2 && pts[0].distance(pts[pts.len() - 1]) > 1e-9 {
            pts.push(pts[0]);
        }
        if pts.len() < 4 {
            return None;
        }
        let mut cum = Vec::with_capacity(pts.len());
        let mut total = 0.0;
        cum.push(0.0);
        for w in pts.windows(2) {
            total += w[0].distance(w[1]);
            cum.push(total);
        }
        (total > 0.0).then_some(Ring { pts, cum, length: total })
    }

    /// The outer outline of the object: its first closed subpath.
    pub fn of_object(obj: &SourceObject) -> Option<Ring> {
        flatten(&obj.path).into_iter().find(|p| p.len() >= 3).and_then(Ring::new)
    }

    fn wrap(t: f64) -> f64 {
        let t = t.rem_euclid(1.0);
        if t >= 1.0 {
            0.0
        } else {
            t
        }
    }

    /// Point at fraction `t` of the length (wrapping around).
    pub fn point_at(&self, t: f64) -> Point {
        let d = Ring::wrap(t) * self.length;
        let i = self.cum.partition_point(|&c| c <= d).clamp(1, self.pts.len() - 1);
        let (a, b) = (self.pts[i - 1], self.pts[i]);
        let seg = self.cum[i] - self.cum[i - 1];
        if seg <= 0.0 {
            return a;
        }
        a + (b - a) * ((d - self.cum[i - 1]) / seg)
    }

    /// Fraction of the length of the outline point nearest to `p`.
    pub fn project(&self, p: Point) -> f64 {
        let mut best = (f64::INFINITY, 0.0);
        for (i, w) in self.pts.windows(2).enumerate() {
            let (a, b) = (w[0], w[1]);
            let ab = b - a;
            let len2 = ab.x * ab.x + ab.y * ab.y;
            let s = if len2 > 0.0 { (((p - a).x * ab.x + (p - a).y * ab.y) / len2).clamp(0.0, 1.0) } else { 0.0 };
            let q = a + ab * s;
            let d = q.distance(p);
            if d < best.0 {
                best = (d, (self.cum[i] + s * (self.cum[i + 1] - self.cum[i])) / self.length);
            }
        }
        Ring::wrap(best.1)
    }

    /// The outline from `t0` forwards (in drawing direction) to `t1`.
    pub fn forward(&self, t0: f64, t1: f64) -> Vec<Point> {
        let (t0, t1) = (Ring::wrap(t0), Ring::wrap(t1));
        let span = (t1 - t0).rem_euclid(1.0);
        let (d0, d1) = (t0 * self.length, t0 * self.length + span * self.length);
        let mut out = vec![self.point_at(t0)];
        // interior vertices, walking up to two laps of cumulative length
        let n = self.pts.len() - 1;
        for lap in 0..2 {
            for i in 1..=n {
                let d = self.cum[i] + lap as f64 * self.length;
                if d > d0 + 1e-9 && d < d1 - 1e-9 {
                    out.push(self.pts[i]);
                }
            }
        }
        out.push(self.point_at(t1));
        out
    }

    /// The outline from `t0` backwards (against drawing direction) to `t1`.
    pub fn backward(&self, t0: f64, t1: f64) -> Vec<Point> {
        let mut v = self.forward(t1, t0);
        v.reverse();
        v
    }
}

/// `"a0 a1 b0 b1"`
pub fn parse_ends(s: &str) -> Option<[f64; 4]> {
    let v: Vec<f64> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    (v.len() == 4 && v.iter().all(|x| x.is_finite())).then(|| [v[0], v[1], v[2], v[3]].map(Ring::wrap))
}

pub fn format_ends(e: &[f64; 4]) -> String {
    e.iter().map(|x| format!("{:.5}", Ring::wrap(*x))).collect::<Vec<_>>().join(" ")
}

/// Whether the ends are in order around the outline: a0, a1, b0, b1 (cyclically), with room for both rails.
pub fn ends_valid(e: &[f64; 4]) -> bool {
    let rel = |x: f64| (x - e[0]).rem_euclid(1.0);
    let (a1, b0, b1) = (rel(e[1]), rel(e[2]), rel(e[3]));
    a1 <= b0 && b0 <= b1 && b0 - a1 > 1e-4 && 1.0 - b1 > 1e-4
}

/// The ends as stored on the object, or found automatically.
pub fn ends_of(obj: &SourceObject, ring: &Ring) -> ([f64; 4], bool) {
    match obj.get_param(ENDS_PARAM).and_then(parse_ends).filter(ends_valid) {
        Some(e) => (e, true),
        None => (default_ends(ring), false),
    }
}

/// Ends found automatically: the two extremes of the shape along its long
/// axis (principal axis of the outline). Where the extreme is a flat stretch
/// (a triangle's base, a rectangle's short side) the whole stretch becomes
/// the end; a rounded or pointed extreme is a single point.
pub fn default_ends(ring: &Ring) -> [f64; 4] {
    // principal axis from the outline sampled evenly along its length, so
    // that dense flattening on curves does not bias it
    const SAMPLES: usize = 256;
    let samples: Vec<Point> = (0..SAMPLES).map(|i| ring.point_at(i as f64 / SAMPLES as f64)).collect();
    let n = samples.len() as f64;
    let c = samples.iter().fold(Point::new(0.0, 0.0), |acc, p| acc + *p) * (1.0 / n);
    let (mut sxx, mut sxy, mut syy) = (0.0, 0.0, 0.0);
    for p in &samples {
        let d = *p - c;
        sxx += d.x * d.x;
        sxy += d.x * d.y;
        syy += d.y * d.y;
    }
    let angle = 0.5 * (2.0 * sxy).atan2(sxx - syy);
    let axis = Point::new(angle.cos(), angle.sin());
    let proj = |p: Point| (p - c).x * axis.x + (p - c).y * axis.y;

    let verts = &ring.pts[..ring.pts.len() - 1];
    let values: Vec<f64> = verts.iter().map(|p| proj(*p)).collect();
    let (lo, hi) = values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let eps = (hi - lo) * 1e-3;
    let m = verts.len();
    let run = |target: f64| -> (f64, f64) {
        let Some(k) = values.iter().position(|v| (v - target).abs() <= eps) else {
            return (0.0, 0.0);
        };
        // extend the run of near-extreme vertices both ways (cyclically)
        let near = |i: usize| (values[i % m] - target).abs() <= eps;
        let mut start = k;
        let mut steps = 0;
        while steps < m && near((start + m - 1) % m) {
            start = (start + m - 1) % m;
            steps += 1;
        }
        let mut end = k;
        steps = 0;
        while steps < m && near((end + 1) % m) {
            end = (end + 1) % m;
            steps += 1;
        }
        let (t0, t1) = (ring.cum[start] / ring.length, ring.cum[end] / ring.length);
        // a run shorter than 1% of the outline is a point
        if (t1 - t0).rem_euclid(1.0) < 0.01 {
            let mid = t0 + (t1 - t0).rem_euclid(1.0) / 2.0;
            (Ring::wrap(mid), Ring::wrap(mid))
        } else {
            (t0, t1)
        }
    };
    let (b0, b1) = run(hi);
    let (a0, a1) = run(lo);
    let e = [a0, a1, b0, b1];
    if ends_valid(&e) {
        e
    } else {
        // degenerate shapes: opposite points of the outline
        [0.0, 0.0, 0.5, 0.5]
    }
}

/// Rails 1 and 2, both from end A to end B.
pub fn rails_from_ends(ring: &Ring, e: &[f64; 4]) -> [Vec<Point>; 2] {
    [ring.forward(e[1], e[2]), ring.backward(e[0], e[3])]
}

/// `"t:u t:u"`
pub fn parse_rungs(s: &str) -> Vec<(f64, f64)> {
    s.split_whitespace()
        .filter_map(|pair| {
            let (t, u) = pair.split_once(':')?;
            let (t, u) = (t.parse::<f64>().ok()?, u.parse::<f64>().ok()?);
            (t.is_finite() && u.is_finite()).then(|| (t.clamp(0.0, 1.0), u.clamp(0.0, 1.0)))
        })
        .collect()
}

pub fn format_rungs(rungs: &[(f64, f64)]) -> String {
    rungs.iter().map(|(t, u)| format!("{t:.5}:{u:.5}")).collect::<Vec<_>>().join(" ")
}

pub fn data_rungs(obj: &SourceObject) -> Vec<(f64, f64)> {
    obj.get_param(RUNGS_PARAM).map(parse_rungs).unwrap_or_default()
}

/// Data rungs as lines between the two rails, lengthened a little so that
/// they certainly cross both (as Ink/Stitch does with synthesized rungs).
pub fn rung_lines(rails: &[Vec<Point>], rungs: &[(f64, f64)]) -> Vec<Vec<Point>> {
    if rails.len() != 2 {
        return Vec::new();
    }
    rungs
        .iter()
        .filter_map(|&(t, u)| {
            let a = crate::utils::geometry::line_interpolate_normalized(&rails[0], t);
            let b = crate::utils::geometry::line_interpolate_normalized(&rails[1], u);
            let d = b - a;
            let len = a.distance(b);
            if len < 1e-6 {
                return None;
            }
            let ext = d * ((0.05 * len).max(0.25) / len);
            Some(vec![a - ext, b + ext])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(points: &[(f64, f64)]) -> Ring {
        Ring::new(points.iter().map(|&(x, y)| Point::new(x, y)).collect()).unwrap()
    }

    #[test]
    fn triangle_ends_are_apex_and_base() {
        // apex at the top, base along the bottom; drawn apex → bottom right → bottom left
        let r = ring(&[(0.0, -30.0), (10.0, 0.0), (-10.0, 0.0)]);
        let e = default_ends(&r);
        let pts: Vec<Point> = e.iter().map(|t| r.point_at(*t)).collect();
        // one end is the apex (a single point), the other the whole base
        let (point_end, base_end) = if (e[0] - e[1]).abs() < 1e-9 { ((pts[0], pts[1]), (pts[2], pts[3])) } else { ((pts[2], pts[3]), (pts[0], pts[1])) };
        assert!(point_end.0.distance(Point::new(0.0, -30.0)) < 1e-6);
        assert_eq!(point_end.0, point_end.1);
        let base_ys = [base_end.0.y, base_end.1.y];
        assert!(base_ys.iter().all(|y| y.abs() < 1e-6));
        assert!((base_end.0.x - base_end.1.x).abs() > 19.9);
    }

    #[test]
    fn ellipse_ends_are_its_tips() {
        let pts: Vec<(f64, f64)> = (0..200).map(|i| {
            let a = i as f64 / 200.0 * std::f64::consts::TAU;
            (40.0 * a.cos(), 8.0 * a.sin())
        }).collect();
        let r = ring(&pts);
        let e = default_ends(&r);
        assert!((e[0] - e[1]).abs() < 1e-9 && (e[2] - e[3]).abs() < 1e-9);
        let (a, b) = (r.point_at(e[0]), r.point_at(e[2]));
        assert!((a.x.abs() - 40.0).abs() < 0.1 && (b.x.abs() - 40.0).abs() < 0.1 && a.x * b.x < 0.0);
        let [r1, r2] = rails_from_ends(&r, &e);
        // both rails run from end A to end B, on opposite sides
        assert!(r1[0].distance(a) < 1e-6 && r2[0].distance(a) < 1e-6);
        assert!(r1.last().unwrap().distance(b) < 1e-6 && r2.last().unwrap().distance(b) < 1e-6);
        let side = |rail: &[Point]| rail[rail.len() / 2].y.signum();
        assert_ne!(side(&r1), side(&r2));
    }

    #[test]
    fn forward_wraps_and_formats_round_trip() {
        let r = ring(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
        let seg = r.forward(0.875, 0.125); // across the start node
        assert_eq!(seg.first().copied(), Some(Point::new(0.0, 5.0)));
        assert!(seg.contains(&Point::new(0.0, 0.0)));
        assert_eq!(seg.last().copied(), Some(Point::new(5.0, 0.0)));
        let e = [0.1, 0.2, 0.6, 0.7];
        assert_eq!(parse_ends(&format_ends(&e)), Some(e));
        assert!(ends_valid(&e) && !ends_valid(&[0.6, 0.7, 0.1, 0.65]));
        assert_eq!(parse_rungs(&format_rungs(&[(0.25, 0.5)])), vec![(0.25, 0.5)]);
        assert!((r.project(Point::new(10.0, 5.0)) - 0.375).abs() < 1e-9);
    }
}
