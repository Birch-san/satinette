//! Auto-route every satin column and stroke of an SVG (Ink/Stitch's
//! "Auto-Route Satin Columns" with all of them selected) and write the stitch
//! plan as CSV:
//!   cargo run -p svg-input --example auto_route -- in.svg out.csv [--preserve-order] [--trim]
use inkstitch_core::elements::Element;
use inkstitch_core::stitches::auto_satin;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let text = std::fs::read_to_string(&args[1]).expect("read");
    let mut design = svg_input::load_svg(&text, &args[1]).expect("parse");
    let opts = auto_satin::Options { preserve_order: args.iter().any(|a| a == "--preserve-order"), trim: args.iter().any(|a| a == "--trim"), ..Default::default() };
    let picked: Vec<usize> = (0..design.objects.len()).filter(|&i| auto_satin::routable(&design.objects[i], &design.metadata).is_some()).collect();
    let elements: Vec<Element> = picked
        .iter()
        .map(|&i| Element { index: i as u32, obj: &design.objects[i], kind: auto_satin::routable(&design.objects[i], &design.metadata).unwrap(), metadata: &design.metadata })
        .collect();
    let routed = auto_satin::auto_satin(&elements, &opts).expect("auto-satin");
    if args.iter().any(|a| a == "--dump") {
        for r in &routed {
            let pts: Vec<String> = r.obj.path.iter().map(|sp| format!("{}:({:.3},{:.3})-({:.3},{:.3})", sp.nodes.len(), sp.nodes[0][1].x, sp.nodes[0][1].y, sp.nodes.last().unwrap()[1].x, sp.nodes.last().unwrap()[1].y)).collect();
            eprintln!("{} {} {}{}", if r.satin { "satin" } else { "run  " }, r.source, pts.join(" "), if r.trim_after { " TRIM" } else { "" });
        }
    }
    drop(elements);
    let mut objects: Vec<_> = design.objects.iter().enumerate().filter(|(i, _)| !picked.contains(i)).map(|(_, o)| o.clone()).collect();
    for r in routed {
        let mut o = r.obj;
        if r.trim_after {
            o.params.insert("trim_after".into(), "true".into());
        }
        objects.push(o);
    }
    design.objects = objects;
    let (plan, issues) = inkstitch_core::generate_stitch_plan(&design);
    for i in issues {
        eprintln!("issue: {i:?}");
    }
    let csv = emb_formats::write_plan(&plan, &design, emb_formats::Format::Csv, &emb_formats::WriteSettings::default()).expect("csv");
    std::fs::write(&args[2], csv).expect("write");
}
