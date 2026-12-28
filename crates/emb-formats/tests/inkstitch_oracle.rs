//! Regression tests against the real Ink/Stitch v3.3.0 (`--extension=output`).
//!
//! The stitch engine is not involved: the stitch plan is rebuilt from the
//! oracle's own CSV dump (see `common::plan_from_csv`), written with
//! `write_plan`, and the result compared with the oracle's JEF (byte for byte,
//! except the 14 timestamp bytes) and CSV.
//!
//! * `fixtures/inkstitch/*.svg` are tiny documents made of `manual_stitch`
//!   paths with every node on whole pixels, so the plan is known exactly: the
//!   rebuilt coordinates are snapped to whole px and the CSV must then match
//!   as text (all lines except the `$` thread table, which carries catalogue
//!   names from Ink/Stitch's thread palettes).
//! * The user's sample designs are not in the repository. Their oracle output
//!   is looked for in `$EMB_FORMATS_SAMPLE_REFS` (default: the scratch area
//!   used during the port) and the tests are skipped when it is absent. For
//!   those the plan is only known to ~1e-13, so CSV rows are compared
//!   numerically.

mod common;

use common::*;
use emb_formats::{constants, read_jef_header, read_jef_with, write_plan, encode_plan, Format, JefReadSettings, WriteSettings};
use inkstitch_core::{Design, Point, StitchPlan, PIXELS_PER_MM};
use std::path::{Path, PathBuf};

fn cases(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<_> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|e| e == "csv").unwrap_or(false) && p.with_extension("jef").exists())
        .collect();
    v.sort();
    v
}

struct Rebuilt {
    plan: StitchPlan,
    design: Design,
    ref_csv: String,
    ref_jef: Vec<u8>,
}

/// `grid`: the fixture was drawn on whole pixels and its first stitch is at
/// (100, 100) px. Fixture names carry what the CSV cannot tell:
/// `origin-X-Y-…` has an origin command at (X, Y) px, `rotate-D-…` has
/// `rotate_on_export` = D degrees, `stoppos…` has a stop_position command.
fn rebuild(csv_path: &Path, grid: bool) -> Rebuilt {
    let ref_csv = std::fs::read_to_string(csv_path).unwrap();
    let ref_jef = std::fs::read(csv_path.with_extension("jef")).unwrap();
    let mut csv = parse_csv(&ref_csv);
    let scale = 10.0 / PIXELS_PER_MM;
    let mut design = Design { name: csv.name.clone().unwrap_or_default(), ..Design::default() };
    let stem = csv_path.file_stem().unwrap().to_string_lossy().into_owned();
    let parts: Vec<&str> = stem.split('-').collect();
    if grid && parts[0] == "rotate" {
        let degrees: f64 = parts[1].parse().unwrap();
        design.metadata.rotate_on_export = degrees;
        // Undo the rotation (row vectors: x' = x cos - y sin, y' = x sin + y cos).
        let (st, ct) = degrees.to_radians().sin_cos();
        for row in &mut csv.rows {
            let (x, y) = (row.x, row.y);
            row.x = x * ct + y * st;
            row.y = -x * st + y * ct;
        }
    }
    if grid && parts[0] == "origin" {
        design.origin = Some(Point::new(parts[1].parse().unwrap(), parts[2].parse().unwrap()));
    }
    let mut plan = if grid {
        let first = &csv.rows[0];
        let offset = (100.0 - first.x / scale, 100.0 - first.y / scale);
        plan_from_csv(&csv, offset, f64::round)
    } else {
        plan_from_csv(&csv, (0.0, 0.0), |v| v)
    };
    // With a stop_position command the JUMP in front of each STOP is not part
    // of the plan: write_plan must add it.
    if grid && stem.starts_with("stoppos") {
        for block in &mut plan.color_blocks {
            let mut i = 1;
            while i < block.stitches.len() {
                if block.stitches[i].stop && block.stitches[i - 1].jump {
                    let j = block.stitches.remove(i - 1);
                    design.stop_position = Some(Point::new(j.x, j.y));
                    // The CSV shows the STOP where the needle is (the stop
                    // position); in the plan it sits on the stitch before it
                    // (`ColorBlock.add_stitch(stop=True)`), which matters
                    // for the bounding box.
                    if i >= 2 {
                        let (px, py) = (block.stitches[i - 2].x, block.stitches[i - 2].y);
                        block.stitches[i - 1].x = px;
                        block.stitches[i - 1].y = py;
                    }
                } else {
                    i += 1;
                }
            }
        }
        assert!(design.stop_position.is_some(), "{stem}: no stop position jump found");
    }
    Rebuilt { plan, design, ref_csv, ref_jef }
}

fn check_jef(name: &str, r: &Rebuilt, failures: &mut Vec<String>) {
    let ours = write_plan(&r.plan, &r.design, Format::Jef, &WriteSettings::default()).unwrap();
    match first_diff(&mask_date(&ours), &mask_date(&r.ref_jef)) {
        None => eprintln!("{name}: JEF identical ({} bytes, date masked)", ours.len()),
        Some(d) => failures.push(format!("{name}: JEF differs: {d}")),
    }
}

fn check_csv_numeric(name: &str, r: &Rebuilt, failures: &mut Vec<String>) {
    let ours = String::from_utf8(write_plan(&r.plan, &r.design, Format::Csv, &WriteSettings::default()).unwrap()).unwrap();
    let (o, e) = (parse_csv(&ours), parse_csv(&r.ref_csv));
    if o.rows.len() != e.rows.len() {
        failures.push(format!("{name}: CSV has {} rows, reference {}", o.rows.len(), e.rows.len()));
        return;
    }
    let mut worst = 0.0f64;
    for (i, (a, b)) in o.rows.iter().zip(&e.rows).enumerate() {
        let d = (a.x - b.x).abs().max((a.y - b.y).abs());
        worst = worst.max(d);
        if a.command != b.command || d > 1e-9 {
            failures.push(format!("{name}: CSV row {i}: ours {a:?} reference {b:?}"));
            return;
        }
    }
    // Everything that is not a coordinate must match as text.
    let strip = |t: &str| -> Vec<String> {
        without_thread_rows(t)
            .into_iter()
            .filter(|l| !l.starts_with("\">\",\"EXTENTS_"))
            .map(|l| if l.starts_with("\"*\"") { l.split("\",\"").take(3).collect::<Vec<_>>().join("|") } else { l.to_string() })
            .collect()
    };
    if strip(&ours) != strip(&r.ref_csv) {
        failures.push(format!("{name}: CSV header / command columns differ"));
        return;
    }
    eprintln!("{name}: CSV {} rows identical commands, max coordinate difference {worst:.1e}", o.rows.len());
}

fn check_csv_exact(name: &str, r: &Rebuilt, failures: &mut Vec<String>) {
    let ours = String::from_utf8(write_plan(&r.plan, &r.design, Format::Csv, &WriteSettings::default()).unwrap()).unwrap();
    let (o, e) = (without_thread_rows(&ours), without_thread_rows(&r.ref_csv));
    if o != e {
        let line = o.iter().zip(&e).position(|(a, b)| a != b).unwrap_or(o.len().min(e.len()));
        failures.push(format!("{name}: CSV text differs at line {}: ours {:?} reference {:?}", line + 1, o.get(line), e.get(line)));
    } else {
        eprintln!("{name}: CSV identical as text ({} lines, thread table excluded)", o.len());
    }
}

/// Reading the oracle's JEF back gives the encoded stitch sequence that was
/// written: same commands, same (integer) positions.
fn check_roundtrip(name: &str, r: &Rebuilt, failures: &mut Vec<String>) {
    let settings = WriteSettings::default();
    let encoded = encode_plan(&r.plan, &r.design, Format::Jef, &settings).unwrap();
    let read = read_jef_with(&r.ref_jef, &JefReadSettings::raw()).unwrap();

    // What the writer stores: positions accumulate rounded deltas; a TRIM is
    // three zero-length jumps, which read back as three TRIMs; a STOP is
    // stored like a colour change and told apart by palette index 0. The
    // format cannot tell a jump that moves less than half a unit from a
    // trim record, so the reader reports such a jump as a TRIM as well.
    let mut expected: Vec<(u32, f64, f64)> = Vec::new();
    let (mut xx, mut yy) = (0.0f64, 0.0f64);
    let mut color_toggled = false;
    for s in &encoded.stitches {
        let dx = (s.x - xx).round_ties_even();
        let dy = (s.y - yy).round_ties_even();
        xx += dx;
        yy += dy;
        match s.flags() {
            constants::TRIM => expected.extend([(constants::TRIM, xx, yy); 3]),
            constants::JUMP if dx == 0.0 && dy == 0.0 => expected.push((constants::TRIM, xx, yy)),
            constants::COLOR_CHANGE => {
                color_toggled = false;
                expected.push((constants::COLOR_CHANGE, xx, yy));
            }
            constants::STOP => {
                // The writer alternates the palette entry of successive stops
                // within a colour between 0 and the colour itself, so only
                // every other stop can be recognised by the reader; the
                // others come back as colour changes (to the same colour).
                color_toggled = !color_toggled;
                expected.push((if color_toggled { constants::STOP } else { constants::COLOR_CHANGE }, xx, yy));
            }
            f => expected.push((f, xx, yy)),
        }
    }
    let got: Vec<(u32, f64, f64)> = read.stitches.iter().map(|s| (s.flags(), s.x, s.y)).collect();
    if got != expected {
        let i = got.iter().zip(&expected).position(|(a, b)| a != b).unwrap_or(got.len().min(expected.len()));
        failures.push(format!(
            "{name}: read_jef differs from what was written at command {i}: read {:?}, written {:?} ({} vs {} commands)",
            got.get(i),
            expected.get(i),
            got.len(),
            expected.len()
        ));
        return;
    }
    // Threads: one per non-zero palette entry (zero entries mark stops).
    let header = read_jef_header(&r.ref_jef).unwrap();
    let threads = header.palette.iter().filter(|i| **i != 0).count();
    if read.threadlist.len() != threads {
        failures.push(format!("{name}: read {} threads, palette has {threads}", read.threadlist.len()));
    }
    let blocks = 1 + encoded.count_color_changes();
    if header.color_count as usize != blocks + encoded.count_stitch_commands(constants::STOP) {
        failures.push(format!("{name}: header colour count {}", header.color_count));
    }
    // And the default reader settings (what pystitch / Ink/Stitch use) must at least read it.
    let default_read = emb_formats::read_jef(&r.ref_jef).unwrap();
    assert_eq!(default_read.threadlist.len(), threads);
    eprintln!("{name}: read_jef round trip ok ({} commands, hoop code {}, half size {}x{})", got.len(), header.hoop_code, header.half_width, header.half_height);
}

#[test]
fn inkstitch_fixtures() {
    let dir = fixtures_dir().join("inkstitch");
    let list = cases(&dir);
    assert!(!list.is_empty(), "no fixtures found");
    let mut failures = Vec::new();
    for path in &list {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let r = rebuild(path, true);
        check_jef(&name, &r, &mut failures);
        check_csv_exact(&name, &r, &mut failures);
        check_roundtrip(&name, &r, &mut failures);
    }
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}

/// Ink/Stitch output (`NAME.csv`, `NAME.jef`) for designs that are not in the repository.
fn sample_refs_dir() -> PathBuf {
    std::env::var_os("EMB_FORMATS_SAMPLE_REFS").map(PathBuf::from).unwrap_or_default()
}

#[test]
fn sample_designs() {
    let dir = sample_refs_dir();
    let list = cases(&dir);
    if list.is_empty() {
        eprintln!("skipped: no oracle output for the sample designs in {}", dir.display());
        return;
    }
    let mut failures = Vec::new();
    for path in &list {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let r = rebuild(path, false);
        check_jef(&name, &r, &mut failures);
        check_csv_numeric(&name, &r, &mut failures);
        check_roundtrip(&name, &r, &mut failures);
    }
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}
