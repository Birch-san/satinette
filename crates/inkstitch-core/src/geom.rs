//! Basic planar geometry: points, affine transforms, polylines with linear
//! referencing, and cubic-bézier "superpaths" with inkex-compatible flattening.
//!
//! All coordinates are in CSS pixels (96 per inch), the same working unit as
//! Ink/Stitch, so numeric results can be compared with the reference
//! implementation.

use serde::{Deserialize, Serialize};
use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

pub const PIXELS_PER_MM: f64 = 96.0 / 25.4;

#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    #[inline]
    pub const fn new(x: f64, y: f64) -> Self {
        Point { x, y }
    }
    #[inline]
    pub fn length(self) -> f64 {
        // Ink/Stitch uses math.sqrt(x*x + y*y), not hypot; keep the same rounding.
        (self.x * self.x + self.y * self.y).sqrt()
    }
    #[inline]
    pub fn distance(self, other: Point) -> f64 {
        (other - self).length()
    }
    /// Unit vector. Like Ink/Stitch, a zero vector yields NaNs; callers guard.
    #[inline]
    pub fn unit(self) -> Point {
        self * (1.0 / self.length())
    }
    /// Unit vector, or zero for a zero-length input.
    #[inline]
    pub fn unit_or_zero(self) -> Point {
        let l = self.length();
        if l == 0.0 {
            Point::default()
        } else {
            self * (1.0 / l)
        }
    }
    #[inline]
    pub fn dot(self, o: Point) -> f64 {
        self.x * o.x + self.y * o.y
    }
    #[inline]
    pub fn cross(self, o: Point) -> f64 {
        self.x * o.y - self.y * o.x
    }
    /// Ink/Stitch `Point.rotate_left`: (-y, x).
    #[inline]
    pub fn rotate_left(self) -> Point {
        Point::new(-self.y, self.x)
    }
    /// Ink/Stitch `Point.rotate(angle)`: counter-clockwise in a y-up frame,
    /// i.e. `(x cos - y sin, y cos + x sin)`.
    #[inline]
    pub fn rotate(self, angle: f64) -> Point {
        let (s, c) = angle.sin_cos();
        Point::new(self.x * c - self.y * s, self.y * c + self.x * s)
    }
    #[inline]
    pub fn angle(self) -> f64 {
        self.y.atan2(self.x)
    }
    #[inline]
    pub fn lerp(self, o: Point, t: f64) -> Point {
        self + (o - self) * t
    }
    #[inline]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
    /// Ink/Stitch v3.3.0 `Point.unit()` with its exact arithmetic:
    /// `(x / length, y / length)`, and `(0, 0)` for a zero-length vector.
    /// (Differs from [`Point::unit`]/[`Point::unit_or_zero`], which multiply
    /// by the reciprocal, in the last ulp.)
    #[inline]
    pub fn unit_py(self) -> Point {
        let l = self.length();
        if l == 0.0 {
            Point::default()
        } else {
            Point::new(self.x / l, self.y / l)
        }
    }
    /// Ink/Stitch `Point.__truediv__`: `self * (1.0 / k)` (not `x / k`).
    #[inline]
    pub fn div_py(self, k: f64) -> Point {
        self * (1.0 / k)
    }
    /// Ink/Stitch `Point.scale(x_scale, y_scale)`.
    #[inline]
    pub fn scale(self, x_scale: f64, y_scale: f64) -> Point {
        Point::new(self.x * x_scale, self.y * y_scale)
    }
    /// Ink/Stitch `Point.as_int()`: Python `round()` (half to even) of both coordinates.
    #[inline]
    pub fn as_int(self) -> Point {
        Point::new(self.x.round_ties_even(), self.y.round_ties_even())
    }
    /// Ink/Stitch `Point.as_tuple()`.
    #[inline]
    pub fn as_tuple(self) -> (f64, f64) {
        (self.x, self.y)
    }
}

impl Add for Point {
    type Output = Point;
    #[inline]
    fn add(self, o: Point) -> Point {
        Point::new(self.x + o.x, self.y + o.y)
    }
}
impl AddAssign for Point {
    #[inline]
    fn add_assign(&mut self, o: Point) {
        self.x += o.x;
        self.y += o.y;
    }
}
impl Sub for Point {
    type Output = Point;
    #[inline]
    fn sub(self, o: Point) -> Point {
        Point::new(self.x - o.x, self.y - o.y)
    }
}
impl SubAssign for Point {
    #[inline]
    fn sub_assign(&mut self, o: Point) {
        self.x -= o.x;
        self.y -= o.y;
    }
}
impl Mul<f64> for Point {
    type Output = Point;
    #[inline]
    fn mul(self, k: f64) -> Point {
        Point::new(self.x * k, self.y * k)
    }
}
impl Mul<Point> for f64 {
    type Output = Point;
    #[inline]
    fn mul(self, p: Point) -> Point {
        Point::new(self * p.x, self * p.y)
    }
}
impl Div<f64> for Point {
    type Output = Point;
    #[inline]
    fn div(self, k: f64) -> Point {
        Point::new(self.x / k, self.y / k)
    }
}
impl Neg for Point {
    type Output = Point;
    #[inline]
    fn neg(self) -> Point {
        Point::new(-self.x, -self.y)
    }
}
impl From<(f64, f64)> for Point {
    fn from(t: (f64, f64)) -> Self {
        Point::new(t.0, t.1)
    }
}

/// 2×3 affine matrix in SVG order: `matrix(a b c d e f)`.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Default for Affine {
    fn default() -> Self {
        Affine::IDENTITY
    }
}

impl Affine {
    pub const IDENTITY: Affine = Affine { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    pub const fn new(a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) -> Self {
        Affine { a, b, c, d, e, f }
    }
    pub fn translate(tx: f64, ty: f64) -> Self {
        Affine::new(1.0, 0.0, 0.0, 1.0, tx, ty)
    }
    pub fn scale(sx: f64, sy: f64) -> Self {
        Affine::new(sx, 0.0, 0.0, sy, 0.0, 0.0)
    }
    pub fn rotate(radians: f64) -> Self {
        let (s, c) = radians.sin_cos();
        Affine::new(c, s, -s, c, 0.0, 0.0)
    }
    #[inline]
    pub fn apply(&self, p: Point) -> Point {
        Point::new(
            self.a * p.x + self.c * p.y + self.e,
            self.b * p.x + self.d * p.y + self.f,
        )
    }
    /// `self ∘ inner`: apply `inner` first, then `self` (SVG nesting order:
    /// `parent.then_inner(child)`).
    pub fn then_inner(&self, inner: &Affine) -> Affine {
        Affine {
            a: self.a * inner.a + self.c * inner.b,
            b: self.b * inner.a + self.d * inner.b,
            c: self.a * inner.c + self.c * inner.d,
            d: self.b * inner.c + self.d * inner.d,
            e: self.a * inner.e + self.c * inner.f + self.e,
            f: self.b * inner.e + self.d * inner.f + self.f,
        }
    }
    pub fn inverse(&self) -> Option<Affine> {
        let det = self.a * self.d - self.b * self.c;
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let ia = self.d / det;
        let ib = -self.b / det;
        let ic = -self.c / det;
        let id = self.a / det;
        Some(Affine {
            a: ia,
            b: ib,
            c: ic,
            d: id,
            e: -(ia * self.e + ic * self.f),
            f: -(ib * self.e + id * self.f),
        })
    }
    /// Mean of the x and y scale factors, as Ink/Stitch's `stroke_scale`.
    pub fn mean_scale(&self) -> f64 {
        let o = self.apply(Point::new(0.0, 0.0));
        let sx = (self.apply(Point::new(1.0, 0.0)) - o).length();
        let sy = (self.apply(Point::new(0.0, 1.0)) - o).length();
        (sx + sy) / 2.0
    }
}

/// A polyline as a plain vertex list.
pub type Polyline = Vec<Point>;

pub fn polyline_length(line: &[Point]) -> f64 {
    line.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// Point at `distance` along the polyline (clamped), like shapely
/// `LineString.interpolate`.
pub fn interpolate(line: &[Point], distance: f64) -> Point {
    if line.is_empty() {
        return Point::default();
    }
    if distance <= 0.0 {
        return line[0];
    }
    let mut remaining = distance;
    for w in line.windows(2) {
        let seg = w[0].distance(w[1]);
        if remaining < seg {
            return w[0].lerp(w[1], remaining / seg);
        }
        remaining -= seg;
    }
    *line.last().unwrap()
}

/// Distance along the polyline of the point on it nearest to `p`, like
/// shapely `LineString.project`.
pub fn project(line: &[Point], p: Point) -> f64 {
    let mut best_d2 = f64::INFINITY;
    let mut best_along = 0.0;
    let mut along = 0.0;
    for w in line.windows(2) {
        let d = w[1] - w[0];
        let len2 = d.dot(d);
        let len = len2.sqrt();
        let t = if len2 > 0.0 { ((p - w[0]).dot(d) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let q = w[0] + d * t;
        let d2 = (p - q).dot(p - q);
        if d2 < best_d2 {
            best_d2 = d2;
            best_along = along + t * len;
        }
        along += len;
    }
    best_along
}

/// Sub-line between two distances, like `shapely.ops.substring` (not
/// normalised; `start > end` yields a reversed line).
pub fn substring(line: &[Point], start: f64, end: f64) -> Polyline {
    if line.len() < 2 {
        return line.to_vec();
    }
    let total = polyline_length(line);
    let (lo, hi, reversed) = if start <= end { (start, end, false) } else { (end, start, true) };
    let lo = lo.clamp(0.0, total);
    let hi = hi.clamp(0.0, total);
    let mut out = vec![interpolate(line, lo)];
    let mut along = 0.0;
    for w in line.windows(2) {
        let seg = w[0].distance(w[1]);
        let at_end = along + seg;
        if at_end > lo && at_end < hi {
            out.push(w[1]);
        }
        along = at_end;
        if along >= hi {
            break;
        }
    }
    if hi > lo {
        out.push(interpolate(line, hi));
    }
    if reversed {
        out.reverse();
    }
    out
}

pub fn bounding_box(points: impl IntoIterator<Item = Point>) -> Option<(Point, Point)> {
    let mut it = points.into_iter();
    let first = it.next()?;
    let mut lo = first;
    let mut hi = first;
    for p in it {
        lo.x = lo.x.min(p.x);
        lo.y = lo.y.min(p.y);
        hi.x = hi.x.max(p.x);
        hi.y = hi.y.max(p.y);
    }
    Some((lo, hi))
}

/// One node of a cubic "superpath" in inkex's representation:
/// `[handle_before, point, handle_after]`.
pub type CspNode = [Point; 3];

/// One subpath of a superpath.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SubPath {
    pub nodes: Vec<CspNode>,
    /// Whether the subpath ended with a close-path command (`Z` or `z`).
    pub closed: bool,
    /// Whether that close-path command was the absolute `Z`. inkex parses `Z` as `ZoneClose` and `z` as the
    /// unrelated class `zoneClose`, and Ink/Stitch's `is_closed_path` only tests for `ZoneClose`, so a satin
    /// made from a stroke ending in `z` is treated as open (its start node is not rolled). Affinity's own SVG
    /// export writes `Z`; paths edited in Inkscape mostly end in `z`.
    #[serde(default)]
    pub closed_absolute: bool,
}

impl SubPath {
    pub fn transformed(&self, t: &Affine) -> SubPath {
        SubPath {
            nodes: self.nodes.iter().map(|n| [t.apply(n[0]), t.apply(n[1]), t.apply(n[2])]).collect(),
            closed: self.closed,
            closed_absolute: self.closed_absolute,
        }
    }
}

fn distance_to_segment_line(a: Point, b: Point, p: Point) -> f64 {
    // inkex DirectedLineSegment.distance_to_point: distance to the *segment*.
    let d = b - a;
    let len2 = d.dot(d);
    if len2 == 0.0 {
        return a.distance(p);
    }
    let t = (p - a).dot(d) / len2;
    if t <= 0.0 {
        a.distance(p)
    } else if t >= 1.0 {
        b.distance(p)
    } else {
        // perpendicular distance
        ((p - a).cross(d)).abs() / len2.sqrt()
    }
}

/// Port of `inkex.bezier.subdiv`: subdivide in place until every segment's
/// control points are within `flat` of its chord.
pub fn csp_subdivide(nodes: &mut Vec<CspNode>, flat: f64) {
    let mut i = 1;
    while i < nodes.len() {
        let p0 = nodes[i - 1][1];
        let p1 = nodes[i - 1][2];
        let p2 = nodes[i][0];
        let p3 = nodes[i][1];
        let mdist = distance_to_segment_line(p0, p3, p1).max(distance_to_segment_line(p0, p3, p2));
        if mdist <= flat || !mdist.is_finite() {
            i += 1;
        } else {
            let m1 = p0.lerp(p1, 0.5);
            let m2 = p1.lerp(p2, 0.5);
            let m3 = p2.lerp(p3, 0.5);
            let m4 = m1.lerp(m2, 0.5);
            let m5 = m2.lerp(m3, 0.5);
            let m = m4.lerp(m5, 0.5);
            nodes[i - 1][2] = m1;
            nodes[i][0] = m3;
            nodes.insert(i, [m4, m, m5]);
        }
    }
}

/// Ink/Stitch `EmbroideryElement.flatten`: approximate each subpath by a
/// polyline (flatness 0.1 px), returning only the on-curve points.
pub fn flatten(path: &[SubPath]) -> Vec<Polyline> {
    flatten_with(path, 0.1)
}

pub fn flatten_with(path: &[SubPath], flat: f64) -> Vec<Polyline> {
    path.iter()
        .map(|sp| {
            let mut nodes = sp.nodes.clone();
            csp_subdivide(&mut nodes, flat);
            nodes.into_iter().map(|n| n[1]).collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_referencing() {
        let l = vec![Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0)];
        assert_eq!(polyline_length(&l), 20.0);
        assert_eq!(interpolate(&l, 15.0), Point::new(10.0, 5.0));
        assert_eq!(project(&l, Point::new(12.0, 5.0)), 15.0);
        assert_eq!(substring(&l, 5.0, 15.0), vec![Point::new(5.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 5.0)]);
    }

    #[test]
    fn affine_compose() {
        let t = Affine::translate(10.0, 0.0).then_inner(&Affine::scale(2.0, 2.0));
        assert_eq!(t.apply(Point::new(1.0, 1.0)), Point::new(12.0, 2.0));
        let inv = t.inverse().unwrap();
        assert_eq!(inv.apply(Point::new(12.0, 2.0)), Point::new(1.0, 1.0));
    }
}
