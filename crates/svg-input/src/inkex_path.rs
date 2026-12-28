//! Path helpers reproducing inkex: `get_path()` of the basic shapes, the
//! `CubicSuperPath.transform` round trip, and `Transform.__str__` rounding.

use crate::dom::{Dom, NodeId};
use crate::units::{opt_to_px, parse_transform};
use crate::transform::Transform;
use inkstitch_core::geom::{CspNode, Point, SubPath};
use crate::path_data::parse_path;
use inkstitch_core::svgpath::{arc_to_cubics, PathCmd};

pub const EMBROIDERABLE_TAGS: [&str; 7] = ["path", "line", "polyline", "polygon", "rect", "ellipse", "circle"];

pub fn is_embroiderable(dom: &Dom, node: NodeId) -> bool {
    let n = dom.node(node);
    n.ns == crate::dom::SVG_NS && EMBROIDERABLE_TAGS.contains(&n.tag.as_str())
}

/// inkex `element.get_path()` for the embroiderable elements, as absolute
/// commands. Empty when the element has no geometry attribute at all.
pub fn shape_commands(dom: &Dom, node: NodeId) -> Vec<PathCmd> {
    let get = |name: &str| dom.attr(node, name);
    let dim = |name: &str| opt_to_px(get(name));
    match dom.node(node).tag.as_str() {
        "path" => get("d").map(parse_path).unwrap_or_default(),
        "polyline" => get("points").map(|p| parse_path(&format!("M{p}"))).unwrap_or_default(),
        "polygon" => get("points").map(|p| parse_path(&format!("M{p} Z"))).unwrap_or_default(),
        "line" => vec![PathCmd::Move(Point::new(dim("x1"), dim("y1"))), PathCmd::Line(Point::new(dim("x2"), dim("y2")))],
        "rect" => {
            let (left, top, width, height) = (dim("x"), dim("y"), dim("width"), dim("height"));
            let (right, bottom) = (left + width, top + height);
            // rx falls back to ry and vice versa
            let rx_attr = opt_to_px(get("rx").or(get("ry")));
            let ry_attr = opt_to_px(get("ry").or(get("rx")));
            if rx_attr != 0.0 || ry_attr != 0.0 {
                let rx = (if rx_attr > 0.0 { rx_attr } else { ry_attr }).min(width / 2.0);
                let ry = (if ry_attr > 0.0 { ry_attr } else { rx_attr }).min(height / 2.0);
                let cpts = [left + rx, right - rx, top + ry, bottom - ry];
                let arc = |x: f64, y: f64| PathCmd::Arc { rx, ry, x_axis_rotation: 0.0, large_arc: false, sweep: true, to: Point::new(x, y) };
                vec![
                    PathCmd::Move(Point::new(cpts[0], top)),
                    PathCmd::Line(Point::new(cpts[1], top)),
                    arc(right, cpts[2]),
                    PathCmd::Line(Point::new(right, cpts[3])),
                    arc(cpts[1], bottom),
                    PathCmd::Line(Point::new(cpts[0], bottom)),
                    arc(left, cpts[3]),
                    PathCmd::Line(Point::new(left, cpts[2])),
                    arc(cpts[0], top),
                    PathCmd::Close { absolute: false }, // inkex writes "... z"
                ]
            } else {
                // "M left,top h width v height h -width z"
                let p1 = Point::new(left + width, top);
                let p2 = Point::new(p1.x, top + height);
                let p3 = Point::new(p2.x + -width, p2.y);
                vec![PathCmd::Move(Point::new(left, top)), PathCmd::Line(p1), PathCmd::Line(p2), PathCmd::Line(p3), PathCmd::Close { absolute: false }]
            }
        }
        tag @ ("circle" | "ellipse") => {
            let (rx, ry) = if tag == "circle" { (dim("r"), dim("r")) } else { (dim("rx"), dim("ry")) };
            let (cx, cy) = (dim("cx"), dim("cy"));
            // "M cx,y a rx,ry 0 1 0 rx,ry a rx,ry 0 0 0 -rx,-ry z" with y = cy - ry
            let start = Point::new(cx, cy - ry);
            let mid = Point::new(start.x + rx, start.y + ry);
            // the second (relative) arc starts from the computed end of the first
            let mid_computed = arc_to_cubics(start, rx, ry, 0.0, true, false, mid).last().map(|c| c.2).unwrap_or(mid);
            let end = Point::new(mid_computed.x + -rx, mid_computed.y + -ry);
            vec![
                PathCmd::Move(start),
                PathCmd::Arc { rx, ry, x_axis_rotation: 0.0, large_arc: true, sweep: false, to: mid },
                PathCmd::Arc { rx, ry, x_axis_rotation: 0.0, large_arc: false, sweep: false, to: end },
                PathCmd::Close { absolute: false }, // inkex writes "... z"
            ]
        }
        _ => Vec::new(),
    }
}

/// Python `cmath.isclose` on points.
fn is_close(a: Point, b: Point, rtol: f64, atol: f64) -> bool {
    let diff = (a - b).x.hypot((a - b).y);
    let (la, lb) = (a.x.hypot(a.y), b.x.hypot(b.y));
    diff <= (rtol * la.max(lb)).max(atol)
}

fn is_on(a: Point, b: Point, c: Point, tol: f64) -> bool {
    let collinear = ((b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y)).abs() < tol;
    let within = |val_b: f64, val_a: f64, val_c: f64| (val_a <= val_b && val_b <= val_c) || (val_c <= val_b && val_b <= val_a);
    collinear && if (a.x - b.x).abs() > 1e-13 { within(a.x, b.x, c.x) } else { within(a.y, b.y, c.y) }
}

/// inkex `CubicSuperPath.is_line`.
fn is_line(previous: &CspNode, segment: &CspNode) -> bool {
    const RTOL: f64 = 1e-5;
    const ATOL: f64 = 1e-8;
    let retracted = is_close(previous[1], previous[2], RTOL, ATOL) && is_close(segment[0], segment[1], RTOL, ATOL);
    if retracted {
        return true;
    }
    is_on(segment[0], segment[1], previous[2], ATOL) && is_on(previous[2], previous[1], segment[0], ATOL)
}

/// inkex `CubicSuperPath.transform`, which Ink/Stitch's `apply_transforms`
/// calls: the superpath is converted back to path commands, transformed and
/// converted to a superpath again. Besides transforming every point this
///
/// * retracts the handles of segments that are straight lines, and
/// * replaces a final straight segment that ends (almost) on the subpath's
///   first point by a close-path, so the last node becomes an exact copy of
///   the first one.
pub fn csp_transform(path: &[SubPath], t: &Transform) -> Vec<SubPath> {
    let mut out = Vec::with_capacity(path.len());
    for sp in path {
        let Some(first) = sp.nodes.first() else { continue };
        let mut nodes: Vec<CspNode> = Vec::with_capacity(sp.nodes.len());
        let p0 = t.apply(first[1]);
        nodes.push([p0, p0, p0]);
        let last_index = sp.nodes.len() - 1;
        for i in 1..sp.nodes.len() {
            let previous = &sp.nodes[i - 1];
            let segment = &sp.nodes[i];
            if is_line(previous, segment) {
                if i == last_index && is_close(segment[1], first[1], 1e-5, 1e-8) {
                    // ZoneClose: duplicate the first node
                    let first_new = nodes[0];
                    nodes.push(first_new);
                } else {
                    let p = t.apply(segment[1]);
                    // Line: the previous node keeps a retracted handle
                    if let Some(last) = nodes.last_mut() {
                        last[2] = last[1];
                    }
                    nodes.push([p, p, p]);
                }
            } else {
                let c1 = t.apply(previous[2]);
                let c2 = t.apply(segment[0]);
                let p = t.apply(segment[1]);
                if let Some(last) = nodes.last_mut() {
                    last[2] = c1;
                }
                nodes.push([c2, p, p]);
            }
        }
        out.push(SubPath { nodes, closed: sp.closed, closed_absolute: sp.closed_absolute });
    }
    out
}

/// `Transform(node.get('transform'))` as Ink/Stitch sees it: every time
/// Ink/Stitch reads a `transform` attribute through `node.get('transform')`
/// or assigns `node.transform`, the matrix goes through inkex's lossy string
/// form (six significant digits, with near-translations, near-scales and
/// near-rotations simplified). `None` stands for the identity.
pub fn attr_transform_rounded(dom: &Dom, node: NodeId) -> Option<Transform> {
    let s = dom.attr(node, "transform")?;
    parse_transform(s).str_roundtrip()
}

/// inkex `node.transform` as Ink/Stitch effectively sees it.
///
/// The first access to an element's `transform` property makes inkex write
/// the attribute back in its lossy string form, so every later access reads
/// the rounded matrix. By the time Ink/Stitch uses `node.transform` for
/// something that reaches the stitches (clone resolution, clip paths) the
/// attribute has practically always been normalised already (cache-key
/// computation reads the paths of the element, of a clone's source and of
/// its descendants), so the rounded value is used throughout.
pub fn own_transform(dom: &Dom, node: NodeId) -> Transform {
    attr_transform_rounded(dom, node).unwrap_or(Transform::IDENTITY)
}

#[cfg(test)]
mod tests {
    use super::*;
    use inkstitch_core::svgpath::parse_to_superpath;

    #[test]
    fn roundtrip_snaps_closing_line() {
        // last straight segment ends within tolerance of the start: becomes
        // an exact copy of the first node
        let sp = parse_to_superpath("M 100,100 L 200,100 L 200,200 L 100.0000001,100");
        let out = csp_transform(&sp, &Transform::IDENTITY);
        assert_eq!(out[0].nodes.len(), 4);
        assert_eq!(out[0].nodes[3][1], Point::new(100.0, 100.0));
        // a curve that happens to end on the start is left alone
        let sp = parse_to_superpath("M 0,0 L 10,0 C 10,10 0,10 0,0.000000001");
        let out = csp_transform(&sp, &Transform::IDENTITY);
        assert_eq!(out[0].nodes[2][1], Point::new(0.0, 0.000000001));
        // transform is applied to points and handles
        let sp = parse_to_superpath("M 0,0 C 1,2 3,4 5,6");
        let out = csp_transform(&sp, &Transform::new(2.0, 0.0, 0.0, 3.0, 10.0, 20.0));
        assert_eq!(out[0].nodes[0], [Point::new(10.0, 20.0), Point::new(10.0, 20.0), Point::new(12.0, 26.0)]);
        assert_eq!(out[0].nodes[1][0], Point::new(16.0, 32.0));
        assert_eq!(out[0].nodes[1][1], Point::new(20.0, 38.0));
    }
}
