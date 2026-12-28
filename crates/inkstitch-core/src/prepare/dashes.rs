//! Dashed satin (ours): a satin made from one line, sewn as a row of short
//! satins (the dashes) joined by a single stitch along the line across each
//! gap, so there is no knot or trim between them. The gaps are stretched a
//! little so the line starts and ends on a whole dash (a closed line is all
//! dashes and gaps). Each dash keeps the satin's settings, round caps
//! included, as Affinity draws a dashed stroke with its caps.

use super::ignored;
use crate::design::{Paint, SourceObject};
use crate::elements::{kinds_for_object, ElementKind};
use crate::geom::{flatten, substring, Point, SubPath, PIXELS_PER_MM};
use crate::params::ParamAccess;

/// On a satin line: sew it as dashes.
pub const SATIN_DASHED: &str = "satin_dashed";
pub const DASH_LENGTH: &str = "satin_dash_length_mm";
pub const DASH_GAP: &str = "satin_dash_gap_mm";
pub const DASH_KEYS: [&str; 3] = [SATIN_DASHED, DASH_LENGTH, DASH_GAP];

/// Whether an object is a satin made from one line that should be dashed.
pub fn wants_dashes(obj: &SourceObject, satin_threshold_px: f64) -> bool {
    obj.get_boolean_param(SATIN_DASHED, false)
        && !ignored(obj)
        && obj.fill.is_none()
        && obj.stroke.is_some()
        && obj.path.len() == 1
        && kinds_for_object(obj, satin_threshold_px) == [ElementKind::Satin]
}

fn length(line: &[Point]) -> f64 {
    line.windows(2).map(|w| w[0].distance(w[1])).sum()
}

fn open_path(points: Vec<Point>) -> Vec<SubPath> {
    vec![SubPath { nodes: points.into_iter().map(|p| [p, p, p]).collect(), closed: false, closed_absolute: false }]
}

/// Where the dashes lie along a line of length `total`: (start, end) of each.
pub fn dash_spans(total: f64, dash: f64, gap: f64, closed: bool) -> Vec<(f64, f64)> {
    if dash <= 0.0 || total <= dash {
        return vec![(0.0, total)];
    }
    let gap = gap.max(0.0);
    if closed {
        // as many dash-and-gap pairs as fit, the gaps stretched to close the loop
        let n = (total / (dash + gap)).floor().max(1.0) as usize;
        let g = total / n as f64 - dash;
        return (0..n).map(|k| (k as f64 * (dash + g), k as f64 * (dash + g) + dash)).collect();
    }
    // a dash at each end: n dashes and n - 1 gaps, the gaps stretched to fit
    let n = ((total + gap) / (dash + gap)).floor().max(1.0) as usize;
    if n == 1 {
        return vec![(0.0, total)];
    }
    let g = (total - n as f64 * dash) / (n - 1) as f64;
    (0..n).map(|k| (k as f64 * (dash + g), k as f64 * (dash + g) + dash)).collect()
}

/// The parts a dashed satin is sewn as, in order, and a note on them. `before` is the object
/// sewn just before it, if any: the dashes start from the end of the line nearer to it, as the
/// whole satin would (it starts at its nearest point).
pub(super) fn dash_parts(obj: &SourceObject, before: Option<&SourceObject>) -> (Vec<SourceObject>, String) {
    let px = PIXELS_PER_MM;
    // dash and gap as seen: round or square caps reach half the width past each end of a dash's line
    let caps = matches!(obj.params.get("svg:stroke-linecap").map(String::as_str), Some("round") | Some("square"));
    let reach = if caps { obj.stroke_width / 2.0 } else { 0.0 };
    let seen_dash = obj.float_param(DASH_LENGTH, 3.0).max(0.3 * px);
    let seen_gap = obj.float_param(DASH_GAP, 1.5).max(0.0);
    let dash = (seen_dash - 2.0 * reach).max(0.1 * px);
    let gap = seen_gap + (seen_dash - dash);
    let closed = obj.path[0].closed;
    let Some(mut line) = flatten(&obj.path).into_iter().next().filter(|l| l.len() >= 2) else {
        return (vec![obj.clone()], String::new());
    };
    if let Some(prev) = before {
        let pts: Vec<Point> = flatten(&prev.path).into_iter().flatten().collect();
        let near = |p: Point| pts.iter().map(|q| q.distance(p)).fold(f64::MAX, f64::min);
        if !closed && !pts.is_empty() && near(*line.last().unwrap()) < near(line[0]) {
            line.reverse();
        }
    }
    let total = length(&line);
    let spans = dash_spans(total, dash, gap, closed);
    if spans.len() < 2 {
        return (vec![obj.clone()], format!("Dashed, but the line ({:.1} mm) is too short for more than one dash, so it is sewn whole.", total / px));
    }
    let mut parts = Vec::with_capacity(2 * spans.len());
    let color = obj.stroke.as_ref().map(|p| p.color()).unwrap_or_default();
    let gap_part = |from: f64, to: f64| -> SourceObject {
        let mut params = std::collections::BTreeMap::new();
        // one stitch across the gap (it is short)
        params.insert("running_stitch_length_mm".to_string(), format!("{:.3}", (to - from) / px + 0.05));
        for k in ["_layer_index", super::BASTING_PARAM, "random_seed"] {
            if let Some(v) = obj.params.get(k) {
                params.insert(k.to_string(), v.clone());
            }
        }
        params.insert("knockout_cover".into(), "False".into());
        SourceObject {
            id: obj.id.clone(),
            label: obj.label.clone(),
            path: open_path(substring(&line, from, to)),
            stroke: Some(Paint::Solid(color)),
            stroke_width: 0.1,
            params,
            ..Default::default()
        }
    };
    for (k, &(a, b)) in spans.iter().enumerate() {
        let mut d = obj.clone();
        d.path = open_path(substring(&line, a, b));
        for key in DASH_KEYS {
            d.params.remove(key);
        }
        // rungs and ends are stored for the whole line
        for key in [crate::elements::satin::shape::RUNGS_PARAM, crate::elements::satin::shape::ENDS_PARAM] {
            d.params.remove(key);
        }
        if k > 0 {
            d.commands.retain(|c| c.name == "trim" || c.name == "stop");
        }
        parts.push(d);
        if let Some(&(next, _)) = spans.get(k + 1) {
            parts.push(gap_part(b, next));
        } else if closed && b < total - 1e-6 {
            // the last gap closes the loop
            parts.push(gap_part(b, total));
        }
    }
    let gaps = if spans.len() >= 2 { spans[1].0 - spans[0].1 } else { 0.0 };
    let shrink = seen_dash - dash;
    let note = format!(
        "Dashed: {} dashes of {:.1} mm, {:.1} mm apart{} (the gaps stretched from {:.1} mm so the line {}), each sewn as its own satin and joined by a single stitch along the line, with no knots or trims between them.",
        spans.len(),
        (dash + shrink) / px,
        (gaps - shrink).max(0.0) / px,
        if caps { ", caps included" } else { "" },
        seen_gap / px,
        if closed { "closes evenly" } else { "starts and ends on a whole dash" },
    );
    (parts, note)
}
