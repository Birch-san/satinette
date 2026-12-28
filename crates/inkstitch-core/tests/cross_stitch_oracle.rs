//! Cross stitch fill (`stitches::cross_stitch`) compared with Ink/Stitch
//! v3.3.0, on the synthetic shapes of `tests/fixtures/cross/cross_*.svg`
//! (written by `gen.py` there; the CSVs keep only the stitch rows).
//!
//! * Half crosses: against the real Ink/Stitch (`tools/oracle.sh`).
//! * Whole crosses: Ink/Stitch keeps the crosses in Python sets of plain
//!   objects, which iterate in memory-address order, so the installed program
//!   sews the same file in a different order from run to run. The references
//!   are therefore made by its own modules with those sets made to iterate in
//!   the order the crosses were laid out (`ordered_crosses.py`, run with
//!   `tools/pyoracle/run.sh`), which is the order ours uses.
//! * `*.binary.csv`: one run each of the real Ink/Stitch for whole crosses.
//!   Its order differs, but every stitch of the crosses is there, sewn the
//!   same number of times.

mod common;
use common::*;

use emb_formats::{Format, WriteSettings};
use std::collections::BTreeMap;

fn ours(name: &str) -> Vec<CsvRow> {
    let design = svg_input::load_svg_file(&fixture_path(&format!("cross/{name}.svg"))).unwrap_or_else(|e| panic!("{name}: {e}"));
    let (plan, issues) = inkstitch_core::generate_stitch_plan(&design);
    assert!(issues.is_empty(), "{name}: {issues:?}");
    if plan.num_stitches() == 0 {
        return Vec::new();
    }
    let format = Format::from_extension("csv").expect("csv format");
    let bytes = emb_formats::write_plan(&plan, &design, format, &WriteSettings::default()).unwrap_or_else(|e| panic!("{name}: {e}"));
    parse_oracle_csv(&String::from_utf8_lossy(&bytes))
}

/// Returns the max coordinate error (1/10 mm).
fn check(name: &str) -> f64 {
    let reference = read_oracle_csv(&fixture_path(&format!("cross/{name}.csv")));
    assert!(reference.len() > 3, "{name}: reference CSV is empty");
    assert_rows_match(&ours(name), &reference, 1e-4, name)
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
    cross_blob_dense_upright_cross,
    cross_blob_dense_upright_cross_flipped,
    cross_blob_double_cross,
    cross_blob_double_cross_flipped,
    cross_blob_half_cross,
    cross_blob_half_cross_flipped,
    cross_blob_simple_cross,
    cross_blob_simple_cross_flipped,
    cross_blob_smyrna_cross,
    cross_blob_smyrna_cross_flipped,
    cross_blob_upright_cross,
    cross_blob_upright_cross_flipped,
    cross_h_cov1,
    cross_h_cov100,
    cross_h_cov20,
    cross_h_cov80,
    cross_h_dumbbell,
    cross_h_end,
    cross_h_expand,
    cross_h_maxlen01,
    cross_h_maxlen1,
    cross_h_neck,
    cross_h_nocanvas,
    cross_h_nocanvas_star,
    cross_h_off1,
    cross_h_off13,
    cross_h_offneg,
    cross_h_prevnext,
    cross_h_ring,
    cross_h_rot30,
    cross_h_rot45_nc,
    cross_h_rot_center,
    cross_h_rot_se,
    cross_h_rotm12_off,
    cross_h_se_neck,
    cross_h_se_same,
    cross_h_se_stairs,
    cross_h_se_two,
    cross_h_shrink,
    cross_h_shrink_two,
    cross_h_size007,
    cross_h_size2,
    cross_h_size5_2,
    cross_h_small,
    cross_h_stairs,
    cross_h_star,
    cross_h_start,
    cross_h_t0,
    cross_h_t1,
    cross_h_t2,
    cross_h_t3,
    cross_h_t5,
    cross_h_t8,
    cross_h_tm4,
    cross_h_two,
    cross_hole_dense_upright_cross_flipped_s,
    cross_hole_dense_upright_cross_s,
    cross_hole_double_cross_flipped_s,
    cross_hole_double_cross_s,
    cross_hole_half_cross_flipped_s,
    cross_hole_half_cross_s,
    cross_hole_simple_cross_flipped_s,
    cross_hole_simple_cross_s,
    cross_hole_smyrna_cross_flipped_s,
    cross_hole_smyrna_cross_s,
    cross_hole_upright_cross_flipped_s,
    cross_hole_upright_cross_s,
    cross_rect_default,
    cross_rect_dense_upright_cross,
    cross_rect_dense_upright_cross_flipped,
    cross_rect_double_cross,
    cross_rect_double_cross_flipped,
    cross_rect_half_cross,
    cross_rect_half_cross_flipped,
    cross_rect_simple_cross,
    cross_rect_simple_cross_flipped,
    cross_rect_smyrna_cross,
    cross_rect_smyrna_cross_flipped,
    cross_rect_upright_cross,
    cross_rect_upright_cross_flipped,
    cross_x_cov1,
    cross_x_cov100,
    cross_x_cov20,
    cross_x_cov80,
    cross_x_dumbbell,
    cross_x_end,
    cross_x_expand,
    cross_x_maxlen01,
    cross_x_maxlen1,
    cross_x_neck,
    cross_x_nocanvas,
    cross_x_nocanvas_star,
    cross_x_off1,
    cross_x_off13,
    cross_x_offneg,
    cross_x_prevnext,
    cross_x_ring,
    cross_x_rot30,
    cross_x_rot45_nc,
    cross_x_rot_center,
    cross_x_rot_se,
    cross_x_rotm12_off,
    cross_x_se_neck,
    cross_x_se_same,
    cross_x_se_stairs,
    cross_x_se_two,
    cross_x_shrink,
    cross_x_shrink_two,
    cross_x_size007,
    cross_x_size2,
    cross_x_size5_2,
    cross_x_small,
    cross_x_stairs,
    cross_x_star,
    cross_x_start,
    cross_x_t2,
    cross_x_t3,
    cross_x_t5,
    cross_x_t8,
    cross_x_tm4,
    cross_x_two,
);

/// Too small for a cross: Ink/Stitch sews nothing, and neither do we.
#[test]
fn shapes_smaller_than_a_cross_give_no_stitches() {
    for name in ["cross_x_tiny", "cross_h_tiny"] {
        assert!(ours(name).is_empty(), "{name}");
    }
}

/// Ink/Stitch never finishes with a thread count of 0 or 1 on whole crosses
/// (its walk cannot leave the first cross). Its documentation has 1 mean 2.
#[test]
fn thread_counts_below_two_sew_as_two() {
    let two = ours("cross_x_t2");
    assert_eq!(ours("cross_x_t0"), two);
    assert_eq!(ours("cross_x_t1"), two);
}

/// How often each stitch of 1 mm or more is sewn, either way round (shorter
/// ones are lock stitches).
fn stitch_counts(rows: &[CsvRow]) -> BTreeMap<[(i64, i64); 2], usize> {
    let key = |r: &CsvRow| ((r.x * 100.0).round() as i64, (r.y * 100.0).round() as i64);
    let mut out = BTreeMap::new();
    for w in rows.windows(2) {
        if w[1].command == "STITCH" && (w[1].x - w[0].x).hypot(w[1].y - w[0].y) >= 10.0 {
            let mut ends = [key(&w[0]), key(&w[1])];
            ends.sort();
            *out.entry(ends).or_default() += 1;
        }
    }
    out
}

#[test]
fn the_real_program_sews_the_same_crosses() {
    let mut checked = 0;
    for entry in std::fs::read_dir(fixture_path("cross")).unwrap() {
        let file_name = entry.unwrap().file_name().into_string().unwrap();
        let Some(name) = file_name.strip_suffix(".binary.csv") else { continue };
        let theirs = read_oracle_csv(&fixture_path(&format!("cross/{file_name}")));
        let ours = ours(name);
        assert_eq!(ours.len(), theirs.len(), "{name}: rows");
        assert_eq!(stitch_counts(&ours), stitch_counts(&theirs), "{name}");
        checked += 1;
    }
    assert_eq!(checked, 8);
}

/// Every fixture on disk is listed in this file.
#[test]
fn all_fixtures_are_covered() {
    let source = include_str!("cross_stitch_oracle.rs");
    for entry in std::fs::read_dir(fixture_path("cross")).unwrap() {
        let file_name = entry.unwrap().file_name();
        if let Some(name) = file_name.to_str().and_then(|n| n.strip_suffix(".svg")) {
            assert!(source.contains(&format!("    {name},")) || source.contains(&format!("\"{name}\"")), "fixture {name} is not tested");
        }
    }
}
