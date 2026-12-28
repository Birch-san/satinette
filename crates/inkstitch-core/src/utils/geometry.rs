//! Port of Ink/Stitch `lib/utils/geometry.py` (GPL-3.0-or-later, © Ink/Stitch
//! authors).
//!
//! Conventions used by this port:
//!
//! * Where the Python passes a shapely `LineString` (or a coordinate list)
//!   that is only used as a vertex list, the Rust takes `&[Point]` and
//!   returns `Vec<Point>`. Python `None` results become `Option`.
//! * Where real GEOS geometry is involved (`ensure_*`), the functions take and
//!   return [`geos::Geometry`] via [`crate::kernel`].
//! * The Python `Point` class is [`crate::geom::Point`]. Mapping of the less
//!   obvious members: `a * b` (dot product) → `a.dot(b)`; `p * k` → `p * k`;
//!   `p / k` → `p.div_py(k)` (Python multiplies by the reciprocal);
//!   `p.unit()` → `p.unit_py()` (exact arithmetic, zero vector → zero);
//!   `p.as_int()`, `p.scale()`, `p.rotate()`, `p.rotate_left()`, `p.angle()`,
//!   `p.distance()`, `p.length()` have the same names.
//!
//! The linear-referencing helpers here ([`line_interpolate`] etc.) reproduce
//! the arithmetic order of GEOS' `LengthIndexedLine` (what shapely's
//! `LineString.interpolate` runs), including its treatment of negative
//! distances as "measured from the end".

use crate::geom::Point;
use crate::kernel::{self, GResult, Geom, Geometry, GeometryTypes};

// ---------------------------------------------------------------------------
// Linear referencing with GEOS-identical arithmetic

/// shapely `LineString.length`: sum of the segment lengths, in order.
#[inline]
pub fn line_length(line: &[Point]) -> f64 {
    let mut total = 0.0;
    for w in line.windows(2) {
        total += w[0].distance(w[1]);
    }
    total
}

/// shapely `line.interpolate(distance)`.
///
/// Mirrors GEOS: a negative distance is measured backwards from the end; the
/// result is clamped to the line's ends. An empty line yields `(0, 0)`.
pub fn line_interpolate(line: &[Point], distance: f64) -> Point {
    let Some(&first) = line.first() else {
        return Point::default();
    };
    let mut length = distance;
    if length < 0.0 {
        length += line_length(line);
    }
    if length <= 0.0 {
        return first;
    }
    let mut total = 0.0;
    for w in line.windows(2) {
        let seg_len = w[1].distance(w[0]);
        if total + seg_len > length {
            let frac = (length - total) / seg_len;
            return point_along_segment_by_fraction(w[0], w[1], frac);
        }
        total += seg_len;
    }
    line[line.len() - 1]
}

/// shapely `line.interpolate(fraction, normalized=True)`.
#[inline]
pub fn line_interpolate_normalized(line: &[Point], fraction: f64) -> Point {
    line_interpolate(line, fraction * line_length(line))
}

/// GEOS `LinearLocation::pointAlongSegmentByFraction`.
#[inline]
pub fn point_along_segment_by_fraction(p0: Point, p1: Point, frac: f64) -> Point {
    if frac <= 0.0 {
        p0
    } else if frac >= 1.0 {
        p1
    } else {
        Point::new((p1.x - p0.x) * frac + p0.x, (p1.y - p0.y) * frac + p0.y)
    }
}

/// shapely `line.segmentize(max_segment_length)` (GEOS `Densifier`): split
/// every segment longer than `max_segment_length` into equal parts.
/// Consecutive duplicate vertices are dropped, as GEOS does.
pub fn segmentize(line: &[Point], max_segment_length: f64) -> Vec<Point> {
    if line.len() < 2 || !(max_segment_length > 0.0) {
        return line.to_vec();
    }
    let mut out: Vec<Point> = Vec::with_capacity(line.len());
    let push = |out: &mut Vec<Point>, p: Point| {
        if out.last() != Some(&p) {
            out.push(p);
        }
    };
    for w in line.windows(2) {
        let (p0, p1) = (w[0], w[1]);
        push(&mut out, p0);
        let len = p0.distance(p1);
        let count = (len / max_segment_length).ceil();
        if count > 1.0 && count.is_finite() {
            let seg_len = len / count;
            let n = count as u64;
            for j in 1..n {
                let frac = (j as f64 * seg_len) / len;
                push(&mut out, Point::new(p0.x + frac * (p1.x - p0.x), p0.y + frac * (p1.y - p0.y)));
            }
        } else {
            push(&mut out, p1);
        }
    }
    push(&mut out, line[line.len() - 1]);
    out
}

/// Distance from a point to a polyline (shapely `point.distance(line)`).
pub fn point_line_distance(p: Point, line: &[Point]) -> f64 {
    match line.len() {
        0 => f64::INFINITY,
        1 => p.distance(line[0]),
        _ => line.windows(2).map(|w| point_segment_distance(p, w[0], w[1])).fold(f64::INFINITY, f64::min),
    }
}

/// GEOS `Distance::pointToSegment`.
pub fn point_segment_distance(p: Point, a: Point, b: Point) -> f64 {
    if a == b {
        return p.distance(a);
    }
    let len2 = (b.x - a.x) * (b.x - a.x) + (b.y - a.y) * (b.y - a.y);
    let r = ((p.x - a.x) * (b.x - a.x) + (p.y - a.y) * (b.y - a.y)) / len2;
    if r <= 0.0 {
        return p.distance(a);
    }
    if r >= 1.0 {
        return p.distance(b);
    }
    let s = ((a.y - p.y) * (b.x - a.x) - (a.x - p.x) * (b.y - a.y)) / len2;
    s.abs() * len2.sqrt()
}

// ---------------------------------------------------------------------------
// cut / cut_multiple / roll_linear_ring

/// `cut(line, distance, normalized=False)`: cut a polyline in two at a
/// distance from its start. Returns `(before, after)`; `before` is `None`
/// when `distance <= 0`, `after` is `None` when `distance >= length`.
pub fn cut(line: &[Point], distance: f64, normalized: bool) -> (Option<Vec<Point>>, Option<Vec<Point>>) {
    let length = line_length(line);
    let distance = if normalized { distance * length } else { distance };

    if distance <= 0.0 {
        return (None, Some(line.to_vec()));
    } else if distance >= length {
        return (Some(line.to_vec()), None);
    }

    let mut traveled = 0.0;
    for i in 1..line.len() {
        traveled += line[i].distance(line[i - 1]);
        if traveled == distance {
            return (Some(line[..=i].to_vec()), Some(line[i..].to_vec()));
        }
        if traveled > distance {
            let cp = line_interpolate(line, distance);
            let mut before = Vec::with_capacity(i + 1);
            before.extend_from_slice(&line[..i]);
            before.push(cp);
            let mut after = Vec::with_capacity(line.len() - i + 1);
            after.push(cp);
            after.extend_from_slice(&line[i..]);
            return (Some(before), Some(after));
        }
    }
    // Unreachable for finite input (Python would return None here).
    (Some(line.to_vec()), None)
}

/// `cut_multiple(line, distances, normalized=False)`: always returns
/// `distances.len() + 1` members; empty pieces are `None`.
///
/// As in the Python, with `normalized=True` the running offset subtracted
/// from later distances is an *absolute* length — a quirk of the original
/// that is reproduced, not fixed.
pub fn cut_multiple(line: &[Point], distances: &[f64], normalized: bool) -> Vec<Option<Vec<Point>>> {
    let mut distances = distances.to_vec();
    distances.sort_by(|a, b| a.total_cmp(b));

    let mut segments: Vec<Option<Vec<Point>>> = vec![Some(line.to_vec())];
    let mut distance_so_far = 0.0;
    let mut nones = 0usize;

    for distance in distances {
        // The last entry is always a real segment here.
        let Some(Some(segment)) = segments.pop() else {
            break;
        };
        let (before, after) = cut(&segment, distance - distance_so_far, normalized);
        match after {
            None => {
                segments.push(before);
                nones += 1;
            }
            Some(after) => {
                if let Some(b) = &before {
                    distance_so_far += line_length(b);
                }
                segments.push(before);
                segments.push(Some(after));
            }
        }
    }
    segments.extend(std::iter::repeat_with(|| None).take(nones));
    segments
}

/// `roll_linear_ring(ring, distance, normalized=False)`: make a closed ring
/// start at a different point (`A B C D E F G A -> D E F G A B C D`).
///
/// The input may be open or closed; it is closed first (and, like the Python,
/// densified to at least 4 coordinates if it has fewer). The result is always
/// a closed vertex list.
pub fn roll_linear_ring(ring: &[Point], distance: f64, normalized: bool) -> Vec<Point> {
    let mut ring: Vec<Point> = ring.to_vec();
    if ring.len() < 4 {
        let length = line_length(&ring);
        ring = segmentize(&ring, length / 3.0);
    }
    if ring.first() != ring.last() {
        if let Some(&first) = ring.first() {
            ring.push(first);
        }
    }

    match cut(&ring, distance, normalized) {
        (Some(before), Some(after)) => {
            // The first and last point of a ring are duplicated; omit one copy.
            let mut out = after;
            out.extend_from_slice(&before[1..]);
            out
        }
        // We cut exactly at the start or end.
        _ => ring,
    }
}

/// `reverse_line_string(line_string)`.
pub fn reverse_line_string(line: &[Point]) -> Vec<Point> {
    line.iter().rev().copied().collect()
}

// ---------------------------------------------------------------------------
// ensure_* (GEOS geometries)

fn children<G: Geom>(g: &G) -> GResult<Vec<Geometry>> {
    let n = g.get_num_geometries()?;
    (0..n).map(|i| Geom::clone(&g.get_geometry_n(i)?)).collect()
}

/// `ensure_multi_line_string(thing, min_size=0)`.
///
/// Like the Python (which compares `geom_type` strings), a `LinearRing` or
/// any other type yields an empty MultiLineString, and only *direct* members
/// of a GeometryCollection are considered. `min_size > 0` drops lines whose
/// length is not greater than it.
pub fn ensure_multi_line_string<G: Geom>(thing: &G, min_size: f64) -> GResult<Geometry> {
    let mut lines: Vec<Geometry> = Vec::new();
    if !thing.is_empty()? {
        match thing.geometry_type()? {
            GeometryTypes::MultiLineString => lines = children(thing)?,
            GeometryTypes::LineString => lines.push(Geom::clone(thing)?),
            GeometryTypes::GeometryCollection => {
                for shape in children(thing)? {
                    match shape.geometry_type()? {
                        GeometryTypes::MultiLineString => lines.extend(children(&shape)?),
                        GeometryTypes::LineString => lines.push(shape),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    if min_size > 0.0 {
        let mut kept = Vec::with_capacity(lines.len());
        for line in lines {
            if line.length()? > min_size {
                kept.push(line);
            }
        }
        lines = kept;
    }
    multi(GeometryTypes::MultiLineString, lines)
}

/// Like [`ensure_multi_line_string`] but returning the member lines as
/// polylines (what callers iterating `.geoms` want).
pub fn ensure_multi_line_string_points<G: Geom>(thing: &G, min_size: f64) -> GResult<Vec<Vec<Point>>> {
    children(&ensure_multi_line_string(thing, min_size)?)?.iter().map(|l| kernel::coords(l)).collect()
}

fn multi(kind: GeometryTypes, members: Vec<Geometry>) -> GResult<Geometry> {
    if members.is_empty() {
        return Geometry::create_empty_collection(kind);
    }
    match kind {
        GeometryTypes::MultiLineString => Geometry::create_multiline_string(members),
        GeometryTypes::MultiPolygon => Geometry::create_multipolygon(members),
        GeometryTypes::MultiPoint => Geometry::create_multipoint(members),
        _ => Geometry::create_geometry_collection(members),
    }
}

/// `ensure_geometry_collection(thing)`.
pub fn ensure_geometry_collection<G: Geom>(thing: &G) -> GResult<Geometry> {
    multi(GeometryTypes::GeometryCollection, geometry_collection_members(thing)?)
}

/// The members `ensure_geometry_collection(thing).geoms` would iterate:
/// nothing for an empty geometry, the direct members of a collection or
/// Multi*, otherwise the geometry itself.
pub fn geometry_collection_members<G: Geom>(thing: &G) -> GResult<Vec<Geometry>> {
    if thing.is_empty()? {
        return Ok(Vec::new());
    }
    match thing.geometry_type()? {
        GeometryTypes::GeometryCollection
        | GeometryTypes::MultiLineString
        | GeometryTypes::MultiPolygon
        | GeometryTypes::MultiPoint => children(thing),
        _ => Ok(vec![Geom::clone(thing)?]),
    }
}

/// `ensure_multi_polygon(thing, min_size=0)`; `min_size > 0` drops polygons
/// whose area is not greater than it.
pub fn ensure_multi_polygon<G: Geom>(thing: &G, min_size: f64) -> GResult<Geometry> {
    multi(GeometryTypes::MultiPolygon, multi_polygon_members(thing, min_size)?)
}

/// The polygons `ensure_multi_polygon(thing, min_size).geoms` would iterate.
pub fn multi_polygon_members<G: Geom>(thing: &G, min_size: f64) -> GResult<Vec<Geometry>> {
    let mut polygons: Vec<Geometry> = Vec::new();
    if !thing.is_empty()? {
        match thing.geometry_type()? {
            GeometryTypes::MultiPolygon => polygons = children(thing)?,
            GeometryTypes::Polygon => polygons.push(Geom::clone(thing)?),
            GeometryTypes::GeometryCollection => {
                for shape in children(thing)? {
                    match shape.geometry_type()? {
                        GeometryTypes::MultiPolygon => polygons.extend(children(&shape)?),
                        GeometryTypes::Polygon => polygons.push(shape),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    if min_size > 0.0 {
        let mut kept = Vec::with_capacity(polygons.len());
        for polygon in polygons {
            if polygon.area()? > min_size {
                kept.push(polygon);
            }
        }
        polygons = kept;
    }
    Ok(polygons)
}

/// `ensure_multi_point(thing, line_endpoints=False)`.
pub fn ensure_multi_point<G: Geom>(thing: &G, line_endpoints: bool) -> GResult<Geometry> {
    let mut points: Vec<Geometry> = Vec::new();
    let endpoints = |line: &Geometry, points: &mut Vec<Geometry>| -> GResult<()> {
        let c = kernel::coords(line)?;
        if let (Some(&a), Some(&b)) = (c.first(), c.last()) {
            points.push(kernel::point(a)?);
            points.push(kernel::point(b)?);
        }
        Ok(())
    };
    if !thing.is_empty()? {
        match thing.geometry_type()? {
            GeometryTypes::MultiPoint => return Geom::clone(thing),
            GeometryTypes::Point => points.push(Geom::clone(thing)?),
            GeometryTypes::LineString if line_endpoints => endpoints(&Geom::clone(thing)?, &mut points)?,
            GeometryTypes::GeometryCollection => {
                for shape in children(thing)? {
                    match shape.geometry_type()? {
                        GeometryTypes::Point => points.push(shape),
                        GeometryTypes::MultiPoint => points.extend(children(&shape)?),
                        GeometryTypes::LineString if line_endpoints => endpoints(&shape, &mut points)?,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    multi(GeometryTypes::MultiPoint, points)
}

/// `ensure_polygon(thing)`: the polygon itself, or the biggest polygon of a
/// MultiPolygon / GeometryCollection (first one wins on equal areas). Other
/// geometry types are returned unchanged, as in Python. An empty collection
/// (where Python raises `IndexError`) yields an empty polygon.
pub fn ensure_polygon<G: Geom>(thing: &G) -> GResult<Geometry> {
    let kind = thing.geometry_type()?;
    if !matches!(kind, GeometryTypes::GeometryCollection | GeometryTypes::MultiPolygon) {
        return Geom::clone(thing);
    }
    let mut best: Option<(f64, Geometry)> = None;
    for polygon in multi_polygon_members(thing, 0.0)? {
        let area = polygon.area()?;
        if best.as_ref().map_or(true, |(a, _)| area > *a) {
            best = Some((area, polygon));
        }
    }
    match best {
        Some((_, polygon)) => Ok(polygon),
        None => Geometry::create_empty_polygon(),
    }
}

// ---------------------------------------------------------------------------
// shapely.affinity

/// The point function of `shapely.affinity.rotate(geometry, angle, origin)`
/// (degrees), with shapely's arithmetic.
pub fn rotation(angle: f64, origin: Point) -> impl Fn(Point) -> Point {
    let radians = angle * std::f64::consts::PI / 180.0;
    let zap = |v: f64| if v.abs() < 2.5e-16 { 0.0 } else { v };
    let (cos, sin) = (zap(radians.cos()), zap(radians.sin()));
    let xoff = origin.x - origin.x * cos + origin.y * sin;
    let yoff = origin.y - origin.x * sin - origin.y * cos;
    move |p| Point::new(cos * p.x + -sin * p.y + xoff, sin * p.x + cos * p.y + yoff)
}

/// `shapely.affinity.rotate(geometry, angle, origin)`, angle in degrees.
pub fn rotate_geometry<G: Geom>(geometry: &G, angle: f64, origin: Point) -> GResult<Geometry> {
    let turn = rotation(angle, origin);
    geometry.transform_xy(|x, y| -> GResult<(f64, f64)> {
        let p = turn(Point::new(x, y));
        Ok((p.x, p.y))
    })
}

// ---------------------------------------------------------------------------
// Point-list helpers

/// `cut_path(points, length)`: the leading part of the path that is `length`
/// long (the whole path if it is shorter). `length <= 0` (a crash in Python)
/// yields an empty path.
pub fn cut_path(points: &[Point], length: f64) -> Vec<Point> {
    if points.len() < 2 {
        return points.to_vec();
    }
    cut(points, length, false).0.unwrap_or_default()
}

/// `offset_points(pos1, pos2, offset_px, offset_proportional)`: expand or
/// contract two points about their midpoint (pull compensation, underlay inset).
pub fn offset_points(pos1: Point, pos2: Point, offset_px: (f64, f64), offset_proportional: (f64, f64)) -> (Point, Point) {
    let distance = (pos1 - pos2).length();

    if distance < 0.0001 {
        // Same point: no direction to offset in.
        return (pos1, pos2);
    }

    let mut offset_a = offset_px.0 + (distance * offset_proportional.0);
    let mut offset_b = offset_px.1 + (distance * offset_proportional.1);
    let offset_total = offset_a + offset_b;

    // don't contract beyond the midpoint, or we'll start expanding
    if offset_total < -distance {
        let scale = -distance / offset_total;
        offset_a *= scale;
        offset_b *= scale;
    }

    let out1 = pos1 + (pos1 - pos2).unit_py() * offset_a;
    let out2 = pos2 + (pos2 - pos1).unit_py() * offset_b;
    (out1, out2)
}

/// Python `round(x, ndigits)` (correctly rounded decimal, ties to even on the
/// exact binary value).
pub fn py_round(x: f64, ndigits: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.ndigits$}").parse().unwrap_or(x)
}

/// `remove_duplicate_points(path)`: round coordinates to 4 decimals and drop
/// consecutive duplicates. (Note: the returned points are the rounded ones.)
pub fn remove_duplicate_points(path: &[Point]) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::with_capacity(path.len());
    for p in path {
        let r = Point::new(py_round(p.x, 4), py_round(p.y, 4));
        if out.last() != Some(&r) {
            out.push(r);
        }
    }
    out
}

/// `line_string_to_point_list(line_string)`: vertices of a GEOS LineString /
/// LinearRing / Point.
pub fn line_string_to_point_list<G: Geom>(line_string: &G) -> GResult<Vec<Point>> {
    kernel::coords(line_string)
}

/// `coordinate_list_to_point_list(coordinate_list)`.
pub fn coordinate_list_to_point_list(coordinate_list: &[(f64, f64)]) -> Vec<Point> {
    coordinate_list.iter().map(|&(x, y)| Point::new(x, y)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Point {
        Point::new(x, y)
    }

    #[test]
    fn cut_basic() {
        let l = [p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0)];
        assert_eq!(cut(&l, 0.0, false), (None, Some(l.to_vec())));
        assert_eq!(cut(&l, 20.0, false), (Some(l.to_vec()), None));
        assert_eq!(cut(&l, 10.0, false), (Some(l[..2].to_vec()), Some(l[1..].to_vec())));
        assert_eq!(
            cut(&l, 0.75, true),
            (Some(vec![p(0.0, 0.0), p(10.0, 0.0), p(10.0, 5.0)]), Some(vec![p(10.0, 5.0), p(10.0, 10.0)]))
        );
    }

    #[test]
    fn cut_multiple_counts() {
        let l = [p(0.0, 0.0), p(10.0, 0.0)];
        let parts = cut_multiple(&l, &[7.0, 2.0], false);
        assert_eq!(
            parts,
            vec![Some(vec![p(0.0, 0.0), p(2.0, 0.0)]), Some(vec![p(2.0, 0.0), p(7.0, 0.0)]), Some(vec![p(7.0, 0.0), p(10.0, 0.0)])]
        );
        let parts = cut_multiple(&l, &[0.0, 5.0], false);
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0], None);
    }

    #[test]
    fn roll() {
        let ring = [p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)];
        let r = roll_linear_ring(&ring, 15.0, false);
        assert_eq!(r, vec![p(10.0, 5.0), p(10.0, 10.0), p(0.0, 10.0), p(0.0, 0.0), p(10.0, 0.0), p(10.0, 5.0)]);
        assert_eq!(roll_linear_ring(&ring, 0.0, false).len(), 5);
    }

    #[test]
    fn interpolate_matches_geos() {
        let l = [p(0.3, 0.1), p(10.7, 3.3), p(4.1, 17.9), p(4.1, 17.9), p(-3.0, 2.0)];
        let g = kernel::line_string(&l).unwrap();
        assert_eq!(line_length(&l), g.length().unwrap());
        for d in [-50.0, -3.3, 0.0, 0.1, 5.0, 10.880876, 11.0, 20.0, 26.9, 40.0, 100.0] {
            let ours = line_interpolate(&l, d);
            let theirs = kernel::point_coords(&g.interpolate(d).unwrap()).unwrap();
            assert_eq!(ours, theirs, "d={d}");
        }
        for f in [0.0, 0.25, 1.0 / 3.0, 0.9, 1.0] {
            let ours = line_interpolate_normalized(&l, f);
            let theirs = kernel::point_coords(&g.interpolate_normalized(f).unwrap()).unwrap();
            assert_eq!(ours, theirs, "f={f}");
        }
    }

    #[test]
    fn segmentize_matches_geos() {
        let l = [p(0.3, 0.1), p(10.7, 3.3), p(4.1, 17.9), p(4.1, 17.9), p(-3.0, 2.0)];
        let g = kernel::line_string(&l).unwrap();
        for tol in [0.7, 3.0, 5.5, 100.0] {
            let theirs = kernel::coords(&g.densify(tol).unwrap()).unwrap();
            assert_eq!(segmentize(&l, tol), theirs, "tol={tol}");
        }
    }

    #[test]
    fn point_distance_matches_geos() {
        let l = [p(0.3, 0.1), p(10.7, 3.3), p(4.1, 17.9), p(-3.0, 2.0)];
        let g = kernel::line_string(&l).unwrap();
        for q in [p(0.0, 0.0), p(5.0, 5.0), p(20.0, 3.0), p(4.0, 30.0), p(-1.0, 8.0)] {
            let theirs = kernel::point(q).unwrap().distance(&g).unwrap();
            assert!((point_line_distance(q, &l) - theirs).abs() < 1e-12);
        }
    }

    #[test]
    fn ensure_helpers() {
        let a = kernel::line_string(&[p(0.0, 0.0), p(1.0, 0.0)]).unwrap();
        let b = kernel::line_string(&[p(0.0, 0.0), p(5.0, 0.0)]).unwrap();
        let sq = kernel::polygon(&[p(0.0, 0.0), p(2.0, 0.0), p(2.0, 2.0), p(0.0, 2.0)], &[]).unwrap();
        let big = kernel::polygon(&[p(0.0, 0.0), p(4.0, 0.0), p(4.0, 4.0), p(0.0, 4.0)], &[]).unwrap();
        let gc = Geometry::create_geometry_collection(vec![
            Geom::clone(&a).unwrap(),
            Geom::clone(&sq).unwrap(),
            Geom::clone(&b).unwrap(),
            Geom::clone(&big).unwrap(),
            kernel::point(p(3.0, 3.0)).unwrap(),
        ])
        .unwrap();
        let mls = ensure_multi_line_string(&gc, 0.0).unwrap();
        assert_eq!(mls.get_num_geometries().unwrap(), 2);
        assert_eq!(ensure_multi_line_string(&gc, 2.0).unwrap().get_num_geometries().unwrap(), 1);
        assert_eq!(ensure_multi_line_string(&sq, 0.0).unwrap().get_num_geometries().unwrap(), 0);
        assert!(ensure_multi_line_string(&sq, 0.0).unwrap().is_empty().unwrap());
        assert_eq!(ensure_multi_polygon(&gc, 0.0).unwrap().get_num_geometries().unwrap(), 2);
        assert_eq!(ensure_multi_polygon(&gc, 5.0).unwrap().get_num_geometries().unwrap(), 1);
        assert_eq!(ensure_polygon(&gc).unwrap().area().unwrap(), 16.0);
        assert_eq!(ensure_multi_point(&gc, false).unwrap().get_num_geometries().unwrap(), 1);
        assert_eq!(ensure_multi_point(&gc, true).unwrap().get_num_geometries().unwrap(), 5);
        assert_eq!(ensure_geometry_collection(&mls).unwrap().get_num_geometries().unwrap(), 2);
        assert_eq!(geometry_collection_members(&a).unwrap().len(), 1);
    }

    #[test]
    fn offset_and_dedupe() {
        let (a, b) = offset_points(p(0.0, 0.0), p(10.0, 0.0), (1.0, 2.0), (0.0, 0.1));
        assert_eq!((a, b), (p(-1.0, 0.0), p(13.0, 0.0)));
        // contraction is limited to the midpoint
        let (a, b) = offset_points(p(0.0, 0.0), p(10.0, 0.0), (-20.0, -20.0), (0.0, 0.0));
        assert_eq!((a, b), (p(5.0, 0.0), p(5.0, 0.0)));
        assert_eq!(py_round(2.675, 2), 2.67);
        assert_eq!(py_round(0.00005, 4), 0.0001); // 0.00005 is slightly above the tie in binary
        assert_eq!(remove_duplicate_points(&[p(1.00001, 2.0), p(1.00002, 2.0), p(1.0002, 2.0)]), vec![p(1.0, 2.0), p(1.0002, 2.0)]);
        assert_eq!(cut_path(&[p(0.0, 0.0), p(10.0, 0.0)], 4.0), vec![p(0.0, 0.0), p(4.0, 0.0)]);
    }
}
