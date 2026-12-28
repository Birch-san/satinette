//! Port of Ink/Stitch `lib/utils/clamp_path.py` (GPL-3.0-or-later).
//!
//! Constrains a path to a polygon by replacing the parts that leave it with
//! the shortest way round the polygon border. All geometry is done in GEOS,
//! like the shapely original.

use crate::error::{Error, Result};
use crate::geom::Point;
use crate::kernel::{self, Geom, Geometry};
use crate::utils::geometry::{ensure_multi_line_string_points, geometry_collection_members, line_length, segmentize};

/// `path_to_segments(path)`: the 2-point segments of a path.
pub fn path_to_segments(path: &[Point]) -> Vec<[Point; 2]> {
    path.windows(2).map(|w| [w[0], w[1]]).collect()
}

/// `segments_to_path(segments, max_stitch_length=0)`: join contiguous
/// polylines into one point list, optionally densifying each to
/// `max_stitch_length`.
pub fn segments_to_path(segments: &[Vec<Point>], max_stitch_length: f64) -> Vec<Point> {
    let Some(first) = segments.first().and_then(|s| s.first()) else {
        return Vec::new();
    };
    let mut coords = vec![*first];
    for segment in segments {
        if max_stitch_length > 0.0 && segment.len() >= 2 {
            coords.extend_from_slice(&segmentize(segment, max_stitch_length)[1..]);
        } else if segment.len() > 1 {
            coords.extend_from_slice(&segment[1..]);
        }
    }
    coords
}

/// `fix_starting_point(border_pieces)`: when a ring was split in two places
/// GEOS also splits at the ring's own start, giving three pieces; rejoin the
/// two that touch the starting point.
pub fn fix_starting_point(mut border_pieces: Vec<Vec<Point>>) -> Vec<Vec<Point>> {
    if border_pieces.len() == 3 {
        let first = border_pieces.remove(0);
        let mut joined = border_pieces.pop().unwrap_or_default();
        joined.extend_from_slice(first.get(1..).unwrap_or(&[]));
        vec![border_pieces.pop().unwrap_or_default(), joined]
    } else {
        // We probably cut exactly at the starting point.
        border_pieces
    }
}

/// `adjust_line_end(line, end)`: reverse `line` if necessary so that it ends
/// near the geometry `end`.
pub fn adjust_line_end<G: Geom>(line: Vec<Point>, end: &G) -> Result<Vec<Point>> {
    let (Some(&s), Some(&e)) = (line.first(), line.last()) else {
        return Ok(line);
    };
    let line_start = kernel::point(s)?;
    let line_end = kernel::point(e)?;
    if line_end.distance(end)? < line_start.distance(end)? {
        Ok(line)
    } else {
        Ok(line.into_iter().rev().collect())
    }
}

/// `find_border(polygon, point)`: the first interior ring (longer than 0.1)
/// that intersects `point`, else the exterior ring.
pub fn find_border<P: Geom, G: Geom>(polygon: &P, point: &G) -> Result<Geometry> {
    for i in 0..polygon.get_num_interior_rings()? {
        let border = polygon.get_interior_ring_n(i)?;
        if border.length()? > 0.1 && border.intersects(point)? {
            return Ok(Geom::clone(&border)?);
        }
    }
    Ok(Geom::clone(&polygon.get_exterior_ring()?)?)
}

/// A point buffered into the little diamond Python builds with
/// `point.buffer(0.01, quad_segs=1)`.
fn tiny_buffer(p: Point) -> Result<Geometry> {
    Ok(kernel::point(p)?.buffer(0.01, 1)?)
}

/// The shorter way round `border` between two buffered points.
fn shorter_border_piece<B: Geom>(border: &B, a: Geometry, b: Geometry) -> Result<Vec<Point>> {
    let cutters = Geometry::create_multipolygon(vec![a, b])?;
    // (the border itself, not a copy made of its coordinates: it carries the
    // precision grid of the fill's shape, to which GEOS rounds the result)
    let pieces = ensure_multi_line_string_points(&border.difference(&cutters)?, 0.0)?;
    let pieces = fix_starting_point(pieces);
    let mut best: Option<(f64, Vec<Point>)> = None;
    for piece in pieces {
        let len = line_length(&piece);
        if best.as_ref().map_or(true, |(l, _)| len < *l) {
            best = Some((len, piece));
        }
    }
    best.map(|(_, piece)| piece).ok_or_else(|| Error::Other("clamp_path: polygon border has no pieces".into()))
}

/// `clamp_fully_external_path(path, polygon)`: for a path entirely outside
/// the polygon, the shorter piece of the exterior between the points nearest
/// to the path's start and end.
pub fn clamp_fully_external_path<P: Geom>(path: &[Point], polygon: &P) -> Result<Vec<Point>> {
    let (Some(&first), Some(&last)) = (path.first(), path.last()) else {
        return Ok(Vec::new());
    };
    let start = kernel::point(first)?;
    let end = kernel::point(last)?;
    let exterior = polygon.get_exterior_ring()?;

    let start_on_outline = tiny_buffer(kernel::nearest_points(&start, &exterior)?.1)?;
    let end_on_outline = tiny_buffer(kernel::nearest_points(&end, &exterior)?.1)?;

    let shorter = shorter_border_piece(&exterior, start_on_outline, end_on_outline)?;
    adjust_line_end(shorter, &start)
}

/// Whether the linked GEOS is newer than the 3.13 line Ink/Stitch v3.3.0
/// ships (3.13.1). Newer versions merge and reorder the lines resulting from
/// an overlay.
fn geos_merges_overlay_lines() -> bool {
    static NEWER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *NEWER.get_or_init(|| {
        let v = geos::version().unwrap_or_default();
        let mut parts = v.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).map(|s| s.parse::<u32>().unwrap_or(0));
        let (major, minor) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        (major, minor) > (3, 13)
    })
}

/// Bring the pieces of `LineString(path).difference(boundary)` into the form
/// GEOS 3.13 produces (what the algorithm below was written against): one
/// piece per stretch between consecutive contacts with the boundary, in path
/// order and direction.
///
/// GEOS 3.13 already returns that, so this is a no-op there; later versions
/// merge pieces that meet at a boundary crossing and may reorder them.
fn normalize_split_path<B: Geom>(members: Vec<Geometry>, path: &[Point], boundary: &B) -> Result<Vec<Geometry>> {
    if !geos_merges_overlay_lines() {
        return Ok(members);
    }
    let mut pieces: Vec<Vec<Point>> = Vec::new();
    for member in &members {
        let coords = kernel::coords(member)?;
        if coords.len() < 3 {
            pieces.push(coords);
            continue;
        }
        let mut current = vec![coords[0]];
        for (i, &c) in coords.iter().enumerate().skip(1) {
            current.push(c);
            if i < coords.len() - 1 && kernel::point(c)?.distance(boundary)? < 1e-9 {
                pieces.push(std::mem::replace(&mut current, vec![c]));
            }
        }
        pieces.push(current);
    }
    let mut keyed: Vec<(f64, Vec<Point>)> = pieces
        .into_iter()
        .map(|mut piece| {
            let a = crate::geom::project(path, piece[0]);
            let b = crate::geom::project(path, piece[piece.len() - 1]);
            if a > b {
                piece.reverse();
            }
            (a.min(b), piece)
        })
        .collect();
    keyed.sort_by(|x, y| x.0.total_cmp(&y.0));
    keyed
        .into_iter()
        .map(|(_, piece)| if piece.len() >= 2 { Ok(kernel::line_string(&piece)?) } else { Ok(kernel::point(piece[0])?) })
        .collect()
}

/// `clamp_path_to_polygon(path, polygon, max_stitch_length=0,
/// check_distance=True)`: constrain a path to a Polygon.
///
/// The path is expected to have at least some part inside the polygon.
/// `max_stitch_length > 0` densifies the result.
/// Description: <https://gis.stackexchange.com/questions/428848/clamp-linestring-to-polygon>
pub fn clamp_path_to_polygon<P: Geom>(path: &[Point], polygon: &P, max_stitch_length: f64, check_distance: bool) -> Result<Vec<Point>> {
    if path.len() < 2 {
        return Ok(path.to_vec());
    }
    let start = path[0];
    let end = path[path.len() - 1];

    // This splits the path at the points where it intersects with the polygon
    // border and returns the pieces in the same order as the original path.
    let boundary = polygon.boundary()?;
    let split = kernel::line_string(path)?.difference(&boundary)?;
    let split_geoms = normalize_split_path(geometry_collection_members(&split)?, path, &boundary)?;

    // contains() checks can fail without the buffer.
    let Ok(buffered) = polygon.buffer(1e-9, 16) else {
        // Buffering fails for very large coordinates; Ink/Stitch then leaves
        // the path alone (issue #4219).
        return Ok(path.to_vec());
    };
    let buffered_polygon = buffered.to_prepared_geom()?;

    if split_geoms.len() == 1 && buffered_polygon.contains(&split_geoms[0])? {
        // The path never intersects with the polygon border, so it's entirely inside.
        return Ok(path.to_vec());
    }

    // Add the start and end points to avoid losing part of the path if the
    // start or end coincides with the polygon boundary
    let mut split_path = Vec::with_capacity(split_geoms.len() + 2);
    split_path.push(kernel::point(start)?);
    split_path.extend(split_geoms);
    split_path.push(kernel::point(end)?);

    // _clamp_path
    let mut last_point_inside: Option<Point> = None;
    let mut was_inside = false;
    let mut result: Vec<Vec<Point>> = Vec::new();

    for segment in &split_path {
        if buffered_polygon.contains(segment)? {
            let coords = kernel::coords(segment)?;
            let (Some(&seg_start), Some(&seg_end)) = (coords.first(), coords.last()) else {
                continue;
            };

            // Either we traveled outside the shape for a while, or part of the
            // path was removed by difference() because it coincided with the border.
            if let Some(exit) = last_point_inside {
                if !was_inside || (check_distance && exit.distance(seg_start) > 0.01) {
                    // Add a path along the border between the exiting and
                    // entering points, buffered a bit to ensure intersection.
                    let exit_point = tiny_buffer(exit)?;
                    let entry_point = tiny_buffer(seg_start)?;

                    if !exit_point.intersects(&entry_point)? {
                        let border = find_border(polygon, &exit_point)?;
                        let entry_copy = Geom::clone(&entry_point)?;
                        // Shortest way along the border; direction fixed by adjust_line_end.
                        let shorter = shorter_border_piece(&border, entry_copy, exit_point)?;
                        result.push(adjust_line_end(shorter, &entry_point)?);
                    }
                }
            }

            result.push(coords);
            was_inside = true;
            last_point_inside = Some(seg_end);
        } else {
            was_inside = false;
        }
    }

    if result.is_empty() {
        return clamp_fully_external_path(path, polygon);
    }

    Ok(segments_to_path(&result, max_stitch_length))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Point {
        Point::new(x, y)
    }

    fn u_shape() -> Geometry {
        // A "U": 30x30 square with a notch cut from the top, x in 10..20, y in 0..20
        kernel::polygon(
            &[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 20.0), p(20.0, 20.0), p(20.0, 0.0), p(30.0, 0.0), p(30.0, 30.0), p(0.0, 30.0)],
            &[],
        )
        .unwrap()
    }

    #[test]
    fn inside_path_is_untouched() {
        let path = [p(2.0, 25.0), p(28.0, 25.0)];
        assert_eq!(clamp_path_to_polygon(&path, &u_shape(), 0.0, true).unwrap(), path.to_vec());
    }

    #[test]
    fn crossing_the_notch_follows_the_border() {
        let path = [p(5.0, 10.0), p(25.0, 10.0)];
        let out = clamp_path_to_polygon(&path, &u_shape(), 0.0, true).unwrap();
        assert_eq!(out.first(), Some(&p(5.0, 10.0)));
        assert_eq!(out.last(), Some(&p(25.0, 10.0)));
        // goes down the notch wall, along its bottom and back up
        assert!(out.iter().any(|q| q.distance(p(10.0, 20.0)) < 1e-9), "{out:?}");
        assert!(out.iter().any(|q| q.distance(p(20.0, 20.0)) < 1e-9), "{out:?}");
        let len = line_length(&out);
        assert!((len - 40.0).abs() < 0.1, "{len} {out:?}");
        let dense = clamp_path_to_polygon(&path, &u_shape(), 2.0, true).unwrap();
        assert!(dense.len() > out.len());
        // (Faithful quirk: each piece's first coordinate is dropped when joining, so the hop
        // onto a border piece is not densified.)
    }

    #[test]
    fn external_path() {
        let path = [p(12.0, 5.0), p(18.0, 5.0)];
        let out = clamp_path_to_polygon(&path, &u_shape(), 0.0, true).unwrap();
        assert!(!out.is_empty());
        // runs along the notch: from the left wall to the right wall
        // (adjust_line_end makes it END near the path's start)
        assert!(out[0].distance(p(20.0, 5.0)) < 0.02, "{out:?}");
        assert!(out[out.len() - 1].distance(p(10.0, 5.0)) < 0.02, "{out:?}");
    }
}
