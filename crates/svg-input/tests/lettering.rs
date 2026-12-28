//! Lettering (Ink/Stitch's `Font.render_text`, placed along an object: ours)
//! against Ink/Stitch v3.3.0's own batch lettering.
//!
//! Each `lettering_*.svg` fixture holds a line carrying lettering; the matching
//! `*.oracle.csv` keeps the stitch and thread rows Ink/Stitch wrote for the
//! same text, font and settings (`tools/oracle.sh lettering`, which always
//! sews every other line backwards). The fonts are read from the installed
//! Ink/Stitch, so a test whose font is not installed is skipped.
//!
//! The Small and Medium fonts are routed with auto-satin, which in Ink/Stitch
//! breaks ties (equally good start nodes or jumps) by the order of Python
//! sets of strings, so the binary gives a different answer from run to run
//! where there are ties. A `*.python.csv` reference comes instead from
//! Ink/Stitch's own modules run with those sets made ordered
//! (`tools/pyoracle/auto_satin_lettering.py`), which break ties the way
//! ours do.
//!
//! The cross stitch fonts (`lettering_cross_*`) need the same for the sets of
//! crosses (`tests/fixtures/lettering_cross.py`; the reason is told in
//! inkstitch-core's `tests/cross_stitch_oracle.rs`). That script also passes
//! the scale on to the font, as Ink/Stitch's lettering dialog does and its
//! batch lettering forgets, so that the crosses grow with the letters.

use emb_formats::{Format, WriteSettings};

fn fixture(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// (command, x, y) of each stitch row.
fn rows(csv: &str) -> Vec<(String, f64, f64)> {
    csv.lines()
        .filter(|l| l.starts_with("\"*\""))
        .map(|l| {
            let f: Vec<&str> = l.split("\",\"").map(|f| f.trim_matches('"')).collect();
            (f[2].trim().to_string(), f[3].parse().unwrap(), f[4].parse().unwrap())
        })
        .collect()
}

fn check(name: &str, font: &str) {
    check_against(name, font, &format!("{name}.oracle.csv"));
}

fn check_against(name: &str, font: &str, reference: &str) {
    if svg_input::lettering::find_font(font).is_none() {
        eprintln!("skipped: the font {font} is not installed");
        return;
    }
    let mut design = svg_input::load_svg(&fixture(&format!("{name}.svg")), name).unwrap();
    svg_input::lettering::attach(&mut design);
    let lettering = design.objects[0].lettering.as_ref().expect("laid out");
    assert!(lettering.warnings.is_empty(), "{:?}", lettering.warnings);
    let (plan, issues) = inkstitch_core::generate_stitch_plan(&design);
    assert!(issues.is_empty(), "{issues:?}");
    let ours = rows(&String::from_utf8(emb_formats::write_plan(&plan, &design, Format::Csv, &WriteSettings::default()).unwrap()).unwrap());
    let theirs = rows(&fixture(reference));
    assert_eq!(ours.len(), theirs.len(), "stitch rows");
    for (i, (a, b)) in ours.iter().zip(&theirs).enumerate() {
        assert_eq!(a.0, b.0, "row {i}");
        assert!((a.1 - b.1).abs() < 0.01 && (a.2 - b.2).abs() < 0.01, "row {i}: {a:?} vs {b:?}");
    }
}

#[test]
fn two_lines_right_aligned_with_word_trims_at_90_percent() {
    check("lettering_emilio", "emilio_20");
}

#[test]
fn glyphs_with_end_point_commands() {
    check("lettering_sunset", "sunset");
}

#[test]
fn a_font_drawn_in_millimetres() {
    check("lettering_bluenesia", "bluenesia_satin");
}

#[test]
fn centred_with_spacing_line_trims_at_110_percent() {
    check("lettering_chopin", "chopin");
}

#[test]
fn auto_satin_font() {
    check("lettering_small_font", "small_font");
}

#[test]
fn auto_satin_font_two_lines_centred_with_word_trims_at_120_percent() {
    check_against("lettering_medium_font", "medium_font", "lettering_medium_font.python.csv");
}

#[test]
fn cross_stitch_font_centred_with_word_trims_at_130_percent() {
    check_against("lettering_cross_egyptian", "egyptian", "lettering_cross_egyptian.python.csv");
}

#[test]
fn cross_stitch_font_at_200_percent() {
    check_against("lettering_cross_jacquard", "jacquard_12", "lettering_cross_jacquard.python.csv");
}

#[test]
fn small_cross_stitch_font_at_45_percent() {
    check_against("lettering_cross_heavenly_small", "heavenly_small", "lettering_cross_heavenly_small.python.csv");
}

#[test]
fn double_cross_font_with_start_and_end_points() {
    check_against("lettering_cross_jersey", "jersey_15", "lettering_cross_jersey.python.csv");
}

/// Ours: on a line at a slope the grid turns with the letters.
#[test]
fn cross_stitch_letters_turn_with_their_line() {
    if svg_input::lettering::find_font("egyptian").is_none() {
        eprintln!("skipped: Egyptian is not installed");
        return;
    }
    let sew = |to: &str| {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="800" height="800" viewBox="0 0 800 800">
<path d="M 400,400 L {to}" style="fill:none;stroke:#000" inkstitch:lettering="True" inkstitch:lettering_text="Ab" inkstitch:lettering_font="egyptian"/></svg>"##
        );
        let mut d = svg_input::load_svg(&svg, "t").unwrap();
        svg_input::lettering::attach(&mut d);
        let (plan, issues) = inkstitch_core::generate_stitch_plan(&d);
        assert!(issues.is_empty(), "{issues:?}");
        rows(&String::from_utf8(emb_formats::write_plan(&plan, &d, Format::Csv, &WriteSettings::default()).unwrap()).unwrap())
    };
    let (level, upright) = (sew("700,400"), sew("400,700"));
    assert_eq!(level.len(), upright.len());
    // a quarter turn clockwise on the page: (x, y) becomes (-y, x)
    for (a, b) in level.iter().zip(&upright) {
        assert!((b.1 + a.2).abs() < 0.01 && (b.2 - a.1).abs() < 0.01, "{a:?} vs {b:?}");
    }
}

#[test]
fn round_g6_matches_python() {
    use svg_input::font_svg::round_g6;
    for (x, want) in [(93.91104, 93.911), (-164.19773, -164.198), (1196.4567, 1196.46), (0.000123456789, 0.000123457), (1234567.0, 1234570.0), (245.30889, 245.309)] {
        assert_eq!(round_g6(x), want, "{x}");
    }
}

/// Ours: the text follows the object's line, from its start, and centres on its middle.
#[test]
fn text_follows_the_line() {
    if svg_input::lettering::find_font("chopin").is_none() {
        eprintln!("skipped: Chopin Script is not installed");
        return;
    }
    let svg = |align: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="800" height="800" viewBox="0 0 800 800">
<path d="M 100,700 L 100,100" style="fill:none;stroke:#7a2a48" inkstitch:lettering="True" inkstitch:lettering_text="Hi" inkstitch:lettering_font="chopin" inkstitch:lettering_align="{align}"/></svg>"##
        )
    };
    for align in ["left", "center"] {
        let mut d = svg_input::load_svg(&svg(align), "t").unwrap();
        svg_input::lettering::attach(&mut d);
        let l = d.objects[0].lettering.as_ref().unwrap();
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        // the line runs up the page, so the text reads upwards: its letters spread in y, not x
        let pts: Vec<_> = l.objects.iter().flat_map(|o| o.path.iter().flat_map(|sp| sp.nodes.iter().map(|n| n[1]))).collect();
        let (y0, y1) = pts.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.y), a.1.max(p.y)));
        let (x0, x1) = pts.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.x), a.1.max(p.x)));
        assert!(y1 - y0 > x1 - x0, "{align}: x {x0:.0}..{x1:.0} y {y0:.0}..{y1:.0}");
        // the baseline is the line: letters rise to its left (x < 100), only descenders and swashes cross it
        assert!(x0 < 100.0 && 100.0 - x0 > x1 - 100.0, "{align}: x {x0:.0}..{x1:.0}");
        match align {
            "left" => assert!((y1 - 700.0).abs() < 5.0, "starts at the line's start: {y1:.1}"),
            _ => assert!(((y0 + y1) / 2.0 - 400.0).abs() < 5.0, "centred on its middle: {y0:.1}..{y1:.1}"),
        }
        assert!(l.notes.iter().any(|n| n.contains("38.3 mm tall")), "{:?}", l.notes);
    }
}

#[test]
fn missing_font_and_letters_are_reported() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="800" height="800" viewBox="0 0 800 800">
<path d="M 100,700 L 700,700" style="fill:none;stroke:#000" inkstitch:lettering="True" inkstitch:lettering_text="Hi" inkstitch:lettering_font="no_such_font"/></svg>"##;
    let mut d = svg_input::load_svg(svg, "t").unwrap();
    svg_input::lettering::attach(&mut d);
    let l = d.objects[0].lettering.as_ref().unwrap();
    assert!(l.objects.is_empty());
    assert!(l.warnings.iter().any(|w| w.contains("not installed")), "{:?}", l.warnings);
    // the line itself is never sewn
    let (plan, _) = inkstitch_core::generate_stitch_plan(&d);
    assert_eq!(plan.num_stitches(), 0);
}

/// Ours: "underlay first" sews each word's underlay, then its satins back;
/// it adds no trims, sews every satin's top stitches once, and in each run
/// every underlay stitch comes before the top stitches.
#[test]
fn underlay_first_word_by_word() {
    use inkstitch_core::plan::Tags;
    if svg_input::lettering::find_font("magnolia_small").is_none() {
        eprintln!("skipped: Magnolia Small is not installed");
        return;
    }
    let svg = |mode: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="200mm" height="100mm" viewBox="0 0 755.9 377.95">
<metadata><inkstitch:inkstitch_svg_version>4</inkstitch:inkstitch_svg_version></metadata>
<path d="M 40,200 L 600,200" style="fill:none;stroke:#6b4a3a;stroke-width:1" inkstitch:lettering="True" inkstitch:lettering_text="Feel, Fall, Rise" inkstitch:lettering_font="magnolia_small" inkstitch:lettering_scale="50" inkstitch:lettering_underlay_first="{mode}"/>
</svg>"##
        )
    };
    let stats = |mode: &str| {
        let mut d = svg_input::load_svg(&svg(mode), "t").unwrap();
        svg_input::lettering::attach(&mut d);
        let (plan, issues, _) = inkstitch_core::prepare::generate(&d);
        assert!(issues.is_empty(), "{mode}: {issues:?}");
        let all: Vec<_> = plan.color_blocks.iter().flat_map(|b| b.stitches.iter()).collect();
        let trims = all.iter().filter(|s| s.trim).count();
        let top = all.iter().filter(|s| s.tags.has(Tags::SATIN_COLUMN) && !s.tags.has(Tags::SATIN_COLUMN_UNDERLAY)).count();
        (plan, trims, top, d)
    };
    let (_, trims_off, top_off, _) = stats("off");
    let (plan, trims, top, d) = stats("word");
    assert_eq!(trims, trims_off, "no extra trims");
    // the same top stitching (within the few stitches a satin's start or end may shift by)
    assert!((top as f64 - top_off as f64).abs() < 0.05 * top_off as f64, "top stitches {top} vs {top_off}");
    let notes = &d.objects[0].lettering.as_ref().unwrap().notes;
    assert!(notes.iter().any(|n| n.starts_with("Underlay first, word by word")), "{notes:?}");
    // in each run (runs end at a trim or a jump of 3 mm or more): no
    // underlay after the first top stitch
    let mut seen_top = false;
    let mut last = None;
    for s in plan.color_blocks.iter().flat_map(|b| b.stitches.iter()) {
        let long = last.is_some_and(|p: inkstitch_core::Point| p.distance(s.point()) >= 3.0 * inkstitch_core::PIXELS_PER_MM);
        if s.trim || (s.jump && long) {
            seen_top = false;
        }
        last = Some(s.point());
        let underlay = s.tags.has(Tags::SATIN_COLUMN_UNDERLAY);
        let top = s.tags.has(Tags::SATIN_COLUMN) && !underlay;
        assert!(!(seen_top && underlay), "underlay after top stitches in a run");
        seen_top |= top;
    }
}
