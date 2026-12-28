//! SVG path data → absolute commands, the way inkex 1.4's
//! `CubicSuperPath(Path(d))` reads it (a copy of
//! `inkstitch_core::svgpath::parse_path` with inkex's handling of the control
//! point that a following `S`/`T` reflects; see [`parse_path`]).
//!
//! The commands feed `inkstitch_core::svgpath::to_superpath`, whose quadratic
//! → cubic conversion uses inkex's arithmetic.

use inkstitch_core::geom::Point;
use inkstitch_core::svgpath::{arc_to_cubics, PathCmd};

/// The second handle of the cubic form of a quadratic (inkex
/// `Quadratic.ccurve_points`).
fn quad_c2(c: Point, p: Point) -> Point {
    c * (2.0 / 3.0) + p * (1.0 / 3.0)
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

/// Parse SVG path data into absolute commands. Shorthand (`H V S T`) and
/// relative forms are resolved. Parsing stops silently at the first error,
/// keeping what was read so far (as SVG renderers do).
///
/// The point a following `S`/`T` reflects is inkex's `_prev_prev`: the
/// second handle of the previous segment's cubic form, except after `Q` (its
/// control point) and `T` (see below); a line leaves its end point, an arc
/// the last handle of its cubic approximation, `Z` leaves it unchanged.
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
                // `Q` leaves its control point; `q` (not in "QT") the second
                // handle of its cubic form
                last_ctrl = if rel { quad_c2(c, p) } else { c };
                cur = p;
            }
            b'T' => {
                let c = cur * 2.0 - last_ctrl;
                let p = Point::new(num!() + base.x, num!() + base.y);
                out.push(PathCmd::Quad(c, p));
                // `T` leaves `ccontrol_points(prev=p, prev_prev)[0]`, i.e. the
                // old prev_prev reflected about the *new* end point (inkex
                // updates `_prev` first); `t` the second handle of its cubic form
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

