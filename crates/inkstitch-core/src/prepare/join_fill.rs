//! "Join the fill below" (ours): a satin line drawn along part of a fill's
//! edge works with that fill the way a fill's satin edge does. The side of
//! the satin that faces the fill gets inner ends at varied depths, and along
//! the stretch the line follows, the fill stops under the shortest of them
//! instead of running under the satin. So the satin steps down from the fill
//! like a plateau's edge rather than standing on it as a ridge. Elsewhere the
//! fill keeps its own edge, and the satin stays where it is drawn.

use super::{area_paths, fill_polygon, has_satin_edge, ignored, is_applique, name, signed_area, stacking};
use crate::design::{Design, SourceObject, StrokeAlignment};
use crate::elements::satin::{shape, SATIN_LONG_AND_SHORT};
use crate::elements::{kinds_for_object, Element, ElementKind};
use crate::geom::{flatten, Point, PIXELS_PER_MM};
use crate::kernel::{self, Geom, Geometry};
use crate::params::ParamAccess;
use std::collections::BTreeMap;

/// On a satin line: join the fill below whose edge it follows.
pub const JOIN_FILL: &str = "satin_join_fill";
/// How much the inner ends vary, as a share of the width (like the satin edge's feather).
pub const JOIN_FILL_FEATHER: &str = "satin_join_fill_feather_percent";
/// How far the fill reaches under the shortest inner ends.
pub const JOIN_FILL_OVERLAP: &str = "satin_join_fill_overlap_mm";
/// Inner ends alternate long and short instead of varying at random.
pub const JOIN_FILL_LONG_AND_SHORT: &str = "satin_join_fill_long_and_short";
pub const JOIN_FILL_KEYS: [&str; 4] = [JOIN_FILL, JOIN_FILL_FEATHER, JOIN_FILL_OVERLAP, JOIN_FILL_LONG_AND_SHORT];

/// Set on a joined fill: the ids of the satins that join it, which knock-out
/// leaves alone (cutting the fill under them would open the feathered side).
pub const JOINED_BY: &str = "_joined_by";

/// How far apart the line is sampled to see where it follows a fill's edge.
const SAMPLE_MM: f64 = 0.25;
/// Shorter stretches along an edge are not joined; shorter gaps are bridged.
const LEAST_RUN_MM: f64 = 1.0;
/// Another fill is joined too when the line follows its edge for this share of
/// the best fill's length, on the same side (a fill stacked on a copy of itself).
const ALSO_JOIN_SHARE: f64 = 0.8;
/// The least length of edge followed for a join at all,
const LEAST_JOIN_MM: f64 = 2.0;
/// and the least share of the line: its whole length is feathered, so brushing past a fill is not enough.
const LEAST_JOIN_SHARE: f64 = 0.2;
/// A line along this share of the outline of a fill with a satin edge takes that edge's place.
const REPLACES_EDGE_SHARE: f64 = 0.9;

/// Whether a satin line wants to join a fill.
pub fn wants_join(obj: &SourceObject) -> bool {
    obj.get_boolean_param(JOIN_FILL, false)
}

struct Join {
    /// The fills joined (indices), with the stretches of the line along each one's edge.
    fills: Vec<(usize, Vec<Vec<Point>>)>,
    /// +1: the fill lies on the left of the line (GEOS's positive side), -1: on the right.
    side: f64,
    /// Length of edge followed, in pixels, for the first (best) fill.
    length: f64,
}

/// Points along a polyline at most `step` apart (keeping its own points).
fn resample(line: &[Point], step: f64) -> Vec<Point> {
    let mut out = Vec::with_capacity(line.len() * 2);
    for w in line.windows(2) {
        let (a, b) = (w[0], w[1]);
        let n = (a.distance(b) / step).ceil().max(1.0) as usize;
        for k in 0..n {
            let t = k as f64 / n as f64;
            out.push(Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t));
        }
    }
    if let Some(&last) = line.last() {
        out.push(last);
    }
    out
}

fn length(line: &[Point]) -> f64 {
    line.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// The stretches of `samples` within `tol` of the edge of `fill`.
fn runs_along(samples: &[Point], fill: &Geometry, tol: f64) -> Vec<Vec<Point>> {
    let Ok(edge) = fill.boundary() else {
        return Vec::new();
    };
    let near: Vec<bool> = samples
        .iter()
        .map(|&p| kernel::point(p).and_then(|g| g.distance(&edge)).map(|d| d <= tol).unwrap_or(false))
        .collect();
    // bridge short gaps
    let gap = (LEAST_RUN_MM * PIXELS_PER_MM / (SAMPLE_MM * PIXELS_PER_MM)).round() as usize;
    let mut near2 = near.clone();
    let mut i = 0;
    while i < near.len() {
        if !near[i] {
            let start = i;
            while i < near.len() && !near[i] {
                i += 1;
            }
            if start > 0 && i < near.len() && i - start <= gap {
                for v in &mut near2[start..i] {
                    *v = true;
                }
            }
        } else {
            i += 1;
        }
    }
    let mut runs = Vec::new();
    let mut cur: Vec<Point> = Vec::new();
    for (k, &p) in samples.iter().enumerate() {
        if near2[k] {
            cur.push(p);
        } else if !cur.is_empty() {
            runs.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        runs.push(cur);
    }
    // a stretch across the point where a loop starts is one stretch
    if is_loop(samples) && runs.len() > 1 && near2[0] && near2[near2.len() - 1] {
        let first = runs.remove(0);
        if let Some(last) = runs.last_mut() {
            last.extend_from_slice(&first[1..]);
        }
    }
    runs.retain(|r| r.len() >= 2 && length(r) >= LEAST_RUN_MM * PIXELS_PER_MM);
    runs
}

/// Whether a line ends where it starts.
fn is_loop(line: &[Point]) -> bool {
    line.len() > 3 && line[0].distance(line[line.len() - 1]) < 1e-6
}

/// The strip beside a line, `distance` wide (positive: on its left, GEOS's way).
fn one_side(line: &[Point], distance: f64) -> Option<Geometry> {
    if !is_loop(line) {
        return strip(line, distance);
    }
    // GEOS makes a disc, not a band, of either side of a closed line. So: three open pieces,
    // each half of the loop, which overlap and so also cover the corners between them.
    let ring = resample(line, length(line) / 24.0);
    let n = ring.len() - 1;
    (0..3)
        .filter_map(|k| {
            let piece: Vec<Point> = (0..=n / 2).map(|i| ring[(k * n / 3 + i) % n]).collect();
            strip(&piece, distance)
        })
        .reduce(|a, b| a.union(&b).unwrap_or(a))
}

fn strip(line: &[Point], distance: f64) -> Option<Geometry> {
    let params = geos::BufferParams::builder()
        .single_sided(true)
        .end_cap_style(geos::CapStyle::Flat)
        .join_style(geos::JoinStyle::Round)
        .quadrant_segments(8)
        .build()
        .ok()?;
    let g = kernel::line_string(line).ok()?.buffer_with_params(distance, &params).ok()?;
    (!g.is_empty().unwrap_or(true)).then_some(g)
}

fn area_within(a: &Option<Geometry>, fill: &Geometry) -> f64 {
    a.as_ref().and_then(|a| a.intersection(fill).ok()).and_then(|g| g.area().ok()).unwrap_or(0.0)
}

/// The fill above a satin line whose edge the line follows for longer than `than` (pixels), if
/// any: the fill it was meant for, with the two layers the wrong way round.
fn traced_above(design: &Design, i: usize, line: &[Point], width: f64, shapes: &[Option<Geometry>], than: f64) -> Option<usize> {
    let samples = resample(line, SAMPLE_MM * PIXELS_PER_MM);
    let tol = (width / 4.0).max(0.25 * PIXELS_PER_MM);
    let z = stacking(&design.objects[i], i);
    let least = than.max(0.5 * length(line));
    (0..design.objects.len())
        .filter(|&j| j != i && stacking(&design.objects[j], j) > z)
        .filter_map(|j| Some((j, runs_along(&samples, shapes[j].as_ref()?, tol).iter().map(|r| length(r)).sum::<f64>())))
        .filter(|(_, len)| *len > least)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(j, _)| j)
}

/// The fills a satin line joins, if any.
fn find_join(design: &Design, i: usize, line: &[Point], width: f64, shapes: &[Option<Geometry>]) -> Option<Join> {
    let obj = &design.objects[i];
    let samples = resample(line, SAMPLE_MM * PIXELS_PER_MM);
    let tol = (width / 4.0).max(0.25 * PIXELS_PER_MM);
    let reach = kernel::line_string(line).ok()?.buffer(width, 8).ok()?;
    let z = stacking(obj, i);
    // (index, runs, length, side)
    let mut found: Vec<(usize, Vec<Vec<Point>>, f64, f64)> = Vec::new();
    for (j, other) in design.objects.iter().enumerate() {
        if j == i || stacking(other, j) >= z {
            continue;
        }
        let Some(fill) = &shapes[j] else { continue };
        if !fill.intersects(&reach).unwrap_or(false) {
            continue;
        }
        let runs = runs_along(&samples, fill, tol);
        let len: f64 = runs.iter().map(|r| length(r)).sum();
        if len < (LEAST_JOIN_MM * PIXELS_PER_MM).max(LEAST_JOIN_SHARE * length(line)) {
            continue;
        }
        let (mut left, mut right) = (0.0, 0.0);
        for r in &runs {
            left += area_within(&one_side(r, width / 2.0), fill);
            right += area_within(&one_side(r, -width / 2.0), fill);
        }
        if left == right {
            continue;
        }
        found.push((j, runs, len, if left > right { 1.0 } else { -1.0 }));
    }
    let best = found.iter().max_by(|a, b| a.2.total_cmp(&b.2))?;
    let (best_len, side) = (best.2, best.3);
    let fills: Vec<(usize, Vec<Vec<Point>>)> = found
        .iter()
        .filter(|f| f.3 == side && f.2 >= ALSO_JOIN_SHARE * best_len)
        .map(|f| (f.0, f.1.clone()))
        .collect();
    Some(Join { fills, side, length: best_len })
}

/// A fill's area with a joined stretch of satin line taken into account: cut
/// back to `d` inside the line (towards the fill, `side`), or reaching `-d`
/// past it when `d` is negative; the rest of the satin's width is cut away.
fn joined_shape(fill: &Geometry, run: &[Point], side: f64, half_width: f64, d: f64) -> Option<Geometry> {
    // past the satin's outer rail, with room for its pull compensation
    let outer = one_side(run, -side * (half_width + 0.5 * PIXELS_PER_MM))?;
    if d >= 0.0 {
        let cut = match one_side(run, side * d) {
            Some(inner) if d > 0.0 => outer.union(&inner).ok()?,
            _ => outer,
        };
        fill.difference(&cut).ok()
    } else {
        let reach = one_side(run, -side * -d)?;
        let cut = outer.difference(&reach).ok()?;
        fill.union(&reach).ok()?.difference(&cut).ok()
    }
}

/// Split a "a b" (or "a") parameter into its two values.
fn split_param(obj: &SourceObject, key: &str) -> Option<(f64, f64)> {
    let v = obj.params.get(key)?;
    let mut it = v.split_whitespace().filter_map(|x| x.parse::<f64>().ok());
    let a = it.next()?;
    Some((a, it.next().unwrap_or(a)))
}

fn with_inner(pair: (f64, f64), inner_first: bool, inner: f64) -> String {
    let (a, b) = if inner_first { (inner, pair.1) } else { (pair.0, inner) };
    format!("{a:.3} {b:.3}")
}

/// Joins satin lines to the fills below them. Objects keep their places: a
/// joined fill gets its new outline, a joining satin its feathered side.
pub(crate) fn join_fills(design: &Design) -> Option<(Design, BTreeMap<usize, Vec<String>>)> {
    let threshold = design.metadata.satin_threshold_px();
    let joining = |o: &SourceObject| {
        wants_join(o)
            && !ignored(o)
            && o.fill.is_none()
            && o.stroke.is_some()
            && !o.stroke_dashed
            && o.path.len() == 1
            && !is_applique(o)
            && kinds_for_object(o, threshold) == [ElementKind::Satin]
    };
    if !design.objects.iter().any(joining) {
        return None;
    }
    let px = PIXELS_PER_MM;
    let shapes: Vec<Option<Geometry>> = design
        .objects
        .iter()
        .map(|o| {
            let fill = o.fill.is_some()
                && !ignored(o)
                && !is_applique(o)
                && !shape::is_shape_satin(o)
                && !o.get_boolean_param(crate::prepare::LETTERING_PARAM, false);
            if fill { fill_polygon(&o.path) } else { None }
        })
        .collect();
    let mut objects = design.objects.clone();
    let mut notes: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    let mut new_shapes: BTreeMap<usize, Geometry> = BTreeMap::new();
    let mut joined_by: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    let mut joined_names: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (i, obj) in design.objects.iter().enumerate() {
        if !joining(obj) {
            if wants_join(obj) && !ignored(obj) {
                notes.entry(i).or_default().push(
                    "\"Join the fill below\" is on, but it only works on a satin made from one line (no fill of its own, not dashed), so it is sewn as usual.".into(),
                );
            }
            continue;
        }
        if obj.stroke_alignment != StrokeAlignment::Center {
            notes.entry(i).or_default().push(
                "\"Join the fill below\" only works on a stroke centred on its line (not aligned inside or outside), so it is sewn as usual.".into(),
            );
            continue;
        }
        let el = Element { index: i as u32, obj, kind: ElementKind::Satin, metadata: &design.metadata };
        let width = el.stroke_width();
        let Some(line) = flatten(&obj.path).into_iter().next().filter(|l| l.len() >= 2) else {
            continue;
        };
        let found = find_join(design, i, &line, width, &shapes);
        if let Some(j) = traced_above(design, i, &line, width, &shapes, found.as_ref().map_or(0.0, |f| f.length)) {
            notes.entry(i).or_default().push(format!(
                "\"Join the fill below\" is on, but the fill this line runs along, {}, is above it. Move the line above that fill to join them; until then it is sewn as usual.",
                name(&design.objects[j], j)
            ));
            continue;
        }
        let Some(join) = found else {
            notes.entry(i).or_default().push(
                "\"Join the fill below\" is on, but this line does not run along the edge of any fill below it, so it is sewn as usual.".into(),
            );
            continue;
        };
        let feather = (obj.float_param(JOIN_FILL_FEATHER, 50.0) / 100.0).clamp(0.0, 0.9);
        let overlap = obj.float_param(JOIN_FILL_OVERLAP, 0.2).max(0.0);
        // from the line towards the fill: the satin's inner rail is at width/2, its shortest
        // inner ends at width/2 - feather*width; the fill reaches `overlap` under those
        let d = width / 2.0 - feather * width - overlap;
        for (j, runs) in &join.fills {
            joined_by.entry(*j).or_default().push(obj.id.clone());
            // a fill that brings its own edge
            let of = &design.objects[*j];
            if has_satin_edge(of) {
                let round = shapes[*j].as_ref().and_then(|g| g.boundary().ok()).and_then(|b| b.length().ok()).unwrap_or(f64::MAX);
                if runs.iter().map(|r| length(r)).sum::<f64>() >= REPLACES_EDGE_SHARE * round {
                    objects[*j].params.remove(super::SATIN_EDGE);
                    objects[*j].stroke = None;
                    notes.entry(*j).or_default().push(format!("{} runs all round this fill and joins it, so it takes the place of the fill's own satin edge.", name(obj, i)));
                } else {
                    notes.entry(*j).or_default().push(format!("{} joins this fill, which has a satin edge of its own: the two satins lie on top of each other along the line. Turn one of them off.", name(obj, i)));
                    continue;
                }
            } else if of.stroke.is_some() {
                // (cutting it back would move its stroke too)
                notes.entry(*j).or_default().push(format!("{} joins this fill, which has a stroke of its own, so the fill is not cut back under it.", name(obj, i)));
                continue;
            }
            let current = match new_shapes.get(j) {
                Some(g) => Geom::clone(g).ok(),
                None => shapes[*j].as_ref().and_then(|g| Geom::clone(g).ok()),
            };
            let Some(mut g) = current else { continue };
            for run in runs {
                if let Some(next) = joined_shape(&g, run, join.side, width / 2.0, d) {
                    g = if next.is_valid().unwrap_or(false) { next } else { next.make_valid().unwrap_or(g) };
                }
            }
            new_shapes.insert(*j, g);
            joined_names.entry(*j).or_default().push(name(obj, i));
        }

        // the satin: feather the side that faces the fill. Rail 1 of a satin made from a line is
        // its offset to GEOS's negative (right) side, so the fill side is rail 1 when `side` < 0.
        let swap = obj.get_boolean_param("swap_satin_rails", false);
        let inner_first = (join.side < 0.0) != swap;
        let s = &mut objects[i];
        let decrease = split_param(obj, "random_width_decrease_percent").unwrap_or((0.0, 0.0));
        s.params.insert("random_width_decrease_percent".into(), with_inner(decrease, inner_first, feather * 100.0));
        if obj.get_boolean_param(JOIN_FILL_LONG_AND_SHORT, false) {
            s.params.insert(SATIN_LONG_AND_SHORT.into(), "True".into());
        }
        // underlay only where every stitch covers it: the outer part of the width
        let sure = width * (1.0 - feather);
        let unsure_mm = (width - sure) / px;
        if obj.get_boolean_param("center_walk_underlay", false) && !obj.params.contains_key("center_walk_underlay_position") {
            let from_outer = 50.0 * sure / width;
            s.params.insert("center_walk_underlay_position".into(), format!("{:.1}", if inner_first { 100.0 - from_outer } else { from_outer }));
        }
        if unsure_mm > 0.0 {
            let contour = split_param(obj, "contour_underlay_inset_mm").unwrap_or((0.4, 0.4));
            if obj.get_boolean_param("contour_underlay", false) {
                let inner = if inner_first { contour.0 } else { contour.1 } + unsure_mm;
                s.params.insert("contour_underlay_inset_mm".into(), with_inner(contour, inner_first, inner));
            }
            if obj.get_boolean_param("zigzag_underlay", false) {
                let zigzag = split_param(obj, "zigzag_underlay_inset_mm").unwrap_or((contour.0 * 0.5, contour.1 * 0.5));
                let inner = if inner_first { zigzag.0 } else { zigzag.1 } + unsure_mm;
                s.params.insert("zigzag_underlay_inset_mm".into(), with_inner(zigzag, inner_first, inner));
            }
        }
        let fill_names: Vec<String> = join.fills.iter().map(|(j, _)| name(&design.objects[*j], *j)).collect();
        let cut = join.fills.iter().any(|(j, _)| new_shapes.contains_key(j));
        notes.entry(i).or_default().push(format!(
            "Joins the fill {} along {:.0} mm of its edge: the side facing it has inner ends varied over {:.0}% of the width{}.",
            fill_names.join(" and "),
            join.length / px,
            feather * 100.0,
            if cut { format!(", and there the fill stops under the shortest of them ({:.1} mm under), so the two do not pile up", overlap / px) } else { String::new() },
        ));
    }
    for (j, by) in joined_by {
        objects[j].params.insert(JOINED_BY.into(), by.join(","));
    }
    if new_shapes.is_empty() && notes.is_empty() {
        return None;
    }
    for (j, g) in new_shapes {
        let f = &mut objects[j];
        let clockwise = flatten(&f.path)
            .into_iter()
            .max_by(|a, b| signed_area(a).abs().total_cmp(&signed_area(b).abs()))
            .map(|r| signed_area(&r) > 0.0)
            .unwrap_or(true);
        let original = f.knockout_original.clone().unwrap_or_else(|| f.path.clone());
        let path = area_paths(&g, clockwise);
        if path.is_empty() {
            continue;
        }
        f.path = path;
        f.knockout_original = Some(original);
        let by = joined_names.remove(&j).unwrap_or_default();
        notes.entry(j).or_default().push(format!(
            "Joined by {}: along {} the fill stops under the satin's varied inner ends instead of running under it.",
            by.join(" and "),
            if by.len() == 1 { "it" } else { "them" }
        ));
    }
    Some((Design { objects, ..design.clone() }, notes))
}
