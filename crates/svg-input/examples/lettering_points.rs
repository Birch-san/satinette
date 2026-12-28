//! Every lettering object's path nodes, full precision (to compare with svgpts.py).
fn main() {
    let path = std::env::args().nth(1).expect("file.svg");
    let text = std::fs::read_to_string(&path).expect("read");
    let mut design = svg_input::load_svg(&text, &path).expect("parse");
    svg_input::lettering::attach(&mut design);
    for obj in &design.objects {
        let Some(l) = &obj.lettering else { continue };
        for (i, o) in l.objects.iter().enumerate() {
            let pts: Vec<String> = o.path.iter().flat_map(|sp| sp.nodes.iter().map(|n| format!("{:?},{:?}", n[1].x, n[1].y))).collect();
            println!("{i} {}", pts.join(" "));
        }
    }
}
