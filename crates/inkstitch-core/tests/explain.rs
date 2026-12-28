//! The plain-language explanations and the satin-as-data extensions.

use inkstitch_core::elements::explain::explain_design;
use inkstitch_core::elements::satin::RungSource;
use inkstitch_core::elements::ElementKind;

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<path id="thin" d="M 10,10 L 200,10" style="fill:none;stroke:#000;stroke-width:2px" inkstitch:satin_column="True" inkstitch:trim_after="True"/>
<path id="rails" d="M 10,50 L 200,50 M 10,70 L 200,70" style="fill:none;stroke:#000;stroke-width:1px" inkstitch:satin_column="True"/>
<path id="tri" d="M 60,120 L 100,280 L 20,280 Z" style="fill:#d04040;stroke:none" inkstitch:satin_shape="True" inkstitch:satin_rungs="0.5:0.5"/>
</svg>"#;

#[test]
fn explains_kinds_rungs_and_trims() {
    let design = svg_input::load_svg(SVG, "t").unwrap();
    let reports = explain_design(&design);
    let by_id = |id: &str| reports.iter().find(|r| r.id == id).unwrap();

    // a 2 px stroke is below the 1 mm satin threshold: running stitch, with the reason given
    let thin = by_id("thin");
    assert_eq!(thin.elements[0].kind, ElementKind::Stroke);
    assert!(thin.elements[0].notes.iter().any(|n| n.contains("satin threshold")), "{:?}", thin.elements[0].notes);
    assert!(thin.notes.iter().any(|n| n.contains("Trim after")));

    // two rails without rungs: Ink/Stitch pairs the rail nodes
    let rails = &by_id("rails").elements[0];
    assert_eq!(rails.kind, ElementKind::Satin);
    let info = rails.satin.as_ref().unwrap();
    assert_eq!(info.rails.len(), 2);
    assert!(info.rungs.iter().all(|r| r.source == RungSource::Synthesized));

    // a filled triangle sewn as a satin, with one data rung
    let tri = &by_id("tri").elements[0];
    assert_eq!(tri.kind, ElementKind::ShapeSatin);
    let info = tri.satin.as_ref().unwrap();
    let shape = info.shape.as_ref().unwrap();
    assert!(!shape.stored);
    assert_eq!(info.rungs.len(), 1);
    assert_eq!(info.rungs[0].source, RungSource::Data(0));
    assert!((info.rungs[0].t - 0.5).abs() < 1e-6 && (info.rungs[0].u - 0.5).abs() < 1e-6);
    // both rails start together at one end and finish at the other
    let [r1, r2] = [&info.rails[0], &info.rails[1]];
    assert!(r1.len() >= 2 && r2.len() >= 2);

    // and it is stitched, in the fill colour
    let (plan, issues) = inkstitch_core::generate_stitch_plan(&design);
    assert!(issues.is_empty(), "{issues:?}");
    assert!(plan.color_blocks.iter().any(|b| (b.color.r, b.color.g, b.color.b) == (0xd0, 0x40, 0x40) && b.stitches.len() > 50));
}

#[test]
fn warns_when_rows_are_no_further_apart_than_the_minimum_stitch_length() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<path id="plain" d="M 10,10 L 100,10 L 100,100 L 10,100 Z" style="fill:#40a040;stroke:none"/>
<path id="own" d="M 150,10 L 240,10 L 240,100 L 150,100 Z" style="fill:#40a040;stroke:none" inkstitch:min_stitch_length_mm="0.1"/>
<path id="wide" d="M 10,150 L 100,150 L 100,240 L 10,240 Z" style="fill:#40a040;stroke:none" inkstitch:row_spacing_mm="0.4"/>
<path id="meander" d="M 150,150 L 240,150 L 240,240 L 150,240 Z" style="fill:#40a040;stroke:none" inkstitch:fill_method="meander_fill"/>
</svg>"#;
    let mut design = svg_input::load_svg(svg, "t").unwrap();
    let warned = |design: &inkstitch_core::design::Design, id: &str| -> Option<String> {
        let reports = explain_design(design);
        let r = reports.iter().find(|r| r.id == id).unwrap();
        r.elements[0].warnings.iter().find(|w| w.contains("minimum stitch length")).cloned()
    };

    // the default 0.1 mm is well under the 0.25 mm rows
    assert!(warned(&design, "plain").is_none());

    // 0.3 mm: the 0.25 mm step between rows is dropped
    design.metadata.min_stitch_len_mm = 0.3;
    let w = warned(&design, "plain").expect("warning");
    assert!(w.contains("0.25 mm apart") && w.contains("0.30 mm") && w.contains("Design settings"), "{w}");
    // an object's own minimum wins; rows wider than the minimum are fine; meander has no rows
    assert!(warned(&design, "own").is_none());
    assert!(warned(&design, "wide").is_none());
    assert!(warned(&design, "meander").is_none());

    // and the warning is right: the step from a row's end to the next row's start is gone
    let starts = |design: &inkstitch_core::design::Design| {
        use inkstitch_core::plan::Tags;
        let (plan, _) = inkstitch_core::generate_stitch_plan(design);
        let s: Vec<_> = plan.color_blocks.iter().flat_map(|b| b.stitches.iter()).filter(|s| s.source == 0).cloned().collect();
        // a row end followed directly by a stitch a row-spacing away, across the rows
        s.windows(2).filter(|w| w[0].has_tag(Tags::FILL_ROW_END) && w[0].has_tag(Tags::AUTO_FILL_TOP) && (w[1].x - w[0].x).abs() < 0.5 && (w[1].y - w[0].y).abs() > 0.5).count()
    };
    let dropped = starts(&design);
    design.metadata.min_stitch_len_mm = 0.2;
    assert!(warned(&design, "plain").is_none());
    let kept = starts(&design);
    assert!(kept > 50 && dropped < kept / 10, "row steps kept {kept}, at 0.3 mm {dropped}");

    // an object's own minimum at or above its rows is warned about as its own
    design.objects.iter_mut().find(|o| o.id == "own").unwrap().params.insert("min_stitch_length_mm".into(), "0.25".into());
    let w = warned(&design, "own").expect("own warning");
    assert!(w.contains("this object's own"), "{w}");
}

fn fill_report(attributes: &str) -> (String, String) {
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="200" height="200">
<path id="p" d="M 20,20 H 100 V 90 H 20 Z M 150,150 H 155 V 155 H 150 Z" style="fill:#00aa00" inkstitch:min_stitch_length_mm="0.1" {attributes}/></svg>"##
    );
    let design = svg_input::load_svg(&svg, "t").unwrap();
    let mut reports = inkstitch_core::elements::explain::explain_design(&design);
    let r = reports.remove(0).elements.remove(0);
    (r.notes.join("\n"), r.warnings.join("\n"))
}

#[test]
fn cross_stitch_tells_its_grid_and_what_is_too_small() {
    let (notes, warnings) = fill_report(r#"inkstitch:fill_method="cross_stitch" inkstitch:pattern_size_mm="2" inkstitch:cross_thread_count="5""#);
    assert!(notes.contains("2.0 \u{d7} 2.0 mm") && notes.contains("5 is sewn as 4") && !notes.contains("underlay"), "{notes}");
    assert!(warnings.contains("1 of the 2 parts"), "{warnings}");
}

#[test]
fn tartan_tells_its_stripes() {
    let (notes, warnings) = fill_report(r#"inkstitch:fill_method="tartan_fill" inkstitch:tartan="{&quot;palette&quot;: &quot;B/10 R1 W/6&quot;}""#);
    assert!(notes.contains("3 stripes") && notes.contains("3 colours") && notes.contains("lines of running stitch"), "{notes}");
    assert!(warnings.is_empty(), "{warnings}");
    assert!(fill_report(r#"inkstitch:fill_method="tartan_fill""#).1.contains("No tartan is set"));
    assert!(fill_report(r#"inkstitch:fill_method="tartan_fill" inkstitch:tartan="{&quot;palette&quot;: &quot;&quot;}""#).1.contains("no stripes"));
    assert!(fill_report(r#"inkstitch:fill_method="tartan_fill" inkstitch:tartan="{""#).1.contains("cannot be read"));
}
