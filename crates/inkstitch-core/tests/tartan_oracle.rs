//! Tartan fill (`stitches::tartan_fill`) compared stitch for stitch with the
//! real Ink/Stitch v3.3.0 (`tools/oracle.sh`), on the synthetic shapes and
//! made-up tartans of `tests/fixtures/tartan/tartan_*.svg` (written by
//! `gen.py` there; the CSVs keep only the stitch rows, to six decimals).

mod common;
use common::*;

use emb_formats::{Format, WriteSettings};

/// Returns the max coordinate error (1/10 mm).
fn check(name: &str) -> f64 {
    let design = svg_input::load_svg_file(&fixture_path(&format!("tartan/{name}.svg"))).unwrap_or_else(|e| panic!("{name}: {e}"));
    let (plan, issues) = inkstitch_core::generate_stitch_plan(&design);
    assert!(issues.is_empty(), "{name}: {issues:?}");
    let format = Format::from_extension("csv").expect("csv format");
    let bytes = emb_formats::write_plan(&plan, &design, format, &WriteSettings::default()).unwrap_or_else(|e| panic!("{name}: {e}"));
    let ours = parse_oracle_csv(&String::from_utf8_lossy(&bytes));
    let reference = read_oracle_csv(&fixture_path(&format!("tartan/{name}.csv")));
    assert!(reference.len() > 3, "{name}: reference CSV is empty");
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

oracle_tests!(
    tartan_angle_0,
    tartan_angle_0_hole,
    tartan_angle_20_5,
    tartan_angle_30,
    tartan_angle_45,
    tartan_angle_90,
    tartan_asymmetric,
    tartan_asymmetric_lines,
    tartan_bean,
    tartan_bean_two,
    tartan_cmd_e,
    tartan_cmd_e_stop_lines,
    tartan_cmd_s,
    tartan_cmd_se,
    tartan_cmd_se_stop,
    tartan_cmd_se_two,
    tartan_cmd_se_two_stop,
    tartan_cmd_stop,
    tartan_cmd_trim,
    tartan_default,
    tartan_defaults,
    tartan_expand,
    tartan_fillangle,
    tartan_group,
    tartan_herring_3,
    tartan_herring_5,
    tartan_herring_8_5,
    tartan_herring_hole,
    tartan_herring_lines,
    tartan_herring_rotate,
    tartan_herring_rows1,
    tartan_herring_rows3,
    tartan_herring_star,
    tartan_herring_two,
    tartan_linefirst_asymmetric,
    tartan_minwidth_0,
    tartan_minwidth_4,
    tartan_offset,
    tartan_palette_count,
    tartan_palette_gap,
    tartan_palette_linefirst,
    tartan_palette_lines,
    tartan_palette_onlylines,
    tartan_palette_register,
    tartan_palette_repeat,
    tartan_palette_same,
    tartan_palette_three,
    tartan_palette_weft,
    tartan_rotate_15,
    tartan_rotate_45,
    tartan_rotate_90,
    tartan_rotate_m30,
    tartan_rows_1,
    tartan_rows_3,
    tartan_rows_5,
    tartan_running,
    tartan_scale_250,
    tartan_scale_60,
    tartan_shape_blob,
    tartan_shape_hole,
    tartan_shape_rect,
    tartan_shape_ring,
    tartan_shape_star,
    tartan_shape_two,
    tartan_skip_last,
    tartan_spacing,
    tartan_spacing_wide,
    tartan_stagger_0,
    tartan_tiny,
    tartan_trim_after,
    tartan_underlay,
    tartan_underlay_two,
);

/// Every fixture on disk is listed in this file.
#[test]
fn all_fixtures_are_covered() {
    let source = include_str!("tartan_oracle.rs");
    for entry in std::fs::read_dir(fixture_path("tartan")).unwrap() {
        let file_name = entry.unwrap().file_name();
        if let Some(name) = file_name.to_str().and_then(|n| n.strip_suffix(".svg")) {
            assert!(source.contains(&format!("    {name},")), "fixture {name} is not tested");
        }
    }
}

/// Settings that cannot be read, or that nothing can be sewn with, are told
/// to the user or give no stitches; they never bring the program down.
#[test]
fn odd_settings_are_survived() {
    let plan = |tartan: &str, attrs: &str| {
        let tartan = tartan.replace('"', "&quot;");
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="200" height="200">
<path id="p" d="M 20,20 H 100 V 90 H 20 Z" style="fill:#00aa00" inkstitch:fill_method="tartan_fill" inkstitch:fill_underlay="False" inkstitch:tartan="{tartan}" {attrs}/></svg>"##
        );
        let (plan, issues) = inkstitch_core::generate_stitch_plan(&svg_input::load_svg(&svg, "t").unwrap());
        (plan.num_stitches(), issues.len())
    };
    let palette = |code: &str| format!(r#"{{"palette": "{code}"}}"#);
    assert_eq!(plan("{oops", ""), (0, 1));
    assert_eq!(plan(&palette(""), ""), (0, 0));
    assert_eq!(plan(&palette("(#ff0000)?5"), ""), (0, 0));
    assert_eq!(plan(r#"{"palette": "R8", "scale": 0.0001}"#, "").1, 1);
    assert_eq!(plan(r#"{"palette": "R8", "scale": -50}"#, "").0, 0);
    assert!(plan(&palette("R8 B"), "").0 > 0);
    assert!(plan(&palette("(#ff0000)/5.0 (#0000ff)/3.0"), r#"inkstitch:rows_per_thread="100000" inkstitch:herringbone_width_mm="0.2""#).1 <= 1);
}
