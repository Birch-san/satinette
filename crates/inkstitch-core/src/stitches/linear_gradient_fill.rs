//! Linear gradient fill: rows across the gradient direction, distributed
//! between the stop colours in a dithered pattern, each colour routed like a
//! circular fill without underpathing (port of
//! `lib/stitches/linear_gradient_fill.py` from Ink/Stitch v3.3.0,
//! GPL-3.0-or-later).

use super::circular_fill::path_to_stitches;
use super::running_stitch::random_running_stitch;
use super::tatami_fill::{build_fill_stitch_graph, build_travel_graph, find_stitch_path, graph_make_valid, Outlines, SegmentInfo};
use super::utils::stitches::apply_stitches;
use crate::design::{Color, GradientStop};
use crate::error::Result;
use crate::geom::Point;
use crate::kernel::{self, Geom, Geometry};
use crate::plan::{Stitch, Tags};
use crate::utils::geometry::ensure_multi_line_string;
use crate::utils::prng::join_args;

/// A gradient in document pixels (the `Paint::LinearGradient` of the object).
#[derive(Clone, Debug)]
pub struct Gradient {
    pub start: Point,
    pub end: Point,
    pub stops: Vec<GradientStop>,
}

impl Gradient {
    /// `gradient_angle(node, gradient)`
    pub fn angle(&self) -> f64 {
        (self.end.y - self.start.y).atan2(self.end.x - self.start.x)
    }
}

/// The FillStitch properties the gradient fill reads.
#[derive(Clone, Debug)]
pub struct GradientParams {
    pub color: Color,
    pub angle: f64,
    pub row_spacing: f64,
    pub max_stitch_length: f64,
    pub staggers: f64,
    pub running_stitch_length: f64,
    pub running_stitch_tolerance: f64,
    pub enable_random_stitch_length: bool,
    pub random_stitch_length_jitter: f64,
    pub random_seed: String,
    pub skip_last: bool,
    pub fill_underlay: bool,
    pub stop_at_ending_point: bool,
}

/// `shapely.affinity.rotate(points, angle, origin=origin, use_radians=True)`
/// with shapely's arithmetic.
pub fn shapely_rotate(points: &[Point], angle: f64, origin: Point) -> Vec<Point> {
    let mut cosp = angle.cos();
    let mut sinp = angle.sin();
    if cosp.abs() < 2.5e-16 {
        cosp = 0.0;
    }
    if sinp.abs() < 2.5e-16 {
        sinp = 0.0;
    }
    let (x0, y0) = (origin.x, origin.y);
    let xoff = x0 - x0 * cosp + y0 * sinp;
    let yoff = y0 - x0 * sinp - y0 * cosp;
    points.iter().map(|p| Point::new(cosp * p.x + (-sinp) * p.y + xoff, sinp * p.x + cosp * p.y + yoff)).collect()
}

fn shape_vertices(shape: &Geometry) -> Result<Vec<Point>> {
    let (ext, holes) = kernel::polygon_rings(shape)?;
    let mut all = ext;
    for h in holes {
        all.extend(h);
    }
    Ok(all)
}

fn py_round(x: f64) -> i64 {
    x.round_ties_even() as i64
}

/// Python slice `seq[start:]` (negative start counts from the end).
fn py_slice_from<T: Clone>(seq: &[T], start: i64) -> Vec<T> {
    let n = seq.len() as i64;
    let s = if start < 0 { (n + start).max(0) } else { start.min(n) };
    seq[s as usize..].to_vec()
}

/// Python slice `seq[:end]` (negative end counts from the end).
fn py_slice_to<T: Clone>(seq: &[T], end: i64) -> Vec<T> {
    let n = seq.len() as i64;
    let e = if end < 0 { (n + end).max(0) } else { end.min(n) };
    seq[..e as usize].to_vec()
}

/// `linear_gradient_fill(fill, shape, starting_point, ending_point)`:
/// (colour, stitches) per colour block.
pub fn linear_gradient_fill(
    shape: &Geometry,
    gradient: Option<&Gradient>,
    p: &GradientParams,
    starting_point: Option<Point>,
    ending_point: Option<Point>,
) -> Result<Vec<(Color, Vec<Stitch>)>> {
    let (lines, colors, stop_indices) = match gradient {
        None => {
            let (lines, _) = get_lines(p, shape, p.angle)?;
            let n = lines.len() as i64;
            (lines, vec![Some(p.color), None], vec![0, n])
        }
        Some(g) => get_lines_and_colors(shape, g, p)?,
    };
    let (color_lines, colors) = get_color_lines(&lines, &colors, &stop_indices);
    get_stitch_groups(p, shape, &colors, &color_lines, starting_point, ending_point)
}

type Line = Vec<Point>;

#[allow(clippy::type_complexity)]
fn get_lines_and_colors(shape: &Geometry, g: &Gradient, p: &GradientParams) -> Result<(Vec<Line>, Vec<Option<Color>>, Vec<i64>)> {
    let angle = g.angle();
    let colors: Vec<Option<Color>> = g.stops.iter().map(|s| if s.opacity == 0.0 { None } else { Some(s.color) }).collect();
    let (lines, bottom_line) = get_lines(p, shape, angle)?;

    let bottom = kernel::line_string(&bottom_line)?;
    let gradient_line = kernel::line_string(&[g.start, g.end])?;
    let mut start_index = py_round(bottom.project(&kernel::point(g.start)?)? / p.row_spacing);
    if start_index == 0 {
        start_index = -py_round(gradient_line.project(&kernel::point(bottom_line[0])?)? / p.row_spacing);
    }
    let length = gradient_line.length()?;
    let stop_indices = g.stops.iter().map(|s| py_round((length * s.offset) / p.row_spacing) + start_index).collect();
    Ok((lines, colors, stop_indices))
}

/// `_get_lines(fill, shape, bounding_box, angle)`: (staggered lines, bottom line).
fn get_lines(p: &GradientParams, shape: &Geometry, angle: f64) -> Result<(Vec<Line>, Vec<Point>)> {
    let (minx, _, _, maxy) = kernel::bounds(shape)?;
    let origin = Point::new(minx, maxy);
    let rotated = shapely_rotate(&shape_vertices(shape)?, -angle, origin);
    let (mut bx0, mut by0, mut bx1, mut by1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for q in &rotated {
        bx0 = bx0.min(q.x);
        by0 = by0.min(q.y);
        bx1 = bx1.max(q.x);
        by1 = by1.max(q.y);
    }
    let rot_bbox = [
        Point::new(bx0 - p.max_stitch_length, by0 - p.row_spacing),
        Point::new(bx1 + p.max_stitch_length, by0 - p.row_spacing),
        Point::new(bx1 + p.max_stitch_length, by1 + p.row_spacing),
        Point::new(bx0 - p.max_stitch_length, by1 + p.row_spacing),
    ];
    let rot_bbox = shapely_rotate(&rot_bbox, angle, origin);

    let top = kernel::coords(&kernel::line_string(&[rot_bbox[0], rot_bbox[1]])?.densify(p.row_spacing)?)?;
    let bottom_line = vec![rot_bbox[3], rot_bbox[2]];
    let bottom = kernel::coords(&kernel::line_string(&bottom_line)?.densify(p.row_spacing)?)?;

    let mut staggered = Vec::new();
    for (i, (a, b)) in top.iter().zip(&bottom).enumerate() {
        let line = [*a, *b];
        let stitched = if p.enable_random_stitch_length {
            random_running_stitch(
                &line,
                &[p.max_stitch_length],
                p.running_stitch_tolerance,
                p.random_stitch_length_jitter,
                &join_args(&[&p.random_seed, &i]),
            )?
        } else {
            apply_stitches(&line, &[p.max_stitch_length], p.staggers, p.row_spacing, i as i64, None)?
        };
        staggered.push(stitched);
    }
    Ok((staggered, bottom_line))
}

/// `_add_lines(...)`
#[allow(clippy::too_many_arguments)]
fn add_lines(
    current_line: &mut i64,
    total_lines: i64,
    line_count_diff: &mut i64,
    color1: &mut Vec<i64>,
    color2: &mut Vec<i64>,
    stop: &mut bool,
    rest: i64,
    c1_count: i64,
    c2_count: i64,
    max_count: &mut i64,
) {
    let mut count = 0;
    for j in 0..c2_count {
        if *stop {
            break;
        }
        count = if rest == 0 || j < rest { c1_count } else { c1_count - 1 };
        if *line_count_diff > 0 {
            count += 1;
            *line_count_diff -= 1;
        }
        count = count.min(*max_count);
        for _ in 0..count {
            color1.push(*current_line);
            *current_line += 1;
            if total_lines as f64 / 2.0 <= (*current_line + 1) as f64 {
                *stop = true;
                break;
            }
        }
        color2.push(*current_line);
        *current_line += 1;
    }
    *max_count = count;
}

/// Lines per colour, in the order of the colours' first appearance
/// (a Python dict keyed by colour; `None` is the transparent `'none'`).
type ColorLines = Vec<(Option<Color>, Vec<Line>)>;

fn entry<'a>(map: &'a mut ColorLines, color: &Option<Color>) -> &'a mut Vec<Line> {
    let i = map.iter().position(|(c, _)| c == color).expect("every colour has a key");
    &mut map[i].1
}

/// `_get_color_lines(lines, colors, stop_color_line_indices)`.
fn get_color_lines(lines: &[Line], colors: &[Option<Color>], stop_indices: &[i64]) -> (ColorLines, Vec<Color>) {
    let mut color_lines: ColorLines = Vec::new();
    for c in colors {
        if !color_lines.iter().any(|(k, _)| k == c) {
            color_lines.push((*c, Vec::new()));
        }
    }
    let n = lines.len() as i64;
    let at = |x: i64| -> Option<Line> { (0 < x && x < n).then(|| lines[x as usize].clone()) };

    let mut prev_color = colors.first().copied().flatten();
    let mut prev: Option<i64> = None;
    let mut color = prev_color;
    for (&line_index, &c) in stop_indices.iter().zip(colors) {
        color = c;
        let Some(mut pv) = prev else {
            if line_index > 0 {
                let upto = py_slice_to(lines, line_index + 1);
                entry(&mut color_lines, &color).extend(upto);
            }
            prev = Some(line_index);
            prev_color = color;
            continue;
        };
        if pv < 0 && line_index < 0 {
            prev = Some(line_index);
            prev_color = color;
            continue;
        }
        pv += 1;
        prev = Some(pv);
        let line_index = line_index + 1;
        let total_lines = line_index - pv;
        let sections = (total_lines.max(0) as f64).sqrt().floor() as i64;

        let mut color1: Vec<i64> = Vec::new();
        let mut color2: Vec<i64> = Vec::new();
        let mut c2_count = 0;
        let mut max_count = 1000;
        let mut current_line = 0;
        let mut line_count_diff = ((total_lines - sections * sections) as f64 / 2.0).floor() as i64;
        let mut stop = false;
        for _ in 0..sections {
            if stop {
                break;
            }
            c2_count += 1;
            let c1 = sections - c2_count;
            let rest = c1.rem_euclid(c2_count);
            let c1_count = (c1 as f64 / c2_count as f64).ceil() as i64;
            add_lines(
                &mut current_line,
                total_lines,
                &mut line_count_diff,
                &mut color1,
                &mut color2,
                &mut stop,
                rest,
                c1_count,
                c2_count,
                &mut max_count,
            );
        }
        if color1.is_empty() || color2.is_empty() {
            continue;
        }
        let second_half = color2[color2.len() - 1] * 2 + 1;
        let mut c1: Vec<i64> = color1.clone();
        c1.extend(color2.iter().map(|x| second_half - x));
        let mut c2: Vec<i64> = color2.clone();
        c2.extend(color1.iter().map(|x| second_half - x));
        for x in c1.iter_mut().chain(c2.iter_mut()) {
            *x += pv;
        }
        let l1: Vec<Line> = c1.iter().filter_map(|&x| at(x)).collect();
        entry(&mut color_lines, &prev_color).extend(l1);
        let l2: Vec<Line> = c2.iter().filter_map(|&x| at(x)).collect();
        entry(&mut color_lines, &color).extend(l2);

        prev = c2.iter().copied().max();
        prev_color = color;
    }
    // add left over lines to last color
    if let Some(pv) = prev {
        let rest = py_slice_from(lines, pv + 1);
        entry(&mut color_lines, &color).extend(rest);
    }

    let color_lines: ColorLines = color_lines.into_iter().filter(|(c, l)| c.is_some() && !l.is_empty()).collect();
    let colors = color_lines.iter().filter_map(|(c, _)| *c).collect();
    (color_lines, colors)
}

fn get_stitch_groups(
    p: &GradientParams,
    shape: &Geometry,
    colors: &[Color],
    color_lines: &ColorLines,
    starting_point: Option<Point>,
    ending_point: Option<Point>,
) -> Result<Vec<(Color, Vec<Stitch>)>> {
    let mut groups = Vec::new();
    let outlines = Outlines::new(shape)?;
    for (i, color) in colors.iter().enumerate() {
        let Some((_, lines)) = color_lines.iter().find(|(c, _)| *c == Some(*color)) else {
            continue;
        };
        let lines: Vec<Line> = lines.iter().filter(|l| l.len() >= 2).cloned().collect();
        if lines.is_empty() {
            continue;
        }
        let multiline = ensure_multi_line_string(&kernel::multi_line_string(&lines)?.intersection(shape)?, 0.0)?;
        if multiline.is_empty()? {
            continue;
        }
        let segments: Vec<Vec<Point>> = kernel::line_strings(&multiline)?.into_iter().filter(|l| l.len() > 1).collect();
        let mut infos: Vec<SegmentInfo> = Vec::new();
        let mut fill_graph = build_fill_stitch_graph(&outlines, &segments, starting_point, ending_point, &mut infos)?;
        if fill_graph.has_no_edges() {
            continue;
        }
        graph_make_valid(&mut fill_graph)?;
        let mut travel_graph = build_travel_graph(&fill_graph, shape, &outlines, p.angle, false, &mut infos)?;
        let path = find_stitch_path(&fill_graph, &travel_graph, starting_point, ending_point, false)?;
        let stitches = path_to_stitches(
            shape,
            &path,
            &mut travel_graph,
            &fill_graph,
            &infos,
            p.running_stitch_length,
            p.running_stitch_tolerance,
            p.skip_last,
            false,
        )?;
        // Travel at the start can go, as the colour changes anyway; but the
        // first starting point matters with an underlay of the same colour.
        // The last colour may be asked to travel to the ending point.
        let start = i > 0 || !p.fill_underlay;
        let end = i + 2 < colors.len() || !p.stop_at_ending_point;
        let stitches = remove_start_end_travel(stitches, start, end);
        groups.push((*color, stitches));
    }
    Ok(groups)
}

/// `remove_start_end_travel(...)`: drop the travel stitches a colour block
/// starts and/or ends with (also used by the tartan fill).
pub(crate) fn remove_start_end_travel(mut stitches: Vec<Stitch>, start: bool, end: bool) -> Vec<Stitch> {
    if start {
        let n = stitches.len().saturating_sub(1);
        let remove_before = stitches[..n].iter().position(|s| !s.has_tag(Tags::TRAVEL)).unwrap_or(0);
        stitches.drain(..remove_before);
    }
    if end {
        let mut remove_after = stitches.len() as i64 - 1;
        let mut k = remove_after;
        while k > 0 {
            if !stitches[k as usize].has_tag(Tags::TRAVEL) {
                remove_after = k + 1;
                break;
            }
            k -= 1;
        }
        stitches = py_slice_to(&stitches, remove_after);
    }
    stitches
}
