//! Tartan settings and stripes (port of `lib/tartan/utils.py` from Ink/Stitch
//! v3.3.0, GPL-3.0-or-later). The fill itself is `stitches::tartan_fill`.

pub mod colors;
pub mod palette;

use crate::design::Color;
use crate::error::{Error, Result};
use crate::geom::{Point, Polyline, PIXELS_PER_MM};
use crate::kernel::{self, Geom, Geometry};
use crate::utils::geometry::{ensure_multi_line_string_points, multi_polygon_members, rotation};
use palette::{Palette, Render, Stripe};
use serde_json::Value;

/// The parameter holding [`TartanSettings`] as JSON.
pub const TARTAN: &str = "tartan";

/// The `inkstitch:tartan` attribute.
#[derive(Clone, Debug, PartialEq)]
pub struct TartanSettings {
    /// Palette code (see [`palette`]).
    pub palette: String,
    /// degrees
    pub rotate: f64,
    /// mm
    pub offset_x: f64,
    pub offset_y: f64,
    /// The sett mirrors at its ends, rather than repeating.
    pub symmetry: bool,
    /// percent
    pub scale: f64,
    /// mm; stripes up to this width become running stitch.
    pub min_stripe_width: f64,
}

impl Default for TartanSettings {
    /// What `get_tartan_settings` uses where an object has no tartan.
    fn default() -> Self {
        TartanSettings {
            palette: "(#101010)/5.0 (#FFFFFF)/?5.0".into(),
            rotate: 0.0,
            offset_x: 0.0,
            offset_y: 0.0,
            symmetry: true,
            scale: 100.0,
            min_stripe_width: 1.0,
        }
    }
}

impl TartanSettings {
    /// `get_tartan_settings(node)`. `None` where the JSON cannot be read;
    /// single settings that are missing or odd take their default.
    pub fn parse(json: Option<&str>) -> Option<TartanSettings> {
        let mut s = TartanSettings::default();
        let Some(json) = json.filter(|j| !j.trim().is_empty()) else {
            return Some(s);
        };
        let value: Value = serde_json::from_str(json).ok()?;
        let map = value.as_object()?;
        let num = |key: &str, default: f64| -> f64 {
            match map.get(key) {
                Some(Value::Number(n)) => n.as_f64(),
                Some(Value::String(t)) => t.trim().parse().ok(),
                _ => None,
            }
            .filter(|v: &f64| v.is_finite())
            .unwrap_or(default)
        };
        s.rotate = num("rotate", s.rotate);
        s.offset_x = num("offset_x", s.offset_x);
        s.offset_y = num("offset_y", s.offset_y);
        s.scale = num("scale", s.scale);
        s.min_stripe_width = num("min_stripe_width", s.min_stripe_width);
        if let Some(b) = map.get("symmetry") {
            s.symmetry = b.as_bool().unwrap_or(b.as_f64() != Some(0.0));
        }
        if let Some(p) = map.get("palette").and_then(Value::as_str) {
            s.palette = p.to_string();
        }
        Some(s)
    }

    /// The settings as Ink/Stitch's JSON, into `original` if there is one, so
    /// that what its tartan dialog keeps there besides is not lost.
    pub fn to_json(&self, original: Option<&str>) -> String {
        let mut value: Value = original.and_then(|j| serde_json::from_str(j).ok()).filter(Value::is_object).unwrap_or_else(|| serde_json::json!({}));
        for (key, v) in [
            ("palette", self.palette.clone().into()),
            ("rotate", self.rotate.into()),
            ("offset_x", self.offset_x.into()),
            ("offset_y", self.offset_y.into()),
            ("symmetry", self.symmetry.into()),
            ("scale", self.scale.into()),
            ("min_stripe_width", self.min_stripe_width.into()),
        ] {
            value[key] = v;
        }
        value.to_string()
    }

    /// `get_tartan_stripes(settings)`: warp and weft, either empty where it
    /// has nothing to sew.
    pub fn stripes(&self) -> (Vec<Stripe>, Vec<Stripe>) {
        let p = Palette::from_code(&self.palette);
        let usable = |stripes: Vec<Stripe>| -> Vec<Stripe> {
            let sewn = stripes.iter().any(|s| s.render == Render::Sewn);
            if !sewn || Palette::width(&stripes, self.scale, self.min_stripe_width) == 0.0 {
                return Vec::new();
            }
            stripes
        };
        (usable(p.warp), usable(p.weft))
    }

    /// `get_palette_width(settings, direction)` of warp and weft, in mm.
    pub fn widths(&self) -> (f64, f64) {
        let p = Palette::from_code(&self.palette);
        (Palette::width(&p.warp, self.scale, self.min_stripe_width), Palette::width(&p.weft, self.scale, self.min_stripe_width))
    }
}

/// A piece of the full sett (`_stripes_to_sett`); widths in px.
#[derive(Clone, Debug, PartialEq)]
struct Band {
    /// `None`: not sewn.
    color: Option<Color>,
    width: f64,
    is_stroke: bool,
}

/// `_stripes_to_sett(stripes, symmetry, scale, min_stripe_width)`
fn stripes_to_sett(stripes: &[Stripe], s: &TartanSettings) -> Vec<Band> {
    let mut last_fill_color = first_fill_color(stripes, s);
    let mut first_was_stroke = false;
    let mut last_was_stroke = false;
    let mut add_width = 0.0;
    let mut sett: Vec<Band> = Vec::new();
    let fill = |color: Option<Color>, width: f64| Band { color, width, is_stroke: false };
    for stripe in stripes {
        let mut width = stripe.width * PIXELS_PER_MM * (s.scale / 100.0);
        let is_stroke = width <= s.min_stripe_width * PIXELS_PER_MM;
        match stripe.render {
            Render::Gap => {
                sett.push(fill(None, width + add_width));
                last_fill_color = None;
                add_width = 0.0;
                last_was_stroke = false;
            }
            Render::Continue => {
                sett.push(fill(last_fill_color, width + add_width));
                add_width = 0.0;
                last_was_stroke = false;
            }
            Render::Sewn if is_stroke => {
                if sett.is_empty() {
                    first_was_stroke = true;
                }
                width /= 2.0;
                sett.push(fill(last_fill_color, width + add_width));
                sett.push(Band { color: Some(stripe.color), width: 0.0, is_stroke: true });
                add_width = width;
                last_was_stroke = true;
            }
            Render::Sewn => {
                // (a line before a stripe keeps its second half's width even
                // though the stripe has taken it, as in Ink/Stitch)
                sett.push(fill(Some(stripe.color), width + add_width));
                last_fill_color = Some(stripe.color);
                last_was_stroke = false;
            }
        }
    }
    if add_width > 0.0 {
        sett.push(fill(last_fill_color, add_width));
    }

    // A symmetric sett is mirrored, leaving out the pivots at both ends.
    if s.symmetry && sett.len() > 2 {
        let mut mirrored: Vec<Band> = sett[1..sett.len() - 1].iter().rev().cloned().collect();
        if first_was_stroke {
            mirrored.pop();
        }
        if last_was_stroke && !mirrored.is_empty() {
            mirrored.remove(0);
        }
        sett.extend(mirrored);
    }
    sett
}

/// `_get_last_fill_color(...)`: the colour behind the lines a sett begins with.
fn first_fill_color(stripes: &[Stripe], s: &TartanSettings) -> Option<Color> {
    let mut fill_colors = stripes.iter().filter_map(|stripe| match stripe.render {
        Render::Gap => Some(None),
        Render::Continue => None,
        Render::Sewn => (stripe.width * (s.scale / 100.0) > s.min_stripe_width).then_some(Some(stripe.color)),
    });
    if s.symmetry { fill_colors.next() } else { fill_colors.last() }.flatten()
}

/// The stripes of one colour across a shape.
#[derive(Default)]
pub struct ColorShapes {
    pub polygons: Vec<Geometry>,
    /// Thin stripes, cut to the shape.
    pub lines: Vec<Polyline>,
}

/// Values by colour, in the order the colours first came up (a Python dict).
pub type ByColor<T> = Vec<(Color, T)>;

pub(crate) fn entry<T: Default>(map: &mut ByColor<T>, color: Color) -> &mut T {
    let i = map.iter().position(|(c, _)| *c == color).unwrap_or_else(|| {
        map.push((color, T::default()));
        map.len() - 1
    });
    &mut map[i].1
}

/// `stripes_to_shapes(...)` with `intersect_outline` off: the stripes of warp
/// or weft over the rectangle `dimensions` (min x, min y, max x, max y),
/// turned about `center`, that meet the outline.
pub fn stripes_to_shapes(stripes: &[Stripe], dimensions: (f64, f64, f64, f64), outline: &Geometry, center: Point, s: &TartanSettings, weft: bool) -> Result<ByColor<ColorShapes>> {
    let sett = stripes_to_sett(stripes, s);
    let mut shapes: ByColor<ColorShapes> = Vec::new();
    let (minx, miny, maxx, maxy) = dimensions;
    let (first, last) = if weft { (miny, maxy) } else { (minx, maxx) };
    let sett_width: f64 = sett.iter().map(|b| b.width).sum();
    if !(sett_width > 0.0) {
        return Ok(shapes);
    }
    // narrower than thread: a slip of the pen, and it would take forever
    if (last - first) / sett_width * sett.len() as f64 > 100_000.0 {
        return Err(Error::Other("The stripes of this tartan are far too narrow to sew. Widen them, or raise the scale.".into()));
    }

    let turn = (s.rotate != 0.0).then(|| rotation(s.rotate, center));
    let turned = |pts: Vec<Point>| -> Vec<Point> {
        match &turn {
            Some(turn) => pts.into_iter().map(turn).collect(),
            None => pts,
        }
    };
    let p = Point::new;
    let mut at = first;
    'pattern: loop {
        for band in &sett {
            if at > last {
                break 'pattern;
            }
            let next = at + band.width;
            let Some(color) = band.color else {
                at = next;
                continue;
            };
            if band.is_stroke {
                let line = if weft { [p(minx, at), p(maxx, at)] } else { [p(at, miny), p(at, maxy)] };
                let line = kernel::line_string(&turned(line.to_vec()))?;
                let cut = ensure_multi_line_string_points(&line.intersection(outline)?, 0.0)?;
                entry(&mut shapes, color).lines.extend(cut);
            } else {
                let ring = if weft {
                    [p(minx, at), p(maxx, at), p(maxx, next), p(minx, next)]
                } else {
                    [p(at, miny), p(next, miny), p(next, maxy), p(at, maxy)]
                };
                entry(&mut shapes, color).polygons.push(kernel::polygon(&turned(ring.to_vec()), &[])?);
                at = next;
            }
        }
    }

    // `_merge_polygons`: stripes that border each other become one (a line
    // most probably runs between them)
    for (_, group) in &mut shapes {
        let mut polygons = Vec::new();
        for polygon in std::mem::take(&mut group.polygons) {
            if polygon.intersects(outline)? {
                polygons.push(polygon);
            }
        }
        if !polygons.is_empty() {
            let merged = Geometry::create_geometry_collection(polygons)?.unary_union()?.topology_preserve_simplify(0.01)?;
            group.polygons = multi_polygon_members(&merged, 0.0)?;
        }
    }
    Ok(shapes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_keep_other_keys() {
        let json = r#"{"palette": "(red)/5 (blue)/3", "rotate": 15, "offset_x": 1.5, "scale": "80", "symmetry": false, "min_stripe_width": 0.5, "output": "embroidery"}"#;
        let s = TartanSettings::parse(Some(json)).unwrap();
        assert_eq!((s.rotate, s.offset_x, s.offset_y, s.scale, s.symmetry, s.min_stripe_width), (15.0, 1.5, 0.0, 80.0, false, 0.5));
        let out = s.to_json(Some(json));
        assert!(out.contains("\"output\":\"embroidery\""), "{out}");
        assert_eq!(TartanSettings::parse(Some(&out)), Some(s));
        assert_eq!(TartanSettings::parse(None), Some(TartanSettings::default()));
        assert_eq!(TartanSettings::parse(Some("{")), None);
    }

    #[test]
    fn a_line_only_or_empty_palette_has_no_endless_pattern() {
        let sew = |palette: &str, scale: f64| {
            let s = TartanSettings { palette: palette.into(), scale, ..Default::default() };
            let outline = kernel::polygon(&[Point::new(0.0, 0.0), Point::new(90.0, 0.0), Point::new(90.0, 90.0)], &[]).unwrap();
            stripes_to_shapes(&s.stripes().0, (-50.0, -50.0, 150.0, 150.0), &outline, Point::new(45.0, 45.0), &s, false).map(|v| v.len())
        };
        assert_eq!(sew("", 100.0).unwrap(), 0);
        assert_eq!(sew("R0", 100.0).unwrap(), 0);
        assert_eq!(sew("R10", 0.0).unwrap(), 0);
        assert_eq!(sew("R1 B1", 100.0).unwrap(), 2);
        assert!(sew("R10", 0.001).is_err());
    }
}
