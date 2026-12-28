//! End-to-end comparison of the Stroke element (`elements::stroke`,
//! `stitches::ripple_stitch`) with the Ink/Stitch v3.3.0 oracle.
//!
//! Each fixture in `tests/fixtures/stroke/` is a small SVG plus the CSV the
//! real Ink/Stitch produced for it (`--extension=output --format=csv`). The
//! test loads the SVG with the `svg-input` crate, generates the stitch plan,
//! writes it with the `emb-formats` CSV writer and compares every row.
//!
//! Regenerate / extend the fixtures with
//! `../inkstitch-scratch/stroke/gen.py` (the case list lives
//! there). NOTE: the oracle keeps a persistent stitch cache whose key does not
//! include the element id, so a fixture that relies on the default random
//! seed (= the id) must not share geometry and parameters with any SVG the
//! oracle has seen before under another id.

mod common;
use common::*;

use emb_formats::{Format, WriteSettings};

/// Ours for a fixture: CSV rows, or the element issues if nothing was stitched.
fn ours(name: &str) -> Result<Vec<CsvRow>, String> {
    let design = svg_input::load_svg_file(&fixture_path(&format!("stroke/{name}.svg"))).unwrap_or_else(|e| panic!("{name}: {e}"));
    let (plan, issues) = inkstitch_core::generate_stitch_plan(&design);
    if !issues.is_empty() {
        return Err(issues.iter().map(|i| format!("{}: {}", i.id, i.message)).collect::<Vec<_>>().join("; "));
    }
    let format = Format::from_extension("csv").expect("csv format");
    let bytes = emb_formats::write_plan(&plan, &design, format, &WriteSettings::default()).unwrap_or_else(|e| panic!("{name}: {e}"));
    Ok(parse_oracle_csv(&String::from_utf8_lossy(&bytes)))
}

/// Returns the max coordinate error (1/10 mm).
fn check(name: &str) -> f64 {
    let reference = read_oracle_csv(&fixture_path(&format!("stroke/{name}.csv")));
    assert!(reference.len() > 3, "{name}: oracle CSV is empty");
    let ours = ours(name).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_rows_match(&ours, &reference, 1e-4, name)
}

macro_rules! oracle_tests {
    ($($name:ident),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                let err = check(stringify!($name));
                println!("{}: max err {:e}", stringify!($name), err);
            }
        )*
    };
}

// running stitch / bean stitch, element-level settings
oracle_tests!(
    run_line,
    run_curve_bean,
    run_repeats,
    run_repeats_bad,
    run_repeats_zero,
    run_random_idseed,
    run_random_seed,
    run_two_subpaths,
    run_closed,
    run_point,
    run_point_then_line,
    run_line_then_point,
    run_len_tiny,
    run_transform,
    run_ties1,
    run_ties2,
    run_ties3,
    run_ties3_force,
    run_min_stitch,
    run_min_jump,
    run_trim_stop,
    run_cmd_trim_stop,
    run_colors,
    run_cutwork,
    run_dashed,
);

// manual stitch
oracle_tests!(
    manual_curve,
    manual_poly,
    manual_max,
    manual_max_exact,
    manual_max_neg,
    manual_bean,
    manual_force_lock,
    manual_force_lock_ties3,
    manual_closed,
    manual_closed_curve,
    manual_two,
    manual_repeats,
    manual_then_run,
    manual_point,
    manual_arc,
    manual_rect,
);

// zigzag (simple satin)
oracle_tests!(
    zz_default,
    zz_pull_angle,
    zz_pull_single,
    zz_closed,
    zz_closed_repeats,
    zz_repeats_bean,
    zz_two,
    zz_two_closed,
    zz_multi_spacing,
    zz_transform,
    zz_width_mm,
);

// clipped strokes
oracle_tests!(
    clip_run,
    clip_run_multi,
    clip_manual,
    clip_manual_curve,
    clip_zigzag,
    clip_zigzag_closed,
    clip_all,
    clip_group,
    clip_two_sub,
    clip_touch,
);

// ripple stitch: closed (spiral), open (back and forth), guided
oracle_tests!(
    rip_circle,
    rip_circle_lc5,
    rip_closed_exp,
    rip_closed_exp_flip,
    rip_closed_skip,
    rip_closed_skip_big,
    rip_closed_reverse,
    rip_closed_repeats_bean,
    rip_closed_random,
    rip_closed_mindist,
    rip_closed_mindist_odd,
    rip_closed_target,
    rip_closed_grid,
    rip_closed_grid_first,
    rip_closed_manual,
    rip_closed_noflip,
    rip_closed_join1,
    rip_open,
    rip_open_lc4,
    rip_open_target,
    rip_open_join1,
    rip_open_join1_skip,
    rip_open_noflip,
    rip_open_noflip_join1,
    rip_open_staggers0,
    rip_open_staggers3,
    rip_open_staggers_frac,
    rip_open_random,
    rip_open_random_stag,
    rip_open_skip_exp,
    rip_open_reverse_repeats,
    rip_open_mindist,
    rip_open_grid,
    rip_open_grid_first,
    rip_open_grid_noflip,
    rip_open_grid_join1,
    rip_open_manual,
    rip_open_manual_noflip,
    rip_guide,
    rip_guide_scale,
    rip_guide_scale_x,
    rip_guide_scale_y,
    rip_guide_scale_none,
    rip_guide_norotate,
    rip_guide_mindist,
    rip_guide_exp,
    rip_guide_closed,
    rip_guide_rungs,
    rip_guide_manual,
    rip_guide_join1,
    rip_guide_grid,
    rip_guide_two,
    rip_tiny,
);

/// Ripple variants that need the satin column geometry or the fill stitch
/// router. Until those are wired in, the element must report an error rather
/// than produce wrong stitches; once they are, move the names into
/// `oracle_tests!` above (the oracle CSVs are already checked in).
const PENDING: &[&str] = &[
    "rip_satin",
    "rip_satin_rungs",
    "rip_satin_join1",
    "rip_satin_noflip_grid",
    "rip_satin_mindist",
    "rip_satinguide",
    "rip_satinguide_stroke2",
    "rip_satinguide_closed",
    "rip_satinguide_adaptive",
    "rip_satinguide_rungs",
    "rip_satinguide_anchor",
    "rip_clip_closed",
    "rip_clip_open",
    "rip_clip_grid",
];

#[test]
fn pending_cases_fail_loudly() {
    for name in PENDING {
        let reference = read_oracle_csv(&fixture_path(&format!("stroke/{name}.csv")));
        assert!(reference.len() > 3, "{name}: oracle CSV is empty");
        match ours(name) {
            Err(message) => assert!(message.contains("not supported yet"), "{name}: unexpected error: {message}"),
            Ok(rows) => {
                let (_, problems) = compare_rows(&rows, &reference, 1e-4);
                assert!(problems.is_empty(), "{name}: produces stitches that differ from the oracle: {:?}", &problems[..problems.len().min(3)]);
                panic!("{name} now matches the oracle: move it from PENDING to oracle_tests!");
            }
        }
    }
}

/// Every fixture on disk is listed in this file.
#[test]
fn all_fixtures_are_covered() {
    let source = include_str!("stroke_oracle.rs");
    for entry in std::fs::read_dir(fixture_path("stroke")).unwrap() {
        let file_name = entry.unwrap().file_name();
        if let Some(name) = file_name.to_str().and_then(|n| n.strip_suffix(".svg")) {
            assert!(source.contains(&format!("    {name},")) || source.contains(&format!("\"{name}\"")), "fixture {name} is not tested");
        }
    }
}
