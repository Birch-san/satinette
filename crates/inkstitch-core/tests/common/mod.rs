//! Shared helpers for integration tests that compare our stitches with the
//! Ink/Stitch oracle (the real Ink/Stitch v3.3.0 run headless with
//! `--extension=output --format=csv`).
//!
//! Use from any integration test in this crate with:
//!
//! ```ignore
//! mod common;
//! use common::*;
//!
//! let reference = read_oracle_csv(&fixture_path("running_stitch/line_default.csv"));
//! let ours = stitch_plan_to_csv_rows(&plan);
//! assert_rows_match(&ours, &reference, 1e-6, "line_default");
//! ```
//!
//! What is here:
//!
//! * [`fixture_path`] — path of a file under `tests/fixtures/`.
//! * [`read_oracle_csv`] — the `*` rows (`index, command, x, y`) of an oracle
//!   CSV as [`CsvRow`]s. Coordinates are in 1/10 mm, y down, origin at the
//!   centre of the stitch plan's bounding box.
//! * [`stitch_plan_to_csv_rows`] — converts a [`StitchPlan`] (px) to the same
//!   rows and coordinate space, the way `lib/output.py` feeds pystitch:
//!   one row per stitch (`JUMP` / `TRIM` / `COLOR_CHANGE` / `STOP` /
//!   `STITCH`), then `END` at the last position; origin = bbox centre of all
//!   stitches; scale = 10 / PIXELS_PER_MM.
//!   LIMITATION: pystitch's encoder post-processes the command stream around
//!   trims and colour changes; this helper does not. It is exact for
//!   single-colour, trim-free plans (what element-level tests need). For
//!   anything else go through the `emb-formats` crate's CSV writer.
//! * [`assert_rows_match`] / [`compare_rows`] — sequence comparison with a
//!   coordinate tolerance and a readable report of the first differences.
//! * [`half_stitch_locks`] — the default tie-in / tie-off pair an element
//!   gets (`lock_start`/`lock_end` = `half_stitch`).
//! * [`plan_for_groups`] — `stitch_groups_to_stitch_plan` with the Ink/Stitch
//!   default settings (collapse_len 3 mm, min stitch 0.1 mm, ties enabled).
//! * [`SvgFixture`] — a deliberately tiny reader for the single-`<path>` test
//!   SVGs in `tests/fixtures`: gives the path data, id, stroke width and the
//!   `inkstitch:*` attributes (as a [`ParamAccess`] implementor, so `_mm`
//!   values come back in px exactly as in the engine). It is NOT an SVG
//!   parser: no transforms, no groups, no CSS beyond `stroke-width` in
//!   `style`. Root `<svg width height>` without viewBox means user units are
//!   px.
#![allow(dead_code)]

use inkstitch_core::design::Color;
use inkstitch_core::geom::PIXELS_PER_MM;
use inkstitch_core::lock::LockStitch;
use inkstitch_core::params::ParamAccess;
use inkstitch_core::plan::{stitch_groups_to_stitch_plan, StitchGroup, StitchPlan};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// One `*` row of a stitch CSV.
#[derive(Clone, Debug, PartialEq)]
pub struct CsvRow {
    pub command: String,
    pub x: f64,
    pub y: f64,
}

/// `tests/fixtures/<relative>` of this crate.
pub fn fixture_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join(relative)
}

/// Parse the stitch rows (`"*","index","COMMAND","x","y"`) of an oracle CSV.
pub fn read_oracle_csv(path: &Path) -> Vec<CsvRow> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    parse_oracle_csv(&text)
}

pub fn parse_oracle_csv(text: &str) -> Vec<CsvRow> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split(',').map(|f| f.trim().trim_matches('"')).collect();
        if fields.first() != Some(&"*") || fields.len() < 5 {
            continue;
        }
        let x: f64 = fields[3].parse().unwrap_or_else(|_| panic!("bad x in CSV row: {line}"));
        let y: f64 = fields[4].parse().unwrap_or_else(|_| panic!("bad y in CSV row: {line}"));
        rows.push(CsvRow { command: fields[2].to_string(), x, y });
    }
    rows
}

/// Convert a stitch plan to oracle CSV rows (see the module docs for the
/// limitation around trims and colour changes).
pub fn stitch_plan_to_csv_rows(plan: &StitchPlan) -> Vec<CsvRow> {
    let scale = 10.0 / PIXELS_PER_MM;
    let Some((min_x, min_y, max_x, max_y)) = plan.bounding_box() else {
        return Vec::new();
    };
    let (ox, oy) = ((max_x + min_x) / 2.0, (max_y + min_y) / 2.0);
    let mut rows = Vec::new();
    let mut last = (0.0, 0.0);
    for (_, s) in plan.iter_stitches() {
        let command = if s.jump {
            "JUMP"
        } else if s.trim {
            "TRIM"
        } else if s.color_change {
            "COLOR_CHANGE"
        } else if s.stop {
            "STOP"
        } else {
            "STITCH"
        };
        last = ((s.x - ox) * scale, (s.y - oy) * scale);
        rows.push(CsvRow { command: command.to_string(), x: last.0, y: last.1 });
    }
    rows.push(CsvRow { command: "END".to_string(), x: last.0, y: last.1 });
    rows
}

/// Compare two row sequences. Returns `(max coordinate error over the common
/// prefix of matching commands, list of human-readable problems)`.
pub fn compare_rows(ours: &[CsvRow], reference: &[CsvRow], tolerance: f64) -> (f64, Vec<String>) {
    let mut problems = Vec::new();
    let mut max_err: f64 = 0.0;
    if ours.len() != reference.len() {
        problems.push(format!("row count differs: ours {} vs reference {}", ours.len(), reference.len()));
    }
    for (i, (a, b)) in ours.iter().zip(reference).enumerate() {
        let err = (a.x - b.x).abs().max((a.y - b.y).abs());
        if a.command != b.command {
            problems.push(format!("row {i}: command {} vs {}", a.command, b.command));
        } else if !(err <= tolerance) {
            problems.push(format!("row {i} {}: ours ({}, {}) vs reference ({}, {}) err {err:e}", a.command, a.x, a.y, b.x, b.y));
        }
        if err.is_finite() {
            max_err = max_err.max(err);
        } else {
            max_err = f64::INFINITY;
        }
    }
    (max_err, problems)
}

/// Panic with a report unless the sequences match within `tolerance`
/// (1/10 mm units). Returns the maximum coordinate error.
pub fn assert_rows_match(ours: &[CsvRow], reference: &[CsvRow], tolerance: f64, what: &str) -> f64 {
    let (max_err, problems) = compare_rows(ours, reference, tolerance);
    if !problems.is_empty() {
        let shown: Vec<&String> = problems.iter().take(12).collect();
        panic!("{what}: {} problem(s), max err {max_err:e}\n{}", problems.len(), shown.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n"));
    }
    max_err
}

/// Default lock stitches of an element: half stitch at both ends
/// (scale 100 %, absolute scale 0.7 mm).
pub fn half_stitch_locks() -> (Option<LockStitch>, Option<LockStitch>) {
    let lock = || LockStitch::new("half_stitch", "", 100.0, 0.7 * PIXELS_PER_MM);
    (Some(lock()), Some(lock()))
}

/// A black stitch group with the default lock stitches.
pub fn default_group(points: impl IntoIterator<Item = inkstitch_core::geom::Point>) -> StitchGroup {
    let mut group = StitchGroup::from_points(Color::BLACK, points, inkstitch_core::plan::Tags::NONE);
    group.lock_stitches = half_stitch_locks();
    group
}

/// `stitch_groups_to_stitch_plan` with Ink/Stitch's default metadata
/// (collapse_len_mm 3.0, min_stitch_len_mm 0.1, ties enabled).
pub fn plan_for_groups(groups: &[StitchGroup]) -> StitchPlan {
    stitch_groups_to_stitch_plan(groups, 3.0, 0.1, false, None)
}

/// Minimal reader for the single-path fixture SVGs (see module docs).
#[derive(Clone, Debug, Default)]
pub struct SvgFixture {
    /// The path's `d` attribute.
    pub d: String,
    /// The path's `id` (Ink/Stitch's default random seed).
    pub id: String,
    /// `stroke-width` from the style attribute, px (default 1).
    pub stroke_width: f64,
    /// `inkstitch:*` attributes, without the prefix.
    pub params: BTreeMap<String, String>,
}

impl SvgFixture {
    pub fn load(path: &Path) -> SvgFixture {
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
        SvgFixture::parse(&text)
    }

    pub fn parse(text: &str) -> SvgFixture {
        let start = text.find("<path").expect("fixture has a <path>");
        let end = start + text[start..].find('>').expect("unterminated <path>");
        let element = &text[start + 5..end];
        let mut fixture = SvgFixture { stroke_width: 1.0, ..Default::default() };
        // attributes: name="value"
        let mut rest = element;
        while let Some(eq) = rest.find("=\"") {
            let name = rest[..eq].trim().rsplit(char::is_whitespace).next().unwrap_or("").to_string();
            let after = &rest[eq + 2..];
            let close = after.find('"').expect("unterminated attribute");
            let value = &after[..close];
            rest = &after[close + 1..];
            match name.as_str() {
                "d" => fixture.d = value.to_string(),
                "id" => fixture.id = value.to_string(),
                "style" => {
                    for decl in value.split(';') {
                        if let Some((k, v)) = decl.split_once(':') {
                            if k.trim() == "stroke-width" {
                                fixture.stroke_width = v.trim().trim_end_matches("px").parse().expect("numeric stroke-width");
                            }
                        }
                    }
                }
                _ => {
                    if let Some(param) = name.strip_prefix("inkstitch:") {
                        fixture.params.insert(param.to_string(), value.to_string());
                    }
                }
            }
        }
        fixture
    }
}

impl ParamAccess for SvgFixture {
    fn raw_param(&self, name: &str) -> Option<&str> {
        self.params.get(name).map(String::as_str)
    }
}
