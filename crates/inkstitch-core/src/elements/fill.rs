//! Fill element (port of `lib/elements/fill_stitch.py`, class `FillStitch`,
//! from Ink/Stitch v3.3.0, GPL-3.0-or-later).
//!
//! Turns a filled shape into stitch groups: it builds the shape from the
//! object's subpaths (largest as shell, the rest as holes, clipped and made
//! valid), splits it into polygons, and for each one stitches the tatami
//! underlay(s) and then the top layer with the selected fill method.

use super::Element;
use crate::design::Paint;
use crate::error::Result;
use crate::geom::{flatten, Point, Polyline, PIXELS_PER_MM};
use crate::kernel::{self, Geom, Geometry};
use crate::params::ParamAccess;
use crate::plan::{Stitch, StitchGroup, Tags};
use crate::stitches::circular_fill::{circular_fill, CircularParams};
use crate::stitches::relief_fill::{relief_fill, ReliefParams};
use crate::stitches::contour_fill;
use crate::stitches::cross_stitch::{self, CrossStitchParams};
use crate::stitches::fill::legacy_fill;
use crate::stitches::linear_gradient_fill::{linear_gradient_fill, Gradient, GradientParams};
use crate::stitches::meander_fill::{meander_fill, MeanderFailure, MeanderParams, NO_GRAPH_MESSAGE};
use crate::stitches::image_density::{density_map, DensityParams};
use crate::stitches::pooled_edge_fill::{pooled_edge_fill, PooledEdgeParams};
use crate::stitches::running_stitch::bean_stitch;
use crate::stitches::tartan_fill::{tartan_fill, TartanParams};
use crate::stitches::tatami_fill::{tatami_fill, TatamiParams};
use crate::tartan::{TartanSettings, TARTAN};
use crate::utils::geometry::multi_polygon_members;
use geos::Precision;

/// Fill parameters, read with the defaults and clamping of the Python
/// properties. Lengths are in px.
#[derive(Clone, Debug)]
pub struct FillParams {
    pub fill: bool,
    pub fill_method: String,
    pub contour_strategy: i64,
    pub join_style: i64,
    pub avoid_self_crossing: bool,
    pub clockwise: bool,
    pub smoothness: f64,
    pub expand: f64,
    pub gap_fill_rows: i64,
    pub angle: f64,
    pub max_stitch_length: f64,
    pub row_spacing: f64,
    pub end_row_spacing: Option<f64>,
    pub staggers: f64,
    pub skip_last: bool,
    pub flip: bool,
    pub reverse: bool,
    pub underpath: bool,
    pub running_stitch_length: f64,
    pub running_stitch_tolerance: f64,
    pub enable_random_stitch_length: bool,
    pub random_stitch_length_jitter: f64,
    pub repeats: i64,
    pub bean_stitch_repeats: Vec<i64>,
    pub pull_compensation_px: (f64, f64),
    pub pull_compensation_percent: (f64, f64),
    pub fill_underlay: bool,
    pub fill_underlay_angle: Vec<f64>,
    pub fill_underlay_row_spacing: f64,
    pub fill_underlay_max_stitch_length: f64,
    pub fill_underlay_inset: f64,
    pub fill_underlay_skip_last: bool,
    pub underlay_underpath: bool,
    pub random_seed: String,
    pub stop_at_ending_point: bool,
    pub meander_pattern: String,
    /// radians
    pub meander_angle: f64,
    /// `meander_scale`: the two percentages (at least 1 each) divided by 100
    pub meander_scale: (f64, f64),
    pub clip: bool,
    pub zigzag_spacing: f64,
    pub zigzag_width: f64,
    /// Pooled-edge fill (ours): the rim's thread colour, when set.
    pub pooled_edge_color: Option<crate::design::Color>,
    pub pooled_rim_width: f64,
    pub pooled_blotchiness: f64,
    pub pooled_blotch_size: f64,
    pub pooled_softness: f64,
    /// Whether holes cut by knock-out get a rim of their own.
    pub pooled_rim_around_holes: bool,
    /// Fractions (the settings are percentages).
    pub pooled_wash: f64,
    pub pooled_mottling: f64,
    pub pooled_settling: f64,
    /// Take the rim colour's share from an image layer.
    pub pooled_from_image: bool,
    pub pooled_image_detail: f64,
    pub pooled_image_contrast: f64,
    pub pooled_image_lightness: f64,
    pub pooled_image_overlap: bool,
    /// Leave the centre unsewn, so the fabric shows through.
    pub pooled_centre_unsewn: bool,
    /// With the centre unsewn: the faintest share of thread sewn (fraction).
    pub pooled_faintest: f64,
    /// Relief fill (ours): smoothing of the depth image, in pixels.
    pub relief_smoothing: f64,
    /// Relief fill (ours): smooth keeping steps in depth.
    pub relief_keep_edges: bool,
}

/// Names of the pooled-edge fill's parameters (ours, not Ink/Stitch's).
pub const POOLED_EDGE_FILL: &str = "pooled_edge_fill";
pub const POOLED_EDGE_COLOR: &str = "pooled_edge_color";
pub const POOLED_FROM_IMAGE: &str = "pooled_from_image";
/// Ours: ignore the image under objects sewn after the fill (and a margin).
pub const POOLED_IMAGE_IGNORE_ABOVE: &str = "pooled_image_ignore_above";
pub const POOLED_IMAGE_IGNORE_MARGIN: &str = "pooled_image_ignore_margin_mm";
pub const POOLED_IMAGE: &str = "pooled_image";
pub const POOLED_CENTRE_UNSEWN: &str = "pooled_centre_unsewn";

/// Relief fill (ours): rows that wrap round the form a depth image shows.
pub const RELIEF_FILL: &str = "relief_fill";
/// The depth image's layer name (or id); empty: a layer whose name has "depth" in it.
pub const RELIEF_IMAGE: &str = "relief_image";
pub const RELIEF_SMOOTHING: &str = "relief_smoothing_mm";
/// Ours: smooth the depth only across small differences, keeping its steps.
pub const RELIEF_KEEP_EDGES: &str = "relief_keep_edges";
/// Ours: leave out the depth under objects sewn after the fill (and a
/// margin), filling it in from the depth around them.
pub const RELIEF_IGNORE_ABOVE: &str = "relief_ignore_above";
pub const RELIEF_IGNORE_MARGIN: &str = "relief_ignore_margin_mm";

/// `FillStitch.gradient`: the object's linear gradient fill, if any.
pub fn gradient_of(el: &Element) -> Option<Gradient> {
    match &el.obj.fill {
        Some(Paint::LinearGradient { start, end, stops, .. }) => Some(Gradient { start: *start, end: *end, stops: stops.clone() }),
        _ => None,
    }
}

impl FillParams {
    pub fn read(el: &Element) -> FillParams {
        let angle = el.float_param("angle", 0.0).to_radians();
        let row_spacing = el.float_param("row_spacing_mm", 0.25).max(0.1 * PIXELS_PER_MM);
        let max_stitch_length = el.float_param("max_stitch_length_mm", 4.0).max(0.1 * PIXELS_PER_MM);
        let end_row_spacing = match el.get_float_param("end_row_spacing_mm", None) {
            Some(v) if v != 0.0 => Some(v.max(0.0)),
            _ => None,
        };
        let fill_method = el.get_str_param("fill_method", "tatami_fill").to_string();

        let default_underlay_angle = vec![angle + std::f64::consts::PI / 2.0];
        let fill_underlay_angle = match el.get_param("fill_underlay_angle") {
            Some(raw) => {
                let parsed: Option<Vec<f64>> = raw
                    .trim()
                    .split(' ')
                    .map(|a| a.strip_suffix(',').unwrap_or(a))
                    .map(|a| crate::params::parse_python_float(a).map(f64::to_radians))
                    .collect();
                parsed.unwrap_or(default_underlay_angle)
            }
            None => match &el.obj.fill {
                // `gradient_angle(node, gradient)` sees the gradient before its gradientTransform
                Some(Paint::LinearGradient { start, end, angle_line, .. }) if fill_method == "linear_gradient_fill" => {
                    let [a, b] = angle_line.unwrap_or([*start, *end]);
                    vec![-(b.y - a.y).atan2(b.x - a.x)]
                }
                _ => default_underlay_angle,
            },
        };

        let split_max0 = |(a, b): (f64, f64)| (a.max(0.0), b.max(0.0));
        let random_seed = match el.get_param("random_seed") {
            Some(s) => s.to_string(),
            None => el.id().to_string(),
        };

        FillParams {
            fill: el.get_boolean_param("fill", true),
            fill_method,
            contour_strategy: el.int_param("contour_strategy", 0),
            join_style: el.int_param("join_style", 0),
            avoid_self_crossing: el.get_boolean_param("avoid_self_crossing", false),
            clockwise: el.get_boolean_param("clockwise", true),
            smoothness: el.float_param("smoothness_mm", 0.0),
            expand: el.float_param("expand_mm", 0.0),
            gap_fill_rows: el.int_param("gap_fill_rows", 0),
            angle,
            max_stitch_length,
            row_spacing,
            end_row_spacing,
            staggers: el.float_param("staggers", 4.0),
            skip_last: el.get_boolean_param("skip_last", false),
            flip: el.get_boolean_param("flip", false),
            reverse: el.get_boolean_param("reverse", false),
            underpath: el.get_boolean_param("underpath", true),
            running_stitch_length: el.float_param("running_stitch_length_mm", 2.5).max(0.01),
            running_stitch_tolerance: el.float_param("running_stitch_tolerance_mm", 0.2).max(0.01),
            enable_random_stitch_length: el.get_boolean_param("enable_random_stitch_length", false),
            random_stitch_length_jitter: el.float_param("random_stitch_length_jitter_percent", 10.0).max(0.0) / 100.0,
            repeats: el.int_param("repeats", 1).max(1),
            bean_stitch_repeats: el.get_multiple_int_param("bean_stitch_repeats", "0").into_iter().map(|v| v as i64).collect(),
            pull_compensation_px: split_max0(el.get_split_mm_param_as_px("pull_compensation_mm", (0.0, 0.0))),
            pull_compensation_percent: split_max0(el.get_split_float_param("pull_compensation_percent", (0.0, 0.0))),
            fill_underlay: el.get_boolean_param("fill_underlay", true),
            fill_underlay_angle,
            fill_underlay_row_spacing: nonzero(el.get_float_param("fill_underlay_row_spacing_mm", None)).unwrap_or(row_spacing * 3.0),
            fill_underlay_max_stitch_length: nonzero(el.get_float_param("fill_underlay_max_stitch_length_mm", None)).unwrap_or(max_stitch_length),
            fill_underlay_inset: el.float_param("fill_underlay_inset_mm", 0.0),
            fill_underlay_skip_last: el.get_boolean_param("fill_underlay_skip_last", false),
            underlay_underpath: el.get_boolean_param("underlay_underpath", true),
            random_seed,
            stop_at_ending_point: el.get_boolean_param("stop_at_ending_point", false),
            meander_pattern: el.get_str_param("meander_pattern", crate::tiles::default_tile_id()).to_string(),
            meander_angle: el.float_param("meander_angle", 0.0).to_radians(),
            meander_scale: {
                let (x, y) = el.get_split_float_param("meander_scale_percent", (100.0, 100.0));
                (x.max(1.0) / 100.0, y.max(1.0) / 100.0)
            },
            clip: el.get_boolean_param("clip", false),
            zigzag_spacing: el.float_param("zigzag_spacing_mm", 0.0),
            zigzag_width: el.float_param("zigzag_width_mm", 3.0),
            pooled_edge_color: el.get_param(POOLED_EDGE_COLOR).and_then(crate::design::Color::from_hex),
            pooled_rim_width: el.float_param("pooled_rim_width_mm", 2.5).max(0.0),
            pooled_blotchiness: el.float_param("pooled_blotchiness_mm", 1.5).max(0.0),
            pooled_blotch_size: el.float_param("pooled_blotch_size_mm", 10.0).max(0.5 * PIXELS_PER_MM),
            pooled_softness: el.float_param("pooled_softness_mm", 3.0).max(0.0),
            pooled_rim_around_holes: el.get_boolean_param("pooled_rim_around_holes", false),
            pooled_wash: (el.float_param("pooled_wash_percent", 15.0) / 100.0).clamp(0.0, 1.0),
            pooled_mottling: (el.float_param("pooled_mottling_percent", 20.0) / 100.0).clamp(0.0, 1.0),
            pooled_settling: (el.float_param("pooled_settling_percent", 15.0) / 100.0).clamp(-1.0, 1.0),
            pooled_from_image: el.get_boolean_param(POOLED_FROM_IMAGE, false),
            pooled_image_detail: el.float_param("pooled_image_detail_mm", 1.0).max(0.1 * PIXELS_PER_MM),
            pooled_image_contrast: (el.float_param("pooled_image_contrast_percent", 100.0) / 100.0).max(0.0),
            pooled_image_lightness: (el.float_param("pooled_image_lightness_percent", 0.0) / 100.0).clamp(-1.0, 1.0),
            pooled_image_overlap: el.get_boolean_param("pooled_image_overlap", true),
            pooled_centre_unsewn: el.get_boolean_param(POOLED_CENTRE_UNSEWN, false),
            pooled_faintest: (el.float_param("pooled_faintest_percent", 30.0) / 100.0).clamp(0.0, 1.0),
            relief_smoothing: el.float_param(RELIEF_SMOOTHING, 1.5).max(0.0),
            relief_keep_edges: el.get_boolean_param(RELIEF_KEEP_EDGES, false),
        }
    }
}

/// Python `x or y` for an optional float.
fn nonzero(v: Option<f64>) -> Option<f64> {
    v.filter(|&x| x != 0.0)
}

/// `FillStitch.paths`: flattened subpaths, with degenerate ones (fewer than
/// three points) replaced by a tiny triangle.
fn fill_paths(el: &Element) -> Vec<Polyline> {
    let mut paths = el.paths();
    for path in &mut paths {
        if path.len() < 3 {
            let p = path.first().copied().unwrap_or_default();
            *path = vec![p, Point::new(p.x + 1.0, p.y), Point::new(p.x, p.y + 1.0)];
        }
    }
    paths
}

/// Shoelace area of a ring as shapely computes it (absolute value).
fn ring_area(points: &[Point]) -> Result<f64> {
    Ok(kernel::polygon(points, &[])?.area()?)
}

/// `FillStitch.original_shape`: the largest subpath as shell, the others as holes.
fn original_shape(el: &Element) -> Result<Geometry> {
    let mut paths = fill_paths(el);
    let mut keyed = Vec::with_capacity(paths.len());
    for p in paths.drain(..) {
        keyed.push((ring_area(&p)?, p));
    }
    // stable sort, descending by area
    keyed.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut it = keyed.into_iter().map(|(_, p)| p);
    let shell = it.next().unwrap_or_default();
    let holes: Vec<Polyline> = it.collect();
    let polygon = kernel::polygon(&shell, &holes)?;
    Ok(Geometry::create_multipolygon(vec![polygon])?)
}

/// The clip path as Ink/Stitch builds it (`lib/svg/clip.py`): rings with more
/// than three points, the largest as shell, made valid.
fn clip_shape(el: &Element) -> Result<Option<Geometry>> {
    let Some(clip) = &el.obj.clip else {
        return Ok(None);
    };
    let rings: Vec<Polyline> = flatten(clip).into_iter().filter(|r| r.len() > 3).collect();
    if rings.is_empty() {
        return Ok(None);
    }
    let mut keyed = Vec::with_capacity(rings.len());
    for r in rings {
        keyed.push((ring_area(&r)?, r));
    }
    keyed.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut it = keyed.into_iter().map(|(_, p)| p);
    let shell = it.next().unwrap_or_default();
    let holes: Vec<Polyline> = it.collect();
    Ok(Some(kernel::polygon(&shell, &holes)?.make_valid()?))
}

/// `FillStitch.shape`: the polygons to fill (area > 3 px²).
pub fn fill_shapes(el: &Element) -> Result<Vec<Geometry>> {
    let original = original_shape(el)?;
    let clipped = match clip_shape(el)? {
        None => original,
        Some(clip) => {
            let shape = original.make_valid()?;
            match clip.intersection(&shape) {
                Ok(g) => g,
                Err(_) => original,
            }
        }
    };
    let shape = if clipped.is_valid()? {
        clipped.set_precision(0.0000000001, Precision::ValidOutput)?
    } else {
        clipped.make_valid()?.set_precision(0.00000000001, Precision::ValidOutput)?
    };
    Ok(multi_polygon_members(&shape, 3.0)?)
}

pub fn shape(el: &Element) -> Result<Option<Geometry>> {
    let shapes = fill_shapes(el)?;
    if shapes.is_empty() {
        return Ok(None);
    }
    Ok(Some(Geometry::create_multipolygon(shapes)?))
}

pub fn first_stitch(el: &Element) -> Result<Option<Point>> {
    Ok(el.get_command("starting_point").map(|c| c.target_point))
}

pub fn uses_previous_stitch(el: &Element) -> bool {
    !el.has_command("starting_point")
}

pub fn uses_next_element(el: &Element) -> bool {
    !el.has_command("ending_point")
}

fn get_starting_point(el: &Element, previous: Option<&StitchGroup>) -> Option<Point> {
    if let Some(c) = el.get_command("starting_point") {
        Some(c.target_point)
    } else {
        previous.and_then(|g| g.stitches.last()).map(|s| s.point())
    }
}

fn get_ending_point(el: &Element, next_stitch: Option<Point>) -> Option<Point> {
    if let Some(c) = el.get_command("ending_point") {
        Some(c.target_point)
    } else {
        next_stitch
    }
}

/// `shrink_or_grow_shape(shape, amount)`: buffer, keeping the original if
/// the result is empty; the polygons of the result.
fn shrink_or_grow_shape(shape: &Geometry, amount: f64) -> Result<Vec<Geometry>> {
    let mut new_shape = Geom::clone(shape)?;
    if amount != 0.0 {
        new_shape = shape.buffer(amount, 16)?;
        if new_shape.is_empty()? {
            new_shape = Geom::clone(shape)?;
        }
    }
    Ok(multi_polygon_members(&new_shape, 0.0)?)
}

pub fn to_stitch_groups(el: &Element, last: Option<&StitchGroup>, next: Option<&Element>) -> Result<Vec<StitchGroup>> {
    let p = FillParams::read(el);
    let mut groups: Vec<StitchGroup> = Vec::new();
    if !p.fill {
        return Ok(groups);
    }
    match p.fill_method.as_str() {
        "cross_stitch" => return do_cross_stitch(el, last, next),
        // without a guide line Ink/Stitch falls back to tatami fill
        "guided_fill" if has_guide_line(el) => {
            return Err(el.fatal("fill method 'guided_fill' is not supported yet"));
        }
        _ => {}
    }

    // which groups are the lines of a tartan (`tartan_run`)
    let mut tartan_runs: Vec<bool> = Vec::new();
    let mut previous_group: Option<StitchGroup> = last.cloned();
    let start = get_starting_point(el, previous_group.as_ref());
    let final_end = get_ending_point(el, el.next_stitch(next)?);

    // sort shapes to get a nicer routing
    let shapes = sort_shapes(fill_shapes(el)?, start)?;

    let color = el.fill_color();
    // the pooled-edge fill sews its rim colour first, so its underlay is in that colour
    let underlay_color = if p.fill_method == POOLED_EDGE_FILL { p.pooled_edge_color.unwrap_or_else(|| darker(color)) } else { color };
    let lock_stitches = el.lock_stitches();
    let force_lock_stitches = el.force_lock_stitches();

    for (i, shape) in shapes.iter().enumerate() {
        let mut start = get_starting_point(el, previous_group.as_ref());
        let end = if i + 1 < shapes.len() { Some(kernel::nearest_points(shape, &shapes[i + 1])?.0) } else { final_end };

        // underlay would show through a pooled-edge fill's bare fabric
        let bare = p.fill_method == POOLED_EDGE_FILL && p.pooled_centre_unsewn;
        if p.fill_underlay && p.fill_method != "legacy_fill" && !bare {
            for underlay_shape in shrink_or_grow_shape(shape, -p.fill_underlay_inset)? {
                for &angle in &p.fill_underlay_angle {
                    let params = TatamiParams {
                        angle,
                        row_spacing: p.fill_underlay_row_spacing,
                        end_row_spacing: Some(p.fill_underlay_row_spacing),
                        max_stitch_length: p.fill_underlay_max_stitch_length,
                        running_stitch_length: p.running_stitch_length,
                        running_stitch_tolerance: p.running_stitch_tolerance,
                        staggers: p.staggers,
                        skip_last: p.fill_underlay_skip_last,
                        starting_point: start,
                        ending_point: None,
                        underpath: p.underlay_underpath,
                        ..TatamiParams::default()
                    };
                    let stitches = tatami_fill(&underlay_shape, &params)?;
                    let Some(last_stitch) = stitches.last().map(|s| s.point()) else {
                        return Err(el.fatal("fill underlay produced no stitches"));
                    };
                    let mut g = group(underlay_color, stitches, Tags::AUTO_FILL | Tags::AUTO_FILL_UNDERLAY);
                    g.lock_stitches = lock_stitches.clone();
                    groups.push(g);
                    start = Some(last_stitch);
                }
            }
        }

        // (Python reuses `i` for the index of the fill shape within this shape)
        for (i, fill_shape) in shrink_or_grow_shape(shape, p.expand)?.into_iter().enumerate() {
            let mut new_groups = match p.fill_method.as_str() {
                "legacy_fill" => {
                    let lists = legacy_fill(
                        &fill_shape,
                        p.angle,
                        p.row_spacing,
                        p.end_row_spacing,
                        p.max_stitch_length,
                        p.flip,
                        p.reverse,
                        p.staggers,
                        p.skip_last,
                    )?;
                    lists.into_iter().map(|l| group(color, l, Tags::LEGACY_FILL)).collect()
                }
                "linear_gradient_fill" => {
                    let params = GradientParams {
                        color,
                        angle: p.angle,
                        row_spacing: p.row_spacing,
                        max_stitch_length: p.max_stitch_length,
                        staggers: p.staggers,
                        running_stitch_length: p.running_stitch_length,
                        running_stitch_tolerance: p.running_stitch_tolerance,
                        enable_random_stitch_length: p.enable_random_stitch_length,
                        random_stitch_length_jitter: p.random_stitch_length_jitter,
                        random_seed: p.random_seed.clone(),
                        skip_last: p.skip_last,
                        fill_underlay: p.fill_underlay,
                        stop_at_ending_point: p.stop_at_ending_point,
                    };
                    let trim = el.has_command("trim") || el.trim_after();
                    linear_gradient_fill(&fill_shape, gradient_of(el).as_ref(), &params, start, end)?
                        .into_iter()
                        .map(|(c, stitches)| {
                            let mut g = group(c, stitches, Tags::LINEAR_GRADIENT_FILL | Tags::AUTO_FILL_TOP);
                            g.trim_after = trim;
                            g
                        })
                        .collect()
                }
                "tartan_fill" => {
                    let trim = el.has_command("trim") || el.trim_after();
                    tartan_runs.resize(groups.len(), false);
                    tartan_fill(&tartan_params(el, &p)?, &fill_shape, start, end)?
                        .into_iter()
                        .filter(|t| !t.stitches.is_empty())
                        .map(|t| {
                            tartan_runs.push(t.runs);
                            let mut g = group(t.color, t.stitches, Tags::AUTO_FILL_TOP);
                            g.trim_after = trim;
                            g
                        })
                        .collect()
                }
                "contour_fill" => vec![group(color, do_contour_fill(&p, &fill_shape, start)?, Tags::AUTO_FILL | Tags::AUTO_FILL_TOP)],
                POOLED_EDGE_FILL => {
                    let params = PooledEdgeParams {
                        row_spacing: p.row_spacing,
                        max_stitch_length: p.max_stitch_length,
                        tolerance: p.running_stitch_tolerance,
                        rim_width: p.pooled_rim_width,
                        blotchiness: p.pooled_blotchiness,
                        blotch_size: p.pooled_blotch_size,
                        softness: p.pooled_softness,
                        wash: p.pooled_wash,
                        mottling: p.pooled_mottling,
                        settling: p.pooled_settling,
                        // with the centre unsewn, every hop between strokes shows: fewer, longer strokes
                        min_arc: if p.pooled_centre_unsewn { 4.0 } else { 1.5 } * PIXELS_PER_MM,
                        join_style: p.join_style + 1,
                        seed: format!("{}-{}", p.random_seed, i),
                        unsewn: p.pooled_centre_unsewn,
                        faintest: p.pooled_faintest,
                        min_island: 10.0 * PIXELS_PER_MM,
                    };
                    let rim_color = p.pooled_edge_color.unwrap_or_else(|| darker(color));
                    // measure the rim from the outline before knock-out, unless asked not to
                    let original = match (&el.obj.knockout_original, p.pooled_rim_around_holes) {
                        (Some(path), false) => crate::prepare::fill_polygon(path),
                        _ => None,
                    };
                    let density = match (&el.obj.density_image, p.pooled_from_image) {
                        (Some(img), true) => {
                            let outline = el.obj.knockout_original.as_deref().and_then(crate::prepare::fill_polygon).or_else(|| crate::prepare::fill_polygon(&el.obj.path));
                            let ignore = el.obj.density_mask.as_deref().and_then(|m| crate::prepare::density_mask_geometry(m));
                            match outline {
                                Some(outline) => density_map(
                                    img,
                                    &outline,
                                    &fill_shape,
                                    ignore.as_ref(),
                                    &DensityParams {
                                        light: color,
                                        dark: rim_color,
                                        detail: p.pooled_image_detail,
                                        contrast: p.pooled_image_contrast,
                                        lightness: p.pooled_image_lightness,
                                        overlap: if p.pooled_centre_unsewn { 0.0 } else { thread_overlap(&p) },
                                        light_is_paper: p.pooled_centre_unsewn,
                                    },
                                )?,
                                None => None,
                            }
                        }
                        _ => None,
                    };
                    let out = pooled_edge_fill(&fill_shape, &params, start, original.as_ref(), density.as_ref())?;
                    // rim colour first (after its underlay), centre colour on top; travel is tagged as such
                    let paths = out.rim.into_iter().zip(out.rim_travel).map(|s| (rim_color, s)).chain(out.centre.into_iter().zip(out.centre_travel).map(|s| (color, s)));
                    let mut groups: Vec<StitchGroup> = paths
                        .map(|(c, (pts, travel))| {
                            let mut g = group(c, pts.into_iter().map(Stitch::at).collect(), Tags::AUTO_FILL | Tags::AUTO_FILL_TOP);
                            for (st, t) in g.stitches.iter_mut().zip(travel) {
                                if t {
                                    st.tags = Tags::AUTO_FILL | Tags::AUTO_FILL_TRAVEL;
                                }
                            }
                            g
                        })
                        .collect();
                    // with the centre unsewn, a jump between paths would lie
                    // across bare fabric: cut it
                    if p.pooled_centre_unsewn {
                        let n = groups.len();
                        for g in groups.iter_mut().take(n.saturating_sub(1)) {
                            g.trim_after = true;
                        }
                    }
                    groups
                }
                "meander_fill" => {
                    let params = MeanderParams {
                        pattern: &p.meander_pattern,
                        scale: p.meander_scale,
                        angle: p.meander_angle,
                        smoothness: p.smoothness,
                        zigzag_spacing: p.zigzag_spacing,
                        zigzag_width: p.zigzag_width,
                        clip: p.clip,
                        running_stitch_length: p.running_stitch_length,
                        running_stitch_tolerance: p.running_stitch_tolerance,
                        bean_stitch_repeats: &p.bean_stitch_repeats,
                        repeats: p.repeats,
                        random_seed: &p.random_seed,
                    };
                    let stitches = match meander_fill(&params, &fill_shape, shape, i, start, end)? {
                        Ok(s) => s,
                        Err(MeanderFailure::NoGraph) => return Err(el.fatal(NO_GRAPH_MESSAGE)),
                    };
                    vec![group(color, stitches.into_iter().map(Stitch::at).collect(), Tags::MEANDER_FILL)]
                }
                RELIEF_FILL if el.obj.density_image.is_some() => {
                    let img = el.obj.density_image.as_ref().unwrap();
                    let params = ReliefParams {
                        row_spacing: p.row_spacing,
                        stitch_length: p.max_stitch_length,
                        staggers: p.staggers,
                        running_stitch_length: p.running_stitch_length,
                        running_stitch_tolerance: p.running_stitch_tolerance,
                        smoothing: p.relief_smoothing,
                        keep_edges: p.relief_keep_edges,
                        skip_last: p.skip_last,
                        starting_point: start,
                        ending_point: end,
                        underpath: p.underpath,
                    };
                    let ignore = el.obj.density_mask.as_deref().and_then(|m| crate::prepare::density_mask_geometry(m));
                    let (stitches, _) = relief_fill(&fill_shape, img, ignore.as_ref(), &params)?;
                    vec![group(color, stitches, Tags::AUTO_FILL | Tags::AUTO_FILL_TOP)]
                }
                "circular_fill" => {
                    // shapely: Point(*command.target_point), or shape.centroid (which
                    // keeps the shape's precision model)
                    let target = match el.get_command("target_point") {
                        Some(c) => kernel::point(c.target_point)?,
                        None => fill_shape.get_centroid()?,
                    };
                    let params = CircularParams {
                        angle: p.angle,
                        row_spacing: p.row_spacing,
                        end_row_spacing: p.end_row_spacing,
                        staggers: p.staggers,
                        running_stitch_length: p.running_stitch_length,
                        running_stitch_tolerance: p.running_stitch_tolerance,
                        bean_stitch_repeats: p.bean_stitch_repeats.clone(),
                        repeats: p.repeats,
                        skip_last: p.skip_last,
                        starting_point: start,
                        ending_point: end,
                        underpath: p.underpath,
                        enable_random_stitch_length: p.enable_random_stitch_length,
                        random_sigma: p.random_stitch_length_jitter,
                        random_seed: p.random_seed.clone(),
                    };
                    let stitches = circular_fill(&fill_shape, &target, &params)?;
                    vec![group(color, stitches, Tags::CIRCULAR_FILL)]
                }
                _ => {
                    let params = TatamiParams {
                        angle: p.angle,
                        row_spacing: p.row_spacing,
                        end_row_spacing: p.end_row_spacing,
                        max_stitch_length: p.max_stitch_length,
                        running_stitch_length: p.running_stitch_length,
                        running_stitch_tolerance: p.running_stitch_tolerance,
                        staggers: p.staggers,
                        skip_last: p.skip_last,
                        starting_point: start,
                        ending_point: end,
                        underpath: p.underpath,
                        gap_fill_rows: p.gap_fill_rows,
                        enable_random_stitch_length: p.enable_random_stitch_length,
                        random_sigma: p.random_stitch_length_jitter,
                        random_seed: p.random_seed.clone(),
                        pull_compensation_px: p.pull_compensation_px,
                        pull_compensation_percent: (p.pull_compensation_percent.0 / 100.0, p.pull_compensation_percent.1 / 100.0),
                    };
                    vec![group(color, tatami_fill(&fill_shape, &params)?, Tags::AUTO_FILL | Tags::AUTO_FILL_TOP)]
                }
            };
            for g in &mut new_groups {
                g.lock_stitches = lock_stitches.clone();
                g.force_lock_stitches = force_lock_stitches;
            }
            groups.extend(new_groups);
            if let Some(g) = groups.last() {
                previous_group = Some(g.clone());
            }
        }
    }

    if shapes.len() > 1 && p.fill_method == "linear_gradient_fill" {
        color_sort(&mut groups);
    }
    // the lines of a tartan stay on top of its fills
    if shapes.len() > 1 && p.fill_method == "tartan_fill" {
        let mut lines = Vec::new();
        let mut fills = Vec::new();
        for (i, g) in groups.into_iter().enumerate() {
            if tartan_runs.get(i) == Some(&true) { &mut lines } else { &mut fills }.push(g);
        }
        color_sort(&mut fills);
        color_sort(&mut lines);
        fills.extend(lines);
        groups = fills;
    }
    Ok(groups)
}

/// `color_sort(stitch_groups)`: stable, by each colour's first appearance.
fn color_sort(groups: &mut [StitchGroup]) {
    let colors: Vec<crate::design::Color> = groups.iter().map(|g| g.color).collect();
    groups.sort_by_key(|g| colors.iter().position(|&c| c == g.color));
}

/// The tartan of an object: its settings (Ink/Stitch's default ones where it
/// has none).
pub fn tartan_settings(el: &Element) -> Result<TartanSettings> {
    TartanSettings::parse(el.obj.params.get(TARTAN).map(String::as_str)).ok_or_else(|| el.fatal("the tartan settings of this object cannot be read"))
}

fn tartan_params(el: &Element, p: &FillParams) -> Result<TartanParams> {
    Ok(TartanParams {
        settings: tartan_settings(el)?,
        tartan_angle: el.float_param("tartan_angle", -45.0),
        angle: p.angle,
        row_spacing: p.row_spacing,
        max_stitch_length: p.max_stitch_length,
        staggers: p.staggers,
        running_stitch_length: p.running_stitch_length,
        running_stitch_tolerance: p.running_stitch_tolerance,
        rows_per_thread: el.int_param("rows_per_thread", 2).clamp(1, 1_000_000) as usize,
        herringbone_width: el.float_param("herringbone_width_mm", 0.0),
        bean_stitch_repeats: p.bean_stitch_repeats.clone(),
        skip_last: p.skip_last,
        stop_at_ending_point: p.stop_at_ending_point,
    })
}

/// The cross stitch settings, with the defaults and limits of the Python
/// properties.
pub fn cross_stitch_params(el: &Element) -> CrossStitchParams {
    let at_least = |(a, b): (f64, f64), min: f64| (a.max(min), b.max(min));
    let center = |axis: &str| el.get_float_param(axis, None);
    CrossStitchParams {
        method: el.get_str_param("cross_stitch_method", "simple_cross").to_string(),
        thread_count: el.int_param("cross_thread_count", 4),
        pattern_size: at_least(el.get_split_mm_param_as_px("pattern_size_mm", (3.0, 3.0)), 0.1 * PIXELS_PER_MM),
        canvas_grid_origin: el.get_boolean_param("canvas_grid_origin", true),
        offset: at_least(el.get_split_mm_param_as_px("cross_offset_mm", (0.0, 0.0)), 0.0),
        rotation: el.float_param("cross_rotation", 0.0),
        coverage: el.int_param("fill_coverage", 50).max(1) as f64,
        max_stitch_length: el.float_param("max_cross_stitch_length_mm", 11.0).max(0.1 * PIXELS_PER_MM),
        transform_center: center("inkscape:transform-center-x").zip(center("inkscape:transform-center-y")),
    }
}

/// `_prepare_cross_stitch_shape(start)`: the expanded shape's polygons, in
/// sewing order.
pub fn cross_stitch_shapes(el: &Element, start: Option<Point>) -> Result<Vec<Geometry>> {
    let Some(shape) = shape(el)? else {
        return Ok(Vec::new());
    };
    let expanded = Geometry::create_multipolygon(shrink_or_grow_shape(&shape, el.float_param("expand_mm", 0.0))?)?;
    sort_shapes(multi_polygon_members(&expanded.make_valid()?, 0.0)?, start)
}

/// Shapes by their distance from the starting point, or from left to right.
fn sort_shapes(shapes: Vec<Geometry>, start: Option<Point>) -> Result<Vec<Geometry>> {
    let start = start.map(kernel::point).transpose()?;
    let mut keyed: Vec<(f64, Geometry)> = Vec::with_capacity(shapes.len());
    for s in shapes {
        let key = match &start {
            Some(sp) => s.distance(sp)?,
            None => kernel::bounds(&s)?.0,
        };
        keyed.push((key, s));
    }
    keyed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    Ok(keyed.into_iter().map(|s| s.1).collect())
}

/// `do_cross_stitch(previous_stitch_group, start, end)`.
fn do_cross_stitch(el: &Element, last: Option<&StitchGroup>, next: Option<&Element>) -> Result<Vec<StitchGroup>> {
    let params = cross_stitch_params(el);
    let final_end = get_ending_point(el, el.next_stitch(next)?);
    let shapes = cross_stitch_shapes(el, get_starting_point(el, last))?;
    let mut groups: Vec<StitchGroup> = Vec::new();
    for (i, shape) in shapes.iter().enumerate() {
        let start = get_starting_point(el, groups.last().or(last));
        let end = match shapes.get(i + 1) {
            Some(next) => Some(kernel::nearest_points(shape, next)?.0),
            None => final_end,
        };
        for stitches in cross_stitch::cross_stitch(&params, shape, start, end)? {
            let mut g = StitchGroup::with_stitches(el.fill_color(), stitches);
            g.lock_stitches = el.lock_stitches();
            g.force_lock_stitches = el.force_lock_stitches();
            groups.push(g);
        }
    }
    Ok(groups)
}

/// `get_guide_lines()` is not None: a guide-line marker with a stroke.
fn has_guide_line(el: &Element) -> bool {
    el.obj.markers.iter().any(|m| m.kind == "guide-line" && m.has_stroke && !m.path.is_empty())
}

/// How much of a ring the next ring covers: 40 wt thread lies about 0.4 mm
/// wide (0 when the image-density overlap allowance is off).
pub(crate) fn thread_overlap(p: &FillParams) -> f64 {
    if !p.pooled_image_overlap {
        return 0.0;
    }
    let thread = 0.4 * PIXELS_PER_MM;
    ((thread - p.row_spacing) / p.row_spacing).max(0.0)
}

/// The pooled-edge rim colour when none is set: the fill colour, darkened.
pub(crate) fn darker(c: crate::design::Color) -> crate::design::Color {
    let k = |v: u8| (v as f64 * 0.6).round() as u8;
    crate::design::Color::new(k(c.r), k(c.g), k(c.b))
}

fn group(color: crate::design::Color, stitches: Vec<Stitch>, tags: Tags) -> StitchGroup {
    let mut g = StitchGroup::with_stitches(color, stitches);
    g.add_tags(tags);
    g
}

fn do_contour_fill(p: &FillParams, polygon: &Geometry, starting_point: Option<Point>) -> Result<Vec<Stitch>> {
    let starting_point = starting_point.unwrap_or(Point::new(0.0, 0.0));
    let mut tree = contour_fill::offset_polygon(polygon, p.row_spacing, p.join_style + 1, p.clockwise)?;
    let mut stitches: Vec<Point> = match p.contour_strategy {
        0 => contour_fill::inner_to_outer(
            &mut tree,
            polygon,
            p.row_spacing,
            p.max_stitch_length,
            p.running_stitch_tolerance,
            p.smoothness,
            starting_point,
            p.avoid_self_crossing,
            p.enable_random_stitch_length,
            p.random_stitch_length_jitter,
            &p.random_seed,
        )?,
        1 => contour_fill::single_spiral(
            &mut tree,
            p.max_stitch_length,
            p.running_stitch_tolerance,
            starting_point,
            p.enable_random_stitch_length,
            p.random_stitch_length_jitter,
            &p.random_seed,
        )?,
        2 => contour_fill::double_spiral(
            &mut tree,
            p.max_stitch_length,
            p.running_stitch_tolerance,
            starting_point,
            p.enable_random_stitch_length,
            p.random_stitch_length_jitter,
            &p.random_seed,
        )?,
        _ => Vec::new(),
    };
    stitches = bean_stitch(&stitches, &p.bean_stitch_repeats);
    for i in 1..p.repeats {
        if i % 2 == 1 {
            let rev: Vec<Point> = stitches.iter().rev().copied().collect();
            stitches.extend(rev);
        } else {
            let copy = stitches.clone();
            stitches.extend(copy);
        }
    }
    Ok(stitches.into_iter().map(Stitch::at).collect())
}
