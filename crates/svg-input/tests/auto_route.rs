//! Auto-route satin columns (Ink/Stitch's "Auto-Route Satin Columns", all of
//! a design's satins and strokes selected) against Ink/Stitch v3.3.0.
//!
//! The `*.oracle.csv` references are the installed Ink/Stitch's own result
//! (`tools/oracle.sh extension auto_satin`, then `tools/oracle.sh csv`). With
//! "preserve order" Ink/Stitch breaks ties by the order of Python sets of
//! strings, which changes from run to run; that reference
//! (`*.python.csv`) comes from Ink/Stitch's own modules run with those sets
//! made ordered (`tools/pyoracle/auto_satin_route.py`).

use emb_formats::{Format, WriteSettings};
use inkstitch_core::elements::Element;
use inkstitch_core::stitches::auto_satin::{self, Options};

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

fn check(svg: &str, opts: Options, reference: &str) {
    let mut design = svg_input::load_svg(&fixture(svg), svg).unwrap();
    let picked: Vec<usize> = (0..design.objects.len()).filter(|&i| auto_satin::routable(&design.objects[i], &design.metadata).is_some()).collect();
    let elements: Vec<Element> = picked
        .iter()
        .map(|&i| Element { index: i as u32, obj: &design.objects[i], kind: auto_satin::routable(&design.objects[i], &design.metadata).unwrap(), metadata: &design.metadata })
        .collect();
    let routed = auto_satin::auto_satin(&elements, &opts).unwrap();
    drop(elements);
    design.objects = routed
        .into_iter()
        .map(|r| {
            let mut o = r.obj;
            if r.trim_after {
                o.params.insert("trim_after".into(), "true".into());
            }
            o
        })
        .collect();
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
fn in_any_order() {
    check("auto_route_po.svg", Options::default(), "auto_route_po.oracle.csv");
}

#[test]
fn in_any_order_with_trims() {
    check("auto_route_po.svg", Options { trim: true, ..Default::default() }, "auto_route_po_trim.oracle.csv");
}

#[test]
fn in_order_with_trims() {
    check("auto_route_po.svg", Options { preserve_order: true, trim: true, ..Default::default() }, "auto_route_po_ordered_trim.python.csv");
}

/// The live setting: every object tagged with one `auto_route` group gives
/// the same stitches as Ink/Stitch's tool run on them.
fn check_live(svg: &str, order: bool, trim: bool, reference: &str) {
    let mut design = svg_input::load_svg(&fixture(svg), svg).unwrap();
    for o in &mut design.objects {
        o.params.insert("auto_route".into(), "1".into());
        if order {
            o.params.insert("auto_route_preserve_order".into(), "True".into());
        }
        if trim {
            o.params.insert("auto_route_trim".into(), "True".into());
        }
    }
    let (plan, issues, prepared) = inkstitch_core::prepare::generate(&design);
    assert!(issues.is_empty(), "{issues:?}");
    assert!(prepared.notes.values().flatten().any(|n| n.starts_with("Auto-route")), "{:?}", prepared.notes);
    let ours = rows(&String::from_utf8(emb_formats::write_plan(&plan, &design, Format::Csv, &WriteSettings::default()).unwrap()).unwrap());
    let theirs = rows(&fixture(reference));
    assert_eq!(ours.len(), theirs.len(), "stitch rows");
    for (i, (a, b)) in ours.iter().zip(&theirs).enumerate() {
        assert_eq!(a.0, b.0, "row {i}");
        assert!((a.1 - b.1).abs() < 0.01 && (a.2 - b.2).abs() < 0.01, "row {i}: {a:?} vs {b:?}");
    }
}

#[test]
fn live_in_any_order() {
    check_live("auto_route_po.svg", false, false, "auto_route_po.oracle.csv");
}

#[test]
fn live_in_any_order_with_trims() {
    check_live("auto_route_po.svg", false, true, "auto_route_po_trim.oracle.csv");
}

#[test]
fn live_in_order_with_trims() {
    check_live("auto_route_po.svg", true, true, "auto_route_po_ordered_trim.python.csv");
}

/// Ours: filled-shape satins (an L of two bars and a bar far off) routed
/// together keep their fill colour, and the fill of a shape whose stroke is
/// in the route stays.
#[test]
fn live_filled_shape_satins() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="400" height="400">
<metadata><inkstitch:inkstitch_svg_version>4</inkstitch:inkstitch_svg_version></metadata>
<path id="a" d="M 10,10 L 30,10 L 30,200 L 10,200 Z" style="fill:#cc0000" inkstitch:satin_shape="True" inkstitch:auto_route="g"/>
<path id="b" d="M 10,180 L 200,180 L 200,200 L 10,200 Z" style="fill:#cc0000" inkstitch:satin_shape="True" inkstitch:satin_rungs="0.5 0.5" inkstitch:auto_route="g"/>
<path id="c" d="M 300,10 L 320,10 L 320,150 L 300,150 Z" style="fill:#cc0000" inkstitch:satin_shape="True" inkstitch:auto_route="g" inkstitch:auto_route_trim="True"/>
<path id="d" d="M 100,40 L 250,40 L 250,120 L 100,120 Z" style="fill:#00aa00;stroke:#0000cc;stroke-width:1" inkstitch:auto_route="g"/>
</svg>"##;
    let design = svg_input::load_svg(svg, "shapes.svg").unwrap();
    let (plan, issues, prepared) = inkstitch_core::prepare::generate(&design);
    assert!(issues.is_empty(), "{issues:?}");
    let notes: Vec<&String> = prepared.notes.values().flatten().collect();
    assert!(notes.iter().all(|n| !n.contains("failed")), "{notes:?}");
    // every object is still sewn, the satins in red
    for i in 0..4u32 {
        assert!(plan.color_blocks.iter().any(|b| b.stitches.iter().any(|s| s.source == i)), "object {i} not sewn; {notes:?}");
    }
    let red = plan.color_blocks.iter().filter(|b| b.color.hex() == "#cc0000").map(|b| b.stitches.len()).sum::<usize>();
    assert!(red > 300, "red stitches: {red}");
    // the line's fill (not routed) is kept, in green
    assert!(plan.color_blocks.iter().any(|b| b.color.hex() == "#00aa00"));
    // with trims asked for, the far bar is reached by a trim, not a jump left in
    assert!(plan.color_blocks.iter().map(|b| b.num_trims()).sum::<usize>() >= 1);
    // the route is sewn as one, where its first object is; the green fill after it
    let order = prepared.order();
    let mut head = order[..3].to_vec();
    head.sort();
    assert_eq!((head, order[3]), (vec![0, 1, 2], 3), "{order:?}");
}
