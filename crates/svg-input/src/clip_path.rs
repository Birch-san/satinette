//! Path algebra for clip outlines.
//!
//! inkex builds the path of a `<clipPath>` (or any group) by transforming
//! each child's path and concatenating the results **without making them
//! absolute**: `Path.transform` keeps relative commands relative (only the
//! very first command absorbs the translation, and `h`/`v` become absolute
//! lines), so in the concatenation a child path that starts with a relative
//! `m` is positioned relative to where the previous child's path ended.
//! Ink/Stitch inherits that, so it is reproduced here with a small path
//! representation that remembers which commands are relative.

use crate::units::numbers;
use crate::transform::Transform;
use inkstitch_core::geom::Point;
use crate::path_data::parse_path;
use inkstitch_core::svgpath::{arc_to_cubics, PathCmd};

#[derive(Copy, Clone, Debug, PartialEq)]
enum Kind {
    Move,
    Line,
    Curve,
    Quad,
    Close,
}

/// One command; `pts` are positions, or offsets from the current point when
/// `rel` is set.
#[derive(Clone, Debug, PartialEq)]
pub struct Seg {
    rel: bool,
    kind: Kind,
    pts: Vec<Point>,
}

/// The command letter of every segment of a path data string, with implicit
/// repetitions expanded. `None` if the string is too irregular to tell.
fn segment_letters(d: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let bytes = d.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if !b"MmLlHhVvCcSsQqTtAaZz".contains(&c) {
            if c.is_ascii_alphabetic() && c != b'e' && c != b'E' {
                return None;
            }
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < bytes.len() && !(bytes[j].is_ascii_alphabetic() && bytes[j] != b'e' && bytes[j] != b'E') {
            j += 1;
        }
        let count = numbers(&d[i + 1..j]).len();
        let nargs = match c.to_ascii_uppercase() {
            b'M' | b'L' | b'T' => 2,
            b'H' | b'V' => 1,
            b'C' => 6,
            b'S' | b'Q' => 4,
            b'A' => 7,
            _ => 0,
        };
        if nargs == 0 {
            out.push(c);
        } else {
            if count == 0 || count % nargs != 0 {
                return None;
            }
            for k in 0..count / nargs {
                out.push(match (c, k) {
                    (b'M', 1..) => b'L',
                    (b'm', 1..) => b'l',
                    _ => c,
                });
            }
        }
        i = j;
    }
    Some(out)
}

/// A path as inkex holds it after `Path.transform` (with `h`/`v` already
/// turned into absolute lines and arcs into cubics).
pub fn from_commands(cmds: &[PathCmd], letters: Option<&[u8]>) -> Vec<Seg> {
    from_commands_at(cmds, letters, Point::default(), Point::default())
}

/// The path of a `<path>` element's `d` attribute.
pub fn from_d(d: &str) -> Vec<Seg> {
    let letters = segment_letters(d);
    // arcs expand into several curves, so letters only line up without them
    let cmds = parse_path(d);
    if cmds.iter().any(|c| matches!(c, PathCmd::Arc { .. })) {
        // expand per command so that the relative flag follows each arc
        let mut out = Vec::new();
        let mut prev = Point::default();
        let mut start = Point::default();
        let letters = letters.filter(|l| l.len() == cmds.len());
        for (i, cmd) in cmds.iter().enumerate() {
            let letter = letters.as_ref().map(|l| [l[i]]);
            let mut segs = from_commands_at(std::slice::from_ref(cmd), letter.as_ref().map(|l| &l[..]), prev, start);
            match *cmd {
                PathCmd::Move(p) => {
                    prev = p;
                    start = p;
                }
                PathCmd::Close { .. } => prev = start,
                PathCmd::Arc { rx, ry, x_axis_rotation, large_arc, sweep, to } => {
                    prev = arc_to_cubics(prev, rx, ry, x_axis_rotation, large_arc, sweep, to).last().map(|c| c.2).unwrap_or(to);
                }
                other => prev = other.end_point().unwrap_or(prev),
            }
            out.append(&mut segs);
        }
        return out;
    }
    from_commands(&cmds, letters.as_deref())
}

fn from_commands_at(cmds: &[PathCmd], letters: Option<&[u8]>, prev: Point, start: Point) -> Vec<Seg> {
    let letters = letters.filter(|l| l.len() == cmds.len());
    let mut out = Vec::new();
    let mut prev = prev;
    let mut start = start;
    for (i, cmd) in cmds.iter().enumerate() {
        let rel = letters.is_some_and(|l| l[i].is_ascii_lowercase() && !matches!(l[i], b'h' | b'v' | b'z'));
        let mut push = |kind: Kind, pts: &[Point], prev: Point| {
            out.push(Seg { rel, kind, pts: if rel { pts.iter().map(|&p| p - prev).collect() } else { pts.to_vec() } });
        };
        match *cmd {
            PathCmd::Move(p) => {
                push(Kind::Move, &[p], prev);
                prev = p;
                start = p;
            }
            PathCmd::Line(p) => {
                push(Kind::Line, &[p], prev);
                prev = p;
            }
            PathCmd::Curve(c1, c2, p) => {
                push(Kind::Curve, &[c1, c2, p], prev);
                prev = p;
            }
            PathCmd::Quad(c, p) => {
                push(Kind::Quad, &[c, p], prev);
                prev = p;
            }
            PathCmd::Arc { rx, ry, x_axis_rotation, large_arc, sweep, to } => {
                for (c1, c2, p) in arc_to_cubics(prev, rx, ry, x_axis_rotation, large_arc, sweep, to) {
                    push(Kind::Curve, &[c1, c2, p], prev);
                    prev = p;
                }
            }
            PathCmd::Close { absolute } => {
                out.push(Seg { rel: !absolute, kind: Kind::Close, pts: Vec::new() });
                prev = start;
            }
        }
    }
    out
}

/// inkex `Path.transform`.
pub fn transform(segs: &[Seg], t: &Transform) -> Vec<Seg> {
    let mut out = Vec::with_capacity(segs.len());
    let mut previous = Point::default();
    let mut previous_new = Point::default();
    let mut start_zone = true;
    let mut first = Point::default();
    let mut first_new = Point::default();
    for seg in segs {
        let end_abs = |seg: &Seg, first: Point, prev: Point| -> Point {
            match seg.kind {
                Kind::Close => first,
                _ => {
                    let last = seg.pts.last().copied().unwrap_or_default();
                    if seg.rel {
                        prev + last
                    } else {
                        last
                    }
                }
            }
        };
        if start_zone {
            first = end_abs(seg, first, previous);
        }
        let new_seg = if seg.kind == Kind::Close {
            seg.clone()
        } else if seg.rel {
            Seg { rel: true, kind: seg.kind, pts: seg.pts.iter().map(|&p| t.apply(previous + p) - previous_new).collect() }
        } else {
            Seg { rel: false, kind: seg.kind, pts: seg.pts.iter().map(|&p| t.apply(p)).collect() }
        };
        if start_zone {
            first_new = end_abs(&new_seg, first_new, previous_new);
        }
        previous = end_abs(seg, first, previous);
        previous_new = end_abs(&new_seg, first_new, previous_new);
        start_zone = seg.kind == Kind::Close;
        out.push(new_seg);
    }
    out
}

/// Resolve to absolute commands (what the superpath conversion sees).
pub fn to_commands(segs: &[Seg]) -> Vec<PathCmd> {
    let mut out = Vec::with_capacity(segs.len());
    let mut cur = Point::default();
    let mut start = Point::default();
    for seg in segs {
        let p = |i: usize| -> Point {
            let v = seg.pts.get(i).copied().unwrap_or_default();
            if seg.rel {
                cur + v
            } else {
                v
            }
        };
        match seg.kind {
            Kind::Move => {
                let to = p(0);
                out.push(PathCmd::Move(to));
                cur = to;
                start = to;
            }
            Kind::Line => {
                let to = p(0);
                out.push(PathCmd::Line(to));
                cur = to;
            }
            Kind::Curve => {
                let (c1, c2, to) = (p(0), p(1), p(2));
                out.push(PathCmd::Curve(c1, c2, to));
                cur = to;
            }
            Kind::Quad => {
                let (c, to) = (p(0), p(1));
                out.push(PathCmd::Quad(c, to));
                cur = to;
            }
            Kind::Close => {
                out.push(PathCmd::Close { absolute: !seg.rel });
                cur = start;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters() {
        assert_eq!(segment_letters("m 1,2 3,4 h 5 v 6 6 z M0 0C1 2 3 4 5 6 7 8 9 10 11 12").unwrap(), b"mlhvvzMCC".to_vec());
        assert!(segment_letters("M 1 2 3").is_none());
    }

    #[test]
    fn concatenation_keeps_relative_moves_relative() {
        // observed with Ink/Stitch: the second child's `m` is relative to the
        // end of the first child (its start, after `z`), while its `h`/`v`
        // were made absolute in the child's own frame.
        let mut path = transform(&from_d("M 105,66 L 110,70 z"), &Transform::IDENTITY);
        path.extend(transform(&from_d("m 150,60 h 30 v 80 h -30 z"), &Transform::IDENTITY));
        let cmds = to_commands(&path);
        assert_eq!(cmds[3], PathCmd::Move(Point::new(255.0, 126.0)));
        assert_eq!(cmds[4], PathCmd::Line(Point::new(180.0, 60.0)));
        assert_eq!(cmds[5], PathCmd::Line(Point::new(180.0, 140.0)));
        assert_eq!(cmds[6], PathCmd::Line(Point::new(150.0, 140.0)));
        // a relative line keeps following the actual cursor
        let mut path = transform(&from_d("M 10,10 L 20,10"), &Transform::IDENTITY);
        path.extend(transform(&from_d("m 5,5 l 10,0"), &Transform::translate(100.0, 0.0)));
        let cmds = to_commands(&path);
        // first command absorbs the translation: 20+105, 10+5
        assert_eq!(cmds[2], PathCmd::Move(Point::new(125.0, 15.0)));
        assert_eq!(cmds[3], PathCmd::Line(Point::new(135.0, 15.0)));
    }
}
