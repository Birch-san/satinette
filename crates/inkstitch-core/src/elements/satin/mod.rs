//! Satin columns: port of Ink/Stitch v3.3.0 `lib/elements/satin_column.py`
//! (GPL-3.0-or-later, © Ink/Stitch authors).
//!
//! A satin column is either two rails with optional rungs (one SVG path with
//! several subpaths) or a single stroked subpath that is converted to rails
//! and rungs on the fly ([`stroke_to_satin`]).
//!
//! Notes on the port:
//!
//! * Everything that is plain arithmetic in the Python (the point plotting
//!   loop, split stitches, short-stitch insets, linear referencing) is done
//!   on point lists with the same order of operations; GEOS is only called
//!   for the operations shapely delegates to it wholesale (offset curves,
//!   intersections, `nearest_points`, `set_precision`).
//! * The stitch tags `edge`, `left`, `e_stitch`, `s_stitch`, `peak_stitch`,
//!   `peak_a`, `peak_b` and `zigzag_split_stitch` have no bit in
//!   [`Tags`]; they do not influence the stitch plan. The zig-zag peaks that
//!   the contour underlay needs are tracked separately.
//! * The satin *editing* tools (`split`, `reverse`, …) are not part of
//!   stitch generation; auto-satin ports the ones it needs
//!   (`stitches::auto_satin`), from what [`geometry`] gives it.

pub(crate) mod linref;
pub mod shape;
pub mod stroke_to_satin;

use super::{Element, ElementKind};
use crate::error::{Error, Result};
use crate::geom::{Point, PIXELS_PER_MM};
use crate::kernel::{self, Geom, Geometry, GeometryTypes};
use crate::params::ParamAccess;
use crate::plan::{Stitch, StitchGroup, Tags};
use crate::stitches::running_stitch::{
    even_running_stitch, split_segment_even_dist, split_segment_even_n, split_segment_random_phase, split_segment_stagger_phase,
};
use crate::utils::geometry::{cut_multiple, line_interpolate, line_interpolate_normalized, line_length, offset_points, point_segment_distance};
use crate::utils::prng;
use linref::IndexedLine;
use std::cell::OnceCell;
use stroke_to_satin::{convert_path_to_satin, set_first_node, JoinArgs};

type Pair = (Point, Point);

const NOT_STITCHABLE: &str = "Not stitchable satin column: a satin column can be built from a single stroke or consists of two rails and optional rungs. \
                              This satin column has a different setup.";

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum SatinMethod {
    SatinColumn,
    EStitch,
    SStitch,
    Zigzag,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum SplitMethod {
    Default,
    Simple,
    Staggered,
}

/// Every `@param` of `SatinColumn`, read once.
#[derive(Clone, Debug)]
struct Params {
    satin_method: SatinMethod,
    random_width_decrease: (f64, f64),
    random_width_increase: (f64, f64),
    /// Ours (`satin_long_and_short`): the width decrease and increase alternate
    /// stitch by stitch (long, short, long…) instead of being random.
    long_and_short: bool,
    random_zigzag_spacing: f64,
    split_method: SplitMethod,
    max_stitch_length: Option<f64>,
    random_split_jitter: f64,
    random_split_phase: bool,
    min_random_split_length: Option<f64>,
    split_staggers: f64,
    short_stitch_inset: Vec<f64>,
    short_stitch_distance: f64,
    zigzag_spacing: f64,
    pull_compensation_percent: (f64, f64),
    pull_compensation_px: (f64, f64),
    push_compensation_px: (f64, f64),
    reverse_rails: String,
    swap_rails: bool,
    /// Ours (`_satin_part`, set by `prepare`): sew only the underlay, or only
    /// the top stitches (optionally from the other end).
    part: SatinPart,
    running_stitch_length: f64,
    running_stitch_tolerance: f64,
    running_stitch_position: f64,
    start_at_nearest_point: bool,
    end_at_nearest_point: bool,
    /// Ours ([`SATIN_RING_START_HERE`]): a closed satin that starts at a
    /// point begins its stitches there (both rails rolled round to it).
    ring_start_here: bool,
    contour_underlay: bool,
    contour_underlay_stitch_length: f64,
    contour_underlay_stitch_tolerance: f64,
    contour_underlay_inset_px: (f64, f64),
    contour_underlay_inset_percent: (f64, f64),
    center_walk_underlay: bool,
    center_walk_underlay_stitch_length: f64,
    center_walk_underlay_repeats: i64,
    center_walk_underlay_position: f64,
    zigzag_underlay: bool,
    zigzag_underlay_spacing: f64,
    zigzag_underlay_inset_px: (f64, f64),
    zigzag_underlay_inset_percent: (f64, f64),
    zigzag_underlay_max_stitch_length: Option<f64>,
    random_seed: String,
    min_stitch_len: f64,
    min_jump_stitch_len: f64,
}

fn nonzero(v: Option<f64>) -> Option<f64> {
    v.filter(|&x| x != 0.0)
}

impl Params {
    fn read(el: &Element) -> Params {
        let satin_method = match el.get_str_param("satin_method", "satin_column") {
            "e_stitch" => SatinMethod::EStitch,
            "s_stitch" => SatinMethod::SStitch,
            "zigzag" => SatinMethod::Zigzag,
            _ => SatinMethod::SatinColumn,
        };
        let split_method = match el.get_str_param("split_method", "default") {
            "simple" => SplitMethod::Simple,
            "staggered" => SplitMethod::Staggered,
            _ => SplitMethod::Default,
        };
        let div100 = |(a, b): (f64, f64)| (a / 100.0, b / 100.0);
        let max_stitch_length = nonzero(el.get_float_param("max_stitch_length_mm", None));
        // The Python passes the (pixel) maximum as the default of an `_mm`
        // parameter, so the default is scaled once more; `min()` hides it.
        let min_random_split_length =
            max_stitch_length.map(|max| max.min(el.get_float_param("min_random_split_length_mm", None).unwrap_or(max * PIXELS_PER_MM)));
        let contour_underlay_inset_px = el.get_split_mm_param_as_px("contour_underlay_inset_mm", (0.4, 0.4));
        let contour_underlay_inset_percent = el.get_split_float_param("contour_underlay_inset_percent", (0.0, 0.0));
        let zigzag_inset_default = (contour_underlay_inset_px.0 * 0.5 / PIXELS_PER_MM, contour_underlay_inset_px.1 * 0.5 / PIXELS_PER_MM);
        let random_seed = match el.get_param("random_seed") {
            Some(seed) => seed.to_string(),
            None => el.id().to_string(),
        };
        Params {
            satin_method,
            random_width_decrease: div100(el.get_split_float_param("random_width_decrease_percent", (0.0, 0.0))),
            random_width_increase: div100(el.get_split_float_param("random_width_increase_percent", (0.0, 0.0))),
            long_and_short: el.get_boolean_param(SATIN_LONG_AND_SHORT, false),
            random_zigzag_spacing: el.float_param("random_zigzag_spacing_percent", 0.0).max(0.0) / 100.0,
            split_method,
            max_stitch_length,
            random_split_jitter: el.float_param("random_split_jitter_percent", 0.0).max(0.0).min(100.0) / 100.0,
            random_split_phase: el.get_boolean_param("random_split_phase", false),
            min_random_split_length,
            split_staggers: el.float_param("split_staggers", 4.0),
            short_stitch_inset: el.get_multiple_float_param("short_stitch_inset", "15").into_iter().map(|v| (v / 100.0).min(0.5)).collect(),
            short_stitch_distance: el.float_param("short_stitch_distance_mm", 0.25),
            zigzag_spacing: el.float_param("zigzag_spacing_mm", 0.4).max(0.01),
            pull_compensation_percent: el.get_split_float_param("pull_compensation_percent", (0.0, 0.0)),
            pull_compensation_px: el.get_split_mm_param_as_px("pull_compensation_mm", (0.0, 0.0)),
            push_compensation_px: el.get_split_mm_param_as_px("push_compensation_mm", (0.0, 0.0)),
            reverse_rails: el.get_str_param("reverse_rails", "automatic").to_string(),
            swap_rails: el.get_boolean_param("swap_satin_rails", false),
            part: SatinPart::of(el.get_str_param(SATIN_PART, "")),
            running_stitch_length: el.float_param("running_stitch_length_mm", 2.5).max(0.01),
            running_stitch_tolerance: el.float_param("running_stitch_tolerance_mm", 0.2).max(0.01),
            running_stitch_position: el.float_param("running_stitch_position", 50.0).max(0.0).min(100.0),
            start_at_nearest_point: el.get_boolean_param("start_at_nearest_point", true),
            end_at_nearest_point: el.get_boolean_param("end_at_nearest_point", true),
            ring_start_here: el.get_boolean_param(SATIN_RING_START_HERE, false),
            contour_underlay: el.get_boolean_param("contour_underlay", false),
            contour_underlay_stitch_length: el.float_param("contour_underlay_stitch_length_mm", 3.0).max(0.01),
            contour_underlay_stitch_tolerance: el.float_param("contour_underlay_stitch_tolerance_mm", 0.2).max(0.01 * PIXELS_PER_MM),
            contour_underlay_inset_px,
            contour_underlay_inset_percent,
            center_walk_underlay: el.get_boolean_param("center_walk_underlay", false),
            center_walk_underlay_stitch_length: el.float_param("center_walk_underlay_stitch_length_mm", 3.0).max(0.01),
            center_walk_underlay_repeats: el.int_param("center_walk_underlay_repeats", 2).max(1),
            center_walk_underlay_position: el.float_param("center_walk_underlay_position", 50.0).max(0.0).min(100.0),
            zigzag_underlay: el.get_boolean_param("zigzag_underlay", false),
            zigzag_underlay_spacing: el.float_param("zigzag_underlay_spacing_mm", 3.0).max(0.01),
            zigzag_underlay_inset_px: el.get_split_mm_param_as_px("zigzag_underlay_inset_mm", zigzag_inset_default),
            zigzag_underlay_inset_percent: el
                .get_split_float_param("zigzag_underlay_inset_percent", (contour_underlay_inset_percent.0 * 0.5, contour_underlay_inset_percent.1 * 0.5)),
            zigzag_underlay_max_stitch_length: nonzero(el.get_float_param("zigzag_underlay_max_stitch_length_mm", None)),
            random_seed,
            min_stitch_len: nonzero(el.min_stitch_length()).unwrap_or(el.metadata.min_stitch_len_mm * PIXELS_PER_MM),
            min_jump_stitch_len: nonzero(el.min_jump_stitch_length()).unwrap_or(el.metadata.collapse_len_mm * PIXELS_PER_MM),
        }
    }

    /// The underlay switched off when only the top stitches are sewn.
    fn for_part(mut self) -> Params {
        if matches!(self.part, SatinPart::Top | SatinPart::TopReversed) {
            self.center_walk_underlay = false;
            self.contour_underlay = false;
            self.zigzag_underlay = false;
        }
        self
    }

    fn center_walk_is_odd(&self) -> bool {
        self.center_walk_underlay && self.center_walk_underlay_repeats % 2 == 1
    }
}

// ---------------------------------------------------------------------------
// rails and rungs

/// `filtered_subpaths`, `rail_indices`, `rails`, `_get_rails_to_reverse` and
/// `line_string_rails`.
struct Rails {
    /// A filled shape split into two rails ([`shape`]), not drawn rails.
    shape: bool,
    filtered_subpaths: Vec<Vec<Point>>,
    rail_indices: Vec<usize>,
    rails_to_reverse: (bool, bool),
    /// `line_string_rails`: precision-reduced, direction-fixed. Empty when a
    /// rail collapsed.
    line_string_rails: Vec<Vec<Point>>,
}

fn join_style_args(el: &Element) -> JoinArgs {
    let style = |name: &str| el.get_param(name).filter(|v| !matches!(*v, "none" | "None"));
    JoinArgs::from_style(style("svg:stroke-linejoin"), style("svg:stroke-miterlimit"))
}

/// The stroke's `stroke-linecap`. Only the Affinity bridge supplies it: the
/// SVG reader leaves it out, as Ink/Stitch ignores it.
fn line_cap(el: &Element) -> stroke_to_satin::LineCap {
    stroke_to_satin::LineCap::from_style(el.get_param("svg:stroke-linecap"))
}

fn filtered_subpaths(el: &Element) -> Result<Vec<Vec<Point>>> {
    let mut paths: Vec<Vec<Point>> = el.paths().into_iter().filter(|p| p.len() > 1).collect();
    if paths.len() == 1 {
        let centre = paths[0].clone();
        let style_args = join_style_args(el);
        // Ink/Stitch: `isinstance(self.node.get_path()[-1], inkex.paths.ZoneClose)`, true only for an absolute `Z`
        let is_closed_path = el.obj.path.last().is_some_and(|sp| sp.closed_absolute);
        if is_closed_path {
            if let Some(rolled) = set_first_node(&paths[0], el.stroke_width())? {
                paths[0] = rolled;
            }
        }
        if let Some((mut rails, mut rungs)) = convert_path_to_satin(&paths[0], el.stroke_width(), style_args, true)? {
            if let Some(profile) = &el.obj.stroke_pressure {
                stroke_to_satin::apply_pressure(&centre, profile, el.stroke_width(), &mut rails, &mut rungs)?;
            }
            // a closed line has no ends to cap
            if !is_closed_path && centre[0] != centre[centre.len() - 1] {
                stroke_to_satin::apply_caps(&centre, line_cap(el), &mut rails, &mut rungs)?;
            }
            let [left, right] = rails;
            paths = vec![left, right];
            paths.extend(rungs);
        }
    }
    Ok(paths)
}

fn bbox(points: &[Point]) -> (f64, f64, f64, f64) {
    let mut b = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in points {
        b.0 = b.0.min(p.x);
        b.1 = b.1.min(p.y);
        b.2 = b.2.max(p.x);
        b.3 = b.3.max(p.y);
    }
    b
}

fn bbox_disjoint(a: &(f64, f64, f64, f64), b: &(f64, f64, f64, f64)) -> bool {
    a.2 < b.0 || b.2 < a.0 || a.3 < b.1 || b.3 < a.1
}

/// Figure out which subpaths are the rails: rungs are the paths that
/// intersect exactly two other paths, rails are everything else.
fn rail_indices(paths: &[Vec<Point>]) -> Result<Vec<usize>> {
    let num_paths = paths.len();
    if num_paths <= 2 {
        // old-style satin column with no rungs
        return Ok((0..num_paths).collect());
    }

    let geoms = paths.iter().map(|p| kernel::line_string(p)).collect::<kernel::GResult<Vec<_>>>()?;
    let boxes: Vec<_> = paths.iter().map(|p| bbox(p)).collect();
    let mut intersection_counts = vec![0usize; num_paths];
    for i in 0..num_paths {
        for j in (i + 1)..num_paths {
            // (disjoint envelopes are GEOS' own first test)
            if !bbox_disjoint(&boxes[i], &boxes[j]) && geoms[i].intersects(&geoms[j])? {
                intersection_counts[i] += 1;
                intersection_counts[j] += 1;
            }
        }
    }
    let lengths: Vec<f64> = paths.iter().map(|p| line_length(p)).collect();

    // Three subpaths are satins with exactly one rung, whose rails have
    // exactly one intersection.
    let possible_rails: Vec<usize> = if num_paths == 3 {
        (0..num_paths).filter(|&i| intersection_counts[i] == 1 && lengths[i] > 0.1).collect()
    } else {
        (0..num_paths).filter(|&i| intersection_counts[i] > 2 && lengths[i] > 0.1).collect()
    };

    if possible_rails.len() == 2 {
        Ok(possible_rails)
    } else {
        // Ambiguous (e.g. a "#" with two rungs) or not a ladder at all:
        // guess that the rails are the longest paths.
        let mut indices: Vec<usize> = (0..num_paths).collect();
        // Python: sorted(..., key=length, reverse=True) keeps equal elements in order
        indices.sort_by(|&a, &b| lengths[b].total_cmp(&lengths[a]));
        indices.truncate(2);
        Ok(indices)
    }
}

/// `_get_rails_to_reverse`.
/// Ours: which part of a satin to sew (`prepare` splits lettering into an
/// underlay pass and a top pass sewn back the other way).
pub const SATIN_PART: &str = "_satin_part";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SatinPart {
    Whole,
    /// Only the underlay, with a centre walk in place of the top stitches,
    /// starting and ending where the whole satin would.
    Underlay,
    /// Only the top stitches.
    Top,
    /// Only the top stitches, from the far end.
    TopReversed,
}

impl SatinPart {
    fn of(v: &str) -> SatinPart {
        match v {
            "underlay" => SatinPart::Underlay,
            "top" => SatinPart::Top,
            "top_reversed" => SatinPart::TopReversed,
            _ => SatinPart::Whole,
        }
    }
}

fn rails_to_reverse(choice: &str, rails: &[Vec<Point>]) -> (bool, bool) {
    match choice {
        "first" => (true, false),
        "second" => (false, true),
        "both" => (true, true),
        "automatic" => {
            if rails.len() == 2 {
                // Sample ten points along the rails and compare the distance
                // between corresponding points with and without one rail
                // reversed.
                let mut lengths = 0.0;
                let mut lengths_reverse = 0.0;
                for i in 0..10 {
                    let distance = i as f64 / 10.0;
                    let point0 = line_interpolate_normalized(&rails[0], distance);
                    let point1 = line_interpolate_normalized(&rails[1], distance);
                    let point1_reverse = line_interpolate_normalized(&rails[1], 1.0 - distance);
                    lengths += point0.distance(point1);
                    lengths_reverse += point0.distance(point1_reverse);
                }
                if lengths > lengths_reverse {
                    return (false, true);
                }
            }
            (false, false)
        }
        _ => (false, false),
    }
}

/// `set_precision(LineString(points), 0.00001)`; empty when it collapses.
fn set_precision(points: &[Point]) -> Result<Vec<Point>> {
    if points.len() < 2 {
        return Ok(Vec::new());
    }
    let reduced = kernel::line_string(points)?.set_precision(0.00001, geos::Precision::ValidOutput)?;
    if reduced.is_empty()? || reduced.geometry_type()? != GeometryTypes::LineString {
        return Ok(Vec::new());
    }
    Ok(kernel::coords(&reduced)?)
}

impl Rails {
    fn new(el: &Element, p: &Params) -> Result<Rails> {
        let shape = el.kind == ElementKind::ShapeSatin;
        let (filtered_subpaths, rail_indices) = if shape {
            let rails = shape_rails(el);
            let indices = (0..rails.len()).collect();
            (rails, indices)
        } else {
            let paths = filtered_subpaths(el)?;
            let indices = rail_indices(&paths)?;
            (paths, indices)
        };
        let mut rails: Vec<Vec<Point>> =
            filtered_subpaths.iter().enumerate().filter(|(i, _)| rail_indices.contains(i)).map(|(_, path)| path.clone()).collect();
        if rails.len() == 2 && p.swap_rails {
            rails.swap(0, 1);
        }

        let rails_to_reverse = rails_to_reverse(&p.reverse_rails, &rails);
        // sewn from the other end: both rails the other way round
        let rails_to_reverse = if p.part == SatinPart::TopReversed { (!rails_to_reverse.0, !rails_to_reverse.1) } else { rails_to_reverse };

        let mut line_string_rails = rails.iter().map(|rail| set_precision(rail)).collect::<Result<Vec<_>>>()?;
        for (i, reverse) in [rails_to_reverse.0, rails_to_reverse.1].into_iter().enumerate() {
            if reverse {
                if let Some(rail) = line_string_rails.get_mut(i) {
                    rail.reverse();
                }
            }
        }
        // if one of the rails has no nodes, there are no rails
        if line_string_rails.iter().any(Vec::is_empty) {
            line_string_rails.clear();
        }

        Ok(Rails { shape, filtered_subpaths, rail_indices, rails_to_reverse, line_string_rails })
    }

    /// `rungs`: the rungs as point lists. Without rungs this is an old-style
    /// satin column whose rail nodes, taken in pairs, act as rungs.
    fn rungs(&self, el: &Element) -> Vec<Vec<Point>> {
        // our data rungs ([`shape`]): added to drawn rungs, replacing synthesized ones
        let data = shape::rung_lines(&self.line_string_rails, &shape::data_rungs(el.obj));
        if self.shape || (self.filtered_subpaths.len() == 2 && !data.is_empty()) {
            return data;
        }
        let mut drawn = self.drawn_rungs(el);
        drawn.extend(data);
        drawn
    }

    /// The rungs Ink/Stitch itself uses: drawn ones, or synthesized from the rail nodes.
    fn drawn_rungs(&self, el: &Element) -> Vec<Vec<Point>> {
        if self.filtered_subpaths.len() == 2 {
            self.synthesize_rungs(el)
        } else {
            self.filtered_subpaths.iter().enumerate().filter(|(i, _)| !self.rail_indices.contains(i)).map(|(_, path)| path.clone()).collect()
        }
    }

    fn synthesize_rungs(&self, el: &Element) -> Vec<Vec<Point>> {
        // The flattened rails contain additional nodes; use the original ones.
        let rails: Vec<Vec<Point>> =
            el.obj.path.iter().map(|sp| sp.nodes.iter().map(|n| n[1]).collect::<Vec<Point>>()).filter(|pts| pts.len() > 1).collect();
        if rails.len() != 2 {
            return Vec::new();
        }

        let equal_length = rails[0].len() == rails[1].len();
        let to_reverse = [self.rails_to_reverse.0, self.rails_to_reverse.1];
        let mut rung_endpoints: Vec<Vec<Point>> = Vec::with_capacity(2);
        for (i, points) in rails.iter().enumerate() {
            let mut points = points.clone();
            if to_reverse[i] {
                points.reverse();
            }
            let points = if points.len() > 2 || !equal_length {
                // Don't bother putting rungs at the start and end.
                points[1..points.len() - 1].to_vec()
            } else {
                // But do include one near the start if we wouldn't add one otherwise.
                vec![line_interpolate(&points, 0.2)]
            };
            rung_endpoints.push(points);
        }

        rung_endpoints[0]
            .iter()
            .zip(&rung_endpoints[1])
            // make it a bit bigger so that it definitely intersects
            .map(|(&start, &end)| linref::scale(&[start, end], 1.1, None))
            .collect()
    }
}

/// Rails of a shape satin: its outline split at the two ends.
fn shape_rails(el: &Element) -> Vec<Vec<Point>> {
    let Some(ring) = shape::Ring::of_object(el.obj) else {
        return Vec::new();
    };
    let (ends, _) = shape::ends_of(el.obj, &ring);
    shape::rails_from_ends(&ring, &ends).into_iter().filter(|r| r.len() >= 2).collect()
}

// ---------------------------------------------------------------------------
// push compensation

/// `_extend_line`: extend the first (or last) segment of the line by `value`
/// (negative values lengthen).
fn extend_line(line: &[Point], value: f64, at_end: bool) -> Vec<Point> {
    if line.len() < 2 {
        return line.to_vec();
    }
    let mut coords = line.to_vec();
    if at_end {
        coords.reverse();
    }
    let line_length = coords[0].distance(coords[1]);
    let target_length = line_length - value;
    let scale_factor = target_length / line_length;
    let first = linref::scale(&[coords[0], coords[1]], scale_factor, Some(coords[1]))[0];
    coords.insert(0, first);
    if at_end {
        coords.reverse();
    }
    coords
}

/// `_apply_push_comp`: shorten (or, for negative values, lengthen) a line at
/// its start and end.
fn apply_push_comp(line: &[Point], start: f64, end: f64) -> Vec<Point> {
    let mut line = line.to_vec();
    let (mut start, mut end) = (start, end);
    if start < 0.0 {
        line = extend_line(&line, start, false);
        start = 0.0;
    }
    if end < 0.0 {
        line = extend_line(&line, end, true);
        end = 0.0;
    }
    if start == 0.0 && end == 0.0 {
        return line;
    }
    if end == 0.0 {
        end = 0.00000001;
    }
    if start + end >= line_length(&line) - 0.5 {
        return line;
    }
    linref::substring(&line, start, -end)
}

// ---------------------------------------------------------------------------
// point plotting

/// `SatinProcessor`: offsets each plotted pair and supplies the randomised
/// width and spacing.
struct SatinProcessor<'p> {
    use_random: bool,
    offset_px: (f64, f64),
    offset_proportional: (f64, f64),
    random_zigzag_spacing: f64,
    seed: String,
    offset_proportional_min: (f64, f64),
    offset_range: (f64, f64),
    cycle: u64,
    long_and_short: bool,
    /// Pairs plotted so far (for long and short).
    pairs: u64,
    _p: &'p Params,
}

impl<'p> SatinProcessor<'p> {
    fn new(p: &'p Params, offset_px: (f64, f64), offset_proportional: (f64, f64), use_random: bool) -> Self {
        SatinProcessor {
            use_random,
            offset_px,
            offset_proportional,
            random_zigzag_spacing: p.random_zigzag_spacing,
            seed: if use_random { format!("{}/satin-points", p.random_seed) } else { String::new() },
            offset_proportional_min: (offset_proportional.0 - p.random_width_decrease.0, offset_proportional.1 - p.random_width_decrease.1),
            offset_range: (p.random_width_increase.0 + p.random_width_decrease.0, p.random_width_increase.1 + p.random_width_decrease.1),
            cycle: 0,
            long_and_short: p.long_and_short,
            pairs: 0,
            _p: p,
        }
    }

    fn roll(&self) -> [f64; 8] {
        prng::uniform_floats(&prng::join_seed(&self.seed, self.cycle))
    }

    fn process_points(&mut self, pos0: Point, pos1: Point) -> Pair {
        let offset_prop = if self.use_random {
            // With a zero range the roll is multiplied by zero: skip the hash.
            let prop = if self.offset_range == (0.0, 0.0) {
                self.offset_proportional_min
            } else if self.long_and_short {
                // long, short, long…: the full range or none of it
                let full = if self.pairs % 2 == 0 { 1.0 } else { 0.0 };
                (self.offset_proportional_min.0 + full * self.offset_range.0, self.offset_proportional_min.1 + full * self.offset_range.1)
            } else {
                let roll = self.roll();
                (self.offset_proportional_min.0 + roll[0] * self.offset_range.0, self.offset_proportional_min.1 + roll[1] * self.offset_range.1)
            };
            self.cycle += 1;
            self.pairs += 1;
            prop
        } else {
            self.offset_proportional
        };
        offset_points(pos0, pos1, self.offset_px, offset_prop)
    }

    fn get_stitch_spacing_multiple(&mut self) -> f64 {
        if self.use_random {
            let multiple = if self.random_zigzag_spacing == 0.0 {
                1.0
            } else {
                let roll = self.roll();
                (1.0 + ((roll[0] - 0.5) * 2.0) * self.random_zigzag_spacing).max(0.01)
            };
            self.cycle += 1;
            multiple
        } else {
            1.0
        }
    }
}

/// `_stitch_distance`: the distance from one stitch to the next.
#[inline]
fn stitch_distance(pos0: Point, pos1: Point, previous_pos0: Point, previous_pos1: Point) -> f64 {
    let previous_stitch = previous_pos1 - previous_pos0;
    if previous_stitch.length() < 0.01 {
        point_segment_distance(previous_pos0, pos0, pos1)
    } else {
        // Measure the distance at a right angle to the previous stitch, at
        // the start and end of the stitch, and pick the biggest.
        let normal = previous_stitch.unit_py().rotate_left();
        let d0 = pos0 - previous_pos0;
        let d1 = pos1 - previous_pos1;
        d0.dot(normal).abs().max(d1.dot(normal).abs())
    }
}

// ---------------------------------------------------------------------------

/// A satin column ready to be stitched.
struct Satin<'a, 'e> {
    el: &'a Element<'e>,
    p: Params,
    /// `line_string_rails`
    rails: Vec<Vec<Point>>,
    /// `flattened_sections`
    sections: Vec<(IndexedLine, IndexedLine)>,
    /// The rungs the sections were cut at.
    rungs: Vec<Vec<Point>>,
    plain_pairs: OnceCell<Vec<Pair>>,
    compensated_pairs: OnceCell<Vec<Pair>>,
    offset_center_line: OnceCell<Vec<Point>>,
}

fn stitches_from(points: &[Point], tags: Tags) -> Vec<Stitch> {
    points.iter().map(|&p| Stitch::tagged(p, tags)).collect()
}

fn add_tags(stitches: &mut [Stitch], tags: Tags) {
    for s in stitches {
        s.tags.add(tags);
    }
}

const UNDERLAY: Tags = Tags(Tags::SATIN_COLUMN.0 | Tags::SATIN_COLUMN_UNDERLAY.0);

impl<'a, 'e> Satin<'a, 'e> {
    fn new(el: &'a Element<'e>) -> Result<Self> {
        let p = Params::read(el).for_part();
        let rails = Rails::new(el, &p)?;
        if rails.line_string_rails.len() != 2 {
            return Err(el.fatal(NOT_STITCHABLE));
        }
        let rungs = rails.rungs(el);
        let sections = flattened_sections(&rails.line_string_rails, &rungs, p.push_compensation_px)?;
        Ok(Satin {
            el,
            p,
            rails: rails.line_string_rails,
            sections,
            rungs,
            plain_pairs: OnceCell::new(),
            compensated_pairs: OnceCell::new(),
            offset_center_line: OnceCell::new(),
        })
    }

    fn err(&self) -> Error {
        self.el.fatal(NOT_STITCHABLE)
    }

    /// Ours: both rails are rings.
    fn is_closed(&self) -> bool {
        self.rails.len() == 2 && self.rails.iter().all(|r| r.len() > 3 && r[0].distance(r[r.len() - 1]) < 0.01)
    }

    /// Ours ([`SATIN_RING_START_HERE`]): this closed satin with both rails
    /// rolled round to begin at the stitch nearest to where it is to start,
    /// so it is sewn from there and not reached by a run along its centre
    /// line that the satin then covers. `None` when there is nothing to roll.
    fn rolled_to_start(&self, last_stitch_group: Option<&StitchGroup>) -> Result<Option<Satin<'a, 'e>>> {
        if !self.p.ring_start_here || self.p.part != SatinPart::Whole || !self.is_closed() {
            return Ok(None);
        }
        let Some(start_point) = self.start_point(last_stitch_group)? else {
            return Ok(None);
        };
        let (a, b) = self.find_cut_points(start_point)?;
        let roll = |rail: &[Point], at: Point| {
            let d = linref::project(rail, at);
            let length = line_length(rail);
            // already there
            if d < 0.01 || d > length - 0.01 {
                None
            } else {
                Some(crate::utils::geometry::roll_linear_ring(rail, d, false))
            }
        };
        let (Some(rail0), Some(rail1)) = (roll(&self.rails[0], a), roll(&self.rails[1], b)) else {
            return Ok(None);
        };
        let rails = vec![rail0, rail1];
        let sections = flattened_sections(&rails, &self.rungs, self.p.push_compensation_px)?;
        if sections.is_empty() {
            return Ok(None);
        }
        Ok(Some(Satin {
            el: self.el,
            p: self.p.clone(),
            rails,
            sections,
            rungs: self.rungs.clone(),
            plain_pairs: OnceCell::new(),
            compensated_pairs: OnceCell::new(),
            offset_center_line: OnceCell::new(),
        }))
    }

    /// `plot_points_on_rails`: take a section from each rail in turn, and
    /// plot out an equal number of points on both rails.
    fn plot_points_on_rails(&self, spacing: f64, offset_px: (f64, f64), offset_proportional: (f64, f64), use_random: bool) -> Vec<Pair> {
        let mut processor = SatinProcessor::new(&self.p, offset_px, offset_proportional, use_random);
        let mut pairs: Vec<Pair> = Vec::new();
        let Some((first0, first1)) = self.sections.first() else {
            return pairs;
        };
        let (Some(&start0), Some(&start1)) = (first0.points.first(), first1.points.first()) else {
            return pairs;
        };
        let mut old_pos0 = start0;
        let mut old_pos1 = start1;
        pairs.push(processor.process_points(old_pos0, old_pos1));

        for (path0, path1) in &self.sections {
            let (Some(&section_start0), Some(&section_start1)) = (path0.points.first(), path1.points.first()) else {
                continue;
            };

            // Base the number of stitches in each section on the _longer_ of
            // the two sections.
            let num_points = path0.length().max(path1.length()).max(0.01) / spacing;

            // Section stitch spacing and the cursor are expressed as a fraction
            // of the total length of the path.
            let section_stitch_spacing = 1.0 / num_points;

            // current_spacing, however, is in pixels.
            let mut spacing_multiple = processor.get_stitch_spacing_multiple();
            let mut current_spacing = spacing * spacing_multiple;

            // In all sections after the first, we need to figure out how far to
            // travel before placing the first stitch.
            let distance = stitch_distance(section_start0, section_start1, old_pos0, old_pos1);
            let mut to_travel = (1.0 - (distance / spacing).min(1.0)) * section_stitch_spacing * spacing_multiple;

            let mut cursor = 0.0;
            let mut iterations = 0u32;
            while cursor + to_travel <= 1.0 {
                iterations += 1;
                let pos0 = path0.interpolate_normalized(cursor + to_travel);
                let pos1 = path1.interpolate_normalized(cursor + to_travel);

                // If the rails are coming together or spreading apart, the
                // stitches end up too close or too far; revise the guess (at
                // most twice) if the spacing is off by more than 5%.
                if iterations <= 2 {
                    let distance = stitch_distance(pos0, pos1, old_pos0, old_pos1);
                    if distance > 0.01 && ((current_spacing - distance) / current_spacing).abs() > 0.05 {
                        to_travel = (current_spacing / distance) * to_travel;
                        if iterations == 1 {
                            // Don't overshoot the end of this section on the first try.
                            to_travel = to_travel.min(1.0 - cursor);
                        }
                        continue;
                    }
                }

                cursor += to_travel;
                spacing_multiple = processor.get_stitch_spacing_multiple();
                to_travel = section_stitch_spacing * spacing_multiple;
                current_spacing = spacing * spacing_multiple;

                old_pos0 = pos0;
                old_pos1 = pos1;
                pairs.push(processor.process_points(pos0, pos1));
                iterations = 0;

                if !(to_travel > 0.0) {
                    // cannot advance (the Python would never return)
                    break;
                }
            }
        }

        // Add one last stitch at the end unless our previous stitch is already
        // really close to the end.
        if let Some((last0, last1)) = self.sections.last() {
            if let (Some(&end0), Some(&end1)) = (last0.points.last(), last1.points.last()) {
                if stitch_distance(end0, end1, old_pos0, old_pos1) > 0.1 * PIXELS_PER_MM {
                    pairs.push(processor.process_points(end0, end1));
                }
            }
        }

        pairs
    }

    /// `plot_points_on_rails(self.zigzag_spacing)`, as used by `find_cut_points`.
    fn plain_pairs(&self) -> &[Pair] {
        self.plain_pairs.get_or_init(|| self.plot_points_on_rails(self.p.zigzag_spacing, (0.0, 0.0), (0.0, 0.0), false))
    }

    fn pull_compensation_proportional(&self) -> (f64, f64) {
        (self.p.pull_compensation_percent.0 / 100.0, self.p.pull_compensation_percent.1 / 100.0)
    }

    /// The pull-compensated pairs at zig-zag spacing (`do_satin`,
    /// `compensated_shape`).
    fn compensated_pairs(&self) -> &[Pair] {
        self.compensated_pairs
            .get_or_init(|| self.plot_points_on_rails(self.p.zigzag_spacing, self.p.pull_compensation_px, self.pull_compensation_proportional(), true))
    }

    /// `compensated_shape`: both pull-compensated rails.
    fn compensated_shape(&self) -> Result<Geometry> {
        let pairs = self.compensated_pairs();
        if pairs.is_empty() {
            return Err(self.err());
        }
        let mut rail1: Vec<Point> = pairs.iter().map(|p| p.0).collect();
        let mut rail2: Vec<Point> = pairs.iter().map(|p| p.1).collect();
        if pairs.len() == 1 {
            // we need at least two points for line string creation
            rail1.push(rail1[0]);
            rail2.push(rail2[0]);
        }
        Ok(kernel::multi_line_string(&[rail1, rail2])?)
    }

    /// `find_cut_points`: the pair of points (one per rail) of the stitch
    /// nearest to `split_point`.
    fn find_cut_points(&self, split_point: Point) -> Result<Pair> {
        let pairs = self.plain_pairs();
        let mut best: Option<(f64, usize)> = None;
        for (i, pair) in pairs.iter().enumerate() {
            for (k, q) in [pair.0, pair.1].into_iter().enumerate() {
                let d = split_point.distance(q);
                if best.map_or(true, |(bd, _)| d < bd) {
                    best = Some((d, 2 * i + k));
                }
            }
        }
        let (_, index) = best.ok_or_else(|| self.err())?;
        Ok(pairs[index / 2])
    }

    /// `_get_center_line_stitches`.
    fn get_center_line_stitches(&self, position: f64, stitch_length: f64) -> Result<Vec<Point>> {
        let inset_prop = (-position / 100.0, -(100.0 - position) / 100.0);

        // Do it like contour underlay, but inset all the way to the center.
        let pairs = self.plot_points_on_rails(self.p.running_stitch_tolerance, (0.0, 0.0), inset_prop, false);
        let points: Vec<Point> = pairs.iter().map(|p| p.0).collect();
        let mut stitches = even_running_stitch(&points, &[stitch_length], self.p.running_stitch_tolerance)?;
        if stitches.len() == 1 {
            stitches.push(stitches[0]);
        }
        Ok(stitches)
    }

    fn offset_center_line(&self) -> Result<&[Point]> {
        if let Some(line) = self.offset_center_line.get() {
            return Ok(line);
        }
        let stitches = self.get_center_line_stitches(self.p.running_stitch_position, self.p.running_stitch_length)?;
        if stitches.len() < 2 {
            return Err(self.err());
        }
        Ok(self.offset_center_line.get_or_init(|| stitches))
    }

    // ---- connections -------------------------------------------------

    /// `add_running_stitches`: add points in the distance of running stitch length.
    fn add_running_stitches(&self, start_stitch: Point, end_stitch: &Stitch, stitches: &mut Vec<Stitch>) {
        if end_stitch.point().distance(start_stitch) > self.p.running_stitch_length {
            let split_points = split_segment_even_dist(start_stitch, end_stitch.point(), self.p.running_stitch_length, 0.0, None);
            stitches.extend(split_points.into_iter().map(Stitch::at));
            stitches.push(end_stitch.clone());
        }
    }

    /// `connect_and_add`.
    fn connect_and_add(&self, mut stitches: Vec<Stitch>, next: Vec<Stitch>) -> Vec<Stitch> {
        let Some(first) = next.first() else {
            return stitches;
        };
        if let Some(last) = stitches.last() {
            self.add_running_stitches(last.point(), first, &mut stitches);
        }
        stitches.extend(next);
        stitches
    }

    /// Distance along the connector (offset centre line) of the stitch
    /// nearest to `point`.
    fn connector_position(&self, connector: &[Point], connector_geom: &Geometry, point: Point) -> Result<f64> {
        let (a, b) = self.find_cut_points(point)?;
        let split_line = kernel::line_string(&[a, b])?;
        let nearest = kernel::nearest_points(&split_line, connector_geom)?.1;
        Ok(linref::project(connector, nearest))
    }

    /// `_connect_stitch_group_with_point`.
    fn connect_stitch_group_with_point(&self, first_stitch: Option<Point>, start_point: Point, end_point: Option<Point>) -> Result<Vec<Stitch>> {
        let start_group = vec![Stitch::at(start_point)];
        let connector = self.offset_center_line()?;
        let connector_geom = kernel::line_string(connector)?;

        let start = self.connector_position(connector, &connector_geom, end_point.unwrap_or(start_point))?;
        let end = if end_point.is_some() && !self.p.center_walk_is_odd() {
            line_length(connector)
        } else {
            let first = first_stitch.ok_or_else(|| self.err())?;
            self.connector_position(connector, &connector_geom, first)?
        };

        let start_path = linref::substring(connector, start, end);
        let mut group = self.connect_and_add(start_group, stitches_from(&start_path, Tags::NONE));
        add_tags(&mut group, UNDERLAY);
        Ok(group)
    }

    /// `_split_linestring_at_end_point`.
    fn split_linestring_at_end_point(&self, line: &[Point], end_point: Point) -> Result<(Vec<Point>, Vec<Point>)> {
        if line.len() < 2 {
            return Err(self.err());
        }
        let (a, b) = self.find_cut_points(end_point)?;
        let split_line = set_precision(&[a, b])?;
        if split_line.is_empty() {
            let start = line[0];
            return Ok(if start.distance(end_point) < 0.1 { (vec![start], line.to_vec()) } else { (line.to_vec(), vec![line[line.len() - 1]]) });
        }
        let split_point = kernel::nearest_points(&kernel::line_string(line)?, &kernel::line_string(&split_line)?)?.0;
        let project = linref::project(line, split_point);
        let start = linref::substring(line, 0.0, project);
        let end = linref::substring(line, project, line_length(line));
        Ok((start, end))
    }

    // ---- underlays ---------------------------------------------------

    /// `do_center_walk`: a running stitch down and back on the centre line.
    fn do_center_walk(&self, end_point: Option<Point>) -> Result<Vec<Vec<Stitch>>> {
        let tags = UNDERLAY | Tags::SATIN_CENTER_WALK;
        let stitches = self.get_center_line_stitches(self.p.center_walk_underlay_position, self.p.center_walk_underlay_stitch_length)?;
        let mut groups: Vec<Vec<Stitch>> = Vec::new();
        if let Some(end_point) = end_point {
            let (mut start, mut end) = self.split_linestring_at_end_point(&stitches, end_point)?;
            if self.p.center_walk_is_odd() {
                std::mem::swap(&mut start, &mut end);
            }
            end.reverse();
            groups.push(stitches_from(&start, tags));
            groups.push(stitches_from(&end, tags));
        } else {
            groups.push(stitches_from(&stitches, tags));
        }

        let repeats = self.p.center_walk_underlay_repeats;
        for group in &mut groups {
            let single: Vec<Stitch> = group.clone();
            for i in 0..(repeats - 1) {
                if i % 2 == 0 {
                    group.extend(single.iter().rev().cloned());
                } else {
                    group.extend(single.iter().cloned());
                }
            }
        }
        Ok(groups)
    }

    /// `_shorten_contour_underlay_for_zigzag`.
    fn shorten_contour_underlay_for_zigzag(&self, rail: Vec<Point>, end_point: Option<Point>, cut_end: bool) -> Result<Vec<Point>> {
        let Some(end_point) = end_point else {
            return Ok(rail);
        };
        if rail.len() < 2 {
            return Err(self.err());
        }
        Ok(if cut_end {
            let reversed: Vec<Point> = rail.iter().rev().copied().collect();
            let end = linref::project(&reversed, end_point);
            apply_push_comp(&rail, 0.0, end)
        } else {
            let start = linref::project(&rail, end_point);
            apply_push_comp(&rail, start, 0.0)
        })
    }

    /// `do_contour_underlay`: stitches up one side and down the other.
    fn do_contour_underlay(&self, top_layer: &TopLayer, end_point: Option<Point>) -> Result<Vec<Vec<Stitch>>> {
        let p = &self.p;
        let pairs = self.plot_points_on_rails(
            p.contour_underlay_stitch_tolerance,
            (-p.contour_underlay_inset_px.0, -p.contour_underlay_inset_px.1),
            (-p.contour_underlay_inset_percent.0 / 100.0, -p.contour_underlay_inset_percent.1 / 100.0),
            false,
        );
        if pairs.is_empty() {
            return Ok(Vec::new());
        }

        let first: Vec<Point> = pairs.iter().map(|p| p.0).collect();
        let second: Vec<Point> = pairs.iter().map(|p| p.1).collect();
        let mut first_side = even_running_stitch(&first, &[p.contour_underlay_stitch_length], p.contour_underlay_stitch_tolerance)?;
        let mut second_side = even_running_stitch(&second, &[p.contour_underlay_stitch_length], p.contour_underlay_stitch_tolerance)?;

        if p.satin_method == SatinMethod::Zigzag {
            let end_first = top_layer.last_peak(PEAK_A);
            first_side = self.shorten_contour_underlay_for_zigzag(first_side, end_first, true)?;

            let end_second = top_layer.last_peak(PEAK_B);
            second_side = self.shorten_contour_underlay_for_zigzag(second_side, end_second, true)?;

            let start_second = top_layer.first_peak(PEAK_B);
            second_side = self.shorten_contour_underlay_for_zigzag(second_side, start_second, false)?;
        }

        if first_side.len() < 2 || second_side.len() < 2 {
            return Err(self.err());
        }
        first_side = apply_push_comp(&first_side, p.contour_underlay_inset_px.0, p.contour_underlay_inset_px.1);
        second_side = apply_push_comp(&second_side, p.contour_underlay_inset_px.0, p.contour_underlay_inset_px.1);

        if p.center_walk_is_odd() {
            first_side.reverse();
        } else {
            second_side.reverse();
        }

        let tags = UNDERLAY | Tags::SATIN_CONTOUR_UNDERLAY;
        if let Some(end_point) = end_point {
            let (first_start, first_end) = self.split_linestring_at_end_point(&first_side, end_point)?;
            let (second_end, second_start) = self.split_linestring_at_end_point(&second_side, end_point)?;
            return Ok(vec![
                stitches_from(&first_start, tags),
                stitches_from(&second_end, tags),
                stitches_from(&second_start, tags),
                stitches_from(&first_end, tags),
            ]);
        }

        let mut group = stitches_from(&first_side, tags);
        let second_stitches = stitches_from(&second_side, tags);
        if let (Some(last), Some(next)) = (first_side.last(), second_stitches.first()) {
            // (the connecting stitches carry no tags in the Python either)
            let mut travel = Vec::new();
            self.add_running_stitches(*last, &Stitch::at(next.point()), &mut travel);
            group.extend(travel);
        }
        group.extend(second_stitches);
        Ok(vec![group])
    }

    /// `_generate_zigzag_stitch_group`.
    fn generate_zigzag_stitch_group(&self, points: &[Point]) -> Vec<Stitch> {
        let max_len = self.p.zigzag_underlay_max_stitch_length;
        let tags = UNDERLAY | Tags::SATIN_ZIGZAG_UNDERLAY;
        let mut out = Vec::with_capacity(points.len());
        let mut last_point: Option<Point> = None;
        for &point in points {
            if let (Some(last), Some(max_len)) = (last_point, max_len) {
                if last.distance(point) > max_len {
                    for sp in split_segment_even_dist(last, point, max_len, 0.0, None) {
                        out.push(Stitch::tagged(sp, tags | Tags::SPLIT_STITCH));
                    }
                }
            }
            last_point = Some(point);
            out.push(Stitch::tagged(point, tags));
        }
        out
    }

    /// `do_zigzag_underlay`: a low-density zig-zag down and back.
    fn do_zigzag_underlay(&self, end_point: Option<Point>) -> Result<Vec<Vec<Stitch>>> {
        let p = &self.p;
        let mut pairs = self.plot_points_on_rails(
            p.zigzag_underlay_spacing / 2.0,
            (-p.zigzag_underlay_inset_px.0, -p.zigzag_underlay_inset_px.1),
            (-p.zigzag_underlay_inset_percent.0 / 100.0, -p.zigzag_underlay_inset_percent.1 / 100.0),
            false,
        );
        if p.center_walk_is_odd() {
            pairs.reverse();
        }

        // The points of each side in the order that they'll be visited: a
        // point from each side in turn, then back over the other points.
        let forward: Vec<Point> = pairs.iter().enumerate().map(|(i, p)| if i % 2 == 0 { p.0 } else { p.1 }).collect();
        let mut backward: Vec<Point> = pairs.iter().enumerate().map(|(i, p)| if (i + 1) % 2 == 0 { p.0 } else { p.1 }).collect();
        backward.reverse();

        let mut stitch_groups = Vec::new();
        let Some(end_point) = end_point else {
            stitch_groups.push(self.generate_zigzag_stitch_group(&forward));
            stitch_groups.push(self.generate_zigzag_stitch_group(&backward));
            return Ok(stitch_groups);
        };

        let mut start_groups = Vec::new();
        let mut end_groups = Vec::new();
        for mut points in [forward, backward] {
            if points.len() == 1 {
                points.push(points[0]);
            }
            let (start, end) = self.split_linestring_at_end_point(&points, end_point)?;
            start_groups.push(self.generate_zigzag_stitch_group(&start));
            end_groups.push(self.generate_zigzag_stitch_group(&end));
        }
        let (start_first, start_last) = (start_groups.remove(0), start_groups.remove(0));
        let (end_first, end_last) = (end_groups.remove(0), end_groups.remove(0));
        stitch_groups.push(self.connect_and_add(start_first, end_last));
        stitch_groups.push(self.connect_and_add(start_last, end_first));
        Ok(stitch_groups)
    }

    // ---- split stitches and short stitches ---------------------------

    fn split_seed(&self, n: usize) -> String {
        format!("{}/satin-split/{}", self.p.random_seed, n)
    }

    /// `get_split_points` for the top layer rows (seeded with
    /// `join_args(seed, 'satin-split', row_num)`); returns the points and the
    /// number of segments (`_get_split_points_default`'s `count`).
    #[allow(clippy::too_many_arguments)]
    fn get_split_points(&self, a: Point, b: Point, a_short: Point, b_short: Point, count: Option<i64>, row_num: usize, from_end: bool) -> (Vec<Point>, Option<i64>) {
        let p = &self.p;
        match p.split_method {
            SplitMethod::Default => {
                let Some(length) = p.max_stitch_length else {
                    return (Vec::new(), None);
                };
                let min_split_length = p.min_random_split_length.unwrap_or(length);
                let distance = a.distance(b);
                if distance <= min_split_length {
                    return (Vec::new(), Some(1));
                }
                let length_sigma = p.random_split_jitter;
                if p.random_split_phase {
                    let mut points = split_segment_random_phase(a_short, b_short, length, length_sigma, &self.split_seed(row_num));
                    // avoid hard stitches: do not insert split stitches near the end points
                    if points.len() > 1 && points[0].distance(a) <= p.min_stitch_len {
                        points.remove(0);
                    }
                    if points.len() > 1 && points[points.len() - 1].distance(b) <= p.min_stitch_len {
                        points.pop();
                    }
                    (points, None)
                } else {
                    // without jitter the seeded rolls are multiplied by zero
                    let seed = (length_sigma != 0.0).then(|| self.split_seed(row_num));
                    if let Some(count) = count {
                        (split_segment_even_n(a, b, count, length_sigma, seed.as_deref()), Some(count))
                    } else {
                        let points = split_segment_even_dist(a, b, length, length_sigma, seed.as_deref());
                        let n = points.len() as i64 + 1;
                        (points, Some(n))
                    }
                }
            }
            SplitMethod::Simple => (self.get_split_points_staggered(a, b, a_short, b_short, row_num, from_end, 1.0), None),
            SplitMethod::Staggered => (self.get_split_points_staggered(a, b, a_short, b_short, row_num, from_end, p.split_staggers), None),
        }
    }

    /// `_get_split_points_staggered`.
    #[allow(clippy::too_many_arguments)]
    fn get_split_points_staggered(&self, a: Point, b: Point, a_short: Point, b_short: Point, row_num: usize, from_end: bool, staggers: f64) -> Vec<Point> {
        let Some(length) = self.p.max_stitch_length else {
            return Vec::new();
        };
        if a.distance(b) <= length {
            return Vec::new();
        }
        let (a, b, a_short, b_short) = if from_end { (b, a, b_short, a_short) } else { (a, b, a_short, b_short) };

        let line = [a, b];
        let a_short_projection = linref::project(&line, a_short);
        let b_short_projection = linref::project(&line, b_short);
        let mut split_points = split_segment_stagger_phase(a, b, length, staggers, row_num as f64, a_short_projection, Some(b_short_projection));
        if from_end {
            split_points.reverse();
        }
        split_points
    }

    /// The subdivision of the travel between two stitches of an "E" stitch
    /// (`get_split_points(last, left, last, left, max_stitch_length)`).
    fn get_travel_split_points(&self, a: Point, b: Point) -> Vec<Point> {
        let Some(length) = self.p.max_stitch_length else {
            return Vec::new();
        };
        match self.p.split_method {
            SplitMethod::Default => {
                if a.distance(b) <= length {
                    Vec::new()
                } else {
                    split_segment_even_dist(a, b, length, 0.0, None)
                }
            }
            SplitMethod::Simple => self.get_split_points_staggered(a, b, a, b, 0, false, 1.0),
            SplitMethod::Staggered => self.get_split_points_staggered(a, b, a, b, 0, false, self.p.split_staggers),
        }
    }

    /// `inset_short_stitches_sawtooth`: inset stitches in areas with high density.
    fn inset_short_stitches_sawtooth(&self, pairs: &[Pair]) -> Vec<Pair> {
        let p = &self.p;
        let max_stitch_length = if p.random_split_phase { None } else { p.max_stitch_length };
        if p.short_stitch_distance == 0.0 || p.short_stitch_inset.is_empty() {
            return pairs.to_vec();
        }

        let mut shortened = Vec::with_capacity(pairs.len());
        let mut last_a = None;
        let mut last_b = None;
        let mut inset_a_index = 0;
        let mut inset_b_index = 0;
        for &(a, b) in pairs {
            let a_offset_px = self.get_offset_px(a, b, &mut last_a, &mut inset_a_index, max_stitch_length);
            let b_offset_px = self.get_offset_px(b, a, &mut last_b, &mut inset_b_index, max_stitch_length);
            shortened.push(offset_points(a, b, (a_offset_px, b_offset_px), (0.0, 0.0)));
        }
        shortened
    }

    /// `_get_offset_px`.
    fn get_offset_px(&self, point: Point, other_point: Point, last_point: &mut Option<Point>, inset_index: &mut usize, max_stitch_length: Option<f64>) -> f64 {
        let p = &self.p;
        if *inset_index >= p.short_stitch_inset.len() {
            *inset_index = 0;
        }

        let dist = point.distance(other_point);
        let mut inset_px = p.short_stitch_inset[*inset_index] * dist;
        if let (SplitMethod::Default, Some(max), false) = (p.split_method, max_stitch_length, p.random_split_phase) {
            // make sure inset is less than split stitch length
            inset_px = inset_px.min(max / 3.0);
        }

        match *last_point {
            Some(last) if point.distance(last) < p.short_stitch_distance => {
                *inset_index += 1;
                -inset_px
            }
            _ => {
                *last_point = Some(point);
                *inset_index = 0;
                0.0
            }
        }
    }

    // ---- top layers --------------------------------------------------

    /// `do_satin`: a zig-zag alternating between the rails, |/|/|/|/|.
    fn do_satin(&self) -> TopLayer {
        let pairs = self.compensated_pairs();
        let short_pairs = self.inset_short_stitches_sawtooth(pairs);
        let edge = Tags::SATIN_COLUMN | Tags::SATIN_COLUMN_EDGE;
        let split = Tags::SATIN_COLUMN | Tags::SATIN_SPLIT_STITCH;

        let mut stitches = Vec::with_capacity(pairs.len() * 2);
        let mut last: Option<Pair> = None;
        let mut last_count = None;
        for (i, (&(a, b), &(a_short, b_short))) in pairs.iter().zip(&short_pairs).enumerate() {
            if let Some((last_point, last_short_point)) = last {
                let (split_points, _) = self.get_split_points(last_point, a, last_short_point, a_short, last_count, 2 * i, true);
                stitches.extend(split_points.into_iter().map(|sp| Stitch::tagged(sp, split)));
            }
            stitches.push(Stitch::tagged(a_short, edge));

            let (split_points, count) = self.get_split_points(a, b, a_short, b_short, None, 2 * i + 1, false);
            last_count = count;
            stitches.extend(split_points.into_iter().map(|sp| Stitch::tagged(sp, split)));

            stitches.push(Stitch::tagged(b_short, edge));
            last = Some((b, b_short));
        }

        TopLayer::new(stitches, Vec::new(), self.p.center_walk_is_odd())
    }

    /// `do_e_stitch`: _|_|_|_|_|_|
    fn do_e_stitch(&self) -> TopLayer {
        let pairs = self.compensated_pairs();
        let short_pairs = self.inset_short_stitches_sawtooth(pairs);
        let subdivide = self.p.max_stitch_length.is_some_and(|max| self.p.zigzag_spacing > max);

        let mut stitches = Vec::with_capacity(pairs.len() * 3);
        let mut last_point: Option<Point> = None;
        for (i, (&(left, right), &(a_short, b_short))) in pairs.iter().zip(&short_pairs).enumerate() {
            let (split_points, _) = self.get_split_points(left, right, a_short, b_short, None, 2 * i + 1, false);

            // zigzag spacing is wider than stitch length, subdivide
            if let (Some(last), true) = (last_point, subdivide) {
                stitches.extend(self.get_travel_split_points(last, left).into_iter().map(Stitch::at));
            }

            stitches.push(Stitch::at(a_short));
            stitches.extend(split_points.iter().map(|&sp| Stitch::tagged(sp, Tags::SPLIT_STITCH)));
            stitches.push(Stitch::at(b_short));
            stitches.extend(split_points.iter().rev().map(|&sp| Stitch::tagged(sp, Tags::SPLIT_STITCH)));
            stitches.push(Stitch::at(a_short));

            last_point = Some(a_short);
        }
        add_tags(&mut stitches, Tags::SATIN_COLUMN);
        TopLayer::new(stitches, Vec::new(), self.p.center_walk_is_odd())
    }

    /// `do_s_stitch`: _|‾|_|‾|_|‾|
    fn do_s_stitch(&self) -> TopLayer {
        let pairs = self.compensated_pairs();
        let short_pairs = self.inset_short_stitches_sawtooth(pairs);

        let mut stitches = Vec::with_capacity(pairs.len() * 2);
        for (i, (&(a, b), &(a_short, b_short))) in pairs.iter().zip(&short_pairs).enumerate() {
            let (split_points, _) = self.get_split_points(a, b, a_short, b_short, None, i, false);
            let start = stitches.len();
            stitches.push(Stitch::at(a_short));
            stitches.extend(split_points.into_iter().map(Stitch::at));
            stitches.push(Stitch::at(b_short));
            if i % 2 == 0 {
                stitches[start..].reverse();
            }
        }
        add_tags(&mut stitches, Tags::SATIN_COLUMN);
        TopLayer::new(stitches, Vec::new(), self.p.center_walk_is_odd())
    }

    /// `do_zigzag`: /\/\/\/\
    fn do_zigzag(&self) -> Result<TopLayer> {
        // calculate pairs at double the requested density
        let dense = self.plot_points_on_rails(self.p.zigzag_spacing / 2.0, self.p.pull_compensation_px, self.pull_compensation_proportional(), true);
        if dense.is_empty() {
            return Err(self.err());
        }

        // alternate picking one point from each pair, first on one rail then
        // the other, and turn the list of points back into pairs
        let points: Vec<Point> = dense.iter().enumerate().map(|(i, p)| if i % 2 == 0 { p.0 } else { p.1 }).collect();
        let pairs: Vec<Pair> = points.chunks_exact(2).map(|c| (c[0], c[1])).collect();

        let short_pairs = self.inset_short_stitches_sawtooth(&pairs);
        let split = Tags::SATIN_COLUMN;

        let mut stitches = Vec::with_capacity(pairs.len() * 2);
        let mut peaks = Vec::with_capacity(pairs.len() * 2);
        let mut last: Option<Pair> = None;
        for (i, (&(a, b), &(a_short, b_short))) in pairs.iter().zip(&short_pairs).enumerate() {
            if let Some((last_point, last_point_short)) = last {
                let (split_points, _) = self.get_split_points(last_point, a, last_point_short, a_short, None, 2 * i, true);
                peaks.resize(peaks.len() + split_points.len(), 0);
                stitches.extend(split_points.into_iter().map(|sp| Stitch::tagged(sp, split)));
            }
            stitches.push(Stitch::tagged(a_short, Tags::SATIN_COLUMN));
            peaks.push(PEAK_A);

            let (split_points, _) = self.get_split_points(a, b, a_short, b_short, None, 2 * i + 1, false);
            peaks.resize(peaks.len() + split_points.len(), 0);
            stitches.extend(split_points.into_iter().map(|sp| Stitch::tagged(sp, split)));

            stitches.push(Stitch::tagged(b_short, Tags::SATIN_COLUMN));
            peaks.push(PEAK_B);

            last = Some((b, b_short));
        }

        Ok(TopLayer::new(stitches, peaks, self.p.center_walk_is_odd()))
    }

    fn do_top_layer(&self) -> Result<TopLayer> {
        Ok(match self.p.satin_method {
            SatinMethod::EStitch => self.do_e_stitch(),
            SatinMethod::SStitch => self.do_s_stitch(),
            SatinMethod::Zigzag => self.do_zigzag()?,
            SatinMethod::SatinColumn => self.do_satin(),
        })
    }

    // ---- start and end -----------------------------------------------

    /// `start_point`: where to start, on the centre line (or on the outline
    /// when that avoids a jump stitch).
    fn start_point(&self, last_stitch_group: Option<&StitchGroup>) -> Result<Option<Point>> {
        if let Some(command) = self.el.get_command("starting_point") {
            return Ok(Some(command.target_point));
        }
        let Some(last_point) = last_stitch_group.filter(|_| self.p.start_at_nearest_point).and_then(|g| g.stitches.last()).map(Stitch::point) else {
            return Ok(None);
        };
        let last_geom = kernel::point(last_point)?;
        let center_line = kernel::line_string(self.offset_center_line()?)?;
        let mut start_point = kernel::nearest_points(&last_geom, &center_line)?.1;
        // if starting from the centerline will produce a jump stitch and the
        // actual distance to the last element doesn't exceed the minimum jump
        // stitch length, allow this satin to start from the outline
        if last_point.distance(start_point) > self.p.min_jump_stitch_len {
            let shape = self.compensated_shape()?;
            if shape.distance(&last_geom)? < self.p.min_jump_stitch_len {
                start_point = kernel::nearest_points(&shape, &last_geom)?.0;
            }
        }
        Ok(Some(start_point))
    }

    /// `end_point`.
    fn end_point(&self, next_stitch: Option<Point>) -> Result<Option<Point>> {
        let mut end_point = self.el.get_command("ending_point").map(|c| c.target_point);
        if end_point.is_none() && self.p.end_at_nearest_point {
            if let Some(next_stitch) = next_stitch {
                end_point = Some(kernel::nearest_points(&kernel::point(next_stitch)?, &self.compensated_shape()?)?.1);
            }
        }
        // if we are already near to the end, we won't need to specify an ending point
        if let Some(point) = end_point {
            let center_line = self.offset_center_line()?;
            if center_line[center_line.len() - 1].distance(point) < 5.0 {
                end_point = None;
            }
        }
        Ok(end_point)
    }

    /// `EmbroideryElement.next_stitch` for this satin (without recomputing
    /// the rails for the element's own shape).
    fn next_stitch(&self, next_element: Option<&Element>) -> Option<Point> {
        let next = next_element?;
        if !uses_next_element(self.el) {
            return None;
        }
        let own = kernel::multi_line_string(&self.rails).ok()?;
        let other = if next.uses_previous_stitch() { next.shape().ok()?? } else { kernel::point(next.first_stitch().ok()??).ok()? };
        kernel::nearest_points(&other, &own).ok().map(|(_, p)| p)
    }

    fn to_stitches(&self, last_stitch_group: Option<&StitchGroup>, next_element: Option<&Element>) -> Result<Vec<Stitch>> {
        let start_point = self.start_point(last_stitch_group)?;
        let end_point = self.end_point(self.next_stitch(next_element))?;
        let mut stitch_groups: Vec<Vec<Stitch>> = Vec::new();

        // top layer
        let top_layer = self.do_top_layer()?;
        // ours, underlay only: a centre walk where the top stitches would go,
        // so the pass starts and ends where the whole satin would
        let walk;
        let sewn_top = if self.p.part == SatinPart::Underlay {
            let pts = self.get_center_line_stitches(50.0, self.p.center_walk_underlay_stitch_length)?;
            walk = TopLayer { stitches: stitches_from(&pts, UNDERLAY | Tags::SATIN_CENTER_WALK), peaks: Vec::new() };
            &walk
        } else {
            &top_layer
        };

        // underlays
        if self.p.center_walk_underlay {
            stitch_groups.extend(self.do_center_walk(end_point)?);
        }
        if self.p.contour_underlay {
            stitch_groups.extend(self.do_contour_underlay(&top_layer, end_point)?);
        }
        if self.p.zigzag_underlay {
            stitch_groups.extend(self.do_zigzag_underlay(end_point)?);
        }

        if let Some(end_point) = end_point {
            // _split_top_layer (the split halves lose their tags, as in the Python)
            let line: Vec<Point> = sewn_top.stitches.iter().map(Stitch::point).collect();
            let (start, mut end) = self.split_linestring_at_end_point(&line, end_point)?;
            end.reverse();
            stitch_groups.push(stitches_from(&start, Tags::NONE));
            stitch_groups.push(stitches_from(&end, Tags::NONE));

            // _sort_stitch_groups
            let mut ordered: Vec<Vec<Stitch>> = Vec::with_capacity(stitch_groups.len() + 3);
            let mut second_half: Vec<Vec<Stitch>> = Vec::with_capacity(stitch_groups.len() / 2);
            for (i, group) in stitch_groups.into_iter().enumerate() {
                if i % 2 == 0 {
                    ordered.push(group);
                } else {
                    second_half.push(group);
                }
            }
            let last_stitch = ordered.last().and_then(|g| g.last()).map(Stitch::point).ok_or_else(|| self.err())?;
            let first_of_second = second_half.first().and_then(|g| g.first()).map(Stitch::point);
            ordered.push(self.connect_stitch_group_with_point(first_of_second, last_stitch, Some(end_point))?);
            ordered.extend(second_half);
            stitch_groups = ordered;
        } else {
            stitch_groups.push(sewn_top.stitches.clone());
        }

        // start and end
        if let Some(start_point) = start_point {
            let first_stitch = stitch_groups.first().and_then(|g| g.first()).map(Stitch::point);
            stitch_groups.insert(0, self.connect_stitch_group_with_point(first_stitch, start_point, None)?);
        }
        if let Some(end_point) = end_point {
            // do_end_path
            stitch_groups.push(vec![Stitch::tagged(end_point, Tags::SATIN_COLUMN)]);
        }

        // assemble stitch groups
        let mut stitches: Vec<Stitch> = Vec::with_capacity(stitch_groups.iter().map(Vec::len).sum::<usize>() + 16);
        for satin_layer in stitch_groups {
            stitches = self.connect_and_add(stitches, satin_layer);
        }
        Ok(stitches)
    }
}

const PEAK_A: u8 = 1;
const PEAK_B: u8 = 2;

/// The top layer's stitches, plus (for the zig-zag method) which stitches are
/// peaks on the first (`peak_a`) and second (`peak_b`) rail.
struct TopLayer {
    stitches: Vec<Stitch>,
    peaks: Vec<u8>,
}

impl TopLayer {
    fn new(mut stitches: Vec<Stitch>, mut peaks: Vec<u8>, reverse: bool) -> TopLayer {
        if reverse {
            stitches.reverse();
            peaks.reverse();
        }
        TopLayer { stitches, peaks }
    }

    fn first_peak(&self, kind: u8) -> Option<Point> {
        self.peaks.iter().position(|&k| k == kind).map(|i| self.stitches[i].point())
    }

    fn last_peak(&self, kind: u8) -> Option<Point> {
        self.peaks.iter().rposition(|&k| k == kind).map(|i| self.stitches[i].point())
    }
}

/// `flattened_sections`: cut the rails at the rungs and return the sections
/// in pairs.
fn flattened_sections(line_string_rails: &[Vec<Point>], rungs: &[Vec<Point>], push_compensation: (f64, f64)) -> Result<Vec<(IndexedLine, IndexedLine)>> {
    let rails: Vec<Vec<Point>> = line_string_rails.iter().map(|rail| apply_push_comp(rail, push_compensation.0, push_compensation.1)).collect();
    if rails.len() != 2 || rails.iter().any(|r| r.len() < 2) {
        return Ok(Vec::new());
    }
    let rail_geoms = [kernel::line_string(&rails[0])?, kernel::line_string(&rails[1])?];
    let both_rails = kernel::multi_line_string(&rails)?;

    let mut cut_points: [Vec<f64>; 2] = [Vec::with_capacity(rungs.len()), Vec::with_capacity(rungs.len())];
    for rung in rungs {
        if rung.len() < 2 {
            continue;
        }
        let rung_geom = kernel::line_string(rung)?;
        let intersections = rung_geom.intersection(&both_rails)?;
        // ignore the rungs that are cutting a rail multiple times
        if intersections.geometry_type()? == GeometryTypes::MultiPoint && intersections.get_num_geometries()? > 2 {
            continue;
        }
        for i in 0..2 {
            let point_on_rail = kernel::nearest_points(&rung_geom, &rail_geoms[i])?.1;
            cut_points[i].push(linref::project(&rails[i], point_on_rail));
        }
    }

    let cut0 = cut_multiple(&rails[0], &cut_points[0], false);
    let cut1 = cut_multiple(&rails[1], &cut_points[1], false);

    // Clean out empty segments (a zero-length section on one rail lets the
    // user skip a part of the other rail).
    Ok(cut0
        .into_iter()
        .zip(cut1)
        .filter_map(|pair| match pair {
            (Some(a), Some(b)) => Some((IndexedLine::new(a), IndexedLine::new(b))),
            _ => None,
        })
        .collect())
}

// ---------------------------------------------------------------------------
// entry points used by `elements/mod.rs`

/// `SatinColumn.shape`: both rails.
pub fn shape(el: &Element) -> Result<Option<Geometry>> {
    let rails = Rails::new(el, &Params::read(el))?;
    if rails.line_string_rails.is_empty() {
        return Ok(None);
    }
    Ok(Some(kernel::multi_line_string(&rails.line_string_rails)?))
}

/// `SatinColumn.first_stitch`.
pub fn first_stitch(el: &Element) -> Result<Option<Point>> {
    let p = Params::read(el);
    if p.start_at_nearest_point {
        return Ok(None);
    }
    let rails = Rails::new(el, &p)?;
    Ok(rails.line_string_rails.first().and_then(|rail| rail.first()).copied())
}

pub fn uses_previous_stitch(el: &Element) -> bool {
    el.get_boolean_param("start_at_nearest_point", true) && !el.has_command("starting_point")
}

pub fn uses_next_element(el: &Element) -> bool {
    el.get_boolean_param("end_at_nearest_point", true) && !el.has_command("ending_point")
}

/// `SatinColumn.to_stitch_groups`: stitch a variable-width satin column,
/// zig-zagging between two rails.
pub fn to_stitch_groups(el: &Element, last: Option<&StitchGroup>, next: Option<&Element>) -> Result<Vec<StitchGroup>> {
    to_stitch_groups_beside(el, last, next, None)
}

/// As [`to_stitch_groups`], for a two-tone satin whose fill has been sewn
/// already: `fill` says which thread it used where.
pub(crate) fn to_stitch_groups_beside(el: &Element, last: Option<&StitchGroup>, next: Option<&Element>, fill: Option<&FillThreads>) -> Result<Vec<StitchGroup>> {
    let satin = Satin::new(el)?;
    let satin = match satin.rolled_to_start(last)? {
        Some(rolled) => rolled,
        None => satin,
    };
    // A two-tone satin is sewn as two passes, so it does not end near the
    // next element (which would cut its top layer in two).
    let next = if el.obj.two_tone.is_some() { None } else { next };
    let stitches = satin.to_stitches(last, next)?;
    if stitches.is_empty() {
        return Ok(Vec::new());
    }
    if let Some(tone) = &el.obj.two_tone {
        if let Some(groups) = two_tone_groups(el, tone, &stitches, fill)? {
            return Ok(groups);
        }
    }
    let mut group = StitchGroup::with_stitches(el.color(), stitches);
    group.lock_stitches = el.lock_stitches();
    group.force_lock_stitches = el.force_lock_stitches();
    Ok(vec![group])
}

/// Our setting: a closed satin (a ring) that starts at the nearest point (or
/// at a starting-point command) begins its stitches right there. Ink/Stitch
/// starts a ring at its first node and reaches it by a run along the centre
/// line from the nearest point, which the satin then sews over, padding that
/// stretch of the ring.
pub const SATIN_RING_START_HERE: &str = "satin_ring_start_here";

/// Ours: random width changes alternate long, short, long… instead.
pub const SATIN_LONG_AND_SHORT: &str = "satin_long_and_short";

/// Our setting: the satin shares the two threads of the image-led
/// pooled-edge fill it borders (see `prepare::two_tone_for`).
pub const SATIN_TWO_TONE: &str = "satin_two_tone";

/// Our setting: the least share of the V's each thread keeps (percent; 0
/// follows the painting, so a stretch may be all one thread).
pub const SATIN_TWO_TONE_LEAST: &str = "satin_two_tone_least_percent";

/// Our setting: the top (dark) pass cuts the thread across a gap between its
/// V's longer than this (mm; 0 never cuts, travelling along the outer edge).
pub const SATIN_TWO_TONE_CUT: &str = "satin_two_tone_cut_mm";

/// Our setting: where a thread shows less than this share beside the satin
/// (percent), the satin uses only the other one there.
pub const SATIN_TWO_TONE_SNAP: &str = "satin_two_tone_snap_percent";

/// Our setting: the shortest stretch of one thread (mm along the outer edge;
/// 0 shares the satin out V by V).
pub const SATIN_TWO_TONE_STRETCH: &str = "satin_two_tone_stretch_mm";

/// A satin split between two threads, V by V (a stroke across and the one
/// back), following the painting just inside it: the light pass (with the
/// underlay) first, then the dark one. Each pass sews only its own V's,
/// running along the outer edge between them, so together they make the
/// satin's full density with no jumps. Our extension; not in Ink/Stitch.
/// Which of two threads a fill was sewn with, where: the length of each
/// thread's visible stitches (not underlay or travel) in 0.5 mm cells.
#[derive(Debug, Default)]
pub(crate) struct FillThreads {
    cells: std::collections::HashMap<(i64, i64), (f64, f64)>,
}

impl FillThreads {
    const CELL: f64 = 0.5 * PIXELS_PER_MM;

    /// From the stitch groups a fill produced, for its `light` and `dark` threads.
    pub(crate) fn from_groups<'g>(groups: impl IntoIterator<Item = &'g StitchGroup>, light: crate::design::Color, dark: crate::design::Color) -> FillThreads {
        let mut f = FillThreads::default();
        let hidden = Tags::AUTO_FILL_UNDERLAY | Tags::AUTO_FILL_TRAVEL;
        for g in groups {
            let is_dark = match g.color {
                c if c == dark => true,
                c if c == light => false,
                _ => continue,
            };
            for w in g.stitches.windows(2) {
                if w[1].jump || w[1].trim || (w[1].tags.0 & hidden.0) != 0 {
                    continue;
                }
                let (a, b) = (w[0].point(), w[1].point());
                let len = (b - a).length();
                let steps = (len / (0.25 * PIXELS_PER_MM)).ceil().max(1.0) as usize;
                for k in 0..steps {
                    let q = a + (b - a) * ((k as f64 + 0.5) / steps as f64);
                    let e = f.cells.entry(((q.x / Self::CELL).floor() as i64, (q.y / Self::CELL).floor() as i64)).or_default();
                    if is_dark {
                        e.1 += len / steps as f64;
                    } else {
                        e.0 += len / steps as f64;
                    }
                }
            }
        }
        f
    }

    /// The dark thread's share of the visible fill within about 1 mm of `q`
    /// (2 mm if there is too little there), or `None` if the fill is not near.
    pub(crate) fn share(&self, q: Point) -> Option<f64> {
        let (cx, cy) = ((q.x / Self::CELL).floor() as i64, (q.y / Self::CELL).floor() as i64);
        for r in [2i64, 4] {
            let (mut light, mut dark) = (0.0, 0.0);
            for dx in -r..=r {
                for dy in -r..=r {
                    if dx * dx + dy * dy > r * r {
                        continue;
                    }
                    if let Some(&(l, d)) = self.cells.get(&(cx + dx, cy + dy)) {
                        light += l;
                        dark += d;
                    }
                }
            }
            if light + dark > 2.0 * PIXELS_PER_MM {
                return Some(dark / (light + dark));
            }
        }
        None
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }
}

fn two_tone_groups(el: &Element, tone: &crate::design::TwoTone, stitches: &[Stitch], fill: Option<&FillThreads>) -> Result<Option<Vec<StitchGroup>>> {
    use crate::stitches::image_density::{density_map, DensityParams};
    // the top layer starts at the first edge stitch; everything before is underlay and travel
    let edge = |s: &Stitch| s.tags.has(Tags::SATIN_COLUMN_EDGE);
    let Some(first_edge) = stitches.iter().position(edge) else { return Ok(None) };
    let last_edge = stitches.iter().rposition(edge).unwrap_or(first_edge);
    let (under, top) = (&stitches[..first_edge], &stitches[first_edge..=last_edge]);
    // strokes across the column: edge point, the split points after it, up to the next edge point
    let mut edges: Vec<(Stitch, Vec<Stitch>)> = Vec::new();
    for s in top {
        if edge(s) {
            edges.push((s.clone(), Vec::new()));
        } else if let Some(e) = edges.last_mut() {
            e.1.push(s.clone());
        }
    }
    let zigs = edges.len() / 2;
    if zigs < 4 {
        return Ok(None);
    }
    let Some(outline) = crate::prepare::fill_polygon(&tone.outline) else { return Ok(None) };
    // the painting, for where the fill's own stitches say nothing (the satin is
    // not covered by anything, so no allowance for overlap)
    let params = DensityParams { light: tone.light, dark: tone.dark, detail: tone.detail, contrast: tone.contrast, lightness: tone.lightness, overlap: 0.0, light_is_paper: false };
    let map = if fill.is_some_and(|f| !f.is_empty()) { None } else { density_map(&tone.image, &outline, &outline, None, &params)? };
    // The satin's own strokes, shared out as V's (across and back) that start
    // and end on the outer edge: each pass keeps the satin's texture, its
    // neighbouring V's join up, and it only ever travels along the outer edge
    // (never along the edge against the fill).
    let n = edges.len();
    let outside = |q: Point| kernel::point(q).ok().and_then(|g| outline.contains(&g).ok()).map(|inside| !inside).unwrap_or(false);
    let first_outer = if outside(edges[0].0.point()) || !outside(edges[1].0.point()) { 0 } else { 1 };
    let starts: Vec<usize> = (first_outer..n.saturating_sub(2)).step_by(2).collect();
    if starts.len() < 2 {
        return Ok(None);
    }
    // Error diffusion along the column, in stretches: a thread showing less
    // than `snap` beside the satin is left out there, each colour keeps at
    // least `least`, and neither thread takes over for less than `stretch`
    // (measured along the outer edge), so no thread is scattered V by V
    // through the other.
    let least = (el.float_param(SATIN_TWO_TONE_LEAST, 0.0) / 100.0).clamp(0.0, 0.5);
    let snap = (el.float_param(SATIN_TWO_TONE_SNAP, 15.0) / 100.0).clamp(0.0, 0.5);
    let stretch = el.float_param(SATIN_TWO_TONE_STRETCH, 0.0).max(0.0);
    let boundary = outline.boundary()?;
    let mut dark: Vec<bool> = Vec::with_capacity(starts.len());
    let mut carry = 0.0;
    let mut run = 0.0; // length of the current stretch so far
    for (u, &i) in starts.iter().enumerate() {
        // read the painting at the satin's inner edge, but at least 1 mm inside
        // the outline, so the border agrees with the fill next to it (the
        // painting's very edge is often lighter, or bare paper where it and the
        // outline do not quite meet)
        let (outer, inner) = (edges[i].0.point(), edges[i + 1].0.point());
        let into = (inner - outer).unit_or_zero();
        let depth = kernel::point(inner).ok().and_then(|g| boundary.distance(&g).ok()).unwrap_or(0.0);
        let inside = kernel::point(inner).ok().and_then(|g| outline.contains(&g).ok()).unwrap_or(true);
        let deeper = if inside { (PIXELS_PER_MM - depth).max(0.0) } else { PIXELS_PER_MM + depth };
        // the thread the fill shows there, else the painting
        let q = inner + into * deeper;
        let Some(share) = fill.and_then(|f| f.share(q)).or_else(|| map.as_ref().map(|m| m.at(q))) else { return Ok(None) };
        let share = if share < snap { 0.0 } else if share > 1.0 - snap { 1.0 } else { share };
        let want = share.clamp(least, 1.0 - least);
        let mut is_dark = want + carry >= 0.5;
        if let Some(&prev) = dark.last() {
            if is_dark != prev && run < stretch {
                is_dark = prev;
            }
        }
        if dark.last() != Some(&is_dark) {
            run = 0.0;
        }
        run += starts.get(u + 1).map(|&j| (edges[j].0.point() - outer).length()).unwrap_or(0.0);
        carry += want - if is_dark { 1.0 } else { 0.0 };
        dark.push(is_dark);
    }
    let travel = 1.5 * PIXELS_PER_MM;
    // the top pass cuts the thread across gaps longer than this (0: never)
    let cut_gap = el.float_param(SATIN_TWO_TONE_CUT, 2.0).max(0.0);
    let run_along = |route: &[Point], out: &mut Vec<Stitch>| {
        if let Ok(run) = crate::stitches::running_stitch::running_stitch(route, &[travel], 0.1 * PIXELS_PER_MM, false, 0.0, "") {
            out.extend(run.into_iter().skip(1).map(|p| Stitch::tagged(p, Tags::SATIN_COLUMN)));
            out.pop(); // the V's own first stitch follows
        }
    };
    // One thread's V's, in runs. The first pass (`hidden`) travels down the
    // middle of the column between its V's, where the other thread's V's cover
    // it; the top pass travels along the outer edge, or starts a new run (cut
    // and tied) across a gap longer than `cut_gap`.
    let pass = |want_dark: bool, hidden: bool| -> Vec<Vec<Stitch>> {
        let mut runs: Vec<Vec<Stitch>> = vec![Vec::new()];
        let mut end: Option<usize> = None; // the outer edge point the last V ended at
        for (u, &i) in starts.iter().enumerate() {
            if dark[u] != want_dark {
                continue;
            }
            match end {
                Some(e) if e == i => {}
                Some(e) => {
                    let outer: Vec<Point> = (e..=i).step_by(2).map(|m| edges[m].0.point()).collect();
                    let gap: f64 = outer.windows(2).map(|w| (w[1] - w[0]).length()).sum();
                    if hidden {
                        let mut route = vec![edges[e].0.point()];
                        route.extend((e..=i).step_by(2).map(|m| (edges[m].0.point() + edges[m + 1].0.point()) * 0.5));
                        route.push(edges[i].0.point());
                        run_along(&route, runs.last_mut().expect("a run"));
                    } else if cut_gap > 0.0 && gap > cut_gap {
                        runs.push(Vec::new());
                    } else {
                        run_along(&outer, runs.last_mut().expect("a run"));
                    }
                    runs.last_mut().expect("a run").push(edges[i].0.clone());
                }
                None => runs.last_mut().expect("a run").push(edges[i].0.clone()),
            }
            let out = runs.last_mut().expect("a run");
            out.extend(edges[i].1.iter().cloned());
            out.push(edges[i + 1].0.clone());
            out.extend(edges[i + 1].1.iter().cloned());
            out.push(edges[i + 2].0.clone());
            end = Some(i + 2);
        }
        runs.retain(|r| !r.is_empty());
        runs
    };
    let mut light_stitches: Vec<Stitch> = under.to_vec();
    light_stitches.extend(pass(false, true).into_iter().flatten());
    let mut runs: Vec<(crate::design::Color, Vec<Stitch>)> = vec![(tone.light, light_stitches)];
    runs.extend(pass(true, false).into_iter().map(|r| (tone.dark, r)));
    runs.retain(|(_, r)| !r.is_empty());
    let mut groups = Vec::new();
    let n = runs.len();
    for (k, (color, stitches)) in runs.into_iter().enumerate() {
        let mut g = StitchGroup::with_stitches(color, stitches);
        g.lock_stitches = el.lock_stitches();
        g.force_lock_stitches = el.force_lock_stitches();
        // a run of the top pass followed by another: cut between them
        g.trim_after = color == tone.dark && k + 1 < n;
        groups.push(g);
    }
    Ok(Some(groups))
}

// ---------------------------------------------------------------------------
// inspection (for the app's overlay; not part of Ink/Stitch)

/// Where a rung came from.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RungSource {
    /// A line drawn in the artwork.
    Drawn,
    /// Made by Ink/Stitch from pairs of rail nodes (no rungs were drawn).
    Synthesized,
    /// Made while converting a single stroke into rails.
    Converted,
    /// Our `satin_rungs` parameter; the index into its list.
    Data(usize),
}

#[derive(Clone, Debug)]
pub struct RungInfo {
    /// Where the rung meets rail 1 and rail 2.
    pub a: Point,
    pub b: Point,
    /// The same positions as fractions of each rail's length.
    pub t: f64,
    pub u: f64,
    pub source: RungSource,
    /// Ink/Stitch ignores rungs that cross a rail more than once.
    pub ignored: bool,
}

#[derive(Clone, Debug)]
pub struct ShapeInfo {
    /// The outline that is split into rails.
    pub outline: Vec<Point>,
    pub outline_length: f64,
    /// `[a0, a1, b0, b1]` as fractions of the outline ([`shape`]).
    pub ends: [f64; 4],
    /// Whether the ends were set by the user (otherwise found automatically).
    pub stored: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SatinInfo {
    /// Rail 1 and rail 2 as stitched: both run in stitching direction.
    pub rails: Vec<Vec<Point>>,
    pub rungs: Vec<RungInfo>,
    /// Rails Ink/Stitch reversed because they were drawn the other way.
    pub reversed: (bool, bool),
    /// A single stroke turned into rails either side of it.
    pub from_stroke: bool,
    pub shape: Option<ShapeInfo>,
}

/// What auto-satin needs to know of a satin column to cut and reverse it.
pub(crate) struct SatinGeometry {
    /// `filtered_subpaths`: the drawn subpaths, or the rails and rungs a
    /// single stroke converts to.
    pub filtered_subpaths: Vec<Vec<Point>>,
    /// `rails`: as drawn (not precision-reduced, not turned round), swapped
    /// when `swap_rails` says so.
    pub rails: Vec<Vec<Point>>,
    /// `rungs`: drawn, synthesized from the rail nodes, or ours (data rungs).
    pub rungs: Vec<Vec<Point>>,
    /// `_get_rails_to_reverse()`.
    pub rails_to_reverse: (bool, bool),
    pub zigzag_spacing: f64,
    /// `plot_points_on_rails(zigzag_spacing)`, as `find_cut_points` uses it.
    pub pairs: Vec<(Point, Point)>,
    /// `center_line`.
    pub center_line: Vec<Point>,
    /// `line_string_rails` (for `shape`).
    pub line_string_rails: Vec<Vec<Point>>,
    /// Our data rungs as lines across the rails (also among `rungs`), so a
    /// rewritten satin can keep them as drawn rungs.
    pub data_rungs: Vec<Vec<Point>>,
}

pub(crate) fn geometry(el: &Element) -> Result<SatinGeometry> {
    let satin = Satin::new(el)?;
    let rails = Rails::new(el, &satin.p)?;
    let mut raw: Vec<Vec<Point>> =
        rails.filtered_subpaths.iter().enumerate().filter(|(i, _)| rails.rail_indices.contains(i)).map(|(_, path)| path.clone()).collect();
    if raw.len() == 2 && satin.p.swap_rails {
        raw.swap(0, 1);
    }
    let rungs = rails.rungs(el);
    let data_rungs = shape::rung_lines(&rails.line_string_rails, &shape::data_rungs(el.obj));
    let pairs = satin.plain_pairs().to_vec();
    // like `do_center_walk`
    let mut center_line: Vec<Point> = satin.plot_points_on_rails(satin.p.zigzag_spacing, (0.0, 0.0), (-0.5, -0.5), false).iter().map(|p| p.0).collect();
    match center_line.len() {
        0 => return Err(satin.err()),
        1 => center_line.push(center_line[0]),
        _ => {}
    }
    Ok(SatinGeometry {
        filtered_subpaths: rails.filtered_subpaths,
        rails: raw,
        rungs,
        rails_to_reverse: rails.rails_to_reverse,
        zigzag_spacing: satin.p.zigzag_spacing,
        pairs,
        center_line,
        line_string_rails: rails.line_string_rails,
        data_rungs,
    })
}

/// How a satin element is put together.
pub fn info(el: &Element) -> Result<SatinInfo> {
    let p = Params::read(el);
    let rails = Rails::new(el, &p)?;
    let from_stroke = !rails.shape && el.paths().iter().filter(|p| p.len() > 1).count() == 1;
    let data = shape::rung_lines(&rails.line_string_rails, &shape::data_rungs(el.obj));
    let replaced = rails.shape || (rails.filtered_subpaths.len() == 2 && !data.is_empty());
    let mut lines: Vec<(Vec<Point>, RungSource)> = Vec::new();
    if !replaced {
        let source = if rails.filtered_subpaths.len() == 2 {
            RungSource::Synthesized
        } else if from_stroke {
            RungSource::Converted
        } else {
            RungSource::Drawn
        };
        lines.extend(rails.drawn_rungs(el).into_iter().map(|r| (r, source)));
    }
    lines.extend(data.into_iter().enumerate().map(|(i, r)| (r, RungSource::Data(i))));

    let mut rungs = Vec::new();
    if rails.line_string_rails.len() == 2 && rails.line_string_rails.iter().all(|r| r.len() >= 2) {
        let r = &rails.line_string_rails;
        let rail_geoms = [kernel::line_string(&r[0])?, kernel::line_string(&r[1])?];
        let both = kernel::multi_line_string(r)?;
        let lengths = [line_length(&r[0]), line_length(&r[1])];
        for (line, source) in lines {
            if line.len() < 2 {
                continue;
            }
            let g = kernel::line_string(&line)?;
            let crossings = g.intersection(&both)?;
            let ignored = crossings.geometry_type()? == GeometryTypes::MultiPoint && crossings.get_num_geometries()? > 2;
            let a = kernel::nearest_points(&g, &rail_geoms[0])?.1;
            let b = kernel::nearest_points(&g, &rail_geoms[1])?.1;
            let t = if lengths[0] > 0.0 { linref::project(&r[0], a) / lengths[0] } else { 0.0 };
            let u = if lengths[1] > 0.0 { linref::project(&r[1], b) / lengths[1] } else { 0.0 };
            rungs.push(RungInfo { a, b, t, u, source, ignored });
        }
    }

    let shape = if rails.shape {
        shape::Ring::of_object(el.obj).map(|ring| {
            let (ends, stored) = shape::ends_of(el.obj, &ring);
            ShapeInfo { outline_length: ring.length, outline: ring.pts, ends, stored }
        })
    } else {
        None
    };
    Ok(SatinInfo { rails: rails.line_string_rails, rungs, reversed: rails.rails_to_reverse, from_stroke, shape })
}

#[cfg(test)]
mod fill_threads_tests {
    use super::*;
    use crate::design::Color;

    /// Rows of the dark thread on the left, the light one on the right, and a
    /// dark travel run across the light side: the share follows the visible
    /// rows and ignores the travel.
    #[test]
    fn share_follows_the_visible_rows() {
        let mm = PIXELS_PER_MM;
        let (light, dark) = (Color::new(0x7a, 0xae, 0xd5), Color::new(0x00, 0x55, 0x95));
        let rows = |x0: f64, x1: f64| -> Vec<Stitch> {
            (0..20).flat_map(|r| {
                let y = r as f64 * 0.25 * mm;
                let (a, b) = if r % 2 == 0 { (x0, x1) } else { (x1, x0) };
                [Stitch::tagged(Point::new(a * mm, y), Tags::AUTO_FILL_TOP), Stitch::tagged(Point::new(b * mm, y), Tags::AUTO_FILL_TOP)]
            }).collect()
        };
        let mut travel = vec![Stitch::at(Point::new(6.0 * mm, 0.0))];
        travel.extend((1..=8).map(|k| Stitch::tagged(Point::new((6.0 + k as f64) * mm, 2.0 * mm), Tags::AUTO_FILL | Tags::AUTO_FILL_TRAVEL)));
        let groups = [
            StitchGroup::with_stitches(dark, rows(0.0, 5.0)),
            StitchGroup::with_stitches(dark, travel),
            StitchGroup::with_stitches(light, rows(5.0, 10.0)),
        ];
        let f = FillThreads::from_groups(&groups, light, dark);
        let left = f.share(Point::new(2.0 * mm, 2.5 * mm)).unwrap();
        let right = f.share(Point::new(8.0 * mm, 2.5 * mm)).unwrap();
        assert!(left > 0.95, "left {left}");
        assert!(right < 0.05, "right {right}");
        assert!(f.share(Point::new(30.0 * mm, 30.0 * mm)).is_none());
    }
}
