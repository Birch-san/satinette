//! Lengths, the viewBox transform and `transform` attribute parsing, with the
//! semantics of inkex (`inkex/units.py`, `inkex/transforms.py`) and
//! Ink/Stitch (`lib/svg/units.py`).

use crate::transform::Transform;

/// inkex `CONVERSIONS`: user units (px) per unit.
fn conversion(unit: &str) -> Option<f64> {
    Some(match unit {
        "in" => 96.0,
        "pt" => 1.3333333333333333,
        "px" => 1.0,
        "mm" => 3.779527559055118,
        "cm" => 37.79527559055118,
        "m" => 3779.527559055118,
        "km" => 3779527.559055118,
        "Q" => 0.94488188976378,
        "pc" => 16.0,
        "yd" => 3456.0,
        "ft" => 1152.0,
        "" => 1.0,
        _ => return None,
    })
}

const UNITS: &[&str] = &[
    "in", "pt", "px", "mm", "cm", "m", "km", "Q", "pc", "yd", "ft", "", "%", "em", "ex", "ch", "rem", "vw", "vh", "vmin", "vmax", "deg", "grad", "rad",
    "turn", "s", "ms", "Hz", "kHz", "dpi", "dpcm", "dppx",
];

/// Length of the number at the start of `s` following inkex's `NUMBER_MATCH`:
/// `[-+]?[0-9]+(\.[0-9]*)?|[-+]?\.[0-9]+` with an optional exponent.
fn number_prefix_len(s: &str) -> usize {
    let b = s.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let int_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i > int_start {
        if i < b.len() && b[i] == b'.' {
            i += 1;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
        }
    } else if i < b.len() && b[i] == b'.' {
        let frac_start = i + 1;
        let mut j = frac_start;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j == frac_start {
            return 0;
        }
        i = j;
    } else {
        return 0;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let exp_start = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp_start {
            i = j;
        }
    }
    i
}

/// inkex `parse_unit`: `"55.32px"` → `(55.32, "px")`; a missing unit is
/// reported as `px`. `None` when the string is not `<number><unit>`.
pub fn parse_unit(value: &str) -> Option<(f64, &str)> {
    let s = value.trim_matches(|c: char| c.is_ascii_whitespace());
    let n = number_prefix_len(s);
    if n == 0 {
        return None;
    }
    let number: f64 = s[..n].parse().ok()?;
    let unit = s[n..].trim_start_matches(|c: char| c.is_ascii_whitespace());
    if !UNITS.contains(&unit) {
        return None;
    }
    Some((number, if unit.is_empty() { "px" } else { unit }))
}

/// inkex `convert_unit(value, "px")`: unparsable values and units that are
/// not absolute lengths (`%`, `em`, ...) give 0.
pub fn to_px(value: &str) -> f64 {
    match parse_unit(value) {
        Some((v, unit)) => conversion(unit).map(|k| v * k).unwrap_or(0.0),
        None => 0.0,
    }
}

/// `to_px` for an optional attribute (inkex `to_dimensionless(self.get(..))`).
pub fn opt_to_px(value: Option<&str>) -> f64 {
    value.map(to_px).unwrap_or(0.0)
}

/// Ink/Stitch `convert_length`. `None` where Python would raise (the value
/// does not parse at all).
pub fn convert_length(value: &str) -> Option<f64> {
    let (v, unit) = parse_unit(value)?;
    Some(conversion(unit).map(|k| v * k).unwrap_or(0.0))
}

/// Python's `"%f" % x` followed by `float()`.
fn percent_f(x: f64) -> f64 {
    format!("{:.6}", x).parse().unwrap_or(x)
}

/// Ink/Stitch `get_viewbox_transform`: the transform from user units to
/// pixels implied by the root element's `width`/`height`/`viewBox`.
///
/// Quirks kept on purpose: the scale and translation are rounded to six
/// decimals (they go through `"%f"`), and the translation is applied *after*
/// the scale without being scaled itself.
pub fn viewbox_transform(width: Option<&str>, height: Option<&str>, viewbox: Option<&str>, preserve_aspect_ratio: Option<&str>) -> Transform {
    let vb_string = viewbox.unwrap_or("0 0 0 0").trim().replace(',', " ");
    let vb: Vec<&str> = vb_string.split_whitespace().collect();
    if vb.len() < 4 {
        return Transform::IDENTITY;
    }
    let (mut width, mut height) = (width, height);
    if width == Some("100%") && height == Some("100%") {
        width = None;
        height = None;
    }
    let (width, height) = match (width, height) {
        (Some(w), Some(h)) => (w, h),
        _ => (vb[2], vb[3]),
    };
    let (Some(doc_width), Some(doc_height)) = (convert_length(width), convert_length(height)) else {
        return Transform::IDENTITY;
    };
    let f = |s: &str| python_float(s);
    let (Some(x0), Some(y0), Some(vw), Some(vh)) = (f(vb[0]), f(vb[1]), f(vb[2]), f(vb[3])) else {
        return Transform::IDENTITY;
    };
    let dx = percent_f(-x0);
    let dy = percent_f(-y0);
    if vw == 0.0 || vh == 0.0 {
        // ZeroDivisionError: only the translation is kept
        return Transform::translate(dx, dy);
    }
    let mut sx = doc_width / vw;
    let mut sy = doc_height / vh;
    let aspect = preserve_aspect_ratio.unwrap_or("xMidYMid meet");
    if aspect != "none" {
        let s = if aspect.contains("slice") { sx.max(sy) } else { sx.min(sy) };
        sx = s;
        sy = s;
    }
    // translate @ scale
    Transform::translate(dx, dy).then_inner(&Transform::scale(percent_f(sx), percent_f(sy)))
}

/// Python `float(str)` for the inputs that matter (no `inf`/`nan` words,
/// underscores, ...).
pub fn python_float(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() || t.bytes().any(|b| b.is_ascii_alphabetic() && b != b'e' && b != b'E') {
        return None;
    }
    t.parse().ok()
}

/// All numbers in a string, like inkex `strargs` (`NUMBER_REX.findall`).
pub fn numbers(s: &str) -> Vec<f64> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let mut j = i;
        if b[j] == b'+' || b[j] == b'-' {
            j += 1;
        }
        let int_start = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        let int_digits = j - int_start;
        let mut frac_digits = 0;
        if j < b.len() && b[j] == b'.' {
            let mut k = j + 1;
            while k < b.len() && b[k].is_ascii_digit() {
                k += 1;
            }
            frac_digits = k - (j + 1);
            if int_digits > 0 || frac_digits > 0 {
                j = k;
            }
        }
        if int_digits == 0 && frac_digits == 0 {
            i = start + 1;
            continue;
        }
        if j < b.len() && (b[j] == b'e' || b[j] == b'E') {
            let mut k = j + 1;
            if k < b.len() && (b[k] == b'+' || b[k] == b'-') {
                k += 1;
            }
            let exp_start = k;
            while k < b.len() && b[k].is_ascii_digit() {
                k += 1;
            }
            if k > exp_start {
                j = k;
            }
        }
        if let Ok(v) = s[start..j].parse::<f64>() {
            out.push(v);
        }
        i = j;
    }
    out
}

/// The `name(args)` items of an SVG `transform` attribute, in order, like
/// inkex's `Transform.TRM.findall` followed by `strargs` (names lower-cased).
pub fn transform_items(s: &str) -> Vec<(&'static str, Vec<f64>)> {
    let mut out = Vec::new();
    let mut rest = s.trim();
    const NAMES: [(&str, &str); 6] =
        [("translate", "translate"), ("scale", "scale"), ("rotate", "rotate"), ("skewX", "skewx"), ("skewY", "skewy"), ("matrix", "matrix")];
    loop {
        // find the earliest occurrence of `name\s*(`
        let mut best: Option<(usize, &'static str, usize)> = None; // (pos, name, pos of '(')
        for (name, lower) in NAMES {
            let mut from = 0;
            while let Some(off) = rest[from..].find(name) {
                let pos = from + off;
                let after = &rest[pos + name.len()..];
                let ws = after.len() - after.trim_start().len();
                if after[ws..].starts_with('(') {
                    if best.map(|b| pos < b.0).unwrap_or(true) {
                        best = Some((pos, lower, pos + name.len() + ws));
                    }
                    break;
                }
                from = pos + name.len();
            }
        }
        let Some((_, name, open)) = best else { break };
        let Some(close_rel) = rest[open..].find(')') else { break };
        out.push((name, numbers(&rest[open + 1..open + close_rel])));
        rest = &rest[open + close_rel + 1..];
    }
    out
}

/// Parse an SVG `transform` attribute like inkex `Transform(str)`.
pub fn parse_transform(s: &str) -> Transform {
    Transform::parse(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use inkstitch_core::geom::{Affine, Point};

    #[test]
    fn units() {
        assert_eq!(parse_unit("55.32px"), Some((55.32, "px")));
        assert_eq!(parse_unit(" 5 mm "), Some((5.0, "mm")));
        assert_eq!(parse_unit("3"), Some((3.0, "px")));
        assert_eq!(parse_unit("1e2pt"), Some((100.0, "pt")));
        assert_eq!(parse_unit(".5in"), Some((0.5, "in")));
        assert_eq!(parse_unit("abc"), None);
        assert_eq!(parse_unit("5 furlongs"), None);
        assert_eq!(to_px("50mm"), 50.0 * 3.779527559055118);
        assert_eq!(to_px("50%"), 0.0);
        assert_eq!(convert_length("1.0"), Some(1.0));
    }

    #[test]
    fn viewbox_scale_is_rounded_to_six_decimals() {
        // width="50mm" viewBox="0 0 188.97638 188.97637": the true scale is
        // 0.99999998.., Ink/Stitch formats it with "%f" and gets exactly 1.
        let t = viewbox_transform(Some("50mm"), Some("50mm"), Some("0 0 188.97638 188.97637"), None);
        assert_eq!(t, Transform::IDENTITY);
        // mm document with a mm viewBox
        let t = viewbox_transform(Some("100mm"), Some("100mm"), Some("0 0 100 100"), None);
        assert_eq!(t.to_affine(), Affine::scale(3.779528, 3.779528));
        // Affinity export: percent size falls back to the viewBox
        let t = viewbox_transform(Some("100%"), Some("100%"), Some("0 0 142 159"), None);
        assert_eq!(t, Transform::IDENTITY);
        // no viewBox at all
        assert_eq!(viewbox_transform(Some("400"), Some("400"), None, None), Transform::IDENTITY);
        // viewBox origin: translation is not scaled (Ink/Stitch quirk)
        let t = viewbox_transform(Some("200"), Some("200"), Some("10 20 100 100"), None);
        assert_eq!(t.apply(Point::new(10.0, 20.0)), Point::new(10.0, 20.0));
        assert_eq!(t.to_affine(), Affine::new(2.0, 0.0, 0.0, 2.0, -10.0, -20.0));
        // non-uniform: min by default, max with slice, both with none
        let t = viewbox_transform(Some("200"), Some("400"), Some("0 0 100 100"), None);
        assert_eq!(t.to_affine(), Affine::scale(2.0, 2.0));
        let t = viewbox_transform(Some("200"), Some("400"), Some("0 0 100 100"), Some("xMidYMid slice"));
        assert_eq!(t.to_affine(), Affine::scale(4.0, 4.0));
        let t = viewbox_transform(Some("200"), Some("400"), Some("0 0 100 100"), Some("none"));
        assert_eq!(t.to_affine(), Affine::scale(2.0, 4.0));
    }

    #[test]
    fn transform_parsing_and_order() {
        let close = |a: Point, b: Point| (a - b).length() < 1e-12;
        // items apply right-to-left to points: translate(scale(p))
        let t = parse_transform("translate(10, 20) scale(2)");
        assert_eq!(t.apply(Point::new(1.0, 1.0)), Point::new(12.0, 22.0));
        let t = parse_transform("scale(2),translate(10 20)");
        assert_eq!(t.apply(Point::new(1.0, 1.0)), Point::new(22.0, 42.0));
        let t = parse_transform("matrix(1,2,3,4,5,6)");
        assert_eq!(t.to_affine(), Affine::new(1.0, 2.0, 3.0, 4.0, 5.0, 6.0));
        let t = parse_transform("rotate(90)");
        assert!(close(t.apply(Point::new(1.0, 0.0)), Point::new(0.0, 1.0)));
        let t = parse_transform("rotate(90, 10, 10)");
        assert!(close(t.apply(Point::new(10.0, 10.0)), Point::new(10.0, 10.0)));
        assert!(close(t.apply(Point::new(11.0, 10.0)), Point::new(10.0, 11.0)));
        let t = parse_transform("skewX(45)");
        assert!(close(t.apply(Point::new(0.0, 1.0)), Point::new(1.0, 1.0)));
        let t = parse_transform("translate(5)");
        assert_eq!(t.to_affine(), Affine::translate(5.0, 0.0));
        assert_eq!(parse_transform("matrix(1.5e1 0 0 -.5 1. -2)").to_affine(), Affine::new(15.0, 0.0, 0.0, -0.5, 1.0, -2.0));
        assert_eq!(parse_transform(""), Transform::IDENTITY);
        assert_eq!(numbers("$-45.0"), vec![-45.0]);
        assert_eq!(numbers("1-2.5e3.5"), vec![1.0, -2500.0, 0.5]);
    }
}
