//! SVG path data: parsing to absolute commands and conversion to cubic
//! superpaths (the representation the engine consumes).

use crate::geom::{CspNode, Point, SubPath};

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum PathCmd {
    Move(Point),
    Line(Point),
    Curve(Point, Point, Point),
    Quad(Point, Point),
    Arc { rx: f64, ry: f64, x_axis_rotation: f64, large_arc: bool, sweep: bool, to: Point },
    /// `Z` (absolute: true) or `z`. Same geometry; the case matters only for Ink/Stitch's `is_closed_path`.
    Close { absolute: bool },
}

impl PathCmd {
    pub fn end_point(&self) -> Option<Point> {
        match *self {
            PathCmd::Move(p) | PathCmd::Line(p) | PathCmd::Curve(_, _, p) | PathCmd::Quad(_, p) => Some(p),
            PathCmd::Arc { to, .. } => Some(to),
            PathCmd::Close { .. } => None,
        }
    }
}

struct Lexer<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Lexer<'a> {
    fn skip_sep(&mut self) {
        while self.i < self.s.len() && (self.s[self.i].is_ascii_whitespace() || self.s[self.i] == b',') {
            self.i += 1;
        }
    }
    fn peek_cmd(&mut self) -> Option<u8> {
        self.skip_sep();
        let c = *self.s.get(self.i)?;
        if c.is_ascii_alphabetic() && c != b'e' && c != b'E' {
            Some(c)
        } else {
            None
        }
    }
    fn number(&mut self) -> Option<f64> {
        self.skip_sep();
        let start = self.i;
        let s = self.s;
        let mut i = self.i;
        if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
            i += 1;
        }
        let mut seen_digit = false;
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
            seen_digit = true;
        }
        if i < s.len() && s[i] == b'.' {
            i += 1;
            while i < s.len() && s[i].is_ascii_digit() {
                i += 1;
                seen_digit = true;
            }
        }
        if !seen_digit {
            return None;
        }
        if i < s.len() && (s[i] == b'e' || s[i] == b'E') {
            let mut j = i + 1;
            if j < s.len() && (s[j] == b'+' || s[j] == b'-') {
                j += 1;
            }
            if j < s.len() && s[j].is_ascii_digit() {
                while j < s.len() && s[j].is_ascii_digit() {
                    j += 1;
                }
                i = j;
            }
        }
        self.i = i;
        std::str::from_utf8(&s[start..i]).ok()?.parse().ok()
    }
    /// Arc flags may be written without separators ("a1 1 0 01 2 2").
    fn flag(&mut self) -> Option<bool> {
        self.skip_sep();
        match self.s.get(self.i)? {
            b'0' => {
                self.i += 1;
                Some(false)
            }
            b'1' => {
                self.i += 1;
                Some(true)
            }
            _ => None,
        }
    }
}

/// The second handle of a quadratic's cubic form.
fn quad_c2(c: Point, p: Point) -> Point {
    c * (2.0 / 3.0) + p * (1.0 / 3.0)
}

/// Parse SVG path data into absolute commands. Shorthand (`H V S T`) and
/// relative forms are resolved. Parsing stops silently at the first error,
/// keeping what was read so far (as SVG renderers do).
pub fn parse_path(d: &str) -> Vec<PathCmd> {
    let mut lx = Lexer { s: d.as_bytes(), i: 0 };
    let mut out = Vec::new();
    let mut cur = Point::default();
    let mut start = Point::default();
    // inkex's `prev_prev`: the control point a following shorthand command
    // (`S`/`T`) reflects. Unlike the SVG spec, inkex reflects whatever the
    // previous command left there (a line leaves its end point, a quadratic
    // its control point, an arc the last handle of its cubic approximation)
    // regardless of the previous command's type; Ink/Stitch inherits that.
    let mut last_ctrl = Point::default();
    let mut cmd: u8 = 0;

    loop {
        if let Some(c) = lx.peek_cmd() {
            lx.i += 1;
            cmd = c;
            if c == b'Z' || c == b'z' {
                out.push(PathCmd::Close { absolute: c == b'Z' });
                cur = start;
                continue;
            }
        } else {
            lx.skip_sep();
            if lx.i >= lx.s.len() || cmd == 0 || cmd == b'Z' || cmd == b'z' {
                break;
            }
        }
        let rel = cmd.is_ascii_lowercase();
        let base = if rel { cur } else { Point::default() };
        macro_rules! num {
            () => {
                match lx.number() {
                    Some(v) => v,
                    None => break,
                }
            };
        }
        match cmd.to_ascii_uppercase() {
            b'M' => {
                let p = Point::new(num!() + base.x, num!() + base.y);
                out.push(PathCmd::Move(p));
                cur = p;
                start = p;
                last_ctrl = p;
                // subsequent pairs are implicit line-tos
                cmd = if rel { b'l' } else { b'L' };
            }
            b'L' => {
                let p = Point::new(num!() + base.x, num!() + base.y);
                out.push(PathCmd::Line(p));
                cur = p;
                last_ctrl = p;
            }
            b'H' => {
                let p = Point::new(num!() + base.x, cur.y);
                out.push(PathCmd::Line(p));
                cur = p;
                last_ctrl = p;
            }
            b'V' => {
                let p = Point::new(cur.x, num!() + base.y);
                out.push(PathCmd::Line(p));
                cur = p;
                last_ctrl = p;
            }
            b'C' => {
                let c1 = Point::new(num!() + base.x, num!() + base.y);
                let c2 = Point::new(num!() + base.x, num!() + base.y);
                let p = Point::new(num!() + base.x, num!() + base.y);
                out.push(PathCmd::Curve(c1, c2, p));
                cur = p;
                last_ctrl = c2;
            }
            b'S' => {
                let c1 = cur * 2.0 - last_ctrl;
                let c2 = Point::new(num!() + base.x, num!() + base.y);
                let p = Point::new(num!() + base.x, num!() + base.y);
                out.push(PathCmd::Curve(c1, c2, p));
                cur = p;
                last_ctrl = c2;
            }
            b'Q' => {
                let c = Point::new(num!() + base.x, num!() + base.y);
                let p = Point::new(num!() + base.x, num!() + base.y);
                out.push(PathCmd::Quad(c, p));
                cur = p;
                // `Q` leaves its control point; `q` the second handle of its cubic form (inkex)
                last_ctrl = if rel { quad_c2(c, p) } else { c };
            }
            b'T' => {
                let c = cur * 2.0 - last_ctrl;
                let p = Point::new(num!() + base.x, num!() + base.y);
                out.push(PathCmd::Quad(c, p));
                // `T` leaves the old reflected point mirrored about the new end
                // point (inkex updates its previous point first); `t` the second
                // handle of its cubic form
                last_ctrl = if rel { quad_c2(c, p) } else { p * 2.0 - last_ctrl };
                cur = p;
            }
            b'A' => {
                let rx = num!();
                let ry = num!();
                let rot = num!();
                let (Some(large_arc), Some(sweep)) = (lx.flag(), lx.flag()) else {
                    break;
                };
                let p = Point::new(num!() + base.x, num!() + base.y);
                out.push(PathCmd::Arc { rx, ry, x_axis_rotation: rot, large_arc, sweep, to: p });
                // inkex continues from the *computed* end of the arc's cubic
                // approximation (equal to `p` up to rounding), which is what
                // following relative commands are relative to.
                let last = arc_to_cubics(cur, rx, ry, rot, large_arc, sweep, p).last().copied();
                last_ctrl = last.map(|c| c.1).unwrap_or(p);
                cur = last.map(|c| c.2).unwrap_or(p);
            }
            _ => break,
        }
    }
    out
}

/// End point of every non-close command, like inkex `Path.end_points`.
pub fn end_points(cmds: &[PathCmd]) -> Vec<Point> {
    let mut out = Vec::with_capacity(cmds.len());
    let mut start = Point::default();
    for c in cmds {
        match c {
            PathCmd::Move(p) => {
                start = *p;
                out.push(*p);
            }
            // inkex yields the subpath start for ZoneClose
            PathCmd::Close { .. } => out.push(start),
            other => out.push(other.end_point().unwrap()),
        }
    }
    out
}

/// Convert an elliptical arc to cubic segments `(c1, c2, end)`.
///
/// Exact port of `inkex.paths.arc.arc_to_path` (the old `cubicsuperpath`
/// `ArcToPath`), so that circles, ellipses and rounded rectangles get the
/// same nodes as in Ink/Stitch: the ellipse is mapped to a unit circle, the
/// sweep is cut into `int(|sweep| * 2 / pi) + 1` sectors, and the nodes are
/// mapped back. Note that, as in inkex, radii that are too small are *not*
/// scaled up and the end point is the computed one (equal to `to` up to
/// rounding).
pub fn arc_to_cubics(from: Point, rx: f64, ry: f64, x_axis_rotation_deg: f64, large_arc: bool, sweep: bool, to: Point) -> Vec<(Point, Point, Point)> {
    let nodes = arc_to_csp(from, rx, ry, x_axis_rotation_deg, large_arc, sweep, to);
    nodes.windows(2).map(|w| (w[0][2], w[1][0], w[1][1])).collect()
}

fn arc_to_csp(from: Point, rx: f64, ry: f64, x_axis_rotation_deg: f64, large_arc: bool, sweep: bool, to: Point) -> Vec<CspNode> {
    use std::f64::consts::PI;
    let line = || vec![[from, from, from], [to, to, to]];
    // Degenerate ellipse
    if rx == 0.0 || ry == 0.0 || from == to {
        return line();
    }
    let teta = x_axis_rotation_deg * PI / 180.0;
    type Mat = [[f64; 2]; 2];
    fn rotmat(t: f64) -> Mat {
        [[t.cos(), -t.sin()], [t.sin(), t.cos()]]
    }
    fn matprod(ms: [Mat; 3]) -> Mat {
        let mut prod = ms[0];
        for mat in &ms[1..] {
            let a00 = prod[0][0] * mat[0][0] + prod[0][1] * mat[1][0];
            let a01 = prod[0][0] * mat[0][1] + prod[0][1] * mat[1][1];
            let a10 = prod[1][0] * mat[0][0] + prod[1][1] * mat[1][0];
            let a11 = prod[1][0] * mat[0][1] + prod[1][1] * mat[1][1];
            prod = [[a00, a01], [a10, a11]];
        }
        prod
    }
    fn applymat(m: &Mat, p: Point) -> Point {
        Point::new(m[0][0] * p.x + m[0][1] * p.y, m[1][0] * p.x + m[1][1] * p.y)
    }
    // turn coordinates so that the ellipse morphs into a unit circle (not 0-centred)
    let mat = matprod([rotmat(teta), [[1.0 / rx, 0.0], [0.0, 1.0 / ry]], rotmat(-teta)]);
    let a = applymat(&mat, from);
    let b = applymat(&mat, to);

    let mut k = [-(b.y - a.y), b.x - a.x];
    let mut d = k[0] * k[0] + k[1] * k[1];
    k[0] /= d.sqrt();
    k[1] /= d.sqrt();
    d = (1.0 - d / 4.0).max(0.0).sqrt();
    if large_arc == sweep {
        d *= -1.0;
    }
    let o = [(b.x + a.x) / 2.0 + d * k[0], (b.y + a.y) / 2.0 + d * k[1]];
    let oa = [a.x - o[0], a.y - o[1]];
    let ob = [b.x - o[0], b.y - o[1]];
    let norm = |p: [f64; 2]| (p[0] * p[0] + p[1] * p[1]).sqrt();
    let mut start = (oa[0] / norm(oa)).acos();
    if oa[1] < 0.0 {
        start *= -1.0;
    }
    let mut end = (ob[0] / norm(ob)).acos();
    if ob[1] < 0.0 {
        end *= -1.0;
    }
    if sweep && start > end {
        end += 2.0 * PI;
    }
    if !sweep && start < end {
        end -= 2.0 * PI;
    }
    if !(start.is_finite() && end.is_finite()) {
        // Python raises here (ZeroDivisionError / math domain error) for
        // absurd radii; Ink/Stitch then replaces the arc with a line.
        return line();
    }
    let nb_sectors = ((start - end).abs() * 2.0 / PI) as usize + 1;
    let d_teta = (end - start) / nb_sectors as f64;
    let v = 4.0 * (d_teta / 4.0).tan() / 3.0;
    let mut p: Vec<CspNode> = Vec::with_capacity(nb_sectors + 1);
    for i in 0..=nb_sectors {
        let angle = start + i as f64 * d_teta;
        let (sin, cos) = (angle.sin(), angle.cos());
        let v1 = Point::new(o[0] + cos - (-v) * sin, o[1] + sin + (-v) * cos);
        let pt = Point::new(o[0] + cos, o[1] + sin);
        let v2 = Point::new(o[0] + cos - v * sin, o[1] + sin + v * cos);
        p.push([v1, pt, v2]);
    }
    p[0][0] = p[0][1];
    let last = p.len() - 1;
    p[last][2] = p[last][1];
    // go back to the original coordinate system
    let mat = matprod([rotmat(teta), [[rx, 0.0], [0.0, ry]], rotmat(-teta)]);
    for n in &mut p {
        *n = [applymat(&mat, n[0]), applymat(&mat, n[1]), applymat(&mat, n[2])];
    }
    if p.iter().any(|n| !(n[0].is_finite() && n[1].is_finite() && n[2].is_finite())) {
        return line();
    }
    p
}

/// Convert absolute commands to cubic superpaths, like inkex
/// `Path.to_superpath()` (`CubicSuperPath.append_path_command`), including
/// its quirks:
///
/// * `Z` appends a copy of the subpath's first node and the subpath stays
///   open for further segments (drawing after `Z` without a new `M`
///   continues the *same* subpath);
/// * a path that starts drawing without an initial `M` loses the start point
///   of its first segment.
///
/// `SubPath::closed` is set when the subpath's last command is `Z` or `z`, `SubPath::closed_absolute` when it is `Z`.
pub fn to_superpath(cmds: &[PathCmd]) -> Vec<SubPath> {
    let mut out: Vec<SubPath> = Vec::new();
    let mut cur = Point::default();

    fn push_seg(out: &mut Vec<SubPath>, c1: Point, c2: Point, p: Point) {
        if out.is_empty() {
            out.push(SubPath::default());
        }
        let Some(sp) = out.last_mut() else { return };
        if let Some(last) = sp.nodes.last_mut() {
            last[2] = c1;
        }
        let node: CspNode = [c2, p, p];
        sp.nodes.push(node);
        sp.closed = false;
        sp.closed_absolute = false;
    }

    for c in cmds {
        match *c {
            PathCmd::Move(p) => {
                out.push(SubPath { nodes: vec![[p, p, p]], closed: false, closed_absolute: false });
                cur = p;
            }
            PathCmd::Line(p) => {
                push_seg(&mut out, cur, p, p);
                cur = p;
            }
            PathCmd::Curve(c1, c2, p) => {
                push_seg(&mut out, c1, c2, p);
                cur = p;
            }
            PathCmd::Quad(q, p) => {
                // same arithmetic as inkex Quadratic.ccurve_points
                let c1 = cur * (1.0 / 3.0) + q * (2.0 / 3.0);
                let c2 = q * (2.0 / 3.0) + p * (1.0 / 3.0);
                push_seg(&mut out, c1, c2, p);
                cur = p;
            }
            PathCmd::Arc { rx, ry, x_axis_rotation, large_arc, sweep, to } => {
                let mut end = to;
                for (c1, c2, p) in arc_to_cubics(cur, rx, ry, x_axis_rotation, large_arc, sweep, to) {
                    push_seg(&mut out, c1, c2, p);
                    end = p;
                }
                // the computed end point, as in inkex
                cur = end;
            }
            PathCmd::Close { absolute } => {
                // inkex duplicates the first node (handles included) and
                // leaves the previous node's outgoing handle retracted.
                if let Some(sp) = out.last_mut() {
                    if let Some(&first) = sp.nodes.first() {
                        sp.nodes.push(first);
                        sp.closed = true;
                        sp.closed_absolute = absolute;
                        cur = first[0];
                    }
                }
            }
        }
    }
    out
}

pub fn parse_to_superpath(d: &str) -> Vec<SubPath> {
    to_superpath(&parse_path(d))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shorthand_and_relative() {
        let c = parse_path("M 0.5,0.3 0.3,1.31 -0.11,0.68 H 0.9 L 0.5,1.31 0.4,0.31 V 0.31 1.3");
        let e = end_points(&c);
        assert_eq!(e.len(), 8);
        assert_eq!(e[3], Point::new(0.9, 0.68));
        assert_eq!(e[7], Point::new(0.4, 1.3));
        let c = parse_path("m 10,10 h 5 v 5 l -5,0 z");
        assert_eq!(c.len(), 5);
        assert_eq!(c[3], PathCmd::Line(Point::new(10.0, 15.0)));
    }

    #[test]
    fn superpath_close() {
        let sp = parse_to_superpath("M0,0 L10,0 L10,10 Z");
        assert_eq!(sp.len(), 1);
        assert!(sp[0].closed);
        assert_eq!(sp[0].nodes.len(), 4);
        assert_eq!(sp[0].nodes[3][1], Point::new(0.0, 0.0));
    }

    /// Ink/Stitch's `is_closed_path` only recognises the absolute `Z` (inkex `ZoneClose`, not `zoneClose`).
    #[test]
    fn superpath_close_case() {
        let upper = parse_to_superpath("M0,0 L10,0 L10,10 Z");
        let lower = parse_to_superpath("m0,0 l10,0 0,10 z");
        assert!(upper[0].closed && upper[0].closed_absolute);
        assert!(lower[0].closed && !lower[0].closed_absolute);
        assert_eq!(upper[0].nodes, lower[0].nodes);
        // a later open subpath means the path does not end in a close
        let tail = parse_to_superpath("M0,0 L10,0 L10,10 Z M20,20 L30,30");
        assert!(!tail[1].closed_absolute);
    }
}
