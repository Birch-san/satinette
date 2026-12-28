//! Tack-down and lock stitches (port of `lib/stitch_plan/lock_stitch.py`).

use crate::geom::{interpolate, Point, PIXELS_PER_MM};
use crate::plan::{Stitch, Tags};
use crate::svgpath;

#[derive(Clone, Debug, PartialEq)]
enum Definition {
    /// Offsets along the first stitch, relative to its (clamped) length.
    Relative(&'static str),
    /// Offsets along the path in units of the absolute scale.
    Absolute(String),
    /// A little SVG drawing; its last segment is aligned to the first stitch.
    Svg(String),
}

pub const LOCK_IDS_START: [&str; 10] =
    ["half_stitch", "arrow", "back_forth", "bowtie", "cross", "star", "simple", "triangle", "zigzag", "custom"];
pub const LOCK_IDS_END: [&str; 10] =
    ["half_stitch", "arrow", "back_forth", "cross", "bowtie", "star", "simple", "triangle", "zigzag", "custom"];

fn builtin(id: &str) -> Option<Definition> {
    Some(match id {
        "half_stitch" => Definition::Relative("0 0.5 1 0.5 0"),
        "arrow" => Definition::Svg("M 0.5,0.3 0.3,1.31 -0.11,0.68 H 0.9 L 0.5,1.31 0.4,0.31 V 0.31 1.3".into()),
        "back_forth" => Definition::Absolute("1 1 -1 -1".into()),
        "bowtie" => Definition::Svg("M 0,0 -0.39,0.97 0.3,0.03 0.14,1.02 0,0 V 0.15".into()),
        "cross" => Definition::Svg("M 0,0 -0.7,-0.7 0.7,0.7 0,0 -0.7,0.7 0.7,-0.7 0,0 -0,-0.7".into()),
        "star" => Definition::Svg("M 0.67,-0.2 C 0.27,-0.06 -0.22,0.11 -0.67,0.27 L 0.57,0.33 -0.5,-0.27 0,0.67 V 0 -0.5".into()),
        "simple" => Definition::Svg("M -0.03,0 0.09,0.81 0,1.49 V 0 0.48".into()),
        "triangle" => Definition::Svg("M -0.26,0.33 H 0.55 L 0,0.84 V 0 L 0.34,0.82".into()),
        "zigzag" => Definition::Svg("M -0.25,0.2 0.17,0.77 -0.22,1.45 0.21,2.05 -0.03,3 0,0".into()),
        _ => return None,
    })
}

const HALF_STITCH: Definition = Definition::Relative("0 0.5 1 0.5 0");

fn string_to_floats(s: &str) -> Vec<f64> {
    // Ink/Stitch: [float(i) for i in s.split(" ")] with empty parts skipped;
    // a parse error makes the whole thing invalid.
    let mut out = Vec::new();
    for part in s.split(' ').filter(|p| !p.is_empty()) {
        match part.parse::<f64>() {
            Ok(v) => out.push(v),
            Err(_) => return Vec::new(),
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct LockStitch {
    definition: Definition,
    /// percent / 100
    scale_percent: f64,
    /// Used as-is by Ink/Stitch. (`lock_*_scale_mm` goes through
    /// `get_float_param`, so the value is already in px.)
    scale_absolute: f64,
}

impl LockStitch {
    /// `start`: tack-down (true) or lock at the end (false).
    /// `custom_path` is consulted only when `id == "custom"`.
    pub fn new(id: &str, custom_path: &str, scale_percent: f64, scale_absolute: f64) -> LockStitch {
        let definition = if id == "custom" {
            custom_definition(custom_path)
        } else {
            builtin(id).unwrap_or(HALF_STITCH)
        };
        LockStitch { definition, scale_percent: scale_percent / 100.0, scale_absolute }
    }

    pub fn stitches(&self, stitches: &[Stitch], pos_start: bool) -> Vec<Stitch> {
        if stitches.len() < 2 {
            return Vec::new();
        }
        let pts: Vec<Point> = if pos_start {
            stitches.iter().map(Stitch::point).collect()
        } else {
            stitches.iter().rev().map(Stitch::point).collect()
        };
        match &self.definition {
            Definition::Relative(path) => relative(&pts, path, pos_start),
            Definition::Absolute(path) => absolute(&pts, path, pos_start, self.scale_absolute),
            Definition::Svg(path) => svg(&pts, path, pos_start, self.scale_percent),
        }
    }
}

fn custom_definition(path: &str) -> Definition {
    if path.is_empty() {
        return HALF_STITCH;
    }
    let numeric = path.trim_start_matches(' ').chars().all(|c| c.is_ascii_digit() || matches!(c, ' ' | '.' | ',' | '-'));
    if !numeric {
        let cmds = svgpath::parse_path(path);
        if svgpath::end_points(&cmds).len() < 3 {
            HALF_STITCH
        } else {
            Definition::Svg(path.to_string())
        }
    } else if string_to_floats(path).is_empty() {
        HALF_STITCH
    } else {
        Definition::Absolute(path.to_string())
    }
}

fn direction_and_length(pts: &[Point]) -> (Point, f64) {
    let mut i = 1;
    loop {
        if pts.len() < i + 1 || i > 15 {
            return (Point::new(1.0, 0.0), 0.5);
        }
        let to_previous = pts[i] - pts[0];
        let length = to_previous.length();
        if length <= 0.5 * PIXELS_PER_MM {
            i += 1;
            continue;
        }
        let direction = to_previous.unit();
        let length = length.max(0.5 * PIXELS_PER_MM).min(1.5 * PIXELS_PER_MM);
        return (direction, length);
    }
}

fn relative(pts: &[Point], path: &str, pos_start: bool) -> Vec<Stitch> {
    let mut path = string_to_floats(path);
    if path.len() > 1 && !pos_start {
        path.remove(0);
    }
    let (direction, length) = direction_and_length(pts);
    path.iter().map(|delta| Stitch::tagged(pts[0] + direction * (delta * length), Tags::LOCK_STITCH)).collect()
}

fn absolute(pts: &[Point], path: &str, pos_start: bool, scale_absolute: f64) -> Vec<Stitch> {
    let path = string_to_floats(path);
    let mut lock_pos: Vec<f64> = Vec::with_capacity(path.len());
    let mut lock = 0.0;
    if pos_start {
        for tie in path.iter().rev() {
            lock -= tie * scale_absolute;
            lock_pos.insert(0, lock);
        }
    } else {
        for tie in &path {
            lock += tie * scale_absolute;
            lock_pos.push(lock);
        }
    }
    let max_lock_length = lock_pos.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let mut upcoming = vec![pts[0]];
    for p in &pts[1..] {
        let to_start = *p - *upcoming.last().unwrap();
        upcoming.push(*p);
        if to_start.length() >= max_lock_length {
            break;
        }
    }
    lock_pos
        .iter()
        .map(|&tie| {
            if tie < 0.0 {
                // Note: the reference does not tag these as lock stitches.
                Stitch::at(pts[0] + (pts[1] - pts[0]).unit() * tie)
            } else {
                Stitch::tagged(interpolate(&upcoming, tie), Tags::LOCK_STITCH)
            }
        })
        .collect()
}

fn svg(pts: &[Point], path: &str, pos_start: bool, scale_percent: f64) -> Vec<Stitch> {
    let cmds = svgpath::parse_path(path);
    let k = PIXELS_PER_MM * scale_percent;
    let end_points: Vec<Point> = svgpath::end_points(&cmds).into_iter().map(|p| p * k).collect();
    if end_points.len() < 2 {
        return Vec::new();
    }
    let lock_start = end_points[end_points.len() - 2];
    let lock_end = end_points[end_points.len() - 1];
    let lock_angle = (lock_end - lock_start).angle();
    let stitch_angle = (pts[1] - pts[0]).angle();
    let rot = stitch_angle - lock_angle;
    let translate = pts[0] - lock_start;
    let transformed = end_points[..end_points.len() - 2].iter().map(|p| {
        let r = (*p - lock_start).rotate(rot) + lock_start;
        r + translate
    });
    let mut out: Vec<Stitch> = transformed.map(|p| Stitch::tagged(p, Tags::LOCK_STITCH)).collect();
    if !pos_start {
        out.reverse();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_stitch_start() {
        let lock = LockStitch::new("half_stitch", "", 100.0, 0.7 * PIXELS_PER_MM);
        let stitches = [Stitch::new(0.0, 0.0), Stitch::new(10.0, 0.0)];
        let out = lock.stitches(&stitches, true);
        let xs: Vec<f64> = out.iter().map(|s| s.x).collect();
        let l = 1.5 * PIXELS_PER_MM;
        assert_eq!(xs, vec![0.0, 0.5 * l, l, 0.5 * l, 0.0]);
        assert!(out.iter().all(|s| s.has_tag(Tags::LOCK_STITCH)));
        // at the end the leading 0 is dropped and it runs backwards from the last stitch
        let out = lock.stitches(&stitches, false);
        assert_eq!(out.len(), 4);
        assert_eq!(out[0].x, 10.0 - 0.5 * l);
    }
}
