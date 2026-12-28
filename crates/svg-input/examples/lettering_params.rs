//! Every lettering object's parameters (to compare with svgparams.py).
fn main() {
    let path = std::env::args().nth(1).expect("file.svg");
    let text = std::fs::read_to_string(&path).expect("read");
    let mut design = svg_input::load_svg(&text, &path).expect("parse");
    svg_input::lettering::attach(&mut design);
    for obj in &design.objects {
        let Some(l) = &obj.lettering else { continue };
        for (i, o) in l.objects.iter().enumerate() {
            let ps: Vec<String> = o.params.iter().filter(|(k, _)| !k.starts_with("svg:") && !k.starts_with('_')).map(|(k, v)| format!("{k}={v}")).collect();
            println!("{i} {} {}", if o.stroke_dashed { "dash" } else { "" }, ps.join(" "));
        }
    }
}
