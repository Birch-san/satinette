//! End-to-end comparison of the fill element (`elements::fill`,
//! `stitches::{fill, tatami_fill, circular_fill, contour_fill}`) with the
//! Ink/Stitch v3.3.0 oracle.
//!
//! Each `tests/fixtures/fill/{tatami,legacy,circ,contour}_*.svg` is a small
//! SVG; the `.csv` next to it is what the real Ink/Stitch produced for it,
//! run through `tools/oracle.sh` (fresh, empty stitch cache). The test loads
//! the SVG with `svg-input`, generates the stitch plan, writes it with the
//! `emb-formats` CSV writer and compares every row.
//!
//! Regenerate / extend the fixtures with
//! `../inkstitch-scratch/fill/gen.py` (tatami, legacy, circular)
//! and `../inkstitch-scratch/fill/contour/gen.py` (contour).

mod common;
use common::*;

use emb_formats::{Format, WriteSettings};

fn ours(name: &str) -> Result<Vec<CsvRow>, String> {
    let design = svg_input::load_svg_file(&fixture_path(&format!("fill/{name}.svg"))).unwrap_or_else(|e| panic!("{name}: {e}"));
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
    let reference = read_oracle_csv(&fixture_path(&format!("fill/{name}.csv")));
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

// tatami fill (default method), underlay, travel, commands, clips
oracle_tests!(
    tatami_big,
    tatami_blob,
    tatami_blob_a30,
    tatami_blob_endrow,
    tatami_blob_expand,
    tatami_blob_nul,
    tatami_blob_params,
    tatami_blob_pull,
    tatami_blob_random,
    tatami_blob_random_seed,
    tatami_blob_ul_angles,
    tatami_blob_ul_params,
    tatami_bowtie,
    tatami_bowtie_nul,
    tatami_clip,
    tatami_concave,
    tatami_concave_am20,
    tatami_concave_nul,
    tatami_dumbbell,
    tatami_dumbbell_gap3,
    tatami_dumbbell_nul,
    tatami_edgehole,
    tatami_edgehole_nul,
    tatami_ell,
    tatami_ell_nul,
    tatami_hole,
    tatami_hole_a45,
    tatami_hole_endinner,
    tatami_hole_inset,
    tatami_hole_next,
    tatami_hole_nounderpath,
    tatami_hole_nul,
    tatami_hole_pull2,
    tatami_hole_shrink,
    tatami_hole_start,
    tatami_hole_startend,
    tatami_nested,
    tatami_overlap,
    tatami_rect,
    tatami_rect_nul,
    tatami_rect_prev,
    tatami_ring,
    tatami_ring_nul,
    tatami_ring_start_nul,
    tatami_sliver,
    tatami_sliver_nul,
    tatami_small,
    tatami_small_nul,
    tatami_spiral,
    tatami_spiral_a10,
    tatami_spiral_nounderpath,
    tatami_spiral_nul,
    tatami_star,
    tatami_star_a77,
    tatami_star_nul,
    tatami_ties,
    tatami_tiny,
    tatami_tiny_nul,
    tatami_tinyparts,
    tatami_transform,
    tatami_two_fills,
    tatami_twoholes,
    tatami_twoholes_nul,
    tatami_twoholes_skiplast,
    tatami_twoshapes,
    tatami_twoshapes_nul,
    tatami_twoshapes_prevnext,
    tatami_uturn,
    tatami_uturn_gap,
    tatami_uturn_nul,
);

// guided fill without a guide line falls back to tatami
oracle_tests!(
    guided_noguide,
);

// legacy fill
oracle_tests!(
    legacy_blob_endrow,
    legacy_concave,
    legacy_concave_a30_flip,
    legacy_dumbbell,
    legacy_hole,
    legacy_hole_reverse,
    legacy_rect,
    legacy_star,
);

// circular fill
oracle_tests!(
    circ_blob,
    circ_blob_bean,
    circ_blob_endrow,
    circ_blob_nul,
    circ_blob_params,
    circ_blob_random,
    circ_blob_startend,
    circ_circle,
    circ_circle_startend,
    circ_concave,
    circ_concave_nul,
    circ_concave_skiplast,
    circ_dumbbell,
    circ_dumbbell_nul,
    circ_hole,
    circ_hole_nounderpath,
    circ_hole_nul,
    circ_hole_target,
    circ_prev,
    circ_rect,
    circ_rect_nul,
    circ_rect_repeats,
    circ_ring,
    circ_ring_nul,
    circ_star,
    circ_star_nul,
    circ_tiny,
    circ_tiny_nul,
    circ_twoshapes,
    circ_twoshapes_nul,
);

// linear gradient fill
oracle_tests!(
    grad_blob3,
    grad_blob3_nul,
    grad_blob_random,
    grad_blob_transform,
    grad_concave_aba,
    grad_hole_stopend,
    grad_hole_transparent,
    grad_prev,
    grad_rect,
    grad_rect_nul,
    grad_rect_params,
    grad_solid,
    grad_star_inside,
    grad_twoshapes,
);

// contour fill through the element
oracle_tests!(
    contour_blob_s0,
    contour_blob_s0_prev,
    contour_blob_s0_random,
    contour_blob_s0_smooth,
    contour_blob_s1,
    contour_blob_s1_wide,
    contour_blob_s2,
    contour_blob_s2_ccw,
    contour_concave_s0,
    contour_concave_s0_avoid,
    contour_concave_s0_smooth,
    contour_concave_s1,
    contour_concave_s1_mitre,
    contour_concave_s2,
    contour_concave_s2_bevel,
    contour_dumbbell_s0,
    contour_dumbbell_s0_avoid_ccw,
    contour_dumbbell_s1,
    contour_dumbbell_s2,
    contour_edgehole_s0,
    contour_edgehole_s0_bevel,
    contour_edgehole_s1,
    contour_edgehole_s2,
    contour_ell_s0,
    contour_ell_s0_bevel,
    contour_ell_s0_ccw,
    contour_ell_s0_mitre,
    contour_ell_s1,
    contour_ell_s2,
    contour_hole_s0,
    contour_hole_s0_avoid,
    contour_hole_s0_mitre,
    contour_hole_s1,
    contour_hole_s1_prev,
    contour_hole_s2,
    contour_hole_s2_wide,
    contour_rect_s0,
    contour_rect_s0_wide,
    contour_rect_s1,
    contour_rect_s1_repeats,
    contour_rect_s2,
    contour_ring_s0,
    contour_ring_s0_smooth,
    contour_ring_s1,
    contour_ring_s2,
    contour_sliver_s0,
    contour_sliver_s1,
    contour_star_s0,
    contour_star_s0_mitre_avoid,
    contour_star_s1,
    contour_star_s2,
    contour_star_s2_prev,
    contour_tiny_s0,
    contour_tiny_s1,
    contour_tiny_s2,
    contour_twoholes_s0,
    contour_twoholes_s0_bean,
    contour_twoholes_s1,
    contour_twoholes_s2,
);

/// Fixtures where we knowingly differ from the oracle (each must still
/// generate without error). (`grad_blob_transform` used to be here: the
/// default underlay angle of a gradient fill comes from the gradient vector
/// before `gradientTransform`, now carried as `Paint::LinearGradient::angle_line`.)
const KNOWN_DIFFERENT: &[&str] = &[];

#[test]
fn known_different_cases_still_generate() {
    for name in KNOWN_DIFFERENT {
        let reference = read_oracle_csv(&fixture_path(&format!("fill/{name}.csv")));
        let rows = ours(name).unwrap_or_else(|e| panic!("{name}: {e}"));
        let (_, problems) = compare_rows(&rows, &reference, 1e-4);
        assert!(!problems.is_empty(), "{name} now matches the oracle: move it to oracle_tests!");
    }
}

/// `contour_sliver_s2`: the oracle itself crashes (empty double spiral, then
/// `bean_stitch` fails) and writes no stitches; we must not panic.
#[test]
fn contour_sliver_s2_does_not_panic() {
    let name = "contour_sliver_s2";
    let design = svg_input::load_svg_file(&fixture_path(&format!("fill/{name}.svg"))).unwrap();
    let _ = inkstitch_core::generate_stitch_plan(&design);
}

/// Every fixture on disk is listed in this file.
#[test]
fn all_fixtures_are_covered() {
    let source = include_str!("fill_oracle.rs");
    for entry in std::fs::read_dir(fixture_path("fill")).unwrap() {
        let file_name = entry.unwrap().file_name();
        if let Some(name) = file_name.to_str().and_then(|n| n.strip_suffix(".svg")) {
            assert!(source.contains(&format!("    {name},")) || source.contains(&format!("\"{name}\"")), "fixture {name} is not tested");
        }
    }
}
