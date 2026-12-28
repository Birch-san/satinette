//! Thin helpers over the GEOS geometry kernel.
//!
//! Ink/Stitch does its planar geometry with shapely, which is a wrapper over
//! GEOS. Using GEOS here too keeps buffers, offsets, boolean operations and
//! validity fixes numerically identical to the reference implementation.
//! Everything GEOS-specific that is shared between modules lives here so the
//! kernel could be swapped for a pure-Rust one later.

use crate::geom::{Point, Polyline};
pub use geos::{Geom, Geometry, GeometryTypes};
use geos::{CoordDimensions, CoordSeq};

pub type GResult<T> = geos::GResult<T>;

pub fn coord_seq(points: &[Point]) -> GResult<CoordSeq> {
    let mut buf = Vec::with_capacity(points.len() * 2);
    for p in points {
        buf.push(p.x);
        buf.push(p.y);
    }
    CoordSeq::new_from_buffer(&buf, points.len(), geos::CoordType::XY)
}

pub fn point(p: Point) -> GResult<Geometry> {
    Geometry::create_point(coord_seq(&[p])?)
}

/// LineString; needs at least 2 points (GEOS rejects 1-point lines).
pub fn line_string(points: &[Point]) -> GResult<Geometry> {
    Geometry::create_line_string(coord_seq(points)?)
}

/// Closed ring; the first point is repeated at the end if necessary.
pub fn linear_ring(points: &[Point]) -> GResult<Geometry> {
    let mut pts = points.to_vec();
    if pts.first() != pts.last() {
        if let Some(first) = pts.first().copied() {
            pts.push(first);
        }
    }
    Geometry::create_linear_ring(coord_seq(&pts)?)
}

pub fn polygon(exterior: &[Point], holes: &[Polyline]) -> GResult<Geometry> {
    let ext = linear_ring(exterior)?;
    let ints = holes.iter().map(|h| linear_ring(h)).collect::<GResult<Vec<_>>>()?;
    Geometry::create_polygon(ext, ints)
}

pub fn multi_line_string(lines: &[Polyline]) -> GResult<Geometry> {
    Geometry::create_multiline_string(lines.iter().map(|l| line_string(l)).collect::<GResult<Vec<_>>>()?)
}

/// Coordinates of a Point, LineString or LinearRing.
pub fn coords<G: Geom>(g: &G) -> GResult<Polyline> {
    let cs = g.get_coord_seq()?;
    let buf = cs.as_buffer(Some(geos::CoordType::XY))?;
    Ok(buf.chunks_exact(2).map(|c| Point::new(c[0], c[1])).collect())
}

pub fn point_coords<G: Geom>(g: &G) -> GResult<Point> {
    Ok(Point::new(g.get_x()?, g.get_y()?))
}

/// The component geometries of a collection (or the geometry itself, cloned,
/// if it is not a collection) — like iterating shapely's `.geoms`.
pub fn parts<G: Geom>(g: &G) -> GResult<Vec<Geometry>> {
    use GeometryTypes::*;
    match g.geometry_type()? {
        MultiPoint | MultiLineString | MultiPolygon | GeometryCollection => {
            let n = g.get_num_geometries()?;
            (0..n).map(|i| Geom::clone(&g.get_geometry_n(i)?)).collect()
        }
        _ => Ok(vec![Geom::clone(g)?]),
    }
}

/// All LineStrings inside a geometry (recursing into collections), as
/// polylines. Polygons and points are skipped.
pub fn line_strings<G: Geom>(g: &G) -> GResult<Vec<Polyline>> {
    use GeometryTypes::*;
    let mut out = Vec::new();
    match g.geometry_type()? {
        LineString | LinearRing => {
            if !g.is_empty()? {
                out.push(coords(g)?);
            }
        }
        MultiLineString | GeometryCollection => {
            for i in 0..g.get_num_geometries()? {
                out.extend(line_strings(&g.get_geometry_n(i)?)?);
            }
        }
        _ => {}
    }
    Ok(out)
}

/// All Polygons inside a geometry (recursing into collections).
pub fn polygons<G: Geom>(g: &G) -> GResult<Vec<Geometry>> {
    use GeometryTypes::*;
    let mut out = Vec::new();
    match g.geometry_type()? {
        Polygon => {
            if !g.is_empty()? {
                out.push(Geom::clone(g)?);
            }
        }
        MultiPolygon | GeometryCollection => {
            for i in 0..g.get_num_geometries()? {
                out.extend(polygons(&g.get_geometry_n(i)?)?);
            }
        }
        _ => {}
    }
    Ok(out)
}

/// (exterior, holes) of a Polygon as closed vertex lists.
pub fn polygon_rings<G: Geom>(g: &G) -> GResult<(Polyline, Vec<Polyline>)> {
    let ext = coords(&g.get_exterior_ring()?)?;
    let n = g.get_num_interior_rings()?;
    let holes = (0..n).map(|i| coords(&g.get_interior_ring_n(i)?)).collect::<GResult<Vec<_>>>()?;
    Ok((ext, holes))
}

/// shapely `nearest_points(a, b)`: (point on a, point on b).
pub fn nearest_points<A: Geom, B: Geom>(a: &A, b: &B) -> GResult<(Point, Point)> {
    let cs = a.nearest_points(b)?;
    Ok((Point::new(cs.get_x(0)?, cs.get_y(0)?), Point::new(cs.get_x(1)?, cs.get_y(1)?)))
}

pub fn bounds<G: Geom>(g: &G) -> GResult<(f64, f64, f64, f64)> {
    Ok((g.get_x_min()?, g.get_y_min()?, g.get_x_max()?, g.get_y_max()?))
}

#[allow(unused)]
fn _dims() -> CoordDimensions {
    CoordDimensions::TwoD
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_ops() {
        let sq = polygon(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0), Point::new(0.0, 10.0)], &[]).unwrap();
        assert_eq!(sq.area().unwrap(), 100.0);
        let (ext, holes) = polygon_rings(&sq).unwrap();
        assert_eq!(ext.len(), 5);
        assert!(holes.is_empty());
        let l = line_string(&[Point::new(-5.0, 5.0), Point::new(15.0, 5.0)]).unwrap();
        let clipped = line_strings(&l.intersection(&sq).unwrap()).unwrap();
        assert_eq!(clipped, vec![vec![Point::new(0.0, 5.0), Point::new(10.0, 5.0)]]);
        let (a, _b) = nearest_points(&sq, &point(Point::new(20.0, 5.0)).unwrap()).unwrap();
        assert_eq!(a, Point::new(10.0, 5.0));
    }
}
