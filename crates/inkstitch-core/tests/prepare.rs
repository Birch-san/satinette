//! Knock-out and automatic order (`inkstitch_core::prepare`).

use inkstitch_core::design::Design;
use inkstitch_core::kernel::Geom;
use inkstitch_core::prepare::{fill_polygon, prepare};


    const EYE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<path id="sclera" d="M 20,100 C 60,40 160,40 200,100 C 160,160 60,160 20,100 Z" style="fill:#ffffff;stroke:none"/>
<circle id="pupil" cx="110" cy="100" r="25" style="fill:#000000;stroke:none"/>
<rect id="band" x="100" y="20" width="20" height="160" style="fill:#ff0000;stroke:none"/>
</svg>"##;

    fn load(knockout: bool, auto_order: bool) -> Design {
        let mut d = svg_input::load_svg(EYE, "eye").unwrap();
        d.metadata.knockout = knockout;
        d.metadata.auto_order = auto_order;
        d
    }

    #[test]
    fn off_by_default_and_identity() {
        let d = svg_input::load_svg(EYE, "eye").unwrap();
        let p = prepare(&d);
        assert_eq!(p.design, d);
        assert_eq!(p.origin, vec![0, 1, 2]);
    }

    #[test]
    fn knockout_cuts_and_splits() {
        let d = load(true, false);
        let p = prepare(&d);
        // the band cuts the sclera in two, and the pupil in two
        let sclera: Vec<_> = p.design.objects.iter().zip(&p.origin).filter(|(_, o)| **o == 0).collect();
        assert_eq!(sclera.len(), 2, "{:?}", p.notes);
        let pupil: Vec<_> = p.origin.iter().filter(|o| **o == 1).collect();
        assert_eq!(pupil.len(), 2);
        // the topmost object is untouched
        assert_eq!(p.design.objects.last().unwrap(), &d.objects[2]);
        assert!(p.notes[&0][0].contains("\u{201c}Object 2\u{201d}") || p.notes[&0][0].contains("pupil") || p.notes[&0][0].contains("Object"));
        // the knocked-out fill still overlaps the cover by the margin
        let band = fill_polygon(&d.objects[2].path).unwrap();
        let left = fill_polygon(&sclera[0].0.path).unwrap();
        let overlap = left.intersection(&band).unwrap().area().unwrap();
        assert!(overlap > 0.0);
    }

    #[test]
    fn opt_outs() {
        let mut d = load(true, false);
        d.objects[0].params.insert("knockout".into(), "False".into());
        d.objects[2].params.insert("knockout_cover".into(), "False".into());
        let p = prepare(&d);
        // sclera kept whole; pupil not cut by the band
        assert_eq!(p.origin, vec![0, 1, 2]);
    }

    #[test]
fn auto_order_groups_colours_but_keeps_stacking() {
    // red, blue, red in layer order (apart from each other), and a small red square lying on the blue one
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect x="10" y="10" width="30" height="30" style="fill:#ff0000"/>
<rect x="100" y="10" width="30" height="30" style="fill:#0000ff"/>
<rect x="200" y="10" width="30" height="30" style="fill:#ff0000"/>
<rect x="105" y="15" width="10" height="10" style="fill:#ff0000"/>
</svg>"##;
    let mut d = svg_input::load_svg(svg, "t").unwrap();
    d.metadata.auto_order = true;
    let p = prepare(&d);
    let order = p.order();
    // blue first, then all the reds: one colour change instead of two
    assert_eq!(order[0], 1, "{order:?}");
    assert!(order.iter().position(|&o| o == 3) > order.iter().position(|&o| o == 1));
    let summary = p.summary.unwrap();
    assert!(summary.contains("2 \u{2192} 1 colour changes"), "{summary}");
}

#[test]
fn auto_order_keeps_a_layer_order_that_is_already_best() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect x="10" y="10" width="30" height="30" style="fill:#ff0000"/>
<rect x="50" y="10" width="30" height="30" style="fill:#ff0000"/>
<rect x="100" y="10" width="30" height="30" style="fill:#0000ff"/>
</svg>"##;
    let mut d = svg_input::load_svg(svg, "t").unwrap();
    d.metadata.auto_order = true;
    let p = prepare(&d);
    assert_eq!(p.order(), vec![0, 1, 2]);
    assert!(p.notes.is_empty());
}

#[test]
fn auto_order_keeps_an_enclosing_outline_first() {
    // a basting outline (bottom layer) around a blue and a red square; a red square elsewhere
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect x="5" y="5" width="140" height="60" style="fill:none;stroke:#ff0000;stroke-width:1"/>
<rect x="20" y="20" width="30" height="30" style="fill:#0000ff"/>
<rect x="80" y="20" width="30" height="30" style="fill:#ff0000"/>
</svg>"##;
    let mut d = svg_input::load_svg(svg, "t").unwrap();
    d.metadata.auto_order = true;
    let p = prepare(&d);
    assert_eq!(p.order()[0], 0, "{:?}", p.order());
}

#[test]
fn applique_sequence_and_basting() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect x="20" y="20" width="200" height="120" style="fill:#3060d0"/>
<path d="M 60,40 L 180,40 L 120,120 Z" style="fill:#f0e000;stroke:#202020;stroke-width:1" inkstitch:applique="True"/>
</svg>"##;
    let mut d = svg_input::load_svg(svg, "t").unwrap();
    d.metadata.knockout = true;
    d.metadata.basting = inkstitch_core::design::Basting::Box;
    let p = prepare(&d);
    // basting first, belonging to no object
    assert_eq!(p.origin[0], usize::MAX);
    assert_eq!(p.design.objects[0].label.as_deref(), Some("Basting"));
    // the appliqué becomes placement, tack-down and cover, all in the stroke colour
    let parts: Vec<_> = p.design.objects.iter().zip(&p.origin).filter(|(_, o)| **o == 1).map(|(obj, _)| obj).collect();
    assert_eq!(parts.len(), 3);
    assert!(parts.iter().all(|o| o.fill.is_none() && o.stroke.as_ref().map(|c| c.color().hex()) == Some("#202020".into())));
    assert_eq!(parts[2].params.get("satin_column").map(String::as_str), Some("True"));
    // the fabric knocks a hole in the fill below
    assert!(p.notes[&0].iter().any(|n| n.starts_with("Knock-out")), "{:?}", p.notes);
    // stitched: two stops for laying and trimming the fabric, basting has no source object
    let (plan, issues, _) = inkstitch_core::prepare::generate(&d);
    assert!(issues.is_empty(), "{issues:?}");
    assert_eq!(plan.num_stops(), 2);
    assert_eq!(plan.color_blocks[0].stitches[0].source, inkstitch_core::Stitch::NO_SOURCE);
    // the cut shape is the triangle at actual size (120 px wide = 31.75 mm), with a 5 mm margin
    let svg = inkstitch_core::prepare::applique_cut_svg(&d).unwrap();
    assert!(svg.contains("width=\"41.750mm\""), "{svg}");
    assert_eq!(svg.matches("<path").count(), 1);
}

/// Basting is sewn in the design's first thread, so it adds no colour
/// change: a pooled-edge fill starts with its rim colour, not its fill colour.
#[test]
fn basting_in_the_first_thread() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect x="20" y="20" width="120" height="80" style="fill:#7aaed5;stroke:none" inkstitch:fill_method="pooled_edge_fill" inkstitch:pooled_edge_color="#005595"/>
</svg>"##;
    let mut d = svg_input::load_svg(svg, "t").unwrap();
    let (plain, _, _) = inkstitch_core::prepare::generate(&d);
    d.metadata.basting = inkstitch_core::design::Basting::Outline;
    let (plan, issues, _) = inkstitch_core::prepare::generate(&d);
    assert!(issues.is_empty(), "{issues:?}");
    assert_eq!(plan.color_blocks[0].color.hex(), "#005595");
    assert_eq!(plan.color_blocks.len(), plain.color_blocks.len(), "no extra colour change");
    assert_eq!(plan.color_blocks[0].stitches[0].source, inkstitch_core::Stitch::NO_SOURCE);
}

/// A pooled-edge square with a small square on top. With knock-out the hole
/// it cuts gets no rim of its own (unless asked for), so rim stitches stay
/// near the outer edge.
#[test]
fn pooled_edge_ignores_knocked_out_holes_by_default() {
    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect id="wash" x="20" y="20" width="160" height="160" style="fill:#7aaed5;stroke:none" inkstitch:fill_method="pooled_edge_fill" inkstitch:pooled_edge_color="#005595"/>
<rect id="eye" x="90" y="90" width="20" height="20" style="fill:#28292a;stroke:none"/>
</svg>"##;
    let rim = inkstitch_core::design::Color::new(0x00, 0x55, 0x95);
    // the share of rim-coloured stitches within 3–6 mm of the eye's centre
    let rim_share_round_eye = |around_holes: bool| {
        let mut d = svg_input::load_svg(SVG, "wash").unwrap();
        d.metadata.knockout = true;
        // only the edge pooling here: no wash in the middle, and no underlay
        // (it is sewn in the rim colour, under everything)
        for k in ["pooled_wash_percent", "pooled_mottling_percent", "pooled_settling_percent"] {
            d.objects[0].params.insert(k.into(), "0".into());
        }
        d.objects[0].params.insert("fill_underlay".into(), "False".into());
        if around_holes {
            d.objects[0].params.insert("pooled_rim_around_holes".into(), "True".into());
        }
        let (plan, issues) = inkstitch_core::generate_stitch_plan(&d);
        assert!(issues.is_empty(), "{issues:?}");
        let centre = inkstitch_core::Point::new(100.0, 100.0);
        let mm = inkstitch_core::PIXELS_PER_MM;
        let near = |p: inkstitch_core::Point| (3.0 * mm..6.0 * mm).contains(&p.distance(centre));
        let (mut rim_n, mut all_n) = (0usize, 0usize);
        for b in &plan.color_blocks {
            for st in b.stitches.iter().filter(|st| near(st.point())) {
                all_n += 1;
                rim_n += (b.color == rim) as usize;
            }
        }
        rim_n as f64 / all_n.max(1) as f64
    };
    let without = rim_share_round_eye(false);
    let with = rim_share_round_eye(true);
    assert!(without < 0.15, "rim colour round the eye without the setting: {without:.2}");
    assert!(with > 0.4, "rim colour round the eye with the setting: {with:.2}");
}

/// With the default wash, some rim colour reaches the middle of a large shape.
#[test]
fn pooled_edge_washes_the_middle() {
    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect id="wash" x="20" y="20" width="200" height="200" style="fill:#7aaed5;stroke:none" inkstitch:fill_method="pooled_edge_fill" inkstitch:pooled_edge_color="#005595"/>
</svg>"##;
    let d = svg_input::load_svg(SVG, "wash").unwrap();
    let (plan, issues) = inkstitch_core::generate_stitch_plan(&d);
    assert!(issues.is_empty(), "{issues:?}");
    let rim = inkstitch_core::design::Color::new(0x00, 0x55, 0x95);
    // the middle: more than 15 mm from every edge of a 53 mm square
    let mm = inkstitch_core::PIXELS_PER_MM;
    let middle = |p: inkstitch_core::Point| (p.x - 20.0).min(220.0 - p.x).min(p.y - 20.0).min(220.0 - p.y) > 15.0 * mm;
    let (mut rim_n, mut all_n) = (0usize, 0usize);
    for b in &plan.color_blocks {
        for s in b.stitches.iter().filter(|s| middle(s.point())) {
            all_n += 1;
            if b.color == rim {
                rim_n += 1;
            }
        }
    }
    let share = rim_n as f64 / all_n as f64;
    assert!(share > 0.05 && share < 0.6, "rim share in the middle {share:.2}");
    // one colour change: rim (with underlay) then centre
    assert_eq!(plan.color_blocks.len(), 2);
    assert_eq!(plan.color_blocks[0].color, rim);
}

/// With the centre left unsewn, only the rim colour is sewn: no underlay,
/// the outline whole, the middle (a thin wash, under half the faintest
/// share) bare, and nothing in the rim's own rows thinner than the faintest.
#[test]
fn pooled_edge_with_the_centre_unsewn() {
    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect id="wash" x="20" y="20" width="200" height="200" style="fill:#7aaed5;stroke:none" inkstitch:fill_method="pooled_edge_fill" inkstitch:pooled_edge_color="#005595" inkstitch:pooled_centre_unsewn="True" inkstitch:pooled_wash_percent="5" inkstitch:pooled_mottling_percent="0" inkstitch:pooled_settling_percent="0"/>
</svg>"##;
    let d = svg_input::load_svg(SVG, "wash").unwrap();
    let (plan, issues) = inkstitch_core::generate_stitch_plan(&d);
    assert!(issues.is_empty(), "{issues:?}");
    let rim = inkstitch_core::design::Color::new(0x00, 0x55, 0x95);
    assert_eq!(plan.color_blocks.len(), 1, "one thread");
    assert_eq!(plan.color_blocks[0].color, rim);
    let stitches = &plan.color_blocks[0].stitches;
    let under = inkstitch_core::plan::Tags::AUTO_FILL_UNDERLAY;
    assert!(stitches.iter().all(|s| (s.tags.0 & under.0) == 0), "no underlay");
    let mm = inkstitch_core::PIXELS_PER_MM;
    let depth = |p: inkstitch_core::Point| (p.x - 20.0).min(220.0 - p.x).min(p.y - 20.0).min(220.0 - p.y);
    assert_eq!(stitches.iter().filter(|s| !s.jump && depth(s.point()) > 15.0 * mm).count(), 0, "the middle is bare");
    // the outline is sewn all round: every 2 mm of it has a stitch close by
    for k in 0..100 {
        let t = 20.0 + 2.0 * k as f64;
        for q in [(t, 20.0), (t, 220.0), (20.0, t), (220.0, t)] {
            let q = inkstitch_core::Point::new(q.0, q.1);
            assert!(stitches.iter().any(|s| s.point().distance(q) < 2.0 * mm), "outline missing near {q:?}");
        }
    }
}

/// A satin along an image-led pooled-edge fill shares its two threads, zig
/// by zig: more dark zigs where the painting is darker.
#[test]
fn two_tone_satin_follows_the_painting() {
    use inkstitch_core::design::{Color, RasterImage};
    use inkstitch_core::geom::Affine;
    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect id="wash" x="40" y="40" width="200" height="200" style="fill:#7aaed5;stroke:none" inkstitch:fill_method="pooled_edge_fill" inkstitch:pooled_edge_color="#005595" inkstitch:pooled_from_image="True"/>
<rect id="edge" x="40" y="40" width="200" height="200" style="fill:none;stroke:#005595;stroke-width:7.5" inkstitch:satin_column="True" inkstitch:satin_two_tone="True"/>
</svg>"##;
    let mut d = svg_input::load_svg(SVG, "t").unwrap();
    // a painting: paper outside the square; inside, pale at the left, deep blue at the right
    let (w, h) = (280usize, 280usize);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for j in 0..h {
        for i in 0..w {
            let inside = (40..240).contains(&i) && (40..240).contains(&j);
            let c = if !inside {
                [232u8, 226, 212]
            } else {
                let t = (i as f64 - 40.0) / 200.0;
                let mix = |a: f64, b: f64| (a + (b - a) * t).round() as u8;
                [mix(150.0, 20.0), mix(180.0, 80.0), mix(215.0, 150.0)]
            };
            rgb.extend_from_slice(&c);
        }
    }
    d.images.push(RasterImage { id: "img".into(), name: "painting".into(), hidden: true, width: w, height: h, rgb: std::sync::Arc::new(rgb), transform: Affine::IDENTITY });
    let (plan, issues) = inkstitch_core::generate_stitch_plan(&d);
    assert!(issues.is_empty(), "{issues:?}");
    let dark = Color::new(0x00, 0x55, 0x95);
    let light = Color::new(0x7a, 0xae, 0xd5);
    let colours: Vec<Color> = plan.color_blocks.iter().map(|b| b.color).collect();
    // fill: dark then light; satin: light then dark (the light ones join up)
    assert_eq!(colours, vec![dark, light, dark], "{colours:?}");
    // the satin's dark block: more of its stitches on the right (darker) side
    let last = plan.color_blocks.last().unwrap();
    let satin_dark: Vec<_> = last.stitches.iter().map(|s| s.point()).collect();
    let right = satin_dark.iter().filter(|p| p.x > 235.0).count();
    let left = satin_dark.iter().filter(|p| p.x < 45.0).count();
    assert!(right > left * 2, "dark satin stitches: right {right}, left {left}");
    // the light satin pass exists too, on the left more than the right
    let light_block = &plan.color_blocks[1];
    let l_left = light_block.stitches.iter().filter(|s| s.point().x < 45.0 && s.point().x > 30.0).count();
    assert!(l_left > 0);
}


/// One object that is both the image-led fill and its two-tone satin border:
/// the border shares the fill's threads, and the report says so.
#[test]
fn two_tone_satin_on_the_fills_own_outline() {
    use inkstitch_core::design::{Color, RasterImage};
    use inkstitch_core::geom::Affine;
    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect id="cloud" x="40" y="40" width="200" height="200" style="fill:#7aaed5;stroke:#7aaed5;stroke-width:4" inkstitch:fill_method="pooled_edge_fill" inkstitch:pooled_edge_color="#005595" inkstitch:pooled_from_image="True" inkstitch:satin_column="True" inkstitch:satin_two_tone="True"/>
</svg>"##;
    let mut d = svg_input::load_svg(SVG, "t").unwrap();
    let (w, h) = (280usize, 280usize);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for j in 0..h {
        for i in 0..w {
            let inside = (40..240).contains(&i) && (40..240).contains(&j);
            rgb.extend_from_slice(&if inside { [90u8, 130, 180] } else { [232, 226, 212] });
        }
    }
    d.images.push(RasterImage { id: "img".into(), name: "painting".into(), hidden: true, width: w, height: h, rgb: std::sync::Arc::new(rgb), transform: Affine::IDENTITY });
    let (plan, issues) = inkstitch_core::generate_stitch_plan(&d);
    assert!(issues.is_empty(), "{issues:?}");
    let dark = Color::new(0x00, 0x55, 0x95);
    let light = Color::new(0x7a, 0xae, 0xd5);
    let colours: Vec<Color> = plan.color_blocks.iter().map(|b| b.color).collect();
    assert_eq!(colours, vec![dark, light, dark], "{colours:?}");
    let reports = inkstitch_core::elements::explain::explain_design(&d);
    let all: Vec<String> = reports[0].elements.iter().flat_map(|e| e.notes.iter().chain(&e.warnings).cloned()).collect();
    assert!(all.iter().any(|n| n.starts_with("Two threads from the fill it borders")), "{all:?}");
    assert!(!all.iter().any(|n| n.contains("no pooled-edge fill")), "{all:?}");
}

/// A negative outline basting distance runs the baste inside the design's
/// edge: at −(half a border satin's width + 0.25 mm, the thread's own spread
/// past the needle holes) it follows the satin's middle.
#[test]
fn outline_basting_under_the_border() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect x="40" y="40" width="200" height="120" style="fill:#7aaed5;stroke:#005595;stroke-width:5.669" inkstitch:satin_column="True"/>
</svg>"##;
    let mut d = svg_input::load_svg(svg, "t").unwrap();
    d.metadata.basting = inkstitch_core::design::Basting::Outline;
    d.metadata.basting_margin_mm = -1.0;
    let p = prepare(&d);
    assert_eq!(p.origin[0], usize::MAX);
    let px = inkstitch_core::PIXELS_PER_MM;
    let ring = &p.design.objects[0].path[0].nodes;
    // every corner of the baste lies on the rectangle's own outline (the satin's middle), within 0.1 mm
    for n in ring {
        let q = n[1];
        let to_edge = [(q.x - 40.0).abs(), (q.x - 240.0).abs(), (q.y - 40.0).abs(), (q.y - 160.0).abs()].into_iter().fold(f64::MAX, f64::min);
        assert!(to_edge < 0.1 * px, "{q:?} is {:.2} mm off the outline", to_edge / px);
    }
    assert!(p.design_notes.iter().any(|n| n.contains("1.0 mm inside the design's edge")), "{:?}", p.design_notes);
    // so the design is no bigger than without basting
    let size = |plan: &inkstitch_core::StitchPlan| {
        let pts: Vec<_> = plan.color_blocks.iter().flat_map(|b| b.stitches.iter().map(|s| s.point())).collect();
        let (x0, x1) = pts.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.x), a.1.max(p.x)));
        let (y0, y1) = pts.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.y), a.1.max(p.y)));
        (x1 - x0, y1 - y0)
    };
    let (with, _, _) = inkstitch_core::prepare::generate(&d);
    d.metadata.basting = inkstitch_core::design::Basting::None;
    let (without, _, _) = inkstitch_core::prepare::generate(&d);
    let (a, b) = (size(&with), size(&without));
    assert!((a.0 - b.0).abs() < 0.05 * px && (a.1 - b.1).abs() < 0.05 * px, "{a:?} vs {b:?}");
}

/// Distance from `p` to the boundary of the 40..240 × 40..200 square with a
/// 120..160 square hole (negative outside the area).
fn to_square_with_hole_edge(p: inkstitch_core::Point) -> f64 {
    let outer = (p.x - 40.0)
        .min(240.0 - p.x)
        .min(p.y - 40.0)
        .min(200.0 - p.y);
    let dx = (120.0 - p.x).max(p.x - 160.0).max(0.0);
    let dy = (120.0 - p.y).max(p.y - 160.0).max(0.0);
    let hole = if dx == 0.0 && dy == 0.0 {
        -(p.x - 120.0)
            .min(160.0 - p.x)
            .min(p.y - 120.0)
            .min(160.0 - p.y)
    } else {
        (dx * dx + dy * dy).sqrt()
    };
    outer.min(hole)
}

/// A fill's satin edge: smooth outside, never outside the outline, inner ends
/// at varied depths, and the fill stopping under the shortest of them; holes
/// get an edge too, and the stroke is not sewn on its own.
#[test]
fn satin_edge_blends_into_the_fill() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<path d="M 40,40 L 240,40 L 240,200 L 40,200 Z M 120,120 L 120,160 L 160,160 L 160,120 Z" style="fill:#7aaed5;stroke:#005595;stroke-width:5.669" inkstitch:fill_satin_edge="True" inkstitch:satin_column="True"/>
</svg>"##;
    let d = svg_input::load_svg(svg, "t").unwrap();
    let px = inkstitch_core::PIXELS_PER_MM;
    let (plan, issues, _) = inkstitch_core::prepare::generate(&d);
    assert!(issues.is_empty(), "{issues:?}");
    let colours: Vec<String> = plan.color_blocks.iter().map(|b| b.color.hex()).collect();
    assert_eq!(
        colours,
        vec!["#7aaed5", "#005595"],
        "fill, then its edge in the stroke colour"
    );
    let fill = &plan.color_blocks[0];
    let edge = &plan.color_blocks[1];
    // nothing is sewn outside the outline (or inside the hole)
    for b in &plan.color_blocks {
        for s in b.stitches.iter().filter(|s| !s.jump) {
            assert!(
                to_square_with_hole_edge(s.point()) > -0.05 * px,
                "{:?} is outside the shape",
                s.point()
            );
        }
    }
    // the fill stops 1.5 × 50% − 0.2 = 0.55 mm in
    let fill_min = fill
        .stitches
        .iter()
        .map(|s| to_square_with_hole_edge(s.point()))
        .fold(f64::MAX, f64::min)
        / px;
    assert!(
        (0.45..0.7).contains(&fill_min),
        "fill comes to {fill_min:.2} mm from the edge"
    );
    // the edge's outer ends lie on the outline, all round the outside and the hole
    let depth: Vec<f64> = edge
        .stitches
        .iter()
        .map(|s| to_square_with_hole_edge(s.point()) / px)
        .collect();
    {
        let mut h = [0usize; 20];
        for v in &depth {
            h[((v * 10.0).max(0.0) as usize).min(19)] += 1;
        }
    }
    let outer = depth.iter().filter(|&&v| v < 0.15).count();
    assert!(
        outer * 3 > depth.len(),
        "{outer} of {} edge stitches on the outline",
        depth.len()
    );
    let near_hole = edge.stitches.iter().filter(|s| {
        let p = s.point();
        (118.0..162.0).contains(&p.x)
            && (118.0..162.0).contains(&p.y)
            && to_square_with_hole_edge(p) < 0.15 * px
    });
    assert!(near_hole.count() > 20, "the hole has an edge too");
    // its inner ends vary between about 0.75 and 1.5 mm in
    let inner: Vec<f64> = depth.iter().copied().filter(|&v| v > 0.4).collect();
    let (lo, hi) = inner
        .iter()
        .fold((f64::MAX, f64::MIN), |a, &v| (a.0.min(v), a.1.max(v)));
    assert!(
        lo < 0.95 && hi > 1.35,
        "inner ends from {lo:.2} to {hi:.2} mm"
    );
    // the report: one fill, with the edge described and no separate stroke
    let reports = inkstitch_core::elements::explain::explain_design(&d);
    assert_eq!(reports[0].elements.len(), 1);
    assert!(
        reports[0].elements[0]
            .notes
            .iter()
            .any(|n| n.starts_with("Satin edge: a 1.5 mm satin")),
        "{:?}",
        reports[0].elements[0].notes
    );
}

/// "Edge centred on the outline": the satin edge lies where the stroke is drawn, however it is aligned,
/// with its inner ends still feathered towards the fill, and the fill still ends under them.
#[test]
fn satin_edge_where_the_stroke_is_drawn() {
    use inkstitch_core::design::StrokeAlignment;
    let px = inkstitch_core::PIXELS_PER_MM;
    // (alignment, setting on, satin from the outline outwards in mm, fill past the outline in mm)
    for (alignment, on, outer, fill_to) in [
        (StrokeAlignment::Center, true, 1.0, 0.2),
        (StrokeAlignment::Outside, true, 2.0, 1.2),
        (StrokeAlignment::Inside, true, 0.0, -0.8),
        (StrokeAlignment::Center, false, 0.0, -0.8),
    ] {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<circle cx="150" cy="150" r="50" style="fill:#7aaed5;stroke:#005595;stroke-width:7.559" inkstitch:fill_satin_edge="True" inkstitch:fill_satin_edge_on_stroke="{}"/>
</svg>"##,
            if on { "True" } else { "False" }
        );
        let mut d = svg_input::load_svg(&svg, "t").unwrap();
        d.objects[0].stroke_alignment = alignment;
        let (plan, issues, _) = inkstitch_core::prepare::generate(&d);
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(plan.color_blocks.len(), 2, "{alignment:?} {on}");
        let far = |b: usize| plan.color_blocks[b].stitches.iter().filter(|s| !s.jump).map(|s| ((s.x - 150.0).hypot(s.y - 150.0) - 50.0) / px).collect::<Vec<_>>();
        let max = |v: &[f64]| v.iter().copied().fold(f64::MIN, f64::max);
        let (fill, satin) = (far(0), far(1));
        assert!((max(&satin) - outer).abs() < 0.08, "{alignment:?} {on}: the satin reaches {:.2} mm out", max(&satin));
        assert!((max(&fill) - fill_to).abs() < 0.08, "{alignment:?} {on}: the fill reaches {:.2} mm out", max(&fill));
        // nearly all the varied ends are on the inner side: the outer rail is smooth
        let short = satin.iter().filter(|&&r| r < outer - 0.15 && r > outer - 0.85).count();
        assert!(short * 20 < satin.len(), "{alignment:?} {on}: {short} of {} ends stop short outside", satin.len());
        let inner = satin.iter().filter(|&&r| r < outer - 1.15 && r > outer - 1.85).count();
        assert!(inner * 5 > satin.len(), "{alignment:?} {on}: the inner ends do not vary");
    }
}

/// The centred satin edge of a fill with no stroke, only an edge width, reaches exactly as far as
/// a satin stroke of that width drawn on the same outline, round the corners too.
#[test]
fn satin_edge_centred_matches_a_real_stroke() {
    let px = inkstitch_core::PIXELS_PER_MM;
    let paw = "M 60,122 C 56,90 124,86 132,108 C 136,122 126,131 116,131 L 76,131 C 66,131 60,128 60,122 Z";
    for (d_attr, join) in [(paw, "round"), (paw, "miter"), ("M 60,60 L 160,60 L 160,130 L 60,130 Z", "round"), ("M 60,60 L 160,60 L 160,130 L 60,130 Z", "miter")] {
        let outer = |style: &str, attrs: &str| {
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<path d="{d_attr}" style="{style};stroke-linejoin:{join}" {attrs}/>
</svg>"##
            );
            let mut d = svg_input::load_svg(&svg, "t").unwrap();
            // (Affinity gives every object its stroke's join, drawn or not)
            d.objects[0].params.insert("svg:stroke-linejoin".into(), join.into());
            let (plan, issues, _) = inkstitch_core::prepare::generate(&d);
            assert!(issues.is_empty(), "{issues:?}");
            plan.color_blocks.iter().flat_map(|b| b.stitches.iter()).filter(|s| !s.jump).map(|s| s.point()).collect::<Vec<_>>()
        };
        let edge = outer(
            "fill:#2f3032;stroke:none",
            r##"inkstitch:fill_satin_edge="True" inkstitch:fill_satin_edge_on_stroke="True" inkstitch:fill_satin_edge_width_mm="2.15""##,
        );
        let stroke = outer(&format!("fill:none;stroke:#2f3032;stroke-width:{}", 2.15 * px), r##"inkstitch:satin_column="True""##);
        // how far each reaches in 72 directions
        for k in 0..72 {
            let (sin, cos) = (k as f64 * std::f64::consts::TAU / 72.0).sin_cos();
            let far = |v: &[inkstitch_core::geom::Point]| v.iter().map(|p| p.x * cos + p.y * sin).fold(f64::MIN, f64::max) / px;
            let (a, b) = (far(&edge), far(&stroke));
            assert!((a - b).abs() < 0.12, "{join}, {}°: edge {a:.2}, stroke {b:.2} mm", k * 5);
        }
    }
}

/// A line that joins a fill with a satin edge (or a stroke) of its own still feathers towards
/// that fill, and not towards another one it brushes past. All round, it replaces the edge.
#[test]
fn line_joins_a_fill_that_brings_its_own_edge() {
    use inkstitch_core::plan::Tags;
    let px = inkstitch_core::PIXELS_PER_MM;
    let circle = "M 100,150 A 50,50 0 0 1 200,150 A 50,50 0 0 1 100,150 Z";
    let half = "M 100,150 A 50,50 0 0 0 200,150";
    for (line, own, replaced) in [
        (circle, r##"stroke:none" inkstitch:fill_satin_edge="True" inkstitch:fill_satin_edge_width_mm="2""##, true),
        (circle, r##"stroke:#005595;stroke-width:4" inkstitch:fill_satin_edge="True""##, true),
        (half, r##"stroke:none" inkstitch:fill_satin_edge="True" inkstitch:fill_satin_edge_width_mm="2""##, false),
        (circle, r##"stroke:#005595;stroke-width:1""##, false),
    ] {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect x="100" y="40" width="100" height="62" style="fill:#8a8b8e;stroke:none"/>
<path d="{circle}" style="fill:#7aaed5;{own}/>
<path d="{line}" style="fill:none;stroke:#7aaed5;stroke-width:7.56" inkstitch:satin_column="True" inkstitch:satin_join_fill="True"/>
</svg>"##
        );
        let d = svg_input::load_svg(&svg, "t").unwrap();
        let (plan, issues, prepared) = inkstitch_core::prepare::generate(&d);
        assert!(issues.is_empty(), "{issues:?}");
        let top: Vec<f64> = plan
            .color_blocks
            .iter()
            .flat_map(|b| b.stitches.iter())
            .filter(|s| s.source == 2 && !s.jump && s.tags.has(Tags::SATIN_COLUMN))
            .map(|s| ((s.x - 150.0).hypot(s.y - 150.0) - 50.0) / px)
            .collect();
        let share = |lo: f64, hi: f64| top.iter().filter(|&&r| r > lo && r < hi).count() as f64 / top.len() as f64;
        assert!(share(0.15, 0.85) < 0.06 && share(-0.85, -0.15) > 0.2, "{own}: {:.2} short outside, {:.2} inside", share(0.15, 0.85), share(-0.85, -0.15));
        let edge = plan.color_blocks.iter().flat_map(|b| b.stitches.iter()).any(|s| s.source == 1 && s.tags.has(Tags::SATIN_COLUMN));
        let notes = &prepared.notes[&1];
        assert_eq!(notes.iter().any(|n| n.contains("takes the place")), replaced, "{notes:?}");
        if own.contains("satin_edge") {
            assert_eq!(edge, !replaced, "{own}: the fill's own edge");
        }
    }
}

/// With the fill above the line that traces it (the two layers the wrong way round), the line
/// says so instead of joining some other fill it brushes past.
#[test]
fn joining_line_below_its_own_fill_says_so() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect x="100" y="40" width="100" height="62" style="fill:#8a8b8e;stroke:none"/>
<path d="M 100,150 A 50,50 0 0 1 200,150 A 50,50 0 0 1 100,150 Z" style="fill:none;stroke:#7aaed5;stroke-width:7.56" inkstitch:satin_column="True" inkstitch:satin_join_fill="True"/>
<path d="M 100,150 A 50,50 0 0 1 200,150 A 50,50 0 0 1 100,150 Z" style="fill:#7aaed5;stroke:none"/>
</svg>"##;
    let d = svg_input::load_svg(svg, "t").unwrap();
    let (_, _, prepared) = inkstitch_core::prepare::generate(&d);
    let notes = &prepared.notes[&1];
    assert!(notes.iter().any(|n| n.contains("is above it")) && !notes.iter().any(|n| n.contains("Joins the fill")), "{notes:?}");
}

/// A stroke aligned inside the outline (Affinity's setting) is sewn inside it.
#[test]
fn stroke_aligned_inside_is_sewn_inside() {
    use inkstitch_core::design::StrokeAlignment;
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect x="40" y="40" width="200" height="160" style="fill:#7aaed5;stroke:#005595;stroke-width:7.559" inkstitch:satin_column="True"/>
</svg>"##;
    let px = inkstitch_core::PIXELS_PER_MM;
    let size = |d: &inkstitch_core::Design| {
        let (plan, issues, _) = inkstitch_core::prepare::generate(d);
        assert!(issues.is_empty(), "{issues:?}");
        let pts: Vec<_> = plan
            .color_blocks
            .iter()
            .flat_map(|b| b.stitches.iter().map(|s| s.point()))
            .collect();
        let (x0, x1) = pts
            .iter()
            .fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.x), a.1.max(p.x)));
        ((x1 - x0) / px, plan.color_blocks.len())
    };
    let mut d = svg_input::load_svg(svg, "t").unwrap();
    let (centred, blocks) = size(&d);
    d.objects[0].stroke_alignment = StrokeAlignment::Inside;
    let (inside, blocks_inside) = size(&d);
    d.objects[0].stroke_alignment = StrokeAlignment::Outside;
    let (outside, _) = size(&d);
    let w = 200.0 / px;
    assert!(
        (centred - (w + 2.0)).abs() < 0.15,
        "centred {centred:.2} mm"
    );
    assert!((inside - w).abs() < 0.15, "inside {inside:.2} mm");
    assert!(
        (outside - (w + 4.0)).abs() < 0.15,
        "outside {outside:.2} mm"
    );
    assert_eq!(blocks, blocks_inside);
    let p = inkstitch_core::prepare::prepare(&d);
    assert!(
        p.notes[&0].iter().any(|n| n.contains("aligned outside")),
        "{:?}",
        p.notes
    );
}

/// The satin edge of an image-led pooled-edge fill uses the fill's two threads.
#[test]
fn satin_edge_of_an_image_led_fill_shares_its_threads() {
    use inkstitch_core::design::{Color, RasterImage};
    use inkstitch_core::geom::Affine;
    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect id="cloud" x="40" y="40" width="200" height="200" style="fill:#7aaed5;stroke:#7aaed5;stroke-width:7.559" inkstitch:fill_method="pooled_edge_fill" inkstitch:pooled_edge_color="#005595" inkstitch:pooled_from_image="True" inkstitch:fill_satin_edge="True"/>
</svg>"##;
    let mut d = svg_input::load_svg(SVG, "t").unwrap();
    let (w, h) = (280usize, 280usize);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for j in 0..h {
        for i in 0..w {
            let inside = (40..240).contains(&i) && (40..240).contains(&j);
            rgb.extend_from_slice(&if inside {
                [90u8, 130, 180]
            } else {
                [232, 226, 212]
            });
        }
    }
    d.images.push(RasterImage {
        id: "img".into(),
        name: "painting".into(),
        hidden: true,
        width: w,
        height: h,
        rgb: std::sync::Arc::new(rgb),
        transform: Affine::IDENTITY,
    });
    let (plan, issues) = inkstitch_core::generate_stitch_plan(&d);
    assert!(issues.is_empty(), "{issues:?}");
    let dark = Color::new(0x00, 0x55, 0x95);
    let light = Color::new(0x7a, 0xae, 0xd5);
    let colours: Vec<Color> = plan.color_blocks.iter().map(|b| b.color).collect();
    assert_eq!(colours, vec![dark, light, dark], "{colours:?}");
    let reports = inkstitch_core::elements::explain::explain_design(&d);
    let notes = &reports[0].elements[0].notes;
    assert!(
        notes
            .iter()
            .any(|n| n.contains("in the fill's two threads")),
        "{notes:?}"
    );
}

/// Long and short: the edge's inner ends alternate between the full width
/// and the feathered depth, instead of varying at random.
#[test]
fn satin_edge_long_and_short_alternates() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<path d="M 40,40 L 240,40 L 240,200 L 40,200 Z M 120,120 L 120,160 L 160,160 L 160,120 Z" style="fill:#7aaed5;stroke:#005595;stroke-width:5.669" inkstitch:fill_satin_edge="True" inkstitch:fill_satin_edge_long_and_short="True"/>
</svg>"##;
    let d = svg_input::load_svg(svg, "t").unwrap();
    let px = inkstitch_core::PIXELS_PER_MM;
    let (plan, issues, _) = inkstitch_core::prepare::generate(&d);
    assert!(issues.is_empty(), "{issues:?}");
    let edge = &plan.color_blocks[1];
    let inner: Vec<f64> = edge.stitches.iter().map(|s| to_square_with_hole_edge(s.point()) / px).filter(|&v| v > 0.4).collect();
    // two depths: 0.75 mm (short) and 1.5 mm (long)
    let short = inner.iter().filter(|&&v| (v - 0.75).abs() < 0.1).count();
    let long = inner.iter().filter(|&&v| (v - 1.5).abs() < 0.1).count();
    assert!((short + long) as f64 > 0.9 * inner.len() as f64, "{short} short + {long} long of {}", inner.len());
    assert!(short > 50 && long > 50, "{short} short, {long} long");
    // and they alternate
    let alternations = inner.windows(2).filter(|w| (w[0] > 1.1) != (w[1] > 1.1)).count();
    assert!(alternations as f64 > 0.85 * (inner.len() - 1) as f64, "{alternations} alternations in {}", inner.len());
    let reports = inkstitch_core::elements::explain::explain_design(&d);
    assert!(reports[0].elements[0].notes.iter().any(|n| n.contains("alternate long and short")), "{:?}", reports[0].elements[0].notes);
}

/// Where the painting is all the dark thread, so is a two-thread border,
/// unless "Least of each thread" keeps some of the light one.
#[test]
fn two_tone_border_follows_an_all_dark_painting() {
    use inkstitch_core::design::{Color, RasterImage};
    use inkstitch_core::geom::Affine;
    let svg = |least: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect id="wash" x="40" y="40" width="200" height="200" style="fill:#7aaed5;stroke:none" inkstitch:fill_method="pooled_edge_fill" inkstitch:pooled_edge_color="#005595" inkstitch:pooled_from_image="True"/>
<rect id="edge" x="40" y="40" width="200" height="200" style="fill:none;stroke:#005595;stroke-width:7.5" inkstitch:satin_column="True" inkstitch:satin_two_tone="True" {least}/>
</svg>"##
        )
    };
    let (w, h) = (280usize, 280usize);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for j in 0..h {
        for i in 0..w {
            let inside = (40..240).contains(&i) && (40..240).contains(&j);
            rgb.extend_from_slice(&if inside { [0u8, 85, 149] } else { [232, 226, 212] });
        }
    }
    let rgb = std::sync::Arc::new(rgb);
    let light = Color::new(0x7a, 0xae, 0xd5);
    // light stitches in the border's outer half (outside the square): the light satin pass
    let light_in_border = |least: &str| {
        let mut d = svg_input::load_svg(&svg(least), "t").unwrap();
        d.images.push(RasterImage { id: "img".into(), name: "painting".into(), hidden: true, width: w, height: h, rgb: rgb.clone(), transform: Affine::IDENTITY });
        let (plan, issues) = inkstitch_core::generate_stitch_plan(&d);
        assert!(issues.is_empty(), "{issues:?}");
        plan.color_blocks
            .iter()
            .filter(|b| b.color == light)
            .flat_map(|b| b.stitches.iter())
            .filter(|s| {
                let p = s.point();
                !s.jump && (p.x < 39.0 || p.x > 241.0 || p.y < 39.0 || p.y > 241.0)
            })
            .count()
    };
    assert_eq!(light_in_border(""), 0);
    assert!(light_in_border(r#"inkstitch:satin_two_tone_least_percent="15""#) > 20);
}

/// The converse: where the painting (and so the fill) is the light thread
/// almost everywhere, a two-thread border is light too.
#[test]
fn two_tone_border_follows_a_light_painting() {
    use inkstitch_core::design::{Color, RasterImage};
    use inkstitch_core::geom::Affine;
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect id="wash" x="40" y="40" width="200" height="200" style="fill:#7aaed5;stroke:none" inkstitch:fill_method="pooled_edge_fill" inkstitch:pooled_edge_color="#005595" inkstitch:pooled_from_image="True"/>
<rect id="edge" x="40" y="40" width="200" height="200" style="fill:none;stroke:#005595;stroke-width:7.5" inkstitch:satin_column="True" inkstitch:satin_two_tone="True"/>
</svg>"##;
    let (w, h) = (280usize, 280usize);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for j in 0..h {
        for i in 0..w {
            let inside = (40..240).contains(&i) && (40..240).contains(&j);
            rgb.extend_from_slice(&if inside { [0x7au8, 0xae, 0xd5] } else { [232, 226, 212] });
        }
    }
    let mut d = svg_input::load_svg(svg, "t").unwrap();
    d.images.push(RasterImage { id: "img".into(), name: "painting".into(), hidden: true, width: w, height: h, rgb: std::sync::Arc::new(rgb), transform: Affine::IDENTITY });
    let (plan, issues) = inkstitch_core::generate_stitch_plan(&d);
    assert!(issues.is_empty(), "{issues:?}");
    let dark = Color::new(0x00, 0x55, 0x95);
    // dark stitches in the border's outer half (outside the square): the dark satin pass
    let dark_in_border = plan.color_blocks.iter().filter(|b| b.color == dark).flat_map(|b| b.stitches.iter()).filter(|s| {
        let p = s.point();
        !s.jump && (p.x < 39.0 || p.x > 241.0 || p.y < 39.0 || p.y > 241.0)
    }).count();
    assert_eq!(dark_in_border, 0, "dark satin stitches on a light painting");
}

/// The first (light) pass travels between its V's down the middle of the
/// satin, where the dark V's cover it, never along the outer edge.
#[test]
fn two_tone_first_pass_travels_under_the_other_thread() {
    use inkstitch_core::design::{Color, RasterImage};
    use inkstitch_core::geom::Affine;
    use inkstitch_core::Tags;
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect id="wash" x="40" y="40" width="200" height="200" style="fill:#7aaed5;stroke:none" inkstitch:fill_method="pooled_edge_fill" inkstitch:pooled_edge_color="#005595" inkstitch:pooled_from_image="True"/>
<rect id="edge" x="40" y="40" width="200" height="200" style="fill:none;stroke:#005595;stroke-width:7.5" inkstitch:satin_column="True" inkstitch:satin_two_tone="True" inkstitch:satin_two_tone_snap_percent="0"/>
</svg>"##;
    // a painting from pale (left) to deep (right), so the threads mix
    let (w, h) = (280usize, 280usize);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for j in 0..h {
        for i in 0..w {
            let inside = (40..240).contains(&i) && (40..240).contains(&j);
            let t = (i as f64 - 40.0) / 200.0;
            let mix = |a: f64, b: f64| (a + (b - a) * t).round() as u8;
            rgb.extend_from_slice(&if inside { [mix(150.0, 20.0), mix(180.0, 80.0), mix(215.0, 150.0)] } else { [232, 226, 212] });
        }
    }
    let mut d = svg_input::load_svg(svg, "t").unwrap();
    d.images.push(RasterImage { id: "img".into(), name: "painting".into(), hidden: true, width: w, height: h, rgb: std::sync::Arc::new(rgb), transform: Affine::IDENTITY });
    let (plan, issues) = inkstitch_core::generate_stitch_plan(&d);
    assert!(issues.is_empty(), "{issues:?}");
    let light = Color::new(0x7a, 0xae, 0xd5);
    let px = inkstitch_core::PIXELS_PER_MM;
    // the satin's own travel stitches (tagged as satin but not as an edge point), outside the fill
    let outer_dist = |p: inkstitch_core::Point| (p.x - 36.25).abs().min((p.x - 243.75).abs()).min((p.y - 36.25).abs()).min((p.y - 243.75).abs());
    let travel: Vec<_> = plan.color_blocks.iter().filter(|b| b.color == light).flat_map(|b| b.stitches.iter())
        .filter(|s| s.tags == Tags::SATIN_COLUMN && outer_dist(s.point()) < 2.0 * px).collect();
    assert!(travel.len() > 10, "{} travel stitches", travel.len());
    let on_edge = travel.iter().filter(|s| outer_dist(s.point()) < 0.3 * px).count();
    assert!(on_edge * 10 < travel.len(), "{on_edge} of {} light travel stitches on the outer edge", travel.len());
}

/// A painted wash with a dark vein, as one pigment at two strengths (Wine on
/// paper), and a fill in Pink and Wine reading it, with the vein drawn as a
/// line on top and a satin border along the outline.
fn veined_wash(ignore_above: bool) -> inkstitch_core::Design {
    use inkstitch_core::design::RasterImage;
    use inkstitch_core::geom::Affine;
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect id="wing" x="40" y="40" width="200" height="200" style="fill:#fcbed2;stroke:none" inkstitch:fill_method="pooled_edge_fill" inkstitch:pooled_edge_color="#872a39" inkstitch:pooled_from_image="True" inkstitch:fill_underlay="False" inkstitch:pooled_image_ignore_above="{}"/>
<path id="vein" d="M 140,60 L 140,220" style="fill:none;stroke:#000000;stroke-width:1"/>
<rect id="border" x="40" y="40" width="200" height="200" style="fill:none;stroke:#872a39;stroke-width:7.5" inkstitch:satin_column="True"/>
</svg>"##,
        if ignore_above { "True" } else { "False" }
    );
    let mut d = svg_input::load_svg(&svg, "t").unwrap();
    let lin = |c: f64| { let v = c / 255.0; if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } };
    let enc = |l: f64| ((if l <= 0.0031308 { 12.92 * l } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }).clamp(0.0, 1.0) * 255.0).round() as u8;
    let paper = [232.0, 226.0, 212.0];
    let wine = [135.0, 42.0, 57.0];
    // the pigment at a strength: paper × (wine / paper)^strength, in linear light
    let paint = |s: f64| -> [u8; 3] { std::array::from_fn(|k| enc(lin(paper[k]) * (lin(wine[k]) / lin(paper[k])).powf(s))) };
    let (w, h) = (280usize, 280usize);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for j in 0..h {
        for i in 0..w {
            let inside = (40..240).contains(&i) && (40..240).contains(&j);
            let vein = (138..=142).contains(&i) && (60..220).contains(&j);
            let c = if !inside { paint(0.0) } else if vein { paint(1.0) } else { paint(0.12) };
            rgb.extend_from_slice(&c);
        }
    }
    d.images.push(RasterImage { id: "img".into(), name: "painting".into(), hidden: true, width: w, height: h, rgb: std::sync::Arc::new(rgb), transform: Affine::IDENTITY });
    d
}

/// Wine stitches of the fill (its first block, the rim colour) in the whole plan.
fn fill_wine(d: &inkstitch_core::Design) -> usize {
    let (plan, issues) = inkstitch_core::generate_stitch_plan(d);
    assert!(issues.is_empty(), "{issues:?}");
    let block = &plan.color_blocks[0];
    assert_eq!(block.color, inkstitch_core::design::Color::new(0x87, 0x2a, 0x39));
    block.stitches.len()
}

#[test]
fn pooled_fill_ignores_the_image_under_objects_on_top() {
    use inkstitch_core::stitches::image_density::{density_map, DensityParams};
    use inkstitch_core::Point;
    let masked = veined_wash(true);
    // the mask covers the drawn vein, not the border along the outline
    let mask = inkstitch_core::prepare::density_mask_for(&masked, 0).expect("a mask");
    let g = inkstitch_core::prepare::density_mask_geometry(&mask).unwrap();
    let has = |x: f64, y: f64| g.contains(&inkstitch_core::kernel::point(Point::new(x, y)).unwrap()).unwrap();
    assert!(has(140.0, 140.0) && has(142.0, 140.0));
    assert!(!has(42.0, 140.0) && !has(120.0, 140.0));

    // the share of Wine the painting asks for: on the vein, and in the plain wash
    let square = inkstitch_core::kernel::polygon(&[Point::new(40.0, 40.0), Point::new(240.0, 40.0), Point::new(240.0, 240.0), Point::new(40.0, 240.0), Point::new(40.0, 40.0)], &[]).unwrap();
    let params = DensityParams {
        light: inkstitch_core::design::Color::new(0xfc, 0xbe, 0xd2),
        dark: inkstitch_core::design::Color::new(0x87, 0x2a, 0x39),
        detail: inkstitch_core::PIXELS_PER_MM,
        contrast: 1.0,
        lightness: 0.0,
        overlap: 0.0,
        light_is_paper: false,
    };
    let img = &masked.images[0];
    let read = |ignore: Option<&inkstitch_core::kernel::Geometry>| {
        let map = density_map(img, &square, &square, ignore, &params).unwrap().unwrap();
        (map.at(Point::new(140.0, 140.0)), map.at(Point::new(100.0, 140.0)), map.stats.masked)
    };
    let (vein, wash, none) = read(None);
    assert!(vein > wash + 0.25, "without: vein {vein:.2}, wash {wash:.2}");
    assert_eq!(none, 0);
    let (vein, wash, masked_px) = read(Some(&g));
    assert!((vein - wash).abs() < 0.05, "with: vein {vein:.2}, wash {wash:.2}");
    assert!(masked_px > 0);

    // and the stitches follow: less Wine in the fill with the option on
    let (with, without) = (fill_wine(&masked), fill_wine(&veined_wash(false)));
    assert!(with < without, "Wine stitches with {with}, without {without}");

    let reports = inkstitch_core::elements::explain::explain_design(&masked);
    let notes: Vec<&String> = reports[0].elements.iter().flat_map(|e| &e.notes).collect();
    assert!(notes.iter().any(|n| n.contains("lies under objects sewn on top")), "{notes:?}");
}

/// Lettering laid out by the host replaces the line that carries it: its
/// glyphs' stitches belong to that line, its trim comes after the last letter,
/// and the line itself is not sewn.
#[test]
fn lettering_is_sewn_in_place_of_its_line() {
    use inkstitch_core::design::{Lettering, Paint, SourceObject};
    use inkstitch_core::geom::{Point, SubPath};
    let line = |x0: f64, x1: f64, y: f64| SubPath { nodes: vec![[Point::new(x0, y); 3], [Point::new(x1, y); 3]], closed: false, closed_absolute: false };
    let black = Some(Paint::Solid(inkstitch_core::design::Color::BLACK));
    let glyph = |x: f64| SourceObject { id: "font-path".into(), path: vec![line(x, x + 30.0, 50.0)], stroke: black.clone(), stroke_width: 1.0, ..Default::default() };
    let mut anchor = SourceObject { id: "anchor".into(), path: vec![line(0.0, 200.0, 50.0)], stroke: black.clone(), stroke_width: 1.0, ..Default::default() };
    anchor.params.insert("lettering".into(), "True".into());
    anchor.params.insert("trim_after".into(), "True".into());
    anchor.lettering = Some(std::sync::Arc::new(Lettering { objects: vec![glyph(0.0), glyph(60.0)], notes: vec!["Lettering in Test".into()], warnings: Vec::new() }));
    let other = SourceObject { id: "after".into(), path: vec![line(0.0, 100.0, 150.0)], stroke: black.clone(), stroke_width: 1.0, ..Default::default() };
    let design = Design { objects: vec![anchor, other], ..Default::default() };

    let p = prepare(&design);
    assert_eq!(p.origin, vec![0, 0, 1]);
    assert_eq!(p.design.objects[0].id, "anchor");
    assert!(!p.design.objects[0].params.contains_key("trim_after"));
    assert_eq!(p.design.objects[1].params.get("trim_after").map(String::as_str), Some("True"));

    let (plan, issues, _) = inkstitch_core::prepare::generate(&design);
    assert!(issues.is_empty(), "{issues:?}");
    let stitches: Vec<_> = plan.color_blocks.iter().flat_map(|b| b.stitches.iter()).filter(|s| !s.jump).collect();
    // the glyphs only (no stitch along the whole 200 px line), then the other object
    assert!(stitches.iter().filter(|s| s.source == 0).all(|s| s.point().x <= 90.0 + 1e-6));
    assert!(stitches.iter().any(|s| s.source == 1));

    let reports = inkstitch_core::elements::explain::explain_design(&design);
    assert_eq!(reports[0].elements[0].title, "Lettering in Test");
    assert!(reports[0].notes.iter().any(|n| n.contains("Trims the thread after the lettering")));
    // without a layout the line is still not sewn as a line
    let mut bare = design.clone();
    bare.objects[0].lettering = None;
    assert!(inkstitch_core::elements::kinds_for_object(&bare.objects[0], 1.0).is_empty());
}

/// Basting under each part (ours): a locked, trimmed line just inside each
/// separate part, so no basting or jump thread is left in a gap; a part too
/// narrow to hide a line gets none.
/// A closed satin border (a loop) covers all the way round: the basting
/// inside it does not dip where the satin's ends meet.
#[test]
fn basting_inside_a_closed_satin_border_is_smooth() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<circle cx="190" cy="190" r="100" style="fill:#7aaed5;stroke:#1a5a9a;stroke-width:11.34" inkstitch:satin_column="True"/>
</svg>"##;
    let mut d = svg_input::load_svg(svg, "t").unwrap();
    d.metadata.basting = inkstitch_core::design::Basting::Islands;
    d.metadata.basting_margin_mm = -1.0;
    let p = prepare(&d);
    let b = &p.design.objects[0];
    assert_eq!(p.origin[0], usize::MAX);
    let r: Vec<f64> = b.path[0].nodes.iter().map(|n| n[1].distance(inkstitch_core::Point::new(190.0, 190.0))).collect();
    let (lo, hi) = r.iter().fold((f64::MAX, f64::MIN), |a, &x| (a.0.min(x), a.1.max(x)));
    assert!(hi - lo < 0.3 * inkstitch_core::PIXELS_PER_MM, "radius {lo:.1}..{hi:.1}");
}

#[test]
fn basting_under_each_part() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect x="40" y="40" width="60" height="60" style="fill:#7aaed5;stroke:none"/>
<rect x="200" y="40" width="60" height="60" style="fill:#7aaed5;stroke:none"/>
<rect x="40" y="200" width="2" height="60" style="fill:#7aaed5;stroke:none"/>
</svg>"##;
    let mut d = svg_input::load_svg(svg, "t").unwrap();
    d.metadata.basting = inkstitch_core::design::Basting::Islands;
    d.metadata.basting_margin_mm = -1.0;
    let p = prepare(&d);
    let px = inkstitch_core::PIXELS_PER_MM;
    // a covered line in each square, and one along the middle of the thin sliver; then the three objects
    assert_eq!(p.origin, vec![usize::MAX, usize::MAX, usize::MAX, 0, 1, 2]);
    let bastes = &p.design.objects[..3];
    assert!(bastes.iter().all(|b| !b.params.contains_key("ties")), "all locked: they stay in");
    assert!(bastes.iter().all(|b| b.params.get("trim_after").map(String::as_str) == Some("True")));
    let middle: Vec<_> = bastes.iter().filter(|b| !b.path[0].closed).collect();
    assert_eq!(middle.len(), 1, "one line along the sliver");
    assert_eq!(middle[0].params.get("running_stitch_length_mm").map(String::as_str), Some("1.5"));
    let pts: Vec<_> = middle[0].path[0].nodes.iter().map(|n| n[1]).collect();
    // along the middle of the 2 px wide sliver at x = 40..42, most of its length
    assert!(pts.iter().all(|q| q.x > 40.0 && q.x < 42.0 && q.y > 199.9 && q.y < 260.1), "inside the sliver: {pts:?}");
    assert!(pts.iter().filter(|q| (q.x - 41.0).abs() < 0.05).count() > pts.len() * 9 / 10, "along its middle");
    let (y0, y1) = pts.iter().fold((f64::MAX, f64::MIN), |a, q| (a.0.min(q.y), a.1.max(q.y)));
    assert!(y1 - y0 > 50.0, "{y0:.1}..{y1:.1}");
    let inside: Vec<_> = bastes.iter().filter(|b| b.path[0].closed).collect();
    assert_eq!(inside.len(), 2);
    for (x0, x1) in [(40.0, 100.0), (200.0, 260.0)] {
        let b = inside.iter().find(|b| b.path[0].nodes.iter().any(|n| (n[1].x - x0).abs() < 2.0 * px)).expect("a line in each square");
        assert_eq!(b.path.len(), 1);
        assert_eq!(b.params.get("trim_after").map(String::as_str), Some("True"));
        let pts: Vec<_> = b.path[0].nodes.iter().map(|n| n[1]).collect();
        let (lo, hi) = pts.iter().fold((f64::MAX, f64::MIN), |a, q| (a.0.min(q.x), a.1.max(q.x)));
        // 1 mm inside one of the squares (each part's line in its own square)
        assert!(pts.iter().all(|q| q.y > 40.0 && q.y < 100.0), "{pts:?}");
        assert!((lo - (x0 + px)).abs() < 0.1 * px && (hi - (x1 - px)).abs() < 0.1 * px, "{lo:.1}..{hi:.1}");
    }
    assert!(p.design_notes.iter().any(|n| n.contains("(2;") && n.contains("letters (1;") && n.contains("trimmed")), "{:?}", p.design_notes);
    let (plan, issues, _) = inkstitch_core::prepare::generate(&d);
    assert!(issues.is_empty(), "{issues:?}");
    // a trim after each baste: no thread runs from one square to the other unsewn
    assert!(plan.color_blocks.iter().flat_map(|b| b.stitches.iter()).filter(|s| s.trim).count() >= 2);
}

/// `basting` = False leaves an object out: the basting is worked out from
/// the others only.
#[test]
fn objects_can_be_left_out_of_basting() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect x="40" y="40" width="60" height="60" style="fill:#7aaed5;stroke:none"/>
<rect x="200" y="40" width="60" height="60" style="fill:#7aaed5;stroke:none" inkstitch:basting="False"/>
</svg>"##;
    let mut d = svg_input::load_svg(svg, "t").unwrap();
    for mode in [inkstitch_core::design::Basting::Islands, inkstitch_core::design::Basting::Box, inkstitch_core::design::Basting::Outline] {
        d.metadata.basting = mode;
        d.metadata.basting_margin_mm = if mode == inkstitch_core::design::Basting::Islands { -1.0 } else { 2.0 };
        let p = prepare(&d);
        let bastes: Vec<_> = p.design.objects.iter().zip(&p.origin).filter(|(_, &o)| o == usize::MAX).map(|(b, _)| b).collect();
        assert_eq!(bastes.len(), 1, "{mode:?}");
        let xs: Vec<f64> = bastes[0].path.iter().flat_map(|sp| sp.nodes.iter().map(|n| n[1].x)).collect();
        // only around the first square
        assert!(xs.iter().all(|&x| x < 120.0), "{mode:?}: {xs:?}");
        assert!(p.design_notes.iter().any(|n| n.contains("One object is left out")), "{:?}", p.design_notes);
    }
}

/// The satin edge's underlay stays in the outer part of its width, which
/// every stitch covers (its inner ends vary by the feather).
#[test]
fn satin_edge_underlay_stays_where_the_edge_always_covers() {
    use inkstitch_core::plan::Tags;
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<circle cx="190" cy="190" r="100" style="fill:#7aaed5;stroke:#1a5a9a;stroke-width:11.34" inkstitch:fill_satin_edge="True"
  inkstitch:fill_satin_edge_center_walk_underlay="True" inkstitch:fill_satin_edge_contour_underlay="True" inkstitch:fill_satin_edge_zigzag_underlay="True"/>
</svg>"##;
    let d = svg_input::load_svg(svg, "t").unwrap();
    let (plan, issues, _) = inkstitch_core::prepare::generate(&d);
    assert!(issues.is_empty(), "{issues:?}");
    let px = inkstitch_core::PIXELS_PER_MM;
    let depth = |s: &inkstitch_core::plan::Stitch| (100.0 - s.point().distance(inkstitch_core::Point::new(190.0, 190.0))) / px;
    for (tag, lo, hi) in [(Tags::SATIN_CENTER_WALK, 0.5, 1.0), (Tags::SATIN_CONTOUR_UNDERLAY, 0.25, 1.25), (Tags::SATIN_ZIGZAG_UNDERLAY, 0.1, 1.4)] {
        let ds: Vec<f64> = plan.color_blocks.iter().flat_map(|b| b.stitches.iter()).filter(|s| s.tags.has(tag) && !s.jump).map(depth).collect();
        assert!(ds.len() > 20, "{tag:?}: {} stitches", ds.len());
        let (a, b) = ds.iter().fold((f64::MAX, f64::MIN), |acc, &x| (acc.0.min(x), acc.1.max(x)));
        // 3 mm edge, feather 50 %: every stitch reaches 1.5 mm in
        assert!(a >= lo && b <= hi, "{tag:?}: {a:.2}..{b:.2} mm in");
    }
}

/// The satin edge takes its own pull compensation: sewn that much wider
/// (here outside the outline, which the fabric then pulls back to).
#[test]
fn satin_edge_pull_compensation() {
    let reach = |comp: &str| {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<circle cx="190" cy="190" r="100" style="fill:#7aaed5;stroke:#1a5a9a;stroke-width:11.34" inkstitch:fill_satin_edge="True" inkstitch:fill_satin_edge_pull_compensation_mm="{comp}"/>
</svg>"##
        );
        let d = svg_input::load_svg(&svg, "t").unwrap();
        let (plan, issues, _) = inkstitch_core::prepare::generate(&d);
        assert!(issues.is_empty(), "{issues:?}");
        let c = inkstitch_core::Point::new(190.0, 190.0);
        plan.color_blocks.iter().flat_map(|b| b.stitches.iter()).map(|s| s.point().distance(c)).fold(0.0, f64::max)
    };
    let px = inkstitch_core::PIXELS_PER_MM;
    let (plain, comp) = (reach(""), reach("0.3"));
    assert!(((comp - plain) / px - 0.3).abs() < 0.05, "{:.2} mm wider", (comp - plain) / px);
}

/// An object inside an Affinity warp group (which the bridge marks, as the warp itself cannot be
/// read) is flagged in the issues and in its report, and still sewn.
#[test]
fn a_warped_object_is_flagged() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<circle cx="190" cy="190" r="60" style="fill:#7aaed5;stroke:none"/>
<circle cx="300" cy="190" r="30" style="fill:#d57a7a;stroke:none"/>
</svg>"##;
    let mut d = svg_input::load_svg(svg, "t").unwrap();
    d.objects[1].params.insert(inkstitch_core::prepare::WARPED_BY.to_string(), "Cheek Warp".to_string());
    let (plan, issues, _) = inkstitch_core::prepare::generate(&d);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].id, d.objects[1].id);
    assert!(issues[0].message.contains("\u{201c}Cheek Warp\u{201d} warps this"), "{}", issues[0].message);
    assert_eq!(plan.color_blocks.len(), 2);
    let reports = inkstitch_core::elements::explain::explain_design(&d);
    assert!(reports[0].elements.iter().all(|e| e.warnings.is_empty()));
    assert!(reports[1].elements[0].warnings[0].contains("sewn unwarped"), "{:?}", reports[1].elements[0].warnings);
}

/// A satin line along part of a fill's edge joins the fill: its side facing the fill has inner
/// ends at varied depths while the outer side stays smooth, and along the line the fill reaches
/// only just under the shortest ends (here past its own edge), knock-out or not. Elsewhere the
/// fill keeps its edge. Either drawing direction.
#[test]
fn satin_line_joins_the_fill_below() {
    use inkstitch_core::plan::Tags;
    let px = inkstitch_core::PIXELS_PER_MM;
    for path in ["M 100,110 L 100,200 L 190,200", "M 190,200 L 100,200 L 100,110"] {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect x="100" y="100" width="100" height="100" style="fill:#7aaed5;stroke:none"/>
<path d="{path}" style="fill:none;stroke:#7aaed5;stroke-width:5.67" inkstitch:satin_column="True" inkstitch:satin_join_fill="True" inkstitch:center_walk_underlay="True"/>
</svg>"##
        );
        let mut d = svg_input::load_svg(&svg, "t").unwrap();
        d.metadata.knockout = true;
        d.metadata.knockout_overlap_mm = 0.2;
        let (plan, issues, prepared) = inkstitch_core::prepare::generate(&d);
        assert!(issues.is_empty(), "{issues:?}");
        let notes = &prepared.notes;
        assert!(notes.get(&1).is_some_and(|n| n.iter().any(|t| t.contains("Joins the fill"))), "{notes:?}");
        assert!(notes.get(&0).is_some_and(|n| n.iter().any(|t| t.contains("Joined by"))), "{notes:?}");
        let stitches = |src: u32| plan.color_blocks.iter().flat_map(|b| b.stitches.iter()).filter(move |s| s.source == src && !s.jump).copied().collect::<Vec<_>>();
        // along the left edge, away from the corner and the line's start
        let along = |s: &inkstitch_core::plan::Stitch| s.y > 125.0 && s.y < 185.0 && s.x < 120.0;
        let top = stitches(1).into_iter().filter(|s| along(s) && s.tags.has(Tags::SATIN_COLUMN) && !s.tags.has(Tags::SATIN_CENTER_WALK)).collect::<Vec<_>>();
        let inner: Vec<f64> = top.iter().filter(|s| s.x > 100.0).map(|s| (s.x - 100.0) / px).collect();
        let outer: Vec<f64> = top.iter().filter(|s| s.x < 100.0).map(|s| (100.0 - s.x) / px).collect();
        let range = |v: &[f64]| v.iter().fold((f64::MAX, f64::MIN), |a, &x| (a.0.min(x), a.1.max(x)));
        let (ia, ib) = range(&inner);
        let (oa, ob) = range(&outer);
        assert!(inner.len() > 20 && outer.len() > 20, "{path}: {} inner, {} outer", inner.len(), outer.len());
        // 1.5 mm satin, feather 50 %: inner ends between the line and 0.75 mm in; outer ends at 0.75 mm
        assert!(ia < 0.15 && ib > 0.6 && ib < 0.85, "{path}: inner ends {ia:.2}..{ib:.2} mm");
        assert!(ob - oa < 0.1 && (oa - 0.75).abs() < 0.1, "{path}: outer ends {oa:.2}..{ob:.2} mm");
        // the centre walk runs in the part every stitch covers (outside the line, here)
        let walk: Vec<f64> = stitches(1).iter().filter(|s| along(s) && s.tags.has(Tags::SATIN_CENTER_WALK)).map(|s| (s.x - 100.0) / px).collect();
        assert!(!walk.is_empty() && walk.iter().all(|&x| x < -0.2 && x > -0.6), "{path}: walk at {walk:?}");
        // the fill: 0.2 mm past its edge along the line, not cut by knock-out; its own edge elsewhere
        let fill = stitches(0);
        let left = fill.iter().filter(|s| along(s)).map(|s| s.x).fold(f64::MAX, f64::min);
        assert!(((100.0 - left) / px - 0.2).abs() < 0.08, "{path}: fill reaches {:.2} mm past its edge", (100.0 - left) / px);
        let right = fill.iter().filter(|s| s.y > 125.0 && s.y < 185.0).map(|s| s.x).fold(f64::MIN, f64::max);
        assert!((right - 200.0).abs() < 0.3, "{path}: right edge at {right:.2}");
        let top_edge = fill.iter().filter(|s| s.x > 120.0 && s.x < 180.0).map(|s| s.y).fold(f64::MAX, f64::min);
        assert!((top_edge - 100.0).abs() < 0.3, "{path}: top edge at {top_edge:.2}");
    }
}

/// A closed line all the way round a fill joins it too: ragged towards the fill, smooth outside,
/// whichever way the line turns and wherever it starts, and the fill reaches only just under the
/// shortest inner ends all round.
#[test]
fn closed_satin_line_joins_the_fill_below() {
    use inkstitch_core::plan::Tags;
    let px = inkstitch_core::PIXELS_PER_MM;
    let circle = |cw: bool| format!("M 100,150 A 50,50 0 0 {0} 200,150 A 50,50 0 0 {0} 100,150 Z", cw as u8);
    for (cw, fill_cw) in [(true, true), (false, false), (true, false), (false, true)] {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<path d="{}" style="fill:#7aaed5;stroke:none"/>
<path d="{}" style="fill:none;stroke:#7aaed5;stroke-width:7.56" inkstitch:satin_column="True" inkstitch:satin_join_fill="True"/>
</svg>"##,
            circle(fill_cw),
            circle(cw)
        );
        let mut d = svg_input::load_svg(&svg, "t").unwrap();
        d.metadata.knockout = true;
        let (plan, issues, prepared) = inkstitch_core::prepare::generate(&d);
        assert!(issues.is_empty(), "{issues:?}");
        assert!(prepared.notes.get(&1).is_some_and(|n| n.iter().any(|t| t.contains("Joins the fill"))), "{:?}", prepared.notes);
        // how far each stitch lies outside the circle, in mm
        let out = |src: u32, tag: Option<Tags>| {
            plan.color_blocks
                .iter()
                .flat_map(|b| b.stitches.iter())
                .filter(|s| s.source == src && !s.jump && tag.is_none_or(|t| s.tags.has(t)))
                .map(|s| ((s.x - 150.0).hypot(s.y - 150.0) - 50.0) / px)
                .collect::<Vec<_>>()
        };
        let top = out(1, Some(Tags::SATIN_COLUMN));
        let share = |f: &dyn Fn(f64) -> bool| top.iter().filter(|&&r| f(r)).count() as f64 / top.len() as f64;
        // 2 mm satin, feather 50 %: outer ends at 1 mm, inner ends anywhere from the line to 1 mm in
        assert!(share(&|r| (r - 1.0).abs() < 0.1) > 0.4, "{cw} {fill_cw}: {:.2} of the ends are on the outer edge", share(&|r| (r - 1.0).abs() < 0.1));
        assert!(share(&|r| r > 0.15 && r < 0.85) < 0.05, "{cw} {fill_cw}: {:.2} of the ends stop short of the outer edge", share(&|r| r > 0.15 && r < 0.85));
        assert!(share(&|r| r < -0.15 && r > -0.85) > 0.2, "{cw} {fill_cw}: the inner ends do not vary");
        // the fill reaches 0.2 mm past the line all round
        let fill = plan.color_blocks.iter().flat_map(|b| b.stitches.iter()).filter(|s| s.source == 0 && !s.jump).collect::<Vec<_>>();
        for q in 0..12 {
            let (sin, cos) = (q as f64 * std::f64::consts::TAU / 12.0).sin_cos();
            let far = fill.iter().map(|s| ((s.x - 150.0) * cos + (s.y - 150.0) * sin - 50.0) / px).fold(f64::MIN, f64::max);
            assert!((far - 0.2).abs() < 0.12, "{cw} {fill_cw}: the fill reaches {far:.2} mm past the line at {}°", q * 30);
        }
    }
}

/// "Cut holes where covered by fills only": a fill is cut where a fill above covers it, not where
/// a satin does (satins stack well on a fill). Cut by anything, both cut it.
#[test]
fn knockout_by_fills_only() {
    for by in ["", "fills"] {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect x="100" y="100" width="150" height="150" style="fill:#a9dd76;stroke:none" inkstitch:knockout_by="{by}"/>
<path d="M 120,140 L 230,140" style="fill:none;stroke:#2a7a2a;stroke-width:11.34" inkstitch:satin_column="True"/>
<circle cx="175" cy="210" r="25" style="fill:#ffffff;stroke:none"/>
</svg>"##
        );
        let mut d = svg_input::load_svg(&svg, "t").unwrap();
        d.metadata.knockout = true;
        d.metadata.knockout_overlap_mm = 0.4;
        let (plan, issues, prepared) = inkstitch_core::prepare::generate(&d);
        assert!(issues.is_empty(), "{issues:?}");
        let fill: Vec<inkstitch_core::Point> =
            plan.color_blocks.iter().flat_map(|b| b.stitches.iter()).filter(|s| s.source == 0 && !s.jump).map(|s| s.point()).collect();
        // under the middle of the satin (3 mm wide) and of the circle
        let under_satin = fill.iter().filter(|p| p.x > 140.0 && p.x < 210.0 && (p.y - 140.0).abs() < 2.0).count();
        let under_circle = fill.iter().filter(|p| p.distance(inkstitch_core::Point::new(175.0, 210.0)) < 15.0).count();
        assert_eq!(under_circle, 0, "by {by:?}: fill under the circle");
        if by == "fills" {
            assert!(under_satin > 10, "by fills: {under_satin} fill stitches under the satin");
            assert!(prepared.notes[&0].iter().any(|n| n.starts_with("Knock-out (by fills only)") && !n.contains("Object 2")), "{:?}", prepared.notes[&0]);
        } else {
            assert_eq!(under_satin, 0, "by anything: fill under the satin");
        }
    }
}

/// A relief fill over a depth image of a dome (top off-centre): its rows run round the top
/// (across the way down), cover the shape, and the explanation says so. With no depth layer it is
/// sewn as tatami and says why.
#[test]
fn relief_fill_wraps_round_a_dome() {
    use inkstitch_core::design::RasterImage;
    use inkstitch_core::geom::Affine;
    use inkstitch_core::Point;
    let px = inkstitch_core::PIXELS_PER_MM;
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<rect x="40" y="40" width="150" height="150" style="fill:#a9dd76;stroke:none" inkstitch:fill_method="relief_fill" inkstitch:fill_underlay="False"/>
</svg>"##;
    let top = Point::new(95.0, 105.0);
    let dome = |with_image: bool| {
        let mut d = svg_input::load_svg(svg, "t").unwrap();
        if with_image {
            // one image pixel per document pixel: brightness falls off with the square of the distance
            let (w, h) = (230usize, 230usize);
            let mut rgb = Vec::with_capacity(w * h * 3);
            for j in 0..h {
                for i in 0..w {
                    let r = Point::new(i as f64 + 0.5, j as f64 + 0.5).distance(top);
                    let v = (255.0 * (1.0 - (r / 200.0).powi(2))).clamp(0.0, 255.0) as u8;
                    rgb.extend_from_slice(&[v, v, v]);
                }
            }
            d.images.push(RasterImage { id: "d".into(), name: "dome depth".into(), hidden: true, width: w, height: h, rgb: std::sync::Arc::new(rgb), transform: Affine::IDENTITY });
        }
        d
    };
    let d = dome(true);
    let t = std::time::Instant::now();
    let (plan, issues, _) = inkstitch_core::prepare::generate(&d);
    let took = t.elapsed();
    assert!(issues.is_empty(), "{issues:?}");
    let pts: Vec<Point> = plan.color_blocks.iter().flat_map(|b| b.stitches.iter()).filter(|s| !s.jump).map(|s| s.point()).collect();
    assert!(pts.len() > 500, "{} stitches", pts.len());
    // rows run round the top: long stitches away from the top are across the way to it
    let (mut round, mut all) = (0, 0);
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = a.distance(b);
        let mid = Point::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
        if len < 2.0 * px || mid.distance(top) < 5.0 * px {
            continue;
        }
        let (dx, dy) = ((b.x - a.x) / len, (b.y - a.y) / len);
        let r = mid.distance(top);
        let (rx, ry) = ((mid.x - top.x) / r, (mid.y - top.y) / r);
        all += 1;
        if (dx * rx + dy * ry).abs() < 0.3 {
            round += 1;
        }
    }
    assert!(all > 200 && round as f64 > 0.9 * all as f64, "{round} of {all} long stitches run round the top");
    // no gaps: every point well inside is near a stitch line
    let seg_dist = |p: Point| pts.windows(2).map(|w| {
        let (a, b) = (w[0], w[1]);
        let (vx, vy) = (b.x - a.x, b.y - a.y);
        let l2 = vx * vx + vy * vy;
        let t = if l2 > 0.0 { (((p.x - a.x) * vx + (p.y - a.y) * vy) / l2).clamp(0.0, 1.0) } else { 0.0 };
        Point::new(a.x + t * vx, a.y + t * vy).distance(p)
    }).fold(f64::MAX, f64::min);
    let mut worst: (f64, Point) = (0.0, top);
    for j in 0..25 {
        for i in 0..25 {
            let p = Point::new(50.0 + 130.0 * i as f64 / 24.0, 50.0 + 130.0 * j as f64 / 24.0);
            let d = seg_dist(p);
            if d > worst.0 {
                worst = (d, p);
            }
        }
    }
    assert!(worst.0 / px < 0.3, "a point lies {:.2} mm from the nearest stitch line, at {:?} ({:.1} mm from the top)", worst.0 / px, worst.1, worst.1.distance(top) / px);
    let reports = inkstitch_core::elements::explain::explain_design(&d);
    assert!(reports[0].elements[0].notes.iter().any(|n| n.starts_with("Relief: rows wrap round")), "{:?}", reports[0].elements[0].notes);
    eprintln!("relief fill of a 40 mm square: {} stitches in {took:?}", pts.len());
    // no depth layer
    let d = dome(false);
    let (plan, issues, _) = inkstitch_core::prepare::generate(&d);
    assert!(issues.is_empty() && !plan.color_blocks.is_empty(), "{issues:?}");
    let reports = inkstitch_core::elements::explain::explain_design(&d);
    assert!(reports[0].elements[0].warnings.iter().any(|w| w.contains("sewn as a tatami fill")), "{:?}", reports[0].elements[0].warnings);
}

/// A dashed satin line: dashes of the set length with the gaps stretched so the line starts and
/// ends on a dash, no needle point inside a gap, and no trims, jumps or lock stitches between the
/// dashes (one stitch spans each gap).
#[test]
fn dashed_satin() {
    use inkstitch_core::plan::Tags;
    let px = inkstitch_core::PIXELS_PER_MM;
    // 50 mm long, 1.5 mm wide, butt caps
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<path d="M 50,100 L 238.98,100" style="fill:none;stroke:#2a7a2a;stroke-width:5.67" inkstitch:satin_column="True" inkstitch:center_walk_underlay="True"
  inkstitch:satin_dashed="True" inkstitch:satin_dash_length_mm="3" inkstitch:satin_dash_gap_mm="1.5"/>
</svg>"##;
    let d = svg_input::load_svg(svg, "t").unwrap();
    let (plan, issues, prepared) = inkstitch_core::prepare::generate(&d);
    assert!(issues.is_empty(), "{issues:?}");
    let note = prepared.notes.get(&0).and_then(|n| n.iter().find(|t| t.starts_with("Dashed:"))).cloned().unwrap_or_default();
    assert!(note.starts_with("Dashed: 11 dashes of 3.0 mm, 1.7 mm apart"), "{note}");
    let spans = inkstitch_core::prepare::dash_spans(50.0 * px, 3.0 * px, 1.5 * px, false);
    assert_eq!(spans.len(), 11);
    assert!((spans[10].1 - 50.0 * px).abs() < 1e-6);
    let stitches: Vec<_> = plan.color_blocks.iter().flat_map(|b| b.stitches.iter()).collect();
    let jumps: Vec<(usize, f64, bool)> = stitches.iter().enumerate().filter(|(_, s)| s.jump || s.trim).map(|(k, s)| (k, (s.x - 50.0) / px, s.trim)).collect();
    assert!(jumps.iter().all(|&(k, _, trim)| k == 0 && !trim), "jumps or trims (index, mm, trim): {jumps:?}");
    assert_eq!(plan.color_blocks.len(), 1);
    // lock stitches only at the very start and end
    let locks: Vec<f64> = stitches.iter().filter(|s| s.tags.has(Tags::LOCK_STITCH)).map(|s| (s.x - 50.0) / px).collect();
    assert!(locks.iter().all(|&x| x < 3.5 || x > 46.5), "lock stitches between dashes at {locks:?} mm");
    // nothing sewn inside a gap (away from its ends)
    for w in spans.windows(2) {
        let (a, b) = (w[0].1 / px + 0.2, w[1].0 / px - 0.2);
        let inside: Vec<f64> = stitches.iter().map(|s| (s.x - 50.0) / px).filter(|&x| x > a && x < b).collect();
        assert!(inside.is_empty(), "needle points in the gap {a:.2}..{b:.2} mm: {inside:?}");
    }
    // satin across every dash
    for &(a, b) in &spans {
        let n = stitches.iter().filter(|s| s.tags.has(Tags::SATIN_COLUMN) && !s.tags.has(Tags::SATIN_CENTER_WALK)).filter(|s| (s.x - 50.0) / px > a / px && (s.x - 50.0) / px < b / px).count();
        assert!(n >= 10, "only {n} satin stitches in the dash {:.1}..{:.1} mm", a / px, b / px);
    }
}

#[test]
fn a_ring_can_start_right_where_it_is_nearest() {
    use inkstitch_core::plan::Tags;
    let px = inkstitch_core::PIXELS_PER_MM;
    // a running stitch ending down and to the right of a 1 mm wide ring of radius 10 mm,
    // whose path starts at 3 o'clock and runs round clockwise
    let svg = |ring_start_here: bool| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<metadata><inkstitch:inkstitch_svg_version>4</inkstitch:inkstitch_svg_version></metadata>
<path d="M 180,160 L 150,130" style="fill:none;stroke:#000000;stroke-width:0.26"/>
<path d="M 137.8,100 A 37.8,37.8 0 0 1 100,137.8 A 37.8,37.8 0 0 1 62.2,100 A 37.8,37.8 0 0 1 100,62.2 A 37.8,37.8 0 0 1 137.8,100 Z"
  style="fill:none;stroke:#000000;stroke-width:3.78" inkstitch:satin_column="True" inkstitch:center_walk_underlay="False" inkstitch:satin_ring_start_here="{}"/>
</svg>"##,
            if ring_start_here { "True" } else { "False" }
        )
    };
    let nearest = inkstitch_core::Point::new(100.0 + 37.8 * 50.0 / 58.31, 100.0 + 37.8 * 30.0 / 58.31);
    for on in [false, true] {
        let d = svg_input::load_svg(&svg(on), "t").unwrap();
        let (plan, issues, _) = inkstitch_core::prepare::generate(&d);
        assert!(issues.is_empty(), "{issues:?}");
        let ring: Vec<_> = plan.color_blocks.iter().flat_map(|b| b.stitches.iter()).filter(|s| s.source == 1).collect();
        let travel = ring.iter().filter(|s| s.tags.has(Tags::SATIN_COLUMN_UNDERLAY)).count();
        let top: Vec<_> = ring.iter().filter(|s| s.tags.has(Tags::SATIN_COLUMN) && !s.tags.has(Tags::LOCK_STITCH) && !s.tags.has(Tags::SATIN_COLUMN_UNDERLAY)).collect();
        let first = top.first().unwrap().point().distance(nearest) / px;
        let last = top.last().unwrap().point().distance(nearest) / px;
        if on {
            assert_eq!(travel, 0, "a run along the centre line to the ring's first node");
            assert!(first < 1.0 && last < 1.0, "the ring starts {first:.2} mm and ends {last:.2} mm from where it is nearest");
            // all the way round: the top stitches reach the far side
            let far = top.iter().map(|s| s.point().distance(nearest) / px).fold(0.0, f64::max);
            assert!(far > 19.0, "{far}");
        } else {
            // Ink/Stitch: reached by a run from the nearest point to 3 o'clock
            assert!(travel >= 2, "{travel}");
            assert!(first > 3.0, "{first}");
        }
        assert!(ring.iter().skip(1).all(|s| !s.jump && !s.trim));
    }
}

#[test]
fn relief_ignores_the_depth_under_objects_on_top() {
    use inkstitch_core::design::RasterImage;
    use inkstitch_core::geom::Affine;
    use inkstitch_core::stitches::relief_fill::{relief_depth, ReliefParams};
    use inkstitch_core::Point;
    let px = inkstitch_core::PIXELS_PER_MM;
    // a dome with a groove pressed into it where a line is sewn on top
    let svg = |ignore: bool| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<metadata><inkstitch:inkstitch_svg_version>4</inkstitch:inkstitch_svg_version></metadata>
<rect x="40" y="40" width="150" height="150" style="fill:#a9dd76;stroke:none" inkstitch:fill_method="relief_fill" inkstitch:fill_underlay="False" inkstitch:relief_ignore_above="{}"/>
<path d="M 130,60 L 130,170" style="fill:none;stroke:#000000;stroke-width:3.78" inkstitch:satin_column="True"/>
</svg>"##,
            if ignore { "True" } else { "False" }
        )
    };
    let top = Point::new(95.0, 105.0);
    let design = |ignore: bool| {
        let mut d = svg_input::load_svg(&svg(ignore), "t").unwrap();
        let (w, h) = (230usize, 230usize);
        let mut rgb = Vec::with_capacity(w * h * 3);
        for j in 0..h {
            for i in 0..w {
                let (x, y) = (i as f64 + 0.5, j as f64 + 0.5);
                let r = Point::new(x, y).distance(top);
                let groove = if (x - 130.0).abs() < 4.0 && (60.0..170.0).contains(&y) { 60.0 } else { 0.0 };
                let v = (255.0 * (1.0 - (r / 200.0).powi(2)) - groove).clamp(0.0, 255.0) as u8;
                rgb.extend_from_slice(&[v, v, v]);
            }
        }
        d.images.push(RasterImage { id: "d".into(), name: "dome depth".into(), hidden: true, width: w, height: h, rgb: std::sync::Arc::new(rgb), transform: Affine::IDENTITY });
        d
    };
    let params = ReliefParams {
        row_spacing: 0.25 * px,
        stitch_length: 3.0 * px,
        staggers: 4.0,
        running_stitch_length: 1.5 * px,
        running_stitch_tolerance: 0.2,
        smoothing: 1.5 * px,
        keep_edges: false,
        skip_last: false,
        starting_point: None,
        ending_point: None,
        underpath: true,
    };
    // the dip at the groove, against the dome beside it, as the relief reads it
    let dip = |ignore: bool| {
        let d = design(ignore);
        let attached = inkstitch_core::prepare::attach_density_images(&d).unwrap();
        let obj = &attached.objects[0];
        assert_eq!(obj.density_mask.is_some(), ignore);
        let mask = obj.density_mask.as_deref().and_then(|m| inkstitch_core::prepare::density_mask_geometry(m));
        let shape = inkstitch_core::prepare::fill_polygon(&obj.path).unwrap();
        let g = relief_depth(&shape, obj.density_image.as_ref().unwrap(), mask.as_ref(), &params).unwrap();
        let at = |p: Point| g.depth[((p.y - g.y0) / g.cell).round() as usize * g.nx + ((p.x - g.x0) / g.cell).round() as usize];
        let on = at(Point::new(130.0, 115.0));
        let beside = (at(Point::new(130.0 - 4.0 * px, 115.0)) + at(Point::new(130.0 + 4.0 * px, 115.0))) / 2.0;
        (beside - on, g.ignored.iter().filter(|&&i| i).count())
    };
    let (without, none) = dip(false);
    let (with, ignored) = dip(true);
    assert!(without > 0.05, "the groove reads {without:.3} deep");
    assert!(with.abs() < 0.01, "the groove still reads {with:.3} deep");
    assert_eq!(none, 0);
    assert!(ignored > 0);

    // the rows are each sewn once: the thread is about the area over the row spacing
    for ignore in [false, true] {
        let d = design(ignore);
        let (plan, issues, _) = inkstitch_core::prepare::generate(&d);
        assert!(issues.is_empty(), "{issues:?}");
        let fill: Vec<_> = plan.color_blocks.iter().flat_map(|b| b.stitches.iter()).filter(|s| s.source == 0).collect();
        let thread: f64 = fill.windows(2).filter(|w| !w[1].jump && !w[1].trim).map(|w| w[0].point().distance(w[1].point())).sum();
        let rows = (150.0 * 150.0) / (0.25 * px);
        assert!(thread < 1.2 * rows, "{:.0} mm of thread for {:.0} mm of rows", thread / px, rows / px);
    }
    let reports = inkstitch_core::elements::explain::explain_design(&design(true));
    let notes: Vec<&String> = reports[0].elements.iter().flat_map(|e| &e.notes).collect();
    assert!(notes.iter().any(|n| n.contains("is left out and filled in smoothly")), "{notes:?}");
}

#[test]
fn relief_smoothing_can_keep_depth_edges() {
    use inkstitch_core::design::RasterImage;
    use inkstitch_core::geom::Affine;
    use inkstitch_core::stitches::relief_fill::{relief_depth, ReliefParams};
    use inkstitch_core::Point;
    let px = inkstitch_core::PIXELS_PER_MM;
    // a raised disc (radius 12 mm) on a flat ground, both rippled like pile
    let centre = Point::new(115.0, 115.0);
    let radius = 12.0 * px;
    let (w, h) = (230usize, 230usize);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for j in 0..h {
        for i in 0..w {
            let p = Point::new(i as f64 + 0.5, j as f64 + 0.5);
            let base = if p.distance(centre) < radius { 0.75 } else { 0.5 };
            // deterministic ripple, ±0.03
            let n = ((i as u64 * 73_856_093) ^ (j as u64 * 19_349_663)) % 1000;
            let v = base + (n as f64 / 1000.0 - 0.5) * 0.06;
            let c = (v * 255.0).round() as u8;
            rgb.extend_from_slice(&[c, c, c]);
        }
    }
    let img = RasterImage { id: "d".into(), name: "depth".into(), hidden: true, width: w, height: h, rgb: std::sync::Arc::new(rgb), transform: Affine::IDENTITY };
    let square = inkstitch_core::kernel::polygon(&[Point::new(40.0, 40.0), Point::new(190.0, 40.0), Point::new(190.0, 190.0), Point::new(40.0, 190.0), Point::new(40.0, 40.0)], &[]).unwrap();
    let read = |keep_edges: bool| {
        let params = ReliefParams {
            row_spacing: 0.25 * px,
            stitch_length: 3.0 * px,
            staggers: 4.0,
            running_stitch_length: 1.5 * px,
            running_stitch_tolerance: 0.2,
            smoothing: 5.0 * px,
            keep_edges,
            skip_last: false,
            starting_point: None,
            ending_point: None,
            underpath: true,
        };
        let g = relief_depth(&square, &img, None, &params).unwrap();
        let at = |p: Point| g.depth[((p.y - g.y0) / g.cell).round() as usize * g.nx + ((p.x - g.x0) / g.cell).round() as usize];
        // the step, 3 mm either side of the disc's rim
        let step = at(Point::new(centre.x + radius - 3.0 * px, centre.y)) - at(Point::new(centre.x + radius + 3.0 * px, centre.y));
        // what is left of the ripple inside the disc (with plain smoothing, the slope spread in from the rim)
        let inside: Vec<f64> = (0..20).map(|k| at(Point::new(centre.x - 4.0 * px + k as f64 * 0.4 * px, centre.y - 2.0 * px))).collect();
        let mean = inside.iter().sum::<f64>() / inside.len() as f64;
        let ripple = (inside.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / inside.len() as f64).sqrt();
        (step, ripple)
    };
    let (plain_step, _) = read(false);
    let (kept_step, kept_ripple) = read(true);
    assert!(plain_step < 0.14, "plain smoothing keeps a step of {plain_step:.3} of 0.25");
    assert!(kept_step > 0.17, "edge-keeping smoothing keeps a step of only {kept_step:.3} of 0.25");
    // the ripple (±0.03) is smoothed away all the same
    assert!(kept_ripple < 0.002, "ripple left on the disc: {kept_ripple:.4}");
}

#[test]
fn outline_basting_bridges_narrow_notches() {
    let px = inkstitch_core::PIXELS_PER_MM;
    // a 40 mm square (151 px) with a V notch 15 mm deep and 8 mm across its mouth cut into its left side
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="100mm" height="100mm" viewBox="0 0 377.95 377.95">
<path d="M 40,40 L 191,40 L 191,191 L 40,191 L 40,130.6 L 96.7,115.5 L 40,100.4 Z" style="fill:#7aaed5;stroke:none"/>
</svg>"##;
    let baste = |bridge: f64| {
        let mut d = svg_input::load_svg(svg, "t").unwrap();
        d.metadata.basting = inkstitch_core::design::Basting::Outline;
        d.metadata.basting_margin_mm = -1.0;
        d.metadata.basting_bridge_mm = bridge;
        let p = prepare(&d);
        assert_eq!(p.origin[0], usize::MAX);
        let ring: Vec<inkstitch_core::Point> = p.design.objects[0].path[0].nodes.iter().map(|n| n[1]).collect();
        (ring, p.design_notes)
    };
    // how far into the notch the line reaches (from the side, x = 40)
    let depth = |ring: &[inkstitch_core::Point]| {
        ring.iter().filter(|q| q.y > 100.0 && q.y < 131.0).map(|q| (q.x - 40.0) / px).fold(0.0, f64::max)
    };
    let (plain, _) = baste(0.0);
    let (bridged, notes) = baste(10.0);
    assert!(depth(&plain) > 12.0, "without bridging the line reaches {:.1} mm into the notch", depth(&plain));
    // a 10 mm closing sags 2 mm into an 8 mm mouth (5 - √(5² - 4²)), and the line runs 1 mm inside that
    assert!(depth(&bridged) < 3.2, "bridged, the line still reaches {:.1} mm into the notch", depth(&bridged));
    // elsewhere it still runs 1 mm inside the edge: the line's right, top and bottom
    let right = bridged.iter().map(|q| q.x).fold(f64::MIN, f64::max);
    let top = bridged.iter().map(|q| q.y).fold(f64::MAX, f64::min);
    let bottom = bridged.iter().map(|q| q.y).fold(f64::MIN, f64::max);
    for (d, side) in [((191.0 - right) / px, "right"), ((top - 40.0) / px, "top"), ((191.0 - bottom) / px, "bottom")] {
        assert!((d - 1.0).abs() < 0.1, "{side}: {d:.2} mm inside");
    }
    assert!(notes.iter().any(|n| n.contains("straight across notches narrower than 10.0 mm")), "{notes:?}");
}
