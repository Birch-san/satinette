//! Ripple stitch: copies of a path that shrink towards a target point, run
//! along a guide line, or fill the space between two rails.
//!
//! Port of `lib/stitches/ripple_stitch.py` of Ink/Stitch v3.3.0
//! (<https://inkstitch.org>, GPL-3.0-or-later; © the Ink/Stitch authors).
//!
//! Ripple stitch is allowed to cross itself and doesn't care about an equal
//! distance of lines. It is meant to be used with light (not dense)
//! stitching. Closed shapes are filled with a spiral, open shapes are
//! stitched back and forth. If there is only one (open) line or a closed
//! shape the target point is used; with more subpaths the ripple is
//! interpolated between the rails of the satin column they describe.
//!
//! NOT PORTED YET (they need the satin column and the tatami fill graph,
//! which other modules provide): ripples between satin rails (a stroke with
//! several subpaths), satin column guide lines, and the re-routing of a
//! clipped ripple. Those cases return an element error rather than wrong
//! stitches.

use crate::elements::stroke::{GuideLine, Stroke};
use crate::error::Result;
use crate::geom::Point;
use crate::stitches::running_stitch::{even_running_stitch, py_mod, running_stitch, running_stitch_with};
use crate::utils::geometry::{line_interpolate, line_interpolate_normalized, line_length, segmentize};
use crate::utils::prng;

type HelperLines = Vec<Vec<Point>>;

/// `ripple_stitch(stroke)`: the stitches of each resulting stitch group.
pub fn ripple_stitch(stroke: &Stroke) -> Result<Vec<Vec<Point>>> {
    let unclipped = stroke.line_strings(false)?;
    if unclipped.iter().map(|l| line_length(l)).sum::<f64>() < 0.1 {
        return Ok(Vec::new());
    }

    let (is_linear, helper_lines, grid_lines) = get_helper_lines(stroke, &unclipped)?;
    let grid_lines = grid_lines.as_ref().unwrap_or(&helper_lines);

    if helper_lines.is_empty() {
        return Ok(Vec::new());
    }

    let num_lines = helper_lines[0].len();
    let skip_start = adjust_skip(stroke, num_lines, stroke.skip_start());
    let skip_end = adjust_skip(stroke, num_lines, stroke.skip_end());

    let lines = get_ripple_lines(&helper_lines, skip_start, skip_end);
    let mut stitches = get_stitches(stroke, is_linear, lines, skip_start)?;

    if stroke.reverse() {
        stitches.reverse();
    }

    get_stitch_groups(stroke, stitches, grid_lines, skip_start, skip_end, is_linear)
}

fn get_stitch_groups(stroke: &Stroke, stitches: Vec<Point>, grid_lines: &HelperLines, skip_start: usize, skip_end: usize, is_linear: bool) -> Result<Vec<Vec<Point>>> {
    let grid_size = stroke.grid_size();
    let remove_end_travel = grid_size == 0.0;
    let last_stitch = stitches.last().copied();

    let mut stitch_groups = route_clipped_stitches(stroke, stitches, true, remove_end_travel, None)?;

    let repeats = stroke.repeats();
    if repeats > 1 {
        stitch_groups = stitch_groups.into_iter().map(|g| repeat_coords(g, repeats)).collect();
    }

    if grid_size != 0.0 {
        if let (Some(last_stitch), Some(start)) = (last_stitch, stitch_groups.last().and_then(|g| g.last().copied())) {
            let grid_stitches = do_grid(stroke, grid_lines, skip_start, skip_end, is_linear, last_stitch)?;
            stitch_groups.extend(route_clipped_stitches(stroke, grid_stitches, false, true, Some(start))?);
        }
        if stroke.grid_first() {
            for group in &mut stitch_groups {
                group.reverse();
            }
            stitch_groups.reverse();
        }
    }

    Ok(stitch_groups)
}

fn route_clipped_stitches(
    stroke: &Stroke,
    stitches: Vec<Point>,
    _remove_start_travel: bool,
    _remove_end_travel: bool,
    _starting_point: Option<Point>,
) -> Result<Vec<Vec<Point>>> {
    if stitches.is_empty() {
        return Ok(Vec::new());
    }
    if stroke.clip_shape()?.is_none() {
        return Ok(vec![stitches]);
    }
    Err(stroke.el.fatal("clipped ripple stitches are not supported yet (they need the fill stitch router)"))
}

fn get_stitches(stroke: &Stroke, is_linear: bool, lines: HelperLines, skip_start: usize) -> Result<Vec<Point>> {
    let running_stitch_length = stroke.running_stitch_length();
    if stroke.manual_pattern_placement() {
        let flip_copies = stroke.flip_copies();
        // shapely broadcasts the list of lengths; the first geometry is used
        let max_segment_length = running_stitch_length.first().copied().unwrap_or(f64::INFINITY);
        let mut stitches: Vec<Point> = Vec::new();
        for (i, mut line) in lines.into_iter().enumerate() {
            if i % 2 == 0 && flip_copies {
                line.reverse();
            }
            if let (Some(&last), Some(&first)) = (stitches.last(), line.first()) {
                // even though this is manual stitch placement, we do not want
                // the connector lines to exceed the running stitch length
                // value so let's add some points
                let points = segmentize(&[last, first], max_segment_length);
                if points.len() > 2 {
                    stitches.extend_from_slice(&points[1..points.len() - 1]);
                }
            }
            stitches.extend(line);
        }
        return Ok(stitches);
    }
    if is_linear && stroke.flip_copies() {
        get_staggered_stitches(stroke, lines, skip_start)
    } else {
        let points: Vec<Point> = lines.into_iter().flatten().collect();
        running_stitch(
            &points,
            &running_stitch_length,
            stroke.running_stitch_tolerance(),
            stroke.enable_random_stitch_length(),
            stroke.random_stitch_length_jitter(),
            stroke.random_seed(),
        )
    }
}

fn get_staggered_stitches(stroke: &Stroke, lines: HelperLines, skip_start: usize) -> Result<Vec<Point>> {
    let mut stitches: Vec<Point> = Vec::new();
    let stitch_length = stroke.running_stitch_length();
    let tolerance = stroke.running_stitch_tolerance();
    let is_random = stroke.enable_random_stitch_length();
    let length_sigma = stroke.random_stitch_length_jitter();
    let random_seed = stroke.random_seed();
    let join_style = stroke.join_style();
    let flip_copies = stroke.flip_copies();
    let staggers = stroke.staggers();
    let mut last_point: Option<Point> = None;
    for (i, mut line) in lines.into_iter().enumerate() {
        if line.len() == 1 {
            continue;
        }
        let (Some(&line_first), Some(&line_last)) = (line.first(), line.last()) else {
            continue;
        };
        let mut connector: Vec<Point> = Vec::new();
        if let (Some(last_point), 0) = (last_point, join_style) {
            let first_point = if i % 2 == 0 || !flip_copies { line_first } else { line_last };
            let c = even_running_stitch(&[last_point, first_point], &stitch_length, tolerance)?;
            if c.len() > 2 {
                connector.extend_from_slice(&c[1..c.len() - 1]);
            }
        }
        let should_reverse = match join_style {
            0 => i % 2 == 1,
            1 => (i + skip_start) % 2 == 1,
            other => return Err(stroke.el.fatal(format!("unknown ripple join style {other}"))),
        };

        let seed = prng::join_seed(random_seed, i);
        let stitched_line = if staggers == 0.0 {
            if should_reverse && flip_copies {
                line.reverse();
            }
            running_stitch(&line, &stitch_length, tolerance, is_random, length_sigma, &seed)?
        } else {
            let mut stitched = apply_stagger(&line, &stitch_length, staggers, i, tolerance, is_random, length_sigma, &seed)?;
            if should_reverse && flip_copies {
                stitched.reverse();
            }
            stitched
        };
        if stitched_line.is_empty() {
            continue;
        }

        stitches.extend(connector);
        last_point = stitched_line.last().copied();
        stitches.extend(stitched_line);
    }
    Ok(stitches)
}

/// `apply_stagger`: stitch a row whose stitch positions are shifted by a
/// fraction of the stitch length that depends on the row number.
#[allow(clippy::too_many_arguments)]
fn apply_stagger(
    line: &[Point],
    stitch_length: &[f64],
    num_staggers: f64,
    row_num: usize,
    tolerance: f64,
    is_random: bool,
    stitch_length_sigma: f64,
    random_seed: &str,
) -> Result<Vec<Point>> {
    // sanity check to avoid division by zero.
    let num_staggers = if num_staggers == 0.0 { 1.0 } else { num_staggers };
    let start = py_mod(row_num as f64 / num_staggers, 1.0) * stitch_length.iter().sum::<f64>();
    let first_segment = &line[..line.len().min(2)];
    let segment_length = line_length(first_segment).max(0.1);
    let target_length = segment_length + 2.0 * start;
    let scale_factor = target_length / segment_length;
    // shapely.affinity.scale about the centre of the segment's bounding box
    let (a, b) = (first_segment[0], first_segment[first_segment.len() - 1]);
    let origin = Point::new((a.x.min(b.x) + a.x.max(b.x)) / 2.0, (a.y.min(b.y) + a.y.max(b.y)) / 2.0);
    let extended_start = affine(a, [scale_factor, 0.0, 0.0, scale_factor, origin.x - origin.x * scale_factor, origin.y - origin.y * scale_factor]);

    let mut extended = Vec::with_capacity(line.len() + 1);
    extended.push(extended_start);
    extended.extend_from_slice(line);
    let stitched_row = running_stitch_with(&extended, stitch_length, tolerance, is_random, stitch_length_sigma, random_seed, 0.0, true)?;
    if stitched_row.len() <= 1 {
        return Ok(Vec::new());
    }
    Ok(substring_to_end(&stitched_row, start))
}

/// `shapely.ops.substring(line, start, line.length)`.
fn substring_to_end(line: &[Point], start_dist: f64) -> Vec<Point> {
    let end_dist = line_length(line);
    let start_point = line_interpolate(line, start_dist);
    if start_dist >= end_dist {
        // degenerate: a single point (shapely swaps the ends when
        // start > end; that cannot happen for a stagger offset shorter than
        // the row)
        return vec![line_interpolate(line, end_dist)];
    }
    let mut vertex_list = vec![start_point];
    let mut current_distance = 0.0;
    for w in line.windows(2) {
        if start_dist < current_distance && current_distance < end_dist {
            vertex_list.push(w[0]);
        } else if current_distance >= end_dist {
            break;
        }
        current_distance += ((w[1].x - w[0].x).powi(2) + (w[1].y - w[0].y).powi(2)).sqrt();
    }
    vertex_list.push(line_interpolate(line, end_dist));
    vertex_list
}

fn adjust_skip(stroke: &Stroke, num_lines: usize, skip: usize) -> usize {
    if stroke.skip_start() + stroke.skip_end() >= num_lines {
        0
    } else {
        skip
    }
}

fn get_ripple_lines(helper_lines: &HelperLines, skip_start: usize, skip_end: usize) -> HelperLines {
    let num = helper_lines[0].len();
    let mut lines = Vec::new();
    for point_num in skip_start..num.saturating_sub(skip_end) {
        lines.push(helper_lines.iter().filter_map(|line| line.get(point_num).copied()).collect());
    }
    lines
}

fn get_satin_line_count(stroke: &Stroke, pairs: impl Iterator<Item = (Point, Point)>) -> Result<i64> {
    let num_lines = match stroke.min_line_dist().filter(|d| *d != 0.0) {
        None => stroke.line_count(),
        Some(min_line_dist) => {
            let mut shortest_line_len = 0.0;
            for (point0, point1) in pairs {
                let length = point0.distance(point1);
                if shortest_line_len == 0.0 || length < shortest_line_len {
                    shortest_line_len = length;
                }
            }
            (shortest_line_len / min_line_dist).ceil() as i64
        }
    };
    line_count_adjust(stroke, num_lines)
}

fn get_target_line_count(stroke: &Stroke, target: Point, outline: &[Point]) -> Result<i64> {
    get_satin_line_count(stroke, outline.iter().map(|&p| (p, target)))
}

fn get_guided_line_count(stroke: &Stroke, guide_line_length: f64) -> Result<i64> {
    let num_lines = match stroke.min_line_dist().filter(|d| *d != 0.0) {
        None => stroke.line_count(),
        Some(min_line_dist) => (guide_line_length / min_line_dist).ceil() as i64,
    };
    line_count_adjust(stroke, num_lines)
}

fn line_count_adjust(stroke: &Stroke, mut num_lines: i64) -> Result<i64> {
    if stroke.min_line_dist().is_some_and(|d| d != 0.0) && stroke.line_count().rem_euclid(2) != num_lines.rem_euclid(2) {
        // We want the line count always to be either even or odd - depending
        // on the line count value. So that the end point stays the same even
        // if the design is resized. This is necessary to enable the user to
        // carefully plan the output and connect the end point to the
        // following object
        num_lines -= 1;
    }
    // ensure minimum line count
    num_lines = num_lines.max(1);
    if stroke.is_closed_unclipped()? || stroke.join_style() == 1 {
        // for flat join styles we need to add an other line
        num_lines += 1;
    }
    Ok(num_lines)
}

/// Returns `(is_linear, helper_lines, grid_lines)`; `grid_lines` is `None`
/// when it is the same as the helper lines.
fn get_helper_lines(stroke: &Stroke, lines: &[Vec<Point>]) -> Result<(bool, HelperLines, Option<HelperLines>)> {
    if lines.len() > 1 {
        return Err(stroke.el.fatal("ripple stitches between satin rails (a stroke with several subpaths) are not supported yet"));
    }
    let Some(line) = lines.first() else {
        return Ok((true, Vec::new(), None));
    };
    let outline: Vec<Point> = if stroke.manual_pattern_placement() {
        stroke.node_paths().into_iter().next().unwrap_or_default()
    } else {
        let grid_size = stroke.grid_size();
        let stitch_len_list = if grid_size > 0.0 { vec![grid_size] } else { stroke.running_stitch_length() };
        even_running_stitch(line, &stitch_len_list, stroke.running_stitch_tolerance())?
    };
    if outline.len() < 2 {
        return Err(stroke.el.fatal("the ripple outline has fewer than two points"));
    }

    if stroke.is_closed_unclipped()? {
        let helper_lines = get_circular_ripple_helper_lines(stroke, &outline)?;
        Ok((false, helper_lines, None))
    } else if stroke.join_style() == 1 {
        let helper_lines = get_point_style_linear_helper_lines(stroke, &outline)?;
        Ok((true, helper_lines, None))
    } else {
        let helper_lines = get_linear_ripple_helper_lines(stroke, &outline)?;
        Ok((true, helper_lines, None))
    }
}

fn converge_helper_line_points(mut helper_lines: HelperLines, point_edge: bool, flip_copies: bool) -> HelperLines {
    let num_lines = helper_lines.len();
    let steps = get_steps(num_lines, 0.0, 1.0, 1.0, false);
    for (i, line) in helper_lines.iter_mut().enumerate() {
        let mut points = Vec::with_capacity(line.len().saturating_sub(1));
        for j in 0..line.len().saturating_sub(1) {
            let step = if point_edge && j % 2 == 1 && flip_copies { steps[num_lines - 1 - i] } else { steps[i] };
            points.push(line[j] * (1.0 - step) + line[j + 1] * step);
        }
        *line = points;
    }
    helper_lines
}

fn get_circular_ripple_helper_lines(stroke: &Stroke, outline: &[Point]) -> Result<HelperLines> {
    let helper_lines = get_linear_ripple_helper_lines(stroke, outline)?;
    // Now we want to adjust the helper lines to make a spiral.
    Ok(converge_helper_line_points(helper_lines, false, true))
}

fn get_point_style_linear_helper_lines(stroke: &Stroke, outline: &[Point]) -> Result<HelperLines> {
    let helper_lines = get_linear_ripple_helper_lines(stroke, outline)?;
    Ok(converge_helper_line_points(helper_lines, true, true))
}

fn get_linear_ripple_helper_lines(stroke: &Stroke, outline: &[Point]) -> Result<HelperLines> {
    let grid_size = stroke.grid_size();
    let max_dist = if grid_size > 0.0 { vec![grid_size] } else { stroke.running_stitch_length() };

    // an empty stroke guide line counts as no guide line
    let has_guide_line = match stroke.get_guide_line(false) {
        None => false,
        Some(GuideLine::Satin(_)) => true,
        Some(GuideLine::Stroke(lines)) => lines.iter().any(|l| !l.is_empty()),
    };
    if has_guide_line {
        get_guided_helper_lines(stroke, outline, &max_dist)
    } else {
        target_point_helper_lines(stroke, outline)
    }
}

fn target_point_helper_lines(stroke: &Stroke, outline: &[Point]) -> Result<HelperLines> {
    let target = stroke.get_ripple_target()?;
    let count = get_target_line_count(stroke, target, outline)?;
    let steps = get_steps(count.max(0) as usize, 0.0, 1.0, stroke.exponent(), stroke.flip_exponent());
    let mut helper_lines = Vec::with_capacity(outline.len());
    for &point in outline {
        let line = [point, target];
        helper_lines.push(steps.iter().map(|&step| line_interpolate_normalized(&line, step)).collect());
    }
    Ok(helper_lines)
}

fn adjust_helper_lines_for_grid(mut grid: HelperLines, last_stitch: Point) -> Option<HelperLines> {
    // check which end of the grid is nearest to the last stitch
    // and adjust grid accordingly
    let first = grid.first()?;
    let last = grid.last()?;
    let distances = [first.first()?.distance(last_stitch), first.last()?.distance(last_stitch), last.first()?.distance(last_stitch), last.last()?.distance(last_stitch)];
    let mut nearest = 0;
    for (i, d) in distances.iter().enumerate() {
        if *d < distances[nearest] {
            nearest = i;
        }
    }
    if nearest == 1 || nearest == 3 {
        for line in &mut grid {
            line.reverse();
        }
    }
    if nearest == 2 || nearest == 3 {
        grid.reverse();
    }
    Some(grid)
}

fn do_grid(stroke: &Stroke, helper_lines: &HelperLines, skip_start: usize, skip_end: usize, is_linear: bool, last_stitch: Point) -> Result<Vec<Point>> {
    let reverse_odd = is_linear && !stroke.flip_copies() && stroke.join_style() == 0;
    let mut grid = Vec::with_capacity(helper_lines.len());
    for (i, helper) in helper_lines.iter().enumerate() {
        let end = helper.len().saturating_sub(skip_end);
        let mut points: Vec<Point> = if skip_start < end { helper[skip_start..end].to_vec() } else { Vec::new() };
        if i % 2 != 0 && reverse_odd {
            points.reverse();
        }
        grid.push(points);
    }
    let Some(grid) = adjust_helper_lines_for_grid(grid, last_stitch) else {
        return Ok(Vec::new());
    };
    get_staggered_stitches(stroke, grid, 0)
}

fn get_guided_helper_lines(stroke: &Stroke, outline: &[Point], max_distance: &[f64]) -> Result<HelperLines> {
    // for each point generate a line going along and pointing to the guide line
    match stroke.get_guide_line(true) {
        Some(GuideLine::Stroke(lines)) => match lines.into_iter().next() {
            // simple guide line
            Some(guide_line) if guide_line.len() > 1 => generate_guided_helper_lines(stroke, outline, max_distance, &guide_line),
            _ => Err(stroke.el.fatal("the guide line is empty")),
        },
        // satin type guide line
        Some(GuideLine::Satin(_)) => Err(stroke.el.fatal("satin column guide lines for ripple stitches are not supported yet")),
        None => target_point_helper_lines(stroke, outline),
    }
}

fn generate_guided_helper_lines(stroke: &Stroke, outline: &[Point], max_distance: &[f64], guide_line: &[Point]) -> Result<HelperLines> {
    // helper lines are generated by making copies of the outline along the guide line
    let outline: Vec<Point> = if stroke.manual_pattern_placement() { outline.to_vec() } else { even_running_stitch(outline, max_distance, stroke.running_stitch_tolerance())? };
    let mut helper_lines: HelperLines = vec![Vec::new(); outline.len()];

    let render_at_rungs = stroke.satin_guide_pattern_position() == "render_at_rungs";
    let (count, outline_steps) = if render_at_rungs {
        (guide_line.len(), Vec::new())
    } else {
        let count = get_guided_line_count(stroke, line_length(guide_line))?.max(0) as usize;
        (count, get_steps(count, 0.0, 1.0, stroke.exponent(), stroke.flip_exponent()))
    };

    let scale_steps = get_steps(count, stroke.scale_start() / 100.0, stroke.scale_end() / 100.0, 1.0, false);

    let start_point = guide_line[0];
    let start_rotation = get_rotation(line_interpolate(guide_line, 0.0), line_interpolate(guide_line, 0.1));
    let rotate_ripples = stroke.rotate_ripples();
    let scale_axis = stroke.scale_axis();

    let mut previous_guide_point: Option<Point> = None;
    for i in 0..count {
        let guide_point = if render_at_rungs {
            // Requires the guide line to be defined as manual stitch
            guide_line[i]
        } else {
            line_interpolate_normalized(guide_line, outline_steps[i])
        };
        let translation = guide_point - start_point;
        let scaling = scale_steps[i];
        let rotation = match previous_guide_point {
            Some(previous) if rotate_ripples => get_rotation(previous, guide_point) - start_rotation,
            _ => 0.0,
        };
        let transformed = transform_outline(translation, rotation, scaling, &outline, guide_point, scale_axis);
        for (j, point) in transformed.into_iter().enumerate() {
            helper_lines[j].push(point);
        }
        previous_guide_point = Some(guide_point);
    }

    Ok(helper_lines)
}

fn get_rotation(point0: Point, point1: Point) -> f64 {
    (point1.y - point0.y).atan2(point1.x - point0.x)
}

/// shapely `affine_transform` with the matrix `[a, b, d, e, xoff, yoff]`.
#[inline]
fn affine(p: Point, m: [f64; 6]) -> Point {
    Point::new(m[0] * p.x + m[1] * p.y + m[4], m[2] * p.x + m[3] * p.y + m[5])
}

/// `_transform_outline`: translate, rotate about `origin` (radians), then
/// scale about `origin`, with the arithmetic of `shapely.affinity`.
fn transform_outline(translation: Point, rotation: f64, scaling: f64, outline: &[Point], origin: Point, scale_axis: i64) -> Vec<Point> {
    let translate = [1.0, 0.0, 0.0, 1.0, translation.x, translation.y];
    let rotate = (rotation != 0.0).then(|| {
        let mut cosp = rotation.cos();
        let mut sinp = rotation.sin();
        if cosp.abs() < 2.5e-16 {
            cosp = 0.0;
        }
        if sinp.abs() < 2.5e-16 {
            sinp = 0.0;
        }
        [cosp, -sinp, sinp, cosp, origin.x - origin.x * cosp + origin.y * sinp, origin.y - origin.x * sinp - origin.y * cosp]
    });
    // scale_axis => 0: xy, 1: x, 2: y, 3: none
    let scale_x = if scale_axis == 2 || scale_axis == 3 { 1.0 } else { scaling };
    let scale_y = if scale_axis == 1 || scale_axis == 3 { 1.0 } else { scaling };
    let scale = [scale_x, 0.0, 0.0, scale_y, origin.x - origin.x * scale_x, origin.y - origin.y * scale_y];
    outline
        .iter()
        .map(|&p| {
            let mut p = affine(p, translate);
            if let Some(rotate) = rotate {
                p = affine(p, rotate);
            }
            affine(p, scale)
        })
        .collect()
}

/// `_get_steps`: `numpy.linspace(start, end, num_steps) ** exponent`,
/// optionally flipped (`1 - reversed`).
fn get_steps(num_steps: usize, start: f64, end: f64, exponent: f64, flip: bool) -> Vec<f64> {
    let mut steps: Vec<f64> = Vec::with_capacity(num_steps);
    if num_steps == 1 {
        steps.push(start);
    } else if num_steps > 1 {
        let div = (num_steps - 1) as f64;
        let delta = end - start;
        let step = delta / div;
        for i in 0..num_steps {
            let y = if step == 0.0 { (i as f64 / div) * delta } else { i as f64 * step };
            steps.push(y + start);
        }
        steps[num_steps - 1] = end;
    }
    for s in &mut steps {
        *s = s.powf(exponent);
    }
    if flip {
        steps.reverse();
        for s in &mut steps {
            *s = 1.0 - *s;
        }
    }
    steps
}

fn repeat_coords(coords: Vec<Point>, repeats: usize) -> Vec<Point> {
    if coords.is_empty() {
        return coords;
    }
    let mut final_coords = Vec::with_capacity(coords.len() * repeats);
    for i in 0..repeats {
        if i % 2 == 1 {
            // reverse every other pass
            final_coords.extend(coords.iter().rev());
        } else {
            final_coords.extend(coords.iter());
        }
    }
    final_coords
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_like_numpy() {
        assert_eq!(get_steps(5, 0.0, 1.0, 1.0, false), vec![0.0, 0.25, 0.5, 0.75, 1.0]);
        assert_eq!(get_steps(1, 0.3, 1.0, 1.0, false), vec![0.3]);
        assert_eq!(get_steps(3, 0.0, 1.0, 2.0, true), vec![0.0, 0.75, 1.0]);
        assert!(get_steps(0, 0.0, 1.0, 1.0, false).is_empty());
    }

    #[test]
    fn substring_keeps_inner_vertices() {
        let l = [Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0)];
        assert_eq!(substring_to_end(&l, 5.0), vec![Point::new(5.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0)]);
        assert_eq!(substring_to_end(&l, 0.0), l.to_vec());
    }
}
