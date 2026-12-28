//! End-to-end comparison of `stitches::running_stitch` with the Ink/Stitch
//! v3.3.0 oracle.
//!
//! Each fixture in `tests/fixtures/running_stitch/` is a tiny SVG with one
//! stroked path plus the CSV the real Ink/Stitch produced for it. The test
//! re-does what `lib/elements/stroke.py` (`Stroke.to_stitch_groups`) does for
//! the path by calling the ported functions directly, runs the result through
//! the stitch-plan builder (tie-in/tie-off, duplicate filtering) and compares
//! every stitch with the oracle.
//!
//! Regenerate fixtures with `../inkstitch-scratch/foundations/gen.py`.

mod common;
use common::*;

use inkstitch_core::geom::{self, Point};
use inkstitch_core::params::ParamAccess;
use inkstitch_core::plan::StitchGroup;
use inkstitch_core::stitches::running_stitch::{bean_stitch, running_stitch, zigzag_stitch};
use inkstitch_core::svgpath;

/// What `Stroke.to_stitch_groups` does for the running-stitch and
/// zigzag-stitch methods (no clipping, no transforms, no commands).
fn stroke_stitch_groups(fx: &SvgFixture) -> Vec<StitchGroup> {
    let stroke_method = fx.get_str_param("stroke_method", "running_stitch").to_string();
    let repeats = fx.int_param("repeats", 1).max(1) as usize;
    let bean_stitch_repeats: Vec<i64> = fx.get_multiple_int_param("bean_stitch_repeats", "0").into_iter().map(|v| v as i64).collect();
    let running_stitch_length: Vec<f64> = fx.get_multiple_float_param("running_stitch_length_mm", "2.5").into_iter().map(|v| v.max(0.01)).collect();
    let running_stitch_tolerance = fx.float_param("running_stitch_tolerance_mm", 0.2).max(0.01);
    let enable_random_stitch_length = fx.get_boolean_param("enable_random_stitch_length", false);
    let random_stitch_length_jitter = fx.float_param("random_stitch_length_jitter_percent", 10.0).max(0.0) / 100.0;
    let random_seed = fx.get_param("random_seed").unwrap_or(&fx.id).to_string();
    let zigzag_spacing: Vec<f64> = fx.get_multiple_float_param("zigzag_spacing_mm", "0.4").into_iter().map(|v| v.max(0.01)).collect();
    let pull_compensation = fx.get_split_mm_param_as_px("stroke_pull_compensation_mm", (0.0, 0.0));
    let zigzag_angle = fx.float_param("zigzag_angle", 0.0).clamp(-89.0, 89.0);

    let mut paths = geom::flatten(&svgpath::parse_to_superpath(&fx.d));
    // "manipulate invalid path"
    if paths.first().map(Vec::len) == Some(1) {
        let p = paths[0][0];
        paths = vec![vec![p, Point::new(p.x + 1.0, p.y)]];
    }
    // Stroke._is_closed
    let is_closed = paths.len() == 1 && paths[0].first().zip(paths[0].last()).is_some_and(|(a, b)| a.distance(*b) < 0.05);

    let mut groups = Vec::new();
    for path in &paths {
        let mut stitches: Vec<Point>;
        if stroke_method == "zigzag_stitch" {
            // Stroke.simple_satin
            let spacing: Vec<f64> = zigzag_spacing.iter().map(|v| v / 2.0).collect();
            let single_pass = running_stitch(path, &spacing, running_stitch_tolerance, false, 0.0, "").unwrap();
            let mut zigzag = zigzag_stitch(&single_pass, zigzag_spacing[0], fx.stroke_width, pull_compensation, zigzag_angle);
            if is_closed && zigzag.len() >= 2 {
                let n = zigzag.len();
                zigzag[n - 1] = zigzag[0];
            }
            stitches = Vec::new();
            for i in 0..repeats {
                let this_pass: Vec<Point> = if i % 2 == 1 { zigzag.iter().rev().copied().collect() } else { zigzag.clone() };
                if i > 0 && !this_pass.is_empty() {
                    stitches.extend_from_slice(&this_pass[1..]);
                } else {
                    stitches.extend(this_pass);
                }
            }
        } else {
            // Stroke.running_stitch
            let single = running_stitch(
                path,
                &running_stitch_length,
                running_stitch_tolerance,
                enable_random_stitch_length,
                random_stitch_length_jitter,
                &random_seed,
            )
            .unwrap();
            stitches = Vec::new();
            for i in 0..repeats {
                if i % 2 == 1 {
                    stitches.extend(single.iter().rev());
                } else {
                    stitches.extend(single.iter());
                }
            }
        }
        // Stroke.do_bean_repeats
        if bean_stitch_repeats.iter().any(|&r| r != 0) {
            stitches = bean_stitch(&stitches, &bean_stitch_repeats);
        }
        groups.push(default_group(stitches));
    }
    groups
}

/// Returns the max coordinate error (1/10 mm).
fn check(name: &str) -> f64 {
    let fx = SvgFixture::load(&fixture_path(&format!("running_stitch/{name}.svg")));
    let reference = read_oracle_csv(&fixture_path(&format!("running_stitch/{name}.csv")));
    assert!(reference.len() > 3, "{name}: oracle CSV is empty");
    let plan = plan_for_groups(&stroke_stitch_groups(&fx));
    let ours = stitch_plan_to_csv_rows(&plan);
    assert_rows_match(&ours, &reference, 1e-6, name)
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

oracle_tests!(
    line_default,
    line_len_1_5,
    poly_corners,
    poly_tol_big,
    curve_gentle,
    curve_gentle_tol_small,
    curve_tight,
    curve_tight_tol_big,
    closed,
    short,
    short_curve,
    multi_length,
    multi_length_poly,
    bean_1,
    bean_pattern,
    repeats_3,
    repeats_2_bean,
    random_seeded,
    random_default_seed,
    random_multi,
    random_closed_tol,
    zigzag_default,
    zigzag_curve_pull,
    zigzag_circle_angle,
    zigzag_poly_bean,
    zigzag_tight_repeats3,
    two_subpaths,
);

/// Summary over all fixtures (run with `--nocapture` to see the table).
#[test]
fn summary() {
    let dir = fixture_path("running_stitch");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".svg")).map(str::to_string))
        .collect();
    names.sort();
    for name in names {
        let fx = SvgFixture::load(&dir.join(format!("{name}.svg")));
        let reference = read_oracle_csv(&dir.join(format!("{name}.csv")));
        let ours = stitch_plan_to_csv_rows(&plan_for_groups(&stroke_stitch_groups(&fx)));
        let (max_err, problems) = compare_rows(&ours, &reference, 1e-6);
        println!("{name:28} rows ours {:4} ref {:4} max err {max_err:9.3e} problems {}", ours.len(), reference.len(), problems.len());
    }
}
