//! The Stroke element: running stitch, bean stitch, manual stitch, zigzag
//! ("simple satin") and ripple stitch along a path.
//!
//! Port of `lib/elements/stroke.py` of Ink/Stitch v3.3.0
//! (<https://inkstitch.org>, GPL-3.0-or-later; © the Ink/Stitch authors).
//!
//! Not carried over, because they have no effect on the stitches: the params
//! dialog metadata of the `@param` decorators, the validation warnings
//! (exposed here as [`Stroke::validation_warnings`]) and the cutwork needle
//! (which only changes the thread's catalogue description; see
//! [`Stroke::cutwork_needle`]).

use super::Element;
use crate::design::{Color, Marker};
use crate::error::Result;
use crate::geom::{flatten, Point, Polyline, SubPath};
use crate::kernel::{self, Geom, Geometry, GeometryTypes};
use crate::lock::LockStitch;
use crate::params::ParamAccess;
use crate::plan::{StitchGroup, Tags};
use crate::stitches::ripple_stitch::ripple_stitch;
use crate::stitches::running_stitch::{bean_stitch, running_stitch, zigzag_stitch};
use crate::utils::geometry::{ensure_multi_polygon, line_interpolate_normalized};

/// `stroke_method` values.
pub const RUNNING_STITCH: &str = "running_stitch";
pub const RIPPLE_STITCH: &str = "ripple_stitch";
pub const ZIGZAG_STITCH: &str = "zigzag_stitch";
pub const MANUAL_STITCH: &str = "manual_stitch";

/// A warning Ink/Stitch's troubleshooter would show for a stroke; none of
/// them changes the stitch output.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum StrokeWarning {
    /// The object has several guide lines; only the first one is used.
    MultipleGuideLines,
    /// `satin_column` is set but the stroke is too narrow to be a satin, so
    /// it is rendered as a running stitch.
    TooNarrowSatin,
}

/// What `Stroke.get_guide_line` can return.
pub enum GuideLine<'a> {
    /// A plain guide line: the unclipped paths of the marker element (all of
    /// its subpaths; the ripple uses the first).
    Stroke(Vec<Polyline>),
    /// A satin column guide line (either a marker with `satin_column` set, or
    /// — when a satin was asked for — a stroke marker with several subpaths).
    Satin(&'a Marker),
}

/// `Stroke._get_paths(clipped=False)` for an arbitrary path: the flattened
/// subpaths, or the raw nodes when the element is a manual stitch.
pub fn unclipped_paths_of(path: &[SubPath], manual_stitch: bool) -> Vec<Polyline> {
    let flattened = flatten(path);
    let Some(first) = flattened.first() else {
        return Vec::new();
    };
    // manipulate invalid path
    if first.len() == 1 {
        let p = first[0];
        return vec![vec![p, Point::new(p.x + 1.0, p.y)]];
    }
    if manual_stitch {
        strip_control_points(path)
    } else {
        flattened
    }
}

/// The nodes of every subpath with more than one node, without handles.
fn strip_control_points(path: &[SubPath]) -> Vec<Polyline> {
    path.iter().filter(|sp| sp.nodes.len() > 1).map(|sp| sp.nodes.iter().map(|n| n[1]).collect()).collect()
}

/// The parameters and derived geometry of a stroke element (the Python
/// `Stroke` object).
#[derive(Copy, Clone)]
pub struct Stroke<'a> {
    pub el: &'a Element<'a>,
}

impl<'a> Stroke<'a> {
    pub fn new(el: &'a Element<'a>) -> Stroke<'a> {
        Stroke { el }
    }

    // ---- parameters ----

    pub fn color(&self) -> Color {
        self.el.stroke_color()
    }

    /// `"Cut N"` when the stroke is assigned to a cutwork needle.
    pub fn cutwork_needle(&self) -> Option<String> {
        match self.el.get_int_param("cutwork_needle", None) {
            Some(n) if n != 0 => Some(format!("Cut {n}")),
            _ => None,
        }
    }

    pub fn stroke_method(&self) -> &str {
        self.el.get_str_param("stroke_method", RUNNING_STITCH)
    }

    pub fn repeats(&self) -> usize {
        self.el.int_param("repeats", 1).max(1) as usize
    }

    pub fn bean_stitch_repeats(&self) -> Vec<i64> {
        self.el.get_multiple_int_param("bean_stitch_repeats", "0").into_iter().map(|v| v as i64).collect()
    }

    pub fn manual_pattern_placement(&self) -> bool {
        self.el.get_boolean_param("manual_pattern_placement", false)
    }

    /// px
    pub fn running_stitch_length(&self) -> Vec<f64> {
        self.el.get_multiple_float_param("running_stitch_length_mm", "2.5").into_iter().map(|v| v.max(0.01)).collect()
    }

    /// px
    pub fn running_stitch_tolerance(&self) -> f64 {
        self.el.float_param("running_stitch_tolerance_mm", 0.2).max(0.01)
    }

    pub fn enable_random_stitch_length(&self) -> bool {
        self.el.get_boolean_param("enable_random_stitch_length", false)
    }

    /// A fraction (percent / 100).
    pub fn random_stitch_length_jitter(&self) -> f64 {
        self.el.float_param("random_stitch_length_jitter_percent", 10.0).max(0.0) / 100.0
    }

    /// px; `None` when unset or not positive.
    pub fn max_stitch_length(&self) -> Option<f64> {
        self.el.get_float_param("max_stitch_length_mm", None).filter(|v| *v > 0.0)
    }

    /// px
    pub fn zigzag_spacing(&self) -> Vec<f64> {
        self.el.get_multiple_float_param("zigzag_spacing_mm", "0.4").into_iter().map(|v| v.max(0.01)).collect()
    }

    /// px, per side
    pub fn pull_compensation(&self) -> (f64, f64) {
        self.el.get_split_mm_param_as_px("stroke_pull_compensation_mm", (0.0, 0.0))
    }

    /// degrees
    pub fn zigzag_angle(&self) -> f64 {
        let angle = self.el.float_param("zigzag_angle", 0.0);
        // max(-89, min(89, angle))
        f64::max(-89.0, f64::min(89.0, angle))
    }

    pub fn line_count(&self) -> i64 {
        self.el.int_param("line_count", 10).max(1)
    }

    /// px; `None` when unset.
    pub fn min_line_dist(&self) -> Option<f64> {
        self.el.get_float_param("min_line_dist_mm", None)
    }

    pub fn satin_guide_pattern_position(&self) -> &str {
        self.el.get_str_param("satin_guide_pattern_position", "line_count")
    }

    pub fn staggers(&self) -> f64 {
        self.el.float_param("staggers", 1.0)
    }

    pub fn skip_start(&self) -> usize {
        self.el.int_param("skip_start", 0).unsigned_abs() as usize
    }

    pub fn skip_end(&self) -> usize {
        self.el.int_param("skip_end", 0).unsigned_abs() as usize
    }

    pub fn flip_copies(&self) -> bool {
        self.el.get_boolean_param("flip_copies", true)
    }

    pub fn exponent(&self) -> f64 {
        self.el.float_param("exponent", 1.0).max(0.1)
    }

    pub fn flip_exponent(&self) -> bool {
        self.el.get_boolean_param("flip_exponent", false)
    }

    pub fn reverse(&self) -> bool {
        self.el.get_boolean_param("reverse", false)
    }

    pub fn reverse_rails(&self) -> &str {
        self.el.get_str_param("reverse_rails", "automatic")
    }

    pub fn swap_rails(&self) -> bool {
        self.el.get_boolean_param("swap_satin_rails", false)
    }

    /// px
    pub fn grid_size(&self) -> f64 {
        self.el.float_param("grid_size_mm", 0.0).abs()
    }

    pub fn grid_first(&self) -> bool {
        self.el.get_boolean_param("grid_first", false)
    }

    /// 0: xy, 1: x, 2: y, 3: none
    pub fn scale_axis(&self) -> i64 {
        self.el.int_param("scale_axis", 0)
    }

    /// percent
    pub fn scale_start(&self) -> f64 {
        self.el.float_param("scale_start", 100.0)
    }

    /// percent
    pub fn scale_end(&self) -> f64 {
        self.el.float_param("scale_end", 0.0)
    }

    pub fn rotate_ripples(&self) -> bool {
        self.el.get_boolean_param("rotate_ripples", true)
    }

    /// 0: flat, 1: point
    pub fn join_style(&self) -> i64 {
        self.el.int_param("join_style", 0)
    }

    /// The `random_seed` parameter, or the object's id.
    pub fn random_seed(&self) -> &str {
        self.el.get_param("random_seed").unwrap_or(&self.el.obj.id)
    }

    pub fn lock_stitches(&self) -> (Option<LockStitch>, Option<LockStitch>) {
        self.el.lock_stitches()
    }

    // ---- markers and commands ----

    /// `Stroke.get_guide_line(force_satin)`.
    pub fn get_guide_line(&self, force_satin: bool) -> Option<GuideLine<'a>> {
        let markers = || self.el.obj.markers.iter().filter(|m| m.kind == "guide-line" && m.has_stroke);
        let is_satin = |m: &Marker| m.get_boolean_param("satin_column", false);
        // use the satin guide line if there is one, else use stroke;
        // ignore multiple guide lines
        if let Some(satin) = markers().find(|m| is_satin(m)) {
            return Some(GuideLine::Satin(satin));
        }
        let first = markers().find(|m| !is_satin(m))?;
        let manual = first.get_str_param("stroke_method", RUNNING_STITCH) == MANUAL_STITCH;
        let lines = unclipped_paths_of(&first.path, manual);
        if force_satin && lines.len() > 1 {
            return Some(GuideLine::Satin(first));
        }
        Some(GuideLine::Stroke(lines))
    }

    /// `EmbroideryElement.get_anchor_line()`: the first subpath of the first
    /// stroked, non-satin anchor line marker.
    pub fn get_anchor_line(&self) -> Option<Polyline> {
        let marker = self.el.obj.markers.iter().find(|m| m.kind == "anchor-line" && m.has_stroke && !m.get_boolean_param("satin_column", false))?;
        let manual = marker.get_str_param("stroke_method", RUNNING_STITCH) == MANUAL_STITCH;
        unclipped_paths_of(&marker.path, manual).into_iter().next()
    }

    /// `Stroke.get_ripple_target()`: the `target_point` command, or the
    /// centroid of the unclipped shape.
    pub fn get_ripple_target(&self) -> Result<Point> {
        if let Some(command) = self.el.get_command("target_point") {
            return Ok(command.target_point);
        }
        let centroid = self.unclipped_shape()?.get_centroid()?;
        Ok(kernel::point_coords(&centroid)?)
    }

    // ---- geometry ----

    /// `EmbroideryElement.clip_shape`: the clip as a MultiPolygon.
    pub fn clip_shape(&self) -> Result<Option<Geometry>> {
        let Some(outline) = &self.el.obj.clip else {
            return Ok(None);
        };
        let rings: Vec<Polyline> = flatten(outline).into_iter().filter(|p| p.len() > 3).collect();
        if rings.is_empty() {
            return Ok(None);
        }
        // sort by area, largest first (stable, like Python's sort)
        let mut keyed: Vec<(f64, Polyline)> = Vec::with_capacity(rings.len());
        for ring in rings {
            let area = kernel::polygon(&ring, &[]).and_then(|g| g.area()).unwrap_or(0.0);
            keyed.push((area, ring));
        }
        keyed.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut rings: Vec<Polyline> = keyed.into_iter().map(|(_, r)| r).collect();
        let shell = rings.remove(0);
        let clip = kernel::polygon(&shell, &rings)?.make_valid()?;
        if clip.is_empty()? {
            return Ok(None);
        }
        Ok(Some(ensure_multi_polygon(&clip, 0.0)?))
    }

    /// `Stroke._get_clipped_path(paths)`; `None` when everything is clipped away.
    fn get_clipped_path(&self, paths: Vec<Polyline>) -> Result<Option<Vec<Polyline>>> {
        let Some(clip) = self.clip_shape()? else {
            return Ok(Some(paths));
        };
        let lines: Vec<Polyline> = paths.iter().filter(|p| p.len() > 1).cloned().collect();
        let intersection = match kernel::multi_line_string(&lines).and_then(|mls| clip.intersection(&mls)) {
            Ok(g) => g,
            Err(_) => return Ok(Some(paths)),
        };
        if intersection.is_empty()? {
            return Ok(None);
        }
        match intersection.geometry_type()? {
            GeometryTypes::MultiLineString => {
                let mut coords = Vec::new();
                for part in kernel::parts(&intersection)? {
                    if part.geometry_type()? == GeometryTypes::LineString {
                        coords.push(kernel::coords(&part)?);
                    }
                }
                Ok(Some(coords))
            }
            GeometryTypes::LineString => Ok(Some(vec![kernel::coords(&intersection)?])),
            _ => Ok(Some(paths)),
        }
    }

    /// `Stroke._get_paths(clipped)`.
    fn get_paths(&self, clipped: bool) -> Result<Vec<Polyline>> {
        let path = &self.el.obj.path;
        let mut flattened = flatten(path);
        if clipped {
            match self.get_clipped_path(flattened)? {
                Some(f) => flattened = f,
                None => return Ok(Vec::new()),
            }
        }
        let Some(first) = flattened.first() else {
            return Ok(Vec::new());
        };
        // manipulate invalid path
        if first.len() == 1 {
            let p = first[0];
            return Ok(vec![vec![p, Point::new(p.x + 1.0, p.y)]]);
        }
        if self.stroke_method() == MANUAL_STITCH {
            // manual stitch uses the path's nodes, not the flattened curve.
            // (The Python clips them even when asked for the unclipped paths.)
            Ok(self.get_clipped_path(strip_control_points(path))?.unwrap_or_default())
        } else {
            Ok(flattened)
        }
    }

    /// `Stroke.paths`: what gets stitched (clipped).
    pub fn paths(&self) -> Result<Vec<Polyline>> {
        self.get_paths(true)
    }

    pub fn unclipped_paths(&self) -> Result<Vec<Polyline>> {
        self.get_paths(false)
    }

    /// The subpaths' nodes without handles (`strip_control_points` of
    /// `parse_path()`), including single-node subpaths.
    pub fn node_paths(&self) -> Vec<Polyline> {
        self.el.obj.path.iter().map(|sp| sp.nodes.iter().map(|n| n[1]).collect()).collect()
    }

    /// `Stroke.as_multi_line_string(clipped).geoms`: paths with at least two points.
    pub fn line_strings(&self, clipped: bool) -> Result<Vec<Polyline>> {
        Ok(self.get_paths(clipped)?.into_iter().filter(|p| p.len() > 1).collect())
    }

    fn is_closed(&self, clipped: bool) -> Result<bool> {
        // true if the outline of a single line stroke is a closed shape
        // (with a small tolerance)
        let lines = self.line_strings(clipped)?;
        if lines.len() == 1 {
            if let (Some(a), Some(b)) = (lines[0].first(), lines[0].last()) {
                return Ok(a.distance(*b) < 0.05);
            }
        }
        Ok(false)
    }

    pub fn is_closed_unclipped(&self) -> Result<bool> {
        self.is_closed(false)
    }

    pub fn is_closed_clipped(&self) -> Result<bool> {
        self.is_closed(true)
    }

    fn hull(&self, clipped: bool) -> Result<Geometry> {
        Ok(kernel::multi_line_string(&self.line_strings(clipped)?)?.convex_hull()?)
    }

    /// `Stroke.shape`: convex hull of the (clipped) paths.
    pub fn shape(&self) -> Result<Geometry> {
        self.hull(true)
    }

    pub fn unclipped_shape(&self) -> Result<Geometry> {
        self.hull(false)
    }

    pub fn first_stitch(&self) -> Result<Option<Point>> {
        // None: shape is invalid or completely clipped
        Ok(self.line_strings(true)?.first().and_then(|l| l.first().copied()))
    }

    // ---- stitching ----

    fn group(&self, points: Vec<Point>, tags: Tags, lock_stitches: (Option<LockStitch>, Option<LockStitch>)) -> StitchGroup {
        let mut group = StitchGroup::from_points(self.color(), points, tags);
        group.lock_stitches = lock_stitches;
        group.force_lock_stitches = self.el.force_lock_stitches();
        group
    }

    /// `Stroke.simple_satin`: zigzag along the path.
    ///
    /// Applies zigzag to a single pass first, then handles repeats manually,
    /// so that stitch points align across all passes.
    fn simple_satin(&self, path: &[Point], is_closed: bool) -> Result<Vec<Point>> {
        let zigzag_spacing = self.zigzag_spacing();
        // `zigzag_spacing` is the length for a zig and a zag together (a V
        // shape). Start with running stitch at half that length:
        let spacing: Vec<f64> = zigzag_spacing.iter().map(|v| v / 2.0).collect();
        let single_pass = running_stitch(path, &spacing, self.running_stitch_tolerance(), false, 0.0, "")?;
        let first_spacing = zigzag_spacing.first().copied().unwrap_or(0.4 * crate::geom::PIXELS_PER_MM);
        let mut zigzag = zigzag_stitch(&single_pass, first_spacing, self.el.stroke_width(), self.pull_compensation(), self.zigzag_angle());

        // For closed paths, make the last stitch position exactly match the first
        if is_closed && zigzag.len() >= 2 {
            let n = zigzag.len();
            zigzag[n - 1] = zigzag[0];
        }

        // Repeats reverse the already-zigzagged stitches
        let mut repeated = Vec::with_capacity(zigzag.len() * self.repeats());
        for i in 0..self.repeats() {
            if i > 0 && !zigzag.is_empty() {
                // Skip the first stitch of subsequent passes to avoid a
                // duplicate at the junction
                if i % 2 == 1 {
                    repeated.extend(zigzag.iter().rev().skip(1));
                } else {
                    repeated.extend(zigzag.iter().skip(1));
                }
            } else {
                repeated.extend(zigzag.iter());
            }
        }
        Ok(repeated)
    }

    /// `Stroke.running_stitch`: running stitch with repeats.
    fn running_stitch(&self, path: &[Point]) -> Result<Vec<Point>> {
        let stitches = running_stitch(
            path,
            &self.running_stitch_length(),
            self.running_stitch_tolerance(),
            self.enable_random_stitch_length(),
            self.random_stitch_length_jitter(),
            self.random_seed(),
        )?;
        let repeats = self.repeats();
        let mut repeated = Vec::with_capacity(stitches.len() * repeats);
        // go back and forth along the path as specified by repeats
        for i in 0..repeats {
            if i % 2 == 1 {
                repeated.extend(stitches.iter().rev());
            } else {
                repeated.extend(stitches.iter());
            }
        }
        Ok(repeated)
    }

    /// `Stroke.apply_max_stitch_length` (manual stitch).
    pub fn apply_max_stitch_length(path: &[Point], max_stitch_length: f64) -> Vec<Point> {
        let Some(&first) = path.first() else {
            return Vec::new();
        };
        let mut out = vec![first];
        for w in path.windows(2) {
            let dist = w[0].distance(w[1]);
            if dist > max_stitch_length {
                let num_subsections = (dist / max_stitch_length).ceil();
                let n = num_subsections as u64;
                for i in 1..=n {
                    out.push(line_interpolate_normalized(w, i as f64 / num_subsections));
                }
            }
            out.push(w[1]);
        }
        out
    }

    pub fn do_bean_repeats(&self, stitches: Vec<Point>) -> Vec<Point> {
        let repeats = self.bean_stitch_repeats();
        if repeats.iter().any(|&r| r != 0) {
            bean_stitch(&stitches, &repeats)
        } else {
            stitches
        }
    }

    fn ripple_stitch(&self) -> Result<Vec<StitchGroup>> {
        let mut groups = Vec::new();
        for stitches in ripple_stitch(self)? {
            groups.push(self.group(self.do_bean_repeats(stitches), Tags::RIPPLE_STITCH, self.lock_stitches()));
        }
        Ok(groups)
    }

    pub fn to_stitch_groups(&self) -> Result<Vec<StitchGroup>> {
        let method = self.stroke_method();
        if method == RIPPLE_STITCH {
            return self.ripple_stitch();
        }
        let mut groups = Vec::new();
        let is_closed = if method == ZIGZAG_STITCH { self.is_closed_unclipped()? } else { false };
        for path in self.paths()? {
            let group = if method == MANUAL_STITCH {
                let path = match self.max_stitch_length() {
                    Some(max) => Self::apply_max_stitch_length(&path, max),
                    None => path,
                };
                // manual stitch disables lock stitches unless they force them
                let lock_stitches = if self.el.force_lock_stitches() { self.lock_stitches() } else { (None, None) };
                self.group(self.do_bean_repeats(path), Tags::MANUAL_STITCH, lock_stitches)
            } else if method == ZIGZAG_STITCH {
                let stitches = self.simple_satin(&path, is_closed)?;
                self.group(self.do_bean_repeats(stitches), Tags::SIMPLE_SATIN, self.lock_stitches())
            } else {
                let stitches = self.running_stitch(&path)?;
                self.group(self.do_bean_repeats(stitches), Tags::RUNNING_STITCH, self.lock_stitches())
            };
            if !group.is_empty() {
                groups.push(group);
            }
        }
        Ok(groups)
    }

    /// `Stroke.validation_warnings` (without the positions).
    pub fn validation_warnings(&self) -> Vec<StrokeWarning> {
        let mut warnings = Vec::new();
        if self.el.get_boolean_param("satin_column", false) && self.el.stroke_width() <= self.el.satin_threshold() {
            warnings.push(StrokeWarning::TooNarrowSatin);
        }
        // (the Python compares `stroke_method == 1`, which never holds for
        // the string-valued parameter, so this warning is never produced there)
        if self.stroke_method() == RIPPLE_STITCH && self.el.obj.markers.iter().filter(|m| m.kind == "guide-line" && m.has_stroke).count() > 1 {
            warnings.push(StrokeWarning::MultipleGuideLines);
        }
        warnings
    }
}

// ---- entry points used by `elements/mod.rs` ----

pub fn shape(el: &Element) -> Result<Option<Geometry>> {
    Ok(Some(Stroke::new(el).shape()?))
}

pub fn first_stitch(el: &Element) -> Result<Option<Point>> {
    Stroke::new(el).first_stitch()
}

pub fn uses_previous_stitch(_el: &Element) -> bool {
    false
}

pub fn uses_next_element(_el: &Element) -> bool {
    false
}

pub fn to_stitch_groups(el: &Element, _last: Option<&StitchGroup>, _next: Option<&Element>) -> Result<Vec<StitchGroup>> {
    Stroke::new(el).to_stitch_groups()
}
