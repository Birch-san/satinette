//! Print the objects a lettering object lays out (to compare with the SVG
//! Ink/Stitch's batch lettering writes):
//!   cargo run -p svg-input --example lettering_objects -- file.svg
fn main() {
    let path = std::env::args().nth(1).expect("file.svg");
    let text = std::fs::read_to_string(&path).expect("read");
    let mut design = svg_input::load_svg(&text, &path).expect("parse");
    svg_input::lettering::attach(&mut design);
    for obj in &design.objects {
        let Some(l) = &obj.lettering else { continue };
        for w in &l.warnings {
            println!("warning: {w}");
        }
        for (i, o) in l.objects.iter().enumerate() {
            let kind = if o.params.get("satin_column").is_some_and(|v| v.eq_ignore_ascii_case("true")) { "satin" } else if o.stroke_dashed { "run" } else { "other" };
            let pts: Vec<String> = o.path.iter().map(|sp| {
                let a = sp.nodes[0][1];
                let b = sp.nodes[sp.nodes.len() - 1][1];
                format!("{}:({:.4},{:.4})-({:.4},{:.4})", sp.nodes.len(), a.x, a.y, b.x, b.y)
            }).collect();
            println!("{i:3} {:<5} {} {}", kind, o.label.as_deref().unwrap_or(""), pts.join(" "));
        }
    }
}
