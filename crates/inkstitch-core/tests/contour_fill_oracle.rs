//! Comparison of `stitches::contour_fill` with the Ink/Stitch v3.3.0 oracle.
//!
//! Each `tests/fixtures/fill/contour_*.svg` holds one filled path set to
//! contour fill; the `.csv` next to it is what the real Ink/Stitch produced.
//! The test redoes what `FillStitch.shape` / `do_contour_fill` do for the
//! path by calling the ported functions directly (so it does not depend on
//! the fill element), runs the result through the stitch-plan builder and
//! compares every stitch with the oracle.
//!
//! Regenerate fixtures with `../inkstitch-scratch/fill/contour/gen.py`.

mod common;
use common::*;

use geos::{Geom, Precision};
use inkstitch_core::geom::{self, Point, PIXELS_PER_MM};
use inkstitch_core::kernel;
use inkstitch_core::params::ParamAccess;
use inkstitch_core::plan::StitchGroup;
use inkstitch_core::stitches::contour_fill::{double_spiral, inner_to_outer, offset_polygon, single_spiral};
use inkstitch_core::stitches::running_stitch::{bean_stitch, running_stitch};
use inkstitch_core::svgpath;
use inkstitch_core::utils::geometry::multi_polygon_members;

fn contour_stitch_groups(fx: &SvgFixture, previous: Vec<StitchGroup>) -> Vec<StitchGroup> {
    // FillStitch.original_shape / shape
    let mut paths = geom::flatten(&svgpath::parse_to_superpath(&fx.d));
    let area = |p: &Vec<Point>| kernel::polygon(p, &[]).unwrap().area().unwrap();
    paths.sort_by(|a, b| area(b).total_cmp(&area(a)));
    let shape = kernel::polygon(&paths[0], &paths[1..]).unwrap();
    assert!(shape.is_valid().unwrap());
    let shape = shape.set_precision(0.0000000001, Precision::ValidOutput).unwrap();

    let row_spacing = fx.float_param("row_spacing_mm", 0.25).max(0.1 * PIXELS_PER_MM);
    let max_stitch_length = fx.float_param("max_stitch_length_mm", 4.0).max(0.1 * PIXELS_PER_MM);
    let tolerance = fx.float_param("running_stitch_tolerance_mm", 0.2).max(0.01);
    let smoothness = fx.float_param("smoothness_mm", 0.0);
    let join_style = fx.int_param("join_style", 0);
    let clockwise = fx.get_boolean_param("clockwise", true);
    let strategy = fx.int_param("contour_strategy", 0);
    let avoid_self_crossing = fx.get_boolean_param("avoid_self_crossing", false);
    let random = fx.get_boolean_param("enable_random_stitch_length", false);
    let jitter = fx.float_param("random_stitch_length_jitter_percent", 10.0).max(0.0) / 100.0;
    let seed = fx.get_param("random_seed").unwrap_or(&fx.id).to_string();
    let bean: Vec<i64> = fx.get_multiple_int_param("bean_stitch_repeats", "0").into_iter().map(|v| v as i64).collect();
    let repeats = fx.int_param("repeats", 1).max(1);
    // Without a previous element `do_contour_fill` starts from (0, 0);
    // otherwise from the previous stitch group's last stitch.
    let start = previous.last().and_then(|g| g.last_point()).unwrap_or(Point::new(0.0, 0.0));

    let mut groups = previous;
    for polygon in multi_polygon_members(&shape, 3.0).unwrap() {
        let mut tree = offset_polygon(&polygon, row_spacing, join_style + 1, clockwise).unwrap();
        let mut stitches = match strategy {
            0 => inner_to_outer(&mut tree, &polygon, row_spacing, max_stitch_length, tolerance, smoothness, start, avoid_self_crossing, random, jitter, &seed),
            1 => single_spiral(&mut tree, max_stitch_length, tolerance, start, random, jitter, &seed),
            _ => double_spiral(&mut tree, max_stitch_length, tolerance, start, random, jitter, &seed),
        }
        .unwrap();
        // `if self.bean_stitch_repeats:` — a non-empty list, so always applied
        stitches = bean_stitch(&stitches, &bean);
        for i in 1..repeats {
            let copy = stitches.clone();
            if i % 2 == 1 {
                stitches.extend(copy.into_iter().rev());
            } else {
                stitches.extend(copy);
            }
        }
        groups.push(default_group(stitches));
    }
    groups
}

fn check(name: &str) -> f64 {
    let text = std::fs::read_to_string(fixture_path(&format!("fill/{name}.svg"))).unwrap();
    // `*_prev` fixtures have a two-point running stitch line before the fill,
    // so that the fill's starting point is the end of that line.
    let (fx, previous) = match text.rfind("<path") {
        Some(at) if name.ends_with("_prev") => {
            let line = vec![Point::new(300.0, 200.0), Point::new(300.0, 210.0)];
            let stitches = running_stitch(&line, &[2.5 * PIXELS_PER_MM], 0.2 * PIXELS_PER_MM, false, 0.0, "").unwrap();
            (SvgFixture::parse(&text[at..]), vec![default_group(stitches)])
        }
        _ => (SvgFixture::parse(&text), Vec::new()),
    };
    let reference = read_oracle_csv(&fixture_path(&format!("fill/{name}.csv")));
    let plan = plan_for_groups(&contour_stitch_groups(&fx, previous));
    let ours = stitch_plan_to_csv_rows(&plan);
    let deviation = assert_rows_match(&ours, &reference, 1e-6, name);
    println!("{name}: {} rows, max deviation {deviation:e} (1/10 mm)", ours.len());
    deviation
}

/// The oracle itself fails on this one (the double spiral is empty and
/// Ink/Stitch then crashes in `bean_stitch`); we must not panic.
#[test]
fn contour_sliver_s2_does_not_panic() {
    let fx = SvgFixture::load(&fixture_path("fill/contour_sliver_s2.svg"));
    let groups = contour_stitch_groups(&fx, Vec::new());
    assert!(groups.iter().all(|g| g.stitches.len() < 3));
}

macro_rules! cases {
    ($($name:ident),* $(,)?) => { $( #[test] fn $name() { check(stringify!($name)); } )* };
}

cases!(
    contour_rect_s0, contour_rect_s1, contour_rect_s2,
    contour_ell_s0, contour_ell_s1, contour_ell_s2,
    contour_hole_s0, contour_hole_s1, contour_hole_s2,
    contour_concave_s0, contour_concave_s1, contour_concave_s2,
    contour_blob_s0, contour_blob_s1, contour_blob_s2,
    contour_twoholes_s0, contour_twoholes_s1, contour_twoholes_s2,
    contour_ell_s0_mitre, contour_ell_s0_bevel, contour_hole_s0_mitre,
    contour_concave_s1_mitre, contour_concave_s2_bevel,
    contour_hole_s0_avoid, contour_concave_s0_avoid,
    contour_ell_s0_ccw, contour_blob_s2_ccw,
    contour_blob_s0_smooth, contour_concave_s0_smooth,
    contour_rect_s0_wide, contour_blob_s1_wide, contour_hole_s2_wide,
    contour_blob_s0_random, contour_twoholes_s0_bean, contour_rect_s1_repeats,
    contour_dumbbell_s0, contour_dumbbell_s1, contour_dumbbell_s2,
    contour_edgehole_s0, contour_edgehole_s1, contour_edgehole_s2,
    contour_ring_s0, contour_ring_s1, contour_ring_s2,
    contour_tiny_s0, contour_tiny_s1, contour_tiny_s2,
    contour_sliver_s0, contour_sliver_s1,
    contour_star_s0, contour_star_s1, contour_star_s2,
    contour_star_s0_mitre_avoid, contour_dumbbell_s0_avoid_ccw, contour_ring_s0_smooth, contour_edgehole_s0_bevel,
    contour_blob_s0_prev, contour_hole_s1_prev, contour_star_s2_prev,
);
