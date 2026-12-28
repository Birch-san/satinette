//! The host-neutral input model.
//!
//! A [`Design`] is what a front end (the Affinity bridge, the SVG importer, a
//! test) hands to the engine: a flat, ordered list of drawable objects with
//! geometry already transformed into document pixels (96 dpi), plus the
//! embroidery parameters attached to each one. Nothing in here knows about
//! SVG, Inkscape or Affinity.

use crate::geom::{Affine, Point, SubPath, PIXELS_PER_MM};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub const BLACK: Color = Color { r: 0, g: 0, b: 0 };
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Color { r, g, b }
    }
    pub fn hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
    pub fn from_hex(s: &str) -> Option<Color> {
        let s = s.trim().trim_start_matches('#');
        let v = |i: usize| u8::from_str_radix(s.get(i..i + 2)?, 16).ok();
        match s.len() {
            6 => Some(Color::new(v(0)?, v(2)?, v(4)?)),
            3 => {
                let n = |i: usize| u8::from_str_radix(s.get(i..i + 1)?, 16).ok().map(|x| x * 17);
                Some(Color::new(n(0)?, n(1)?, n(2)?))
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GradientStop {
    /// 0..=1
    pub offset: f64,
    pub color: Color,
    pub opacity: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Paint {
    Solid(Color),
    /// Linear gradient with end points already in document pixels.
    LinearGradient {
        start: Point,
        end: Point,
        stops: Vec<GradientStop>,
        /// The line Ink/Stitch takes a gradient fill's default underlay angle
        /// from: the gradient's own `x1,y1`–`x2,y2` with the object's transform
        /// but *without* `gradientTransform` (Ink/Stitch reads it before applying
        /// that). `None` when it is the same as `start`–`end`.
        #[serde(default)]
        angle_line: Option<[Point; 2]>,
    },
}

impl Paint {
    /// The single colour Ink/Stitch would use for this paint: a solid colour,
    /// or the colour of a one-stop gradient. Multi-stop gradients report their
    /// first stop (only the gradient fill uses the rest).
    pub fn color(&self) -> Color {
        match self {
            Paint::Solid(c) => *c,
            Paint::LinearGradient { stops, .. } => stops.first().map(|s| s.color).unwrap_or(Color::BLACK),
        }
    }
}

/// A visual command attached to an object (Ink/Stitch "Attach commands").
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Command {
    /// e.g. `starting_point`, `ending_point`, `target_point`, `trim`, `stop`,
    /// `ignore_object`, `autoroute_start`, `autoroute_end`, `satin_cut_point`.
    pub name: String,
    /// Where the command's connector touches the object, in document pixels.
    pub target_point: Point,
}

/// Role of a helper path attached to an object (Ink/Stitch "markers").
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    /// `guide-line`, `anchor-line` or `pattern`.
    pub kind: String,
    pub path: Vec<SubPath>,
    pub has_fill: bool,
    pub has_stroke: bool,
    /// The marker element's own Ink/Stitch parameters (`pattern_interval`,
    /// `pattern_offset`, `satin_column`, …), raw strings by bare name.
    #[serde(default)]
    pub params: BTreeMap<String, String>,
}

/// Where a stroke lies relative to a closed outline.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StrokeAlignment {
    /// Centred on the outline (SVG's only kind).
    #[default]
    Center,
    /// Entirely inside the outline.
    Inside,
    /// Entirely outside the outline.
    Outside,
}

/// Lettering laid out for one object (see `SourceObject::lettering`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lettering {
    /// The glyphs' objects in document pixels, in stitching order.
    pub objects: Vec<SourceObject>,
    /// What was laid out, for the explanations.
    pub notes: Vec<String>,
    /// What went wrong (font missing, letters the font lacks…).
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SourceObject {
    /// Stable identifier in the host document.
    pub id: String,
    pub label: Option<String>,
    /// Outline in document pixels, all transforms applied.
    pub path: Vec<SubPath>,
    pub fill: Option<Paint>,
    pub stroke: Option<Paint>,
    /// Stroke width in document pixels (already scaled by the object's
    /// transform, as Ink/Stitch's `stroke_width`).
    pub stroke_width: f64,
    /// Where the stroke lies on a closed outline, as Affinity draws it
    /// (SVG has no such setting, so SVG input is always centred).
    #[serde(default)]
    pub stroke_alignment: StrokeAlignment,
    /// How the stroke's width varies along it (Affinity's pressure curve),
    /// relative to `stroke_width`; `None` for an even width (and always for
    /// SVG input, which has no such thing).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_pressure: Option<PressureProfile>,
    /// True when the stroke has a dash pattern (Ink/Stitch treats a dashed
    /// stroke as a running stitch and a solid one as a zig-zag, for legacy
    /// documents without `stroke_method`).
    pub stroke_dashed: bool,
    /// Ink/Stitch parameters by bare name (`fill_method`, `satin_column`,
    /// `running_stitch_length_mm`, …). Values are the raw strings.
    pub params: BTreeMap<String, String>,
    pub commands: Vec<Command>,
    pub markers: Vec<Marker>,
    /// Clip outline in document pixels, if the object is clipped: the
    /// subpaths of the clip path (Ink/Stitch `lib/svg/clip.py`, before
    /// flattening). To get Ink/Stitch's clip shape, flatten it, drop rings
    /// with three points or fewer, take the ring with the largest area as
    /// shell and the others as holes, and `make_valid` the polygon. (When
    /// several nested clips apply, the importer intersects them itself and
    /// stores the resulting rings, for which the same recipe holds.)
    pub clip: Option<Vec<SubPath>>,
    /// The transform that was applied to produce `path` (kept so parameters
    /// that depend on it, such as fill angle, could be adjusted by a host).
    pub transform: Affine,
    /// Set by knock-out on the fill pieces it makes: the outline before
    /// holes were cut in it (the pooled-edge fill measures its rim from
    /// this, so that cut-out holes do not grow rims of their own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub knockout_original: Option<Vec<SubPath>>,
    /// Attached by `prepare` to a pooled-edge fill that takes its density
    /// from an image layer (see `Design::images`).
    #[serde(skip)]
    pub density_image: Option<std::sync::Arc<RasterImage>>,
    /// Attached by `prepare` to such a fill when it is to ignore the image
    /// under the objects sewn after it (veins drawn over a painted wing):
    /// those areas, as polygons (outer ring, holes), in document pixels.
    #[serde(skip)]
    pub density_mask: Option<std::sync::Arc<Vec<(Vec<Point>, Vec<Vec<Point>>)>>>,
    /// Set by the host on an object that carries lettering (the `lettering`
    /// parameter): the font's glyph objects laid out along it, which are sewn
    /// in its place.
    #[serde(skip)]
    pub lettering: Option<std::sync::Arc<Lettering>>,
    /// Attached by `prepare` to a satin that shares the two threads of the
    /// image-led pooled-edge fill it borders.
    #[serde(skip)]
    pub two_tone: Option<std::sync::Arc<TwoTone>>,
}

/// A stroke's width along its length: `(position, share)` pairs with the
/// position running 0..1 along the stroke (by length) and the share of the
/// stroke's width drawn there, the largest share being 1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PressureProfile(pub Vec<[f64; 2]>);

impl PressureProfile {
    /// From Affinity's pressure curve: the control points of cubic Béziers
    /// (start, then `c1, c2, end` per segment) in `(position, pressure)`.
    /// Returns the profile and the largest pressure (which it is scaled by),
    /// or `None` when the curve is unusable or even.
    pub fn from_bezier(points: &[[f64; 2]]) -> Option<(PressureProfile, f64)> {
        if points.len() < 4 || (points.len() - 1) % 3 != 0 {
            return None;
        }
        let mut samples: Vec<[f64; 2]> = vec![points[0]];
        for seg in points[1..].chunks(3) {
            // the last sample is the previous segment's end (t = 1 gives it exactly)
            let (p0, c1, c2, p3) = (*samples.last().unwrap(), seg[0], seg[1], seg[2]);
            const STEPS: usize = 16;
            for i in 1..=STEPS {
                let t = i as f64 / STEPS as f64;
                let u = 1.0 - t;
                let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                samples.push([a * p0[0] + b * c1[0] + c * c2[0] + d * p3[0], a * p0[1] + b * c1[1] + c * c2[1] + d * p3[1]]);
            }
        }
        // positions only ever move forward along the stroke
        let mut x = f64::NEG_INFINITY;
        for s in &mut samples {
            x = x.max(s[0]);
            s[0] = x.clamp(0.0, 1.0);
            s[1] = s[1].clamp(0.0, 1.0);
        }
        let peak = samples.iter().map(|s| s[1]).fold(0.0, f64::max);
        let low = samples.iter().map(|s| s[1]).fold(1.0, f64::min);
        if !(peak > 0.0) || peak - low < 1e-3 {
            return None;
        }
        for s in &mut samples {
            s[1] /= peak;
        }
        Some((PressureProfile(samples), peak))
    }

    /// The share of the width at `position` (0..1 along the stroke).
    pub fn at(&self, position: f64) -> f64 {
        let v = &self.0;
        let Some(first) = v.first() else { return 1.0 };
        if position <= first[0] {
            return first[1];
        }
        let i = v.partition_point(|s| s[0] < position);
        if i >= v.len() {
            return v[v.len() - 1][1];
        }
        let (a, b) = (v[i - 1], v[i]);
        if b[0] - a[0] <= 1e-12 {
            return b[1];
        }
        a[1] + (b[1] - a[1]) * (position - a[0]) / (b[0] - a[0])
    }

    /// The narrowest share.
    pub fn min(&self) -> f64 {
        self.0.iter().map(|s| s[1]).fold(1.0, f64::min)
    }
}

/// What a two-tone satin needs from the fill it borders.
#[derive(Clone, Debug, PartialEq)]
pub struct TwoTone {
    /// The fill's object id: its stitches, once sewn, say which thread to use.
    pub fill_id: String,
    pub image: std::sync::Arc<RasterImage>,
    /// The fill's outline as drawn (before knock-out).
    pub outline: Vec<SubPath>,
    /// The fill's own (light) thread and its rim (dark) thread.
    pub light: Color,
    pub dark: Color,
    /// The fill's image settings: detail (document px), contrast, lightness.
    pub detail: f64,
    pub contrast: f64,
    pub lightness: f64,
}

/// A raster image placed in the document (not stitched; used as a guide,
/// such as the painting a pooled-edge fill takes its density from).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RasterImage {
    pub id: String,
    pub name: String,
    pub hidden: bool,
    pub width: usize,
    pub height: usize,
    /// 8-bit RGB, row by row from the top (not serialised: images are big).
    #[serde(skip)]
    pub rgb: std::sync::Arc<Vec<u8>>,
    /// From pixel coordinates (pixel `(i, j)` covers `[i, i+1] × [j, j+1]`)
    /// to document pixels.
    pub transform: Affine,
}

impl RasterImage {
    /// The colour of the pixel at `(i, j)`, if inside.
    pub fn pixel(&self, i: i64, j: i64) -> Option<[u8; 3]> {
        if i < 0 || j < 0 || i as usize >= self.width || j as usize >= self.height {
            return None;
        }
        let k = 3 * (j as usize * self.width + i as usize);
        self.rgb.get(k..k + 3).map(|c| [c[0], c[1], c[2]])
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Metadata {
    pub min_stitch_len_mm: f64,
    pub collapse_len_mm: f64,
    pub min_satin_stroke_width_mm: f64,
    pub rotate_on_export: f64,
    pub thread_palette: Option<String>,
    /// Ours, not Ink/Stitch's: cut the areas of fills that objects above them
    /// cover (see `prepare`). Off for parity with Ink/Stitch.
    #[serde(default)]
    pub knockout: bool,
    /// How far a fill still reaches under the object that covers it, so no gap
    /// opens at the edge.
    #[serde(default = "default_knockout_overlap_mm")]
    pub knockout_overlap_mm: f64,
    /// Ours: choose the stitch order automatically (fewer colour changes and
    /// jumps, overlapping objects keep their stacking order).
    #[serde(default)]
    pub auto_order: bool,
    /// Ours: a basting line sewn first, to hold fabric and stabiliser together.
    #[serde(default)]
    pub basting: Basting,
    /// Distance from the design to the basting line.
    #[serde(default = "default_basting_margin_mm")]
    pub basting_margin_mm: f64,
    #[serde(default = "default_basting_stitch_mm")]
    pub basting_stitch_mm: f64,
    /// Ours, outline basting: notches in the design narrower than this (mm)
    /// are bridged straight across (a morphological closing), so the line
    /// does not dive into a tight wedge the pile would not follow. 0: none.
    #[serde(default)]
    pub basting_bridge_mm: f64,
    /// Ours: cut the thread before every jump longer than this (mm), as if
    /// "Trim after" were set there. `None`: only where asked for (Ink/Stitch).
    #[serde(default)]
    pub trim_jumps_longer_than_mm: Option<f64>,
}

/// Where the basting line goes.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Basting {
    #[default]
    None,
    /// A rectangle around the design.
    Box,
    /// A line following the design's shape (convex where the design has separate parts).
    Outline,
    /// Ours: a line just inside each separate part of the design (each
    /// letter of unjoined text), so the stitching covers all of it.
    Islands,
}

fn default_knockout_overlap_mm() -> f64 {
    0.4
}

fn default_basting_margin_mm() -> f64 {
    5.0
}

fn default_basting_stitch_mm() -> f64 {
    4.0
}

impl Default for Metadata {
    fn default() -> Self {
        Metadata {
            min_stitch_len_mm: 0.1,
            collapse_len_mm: 3.0,
            min_satin_stroke_width_mm: 1.0,
            rotate_on_export: 0.0,
            thread_palette: None,
            knockout: false,
            knockout_overlap_mm: default_knockout_overlap_mm(),
            auto_order: false,
            basting: Basting::None,
            basting_margin_mm: default_basting_margin_mm(),
            basting_stitch_mm: default_basting_stitch_mm(),
            basting_bridge_mm: 0.0,
            trim_jumps_longer_than_mm: None,
        }
    }
}

impl Metadata {
    pub fn satin_threshold_px(&self) -> f64 {
        self.min_satin_stroke_width_mm * PIXELS_PER_MM
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Design {
    pub name: String,
    pub metadata: Metadata,
    /// Objects in stitching order (document order, bottom-most first).
    pub objects: Vec<SourceObject>,
    /// Design-wide `origin` command position, if any.
    pub origin: Option<Point>,
    /// Design-wide `stop_position` command position, if any.
    pub stop_position: Option<Point>,
    /// Raster images in the document (guides, not stitched).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<RasterImage>,
}
