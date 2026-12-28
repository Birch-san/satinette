//! Satins from a line carried round its ends as the stroke's caps draw them
//! (`stroke-linecap`, which the Affinity bridge supplies; ours, not
//! Ink/Stitch's, which sews every line satin with flat ends).

use inkstitch_core::design::PressureProfile;
use inkstitch_core::PIXELS_PER_MM;

/// A 50 mm line from x = 40 px, 3 mm wide, sewn as a satin.
const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<path id="line" d="M 40,100 L 228.98,100" style="fill:none;stroke:#000;stroke-width:11.339" inkstitch:satin_column="True"/>
</svg>"##;

/// Stitch points in mm, x measured from the line's start and y from the line.
fn stitches(cap: Option<&str>, pressure: Option<Vec<[f64; 2]>>) -> Vec<(f64, f64)> {
    let mut d = svg_input::load_svg(SVG, "t").unwrap();
    if let Some(cap) = cap {
        d.objects[0].params.insert("svg:stroke-linecap".into(), cap.into());
    }
    if let Some(p) = pressure {
        d.objects[0].stroke_pressure = Some(PressureProfile::from_bezier(&p).unwrap().0);
    }
    let (plan, issues, _) = inkstitch_core::prepare::generate(&d);
    assert!(issues.is_empty(), "{issues:?}");
    plan.color_blocks
        .iter()
        .flat_map(|b| b.stitches.iter().map(|s| s.point()))
        .map(|p| ((p.x - 40.0) / PIXELS_PER_MM, (p.y - 100.0) / PIXELS_PER_MM))
        .collect()
}

fn reach(points: &[(f64, f64)]) -> (f64, f64) {
    let xs = points.iter().map(|p| p.0);
    (xs.clone().fold(f64::MAX, f64::min), xs.fold(f64::MIN, f64::max))
}

/// The widest spread across the line among stitches with x in `x0..x1`.
fn width_between(points: &[(f64, f64)], x0: f64, x1: f64) -> f64 {
    let ys: Vec<f64> = points.iter().filter(|p| (x0..x1).contains(&p.0)).map(|p| p.1).collect();
    if ys.is_empty() {
        return 0.0;
    }
    ys.iter().cloned().fold(f64::MIN, f64::max) - ys.iter().cloned().fold(f64::MAX, f64::min)
}

#[test]
fn butt_caps_stop_at_the_line_ends() {
    for cap in [None, Some("butt")] {
        let (lo, hi) = reach(&stitches(cap, None));
        assert!(lo > -0.3 && hi < 50.3, "{cap:?}: {lo:.2}..{hi:.2}");
    }
}

#[test]
fn round_caps_sew_a_half_disc_at_each_end() {
    let points = stitches(Some("round"), None);
    let (lo, hi) = reach(&points);
    // the caps reach half the width (1.5 mm) past each end
    assert!((lo + 1.5).abs() < 0.3, "start reaches {lo:.2}");
    assert!((hi - 51.5).abs() < 0.3, "end reaches {hi:.2}");
    // rounded: the satin's edge stitches in the start cap lie on its circle
    let edge: Vec<_> = points.iter().filter(|p| (-1.2..-0.3).contains(&p.0) && p.1.abs() > 0.5).collect();
    assert!(edge.len() >= 4, "{edge:?}");
    for &&(x, y) in &edge {
        assert!(((x * x + y * y).sqrt() - 1.5).abs() < 0.15, "({x:.2}, {y:.2})");
    }
    // nothing strays off the cap's disc
    for &(x, y) in &points {
        for end in [0.0, 50.0] {
            let past = if end == 0.0 { -x } else { x - 50.0 };
            if past > 0.05 {
                assert!(((x - end).powi(2) + y * y).sqrt() < 1.5 + 0.35, "({x:.2}, {y:.2})");
            }
        }
    }
}

#[test]
fn square_caps_carry_on_by_half_the_width() {
    let points = stitches(Some("square"), None);
    let (lo, hi) = reach(&points);
    assert!((lo + 1.5).abs() < 0.3 && (hi - 51.5).abs() < 0.3, "{lo:.2}..{hi:.2}");
    let full = width_between(&points, 10.0, 40.0);
    assert!((width_between(&points, -1.3, -0.9) / full - 1.0).abs() < 0.1);
}

#[test]
fn round_caps_follow_the_pressure_at_each_end() {
    // full width at the start, a third at the end
    let third = vec![[0.0, 1.0], [1.0 / 3.0, 7.0 / 9.0], [2.0 / 3.0, 5.0 / 9.0], [1.0, 1.0 / 3.0]];
    let (lo, hi) = reach(&stitches(Some("round"), Some(third)));
    assert!((lo + 1.5).abs() < 0.3, "start reaches {lo:.2}");
    assert!((hi - 50.5).abs() < 0.25, "end reaches {hi:.2}");
}


#[test]
fn explain_mentions_the_caps() {
    let mut d = svg_input::load_svg(SVG, "t").unwrap();
    d.objects[0].params.insert("svg:stroke-linecap".into(), "round".into());
    let reports = inkstitch_core::elements::explain::explain_design(&d);
    assert!(reports[0].elements[0].notes.iter().any(|n| n.contains("round caps")), "{:?}", reports[0].elements[0].notes);
}
