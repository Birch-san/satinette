//! inkex `Transform` (inkex 1.4, as bundled with Ink/Stitch v3.3.0), bit for bit.
//!
//! inkex 1.4 does not store the SVG matrix `a b c d e f`. It keeps three complex
//! numbers, `arg1 = ((a+d) + i(b-c))/2`, `arg2 = ((a-d) + i(b+c))/2` and
//! `arg3 = e + if`, and composes and applies transforms with complex
//! arithmetic (`T(z) = arg1·z + arg2·z̄ + arg3`). The results differ from the
//! textbook `a·x + c·y + e` in the last bits (for `scale(2.77906, 2.86638)`,
//! `x' = 2.82272·x + (-0.04366)·x` rather than `2.77906·x`), and Ink/Stitch
//! rounds fill geometry to 1e-10 with `set_precision`, so those ulps can change
//! a stitch plan. Every transform the importer composes or applies therefore
//! goes through this type, with Python's evaluation order and CPython's
//! complex product and quotient (the Python in the Ink/Stitch bundle computes
//! them without fused multiply-adds, which is what plain Rust arithmetic does).
//!
//! Licensed GPL-2.0-or-later like inkex (compatible with this crate's
//! GPL-3.0-or-later).

use inkstitch_core::geom::{Affine, Point};

/// A Python `complex`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct C {
    pub re: f64,
    pub im: f64,
}

impl C {
    pub const fn new(re: f64, im: f64) -> C {
        C { re, im }
    }
    /// A Python float or int promoted to complex.
    pub const fn real(re: f64) -> C {
        C { re, im: 0.0 }
    }
    pub const J: C = C::new(0.0, 1.0);
    pub fn conj(self) -> C {
        C::new(self.re, -self.im)
    }
    /// CPython `_Py_c_prod`.
    pub fn mul(self, b: C) -> C {
        C::new(self.re * b.re - self.im * b.im, self.re * b.im + self.im * b.re)
    }
    /// CPython `_Py_c_quot` (Smith's algorithm; finite values only matter here).
    pub fn div(self, b: C) -> C {
        let abs_breal = b.re.abs();
        let abs_bimag = b.im.abs();
        if abs_breal >= abs_bimag {
            if abs_breal == 0.0 {
                // Python raises ZeroDivisionError
                return C::new(f64::NAN, f64::NAN);
            }
            let ratio = b.im / b.re;
            let denom = b.re + b.im * ratio;
            C::new((self.re + self.im * ratio) / denom, (self.im - self.re * ratio) / denom)
        } else if abs_bimag >= abs_breal {
            let ratio = b.re / b.im;
            let denom = b.re * ratio + b.im;
            C::new((self.re * ratio + self.im) / denom, (self.im * ratio - self.re) / denom)
        } else {
            C::new(f64::NAN, f64::NAN)
        }
    }
}

impl std::ops::Add for C {
    type Output = C;
    fn add(self, b: C) -> C {
        C::new(self.re + b.re, self.im + b.im)
    }
}

impl std::ops::Sub for C {
    type Output = C;
    fn sub(self, b: C) -> C {
        C::new(self.re - b.re, self.im - b.im)
    }
}

impl std::ops::Neg for C {
    type Output = C;
    fn neg(self) -> C {
        C::new(-self.re, -self.im)
    }
}

/// inkex `Transform.absolute_tolerance`.
const TOL: f64 = 1e-5;

/// inkex `Transform`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub arg1: C,
    pub arg2: C,
    pub arg3: C,
}

impl Default for Transform {
    fn default() -> Self {
        Transform::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Transform = Transform { arg1: C::real(1.0), arg2: C::real(0.0), arg3: C::real(0.0) };

    /// `Transform((a, b, c, d, e, f))`.
    pub fn new(a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) -> Transform {
        let two = C::real(2.0);
        Transform {
            // (a + d) / 2 + 1j * (b - c) / 2
            arg1: C::real((a + d) / 2.0) + C::J.mul(C::real(b - c)).div(two),
            // (a - d) / 2 + 1j * (b + c) / 2
            arg2: C::real((a - d) / 2.0) + C::J.mul(C::real(b + c)).div(two),
            // e + f * 1j
            arg3: C::real(e) + C::real(f).mul(C::J),
        }
    }

    /// `Transform(str)`: every `name(args)` is applied in order. inkex raises
    /// on a wrong argument count; such items are skipped.
    pub fn parse(s: &str) -> Transform {
        let mut t = Transform::IDENTITY;
        for (name, args) in crate::units::transform_items(s) {
            let a = |i: usize| args.get(i).copied();
            match (name, args.len()) {
                ("translate", 1 | 2) => t.add_translate(args[0], a(1).unwrap_or(0.0)),
                ("scale", 1 | 2) => t.add_scale(args[0], a(1).unwrap_or(args[0])),
                ("rotate", 1) => t.add_rotate(args[0], 0.0, 0.0),
                ("rotate", 2) => t.add_rotate(args[0], args[1], 0.0),
                ("rotate", 3) => t.add_rotate(args[0], args[1], args[2]),
                ("skewx", 1) => t.add_skewx(args[0]),
                ("skewy", 1) => t.add_skewy(args[0]),
                ("matrix", 6) => t.add_matrix(&Transform::new(args[0], args[1], args[2], args[3], args[4], args[5])),
                _ => {}
            }
        }
        t
    }

    pub fn translate(x: f64, y: f64) -> Transform {
        let mut t = Transform::IDENTITY;
        t.add_translate(x, y);
        t
    }

    pub fn scale(sx: f64, sy: f64) -> Transform {
        let mut t = Transform::IDENTITY;
        t.add_scale(sx, sy);
        t
    }

    pub fn a(&self) -> f64 {
        (self.arg1 + self.arg2).re
    }
    pub fn b(&self) -> f64 {
        (self.arg1 + self.arg2).im
    }
    pub fn c(&self) -> f64 {
        (self.arg2 - self.arg1).im
    }
    pub fn d(&self) -> f64 {
        (self.arg1 - self.arg2).re
    }
    pub fn e(&self) -> f64 {
        self.arg3.re
    }
    pub fn f(&self) -> f64 {
        self.arg3.im
    }

    /// The SVG matrix (`to_hexad`) as an `Affine` (for the design model; the
    /// importer itself never applies an `Affine`).
    pub fn to_affine(&self) -> Affine {
        Affine::new(self.a(), self.b(), self.c(), self.d(), self.e(), self.f())
    }

    /// `Transform.__fastmatmul`.
    fn fastmatmul(&self, oa1: C, oa2: C, oa3: C) -> Transform {
        Transform {
            arg1: self.arg1.mul(oa1) + self.arg2.mul(oa2.conj()),
            arg2: self.arg1.mul(oa2) + self.arg2.mul(oa1.conj()),
            arg3: self.arg1.mul(oa3) + self.arg2.mul(oa3.conj()) + self.arg3,
        }
    }

    /// `self @ other`: apply `other` first, then `self`.
    pub fn then_inner(&self, other: &Transform) -> Transform {
        self.fastmatmul(other.arg1, other.arg2, other.arg3)
    }

    pub fn add_matrix(&mut self, t: &Transform) {
        *self = self.then_inner(t);
    }

    pub fn add_translate(&mut self, x: f64, y: f64) {
        *self = self.fastmatmul(C::real(1.0), C::real(0.0), C::new(x, y));
    }

    pub fn add_scale(&mut self, sx: f64, sy: f64) {
        *self = self.fastmatmul(C::real((sx + sy) / 2.0), C::real((sx - sy) / 2.0), C::real(0.0));
    }

    pub fn add_rotate(&mut self, deg: f64, cx: f64, cy: f64) {
        let c = C::new(cx, cy);
        let rad = deg.to_radians();
        let (cos, sin) = (rad.cos(), rad.sin());
        // _cos + 1j * _sin
        let rot = C::real(cos) + C::J.mul(C::real(sin));
        *self = self.fastmatmul(rot, C::real(0.0), c);
        *self = self.fastmatmul(C::real(1.0), C::real(0.0), -c);
    }

    pub fn add_skewx(&mut self, deg: f64) {
        let ttan = deg.to_radians().tan() / 2.0;
        let tj = C::real(ttan).mul(C::J);
        *self = self.fastmatmul(C::real(1.0) - tj, C::real(0.0) + tj, C::real(0.0));
    }

    pub fn add_skewy(&mut self, deg: f64) {
        let ttan = deg.to_radians().tan() / 2.0;
        let tj = C::real(ttan).mul(C::J);
        *self = self.fastmatmul(C::real(1.0) + tj, C::real(0.0) + tj, C::real(0.0));
    }

    /// `capply_to_point`.
    pub fn capply(&self, p: C) -> C {
        self.arg1.mul(p) + self.arg2.mul(p.conj()) + self.arg3
    }

    /// `apply_to_point`.
    pub fn apply(&self, p: Point) -> Point {
        let r = self.capply(C::new(p.x, p.y));
        Point::new(r.re, r.im)
    }

    /// `-self` (the inverse). `None` where Python raises ZeroDivisionError.
    pub fn inverse(&self) -> Option<Transform> {
        let det = self.arg1.mul(self.arg1.conj()) - self.arg2.mul(self.arg2.conj());
        if det.re == 0.0 && det.im == 0.0 {
            return None;
        }
        let na1 = self.arg1.conj().div(det);
        let na2 = -(self.arg2.div(det));
        let na3 = (-na1).mul(self.arg3) - na2.mul(self.arg3.conj());
        let t = Transform { arg1: na1, arg2: na2, arg3: na3 };
        [na1, na2, na3].iter().all(|z| z.re.is_finite() && z.im.is_finite()).then_some(t)
    }

    /// `bool(self)`: false for (almost) the identity.
    pub fn is_nonidentity(&self) -> bool {
        // cmath.isclose(other, self, abs_tol=1e-5) on every argument
        let isclose = |a: C, b: C| {
            let diff = (a.re - b.re).hypot(a.im - b.im);
            diff <= (1e-9 * a.re.hypot(a.im).max(b.re.hypot(b.im))).max(TOL)
        };
        let id = Transform::IDENTITY;
        !(isclose(id.arg1, self.arg1) && isclose(id.arg2, self.arg2) && isclose(id.arg3, self.arg3))
    }

    pub fn is_translate(&self) -> bool {
        (self.a() - 1.0).abs() <= TOL && (self.d() - 1.0).abs() <= TOL && self.b().abs() <= TOL && self.c().abs() <= TOL
    }

    pub fn is_scale(&self) -> bool {
        self.e().abs() <= TOL && self.f().abs() <= TOL && self.b().abs() <= TOL && self.c().abs() <= TOL
    }

    fn is_urt(&self) -> bool {
        (self.a() - self.d()).abs() <= TOL && (self.b() + self.c()).abs() <= TOL
    }

    pub fn is_rotate(&self) -> bool {
        let (a, b) = (self.a(), self.b());
        self.is_urt() && self.e().abs() <= TOL && self.f().abs() <= TOL && (a * a + b * b - 1.0).abs() <= TOL
    }

    /// `str(self)`, i.e. the attribute value inkex writes. Empty for the identity.
    pub fn to_svg_string(&self) -> String {
        if self.is_translate() {
            if !self.is_nonidentity() {
                return String::new();
            }
            return format!("translate({}, {})", g6(self.e()), g6(self.f()));
        }
        if self.is_scale() {
            return format!("scale({}, {})", g6(self.a()), g6(self.d()));
        }
        if self.is_rotate() {
            let deg = self.b().atan2(self.a()) * 180.0 / std::f64::consts::PI;
            return format!("rotate({})", g6(deg));
        }
        let h = [self.a(), self.b(), self.c(), self.d(), self.e(), self.f()];
        format!("matrix({})", h.iter().map(|&v| g6(v)).collect::<Vec<_>>().join(" "))
    }

    /// `Transform(str(self))`: the lossy round trip every `transform`
    /// attribute goes through when inkex reads or writes it. `None` stands
    /// for the empty string (identity).
    pub fn str_roundtrip(&self) -> Option<Transform> {
        let s = self.to_svg_string();
        (!s.is_empty()).then(|| Transform::parse(&s))
    }
}

/// A number with six significant digits, parsing to the same value as
/// Python's `f"{x:.6g}"`.
fn g6(x: f64) -> String {
    if !x.is_finite() {
        return format!("{x}");
    }
    format!("{:.5e}", x)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected values: repr() of inkex 1.4 results from Ink/Stitch's bundled
    // inkex (these involve no complex products with two non-real factors, so
    // a Python with fused complex products gives the same).
    #[test]
    fn scale_matrix_is_applied_through_arg1_and_arg2() {
        let t = Transform::parse("matrix(2.77906 0 0 2.86638 -68.34 -107.66)");
        let p = t.apply(Point::new(272.535, 161.0));
        let a1 = (2.77906 + 2.86638) / 2.0;
        let a2 = (2.77906 - 2.86638) / 2.0;
        assert_eq!(p.x, (a1 * 272.535 + a2 * 272.535) + -68.34);
        assert_eq!(t.a(), a1 + a2);
    }

    #[test]
    fn parse_forms() {
        let t = Transform::parse("rotate(30 5 6)");
        assert_eq!(t.e(), 3.669872981077806);
        assert_eq!(t.f(), -1.696152422706632);
        assert_eq!(Transform::parse("skewX(10)").c(), 0.17632698070846498);
        assert_eq!(Transform::parse("translate(1,2) scale(3)").to_affine(), Affine::new(3.0, 0.0, 0.0, 3.0, 1.0, 2.0));
    }

    #[test]
    fn string_roundtrip() {
        let t = Transform::new(1.000001, 0.0, 0.0, 1.0, 123.456789, -0.5);
        assert_eq!(t.to_svg_string(), Transform::new(1.0, 0.0, 0.0, 1.0, 123.457, -0.5).to_svg_string());
        assert_eq!(Transform::new(1.0, 0.0, 0.0, 1.0, 0.000001, 0.0).str_roundtrip(), None);
        let r = Transform::parse("rotate(30.0000004)").str_roundtrip().unwrap();
        assert_eq!(r, Transform::parse("rotate(30)"));
    }

    #[test]
    fn inverse() {
        let t = Transform::parse("translate(3, 4) scale(2)");
        let p = t.inverse().unwrap().apply(t.apply(Point::new(1.5, -2.0)));
        assert_eq!(p, Point::new(1.5, -2.0));
    }
}
