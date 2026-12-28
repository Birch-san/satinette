//! Satins from a line whose width follows a pressure curve (Affinity's
//! pressure profile; ours, not Ink/Stitch's).

use inkstitch_core::design::PressureProfile;
use inkstitch_core::elements::explain::explain_design;
use inkstitch_core::PIXELS_PER_MM;

/// A 50 mm line, 3 mm wide, sewn as a satin.
const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<path id="line" d="M 40,100 L 228.98,100" style="fill:none;stroke:#000;stroke-width:11.339" inkstitch:satin_column="True"/>
</svg>"##;

/// A pressure curve falling evenly from `from` to `to`, as Affinity gives it.
fn falling(from: f64, to: f64) -> Vec<[f64; 2]> {
    let y = |t: f64| from + (to - from) * t;
    vec![[0.0, y(0.0)], [1.0 / 3.0, y(1.0 / 3.0)], [2.0 / 3.0, y(2.0 / 3.0)], [1.0, y(1.0)]]
}

/// The satin's width (mm) across the stitches between `x0` and `x1` (mm from the line's start).
fn width_between(d: &inkstitch_core::Design, x0: f64, x1: f64) -> f64 {
    let (plan, issues, _) = inkstitch_core::prepare::generate(d);
    assert!(issues.is_empty(), "{issues:?}");
    let start = 40.0 / PIXELS_PER_MM;
    let ys: Vec<f64> = plan
        .color_blocks
        .iter()
        .flat_map(|b| b.stitches.iter().map(|s| s.point()))
        .filter(|p| (x0..x1).contains(&(p.x / PIXELS_PER_MM - start)))
        .map(|p| p.y / PIXELS_PER_MM)
        .collect();
    assert!(!ys.is_empty());
    ys.iter().cloned().fold(f64::MIN, f64::max) - ys.iter().cloned().fold(f64::MAX, f64::min)
}

#[test]
fn profile_from_affinity_bezier() {
    // a curve peaking at 0.8 is scaled so its peak is 1
    let (profile, peak) = PressureProfile::from_bezier(&falling(0.8, 0.2)).unwrap();
    assert!((peak - 0.8).abs() < 1e-9);
    assert!((profile.at(0.0) - 1.0).abs() < 1e-9);
    assert!((profile.at(0.5) - 0.625).abs() < 1e-6, "{}", profile.at(0.5));
    assert!((profile.at(1.0) - 0.25).abs() < 1e-9);
    assert!((profile.min() - 0.25).abs() < 1e-9);
    // past the ends: the end values
    assert!((profile.at(-1.0) - 1.0).abs() < 1e-9 && (profile.at(2.0) - 0.25).abs() < 1e-9);
    // an even curve is no profile, nor is a malformed one
    assert!(PressureProfile::from_bezier(&falling(1.0, 1.0)).is_none());
    assert!(PressureProfile::from_bezier(&[[0.0, 1.0], [1.0, 0.5]]).is_none());
}

#[test]
fn line_satin_follows_the_pressure_curve() {
    let mut d = svg_input::load_svg(SVG, "t").unwrap();
    let even_start = width_between(&d, 2.0, 8.0);
    let even_end = width_between(&d, 42.0, 48.0);
    assert!((even_start - even_end).abs() < 0.1, "{even_start:.2} vs {even_end:.2}");

    let (profile, _) = PressureProfile::from_bezier(&falling(1.0, 0.3)).unwrap();
    d.objects[0].stroke_pressure = Some(profile);
    let start = width_between(&d, 2.0, 8.0);
    let middle = width_between(&d, 22.0, 28.0);
    let end = width_between(&d, 42.0, 48.0);
    // widest at the start (as before), narrowing evenly along the line
    assert!(start <= even_start + 0.05, "{start:.2} vs {even_start:.2}");
    let expect = |t: f64| 3.0 * (1.0 - 0.7 * t);
    assert!((start - expect(0.04)).abs() < 0.1, "start {start:.2}");
    assert!((middle - expect(0.44)).abs() < 0.1, "middle {middle:.2}");
    assert!((end - expect(0.84)).abs() < 0.1, "end {end:.2}");
    assert!(start > middle && middle > end);

    let reports = explain_design(&d);
    let el = &reports[0].elements[0];
    assert!(el.title.contains("up to 3.00 mm"), "{}", el.title);
    assert!(el.notes.iter().any(|n| n.contains("pressure curve") && n.contains("0.90 mm")), "{:?}", el.notes);
}

#[test]
fn pressure_never_closes_the_satin() {
    let mut d = svg_input::load_svg(SVG, "t").unwrap();
    let (profile, _) = PressureProfile::from_bezier(&falling(1.0, 0.0)).unwrap();
    d.objects[0].stroke_pressure = Some(profile);
    let end = width_between(&d, 49.0, 50.0);
    assert!(end > 0.1, "end {end:.2}");
    let reports = explain_design(&d);
    assert!(reports[0].elements[0].notes.iter().any(|n| n.contains("narrowest satin that can be sewn")));
}
