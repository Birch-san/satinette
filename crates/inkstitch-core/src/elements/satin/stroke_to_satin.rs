//! Port of Ink/Stitch `lib/elements/utils/stroke_to_satin.py`
//! (GPL-3.0-or-later, © Ink/Stitch authors): turn a stroked centre line into
//! the two rails and the rungs of a satin column.

use super::linref::{self, IndexedLine};
use crate::error::Result;
use crate::geom::{Point, PIXELS_PER_MM};
use crate::kernel::{self, Geom, Geometry, GeometryTypes};
use crate::utils::geometry::{remove_duplicate_points, roll_linear_ring};
pub use geos::JoinStyle;

/// `get_join_style_args`: the offset-curve arguments for a stroke.
#[derive(Copy, Clone, Debug)]
pub struct JoinArgs {
    pub join_style: JoinStyle,
    pub mitre_limit: f64,
}

impl JoinArgs {
    /// From the element's `stroke-linejoin` / `stroke-miterlimit` style
    /// values (`None` when not specified).
    pub fn from_style(linejoin: Option<&str>, miterlimit: Option<&str>) -> JoinArgs {
        // mitre is the default per SVG spec; shapely's default limit is 5
        let mut args = JoinArgs { join_style: JoinStyle::Mitre, mitre_limit: 5.0 };
        match linejoin {
            Some("miter") => {
                // 4 is the default per SVG spec
                args.mitre_limit = miterlimit.and_then(|m| m.trim().parse::<f64>().ok()).unwrap_or(4.0);
            }
            Some("bevel") => args.join_style = JoinStyle::Bevel,
            Some("round") => args.join_style = JoinStyle::Round,
            _ => {}
        }
        args
    }
}

/// Rails and rungs of a satin.
pub type SatinPaths = ([Vec<Point>; 2], Vec<Vec<Point>>);

/// `convert_path_to_satin(path, stroke_width, style_args, rungs_at_nodes)`.
pub fn convert_path_to_satin(path: &[Point], stroke_width: f64, style: JoinArgs, rungs_at_nodes: bool) -> Result<Option<SatinPaths>> {
    let path = remove_duplicate_points(&fix_loop(path));

    if path.len() < 2 {
        // ignore paths with just one point -- they're not visible to the user anyway
        return Ok(None);
    }

    let mut sections = Vec::new();
    convert_path_to_satins(&path, stroke_width, style, rungs_at_nodes, 0, &mut sections)?;

    let mut iter = sections.into_iter();
    let Some(mut joined) = iter.next() else {
        return Ok(None);
    };
    for satin in iter {
        merge(&mut joined, satin);
    }
    Ok(Some(joined))
}

fn convert_path_to_satins(path: &[Point], stroke_width: f64, style: JoinArgs, rungs_at_nodes: bool, depth: usize, out: &mut Vec<SatinPaths>) -> Result<()> {
    match path_to_satin(path, stroke_width, style, rungs_at_nodes)? {
        Some(section) => out.push(section),
        None => {
            // The path intersects itself.  Split it in two and try doing the
            // halves individually.
            if depth >= 20 || path.len() < 2 {
                // We're slicing the path way too small and still getting
                // nowhere.  Give up on this section of the path.
                return Ok(());
            }
            for half in split_path(path) {
                convert_path_to_satins(&half, stroke_width, style, rungs_at_nodes, depth + 1, out)?;
            }
        }
    }
    Ok(())
}

fn split_path(path: &[Point]) -> [Vec<Point>; 2] {
    [linref::substring_normalized(path, 0.0, 0.5), linref::substring_normalized(path, 0.5, 1.0)]
}

fn fix_loop(path: &[Point]) -> Vec<Point> {
    if path.len() > 1 && path[0] == path[path.len() - 1] {
        let midpoint = (path[0] + path[1]).div_py(2.0);
        let mut out = Vec::with_capacity(path.len() + 2);
        out.push(midpoint);
        out.extend_from_slice(&path[1..]);
        out.push(path[0]);
        out.push(midpoint);
        out
    } else {
        path.to_vec()
    }
}

/// `path_to_satin`; `None` stands for the Python `SelfIntersectionError`.
fn path_to_satin(path: &[Point], stroke_width: f64, style: JoinArgs, rungs_at_nodes: bool) -> Result<Option<SatinPaths>> {
    if path.len() < 2 || path[0].distance(path[path.len() - 1]) < 1.0 {
        return Ok(None);
    }

    let line = kernel::line_string(path)?;
    let distance = stroke_width / 2.0;

    let left_rail = line.offset_curve(-distance, 16, style.join_style, style.mitre_limit)?;
    let right_rail = line.offset_curve(distance, 16, style.join_style, style.mitre_limit)?;

    if left_rail.geometry_type()? != GeometryTypes::LineString || right_rail.geometry_type()? != GeometryTypes::LineString {
        // The path intersects itself, when taking its stroke width into consideration.
        return Ok(None);
    }

    let left = if left_rail.is_empty()? { Vec::new() } else { kernel::coords(&left_rail)? };
    let right = if right_rail.is_empty()? { Vec::new() } else { kernel::coords(&right_rail)? };

    let rungs = generate_rungs(path, stroke_width, &left_rail, &right_rail, rungs_at_nodes)?;

    Ok(Some(([left, right], rungs)))
}

/// The narrowest satin a pressure curve can make (total width): two rails that
/// meet would not make a satin.
pub const MIN_PRESSURE_WIDTH_MM: f64 = 0.2;

/// Ours, not Ink/Stitch's: give a satin made from a line (by
/// [`convert_path_to_satin`] at the stroke's full width) the width the
/// stroke's pressure curve draws. Each rail point is pulled towards its nearest
/// point on the centre line in proportion to the pressure there, so the rails
/// keep the offset's clean corners; rungs are shortened the same way, still
/// reaching past the rails.
pub fn apply_pressure(
    centre: &[Point],
    profile: &crate::design::PressureProfile,
    stroke_width: f64,
    rails: &mut [Vec<Point>; 2],
    rungs: &mut Vec<Vec<Point>>,
) -> Result<()> {
    let indexed = IndexedLine::new(centre.to_vec());
    let length = indexed.length();
    if !(length > 0.0) || !(stroke_width > 0.0) {
        return Ok(());
    }
    let floor = (MIN_PRESSURE_WIDTH_MM * PIXELS_PER_MM / stroke_width).min(1.0);
    let pull = |p: Point| -> Point {
        let along = linref::project(centre, p);
        let c = indexed.interpolate(along);
        let share = profile.at(along / length).max(floor);
        c + (p - c) * share
    };
    for rail in rails.iter_mut() {
        for p in rail.iter_mut() {
            *p = pull(*p);
        }
    }
    let left = kernel::line_string(&rails[0])?;
    let right = kernel::line_string(&rails[1])?;
    let crosses = |rung: &[Point]| -> Result<bool> {
        let line = kernel::line_string(rung)?;
        Ok(is_point(&line.intersection(&left)?)? && is_point(&line.intersection(&right)?)?)
    };
    let mut kept = Vec::with_capacity(rungs.len());
    for rung in rungs.drain(..) {
        let (a, b) = (rung[0], rung[rung.len() - 1]);
        let mid = (a + b).div_py(2.0);
        let along = linref::project(centre, mid);
        let share = profile.at(along / length).max(floor);
        let short = vec![mid + (a - mid) * share, mid + (b - mid) * share];
        if crosses(&short)? {
            kept.push(short);
        } else if crosses(&rung)? {
            kept.push(rung);
        }
    }
    *rungs = kept;
    Ok(())
}

/// `get_scores`: sharpness of the corners in each percent of the path.
/// How a stroke's open ends are drawn (SVG `stroke-linecap`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LineCap {
    Butt,
    Round,
    Square,
}

impl LineCap {
    pub fn from_style(value: Option<&str>) -> LineCap {
        match value.map(str::trim) {
            Some("round") => LineCap::Round,
            Some("square") => LineCap::Square,
            _ => LineCap::Butt,
        }
    }
}

/// Points per quarter circle of a round cap.
const CAP_STEPS: usize = 8;

/// Ours, not Ink/Stitch's (which sews every line satin with flat ends): carry
/// a satin made from an open line on past its ends the way the stroke's caps
/// draw them. A round cap is a half disc as wide as the satin's end, so each
/// rail turns a quarter circle in to a point on the centre line; a square cap
/// carries both rails straight on by half the width. A rung across each
/// original end keeps the stitches in the cap square to the line.
pub fn apply_caps(centre: &[Point], cap: LineCap, rails: &mut [Vec<Point>; 2], rungs: &mut Vec<Vec<Point>>) -> Result<()> {
    if cap == LineCap::Butt || centre.len() < 2 || rails.iter().any(|r| r.len() < 2) {
        return Ok(());
    }
    let indexed = IndexedLine::new(centre.to_vec());
    let length = indexed.length();
    if !(length > 0.0) {
        return Ok(());
    }
    let (c0, c1) = (centre[0], centre[centre.len() - 1]);
    // the rails run with the line; allow for one that runs against it
    let reversed = rails.clone().map(|r| {
        let (first, last) = (r[0], r[r.len() - 1]);
        first.distance(c1) + last.distance(c0) < first.distance(c0) + last.distance(c1)
    });
    // a little way in from each end, to tell which way is out
    let inward = 0.5f64.min(length / 2.0);
    for at_start in [true, false] {
        let inside = indexed.interpolate(if at_start { inward } else { length - inward });
        // each rail's point at this end, and whether it is the rail's first point
        let end_of = |i: usize| -> (Point, bool) {
            let first = at_start != reversed[i];
            let rail = &rails[i];
            (if first { rail[0] } else { rail[rail.len() - 1] }, first)
        };
        let ((l, l_first), (r, r_first)) = (end_of(0), end_of(1));
        let half = l.distance(r) / 2.0;
        if !(half > 1e-6) {
            continue;
        }
        let mid = (l + r).div_py(2.0);
        let across = (l - r).div_py(2.0 * half);
        let mut out = across.rotate_left();
        if out.dot(mid - inside) < 0.0 {
            out = out * -1.0;
        }
        // from the cap's far point round to (not including) the rail's end
        let cap_points = |side: Point| -> Vec<Point> {
            match cap {
                LineCap::Round => (0..CAP_STEPS)
                    .map(|i| {
                        let phi = std::f64::consts::FRAC_PI_2 * i as f64 / CAP_STEPS as f64;
                        mid + (out * phi.cos() + side * phi.sin()) * half
                    })
                    .collect(),
                _ => vec![mid + (out + side) * half],
            }
        };
        for (i, side, first) in [(0, across, l_first), (1, across * -1.0, r_first)] {
            let mut extra = cap_points(side);
            let rail = &mut rails[i];
            if first {
                extra.extend_from_slice(rail);
                *rail = extra;
            } else {
                rail.extend(extra.into_iter().rev());
            }
        }
        let rung = linref::scale(&[l, r], 1.2, None);
        if at_start {
            rungs.insert(0, rung);
        } else {
            rungs.push(rung);
        }
    }
    Ok(())
}

fn get_scores(path: &[Point], path_length: f64) -> [i32; 101] {
    let mut scores = [0i32; 101];
    let mut prev_point: Option<Point> = None;
    let mut prev_direction: Option<Point> = None;
    let mut length_so_far = 0.0;
    for &point in path {
        let Some(prev) = prev_point else {
            prev_point = Some(point);
            continue;
        };
        let direction = (point - prev).unit_py();
        if let Some(prev_dir) = prev_direction {
            let cos_angle_between = prev_dir.dot(direction).min(1.0).max(-1.0);
            let angle = cos_angle_between.acos().to_degrees().abs();
            let index = (length_so_far / path_length * 100.0).round_ties_even();
            if index.is_finite() && (0.0..=100.0).contains(&index) {
                let i = index as usize;
                // numpy: int32 + float, stored back truncated
                scores[i] = (scores[i] as f64 + angle * angle) as i32;
            }
        }
        length_so_far += (point - prev).length();
        prev_direction = Some(direction);
        prev_point = Some(point);
    }
    scores
}

fn generate_rungs(path: &[Point], stroke_width: f64, left_rail: &Geometry, right_rail: &Geometry, rungs_at_nodes: bool) -> Result<Vec<Vec<Point>>> {
    let indexed = IndexedLine::new(path.to_vec());
    let path_length = indexed.length();
    let scores = get_scores(path, path_length);

    // 1-dimensional blur, numpy.convolve(scores, kernel, mode='same')
    const KERNEL: [i64; 9] = [1, 2, 4, 8, 16, 8, 4, 2, 1];
    let mut blurred = [0i64; 101];
    for (i, b) in blurred.iter_mut().enumerate() {
        let mut sum = 0i64;
        for (k, w) in KERNEL.iter().enumerate() {
            let j = i as isize + k as isize - 4;
            if (0..101).contains(&j) {
                sum += scores[j as usize] as i64 * w;
            }
        }
        *b = sum;
    }

    // local minima: (diff(sign(diff(array))) > 0).nonzero()[0] + 1
    let mut rung_locations: Vec<f64> = Vec::new();
    for i in 1..100 {
        let before = (blurred[i] - blurred[i - 1]).signum();
        let after = (blurred[i + 1] - blurred[i]).signum();
        if after - before > 0 {
            rung_locations.push(i as f64);
        }
    }

    // additional rungs on every node of the path for on the fly converted satins
    if rungs_at_nodes {
        // path.project(point, normalized=True) * 100, for the path's own vertices
        let mut measure = 0.0;
        for (i, &p) in path.iter().enumerate() {
            let projected = if i == 0 { linref::project(path, p) } else { project_vertex(path, i, measure) };
            rung_locations.push(projected / path_length * 100.0);
            if i + 1 < path.len() {
                measure += p.distance(path[i + 1]);
            }
        }
    }

    // setdiff1d(rung_locations, [0, 100]): sorted, unique, without start and end
    rung_locations.sort_by(|a, b| a.total_cmp(b));
    rung_locations.dedup();
    rung_locations.retain(|&l| l != 0.0 && l != 100.0);

    if rung_locations.is_empty() {
        // Straight lines won't have local minima, so add a rung in the center.
        rung_locations.push(50.0);
    }

    let mut rungs = Vec::new();
    let mut last_rung_center: Option<Point> = None;
    let min_distance = if rungs_at_nodes { 1.0 * PIXELS_PER_MM } else { 2.0 * PIXELS_PER_MM };

    for location in rung_locations {
        let location = location / 100.0;
        let rung_center = indexed.interpolate_normalized(location);

        // Avoid placing rungs too close together.
        if let Some(last) = last_rung_center {
            if (rung_center - last).length() < min_distance {
                continue;
            }
        }
        last_rung_center = Some(rung_center);

        // approximate a tangent vector
        let tangent_end = indexed.interpolate_normalized(location + 0.001);
        let tangent = (tangent_end - rung_center).unit_py();
        let normal = tangent.rotate_left();

        // Extend the rungs to make sure they will cross the rails
        let offset = normal * (stroke_width / 2.0) * 1.2;
        let rung_start = rung_center + offset;
        let rung_end = rung_center - offset;

        let rung = kernel::line_string(&[rung_start, rung_end])?;
        if is_point(&rung.intersection(left_rail)?)? && is_point(&rung.intersection(right_rail)?)? {
            rungs.push(vec![rung_start, rung_end]);
        }
    }

    Ok(rungs)
}

/// `path.project(path[i])` for `i > 0`, given the length of the path up to
/// that vertex. A vertex lies on its own path, so the answer is the measure
/// of the first position along the path that coincides with it; only when an
/// earlier part of the path passes through the same point is that not the
/// vertex itself, and then the general search is used.
fn project_vertex(path: &[Point], i: usize, measure: f64) -> f64 {
    let p = path[i];
    // An earlier segment touching the vertex (distance exactly 0) wins in GEOS.
    for w in path[..i].windows(2) {
        if crate::utils::geometry::point_segment_distance(p, w[0], w[1]) == 0.0 {
            return linref::project(path, p);
        }
    }
    measure
}

fn is_point(g: &Geometry) -> Result<bool> {
    Ok(g.geometry_type()? == GeometryTypes::Point && !g.is_empty()?)
}

/// `_merge`: join two contiguous satin sections.
fn merge(section: &mut SatinPaths, other: SatinPaths) {
    let (other_rails, other_rungs) = other;
    if other_rails[0].len() < 2 || other_rails[1].len() < 2 {
        // degenerate rail; it has zero length anyway
        return;
    }
    let (rails, rungs) = section;

    // remove first node of each other rail before merging (avoid duplicated nodes)
    rails[0].extend_from_slice(&other_rails[0][1..]);
    rails[1].extend_from_slice(&other_rails[1][1..]);

    // add a rung in between the two satins and extend it just a little to ensure it is crossing the rails
    rungs.push(linref::scale(&[other_rails[0][0], other_rails[1][0]], 1.2, None));

    rungs.extend(other_rungs);
}

/// `set_first_node`: roll a closed path to a starting node which has no
/// intersections and is not within a sharp corner. Returns the rolled path,
/// or `None` to keep the path as it is.
pub fn set_first_node(path: &[Point], stroke_width: f64) -> Result<Option<Vec<Point>>> {
    let ring = kernel::linear_ring(path)?;
    let ring_coords = kernel::coords(&ring)?;
    let buffered_ring = ring.buffer(stroke_width / 2.0, 16)?.boundary()?;

    for w in path.windows(2) {
        let line = [w[0], w[1]];
        let length = w[0].distance(w[1]);
        if length == 0.0 {
            continue;
        }

        // create a rung at the center of the line
        let scale_factor = (stroke_width + 0.001) / length;
        let rung = linref::scale(&linref::rotate90(&line), scale_factor, None);

        // when the rung intersects twice with the buffered ring, we assume a good starting point
        let intersection = kernel::line_string(&rung)?.intersection(&buffered_ring)?;
        if intersection.geometry_type()? == GeometryTypes::MultiPoint && intersection.get_num_geometries()? == 2 {
            let centroid = kernel::point_coords(&kernel::line_string(&line)?.get_centroid()?)?;
            let distance = linref::project(&ring_coords, centroid);
            return Ok(Some(roll_linear_ring(&ring_coords, distance, false)));
        }
    }
    Ok(None)
}
