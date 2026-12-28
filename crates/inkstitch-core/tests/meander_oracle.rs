//! Meander fill (`stitches::meander_fill`, `tiles`) compared with the
//! Ink/Stitch v3.3.0 oracle.
//!
//! * `tiles_match_inkex`: every bundled tile as our reader loads it, against
//!   `tests/fixtures/meander/tiles_ref.json`, a dump of the oracle's own
//!   `lib.tiles` (`Tile._load()`: centred segments, `shift0`, `shift1`, as
//!   Python `repr` floats) made with
//!   `../inkstitch-scratch/meander/py_tiles.py`. Bit for bit.
//! * `meander_*`: end-to-end fixtures in `tests/fixtures/meander/meander_*.svg`,
//!   each with the CSV the real Ink/Stitch produced through `tools/oracle.sh`
//!   (fresh, empty stitch cache). Regenerate / extend them with
//!   `../inkstitch-scratch/meander/gen.py`.

mod common;
use common::*;

use emb_formats::{Format, WriteSettings};

#[test]
fn tiles_match_inkex() {
    let text = std::fs::read_to_string(fixture_path("meander/tiles_ref.json")).expect("tiles_ref.json");
    let reference: serde_json::Value = serde_json::from_str(&text).expect("valid json");
    let reference = reference.as_object().expect("object");
    let tiles = inkstitch_core::tiles::all_tiles();
    assert_eq!(tiles.len(), reference.len());
    let num = |v: &serde_json::Value| -> f64 { v.as_str().expect("repr string").parse().expect("float") };
    for tile in tiles {
        let r = &reference[&tile.id];
        assert_eq!(r["name"].as_str(), Some(tile.name.as_str()), "{}", tile.id);
        let shift0 = &r["shift0"];
        let shift1 = &r["shift1"];
        assert_eq!((tile.shift0.x, tile.shift0.y), (num(&shift0[0]), num(&shift0[1])), "{} shift0", tile.id);
        assert_eq!((tile.shift1.x, tile.shift1.y), (num(&shift1[0]), num(&shift1[1])), "{} shift1", tile.id);
        let segs = r["tile"].as_array().expect("tile");
        assert_eq!(tile.tile.len(), segs.len(), "{} segment count", tile.id);
        for (k, (seg, (a, b))) in segs.iter().zip(&tile.tile).enumerate() {
            let expected = (num(&seg[0]), num(&seg[1]), num(&seg[2]), num(&seg[3]));
            assert_eq!((a.x, a.y, b.x, b.y), expected, "{} segment {k}", tile.id);
        }
    }
}

fn ours(name: &str) -> Result<Vec<CsvRow>, String> {
    let design = svg_input::load_svg_file(&fixture_path(&format!("meander/{name}.svg"))).unwrap_or_else(|e| panic!("{name}: {e}"));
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
    let reference = read_oracle_csv(&fixture_path(&format!("meander/{name}.csv")));
    assert!(reference.len() > 3, "{name}: oracle CSV is empty");
    let ours = ours(name).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_rows_match(&ours, &reference, 1e-4, name)
}

macro_rules! oracle_tests {
    ($($name:ident),* $(,)?) => {
        $(
            #[test]
            #[allow(non_snake_case)]
            fn $name() {
                let err = check(stringify!($name));
                println!("{}: max err {:e}", stringify!($name), err);
            }
        )*
    };
}

oracle_tests!(
    meander_big,
    meander_blob,
    meander_blob_a30,
    meander_blob_bean,
    meander_blob_bean02,
    meander_blob_end,
    meander_blob_expand,
    meander_blob_expand_clip,
    meander_blob_len,
    meander_blob_nul,
    meander_blob_s150,
    meander_blob_s60,
    meander_blob_s80_130,
    meander_blob_seed,
    meander_blob_seed7,
    meander_blob_smooth,
    meander_blob_smooth1,
    meander_blob_zigzag,
    meander_blob_zigzag_clip,
    meander_comb_diamond_s200,
    meander_comb_s200_smooth,
    meander_concave_clip,
    meander_concave_nul,
    meander_dumbbell_nul,
    meander_dumbbell_shrink,
    meander_hole_am45,
    meander_hole_nul,
    meander_hole_start,
    meander_hole_startend,
    meander_neck,
    meander_neck_diamond,
    meander_neck_hexagon_a10,
    meander_prevnext,
    meander_rect,
    meander_rect_nul,
    meander_rect_repeats2,
    meander_rect_repeats3,
    meander_rect_samestartend,
    meander_ring_nul,
    meander_star_nul,
    meander_star_s200_tile,
    meander_three_N4_13b,
    meander_three_P4_1,
    meander_three_diamond_s200,
    meander_tile_N3_27,
    meander_tile_N3_8a_modified,
    meander_tile_N4_5a,
    meander_tile_N5_1t,
    meander_tile_N6_1,
    meander_tile_NC5_20a,
    meander_tile_P4_15,
    meander_tile_P6_6_11,
    meander_tile_diamond_square,
    meander_tile_hexagon,
    meander_tile_unknown,
    meander_tile_weird_one,
    meander_twoshapes_nul,
    meander_uturn_nul,
    meander_uturn_s250,
);

/// A shape too small for the pattern: Ink/Stitch stops with this message (and
/// writes no stitches); so do we.
#[test]
fn meander_tiny_reports_no_graph() {
    let err = ours("meander_tiny").expect_err("meander_tiny should fail");
    assert!(err.contains("Could not build graph for meander stitching."), "{err}");
}

/// Every fixture on disk is listed in this file.
#[test]
fn all_fixtures_are_covered() {
    let source = include_str!("meander_oracle.rs");
    for entry in std::fs::read_dir(fixture_path("meander")).unwrap() {
        let file_name = entry.unwrap().file_name();
        if let Some(name) = file_name.to_str().and_then(|n| n.strip_suffix(".svg")) {
            assert!(source.contains(&format!("    {name},")) || source.contains(&format!("\"{name}\"")), "fixture {name} is not tested");
        }
    }
}
